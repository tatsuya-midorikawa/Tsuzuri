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

pub(super) fn specialization_limits() -> SpecializationLimits {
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
            let bare = matches!(argument, Type::Variable(name) if index(name).is_some())
                || const_type_expr::is_const_type(argument);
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
    pub computation_builder: bool,
    pub parameter_conventions: Vec<ParameterConvention>,
    pub region_sources: Option<RegionSources>,
    pub explicit_parameters: usize,
    pub variables: Vec<String>,
    pub constraints: Vec<Constraint>,
    pub members: Vec<MemberConstraint>,
    /// Pre-interned canonical `Type::Function` for monomorphic schemes (`variables.is_empty()`),
    /// sharing `Arc<FunctionParameters>` across all call sites (PB39 Phase 2).
    pub interned_type: Option<Type>,
}

impl Scheme {
    pub fn poisoned() -> Self {
        Self {
            signature: Signature {
                parameters: Vec::new(),
                result: Type::Error,
            },
            parameter_conventions: Vec::new(),
            region_sources: None,
            pure: false,
            computation_builder: false,
            explicit_parameters: 0,
            variables: Vec::new(),
            constraints: Vec::new(),
            members: Vec::new(),
            interned_type: None,
        }
    }

    pub fn is_poisoned(&self) -> bool {
        self.signature.result == Type::Error
    }

    pub fn as_type(&self) -> Type {
        if let Some(cached) = &self.interned_type {
            return cached.clone();
        }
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
        if let Type::Variable(name) = ty
            && !const_type_expr::is_const_app_head(name)
        {
            variables.insert(name.clone());
        }
        ty.clone()
    });
    variables.into_iter().collect()
}

pub(super) fn is_unknown(ty: &Type) -> bool {
    match ty {
        Type::Infer(_) => true,
        Type::Variable(name) => {
            !const_type_expr::is_const_app_head(name)
                || name.starts_with(const_type_expr::TRAP_PREFIX)
        }
        _ => const_type_expr::is_open_const_expr(ty),
    }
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
    // E30: a class of a package that shares its namespace is shown as its sources write it, with
    // its package after the instance.
    format!(
        "no instance for {}<{}>{}; {advice}",
        crate::package::without_instance(class),
        ty.display(types),
        crate::package::package_note(class)
    )
}

fn needs_substitution(ty: &Type) -> bool {
    match ty {
        Type::Variable(_) | Type::Application(..) | Type::FnPtr(_) => true,
        Type::Partial(partial) => partial.trailing.iter().any(needs_substitution),
        Type::Array(element)
        | Type::ArrayView(element)
        | Type::FixedPoint(_, element)
        | Type::List(element)
        | Type::Vec(element)
        | Type::Shared(element, _)
        | Type::Once(element)
        | Type::Reference(element, _) => needs_substitution(element),
        Type::FixedArray(element, length) => {
            needs_substitution(element) || needs_substitution(length)
        }
        Type::Tuple(elements) => elements.iter().any(needs_substitution),
        Type::Function(parameters, result) => {
            parameters.iter().any(needs_substitution) || needs_substitution(result)
        }
        Type::Record(_, args) | Type::Union(_, args) => args.iter().any(needs_substitution),
        _ => false,
    }
}

pub(super) fn substitute(ty: &Type, substitutions: &BTreeMap<String, Type>) -> Type {
    if substitutions.is_empty() || !needs_substitution(ty) {
        return ty.clone();
    }
    map_type(ty, &mut |ty| match ty {
        Type::Variable(name) => substitutions
            .get(name)
            .cloned()
            .unwrap_or_else(|| ty.clone()),
        _ => ty.clone(),
    })
}

pub(super) fn substitute_in_place(ty: &mut Type, substitutions: &BTreeMap<String, Type>) {
    if !substitutions.is_empty() && needs_substitution(ty) {
        *ty = substitute(ty, substitutions);
    }
}

