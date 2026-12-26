//! Compile-time exhaustiveness and usefulness of `match` arms.
//!
//! `pattern_alternatives` records a `CoveragePat` for every arm of an explicit
//! match or function guard from the same resolution that it lowers, so this
//! module never resolves case or recognizer names again. `check_coverage` runs
//! once inference has finished, so literal keys use final types and rounding.
//! The search follows Maranget's pattern matrices. It keeps its pending work in
//! a list instead of recursing per column, so wide patterns cannot exhaust the
//! compiler stack, and a work budget bounds pathological matrices.

use std::rc::Rc;

use super::control::MAX_PATTERN_ALTERNATIVES;
use super::*;

/// Row visits that the matrix search may spend on one match.
const MAX_WORK: usize = 1 << 24;

/// The declaration names of a type as source code in `module` writes them, for a type test that a
/// witness names (Copilot review round 5): each declaration as `Names::type_spelling_in` and
/// `Names::class_spelling_in` spell it. A declaration that no name in sight names keeps its
/// `Type::display` text and sets `unnamed`.
struct Scoped<'n, 't> {
    names: &'n Names,
    types: &'n TypeContext<'t>,
    module: &'n str,
    unnamed: std::cell::Cell<bool>,
}

impl Scoped<'_, '_> {
    fn spelled(&self, spelling: Option<String>, fallback: &str) -> String {
        spelling.unwrap_or_else(|| {
            self.unnamed.set(true);
            type_display(fallback)
        })
    }
}

impl DeclarationNames for Scoped<'_, '_> {
    fn record_name(&self, id: usize) -> &str {
        self.types.record_name(id)
    }

    fn union_name(&self, id: usize) -> &str {
        self.types.union_name(id)
    }

    fn record_display(&self, id: usize) -> String {
        let qualified = self.types.record_name(id);
        self.spelled(
            self.names.type_spelling_in(self.module, qualified),
            qualified,
        )
    }

    fn union_display(&self, id: usize) -> String {
        let qualified = self.types.union_name(id);
        self.spelled(
            self.names.type_spelling_in(self.module, qualified),
            qualified,
        )
    }

    fn handle_display(&self, qualified: &str) -> String {
        self.spelled(
            self.names.type_spelling_in(self.module, qualified),
            qualified,
        )
    }

    fn class_display(&self, key: &str) -> String {
        self.spelled(self.names.class_spelling_in(self.module, key), key)
    }
}

/// The values that one pattern covers.
#[derive(Clone, Debug)]
pub(super) enum CoveragePat {
    Wildcard,
    Constructor(Constructor, Vec<CoveragePat>),
    Or(Box<CoveragePat>, Box<CoveragePat>),
    And(Box<CoveragePat>, Box<CoveragePat>),
    /// A literal typed against the matched value. Its key is built after
    /// inference finishes, when its type and rounding are final.
    Literal(Box<TypedExpr>),
    /// A total recognizer covers every value only with an irrefutable payload
    /// pattern: the payload's domain cannot be mapped back to the input's.
    Total(Option<Box<CoveragePat>>),
    ActiveCase {
        function: usize,
        index: usize,
        count: usize,
    },
    /// Values the checker cannot describe, such as those a partial recognizer
    /// accepts. They never count as covered, and they never make an arm
    /// unreachable.
    Opaque,
}

