use crate::diagnostic::{Diagnostic, DiagnosticKind, MAX_UNIQUE_DIAGNOSTICS, RelatedRole, Span};
use crate::lexer::{lex, lex_all};
use crate::syntax::*;

/// An effect attribute before a declaration: its kind and the span of `@` and its name (A20).
type EffectMark = (EffectKind, Span);

/// The range operator that a token spells (A22 / NC17). Exhaustive over the five range tokens.
pub(super) fn range_op(kind: &TokenKind) -> Option<RangeOp> {
    match kind {
        TokenKind::DotDot => Some(RangeOp::Bare),
        TokenKind::DotDotEqual => Some(RangeOp::Closed),
        TokenKind::DotDotLess => Some(RangeOp::Open),
        TokenKind::LessDotDot => Some(RangeOp::StartOpen),
        TokenKind::LessDotDotLess => Some(RangeOp::BothOpen),
        _ => None,
    }
}

pub(super) fn range_op_spelling(op: RangeOp) -> &'static str {
    match op {
        RangeOp::Bare => "..",
        RangeOp::Closed => "..=",
        RangeOp::Open => "..<",
        RangeOp::StartOpen => "<..",
        RangeOp::BothOpen => "<..<",
    }
}

pub(super) const EDITION_2028_RANGE_HELP: &str = "set edition = \"2028\" in Tsuzuri.toml; 'tsuzuri fix --edition 2028' migrates the sources first";

/// The attributes before a top-level declaration (D-53).
#[derive(Default)]
struct Attributes {
    cpu: Option<u8>,
    codegen: Vec<(CodegenHintKind, Span)>,
    effects: Vec<EffectMark>,
    trusted: Option<TrustedMark>,
    counts: Vec<CountMark>,
    c_layout: Option<CLayoutMark>,
    packed: Option<PackedMark>,
    soa: Option<SoaMark>,
    newtype: Option<NewtypeMark>,
    link: Option<LinkMark>,
    weak: Option<Span>,
    last_error: Option<Span>,
    /// `@returns_retained` (`true`) or `@returns_not_retained` (`false`) and its span (M01).
    returns: Option<(bool, Span)>,
    /// The predicate and the span of each `@cfg`, in source order (E32).
    cfg: Vec<(CfgPredicate, Span)>,
}

struct PackedMark {
    width: PackedWidth,
    span: Span,
    at: Span,
}

struct SoaMark {
    span: Span,
    at: Span,
}

struct NewtypeMark {
    span: Span,
    at: Span,
}

struct LinkMark {
    kind: LinkKind,
    library: String,
    span: Span,
    name_span: Span,
}

struct CountMark {
    position: u32,
    length: CountLength,
    span: Span,
}

struct CLayoutMark {
    pack: Option<u8>,
    span: Span,
    at: Span,
}

/// A `@trusted` attribute as read: its properties, its whole span, the span of its `@` and the
/// span of its first property.
struct TrustedMark {
    properties: u8,
    span: Span,
    at: Span,
    first: Option<Span>,
    pure_span: Option<Span>,
}
use std::collections::{BTreeMap, BTreeSet};

#[path = "parse_control.rs"]
mod control;
#[path = "parse_canonical.rs"]
mod noncanonical;

/// What follows `extern` at the top level.
enum ExternDeclaration {
    Type(ExternTypeDecl),
    Interface(Box<ExternInterfaceDecl>),
    Function(SignatureDecl),
    Class(Box<ExternClassDecl>),
    Category(Box<ExternCategoryDecl>),
    Protocol(Box<ExternProtocolDecl>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ObjcContainer {
    Class,
    ExportClass,
    Category,
    Protocol,
}

/// The most members that one `extern class` or `extern category` declares (M02).
const MAX_OBJC_MEMBERS: usize = 4096;

const LET_BANG_REC: &str = "a 'let!' binding cannot be recursive; define the function with 'let rec' and bind its result with 'let!'";
const CHECKED_LET_REC: &str =
    "@checked cannot apply to a 'let rec' binding; put it on the statements inside the function";
const REC_MUTABLE: &str =
    "a 'let rec' function cannot be mutable; rebind the function or use 'let mut' for data";
const REC_NEEDS_LAMBDA: &str =
    "a 'let rec' binding needs a lambda such as '\\n -> ...'; bind other values with 'let'";
const STRAY_MEMBER: &str =
    "'and' continues a 'let rec' group; start it with 'let rec' before the 'and'";

/// `E0002` `objc_self_position` when `ty` writes `Self` anywhere: a member of an extern class
/// writes `Self` only as its whole result or as `Maybe<Self>` (M02 D3).
fn objc_self_free(ty: &TypeExpr) -> Result<(), Diagnostic> {
    let mut pending = vec![ty];
    while let Some(ty) = pending.pop() {
        match &ty.kind {
            TypeExprKind::Named(word) if word == "Self" => {
                return Err(Diagnostic::of(
                    DiagnosticKind::ObjcSelfPosition,
                    "'Self' stands for the class that the member is called on only as the whole result or as 'Maybe<Self>', also inside 'Result<_, ObjC.Exception>'; name the class here",
                    ty.span,
                ));
            }
            TypeExprKind::Named(_)
            | TypeExprKind::Variable(_)
            | TypeExprKind::Length(_)
            | TypeExprKind::ConstExpr(_) => {}
            TypeExprKind::Refined(refined) => pending.push(&refined.base),
            TypeExprKind::Apply(head, arguments) => {
                if head.text == "Self" {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ObjcSelfPosition,
                        "'Self' stands for the class that the member is called on only as the whole result or as 'Maybe<Self>', also inside 'Result<_, ObjC.Exception>'; name the class here",
                        head.span,
                    ));
                }
                pending.extend(arguments.iter());
            }
            TypeExprKind::Regions(inner, _)
            | TypeExprKind::Quantified(_, inner)
            | TypeExprKind::Array(inner)
            | TypeExprKind::ArrayView(inner)
            | TypeExprKind::List(inner)
            | TypeExprKind::Reference(inner, _)
            | TypeExprKind::Own(inner)
            | TypeExprKind::Mut(inner)
            | TypeExprKind::Pure(inner) => pending.push(inner),
            TypeExprKind::FixedArray(element, length) => {
                pending.push(element);
                pending.push(length);
            }
            TypeExprKind::Tuple(elements) => pending.extend(elements.iter()),
            TypeExprKind::AnonymousUnion(members) => pending.extend(members.iter()),
            TypeExprKind::Function(parameters, result) => {
                pending.extend(parameters.iter());
                pending.push(result);
            }
            TypeExprKind::Dyn(_) => {}
        }
    }
    Ok(())
}

/// Whether the last of `statements` is a `let rec` binding or a member of its group, which an
/// `and` continues.
fn ends_recursive_group(statements: &[ComputationStatement]) -> bool {
    matches!(
        statements.last().map(|statement| &statement.kind),
        Some(ComputationStatementKind::Let(binding, false)) if binding.recursion != Recursion::None
    )
}

fn duplicate_active_case(case: &Ident) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::DuplicateActivePatternCase,
        format!("duplicate active pattern case '{}'", case.text),
        case.span,
    )
}

/// `E1001` for a second definition or signature of a function, with the first one when the
/// parser has seen it.
fn duplicate_function(
    kind: DiagnosticKind,
    message: &str,
    name: &Ident,
    first: Option<Span>,
) -> Diagnostic {
    let error = Diagnostic::of(kind, message, name.span);
    match first {
        Some(first) => error.related(RelatedRole::FirstDefinedHere, "first defined here", first),
        None => error,
    }
}

/// The name of the earlier definition of `name`: an implementation (`fn f x = ..`, `def f = ..`)
/// or a function with its signature in parentheses (`fn f() -> T { .. }`), whichever is first.
fn first_definition(
    definitions: &[Definition],
    functions: &[FunctionDecl],
    name: &Ident,
) -> Option<Span> {
    let implementation = definitions
        .iter()
        .find(|definition| definition.name.text == name.text)
        .map(|definition| definition.name.span);
    let function = functions
        .iter()
        .find(|function| function.name.text == name.text)
        .map(|function| function.name.span);
    implementation
        .into_iter()
        .chain(function)
        .min_by_key(|span| span.start)
}

/// A `def` with its body under `@cfg` (E32), which becomes a function at the end of the parse.
struct ConditionalFunction {
    signature: SignatureDecl,
    type_parameters: Vec<Ident>,
    definition: Definition,
    /// The contract lines of the body and the lambdas that their site went through (A21).
    contracts: (Vec<ContractClause>, usize),
    predicates: Vec<CfgPredicate>,
    span: Span,
}

/// Records the `@cfg` attributes `cfg` of `declaration`, which spans `span`, in `table` (E32).
fn record_cfg(
    table: &mut Vec<CfgAttribute>,
    cfg: &mut Vec<(CfgPredicate, Span)>,
    declaration: CfgDeclaration,
    span: Span,
) {
    if !cfg.is_empty() {
        table.push(CfgAttribute {
            declaration,
            predicates: cfg.drain(..).map(|(predicate, _)| predicate).collect(),
            span,
        });
    }
}

/// The first extern declaration named `name` that has no `@cfg` (E32): one under `@cfg` meets the
/// declarations of the same name only in the program of a target.
fn plain_extern<'a>(program: &'a Program, name: &str) -> Option<&'a SignatureDecl> {
    program
        .externs
        .iter()
        .enumerate()
        .find(|(index, external)| {
            external.name.text == name
                && !program
                    .cfg_attributes
                    .iter()
                    .any(|attribute| attribute.declaration == CfgDeclaration::Extern(*index))
        })
        .map(|(_, external)| external)
}

fn is_top_level_declaration_start(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::DocComment(_)
            | TokenKind::Def
            | TokenKind::Fn
            | TokenKind::Record
            | TokenKind::Union
            | TokenKind::Type
            | TokenKind::Const
            | TokenKind::Test
            | TokenKind::Bench
            | TokenKind::Class
            | TokenKind::Instance
            | TokenKind::Export
            | TokenKind::Extern
            | TokenKind::Private
            | TokenKind::Let
    )
}

/// The body of `\() -> body`, which then defines a zero-parameter function; any
/// other expression comes back unchanged.
fn unit_lambda_body(expression: Expr) -> Expr {
    let unit = match &expression.kind {
        ExprKind::Lambda(parameters, body) => match (parameters.as_slice(), &body.kind) {
            (
                [(parameter, false)],
                ExprKind::Match {
                    value,
                    arms,
                    origin: MatchOrigin::LambdaDestructuring,
                },
            ) => {
                matches!(&value.kind, ExprKind::Name(name) if name.text == parameter.text)
                    && matches!(arms.as_slice(), [arm] if arm.guard.is_none()
                        && matches!(&arm.pattern.kind, PatternKind::Literal(literal)
                            if matches!(literal.kind, ExprKind::Unit)))
            }
            _ => false,
        },
        _ => false,
    };
    if !unit {
        return expression;
    }
    let ExprKind::Lambda(_, body) = expression.kind else {
        unreachable!("checked above")
    };
    let ExprKind::Match { mut arms, .. } = body.kind else {
        unreachable!("checked above")
    };
    arms.pop().expect("one arm").body
}

pub(crate) fn normalize_definition(
    mut definition: Definition,
    pure: bool,
    arity: usize,
) -> Result<Definition, Diagnostic> {
    while (!pure || definition.parameters.len() < arity)
        && let ExprKind::Lambda(parameters, body) = definition.body.kind
    {
        definition.parameters.extend(parameters);
        definition.body = *body;
    }
    // Eta expansion would move prefix computations and traps to a later application.
    if pure && !definition.parameters.is_empty() && definition.parameters.len() < arity {
        return Err(Diagnostic::of(
            DiagnosticKind::PureImplementationPartialParameters,
            "a pure implementation must bind every parameter of its declared call stage; bind the remaining parameters or declare a parenthesized factory result",
            definition.body.span,
        ));
    }
    Ok(definition)
}

/// Whether `ty` could expand through a type alias to a function type (GB48).
fn maybe_type_alias(ty: &TypeExpr) -> bool {
    match &ty.kind {
        TypeExprKind::Named(name) => {
            crate::numeric::primitive(name).is_none()
                && crate::numeric::fixed_point_bits(name).is_none()
                && !matches!(
                    name.as_str(),
                    "bool" | "char" | "string" | "unit" | "bigint" | "never"
                )
        }
        TypeExprKind::Apply(head, _) => {
            crate::numeric::fixed_point_bits(&head.text).is_none()
                && !crate::check::builtin_type_head(&head.text)
        }
        _ => false,
    }
}

/// The lambdas that start `expression`, one in the body of the other (`\a -> \b -> e` has 2).
fn leading_lambdas(mut expression: &Expr) -> usize {
    let mut count = 0;
    while let ExprKind::Lambda(_, body) = &expression.kind {
        count += 1;
        expression = body;
    }
    count
}

/// Parses a source that no package owns (a snippet, the REPL, a test) with the latest edition.
/// A package's source goes through `parse_with_source` with its own edition.
pub fn parse(source: &str) -> Result<Program, Diagnostic> {
    parse_source(source, None, Edition::LATEST)
}

pub fn parse_with_source(
    source: &str,
    source_id: usize,
    edition: Edition,
) -> Result<Program, Diagnostic> {
    parse_source(source, Some(source_id), edition)
}

pub fn parse_with_source_all(
    source: &str,
    source_id: usize,
    edition: Edition,
) -> Result<Program, Vec<Diagnostic>> {
    let (mut tokens, mut diagnostics) = lex_all(source, edition);
    for error in &mut diagnostics {
        error.span.source = Some(source_id);
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    for token in &mut tokens {
        token.span.source = Some(source_id);
    }
    Parser::new(source, &tokens, edition).program_all(true)
}

fn parse_source(
    source: &str,
    source_id: Option<usize>,
    edition: Edition,
) -> Result<Program, Diagnostic> {
    let mut tokens = lex(source, edition).map_err(|mut error| {
        error.span.source = source_id;
        error
    })?;
    for token in &mut tokens {
        token.span.source = source_id;
    }
    Parser::new(source, &tokens, edition).program()
}

/// Not `Clone`: a speculative read copies the parser with `probe`, which leaves out the records
/// that grow with the source.
struct Parser<'a> {
    source: &'a str,
    tokens: &'a [Token],
    /// The edition that the source is read with; 2027 rejects noncanonical spellings (A22).
    edition: Edition,
    /// The noncanonical spellings found so far, in parse order (A22).
    noncanonical: Vec<Noncanonical>,
    /// Next slot in `noncanonical` to inspect when replacing a warning with a rejected finding.
    noncanonical_replace: usize,
    /// The unconsumed suffix of a compound type closer; lexer tokens stay shared.
    type_remainder: Option<Token>,
    /// Optional trailing `=` left after splitting `>>>=` while closing nested generics (D23).
    type_trailing: Option<Token>,
    position: usize,
    previous_end: usize,
    nesting: usize,
    /// Inside the block of a `tzroutine { }` (TZ02): as in a computation block, a newline ends a `let`.
    in_routine: bool,
    /// Directly at the top level of `Program::entry` (outside any nested block or body), where
    /// `let ... else` is rejected (B15).
    in_entry_root: bool,
    /// GD49 (D1): `(token_position, header_line_indent)` right after an inline body ended.
    pub(super) ended_inline_body: Option<(usize, usize)>,
    /// GD51: `Some(token_position)` right after any `->`/`then`/`else`/`do` body ended.
    pub(super) ended_body: Option<usize>,
    /// GD51 (D1): whether the innermost enclosing delimiter is `(` ... `)`.
    pub(super) in_parens: bool,
    stop_at_arm: bool,
    stop_at_arrow: bool,
    active_patterns: BTreeMap<String, ActivePattern>,
    /// The pattern that the last `function_name` read, with the spans of its cases.
    last_active_pattern: Option<ActivePattern>,
    /// The patterns of the declarations of an active pattern after the first of the name (E32:
    /// declarations for other targets), with the spans of their own cases.
    other_active_patterns: Vec<ActivePattern>,
    pattern_type_arrow: bool,
    type_offside: Option<usize>,
    extern_signature: bool,
    probing_own: bool,
    /// The borrow directly around the term being parsed: `Some(false)` for `ref`/`&`,
    /// `Some(true)` for `ref mut`/`&mut`, and `None` elsewhere; a range index needs one.
    slice_context: Option<bool>,
    stop_at_slice_dotdot: bool,
    region_suffix: bool,
    /// Inside the arms of a `try ... with`: `is` follows a pattern and `finally` ends an arm.
    in_handler: bool,
    /// Set by `try` for the next `match_arms`, whose patterns may end in `is Kind`.
    exception_arms: bool,
    /// The pipeline statement that `do! source |> f` leaves after its `let!`.
    pending_statement: Option<ComputationStatement>,
    /// Every `dyn` type parsed so far, for `Program::dyn_types` (A14).
    dyn_types: Vec<TypeExpr>,
    /// Block statements indented deeper than their block's first statement (GC38).
    aligned_statements: Vec<(usize, usize)>,
    /// Whether an anonymous union type or a type test pattern was parsed, for
    /// `Program::uses_anonymous_unions` (A24). Only `own_type_ahead` parses
    /// speculatively, on a probe that it drops (`probe`), so the flag never comes from text that
    /// is not a type or a pattern.
    uses_anonymous_unions: bool,
    /// The token where the body of the top-level function being parsed starts, the only place
    /// where its contract lines may begin (A21). An explicit lambda moves it to its own body.
    contract_site: Option<usize>,
    /// Whether the parser is in the body of an instance method or a class default, which takes
    /// no contract lines (A21).
    method_body: bool,
    /// The contract lines that the current top-level declaration's body started with.
    site_contracts: Vec<ContractClause>,
    /// The lambdas that `contract_site` moved through to reach the lines, `\a -> \b ->` 2 (A21).
    site_lambdas: usize,
    /// Parsing the condition of an `@ensures` line, where `@old (expression)` may appear.
    in_ensures: bool,
    /// NC20: unborrowed window brackets (`(span, multi_axis)`) whose `]` was immediately followed
    /// by a compound-assignment token, waiting to see if the bracket expression itself becomes the
    /// direct LHS of `op=`.
    pending_window_borrows: Vec<(Span, bool)>,
    /// A57: one counter for each `|>` or `|?>` whose right side is being read: the `$` seen
    /// in that right side, outside the right sides of the pipelines nested in it.
    pipe_topics: Vec<usize>,
    /// Memoized speculative expression parses keyed by opening token index (`(`, `[`, `[|`,
    /// `Name`), active only while `speculative_pattern_depth > 0`, preventing exponential
    /// re-parsing when nested active-pattern arguments contain `match` (GA80).
    pattern_expr_memo: BTreeMap<usize, control::MemoExpr>,
    speculative_pattern_depth: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BindingHead {
    Let,
    LetBang,
    Use,
    And,
    Where,
}

#[derive(Clone, Copy, Default)]
pub(super) struct DelimitedFlags {
    pub(super) stop_at_arm: bool,
    pub(super) stop_at_arrow: bool,
    pub(super) slice_context: Option<bool>,
    pub(super) stop_at_slice_dotdot: bool,
    pub(super) in_parens: bool,
}

impl Parser<'_> {
    pub(super) fn enter_delimited(&mut self) -> DelimitedFlags {
        DelimitedFlags {
            stop_at_arm: std::mem::replace(&mut self.stop_at_arm, false),
            stop_at_arrow: std::mem::replace(&mut self.stop_at_arrow, false),
            slice_context: self.slice_context.take(),
            stop_at_slice_dotdot: std::mem::replace(&mut self.stop_at_slice_dotdot, false),
            in_parens: std::mem::replace(&mut self.in_parens, false),
        }
    }

    pub(super) fn leave_delimited(&mut self, outer: DelimitedFlags) {
        self.stop_at_arm = outer.stop_at_arm;
        self.stop_at_arrow = outer.stop_at_arrow;
        self.slice_context = outer.slice_context;
        self.stop_at_slice_dotdot = outer.stop_at_slice_dotdot;
        self.in_parens = outer.in_parens;
    }
}

impl<'a> Parser<'a> {
    fn new(source: &'a str, tokens: &'a [Token], edition: Edition) -> Self {
        Self {
            source,
            tokens,
            edition,
            noncanonical: Vec::new(),
            noncanonical_replace: 0,
            type_remainder: None,
            type_trailing: None,
            position: 0,
            previous_end: 0,
            nesting: 0,
            in_routine: false,
            in_entry_root: false,
            ended_inline_body: None,
            ended_body: None,
            in_parens: false,
            stop_at_arm: false,
            stop_at_arrow: false,
            active_patterns: BTreeMap::new(),
            last_active_pattern: None,
            other_active_patterns: Vec::new(),
            pattern_type_arrow: false,
            type_offside: None,
            extern_signature: false,
            probing_own: false,
            slice_context: None,
            stop_at_slice_dotdot: false,
            region_suffix: true,
            in_handler: false,
            exception_arms: false,
            pending_statement: None,
            dyn_types: Vec::new(),
            aligned_statements: Vec::new(),
            uses_anonymous_unions: false,
            contract_site: None,
            method_body: false,
            site_contracts: Vec::new(),
            site_lambdas: 0,
            in_ensures: false,
            pending_window_borrows: Vec::new(),
            pipe_topics: Vec::new(),
            pattern_expr_memo: BTreeMap::new(),
            speculative_pattern_depth: 0,
        }
    }

    /// A copy of the parser for a read that is dropped afterwards (`own_type_ahead`,
    /// `contract_clauses`): the position and every flag that steers the grammar, but none of the
    /// records that only grow as the source is parsed (`noncanonical`, `dyn_types`,
    /// `active_patterns`, `site_contracts`, the pending statement). Reading a type consults none
    /// of them, and the probe's additions to them are dropped with it. A clone copied them, so a
    /// probe cost as much as everything parsed before it and a source with many `dyn` types and
    /// many probes parsed in quadratic time (A24). Every field is named, so a new one cannot be
    /// left out silently.
    fn probe(&self) -> Self {
        let probe = Self {
            source: self.source,
            tokens: self.tokens,
            edition: self.edition,
            noncanonical: Vec::new(),
            noncanonical_replace: 0,
            type_remainder: self.type_remainder.clone(),
            type_trailing: self.type_trailing.clone(),
            position: self.position,
            previous_end: self.previous_end,
            nesting: self.nesting,
            in_routine: self.in_routine,
            in_entry_root: self.in_entry_root,
            ended_inline_body: None,
            ended_body: self.ended_body,
            in_parens: self.in_parens,
            stop_at_arm: self.stop_at_arm,
            stop_at_arrow: self.stop_at_arrow,
            active_patterns: BTreeMap::new(),
            last_active_pattern: None,
            other_active_patterns: Vec::new(),
            pattern_type_arrow: self.pattern_type_arrow,
            type_offside: self.type_offside,
            extern_signature: self.extern_signature,
            probing_own: self.probing_own,
            slice_context: self.slice_context,
            stop_at_slice_dotdot: self.stop_at_slice_dotdot,
            region_suffix: self.region_suffix,
            in_handler: self.in_handler,
            exception_arms: self.exception_arms,
            pending_statement: None,
            dyn_types: Vec::new(),
            aligned_statements: Vec::new(),
            uses_anonymous_unions: self.uses_anonymous_unions,
            contract_site: self.contract_site,
            method_body: self.method_body,
            site_contracts: Vec::new(),
            site_lambdas: self.site_lambdas,
            in_ensures: self.in_ensures,
            pending_window_borrows: Vec::new(),
            pipe_topics: Vec::new(),
            pattern_expr_memo: BTreeMap::new(),
            speculative_pattern_depth: 0,
        };
        #[cfg(test)]
        PROBES.with(|probes| {
            let (made, carried) = probes.get();
            let records = probe.noncanonical.len()
                + probe.dyn_types.len()
                + probe.aligned_statements.len()
                + probe.active_patterns.len()
                + probe.site_contracts.len()
                + usize::from(probe.pending_statement.is_some());
            probes.set((made + 1, carried + records));
        });
        probe
    }
}

#[cfg(test)]
thread_local! {
    /// The probes made (`Parser::probe`) and the records that they carried, which a unit test
    /// counts.
    static PROBES: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    /// Speculative expression parses on `pattern_expr_memo` misses (GA80).
    static SPECULATIVE_EXPR_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn note_speculative_expr_parse() {
    SPECULATIVE_EXPR_PARSES.with(|count| count.set(count.get() + 1));
}

impl Parser<'_> {
    fn current(&self) -> &Token {
        self.type_remainder
            .as_ref()
            .unwrap_or(&self.tokens[self.position])
    }

    fn remaining_tokens(&self) -> impl Iterator<Item = &Token> {
        std::iter::once(self.current())
            .chain(self.type_trailing.iter())
            .chain(self.tokens[self.position + 1..].iter())
    }

    fn at(&self, kind: &TokenKind) -> bool {
        std::mem::discriminant(&self.current().kind) == std::mem::discriminant(kind)
    }

    fn take(&mut self) -> Token {
        let token = self.current().clone();
        self.previous_end = token.span.end;
        if let Some(trailing) = self.type_trailing.take() {
            self.type_remainder = Some(trailing);
        } else if !self.at(&TokenKind::End) {
            self.position += 1;
            self.type_remainder = None;
        }
        token
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.at(kind) {
            self.take();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, description: &str) -> Result<Token, Diagnostic> {
        if self.at(kind) {
            Ok(self.take())
        } else {
            Err(self.error_of(
                DiagnosticKind::ExpectedToken,
                format!("expected {description}"),
            ))
        }
    }

    fn error_of(&self, kind: DiagnosticKind, message: impl Into<String>) -> Diagnostic {
        Diagnostic::of(kind, message, self.current().span)
    }

    fn enter(&mut self) -> Result<(), Diagnostic> {
        self.nesting += 1;
        if self.nesting > MAX_NESTING {
            Err(self.error_of(
                DiagnosticKind::SyntaxNestingTooDeep,
                format!("syntax nesting exceeds {MAX_NESTING}"),
            ))
        } else {
            Ok(())
        }
    }

    fn ident(&mut self) -> Result<Ident, Diagnostic> {
        if let TokenKind::Ident(text) = &self.current().kind {
            let result = Ident {
                text: text.clone(),
                span: self.current().span,
                provenance: Provenance::User,
            };
            self.take();
            Ok(result)
        } else {
            Err(self.error_of(DiagnosticKind::ExpectedIdentifier, "expected an identifier"))
        }
    }

    fn program(self) -> Result<Program, Diagnostic> {
        self.program_all(false).map_err(|errors| {
            errors
                .into_iter()
                .next()
                .expect("a failed parse has a diagnostic")
        })
    }

    fn take_doc(&mut self) -> Option<Documentation> {
        let mut documentation: Option<Documentation> = None;
        while let TokenKind::DocComment(_) = &self.current().kind {
            let token = self.take();
            let TokenKind::DocComment(text) = token.kind else {
                unreachable!()
            };
            if let Some(doc) = &mut documentation {
                doc.text.push('\n');
                doc.text.push_str(&text);
                doc.span = doc.span.through(token.span);
            } else {
                documentation = Some(Documentation {
                    text,
                    span: token.span,
                });
            }
        }
        documentation
    }

    fn doc_target(&self) -> bool {
        match &self.current().kind {
            TokenKind::Def
            | TokenKind::Extern
            | TokenKind::Record
            | TokenKind::Union
            | TokenKind::Type
            | TokenKind::Const
            | TokenKind::Class
            | TokenKind::And => true,
            TokenKind::At => self.literal_attribute_ahead(),
            TokenKind::Export => {
                self.tokens
                    .get(self.position + 1)
                    .is_some_and(|token| token.kind == TokenKind::Def)
                    || (self
                        .tokens
                        .get(self.position + 1)
                        .is_some_and(|token| token.kind == TokenKind::Const)
                        && self
                            .tokens
                            .get(self.position + 2)
                            .is_some_and(|token| token.kind == TokenKind::Def))
                    || (self.tokens.get(self.position + 1).is_some_and(
                        |token| matches!(&token.kind, TokenKind::Ident(name) if name == "pure"),
                    ) && self
                        .tokens
                        .get(self.position + 2)
                        .is_some_and(|token| token.kind == TokenKind::Def))
            }
            _ => self.pure_function_ahead(),
        }
    }

    fn program_all(mut self, recovering: bool) -> Result<Program, Vec<Diagnostic>> {
        let mut program = Program {
            source_kind: None,
            namespace: None,
            usings: Vec::new(),
            type_aliases: Vec::new(),
            constants: Vec::new(),
            externs: Vec::new(),
            extern_types: Vec::new(),
            extern_interfaces: Vec::new(),
            extern_classes: Vec::new(),
            extern_categories: Vec::new(),
            extern_protocols: Vec::new(),
            records: Vec::new(),
            unions: Vec::new(),
            functions: Vec::new(),
            classes: Vec::new(),
            instances: Vec::new(),
            active_patterns: Vec::new(),
            tests: Vec::new(),
            benches: Vec::new(),
            entry: None,
            dyn_types: Vec::new(),
            uses_anonymous_unions: false,
            cpu_attributes: Vec::new(),
            codegen_attributes: Vec::new(),
            effect_attributes: Vec::new(),
            trusted: Vec::new(),
            extern_counts: Vec::new(),
            c_layouts: Vec::new(),
            links: Vec::new(),
            weaks: Vec::new(),
            last_error: Vec::new(),
            returns_retained: Vec::new(),
            cfg_attributes: Vec::new(),
            noncanonical: Vec::new(),
            aliases: Vec::new(),
            declaration_starts: Vec::new(),
            aligned_statements: Vec::new(),
        };
        let mut signatures: BTreeMap<String, (SignatureDecl, Vec<Ident>)> = BTreeMap::new();
        let mut definitions: Vec<Definition> = Vec::new();
        let mut contracts_by_function: BTreeMap<String, (Vec<ContractClause>, usize)> =
            BTreeMap::new();
        let mut defined_names = BTreeSet::new();
        // E32: the `def`s under `@cfg`, which take no part in the checks of duplicate names above:
        // only those of one target meet (`Program::filter_cfg`), and the checker compares them.
        let mut conditional_functions: Vec<ConditionalFunction> = Vec::new();
        let mut signature_group = None;
        let mut definition_group = None;
        // Whether the group of the last `def rec` signature is a `const def rec` (D11).
        let mut constant_group = false;
        let mut pure_group = false;
        // The `@cfg` predicates of the declaration that began each group (E32): a declaration of
        // the other kind between two members of a group leaves them as they are.
        let mut signature_cfg: Vec<CfgPredicate> = Vec::new();
        let mut definition_cfg: Vec<CfgPredicate> = Vec::new();
        let mut diagnostics = Vec::new();
        let header = |parser: &mut Self, keyword: &str, diagnostics: &mut Vec<Diagnostic>| {
            if !parser.header_ahead(keyword) {
                return None;
            }
            match parser.header_declaration(keyword) {
                Ok(declaration) => Some(Ok(declaration)),
                Err(error) => {
                    diagnostics.push(error);
                    while !parser.at(&TokenKind::End) && !parser.newline_before_current() {
                        parser.take();
                    }
                    Some(Err(()))
                }
            }
        };
        if let Some(declaration) = header(&mut self, "namespace", &mut diagnostics) {
            program.namespace = declaration.ok();
        }
        while diagnostics.len() < MAX_UNIQUE_DIAGNOSTICS
            && let Some(mut cfg) = self.using_cfg()
            && let Some(declaration) = header(&mut self, "using", &mut diagnostics)
        {
            if let Ok(declaration) = declaration {
                let span = cfg
                    .first()
                    .map_or(declaration.span, |(_, span)| span.through(declaration.span));
                record_cfg(
                    &mut program.cfg_attributes,
                    &mut cfg,
                    CfgDeclaration::Using(program.usings.len()),
                    span,
                );
                program.usings.push(declaration);
            }
        }
        if !recovering && !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        while !self.at(&TokenKind::End) && diagnostics.len() < MAX_UNIQUE_DIAGNOSTICS {
            let start = self.position;
            self.contract_site = None;
            self.site_contracts.clear();
            self.site_lambdas = 0;
            // Whether this declaration is a `def` under `@cfg`, whose contract lines are its own.
            let mut conditional_site = false;
            let parsed = (|| -> Result<(), Diagnostic> {
                let doc = self.take_doc();
                if self.alias_ahead() {
                    if let Some(documentation) = &doc {
                        return Err(Diagnostic::of(
                            DiagnosticKind::MisplacedDocComment,
                            "doc comments attach to API declarations such as 'def', not to a builder alias",
                            documentation.span,
                        ));
                    }
                    let alias = self.alias_declaration(&program.aliases)?;
                    program.aliases.push(alias);
                    return Ok(());
                }
                let Attributes {
                    cpu,
                    codegen,
                    effects,
                    trusted,
                    counts,
                    c_layout,
                    packed,
                    soa,
                    newtype,
                    link,
                    weak,
                    last_error,
                    returns,
                    mut cfg,
                } = self.attributes()?;
                let column = self.column(self.current().span);
                let visibility = self.visibility()?;
                if let Some((_, span)) = returns
                    && !self.at(&TokenKind::Extern)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedReturnsRetainedAttribute,
                        "'@returns_retained' and '@returns_not_retained' apply to an extern function or a member of an extern class whose result is an Objective-C object",
                        span,
                    ));
                }
                if let Some(mark) = &c_layout
                    && !self.at(&TokenKind::Record)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedCLayoutAttribute,
                        "'@c_layout' applies to a record declaration",
                        mark.span,
                    ));
                }
                if let Some(mark) = &packed
                    && !self.at(&TokenKind::Record)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "'@packed' applies to a record declaration",
                        mark.span,
                    ));
                }
                if let Some(mark) = &soa
                    && !self.at(&TokenKind::Record)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "'@soa' applies to a record declaration",
                        mark.span,
                    ));
                }
                if let Some(mark) = &newtype
                    && !self.at(&TokenKind::Type)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InvalidNewtypeDeclaration,
                        "'@newtype' applies to a 'type' declaration",
                        mark.span,
                    ));
                }
                if let (Some(packed_mark), Some(c_mark)) = (&packed, &c_layout) {
                    let span = if packed_mark.at.start >= c_mark.at.start {
                        packed_mark.span
                    } else {
                        c_mark.span
                    };
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "a record cannot combine '@packed' and '@c_layout'; choose one layout",
                        span,
                    ));
                }
                if let (Some(soa_mark), Some(packed_mark)) = (&soa, &packed) {
                    let span = if soa_mark.at.start >= packed_mark.at.start {
                        soa_mark.span
                    } else {
                        packed_mark.span
                    };
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "a record cannot combine '@soa' and '@packed'; choose one layout",
                        span,
                    ));
                }
                if let (Some(soa_mark), Some(c_mark)) = (&soa, &c_layout) {
                    let span = if soa_mark.at.start >= c_mark.at.start {
                        soa_mark.span
                    } else {
                        c_mark.span
                    };
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "a record cannot combine '@soa' and '@c_layout'; choose one layout",
                        span,
                    ));
                }
                if let Some(mark) = &link
                    && !self.at(&TokenKind::Extern)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedLinkAttribute,
                        "'@link' applies to an extern function declaration with a link name or to an extern class; remove it or declare the function with extern \"symbol\"",
                        mark.span,
                    ));
                }
                if let Some(weak_span) = weak
                    && !self.at(&TokenKind::Extern)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedWeakAttribute,
                        "'@weak' applies to an extern function with a link name, an extern class, or a data symbol",
                        weak_span,
                    ));
                }
                if let Some(last_error_span) = last_error
                    && !self.at(&TokenKind::Extern)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedLastErrorAttribute,
                        "'@last_error' applies to an extern function declaration; remove it or declare the function with 'extern'",
                        last_error_span,
                    ));
                }
                if let Some(mark) = &trusted
                    && !self.at(&TokenKind::Extern)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::TrustedWrongTarget,
                        "'@trusted' applies to an extern declaration; remove it or declare the function with 'extern'",
                        mark.span,
                    ));
                }
                if let Some(count) = counts.first()
                    && !self.at(&TokenKind::Extern)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedCountAttribute,
                        "'@count' applies to an 'extern' function declaration",
                        count.span,
                    ));
                }
                if let Some(&(kind, span)) = codegen.first() {
                    let after_export = self.position + usize::from(self.at(&TokenKind::Export));
                    let modifier = self.tokens.get(after_export).is_some_and(|token| {
                        token.kind == TokenKind::Const
                            || matches!(&token.kind, TokenKind::Ident(name) if name == "pure")
                    });
                    if self
                        .tokens
                        .get(after_export)
                        .is_some_and(|token| token.kind == TokenKind::Extern)
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ExpectedToken,
                            format!(
                                "an extern function has no body; remove '{}'",
                                kind.display()
                            ),
                            span,
                        ));
                    }
                    if self.literal_attribute_ahead()
                        || !self
                            .tokens
                            .get(after_export + usize::from(modifier))
                            .is_some_and(|token| token.kind == TokenKind::Def)
                    {
                        return Err(Self::misplaced_codegen_attribute(kind, span));
                    }
                }
                if let Some(&(kind, span)) = effects.first() {
                    let after_export = self.position + usize::from(self.at(&TokenKind::Export));
                    let modifier = self.tokens.get(after_export).is_some_and(|token| {
                        token.kind == TokenKind::Const
                            || matches!(&token.kind, TokenKind::Ident(name) if name == "pure")
                    });
                    if self
                        .tokens
                        .get(after_export)
                        .is_some_and(|token| token.kind == TokenKind::Extern)
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::EffectAttributeOnExtern,
                            format!(
                                "an extern function has no body to check; remove '@{}'",
                                kind.name()
                            ),
                            span,
                        ));
                    }
                    if !self
                        .tokens
                        .get(after_export + usize::from(modifier))
                        .is_some_and(|token| token.kind == TokenKind::Def)
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::EffectAttributeMisplaced,
                            format!(
                                "'@{}' applies to the 'def' signature of a top-level function",
                                kind.name()
                            ),
                            span,
                        ));
                    }
                }
                if let Some(documentation) = &doc {
                    if !self.doc_target() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::MisplacedDocComment,
                            "doc comments attach to API declarations such as 'def', not to implementations or expressions",
                            documentation.span,
                        ));
                    }
                }
                if cpu.is_some()
                    && (self.constant_function_ahead()
                        || (self.at(&TokenKind::Export)
                            && self
                                .tokens
                                .get(self.position + 1)
                                .is_some_and(|token| token.kind == TokenKind::Const)))
                {
                    return Err(self.error_of(DiagnosticKind::CpuAttributeOnConstDef,
                        "'@cpu' cannot apply to a 'const def'; the compiler evaluates it once, for no CPU level",
                    ));
                }
                let cpu_definition = self.position + usize::from(self.at(&TokenKind::Export));
                if cpu.is_some()
                    && !self
                        .tokens
                        .get(cpu_definition)
                        .is_some_and(|token| token.kind == TokenKind::Def)
                    && !(self.tokens.get(cpu_definition).is_some_and(
                        |token| matches!(&token.kind, TokenKind::Ident(name) if name == "pure"),
                    ) && self
                        .tokens
                        .get(cpu_definition + 1)
                        .is_some_and(|token| token.kind == TokenKind::Def))
                {
                    return Err(self.error_of(
                        DiagnosticKind::MisplacedCpuAttribute,
                        "'@cpu' applies to the 'def' signature of a top-level function",
                    ));
                }
                if self.literal_attribute_ahead() {
                    let mut declaration = self.literal_declaration(visibility)?;
                    declaration.doc = doc;
                    let index = CfgDeclaration::Constant(program.constants.len());
                    record_cfg(
                        &mut program.cfg_attributes,
                        &mut cfg,
                        index,
                        self.extent(start),
                    );
                    program.constants.push(declaration);
                    return Ok(());
                }
                if self.eat(&TokenKind::Extern) {
                match self.extern_declaration(doc, visibility, column, &|name| {
                    cfg.is_empty() && (defined_names.contains(name) || signatures.contains_key(name))
                })? {
                    ExternDeclaration::Class(mut declaration) => {
                        // M24: `@link` and `@weak` name the class object that a plain `extern
                        // class` imports; an `extern class export` defines its class.
                        let export = declaration.export.is_some();
                        Self::objc_declaration_attributes(
                            if export {
                                "an 'extern class export'"
                            } else {
                                "an 'extern class'"
                            },
                            link.as_ref().filter(|_| export).map(|mark| mark.span),
                            if export { weak } else { None },
                            last_error,
                            counts.first().map(|count| count.span),
                            returns.map(|(_, span)| span),
                            trusted.as_ref().and_then(|mark| mark.first),
                        )?;
                        declaration.trusted = trusted.map(|mark| mark.span);
                        declaration.weak = weak;
                        if let Some(mark) = link {
                            program.links.push(LinkAttribute {
                                target: declaration.name.clone(),
                                kind: mark.kind,
                                library: mark.library,
                                span: mark.span,
                                name_span: mark.name_span,
                            });
                        }
                        let index = CfgDeclaration::ExternClass(program.extern_classes.len());
                        record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                        program.extern_classes.push(*declaration)
                    }
                    ExternDeclaration::Category(mut declaration) => {
                        Self::objc_declaration_attributes(
                            "an 'extern category'",
                            link.as_ref().map(|mark| mark.span),
                            weak,
                            last_error,
                            counts.first().map(|count| count.span),
                            returns.map(|(_, span)| span),
                            trusted.as_ref().and_then(|mark| mark.first),
                        )?;
                        declaration.trusted = trusted.map(|mark| mark.span);
                        let index = CfgDeclaration::ExternCategory(program.extern_categories.len());
                        record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                        program.extern_categories.push(*declaration)
                    }
                    ExternDeclaration::Protocol(mut declaration) => {
                        Self::objc_declaration_attributes(
                            "an 'extern protocol'",
                            link.as_ref().map(|mark| mark.span),
                            weak,
                            last_error,
                            counts.first().map(|count| count.span),
                            returns.map(|(_, span)| span),
                            trusted.as_ref().and_then(|mark| mark.first),
                        )?;
                        declaration.trusted = trusted.map(|mark| mark.span);
                        let index = CfgDeclaration::ExternProtocol(program.extern_protocols.len());
                        record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                        program.extern_protocols.push(*declaration)
                    }
                    ExternDeclaration::Interface(mut declaration) => {
                        if let Some((_, span)) = returns {
                            return Err(Diagnostic::of(
                                DiagnosticKind::MisplacedReturnsRetainedAttribute,
                                "'@returns_retained' and '@returns_not_retained' apply to an extern function or a member of an extern class whose result is an Objective-C object",
                                span,
                            ));
                        }
                        if let Some(mark) = &link {
                            return Err(Diagnostic::of(
                                DiagnosticKind::MisplacedLinkAttribute,
                                "'@link' applies to an extern function declaration with a link name or to an extern class; remove it or declare the function with extern \"symbol\"",
                                mark.span,
                            ));
                        }
                        if let Some(weak_span) = weak {
                            return Err(Diagnostic::of(
                                DiagnosticKind::MisplacedWeakAttribute,
                                "'@weak' applies to an extern function with a link name, an extern class, or a data symbol",
                                weak_span,
                            ));
                        }
                        if let Some(last_error_span) = last_error {
                            return Err(Diagnostic::of(
                                DiagnosticKind::MisplacedLastErrorAttribute,
                                "'@last_error' applies to an extern function declaration; remove it or declare the function with 'extern'",
                                last_error_span,
                            ));
                        }
                        if let Some(count) = counts.first() {
                            return Err(Diagnostic::of(
                                DiagnosticKind::MisplacedCountAttribute,
                                "'@count' applies to an 'extern' function declaration or a method inside an 'extern interface', not the 'extern interface' header itself",
                                count.span,
                            ));
                        }
                        if let Some(mark) = trusted {
                            if let Some(first) = mark.first {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::TrustedInterfaceProperty,
                                    "'@trusted' on an 'extern interface' takes no properties; write '@trusted' alone",
                                    first,
                                ));
                            }
                            declaration.trusted = Some(mark.span);
                            program.trusted.push(TrustedAttribute {
                                target: declaration.name.clone(),
                                properties: 0,
                                span: mark.span,
                            });
                        }
                        let index = CfgDeclaration::ExternInterface(program.extern_interfaces.len());
                        record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                        program.extern_interfaces.push(*declaration)
                    }
                    ExternDeclaration::Type(declaration) => {
                        if let Some((_, span)) = returns {
                            return Err(Diagnostic::of(
                                DiagnosticKind::MisplacedReturnsRetainedAttribute,
                                "'@returns_retained' and '@returns_not_retained' apply to an extern function or a member of an extern class whose result is an Objective-C object",
                                span,
                            ));
                        }
                        if let Some(mark) = &link {
                            return Err(Diagnostic::of(
                                DiagnosticKind::MisplacedLinkAttribute,
                                "'@link' applies to an extern function declaration with a link name or to an extern class; remove it or declare the function with extern \"symbol\"",
                                mark.span,
                            ));
                        }
                        if let Some(weak_span) = weak {
                            return Err(Diagnostic::of(
                                DiagnosticKind::MisplacedWeakAttribute,
                                "'@weak' applies to an extern function with a link name, an extern class, or a data symbol",
                                weak_span,
                            ));
                        }
                        if let Some(last_error_span) = last_error {
                            return Err(Diagnostic::of(
                                DiagnosticKind::MisplacedLastErrorAttribute,
                                "'@last_error' applies to an extern function declaration; remove it or declare the function with 'extern'",
                                last_error_span,
                            ));
                        }
                        if let Some(count) = counts.first() {
                            return Err(Diagnostic::of(
                                DiagnosticKind::MisplacedCountAttribute,
                                "'@count' applies to an 'extern' function declaration, not an 'extern type'",
                                count.span,
                            ));
                        }
                        if let Some(mark) = trusted {
                            if let Some(first) = mark.first {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::TrustedTypeProperty,
                                    "'@trusted' on an extern type takes no properties; write '@trusted' alone",
                                    first,
                                ));
                            }
                            program.trusted.push(TrustedAttribute {
                                target: declaration.name.clone(),
                                properties: 0,
                                span: mark.span,
                            });
                        }
                        let index = CfgDeclaration::ExternType(program.extern_types.len());
                        record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                        program.extern_types.push(declaration)
                    }
                    ExternDeclaration::Function(signature) => {
                        if let Some((retained, span)) = returns {
                            if signature.view || signature.data.is_some() {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::MisplacedReturnsRetainedAttribute,
                                    "'@returns_retained' and '@returns_not_retained' apply to an extern function or a member of an extern class whose result is an Objective-C object",
                                    span,
                                ));
                            }
                            program.returns_retained.push(OwnershipAttribute {
                                target: signature.name.clone(),
                                retained,
                                span,
                            });
                        }
                        if let Some(_access) = signature.data {
                            if let Some(last_error_span) = last_error {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::MisplacedLastErrorAttribute,
                                    "'@last_error' applies to an extern function declaration; remove it or declare the function with 'extern'",
                                    last_error_span,
                                ));
                            }
                            if let Some(count) = counts.first() {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::MisplacedCountAttribute,
                                    "'@count' applies to an 'extern' function declaration, not a data symbol",
                                    count.span,
                                ));
                            }
                            if let Some(mark) = &trusted
                                && let Some(first) = mark.first
                            {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::TrustedViewProperty,
                                    "'@trusted' on a data symbol takes no properties; the compiler knows its effects",
                                    first,
                                ));
                            }
                        } else if signature.view {
                            if let Some(last_error_span) = last_error {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::MisplacedLastErrorAttribute,
                                    "'@last_error' applies to an extern function declaration; remove it or declare the function with 'extern'",
                                    last_error_span,
                                ));
                            }
                            if let Some(mark) = &link {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::MisplacedLinkAttribute,
                                    "'@link' applies to an extern function declaration with a link name or to an extern class; remove it or declare the function with extern \"symbol\"",
                                    mark.span,
                                ));
                            }
                            if let Some(weak_span) = weak {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::MisplacedWeakAttribute,
                                    "'@weak' applies to an extern function with a link name, an extern class, or a data symbol",
                                    weak_span,
                                ));
                            }
                            if let Some(count) = counts.first() {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::MisplacedCountAttribute,
                                    "'@count' applies to an 'extern' function declaration, not an 'extern view'",
                                    count.span,
                                ));
                            }
                            if let Some(mark) = &trusted
                                && let Some(first) = mark.first
                            {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::TrustedViewProperty,
                                    "'@trusted' on an extern view takes no properties; the compiler knows its effects",
                                    first,
                                ));
                            }
                        }
                        if let Some(mark) = &trusted
                            && let Some(weak_span) = weak
                            && let Some(no_trap_bit) = crate::syntax::trusted_property_bit("no_trap")
                            && mark.properties & no_trap_bit != 0
                        {
                            return Err(Diagnostic::of(
                                DiagnosticKind::TrustedNoTrapWeak,
                                "'@trusted no_trap' contradicts '@weak': a call of a missing weak symbol traps",
                                weak_span,
                            ));
                        }
                        if let Some(mark) = &trusted
                            && last_error.is_some()
                            && let Some(pure_span) = mark.pure_span
                        {
                            return Err(Diagnostic::of(
                                DiagnosticKind::TrustedPureLastError,
                                "'@last_error' reads the calling thread's error state, so the extern cannot be '@trusted pure'; remove 'pure'",
                                pure_span,
                            ));
                        }
                        if let Some(mark) = trusted {
                            program.trusted.push(TrustedAttribute {
                                target: signature.name.clone(),
                                properties: if signature.view || signature.data.is_some() {
                                    0
                                } else {
                                    mark.properties
                                },
                                span: mark.span,
                            });
                        }
                        for count in counts {
                            program.extern_counts.push(CountAttribute {
                                target: signature.name.clone(),
                                position: count.position,
                                length: count.length,
                                span: count.span,
                            });
                        }
                        if let Some(mark) = link {
                            program.links.push(LinkAttribute {
                                target: signature.name.clone(),
                                kind: mark.kind,
                                library: mark.library,
                                span: mark.span,
                                name_span: mark.name_span,
                            });
                        }
                        if let Some(weak_span) = weak {
                            program.weaks.push(WeakAttribute {
                                target: signature.name.clone(),
                                span: weak_span,
                            });
                        }
                        if let Some(last_error_span) = last_error {
                            program.last_error.push(LastErrorAttribute {
                                target: signature.name.clone(),
                                span: last_error_span,
                            });
                        }
                        if cfg.is_empty() {
                            defined_names.insert(signature.name.text.clone());
                        }
                        let index = CfgDeclaration::Extern(program.externs.len());
                        record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                        program.externs.push(signature);
                    }
                }
                self.eat(&TokenKind::Semicolon);
            } else if self.eat(&TokenKind::Type) {
                let mut declaration =
                    self.type_alias(visibility, column, newtype.map(|mark| mark.span))?;
                declaration.doc = doc;
                let index = CfgDeclaration::TypeAlias(program.type_aliases.len());
                record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                program.type_aliases.push(declaration);
            } else if self.at(&TokenKind::Const) && !self.constant_function_ahead() {
                self.take();
                let mut declaration = self.const_declaration(visibility)?;
                declaration.doc = doc;
                let index = CfgDeclaration::Constant(program.constants.len());
                record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                program.constants.push(declaration);
            } else if self.at(&TokenKind::Test) {
                let declaration = self.test_declaration()?;
                let index = CfgDeclaration::Test(program.tests.len());
                record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                program.tests.push(declaration);
            } else if self.at(&TokenKind::Bench) {
                let declaration = self.bench_declaration()?;
                let index = CfgDeclaration::Bench(program.benches.len());
                record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                program.benches.push(declaration);
            } else if self.eat(&TokenKind::Union) {
                let mut declaration = self.union_declaration(visibility, column)?;
                declaration.doc = doc;
                let index = CfgDeclaration::Union(program.unions.len());
                record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                program.unions.push(declaration);
            } else if self.eat(&TokenKind::Record) {
                let name = self.ident()?;
                let parameters = self.type_parameters()?;
                let regions = if self.region_list_ahead() { self.region_list()? } else { Vec::new() };
                self.expect(&TokenKind::LeftBrace, "'{' after the record name")?;
                let fields = self.record_fields(packed.is_some())?;
                let derives = self.derives()?;
                if let Some(mark) = c_layout {
                    program.c_layouts.push(CLayoutAttribute {
                        target: name.clone(),
                        pack: mark.pack,
                        span: mark.span,
                    });
                }
                let index = CfgDeclaration::Record(program.records.len());
                record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                program.records.push(RecordDecl {
                    doc,
                    visibility,
                    packed: packed.map(|mark| (mark.width, mark.span)),
                    soa: soa.map(|mark| mark.span),
                    name,
                    parameters,
                    regions,
                    fields,
                    derives,
                });
            } else if self.eat(&TokenKind::Class) {
                let superclasses = self.constraints()?;
                let name = self.ident()?;
                let mut parameters = self.angle_list(Self::class_parameter)?;
                if parameters.len() != 1 {
                    return Err(self.error_of(DiagnosticKind::ClassNeedsOneTypeParameter, "a type class requires exactly one type parameter, as in class C<'a>"));
                }
                let (variable, kind) = parameters.remove(0);
                self.expect(&TokenKind::LeftBrace, "'{' after the class parameter")?;
                let mut methods = Vec::new();
                let mut defaults = Vec::new();
                while !self.eat(&TokenKind::RightBrace) {
                    if let Some((kind, span)) = self.codegen_attribute()? {
                        return Err(Self::misplaced_codegen_attribute(kind, span));
                    }
                    let method_doc = self.take_doc();
                    if self.cfg_ahead() {
                        return Err(self.misplaced_cfg_here("a member of a class"));
                    }
                    let column = self.column(self.current().span);
                    let pure = self.pure_function_ahead();
                    if pure { self.position += 1; }
                    if self.eat(&TokenKind::Def) {
                        let method = self.member_ident()?;
                        self.type_colon("'::' before the method type")?;
                        let mut signature = self.signature(method.clone(), false, column, pure)?;
                        signature.doc = method_doc;
                        if self.eat(&TokenKind::Equal) {
                            let body = if self.at(&TokenKind::Backslash) { self.explicit_lambda()? } else { self.body_expression()? };
                            defaults.push(Definition { name: method, pure, recursion: None, parameters: Vec::new(), body });
                        }
                        methods.push(signature);
                    } else {
                        if let Some(documentation) = method_doc {
                            return Err(Diagnostic::of(DiagnosticKind::MisplacedDocComment, "doc comments attach to a class method's 'def', not its implementation", documentation.span));
                        }
                        defaults.push(self.instance_method()?);
                    }
                    self.eat(&TokenKind::Semicolon);
                }
                let index = CfgDeclaration::Class(program.classes.len());
                record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                program.classes.push(ClassDecl {
                    doc,
                    name,
                    variable,
                    kind,
                    superclasses,
                    methods,
                    defaults,
                });
            } else if self.eat(&TokenKind::Instance) {
                let constraints = self.constraints()?;
                let class = self.qualified_ident()?;
                let mut arguments = self.angle_list(Self::type_expr)?;
                let (ty, extra_args) = match class.text.as_str() {
                    "Iterator" => {
                        if arguments.len() != 2 {
                            return Err(self.error_of(
                                DiagnosticKind::ExpectedSingleTypeArgument,
                                "Iterator instances take two type arguments: Iterator<Self, Item>",
                            ));
                        }
                        let ty = arguments.remove(0);
                        (ty, arguments)
                    }
                    "Index" | "IndexMut" => {
                        if arguments.len() != 3 {
                            return Err(self.error_of(
                                DiagnosticKind::ExpectedSingleTypeArgument,
                                "Index and IndexMut instances take three type arguments: Index<Self, Key, Output>",
                            ));
                        }
                        let ty = arguments.remove(0);
                        (ty, arguments)
                    }
                    "IndexBorrowMut" => {
                        if arguments.len() != 3 {
                            return Err(self.error_of(
                                DiagnosticKind::ExpectedSingleTypeArgument,
                                "IndexBorrowMut instances take three type arguments: IndexBorrowMut<Self, Key, Output>",
                            ));
                        }
                        let ty = arguments.remove(0);
                        (ty, arguments)
                    }
                    "AddAssign" | "SubAssign" | "MulAssign" | "DivAssign" | "RemAssign" => {
                        if arguments.len() != 2 {
                            return Err(self.error_of(
                                DiagnosticKind::ExpectedSingleTypeArgument,
                                "AddAssign, SubAssign, MulAssign, DivAssign and RemAssign instances take two type arguments: AddAssign<Target, Rhs>",
                            ));
                        }
                        let ty = arguments.remove(0);
                        (ty, arguments)
                    }
                    "Add" | "Sub" | "Mul" | "Div" | "Rem" | "Pow" => {
                        if arguments.len() != 1 && arguments.len() != 3 {
                            return Err(self.error_of(
                                DiagnosticKind::ExpectedSingleTypeArgument,
                                "Add, Sub, Mul, Div, Rem and Pow instances take one type argument, or three: Add<Left, Right, Output>",
                            ));
                        }
                        let ty = arguments.remove(0);
                        (ty, arguments)
                    }
                    "Neg" => {
                        if arguments.len() != 1 && arguments.len() != 2 {
                            return Err(self.error_of(
                                DiagnosticKind::ExpectedSingleTypeArgument,
                                "Neg instances take one type argument, or two: Neg<Self, Output>",
                            ));
                        }
                        let ty = arguments.remove(0);
                        (ty, arguments)
                    }
                    _ => {
                        if arguments.len() != 1 {
                            return Err(self.error_of(
                                DiagnosticKind::ExpectedSingleTypeArgument,
                                "expected exactly one type argument",
                            ));
                        }
                        (arguments.remove(0), Vec::new())
                    }
                };
                self.expect(&TokenKind::LeftBrace, "'{' after the instance type")?;
                let mut methods = Vec::new();
                while !self.eat(&TokenKind::RightBrace) {
                    if let Some((kind, span)) = self.codegen_attribute()? {
                        return Err(Self::misplaced_codegen_attribute(kind, span));
                    }
                    if self.cfg_ahead() {
                        return Err(self.misplaced_cfg_here("a method of an instance"));
                    }
                    methods.push(self.instance_method()?);
                    self.eat(&TokenKind::Semicolon);
                }
                let index = CfgDeclaration::Instance(program.instances.len());
                record_cfg(&mut program.cfg_attributes, &mut cfg, index, self.extent(start));
                program.instances.push(InstanceDecl {
                    class,
                    ty,
                    extra_args,
                    constraints,
                    methods,
                });
            } else if self.at(&TokenKind::Let)
                && self.tokens.get(self.position + if self.tokens.get(self.position + 1).is_some_and(|token| token.kind == TokenKind::Rec) { 2 } else { 1 }).is_some_and(|token|
                    matches!(&token.kind, TokenKind::Ident(name) if signatures.contains_key(name) && !defined_names.contains(name)))
            {
                if let Some(&(_, span)) = cfg.first() {
                    return Err(Self::misplaced_cfg(span, "a 'let' implementation; write the body after '=' on the 'def' signature, as in 'def f :: T = \\x -> ...'"));
                }
                self.take();
                let recursive = self.eat(&TokenKind::Rec);
                let name = self.ident()?;
                if defined_names.contains(&name.text) {
                    return Err(Diagnostic::of(DiagnosticKind::DuplicateFunctionDefinition, "duplicate function definition", name.span));
                }
                self.expect(&TokenKind::Equal, "'=' before the anonymous function")?;
                let body = self.body_expression()?;
                if !matches!(body.kind, ExprKind::Lambda(..)) {
                    return Err(Diagnostic::of(DiagnosticKind::LetFunctionNeedsLambda, "a declared top-level 'let' function needs a lambda such as '\\x -> \\y -> x + y'", body.span));
                }
                let recursion = recursive.then(|| name.text.clone());
                definition_group = recursion.clone();
                defined_names.insert(name.text.clone());
                definitions.push(Definition { name, pure: false, recursion, parameters: Vec::new(), body });
                self.eat(&TokenKind::Semicolon);
            } else if self.at(&TokenKind::Fn) || self.at(&TokenKind::Def) || self.at(&TokenKind::Export) || self.at(&TokenKind::And) || self.constant_function_ahead() || self.pure_function_ahead() {
                let export = self.current().span;
                let exported = self.eat(&TokenKind::Export);
                if exported && self.at(&TokenKind::Extern) { return Err(Diagnostic::of(DiagnosticKind::ExportOnExternDeclaration, "extern declarations cannot be exported", export)); }
                if exported && self.at(&TokenKind::Private) {
                    return Err(Self::private_export(export.through(self.current().span)));
                }
                let constant_span = self.current().span;
                let constant = self.eat(&TokenKind::Const);
                if constant && !self.at(&TokenKind::Def) {
                    return Err(Self::misplaced_const(constant_span));
                }
                let pure = self.pure_function_ahead();
                if pure {
                    self.position += 1;
                }
                let declaration = self.eat(&TokenKind::Def);
                let continuation = self.eat(&TokenKind::And);
                if !declaration && !continuation {
                    self.expect(&TokenKind::Fn, "'def', 'fn', 'record', or 'union'")?;
                }
                let recursive = !continuation && self.eat(&TokenKind::Rec);
                let name = self.function_name()?;
                let typed_continuation = !declaration
                    && continuation
                    && (self.at(&TokenKind::DoubleColon)
                        || self.at(&TokenKind::Colon)
                        || self.region_list_ahead()
                        || self.at(&TokenKind::Less));
                let declaration = declaration || typed_continuation;
                // E32: a declaration of an active pattern that an earlier declaration of the
                // name (under another `@cfg`) declared keeps the cases that it writes.
                if let Some(pattern) = self.last_active_pattern.take()
                    && declaration
                    && self
                        .active_patterns
                        .get(&pattern.function)
                        .is_some_and(|first| first.cases[0].span != pattern.cases[0].span)
                {
                    self.other_active_patterns.push(pattern);
                }
                if !declaration && self.at(&TokenKind::Less) {
                    return Err(self.error_of(
                        DiagnosticKind::SignatureUsesDef,
                        "declare type and const parameters on 'def', as in 'def name<const N: i64> :: ...'",
                    ));
                }
                if doc.is_some() && !declaration {
                    return Err(self.error_of(DiagnosticKind::MisplacedDocComment, "doc comments attach to typed declarations, not to implementations"));
                }
                let multiple_cases = self.active_patterns.get(&name.text).is_some_and(|active| active.cases.len() > 1);
                if multiple_cases && !declaration {
                    return Err(self.error_of(DiagnosticKind::MalformedMultiCaseActivePattern, "multi-case active patterns use 'def (|First|Second|) :: Input -> 'T = \\value -> ...'"));
                }
                let group = if declaration { &mut signature_group } else { &mut definition_group };
                let group_cfg = if declaration { &mut signature_cfg } else { &mut definition_cfg };
                let recursion = if continuation {
                    Some(group.clone().ok_or_else(|| Diagnostic::of(DiagnosticKind::AndWithoutRecursiveGroup, "'and' requires a preceding recursive declaration or definition", name.span,
                    ))?)
                } else {
                    recursive.then(|| name.text.clone())
                };
                *group = recursion.clone();
                // E32: an `and` continues the `@cfg` of the first declaration of its group.
                let predicates = if continuation {
                    if let Some(&(_, span)) = cfg.first() {
                        return Err(Self::misplaced_cfg(span, "an 'and' declaration; the '@cfg' of the first declaration of a 'rec' group applies to the whole group"));
                    }
                    group_cfg.clone()
                } else {
                    *group_cfg = cfg.iter().map(|(predicate, _)| predicate.clone()).collect();
                    group_cfg.clone()
                };
                if !declaration && !predicates.is_empty() {
                    return Err(match cfg.first() {
                        Some(&(_, span)) => Self::misplaced_cfg(span, "an implementation after 'fn'; write the body after '=' on the 'def' signature, as in 'def f :: T = \\x -> ...'"),
                        None => Diagnostic::of(DiagnosticKind::MisplacedCfgAttribute, "the functions of a 'rec' group under '@cfg' are declared with their bodies, as in 'and g :: T = \\x -> ...'", name.span),
                    });
                }
                let conditional = !predicates.is_empty();
                if declaration {
                    let type_parameters = self.function_type_parameters()?;
                    let regions = if self.at(&TokenKind::LeftBrace) { self.region_list()? } else { Vec::new() };
                    self.type_colon("'::' after the declaration name")?;
                    let mut signature = self.signature(name.clone(), exported, column, if continuation { pure_group } else { pure })?;
                    signature.doc = doc;
                    signature.regions = regions;
                    signature.recursion = recursion.clone();
                    signature.visibility = visibility;
                    signature.constant = if continuation { constant_group } else { constant };
                    constant_group = signature.constant;
                    pure_group = signature.pure;
                    if !conditional && (signatures.contains_key(&name.text) || plain_extern(&program, &name.text).is_some()) {
                        let first = signatures
                            .get(&name.text)
                            .map(|(sig, _)| sig.name.span)
                            .or_else(|| plain_extern(&program, &name.text).map(|signature| signature.name.span));
                        return Err(duplicate_function(
                            DiagnosticKind::DuplicateFunctionSignature,
                            "duplicate function signature",
                            &name,
                            first,
                        ));
                    }
                    if self.at(&TokenKind::DoubleColon) {
                        return Err(self.error_of(DiagnosticKind::SignatureUsesDef, "use 'def name :: ...' for a signature; 'fn' introduces its implementation"));
                    }
                    let mut conditional_definition = None;
                    if self.eat(&TokenKind::Equal) {
                        if !conditional && defined_names.contains(&name.text) {
                            let first = first_definition(&definitions, &program.functions, &name);
                            return Err(duplicate_function(
                            DiagnosticKind::DuplicateFunctionDefinition,
                            "duplicate function definition",
                            &name,
                            first,
                        ));
                        }
                        // A21: the body's first lines may be contract lines.
                        self.contract_site = Some(self.position);
                        let body = if self.at(&TokenKind::Backslash) {
                            self.explicit_lambda()?
                        } else {
                            self.body_expression()?
                        };
                        definition_group = recursion.clone();
                        definition_cfg = predicates.clone();
                        let definition = Definition { name: name.clone(), pure, recursion, parameters: Vec::new(), body };
                        if conditional {
                            conditional_definition = Some(definition);
                        } else {
                            defined_names.insert(name.text.clone());
                            definitions.push(definition);
                        }
                    } else if multiple_cases {
                        return Err(self.error_of(DiagnosticKind::MalformedMultiCaseActivePattern, "multi-case active patterns require an inline lambda and the implicit result type 'T"));
                    } else if typed_continuation {
                        return Err(self.error_of(DiagnosticKind::TypedAndNeedsBody, "a typed 'and' declaration requires '= ...'"));
                    } else if let Some(&(_, span)) = cfg.first() {
                        return Err(Self::misplaced_cfg(span, "a 'def' signature without its body; write the body after '=', as in 'def f :: T = \\x -> ...'"));
                    }
                    if let Some(levels) = cpu {
                        program.cpu_attributes.push(CpuAttribute { function: name.clone(), levels });
                    }
                    for &(kind, span) in &codegen {
                        program.codegen_attributes.push(CodegenAttribute { function: name.clone(), kind, span });
                    }
                    for &(kind, span) in &effects {
                        program.effect_attributes.push(EffectAttribute { function: name.clone(), kind, span });
                    }
                    match conditional_definition {
                        Some(definition) => {
                            conditional_functions.push(ConditionalFunction {
                                signature,
                                type_parameters,
                                definition,
                                contracts: (Vec::new(), 0),
                                predicates,
                                span: self.extent(start),
                            });
                            conditional_site = true;
                        }
                        None => {
                            signatures.insert(name.text.clone(), (signature, type_parameters));
                        }
                    }
                    self.eat(&TokenKind::Semicolon);
                    return Ok(());
                }
                if defined_names.contains(&name.text) {
                    let first = first_definition(&definitions, &program.functions, &name);
                    return Err(duplicate_function(
                            DiagnosticKind::DuplicateFunctionDefinition,
                            "duplicate function definition",
                            &name,
                            first,
                        ));
                }
                if !self.at(&TokenKind::LeftParen) {
                    if exported {
                        return Err(self.error_of(DiagnosticKind::ExportOnImplementation, "put 'export' on the function signature"));
                    }
                    let mut definition = self.definition(name, true)?;
                    definition.recursion = recursion;
                    defined_names.insert(definition.name.text.clone());
                    definitions.push(definition);
                    self.eat(&TokenKind::Semicolon);
                    return Ok(());
                }
                self.expect(&TokenKind::LeftParen, "'(' after the function name")?;
                let parameters = self.parameters(TokenKind::RightParen)?;
                self.expect(&TokenKind::Arrow, "'->' and an explicit return type")?;
                let outer = std::mem::replace(&mut self.region_suffix, false);
                let result = self.type_expr()?;
                self.region_suffix = outer;
                let body = self.block()?;
                defined_names.insert(name.text.clone());
                program.functions.push(FunctionDecl {
                    doc: None,
                    name,
                    type_parameters: Vec::new(),
                    regions: Vec::new(),
                    recursion,
                    visibility: Visibility::Public,
                    exported,
                    constant: false,
                    pure: false,
                    parameters,
                    result,
                    constraints: Vec::new(),
                    body,
                    contracts: Vec::new(),
                });
            } else {
                if let Some(&(_, span)) = cfg.first() {
                    if self.at(&TokenKind::End) {
                        return Err(Diagnostic::of(DiagnosticKind::MisplacedCfgAttribute, "'@cfg' must be followed by the declaration that it applies to, such as 'def', 'record' or 'extern'", span));
                    }
                    if self.header_ahead("namespace") {
                        return Err(Self::misplaced_cfg(span, "a namespace declaration"));
                    }
                    if self.alias_ahead() {
                        return Err(Self::misplaced_cfg(span, "a builder alias"));
                    }
                    if self.at(&TokenKind::Pipe) {
                        return Err(Self::misplaced_cfg(span, "a union case"));
                    }
                    if matches!(self.current().kind, TokenKind::DocComment(_)) {
                        return Err(self.error_of(DiagnosticKind::MisplacedDocComment, "write the doc comment above the attributes of its declaration, before '@cfg'"));
                    }
                }
                if self.header_ahead("namespace") {
                    return Err(self.error_of(DiagnosticKind::MisplacedNamespaceDeclaration,
                        "a namespace declaration must be the first declaration of the file, on its own line",
                    ));
                }
                if self.header_ahead("using") {
                    return Err(self.error_of(DiagnosticKind::MisplacedUsingDeclaration,
                        "using declarations belong at the top of the file, after the namespace declaration and before other declarations",
                    ));
                }
                if matches!(&self.current().kind, TokenKind::Ident(name) if name == "module")
                    && matches!(
                        self.tokens.get(self.position + 1).map(|token| &token.kind),
                        Some(TokenKind::Ident(_))
                    )
                {
                    return Err(self.error_of(DiagnosticKind::ModuleDeclarationUnsupported,
                        "module declarations are not supported; each .tz, .tt, or .tc file is one module named after its filename, and 'namespace' chooses its namespace",
                    ));
                }
                if let Some(&(_, span)) = cfg.first()
                    && !self.at(&TokenKind::At)
                {
                    return Err(Self::misplaced_cfg(span, "a statement or expression"));
                }
                program.entry = Some(self.entry()?);
            }
                Ok(())
            })();
            // A21: the contract lines belong to the definition that this declaration made.
            if parsed.is_ok() && !self.site_contracts.is_empty() {
                let contracts = (std::mem::take(&mut self.site_contracts), self.site_lambdas);
                if conditional_site && let Some(function) = conditional_functions.last_mut() {
                    function.contracts = contracts;
                } else if let Some(definition) = definitions.last() {
                    contracts_by_function.insert(definition.name.text.clone(), contracts);
                }
            }
            if let Err(error) = parsed {
                let resume = error.span.start.min(self.current().span.start);
                diagnostics.push(error);
                if !recovering {
                    return Err(diagnostics);
                }
                self.recover_top_level_boundary(start, resume);
                signature_group = None;
                definition_group = None;
                constant_group = false;
                pure_group = false;
                signature_cfg.clear();
                definition_cfg.clear();
            } else if program.entry.is_some() {
                break;
            } else {
                program
                    .declaration_starts
                    .push(self.tokens[start].span.start);
            }
        }
        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        for definition in definitions {
            if diagnostics.len() == MAX_UNIQUE_DIAGNOSTICS {
                break;
            }
            let defined = signatures
                .remove(&definition.name.text)
                .ok_or_else(|| {
                    let hint = if definition.name.text == "main" {
                        "; an application's entry point is 'def main :: unit -> i32' or 'def main :: Array<string> -> i32'"
                    } else {
                        ""
                    };
                    Diagnostic::of(DiagnosticKind::DefinitionWithoutSignature,
                        format!("function definition needs a 'def name :: ...' signature{hint}"),
                        definition.name.span,
                    )
                })
                .and_then(|(signature, type_parameters)| {
                    let contracts = contracts_by_function
                        .remove(&definition.name.text)
                        .unwrap_or_default();
                    self.defined_function(
                        signature,
                        type_parameters,
                        definition,
                        contracts,
                        &mut program.unions,
                    )
                });
            match defined {
                Ok(function) => program.functions.push(function),
                Err(error) => {
                    diagnostics.push(error);
                    if !recovering {
                        return Err(diagnostics);
                    }
                }
            }
        }
        if !conditional_functions.is_empty() {
            program.functions.sort_by_key(|f| f.name.span.start);
            conditional_functions.sort_by_key(|conditional| conditional.signature.name.span.start);
        }
        for conditional in conditional_functions {
            if diagnostics.len() == MAX_UNIQUE_DIAGNOSTICS {
                break;
            }
            let ConditionalFunction {
                signature,
                type_parameters,
                definition,
                contracts,
                predicates,
                span,
            } = conditional;
            let unions = program.unions.len();
            match self.defined_function(
                signature,
                type_parameters,
                definition,
                contracts,
                &mut program.unions,
            ) {
                Ok(function) => {
                    // E37 Item 4: splice into `program.functions` at source order and shift
                    // `CfgDeclaration::Function` indices accordingly.
                    let insert_at = program.functions.partition_point(|existing| {
                        existing.name.span.start < function.name.span.start
                    });
                    for attr in &mut program.cfg_attributes {
                        if let CfgDeclaration::Function(index) = &mut attr.declaration
                            && *index >= insert_at
                        {
                            *index += 1;
                        }
                    }
                    // The union of a multi-case active pattern is under the `@cfg` of its function.
                    if program.unions.len() > unions {
                        program.cfg_attributes.push(CfgAttribute {
                            declaration: CfgDeclaration::Union(unions),
                            predicates: predicates.clone(),
                            span,
                        });
                    }
                    program.cfg_attributes.push(CfgAttribute {
                        declaration: CfgDeclaration::Function(insert_at),
                        predicates,
                        span,
                    });
                    program.functions.insert(insert_at, function);
                }
                Err(error) => {
                    diagnostics.push(error);
                    if !recovering {
                        return Err(diagnostics);
                    }
                }
            }
        }
        for (signature, _) in signatures.values() {
            if diagnostics.len() == MAX_UNIQUE_DIAGNOSTICS {
                break;
            }
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::SignatureWithoutDefinition,
                "function signature has no definition",
                signature.name.span,
            ));
            if !recovering {
                break;
            }
        }
        // Each noncanonical kind defines which editions reject it with `E0004` (NC17).
        if diagnostics.len() < MAX_UNIQUE_DIAGNOSTICS {
            let room = MAX_UNIQUE_DIAGNOSTICS - diagnostics.len();
            diagnostics.extend(
                crate::canonical::rejections(&self.noncanonical, self.edition)
                    .into_iter()
                    .take(room),
            );
        }
        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        program.active_patterns = self.active_patterns.into_values().collect();
        program.active_patterns.extend(self.other_active_patterns);
        program.noncanonical = self.noncanonical;
        program.dyn_types = self.dyn_types;
        program.aligned_statements = self.aligned_statements;
        program.uses_anonymous_unions = self.uses_anonymous_unions;
        Ok(program)
    }

    /// The function of `signature` and its `definition`, with the contract lines of its body (and
    /// the lambdas that their site went through); the union of a multi-case active pattern goes
    /// to `unions`.
    fn defined_function(
        &self,
        signature: SignatureDecl,
        type_parameters: Vec<Ident>,
        definition: Definition,
        (contracts, depth): (Vec<ContractClause>, usize),
        unions: &mut Vec<UnionDecl>,
    ) -> Result<FunctionDecl, Diagnostic> {
        let lambdas = leading_lambdas(&definition.body);
        let mut function = Self::define(signature, type_parameters, definition)?;
        // A non-pure, non-const definition whose body still starts with a lambda deferred its
        // extra parameter count check until type aliases are expanded (GB48).
        let deferred = !function.pure
            && !function.constant
            && matches!(&function.body.kind, ExprKind::Lambda(..));
        // The lines of a lambda that the function returns (a later call stage of a `pure def`)
        // would run when the function is called: the site went through more lambdas than became
        // its parameters.
        if !deferred
            && depth > lambdas.saturating_sub(leading_lambdas(&function.body))
            && let Some(first) = contracts.first()
        {
            return Err(Diagnostic::of(
                DiagnosticKind::ContractMisplaced,
                "a contract line must start the function's own body, not a lambda that the function returns: it would run when the function is called",
                first.span,
            )
            .with_help("bind the lambda's parameters in the function's call stage, or remove the line"));
        }
        function.contracts = contracts;
        if function.constant
            && let Some(first) = function
                .contracts
                .iter()
                .find(|clause| !clause.kind.is_static())
        {
            return Err(Diagnostic::of(
                DiagnosticKind::ContractOnConst,
                "a 'const def' cannot have '@requires' or '@ensures' contract lines: use '@refines' / '@returns' for compile-time static contracts or remove the line",
                first.span,
            ));
        }
        self.implicit_active_union(function, unions)
    }

    /// The `@cfg` attributes before a `using` declaration (E32), or `None`, with nothing taken,
    /// when no `using` follows them: the declaration after the `using` lines reads them then.
    fn using_cfg(&mut self) -> Option<Vec<(CfgPredicate, Span)>> {
        let (position, previous_end) = (self.position, self.previous_end);
        let mut cfg = Vec::new();
        loop {
            match self.cfg_attribute() {
                Ok(Some(mark)) => cfg.push(mark),
                Ok(None) if self.header_ahead("using") => return Some(cfg),
                Ok(None) | Err(_) => break,
            }
        }
        self.position = position;
        self.previous_end = previous_end;
        None
    }

    /// The declaration that starts at the token `start` and ends at the last token taken.
    fn extent(&self, start: usize) -> Span {
        let first = self.tokens[start].span;
        Span {
            end: self.previous_end,
            ..first
        }
    }

    /// `misplaced_cfg_attribute` for the `@cfg` at the current token before `place` (E32).
    fn misplaced_cfg_here(&self, place: &str) -> Diagnostic {
        let at = self.current().span;
        Self::misplaced_cfg(at.through(self.tokens[self.position + 1].span), place)
    }

    fn recover_top_level_boundary(&mut self, start: usize, resume: usize) {
        let mut delimiters = Vec::new();
        self.type_remainder = None;
        self.type_trailing = None;
        self.position = self.tokens.len() - 1;
        for index in start..self.tokens.len() {
            let token = &self.tokens[index];
            if index > start
                && token.span.start >= resume
                && delimiters.is_empty()
                && self.column(token.span) == 0
                && is_top_level_declaration_start(&token.kind)
            {
                self.position = index;
                break;
            }
            match token.kind {
                TokenKind::LeftParen => delimiters.push(TokenKind::RightParen),
                TokenKind::LeftBracket => delimiters.push(TokenKind::RightBracket),
                TokenKind::LeftList => delimiters.push(TokenKind::RightList),
                TokenKind::LeftBrace => delimiters.push(TokenKind::RightBrace),
                TokenKind::RightParen
                | TokenKind::RightBracket
                | TokenKind::RightList
                | TokenKind::RightBrace
                    if delimiters.last() == Some(&token.kind) =>
                {
                    delimiters.pop();
                }
                _ => {}
            }
        }
        self.previous_end = self.tokens[self.position.saturating_sub(1)].span.end;
        self.nesting = 0;
        self.in_routine = false;
        self.in_entry_root = false;
        self.stop_at_arm = false;
        self.stop_at_arrow = false;
        self.pattern_type_arrow = false;
        self.type_offside = None;
        self.slice_context = None;
        self.stop_at_slice_dotdot = false;
        self.region_suffix = true;
    }

    fn visibility(&mut self) -> Result<Visibility, Diagnostic> {
        let private = self.current().span;
        if !self.eat(&TokenKind::Private) {
            return Ok(Visibility::Public);
        }
        if self.pure_function_ahead() {
            return Ok(Visibility::Private);
        }
        let next = self.current();
        let message = match next.kind {
            TokenKind::Record
            | TokenKind::Union
            | TokenKind::Type
            | TokenKind::Const
            | TokenKind::Def
            | TokenKind::Extern => {
                return Ok(Visibility::Private);
            }
            TokenKind::At if self.literal_attribute_ahead() => return Ok(Visibility::Private),
            TokenKind::Export => return Err(Self::private_export(private.through(next.span))),
            TokenKind::Fn | TokenKind::And | TokenKind::Let => {
                "put 'private' on the 'def' signature; its 'fn', 'and', or 'let' implementation inherits that visibility"
            }
            TokenKind::Class => "type classes are always public; remove 'private'",
            TokenKind::Instance => {
                "instances take part in global coherence and are always public; remove 'private'"
            }
            _ => "'private' must be followed by 'def', 'record', 'union', 'type', or 'const'",
        };
        Err(Diagnostic::of(
            DiagnosticKind::PrivateOnUnsupportedDeclaration,
            message,
            private,
        ))
    }

    /// `const` directly before `def`: a const function, not a constant (D11).
    fn constant_function_ahead(&self) -> bool {
        self.at(&TokenKind::Const)
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|token| token.kind == TokenKind::Def)
    }

    fn pure_function_ahead(&self) -> bool {
        matches!(&self.current().kind, TokenKind::Ident(name) if name == "pure")
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|token| token.kind == TokenKind::Def)
    }

    fn misplaced_const(span: Span) -> Diagnostic {
        Diagnostic::of(
            DiagnosticKind::MisplacedConstModifier,
            "put 'const' on the 'def' signature; its 'fn', 'and', or 'let' implementation inherits it",
            span,
        )
    }

    fn const_declaration(&mut self, visibility: Visibility) -> Result<ConstDecl, Diagnostic> {
        let keyword = self.tokens[self.position - 1].span;
        match self.current().kind {
            TokenKind::Fn | TokenKind::Let | TokenKind::And => {
                return Err(Self::misplaced_const(keyword));
            }
            TokenKind::Export => {
                return Err(Diagnostic::of(
                    DiagnosticKind::ConstExportOrder,
                    "write 'export const def' to export a const function",
                    keyword.through(self.current().span),
                ));
            }
            _ => {}
        }
        let name = self.ident()?;
        self.expect(&TokenKind::Colon, "':' and an explicit constant type")?;
        let ty = self.type_expr()?;
        self.expect(&TokenKind::Equal, "'=' before the constant value")?;
        let value = self.body_expression()?;
        self.eat(&TokenKind::Semicolon);
        Ok(ConstDecl {
            doc: None,
            visibility,
            name,
            ty,
            value,
        })
    }

    /// `::` between a `def` name and its type.
    fn type_colon(&mut self, description: &str) -> Result<(), Diagnostic> {
        if self.at(&TokenKind::Colon) {
            return Err(self.error_of(
                DiagnosticKind::SignatureUsesDoubleColon,
                "use '::' between a 'def' name and its type, as in 'def name :: Type'",
            ));
        }
        self.expect(&TokenKind::DoubleColon, description)?;
        Ok(())
    }

    /// The attributes before a top-level declaration, in any order (D-53): `@cpu [...]`, the
    /// effect attributes `@no_alloc`, `@no_copy`, `@no_trap` and `@terminates` (A20) and
    /// `@trusted` (E15), each once. The effect attributes come back in source order with the
    /// span of their `@` and name.
    fn attributes(&mut self) -> Result<Attributes, Diagnostic> {
        let mut attributes = Attributes::default();
        loop {
            if let Some((kind, span)) = self.effect_attribute_ahead() {
                if attributes.effects.iter().any(|(seen, _)| *seen == kind) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::EffectAttributeDuplicate,
                        format!("'@{}' is written twice; remove one", kind.name()),
                        span,
                    ));
                }
                self.take();
                self.take();
                attributes.effects.push((kind, span));
            } else if let Some((kind, span)) = self.codegen_attribute()? {
                match kind {
                    CodegenHintKind::Inline(hint) => {
                        if let Some((seen, _)) =
                            attributes.codegen.iter().find_map(|(k, s)| match k {
                                CodegenHintKind::Inline(prev) => Some((*prev, *s)),
                                CodegenHintKind::Cold => None,
                            })
                        {
                            let message = if seen == hint {
                                format!("'{}' is written twice; remove one", hint.display())
                            } else {
                                format!(
                                    "'{}' conflicts with '{}'; a function takes at most one '@inline' attribute",
                                    hint.display(),
                                    seen.display()
                                )
                            };
                            return Err(Diagnostic::of(
                                DiagnosticKind::ExpectedToken,
                                message,
                                span,
                            ));
                        }
                    }
                    CodegenHintKind::Cold => {
                        if attributes
                            .codegen
                            .iter()
                            .any(|(k, _)| *k == CodegenHintKind::Cold)
                        {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ExpectedToken,
                                "'@cold' is written twice; remove one",
                                span,
                            ));
                        }
                    }
                }
                attributes.codegen.push((kind, span));
            } else if let Some(trusted) = self.trusted_attribute()? {
                if attributes.trusted.is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::TrustedRepeated,
                        "'@trusted' appears twice on one declaration; remove one",
                        trusted.at,
                    ));
                }
                attributes.trusted = Some(trusted);
            } else if let Some(count) = self.count_attribute()? {
                attributes.counts.push(count);
            } else if let Some(c_layout) = self.c_layout_attribute()? {
                if attributes.c_layout.is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::CLayoutRepeated,
                        "'@c_layout' is written twice; remove one",
                        c_layout.at,
                    ));
                }
                attributes.c_layout = Some(c_layout);
            } else if let Some(packed) = self.packed_attribute()? {
                if attributes.packed.is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "'@packed' is written twice; remove one",
                        packed.at,
                    ));
                }
                attributes.packed = Some(packed);
            } else if let Some(soa) = self.soa_attribute()? {
                if attributes.soa.is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "'@soa' is written twice; remove one",
                        soa.at,
                    ));
                }
                attributes.soa = Some(soa);
            } else if let Some(newtype) = self.newtype_attribute()? {
                if attributes.newtype.is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InvalidNewtypeDeclaration,
                        "'@newtype' is written twice; remove one",
                        newtype.at,
                    ));
                }
                attributes.newtype = Some(newtype);
            } else if let Some(link) = self.link_attribute()? {
                if attributes.link.is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::LinkRepeated,
                        "'@link' appears twice on one declaration; an extern function comes from one library",
                        link.span,
                    ));
                }
                attributes.link = Some(link);
            } else if let Some(weak_span) = self.weak_attribute()? {
                if attributes.weak.is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedWeakAttribute,
                        "'@weak' applies once to an extern function with a link name, an extern class, or a data symbol",
                        weak_span,
                    ));
                }
                attributes.weak = Some(weak_span);
            } else if let Some(last_error_span) = self.last_error_attribute()? {
                if attributes.last_error.is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::LastErrorRepeated,
                        "'@last_error' appears twice on one declaration; remove one",
                        last_error_span,
                    ));
                }
                attributes.last_error = Some(last_error_span);
            } else if let Some(returns) = self.returns_retained_attribute() {
                if attributes.returns.is_some() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ReturnsRetainedConflict,
                        "a declaration takes one of '@returns_retained' and '@returns_not_retained', once; remove the other",
                        returns.1,
                    ));
                }
                attributes.returns = Some(returns);
            } else if let Some(cfg) = self.cfg_attribute()? {
                attributes.cfg.push(cfg);
            } else if attributes.cpu.is_none()
                && let Some(levels) = self.cpu_attribute()?
            {
                attributes.cpu = Some(levels);
            } else {
                return Ok(attributes);
            }
        }
    }

    /// Whether `@cfg` starts at the current token (E32).
    fn cfg_ahead(&self) -> bool {
        self.at(&TokenKind::At)
            && matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "cfg"
            )
    }

    /// `misplaced_cfg_attribute` for the `@cfg` at `span` before `place`, which takes none (E32).
    fn misplaced_cfg(span: Span, place: &str) -> Diagnostic {
        Diagnostic::of(
            DiagnosticKind::MisplacedCfgAttribute,
            format!(
                "'@cfg' applies to a top-level declaration such as 'def', 'record' or 'extern', not to {place}"
            ),
            span,
        )
    }

    /// `@cfg(predicate)` before a top-level declaration (E32), with its span. Every key and value
    /// is checked, whether the predicate holds for the target of the program or not.
    fn cfg_attribute(&mut self) -> Result<Option<(CfgPredicate, Span)>, Diagnostic> {
        if !self.cfg_ahead() {
            return Ok(None);
        }
        let at = self.take().span;
        let name = self.take().span;
        if !self.eat(&TokenKind::LeftParen) {
            return Err(Diagnostic::of(
                DiagnosticKind::CfgAttributeSyntax,
                "'@cfg' takes a condition in parentheses, for example @cfg(os = \"macos\")",
                at.through(name),
            ));
        }
        let predicate = self.cfg_predicate(1)?;
        if !self.at(&TokenKind::RightParen) {
            return Err(self.error_of(
                DiagnosticKind::CfgAttributeSyntax,
                "expected ')' after the condition of '@cfg'",
            ));
        }
        Ok(Some((predicate, at.through(self.take().span))))
    }

    /// A predicate of `@cfg` at nesting `depth` (E32): `os`, `arch` or `family` `= "value"`, or
    /// `all`, `any` or `not` of predicates in parentheses.
    fn cfg_predicate(&mut self, depth: usize) -> Result<CfgPredicate, Diagnostic> {
        let start = self.current().span;
        if depth > MAX_CFG_DEPTH {
            return Err(Diagnostic::of(
                DiagnosticKind::CfgPredicateLimit,
                format!(
                    "a '@cfg' condition nests at most {MAX_CFG_DEPTH} levels deep; write a flatter condition"
                ),
                start,
            ));
        }
        let TokenKind::Ident(word) = &self.current().kind else {
            return Err(self.error_of(
                DiagnosticKind::CfgAttributeSyntax,
                "expected a '@cfg' condition: os, arch or family = \"value\", or all(...), any(...) or not(...)",
            ));
        };
        let word = word.clone();
        if let Some(key) = CfgKey::ALL.into_iter().find(|key| key.name() == word) {
            self.take();
            let accepted = || {
                let values: Vec<_> = key
                    .values()
                    .iter()
                    .map(|value| format!("\"{value}\""))
                    .collect();
                let (last, rest) = values.split_last().expect("every key has values");
                format!("{}, or {last}", rest.join(", "))
            };
            if !self.eat(&TokenKind::Equal) {
                return Err(self.error_of(
                    DiagnosticKind::CfgAttributeSyntax,
                    format!(
                        "expected '=' and a string after '{word}', as in {word} = \"{}\"",
                        key.values()[0]
                    ),
                ));
            }
            let value = match &self.current().kind {
                TokenKind::String(StringLiteral::Utf16(units)) => String::from_utf16_lossy(units),
                TokenKind::String(StringLiteral::Utf8(text)) => text.clone(),
                TokenKind::InterpolationStart(_)
                | TokenKind::ByteString(_)
                | TokenKind::ScalarString(_) => {
                    return Err(self.error_of(
                        DiagnosticKind::UnknownCfgTargetValue,
                        format!("'{word}' takes one of {} as a string literal", accepted()),
                    ));
                }
                _ => {
                    return Err(self.error_of(
                        DiagnosticKind::CfgAttributeSyntax,
                        format!("expected a string after '{word} =', one of {}", accepted()),
                    ));
                }
            };
            let Some(&known) = key.values().iter().find(|known| **known == value) else {
                return Err(self.error_of(
                    DiagnosticKind::UnknownCfgTargetValue,
                    format!("unknown {word} '{value}' in '@cfg'; use {}", accepted()),
                ));
            };
            self.take();
            return Ok(CfgPredicate::Equals(key, known));
        }
        if !matches!(word.as_str(), "all" | "any" | "not") {
            return Err(self.error_of(
                DiagnosticKind::CfgAttributeSyntax,
                format!("unknown '@cfg' key '{word}'; use os, arch, family, all, any, or not"),
            ));
        }
        self.take();
        if !self.eat(&TokenKind::LeftParen) {
            return Err(self.error_of(
                DiagnosticKind::CfgAttributeSyntax,
                format!("expected '(' and conditions after '{word}', as in {word}(os = \"macos\")"),
            ));
        }
        let mut predicates = Vec::new();
        while !self.at(&TokenKind::RightParen) {
            if predicates.len() == MAX_CFG_PREDICATES {
                return Err(self.error_of(
                    DiagnosticKind::CfgPredicateLimit,
                    format!("'{word}' in '@cfg' takes at most {MAX_CFG_PREDICATES} conditions; write a shorter condition"),
                ));
            }
            predicates.push(self.cfg_predicate(depth + 1)?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        if !self.at(&TokenKind::RightParen) {
            return Err(self.error_of(
                DiagnosticKind::CfgAttributeSyntax,
                format!("expected ',' or ')' in '{word}(...)'"),
            ));
        }
        let end = self.take().span;
        Ok(match word.as_str() {
            "all" => CfgPredicate::All(predicates),
            "any" => CfgPredicate::Any(predicates),
            _ if predicates.len() == 1 => CfgPredicate::Not(Box::new(predicates.remove(0))),
            _ => {
                return Err(Diagnostic::of(
                    DiagnosticKind::CfgAttributeSyntax,
                    "'not' takes exactly one condition, as in not(os = \"windows\")",
                    start.through(end),
                ));
            }
        })
    }

    /// `@trusted` and the properties on its line, before an extern declaration (E15).
    fn trusted_attribute(&mut self) -> Result<Option<TrustedMark>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "trusted"
            )
        {
            return Ok(None);
        }
        let at = self.current().span;
        self.take();
        let mut span = at.through(self.take().span);
        let mut properties = 0u8;
        let mut first = None;
        let mut pure_span = None;
        while !self.newline_before_current()
            && let TokenKind::Ident(name) = &self.current().kind
        {
            let property = self.current().span;
            let Some(bit) = crate::syntax::trusted_property_bit(name) else {
                return Err(Diagnostic::of(
                    DiagnosticKind::TrustedUnknownProperty,
                    format!(
                        "unknown '@trusted' property '{name}'; use pure, no_alloc, no_copy, no_trap, or terminates"
                    ),
                    property,
                ));
            };
            if properties & bit != 0 {
                return Err(Diagnostic::of(
                    DiagnosticKind::TrustedDuplicateProperty,
                    format!("'@trusted' lists '{name}' twice; remove one"),
                    property,
                ));
            }
            if name == "pure" {
                pure_span = Some(property);
            }
            properties |= bit;
            first.get_or_insert(property);
            span = span.through(property);
            self.take();
        }
        Ok(Some(TrustedMark {
            properties,
            span,
            at,
            first,
            pure_span,
        }))
    }

    /// `@c_layout` or `@c_layout(pack = 1 | 2 | 4 | 8 | 16)` before a record declaration (W21).
    fn c_layout_attribute(&mut self) -> Result<Option<CLayoutMark>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "c_layout"
            )
        {
            return Ok(None);
        }
        let at = self.current().span;
        self.take();
        let mut span = at.through(self.take().span);
        let arg_err = |span: Span| {
            Diagnostic::of(
                DiagnosticKind::CLayoutArgument,
                "'@c_layout' takes 'pack = 1', 'pack = 2', 'pack = 4', 'pack = 8' or 'pack = 16'",
                span,
            )
        };
        let pack = if self.eat(&TokenKind::LeftParen) {
            let key_span = self.current().span;
            match &self.current().kind {
                TokenKind::Ident(name) if name == "pack" => {
                    self.take();
                }
                _ => return Err(arg_err(key_span)),
            }
            if !self.eat(&TokenKind::Equal) {
                return Err(arg_err(self.current().span));
            }
            let val_span = self.current().span;
            let value = match &self.current().kind {
                TokenKind::Integer(text) => match text.as_str() {
                    "1" => 1u8,
                    "2" => 2u8,
                    "4" => 4u8,
                    "8" => 8u8,
                    "16" => 16u8,
                    _ => return Err(arg_err(val_span)),
                },
                _ => return Err(arg_err(val_span)),
            };
            self.take();
            if !self.at(&TokenKind::RightParen) {
                return Err(arg_err(self.current().span));
            }
            span = span.through(self.take().span);
            Some(value)
        } else {
            None
        };
        Ok(Some(CLayoutMark { pack, span, at }))
    }

    /// `@packed(i8u | i16u | i32u | i64u | i128u)` before a record declaration (A50).
    fn packed_attribute(&mut self) -> Result<Option<PackedMark>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "packed"
            )
        {
            return Ok(None);
        }
        let at = self.current().span;
        self.take();
        let mut span = at.through(self.take().span);
        let arg_err = |span: Span| {
            Diagnostic::of(
                DiagnosticKind::ExpectedToken,
                "'@packed' takes an unsigned integer backing type: '@packed(i8u)', '@packed(i16u)', '@packed(i32u)', '@packed(i64u)', or '@packed(i128u)'",
                span,
            )
        };
        if !self.eat(&TokenKind::LeftParen) {
            return Err(arg_err(span));
        }
        let ty_span = self.current().span;
        let width = match &self.current().kind {
            TokenKind::Ident(name) => {
                PackedWidth::from_name(name).ok_or_else(|| arg_err(ty_span))?
            }
            _ => return Err(arg_err(ty_span)),
        };
        self.take();
        if !self.at(&TokenKind::RightParen) {
            return Err(arg_err(self.current().span));
        }
        span = span.through(self.take().span);
        Ok(Some(PackedMark { width, span, at }))
    }

    /// `@soa` before a record declaration (C20).
    fn soa_attribute(&mut self) -> Result<Option<SoaMark>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "soa"
            )
        {
            return Ok(None);
        }
        let at = self.take().span;
        let mut span = at.through(self.take().span);
        if !self.newline_before_current() && self.at(&TokenKind::LeftParen) {
            span = span.through(self.take().span);
            while !self.at(&TokenKind::RightParen) && !self.at(&TokenKind::End) {
                span = span.through(self.take().span);
            }
            if self.at(&TokenKind::RightParen) {
                span = span.through(self.take().span);
            }
            return Err(Diagnostic::of(
                DiagnosticKind::ExpectedToken,
                "'@soa' takes no arguments; write '@soa' before 'record'",
                span,
            ));
        }
        Ok(Some(SoaMark { span, at }))
    }

    /// `@newtype` before a `type` declaration (A60).
    fn newtype_attribute(&mut self) -> Result<Option<NewtypeMark>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "newtype"
            )
        {
            return Ok(None);
        }
        let at = self.take().span;
        let mut span = at.through(self.take().span);
        if !self.newline_before_current() && self.at(&TokenKind::LeftParen) {
            span = span.through(self.take().span);
            while !self.at(&TokenKind::RightParen) && !self.at(&TokenKind::End) {
                span = span.through(self.take().span);
            }
            if self.at(&TokenKind::RightParen) {
                span = span.through(self.take().span);
            }
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidNewtypeDeclaration,
                "'@newtype' takes no arguments; write '@newtype' before 'type'",
                span,
            ));
        }
        Ok(Some(NewtypeMark { span, at }))
    }

    /// `@link("name")` before an `extern` declaration with a link name (W17).
    fn link_attribute(&mut self) -> Result<Option<LinkMark>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "link"
            )
        {
            return Ok(None);
        }
        let at = self.current().span;
        self.take();
        let mut span = at.through(self.take().span);
        let syntax_err = |span: Span| {
            Diagnostic::of(
                DiagnosticKind::LinkAttributeSyntax,
                "'@link' takes a library name or 'framework = \"name\"' in parentheses, for example @link(\"user32\") or @link(framework = \"AppKit\")",
                span,
            )
        };
        if !self.at(&TokenKind::LeftParen) {
            return Err(syntax_err(span));
        }
        span = span.through(self.take().span);
        let kind = if matches!(&self.current().kind, TokenKind::Ident(word) if word == "framework")
        {
            span = span.through(self.take().span);
            if !self.at(&TokenKind::Equal) {
                return Err(syntax_err(span.through(self.current().span)));
            }
            span = span.through(self.take().span);
            LinkKind::Framework
        } else {
            LinkKind::Library
        };
        let name_span = self.current().span;
        let library = match &self.current().kind {
            TokenKind::String(StringLiteral::Utf16(units)) => String::from_utf16_lossy(units),
            TokenKind::String(StringLiteral::Utf8(text)) => text.clone(),
            _ => return Err(syntax_err(span.through(name_span))),
        };
        span = span.through(self.take().span);
        if !self.at(&TokenKind::RightParen) {
            return Err(syntax_err(span.through(self.current().span)));
        }
        span = span.through(self.take().span);
        Ok(Some(LinkMark {
            kind,
            library,
            span,
            name_span,
        }))
    }

    fn weak_attribute(&mut self) -> Result<Option<Span>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "weak"
            )
        {
            return Ok(None);
        }
        let at = self.current().span;
        self.take();
        let mut span = at.through(self.take().span);
        if self.at(&TokenKind::LeftParen) {
            span = span.through(self.take().span);
            while !self.at(&TokenKind::RightParen) && !self.at(&TokenKind::End) {
                span = span.through(self.take().span);
            }
            if self.at(&TokenKind::RightParen) {
                span = span.through(self.take().span);
            }
            return Err(Diagnostic::of(
                DiagnosticKind::WeakAttributeSyntax,
                "'@weak' takes no arguments",
                span,
            ));
        }
        Ok(Some(span))
    }

    fn last_error_attribute(&mut self) -> Result<Option<Span>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "last_error"
            )
        {
            return Ok(None);
        }
        let at = self.current().span;
        self.take();
        let span = at.through(self.take().span);
        if !self.newline_before_current() && self.at(&TokenKind::LeftParen) {
            let paren = self.current().span;
            self.take();
            while !self.at(&TokenKind::RightParen) && !self.at(&TokenKind::End) {
                self.take();
            }
            if self.at(&TokenKind::RightParen) {
                self.take();
            }
            return Err(Diagnostic::of(
                DiagnosticKind::LastErrorArguments,
                "'@last_error' takes no arguments; write '@last_error' before the extern declaration",
                paren,
            ));
        }
        Ok(Some(span))
    }

    /// `@returns_retained` or `@returns_not_retained` before an `extern def` or a member of an
    /// `extern class` (M01, M02): whether the result is a +1 reference.
    fn returns_retained_attribute(&mut self) -> Option<(bool, Span)> {
        if !self.at(&TokenKind::At) {
            return None;
        }
        let retained = match self.tokens.get(self.position + 1).map(|token| &token.kind) {
            Some(TokenKind::Ident(name)) if name == "returns_retained" => true,
            Some(TokenKind::Ident(name)) if name == "returns_not_retained" => false,
            _ => return None,
        };
        let at = self.take().span;
        Some((retained, at.through(self.take().span)))
    }

    /// `@count(position, length)` before an `extern` function declaration (W13).
    fn count_attribute(&mut self) -> Result<Option<CountMark>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "count"
            )
        {
            return Ok(None);
        }
        let at = self.current().span;
        self.take();
        let name_span = self.take().span;
        let syntax_err = |span: Span, detail: &str| {
            Diagnostic::of(
                DiagnosticKind::CountAttributeSyntax,
                format!(
                    "invalid '@count' attribute ({detail}); write '@count(<position>, i32 | i32u | i64 | i64u | none)'"
                ),
                span,
            )
        };
        if !self.at(&TokenKind::LeftParen) {
            return Err(syntax_err(
                at.through(name_span),
                "expected '(' after '@count'",
            ));
        }
        self.take();
        let position = match &self.current().kind {
            TokenKind::Integer(text) if text.bytes().all(|byte| byte.is_ascii_digit()) => {
                text.parse::<u32>().unwrap_or(u32::MAX)
            }
            _ => {
                return Err(syntax_err(
                    self.current().span,
                    "expected a 1-based parameter position",
                ));
            }
        };
        self.take();
        if !self.eat(&TokenKind::Comma) {
            return Err(syntax_err(
                self.current().span,
                "expected ',' after the parameter position",
            ));
        }
        let length = match &self.current().kind {
            TokenKind::Ident(text) => CountLength::from_name(text).ok_or_else(|| {
                syntax_err(
                    self.current().span,
                    "length type must be i32, i32u, i64, i64u, or none",
                )
            })?,
            _ => {
                return Err(syntax_err(
                    self.current().span,
                    "expected length type i32, i32u, i64, i64u, or none",
                ));
            }
        };
        self.take();
        if !self.at(&TokenKind::RightParen) {
            return Err(syntax_err(
                self.current().span,
                "expected ')' after the length type",
            ));
        }
        let end = self.take().span;
        Ok(Some(CountMark {
            position,
            length,
            span: at.through(end),
        }))
    }

    /// Whether the current token is a range operator: `..`, `..=` or `..<` (A22).
    pub(super) fn range_operator_ahead(&self) -> bool {
        range_op(&self.current().kind).is_some()
    }

    pub(super) fn misplaced_codegen_attribute(kind: CodegenHintKind, span: Span) -> Diagnostic {
        Diagnostic::of(
            DiagnosticKind::ExpectedToken,
            format!(
                "'{}' applies to the 'def' signature of a top-level function",
                kind.display()
            ),
            span,
        )
    }

    /// `@inline`, `@inline(always)`, `@inline(never)` or `@cold` (`F18`).
    pub(super) fn codegen_attribute(
        &mut self,
    ) -> Result<Option<(CodegenHintKind, Span)>, Diagnostic> {
        if !self.at(&TokenKind::At) {
            return Ok(None);
        }
        match self.tokens.get(self.position + 1).map(|token| &token.kind) {
            Some(TokenKind::Ident(name)) if name == "inline" => {
                let at = self.take().span;
                let mut span = at.through(self.take().span);
                let hint = if !self.newline_before_current() && self.at(&TokenKind::LeftParen) {
                    span = span.through(self.take().span);
                    let mode_err = |span: Span| {
                        Diagnostic::of(
                            DiagnosticKind::ExpectedToken,
                            "'@inline' takes no arguments, '(always)', or '(never)'",
                            span,
                        )
                    };
                    let mode = match &self.current().kind {
                        TokenKind::Ident(word) if word == "always" => InlineHint::Always,
                        TokenKind::Ident(word) if word == "never" => InlineHint::Never,
                        _ => return Err(mode_err(span.through(self.current().span))),
                    };
                    span = span.through(self.take().span);
                    if !self.at(&TokenKind::RightParen) {
                        return Err(mode_err(span.through(self.current().span)));
                    }
                    span = span.through(self.take().span);
                    mode
                } else {
                    InlineHint::Hint
                };
                Ok(Some((CodegenHintKind::Inline(hint), span)))
            }
            Some(TokenKind::Ident(name)) if name == "cold" => {
                let at = self.take().span;
                let mut span = at.through(self.take().span);
                if !self.newline_before_current() && self.at(&TokenKind::LeftParen) {
                    span = span.through(self.take().span);
                    while !self.at(&TokenKind::RightParen) && !self.at(&TokenKind::End) {
                        span = span.through(self.take().span);
                    }
                    if self.at(&TokenKind::RightParen) {
                        span = span.through(self.take().span);
                    }
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "'@cold' takes no arguments",
                        span,
                    ));
                }
                Ok(Some((CodegenHintKind::Cold, span)))
            }
            _ => Ok(None),
        }
    }

    /// The effect attribute that starts at the current token, with the span of `@` and its name.
    pub(super) fn effect_attribute_ahead(&self) -> Option<EffectMark> {
        if !self.at(&TokenKind::At) {
            return None;
        }
        let name = self.tokens.get(self.position + 1)?;
        let TokenKind::Ident(text) = &name.kind else {
            return None;
        };
        let kind = EffectKind::from_name(text)?;
        Some((kind, self.current().span.through(name.span)))
    }

    /// `@cpu ["avx2", ...]` before a function's `def` signature, as a bit set of the levels
    /// of `CPU_TARGETS` (F08 Phase 3).
    fn cpu_attribute(&mut self) -> Result<Option<u8>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "cpu"
            )
        {
            return Ok(None);
        }
        self.take();
        self.take();
        self.expect(
            &TokenKind::LeftBracket,
            "'[' and the CPU targets after '@cpu'",
        )?;
        let mut levels = 0u8;
        loop {
            let span = self.current().span;
            let name = match &self.current().kind {
                TokenKind::String(StringLiteral::Utf16(units)) => String::from_utf16_lossy(units),
                TokenKind::String(StringLiteral::Utf8(text)) => text.clone(),
                _ => {
                    return Err(self.error_of(
                        DiagnosticKind::ExpectedCpuTarget,
                        "expected a CPU target such as \"avx2\"",
                    ));
                }
            };
            let Some(&(_, level)) = CPU_TARGETS.iter().find(|(target, _)| *target == name) else {
                return Err(Diagnostic::of(
                    DiagnosticKind::UnknownCpuTarget,
                    format!(
                        "unknown CPU target '{name}'; use \"sse4.2\", \"avx2\", \"avx512\", \"sve\", or \"sve2\""
                    ),
                    span,
                ));
            };
            if levels & (1 << level) != 0 {
                return Err(Diagnostic::of(
                    DiagnosticKind::DuplicateCpuTarget,
                    format!("CPU target '{name}' is listed twice"),
                    span,
                ));
            }
            levels |= 1 << level;
            self.take();
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RightBracket, "']' after the CPU targets")?;
        Ok(Some(levels))
    }

    /// `@alias` before a builder alias name.
    fn alias_ahead(&self) -> bool {
        self.at(&TokenKind::At)
            && matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "alias"
            )
    }

    /// `@alias name` on its own line: another name for the builder of this `.tc` file, so that
    /// `name { ... }` builds the same computation as `Builder { ... }`. The name starts with a
    /// lowercase letter, which keeps it apart from builder (module) and type names, and is not a
    /// contextual keyword. `declared` are the aliases of the file so far.
    fn alias_declaration(&mut self, declared: &[Ident]) -> Result<Ident, Diagnostic> {
        self.take();
        let keyword = self.take();
        if self.at(&TokenKind::End) || self.newline_before_current() {
            return Err(Diagnostic::of(
                DiagnosticKind::AliasNameOnSameLine,
                "write the alias name on the same line as '@alias', as in '@alias query'",
                keyword.span,
            ));
        }
        if !matches!(self.current().kind, TokenKind::Ident(_)) {
            return Err(self.error_of(DiagnosticKind::ExpectedBuilderAlias,
                "'@alias' takes a builder alias such as 'query': an identifier that is not a reserved word",
            ));
        }
        let name = self.ident()?;
        let message = if !name
            .text
            .starts_with(|first: char| first.is_ascii_lowercase())
        {
            let mut message = String::from(
                "a builder alias starts with a lowercase letter, as in '@alias query'",
            );
            if name
                .text
                .starts_with(|first: char| first.is_ascii_uppercase())
            {
                message += &format!("; '{}' would collide with module and type names", name.text);
            }
            Some((DiagnosticKind::BuilderAliasNameCase, message))
        } else if CONTEXTUAL_KEYWORDS.contains(&name.text.as_str()) {
            Some((
                DiagnosticKind::BuilderAliasIsContextualKeyword,
                format!(
                    "'{}' is a contextual keyword and cannot be a builder alias",
                    name.text
                ),
            ))
        } else if declared.iter().any(|alias| alias.text == name.text) {
            Some((
                DiagnosticKind::DuplicateBuilderAlias,
                format!(
                    "builder alias '{}' is declared twice in this file",
                    name.text
                ),
            ))
        } else {
            None
        };
        if let Some((kind, message)) = message {
            return Err(Diagnostic::of(kind, message, name.span));
        }
        if !self.at(&TokenKind::End) && !self.newline_before_current() {
            return Err(self.error_of(
                DiagnosticKind::ExpectedLineBreak,
                "expected a line break after the builder alias",
            ));
        }
        Ok(name)
    }

    fn literal_attribute_ahead(&self) -> bool {
        self.at(&TokenKind::At)
            && matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "literal"
            )
    }

    /// `@literal [private] def Name :: Type = value` declares a compile-time
    /// constant, the same as `const Name: Type = value`.
    #[inline(never)]
    fn literal_declaration(&mut self, visibility: Visibility) -> Result<ConstDecl, Diagnostic> {
        self.take();
        self.take();
        let visibility = if self.eat(&TokenKind::Private) {
            Visibility::Private
        } else {
            visibility
        };
        self.expect(&TokenKind::Def, "'def' after '@literal'")?;
        let name = self.ident()?;
        self.type_colon("'::' and the literal's type")?;
        let ty = self.type_expr()?;
        self.expect(&TokenKind::Equal, "'=' before the literal value")?;
        let value = self.body_expression()?;
        self.eat(&TokenKind::Semicolon);
        Ok(ConstDecl {
            doc: None,
            visibility,
            name,
            ty,
            value,
        })
    }

    fn type_alias(
        &mut self,
        visibility: Visibility,
        column: usize,
        newtype: Option<Span>,
    ) -> Result<TypeAliasDecl, Diagnostic> {
        let name = self.ident()?;
        let parameters = self.type_parameters()?;
        self.expect(&TokenKind::Equal, "'=' after the type alias name")?;
        let outer = self.type_offside.replace(column);
        let target = self.type_expr()?;
        self.type_offside = outer;
        let derives = self.derives()?;
        if newtype.is_none()
            && let Some((_, span)) = derives.first()
        {
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidNewtypeDeclaration,
                "'deriving' on a 'type' declaration requires '@newtype'",
                *span,
            ));
        }
        self.eat(&TokenKind::Semicolon);
        Ok(TypeAliasDecl {
            doc: None,
            visibility,
            newtype,
            name,
            parameters,
            target,
            derives,
        })
    }

    /// Parses the cases after `union Name<'a, ...> =`. `of` is contextual, and a
    /// payload type ends before a new line that is not indented past the
    /// declaration, so the entry-point code may follow the last case.
    fn union_declaration(
        &mut self,
        visibility: Visibility,
        column: usize,
    ) -> Result<UnionDecl, Diagnostic> {
        let name = self.ident()?;
        let parameters = self.type_parameters()?;
        let empty_regions = self.at(&TokenKind::LeftBrace)
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|token| token.kind == TokenKind::RightBrace);
        let regions = if self.region_list_ahead() || empty_regions {
            self.region_list()?
        } else {
            Vec::new()
        };
        self.expect(&TokenKind::Equal, "'=' after the union name")?;
        self.eat(&TokenKind::Pipe);
        let outer = self.type_offside.replace(column);
        let mut cases = Vec::new();
        loop {
            let json = self.json_attribute("union case")?;
            if !matches!(self.current().kind, TokenKind::Ident(_)) {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedUnionCaseName,
                    "expected a union case name",
                ));
            }
            let name = self.ident()?;
            let payload = if matches!(&self.current().kind, TokenKind::Ident(word) if word == "of")
                && !self.offside()
            {
                self.take();
                Some(self.type_expr()?)
            } else {
                None
            };
            cases.push(UnionCaseDecl {
                name,
                payload,
                json,
            });
            if !self.eat(&TokenKind::Pipe) {
                break;
            }
        }
        self.type_offside = outer;
        let derives = self.derives()?;
        self.eat(&TokenKind::Semicolon);
        Ok(UnionDecl {
            doc: None,
            visibility,
            name,
            parameters,
            regions,
            cases,
            derives,
        })
    }

    fn derives(&mut self) -> Result<Vec<(DeriveClass, Span)>, Diagnostic> {
        let mut derives = Vec::new();
        if !self.eat(&TokenKind::Deriving) {
            return Ok(derives);
        }
        self.expect(&TokenKind::LeftParen, "'(' after 'deriving'")?;
        loop {
            let name = self.ident()?;
            let class = match name.text.as_str() {
                "Eq" => DeriveClass::Eq,
                "Ord" => DeriveClass::Ord,
                "Display" => DeriveClass::Display,
                "Hash" => DeriveClass::Hash,
                "Default" => DeriveClass::Default,
                "Arbitrary" => DeriveClass::Arbitrary,
                "Encode" => DeriveClass::Encode,
                "Decode" => DeriveClass::Decode,
                _ => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::UnderivableClass,
                        "only Eq, Ord, Display, Hash, Default, Encode, Decode and Arbitrary can be derived",
                        name.span,
                    ));
                }
            };
            if derives.iter().any(|(previous, _)| *previous == class) {
                return Err(Diagnostic::of(
                    DiagnosticKind::DuplicateDerivedClass,
                    "duplicate derived class",
                    name.span,
                ));
            }
            derives.push((class, name.span));
            if !self.eat(&TokenKind::Comma) || self.at(&TokenKind::RightParen) {
                break;
            }
        }
        self.expect(&TokenKind::RightParen, "')' after derived classes")?;
        Ok(derives)
    }

    /// Whether the current token starts a new line at or left of the
    /// enclosing declaration, which ends a union payload type.
    fn offside(&self) -> bool {
        self.type_offside.is_some_and(|column| {
            self.newline_before_current() && self.column(self.current().span) <= column
        })
    }

    fn private_export(span: Span) -> Diagnostic {
        Diagnostic::of(
            DiagnosticKind::PrivateExport,
            "'private export' is not allowed; remove 'private' or remove 'export'",
            span,
        )
    }

    fn region_list_ahead(&self) -> bool {
        if !self.at(&TokenKind::LeftBrace) {
            return false;
        }
        let mut named = false;
        for token in &self.tokens[self.position + 1..] {
            match token.kind {
                TokenKind::Ident(_) => named = true,
                TokenKind::Comma => {}
                TokenKind::RightBrace => return named,
                _ => return false,
            }
        }
        false
    }

    fn region_list(&mut self) -> Result<Vec<Ident>, Diagnostic> {
        self.expect(&TokenKind::LeftBrace, "'{' before region names")?;
        let mut regions = Vec::new();
        let mut used = BTreeSet::new();
        while !self.eat(&TokenKind::RightBrace) {
            let region = self.ident()?;
            if !region.text.as_bytes()[0].is_ascii_lowercase()
                || !region
                    .text
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
                || !used.insert(region.text.clone())
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidRegionNames,
                    "region names must be distinct lowercase identifiers",
                    region.span,
                ));
            }
            if regions.len() >= MAX_NESTING {
                return Err(Diagnostic::of(
                    DiagnosticKind::TooManyRegionParameters,
                    "too many region parameters",
                    region.span,
                ));
            }
            regions.push(region);
            self.eat(&TokenKind::Comma);
        }
        if regions.is_empty() {
            return Err(self.error_of(
                DiagnosticKind::EmptyRegionList,
                "a region list must not be empty",
            ));
        }
        Ok(regions)
    }

    /// The name after a dot. The keyword `new` is a member name there, as in `Rc.new` (C10).
    fn dot_member(&mut self) -> Result<Ident, Diagnostic> {
        if self.at(&TokenKind::New) {
            let token = self.take();
            return Ok(Ident {
                text: "new".into(),
                span: token.span,
                provenance: Provenance::User,
            });
        }
        self.member_ident()
    }

    /// A function or member name. The keywords `union`, `yield`, `to`, and `downto` name
    /// members such as `Set.union`, `Routine.yield`, and `Slice.to` (B08, TZ02, G72);
    /// unqualified, they stay keywords.
    pub(super) fn member_ident(&mut self) -> Result<Ident, Diagnostic> {
        let text = match self.current().kind {
            TokenKind::Union => "union",
            TokenKind::Yield => "yield",
            TokenKind::To => "to",
            TokenKind::Downto => "downto",
            _ => return self.ident(),
        };
        let token = self.take();
        Ok(Ident {
            text: text.into(),
            span: token.span,
            provenance: Provenance::User,
        })
    }

    /// A record field name (G72): an identifier or the contextual keywords `to` / `downto`.
    pub(super) fn field_ident(&mut self) -> Result<Ident, Diagnostic> {
        let text = match self.current().kind {
            TokenKind::To => "to",
            TokenKind::Downto => "downto",
            _ => return self.ident(),
        };
        let token = self.take();
        Ok(Ident {
            text: text.into(),
            span: token.span,
            provenance: Provenance::User,
        })
    }

    pub(super) fn is_field_ident(kind: &TokenKind) -> bool {
        matches!(
            kind,
            TokenKind::Ident(_) | TokenKind::To | TokenKind::Downto
        )
    }

    fn qualified_ident(&mut self) -> Result<Ident, Diagnostic> {
        self.qualified_path(18)
    }

    /// `keyword` (`namespace` or `using`) followed by a name; both words stay
    /// usable as identifiers elsewhere.
    fn header_ahead(&self, keyword: &str) -> bool {
        matches!(&self.current().kind, TokenKind::Ident(word) if word == keyword)
            && matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(_))
            )
    }

    /// `namespace A::B` or `using A::B` on its own line.
    fn header_declaration(&mut self, keyword: &str) -> Result<NamespaceDecl, Diagnostic> {
        let start = self.take().span;
        if self.newline_before_current() {
            return Err(self.error_of(
                DiagnosticKind::HeaderPathOnSameLine,
                format!("write the {keyword} path on the same line as '{keyword}'"),
            ));
        }
        let mut path = self.ident()?;
        let mut segments = 1;
        loop {
            if (self.at(&TokenKind::Dot) || self.at(&TokenKind::DoubleColon))
                && !self.newline_before_current()
            {
                return Err(self.error_of(DiagnosticKind::HeaderPathSpacing, format!(
                    "join {keyword} path segments with '::' and no spaces, as in 'Sample::Features'"
                )));
            }
            if !self.eat(&TokenKind::PathSep) {
                break;
            }
            let segment = self.ident()?;
            segments += 1;
            if segments > 16 {
                return Err(Diagnostic::of(
                    DiagnosticKind::HeaderPathTooLong,
                    format!("{keyword} paths are limited to 16 segments"),
                    segment.span,
                ));
            }
            path.text.push_str("::");
            path.text.push_str(&segment.text);
            path.span = path.span.through(segment.span);
        }
        if !self.at(&TokenKind::End) && !self.newline_before_current() {
            return Err(self.error_of(
                DiagnosticKind::ExpectedLineBreak,
                format!("expected a line break after the {keyword} path"),
            ));
        }
        Ok(NamespaceDecl {
            span: start.through(path.span),
            path,
        })
    }

    /// Appends the `::Segment`s of a namespace path to its first segment `name`.
    fn path_segments(&mut self, name: &mut Ident) -> Result<(), Diagnostic> {
        let mut segments = 1;
        while self.eat(&TokenKind::PathSep) {
            let segment = self.ident()?;
            segments += 1;
            if segments > 17 {
                return Err(Diagnostic::of(
                    DiagnosticKind::NamespacePathTooLong,
                    "namespace paths are limited to 16 segments before the module name",
                    segment.span,
                ));
            }
            name.text.push_str("::");
            name.text.push_str(&segment.text);
            name.span = name.span.through(segment.span);
        }
        Ok(())
    }

    /// Reads a namespace path and then up to `segments` dot-separated
    /// identifiers, as in `Sample::Shape.Union.Case` patterns.
    pub(super) fn qualified_path(&mut self, segments: usize) -> Result<Ident, Diagnostic> {
        let mut name = self.ident()?;
        self.path_segments(&mut name)?;
        for _ in 1..segments {
            if !self.eat(&TokenKind::Dot) {
                break;
            }
            let member = self.ident()?;
            name.text.push('.');
            name.text.push_str(&member.text);
            name.span = name.span.through(member.span);
        }
        if self.at(&TokenKind::Dot) {
            return Err(Diagnostic::of(
                DiagnosticKind::QualifiedNameTooLong,
                "qualified names exceed the 18-segment compiler limit",
                name.span,
            ));
        }
        Ok(name)
    }

    fn type_variable(&mut self) -> Result<Ident, Diagnostic> {
        let token = self.expect(
            &TokenKind::TypeVariable(String::new()),
            "a type variable such as 'a",
        )?;
        let TokenKind::TypeVariable(text) = token.kind else {
            unreachable!()
        };
        Ok(Ident {
            text,
            span: token.span,
            provenance: Provenance::User,
        })
    }

    fn class_parameter(&mut self) -> Result<(Ident, Kind), Diagnostic> {
        let variable = self.type_variable()?;
        let kind = if self.eat(&TokenKind::Colon) {
            self.kind_expression()?
        } else {
            Kind::Type
        };
        Ok((variable, kind))
    }

    fn kind_expression(&mut self) -> Result<Kind, Diagnostic> {
        self.enter()?;
        let left = if self.eat(&TokenKind::Star) {
            Kind::Type
        } else if self.eat(&TokenKind::LeftParen) {
            let kind = self.kind_expression()?;
            self.expect(&TokenKind::RightParen, "')' after kind")?;
            kind
        } else {
            return Err(self.error_of(
                DiagnosticKind::ExpectedKind,
                "expected '*' or a parenthesized kind",
            ));
        };
        let result = if self.eat(&TokenKind::Arrow) {
            Kind::Arrow(Box::new(left), Box::new(self.kind_expression()?))
        } else {
            left
        };
        self.nesting -= 1;
        Ok(result)
    }

    fn variable_type(&mut self) -> Result<TypeExprKind, Diagnostic> {
        let mut variable = self.type_variable()?;
        if self.at(&TokenKind::Less) && self.current().span.start == self.previous_end {
            variable.text.insert(0, '\'');
            Ok(TypeExprKind::Apply(
                Box::new(variable),
                self.angle_list(Self::type_expr)?.into_boxed_slice(),
            ))
        } else {
            Ok(TypeExprKind::Variable(variable.text))
        }
    }

    fn type_parameters(&mut self) -> Result<Vec<Ident>, Diagnostic> {
        if self.at(&TokenKind::Less) {
            self.angle_list(Self::type_parameter)
        } else if self.at(&TokenKind::TypeVariable(String::new())) {
            Err(self.error_of(
                DiagnosticKind::TypeParametersNeedAngleBrackets,
                "enclose type parameters in '<...>', as in Name<'a, 'b>",
            ))
        } else {
            Ok(Vec::new())
        }
    }

    fn function_type_parameters(&mut self) -> Result<Vec<Ident>, Diagnostic> {
        if self.at(&TokenKind::Less)
            && self.tokens.get(self.position + 1).is_some_and(|next| {
                matches!(next.kind, TokenKind::Const | TokenKind::TypeVariable(_))
            })
        {
            self.angle_list(Self::function_type_parameter)
        } else if self.at(&TokenKind::TypeVariable(String::new())) {
            Err(self.error_of(
                DiagnosticKind::TypeParametersNeedAngleBrackets,
                "enclose type parameters in '<...>', as in Name<'a, 'b>",
            ))
        } else {
            Ok(Vec::new())
        }
    }

    fn function_type_parameter(&mut self) -> Result<Ident, Diagnostic> {
        if !self.eat(&TokenKind::Const) {
            return self.type_variable();
        }
        let mut name = self.ident()?;
        self.expect(
            &TokenKind::Colon,
            "':' and 'i64' or 'bool' after the const parameter",
        )?;
        let ty = self.ident()?;
        if ty.text == "i64" {
            name.text.insert(0, '#');
            Ok(name)
        } else if ty.text == "bool" {
            name.text.insert_str(0, "#?");
            Ok(name)
        } else {
            Err(Diagnostic::of(
                DiagnosticKind::LengthParameterType,
                "a const parameter has type 'i64' or 'bool', as in 'const N: i64' or 'const B: bool'",
                ty.span,
            ))
        }
    }

    /// A declared type parameter `'a`, or a length parameter `const N: i64` (A16 Phase 2). A
    /// length parameter keeps its name with a `#` prefix, so it never collides with a type
    /// variable; `Type::Variable("#N")` stands for the length until it is substituted.
    fn type_parameter(&mut self) -> Result<Ident, Diagnostic> {
        if !self.eat(&TokenKind::Const) {
            return self.type_variable();
        }
        let mut name = self.ident()?;
        self.expect(
            &TokenKind::Colon,
            "':' and 'i64' after the length parameter",
        )?;
        let ty = self.ident()?;
        if ty.text != "i64" {
            return Err(Diagnostic::of(
                DiagnosticKind::LengthParameterType,
                "a length parameter has type 'i64', as in 'const N: i64'",
                ty.span,
            ));
        }
        name.text.insert(0, '#');
        Ok(name)
    }

    fn angle_list<T>(
        &mut self,
        element: fn(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<Vec<T>, Diagnostic> {
        if self.at(&TokenKind::Less) && self.current().span.start != self.previous_end {
            return Err(self.error_of(
                DiagnosticKind::AngleBracketSpacing,
                "'<' must immediately follow the name",
            ));
        }
        self.expect(&TokenKind::Less, "'<' before type parameters or arguments")?;
        let mut elements = Vec::new();
        loop {
            if elements.len() >= MAX_NESTING {
                return Err(self.error_of(
                    DiagnosticKind::TooManyTypeArguments,
                    "too many type parameters or arguments",
                ));
            }
            elements.push(element(self)?);
            if !self.eat(&TokenKind::Comma) || self.at_type_close() {
                break;
            }
        }
        self.type_close()?;
        Ok(elements)
    }

    fn single_type_argument(&mut self) -> Result<TypeExpr, Diagnostic> {
        let mut arguments = self.angle_list(Self::type_expr)?;
        if arguments.len() != 1 {
            return Err(self.error_of(
                DiagnosticKind::ExpectedSingleTypeArgument,
                "expected exactly one type argument",
            ));
        }
        Ok(arguments.remove(0))
    }

    fn at_type_close(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::Greater
                | TokenKind::GreaterEqual
                | TokenKind::DoubleGreater
                | TokenKind::TripleGreater
                | TokenKind::TripleGreaterEqual
        )
    }

    fn type_close(&mut self) -> Result<(), Diagnostic> {
        let remainder = match self.current().kind {
            TokenKind::Greater => {
                self.take();
                return Ok(());
            }
            TokenKind::GreaterEqual => TokenKind::Equal,
            TokenKind::DoubleGreater => TokenKind::Greater,
            TokenKind::TripleGreater => TokenKind::DoubleGreater,
            TokenKind::TripleGreaterEqual => {
                let mut rest = self.current().clone();
                rest.kind = TokenKind::DoubleGreater;
                rest.span.start += 1;
                rest.span.end -= 1;
                let mut eq = self.current().clone();
                eq.kind = TokenKind::Equal;
                eq.span.start = rest.span.end;
                self.previous_end = rest.span.start;
                self.type_remainder = Some(rest);
                self.type_trailing = Some(eq);
                return Ok(());
            }
            _ => {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedTypeClose,
                    "expected '>' after type parameters or arguments",
                ));
            }
        };
        // Consume one '>' without inserting tokens or changing expression operators.
        let mut token = self.current().clone();
        token.kind = remainder;
        token.span.start += 1;
        self.previous_end = token.span.start;
        self.type_remainder = Some(token);
        Ok(())
    }

    fn instance_method(&mut self) -> Result<Definition, Diagnostic> {
        let pure = matches!(&self.current().kind, TokenKind::Ident(name) if name == "pure")
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|token| matches!(token.kind, TokenKind::Fn | TokenKind::Let));
        if pure {
            self.position += 1;
        }
        let anonymous = self.eat(&TokenKind::Let);
        if !anonymous {
            self.expect(&TokenKind::Fn, "a 'fn' or 'let' method definition, or '}'")?;
        }
        let recursive = self.eat(&TokenKind::Rec);
        let name = self.member_ident()?;
        let mut definition = self.definition(name.clone(), false)?;
        definition.pure = pure;
        definition.recursion = recursive.then_some(name.text);
        if anonymous
            && (!definition.parameters.is_empty()
                || !matches!(definition.body.kind, ExprKind::Lambda(..)))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::LetFunctionNeedsLambda,
                "a 'let' method implementation needs a lambda",
                definition.name.span,
            ));
        }
        Ok(definition)
    }

    fn constraints(&mut self) -> Result<Vec<ConstraintExpr>, Diagnostic> {
        let mut constraints = Vec::new();
        // A constraint prefix always ends in => before the next declaration/body.
        let has_constraints = self.constraint_prefix();
        if has_constraints {
            let grouped = self.eat(&TokenKind::LeftParen);
            loop {
                let class = self.qualified_ident()?;
                let (ty, extra_args) = if class.text == "Iterator" {
                    let mut arguments = self.angle_list(Self::type_expr)?;
                    if arguments.len() != 2 {
                        return Err(self.error_of(
                            DiagnosticKind::ExpectedSingleTypeArgument,
                            "Iterator constraints take two type arguments: Iterator<Self, Item>",
                        ));
                    }
                    let ty = arguments.remove(0);
                    (ty, arguments)
                } else {
                    let ty = self.single_type_argument()?;
                    if matches!(
                        class.text.as_str(),
                        "AddAssign"
                            | "SubAssign"
                            | "MulAssign"
                            | "DivAssign"
                            | "RemAssign"
                            | "IndexBorrowMut"
                    ) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ExpectedSingleTypeArgument,
                            format!("{} cannot be used as a type class constraint", class.text),
                            class.span,
                        ));
                    }
                    (ty, Vec::new())
                };
                constraints.push(ConstraintExpr {
                    name: ConstraintName::Class(class),
                    ty,
                    extra_args,
                });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            if grouped {
                self.expect(&TokenKind::RightParen, "')' after constraints")?;
            }
            self.expect(&TokenKind::FatArrow, "'=>' after constraints")?;
        }
        Ok(constraints)
    }

    fn signature(
        &mut self,
        name: Ident,
        exported: bool,
        column: usize,
        pure: bool,
    ) -> Result<SignatureDecl, Diagnostic> {
        let mut constraints = self.constraints()?;
        let ty = self.type_expr()?;
        let (mut parameters, mut result) = match ty.kind {
            TypeExprKind::Function(parameters, result) => (parameters, *result),
            _ => (Vec::new(), ty),
        };
        while !pure
            && !parameters.is_empty()
            && matches!(&result.kind, TypeExprKind::Function(parameters, _) if !parameters.is_empty())
        {
            let TypeExprKind::Function(more, tail) = result.kind else {
                unreachable!()
            };
            parameters.extend(more);
            result = *tail;
        }
        let constraint_column = self.column(self.current().span);
        while self.at(&TokenKind::At) {
            // The attribute of the next declaration, at its column, after a signature without a body
            // (and after its constraint lines, which are indented further): an identifier after '@',
            // since a constraint line names a type variable (M22).
            if self.newline_before_current()
                && self.column(self.current().span) <= column
                && matches!(
                    self.tokens.get(self.position + 1).map(|token| &token.kind),
                    Some(TokenKind::Ident(_))
                )
            {
                break;
            }
            if !self.newline_before_current()
                || constraint_column <= column
                || self.column(self.current().span) != constraint_column
            {
                return Err(self.error_of(
                    DiagnosticKind::ConstraintLineIndentation,
                    "constraint lines must be indented after the 'def' signature",
                ));
            }
            self.take();
            if self.newline_before_current() {
                return Err(self.error_of(
                    DiagnosticKind::MalformedConstraintLine,
                    "expected a type variable after '@' on the same line",
                ));
            }
            let variable = self.type_variable()?;
            let ty = TypeExpr {
                kind: TypeExprKind::Variable(variable.text),
                span: variable.span,
            };
            if self.newline_before_current() {
                return Err(self.error_of(
                    DiagnosticKind::MalformedConstraintLine,
                    "expected ':' on the constraint line",
                ));
            }
            self.expect(&TokenKind::Colon, "':' before the constraint list")?;
            loop {
                if self.newline_before_current() {
                    return Err(self.error_of(
                        DiagnosticKind::MalformedConstraintLine,
                        "expected a type class or '#function' on the constraint line",
                    ));
                }
                let name = if self.at(&TokenKind::LeftParen)
                    && self
                        .tokens
                        .get(self.position + 1)
                        .is_some_and(|token| token.kind == TokenKind::Hash)
                {
                    // `(#name: Type)` declares the constrained function's type.
                    self.take();
                    self.take();
                    let function = self.ident()?;
                    self.expect(&TokenKind::Colon, "':' and the function's type")?;
                    let ty = self.type_expr()?;
                    self.expect(&TokenKind::RightParen, "')' after the function constraint")?;
                    ConstraintName::Function(function, Some(Box::new(ty)))
                } else if self.eat(&TokenKind::Hash) {
                    if self.newline_before_current() {
                        return Err(self.error_of(
                            DiagnosticKind::MalformedConstraintLine,
                            "expected a function name after '#' on the same line",
                        ));
                    }
                    ConstraintName::Function(self.ident()?, None)
                } else {
                    ConstraintName::Class(self.qualified_ident()?)
                };
                let extra_args = if matches!(&name, ConstraintName::Class(class) if class.text == "Iterator")
                {
                    if !self.at(&TokenKind::Less) {
                        return Err(self.error_of(
                            DiagnosticKind::ExpectedSingleTypeArgument,
                            "Iterator constraints take two type arguments: Iterator<Self, Item>",
                        ));
                    }
                    let arguments = self.angle_list(Self::type_expr)?;
                    if arguments.len() != 1 {
                        return Err(self.error_of(
                            DiagnosticKind::ExpectedSingleTypeArgument,
                            "Iterator constraint lines take one item type argument: '@\'it : Iterator<Item>'",
                        ));
                    }
                    arguments
                } else {
                    Vec::new()
                };
                constraints.push(ConstraintExpr {
                    name,
                    ty: ty.clone(),
                    extra_args,
                });
                if self.newline_before_current() || !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        Ok(SignatureDecl {
            doc: None,
            name,
            regions: Vec::new(),
            recursion: None,
            visibility: Visibility::Public,
            exported,
            constant: false,
            pure,
            parameters,
            result,
            constraints,
            link: None,
            view: false,
            data: None,
        })
    }

    fn constraint_prefix(&self) -> bool {
        for (offset, token) in self.remaining_tokens().enumerate() {
            match token.kind {
                TokenKind::FatArrow => return true,
                TokenKind::Fn
                    if self
                        .tokens
                        .get(self.position + offset + 1)
                        .is_some_and(|next| next.kind == TokenKind::LeftParen) => {}
                TokenKind::DocComment(_)
                | TokenKind::Def
                | TokenKind::Private
                | TokenKind::Let
                | TokenKind::Fn
                | TokenKind::And
                | TokenKind::Equal
                | TokenKind::LeftBrace
                | TokenKind::RightBrace
                | TokenKind::End => return false,
                _ => {}
            }
        }
        false
    }

    /// A `fn` definition. `contracts`: whether its body may start with contract lines, which only
    /// a top-level function's may (A21).
    fn definition(&mut self, name: Ident, contracts: bool) -> Result<Definition, Diagnostic> {
        let mut parameters = Vec::new();
        while !self.at(&TokenKind::Equal) && !self.at(&TokenKind::Pipe) {
            let mutable = self.eat(&TokenKind::Mut);
            parameters.push((self.ident()?, mutable));
        }
        let body = if self.at(&TokenKind::Pipe) {
            self.guarded_definition(&parameters)?
        } else {
            self.take();
            // A21: the body's first lines may be contract lines.
            if contracts {
                self.contract_site = Some(self.position);
            }
            let method = std::mem::replace(&mut self.method_body, !contracts);
            let body = self.body_expression();
            self.method_body = method;
            body?
        };
        Ok(Definition {
            pure: false,
            name,
            recursion: None,
            parameters,
            body,
        })
    }

    pub(crate) fn define(
        signature: SignatureDecl,
        type_parameters: Vec<Ident>,
        mut definition: Definition,
    ) -> Result<FunctionDecl, Diagnostic> {
        if signature.recursion != definition.recursion {
            return Err(Diagnostic::of(
                DiagnosticKind::MismatchedRecursiveGroup,
                "'def' and its implementation must have matching 'rec'/'and' groups",
                definition.name.span,
            ));
        }
        let mut unwrapped_unit = false;
        if signature.parameters.is_empty() && definition.parameters.is_empty() {
            let before = leading_lambdas(&definition.body);
            definition.body = unit_lambda_body(definition.body);
            unwrapped_unit = leading_lambdas(&definition.body) < before;
        }
        let mut definition =
            normalize_definition(definition, signature.pure, signature.parameters.len())?;
        if signature.parameters.len() < definition.parameters.len() {
            if !signature.pure
                && !signature.constant
                && !unwrapped_unit
                && maybe_type_alias(&signature.result)
            {
                let extra = definition.parameters.split_off(signature.parameters.len());
                let span = definition.body.span;
                let depth = definition.body.depth + 1;
                definition.body = Expr {
                    kind: ExprKind::Lambda(extra, Box::new(definition.body)),
                    span,
                    depth,
                };
            } else {
                return Err(Diagnostic::of(
                    DiagnosticKind::DefinitionParameterCountMismatch,
                    format!(
                        "signature expects {} parameters, definition has {}",
                        signature.parameters.len(),
                        definition.parameters.len()
                    ),
                    definition.name.span,
                ));
            }
        } else if definition.parameters.is_empty() && !signature.parameters.is_empty() {
            return Err(Diagnostic::of(
                DiagnosticKind::DefinitionParameterCountMismatch,
                format!(
                    "signature expects {} parameters, definition has {}",
                    signature.parameters.len(),
                    definition.parameters.len()
                ),
                definition.name.span,
            ));
        }
        let mut types = signature.parameters;
        let remaining = types.split_off(definition.parameters.len());
        let result = if remaining.is_empty() {
            signature.result
        } else {
            let span = remaining[0].span.through(signature.result.span);
            TypeExpr {
                kind: TypeExprKind::Function(remaining, Box::new(signature.result)),
                span,
            }
        };
        Ok(FunctionDecl {
            doc: signature.doc,
            name: definition.name,
            type_parameters,
            regions: signature.regions,
            recursion: definition.recursion,
            visibility: signature.visibility,
            exported: signature.exported,
            constant: signature.constant,
            pure: signature.pure,
            parameters: definition
                .parameters
                .into_iter()
                .zip(types)
                .map(|((name, mutable), ty)| Parameter {
                    name,
                    mutable,
                    ty,
                    json: None,
                    bits: None,
                })
                .collect(),
            result,
            constraints: signature.constraints,
            body: definition.body,
            contracts: Vec::new(),
        })
    }

    /// The fields of a record declaration. A field may start with `@json "name"` and end with `@bits(W)`.
    fn record_fields(&mut self, is_packed: bool) -> Result<Vec<Parameter>, Diagnostic> {
        let mut fields = Vec::new();
        if !self.at(&TokenKind::RightBrace) {
            loop {
                let json = self.json_attribute("record field")?;
                let mutable = self.eat(&TokenKind::Mut);
                let name = self.field_ident()?;
                self.expect(&TokenKind::Colon, "':' and a type")?;
                let (ty, shorthand_bits) = if is_packed && let Some(length) = self.length_literal()
                {
                    (length, true)
                } else {
                    (self.type_expr()?, false)
                };
                let bits = self.bits_attribute()?;
                if shorthand_bits && let Some((_, bits_span)) = bits {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "shorthand bit-width field already gives its width; write 'field: 12' or 'field: i16u @bits(12)'",
                        bits_span,
                    ));
                }
                if let Some((_, repeat_span)) = self.bits_attribute()? {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "'@bits' is written twice on one field; remove one",
                        repeat_span,
                    ));
                }
                fields.push(Parameter {
                    name,
                    ty,
                    mutable,
                    json,
                    bits,
                });
                if !self.eat(&TokenKind::Comma) || self.at(&TokenKind::RightBrace) {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RightBrace, "the closing delimiter")?;
        Ok(fields)
    }

    /// `@bits(W)` after a record field's type (A50).
    fn bits_attribute(&mut self) -> Result<Option<(u64, Span)>, Diagnostic> {
        if !self.at(&TokenKind::At)
            || !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "bits"
            )
        {
            return Ok(None);
        }
        let at = self.current().span;
        self.take();
        let mut span = at.through(self.take().span);
        let arg_err = |span: Span| {
            Diagnostic::of(
                DiagnosticKind::ExpectedToken,
                "'@bits' takes a decimal integer bit width, as in '@bits(12)'",
                span,
            )
        };
        if !self.eat(&TokenKind::LeftParen) {
            return Err(arg_err(span));
        }
        let val_span = self.current().span;
        let width = match &self.current().kind {
            TokenKind::Integer(text) if text.bytes().all(|byte| byte.is_ascii_digit()) => {
                text.parse::<u64>().unwrap_or(u64::MAX)
            }
            _ => return Err(arg_err(val_span)),
        };
        self.take();
        if !self.at(&TokenKind::RightParen) {
            return Err(arg_err(self.current().span));
        }
        span = span.through(self.take().span);
        Ok(Some((width, span)))
    }

    /// `@json "name"` before a record field or a union case (D08): the key or tag that derived
    /// `Encode`/`Decode` use instead of the declared name. Other attributes are not allowed there.
    #[inline(never)]
    fn json_attribute(&mut self, place: &str) -> Result<Option<JsonName>, Diagnostic> {
        if !self.at(&TokenKind::At) {
            return Ok(None);
        }
        let start = self.current().span;
        if self.cfg_ahead() {
            return Err(self.misplaced_cfg_here(&format!("a {place}")));
        }
        if !matches!(
            self.tokens.get(self.position + 1).map(|token| &token.kind),
            Some(TokenKind::Ident(name)) if name == "json"
        ) {
            return Err(self.error_of(
                DiagnosticKind::MisplacedJsonAttribute,
                format!("only '@json \"name\"' can come before a {place}"),
            ));
        }
        self.take();
        self.take();
        let TokenKind::String(StringLiteral::Utf16(units)) = &self.current().kind else {
            return Err(self.error_of(
                DiagnosticKind::InvalidJsonAttribute,
                "expected the JSON name as a string literal after '@json', as in '@json \"name\"'",
            ));
        };
        let json = JsonName {
            units: units.clone(),
            span: start.through(self.current().span),
        };
        self.take();
        if self.at(&TokenKind::At) {
            return Err(self.error_of(
                DiagnosticKind::DuplicateJsonAttribute,
                format!("a {place} takes one '@json' attribute"),
            ));
        }
        Ok(Some(json))
    }

    fn parameters(&mut self, end: TokenKind) -> Result<Vec<Parameter>, Diagnostic> {
        let mut parameters = Vec::new();
        if !self.at(&end) {
            loop {
                let mutable = self.eat(&TokenKind::Mut);
                let name = self.ident()?;
                self.expect(&TokenKind::Colon, "':' and a type")?;
                let ty = self.type_expr()?;
                parameters.push(Parameter {
                    name,
                    ty,
                    mutable,
                    json: None,
                    bits: None,
                });
                if !self.eat(&TokenKind::Comma) || self.at(&end) {
                    break;
                }
            }
        }
        self.expect(&end, "the closing delimiter")?;
        Ok(parameters)
    }

    fn type_expr(&mut self) -> Result<TypeExpr, Diagnostic> {
        if self.region_list_ahead() {
            return self.quantified_type();
        }
        let first = self.type_product()?;
        if !self.eat(&TokenKind::Arrow) {
            return Ok(first);
        }
        let mut parameters = vec![first];
        let result = loop {
            let next = self.type_product()?;
            if !self.eat(&TokenKind::Arrow) {
                break next;
            }
            if parameters.len() >= MAX_NESTING {
                return Err(self.error_of(
                    DiagnosticKind::TooManyFunctionParameters,
                    "too many function parameters",
                ));
            }
            parameters.push(next);
        };
        let span = parameters[0].span.through(result.span);
        Ok(TypeExpr {
            kind: TypeExprKind::Function(parameters, Box::new(result)),
            span,
        })
    }

    /// `{r s} A -> B`, a function type with its own regions. The checker decides where it may appear.
    fn quantified_type(&mut self) -> Result<TypeExpr, Diagnostic> {
        self.enter()?;
        let start = self.current().span;
        let regions = self.region_list()?;
        if self.region_list_ahead() {
            return Err(self.error_of(
                DiagnosticKind::MisplacedRegionList,
                "write one region list before a function type",
            ));
        }
        let inner = self.type_expr()?;
        self.nesting -= 1;
        Ok(TypeExpr {
            span: start.through(inner.span),
            kind: TypeExprKind::Quantified(regions.into_boxed_slice(), Box::new(inner)),
        })
    }

    fn own_type_ahead(&self) -> bool {
        if self.probing_own {
            return true;
        }
        let mut probe = self.probe();
        probe.probing_own = true;
        // The caller already entered this primary; the probe enters it again.
        probe.nesting -= 1;
        if !probe
            .type_primary()
            .is_ok_and(|ty| matches!(ty.kind, TypeExprKind::Own(_)))
        {
            return false;
        }
        if self.extern_signature {
            probe.at(&TokenKind::Arrow)
        } else {
            matches!(
                probe.current().kind,
                TokenKind::Arrow
                    | TokenKind::Equal
                    | TokenKind::Comma
                    | TokenKind::RightParen
                    | TokenKind::RightBracket
                    | TokenKind::RightList
                    | TokenKind::RightBrace
                    | TokenKind::Greater
            )
        }
    }

    fn type_primary(&mut self) -> Result<TypeExpr, Diagnostic> {
        self.enter()?;
        let start = self.current().span;
        let kind = if self.at(&TokenKind::Ampersand) {
            let token = self.take();
            self.record_symbolic_type(&token);
            self.reference_type(start)?
        } else if self.eat(&TokenKind::Ref) {
            self.reference_type(start)?
        } else if matches!(&self.current().kind, TokenKind::Ident(name) if name == "pure")
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|token| token.kind == TokenKind::LeftParen)
        {
            self.position += 1;
            TypeExprKind::Pure(Box::new(self.type_primary()?))
        } else if self.eat(&TokenKind::Mut) {
            TypeExprKind::Mut(Box::new(self.type_primary()?))
        } else if matches!(&self.current().kind, TokenKind::Ident(name) if name == "own")
            && self.type_offside.is_none()
            && self.tokens.get(self.position + 1).is_some_and(|token| {
                matches!(
                    token.kind,
                    TokenKind::Ident(_)
                        | TokenKind::TypeVariable(_)
                        | TokenKind::LeftParen
                        | TokenKind::LeftBrace
                        | TokenKind::LeftBracket
                        | TokenKind::LeftList
                        | TokenKind::Ref
                        | TokenKind::Ampersand
                        | TokenKind::AndAnd
                        | TokenKind::Dyn
                        | TokenKind::Fn
                        | TokenKind::Mut
                ) && (token.kind != TokenKind::Fn
                    || self
                        .tokens
                        .get(self.position + 2)
                        .is_some_and(|token| token.kind == TokenKind::LeftParen))
            })
            && self.own_type_ahead()
        {
            self.position += 1;
            TypeExprKind::Own(Box::new(self.type_primary()?))
        } else if self.at(&TokenKind::AndAnd) {
            let token = self.take();
            self.record_symbolic_type(&token);
            // As in Rust, `&&T` is `& &T` and `&&mut T` is `& &mut T`.
            let mutable = self.eat(&TokenKind::Mut);
            let value = self.type_primary()?;
            let span = Span {
                start: start.start + 1,
                ..start.through(value.span)
            };
            TypeExprKind::Reference(
                Box::new(TypeExpr {
                    kind: TypeExprKind::Reference(Box::new(value), mutable),
                    span,
                }),
                false,
            )
        } else if self.at(&TokenKind::TypeVariable(String::new())) {
            self.variable_type()?
        } else if self.eat(&TokenKind::LeftParen) {
            let ty = self.type_expr()?;
            if self.at(&TokenKind::Pipe) || self.at(&TokenKind::OrOr) {
                self.anonymous_union_members(ty)?
            } else {
                self.expect(&TokenKind::RightParen, "')' after the type")?;
                ty.kind
            }
        } else if self.at(&TokenKind::Fn)
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|token| token.kind == TokenKind::LeftParen)
        {
            self.take();
            self.take();
            let mut parameters = Vec::new();
            if !self.at(&TokenKind::RightParen) {
                loop {
                    parameters.push(self.type_expr()?);
                    if !self.eat(&TokenKind::Comma) || self.at(&TokenKind::RightParen) {
                        break;
                    }
                }
            }
            self.expect(&TokenKind::RightParen, "')'")?;
            self.expect(&TokenKind::Arrow, "'->' in a function type")?;
            TypeExprKind::Function(parameters, Box::new(self.type_expr()?))
        } else if self.at(&TokenKind::LeftBracket) || self.at(&TokenKind::LeftList) {
            let list = self.take().kind == TokenKind::LeftList;
            let element = self.type_expr()?;
            self.close_bracket_type(list, element)?
        } else if self.refined_type_ahead() {
            self.refined_type()?
        } else if self.eat(&TokenKind::Dyn) {
            self.dyn_type()?
        } else {
            let mut name = self.qualified_ident()?;
            // The builtin types `Array` and `Vec` belong to the std namespace too.
            if let Some(builtin @ ("Array" | "Vec")) = name
                .text
                .strip_prefix(crate::stdlib::NAMESPACE)
                .and_then(|rest| rest.strip_prefix("::"))
            {
                name.text = builtin.into();
            }
            if name.text == "Array" && self.at(&TokenKind::Less) {
                TypeExprKind::Array(Box::new(self.single_type_argument()?))
            } else if self.at(&TokenKind::Less) && self.current().span.start == self.previous_end {
                TypeExprKind::Apply(Box::new(name), self.type_arguments()?.into_boxed_slice())
            } else {
                TypeExprKind::Named(name.text)
            }
        };
        self.nesting -= 1;
        self.finish_type_primary(kind, start)
    }

    /// The members of an anonymous union `(A | B | ...)` after the first one, through the closing
    /// `)` (A24); kept out of `type_primary` so that its recursive frame stays small. The list is
    /// capped like every other list of the parser; the checker allows 32 members after flattening.
    #[inline(never)]
    fn anonymous_union_members(&mut self, first: TypeExpr) -> Result<TypeExprKind, Diagnostic> {
        let mut members = vec![first];
        loop {
            if self.at(&TokenKind::OrOr) {
                return Err(self.error_of(
                    DiagnosticKind::AnonymousUnionDoubleBar,
                    "use a single '|' between the members of an anonymous union, as in (i64 | string)",
                ));
            }
            if !self.eat(&TokenKind::Pipe) {
                break;
            }
            if members.len() >= MAX_NESTING {
                return Err(self.error_of(
                    DiagnosticKind::TooManyAnonymousUnionMembers,
                    "too many members in an anonymous union",
                ));
            }
            members.push(self.type_expr()?);
        }
        self.expect(&TokenKind::RightParen, "')' after the type")?;
        self.uses_anonymous_unions = true;
        Ok(TypeExprKind::AnonymousUnion(members.into_boxed_slice()))
    }

    /// The rest of `[T]`, `[|T|]`, `[T..]` (C08), or `[T; N]` (A16) after the element type; kept
    /// out of `type_primary` so that its recursive frame stays small.
    #[inline(never)]
    fn close_bracket_type(
        &mut self,
        list: bool,
        element: TypeExpr,
    ) -> Result<TypeExprKind, Diagnostic> {
        let element = Box::new(element);
        if self.at(&TokenKind::Semicolon) {
            if list {
                return Err(self.error_of(DiagnosticKind::ListTypeWithLength,
                    "list types use '[|T|]', without a length; use '[T; N]' for a fixed-length array",
                ));
            }
            self.take();
            let length = self.fixed_array_length()?;
            self.expect(&TokenKind::RightBracket, "']'")?;
            Ok(TypeExprKind::FixedArray(element, Box::new(length)))
        } else if list {
            self.expect(&TokenKind::RightList, "'|]'")?;
            Ok(TypeExprKind::List(element))
        } else if self.eat(&TokenKind::DotDot) {
            self.expect(&TokenKind::RightBracket, "']'")?;
            Ok(TypeExprKind::ArrayView(element))
        } else {
            self.expect(&TokenKind::RightBracket, "']'")?;
            Ok(TypeExprKind::Array(element))
        }
    }

    /// The length of `[T; N]` (A16, A45): a decimal integer literal without a suffix, a
    /// parenthesized constant expression `(A + B)`, or the name of a length parameter or constant.
    #[inline(never)]
    fn fixed_array_length(&mut self) -> Result<TypeExpr, Diagnostic> {
        if let Some(length) = self.length_literal() {
            return Ok(length);
        }
        if self.at(&TokenKind::LeftParen) {
            return self.parenthesized_const_type_expr();
        }
        if !matches!(self.current().kind, TokenKind::Ident(_)) {
            return Err(self.error_of(
                DiagnosticKind::InvalidFixedArrayLength,
                "a fixed array length must be an integer literal without a suffix, a constant name, or a parenthesized constant expression, for example '[f64; 3]'",
            ));
        }
        let name = self.qualified_ident()?;
        Ok(TypeExpr {
            kind: TypeExprKind::Named(name.text),
            span: name.span,
        })
    }

    #[inline(never)]
    fn parenthesized_const_type_expr(&mut self) -> Result<TypeExpr, Diagnostic> {
        self.enter()?;
        let outer_offside = self.type_offside.take();
        let outer_pattern_arrow = std::mem::replace(&mut self.pattern_type_arrow, false);
        let outer_slice = self.slice_context.take();
        let outer_stop_dotdot = std::mem::replace(&mut self.stop_at_slice_dotdot, false);
        let result = self.grouped_expression();
        self.type_offside = outer_offside;
        self.pattern_type_arrow = outer_pattern_arrow;
        self.slice_context = outer_slice;
        self.stop_at_slice_dotdot = outer_stop_dotdot;
        self.nesting -= 1;
        let expr = result?;
        let span = expr.span;
        Ok(TypeExpr {
            kind: TypeExprKind::ConstExpr(Box::new(expr)),
            span,
        })
    }

    /// A decimal integer literal without a suffix, as a length; larger values saturate.
    #[inline(never)]
    fn length_literal(&mut self) -> Option<TypeExpr> {
        let TokenKind::Integer(text) = &self.current().kind else {
            return None;
        };
        if !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let kind = TypeExprKind::Length(text.parse().unwrap_or(u64::MAX));
        let span = self.take().span;
        Some(TypeExpr { kind, span })
    }

    /// Type arguments in `<...>`: types, or lengths / parenthesized constant expressions such as
    /// the `3` of `Grid<f64, 3>` or `(N + 1)` of `Grid<f64, (N + 1)>` (A16, A45).
    fn type_arguments(&mut self) -> Result<Vec<TypeExpr>, Diagnostic> {
        if self.at(&TokenKind::Less) && self.current().span.start != self.previous_end {
            return Err(self.error_of(
                DiagnosticKind::AngleBracketSpacing,
                "'<' must immediately follow the name",
            ));
        }
        self.expect(&TokenKind::Less, "'<' before type parameters or arguments")?;
        let mut elements = Vec::new();
        loop {
            if elements.len() >= MAX_NESTING {
                return Err(self.error_of(
                    DiagnosticKind::TooManyTypeArguments,
                    "too many type parameters or arguments",
                ));
            }
            let element = if let Some(length) = self.length_literal() {
                length
            } else if self.at(&TokenKind::LeftParen) {
                let mut probe = self.probe();
                if probe.type_expr().is_ok()
                    && (probe.at(&TokenKind::Comma) || probe.at_type_close())
                {
                    self.type_expr()?
                } else {
                    self.parenthesized_const_type_expr()?
                }
            } else {
                self.type_expr()?
            };
            elements.push(element);
            if !self.eat(&TokenKind::Comma) || self.at_type_close() {
                break;
            }
        }
        self.type_close()?;
        Ok(elements)
    }

    /// The class names after `dyn` (A14): one name, or several in parentheses, as in
    /// `dyn (Shapes.Shape, Send)`. It never parses a nested type.
    #[inline(never)]
    fn dyn_type(&mut self) -> Result<TypeExprKind, Diagnostic> {
        let parenthesized = self.eat(&TokenKind::LeftParen);
        let mut classes = Vec::new();
        loop {
            if !matches!(self.current().kind, TokenKind::Ident(_)) {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedDynClass,
                    "expected a type class name after dyn",
                ));
            }
            classes.push(self.qualified_ident()?);
            if self.at(&TokenKind::Less) {
                return Err(self.error_of(
                    DiagnosticKind::DynWithTypeArguments,
                    "dyn takes a class name without type arguments; write dyn Shapes.Shape",
                ));
            }
            if !parenthesized || !self.eat(&TokenKind::Comma) || self.at(&TokenKind::RightParen) {
                break;
            }
            if classes.len() >= MAX_NESTING {
                return Err(self.error_of(
                    DiagnosticKind::TooManyDynClasses,
                    "too many classes after dyn",
                ));
            }
        }
        if parenthesized {
            self.expect(&TokenKind::RightParen, "')' after the classes of dyn")?;
        }
        Ok(TypeExprKind::Dyn(Box::new(DynTypeExpr {
            classes,
            borrowed: false,
        })))
    }

    /// Whether `{ ident :` starts at the current token (A60 refinement type).
    fn refined_type_ahead(&self) -> bool {
        self.at(&TokenKind::LeftBrace)
            && matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(_))
            )
            && matches!(
                self.tokens.get(self.position + 2).map(|token| &token.kind),
                Some(TokenKind::Colon)
            )
    }

    /// Parses `{ v: T | P }` (A60).
    #[inline(never)]
    fn refined_type(&mut self) -> Result<TypeExprKind, Diagnostic> {
        self.expect(&TokenKind::LeftBrace, "'{'")?;
        let binder = self.ident()?;
        self.expect(&TokenKind::Colon, "':' after the refinement binder name")?;
        let outer_offside = self.type_offside.take();
        let outer_pattern_arrow = std::mem::replace(&mut self.pattern_type_arrow, false);
        let outer_slice = self.slice_context.take();
        let outer_stop_dotdot = std::mem::replace(&mut self.stop_at_slice_dotdot, false);
        let delimited = self.enter_delimited();
        let parsed = (|| -> Result<(TypeExpr, Expr), Diagnostic> {
            let base = self.type_expr()?;
            self.expect(&TokenKind::Pipe, "'|' before the refinement predicate")?;
            let predicate = self.expression(0, false)?;
            self.expect(&TokenKind::RightBrace, "'}' after the refinement predicate")?;
            Ok((base, predicate))
        })();
        self.leave_delimited(delimited);
        self.type_offside = outer_offside;
        self.pattern_type_arrow = outer_pattern_arrow;
        self.slice_context = outer_slice;
        self.stop_at_slice_dotdot = outer_stop_dotdot;
        let (base, predicate) = parsed?;
        Ok(TypeExprKind::Refined(Box::new(RefinedTypeExpr {
            binder,
            base,
            predicate,
        })))
    }

    fn reference_type(&mut self, start: Span) -> Result<TypeExprKind, Diagnostic> {
        let mutable = self.eat(&TokenKind::Mut);
        let empty_regions = self.at(&TokenKind::LeftBrace)
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|token| token.kind == TokenKind::RightBrace);
        let regions = if self.region_list_ahead() || empty_regions {
            self.region_list()?
        } else {
            Vec::new()
        };
        let inner = self.type_primary()?;
        let span = start.through(inner.span);
        let reference = TypeExprKind::Reference(Box::new(inner), mutable);
        if regions.is_empty() {
            return Ok(reference);
        }
        if regions.len() != 1 {
            return Err(Diagnostic::of(
                DiagnosticKind::ReferenceRegionCount,
                "a reference has exactly one region",
                span,
            ));
        }
        Ok(TypeExprKind::Regions(
            Box::new(TypeExpr {
                kind: reference,
                span,
            }),
            regions.into_boxed_slice(),
        ))
    }

    fn finish_type_primary(
        &mut self,
        kind: TypeExprKind,
        start: Span,
    ) -> Result<TypeExpr, Diagnostic> {
        let mut ty = TypeExpr {
            kind,
            span: Span {
                end: self.previous_end,
                ..start
            },
        };
        if self.region_suffix && self.region_list_ahead() && !self.newline_before_current() {
            let regions = self.region_list()?;
            let span = Span {
                end: self.previous_end,
                ..ty.span
            };
            // `dyn C {r}` may hold borrows of the region (A14 Phase 2).
            if let TypeExprKind::Dyn(dyn_type) = &mut ty.kind {
                dyn_type.borrowed = true;
                self.dyn_types.push(ty.clone());
            }
            ty = TypeExpr {
                kind: TypeExprKind::Regions(Box::new(ty), regions.into_boxed_slice()),
                span,
            };
        } else if let TypeExprKind::Dyn(_) = &ty.kind {
            self.dyn_types.push(ty.clone());
        }
        Ok(ty)
    }

    fn make(&self, kind: ExprKind, span: Span, depth: usize) -> Result<Expr, Diagnostic> {
        if depth > MAX_NESTING {
            Err(Diagnostic::of(
                DiagnosticKind::ExpressionNestingTooDeep,
                format!("expression depth exceeds {MAX_NESTING}; introduce let bindings"),
                span,
            ))
        } else {
            Ok(Expr { kind, span, depth })
        }
    }

    fn block(&mut self) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let start = self.expect(&TokenKind::LeftBrace, "'{'")?.span;
        let outer = self.enter_delimited();
        let outer_entry = std::mem::replace(&mut self.in_entry_root, false);
        let result = if self.implicit_computation_ahead(None) {
            let mut body = self.implicit_computation(None, false)?;
            let end = self.expect(&TokenKind::RightBrace, "'}' after the computation")?;
            body.span = start.through(end.span);
            Ok(body)
        } else if matches!(
            self.current().kind,
            TokenKind::Let
                | TokenKind::Return
                | TokenKind::Do
                | TokenKind::RightBrace
                | TokenKind::At
        ) || self.use_binding_ahead()
        {
            self.block_after_open(start, None)
        } else {
            let first = self.expression(0, true);
            match first {
                Ok(first) => {
                    if self.eat(&TokenKind::With) {
                        self.record_update(start, first)
                    } else {
                        self.block_after_open(start, Some(first))
                    }
                }
                Err(err) => Err(err),
            }
        };
        self.in_entry_root = outer_entry;
        self.leave_delimited(outer);
        self.nesting -= 1;
        result
    }

    fn block_after_open(
        &mut self,
        start: Span,
        mut first: Option<Expr>,
    ) -> Result<Expr, Diagnostic> {
        let mut bindings = Vec::new();
        let mut depth = 0;
        let mut first_statement: Option<Span> = first.as_ref().map(|expr| expr.span);
        let result = loop {
            if first.is_none() && !self.at(&TokenKind::RightBrace) {
                let stmt_start = self.current().span;
                if let Some(first_span) = first_statement {
                    self.record_aligned_statement(first_span, stmt_start);
                } else {
                    first_statement = Some(stmt_start);
                }
            }
            let checked = first.is_none() && self.checked_attribute();
            let member = first.is_none() && self.continues_group(bindings.last());
            if first.is_none() && (member || self.eat(&TokenKind::Let)) {
                let mut binding = self.binding(self.in_routine, false, member, checked)?;
                if checked {
                    self.wrap_checked_binding(&mut binding)?;
                }
                depth = depth.max(binding.depth());
                bindings.push(binding);
            } else if first.is_none() && self.use_binding_ahead() {
                self.take();
                let mut binding = self.binding(self.in_routine, true, false, false)?;
                if checked {
                    self.wrap_checked_binding(&mut binding)?;
                }
                depth = depth.max(binding.depth());
                bindings.push(binding);
            } else if checked
                && (self.at(&TokenKind::Do)
                    || (self.at(&TokenKind::Return)
                        && self.tokens.get(self.position + 1).is_some_and(|next| {
                            next.kind == TokenKind::Bang
                                && next.span.start == self.current().span.end
                        })))
            {
                return Err(self.error_of(
                    DiagnosticKind::MisplacedCheckedAttribute,
                    "@checked applies to a let or expression statement in a block",
                ));
            } else if first.is_none()
                && self.at(&TokenKind::Return)
                && self.tokens.get(self.position + 1).is_some_and(|next| {
                    next.kind == TokenKind::Bang && next.span.start == self.current().span.end
                })
            {
                return Err(self.error_of(
                    DiagnosticKind::ReturnOutsideTaskEnd,
                    "'return!' is only allowed in a computation expression",
                ));
            } else if first.is_none() && self.at(&TokenKind::Do) {
                return Err(self.error_of(
                    DiagnosticKind::DoBangOutsideTask,
                    "'do!' is only allowed in a computation expression or a function body that runs IO directly",
                ));
            } else if first.is_none() && self.at(&TokenKind::RightBrace) {
                break self.make(ExprKind::Unit, self.current().span, 1)?;
            } else {
                let value = match first.take() {
                    Some(value) => value,
                    None if checked => {
                        let value = self.expression(0, true)?;
                        self.checked(value)?
                    }
                    None => self.expression(0, true)?,
                };
                if !self.eat(&TokenKind::Semicolon)
                    && !(self.newline_before_current() && !self.at(&TokenKind::RightBrace))
                {
                    break value;
                }
                depth = depth.max(value.depth);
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
            }
        };
        depth = depth.max(result.depth) + 1;
        let end = self.expect(&TokenKind::RightBrace, "'}' after the result expression")?;
        self.make(
            ExprKind::Block {
                bindings,
                result: Box::new(result),
            },
            start.through(end.span),
            depth,
        )
    }

    fn record_update(&mut self, start: Span, base: Expr) -> Result<Expr, Diagnostic> {
        let mut fields = Vec::new();
        let mut depth = base.depth;
        loop {
            let is_ident = matches!(self.current().kind, TokenKind::Ident(_));
            let name = self.field_ident()?;
            let (value, shorthand) = if is_ident
                && matches!(
                    self.current().kind,
                    TokenKind::Semicolon | TokenKind::Comma | TokenKind::RightBrace
                ) {
                let span = name.span;
                (self.make(ExprKind::Name(name.clone()), span, 1)?, true)
            } else {
                if !self.eat(&TokenKind::Equal) {
                    self.expect(&TokenKind::Colon, "'=' or ':' after the update field name")?;
                }
                (self.expression(0, true)?, false)
            };
            depth = depth.max(value.depth);
            fields.push(RecordField {
                name,
                value,
                shorthand,
            });
            if !(self.eat(&TokenKind::Semicolon) || self.eat(&TokenKind::Comma))
                || self.at(&TokenKind::RightBrace)
            {
                break;
            }
        }
        let end = self.expect(&TokenKind::RightBrace, "'}' after the record update")?;
        self.make(
            ExprKind::RecordUpdate {
                base: Box::new(base),
                fields,
            },
            start.through(end.span),
            depth + 1,
        )
    }

    /// Whether the `tzroutine` at the position starts a `tzroutine { ... }` expression: a `{` follows on
    /// the same line (TZ02). Anywhere else the word is an ordinary identifier.
    /// Whether `select` starts a select expression (TZ04): the next token is `|` and the one after it
    /// is `recv`, `send` or `default`. Two tokens, so that a variable `select` at the end of a match
    /// arm does not take the next arm.
    fn select_ahead(&self) -> bool {
        matches!(
            (
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                self.tokens.get(self.position + 2).map(|token| &token.kind),
            ),
            (Some(TokenKind::Pipe), Some(TokenKind::Ident(word)))
                if matches!(word.as_str(), "recv" | "send" | "default")
        )
    }

    fn tzroutine_ahead(&self) -> bool {
        let Some(next) = self.tokens.get(self.position + 1) else {
            return false;
        };
        next.kind == TokenKind::LeftBrace
            && !self.source[self.current().span.end..next.span.start].contains(['\n', '\r'])
    }

    /// `tzroutine { body }`: the body is an ordinary block, where `let!` and `do!` run IO at once
    /// as in a function body, not the binds of a computation expression (TZ02).
    fn tzroutine(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.take().span;
        let outer = self.in_routine;
        self.in_routine = true;
        let body = self.block()?;
        self.in_routine = outer;
        let span = start.through(body.span);
        let depth = body.depth + 1;
        self.make(ExprKind::Routine(Box::new(body)), span, depth)
    }

    /// A syntax error of `let rec` (B09) at the current token, or at `span`. The parser functions
    /// that recurse per expression return it as it is (`return self.rec_error_of(..)`), so that their
    /// frames, which every level of an expression pays for, hold no error value.
    fn rec_error_of<T>(
        &self,
        kind: DiagnosticKind,
        message: &str,
        span: Option<Span>,
    ) -> Result<T, Diagnostic> {
        Err(match span {
            Some(span) => Diagnostic::of(kind, message, span),
            None => self.error_of(kind, message),
        })
    }

    /// `checked` is whether `@checked` precedes the statement, which a `let rec` function and the
    /// members of its group refuse (B09).
    fn binding(
        &mut self,
        top_level: bool,
        using: bool,
        member: bool,
        checked: bool,
    ) -> Result<Binding, Diagnostic> {
        if member {
            return self.recursive_member(top_level, checked);
        }
        let head_span = self.tokens[self.position - 1].span;
        if self.eat(&TokenKind::Bang) {
            return Err(self.error_of(
                DiagnosticKind::UseBangOutsideComputation,
                if using {
                    "'use!' is only allowed in a computation expression or a function body that runs IO directly"
                } else {
                    "'let!' is only allowed in a computation expression or a function body that runs IO directly"
                },
            ));
        }
        let binding = if using {
            self.use_binding_value(top_level, head_span)?
        } else {
            self.binding_value(top_level, head_span, BindingHead::Let)?
        };
        if checked && binding.recursion != Recursion::None {
            return self.rec_error_of(
                DiagnosticKind::CheckedLetRec,
                CHECKED_LET_REC,
                Some(binding.name.span),
            );
        }
        self.binding_end(top_level)?;
        Ok(binding)
    }

    /// `[rec] [mut] name [: type] = value [else diverging]` after `let`.
    pub(super) fn binding_value(
        &mut self,
        stop_at_newline: bool,
        head_span: Span,
        head: BindingHead,
    ) -> Result<Binding, Diagnostic> {
        let recursion = if self.eat(&TokenKind::Rec) {
            Recursion::Rec
        } else {
            Recursion::None
        };
        self.binding_rest(stop_at_newline, recursion, head_span, head)
    }

    fn can_start_pattern(&self) -> bool {
        match &self.current().kind {
            TokenKind::Ident(_)
            | TokenKind::LeftBrace
            | TokenKind::LeftParen
            | TokenKind::LeftBracket
            | TokenKind::LeftList
            | TokenKind::Minus
            | TokenKind::True
            | TokenKind::False
            | TokenKind::Integer(_)
            | TokenKind::BigInteger(_)
            | TokenKind::Float(_)
            | TokenKind::String(_)
            | TokenKind::ByteString(_)
            | TokenKind::Char(_)
            | TokenKind::Utf8Char(_) => true,
            TokenKind::Colon => self.type_test_at(self.position),
            _ => false,
        }
    }

    /// The rest of a binding after `let [rec]` or `and`; a recursive one is a lambda (B09).
    fn binding_rest(
        &mut self,
        stop_at_newline: bool,
        recursion: Recursion,
        head_span: Span,
        head: BindingHead,
    ) -> Result<Binding, Diagnostic> {
        if recursion != Recursion::None && self.at(&TokenKind::Mut) {
            return self.rec_error_of(DiagnosticKind::MutableLetRec, REC_MUTABLE, None);
        }
        let mutable = self.eat(&TokenKind::Mut);
        let simple_ident = recursion == Recursion::None
            && !mutable
            && matches!(
                &self.current().kind,
                TokenKind::Ident(word) if !word.as_bytes()[0].is_ascii_uppercase()
            )
            && matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Colon | TokenKind::Equal)
            );
        let (mut name, mut pattern) =
            if recursion != Recursion::None || mutable || simple_ident || !self.can_start_pattern()
            {
                (self.ident()?, None)
            } else {
                let mut pat = self.pattern(1)?;
                if self.eat(&TokenKind::As) {
                    let binder = self.ident()?;
                    let span = pat.span.through(binder.span);
                    let depth = pat.depth + 1;
                    pat = self.make_pattern(PatternKind::As(Box::new(pat), binder), span, depth)?;
                }
                if let PatternKind::Binding(name) = &pat.kind
                    && !name.text.as_bytes()[0].is_ascii_uppercase()
                    && !name.text.contains(['.', ':'])
                {
                    (name.clone(), None)
                } else {
                    let placeholder = Ident {
                        text: format!("$let{}", pat.span.start),
                        span: pat.span,
                        provenance: Provenance::Generated,
                    };
                    (
                        placeholder,
                        Some(Box::new((pat, MatchOrigin::LetDestructuring))),
                    )
                }
            };
        let annotation = if self.eat(&TokenKind::Colon) {
            Some(self.type_expr()?)
        } else {
            None
        };
        let equal_span = self.expect(&TokenKind::Equal, "'=' in the binding")?.span;
        let value = self.value_after_equal(equal_span, true, stop_at_newline)?;
        let has_else = self.at(&TokenKind::Else)
            && (!stop_at_newline
                || !self.newline_before_current()
                || self.column(self.current().span) >= self.column(head_span));
        let else_branch = if has_else {
            if self.in_entry_root {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedBindingEnd,
                    "'let ... else' is only allowed inside a block, not at the top level",
                ));
            }
            if head == BindingHead::Where {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedBindingEnd,
                    "'where' bindings cannot have an 'else' branch",
                ));
            }
            if head == BindingHead::Use {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedBindingEnd,
                    "'use' bindings cannot have an 'else' branch",
                ));
            }
            if head == BindingHead::LetBang {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedBindingEnd,
                    "'let!' bindings cannot have an 'else' branch; use 'let <pattern> = ... else ...' on an unwrapped value",
                ));
            }
            if recursion != Recursion::None || head == BindingHead::And {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedBindingEnd,
                    "'let ... else' cannot be combined with 'rec' or 'and'",
                ));
            }
            if mutable {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedBindingEnd,
                    "'let ... else' bindings cannot be 'mut'; bind with 'let' and introduce a 'let mut' local afterwards",
                ));
            }
            let else_span = self.take().span;
            let body = self.let_else_body(head_span, else_span, stop_at_newline)?;
            match &mut pattern {
                Some(pair) => pair.1 = MatchOrigin::LetElse,
                None => {
                    let span = name.span;
                    let kind = if name.text == "_" || name.text == "otherwise" {
                        PatternKind::Wildcard
                    } else {
                        PatternKind::Binding(name.clone())
                    };
                    let pat = self.make_pattern(kind, span, 1)?;
                    name = Ident {
                        text: format!("$let{}", span.start),
                        span,
                        provenance: Provenance::Generated,
                    };
                    pattern = Some(Box::new((pat, MatchOrigin::LetElse)));
                }
            }
            Some(Box::new(LetElse {
                let_span: head_span,
                body,
            }))
        } else {
            None
        };
        if recursion != Recursion::None && !matches!(value.kind, ExprKind::Lambda(..)) {
            return self.rec_error_of(
                DiagnosticKind::LetRecNeedsLambda,
                REC_NEEDS_LAMBDA,
                Some(value.span),
            );
        }
        Ok(Binding {
            name,
            pattern,
            mutable,
            using: false,
            recursion,
            annotation,
            value,
            else_branch,
        })
    }

    pub(super) fn brace_is_whole_body(&self) -> bool {
        let header_indent = if self.position > 0 {
            self.line_indent(self.tokens[self.position - 1].span)
        } else {
            0
        };
        self.brace_is_whole_body_from(header_indent)
    }

    pub(super) fn brace_is_whole_body_from(&self, header_indent: usize) -> bool {
        if !self.at(&TokenKind::LeftBrace) {
            return false;
        }
        if !self.newline_before_current() {
            return true;
        }
        let brace_col = self.column(self.current().span);
        if self.position > 0 && brace_col <= header_indent {
            return true;
        }
        let mut depth = 0usize;
        let mut after = self.position;
        while after < self.tokens.len() {
            match self.tokens[after].kind {
                TokenKind::LeftBrace => depth += 1,
                TokenKind::RightBrace => {
                    depth -= 1;
                    if depth == 0 {
                        after += 1;
                        break;
                    }
                }
                TokenKind::End => return true,
                _ => {}
            }
            after += 1;
        }
        if self
            .tokens
            .get(after)
            .is_some_and(|t| t.kind == TokenKind::Semicolon)
        {
            after += 1;
        }
        let Some(next) = self.tokens.get(after) else {
            return true;
        };
        if matches!(
            next.kind,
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
                | TokenKind::And
        ) || (self.in_handler
            && matches!(&next.kind, TokenKind::Ident(name) if name == "finally"))
        {
            return true;
        }
        let prev_end = self.tokens[after - 1].span.end;
        self.source[prev_end..next.span.start].contains(['\n', '\r'])
            && self.column(next.span) < brace_col
    }

    /// GD51 (B): reads the RHS of `=` or compound assignment as an indented layout block when it
    /// starts deeper on the next line (and either newlines end statements or it begins with `let`).
    fn value_after_equal(
        &mut self,
        equal_span: Span,
        allow_record: bool,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        if (stop_at_newline || self.at(&TokenKind::Let))
            && self.newline_before_current()
            && self.column(self.current().span) > self.line_indent(equal_span)
        {
            let outer_entry = std::mem::replace(&mut self.in_entry_root, false);
            let value = self.layout_block(self.column(self.current().span));
            self.in_entry_root = outer_entry;
            let mut value = value?;
            // Keep a trailing `;` as the binding or assignment delimiter instead of a unit result.
            if self.position > 0
                && self.tokens[self.position - 1].kind == TokenKind::Semicolon
                && let ExprKind::Block {
                    ref mut bindings,
                    ref mut result,
                } = value.kind
                && matches!(result.kind, ExprKind::Unit)
                && bindings.last().is_some_and(|b| {
                    b.name.provenance == Provenance::Generated
                        && b.name.text == "_"
                        && b.annotation.is_none()
                })
            {
                let last = bindings.pop().expect("checked last");
                **result = last.value;
                self.position -= 1;
                self.previous_end = if self.position > 0 {
                    self.tokens[self.position - 1].span.end
                } else {
                    0
                };
                value.span = value.span.through(result.span);
                value.depth = bindings
                    .iter()
                    .map(Binding::depth)
                    .max()
                    .unwrap_or(0)
                    .max(result.depth)
                    + usize::from(!bindings.is_empty());
            }
            return Ok(match value.kind {
                ExprKind::Block { bindings, result } if bindings.is_empty() => *result,
                kind => Expr { kind, ..value },
            });
        }
        self.expression_inner(0, allow_record, stop_at_newline)
    }

    pub(super) fn check_ended_inline_body(&self) -> Result<(), Diagnostic> {
        if let Some((pos, header_indent)) = self.ended_inline_body
            && pos == self.position
            && self.newline_before_current()
            && self.column(self.current().span) > header_indent
        {
            return Err(self.error_of(
                DiagnosticKind::ExpectedBodyExpression,
                "this line is indented deeper than the statement above, whose body has ended; start the body on its own line, or write it in '{ ... }'",
            ));
        }
        Ok(())
    }

    fn let_else_body(
        &mut self,
        let_span: Span,
        else_span: Span,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        let inline = !self.newline_before_current();
        let header_indent = if self.position > 0 {
            self.line_indent(self.tokens[self.position - 1].span)
        } else {
            self.column(let_span)
        };
        if self.at(&TokenKind::LeftBrace) && self.brace_is_whole_body() {
            let body = self.block()?;
            if inline {
                self.ended_inline_body = Some((self.position, header_indent));
            }
            return Ok(body);
        }
        if stop_at_newline && self.newline_before_current() {
            let body_indent = self.column(self.current().span);
            if body_indent <= self.column(let_span) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ExpectedBodyExpression,
                    "expected an indented expression or '{ ... }' after 'else'",
                    else_span,
                ));
            }
            let start = self.position;
            let outer_entry = std::mem::replace(&mut self.in_entry_root, false);
            let body = self.layout_block(body_indent);
            self.in_entry_root = outer_entry;
            let body = body?;
            if self.position == start {
                return Err(self.error_of(
                    DiagnosticKind::ExpectedBodyExpression,
                    "expected a body expression after 'else'",
                ));
            }
            return Ok(body);
        }
        if stop_at_newline
            && self.implicit_computation_ahead(Some(self.column(self.current().span)))
        {
            let outer_entry = std::mem::replace(&mut self.in_entry_root, false);
            let body = self.implicit_computation(Some(self.column(self.current().span)), true);
            self.in_entry_root = outer_entry;
            let body = body?;
            if inline {
                self.ended_inline_body = Some((self.position, header_indent));
            }
            return Ok(body);
        }
        let body = self.expression_inner(0, true, stop_at_newline)?;
        if inline && stop_at_newline {
            self.ended_inline_body = Some((self.position, header_indent));
        }
        Ok(body)
    }

    pub(super) fn wrap_checked_binding(&self, binding: &mut Binding) -> Result<(), Diagnostic> {
        let value = std::mem::replace(
            &mut binding.value,
            Expr {
                kind: ExprKind::Unit,
                span: binding.name.span,
                depth: 1,
            },
        );
        binding.value = self.checked(value)?;
        if let Some(let_else) = &mut binding.else_branch {
            let body = std::mem::replace(
                &mut let_else.body,
                Expr {
                    kind: ExprKind::Unit,
                    span: let_else.let_span,
                    depth: 1,
                },
            );
            let_else.body = self.checked(body)?;
        }
        Ok(())
    }

    /// `and name = \x -> ...`, a member of the `let rec` group before it (B09).
    fn recursive_member(&mut self, top_level: bool, checked: bool) -> Result<Binding, Diagnostic> {
        if checked {
            return self.rec_error_of(DiagnosticKind::CheckedLetRec, CHECKED_LET_REC, None);
        }
        let and_span = self.expect(&TokenKind::And, "'and'")?.span;
        let binding = self.binding_rest(top_level, Recursion::And, and_span, BindingHead::And)?;
        self.binding_end(top_level)?;
        Ok(binding)
    }

    /// Whether the `and` at the position continues the `let rec` group that `last` ends.
    fn continues_group(&self, last: Option<&Binding>) -> bool {
        self.continues_group_statement()
            && last.is_some_and(|binding| binding.recursion != Recursion::None)
    }

    /// Whether the position holds `and` without `!`, which `let!` groups use.
    fn continues_group_statement(&self) -> bool {
        self.at(&TokenKind::And)
            && !matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Bang)
            )
    }

    /// A `let` binding after `use`, which cannot be mutable.
    fn use_binding_value(
        &mut self,
        stop_at_newline: bool,
        head_span: Span,
    ) -> Result<Binding, Diagnostic> {
        if self.at(&TokenKind::Mut) {
            return Err(self.error_of(
                DiagnosticKind::MutableUseBinding,
                "a use binding cannot be mutable; bind the value with 'let mut' instead",
            ));
        }
        let mut binding = self.binding_value(stop_at_newline, head_span, BindingHead::Use)?;
        binding.using = true;
        Ok(binding)
    }

    /// `use` starts a binding only before `mut`, or a name and `=`/`:`, optionally after `!`.
    pub(super) fn use_binding_ahead(&self) -> bool {
        self.use_binding_at(self.position)
    }

    fn use_binding_at(&self, index: usize) -> bool {
        let kind = |index: usize| {
            if index == self.position {
                Some(&self.current().kind)
            } else {
                self.tokens.get(index).map(|token| &token.kind)
            }
        };
        if !matches!(kind(index), Some(TokenKind::Ident(name)) if name == "use") {
            return false;
        }
        let name = index + 1 + usize::from(kind(index + 1) == Some(&TokenKind::Bang));
        match kind(name) {
            Some(TokenKind::Mut) => true,
            Some(TokenKind::Ident(_)) => {
                matches!(kind(name + 1), Some(TokenKind::Equal | TokenKind::Colon))
            }
            _ => false,
        }
    }

    fn binding_end(&mut self, newline_allowed: bool) -> Result<(), Diagnostic> {
        let newline = self.newline_before_current();
        if !self.eat(&TokenKind::Semicolon)
            && !(newline_allowed
                && (self.at(&TokenKind::End) || newline || self.at(&TokenKind::RightBrace)))
        {
            return Err(self.error_of(
                DiagnosticKind::ExpectedBindingEnd,
                if newline_allowed {
                    "expected ';' or a newline after the binding"
                } else {
                    "expected ';' after the let binding"
                },
            ));
        }
        Ok(())
    }

    fn newline_before_current(&self) -> bool {
        self.source[self.previous_end..self.current().span.start].contains(['\n', '\r'])
    }

    fn entry(&mut self) -> Result<Expr, Diagnostic> {
        let outer = std::mem::replace(&mut self.in_entry_root, true);
        let result = self.layout_block(0);
        self.in_entry_root = outer;
        let result = result?;
        self.expect(
            &TokenKind::End,
            "the end of the file; declarations must precede the entry-point code",
        )?;
        Ok(result)
    }

    fn record(&mut self, name: Ident) -> Result<Expr, Diagnostic> {
        let start = name.span;
        self.expect(&TokenKind::LeftBrace, "'{' after the record name")?;
        let outer = self.enter_delimited();
        let fields_res = (|| -> Result<(Vec<RecordField>, Token), Diagnostic> {
            let mut fields = Vec::new();
            if !self.at(&TokenKind::RightBrace) {
                loop {
                    let is_ident = matches!(self.current().kind, TokenKind::Ident(_));
                    let field = self.field_ident()?;
                    let (value, shorthand) = if is_ident
                        && matches!(
                            self.current().kind,
                            TokenKind::Comma | TokenKind::RightBrace
                        ) {
                        let span = field.span;
                        (self.make(ExprKind::Name(field.clone()), span, 1)?, true)
                    } else {
                        self.expect(&TokenKind::Colon, "':' before a field value")?;
                        (self.expression(0, true)?, false)
                    };
                    fields.push(RecordField {
                        name: field,
                        value,
                        shorthand,
                    });
                    if !self.eat(&TokenKind::Comma) || self.at(&TokenKind::RightBrace) {
                        break;
                    }
                }
            }
            let end = self.expect(&TokenKind::RightBrace, "'}'")?;
            Ok((fields, end))
        })();
        self.leave_delimited(outer);
        let (fields, end) = fields_res?;
        let depth = fields
            .iter()
            .map(|field| field.value.depth)
            .max()
            .unwrap_or(0)
            + 1;
        self.make(
            ExprKind::Record {
                name: Box::new(name),
                fields,
            },
            start.through(end.span),
            depth,
        )
    }

    fn computation(&mut self, builder: Ident) -> Result<Expr, Diagnostic> {
        let outer = self.in_routine;
        self.in_routine = false;
        let body = self.computation_block()?;
        self.in_routine = outer;
        let span = builder.span.through(body.span);
        let depth = body.depth + 1;
        self.make(ExprKind::Computation(builder, Box::new(body)), span, depth)
    }

    /// Whether the token after the keyword at `index` is the `!` of `return!`, `yield!`, `do!` or
    /// `match!`, and not a prefix `!` of the operand (GD94).
    fn keyword_bang(&self, index: usize) -> bool {
        let (Some(keyword), Some(bang)) = (self.tokens.get(index), self.tokens.get(index + 1))
        else {
            return false;
        };
        bang.kind == TokenKind::Bang
            && (bang.span.start == keyword.span.end
                // `tsuzuri fmt` wrote `match! e` as `match ! e` before GD94.
                || (keyword.kind == TokenKind::Match
                    && self
                        .tokens
                        .get(index + 2)
                        .is_some_and(|next| next.span.start > bang.span.end)))
    }

    fn implicit_computation_ahead(&self, indent: Option<usize>) -> bool {
        let mut depth = 0usize;
        let mut statement = true;
        let mut statements_seen = 0usize;
        let mut trailing_return = false;
        let mut previous_end = self.previous_end;
        for (offset, token) in self.remaining_tokens().enumerate() {
            let newline = self.source[previous_end..token.span.start].contains(['\n', '\r']);
            if depth == 0 {
                statement |=
                    newline && indent.is_none_or(|indent| self.column(token.span) == indent);
                if matches!(
                    token.kind,
                    TokenKind::End
                        | TokenKind::RightBrace
                        | TokenKind::RightParen
                        | TokenKind::RightBracket
                        | TokenKind::RightList
                ) || (statement
                    && matches!(
                        token.kind,
                        TokenKind::Def
                            | TokenKind::Fn
                            | TokenKind::Export
                            | TokenKind::Private
                            | TokenKind::Const
                            | TokenKind::Test
                            | TokenKind::Bench
                    ))
                    || indent.is_some_and(|indent| newline && self.column(token.span) < indent)
                {
                    break;
                }
                if statement {
                    if matches!(token.kind, TokenKind::Do | TokenKind::Yield)
                        || (matches!(token.kind, TokenKind::Return | TokenKind::Match)
                            && self.keyword_bang(self.position + offset))
                        || ((token.kind == TokenKind::Let
                            || self.use_binding_at(self.position + offset))
                            && self
                                .tokens
                                .get(self.position + offset + 1)
                                .is_some_and(|next| next.kind == TokenKind::Bang))
                    {
                        return true;
                    }
                    if token.kind == TokenKind::Return {
                        trailing_return = statements_seen > 0;
                    } else if token.kind != TokenKind::Semicolon {
                        trailing_return = false;
                    }
                    if token.kind != TokenKind::Semicolon {
                        statements_seen += 1;
                    }
                }
                statement = token.kind == TokenKind::Semicolon;
            }
            match token.kind {
                TokenKind::LeftBrace
                | TokenKind::LeftParen
                | TokenKind::LeftBracket
                | TokenKind::LeftList => depth += 1,
                TokenKind::RightBrace
                | TokenKind::RightParen
                | TokenKind::RightBracket
                | TokenKind::RightList => depth -= 1,
                _ => {}
            }
            previous_end = token.span.end;
        }
        trailing_return
    }

    fn implicit_computation(
        &mut self,
        indent: Option<usize>,
        single: bool,
    ) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let body = self.computation_sequence(indent, single)?;
        self.nesting -= 1;
        let span = body.span;
        let depth = body.depth + 1;
        self.make(
            ExprKind::Computation(
                Ident {
                    text: "$implicit".into(),
                    span,
                    provenance: Provenance::Generated,
                },
                Box::new(body),
            ),
            span,
            depth,
        )
    }

    fn computation_block(&mut self) -> Result<ComputationBlock, Diagnostic> {
        self.enter()?;
        let start = self.expect(&TokenKind::LeftBrace, "'{'")?.span;
        let outer = self.enter_delimited();
        let outer_entry = std::mem::replace(&mut self.in_entry_root, false);
        let res = (|| -> Result<ComputationBlock, Diagnostic> {
            let mut body = self.computation_sequence(None, false)?;
            let end = self.expect(&TokenKind::RightBrace, "'}' after the computation")?;
            body.span = start.through(end.span);
            Ok(body)
        })();
        self.in_entry_root = outer_entry;
        self.leave_delimited(outer);
        self.nesting -= 1;
        res
    }

    fn computation_body(&mut self) -> Result<ComputationBlock, Diagnostic> {
        let single = !self.newline_before_current();
        let header_indent = if self.position > 0 {
            self.line_indent(self.tokens[self.position - 1].span)
        } else {
            0
        };
        if self.at(&TokenKind::LeftBrace) && self.brace_is_whole_body() {
            let body = self.computation_block()?;
            if single {
                self.ended_inline_body = Some((self.position, header_indent));
            }
            return Ok(body);
        }
        self.enter()?;
        let outer_entry = std::mem::replace(&mut self.in_entry_root, false);
        let body = self.computation_sequence(Some(self.column(self.current().span)), single);
        self.in_entry_root = outer_entry;
        let body = body?;
        self.nesting -= 1;
        if body.statements.is_empty() {
            return Err(self.error_of(
                DiagnosticKind::ExpectedComputationBody,
                "expected a computation body",
            ));
        }
        if single {
            self.ended_inline_body = Some((self.position, header_indent));
        }
        Ok(body)
    }

    fn computation_end(&self, indent: Option<usize>) -> bool {
        self.at(&TokenKind::RightBrace)
            || self.at(&TokenKind::End)
            || self.at(&TokenKind::With)
            || (self.in_handler
                && matches!(&self.current().kind, TokenKind::Ident(name) if name == "finally"))
            || indent.is_some_and(|indent| {
                self.column(self.current().span) < indent
                    || matches!(
                        self.current().kind,
                        TokenKind::Else
                            | TokenKind::Elif
                            | TokenKind::Pipe
                            | TokenKind::Def
                            | TokenKind::Fn
                            | TokenKind::Export
                            | TokenKind::Private
                            | TokenKind::Const
                            | TokenKind::Test
                            | TokenKind::Bench
                            | TokenKind::RightParen
                            | TokenKind::RightBracket
                            | TokenKind::RightList
                    )
            })
    }

    fn computation_sequence(
        &mut self,
        indent: Option<usize>,
        single: bool,
    ) -> Result<ComputationBlock, Diagnostic> {
        let start = self.current().span;
        let mut statements = Vec::new();
        let mut depth = 0;
        let mut first_statement: Option<Span> = None;
        while !self.computation_end(indent) {
            if indent.is_some() && !self.at(&TokenKind::And) {
                self.check_ended_inline_body()?;
            }
            let stmt_start = self.current().span;
            if let Some(first_span) = first_statement {
                self.record_aligned_statement(first_span, stmt_start);
            } else {
                first_statement = Some(stmt_start);
            }
            let statement = self.computation_statement(ends_recursive_group(&statements))?;
            let pending = self.pending_statement.take();
            if !single && !self.computation_end(indent) {
                self.binding_end(true)?;
            }
            if matches!(
                statement.kind,
                ComputationStatementKind::Operation("Return" | "ReturnFrom", _)
            ) && !single
                && !self.computation_end(indent)
            {
                return Err(self.error_of(
                    DiagnosticKind::ReturnNotLastInComputation,
                    "'return' and 'return!' must end a computation block",
                ));
            }
            depth = depth.max(statement.depth());
            statements.push(statement);
            if let Some(pending) = pending {
                depth = depth.max(pending.depth());
                statements.push(pending);
            }
            if single {
                break;
            }
        }
        let depth = depth + 1;
        let span = start.through(statements.last().map_or(start, |statement| statement.span));
        self.make(ExprKind::Unit, span, depth)?;
        Ok(ComputationBlock {
            statements,
            span,
            depth,
        })
    }

    /// `@checked` before a statement checks the arithmetic it evaluates; kept out of
    /// the recursive `computation_statement` frame.
    #[inline(never)]
    fn checked_computation_statement(
        &mut self,
        after_rec: bool,
    ) -> Result<ComputationStatement, Diagnostic> {
        let mut statement = self.computation_statement(after_rec)?;
        self.checked_statement(&mut statement)?;
        if let Some(mut pending) = self.pending_statement.take() {
            self.checked_statement(&mut pending)?;
            self.pending_statement = Some(pending);
        }
        Ok(statement)
    }

    /// Consumes the `@checked` attribute before a statement or expression.
    fn checked_attribute(&mut self) -> bool {
        let checked = self.at(&TokenKind::At)
            && matches!(
                self.tokens.get(self.position + 1).map(|token| &token.kind),
                Some(TokenKind::Ident(name)) if name == "checked"
            );
        if checked {
            self.take();
            self.take();
        }
        checked
    }

    fn checked(&self, value: Expr) -> Result<Expr, Diagnostic> {
        let span = value.span;
        let depth = value.depth + 1;
        self.make(ExprKind::Checked(Box::new(value)), span, depth)
    }

    /// Applies `@checked` to the expressions that a computation statement evaluates.
    #[inline(never)]
    fn checked_statement(&self, statement: &mut ComputationStatement) -> Result<(), Diagnostic> {
        if matches!(&statement.kind, ComputationStatementKind::Let(binding, _) if binding.recursion != Recursion::None)
        {
            return self.rec_error_of(
                DiagnosticKind::CheckedLetRec,
                CHECKED_LET_REC,
                Some(statement.span),
            );
        }
        let mut values: Vec<&mut Expr> = match &mut statement.kind {
            ComputationStatementKind::Let(binding, _) => {
                let mut exprs = vec![&mut binding.value];
                if let Some(let_else) = &mut binding.else_branch {
                    exprs.push(&mut let_else.body);
                }
                exprs
            }
            ComputationStatementKind::LetAnd(bindings) => bindings
                .iter_mut()
                .flat_map(|binding| {
                    let value = std::iter::once(&mut binding.value);
                    let else_body = binding
                        .else_branch
                        .as_deref_mut()
                        .map(|let_else| &mut let_else.body);
                    value.chain(else_body)
                })
                .collect(),
            ComputationStatementKind::Do(value)
            | ComputationStatementKind::Operation(_, value)
            | ComputationStatementKind::Expression(value) => vec![value],
            _ => {
                return Err(Diagnostic::of(
                    DiagnosticKind::MisplacedCheckedAttribute,
                    "@checked applies to a let, let!, do!, return, or expression statement; put it on the statements inside the block",
                    statement.span,
                ));
            }
        };
        for value in &mut values {
            let inner = std::mem::replace(
                &mut **value,
                Expr {
                    kind: ExprKind::Unit,
                    span: statement.span,
                    depth: 1,
                },
            );
            **value = self.checked(inner)?;
        }
        Ok(())
    }

    /// `do! source`, or `do! source |> f |> ...`, which binds the result of
    /// `source` and pipes it: `let! $do = source` followed by `$do |> f |> ...`.
    #[inline(never)]
    fn do_statement(&mut self) -> Result<ComputationStatementKind, Diagnostic> {
        let value = self.expression_inner(2, true, true)?;
        if !matches!(
            self.current().kind,
            TokenKind::PipeForward | TokenKind::PipeQuestion
        ) {
            return Ok(ComputationStatementKind::Do(value));
        }
        let name = Ident {
            text: "$do.result".into(),
            span: value.span,
            provenance: Provenance::Generated,
        };
        let mut piped = self.make(ExprKind::Name(name.clone()), value.span, 1)?;
        while matches!(
            self.current().kind,
            TokenKind::PipeForward | TokenKind::PipeQuestion
        ) {
            let optional = self.take().kind == TokenKind::PipeQuestion;
            self.pipe_topics.push(0);
            let right = self.expression_inner(2, true, true);
            let topics = self.pipe_topics.pop().unwrap_or(0);
            piped = self.pipe_stage(piped, right?, optional, topics)?;
        }
        self.pending_statement = Some(ComputationStatement {
            span: piped.span,
            kind: ComputationStatementKind::Expression(piped),
            do_keyword: false,
        });
        Ok(ComputationStatementKind::Let(
            Binding {
                name,
                pattern: None,
                mutable: false,
                using: false,
                recursion: Recursion::None,
                annotation: None,
                value,
                else_branch: None,
            },
            true,
        ))
    }

    /// `and name = \x -> ...` in a computation block: a member of the `let rec` group before it
    /// (`after_rec`). It is a function of its own so that `computation_statement`, which
    /// recurses, stays small.
    fn recursive_statement(
        &mut self,
        start: Span,
        after_rec: bool,
    ) -> Result<ComputationStatement, Diagnostic> {
        if !after_rec {
            return self.rec_error_of(DiagnosticKind::StrayAndMember, STRAY_MEMBER, None);
        }
        let and_span = self.take().span;
        let binding = self.binding_rest(true, Recursion::And, and_span, BindingHead::And)?;
        Ok(ComputationStatement {
            kind: ComputationStatementKind::Let(binding, false),
            span: start.through(self.tokens[self.position - 1].span),
            do_keyword: false,
        })
    }

    /// `after_rec` is whether the statement before this one is a `let rec` binding or a member of
    /// its group, which an `and` continues.
    fn computation_statement(
        &mut self,
        after_rec: bool,
    ) -> Result<ComputationStatement, Diagnostic> {
        if self.checked_attribute() {
            return self.checked_computation_statement(after_rec);
        }
        let start = self.current().span;
        if self.use_binding_ahead() {
            let use_span = self.take().span;
            let bind = self.eat(&TokenKind::Bang);
            let binding = self.use_binding_value(true, use_span)?;
            if bind && self.at(&TokenKind::And) {
                return Err(self.error_of(DiagnosticKind::UseBangInAndGroup,
                    "'use!' cannot start an and! group; bind the sources with let! and use them afterwards",
                ));
            }
            return Ok(ComputationStatement {
                kind: ComputationStatementKind::Let(binding, bind),
                span: start.through(self.tokens[self.position - 1].span),
                do_keyword: false,
            });
        }
        if self.at(&TokenKind::If) {
            return self.computation_if();
        }
        if self.continues_group_statement() {
            return self.recursive_statement(start, after_rec);
        }
        if self.at(&TokenKind::Match) && self.keyword_bang(self.position) {
            return self.computation_match();
        }
        let mut do_keyword = false;
        let kind = if self.eat(&TokenKind::Let) {
            self.computation_binding(start)?
        } else if self.at(&TokenKind::Do) {
            let bang = self.keyword_bang(self.position);
            self.take();
            if bang {
                self.take();
                self.do_statement()?
            } else {
                do_keyword = true;
                ComputationStatementKind::Expression(self.expression_inner(0, true, true)?)
            }
        } else if self.at(&TokenKind::Return) || self.at(&TokenKind::Yield) {
            let from = self.keyword_bang(self.position);
            let returns = self.take().kind == TokenKind::Return;
            if from {
                self.take();
            }
            let operation = match (returns, from) {
                (true, false) => "Return",
                (true, true) => "ReturnFrom",
                (false, false) => "Yield",
                (false, true) => "YieldFrom",
            };
            let value = if returns && !from && self.return_without_operand(Some(start)) {
                self.make(ExprKind::Unit, start, 1)?
            } else {
                self.expression_inner(0, true, true)?
            };
            ComputationStatementKind::Operation(operation, value)
        } else if self.eat(&TokenKind::For) {
            let pattern = Box::new(self.pattern(0)?);
            let source = self.for_source(&pattern)?;
            let body = if self.eat(&TokenKind::Do) {
                self.computation_body()?
            } else {
                self.computation_block()?
            };
            ComputationStatementKind::For(pattern, source, body)
        } else if self.eat(&TokenKind::While) {
            if self.eat(&TokenKind::Let) {
                self.computation_while_let()?
            } else {
                let condition = self.expression(0, false)?;
                let body = if self.eat(&TokenKind::Do) {
                    self.computation_body()?
                } else {
                    self.computation_block()?
                };
                ComputationStatementKind::While(condition, body)
            }
        } else {
            ComputationStatementKind::Expression(self.expression_inner(0, true, true)?)
        };
        Ok(ComputationStatement {
            kind,
            span: start.through(self.tokens[self.position - 1].span),
            do_keyword,
        })
    }

    fn computation_binding(
        &mut self,
        let_span: Span,
    ) -> Result<ComputationStatementKind, Diagnostic> {
        let bind = self.eat(&TokenKind::Bang);
        if bind && self.at(&TokenKind::Rec) {
            return self.rec_error_of(DiagnosticKind::RecursiveLetBang, LET_BANG_REC, None);
        }
        let head = if bind {
            BindingHead::LetBang
        } else {
            BindingHead::Let
        };
        let mut binding = self.binding_value(true, let_span, head)?;
        if bind && let Some(pair) = &mut binding.pattern {
            pair.1 = MatchOrigin::ComputationDestructuring;
        }
        if !bind || !self.at(&TokenKind::And) {
            return Ok(ComputationStatementKind::Let(binding, bind));
        }
        let mut bindings = vec![binding];
        while self.eat(&TokenKind::And) {
            let and_span = self.tokens[self.position - 1].span;
            self.expect(&TokenKind::Bang, "'!' after and in a binding group")?;
            if self.at(&TokenKind::Rec) {
                return self.rec_error_of(DiagnosticKind::RecursiveLetBang, LET_BANG_REC, None);
            }
            let mut binding = self.binding_value(true, and_span, BindingHead::LetBang)?;
            if let Some(pair) = &mut binding.pattern {
                pair.1 = MatchOrigin::ComputationDestructuring;
            }
            if bindings.len() >= MAX_NESTING {
                return Err(Diagnostic::of(
                    DiagnosticKind::AndGroupTooLarge,
                    "and! group exceeds the compiler binding limit",
                    binding.name.span,
                ));
            }
            bindings.push(binding);
        }
        Ok(ComputationStatementKind::LetAnd(bindings))
    }

    /// Whether the `try` at the position starts a `try ... with` expression: a
    /// `with` (or `finally`) follows at the same bracket depth that no `match`
    /// or nested `try` claims, and the token after `try` can start a body.
    fn try_clause_ahead(&self) -> bool {
        let Some(next) = self.tokens.get(self.position + 1) else {
            return false;
        };
        let newline = self.source[self.current().span.end..next.span.start].contains(['\n', '\r']);
        if !newline
            && (binary(&next.kind).is_some()
                || matches!(
                    next.kind,
                    TokenKind::Equal
                        | TokenKind::Dot
                        | TokenKind::Comma
                        | TokenKind::RightParen
                        | TokenKind::Semicolon
                        | TokenKind::With
                        | TokenKind::End
                ))
        {
            return false;
        }
        let mut depth = 0usize;
        let mut claimed = 0usize;
        for token in &self.tokens[self.position + 1..] {
            match &token.kind {
                TokenKind::LeftParen
                | TokenKind::LeftBracket
                | TokenKind::LeftList
                | TokenKind::LeftBrace => depth += 1,
                TokenKind::RightParen
                | TokenKind::RightBracket
                | TokenKind::RightList
                | TokenKind::RightBrace => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                TokenKind::Semicolon | TokenKind::End if depth == 0 => break,
                TokenKind::Match if depth == 0 => claimed += 1,
                TokenKind::Ident(name) if depth == 0 && name == "try" => claimed += 1,
                TokenKind::With if depth == 0 => {
                    if claimed == 0 {
                        return true;
                    }
                    claimed -= 1;
                }
                TokenKind::Ident(name) if depth == 0 && claimed == 0 && name == "finally" => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    fn computation_match(&mut self) -> Result<ComputationStatement, Diagnostic> {
        self.enter()?;
        let start = self.take().span;
        self.expect(&TokenKind::Bang, "'!' after match")?;
        let value = self.expression(0, false)?;
        self.expect(&TokenKind::With, "'with' after the match! computation")?;
        let outer_arm = self.stop_at_arm;
        let outer_arrow = self.stop_at_arrow;
        let column = self.column(self.current().span);
        let mut arms = Vec::new();
        while self.at(&TokenKind::Pipe)
            && (!self.newline_before_current() || self.column(self.current().span) == column)
        {
            let arm_start = self.take().span;
            self.stop_at_arm = true;
            self.stop_at_arrow = true;
            let pattern = self.pattern(0)?;
            let guard = if self.eat(&TokenKind::When) {
                Some(self.expression_inner(0, true, true)?)
            } else {
                None
            };
            self.expect(&TokenKind::Arrow, "'->' after the match! pattern")?;
            self.stop_at_arrow = false;
            let body = self.computation_body()?;
            let span = arm_start.through(body.span);
            arms.push(ComputationMatchArm {
                pattern,
                guard,
                body,
                span,
            });
        }
        self.stop_at_arm = outer_arm;
        self.stop_at_arrow = outer_arrow;
        self.nesting -= 1;
        if arms.is_empty() {
            return Err(self.error_of(
                DiagnosticKind::ComputationMatchWithoutArms,
                "match! requires at least one '| pattern -> computation' arm",
            ));
        }
        let span = start.through(arms.last().unwrap().span);
        Ok(ComputationStatement {
            kind: ComputationStatementKind::Match(Box::new(value), arms),
            span,
            do_keyword: false,
        })
    }

    fn computation_if(&mut self) -> Result<ComputationStatement, Diagnostic> {
        self.enter()?;
        let start = self.take().span;
        if self.eat(&TokenKind::Let) {
            return self.computation_if_let(start);
        }
        let condition = self.expression(0, false)?;
        let keyword = self.eat(&TokenKind::Then);
        let yes = if keyword {
            self.computation_body()?
        } else {
            self.computation_block()?
        };
        let no = self.computation_else(keyword, start)?;
        self.nesting -= 1;
        Ok(ComputationStatement {
            span: start.through(self.tokens[self.position - 1].span),
            kind: ComputationStatementKind::If(condition, yes, no),
            do_keyword: false,
        })
    }

    fn computation_if_let(&mut self, start: Span) -> Result<ComputationStatement, Diagnostic> {
        let pattern = Box::new(self.pattern(0)?);
        self.expect(&TokenKind::Equal, "'=' after the 'if let' pattern")?;
        let value = self.expression(0, false)?;
        let guard = if self.eat(&TokenKind::When) {
            Some(self.expression(0, false)?)
        } else {
            None
        };
        let keyword = self.eat(&TokenKind::Then);
        let then_branch = if keyword {
            self.computation_body()?
        } else {
            self.computation_block()?
        };
        let else_branch = self.computation_else(keyword, start)?;
        self.nesting -= 1;
        Ok(ComputationStatement {
            span: start.through(self.tokens[self.position - 1].span),
            kind: ComputationStatementKind::IfLet(Box::new(ComputationIfLet {
                pattern,
                value,
                guard,
                then_branch,
                else_branch,
            })),
            do_keyword: false,
        })
    }

    fn computation_while_let(&mut self) -> Result<ComputationStatementKind, Diagnostic> {
        let pattern = Box::new(self.pattern(0)?);
        self.expect(&TokenKind::Equal, "'=' after the 'while let' pattern")?;
        let value = self.expression(0, false)?;
        let guard = if self.eat(&TokenKind::When) {
            Some(self.expression(0, false)?)
        } else {
            None
        };
        let body = if self.eat(&TokenKind::Do) {
            self.computation_body()?
        } else {
            self.computation_block()?
        };
        Ok(ComputationStatementKind::WhileLet(Box::new(
            ComputationWhileLet {
                pattern,
                value,
                guard,
                body,
            },
        )))
    }

    fn computation_else(
        &mut self,
        keyword: bool,
        start: Span,
    ) -> Result<Option<ComputationBlock>, Diagnostic> {
        let has_else = (self.at(&TokenKind::Else) || self.at(&TokenKind::Elif))
            && (!keyword
                || !self.newline_before_current()
                || self.column(self.current().span) >= self.column(start));
        if !has_else {
            return Ok(None);
        }
        self.eat(&TokenKind::Else);
        Ok(Some(
            if self.at(&TokenKind::Elif)
                || (self.at(&TokenKind::If) && !self.newline_before_current())
            {
                let statement = self.computation_if()?;
                ComputationBlock {
                    span: statement.span,
                    depth: statement.depth() + 1,
                    statements: vec![statement],
                }
            } else if keyword {
                self.computation_body()?
            } else {
                self.computation_block()?
            },
        ))
    }

    fn expression(&mut self, minimum: u8, allow_record: bool) -> Result<Expr, Diagnostic> {
        self.expression_inner(minimum, allow_record, false)
    }

    fn expression_inner(
        &mut self,
        minimum: u8,
        allow_record: bool,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        let outer_pending = if minimum == 0 {
            Some(std::mem::take(&mut self.pending_window_borrows))
        } else {
            None
        };
        let result = self.expression_inner_body(minimum, allow_record, stop_at_newline);
        if let Some(outer) = outer_pending {
            let inner = std::mem::replace(&mut self.pending_window_borrows, outer);
            let left = result?;
            if let Some((bad_span, multi_axis)) = inner.first().copied() {
                Self::require_window_borrow(None, multi_axis, bad_span)?;
            }
            Ok(left)
        } else {
            result
        }
    }

    fn expression_inner_body(
        &mut self,
        minimum: u8,
        allow_record: bool,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let mut left = self.primary(allow_record, stop_at_newline)?;
        loop {
            if stop_at_newline && self.newline_before_current() && !self.leading_operator() {
                break;
            }
            if self.stop_at_arm && self.at(&TokenKind::Pipe) {
                break;
            }
            if minimum == 0 && !self.stop_at_slice_dotdot && self.range_operator_ahead() {
                let op = self.take();
                left = self.range_expression(left, op, allow_record, stop_at_newline)?;
                continue;
            }
            if minimum <= APPLICATION && self.space_argument(stop_at_newline) {
                left = self.application(left, allow_record, stop_at_newline)?;
                continue;
            }
            if self.at(&TokenKind::Dot)
                || self.turbofish_ahead()
                || self.optional_chain_ahead(left.span.end)
                || self.postfix_at_ahead(left.span.end)
                || (matches!(
                    self.current().kind,
                    TokenKind::LeftParen | TokenKind::LeftBracket
                ) && self.previous_end == self.current().span.start)
            {
                left = self.postfix(left)?;
                continue;
            }
            if minimum <= CAST && self.eat(&TokenKind::As) {
                let ty = self.type_primary()?;
                let span = left.span.through(ty.span);
                let depth = left.depth + 1;
                left = self.make(ExprKind::Cast(Box::new(left), ty), span, depth)?;
                continue;
            }
            if minimum == 0 && self.at(&TokenKind::Equal) {
                let equal_span = self.take().span;
                let right = self.value_after_equal(equal_span, allow_record, stop_at_newline)?;
                let span = left.span.through(right.span);
                let depth = left.depth.max(right.depth) + 1;
                left = self.make(
                    ExprKind::Assign(Box::new(left), Box::new(right)),
                    span,
                    depth,
                )?;
                continue;
            }
            if minimum == 0
                && let Some(op) = match self.current().kind {
                    TokenKind::PlusEqual => Some(BinaryOp::Add),
                    TokenKind::MinusEqual => Some(BinaryOp::Subtract),
                    TokenKind::StarEqual => Some(BinaryOp::Multiply),
                    TokenKind::SlashEqual => Some(BinaryOp::Divide),
                    TokenKind::PercentEqual => Some(BinaryOp::Remainder),
                    TokenKind::AmpersandEqual | TokenKind::TripleAmpersandEqual => {
                        Some(BinaryOp::BitAnd)
                    }
                    TokenKind::PipeEqual | TokenKind::TriplePipeEqual => Some(BinaryOp::BitOr),
                    TokenKind::CaretEqual | TokenKind::TripleCaretEqual => Some(BinaryOp::BitXor),
                    TokenKind::TripleLessEqual => Some(BinaryOp::ShiftLeft),
                    TokenKind::TripleGreaterEqual => Some(BinaryOp::ShiftRight),
                    _ => None,
                }
            {
                if matches!(
                    left.kind,
                    ExprKind::Slice { mutable: None, .. }
                        | ExprKind::MultiIndex { borrow: None, .. }
                ) {
                    self.pending_window_borrows
                        .retain(|(pending_span, _)| *pending_span != left.span);
                }
                if let Some((bad_span, multi_axis)) = self.pending_window_borrows.first().copied() {
                    self.pending_window_borrows.clear();
                    self.nesting -= 1;
                    Self::require_window_borrow(None, multi_axis, bad_span)?;
                }
                let op_span = self.take().span;
                let right = self.value_after_equal(op_span, allow_record, stop_at_newline)?;
                let span = left.span.through(right.span);
                let depth = left.depth.max(right.depth) + 1;
                left = self.make(
                    ExprKind::CompoundAssign {
                        op,
                        op_span,
                        target: Box::new(left),
                        value: Box::new(right),
                    },
                    span,
                    depth,
                )?;
                continue;
            }
            let Some((operator, precedence)) = binary(&self.current().kind) else {
                break;
            };
            if precedence < minimum {
                break;
            }
            self.take();
            // `**` is right-associative: `a ** b ** c` is `a ** (b ** c)`.
            let right_minimum = if operator == Operator::Binary(BinaryOp::Power) {
                precedence
            } else {
                precedence + 1
            };
            let pipe = matches!(
                operator,
                Operator::Binary(BinaryOp::Pipe) | Operator::OptionalPipe
            );
            if pipe {
                self.pipe_topics.push(0);
            }
            let right = self.expression_inner(right_minimum, allow_record, stop_at_newline);
            let topics = if pipe {
                self.pipe_topics.pop().unwrap_or(0)
            } else {
                0
            };
            left = self.combine(operator, left, right?, topics)?;
        }
        self.nesting -= 1;
        Ok(left)
    }

    /// Joins the operands of a binary operator; kept out of `expression_inner`'s frame.
    #[inline(never)]
    fn combine(
        &mut self,
        operator: Operator,
        left: Expr,
        right: Expr,
        topics: usize,
    ) -> Result<Expr, Diagnostic> {
        match operator {
            Operator::Binary(BinaryOp::Pipe) if topics != 0 => {
                self.pipe_stage(left, right, false, topics)
            }
            Operator::OptionalPipe => self.pipe_stage(left, right, true, topics),
            Operator::Binary(operator) => {
                let span = left.span.through(right.span);
                let depth = left.depth.max(right.depth) + 1;
                self.make(
                    ExprKind::Binary(operator, Box::new(left), Box::new(right)),
                    span,
                    depth,
                )
            }
            Operator::Compose(forward) => self.composition(left, right, forward),
        }
    }

    /// One stage of a pipeline, `left |> right` or `left |?> right` (A57). `topics` counts the
    /// `$` of `right` that this stage binds.
    ///
    /// - `left |> right` without `$` stays the pipe it was.
    /// - `left |> right` with `$` is `{ let $ = left; right }`: the value is evaluated once, and
    ///   `$` is an immutable local of the block, so a nested stage shadows it by its own.
    /// - `left |?> right` is `OptionalPipe(left, body)`, where the checker binds `$` to the payload
    ///   of `left`; the body is `right` when it mentions `$`, and `$ |> right` otherwise.
    #[inline(never)]
    fn pipe_stage(
        &mut self,
        left: Expr,
        right: Expr,
        optional: bool,
        topics: usize,
    ) -> Result<Expr, Diagnostic> {
        let left_span = left.span;
        let span = left_span.through(right.span);
        let depth = left.depth.max(right.depth) + 1;
        if !optional && topics == 0 {
            return self.make(
                ExprKind::Binary(BinaryOp::Pipe, Box::new(left), Box::new(right)),
                span,
                depth,
            );
        }
        let topic = Ident {
            text: PIPE_TOPIC.into(),
            span: left_span,
            provenance: Provenance::Generated,
        };
        if !optional {
            return self.make(
                ExprKind::Block {
                    bindings: vec![Binding {
                        name: topic,
                        pattern: None,
                        mutable: false,
                        using: false,
                        recursion: Recursion::None,
                        annotation: None,
                        value: left,
                        else_branch: None,
                    }],
                    result: Box::new(right),
                },
                span,
                depth + 1,
            );
        }
        let body = if topics != 0 {
            right
        } else {
            let right_depth = right.depth;
            let payload = self.make(ExprKind::Name(topic), left_span, 1)?;
            self.make(
                ExprKind::Binary(BinaryOp::Pipe, Box::new(payload), Box::new(right)),
                span,
                right_depth + 1,
            )?
        };
        self.make(
            ExprKind::OptionalPipe(Box::new(left), Box::new(body)),
            span,
            depth + 1,
        )
    }

    /// `$` (A57): the value of the innermost enclosing pipeline stage, as the generated name
    /// that the stage binds. Outside a stage the name is unbound, which the checker reports.
    fn pipe_topic(&mut self) -> Result<Expr, Diagnostic> {
        let dollar = self.take().span;
        if let TokenKind::Integer(_) = self.current().kind
            && self.current().span.start == dollar.end
        {
            let number = self.current().span;
            let text = &self.source[dollar.start..number.end];
            return Err(Diagnostic::of(
                DiagnosticKind::ExpectedExpression,
                format!(
                    "'{text}' is not a numbered placeholder; write '$' for the current pipeline value"
                ),
                dollar.through(number),
            ));
        }
        if let Some(count) = self.pipe_topics.last_mut() {
            *count += 1;
        }
        self.make(
            ExprKind::Name(Ident {
                text: PIPE_TOPIC.into(),
                span: dollar,
                provenance: Provenance::Generated,
            }),
            dollar,
            1,
        )
    }

    /// Whether the token that starts a new line continues the expression before it:
    /// `|>`, `|?>`, `>>`, `<<`, `||`, `&&`, `|||`, `&&&`, `^^^`, `<<<`, and `>>>` cannot start a
    /// statement (G69). Single `|` is intentionally excluded so `match`/`union` arms stay unambiguous.
    fn leading_operator(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::PipeForward
                | TokenKind::PipeQuestion
                | TokenKind::DoubleGreater
                | TokenKind::DoubleLess
                | TokenKind::OrOr
                | TokenKind::AndAnd
                | TokenKind::TriplePipe
                | TokenKind::TripleAmpersand
                | TokenKind::TripleCaret
                | TokenKind::TripleLess
                | TokenKind::TripleGreater
        )
    }

    /// `f >> g` is `{ let first = f; let second = g; \value -> second (first value) }`
    /// and `f << g` applies `g` first. Both operands are evaluated once, left to right.
    #[inline(never)]
    fn composition(&mut self, left: Expr, right: Expr, forward: bool) -> Result<Expr, Diagnostic> {
        let span = left.span.through(right.span);
        let generated = |text: &str| Ident {
            text: text.into(),
            span,
            provenance: Provenance::Generated,
        };
        let (left_name, right_name, value) = (
            generated("$compose.left"),
            generated("$compose.right"),
            generated("$compose.value"),
        );
        let depth = left.depth.max(right.depth) + 4;
        let name = |ident: &Ident| Expr {
            kind: ExprKind::Name(ident.clone()),
            span,
            depth: 1,
        };
        let (first, second) = if forward {
            (&left_name, &right_name)
        } else {
            (&right_name, &left_name)
        };
        let inner = Expr {
            kind: ExprKind::Call(Box::new(name(first)), vec![name(&value)]),
            span,
            depth: 2,
        };
        let outer = Expr {
            kind: ExprKind::Call(Box::new(name(second)), vec![inner]),
            span,
            depth: 3,
        };
        let lambda = Expr {
            kind: ExprKind::Lambda(vec![(value, false)], Box::new(outer)),
            span,
            depth: 4,
        };
        let binding = |name: Ident, value: Expr| Binding {
            name,
            pattern: None,
            mutable: false,
            using: false,
            recursion: Recursion::None,
            annotation: None,
            value,
            else_branch: None,
        };
        self.make(
            ExprKind::Block {
                bindings: vec![binding(left_name, left), binding(right_name, right)],
                result: Box::new(lambda),
            },
            span,
            depth,
        )
    }

    /// A56: a `()` or tuple argument that `@[` or `?@[` follows takes that lookup and the
    /// suffixes behind it; without one it is returned as it is.
    fn key_argument_suffixes(
        &mut self,
        mut argument: Expr,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        if !(self.postfix_at_ahead(argument.span.end)
            || self.optional_postfix_at_ahead(argument.span.end))
        {
            return Ok(argument);
        }
        while !(stop_at_newline && self.newline_before_current())
            && (self.at(&TokenKind::Dot)
                || self.turbofish_ahead()
                || self.optional_chain_ahead(argument.span.end)
                || self.postfix_at_ahead(argument.span.end)
                || (matches!(
                    self.current().kind,
                    TokenKind::LeftParen | TokenKind::LeftBracket
                ) && self.previous_end == self.current().span.start))
        {
            argument = self.postfix(argument)?;
        }
        Ok(argument)
    }

    fn application(
        &mut self,
        left: Expr,
        allow_record: bool,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        let outer_slice = self.slice_context.take();
        let mut arguments = Vec::new();
        let res = (|| -> Result<(), Diagnostic> {
            while self.space_argument(stop_at_newline) {
                if self.at(&TokenKind::LeftParen) {
                    let start = self.take().span;
                    if self.eat(&TokenKind::RightParen) {
                        let argument = self.make(
                            ExprKind::Unit,
                            start.through(self.tokens[self.position - 1].span),
                            1,
                        )?;
                        // A56: `()` as a key takes its own `@[...]`, as in `f ()@[g]`.
                        arguments.push(self.key_argument_suffixes(argument, stop_at_newline)?);
                    } else {
                        let outer = self.stop_at_arm;
                        let outer_arrow = self.stop_at_arrow;
                        self.stop_at_arm = false;
                        self.stop_at_arrow = false;
                        let mut grouped = self.expressions(TokenKind::RightParen)?;
                        self.stop_at_arm = outer;
                        self.stop_at_arrow = outer_arrow;
                        if grouped.len() == 1 {
                            let mut argument = grouped.pop().unwrap();
                            argument.span = start.through(self.tokens[self.position - 1].span);
                            while !(stop_at_newline && self.newline_before_current())
                                && (self.at(&TokenKind::Dot)
                                    || self.turbofish_ahead()
                                    || self.optional_chain_ahead(argument.span.end)
                                    || self.postfix_at_ahead(argument.span.end)
                                    || (matches!(
                                        self.current().kind,
                                        TokenKind::LeftParen | TokenKind::LeftBracket
                                    ) && self.previous_end == self.current().span.start))
                            {
                                argument = self.postfix(argument)?;
                            }
                            arguments.push(argument);
                        } else {
                            let span = start.through(self.tokens[self.position - 1].span);
                            let depth =
                                grouped.iter().map(|value| value.depth).max().unwrap_or(0) + 1;
                            let argument = self.make(ExprKind::Tuple(grouped), span, depth)?;
                            // A56: a tuple of keys takes its own `@[...]`, as in
                            // `f (h1, h2)@[g]`; its other suffixes keep their parse.
                            arguments.push(self.key_argument_suffixes(argument, stop_at_newline)?);
                        }
                    }
                } else {
                    arguments.push(self.term(allow_record, stop_at_newline)?);
                }
            }
            Ok(())
        })();
        self.slice_context = outer_slice;
        res?;
        let span = left.span.through(self.tokens[self.position - 1].span);
        let depth = arguments
            .iter()
            .map(|argument| argument.depth)
            .max()
            .unwrap_or(0)
            .max(left.depth)
            + 1;
        self.make(ExprKind::Call(Box::new(left), arguments), span, depth)
    }

    fn space_argument(&self, stop_at_newline: bool) -> bool {
        let same_line = !self.newline_before_current();
        let parens_continuation = !stop_at_newline
            && self.in_parens
            && self.ended_body != Some(self.position)
            && !matches!(self.current().kind, TokenKind::Ampersand | TokenKind::Star);
        (same_line || parens_continuation)
            && self.tokens[self.position - 1].span.end < self.current().span.start
            && match &self.current().kind {
                // `finally` ends the last arm of a `try ... with`.
                TokenKind::Ident(name) => !(self.in_handler && name == "finally"),
                TokenKind::TypeVariable(_)
                | TokenKind::Integer(_)
                | TokenKind::BigInteger(_)
                | TokenKind::Float(_)
                | TokenKind::String(_)
                | TokenKind::ByteString(_)
                | TokenKind::ScalarString(_)
                | TokenKind::InterpolationStart(_)
                | TokenKind::Char(_)
                | TokenKind::Utf8Char(_)
                | TokenKind::True
                | TokenKind::False
                | TokenKind::New
                | TokenKind::Backslash
                | TokenKind::Ref
                | TokenKind::Deref
                | TokenKind::LeftParen
                | TokenKind::LeftBracket
                | TokenKind::LeftList
                | TokenKind::Question
                | TokenKind::Dollar => true,
                // Never an argument; parsing it as one reports the 'ref mut' hint.
                TokenKind::Mut => true,
                // `f &x` and `f *r` pass prefix arguments; `f & x` and `a * b` stay binary.
                TokenKind::Ampersand | TokenKind::Star => {
                    self.tokens.get(self.position + 1).is_some_and(|next| {
                        next.kind != TokenKind::End && next.span.start == self.current().span.end
                    })
                }
                _ => false,
            }
    }

    fn turbofish_ahead(&self) -> bool {
        self.type_remainder.is_none()
            && self.current().kind == TokenKind::DoubleColon
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|next| next.kind == TokenKind::Less)
    }

    fn turbofish_arguments(
        &mut self,
        colon_span: Span,
    ) -> Result<(Vec<TypeExpr>, Span), Diagnostic> {
        if colon_span.start != self.previous_end_before_colon(colon_span)
            || self.current().span.start != colon_span.end
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AngleBracketSpacing,
                "'::<' must immediately follow the function name without spaces",
                colon_span.through(self.current().span),
            ));
        }
        self.expect(
            &TokenKind::Less,
            "'<' after '::' in type or const arguments",
        )?;
        let mut elements = Vec::new();
        loop {
            if elements.len() >= MAX_NESTING {
                return Err(self.error_of(
                    DiagnosticKind::TooManyTypeArguments,
                    "too many type parameters or arguments",
                ));
            }
            let element = if let Some(length) = self.length_literal() {
                length
            } else if matches!(self.current().kind, TokenKind::True | TokenKind::False) {
                let val = self.current().kind == TokenKind::True;
                let span = self.take().span;
                TypeExpr {
                    kind: TypeExprKind::ConstExpr(Box::new(Expr {
                        kind: ExprKind::Bool(val),
                        span,
                        depth: 1,
                    })),
                    span,
                }
            } else if self.at(&TokenKind::Minus)
                && self
                    .tokens
                    .get(self.position + 1)
                    .is_some_and(|next| {
                        next.span.start == self.current().span.end
                            && matches!(&next.kind, TokenKind::Integer(t) if t.bytes().all(|b| b.is_ascii_digit()))
                    })
            {
                let minus_span = self.take().span;
                let int_tok = self.take();
                let TokenKind::Integer(text) = int_tok.kind else {
                    unreachable!()
                };
                let mag = text.parse::<u128>().unwrap_or(u128::MAX);
                let span = minus_span.through(int_tok.span);
                TypeExpr {
                    kind: TypeExprKind::ConstExpr(Box::new(Expr {
                        kind: ExprKind::Unary(
                            UnaryOp::Negate,
                            Box::new(Expr {
                                kind: ExprKind::Integer(mag, None),
                                span: int_tok.span,
                                depth: 1,
                            }),
                        ),
                        span,
                        depth: 2,
                    })),
                    span,
                }
            } else if self.at(&TokenKind::LeftParen) {
                let mut probe = self.probe();
                if probe.type_expr().is_ok()
                    && (probe.at(&TokenKind::Comma) || probe.at_type_close())
                {
                    self.type_expr()?
                } else {
                    self.parenthesized_const_type_expr()?
                }
            } else {
                let outer_offside = self.type_offside.take();
                let ty = self.type_expr();
                self.type_offside = outer_offside;
                ty?
            };
            elements.push(element);
            if !self.eat(&TokenKind::Comma) || self.at_type_close() {
                break;
            }
        }
        self.type_close()?;
        let end = Span {
            start: self.previous_end,
            end: self.previous_end,
            source: colon_span.source,
        };
        Ok((elements, end))
    }

    fn previous_end_before_colon(&self, colon_span: Span) -> usize {
        if self.position >= 2 {
            self.tokens[self.position - 2].span.end
        } else {
            colon_span.start
        }
    }

    fn is_dot_member(kind: &TokenKind) -> bool {
        matches!(
            kind,
            TokenKind::Ident(_)
                | TokenKind::New
                | TokenKind::Union
                | TokenKind::Yield
                | TokenKind::To
                | TokenKind::Downto
        )
    }

    fn optional_chain_ahead(&self, left_end: usize) -> bool {
        let q = self.current();
        if q.kind != TokenKind::Question || q.span.start != left_end {
            return false;
        }
        let Some(next) = self.tokens.get(self.position + 1) else {
            return false;
        };
        if next.span.start != q.span.end {
            return false;
        }
        match next.kind {
            TokenKind::LeftBracket => true,
            TokenKind::Dot => self.tokens.get(self.position + 2).is_some_and(|member| {
                member.span.start == next.span.end && Self::is_dot_member(&member.kind)
            }),
            TokenKind::At => self.tokens.get(self.position + 2).is_some_and(|open| {
                open.span.start == next.span.end && open.kind == TokenKind::LeftBracket
            }),
            _ => false,
        }
    }

    /// A56: `@[` directly after an expression, with no space on either side of the `@`. An
    /// attribute (`@checked (...)` on the next line) never touches the expression before it.
    fn postfix_at_ahead(&self, left_end: usize) -> bool {
        let at = self.current();
        at.kind == TokenKind::At
            && at.span.start == left_end
            && self.tokens.get(self.position + 1).is_some_and(|open| {
                open.kind == TokenKind::LeftBracket && open.span.start == at.span.end
            })
    }

    /// A56: `?@[` directly after an expression.
    fn optional_postfix_at_ahead(&self, left_end: usize) -> bool {
        self.optional_chain_ahead(left_end)
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|at| at.kind == TokenKind::At)
    }

    /// The container of `key@[container]` or `key?@[container]`, after the `@`.
    fn postfix_at_container(&mut self, form: &str) -> Result<(Expr, Span), Diagnostic> {
        let open = self.expect(&TokenKind::LeftBracket, "'[' after '@'")?.span;
        let outer = self.enter_delimited();
        let items = self.expressions(TokenKind::RightBracket);
        self.leave_delimited(outer);
        let mut items = items?;
        let end = self.tokens[self.position - 1].span;
        if items.len() != 1 {
            return Err(Diagnostic::of(
                DiagnosticKind::ExpectedExpression,
                format!("expected a container expression inside '{form}[...]'"),
                open.through(end),
            ));
        }
        Ok((items.pop().unwrap(), end))
    }

    fn postfix(&mut self, left: Expr) -> Result<Expr, Diagnostic> {
        match self.take().kind {
            TokenKind::Question => {
                if self.eat(&TokenKind::Dot) {
                    let field = self.dot_member()?;
                    let span = left.span.through(field.span);
                    let depth = left.depth + 1;
                    return self.make(ExprKind::OptionalField(Box::new(left), field), span, depth);
                }
                if self.eat(&TokenKind::At) {
                    let (container, end) = self.postfix_at_container("?@")?;
                    let span = left.span.through(end);
                    let depth = left.depth.max(container.depth) + 1;
                    return self.make(
                        ExprKind::OptionalPostfixAt(Box::new(left), Box::new(container)),
                        span,
                        depth,
                    );
                }
                let open = self
                    .expect(&TokenKind::LeftBracket, "'[' or '.' after '?'")?
                    .span;
                let outer = self.enter_delimited();
                let items = self.expressions(TokenKind::RightBracket);
                self.leave_delimited(outer);
                let mut items = items?;
                let end = self.tokens[self.position - 1].span;
                let key = match items.len() {
                    0 => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ExpectedExpression,
                            "expected an index expression inside '?[...]'",
                            open.through(end),
                        ));
                    }
                    1 => items.pop().unwrap(),
                    _ => {
                        let k_depth = items.iter().map(|e| e.depth).max().unwrap_or(0) + 1;
                        self.make(ExprKind::Tuple(items), open.through(end), k_depth)?
                    }
                };
                let span = left.span.through(end);
                let depth = left.depth.max(key.depth) + 1;
                self.make(
                    ExprKind::OptionalIndex(Box::new(left), Box::new(key)),
                    span,
                    depth,
                )
            }
            TokenKind::DoubleColon => {
                let colon_span = self.tokens[self.position - 1].span;
                if colon_span.start != left.span.end || self.current().span.start != colon_span.end
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::AngleBracketSpacing,
                        "'::<' must immediately follow the function name without spaces",
                        colon_span.through(self.current().span),
                    ));
                }
                let (arguments, end) = self.turbofish_arguments(colon_span)?;
                let span = left.span.through(end);
                let depth = left.depth + 1;
                self.make(
                    ExprKind::TypeApply(Box::new(left), arguments.into_boxed_slice()),
                    span,
                    depth,
                )
            }
            TokenKind::LeftParen => {
                let arguments = self.expressions(TokenKind::RightParen)?;
                let end = self.tokens[self.position - 1].span;
                let depth = arguments
                    .iter()
                    .map(|argument| argument.depth)
                    .max()
                    .unwrap_or(0)
                    .max(left.depth)
                    + 1;
                let span = left.span.through(end);
                self.make(ExprKind::Call(Box::new(left), arguments), span, depth)
            }
            TokenKind::Dot => {
                let field = self.dot_member()?;
                let span = left.span.through(field.span);
                let depth = left.depth + 1;
                self.make(ExprKind::Field(Box::new(left), field), span, depth)
            }
            TokenKind::LeftBracket => self.index_or_slice(left),
            TokenKind::At => {
                let (container, end) = self.postfix_at_container("@")?;
                let span = left.span.through(end);
                let depth = left.depth.max(container.depth) + 1;
                self.make(
                    ExprKind::PostfixAt(Box::new(left), Box::new(container)),
                    span,
                    depth,
                )
            }
            _ => unreachable!("postfix operators are checked by expression"),
        }
    }

    fn parse_from_end(&mut self) -> Result<Expr, Diagnostic> {
        let caret = self.take().span;
        if !self.edition.range_family() {
            return Err(Diagnostic::of(
                DiagnosticKind::RangeFormNeedsEdition2028,
                "'^' (a position from the end) requires edition 2028",
                caret,
            )
            .with_help(EDITION_2028_RANGE_HELP));
        }
        let inner = self.term(true, false)?;
        if !matches!(
            self.current().kind,
            TokenKind::RightBracket | TokenKind::Comma
        ) && !self.range_operator_ahead()
        {
            return Err(Diagnostic::of(
                DiagnosticKind::FromEndInExpression,
                "'^' takes one term; parenthesize a computed offset, as in '^(k + 1)'",
                self.current().span,
            ));
        }
        let span = caret.through(inner.span);
        let depth = inner.depth + 1;
        self.make(ExprKind::FromEnd(Box::new(inner)), span, depth)
    }

    fn bound_in_brackets(&mut self) -> Result<Expr, Diagnostic> {
        if self.at(&TokenKind::Caret) {
            self.parse_from_end()
        } else {
            self.expression(0, true)
        }
    }

    fn check_new_range_op_edition(&self, op: RangeOp, span: Span) -> Result<(), Diagnostic> {
        if matches!(op, RangeOp::StartOpen | RangeOp::BothOpen) && !self.edition.range_family() {
            return Err(Diagnostic::of(
                DiagnosticKind::RangeFormNeedsEdition2028,
                format!("'{}' requires edition 2028", range_op_spelling(op)),
                span,
            )
            .with_help(EDITION_2028_RANGE_HELP));
        }
        Ok(())
    }

    /// Reads one bracket component (`Expr`, `Range`, or `Whole`), stopping before `]` or `,`
    /// so `NC18` can reuse it across comma-separated multi-axis keys.
    pub(super) fn index_component(&mut self) -> Result<IndexComponent, Diagnostic> {
        let first = if self.range_operator_ahead() {
            None
        } else {
            Some(self.bound_in_brackets()?)
        };
        if !self.range_operator_ahead() {
            return Ok(IndexComponent::Expr(
                first.expect("a non-range component parsed its expression"),
            ));
        }
        let op1_token = self.take();
        let op1 = range_op(&op1_token.kind).expect("range operator checked");
        self.check_new_range_op_edition(op1, op1_token.span)?;
        if first.is_none() && matches!(op1, RangeOp::StartOpen | RangeOp::BothOpen) {
            let form = range_op_spelling(op1);
            return Err(Diagnostic::of(
                DiagnosticKind::StartOpenRangeNeedsStart,
                format!(
                    "'{form}' excludes its start, so it needs one; write '..b' or '..<b' to start at the first element"
                ),
                op1_token.span,
            ));
        }
        let at_component_end = |parser: &Self| {
            matches!(
                parser.current().kind,
                TokenKind::RightBracket | TokenKind::Comma
            )
        };
        let second = if !at_component_end(self) && !self.range_operator_ahead() {
            Some(self.bound_in_brackets()?)
        } else {
            None
        };
        let (step, end, end_op_token, end_op) = if self.range_operator_ahead() {
            let Some(step_expr) = second else {
                return Err(Diagnostic::of(
                    DiagnosticKind::RangeTakesOneStep,
                    "a range takes at most one step; write 'start .. step ..= finish'",
                    self.current().span,
                ));
            };
            let op2_token = self.take();
            let op2 = range_op(&op2_token.kind).expect("range operator checked");
            self.check_new_range_op_edition(op2, op2_token.span)?;
            if !self.edition.range_family() {
                return Err(Diagnostic::of(
                    DiagnosticKind::RangeFormNeedsEdition2028,
                    "a step inside brackets requires edition 2028",
                    op2_token.span,
                )
                .with_help(EDITION_2028_RANGE_HELP));
            }
            if matches!(op1, RangeOp::StartOpen | RangeOp::BothOpen) {
                let form = range_op_spelling(op1);
                return Err(Diagnostic::of(
                    DiagnosticKind::StartOpenRangeWithStep,
                    format!(
                        "'{form}' takes no step; start the range at its first value, as in 'first .. step .. last'"
                    ),
                    op1_token.span,
                ));
            }
            if matches!(op2, RangeOp::StartOpen | RangeOp::BothOpen) {
                let form = range_op_spelling(op2);
                return Err(Diagnostic::of(
                    DiagnosticKind::StartOpenRangeWithStep,
                    format!(
                        "'{form}' takes no step; start the range at its first value, as in 'first .. step .. last'"
                    ),
                    op2_token.span,
                ));
            }
            if op1 != RangeOp::Bare {
                return Err(Diagnostic::of(
                    DiagnosticKind::RangeTakesOneStep,
                    "a range takes at most one step; write 'start .. step ..= finish'",
                    op1_token.span,
                ));
            }
            if matches!(step_expr.kind, ExprKind::FromEnd(_)) {
                let caret_span = Span {
                    start: step_expr.span.start,
                    end: step_expr.span.start + 1,
                    source: step_expr.span.source,
                };
                return Err(Diagnostic::of(
                    DiagnosticKind::FromEndStep,
                    "a step is a count, not a position; it cannot start with '^'",
                    caret_span,
                ));
            }
            let last = if !at_component_end(self) {
                Some(self.bound_in_brackets()?)
            } else {
                None
            };
            if self.range_operator_ahead() {
                return Err(Diagnostic::of(
                    DiagnosticKind::RangeTakesOneStep,
                    "a range takes at most one step; write 'start .. step ..= finish'",
                    self.current().span,
                ));
            }
            let neg_literal_step = matches!(
                &step_expr.kind,
                ExprKind::Unary(UnaryOp::Negate, inner)
                    if matches!(inner.kind, ExprKind::Integer(v, _) if v != 0)
            );
            if neg_literal_step && op2 == RangeOp::Open {
                return Err(Diagnostic::of(
                    DiagnosticKind::SliceStepDownExcludesEnd,
                    "a slice range that counts down cannot exclude its end; write its last index with '..' or leave the end out",
                    op2_token.span,
                ));
            }
            (Some(Box::new(step_expr)), last, op2_token, op2)
        } else {
            (None, second, op1_token, op1)
        };

        if end.is_none() && matches!(end_op, RangeOp::Closed | RangeOp::Open | RangeOp::BothOpen) {
            let msg = match end_op {
                RangeOp::Closed => {
                    "an inclusive slice needs an end bound; write 'ref xs[start..=end]', or 'ref xs[start..]' to slice to the end"
                }
                RangeOp::Open => {
                    "a half-open slice with '..<' needs an end bound; write 'ref xs[start..<end]', or 'ref xs[start..]' to slice to the end"
                }
                RangeOp::BothOpen => {
                    "a slice with '<..<' needs an end bound; write 'ref xs[start<..<end]', or 'ref xs[start<..]' to slice to the end"
                }
                _ => unreachable!(),
            };
            return Err(Diagnostic::of(
                DiagnosticKind::SliceRangeNeedsEnd,
                msg,
                end_op_token.span,
            ));
        }

        if first.is_none() && end.is_none() && step.is_none() && end_op == RangeOp::Bare {
            return Ok(IndexComponent::Whole(end_op_token.span));
        }

        let start_open = matches!(op1, RangeOp::StartOpen | RangeOp::BothOpen);
        let end_closed = match end_op {
            RangeOp::Closed | RangeOp::StartOpen => true,
            RangeOp::Open | RangeOp::BothOpen => false,
            RangeOp::Bare => self.edition.range_family(),
        };
        let key = RangeKey {
            start: first.map(Box::new),
            end: end.map(Box::new),
            step,
            ends: RangeEnds {
                start_open,
                end_closed,
            },
        };
        if end_op == RangeOp::Bare {
            self.record_slice_range(end_op_token.span, &key);
        }
        Ok(IndexComponent::Range(Box::new(key)))
    }

    fn compound_assign_follows(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::PlusEqual
                | TokenKind::MinusEqual
                | TokenKind::StarEqual
                | TokenKind::SlashEqual
                | TokenKind::PercentEqual
                | TokenKind::AmpersandEqual
                | TokenKind::PipeEqual
                | TokenKind::CaretEqual
                | TokenKind::TripleAmpersandEqual
                | TokenKind::TriplePipeEqual
                | TokenKind::TripleCaretEqual
                | TokenKind::TripleLessEqual
                | TokenKind::TripleGreaterEqual
        )
    }

    fn require_window_borrow(
        borrowed: Option<bool>,
        multi_axis: bool,
        span: Span,
    ) -> Result<bool, Diagnostic> {
        borrowed.ok_or_else(|| {
            Diagnostic::of(
                DiagnosticKind::SliceMustBeBorrowed,
                if multi_axis {
                    "index windows must be borrows; write 'ref t[...]' for a shared window"
                } else {
                    "array slices must be borrows; write 'ref xs[start..<end]' for a shared slice or 'ref mut xs[start..<end]' for an exclusive slice"
                },
                span,
            )
        })
    }

    fn component_depth(component: &IndexComponent) -> usize {
        match component {
            IndexComponent::Expr(expr) => expr.depth,
            IndexComponent::Range(range) => range
                .start
                .iter()
                .chain(&range.end)
                .chain(&range.step)
                .map(|value| value.depth)
                .max()
                .unwrap_or(0),
            IndexComponent::Whole(_) => 0,
        }
    }

    fn index_or_slice(&mut self, left: Expr) -> Result<Expr, Diagnostic> {
        let outer = self.enter_delimited();
        let borrowed = outer.slice_context;
        let parsed = (|| -> Result<(Vec<(IndexComponent, Span)>, Token), Diagnostic> {
            let mut components = Vec::new();
            loop {
                self.stop_at_arm = false;
                self.stop_at_arrow = false;
                self.stop_at_slice_dotdot = true;
                self.slice_context = None;
                let comp_start = self.current().span;
                let component = self.index_component()?;
                let comp_span = Span {
                    start: comp_start.start,
                    end: self.previous_end.max(comp_start.end),
                    source: comp_start.source,
                };
                components.push((component, comp_span));
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
                if self.at(&TokenKind::RightBracket) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "expected an index component after ','; remove the trailing comma",
                        self.current().span,
                    ));
                }
            }
            let end = self.expect(&TokenKind::RightBracket, "']'")?;
            Ok((components, end))
        })();
        self.leave_delimited(outer);
        let (mut components, end) = parsed?;
        let span = left.span.through(end.span);
        if components.len() == 1 {
            let (component, _) = components.pop().expect("single component");
            return match component {
                IndexComponent::Expr(index) => {
                    let depth = left.depth.max(index.depth) + 1;
                    self.make(
                        ExprKind::Index(Box::new(left), Box::new(index)),
                        span,
                        depth,
                    )
                }
                IndexComponent::Whole(_) => {
                    let mutable = Self::require_window_borrow(borrowed, false, span)?;
                    Err(Diagnostic::of(
                        DiagnosticKind::SliceWithoutBounds,
                        if mutable {
                            "a slice needs at least one bound; write 'ref mut xs[0..]' for an exclusive slice of the whole array"
                        } else {
                            "a slice needs at least one bound; borrow the whole array with 'ref xs'"
                        },
                        span,
                    ))
                }
                IndexComponent::Range(range) => {
                    let mutable = if borrowed.is_none() && self.compound_assign_follows() {
                        self.pending_window_borrows.push((span, false));
                        None
                    } else {
                        Some(Self::require_window_borrow(borrowed, false, span)?)
                    };
                    let depth = range
                        .start
                        .iter()
                        .chain(&range.end)
                        .chain(&range.step)
                        .map(|value| value.depth)
                        .max()
                        .unwrap_or(0)
                        .max(left.depth)
                        + 1;
                    self.make(
                        ExprKind::Slice {
                            value: Box::new(left),
                            range,
                            mutable,
                        },
                        span,
                        depth,
                    )
                }
            };
        }

        if !self.edition.range_family()
            && let Some((_, range_span)) = components.iter().find(|(comp, _)| {
                matches!(comp, IndexComponent::Range(_) | IndexComponent::Whole(_))
            })
        {
            return Err(Diagnostic::of(
                DiagnosticKind::RangeFormNeedsEdition2028,
                "range components in a multi-axis key need edition 2028; set 'edition = \"2028\"' in Tsuzuri.toml",
                *range_span,
            ));
        }

        let has_range_or_whole = components
            .iter()
            .any(|(comp, _)| matches!(comp, IndexComponent::Range(_) | IndexComponent::Whole(_)));
        if has_range_or_whole {
            let defer = borrowed.is_none() && self.compound_assign_follows();
            if !defer {
                Self::require_window_borrow(borrowed, true, span)?;
            }
            if components
                .iter()
                .all(|(comp, _)| matches!(comp, IndexComponent::Whole(_)))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::SliceWithoutBounds,
                    "a key made only of '..' selects everything; borrow the value itself with 'ref t'",
                    span,
                ));
            }
            if defer {
                self.pending_window_borrows.push((span, true));
            }
        }

        let max_key_depth = components
            .iter()
            .map(|(comp, _)| Self::component_depth(comp))
            .max()
            .unwrap_or(0);
        let depth = left.depth.max(max_key_depth) + 1;
        let keys: Box<[IndexComponent]> = components.into_iter().map(|(comp, _)| comp).collect();
        self.make(
            ExprKind::MultiIndex {
                value: Box::new(left),
                keys,
                borrow: None,
            },
            span,
            depth,
        )
    }

    fn expressions(&mut self, end: TokenKind) -> Result<Vec<Expr>, Diagnostic> {
        let outer = self.enter_delimited();
        self.in_parens = end == TokenKind::RightParen;
        let res = (|| -> Result<Vec<Expr>, Diagnostic> {
            let mut values = Vec::new();
            if !self.at(&end) {
                loop {
                    values.push(self.expression(0, true)?);
                    if !self.eat(&TokenKind::Comma) || self.at(&end) {
                        break;
                    }
                }
            }
            self.expect(&end, "the closing delimiter")?;
            Ok(values)
        })();
        self.leave_delimited(outer);
        res
    }

    fn new_collection(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.take().span;
        let list = self.at(&TokenKind::LeftList);
        if !list && !self.at(&TokenKind::LeftBracket) {
            return Err(self.error_of(DiagnosticKind::MalformedNewCollection,
                "expected an array or list after 'new': 'new [T](length, initializer)', 'new [values]', or 'new [|values|]'",
            ));
        }
        if !self.sized_collection() {
            let literal = self.collection_literal()?;
            if let ExprKind::Array(values) | ExprKind::List(values) = &literal.kind {
                if let [
                    Expr {
                        kind: ExprKind::Name(name),
                        ..
                    },
                ] = values.as_slice()
                {
                    if crate::numeric::primitive(&name.text).is_some_and(|ty| !ty.is_fixed_point())
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::MalformedNewCollection,
                            format!(
                                "expected '(' after the collection type; use 'new [{}](length, initializer)'",
                                name.text
                            ),
                            literal.span,
                        ));
                    }
                }
            }
            let span = start.through(literal.span);
            let depth = literal.depth + 1;
            return self.make(ExprKind::NewLiteral(Box::new(literal)), span, depth);
        }
        let ty = self.type_primary()?;
        self.expect(&TokenKind::LeftParen, "'(' before the collection length")?;
        let length = self.expression(0, true)?;
        self.expect(&TokenKind::Comma, "',' before the collection initializer")?;
        let initializer = self.expression(0, true)?;
        self.eat(&TokenKind::Comma);
        let end = self.expect(
            &TokenKind::RightParen,
            "')' after the collection initializer",
        )?;
        let depth = length.depth.max(initializer.depth) + 1;
        let kind = if list {
            ExprKind::NewList(Box::new(ty), Box::new(length), Box::new(initializer))
        } else {
            ExprKind::NewArray(Box::new(ty), Box::new(length), Box::new(initializer))
        };
        self.make(kind, start.through(end.span), depth)
    }

    /// `new [T](...)` puts '(' directly after the closing delimiter; `new [values]` does not.
    fn sized_collection(&self) -> bool {
        let mut depth = 0usize;
        for (offset, token) in self.remaining_tokens().enumerate() {
            match token.kind {
                TokenKind::LeftBracket
                | TokenKind::LeftList
                | TokenKind::LeftParen
                | TokenKind::LeftBrace => depth += 1,
                TokenKind::RightBracket
                | TokenKind::RightList
                | TokenKind::RightParen
                | TokenKind::RightBrace => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return self
                            .tokens
                            .get(self.position + offset + 1)
                            .is_some_and(|next| next.kind == TokenKind::LeftParen);
                    }
                }
                TokenKind::End => return false,
                _ => {}
            }
        }
        false
    }

    fn collection_literal(&mut self) -> Result<Expr, Diagnostic> {
        if !self.pattern_expr_memo.is_empty()
            && let Some(expr) = self.replay_pattern_expr_memo(self.position)
        {
            return expr;
        }
        let start = self.take();
        let list = start.kind == TokenKind::LeftList;
        let values = self.expressions(if list {
            TokenKind::RightList
        } else {
            TokenKind::RightBracket
        })?;
        let end = self.tokens[self.position - 1].span;
        let depth = values.iter().map(|value| value.depth).max().unwrap_or(0) + 1;
        let kind = if list {
            ExprKind::List(values)
        } else {
            ExprKind::Array(values)
        };
        self.make(kind, start.span.through(end), depth)
    }

    /// `?` or `?name` (the name right after `?`, without a space): a typed hole (G25).
    fn hole(&mut self) -> Result<Expr, Diagnostic> {
        let question = self.take().span;
        let mut end = question;
        let mut name = None;
        if matches!(self.current().kind, TokenKind::Ident(_))
            && self.current().span.start == question.end
        {
            let ident = self.ident()?;
            end = ident.span;
            name = Some(ident);
        }
        self.make(ExprKind::Hole(name), question.through(end), 1)
    }

    fn return_without_operand(&self, allow_deeper_line: Option<Span>) -> bool {
        let stop_by_newline = self.newline_before_current()
            && allow_deeper_line
                .is_none_or(|ret| self.column(self.current().span) <= self.line_indent(ret));
        stop_by_newline
            || matches!(
                self.current().kind,
                TokenKind::End
                    | TokenKind::Semicolon
                    | TokenKind::RightBrace
                    | TokenKind::RightParen
                    | TokenKind::RightBracket
                    | TokenKind::RightList
                    | TokenKind::Comma
                    | TokenKind::Else
                    | TokenKind::Elif
                    | TokenKind::Then
                    | TokenKind::Do
                    | TokenKind::With
            )
            || (self.stop_at_arm && self.at(&TokenKind::Pipe))
            || (self.in_handler
                && matches!(&self.current().kind, TokenKind::Ident(name) if name == "finally"))
    }

    /// `return [expr]`: early return from the innermost function or lambda (B11).
    fn return_expression(
        &mut self,
        allow_record: bool,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        let start = self.take().span;
        if self.at(&TokenKind::Bang) && self.current().span.start == start.end {
            let bang = self.take().span;
            return Err(Diagnostic::of(
                DiagnosticKind::ReturnOutsideTaskEnd,
                "'return!' is only allowed in a computation expression",
                start.through(bang),
            ));
        }
        if self.return_without_operand(None) {
            return self.make(ExprKind::Return(None), start, 1);
        }
        let value = self.expression_inner(0, allow_record, stop_at_newline)?;
        let span = start.through(value.span);
        let depth = value.depth + 1;
        self.make(ExprKind::Return(Some(Box::new(value))), span, depth)
    }

    fn primary(&mut self, allow_record: bool, stop_at_newline: bool) -> Result<Expr, Diagnostic> {
        let start = self.current().span;
        let kind = match &self.current().kind {
            TokenKind::Backslash => return self.explicit_lambda(),
            TokenKind::New => return self.new_collection(),
            TokenKind::While => return self.while_expression(),
            TokenKind::For => return self.for_expression(),
            TokenKind::Match => return self.match_expression(),
            TokenKind::Integer(_)
            | TokenKind::BigInteger(_)
            | TokenKind::Float(_)
            | TokenKind::String(_)
            | TokenKind::ByteString(_)
            | TokenKind::ScalarString(_)
            | TokenKind::Char(_)
            | TokenKind::Utf8Char(_) => {
                return self.literal();
            }
            TokenKind::Ampersand
            | TokenKind::Star
            | TokenKind::DoubleStar
            | TokenKind::Minus
            | TokenKind::Plus
            | TokenKind::Bang
            | TokenKind::Tilde
            | TokenKind::TripleTilde => return self.prefix(allow_record, stop_at_newline, false),
            TokenKind::Ref | TokenKind::Deref => {
                return self.keyword_prefix(allow_record, stop_at_newline);
            }
            TokenKind::Mut => {
                return Err(self.error_of(DiagnosticKind::MutAsExpression,
                    "'mut' is not an expression; write 'ref mut x' to borrow exclusively, or 'let mut x = ...' for a mutable binding",
                ));
            }
            TokenKind::Caret => {
                return Err(Diagnostic::of(
                    DiagnosticKind::FromEndOutsideIndex,
                    "'^' counts from the end only at the start of an index or a slice bound, as in 'xs[^0]' or 'ref xs[1..^1]'",
                    start,
                ));
            }
            TokenKind::True | TokenKind::False => {
                ExprKind::Bool(self.take().kind == TokenKind::True)
            }
            TokenKind::Question => return self.hole(),
            TokenKind::Dollar => return self.pipe_topic(),
            TokenKind::Break => {
                self.take();
                ExprKind::Break
            }
            TokenKind::Continue => {
                self.take();
                ExprKind::Continue
            }
            TokenKind::Return => {
                return self.return_expression(allow_record, stop_at_newline);
            }
            TokenKind::TypeVariable(_) => return self.type_function_expression(),
            TokenKind::Ident(name) if name == "tzroutine" && self.tzroutine_ahead() => {
                return self.tzroutine();
            }
            TokenKind::Ident(name) if name == "select" && self.select_ahead() => {
                return self.select_expression();
            }
            TokenKind::Ident(name) if name == "try" && self.try_clause_ahead() => {
                return self.try_expression();
            }
            TokenKind::Ident(_) => {
                return self.identifier_expression(allow_record, stop_at_newline);
            }
            TokenKind::At => return self.checked_expression(allow_record, stop_at_newline),
            TokenKind::LeftParen => return self.grouped_expression(),
            TokenKind::InterpolationStart(_) => return self.interpolation(),
            TokenKind::LeftBracket | TokenKind::LeftList => return self.collection_literal(),
            TokenKind::LeftBrace => return self.block(),
            TokenKind::If => return self.conditional(),
            _ => {
                return Err(
                    self.error_of(DiagnosticKind::ExpectedExpression, "expected an expression")
                );
            }
        };
        let end = self.tokens[self.position - 1].span;
        self.make(kind, start.through(end), 1)
    }

    /// Parses what follows `extern`: an optional link name, then `type Name`
    /// or `def name :: signature`. `taken` tells whether a name is declared already.
    /// This stays out of `program_all` so the top-level loop's frame does not grow.
    fn extern_declaration(
        &mut self,
        doc: Option<Documentation>,
        visibility: Visibility,
        column: usize,
        taken: &dyn Fn(&str) -> bool,
    ) -> Result<ExternDeclaration, Diagnostic> {
        let link = self.link_name()?;
        if self.at(&TokenKind::Class) {
            return self
                .extern_class(doc, visibility, link)
                .map(|declaration| ExternDeclaration::Class(Box::new(declaration)));
        }
        if matches!(&self.current().kind, TokenKind::Ident(word) if word == "category") {
            return self
                .extern_category(doc, visibility, link)
                .map(|declaration| ExternDeclaration::Category(Box::new(declaration)));
        }
        if matches!(&self.current().kind, TokenKind::Ident(word) if word == "protocol") {
            return self
                .extern_protocol(doc, visibility, link)
                .map(|declaration| ExternDeclaration::Protocol(Box::new(declaration)));
        }
        if matches!(&self.current().kind, TokenKind::Ident(word) if word == "interface") {
            return self
                .extern_interface(doc, visibility, link)
                .map(|declaration| ExternDeclaration::Interface(Box::new(declaration)));
        }
        if self.eat(&TokenKind::Type) {
            if let Some(link) = &link {
                let first = link.module.as_ref().map_or(link.span, |(_, span)| *span);
                return Err(Diagnostic::of(
                    DiagnosticKind::ExternTypeWithLinkName,
                    "extern type declarations take no link name; remove the string",
                    first,
                ));
            }
            let modifier_kind = |word: &str| match word {
                "copy" => Some(HandleKind::Copy),
                "local" => Some(HandleKind::Local),
                "main" => Some(HandleKind::Main),
                _ => None,
            };
            let first = self.ident()?;
            let (kind, kind_span, name) = if let Some(kind) = modifier_kind(&first.text)
                && !self.newline_before_current()
                && matches!(self.current().kind, TokenKind::Ident(_))
            {
                let second = self.ident()?;
                if modifier_kind(&second.text).is_some()
                    && !self.newline_before_current()
                    && matches!(self.current().kind, TokenKind::Ident(_))
                {
                    // The text of W19 stays for the two modifiers that it knew.
                    let message = if first.text == "main" || second.text == "main" {
                        "an extern type takes at most one of 'copy', 'local' and 'main'; remove one"
                    } else {
                        "an extern type takes at most one of 'copy' and 'local'; remove one"
                    };
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExternTypeModifierConflict,
                        message,
                        second.span,
                    ));
                }
                (kind, Some(first.span), second)
            } else {
                (HandleKind::Owned, None, first)
            };
            if self.at(&TokenKind::Less) || self.at(&TokenKind::Equal) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ExternTypeWithBody,
                    "extern type declarations have no type parameters or definition",
                    self.current().span,
                ));
            }
            return Ok(ExternDeclaration::Type(ExternTypeDecl {
                doc,
                visibility,
                kind,
                kind_span,
                name,
            }));
        }
        if self.eat(&TokenKind::Export) {
            return Err(Diagnostic::of(
                DiagnosticKind::ExportOnExternDeclaration,
                "extern declarations cannot be exported",
                self.current().span,
            ));
        }
        let (view, mut data) = if matches!(&self.current().kind, TokenKind::Ident(word) if word == "view")
        {
            self.take();
            self.expect(&TokenKind::Def, "'def' after 'extern view'")?;
            (true, None)
        } else if matches!(&self.current().kind, TokenKind::Ident(word) if word == "address") {
            let word_span = self.take().span;
            let Some(link) = &link else {
                return Err(Diagnostic::of(
                    DiagnosticKind::DataSymbolNeedsLinkName,
                    "'address' takes the address of a C data symbol; write extern \"symbol\" address def",
                    word_span,
                ));
            };
            if let Some((_, mod_span)) = &link.module {
                return Err(Diagnostic::of(
                    DiagnosticKind::DataSymbolModuleName,
                    "a data symbol has one link name, its C symbol; remove the module string",
                    *mod_span,
                ));
            }
            self.expect(&TokenKind::Def, "'def' after 'extern \"...\" address'")?;
            (false, Some(DataAccess::Address))
        } else {
            self.expect(&TokenKind::Def, "'def' after extern")?;
            (false, None)
        };
        let name = self.member_ident()?;
        if taken(&name.text) {
            return Err(Diagnostic::of(
                DiagnosticKind::DuplicateExternDeclaration,
                "duplicate extern or function declaration",
                name.span,
            ));
        }
        self.type_colon("'::' after the extern name")?;
        let outer = std::mem::replace(&mut self.extern_signature, true);
        let signature = self.signature(name, false, column, false);
        self.extern_signature = outer;
        let mut signature = signature?;
        if view && let Some(link) = &link {
            let takes_unit = matches!(
                signature.parameters.as_slice(),
                [TypeExpr {
                    kind: TypeExprKind::Named(word),
                    ..
                }] if word == "unit"
            );
            if !takes_unit {
                let first = link.module.as_ref().map_or(link.span, |(_, span)| *span);
                return Err(Diagnostic::of(
                    DiagnosticKind::ExternViewLinkName,
                    format!(
                        "an extern view that takes an address links no symbol; remove the string, or declare 'unit -> T' to read the data symbol '{}'",
                        link.symbol
                    ),
                    first,
                ));
            }
            if let Some((_, mod_span)) = &link.module {
                return Err(Diagnostic::of(
                    DiagnosticKind::DataSymbolModuleName,
                    "a data symbol has one link name, its C symbol; remove the module string",
                    *mod_span,
                ));
            }
            data = Some(DataAccess::Read);
        }
        signature.doc = doc;
        signature.visibility = visibility;
        signature.link = link;
        signature.view = view;
        signature.data = data;
        Ok(ExternDeclaration::Function(signature))
    }

    /// The attributes that an `extern class` or `extern category` (`what`) does not take, each
    /// by the span of its first occurrence (M01, M02).
    fn objc_declaration_attributes(
        what: &str,
        link: Option<Span>,
        weak: Option<Span>,
        last_error: Option<Span>,
        count: Option<Span>,
        returns: Option<Span>,
        trusted_property: Option<Span>,
    ) -> Result<(), Diagnostic> {
        if let Some(span) = link {
            return Err(Diagnostic::of(
                DiagnosticKind::MisplacedLinkAttribute,
                format!(
                    "'@link' applies to an extern function declaration with a link name or to an extern class that the program imports; {what} gives the linker no symbol, so remove it"
                ),
                span,
            ));
        }
        if let Some(span) = weak {
            return Err(Diagnostic::of(
                DiagnosticKind::MisplacedWeakAttribute,
                "'@weak' applies to an extern function with a link name, an extern class, or a data symbol",
                span,
            ));
        }
        if let Some(span) = last_error {
            return Err(Diagnostic::of(
                DiagnosticKind::MisplacedLastErrorAttribute,
                "'@last_error' applies to an extern function declaration; remove it or declare the function with 'extern'",
                span,
            ));
        }
        if let Some(span) = count {
            return Err(Diagnostic::of(
                DiagnosticKind::MisplacedCountAttribute,
                format!("'@count' applies to an 'extern' function declaration, not {what}"),
                span,
            ));
        }
        if let Some(span) = returns {
            return Err(Diagnostic::of(
                DiagnosticKind::MisplacedReturnsRetainedAttribute,
                "'@returns_retained' and '@returns_not_retained' apply to an extern function or a member of an extern class whose result is an Objective-C object",
                span,
            ));
        }
        if let Some(span) = trusted_property {
            return Err(Diagnostic::of(
                DiagnosticKind::TrustedTypeProperty,
                format!("'@trusted' on {what} takes no properties; write '@trusted' alone"),
                span,
            ));
        }
        Ok(())
    }

    /// `class [export] [sync|main] Name : Base [with P, ...] [{ members }]` after `extern ["RuntimeName"]` (M01, M02, M03).
    fn extern_class(
        &mut self,
        doc: Option<Documentation>,
        visibility: Visibility,
        link: Option<Box<LinkName>>,
    ) -> Result<ExternClassDecl, Diagnostic> {
        let syntax = |message: &str, span: Span| {
            Diagnostic::of(DiagnosticKind::ExternClassSyntax, message, span)
        };
        self.take();
        let runtime_name = match link {
            Some(link) => {
                if let Some((_, span)) = link.module {
                    return Err(syntax(
                        "an extern class takes one string, its Objective-C runtime name; remove the other",
                        span,
                    ));
                }
                Some((link.symbol, link.span))
            }
            None => None,
        };
        let export = self.at(&TokenKind::Export).then(|| self.take().span);
        let first = self.ident()?;
        let modifier_follows =
            !self.newline_before_current() && matches!(self.current().kind, TokenKind::Ident(_));
        let (sync, main, name) = match first.text.as_str() {
            "sync" | "main" if modifier_follows => {
                let second = self.ident()?;
                // `sync` and `main` exclude each other: a value is shared by every thread or
                // bound to the main thread (M09).
                if matches!(second.text.as_str(), "sync" | "main" | "local" | "copy")
                    && !self.newline_before_current()
                    && matches!(self.current().kind, TokenKind::Ident(_))
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExternTypeModifierConflict,
                        "an extern class takes at most one of 'sync' and 'main', and no 'local' or 'copy'; remove one",
                        second.span,
                    ));
                }
                if first.text == "sync" {
                    (Some(first.span), None, second)
                } else {
                    (None, Some(first.span), second)
                }
            }
            "local" | "copy" if modifier_follows => {
                return Err(syntax(
                    "an extern class takes no 'local' or 'copy': its values are bound to their thread unless the class is declared 'sync', or to the main thread when it is declared 'main'",
                    first.span,
                ));
            }
            _ => (None, None, first),
        };
        if self.at(&TokenKind::Less) || self.at(&TokenKind::Equal) {
            return Err(syntax(
                "an extern class has no type parameters or definition; write 'extern class Name : Base'",
                self.current().span,
            ));
        }
        if self.at(&TokenKind::LeftBrace) || !self.eat(&TokenKind::Colon) {
            return Err(syntax(
                "an extern class names its base class, as in 'extern class NSObject : ObjC.Object'",
                if self.at(&TokenKind::End) {
                    name.span
                } else {
                    self.current().span
                },
            ));
        }
        if !matches!(self.current().kind, TokenKind::Ident(_)) || self.newline_before_current() {
            return Err(syntax(
                "expected the base class after ':', such as 'ObjC.Object' or another extern class",
                self.current().span,
            ));
        }
        let base = self.qualified_ident()?;
        let base = TypeExpr {
            kind: TypeExprKind::Named(base.text),
            span: base.span,
        };
        if self.at(&TokenKind::Less) || self.at(&TokenKind::Equal) {
            return Err(syntax(
                "the base of an extern class is a class name without type arguments or a definition",
                self.current().span,
            ));
        }
        let mut protocols = Vec::new();
        if self.eat(&TokenKind::With) {
            loop {
                if !matches!(self.current().kind, TokenKind::Ident(_))
                    || self.newline_before_current()
                {
                    return Err(syntax(
                        "expected a protocol name after 'with', as in 'extern class NSView : NSResponder with NSTextInputClient'",
                        self.current().span,
                    ));
                }
                let protocol = self.qualified_ident()?;
                if self.at(&TokenKind::Less) || self.at(&TokenKind::Equal) {
                    return Err(syntax(
                        "a protocol after 'with' is a protocol name without type arguments or a definition",
                        self.current().span,
                    ));
                }
                protocols.push(TypeExpr {
                    kind: TypeExprKind::Named(protocol.text),
                    span: protocol.span,
                });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        let container = if export.is_some() {
            ObjcContainer::ExportClass
        } else {
            ObjcContainer::Class
        };
        let (body, members) = if self.at(&TokenKind::LeftBrace) {
            (true, self.objc_members(container)?)
        } else {
            (false, Vec::new())
        };
        Ok(ExternClassDecl {
            doc,
            visibility,
            runtime_name,
            export,
            sync,
            main,
            name,
            base,
            protocols,
            body,
            members,
            trusted: None,
            weak: None,
        })
    }

    /// `category Name : Class { members }` after `extern` (M02).
    fn extern_category(
        &mut self,
        doc: Option<Documentation>,
        visibility: Visibility,
        link: Option<Box<LinkName>>,
    ) -> Result<ExternCategoryDecl, Diagnostic> {
        let syntax = |message: &str, span: Span| {
            Diagnostic::of(DiagnosticKind::ExternCategorySyntax, message, span)
        };
        if let Some(link) = link {
            let first = link.module.as_ref().map_or(link.span, |(_, span)| *span);
            return Err(syntax(
                "an extern category takes no link name: it adds members to a class that has its own runtime name; remove the string",
                first,
            ));
        }
        self.take();
        let first = self.ident()?;
        if first.text == "sync"
            && !self.newline_before_current()
            && matches!(self.current().kind, TokenKind::Ident(_))
        {
            return Err(syntax(
                "an extern category takes no 'sync': the class that it extends decides it",
                first.span,
            ));
        }
        let name = first;
        if !self.eat(&TokenKind::Colon)
            || !matches!(self.current().kind, TokenKind::Ident(_))
            || self.newline_before_current()
        {
            return Err(syntax(
                "an extern category names the class that it extends, as in 'extern category Geometry : NSView { ... }'",
                self.current().span,
            ));
        }
        let class = self.qualified_ident()?;
        let class = TypeExpr {
            kind: TypeExprKind::Named(class.text),
            span: class.span,
        };
        if !self.at(&TokenKind::LeftBrace) {
            return Err(syntax(
                "an extern category lists its members in braces after the class name",
                self.current().span,
            ));
        }
        let members = self.objc_members(ObjcContainer::Category)?;
        Ok(ExternCategoryDecl {
            doc,
            visibility,
            name,
            class,
            members,
            trusted: None,
        })
    }

    /// `protocol Name [: Base, ...] [{ members }]` after `extern ["RuntimeName"]` (M03).
    fn extern_protocol(
        &mut self,
        doc: Option<Documentation>,
        visibility: Visibility,
        link: Option<Box<LinkName>>,
    ) -> Result<ExternProtocolDecl, Diagnostic> {
        let syntax = |message: &str, span: Span| {
            Diagnostic::of(DiagnosticKind::ExternProtocolSyntax, message, span)
        };
        self.take();
        let runtime_name = match link {
            Some(link) => {
                if let Some((_, span)) = link.module {
                    return Err(syntax(
                        "an extern protocol takes one string, its Objective-C runtime name; remove the other",
                        span,
                    ));
                }
                Some((link.symbol, link.span))
            }
            None => None,
        };
        if self.at(&TokenKind::Export) {
            return Err(syntax(
                "an extern protocol cannot be exported; declare protocol conformance on an 'extern class export' with 'with'",
                self.current().span,
            ));
        }
        let first = self.ident()?;
        if matches!(first.text.as_str(), "sync" | "main" | "local" | "copy")
            && !self.newline_before_current()
            && matches!(self.current().kind, TokenKind::Ident(_))
        {
            return Err(syntax(
                "an extern protocol takes no thread modifier; protocol values are bound to their thread",
                first.span,
            ));
        }
        let name = first;
        if self.at(&TokenKind::Less) || self.at(&TokenKind::Equal) {
            return Err(syntax(
                "an extern protocol has no type parameters or definition; write 'extern protocol Name { ... }'",
                self.current().span,
            ));
        }
        let mut bases = Vec::new();
        if self.eat(&TokenKind::Colon) {
            loop {
                if !matches!(self.current().kind, TokenKind::Ident(_))
                    || self.newline_before_current()
                {
                    return Err(syntax(
                        "expected a base protocol after ':', as in 'extern protocol Sub : Base { ... }'",
                        self.current().span,
                    ));
                }
                let base = self.qualified_ident()?;
                if self.at(&TokenKind::Less) || self.at(&TokenKind::Equal) {
                    return Err(syntax(
                        "a base of an extern protocol is a protocol name without type arguments or a definition",
                        self.current().span,
                    ));
                }
                bases.push(TypeExpr {
                    kind: TypeExprKind::Named(base.text),
                    span: base.span,
                });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        let (body, members) = if self.at(&TokenKind::LeftBrace) {
            (true, self.objc_members(ObjcContainer::Protocol)?)
        } else {
            (false, Vec::new())
        };
        Ok(ExternProtocolDecl {
            doc,
            visibility,
            runtime_name,
            name,
            bases,
            body,
            members,
            trusted: None,
        })
    }

    /// `interface Name : Base "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx" { methods }` after `extern` (W25).
    fn extern_interface(
        &mut self,
        doc: Option<Documentation>,
        visibility: Visibility,
        link: Option<Box<LinkName>>,
    ) -> Result<ExternInterfaceDecl, Diagnostic> {
        let syntax = |message: &str, span: Span| {
            Diagnostic::of(DiagnosticKind::ExternInterfaceSyntax, message, span)
        };
        if let Some(link) = link {
            let first = link.module.as_ref().map_or(link.span, |(_, span)| *span);
            return Err(Diagnostic::of(
                DiagnosticKind::ExternInterfaceWithLinkName,
                "extern interface declarations take no link name; write 'extern interface Name : Base \"IID\" { ... }'",
                first,
            ));
        }
        self.take();
        let first = self.ident()?;
        if matches!(
            first.text.as_str(),
            "copy" | "local" | "sync" | "main" | "export"
        ) && !self.newline_before_current()
            && matches!(self.current().kind, TokenKind::Ident(_))
        {
            return Err(syntax(
                "an extern interface takes no modifier before its name; write 'extern interface Name : Base \"IID\" { ... }'",
                first.span,
            ));
        }
        let name = first;
        if self.at(&TokenKind::Less) || self.at(&TokenKind::Equal) {
            return Err(syntax(
                "an extern interface has no type parameters or '=' definition; write 'extern interface Name : Base \"IID\" { ... }'",
                self.current().span,
            ));
        }
        if !self.eat(&TokenKind::Colon) {
            return Err(syntax(
                "an extern interface must declare its base interface after ':', such as ': Com.IUnknown'",
                if self.at(&TokenKind::End) {
                    name.span
                } else {
                    self.current().span
                },
            ));
        }
        if !matches!(self.current().kind, TokenKind::Ident(_)) || self.newline_before_current() {
            return Err(syntax(
                "expected the base interface after ':', such as 'Com.IUnknown' or another extern interface",
                self.current().span,
            ));
        }
        let base = self.qualified_ident()?;
        let base = TypeExpr {
            kind: TypeExprKind::Named(base.text),
            span: base.span,
        };
        if self.at(&TokenKind::Less) || self.at(&TokenKind::Equal) {
            return Err(syntax(
                "the base of an extern interface is an interface name without type arguments or '='",
                self.current().span,
            ));
        }
        let iid = match &self.current().kind {
            TokenKind::String(literal) => {
                let text = match literal {
                    StringLiteral::Utf8(text) => Some(text.clone()),
                    StringLiteral::Utf16(units) => String::from_utf16(units).ok(),
                };
                let span = self.take().span;
                let Some(bytes) = text.as_deref().and_then(crate::com::parse_uuid) else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InvalidInterfaceIid,
                        "expected a 32-digit hexadecimal IID 'xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx' without braces",
                        span,
                    ));
                };
                (bytes, span)
            }
            _ => {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidInterfaceIid,
                    "expected the interface IID string 'xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx' before '{'",
                    self.current().span,
                ));
            }
        };
        if !self.at(&TokenKind::LeftBrace) {
            return Err(syntax(
                "expected '{' to begin the methods of the extern interface",
                self.current().span,
            ));
        }
        self.take();
        let mut methods = Vec::new();
        loop {
            while self.eat(&TokenKind::Semicolon) {}
            if self.eat(&TokenKind::RightBrace) {
                break;
            }
            if methods.len() == crate::com::MAX_INTERFACE_METHODS {
                return Err(self.error_of(
                    DiagnosticKind::InterfaceLimit,
                    format!(
                        "an extern interface supports at most {} methods",
                        crate::com::MAX_INTERFACE_METHODS
                    ),
                ));
            }
            methods.push(self.interface_method()?);
        }
        Ok(ExternInterfaceDecl {
            doc,
            visibility,
            name,
            base,
            iid,
            methods,
            trusted: None,
        })
    }

    /// `[doc] {@count(pos, len)} name :: Type` inside an `extern interface` (W25).
    fn interface_method(&mut self) -> Result<InterfaceMethod, Diagnostic> {
        let syntax = |message: &str, span: Span| {
            Diagnostic::of(DiagnosticKind::ExternInterfaceSyntax, message, span)
        };
        let doc = self.take_doc();
        let mut counts = Vec::new();
        while self.at(&TokenKind::At) {
            if let Some(mark) = self.count_attribute()? {
                counts.push((mark.position, mark.length, mark.span));
                continue;
            }
            let attributes = self.attributes()?;
            if let Some(&(_, span)) = attributes.cfg.first() {
                return Err(Self::misplaced_cfg(span, "a method of an extern interface"));
            }
            if let Some(&(kind, span)) = attributes.codegen.first() {
                return Err(Self::misplaced_codegen_attribute(kind, span));
            }
            if let Some(mark) = attributes.trusted {
                return Err(Diagnostic::of(
                    DiagnosticKind::TrustedWrongTarget,
                    "'@trusted' applies to an extern declaration; write it before 'extern interface'",
                    mark.span,
                ));
            }
            if let Some(mark) = attributes.link {
                return Err(Diagnostic::of(
                    DiagnosticKind::MisplacedLinkAttribute,
                    "'@link' applies to an extern function declaration with a link name",
                    mark.span,
                ));
            }
            if let Some(span) = attributes.weak {
                return Err(Diagnostic::of(
                    DiagnosticKind::MisplacedWeakAttribute,
                    "'@weak' applies to an extern function with a link name, an extern class, or a data symbol",
                    span,
                ));
            }
            if let Some(span) = attributes.last_error {
                return Err(Diagnostic::of(
                    DiagnosticKind::MisplacedLastErrorAttribute,
                    "'@last_error' applies to an extern function declaration",
                    span,
                ));
            }
            if let Some((_, span)) = attributes.returns {
                return Err(Diagnostic::of(
                    DiagnosticKind::MisplacedReturnsRetainedAttribute,
                    "'@returns_retained' and '@returns_not_retained' apply to an extern function or a member of an extern class whose result is an Objective-C object",
                    span,
                ));
            }
            if let Some(mark) = attributes.c_layout {
                return Err(Diagnostic::of(
                    DiagnosticKind::MisplacedCLayoutAttribute,
                    "'@c_layout' applies to a record declaration",
                    mark.span,
                ));
            }
            if let Some(mark) = attributes.packed {
                return Err(Diagnostic::of(
                    DiagnosticKind::ExpectedToken,
                    "'@packed' applies to a record declaration",
                    mark.span,
                ));
            }
            if let Some(mark) = attributes.soa {
                return Err(Diagnostic::of(
                    DiagnosticKind::ExpectedToken,
                    "'@soa' applies to a record declaration",
                    mark.span,
                ));
            }
            if let Some(mark) = attributes.newtype {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidNewtypeDeclaration,
                    "'@newtype' applies to a 'type' declaration",
                    mark.span,
                ));
            }
            return Err(syntax(
                "a method of an extern interface takes only '@count(position, length)'",
                self.current().span,
            ));
        }
        if !matches!(self.current().kind, TokenKind::Ident(_)) {
            return Err(syntax(
                "expected a method declaration, as in 'show :: Maybe<Hwnd> -> i32'",
                self.current().span,
            ));
        }
        let name = self.ident()?;
        if self.at(&TokenKind::Less) {
            return Err(syntax(
                "a method of an extern interface has no type parameters",
                self.current().span,
            ));
        }
        if !self.eat(&TokenKind::DoubleColon) {
            return Err(syntax(
                "expected '::' and the method's function type, as in 'count :: unit -> i64'",
                self.current().span,
            ));
        }
        let outer = std::mem::replace(&mut self.extern_signature, true);
        let ty = self.type_expr();
        self.extern_signature = outer;
        let ty = ty?;
        let TypeExprKind::Function(mut parameters, result) = ty.kind else {
            return Err(syntax(
                "a method of an extern interface has a function type; a method without arguments is 'unit -> R'",
                ty.span,
            ));
        };
        let mut result = *result;
        while let TypeExprKind::Function(more, tail) = result.kind {
            parameters.extend(more);
            result = *tail;
        }
        if self.at(&TokenKind::Equal) {
            return Err(syntax(
                "an extern interface declares host vtable methods without '=' implementations",
                self.current().span,
            ));
        }
        Ok(InterfaceMethod {
            doc,
            counts,
            name,
            parameters,
            result,
        })
    }

    /// `{ member ... }`: the members of an `extern class`, `extern category` or `extern protocol`,
    /// separated by line breaks or `;` (M02, M03).
    fn objc_members(&mut self, container: ObjcContainer) -> Result<Vec<ObjcMember>, Diagnostic> {
        self.expect(&TokenKind::LeftBrace, "'{' before the members")?;
        let mut members = Vec::new();
        loop {
            while self.eat(&TokenKind::Semicolon) {}
            if self.eat(&TokenKind::RightBrace) {
                return Ok(members);
            }
            if members.len() == MAX_OBJC_MEMBERS {
                return Err(self.error_of(
                    DiagnosticKind::ObjcClassLimit,
                    format!(
                        "an extern class, category or protocol declares at most {MAX_OBJC_MEMBERS} members; move the others to an extern category"
                    ),
                ));
            }
            members.push(self.objc_member(container)?);
        }
    }

    /// `[doc] {@returns_*} [override | optional] [class] ["selector:"] name :: Type [= impl]` (M02, M03).
    fn objc_member(&mut self, container: ObjcContainer) -> Result<ObjcMember, Diagnostic> {
        let syntax = |message: &str, span: Span| {
            Diagnostic::of(DiagnosticKind::ExternClassMemberSyntax, message, span)
        };
        let doc = self.take_doc();
        let mut returns = None;
        while self.at(&TokenKind::At) {
            let Some(mark) = self.returns_retained_attribute() else {
                // Every other attribute keeps its own diagnostic for a wrong target.
                let attributes = self.attributes()?;
                if let Some(&(_, span)) = attributes.cfg.first() {
                    let place = match container {
                        ObjcContainer::Category => "a member of an extern category",
                        ObjcContainer::Protocol => "a member of an extern protocol",
                        ObjcContainer::Class | ObjcContainer::ExportClass => {
                            "a member of an extern class"
                        }
                    };
                    return Err(Self::misplaced_cfg(span, place));
                }
                if let Some(&(kind, span)) = attributes.codegen.first() {
                    return Err(Self::misplaced_codegen_attribute(kind, span));
                }
                if let Some(count) = attributes.counts.first() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedCountAttribute,
                        "'@count' applies to an 'extern' function declaration, not a member of an extern class",
                        count.span,
                    ));
                }
                if let Some(mark) = attributes.trusted {
                    return Err(Diagnostic::of(
                        DiagnosticKind::TrustedWrongTarget,
                        "'@trusted' applies to an extern declaration; write it before the 'extern class' or 'extern category'",
                        mark.span,
                    ));
                }
                if let Some(mark) = attributes.link {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedLinkAttribute,
                        "'@link' applies to an extern function declaration with a link name or to an extern class; remove it or declare the function with extern \"symbol\"",
                        mark.span,
                    ));
                }
                if let Some(span) = attributes.weak {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedWeakAttribute,
                        "'@weak' applies to an extern function with a link name, an extern class, or a data symbol",
                        span,
                    ));
                }
                if let Some(mark) = attributes.c_layout {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MisplacedCLayoutAttribute,
                        "'@c_layout' applies to a record declaration",
                        mark.span,
                    ));
                }
                if let Some(mark) = attributes.packed {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "'@packed' applies to a record declaration",
                        mark.span,
                    ));
                }
                if let Some(mark) = attributes.soa {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "'@soa' applies to a record declaration",
                        mark.span,
                    ));
                }
                if let Some(mark) = attributes.newtype {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InvalidNewtypeDeclaration,
                        "'@newtype' applies to a 'type' declaration",
                        mark.span,
                    ));
                }
                return Err(syntax(
                    "a member of an extern class takes only '@returns_retained' or '@returns_not_retained'",
                    self.current().span,
                ));
            };
            if container == ObjcContainer::ExportClass {
                return Err(Diagnostic::of(
                    DiagnosticKind::MisplacedReturnsRetainedAttribute,
                    "'@returns_retained' and '@returns_not_retained' do not apply to a member of an 'extern class export'; exported methods return autoreleased (+0) objects",
                    mark.1,
                ));
            }
            if returns.is_some() {
                return Err(Diagnostic::of(
                    DiagnosticKind::ReturnsRetainedConflict,
                    "a declaration takes one of '@returns_retained' and '@returns_not_retained', once; remove the other",
                    mark.1,
                ));
            }
            returns = Some(mark);
        }
        let mut override_span = None;
        let mut optional_span = None;
        if let TokenKind::Ident(word) = &self.current().kind
            && matches!(word.as_str(), "override" | "optional")
        {
            let is_override = word == "override";
            let saved = self.position;
            let span = self.take().span;
            if !self.newline_before_current()
                && matches!(
                    self.current().kind,
                    TokenKind::String(_) | TokenKind::Ident(_) | TokenKind::Class
                )
            {
                if is_override {
                    if container != ObjcContainer::ExportClass {
                        return Err(Diagnostic::of(
                            DiagnosticKind::MisplacedOverride,
                            "'override' applies only to a member of an 'extern class export'",
                            span,
                        ));
                    }
                    override_span = Some(span);
                } else {
                    if container != ObjcContainer::Protocol {
                        return Err(Diagnostic::of(
                            DiagnosticKind::MisplacedOptional,
                            "'optional' applies only to a member of an 'extern protocol'",
                            span,
                        ));
                    }
                    optional_span = Some(span);
                }
            } else {
                self.position = saved;
            }
        }
        let class_method = self.at(&TokenKind::Class).then(|| self.take().span);
        if let Some(span) = class_method
            && container == ObjcContainer::ExportClass
        {
            return Err(Diagnostic::of(
                DiagnosticKind::ObjcExportClassMethodUnsupported,
                "an 'extern class export' defines instance methods only; class methods cannot be exported",
                span,
            ));
        }
        let selector = if let TokenKind::String(literal) = &self.current().kind {
            let text = match literal {
                StringLiteral::Utf8(text) => Some(text.clone()),
                StringLiteral::Utf16(units) => String::from_utf16(units).ok(),
            };
            let span = self.take().span;
            let Some(text) = text else {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidLinkNameText,
                    "an Objective-C selector must contain valid Unicode scalars",
                    span,
                ));
            };
            Some((text.into_boxed_str(), span))
        } else {
            None
        };
        if !matches!(self.current().kind, TokenKind::Ident(_)) {
            return Err(syntax(
                "expected a member, as in 'length :: unit -> i64u' or '\"setTitle:\" set_title :: ref NSString -> unit'",
                self.current().span,
            ));
        }
        let name = self.ident()?;
        if self.at(&TokenKind::Less) {
            return Err(syntax(
                "a member of an extern class has no type parameters",
                self.current().span,
            ));
        }
        if !self.at(&TokenKind::DoubleColon) {
            return Err(syntax(
                "expected '::' and the member's function type, as in 'length :: unit -> i64u'",
                self.current().span,
            ));
        }
        self.take();
        let outer = std::mem::replace(&mut self.extern_signature, true);
        let ty = self.type_expr();
        self.extern_signature = outer;
        let ty = ty?;
        let TypeExprKind::Function(mut parameters, result) = ty.kind else {
            return Err(syntax(
                "a member has a function type; a method without arguments is 'unit -> R'",
                ty.span,
            ));
        };
        let mut result = *result;
        while let TypeExprKind::Function(more, tail) = result.kind {
            parameters.extend(more);
            result = *tail;
        }
        let implementation = if container == ObjcContainer::ExportClass {
            if !self.at(&TokenKind::Equal) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ObjcExportMemberWithoutImpl,
                    format!(
                        "member '{}' of an 'extern class export' needs '= <function>' to bind its Tsuzuri implementation",
                        name.text
                    ),
                    result.span,
                ));
            }
            let equal_span = self.take().span;
            if self.newline_before_current()
                || matches!(
                    self.current().kind,
                    TokenKind::Semicolon | TokenKind::RightBrace | TokenKind::End
                )
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::ObjcExportMemberWithoutImpl,
                    format!(
                        "expected the name of a top-level function after '=' for member '{}'",
                        name.text
                    ),
                    equal_span,
                ));
            }
            if !matches!(self.current().kind, TokenKind::Ident(_)) {
                let expr = self.expression_inner(0, false, true)?;
                return Err(Diagnostic::of(
                    DiagnosticKind::FnptrArgument,
                    "an Objective-C method implementation requires a concrete top-level user function without captures; move the logic into a 'def' and write '= name'",
                    expr.span,
                ));
            }
            let imp = self.qualified_ident()?;
            if self.space_argument(true)
                || (!self.newline_before_current()
                    && matches!(
                        self.current().kind,
                        TokenKind::LeftParen | TokenKind::LeftBracket
                    )
                    && self.tokens[self.position - 1].span.end == self.current().span.start)
            {
                let rest = self.expression_inner(0, false, true)?;
                return Err(Diagnostic::of(
                    DiagnosticKind::FnptrArgument,
                    "an Objective-C method implementation requires a concrete top-level user function without arguments; move the logic into a 'def' and write '= name'",
                    imp.span.through(rest.span),
                ));
            }
            Some(imp)
        } else {
            if self.at(&TokenKind::Equal) {
                return Err(syntax(
                    "a member of an extern class has no body: the Objective-C class implements it; remove the '=' and what follows, or write 'extern class export' to define the class in Tsuzuri",
                    self.current().span,
                ));
            }
            None
        };
        for parameter in &parameters {
            objc_self_free(parameter)?;
        }
        // `Self` or `Maybe<Self>` as the whole result, or as the `R` of an exception boundary's
        // `Result<R, ObjC.Exception>` (M05).
        let instancetype = |result: &TypeExpr| match &result.kind {
            TypeExprKind::Named(word) => word == "Self",
            TypeExprKind::Apply(head, arguments) => {
                head.text == "Maybe"
                    && matches!(
                        arguments.as_ref(),
                        [TypeExpr { kind: TypeExprKind::Named(word), .. }] if word == "Self"
                    )
            }
            _ => false,
        };
        match &result.kind {
            _ if instancetype(&result) => {}
            TypeExprKind::Apply(head, arguments)
                if (head.text == "Result"
                    || head
                        .text
                        .strip_prefix(crate::stdlib::NAMESPACE)
                        .and_then(|rest| rest.strip_prefix("::"))
                        == Some("Result"))
                    && matches!(
                        arguments.as_ref(),
                        [payload, TypeExpr { kind: TypeExprKind::Named(error), .. }]
                            if instancetype(payload) && error == crate::syntax::OBJC_EXCEPTION
                    ) => {}
            _ => objc_self_free(&result)?,
        }
        Ok(ObjcMember {
            doc,
            returns,
            override_span,
            optional_span,
            class_method,
            selector,
            name,
            parameters,
            result,
            implementation,
        })
    }

    /// Reads the optional strings of `extern "symbol" def` and `extern "module" "symbol" def`.
    fn link_name(&mut self) -> Result<Option<Box<LinkName>>, Diagnostic> {
        let mut strings = Vec::new();
        while matches!(self.current().kind, TokenKind::String(_)) {
            let token = self.take();
            if strings.len() == 2 {
                return Err(Diagnostic::of(
                    DiagnosticKind::TooManyExternLinkNames,
                    "extern takes at most two link name strings; write extern \"symbol\" def or extern \"module\" \"symbol\" def",
                    token.span,
                ));
            }
            let text = match token.kind {
                TokenKind::String(StringLiteral::Utf16(units)) => String::from_utf16(&units)
                    .map_err(|_| {
                        Diagnostic::of(
                            DiagnosticKind::InvalidLinkNameText,
                            "extern link names must contain valid Unicode scalars",
                            token.span,
                        )
                    })?,
                TokenKind::String(StringLiteral::Utf8(text)) => text,
                _ => unreachable!("the loop admits only string tokens"),
            };
            strings.push((text, token.span));
        }
        let symbol = strings.pop();
        let module = strings.pop();
        Ok(symbol.map(|(symbol, span)| {
            Box::new(LinkName {
                module,
                symbol,
                span,
            })
        }))
    }

    fn test_declaration(&mut self) -> Result<TestDecl, Diagnostic> {
        let (name, name_span, body, span) = self.named_declaration("test")?;
        Ok(TestDecl {
            name,
            name_span,
            body,
            span,
        })
    }

    fn bench_declaration(&mut self) -> Result<BenchDecl, Diagnostic> {
        let (name, name_span, body, span) = self.named_declaration("bench")?;
        Ok(BenchDecl {
            name,
            name_span,
            body,
            span,
        })
    }

    /// `kind "name" = body [;]`, the shape of `test` and `bench` declarations: the name, its
    /// span, the body, and the declaration's span.
    fn named_declaration(&mut self, kind: &str) -> Result<(String, Span, Expr, Span), Diagnostic> {
        let start = self.take().span;
        let token = self.take();
        let name = match token.kind {
            TokenKind::String(StringLiteral::Utf16(units)) => {
                String::from_utf16(&units).map_err(|_| {
                    Diagnostic::of(
                        DiagnosticKind::InvalidLinkNameText,
                        format!("{kind} names must contain valid Unicode scalars"),
                        token.span,
                    )
                })?
            }
            TokenKind::String(StringLiteral::Utf8(name)) => name,
            _ => {
                return Err(Diagnostic::of(
                    DiagnosticKind::ExpectedLinkNameString,
                    format!("expected a string literal {kind} name"),
                    token.span,
                ));
            }
        };
        self.expect(&TokenKind::Equal, &format!("'=' after the {kind} name"))?;
        let body = self.body_expression()?;
        let span = start.through(body.span);
        self.eat(&TokenKind::Semicolon);
        Ok((name, token.span, body, span))
    }

    fn identifier_expression(
        &mut self,
        allow_record: bool,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        if allow_record
            && !stop_at_newline
            && !self.pattern_expr_memo.is_empty()
            && let Some(expr) = self.replay_pattern_expr_memo(self.position)
        {
            return expr;
        }
        let mut name = self.ident()?;
        if self.at(&TokenKind::PathSep) {
            self.path_segments(&mut name)?;
        } else if !self.stop_at_arrow && self.at(&TokenKind::Arrow) {
            let arrow = self.take().span;
            return self.lambda(name, arrow, stop_at_newline);
        }
        if (name.text == "Arena" || name.text == "std::Arena")
            && self.at(&TokenKind::Dot)
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|tok| matches!(&tok.kind, TokenKind::Ident(m) if m == "cyclic"))
        {
            return self.arena_cyclic_expression(name);
        }
        if allow_record {
            let mut end = self.position;
            while self
                .tokens
                .get(end)
                .is_some_and(|token| token.kind == TokenKind::Dot)
                && self
                    .tokens
                    .get(end + 1)
                    .is_some_and(|token| matches!(token.kind, TokenKind::Ident(_)))
            {
                end += 2;
            }
            if self.tokens.get(end).is_some_and(|token| {
                token.kind == TokenKind::LeftBrace
                    && (!stop_at_newline
                        || !self.source[name.span.end..token.span.start].contains(['\n', '\r']))
            }) {
                if end - self.position > 34 {
                    return Err(Diagnostic::of(
                        DiagnosticKind::QualifiedNameTooLong,
                        "qualified names exceed the 18-segment compiler limit",
                        name.span,
                    ));
                }
                while self.position < end {
                    self.take();
                    let member = self.ident()?;
                    name.text.push('.');
                    name.text.push_str(&member.text);
                    name.span = name.span.through(member.span);
                }
            }
        }
        if allow_record
            && self.at(&TokenKind::LeftBrace)
            && (!stop_at_newline || !self.newline_before_current())
        {
            let record = self.tokens.get(self.position + 1).is_some_and(|token| {
                token.kind == TokenKind::RightBrace
                    || (Self::is_field_ident(&token.kind)
                        && self
                            .tokens
                            .get(self.position + 2)
                            .is_some_and(|next| next.kind == TokenKind::Colon))
                    || (matches!(token.kind, TokenKind::Ident(_))
                        && self.tokens.get(self.position + 2).is_some_and(|next| {
                            matches!(next.kind, TokenKind::Comma | TokenKind::RightBrace)
                        }))
            });
            return if record {
                self.record(name)
            } else {
                self.computation(name)
            };
        }
        let span = name.span;
        self.make(ExprKind::Name(name), span, 1)
    }

    fn arena_cyclic_expression(&mut self, module_name: Ident) -> Result<Expr, Diagnostic> {
        self.take();
        let cyclic_ident = self.ident()?;
        let head_span = module_name.span.through(cyclic_ident.span);
        self.enter()?;
        let res = (|| -> Result<Expr, Diagnostic> {
            let arena = self.term(false, true)?;
            let brace_start = self
                .expect(
                    &TokenKind::LeftBrace,
                    "'{' after the arena expression in 'Arena.cyclic'",
                )?
                .span;
            let outer = self.enter_delimited();
            let outer_entry = std::mem::replace(&mut self.in_entry_root, false);
            let inner_res: Result<_, Diagnostic> = (|| {
                if !self.eat(&TokenKind::Let) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedExpression,
                        "'Arena.cyclic' block requires at least one 'let <handle> = <node>' binding",
                        brace_start,
                    ));
                }
                let mut bindings = Vec::new();
                loop {
                    if self.at(&TokenKind::Rec) || self.at(&TokenKind::Mut) {
                        return Err(self.error_of(
                            DiagnosticKind::ExpectedExpression,
                            "'Arena.cyclic' bindings name immutable handles; write 'let <name> = <node>'",
                        ));
                    }
                    let ident = self.ident()?;
                    let annotation = if self.eat(&TokenKind::Colon) {
                        Some(self.type_expr()?)
                    } else {
                        None
                    };
                    self.expect(&TokenKind::Equal, "'=' in 'Arena.cyclic' binding")?;
                    let value = if self.newline_before_current() {
                        self.body_expression()?
                    } else {
                        self.expression_inner(0, true, true)?
                    };
                    self.binding_end(true)?;
                    bindings.push((ident, annotation, value));
                    if !self.eat(&TokenKind::Let) {
                        break;
                    }
                }
                let result = if self.at(&TokenKind::RightBrace) {
                    None
                } else {
                    let expr = self.expression_inner(0, true, false)?;
                    if self.eat(&TokenKind::Semicolon) {
                        let unit = self.make(ExprKind::Unit, self.current().span, 1)?;
                        let blk_span = expr.span.through(unit.span);
                        let blk_depth = expr.depth.max(unit.depth) + 1;
                        let discard = Binding {
                            name: Ident {
                                text: "_".into(),
                                span: expr.span,
                                provenance: Provenance::Generated,
                            },
                            pattern: None,
                            mutable: false,
                            using: false,
                            recursion: Recursion::None,
                            annotation: None,
                            value: expr,
                            else_branch: None,
                        };
                        Some(self.make(
                            ExprKind::Block {
                                bindings: vec![discard],
                                result: Box::new(unit),
                            },
                            blk_span,
                            blk_depth,
                        )?)
                    } else {
                        Some(expr)
                    }
                };
                let end = self
                    .expect(&TokenKind::RightBrace, "'}' after 'Arena.cyclic' block")?
                    .span;
                Ok((bindings, result, end))
            })();
            self.in_entry_root = outer_entry;
            self.leave_delimited(outer);
            let (bindings, result, end) = inner_res?;
            let mut depth = arena.depth;
            for (_, _, val) in &bindings {
                depth = depth.max(val.depth);
            }
            if let Some(res) = &result {
                depth = depth.max(res.depth);
            }
            self.make(
                ExprKind::ArenaCyclic(Box::new(ArenaCyclicExpr {
                    arena,
                    bindings,
                    result,
                })),
                head_span.through(end),
                depth + 1,
            )
        })();
        self.nesting -= 1;
        res
    }

    fn type_function_expression(&mut self) -> Result<Expr, Diagnostic> {
        let variable = self.type_variable()?;
        self.expect(
            &TokenKind::Dot,
            "'.' before a type-constrained function name",
        )?;
        let function = self.dot_member()?;
        let span = variable.span.through(function.span);
        self.make(
            ExprKind::TypeFunction(Box::new(variable), Box::new(function)),
            span,
            1,
        )
    }

    fn lambda(
        &mut self,
        name: Ident,
        arrow: Span,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        let outer = self.in_routine;
        let outer_entry = std::mem::replace(&mut self.in_entry_root, false);
        self.in_routine = false;
        let body = if self.implicit_computation_ahead(Some(self.column(self.current().span))) {
            self.body_expression()
        } else {
            self.expression_inner(0, true, stop_at_newline)
        };
        self.in_routine = outer;
        self.in_entry_root = outer_entry;
        let body = body?;
        self.record_legacy_lambda(&name, arrow, &body);
        let span = name.span.through(body.span);
        let depth = body.depth + 1;
        let (mut parameters, body) = match body {
            Expr {
                kind: ExprKind::Lambda(parameters, body),
                ..
            } if !matches!(
                body.kind,
                ExprKind::Match {
                    origin: MatchOrigin::MatchLambda,
                    ..
                }
            ) =>
            {
                (parameters, body)
            }
            body => (Vec::new(), Box::new(body)),
        };
        parameters.insert(0, (name, false));
        self.make(ExprKind::Lambda(parameters, body), span, depth)
    }

    fn literal(&mut self) -> Result<Expr, Diagnostic> {
        let token = self.take();
        let kind = match &token.kind {
            TokenKind::Integer(text) => {
                let (digits, suffix) = crate::numeric::literal_parts(text);
                if let Ok(value) = parse_u128_digits(digits) {
                    ExprKind::Integer(value, suffix.map(str::to_owned))
                } else if suffix.is_none() {
                    let normalized = if digits.starts_with("0x") || digits.starts_with("0b") {
                        digits.to_owned()
                    } else {
                        let trimmed = digits.trim_start_matches('0');
                        if trimmed.is_empty() {
                            "0".to_owned()
                        } else {
                            trimmed.to_owned()
                        }
                    };
                    ExprKind::WideInteger(normalized.into_boxed_str())
                } else {
                    let _ = integer(&token)?;
                    unreachable!("integer() fails for oversized suffixed literal")
                }
            }
            TokenKind::BigInteger(text) => ExprKind::BigInt(text.as_str().into()),
            TokenKind::Float(text) => {
                let (value, suffix) = crate::numeric::literal_parts(text);
                ExprKind::Float(value.to_owned(), suffix.map(str::to_owned))
            }
            TokenKind::String(text) => ExprKind::String(text.clone()),
            TokenKind::ByteString(bytes) => ExprKind::ByteString(bytes.clone()),
            TokenKind::ScalarString(scalars) => {
                let values = scalars
                    .iter()
                    .map(|scalar| ExprKind::Utf8Char(*scalar))
                    .collect();
                return self.literal_array(values, "utf8char", token.span);
            }
            TokenKind::Char(value) => ExprKind::Char(*value),
            TokenKind::Utf8Char(value) => ExprKind::Utf8Char(*value),
            _ => unreachable!("literal token checked"),
        };
        self.make(kind, token.span, 1)
    }

    /// The array of a `"text"B` or `u8"text"B` literal. An empty one is
    /// `{ let bytes: [byte] = []; bytes }` so that it keeps its element type.
    #[inline(never)]
    fn literal_array(
        &self,
        values: Vec<ExprKind>,
        element: &str,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let values: Vec<Expr> = values
            .into_iter()
            .map(|kind| Expr {
                kind,
                span,
                depth: 1,
            })
            .collect();
        if !values.is_empty() {
            return self.make(ExprKind::Array(values), span, 2);
        }
        let name = Ident {
            text: "$literal.bytes".into(),
            span,
            provenance: Provenance::Generated,
        };
        let annotation = TypeExpr {
            kind: TypeExprKind::Array(Box::new(TypeExpr {
                kind: TypeExprKind::Named(element.into()),
                span,
            })),
            span,
        };
        let binding = Binding {
            name: name.clone(),
            pattern: None,
            mutable: false,
            using: false,
            recursion: Recursion::None,
            annotation: Some(annotation),
            value: self.make(ExprKind::Array(Vec::new()), span, 1)?,
            else_branch: None,
        };
        let result = self.make(ExprKind::Name(name), span, 1)?;
        self.make(
            ExprKind::Block {
                bindings: vec![binding],
                result: Box::new(result),
            },
            span,
            3,
        )
    }

    /// Symbol prefixes. At the head of an expression the operand may be an application
    /// (`*f x` is `*(f x)`); a prefix argument (`f *r y`) takes only a `term`.
    fn prefix(
        &mut self,
        allow_record: bool,
        stop_at_newline: bool,
        term: bool,
    ) -> Result<Expr, Diagnostic> {
        let token = self.take();
        let mutable = token.kind == TokenKind::Ampersand && self.at(&TokenKind::Mut);
        let mut_span = mutable.then(|| self.take().span);
        let borrow = (token.kind == TokenKind::Ampersand).then_some(mutable);
        let outer_slice = std::mem::replace(&mut self.slice_context, borrow);
        let mut value = if term {
            self.term(allow_record, stop_at_newline)?
        } else {
            self.expression_inner(PREFIX, allow_record, stop_at_newline)?
        };
        self.slice_context = outer_slice;
        self.record_symbolic_prefix(&token, mut_span, term, &value);
        if let Some(mutable) = borrow {
            match &mut value.kind {
                ExprKind::Slice { mutable: slot, .. } => {
                    *slot = Some(mutable);
                    return Ok(Expr {
                        span: token.span.through(value.span),
                        ..value
                    });
                }
                ExprKind::MultiIndex { borrow: slot, .. } => {
                    *slot = Some(mutable);
                    return Ok(Expr {
                        span: token.span.through(value.span),
                        ..value
                    });
                }
                _ => {}
            }
        }
        let span = token.span.through(value.span);
        self.prefix_node(&token.kind, value, mutable, span)
    }

    /// The node of a prefix operator; kept out of the recursive `prefix` frame.
    #[inline(never)]
    fn prefix_node(
        &mut self,
        token: &TokenKind,
        value: Expr,
        mutable: bool,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let depth = value.depth + 1;
        let value = Box::new(value);
        let kind = match token {
            TokenKind::Ampersand => ExprKind::Borrow(value, mutable, Notation::Symbol),
            TokenKind::Star => ExprKind::Dereference(value, Notation::Symbol),
            // `**r` dereferences twice, as `* *r` does.
            TokenKind::DoubleStar => {
                let inner =
                    self.make(ExprKind::Dereference(value, Notation::Symbol), span, depth)?;
                ExprKind::Dereference(Box::new(inner), Notation::Symbol)
            }
            TokenKind::Minus => ExprKind::Unary(UnaryOp::Negate, value),
            TokenKind::Plus => ExprKind::Unary(UnaryOp::Plus, value),
            TokenKind::Bang => ExprKind::Unary(UnaryOp::Not, value),
            TokenKind::Tilde | TokenKind::TripleTilde => ExprKind::Unary(UnaryOp::BitNot, value),
            _ => unreachable!("prefix token checked"),
        };
        self.make(
            kind,
            span,
            depth + usize::from(*token == TokenKind::DoubleStar),
        )
    }

    /// `ref x`, `ref mut x`, and `deref r` take one `term`, in head and argument positions alike.
    fn keyword_prefix(
        &mut self,
        allow_record: bool,
        stop_at_newline: bool,
    ) -> Result<Expr, Diagnostic> {
        let token = self.take();
        let mutable = token.kind == TokenKind::Ref && self.eat(&TokenKind::Mut);
        let borrow = (token.kind == TokenKind::Ref).then_some(mutable);
        let outer_slice = std::mem::replace(&mut self.slice_context, borrow);
        let mut value = self.term(allow_record, stop_at_newline)?;
        self.slice_context = outer_slice;
        if self.space_argument(stop_at_newline) {
            let keyword = if token.kind == TokenKind::Ref {
                "ref"
            } else {
                "deref"
            };
            let text = &self.source[token.span.start..value.span.end];
            let form = if text.len() <= 60 && !text.contains(['\n', '\r']) {
                text.to_owned()
            } else {
                format!("{keyword} ...")
            };
            return Err(self.error_of(DiagnosticKind::PrefixKeywordOperand, format!(
                "'{keyword}' takes exactly one operand; write '({form})' when more arguments follow, or parenthesize an application operand"
            )));
        }
        let span = token.span.through(value.span);
        if let Some(mutable) = borrow {
            match &mut value.kind {
                ExprKind::Slice { mutable: slot, .. } => {
                    *slot = Some(mutable);
                    return Ok(Expr { span, ..value });
                }
                ExprKind::MultiIndex { borrow: slot, .. } => {
                    *slot = Some(mutable);
                    return Ok(Expr { span, ..value });
                }
                _ => {}
            }
        }
        let depth = value.depth + 1;
        let value = Box::new(value);
        let kind = if token.kind == TokenKind::Ref {
            ExprKind::Borrow(value, mutable, Notation::Keyword)
        } else {
            ExprKind::Dereference(value, Notation::Keyword)
        };
        self.make(kind, span, depth)
    }

    /// The operand of a prefix argument or keyword form: nested prefix forms, or one primary
    /// expression with its `.field`, `[index]`, and adjacent `(...)` suffixes.
    fn term(&mut self, allow_record: bool, stop_at_newline: bool) -> Result<Expr, Diagnostic> {
        let keyword = matches!(self.current().kind, TokenKind::Ref | TokenKind::Deref);
        if !keyword
            && !matches!(
                self.current().kind,
                TokenKind::Ampersand
                    | TokenKind::Star
                    | TokenKind::DoubleStar
                    | TokenKind::Minus
                    | TokenKind::Plus
                    | TokenKind::Bang
                    | TokenKind::Tilde
                    | TokenKind::TripleTilde
            )
        {
            // Ordinary arguments keep their previous parse and nesting accounting.
            return self.expression_inner(TERM, allow_record, stop_at_newline);
        }
        self.enter()?;
        let value = if keyword {
            self.keyword_prefix(allow_record, stop_at_newline)?
        } else {
            self.prefix(allow_record, stop_at_newline, true)?
        };
        self.nesting -= 1;
        Ok(value)
    }

    fn conditional(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.take().span;
        if self.eat(&TokenKind::Let) {
            return self.conditional_let(start);
        }
        let condition = Box::new(self.expression(0, false)?);
        let keyword = self.eat(&TokenKind::Then);
        let then_branch = Box::new(self.conditional_body(keyword)?);
        let else_branch = Box::new(self.conditional_else(keyword, start, then_branch.span)?);
        let span = start.through(else_branch.span);
        let depth = condition
            .depth
            .max(then_branch.depth)
            .max(else_branch.depth)
            + 1;
        self.make(
            ExprKind::If {
                condition,
                then_branch,
                else_branch,
            },
            span,
            depth,
        )
    }

    fn conditional_let(&mut self, start: Span) -> Result<Expr, Diagnostic> {
        let pattern = self.pattern(0)?;
        self.expect(&TokenKind::Equal, "'=' after the 'if let' pattern")?;
        let value = self.expression(0, false)?;
        let guard = if self.eat(&TokenKind::When) {
            Some(self.expression(0, false)?)
        } else {
            None
        };
        let keyword = self.eat(&TokenKind::Then);
        let then_branch = self.conditional_body(keyword)?;
        let else_opt = self.conditional_else_opt(keyword, start)?;
        let has_else = else_opt.is_some();
        let else_branch = match else_opt {
            Some(branch) => branch,
            None => self.make(ExprKind::Unit, then_branch.span, 1)?,
        };
        let span = start.through(else_branch.span);
        let depth = pattern
            .depth
            .max(value.depth)
            .max(guard.as_ref().map_or(0, |guard| guard.depth))
            .max(then_branch.depth)
            .max(else_branch.depth)
            + 1;
        self.make(
            ExprKind::IfLet(Box::new(IfLetExpr {
                pattern,
                value,
                guard,
                then_branch,
                else_branch,
                has_else,
            })),
            span,
            depth,
        )
    }

    fn conditional_body(&mut self, keyword: bool) -> Result<Expr, Diagnostic> {
        if keyword {
            self.body_expression()
        } else {
            self.block()
        }
    }

    fn conditional_else(
        &mut self,
        keyword: bool,
        start: Span,
        then_span: Span,
    ) -> Result<Expr, Diagnostic> {
        match self.conditional_else_opt(keyword, start)? {
            Some(branch) => Ok(branch),
            None => self.make(ExprKind::Unit, then_span, 1),
        }
    }

    fn conditional_else_opt(
        &mut self,
        keyword: bool,
        start: Span,
    ) -> Result<Option<Expr>, Diagnostic> {
        let has_else = (self.at(&TokenKind::Else) || self.at(&TokenKind::Elif))
            && (!keyword
                || !self.newline_before_current()
                || self.column(self.current().span) >= self.column(start));
        if !has_else {
            return Ok(None);
        }
        if self.at(&TokenKind::Else) {
            self.take();
        }
        if self.at(&TokenKind::Elif) || (self.at(&TokenKind::If) && !self.newline_before_current())
        {
            self.enter()?;
            let branch = self.conditional()?;
            self.nesting -= 1;
            Ok(Some(branch))
        } else {
            self.conditional_body(keyword).map(Some)
        }
    }
}

fn is_number_token(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Integer(_) | TokenKind::BigInteger(_) | TokenKind::Float(_)
    )
}

fn parse_u128_digits(text: &str) -> Result<u128, std::num::ParseIntError> {
    if let Some(digits) = text.strip_prefix("0x") {
        u128::from_str_radix(digits, 16)
    } else if let Some(digits) = text.strip_prefix("0b") {
        u128::from_str_radix(digits, 2)
    } else {
        text.parse()
    }
}

fn integer(token: &Token) -> Result<u128, Diagnostic> {
    let TokenKind::Integer(text) = &token.kind else {
        unreachable!("integer() is only called for integer tokens")
    };
    let (text, _) = crate::numeric::literal_parts(text);
    parse_u128_digits(text).map_err(|_| {
        Diagnostic::of(
            DiagnosticKind::IntegerLiteralTooLarge,
            "integer literal is too large",
            token.span,
        )
    })
}

/// What a binary operator token builds: an ordinary binary expression, or a
/// composition (`>>` is forward and `<<` backward) that the parser expands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Operator {
    Binary(BinaryOp),
    Compose(bool),
    /// `|?>` (A57).
    OptionalPipe,
}

/// The generated name that a pipeline stage binds for `$` (A57). No source identifier spells it.
pub(crate) const PIPE_TOPIC: &str = "$";

/// The precedence of the `as` cast, of prefix operators' operands, of
/// application by juxtaposition, and of a prefix argument's operand (a term).
const CAST: u8 = 14;
const PREFIX: u8 = 15;
const APPLICATION: u8 = 16;
const TERM: u8 = 17;

fn binary(token: &TokenKind) -> Option<(Operator, u8)> {
    use BinaryOp as B;
    use TokenKind as T;
    let (operator, precedence) = match token {
        T::PipeForward => (B::Pipe, 1),
        T::PipeQuestion => return Some((Operator::OptionalPipe, 1)),
        T::DoubleGreater => return Some((Operator::Compose(true), 2)),
        T::DoubleLess => return Some((Operator::Compose(false), 2)),
        T::OrOr => (B::Or, 3),
        T::AndAnd => (B::And, 4),
        T::Pipe | T::TriplePipe => (B::BitOr, 5),
        T::Caret | T::TripleCaret => (B::BitXor, 6),
        T::Ampersand | T::TripleAmpersand => (B::BitAnd, 7),
        T::EqualEqual => (B::Equal, 8),
        T::BangEqual => (B::NotEqual, 8),
        T::Less => (B::Less, 9),
        T::LessEqual => (B::LessEqual, 9),
        T::Greater => (B::Greater, 9),
        T::GreaterEqual => (B::GreaterEqual, 9),
        T::TripleLess => (B::ShiftLeft, 10),
        T::TripleGreater => (B::ShiftRight, 10),
        T::Plus => (B::Add, 11),
        T::Minus => (B::Subtract, 11),
        T::Star => (B::Multiply, 12),
        T::Slash => (B::Divide, 12),
        T::Percent => (B::Remainder, 12),
        T::DoubleStar => (B::Power, 13),
        _ => return None,
    };
    Some((Operator::Binary(operator), precedence))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verification of Copilot review 3 of #102 (A24): a speculative read copies none of the
    /// records that grow with the source (`Parser::probe`). The type test scan reads the type of
    /// every annotation before the source's last `:?` on a probe, and a copy of the whole parser
    /// copied every `dyn` type parsed so far, so a source with many annotated patterns, many
    /// `dyn` types and a type test at its end parsed in quadratic time. By hand: each of the 40
    /// Each `own` before a type is probed once by `own_type_ahead` (41); the 80 probes that
    /// `type_test_ahead` previously ran on each arm's annotations were removed (GA80, GC27).
    /// At the 40th arm, 79 `dyn` types and the noncanonical `&i64` are already parsed.
    /// The parse itself is unchanged: 80 `dyn` types and a type test.
    #[test]
    fn probes_carry_no_records() {
        let mut source = String::from("def small :: &i64 -> i64 = \\r -> deref r\n\n");
        for index in 0..40 {
            source.push_str(&format!(
                "def f{index} :: own (i64 * dyn Format) -> i64 = \\t ->\n    match t with\n    | (x: i64, d: dyn Format) -> x\n\n"
            ));
        }
        source.push_str(
            "def last :: own (i64 | bool) -> i64 = \\v ->\n    match v with\n    | :? i64 as n -> n\n    | _ -> 0\n",
        );
        PROBES.with(|probes| probes.set((0, 0)));
        let program = parse_with_source(&source, 0, Edition::E2026).unwrap();
        let (made, carried) = PROBES.with(std::cell::Cell::get);
        assert_eq!(program.dyn_types.len(), 80);
        assert_eq!(program.noncanonical.len(), 1);
        assert!(program.uses_anonymous_unions);
        assert_eq!(made, 41);
        assert_eq!(carried, 0);
    }

    #[test]
    fn nested_active_pattern_match_uses_bounded_probes() {
        for form in [
            ("Divisible (1 * (match k with | ", " -> 2 | _ -> 3))"),
            ("Divisible (Divisible (match k with | ", " -> 2 | _ -> 3))"),
        ] {
            let mut pat = String::from("1");
            for _ in 0..20 {
                pat = format!("{}{pat}{}", form.0, form.1);
            }
            let source = format!(
                "def (|Divisible|_|) :: i64 -> i64 -> bool = \\d n -> n % d == 0\ndef f :: i64 -> i64 = \\k ->\n    match k with\n    | {pat} -> 1\n    | _ -> 0\n"
            );
            PROBES.with(|probes| probes.set((0, 0)));
            SPECULATIVE_EXPR_PARSES.with(|count| count.set(0));
            parse_with_source(&source, 0, Edition::E2026).unwrap();
            let (made, carried) = PROBES.with(std::cell::Cell::get);
            let parses = SPECULATIVE_EXPR_PARSES.with(std::cell::Cell::get);
            assert!(made <= 20 * 20, "probes={made} for {:?}", form.0);
            assert!(
                parses > 0 && parses <= 20 * 20,
                "speculative parses={parses} for {:?}",
                form.0
            );
            assert_eq!(carried, 0);
        }
    }

    #[test]
    fn keeps_following_statements_in_a_multiline_else_block() {
        let program = parse("def choose :: unit\nfn choose =\n    if true then ()\n    else\n        if false then ()\n        ()").unwrap();
        let ExprKind::Block { result, .. } = &program.functions[0].body.kind else {
            panic!("function layout block")
        };
        let ExprKind::If { else_branch, .. } = &result.kind else {
            panic!("outer conditional")
        };
        let ExprKind::Block { bindings, result } = &else_branch.kind else {
            panic!("multiline else is a block")
        };
        assert_eq!(bindings.len(), 1);
        assert!(matches!(result.kind, ExprKind::Unit));
    }

    #[test]
    fn parses_only_borrowed_partial_array_slices() {
        for prefix in ["&", "ref ", "&mut ", "ref mut "] {
            for range in ["1..=3", "1..", "..3", "1 + 2..=3 + 4"] {
                // A22: `&` is a 2026 spelling.
                let program =
                    parse_with_source(&format!("{prefix}values[{range}]"), 0, Edition::E2026)
                        .unwrap();
                let debug = format!("{program:?}");
                assert!(debug.contains("Slice"));
                assert!(!debug.contains("Borrow("));
                // C08: the borrow's kind decides the slice's.
                assert_eq!(
                    debug.contains("mutable: Some(true)"),
                    prefix.contains("mut")
                );
            }
        }
        for source in [
            "values[0..1]",
            "values[..1]",
            "values[1..]",
            "&values[..]",
            "ref mut values[..]",
            "&mut values[..]",
            "ref identity(values[0..1])",
        ] {
            assert_eq!(parse(source).unwrap_err().code, "E0002", "{source}");
        }
        parse("values[1 + 2]").unwrap();
    }

    #[test]
    fn distinguishes_record_updates_from_blocks_and_matches() {
        for source in [
            "{ value with x = 1; y: 2, }",
            "{ (match flag with | true -> left | false -> right) with x = 1 }",
            "def update :: R -> R\nfn update value = { value with x = 1 }",
        ] {
            let program = parse(source).unwrap();
            assert!(format!("{program:?}").contains("RecordUpdate"), "{source}");
        }
        for source in [
            "{ match value with | { x = field } -> field }",
            "{ (); let value = 1; value }",
            "{ let value = 1; value }",
        ] {
            let program = parse(source).unwrap();
            assert!(!format!("{program:?}").contains("RecordUpdate"), "{source}");
        }
        assert!(parse("{ value with }").is_err());
        assert!(parse("{ value with x = }").is_err());
        assert!(parse("{ value with 1 }").is_err());
        // C15: shorthand field punning `{ value with x }` is a RecordUpdate with `shorthand: true`.
        let punned = parse("{ value with x }").unwrap();
        assert!(
            format!("{punned:?}").contains("RecordUpdate")
                && format!("{punned:?}").contains("shorthand: true"),
            "{punned:?}"
        );
    }

    #[test]
    fn parses_transparent_type_alias_declarations() {
        let program =
            parse("type Meters = f64\nprivate type Pair2<'a> = Pair<'a, 'a>\n42").unwrap();
        assert_eq!(program.type_aliases.len(), 2);
        assert_eq!(program.type_aliases[0].name.text, "Meters");
        assert_eq!(program.type_aliases[1].visibility, Visibility::Private);
        assert_eq!(program.type_aliases[1].parameters[0].text, "a");
        assert!(matches!(
            program.type_aliases[1].target.kind,
            TypeExprKind::Apply(..)
        ));
        assert!(program.entry.is_some());
        assert!(parse("let type = 1\ntype").is_err());
        assert!(parse("type Empty<> = i64").is_err());
        assert!(parse("type Bad =").is_err());
    }

    #[test]
    fn parses_application_syntax() {
        let source = "
            record Pair { x: i64, y: f64, }
            fn choose(flag: bool, f: fn(i64) -> i64) -> i64 {
                let xs: [i64] = [10, 20];
                if flag { xs[0] |> f } else { Pair { x: 3, y: 2.0 }.x }
            }";
        let program = parse(source).unwrap();
        assert_eq!(program.records.len(), 1);
        assert_eq!(program.functions[0].parameters.len(), 2);
    }

    #[test]
    fn accepts_optional_else_but_requires_parameter_types() {
        assert!(parse("fn f() -> i64 { if true { 1 } }").is_ok());
        assert!(parse("fn f(x) -> i64 { x }").is_err());
    }

    #[test]
    fn bounds_recursive_and_flat_expression_depth() {
        let nested = format!(
            "fn f() -> i64 {{ {}1{} }}",
            "(".repeat(200),
            ")".repeat(200)
        );
        assert!(parse(&nested).is_err());
        let flat = format!("fn f() -> i64 {{ {}1 }}", "1 + ".repeat(200));
        assert!(parse(&flat).is_err());
        let chain = format!(
            "fn f() -> i64 {{ {} {{ 1 }} }}",
            "if true { 0 } else ".repeat(200)
        );
        assert!(parse(&chain).is_err());
        for (prefix, suffix) in [
            ("Module.f(", ")"),
            ("values[", "]"),
            ("R { x: ", "}"),
            ("Module.R { x: ", "}"),
            ("[", "]"),
            ("[|", "|]"),
            ("new [i64](1, i -> ", ")"),
            ("new [|i64|](1, i -> ", ")"),
            ("{ value with x = ", " }"),
            ("- ", ""),
        ] {
            let source = format!(
                "fn f() -> i64 {{ {}0{} }}",
                prefix.repeat(200),
                suffix.repeat(200)
            );
            assert!(parse(&source).is_err(), "{prefix}");
        }
    }

    #[test]
    fn honors_exact_expression_and_parenthesis_depth_limits() {
        for extra in [0, 1] {
            let depth = MAX_NESTING - 2 + extra;
            let flat = format!("fn f() -> i64 {{ {}1 }}", "1 + ".repeat(depth));
            let nested = format!(
                "fn f() -> i64 {{ {}1{} }}",
                "(".repeat(depth),
                ")".repeat(depth)
            );
            assert_eq!(parse(&flat).is_ok(), extra == 0, "flat depth {depth}");
            assert_eq!(parse(&nested).is_ok(), extra == 0, "nested depth {depth}");
        }
    }

    #[test]
    fn for_range_inside_parentheses_in_brackets_parses() {
        for snippet in [
            "let xs = [10, 20, 30, 40, 50]\nxs[({ let mut a = 0; for i in 0 ..= 1 do { a = a + i; () }; a })]\n",
            "let xs = [10, 20, 30]\nxs[{ let mut a = 0; for i in 0 ..< 2 do a = a + i; a }]\n",
            "let xs = [10, 20, 30]\nlet id = \\n -> n\nxs[id (if true then { for _ in 0 ..= 1 do (); 1 } else 0)]\n",
            "let xs = [10, 20, 30]\nxs[(\\( ) -> { for _ in 0 ..= 1 do (); 0 }) ()]\n",
            "let xs = [10, 20, 30]\nxs[[{ for _ in 0 ..= 1 do (); 0 }][0]]\n",
            "let xs = [10, 20, 30]\nlet s = $\"{for _ in 0 ..= 1 do ()}\"\nxs[s.length * 0]\n",
            "let xs = [10, 20, 30]\nxs[$\"{for _ in 0 ..= 1 do ()}\".length * 0]\n",
            "record R { n: i64 }\nlet xs = [10, 20, 30]\nxs[(R { n: { for _ in 0 ..= 1 do (); 1 } }).n]\n",
            "let xs = [10, 20, 30]\nxs[try { for _ in 0 ..= 1 do (); 1 } with | _ -> 0]\n",
        ] {
            assert!(parse(snippet).is_ok(), "failed to parse:\n{snippet}");
        }
        // Undelimited `if` inside brackets still stops before `..` so `ref xs[if c then 1 else 2..3]` stays a slice.
        let slice_if =
            parse("let c = true\nlet xs = [1, 2, 3, 4]\nref xs[if c then 1 else 2..3]\n").unwrap();
        let entry = slice_if.entry.expect("top-level expr");
        let result = match &entry.kind {
            ExprKind::Block { result, .. } => result.as_ref(),
            _ => &entry,
        };
        assert!(
            matches!(result.kind, ExprKind::Slice { .. }),
            "expected Slice, got {:?}",
            result.kind
        );
    }
}