pub(super) fn bounded_type(ty: &Type, span: Span) -> Result<(), Diagnostic> {
    if ty.contains_error() {
        return Ok(());
    }
    const_type_expr::validate_evaluated_lengths(ty, span)?;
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
        if const_type_expr::concrete_i64(ty).is_some()
            || const_type_expr::concrete_bool(ty).is_some()
        {
            return true;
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
    /// Open type variables produced for diverging `return` expressions, defaulted to `unit` if unconstrained (B11).
    diverging_defaults: BTreeSet<usize>,
    /// While `Inference::unifies` runs, the variables that `unify` solved, which it opens again.
    trial: Option<Vec<usize>>,
    /// Whether a mismatch has no message: `matching_instance` tries the instances of a class and
    /// drops the error of each one that does not unify, so it writes none of their types (PB08
    /// O3). The code and the span stay, and with them every decision that `unify` makes.
    quiet: bool,
    /// W44: the open types of unsuffixed integer literals and the variables that they were bound
    /// to, so that `literal_sites` is kept for them alone.
    literal_roots: BTreeSet<usize>,
    /// W44: where `unify` gave a variable of `literal_roots` a type that is no variable.
    literal_sites: BTreeMap<usize, Span>,
    /// GC33: type-level constant expressions unified against a non-variable while containing an
    /// open `Type::Infer`, re-checked once arguments and families resolve.
    deferred_consts: Vec<DeferredConst>,
}

#[derive(Clone)]
struct DeferredConst {
    actual: Type,
    expected: Type,
    outer_actual: Option<Type>,
    outer_expected: Option<Type>,
    span: Span,
}

fn has_infer(ty: &Type) -> bool {
    let mut found = false;
    map_type(ty, &mut |sub| {
        found |= matches!(sub, Type::Infer(_));
        sub.clone()
    });
    found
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
    deferred_consts: Vec<DeferredConst>,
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
                if matches!(&**head, Type::Variable(name) if const_type_expr::is_const_app_head(name))
                {
                    if self.trial.is_none()
                        && !self.quiet
                        && (has_infer(&actual) || has_infer(&expected))
                    {
                        self.deferred_consts.push(DeferredConst {
                            actual,
                            expected,
                            outer_actual: None,
                            outer_expected: None,
                            span,
                        });
                        return Ok(());
                    }
                    return Err(self.type_mismatch(
                        span,
                        || self.resolve(&expected).display(types),
                        || self.resolve(&actual).display(types),
                    ));
                }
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
                if self.literal_roots.contains(id) {
                    match ty {
                        Type::Infer(next) => {
                            self.literal_roots.insert(*next);
                        }
                        _ => {
                            self.literal_sites.insert(*id, span);
                        }
                    }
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
                let before = self.deferred_consts.len();
                self.unify(a_scale, b_scale, types, span).map_err(|error| {
                    if error.code == "E1003" {
                        return self.type_mismatch(
                            error.span,
                            || self.resolve(&expected).display(types),
                            || self.resolve(&actual).display(types),
                        );
                    }
                    error
                })?;
                for entry in &mut self.deferred_consts[before..] {
                    entry.outer_actual.get_or_insert_with(|| actual.clone());
                    entry.outer_expected.get_or_insert_with(|| expected.clone());
                }
                return Ok(());
            }
            // Lengths first, so a mismatch reports both array types (A16).
            (Type::FixedArray(a, n), Type::FixedArray(b, m)) => {
                let before = self.deferred_consts.len();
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
                for entry in &mut self.deferred_consts[before..] {
                    entry.outer_actual.get_or_insert_with(|| actual.clone());
                    entry.outer_expected.get_or_insert_with(|| expected.clone());
                }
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
            self.literal_sites.remove(&id);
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
            deferred_consts: self.deferred_consts.clone(),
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
                self.literal_sites.remove(&id);
            }
        }
        self.solutions.truncate(mark.solutions_len);
        self.defaults.retain(|&id, _| id < mark.solutions_len);
        self.diverging_defaults
            .retain(|&id| id < mark.solutions_len);
        // The variables after the mark give their numbers to the next ones.
        self.literal_roots.retain(|&id| id < mark.solutions_len);
        self.literal_sites.retain(|&id, _| id < mark.solutions_len);
        self.deferred_consts = mark.deferred_consts;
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

    /// `default_numeric` with `i32` for the open type of an unsuffixed integer literal, which also
    /// starts to record where that type is decided (W44). The type may be an expected type that is
    /// already bound to an open variable, and `unify` solves that one.
    pub(super) fn integer_literal_default(&mut self, ty: &Type) {
        self.default_numeric(ty, Type::I32);
        if let Type::Infer(root) = self.resolve(ty) {
            self.literal_roots.insert(root);
        }
    }

    pub(super) fn float_literal_default(&mut self, ty: &Type) {
        self.default_numeric(ty, Type::F64);
        if let Type::Infer(root) = self.resolve(ty) {
            self.literal_roots.insert(root);
        }
    }

    /// The span of the `unify` that gave the open type `ty` of an integer literal, or the variable
    /// that it was bound to, a type that is no variable (W44): the expression that decided the
    /// literal's type. `None` when the type is open, or when no `unify` decided it (a default).
    pub(super) fn literal_site(&self, ty: &Type) -> Option<Span> {
        let mut ty = ty;
        while let Type::Infer(id) = ty {
            match self.solutions[*id].as_ref()? {
                next @ Type::Infer(_) => ty = next,
                _ => return self.literal_sites.get(id).copied(),
            }
        }
        None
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

    pub(super) fn fresh_diverging(&mut self) -> Type {
        let ty = self.fresh();
        if let Type::Infer(id) = ty {
            self.diverging_defaults.insert(id);
        }
        ty
    }

    fn apply_defaults(&mut self) {
        for (id, default) in self.defaults.clone() {
            if let Type::Infer(root) = self.resolve(&Type::Infer(id)) {
                self.solutions[root] = Some(default);
            }
        }
        for id in self.diverging_defaults.clone() {
            if let Type::Infer(root) = self.resolve(&Type::Infer(id)) {
                self.solutions[root] = Some(Type::Unit);
            }
        }
    }
}

/// W44: the place of a broken constraint of the integer literal at `literal`: `site`, the
/// expression that decided the literal's type, unless it is unknown, empty, in another source or
/// the literal itself. `None` keeps the literal as the place, with no related location.
fn deciding_site(site: Option<Span>, literal: Span) -> Option<Span> {
    site.filter(|site| site.start < site.end && site.source == literal.source && *site != literal)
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

impl Classes {
    pub(super) fn class_names(&self) -> Vec<String> {
        self.declarations.iter().map(|c| c.name.clone()).collect()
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
    pub(super) names: BTreeMap<String, usize>,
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
    /// C19: built-in 2-argument value-iterator instances (`Iterator<Self, Item>`),
    /// keyed uniquely by `Self`.
    iterator_instances: Vec<IteratorInstanceTemplate>,
    iterator_heads: BTreeMap<Option<HeadKey>, Vec<usize>>,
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
    /// Function IDs of compiler-derived instance methods (`deriving (...)`, A60).
    derived_instance_methods: BTreeSet<usize>,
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

pub(super) struct IteratorInstanceTemplate {
    self_ty: Type,
    item_ty: Type,
    variables: Vec<String>,
    constraints: Vec<Constraint>,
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
pub(crate) const BUILTIN_CLASSES: [&str; 45] = [
    "SimdVector",
    "SimdNumeric",
    "SimdNumeric128",
    "SimdInt",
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
    "Iterator",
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

#[path = "polymorph/classes.rs"]
mod classes;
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

/// Outermost constructor key for instance overlap checking (`Classes::instances`,
/// `register_iterator_instance`). Extends `head_constructor` with types that `Inference::unify`
/// only unifies with the same kind or a variable/application, without changing lookup or literal
/// inference indices that use `head_constructor`.
fn overlap_head(ty: &Type) -> Option<HeadKey> {
    if let Some(key) = head_constructor(ty) {
        return Some(key);
    }
    Some(match ty {
        Type::Dyn(_) => (19, 0),
        Type::Function(_, _) => (20, 0),
        Type::FixedArray(_, _) => (21, 0),
        Type::Handle(_, _) => (22, 0),
        Type::Shared(_, kind) => (
            23,
            match kind {
                SharedKind::Rc => 0,
                SharedKind::RcWeak => 1,
                SharedKind::Arc => 2,
                SharedKind::ArcWeak => 3,
            },
        ),
        Type::Reference(_, mutable) => (24, usize::from(*mutable)),
        Type::Simd(simd) => {
            let width = match simd.width {
                128 => 0,
                256 => 1,
                _ => 2,
            };
            let bits = match simd.bits {
                8 => 0,
                16 => 1,
                32 => 2,
                64 => 3,
                _ => 4,
            };
            let kind = match simd.kind {
                crate::simd::SimdKind::Signed => 0,
                crate::simd::SimdKind::Unsigned => 1,
                crate::simd::SimdKind::Float => 2,
                crate::simd::SimdKind::Mask => 3,
            };
            (25, (width << 5) | (bits << 2) | kind)
        }
        Type::Partial(partial) => match partial.constructor {
            Constructor::Record(id, _) => (26, id),
            Constructor::Union(id, _) => (27, id),
            Constructor::Array => (28, 0),
            Constructor::List => (29, 0),
            Constructor::Vec => (30, 0),
        },
        Type::Variable(_)
        | Type::Infer(_)
        | Type::Application(_, _)
        | Type::Error
        | Type::Length(_)
        | Type::ArrayView(_) => return None,
        Type::Integer(_, _)
        | Type::Binary(_)
        | Type::Decimal(_)
        | Type::Bool
        | Type::Unit
        | Type::Char
        | Type::Utf8Char
        | Type::String
        | Type::Utf8String
        | Type::Record(_, _)
        | Type::Union(_, _)
        | Type::Array(_)
        | Type::List(_)
        | Type::Vec(_)
        | Type::Tuple(_)
        | Type::Once(_)
        | Type::FnPtr(_)
        | Type::FixedPoint(_, _)
        | Type::Rational(_) => unreachable!("handled by head_constructor"),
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
            if record.packed.is_some() {
                let short = record.name.rsplit('.').next().unwrap_or(&record.name);
                return Err(Diagnostic::of(
                    DiagnosticKind::DropInstanceTarget,
                    format!(
                        "'@packed' record '{short}' is a Copy integer value and cannot implement 'Drop'; remove the Drop instance or '@packed'"
                    ),
                    span,
                ));
            }
            if record.has_soa {
                let short = record.name.rsplit('.').next().unwrap_or(&record.name);
                return Err(Diagnostic::of(
                    DiagnosticKind::DropInstanceTarget,
                    format!(
                        "'@soa' record '{short}' cannot implement 'Drop' directly because its fields are stored across separate columns; move cleanup into a field type or remove '@soa'"
                    ),
                    span,
                ));
            }
            if record.soa_for.is_some() {
                let short = record.name.rsplit('.').next().unwrap_or(&record.name);
                return Err(Diagnostic::of(
                    DiagnosticKind::DropInstanceTarget,
                    format!(
                        "companion SoA container '{short}' drops its columns automatically and cannot implement 'Drop'"
                    ),
                    span,
                ));
            }
            if record.newtype.is_some() {
                let short = record.name.rsplit('.').next().unwrap_or(&record.name);
                return Err(Diagnostic::of(
                    DiagnosticKind::DropInstanceTarget,
                    format!(
                        "'@newtype' '{short}' cannot implement 'Drop' directly; wrap a resource type with its own Drop instance instead"
                    ),
                    span,
                ));
            }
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
    // M12: `Gpu` is always loaded, and a Drop instance there would give every program a user drop,
    // so the drop of `Gpu.Surface` is in the opt-in std module `GpuSurface`, which a program that
    // names `Gpu.surface` loads (`stdlib::MEMBER_TRIGGERS`).
    let surface_drop = instance_origin == ModuleOrigin::Std
        && origin == ModuleOrigin::Std
        && instance_module == "GpuSurface"
        && name == "Gpu.Surface";
    if origin != ModuleOrigin::User && !own_std_type && !surface_drop {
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
        ("Iterator", 2) => &[0],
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

/// The module that declares the type at the head of `ty`, for a record, a union or an extern
/// type, applied or as the constructor of a higher-kinded instance.
fn declaring_module<'t>(
    ty: &'t Type,
    types: &'t TypeContext<'_>,
    names: &Names,
) -> Option<&'t str> {
    use higher_kinds::Constructor;
    let qualified: &str = match ty {
        Type::Record(id, _) => &types.records[*id].name,
        Type::Union(id, _) if !names.is_anonymous_union(*id) => &types.unions[*id].name,
        Type::Handle(qualified, _) => qualified,
        Type::Partial(partial) => match partial.constructor {
            Constructor::Record(id, _) => &types.records[id].name,
            Constructor::Union(id, _) => &types.unions[id].name,
            _ => return None,
        },
        _ => return None,
    };
    qualified.rsplit_once('.').map(|(module, _)| module)
}

/// Rejects an instance that neither its class nor its types call for. A built-in class with
/// dispatch positions needs a type of the program at one of them. An instance of a dependency
/// package (E30) also belongs to that package, whatever the class: the package declares the
/// class, or the type at a dispatch position (the only type of a class with one), so no two
/// dependencies, and no two versions of one, can declare the same instance. The root package,
/// which no package depends on, keeps the first rule alone. `class_name` is the name of a
/// built-in class or the qualified name of a declared one, and `module` the module of the
/// instance. `class` is the class as the instance writes it: an instance that the compiler
/// generates (`X<dyn ...>` for the first module that writes the type, A14, and the instances of
/// `deriving`, for a type of their module) is no declaration of a package, so only the first
/// rule applies to it.
fn validate_orphan_instance(
    class_name: &str,
    header: &[Type],
    types: &TypeContext<'_>,
    names: &Names,
    module: &str,
    class: &Ident,
) -> Result<(), Diagnostic> {
    let span = class.span;
    if names.origin(module) == ModuleOrigin::Std {
        return Ok(());
    }
    let positions = dispatch_positions(class_name, header.len());
    let header_text = |class: &str| {
        let args: Vec<String> = header.iter().map(|ty| ty.display_with(names)).collect();
        format!("{class}<{}>", args.join(", "))
    };
    if !positions.is_empty()
        && !positions
            .iter()
            .any(|&index| is_program_type(&header[index], types, names))
    {
        let header_text = header_text(class_name);
        let message = if class_name == "Iterator" {
            format!("{header_text} needs a type declared in this program as its iterator type")
        } else if matches!(class_name, "Index" | "IndexMut") {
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
        return Err(Diagnostic::of(DiagnosticKind::OrphanInstance, message, span).with_help(
            "types from the standard library and built-in types such as tuples, arrays and references belong to the language; wrap the value in a record declared in this program, or call a function of the type's module",
        ));
    }
    let declared = class.provenance != Provenance::Generated;
    let Some(package) = names.orphan_package(module).filter(|_| declared) else {
        return Ok(());
    };
    let own =
        |declaring: Option<&str>| declaring.and_then(|module| names.owner(module)) == Some(package);
    let positions = if positions.is_empty() {
        &[0]
    } else {
        positions
    };
    if own(class_name.rsplit_once('.').map(|(module, _)| module))
        || positions
            .iter()
            .any(|&index| own(declaring_module(&header[index], types, names)))
    {
        return Ok(());
    }
    Err(Diagnostic::of(
        DiagnosticKind::OrphanInstance,
        format!(
            "{}{} needs a class or a type declared in this package; an instance belongs to the package of its class or of its type",
            header_text(&type_display(crate::package::without_instance(class_name))),
            crate::package::package_note(class_name)
        ),
        span,
    )
    .with_help(
        "declare the instance in the package of the class or of the type, or wrap the value in a record declared in this package",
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
    // E30: a class of a package that shares its namespace is shown as its sources write it, with
    // its package after the instance, as in `no_instance`.
    let message = |args: &[Type]| {
        format!(
            "overlapping instance for {}<{}>{}",
            crate::package::without_instance(class_name),
            args.iter()
                .map(|ty| ty.display(types))
                .collect::<Vec<_>>()
                .join(", "),
            crate::package::package_note(class_name)
        )
    };
    match (previous_origin, current_origin) {
        (ModuleOrigin::User, ModuleOrigin::Std) => Diagnostic::of(
            DiagnosticKind::OverlappingInstance,
            message(previous_args),
            previous_span,
        )
        .related(
            crate::diagnostic::RelatedRole::DeclaredHere,
            "standard library instance declared here",
            current_span,
        ),
        (ModuleOrigin::Std, ModuleOrigin::User) => Diagnostic::of(
            DiagnosticKind::OverlappingInstance,
            message(current_args),
            current_span,
        )
        .related(
            crate::diagnostic::RelatedRole::DeclaredHere,
            "standard library instance declared here",
            previous_span,
        ),
        _ => Diagnostic::of(
            DiagnosticKind::OverlappingInstance,
            message(current_args),
            current_span,
        ),
    }
}

fn type_has_single_region(ty: &Type, types: &TypeContext<'_>) -> bool {
    match ty {
        Type::Record(id, _) => types.records[*id].region_count == 1,
        Type::Union(id, _) => types.unions[*id].region_count == 1,
        _ => false,
    }
}

fn output_needs_region(ty: &Type, types: &TypeContext<'_>) -> bool {
    match ty {
        Type::Reference(..) => true,
        Type::Tuple(elements) => {
            !elements.is_empty() && elements.iter().all(|elem| output_needs_region(elem, types))
        }
        _ => type_has_single_region(ty, types),
    }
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
        bits: None,
    };
    let mut parameters = vec![make_ref_param(&definition.parameters[0], left_ty)];
    if let Some(r_ty) = right_ty {
        parameters.push(make_ref_param(&definition.parameters[1], r_ty));
    }
    Ok(FunctionDecl {
        doc: None,
        type_parameters: Vec::new(),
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
            bits: None,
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
        bits: None,
    };
    let mut res_ty = type_expression(output_ty, types, span);
    if output_needs_region(output_ty, types) {
        res_ty = with_region(res_ty, &region_ident);
    }

    Ok(FunctionDecl {
        doc: None,
        type_parameters: Vec::new(),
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
        bits: None,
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
        bits: None,
    };

    Ok(FunctionDecl {
        doc: None,
        type_parameters: Vec::new(),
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

fn type_supports_target_region(ty: &Type, types: &TypeContext<'_>) -> bool {
    ty.contains_stored_reference(types)
        && !ty.reaches_exclusive(types)
        && match ty {
            Type::Record(id, _) => types.records[*id].region_count <= 1,
            Type::Union(id, _) => {
                !types.unions[*id].is_anonymous() && types.unions[*id].region_count <= 1
            }
            _ => false,
        }
}

fn annotate_single_region(
    ty: &Type,
    expr: TypeExpr,
    region: &Ident,
    types: &TypeContext<'_>,
) -> Option<TypeExpr> {
    let field_free_phantom = matches!(ty, Type::Record(id, args)
    if types.record_fields(*id, args).iter().all(|field| {
        !field.carries_loans(types) && polymorph::variables(field).is_empty()
    }));
    if !ty.carries_loans(types) && (polymorph::variables(ty).is_empty() || field_free_phantom) {
        return Some(expr);
    }
    if matches!(ty, Type::Reference(_, false)) || type_supports_target_region(ty, types) {
        return Some(TypeExpr {
            span: expr.span,
            kind: TypeExprKind::Regions(Box::new(expr), vec![region.clone()].into_boxed_slice()),
        });
    }
    if let (Type::Tuple(elem_tys), TypeExprKind::Tuple(elem_exprs)) = (ty, expr.kind) {
        let mut annotated = Vec::with_capacity(elem_tys.len());
        for (et, ee) in elem_tys.iter().zip(elem_exprs) {
            annotated.push(annotate_single_region(et, ee, region, types)?);
        }
        return Some(TypeExpr {
            span: expr.span,
            kind: TypeExprKind::Tuple(annotated),
        });
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn iterator_instance_function(
    self_ty: &Type,
    item_ty: &Type,
    definition: &Definition,
    name: String,
    constraints: Vec<ConstraintExpr>,
    result_type: (&str, &str),
    names: &Names,
    types: &TypeContext<'_>,
) -> Result<FunctionDecl, Diagnostic> {
    let pure = definition.pure;
    let definition = crate::parser::normalize_definition(definition.clone(), pure, 1)?;
    if definition.parameters.len() != 1 {
        return Err(Diagnostic::of(
            DiagnosticKind::InstanceMethodParameterCount,
            format!("method '{}' expects 1 parameter", definition.name.text),
            definition.name.span,
        ));
    }
    let span = definition.name.span;
    let (sname, smut) = &definition.parameters[0];
    let a_ident = Ident {
        text: "a".into(),
        span,
        provenance: Provenance::Generated,
    };
    let r_ident = Ident {
        text: "r".into(),
        span,
        provenance: Provenance::Generated,
    };
    let with_region = |inner: TypeExpr, r: &Ident| TypeExpr {
        span: inner.span,
        kind: TypeExprKind::Regions(Box::new(inner), vec![r.clone()].into_boxed_slice()),
    };
    let raw_item_expr = type_expression(item_ty, types, span);
    let annotated_item = if type_supports_target_region(self_ty, types) {
        if !item_ty.carries_loans(types) {
            Some((raw_item_expr.clone(), true))
        } else {
            annotate_single_region(item_ty, raw_item_expr.clone(), &r_ident, types)
                .map(|expr| (expr, true))
        }
    } else {
        None
    };
    let (regions, self_param_ty, item_expr) = match annotated_item {
        Some((item_expr, true)) => {
            let self_inner = with_region(type_expression(self_ty, types, sname.span), &r_ident);
            let self_ref = with_region(
                TypeExpr {
                    span: sname.span,
                    kind: TypeExprKind::Reference(Box::new(self_inner), true),
                },
                &a_ident,
            );
            (vec![a_ident, r_ident], self_ref, item_expr)
        }
        _ => (
            Vec::new(),
            TypeExpr {
                span: sname.span,
                kind: TypeExprKind::Reference(
                    Box::new(type_expression(self_ty, types, sname.span)),
                    true,
                ),
            },
            raw_item_expr,
        ),
    };
    let self_param = Parameter {
        name: sname.clone(),
        mutable: *smut,
        ty: self_param_ty,
        json: None,
        bits: None,
    };
    let (result_module, result_name) = result_type;
    let _ = names
        .std_type(
            result_module,
            result_name,
            vec![item_ty.clone()].into(),
            span,
        )
        .map_err(|_| {
            Diagnostic::of(
                DiagnosticKind::StdItemMissing,
                format!("Iterator needs the standard module {result_module}"),
                span,
            )
        })?;
    let result = TypeExpr {
        span,
        kind: TypeExprKind::Apply(
            Box::new(Ident {
                text: format!("::{result_module}.{result_name}"),
                span,
                provenance: Provenance::Generated,
            }),
            vec![item_expr].into_boxed_slice(),
        ),
    };
    Ok(FunctionDecl {
        doc: None,
        type_parameters: Vec::new(),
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
        parameters: vec![self_param],
        result,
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
            bits: None,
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
            bits: None,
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
            bits: None,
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
            bits: None,
        };
        let mut res_ty = type_expression(output_ty, types, span);
        if needs_region {
            res_ty = with_region(res_ty, &region_ident);
        }
        (vec![key_param, self_param], res_ty)
    };

    Ok(FunctionDecl {
        doc: None,
        type_parameters: Vec::new(),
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

fn non_pure_function_arity(mut ty: &Type) -> Option<usize> {
    let mut count = 0;
    while let Type::Function(params, result) = ty {
        if params.pure {
            break;
        }
        count += params.len();
        ty = result;
    }
    (count > 0).then_some(count)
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
    let mut definition =
        crate::parser::normalize_definition(definition.clone(), pure, signature.parameters.len())?;
    // GB48: wrap trailing parameters into a returned lambda when the method's expanded result is
    // a non-pure function type, keeping the method's parameter count aligned with `dyn` dispatch.
    if !pure
        && definition.parameters.len() > signature.parameters.len()
        && !signature.parameters.is_empty()
    {
        let extra = definition.parameters.len() - signature.parameters.len();
        if let Some(available) = non_pure_function_arity(&signature.result)
            && extra <= available
        {
            let trailing = definition.parameters.split_off(signature.parameters.len());
            let span = definition.body.span;
            let depth = definition.body.depth + 1;
            definition.body = Expr {
                kind: ExprKind::Lambda(trailing, Box::new(definition.body)),
                span,
                depth,
            };
        }
    }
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
                bits: None,
            }
        })
        .collect();
    Ok(FunctionDecl {
        doc: None,
        type_parameters: Vec::new(),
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
        Type::Application(head, args) if matches!(&**head, Type::Variable(name) if const_type_expr::is_const_app_head(name)) => {
            const_type_expr::to_type_expr(head, args, types, span)
                .unwrap_or(TypeExprKind::Length(0))
        }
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
    /// `input` is the fixed-length array of `output` built or borrowed by `Builtin` (A16, C21).
    FixedArrayElement(Builtin),
    /// D15: `input` is `fix64<S>` / `fix128<S>` and `output` is `i64` / `i128`.
    FixedRaw,
    /// D16: `input` is `r64` / `r128` and `output` is `i64` / `i128`.
    RationalInt,
    /// C19: `input` implements `Iterator<input, output>`.
    IteratorItem,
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
                | Builtin::OsReadInto
                | Builtin::OsWriteSlice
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
                | Builtin::NetReadInto
                | Builtin::NetWrite
                | Builtin::NetOpenCtx
                | Builtin::NetAcceptCtx
                | Builtin::NetReadCtx
                | Builtin::NetReadIntoCtx
                | Builtin::NetWriteCtx
                | Builtin::NetWriteVectored
                | Builtin::NetWriteVectoredCtx
                | Builtin::NetOpenUnix
                | Builtin::NetOpenUnixCtx
                | Builtin::NetAcceptUnix
                | Builtin::NetAcceptUnixCtx
                | Builtin::NetSendFile
                | Builtin::NetClose
                | Builtin::NetOption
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
        // C13: the bulk paths return whether they wrote; the std functions that write element by
        // element when a path declines are their only callers.
        if matches!(
            builtin,
            Builtin::ArrayBlit | Builtin::ArrayFill | Builtin::ArrayCopyWithin
        ) && !(self.module == "Array" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                format!(
                    "{} is private to the standard Array module; call Array.blit, Array.fill or Array.copy_within",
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
                | Builtin::GpuSurface
                | Builtin::GpuResize
                | Builtin::GpuPresent
                | Builtin::GpuSurfaceRelease
        ) && !((self.module == "Gpu"
            || (self.module == "GpuSurface" && builtin == Builtin::GpuSurfaceRelease))
            && self.names.origin(self.module) == ModuleOrigin::Std)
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
                "the arena id primitive is private to the standard Arena module; create arenas with Arena.empty or Arena.with_cap",
                span,
            ));
        }
        if builtin.is_bump_arena()
            && !(self.module == "BumpArena" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the bump-arena primitives are private to the standard BumpArena module; use BumpArena.empty, BumpArena.with_cap, BumpArena.copy_slice, BumpArena.init_slice, BumpArena.alloc_bytes or BumpArena.reset",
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
        if matches!(
            builtin,
            Builtin::Utf8StringFromValidSlice
                | Builtin::Utf8StringFromValidBytes
                | Builtin::Utf8StringValidateDetail
                | Builtin::Utf8StringBorrowValidBytes
        ) && !(self.module == "Utf8String"
            && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the unchecked UTF-8 primitives are private to the standard Utf8String module; use Utf8String.validate, Utf8String.try_borrow, Utf8String.from_slice, Utf8String.from_bytes or Utf8String.slice instead",
                span,
            ));
        }
        if builtin == Builtin::StringTryFromUtf8Slice
            && !(matches!(self.module, "String" | "Os" | "IO" | "Cbor")
                && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "String.__try_from_utf8_slice is private to the standard library; use Utf8String.from_slice and String.from_utf8 instead",
                span,
            ));
        }
        if builtin == Builtin::StringTryFromUtf8Owned
            && !(self.module == "File" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "String.__try_from_utf8_owned is private to the standard File module; use Os.decode, Utf8String.from_bytes, or String.from_utf8 instead",
                span,
            ));
        }
        if builtin.is_string_search()
            && !(matches!(self.module, "String" | "Regex" | "Iter")
                && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "string search primitives are private to the standard String and Regex modules; use String.find, String.rfind or String.contains instead",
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
                "the byte primitives are private to the standard TensorCodec module; use its API instead (TensorCodec.to_raw, TensorCodec.of_raw, TensorCodec.encode, ...)",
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
                "the mapping primitives are private to the standard TensorIO module; map a file with TensorIO.mmap or TensorIO.with_mmap",
                span,
            ));
        }
        if builtin == Builtin::VecTruncateMut
            && !(matches!(self.module, "Vec" | "Json")
                && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the Vec primitives are private to the standard library; use Vec.truncate_mut instead",
                span,
            ));
        }
        if builtin == Builtin::VecPushWithinStd
            && self.names.origin(self.module) != ModuleOrigin::Std
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "Vec.__push_within is private to the standard library; use Vec.push_mut instead",
                span,
            ));
        }
        if builtin == Builtin::SeqState
            && !(self.module == "Seq" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "Seq.__state is private to the standard library; use Seq.unfold or Seq.defer instead",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::WasmHeapFits
                | Builtin::VecTryCapacity
                | Builtin::VecCapMissing
                | Builtin::VecCapFailed
        ) {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "this builtin is internal to the compiler",
                span,
            ));
        }
        if builtin == Builtin::VecPushMutStd
            && !(matches!(self.module, "Vec" | "HashMap" | "Arena" | "Iter")
                && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the Vec primitives are private to the standard Vec module; use its API instead (Vec.push_mut, ...)",
                span,
            ));
        }
        if builtin == Builtin::VecIntoArray && self.names.origin(self.module) != ModuleOrigin::Std {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "Vec.__into_array is private to the standard library; use Vec.to_array instead",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::VecInsertAt | Builtin::VecRemoveAt | Builtin::VecSplitOff | Builtin::VecAppend
        ) && !(matches!(self.module, "Vec" | "Map" | "Set")
            && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the Vec chunk primitives are private to the standard library",
                span,
            ));
        }
        let is_soa_generated = self
            .function
            .is_some_and(|fn_id| self.names.soa_generated_fns.contains(&fn_id));
        if matches!(
            builtin,
            Builtin::VecGrowOneMut
                | Builtin::VecPushUnchecked
                | Builtin::VecAtUnchecked
                | Builtin::VecSetUnchecked
                | Builtin::VecPopUnchecked
                | Builtin::VecSliceWithLen
                | Builtin::VecMutSliceWithLen
        ) && !is_soa_generated
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "internal '@soa' column primitives cannot be called directly; use the companion '<Name>Soa' API",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::VecView
                | Builtin::VecSetCapacity
                | Builtin::VecInsert
                | Builtin::VecSplice
                | Builtin::VecExtendSlice
                | Builtin::VecInsertSlice
                | Builtin::VecAsSlice
                | Builtin::VecAtMut
                | Builtin::VecExtendFromWithin
                | Builtin::VecPopMut
                | Builtin::VecClearMut
                | Builtin::VecReserveMut
                | Builtin::VecSetCapacityMut
        ) && !(self.module == "Vec" && self.names.origin(self.module) == ModuleOrigin::Std)
            && !(is_soa_generated
                && matches!(builtin, Builtin::VecClearMut | Builtin::VecSetCapacityMut))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the Vec primitives are private to the standard Vec module; use its API instead (Vec.insert, Vec.remove_range, Vec.set_cap, Vec.sort, Vec.extend_slice, Vec.extend_from_within, Vec.as_slice, Vec.at_mut, ...)",
                span,
            ));
        }
        if matches!(
            builtin,
            Builtin::BytesWriteI64Ascii
                | Builtin::BytesWriteU64Ascii
                | Builtin::BytesWriteU64HexAscii
        ) && !(self.module == "Bytes" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the ASCII integer writers are private to the standard Bytes module; use Bytes.put_i64, Bytes.put_u64, Bytes.put_hex, or Bytes.put_hex_up",
                span,
            ));
        }
        if builtin.is_byte_writer()
            && !(self.module == "ByteWriter" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the numeric writers are private to the standard ByteWriter module; use ByteWriter.i64, ByteWriter.u64, ByteWriter.hex, ByteWriter.hex_up, ByteWriter.f64, ByteWriter.f64_fixed, or ByteWriter.buf_* instead",
                span,
            ));
        }
        if builtin.is_checksum()
            && !(self.module == "Checksum" && self.names.origin(self.module) == ModuleOrigin::Std)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::PrivateStdPrimitive,
                "the checksum primitives are private to the standard Checksum module; use Checksum.crc32, Checksum.crc32_update, Checksum.crc32c, Checksum.crc32c_update, Checksum.adler32, or Checksum.adler32_update instead",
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
            .map(|ty| self.builtin_type(builtin, ty, &bindings, span))
            .collect::<Result<_, _>>()?;
        let result = self.builtin_type(builtin, &scheme.result, &bindings, span)?;
        if builtin == Builtin::SeqNext || builtin == Builtin::SeqState {
            let (sequence_ty, item_ty) = if builtin == Builtin::SeqNext {
                (&parameters[0], &types[0])
            } else {
                (&result, &types[2])
            };
            let Type::Record(id, arguments) = sequence_ty else {
                return Err(Diagnostic::of(
                    DiagnosticKind::StdRepresentationMismatch,
                    format!("{} requires the standard Seq record", builtin.name()),
                    span,
                ));
            };
            let next_result = if builtin == Builtin::SeqNext {
                result.clone()
            } else {
                let maybe_item =
                    self.names
                        .std_type("Maybe", "Maybe", vec![item_ty.clone()].into(), span)?;
                Type::Tuple(vec![result.clone(), maybe_item])
            };
            let Type::Tuple(results) = &next_result else {
                unreachable!("Seq.next scheme is a tuple");
            };
            let callback = Type::function(vec![Type::Unit], next_result.clone());
            let step = self
                .names
                .std_type("Maybe", "Maybe", vec![callback].into(), span)?;
            if self.types.record_fields(*id, arguments) != vec![results[1].clone(), step] {
                return Err(Diagnostic::of(
                    DiagnosticKind::StdRepresentationMismatch,
                    format!(
                        "{} requires the standard head and step representation",
                        builtin.name()
                    ),
                    span,
                ));
            }
            let Type::Union(option, option_arguments) = &results[1] else {
                return Err(Diagnostic::of(
                    DiagnosticKind::StdRepresentationMismatch,
                    format!("{} requires the standard Maybe union", builtin.name()),
                    span,
                ));
            };
            let cases = &self.types.unions[*option].cases;
            if cases.len() != 2
                || cases[0].0 != "None"
                || cases[0].1.is_some()
                || cases[1].0 != "Some"
                || cases[1].1.is_none()
                || self.types.union_payload(*option, option_arguments, 1) != Some(item_ty.clone())
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::StdRepresentationMismatch,
                    format!(
                        "{} requires Maybe.None and Maybe.Some in standard order",
                        builtin.name()
                    ),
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
            let ty = self.builtin_type(builtin, &constraint.ty, &bindings, span)?;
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
        // The array type, and so its length, also tells fixed-array builtin instances apart (A16, C21).
        let mut types = types;
        if matches!(
            builtin,
            Builtin::FixedArrayInit
                | Builtin::ArrayTryAsFixed
                | Builtin::ArrayTryAsFixedMut
                | Builtin::ArraySubFixed
                | Builtin::ArraySubFixedMut
        ) {
            types.push(result.clone());
        }
        Ok((
            TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance { builtin, types })),
            Type::function(parameters, result),
        ))
    }

    fn builtin_type(
        &mut self,
        builtin: Builtin,
        ty: &BuiltinType,
        bindings: &BTreeMap<&str, Type>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let mut element =
            |ty: &BuiltinType| self.builtin_type(builtin, ty, bindings, span).map(Box::new);
        Ok(match ty {
            BuiltinType::Var(name) => bindings[name].clone(),
            BuiltinType::Concrete(ty) => ty.clone(),
            BuiltinType::Array(ty) => Type::Array(element(ty)?),
            BuiltinType::ArrayView(ty) => Type::ArrayView(element(ty)?),
            BuiltinType::List(ty) => Type::List(element(ty)?),
            BuiltinType::Vec(ty) => Type::Vec(element(ty)?),
            BuiltinType::FnPtr(ty) => Type::FnPtr(Box::new(Type::normalize_fnptr_inner(
                self.builtin_type(builtin, ty, bindings, span)?,
            ))),
            BuiltinType::Shared(ty, kind) => Type::Shared(element(ty)?, *kind),
            BuiltinType::Reference(ty, mutable) => Type::Reference(element(ty)?, *mutable),
            BuiltinType::Std { module, name, args } => {
                let args = args
                    .iter()
                    .map(|ty| self.builtin_type(builtin, ty, bindings, span))
                    .collect::<Result<_, _>>()?;
                self.names.std_type(module, name, args, span)?
            }
            BuiltinType::Tuple(elements) => Type::Tuple(
                elements
                    .iter()
                    .map(|ty| self.builtin_type(builtin, ty, bindings, span))
                    .collect::<Result<_, _>>()?,
            ),
            BuiltinType::Function(parameters, result) => Type::function(
                parameters
                    .iter()
                    .map(|ty| self.builtin_type(builtin, ty, bindings, span))
                    .collect::<Result<_, _>>()?,
                self.builtin_type(builtin, result, bindings, span)?,
            ),
            BuiltinType::UnsignedOf(input)
            | BuiltinType::WidenOf(input)
            | BuiltinType::SimdLane(input, _)
            | BuiltinType::SimdMask(input) => {
                let input = self.builtin_type(builtin, input, bindings, span)?;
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
                let fixed = self.builtin_type(builtin, fixed, bindings, span)?;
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
                let rat = self.builtin_type(builtin, rat, bindings, span)?;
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
                let element = self.builtin_type(builtin, element, bindings, span)?;
                let array = self.inference.fresh();
                self.families.push(Family {
                    kind: FamilyKind::FixedArrayElement(builtin),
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
        if last {
            self.solve_families_inner(false)?;
            self.solve_deferred_consts(true)?;
            self.solve_families_inner(true)
        } else {
            self.solve_families_inner(false)?;
            self.solve_deferred_consts(false)
        }
    }

    fn solve_deferred_consts(&mut self, last: bool) -> Result<(), Diagnostic> {
        for entry in std::mem::take(&mut self.inference.deferred_consts) {
            let actual = self.inference.resolve(&entry.actual);
            let expected = self.inference.resolve(&entry.expected);
            if actual.contains_error() || expected.contains_error() {
                continue;
            }
            const_type_expr::check_immediate_trap(&actual, entry.span)?;
            const_type_expr::check_immediate_trap(&expected, entry.span)?;
            if actual == expected {
                continue;
            }
            if !last && (has_infer(&actual) || has_infer(&expected)) {
                self.inference.deferred_consts.push(entry);
                continue;
            }
            let shown_expected = entry.outer_expected.as_ref().unwrap_or(&expected);
            let shown_actual = entry.outer_actual.as_ref().unwrap_or(&actual);
            return Err(self.inference.type_mismatch(
                entry.span,
                || self.inference.resolve(shown_expected).display(&self.types),
                || self.inference.resolve(shown_actual).display(&self.types),
            ));
        }
        Ok(())
    }

    fn solve_families_inner(&mut self, last: bool) -> Result<(), Diagnostic> {
        for family in std::mem::take(&mut self.families) {
            if matches!(family.kind, FamilyKind::IteratorItem) {
                let input = self.inference.resolve(&family.input);
                if input.contains_error() {
                    continue;
                }
                match self.resolve_iterator_item(&input, 0, family.span)? {
                    Some(item_ty) => {
                        self.same(&family.output, &item_ty, family.span)?;
                    }
                    // GA33: an input that an instance covers but whose context names an open type
                    // (`Zip<RangeIter, ?>` while the second argument of `Iter.zip` is checked
                    // inside the argument of `Iter.count`) waits for it, as an open input does.
                    None if !last
                        && (is_unknown(&input)
                            || input.contains_unknown()
                                && self.classes.has_direct_candidate(
                                    self.classes.names["Iterator"],
                                    &Type::Tuple(vec![
                                        input.clone(),
                                        self.inference.resolve(&family.output),
                                    ]),
                                    &self.types,
                                )) =>
                    {
                        self.families.push(family);
                    }
                    None if matches!(input, Type::Infer(_)) => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ConcreteTypeRequired,
                            "cannot determine the iterator type; annotate a concrete iterator type",
                            family.span,
                        ));
                    }
                    None => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::NoInstance,
                            format!(
                                "no Iterator instance for {}",
                                input.display_with(self.names)
                            ),
                            family.span,
                        ));
                    }
                }
                continue;
            }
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
            if let FamilyKind::FixedArrayElement(builtin) = family.kind {
                let input = self.inference.resolve(&family.input);
                match input {
                    Type::FixedArray(element, _) => {
                        self.same(&family.output, &element, family.span)?;
                    }
                    ty if ty.contains_error() => {}
                    Type::Infer(_) if !last => self.families.push(family),
                    Type::Infer(_) => {
                        let message = if builtin == Builtin::FixedArrayInit {
                            "cannot determine the length of 'FixedArray.init'; annotate the result type, for example '[i64; 4]'".to_owned()
                        } else {
                            format!(
                                "cannot determine the fixed-array length of '{}'; annotate the target type, for example 'ref [ubyte; 4]'",
                                builtin.name()
                            )
                        };
                        return Err(Diagnostic::of(
                            DiagnosticKind::FixedArrayLengthUnknown,
                            message,
                            family.span,
                        ));
                    }
                    _ => {
                        let message = if builtin == Builtin::FixedArrayInit {
                            "'FixedArray.init' creates a fixed-length array; annotate a type such as '[i64; 4]'".to_owned()
                        } else {
                            format!(
                                "'{}' borrows a fixed-length array; annotate a type such as 'ref [ubyte; 4]'",
                                builtin.name()
                            )
                        };
                        return Err(Diagnostic::of(
                            DiagnosticKind::FixedArrayInitAnnotation,
                            message,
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

    /// C19: resolves the unique `Item` type for an `Iterator<it_ty, Item>` in the current
    /// checker context, using `self.inference` so open inference variables inside `it_ty`
    /// unify cleanly without variable-ID collisions.
    pub(in crate::check) fn resolve_iterator_item(
        &mut self,
        it_ty: &Type,
        depth: usize,
        span: Span,
    ) -> Result<Option<Type>, Diagnostic> {
        if depth >= 64 {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceResolutionLimit,
                "iterator item resolution exceeds depth 64",
                span,
            ));
        }
        let resolved = self.inference.resolve(it_ty);
        if resolved.contains_error() {
            return Ok(Some(Type::Error));
        }
        let iterator_class = self.classes.names["Iterator"];
        let declared = self
            .function
            .map_or(&[][..], |id| self.signatures[id].constraints.as_slice());
        for constraint in declared {
            if constraint.class == iterator_class
                && let Type::Tuple(parts) = &constraint.ty
                && let [c_it, c_item] = parts.as_slice()
                && self.inference.resolve(c_it) == resolved
            {
                return Ok(Some(self.inference.resolve(c_item)));
            }
        }
        if matches!(resolved, Type::Infer(_) | Type::Variable(_)) {
            return Ok(None);
        }
        let was_quiet = self.inference.quiet;
        self.inference.quiet = true;
        let mut matched_idx = None;
        for (idx, cand) in self.classes.iterator_instances.iter().enumerate() {
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|v| (v.clone(), self.inference.fresh()))
                .collect();
            let cand_self = substitute(&cand.self_ty, &subs);
            if self
                .inference
                .unifies(&resolved, &cand_self, &self.types, |_| true)
            {
                matched_idx = Some(idx);
                break;
            }
        }
        self.inference.quiet = was_quiet;
        let Some(cand_idx) = matched_idx else {
            return Ok(None);
        };
        let cand_vars = self.classes.iterator_instances[cand_idx].variables.clone();
        let cand_self_raw = self.classes.iterator_instances[cand_idx].self_ty.clone();
        let cand_item_raw = self.classes.iterator_instances[cand_idx].item_ty.clone();
        let cand_constraints = self.classes.iterator_instances[cand_idx]
            .constraints
            .clone();
        let subs: BTreeMap<String, Type> = cand_vars
            .iter()
            .map(|v| (v.clone(), self.inference.fresh()))
            .collect();
        let cand_self = substitute(&cand_self_raw, &subs);
        self.inference
            .unify(&resolved, &cand_self, &self.types, span)?;
        for _ in 0..cand_constraints.len() {
            let mut progressed = false;
            for constraint in &cand_constraints {
                if constraint.class != iterator_class {
                    continue;
                }
                let Type::Tuple(parts) = &constraint.ty else {
                    continue;
                };
                let [c_it, c_item] = parts.as_slice() else {
                    continue;
                };
                let sub_it = self.inference.resolve(&substitute(c_it, &subs));
                let sub_item_target = self.inference.resolve(&substitute(c_item, &subs));
                if !is_unknown(&sub_item_target) {
                    continue;
                }
                let Some(sub_item) = self.resolve_iterator_item(&sub_it, depth + 1, span)? else {
                    return Ok(None);
                };
                self.inference
                    .unify(&sub_item_target, &sub_item, &self.types, span)?;
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
        Ok(Some(
            self.inference.resolve(&substitute(&cand_item_raw, &subs)),
        ))
    }

    pub(super) fn function(
        &mut self,
        id: usize,
        span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        let scheme = &self.signatures[id];
        if scheme.is_poisoned() {
            self.poisoned = true;
            return Ok((TypedExprKind::Error, Type::Error));
        }
        if scheme.explicit_parameters > 0 {
            let sig_vars = variables(&scheme.signature.as_type());
            for var in &scheme.variables[..scheme.explicit_parameters] {
                if var.starts_with('#') && !sig_vars.contains(var) {
                    let param = var
                        .strip_prefix("#?")
                        .or_else(|| var.strip_prefix('#'))
                        .unwrap_or(var);
                    let fn_name = self
                        .names
                        .declared
                        .get(id)
                        .map_or("function", |d| d.name.as_str());
                    return Err(Diagnostic::of(
                        DiagnosticKind::TypeArgumentCount,
                        format!(
                            "const parameter '{param}' of '{fn_name}' cannot be inferred from arguments; specify const arguments with '{fn_name}::<...>'"
                        ),
                        span,
                    ));
                }
            }
        }
        if scheme.variables.is_empty() {
            if self.names.constants.contains(&id) {
                return Ok((
                    TypedExprKind::Call(
                        Box::new(TypedExpr {
                            kind: TypedExprKind::Function(FunctionRef::User(id)),
                            ty: scheme.as_type(),
                            span,
                        }),
                        Vec::new(),
                    ),
                    scheme.signature.result.clone(),
                ));
            }
            return Ok((
                TypedExprKind::Function(FunctionRef::User(id)),
                scheme.as_type(),
            ));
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
        let iterator_class = self.classes.names["Iterator"];
        // Specialization checks these; a typed hole reads them to keep its candidates sound.
        for constraint in &scheme.constraints {
            let sub_ty = substitute(&constraint.ty, &substitutions);
            if constraint.class == iterator_class
                && let Type::Tuple(parts) = &sub_ty
                && let [c_it, c_item] = parts.as_slice()
            {
                self.families.push(Family {
                    kind: FamilyKind::IteratorItem,
                    input: c_it.clone(),
                    output: c_item.clone(),
                    span,
                });
                self.constraints.push(Constraint {
                    class: iterator_class,
                    ty: sub_ty.clone(),
                    span,
                });
            }
            self.call_constraints.push((constraint.class, sub_ty));
        }
        Ok((
            TypedExprKind::GenericFunction(id, types),
            substitute(&scheme.as_type(), &substitutions),
        ))
    }

    pub(super) fn function_with_type_args(
        &mut self,
        id: usize,
        type_args: &[TypeExpr],
        callee_span: Span,
        full_span: Span,
    ) -> Result<(TypedExprKind, Type), Diagnostic> {
        if self.signatures[id].is_poisoned() {
            self.poisoned = true;
            return Ok((TypedExprKind::Error, Type::Error));
        }
        let fn_name = self
            .names
            .declared
            .get(id)
            .map_or("function".to_owned(), |d| d.name.clone());
        if self.names.constants.contains(&id) {
            return Err(Diagnostic::of(
                DiagnosticKind::TypeArgumentCount,
                format!("constant '{fn_name}' takes no type or const arguments"),
                full_span,
            ));
        }
        let explicit_count = self.signatures[id].explicit_parameters;
        let total_vars = self.signatures[id].variables.len();
        let expected_count = if explicit_count > 0 {
            explicit_count
        } else if total_vars > 0 {
            total_vars
        } else {
            return Err(Diagnostic::of(
                DiagnosticKind::TypeArgumentCount,
                format!("function '{fn_name}' takes no type or const arguments"),
                full_span,
            ));
        };
        if type_args.len() != expected_count {
            return Err(Diagnostic::of(
                DiagnosticKind::TypeArgumentCount,
                format!(
                    "function '{fn_name}' expects {expected_count} type/const argument{}, found {}",
                    if expected_count == 1 { "" } else { "s" },
                    type_args.len()
                ),
                full_span,
            ));
        }
        let param_vars: Vec<String> = self.signatures[id].variables[..expected_count].to_vec();
        let mut resolved_args = Vec::with_capacity(total_vars);
        for (param_var, arg_expr) in param_vars.iter().zip(type_args) {
            if param_var.starts_with('#') {
                self.reject_runtime_local_in_const_arg(arg_expr)?;
            }
            let mut bound = arg_expr.clone();
            const_type_expr::bind_scoped_const_params(&mut bound, &self.type_parameters, true);
            let ty = if param_var.starts_with("#?") {
                const_type_expr::resolve_const_arg(
                    &bound,
                    const_type_expr::ExpectedConstSort::Bool,
                    self.module,
                    self.names,
                )?
            } else if param_var.starts_with('#') {
                const_type_expr::resolve_const_arg(
                    &bound,
                    const_type_expr::ExpectedConstSort::I64,
                    self.module,
                    self.names,
                )?
            } else {
                let mut type_bound = arg_expr.clone();
                const_type_expr::bind_scoped_const_params(
                    &mut type_bound,
                    &self.type_parameters,
                    false,
                );
                let ty = self.annotation(&type_bound)?;
                bounded_type(&ty, arg_expr.span)?;
                validate_size(&ty, &self.types, arg_expr.span)?;
                ty
            };
            resolved_args.push(ty);
        }
        for _ in expected_count..total_vars {
            resolved_args.push(self.inference.fresh());
        }
        let scheme = &self.signatures[id];
        let substitutions: BTreeMap<String, Type> = scheme
            .variables
            .iter()
            .cloned()
            .zip(resolved_args.clone())
            .collect();
        let iterator_class = self.classes.names["Iterator"];
        let mut pending_constraints = Vec::new();
        for constraint in &scheme.constraints {
            let sub_ty = substitute(&constraint.ty, &substitutions);
            pending_constraints.push((constraint.class, sub_ty));
        }
        for (class_id, sub_ty) in pending_constraints {
            if class_id == iterator_class
                && let Type::Tuple(parts) = &sub_ty
                && let [c_it, c_item] = parts.as_slice()
            {
                self.families.push(Family {
                    kind: FamilyKind::IteratorItem,
                    input: c_it.clone(),
                    output: c_item.clone(),
                    span: callee_span,
                });
            }
            self.constraints.push(Constraint {
                class: class_id,
                ty: sub_ty.clone(),
                span: full_span,
            });
            self.call_constraints.push((class_id, sub_ty));
        }
        let instantiated = substitute(&self.signatures[id].as_type(), &substitutions);
        bounded_type(&instantiated, full_span)?;
        validate_size(&instantiated, &self.types, full_span)?;
        Ok((
            TypedExprKind::GenericFunction(id, resolved_args),
            instantiated,
        ))
    }

    fn reject_runtime_local_in_const_arg(&self, arg: &TypeExpr) -> Result<(), Diagnostic> {
        let is_scoped_const = |name: &str| {
            self.type_parameters
                .iter()
                .any(|p| p.strip_prefix("#?") == Some(name) || p.strip_prefix('#') == Some(name))
        };
        let check_name = |name: &str, span: Span| -> Result<(), Diagnostic> {
            if !name.contains(['.', ':'])
                && !is_scoped_const(name)
                && self.names.const_scalar(self.module, name, span).is_none()
                && self.local(name).is_some()
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidLengthConstant,
                    format!(
                        "runtime variable '{name}' cannot be passed as a compile-time const argument; pass a literal, a 'const' binding, or an outer const parameter"
                    ),
                    span,
                ));
            }
            Ok(())
        };
        match &arg.kind {
            TypeExprKind::Named(name) => check_name(name, arg.span),
            TypeExprKind::ConstExpr(expr) => {
                let mut found_err = None;
                expr.visit(&mut |sub| {
                    if found_err.is_none()
                        && let ExprKind::Name(ident) = &sub.kind
                        && let Err(e) = check_name(&ident.text, ident.span)
                    {
                        found_err = Some(e);
                    }
                });
                match found_err {
                    Some(e) => Err(e),
                    None => Ok(()),
                }
            }
            TypeExprKind::Tuple(factors) => {
                for factor in factors {
                    self.reject_runtime_local_in_const_arg(factor)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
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
        if declaration.builtin && declaration.name == "Iterator" {
            if method == 1
                && (self.names.origin(self.module) != ModuleOrigin::Std || self.module != "Iter")
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::PrivateStdPrimitive,
                    "Iterator.__step is private to the standard library",
                    span,
                ));
            }
            let _ = declaration.methods[method].signature(span)?;
            let it_ty = self.inference.fresh();
            let item_ty = self.inference.fresh();
            let pair_ty = Type::Tuple(vec![it_ty.clone(), item_ty.clone()]);
            self.families.push(Family {
                kind: FamilyKind::IteratorItem,
                input: it_ty.clone(),
                output: item_ty.clone(),
                span,
            });
            self.constraints.push(Constraint {
                class,
                ty: pair_ty.clone(),
                span,
            });
            let result = if method == 1 {
                self.names
                    .std_type("Iter", "Step", vec![item_ty].into(), span)?
            } else {
                self.names
                    .std_type("Maybe", "Maybe", vec![item_ty].into(), span)?
            };
            let sig = Type::function(vec![Type::Reference(Box::new(it_ty), true)], result);
            return Ok((
                TypedExprKind::Method(Box::new((class, method, pair_ty))),
                sig,
            ));
        }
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
            TypedExprKind::Method(Box::new((class, method, ty))),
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
            TypedExprKind::TypeFunction(Box::new(TypedTypeFunction {
                receiver,
                name: name.text.clone(),
                module: self.module.to_owned(),
            })),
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
        let mut bound_expr;
        let target = if self.type_parameters.iter().any(|p| p.starts_with('#')) {
            bound_expr = expression.clone();
            const_type_expr::bind_scoped_const_params(
                &mut bound_expr,
                &self.type_parameters,
                false,
            );
            &bound_expr
        } else {
            expression
        };
        self.constraints.extend(self.classes.inline_constraints(
            target,
            self.module,
            self.names,
        )?);
        let ty = resolve_type_with_kinds(target, self.module, self.names, &self.kinds)?;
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
                    (*result).clone()
                } else {
                    Type::function_with_conventions(
                        parameters[count..].to_vec(),
                        (*result).clone(),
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
                let mut parameters = parameters.types.clone();
                parameters.extend(tail);
                Ok((parameters, output))
            }
            Type::Function(parameters, result)
                if count > parameters.len() && matches!(*result, Type::Infer(_)) =>
            {
                let mut parameters = parameters.types.clone();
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
        // GA47: enforce GA29 D8 for read-callback adapters whose referent was still open when
        // checked and later resolved to a heap-owning `Copy` type.
        for adapter in std::mem::take(&mut self.deferred_heap_adapters) {
            let copies_heap = adapter.referents.iter().any(|referent| {
                let resolved = self.inference.resolve(referent);
                !resolved.contains_error()
                    && read_by_default(&resolved, &self.types)
                    && resolved.is_copy(&self.types)
            });
            if !copies_heap {
                continue;
            }
            for mut constraint in adapter.constraints {
                constraint.ty = self.inference.resolve(&constraint.ty);
                if constraint.ty.contains_error() {
                    continue;
                }
                self.classes.validate(&constraint, &self.types)?;
            }
        }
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
            if !resolved.contains_error() && !Checker::is_compound_builtin_type(op, &resolved) {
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
        for (_, target) in &mut self.name_uses {
            match target {
                NameTarget::ElidedExpr(elided) => {
                    let _ = expression_types(elided, &mut |ty, _| {
                        *ty = self.inference.resolve(ty);
                        Ok(())
                    });
                }
                NameTarget::PipeTopic { ty, .. } => {
                    *ty = self.inference.resolve(ty);
                }
                _ => {}
            }
        }
        walk(body, &mut |expression| {
            self.settle_temporary_borrows(expression)
        })?;
        let scoped_exclusive: BTreeSet<CompoundSpanKey> =
            self.scoped_exclusive_lambdas.iter().copied().collect();
        for (class, ty, span) in
            captures(body, self.classes, &self.types, &scoped_exclusive, |id| {
                self.signatures[id].signature.parameters.len()
            })?
        {
            self.require(class, ty, span)?;
        }
        let mut constraints = std::mem::take(&mut self.constraints);
        for constraint in &mut constraints {
            let resolved = self.inference.resolve(&constraint.ty);
            let open = std::mem::replace(&mut constraint.ty, resolved);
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
                    let message = format!(
                        "expected an integer, found {}",
                        constraint.ty.display(&self.types)
                    );
                    // W44: the expression that decided the literal's type is the place, like a
                    // mismatch of two concrete types; without one, the literal is, as before.
                    match deciding_site(self.inference.literal_site(&open), constraint.span) {
                        Some(site) => Diagnostic::of(DiagnosticKind::TypeMismatch, message, site)
                            .related(
                                crate::diagnostic::RelatedRole::RequiredBy,
                                "required by this integer literal",
                                constraint.span,
                            ),
                        None => {
                            Diagnostic::of(DiagnosticKind::TypeMismatch, message, constraint.span)
                        }
                    }
                } else if self.float_literals.contains(&constraint.span)
                    && self.classes.declarations[constraint.class].name == "Float"
                    && self.inference.literal_site(&open).is_some()
                {
                    let message = format!(
                        "expected a floating-point type, found {}",
                        constraint.ty.display(&self.types)
                    );
                    match deciding_site(self.inference.literal_site(&open), constraint.span) {
                        Some(site) => Diagnostic::of(DiagnosticKind::TypeMismatch, message, site)
                            .related(
                                crate::diagnostic::RelatedRole::RequiredBy,
                                "required by this floating-point literal",
                                constraint.span,
                            ),
                        None => {
                            Diagnostic::of(DiagnosticKind::TypeMismatch, message, constraint.span)
                        }
                    }
                } else {
                    error
                };
                self.constraints = constraints;
                return Err(error);
            }
        }
        self.constraints = constraints;
        self.validate_concrete_deferred_literals(body)?;
        for member in &mut self.members {
            *member = member.resolved(&self.inference);
        }
        Ok(())
    }

    fn validate_concrete_deferred_literals(&self, root: &TypedExpr) -> Result<(), Diagnostic> {
        let mut stack = vec![root];
        while let Some(expression) = stack.pop() {
            if let TypedExprKind::Unary(UnaryOp::Negate, operand) = &expression.kind
                && let TypedExprKind::GenericFloat(value) = &operand.kind
            {
                self.validate_concrete_generic_float(value, true, &expression.ty, expression.span)?;
                continue;
            }
            match &expression.kind {
                TypedExprKind::GenericInteger(value, negative)
                    if expression.ty.is_integer()
                        || expression.ty.is_rational()
                        || expression.ty.fixed_point_scale().is_some() =>
                {
                    Self::integer_literal(
                        *value,
                        None,
                        Some(&expression.ty),
                        *negative,
                        expression.span,
                        &self.types,
                    )?;
                }
                TypedExprKind::GenericFloat(value) => {
                    self.validate_concrete_generic_float(
                        value,
                        false,
                        &expression.ty,
                        expression.span,
                    )?;
                }
                _ => {}
            }
            stack.extend(expression.children());
        }
        Ok(())
    }

    fn validate_concrete_generic_float(
        &self,
        value: &str,
        negative: bool,
        ty: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if let Type::Rational(bits) = ty {
            crate::numeric::rational_literal(value, *bits, negative, span)?;
        } else if let Some((bits, scale)) = ty.fixed_point_scale() {
            crate::numeric::fixed_point_literal(value, bits, scale, negative, span)?;
        } else if ty.is_float() {
            crate::numeric::float_literal(value, ty, span)?;
            if !value.contains(['.', 'e', 'E'])
                && let Ok(mag) = value.parse::<u128>()
            {
                crate::numeric::ensure_exact_integer_in_float(mag, negative, ty, span)?;
            }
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
                        let (kind, mut actual) = checker.function(callee, member.span)?;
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
    scoped_exclusive: &BTreeSet<CompoundSpanKey>,
    parameters: impl Fn(usize) -> usize,
) -> Result<Vec<(&'static str, Type, Span)>, Diagnostic> {
    let arity = |callee: &TypedExpr| match &callee.kind {
        TypedExprKind::Function(FunctionRef::User(id)) | TypedExprKind::GenericFunction(id, _) => {
            parameters(*id)
        }
        TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
            instance.builtin.scheme().parameters.len()
        }
        TypedExprKind::Lambda(lam) => lam.parameters.len(),
        TypedExprKind::Method(m) => {
            let (class, method, ty) = m.as_ref();
            classes
                .resolved_method(*class, *method, ty, types)
                .map(|(function, _)| parameters(function))
                .unwrap_or_else(|| match &callee.ty {
                    Type::Function(parameters, _) => parameters.len(),
                    _ => unreachable!(),
                })
        }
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
                if instance.builtin == Builtin::SeqState =>
            {
                result.push(("Capture", instance.types[0].clone(), expression.span));
                result.push(("Capture", instance.types[1].clone(), expression.span));
            }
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
            TypedExprKind::Lambda(lam) => {
                let TypedLambda {
                    captures,
                    body,
                    owned,
                    recursive,
                    ..
                } = lam.as_ref();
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
                let is_scoped = class == "Capture"
                    && scoped_exclusive.contains(&(
                        expression.span.source,
                        expression.span.start,
                        expression.span.end,
                    ));
                result.extend(
                    captures
                        .iter()
                        .filter(|capture| {
                            !(is_scoped && matches!(capture.ty, Type::Reference(_, true)))
                        })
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
            TypedExprKind::Method(m) => f(&mut m.2, expression.span)?,
            TypedExprKind::TypeFunction(tf) => f(&mut tf.receiver, expression.span)?,
            TypedExprKind::ConstParam(ty) => f(ty, expression.span)?,
            TypedExprKind::Block { bindings, .. } => {
                for (local, _) in bindings {
                    f(&mut local.ty, local.span)?;
                }
            }
            TypedExprKind::ForRange(fr) => {
                f(&mut fr.local.ty, fr.local.span)?;
            }
            TypedExprKind::ForEach(fe) => {
                f(&mut fe.owner.ty, fe.owner.span)?;
                f(&mut fe.local.ty, fe.local.span)?;
            }
            TypedExprKind::Match(m) => {
                f(&mut m.local.ty, m.local.span)?;
                for arm in &mut m.arms {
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
            TypedExprKind::Lambda(lam) => {
                for local in lam
                    .parameters
                    .iter_mut()
                    .chain(&mut lam.captures)
                    .chain(&mut lam.recursive)
                {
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
#[path = "polymorph/specializer.rs"]
mod specializer;
pub(crate) use specializer::builtin_instance_by_type;
use specializer::structural_elements;
pub(super) use specializer::{
    SavedSpecializer, generic_callees_in_order, reinstantiate_monomorphic, specialize_saving,
};
#[cfg(test)]
#[path = "polymorph/tests.rs"]
mod unit_tests;