impl CoveragePat {
    /// A list literal pattern is nested `Cons` cells that end in `Nil`. A list
    /// longer than any nesting-bounded pattern stays opaque, which is sound for
    /// both checks and keeps every normalized pattern shallow.
    pub(super) fn list(elements: Vec<Self>) -> Self {
        if elements.len() > MAX_NESTING {
            return Self::Opaque;
        }
        elements.into_iter().rev().fold(
            Self::Constructor(Constructor::ListNil, Vec::new()),
            |tail, head| Self::Constructor(Constructor::ListCons, vec![head, tail]),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Constructor {
    Bool(bool),
    Unit,
    Union {
        union_id: usize,
        case_id: usize,
    },
    Tuple(usize),
    Record {
        record_id: usize,
        field_count: usize,
    },
    /// An array of exactly this length; arrays have infinitely many lengths.
    ArrayLen(usize),
    /// An array of length `>= min_len` (`min_len >= prefix + suffix`), testing its first `prefix`
    /// and last `suffix` elements (`arity = prefix + suffix`, A44).
    ArrayAtLeast {
        prefix: usize,
        suffix: usize,
        min_len: usize,
    },
    ListNil,
    ListCons,
    /// An integer, floating-point, or string literal of an infinite domain.
    Literal(LiteralKey),
}

/// Literal values compare by code units, or by canonical numeric text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LiteralKey {
    Number { ty: Type, bits: String },
    Text(StringLiteral),
    Bytes(Box<[u8]>),
}

/// Candidate for the unchanged-local infinite-loop warning on `while let` (B17).
pub(super) struct UnchangedWhileLet {
    pub(super) name: String,
    pub(super) span: Span,
    pub(super) local_id: usize,
    pub(super) local_ty: Type,
    pub(super) direct_local_use: bool,
    pub(super) mutated: BTreeSet<usize>,
    pub(super) borrow_operands: Vec<(usize, Type)>,
    pub(super) exclusive_bindings: Vec<usize>,
    pub(super) guard_locals: Option<BTreeSet<usize>>,
}

/// The arms of one explicit match or function guard.
pub(super) struct MatchCoverage {
    pub(super) span: Span,
    pub(super) origin: MatchOrigin,
    /// The type of the matched value as the match saw it, resolved when the coverage is checked.
    /// A witness of an anonymous union names its member by this type (D7, A24): every anonymous
    /// union of n members shares one declaration, so the case alone does not tell the member.
    pub(super) scrutinee: Type,
    pub(super) arms: Vec<CoverageArm>,
    /// The end of the last arm of an explicit `match ... with`, where one more arm can be
    /// written; `None` for a function guard. The span of a parenthesized match includes the
    /// parentheses, so it does not end there.
    pub(super) append_at: Option<usize>,
    /// B17: local condition of `while let` that may never change across iterations.
    pub(super) unchanged_while_let: Option<UnchangedWhileLet>,
}

pub(super) struct CoverageArm {
    pub(super) pattern: CoveragePat,
    /// A guarded arm may be unreachable, but it never covers values.
    pub(super) guarded: bool,
    pub(super) span: Span,
}

/// A normalized pattern: OR, AND, literals, and recognizers are resolved.
enum Node {
    Wild,
    Ctor(Constructor, Vec<Pat>),
}

type Pat = Rc<Node>;

/// One matrix row or query vector, as a persistent list of column patterns.
struct Cell {
    head: Pat,
    tail: Row,
    /// Constructor columns in this cell and its tail; a row without any
    /// covers every remaining value.
    concrete: usize,
}

type Row = Option<Rc<Cell>>;

impl Drop for Cell {
    fn drop(&mut self) {
        let mut tail = self.tail.take();
        while let Some(cell) = tail {
            tail = match Rc::try_unwrap(cell) {
                Ok(mut cell) => cell.tail.take(),
                Err(_) => None,
            };
        }
    }
}

/// The pattern that covers exactly the values a witness stands for.
fn witness_pattern(witness: &Witness) -> Pat {
    match witness {
        Witness::Wild => Rc::new(Node::Wild),
        Witness::Ctor(constructor, arguments) => Rc::new(Node::Ctor(
            constructor.clone(),
            arguments.iter().map(witness_pattern).collect(),
        )),
    }
}

fn push(head: Pat, tail: Row) -> Row {
    let concrete = usize::from(matches!(*head, Node::Ctor(..))) + concrete(&tail);
    Some(Rc::new(Cell {
        head,
        tail,
        concrete,
    }))
}

fn concrete(row: &Row) -> usize {
    row.as_ref().map_or(0, |cell| cell.concrete)
}

#[derive(Clone, Copy)]
enum Mode {
    /// A previous unguarded arm: values it may not cover count as uncovered.
    Row,
    /// The arm under test: values it may match count as matched.
    Query,
}

#[derive(Clone)]
enum Witness {
    Wild,
    Ctor(Constructor, Vec<Witness>),
}

enum Step {
    /// The next `arity` witnesses are the arguments of this constructor.
    Apply(Constructor, usize),
    /// A column that no row decides.
    Head(Witness),
}

struct Task {
    rows: Vec<Row>,
    query: Row,
    trace: Option<usize>,
}

enum Signature {
    Complete(Vec<Constructor>),
    Missing(Witness),
}

enum Literal {
    Constructor(Constructor),
    /// A NaN literal equals no value.
    Never,
}

struct Search<'c, 'a> {
    checker: &'c Checker<'a>,
    span: Span,
    wild: Pat,
    work: usize,
    /// Witness steps; each task refers to its latest step.
    steps: Vec<(Step, Option<usize>)>,
    distinct: usize,
}

impl Checker<'_> {
    /// Rejects the first non-exhaustive match with `E1021` and returns a
    /// `W1003` warning for each arm that previous unguarded arms cover.
    pub(super) fn check_coverage(&mut self) -> Result<Vec<Diagnostic>, Diagnostic> {
        let matches = std::mem::take(&mut self.coverage);
        let mut warnings = Vec::new();
        for coverage in &matches {
            let mut search = Search {
                checker: self,
                span: coverage.span,
                wild: Rc::new(Node::Wild),
                work: 0,
                steps: Vec::new(),
                distinct: 0,
            };
            let mut rows: Vec<Row> = Vec::new();
            let mut irrefutable_while_let = false;
            for arm in &coverage.arms {
                let queries = search.normalize(&arm.pattern, Mode::Query)?;
                // A pattern that matches no value by itself is not covered by
                // previous arms, so it is not reported as unreachable.
                let mut useful = queries.is_empty();
                for query in queries {
                    if search
                        .run(rows.clone(), push(query, None), false)?
                        .is_some()
                    {
                        useful = true;
                        break;
                    }
                }
                if !useful && coverage.origin.binding_place_name().is_none() {
                    let diagnostic = match coverage.origin {
                        MatchOrigin::IfLet => Diagnostic::of(
                            DiagnosticKind::UnreachableMatchArm,
                            "irrefutable 'if let' pattern; the 'else' branch is unreachable",
                            arm.span,
                        )
                        .with_help("bind the pattern directly with 'let <pattern> = ...'"),
                        MatchOrigin::LetElse => Diagnostic::of(
                            DiagnosticKind::UnreachableMatchArm,
                            "irrefutable 'let ... else' pattern; the 'else' branch is unreachable",
                            arm.span,
                        )
                        .with_help("bind the pattern directly with 'let <pattern> = ...'"),
                        MatchOrigin::WhileLet => {
                            irrefutable_while_let = true;
                            Diagnostic::of(
                                DiagnosticKind::UnreachableMatchArm,
                                "irrefutable 'while let' pattern; the loop exit condition is unreachable",
                                arm.span,
                            )
                            .with_help(
                                "use 'while true do let <pattern> = ...' if an infinite loop is intended",
                            )
                        }
                        _ => Diagnostic::of(
                            DiagnosticKind::UnreachableMatchArm,
                            "unreachable match arm; previous patterns already cover this arm",
                            arm.span,
                        ),
                    };
                    warnings.push(diagnostic);
                }
                if !arm.guarded {
                    for pattern in search.normalize(&arm.pattern, Mode::Row)? {
                        rows.push(push(pattern, None));
                    }
                }
            }
            if !irrefutable_while_let && let Some(info) = &coverage.unchanged_while_let {
                let mut mutated = info.mutated.clone();
                for (root, ty) in &info.borrow_operands {
                    if matches!(self.inference.resolve(ty), Type::Reference(_, true)) {
                        mutated.insert(*root);
                    }
                }
                if info.direct_local_use
                    && matches!(
                        self.inference.resolve(&info.local_ty),
                        Type::Reference(_, true)
                    )
                {
                    mutated.insert(info.local_id);
                }
                if info
                    .exclusive_bindings
                    .iter()
                    .any(|id| mutated.contains(id))
                {
                    mutated.insert(info.local_id);
                }
                let guard_changes = info
                    .guard_locals
                    .as_ref()
                    .is_some_and(|locals| !locals.is_disjoint(&mutated));
                if !mutated.contains(&info.local_id) && !guard_changes {
                    warnings.push(
                        Diagnostic::of(
                            DiagnosticKind::UnreachableMatchArm,
                            format!(
                                "'while let' condition '{}' is never updated in the loop body; this loop will not terminate once entered",
                                info.name
                            ),
                            info.span,
                        )
                        .with_help(
                            "update the variable inside the loop, add 'break', or use 'if let' to match once",
                        ),
                    );
                }
            }
            let wild = search.wild.clone();
            if let Some(witness) = search.run(rows.clone(), push(wild, None), true)? {
                let scrutinee = Some(self.inference.resolve(&coverage.scrutinee));
                let missing = self.witness(&witness, scrutinee.as_ref(), coverage.span);
                if let Some(place) = coverage.origin.binding_place_name() {
                    let span = coverage.arms.first().map_or(coverage.span, |arm| arm.span);
                    let message = format!("pattern in {place} is refutable; missing: {missing}");
                    let help = match coverage.origin {
                        MatchOrigin::LambdaDestructuring => {
                            "use function guards ('\\x -> | <pattern> -> ... | _ -> ...') or 'match' inside the body".to_owned()
                        }
                        MatchOrigin::ForDestructuring => {
                            "bind the element with a name and 'match' on it in the loop body"
                                .to_owned()
                        }
                        MatchOrigin::LetDestructuring => {
                            format!("use 'match' to handle '{missing}'")
                        }
                        _ => "bind the value with a name and 'match' on it".to_owned(),
                    };
                    if coverage.origin == MatchOrigin::LetDestructuring || self.read_conventions {
                        return Err(Diagnostic::of(
                            DiagnosticKind::RefutableBindingPattern,
                            message,
                            span,
                        )
                        .with_help(help));
                    }
                    warnings.push(
                        Diagnostic::of(
                            DiagnosticKind::RefutableBindingPatternWarning,
                            message,
                            span,
                        )
                        .with_help(help),
                    );
                    continue;
                }
                let mut error = Diagnostic::of(
                    DiagnosticKind::NonExhaustiveMatch,
                    format!("match is not exhaustive; missing: {missing}"),
                    coverage.span,
                )
                .with_help(format!(
                    "add an arm for '{missing}', or end the match with a wildcard arm '| _ -> ...'"
                ));
                // The arm has no indentation: the checker does not have the text of the source.
                if let Some(end) = coverage.append_at
                    && let Some(arms) =
                        self.missing_arms(&mut search, rows, witness, scrutinee.as_ref())
                {
                    let end = Span {
                        start: end,
                        end,
                        ..coverage.span
                    };
                    let title = if arms.len() == 1 {
                        format!("Add the arm '{}'", arms[0])
                    } else {
                        format!("Add the arms '{}'", arms.join(" "))
                    };
                    let text: String = arms.iter().map(|arm| format!(" {arm}")).collect();
                    error = error.fix(title, Applicability::Maybe, vec![Edit { span: end, text }]);
                }
                return Err(error);
            }
        }
        Ok(warnings)
    }

    /// The arms `| <pattern> -> unreachable ()` that make the match exhaustive, starting with
    /// `witness` and adding the next witness until none is left: at most `MAX_ADDED_ARMS`, and
    /// only patterns that an arm accepts as written. `None` when there are more, when one is not
    /// writable, or when the search reaches its limit.
    #[cold]
    #[inline(never)]
    fn missing_arms(
        &self,
        search: &mut Search<'_, '_>,
        mut rows: Vec<Row>,
        witness: Witness,
        scrutinee: Option<&Type>,
    ) -> Option<Vec<String>> {
        const MAX_ADDED_ARMS: usize = 8;
        let mut arms = Vec::new();
        let mut next = Some(witness);
        while let Some(witness) = next {
            if arms.len() == MAX_ADDED_ARMS || !self.writable(&witness, scrutinee) {
                return None;
            }
            arms.push(format!(
                "| {} -> unreachable ()",
                self.witness(&witness, scrutinee, search.span)
            ));
            rows.push(push(witness_pattern(&witness), None));
            let wild = search.wild.clone();
            next = search.run(rows.clone(), push(wild, None), true).ok()?;
        }
        Some(arms)
    }

    /// Whether a witness is printed as a pattern that an arm accepts as written: wildcards,
    /// booleans, `()`, union cases, type tests whose member type is known, and tuples of those.
    /// `ty` is the type of the value that the witness stands for, when it is known.
    fn writable(&self, witness: &Witness, ty: Option<&Type>) -> bool {
        match witness {
            Witness::Wild => true,
            Witness::Ctor(Constructor::Bool(_) | Constructor::Unit, _) => true,
            Witness::Ctor(constructor @ Constructor::Union { union_id, case_id }, arguments) => {
                if self.names.is_anonymous_union(*union_id) {
                    // `:? _` is not a pattern: without the member type there is nothing to write,
                    // nor with a declaration that no name in sight names here.
                    return self
                        .type_test_text(*union_id, *case_id, ty)
                        .is_some_and(|(_, named)| named);
                }
                let types = self.witness_types(constructor, ty, arguments.len());
                arguments
                    .iter()
                    .zip(&types)
                    .all(|(argument, ty)| self.writable(argument, ty.as_ref()))
            }
            Witness::Ctor(constructor @ Constructor::Tuple(_), arguments) => {
                let types = self.witness_types(constructor, ty, arguments.len());
                arguments
                    .iter()
                    .zip(&types)
                    .all(|(argument, ty)| self.writable(argument, ty.as_ref()))
            }
            Witness::Ctor(
                Constructor::Record { .. }
                | Constructor::ArrayLen(_)
                | Constructor::ArrayAtLeast { .. }
                | Constructor::ListNil
                | Constructor::ListCons
                | Constructor::Literal(_),
                _,
            ) => false,
        }
    }

    /// `:? T` for the member that a witness case of the anonymous union `union_id` stands for, and
    /// whether `T` names its declarations as this match's module does, so that an arm may write
    /// it. Each record, union, extern type and class is written as `Type::display` writes it when
    /// that names it here, else by its full name (`std::Maybe` where the module declares a
    /// `Maybe`), in type arguments and in anonymous unions inside the member too; when one has no
    /// such name, the text is the one of `Type::display` and the flag is false (Copilot review
    /// round 5). `None` when the member is not known (D7).
    fn type_test_text(
        &self,
        union_id: usize,
        case_id: usize,
        ty: Option<&Type>,
    ) -> Option<(String, bool)> {
        let member = self.tested_member(union_id, case_id, ty)?;
        let scoped = Scoped {
            names: self.names,
            types: &self.types,
            module: self.module,
            unnamed: std::cell::Cell::new(false),
        };
        let text = anonymous_union::type_test_text(Some(&member), &scoped)?;
        if scoped.unnamed.get() {
            let text = anonymous_union::type_test_text(Some(&member), &self.types)?;
            return Some((text, false));
        }
        Some((text, true))
    }

    /// The member that a witness case of the anonymous union `union_id` stands for, from the type
    /// of the matched value (D7). `None` when that type is not known to be this union.
    fn tested_member(&self, union_id: usize, case_id: usize, ty: Option<&Type>) -> Option<Type> {
        match ty.map(Self::matched_type) {
            Some(Type::Union(id, members)) if id == union_id => members.get(case_id).cloned(),
            _ => None,
        }
    }

    /// The type that patterns see for a value of type `ty`: references are dereferenced, as
    /// `pattern_alternatives` does before it matches cases, tuples and the other constructors.
    fn matched_type(ty: &Type) -> Type {
        let mut ty = ty.clone();
        while let Some(inner) = ty.dereferenced() {
            ty = inner;
        }
        ty
    }

    /// The types of the `count` arguments of a witness constructor, for a value of type `ty`
    /// (resolved); `None` for an argument whose type is not known.
    fn witness_types(
        &self,
        constructor: &Constructor,
        ty: Option<&Type>,
        count: usize,
    ) -> Vec<Option<Type>> {
        let ty = ty.map(Self::matched_type);
        let types: Option<Vec<Type>> = match (constructor, &ty) {
            (Constructor::Union { union_id, case_id }, Some(Type::Union(id, args)))
                if id == union_id =>
            {
                self.types
                    .union_payload(*id, args, *case_id)
                    .map(|payload| vec![self.inference.resolve(&payload)])
            }
            (Constructor::Tuple(_), Some(Type::Tuple(elements))) => Some(elements.clone()),
            (Constructor::Record { record_id, .. }, Some(Type::Record(id, args)))
                if id == record_id =>
            {
                Some(
                    self.types
                        .record_fields(*id, args)
                        .iter()
                        .map(|field| self.inference.resolve(field))
                        .collect(),
                )
            }
            (
                Constructor::ArrayLen(_) | Constructor::ArrayAtLeast { .. },
                Some(Type::Array(element) | Type::FixedArray(element, _)),
            ) => Some(vec![(**element).clone(); count]),
            (Constructor::ListCons, Some(list @ Type::List(element))) => {
                Some(vec![(**element).clone(), list.clone()])
            }
            _ => None,
        };
        match types {
            Some(types) if types.len() == count => types.into_iter().map(Some).collect(),
            _ => vec![None; count],
        }
    }

    /// The text of a witness, for a value of type `ty` when it is known. A case of an anonymous
    /// union reads as the type test of its member, `:? T`, or `:? _` when the member type is not
    /// known (D7); every other witness reads as before.
    fn witness(&self, witness: &Witness, ty: Option<&Type>, span: Span) -> String {
        let Witness::Ctor(constructor, arguments) = witness else {
            return "_".into();
        };
        let types = self.witness_types(constructor, ty, arguments.len());
        let argument = |witness: &Witness, ty: &Option<Type>| {
            let text = self.witness(witness, ty.as_ref(), span);
            if self.atomic(witness) {
                text
            } else {
                format!("({text})")
            }
        };
        let list = |arguments: &[Witness]| {
            arguments
                .iter()
                .zip(&types)
                .map(|(argument, ty)| self.witness(argument, ty.as_ref(), span))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match constructor {
            Constructor::Bool(value) => value.to_string(),
            Constructor::Unit => "()".into(),
            Constructor::Union { union_id, case_id }
                if self.names.is_anonymous_union(*union_id) =>
            {
                // A type test binds its whole member, so its payload is always a wildcard.
                self.type_test_text(*union_id, *case_id, ty)
                    .map_or_else(|| ":? _".into(), |(text, _)| text)
            }
            Constructor::Union { union_id, case_id } => {
                let name = self.case_name(*union_id, *case_id, span);
                match arguments.first() {
                    Some(payload) => format!("{name} {}", argument(payload, &types[0])),
                    None => name,
                }
            }
            Constructor::Tuple(_) => format!("({})", list(arguments)),
            Constructor::Record { record_id, .. } => {
                let fields: Vec<_> = self.types.records[*record_id]
                    .fields
                    .iter()
                    .zip(arguments.iter().zip(&types))
                    .filter(|(_, (witness, _))| !matches!(witness, Witness::Wild))
                    .map(|((name, _), (witness, ty))| {
                        format!("{name} = {}", self.witness(witness, ty.as_ref(), span))
                    })
                    .collect();
                if fields.is_empty() {
                    "_".into()
                } else {
                    format!("{{ {} }}", fields.join(", "))
                }
            }
            Constructor::ArrayLen(_) => format!("[{}]", list(arguments)),
            Constructor::ArrayAtLeast {
                prefix,
                suffix,
                min_len,
            } => {
                let mut parts = Vec::new();
                for (arg, ty) in arguments[..*prefix].iter().zip(&types[..*prefix]) {
                    parts.push(self.witness(arg, ty.as_ref(), span));
                }
                for _ in 0..min_len.saturating_sub(prefix + suffix) {
                    parts.push("_".into());
                }
                parts.push("..".into());
                for (arg, ty) in arguments[*prefix..].iter().zip(&types[*prefix..]) {
                    parts.push(self.witness(arg, ty.as_ref(), span));
                }
                format!("[{}]", parts.join(", "))
            }
            Constructor::ListNil => "[||]".into(),
            Constructor::ListCons => format!(
                "{} :: {}",
                argument(&arguments[0], &types[0]),
                self.witness(&arguments[1], types[1].as_ref(), span)
            ),
            Constructor::Literal(_) => "_".into(),
        }
    }

    /// Whether a witness can be a payload or list head without parentheses. A type test is not
    /// (`Some (:? string)`).
    fn atomic(&self, witness: &Witness) -> bool {
        match witness {
            Witness::Wild => true,
            Witness::Ctor(Constructor::Union { union_id, .. }, _)
                if self.names.is_anonymous_union(*union_id) =>
            {
                false
            }
            Witness::Ctor(Constructor::Union { .. } | Constructor::ListCons, arguments) => {
                arguments.is_empty()
            }
            Witness::Ctor(Constructor::Record { .. }, arguments) => arguments
                .iter()
                .all(|argument| matches!(argument, Witness::Wild)),
            Witness::Ctor(..) => true,
        }
    }

    /// A case's plain name when it resolves to the same case here, and its
    /// `Module.Case` path otherwise.
    fn case_name(&self, union_id: usize, case_id: usize, span: Span) -> String {
        let union = &self.types.unions[union_id];
        let name = &union.cases[case_id].0;
        match self.names.case_path(self.module, name, span) {
            Ok(Some(case)) if case.info.id == union_id && case.case == case_id => name.clone(),
            _ => self.names.spelling(&format!("{}.{name}", union.module())),
        }
    }

    fn literal(&self, literal: &TypedExpr, distinct: &mut usize) -> Literal {
        let (negative, value) = match &literal.kind {
            TypedExprKind::Unary(UnaryOp::Negate, value) => (true, &**value),
            _ => (false, literal),
        };
        let ty = self.inference.resolve(&literal.ty);
        let text = match &value.kind {
            TypedExprKind::Bool(value) if !negative => {
                return Literal::Constructor(Constructor::Bool(*value));
            }
            TypedExprKind::Unit if !negative => return Literal::Constructor(Constructor::Unit),
            TypedExprKind::String(text) if !negative => {
                return Literal::Constructor(Constructor::Literal(LiteralKey::Text(text.clone())));
            }
            TypedExprKind::Int(bits) if !negative => Some(bits.to_string()),
            TypedExprKind::GenericInteger(magnitude, minus) if !negative => {
                if ty.is_integer() {
                    match Self::integer_literal(
                        *magnitude,
                        None,
                        Some(&ty),
                        *minus,
                        literal.span,
                        &self.types,
                    ) {
                        Ok((TypedExprKind::Int(bits), _)) => Some(bits.to_string()),
                        _ => None,
                    }
                } else {
                    let sign = if *minus && *magnitude != 0 { "-" } else { "" };
                    Some(format!("{sign}{magnitude}"))
                }
            }
            TypedExprKind::Rational(pair) => {
                let n = if negative { -pair.0 } else { pair.0 };
                Some(format!("{n}/{}", pair.1))
            }
            TypedExprKind::Float(bits) => float_key(&ty, bits, negative),
            TypedExprKind::GenericFloat(text) if ty.is_fixed_point() => ty
                .fixed_point_scale()
                .and_then(|(bits, scale)| {
                    crate::numeric::fixed_point_literal(text, bits, scale, negative, literal.span)
                        .ok()
                })
                .map(|raw| raw.to_string()),
            TypedExprKind::GenericFloat(text) if ty.is_rational() => match ty {
                Type::Rational(bits) => {
                    crate::numeric::rational_literal(text, bits, negative, literal.span)
                        .ok()
                        .map(|(n, d)| format!("{n}/{d}"))
                }
                _ => None,
            },
            TypedExprKind::GenericFloat(text) if ty.is_float() => {
                crate::numeric::float_literal(text, &ty, literal.span)
                    .ok()
                    .and_then(|bits| float_key(&ty, &bits, negative))
            }
            TypedExprKind::GenericFloat(text) => {
                Some(format!("{}{text}", if negative { "-" } else { "" }))
            }
            _ => None,
        };
        let bits_or_text = match text {
            Some(text) if text == "NaN" => return Literal::Never,
            Some(text) => text,
            // A key that equals no other literal only loses precision.
            None => {
                *distinct += 1;
                format!("#{distinct}")
            }
        };
        Literal::Constructor(Constructor::Literal(LiteralKey::Number {
            ty,
            bits: bits_or_text,
        }))
    }
}

/// The canonical text of a floating-point literal: `"0"` for both zeros, the
/// normalized coefficient and exponent of a decimal, or `"NaN"`.
fn float_key(ty: &Type, bits: &str, negative: bool) -> Option<String> {
    match *ty {
        Type::Binary(width) => {
            // f32 literals are stored as their exact f64 value.
            let (mut raw, width) = if width == 32 || width == 64 {
                (u128::from_str_radix(bits.strip_prefix("0x")?, 16).ok()?, 64)
            } else {
                (bits.parse::<u128>().ok()?, u32::from(width))
            };
            let (exponent_bits, fraction_bits) = match width {
                16 => (5, 10),
                64 => (11, 52),
                128 => (15, 112),
                _ => return None,
            };
            let sign = 1u128 << (width - 1);
            if negative {
                raw ^= sign;
            }
            let magnitude = raw & (sign - 1);
            let exponent = ((1u128 << exponent_bits) - 1) << fraction_bits;
            let fraction = (1u128 << fraction_bits) - 1;
            Some(
                if magnitude & exponent == exponent && magnitude & fraction != 0 {
                    "NaN".into()
                } else if magnitude == 0 {
                    "0".into()
                } else {
                    format!("{raw:x}")
                },
            )
        }
        Type::Decimal(width) => {
            let mut raw = bits.parse::<u128>().ok()?;
            let (precision, minimum, _, fraction) = crate::numeric::decimal_format(width);
            let width = u32::from(width);
            let sign = 1u128 << (width - 1);
            if negative {
                raw ^= sign;
            }
            let minus = raw & sign != 0;
            raw &= sign - 1;
            let combination = raw >> (width - 6);
            if combination == 31 {
                return Some("NaN".into());
            }
            if combination == 30 {
                return Some(format!("{}inf", if minus { "-" } else { "" }));
            }
            let mask = |bits: u32| (1u128 << bits) - 1;
            // Mirrors the runtime decoder, including non-canonical coefficients.
            let (exponent, mut coefficient) = if raw >> (width - 3) == 3 && width != 128 {
                (
                    (raw >> (fraction - 2)) & mask(width - fraction - 1),
                    (raw & mask(fraction - 2)) | (1u128 << fraction),
                )
            } else {
                (raw >> fraction, raw & mask(fraction))
            };
            if coefficient >= 10u128.pow(precision as u32) || (width == 128 && raw >> 125 == 3) {
                coefficient = 0;
            }
            if coefficient == 0 {
                return Some("0".into());
            }
            let mut exponent = exponent as i64 + i64::from(minimum);
            while coefficient % 10 == 0 {
                coefficient /= 10;
                exponent += 1;
            }
            Some(format!(
                "{}{coefficient}e{exponent}",
                if minus { "-" } else { "" }
            ))
        }
        _ => None,
    }
}

impl Search<'_, '_> {
    fn limit(&self, alternatives: usize) -> Result<(), Diagnostic> {
        if alternatives > MAX_PATTERN_ALTERNATIVES {
            return Err(Diagnostic::of(
                DiagnosticKind::PatternAlternativesLimit,
                "pattern alternatives exceed the compiler limit; split the match",
                self.span,
            ));
        }
        Ok(())
    }

    fn charge(&mut self, work: usize) -> Result<(), Diagnostic> {
        self.work = self.work.saturating_add(work);
        if self.work > MAX_WORK {
            return Err(Diagnostic::of(
                DiagnosticKind::ExhaustivenessSearchLimit,
                "the match is too large to check for exhaustiveness; split the match",
                self.span,
            ));
        }
        Ok(())
    }

    /// Expands a pattern into its OR alternatives, intersecting AND sides.
    fn normalize(&mut self, pattern: &CoveragePat, mode: Mode) -> Result<Vec<Pat>, Diagnostic> {
        Ok(match pattern {
            CoveragePat::Wildcard | CoveragePat::Total(None) => vec![self.wild.clone()],
            CoveragePat::Constructor(constructor, arguments) => {
                let mut products = vec![Vec::new()];
                for argument in arguments {
                    let alternatives = self.normalize(argument, mode)?;
                    self.limit(products.len().saturating_mul(alternatives.len()))?;
                    products = products
                        .iter()
                        .flat_map(|prefix| {
                            alternatives.iter().map(move |alternative| {
                                let mut product: Vec<Pat> = Vec::clone(prefix);
                                product.push(alternative.clone());
                                product
                            })
                        })
                        .collect();
                }
                products
                    .into_iter()
                    .map(|arguments| Rc::new(Node::Ctor(constructor.clone(), arguments)))
                    .collect()
            }
            CoveragePat::Or(left, right) => {
                let mut alternatives = self.normalize(left, mode)?;
                alternatives.extend(self.normalize(right, mode)?);
                self.limit(alternatives.len())?;
                alternatives
            }
            CoveragePat::And(left, right) => {
                let left = self.normalize(left, mode)?;
                let right = self.normalize(right, mode)?;
                self.limit(left.len().saturating_mul(right.len()))?;
                let wild = self.wild.clone();
                let mut combined = Vec::new();
                for left in &left {
                    for right in &right {
                        let Ok(parts) = intersect(left, right, &wild) else {
                            self.limit(MAX_PATTERN_ALTERNATIVES + 1)?;
                            unreachable!();
                        };
                        combined.extend(parts);
                        self.limit(combined.len())?;
                    }
                }
                combined
            }
            CoveragePat::Literal(literal) => {
                if let TypedExprKind::ByteString(bytes) = &literal.kind {
                    if bytes.len() <= MAX_NESTING {
                        let byte_ty = Type::Integer(8, false);
                        let args = bytes
                            .iter()
                            .map(|b| {
                                Rc::new(Node::Ctor(
                                    Constructor::Literal(LiteralKey::Number {
                                        ty: byte_ty.clone(),
                                        bits: b.to_string(),
                                    }),
                                    Vec::new(),
                                ))
                            })
                            .collect();
                        return Ok(vec![Rc::new(Node::Ctor(
                            Constructor::ArrayLen(bytes.len()),
                            args,
                        ))]);
                    }
                    return Ok(vec![Rc::new(Node::Ctor(
                        Constructor::Literal(LiteralKey::Bytes(bytes.clone())),
                        Vec::new(),
                    ))]);
                }
                match self.checker.literal(literal, &mut self.distinct) {
                    Literal::Constructor(constructor) => {
                        vec![Rc::new(Node::Ctor(constructor, Vec::new()))]
                    }
                    Literal::Never => Vec::new(),
                }
            }
            CoveragePat::Total(Some(payload)) => {
                let rows = self
                    .normalize(payload, Mode::Row)?
                    .into_iter()
                    .map(|pattern| push(pattern, None))
                    .collect();
                let wild = self.wild.clone();
                if self.run(rows, push(wild, None), false)?.is_none() {
                    vec![self.wild.clone()]
                } else {
                    self.opaque(mode)
                }
            }
            CoveragePat::Opaque => self.opaque(mode),
            CoveragePat::ActiveCase {
                function,
                index,
                count,
            } => {
                debug_assert!(*function < self.checker.signatures.len() && index < count);
                self.opaque(mode)
            }
        })
    }

    fn opaque(&self, mode: Mode) -> Vec<Pat> {
        match mode {
            Mode::Row => Vec::new(),
            Mode::Query => vec![self.wild.clone()],
        }
    }

    /// Finds a value that `query` matches and no row covers. The value is
    /// described only when `describe` is set; otherwise it is a placeholder.
    fn run(
        &mut self,
        rows: Vec<Row>,
        query: Row,
        describe: bool,
    ) -> Result<Option<Witness>, Diagnostic> {
        self.steps.clear();
        let mut tasks = vec![Task {
            rows,
            query,
            trace: None,
        }];
        while let Some(Task { rows, query, trace }) = tasks.pop() {
            self.charge(rows.len() + 1)?;
            // A row of wildcards covers every remaining value, which also ends
            // the search once every column is decided.
            if rows.iter().any(|row| concrete(row) == 0) {
                continue;
            }
            let Some(cell) = query else {
                return Ok(Some(if describe {
                    self.rebuild(trace)
                } else {
                    Witness::Wild
                }));
            };
            match &*cell.head {
                Node::Ctor(
                    Constructor::ArrayAtLeast {
                        prefix: qp,
                        suffix: qs,
                        min_len: qmin,
                    },
                    q_args,
                ) => {
                    let mut max_p = *qp;
                    let mut max_s = *qs;
                    let mut split_len = (*qmin).max(qp + qs);
                    let mut exact_lens = Vec::new();
                    let mut variadics = vec![(*qp, *qs, *qmin)];
                    for row in &rows {
                        if let Node::Ctor(head, _) =
                            &*row.as_ref().expect("rows are as wide as the query").head
                        {
                            match head {
                                Constructor::ArrayLen(len) => {
                                    split_len = split_len.max(len + 1);
                                    exact_lens.push(*len);
                                }
                                Constructor::ArrayAtLeast {
                                    prefix,
                                    suffix,
                                    min_len,
                                } => {
                                    max_p = max_p.max(*prefix);
                                    max_s = max_s.max(*suffix);
                                    split_len = split_len.max(*min_len).max(prefix + suffix);
                                    variadics.push((*prefix, *suffix, *min_len));
                                }
                                _ => {}
                            }
                        }
                    }
                    split_len = split_len.max(max_p + max_s);
                    let ge_ctor = Constructor::ArrayAtLeast {
                        prefix: max_p,
                        suffix: max_s,
                        min_len: split_len,
                    };
                    let ge_arity = max_p + max_s;
                    let ge_rows = self.specialize(&rows, &ge_ctor, ge_arity)?;
                    let ge_args = pad_variadic(q_args, *qp, *qs, max_p, max_s, &self.wild);
                    let ge_query = ge_args
                        .into_iter()
                        .rev()
                        .fold(cell.tail.clone(), |tail, arg| push(arg, tail));
                    let ge_trace = self.step(describe, trace, Step::Apply(ge_ctor, ge_arity));
                    tasks.push(Task {
                        rows: ge_rows,
                        query: ge_query,
                        trace: ge_trace,
                    });
                    for len in array_split_lengths(*qmin, split_len, &exact_lens, variadics)
                        .into_iter()
                        .rev()
                    {
                        let exact_ctor = Constructor::ArrayLen(len);
                        let exact_rows = self.specialize(&rows, &exact_ctor, len)?;
                        let exact_args =
                            expand_variadic_to_exact(q_args, *qp, *qs, len, &self.wild);
                        let exact_query = exact_args
                            .into_iter()
                            .rev()
                            .fold(cell.tail.clone(), |tail, arg| push(arg, tail));
                        let exact_trace = self.step(describe, trace, Step::Apply(exact_ctor, len));
                        tasks.push(Task {
                            rows: exact_rows,
                            query: exact_query,
                            trace: exact_trace,
                        });
                    }
                }
                Node::Ctor(constructor, arguments) => {
                    let rows = self.specialize(&rows, constructor, arguments.len())?;
                    let query = arguments
                        .iter()
                        .rev()
                        .fold(cell.tail.clone(), |tail, argument| {
                            push(argument.clone(), tail)
                        });
                    let trace = self.step(
                        describe,
                        trace,
                        Step::Apply(constructor.clone(), arguments.len()),
                    );
                    tasks.push(Task { rows, query, trace });
                }
                Node::Wild => match self.signature(&rows) {
                    Signature::Complete(constructors) => {
                        // The first constructor is searched first, which keeps
                        // the reported witness stable.
                        for constructor in constructors.into_iter().rev() {
                            let arity = self.arity(&constructor);
                            let rows = self.specialize(&rows, &constructor, arity)?;
                            let query = (0..arity)
                                .fold(cell.tail.clone(), |tail, _| push(self.wild.clone(), tail));
                            let trace = self.step(describe, trace, Step::Apply(constructor, arity));
                            tasks.push(Task { rows, query, trace });
                        }
                    }
                    Signature::Missing(head) => {
                        let rows: Vec<Row> = rows
                            .iter()
                            .filter_map(|row| {
                                let cell = row.as_ref().expect("rows are as wide as the query");
                                matches!(*cell.head, Node::Wild).then(|| cell.tail.clone())
                            })
                            .collect();
                        let trace = self.step(describe, trace, Step::Head(head));
                        tasks.push(Task {
                            rows,
                            query: cell.tail.clone(),
                            trace,
                        });
                    }
                },
            }
        }
        Ok(None)
    }

    fn step(&mut self, describe: bool, parent: Option<usize>, step: Step) -> Option<usize> {
        if !describe {
            return None;
        }
        self.steps.push((step, parent));
        Some(self.steps.len() - 1)
    }

    /// Replays the steps from the last column back to the first.
    fn rebuild(&self, mut trace: Option<usize>) -> Witness {
        let mut witnesses = Vec::new();
        while let Some(index) = trace {
            let (step, parent) = &self.steps[index];
            match step {
                Step::Apply(constructor, arity) => {
                    let arguments = (0..*arity)
                        .map(|_| witnesses.pop().expect("each argument has a witness"))
                        .collect();
                    witnesses.push(Witness::Ctor(constructor.clone(), arguments));
                }
                Step::Head(head) => witnesses.push(head.clone()),
            }
            trace = *parent;
        }
        witnesses.pop().expect("the query has one column")
    }

    /// Rows that match `constructor`, with its arguments as new columns.
    fn specialize(
        &mut self,
        rows: &[Row],
        constructor: &Constructor,
        arity: usize,
    ) -> Result<Vec<Row>, Diagnostic> {
        self.charge(rows.len().saturating_mul(arity))?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                let cell = row.as_ref().expect("rows are as wide as the query");
                match (&*cell.head, constructor) {
                    (Node::Wild, _) => Some(
                        (0..arity).fold(cell.tail.clone(), |tail, _| push(self.wild.clone(), tail)),
                    ),
                    (
                        Node::Ctor(
                            Constructor::ArrayAtLeast {
                                prefix,
                                suffix,
                                min_len,
                            },
                            arguments,
                        ),
                        Constructor::ArrayLen(n),
                    ) if *min_len <= *n && prefix + suffix <= *n => {
                        let expanded =
                            expand_variadic_to_exact(arguments, *prefix, *suffix, *n, &self.wild);
                        Some(
                            expanded
                                .into_iter()
                                .rev()
                                .fold(cell.tail.clone(), |tail, arg| push(arg, tail)),
                        )
                    }
                    (
                        Node::Ctor(
                            Constructor::ArrayAtLeast {
                                prefix: p,
                                suffix: s,
                                min_len,
                            },
                            arguments,
                        ),
                        Constructor::ArrayAtLeast {
                            prefix: qp,
                            suffix: qs,
                            min_len: qmin,
                        },
                    ) if *p <= *qp && *s <= *qs && *min_len <= *qmin => {
                        let padded = pad_variadic(arguments, *p, *s, *qp, *qs, &self.wild);
                        Some(
                            padded
                                .into_iter()
                                .rev()
                                .fold(cell.tail.clone(), |tail, arg| push(arg, tail)),
                        )
                    }
                    (
                        Node::Ctor(Constructor::ArrayLen(n), arguments),
                        Constructor::Literal(LiteralKey::Bytes(bytes)),
                    ) if *n == bytes.len() && variadic_matches_bytes(arguments, *n, 0, bytes) => {
                        Some(cell.tail.clone())
                    }
                    (
                        Node::Ctor(
                            Constructor::ArrayAtLeast {
                                prefix,
                                suffix,
                                min_len,
                            },
                            arguments,
                        ),
                        Constructor::Literal(LiteralKey::Bytes(bytes)),
                    ) if *min_len <= bytes.len()
                        && prefix + suffix <= bytes.len()
                        && variadic_matches_bytes(arguments, *prefix, *suffix, bytes) =>
                    {
                        Some(cell.tail.clone())
                    }
                    (Node::Ctor(head, arguments), _) if head == constructor => Some(
                        arguments
                            .iter()
                            .rev()
                            .fold(cell.tail.clone(), |tail, argument| {
                                push(argument.clone(), tail)
                            }),
                    ),
                    (Node::Ctor(..), _) => None,
                }
            })
            .collect())
    }

    fn arity(&self, constructor: &Constructor) -> usize {
        match constructor {
            Constructor::Union { union_id, case_id } => usize::from(
                self.checker.types.unions[*union_id].cases[*case_id]
                    .1
                    .is_some(),
            ),
            Constructor::Tuple(count) | Constructor::ArrayLen(count) => *count,
            Constructor::ArrayAtLeast { prefix, suffix, .. } => prefix + suffix,
            Constructor::Record { field_count, .. } => *field_count,
            Constructor::ListCons => 2,
            Constructor::Bool(_)
            | Constructor::Unit
            | Constructor::ListNil
            | Constructor::Literal(_) => 0,
        }
    }

    /// Whether the constructors that head the first column cover its type, and
    /// otherwise a head for the witness: a missing constructor or `_`.
    fn signature(&self, rows: &[Row]) -> Signature {
        let mut heads = rows.iter().filter_map(|row| {
            match &*row.as_ref().expect("rows are as wide as the query").head {
                Node::Ctor(constructor, _) => Some(constructor),
                Node::Wild => None,
            }
        });
        let Some(first) = heads.next() else {
            return Signature::Missing(Witness::Wild);
        };
        let all = match first {
            Constructor::Bool(_) => vec![Constructor::Bool(true), Constructor::Bool(false)],
            Constructor::Union { union_id, .. } => {
                (0..self.checker.types.unions[*union_id].cases.len())
                    .map(|case_id| Constructor::Union {
                        union_id: *union_id,
                        case_id,
                    })
                    .collect()
            }
            Constructor::ListNil | Constructor::ListCons => {
                vec![Constructor::ListNil, Constructor::ListCons]
            }
            Constructor::Unit | Constructor::Tuple(_) | Constructor::Record { .. } => {
                return Signature::Complete(vec![first.clone()]);
            }
            Constructor::ArrayLen(_)
            | Constructor::ArrayAtLeast { .. }
            | Constructor::Literal(LiteralKey::Bytes(_)) => {
                let mut has_variadic = false;
                let mut max_p = 0usize;
                let mut max_s = 0usize;
                let mut split_len = 0usize;
                let mut exact_lens = Vec::new();
                let mut variadics = Vec::new();
                for head in std::iter::once(first).chain(heads) {
                    match head {
                        Constructor::ArrayLen(len) => {
                            split_len = split_len.max(len + 1);
                            exact_lens.push(*len);
                        }
                        Constructor::ArrayAtLeast {
                            prefix,
                            suffix,
                            min_len,
                        } => {
                            has_variadic = true;
                            max_p = max_p.max(*prefix);
                            max_s = max_s.max(*suffix);
                            split_len = split_len.max(*min_len).max(prefix + suffix);
                            variadics.push((*prefix, *suffix, *min_len));
                        }
                        _ => {}
                    }
                }
                split_len = split_len.max(max_p + max_s);
                if !has_variadic {
                    return Signature::Missing(Witness::Wild);
                }
                let mut all: Vec<Constructor> =
                    array_split_lengths(0, split_len, &exact_lens, variadics)
                        .into_iter()
                        .map(Constructor::ArrayLen)
                        .collect();
                all.push(Constructor::ArrayAtLeast {
                    prefix: max_p,
                    suffix: max_s,
                    min_len: split_len,
                });
                return Signature::Complete(all);
            }
            Constructor::Literal(_) => {
                return Signature::Missing(Witness::Wild);
            }
        };
        let index = |constructor: &Constructor| match constructor {
            Constructor::Bool(value) => usize::from(!value),
            Constructor::Union { case_id, .. } => *case_id,
            Constructor::ListCons => 1,
            _ => 0,
        };
        let mut present = vec![false; all.len()];
        present[index(first)] = true;
        for head in heads {
            present[index(head)] = true;
        }
        match present.iter().position(|present| !present) {
            Some(missing) => {
                let arity = self.arity(&all[missing]);
                Signature::Missing(Witness::Ctor(
                    all[missing].clone(),
                    vec![Witness::Wild; arity],
                ))
            }
            None => Signature::Complete(all),
        }
    }
}

