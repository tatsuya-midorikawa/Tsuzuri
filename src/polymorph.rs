use super::*;

/// The most specializations of generic functions in one program (G17 Phase 3). A program at
/// the limit with small generic functions checks in a few seconds and about 1 GiB.
const MAX_SPECIALIZATIONS: usize = 65_536;
/// Polymorphic recursion that grows its types needs ever more specializations. A function that
/// calls itself at types wrapping its own type parameters is rejected when it is first
/// specialized; growth through other functions and instances is stopped when the
/// instantiations that lead to a specialization already hold the same function at smaller
/// types this many times. Growth that instances end after fewer steps only counts toward
/// `MAX_SPECIALIZATIONS`.
const MAX_GROWTH_DEPTH: usize = 32;
/// The ancestors that the growth check inspects; longer chains still meet the global limit.
const MAX_LINEAGE_WALK: usize = 1024;
const MAX_CONSTRAINTS: usize = 128;

/// Where an obligation of `Classes::reduce` comes from (A26).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// Not from the members of an anonymous union.
    Outside,
    /// The instance for a member of an anonymous union, or one of its superclasses for the same
    /// member: not counted in the budget.
    Member,
    /// An obligation that the instance for a member needs: counted, and counted apart for the
    /// help of the limit.
    Inside,
}

impl Part {
    /// The part of the obligations that an obligation of this part needs.
    fn below(self) -> Self {
        match self {
            Self::Outside => Self::Outside,
            Self::Member | Self::Inside => Self::Inside,
        }
    }
}

/// The obligations that one resolution has counted (`MAX_CONSTRAINTS`), and those of them that
/// come from inside the members of anonymous unions (`Part::Inside`). `settling`: inside the
/// members of an anonymous union with type variables (`Classes::settle`).
#[derive(Clone, Copy, Debug, Default)]
struct Budget {
    work: usize,
    inside: usize,
    settling: bool,
}

/// What one resolution has found (`Classes::reduce`): the obligations already resolved, and the
/// obligations that stay for the type variables (`residual`, once each; `seen` holds their keys).
/// The resolutions of the members of an anonymous union with type variables share one
/// (`Classes::settle`), so that an obligation that several members need is resolved and counted
/// once, as it is in the members of an anonymous union without type variables (A26).
#[derive(Debug, Default)]
struct Resolution {
    completed: BTreeSet<(usize, Type)>,
    seen: BTreeSet<(usize, Type)>,
    residual: Vec<Constraint>,
}

impl Resolution {
    fn keep(&mut self, constraint: Constraint) {
        if self.seen.insert((constraint.class, constraint.ty.clone())) {
            self.residual.push(constraint);
        }
    }
}

/// The specialization limits: all specializations, and growth along one chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpecializationLimits {
    pub(crate) total: usize,
    pub(crate) depth: usize,
}

#[cfg(test)]
thread_local! {
    /// Smaller limits for the analyses of this thread, so tests can reach them quickly.
    pub(crate) static TEST_LIMITS: std::cell::Cell<Option<SpecializationLimits>> =
        const { std::cell::Cell::new(None) };
}

fn specialization_limits() -> SpecializationLimits {
    #[cfg(test)]
    if let Some(limits) = TEST_LIMITS.get() {
        return limits;
    }
    SpecializationLimits {
        total: MAX_SPECIALIZATIONS,
        depth: MAX_GROWTH_DEPTH,
    }
}

/// Whether a generic function with type parameters `parameters` that calls itself at
/// `arguments` makes every specialization request a larger one: whether a parameter whose
/// argument wraps a parameter (rather than being one) lies on a cycle of the substitution.
/// `f<'a, 'b>` calling `f<'a, ['a]>` reaches a fixed point; `f<'a>` calling `f<['a]>` does not.
fn wraps_own_parameters(parameters: &[String], arguments: &[Type]) -> bool {
    if parameters.len() != arguments.len() {
        return false;
    }
    let index = |name: &str| parameters.iter().position(|parameter| parameter == name);
    // `edges[i]` holds `(j, wrapped)` when parameter `j` occurs in the argument for `i`.
    let edges: Vec<Vec<(usize, bool)>> = arguments
        .iter()
        .map(|argument| {
            let bare = matches!(argument, Type::Variable(name) if index(name).is_some());
            variables(argument)
                .iter()
                .filter_map(|name| index(name))
                .map(|j| (j, !bare))
                .collect()
        })
        .collect();
    let reaches = |from: usize, to: usize| {
        let mut seen = vec![false; edges.len()];
        let mut pending = vec![from];
        while let Some(at) = pending.pop() {
            if at == to {
                return true;
            }
            if !std::mem::replace(&mut seen[at], true) {
                pending.extend(edges[at].iter().map(|(next, _)| *next));
            }
        }
        false
    };
    edges
        .iter()
        .enumerate()
        .any(|(i, targets)| targets.iter().any(|&(j, wrapped)| wrapped && reaches(j, i)))
}

fn growth_error(name: &str, span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::PolymorphicRecursionGrowth,
        format!(
            "polymorphic recursion grows the types of '{name}' without bound; make the recursive call use the same types"
        ),
        span,
    )
}

#[derive(Clone, Debug)]
pub(super) struct Constraint {
    pub class: usize,
    pub ty: Type,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub(super) struct MemberConstraint {
    pub receiver: Type,
    pub name: String,
    pub module: String,
    pub signature: Option<Type>,
    /// Written as `@'T : #name` (or `(#name: Type)`) in this function's signature,
    /// which lets the body refer to `'T.name`.
    pub declared: bool,
    pub span: Span,
}

impl MemberConstraint {
    fn resolved(&self, inference: &Inference) -> Self {
        Self {
            receiver: inference.resolve(&self.receiver),
            signature: self.signature.as_ref().map(|ty| inference.resolve(ty)),
            ..self.clone()
        }
    }

    fn substituted(&self, substitutions: &BTreeMap<String, Type>, span: Span) -> Self {
        Self {
            receiver: substitute(&self.receiver, substitutions),
            signature: self
                .signature
                .as_ref()
                .map(|ty| substitute(ty, substitutions)),
            declared: false,
            span,
            ..self.clone()
        }
    }

    fn key(&self) -> (String, String, Type, Option<Type>) {
        (
            self.module.clone(),
            self.name.clone(),
            self.receiver.clone(),
            self.signature.clone(),
        )
    }

    fn determined(&self) -> bool {
        let mut inferred = false;
        for ty in std::iter::once(&self.receiver).chain(self.signature.iter()) {
            map_type(ty, &mut |ty| {
                inferred |= matches!(ty, Type::Infer(_));
                ty.clone()
            });
        }
        !inferred
    }
}

pub(super) struct Scheme {
    pub signature: Signature,
    pub pure: bool,
    pub parameter_conventions: Vec<ParameterConvention>,
    pub variables: Vec<String>,
    pub constraints: Vec<Constraint>,
    pub members: Vec<MemberConstraint>,
}

impl Scheme {
    pub fn poisoned() -> Self {
        Self {
            signature: Signature {
                parameters: Vec::new(),
                result: Type::Error,
            },
            parameter_conventions: Vec::new(),
            pure: false,
            variables: Vec::new(),
            constraints: Vec::new(),
            members: Vec::new(),
        }
    }

    pub fn is_poisoned(&self) -> bool {
        self.signature.result == Type::Error
    }

    pub fn as_type(&self) -> Type {
        Type::function_with_conventions(
            self.signature.parameters.clone(),
            self.signature.result.clone(),
            self.parameter_conventions.clone(),
            self.pure,
        )
    }
}

pub(super) fn variables(ty: &Type) -> Vec<String> {
    let mut variables = BTreeSet::new();
    map_type(ty, &mut |ty| {
        if let Type::Variable(name) = ty {
            variables.insert(name.clone());
        }
        ty.clone()
    });
    variables.into_iter().collect()
}

pub(super) fn is_unknown(ty: &Type) -> bool {
    matches!(ty, Type::Variable(_) | Type::Infer(_))
}

pub(super) fn map_type(ty: &Type, f: &mut impl FnMut(&Type) -> Type) -> Type {
    match ty {
        Type::Partial(partial) => Type::Partial(Box::new(Partial {
            constructor: partial.constructor.clone(),
            trailing: partial.trailing.iter().map(|ty| map_type(ty, f)).collect(),
        })),
        Type::Application(head, arguments) => higher_kinds::apply(
            map_type(head, f),
            arguments.iter().map(|ty| map_type(ty, f)).collect(),
        ),
        Type::Array(element) => Type::Array(Box::new(map_type(element, f))),
        Type::ArrayView(element) => Type::ArrayView(Box::new(map_type(element, f))),
        Type::FixedPoint(bits, scale) => Type::FixedPoint(*bits, Box::new(map_type(scale, f))),
        Type::FixedArray(element, length) => Type::FixedArray(
            Box::new(map_type(element, f)),
            Box::new(map_type(length, f)),
        ),
        Type::List(element) => Type::List(Box::new(map_type(element, f))),
        Type::Vec(element) => Type::Vec(Box::new(map_type(element, f))),
        Type::Shared(value, kind) => Type::Shared(Box::new(map_type(value, f)), *kind),
        Type::Tuple(elements) => Type::Tuple(elements.iter().map(|ty| map_type(ty, f)).collect()),
        Type::Once(result) => Type::Once(Box::new(map_type(result, f))),
        Type::FnPtr(inner) => {
            Type::FnPtr(Box::new(Type::normalize_fnptr_inner(map_type(inner, f))))
        }
        Type::Reference(value, mutable) => Type::Reference(Box::new(map_type(value, f)), *mutable),
        Type::Function(parameters, result) => Type::function_with_conventions(
            parameters.iter().map(|ty| map_type(ty, f)).collect(),
            map_type(result, f),
            parameters.conventions.to_vec(),
            parameters.pure,
        ),
        Type::Record(id, args) if !args.is_empty() => {
            Type::Record(*id, args.iter().map(|ty| map_type(ty, f)).collect())
        }
        Type::Union(id, args) if !args.is_empty() => {
            Type::Union(*id, args.iter().map(|ty| map_type(ty, f)).collect())
        }
        _ => f(ty),
    }
}

/// The message of `E1005` for a class without an instance for `ty`. An anonymous union takes no
/// instance (A24, D8), so its advice names what does.
fn no_instance(class: &str, ty: &Type, types: &TypeContext<'_>) -> String {
    let advice = match ty {
        Type::Union(id, _)
            if types
                .unions
                .get(*id)
                .is_some_and(CheckedUnion::is_anonymous) =>
        {
            "instances cannot be declared for an anonymous union; match on its members, wrap it in a record, or declare a union with named cases"
        }
        _ => "define an instance or use a supported type",
    };
    format!("no instance for {class}<{}>; {advice}", ty.display(types))
}

pub(super) fn substitute(ty: &Type, substitutions: &BTreeMap<String, Type>) -> Type {
    map_type(ty, &mut |ty| match ty {
        Type::Variable(name) => substitutions
            .get(name)
            .cloned()
            .unwrap_or_else(|| ty.clone()),
        _ => ty.clone(),
    })
}

pub(super) fn bounded_type(ty: &Type, span: Span) -> Result<(), Diagnostic> {
    if ty.contains_error() {
        return Ok(());
    }
    validate_fixed_scales(ty, span)?;
    if type_size(ty).is_some() {
        Ok(())
    } else {
        Err(Diagnostic::of(
            DiagnosticKind::PolymorphicTypeExpansionLimit,
            "polymorphic type expansion exceeds the compiler limit; simplify the type or recursion",
            span,
        ))
    }
}

fn validate_fixed_scales(ty: &Type, span: Span) -> Result<(), Diagnostic> {
    match ty {
        Type::FixedPoint(bits, scale) => {
            if let Type::Length(s) = **scale {
                let max_s = crate::numeric::fixed_point_max_scale(*bits);
                if s > max_s {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FixedPointScaleOutOfRange,
                        format!(
                            "scale {s} is out of range for fix{bits}<S>; expected S in 0..={max_s}"
                        ),
                        span,
                    ));
                }
            }
            Ok(())
        }
        Type::Array(inner)
        | Type::ArrayView(inner)
        | Type::List(inner)
        | Type::Vec(inner)
        | Type::Shared(inner, _)
        | Type::Once(inner)
        | Type::FnPtr(inner)
        | Type::Reference(inner, _) => validate_fixed_scales(inner, span),
        Type::FixedArray(element, _) => validate_fixed_scales(element, span),
        Type::Tuple(elements) => elements
            .iter()
            .try_for_each(|el| validate_fixed_scales(el, span)),
        Type::Function(parameters, result) => {
            parameters
                .iter()
                .try_for_each(|p| validate_fixed_scales(p, span))?;
            validate_fixed_scales(result, span)
        }
        Type::Record(_, args) | Type::Union(_, args) => {
            args.iter().try_for_each(|a| validate_fixed_scales(a, span))
        }
        Type::Application(head, args) => {
            validate_fixed_scales(head, span)?;
            args.iter().try_for_each(|a| validate_fixed_scales(a, span))
        }
        Type::Partial(partial) => partial
            .trailing
            .iter()
            .try_for_each(|a| validate_fixed_scales(a, span)),
        _ => Ok(()),
    }
}

/// The most type constructors that `bounded_type` accepts in a type.
pub(super) const MAX_TYPE_SIZE: usize = 4096;

/// The number of type constructors in `ty`, or `None` beyond a nesting of `MAX_NESTING` or
/// `MAX_TYPE_SIZE` constructors.
fn type_size(ty: &Type) -> Option<usize> {
    fn visit(ty: &Type, depth: usize, count: &mut usize) -> bool {
        *count += 1;
        if depth > MAX_NESTING || *count > MAX_TYPE_SIZE {
            return false;
        }
        match ty {
            Type::Partial(partial) => partial
                .trailing
                .iter()
                .all(|ty| visit(ty, depth + 1, count)),
            Type::Application(head, arguments) => {
                visit(head, depth + 1, count)
                    && arguments.iter().all(|ty| visit(ty, depth + 1, count))
            }
            Type::Array(ty)
            | Type::ArrayView(ty)
            | Type::List(ty)
            | Type::Vec(ty)
            | Type::Once(ty)
            | Type::FnPtr(ty)
            | Type::Shared(ty, _)
            | Type::Reference(ty, _) => visit(ty, depth + 1, count),
            Type::Function(parameters, result) => {
                parameters.iter().all(|ty| visit(ty, depth + 1, count))
                    && visit(result, depth + 1, count)
            }
            Type::Tuple(elements) => elements.iter().all(|ty| visit(ty, depth + 1, count)),
            Type::FixedPoint(_, scale) => visit(scale, depth + 1, count),
            Type::FixedArray(element, length) => {
                visit(element, depth + 1, count) && visit(length, depth + 1, count)
            }
            Type::Record(_, arguments) | Type::Union(_, arguments) => {
                arguments.iter().all(|ty| visit(ty, depth + 1, count))
            }
            _ => true,
        }
    }
    let mut count = 0;
    visit(ty, 0, &mut count).then_some(count)
}

pub(super) fn require_concrete(ty: &Type, span: Span) -> Result<(), Diagnostic> {
    if ty.contains_error() {
        return Ok(());
    }
    let mut unknown = false;
    map_type(ty, &mut |ty| {
        unknown |= is_unknown(ty);
        ty.clone()
    });
    if unknown {
        Err(Diagnostic::of(
            DiagnosticKind::ConcreteTypeRequired,
            "a concrete type is required here; add a type annotation",
            span,
        ))
    } else {
        bounded_type(ty, span)
    }
}

#[derive(Clone, Default)]
pub(super) struct Inference {
    solutions: Vec<Option<Type>>,
    defaults: BTreeMap<usize, Type>,
    /// While `Inference::unifies` runs, the variables that `unify` solved, which it opens again.
    trial: Option<Vec<usize>>,
    /// Whether a mismatch has no message: `matching_instance` tries the instances of a class and
    /// drops the error of each one that does not unify, so it writes none of their types (PB08
    /// O3). The code and the span stay, and with them every decision that `unify` makes.
    quiet: bool,
}

#[cfg(test)]
thread_local! {
    /// How many mismatch messages `mismatch` wrote on this thread (PB08).
    pub(crate) static MISMATCH_TEXTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// While `parallel::COMPARE_INSTANCE_TRIALS` is set on a thread (and on the workers of the stages
/// that it starts), `matching_instance` also tries every instance of the class in order, with
/// quiet inferences and with inferences that write their messages, and checks that they choose
/// the same instance and types as its indexed quiet trials (PB08 O3 and O3(b)). It counts in the
/// process, workers included: how many times it compared the two, and how many of those trials the
/// index narrowed. The tests that set the switch take turns (`COMPARING`), so that each counts
/// only its own trials.
#[cfg(test)]
static COMPARED_INSTANCE_TRIALS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static INDEXED_INSTANCE_TRIALS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// The `E1003` of a type mismatch; `expected` and `found` are the displayed types.
fn mismatch(expected: String, found: String, span: Span) -> Diagnostic {
    #[cfg(test)]
    MISMATCH_TEXTS.with(|count| count.set(count.get() + 1));
    Diagnostic::of(
        DiagnosticKind::TypeMismatch,
        format!("expected {expected}, found {found}"),
        span,
    )
    .expected_found(expected, found)
}

pub(super) struct InferenceWatermark {
    solutions_len: usize,
    outer_trial: Option<Vec<usize>>,
    was_quiet: bool,
}

impl Inference {
    /// An inference whose mismatches have no message (PB08 O3).
    fn quiet() -> Self {
        Self {
            quiet: true,
            ..Self::default()
        }
    }

    /// The `E1003` of a mismatch between `expected` and `found`, which the closures display; a
    /// quiet inference displays neither.
    fn type_mismatch(
        &self,
        span: Span,
        expected: impl FnOnce() -> String,
        found: impl FnOnce() -> String,
    ) -> Diagnostic {
        if self.quiet {
            Diagnostic::of(DiagnosticKind::TypeMismatch, String::new(), span)
        } else {
            mismatch(expected(), found(), span)
        }
    }

    pub(super) fn fresh(&mut self) -> Type {
        let id = self.solutions.len();
        self.solutions.push(None);
        Type::Infer(id)
    }

    /// `ty` with the solved inference variables at its top followed, and nothing inside it
    /// resolved: the injection hooks of anonymous unions look only at the head of an expected type,
    /// so a program without them does no more work (A24).
    pub(super) fn head<'t>(&'t self, ty: &'t Type) -> &'t Type {
        let mut ty = ty;
        while let Type::Infer(id) = ty {
            match &self.solutions[*id] {
                Some(solution) => ty = solution,
                None => break,
            }
        }
        ty
    }

    pub fn resolve(&self, ty: &Type) -> Type {
        let mut ty = ty;
        while let Type::Infer(id) = ty {
            match &self.solutions[*id] {
                Some(solution) => ty = solution,
                None => break,
            }
        }
        match ty {
            Type::Partial(partial) => Type::Partial(Box::new(Partial {
                constructor: partial.constructor.clone(),
                trailing: partial.trailing.iter().map(|ty| self.resolve(ty)).collect(),
            })),
            Type::Application(head, arguments) => higher_kinds::apply(
                self.resolve(head),
                arguments.iter().map(|ty| self.resolve(ty)).collect(),
            ),
            Type::Array(element) => Type::Array(Box::new(self.resolve(element))),
            Type::ArrayView(element) => Type::ArrayView(Box::new(self.resolve(element))),
            Type::FixedPoint(bits, scale) => Type::FixedPoint(*bits, Box::new(self.resolve(scale))),
            Type::FixedArray(element, length) => Type::FixedArray(
                Box::new(self.resolve(element)),
                Box::new(self.resolve(length)),
            ),
            Type::List(element) => Type::List(Box::new(self.resolve(element))),
            Type::Vec(element) => Type::Vec(Box::new(self.resolve(element))),
            Type::Shared(value, kind) => Type::Shared(Box::new(self.resolve(value)), *kind),
            Type::Tuple(elements) => {
                Type::Tuple(elements.iter().map(|ty| self.resolve(ty)).collect())
            }
            Type::Once(result) => Type::Once(Box::new(self.resolve(result))),
            Type::FnPtr(inner) => {
                Type::FnPtr(Box::new(Type::normalize_fnptr_inner(self.resolve(inner))))
            }
            Type::Reference(value, mutable) => {
                Type::Reference(Box::new(self.resolve(value)), *mutable)
            }
            Type::Function(parameters, result) => Type::function_with_conventions(
                parameters.iter().map(|ty| self.resolve(ty)).collect(),
                self.resolve(result),
                parameters.conventions.to_vec(),
                parameters.pure,
            ),
            Type::Record(id, args) => {
                Type::Record(*id, args.iter().map(|ty| self.resolve(ty)).collect())
            }
            Type::Union(id, args) => {
                Type::Union(*id, args.iter().map(|ty| self.resolve(ty)).collect())
            }
            _ => ty.clone(),
        }
    }

    pub fn unify(
        &mut self,
        actual: &Type,
        expected: &Type,
        types: &TypeContext<'_>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let actual = self.resolve(actual);
        let expected = self.resolve(expected);
        if actual == expected || actual.contains_error() || expected.contains_error() {
            return Ok(());
        }
        match (&actual, &expected) {
            (Type::Partial(left), Type::Partial(right))
                if left.constructor == right.constructor
                    && left.trailing.len() == right.trailing.len() =>
            {
                for (left, right) in left.trailing.iter().zip(&right.trailing) {
                    self.unify(left, right, types, span)?;
                }
                return Ok(());
            }
            (Type::Application(left, left_args), Type::Application(right, right_args))
                if left_args.len() == right_args.len() =>
            {
                self.unify(left, right, types, span)?;
                for (left, right) in left_args.iter().zip(right_args) {
                    self.unify(left, right, types, span)?;
                }
                return Ok(());
            }
            (Type::Application(head, arguments), concrete)
            | (concrete, Type::Application(head, arguments))
                if !matches!(concrete, Type::Infer(_)) =>
            {
                // An anonymous union is not a type constructor (A24): applying a part of it would
                // build a union out of canonical order or with a repeated member.
                if let Some((constructor, complete)) = higher_kinds::decompose(concrete)
                    && complete.len() >= arguments.len()
                    && !matches!(concrete, Type::Union(id, _)
                        if types.unions.get(*id).is_some_and(CheckedUnion::is_anonymous))
                {
                    let partial = Type::Partial(Box::new(Partial {
                        constructor,
                        trailing: complete[arguments.len()..].into(),
                    }));
                    self.unify(head, &partial, types, span)?;
                    for (argument, actual) in arguments.iter().zip(&complete) {
                        self.unify(argument, actual, types, span)?;
                    }
                    return Ok(());
                }
                return Err(Diagnostic::of(
                    DiagnosticKind::ConstructorKindMismatch,
                    "type constructor application has an incompatible kind",
                    span,
                ));
            }
            // The target of an exclusive slice is never a type on its own (C08).
            (Type::Infer(_), Type::ArrayView(_)) | (Type::ArrayView(_), Type::Infer(_)) => {}
            (Type::Infer(id), ty) | (ty, Type::Infer(id)) => {
                let mut occurs = false;
                map_type(ty, &mut |ty| {
                    occurs |= ty == &Type::Infer(*id);
                    ty.clone()
                });
                if occurs {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InfiniteInferredType,
                        "infinite inferred type",
                        span,
                    ));
                }
                bounded_type(ty, span)?;
                self.solutions[*id] = Some(ty.clone());
                if let Some(solved) = &mut self.trial {
                    solved.push(*id);
                }
                return Ok(());
            }
            (Type::Array(a), Type::Array(b))
            | (Type::ArrayView(a), Type::ArrayView(b))
            | (Type::List(a), Type::List(b))
            | (Type::Vec(a), Type::Vec(b))
            | (Type::Once(a), Type::Once(b)) => {
                return self.unify(a, b, types, span);
            }
            (Type::FnPtr(a), Type::FnPtr(b)) => {
                let a = Type::normalize_fnptr_inner(self.resolve(a));
                let b = Type::normalize_fnptr_inner(self.resolve(b));
                return self.unify(&a, &b, types, span);
            }
            (Type::Reference(a, n), Type::Reference(b, m)) if n == m => {
                return self.unify(a, b, types, span);
            }
            (Type::Shared(a, n), Type::Shared(b, m)) if n == m => {
                return self.unify(a, b, types, span);
            }
            (Type::FixedPoint(a_bits, a_scale), Type::FixedPoint(b_bits, b_scale))
                if a_bits == b_bits =>
            {
                return self.unify(a_scale, b_scale, types, span).map_err(|error| {
                    if error.code == "E1003" {
                        return self.type_mismatch(
                            error.span,
                            || self.resolve(&expected).display(types),
                            || self.resolve(&actual).display(types),
                        );
                    }
                    error
                });
            }
            // Lengths first, so a mismatch reports both array types (A16).
            (Type::FixedArray(a, n), Type::FixedArray(b, m)) => {
                self.unify(n, m, types, span).map_err(|error| {
                    if error.code == "E1003" {
                        return self.type_mismatch(
                            error.span,
                            || self.resolve(&expected).display(types),
                            || self.resolve(&actual).display(types),
                        );
                    }
                    error
                })?;
                return self.unify(a, b, types, span);
            }
            (Type::Tuple(a), Type::Tuple(b)) if a.len() == b.len() => {
                for (a, b) in a.iter().zip(b.iter()) {
                    self.unify(a, b, types, span)?;
                }
                return Ok(());
            }
            (Type::Record(a_id, a), Type::Record(b_id, b))
            | (Type::Union(a_id, a), Type::Union(b_id, b))
                if a_id == b_id && a.len() == b.len() =>
            {
                let inferred = |ty: &Type| {
                    let mut inferred = false;
                    map_type(ty, &mut |ty| {
                        inferred |= matches!(ty, Type::Infer(_));
                        ty.clone()
                    });
                    inferred
                };
                for (a, b) in a.iter().zip(b) {
                    self.unify(a, b, types, span).map_err(|error| {
                        // Report the whole type when both sides were known before unification;
                        // partially inferred arguments would otherwise show intermediate bindings.
                        if error.code == "E1003" && !inferred(&actual) && !inferred(&expected) {
                            return self.type_mismatch(
                                error.span,
                                || expected.display(types),
                                || actual.display(types),
                            );
                        }
                        error
                    })?;
                }
                return Ok(());
            }
            (Type::Function(a, x), Type::Function(b, y))
                if a.is_empty() == b.is_empty()
                    && a.pure == b.pure
                    && (!a.pure || a.len() == b.len()) =>
            {
                for (a, b) in a.iter().zip(b.iter()) {
                    self.unify(a, b, types, span)?;
                }
                let common = a.len().min(b.len());
                let tail = |parameters: &[Type], result: &Type| {
                    if parameters.len() == common {
                        result.clone()
                    } else {
                        Type::function(parameters[common..].to_vec(), result.clone())
                    }
                };
                return self.unify(&tail(a, x), &tail(b, y), types, span);
            }
            _ => {}
        }
        Err(self.type_mismatch(span, || expected.display(types), || actual.display(types)))
    }

    /// Whether `actual` unifies with `expected` and `check` accepts the solutions that this takes,
    /// leaving every variable as it was: `check` is asked while the variables that the trial
    /// solved hold their solutions, which are open again afterwards, and no diagnostic is reported
    /// (A32). A solved variable is only ever set by `unify`, so the trial undoes each of its
    /// changes.
    pub(super) fn unifies(
        &mut self,
        actual: &Type,
        expected: &Type,
        types: &TypeContext<'_>,
        check: impl FnOnce(&Self) -> bool,
    ) -> bool {
        let outer = self.trial.replace(Vec::new());
        let unified = self.unify(actual, expected, types, Span::default()).is_ok();
        let solved = std::mem::replace(&mut self.trial, outer).unwrap_or_default();
        let accepted = unified && check(self);
        for id in solved {
            self.solutions[id] = None;
        }
        accepted
    }

    pub(super) fn set_quiet(&mut self, quiet: bool) {
        self.quiet = quiet;
    }

    pub(super) fn begin_watermark(&mut self) -> InferenceWatermark {
        InferenceWatermark {
            solutions_len: self.solutions.len(),
            outer_trial: self.trial.replace(Vec::new()),
            was_quiet: self.quiet,
        }
    }

    pub(super) fn commit_watermark(&mut self, mark: InferenceWatermark) {
        let solved = std::mem::replace(&mut self.trial, mark.outer_trial).unwrap_or_default();
        if let Some(outer) = &mut self.trial {
            for id in solved {
                if id < mark.solutions_len {
                    outer.push(id);
                }
            }
        }
        self.quiet = mark.was_quiet;
    }

    pub(super) fn rollback_watermark(&mut self, mark: InferenceWatermark) {
        let solved = std::mem::replace(&mut self.trial, mark.outer_trial).unwrap_or_default();
        for id in solved {
            if id < mark.solutions_len {
                self.solutions[id] = None;
            }
        }
        self.solutions.truncate(mark.solutions_len);
        self.defaults.retain(|&id, _| id < mark.solutions_len);
        self.quiet = mark.was_quiet;
    }

    /// The open variables that occur in `ty` once its solved variables are followed (A32).
    pub(super) fn open_variables(&self, ty: &Type) -> BTreeSet<usize> {
        let found = std::cell::RefCell::new(BTreeSet::new());
        self.reaches(ty, &|id| {
            found.borrow_mut().insert(id);
            false
        });
        found.into_inner()
    }

    pub fn default_numeric(&mut self, ty: &Type, default: Type) {
        if let Type::Infer(id) = ty {
            self.defaults.entry(*id).or_insert(default);
        }
    }

    /// Whether `ty` is still the open type of a number literal, which takes a
    /// numeric default and so is never a reference.
    pub fn is_numeric_literal(&self, ty: &Type) -> bool {
        let root = self.resolve(ty);
        matches!(root, Type::Infer(_))
            && self
                .defaults
                .keys()
                .any(|id| self.resolve(&Type::Infer(*id)) == root)
    }

    /// Whether the open variable `root` occurs in `ty` once its solved variables are followed (A27).
    pub(super) fn mentions(&self, ty: &Type, root: usize) -> bool {
        self.reaches(ty, &|id| id == root)
    }

    /// Whether `ty` still holds an open variable once its solved variables are followed. A type
    /// that holds none never holds one again: a solved variable stays solved (A27).
    pub(super) fn is_open(&self, ty: &Type) -> bool {
        self.reaches(ty, &|_| true)
    }

    /// Whether an open variable that `open` accepts occurs in `ty`, without copying the type.
    fn reaches(&self, ty: &Type, open: &impl Fn(usize) -> bool) -> bool {
        let mut ty = ty;
        while let Type::Infer(id) = ty {
            match &self.solutions[*id] {
                Some(solution) => ty = solution,
                None => return open(*id),
            }
        }
        match ty {
            Type::Partial(partial) => partial.trailing.iter().any(|ty| self.reaches(ty, open)),
            Type::Application(head, arguments) => {
                self.reaches(head, open) || arguments.iter().any(|ty| self.reaches(ty, open))
            }
            Type::Array(inner)
            | Type::ArrayView(inner)
            | Type::List(inner)
            | Type::Vec(inner)
            | Type::Shared(inner, _)
            | Type::Once(inner)
            | Type::FnPtr(inner)
            | Type::Reference(inner, _) => self.reaches(inner, open),
            Type::FixedPoint(_, scale) => self.reaches(scale, open),
            Type::FixedArray(element, length) => {
                self.reaches(element, open) || self.reaches(length, open)
            }
            Type::Tuple(elements) => elements.iter().any(|ty| self.reaches(ty, open)),
            Type::Function(parameters, result) => {
                parameters.iter().any(|ty| self.reaches(ty, open)) || self.reaches(result, open)
            }
            Type::Record(_, arguments) | Type::Union(_, arguments) => {
                arguments.iter().any(|ty| self.reaches(ty, open))
            }
            _ => false,
        }
    }

    /// The default that the open type of a number literal takes when nothing decides it.
    pub(super) fn numeric_default(&self, ty: &Type) -> Option<Type> {
        let root = self.resolve(ty);
        if !matches!(root, Type::Infer(_)) {
            return None;
        }
        self.defaults
            .iter()
            .find(|(id, _)| self.resolve(&Type::Infer(**id)) == root)
            .map(|(_, default)| default.clone())
    }

    fn apply_defaults(&mut self) {
        for (id, default) in self.defaults.clone() {
            if let Type::Infer(root) = self.resolve(&Type::Infer(id)) {
                self.solutions[root] = Some(default);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Operation {
    Binary(BinaryOp),
    Unary(UnaryOp),
    Builtin(Builtin),
}

struct Method {
    name: String,
    signature: Result<Signature, Diagnostic>,
    operation: Option<Operation>,
    default: Option<usize>,
}

impl Method {
    fn signature(&self, span: Span) -> Result<&Signature, Diagnostic> {
        self.signature.as_ref().map_err(|error| {
            let mut error = error.clone();
            error.span = span;
            error
        })
    }
}

struct Class {
    name: String,
    variable: String,
    arity: usize,
    superclasses: Vec<Constraint>,
    methods: Vec<Method>,
    conventions: Vec<MethodConventions>,
    builtin: bool,
}

#[derive(Default)]
struct MethodConventions {
    mutable: Box<[bool]>,
    reads: Box<[bool]>,
    pure: bool,
}

pub(super) struct Classes {
    declarations: Vec<Class>,
    names: BTreeMap<String, usize>,
    instances: Vec<InstanceTemplate>,
    /// NC04: built-in 3-argument indexing instances (`Index<Self, Key, Output>` and
    /// `IndexMut<Self, Key, Value>`), keyed uniquely by `(Self, Key)`.
    index_instances: Vec<IndexInstanceTemplate>,
    index_mut_instances: Vec<IndexInstanceTemplate>,
    /// NC20: built-in 3-argument mutable-window instances (`IndexBorrowMut<Self, Key, Output>`),
    /// restricted to `std` and keyed uniquely by `(Self, Key)`.
    index_borrow_mut_instances: Vec<IndexInstanceTemplate>,
    /// NC20: built-in 2-argument compound-assignment instances (`AddAssign`..`RemAssign`),
    /// keyed uniquely by `(class, Target, Rhs)`.
    assign_instances: Vec<AssignInstanceTemplate>,
    assign_heads: BTreeMap<(usize, Option<HeadKey>, Option<HeadKey>), Vec<usize>>,
    /// NC19: unified arithmetic operator table (`Add`..`Pow` and `Neg`), holding both multi-type
    /// operator extension instances (`Extension`) and non-intrinsic 1-argument instances (`SameType`).
    operator_instances: Vec<OperatorInstanceTemplate>,
    operator_heads: BTreeMap<(usize, Option<HeadKey>, Option<HeadKey>), Vec<usize>>,
    oei_classes: BTreeSet<usize>,
    oei_lr_heads: BTreeMap<usize, BTreeSet<HeadKey>>,
    oei_lro_heads: BTreeMap<usize, BTreeSet<HeadKey>>,
    /// The instances by class and the outermost constructor of their head (`head_constructor`), in
    /// declaration order (PB08 O3(b)). A head that has no such constructor (a variable, an
    /// application, a reference, a function...) or that holds an erroneous type, which unifies
    /// with anything, is under `None`: `matching_instance` tries those for every type.
    lookup: BTreeMap<(usize, Option<HeadKey>), Vec<usize>>,
    function_reads: BTreeMap<String, Box<[bool]>>,
    /// Function IDs of handwritten class default methods and non-derived instance methods (NS05).
    user_written_methods: BTreeSet<usize>,
    /// The synthesized declarations behind anonymous unions (A24): a union of one of them has the
    /// structural instances of `structural` (A26).
    anonymous: BTreeSet<usize>,
}

pub(super) struct IndexInstanceTemplate {
    self_ty: Type,
    key_ty: Type,
    output_ty: Type,
    /// A37: whether the declared `Output` carries loans (borrows its base container).
    borrows_base: bool,
    /// Variable order of the generated instance `FunctionDecl` (`polymorph::variables(&sig)`).
    variables: Vec<String>,
    constraints: Vec<Constraint>,
    function: usize,
    span: Span,
    origin: ModuleOrigin,
}

pub(super) struct AssignInstanceTemplate {
    class: usize,
    op: BinaryOp,
    target_ty: Type,
    rhs_ty: Type,
    variables: Vec<String>,
    constraints: Vec<Constraint>,
    function: usize,
    span: Span,
    origin: ModuleOrigin,
}

pub(super) struct ResolvedAssignOp {
    pub(super) function: usize,
    pub(super) type_args: Vec<Type>,
    pub(super) constraints: Vec<Constraint>,
    pub(super) call_signature: Type,
}

pub(super) struct ResolvedIndex {
    pub(super) function: usize,
    pub(super) type_args: Vec<Type>,
    pub(super) output_ty: Type,
    pub(super) borrows_base: bool,
    pub(super) constraints: Vec<Constraint>,
    pub(super) call_signature: Type,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OperatorTarget {
    Extension { function: usize },
    SameType,
}

#[derive(Clone, Debug)]
pub(super) struct OperatorInstanceTemplate {
    pub(super) class: usize,
    pub(super) left: Type,
    pub(super) right: Option<Type>,
    pub(super) output: Type,
    pub(super) variables: Vec<String>,
    pub(super) constraints: Vec<Constraint>,
    pub(super) target: OperatorTarget,
    pub(super) span: Span,
    pub(super) origin: ModuleOrigin,
}

pub(super) struct ResolvedOperator {
    pub(super) function: usize,
    pub(super) type_args: Vec<Type>,
    pub(super) output_ty: Type,
    pub(super) constraints: Vec<Constraint>,
    pub(super) call_signature: Type,
}

struct InstanceTemplate {
    class: usize,
    head: Type,
    /// `variables(&head)`, which every trial of `matching_instance` instantiates (PB08 O3(b)).
    variables: Vec<String>,
    constraints: Vec<Constraint>,
    methods: Vec<(usize, Vec<Type>)>,
    span: Span,
    origin: ModuleOrigin,
    derived: bool,
}

pub(super) fn binary_class(operator: BinaryOp) -> &'static str {
    use BinaryOp::*;
    match operator {
        Add => "Add",
        Subtract => "Sub",
        Multiply => "Mul",
        Divide => "Div",
        Remainder => "Rem",
        Equal | NotEqual => "Eq",
        Less | LessEqual | Greater | GreaterEqual => "Ord",
        BitAnd | BitOr | BitXor | ShiftLeft | ShiftRight | ShiftRightUnsigned => "Bits",
        Power => "Pow",
        And | Or | Pipe => unreachable!("non-overloadable operators"),
    }
}

/// NC03 (D1-A): arithmetic operator classes whose user/std instances take shared references
/// (`ref 'a`) so non-Copy types (`BigInt`, `Tensor`, user records) can be used in expressions
/// without moving operands, while intrinsic scalar/SIMD/string operations keep their existing IR
/// and `Add.add` method-value signatures.
fn borrowed_arithmetic_class(name: &str) -> bool {
    matches!(name, "Add" | "Sub" | "Mul" | "Div" | "Rem" | "Pow" | "Neg")
}

/// Built-in class names; they share the type namespace with record types.
pub(crate) const BUILTIN_CLASSES: [&str; 42] = [
    "SimdVector",
    "SimdNumeric",
    "SimdMask",
    "Add",
    "Sub",
    "Mul",
    "Div",
    "Rem",
    "Eq",
    "Ord",
    "Bits",
    "Neg",
    "Integer",
    "SignedInteger",
    "UnsignedInteger",
    "Float",
    "Numeric",
    "Copy",
    "Capture",
    "Send",
    "Display",
    "Parse",
    "Hash",
    "Default",
    "Elementary",
    "Drop",
    "Format",
    "Pow",
    "Err",
    "Encode",
    "Decode",
    "Arbitrary",
    "Sync",
    "AtomicValue",
    "Index",
    "IndexMut",
    "IndexBorrowMut",
    "AddAssign",
    "SubAssign",
    "MulAssign",
    "DivAssign",
    "RemAssign",
];

/// The qualified name of std's `Monoid` class (F15); a program cannot declare a module `Monoid`.
const MONOID_CLASS: &str = "Monoid.Monoid";

/// `E1039`: a `Monoid` of a type that holds a floating-point number (F15).
fn monoid_float(ty: &Type, types: &TypeContext<'_>, span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::MonoidFloatInstance,
        format!(
            "no Monoid instance for {}: it holds a floating-point number, whose operations are not associative, so Parallel.fold could differ from Array.fold_monoid; accumulate in integers (fixed point) or use Parallel.sum for a documented order",
            ty.display(types)
        ),
        span,
    )
    .with_help(
        "accumulate in integers (fixed point), or use 'Parallel.sum' or 'Array.sum_pairwise' for floating-point sums",
    )
}

fn monoid_inexact_product(ty: &Type, types: &TypeContext<'_>, span: Span) -> Option<Diagnostic> {
    let Type::Record(id, args) = ty else {
        return None;
    };
    if types.records[*id].origin == ModuleOrigin::Std
        && types.records[*id].name == "Monoids.Product"
        && matches!(args.first(), Some(Type::FixedPoint(_, s)) if !matches!(**s, Type::Length(0)))
    {
        return Some(Diagnostic::of(
            DiagnosticKind::MonoidFloatInstance,
            format!(
                "no Monoid instance for {}: scaled fixed-point multiplication rounds, so Product is not associative",
                ty.display(types)
            ),
            span,
        ));
    }
    None
}
/// written, and the function of each method with the method's name.
pub(super) struct InstanceView<'a> {
    pub(super) class: usize,
    pub(super) head: &'a Type,
    pub(super) extra_args: Vec<&'a Type>,
    pub(super) derived: bool,
    pub(super) span: Span,
    pub(super) methods: Vec<(usize, &'a str)>,
}

impl Classes {
    /// The name of a class: a built-in class's name, or a user class's `Module.Name`.
    pub(super) fn declared_name(&self, class: usize) -> &str {
        &self.declarations[class].name
    }

    pub(super) fn class_is_builtin(&self, class: usize) -> bool {
        self.declarations[class].builtin
    }

    /// The class named `name` (`Add`, or a user class as `Module.Name`).
    pub(super) fn class_id(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied()
    }

    pub(super) fn method_name(&self, class: usize, method: usize) -> &str {
        &self.declarations[class].methods[method].name
    }

    pub(super) fn method_signature_at(&self, class: usize, method: usize) -> Option<&Signature> {
        self.declarations[class]
            .methods
            .get(method)
            .and_then(|method| method.signature.as_ref().ok())
    }

    pub(super) fn index_method(&self, function: usize) -> Option<crate::check::IndexMethodKind> {
        self.index_instances
            .iter()
            .find(|inst| inst.function == function)
            .map(|inst| crate::check::IndexMethodKind::Read {
                borrows_base: inst.borrows_base,
            })
            .or_else(|| {
                self.index_mut_instances
                    .iter()
                    .any(|inst| inst.function == function)
                    .then_some(crate::check::IndexMethodKind::Write)
            })
            .or_else(|| {
                self.index_borrow_mut_instances
                    .iter()
                    .any(|inst| inst.function == function)
                    .then_some(crate::check::IndexMethodKind::BorrowMut)
            })
            .or_else(|| {
                self.assign_instances
                    .iter()
                    .find(|inst| inst.function == function)
                    .map(|inst| crate::check::IndexMethodKind::AssignOp(inst.op))
            })
    }

    pub(super) fn instance_views(&self) -> Vec<InstanceView<'_>> {
        let mut views: Vec<InstanceView<'_>> = self
            .instances
            .iter()
            .map(|instance| InstanceView {
                class: instance.class,
                head: &instance.head,
                extra_args: Vec::new(),
                derived: instance.derived,
                span: instance.span,
                methods: instance
                    .methods
                    .iter()
                    .zip(&self.declarations[instance.class].methods)
                    .map(|((function, _), method)| (*function, method.name.as_str()))
                    .collect(),
            })
            .collect();
        if let Some(&class) = self.names.get("Index") {
            for instance in &self.index_instances {
                views.push(InstanceView {
                    class,
                    head: &instance.self_ty,
                    extra_args: vec![&instance.key_ty, &instance.output_ty],
                    derived: false,
                    span: instance.span,
                    methods: vec![(instance.function, "index")],
                });
            }
        }
        if let Some(&class) = self.names.get("IndexMut") {
            for instance in &self.index_mut_instances {
                views.push(InstanceView {
                    class,
                    head: &instance.self_ty,
                    extra_args: vec![&instance.key_ty, &instance.output_ty],
                    derived: false,
                    span: instance.span,
                    methods: vec![(instance.function, "index_mut")],
                });
            }
        }
        if let Some(&class) = self.names.get("IndexBorrowMut") {
            for instance in &self.index_borrow_mut_instances {
                views.push(InstanceView {
                    class,
                    head: &instance.self_ty,
                    extra_args: vec![&instance.key_ty, &instance.output_ty],
                    derived: false,
                    span: instance.span,
                    methods: vec![(instance.function, "index_borrow_mut")],
                });
            }
        }
        for instance in &self.assign_instances {
            let (_, method_name) = assign_class_info(&self.declarations[instance.class].name)
                .expect("assign instance class");
            views.push(InstanceView {
                class: instance.class,
                head: &instance.target_ty,
                extra_args: vec![&instance.rhs_ty],
                derived: false,
                span: instance.span,
                methods: vec![(instance.function, method_name)],
            });
        }
        for instance in &self.operator_instances {
            let OperatorTarget::Extension { function } = instance.target else {
                continue;
            };
            let method_name = self.declarations[instance.class].methods[0].name.as_str();
            let extra_args = match &instance.right {
                Some(right) => vec![right, &instance.output],
                None => vec![&instance.output],
            };
            views.push(InstanceView {
                class: instance.class,
                head: &instance.left,
                extra_args,
                derived: false,
                span: instance.span,
                methods: vec![(function, method_name)],
            });
        }
        views
    }

    pub(super) fn reads_parameter(&self, function: &str, index: usize) -> bool {
        self.function_reads
            .get(function)
            .and_then(|reads| reads.get(index))
            == Some(&true)
    }

    pub(super) fn has_user_written_body(&self, function: usize) -> bool {
        self.user_written_methods.contains(&function)
    }

    pub fn collect(
        modules: &[ModuleInput<'_>],
        names: &Names,
        types: &TypeContext<'_>,
        diagnostics: &mut Diagnostics,
    ) -> Result<Self, Diagnostic> {
        use BinaryOp::*;
        let mut classes = Self {
            declarations: Vec::new(),
            names: BTreeMap::new(),
            instances: Vec::new(),
            index_instances: Vec::new(),
            index_mut_instances: Vec::new(),
            index_borrow_mut_instances: Vec::new(),
            assign_instances: Vec::new(),
            assign_heads: BTreeMap::new(),
            operator_instances: Vec::new(),
            operator_heads: BTreeMap::new(),
            oei_classes: BTreeSet::new(),
            oei_lr_heads: BTreeMap::new(),
            oei_lro_heads: BTreeMap::new(),
            lookup: BTreeMap::new(),
            function_reads: BTreeMap::new(),
            user_written_methods: BTreeSet::new(),
            anonymous: names.anonymous_unions.iter().copied().collect(),
        };
        for name in BUILTIN_CLASSES {
            classes
                .names
                .insert(name.into(), classes.declarations.len());
            classes.declarations.push(Class {
                name: name.into(),
                variable: "a".into(),
                arity: 0,
                superclasses: Vec::new(),
                methods: Vec::new(),
                conventions: Vec::new(),
                builtin: true,
            });
        }
        classes.declarations[classes.names["Ord"]]
            .superclasses
            .push(Constraint {
                class: classes.names["Eq"],
                ty: Type::Variable("a".into()),
                span: Span::default(),
            });
        for (name, operator) in [
            ("add", Add),
            ("sub", Subtract),
            ("mul", Multiply),
            ("div", Divide),
            ("rem", Remainder),
            ("eq", Equal),
            ("ne", NotEqual),
            ("lt", Less),
            ("le", LessEqual),
            ("gt", Greater),
            ("ge", GreaterEqual),
            ("bit_and", BitAnd),
            ("bit_or", BitOr),
            ("bit_xor", BitXor),
            ("shl", ShiftLeft),
            ("shr", ShiftRight),
            ("ushr", ShiftRightUnsigned),
            ("pow", Power),
        ] {
            let class = classes.names[binary_class(operator)];
            let value = Type::Variable("a".into());
            let comparison = matches!(
                operator,
                Equal | NotEqual | Less | LessEqual | Greater | GreaterEqual
            );
            let result = if comparison {
                Type::Bool
            } else {
                value.clone()
            };
            let parameter = if comparison {
                Type::Reference(Box::new(value), false)
            } else {
                value
            };
            classes.declarations[class].methods.push(Method {
                name: name.into(),
                signature: Ok(Signature {
                    parameters: vec![parameter.clone(), parameter],
                    result,
                }),
                operation: Some(Operation::Binary(operator)),
                default: None,
            });
        }
        for (class, name, operator) in [
            ("Neg", "neg", UnaryOp::Negate),
            ("Bits", "bit_not", UnaryOp::BitNot),
        ] {
            let class = classes.names[class];
            let a = Type::Variable("a".into());
            classes.declarations[class].methods.push(Method {
                name: name.into(),
                signature: Ok(Signature {
                    parameters: vec![a.clone()],
                    result: a,
                }),
                operation: Some(Operation::Unary(operator)),
                default: None,
            });
        }
        let a = Type::Variable("a".into());
        let option = names
            .std_type("Maybe", "Maybe", vec![a.clone()].into(), Span::default())
            .and_then(|ty| {
                if let Type::Union(id, args) = &ty {
                    let union = &types.unions[*id];
                    let cases = types.union_payloads(*id, args);
                    if union.cases.len() == 2
                        && union.cases.iter().zip(cases).all(|((name, _), payload)| {
                            (name == "None" && payload.is_none())
                                || (name == "Some" && payload == Some(a.clone()))
                        })
                    {
                        return Ok(ty);
                    }
                }
                Err(Diagnostic::of(
                    DiagnosticKind::StdItemMissing,
                    "Parse needs the standard union Maybe<'a> = None | Some of 'a",
                    Span::default(),
                ))
            });
        // Custom std inputs may omit Maybe. Only using Parse then reports
        // its unavailable signature; unrelated programs still type-check.
        for (class, name, builtin, signature) in [
            (
                "Display",
                "display",
                Builtin::Display,
                Ok(Signature {
                    parameters: vec![Type::Reference(Box::new(a), false)],
                    result: Type::String,
                }),
            ),
            (
                "Parse",
                "parse",
                Builtin::Parse,
                option.map(|result| Signature {
                    parameters: vec![Type::Reference(Box::new(Type::String), false)],
                    result,
                }),
            ),
        ] {
            let class = classes.names[class];
            classes.declarations[class].methods.push(Method {
                name: name.into(),
                signature,
                operation: Some(Operation::Builtin(builtin)),
                default: None,
            });
        }
        classes.declarations[classes.names["Default"]]
            .methods
            .push(Method {
                name: "default".into(),
                signature: Ok(Signature {
                    parameters: Vec::new(),
                    result: Type::Variable("a".into()),
                }),
                operation: Some(Operation::Builtin(Builtin::Default)),
                default: None,
            });
        classes.declarations[classes.names["Hash"]]
            .methods
            .push(Method {
                name: "hash".into(),
                signature: Ok(Signature {
                    parameters: vec![Type::Reference(Box::new(Type::Variable("a".into())), false)],
                    result: Type::Integer(64, false),
                }),
                operation: Some(Operation::Builtin(Builtin::Hash)),
                default: None,
            });
        // `Format.format value spec` shows a value under the text of a validated
        // `{value:spec}` hole; only user instances implement it.
        classes.declarations[classes.names["Format"]]
            .methods
            .push(Method {
                name: "format".into(),
                signature: Ok(Signature {
                    parameters: vec![
                        Type::Reference(Box::new(Type::Variable("a".into())), false),
                        Type::Reference(Box::new(Type::String), false),
                    ],
                    result: Type::String,
                }),
                operation: None,
                default: None,
            });
        classes.declarations[classes.names["Drop"]]
            .methods
            .push(Method {
                name: "drop".into(),
                signature: Ok(Signature {
                    parameters: vec![Type::Reference(Box::new(Type::Variable("a".into())), true)],
                    result: Type::Unit,
                }),
                operation: None,
                default: None,
            });
        // `Err.msg error` describes an error that a `try ... with` handler returns.
        classes.declarations[classes.names["Err"]]
            .methods
            .push(Method {
                name: "msg".into(),
                signature: Ok(Signature {
                    parameters: vec![Type::Reference(Box::new(Type::Variable("a".into())), false)],
                    result: Type::String,
                }),
                operation: None,
                default: None,
            });
        // `Encode.encode value` and `Decode.decode json` convert through the data model of the
        // std module `Json` (D08). Std and user source instances implement them, so the methods
        // have no operation; an anonymous union alone has built-in instances
        // (`Specializer::union_codec`, A26).
        let json = |class: &str| {
            let span = Span::default();
            let value = names.std_type("Json", "Value", Box::default(), span);
            let error = names.std_type("Json", "Error", Box::default(), span);
            value.and_then(|value| Ok((value, error?))).map_err(|_| {
                Diagnostic::of(
                    DiagnosticKind::StdItemMissing,
                    format!("{class} needs the standard module Json"),
                    span,
                )
            })
        };
        let result = |ok: Type, error: Type| {
            names
                .std_type("Result", "Result", vec![ok, error].into(), Span::default())
                .map_err(|_| {
                    Diagnostic::of(
                        DiagnosticKind::StdItemMissing,
                        "Encode and Decode need the standard union Result<'a, 'e>",
                        Span::default(),
                    )
                })
        };
        let a = Type::Variable("a".into());
        let encode = json("Encode").and_then(|(value, error)| {
            Ok(Signature {
                parameters: vec![Type::Reference(Box::new(a.clone()), false)],
                result: result(value, error)?,
            })
        });
        let decode = json("Decode").and_then(|(value, error)| {
            Ok(Signature {
                parameters: vec![Type::Reference(Box::new(value), false)],
                result: result(a.clone(), error)?,
            })
        });
        for (class, name, signature) in [("Encode", "encode", encode), ("Decode", "decode", decode)]
        {
            classes.declarations[classes.names[class]]
                .methods
                .push(Method {
                    name: name.into(),
                    signature,
                    operation: None,
                    default: None,
                });
        }
        // A21: `Arbitrary.arbitrary()` is the generator of `Gen` for a type, which the property
        // tests of contracts build their inputs from.
        let generator = names
            .std_type(
                "Gen",
                "Gen",
                vec![Type::Variable("a".into())].into(),
                Span::default(),
            )
            .map(|result| Signature {
                parameters: Vec::new(),
                result,
            })
            .map_err(|_| {
                Diagnostic::of(
                    DiagnosticKind::StdItemMissing,
                    "Arbitrary needs the standard module Gen",
                    Span::default(),
                )
            });
        classes.declarations[classes.names["Arbitrary"]]
            .methods
            .push(Method {
                name: "arbitrary".into(),
                signature: generator,
                operation: None,
                default: None,
            });
        for &ModuleInput {
            name: module,
            program,
            ..
        } in modules
        {
            for declaration in &program.classes {
                if diagnostics.is_full() {
                    break;
                }
                let collected = (|| {
                    let qualified = format!("{module}.{}", declaration.name.text);
                    if declaration.name.text == "_"
                        || classes.names.contains_key(&declaration.name.text)
                        || classes
                            .names
                            .insert(qualified.clone(), classes.declarations.len())
                            .is_some()
                    {
                        return Err(duplicate(&declaration.name));
                    }
                    let mut methods = Vec::new();
                    let mut seen = BTreeSet::new();
                    let arity = higher_kinds::arity(&declaration.kind, declaration.variable.span)?;
                    let kinds = BTreeMap::from([(declaration.variable.text.clone(), arity)]);
                    let mut conventions = Vec::new();
                    for method in &declaration.methods {
                        if method.name.text == "_" || !seen.insert(&method.name.text) {
                            return Err(duplicate(&method.name));
                        }
                        if !method.constraints.is_empty() {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ClassMethodConstraint,
                                "class methods use the class parameter; method-specific constraints are not supported",
                                method.name.span,
                            ));
                        }
                        for ty in method
                            .parameters
                            .iter()
                            .chain(std::iter::once(&method.result))
                        {
                            if !classes.inline_constraints(ty, module, names)?.is_empty() {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::ClassMethodConstraint,
                                    "class methods cannot add constraints to the class parameter",
                                    method.name.span,
                                ));
                            }
                        }
                        let mut reads = Vec::new();
                        let signature = Signature {
                            parameters: method
                                .parameters
                                .iter()
                                .map(|ty| {
                                    if let TypeExprKind::Mut(inner) = &ty.kind {
                                        reads.push(false);
                                        if method.pure {
                                            return Err(Diagnostic::of(DiagnosticKind::PureMethodMutableReference, "a pure class method cannot take a mutable reference", ty.span));
                                        }
                                        if !names.borrowing_modules.contains(module) {
                                            return Err(Diagnostic::of(DiagnosticKind::MutParameterNeedsEdition2027,
                                                "'mut T' parameter conventions require edition 2027",
                                                ty.span,
                                            ));
                                        }
                                        return Ok(Type::Reference(
                                            Box::new(resolve_type_with_kinds(
                                                inner, module, names, &kinds,
                                            )?),
                                            true,
                                        ));
                                    }
                                    let owned = matches!(ty.kind, TypeExprKind::Own(_));
                                    let expression = match &ty.kind {
                                        TypeExprKind::Own(inner) => inner.as_ref(),
                                        _ => ty,
                                    };
                                    let resolved = resolve_type_with_kinds(expression, module, names, &kinds)?;
                                    if method.pure {
                                        pure_rules::check_parameter(&Parameter {
                                            name: method.name.clone(),
                                            mutable: false,
                                            ty: ty.clone(),
                                            json: None,
                                        }, &resolved, owned, types)?;
                                    }
                                    let read = method.pure && pure_rules::borrow_parameter(&resolved, owned, types);
                                    reads.push(read);
                                    Ok(if read { Type::Reference(Box::new(resolved), false) } else { resolved })
                                })
                                .collect::<Result<_, _>>()?,
                            result: resolve_type_with_kinds(&method.result, module, names, &kinds)?,
                        };
                        validate_size(&signature.as_type(), types, method.name.span)?;
                        bounded_type(&signature.as_type(), method.name.span)?;
                        let signature_variables = variables(&signature.as_type());
                        if !signature_variables.contains(&declaration.variable.text)
                            || (arity == 0
                                && signature_variables != [declaration.variable.text.clone()])
                        {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ClassMethodTypeVariable,
                                "each class method must mention exactly the declared class type variable",
                                method.name.span,
                            ));
                        }
                        methods.push(Method {
                            name: method.name.text.clone(),
                            signature: Ok(signature),
                            operation: None,
                            default: None,
                        });
                        conventions.push(MethodConventions {
                            mutable: method
                                .parameters
                                .iter()
                                .map(|ty| matches!(ty.kind, TypeExprKind::Mut(_)))
                                .collect(),
                            reads: reads.into(),
                            pure: method.pure,
                        });
                    }
                    if methods.is_empty() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ClassWithoutMethods,
                            "a class needs at least one method",
                            declaration.name.span,
                        ));
                    }
                    classes.declarations.push(Class {
                        name: qualified,
                        variable: declaration.variable.text.clone(),
                        arity,
                        superclasses: Vec::new(),
                        methods,
                        conventions,
                        builtin: false,
                    });
                    Ok(())
                })();
                if let Err(error) = collected {
                    diagnostics.push(error);
                }
            }
            if diagnostics.is_full() {
                break;
            }
        }
        diagnostics.check()?;
        for input in modules {
            for declaration in &input.program.classes {
                let id = classes.names[&format!("{}.{}", input.name, declaration.name.text)];
                let constraints =
                    classes.resolve_constraints(&declaration.superclasses, input.name, names)?;
                if constraints.iter().any(|constraint| matches!(&constraint.ty, Type::Variable(name) if name == &declaration.variable.text) && classes.declarations[constraint.class].arity != classes.declarations[id].arity) {
                    return Err(Diagnostic::of(DiagnosticKind::SuperclassKindMismatch, "superclass parameter kind does not match the class parameter", declaration.variable.span));
                }
                if constraints.iter().any(|constraint| {
                    variables(&constraint.ty)
                        .iter()
                        .any(|variable| variable != &declaration.variable.text)
                }) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::SuperclassTypeVariable,
                        "superclasses may mention only the class type variable",
                        declaration.name.span,
                    ));
                }
                classes.declarations[id].superclasses = constraints;
            }
        }
        classes.validate_superclasses()?;
        // A14 D11: a `dyn` type that cannot be dispatched is reported wherever it is written.
        for input in modules {
            for expression in &input.program.dyn_types {
                if let Ok(Type::Dyn(dyn_type)) = resolve_type(expression, input.name, names)
                    && let Err(reason) = classes.dyn_slots(&dyn_type)
                {
                    diagnostics.push(classes.dyn_error(&dyn_type, &reason, expression.span));
                }
            }
        }
        diagnostics.check()?;
        Ok(classes)
    }

    pub(super) fn class_name(
        &self,
        name: &Ident,
        module: &str,
        names: &Names,
    ) -> Result<&str, Diagnostic> {
        Ok(&self.declarations[self.resolve(names, module, name)?].name)
    }

    pub(super) fn method_signature(&self, class: &str, method: &str) -> Option<&Signature> {
        self.declarations[*self.names.get(class)?]
            .methods
            .iter()
            .find(|candidate| candidate.name == method)?
            .signature
            .as_ref()
            .ok()
    }

    pub(super) fn default_function(&self, class: &str, method: &str) -> Option<usize> {
        self.declarations[*self.names.get(class)?]
            .methods
            .iter()
            .find(|candidate| candidate.name == method)?
            .default
    }

    pub(super) fn instance_functions(
        &self,
    ) -> impl Iterator<Item = (Span, &Type, &str, usize, &[Type])> {
        self.instances.iter().flat_map(move |instance| {
            instance
                .methods
                .iter()
                .enumerate()
                .map(move |(index, (id, arguments))| {
                    (
                        instance.span,
                        &instance.head,
                        self.declarations[instance.class].methods[index]
                            .name
                            .as_str(),
                        *id,
                        arguments.as_slice(),
                    )
                })
        })
    }

    pub(super) fn constraint_kinds(
        &self,
        expressions: &[ConstraintExpr],
        module: &str,
        names: &Names,
    ) -> Result<BTreeMap<String, usize>, Diagnostic> {
        let mut kinds = BTreeMap::new();
        for expression in expressions {
            if let (ConstraintName::Class(name), TypeExprKind::Variable(variable)) =
                (&expression.name, &expression.ty.kind)
            {
                let class = self.resolve(names, module, name)?;
                let arity = self.declarations[class].arity;
                if kinds
                    .insert(variable.clone(), arity)
                    .is_some_and(|previous| previous != arity)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::TypeVariableKindConflict,
                        "type variable is constrained at incompatible kinds",
                        expression.ty.span,
                    ));
                }
            }
        }
        Ok(kinds)
    }

    pub(super) fn constraint_type(
        &self,
        expression: &ConstraintExpr,
        module: &str,
        names: &Names,
        kinds: &BTreeMap<String, usize>,
    ) -> Result<Type, Diagnostic> {
        if let ConstraintName::Class(name) = &expression.name {
            let class = self.resolve(names, module, name)?;
            if self.declarations[class].arity > 0 {
                return higher_kinds::resolve_constructor(
                    &expression.ty,
                    self.declarations[class].arity,
                    module,
                    names,
                );
            }
        }
        resolve_type_with_kinds(&expression.ty, module, names, kinds)
    }

    fn resolve_constraints(
        &self,
        expressions: &[ConstraintExpr],
        module: &str,
        names: &Names,
    ) -> Result<Vec<Constraint>, Diagnostic> {
        if expressions.len() > MAX_CONSTRAINTS {
            return Err(Diagnostic::of(
                DiagnosticKind::ClassConstraintLimit,
                "too many class constraints",
                expressions[MAX_CONSTRAINTS].ty.span,
            ));
        }
        expressions
            .iter()
            .map(|expression| {
                let ConstraintName::Class(name) = &expression.name else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ClassContextNotAClass,
                        "class contexts require type class constraints",
                        expression.ty.span,
                    ));
                };
                let class = self
                    .resolve(names, module, name)
                    .map_err(|error| error.recode(DiagnosticKind::UnknownClassInContext))?;
                let ty = higher_kinds::resolve_constructor(
                    &expression.ty,
                    self.declarations[class].arity,
                    module,
                    names,
                )?;
                bounded_type(&ty, expression.ty.span)?;
                Ok(Constraint {
                    class,
                    ty,
                    span: name.span,
                })
            })
            .collect()
    }

    fn validate_superclasses(&self) -> Result<(), Diagnostic> {
        let mut states = vec![0; self.declarations.len()];
        for root in 0..states.len() {
            let mut pending = vec![(root, false, 0, Span::default())];
            while let Some((class, finished, depth, span)) = pending.pop() {
                if finished {
                    states[class] = 2;
                    continue;
                }
                if states[class] == 2 {
                    continue;
                }
                if states[class] == 1 {
                    return Err(Diagnostic::of(
                        DiagnosticKind::SuperclassCycle,
                        "superclass constraints form a cycle",
                        span,
                    ));
                }
                if depth >= 64 {
                    return Err(Diagnostic::of(
                        DiagnosticKind::SuperclassResolutionLimit,
                        "superclass resolution exceeds depth 64",
                        span,
                    ));
                }
                states[class] = 1;
                pending.push((class, true, depth, span));
                pending.extend(
                    self.declarations[class]
                        .superclasses
                        .iter()
                        .rev()
                        .map(|constraint| (constraint.class, false, depth + 1, constraint.span)),
                );
            }
        }
        Ok(())
    }

    fn superclasses(&self, constraint: &Constraint) -> Result<Vec<Constraint>, Diagnostic> {
        let mut pending = vec![(constraint.clone(), 0)];
        let mut result = Vec::new();
        let mut seen = BTreeSet::new();
        while let Some((current, depth)) = pending.pop() {
            if depth >= 64 || result.len() >= MAX_CONSTRAINTS {
                return Err(Diagnostic::of(
                    DiagnosticKind::SuperclassResolutionLimit,
                    "superclass constraint expansion exceeds the compiler limit",
                    constraint.span,
                ));
            }
            let class = &self.declarations[current.class];
            let substitutions = BTreeMap::from([(class.variable.clone(), current.ty)]);
            for superclass in &class.superclasses {
                let ty = substitute(&superclass.ty, &substitutions);
                bounded_type(&ty, constraint.span)?;
                if seen.insert((superclass.class, ty.clone())) {
                    let next = Constraint {
                        class: superclass.class,
                        ty,
                        span: constraint.span,
                    };
                    result.push(next.clone());
                    pending.push((next, depth + 1));
                }
            }
        }
        Ok(result)
    }

    /// The classes whose methods a `dyn` type of `roots` dispatches, in vtable order (A14 D5):
    /// each class after its superclasses, which follow their declaration order depth first; a
    /// class reached again keeps its first place. `validate_superclasses` rejected cycles.
    pub(super) fn vtable_classes(&self, roots: &[usize]) -> Vec<usize> {
        let mut order = Vec::new();
        let mut seen = BTreeSet::new();
        for &root in roots {
            let mut pending = vec![(root, false)];
            while let Some((class, finished)) = pending.pop() {
                if finished {
                    order.push(class);
                    continue;
                }
                if !seen.insert(class) {
                    continue;
                }
                pending.push((class, true));
                for superclass in self.declarations[class].superclasses.iter().rev() {
                    pending.push((superclass.class, false));
                }
            }
        }
        order
    }

    /// The class ids of the classes of a `dyn` type.
    pub(super) fn dyn_roots(&self, dyn_type: &DynType) -> Vec<usize> {
        dyn_type
            .classes
            .iter()
            .map(|name| self.names[name.as_ref()])
            .collect()
    }

    /// Whether a dyn value of `source` becomes one of `target` by switching its vtable (A14
    /// Phase 2): `source` dispatches every class of `target`, so the slots of `target` are
    /// slots of `source` too. `Dyn.of` checks the markers as constraints.
    pub(super) fn upcasts(&self, source: &DynType, target: &DynType) -> bool {
        let dispatched: BTreeSet<usize> = self
            .vtable_classes(&self.dyn_roots(source))
            .into_iter()
            .collect();
        self.dyn_roots(target)
            .iter()
            .all(|class| dispatched.contains(class))
    }

    /// The vtable slots of a `dyn` type as (declaring class, method index) in slot order, or why
    /// the type cannot be dispatched (A14 D6). The `Copy` and `Send` markers satisfy superclasses
    /// of those names; every other class needs methods whose first parameter alone is the class
    /// type, by value or by reference.
    pub(super) fn dyn_slots(&self, dyn_type: &DynType) -> Result<Vec<(usize, usize)>, String> {
        let roots = self.dyn_roots(dyn_type);
        if roots.is_empty() {
            let marker = if dyn_type.copy { "Copy" } else { "Send" };
            return Err(format!("{marker} has no methods to dispatch"));
        }
        if dyn_type.send && dyn_type.borrowed {
            return Err("a dyn value with a region holds borrows, so it cannot be Send".into());
        }
        for &root in &roots {
            let class = &self.declarations[root];
            if class.arity != 0 {
                return Err(format!("{} is higher-kinded", type_display(&class.name)));
            }
            if class.methods.is_empty() {
                return Err(format!(
                    "{} has no methods to dispatch",
                    type_display(&class.name)
                ));
            }
        }
        let mut slots = Vec::new();
        for id in self.vtable_classes(&roots) {
            let class = &self.declarations[id];
            let name = type_display(&class.name);
            if !roots.contains(&id) {
                if class.arity != 0 {
                    return Err(format!("superclass {name} is higher-kinded"));
                }
                if class.methods.is_empty() {
                    match class.name.as_str() {
                        "Copy" if dyn_type.copy => continue,
                        "Send" if dyn_type.send => continue,
                        "Copy" | "Send" => {
                            return Err(format!(
                                "superclass {name} needs the {name} marker; list {name} among the classes, as in dyn (Shapes.Shape, {name})"
                            ));
                        }
                        _ => {
                            return Err(format!(
                                "superclass {name} has no methods, so a dyn value cannot satisfy it"
                            ));
                        }
                    }
                }
            }
            if class.builtin && class.name == "Drop" {
                return Err("Drop runs by itself when a value is dropped".into());
            }
            let variable = Type::Variable(class.variable.clone());
            if let Some(superclass) = class
                .superclasses
                .iter()
                .find(|superclass| superclass.ty != variable)
            {
                return Err(format!(
                    "superclass {} of {name} constrains a type other than the class type",
                    type_display(&self.declarations[superclass.class].name)
                ));
            }
            for (index, method) in class.methods.iter().enumerate() {
                let Ok(signature) = &method.signature else {
                    return Err(format!(
                        "method {name}.{} has an invalid signature",
                        method.name
                    ));
                };
                let receiver = signature.parameters.first().is_some_and(|ty| {
                    *ty == variable
                        || matches!(ty, Type::Reference(target, _) if **target == variable)
                });
                if !receiver {
                    return Err(format!(
                        "method {name}.{} does not take the class type by value, ref, or ref mut as its first parameter",
                        method.name
                    ));
                }
                let mentions = |ty: &Type| variables(ty).contains(&class.variable);
                if signature.parameters[1..].iter().any(mentions) || mentions(&signature.result) {
                    return Err(format!(
                        "method {name}.{} uses the class type outside its first parameter",
                        method.name
                    ));
                }
                slots.push((id, index));
            }
        }
        Ok(slots)
    }

    /// The E1028 diagnostic for a `dyn` type that cannot be dispatched.
    pub(super) fn dyn_error(&self, dyn_type: &DynType, reason: &str, span: Span) -> Diagnostic {
        let classes: Vec<String> = dyn_type
            .classes
            .iter()
            .map(|name| type_display(name))
            .collect();
        let constraint = match classes.as_slice() {
            [] => "a class constraint".to_owned(),
            [class] => format!("a {class} constraint"),
            _ => format!("{} constraints", classes.join(" and ")),
        };
        Diagnostic::of(
            DiagnosticKind::DynIncompatibleClass,
            format!(
                "{} is not allowed: {reason}; use a generic function with {constraint} instead",
                dyn_type.display()
            ),
            span,
        )
    }

    /// Finds a class through the tiered name lookup of GUIDE D-07. A class
    /// that `collect` has not registered yet is unknown.
    fn find(
        &self,
        names: &Names,
        module: &str,
        name: &str,
        span: Span,
    ) -> Result<Option<usize>, Diagnostic> {
        Ok(names
            .class(module, name, span)?
            .and_then(|key| self.names.get(key).copied()))
    }

    pub fn resolve(&self, names: &Names, module: &str, name: &Ident) -> Result<usize, Diagnostic> {
        self.find(names, module, &name.text, name.span)?
            .ok_or_else(|| {
                Diagnostic::of(
                    DiagnosticKind::UnknownTypeClass,
                    format!("unknown type class '{}'", name.text),
                    name.span,
                )
            })
    }

    pub(super) fn inline_constraints(
        &self,
        expression: &TypeExpr,
        module: &str,
        names: &Names,
    ) -> Result<Vec<Constraint>, Diagnostic> {
        if names.type_aliases.is_empty() {
            return self.expanded_inline_constraints(expression, module, names);
        }
        let expanded = expand_type_aliases(expression, module, names)?;
        self.expanded_inline_constraints(&expanded, module, names)
    }

    fn expanded_inline_constraints(
        &self,
        expression: &TypeExpr,
        module: &str,
        names: &Names,
    ) -> Result<Vec<Constraint>, Diagnostic> {
        let mut constraints = Vec::new();
        match &expression.kind {
            TypeExprKind::Apply(head, arguments)
                if crate::numeric::primitive(&head.text).is_none()
                    && crate::numeric::fixed_point_bits(&head.text).is_none() =>
            {
                if !builtin_type_head(&head.text)
                    && !head.text.starts_with('\'')
                    && let TypeHead::Class = names.type_head(module, head)?
                {
                    // `resolve_type` reports a class applied to zero or several types.
                    let [ty] = &**arguments else {
                        return Ok(constraints);
                    };
                    constraints.push(Constraint {
                        class: self.resolve(names, module, head)?,
                        ty: resolve_type(ty, module, names)?,
                        span: head.span,
                    });
                }
                for ty in arguments {
                    constraints.extend(self.expanded_inline_constraints(ty, module, names)?);
                }
            }
            TypeExprKind::Array(ty)
            | TypeExprKind::ArrayView(ty)
            | TypeExprKind::FixedArray(ty, _)
            | TypeExprKind::List(ty)
            | TypeExprKind::Own(ty)
            | TypeExprKind::Mut(ty)
            | TypeExprKind::Pure(ty)
            | TypeExprKind::Reference(ty, _)
            | TypeExprKind::Regions(ty, _)
            | TypeExprKind::Quantified(_, ty) => {
                constraints.extend(self.expanded_inline_constraints(ty, module, names)?)
            }
            TypeExprKind::Function(parameters, result) => {
                for ty in parameters.iter().chain(std::iter::once(result.as_ref())) {
                    constraints.extend(self.expanded_inline_constraints(ty, module, names)?);
                }
            }
            // A24: an inline constraint inside a member, as in `(Maybe<Add<'a>> | i64)`, is kept.
            TypeExprKind::Tuple(elements) => {
                for ty in elements {
                    constraints.extend(self.expanded_inline_constraints(ty, module, names)?);
                }
            }
            TypeExprKind::AnonymousUnion(elements) => {
                for ty in elements {
                    constraints.extend(self.expanded_inline_constraints(ty, module, names)?);
                }
            }
            _ => {}
        }
        Ok(constraints)
    }

    pub fn instances(
        &mut self,
        modules: &[ModuleInput<'_>],
        names: &Names,
        types: &TypeContext<'_>,
        functions: &mut Vec<(String, FunctionDecl)>,
        diagnostics: &mut Diagnostics,
    ) -> Result<(), Diagnostic> {
        let derived = deriving::instances(modules, names, types)?;
        for input in modules {
            for declaration in &input.program.classes {
                let id = self.names[&format!("{}.{}", input.name, declaration.name.text)];
                let class = &mut self.declarations[id];
                for definition in &declaration.defaults {
                    let (method_index, method) = class
                        .methods
                        .iter_mut()
                        .enumerate()
                        .find(|(_, method)| method.name == definition.name.text)
                        .ok_or_else(|| {
                            Diagnostic::of(
                                DiagnosticKind::DefaultBodyUnknownMethod,
                                "a default body must name a declared class method",
                                definition.name.span,
                            )
                        })?;
                    if method.default.is_some() {
                        return Err(duplicate(&definition.name));
                    }
                    let mut constraints = declaration.superclasses.clone();
                    constraints.push(ConstraintExpr {
                        name: ConstraintName::Class(Ident {
                            text: key_path(&class.name),
                            span: definition.name.span,
                            provenance: Provenance::Generated,
                        }),
                        ty: TypeExpr {
                            kind: TypeExprKind::Variable(class.variable.clone()),
                            span: definition.name.span,
                        },
                    });
                    let function = functions.len();
                    functions.push((
                        input.name.to_owned(),
                        instance_function(
                            method.signature(definition.name.span)?,
                            class.conventions.get(method_index),
                            &BTreeMap::new(),
                            definition,
                            format!("$instance.default.{function}.{}", method.name),
                            constraints,
                            types,
                        )?,
                    ));
                    if let Some(conventions) = class.conventions.get(method_index) {
                        self.function_reads.insert(
                            functions[function].1.name.text.clone(),
                            conventions.reads.clone(),
                        );
                    }
                    if definition.name.provenance == Provenance::User {
                        self.user_written_methods.insert(function);
                    }
                    method.default = Some(function);
                }
            }
        }
        // The instances of `dyn` types come first, so a user instance that repeats one overlaps it.
        let generated = self.dyn_instances(modules, names, types);
        let mut sources: Vec<(&str, &InstanceDecl, bool)> = generated
            .iter()
            .map(|(module, instance)| (module.as_str(), instance, false))
            .collect();
        for input in modules {
            for instance in input.program.instances.iter().chain(
                derived
                    .iter()
                    .filter(|(owner, _)| owner == input.name)
                    .map(|(_, instance)| instance),
            ) {
                let is_derived = instance.class.provenance == Provenance::Generated;
                sources.push((input.name, instance, is_derived));
            }
        }
        let mut overlap_pairs = 0;
        // Instances by class and the outermost constructor of their head. Heads with different
        // constructors never unify, so the overlap check compares, and counts toward its budget
        // of 1024 pairs, only the instances that could overlap (D08: std holds many instances).
        let mut heads: BTreeMap<(usize, Option<HeadKey>), Vec<usize>> = BTreeMap::new();
        for (index, instance) in self.instances.iter().enumerate() {
            heads
                .entry((instance.class, head_constructor(&instance.head)))
                .or_default()
                .push(index);
        }
        {
            for (module, instance, is_derived) in sources {
                if diagnostics.is_full() {
                    break;
                }
                let collected = (|| {
                    let id = self.resolve(names, module, &instance.class)?;
                    let class = &self.declarations[id];
                    if class.builtin && matches!(class.name.as_str(), "Index" | "IndexMut") {
                        return self.register_index_instance(
                            module,
                            instance,
                            class.name == "IndexMut",
                            names,
                            types,
                            functions,
                        );
                    }
                    if class.builtin && class.name == "IndexBorrowMut" {
                        return self.register_index_borrow_mut_instance(
                            module, instance, names, types, functions,
                        );
                    }
                    if class.builtin && assign_class_info(&class.name).is_some() {
                        return self.register_assign_instance(
                            id,
                            module,
                            instance,
                            names,
                            types,
                            functions,
                            &mut overlap_pairs,
                        );
                    }
                    if class.builtin
                        && borrowed_arithmetic_class(&class.name)
                        && !instance.extra_args.is_empty()
                    {
                        return self.register_operator_instance(
                            id,
                            module,
                            instance,
                            names,
                            types,
                            functions,
                            &mut overlap_pairs,
                        );
                    }
                    let ty = higher_kinds::resolve_constructor(
                        &instance.ty,
                        class.arity,
                        module,
                        names,
                    )?;
                    if class.arity > 0 && matches!(ty, Type::Variable(_)) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::InstanceHeadNotConstructor,
                            "higher-kinded instances require a named constructor head",
                            instance.ty.span,
                        ));
                    }
                    bounded_type(&ty, instance.ty.span)?;
                    // D8 (A24): before the checks of built-in, marker, `Drop` and `Format`
                    // instances, so that every class gives the same error.
                    if let Type::Union(union, _) = &ty
                        && names.is_anonymous_union(*union)
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::AnonymousUnionInstance,
                            format!(
                                "instances cannot be declared for the anonymous union {}; wrap it in a record, or declare a union with named cases",
                                ty.display_with(names)
                            ),
                            instance.class.span,
                        ));
                    }
                    let type_parameters = variables(&ty);
                    let context = self.resolve_constraints(&instance.constraints, module, names)?;
                    if context.iter().any(|constraint| {
                        variables(&constraint.ty)
                            .iter()
                            .any(|variable| !type_parameters.contains(variable))
                    }) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::InstanceContextVariable,
                            "instance context mentions a type variable absent from its head",
                            instance.class.span,
                        ));
                    }
                    if class.builtin
                        && (class.methods.is_empty()
                            || matches!(ty, Type::Variable(_))
                            || self.intrinsic(id, &ty, types)
                            || self.structural(id, &ty))
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::BuiltinInstanceOverride,
                            "built-in instances and marker classes cannot be overridden",
                            instance.class.span,
                        ));
                    }
                    if class.builtin && class.name == "Drop" {
                        validate_drop_instance(
                            &ty,
                            !instance.constraints.is_empty(),
                            types,
                            module,
                            names.origin(module),
                            instance.class.span,
                        )?;
                    }
                    if class.builtin && class.name == "Format" {
                        validate_format_instance(&ty, types, instance.class.span)?;
                    }
                    let current_origin = names.origin(module);
                    if class.builtin {
                        validate_orphan_instance(
                            &class.name,
                            std::slice::from_ref(&ty),
                            types,
                            names,
                            current_origin,
                            instance.class.span,
                        )?;
                    }
                    let key = head_constructor(&ty);
                    let candidates: Vec<usize> = if key.is_some() {
                        [key, None]
                            .iter()
                            .filter_map(|key| heads.get(&(id, *key)))
                            .flatten()
                            .copied()
                            .collect()
                    } else {
                        heads
                            .range((id, None)..=(id, Some((u8::MAX, usize::MAX))))
                            .flat_map(|(_, indices)| indices.iter().copied())
                            .collect()
                    };
                    for previous in candidates.iter().map(|&index| &self.instances[index]) {
                        overlap_pairs += 1;
                        if overlap_pairs > 1024 {
                            return Err(Diagnostic::of(
                                DiagnosticKind::InstanceOverlapLimit,
                                "instance overlap checking exceeds 1024 pairs",
                                instance.class.span,
                            ));
                        }
                        let mut inference = Inference::default();
                        let mut fresh = |head: &Type| {
                            let substitutions = variables(head)
                                .into_iter()
                                .map(|name| (name, inference.fresh()))
                                .collect();
                            substitute(head, &substitutions)
                        };
                        let left = fresh(&previous.head);
                        let right = fresh(&ty);
                        if inference
                            .unify(&left, &right, types, instance.class.span)
                            .is_ok()
                        {
                            return Err(overlapping_instance_diagnostic(
                                &class.name,
                                std::slice::from_ref(&previous.head),
                                previous.origin,
                                previous.span,
                                std::slice::from_ref(&ty),
                                current_origin,
                                instance.class.span,
                                types,
                            ));
                        }
                    }
                    let mut methods = BTreeMap::new();
                    for definition in &instance.methods {
                        if !class
                            .methods
                            .iter()
                            .any(|method| method.name == definition.name.text)
                        {
                            return Err(Diagnostic::of(
                                DiagnosticKind::InstanceUnknownMethod,
                                format!(
                                    "unknown method '{}' for {}",
                                    definition.name.text, class.name
                                ),
                                definition.name.span,
                            ));
                        }
                        if methods
                            .insert(definition.name.text.clone(), definition)
                            .is_some()
                        {
                            return Err(duplicate(&definition.name));
                        }
                    }
                    let substitutions = BTreeMap::from([(class.variable.clone(), ty.clone())]);
                    let mut implementations = Vec::new();
                    for (method_index, method) in class.methods.iter().enumerate() {
                        let signature = method.signature(instance.class.span)?;
                        let Some(definition) = methods.get(&method.name) else {
                            if let Some(function) = method.default {
                                let arguments = variables(&signature.as_type())
                                    .into_iter()
                                    .map(|variable| {
                                        if variable == class.variable {
                                            ty.clone()
                                        } else {
                                            Type::Variable(variable)
                                        }
                                    })
                                    .collect();
                                implementations.push((function, arguments));
                                continue;
                            }
                            return Err(Diagnostic::of(
                                DiagnosticKind::InstanceMissingMethod,
                                format!("missing method '{}.{}'", class.name, method.name),
                                instance.class.span,
                            ));
                        };
                        let function_id = functions.len();
                        let renamed: BTreeMap<_, _> = variables(&signature.as_type())
                            .into_iter()
                            .filter(|variable| {
                                variable != &class.variable && type_parameters.contains(variable)
                            })
                            .map(|variable| {
                                let unique =
                                    Type::Variable(format!("$method.{function_id}.{variable}"));
                                (variable, unique)
                            })
                            .collect();
                        let signature = Signature {
                            parameters: signature
                                .parameters
                                .iter()
                                .map(|ty| {
                                    let param = substitute(ty, &renamed);
                                    if borrowed_arithmetic_class(&class.name) {
                                        Type::Reference(Box::new(param), false)
                                    } else {
                                        param
                                    }
                                })
                                .collect(),
                            result: substitute(&signature.result, &renamed),
                        };
                        functions.push((
                            (*module).into(),
                            instance_function(
                                &signature,
                                class.conventions.get(method_index),
                                &substitutions,
                                definition,
                                format!("$instance.{function_id}.{}", method.name),
                                instance.constraints.clone(),
                                types,
                            )?,
                        ));
                        if !is_derived && definition.name.provenance == Provenance::User {
                            self.user_written_methods.insert(function_id);
                        }
                        if let Some(conventions) = class.conventions.get(method_index) {
                            self.function_reads.insert(
                                functions[function_id].1.name.text.clone(),
                                conventions.reads.clone(),
                            );
                        }
                        implementations.push((
                            function_id,
                            variables(&substitute(&signature.as_type(), &substitutions))
                                .into_iter()
                                .map(Type::Variable)
                                .collect(),
                        ));
                    }
                    let is_borrowed_arith =
                        class.builtin && borrowed_arithmetic_class(&class.name) && !is_derived;
                    let is_neg = class.builtin && class.name == "Neg";
                    if is_borrowed_arith {
                        let right_opt = (!is_neg).then(|| ty.clone());
                        self.check_operator_table_overlap(
                            id,
                            &class.name,
                            &ty,
                            right_opt.as_ref(),
                            &type_parameters,
                            current_origin,
                            instance.class.span,
                            types,
                            true,
                            &mut overlap_pairs,
                        )?;
                    }
                    let lookup = key.filter(|_| !ty.contains_error());
                    if is_borrowed_arith {
                        let right_opt = (!is_neg).then(|| ty.clone());
                        self.insert_operator_template(OperatorInstanceTemplate {
                            class: id,
                            left: ty.clone(),
                            right: right_opt,
                            output: ty.clone(),
                            variables: type_parameters.clone(),
                            constraints: context.clone(),
                            target: OperatorTarget::SameType,
                            span: instance.class.span,
                            origin: current_origin,
                        });
                    }
                    self.instances.push(InstanceTemplate {
                        class: id,
                        head: ty,
                        variables: type_parameters,
                        constraints: context,
                        methods: implementations,
                        span: instance.class.span,
                        origin: current_origin,
                        derived: is_derived,
                    });
                    heads
                        .entry((id, key))
                        .or_default()
                        .push(self.instances.len() - 1);
                    self.lookup
                        .entry((id, lookup))
                        .or_default()
                        .push(self.instances.len() - 1);
                    Ok(())
                })();
                if let Err(error) = collected {
                    diagnostics.push(error);
                }
            }
        }
        diagnostics.check()
    }

    /// The instances `X<dyn ...>` that dispatch through vtables (A14 D7): for each distinct `dyn`
    /// type that the program writes and can be dispatched, one per class `X` with methods that
    /// it dispatches, with the module that holds the instance. A method's body calls its slot.
    fn dyn_instances(
        &self,
        modules: &[ModuleInput<'_>],
        names: &Names,
        types: &TypeContext<'_>,
    ) -> Vec<(String, InstanceDecl)> {
        let mut written: BTreeMap<DynType, (String, Span)> = BTreeMap::new();
        for input in modules {
            for expression in &input.program.dyn_types {
                if let Ok(Type::Dyn(dyn_type)) = resolve_type(expression, input.name, names) {
                    written
                        .entry(*dyn_type)
                        .or_insert_with(|| (input.name.to_owned(), expression.span));
                }
            }
        }
        let mut instances = Vec::new();
        for (dyn_type, (first, span)) in written {
            let Ok(slots) = self.dyn_slots(&dyn_type) else {
                continue;
            };
            let count = slots.len() as u32;
            let head = type_expression(&Type::Dyn(Box::new(dyn_type.clone())), types, span);
            let generated = |text: String| Ident {
                text,
                span,
                provenance: Provenance::Generated,
            };
            for id in self.vtable_classes(&self.dyn_roots(&dyn_type)) {
                let class = &self.declarations[id];
                if class.methods.is_empty() {
                    continue;
                }
                // A user class's instance lives with the class; a builtin class's with the first use.
                let module = match class.name.rsplit_once('.') {
                    Some((module, _)) if !class.builtin => module.to_owned(),
                    _ => first.clone(),
                };
                let methods = class
                    .methods
                    .iter()
                    .enumerate()
                    .map(|(index, method)| {
                        let slot = slots
                            .iter()
                            .position(|&slot| slot == (id, index))
                            .expect("every dispatched method has a slot")
                            as u32;
                        let arity = method
                            .signature
                            .as_ref()
                            .map_or(1, |signature| signature.parameters.len());
                        Definition {
                            pure: false,
                            name: generated(method.name.clone()),
                            recursion: None,
                            parameters: (0..arity)
                                .map(|index| {
                                    let name = if index == 0 {
                                        "_receiver".to_owned()
                                    } else {
                                        format!("_argument{index}")
                                    };
                                    (generated(name), false)
                                })
                                .collect(),
                            body: Expr {
                                kind: ExprKind::DynDispatch { slot, slots: count },
                                span,
                                depth: 1,
                            },
                        }
                    })
                    .collect();
                instances.push((
                    module,
                    InstanceDecl {
                        class: generated(key_path(&class.name)),
                        ty: head.clone(),
                        extra_args: Vec::new(),
                        constraints: Vec::new(),
                        methods,
                    },
                ));
            }
        }
        instances
    }

    /// Registers a 3-argument built-in `Index<Self, Key, Output>` or `IndexMut<Self, Key, Value>`
    /// instance (NC04). `(Self, Key)` uniquely determines `Output`/`Value`; overlapping `(Self, Key)`
    /// heads and overrides of the 6 built-in indexable types are rejected with `E1016`.
    fn register_index_instance(
        &mut self,
        module: &str,
        instance: &InstanceDecl,
        mutable: bool,
        names: &Names,
        types: &TypeContext<'_>,
        functions: &mut Vec<(String, FunctionDecl)>,
    ) -> Result<(), Diagnostic> {
        let class_name = if mutable { "IndexMut" } else { "Index" };
        let method_name = if mutable { "index_mut" } else { "index" };
        let self_ty = resolve_type(&instance.ty, module, names)?;
        bounded_type(&self_ty, instance.ty.span)?;
        if instance.extra_args.len() != 2 {
            return Err(Diagnostic::of(
                DiagnosticKind::ExpectedSingleTypeArgument,
                format!("{class_name} instances require three type arguments"),
                instance.class.span,
            ));
        }
        let key_ty = resolve_type(&instance.extra_args[0], module, names)?;
        bounded_type(&key_ty, instance.extra_args[0].span)?;
        let output_ty = resolve_type(&instance.extra_args[1], module, names)?;
        bounded_type(&output_ty, instance.extra_args[1].span)?;

        if matches!(
            self_ty,
            Type::Variable(_)
                | Type::Array(_)
                | Type::List(_)
                | Type::Vec(_)
                | Type::FixedArray(..)
                | Type::String
                | Type::Utf8String
        ) {
            return Err(Diagnostic::of(
                DiagnosticKind::BuiltinInstanceOverride,
                "built-in instances and marker classes cannot be overridden",
                instance.class.span,
            ));
        }
        if let Type::Union(union, _) = &self_ty
            && names.is_anonymous_union(*union)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AnonymousUnionInstance,
                format!(
                    "instances cannot be declared for the anonymous union {}; wrap it in a record, or declare a union with named cases",
                    self_ty.display_with(names)
                ),
                instance.class.span,
            ));
        }

        let mut head_vars = variables(&self_ty);
        for v in variables(&key_ty) {
            if !head_vars.contains(&v) {
                head_vars.push(v);
            }
        }
        if variables(&output_ty).iter().any(|v| !head_vars.contains(v)) {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceContextVariable,
                format!(
                    "{class_name} output type may only mention type variables from its container and key types"
                ),
                instance.extra_args[1].span,
            ));
        }
        let context = self.resolve_constraints(&instance.constraints, module, names)?;
        if context.iter().any(|constraint| {
            variables(&constraint.ty)
                .iter()
                .any(|variable| !head_vars.contains(variable))
        }) {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceContextVariable,
                "instance context mentions a type variable absent from its head",
                instance.class.span,
            ));
        }

        let current_origin = names.origin(module);
        validate_orphan_instance(
            class_name,
            &[self_ty.clone(), key_ty.clone(), output_ty.clone()],
            types,
            names,
            current_origin,
            instance.class.span,
        )?;

        let existing = if mutable {
            &self.index_mut_instances
        } else {
            &self.index_instances
        };
        for previous in existing {
            let mut inference = Inference::quiet();
            let instantiate_pair = |inf: &mut Inference, s: &Type, k: &Type, vars: &[String]| {
                let subs: BTreeMap<String, Type> = vars
                    .iter()
                    .map(|name| (name.clone(), inf.fresh()))
                    .collect();
                (substitute(s, &subs), substitute(k, &subs))
            };
            let (s1, k1) = instantiate_pair(
                &mut inference,
                &previous.self_ty,
                &previous.key_ty,
                &previous.variables,
            );
            let (s2, k2) = instantiate_pair(&mut inference, &self_ty, &key_ty, &head_vars);
            if inference
                .unify(&s1, &s2, types, instance.class.span)
                .is_ok()
                && inference
                    .unify(&k1, &k2, types, instance.class.span)
                    .is_ok()
            {
                return Err(overlapping_instance_diagnostic(
                    class_name,
                    &[previous.self_ty.clone(), previous.key_ty.clone()],
                    previous.origin,
                    previous.span,
                    &[self_ty, key_ty],
                    current_origin,
                    instance.class.span,
                    types,
                ));
            }
        }

        let mut method_def = None;
        for definition in &instance.methods {
            if definition.name.text != method_name {
                return Err(Diagnostic::of(
                    DiagnosticKind::InstanceUnknownMethod,
                    format!("unknown method '{}' for {class_name}", definition.name.text),
                    definition.name.span,
                ));
            }
            if method_def.replace(definition).is_some() {
                return Err(duplicate(&definition.name));
            }
        }
        let Some(definition) = method_def else {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceMissingMethod,
                format!("missing method '{class_name}.{method_name}'"),
                instance.class.span,
            ));
        };

        let function_id = functions.len();
        let fn_decl = index_instance_function(
            mutable,
            &self_ty,
            &key_ty,
            &output_ty,
            definition,
            format!("$instance.{function_id}.{method_name}"),
            instance.constraints.clone(),
            types,
        )?;
        let sig_for_vars = if mutable {
            Signature {
                parameters: vec![
                    Type::Reference(Box::new(key_ty.clone()), false),
                    output_ty.clone(),
                    Type::Reference(Box::new(self_ty.clone()), true),
                ],
                result: Type::Unit,
            }
        } else {
            Signature {
                parameters: vec![
                    Type::Reference(Box::new(key_ty.clone()), false),
                    Type::Reference(Box::new(self_ty.clone()), false),
                ],
                result: output_ty.clone(),
            }
        };
        let sig_vars = variables(&sig_for_vars.as_type());
        if definition.name.provenance == Provenance::User {
            self.user_written_methods.insert(function_id);
        }
        functions.push((module.into(), fn_decl));

        let borrows_base = !mutable && output_ty.carries_loans(types);
        let template = IndexInstanceTemplate {
            self_ty,
            key_ty,
            output_ty,
            borrows_base,
            variables: sig_vars,
            constraints: context,
            function: function_id,
            span: instance.class.span,
            origin: current_origin,
        };
        if mutable {
            self.index_mut_instances.push(template);
        } else {
            self.index_instances.push(template);
        }
        Ok(())
    }

    /// NC20 (D3): registers a 3-argument `IndexBorrowMut<Self, Key, Output>` instance.
    /// Restricted to `std`; `Key` must not carry loans so the returned window holds only the
    /// exclusive loan of `Self` (and whatever loans `Self` itself carries).
    fn register_index_borrow_mut_instance(
        &mut self,
        module: &str,
        instance: &InstanceDecl,
        names: &Names,
        types: &TypeContext<'_>,
        functions: &mut Vec<(String, FunctionDecl)>,
    ) -> Result<(), Diagnostic> {
        let class_name = "IndexBorrowMut";
        let method_name = "index_borrow_mut";
        let current_origin = names.origin(module);
        if current_origin != ModuleOrigin::Std {
            return Err(Diagnostic::of(
                DiagnosticKind::BuiltinInstanceOverride,
                "IndexBorrowMut instances are provided only by the standard library",
                instance.class.span,
            ));
        }
        let self_ty = resolve_type(&instance.ty, module, names)?;
        bounded_type(&self_ty, instance.ty.span)?;
        if instance.extra_args.len() != 2 {
            return Err(Diagnostic::of(
                DiagnosticKind::ExpectedSingleTypeArgument,
                "IndexBorrowMut instances require three type arguments",
                instance.class.span,
            ));
        }
        let key_ty = resolve_type(&instance.extra_args[0], module, names)?;
        bounded_type(&key_ty, instance.extra_args[0].span)?;
        if key_ty.carries_loans(types) {
            return Err(Diagnostic::of(
                DiagnosticKind::BuiltinInstanceOverride,
                "IndexBorrowMut key type cannot hold borrowed references",
                instance.extra_args[0].span,
            ));
        }
        let output_ty = resolve_type(&instance.extra_args[1], module, names)?;
        bounded_type(&output_ty, instance.extra_args[1].span)?;

        if matches!(
            self_ty,
            Type::Variable(_)
                | Type::Array(_)
                | Type::List(_)
                | Type::Vec(_)
                | Type::FixedArray(..)
                | Type::String
                | Type::Utf8String
        ) {
            return Err(Diagnostic::of(
                DiagnosticKind::BuiltinInstanceOverride,
                "built-in instances and marker classes cannot be overridden",
                instance.class.span,
            ));
        }
        if let Type::Union(union, _) = &self_ty
            && names.is_anonymous_union(*union)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AnonymousUnionInstance,
                format!(
                    "instances cannot be declared for the anonymous union {}; wrap it in a record, or declare a union with named cases",
                    self_ty.display_with(names)
                ),
                instance.class.span,
            ));
        }

        let mut head_vars = variables(&self_ty);
        for v in variables(&key_ty) {
            if !head_vars.contains(&v) {
                head_vars.push(v);
            }
        }
        if variables(&output_ty).iter().any(|v| !head_vars.contains(v)) {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceContextVariable,
                "IndexBorrowMut output type may only mention type variables from its container and key types",
                instance.extra_args[1].span,
            ));
        }
        let context = self.resolve_constraints(&instance.constraints, module, names)?;
        if context.iter().any(|constraint| {
            variables(&constraint.ty)
                .iter()
                .any(|variable| !head_vars.contains(variable))
        }) {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceContextVariable,
                "instance context mentions a type variable absent from its head",
                instance.class.span,
            ));
        }

        for previous in &self.index_borrow_mut_instances {
            let mut inference = Inference::quiet();
            let instantiate_pair = |inf: &mut Inference, s: &Type, k: &Type, vars: &[String]| {
                let subs: BTreeMap<String, Type> = vars
                    .iter()
                    .map(|name| (name.clone(), inf.fresh()))
                    .collect();
                (substitute(s, &subs), substitute(k, &subs))
            };
            let (s1, k1) = instantiate_pair(
                &mut inference,
                &previous.self_ty,
                &previous.key_ty,
                &previous.variables,
            );
            let (s2, k2) = instantiate_pair(&mut inference, &self_ty, &key_ty, &head_vars);
            if inference
                .unify(&s1, &s2, types, instance.class.span)
                .is_ok()
                && inference
                    .unify(&k1, &k2, types, instance.class.span)
                    .is_ok()
            {
                return Err(overlapping_instance_diagnostic(
                    class_name,
                    &[previous.self_ty.clone(), previous.key_ty.clone()],
                    previous.origin,
                    previous.span,
                    &[self_ty, key_ty],
                    current_origin,
                    instance.class.span,
                    types,
                ));
            }
        }

        let mut method_def = None;
        for definition in &instance.methods {
            if definition.name.text != method_name {
                return Err(Diagnostic::of(
                    DiagnosticKind::InstanceUnknownMethod,
                    format!("unknown method '{}' for {class_name}", definition.name.text),
                    definition.name.span,
                ));
            }
            if method_def.replace(definition).is_some() {
                return Err(duplicate(&definition.name));
            }
        }
        let Some(definition) = method_def else {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceMissingMethod,
                format!("missing method '{class_name}.{method_name}'"),
                instance.class.span,
            ));
        };

        let function_id = functions.len();
        let fn_decl = index_borrow_mut_instance_function(
            &self_ty,
            &key_ty,
            &output_ty,
            definition,
            format!("$instance.{function_id}.{method_name}"),
            instance.constraints.clone(),
            types,
        )?;
        let sig_for_vars = Signature {
            parameters: vec![
                Type::Reference(Box::new(key_ty.clone()), false),
                Type::Reference(Box::new(self_ty.clone()), true),
            ],
            result: output_ty.clone(),
        };
        let sig_vars = variables(&sig_for_vars.as_type());
        functions.push((module.into(), fn_decl));

        let borrows_base = output_ty.carries_loans(types);
        self.index_borrow_mut_instances.push(IndexInstanceTemplate {
            self_ty,
            key_ty,
            output_ty,
            borrows_base,
            variables: sig_vars,
            constraints: context,
            function: function_id,
            span: instance.class.span,
            origin: current_origin,
        });
        Ok(())
    }

    /// NC20 (D1, D4): registers a 2-argument `AddAssign<Target, Rhs>`..`RemAssign<Target, Rhs>`
    /// instance (`add_assign :: ref Rhs -> ref mut Target -> unit`).
    #[allow(clippy::too_many_arguments)]
    fn register_assign_instance(
        &mut self,
        class_id: usize,
        module: &str,
        instance: &InstanceDecl,
        names: &Names,
        types: &TypeContext<'_>,
        functions: &mut Vec<(String, FunctionDecl)>,
        overlap_pairs: &mut usize,
    ) -> Result<(), Diagnostic> {
        let class_name = self.declarations[class_id].name.clone();
        let (op, method_name) = assign_class_info(&class_name).expect("assign class");
        let target_ty = resolve_type(&instance.ty, module, names)?;
        bounded_type(&target_ty, instance.ty.span)?;
        if instance.extra_args.len() != 1 {
            return Err(Diagnostic::of(
                DiagnosticKind::ExpectedSingleTypeArgument,
                format!("{class_name} instances require two type arguments"),
                instance.class.span,
            ));
        }
        let rhs_ty = resolve_type(&instance.extra_args[0], module, names)?;
        bounded_type(&rhs_ty, instance.extra_args[0].span)?;

        if matches!(target_ty, Type::Variable(_) | Type::Reference(..))
            || Checker::is_any_builtin_type(&target_ty)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::BuiltinInstanceOverride,
                "built-in instances and marker classes cannot be overridden",
                instance.class.span,
            ));
        }
        if let Type::Union(union, _) = &target_ty
            && names.is_anonymous_union(*union)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AnonymousUnionInstance,
                format!(
                    "instances cannot be declared for the anonymous union {}; wrap it in a record, or declare a union with named cases",
                    target_ty.display_with(names)
                ),
                instance.class.span,
            ));
        }
        if let Type::Union(union, _) = &rhs_ty
            && names.is_anonymous_union(*union)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AnonymousUnionInstance,
                format!(
                    "instances cannot be declared for the anonymous union {}; wrap it in a record, or declare a union with named cases",
                    rhs_ty.display_with(names)
                ),
                instance.extra_args[0].span,
            ));
        }

        let target_vars = variables(&target_ty);
        if variables(&rhs_ty).iter().any(|v| !target_vars.contains(v)) {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceContextVariable,
                format!(
                    "{class_name} right-hand type may only mention type variables from its target type"
                ),
                instance.extra_args[0].span,
            ));
        }
        let context = self.resolve_constraints(&instance.constraints, module, names)?;
        if context.iter().any(|constraint| {
            variables(&constraint.ty)
                .iter()
                .any(|variable| !target_vars.contains(variable))
        }) {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceContextVariable,
                "instance context mentions a type variable absent from its head",
                instance.class.span,
            ));
        }

        let current_origin = names.origin(module);
        validate_orphan_instance(
            &class_name,
            &[target_ty.clone(), rhs_ty.clone()],
            types,
            names,
            current_origin,
            instance.class.span,
        )?;

        let t_head = head_constructor(&target_ty).filter(|_| !target_ty.contains_error());
        let r_head = head_constructor(&rhs_ty).filter(|_| !rhs_ty.contains_error());
        let mut candidate_indices = Vec::new();
        for (&(cid, th, rh), indices) in &self.assign_heads {
            if cid != class_id {
                continue;
            }
            let t_ok = t_head.is_none() || th.is_none() || t_head == th;
            let r_ok = r_head.is_none() || rh.is_none() || r_head == rh;
            if t_ok && r_ok {
                candidate_indices.extend(indices.iter().copied());
            }
        }
        candidate_indices.sort_unstable();
        candidate_indices.dedup();
        for idx in candidate_indices {
            let prev = &self.assign_instances[idx];
            *overlap_pairs += 1;
            if *overlap_pairs > 1024 {
                return Err(Diagnostic::of(
                    DiagnosticKind::InstanceOverlapLimit,
                    "instance overlap checking exceeds 1024 pairs",
                    instance.class.span,
                ));
            }
            let mut inf = Inference::quiet();
            let subs1: BTreeMap<String, Type> = prev
                .variables
                .iter()
                .map(|v| (v.clone(), inf.fresh()))
                .collect();
            let subs2: BTreeMap<String, Type> = target_vars
                .iter()
                .map(|v| (v.clone(), inf.fresh()))
                .collect();
            let t1 = substitute(&prev.target_ty, &subs1);
            let t2 = substitute(&target_ty, &subs2);
            let r1 = substitute(&prev.rhs_ty, &subs1);
            let r2 = substitute(&rhs_ty, &subs2);
            if inf.unify(&t1, &t2, types, instance.class.span).is_ok()
                && inf.unify(&r1, &r2, types, instance.class.span).is_ok()
            {
                return Err(overlapping_instance_diagnostic(
                    &class_name,
                    &[prev.target_ty.clone(), prev.rhs_ty.clone()],
                    prev.origin,
                    prev.span,
                    &[target_ty, rhs_ty],
                    current_origin,
                    instance.class.span,
                    types,
                ));
            }
        }

        let mut method_def = None;
        for definition in &instance.methods {
            if definition.name.text != method_name {
                return Err(Diagnostic::of(
                    DiagnosticKind::InstanceUnknownMethod,
                    format!("unknown method '{}' for {class_name}", definition.name.text),
                    definition.name.span,
                ));
            }
            if method_def.replace(definition).is_some() {
                return Err(duplicate(&definition.name));
            }
        }
        let Some(definition) = method_def else {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceMissingMethod,
                format!("missing method '{class_name}.{method_name}'"),
                instance.class.span,
            ));
        };

        let function_id = functions.len();
        let fn_decl = assign_instance_function(
            &target_ty,
            &rhs_ty,
            definition,
            format!("$instance.{function_id}.{method_name}"),
            instance.constraints.clone(),
            types,
        )?;
        let sig_for_vars = Signature {
            parameters: vec![
                Type::Reference(Box::new(rhs_ty.clone()), false),
                Type::Reference(Box::new(target_ty.clone()), true),
            ],
            result: Type::Unit,
        };
        let sig_vars = variables(&sig_for_vars.as_type());
        if definition.name.provenance == Provenance::User {
            self.user_written_methods.insert(function_id);
        }
        functions.push((module.into(), fn_decl));

        let idx = self.assign_instances.len();
        self.assign_heads
            .entry((class_id, t_head, r_head))
            .or_default()
            .push(idx);
        self.assign_instances.push(AssignInstanceTemplate {
            class: class_id,
            op,
            target_ty,
            rhs_ty,
            variables: sig_vars,
            constraints: context,
            function: function_id,
            span: instance.class.span,
            origin: current_origin,
        });
        Ok(())
    }

    pub(super) fn is_named_non_builtin_type(ty: &Type, names: &Names) -> bool {
        match ty {
            Type::Record(..) | Type::Handle(..) => true,
            Type::Union(id, _) => !names.is_anonymous_union(*id),
            _ => false,
        }
    }

    pub(super) fn can_dispatch_oei(ty: &Type, names: &Names) -> bool {
        Self::is_named_non_builtin_type(ty, names) || ty.is_fixed_point() || ty.is_rational()
    }

    fn insert_operator_template(&mut self, template: OperatorInstanceTemplate) {
        let idx = self.operator_instances.len();
        let class = template.class;
        let l_head = head_constructor(&template.left).filter(|_| !template.left.contains_error());
        let r_head = template
            .right
            .as_ref()
            .and_then(|r| head_constructor(r).filter(|_| !r.contains_error()));
        if matches!(template.target, OperatorTarget::Extension { .. }) {
            self.oei_classes.insert(class);
            if let Some(h) = l_head {
                self.oei_lr_heads.entry(class).or_default().insert(h);
                self.oei_lro_heads.entry(class).or_default().insert(h);
            }
            if let Some(h) = r_head {
                self.oei_lr_heads.entry(class).or_default().insert(h);
                self.oei_lro_heads.entry(class).or_default().insert(h);
            }
            if let Some(h) =
                head_constructor(&template.output).filter(|_| !template.output.contains_error())
            {
                self.oei_lro_heads.entry(class).or_default().insert(h);
            }
        }
        self.operator_heads
            .entry((class, l_head, r_head))
            .or_default()
            .push(idx);
        self.operator_instances.push(template);
    }

    #[allow(clippy::too_many_arguments)]
    fn check_operator_table_overlap(
        &self,
        class_id: usize,
        class_name: &str,
        left: &Type,
        right: Option<&Type>,
        vars: &[String],
        current_origin: ModuleOrigin,
        current_span: Span,
        types: &TypeContext<'_>,
        extensions_only: bool,
        overlap_pairs: &mut usize,
    ) -> Result<(), Diagnostic> {
        let l_head = head_constructor(left);
        let r_head = right.and_then(head_constructor);
        let mut candidate_indices = Vec::new();
        for (&(cid, lh, rh), indices) in &self.operator_heads {
            if cid != class_id {
                continue;
            }
            let l_ok = l_head.is_none() || lh.is_none() || l_head == lh;
            let r_ok = match right {
                Some(_) => r_head.is_none() || rh.is_none() || r_head == rh,
                None => rh.is_none(),
            };
            if l_ok && r_ok {
                candidate_indices.extend(indices.iter().copied());
            }
        }
        candidate_indices.sort_unstable();
        candidate_indices.dedup();

        for idx in candidate_indices {
            let prev = &self.operator_instances[idx];
            if extensions_only && prev.target == OperatorTarget::SameType {
                continue;
            }
            if prev.right.is_some() != right.is_some() {
                continue;
            }
            *overlap_pairs += 1;
            if *overlap_pairs > 1024 {
                return Err(Diagnostic::of(
                    DiagnosticKind::InstanceOverlapLimit,
                    "instance overlap checking exceeds 1024 pairs",
                    current_span,
                ));
            }
            let mut inf = Inference::quiet();
            let subs1: BTreeMap<String, Type> = prev
                .variables
                .iter()
                .map(|v| (v.clone(), inf.fresh()))
                .collect();
            let subs2: BTreeMap<String, Type> =
                vars.iter().map(|v| (v.clone(), inf.fresh())).collect();
            let l1 = substitute(&prev.left, &subs1);
            let l2 = substitute(left, &subs2);
            let overlaps = match (&prev.right, right) {
                (Some(pr), Some(cr)) => {
                    let r1 = substitute(pr, &subs1);
                    let r2 = substitute(cr, &subs2);
                    inf.unify(&l1, &l2, types, current_span).is_ok()
                        && inf.unify(&r1, &r2, types, current_span).is_ok()
                }
                (None, None) => inf.unify(&l1, &l2, types, current_span).is_ok(),
                _ => false,
            };
            if overlaps {
                let prev_args: Vec<Type> = match &prev.right {
                    Some(pr) => vec![prev.left.clone(), pr.clone()],
                    None => vec![prev.left.clone()],
                };
                let curr_args: Vec<Type> = match right {
                    Some(cr) => vec![left.clone(), cr.clone()],
                    None => vec![left.clone()],
                };
                return Err(overlapping_instance_diagnostic(
                    class_name,
                    &prev_args,
                    prev.origin,
                    prev.span,
                    &curr_args,
                    current_origin,
                    current_span,
                    types,
                ));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn register_operator_instance(
        &mut self,
        class_id: usize,
        module: &str,
        instance: &InstanceDecl,
        names: &Names,
        types: &TypeContext<'_>,
        functions: &mut Vec<(String, FunctionDecl)>,
        overlap_pairs: &mut usize,
    ) -> Result<(), Diagnostic> {
        let class_name = self.declarations[class_id].name.clone();
        let method_name = self.declarations[class_id].methods[0].name.clone();
        let is_neg = class_name == "Neg";
        let left = resolve_type(&instance.ty, module, names)?;
        bounded_type(&left, instance.ty.span)?;

        let (right, output, output_span) = if is_neg {
            let out = resolve_type(&instance.extra_args[0], module, names)?;
            bounded_type(&out, instance.extra_args[0].span)?;
            (None, out, instance.extra_args[0].span)
        } else {
            let r = resolve_type(&instance.extra_args[0], module, names)?;
            bounded_type(&r, instance.extra_args[0].span)?;
            let out = resolve_type(&instance.extra_args[1], module, names)?;
            bounded_type(&out, instance.extra_args[1].span)?;
            (Some(r), out, instance.extra_args[1].span)
        };

        for part in std::iter::once(&left).chain(right.iter()) {
            if let Type::Union(union, _) = part
                && names.is_anonymous_union(*union)
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::AnonymousUnionInstance,
                    format!(
                        "instances cannot be declared for the anonymous union {}; wrap it in a record, or declare a union with named cases",
                        part.display_with(names)
                    ),
                    instance.class.span,
                ));
            }
        }

        // NC19 §2: head rule, same-type rule, and coverage rule (`operator_instance_form`, E1016).
        let allow_std_fixed = names.origin(module) == ModuleOrigin::Std
            && (left.is_fixed_point()
                || left.is_rational()
                || right
                    .as_ref()
                    .is_some_and(|t| t.is_fixed_point() || t.is_rational()));
        if let Some(ref r) = right {
            if !allow_std_fixed
                && !Self::is_named_non_builtin_type(&left, names)
                && !Self::is_named_non_builtin_type(r, names)
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::OperatorInstanceForm,
                    "an operator instance with three type arguments needs a record, union or extern type on one side",
                    instance.class.span,
                ));
            }
            if &left == r && r == &output {
                let shown = left.display_with(names);
                return Err(Diagnostic::of(
                    DiagnosticKind::OperatorInstanceForm,
                    format!(
                        "{class_name}<{shown}, {shown}, {shown}> is a same-type instance; write instance {class_name}<{shown}>"
                    ),
                    instance.class.span,
                )
                .with_help(format!("write 'instance {class_name}<{shown}>'")));
            }
            if let Type::Variable(v) = &left
                && !variables(r).contains(v)
            {
                let r_shown = r.display_with(names);
                let o_shown = output.display_with(names);
                return Err(Diagnostic::of(
                    DiagnosticKind::OperatorInstanceForm,
                    format!(
                        "the type variable '{v} on the left must also appear in the right type {r_shown}; write a concrete type such as {class_name}<i64, {r_shown}, {o_shown}>"
                    ),
                    instance.class.span,
                ));
            }
            if let Type::Variable(v) = r
                && !variables(&left).contains(v)
            {
                let l_shown = left.display_with(names);
                let o_shown = output.display_with(names);
                return Err(Diagnostic::of(
                    DiagnosticKind::OperatorInstanceForm,
                    format!(
                        "the type variable '{v} on the right must also appear in the left type {l_shown}; write a concrete type such as {class_name}<{l_shown}, i64, {o_shown}>"
                    ),
                    instance.class.span,
                ));
            }
        } else {
            if !Self::is_named_non_builtin_type(&left, names) {
                return Err(Diagnostic::of(
                    DiagnosticKind::OperatorInstanceForm,
                    "an operator instance with two type arguments needs a record, union or extern type as its operand",
                    instance.class.span,
                ));
            }
            if left == output {
                let shown = left.display_with(names);
                return Err(Diagnostic::of(
                    DiagnosticKind::OperatorInstanceForm,
                    format!(
                        "{class_name}<{shown}, {shown}> is a same-type instance; write instance {class_name}<{shown}>"
                    ),
                    instance.class.span,
                )
                .with_help(format!("write 'instance {class_name}<{shown}>'")));
            }
        }

        let mut head_vars = variables(&left);
        if let Some(ref r) = right {
            for v in variables(r) {
                if !head_vars.contains(&v) {
                    head_vars.push(v);
                }
            }
        }
        if variables(&output).iter().any(|v| !head_vars.contains(v)) {
            let msg = if right.is_some() {
                format!(
                    "{class_name} output type may only mention type variables from its left and right types"
                )
            } else {
                format!(
                    "{class_name} output type may only mention type variables from its operand type"
                )
            };
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceContextVariable,
                msg,
                output_span,
            ));
        }
        let context = self.resolve_constraints(&instance.constraints, module, names)?;
        if context.iter().any(|constraint| {
            variables(&constraint.ty)
                .iter()
                .any(|variable| !head_vars.contains(variable))
        }) {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceContextVariable,
                "instance context mentions a type variable absent from its head",
                instance.class.span,
            ));
        }

        let current_origin = names.origin(module);
        let header: Vec<Type> = match &right {
            Some(r) => vec![left.clone(), r.clone(), output.clone()],
            None => vec![left.clone(), output.clone()],
        };
        validate_orphan_instance(
            &class_name,
            &header,
            types,
            names,
            current_origin,
            instance.class.span,
        )?;

        self.check_operator_table_overlap(
            class_id,
            &class_name,
            &left,
            right.as_ref(),
            &head_vars,
            current_origin,
            instance.class.span,
            types,
            false,
            overlap_pairs,
        )?;

        let mut method_def = None;
        for definition in &instance.methods {
            if definition.name.text != method_name {
                return Err(Diagnostic::of(
                    DiagnosticKind::InstanceUnknownMethod,
                    format!("unknown method '{}' for {class_name}", definition.name.text),
                    definition.name.span,
                ));
            }
            if method_def.replace(definition).is_some() {
                return Err(duplicate(&definition.name));
            }
        }
        let Some(definition) = method_def else {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceMissingMethod,
                format!("missing method '{class_name}.{method_name}'"),
                instance.class.span,
            ));
        };

        let function_id = functions.len();
        let fn_decl = operator_instance_function(
            &left,
            right.as_ref(),
            &output,
            definition,
            format!("$instance.{function_id}.{method_name}"),
            instance.constraints.clone(),
            types,
        )?;
        let sig_for_vars = Signature {
            parameters: match &right {
                Some(r) => vec![
                    Type::Reference(Box::new(left.clone()), false),
                    Type::Reference(Box::new(r.clone()), false),
                ],
                None => vec![Type::Reference(Box::new(left.clone()), false)],
            },
            result: output.clone(),
        };
        let sig_vars = variables(&sig_for_vars.as_type());
        if definition.name.provenance == Provenance::User {
            self.user_written_methods.insert(function_id);
        }
        functions.push((module.into(), fn_decl));

        self.insert_operator_template(OperatorInstanceTemplate {
            class: class_id,
            left,
            right,
            output,
            variables: sig_vars,
            constraints: context,
            target: OperatorTarget::Extension {
                function: function_id,
            },
            span: instance.class.span,
            origin: current_origin,
        });
        Ok(())
    }

    pub(super) fn has_oei(&self, class_id: usize) -> bool {
        self.oei_classes.contains(&class_id)
    }

    pub(super) fn head_in_oei_lr(&self, class_id: usize, ty: &Type) -> bool {
        let Some(h) = head_constructor(ty) else {
            return false;
        };
        self.oei_lr_heads
            .get(&class_id)
            .is_some_and(|set| set.contains(&h))
    }

    pub(super) fn head_in_oei_lro(&self, class_id: usize, ty: &Type) -> bool {
        let Some(h) = head_constructor(ty) else {
            return false;
        };
        self.oei_lro_heads
            .get(&class_id)
            .is_some_and(|set| set.contains(&h))
    }

    pub(super) fn has_same_type_operator_head(
        &self,
        class_id: usize,
        ty: &Type,
        types: &TypeContext<'_>,
    ) -> bool {
        if matches!(ty, Type::Infer(_) | Type::Variable(_)) {
            return true;
        }
        if self.intrinsic(class_id, ty, types) || self.structural(class_id, ty) {
            return true;
        }
        let mut inf = Inference::quiet();
        let mut infer_vars = BTreeMap::new();
        let open_ty = map_type(ty, &mut |part| match part {
            Type::Infer(id) => infer_vars.entry(*id).or_insert_with(|| inf.fresh()).clone(),
            _ => part.clone(),
        });
        self.instances.iter().any(|inst| {
            if inst.class != class_id {
                return false;
            }
            let subs: BTreeMap<String, Type> = inst
                .variables
                .iter()
                .map(|name| (name.clone(), inf.fresh()))
                .collect();
            let head = substitute(&inst.head, &subs);
            inf.unifies(&open_ty, &head, types, |_| true)
        })
    }

    fn candidate_indices_for_operator(
        &self,
        class_id: usize,
        left: &Type,
        right: Option<&Type>,
    ) -> Vec<usize> {
        let l_head = head_constructor(left);
        let r_head = right.and_then(head_constructor);
        let mut indices = Vec::new();
        let l_keys: &[Option<HeadKey>] = match l_head {
            Some(h) => &[Some(h), None],
            None => &[None],
        };
        match right {
            Some(_) => {
                let r_keys: &[Option<HeadKey>] = match r_head {
                    Some(h) => &[Some(h), None],
                    None => &[None],
                };
                for &lh in l_keys {
                    for &rh in r_keys {
                        if let Some(bucket) = self.operator_heads.get(&(class_id, lh, rh)) {
                            indices.extend(bucket.iter().copied());
                        }
                    }
                }
            }
            None => {
                for &lh in l_keys {
                    if let Some(bucket) = self.operator_heads.get(&(class_id, lh, None)) {
                        indices.extend(bucket.iter().copied());
                    }
                }
            }
        }
        indices.sort_unstable();
        indices.dedup();
        indices
    }

    fn format_operator_candidate(&self, cand: &OperatorInstanceTemplate, names: &Names) -> String {
        let cname = &self.declarations[cand.class].name;
        match (&cand.target, &cand.right) {
            (OperatorTarget::SameType, _) => {
                format!("{cname}<{}>", cand.left.display_with(names))
            }
            (OperatorTarget::Extension { .. }, Some(r)) => format!(
                "{cname}<{}, {}, {}>",
                cand.left.display_with(names),
                r.display_with(names),
                cand.output.display_with(names)
            ),
            (OperatorTarget::Extension { .. }, None) => format!(
                "{cname}<{}, {}>",
                cand.left.display_with(names),
                cand.output.display_with(names)
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn operator_literal_hint(
        &self,
        class_id: usize,
        op_symbol: &str,
        other_ty: &Type,
        lit_is_left: bool,
        lit_is_float: bool,
        lit_int: Option<(u128, bool)>,
        lit_text: &str,
        inference: &mut Inference,
        pending_constraints: &[Constraint],
        types: &TypeContext<'_>,
        names: &Names,
        span: Span,
    ) -> Result<Option<Type>, Diagnostic> {
        if !self.has_oei(class_id) {
            return Ok(None);
        }
        let other_resolved = inference.resolve(other_ty);
        if !Self::is_named_non_builtin_type(&other_resolved, names) {
            return Ok(None);
        }
        let other_head = head_constructor(&other_resolved);
        let mut indices = Vec::new();
        for (&(cid, lh, rh), bucket) in &self.operator_heads {
            if cid != class_id {
                continue;
            }
            let matches_other = if lit_is_left {
                rh.is_none() || rh == other_head
            } else {
                lh.is_none() || lh == other_head
            };
            if matches_other {
                indices.extend(bucket.iter().copied());
            }
        }
        indices.sort_unstable();
        indices.dedup();

        let before_constraints: Vec<(usize, Type, Span)> = pending_constraints
            .iter()
            .map(|c| (c.class, inference.resolve(&c.ty), c.span))
            .collect();

        let is_std_bigint = |ty: &Type| -> bool {
            matches!(
                ty,
                Type::Record(id, _)
                    if types.records[*id].origin == ModuleOrigin::Std
                        && types.records[*id].name == "BigInt.BigInt"
            )
        };
        let literal_accepts = |cand_lit: &Type, trial: &Inference| -> bool {
            if let Type::Infer(_) = cand_lit {
                return before_constraints.iter().all(|(class, before, _)| {
                    if trial.resolve(before) != *cand_lit {
                        return true;
                    }
                    let cname = self.declarations[*class].name.as_str();
                    if lit_is_float {
                        !matches!(cname, "Integer" | "SignedInteger" | "UnsignedInteger")
                    } else if matches!(lit_int, Some((_, true))) {
                        cname != "UnsignedInteger"
                    } else {
                        true
                    }
                });
            }
            if matches!(cand_lit, Type::Variable(_)) {
                return true;
            }
            if lit_is_float {
                return cand_lit.is_float();
            }
            if cand_lit.is_float() || is_std_bigint(cand_lit) {
                return true;
            }
            if let Type::Integer(bits, signed) = cand_lit {
                if let Some((val, neg)) = lit_int {
                    if neg && !signed {
                        return false;
                    }
                    let max = if *signed {
                        (1u128 << (bits - 1)) - u128::from(!neg)
                    } else if *bits == 128 {
                        u128::MAX
                    } else {
                        (1u128 << bits) - 1
                    };
                    return val <= max;
                }
                return true;
            }
            false
        };

        let was_quiet = inference.quiet;
        inference.quiet = true;
        let mut matched: Vec<(usize, Type)> = Vec::new();
        for idx in indices {
            let cand = &self.operator_instances[idx];
            let Some(ref cand_r) = cand.right else {
                continue;
            };
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|v| (v.clone(), inference.fresh()))
                .collect();
            let cl = substitute(&cand.left, &subs);
            let cr = substitute(cand_r, &subs);
            let (cand_other, cand_lit_side) = if lit_is_left { (cr, cl) } else { (cl, cr) };
            let mut resolved_lit = None;
            // Put `cand_other` first so fresh candidate variables bind to live inference variables
            // in `other_resolved` rather than vice-versa before `unifies` rolls back.
            let ok = inference.unifies(&cand_other, &other_resolved, types, |trial| {
                let lit_ty = trial.resolve(&cand_lit_side);
                if !literal_accepts(&lit_ty, trial) {
                    return false;
                }
                let constraints_ok = before_constraints.iter().all(|(class, before, c_span)| {
                    let bound = trial.resolve(before);
                    if before == &bound || bound.contains_error() {
                        return true;
                    }
                    if matches!(bound, Type::Infer(_) | Type::Variable(_)) {
                        return true;
                    }
                    let mut has_unknown = false;
                    map_type(&bound, &mut |part| {
                        if is_unknown(part) {
                            has_unknown = true;
                        }
                        part.clone()
                    });
                    if has_unknown {
                        return self.has_direct_candidate(*class, &bound, types);
                    }
                    self.validate(
                        &Constraint {
                            class: *class,
                            ty: bound,
                            span: *c_span,
                        },
                        types,
                    )
                    .is_ok()
                });
                if constraints_ok {
                    resolved_lit = Some(lit_ty);
                }
                constraints_ok
            });
            if ok && let Some(lit_ty) = resolved_lit {
                matched.push((idx, lit_ty));
            }
        }
        inference.quiet = was_quiet;

        match matched.len() {
            0 => Ok(None),
            1 => Ok(Some(matched.pop().unwrap().1)),
            _ => {
                let listed: Vec<String> = matched
                    .iter()
                    .map(|(idx, _)| {
                        self.format_operator_candidate(&self.operator_instances[*idx], names)
                    })
                    .collect();
                let expr_desc = if lit_is_left {
                    format!(
                        "{lit_text} {op_symbol} {}",
                        other_resolved.display_with(names)
                    )
                } else {
                    format!(
                        "{} {op_symbol} {lit_text}",
                        other_resolved.display_with(names)
                    )
                };
                let sample_suffix = matched
                    .iter()
                    .find_map(|(_, t)| match t {
                        Type::Integer(64, true) => Some(format!("{lit_text}i64")),
                        Type::Integer(32, true) => Some(format!("{lit_text}i32")),
                        Type::Binary(64) => Some(format!("{lit_text}f64")),
                        Type::Binary(32) => Some(format!("{lit_text}f32")),
                        _ => None,
                    })
                    .unwrap_or_else(|| format!("{lit_text}i64"));
                let mut diag = Diagnostic::of(
                    DiagnosticKind::AmbiguousInstanceCandidates,
                    format!(
                        "ambiguous operator instance for {expr_desc}: {} both apply; give the literal a suffix such as {sample_suffix}",
                        listed.join(" and ")
                    ),
                    span,
                );
                for (idx, _) in &matched {
                    let cand = &self.operator_instances[*idx];
                    diag = diag.related(
                        crate::diagnostic::RelatedRole::DeclaredHere,
                        format!("candidate {}", self.format_operator_candidate(cand, names)),
                        cand.span,
                    );
                }
                Err(diag)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_operator(
        &self,
        class_id: usize,
        op_symbol: &str,
        left: &Type,
        right: Option<&Type>,
        inference: &mut Inference,
        pending_constraints: &[Constraint],
        types: &TypeContext<'_>,
        names: &Names,
        span: Span,
    ) -> Result<Option<ResolvedOperator>, Diagnostic> {
        if !self.has_oei(class_id) {
            return Ok(None);
        }
        let left_resolved = inference.resolve(left);
        let right_resolved = right.map(|r| inference.resolve(r));
        if matches!(left_resolved, Type::Infer(_))
            && matches!(right_resolved, None | Some(Type::Infer(_)))
        {
            return Ok(None);
        }

        let indices =
            self.candidate_indices_for_operator(class_id, &left_resolved, right_resolved.as_ref());
        if indices.is_empty() {
            return Ok(None);
        }

        let before_constraints: Vec<(usize, Type, Span)> = pending_constraints
            .iter()
            .map(|c| (c.class, inference.resolve(&c.ty), c.span))
            .collect();
        let actual_key = match &right_resolved {
            Some(r) => Type::Tuple(vec![left_resolved.clone(), r.clone()]),
            None => left_resolved.clone(),
        };

        let was_quiet = inference.quiet;
        inference.quiet = true;
        let mut candidates = Vec::new();
        for idx in indices {
            let cand = &self.operator_instances[idx];
            if cand.right.is_some() != right_resolved.is_some() {
                continue;
            }
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|v| (v.clone(), inference.fresh()))
                .collect();
            let cand_key = match &cand.right {
                Some(cr) => Type::Tuple(vec![substitute(&cand.left, &subs), substitute(cr, &subs)]),
                None => substitute(&cand.left, &subs),
            };
            let accepted = inference.unifies(&actual_key, &cand_key, types, |trial| {
                before_constraints.iter().all(|(class, before, c_span)| {
                    let bound = trial.resolve(before);
                    if before == &bound || bound.contains_error() {
                        return true;
                    }
                    if matches!(bound, Type::Infer(_) | Type::Variable(_)) {
                        return true;
                    }
                    let mut has_unknown = false;
                    map_type(&bound, &mut |part| {
                        if is_unknown(part) {
                            has_unknown = true;
                        }
                        part.clone()
                    });
                    if has_unknown {
                        return self.has_direct_candidate(*class, &bound, types);
                    }
                    self.validate(
                        &Constraint {
                            class: *class,
                            ty: bound,
                            span: *c_span,
                        },
                        types,
                    )
                    .is_ok()
                })
            });
            if accepted {
                candidates.push(idx);
            }
        }
        inference.quiet = was_quiet;

        if candidates.is_empty() {
            return Ok(None);
        }
        if candidates.len() >= 2 {
            let listed: Vec<String> = candidates
                .iter()
                .map(|&idx| self.format_operator_candidate(&self.operator_instances[idx], names))
                .collect();
            let expr_desc = match &right_resolved {
                Some(r) => format!(
                    "{} {op_symbol} {}",
                    left_resolved.display_with(names),
                    r.display_with(names)
                ),
                None => format!("{op_symbol}{}", left_resolved.display_with(names)),
            };
            let mut diag = Diagnostic::of(
                DiagnosticKind::AmbiguousInstanceCandidates,
                format!(
                    "ambiguous operator instance for {expr_desc}: {} apply; annotate the operand types",
                    listed.join(", ")
                ),
                span,
            );
            for &idx in &candidates {
                let cand = &self.operator_instances[idx];
                diag = diag.related(
                    crate::diagnostic::RelatedRole::DeclaredHere,
                    format!("candidate {}", self.format_operator_candidate(cand, names)),
                    cand.span,
                );
            }
            return Err(diag);
        }

        let chosen = &self.operator_instances[candidates[0]];
        let OperatorTarget::Extension { function } = chosen.target else {
            return Ok(None);
        };
        let subs: BTreeMap<String, Type> = chosen
            .variables
            .iter()
            .map(|v| (v.clone(), inference.fresh()))
            .collect();
        let cand_l = substitute(&chosen.left, &subs);
        inference.unify(&left_resolved, &cand_l, types, span)?;
        let mut call_params = vec![Type::Reference(Box::new(inference.resolve(&cand_l)), false)];
        if let (Some(actual_r), Some(cand_r_raw)) = (&right_resolved, &chosen.right) {
            let cand_r = substitute(cand_r_raw, &subs);
            inference.unify(actual_r, &cand_r, types, span)?;
            call_params.push(Type::Reference(Box::new(inference.resolve(&cand_r)), false));
        }
        let output_ty = inference.resolve(&substitute(&chosen.output, &subs));
        let type_args = chosen
            .variables
            .iter()
            .map(|name| inference.resolve(&subs[name]))
            .collect();
        let constraints = chosen
            .constraints
            .iter()
            .map(|constraint| Constraint {
                class: constraint.class,
                ty: inference.resolve(&substitute(&constraint.ty, &subs)),
                span,
            })
            .collect();
        let call_signature = Type::function(call_params, output_ty.clone());
        Ok(Some(ResolvedOperator {
            function,
            type_args,
            output_ty,
            constraints,
            call_signature,
        }))
    }

    pub(super) fn matching_oei_headers_for_help(
        &self,
        class_id: usize,
        left: &Type,
        right: &Type,
        names: &Names,
    ) -> Vec<String> {
        let lh = head_constructor(left);
        let rh = head_constructor(right);
        if lh.is_none() && rh.is_none() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for inst in &self.operator_instances {
            if inst.class != class_id || !matches!(inst.target, OperatorTarget::Extension { .. }) {
                continue;
            }
            let ilh = head_constructor(&inst.left);
            let irh = inst.right.as_ref().and_then(head_constructor);
            if (lh.is_some() && lh == ilh) || (rh.is_some() && rh == irh) {
                out.push(self.format_operator_candidate(inst, names));
                if out.len() >= 4 {
                    break;
                }
            }
        }
        out
    }

    pub(super) fn has_index_instances(
        &self,
        self_ty: &Type,
        mutable: bool,
        inference: &mut Inference,
        types: &TypeContext<'_>,
    ) -> bool {
        let self_resolved = inference.resolve(self_ty);
        if is_unknown(&self_resolved) {
            return false;
        }
        let list = if mutable {
            &self.index_mut_instances
        } else {
            &self.index_instances
        };
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let found = list.iter().any(|cand| {
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|name| (name.clone(), inference.fresh()))
                .collect();
            let head = substitute(&cand.self_ty, &subs);
            inference.unifies(&self_resolved, &head, types, |_| true)
        });
        inference.quiet = was_quiet;
        found
    }

    /// NC18: whether `self_ty` has an `Index` (or `IndexMut` if `mutable`) candidate whose key
    /// unifies with an `arity`-tuple of non-selector element types (`selector_unions` excludes
    /// `Slice.Axis`, `Slice.Sel`, and `Slice.Pos`).
    pub(super) fn has_element_tuple_key(
        &self,
        self_ty: &Type,
        mutable: bool,
        arity: usize,
        selector_unions: &[usize],
        inference: &mut Inference,
        types: &TypeContext<'_>,
    ) -> bool {
        let self_resolved = inference.resolve(self_ty);
        if is_unknown(&self_resolved) || arity < 2 {
            return false;
        }
        let list = if mutable {
            &self.index_mut_instances
        } else {
            &self.index_instances
        };
        let probe_elems: Vec<Type> = (0..arity).map(|_| inference.fresh()).collect();
        let actual_pair = Type::Tuple(vec![self_resolved, Type::Tuple(probe_elems)]);
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let found = list.iter().any(|cand| {
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|name| (name.clone(), inference.fresh()))
                .collect();
            let cand_key = substitute(&cand.key_ty, &subs);
            let cand_pair = Type::Tuple(vec![substitute(&cand.self_ty, &subs), cand_key.clone()]);
            inference.unifies(&actual_pair, &cand_pair, types, |trial| {
                let Type::Tuple(items) = trial.resolve(&cand_key) else {
                    return false;
                };
                items.len() == arity
                    && !items.iter().any(
                        |item| matches!(item, Type::Union(uid, _) if selector_unions.contains(uid)),
                    )
            })
        });
        inference.quiet = was_quiet;
        found
    }

    /// NC18: whether `self_ty` has an `Index` (or `IndexMut` if `mutable`) candidate whose key
    /// unifies with `[T]` for a non-selector element type `T`.
    pub(super) fn has_element_array_key(
        &self,
        self_ty: &Type,
        mutable: bool,
        selector_unions: &[usize],
        inference: &mut Inference,
        types: &TypeContext<'_>,
    ) -> bool {
        let self_resolved = inference.resolve(self_ty);
        if is_unknown(&self_resolved) {
            return false;
        }
        let list = if mutable {
            &self.index_mut_instances
        } else {
            &self.index_instances
        };
        let elem = inference.fresh();
        let actual_pair = Type::Tuple(vec![self_resolved, Type::Array(Box::new(elem))]);
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let found = list.iter().any(|cand| {
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|name| (name.clone(), inference.fresh()))
                .collect();
            let cand_key = substitute(&cand.key_ty, &subs);
            let cand_pair = Type::Tuple(vec![substitute(&cand.self_ty, &subs), cand_key.clone()]);
            inference.unifies(&actual_pair, &cand_pair, types, |trial| {
                let Type::Array(item) = trial.resolve(&cand_key) else {
                    return false;
                };
                !matches!(item.as_ref(), Type::Union(uid, _) if selector_unions.contains(uid))
            })
        });
        inference.quiet = was_quiet;
        found
    }

    /// NC18: whether `self_ty` has an `Index` (or `IndexMut` if `mutable`) candidate whose key,
    /// once `self_ty` unifies with the candidate head, is already non-variable and unifies with
    /// `probe_key` (used for `[Slice.Sel]`, `Slice.Pos` tuples, and `[Slice.Pos]`).
    pub(super) fn has_exact_index_key(
        &self,
        self_ty: &Type,
        mutable: bool,
        probe_key: &Type,
        inference: &mut Inference,
        types: &TypeContext<'_>,
    ) -> bool {
        let self_resolved = inference.resolve(self_ty);
        if is_unknown(&self_resolved) {
            return false;
        }
        let list = if mutable {
            &self.index_mut_instances
        } else {
            &self.index_instances
        };
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let found = list.iter().any(|cand| {
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|name| (name.clone(), inference.fresh()))
                .collect();
            let cand_self = substitute(&cand.self_ty, &subs);
            let cand_key = substitute(&cand.key_ty, &subs);
            let mut key_concrete = false;
            if !inference.unifies(&self_resolved, &cand_self, types, |trial| {
                key_concrete = !is_unknown(&trial.resolve(&cand_key));
                true
            }) || !key_concrete
            {
                return false;
            }
            let actual_pair = Type::Tuple(vec![self_resolved.clone(), probe_key.clone()]);
            let cand_pair = Type::Tuple(vec![cand_self, cand_key]);
            inference.unifies(&actual_pair, &cand_pair, types, |_| true)
        });
        inference.quiet = was_quiet;
        found
    }

    /// NC18: smallest `m >= min_arity.max(1)` for which `self_ty` has an `Index` candidate whose
    /// key (after unifying `self_ty`) is `Slice.Sel` (`m == 1`) or an `m`-tuple of `Slice.Sel`.
    pub(super) fn min_sel_tuple_arity(
        &self,
        self_ty: &Type,
        min_arity: usize,
        sel_ty: &Type,
        inference: &mut Inference,
        types: &TypeContext<'_>,
    ) -> Option<usize> {
        let self_resolved = inference.resolve(self_ty);
        if is_unknown(&self_resolved) {
            return None;
        }
        let need = min_arity.max(1);
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let mut best: Option<usize> = None;
        for cand in &self.index_instances {
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|name| (name.clone(), inference.fresh()))
                .collect();
            let cand_self = substitute(&cand.self_ty, &subs);
            let cand_key = substitute(&cand.key_ty, &subs);
            let mut found_arity: Option<usize> = None;
            if inference.unifies(&self_resolved, &cand_self, types, |trial| {
                let resolved_key = trial.resolve(&cand_key);
                if &resolved_key == sel_ty && need <= 1 {
                    found_arity = Some(1);
                } else if let Type::Tuple(items) = &resolved_key
                    && items.len() >= need
                    && items.iter().all(|item| item == sel_ty)
                {
                    found_arity = Some(items.len());
                }
                true
            }) && let Some(arity) = found_arity
            {
                best = Some(best.map_or(arity, |cur| cur.min(arity)));
            }
        }
        inference.quiet = was_quiet;
        best
    }

    /// Returns a key type hint when every `Index`/`IndexMut` candidate matching `self_ty` yields
    /// the same key shape (so untyped literals like `m[(1, 2)]` or `grid[0]` unify cleanly without
    /// breaking multi-key types like `Tensor`).
    pub(super) fn index_key_hint(
        &self,
        self_ty: &Type,
        mutable: bool,
        inference: &mut Inference,
        types: &TypeContext<'_>,
    ) -> Option<Type> {
        let self_resolved = inference.resolve(self_ty);
        if is_unknown(&self_resolved) {
            return None;
        }
        let list = if mutable {
            &self.index_mut_instances
        } else {
            &self.index_instances
        };
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let mut matched: Option<Type> = None;
        for cand in list {
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|name| (name.clone(), inference.fresh()))
                .collect();
            let head = substitute(&cand.self_ty, &subs);
            let cand_key = substitute(&cand.key_ty, &subs);
            let mut key_out = None;
            if inference.unifies(&self_resolved, &head, types, |inf| {
                key_out = Some(inf.resolve(&cand_key));
                true
            }) {
                let key = key_out.unwrap();
                if matched.is_some() || is_unknown(&key) {
                    inference.quiet = was_quiet;
                    return None;
                }
                matched = Some(key);
            }
        }
        inference.quiet = was_quiet;
        matched
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_index(
        &self,
        self_ty: &Type,
        key_ty: &Type,
        mutable: bool,
        inference: &mut Inference,
        pending_constraints: &[Constraint],
        types: &TypeContext<'_>,
        names: &Names,
        span: Span,
        key_span: Span,
    ) -> Result<Option<ResolvedIndex>, Diagnostic> {
        let list = if mutable {
            &self.index_mut_instances
        } else {
            &self.index_instances
        };
        let self_resolved = inference.resolve(self_ty);
        if is_unknown(&self_resolved) {
            return Ok(None);
        }
        let key_resolved = inference.resolve(key_ty);
        let before_constraints: Vec<(usize, Type, Span)> = pending_constraints
            .iter()
            .map(|c| (c.class, inference.resolve(&c.ty), c.span))
            .collect();
        let actual_pair = Type::Tuple(vec![self_resolved.clone(), key_resolved.clone()]);
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let mut candidates = Vec::new();
        for (idx, cand) in list.iter().enumerate() {
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|name| (name.clone(), inference.fresh()))
                .collect();
            let cand_pair = Type::Tuple(vec![
                substitute(&cand.self_ty, &subs),
                substitute(&cand.key_ty, &subs),
            ]);
            let accepted = inference.unifies(&actual_pair, &cand_pair, types, |trial| {
                before_constraints.iter().all(|(class, before, c_span)| {
                    let bound = trial.resolve(before);
                    if before == &bound || bound.contains_error() {
                        return true;
                    }
                    let mut has_unknown = false;
                    map_type(&bound, &mut |part| {
                        if is_unknown(part) {
                            has_unknown = true;
                        }
                        part.clone()
                    });
                    if has_unknown {
                        return true;
                    }
                    self.validate(
                        &Constraint {
                            class: *class,
                            ty: bound,
                            span: *c_span,
                        },
                        types,
                    )
                    .is_ok()
                })
            });
            if accepted {
                candidates.push(idx);
            }
        }
        inference.quiet = was_quiet;
        if candidates.is_empty() {
            return Ok(None);
        }
        if candidates.len() >= 2 {
            let class_name = if mutable { "IndexMut" } else { "Index" };
            let listed: Vec<String> = candidates
                .iter()
                .map(|&i| {
                    let c = &list[i];
                    format!(
                        "{class_name}<{}, {}, {}>",
                        c.self_ty.display_with(names),
                        c.key_ty.display_with(names),
                        c.output_ty.display_with(names)
                    )
                })
                .collect();
            let mut has_literal = false;
            map_type(&key_resolved, &mut |part| {
                if inference.is_numeric_literal(part) {
                    has_literal = true;
                }
                part.clone()
            });
            let mut diag = Diagnostic::of(
                DiagnosticKind::AmbiguousInstanceCandidates,
                format!(
                    "more than one {class_name} instance fits {} with this key: {}; give the key a type",
                    self_resolved.display_with(names),
                    listed.join(", ")
                ),
                key_span,
            );
            for &i in candidates.iter().take(8) {
                let c = &list[i];
                diag = diag.related(
                    crate::diagnostic::RelatedRole::DeclaredHere,
                    format!(
                        "candidate {class_name}<{}, {}, {}> declared here",
                        c.self_ty.display_with(names),
                        c.key_ty.display_with(names),
                        c.output_ty.display_with(names)
                    ),
                    c.span,
                );
            }
            let help = if has_literal {
                "give the number literal a type suffix, for example '1i64' or '1i8'"
            } else {
                "annotate the key expression or parameter with a concrete type, for example '\\(k: [i64]) -> t[k]'"
            };
            return Err(diag.with_help(help));
        }
        let cand = &list[candidates[0]];
        let subs: BTreeMap<String, Type> = cand
            .variables
            .iter()
            .map(|name| (name.clone(), inference.fresh()))
            .collect();
        let cand_self = substitute(&cand.self_ty, &subs);
        let cand_key = substitute(&cand.key_ty, &subs);
        inference.unify(self_ty, &cand_self, types, span)?;
        inference.unify(key_ty, &cand_key, types, span)?;
        let type_args: Vec<Type> = cand
            .variables
            .iter()
            .map(|name| inference.resolve(&subs[name]))
            .collect();
        let output_ty = inference.resolve(&substitute(&cand.output_ty, &subs));
        let constraints: Vec<Constraint> = cand
            .constraints
            .iter()
            .map(|c| Constraint {
                class: c.class,
                ty: inference.resolve(&substitute(&c.ty, &subs)),
                span,
            })
            .collect();
        let final_self = inference.resolve(&cand_self);
        let final_key = inference.resolve(&cand_key);
        let call_signature = if mutable {
            Type::function(
                vec![
                    Type::Reference(Box::new(final_key), false),
                    output_ty.clone(),
                    Type::Reference(Box::new(final_self), true),
                ],
                Type::Unit,
            )
        } else {
            Type::function(
                vec![
                    Type::Reference(Box::new(final_key), false),
                    Type::Reference(Box::new(final_self), false),
                ],
                output_ty.clone(),
            )
        };
        Ok(Some(ResolvedIndex {
            function: cand.function,
            type_args,
            output_ty,
            borrows_base: cand.borrows_base,
            constraints,
            call_signature,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_index_borrow_mut(
        &self,
        self_ty: &Type,
        key_ty: &Type,
        inference: &mut Inference,
        pending_constraints: &[Constraint],
        types: &TypeContext<'_>,
        names: &Names,
        span: Span,
        key_span: Span,
    ) -> Result<Option<ResolvedIndex>, Diagnostic> {
        let list = &self.index_borrow_mut_instances;
        let self_resolved = inference.resolve(self_ty);
        if is_unknown(&self_resolved) {
            return Ok(None);
        }
        let key_resolved = inference.resolve(key_ty);
        let before_constraints: Vec<(usize, Type, Span)> = pending_constraints
            .iter()
            .map(|c| (c.class, inference.resolve(&c.ty), c.span))
            .collect();
        let actual_pair = Type::Tuple(vec![self_resolved.clone(), key_resolved.clone()]);
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let mut candidates = Vec::new();
        for (idx, cand) in list.iter().enumerate() {
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|name| (name.clone(), inference.fresh()))
                .collect();
            let cand_pair = Type::Tuple(vec![
                substitute(&cand.self_ty, &subs),
                substitute(&cand.key_ty, &subs),
            ]);
            let accepted = inference.unifies(&actual_pair, &cand_pair, types, |trial| {
                before_constraints.iter().all(|(class, before, c_span)| {
                    let bound = trial.resolve(before);
                    if before == &bound || bound.contains_error() {
                        return true;
                    }
                    let mut has_unknown = false;
                    map_type(&bound, &mut |part| {
                        if is_unknown(part) {
                            has_unknown = true;
                        }
                        part.clone()
                    });
                    if has_unknown {
                        return true;
                    }
                    self.validate(
                        &Constraint {
                            class: *class,
                            ty: bound,
                            span: *c_span,
                        },
                        types,
                    )
                    .is_ok()
                })
            });
            if accepted {
                candidates.push(idx);
            }
        }
        inference.quiet = was_quiet;
        if candidates.is_empty() {
            return Ok(None);
        }
        if candidates.len() >= 2 {
            let listed: Vec<String> = candidates
                .iter()
                .map(|&i| {
                    let c = &list[i];
                    format!(
                        "IndexBorrowMut<{}, {}, {}>",
                        c.self_ty.display_with(names),
                        c.key_ty.display_with(names),
                        c.output_ty.display_with(names)
                    )
                })
                .collect();
            let mut diag = Diagnostic::of(
                DiagnosticKind::AmbiguousInstanceCandidates,
                format!(
                    "more than one IndexBorrowMut instance fits {} with this key: {}; give the key a type",
                    self_resolved.display_with(names),
                    listed.join(", ")
                ),
                key_span,
            );
            for &i in candidates.iter().take(8) {
                let c = &list[i];
                diag = diag.related(
                    crate::diagnostic::RelatedRole::DeclaredHere,
                    format!(
                        "candidate IndexBorrowMut<{}, {}, {}> declared here",
                        c.self_ty.display_with(names),
                        c.key_ty.display_with(names),
                        c.output_ty.display_with(names)
                    ),
                    c.span,
                );
            }
            return Err(diag.with_help(
                "annotate the key expression or parameter with a concrete type, for example '[Slice.Sel]'",
            ));
        }
        let cand = &list[candidates[0]];
        let subs: BTreeMap<String, Type> = cand
            .variables
            .iter()
            .map(|name| (name.clone(), inference.fresh()))
            .collect();
        let cand_self = substitute(&cand.self_ty, &subs);
        let cand_key = substitute(&cand.key_ty, &subs);
        inference.unify(self_ty, &cand_self, types, span)?;
        inference.unify(key_ty, &cand_key, types, span)?;
        let type_args: Vec<Type> = cand
            .variables
            .iter()
            .map(|name| inference.resolve(&subs[name]))
            .collect();
        let output_ty = inference.resolve(&substitute(&cand.output_ty, &subs));
        let constraints: Vec<Constraint> = cand
            .constraints
            .iter()
            .map(|c| Constraint {
                class: c.class,
                ty: inference.resolve(&substitute(&c.ty, &subs)),
                span,
            })
            .collect();
        let final_self = inference.resolve(&cand_self);
        let final_key = inference.resolve(&cand_key);
        let call_signature = Type::function(
            vec![
                Type::Reference(Box::new(final_key), false),
                Type::Reference(Box::new(final_self), true),
            ],
            output_ty.clone(),
        );
        Ok(Some(ResolvedIndex {
            function: cand.function,
            type_args,
            output_ty,
            borrows_base: cand.borrows_base,
            constraints,
            call_signature,
        }))
    }

    fn assign_candidate_indices(&self, class_id: usize, target_ty: &Type) -> Vec<usize> {
        let t_head = head_constructor(target_ty);
        let mut indices = Vec::new();
        for (&(cid, th, _), bucket) in &self.assign_heads {
            if cid == class_id && (t_head.is_none() || th.is_none() || t_head == th) {
                indices.extend(bucket.iter().copied());
            }
        }
        indices.sort_unstable();
        indices.dedup();
        indices
    }

    /// NC20 (§4): chooses an expected RHS type for `target op= rhs` when `target` is a known
    /// non-builtin named type:
    /// - if exactly 1 `AddAssign`..`RemAssign` candidate unifies with `target`, returns its `Rhs`;
    /// - if multiple candidates unify with `target` and `rhs` is an untyped number literal, picks
    ///   the literal-compatible candidate per NC19 rule (a) (reporting `E1043` if >= 2 match).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn assign_op_rhs_hint(
        &self,
        class_id: usize,
        op_symbol: &str,
        target_ty: &Type,
        rhs_is_untyped_lit: bool,
        lit_is_float: bool,
        lit_int: Option<(u128, bool)>,
        lit_text: &str,
        inference: &mut Inference,
        pending_constraints: &[Constraint],
        types: &TypeContext<'_>,
        names: &Names,
        span: Span,
    ) -> Result<Option<Type>, Diagnostic> {
        let target_resolved = inference.resolve(target_ty);
        if !Self::is_named_non_builtin_type(&target_resolved, names) {
            return Ok(None);
        }
        let indices = self.assign_candidate_indices(class_id, &target_resolved);
        if indices.is_empty() {
            return Ok(None);
        }
        let before_constraints: Vec<(usize, Type, Span)> = pending_constraints
            .iter()
            .map(|c| (c.class, inference.resolve(&c.ty), c.span))
            .collect();
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let mut target_matches: Vec<(usize, Type)> = Vec::new();
        for idx in indices {
            let cand = &self.assign_instances[idx];
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|v| (v.clone(), inference.fresh()))
                .collect();
            let ct = substitute(&cand.target_ty, &subs);
            let cr = substitute(&cand.rhs_ty, &subs);
            let mut resolved_rhs = None;
            let ok = inference.unifies(&ct, &target_resolved, types, |trial| {
                let constraints_ok = before_constraints.iter().all(|(class, before, c_span)| {
                    let bound = trial.resolve(before);
                    if before == &bound || bound.contains_error() {
                        return true;
                    }
                    if matches!(bound, Type::Infer(_) | Type::Variable(_)) {
                        return true;
                    }
                    let mut has_unknown = false;
                    map_type(&bound, &mut |part| {
                        if is_unknown(part) {
                            has_unknown = true;
                        }
                        part.clone()
                    });
                    if has_unknown {
                        return self.has_direct_candidate(*class, &bound, types);
                    }
                    self.validate(
                        &Constraint {
                            class: *class,
                            ty: bound,
                            span: *c_span,
                        },
                        types,
                    )
                    .is_ok()
                });
                if constraints_ok {
                    resolved_rhs = Some(trial.resolve(&cr));
                }
                constraints_ok
            });
            if ok && let Some(rhs) = resolved_rhs {
                target_matches.push((idx, rhs));
            }
        }
        if target_matches.len() == 1 {
            inference.quiet = was_quiet;
            let (_, rhs) = target_matches.pop().unwrap();
            return Ok(Some(rhs));
        }
        if !rhs_is_untyped_lit || target_matches.is_empty() {
            inference.quiet = was_quiet;
            return Ok(None);
        }

        let is_std_bigint = |ty: &Type| -> bool {
            matches!(
                ty,
                Type::Record(id, _)
                    if types.records[*id].origin == ModuleOrigin::Std
                        && types.records[*id].name == "BigInt.BigInt"
            )
        };
        let literal_accepts = |cand_lit: &Type, trial: &Inference| -> bool {
            if let Type::Infer(_) = cand_lit {
                return before_constraints.iter().all(|(class, before, _)| {
                    if trial.resolve(before) != *cand_lit {
                        return true;
                    }
                    let cname = self.declarations[*class].name.as_str();
                    if lit_is_float {
                        !matches!(cname, "Integer" | "SignedInteger" | "UnsignedInteger")
                    } else if matches!(lit_int, Some((_, true))) {
                        cname != "UnsignedInteger"
                    } else {
                        true
                    }
                });
            }
            if matches!(cand_lit, Type::Variable(_)) {
                return true;
            }
            if lit_is_float {
                return cand_lit.is_float();
            }
            if cand_lit.is_float() || is_std_bigint(cand_lit) {
                return true;
            }
            if let Type::Integer(bits, signed) = cand_lit {
                if let Some((val, neg)) = lit_int {
                    if neg && !signed {
                        return false;
                    }
                    let max = if *signed {
                        (1u128 << (bits - 1)) - u128::from(!neg)
                    } else if *bits == 128 {
                        u128::MAX
                    } else {
                        (1u128 << bits) - 1
                    };
                    return val <= max;
                }
                return true;
            }
            false
        };

        let mut lit_matches: Vec<(usize, Type)> = Vec::new();
        for (idx, _) in target_matches {
            let cand = &self.assign_instances[idx];
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|v| (v.clone(), inference.fresh()))
                .collect();
            let ct = substitute(&cand.target_ty, &subs);
            let cr = substitute(&cand.rhs_ty, &subs);
            let mut resolved_rhs = None;
            let ok = inference.unifies(&ct, &target_resolved, types, |trial| {
                let rhs = trial.resolve(&cr);
                if !literal_accepts(&rhs, trial) {
                    return false;
                }
                resolved_rhs = Some(rhs);
                true
            });
            if ok && let Some(rhs) = resolved_rhs {
                lit_matches.push((idx, rhs));
            }
        }
        inference.quiet = was_quiet;
        match lit_matches.len() {
            0 => Ok(None),
            1 => Ok(Some(lit_matches.pop().unwrap().1)),
            _ => {
                let class_name = &self.declarations[class_id].name;
                let listed: Vec<String> = lit_matches
                    .iter()
                    .map(|(idx, _)| {
                        let c = &self.assign_instances[*idx];
                        format!(
                            "{class_name}<{}, {}>",
                            c.target_ty.display_with(names),
                            c.rhs_ty.display_with(names)
                        )
                    })
                    .collect();
                let sample_suffix = lit_matches
                    .iter()
                    .find_map(|(_, t)| match t {
                        Type::Integer(64, true) => Some(format!("{lit_text}i64")),
                        Type::Integer(32, true) => Some(format!("{lit_text}i32")),
                        Type::Binary(64) => Some(format!("{lit_text}f64")),
                        Type::Binary(32) => Some(format!("{lit_text}f32")),
                        _ => None,
                    })
                    .unwrap_or_else(|| format!("{lit_text}i64"));
                let mut diag = Diagnostic::of(
                    DiagnosticKind::AmbiguousInstanceCandidates,
                    format!(
                        "ambiguous {class_name} instance for {} {op_symbol} {lit_text}: {} both apply; give the literal a suffix such as {sample_suffix}",
                        target_resolved.display_with(names),
                        listed.join(" and ")
                    ),
                    span,
                );
                for (idx, _) in lit_matches.iter().take(8) {
                    let c = &self.assign_instances[*idx];
                    diag = diag.related(
                        crate::diagnostic::RelatedRole::DeclaredHere,
                        format!(
                            "candidate {class_name}<{}, {}> declared here",
                            c.target_ty.display_with(names),
                            c.rhs_ty.display_with(names)
                        ),
                        c.span,
                    );
                }
                Err(diag)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_assign_op(
        &self,
        class_id: usize,
        target_ty: &Type,
        rhs_ty: &Type,
        inference: &mut Inference,
        pending_constraints: &[Constraint],
        types: &TypeContext<'_>,
        names: &Names,
        span: Span,
    ) -> Result<Option<ResolvedAssignOp>, Diagnostic> {
        let target_resolved = inference.resolve(target_ty);
        if is_unknown(&target_resolved) {
            return Ok(None);
        }
        let rhs_resolved = inference.resolve(rhs_ty);
        let indices = self.assign_candidate_indices(class_id, &target_resolved);
        if indices.is_empty() {
            return Ok(None);
        }
        let before_constraints: Vec<(usize, Type, Span)> = pending_constraints
            .iter()
            .map(|c| (c.class, inference.resolve(&c.ty), c.span))
            .collect();
        let actual_pair = Type::Tuple(vec![target_resolved.clone(), rhs_resolved.clone()]);
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let mut candidates = Vec::new();
        for idx in indices {
            let cand = &self.assign_instances[idx];
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|v| (v.clone(), inference.fresh()))
                .collect();
            let cand_pair = Type::Tuple(vec![
                substitute(&cand.target_ty, &subs),
                substitute(&cand.rhs_ty, &subs),
            ]);
            let accepted = inference.unifies(&actual_pair, &cand_pair, types, |trial| {
                let check_constraint = |class: usize, bound: Type, c_span: Span| -> bool {
                    if bound.contains_error() || matches!(bound, Type::Infer(_) | Type::Variable(_))
                    {
                        return true;
                    }
                    let mut has_unknown = false;
                    map_type(&bound, &mut |part| {
                        if is_unknown(part) {
                            has_unknown = true;
                        }
                        part.clone()
                    });
                    if has_unknown {
                        return self.has_direct_candidate(class, &bound, types);
                    }
                    self.validate(
                        &Constraint {
                            class,
                            ty: bound,
                            span: c_span,
                        },
                        types,
                    )
                    .is_ok()
                };
                before_constraints.iter().all(|(class, before, c_span)| {
                    let bound = trial.resolve(before);
                    before == &bound || check_constraint(*class, bound, *c_span)
                }) && cand.constraints.iter().all(|c| {
                    let bound = trial.resolve(&substitute(&c.ty, &subs));
                    check_constraint(c.class, bound, span)
                })
            });
            if accepted {
                candidates.push(idx);
            }
        }
        inference.quiet = was_quiet;
        if candidates.is_empty() {
            return Ok(None);
        }
        if candidates.len() >= 2 {
            let class_name = &self.declarations[class_id].name;
            let listed: Vec<String> = candidates
                .iter()
                .map(|&i| {
                    let c = &self.assign_instances[i];
                    format!(
                        "{class_name}<{}, {}>",
                        c.target_ty.display_with(names),
                        c.rhs_ty.display_with(names)
                    )
                })
                .collect();
            let mut diag = Diagnostic::of(
                DiagnosticKind::AmbiguousInstanceCandidates,
                format!(
                    "more than one {class_name} instance fits ({}, {}): {}; annotate the operand type",
                    target_resolved.display_with(names),
                    rhs_resolved.display_with(names),
                    listed.join(", ")
                ),
                span,
            );
            for &i in candidates.iter().take(8) {
                let c = &self.assign_instances[i];
                diag = diag.related(
                    crate::diagnostic::RelatedRole::DeclaredHere,
                    format!(
                        "candidate {class_name}<{}, {}> declared here",
                        c.target_ty.display_with(names),
                        c.rhs_ty.display_with(names)
                    ),
                    c.span,
                );
            }
            return Err(diag.with_help("annotate the right-hand expression with a concrete type"));
        }
        let cand = &self.assign_instances[candidates[0]];
        let subs: BTreeMap<String, Type> = cand
            .variables
            .iter()
            .map(|v| (v.clone(), inference.fresh()))
            .collect();
        let cand_target = substitute(&cand.target_ty, &subs);
        let cand_rhs = substitute(&cand.rhs_ty, &subs);
        inference.unify(target_ty, &cand_target, types, span)?;
        inference.unify(rhs_ty, &cand_rhs, types, span)?;
        let type_args: Vec<Type> = cand
            .variables
            .iter()
            .map(|v| inference.resolve(&subs[v]))
            .collect();
        let constraints: Vec<Constraint> = cand
            .constraints
            .iter()
            .map(|c| Constraint {
                class: c.class,
                ty: inference.resolve(&substitute(&c.ty, &subs)),
                span,
            })
            .collect();
        let final_target = inference.resolve(&cand_target);
        let final_rhs = inference.resolve(&cand_rhs);
        let call_signature = Type::function(
            vec![
                Type::Reference(Box::new(final_rhs), false),
                Type::Reference(Box::new(final_target), true),
            ],
            Type::Unit,
        );
        Ok(Some(ResolvedAssignOp {
            function: cand.function,
            type_args,
            constraints,
            call_signature,
        }))
    }

    pub(super) fn has_operator_for_assign_help(
        &self,
        op: BinaryOp,
        target_ty: &Type,
        rhs_ty: &Type,
        inference: &mut Inference,
        types: &TypeContext<'_>,
    ) -> bool {
        let Some(&arith_class) = self.names.get(binary_class(op)) else {
            return false;
        };
        let t_res = inference.resolve(target_ty);
        let r_res = inference.resolve(rhs_ty);
        let actual = Type::Tuple(vec![t_res.clone(), r_res, t_res]);
        let was_quiet = inference.quiet;
        inference.quiet = true;
        let found = self.operator_instances.iter().any(|cand| {
            if cand.class != arith_class {
                return false;
            }
            let Some(ref cand_r) = cand.right else {
                return false;
            };
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|v| (v.clone(), inference.fresh()))
                .collect();
            let triple = Type::Tuple(vec![
                substitute(&cand.left, &subs),
                substitute(cand_r, &subs),
                substitute(&cand.output, &subs),
            ]);
            inference.unifies(&actual, &triple, types, |_| true)
        });
        inference.quiet = was_quiet;
        found
    }

    /// Heads of the `Drop` instances: the records and unions with a user drop (B07).
    pub(super) fn drop_heads(&self) -> impl Iterator<Item = &Type> {
        let drop = self.names["Drop"];
        self.instances
            .iter()
            .filter(move |instance| instance.class == drop)
            .map(|instance| &instance.head)
    }

    /// Checks that every instance context entails the class's superclasses. It runs after the
    /// `Drop` marks are set, so `Copy`-like superclasses see the final type properties.
    pub fn check_superclasses(
        &self,
        types: &TypeContext<'_>,
        diagnostics: &mut Diagnostics,
    ) -> Result<(), Diagnostic> {
        for instance in &self.instances {
            let constraint = Constraint {
                class: instance.class,
                ty: instance.head.clone(),
                span: instance.span,
            };
            for superclass in self.superclasses(&constraint)? {
                let checked = self.normalize(&superclass, types).and_then(|required| {
                    for obligation in required {
                        if !self.entails(&instance.constraints, &obligation, types)? {
                            return Err(Diagnostic::of(DiagnosticKind::InstanceMissingSuperclass, "instance context does not entail its superclass; add the required constraint or instance", instance.span));
                        }
                    }
                    Ok(())
                });
                if let Err(mut error) = checked {
                    if error.code != "E1017" {
                        error = error.recode(if instance.derived {
                            DiagnosticKind::DerivedInstanceInvalid
                        } else {
                            DiagnosticKind::InstanceCheckFailed
                        });
                    }
                    diagnostics.push(error);
                }
            }
        }
        diagnostics.check()
    }

    fn matching_instance(
        &self,
        class: usize,
        ty: &Type,
        types: &TypeContext<'_>,
    ) -> Option<(&InstanceTemplate, BTreeMap<String, Type>)> {
        let found = self.unifying_instance(class, ty, types, Inference::quiet, true);
        #[cfg(test)]
        if crate::parallel::COMPARE_INSTANCE_TRIALS.get() {
            use std::sync::atomic::Ordering::Relaxed;
            COMPARED_INSTANCE_TRIALS.fetch_add(1, Relaxed);
            if self.instance_candidates(class, ty, types).is_some() {
                INDEXED_INSTANCE_TRIALS.fetch_add(1, Relaxed);
            }
            let key = |found: &Option<(&InstanceTemplate, BTreeMap<String, Type>)>| {
                found.as_ref().map(|(instance, substitutions)| {
                    (std::ptr::from_ref(*instance), substitutions.clone())
                })
            };
            // PB08 O3(b): the indexed trials choose what every instance in order chooses.
            let linear = self.unifying_instance(class, ty, types, Inference::quiet, false);
            assert_eq!(key(&found), key(&linear), "{}", ty.display(types));
            // PB08 O3: and so do the trials that write their messages.
            let loud = self.unifying_instance(class, ty, types, Inference::default, false);
            assert_eq!(key(&found), key(&loud), "{}", ty.display(types));
        }
        found
    }

    /// The instances of `class` whose head may unify with the closed type `ty`, in declaration
    /// order (PB08 O3(b)): those under `None` in `lookup`, and those whose head has the outermost
    /// constructor of `ty` when `head_constructor` gives one. A head of another constructor never
    /// unifies with `ty`: `unify` matches two types with different outermost constructors only
    /// through an inference variable (a head's type variable), an application or a partial
    /// application, or an erroneous type, and those heads are under `None`. `None` (try every
    /// instance) when `ty` itself is an application, a partial application or an anonymous union,
    /// or holds an erroneous type.
    fn instance_candidates(
        &self,
        class: usize,
        ty: &Type,
        types: &TypeContext<'_>,
    ) -> Option<impl Iterator<Item = usize> + '_> {
        let anonymous = matches!(ty, Type::Union(id, _)
            if types.unions.get(*id).is_some_and(CheckedUnion::is_anonymous));
        if anonymous
            || matches!(ty, Type::Application(..) | Type::Partial(_))
            || ty.contains_error()
        {
            return None;
        }
        let bucket = |key| {
            self.lookup
                .get(&(class, key))
                .map_or(&[][..], Vec::as_slice)
        };
        // Without an outermost constructor (a type variable, a reference, a function...), only the
        // heads under `None` may unify.
        let mut keyed = head_constructor(ty)
            .map_or(&[][..], |key| bucket(Some(key)))
            .iter()
            .copied()
            .peekable();
        let mut open = bucket(None).iter().copied().peekable();
        // Both lists are in declaration order; merge them.
        Some(std::iter::from_fn(move || {
            match (keyed.peek(), open.peek()) {
                (Some(left), Some(right)) if left < right => keyed.next(),
                (Some(_), Some(_)) | (None, _) => open.next(),
                (Some(_), None) => keyed.next(),
            }
        }))
    }

    /// The first instance of `class` whose head unifies with the closed type `ty`, and the types
    /// of its variables, unified by inferences that `inference` makes. With `indexed`, only the
    /// `instance_candidates` are tried; the others never unify, so the first is the same.
    fn unifying_instance(
        &self,
        class: usize,
        ty: &Type,
        types: &TypeContext<'_>,
        inference: fn() -> Inference,
        indexed: bool,
    ) -> Option<(&InstanceTemplate, BTreeMap<String, Type>)> {
        // The fresh inference below knows nothing of the caller's variables.
        let mut open = false;
        map_type(ty, &mut |ty| {
            open |= matches!(ty, Type::Infer(_));
            ty.clone()
        });
        if open {
            return None;
        }
        let trial = |instance: &'_ InstanceTemplate| {
            let mut inference = inference();
            let substitutions: BTreeMap<_, _> = instance
                .variables
                .iter()
                .map(|name| (name.clone(), inference.fresh()))
                .collect();
            inference
                .unify(
                    &substitute(&instance.head, &substitutions),
                    ty,
                    types,
                    instance.span,
                )
                .ok()?;
            let substitutions = substitutions
                .into_iter()
                .map(|(name, ty)| (name, inference.resolve(&ty)))
                .collect();
            Some(substitutions)
        };
        match indexed
            .then(|| self.instance_candidates(class, ty, types))
            .flatten()
        {
            Some(mut candidates) => candidates.find_map(|index| {
                let instance = &self.instances[index];
                trial(instance).map(|substitutions| (instance, substitutions))
            }),
            None => self
                .instances
                .iter()
                .filter(|instance| instance.class == class)
                .find_map(|instance| {
                    trial(instance).map(|substitutions| (instance, substitutions))
                }),
        }
    }

    pub(super) fn derived_error(&self, function: usize, mut error: Diagnostic) -> Diagnostic {
        if matches!(error.code, "E1005" | "E1027") {
            if let Some(instance) = self.instances.iter().find(|instance| {
                instance.derived
                    && instance
                        .methods
                        .iter()
                        .any(|(method, _)| *method == function)
            }) {
                error = error.recode(DiagnosticKind::DerivedInstanceInvalid);
                error.span = instance.span;
            }
        }
        error
    }

    /// Whether the concrete type `ty` satisfies the class `name`.
    pub(super) fn holds(&self, name: &str, ty: &Type, types: &TypeContext<'_>) -> bool {
        self.holds_class(self.names[name], ty, types)
    }

    /// Whether the class with id `class` has an instance for `ty`, a type without variables.
    pub(super) fn holds_class(&self, class: usize, ty: &Type, types: &TypeContext<'_>) -> bool {
        let constraint = Constraint {
            class,
            ty: ty.clone(),
            span: Span::default(),
        };
        self.normalize(&constraint, types)
            .is_ok_and(|residual| residual.is_empty())
    }

    pub(super) fn constraint_expressions(
        &self,
        constraints: &[Constraint],
        types: &TypeContext<'_>,
    ) -> Result<Vec<ConstraintExpr>, Diagnostic> {
        let mut expressions = Vec::new();
        for constraint in constraints {
            for required in self.normalize(constraint, types)? {
                expressions.push(ConstraintExpr {
                    name: ConstraintName::Class(Ident {
                        text: key_path(&self.declarations[required.class].name),
                        span: Span::default(),
                        provenance: Provenance::Generated,
                    }),
                    ty: type_expression(&required.ty, types, Span::default()),
                });
            }
        }
        Ok(expressions)
    }

    /// The function that implements `method` of `class` for the closed type `ty` (an instance's method, or the
    /// class's default when the instance does not define it), and its type arguments; `None` when `ty` is still open
    /// or no declared instance matches (a builtin instance, or a type parameter of a generic body).
    pub(super) fn resolved_method(
        &self,
        class: usize,
        method: usize,
        ty: &Type,
        types: &TypeContext<'_>,
    ) -> Option<(usize, Vec<Type>)> {
        let (instance, substitutions) = self.matching_instance(class, ty, types)?;
        let (function, arguments) = &instance.methods[method];
        Some((
            *function,
            arguments
                .iter()
                .map(|ty| substitute(ty, &substitutions))
                .collect(),
        ))
    }

    fn normalize(
        &self,
        constraint: &Constraint,
        types: &TypeContext<'_>,
    ) -> Result<Vec<Constraint>, Diagnostic> {
        let mut resolution = Resolution::default();
        self.reduce(
            constraint,
            (0, Part::Outside),
            &BTreeMap::new(),
            &mut Budget::default(),
            &mut resolution,
            types,
        )?;
        Ok(resolution.residual)
    }

    /// Resolves `constraint`, adding the obligations that stay for the type variables to
    /// `resolution`, or gives the diagnostic of the first one that fails. `start` is the depth
    /// and the part of `constraint`, `ancestors` the obligations being resolved around it (for
    /// cycles), and `budget` is shared with them: `normalize` starts at depth 0, outside any
    /// anonymous union, with no ancestors and an empty `resolution`.
    fn reduce(
        &self,
        constraint: &Constraint,
        start: (usize, Part),
        ancestors: &BTreeMap<(usize, Type), (usize, bool)>,
        budget: &mut Budget,
        resolution: &mut Resolution,
        types: &TypeContext<'_>,
    ) -> Result<(), Diagnostic> {
        let mut pending = vec![(constraint.clone(), start.0, false, start.1)];
        let mut active = ancestors.clone();
        // A26: the overlap of an anonymous union's `Decode` waits until every other obligation
        // of this resolution is resolved, whatever the order of the members: a member without
        // an instance, inside this union or beside it, is what to fix first (D7).
        let mut overlap: Option<Diagnostic> = None;
        while let Some((current, depth, finished, part)) = pending.pop() {
            if current.ty.contains_error() {
                continue;
            }
            let key = (current.class, current.ty.clone());
            if finished {
                active.remove(&key);
                resolution.completed.insert(key);
                continue;
            }
            if resolution.completed.contains(&key) {
                continue;
            }
            if let Some(&(start, _)) = active.get(&key) {
                let cycle: Vec<_> = active
                    .iter()
                    .filter(|(_, (depth, _))| *depth >= start)
                    .collect();
                let structural = cycle.iter().any(|(_, (_, derived))| *derived);
                if structural && self.declarations[current.class].name == "Default" {
                    return Err(Diagnostic::of(
                        DiagnosticKind::DefaultDeriveRecursive,
                        "derived Default follows a recursive first case; implement a terminating Default manually",
                        current.span,
                    ));
                }
                if structural && cycle.iter().all(|((class, _), _)| *class == current.class) {
                    continue;
                }
                return Err(Diagnostic::of(
                    DiagnosticKind::InstanceResolutionCycle,
                    "instance constraint resolution forms a cycle",
                    current.span,
                ));
            }
            let derived = self
                .matching_instance(current.class, &current.ty, types)
                .is_some_and(|(instance, _)| instance.derived);
            active.insert(key, (depth, derived));
            // A26: an anonymous union asks for the instance of each member, up to
            // `anonymous_union::MAX_MEMBERS` of them for each class, so a wide union would use
            // the budget before any part of a member is resolved. The obligations for the
            // members, and those of their superclasses for the same members, are not counted.
            // Their number stays bounded: a member is never an anonymous union, so each of them
            // is asked for by an obligation of a union, which is counted and has at most that
            // many members.
            budget.work += usize::from(part != Part::Member);
            budget.inside += usize::from(part == Part::Inside);
            if depth >= 64 || budget.work > MAX_CONSTRAINTS {
                let limit = Diagnostic::of(
                    DiagnosticKind::InstanceResolutionLimit,
                    "instance constraint resolution exceeds depth 64 or 128 obligations",
                    current.span,
                );
                // The help names anonymous unions only when most of the counted obligations
                // come from inside their members, so that fewer distinct types there would help.
                return Err(if depth < 64 && 2 * budget.inside > budget.work {
                    limit.with_help(
                        "an anonymous union needs the instance of each member, and every distinct type inside the members is one obligation for each class (Ord also needs Eq); use fewer distinct types, or wrap a part in a record with a hand-written instance, which is one obligation",
                    )
                } else {
                    limit
                });
            }
            bounded_type(&current.ty, current.span)?;
            pending.push((current.clone(), depth, true, part));
            let class = &self.declarations[current.class];
            // F15: `Monoid<T>` is checked here, before its instance is matched, because a found instance
            // (`Monoids.Sum<f64>`) goes on to its context and never reaches `validate_instance`. A type with
            // variables is rejected when a float is already in it (`Wrapped<'a> { value: f64, .. }`); one whose
            // floats can only come from its variables is checked again where a specialization resolves the
            // method (`Specializer::lower`).
            if class.name == MONOID_CLASS {
                if current.ty.holds_float(types) {
                    return Err(monoid_float(&current.ty, types, current.span));
                }
                if let Some(diag) = monoid_inexact_product(&current.ty, types, current.span) {
                    return Err(diag);
                }
            }
            let substitutions = BTreeMap::from([(class.variable.clone(), current.ty.clone())]);
            for superclass in &class.superclasses {
                // `Ord<member>` needs `Eq<member>`, which `Eq` of the union asks for as well.
                pending.push((
                    Constraint {
                        class: superclass.class,
                        ty: substitute(&superclass.ty, &substitutions),
                        span: current.span,
                    },
                    depth + 1,
                    false,
                    part,
                ));
            }
            if self.structural(current.class, &current.ty) {
                let union = self.anonymous_union(&current.ty);
                if union && !variables(&current.ty).is_empty() {
                    // A26: an anonymous union with type variables gives the obligations of its
                    // members only when all of them can be met; otherwise the constraint stays
                    // whole for the types that the variables take, as one without an instance
                    // does, and is checked where they are known (the caller, the instance).
                    // Either way it costs this resolution one obligation, as before A26: the
                    // outermost union gets the rest of the budget for its members and gives it
                    // back, and the unions inside its members share that part. A union inside
                    // the members that stays whole keeps the outermost one whole, so that
                    // resolving the result again gives the same result. The members of the
                    // outermost union, and of the unions inside them, share one resolution, which
                    // is kept only when they all hold.
                    let saved = *budget;
                    budget.settling = true;
                    if saved.settling {
                        self.settle(&current, depth, &active, budget, resolution, types)?;
                        continue;
                    }
                    let mut members = Resolution::default();
                    match self.settle(&current, depth, &active, budget, &mut members, types) {
                        Ok(()) => {
                            for constraint in members.residual {
                                resolution.keep(constraint);
                            }
                        }
                        Err(_) => resolution.keep(current.clone()),
                    }
                    *budget = saved;
                    continue;
                }
                // A26: an anonymous union decodes only when the JSON value selects one member.
                if union
                    && class.name == "Decode"
                    && overlap.is_none()
                    && let Err(message) = self.decode_members(&current.ty, types)
                {
                    overlap = Some(Diagnostic::of(
                        DiagnosticKind::AnonymousUnionDecodeOverlap,
                        message,
                        current.span,
                    ));
                }
                let below = if union { Part::Member } else { part.below() };
                pending.extend(structural_elements(&current.ty).iter().map(|ty| {
                    (
                        Constraint {
                            class: current.class,
                            ty: ty.clone(),
                            span: current.span,
                        },
                        depth + 1,
                        false,
                        below,
                    )
                }));
                continue;
            }
            if self.intrinsic(current.class, &current.ty, types) {
                continue;
            }
            if let Some((instance, substitutions)) =
                self.matching_instance(current.class, &current.ty, types)
            {
                pending.extend(instance.constraints.iter().map(|obligation| {
                    (
                        Constraint {
                            class: obligation.class,
                            ty: substitute(&obligation.ty, &substitutions),
                            span: current.span,
                        },
                        depth + 1,
                        false,
                        part.below(),
                    )
                }));
            } else if !variables(&current.ty).is_empty() {
                resolution.keep(current);
            } else {
                self.validate_instance(&current, types)?;
            }
        }
        overlap.map_or(Ok(()), Err)
    }

    /// Resolves the members of `union`, an anonymous union with type variables, in one shared
    /// `resolution`, which then holds the obligations that stay for them when every member meets
    /// its constraint (A26); the first error when one does not, or when the members of
    /// `Decode<union>` do not read disjoint kinds of JSON values. A member whose instance is
    /// missing only for these variables may still meet it for the types that they take, and the
    /// kinds of a member with no instance yet are not known, so the caller keeps the constraint
    /// of the union whole: where the variables are known, it is resolved again, and any error is
    /// reported there.
    fn settle(
        &self,
        union: &Constraint,
        depth: usize,
        active: &BTreeMap<(usize, Type), (usize, bool)>,
        budget: &mut Budget,
        resolution: &mut Resolution,
        types: &TypeContext<'_>,
    ) -> Result<(), Diagnostic> {
        if self.declarations[union.class].name == "Decode" {
            match self.decode_members(&union.ty, types) {
                Ok(Some(_)) => {}
                Ok(None) => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::NoInstance,
                        no_instance("Decode", &union.ty, types),
                        union.span,
                    ));
                }
                Err(message) => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::AnonymousUnionDecodeOverlap,
                        message,
                        union.span,
                    ));
                }
            }
        }
        for member in structural_elements(&union.ty) {
            let member = Constraint {
                class: union.class,
                ty: member.clone(),
                span: union.span,
            };
            self.reduce(
                &member,
                (depth + 1, Part::Member),
                active,
                budget,
                resolution,
                types,
            )?;
        }
        Ok(())
    }

    fn entails(
        &self,
        context: &[Constraint],
        required: &Constraint,
        types: &TypeContext<'_>,
    ) -> Result<bool, Diagnostic> {
        for constraint in context {
            for available in self.normalize(constraint, types)? {
                if available.class == required.class && available.ty == required.ty {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn method(
        &self,
        expression: &Expr,
        module: &str,
        names: &Names,
        is_local: impl Fn(&str) -> bool,
    ) -> Result<Option<(usize, usize)>, Diagnostic> {
        let ExprKind::Field(value, method) = &expression.kind else {
            return Ok(None);
        };
        let Some((mut class_name, root)) = expression_path(value) else {
            return Ok(None);
        };
        if is_local(&root.text) {
            return Ok(None);
        }
        if root.provenance == Provenance::Generated && class_name.starts_with("$class.") {
            class_name = class_name["$class.".len()..].to_owned();
        }
        let Some(class) = self.find(names, module, &class_name, value.span)? else {
            return Ok(None);
        };
        let index = self.declarations[class]
            .methods
            .iter()
            .position(|candidate| candidate.name == method.text)
            .ok_or_else(|| {
                Diagnostic::of(
                    DiagnosticKind::ClassHasNoMethod,
                    format!("type class '{class_name}' has no method '{}'", method.text),
                    method.span,
                )
            })?;
        if self.declarations[class].builtin && self.declarations[class].name == "Drop" {
            return Err(Diagnostic::of(
                DiagnosticKind::ExplicitDropCall,
                "'Drop.drop' runs automatically when a value is dropped; let the value go out of scope or pass it to a function that consumes it",
                method.span,
            ));
        }
        Ok(Some((class, index)))
    }

    fn call_method<'a>(&self, expression: &'a TypedExpr) -> Option<(usize, usize, &'a Type)> {
        Some(match &expression.kind {
            TypedExprKind::Method(class, method, ty) => (*class, *method, ty),
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::ToString =>
            {
                (self.names["Display"], 0, &instance.types[0])
            }
            TypedExprKind::Binary(operator, left, _)
                if !matches!(operator, BinaryOp::And | BinaryOp::Or | BinaryOp::Pipe) =>
            {
                let (class, method) = self.operation(Operation::Binary(*operator));
                (class, method, &left.ty)
            }
            TypedExprKind::Unary(operator, operand) if *operator != UnaryOp::Not => {
                let (class, method) = self.operation(Operation::Unary(*operator));
                (class, method, &operand.ty)
            }
            _ => return None,
        })
    }

    pub(super) fn recursion_targets(
        &self,
        expression: &TypedExpr,
        types: &TypeContext<'_>,
        caller: usize,
    ) -> Vec<usize> {
        let Some((class, method, ty)) = self.call_method(expression) else {
            return Vec::new();
        };
        if let Some((function, _)) = self.resolved_method(class, method, ty, types) {
            return vec![function];
        }
        let mut targets: BTreeSet<_> = self.declarations[class].methods[method]
            .default
            .into_iter()
            .collect();
        let descending = self.instances.iter().any(|instance| {
            if instance.class != class
                || instance.head == *ty
                || !instance
                    .methods
                    .iter()
                    .any(|(function, _)| *function == caller)
            {
                return false;
            }
            let mut contains = false;
            map_type(&instance.head, &mut |part| {
                contains |= part == ty;
                part.clone()
            });
            contains
        });
        if !variables(ty).is_empty() && !descending {
            targets.extend(
                self.instances
                    .iter()
                    .filter(|instance| instance.class == class)
                    .map(|instance| instance.methods[method].0),
            );
        }
        targets.into_iter().collect()
    }

    /// Whether the instance of `class` for `ty` is the built-in one that the instances of the parts
    /// of `ty` make: the elements of an array, a list or a tuple, the members of an anonymous union
    /// (A26). `structural_elements` gives those parts.
    fn structural(&self, class: usize, ty: &Type) -> bool {
        match self.declarations[class].name.as_str() {
            "Default" => matches!(ty, Type::Tuple(_)),
            "Eq" | "Ord" | "Hash" | "Display" => {
                matches!(ty, Type::Array(_) | Type::List(_) | Type::Tuple(_))
                    || self.anonymous_union(ty)
            }
            // A26 Phase 2: the JSON of the payload, without a tag. `normalize` gives `Decode` only
            // to a union whose members read disjoint kinds of JSON values (`decode_members`).
            "Encode" | "Decode" => self.anonymous_union(ty),
            _ => false,
        }
    }

    /// Whether `ty` is an anonymous union `(A | B)` (A24).
    fn anonymous_union(&self, ty: &Type) -> bool {
        matches!(ty, Type::Union(id, _) if self.anonymous.contains(id))
    }

    /// The kinds of JSON values that the `Decode` instance of `member`, a member of an anonymous
    /// union, reads (A26, D7). The head of the type decides, so type arguments do not change the
    /// answer: the types that std gives an instance of one shape, and a record whose instance is
    /// derived, which reads an object. Any other type with an instance could read several kinds.
    fn decode_kinds(&self, member: &Type, types: &TypeContext<'_>) -> anonymous_union::JsonKinds {
        use anonymous_union::{JsonKind::*, JsonKinds};
        match member {
            Type::Bool => return JsonKinds::Fixed(&[Boolean]),
            Type::Integer(..) | Type::Binary(_) | Type::Decimal(_) | Type::FixedPoint(..) => {
                return JsonKinds::Fixed(&[Number]);
            }
            Type::Rational(_) => return JsonKinds::Fixed(&[Text, Number]),
            Type::String | Type::Utf8String => return JsonKinds::Fixed(&[Text]),
            Type::Array(_) | Type::List(_) | Type::Vec(_) => return JsonKinds::Fixed(&[Array]),
            Type::Tuple(elements) if (2..=4).contains(&elements.len()) => {
                return JsonKinds::Fixed(&[Array]);
            }
            Type::Record(id, _) if types.records[*id].origin == ModuleOrigin::Std => {
                match types.records[*id].name.as_str() {
                    // A map whose keys are not JSON strings is an array of `[key, value]` arrays.
                    "Map.Map" | "HashMap.HashMap" => return JsonKinds::Fixed(&[Object, Array]),
                    "Set.Set" | "HashSet.HashSet" => return JsonKinds::Fixed(&[Array]),
                    _ => {}
                }
            }
            _ => {}
        }
        match self.matching_instance(self.names["Decode"], member, types) {
            // A member with type variables may still meet its constraint for the types that they
            // take: `Classes::settle` keeps the constraint of the union for them.
            None => JsonKinds::Missing,
            // The context of the instance is the business of the member's own constraint.
            Some((instance, _)) if instance.derived && matches!(member, Type::Record(..)) => {
                JsonKinds::Fixed(&[Object])
            }
            Some(_) => JsonKinds::Open,
        }
    }

    /// The JSON kinds of each member of the anonymous union `ty` when `Decode<ty>` exists: the
    /// kinds are pairwise disjoint, so the kind of a JSON value selects one member (D5, D7).
    /// `Ok(None)` when a member has no `Decode` instance, which the member's own constraint
    /// reports; `Err` with the message of `anonymous_union_decode_overlap` when two members read
    /// the same kind or a member is not limited to kinds of its own. No member is a default.
    /// `Classes::reduce` reports that message only after every other obligation of its resolution
    /// holds (the members' own constraints among them), and
    /// keeps the constraint of a union with type variables whole until they are known
    /// (`Classes::settle`); `Specializer::union_codec` reads the kinds again for the body.
    fn decode_members(
        &self,
        ty: &Type,
        types: &TypeContext<'_>,
    ) -> Result<Option<Vec<&'static [anonymous_union::JsonKind]>>, String> {
        let members = structural_elements(ty);
        let kinds: Vec<_> = members
            .iter()
            .map(|member| self.decode_kinds(member, types))
            .collect();
        if kinds.contains(&anonymous_union::JsonKinds::Missing) {
            return Ok(None);
        }
        let advice = "so the JSON value does not select one member; decode Json.Value and match on it, or use a union with named cases";
        let mut fixed = Vec::with_capacity(members.len());
        for (member, kinds) in members.iter().zip(&kinds) {
            let reason = match kinds {
                anonymous_union::JsonKinds::Fixed(kinds) => {
                    fixed.push(*kinds);
                    continue;
                }
                anonymous_union::JsonKinds::Missing => return Ok(None),
                anonymous_union::JsonKinds::Open => {
                    "is not limited to one kind of JSON value (a Maybe, a union with named cases, Json.Value, or a type with a hand-written Decode can read several)"
                }
            };
            return Err(format!(
                "no Decode instance for {}: the member {} {reason}, {advice}",
                ty.display(types),
                member.display(types)
            ));
        }
        for (later, kinds) in fixed.iter().enumerate() {
            for kind in *kinds {
                if let Some(earlier) = fixed[..later].iter().position(|kinds| kinds.contains(kind))
                {
                    return Err(format!(
                        "no Decode instance for {}: the members {} and {} both read {}, {advice}",
                        ty.display(types),
                        members[earlier].display(types),
                        members[later].display(types),
                        kind.phrase()
                    ));
                }
            }
        }
        Ok(Some(fixed))
    }

    fn intrinsic(&self, class: usize, ty: &Type, types: &TypeContext<'_>) -> bool {
        if ty.contains_error() {
            return true;
        }
        if !self.declarations[class].builtin {
            return false;
        }
        if let Type::Simd(vector) = ty {
            use crate::simd::SimdKind;
            return match self.declarations[class].name.as_str() {
                "SimdVector" | "Copy" | "Capture" | "Send" | "Sync" => true,
                "SimdNumeric" | "Add" | "Sub" | "Mul" => vector.kind != SimdKind::Mask,
                "SimdMask" => vector.kind == SimdKind::Mask,
                "Div" => vector.kind == SimdKind::Float,
                "Bits" => vector.kind != SimdKind::Float,
                "Neg" => matches!(vector.kind, SimdKind::Float | SimdKind::Signed),
                _ => false,
            };
        }
        match self.declarations[class].name.as_str() {
            "Copy" => ty.is_copy(types),
            "Capture" => ty.can_capture(types),
            "Send" => ty.can_send(types),
            "Sync" => ty.can_sync(types),
            name => builtin_instance_by_type(name, ty).unwrap_or(false),
        }
    }

    pub(super) fn validate(
        &self,
        constraint: &Constraint,
        types: &TypeContext<'_>,
    ) -> Result<(), Diagnostic> {
        self.normalize(constraint, types).map(|_| ())
    }

    /// A40: whether `ty` (typically `ref T` with a known referent head) has any direct built-in,
    /// structural, or declared `instance` candidate for `class` without stripping its outer reference.
    pub(super) fn has_direct_candidate(
        &self,
        class: usize,
        ty: &Type,
        types: &TypeContext<'_>,
    ) -> bool {
        if self.intrinsic(class, ty, types) || self.structural(class, ty) {
            return true;
        }
        if matches!(
            self.declarations[class].name.as_str(),
            "Copy" | "Capture" | "Send" | "Sync"
        ) {
            let optimistic = map_type(ty, &mut |part| {
                if is_unknown(part) {
                    Type::I64
                } else {
                    part.clone()
                }
            });
            if self.intrinsic(class, &optimistic, types) {
                return true;
            }
        }
        let mut inf = Inference::quiet();
        let mut ty_vars = BTreeMap::new();
        let mut infer_vars = BTreeMap::new();
        let open_ty = map_type(ty, &mut |part| match part {
            Type::Variable(name) => ty_vars
                .entry(name.clone())
                .or_insert_with(|| inf.fresh())
                .clone(),
            Type::Infer(id) => infer_vars.entry(*id).or_insert_with(|| inf.fresh()).clone(),
            _ => part.clone(),
        });
        let has_matching = self.instances.iter().any(|inst| {
            if inst.class != class {
                return false;
            }
            let subs: BTreeMap<String, Type> = inst
                .variables
                .iter()
                .map(|name| (name.clone(), inf.fresh()))
                .collect();
            let head = substitute(&inst.head, &subs);
            inf.unifies(&open_ty, &head, types, |_| true)
        });
        if !has_matching {
            return false;
        }
        let mut has_unknown = false;
        map_type(ty, &mut |part| {
            if is_unknown(part) {
                has_unknown = true;
            }
            part.clone()
        });
        has_unknown
            || self
                .validate(
                    &Constraint {
                        class,
                        ty: ty.clone(),
                        span: Span::default(),
                    },
                    types,
                )
                .is_ok()
    }

    fn validate_instance(
        &self,
        constraint: &Constraint,
        types: &TypeContext<'_>,
    ) -> Result<(), Diagnostic> {
        if constraint.ty.contains_error() {
            return Ok(());
        }
        bounded_type(&constraint.ty, constraint.span)?;
        if !variables(&constraint.ty).is_empty() {
            return Ok(());
        }
        require_concrete(&constraint.ty, constraint.span)?;
        if self.intrinsic(constraint.class, &constraint.ty, types)
            || self
                .matching_instance(constraint.class, &constraint.ty, types)
                .is_some()
        {
            Ok(())
        } else {
            let class = self.declarations[constraint.class].name.as_str();
            if matches!(class, "Capture" | "Send") && constraint.ty.holds_rc(types) {
                return Err(if class == "Capture" {
                    Diagnostic::of(
                        DiagnosticKind::CaptureRcInFunctionValue,
                        format!(
                            "cannot capture {} in a function value; function values may move to other tzroutines or threads, and Rc counts its owners without atomic operations; capture an Arc, or pass the Rc as an argument",
                            constraint.ty.display(types)
                        ),
                        constraint.span,
                    )
                } else {
                    Diagnostic::of(
                        DiagnosticKind::TaskRequiresSend,
                        format!(
                            "values that move to another tzroutine or thread must be Send; {} holds an Rc or Rc.Weak, whose counts are not atomic; share values across tzroutines with Arc",
                            constraint.ty.display(types)
                        ),
                        constraint.span,
                    )
                });
            }
            if matches!(class, "Capture" | "Send") && constraint.ty.holds_unsync_arc(types) {
                let ty = constraint.ty.display(types);
                let reason = if constraint.ty.holds_host_state(types) {
                    format!(
                        "{ty} shares an extern handle, a dyn value that is not Copy, or an Owned.Function through an Arc, and several tzroutines could then use it at once"
                    )
                } else {
                    format!(
                        "{ty} shares a tzroutine body, an exclusive reference, a lazy sequence or a GPU handle through an Arc, and several tzroutines could then use it at once"
                    )
                };
                return Err(if class == "Capture" {
                    Diagnostic::of(
                        DiagnosticKind::CaptureUnsendableInFunctionValue,
                        format!(
                            "cannot capture {ty} in a function value; function values may move to other tzroutines or threads, and {reason}; pass it as an argument"
                        ),
                        constraint.span,
                    )
                } else {
                    Diagnostic::of(
                        DiagnosticKind::TaskRequiresSend,
                        format!(
                            "values that move to another tzroutine or thread must be Send; {reason}; give the value to one tzroutine instead"
                        ),
                        constraint.span,
                    )
                });
            }
            if matches!(class, "Capture" | "Send") && constraint.ty.holds_local_handle(types) {
                return Err(if class == "Capture" {
                    Diagnostic::of(
                        DiagnosticKind::CaptureUnsendableInFunctionValue,
                        format!(
                            "cannot capture {} in a function value; function values may move to other tzroutines or threads, and a thread-bound extern handle ('extern type local') must stay on its OS thread; pass it as an argument",
                            constraint.ty.display(types)
                        ),
                        constraint.span,
                    )
                } else {
                    Diagnostic::of(
                        DiagnosticKind::TaskRequiresSend,
                        format!(
                            "values that move to another tzroutine or thread must be Send; {} holds a thread-bound extern handle ('extern type local'), which must stay on the OS thread that received it; use it there, or do the work inside 'Routine.with_locked_thread'; {}",
                            constraint.ty.display(types),
                            crate::check::pinned_rules::MAIN_THREAD_ADVICE
                        ),
                        constraint.span,
                    )
                });
            }
            if matches!(class, "Capture" | "Send") && constraint.ty.holds_thread_bound(types) {
                return Err(if class == "Capture" {
                    Diagnostic::of(
                        DiagnosticKind::CaptureUnsendableInFunctionValue,
                        format!(
                            "cannot capture {} in a function value; function values may move to other tzroutines or threads, and the value is bound to the thread that created it",
                            constraint.ty.display(types)
                        ),
                        constraint.span,
                    )
                } else {
                    Diagnostic::of(
                        DiagnosticKind::TaskRequiresSend,
                        format!(
                            "values that move to another tzroutine or thread must be Send; {} is bound to the thread that created it",
                            constraint.ty.display(types)
                        ),
                        constraint.span,
                    )
                });
            }
            if class == "Capture" && constraint.ty.holds_cell(types) {
                return Err(Diagnostic::of(
                    DiagnosticKind::CaptureSyncPrimitiveInFunctionValue,
                    format!(
                        "cannot capture {} in a function value; a function value may be copied, and a copy of an Atomic or Mutex would be a separate cell; capture a borrow of it, share it through an Arc, or pass it as an argument",
                        constraint.ty.display(types)
                    ),
                    constraint.span,
                ));
            }
            if class == "Capture" && constraint.ty.holds_objc_weak(types) {
                return Err(Diagnostic::of(
                    DiagnosticKind::CaptureExclusiveInReusableFunction,
                    format!(
                        "cannot capture {} in a reusable function; an ObjC.Weak owns the box of its weak reference, which its drop frees, and a copy of the function value would free it twice; pass it as an argument, or move it into a tzroutine body, which runs once",
                        constraint.ty.display(types)
                    ),
                    constraint.span,
                ));
            }
            if class == "Capture" && constraint.ty.holds_objc_block(types) {
                return Err(Diagnostic::of(
                    DiagnosticKind::CaptureExclusiveInReusableFunction,
                    format!(
                        "cannot capture {} in a reusable function; an ObjC.Block owns a heap Block reference released on drop, and a copy of the function value would release it twice; pass it as an argument, copy it with ObjC.copy_block, or move it into an Owned.function or tzroutine body",
                        constraint.ty.display(types)
                    ),
                    constraint.span,
                ));
            }
            if class == "Sync" {
                return Err(Diagnostic::of(
                    DiagnosticKind::TaskRequiresSync,
                    format!(
                        "tzroutines and threads can share only Sync values; {} is not Sync (an Rc, an extern handle, a dyn value that is not Copy, an Owned.Function, a tzroutine body, an exclusive reference, a lazy sequence or a GPU handle cannot be shared between them); move the value into one tzroutine, or share an Arc of a Sync value",
                        constraint.ty.display(types)
                    ),
                    constraint.span,
                ));
            }
            if class == "AtomicValue" {
                return Err(Diagnostic::of(
                    DiagnosticKind::AtomicElementType,
                    format!(
                        "atomic values must be i8, i16, i32, i64, i8u, i16u, i32u, i64u or bool; use Mutex for {}",
                        constraint.ty.display(types)
                    ),
                    constraint.span,
                ));
            }
            if self.declarations[constraint.class].name == "Capture" {
                return Err(Diagnostic::of(
                    DiagnosticKind::CaptureExclusiveInReusableFunction,
                    format!(
                        "cannot capture {} in a reusable function; fully apply exclusive borrows, or move the value into a tzroutine body, which runs once",
                        constraint.ty.display(types)
                    ),
                    constraint.span,
                ));
            }
            if self.declarations[constraint.class].name == "Send" {
                return Err(Diagnostic::of(
                    DiagnosticKind::TaskRequiresOwnedValue,
                    format!(
                        "values that move to another tzroutine or thread must be owned; {} contains a reference",
                        constraint.ty.display(types)
                    ),
                    constraint.span,
                ));
            }
            Err(Diagnostic::of(
                DiagnosticKind::NoInstance,
                no_instance(
                    &self.declarations[constraint.class].name,
                    &constraint.ty,
                    types,
                ),
                constraint.span,
            ))
        }
    }

    fn operation(&self, operation: Operation) -> (usize, usize) {
        let name = match operation {
            Operation::Binary(operator) => binary_class(operator),
            Operation::Unary(UnaryOp::Negate) => "Neg",
            Operation::Unary(UnaryOp::BitNot) => "Bits",
            Operation::Unary(UnaryOp::Not) => unreachable!(),
            Operation::Unary(UnaryOp::Plus) => unreachable!("unary plus is checked to its operand"),
            Operation::Builtin(Builtin::Display) => "Display",
            Operation::Builtin(Builtin::Parse) => "Parse",
            Operation::Builtin(Builtin::Default) => "Default",
            Operation::Builtin(Builtin::Hash) => "Hash",
            Operation::Builtin(_) => unreachable!("class operations have registered builtins"),
        };
        let class = self.names[name];
        let method = self.declarations[class].methods.iter().position(|method| matches!((method.operation, operation),
            (Some(Operation::Binary(a)), Operation::Binary(b)) if a == b)
            || matches!((method.operation, operation), (Some(Operation::Unary(a)), Operation::Unary(b)) if a == b)
            || matches!((method.operation, operation), (Some(Operation::Builtin(a)), Operation::Builtin(b)) if a == b)).unwrap();
        (class, method)
    }
}

/// The kind and identity of the outermost constructor of an instance head.
type HeadKey = (u8, usize);

/// The outermost constructor of an instance head when the head can only unify with heads of the
/// same constructor, or `None` for a variable or a higher-kinded head that may unify with any.
fn head_constructor(ty: &Type) -> Option<HeadKey> {
    Some(match ty {
        Type::Integer(bits, signed) => (0, usize::from(*bits) << 1 | usize::from(*signed)),
        Type::Binary(bits) => (1, usize::from(*bits)),
        Type::Decimal(bits) => (2, usize::from(*bits)),
        Type::Bool => (3, 0),
        Type::Unit => (4, 0),
        Type::Char => (5, 0),
        Type::Utf8Char => (6, 0),
        Type::String => (7, 0),
        Type::Utf8String => (8, 0),
        Type::Record(id, _) => (9, *id),
        Type::Union(id, _) => (10, *id),
        Type::Array(_) => (11, 0),
        Type::List(_) => (12, 0),
        Type::Vec(_) => (13, 0),
        Type::Tuple(elements) => (14, elements.len()),
        Type::Once(_) => (15, 0),
        Type::FnPtr(_) => (16, 0),
        Type::FixedPoint(bits, _) => (17, usize::from(*bits)),
        Type::Rational(bits) => (18, usize::from(*bits)),
        _ => return None,
    })
}

/// A `Drop` instance covers every instantiation of a record or union declared in user code, so
/// whether a type runs a user drop never depends on its type arguments (B07 D1). A std module may
/// also implement `Drop` for the records and unions that it declares itself, which is how
/// `DataChannel.Sender` closes its channel (F10); a program cannot add one to a std type.
fn validate_drop_instance(
    head: &Type,
    constrained: bool,
    types: &TypeContext<'_>,
    instance_module: &str,
    instance_origin: ModuleOrigin,
    span: Span,
) -> Result<(), Diagnostic> {
    let (origin, name, arguments) = match head {
        Type::Record(id, arguments) => {
            let record = &types.records[*id];
            (record.origin, record.name.as_str(), arguments.as_ref())
        }
        Type::Union(id, arguments) => {
            let union = &types.unions[*id];
            (union.origin, union.name.as_str(), arguments.as_ref())
        }
        _ => (ModuleOrigin::Std, "", [].as_slice()),
    };
    let own_std_type = instance_origin == ModuleOrigin::Std
        && origin == ModuleOrigin::Std
        && name
            .strip_prefix(instance_module)
            .is_some_and(|rest| rest.starts_with('.'));
    if origin != ModuleOrigin::User && !own_std_type {
        return Err(Diagnostic::of(
            DiagnosticKind::DropInstanceTarget,
            "only records and unions declared in this program can implement Drop",
            span,
        ));
    }
    let variables: BTreeSet<_> = arguments
        .iter()
        .filter_map(|argument| match argument {
            Type::Variable(name) => Some(name),
            _ => None,
        })
        .collect();
    if variables.len() != arguments.len() {
        return Err(Diagnostic::of(
            DiagnosticKind::DropInstanceGeneric,
            "a Drop instance must cover every instantiation; write every type parameter as a distinct type variable",
            span,
        ));
    }
    if constrained {
        return Err(Diagnostic::of(
            DiagnosticKind::DropInstanceConstraint,
            "Drop instances cannot have constraints; drop must work for every instantiation",
            span,
        ));
    }
    Ok(())
}

/// Interpolation holes hand only records and unions to `Format` (D07 D12), so an instance for any
/// other type, or for a std record or union, could never be reached from a hole and would only
/// look as if it worked. Any instantiation of a user type may have its own instance.
fn validate_format_instance(
    head: &Type,
    types: &TypeContext<'_>,
    span: Span,
) -> Result<(), Diagnostic> {
    let origin = match head {
        Type::Record(id, _) => Some(types.records[*id].origin),
        Type::Union(id, _) => Some(types.unions[*id].origin),
        _ => None,
    };
    if origin == Some(ModuleOrigin::User) {
        Ok(())
    } else {
        Err(Diagnostic::of(
            DiagnosticKind::FormatInstanceTarget,
            "only records and unions declared in this program can implement Format",
            span,
        ))
    }
}

pub(super) fn assign_class_info(name: &str) -> Option<(BinaryOp, &'static str)> {
    match name {
        "AddAssign" => Some((BinaryOp::Add, "add_assign")),
        "SubAssign" => Some((BinaryOp::Subtract, "sub_assign")),
        "MulAssign" => Some((BinaryOp::Multiply, "mul_assign")),
        "DivAssign" => Some((BinaryOp::Divide, "div_assign")),
        "RemAssign" => Some((BinaryOp::Remainder, "rem_assign")),
        _ => None,
    }
}

pub(super) fn assign_op_class(op: BinaryOp) -> Option<&'static str> {
    match op {
        BinaryOp::Add => Some("AddAssign"),
        BinaryOp::Subtract => Some("SubAssign"),
        BinaryOp::Multiply => Some("MulAssign"),
        BinaryOp::Divide => Some("DivAssign"),
        BinaryOp::Remainder => Some("RemAssign"),
        _ => None,
    }
}

/// A37 (D4): header argument indices that participate in dispatch and the orphan rule, shared
/// across `Index`/`IndexMut`, 1-argument arithmetic, and NC19/NC20 classes.
pub(super) fn dispatch_positions(class_name: &str, arity: usize) -> &'static [usize] {
    match (class_name, arity) {
        ("Index" | "IndexMut", 3) => &[0, 1],
        ("Add" | "Sub" | "Mul" | "Div" | "Rem" | "Pow", 3) => &[0, 1],
        ("AddAssign" | "SubAssign" | "MulAssign" | "DivAssign" | "RemAssign", 2) => &[0, 1],
        ("Neg", 2) => &[0],
        ("Add" | "Sub" | "Mul" | "Div" | "Rem" | "Pow" | "Neg", 1) => &[0],
        _ => &[],
    }
}

fn is_program_type(ty: &Type, types: &TypeContext<'_>, names: &Names) -> bool {
    match ty {
        Type::Record(id, _) => types.records[*id].origin == ModuleOrigin::User,
        Type::Union(id, _) => {
            !names.is_anonymous_union(*id) && types.unions[*id].origin == ModuleOrigin::User
        }
        Type::Handle(qualified, _) => names.handle_origin(qualified) == ModuleOrigin::User,
        _ => false,
    }
}

fn validate_orphan_instance(
    class_name: &str,
    header: &[Type],
    types: &TypeContext<'_>,
    names: &Names,
    instance_origin: ModuleOrigin,
    span: Span,
) -> Result<(), Diagnostic> {
    if instance_origin == ModuleOrigin::Std {
        return Ok(());
    }
    let positions = dispatch_positions(class_name, header.len());
    if positions.is_empty()
        || positions
            .iter()
            .any(|&index| is_program_type(&header[index], types, names))
    {
        return Ok(());
    }
    let args: Vec<String> = header.iter().map(|ty| ty.display_with(names)).collect();
    let header_text = format!("{class_name}<{}>", args.join(", "));
    let message = if matches!(class_name, "Index" | "IndexMut") {
        format!("{header_text} needs a type declared in this program as its self or key type")
    } else if assign_class_info(class_name).is_some() {
        format!(
            "{header_text} needs a type declared in this program as its target or right-hand type"
        )
    } else if header.len() == 3 {
        format!(
            "{header_text} needs a type declared in this program as its left or right operand type"
        )
    } else {
        format!("{header_text} needs a type declared in this program as its operand type")
    };
    Err(Diagnostic::of(DiagnosticKind::OrphanInstance, message, span).with_help(
        "types from the standard library and built-in types such as tuples, arrays and references belong to the language; wrap the value in a record declared in this program, or call a function of the type's module",
    ))
}

#[allow(clippy::too_many_arguments)]
fn overlapping_instance_diagnostic(
    class_name: &str,
    previous_args: &[Type],
    previous_origin: ModuleOrigin,
    previous_span: Span,
    current_args: &[Type],
    current_origin: ModuleOrigin,
    current_span: Span,
    types: &TypeContext<'_>,
) -> Diagnostic {
    let format_args = |args: &[Type]| {
        args.iter()
            .map(|ty| ty.display(types))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match (previous_origin, current_origin) {
        (ModuleOrigin::User, ModuleOrigin::Std) => Diagnostic::of(
            DiagnosticKind::OverlappingInstance,
            format!(
                "overlapping instance for {class_name}<{}>",
                format_args(previous_args)
            ),
            previous_span,
        )
        .related(
            crate::diagnostic::RelatedRole::DeclaredHere,
            "standard library instance declared here",
            current_span,
        ),
        (ModuleOrigin::Std, ModuleOrigin::User) => Diagnostic::of(
            DiagnosticKind::OverlappingInstance,
            format!(
                "overlapping instance for {class_name}<{}>",
                format_args(current_args)
            ),
            current_span,
        )
        .related(
            crate::diagnostic::RelatedRole::DeclaredHere,
            "standard library instance declared here",
            previous_span,
        ),
        _ => Diagnostic::of(
            DiagnosticKind::OverlappingInstance,
            format!(
                "overlapping instance for {class_name}<{}>",
                format_args(current_args)
            ),
            current_span,
        ),
    }
}

fn type_has_single_region(ty: &Type, types: &TypeContext<'_>) -> bool {
    match ty {
        Type::Record(id, _) => types.records[*id].region_count == 1,
        _ => false,
    }
}

fn output_needs_region(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(ty, Type::Reference(_, false)) || type_has_single_region(ty, types)
}

#[allow(clippy::too_many_arguments)]
fn operator_instance_function(
    left_ty: &Type,
    right_ty: Option<&Type>,
    output_ty: &Type,
    definition: &Definition,
    name: String,
    constraints: Vec<ConstraintExpr>,
    types: &TypeContext<'_>,
) -> Result<FunctionDecl, Diagnostic> {
    let expected_arity = if right_ty.is_some() { 2 } else { 1 };
    let pure = definition.pure;
    let definition = crate::parser::normalize_definition(definition.clone(), pure, expected_arity)?;
    if definition.parameters.len() != expected_arity {
        return Err(Diagnostic::of(
            DiagnosticKind::InstanceMethodParameterCount,
            format!(
                "method '{}' expects {} parameters",
                definition.name.text, expected_arity
            ),
            definition.name.span,
        ));
    }
    let make_ref_param = |(pname, pmut): &(Ident, bool), inner_ty: &Type| Parameter {
        name: pname.clone(),
        mutable: *pmut,
        ty: TypeExpr {
            span: pname.span,
            kind: TypeExprKind::Reference(
                Box::new(type_expression(inner_ty, types, pname.span)),
                false,
            ),
        },
        json: None,
    };
    let mut parameters = vec![make_ref_param(&definition.parameters[0], left_ty)];
    if let Some(r_ty) = right_ty {
        parameters.push(make_ref_param(&definition.parameters[1], r_ty));
    }
    Ok(FunctionDecl {
        doc: None,
        regions: Vec::new(),
        recursion: definition.recursion,
        name: Ident {
            text: name,
            span: definition.name.span,
            provenance: Provenance::Generated,
        },
        visibility: Visibility::Public,
        exported: false,
        constant: false,
        pure,
        parameters,
        result: type_expression(output_ty, types, definition.name.span),
        constraints,
        body: definition.body,
        contracts: Vec::new(),
    })
}

#[allow(clippy::too_many_arguments)]
fn index_borrow_mut_instance_function(
    self_ty: &Type,
    key_ty: &Type,
    output_ty: &Type,
    definition: &Definition,
    name: String,
    constraints: Vec<ConstraintExpr>,
    types: &TypeContext<'_>,
) -> Result<FunctionDecl, Diagnostic> {
    let pure = definition.pure;
    let definition = crate::parser::normalize_definition(definition.clone(), pure, 2)?;
    if definition.parameters.len() != 2 {
        return Err(Diagnostic::of(
            DiagnosticKind::InstanceMethodParameterCount,
            format!("method '{}' expects 2 parameters", definition.name.text),
            definition.name.span,
        ));
    }
    let span = definition.name.span;
    let region_ident = Ident {
        text: "r".into(),
        span,
        provenance: Provenance::Generated,
    };
    let with_region = |inner: TypeExpr, r: &Ident| TypeExpr {
        span: inner.span,
        kind: TypeExprKind::Regions(Box::new(inner), vec![r.clone()].into_boxed_slice()),
    };
    let self_has_region = type_has_single_region(self_ty, types);
    let needs_region = output_needs_region(output_ty, types) || self_has_region;
    let regions = if needs_region {
        vec![region_ident.clone()]
    } else {
        Vec::new()
    };

    let key_param = {
        let (pname, pmut) = &definition.parameters[0];
        let inner = type_expression(key_ty, types, pname.span);
        Parameter {
            name: pname.clone(),
            mutable: *pmut,
            ty: TypeExpr {
                span: pname.span,
                kind: TypeExprKind::Reference(Box::new(inner), false),
            },
            json: None,
        }
    };

    let (sname, smut) = &definition.parameters[1];
    let mut self_inner = type_expression(self_ty, types, sname.span);
    if self_has_region {
        self_inner = with_region(self_inner, &region_ident);
    }
    let mut self_param_ty = TypeExpr {
        span: sname.span,
        kind: TypeExprKind::Reference(Box::new(self_inner), true),
    };
    if needs_region {
        self_param_ty = with_region(self_param_ty, &region_ident);
    }
    let self_param = Parameter {
        name: sname.clone(),
        mutable: *smut,
        ty: self_param_ty,
        json: None,
    };
    let mut res_ty = type_expression(output_ty, types, span);
    if output_needs_region(output_ty, types) {
        res_ty = with_region(res_ty, &region_ident);
    }

    Ok(FunctionDecl {
        doc: None,
        regions,
        recursion: definition.recursion,
        name: Ident {
            text: name,
            span,
            provenance: Provenance::Generated,
        },
        visibility: Visibility::Public,
        exported: false,
        constant: false,
        pure,
        parameters: vec![key_param, self_param],
        result: res_ty,
        constraints,
        contracts: Default::default(),
        body: definition.body,
    })
}

fn assign_instance_function(
    target_ty: &Type,
    rhs_ty: &Type,
    definition: &Definition,
    name: String,
    constraints: Vec<ConstraintExpr>,
    types: &TypeContext<'_>,
) -> Result<FunctionDecl, Diagnostic> {
    let pure = definition.pure;
    let definition = crate::parser::normalize_definition(definition.clone(), pure, 2)?;
    if definition.parameters.len() != 2 {
        return Err(Diagnostic::of(
            DiagnosticKind::InstanceMethodParameterCount,
            format!("method '{}' expects 2 parameters", definition.name.text),
            definition.name.span,
        ));
    }
    let span = definition.name.span;
    let with_region = |inner: TypeExpr, r: &Ident| TypeExpr {
        span: inner.span,
        kind: TypeExprKind::Regions(Box::new(inner), vec![r.clone()].into_boxed_slice()),
    };
    let mut regions = Vec::new();
    let rhs_has_region = type_has_single_region(rhs_ty, types);
    let target_has_region = type_has_single_region(target_ty, types);

    let (rname, rmut) = &definition.parameters[0];
    let mut rhs_inner = type_expression(rhs_ty, types, rname.span);
    if rhs_has_region {
        let s_ident = Ident {
            text: "s".into(),
            span,
            provenance: Provenance::Generated,
        };
        rhs_inner = with_region(rhs_inner, &s_ident);
        regions.push(s_ident);
    }
    let rhs_param = Parameter {
        name: rname.clone(),
        mutable: *rmut,
        ty: TypeExpr {
            span: rname.span,
            kind: TypeExprKind::Reference(Box::new(rhs_inner), false),
        },
        json: None,
    };

    let (tname, tmut) = &definition.parameters[1];
    let mut target_inner = type_expression(target_ty, types, tname.span);
    if target_has_region {
        let r_ident = Ident {
            text: "r".into(),
            span,
            provenance: Provenance::Generated,
        };
        target_inner = with_region(target_inner, &r_ident);
        regions.push(r_ident);
    }
    let target_param = Parameter {
        name: tname.clone(),
        mutable: *tmut,
        ty: TypeExpr {
            span: tname.span,
            kind: TypeExprKind::Reference(Box::new(target_inner), true),
        },
        json: None,
    };

    Ok(FunctionDecl {
        doc: None,
        regions,
        recursion: definition.recursion,
        name: Ident {
            text: name,
            span,
            provenance: Provenance::Generated,
        },
        visibility: Visibility::Public,
        exported: false,
        constant: false,
        pure,
        parameters: vec![rhs_param, target_param],
        result: TypeExpr {
            span,
            kind: TypeExprKind::Named("unit".into()),
        },
        constraints,
        contracts: Default::default(),
        body: definition.body,
    })
}

#[allow(clippy::too_many_arguments)]
fn index_instance_function(
    mutable: bool,
    self_ty: &Type,
    key_ty: &Type,
    output_ty: &Type,
    definition: &Definition,
    name: String,
    constraints: Vec<ConstraintExpr>,
    types: &TypeContext<'_>,
) -> Result<FunctionDecl, Diagnostic> {
    let expected_arity = if mutable { 3 } else { 2 };
    let pure = definition.pure;
    let definition = crate::parser::normalize_definition(definition.clone(), pure, expected_arity)?;
    if definition.parameters.len() != expected_arity {
        return Err(Diagnostic::of(
            DiagnosticKind::InstanceMethodParameterCount,
            format!(
                "method '{}' expects {} parameters",
                definition.name.text, expected_arity
            ),
            definition.name.span,
        ));
    }
    let span = definition.name.span;
    let region_ident = Ident {
        text: "r".into(),
        span,
        provenance: Provenance::Generated,
    };
    let with_region = |inner: TypeExpr, r: &Ident| TypeExpr {
        span: inner.span,
        kind: TypeExprKind::Regions(Box::new(inner), vec![r.clone()].into_boxed_slice()),
    };
    let self_has_region = type_has_single_region(self_ty, types);
    let needs_region = if mutable {
        self_has_region
    } else {
        output_needs_region(output_ty, types)
    };
    let regions = if needs_region {
        vec![region_ident.clone()]
    } else {
        Vec::new()
    };

    let key_param = {
        let (pname, pmut) = &definition.parameters[0];
        let inner = type_expression(key_ty, types, pname.span);
        Parameter {
            name: pname.clone(),
            mutable: *pmut,
            ty: TypeExpr {
                span: pname.span,
                kind: TypeExprKind::Reference(Box::new(inner), false),
            },
            json: None,
        }
    };

    let (parameters, result) = if mutable {
        let (vname, vmut) = &definition.parameters[1];
        let mut val_ty = type_expression(output_ty, types, vname.span);
        if pure
            && !matches!(
                val_ty.kind,
                TypeExprKind::Reference(..) | TypeExprKind::Mut(_)
            )
        {
            val_ty = TypeExpr {
                span: val_ty.span,
                kind: TypeExprKind::Own(Box::new(val_ty)),
            };
        }
        let val_param = Parameter {
            name: vname.clone(),
            mutable: *vmut,
            ty: val_ty,
            json: None,
        };
        let (sname, smut) = &definition.parameters[2];
        let mut self_inner = type_expression(self_ty, types, sname.span);
        if self_has_region {
            self_inner = with_region(self_inner, &region_ident);
        }
        let self_param = Parameter {
            name: sname.clone(),
            mutable: *smut,
            ty: TypeExpr {
                span: sname.span,
                kind: TypeExprKind::Reference(Box::new(self_inner), true),
            },
            json: None,
        };
        (
            vec![key_param, val_param, self_param],
            TypeExpr {
                span,
                kind: TypeExprKind::Named("unit".into()),
            },
        )
    } else {
        let (sname, smut) = &definition.parameters[1];
        let self_param_ty = if needs_region {
            if self_has_region {
                let inner = with_region(type_expression(self_ty, types, sname.span), &region_ident);
                TypeExpr {
                    span: sname.span,
                    kind: TypeExprKind::Reference(Box::new(inner), false),
                }
            } else {
                let inner = type_expression(self_ty, types, sname.span);
                with_region(
                    TypeExpr {
                        span: sname.span,
                        kind: TypeExprKind::Reference(Box::new(inner), false),
                    },
                    &region_ident,
                )
            }
        } else {
            let inner = type_expression(self_ty, types, sname.span);
            TypeExpr {
                span: sname.span,
                kind: TypeExprKind::Reference(Box::new(inner), false),
            }
        };
        let self_param = Parameter {
            name: sname.clone(),
            mutable: *smut,
            ty: self_param_ty,
            json: None,
        };
        let mut res_ty = type_expression(output_ty, types, span);
        if needs_region {
            res_ty = with_region(res_ty, &region_ident);
        }
        (vec![key_param, self_param], res_ty)
    };

    Ok(FunctionDecl {
        doc: None,
        regions,
        recursion: definition.recursion,
        name: Ident {
            text: name,
            span,
            provenance: Provenance::Generated,
        },
        visibility: Visibility::Public,
        exported: false,
        constant: false,
        pure,
        parameters,
        result,
        constraints,
        contracts: Default::default(),
        body: definition.body,
    })
}

fn instance_function(
    signature: &Signature,
    conventions: Option<&MethodConventions>,
    substitutions: &BTreeMap<String, Type>,
    definition: &Definition,
    name: String,
    constraints: Vec<ConstraintExpr>,
    types: &TypeContext<'_>,
) -> Result<FunctionDecl, Diagnostic> {
    let pure = definition.pure || conventions.is_some_and(|conventions| conventions.pure);
    let definition =
        crate::parser::normalize_definition(definition.clone(), pure, signature.parameters.len())?;
    if definition.parameters.len() > signature.parameters.len()
        || (definition.parameters.is_empty() && !signature.parameters.is_empty())
    {
        return Err(Diagnostic::of(
            DiagnosticKind::InstanceMethodParameterCount,
            format!(
                "method '{}' expects {} parameters",
                definition.name.text,
                signature.parameters.len()
            ),
            definition.name.span,
        ));
    }
    let parameters = definition
        .parameters
        .iter()
        .zip(&signature.parameters)
        .enumerate()
        .map(|(index, ((name, mutable), ty))| {
            let mut ty = type_expression(&substitute(ty, substitutions), types, name.span);
            if conventions.is_some_and(|conventions| conventions.mutable.get(index) == Some(&true))
                && let TypeExprKind::Reference(inner, true) = ty.kind
            {
                ty.kind = TypeExprKind::Mut(inner);
            }
            if pure && !matches!(ty.kind, TypeExprKind::Reference(..) | TypeExprKind::Mut(_)) {
                ty = TypeExpr {
                    span: ty.span,
                    kind: TypeExprKind::Own(Box::new(ty)),
                };
            }
            Parameter {
                name: name.clone(),
                mutable: *mutable,
                ty,
                json: None,
            }
        })
        .collect();
    Ok(FunctionDecl {
        doc: None,
        regions: Vec::new(),
        recursion: definition.recursion,
        name: Ident {
            text: name,
            span: definition.name.span,
            provenance: Provenance::Generated,
        },
        visibility: Visibility::Public,
        exported: false,
        constant: false,
        pure,
        parameters,
        result: type_expression(
            &substitute(
                &signature
                    .as_type()
                    .after_arguments(definition.parameters.len()),
                substitutions,
            ),
            types,
            definition.name.span,
        ),
        constraints,
        body: definition.body,
        contracts: Vec::new(),
    })
}

pub(super) fn type_expression(ty: &Type, types: &TypeContext<'_>, span: Span) -> TypeExpr {
    let kind = match ty {
        Type::Variable(name) => TypeExprKind::Variable(name.clone()),
        Type::Array(ty) => TypeExprKind::Array(Box::new(type_expression(ty, types, span))),
        Type::ArrayView(ty) => TypeExprKind::ArrayView(Box::new(type_expression(ty, types, span))),
        Type::FixedPoint(bits, scale) => TypeExprKind::Apply(
            Box::new(Ident {
                text: format!("fix{bits}"),
                span,
                provenance: Provenance::Generated,
            }),
            vec![type_expression(scale, types, span)].into(),
        ),
        Type::FixedArray(ty, length) => TypeExprKind::FixedArray(
            Box::new(type_expression(ty, types, span)),
            Box::new(type_expression(length, types, span)),
        ),
        Type::Length(length) => TypeExprKind::Length(*length),
        Type::List(ty) => TypeExprKind::List(Box::new(type_expression(ty, types, span))),
        Type::Vec(ty) => TypeExprKind::Apply(
            Box::new(Ident {
                text: "Vec".into(),
                span,
                provenance: Provenance::Generated,
            }),
            vec![type_expression(ty, types, span)].into(),
        ),
        Type::Shared(ty, kind) => TypeExprKind::Apply(
            Box::new(Ident {
                text: kind.name().into(),
                span,
                provenance: Provenance::Generated,
            }),
            vec![type_expression(ty, types, span)].into(),
        ),
        Type::Tuple(elements) => TypeExprKind::Tuple(
            elements
                .iter()
                .map(|ty| type_expression(ty, types, span))
                .collect(),
        ),
        Type::Reference(ty, mutable) => {
            TypeExprKind::Reference(Box::new(type_expression(ty, types, span)), *mutable)
        }
        Type::Function(parameters, result) => {
            let inner = TypeExprKind::Function(
                parameters
                    .iter()
                    .map(|ty| type_expression(ty, types, span))
                    .collect(),
                Box::new(type_expression(result, types, span)),
            );
            if parameters.pure {
                TypeExprKind::Pure(Box::new(TypeExpr { kind: inner, span }))
            } else {
                inner
            }
        }
        // A24: an anonymous union is written as its members, which resolve to the same type again.
        Type::Union(id, arguments) if types.unions[*id].is_anonymous() => {
            TypeExprKind::AnonymousUnion(
                arguments
                    .iter()
                    .map(|ty| type_expression(ty, types, span))
                    .collect(),
            )
        }
        Type::Record(id, arguments) | Type::Union(id, arguments) if !arguments.is_empty() => {
            let name = match ty {
                Type::Record(..) => &types.records[*id].name,
                _ => &types.unions[*id].name,
            };
            TypeExprKind::Apply(
                Box::new(Ident {
                    text: key_path(name),
                    span,
                    provenance: Provenance::Generated,
                }),
                arguments
                    .iter()
                    .map(|ty| type_expression(ty, types, span))
                    .collect(),
            )
        }
        Type::Application(head, arguments) => TypeExprKind::Apply(
            Box::new(Ident {
                text: key_path(&key_name(head, types)),
                span,
                provenance: Provenance::Generated,
            }),
            arguments
                .iter()
                .map(|ty| type_expression(ty, types, span))
                .collect(),
        ),
        Type::Partial(partial) => {
            let name = key_path(&partial.constructor.name(types));
            if partial.trailing.is_empty() {
                TypeExprKind::Named(name)
            } else {
                TypeExprKind::Apply(
                    Box::new(Ident {
                        text: name,
                        span,
                        provenance: Provenance::Generated,
                    }),
                    partial
                        .trailing
                        .iter()
                        .map(|ty| type_expression(ty, types, span))
                        .collect(),
                )
            }
        }
        Type::Dyn(dyn_type) => {
            let name = |text: String| Ident {
                text,
                span,
                provenance: Provenance::Generated,
            };
            let mut classes: Vec<Ident> = dyn_type
                .classes
                .iter()
                .map(|class| name(key_path(class)))
                .collect();
            if dyn_type.copy {
                classes.push(name("Copy".into()));
            }
            if dyn_type.send {
                classes.push(name("Send".into()));
            }
            TypeExprKind::Dyn(Box::new(DynTypeExpr {
                classes,
                borrowed: dyn_type.borrowed,
            }))
        }
        Type::FnPtr(inner) => TypeExprKind::Apply(
            Box::new(Ident {
                text: "FnPtr".into(),
                span,
                provenance: Provenance::Generated,
            }),
            vec![type_expression(inner, types, span)].into(),
        ),
        Type::Infer(_) => unreachable!("instance types are concrete"),
        _ => TypeExprKind::Named(key_path(&key_name(ty, types))),
    };
    TypeExpr { kind, span }
}

/// The name of `ty` that resolves it again: a record, union, or extern type by
/// its key-qualified name, which `Type::display` writes with `::`.
fn key_name(ty: &Type, types: &TypeContext<'_>) -> String {
    match ty {
        Type::Record(id, arguments) if arguments.is_empty() => types.records[*id].name.clone(),
        Type::Union(id, arguments) if arguments.is_empty() => types.unions[*id].name.clone(),
        Type::Handle(name, _) => name.to_string(),
        _ => ty.display(types),
    }
}

/// A pending `UnsignedOf` or `WidenOf` result of a builtin use: `output` is
/// solved once `input` is a concrete integer type.
pub(super) struct Family {
    kind: FamilyKind,
    input: Type,
    output: Type,
    span: Span,
}

enum FamilyKind {
    Unsigned,
    Widen,
    SimdLane(Option<u16>),
    SimdMask,
    /// `input` is the result of `FixedArray.init`, a fixed-length array of `output` (A16).
    FixedArrayElement,
    /// D15: `input` is `fix64<S>` / `fix128<S>` and `output` is `i64` / `i128`.
    FixedRaw,
    /// D16: `input` is `r64` / `r128` and `output` is `i64` / `i128`.
    RationalInt,
}

impl Checker<'_> {
    pub(super) fn has_fixed_raw_family(&self, ty: &Type) -> bool {
        let resolved = self.inference.resolve(ty);
        self.families.iter().any(|fam| {
            matches!(fam.kind, FamilyKind::FixedRaw | FamilyKind::RationalInt)
                && self.inference.resolve(&fam.input) == resolved
        })
    }

    /// Instantiates a builtin's scheme with fresh inference variables, which
    /// become the types of its `BuiltinInstance`.
    pub(super) fn builtin(
        &mut self,
        builtin: Builtin,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        if matches!(builtin, Builtin::IOReadLine | Builtin::IOWrite)
            && !(self.module == "IO" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "IO primitives are private to the standard IO module; compose IO actions instead",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::OsRead
                | Builtin::OsArgs
                | Builtin::OsVersion
                | Builtin::OsExecutablePath
                | Builtin::OsWrite
                | Builtin::OsRandom
                | Builtin::OsClock
                | Builtin::OsSleep
                | Builtin::OsOpen
                | Builtin::OsHandle
                | Builtin::OsClose
                | Builtin::OsSpawn
        ) && !(matches!(
            self.module,
            "File" | "Dir" | "Env" | "Time" | "Random" | "Process" | "Os"
        ) && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "operating-system primitives are private to the standard File, Dir, Env, Time, Random, Process, and Os modules; use those APIs instead",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::NetResolve
                | Builtin::NetOpen
                | Builtin::NetAccept
                | Builtin::NetRead
                | Builtin::NetWrite
                | Builtin::NetClose
                | Builtin::NetClassify
        ) && !(self.module == "Net" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "network primitives are private to the standard Net module; use the Net API instead",
                span,
            ));
        }
        // TZ05: the timers' primitives behind the `Timer` and `Ticker` modules and their drops.
        let timer_module = match builtin {
            Builtin::TimerCreate
            | Builtin::TimerChannel
            | Builtin::TimerStop
            | Builtin::TimerReset
            | Builtin::TimerFree => Some("Timer"),
            Builtin::TickerCreate
            | Builtin::TickerChannel
            | Builtin::TickerStop
            | Builtin::TickerReset
            | Builtin::TickerFree => Some("Ticker"),
            _ => None,
        };
        // TZ06: what the std sources of the sync types build on.
        let sync_module = match builtin {
            Builtin::WaitGroupDrop => Some("WaitGroup"),
            Builtin::OnceBegin | Builtin::OnceEnd | Builtin::OnceDrop => Some("Once"),
            Builtin::CondDrop => Some("Cond"),
            Builtin::SemaphoreDrop => Some("Semaphore"),
            Builtin::SyncMapReplace => Some("SyncMap"),
            // TZ07: every `Context` builtin is behind `std/Context.tz`.
            builtin if builtin.is_context() => Some("Context"),
            Builtin::AnchorRelease | Builtin::AnchorDetach => Some("Anchor"),
            _ => None,
        };
        if let Some(module) = sync_module
            && !(self.module == module && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                format!(
                    "{} is private to the standard {module} module; use its public API, and drop a handle to release it",
                    builtin.name()
                ),
                span,
            ));
        }
        if let Some(module) = timer_module
            && !(self.module == module && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                format!(
                    "{} is private to the standard {module} module; use the Timer and Ticker modules, and drop a Timer or Ticker to stop it",
                    builtin.name()
                ),
                span,
            ));
        }
        if builtin == Builtin::DebugPrintString
            && !(self.module == "Debug" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "Debug.__print_string is private to the standard Debug module; use Debug.print or Debug.trace",
                span,
            ));
        }
        if builtin == Builtin::AllocCounter
            && !(self.module == "Alloc" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the allocation counters are private to the standard Alloc module; read them with Alloc.snapshot or Alloc.since",
                span,
            ));
        }
        if builtin == Builtin::GenSeed
            && !(self.module == "Gen" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the property seed is private to the standard Gen module; set it with tsuzuri test --seed",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::GpuOpen
                | Builtin::GpuFeatures
                | Builtin::GpuRun
                | Builtin::GpuSelect
                | Builtin::GpuSelectOp
                | Builtin::GpuRunMap2
                | Builtin::GpuRunReduce
                | Builtin::GpuRunMatmul
                | Builtin::GpuLast
        ) && !(self.module == "Gpu" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the GPU runtime primitives are private to the standard Gpu module; request a device with Gpu.request",
                span,
            ));
        }
        if matches!(builtin, Builtin::DomainRun | Builtin::DomainMessage)
            && !(self.module == "Domain" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the failure-domain primitives are private to the standard Domain module; call Domain.run",
                span,
            ));
        }
        if builtin == Builtin::ArenaNextId
            && !(self.module == "Arena" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the arena id primitive is private to the standard Arena module; create arenas with Arena.empty or Arena.with_capacity",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::DataChannelCloseSender | Builtin::DataChannelCloseReceiver
        ) && !(self.module == "DataChannel"
            && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the channel close primitive is private to the standard DataChannel module; a Sender or Receiver closes when it is dropped",
                span,
            ));
        }
        if let Some(owner) = match builtin {
            Builtin::ChannelRelease => Some("Channel"),
            Builtin::SendOnlyRelease => Some("SendOnly"),
            Builtin::ReceiveOnlyRelease => Some("ReceiveOnly"),
            _ => None,
        } && !(self.module == owner && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the channel release primitive is private to the standard Channel module; a Channel handle releases the channel when it is dropped, and Channel.close closes it",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::UnicodeTableLength | Builtin::UnicodeTableEntry
        ) && !(matches!(self.module, "Unicode" | "Regex")
            && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "Unicode tables are private to the standard Unicode and Regex modules; use the Unicode and Regex APIs instead",
                span,
            ));
        }
        if builtin == Builtin::FixedScalarDiv
            && !(self.module == "Fixed" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "fixed-point helper primitives are private to the standard Fixed module; use '/' or Fixed.checked_div instead",
                span,
            ));
        }
        if builtin == Builtin::RationalScalarOp
            && !(self.module == "Rational" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "rational helper primitives are private to the standard Rational module; use '+', '-', '*', '/', or Rational.checked_* instead",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::TensorCodecToBytes | Builtin::TensorCodecOfBytes
        ) && !(self.module == "TensorCodec"
            && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the byte primitives are private to the standard TensorCodec module; use its API instead (TensorCodec.to_raw, TensorCodec.of_raw, TensorCodec.encode_npy, ...)",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::OsMap | Builtin::OsUnmap | Builtin::TensorIOMmapSlice
        ) && !(self.module == "TensorIO" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the mapping primitives are private to the standard TensorIO module; map a file with TensorIO.open_mmap_npy or TensorIO.with_mmap_npy",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::VecView | Builtin::VecSetCapacity | Builtin::VecInsert | Builtin::VecSplice
        ) && !(self.module == "Vec" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the Vec primitives are private to the standard Vec module; use its API instead (Vec.insert, Vec.remove_range, Vec.set_capacity, Vec.sort, ...)",
                span,
            ));
        }
        // A dyn value is built only where its type is known, so `Dyn.of` is never a value (A14 D9).
        if builtin == Builtin::DynOf && !std::mem::take(&mut self.dyn_callee) {
            return Err(Diagnostic::of(
                DiagnosticKind::DynOfArity,
                "Dyn.of must be applied to exactly one argument where a dyn type is expected",
                span,
            ));
        }
        let scheme = builtin.scheme();
        let types: Vec<Type> = scheme
            .variables
            .iter()
            .map(|_| self.inference.fresh())
            .collect();
        let bindings: BTreeMap<&str, Type> = scheme
            .variables
            .iter()
            .copied()
            .zip(types.iter().cloned())
            .collect();
        let parameters: Vec<Type> = scheme
            .parameters
            .iter()
            .map(|ty| self.builtin_type(ty, &bindings, span))
            .collect::<Result<_, _>>()?;
        let result = self.builtin_type(&scheme.result, &bindings, span)?;
        if builtin == Builtin::SeqNext {
            let Type::Record(id, arguments) = &parameters[0] else {
                return Err(Diagnostic::of(
                    DiagnosticKind::StdRepresentationMismatch,
                    "Seq.next requires the standard Seq record",
                    span,
                ));
            };
            let Type::Tuple(results) = &result else {
                unreachable!("Seq.next scheme is a tuple");
            };
            let callback = Type::function(vec![Type::Unit], result.clone());
            let step = self
                .names
                .std_type("Maybe", "Maybe", vec![callback].into(), span)?;
            if self.types.record_fields(*id, arguments) != vec![results[1].clone(), step] {
                return Err(Diagnostic::of(
                    DiagnosticKind::StdRepresentationMismatch,
                    "Seq.next requires the standard head and step representation",
                    span,
                ));
            }
            let Type::Union(option, option_arguments) = &results[1] else {
                return Err(Diagnostic::of(
                    DiagnosticKind::StdRepresentationMismatch,
                    "Seq.next requires the standard Maybe union",
                    span,
                ));
            };
            let cases = &self.types.unions[*option].cases;
            if cases.len() != 2
                || cases[0].0 != "None"
                || cases[0].1.is_some()
                || cases[1].0 != "Some"
                || cases[1].1.is_none()
                || self.types.union_payload(*option, option_arguments, 1) != Some(types[0].clone())
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::StdRepresentationMismatch,
                    "Seq.next requires Maybe.None and Maybe.Some in standard order",
                    span,
                ));
            }
        }
        if matches!(builtin, Builtin::OwnedFunction | Builtin::OwnedCall) {
            let owned = match &parameters[0] {
                Type::Reference(owned, false) if builtin == Builtin::OwnedCall => owned.as_ref(),
                _ => &result,
            };
            let run = Type::function(vec![types[0].clone()], types[1].clone());
            if !matches!(owned, Type::Record(id, arguments) if self.types.record_fields(*id, arguments) == [run])
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::StdRepresentationMismatch,
                    format!(
                        "{} requires the standard Owned.Function record",
                        builtin.name()
                    ),
                    span,
                ));
            }
        }
        for constraint in &scheme.constraints {
            let ty = self.builtin_type(&constraint.ty, &bindings, span)?;
            self.require(constraint.class, ty, span)?;
        }
        // Every `Fixed.*` builtin constrains its type parameters (`'a`, and `'b` for `rescale_*`)
        // to concrete or scale-polymorphic `fix64<S>` / `fix128<S>` types via `FixedRaw`.
        if builtin.name().starts_with("Fixed.") {
            for &var in &scheme.variables {
                let raw = self.inference.fresh();
                self.families.push(Family {
                    kind: FamilyKind::FixedRaw,
                    input: bindings[var].clone(),
                    output: raw,
                    span,
                });
            }
        }
        if builtin.name().starts_with("Rational.") {
            for &var in &scheme.variables {
                let int_ty = self.inference.fresh();
                self.families.push(Family {
                    kind: FamilyKind::RationalInt,
                    input: bindings[var].clone(),
                    output: int_ty,
                    span,
                });
            }
        }
        // The array type, and so its length, also tells `FixedArray.init` instances apart (A16).
        let mut types = types;
        if builtin == Builtin::FixedArrayInit {
            types.push(result.clone());
        }
        Ok((
            TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance { builtin, types })),
            Type::function(parameters, result),
        ))
    }

    fn builtin_type(
        &mut self,
        ty: &BuiltinType,
        bindings: &BTreeMap<&str, Type>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let mut element = |ty: &BuiltinType| self.builtin_type(ty, bindings, span).map(Box::new);
        Ok(match ty {
            BuiltinType::Var(name) => bindings[name].clone(),
            BuiltinType::Concrete(ty) => ty.clone(),
            BuiltinType::Array(ty) => Type::Array(element(ty)?),
            BuiltinType::ArrayView(ty) => Type::ArrayView(element(ty)?),
            BuiltinType::List(ty) => Type::List(element(ty)?),
            BuiltinType::Vec(ty) => Type::Vec(element(ty)?),
            BuiltinType::FnPtr(ty) => Type::FnPtr(Box::new(Type::normalize_fnptr_inner(
                self.builtin_type(ty, bindings, span)?,
            ))),
            BuiltinType::Shared(ty, kind) => Type::Shared(element(ty)?, *kind),
            BuiltinType::Reference(ty, mutable) => Type::Reference(element(ty)?, *mutable),
            BuiltinType::Std { module, name, args } => {
                let args = args
                    .iter()
                    .map(|ty| self.builtin_type(ty, bindings, span))
                    .collect::<Result<_, _>>()?;
                self.names.std_type(module, name, args, span)?
            }
            BuiltinType::Tuple(elements) => Type::Tuple(
                elements
                    .iter()
                    .map(|ty| self.builtin_type(ty, bindings, span))
                    .collect::<Result<_, _>>()?,
            ),
            BuiltinType::Function(parameters, result) => Type::function(
                parameters
                    .iter()
                    .map(|ty| self.builtin_type(ty, bindings, span))
                    .collect::<Result<_, _>>()?,
                self.builtin_type(result, bindings, span)?,
            ),
            BuiltinType::UnsignedOf(input)
            | BuiltinType::WidenOf(input)
            | BuiltinType::SimdLane(input, _)
            | BuiltinType::SimdMask(input) => {
                let input = self.builtin_type(input, bindings, span)?;
                let output = self.inference.fresh();
                self.families.push(Family {
                    kind: match ty {
                        BuiltinType::WidenOf(_) => FamilyKind::Widen,
                        BuiltinType::SimdLane(_, lanes) => FamilyKind::SimdLane(*lanes),
                        BuiltinType::SimdMask(_) => FamilyKind::SimdMask,
                        _ => FamilyKind::Unsigned,
                    },
                    input,
                    output: output.clone(),
                    span,
                });
                output
            }
            BuiltinType::FixedRawOf(fixed) => {
                let fixed = self.builtin_type(fixed, bindings, span)?;
                let raw = self.inference.fresh();
                self.families.push(Family {
                    kind: FamilyKind::FixedRaw,
                    input: fixed,
                    output: raw.clone(),
                    span,
                });
                raw
            }
            BuiltinType::RationalIntOf(rat) => {
                let rat = self.builtin_type(rat, bindings, span)?;
                let int_ty = self.inference.fresh();
                self.families.push(Family {
                    kind: FamilyKind::RationalInt,
                    input: rat,
                    output: int_ty.clone(),
                    span,
                });
                int_ty
            }
            BuiltinType::FixedArrayOf(element) => {
                // The expected type decides the array and so its length.
                let element = self.builtin_type(element, bindings, span)?;
                let array = self.inference.fresh();
                self.families.push(Family {
                    kind: FamilyKind::FixedArrayElement,
                    input: array.clone(),
                    output: element,
                    span,
                });
                array
            }
        })
    }

    /// Solves the type families whose inputs are now concrete integers. At
    /// the end of a function (`last`), every remaining family is an error:
    /// phase 1 resolves them only at concrete call sites.
    pub(super) fn solve_families(&mut self, last: bool) -> Result<(), Diagnostic> {
        for family in std::mem::take(&mut self.families) {
            if matches!(family.kind, FamilyKind::FixedRaw) {
                let input = self.inference.resolve(&family.input);
                match input {
                    Type::FixedPoint(bits, _) => {
                        self.same(&family.output, &Type::Integer(bits, true), family.span)?;
                    }
                    ty if ty.contains_error() => {}
                    Type::Infer(_) if !last => self.families.push(family),
                    Type::Infer(_) => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ConcreteTypeRequired,
                            "cannot determine the fixed-point type; annotate a concrete type such as 'fix64<2>' or 'fix128<8>'",
                            family.span,
                        ));
                    }
                    other => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::TypeMismatch,
                            format!(
                                "expected a fixed-point type such as 'fix64<2>' or 'fix128<8>', found {}",
                                other.display(&self.types)
                            ),
                            family.span,
                        ));
                    }
                }
                continue;
            }
            if matches!(family.kind, FamilyKind::RationalInt) {
                let input = self.inference.resolve(&family.input);
                let output = self.inference.resolve(&family.output);
                match input {
                    Type::Rational(bits) => {
                        self.same(&family.output, &Type::Integer(bits, true), family.span)?;
                    }
                    ty if ty.contains_error() => {}
                    Type::Infer(_) => match output {
                        Type::Integer(bits @ (64 | 128), true) => {
                            self.same(&family.input, &Type::Rational(bits), family.span)?;
                        }
                        _ if !last => self.families.push(family),
                        _ => {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ConcreteTypeRequired,
                                "cannot determine the rational type; annotate a concrete type such as 'r64' or 'r128'",
                                family.span,
                            ));
                        }
                    },
                    other => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::TypeMismatch,
                            format!(
                                "expected a rational type 'r64' or 'r128', found {}",
                                other.display(&self.types)
                            ),
                            family.span,
                        ));
                    }
                }
                continue;
            }
            if matches!(family.kind, FamilyKind::FixedArrayElement) {
                let input = self.inference.resolve(&family.input);
                match input {
                    Type::FixedArray(element, _) => {
                        self.same(&family.output, &element, family.span)?;
                    }
                    ty if ty.contains_error() => {}
                    Type::Infer(_) if !last => self.families.push(family),
                    Type::Infer(_) => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::FixedArrayLengthUnknown,
                            "cannot determine the length of 'FixedArray.init'; annotate the result type, for example '[i64; 4]'",
                            family.span,
                        ));
                    }
                    _ => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::FixedArrayInitAnnotation,
                            "'FixedArray.init' creates a fixed-length array; annotate a type such as '[i64; 4]'",
                            family.span,
                        ));
                    }
                }
                continue;
            }
            if matches!(family.kind, FamilyKind::SimdLane(_) | FamilyKind::SimdMask) {
                let input = self.inference.resolve(&family.input);
                let Type::Simd(vector) = input else {
                    if is_unknown(&input) && !last {
                        self.families.push(family);
                        continue;
                    }
                    return Err(Diagnostic::of(
                        if is_unknown(&input) {
                            DiagnosticKind::SimdVectorTypeUnknown
                        } else {
                            DiagnosticKind::SimdOperationVectorType
                        },
                        "this SIMD operation needs a concrete vector type; add a vector type annotation",
                        family.span,
                    ));
                };
                let output = match family.kind {
                    FamilyKind::SimdLane(lanes) => {
                        if lanes.is_some_and(|lanes| lanes != vector.lanes()) {
                            return Err(Diagnostic::of(
                                DiagnosticKind::SimdLaneCountMismatch,
                                "of_lanes count does not match the vector type",
                                family.span,
                            ));
                        }
                        vector.element()
                    }
                    _ => Type::Simd(vector.mask()),
                };
                self.same(&family.output, &output, family.span)?;
                continue;
            }
            let output = match self.inference.resolve(&family.input) {
                Type::Integer(bits, signed)
                    if matches!(family.kind, FamilyKind::Widen) && bits < 128 =>
                {
                    Type::Integer(bits * 2, signed)
                }
                Type::Integer(128, _) if matches!(family.kind, FamilyKind::Widen) => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::NoWiderInteger,
                        "128-bit integers have no wider integer type",
                        family.span,
                    ));
                }
                Type::Integer(bits, _) => Type::Integer(bits, false),
                Type::Infer(_) if !last => {
                    self.families.push(family);
                    continue;
                }
                input => {
                    let mut generic = false;
                    map_type(&input, &mut |ty| {
                        generic |= is_unknown(ty);
                        ty.clone()
                    });
                    if !generic {
                        // A concrete non-integer is an ordinary `Integer` error.
                        let constraint = Constraint {
                            class: self.classes.names["Integer"],
                            ty: input,
                            span: family.span,
                        };
                        self.classes.validate(&constraint, &self.types)?;
                    }
                    return Err(Diagnostic::of(
                        DiagnosticKind::ConcreteIntegerRequired,
                        "this builtin needs a concrete integer argument type at its call site; generic code cannot use it",
                        family.span,
                    ));
                }
            };
            self.same(&family.output, &output, family.span)?;
        }
        Ok(())
    }

    pub(super) fn function(&mut self, id: usize) -> (TypedExprKind, Type) {
        let scheme = &self.signatures[id];
        if scheme.is_poisoned() {
            self.poisoned = true;
            return (TypedExprKind::Error, Type::Error);
        }
        if scheme.variables.is_empty() {
            if self.names.constants.contains(&id) {
                return (
                    TypedExprKind::Call(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Function(FunctionRef::User(id)),
                            ty: scheme.as_type(),
                            span: Span::default(),
                        }),
                        Vec::new(),
                    ),
                    scheme.signature.result.clone(),
                );
            }
            return (
                TypedExprKind::Function(FunctionRef::User(id)),
                scheme.as_type(),
            );
        }
        let types: Vec<_> = scheme
            .variables
            .iter()
            .map(|_| self.inference.fresh())
            .collect();
        let substitutions = scheme
            .variables
            .iter()
            .cloned()
            .zip(types.clone())
            .collect();
        // Specialization checks these; a typed hole reads them to keep its candidates sound.
        for constraint in &scheme.constraints {
            self.call_constraints
                .push((constraint.class, substitute(&constraint.ty, &substitutions)));
        }
        (
            TypedExprKind::GenericFunction(id, types),
            substitute(&scheme.as_type(), &substitutions),
        )
    }

    /// `Display.display` as a method value whose type waits for inference.
    pub(super) fn display_method(
        &mut self,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let class = self.classes.names["Display"];
        self.method(class, 0, span)
    }

    /// Whether an instance of `Format` covers `ty`. A type that still has
    /// unresolved parts cannot be matched yet, so it has none.
    pub(super) fn has_format_instance(&self, ty: &Type) -> bool {
        let class = self.classes.names["Format"];
        self.classes
            .matching_instance(class, ty, &self.types)
            .is_some()
    }

    /// `Format.format` as a method value whose type waits for inference.
    pub(super) fn format_method(
        &mut self,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let class = self.classes.names["Format"];
        self.method(class, 0, span)
    }

    pub(super) fn method(
        &mut self,
        class: usize,
        method: usize,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let declaration = &self.classes.declarations[class];
        let ty = self.inference.fresh();
        let signature = declaration.methods[method].signature(span)?;
        let conventions = declaration.conventions.get(method);
        let signature = Type::function_with_conventions(
            signature.parameters.clone(),
            signature.result.clone(),
            conventions.map_or_else(Vec::new, |conventions| {
                conventions
                    .mutable
                    .iter()
                    .zip(&conventions.reads)
                    .map(|(mutable, read)| {
                        if *mutable {
                            ParameterConvention::Mut
                        } else if *read {
                            ParameterConvention::Read
                        } else {
                            ParameterConvention::Own
                        }
                    })
                    .collect()
            }),
            conventions.is_some_and(|conventions| conventions.pure),
        );
        let mut substitutions = BTreeMap::from([(declaration.variable.clone(), ty.clone())]);
        for variable in variables(&signature) {
            substitutions
                .entry(variable)
                .or_insert_with(|| self.inference.fresh());
        }
        self.constraints.push(Constraint {
            class,
            ty: ty.clone(),
            span,
        });
        Ok((
            TypedExprKind::Method(class, method, ty),
            substitute(&signature, &substitutions),
        ))
    }

    pub(super) fn type_function(
        &mut self,
        variable: &Ident,
        name: &Ident,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        if !self.type_parameters.contains(&variable.text) {
            return Err(Diagnostic::of(
                DiagnosticKind::TypeVariableAbsentFromSignature,
                format!(
                    "type variable '{}' is absent from this function's signature",
                    variable.text
                ),
                variable.span,
            ));
        }
        let receiver = Type::Variable(variable.text.clone());
        let Some(declared) = self.members.iter().find(|member| {
            member.declared && member.receiver == receiver && member.name == name.text
        }) else {
            return Err(Diagnostic::of(
                DiagnosticKind::MissingExplicitConstraint,
                format!(
                    "'{}.{} requires an explicit @'{} : #{} constraint",
                    variable.text, name.text, variable.text, name.text
                ),
                name.span,
            ));
        };
        let annotation = declared.signature.clone();
        let ty = self.inference.fresh();
        if let Some(annotation) = annotation {
            self.same(&ty, &annotation, name.span)?;
        }
        self.members.push(MemberConstraint {
            receiver: receiver.clone(),
            name: name.text.clone(),
            module: self.module.to_owned(),
            signature: Some(ty.clone()),
            declared: false,
            span: name.span,
        });
        Ok((
            TypedExprKind::TypeFunction {
                receiver,
                name: name.text.clone(),
                module: self.module.to_owned(),
            },
            ty,
        ))
    }

    pub(super) fn require(&mut self, name: &str, ty: Type, span: Span) -> Result<(), Diagnostic> {
        let ty = self.inference.resolve(&ty);
        if ty.contains_error() {
            return Ok(());
        }
        let constraint = Constraint {
            class: self.classes.names[name],
            ty,
            span,
        };
        let mut undetermined = false;
        map_type(&constraint.ty, &mut |ty| {
            undetermined |= matches!(ty, Type::Infer(_));
            ty.clone()
        });
        if !undetermined {
            self.classes.validate(&constraint, &self.types)?;
        }
        self.constraints.push(constraint);
        Ok(())
    }

    pub(super) fn annotation(&mut self, expression: &TypeExpr) -> Result<Type, Diagnostic> {
        regions::reject_local(expression)?;
        self.constraints.extend(self.classes.inline_constraints(
            expression,
            self.module,
            self.names,
        )?);
        let ty = resolve_type_with_kinds(expression, self.module, self.names, &self.kinds)?;
        if variables(&ty)
            .iter()
            .any(|name| !self.type_parameters.contains(name))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::TypeVariableAbsentFromSignature,
                "type annotation mentions a variable absent from this function's signature",
                expression.span,
            ));
        }
        Ok(ty)
    }

    pub(super) fn call_signature(
        &mut self,
        ty: &Type,
        count: usize,
        span: Span,
    ) -> Result<(Vec<Type>, Type), Diagnostic> {
        if self.inference.is_numeric_literal(ty) {
            return Err(Diagnostic::of(
                DiagnosticKind::CallNonFunction,
                "only a function value can be called",
                span,
            )
            .with_help("a number is not a function; remove the argument(s) or call a function"));
        }
        match self.inference.resolve(ty) {
            Type::Error => Ok((vec![Type::Error; count], Type::Error)),
            Type::Function(parameters, result)
                if parameters.len() >= count && (count != 0 || parameters.is_empty()) =>
            {
                let remaining = if parameters.len() == count {
                    *result
                } else {
                    Type::function_with_conventions(
                        parameters[count..].to_vec(),
                        *result,
                        parameters.conventions.get(count..).unwrap_or(&[]).to_vec(),
                        parameters.pure,
                    )
                };
                Ok((parameters[..count].to_vec(), remaining))
            }
            Type::Function(parameters, result)
                if count > parameters.len()
                    && !parameters.is_empty()
                    && result.function_purity().is_some() =>
            {
                let (tail, output) =
                    self.call_signature(&result, count - parameters.len(), span)?;
                let mut parameters = parameters.types;
                parameters.extend(tail);
                Ok((parameters, output))
            }
            Type::Function(parameters, result)
                if count > parameters.len() && matches!(*result, Type::Infer(_)) =>
            {
                let mut parameters = parameters.types;
                let extra: Vec<_> = (parameters.len()..count)
                    .map(|_| self.inference.fresh())
                    .collect();
                let output = self.inference.fresh();
                self.same(
                    &result,
                    &Type::function(extra.clone(), output.clone()),
                    span,
                )?;
                parameters.extend(extra);
                Ok((parameters, output))
            }
            Type::Function(parameters, _) => {
                let error = Diagnostic::of(
                    DiagnosticKind::TooManyArgumentsApplied,
                    format!(
                        "cannot apply {count} arguments to a function accepting {} arguments",
                        parameters.len()
                    ),
                    span,
                );
                // A call with no arguments reaches here too, and has nothing to remove.
                Err(if count > parameters.len() {
                    error.with_help(format!(
                        "remove the {} extra argument(s)",
                        count - parameters.len()
                    ))
                } else {
                    error
                })
            }
            Type::Infer(id) => {
                let parameters: Vec<_> = (0..count).map(|_| self.inference.fresh()).collect();
                let result = self.inference.fresh();
                self.same(
                    &Type::Infer(id),
                    &Type::function(parameters.clone(), result.clone()),
                    span,
                )?;
                Ok((parameters, result))
            }
            other => {
                // A reference to a function (`f : ref (i64 -> i64)`, as an annotated parameter
                // binds it, A32) is called through `deref`. The help names no callee or
                // argument: the call may be a pipeline (`3 |> r`), whose callee is on the right.
                let help = if matches!(&other, Type::FnPtr(_)) {
                    format!(
                        "a value of type {} is a C function pointer and cannot be called from Tsuzuri; \
                         call the target function by name instead",
                        other.display(&self.types)
                    )
                } else if matches!(&other, Type::Reference(target, _)
                    if matches!(**target, Type::Function(..)))
                {
                    format!(
                        "a value of type {} is a reference to a function, not a function; \
                         dereference it with `deref` before calling it",
                        other.display(&self.types)
                    )
                } else {
                    format!(
                        "a value of type {} is not a function; remove the argument(s) or call a function",
                        other.display(&self.types)
                    )
                };
                Err(Diagnostic::of(
                    DiagnosticKind::CallNonFunction,
                    "only a function value can be called",
                    span,
                )
                .with_help(help))
            }
        }
    }

    pub(super) fn finish(&mut self, body: &mut TypedExpr) -> Result<(), Diagnostic> {
        self.inference.apply_defaults();
        self.solve_families(true)?;
        self.check_format_specs()?;
        // A22: `&r` of a reference `r` borrows the reference itself; `ref r` would reborrow.
        for (ty, span) in std::mem::take(&mut self.symbolic_borrows) {
            if matches!(self.inference.resolve(&ty), Type::Reference(..)) {
                self.reference_borrows.push(span);
            }
        }
        for (ty, span) in &self.undecided_borrows {
            if matches!(self.inference.resolve(ty), Type::Reference(..)) {
                return Err(Diagnostic::of(
                    DiagnosticKind::RefOperandInferredLate,
                    "'ref' must know whether its operand is a reference when it is checked; this operand is inferred later to be one, so annotate its type, or write '&x' to borrow the reference itself or '&*x' to reborrow",
                    *span,
                ));
            }
        }
        for (ty, op, span, name) in &self.undecided_compound_targets {
            let resolved = self.inference.resolve(ty);
            if !resolved.contains_error() && !Checker::is_any_builtin_type(&resolved) {
                let op_str = op.compound_symbol();
                let target_desc = match name {
                    Some(n) => format!("'{n}'"),
                    None => "its target".to_owned(),
                };
                return Err(Diagnostic::of(
                    DiagnosticKind::CompoundAssignUnsupportedTarget,
                    format!(
                        "'{op_str}' must know the type of its target where it is checked; annotate {target_desc}"
                    ),
                    *span,
                ));
            }
        }
        for (elem_ty, rhs_ty, op, op_span) in std::mem::take(&mut self.undecided_compound_elements)
        {
            let resolved = self.inference.resolve(&elem_ty);
            if !resolved.contains_error()
                && !Checker::is_compound_builtin_arithmetic_type(&resolved)
            {
                let op_str = op.compound_symbol();
                let shown = resolved.display_with(self.names);
                let mut diag = Diagnostic::of(
                    DiagnosticKind::CompoundAssignUnsupportedTarget,
                    format!("'{op_str}' on an element of type {shown} is not available"),
                    op_span,
                );
                if self.classes.has_operator_for_assign_help(
                    op,
                    &resolved,
                    &rhs_ty,
                    &mut self.inference,
                    &self.types,
                ) {
                    diag = diag.with_help(format!(
                        "write 't[k] = t[k] {} e'",
                        Checker::binary_op_symbol(op)
                    ));
                }
                return Err(diag);
            }
        }
        expression_types(body, &mut |ty, span| {
            let resolved = self.inference.resolve(ty);
            let mut ambiguous = false;
            map_type(&resolved, &mut |ty| {
                ambiguous |= matches!(ty, Type::Infer(_));
                ty.clone()
            });
            if ambiguous {
                return Err(Diagnostic::of(
                    DiagnosticKind::AmbiguousPolymorphicUse,
                    "ambiguous polymorphic use; add a concrete type annotation or supply determining arguments",
                    span,
                ));
            }
            bounded_type(&resolved, span)?;
            *ty = resolved;
            Ok(())
        })?;
        walk(body, &mut |expression| {
            self.settle_temporary_borrows(expression)
        })?;
        for (class, ty, span) in captures(body, self.classes, &self.types, |id| {
            self.signatures[id].signature.parameters.len()
        })? {
            self.require(class, ty, span)?;
        }
        let mut constraints = std::mem::take(&mut self.constraints);
        for constraint in &mut constraints {
            constraint.ty = self.inference.resolve(&constraint.ty);
            if let Err(error) = self.classes.validate(constraint, &self.types) {
                let error = if self.use_bindings.contains(&constraint.span)
                    && self.classes.declarations[constraint.class].name == "Drop"
                {
                    self.use_error(error, &constraint.ty, constraint.span)
                } else if self.integer_literals.contains(&constraint.span)
                    && matches!(
                        self.classes.declarations[constraint.class].name.as_str(),
                        "Integer" | "SignedInteger"
                    )
                {
                    Diagnostic::of(
                        DiagnosticKind::TypeMismatch,
                        format!(
                            "expected an integer, found {}",
                            constraint.ty.display(&self.types)
                        ),
                        constraint.span,
                    )
                } else {
                    error
                };
                self.constraints = constraints;
                return Err(error);
            }
        }
        self.constraints = constraints;
        for member in &mut self.members {
            *member = member.resolved(&self.inference);
        }
        Ok(())
    }
}

pub(super) fn solve_members(
    functions: &mut [CheckedFunction],
    checkers: &mut [Checker<'_>],
) -> Result<(), Diagnostic> {
    if checkers.iter().all(|checker| checker.members.is_empty()) {
        return Ok(());
    }
    for checker in checkers.iter_mut() {
        let mut seen = BTreeSet::new();
        checker.members = std::mem::take(&mut checker.members)
            .into_iter()
            .map(|member| member.resolved(&checker.inference))
            .filter(|member| seen.insert(member.key()))
            .collect();
        if checker.members.len() > MAX_CONSTRAINTS {
            return Err(Diagnostic::of(
                DiagnosticKind::FunctionConstraintLimit,
                "too many distinct function constraints in one function",
                checker.members[MAX_CONSTRAINTS].span,
            ));
        }
    }
    let mut dependencies = Vec::new();
    for function in functions {
        let mut calls = Vec::new();
        walk(&mut function.body, &mut |expression| {
            match &expression.kind {
                TypedExprKind::GenericFunction(id, types) => {
                    calls.push((*id, types.clone(), expression.span));
                }
                TypedExprKind::Function(FunctionRef::User(id)) => {
                    calls.push((*id, Vec::new(), expression.span));
                }
                _ => {}
            }
            Ok(())
        })?;
        dependencies.push(calls);
    }
    let mut solved = vec![BTreeSet::new(); checkers.len()];
    for defaults in [false, true] {
        if defaults {
            for checker in checkers.iter_mut() {
                checker.inference.apply_defaults();
            }
        }
        loop {
            let mut changed = false;
            for (caller, checker) in checkers.iter_mut().enumerate() {
                for index in 0..checker.members.len() {
                    if solved[caller].contains(&index) {
                        continue;
                    }
                    let member = checker.members[index].resolved(&checker.inference);
                    if is_unknown(&member.receiver) {
                        continue;
                    }
                    let callee = checker.names.member_function(
                        &member.module,
                        &member.receiver,
                        &member.name,
                        &checker.types,
                        member.span,
                    )?;
                    if let Some(signature) = &member.signature {
                        let (kind, mut actual) = checker.function(callee);
                        if actual.function_purity() == Some(true)
                            && signature.function_purity() == Some(false)
                        {
                            actual.set_function_purity(false);
                        }
                        checker.same(&actual, signature, member.span)?;
                        let types = match kind {
                            TypedExprKind::GenericFunction(_, types) => types,
                            _ => Vec::new(),
                        };
                        dependencies[caller].push((callee, types, member.span));
                    }
                    solved[caller].insert(index);
                    changed = true;
                }
            }
            for (caller, calls) in dependencies.iter().enumerate() {
                let mut inherited = Vec::new();
                for (callee, types, span) in calls {
                    let checker = &checkers[*callee];
                    let substitutions = checker
                        .type_parameters
                        .iter()
                        .cloned()
                        .zip(types.clone())
                        .collect();
                    for member in &checker.members {
                        let member = member.resolved(&checker.inference);
                        if member.determined() {
                            inherited.push(member.substituted(&substitutions, *span));
                        }
                    }
                }
                let checker = &mut checkers[caller];
                let mut seen: BTreeSet<_> = checker
                    .members
                    .iter()
                    .map(|member| member.resolved(&checker.inference).key())
                    .collect();
                for member in inherited {
                    let member = member.resolved(&checker.inference);
                    if seen.insert(member.key()) {
                        for ty in std::iter::once(&member.receiver).chain(member.signature.iter()) {
                            bounded_type(ty, member.span)?;
                        }
                        if checker.members.len() >= MAX_CONSTRAINTS {
                            return Err(Diagnostic::of(
                                DiagnosticKind::FunctionConstraintLimit,
                                "too many distinct function constraints; polymorphic recursion must not grow types",
                                member.span,
                            ));
                        }
                        checker.members.push(member);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }
    Ok(())
}

fn captures(
    body: &mut TypedExpr,
    classes: &Classes,
    types: &TypeContext<'_>,
    parameters: impl Fn(usize) -> usize,
) -> Result<Vec<(&'static str, Type, Span)>, Diagnostic> {
    let arity = |callee: &TypedExpr| match &callee.kind {
        TypedExprKind::Function(FunctionRef::User(id)) | TypedExprKind::GenericFunction(id, _) => {
            parameters(*id)
        }
        TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
            instance.builtin.scheme().parameters.len()
        }
        TypedExprKind::Lambda { parameters, .. } => parameters.len(),
        TypedExprKind::Method(class, method, ty) => classes
            .resolved_method(*class, *method, ty, types)
            .map(|(function, _)| parameters(function))
            .unwrap_or_else(|| match &callee.ty {
                Type::Function(parameters, _) => parameters.len(),
                _ => unreachable!(),
            }),
        _ => match &callee.ty {
            Type::Function(parameters, _) => parameters.len(),
            _ => unreachable!(),
        },
    };
    let mut immediate = Vec::new();
    let mut bound_owned_calls = Vec::new();
    let mut result = Vec::new();
    walk(body, &mut |expression| {
        match &expression.kind {
            TypedExprKind::Binary(BinaryOp::Pipe, left, right) => {
                if let TypedExprKind::Call(callee, arguments) = &right.kind {
                    if arguments.len() + 1 >= arity(callee) {
                        immediate.push(right.span);
                    }
                    if arguments.len() == 1
                        && let TypedExprKind::Function(FunctionRef::Builtin(instance)) =
                            &callee.kind
                        && instance.builtin == Builtin::OwnedCall
                        && matches!(instance.types.get(1), Some(Type::Function(..)))
                    {
                        bound_owned_calls.push(callee.span);
                        result.push(("Capture", instance.types[0].clone(), left.span));
                    }
                }
            }
            TypedExprKind::Call(callee, arguments) if arguments.len() >= 2 => {
                if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
                    && instance.builtin == Builtin::OwnedCall
                    && matches!(instance.types.get(1), Some(Type::Function(..)))
                {
                    bound_owned_calls.push(callee.span);
                    result.push(("Capture", instance.types[0].clone(), arguments[1].span));
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    walk(body, &mut |expression| {
        match &expression.kind {
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::OwnedCall
                    && matches!(instance.types.get(1), Some(Type::Function(..)))
                    && !bound_owned_calls.contains(&expression.span) =>
            {
                result.push(("Capture", instance.types[0].clone(), expression.span));
            }
            TypedExprKind::Call(callee, arguments)
                if arguments.len() < arity(callee) && !immediate.contains(&expression.span) =>
            {
                result.extend(
                    arguments
                        .iter()
                        .map(|argument| ("Capture", argument.ty.clone(), argument.span)),
                )
            }
            TypedExprKind::Lambda {
                captures,
                body,
                owned,
                recursive,
                ..
            } => {
                let task = matches!(expression.ty, Type::Once(_));
                let class = if task || *owned { "Send" } else { "Capture" };
                // A `let rec` function is lifted to take its captures by value or by reference
                // (B09), which a type variable cannot decide: the type is known after
                // specialization. A function value is always passed by reference, so its type
                // decides nothing, and the name of another `let rec` function is one.
                if let Some(capture) = captures
                    .iter()
                    .filter(|_| !recursive.is_empty())
                    .filter(|capture| !matches!(capture.ty, Type::Function(..)))
                    .find(|capture| !variables(&capture.ty).is_empty())
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::RecFunctionCapturesGeneric,
                        format!(
                            "a 'let rec' function cannot capture '{}', whose type {} has a type variable; pass it as an argument",
                            capture.name,
                            capture.ty.display(types)
                        ),
                        expression.span,
                    ));
                }
                result.extend(
                    captures
                        .iter()
                        .map(|capture| (class, capture.ty.clone(), expression.span)),
                );
                if task {
                    result.push(("Send", body.ty.clone(), body.span));
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    Ok(result)
}

fn walk(
    expression: &mut TypedExpr,
    f: &mut impl FnMut(&mut TypedExpr) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    expression.try_for_each_child_mut(&mut |child| walk(child, f))?;
    f(expression)
}

fn expression_types(
    expression: &mut TypedExpr,
    f: &mut impl FnMut(&mut Type, Span) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    walk(expression, &mut |expression| {
        f(&mut expression.ty, expression.span)?;
        match &mut expression.kind {
            TypedExprKind::GenericFunction(_, types)
            | TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance { types, .. })) => {
                for ty in types {
                    f(ty, expression.span)?;
                }
            }
            TypedExprKind::CaseConstructor { args, .. } => {
                for ty in args.iter_mut() {
                    f(ty, expression.span)?;
                }
            }
            TypedExprKind::Method(_, _, ty) | TypedExprKind::TypeFunction { receiver: ty, .. } => {
                f(ty, expression.span)?
            }
            TypedExprKind::Block { bindings, .. } => {
                for (local, _) in bindings {
                    f(&mut local.ty, local.span)?;
                }
            }
            TypedExprKind::ForRange { local, .. } => {
                f(&mut local.ty, local.span)?;
            }
            TypedExprKind::ForEach { owner, local, .. } => {
                f(&mut owner.ty, owner.span)?;
                f(&mut local.ty, local.span)?;
            }
            TypedExprKind::Match { local, arms, .. } => {
                f(&mut local.ty, local.span)?;
                for arm in arms {
                    for alternative in &mut arm.alternatives {
                        for step in &mut alternative.steps {
                            if let PatternStep::Bind(local, _) = step {
                                f(&mut local.ty, local.span)?;
                            }
                        }
                        for (local, _) in &mut alternative.bindings {
                            f(&mut local.ty, local.span)?;
                        }
                    }
                }
            }
            TypedExprKind::Lambda {
                parameters,
                captures,
                recursive,
                ..
            } => {
                for local in parameters.iter_mut().chain(captures).chain(recursive) {
                    f(&mut local.ty, local.span)?;
                }
            }
            // TZ04: the item types of a select's arms.
            TypedExprKind::SelectWait(wait) => {
                for arm in &mut wait.arms {
                    f(&mut arm.item, expression.span)?;
                }
            }
            _ => {}
        }
        Ok(())
    })
}

pub(super) fn specialize(
    mut module: CheckedModule,
    classes: &Classes,
    names: &Names,
    copy_constraints: Vec<BTreeSet<String>>,
    recursive_functions: &BTreeSet<usize>,
    before_specialization: impl FnOnce(&CheckedModule) -> bool,
) -> Result<CheckedModule, Diagnostic> {
    for (id, (function, copy_variables)) in module
        .functions
        .iter_mut()
        .zip(copy_constraints)
        .enumerate()
    {
        for name in copy_variables {
            function.constraints.push(Constraint {
                class: classes.names["Copy"],
                ty: Type::Variable(name),
                span: function.body.span,
            });
        }
        let mut seen = BTreeSet::new();
        let mut constraints = Vec::new();
        for constraint in std::mem::take(&mut function.constraints) {
            let normalized = classes
                .normalize(
                    &constraint,
                    &TypeContext {
                        records: &module.records,
                        unions: &module.unions,
                    },
                )
                .map_err(|error| classes.derived_error(id, error))?;
            for constraint in normalized {
                if !seen.insert((constraint.class, constraint.ty.clone())) {
                    continue;
                }
                if constraints.len() == MAX_CONSTRAINTS {
                    return Err(Diagnostic::of(
                        DiagnosticKind::PolymorphicConstraintLimit,
                        "too many distinct polymorphic constraints in one function",
                        constraint.span,
                    ));
                }
                constraints.push(constraint);
            }
        }
        function.constraints = constraints;
    }
    let mut dependencies = Vec::new();
    for function in &mut module.functions {
        let mut calls = Vec::new();
        walk(&mut function.body, &mut |expression| {
            match &expression.kind {
                TypedExprKind::GenericFunction(id, types) => {
                    calls.push((*id, types.clone(), expression.span))
                }
                TypedExprKind::Function(FunctionRef::User(id)) => {
                    calls.push((*id, Vec::new(), expression.span))
                }
                _ => {}
            }
            Ok(())
        })?;
        dependencies.push(calls);
    }
    // The first call of each function to itself at types that wrap its type parameters.
    let wrapping_calls: BTreeMap<usize, Span> = dependencies
        .iter()
        .enumerate()
        .filter_map(|(id, calls)| {
            let parameters = &module.functions[id].type_parameters;
            calls
                .iter()
                .find(|(callee, types, _)| {
                    *callee == id
                        && !parameters.is_empty()
                        && wraps_own_parameters(parameters, types)
                })
                .map(|(_, _, span)| (id, *span))
        })
        .collect();
    // Constraints travel through recursive call graphs to a fixed point, independent of declaration order.
    loop {
        let mut changed = false;
        for (id, calls) in dependencies.iter().enumerate() {
            let mut inherited = Vec::new();
            for (callee, types, span) in calls {
                let callee = &module.functions[*callee];
                let substitutions = callee
                    .type_parameters
                    .iter()
                    .cloned()
                    .zip(types.clone())
                    .collect();
                for constraint in &callee.constraints {
                    inherited.push(Constraint {
                        class: constraint.class,
                        ty: substitute(&constraint.ty, &substitutions),
                        span: *span,
                    });
                }
            }
            let function = &mut module.functions[id];
            for constraint in inherited {
                // A derived method reaches its components through std helpers such as
                // `Json.encode_field`; a component without an instance is E1025 (D08).
                let normalized = classes
                    .normalize(
                        &constraint,
                        &TypeContext {
                            records: &module.records,
                            unions: &module.unions,
                        },
                    )
                    .map_err(|error| classes.derived_error(id, error))?;
                for constraint in normalized {
                    if !function.constraints.iter().any(|existing| {
                        existing.class == constraint.class && existing.ty == constraint.ty
                    }) {
                        if function.constraints.len() >= MAX_CONSTRAINTS {
                            return Err(Diagnostic::of(
                                DiagnosticKind::PolymorphicConstraintLimit,
                                "constraint expansion exceeds the compiler limit; polymorphic recursion must not grow types",
                                constraint.span,
                            ));
                        }
                        function.constraints.push(constraint);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    for function in &module.functions {
        for constraint in &function.constraints {
            classes.validate(
                constraint,
                &TypeContext {
                    records: &module.records,
                    unions: &module.unions,
                },
            )?;
        }
    }
    for (class_id, class) in classes.declarations.iter().enumerate() {
        for method in &class.methods {
            if let Some(function) = method.default {
                let context = [Constraint {
                    class: class_id,
                    ty: Type::Variable(class.variable.clone()),
                    span: module.functions[function].span,
                }];
                for required in &module.functions[function].constraints {
                    if !classes.entails(&context, required, &module.types())? {
                        return Err(Diagnostic::of(
                            DiagnosticKind::UndeclaredDefaultConstraint,
                            "default method requires an undeclared constraint; add it as a superclass",
                            required.span,
                        ));
                    }
                }
            }
        }
    }
    for instance in &classes.instances {
        for (function, arguments) in &instance.methods {
            let function = &module.functions[*function];
            let substitutions = function
                .type_parameters
                .iter()
                .cloned()
                .zip(arguments.iter().cloned())
                .collect();
            for required in &function.constraints {
                let required = Constraint {
                    class: required.class,
                    ty: substitute(&required.ty, &substitutions),
                    span: instance.span,
                };
                for required in classes.normalize(&required, &module.types())? {
                    if !classes.entails(&instance.constraints, &required, &module.types())? {
                        return Err(Diagnostic::of(
                            DiagnosticKind::UndeclaredInstanceConstraint,
                            "instance method requires an undeclared constraint; add it to the instance context",
                            instance.span,
                        ));
                    }
                }
            }
        }
    }
    for op_instance in &classes.operator_instances {
        let OperatorTarget::Extension { function } = op_instance.target else {
            continue;
        };
        let func = &module.functions[function];
        for required in &func.constraints {
            let required = Constraint {
                class: required.class,
                ty: required.ty.clone(),
                span: op_instance.span,
            };
            for required in classes.normalize(&required, &module.types())? {
                if !classes.entails(&op_instance.constraints, &required, &module.types())? {
                    return Err(Diagnostic::of(
                        DiagnosticKind::UndeclaredInstanceConstraint,
                        "instance method requires an undeclared constraint; add it to the instance context",
                        op_instance.span,
                    ));
                }
            }
        }
    }
    if let Some(entry) = module.entry {
        if !module.functions[entry].type_parameters.is_empty() {
            return Err(Diagnostic::of(
                DiagnosticKind::PolymorphicEntryPoint,
                "the application entry point cannot be polymorphic",
                module.functions[entry].span,
            ));
        }
    }
    let validate_concrete_purity = before_specialization(&module);
    let templates = std::mem::take(&mut module.functions);
    let generic_declarations = templates
        .iter()
        .filter(|function| {
            !function.type_parameters.is_empty()
                && function.origin.module == ModuleOrigin::User
                && function.origin.provenance == Provenance::User
                && !function.module.starts_with('$')
        })
        .map(|function| GenericDeclaration {
            qualified_name: function.qualified_name(),
            span: function.span,
            origin: function.origin,
        })
        .collect();
    let mut concrete_api_calls = Vec::new();
    if validate_concrete_purity {
        for function in &templates {
            let mut pending = vec![&function.body];
            while let Some(expression) = pending.pop() {
                let target = match &expression.kind {
                    TypedExprKind::GenericFunction(id, arguments) => Some((*id, arguments.clone())),
                    _ => classes
                        .call_method(expression)
                        .and_then(|(class, method, ty)| {
                            classes.resolved_method(class, method, ty, &module.types())
                        }),
                };
                if let Some((id, arguments)) = target
                    && arguments.len() == templates[id].type_parameters.len()
                    && arguments
                        .iter()
                        .all(|ty| require_concrete(ty, expression.span).is_ok())
                {
                    concrete_api_calls.push((id, arguments, expression.span));
                }
                pending.extend(expression.children());
            }
        }
        for (span, _, _, id, arguments) in classes.instance_functions() {
            if arguments.len() == templates[id].type_parameters.len()
                && arguments
                    .iter()
                    .all(|ty| require_concrete(ty, span).is_ok())
            {
                concrete_api_calls.push((id, arguments.to_vec(), span));
            }
        }
    }
    let original_count = templates.len();
    let base_count = templates
        .iter()
        .filter(|function| {
            function.type_parameters.is_empty() && function.origin.module == ModuleOrigin::User
        })
        .count();
    let roots: Vec<_> = templates
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            function.type_parameters.is_empty() && function.origin.module == ModuleOrigin::User
        })
        .map(|(id, function)| (id, function.span, function.origin.bench.is_some()))
        .collect();
    let mut specializer = Specializer {
        templates,
        classes,
        names,
        types: module.types(),
        keys: BTreeMap::new(),
        requests: Vec::with_capacity(base_count),
        functions: Vec::with_capacity(base_count),
        intrinsics: BTreeMap::new(),
        arithmetic_adapters: BTreeMap::new(),
        to_strings: BTreeMap::new(),
        quoted_displays: BTreeMap::new(),
        vtables: BTreeMap::new(),
        upcasts: BTreeSet::new(),
        current: FunctionOrigin::source(ModuleOrigin::User),
        base_count,
        limits: specialization_limits(),
        lineage: Vec::new(),
        instantiating: None,
    };
    // Benches start only after everything else is specialized, so that they never renumber the
    // instances that normal and test builds emit (G18).
    let mut deferred = Vec::new();
    for (id, span, bench) in roots {
        if bench {
            deferred.push(id);
        } else {
            specializer.request(id, Vec::new(), span)?;
        }
    }
    // Effective API inspection must prove concrete calls even inside otherwise unused templates.
    for (id, arguments, span) in concrete_api_calls {
        specializer.request(id, arguments, span)?;
    }
    let entry = module.entry.map(|id| specializer.keys[&(id, Vec::new())]);
    let tests = module
        .tests
        .iter()
        .cloned()
        .map(|mut test| {
            test.function = specializer.keys[&(test.function, Vec::new())];
            test
        })
        .collect();
    let mut next = 0;
    let mut user_drops = BTreeMap::new();
    // Drop types first found after the benches start are held only by bench code.
    let mut bench_drops = BTreeSet::new();
    let mut benches_started = false;
    let drops = classes.drop_heads().next().is_some();
    let mut scanned = 0;
    let mut seen = BTreeSet::new();
    loop {
        while next < specializer.requests.len() {
            let (id, types) = specializer.requests[next].clone();
            // Every specialization of such a function would request a larger one.
            if let Some(span) = wrapping_calls.get(&id) {
                return Err(growth_error(
                    &specializer.templates[id].qualified_name(),
                    *span,
                ));
            }
            specializer.instantiating = Some(next);
            let function = specializer.instantiate(id, &types, next)?;
            specializer.instantiating = None;
            specializer.functions.push(function);
            next += 1;
        }
        let mut found = BTreeSet::new();
        if drops {
            // Drop glue calls the user drop of every Drop type that a specialized function holds;
            // the drops can hold more Drop types, so this runs to a fixed point (B07 D6).
            let types = specializer.types;
            for function in &mut specializer.functions[scanned..] {
                for parameter in &function.parameters {
                    drop_components(&parameter.ty, &types, &mut seen, &mut found);
                }
                drop_components(&function.signature.as_type(), &types, &mut seen, &mut found);
                expression_types(&mut function.body, &mut |ty, _| {
                    drop_components(ty, &types, &mut seen, &mut found);
                    Ok(())
                })?;
            }
            scanned = specializer.functions.len();
        }
        if !found.is_empty() {
            let types = specializer.types;
            let class = classes.names["Drop"];
            for ty in found {
                let (function, arguments) = classes
                    .resolved_method(class, 0, &ty, &types)
                    .expect("a Drop instance covers every instantiation of its type");
                let span = specializer.templates[function].span;
                let drop = specializer.request(function, arguments, span)?;
                if benches_started {
                    bench_drops.insert(drop);
                }
                user_drops.insert(ty, drop);
            }
        } else if !deferred.is_empty() {
            benches_started = true;
            for id in std::mem::take(&mut deferred) {
                specializer.request(id, Vec::new(), specializer.templates[id].span)?;
            }
        } else {
            break;
        }
    }
    let benches = module
        .benches
        .iter()
        .cloned()
        .map(|mut bench| {
            bench.function = specializer.keys[&(bench.function, Vec::new())];
            bench
        })
        .collect();
    let requires_rec: Vec<_> = specializer
        .requests
        .iter()
        .map(|(template, _)| *template < original_count && !recursive_functions.contains(template))
        .collect();
    recursion::check_specialized(&specializer.functions, &requires_rec)?;
    let (vtables, dyn_layouts) = dyn_layouts(classes, specializer.vtables, &specializer.upcasts);
    let functions = specializer.functions;
    let keys = specializer.keys;
    let mut objc = module.objc;
    for class in objc.classes.values_mut().filter(|class| class.export) {
        for member in &mut class.members {
            if let Some(imp_id) = member.implementation {
                member.implementation = keys.get(&(imp_id, Vec::new())).copied();
            }
        }
    }
    Ok(CheckedModule {
        records: module.records,
        unions: module.unions,
        functions,
        entry,
        tests,
        benches,
        warnings: module.warnings,
        user_drops,
        bench_drops,
        vtables,
        dyn_layouts,
        uses_dyn: module.uses_dyn,
        thread_bound: module.thread_bound,
        main_bound: module.main_bound,
        gpu: module.gpu,
        statics: module.statics,
        effects: None,
        noncanonical: module.noncanonical,
        unchecked_unwraps: module.unchecked_unwraps,
        generic_declarations,
        extern_abis: module.extern_abis,
        link_libraries: module.link_libraries,
        link_frameworks: module.link_frameworks,
        weak_symbols: module.weak_symbols,
        compound_assigns: module.compound_assigns,
        objc,
        com: module.com,
    })
}

/// The layout of each vtable key, and the vtables that upcasts reach (A14 Phase 2). A vtable of
/// an upcast's target reuses the slot functions that the source's vtable of the same stored type
/// has for the target's slots, so it needs no new specialization; it is added for every stored
/// type of the source, transitively.
fn dyn_layouts(
    classes: &Classes,
    mut vtables: Vtables,
    upcasts: &BTreeSet<(DynType, DynType)>,
) -> (Vtables, BTreeMap<DynType, DynLayout>) {
    let mut layouts: BTreeMap<DynType, DynLayout> = BTreeMap::new();
    for (key, _) in vtables.keys() {
        layouts.entry(key.clone()).or_default();
    }
    for (source, target) in upcasts {
        layouts
            .entry(source.clone())
            .or_default()
            .upcasts
            .push(target.clone());
        layouts.entry(target.clone()).or_default();
    }
    let mut slots = BTreeMap::new();
    for (key, layout) in &mut layouts {
        let list = classes.dyn_slots(key).unwrap_or_default();
        layout.slots = list.len();
        slots.insert(key.clone(), list);
    }
    loop {
        let mut added = Vec::new();
        for ((key, ty), functions) in &vtables {
            for target in &layouts[key].upcasts {
                if vtables.contains_key(&(target.clone(), ty.clone())) {
                    continue;
                }
                let source = &slots[key];
                let reused = slots[target]
                    .iter()
                    .map(|slot| {
                        let index = source
                            .iter()
                            .position(|candidate| candidate == slot)
                            .expect("an upcast target's slots are the source's");
                        functions[index]
                    })
                    .collect();
                added.push(((target.clone(), ty.clone()), reused));
            }
        }
        if added.is_empty() {
            return (vtables, layouts);
        }
        vtables.extend(added);
    }
}

/// Adds the Drop types that a value of `ty` owns, itself included; borrows and function
/// environments own nothing that their type shows.
fn drop_components(
    ty: &Type,
    types: &TypeContext<'_>,
    seen: &mut BTreeSet<Type>,
    found: &mut BTreeSet<Type>,
) {
    let mut pending = vec![ty.clone()];
    while let Some(ty) = pending.pop() {
        if !seen.insert(ty.clone()) {
            continue;
        }
        if ty.has_user_drop(types) {
            found.insert(ty.clone());
        }
        match &ty {
            Type::Record(id, arguments) => pending.extend(types.record_fields(*id, arguments)),
            Type::Union(id, arguments) => {
                pending.extend(types.union_payloads(*id, arguments).into_iter().flatten())
            }
            Type::Tuple(elements) => pending.extend(elements.iter().cloned()),
            Type::Array(element)
            | Type::List(element)
            | Type::Vec(element)
            | Type::Once(element) => pending.push((**element).clone()),
            // The last strong pointer drops the shared value (C10).
            Type::Shared(element, kind) if !kind.weak() => pending.push((**element).clone()),
            _ => {}
        }
    }
}

struct Specializer<'a> {
    templates: Vec<CheckedFunction>,
    classes: &'a Classes,
    names: &'a Names,
    types: TypeContext<'a>,
    keys: BTreeMap<(usize, Vec<Type>), usize>,
    requests: Vec<(usize, Vec<Type>)>,
    functions: Vec<CheckedFunction>,
    intrinsics: BTreeMap<(usize, usize, Type), usize>,
    arithmetic_adapters: BTreeMap<(usize, usize, Type), usize>,
    to_strings: BTreeMap<Type, usize>,
    /// A26: the function that shows each anonymous union inside a collection, with quoted members.
    quoted_displays: BTreeMap<Type, usize>,
    /// A14: the slot functions of each vtable, by vtable key and stored type.
    vtables: Vtables,
    /// A14 Phase 2: the upcasts between distinct vtable keys, as (source, target).
    upcasts: BTreeSet<(DynType, DynType)>,
    /// The origin that helpers generated for the function being instantiated inherit.
    current: FunctionOrigin,
    base_count: usize,
    limits: SpecializationLimits,
    /// For each request: the request whose instantiation made it, and the size of its types.
    lineage: Vec<(Option<usize>, usize)>,
    /// The request being instantiated.
    instantiating: Option<usize>,
}

impl Specializer<'_> {
    fn request(&mut self, id: usize, types: Vec<Type>, span: Span) -> Result<usize, Diagnostic> {
        for ty in &types {
            require_concrete(ty, span)?;
        }
        let key = (id, types);
        if let Some(id) = self.keys.get(&key) {
            return Ok(*id);
        }
        let size = key
            .1
            .iter()
            .map(|ty| type_size(ty).unwrap_or(usize::MAX))
            .fold(0, usize::saturating_add);
        // How often the instantiations that lead here hold this function at smaller types.
        let mut growth = 0;
        let mut ancestor = self.instantiating;
        for _ in 0..MAX_LINEAGE_WALK {
            let Some(index) = ancestor else {
                break;
            };
            let (parent, ancestor_size) = self.lineage[index];
            growth += usize::from(self.requests[index].0 == id && ancestor_size < size);
            ancestor = parent;
        }
        if growth > self.limits.depth {
            return Err(growth_error(&self.templates[id].qualified_name(), span));
        }
        if self.requests.len() >= self.base_count + self.limits.total {
            let advice = if growth > 0 {
                format!(
                    "'{}' keeps being specialized at larger types through its own calls, so make the recursive call use the same types",
                    self.templates[id].qualified_name()
                )
            } else {
                "call them at fewer distinct types, or use 'dyn' for values of many types"
                    .to_owned()
            };
            return Err(Diagnostic::of(
                DiagnosticKind::SpecializationLimit,
                format!(
                    "more than {} specializations of generic functions; {advice}",
                    self.limits.total
                ),
                span,
            ));
        }
        let next = self.requests.len();
        self.requests.push(key.clone());
        self.keys.insert(key, next);
        self.lineage.push((self.instantiating, size));
        Ok(next)
    }

    fn instantiate(
        &mut self,
        id: usize,
        types: &[Type],
        instance: usize,
    ) -> Result<CheckedFunction, Diagnostic> {
        let template = &mut self.templates[id];
        let mut function = if template.type_parameters.is_empty() {
            let body = std::mem::replace(&mut template.body, TypedExpr::error(template.span));
            CheckedFunction {
                body,
                ..template.clone()
            }
        } else {
            template.clone()
        };
        let substitutions: BTreeMap<_, _> = function
            .type_parameters
            .iter()
            .cloned()
            .zip(types.iter().cloned())
            .collect();
        if !types.is_empty() {
            function.name = format!("{}.$mono.{instance}", function.name);
            // The instances of a generic `@cpu` function keep its CPU levels (F08 Phase 3).
            let cpu = function.origin.cpu;
            let pure = function.origin.pure;
            // A20: an instance is checked against the attributes of its declaration.
            let asserts = function.origin.asserts;
            let index_method = function.origin.index_method;
            function.origin = function.origin.generated(instance);
            function.origin.cpu = cpu;
            function.origin.pure = pure;
            function.origin.asserts = asserts;
            function.origin.index_method = index_method;
        }
        for constraint in &function.constraints {
            self.classes.validate(
                &Constraint {
                    class: constraint.class,
                    ty: substitute(&constraint.ty, &substitutions),
                    span: constraint.span,
                },
                &self.types,
            )?;
        }
        for member in &function.members {
            let member = member.substituted(&substitutions, member.span);
            self.member_target(&member)?;
        }
        if !substitutions.is_empty() {
            for parameter in &mut function.parameters {
                parameter.ty = substitute(&parameter.ty, &substitutions);
            }
            function.signature.parameters = function
                .signature
                .parameters
                .iter()
                .map(|ty| substitute(ty, &substitutions))
                .collect();
            function.signature.result = substitute(&function.signature.result, &substitutions);
        }
        validate_size(&function.signature.as_type(), &self.types, function.span)?;
        expression_types(&mut function.body, &mut |ty, span| {
            if !substitutions.is_empty() {
                *ty = substitute(ty, &substitutions);
            }
            require_concrete(ty, span)?;
            validate_size(ty, &self.types, span)?;
            Ok(())
        })?;
        walk(&mut function.body, &mut |expression| {
            if let TypedExprKind::TypeFunction {
                receiver,
                name,
                module,
            } = &expression.kind
            {
                let member = MemberConstraint {
                    receiver: receiver.clone(),
                    name: name.clone(),
                    module: module.clone(),
                    signature: Some(expression.ty.clone()),
                    declared: false,
                    span: expression.span,
                };
                let (id, types) = self.member_target(&member)?;
                expression.kind = TypedExprKind::GenericFunction(id, types);
            }
            Ok(())
        })?;
        for (class, ty, span) in captures(&mut function.body, self.classes, &self.types, |id| {
            self.templates[id].parameters.len()
        })? {
            self.classes.validate(
                &Constraint {
                    class: self.classes.names[class],
                    ty,
                    span,
                },
                &self.types,
            )?;
        }
        self.current = function.origin.generated(instance);
        self.lower_tree(&mut function.body)?;
        function.type_parameters.clear();
        function.constraints.clear();
        function.members.clear();
        Ok(function)
    }

    fn member_target(&self, member: &MemberConstraint) -> Result<(usize, Vec<Type>), Diagnostic> {
        let id = self.names.member_function(
            &member.module,
            &member.receiver,
            &member.name,
            &self.types,
            member.span,
        )?;
        let Some(expected) = &member.signature else {
            return Ok((id, Vec::new()));
        };
        let target = &self.templates[id];
        let mut inference = Inference::default();
        let types: Vec<_> = target
            .type_parameters
            .iter()
            .map(|_| inference.fresh())
            .collect();
        let substitutions = target
            .type_parameters
            .iter()
            .cloned()
            .zip(types.clone())
            .collect();
        let mut actual = substitute(
            &Type::function_with_conventions(
                target.signature.parameters.clone(),
                target.signature.result.clone(),
                Vec::new(),
                target.origin.pure,
            ),
            &substitutions,
        );
        if actual.function_purity() == Some(true) && expected.function_purity() == Some(false) {
            actual.set_function_purity(false);
        }
        inference.unify(&actual, expected, &self.types, member.span)?;
        let types: Vec<_> = types.iter().map(|ty| inference.resolve(ty)).collect();
        for ty in &types {
            require_concrete(ty, member.span)?;
        }
        Ok((id, types))
    }

    fn lower_tree(&mut self, expression: &mut TypedExpr) -> Result<(), Diagnostic> {
        // NC03 (D1-A): a direct full-argument call such as `Add.add a b` on a non-intrinsic type
        // borrows its operands directly via `operator_call`, matching `a + b` without a value
        // adapter wrapper or moving `a` and `b`.
        if let TypedExprKind::Call(callee, arguments) = &mut expression.kind
            && let TypedExprKind::Method(class, method, ty) = &callee.kind
            && borrowed_arithmetic_class(&self.classes.declarations[*class].name)
            && !self.classes.intrinsic(*class, ty, &self.types)
            && arguments.len()
                == self.classes.declarations[*class].methods[*method]
                    .signature(expression.span)?
                    .parameters
                    .len()
        {
            let class = *class;
            let method = *method;
            let ty = ty.clone();
            for argument in arguments.iter_mut() {
                self.lower_tree(argument)?;
            }
            let args = std::mem::take(arguments);
            expression.kind = self.operator_call(class, method, &ty, args, expression.span)?;
            return Ok(());
        }
        expression.try_for_each_child_mut(&mut |child| self.lower_tree(child))?;
        self.lower(expression)
    }

    fn lower(&mut self, expression: &mut TypedExpr) -> Result<(), Diagnostic> {
        use TypedExprKind::*;
        let replacement = match &expression.kind {
            Function(FunctionRef::User(id)) => Some(Function(FunctionRef::User(self.request(
                *id,
                Vec::new(),
                expression.span,
            )?))),
            GenericFunction(id, types) => Some(Function(FunctionRef::User(self.request(
                *id,
                types.clone(),
                expression.span,
            )?))),
            Method(class, method, ty) => {
                // F15: a generic function's `Monoid` method gets its concrete receiver only here.
                if self.classes.declarations[*class].name == MONOID_CLASS {
                    if ty.holds_float(&self.types) {
                        return Err(monoid_float(ty, &self.types, expression.span));
                    }
                    if let Some(diag) = monoid_inexact_product(ty, &self.types, expression.span) {
                        return Err(diag);
                    }
                }
                if let Some((function, arguments)) =
                    self.classes
                        .resolved_method(*class, *method, ty, &self.types)
                {
                    let arguments = if self.classes.declarations[*class].arity > 0 {
                        let target = &self.templates[function];
                        let mut inference = Inference::default();
                        let variables: Vec<_> = target
                            .type_parameters
                            .iter()
                            .map(|_| inference.fresh())
                            .collect();
                        let substitutions = target
                            .type_parameters
                            .iter()
                            .cloned()
                            .zip(variables.iter().cloned())
                            .collect();
                        inference.unify(
                            &substitute(&target.signature.as_type(), &substitutions),
                            &expression.ty,
                            &self.types,
                            expression.span,
                        )?;
                        variables.iter().map(|ty| inference.resolve(ty)).collect()
                    } else {
                        arguments
                    };
                    if borrowed_arithmetic_class(&self.classes.declarations[*class].name) {
                        let id = self.borrowed_arithmetic_adapter(
                            *class,
                            *method,
                            ty,
                            function,
                            arguments,
                            expression.span,
                        )?;
                        Some(Function(FunctionRef::User(id)))
                    } else {
                        Some(Function(FunctionRef::User(self.request(
                            function,
                            arguments,
                            expression.span,
                        )?)))
                    }
                } else {
                    // Intrinsic method values get ordinary monomorphic wrappers as well.
                    let id = self.intrinsic_function(*class, *method, ty, expression.span)?;
                    Some(Function(FunctionRef::User(id)))
                }
            }
            Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::DisplayQuoted
                    && !matches!(
                        instance.types[0],
                        Type::String | Type::Utf8String | Type::Char | Type::Utf8Char
                    ) =>
            {
                let class = self.classes.names["Display"];
                let function = if self.classes.anonymous_union(&instance.types[0]) {
                    // A26: the payload keeps its quotes, which `Display.display` drops.
                    let ty = instance.types[0].clone();
                    self.quoted_display_function(&ty, expression.span)?
                } else if let Some((function, arguments)) =
                    self.classes
                        .resolved_method(class, 0, &instance.types[0], &self.types)
                {
                    self.request(function, arguments, expression.span)?
                } else {
                    self.intrinsic_function(class, 0, &instance.types[0], expression.span)?
                };
                Some(Function(FunctionRef::User(function)))
            }
            Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::ToString
                    && !self.classes.intrinsic(
                        self.classes.names["Display"],
                        &instance.types[0],
                        &self.types,
                    ) =>
            {
                Some(Function(FunctionRef::User(
                    self.string_function(&instance.types[0], expression.span)?,
                )))
            }
            Function(FunctionRef::Builtin(instance)) if instance.builtin == Builtin::DynOf => {
                let instance = instance.clone();
                self.dyn_of(&instance, expression.span)?;
                None
            }
            GenericInteger(value, negative) => Some(
                Checker::integer_literal(
                    *value,
                    None,
                    Some(&expression.ty),
                    *negative,
                    expression.span,
                    &self.types,
                )?
                .0,
            ),
            Unary(UnaryOp::Negate, operand)
                if matches!(operand.kind, GenericFloat(_)) && expression.ty.is_rational() =>
            {
                let GenericFloat(value) = &operand.kind else {
                    unreachable!()
                };
                let Type::Rational(bits) = expression.ty else {
                    unreachable!()
                };
                Some(Rational(Box::new(crate::numeric::rational_literal(
                    value,
                    bits,
                    true,
                    expression.span,
                )?)))
            }
            GenericFloat(value) if expression.ty.is_rational() => {
                let Type::Rational(bits) = expression.ty else {
                    unreachable!()
                };
                Some(Rational(Box::new(crate::numeric::rational_literal(
                    value,
                    bits,
                    false,
                    expression.span,
                )?)))
            }
            Unary(UnaryOp::Negate, operand)
                if matches!(operand.kind, GenericFloat(_)) && expression.ty.is_fixed_point() =>
            {
                let GenericFloat(value) = &operand.kind else {
                    unreachable!()
                };
                let (bits, scale) = expression
                    .ty
                    .fixed_point_scale()
                    .expect("specialized fixed-point has concrete scale");
                Some(Int(crate::numeric::fixed_point_literal(
                    value,
                    bits,
                    scale,
                    true,
                    expression.span,
                )?))
            }
            GenericFloat(value) if expression.ty.is_fixed_point() => {
                let (bits, scale) = expression
                    .ty
                    .fixed_point_scale()
                    .expect("specialized fixed-point has concrete scale");
                Some(Int(crate::numeric::fixed_point_literal(
                    value,
                    bits,
                    scale,
                    false,
                    expression.span,
                )?))
            }
            GenericFloat(value) => Some(Float(crate::numeric::float_literal(
                value,
                &expression.ty,
                expression.span,
            )?)),
            Binary(operator, left, right)
                if !matches!(operator, BinaryOp::And | BinaryOp::Or | BinaryOp::Pipe) =>
            {
                let (class, method) = self.classes.operation(Operation::Binary(*operator));
                if self.classes.intrinsic(class, &left.ty, &self.types) {
                    if !(*operator == BinaryOp::Add && left.ty.is_string())
                        && (matches!(left.kind, TypedExprKind::ReferenceOperand(_))
                            || matches!(right.kind, TypedExprKind::ReferenceOperand(_)))
                    {
                        let unwrap_ref_op = |op: &TypedExpr| {
                            if let TypedExprKind::ReferenceOperand(inner) = &op.kind {
                                TypedExpr {
                                    kind: TypedExprKind::Dereference(inner.clone()),
                                    ty: op.ty.clone(),
                                    span: op.span,
                                }
                            } else {
                                op.clone()
                            }
                        };
                        Some(Binary(
                            *operator,
                            Box::new(unwrap_ref_op(left)),
                            Box::new(unwrap_ref_op(right)),
                        ))
                    } else {
                        None
                    }
                } else {
                    Some(self.operator_call(
                        class,
                        method,
                        &left.ty,
                        vec![(**left).clone(), (**right).clone()],
                        expression.span,
                    )?)
                }
            }
            Unary(operator, operand) if *operator != UnaryOp::Not => {
                let (class, method) = self.classes.operation(Operation::Unary(*operator));
                if self.classes.intrinsic(class, &operand.ty, &self.types) {
                    if let TypedExprKind::ReferenceOperand(inner) = &operand.kind {
                        Some(Unary(
                            *operator,
                            Box::new(TypedExpr {
                                kind: TypedExprKind::Dereference(inner.clone()),
                                ty: operand.ty.clone(),
                                span: operand.span,
                            }),
                        ))
                    } else {
                        None
                    }
                } else {
                    Some(self.operator_call(
                        class,
                        method,
                        &operand.ty,
                        vec![(**operand).clone()],
                        expression.span,
                    )?)
                }
            }
            _ => None,
        };
        if let Some(kind) = replacement {
            expression.kind = kind;
        }
        Ok(())
    }

    /// Requests what a `Dyn.of` needs (A14): the vtable of the stored type, or nothing but an
    /// upcast when the value is a dyn value that already dispatches every class of the target
    /// (Phase 2), which keeps its data and switches the vtable.
    #[inline(never)]
    fn dyn_of(&mut self, instance: &BuiltinInstance, span: Span) -> Result<(), Diagnostic> {
        let [value, Type::Dyn(target)] = instance.types.as_slice() else {
            unreachable!("Dyn.of stores a value in a dyn type")
        };
        let key = target.vtable_key();
        // Generic code can store a type that only now turns out to hold borrows.
        if !target.borrowed && value.carries_loans(&self.types) {
            return Err(Diagnostic::of(
                DiagnosticKind::DynHoldsBorrowWithoutRegion,
                format!(
                    "a dyn value without a region cannot hold borrowed data, and {} holds borrows; store an owned value, or name a region, as in 'dyn Shapes.Shape {{r}}'",
                    value.display(&self.types)
                ),
                span,
            ));
        }
        if let Type::Dyn(source) = value
            && self.classes.upcasts(source, target)
        {
            let source = source.vtable_key();
            if source != key {
                self.upcasts.insert((source, key));
            }
            return Ok(());
        }
        if value.reaches_exclusive(&self.types) {
            return Err(Diagnostic::of(
                DiagnosticKind::DynHoldsExclusiveBorrow,
                format!(
                    "a dyn value cannot hold exclusive borrows, and {} holds one; store an owned value",
                    value.display(&self.types)
                ),
                span,
            ));
        }
        if self.vtables.contains_key(&(key.clone(), value.clone())) {
            return Ok(());
        }
        let slots = self
            .classes
            .dyn_slots(&key)
            .map_err(|reason| self.classes.dyn_error(&key, &reason, span))?;
        let mut functions = Vec::with_capacity(slots.len());
        for (class, method) in slots {
            let id = match self
                .classes
                .resolved_method(class, method, value, &self.types)
            {
                Some((function, arguments)) => self.request(function, arguments, span)?,
                // Builtin implementations get ordinary wrappers, as method values do (Phase 2).
                // So do the built-in `Encode` of an anonymous union, whose method has no
                // operation (A26).
                None if self.classes.declarations[class].methods[method]
                    .operation
                    .is_some()
                    || (self.classes.anonymous_union(value)
                        && self.classes.structural(class, value)) =>
                {
                    self.intrinsic_function(class, method, value, span)?
                }
                None => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::NoInstance,
                        no_instance(
                            &type_display(&self.classes.declarations[class].name),
                            value,
                            &self.types,
                        ),
                        span,
                    ));
                }
            };
            functions.push(id);
        }
        self.vtables.insert((key, value.clone()), functions);
        Ok(())
    }

    fn operator_call(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        arguments: Vec<TypedExpr>,
        span: Span,
    ) -> Result<TypedExprKind, Diagnostic> {
        let declaration = &self.classes.declarations[class];
        let borrowed_arith = borrowed_arithmetic_class(&declaration.name)
            && !self.classes.intrinsic(class, ty, &self.types);
        let template_sig = declaration.methods[method].signature(span)?;
        let subs = BTreeMap::from([(declaration.variable.clone(), ty.clone())]);
        let signature = if borrowed_arith {
            Type::function(
                template_sig
                    .parameters
                    .iter()
                    .map(|p| Type::Reference(Box::new(substitute(p, &subs)), false))
                    .collect(),
                substitute(&template_sig.result, &subs),
            )
        } else {
            substitute(&template_sig.as_type(), &subs)
        };
        let id = if self.classes.structural(class, ty) {
            self.intrinsic_function(class, method, ty, span)?
        } else {
            let (function, types) = self
                .classes
                .resolved_method(class, method, ty, &self.types)
                .ok_or_else(|| {
                    Diagnostic::of(
                        DiagnosticKind::NoInstanceForOperator,
                        "no instance for this operator",
                        span,
                    )
                })?;
            self.request(function, types, span)?
        };
        let arguments = if matches!(declaration.name.as_str(), "Eq" | "Ord") || borrowed_arith {
            arguments
                .into_iter()
                .map(|argument| {
                    let arg_ty = argument.ty.clone();
                    let arg_span = argument.span;
                    if let TypedExprKind::ReferenceOperand(inner) = argument.kind {
                        TypedExpr {
                            ty: Type::Reference(Box::new(arg_ty.clone()), false),
                            span: arg_span,
                            kind: TypedExprKind::Borrow(
                                Box::new(TypedExpr {
                                    kind: TypedExprKind::Dereference(inner),
                                    ty: arg_ty,
                                    span: arg_span,
                                }),
                                false,
                            ),
                        }
                    } else {
                        TypedExpr {
                            ty: Type::Reference(Box::new(arg_ty), false),
                            span: arg_span,
                            kind: TypedExprKind::BorrowOperand(Box::new(argument)),
                        }
                    }
                })
                .collect()
        } else {
            arguments
                .into_iter()
                .map(|argument| {
                    if let TypedExprKind::ReferenceOperand(inner) = argument.kind {
                        TypedExpr {
                            kind: TypedExprKind::Dereference(inner),
                            ty: argument.ty,
                            span: argument.span,
                        }
                    } else {
                        argument
                    }
                })
                .collect()
        };
        Ok(TypedExprKind::Call(
            Box::new(TypedExpr {
                kind: TypedExprKind::Function(FunctionRef::User(id)),
                ty: signature,
                span,
            }),
            arguments,
        ))
    }

    /// Value-taking adapter for first-class method values (`let f = Add.add`, partial applications)
    /// of a non-intrinsic borrowed arithmetic instance: receives owned values, borrows them into
    /// the instance method, and drops them on return.
    fn borrowed_arithmetic_adapter(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        target_template: usize,
        target_args: Vec<Type>,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        let key = (class, method, ty.clone());
        if let Some(id) = self.arithmetic_adapters.get(&key) {
            return self.request(*id, Vec::new(), span);
        }
        let declaration = &self.classes.declarations[class];
        let method_decl = &declaration.methods[method];
        let template_sig = method_decl.signature(span)?;
        let subs = BTreeMap::from([(declaration.variable.clone(), ty.clone())]);
        let signature = Signature {
            parameters: template_sig
                .parameters
                .iter()
                .map(|p| substitute(p, &subs))
                .collect(),
            result: substitute(&template_sig.result, &subs),
        };
        let parameters: Vec<_> = signature
            .parameters
            .iter()
            .enumerate()
            .map(|(id, p)| Local {
                id,
                ty: p.clone(),
                name: format!("arg{id}"),
                mutable: false,
                span,
                provenance: Provenance::Generated,
            })
            .collect();
        let borrowed_sig = Type::function(
            signature
                .parameters
                .iter()
                .map(|p| Type::Reference(Box::new(p.clone()), false))
                .collect(),
            signature.result.clone(),
        );
        let callee_kind = if target_args.is_empty() {
            TypedExprKind::Function(FunctionRef::User(target_template))
        } else {
            TypedExprKind::GenericFunction(target_template, target_args)
        };
        let call_args: Vec<_> = parameters
            .iter()
            .map(|local| TypedExpr {
                ty: Type::Reference(Box::new(local.ty.clone()), false),
                span,
                kind: TypedExprKind::BorrowOperand(Box::new(TypedExpr {
                    kind: TypedExprKind::Local(local.id),
                    ty: local.ty.clone(),
                    span,
                })),
            })
            .collect();
        let pure = self.templates[target_template].origin.pure;
        let id = self.templates.len();
        let body = TypedExpr {
            kind: TypedExprKind::Call(
                Box::new(TypedExpr {
                    kind: callee_kind,
                    ty: borrowed_sig,
                    span,
                }),
                call_args,
            ),
            ty: signature.result.clone(),
            span,
        };
        self.templates.push(CheckedFunction {
            read_by_default: Vec::new(),
            module: "$intrinsic".into(),
            region_sources: None,
            callback_contracts: Vec::new(),
            region_slots: None,
            origin: FunctionOrigin {
                pure,
                ..self.current
            },
            name: format!("{}.{}.adapter.{id}", declaration.name, method_decl.name),
            visibility: Visibility::Public,
            exported: false,
            parameters,
            signature,
            body,
            span,
            type_parameters: Vec::new(),
            constraints: Vec::new(),
            members: Vec::new(),
            capture_count: 0,
            is_once: false,
            owned_captures: false,
            contracts: Default::default(),
        });
        self.arithmetic_adapters.insert(key, id);
        self.request(id, Vec::new(), span)
    }

    fn intrinsic_function(
        &mut self,
        class: usize,
        method: usize,
        ty: &Type,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        let key = (class, method, ty.clone());
        if let Some(id) = self.intrinsics.get(&key) {
            return self.request(*id, Vec::new(), span);
        }
        let declaration = &self.classes.declarations[class];
        let method = &declaration.methods[method];
        let template = method.signature(span)?;
        let substitutions = BTreeMap::from([(declaration.variable.clone(), ty.clone())]);
        let signature = Signature {
            parameters: template
                .parameters
                .iter()
                .map(|ty| substitute(ty, &substitutions))
                .collect(),
            result: substitute(&template.result, &substitutions),
        };
        let parameters: Vec<_> = signature
            .parameters
            .iter()
            .enumerate()
            .map(|(id, ty)| Local {
                id,
                ty: ty.clone(),
                name: format!("arg{id}"),
                mutable: false,
                span,
                provenance: Provenance::Generated,
            })
            .collect();
        let argument = |id: usize| {
            Box::new(TypedExpr {
                kind: TypedExprKind::Local(id),
                ty: parameters[id].ty.clone(),
                span,
            })
        };
        let kind = match method.operation {
            // A26 Phase 2: `Encode` and `Decode` have no operation, and only an anonymous union has
            // built-in instances of them.
            None if self.classes.anonymous_union(ty) && self.classes.structural(class, ty) => {
                let arguments: Vec<_> =
                    parameters.iter().map(|local| *argument(local.id)).collect();
                self.union_codec(class, ty, &signature.result, &arguments)?
            }
            None => unreachable!("intrinsic methods have operations"),
            Some(operation)
                if self.classes.anonymous_union(ty) && self.classes.structural(class, ty) =>
            {
                let arguments: Vec<_> =
                    parameters.iter().map(|local| *argument(local.id)).collect();
                self.union_method(class, operation, structural_elements(ty), &arguments)
            }
            Some(Operation::Builtin(Builtin::Display)) if self.classes.structural(class, ty) => {
                let mut values = vec![*argument(0)];
                values.extend(structural_elements(ty).iter().map(|element| TypedExpr {
                    kind: TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                        builtin: Builtin::DisplayQuoted,
                        types: vec![element.clone()],
                    })),
                    ty: Type::function(
                        vec![Type::Reference(Box::new(element.clone()), false)],
                        Type::String,
                    ),
                    span,
                }));
                TypedExprKind::StructuralDisplay(values)
            }
            Some(Operation::Builtin(Builtin::Hash)) if self.classes.structural(class, ty) => {
                let mut values = vec![*argument(0)];
                values.extend(structural_elements(ty).iter().map(|element| TypedExpr {
                    kind: TypedExprKind::Method(class, 0, element.clone()),
                    ty: Type::function(
                        vec![Type::Reference(Box::new(element.clone()), false)],
                        Type::Integer(64, false),
                    ),
                    span,
                }));
                TypedExprKind::StructuralHash(values)
            }
            Some(Operation::Builtin(Builtin::Default)) if matches!(ty, Type::Tuple(_)) => {
                let Type::Tuple(elements) = ty else {
                    unreachable!()
                };
                TypedExprKind::Tuple(
                    elements
                        .iter()
                        .map(|element| TypedExpr {
                            ty: element.clone(),
                            span,
                            kind: TypedExprKind::Call(
                                Box::new(TypedExpr {
                                    kind: TypedExprKind::Method(class, 0, element.clone()),
                                    ty: Type::function(Vec::new(), element.clone()),
                                    span,
                                }),
                                Vec::new(),
                            ),
                        })
                        .collect(),
                )
            }
            Some(Operation::Binary(operator)) if self.classes.structural(class, ty) => {
                let mut values = vec![*argument(0), *argument(1)];
                for element in structural_elements(ty) {
                    let borrowed = Type::Reference(Box::new(element.clone()), false);
                    for operation in std::iter::once(BinaryOp::Equal)
                        .chain((class == self.classes.names["Ord"]).then_some(operator))
                    {
                        let (class, method) = self.classes.operation(Operation::Binary(operation));
                        values.push(TypedExpr {
                            kind: TypedExprKind::Method(class, method, element.clone()),
                            ty: Type::function(
                                vec![borrowed.clone(), borrowed.clone()],
                                Type::Bool,
                            ),
                            span,
                        });
                    }
                }
                TypedExprKind::StructuralCompare(operator, values)
            }
            Some(Operation::Binary(operator)) => {
                let operand = |index| {
                    let value = argument(index);
                    if matches!(binary_class(operator), "Eq" | "Ord") {
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Dereference(value),
                            ty: ty.clone(),
                            span,
                        })
                    } else {
                        value
                    }
                };
                TypedExprKind::Binary(operator, operand(0), operand(1))
            }
            Some(Operation::Unary(operator)) => TypedExprKind::Unary(operator, argument(0)),
            Some(Operation::Builtin(builtin)) => TypedExprKind::Call(
                Box::new(TypedExpr {
                    kind: TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                        builtin,
                        types: vec![ty.clone()],
                    })),
                    ty: signature.as_type(),
                    span,
                }),
                parameters.iter().map(|local| *argument(local.id)).collect(),
            ),
        };
        let id = self.templates.len();
        let body = TypedExpr {
            kind,
            ty: signature.result.clone(),
            span,
        };
        self.templates.push(CheckedFunction {
            read_by_default: Vec::new(),
            module: "$intrinsic".into(),
            region_sources: None,
            callback_contracts: Vec::new(),
            region_slots: None,
            origin: self.current,
            name: format!("{}.{}.{id}", declaration.name, method.name),
            visibility: Visibility::Public,
            exported: false,
            parameters,
            signature,
            body,
            span,
            type_parameters: Vec::new(),
            constraints: Vec::new(),
            members: Vec::new(),
            capture_count: 0,
            is_once: false,
            owned_captures: false,
            contracts: Default::default(),
        });
        self.intrinsics.insert(key, id);
        self.request(id, Vec::new(), span)
    }

    /// The body of a method of the built-in instance of an anonymous union with `members` (A26,
    /// D6), for the parameters `arguments`, which are references to the union. The body is ordinary
    /// typed IR, so every later stage reads it as a function of the program:
    ///
    /// - `Display.display`: the text of the payload, by the member's `Display.display`.
    /// - `Hash.hash`: the stream of a derived union, `0x55`, the position of the member, the hash of
    ///   the payload (`derive::Build::union`).
    /// - `==` and `!=`: values of different members are different; values of one member compare by
    ///   the member's `==`.
    /// - `<`, `<=`, `>`, `>=`: values of different members compare by the positions of the members;
    ///   values of one member compare by the member's operator.
    fn union_method(
        &self,
        class: usize,
        operation: Operation,
        members: &[Type],
        arguments: &[TypedExpr],
    ) -> TypedExprKind {
        use anonymous_union::{by_member, member_call, tag_behind};
        let span = arguments[0].span;
        let typed = |kind, ty| TypedExpr { kind, ty, span };
        let method = |class: usize, method: usize, member: &Type, arity: usize, result: Type| {
            let borrowed = Type::Reference(Box::new(member.clone()), false);
            typed(
                TypedExprKind::Method(class, method, member.clone()),
                Type::function(vec![borrowed; arity], result),
            )
        };
        let body = match operation {
            Operation::Builtin(Builtin::Display) => {
                by_member(&arguments[0], members, |case, member| {
                    let display = method(class, 0, member, 1, Type::String);
                    member_call(display, arguments, member, case)
                })
            }
            Operation::Builtin(Builtin::Hash) => {
                let word = Type::Integer(64, false);
                let mix = |state: TypedExpr, value: TypedExpr| {
                    let function = typed(
                        TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                            builtin: Builtin::HashMix,
                            types: Vec::new(),
                        })),
                        Type::function(vec![word.clone(), word.clone()], word.clone()),
                    );
                    typed(
                        TypedExprKind::Call(Box::new(function), vec![state, value]),
                        word.clone(),
                    )
                };
                let number = |value: u128| typed(TypedExprKind::Int(value), word.clone());
                by_member(&arguments[0], members, |case, member| {
                    let start = mix(
                        mix(number(HASH_OFFSET), number(UNION_HASH_TAG)),
                        number(case as u128),
                    );
                    let hash = method(class, 0, member, 1, word.clone());
                    mix(start, member_call(hash, arguments, member, case))
                })
            }
            Operation::Binary(operator) => {
                // `!=` is the negation of `==`, as it is for a tuple and for a derived instance.
                let compared = if operator == BinaryOp::NotEqual {
                    BinaryOp::Equal
                } else {
                    operator
                };
                let (member_class, member_method) =
                    self.classes.operation(Operation::Binary(compared));
                let same = by_member(&arguments[0], members, |case, member| {
                    let compare = method(member_class, member_method, member, 2, Type::Bool);
                    let result = member_call(compare, arguments, member, case);
                    if operator == BinaryOp::NotEqual {
                        typed(
                            TypedExprKind::Unary(UnaryOp::Not, Box::new(result)),
                            Type::Bool,
                        )
                    } else {
                        result
                    }
                });
                let tags = |operator| {
                    typed(
                        TypedExprKind::Binary(
                            operator,
                            Box::new(tag_behind(&arguments[0])),
                            Box::new(tag_behind(&arguments[1])),
                        ),
                        Type::Bool,
                    )
                };
                let different = match operator {
                    BinaryOp::Equal => typed(TypedExprKind::Bool(false), Type::Bool),
                    BinaryOp::NotEqual => typed(TypedExprKind::Bool(true), Type::Bool),
                    _ => tags(operator),
                };
                typed(
                    TypedExprKind::If {
                        condition: Box::new(tags(BinaryOp::Equal)),
                        then_branch: Box::new(same),
                        else_branch: Box::new(different),
                    },
                    Type::Bool,
                )
            }
            Operation::Builtin(_) | Operation::Unary(_) => {
                unreachable!(
                    "an anonymous union has structural instances of Eq, Ord, Hash and Display only"
                )
            }
        };
        body.kind
    }

    /// The body of `Encode.encode` or `Decode.decode` of the anonymous union `ty` (A26 Phase 2,
    /// D7), whose methods have no operation: typed IR like the bodies of `union_method`.
    ///
    /// - `Encode.encode`: the JSON of the payload by the member's `Encode.encode`, with no tag.
    /// - `Decode.decode`: the member that reads the kind of the JSON value
    ///   (`anonymous_union::decode_body`). The constraint `Decode<ty>` was checked for these types:
    ///   where the union is written when the kinds of its members are known there, otherwise
    ///   where its type variables are known (`Classes::settle`). The kinds are read again here;
    ///   should that ever fail, the union gets a diagnostic and never a body that picks a member.
    fn union_codec(
        &self,
        class: usize,
        ty: &Type,
        result: &Type,
        arguments: &[TypedExpr],
    ) -> Result<TypedExprKind, Diagnostic> {
        let span = arguments[0].span;
        let members = structural_elements(ty);
        if self.classes.declarations[class].name == "Encode" {
            let body = anonymous_union::by_member(&arguments[0], members, |case, member| {
                let encode = TypedExpr {
                    kind: TypedExprKind::Method(class, 0, member.clone()),
                    ty: Type::function(
                        vec![Type::Reference(Box::new(member.clone()), false)],
                        result.clone(),
                    ),
                    span,
                };
                anonymous_union::member_call(encode, arguments, member, case)
            });
            return Ok(body.kind);
        }
        let kinds = match self.classes.decode_members(ty, &self.types) {
            Ok(Some(kinds)) => kinds,
            Ok(None) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::NoInstance,
                    no_instance("Decode", ty, &self.types),
                    span,
                ));
            }
            Err(message) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::AnonymousUnionDecodeOverlap,
                    message,
                    span,
                ));
            }
        };
        Ok(
            anonymous_union::decode_body(&arguments[0], ty, result, &kinds, class, &self.types)?
                .kind,
        )
    }

    /// The function that shows a value of the anonymous union `ty` inside a collection, a tuple or
    /// a derived instance (A26): the payload by the member's `DisplayQuoted`, so that a string
    /// member reads `"one"` there and `one` by itself (`Display.display`, `union_method`). The two
    /// functions differ, so this one has a cache of its own.
    fn quoted_display_function(&mut self, ty: &Type, span: Span) -> Result<usize, Diagnostic> {
        if let Some(id) = self.quoted_displays.get(ty) {
            return self.request(*id, Vec::new(), span);
        }
        let borrowed = Type::Reference(Box::new(ty.clone()), false);
        let parameter = Local {
            id: 0,
            ty: borrowed.clone(),
            name: "arg0".into(),
            mutable: false,
            span,
            provenance: Provenance::Generated,
        };
        let argument = TypedExpr {
            kind: TypedExprKind::Local(0),
            ty: borrowed.clone(),
            span,
        };
        let body =
            anonymous_union::by_member(&argument, structural_elements(ty), |case, member| {
                let quoted = TypedExpr {
                    kind: TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                        builtin: Builtin::DisplayQuoted,
                        types: vec![member.clone()],
                    })),
                    ty: Type::function(
                        vec![Type::Reference(Box::new(member.clone()), false)],
                        Type::String,
                    ),
                    span,
                };
                anonymous_union::member_call(quoted, std::slice::from_ref(&argument), member, case)
            });
        let id = self.templates.len();
        self.templates.push(CheckedFunction {
            read_by_default: Vec::new(),
            module: "$intrinsic".into(),
            region_sources: None,
            callback_contracts: Vec::new(),
            region_slots: None,
            origin: self.current,
            name: format!("Display.display_quoted.{id}"),
            visibility: Visibility::Public,
            exported: false,
            parameters: vec![parameter],
            signature: Signature {
                parameters: vec![borrowed],
                result: Type::String,
            },
            body,
            span,
            type_parameters: Vec::new(),
            constraints: Vec::new(),
            members: Vec::new(),
            capture_count: 0,
            is_once: false,
            owned_captures: false,
            contracts: Default::default(),
        });
        self.quoted_displays.insert(ty.clone(), id);
        self.request(id, Vec::new(), span)
    }

    fn string_function(&mut self, ty: &Type, span: Span) -> Result<usize, Diagnostic> {
        if let Some(id) = self.to_strings.get(ty) {
            return self.request(*id, Vec::new(), span);
        }
        let parameter = Local {
            id: 0,
            ty: ty.clone(),
            name: "value".into(),
            mutable: false,
            span,
            provenance: Provenance::Generated,
        };
        let borrowed = Type::Reference(Box::new(ty.clone()), false);
        let body = TypedExpr {
            kind: TypedExprKind::Call(
                Box::new(TypedExpr {
                    kind: TypedExprKind::Method(self.classes.names["Display"], 0, ty.clone()),
                    ty: Type::function(vec![borrowed.clone()], Type::String),
                    span,
                }),
                vec![TypedExpr {
                    kind: TypedExprKind::Borrow(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Local(0),
                            ty: ty.clone(),
                            span,
                        }),
                        false,
                    ),
                    ty: borrowed,
                    span,
                }],
            ),
            ty: Type::String,
            span,
        };
        let id = self.templates.len();
        self.templates.push(CheckedFunction {
            read_by_default: Vec::new(),
            module: "$builtin".into(),
            region_sources: None,
            callback_contracts: Vec::new(),
            region_slots: None,
            origin: self.current,
            name: format!("to_string.{id}"),
            visibility: Visibility::Private,
            exported: false,
            parameters: vec![parameter],
            signature: Signature {
                parameters: vec![ty.clone()],
                result: Type::String,
            },
            body,
            span,
            type_parameters: Vec::new(),
            constraints: Vec::new(),
            members: Vec::new(),
            capture_count: 0,
            is_once: false,
            owned_captures: false,
            contracts: Default::default(),
        });
        self.to_strings.insert(ty.clone(), id);
        self.request(id, Vec::new(), span)
    }
}

/// The start of every hash stream, the FNV-1a offset basis (`llvm_hash::OFFSET`, `derive::Build::hash_start`).
const HASH_OFFSET: u128 = 14695981039346656037;

/// The tag of a union in the hash stream (`derive::Build::union`).
const UNION_HASH_TAG: u128 = 0x55;

/// The types whose instances make the structural instance of `ty` (`Classes::structural`): the
/// element of an array or a list, the elements of a tuple, the members of an anonymous union.
fn structural_elements(ty: &Type) -> &[Type] {
    match ty {
        Type::Array(element) | Type::List(element) => std::slice::from_ref(element.as_ref()),
        Type::Tuple(elements) => elements,
        Type::Union(_, members) => members,
        _ => unreachable!("only a type with a structural instance has structural elements"),
    }
}

/// Whether `ty` is an instance of the builtin class named `class` by a rule that reads the type
/// alone (`Ord`, `Float`, `Numeric`, ...). `None` for the classes whose rule needs the type
/// context (`Copy`, `Capture`, `Send`, `Sync`) and for names that are no such class. The checker
/// (`Classes::intrinsic`) and `kg find` share it.
pub(crate) fn builtin_instance_by_type(class: &str, ty: &Type) -> Option<bool> {
    Some(match class {
        "Add" => ty.is_numeric() || ty.is_string(),
        "Sub" | "Mul" | "Div" | "Numeric" => ty.is_numeric(),
        "Ord" => ty.is_numeric() || ty.is_string() || matches!(ty, Type::Char | Type::Utf8Char),
        "Rem" => ty.is_integer() || ty.is_fixed_point() || ty.is_rational(),
        "Bits" | "Integer" => ty.is_integer(),
        "Pow" => ty.is_integer() || matches!(ty, Type::Binary(32 | 64)),
        "SignedInteger" => matches!(ty, Type::Integer(_, true)),
        "UnsignedInteger" => matches!(ty, Type::Integer(_, false)),
        "Neg" => {
            ty.is_float()
                || ty.is_fixed_point()
                || ty.is_rational()
                || matches!(ty, Type::Integer(_, true))
        }
        "Float" => ty.is_float(),
        "Elementary" => matches!(ty, Type::Binary(32 | 64)),
        "Eq" => ty.is_scalar() || ty.is_string() || *ty == Type::Unit,
        "AtomicValue" => matches!(ty, Type::Integer(8 | 16 | 32 | 64, _) | Type::Bool),
        "Display" => {
            ty.is_numeric()
                || ty.is_string()
                || matches!(ty, Type::Bool | Type::Unit | Type::Char | Type::Utf8Char)
        }
        "Parse" => ty.is_numeric() || matches!(ty, Type::Bool | Type::Char | Type::Utf8Char),
        "Hash" => ty.is_scalar() || ty.is_string() || matches!(ty, Type::Unit),
        "Default" => {
            ty.is_scalar()
                || ty.is_string()
                || matches!(ty, Type::Unit | Type::Array(_) | Type::List(_))
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{SpecializationLimits, TEST_LIMITS, specialization_limits};

    /// Limits small enough to reach in a debug test; `tests/e2e.mjs` reaches the real ones.
    const SMALL: SpecializationLimits = SpecializationLimits {
        total: 64,
        depth: 3,
    };

    fn analyze_within(sources: &[(&str, &str)]) -> Result<(), (&'static str, String)> {
        TEST_LIMITS.set(Some(SMALL));
        let result = crate::analyze_modules(sources);
        TEST_LIMITS.set(None);
        result.map(|_| ()).map_err(|error| {
            let data = error.into_data();
            (data.code, data.message)
        })
    }

    /// A program with exactly the limit of specializations, then one more. The std modules,
    /// `HashMap` and `HashSet` among them, are loaded but specialize nothing on their own.
    fn reaches_the_specialization_limit() {
        use std::fmt::Write;
        let mut source = String::from("def id :: 'a -> 'a\nfn id x = x\n");
        for index in 0..SMALL.total {
            writeln!(
                source,
                "record R{index} {{ value: i8 }}\nfn f{index}(x: R{index}) -> R{index} {{ id x }}"
            )
            .unwrap();
        }
        assert_eq!(analyze_within(&[("Main", &source)]), Ok(()));
        source.push_str("fn extra(x: [i8]) -> [i8] { id x }");
        let (code, message) = analyze_within(&[("Main", &source)]).unwrap_err();
        assert_eq!(code, "E1017");
        assert_eq!(
            message,
            "more than 64 specializations of generic functions; call them at fewer distinct types, or use 'dyn' for values of many types"
        );
    }

    /// PB08 O3: `matching_instance` tries the instances of a class in order and drops the error
    /// of each one that does not unify; a successful analysis writes no mismatch message.
    #[test]
    fn instance_trials_write_no_mismatch_message() {
        let texts = || super::MISMATCH_TEXTS.with(std::cell::Cell::get);
        let before = texts();
        crate::analyze(
            "record Box<'a> { value: 'a }\nclass Size<'a> { def size :: ref 'a -> i64 }\n\
            instance Size<'a> => Size<Box<'a>> { fn size value = Size.size (ref value.value) }\n\
            instance Size<string> { fn size value = value.length }\ninstance Size<[i32]> { fn size value = Array.length value }\n\
            record Point { x: i64, label: string } deriving (Eq, Ord, Display)\n\
            let boxed = Box { value: Box { value: \"abc\" } }\nlet items = [1, 2, 3]\n\
            let p = Point { x: 1, label: \"p\" }\nlet q = Point { x: 2, label: \"q\" }\n\
            let order = if p < q then 1 else 0\nlet shown = Display.display (ref p)\n\
            Size.size (ref boxed) + Size.size (ref items) + order + shown.length",
        )
        .unwrap();
        assert_eq!(
            texts(),
            before,
            "a successful analysis wrote mismatch messages"
        );
        // A reported mismatch still has its message.
        let error = crate::analyze("let x: i64 = \"text\"\nx").unwrap_err();
        assert_eq!(error.code, "E1003", "{error:?}");
        assert!(texts() > before);
    }

    /// PB08 O3: a quiet inference decides every unification as one that writes its messages: the
    /// same result, the same code, kind and span of an error, the same solutions. Only the message
    /// of an `E1003` is left empty.
    #[test]
    fn quiet_inference_unifies_like_the_loud_one() {
        use super::Inference;
        use crate::check::Type;
        use crate::diagnostic::Span;
        let module = crate::analyze(
            "record Pair<'a> { first: 'a }\nunion Choice<'a> = Picked of 'a | Neither\n\
            let p = Pair { first: 1 }\nlet c: Choice<i64> = Neither\np.first",
        )
        .unwrap();
        let types = module.types();
        let pair = module
            .records
            .iter()
            .position(|record| record.name == "Main.Pair")
            .unwrap();
        let choice = module
            .unions
            .iter()
            .position(|union| union.name == "Main.Choice")
            .unwrap();
        let infer = Type::Infer;
        let array = |ty| Type::Array(Box::new(ty));
        let record = |arguments: Vec<Type>| Type::Record(pair, arguments.into());
        let union = |arguments: Vec<Type>| Type::Union(choice, arguments.into());
        let fixed = |ty, length| Type::FixedArray(Box::new(ty), Box::new(Type::Length(length)));
        let tuple = Type::Tuple;
        let cases = [
            (Type::I64, Type::I64),
            (Type::I64, Type::Bool),
            (infer(0), array(Type::I64)),
            (array(infer(0)), array(Type::String)),
            (array(Type::I64), Type::List(Box::new(Type::I64))),
            (
                tuple(vec![Type::I64, infer(1)]),
                tuple(vec![Type::I64, Type::Bool]),
            ),
            (
                tuple(vec![Type::I64, Type::I64]),
                tuple(vec![Type::I64, Type::Bool]),
            ),
            (record(vec![Type::I64]), record(vec![Type::Bool])),
            (record(vec![infer(0)]), record(vec![Type::Bool])),
            (
                record(vec![tuple(vec![infer(0), Type::I64])]),
                record(vec![tuple(vec![Type::Bool, Type::Bool])]),
            ),
            (
                union(vec![array(Type::I64)]),
                union(vec![array(Type::Bool)]),
            ),
            (union(vec![infer(1)]), record(vec![infer(1)])),
            (fixed(Type::I64, 3), fixed(Type::I64, 4)),
            (fixed(infer(0), 2), fixed(Type::Bool, 2)),
            (fixed(Type::I64, 2), fixed(Type::Bool, 2)),
            (infer(0), array(infer(0))),
            (
                Type::function(vec![Type::I64], Type::Bool),
                Type::function(vec![Type::I64], Type::I64),
            ),
            (
                Type::function(vec![infer(0)], infer(1)),
                Type::function(vec![Type::String], Type::Unit),
            ),
            (
                Type::Reference(Box::new(Type::I64), false),
                Type::Reference(Box::new(Type::I64), true),
            ),
        ];
        let (mut unified, mut failed) = (0, 0);
        for (actual, expected) in &cases {
            let run = |mut inference: Inference| {
                let variables = [inference.fresh(), inference.fresh()];
                let result = inference.unify(actual, expected, &types, Span::default());
                (
                    result,
                    variables.map(|variable| inference.resolve(&variable)),
                )
            };
            let (loud, loud_solutions) = run(Inference::default());
            let (quiet, quiet_solutions) = run(Inference::quiet());
            let case = format!("{actual:?} and {expected:?}");
            assert_eq!(quiet_solutions, loud_solutions, "{case}");
            match (loud, quiet) {
                (Ok(()), Ok(())) => unified += 1,
                (Err(loud), Err(quiet)) => {
                    failed += 1;
                    assert_eq!(
                        (quiet.code, quiet.kind, quiet.span),
                        (loud.code, loud.kind, loud.span),
                        "{case}"
                    );
                    if loud.code == "E1003" {
                        assert!(!loud.message.is_empty(), "{case}");
                        assert!(quiet.message.is_empty(), "{case}: {}", quiet.message);
                    } else {
                        assert_eq!(quiet.message, loud.message, "{case}");
                    }
                }
                (loud, quiet) => panic!("{case}: {loud:?} but quietly {quiet:?}"),
            }
        }
        assert!(unified >= 5 && failed >= 10, "{unified} {failed}");
    }

    /// Analyzes each of `programs` on `threads` threads (`Parallelism::eager`: every stage with two
    /// items or more runs on workers) while `matching_instance` compares its trials, and returns how
    /// many trials it compared and how many of them the index narrowed. Every program must check.
    fn compared_instance_trials(programs: &[&[(&str, &str)]], threads: usize) -> (usize, usize) {
        use crate::check::ModuleOrigin;
        use crate::parallel::COMPARE_INSTANCE_TRIALS;
        use std::sync::atomic::Ordering::Relaxed;
        /// The tests that compare take turns, so that the counts are theirs alone.
        static COMPARING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        /// Turns the switch off again, also when an analysis panics.
        struct Off;
        impl Drop for Off {
            fn drop(&mut self) {
                COMPARE_INSTANCE_TRIALS.set(false);
            }
        }
        let _turn = COMPARING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = super::COMPARED_INSTANCE_TRIALS.load(Relaxed);
        let indexed_before = super::INDEXED_INSTANCE_TRIALS.load(Relaxed);
        COMPARE_INSTANCE_TRIALS.set(true);
        let off = Off;
        let results: Vec<_> = programs
            .iter()
            .map(|sources| {
                let std = crate::stdlib::sources_for(sources.iter().map(|(_, text)| *text));
                let inputs: Vec<_> = sources
                    .iter()
                    .map(|(path, text)| (*path, *text, ModuleOrigin::User))
                    .chain(
                        std.iter()
                            .map(|(path, text)| (*path, *text, ModuleOrigin::Std)),
                    )
                    .map(|(path, text, origin)| crate::SourceInput {
                        path,
                        text,
                        origin,
                        namespace: "",
                        edition: crate::syntax::Edition::LATEST,
                        package: None,
                    })
                    .collect();
                crate::analyze_inputs_with(
                    &inputs,
                    None,
                    None,
                    crate::parallel::Parallelism::eager(threads),
                )
            })
            .collect();
        drop(off);
        for (sources, result) in programs.iter().zip(results) {
            if let Err(errors) = result {
                panic!("{}: {errors:?}", sources[0].1.lines().next().unwrap_or(""));
            }
        }
        (
            super::COMPARED_INSTANCE_TRIALS.load(Relaxed) - before,
            super::INDEXED_INSTANCE_TRIALS.load(Relaxed) - indexed_before,
        )
    }

    /// PB08 O3 and O3(b): the indexed quiet trials of `matching_instance` choose the same instance
    /// and the same types as trying every instance in order, quietly and with messages, in programs
    /// with many instances and in std (a program that names every opt-in module loads all of it).
    /// The comparison reaches the workers of the parallel stages: it compares as many trials on 8
    /// threads as on 1.
    #[test]
    fn quiet_instance_trials_choose_like_loud_ones() {
        let every_std = format!(
            "// {}\n0\n",
            crate::stdlib::OPT_IN
                .iter()
                .map(|module| module.module)
                .collect::<Vec<_>>()
                .join(" ")
        );
        let programs: [&[(&str, &str)]; 15] = [
            &[(
                "Main.tz",
                include_str!("../tests/fixtures/in_place_writes/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../tests/fixtures/user_drop/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../tests/fixtures/string_interpolation/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../tests/fixtures/generic_records/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../tests/fixtures/text_user_instance/Main.tz"),
            )],
            &[("Main.tz", include_str!("../tests/fixtures/monoid/Main.tz"))],
            &[(
                "Main.tz",
                include_str!("../tests/fixtures/display_parse/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../tests/fixtures/hash_map/Main.tz"),
            )],
            &[("Main.tz", include_str!("../tests/fixtures/json/Main.tz"))],
            &[
                (
                    "Main.tz",
                    include_str!("../tests/fixtures/typeclasses/Main.tz"),
                ),
                (
                    "Traits.tt",
                    include_str!("../tests/fixtures/typeclasses/Traits.tt"),
                ),
            ],
            &[
                (
                    "Main.tz",
                    include_str!("../tests/fixtures/dyn_dispatch/Main.tz"),
                ),
                (
                    "Shapes.tt",
                    include_str!("../tests/fixtures/dyn_dispatch/Shapes.tt"),
                ),
            ],
            &[
                (
                    "Main.tz",
                    include_str!("../tests/fixtures/polymorphism/Main.tz"),
                ),
                (
                    "Classes.tt",
                    include_str!("../tests/fixtures/polymorphism/Classes.tt"),
                ),
                (
                    "Geometry.tz",
                    include_str!("../tests/fixtures/polymorphism/Geometry.tz"),
                ),
            ],
            &[("Main.tz", every_std.as_str())],
            // Applications of type constructors and anonymous unions, which try every instance.
            &[
                (
                    "Main.tz",
                    include_str!("../tests/fixtures/higher_kinds/Main.tz"),
                ),
                (
                    "Instances.tz",
                    include_str!("../tests/fixtures/higher_kinds/Instances.tz"),
                ),
                (
                    "Traits.tt",
                    include_str!("../tests/fixtures/higher_kinds/Traits.tt"),
                ),
            ],
            &[(
                "Main.tz",
                include_str!("../tests/fixtures/anonymous_unions/Main.tz"),
            )],
        ];
        let (compared, indexed) = compared_instance_trials(&programs, 1);
        eprintln!("compared {compared} instance trials, {indexed} of them indexed");
        assert!(compared > 1000, "{compared}");
        // Nearly every trial is indexed, and the rest try every instance.
        assert!(
            compared / 10 * 9 < indexed && indexed < compared,
            "{indexed} of {compared}"
        );
        assert_eq!(
            compared_instance_trials(&programs, 8),
            (compared, indexed),
            "on 8 threads"
        );
    }

    /// PB08 O3(b): heads of every kind of outermost constructor, a function head, a variable head
    /// that unifies with every type, and a generic body whose type is a variable: the indexed trials
    /// choose what trying every instance in order chooses.
    #[test]
    fn instance_index_tries_every_head_that_may_unify() {
        let classes = r#"class Tag<'a> { def tag :: ref 'a -> i64 }
class Any<'a> { def any :: ref 'a -> i64 }
"#;
        let main = r#"record Point { x: i64 }
instance Classes.Tag<i64> { fn tag _ = 1 }
instance Classes.Tag<(i64 * i64)> { fn tag _ = 2 }
instance Classes.Tag<(i64 * i64 * i64)> { fn tag _ = 3 }
instance Classes.Tag<'a> => Classes.Tag<['a]> { fn tag _ = 4 }
instance Classes.Tag<string> { fn tag _ = 5 }
instance Classes.Tag<(i64 -> i64)> { fn tag _ = 6 }
instance Classes.Tag<'a> => Classes.Tag<Maybe<'a>> { fn tag _ = 7 }
instance Classes.Tag<Point> { fn tag _ = 8 }
instance Classes.Tag<bool> { fn tag _ = 9 }

instance Classes.Any<'a> { fn any _ = 10 }

def generic :: Classes.Tag<'b> => own 'b -> i64
fn generic value = Classes.Tag.tag (ref value) + Classes.Any.any (ref value)

let f: i64 -> i64 = \x -> x + 1
let five: i64 = 5
let pair: (i64 * i64) = (1, 2)
let triple: (i64 * i64 * i64) = (1, 2, 3)
let items: [i64] = [1]
let maybe: Maybe<i64> = Some 1
let total = Classes.Tag.tag (ref five) + Classes.Tag.tag (ref pair) + Classes.Tag.tag (ref triple) + Classes.Tag.tag (ref items) + Classes.Tag.tag (ref "s") + Classes.Tag.tag (ref f) + Classes.Tag.tag (ref maybe) + Classes.Tag.tag (ref (Point { x: 1 })) + Classes.Tag.tag (ref true) + Classes.Any.any (ref five) + Classes.Any.any (ref "x") + generic five + generic [true]
total
"#;
        let program: &[(&str, &str)] = &[("Main.tz", main), ("Classes.tt", classes)];
        let (compared, _) = compared_instance_trials(&[program], 1);
        assert!(compared > 20, "{compared}");
        assert_eq!(
            compared_instance_trials(&[program], 8).0,
            compared,
            "on 8 threads"
        );
    }

    #[test]
    fn honors_the_exact_specialization_limit() {
        assert_eq!(
            specialization_limits(),
            SpecializationLimits {
                total: 65_536,
                depth: 32,
            }
        );
        reaches_the_specialization_limit();
    }

    #[test]
    fn hash_containers_leave_the_specialization_budget_to_users() {
        reaches_the_specialization_limit();
    }

    /// D14: `Text.length "abc"` specializes the instance method of `string` and the `String.length` that it calls,
    /// one more than the direct call; the `Text` class that every program loads costs nothing unused.
    #[test]
    fn a_text_method_costs_one_more_specialization_than_the_direct_call() {
        use std::fmt::Write;
        let program = |records: usize, call: &str| {
            let mut source = String::from("def id :: 'a -> 'a\nfn id x = x\n");
            for index in 0..records {
                writeln!(
                    source,
                    "record R{index} {{ value: i8 }}\nfn f{index}(x: R{index}) -> R{index} {{ id x }}"
                )
                .unwrap();
            }
            writeln!(source, "let a = {call}\na").unwrap();
            source
        };
        let total = SMALL.total;
        let direct = program(total - 1, "String.length \"abc\"");
        assert_eq!(analyze_within(&[("Main", &direct)]), Ok(()));
        let one_too_many_direct = program(total, "String.length \"abc\"");
        assert_eq!(
            analyze_within(&[("Main", &one_too_many_direct)])
                .unwrap_err()
                .0,
            "E1017"
        );
        let through_text = program(total - 2, "Text.length \"abc\"");
        assert_eq!(analyze_within(&[("Main", &through_text)]), Ok(()));
        let one_too_many = program(total - 1, "Text.length \"abc\"");
        let (code, _) = analyze_within(&[("Main", &one_too_many)]).unwrap_err();
        assert_eq!(code, "E1017");
    }

    #[test]
    fn stops_type_growing_recursion_before_the_global_limit() {
        let growth = |source: &str| {
            let (code, message) = analyze_within(&[("Main", source)]).unwrap_err();
            assert_eq!(code, "E1017", "{source}");
            message
        };
        // A function that calls itself at types wrapping its type parameter, linearly or not,
        // is rejected when it is first specialized.
        for recursion in ["f [x]", "{ f (ref x, 1); f (ref x, true) }"] {
            let message = growth(&format!(
                "def rec f :: 'a -> unit\nfn rec f x = {recursion}\nf 1"
            ));
            assert_eq!(
                message,
                "polymorphic recursion grows the types of 'Main.f' without bound; make the recursive call use the same types"
            );
        }
        // Growth through another function meets the growth depth along the chain.
        let message =
            growth("def rec f :: 'a -> unit = \\x -> g [x]\nand g :: 'a -> unit = \\x -> f x\nf 1");
        assert!(
            message.starts_with("polymorphic recursion grows the types of 'Main."),
            "{message}"
        );
        // Branching growth through another function meets the global limit first, which names
        // the growing function.
        let message = growth(
            "def rec f :: 'a -> unit = \\x ->\n    g (ref x, 1)\n    g (ref x, true)\n    g (ref x, 1.5)\n    g (ref x, \"s\")\nand g :: 'a -> unit = \\x -> f x\nf 1",
        );
        assert!(
            message.starts_with("more than 64 specializations of generic functions; 'Main."),
            "{message}"
        );
        assert!(
            message.ends_with(
                "' keeps being specialized at larger types through its own calls, so make the recursive call use the same types"
            ),
            "{message}"
        );
        // A call that reaches a fixed point is not growth.
        assert_eq!(
            analyze_within(&[(
                "Main",
                "def rec f :: 'a -> 'b -> unit\nfn rec f x y = f x [x]\nf 1 true"
            )]),
            Ok(())
        );
        // Growth that the instances end needs only finitely many specializations.
        let steps = "class Step<'a> {\n    def step :: 'a -> i64\n}\n";
        let main = "instance Steps.Step<i64> {\n    fn rec step value = f [value]\n}\n\ninstance Steps.Step<[i64]> {\n    fn step values = values.length\n}\n\ndef rec f :: Steps.Step<'a> -> i64 = \\value -> Steps.Step.step value\n\nf 5i64\n";
        assert_eq!(
            analyze_within(&[("Main.tz", main), ("Steps.tt", steps)]),
            Ok(())
        );
    }
}