/// Distinct array lengths in `start..split_len` where the set of matching
/// rows or prefix/suffix overlap can change. Every omitted length matches the
/// same rows as the nearest smaller included length.
fn array_split_lengths(
    start: usize,
    split_len: usize,
    exact_lens: &[usize],
    mut variadics: Vec<(usize, usize, usize)>,
) -> Vec<usize> {
    if start >= split_len {
        return Vec::new();
    }
    let mut lengths = vec![start];
    for &len in exact_lens {
        if len >= start && len < split_len {
            lengths.push(len);
        }
        let next = len.saturating_add(1);
        if next >= start && next < split_len {
            lengths.push(next);
        }
    }
    variadics.sort_unstable_by_key(|&(_, _, min_len)| min_len);
    let (mut p_max, mut s_max) = (0usize, 0usize);
    let mut i = 0;
    while i < variadics.len() {
        let min_len = variadics[i].2;
        while i < variadics.len() && variadics[i].2 == min_len {
            p_max = p_max.max(variadics[i].0);
            s_max = s_max.max(variadics[i].1);
            i += 1;
        }
        if min_len >= split_len {
            break;
        }
        let lo = min_len.max(start);
        let hi = p_max.saturating_add(s_max).min(split_len - 1);
        if lo <= hi {
            lengths.extend(lo..=hi);
        }
    }
    lengths.sort_unstable();
    lengths.dedup();
    lengths
}

fn expand_variadic_to_exact(
    args: &[Pat],
    prefix: usize,
    suffix: usize,
    exact_len: usize,
    wild: &Pat,
) -> Vec<Pat> {
    let mut out = Vec::with_capacity(exact_len);
    out.extend_from_slice(&args[..prefix]);
    out.resize(exact_len - suffix, wild.clone());
    out.extend_from_slice(&args[prefix..]);
    out
}

fn pad_variadic(
    args: &[Pat],
    prefix: usize,
    suffix: usize,
    target_prefix: usize,
    target_suffix: usize,
    wild: &Pat,
) -> Vec<Pat> {
    let mut out = Vec::with_capacity(target_prefix + target_suffix);
    out.extend_from_slice(&args[..prefix]);
    out.resize(target_prefix, wild.clone());
    out.resize(target_prefix + (target_suffix - suffix), wild.clone());
    out.extend_from_slice(&args[prefix..]);
    out
}

fn pat_matches_byte(pat: &Pat, byte: u8) -> bool {
    match &**pat {
        Node::Wild => true,
        Node::Ctor(Constructor::Literal(LiteralKey::Number { bits, .. }), _) => {
            bits.parse::<u8>() == Ok(byte)
        }
        _ => false,
    }
}

fn variadic_matches_bytes(args: &[Pat], prefix: usize, suffix: usize, bytes: &[u8]) -> bool {
    args[..prefix]
        .iter()
        .enumerate()
        .all(|(i, p)| pat_matches_byte(p, bytes[i]))
        && args[prefix..]
            .iter()
            .enumerate()
            .all(|(j, p)| pat_matches_byte(p, bytes[bytes.len() - suffix + j]))
}

fn intersect_slices(
    ctor: Constructor,
    left: &[Pat],
    right: &[Pat],
    wild: &Pat,
) -> Result<Vec<Pat>, ()> {
    let mut products = vec![Vec::with_capacity(left.len())];
    for (l, r) in left.iter().zip(right) {
        let parts = intersect(l, r, wild)?;
        if parts.is_empty() {
            return Ok(Vec::new());
        }
        let next_len = products.len().saturating_mul(parts.len());
        if next_len > MAX_PATTERN_ALTERNATIVES {
            return Err(());
        }
        let mut next = Vec::with_capacity(next_len);
        for prefix in &products {
            for part in &parts {
                let mut row = prefix.clone();
                row.push(part.clone());
                next.push(row);
            }
        }
        products = next;
    }
    Ok(products
        .into_iter()
        .map(|args| Rc::new(Node::Ctor(ctor.clone(), args)))
        .collect())
}

/// The values both patterns match, or empty when they share none.
fn intersect(left: &Pat, right: &Pat, wild: &Pat) -> Result<Vec<Pat>, ()> {
    match (&**left, &**right) {
        (Node::Wild, _) => Ok(vec![right.clone()]),
        (_, Node::Wild) => Ok(vec![left.clone()]),
        (
            Node::Ctor(Constructor::ArrayLen(n), l_args),
            Node::Ctor(
                Constructor::ArrayAtLeast {
                    prefix,
                    suffix,
                    min_len,
                },
                r_args,
            ),
        ) if *n >= *min_len && *n >= prefix + suffix => {
            let expanded = expand_variadic_to_exact(r_args, *prefix, *suffix, *n, wild);
            intersect_slices(Constructor::ArrayLen(*n), l_args, &expanded, wild)
        }
        (
            Node::Ctor(
                Constructor::ArrayAtLeast {
                    prefix,
                    suffix,
                    min_len,
                },
                l_args,
            ),
            Node::Ctor(Constructor::ArrayLen(n), r_args),
        ) if *n >= *min_len && *n >= prefix + suffix => {
            let expanded = expand_variadic_to_exact(l_args, *prefix, *suffix, *n, wild);
            intersect_slices(Constructor::ArrayLen(*n), &expanded, r_args, wild)
        }
        (
            Node::Ctor(
                Constructor::ArrayAtLeast {
                    prefix,
                    suffix,
                    min_len,
                },
                args,
            ),
            Node::Ctor(Constructor::Literal(LiteralKey::Bytes(bytes)), _),
        )
        | (
            Node::Ctor(Constructor::Literal(LiteralKey::Bytes(bytes)), _),
            Node::Ctor(
                Constructor::ArrayAtLeast {
                    prefix,
                    suffix,
                    min_len,
                },
                args,
            ),
        ) => {
            if bytes.len() >= (*min_len).max(prefix + suffix)
                && variadic_matches_bytes(args, *prefix, *suffix, bytes)
            {
                Ok(vec![Rc::new(Node::Ctor(
                    Constructor::Literal(LiteralKey::Bytes(bytes.clone())),
                    Vec::new(),
                ))])
            } else {
                Ok(Vec::new())
            }
        }
        (
            Node::Ctor(
                Constructor::ArrayAtLeast {
                    prefix: p1,
                    suffix: s1,
                    min_len: m1,
                },
                l_args,
            ),
            Node::Ctor(
                Constructor::ArrayAtLeast {
                    prefix: p2,
                    suffix: s2,
                    min_len: m2,
                },
                r_args,
            ),
        ) => {
            let max_p = (*p1).max(*p2);
            let max_s = (*s1).max(*s2);
            let lo = (*m1).max(*m2).max(p1 + s1).max(p2 + s2);
            let hi = lo.max(max_p + max_s);
            if hi > MAX_NESTING {
                return Ok(Vec::new());
            }
            let mut out = Vec::new();
            for n in lo..hi {
                let l_exp = expand_variadic_to_exact(l_args, *p1, *s1, n, wild);
                let r_exp = expand_variadic_to_exact(r_args, *p2, *s2, n, wild);
                out.extend(intersect_slices(
                    Constructor::ArrayLen(n),
                    &l_exp,
                    &r_exp,
                    wild,
                )?);
                if out.len() > MAX_PATTERN_ALTERNATIVES {
                    return Err(());
                }
            }
            let l_pad = pad_variadic(l_args, *p1, *s1, max_p, max_s, wild);
            let r_pad = pad_variadic(r_args, *p2, *s2, max_p, max_s, wild);
            out.extend(intersect_slices(
                Constructor::ArrayAtLeast {
                    prefix: max_p,
                    suffix: max_s,
                    min_len: hi,
                },
                &l_pad,
                &r_pad,
                wild,
            )?);
            if out.len() > MAX_PATTERN_ALTERNATIVES {
                return Err(());
            }
            Ok(out)
        }
        (Node::Ctor(a, left), Node::Ctor(b, right)) if a == b => {
            intersect_slices(a.clone(), left, right, wild)
        }
        _ => Ok(Vec::new()),
    }
}
