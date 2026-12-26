use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use crate::diagnostic::{
    Applicability, Diagnostic, DiagnosticKind, DiagnosticSet, Diagnostics, Edit,
    MAX_UNIQUE_DIAGNOSTICS, RelatedRole, ScopeEntry, Span,
};
use crate::parallel::{Parallelism, ordered_for_each_owned};
pub use crate::syntax::Provenance;
use crate::syntax::*;

#[path = "anonymous_union.rs"]
mod anonymous_union;
#[path = "closures.rs"]
mod closures;
use closures::LambdaKind;
#[path = "computation.rs"]
mod computation;
pub(crate) use computation::is_builder_operation;
#[path = "constants.rs"]
mod constants;
#[path = "control.rs"]
mod control;
#[path = "derive.rs"]
mod deriving;
#[path = "domain_rules.rs"]
mod domain_rules;
#[path = "newtype.rs"]
mod newtype;
#[path = "pinned_rules.rs"]
mod pinned_rules;
#[path = "refinement_check.rs"]
mod refinement_check;
#[path = "soa.rs"]
mod soa;
pub use newtype::NewtypeInfo;

pub(crate) fn const_type_expr_concrete_i64(ty: &Type) -> Option<i64> {
    const_type_expr::concrete_i64(ty)
}
pub(crate) use pinned_rules::main_thread_functions;
#[path = "select.rs"]
mod select;
pub(crate) use domain_rules::domain_calls;
#[path = "exceptions.rs"]
mod exceptions;
#[path = "exhaustiveness.rs"]
mod exhaustiveness;
#[path = "find.rs"]
pub mod find;
#[path = "higher_kinds.rs"]
mod higher_kinds;
pub use higher_kinds::{Constructor, Partial};
#[path = "kg_capture.rs"]
pub(crate) mod kg_capture;
#[path = "polymorph.rs"]
mod polymorph;
pub(crate) use polymorph::builtin_instance_by_type;

/// The most specializations of generic functions in one program, which a dependency summary adds
/// its recorded count to (PB20).
pub(crate) fn specialization_limit() -> usize {
    polymorph::specialization_limits().total
}

/// The most static data that the constants and literals of one program hold (PB20).
pub(crate) fn static_data_limit() -> usize {
    constants::MAX_STATIC_BYTES
}
#[path = "const_type_expr.rs"]
pub(crate) mod const_type_expr;
#[path = "contracts.rs"]
pub mod contracts;
#[path = "effects.rs"]
pub mod effects;
#[path = "check_incremental.rs"]
mod incremental;
#[path = "pure_rules.rs"]
pub(crate) mod pure_rules;
#[path = "recursion.rs"]
mod recursion;
#[path = "recursive.rs"]
pub(crate) mod recursive;
#[path = "regions.rs"]
mod regions;
#[path = "semantic.rs"]
pub mod semantic;
#[path = "check_std_template.rs"]
mod std_template;
#[path = "type_arena.rs"]
mod type_arena;
#[path = "warnings.rs"]
mod warnings;
use polymorph::{Classes, Constraint, Inference, Scheme};

pub const MAX_VALUE_BYTES: usize = 64 * 1024;
/// The most bytes that one function keeps in stack frames in all: its array and list literals, its
/// string buffers and its closure environments, by the same conservative estimates as the limit of
/// one literal. What comes after the limit in emission order goes to the heap.
pub const MAX_FRAME_BYTES: usize = 64 * 1024;
/// The longest fixed-length array `[T; N]` (A16, A45): matches `MAX_VALUE_BYTES` for 1-byte
/// elements (`[ubyte; 65536]`); multi-byte elements are bounded by `MAX_VALUE_BYTES` (64 KiB).
pub const MAX_FIXED_ARRAY_LENGTH: u64 = 65_536;

/// A12: one bit per declared region of a record; bit i is the i-th declared region.
pub(crate) type RegionMask = u16;
pub(crate) const MAX_RECORD_REGIONS: usize = 16;
/// A12: per region slot of a function result, the (parameter index, parameter slot) pairs it may borrow from.
pub(crate) type RegionSources = Vec<BTreeSet<(usize, usize)>>;

/// A12 Phase 2: a parameter with a region-quantified function type `{r} A -> B`. Calls of the
/// parameter with `arity` arguments borrow only from the inputs that `sources` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallbackContract {
    pub parameter: usize,
    pub arity: usize,
    pub sources: RegionSources,
}

/// A13 Phase 2: the declared regions of a named function's parameter slots. A parameter or result
/// written `ref {r} T {s}` has two slots: the reference, and the borrows inside its target, which
/// the reference's value does not hold itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RegionSlots {
    /// Per parameter and slot, the index of the declared region that the slot names.
    pub parameters: Vec<Vec<Option<usize>>>,
    /// Per parameter, whether it is a reference with a named target region.
    pub targets: Vec<bool>,
    pub result_target: bool,
    /// A call may store some input in the target of an exclusive reference, so the function only
    /// runs in direct calls with every argument.
    pub writes: bool,
}

impl RegionSlots {
    /// The slots of parameter `index`, of type `ty`, that hold exclusive references with a named
    /// target region, each with the declared regions of the target's borrows.
    pub(crate) fn written_targets(
        &self,
        index: usize,
        ty: &Type,
        types: TypeContext<'_>,
    ) -> Vec<(usize, BTreeSet<usize>)> {
        let regions = &self.parameters[index];
        let declared = |mask: RegionMask| -> BTreeSet<usize> {
            (0..regions.len())
                .filter(|slot| mask & (1 << slot) != 0)
                .filter_map(|slot| regions[slot])
                .collect()
        };
        match ty {
            Type::Reference(_, true) if self.targets[index] => vec![(0, declared(2))],
            Type::Record(id, _) if types.records[*id].region_count == regions.len() => {
                let record = &types.records[*id];
                (0..regions.len())
                    .filter(|slot| record.exclusive_regions & (1 << slot) != 0)
                    .filter_map(|slot| {
                        let targets = record.region_targets.get(slot).copied().unwrap_or(0);
                        (targets != 0).then(|| (slot, declared(targets)))
                    })
                    .collect()
            }
            Type::Union(id, _) if types.unions[*id].region_count == regions.len() => {
                let union = &types.unions[*id];
                (0..regions.len())
                    .filter(|slot| union.exclusive_regions & (1 << slot) != 0)
                    .filter_map(|slot| {
                        let targets = union.region_targets.get(slot).copied().unwrap_or(0);
                        (targets != 0).then(|| (slot, declared(targets)))
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MarkerClass {
    Copy,
    Send,
    Sync,
}

type MarkerPredicate<'a> = dyn Fn(MarkerClass, &Type) -> bool + 'a;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Type {
    Error,
    Variable(String),
    Infer(usize),
    Partial(Box<Partial>),
    Application(Box<Type>, Box<[Type]>),
    Integer(u16, bool),
    Binary(u16),
    Decimal(u16),
    /// `fix64<S>` or `fix128<S>` (D15): exact decimal fixed-point scaled by `10^-S`, stored as a
    /// single signed `i64` or `i128`. `scale` is `Length(S)`, `Variable("#S")`, or `Infer(id)`.
    FixedPoint(u16, Box<Type>),
    /// `r64` or `r128` (D16): exact fixed-width rational `(num, den)` with symmetric range
    /// `|p| <= 2^(bits-1)-1, 1 <= d <= 2^(bits-1)-1`, stored as `{ i64, i64 }` or `{ i128, i128 }`.
    Rational(u16),
    Simd(crate::simd::SimdType),
    Bool,
    Unit,
    Char,
    Utf8Char,
    String,
    Utf8String,
    /// A record declaration and its type arguments; non-generic records have
    /// none. The arguments are boxed so `Type` stays four words, which keeps
    /// every typed expression and the checker's recursive frames small.
    Record(usize, Box<[Type]>),
    /// A union declaration and its type arguments, boxed like `Record`.
    Union(usize, Box<[Type]>),
    Array(Box<Type>),
    /// `[T..]`, the fixed-length target of an exclusive slice `ref mut [T..]` (C08). It appears
    /// only as `Reference(ArrayView(T), true)`, never as a value, field, or element type.
    ArrayView(Box<Type>),
    /// `[T; N]` (A16): N elements stored inline, a value like a tuple. The length is a `Length`,
    /// or a length parameter `Variable("#N")` or inference variable until it is substituted.
    FixedArray(Box<Type>, Box<Type>),
    /// A length at the type level: of a fixed-length array, or a length argument (A16). It is
    /// never the type of a value.
    Length(u64),
    List(Box<Type>),
    Vec(Box<Type>),
    Tuple(Vec<Type>),
    /// The body of a `tzroutine { }` (TZ02), a function that runs once with its result type: the
    /// rules of its captures are those of `task { }`, which TZ12 removed. No program writes it.
    Once(Box<Type>),
    /// An `extern type`: an opaque host handle named by its qualified name, with its kind (W18).
    Handle(Box<str>, HandleKind),
    Function(std::sync::Arc<FunctionParameters>, std::sync::Arc<Type>),
    Reference(Box<Type>, bool),
    /// `dyn C`: an owned value of some type with instances of the classes, stored as
    /// `{ data, vtable }` (A14). A leaf whose box keeps `Type` at four words.
    Dyn(Box<DynType>),
    /// `Rc<T>`, `Rc.Weak<T>`, `Arc<T>`, or `Arc.Weak<T>` (C10 Phase 2): a pointer to a
    /// reference-counted heap block `{ i64 strong, i64 weak, T value }`.
    Shared(Box<Type>, SharedKind),
    /// `FnPtr<F>` (W22): a C function pointer value with normalized C-callable signature `F`.
    FnPtr(Box<Type>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ParameterConvention {
    Own,
    Read,
    Mut,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FunctionParameters {
    pub types: Vec<Type>,
    pub conventions: Box<[ParameterConvention]>,
    pub pure: bool,
}

impl std::ops::Deref for FunctionParameters {
    type Target = Vec<Type>;

    fn deref(&self) -> &Self::Target {
        &self.types
    }
}

impl std::ops::DerefMut for FunctionParameters {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.types
    }
}

impl FunctionParameters {
    pub fn convention(&self, index: usize) -> ParameterConvention {
        self.conventions
            .get(index)
            .copied()
            .unwrap_or(ParameterConvention::Own)
    }
}

/// The pointer kind of `Type::Shared` (C10 Phase 2). Strong pointers own the value together;
/// weak pointers keep only the block. `Arc` counts with atomic operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SharedKind {
    Rc,
    RcWeak,
    Arc,
    ArcWeak,
}

impl SharedKind {
    pub const ALL: [Self; 4] = [Self::Rc, Self::RcWeak, Self::Arc, Self::ArcWeak];

    pub fn atomic(self) -> bool {
        matches!(self, Self::Arc | Self::ArcWeak)
    }

    pub fn weak(self) -> bool {
        matches!(self, Self::RcWeak | Self::ArcWeak)
    }

    /// The type name as source code writes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Rc => "Rc",
            Self::RcWeak => "Rc.Weak",
            Self::Arc => "Arc",
            Self::ArcWeak => "Arc.Weak",
        }
    }

    /// The kind that a type name such as `Rc.Weak` or `std::Arc` names.
    pub fn named(name: &str) -> Option<Self> {
        let name = name
            .strip_prefix(crate::stdlib::NAMESPACE)
            .and_then(|rest| rest.strip_prefix("::"))
            .unwrap_or(name);
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// The strong kind of the same module.
    pub fn strong(self) -> Self {
        if self.atomic() { Self::Arc } else { Self::Rc }
    }

    /// The weak kind of the same module.
    pub fn weakened(self) -> Self {
        if self.atomic() {
            Self::ArcWeak
        } else {
            Self::RcWeak
        }
    }
}

/// The classes and markers of a `dyn` type (A14).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DynType {
    /// The dispatched classes by their keys in `Classes::names`, sorted and without duplicates.
    pub classes: Box<[Box<str>]>,
    /// `Copy` among the classes: the vtable clones the stored value, so the dyn value is Copy.
    pub copy: bool,
    /// `Send` among the classes: the stored value is Send, and so is the dyn value.
    pub send: bool,
    /// Written with a region, `dyn C {r}`: the stored value may hold shared borrows.
    pub borrowed: bool,
}

impl DynType {
    /// The type whose vtables serve this one: `Send` and the region change no slot.
    pub(crate) fn vtable_key(&self) -> Self {
        Self {
            classes: self.classes.clone(),
            copy: self.copy,
            send: false,
            borrowed: false,
        }
    }

    pub fn display(&self) -> String {
        self.display_classes(type_display)
    }

    /// `display` with each class written by `class` (`DeclarationNames::class_display`).
    fn display_classes(&self, class: impl Fn(&str) -> String) -> String {
        let mut names: Vec<String> = self.classes.iter().map(|name| class(name)).collect();
        if self.copy {
            names.push("Copy".into());
        }
        if self.send {
            names.push("Send".into());
        }
        let mut text = match names.as_slice() {
            [name] => format!("dyn {name}"),
            _ => format!("dyn ({})", names.join(", ")),
        };
        if self.borrowed {
            text.push_str(" {_}");
        }
        text
    }
}

impl Type {
    pub const I32: Self = Self::Integer(32, true);
    pub const I64: Self = Self::Integer(64, true);
    pub const F64: Self = Self::Binary(64);

    /// W22: normalizes the inner function type `F` of `FnPtr<F>` so curried `a -> b -> c`,
    /// `pure`, and parameter-convention annotations collapse to one canonical C function type.
    pub(crate) fn normalize_fnptr_inner(inner: Self) -> Self {
        match inner {
            Self::Function(parameters, mut result) => {
                let mut flat = parameters.types.clone();
                while let Self::Function(next_params, next_result) = result.as_ref() {
                    flat.extend(next_params.types.iter().cloned());
                    result = std::sync::Arc::clone(next_result);
                }
                Self::Function(
                    std::sync::Arc::new(FunctionParameters {
                        types: flat,
                        conventions: Box::default(),
                        pure: false,
                    }),
                    result,
                )
            }
            other => other,
        }
    }

    /// The element type of a slice, which is a `%tz.array` value: a shared `ref [T]` or an
    /// exclusive `ref mut [T..]` (C08).
    pub(crate) fn slice_element(&self) -> Option<&Type> {
        match self {
            Self::Reference(inner, false) => match inner.as_ref() {
                Self::Array(element) => Some(element),
                _ => None,
            },
            Self::Reference(inner, true) => match inner.as_ref() {
                Self::ArrayView(element) => Some(element),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether `self` is lowered directly as a `{ ptr, i64 }` descriptor value rather than a `ptr`
    /// to one: a slice (`ref [T]` / `ref mut [T..]`) or a shared UTF-8 view (`ref utf8string`, D32).
    pub(crate) fn is_descriptor_ref(&self) -> bool {
        self.slice_element().is_some()
            || matches!(self, Self::Reference(inner, false) if **inner == Self::Utf8String)
    }

    /// An exclusive slice `ref mut [T..]` (C08).
    pub(crate) fn is_view(&self) -> bool {
        matches!(self, Self::Reference(inner, true) if matches!(**inner, Self::ArrayView(_)))
    }

    /// The length of a fixed-length array whose length is known (A16).
    pub(crate) fn fixed_length(&self) -> Option<u64> {
        match self {
            Self::FixedArray(_, length) => match **length {
                Self::Length(length) => Some(length),
                _ => None,
            },
            _ => None,
        }
    }

    /// The type that dereferencing a reference of this type reads: the target, except that the
    /// elements of an exclusive slice read as the array `[T]`.
    pub(crate) fn dereferenced(&self) -> Option<Type> {
        match self {
            Self::Reference(inner, _) => Some(match inner.as_ref() {
                Self::ArrayView(element) => Self::Array(element.clone()),
                inner => inner.clone(),
            }),
            _ => None,
        }
    }

    pub fn function(parameters: Vec<Type>, result: Type) -> Self {
        Self::function_with_conventions(parameters, result, Vec::new(), false)
    }

    pub(crate) fn function_purity(&self) -> Option<bool> {
        match self {
            Self::Function(parameters, _) => Some(parameters.pure),
            Self::Reference(inner, false) => inner.function_purity(),
            _ => None,
        }
    }

    pub(crate) fn set_function_purity(&mut self, pure: bool) {
        match self {
            Self::Function(parameters, _) => std::sync::Arc::make_mut(parameters).pure = pure,
            Self::Reference(inner, false) => inner.set_function_purity(pure),
            _ => {}
        }
    }

    pub(crate) fn function_with_conventions(
        mut parameters: Vec<Type>,
        mut result: Type,
        mut conventions: Vec<ParameterConvention>,
        pure: bool,
    ) -> Self {
        if conventions
            .iter()
            .all(|mode| *mode == ParameterConvention::Own)
        {
            conventions.clear();
        }
        if !pure && !parameters.is_empty() {
            while matches!(&result, Self::Function(more, _) if !more.is_empty() && !more.pure) {
                let Self::Function(more, tail) = result else {
                    unreachable!()
                };
                if !more.conventions.is_empty() {
                    conventions.resize(parameters.len(), ParameterConvention::Own);
                    conventions.extend_from_slice(&more.conventions);
                } else if !conventions.is_empty() {
                    conventions.resize(parameters.len() + more.len(), ParameterConvention::Own);
                }
                parameters.extend(more.types.iter().cloned());
                result = (*tail).clone();
            }
        }
        Self::Function(
            std::sync::Arc::new(FunctionParameters {
                types: parameters,
                conventions: conventions.into_boxed_slice(),
                pure,
            }),
            std::sync::Arc::new(result),
        )
    }

    pub(crate) fn after_arguments(&self, count: usize) -> Self {
        if self.contains_error() {
            return Self::Error;
        }
        let Self::Function(parameters, result) = self else {
            unreachable!()
        };
        if count == parameters.len() {
            (**result).clone()
        } else {
            Self::function_with_conventions(
                parameters[count..].to_vec(),
                (**result).clone(),
                parameters.conventions.get(count..).unwrap_or(&[]).to_vec(),
                parameters.pure,
            )
        }
    }

    pub fn display(&self, types: &TypeContext<'_>) -> String {
        self.display_with(types)
    }

    /// `display` with the declaration names of `names`, which `Names` provides before the
    /// declarations are checked (A24).
    pub(crate) fn display_with(&self, names: &dyn DeclarationNames) -> String {
        match self {
            Self::Error => "an erroneous type".into(),
            // A length/const parameter `#N` / `#?B` reads as its declared name.
            Self::Variable(name) => {
                if let Some(bool_param) = name.strip_prefix("#?") {
                    bool_param.into()
                } else if let Some(length) = name.strip_prefix('#') {
                    length.into()
                } else {
                    format!("'{name}")
                }
            }
            Self::Infer(_) => "an undetermined type".into(),
            Self::Partial(partial) => partial.display_with(names),
            Self::Application(head, arguments) => {
                if let Some(text) = const_type_expr::display_const_app(head, arguments, names) {
                    return text;
                }
                format!(
                    "{}<{}>",
                    head.display_with(names),
                    arguments
                        .iter()
                        .map(|ty| ty.display_with(names))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            Self::Integer(bits, signed) => format!("i{bits}{}", if *signed { "" } else { "u" }),
            Self::Binary(bits) => format!("f{bits}"),
            Self::Decimal(bits) => format!("d{bits}"),
            Self::Simd(ty) => ty.name(),
            Self::Bool => "bool".into(),
            Self::Char => "char".into(),
            Self::Utf8Char => "utf8char".into(),
            Self::Unit => "unit".into(),
            Self::String => "string".into(),
            Self::Utf8String => "utf8string".into(),
            Self::Reference(ty, mutable) => {
                let inner = ty.display_with(names);
                let inner = if matches!(**ty, Self::Function(..)) {
                    format!("({inner})")
                } else {
                    inner
                };
                format!("ref {}{inner}", if *mutable { "mut " } else { "" })
            }
            // A24: an anonymous union reads as its members, never as its synthesized declaration.
            Self::Union(id, args) if anonymous_union::is_anonymous_name(names.union_name(*id)) => {
                anonymous_union::display(args, names)
            }
            Self::Record(id, args) | Self::Union(id, args) => {
                let mut text = match self {
                    Self::Record(..) => names.record_display(*id),
                    _ => names.union_display(*id),
                };
                if !args.is_empty() {
                    text.push('<');
                    text.push_str(
                        &args
                            .iter()
                            .map(|arg| arg.display_with(names))
                            .collect::<Vec<_>>()
                            .join(", "),
                    );
                    text.push('>');
                }
                text
            }
            Self::Vec(element) => format!("Vec<{}>", element.display_with(names)),
            Self::Array(element) => {
                format!("[{}]", element.display_with(names))
            }
            Self::ArrayView(element) => format!("[{}..]", element.display_with(names)),
            Self::FixedPoint(bits, scale) => {
                format!("fix{bits}<{}>", scale.display_with(names))
            }
            Self::Rational(bits) => format!("r{bits}"),
            Self::FixedArray(element, length) => {
                format!(
                    "[{}; {}]",
                    element.display_with(names),
                    length.display_with(names)
                )
            }
            Self::Length(length) => length.to_string(),
            Self::List(element) => format!("[|{}|]", element.display_with(names)),
            Self::Tuple(elements) => format!(
                "({})",
                elements
                    .iter()
                    .map(|ty| {
                        let text = ty.display_with(names);
                        if matches!(ty, Self::Function(..)) {
                            format!("({text})")
                        } else {
                            text
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" * ")
            ),
            Self::Once(_) => "tzroutine body".into(),
            Self::Handle(name, _) => names.handle_display(name),
            Self::FnPtr(inner) => {
                let text = inner.display_with(names);
                if matches!(**inner, Self::Function(..)) {
                    format!("FnPtr<({text})>")
                } else {
                    format!("FnPtr<{text}>")
                }
            }
            Self::Dyn(dyn_type) => dyn_type.display_classes(|key| names.class_display(key)),
            Self::Shared(value, kind) => format!("{}<{}>", kind.name(), value.display_with(names)),
            Self::Function(parameters, _) if parameters.pure => {
                let mut ordinary = self.clone();
                let Self::Function(parameters, _) = &mut ordinary else {
                    unreachable!()
                };
                std::sync::Arc::make_mut(parameters).pure = false;
                format!("pure ({})", ordinary.display_with(names))
            }
            Self::Function(parameters, result) if parameters.is_empty() => {
                format!("fn() -> {}", result.display_with(names))
            }
            Self::Function(parameters, result) => {
                let mut parts: Vec<_> = parameters
                    .iter()
                    .map(|parameter| {
                        let text = parameter.display_with(names);
                        if matches!(parameter, Self::Function(..)) {
                            format!("({text})")
                        } else {
                            text
                        }
                    })
                    .collect();
                parts.push(result.display_with(names));
                parts.join(" -> ")
            }
        }
    }

    pub fn contains_error(&self) -> bool {
        match self {
            Self::Error => true,
            Self::Partial(partial) => partial.trailing.iter().any(Self::contains_error),
            Self::Application(head, arguments) => {
                head.contains_error() || arguments.iter().any(Self::contains_error)
            }
            Self::Array(ty)
            | Self::ArrayView(ty)
            | Self::List(ty)
            | Self::Vec(ty)
            | Self::Once(ty)
            | Self::FnPtr(ty)
            | Self::Shared(ty, _)
            | Self::Reference(ty, _) => ty.contains_error(),
            Self::Function(parameters, result) => {
                parameters.iter().any(Self::contains_error) || result.contains_error()
            }
            Self::Tuple(elements) => elements.iter().any(Self::contains_error),
            Self::FixedPoint(_, scale) => scale.contains_error(),
            Self::FixedArray(element, length) => {
                element.contains_error() || length.contains_error()
            }
            Self::Record(_, args) | Self::Union(_, args) => args.iter().any(Self::contains_error),
            _ => false,
        }
    }

    pub(crate) fn contains_constructor(&self) -> bool {
        match self {
            Self::Partial(_) | Self::Application(..) => true,
            Self::Array(ty)
            | Self::ArrayView(ty)
            | Self::FixedArray(ty, _)
            | Self::List(ty)
            | Self::Vec(ty)
            | Self::Once(ty)
            | Self::FnPtr(ty)
            | Self::Shared(ty, _)
            | Self::Reference(ty, _) => ty.contains_constructor(),
            Self::Function(parameters, result) => {
                parameters.iter().any(Self::contains_constructor) || result.contains_constructor()
            }
            Self::Tuple(elements) => elements.iter().any(Self::contains_constructor),
            Self::Record(_, arguments) | Self::Union(_, arguments) => {
                arguments.iter().any(Self::contains_constructor)
            }
            _ => false,
        }
    }

    pub fn is_scalar(&self) -> bool {
        self.is_numeric() || matches!(self, Self::Bool | Self::Char | Self::Utf8Char)
    }

    pub fn is_numeric(&self) -> bool {
        matches!(
            self,
            Self::Integer(..)
                | Self::Binary(_)
                | Self::Decimal(_)
                | Self::FixedPoint(..)
                | Self::Rational(_)
        )
    }

    pub fn is_rational(&self) -> bool {
        matches!(self, Self::Rational(_))
    }

    pub fn is_fixed_point(&self) -> bool {
        matches!(self, Self::FixedPoint(..))
    }

    pub fn fixed_point_scale(&self) -> Option<(u16, u64)> {
        match self {
            Self::FixedPoint(bits, scale) => match **scale {
                Self::Length(s) => Some((*bits, s)),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn is_integer(&self) -> bool {
        matches!(self, Self::Integer(..))
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Self::Binary(_) | Self::Decimal(_))
    }

    pub fn is_string(&self) -> bool {
        matches!(self, Self::String | Self::Utf8String)
    }

    pub(crate) fn contains_var_or_infer(&self) -> bool {
        match self {
            Self::Variable(_) | Self::Infer(_) | Self::Partial(_) | Self::Application(..) => true,
            Self::Array(inner)
            | Self::ArrayView(inner)
            | Self::List(inner)
            | Self::Vec(inner)
            | Self::Once(inner)
            | Self::FnPtr(inner)
            | Self::Shared(inner, _)
            | Self::Reference(inner, _) => inner.contains_var_or_infer(),
            Self::FixedArray(element, length) => {
                element.contains_var_or_infer() || length.contains_var_or_infer()
            }
            Self::FixedPoint(_, scale) => scale.contains_var_or_infer(),
            Self::Tuple(elements) => elements.iter().any(Self::contains_var_or_infer),
            Self::Function(parameters, result) => {
                parameters.iter().any(Self::contains_var_or_infer) || result.contains_var_or_infer()
            }
            Self::Record(_, args) | Self::Union(_, args) => {
                args.iter().any(Self::contains_var_or_infer)
            }
            _ => false,
        }
    }

    pub fn is_copy(&self, types: &TypeContext<'_>) -> bool {
        self.is_copy_with(types, None)
    }

    pub(crate) fn is_copy_assuming(
        &self,
        types: &TypeContext<'_>,
        assumed: &MarkerPredicate<'_>,
    ) -> bool {
        self.is_copy_with(types, Some(assumed))
    }

    fn is_copy_with(&self, types: &TypeContext<'_>, assumed: Option<&MarkerPredicate<'_>>) -> bool {
        let check = || {
            if types.recursive(self) || self.is_noncopy_record(types) {
                return false;
            }
            match self {
                Self::String
                | Self::Utf8String
                | Self::Vec(_)
                | Self::Once(_)
                | Self::Handle(
                    _,
                    HandleKind::Owned
                    | HandleKind::Local
                    | HandleKind::Main
                    | HandleKind::ObjcLocal
                    | HandleKind::ObjcSync
                    | HandleKind::ObjcMain
                    | HandleKind::Interface,
                )
                // Sharing is explicit (`Rc.share`), never an implicit copy (C10).
                | Self::Shared(..)
                | Self::Reference(_, true) => false,
                // A dyn value owns its data; only a vtable with a clone slot copies it (A14).
                Self::Dyn(dyn_type) => dyn_type.copy,
                _ if assumed.is_some_and(|pred| pred(MarkerClass::Copy, self)) => true,
                Self::Partial(_) | Self::Application(..) | Self::Variable(_) | Self::Infer(_) => {
                    false
                }
                Self::Record(id, args) => {
                    types.record_fields_all(*id, args, |ty| ty.is_copy_with(types, assumed))
                }
                Self::Union(id, args) => {
                    types.union_payloads_all(*id, args, |ty| ty.is_copy_with(types, assumed))
                }
                Self::Array(element) | Self::List(element) | Self::FixedArray(element, _) => {
                    element.is_copy_with(types, assumed)
                }
                Self::Tuple(elements) => elements.iter().all(|ty| ty.is_copy_with(types, assumed)),
                _ => true,
            }
        };
        if assumed.is_none() {
            types.remembered(self, recursive::TypeFact::IsCopy, check)
        } else {
            check()
        }
    }

    pub fn needs_drop(&self, types: &TypeContext<'_>) -> bool {
        types.remembered(self, recursive::TypeFact::NeedsDrop, || {
            if types.recursive(self) || self.has_user_drop(types) {
                return true;
            }
            match self {
                Self::String
                | Self::Utf8String
                | Self::Function(..)
                | Self::Once(_)
                | Self::Dyn(_)
                | Self::Shared(..) => true,
                // M23/M04: an `ObjC.Weak` owns its box and an `ObjC.Block` owns its heap Block.
                Self::Record(..)
                    if self.objc_weak_target(types).is_some() || self.is_objc_block(types) =>
                {
                    true
                }
                Self::Record(id, args) => {
                    !types.record_fields_all(*id, args, |ty| !ty.needs_drop(types))
                }
                Self::Union(id, args) => {
                    !types.union_payloads_all(*id, args, |ty| !ty.needs_drop(types))
                }
                Self::Array(_) | Self::List(_) | Self::Vec(_) => true,
                // A fixed-length array owns nothing but its elements (A16).
                Self::FixedArray(element, _) => element.needs_drop(types),
                Self::Tuple(elements) => elements.iter().any(|ty| ty.needs_drop(types)),
                // An Objective-C object value or COM interface value owns one strong reference,
                // which its drop releases (M01, W25).
                Self::Handle(_, kind) => kind.objc() || kind.interface(),
                _ => false,
            }
        })
    }

    /// Whether this is an Objective-C object type: an `extern class` or `ObjC.Object` (M01).
    pub fn is_objc_object(&self) -> bool {
        matches!(self, Self::Handle(_, kind) if kind.objc())
    }

    /// Whether this is a COM interface type: an `extern interface` or `Com.IUnknown` (W25).
    pub fn is_com_interface(&self) -> bool {
        matches!(self, Self::Handle(_, kind) if kind.interface())
    }

    /// W25 Phase 2: `I` when this is the std `Com.Iid<I>`.
    pub fn com_iid_target<'a>(&'a self, types: &TypeContext<'_>) -> Option<&'a Type> {
        match self {
            Self::Record(id, arguments)
                if types.records[*id].origin == ModuleOrigin::Std
                    && types.records[*id].name == "Com.Iid" =>
            {
                arguments.first()
            }
            _ => None,
        }
    }

    /// Whether this is `ObjC.Class` or `ObjC.Sel`, the copy handles of the Objective-C runtime
    /// (M01).
    pub fn is_objc_runtime_handle(&self) -> bool {
        matches!(
            self,
            Self::Handle(name, HandleKind::Copy)
                if matches!(&**name, crate::syntax::OBJC_CLASS | crate::syntax::OBJC_SEL)
        )
    }

    pub(crate) fn is_noncopy_record(&self, types: &TypeContext<'_>) -> bool {
        self.has_user_drop(types)
            || matches!(self, Self::Record(id, _) if types.records[*id].origin == ModuleOrigin::Std && matches!(types.records[*id].name.as_str(), "Seq.Seq" | "Gpu.Device" | "Gpu.Buffer" | "Owned.Function" | "Regex.Regex" | "Matrix.Matrix" | "Tensor.Tensor" | "Tensor.View" | "Tensor.Mut" | "Atomic.Atomic" | "Mutex.Mutex" | "RwMutex.RwMutex" | "OnceValue.OnceValue" | "ObjC.Weak" | "ObjC.Block"))
    }

    /// The std `Atomic.Atomic`, `Mutex.Mutex` and, since TZ06, `RwMutex.RwMutex` and
    /// `OnceValue.OnceValue`, whose cell changes under a shared borrow (F10). Copying one would make
    /// an independent cell, so none is Copy or Capture.
    pub(crate) fn is_shared_cell(&self, types: &TypeContext<'_>) -> bool {
        matches!(self, Self::Record(id, _) if types.records[*id].origin == ModuleOrigin::Std && matches!(types.records[*id].name.as_str(), "Atomic.Atomic" | "Mutex.Mutex" | "RwMutex.RwMutex" | "OnceValue.OnceValue"))
    }

    /// The std `Mutex.Mutex`. `Mutex.create` needs `Send` of its value, so a `Mutex<T>` exists
    /// only for a `T` that may move between threads, which is all that `Sync` asks of it.
    fn is_mutex(&self, types: &TypeContext<'_>) -> bool {
        matches!(self, Self::Record(id, _) if types.records[*id].origin == ModuleOrigin::Std && types.records[*id].name == "Mutex.Mutex")
    }

    /// Std records that borrows must not share between threads: a lazy sequence holds function
    /// values whose environments are not visible, GPU handles are not thread-safe (F10 D6;
    /// M12: a `Gpu.Surface` moves to another thread but is never shared), and a `BumpArena`
    /// advances its cursor through shared borrows (C17).
    fn is_unsync_record(&self, types: &TypeContext<'_>) -> bool {
        matches!(self, Self::Record(id, _) if types.records[*id].origin == ModuleOrigin::Std && matches!(types.records[*id].name.as_str(), "Seq.Seq" | "Gpu.Device" | "Gpu.Buffer" | "Gpu.Surface" | "Owned.Function" | "Anchor.Anchor" | "BumpArena.BumpArena"))
    }

    fn is_unsend_record(&self, types: &TypeContext<'_>) -> bool {
        matches!(self, Self::Record(id, _) if types.records[*id].origin == ModuleOrigin::Std && types.records[*id].name == "Anchor.Anchor")
    }

    /// M23: `C` when this is the std `ObjC.Weak<C>`. The value holds no `C`, but its thread
    /// properties are those of `C` (a load makes a strong reference on the thread that loads),
    /// and its type argument counts as a part of the value where types are walked (`type_arena`).
    pub(crate) fn objc_weak_target<'a>(&'a self, types: &TypeContext<'_>) -> Option<&'a Type> {
        match self {
            Self::Record(id, arguments)
                if types.records[*id].origin == ModuleOrigin::Std
                    && types.records[*id].name == "ObjC.Weak" =>
            {
                arguments.first()
            }
            _ => None,
        }
    }

    /// M23: whether a value of this type owns an `ObjC.Weak`, whose box its drop frees.
    pub(crate) fn holds_objc_weak(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(self, |ty| ty.objc_weak_target(types).is_none())
    }

    /// M04: `F` when this is the std `ObjC.Block<F>`.
    pub(crate) fn objc_block_signature<'a>(&'a self, types: &TypeContext<'_>) -> Option<&'a Type> {
        match self {
            Self::Record(id, arguments)
                if types.records[*id].origin == ModuleOrigin::Std
                    && types.records[*id].name == "ObjC.Block" =>
            {
                arguments.first()
            }
            _ => None,
        }
    }

    /// M04: whether this is `ObjC.Block<F>`.
    pub(crate) fn is_objc_block(&self, types: &TypeContext<'_>) -> bool {
        self.objc_block_signature(types).is_some()
    }

    /// M04: whether a value of this type owns an `ObjC.Block`, whose heap Block its drop releases.
    pub(crate) fn holds_objc_block(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(self, |ty| !ty.is_objc_block(types))
    }

    /// The std `Owned.Function`, whose environment has no clone (B07).
    pub(crate) fn is_owned_function(&self, types: &TypeContext<'_>) -> bool {
        matches!(self, Self::Record(id, _) if types.records[*id].origin == ModuleOrigin::Std && types.records[*id].name == "Owned.Function")
    }

    /// Whether a type variable or an unsolved type occurs in the type: a value of it may hold
    /// borrows that `carries_loans` does not see until the type is specialized (A28).
    pub(crate) fn contains_unknown(&self) -> bool {
        let mut unknown = false;
        polymorph::map_type(self, &mut |ty| {
            unknown |= polymorph::is_unknown(ty);
            ty.clone()
        });
        unknown
    }

    /// A record or union with a user `Drop` instance, whatever its type arguments (B07).
    pub(crate) fn has_user_drop(&self, types: &TypeContext<'_>) -> bool {
        match self {
            Self::Record(id, _) => types.records[*id].user_drop,
            Self::Union(id, _) => types.unions[*id].user_drop,
            _ => false,
        }
    }

    /// Whether destroying a value of this type runs a user `Drop`: the type or a type that it
    /// stores (not through a reference) has one.
    pub(crate) fn holds_user_drop(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(self, |part| !part.has_user_drop(types))
    }

    /// A28: whether destroying a value of this type may run code that the body which drops it
    /// does not show: the type, or a type that it stores (not through a reference), runs code when
    /// it is dropped (`runs_on_drop`).
    pub(crate) fn drop_runs_code(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(self, |part| !part.runs_on_drop(types))
    }

    /// A31: whether a value of this type stores (not through a reference) a value of a type
    /// that `found` accepts: in fields, payloads, elements, cells, and the blocks of strong and
    /// weak pointers.
    pub(crate) fn stores_some(
        &self,
        types: &TypeContext<'_>,
        found: impl Fn(&Type) -> bool,
    ) -> bool {
        !types.stored_all(self, |part| !found(part))
    }

    /// A31: whether destroying a value of this type destroys a value of a type that `found`
    /// accepts: it stores one (not through a reference), except that a weak pointer destroys
    /// nothing of what it points at (the last strong owner destroys the block's value).
    pub(crate) fn drops_some(
        &self,
        types: &TypeContext<'_>,
        found: impl Fn(&Type) -> bool,
    ) -> bool {
        !types.stored_all_closed(
            self,
            |part| !found(part),
            |part| {
                matches!(
                    part,
                    Self::Shared(_, SharedKind::RcWeak | SharedKind::ArcWeak)
                )
            },
        )
    }

    /// Whether destroying a value of this type itself, beside what it stores, may run code: a
    /// user `Drop` instance, a function value or a tzroutine body (its environment may hold a
    /// value with one), an `Owned.Function`, or a dyn value (its drop is the vtable's). A type
    /// variable counts as none.
    pub(crate) fn runs_on_drop(&self, types: &TypeContext<'_>) -> bool {
        self.has_user_drop(types)
            || self.is_owned_function(types)
            || matches!(self, Self::Function(..) | Self::Dyn(_) | Self::Once(_))
    }

    /// The function that `for x in ch` receives with and the item type, when `ch` is the std
    /// `Channel<'a>` or its receiving handle `ReceiveOnly<'a>` (TZ03). The name is the standard
    /// library's (`std::`): a module `Channel` of the program, or two that `using` declarations make
    /// visible, does not change what the loop calls.
    pub(crate) fn channel_element(&self, types: &TypeContext<'_>) -> Option<(&'static str, &Type)> {
        match self {
            Self::Record(id, arguments) if types.records[*id].origin == ModuleOrigin::Std => {
                let receive = match types.records[*id].name.as_str() {
                    "Channel.Channel" => "std::Channel.recv",
                    "ReceiveOnly.ReceiveOnly" => "std::ReceiveOnly.recv",
                    _ => return None,
                };
                arguments.first().map(|item| (receive, item))
            }
            _ => None,
        }
    }

    pub(crate) fn sequence_element(&self, types: &TypeContext<'_>) -> Option<&Type> {
        match self {
            Self::Record(id, arguments)
                if types.records[*id].origin == ModuleOrigin::Std
                    && types.records[*id].name == "Seq.Seq" =>
            {
                arguments.first()
            }
            _ => None,
        }
    }

    pub fn contains_reference(&self) -> bool {
        match self {
            Self::Reference(..) => true,
            // `dyn C {r}` may hold shared borrows (A14 Phase 2).
            Self::Dyn(dyn_type) => dyn_type.borrowed,
            Self::Array(element)
            | Self::List(element)
            | Self::Vec(element)
            | Self::FixedArray(element, _)
            | Self::Shared(element, _) => element.contains_reference(),
            Self::Tuple(elements) => elements.iter().any(Self::contains_reference),
            Self::Union(_, arguments) => arguments.iter().any(Self::contains_reference),
            _ => false,
        }
    }

    fn contains_mutable_reference(&self) -> bool {
        match self {
            Self::Reference(_, true) => true,
            Self::Reference(value, false)
            | Self::Array(value)
            | Self::List(value)
            | Self::Vec(value)
            | Self::FixedArray(value, _)
            | Self::Shared(value, _) => value.contains_mutable_reference(),
            Self::Tuple(elements) => elements.iter().any(Self::contains_mutable_reference),
            Self::Union(_, arguments) => arguments.iter().any(Self::contains_mutable_reference),
            // Function signatures describe calls, not stored references; captures are checked separately.
            _ => false,
        }
    }

    pub(crate) fn carries_loans(&self, types: &TypeContext<'_>) -> bool {
        types.remembered(self, recursive::TypeFact::CarriesLoans, || {
            if types.recursive(self) {
                return !types.stored_all(self, |ty| {
                    !matches!(ty, Type::Reference(..) | Type::Function(..))
                        && !matches!(ty, Type::Dyn(dyn_type) if dyn_type.borrowed)
                });
            }
            match self {
                Self::Reference(..) | Self::Function(..) => true,
                Self::Dyn(dyn_type) => dyn_type.borrowed,
                Self::Array(element)
                | Self::List(element)
                | Self::Vec(element)
                | Self::FixedArray(element, _)
                | Self::Shared(element, _) => element.carries_loans(types),
                Self::Tuple(elements) => elements.iter().any(|ty| ty.carries_loans(types)),
                Self::Record(id, args) => {
                    !types.record_fields_all(*id, args, |ty| !ty.carries_loans(types))
                }
                Self::Union(id, args) => {
                    !types.union_payloads_all(*id, args, |ty| !ty.carries_loans(types))
                }
                _ => false,
            }
        })
    }

    /// `carries_loans`, with an `Owned.Function` counted as a value that holds no borrow: its
    /// representation is opaque, so only `Owned.function` makes one, and that rejects an argument
    /// that holds a borrow (A30). A record, tuple, container or union whose borrows can only be in
    /// owned functions thus carries none. The walk visits each type once (`stored_all_closed`), so
    /// types that share parts are not walked again for every path to a part, and it stops at an
    /// owned function.
    pub(crate) fn carries_loans_beside_owned_functions(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all_closed(
            self,
            |ty| {
                ty.is_owned_function(types)
                    || !matches!(ty, Type::Reference(..) | Type::Function(..))
                        && !matches!(ty, Type::Dyn(dyn_type) if dyn_type.borrowed)
            },
            |ty| ty.is_owned_function(types),
        )
    }

    /// Whether a value of this type (or behind any shared reference inside it) may hold a
    /// function/closure environment not already proven owned (`Owned.Function`), or a borrowed
    /// `dyn` / exclusive reference (NC15).
    pub(crate) fn reaches_unproven_function(&self, types: &TypeContext<'_>) -> bool {
        types.reaches_closed(
            self,
            |ty| {
                !ty.is_owned_function(types)
                    && (matches!(ty, Self::Function(..) | Self::Reference(_, true))
                        || matches!(ty, Self::Dyn(dyn_type) if dyn_type.borrowed))
            },
            |ty| ty.is_owned_function(types),
        )
    }

    pub(crate) fn contains_stored_reference(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(self, |ty| {
            !matches!(ty, Self::Reference(..))
                && !matches!(ty, Self::Dyn(dyn_type) if dyn_type.borrowed)
        })
    }

    /// A SIMD vector wider than 128 bits is part of the value itself rather than behind a
    /// pointer (F08 Phase 3). A union counts its payloads although they may share storage.
    pub(crate) fn holds_wide_vector(&self, types: &TypeContext<'_>) -> bool {
        types.remembered(self, recursive::TypeFact::HoldsWideVector, || {
            if types.recursive(self) {
                return false;
            }
            match self {
                Self::Simd(vector) => vector.width > 128,
                Self::Tuple(elements) => elements.iter().any(|ty| ty.holds_wide_vector(types)),
                Self::FixedArray(element, _) => element.holds_wide_vector(types),
                Self::Record(id, args) => {
                    !types.record_fields_all(*id, args, |ty| !ty.holds_wide_vector(types))
                }
                Self::Union(id, args) => {
                    !types.union_payloads_all(*id, args, |ty| !ty.holds_wide_vector(types))
                }
                _ => false,
            }
        })
    }

    pub(crate) fn contains_stored_mutable_reference(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(self, |ty| !ty.contains_mutable_reference())
    }

    /// A13: an exclusive reference is reachable through stored values, records, or references.
    pub(crate) fn reaches_exclusive(&self, types: &TypeContext<'_>) -> bool {
        types.reaches(self, |ty| matches!(ty, Type::Reference(_, true)))
    }

    /// A13 / A46: an exclusive reference or an aggregate with exclusive regions is reachable
    /// through stored values or references.
    pub(crate) fn holds_exclusive_record(&self, types: &TypeContext<'_>) -> bool {
        types.reaches(self, |ty| {
            matches!(ty, Type::Reference(_, true))
                || matches!(ty, Type::Record(id, _) if types.records[*id].exclusive_regions != 0)
                || matches!(ty, Type::Union(id, _) if types.unions[*id].exclusive_regions != 0)
        })
    }

    /// A28: a std type whose contents a builtin writes through a shared reference to it, while
    /// the contents may hold a borrow (a type argument carries loans). The audit of the builtins
    /// of `Builtin` and of `std/` found these: `Mutex.with_lock` and `Cond.wait_with` lend
    /// `ref mut` of a `Mutex`'s contents to a callback, `RwMutex.with_write` that of an
    /// `RwMutex`'s, `OnceValue.get` stores the callback's result, `Atomic.store` and its kin write
    /// the value, `SyncMap.store` and its kin insert into the `RwMutex` that a `SyncMap` holds, and
    /// `Channel.send`, `SendOnly.send`, `DataChannel.send` and the `ErrGroup` (which holds a
    /// `Channel` and a `Mutex`) queue an item that a receive gives back. Every other std type is
    /// written only through `ref mut` or by value: `Rc`, `Arc` and their weak pointers have no
    /// writer (`Rc.get` lends `ref`), and `Cond`, `WaitGroup`, `Once`, `Semaphore`, `Timer`,
    /// `Ticker`, `Context` (whose `after_func` keeps an `Owned.Function`, which holds no borrow)
    /// and the handles of `File`, `Net` and `Process` hold no value of the program that can carry
    /// a loan. A contents type that carries no loans (`Atomic<i64>`, `Mutex<i64>`) cannot hide a
    /// borrow, and a type variable counts as none, as in `reaches_exclusive`: an abstract body's
    /// facts only infer Copy constraints, and each instance is checked with concrete types.
    pub(crate) fn is_mutable_cell(&self, types: &TypeContext<'_>) -> bool {
        matches!(self, Self::Record(id, arguments)
            if types.records[*id].origin == ModuleOrigin::Std
                && matches!(
                    types.records[*id].name.as_str(),
                    "Mutex.Mutex"
                        | "RwMutex.RwMutex"
                        | "OnceValue.OnceValue"
                        | "Atomic.Atomic"
                        | "SyncMap.SyncMap"
                        | "Channel.Channel"
                        | "SendOnly.SendOnly"
                        | "ReceiveOnly.ReceiveOnly"
                        | "DataChannel.Sender"
                        | "DataChannel.Receiver"
                        | "ErrGroup.ErrGroup"
                        | "Job.Job"
                )
                && arguments.iter().any(|argument| argument.carries_loans(types)))
    }

    /// A31: whether a value of this type owns a mutable cell (`is_mutable_cell`): it stores one,
    /// or an `Rc` or `Arc` that it stores shares one, without a reference on the way. A function
    /// value that captures such a value by value shares the cell with its copies.
    pub(crate) fn owns_mutable_cell(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(self, |part| !part.is_mutable_cell(types))
    }

    /// A28: whether code that receives a value of this type may write into a place that the giver
    /// reaches. That needs an exclusive reference (a `ref mut`, or a record with exclusive regions
    /// such as `MatrixView.Mut`; counted when `exclusive` is true) or a mutable cell
    /// (`is_mutable_cell`), reached through stored values, the targets of references, the contents
    /// of `Rc`, `Arc` and their weak pointers, and the parameter and result types of function
    /// types (and the result of a tzroutine body): a callback `put text : ref mut [T] -> unit` is a
    /// writer although its own value holds no exclusive borrow. Each function type is walked once.
    /// The ownership check tracks the stores through both (A31); a cell that an `Rc` or `Arc`
    /// shares is still written behind the other owners' loans (`ownership::lending_bodies`).
    pub(crate) fn lends_mutable(&self, types: &TypeContext<'_>, exclusive: bool) -> bool {
        let functions = std::cell::RefCell::new(Vec::new());
        let reaches = |root: &Type| {
            types.reaches(root, |ty| {
                match ty {
                    Type::Function(parameters, result) => functions
                        .borrow_mut()
                        .extend(parameters.iter().chain([&**result]).cloned()),
                    Type::Once(result) => functions.borrow_mut().push((**result).clone()),
                    _ => {}
                }
                (exclusive
                    && (matches!(ty, Type::Reference(_, true))
                        || matches!(ty, Type::Record(id, _) if types.records[*id].exclusive_regions != 0)
                        || matches!(ty, Type::Union(id, _) if types.unions[*id].exclusive_regions != 0)))
                    || ty.is_mutable_cell(types)
            })
        };
        if reaches(self) {
            return true;
        }
        let mut seen = BTreeSet::new();
        loop {
            let next = functions.borrow_mut().pop();
            let Some(ty) = next else {
                return false;
            };
            if !seen.contains(&ty) {
                if reaches(&ty) {
                    return true;
                }
                seen.insert(ty);
            }
        }
    }

    pub(crate) fn can_capture(&self, types: &TypeContext<'_>) -> bool {
        types.remembered(self, recursive::TypeFact::CanCapture, || {
            // Copying a function value copies its captures, which would drop a resource twice, and
            // would make a second, independent counter or lock out of an `Atomic` or `Mutex`.
            // M23: an `ObjC.Weak` owns a box that its drop frees; a copy would free it twice.
            if self.has_user_drop(types)
                || self.is_owned_function(types)
                || self.is_shared_cell(types)
                || self.objc_weak_target(types).is_some()
                || self.is_objc_block(types)
            {
                return false;
            }
            if types.recursive(self) {
                // The value of an `Arc` is shared, not copied, so what it holds is judged by `Sync` at
                // the pointer and a cell behind it may be reached by every copy (as for a type that
                // is not recursive); only a cell that the value owns outright is copied.
                return types.stored_all_closed(
                    self,
                    |ty| {
                        !matches!(ty, Type::Reference(_, true) | Type::Once(_))
                            && !matches!(ty, Type::Handle(_, kind) if kind.owned())
                            && !matches!(ty, Type::Dyn(dyn_type) if !dyn_type.copy)
                            && !matches!(ty, Type::Shared(_, kind) if !kind.atomic())
                            && !matches!(ty, Type::Shared(value, kind) if !value.can_sync(types) && kind.atomic())
                            && !ty.has_user_drop(types)
                            && !ty.is_owned_function(types)
                            && !ty.is_shared_cell(types)
                            && ty.objc_weak_target(types).is_none()
                            && !ty.is_objc_block(types)
                    },
                    |ty| matches!(ty, Type::Shared(..)),
                );
            }
            match self {
                Self::Reference(_, true)
                | Self::Once(_)
                | Self::Handle(
                    _,
                    HandleKind::Owned
                    | HandleKind::Local
                    | HandleKind::Main
                    | HandleKind::ObjcLocal
                    | HandleKind::ObjcSync
                    | HandleKind::ObjcMain
                    | HandleKind::Interface,
                ) => false,
                // Function values are Send whatever they capture, so they hold only values that may
                // move to another tzroutine: an `Arc` whose value tzroutines may share, never an `Rc` (C10).
                Self::Shared(value, kind) => kind.atomic() && value.can_sync(types),
                // Copying a function value clones its captures, which needs the vtable's clone slot.
                Self::Dyn(dyn_type) => dyn_type.copy,
                Self::Array(element)
                | Self::List(element)
                | Self::Vec(element)
                | Self::FixedArray(element, _) => element.can_capture(types),
                Self::Tuple(elements) => elements.iter().all(|ty| ty.can_capture(types)),
                Self::Record(id, args) => {
                    types.record_fields_all(*id, args, |ty| ty.can_capture(types))
                }
                Self::Union(id, args) => {
                    types.union_payloads_all(*id, args, |ty| ty.can_capture(types))
                }
                _ => true,
            }
        })
    }

    pub(crate) fn can_capture_in_env(&self, types: &TypeContext<'_>) -> bool {
        self.can_capture(types) || matches!(self, Self::Reference(_, true))
    }

    pub fn exportable(&self) -> bool {
        matches!(
            self,
            Self::Integer(8 | 16 | 32 | 64, _) | Self::Binary(32 | 64) | Self::Bool
        )
    }

    /// Whether this type stands for a type that is not known yet: a type variable, an inference
    /// variable, or a constructor variable applied to arguments (`'f<i64>`) or applied in part.
    /// What it stands for is judged where it is substituted, not where it is written.
    fn is_unresolved(&self) -> bool {
        matches!(
            self,
            Self::Variable(_) | Self::Infer(_) | Self::Partial(_) | Self::Application(..)
        )
    }

    pub(crate) fn can_send(&self, types: &TypeContext<'_>) -> bool {
        self.can_send_with(types, None)
    }

    pub(crate) fn can_send_assuming(
        &self,
        types: &TypeContext<'_>,
        assumed: &MarkerPredicate<'_>,
    ) -> bool {
        self.can_send_with(types, Some(assumed))
    }

    fn can_send_with(
        &self,
        types: &TypeContext<'_>,
        assumed: Option<&MarkerPredicate<'_>>,
    ) -> bool {
        let check = || {
            if types.recursive(self) {
                let assumed_send =
                    |ty: &Type| assumed.is_some_and(|pred| pred(MarkerClass::Send, ty));
                return types.stored_all_closed(
                    self,
                    |ty| {
                        if ty.is_unsend_record(types)
                            || matches!(ty, Type::Reference(..))
                            || matches!(ty, Type::Handle(_, kind) if kind.thread_bound())
                            || matches!(ty, Type::Dyn(dyn_type) if !dyn_type.send || dyn_type.borrowed)
                            || matches!(ty, Type::Shared(_, kind) if !kind.atomic())
                        {
                            return false;
                        }
                        if assumed_send(ty) {
                            return true;
                        }
                        !ty.is_unresolved()
                            && !matches!(ty, Type::Shared(value, _) if !value.can_sync_with(types, assumed))
                    },
                    assumed_send,
                );
            }
            match self {
                // A type variable has no known value yet, nor has a constructor variable applied to
                // arguments (`'f<i64>`). `false` keeps `Send<'a>` as a constraint on a generic
                // function, which is checked again for every type that it is used at (as `Sync<'a>`
                // is); `true` would discharge it where the function is written and let an `Rc` through
                // a wrapper of `DataChannel.bounded`, `Mutex.create` or `Parallel.init`. Every kind of type
                // is named here and below, so that a new one has to be judged.
                Self::Reference(..)
                | Self::Handle(
                    _,
                    HandleKind::Local
                    | HandleKind::Main
                    | HandleKind::ObjcLocal
                    | HandleKind::ObjcMain
                    | HandleKind::Interface,
                ) => false,
                Self::Dyn(dyn_type) => dyn_type.send && !dyn_type.borrowed,
                // Rc counts are not atomic. As in Rust, an `Arc<T>` is Send when `T` is Send and
                // Sync: every owner reads the value through a shared borrow, and the last one drops it
                // (C10, F10).
                Self::Shared(value, kind) => {
                    kind.atomic()
                        && (assumed.is_some_and(|pred| pred(MarkerClass::Send, self))
                            || (value.can_send_with(types, assumed)
                                && value.can_sync_with(types, assumed)))
                }
                Self::Record(..) if self.is_unsend_record(types) => false,
                _ if assumed.is_some_and(|pred| pred(MarkerClass::Send, self)) => true,
                Self::Variable(_) | Self::Infer(_) | Self::Partial(_) | Self::Application(..) => {
                    false
                }
                Self::Array(element)
                | Self::List(element)
                | Self::Vec(element)
                | Self::FixedArray(element, _) => element.can_send_with(types, assumed),
                Self::Tuple(elements) => elements.iter().all(|ty| ty.can_send_with(types, assumed)),
                Self::Record(id, args) => {
                    types.record_fields_all(*id, args, |ty| ty.can_send_with(types, assumed))
                        && self
                            .objc_weak_target(types)
                            .is_none_or(|target| target.can_send_with(types, assumed))
                }
                Self::Union(id, args) => {
                    types.union_payloads_all(*id, args, |ty| ty.can_send_with(types, assumed))
                }
                // Plain data, a tzroutine body (its result was judged where it was made) and a function
                // value, whose environment is checked by ownership, not by its call signature.
                Self::Error
                | Self::Integer(..)
                | Self::Binary(_)
                | Self::Decimal(_)
                | Self::FixedPoint(..)
                | Self::Rational(_)
                | Self::Simd(_)
                | Self::Bool
                | Self::Unit
                | Self::Char
                | Self::Utf8Char
                | Self::String
                | Self::Utf8String
                | Self::ArrayView(_)
                | Self::Length(_)
                | Self::Once(_)
                | Self::Handle(_, HandleKind::Owned | HandleKind::Copy | HandleKind::ObjcSync)
                | Self::FnPtr(_)
                | Self::Function(..) => true,
            }
        };
        if assumed.is_none() {
            types.remembered(self, recursive::TypeFact::CanSend, check)
        } else {
            check()
        }
    }

    /// Whether a value of this type stores a value of a recursive type, which may hold a shared
    /// pointer to a block of this type again (C10).
    pub(crate) fn reaches_recursive(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(self, |ty| !types.recursive(ty))
    }

    /// Whether a value of this type owns an `Rc` or `Rc.Weak`, whose counts are not atomic (C10).
    pub(crate) fn holds_rc(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(
            self,
            |ty| !matches!(ty, Type::Shared(_, kind) if !kind.atomic()),
        )
    }

    /// W19: whether a value of this type owns a thread-bound `extern type local` handle.
    pub(crate) fn holds_local_handle(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(
            self,
            |ty| !matches!(ty, Type::Handle(_, kind) if kind.thread_bound()),
        )
    }

    /// W19: whether this type reaches a thread-bound `extern type local` handle (including borrows).
    pub(crate) fn reaches_local_handle(&self, types: &TypeContext<'_>) -> bool {
        types.reaches(
            self,
            |ty| matches!(ty, Type::Handle(_, kind) if kind.thread_bound()),
        )
    }

    /// W19: the display name of the first `extern type local` handle this type reaches.
    pub(crate) fn first_local_handle_name(&self, types: &TypeContext<'_>) -> Option<String> {
        let found = std::cell::RefCell::new(None);
        types.reaches(self, |ty| {
            if matches!(ty, Type::Handle(_, kind) if kind.thread_bound()) {
                let display = ty.display(types);
                let shown = display.strip_prefix("Main.").unwrap_or(&display).to_owned();
                *found.borrow_mut() = Some(shown);
                true
            } else {
                false
            }
        });
        found.into_inner()
    }

    /// M09: whether this type reaches a handle bound to the process main thread (`extern type
    /// main`, `extern class main`), including through borrows.
    pub(crate) fn reaches_main_handle(&self, types: &TypeContext<'_>) -> bool {
        types.reaches(
            self,
            |ty| matches!(ty, Type::Handle(_, kind) if kind.main_thread()),
        )
    }

    /// M09: the display name of the first main-thread handle this type reaches.
    pub(crate) fn first_main_handle_name(&self, types: &TypeContext<'_>) -> Option<String> {
        let found = std::cell::RefCell::new(None);
        types.reaches(self, |ty| {
            if matches!(ty, Type::Handle(_, kind) if kind.main_thread()) {
                let display = ty.display(types);
                let shown = display.strip_prefix("Main.").unwrap_or(&display).to_owned();
                *found.borrow_mut() = Some(shown);
                true
            } else {
                false
            }
        });
        found.into_inner()
    }

    /// W23: whether a value of this type owns an `Anchor<T>`.
    pub(crate) fn holds_thread_bound(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(self, |ty| !ty.is_unsend_record(types))
    }

    /// Whether several threads may hold shared borrows of a value of this type at once, which is
    /// what `Routine.scope` asks of the value it shares and what an `Arc` asks of its value (F10).
    ///
    /// Immutable data is shared freely. Memory changes under a shared borrow in three places:
    /// an `Atomic` (Sync), a `Mutex<T>` (Sync: `Mutex.create` admits only a `T` that may move
    /// between threads, so the type stands for `T` without being looked into), and the counts of
    /// shared pointers (an `Arc` counts atomically and is Sync when its value is; an `Rc` counts
    /// through `Rc.share`'s shared borrow and is never Sync). Function values are Sync: they
    /// capture only values that tzroutines may hold, and `Routine.scope` checks that the environment of
    /// a function it shares is proven owned. Not Sync are a non-`copy` extern handle (host libraries are
    /// rarely thread-safe), a dyn value that is not Copy (it may hide one), a tzroutine body, an exclusive
    /// reference, an `Owned.Function`, a lazy sequence and the GPU handles.
    pub(crate) fn can_sync(&self, types: &TypeContext<'_>) -> bool {
        self.can_sync_with(types, None)
    }

    pub(crate) fn can_sync_assuming(
        &self,
        types: &TypeContext<'_>,
        assumed: &MarkerPredicate<'_>,
    ) -> bool {
        self.can_sync_with(types, Some(assumed))
    }

    fn can_sync_with(
        &self,
        types: &TypeContext<'_>,
        assumed: Option<&MarkerPredicate<'_>>,
    ) -> bool {
        !types.reaches_closed(
            self,
            |ty| !ty.sync_here_with(types, assumed),
            |ty| ty.is_mutex(types) || assumed.is_some_and(|pred| pred(MarkerClass::Sync, ty)),
        )
    }

    fn sync_here_with(
        &self,
        types: &TypeContext<'_>,
        assumed: Option<&MarkerPredicate<'_>>,
    ) -> bool {
        match self {
            // A type variable has no known value yet, nor has a constructor variable applied to
            // arguments (`'f<i64>`). `false` keeps `Sync<'a>` as a constraint on a generic
            // function, which is checked again for every type that it is used at. Every kind of
            // type is named here, so that a new one has to be judged.
            Self::Reference(_, true)
            | Self::Once(_)
            | Self::Handle(
                _,
                HandleKind::Owned
                | HandleKind::Local
                | HandleKind::Main
                | HandleKind::ObjcLocal
                | HandleKind::ObjcMain
                | HandleKind::Interface,
            ) => false,
            // A Copy dyn value holds plain data; any other may hide a host handle.
            Self::Dyn(dyn_type) => dyn_type.copy && !dyn_type.borrowed,
            Self::Shared(_, kind) => kind.atomic(),
            Self::Record(..) if self.is_unsync_record(types) => false,
            _ if assumed.is_some_and(|pred| pred(MarkerClass::Sync, self)) => true,
            Self::Variable(_) | Self::Infer(_) | Self::Partial(_) | Self::Application(..) => false,
            Self::Handle(_, HandleKind::Copy | HandleKind::ObjcSync)
            | Self::Reference(_, false)
            | Self::Record(..)
            // Plain data, and the types whose parts the walk of `can_sync` judges in turn.
            | Self::Error
            | Self::Integer(..)
            | Self::Binary(_)
            | Self::Decimal(_)
            | Self::FixedPoint(..)
            | Self::Rational(_)
            | Self::Simd(_)
            | Self::Bool
            | Self::Unit
            | Self::Char
            | Self::Utf8Char
            | Self::String
            | Self::Utf8String
            | Self::Union(..)
            | Self::Array(_)
            | Self::ArrayView(_)
            | Self::FixedArray(..)
            | Self::Length(_)
            | Self::List(_)
            | Self::Vec(_)
            | Self::Tuple(_)
            | Self::FnPtr(_)
            | Self::Function(..) => true,
        }
    }

    /// Whether a shared borrow of a value of this type reaches memory that other threads change:
    /// an `Atomic` or a `Mutex`, however deep (F10). A reference to a type without it never sees
    /// a change under it, which is what `noalias readonly` on such a parameter asks (PR01).
    #[allow(dead_code)]
    pub(crate) fn has_interior_mutability(&self, types: &TypeContext<'_>) -> bool {
        types.reaches(self, |ty| ty.is_shared_cell(types))
    }

    /// Whether reachable memory is proven immutable under a shared borrow.
    /// Unknown types and callable/host environments cannot supply this proof.
    pub(crate) fn is_frozen(&self, types: &TypeContext<'_>) -> bool {
        !types.reaches(self, |ty| {
            ty.is_shared_cell(types)
                || matches!(ty, Self::Record(id, _) if types.records[*id].opaque())
                || matches!(
                    ty,
                    Self::Error
                        | Self::Variable(_)
                        | Self::Infer(_)
                        | Self::Partial(_)
                        | Self::Application(..)
                        | Self::Shared(..)
                        | Self::Handle(..)
                        | Self::Function(..)
                        | Self::Once(_)
                        | Self::Dyn(_)
                        | Self::Reference(_, true)
                )
        })
    }

    /// Whether a value of this type owns an `Atomic` or `Mutex` outright, not behind an `Arc`.
    pub(crate) fn holds_cell(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all_closed(
            self,
            |ty| !ty.is_shared_cell(types),
            |ty| matches!(ty, Type::Shared(..)),
        )
    }

    /// Whether a value of this type owns an `Arc` or `Arc.Weak` whose value tzroutines may not share
    /// (C10, F10).
    pub(crate) fn holds_unsync_arc(&self, types: &TypeContext<'_>) -> bool {
        !types.stored_all(self, |ty| {
            !matches!(ty, Type::Shared(value, kind) if kind.atomic() && !value.can_sync(types))
        })
    }

    /// Whether a value of this type reaches what makes a host call unsafe to share: a non-`copy`
    /// extern handle, a dyn value that is not Copy, or an `Owned.Function` (C10, W18).
    pub(crate) fn holds_host_state(&self, types: &TypeContext<'_>) -> bool {
        types.reaches(self, |ty| {
            matches!(ty, Type::Handle(_, kind) if kind.owned())
                || matches!(ty, Type::Dyn(dyn_type) if !dyn_type.copy)
                || ty.is_owned_function(types)
        })
    }

    /// Whether a value of this type holds a floating-point number (F15): a binary or decimal float, or a SIMD vector
    /// of them, reached through fields, payloads, elements and the targets of references, the elements of an
    /// exclusive slice (`ref mut [f64..]`) included.
    pub(crate) fn holds_float(&self, types: &TypeContext<'_>) -> bool {
        types.reaches_with_views(self, |ty| {
            ty.is_float() || matches!(ty, Type::Simd(vector) if vector.element().is_float())
        })
    }
}

/// The declarations that give meaning to named types. Type properties,
/// layouts, and code generation read record and union instances through this
/// context so that field and payload types are always substituted with the
/// instance's arguments.
#[derive(Clone, Copy)]
pub struct TypeContext<'a> {
    pub records: &'a [CheckedRecord],
    pub unions: &'a [CheckedUnion],
}

impl TypeContext<'_> {
    /// Like [`Self::reaches`], but also traverses the element types of exclusive slice views
    /// (`Type::ArrayView`). `Type::reaches` stops at slice views for its other users.
    pub(crate) fn reaches_with_views(&self, root: &Type, found: impl Fn(&Type) -> bool) -> bool {
        let mut pending = vec![root.clone()];
        let mut seen = BTreeSet::new();
        while let Some(current) = pending.pop() {
            if !seen.insert(current.clone()) {
                continue;
            }
            let views = std::cell::RefCell::new(Vec::new());
            let hit = self.reaches(&current, |ty| {
                if let Type::ArrayView(element) = ty {
                    views.borrow_mut().push(element.as_ref().clone());
                }
                found(ty)
            });
            if hit {
                return true;
            }
            pending.extend(views.into_inner());
        }
        false
    }
}

/// The qualified names of the record and union declarations by id, which `Type::display_with`
/// writes: the checked declarations have them, and so does `Names` before they are checked, when
/// an anonymous union type is resolved (A24).
pub(crate) trait DeclarationNames {
    fn record_name(&self, id: usize) -> &str;
    fn union_name(&self, id: usize) -> &str;

    /// How a type writes the record `id`: by default from the root namespace, as `Geo::Point`.
    /// A witness of a match writes it as the match's module names it (A24, Copilot review round 5).
    fn record_display(&self, id: usize) -> String {
        type_display(self.record_name(id))
    }

    /// `record_display` for the union `id`.
    fn union_display(&self, id: usize) -> String {
        type_display(self.union_name(id))
    }

    /// `record_display` for the extern type `qualified`.
    fn handle_display(&self, qualified: &str) -> String {
        type_display(qualified)
    }

    /// `record_display` for the class `key` of a `dyn` type.
    fn class_display(&self, key: &str) -> String {
        type_display(key)
    }
}

impl DeclarationNames for TypeContext<'_> {
    fn record_name(&self, id: usize) -> &str {
        &self.records[id].name
    }

    fn union_name(&self, id: usize) -> &str {
        &self.unions[id].name
    }
}

impl DeclarationNames for Names {
    fn record_name(&self, id: usize) -> &str {
        &self.record_names[id]
    }

    fn union_name(&self, id: usize) -> &str {
        &self.union_names[id]
    }
}

impl TypeContext<'_> {
    /// Field types of `Record(id, args)` in declaration order. `args` must
    /// already match the declaration's arity.
    pub fn record_fields(&self, id: usize, args: &[Type]) -> Vec<Type> {
        let record = &self.records[id];
        if args.is_empty() {
            return record.fields.iter().map(|(_, ty)| ty.clone()).collect();
        }
        let substitutions = type_parameter_substitutions(&record.parameters, args);
        record
            .fields
            .iter()
            .map(|(_, ty)| substitute_type_parameters(ty, &substitutions))
            .collect()
    }

    pub fn record_field(&self, id: usize, args: &[Type], field: usize) -> Type {
        let record = &self.records[id];
        let ty = &record.fields[field].1;
        if args.is_empty() {
            return ty.clone();
        }
        substitute_type_parameters(ty, &type_parameter_substitutions(&record.parameters, args))
    }

    pub(crate) fn record_fields_all(
        &self,
        id: usize,
        args: &[Type],
        test: impl Fn(&Type) -> bool,
    ) -> bool {
        let record = &self.records[id];
        if args.is_empty() {
            record.fields.iter().all(|(_, ty)| test(ty))
        } else {
            self.record_fields(id, args).iter().all(test)
        }
    }

    /// Payload types of `Union(id, args)` in case (tag) order; nullary
    /// cases have none. `args` must already match the declaration's arity.
    pub fn union_payloads(&self, id: usize, args: &[Type]) -> Vec<Option<Type>> {
        let union = &self.unions[id];
        if args.is_empty() {
            return union.cases.iter().map(|(_, ty)| ty.clone()).collect();
        }
        let substitutions = type_parameter_substitutions(&union.parameters, args);
        union
            .cases
            .iter()
            .map(|(_, ty)| {
                ty.as_ref()
                    .map(|ty| substitute_type_parameters(ty, &substitutions))
            })
            .collect()
    }

    pub fn union_payload(&self, id: usize, args: &[Type], case: usize) -> Option<Type> {
        let union = &self.unions[id];
        let ty = union.cases[case].1.as_ref()?;
        if args.is_empty() {
            return Some(ty.clone());
        }
        Some(substitute_type_parameters(
            ty,
            &type_parameter_substitutions(&union.parameters, args),
        ))
    }

    pub(crate) fn union_payloads_all(
        &self,
        id: usize,
        args: &[Type],
        test: impl Fn(&Type) -> bool,
    ) -> bool {
        let union = &self.unions[id];
        if args.is_empty() {
            union
                .cases
                .iter()
                .filter_map(|(_, ty)| ty.as_ref())
                .all(test)
        } else {
            self.union_payloads(id, args).iter().flatten().all(test)
        }
    }
}

pub(crate) fn type_parameter_substitutions(
    parameters: &[String],
    args: &[Type],
) -> BTreeMap<String, Type> {
    debug_assert_eq!(parameters.len(), args.len());
    parameters
        .iter()
        .cloned()
        .zip(args.iter().cloned())
        .collect()
}

pub(crate) fn substitute_type_parameters(
    ty: &Type,
    substitutions: &BTreeMap<String, Type>,
) -> Type {
    polymorph::substitute(ty, substitutions)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Builtin {
    Sqrt,
    Floor,
    Ceil,
    Abs,
    MathSqrt,
    MathFloor,
    MathCeil,
    MathTrunc,
    MathRound,
    MathRoundEven,
    MathAbs,
    MathMin,
    MathMax,
    MathClamp,
    MathFma,
    MathCopysign,
    MathIsNan,
    MathIsInfinite,
    MathIsFinite,
    MathPi,
    MathE,
    MathSin,
    MathCos,
    MathTan,
    MathAsin,
    MathAcos,
    MathAtan,
    MathAtan2,
    MathExp,
    MathExp2,
    MathLog,
    MathLog2,
    MathLog10,
    MathPow,
    MathCbrt,
    MathHypot,
    MathSinh,
    MathCosh,
    MathTanh,
    MathAsinh,
    MathAcosh,
    MathAtanh,
    MathExpm1,
    MathLog1p,
    MathLogaddexp,
    MathLogaddexp2,
    MathSinc,
    MathDegrees,
    MathRadians,
    MathFmod,
    MathFloorDiv,
    MathFloorMod,
    MathIeeeRemainder,
    MathModf,
    MathFrexp,
    MathLdexp,
    MathNextafter,
    MathSign,
    MathSignbit,
    ToFloat,
    ToInt,
    Assert,
    /// `$requires` and `$ensures`: a contract line of A21, checked like `assert` with its own
    /// trap kind. Only the checker writes them; `$` is not a token.
    ContractRequires,
    ContractEnsures,
    CloneString,
    CloneUtf8String,
    StringFromUtf8,
    Utf8StringFromString,
    StringIsWellFormed,
    StringToWellFormed,
    ParallelInit,
    /// `Parallel.init_with :: (Sync<'s>, Send<'a>) => i64 -> ref 's -> (ref 's -> i64 -> 'a) -> ['a]` (F22).
    ParallelInitWith,
    /// `Parallel.init_with_worker :: (Sync<'s>, Send<'w>, Send<'a>) => i64 -> ref 's -> (unit -> 'w) -> (ref 's -> ref mut 'w -> i64 -> 'a) -> ['a]` (F22).
    ParallelInitWithWorker,
    ParallelMap,
    ParallelMapRef,
    ParallelReduce,
    /// `Parallel.for_each_chunk :: Send<'a> => i64 -> (i64 -> ref mut ['a..] -> unit) -> ref mut ['a..] -> unit`
    /// runs the callback on disjoint chunks of an exclusive slice in parallel (C08 Phase 2).
    ParallelForEachChunk,
    /// `Parallel.for_each_chunk_with :: (Sync<'s>, Send<'a>) => i64 -> ref 's -> (ref 's -> i64 -> ref mut ['a..] -> unit) -> ref mut ['a..] -> unit` (NC15).
    ParallelForEachChunkWith,
    /// `unreachable : unit -> 'a` traps (GUIDE D-21).
    Unreachable,
    ToString,
    DebugPrintString,
    IOReadLine,
    IOWrite,
    /// `Os.__read :: i32 -> ref utf8string -> (i64 * [ubyte])` (E08): reads a file, a directory, the current directory, or an environment variable.
    OsRead,
    /// `Os.__args :: unit -> (i64 * [ubyte])`: the NUL-terminated command-line arguments after the program name.
    OsArgs,
    /// `Os.__os_version :: unit -> (i64 * [ubyte])` (M17): the host operating-system version string.
    OsVersion,
    /// `Os.__executable_path :: unit -> (i64 * [ubyte])` (M15): the absolute path of the running executable.
    OsExecutablePath,
    /// `Os.__write :: i32 -> ref utf8string -> ref [ubyte] -> i64`: writes a file, or creates or removes a file or directory.
    OsWrite,
    /// `Os.__random :: i64 -> (i64 * [ubyte])`: operating-system random bytes.
    OsRandom,
    /// `Os.__clock :: i32 -> i64`: a monotonic or Unix clock in nanoseconds.
    OsClock,
    /// `Os.__sleep :: i64 -> i64`: sleeps for milliseconds.
    OsSleep,
    /// `Os.__open :: i32 -> ref utf8string -> i64`: opens a file; a negative result is the negated error status.
    OsOpen,
    /// `Os.__handle :: i32 -> i64 -> i64 -> ref [ubyte] -> (i64 * [ubyte])`: reads, writes, or flushes an open file.
    OsHandle,
    /// `Os.__read_into :: i64 -> ref mut [ubyte..] -> i64` (E27): reads directly into a caller-provided buffer;
    /// a non-negative result is the byte count read (0 is EOF), and a negative result is the negated error status.
    OsReadInto,
    /// `Os.__write_slice :: i64 -> ref [ubyte] -> i64` (E27): writes all bytes of a borrowed slice directly to a handle.
    OsWriteSlice,
    /// `Os.__close :: i64 -> i64`: closes an open file.
    OsClose,
    /// `Os.__spawn :: ref utf8string -> ref [ubyte] -> ref [ubyte] -> (i64 * [ubyte])`: runs a program without a
    /// shell, given its NUL-terminated arguments and its input, and returns the encoded outcome.
    OsSpawn,
    /// `Os.__map :: ref utf8string -> (i64 * [ubyte])` (NC11): maps a file read-only. The 16 bytes are the address
    /// and the length of the mapping as little-endian `i64`s (0 and 0 for an empty file). Private to the std
    /// `TensorIO` module.
    OsMap,
    /// `Os.__unmap :: i64 -> i64 -> i64` (NC11): releases the mapping at the address with the length that
    /// `Os.__map` returned. Private to the std `TensorIO` module.
    OsUnmap,
    /// `Net.__resolve :: ref utf8string -> i64 -> (i64 * [ubyte])` (E09): host names to 20-byte address records.
    NetResolve,
    /// `Net.__open :: i32 -> i64 -> i64 -> i64 -> i64 -> (i64 * [ubyte])`: connects, listens, or binds UDP; a
    /// positive handle or the negated status, and the local and peer address records.
    NetOpen,
    /// `Net.__accept :: i64 -> i64 -> (i64 * [ubyte])`: a new handle (or the negated status) and its two address records.
    NetAccept,
    /// `Net.__read :: i32 -> i64 -> i64 -> i64 -> (i64 * [ubyte])`: one TCP receive or one datagram (with its source first).
    NetRead,
    /// `Net.__read_into :: i64 -> ref mut [ubyte..] -> i64 -> i64` (E22): one TCP receive directly into the caller's slice;
    /// bytes read (`>= 0`) or the negated status.
    NetReadInto,
    /// `Net.__write :: i32 -> i64 -> ref [ubyte] -> i64 -> i64 -> i64 -> i64 -> i64`: all of a TCP stream or one datagram.
    NetWrite,
    /// `Net.__open_ctx :: i32 -> i64 -> i64 -> i64 -> ref Context.Context -> (i64 * [ubyte])` (E25).
    NetOpenCtx,
    /// `Net.__accept_ctx :: i64 -> ref Context.Context -> (i64 * [ubyte])` (E25).
    NetAcceptCtx,
    /// `Net.__read_ctx :: i32 -> i64 -> i64 -> ref Context.Context -> (i64 * [ubyte])` (E25).
    NetReadCtx,
    /// `Net.__read_into_ctx :: i64 -> ref mut [ubyte..] -> ref Context.Context -> i64` (E25).
    NetReadIntoCtx,
    /// `Net.__write_ctx :: i32 -> i64 -> ref [ubyte] -> i64 -> i64 -> i64 -> ref Context.Context -> i64` (E25).
    NetWriteCtx,
    /// `Net.__write_vectored :: i32 -> i64 -> ref [ref [ubyte]] -> i64 -> i64` (E23).
    NetWriteVectored,
    /// `Net.__write_vectored_ctx :: i32 -> i64 -> ref [ref [ubyte]] -> ref Context.Context -> i64` (E23).
    NetWriteVectoredCtx,
    /// `Net.__open_unix :: i32 -> ref utf8string -> i64 -> i64` (E23).
    NetOpenUnix,
    /// `Net.__open_unix_ctx :: i32 -> ref utf8string -> ref Context.Context -> i64` (E23).
    NetOpenUnixCtx,
    /// `Net.__accept_unix :: i64 -> i64 -> i64` (E23).
    NetAcceptUnix,
    /// `Net.__accept_unix_ctx :: i64 -> ref Context.Context -> i64` (E23).
    NetAcceptUnixCtx,
    /// `Net.__send_file :: i32 -> i64 -> i64 -> i64 -> i64 -> i64 -> i64` (E26): sends `count` bytes of an open
    /// file from `offset` on a TCP (0) or Unix (1) stream; the bytes sent or the negated status.
    NetSendFile,
    /// `Net.__close :: i32 -> i64 -> i64`: closes a socket or shuts one direction down.
    NetClose,
    /// `Net.__option :: i32 -> i64 -> i64 -> i64` (E22): gets (0) or sets (1) `TCP_NODELAY` on a TCP stream;
    /// `0`/`1` on success or the negated status.
    NetOption,
    /// `Net.__classify :: i32 -> i64`: an `errno` as the declaration-order index of `Net.ErrorKind`.
    NetClassify,
    /// `Unicode.__table_length :: i64 -> i64`: the number of entries of a generated Unicode table
    /// (`src/runtime/unicode.ll`). Private to the std Unicode and Regex modules (D09).
    UnicodeTableLength,
    /// `Unicode.__table_entry :: i64 -> i64 -> i64`: one entry of a generated Unicode table; traps
    /// when the table or the index is out of range.
    UnicodeTableEntry,
    Display,
    Parse,
    Default,
    Hash,
    HashMix,
    DisplayQuoted,
    /// `Array.__set :: i64 -> 'a -> ['a] -> ['a]` replaces one element of an owned array and returns it. It is private
    /// to the std `Array` module, whose `update_at` forwards to it. Like every array function, it takes the array last.
    ArraySet,
    /// `Array.update :: i64 -> ('a -> 'a) -> ['a] -> ['a]` replaces one element of an owned array with the result of
    /// the function and returns the array.
    ArrayUpdate,
    /// `Array.swap :: i64 -> i64 -> ['a] -> ['a]` exchanges two elements of an owned array and returns it.
    ArraySwap,
    /// `Array.write :: i64 -> 'a -> ref mut ['a..] -> unit` replaces one element in place (C08).
    ArrayWrite,
    /// `Array.__blit :: Copy<'a> => i64 -> i64 -> i64 -> ref ['a] -> ref mut ['a..] -> bool` (C13), the bulk path of
    /// the std `Array.blit`: it traps (`BoundsCheck`) unless both ranges lie inside their arrays; then, for an element
    /// type that owns nothing and holds no loan, it copies them with `llvm.memcpy` and returns true. For any other
    /// element type it writes nothing and returns false, and the std function writes element by element.
    ArrayBlit,
    /// `Array.__fill :: Copy<'a> => i64 -> i64 -> ref 'a -> ref mut ['a..] -> bool` (C13), the same for `Array.fill`:
    /// `llvm.memset` for a one-byte element or a zero value, a store loop for the other values.
    ArrayFill,
    /// `Array.__copy_within :: Copy<'a> => i64 -> i64 -> i64 -> ref mut ['a..] -> bool` (C13), the same for
    /// `Array.copy_within`, with `llvm.memmove` because the two ranges may overlap.
    ArrayCopyWithin,
    /// `Array.swap_in :: i64 -> i64 -> ref mut ['a..] -> unit` exchanges two elements in place.
    ArraySwapIn,
    /// `Array.split_at_mut :: i64 -> ref mut ['a..] -> (ref mut ['a..] * ref mut ['a..])`.
    ArraySplitAtMut,
    /// `Array.try_as_fixed :: ref ['a] -> Maybe<ref ['a; N]>` (C21).
    ArrayTryAsFixed,
    /// `Array.try_as_fixed_mut :: ref mut ['a..] -> Maybe<ref mut ['a; N]>` (C21).
    ArrayTryAsFixedMut,
    /// `Array.sub_fixed :: i64 -> ref ['a] -> Maybe<ref ['a; N]>` (C21).
    ArraySubFixed,
    /// `Array.sub_fixed_mut :: i64 -> ref mut ['a..] -> Maybe<ref mut ['a; N]>` (C21).
    ArraySubFixedMut,
    /// `Array.at_mut :: i64 -> ref mut ['a..] -> ref mut 'a` (A51).
    ArrayAtMut,
    /// `Array.try_at_mut :: i64 -> ref mut ['a..] -> Maybe<ref mut 'a>` (A51).
    ArrayTryAtMut,
    /// `Array.prefetch_read :: i64 -> ref ['a] -> unit` (F17): a cache prefetch hint for reading the
    /// element at the index; an index out of range does nothing.
    ArrayPrefetchRead,
    /// `Array.prefetch_write :: i64 -> ref mut ['a..] -> unit` (F17): the same hint for writing.
    ArrayPrefetchWrite,
    /// `FixedArray.init :: (i64 -> 'a) -> ['a; N]`, whose length comes from the expected type (A16).
    FixedArrayInit,
    /// D15: `Fixed` module builtins (`from_raw` / `to_raw`, exact/checked/saturating/rounding arithmetic, and `Fixed.__scalar_div`).
    FixedFromRaw,
    FixedToRaw,
    FixedScale,
    FixedDivExact,
    FixedMulExact,
    FixedRescaleExact,
    FixedRescaleRoundEven,
    FixedRescaleTrunc,
    FixedMulTrunc,
    FixedDivTrunc,
    FixedCheckedAdd,
    FixedCheckedSub,
    FixedCheckedMul,
    FixedCheckedDiv,
    FixedCheckedNeg,
    FixedSaturatingAdd,
    FixedSaturatingSub,
    FixedSaturatingMul,
    FixedWrappingAdd,
    FixedWrappingSub,
    FixedAbs,
    FixedMin,
    FixedMax,
    FixedClamp,
    FixedFloor,
    FixedCeil,
    FixedTrunc,
    FixedRound,
    FixedRoundEven,
    FixedScalarDiv,
    /// D16: `Rational` module builtins (`make` / `checked_make`, `num` / `den` / `to_pair`,
    /// `reciprocal` / `checked_reciprocal`, `abs`, `powi`, rounding, `checked_*`, `approximate`,
    /// and private `Rational.__scalar_op`).
    RationalMake,
    RationalCheckedMake,
    RationalNum,
    RationalDen,
    RationalToPair,
    RationalReciprocal,
    RationalCheckedReciprocal,
    RationalAbs,
    RationalPowi,
    RationalFloor,
    RationalCeil,
    RationalTrunc,
    RationalRound,
    RationalRoundEven,
    RationalCheckedAdd,
    RationalCheckedSub,
    RationalCheckedMul,
    RationalCheckedDiv,
    RationalApproximate,
    RationalScalarOp,
    /// `Dyn.of :: 'a -> 'b`, where the expected type `'b` is a `dyn` type whose classes `'a`
    /// implements (A14). Only a direct application with one argument type-checks.
    DynOf,
    /// `FnPtr.of :: 'f -> FnPtr<'f>`, producing the static C callback wrapper address of a
    /// top-level user function (W22).
    FnPtrOf,
    /// W23: callback-reachable application state (`Anchor`).
    AnchorCreate,
    AnchorRead,
    AnchorUpdate,
    AnchorRelease,
    /// `Anchor.create_shared :: (Send<'a>, Sync<'a>) => 'a -> Anchor.Shared<'a>` (M09 Phase 3):
    /// stores the value in the anchor table for every thread to read.
    AnchorCreateShared,
    /// `Anchor.read_shared :: (ref 'a -> 'b) -> i64 -> Result<'b, Anchor.Error>`: reads a shared
    /// anchor on any thread, also one that has not joined the runtime.
    AnchorReadShared,
    /// `Anchor.__detach :: i64 -> unit`: the body of `Anchor.detach_shared`, private to
    /// `std/Anchor.tz`: the value stays until `Anchor.release_shared` names its token.
    AnchorDetach,
    /// `Anchor.release_shared :: i64 -> bool`: drops the value of a detached shared anchor once no
    /// read holds it; whether the token named one.
    AnchorReleaseShared,
    /// W20: `ZString.literal :: string -> ref ZString`, rewritten to a borrow of static UTF-16+NUL data.
    ZStringLiteral,
    /// M06: `ZUtf8String.literal :: string -> ref ZUtf8String`, rewritten to a borrow of static UTF-8+NUL data.
    ZUtf8StringLiteral,
    /// `ObjC.retain :: ref C -> C`: another strong reference to the same object (M01).
    ObjcRetain,
    /// `ObjC.upcast :: ref C -> ref B`: the borrow seen as a base class; no code (M01).
    ObjcUpcast,
    /// `ObjC.upcast_owned :: C -> B`: the owned value as a base class; no code (M01).
    ObjcUpcastOwned,
    /// `ObjC.downcast :: ref C -> Maybe<D>`: a checked cast that retains on success (M01).
    ObjcDowncast,
    /// `ObjC.sel :: string -> ObjC.Sel`: the selector of a compile-time string (M01).
    ObjcSel,
    /// `ObjC.literal :: string -> NSString`: a constant NSString object (M02).
    ObjcLiteral,
    /// `ObjC.pool :: (unit -> 'a) -> 'a` (M10): calls the function inside an
    /// autorelease pool of its own, with the calling tzroutine kept on its OS thread from the push
    /// to the pop (a pool belongs to one thread).
    ObjcWithAutoreleasePool,
    /// `ObjC.exc_name :: ref ObjC.Exception -> string` (M05): the `-name` of a caught
    /// NSException, or an empty string for any other object.
    ObjcExceptionName,
    /// `ObjC.exc_reason :: ref ObjC.Exception -> string` (M05): the `-reason` of a caught
    /// NSException, else the `-description` of an object that answers it, else an empty string.
    ObjcExceptionReason,
    /// `ObjC.weak :: ref C -> ObjC.Weak<C>` (M23): a weak reference to the object, whose location
    /// is a heap box that `objc_initWeak` registers.
    ObjcWeak,
    /// `ObjC.load :: ref ObjC.Weak<C> -> Maybe<C>` (M23): the object retained
    /// (`objc_loadWeakRetained`), or `None` once it is deallocated.
    ObjcLoadWeak,
    /// `ObjC.dup_weak :: ref ObjC.Weak<C> -> ObjC.Weak<C>` (M23): another weak reference to the
    /// same object, in a box of its own (`objc_copyWeak`).
    ObjcCopyWeak,
    /// `ObjC.set_state :: i64 -> ref C -> unit` (M03): writes an `Anchor` token into the
    /// `tz_state` ivar of an `extern class export` object.
    ObjcSetState,
    /// `ObjC.block :: (i64 -> P1 -> ... -> Pn -> R) -> i64 -> ObjC.Block<(P1 -> ... -> Pn -> R)>`
    /// (M04): creates a heap-allocated Block capturing the `Anchor` token.
    ObjcBlock,
    /// `ObjC.dup_block :: ref ObjC.Block<F> -> ObjC.Block<F>` (M04): retains/copies a Block via
    /// `_Block_copy`.
    ObjcCopyBlock,
    /// `ObjC.call :: ref ObjC.Block<F> -> F` (M04 Phase 2): invokes a Block directly with
    /// all its arguments.
    ObjcCallBlock,
    /// `Com.clone :: ref I -> I` (W25): calls vtable slot 1 (`AddRef`) and returns a new owned reference.
    ComClone,
    /// `Com.cast :: ref I -> Result<J, i32>` (W25): calls vtable slot 0 (`QueryInterface`) with `J`'s IID.
    ComCast,
    /// `Com.create :: string -> i32u -> Result<I, i32>` (W25): calls `CoCreateInstance` on Windows.
    ComCreate,
    /// `Com.iid :: Com.Iid<I>` (W25 Phase 2): type-checked `REFIID` constant for interface `I`.
    ComIid,
    /// `Com.object :: i64 -> M -> I` (W26): allocates a COM object from an Anchor token and `I.Methods`
    /// (or a tuple of 2..=8 `Ij.Methods` in Phase 2).
    ComObject,
    /// `Com.anchor_error :: Anchor.Error -> i32` (W26): maps `Anchor.Error` to its standard COM `HRESULT`.
    ComAnchorError,
    ListCons,
    ListTail,
    ArrayConcat,
    /// `Array.__append :: Copy<'a> => ref ['a] -> ref ['a] -> ['a]` (PR12) is the body of the std `Array.append`, which
    /// asserts first that the total length is an `i64`: one allocation, then each array copied in (`llvm.memcpy` for a
    /// plain element type, a clone of each element for the others).
    ArrayAppend,
    ArrayToList,
    /// `Array.__sort_with :: Copy<'a> => (ref 'a -> ref 'a -> i64) -> ref ['a] -> ['a]` is the stable merge sort behind
    /// the std `Array` sorts, which give it by-value comparers and keys. It is private to the std `Array` module.
    ArraySortBy,
    /// `Array.__sort_with_value :: Copy<'a> => ('a -> 'a -> i64) -> ref ['a] -> ['a]` is the stable merge sort behind
    /// `Array.sort_with`, passing copied values directly to the comparer without an adapter closure.
    ArraySortWith,
    ListMap,
    ListMapRef,
    ListReverse,
    ListToArray,
    ListFoldRef,
    VecEmpty,
    SeqNext,
    SeqState,
    SimdSplat,
    SimdOfLanes2,
    SimdOfLanes4,
    SimdOfLanes8,
    SimdOfLanes16,
    SimdOfLanes32,
    SimdExtract,
    SimdReplace,
    SimdLoad,
    SimdStore,
    SimdSum,
    SimdEq,
    SimdNe,
    SimdLt,
    SimdLe,
    SimdGt,
    SimdGe,
    SimdSelect,
    SimdAll,
    SimdAny,
    SimdToBitmask,
    SimdSaturatingAdd,
    SimdSaturatingSub,
    SimdMin,
    SimdMax,
    SimdReduceMin,
    SimdReduceMax,
    SimdSwizzle,
    SimdAlignr,
    SimdSwizzleLanes16,
    VecWithCapacity,
    VecLength,
    VecCapacity,
    VecIsEmpty,
    VecPush,
    VecPushMut,
    VecPop,
    VecReserve,
    VecTruncate,
    VecClear,
    VecSet,
    VecSwap,
    VecGet,
    VecAt,
    VecClone,
    VecOfArray,
    VecToArray,
    /// `Vec.__view :: ref mut Vec<'a> -> ref mut ['a..]` borrows the initialized elements of a vector as an exclusive
    /// slice, so the in-place `Array` algorithms run on its buffer and its capacity stays. Private to the std `Vec`
    /// module.
    VecView,
    /// `Vec.__set_capacity :: i64 -> Vec<'a> -> Vec<'a>` reallocates the buffer to exactly the given capacity, which
    /// must not be less than the length. Private to the std `Vec` module (the `Capacity` setter of .NET's `List<T>`).
    VecSetCapacity,
    /// `Vec.__insert :: i64 -> 'a -> Vec<'a> -> Vec<'a>` moves the elements from the index on one slot up and stores
    /// the new element there (`List<T>.Insert`). Private to the std `Vec` module.
    VecInsert,
    /// `Vec.__splice :: i64 -> i64 -> ['a] -> Vec<'a> -> Vec<'a>` drops `count` elements at the index, then moves the
    /// elements of an owned array into their place (`RemoveRange` of .NET's `List<T>`, `Vec.append` and
    /// `Vec.insert_range_seq`). Private to the std `Vec` module.
    VecSplice,
    /// `Vec.__extend_slice :: Copy<'a> => ref ['a] -> ref mut Vec<'a> -> unit` (C14) copies the elements of a slice
    /// to the end of the vector in place: one `llvm.memcpy` for elements that need no clone. Private to the std `Vec`
    /// module (`Vec.extend_slice`, `Vec.add_range`).
    VecExtendSlice,
    /// `Vec.__insert_slice :: Copy<'a> => i64 -> ref ['a] -> ref mut Vec<'a> -> unit` (C14) moves the elements from the
    /// index on up and copies the elements of a slice into the gap, without a temporary array. Private to the std `Vec`
    /// module (`Vec.insert_range`).
    VecInsertSlice,
    /// `Vec.__as_slice :: ref Vec<'a> -> ref ['a]` (C14) borrows the initialized elements of a vector as a shared
    /// slice. Private to the std `Vec` module (`Vec.as_slice`).
    VecAsSlice,
    /// `Vec.__at_mut :: i64 -> ref mut Vec<'a> -> ref mut 'a` (C14) borrows one element exclusively; an index outside
    /// the vector traps. Private to the std `Vec` module (`Vec.at_mut`).
    VecAtMut,
    /// `Vec.__extend_from_within :: Copy<'a> => i64 -> i64 -> ref mut Vec<'a> -> unit` (C16) copies the `count`
    /// elements from `start` to the end of the same vector in place: a range outside the elements traps before
    /// anything changes, and the copy reads from the buffer after the growth (one `llvm.memcpy` for elements that need
    /// no clone). Private to the std `Vec` module (`Vec.extend_from_within`).
    VecExtendFromWithin,
    /// `Vec.__pop_mut :: ref mut Vec<'a> -> Maybe<'a>` (C23) removes and returns the last element in place, keeping
    /// capacity. Private to the std `Vec` module (`Vec.pop_mut`).
    VecPopMut,
    /// `Vec.__clear_mut :: ref mut Vec<'a> -> unit` (C23) drops all elements in place and sets length to 0 while
    /// preserving capacity; lowers to a single length store when `!needs_drop`. Private to the std `Vec` module
    /// (`Vec.clear_mut`).
    VecClearMut,
    /// `Vec.__truncate_mut :: i64 -> ref mut Vec<'a> -> unit` (C23) shrinks the vector to at most the given length in
    /// place (negative traps `BoundsCheck`), dropping truncated elements; lowers to a length store without a loop when
    /// `!needs_drop`. Private to the std `Vec` module (`Vec.truncate_mut`).
    VecTruncateMut,
    /// `Vec.__reserve_mut :: i64 -> ref mut Vec<'a> -> unit` (C23) reserves room for at least `additional` more
    /// elements in place using the same doubling rule and `AllocationSize` traps as `Vec.reserve`. Private to the std
    /// `Vec` module (`Vec.reserve_mut`).
    VecReserveMut,
    /// `Vec.__set_capacity_mut :: i64 -> ref mut Vec<'a> -> unit` (C23) reallocates the buffer in place to exactly the
    /// given capacity (`>= length`). Private to the std `Vec` module (`Vec.grow_mut`).
    VecSetCapacityMut,
    /// `Vec.__push_mut :: 'a -> ref mut Vec<'a> -> unit` (C23) appends an element in place under A31 `store_seed`
    /// without `Vec.push_mut`'s direct-call `region_slots` restriction, for polymorphic std container writers such as
    /// `HashMap.insert_mut`. Private to std `Vec` and `HashMap`.
    VecPushMutStd,
    /// `Vec.__push_within :: own 'a -> ref mut Vec<'a> -> unit` (PR71) appends in place when `len < cap`
    /// and traps with `BoundsCheck` otherwise, never reallocating. Private to std modules.
    VecPushWithinStd,
    /// Internal marker emitted only by `fusion_law` for WASM limited-heap accounting of eliminated
    /// bounded allocations (`@tz.wasm.heap_fits`). Never callable from source code.
    WasmHeapFits,
    /// Internal compiler-only primitives emitted by `fusion_law` (GD14) so a fused output buffer
    /// allocation never overtakes traps in the producer loop. Never callable from source code.
    VecTryCapacity,
    VecCapMissing,
    VecCapFailed,
    /// C20 internal `Vec` primitives restricted to compiler-synthesized `<Name>Soa` methods.
    VecGrowOneMut,
    VecPushUnchecked,
    VecAtUnchecked,
    VecSetUnchecked,
    VecPopUnchecked,
    VecSliceWithLen,
    VecMutSliceWithLen,
    /// `Vec.__insert_at :: i64 -> 'a -> Vec<'a> -> Vec<'a>` (PR38) inserts `item` at `index`, shifting `[index..len)`
    /// up with `@llvm.memmove` without cloning or zero-clearing. Private to std `Vec`/`Map`/`Set`.
    VecInsertAt,
    /// `Vec.__remove_at :: i64 -> Vec<'a> -> (Vec<'a> * 'a)` (PR38) removes and returns the element at `index`,
    /// shifting `[index + 1..len)` down with `@llvm.memmove` without cloning or zero-clearing. Private to std
    /// `Vec`/`Map`/`Set`.
    VecRemoveAt,
    /// `Vec.__split_off :: i64 -> Vec<'a> -> (Vec<'a> * Vec<'a>)` (PR38) moves `[at..len)` into a fresh exact-fit
    /// `Vec` with `@llvm.memcpy` and truncates the original to `at`. Private to std `Vec`/`Map`/`Set`.
    VecSplitOff,
    /// `Vec.__append :: Vec<'a> -> Vec<'a> -> Vec<'a>` (PR38) moves all elements of `tail` to the end of `head` with
    /// `@llvm.memcpy` and frees `tail`'s buffer. Private to std `Vec`/`Map`/`Set`.
    VecAppend,
    /// `Vec.__into_array :: own Vec<'a> -> ['a]` (PR40) transfers `{ ptr, len }` directly into `%tz.array` with zero
    /// allocation or copy when `len > 0 && len == cap`, allocates a 1B non-null empty array (freeing any excess
    /// buffer) when `len == 0`, and shrinks with `@tz.realloc` when `0 < len < cap`. Private to stdlib modules.
    VecIntoArray,
    /// `TensorCodec.__to_bytes :: Numeric<'a> => ref ['a] -> [ubyte]` (NC11) copies the storage of the elements,
    /// in the byte order of the target (little-endian on every supported one). Private to the std `TensorCodec`
    /// module.
    TensorCodecToBytes,
    /// `TensorCodec.__of_bytes :: Numeric<'a> => i64 -> i64 -> ref [ubyte] -> ['a]` (NC11) copies `count` elements
    /// from the bytes that start at the offset; a range outside the bytes traps. Private to the std `TensorCodec`
    /// module.
    TensorCodecOfBytes,
    /// `TensorIO.__mmap_slice :: i64 -> i64 -> ref 'b -> ref ['a]` (NC11) is the shared slice of `count` elements
    /// at an address inside a read-only mapping that the borrowed owner keeps mapped. The result holds the loan of
    /// the owner, and nothing owns the elements. Private to the std `TensorIO` module.
    TensorIOMmapSlice,
    CharToU16,
    CharOfU16,
    Utf8CharToU32,
    Utf8CharOfU32,
    Utf8CharOfU32Unchecked,
    StringToCodeUnits,
    StringFromCodeUnits,
    Utf8StringToBytes,
    Utf8StringFromBytes,
    /// `Utf8String.as_bytes :: ref utf8string -> ref [ubyte]` (D19) lends the bytes of the text as a shared slice:
    /// the same pointer and length, no copy. The result holds the loan of the text.
    Utf8StringAsBytes,
    /// `Utf8String.is_valid :: ref [ubyte] -> bool` (D19): whether the bytes are well-formed UTF-8, with the
    /// validator of `Utf8String.from_bytes` (PR05).
    Utf8StringIsValid,
    /// `Utf8String.from_slice :: ref [ubyte] -> Maybe<utf8string>` (D19) copies valid bytes into a new text with one
    /// allocation and `llvm.memcpy`; invalid bytes give `None` without allocating.
    Utf8StringFromSlice,
    /// `Utf8String.from_slice_lossy :: ref [ubyte] -> utf8string` (D32) copies valid UTF-8 bytes directly or replaces
    /// each ill-formed maximal subpart (Unicode Standard §3.9 D93b) with U+FFFD (`EF BF BD`).
    Utf8StringFromSliceLossy,
    /// `String.from_utf8_lossy :: ref [ubyte] -> string` (D32) decodes UTF-8 bytes into a `string`, replacing each
    /// ill-formed maximal subpart (Unicode Standard §3.9 D93b) with U+FFFD (`0xFFFD`).
    StringFromUtf8Lossy,
    /// `Utf8String.__validate_detail :: i64 -> i64 -> ref [ubyte] -> (i64 * i64)` (D32): validates
    /// `bytes[clamp(first)..clamp(last)]` and returns `(valid_up_to, code)` where `code == 0` is valid,
    /// `code == -1` is an incomplete multi-byte prefix at the end, and `code in 1..=3` is the length of the
    /// ill-formed maximal subpart starting at `valid_up_to`. Private to the std `Utf8String` module.
    Utf8StringValidateDetail,
    /// `Utf8String.__borrow_valid_bytes :: i64 -> i64 -> ref [ubyte] -> ref utf8string` (D32) lends the validated
    /// subrange `bytes[clamp(first)..clamp(last)]` as a shared `ref utf8string` with zero allocation or copy,
    /// retaining the loan of the slice. Private to the std `Utf8String` module.
    Utf8StringBorrowValidBytes,
    /// `Utf8String.__from_valid_slice :: i64 -> i64 -> ref utf8string -> utf8string` (D19) copies the bytes of the text
    /// from `first` up to `last` without validating them: the caller checked that both are character boundaries. A
    /// range outside the text traps. Private to the std `Utf8String` module.
    Utf8StringFromValidSlice,
    /// `Utf8String.__from_valid_bytes :: [ubyte] -> utf8string` (D19) takes over a buffer that the caller built from
    /// valid UTF-8 (ASCII changes, copies of whole characters) without validating it. Private to the std
    /// `Utf8String` module.
    Utf8StringFromValidBytes,
    /// `String.__try_from_utf8_slice :: ref [ubyte] -> Maybe<string>` (PR30) validates and counts a UTF-8 byte slice
    /// in a single pass, returning `None` with zero allocations on invalid UTF-8 and allocating only the final
    /// `string` on valid UTF-8. Private to the standard `String`, `Os`, `IO`, and `Cbor` modules.
    StringTryFromUtf8Slice,
    /// `String.__try_from_utf8_owned :: own [ubyte] -> Maybe<string>` (PM27) consumes an owned UTF-8 byte buffer
    /// in a single pass, adopting the heap buffer directly as a compact Latin-1 `string` when all-ASCII and
    /// heap-sized, or building the result and freeing the input on every other path. Private to the standard `File`
    /// module.
    StringTryFromUtf8Owned,
    Utf8StringDecodeAt,
    StringCompare,
    /// `String.__find_from :: i64 -> ref string -> ref string -> Maybe<i64>` (D27): SIMD + Two-Way
    /// forward substring search on a `string` (UTF-16 or compact Latin-1) starting at `start`.
    /// Private to the std `String` and `Regex` modules.
    StringFindFrom,
    /// `String.__rfind :: ref string -> ref string -> Maybe<i64>` (D27): SIMD + Two-Way reverse
    /// substring search on a `string` (UTF-16 or compact Latin-1). Private to the std `String` and
    /// `Regex` modules.
    StringRfind,
    /// `String.__split_single :: ref string -> ref string -> [string]` (PR40): single-pass SIMD
    /// split for a 1-code-unit separator with stack offset buffer and exact single result array
    /// allocation. Private to the std `String` module.
    StringSplitSingle,
    /// `String.__replace_single :: ref string -> ref string -> ref string -> string` (PR40):
    /// single-pass SIMD replace for a 1-code-unit needle with stack offset buffer and exact
    /// single output string allocation. Private to the std `String` module.
    StringReplaceSingle,
    Utf8StringCompare,
    IntMin,
    IntMax,
    IntClamp,
    IntAbs,
    IntUnsignedAbs,
    IntAbsDiff,
    IntCountOnes,
    IntLeadingZeros,
    IntTrailingZeros,
    IntRotateLeft,
    IntRotateRight,
    IntSwapBytes,
    IntReverseBits,
    IntIsPowerOfTwo,
    IntCheckedAdd,
    IntCheckedSub,
    IntCheckedMul,
    IntCheckedDiv,
    IntCheckedRem,
    IntCheckedNeg,
    IntSaturatingAdd,
    IntSaturatingSub,
    IntSaturatingMul,
    IntWrappingPow,
    IntWrappingAdd,
    IntWrappingSub,
    IntWrappingMul,
    IntWrappingNeg,
    IntCheckedPow,
    IntWideningMul,
    IntGcd,
    IntLcm,
    IntCheckedGcd,
    IntCheckedLcm,
    IntDivFloor,
    IntRemFloor,
    /// `Int.select :: Integer<'a> => bool -> 'a -> 'a -> 'a` (D24) eagerly evaluates `(cond, when_true, when_false)`
    /// left-to-right and lowers directly to a single branchless LLVM `select` instruction.
    IntSelect,
    /// `Bytes.load_u16_le :: i64 -> ref [ubyte] -> i16u` (D18) and the other loads read the `W` bytes from the
    /// position as an unsigned integer, in little-endian (`_le`) or big-endian (`_be`) order: one unaligned load
    /// after one check `W <= length && 0 <= position <= length - W` (`BoundsCheck`).
    BytesLoadU16Le,
    BytesLoadU16Be,
    BytesLoadU32Le,
    BytesLoadU32Be,
    BytesLoadU64Le,
    BytesLoadU64Be,
    /// `Bytes.store_u16_le :: i64 -> i16u -> ref mut [ubyte..] -> unit` (D18) and the other stores write the word
    /// in that order after the same check, so a store out of range writes no byte.
    BytesStoreU16Le,
    BytesStoreU16Be,
    BytesStoreU32Le,
    BytesStoreU32Be,
    BytesStoreU64Le,
    BytesStoreU64Be,
    /// `Bytes.push_u16_le :: i16u -> ref mut Vec<ubyte> -> unit` (C16) and the other pushes append the `W` bytes of
    /// the word to the vector in that order: with room for them, one comparison, one unaligned store and one store of
    /// the length; otherwise the buffer grows first, as for `Vec.extend_slice`.
    BytesPushU16Le,
    BytesPushU16Be,
    BytesPushU32Le,
    BytesPushU32Be,
    BytesPushU64Le,
    BytesPushU64Be,
    /// `Bytes.copy_within_repeat :: i64 -> i64 -> i64 -> ref mut [ubyte..] -> unit` and
    /// `Bytes.extend_repeat_within :: i64 -> i64 -> ref mut Vec<ubyte> -> unit` (D24): LZ77 periodic overlapping
    /// repeat copy with `memset` (`distance == 1`), `memcpy` (`distance >= count`), 16B SIMD table swizzle
    /// (`2 <= distance < 16`), and 16B unaligned vector copy (`distance >= 16`) without wild-copy overrun.
    BytesCopyWithinRepeat,
    BytesExtendRepeatWithin,
    /// `Bytes.find :: ubyte -> ref [ubyte] -> Maybe<i64>` (D25) and the other searches return the first (or,
    /// `rfind` / `rfind_sub`, the last) position of the byte (`find_byte2`, `find_byte3`: of any of the bytes) or of the needle
    /// (`find_sub needle bytes`; an empty needle is at 0, or at the length for `rfind_sub`). Each scans the bytes
    /// with 16-byte vectors (8-byte words on WebAssembly without simd128) and no bounds check, and `find_sub` is
    /// Two-Way (linear in the worst case) after a vector filter of the needle's first and last bytes; none traps or
    /// allocates. `find_from start` searches the positions from `start` on (a negative start is 0).
    BytesFindByte,
    BytesFindByteFrom,
    BytesFindByte2,
    BytesFindByte3,
    BytesRfindByte,
    BytesFindSlice,
    BytesRfindSlice,
    /// `Bytes.__write_i64_ascii :: i64 -> i64 -> ref mut [ubyte..] -> i64` (D20) writes the signed
    /// ASCII decimal text of an `i64` into an exclusive byte slice after one bounds check.
    BytesWriteI64Ascii,
    /// `Bytes.__write_u64_ascii :: i64 -> i64u -> ref mut [ubyte..] -> i64` (D20) writes the
    /// unsigned ASCII decimal text of an `i64u` into an exclusive byte slice after one bounds check.
    BytesWriteU64Ascii,
    /// `Bytes.__write_u64_hex_ascii :: i64 -> i64u -> bool -> ref mut [ubyte..] -> i64` (D20)
    /// writes the lowercase or uppercase ASCII hexadecimal text of an `i64u` after one bounds check.
    BytesWriteU64HexAscii,
    /// `ByteWriter.__format_f64 :: f64 -> ref mut [ubyte..] -> i64` (D31) formats an `f64` via
    /// `numeric.ll`'s shortest round-trip formatter into an exclusive byte slice with zero heap
    /// allocation, returning the written byte count or `-1` when the slice is too short.
    ByteWriterFormatF64,
    /// `ByteWriter.__format_f64_fixed :: i64 -> f64 -> ref mut [ubyte..] -> i64` (D31) formats an
    /// `f64` with `precision` (`0..=4096`) fractional digits via `numeric.ll`'s fixed-point
    /// formatter into an exclusive byte slice with zero heap allocation, returning the written
    /// byte count or `-1` when the slice is too short.
    ByteWriterFormatF64Fixed,
    /// `ByteWriter.__write_vec_i64 :: i64 -> ref mut Vec<ubyte> -> unit` (D31) appends signed
    /// ASCII decimal digits directly into a `Vec<ubyte>`'s spare capacity via `integer.ll`.
    ByteWriterWriteVecI64,
    /// `ByteWriter.__write_vec_u64 :: i64u -> ref mut Vec<ubyte> -> unit` (D31) appends unsigned
    /// ASCII decimal digits directly into a `Vec<ubyte>`'s spare capacity via `integer.ll`.
    ByteWriterWriteVecU64,
    /// `ByteWriter.__write_vec_hex :: i64u -> bool -> ref mut Vec<ubyte> -> unit` (D31) appends
    /// lowercase or uppercase ASCII hexadecimal digits directly into a `Vec<ubyte>`'s spare capacity.
    ByteWriterWriteVecHex,
    /// `ByteWriter.__write_vec_f64 :: f64 -> ref mut Vec<ubyte> -> unit` (D31) appends shortest
    /// round-trip ASCII `f64` text directly into a `Vec<ubyte>` via `numeric.ll` with zero temp allocation.
    ByteWriterWriteVecF64,
    /// `ByteWriter.__write_vec_f64_fixed :: i64 -> f64 -> ref mut Vec<ubyte> -> unit` (D31) appends
    /// fixed-point ASCII `f64` text (`0..=4096` fractional digits) directly into a `Vec<ubyte>`.
    ByteWriterWriteVecF64Fixed,
    /// `Checksum.__crc32_update :: i32u -> ref [ubyte] -> i32u` (D21): IEEE 802.3 CRC-32 (`0xEDB88320`)
    /// streaming update. Private to the std `Checksum` module.
    ChecksumCrc32Update,
    /// `Checksum.__crc32c_update :: i32u -> ref [ubyte] -> i32u` (D21): Castagnoli CRC-32C (`0x82F63B78`)
    /// streaming update. Private to the std `Checksum` module.
    ChecksumCrc32cUpdate,
    /// `Checksum.__adler32_update :: i32u -> ref [ubyte] -> i32u` (D21): RFC 1950 Adler-32
    /// streaming update. Private to the std `Checksum` module.
    ChecksumAdler32Update,
    /// `Owned.drop :: 'a -> unit` drops its argument now (B07).
    OwnedDrop,
    /// `Owned.function :: ('a -> 'b) -> Owned.Function<'a, 'b>` (B07).
    OwnedFunction,
    /// `Owned.call :: ref Owned.Function<'a, 'b> -> 'a -> 'b` (B07).
    OwnedCall,
    /// `not :: bool -> bool`; a full application is the `!` operator.
    Not,
    /// `Bool.likely :: bool -> bool` (F24): identity on `bool` that hints `true` is expected (`@llvm.expect.i1`).
    BoolLikely,
    /// `Bool.unlikely :: bool -> bool` (F24): identity on `bool` that hints `false` is expected (`@llvm.expect.i1`).
    BoolUnlikely,
    /// `ignore :: 'a -> unit` drops its argument, as in `do! action |> ignore`.
    Ignore,
    /// `Arena.__next_id :: i64` takes the next arena id from a process-wide atomic counter (C10).
    /// Only the std `Arena` module may call it.
    ArenaNextId,
    /// `BumpArena.__new :: i64 -> i64` allocates a bump-arena state block and optional initial chunk (C17).
    BumpArenaNew,
    /// `BumpArena.__drop :: i64 -> unit` frees every chunk and the state block (C17).
    BumpArenaDrop,
    /// `BumpArena.__reset :: ref mut BumpArena -> unit` resets the cursor to the first chunk in O(1) (C17).
    BumpArenaReset,
    /// `BumpArena.__allocated_bytes :: ref BumpArena -> i64` reads allocated payload bytes (C17).
    BumpArenaAllocatedBytes,
    /// `BumpArena.__capacity :: ref BumpArena -> i64` reads retained chunk capacity in bytes (C17).
    BumpArenaCapacity,
    /// `BumpArena.__alloc_bytes :: i64 -> ref BumpArena -> ref [ubyte]` allocates zeroed bytes (C17).
    BumpArenaAllocBytes,
    /// `BumpArena.__copy_slice :: Copy<'a> => ref ['a] -> ref BumpArena -> ref ['a]` copies flat elements (C17).
    BumpArenaCopySlice,
    /// `BumpArena.__init_slice :: Copy<'a> => i64 -> (i64 -> 'a) -> ref BumpArena -> ref ['a]` initializes flat elements (C17).
    BumpArenaInitSlice,
    /// `BumpArena.__fill_slice :: Copy<'a> => i64 -> 'a -> ref BumpArena -> ref ['a]` fills flat elements (C17).
    BumpArenaFillSlice,
    /// `BumpArena.__alloc :: Copy<'a> => 'a -> ref BumpArena -> ref 'a` stores one flat value (C17).
    BumpArenaAlloc,
    /// `Bench.now :: i64`, called as `Bench.now()`: nanoseconds of a monotonic clock from an
    /// arbitrary origin. Only the `tsuzuri bench` runner defines its clock (G18 D3).
    BenchNow,
    /// `Bench.consume :: 'a -> unit` drops its argument after an optimization barrier, so the
    /// value and the memory it reaches count as observed (G18 D6).
    BenchConsume,
    /// `Alloc.__counter :: i64 -> i64` reads a counting-heap counter (F14).
    /// Only the standard Alloc module may call it.
    AllocCounter,
    /// `Gen.__seed :: i64u`, called as `Gen.__seed()`: the seed of property tests, from
    /// `tsuzuri test --seed` or `llvm::DEFAULT_PROPERTY_SEED`. Only the std `Gen` module may
    /// call it (G18 Phase 3).
    GenSeed,
    /// `Gpu.__open :: i32 -> i32 -> i32` opens the process-wide device of a backend (the tag of
    /// `Gpu.Backend`) with the device features the program's kernels need, and returns a status:
    /// 0 for success. It is `tsuzuri_gpu_open` natively, the import `tsuzuri_gpu.open` under
    /// `--wasm-feature webgpu`, and the constant 1 (unavailable) otherwise. Only the std `Gpu`
    /// module may call it (F09 Phase 2).
    GpuOpen,
    /// `Gpu.__features :: i32`, called as `Gpu.__features()`: the device features that every
    /// kernel of the program needs (F09 Phase 2).
    GpuFeatures,
    /// `Gpu.__run :: i32 -> i64 -> i32 -> ref ['a] -> i64 -> ['b]` runs the kernel of the program's
    /// kernel table on a device, with the lanes of a borrowed input array (or none for `init`),
    /// and returns the new output array; a failing run traps (F09 Phase 2).
    GpuRun,
    /// `Gpu.__select :: i32 -> i64 -> i32 -> i64 -> i32` takes the tag of a `Gpu.Backend`, the
    /// kernel number, the mode (0 map, 1 init), and the lane count of a device call. It returns the
    /// tag of the backend that serves the call and records it for `Gpu.__last`: a named backend
    /// serves it, and `Gpu.Auto` picks the CPU reference (0) or a device by the runtime's cost
    /// rule (F09 Phase 3).
    GpuSelect,
    /// `Gpu.__select_op :: i32 -> i64 -> i32 -> i64 -> i64 -> i32` (NC13 Phase 4): backend choice
    /// for `map2` (mode 2), `reduce` (mode 3), and `matmul` (mode 4), pricing `work_units` and
    /// `total_elements`.
    GpuSelectOp,
    /// `Gpu.__run_map2 :: i32 -> i64 -> ref ['a] -> ref ['b] -> i64 -> ['c]` (NC13 Phase 4).
    GpuRunMap2,
    /// `Gpu.__run_reduce :: i32 -> i64 -> ref ['a] -> 'a` (NC13 Phase 4).
    GpuRunReduce,
    /// `Gpu.__run_matmul :: i32 -> i64 -> i64 -> i64 -> i64 -> ref ['a] -> ref ['a] -> ['a]` (NC13 Phase 4).
    GpuRunMatmul,
    /// `Gpu.__last :: i32`, called as `Gpu.__last()`: the backend tag that `Gpu.__select` or
    /// `Gpu.__select_op` chose for the most recent device call (0 before any) (F09 Phase 3, NC13).
    GpuLast,
    /// `Gpu.__surface :: i32 -> i64 -> i64 -> ref ObjC.Object -> i64` makes a surface of the device of a backend tag
    /// (1 WebGpu, 2 Vulkan) on a CAMetalLayer, `width` x `height` pixels: its number (1 or more), or 0 when it is
    /// unavailable. It traps after the runtime says why on a lost device and on a broken contract (the layer is not a
    /// CAMetalLayer, a size below 1). Only the std `Gpu` module may call it (M12 Phase 2).
    GpuSurface,
    /// `Gpu.__resize :: i64 -> i64 -> i64 -> i32` remakes the swapchain of a surface at `width` x `height`: 0, or 1 when
    /// it is unavailable; it traps as `Gpu.__surface` does (M12 Phase 2).
    GpuResize,
    /// `Gpu.__present :: ref [i32u] -> i64 -> i32` copies `width * height` pixels to a drawable of a surface and presents
    /// it: 0, or 1 when the surface cannot present now; it traps as `Gpu.__surface` does (M12 Phase 2).
    GpuPresent,
    /// `Gpu.__surface_release :: i64 -> unit` releases a surface and its reference to the layer (the drop of
    /// `Gpu.Surface`, M12 Phase 2).
    GpuSurfaceRelease,
    /// `Domain.__run :: (unit -> 'a) -> Result<'a, (i64 * i64)>` calls the closure inside a failure
    /// domain (`tsuzuri_domain_run` of src/runtime/trap.c): `Ok` with its value, or `Error (site, kind)`
    /// when it trapped (B10 Phase 2). Only `Domain.run` calls it.
    DomainRun,
    /// `Domain.__message :: i64 -> string`: the text of a trap site, `<reason> at <path>:<line>:<column>`
    /// where the build has the place, the reason alone where it does not (B10 Phase 2).
    DomainMessage,
    /// `Rc.new :: 'a -> Rc<'a>` moves a value into a new reference-counted block (C10 Phase 2).
    RcNew,
    /// `Rc.new_cyclic :: (Rc.Weak<'a> -> 'a) -> Rc<'a>` constructs a value given a weak pointer to
    /// its own block while strong == 0 (A54).
    RcNewCyclic,
    /// `Rc.share :: ref Rc<'a> -> Rc<'a>` adds a strong pointer to the same block.
    RcShare,
    /// `Rc.get :: ref Rc<'a> -> ref 'a` borrows the shared value.
    RcGet,
    /// `Rc.strong_count :: ref Rc<'a> -> i64`.
    RcStrongCount,
    /// `Rc.weak_count :: ref Rc<'a> -> i64`, the number of `Rc.Weak` pointers.
    RcWeakCount,
    /// `Rc.try_unwrap :: Rc<'a> -> Result<'a, Rc<'a>>` moves the value out of the last strong pointer.
    RcTryUnwrap,
    /// `Rc.downgrade :: ref Rc<'a> -> Rc.Weak<'a>`.
    RcDowngrade,
    /// `Rc.upgrade :: ref Rc.Weak<'a> -> Maybe<Rc<'a>>`, `None` once the value is dropped.
    RcUpgrade,
    /// `Rc.ptr_eq :: ref Rc<'a> -> ref Rc<'a> -> bool`: whether both point to one block.
    RcPtrEq,
    /// The `Arc` versions, which count with atomic operations.
    ArcNew,
    ArcNewCyclic,
    ArcShare,
    ArcGet,
    ArcStrongCount,
    ArcWeakCount,
    ArcTryUnwrap,
    ArcDowngrade,
    ArcUpgrade,
    ArcPtrEq,
    /// `Routine.scope :: (Sync<'s>, Send<'a>) => ref 's -> i64 -> (ref 's -> i64 -> 'a) -> ['a]`
    /// (TZ11): runs the callback once per index below a count, each on a tzroutine of its own,
    /// which may wait (for the others too), lending every child the same shared borrow, and returns
    /// the results in index order (the successor of `Task.scope`, which TZ12 removed).
    RoutineScope,
    /// `Atomic.create :: AtomicValue<'a> => 'a -> Atomic<'a>` (F10).
    AtomicCreate,
    /// `Atomic.load :: AtomicValue<'a> => ref Atomic<'a> -> 'a`.
    AtomicLoad,
    /// `Atomic.store :: AtomicValue<'a> => ref Atomic<'a> -> 'a -> unit`.
    AtomicStore,
    /// `Atomic.swap :: AtomicValue<'a> => ref Atomic<'a> -> 'a -> 'a`.
    AtomicSwap,
    /// `Atomic.compare_exchange cell expected desired`: `Ok previous` after writing `desired`,
    /// or `Error current` without writing.
    AtomicCompareExchange,
    /// `Atomic.fetch_add :: (AtomicValue<'a>, Integer<'a>) => ref Atomic<'a> -> 'a -> 'a`
    /// returns the value before it wrapped around; `fetch_sub`, `fetch_and`, `fetch_or` and
    /// `fetch_xor` likewise.
    AtomicFetchAdd,
    AtomicFetchSub,
    AtomicFetchAnd,
    AtomicFetchOr,
    AtomicFetchXor,
    /// `Atomic.into_inner :: Atomic<'a> -> 'a`.
    AtomicIntoInner,
    /// `Mutex.create :: Send<'a> => 'a -> Mutex<'a>`.
    MutexCreate,
    /// `Mutex.with_lock :: Send<'b> => ref Mutex<'a> -> (ref mut 'a -> 'b) -> 'b` runs the
    /// callback once while the calling thread holds the lock (`with` is a keyword, which cannot
    /// follow a dot, so the name is `with_lock` as `Bench.with_input` is).
    MutexWith,
    /// `Mutex.into_inner :: Mutex<'a> -> 'a`.
    MutexIntoInner,
    /// `DataChannel.bounded :: Send<'a> => i64 -> (DataChannel.Sender<'a> * DataChannel.Receiver<'a>)`
    /// makes a channel that holds up to the given number of items (F10 Phase 2).
    DataChannelBounded,
    /// `DataChannel.send :: ref DataChannel.Sender<'a> -> 'a -> Result<unit, 'a>`: waits while the channel
    /// is full; `Error item` when no receiver is left.
    DataChannelSend,
    /// `DataChannel.recv :: ref DataChannel.Receiver<'a> -> Maybe<'a>`: waits while the channel is empty
    /// and a sender is left; `None` when it is empty and closed.
    DataChannelRecv,
    /// `DataChannel.clone_sender :: ref DataChannel.Sender<'a> -> DataChannel.Sender<'a>`.
    DataChannelCloneSender,
    /// `DataChannel.__close_sender` and `__close_receiver`, the bodies of the `Drop` instances in
    /// `std/DataChannel.tz`: private to that module.
    DataChannelCloseSender,
    DataChannelCloseReceiver,
    /// `Routine.go :: own Owned.Function<unit, unit> -> unit` runs the owned function once in a new
    /// tzroutine and then drops it: `tzroutine { }` as a function value (TZ02).
    RoutineGo,
    /// `Routine.yield :: unit -> unit` gives the processor to another tzroutine (Go's `runtime.Gosched`).
    RoutineYield,
    /// `Routine.count :: unit -> i64`: the tzroutines alive, plus one for the calling thread.
    RoutineCount,
    /// `Routine.max_procs :: unit -> i64`: the OS threads that run tzroutines at once (`TSUZURI_MAXPROCS`).
    RoutineMaxProcs,
    /// `Routine.cpu_count :: unit -> i64`: the online CPUs.
    RoutineCpuCount,
    /// `Routine.with_locked_thread :: (unit -> 'a) -> 'a` (TZ08): calls the function with the calling
    /// tzroutine kept on its OS thread (Go's `runtime.LockOSThread`), for host APIs bound to a thread.
    RoutineWithLockedThread,
    /// `MainThread.post :: own Owned.Function<unit, unit> -> unit` (M09): queues the owned function
    /// for the process main thread, which calls it once and drops it when it handles its queue.
    MainThreadPost,
    /// `MainThread.after :: i64 -> own Owned.Function<unit, unit> -> unit`: the same, at least that
    /// many nanoseconds later.
    MainThreadAfter,
    /// `MainThread.is_current :: unit -> bool`: whether the calling thread is the process main thread.
    MainThreadIsCurrent,
    /// `Channel.make :: Send<'a> => i64 -> Channel<'a>` (TZ03): Go's `make(chan T, n)`; 0 is unbuffered.
    ChannelMake,
    /// `Channel.send :: ref Channel<'a> -> 'a -> unit`: waits for a receiver or room; traps on a
    /// closed channel.
    ChannelSend,
    /// `Channel.recv :: ref Channel<'a> -> Maybe<'a>`: waits for an item; `None` once closed and empty.
    ChannelRecv,
    /// `Channel.try_send :: ref Channel<'a> -> 'a -> Result<unit, Channel.SendError<'a>>`: never waits.
    ChannelTrySend,
    /// `Channel.try_recv :: ref Channel<'a> -> Channel.Received<'a>`: never waits.
    ChannelTryRecv,
    /// `Channel.close :: ref Channel<'a> -> unit`: traps when it is closed already.
    ChannelClose,
    /// `Channel.len :: ref Channel<'a> -> i64` and `Channel.cap`.
    ChannelLength,
    ChannelCapacity,
    /// `Channel.share :: ref Channel<'a> -> Channel<'a>`: one more handle of the same channel.
    ChannelShare,
    /// `Channel.__release`, the body of the `Drop` instance in `std/Channel.tz`: private to that module.
    ChannelRelease,
    /// `Channel.send_only :: ref Channel<'a> -> SendOnly<'a>` and `Channel.receive_only` (TZ03
    /// Phase 2): one more handle of the channel that can only send, or only receive (Go's `chan<- T`
    /// and `<-chan T`). The operations of the two handles are the `SendOnly.*` and `ReceiveOnly.*`
    /// below; the block and the code are the channel's.
    ChannelSendOnly,
    ChannelReceiveOnly,
    SendOnlySend,
    SendOnlyTrySend,
    SendOnlyClose,
    SendOnlyLength,
    SendOnlyCapacity,
    SendOnlyShare,
    SendOnlyRelease,
    ReceiveOnlyRecv,
    ReceiveOnlyTryRecv,
    ReceiveOnlyLength,
    ReceiveOnlyCapacity,
    ReceiveOnlyShare,
    ReceiveOnlyRelease,
    /// `Time.sleep :: i64 -> unit` (TZ05): Go's `time.Sleep`. A tzroutine waits without its
    /// thread; 0 or less yields. The timers are builtins of the always-loaded `Time`, whose std
    /// source stays as it was, so that a program without them loads and emits what it did.
    TimeSleep,
    /// `Time.after :: i64 -> Channel<i64>`: Go's `time.After`, a channel of one item that receives
    /// the time once the nanoseconds have passed.
    TimeAfter,
    /// `Time.tick :: i64 -> Channel<i64>`: Go's `time.Tick`; it stops once the runtime holds the
    /// channel's only handle. A period of 0 or less traps.
    TimeTick,
    /// `Time.after_func :: i64 -> Owned.Function<unit, unit> -> Timer`: Go's `time.AfterFunc`.
    TimeAfterFunc,
    /// `Time.nanosecond`, `microsecond`, `millisecond`, `second`, `minute` and `hour :: i64`: the
    /// lengths in nanoseconds (Go's `time.Duration` constants).
    TimeNanosecond,
    TimeMicrosecond,
    TimeMillisecond,
    TimeSecond,
    TimeMinute,
    TimeHour,
    /// `Timer.__create :: i64 -> Timer`: Go's `time.NewTimer`. Private to `std/Timer.tz`.
    TimerCreate,
    /// `Timer.__channel :: ref Timer -> Channel<i64>`: a handle of the timer's channel, behind
    /// `Timer.channel` (std), whose source names `Channel` so that a program naming `Timer` loads it.
    TimerChannel,
    /// `Timer.__stop :: ref Timer -> bool`: true when the timer had not fired.
    TimerStop,
    /// `Timer.__reset :: ref Timer -> i64 -> bool`: fires the nanoseconds from now; true when it
    /// had not fired.
    TimerReset,
    /// `Timer.__free`, the body of the `Drop` instance in `std/Timer.tz`.
    TimerFree,
    /// `Ticker.__create :: i64 -> Ticker`: Go's `time.NewTicker`; a period of 0 or less traps.
    TickerCreate,
    /// `Ticker.__channel :: ref Ticker -> Channel<i64>`, behind `Ticker.channel` (std).
    TickerChannel,
    /// `Ticker.__stop :: ref Ticker -> unit`.
    TickerStop,
    /// `Ticker.__reset :: ref Ticker -> i64 -> unit`: the new period, counted from now.
    TickerReset,
    /// `Ticker.__free`, the body of the `Drop` instance in `std/Ticker.tz`.
    TickerFree,
    /// `WaitGroup.create :: unit -> WaitGroup` (TZ06): Go's `sync.WaitGroup`, a counter that
    /// `WaitGroup.wait` waits to see at zero. The handle is a counted block; `share` makes another.
    WaitGroupCreate,
    /// `WaitGroup.add :: ref WaitGroup -> i64 -> unit`: a counter below zero traps.
    WaitGroupAdd,
    /// `WaitGroup.wait :: ref WaitGroup -> unit`.
    WaitGroupWait,
    /// `WaitGroup.share :: ref WaitGroup -> WaitGroup`.
    WaitGroupShare,
    /// `WaitGroup.go :: ref WaitGroup -> Owned.Function<unit, unit> -> unit` (Go 1.25's `wg.Go`):
    /// counts one, runs the function on a new tzroutine and takes the one away when it returns. A
    /// builtin, as `Routine.go` is, so that the function's environment is checked where it is made.
    WaitGroupGo,
    /// `WaitGroup.__drop`, the body of the `Drop` instance in `std/WaitGroup.tz`.
    WaitGroupDrop,
    /// `Once.create :: unit -> Once`: Go's `sync.Once`; `Once.call` (std) runs a function once.
    OnceCreate,
    /// `Once.__begin :: ref Once -> bool`: true for the one caller that runs the function; the
    /// others wait until it is done. Private to `std/Once.tz`.
    OnceBegin,
    /// `Once.__end :: ref Once -> unit`: the function is done.
    OnceEnd,
    /// `Once.done :: ref Once -> bool`.
    OnceDone,
    /// `Once.share :: ref Once -> Once`.
    OnceShare,
    /// `Once.__drop`, the body of the `Drop` instance in `std/Once.tz`.
    OnceDrop,
    /// `OnceValue.create :: unit -> OnceValue<'a>`: a cell that a function fills once.
    OnceValueCreate,
    /// `OnceValue.get :: (Send<'a>, Sync<'a>) => ref OnceValue<'a> -> (unit -> 'a) -> ref 'a`:
    /// the first caller makes the value; every caller borrows it (Go's `sync.OnceValue`).
    OnceValueGet,
    /// `OnceValue.into_inner :: OnceValue<'a> -> Maybe<'a>`.
    OnceValueIntoInner,
    /// `RwMutex.create :: Send<'a> => 'a -> RwMutex<'a>`: Go's `sync.RWMutex` with its value.
    RwMutexCreate,
    /// `RwMutex.with_read :: Send<'b> => ref RwMutex<'a> -> (ref 'a -> 'b) -> 'b`: readers share.
    RwMutexWithRead,
    /// `RwMutex.with_write :: Send<'b> => ref RwMutex<'a> -> (ref mut 'a -> 'b) -> 'b`.
    RwMutexWithWrite,
    /// `RwMutex.into_inner :: RwMutex<'a> -> 'a`.
    RwMutexIntoInner,
    /// `Cond.create :: unit -> Cond` (TZ06 Phase 2): a condition to wait for with any `Mutex`.
    CondCreate,
    /// `Cond.wait_with :: Send<'b> => ref Cond -> ref Mutex<'a> -> (ref 'a -> bool) -> (ref mut 'a -> 'b) -> 'b`:
    /// locks, waits until the predicate holds, and calls the body under the lock.
    CondWaitWith,
    /// `Cond.signal :: ref Cond -> unit` and `Cond.broadcast`.
    CondSignal,
    CondBroadcast,
    /// `Cond.share :: ref Cond -> Cond`.
    CondShare,
    /// `Cond.__drop`, the body of the `Drop` instance in `std/Cond.tz`.
    CondDrop,
    /// `Semaphore.create :: i64 -> Semaphore`: `x/sync/semaphore.Weighted` of the capacity.
    SemaphoreCreate,
    /// `Semaphore.acquire :: ref Semaphore -> i64 -> unit`, `try_acquire` (`-> bool`) and
    /// `release`.
    SemaphoreAcquire,
    SemaphoreTryAcquire,
    SemaphoreRelease,
    /// `Semaphore.share :: ref Semaphore -> Semaphore`.
    SemaphoreShare,
    /// `Semaphore.__drop`, the body of the `Drop` instance in `std/Semaphore.tz`.
    SemaphoreDrop,
    /// `SyncMap.__replace :: 'a -> ref mut 'a -> 'a` (TZ06 Phase 3): puts the value in the place
    /// and returns what was there, so that `std/SyncMap.tz` rebuilds the map under the write lock
    /// while the place always holds a whole map. Private to that module.
    SyncMapReplace,
    /// `Context.__background :: unit -> Context` (TZ07): the root of a tree of cancellation. The
    /// `Context` builtins are the runtime's contexts (`tsuzuri_tz_ctx_*`), private to
    /// `std/Context.tz`, which wraps them.
    ContextBackground,
    /// `Context.__with_cancel :: ref Context -> Context`: a child.
    ContextWithCancel,
    /// `Context.__with_timeout :: ref Context -> i64 -> Context`: a child whose deadline is the
    /// nanoseconds from now (the runtime reads the clock).
    ContextWithTimeout,
    /// `Context.__with_deadline :: ref Context -> i64 -> Context`: a child whose deadline is the
    /// time of the monotonic clock.
    ContextWithDeadline,
    /// `Context.__cancel :: ref Context -> unit`.
    ContextCancel,
    /// `Context.__done :: ref Context -> Channel<unit>`: a new handle of the done channel.
    ContextDone,
    /// `Context.__err :: ref Context -> i64`: 0 running, 1 canceled, 2 deadline exceeded.
    ContextErr,
    /// `Context.__deadline :: ref Context -> i64`: `i64` max without a deadline.
    ContextDeadline,
    /// `Context.__share :: ref Context -> Context`.
    ContextShare,
    /// `Context.__release`, the body of the `Drop` instance of `Context`.
    ContextRelease,
    /// `Context.__after_func :: ref Context -> Owned.Function<unit, unit> -> Context.AfterFunc`
    /// (TZ07 Phase 3): a dormant timer of the runtime that the cancel wakes.
    ContextAfterFunc,
    /// `Context.__stop_after :: ref Context.AfterFunc -> bool`.
    ContextStopAfter,
    /// `Context.__free_after`, the body of the `Drop` instance of `Context.AfterFunc`.
    ContextFreeAfter,
    /// Test-only `Int.test_add : Integer<'a> => 'a -> 'a -> 'a` exercises
    /// multi-argument, constrained builtins.
    #[cfg(test)]
    TestAdd,
    /// Test-only `Int.test_unsigned : Integer<'a> => 'a -> UnsignedOf<'a>`.
    #[cfg(test)]
    TestUnsigned,
    /// Test-only `Int.test_widen : Integer<'a> => 'a -> WidenOf<'a>`.
    #[cfg(test)]
    TestWiden,
}

#[path = "check/builtins.rs"]
mod builtins;
pub use builtins::*;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FunctionRef {
    User(usize),
    Builtin(BuiltinInstance),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub parameters: Vec<Type>,
    pub result: Type,
}

impl Signature {
    pub(crate) fn as_type(&self) -> Type {
        Type::function(self.parameters.clone(), self.result.clone())
    }
}

/// Whether a module comes from the user's project or the standard library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleOrigin {
    User,
    Std,
}

/// Generated method role of an `Index` / `IndexMut` / `IndexBorrowMut` / `AddAssign`..`RemAssign` instance (A37, A38, NC20).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndexMethodKind {
    Read { borrows_base: bool },
    Write,
    BorrowMut,
    AssignOp(BinaryOp),
}

impl IndexMethodKind {
    pub(crate) fn base_param_index(self) -> usize {
        match self {
            Self::Read { .. } | Self::BorrowMut | Self::AssignOp(_) => 1,
            Self::Write => 2,
        }
    }

    pub(crate) fn is_view(self) -> bool {
        matches!(self, Self::Read { borrows_base: true })
    }
}

/// Where a function comes from (GUIDE D-22). Generated helpers inherit the
/// module origin and test of the function that created them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunctionOrigin {
    pub module: ModuleOrigin,
    pub provenance: Provenance,
    pub parent: Option<usize>,
    pub test: Option<usize>,
    /// The `bench` declaration that the function belongs to (G18).
    pub bench: Option<usize>,
    /// The CPU levels that `@cpu` also compiles the function for, bit `L` for level `L` of
    /// `syntax::CPU_TARGETS` (F08 Phase 3). Generated helpers have none.
    pub cpu: u8,
    /// F18: `@inline` / `@inline(always)` / `@inline(never)` hint on the declaration.
    pub inline: Option<crate::syntax::InlineHint>,
    /// F18: `@cold` hint on the declaration.
    pub cold: bool,
    pub pure: bool,
    pub pure_values: bool,
    /// The effect attributes of the declaration (A20). Generated helpers have none.
    pub asserts: Asserts,
    /// The `@trusted` mark of an extern function (E15): `None` without one, else the bits of its
    /// properties (`syntax::TRUSTED_PROPERTIES`). Other functions have none.
    pub trusted: Option<u8>,
    /// A37/A38: generated method role of an `Index` or `IndexMut` instance.
    pub(crate) index_method: Option<IndexMethodKind>,
    /// GC34: method of a user/std `Add`..`Pow`/`Neg` instance (operators pass `BorrowOperand`).
    pub(crate) arithmetic_method: bool,
    /// A39: whether the module that wrote this function uses edition 2027+ parameter/field-borrow rules.
    pub(crate) field_borrows: bool,
    /// NS05: whether this function's body was handwritten by a user (including handwritten
    /// `instance` methods and `class` default methods, excluding `deriving` and `dyn` vtables).
    pub(crate) user_written_body: bool,
    /// A52: whether this function is an operation declared in a `.tc` computation builder module.
    pub(crate) computation_builder: bool,
    /// A49: whether this function declared `const` parameters or referenced one as a value.
    pub(crate) const_generic: bool,
}

/// A set of effect attributes (`crate::syntax::EffectKind`), one bit each (A20).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asserts(pub u8);

impl Asserts {
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn contains(self, kind: crate::syntax::EffectKind) -> bool {
        self.0 & kind.bit() != 0
    }

    pub fn insert(&mut self, kind: crate::syntax::EffectKind) {
        self.0 |= kind.bit();
    }

    /// The attributes of the set, in `EffectKind::ALL` order.
    pub fn kinds(self) -> impl Iterator<Item = crate::syntax::EffectKind> {
        crate::syntax::EffectKind::ALL
            .into_iter()
            .filter(move |kind| self.contains(*kind))
    }
}

impl FunctionOrigin {
    /// A function written in a module of the given origin.
    pub(crate) fn source(module: ModuleOrigin) -> Self {
        Self {
            module,
            provenance: Provenance::User,
            parent: None,
            test: None,
            bench: None,
            cpu: 0,
            inline: None,
            cold: false,
            pure: false,
            pure_values: false,
            asserts: Asserts(0),
            trusted: None,
            index_method: None,
            arithmetic_method: false,
            field_borrows: false,
            user_written_body: true,
            computation_builder: false,
            const_generic: false,
        }
    }

    /// The origin of a helper that the function `parent` with this origin generates.
    pub(crate) fn generated(self, parent: usize) -> Self {
        Self {
            provenance: Provenance::Generated,
            parent: Some(parent),
            cpu: 0,
            inline: None,
            cold: false,
            pure: false,
            asserts: Asserts(0),
            trusted: None,
            index_method: None,
            arithmetic_method: false,
            ..self
        }
    }

    /// Prefix of user-facing function attributes (`@inline... `, `@cold `, `@no_alloc `, ...) for hover.
    pub fn attribute_prefix(self) -> String {
        let mut out = String::new();
        if let Some(inline) = self.inline {
            out.push_str(inline.display());
            out.push(' ');
        }
        if self.cold {
            out.push_str("@cold ");
        }
        for kind in self.asserts.kinds() {
            out.push('@');
            out.push_str(kind.name());
            out.push(' ');
        }
        out
    }
}

/// A parsed module and its origin, as `check_modules` receives it.
#[derive(Clone, Copy)]
pub struct ModuleInput<'a> {
    /// The module key that qualifies its declarations inside the compiler.
    pub name: &'a str,
    pub program: &'a Program,
    pub origin: ModuleOrigin,
    /// The namespace that, with the file stem, forms the module's full name; empty for std.
    pub namespace: &'a str,
    /// The root package's `Main.tz`, the only module that may hold the entry point.
    pub entry: bool,
    /// The edition that the module's source was read with; its name is an identifier of it.
    pub edition: crate::syntax::Edition,
    /// The dependency package that owns the module, `None` for the root package, for sources
    /// without a manifest, and for std (W1005).
    pub package: Option<&'a crate::package::PackageId>,
    /// What the module's code may name (E30, `SourceInput::scope`).
    pub scope: Option<&'a crate::package::PackageScope>,
    /// E35: treat the root package as a dependency for the orphan-instance rule only.
    pub orphan_as_dependency: bool,
}

#[derive(Clone, Debug)]
pub struct CheckedModule {
    pub records: Vec<CheckedRecord>,
    pub unions: Vec<CheckedUnion>,
    pub functions: Vec<CheckedFunction>,
    pub entry: Option<usize>,
    pub tests: Vec<CheckedTest>,
    /// The `bench` declarations, whose functions take an iteration count and return nanoseconds.
    pub benches: Vec<CheckedBench>,
    /// Warnings in source traversal order; they never fail a check or build.
    pub warnings: Vec<Diagnostic>,
    /// Concrete Drop type -> specialized `Drop.drop` function id. Empty without Drop instances.
    pub user_drops: BTreeMap<Type, usize>,
    /// The `user_drops` functions of types that only bench code holds; only the bench runner
    /// emits them (G18).
    pub bench_drops: BTreeSet<usize>,
    /// A14: the slot functions of each vtable in slot order, by vtable key
    /// (`DynType::vtable_key`) and stored type. Specialization fills it.
    pub vtables: Vtables,
    /// A14: the layout of each vtable key that a vtable or an upcast uses.
    pub dyn_layouts: BTreeMap<DynType, DynLayout>,
    /// A14: some module writes a `dyn` type, so the IR defines `%tz.dyn`.
    pub uses_dyn: bool,
    /// W19: some module declares an `extern type local`, so `pinned` effect confinement runs.
    pub thread_bound: bool,
    /// M09: some module declares an `extern type main` or an `extern class main`, so the
    /// confinement of the effect `main_thread` runs too. It implies `thread_bound`.
    pub main_bound: bool,
    /// F09 Phase 2: the kernels that the program embeds for non-CPU backends. Empty unless the
    /// program builds a non-CPU `Gpu.Backend`.
    pub gpu: crate::gpu_devices::GpuProgram,
    /// D11 Phase 2: the plain constants that the program reads in place or borrows, by the id
    /// of the constant's declaration. `TypedExprKind::Static(id)` names one.
    pub statics: BTreeMap<usize, StaticData>,
    /// A20: the effect summaries that the effect attributes needed; `None` without attributes.
    pub effects: Option<effects::FunctionEffects>,
    /// A22: the noncanonical spellings of the root package's own sources, by source and start;
    /// a symbolic borrow of a reference has no rewrite.
    pub noncanonical: Vec<crate::syntax::Noncanonical>,
    /// NS05: unchecked `Maybe.get` / `Result.get` / `Result.err` sites in root-package user code.
    pub(crate) unchecked_unwraps: Vec<(warnings::UnwrapTarget, Span)>,
    /// E15: the generic functions written in source code. Specialization replaces each with its
    /// instances and drops one that nothing calls, so `audit` counts the declarations from here.
    pub generic_declarations: Vec<GenericDeclaration>,
    /// W14: canonical C signatures for explicit extern symbols declared with mixed `ptr`/`i64`
    /// positions; empty when every symbol's declarations share one LLVM signature.
    pub extern_abis: BTreeMap<String, crate::abi::CSignature>,
    /// W17: explicit extern symbols annotated with `@link("name")` -> system library names.
    pub link_libraries: BTreeMap<String, BTreeSet<String>>,
    /// M20: explicit extern symbols annotated with `@link(framework = "name")` -> macOS framework names.
    pub link_frameworks: BTreeMap<String, BTreeSet<String>>,
    /// M17: explicit extern symbols (functions and data symbols) annotated with `@weak`.
    pub weak_symbols: BTreeSet<String>,
    /// NC20: compound-assignment and writable-window ownership metadata.
    pub(crate) compound_assigns: CompoundOwnershipMeta,
    /// GA35: the function that each call of a class method in an abstract body runs, when its
    /// receiver type already determines the instance, by class and method and then by that type
    /// (`Classes::method_instances`). Specialized bodies have no method calls left.
    pub(crate) method_instances: BTreeMap<(usize, usize), BTreeMap<Type, usize>>,
    /// M01, M02: the `extern class` and `extern category` declarations. Empty without them.
    pub objc: crate::objc::ObjcClasses,
    /// W25: the `extern interface` declarations. Empty without them.
    pub com: crate::com::ComInterfaces,
    /// PM18: recursive unions reachable inside another recursive union or a deferred `Rc`/`Arc`
    /// block, which must retain the generic `%tz.rec.header` layout to share `DropPending::Generic`.
    pub(crate) generic_recursive_children: std::sync::OnceLock<BTreeSet<Type>>,
    /// A60: static entry facts derived from refined parameter types and `@refines` contracts,
    /// keyed by function id and carried into `effects.rs`, `ranges.rs`, and LLVM codegen.
    pub(crate) refinement_entries: BTreeMap<usize, crate::refinement::StaticEntryFacts>,
}

pub(crate) type CompoundSpanKey = (Option<usize>, usize, usize);
pub(crate) type CompoundAssignInfo = (BinaryOp, Span, Option<String>);
pub(crate) type CompoundCallInfo = (BinaryOp, Span, Option<String>, String);
pub(crate) type CompoundBlockInfo = (BinaryOp, Span, Option<String>, Option<String>);

#[derive(Clone, Debug, Default)]
pub(crate) struct CompoundOwnershipMeta {
    /// Built-in `E::Assign` sites `(source, start, end) -> (op, target_span, target_name)`.
    pub(crate) assigns: BTreeMap<CompoundSpanKey, CompoundAssignInfo>,
    /// `AddAssign`..`RemAssign` call sites `(source, start, end) -> (op, target_span, target_name, overlap_help)`.
    pub(crate) calls: BTreeMap<CompoundSpanKey, CompoundCallInfo>,
    /// §7 generated block sites `(source, start, end) -> (op, base_span, base_name, overlap_help_if_window)`.
    pub(crate) blocks: BTreeMap<CompoundSpanKey, CompoundBlockInfo>,
    /// §4 non-builtin targets stepping through built-in collection elements (`ts[i] += y`):
    /// target borrow span -> custom `E1014` help.
    pub(crate) element_helps: BTreeMap<CompoundSpanKey, String>,
    /// D14 chained writable window inner expression span -> custom `E1013` help.
    pub(crate) chained_window_helps: BTreeMap<CompoundSpanKey, String>,
    /// A48: explicit shared borrows `ref <rvalue>` (`&<rvalue>`) promoted to statement-lived temporaries.
    pub(crate) explicit_rvalue_borrows: BTreeSet<CompoundSpanKey>,
    /// GD88: bracket-form `Arena` write calls (`g[key] = ...`, `g[key].f = ...`, `op=`, `ref mut g[key].f`).
    pub(crate) arena_bracket_writes: BTreeSet<CompoundSpanKey>,
    /// A52: lambdas directly in scoped callback positions that capture `ref mut` borrows.
    pub(crate) scoped_exclusive_lambdas: BTreeSet<CompoundSpanKey>,
    /// A52: `(lambda_span, local_id)` pairs where an outer `let mut` local was promoted to a `ref mut` capture.
    pub(crate) exclusive_capture_borrows: BTreeSet<(CompoundSpanKey, usize)>,
    /// B14: desugared tuple-assignment arm body span -> direct leaf `Assign` spans.
    pub(crate) tuple_assign_arms: BTreeMap<CompoundSpanKey, BTreeSet<CompoundSpanKey>>,
    /// A60: `(fn_id, local_id) -> (RefinementShape, span)` for explicitly refined `let` annotations.
    pub(crate) local_refinements:
        BTreeMap<(usize, usize), (crate::refinement::RefinementShape, Span)>,
}

impl CompoundOwnershipMeta {
    fn extend(&mut self, other: Self) {
        self.assigns.extend(other.assigns);
        self.calls.extend(other.calls);
        self.blocks.extend(other.blocks);
        self.element_helps.extend(other.element_helps);
        self.chained_window_helps.extend(other.chained_window_helps);
        self.explicit_rvalue_borrows
            .extend(other.explicit_rvalue_borrows);
        self.arena_bracket_writes.extend(other.arena_bracket_writes);
        self.scoped_exclusive_lambdas
            .extend(other.scoped_exclusive_lambdas);
        self.exclusive_capture_borrows
            .extend(other.exclusive_capture_borrows);
        self.tuple_assign_arms.extend(other.tuple_assign_arms);
        self.local_refinements.extend(other.local_refinements);
    }
}

pub(crate) fn scoped_serial_builtin_callback_params(builtin: Builtin) -> &'static [usize] {
    match builtin {
        Builtin::ArrayUpdate
        | Builtin::MutexWith
        | Builtin::RwMutexWithRead
        | Builtin::RwMutexWithWrite
        | Builtin::OnceValueGet => &[1],
        Builtin::AnchorRead
        | Builtin::AnchorReadShared
        | Builtin::AnchorUpdate
        | Builtin::RoutineWithLockedThread
        | Builtin::ObjcWithAutoreleasePool
        | Builtin::FixedArrayInit
        | Builtin::RcNewCyclic
        | Builtin::ArcNewCyclic
        | Builtin::ListMap
        | Builtin::ListMapRef
        | Builtin::ListFoldRef => &[0],
        Builtin::CondWaitWith => &[2, 3],
        _ => &[],
    }
}

impl CheckedModule {
    pub(crate) fn is_explicit_rvalue_borrow(
        &self,
        expression: &TypedExpr,
        operand: &TypedExpr,
    ) -> bool {
        if let TypedExprKind::Field(base, _) = &operand.kind
            && let Type::Record(id, _) = &base.ty
            && self.records[*id].packed.is_some()
        {
            return true;
        }
        !self.compound_assigns.explicit_rvalue_borrows.is_empty()
            && !operand.is_place()
            && !matches!(operand.kind, TypedExprKind::Static(_))
            && expression.span != operand.span
            && self.compound_assigns.explicit_rvalue_borrows.contains(&(
                expression.span.source,
                expression.span.start,
                expression.span.end,
            ))
    }
}

/// A generic function as it was declared, before specialization (E15).
#[derive(Clone, Debug)]
pub struct GenericDeclaration {
    /// `module.name`, as `CheckedFunction::qualified_name` writes it.
    pub qualified_name: String,
    pub span: Span,
    pub origin: FunctionOrigin,
    /// Contract clauses declared on the function (GB06).
    pub contracts: contracts::ContractShape,
    /// Specialized function indices and their type/const arguments (GB06).
    pub specializations: Vec<(usize, Vec<Type>)>,
}

/// The value of a constant that the program keeps once, as read-only static data (D11 Phase 2).
#[derive(Clone, Debug)]
pub struct StaticData {
    /// The literal tree that the constant evaluates to; its type is the constant's.
    pub value: TypedExpr,
}

/// The slot functions of each vtable in slot order, by vtable key and stored type (A14).
pub type Vtables = BTreeMap<(DynType, Type), Vec<usize>>;

/// The shape of the vtables of one vtable key (A14).
#[derive(Clone, Debug, Default)]
pub struct DynLayout {
    /// The number of method slots.
    pub slots: usize,
    /// Whether each method slot's original class declaration takes its receiver by reference
    /// (`ref 'a` or `ref mut 'a`) rather than by value (`own 'a`), matching `dyn_dispatch`'s
    /// calling convention even when the stored concrete type is itself a reference (PM19).
    pub by_reference: Vec<bool>,
    /// The number of parameters declared by each method slot's class declaration, matching
    /// `dyn_dispatch` even when an instance binds fewer parameters by name (GC56).
    pub parameter_counts: Vec<usize>,
    /// The vtable keys that values of this key are upcast to without being stored again, in
    /// the order of the vtable's upcast table (Phase 2).
    pub upcasts: Vec<DynType>,
}

#[derive(Clone, Debug)]
pub struct CheckedTest {
    /// The module as source code writes it, as `Geometry::Point`.
    pub module: String,
    pub name: String,
    pub index: usize,
    pub function: usize,
    pub span: Span,
}

/// A `bench` declaration (G18). Its function `$bench.<index>` has type `i64 -> i64`.
#[derive(Clone, Debug)]
pub struct CheckedBench {
    /// The module as source code writes it, as `Geometry::Point`.
    pub module: String,
    pub name: String,
    pub index: usize,
    pub function: usize,
    pub span: Span,
}

impl CheckedModule {
    /// NS05: `W1011` (`unchecked_unwrap`) warnings for `--warn unwrap`.
    pub fn unwrap_warnings(&self) -> Vec<Diagnostic> {
        warnings::unwrap_warnings(&self.unchecked_unwraps)
    }

    pub fn types(&self) -> TypeContext<'_> {
        TypeContext {
            records: &self.records,
            unions: &self.unions,
        }
    }
}

/// Low `bits`-bit unsigned mask (`0 ..= 128`), without shift overflow at 128 bits.
pub(crate) const fn low_mask(bits: u16) -> u128 {
    match bits {
        0 => 0,
        128.. => u128::MAX,
        n => (1u128 << n) - 1,
    }
}

/// Bit-level layout of one field inside a `@packed(U)` record (A50).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackedField {
    /// Bit offset from LSB (`0 ..< U.bits`).
    pub offset: u16,
    /// Bit width (`1 ..= field_type.bits`).
    pub width: u16,
    /// Whether `mut` was written on this field declaration.
    pub mutable: bool,
}

/// Verified `@packed(U)` integer-backed layout of a `CheckedRecord` (A50).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackedLayout {
    /// Backing unsigned integer width (`i8u`, `i16u`, `i32u`, `i64u`, `i128u`).
    pub backing: crate::syntax::PackedWidth,
    /// Total bits occupied by all fields (`0 ..= backing.bits()`).
    pub total_bits: u16,
    /// Whether any field in the declaration was explicitly marked `mut`.
    pub has_explicit_mut: bool,
    /// Per-field `(offset, width, mutable)` in declared field order.
    pub fields: Box<[PackedField]>,
}

impl PackedLayout {
    pub fn backing_type(&self) -> Type {
        Type::Integer(self.backing.bits(), false)
    }

    pub const fn total_mask(&self) -> u128 {
        low_mask(self.total_bits)
    }

    pub(crate) fn pack_fields<'a>(
        &self,
        values: impl IntoIterator<Item = (usize, &'a TypedExpr)>,
    ) -> Option<u128> {
        let mut raw = 0u128;
        for (index, expr) in values {
            let pf = *self.fields.get(index)?;
            let bits = match expr.kind {
                TypedExprKind::Bool(flag) => u128::from(flag),
                TypedExprKind::Int(v) => v,
                _ => return None,
            };
            raw |= (bits & low_mask(pf.width)) << pf.offset;
        }
        Some(raw)
    }

    pub(crate) fn extract_field(
        &self,
        field_types: &[(String, Type)],
        index: usize,
        raw: u128,
    ) -> Option<TypedExprKind> {
        let pf = *self.fields.get(index)?;
        let shifted = (raw >> pf.offset) & low_mask(pf.width);
        match field_types.get(index)?.1 {
            Type::Bool => Some(TypedExprKind::Bool(shifted != 0)),
            Type::Integer(ft_bits, false) => Some(TypedExprKind::Int(shifted & low_mask(ft_bits))),
            Type::Integer(ft_bits, true) => {
                let shift = 128 - pf.width;
                let sign_extended = ((shifted << shift) as i128) >> shift;
                Some(TypedExprKind::Int(
                    (sign_extended as u128) & low_mask(ft_bits),
                ))
            }
            _ => None,
        }
    }

    pub(crate) fn insert_field(&self, index: usize, raw: u128, expr: &TypedExpr) -> Option<u128> {
        let pf = *self.fields.get(index)?;
        let bits = match expr.kind {
            TypedExprKind::Bool(flag) => u128::from(flag),
            TypedExprKind::Int(v) => v,
            _ => return None,
        };
        let field_mask = low_mask(pf.width) << pf.offset;
        Some(((raw & !field_mask) | ((bits & low_mask(pf.width)) << pf.offset)) & self.total_mask())
    }
}

#[derive(Clone, Debug)]
pub struct CheckedRecord {
    pub name: String,
    pub visibility: Visibility,
    pub origin: ModuleOrigin,
    pub parameters: Vec<String>,
    pub fields: Vec<(String, Type)>,
    pub span: Span,
    /// Every instance of the record has a user `Drop` instance (B07).
    pub user_drop: bool,
    /// Explicit C struct layout from `@c_layout` / `@c_layout(pack = N)` (W21).
    pub c_layout: Option<crate::syntax::CLayout>,
    /// Integer-backed bit-packed value layout from `@packed(U)` (A50).
    pub packed: Option<PackedLayout>,
    /// C20: declared with `@soa`.
    pub has_soa: bool,
    /// C20: when this record is a synthesized `<Name>Soa` companion container, holds the base record id.
    pub soa_for: Option<usize>,
    /// A60: nominal zero-cost `@newtype` metadata (`None` for ordinary records).
    pub newtype: Option<NewtypeInfo>,
    /// W26: when this record is the compiler-synthesized `I.Methods` table for an `extern interface`,
    /// holds the qualified interface name `Module.I`.
    pub com_methods_for: Option<String>,
    /// Declared region count. 0 and 1 both mean one shared region (A09).
    pub(crate) region_count: usize,
    /// Only when `region_count >= 2`: per field in declaration order, the record-region mask of
    /// each region slot of the field type. A single entry applies to every slot of the field type.
    pub(crate) field_regions: Vec<Vec<RegionMask>>,
    /// A13: the regions that hold an exclusive borrow, a direct `ref mut {r} T` field or a nested
    /// record's exclusive region. Bit 0 stands for the only region of a record with one.
    pub(crate) exclusive_regions: RegionMask,
    /// A13 Phase 2, only when `region_count >= 2`: per field written `ref {r} T {s}`, the regions of
    /// the borrows inside its target, and 0 for the other fields.
    pub(crate) field_targets: Vec<RegionMask>,
    /// A13 Phase 2, only when `region_count >= 2`: per region, the regions of the borrows inside
    /// the targets of the references in that region, including those of nested records.
    pub(crate) region_targets: Vec<RegionMask>,
    /// Value layout size of a non-generic record; generic instances are
    /// measured per concrete type.
    size: Option<usize>,
    recursive: recursive::Cache,
    pub(crate) facts: recursive::Facts,
}

impl CheckedRecord {
    pub(crate) fn opaque(&self) -> bool {
        self.origin == ModuleOrigin::Std && crate::stdlib::opaque_record(&self.name)
    }
}

/// A union declaration. Cases keep declaration order, and a case's index is its tag. The tag is
/// stored in the fewest of 1, 2 and 4 bytes that hold every index, and read as an `i32`.
#[derive(Clone, Debug)]
pub struct CheckedUnion {
    pub name: String,
    pub visibility: Visibility,
    pub origin: ModuleOrigin,
    pub parameters: Vec<String>,
    pub cases: Vec<(String, Option<Type>)>,
    pub span: Span,
    /// Every instance of the union has a user `Drop` instance (B07).
    pub user_drop: bool,
    /// Declared region count. 0 and 1 both mean one shared region (A46).
    pub(crate) region_count: usize,
    /// Only when `region_count >= 2`: per case in declaration order, the union-region mask of
    /// each region slot of the case payload type (empty for payloadless cases).
    pub(crate) case_regions: Vec<Vec<RegionMask>>,
    /// A46: the regions that hold an exclusive borrow, a direct `ref mut {r} T` payload or a
    /// nested record or union's exclusive region. Bit 0 stands for the only region of a union with one.
    pub(crate) exclusive_regions: RegionMask,
    /// Only when `region_count >= 2`: per case written `ref {r} T {s}`, the regions of the borrows
    /// inside its target, and 0 for the other cases.
    pub(crate) case_targets: Vec<RegionMask>,
    /// Only when `region_count >= 2`: per region, the regions of the borrows inside the targets of
    /// the references in that region, including those of nested records and unions.
    pub(crate) region_targets: Vec<RegionMask>,
    /// Value layout size of a non-generic union, like `CheckedRecord::size`.
    size: Option<usize>,
    recursive: recursive::Cache,
    pub(crate) facts: recursive::Facts,
    /// A60 Phase 4: excluded-integer niche carried by a cloned union specialized for a refined `@newtype`.
    pub(crate) payload_niche: Option<crate::refinement::IntNiche>,
}

impl CheckedUnion {
    /// The module that declares the union.
    pub fn module(&self) -> &str {
        self.name.rsplit_once('.').map_or("", |(module, _)| module)
    }

    /// Whether this is a synthesized declaration behind anonymous unions `(A | B)` (A24), whose
    /// name no program can write or show.
    pub fn is_anonymous(&self) -> bool {
        anonymous_union::is_anonymous_name(&self.name)
    }
}

fn read_by_default(ty: &Type, types: &TypeContext<'_>) -> bool {
    !matches!(
        ty,
        Type::Reference(..) | Type::Infer(_) | Type::Once(_) | Type::Dyn(_) | Type::Simd(_)
    ) && (ty.needs_drop(types)
        || types.reaches(ty, |part| {
            matches!(part, Type::Variable(_) | Type::Function(..))
        }))
}

pub(crate) fn has_explicit_parameter_regions(ty: &TypeExpr) -> bool {
    regions::has_regions(ty)
}

pub(crate) fn read_only_hint(error: &mut Diagnostic, name: &str, ty: &str, pure: bool) {
    let context = if pure { "pure def" } else { "edition 2027" };
    error.message.push_str(&format!(
        "; parameter '{name}' is read-only by default ({context}); write 'own {ty}' in the signature to take ownership"
    ));
}

#[derive(Clone, Debug)]
pub struct CheckedFunction {
    pub module: String,
    pub(crate) read_by_default: Vec<bool>,
    pub(crate) region_sources: Option<RegionSources>,
    /// The parameters with region-quantified function types; such a function is only called directly.
    pub(crate) callback_contracts: Vec<CallbackContract>,
    /// A13 Phase 2: the declared regions of the parameters' slots of a function with named regions.
    pub(crate) region_slots: Option<RegionSlots>,
    pub origin: FunctionOrigin,
    pub name: String,
    pub visibility: Visibility,
    pub exported: bool,
    pub parameters: Vec<Local>,
    pub signature: Signature,
    pub body: TypedExpr,
    pub span: Span,
    type_parameters: Vec<String>,
    constraints: Vec<Constraint>,
    /// Un-normalized declared constraints preserved for `Capture` revalidation at specialization.
    declared_captures: Vec<Constraint>,
    members: Vec<polymorph::MemberConstraint>,
    pub(crate) capture_count: usize,
    pub(crate) is_once: bool,
    /// A lambda passed directly to `Owned.function` (B07); its body borrows the captures.
    pub(crate) owned_captures: bool,
    /// A21: how the body weaves in the function's contract lines; empty without them.
    pub contracts: contracts::ContractShape,
}

impl CheckedFunction {
    pub fn qualified_name(&self) -> String {
        format!("{}.{}", self.module, self.name)
    }

    /// Whether the calls of the function depend only on its declared signature: it has no type
    /// parameters, whose inferred constraints and ownership requirements the signature does not
    /// show, and no named-region contracts.
    pub(crate) fn plain_signature(&self) -> bool {
        self.type_parameters.is_empty()
            && self.region_sources.is_none()
            && self.region_slots.is_none()
            && self.callback_contracts.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct Local {
    pub id: usize,
    pub ty: Type,
    pub name: String,
    pub mutable: bool,
    pub span: Span,
    pub provenance: Provenance,
}

#[derive(Clone, Debug)]
pub struct TypedExpr {
    pub kind: TypedExprKind,
    pub ty: Type,
    pub span: Span,
}

// PB39 Phase 2: keep `TypedExpr` compact (<= 112 B) by boxing rare large variants (`ForEach`,
// `ForRange`, `Match`, `Lambda`, `TypeFunction`, `Method`) instead of inflating every AST node.
const _: () = assert!(std::mem::size_of::<TypedExpr>() <= 112);

/// `$"a{x}b"` after type checking: the texts and one entry per hole.
#[derive(Clone, Debug)]
pub struct TypedInterpolation {
    pub texts: Vec<StringLiteral>,
    pub holes: Vec<TypedHole>,
}

#[derive(Clone, Debug)]
pub struct TypedHole {
    /// A `ref U` value: a borrowed place, a reference, or a `BorrowOperand` of a temporary.
    pub operand: TypedExpr,
    /// `Display.display` for `U`, or `Format.format` when `custom`. `None` for a
    /// string of the literal's own type and for numbers formatted straight from
    /// their spec.
    pub method: Option<TypedExpr>,
    pub spec: Option<FormatSpec>,
    /// `U` is a record or union shown by its `Format` instance, which receives
    /// the spec text and does its own padding.
    pub custom: bool,
}

#[derive(Clone, Debug)]
pub struct PatternAlternative {
    pub steps: Vec<PatternStep>,
    pub bindings: Vec<(Local, TypedExpr)>,
}

#[derive(Clone, Debug)]
pub enum PatternStep {
    Test(TypedExpr),
    Bind(Local, TypedExpr),
}

impl PatternStep {
    pub(crate) fn expression(&self) -> &TypedExpr {
        match self {
            Self::Test(value) | Self::Bind(_, value) => value,
        }
    }

    pub(crate) fn expression_mut(&mut self) -> &mut TypedExpr {
        match self {
            Self::Test(value) | Self::Bind(_, value) => value,
        }
    }
}

/// The waiting part of a `select` (TZ04). It evaluates the arms in order (a false guard skips the
/// arm's channel and value), waits for one of them, or for none with a `default`, and gives the
/// tuple `(arm, Maybe<item> of each kept receive)`: the arm's number in the
/// source, or -1 for `default`. A send arm that is not chosen drops its value; a receive into `_`
/// drops what it received.
#[derive(Clone, Debug)]
pub struct SelectWait {
    pub arms: Vec<SelectWaitArm>,
    /// The number of the `default` arm; without one the select waits.
    pub default: Option<usize>,
}

impl SelectWait {
    /// The cases that a select keeps in its frame; one with more arms takes them from the heap, so
    /// that a select of many arms cannot step over the guard of a tzroutine's stack.
    pub const FRAME_CASES: usize = 64;

    /// Whether the select allocates its cases (the effect `alloc`).
    pub fn allocates(&self) -> bool {
        self.arms.len() > Self::FRAME_CASES
    }
}

#[derive(Clone, Debug)]
pub struct SelectWaitArm {
    /// The arm's number among all the arms of the `select`.
    pub arm: usize,
    pub guard: Option<TypedExpr>,
    /// A shared borrow of a `Channel`, `SendOnly` or `ReceiveOnly`.
    pub channel: TypedExpr,
    /// The value of a send arm.
    pub send: Option<TypedExpr>,
    pub item: Type,
    /// The field of the result that holds what a receive arm got; `None` for `recv _`.
    pub field: Option<usize>,
}

impl SelectWait {
    pub fn children(&self) -> impl Iterator<Item = &TypedExpr> {
        self.arms.iter().flat_map(|arm| {
            arm.guard
                .iter()
                .chain(std::iter::once(&arm.channel))
                .chain(arm.send.iter())
        })
    }

    pub fn children_mut(&mut self) -> impl Iterator<Item = &mut TypedExpr> {
        self.arms.iter_mut().flat_map(|arm| {
            arm.guard
                .iter_mut()
                .chain(std::iter::once(&mut arm.channel))
                .chain(arm.send.iter_mut())
        })
    }
}

#[derive(Clone, Debug)]
pub struct TypedMatchArm {
    pub alternatives: Vec<PatternAlternative>,
    pub guard: Option<TypedExpr>,
    pub body: TypedExpr,
    /// Bindings that some alternative reaches through a reference, a
    /// collection element or tail, or another view. Those with a non-Copy
    /// type that carries no loans stay read-only views of the matched storage
    /// in the body instead of being moved out of it (`TypedMatchArm::views`).
    pub borrowed: BTreeSet<usize>,
}

impl TypedMatchArm {
    /// Whether a pattern binding of `ty` carries loans that forbid viewing or owning it without
    /// tracking borrows. `Owned.Function` holds no borrow (A30), so it is allowed (GB63, GB64).
    pub(crate) fn binding_carries_loans(ty: &Type, types: &TypeContext<'_>) -> bool {
        ty.carries_loans_beside_owned_functions(types)
    }

    /// Whether the body sees `binding` as a view rather than an owned value.
    /// Copy values are independent owned values. Emission copies them unless
    /// the scrutinee is owned and dead afterwards and the projections do not overlap.
    /// The hidden binding of a narrowing (`Local::hides_narrowed`) views a Copy value too.
    pub fn views(&self, binding: &Local, types: &TypeContext<'_>) -> bool {
        self.borrowed.contains(&binding.id)
            && (!binding.ty.is_copy(types) || binding.hides_narrowed())
            && !Self::binding_carries_loans(&binding.ty, types)
    }
}

/// The start of the name of the hidden binding that holds the matched value of a narrowing
/// `:? W as x` (A25, `Checker::narrowing_pattern`). No source spells a name with `$`.
pub(crate) const NARROWED_PREFIX: &str = "$narrow.";

/// The start of the name of a binding that a retagging (A25, `Checker::retag`: a widening or the
/// value of a narrowing) gives the payload of a member.
pub(crate) const RETAGGED_PREFIX: &str = "$retag";

/// The start of the name of a binding that holds a temporary base of `Index` (A38).
pub(crate) const TEMP_INDEX_BASE_PREFIX: &str = "$index.temp_base.";

/// The start of the name of a binding that holds the left operand of a rewritten pipe stage (GD43).
pub(crate) const TEMP_PIPE_LEFT_PREFIX: &str = "$pipe.";

impl Local {
    /// Whether this is a generated binding holding a temporary base of `Index` (A37, A38).
    pub(crate) fn is_temp_index_base(&self) -> bool {
        self.provenance == Provenance::Generated && self.name.starts_with(TEMP_INDEX_BASE_PREFIX)
    }

    /// Whether this is a generated binding holding the left operand of a rewritten pipe stage (GD43).
    pub(crate) fn is_pipe_temp(&self) -> bool {
        self.provenance == Provenance::Generated && self.name.starts_with(TEMP_PIPE_LEFT_PREFIX)
    }

    /// Whether this is the binding of a member's payload in a retagging (A25, `Checker::retag`).
    /// The bindings of members that may be arrays share one span there, which is the key of
    /// `LastUses` for a binding's move.
    pub fn retags_payload(&self) -> bool {
        self.provenance == Provenance::Generated && self.name.starts_with(RETAGGED_PREFIX)
    }

    /// Whether this is the hidden binding of the matched value of a narrowing `:? W as x` (A25).
    /// An arm counts it among its `borrowed` bindings only when every member of `W` is Copy
    /// (`Checker::match_value`); the retagging that makes `x` then reads it once, before the arm's
    /// body (an arm with a guard builds `x` in a step of the pattern instead), and copies a payload
    /// out of it. So the arm views it whatever its type, as long as the type holds no loans
    /// (`TypedMatchArm::views`): a view of a Copy union saves the copy of the whole matched value
    /// that an owned binding would make (Copilot review round 1). Ownership lets the matched
    /// storage be moved or written over while a view of a Copy value is live, which the arm may
    /// do once the retagging has read it.
    pub fn hides_narrowed(&self) -> bool {
        self.provenance == Provenance::Generated && self.name.starts_with(NARROWED_PREFIX)
    }
}

/// M06: C global data symbol declaration metadata on `HostImport`.
#[derive(Clone, Debug)]
pub struct DataSymbol {
    pub name: String,
    pub symbol: String,
    pub access: crate::syntax::DataAccess,
}

#[derive(Clone, Debug)]
pub struct HostImport {
    pub native_symbol: String,
    /// The WASM import module: `tsuzuri` unless the extern names one.
    pub wasm_module: String,
    pub wasm_name: String,
    /// Declared with a link name: the symbol is the host's own, so the header omits its prototype.
    pub explicit: bool,
    /// Takes a function-typed parameter: a callback the host calls through a C function pointer.
    pub callbacks: bool,
    /// W13: `(parameter_index, CountLength)` sorted by parameter index from `@count(pos, len)`.
    pub counts: Vec<(usize, crate::syntax::CountLength)>,
    /// W24: `Some(Read | Write)` when declared as an address-taking `extern view def`.
    pub view: Option<crate::syntax::ViewDirection>,
    /// M06: `Some(...)` when declared as `extern "sym" view def` or `extern "sym" address def`.
    pub data: Option<DataSymbol>,
    /// W17: system library name from `@link("name")`.
    pub library: Option<String>,
    /// M20: macOS framework name from `@link(framework = "name")`.
    pub framework: Option<String>,
    /// M17: whether this declaration carries `@weak`.
    pub weak: bool,
    /// W16: whether this declaration carries `@last_error` and returns `R * i32u`.
    pub last_error: bool,
    /// M01: declared `@returns_retained`: the Objective-C object that the function returns is a
    /// +1 reference, which the caller owns without retaining it.
    pub returns_retained: bool,
    /// M02: a message send: the function stands for one member of an `extern class` or
    /// `extern category` called on one class, and lowers to a call of `objc_msgSend` with the
    /// member's C types instead of a call of `native_symbol`.
    pub objc: Option<Box<crate::objc::ObjcSend>>,
    /// M05: the declared result is `Result<R, ObjC.Exception>`: the call is an Objective-C
    /// exception boundary, which returns `Error` with the object that the callee threw. The C
    /// function returns `R` (`c_result`).
    pub objc_boundary: bool,
    /// W25: a COM vtable slot call for one method of an `extern interface`.
    pub com: Option<Box<crate::com::ComSlotCall>>,
    /// W25: a COM `[out]` HRESULT return convention (`Result<J, i32>`, `Result<Maybe<J>, i32>`,
    /// or `Result<ZString, i32>`).
    pub com_out: Option<crate::com::ComOutKind>,
}

impl HostImport {
    pub fn count_at(&self, index: usize) -> Option<crate::syntax::CountLength> {
        self.counts
            .iter()
            .find_map(|(pos, len)| (*pos == index).then_some(*len))
    }

    /// W16: the C ABI return type of this extern function (`R` when `last_error` wraps `R * i32u`,
    /// or when an exception boundary declares `Result<R, ObjC.Exception>`, M05).
    pub fn c_result<'a>(&self, result: &'a Type) -> &'a Type {
        if self.objc_boundary
            && let Type::Union(_, arguments) = result
            && let [payload, _] = &**arguments
        {
            payload
        } else if self.last_error
            && let Type::Tuple(items) = result
            && items.len() == 2
        {
            &items[0]
        } else {
            result
        }
    }

    /// Whether calls lower inline at each call site without a standalone function body or C prototype.
    pub fn lowers_inline(&self) -> bool {
        self.view.is_some() || self.data.is_some() || self.objc.is_some() || self.com.is_some()
    }

    /// An extern view or a data symbol: code that the compiler itself writes to read or write
    /// host memory, which calls no function of the host. A message send (M02) lowers inline too
    /// but calls foreign code, so the effect analysis does not vouch for it.
    pub fn reads_host_memory(&self) -> bool {
        self.view.is_some() || self.data.is_some()
    }

    /// Explicit C symbol name for `@link` resolution (function `native_symbol` when explicit, or `data.symbol`).
    pub fn explicit_c_symbol(&self) -> Option<&str> {
        if let Some(data) = &self.data {
            Some(&data.symbol)
        } else if self.explicit {
            Some(&self.native_symbol)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub enum TypedExprKind {
    Error,
    Int(u128),
    Float(String),
    Rational(Box<(i128, i128)>),
    String(StringLiteral),
    ByteString(Box<[u8]>),
    Bool(bool),
    Unit,
    Break,
    Continue,
    Return(Box<TypedExpr>),
    Local(usize),
    /// The read-only static data `CheckedModule::statics[id]` (D11 Phase 2). It is only the
    /// operand of a shared `Borrow`, which `constants::fold` builds for a constant of plain data
    /// that the program reads in place or borrows. The value is never moved, written, or dropped.
    Static(usize),
    Function(FunctionRef),
    GenericFunction(usize, Vec<Type>),
    Method(Box<(usize, usize, Type)>),
    TypeFunction(Box<TypedTypeFunction>),
    GenericInteger(u128, bool),
    GenericFloat(String),
    /// A49: compile-time `i64` or `bool` parameter `#N` / `#?B` referenced in an expression body;
    /// substituted to `Int` or `Bool` and folded/pruned during monomorphization.
    ConstParam(Type),
    Unary(UnaryOp, Box<TypedExpr>),
    Binary(BinaryOp, Box<TypedExpr>, Box<TypedExpr>),
    Call(Box<TypedExpr>, Vec<TypedExpr>),
    HostCall(Box<HostImport>, Vec<TypedExpr>),
    Lambda(Box<TypedLambda>),
    Closure(usize, Vec<TypedExpr>),
    /// `tzroutine { body }` (TZ02): spawns the run-once lambda (`Type::Once`) as a new tzroutine; the
    /// value is `()`.
    RoutineGo(Box<TypedExpr>),
    /// The waiting part of a `select` (TZ04); the arms' bodies are a `match` on its value.
    SelectWait(Box<SelectWait>),
    Parallel(Builtin, Vec<TypedExpr>),
    StructuralCompare(BinaryOp, Vec<TypedExpr>),
    StructuralHash(Vec<TypedExpr>),
    StructuralDisplay(Vec<TypedExpr>),
    Interpolated(Box<TypedInterpolation>),
    If {
        condition: Box<TypedExpr>,
        then_branch: Box<TypedExpr>,
        else_branch: Box<TypedExpr>,
    },
    While {
        condition: Box<TypedExpr>,
        body: Box<TypedExpr>,
    },
    ForRange(Box<TypedForRange>),
    ForEach(Box<TypedForEach>),
    Match(Box<TypedMatch>),
    Block {
        bindings: Vec<(Local, TypedExpr)>,
        result: Box<TypedExpr>,
    },
    Record(Vec<(usize, TypedExpr)>),
    RecordUpdate {
        base: Box<TypedExpr>,
        fields: Vec<(usize, TypedExpr)>,
    },
    Array(Vec<TypedExpr>),
    List(Vec<TypedExpr>),
    Tuple(Vec<TypedExpr>),
    ListTail(Box<TypedExpr>, usize),
    NewArray(Box<TypedExpr>, Box<TypedExpr>),
    NewList(Box<TypedExpr>, Box<TypedExpr>),
    /// A collection literal written with `new`; it is always heap-allocated.
    NewLiteral(Box<TypedExpr>),
    Field(Box<TypedExpr>, usize),
    Index(Box<TypedExpr>, Box<TypedExpr>),
    Slice {
        value: Box<TypedExpr>,
        start: Option<Box<TypedExpr>>,
        end: Option<Box<TypedExpr>>,
    },
    Length(Box<TypedExpr>),
    StringLength(Box<TypedExpr>),
    Borrow(Box<TypedExpr>, bool),
    BorrowOperand(Box<TypedExpr>),
    Dereference(Box<TypedExpr>),
    /// A40: a `ref T` or `ref mut T` operand stripped to `T` for an operator; `Specializer::lower`
    /// rewrites it to `Borrow(Dereference(..), false)` on borrowing operator calls and
    /// `Dereference(..)` on value-taking operators, leaving `ReferenceOperand` only on borrowed
    /// `string` / `utf8string` `+` operands so concatenation reads them without consuming.
    ReferenceOperand(Box<TypedExpr>),
    Assign(Box<TypedExpr>, Box<TypedExpr>),
    Cast(Box<TypedExpr>),
    /// An index, a slice bound or an array length of a 128-bit integer type or a type parameter,
    /// saturated to the `i64` range: a value that `i64` cannot hold becomes `i64::MIN` or
    /// `i64::MAX`, which no collection reaches (`Checker::index_operand`). Its type is `i64`.
    SaturatingIndex(Box<TypedExpr>),
    /// NC17 `^k`: position `n - 1 - k` (`after == false`) or derived bound `n - k`
    /// (`after == true`) against the enclosing built-in collection or slice base length `n`.
    FromEnd {
        offset: Box<TypedExpr>,
        after: bool,
    },
    /// A case used as a function value, `Some : 'a -> Maybe<'a>`. After
    /// specialization `closures::lower` replaces it with a generated function.
    CaseConstructor {
        union_id: usize,
        case_id: usize,
        args: Box<[Type]>,
    },
    /// A union value; its type carries the union's type arguments.
    Construct {
        union_id: usize,
        case_id: usize,
        payload: Option<Box<TypedExpr>>,
    },
    /// The `i32` tag of a union value.
    UnionTag(Box<TypedExpr>),
    /// The payload of a union value whose tag has already been tested.
    UnionPayload {
        value: Box<TypedExpr>,
        case_id: usize,
    },
    /// `@checked` integer arithmetic: an overflowing `+ - * **` or negation raises
    /// OverflowException instead of wrapping. The child is the arithmetic node.
    Checked(Box<TypedExpr>),
    /// `try ... with`: a `Result` that is `Ok body` or `Error handler`.
    Try(Box<TypedTry>),
    /// The `i32` code of the exception that the enclosing `try` caught; only in its handler.
    RaisedException,
    /// Raises the exception that the enclosing handler did not match to the next `try`.
    Reraise,
    /// The whole body of a method of a generated instance for a `dyn` type (A14): calls slot
    /// `slot` of the receiver's vtable, which has `slots` slots, with the other parameters.
    DynDispatch {
        slot: u32,
        slots: u32,
    },
}

/// Boxed payload of [`TypedExprKind::TypeFunction`] (PB39 Phase 2).
#[derive(Clone, Debug)]
pub struct TypedTypeFunction {
    pub receiver: Type,
    pub name: String,
    pub module: String,
}

/// Boxed payload of [`TypedExprKind::Lambda`] (PB39 Phase 2).
#[derive(Clone, Debug)]
pub struct TypedLambda {
    pub parameters: Vec<Local>,
    pub captures: Vec<Local>,
    pub body: Box<TypedExpr>,
    /// Passed directly to `Owned.function` (B07); the body borrows the captures.
    pub owned: bool,
    /// The functions of the `let rec` group that binds this lambda, in binding order and this
    /// one included; empty for any other lambda (B09). Their names are in scope in the body
    /// without being captured: `closures::lower` turns the uses into direct calls.
    pub recursive: Vec<Local>,
}

/// Boxed payload of [`TypedExprKind::ForRange`] (PB39 Phase 2).
#[derive(Clone, Debug)]
pub struct TypedForRange {
    pub local: Local,
    pub start: Box<TypedExpr>,
    pub step: Box<TypedExpr>,
    pub finish: Box<TypedExpr>,
    pub body: Box<TypedExpr>,
    /// `for i = start downto finish`: the counter moves down by `step`, which is the literal
    /// `1`, so that an unsigned counter can count down too. A range `start .. step .. finish`
    /// is never descending; a negative step moves its counter down.
    pub descending: bool,
    /// `start ..< finish` (A22): the counter stops before `finish`.
    pub exclusive: bool,
    /// `start <.. finish` (NC17, edition 2028): the first value is `start + 1`, or 0 iterations
    /// when `start` is the integer type's maximum.
    pub start_open: bool,
}

/// Boxed payload of [`TypedExprKind::ForEach`] (PB39 Phase 2).
#[derive(Clone, Debug)]
pub struct TypedForEach {
    pub owner: Local,
    pub local: Local,
    pub source: Box<TypedExpr>,
    pub body: Box<TypedExpr>,
}

/// Boxed payload of [`TypedExprKind::Match`] (PB39 Phase 2).
#[derive(Clone, Debug)]
pub struct TypedMatch {
    pub local: Local,
    pub value: Box<TypedExpr>,
    pub arms: Vec<TypedMatchArm>,
}

/// A checked `try ... with ... [finally ...]`. `handler` binds the caught exception
/// from `RaisedException`, matches the arms, and ends in `Reraise` when no arm matches.
#[derive(Clone, Debug)]
pub struct TypedTry {
    pub body: TypedExpr,
    pub handler: TypedExpr,
    pub finally: Option<TypedExpr>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChainBaseKind {
    None,
    SharedView,
    MutWindow,
}

#[derive(Clone, Copy)]
enum IndexBorrowCover {
    Uncovered,
    Direct {
        mutable: bool,
        borrow_span: Span,
        operand_span: Span,
        notation: Notation,
    },
    ChainInner {
        mutable: bool,
        compound_op: Option<BinaryOp>,
    },
}

#[derive(Clone, Copy)]
enum LocalAccess {
    Consume,
    Read,
    Write,
}

impl TypedExpr {
    fn error(span: Span) -> Self {
        Self {
            kind: TypedExprKind::Error,
            ty: Type::Error,
            span,
        }
    }

    /// Strips outer `Cast` wrappers that only widen a callable's purity (`pure fn` -> `fn`),
    /// leaving numeric `as` casts untouched.
    pub(crate) fn peel_callable_cast(&self) -> &Self {
        let mut expression = self;
        while let TypedExprKind::Cast(inner) = &expression.kind
            && inner.ty.function_purity().is_some()
        {
            expression = inner;
        }
        expression
    }

    /// Whether this expression is a constant index expression (literals, negated numeric literals,
    /// and tuples/arrays thereof; A38).
    pub(crate) fn is_index_const(&self) -> bool {
        match &self.kind {
            TypedExprKind::Int(_)
            | TypedExprKind::Float(_)
            | TypedExprKind::Rational(_)
            | TypedExprKind::String(_)
            | TypedExprKind::ByteString(_)
            | TypedExprKind::Bool(_)
            | TypedExprKind::Unit
            | TypedExprKind::GenericInteger(_, _)
            | TypedExprKind::GenericFloat(_)
            | TypedExprKind::ConstParam(_)
            | TypedExprKind::Static(_) => true,
            TypedExprKind::Unary(UnaryOp::Negate, inner) => matches!(
                inner.kind,
                TypedExprKind::Int(_)
                    | TypedExprKind::Float(_)
                    | TypedExprKind::Rational(_)
                    | TypedExprKind::GenericInteger(_, _)
                    | TypedExprKind::GenericFloat(_)
            ),
            TypedExprKind::Tuple(items) | TypedExprKind::Array(items) => {
                items.iter().all(Self::is_index_const)
            }
            _ => false,
        }
    }

    /// Whether code generation can address the value in place.
    pub(crate) fn is_place(&self) -> bool {
        match &self.kind {
            TypedExprKind::Local(_)
            | TypedExprKind::Dereference(_)
            | TypedExprKind::ReferenceOperand(_) => true,
            TypedExprKind::Field(value, _)
            | TypedExprKind::ListTail(value, _)
            | TypedExprKind::UnionPayload { value, .. } => value.is_place(),
            TypedExprKind::Index(value, _) => {
                matches!(
                    value.ty,
                    Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
                ) && value.is_place()
            }
            _ => false,
        }
    }

    /// The first use that consumes or mutates `local`; without one the local can stay borrowed.
    pub(crate) fn consuming_use(&self, local: usize, types: &TypeContext<'_>) -> Option<Span> {
        self.local_use(local, LocalAccess::Consume, types, false)
    }

    /// `consuming_use` for a `let rec` function that borrows `local` (B09): a `match` only reads
    /// the place that it matches, and a binding that takes a non-Copy value out of it moves it. A
    /// closure that takes the local is the use, not the declaration of the local.
    pub(crate) fn moving_use(&self, local: usize, types: &TypeContext<'_>) -> Option<Span> {
        self.local_use(local, LocalAccess::Consume, types, true)
    }

    fn local_use(
        &self,
        local: usize,
        access: LocalAccess,
        types: &TypeContext<'_>,
        exact: bool,
    ) -> Option<Span> {
        use TypedExprKind::*;
        let read = |value: &Self| value.local_use(local, LocalAccess::Read, types, exact);
        let consume = |value: &Self| value.local_use(local, LocalAccess::Consume, types, exact);
        match &self.kind {
            Local(id) if *id == local => match access {
                LocalAccess::Consume if self.ty.is_copy(types) => None,
                LocalAccess::Read => None,
                LocalAccess::Consume | LocalAccess::Write => Some(self.span),
            },
            Borrow(value, mutable) => value.local_use(
                local,
                if *mutable {
                    LocalAccess::Write
                } else if value.is_place() {
                    LocalAccess::Read
                } else {
                    LocalAccess::Consume
                },
                types,
                exact,
            ),
            BorrowOperand(value) => read(value),
            Slice { value, start, end } => value
                .local_use(
                    local,
                    if self.ty.is_view() {
                        LocalAccess::Write
                    } else {
                        LocalAccess::Read
                    },
                    types,
                    exact,
                )
                .or_else(|| start.iter().chain(end).find_map(|bound| consume(bound))),
            Assign(place, value) => place
                .local_use(local, LocalAccess::Write, types, exact)
                .or_else(|| consume(value)),
            Field(value, _) | Index(value, _) | UnionPayload { value, .. } if self.is_place() => {
                let access = match access {
                    LocalAccess::Consume if self.ty.is_copy(types) => LocalAccess::Read,
                    other => other,
                };
                value
                    .local_use(local, access, types, exact)
                    .or_else(|| match &self.kind {
                        Index(_, index) => consume(index),
                        _ => None,
                    })
            }
            Length(value) | StringLength(value) | UnionTag(value) => read(value),
            Closure(_, values) if exact => values.iter().find_map(consume).map(|_| self.span),
            Match(m) if exact => self.match_use(&m.value, &m.arms, local, access, types),
            Binary(
                BinaryOp::Equal
                | BinaryOp::NotEqual
                | BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual,
                left,
                right,
            ) => read(left).or_else(|| read(right)),
            _ => self.children().into_iter().find_map(consume),
        }
    }

    /// `local_use` of the `match` `self` for `moving_use`: the matched place is read, and only a
    /// binding that takes a non-Copy value out of it moves it. The guards and bodies consume.
    fn match_use(
        &self,
        value: &Self,
        arms: &[TypedMatchArm],
        local: usize,
        access: LocalAccess,
        types: &TypeContext<'_>,
    ) -> Option<Span> {
        let moves = arms.iter().any(|arm| {
            arm.alternatives.iter().any(|alternative| {
                alternative.bindings.iter().any(|(binding, projection)| {
                    !matches!(projection.kind, TypedExprKind::Borrow(_, true))
                        && !binding.ty.is_copy(types)
                        && !arm.views(binding, types)
                })
            })
        });
        let access = if moves { access } else { LocalAccess::Read };
        value.local_use(local, access, types, true).or_else(|| {
            let consume = |child: &Self| child.local_use(local, LocalAccess::Consume, types, true);
            self.children().into_iter().skip(1).find_map(consume)
        })
    }

    /// The direct subexpressions of this expression.
    pub fn children(&self) -> Vec<&Self> {
        use TypedExprKind::*;
        match &self.kind {
            Unary(_, value)
            | Borrow(value, _)
            | BorrowOperand(value)
            | Dereference(value)
            | ReferenceOperand(value)
            | Cast(value)
            | SaturatingIndex(value)
            | FromEnd { offset: value, .. }
            | Field(value, _)
            | Length(value)
            | StringLength(value)
            | RoutineGo(value)
            | NewLiteral(value)
            | UnionTag(value)
            | Checked(value)
            | Return(value)
            | UnionPayload { value, .. }
            | Construct {
                payload: Some(value),
                ..
            }
            | ListTail(value, _) => vec![value],
            Try(handled) => std::iter::once(&handled.body)
                .chain(std::iter::once(&handled.handler))
                .chain(handled.finally.iter())
                .collect(),
            Binary(_, a, b)
            | Assign(a, b)
            | Index(a, b)
            | NewArray(a, b)
            | NewList(a, b)
            | While {
                condition: a,
                body: b,
            } => vec![a, b],
            ForEach(fe) => vec![&fe.source, &fe.body],
            ForRange(fr) => vec![&fr.start, &fr.step, &fr.finish, &fr.body],
            Call(callee, arguments) => std::iter::once(callee.as_ref()).chain(arguments).collect(),
            Lambda(lam) => vec![&lam.body],
            If {
                condition,
                then_branch,
                else_branch,
            } => vec![condition, then_branch, else_branch],
            Match(m) => {
                let mut children = vec![m.value.as_ref()];
                for arm in &m.arms {
                    for alternative in &arm.alternatives {
                        children.extend(alternative.steps.iter().map(PatternStep::expression));
                        children.extend(alternative.bindings.iter().map(|(_, value)| value));
                    }
                    children.extend(arm.guard.iter());
                    children.push(&arm.body);
                }
                children
            }
            Block { bindings, result } => bindings
                .iter()
                .map(|(_, value)| value)
                .chain(std::iter::once(result.as_ref()))
                .collect(),
            Record(fields) => fields.iter().map(|(_, value)| value).collect(),
            Slice { value, start, end } => std::iter::once(value.as_ref())
                .chain(start.iter().map(Box::as_ref))
                .chain(end.iter().map(Box::as_ref))
                .collect(),
            RecordUpdate { base, fields } => std::iter::once(base.as_ref())
                .chain(fields.iter().map(|(_, value)| value))
                .collect(),
            Array(values)
            | HostCall(_, values)
            | List(values)
            | Tuple(values)
            | Closure(_, values)
            | Parallel(_, values)
            | StructuralCompare(_, values)
            | StructuralHash(values)
            | StructuralDisplay(values) => values.iter().collect(),
            Interpolated(interpolation) => interpolation
                .holes
                .iter()
                .flat_map(|hole| std::iter::once(&hole.operand).chain(hole.method.iter()))
                .collect(),
            SelectWait(wait) => wait.children().collect(),
            Break | Continue => Vec::new(),
            _ => Vec::new(),
        }
    }

    /// Visits children in `children` order without allocating a temporary vector.
    pub fn try_for_each_child<'a>(
        &'a self,
        f: &mut dyn FnMut(&'a Self) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        use TypedExprKind::*;
        match &self.kind {
            Unary(_, value)
            | Borrow(value, _)
            | BorrowOperand(value)
            | Dereference(value)
            | ReferenceOperand(value)
            | Cast(value)
            | SaturatingIndex(value)
            | FromEnd { offset: value, .. }
            | Field(value, _)
            | Length(value)
            | StringLength(value)
            | RoutineGo(value)
            | NewLiteral(value)
            | UnionTag(value)
            | Checked(value)
            | Return(value)
            | UnionPayload { value, .. }
            | Construct {
                payload: Some(value),
                ..
            }
            | ListTail(value, _) => f(value),
            Try(handled) => {
                f(&handled.body)?;
                f(&handled.handler)?;
                if let Some(finally) = &handled.finally {
                    f(finally)?;
                }
                Ok(())
            }
            Binary(_, a, b)
            | Assign(a, b)
            | Index(a, b)
            | NewArray(a, b)
            | NewList(a, b)
            | While {
                condition: a,
                body: b,
            } => {
                f(a)?;
                f(b)
            }
            ForEach(fe) => {
                f(&fe.source)?;
                f(&fe.body)
            }
            ForRange(fr) => {
                f(&fr.start)?;
                f(&fr.step)?;
                f(&fr.finish)?;
                f(&fr.body)
            }
            Call(callee, arguments) => {
                f(callee)?;
                for argument in arguments {
                    f(argument)?;
                }
                Ok(())
            }
            Lambda(lam) => f(&lam.body),
            If {
                condition,
                then_branch,
                else_branch,
            } => {
                f(condition)?;
                f(then_branch)?;
                f(else_branch)
            }
            Match(m) => {
                f(&m.value)?;
                for arm in &m.arms {
                    for alternative in &arm.alternatives {
                        for step in &alternative.steps {
                            f(step.expression())?;
                        }
                        for (_, value) in &alternative.bindings {
                            f(value)?;
                        }
                    }
                    if let Some(guard) = &arm.guard {
                        f(guard)?;
                    }
                    f(&arm.body)?;
                }
                Ok(())
            }
            Block { bindings, result } => {
                for (_, value) in bindings {
                    f(value)?;
                }
                f(result)
            }
            Record(fields) => {
                for (_, value) in fields {
                    f(value)?;
                }
                Ok(())
            }
            Slice { value, start, end } => {
                f(value)?;
                if let Some(start) = start {
                    f(start)?;
                }
                if let Some(end) = end {
                    f(end)?;
                }
                Ok(())
            }
            RecordUpdate { base, fields } => {
                f(base)?;
                for (_, value) in fields {
                    f(value)?;
                }
                Ok(())
            }
            Array(values)
            | HostCall(_, values)
            | List(values)
            | Tuple(values)
            | Closure(_, values)
            | Parallel(_, values)
            | StructuralCompare(_, values)
            | StructuralHash(values)
            | StructuralDisplay(values) => {
                for value in values {
                    f(value)?;
                }
                Ok(())
            }
            Interpolated(interpolation) => {
                for hole in &interpolation.holes {
                    f(&hole.operand)?;
                    if let Some(method) = &hole.method {
                        f(method)?;
                    }
                }
                Ok(())
            }
            SelectWait(wait) => wait.children().try_for_each(f),
            _ => Ok(()),
        }
    }

    /// Visits children in `children` order without allocating a temporary vector.
    pub(crate) fn try_for_each_child_mut<'a>(
        &'a mut self,
        f: &mut dyn FnMut(&'a mut Self) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        use TypedExprKind::*;
        match &mut self.kind {
            Unary(_, value)
            | Borrow(value, _)
            | BorrowOperand(value)
            | Dereference(value)
            | ReferenceOperand(value)
            | Cast(value)
            | SaturatingIndex(value)
            | FromEnd { offset: value, .. }
            | Field(value, _)
            | Length(value)
            | StringLength(value)
            | RoutineGo(value)
            | NewLiteral(value)
            | UnionTag(value)
            | Checked(value)
            | Return(value)
            | UnionPayload { value, .. }
            | Construct {
                payload: Some(value),
                ..
            }
            | ListTail(value, _) => f(value),
            Try(handled) => {
                let TypedTry {
                    body,
                    handler,
                    finally,
                } = handled.as_mut();
                std::iter::once(body)
                    .chain(std::iter::once(handler))
                    .chain(finally.iter_mut())
                    .try_for_each(f)
            }
            Binary(_, a, b)
            | Assign(a, b)
            | Index(a, b)
            | NewArray(a, b)
            | NewList(a, b)
            | While {
                condition: a,
                body: b,
            } => [a.as_mut(), b.as_mut()].into_iter().try_for_each(f),
            ForEach(fe) => [fe.source.as_mut(), fe.body.as_mut()]
                .into_iter()
                .try_for_each(f),
            ForRange(fr) => [
                fr.start.as_mut(),
                fr.step.as_mut(),
                fr.finish.as_mut(),
                fr.body.as_mut(),
            ]
            .into_iter()
            .try_for_each(f),
            Call(callee, arguments) => std::iter::once(callee.as_mut())
                .chain(arguments.iter_mut())
                .try_for_each(f),
            Lambda(lam) => f(&mut lam.body),
            If {
                condition,
                then_branch,
                else_branch,
            } => [
                condition.as_mut(),
                then_branch.as_mut(),
                else_branch.as_mut(),
            ]
            .into_iter()
            .try_for_each(f),
            Match(m) => visit_match_children_mut(&mut m.value, &mut m.arms, f),
            Block { bindings, result } => bindings
                .iter_mut()
                .map(|(_, value)| value)
                .chain(std::iter::once(result.as_mut()))
                .try_for_each(f),
            Record(fields) => fields.iter_mut().map(|(_, value)| value).try_for_each(f),
            Slice { value, start, end } => std::iter::once(value.as_mut())
                .chain(start.iter_mut().map(Box::as_mut))
                .chain(end.iter_mut().map(Box::as_mut))
                .try_for_each(f),
            RecordUpdate { base, fields } => std::iter::once(base.as_mut())
                .chain(fields.iter_mut().map(|(_, value)| value))
                .try_for_each(f),
            Array(values)
            | HostCall(_, values)
            | List(values)
            | Tuple(values)
            | Closure(_, values)
            | Parallel(_, values)
            | StructuralCompare(_, values)
            | StructuralHash(values)
            | StructuralDisplay(values) => values.iter_mut().try_for_each(f),
            Interpolated(interpolation) => interpolation
                .holes
                .iter_mut()
                .flat_map(|hole| std::iter::once(&mut hole.operand).chain(hole.method.iter_mut()))
                .try_for_each(f),
            SelectWait(wait) => wait.children_mut().try_for_each(f),
            _ => Ok(()),
        }
    }
}

/// PR68 Phase 2: clears `arm.borrowed` for bindings promoted to consuming moves by ownership check.
pub(crate) fn strip_borrowed_bindings(expr: &mut TypedExpr, ids: &BTreeSet<usize>) {
    if let TypedExprKind::Match(m) = &mut expr.kind {
        for arm in &mut m.arms {
            arm.borrowed.retain(|id| !ids.contains(id));
        }
    }
    let _ = expr.try_for_each_child_mut(&mut |child| {
        strip_borrowed_bindings(child, ids);
        Ok(())
    });
}

fn visit_match_children_mut<'a>(
    value: &'a mut TypedExpr,
    arms: &'a mut [TypedMatchArm],
    f: &mut dyn FnMut(&'a mut TypedExpr) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    f(value)?;
    for arm in arms {
        for alternative in &mut arm.alternatives {
            for step in &mut alternative.steps {
                f(step.expression_mut())?;
            }
            for (_, value) in &mut alternative.bindings {
                f(value)?;
            }
        }
        if let Some(guard) = &mut arm.guard {
            f(guard)?;
        }
        f(&mut arm.body)?;
    }
    Ok(())
}

/// Checks one `Main` module without a standard library, preserving 2026 conventions.
/// Use [`check_modules`] and an explicit [`ModuleInput::edition`] for newer conventions.
pub fn check(program: &Program) -> Result<CheckedModule, Diagnostic> {
    let declared = program.namespace.as_ref().map(|namespace| &namespace.path);
    let (name, namespace) = crate::module_identity("Main", declared, "", "")?;
    check_modules(&[ModuleInput {
        name: &name,
        program,
        origin: ModuleOrigin::User,
        namespace: &namespace,
        entry: true,
        edition: crate::syntax::Edition::E2026,
        package: None,
        scope: None,
        orphan_as_dependency: false,
    }])
}

#[derive(Clone, Debug)]
struct NameInfo {
    id: usize,
    name: String,
    module: String,
    visibility: Visibility,
}

impl NameInfo {
    fn visible_from(&self, requester: &str) -> bool {
        self.visibility == Visibility::Public || self.module == requester
    }

    fn require_visible(&self, kind: &str, requester: &str, span: Span) -> Result<(), Diagnostic> {
        if self.visible_from(requester) {
            return Ok(());
        }
        Err(self.private_error(kind, span))
    }

    fn private_error(&self, kind: &str, span: Span) -> Diagnostic {
        let name = if kind == "type" {
            type_display(&self.name)
        } else {
            declaration_display(&self.name)
        };
        Diagnostic::of(
            DiagnosticKind::PrivateNameAccess,
            format!(
                "private {kind} '{name}' is only visible inside module '{}'; expose a public wrapper or move the use into the same module",
                namespace_display(&self.module)
            ),
            span,
        )
    }
}

#[path = "intern.rs"]
mod intern;

/// Where a function is declared: its name and the spans of its parameters' types, for the
/// notes of diagnostics that point at the signature.
#[derive(Clone, Default)]
struct DeclaredFunction {
    name: String,
    parameters: Vec<Span>,
    /// Whether the function is a partial active recognizer whose declared result resolves to
    /// `bool` (also through an alias): it has no payload, which a poisoned signature no longer
    /// tells (G45). Set where the recognizers are registered.
    bool_partial: bool,
}

#[derive(Default)]
struct Names {
    /// The `E1040`s of old type names that `type_head` resolved as their replacements (TZ03); each
    /// stage moves them into the diagnostics before it checks them (`flush_renamed`).
    renamed: std::sync::Mutex<Vec<Diagnostic>>,
    /// By function id; the declarations of tests and benches stay empty.
    declared: Vec<DeclaredFunction>,
    warning_options: warnings::WarningOptions,
    borrowing_modules: BTreeSet<String>,
    module_editions: BTreeMap<String, crate::syntax::Edition>,
    root_user_modules: BTreeSet<String>,
    /// E35: modules whose root package is checked with the dependency orphan-instance rule.
    orphan_as_dependency: BTreeSet<String>,
    modules: BTreeMap<String, ModuleOrigin>,
    /// Module keys by full name (`Namespace.File`), and each module's namespace by key. The
    /// full name of a module of a package that shares its namespace starts with the package's
    /// instance segment here (E30); its namespace is the one that its sources write.
    full_modules: BTreeMap<String, String>,
    module_namespaces: BTreeMap<String, String>,
    /// E30: what the code of each package may name, by `PackageScope::index`. Empty unless the
    /// program has several packages: without them every module names every other through
    /// `full_modules`.
    packages: Vec<PackageNames>,
    /// E30: the `PackageScope::index` of the package of each module that a manifest governs,
    /// by key.
    module_packages: BTreeMap<String, usize>,
    /// E36: the manifest package name of each dependency package, by `PackageScope::index`.
    package_names: BTreeMap<usize, String>,
    /// E37 Item 1: first declaration spans for duplicate-name diagnostics (`E1001`).
    decl_spans: BTreeMap<String, Span>,
    /// E37 Items 1 & 2: diagnostics-only `@cfg(...)` metadata (active conditions by
    /// `(source_index, name_span_start)`, excluded declarations with module key, and target).
    cfg_target: Option<crate::target::TargetProfile>,
    cfg_active: BTreeMap<(Option<usize>, usize), String>,
    cfg_excluded: Vec<(String, crate::syntax::ExcludedCfg)>,
    /// The namespaces that each module's `using` declarations import, by key.
    module_usings: BTreeMap<String, Vec<String>>,
    builders: BTreeMap<String, BTreeSet<String>>,
    /// The keys of the builders that declare each `@alias` name (`.tc` files, in module order).
    builder_aliases: BTreeMap<String, Vec<String>>,
    type_aliases: BTreeMap<String, (NameInfo, TypeAliasDecl)>,
    type_alias_names: BTreeMap<String, Vec<String>>,
    records: BTreeMap<String, NameInfo>,
    record_aliases: BTreeMap<String, Vec<String>>,
    /// `extern type` handles share the type namespace with records and unions.
    handles: BTreeMap<String, NameInfo>,
    handle_kinds: Vec<HandleKind>,
    handle_aliases: BTreeMap<String, Vec<String>>,
    /// The `extern class` and `extern category` declarations, resolved (M01, M02). Empty in a
    /// program without them.
    objc: crate::objc::ObjcClasses,
    /// Whether some type expression named `ObjC.Object`, whose values are bound to their thread
    /// like those of an `extern type local` (M01).
    objc_object_used: std::sync::atomic::AtomicBool,
    /// Whether some type expression named `ObjC.Exception` (M05): its values own an object that
    /// their drop releases, though no class is declared.
    objc_exception_used: std::sync::atomic::AtomicBool,
    /// The function that stands for a member called on a class, category or protocol, by the
    /// qualified name of that owner and the member's name (M02, M03). Only the pairs that some
    /// expression of the program spells are there.
    objc_sends: BTreeMap<(String, String), usize>,
    /// The function that stands for `Name.Super.member`, by the qualified name of the exported
    /// class `Name` and the member's name (M03).
    objc_super_sends: BTreeMap<(String, String), usize>,
    /// The qualified names of the `extern class export` declarations whose members bind a top-level
    /// function id via `= impl` (M03).
    objc_impl_classes: BTreeMap<usize, BTreeSet<String>>,
    /// W25: resolved `extern interface` declarations. Empty in a program without them.
    com: crate::com::ComInterfaces,
    /// W25: whether some type expression named `Com.IUnknown` (thread-bound like `extern type local`).
    com_iunknown_used: std::sync::atomic::AtomicBool,
    /// W25: synthetic function id for `(owner_interface, method_name)`.
    com_calls: BTreeMap<(String, String), usize>,
    /// PR52: extern function ids that must be called directly (inline views/data/ObjC/COM or callbacks)
    /// and must not be wrapped by `callback_adapter`'s non-capturing direct-call fast path.
    direct_only_externs: BTreeSet<usize>,
    /// C20: qualified names of synthesized `<Name>Soa` companion records.
    soa_containers: BTreeSet<String>,
    /// C20: synthetic function id for `(qualified_soa_record, member_name)`.
    soa_calls: BTreeMap<(String, String), usize>,
    /// C20: field index of the base `@soa` record for column-slice accessors `(qualified_soa_record, member_name)`.
    soa_field_calls: BTreeMap<(String, String), usize>,
    /// C20: non-`Copy` `(field_name, field_type_display)` blocking `<Name>Soa.get`.
    soa_noncopy_get: BTreeMap<String, (String, String)>,
    /// C20: function declaration ids synthesized for `@soa` companion containers.
    soa_generated_fns: BTreeSet<usize>,
    /// C20: `<Name>Soa.empty` function ids (`unit -> <Name>Soa`), accepting both `empty ()` and `empty()`.
    soa_empty_fns: BTreeSet<usize>,
    /// A60: qualified names of `@newtype` nominal types and refined transparent aliases exposing companion functions.
    newtype_containers: BTreeSet<String>,
    /// A60: synthetic function id for `(qualified_owner, member_name)` (`make`, `try_make`, `get`, `get_ref`).
    newtype_calls: BTreeMap<(String, String), usize>,
    /// A60: function declaration ids synthesized for `@newtype` and refined type aliases.
    newtype_generated_fns: BTreeSet<usize>,
    /// A60: static refinement metadata per top-level function declaration id.
    function_refinements: BTreeMap<usize, crate::refinement::FunctionRefinements>,
    /// A60: refinement spec for the `Some` payload of a synthesized `Alias.try_make` function id.
    alias_try_make_specs: BTreeMap<usize, crate::refinement::RefinedSpec>,
    /// A60: refinement spec for the wrapped value of a synthesized `Name.try_make` function id.
    newtype_try_make_specs: BTreeMap<usize, crate::refinement::RefinedSpec>,
    /// A60: refinement shapes on record fields `(record_id, field_index)`.
    record_field_refinements: BTreeMap<(usize, usize), crate::refinement::RefinementShape>,
    /// A60: refinement shapes on declared union case payloads `(union_id, case_index)`.
    union_case_refinements: BTreeMap<(usize, usize), crate::refinement::RefinementShape>,
    /// Number of type parameters of each record declaration, by record id.
    record_arities: Vec<usize>,
    /// The qualified name of each record declaration, by record id: the canonical order of anonymous
    /// union members compares records by name before they are checked (A24).
    record_names: Vec<String>,
    /// Whether each type parameter of a record is a length parameter `const N: i64` (A16).
    record_lengths: Vec<Box<[bool]>>,
    /// Unions share the type namespace with records and classes.
    unions: BTreeMap<String, NameInfo>,
    union_aliases: BTreeMap<String, Vec<String>>,
    union_arities: Vec<usize>,
    union_lengths: Vec<Box<[bool]>>,
    /// The qualified name of each union declaration, by union id, as `record_names` (A24).
    union_names: Vec<String>,
    /// The ids of the synthesized declarations `$anonymous.Union$n`, from n = 2: empty unless some
    /// module writes an anonymous union or a type test (A24).
    anonymous_unions: Vec<usize>,
    /// Union cases by qualified `Module.Case`; a module declares each case name once.
    cases: BTreeMap<String, CaseInfo>,
    case_aliases: BTreeMap<String, Vec<String>>,
    /// Built-in class names and qualified user class names, as in `Classes`.
    classes: BTreeSet<String>,
    /// Qualified user class names by unqualified name.
    class_aliases: BTreeMap<String, Vec<String>>,
    functions: BTreeMap<String, NameInfo>,
    symbols: intern::Interner,
    function_ids: std::collections::HashMap<(intern::Symbol, intern::Symbol), usize>,
    constants: BTreeSet<usize>,
    /// The functions declared `const def` (D11), by function id.
    const_functions: BTreeSet<usize>,
    pure_functions: BTreeSet<usize>,
    /// Evaluated scalar `const` values (`i64` / `bool`) usable in type-level positions (A16, A45, A49).
    const_scalars: BTreeMap<usize, const_type_expr::ConstScalarValue>,
    constant_names: BTreeMap<String, NameInfo>,
    active_patterns: BTreeMap<String, (NameInfo, ActiveCase)>,
    active_aliases: BTreeMap<String, Vec<String>>,
    /// The declarations that typed holes search (G25), built on the first hole of a check.
    search_index: std::sync::OnceLock<Vec<find::Entry>>,
    /// Whether the candidates of an unresolved name also come from the opt-in std modules that the
    /// check does not load, as `EditorCheck::opt_in_candidates` asks (PB08 O6).
    opt_in_candidates: bool,
}

/// What the code of one package may name (E30).
#[derive(Default)]
struct PackageNames {
    /// Module keys by the full name that the package's code writes: its own modules, those of
    /// its direct dependencies under the namespaces that its manifest gives them, and std's.
    modules: BTreeMap<String, String>,
    /// The packages whose declarations a bare name finds: the package and its direct
    /// dependencies, in order.
    visible: Vec<usize>,
}

/// How the name before `{` of a computation expression resolves.
enum BuilderName<'a> {
    /// The key of the builder module that the name, or its `@alias`, names.
    Builder(&'a str),
    /// An `@alias` that these builders declare, all in sight.
    Ambiguous(Vec<&'a str>),
    /// No builder.
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveCase {
    TotalSingle,
    BoolPartial,
    MaybePartial,
    TotalCase { index: usize, count: usize },
}

#[derive(Clone, Debug)]
struct CaseInfo {
    /// `id` is the union id, and `name` is the qualified `Module.Case`.
    info: NameInfo,
    case: usize,
    has_payload: bool,
}

/// A record, union, alias or extern type name.
#[derive(Clone, Copy)]
enum NamedType<'a> {
    Record(&'a NameInfo),
    Union(&'a NameInfo),
    Alias(&'a NameInfo),
    Handle(&'a NameInfo),
}

impl<'a> NamedType<'a> {
    fn info(self) -> &'a NameInfo {
        match self {
            Self::Record(info) | Self::Union(info) | Self::Alias(info) | Self::Handle(info) => info,
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Self::Record(_) => "record",
            Self::Union(_) => "union",
            Self::Alias(_) => "type alias",
            Self::Handle(_) => "extern type",
        }
    }
}

/// What the head of a type application such as `Add<'a>` or `Pair<i64, string>` names.
enum TypeHead<'a> {
    Class,
    Type(NamedType<'a>),
}

/// The outcome of looking a name up among the declarations of all modules.
enum Choice<T> {
    /// The declaration and its rank: 0 for a built-in class, the requester's
    /// own declaration, or an exact qualified name, and 1 + tier for the
    /// unique visible declaration of a tier.
    Found(T, u8),
    /// The visible declarations of the first tier that has several, and its rank.
    Ambiguous(Vec<T>, u8),
    /// Only private declarations of other modules have the name.
    Hidden(T),
    Missing,
}

impl<T> Choice<T> {
    fn rank(&self) -> Option<u8> {
        match self {
            Self::Found(_, rank) | Self::Ambiguous(_, rank) => Some(*rank),
            Self::Hidden(_) | Self::Missing => None,
        }
    }
}

/// Starts a name that the compiler builds from a resolved declaration, such
/// as `::Geometry.Point.Point`: a module key, `.`, and the declaration's
/// name, which namespace resolution leaves as it is. Source paths never
/// start with `::`.
const KEY_PATH: &str = "::";

fn key_path(qualified: &str) -> String {
    if qualified.contains('.') {
        format!("{KEY_PATH}{qualified}")
    } else {
        qualified.to_owned()
    }
}

/// A dotted full name or namespace as source code writes it, as
/// `Sample::Features::Shape` for `Sample.Features.Shape`.
/// The help of `E1040` for `Async { }` and `async { }` and the builder operations of `Async` (TZ13).
pub(crate) const ASYNC_EXPRESSION_HELP: &str =
    "run the work directly; to wait for I/O while other work runs, spawn tzroutines";

/// The help of `E1040` for the types of `Async` (TZ13).
const ASYNC_TYPE_HELP: &str = "return the value directly, or use a Channel to deliver it later";

/// A name that the language had and has no longer (TZ03; TZ12 and TZ13 add theirs): the kind of
/// its `E1040`, the message, the help, and the name to write instead. It is asked only when
/// `module.name` resolves to nothing, so a definition of the program with that name wins.
pub(crate) fn removed_feature(
    module: &str,
    name: &str,
) -> Option<(DiagnosticKind, String, &'static str, Option<String>)> {
    match (module, name) {
        // TZ12: the functions of `Task`, which TZ12 removed. Only `Task.scope` has a replacement that
        // means the same (`Routine.scope`, with the same arguments).
        ("Task", "run") => Some((
            DiagnosticKind::RemovedTaskApi,
            "'Task.run' was removed".to_owned(),
            "call the work directly",
            None,
        )),
        ("Task", "parallel") => Some((
            DiagnosticKind::RemovedTaskApi,
            "'Task.parallel' was removed".to_owned(),
            "use Parallel.init or Parallel.map for data parallelism, or tzroutines with a WaitGroup",
            None,
        )),
        ("Task", "parallel_results") => Some((
            DiagnosticKind::RemovedTaskApi,
            "'Task.parallel_results' was removed".to_owned(),
            "use ErrGroup: ErrGroup.go for each job and ErrGroup.wait for the first error",
            None,
        )),
        ("Task", "scope") => Some((
            DiagnosticKind::RemovedTaskApi,
            "'Task.scope' was removed".to_owned(),
            "use Routine.scope, which takes the same arguments",
            Some("Routine.scope".to_owned()),
        )),
        // TZ13: the module `Async` and the async twins of the Net operations, which TZ13 removed. None
        // has a replacement that means the same.
        ("Async", "run" | "block_on") => Some((
            DiagnosticKind::RemovedAsync,
            format!("'Async.{name}' was removed"),
            "call the work directly (in a tzroutine, I/O waits without stopping other tzroutines)",
            None,
        )),
        ("Async", "all" | "all_results") => Some((
            DiagnosticKind::RemovedAsync,
            format!("'Async.{name}' was removed"),
            "spawn a tzroutine per job and wait with WaitGroup, or with ErrGroup for the first error",
            None,
        )),
        ("Async", "sleep" | "now" | "yield") => Some((
            DiagnosticKind::RemovedAsync,
            format!("'Async.{name}' was removed"),
            "use Time.sleep, Time.mono, or Routine.yield",
            None,
        )),
        ("Async", "start" | "host") => Some((
            DiagnosticKind::RemovedAsync,
            format!("'Async.{name}' was removed"),
            "the host-driven executor was removed; call exports from host threads (native) or await the export's Promise (WebAssembly with --wasm-feature jspi)",
            None,
        )),
        ("Async", "Async" | "Operation" | "Step" | "Next") => Some((
            DiagnosticKind::RemovedAsync,
            format!("the type 'Async.{name}' was removed"),
            ASYNC_TYPE_HELP,
            None,
        )),
        // The builder's operations, which a program could call by name.
        ("Async", "Return" | "ReturnFrom" | "Bind" | "Delay" | "Zero" | "Combine" | "For") => {
            Some((
                DiagnosticKind::RemovedAsync,
                format!("'Async.{name}' was removed"),
                ASYNC_EXPRESSION_HELP,
                None,
            ))
        }
        (
            "Net",
            "connect_async"
            | "accept_async"
            | "read_async"
            | "write_async"
            | "recv_from_async"
            | "send_to_async"
            | "bind_async"
            | "bind_udp_async"
            | "close_async"
            | "close_listener_async"
            | "close_udp_async"
            | "shutdown_async",
        ) => Some((
            DiagnosticKind::RemovedNetAsync,
            format!("'Net.{name}' was removed"),
            "call Net.connect (and the others without '_async') in a tzroutine; it waits without stopping other tzroutines",
            None,
        )),
        ("Channel", "bounded" | "clone_sender" | "Sender" | "Receiver") => Some((
            DiagnosticKind::RenamedToDataChannel,
            format!("'Channel.{name}' is now 'DataChannel.{name}'"),
            "the channel with separate Sender and Receiver ends was renamed to DataChannel; the name Channel is now Go's two-way channel (Channel.make)",
            Some(format!("DataChannel.{name}")),
        )),
        _ => None,
    }
}

/// The help of `E1040` for the renamed functions of `IO` (E17, KS06).
const RENAMED_IO_HELP: &str = "the input and output functions of IO are IO.gets, IO.print, IO.puts, IO.eprint, IO.eputs, and their 'try_' forms; run 'tsuzuri fix' to update calls";

/// KS06 (and E17): maps all 18 legacy `IO` function names (10 E17 names + 8 pre-E17 names)
/// directly to their current C-style names (`print`, `puts`, `eprint`, `eputs`, `gets`, and
/// `try_` forms) in one `tsuzuri fix` round. Asked only when `IO.name` resolves to nothing and
/// `IO` is the std module (`Checker::renamed_io_function`).
pub(crate) fn renamed_io_function(name: &str) -> Option<&'static str> {
    Some(match name {
        "write" => "print",
        "writeln" | "write_line" => "puts",
        "write_err" | "write_error" => "eprint",
        "write_errln" | "write_error_line" => "eputs",
        "readln" | "read_line" => "gets",
        "try_write" => "try_print",
        "try_writeln" | "try_write_line" => "try_puts",
        "try_write_err" | "try_write_error" => "try_eprint",
        "try_write_errln" | "try_write_error_line" => "try_eputs",
        "try_readln" | "try_read_line" => "try_gets",
        _ => return None,
    })
}

const RENAMED_BUILTIN_HELP: &str = "built-in conversion and copy functions use concise C-style names (strdup, str, int, flt); run 'tsuzuri fix' to update calls";

/// KS06: unqualified built-in functions renamed under D-70 (`E1040` `renamed_builtin`), checked
/// only after local bindings, type parameters, active patterns, module-local `def`, `Builtin::ALL`,
/// and union cases all fail to resolve.
pub(crate) fn renamed_builtin(name: &str) -> Option<(Builtin, &'static str)> {
    Some(match name {
        "clone_string" => (Builtin::CloneString, "strdup"),
        "to_string" => (Builtin::ToString, "str"),
        "to_int" => (Builtin::ToInt, "int"),
        "to_float" => (Builtin::ToFloat, "flt"),
        _ => return None,
    })
}

const RENAMED_STD_HELP: &str = "standard library functions use concise names without repeating the module name; run 'tsuzuri fix' to update calls";

/// Standard library functions renamed under D-70 (KS03+): reported as `E1040`
/// (`renamed_std_function`) with a `Certain` fix when `module` resolves to the std module
/// (`Checker::renamed_std_function`).
pub(crate) fn renamed_std_function(module: &str, name: &str) -> Option<&'static str> {
    Some(match (module, name) {
        ("Dir", "create") => "make",
        ("Dir", "remove") => "rm",
        ("Dir", "list") => "ls",
        ("File", "metadata") => "stat",
        ("File", "link_metadata") => "lstat",
        ("File", "remove") => "rm",
        ("File", "read_bytes") => "read_all",
        ("File", "read_text") => "reads",
        ("File", "write_bytes") => "write_all",
        ("File", "write_text") => "writes",
        ("File", "append_text") => "append",
        ("Path", "file_name") => "base",
        ("Path", "parent") => "up",
        ("Path", "extension") => "ext",
        ("Env", "current_dir") => "cwd",
        ("Env", "executable_path") => "exe",
        ("Env", "os_version") => "os",
        ("Time", "monotonic_ns") => "mono",
        ("Time", "unix_ns") => "unix",
        ("Time", "sleep_ms") => "msleep",
        ("Char", "is_ascii_alphabetic") => "is_alpha",
        ("Char", "is_ascii_digit") => "is_digit",
        ("Char", "is_ascii_lower") => "is_lower",
        ("Char", "is_ascii_upper") => "is_upper",
        ("Char", "to_ascii_lower") => "lower",
        ("Char", "to_ascii_upper") => "upper",
        ("Utf8Char", "is_ascii_alphabetic") => "is_alpha",
        ("Utf8Char", "is_ascii_digit") => "is_digit",
        ("Utf8Char", "is_ascii_lower") => "is_lower",
        ("Utf8Char", "is_ascii_upper") => "is_upper",
        ("Utf8Char", "to_ascii_lower") => "lower",
        ("Utf8Char", "to_ascii_upper") => "upper",
        // KS04: Maybe, Result, String, Utf8String, ZString, ZUtf8String, Bytes, SmallBytes,
        // ByteWriter, BufIo, Json.
        ("Maybe", "default_value") => "or",
        ("Maybe", "default_with") => "or_fn",
        ("Result", "default_value") => "or",
        ("Result", "default_with") => "or_fn",
        ("Result", "is_error") => "is_err",
        ("Result", "get_error") => "err",
        ("Result", "map_error") => "map_err",
        ("String", "length") => "len",
        ("String", "char_count") => "len",
        ("String", "starts_with") => "has_pfx",
        ("String", "ends_with") => "has_sfx",
        ("String", "to_ascii_lower") => "lower",
        ("String", "to_ascii_upper") => "upper",
        ("String", "from_code_units") => "of_u16",
        ("String", "to_code_units") => "to_u16",
        ("Utf8String", "length") => "len",
        ("Utf8String", "char_count") => "count_chars",
        ("Utf8String", "starts_with") => "has_pfx",
        ("Utf8String", "ends_with") => "has_sfx",
        ("Utf8String", "to_ascii_lower") => "lower",
        ("Utf8String", "to_ascii_upper") => "upper",
        ("Utf8String", "from_string") => "of_str",
        ("Utf8String", "empty_decoder") => "decoder",
        ("Utf8String", "decoder_has_pending") => "has_pending",
        ("ZString", "to_string") => "str",
        ("ZUtf8String", "to_utf8string") => "utf8",
        ("Bytes", "find_byte") => "find",
        ("Bytes", "find_byte_from") => "find_from",
        ("Bytes", "rfind_byte") => "rfind",
        ("Bytes", "find_slice") => "find_sub",
        ("Bytes", "rfind_slice") => "rfind_sub",
        ("Bytes", "split_once_byte") => "split_byte",
        ("Bytes", "rsplit_once_byte") => "rsplit_byte",
        ("Bytes", "starts_with") => "has_pfx",
        ("Bytes", "ends_with") => "has_sfx",
        ("Bytes", "eq_ignore_ascii_case") => "eq_fold",
        ("Bytes", "starts_with_ignore_ascii_case") => "has_pfx_fold",
        ("Bytes", "trim_ascii") => "trim",
        ("Bytes", "trim_ascii_start") => "trim_start",
        ("Bytes", "trim_ascii_end") => "trim_end",
        ("Bytes", "parse_i64_ascii") => "parse_i64",
        ("Bytes", "parse_u64_ascii") => "parse_u64",
        ("Bytes", "parse_u64_hex_ascii") => "parse_hex",
        ("Bytes", "read_i64_ascii") => "read_i64",
        ("Bytes", "read_u64_ascii") => "read_u64",
        ("Bytes", "read_u64_hex_ascii") => "read_hex",
        ("Bytes", "write_i64_ascii") => "put_i64",
        ("Bytes", "write_u64_ascii") => "put_u64",
        ("Bytes", "write_u64_hex_lower_ascii") => "put_hex",
        ("Bytes", "write_u64_hex_upper_ascii") => "put_hex_up",
        ("Bytes", "ascii_digits_i64") => "digits_i64",
        ("Bytes", "ascii_digits_u64") => "digits_u64",
        ("Bytes", "ascii_hex_digits_u64") => "hex_digits",
        ("SmallBytes", "of_bytes") => "of",
        ("SmallBytes", "to_bytes") => "to_array",
        ("SmallBytes", "inline_capacity") => "inline_cap",
        ("SmallBytes", "length") => "len",
        ("SmallBytes", "capacity") => "cap",
        ("ByteWriter", "write_byte") => "u8",
        ("ByteWriter", "write_bytes") => "put",
        ("ByteWriter", "write_i64") => "i64",
        ("ByteWriter", "write_u64") => "u64",
        ("ByteWriter", "write_f64") => "f64",
        ("ByteWriter", "write_f64_fixed") => "f64_fixed",
        ("ByteWriter", "write_string") => "str",
        ("ByteWriter", "write_utf8") => "utf8",
        ("ByteWriter", "write_hex_lower") => "hex",
        ("ByteWriter", "write_hex_upper") => "hex_up",
        ("ByteWriter", "write_json_escaped_bytes") => "json_esc",
        ("ByteWriter", "write_json_escaped_string") => "json_esc_str",
        ("ByteWriter", "write_json_escaped_utf8") => "json_esc_utf8",
        ("ByteWriter", "write_html_escaped_bytes") => "html_esc",
        ("ByteWriter", "write_html_escaped_string") => "html_esc_str",
        ("ByteWriter", "write_html_escaped_utf8") => "html_esc_utf8",
        ("ByteWriter", "write_url_encoded") => "url_enc",
        ("ByteWriter", "decode_url_into") => "url_dec_into",
        ("ByteWriter", "slice_writer") => "buf",
        ("ByteWriter", "slice_as_bytes") => "buf_bytes",
        ("ByteWriter", "slice_written") => "buf_len",
        ("ByteWriter", "slice_remaining") => "buf_rem",
        ("ByteWriter", "slice_write_byte") => "buf_u8",
        ("ByteWriter", "slice_write_bytes") => "buf_put",
        ("ByteWriter", "slice_write_i64") => "buf_i64",
        ("ByteWriter", "slice_write_u64") => "buf_u64",
        ("ByteWriter", "slice_write_f64") => "buf_f64",
        ("ByteWriter", "slice_write_f64_fixed") => "buf_f64_fixed",
        ("ByteWriter", "slice_write_string") => "buf_str",
        ("ByteWriter", "slice_write_utf8") => "buf_utf8",
        ("ByteWriter", "slice_write_hex_lower") => "buf_hex",
        ("ByteWriter", "slice_write_hex_upper") => "buf_hex_up",
        ("ByteWriter", "slice_write_json_escaped_bytes") => "buf_json_esc",
        ("ByteWriter", "slice_write_html_escaped_bytes") => "buf_html_esc",
        ("ByteWriter", "slice_write_url_encoded") => "buf_url_enc",
        ("BufIo", "fill_buf") => "fill",
        ("BufIo", "reader_capacity") => "rcap",
        ("BufIo", "reader_inner") => "rinner",
        ("BufIo", "reader_inner_mut") => "rinner_mut",
        ("BufIo", "reader_into_inner") => "into_rinner",
        ("BufIo", "reader_with_capacity") => "reader_cap",
        ("BufIo", "writer_capacity") => "wcap",
        ("BufIo", "writer_buffered") => "wlen",
        ("BufIo", "writer_inner") => "winner",
        ("BufIo", "writer_inner_mut") => "winner_mut",
        ("BufIo", "writer_into_inner") => "into_winner",
        ("BufIo", "writer_into_parts") => "into_wparts",
        ("BufIo", "writer_with_capacity") => "writer_cap",
        ("BufIo", "cursor_position") => "pos",
        ("BufIo", "cursor_remaining") => "rem",
        ("Json", "write_json") => "put_raw",
        ("Json", "to_utf8string") => "to_utf8",
        ("Json", "to_utf8string_pretty") => "to_utf8_pretty",
        ("Json", "serialize_pretty") => "encode_pretty",
        // KS05: collections, sync primitives, Fft, MatrixView, Tensor, TensorCodec, TensorIO, ObjC.
        ("Array", "length") => "len",
        ("Array", "binary_search") => "bsearch",
        ("Array", "sort_descending") => "rsort",
        ("Array", "sort_by_descending") => "rsort_by",
        ("Array", "sort_in_place") => "sort_mut",
        ("Array", "sort_in_place_by") => "sort_by_mut",
        ("Array", "sort_in_place_with") => "sort_with_mut",
        ("Array", "random_shuffle_in_place") => "random_shuffle_mut",
        ("Array", "random_shuffle_in_place_by") => "random_shuffle_by_mut",
        ("Array", "random_shuffle_in_place_with") => "random_shuffle_with_mut",
        ("Vec", "length") => "len",
        ("Vec", "capacity") => "cap",
        ("Vec", "with_capacity") => "with_cap",
        ("Vec", "set_capacity") => "set_cap",
        ("Vec", "ensure_capacity") => "grow",
        ("Vec", "ensure_capacity_mut") => "grow_mut",
        ("Vec", "trim_excess") => "shrink",
        ("Vec", "true_for_all") => "all",
        ("Vec", "true_for_allr") => "allr",
        ("Vec", "for_each") => "each",
        ("Vec", "for_eachr") => "eachr",
        ("Vec", "binary_search") => "bsearch",
        ("Vec", "binary_searchr") => "bsearchr",
        ("Vec", "binary_search_with") => "bsearch_with",
        ("Vec", "binary_search_withr") => "bsearch_withr",
        ("Vec", "binary_search_range") => "bsearch_range",
        ("List", "length") => "len",
        ("List", "sort_descending") => "rsort",
        ("List", "sort_by_descending") => "rsort_by",
        ("SmallVec", "length") => "len",
        ("SmallVec", "capacity") => "cap",
        ("SmallVec", "inline_capacity") => "inline_cap",
        ("Map", "length") => "len",
        ("Map", "contains_key") => "has",
        ("Set", "length") => "len",
        ("HashMap", "length") => "len",
        ("HashMap", "with_capacity") => "with_cap",
        ("HashMap", "with_capacity_and_seed") => "with_cap_seed",
        ("HashMap", "contains_key") => "has",
        ("HashMap", "contains_key_ref") => "has_ref",
        ("HashSet", "length") => "len",
        ("HashSet", "with_capacity") => "with_cap",
        ("HashSet", "with_capacity_and_seed") => "with_cap_seed",
        ("PriorityQueue", "with_capacity") => "with_cap",
        ("PriorityQueue", "length") => "len",
        ("PriorityQueue", "capacity") => "cap",
        ("PriorityQueue", "ensure_capacity") => "grow",
        ("PriorityQueue", "ensure_capacity_mut") => "grow_mut",
        ("PriorityQueue", "trim_excess") => "shrink",
        ("PriorityQueue", "enqueue") => "push",
        ("PriorityQueue", "enqueue_mut") => "push_mut",
        ("PriorityQueue", "dequeue") => "pop",
        ("PriorityQueue", "dequeue_mut") => "pop_mut",
        ("PriorityQueue", "enqueue_dequeue") => "push_pop",
        ("PriorityQueue", "enqueue_dequeue_mut") => "push_pop_mut",
        ("PriorityQueue", "dequeue_enqueue") => "pop_push",
        ("PriorityQueue", "dequeue_enqueue_mut") => "pop_push_mut",
        ("Iter", "for_each") => "each",
        ("Arena", "with_capacity") => "with_cap",
        ("Arena", "length") => "len",
        ("BumpArena", "with_capacity") => "with_cap",
        ("BumpArena", "allocated_bytes") => "used",
        ("BumpArena", "capacity") => "cap",
        ("Channel", "length") => "len",
        ("Channel", "capacity") => "cap",
        ("ReceiveOnly", "length") => "len",
        ("ReceiveOnly", "capacity") => "cap",
        ("SendOnly", "length") => "len",
        ("SendOnly", "capacity") => "cap",
        ("SyncMap", "length") => "len",
        ("SyncMap", "for_each") => "each",
        ("Fft", "fft") => "fwd",
        ("Fft", "fft_with") => "fwd_with",
        ("Fft", "fft_axis") => "fwd_axis",
        ("Fft", "fft_parallel") => "fwd_parallel",
        ("Fft", "ifft") => "inv",
        ("Fft", "ifft_with") => "inv_with",
        ("Fft", "ifft_axis") => "inv_axis",
        ("Fft", "ifft_parallel") => "inv_parallel",
        ("Fft", "fft2") => "fwd2",
        ("Fft", "fft2_parallel") => "fwd2_parallel",
        ("Fft", "ifft2") => "inv2",
        ("Fft", "ifft2_parallel") => "inv2_parallel",
        ("Fft", "fftn") => "fwdn",
        ("Fft", "fftn_with") => "fwdn_with",
        ("Fft", "ifftn") => "invn",
        ("Fft", "ifftn_with") => "invn_with",
        ("Fft", "rfft") => "r2c",
        ("Fft", "rfft_with") => "r2c_with",
        ("Fft", "rfft_axis") => "r2c_axis",
        ("Fft", "rfft2") => "r2c2",
        ("Fft", "rfftn") => "r2cn",
        ("Fft", "rfftn_with") => "r2cn_with",
        ("Fft", "irfft") => "c2r",
        ("Fft", "irfft_len") => "c2r_len",
        ("Fft", "irfft_with") => "c2r_with",
        ("Fft", "irfft2") => "c2r2",
        ("Fft", "irfftn") => "c2rn",
        ("Fft", "irfftn_with") => "c2rn_with",
        ("Fft", "hfft") => "h2r",
        ("Fft", "hfft_len") => "h2r_len",
        ("Fft", "hfft_with") => "h2r_with",
        ("Fft", "ihfft") => "r2h",
        ("Fft", "ihfft_with") => "r2h_with",
        ("Fft", "fftshift") => "shift",
        ("Fft", "fftshift_axes") => "shift_axes",
        ("Fft", "ifftshift") => "ishift",
        ("Fft", "ifftshift_axes") => "ishift_axes",
        ("Fft", "fftfreq") => "freq",
        ("Fft", "rfftfreq") => "rfreq",
        ("Fft", "execute") => "exec",
        ("Fft", "execute_into") => "exec_into",
        ("Fft", "execute_in_place") => "exec_mut",
        ("Fft", "plan_length") => "plan_len",
        ("Fft", "plan_work_length") => "plan_work_len",
        ("MatrixView", "of_matrix") => "of",
        ("MatrixView", "to_matrix") => "own",
        ("MatrixView", "map_in_place") => "map_mut",
        ("Tensor", "to_tensor") => "own",
        ("Tensor", "map_in_place") => "map_mut",
        ("Tensor", "map2_in_place") => "map2_mut",
        ("TensorCodec", "encode_npy") => "encode",
        ("TensorCodec", "encode_npy_raw") => "encode_raw",
        ("TensorCodec", "decode_npy") => "decode",
        ("TensorCodec", "decode_npy_raw") => "decode_raw",
        ("TensorCodec", "inspect_npy") => "inspect",
        ("TensorCodec", "decode_npz" | "decode_st" | "decode_safetensors") => "decode_archive",
        ("TensorCodec", "inspect_st" | "inspect_safetensors") => "inspect_entry",
        ("TensorCodec", "encode_csv") => "encode_text",
        ("TensorCodec", "decode_csv") => "decode_text",
        ("TensorIO", "save_npy") => "save",
        ("TensorIO", "load_npy") => "load",
        ("TensorIO", "save_npy_raw") => "save_raw",
        ("TensorIO", "load_npy_raw") => "load_raw",
        ("TensorIO", "load_npz" | "load_st" | "load_safetensors") => "load_archive",
        ("TensorIO", "save_csv") => "save_text",
        ("TensorIO", "load_csv") => "load_text",
        ("TensorIO", "open_mmap_npy" | "mmap_npy") => "mmap",
        ("TensorIO", "open_mmap_npy_as" | "mmap_npy_as") => "mmap_as",
        ("TensorIO", "open_mmap_safetensors" | "mmap_st") => "mmap_entry",
        ("TensorIO", "with_mmap_npy") => "with_mmap",
        ("ObjC", "exception_name") => "exc_name",
        ("ObjC", "exception_reason") => "exc_reason",
        ("ObjC", "with_autorelease_pool") => "pool",
        ("ObjC", "call_block") => "call",
        ("ObjC", "copy_block") => "dup_block",
        ("ObjC", "load_weak") => "load",
        ("ObjC", "copy_weak") => "dup_weak",
        _ => return None,
    })
}

/// A dotted key, full name or namespace as source code writes it, as `Sample::Features` for
/// `Sample.Features`. The instance segment of a package that shares its namespace (E30) is no
/// name of the source, so it is left out.
fn namespace_display(dotted: &str) -> String {
    crate::package::without_instance(dotted).replace('.', "::")
}

/// `$bench.<index> ($iterations: i64) -> i64 = { let $case: i64 -> i64 = body; $case $iterations }`
/// (G18 D4): a body of another type reports E1003 where it is written, and the runner calls the
/// function directly. Names that start with `$` cannot hide the user's names.
fn bench_function(bench: &crate::syntax::BenchDecl, index: usize) -> FunctionDecl {
    let span = bench.body.span;
    let named = |text: &str| Ident {
        text: text.into(),
        span,
        provenance: Provenance::Generated,
    };
    let i64_type = || TypeExpr {
        kind: TypeExprKind::Named("i64".into()),
        span,
    };
    let name = |text: &str| Expr {
        kind: ExprKind::Name(named(text)),
        span,
        depth: 1,
    };
    let call = Expr {
        kind: ExprKind::Call(Box::new(name("$case")), vec![name("$iterations")]),
        span,
        depth: 2,
    };
    FunctionDecl {
        doc: None,
        name: Ident {
            text: format!("$bench.{index}"),
            span: bench.name_span,
            provenance: Provenance::Generated,
        },
        type_parameters: Vec::new(),
        regions: Vec::new(),
        recursion: None,
        visibility: Visibility::Private,
        exported: false,
        constant: false,
        pure: false,
        parameters: vec![Parameter {
            name: named("$iterations"),
            ty: i64_type(),
            mutable: false,
            json: None,
            bits: None,
        }],
        result: i64_type(),
        constraints: Vec::new(),
        body: Expr {
            kind: ExprKind::Block {
                bindings: vec![Binding {
                    name: named("$case"),
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: Some(TypeExpr {
                        kind: TypeExprKind::Function(vec![i64_type()], Box::new(i64_type())),
                        span,
                    }),
                    value: bench.body.clone(),
                    else_branch: None,
                }],
                result: Box::new(call),
            },
            span,
            depth: bench.body.depth.max(2) + 1,
        },
        contracts: Vec::new(),
    }
}

/// A key-qualified declaration as source code writes it from the root
/// namespace, as `Geometry::Point.distance` for `Geometry.Point.distance`.
fn declaration_display(qualified: &str) -> String {
    match qualified.rsplit_once('.') {
        Some((key, name)) => format!("{}.{name}", namespace_display(key)),
        None => qualified.to_owned(),
    }
}

/// A key-qualified type as source code writes it from the root namespace. A
/// type named after its module has the module's full name, as
/// `Geometry::Point` for `Geometry.Point.Point`.
///
/// A type of a package that shares its namespace with another loaded package (E30) may have
/// the name of a type of that package, so its package and version follow it, as
/// `Acme::Common::Token (package common 1.2.0)`.
fn type_display(qualified: &str) -> String {
    let written = match qualified.rsplit_once('.') {
        Some((key, name)) if module_stem(key) == name => namespace_display(key),
        _ => declaration_display(qualified),
    };
    written + &crate::package::package_note(qualified)
}

/// The file stem that ends the module key or full name `module`.
fn module_stem(module: &str) -> &str {
    module.rsplit('.').next().unwrap_or(module)
}

/// The legacy, default-read and explicitly owning entry points across editions.
pub(crate) const BORROWING_APIS: &[(&str, &str, &str)] = &[
    ("Array.map", "Array.mapr", "Array.map_owned"),
    ("Array.mapi", "Array.mapir", "Array.mapi_owned"),
    ("Array.iter", "Array.iterr", "Array.iter_owned"),
    ("Array.iteri", "Array.iterir", "Array.iteri_owned"),
    ("Array.fold", "Array.foldr", "Array.fold_owned"),
    (
        "Array.fold_back",
        "Array.foldr_back",
        "Array.fold_back_owned",
    ),
    ("List.map", "List.mapr", "List.map_owned"),
    ("List.mapi", "List.mapir", "List.mapi_owned"),
    ("List.iter", "List.iterr", "List.iter_owned"),
    ("List.iteri", "List.iterir", "List.iteri_owned"),
    ("List.fold", "List.foldr", "List.fold_owned"),
    ("List.fold_back", "List.foldr_back", "List.fold_back_owned"),
    ("Vec.push", "Vec.push_mut", "Vec.push_owned"),
];

/// The builtin module function that `path` names, as `Routine.go` or, with the
/// std namespace, `std::Routine.go`.
fn qualified_builtin(path: &str) -> Option<Builtin> {
    let path = path
        .strip_prefix(crate::stdlib::NAMESPACE)
        .and_then(|rest| rest.strip_prefix("::"))
        .filter(|member| member.contains('.'))
        .unwrap_or(path);
    let path = BORROWING_APIS
        .iter()
        .find(|(_, _, owned)| *owned == path)
        .map_or(path, |(value, _, _)| *value);
    Builtin::ALL
        .iter()
        .copied()
        .find(|builtin| builtin.name() == path)
}

/// Whether `signature` is one that an application's `main` may have: `unit -> i32`,
/// or `Array<string> -> i32` to receive the command-line arguments.
fn entry_signature(signature: &Signature) -> bool {
    signature.result == Type::I32
        && match signature.parameters.as_slice() {
            [Type::Unit] => true,
            [Type::Array(element)] => **element == Type::String,
            _ => false,
        }
}

#[path = "check/names_lookup.rs"]
mod names_lookup;

/// A format spec in the canonical spelling the lexer accepts, for diagnostics.
pub(crate) fn spec_text(spec: &FormatSpec) -> String {
    let mut text = String::new();
    if let Some(align) = spec.align {
        if spec.fill != ' ' {
            text.push(spec.fill);
        }
        text.push(match align {
            FormatAlign::Left => '<',
            FormatAlign::Right => '>',
            FormatAlign::Center => '^',
        });
    }
    if spec.plus {
        text.push('+');
    }
    if spec.width > 0 {
        text.push_str(&spec.width.to_string());
    }
    if let Some(precision) = spec.precision {
        text.push('.');
        text.push_str(&precision.to_string());
    }
    if let Some(kind) = spec.kind {
        text.push(match kind {
            FormatKind::LowerHex => 'x',
            FormatKind::UpperHex => 'X',
            FormatKind::Octal => 'o',
            FormatKind::Binary => 'b',
            FormatKind::Exponent => 'e',
            FormatKind::Fixed => 'f',
        });
    }
    text
}

pub(crate) fn display_function_name(module: &str, name: &str) -> String {
    if let Some((soa_name, member)) = name
        .strip_prefix("$soa$")
        .and_then(|rest| rest.split_once('$'))
    {
        let member = member.rsplit('$').next().unwrap_or(member);
        return format!("{module}.{soa_name}.{member}");
    }
    if let Some((nt_name, member)) = name
        .strip_prefix("$newtype$")
        .or_else(|| name.strip_prefix("$alias$"))
        .and_then(|rest| rest.split_once('$'))
    {
        return format!("{module}.{nt_name}.{member}");
    }
    match name
        .strip_prefix("$active.")
        .and_then(|name| name.rsplit_once('.'))
    {
        Some((case, "partial")) => format!("{module}.(|{case}|_|)"),
        Some((cases, _)) => format!("{module}.(|{}|)", cases.replace('.', "|")),
        None => format!("{module}.{name}"),
    }
}

/// Rejects private named types reachable from a public declaration, reporting
/// the span of the leaked type reference instead of the declaration name.
fn validate_public_type(
    expression: &TypeExpr,
    module: &str,
    owner: (&str, &str),
    names: &Names,
) -> Result<(), Diagnostic> {
    match &expression.kind {
        TypeExprKind::Named(name) => {
            if crate::numeric::primitive(name).is_none()
                && crate::numeric::fixed_point_bits(name).is_none()
                && name != "bigint"
            {
                let info = names.named_type(module, name, expression.span)?.info();
                if info.visibility == Visibility::Private {
                    let (kind, owner) = owner;
                    return Err(Diagnostic::of(
                        DiagnosticKind::PrivateTypeInPublicApi,
                        format!(
                            "private type '{}' leaks from public {kind} '{owner}'; make the {kind} private or expose a public type",
                            names.type_spelling(&info.name)
                        ),
                        expression.span,
                    ));
                }
            }
            Ok(())
        }
        TypeExprKind::Apply(head, _)
            if crate::numeric::primitive(&head.text).is_some()
                || crate::numeric::fixed_point_bits(&head.text).is_some() =>
        {
            // `resolve_type` validates fixed-point scales and rejects arguments applied to primitives.
            Ok(())
        }
        TypeExprKind::Apply(head, args) => {
            let mut lengths = Vec::new();
            if !builtin_type_head(&head.text)
                && !head.text.starts_with('\'')
                && let TypeHead::Type(named) = names.type_head(module, head)?
            {
                let info = named.info();
                if info.visibility == Visibility::Private {
                    let (kind, owner) = owner;
                    return Err(Diagnostic::of(
                        DiagnosticKind::PrivateTypeInPublicApi,
                        format!(
                            "private type '{}' leaks from public {kind} '{owner}'; make the {kind} private or expose a public type",
                            names.type_spelling(&info.name)
                        ),
                        head.span,
                    ));
                }
                lengths = names.length_parameters(named);
            }
            // Length arguments (A16) name no types.
            args.iter()
                .enumerate()
                .filter(|(index, _)| !lengths.get(*index).copied().unwrap_or(false))
                .try_for_each(|(_, arg)| validate_public_type(arg, module, owner, names))
        }
        // Classes have no visibility, so a dyn type leaks nothing (A14).
        TypeExprKind::Variable(_)
        | TypeExprKind::Length(_)
        | TypeExprKind::ConstExpr(_)
        | TypeExprKind::Dyn(_) => Ok(()),
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::FixedArray(inner, _)
        | TypeExprKind::List(inner) => validate_public_type(inner, module, owner, names),
        TypeExprKind::Refined(refined) => validate_public_type(&refined.base, module, owner, names),
        TypeExprKind::Tuple(elements) => elements
            .iter()
            .try_for_each(|element| validate_public_type(element, module, owner, names)),
        TypeExprKind::AnonymousUnion(elements) => elements
            .iter()
            .try_for_each(|element| validate_public_type(element, module, owner, names)),
        TypeExprKind::Function(parameters, result) => {
            for parameter in parameters.iter() {
                validate_public_type(parameter, module, owner, names)?;
            }
            validate_public_type(result, module, owner, names)
        }
    }
}

pub fn check_modules(modules: &[ModuleInput<'_>]) -> Result<CheckedModule, Diagnostic> {
    check_modules_all(modules).map_err(crate::first_error)
}

/// The functions that one worker takes before a stage of `check_modules_collect` uses another
/// thread, and how many a worker takes at a time.
const FUNCTIONS_PER_WORKER: usize = 64;
const FUNCTION_CHUNK: usize = 8;

pub fn check_modules_all(modules: &[ModuleInput<'_>]) -> Result<CheckedModule, DiagnosticSet> {
    check_modules_indexed_all(
        modules,
        None,
        Parallelism::library(),
        contracts::ContractMode::Check,
    )
}

pub(crate) fn check_modules_indexed_all(
    modules: &[ModuleInput<'_>],
    semantic: Option<&mut semantic::SemanticIndex>,
    parallelism: Parallelism,
    contracts: contracts::ContractMode,
) -> Result<CheckedModule, DiagnosticSet> {
    check_modules_with_capture(modules, semantic, None, parallelism, contracts, None)
}

/// What the language server's analysis asks of a check besides the module (PB08).
#[derive(Default)]
pub(crate) struct EditorCheck {
    /// Set by the check: the call facts of the ownership check, when the module still has the
    /// bodies that they describe (O4(b)) and `want_copy_facts` is true.
    pub(crate) copy_facts: Option<crate::ownership::CopyFacts>,
    /// Whether the candidates of an unresolved name (`value_pool`, `function_pool`) also come from
    /// the opt-in std modules that the check does not load, as those of a check that loads every
    /// std module do (O6). The language server loads only the opt-in modules that the sources
    /// name; its candidates, help and fixes stay those of a check that loads them all.
    pub(crate) opt_in_candidates: bool,
    /// Whether the caller needs `copy_facts` populated (false for diagnostics-only fix verification, PB40).
    pub(crate) want_copy_facts: bool,
}

/// `check_modules_indexed_all` that also fills `capture`, the declaration view of the knowledge
/// graph (G26), and does what `editor` asks (PB08). The capture only reads the checker's state:
/// the result and the diagnostics are those of the same analysis without it. With a capture, the
/// semantic index is the capture's: `semantic` is `None`.
pub(crate) fn check_modules_with_capture(
    modules: &[ModuleInput<'_>],
    semantic: Option<&mut semantic::SemanticIndex>,
    capture: Option<&mut kg_capture::Capture>,
    parallelism: Parallelism,
    contracts: contracts::ContractMode,
    editor: Option<&mut EditorCheck>,
) -> Result<CheckedModule, DiagnosticSet> {
    check_modules_with_capture_std(
        modules,
        semantic,
        capture,
        parallelism,
        contracts,
        editor,
        None,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn check_modules_with_capture_std(
    modules: &[ModuleInput<'_>],
    semantic: Option<&mut semantic::SemanticIndex>,
    capture: Option<&mut kg_capture::Capture>,
    parallelism: Parallelism,
    contracts: contracts::ContractMode,
    editor: Option<&mut EditorCheck>,
    embedded_std_from: Option<usize>,
    source_inputs: Option<&[crate::SourceInput<'_>]>,
    cfg_diagnostics: Option<&[crate::syntax::CfgDiagnostics]>,
) -> Result<CheckedModule, DiagnosticSet> {
    check_modules_with_capture_std_owned(
        modules,
        None,
        semantic,
        capture,
        parallelism,
        contracts,
        editor,
        embedded_std_from,
        source_inputs,
        cfg_diagnostics,
    )
}

/// `check_modules_with_capture_std` taking pre-extracted function declarations whose bodies were
/// moved out of `Program::functions` to eliminate AST body duplication and enable early drop
/// before specialization/ownership/emit (PB39 Phase 1).
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_modules_with_capture_std_owned(
    modules: &[ModuleInput<'_>],
    owned_functions: Option<Vec<(String, FunctionDecl)>>,
    semantic: Option<&mut semantic::SemanticIndex>,
    capture: Option<&mut kg_capture::Capture>,
    parallelism: Parallelism,
    contracts: contracts::ContractMode,
    editor: Option<&mut EditorCheck>,
    embedded_std_from: Option<usize>,
    source_inputs: Option<&[crate::SourceInput<'_>]>,
    cfg_diagnostics: Option<&[crate::syntax::CfgDiagnostics]>,
) -> Result<CheckedModule, DiagnosticSet> {
    let mut diagnostics = Diagnostics::new(0);
    let mut multiline_candidates = Vec::new();
    match check_modules_collect(
        modules,
        owned_functions,
        &mut diagnostics,
        warnings::WarningOptions::default(),
        semantic,
        capture,
        parallelism,
        contracts,
        editor,
        embedded_std_from,
        None,
        source_inputs,
        source_inputs.is_some().then_some(&mut multiline_candidates),
        cfg_diagnostics,
    ) {
        Ok(module) => Ok(module),
        Err(error) => {
            diagnostics.push(error);
            if let Some(inputs) = source_inputs {
                crate::hints::apply_multiline_call_hints(
                    &mut diagnostics,
                    &multiline_candidates,
                    inputs,
                );
            }
            Err(diagnostics.finish())
        }
    }
}

/// The module of `modules` from the analysis that the process keeps of them, after an edit of
/// bodies only (PB11), with `capture` filled as `check_modules_with_capture_std` fills it. `None`
/// when the process keeps no analysis of these modules or the edit is another one: the caller
/// then checks the modules (PB27 tries the dependency summary first).
pub(crate) fn check_modules_resident(
    modules: &[ModuleInput<'_>],
    capture: Option<&mut kg_capture::Capture>,
    parallelism: Parallelism,
    embedded_std_from: Option<usize>,
) -> Option<CheckedModule> {
    if !crate::resident::is_active() || !warnings::deprecations(modules).is_empty() {
        return None;
    }
    let _check_time = crate::timings::Phase::start("check");
    incremental::try_reuse_or_update(
        modules,
        None,
        warnings::WarningOptions::default(),
        false,
        capture,
        false,
        false,
        contracts::ContractMode::Check,
        embedded_std_from,
        parallelism,
    )
    .map(|fast| fast.module)
}

/// Source-hash-driven diagnostics-only resident check for LSP quick-fix and `source.fixAll`
/// verification (PB40).
#[allow(clippy::type_complexity)]
pub(crate) fn try_editor_diagnostics_resident(
    inputs: &[crate::SourceInput<'_>],
    embedded_std_from: Option<usize>,
    parse_one: impl FnMut(
        usize,
        &crate::SourceInput<'_>,
    ) -> Result<((String, String, bool), Program), Vec<Diagnostic>>,
) -> Option<Result<Vec<Diagnostic>, DiagnosticSet>> {
    incremental::try_reuse_or_update_inputs(inputs, true, embedded_std_from, parse_one)
}

fn build_std_template_inner(
    modules: &[ModuleInput<'_>],
    parallelism: Parallelism,
) -> Option<std_template::StdCheckedTemplate> {
    let mut diagnostics = Diagnostics::new(0);
    let mut slot = None;
    check_modules_collect(
        modules,
        None,
        &mut diagnostics,
        warnings::WarningOptions::default(),
        None,
        None,
        parallelism,
        contracts::ContractMode::Check,
        None,
        None,
        Some(&mut slot),
        None,
        None,
        None,
    )
    .ok()?;
    if !diagnostics.is_empty() {
        return None;
    }
    slot
}

/// Checks `modules`, doing what `editor` asks (PB08).
#[allow(clippy::too_many_arguments)]
fn check_modules_collect(
    modules: &[ModuleInput<'_>],
    owned_functions: Option<Vec<(String, FunctionDecl)>>,
    diagnostics: &mut Diagnostics,
    warning_options: warnings::WarningOptions,
    mut semantic: Option<&mut semantic::SemanticIndex>,
    mut capture: Option<&mut kg_capture::Capture>,
    parallelism: Parallelism,
    contract_mode: contracts::ContractMode,
    editor: Option<&mut EditorCheck>,
    embedded_std_from: Option<usize>,
    std_template_out: Option<&mut Option<std_template::StdCheckedTemplate>>,
    source_inputs: Option<&[crate::SourceInput<'_>]>,
    mut multiline_candidates: Option<&mut Vec<crate::hints::MultilineCallCandidate>>,
    cfg_diagnostics: Option<&[crate::syntax::CfgDiagnostics]>,
) -> Result<CheckedModule, Diagnostic> {
    let check_time = std_template_out
        .is_none()
        .then(|| crate::timings::Phase::start("check"));
    // A `@deprecated` declaration needs the references that the semantic index records (W1005),
    // so a project without one never collects them unless the caller asked for the index.
    let deprecations = warnings::deprecations(modules);
    let resolve_api = semantic
        .as_ref()
        .is_some_and(|index| index.resolved_api.is_some());
    let opt_in_candidates = editor
        .as_ref()
        .is_some_and(|editor| editor.opt_in_candidates);
    // PB27: an analysis without the functions that a dependency summary leaves out neither reads
    // nor replaces the analysis that the process keeps of the whole program.
    let resident_eligible = std_template_out.is_none()
        && !resolve_api
        && deprecations.is_empty()
        && crate::resident::is_active()
        && !crate::resident::is_reduced();
    let indexing = std_template_out.is_some()
        || resident_eligible
        || semantic.is_some()
        || capture.is_some()
        || !deprecations.is_empty();
    if resident_eligible
        && let Some(fast) = incremental::try_reuse_or_update(
            modules,
            source_inputs,
            warning_options,
            semantic.is_some(),
            capture.as_deref_mut(),
            opt_in_candidates,
            editor.as_ref().is_some_and(|editor| editor.want_copy_facts),
            contract_mode,
            embedded_std_from,
            parallelism,
        )
    {
        if let (Some(requested), Some(index)) = (semantic.as_deref_mut(), fast.semantic) {
            *requested = index;
        }
        if let (Some(editor), Some(copy_facts)) = (editor, fast.copy_facts) {
            editor.copy_facts = Some(copy_facts);
        }
        drop(check_time);
        return Ok(fast.module);
    }
    let mut names = Names {
        warning_options,
        opt_in_candidates,
        ..Names::default()
    };
    let module_editions: BTreeMap<_, _> = modules
        .iter()
        .map(|input| (input.name, input.edition))
        .collect();
    names.borrowing_modules = module_editions
        .iter()
        .filter(|(_, edition)| edition.borrows_parameters())
        .map(|(module, _)| (*module).to_owned())
        .collect();
    names.module_editions = module_editions
        .iter()
        .map(|(module, edition)| ((*module).to_owned(), *edition))
        .collect();
    names.root_user_modules = modules
        .iter()
        .filter(|input| input.origin == ModuleOrigin::User && input.package.is_none())
        .map(|input| input.name.to_owned())
        .collect();
    names.orphan_as_dependency = modules
        .iter()
        .filter(|input| input.origin == ModuleOrigin::User && input.orphan_as_dependency)
        .map(|input| input.name.to_owned())
        .collect();
    if let Some(entries) = cfg_diagnostics {
        for (source, (module, cfg)) in modules.iter().zip(entries).enumerate() {
            if names.cfg_target.is_none() {
                names.cfg_target = cfg.target;
            }
            for (&start, text) in &cfg.active {
                names.cfg_active.insert((Some(source), start), text.clone());
            }
            for excluded in &cfg.excluded {
                names
                    .cfg_excluded
                    .push((module.name.to_owned(), excluded.clone()));
            }
        }
    }
    let mut sources: BTreeMap<&str, (usize, ModuleOrigin)> = BTreeMap::new();
    for (source, module) in modules.iter().enumerate() {
        if diagnostics.is_full() {
            break;
        }
        // E30: the instance segment of the module's package starts its key; the rules of
        // module names are those of the name that its sources write.
        let instance = module.scope.map_or("", |scope| scope.instance.as_str());
        let key = module.name;
        let name = if instance.is_empty() {
            key
        } else {
            &key[instance.len() + 1..]
        };
        let reserved = |at: usize| {
            let message = match &module.program.namespace {
                Some(declared) if module.origin == ModuleOrigin::User && name.contains('.') => {
                    format!(
                        "namespace '{}' puts module '{}' under '{}', a name reserved for the standard library; choose another namespace",
                        declared.path.text,
                        name.rsplit('.').next().unwrap_or(name),
                        name.split('.').next().unwrap_or(name)
                    )
                }
                _ => format!(
                    "module name '{name}' is reserved for the standard library; rename the file"
                ),
            };
            Diagnostic::of(
                DiagnosticKind::ReservedStdNamespace,
                message,
                Span::default().in_source(at),
            )
        };
        if name.len() > 255 || name.split('.').count() > 16 {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::ModulePathLimit,
                "module paths are limited to 16 segments and 255 bytes",
                Span::default().in_source(source),
            ));
            continue;
        }
        if module.origin == ModuleOrigin::User
            && crate::stdlib::is_reserved_module(name.split('.').next().unwrap_or(name))
        {
            diagnostics.push(reserved(source));
            continue;
        }
        let valid = name.split('.').all(|name| {
            crate::lexer::lex(name, module.edition).is_ok_and(|tokens| {
                matches!(
                    tokens.as_slice(),
                    [Token { kind: TokenKind::Ident(text), .. }, Token { kind: TokenKind::End, .. }]
                        if text == name && name != "_"
                )
            })
        });
        let stem = name.rsplit('.').next().unwrap_or(name);
        if valid
            && module.origin == ModuleOrigin::User
            && !stem.starts_with(|first: char| first.is_ascii_uppercase())
        {
            let suggestion = stem
                .chars()
                .next()
                .filter(char::is_ascii_lowercase)
                .map(|first| {
                    format!(
                        ", for example to '{}{}'",
                        first.to_ascii_uppercase(),
                        &stem[1..]
                    )
                })
                .unwrap_or_default();
            diagnostics.push(Diagnostic::of(DiagnosticKind::InvalidModuleName,
                format!(
                    "module name '{stem}' must start with an uppercase ASCII letter; rename the file{suggestion}"
                ),
                Span::default().in_source(source),
            ));
            continue;
        }
        let full = match (module.namespace.is_empty(), instance.is_empty()) {
            (true, _) => key.to_owned(),
            (false, true) => format!("{}.{stem}", module.namespace),
            (false, false) => format!("{instance}.{}.{stem}", module.namespace),
        };
        let span = module
            .program
            .namespace
            .as_ref()
            .map_or(Span::default(), |declared| declared.path.span);
        // E30: the name that the sources write, which an instance segment does not start.
        if module.origin == ModuleOrigin::User
            && crate::package::without_instance(&full).split('.').next()
                == Some(crate::stdlib::NAMESPACE)
        {
            diagnostics.push(Diagnostic::of(DiagnosticKind::ReservedStdNamespace,
                format!(
                    "module '{}' is in the namespace 'std', which is reserved for the standard library; choose another namespace",
                    namespace_display(&full)
                ),
                span.in_source(source),
            ));
            continue;
        }
        if valid && names.full_modules.contains_key(&full) {
            diagnostics.push(Diagnostic::of(DiagnosticKind::DuplicateModule,
                format!(
                    "module '{}' is declared by more than one file; rename a file or change its namespace",
                    namespace_display(&full)
                ),
                span.in_source(source),
            ));
            continue;
        }
        let previous = sources.insert(key, (source, module.origin));
        if let Some((previous, origin)) = previous
            && (origin == ModuleOrigin::Std || module.origin == ModuleOrigin::Std)
        {
            // A user module that collides with a std module is reported at the user file.
            let at = if module.origin == ModuleOrigin::User {
                source
            } else {
                previous
            };
            diagnostics.push(reserved(at));
            continue;
        }
        if !valid {
            diagnostics.push(Diagnostic::of(DiagnosticKind::InvalidModuleName,
                format!(
                    "invalid or duplicate module name '{name}'; each .tz, .tt, or .tc filename must have a unique ASCII identifier stem, not '_' or a keyword"
                ),
                Span::default().in_source(source),
            ));
            continue;
        }
        if let Some((previous, _)) = previous {
            let prev_module = &modules[previous];
            let prev_instance = prev_module
                .scope
                .map_or("", |scope| scope.instance.as_str());
            let prev_full = match (prev_module.namespace.is_empty(), prev_instance.is_empty()) {
                (true, _) => prev_module.name.to_owned(),
                (false, true) => {
                    format!(
                        "{}.{}",
                        prev_module.namespace,
                        module_stem(prev_module.name)
                    )
                }
                (false, false) => format!(
                    "{prev_instance}.{}.{}",
                    prev_module.namespace,
                    module_stem(prev_module.name)
                ),
            };
            let prev_span = prev_module
                .program
                .namespace
                .as_ref()
                .map_or(Span::default(), |declared| declared.path.span);
            // Report at the module outside the default namespace (whose full name equals the key).
            let (at_source, at_span) = if full == key {
                (source, span)
            } else {
                (previous, prev_span)
            };
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::DuplicateModule,
                format!(
                    "module '{}' and module '{}' have the same internal name '{name}'; change the namespace of one of them, or rename a file",
                    namespace_display(&full),
                    namespace_display(&prev_full),
                ),
                at_span.in_source(at_source),
            ));
            continue;
        }
        names.modules.insert(key.to_owned(), module.origin);
        names.full_modules.insert(full, key.to_owned());
        names
            .module_namespaces
            .insert(key.to_owned(), module.namespace.to_owned());
        if let Some(scope) = module.scope {
            names.module_packages.insert(key.to_owned(), scope.index);
            if let Some(package) = module.package {
                names
                    .package_names
                    .entry(scope.index)
                    .or_insert_with(|| package.name.clone());
            }
        }
    }
    names.flush_renamed(diagnostics).check()?;
    names.scope_packages(modules, diagnostics);
    names.flush_renamed(diagnostics).check()?;
    for (source, module) in modules.iter().enumerate() {
        let mut imported: Vec<String> = Vec::new();
        for using in &module.program.usings {
            let path = &using.path.text;
            let message = match names.namespace_path(module.name, path) {
                Some(namespace) if !imported.contains(&namespace) => {
                    imported.push(namespace);
                    continue;
                }
                Some(namespace) => format!(
                    "duplicate using '{}'; remove one of them",
                    namespace_display(&namespace)
                ),
                None if names.module_path(module.name, path).is_some() => format!(
                    "'{path}' is a module, not a namespace; using takes the namespace that holds modules, and a module's members are reached as '{path}.name'"
                ),
                None => format!(
                    "using '{path}' names no namespace with modules; check the spelling or the namespace declarations"
                ),
            };
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::InvalidUsingDeclaration,
                message,
                using.path.span.in_source(source),
            ));
        }
        if !imported.is_empty() {
            names.module_usings.insert(module.name.to_owned(), imported);
        }
    }
    names.flush_renamed(diagnostics).check()?;
    (names.builders, names.builder_aliases) = computation::collect_all(modules, diagnostics);
    names.flush_renamed(diagnostics).check()?;
    let record_declarations: Vec<_> = modules
        .iter()
        .flat_map(|module| {
            module
                .program
                .records
                .iter()
                .map(|record| (module.name, record))
        })
        .collect();
    let mut function_declarations: Vec<_> = match owned_functions {
        Some(decls) => decls,
        None => modules
            .iter()
            .flat_map(|module| {
                module
                    .program
                    .functions
                    .iter()
                    .map(|function| (module.name.to_owned(), function.clone()))
            })
            .collect(),
    };
    // E30: the root package alone exports functions to the host. An `export def` of a
    // dependency is a public function of its package, so the exports of two packages, or of two
    // versions of one, never collide.
    let dependencies: BTreeSet<&str> = modules
        .iter()
        .filter(|module| module.package.is_some())
        .map(|module| module.name)
        .collect();
    if !dependencies.is_empty() {
        for (module, function) in &mut function_declarations {
            function.exported &= !dependencies.contains(module.as_str());
        }
    }
    // F08 Phase 3: the `@cpu` levels of each function declaration.
    let mut cpu_levels = BTreeMap::new();
    for module in modules {
        for attribute in &module.program.cpu_attributes {
            if let Some(id) = function_declarations.iter().position(|(owner, function)| {
                owner == module.name && function.name.text == attribute.function.text
            }) {
                cpu_levels.insert(id, attribute.levels);
            }
        }
    }
    // F18: the `@inline` / `@cold` hints of each function declaration.
    let mut inline_by_decl = BTreeMap::new();
    let mut cold_by_decl = BTreeSet::new();
    for module in modules {
        for attribute in &module.program.codegen_attributes {
            if let Some(id) = function_declarations.iter().position(|(owner, function)| {
                owner == module.name && function.name.text == attribute.function.text
            }) {
                match attribute.kind {
                    crate::syntax::CodegenHintKind::Inline(hint) => {
                        inline_by_decl.insert(id, hint);
                    }
                    crate::syntax::CodegenHintKind::Cold => {
                        cold_by_decl.insert(id);
                    }
                }
            }
        }
    }
    // A20: the effect attributes of each function declaration.
    let mut asserts_by_decl: BTreeMap<usize, Asserts> = BTreeMap::new();
    for module in modules {
        for attribute in &module.program.effect_attributes {
            if let Some(id) = function_declarations.iter().position(|(owner, function)| {
                owner == module.name && function.name.text == attribute.function.text
            }) {
                asserts_by_decl
                    .entry(id)
                    .or_default()
                    .insert(attribute.kind);
            }
        }
    }
    let declared_attributes: Vec<effects::DeclaredAttribute> =
        modules
            .iter()
            .flat_map(|module| {
                module.program.effect_attributes.iter().map(|attribute| {
                    effects::DeclaredAttribute {
                        module: module.name.to_owned(),
                        function: attribute.function.text.clone(),
                        kind: attribute.kind,
                        span: attribute.span,
                        constant: module.program.functions.iter().any(|function| {
                            function.name.text == attribute.function.text && function.constant
                        }),
                    }
                })
            })
            .collect();
    // The names that a const initializer may apply: `const def`s, and union cases to build the
    // arguments of a call (D11).
    let const_names: BTreeSet<String> = modules
        .iter()
        .flat_map(|module| {
            let functions = module
                .program
                .functions
                .iter()
                .filter(|function| function.constant)
                .map(|function| function.name.text.clone());
            let cases = module
                .program
                .unions
                .iter()
                .flat_map(|union| &union.cases)
                .map(|case| case.name.text.clone());
            functions.chain(cases)
        })
        .collect();
    let mut const_by_id: BTreeMap<usize, (String, ConstDecl)> = BTreeMap::new();
    for module in modules {
        for constant in &module.program.constants {
            constants::validate(&constant.value, &const_names)?;
            let const_id = function_declarations.len();
            if let (TypeExprKind::Named(ty), ExprKind::Integer(value, suffix)) =
                (&constant.ty.kind, &constant.value.kind)
                && ty == "i64"
                && suffix.as_deref().is_none_or(|suffix| suffix == "i64")
                && let Ok(v) = i64::try_from(*value)
            {
                names
                    .const_scalars
                    .insert(const_id, const_type_expr::ConstScalarValue::I64(v));
            } else if let (TypeExprKind::Named(ty), ExprKind::Bool(b)) =
                (&constant.ty.kind, &constant.value.kind)
                && ty == "bool"
            {
                names
                    .const_scalars
                    .insert(const_id, const_type_expr::ConstScalarValue::Bool(*b));
            }
            const_by_id.insert(const_id, (module.name.to_owned(), constant.clone()));
            names.constants.insert(const_id);
            names.constant_names.insert(
                format!("{}.{}", module.name, constant.name.text),
                NameInfo {
                    id: function_declarations.len(),
                    name: format!("{}.{}", module.name, constant.name.text),
                    module: module.name.to_owned(),
                    visibility: constant.visibility,
                },
            );
            let mut name = constant.name.clone();
            name.provenance = Provenance::Generated;
            function_declarations.push((
                module.name.to_owned(),
                FunctionDecl {
                    doc: None,
                    name,
                    type_parameters: Vec::new(),
                    regions: Vec::new(),
                    recursion: None,
                    visibility: constant.visibility,
                    exported: false,
                    constant: false,
                    pure: false,
                    parameters: Vec::new(),
                    result: constant.ty.clone(),
                    constraints: Vec::new(),
                    body: constant.value.clone(),
                    contracts: Vec::new(),
                },
            ));
        }
    }
    let mut external_functions = BTreeMap::new();
    let mut trusted_by_id: BTreeMap<usize, u8> = BTreeMap::new();
    let mut counts_by_id: BTreeMap<usize, Vec<CountAttribute>> = BTreeMap::new();
    // M01: the span of the `@returns_*` attribute of an extern function, by function id.
    let mut ownership_by_id: BTreeMap<usize, Span> = BTreeMap::new();
    let mut link_libraries: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut link_frameworks: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut weak_symbols: BTreeSet<String> = BTreeSet::new();
    let mut external_symbols = BTreeSet::new();
    for module in modules {
        for external in &module.program.externs {
            for ty in external.parameters.iter().chain([&external.result]) {
                regions::reject_local(ty)?;
            }
            let mut import = if let Some(access) = external.data {
                let link = external
                    .link
                    .as_ref()
                    .expect("data symbol parsed with link name");
                if let Some(error) = crate::abi::link_name_error(link) {
                    return Err(error);
                }
                HostImport {
                    native_symbol: String::new(),
                    wasm_module: String::new(),
                    wasm_name: String::new(),
                    explicit: false,
                    callbacks: false,
                    counts: Vec::new(),
                    view: None,
                    data: Some(DataSymbol {
                        name: external.name.text.clone(),
                        symbol: link.symbol.clone(),
                        access,
                    }),
                    library: None,
                    framework: None,
                    weak: false,
                    last_error: false,
                    returns_retained: false,
                    objc: None,
                    objc_boundary: false,
                    com: None,
                    com_out: None,
                }
            } else if external.view {
                HostImport {
                    native_symbol: String::new(),
                    wasm_module: String::new(),
                    wasm_name: String::new(),
                    explicit: false,
                    callbacks: false,
                    counts: Vec::new(),
                    view: Some(crate::syntax::ViewDirection::Read),
                    data: None,
                    library: None,
                    framework: None,
                    weak: false,
                    last_error: false,
                    returns_retained: false,
                    objc: None,
                    objc_boundary: false,
                    com: None,
                    com_out: None,
                }
            } else if let Some(link) = &external.link {
                if let Some(error) = crate::abi::link_name_error(link) {
                    return Err(error);
                }
                HostImport {
                    native_symbol: link.symbol.clone(),
                    wasm_module: link
                        .module
                        .as_ref()
                        .map_or_else(|| "tsuzuri".to_owned(), |(module, _)| module.clone()),
                    wasm_name: link.symbol.clone(),
                    explicit: true,
                    callbacks: false,
                    counts: Vec::new(),
                    view: None,
                    data: None,
                    library: None,
                    framework: None,
                    weak: false,
                    last_error: false,
                    returns_retained: false,
                    objc: None,
                    objc_boundary: false,
                    com: None,
                    com_out: None,
                }
            } else {
                let native_symbol = format!(
                    "tsuzuri_host_{}_{}",
                    module.name.replace('.', "_"),
                    external.name.text
                );
                if !external_symbols.insert(native_symbol.clone()) {
                    return Err(duplicate(&external.name));
                }
                HostImport {
                    native_symbol,
                    wasm_module: "tsuzuri".to_owned(),
                    wasm_name: format!("{}.{}", module.name, external.name.text),
                    explicit: false,
                    callbacks: false,
                    counts: Vec::new(),
                    view: None,
                    data: None,
                    library: None,
                    framework: None,
                    weak: false,
                    last_error: false,
                    returns_retained: false,
                    objc: None,
                    objc_boundary: false,
                    com: None,
                    com_out: None,
                }
            };
            if !external.constraints.is_empty() || !external.regions.is_empty() {
                return Err(Diagnostic::of(
                    DiagnosticKind::ExternDeclarationConstraints,
                    "extern declarations cannot have constraints or named regions",
                    external.name.span,
                ));
            }
            if let Some(weak_attr) = module.program.weaks.iter().find(|attr| {
                attr.target.text == external.name.text
                    && attr.target.span.start == external.name.span.start
            }) {
                let Some(sym) = import.explicit_c_symbol().map(str::to_owned) else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::WeakNeedsSymbol,
                        "'@weak' needs an explicit symbol; write extern \"symbol\" def, because the generated tsuzuri_host_ symbols belong to the host",
                        weak_attr.span,
                    ));
                };
                weak_symbols.insert(sym);
                import.weak = true;
            }
            if module.program.last_error.iter().any(|attr| {
                attr.target.text == external.name.text
                    && attr.target.span.start == external.name.span.start
            }) {
                import.last_error = true;
            }
            if let Some(link_attr) = module.program.links.iter().find(|attr| {
                attr.target.text == external.name.text
                    && attr.target.span.start == external.name.span.start
            }) {
                let Some(sym) = import.explicit_c_symbol().map(str::to_owned) else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::LinkNeedsSymbol,
                        "'@link' needs an explicit symbol; write extern \"symbol\" def, because the generated tsuzuri_host_ symbols belong to the host",
                        link_attr.span,
                    ));
                };
                if let Some(error) = link_name_error(link_attr) {
                    return Err(error);
                }
                match link_attr.kind {
                    crate::syntax::LinkKind::Library => {
                        link_libraries
                            .entry(sym)
                            .or_default()
                            .insert(link_attr.library.clone());
                        import.library = Some(link_attr.library.clone());
                    }
                    crate::syntax::LinkKind::Framework => {
                        link_frameworks
                            .entry(sym)
                            .or_default()
                            .insert(link_attr.library.clone());
                        import.framework = Some(link_attr.library.clone());
                    }
                }
            }
            // M01: `@returns_retained`; `@returns_not_retained` states the default. Whether the
            // result is an object is checked with the resolved signature.
            let ownership_attribute = module.program.returns_retained.iter().find(|attr| {
                attr.target.text == external.name.text
                    && attr.target.span.start == external.name.span.start
            });
            if let Some(attribute) = ownership_attribute {
                import.returns_retained = attribute.retained;
                ownership_by_id.insert(function_declarations.len(), attribute.span);
            }
            // E15: the `@trusted` mark of this declaration. An extern type may share the name, so
            // the mark is matched by the position of the declared name.
            if let Some(mark) = module.program.trusted.iter().find(|mark| {
                mark.target.text == external.name.text
                    && mark.target.span.start == external.name.span.start
            }) {
                trusted_by_id.insert(function_declarations.len(), mark.properties);
            }
            let raw_counts: Vec<CountAttribute> = module
                .program
                .extern_counts
                .iter()
                .filter(|attr| {
                    attr.target.text == external.name.text
                        && attr.target.span.start == external.name.span.start
                })
                .cloned()
                .collect();
            if !raw_counts.is_empty() {
                counts_by_id.insert(function_declarations.len(), raw_counts);
            }
            external_functions.insert(function_declarations.len(), import);
            function_declarations.push((
                module.name.to_owned(),
                FunctionDecl {
                    doc: None,
                    name: external.name.clone(),
                    type_parameters: Vec::new(),
                    regions: Vec::new(),
                    recursion: None,
                    visibility: external.visibility,
                    exported: false,
                    constant: false,
                    pure: false,
                    parameters: external
                        .parameters
                        .iter()
                        .enumerate()
                        .map(|(index, ty)| Parameter {
                            name: Ident {
                                text: format!("$host_arg{index}"),
                                span: ty.span,
                                provenance: Provenance::Generated,
                            },
                            mutable: false,
                            ty: ty.clone(),
                            json: None,
                            bits: None,
                        })
                        .collect(),
                    result: external.result.clone(),
                    constraints: Vec::new(),
                    body: Expr {
                        kind: ExprKind::Unit,
                        span: external.name.span,
                        depth: 1,
                    },
                    contracts: Vec::new(),
                },
            ));
        }
    }
    let mut tests = Vec::new();
    let mut test_functions = BTreeMap::new();
    for module in modules {
        for test in &module.program.tests {
            if module.origin == ModuleOrigin::Std {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::StdDeclaresTest,
                    "embedded standard-library sources cannot declare tests",
                    test.name_span,
                ));
                continue;
            }
            let index = tests.len();
            let function = function_declarations.len();
            test_functions.insert(function, index);
            tests.push(CheckedTest {
                module: namespace_display(module.name),
                name: test.name.clone(),
                index,
                function,
                span: test.name_span,
            });
            function_declarations.push((
                module.name.into(),
                FunctionDecl {
                    doc: None,
                    name: Ident {
                        text: format!("$test.{index}"),
                        span: test.name_span,
                        provenance: Provenance::Generated,
                    },
                    type_parameters: Vec::new(),
                    regions: Vec::new(),
                    recursion: None,
                    visibility: Visibility::Private,
                    exported: false,
                    constant: false,
                    pure: false,
                    parameters: Vec::new(),
                    result: TypeExpr {
                        kind: TypeExprKind::Named("unit".into()),
                        span: test.body.span,
                    },
                    constraints: Vec::new(),
                    body: test.body.clone(),
                    contracts: Vec::new(),
                },
            ));
        }
    }
    let mut benches = Vec::new();
    let mut bench_functions = BTreeMap::new();
    for module in modules {
        for bench in &module.program.benches {
            if module.origin == ModuleOrigin::Std {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::StdDeclaresTest,
                    "embedded standard-library sources cannot declare benchmarks",
                    bench.name_span,
                ));
                continue;
            }
            let index = benches.len();
            let function = function_declarations.len();
            bench_functions.insert(function, index);
            benches.push(CheckedBench {
                module: namespace_display(module.name),
                name: bench.name.clone(),
                index,
                function,
                span: bench.name_span,
            });
            function_declarations.push((module.name.into(), bench_function(bench, index)));
        }
    }
    for (id, (module, record)) in record_declarations.iter().enumerate() {
        if diagnostics.is_full() {
            break;
        }
        let qualified = format!("{module}.{}", record.name.text);
        let info = NameInfo {
            id,
            name: qualified.clone(),
            module: (*module).to_owned(),
            visibility: record.visibility,
        };
        if reserved_type_name(&record.name.text)
            || names.records.insert(qualified.clone(), info).is_some()
        {
            let first = record_declarations[..id]
                .iter()
                .filter(|_| !reserved_type_name(&record.name.text))
                .find(|(other_module, other)| {
                    other_module == module && other.name.text == record.name.text
                })
                .map(|(_, other)| other.name.span);
            diagnostics.push(names.duplicate_with(&record.name, first));
            continue;
        }
        names.decl_spans.insert(qualified.clone(), record.name.span);
        names.record_names.push(qualified.clone());
        names
            .record_aliases
            .entry(record.name.text.clone())
            .or_default()
            .push(qualified);
        names.record_arities.push(record.parameters.len());
        names.record_lengths.push(
            record
                .parameters
                .iter()
                .map(|parameter| parameter.text.starts_with('#'))
                .collect(),
        );
    }
    let soa_registrations = soa::register_soa_names(&record_declarations, &mut names, diagnostics);
    let newtype_registrations = newtype::register_newtype_names(modules, &mut names, diagnostics);
    for module in modules {
        for handle in &module.program.extern_types {
            if diagnostics.is_full() {
                break;
            }
            let qualified = format!("{}.{}", module.name, handle.name.text);
            let info = NameInfo {
                id: names.handles.len(),
                name: qualified.clone(),
                module: module.name.to_owned(),
                visibility: handle.visibility,
            };
            if reserved_type_name(&handle.name.text)
                || names.records.contains_key(&qualified)
                || names.handles.insert(qualified.clone(), info).is_some()
            {
                diagnostics.push(names.duplicate_decl(&qualified, &handle.name));
                continue;
            }
            names.decl_spans.insert(qualified.clone(), handle.name.span);
            names.handle_kinds.push(handle.kind);
            names
                .handle_aliases
                .entry(handle.name.text.clone())
                .or_default()
                .push(qualified);
        }
    }
    // M01: an `extern class` is a handle type too. The classes come after every `extern type`, so
    // a program without them keeps every handle id.
    for module in modules {
        for class in &module.program.extern_classes {
            if diagnostics.is_full() {
                break;
            }
            let qualified = format!("{}.{}", module.name, class.name.text);
            let info = NameInfo {
                id: names.handles.len(),
                name: qualified.clone(),
                module: module.name.to_owned(),
                visibility: class.visibility,
            };
            if reserved_type_name(&class.name.text)
                || names.records.contains_key(&qualified)
                || names.handles.insert(qualified.clone(), info).is_some()
            {
                diagnostics.push(names.duplicate_decl(&qualified, &class.name));
                continue;
            }
            names.decl_spans.insert(qualified.clone(), class.name.span);
            names.handle_kinds.push(if class.sync.is_some() {
                HandleKind::ObjcSync
            } else if class.main.is_some() {
                HandleKind::ObjcMain
            } else {
                HandleKind::ObjcLocal
            });
            names
                .handle_aliases
                .entry(class.name.text.clone())
                .or_default()
                .push(qualified);
        }
        for protocol in &module.program.extern_protocols {
            if diagnostics.is_full() {
                break;
            }
            let qualified = format!("{}.{}", module.name, protocol.name.text);
            let info = NameInfo {
                id: names.handles.len(),
                name: qualified.clone(),
                module: module.name.to_owned(),
                visibility: protocol.visibility,
            };
            if reserved_type_name(&protocol.name.text)
                || names.records.contains_key(&qualified)
                || names.handles.insert(qualified.clone(), info).is_some()
            {
                diagnostics.push(names.duplicate_decl(&qualified, &protocol.name));
                continue;
            }
            names
                .decl_spans
                .insert(qualified.clone(), protocol.name.span);
            names.handle_kinds.push(HandleKind::ObjcLocal);
            names
                .handle_aliases
                .entry(protocol.name.text.clone())
                .or_default()
                .push(qualified);
        }
        for iface in &module.program.extern_interfaces {
            if diagnostics.is_full() {
                break;
            }
            let qualified = format!("{}.{}", module.name, iface.name.text);
            let info = NameInfo {
                id: names.handles.len(),
                name: qualified.clone(),
                module: module.name.to_owned(),
                visibility: iface.visibility,
            };
            if reserved_type_name(&iface.name.text)
                || names.records.contains_key(&qualified)
                || names.handles.insert(qualified.clone(), info).is_some()
            {
                diagnostics.push(names.duplicate_decl(&qualified, &iface.name));
                continue;
            }
            names.decl_spans.insert(qualified.clone(), iface.name.span);
            names.handle_kinds.push(HandleKind::Interface);
            names
                .handle_aliases
                .entry(iface.name.text.clone())
                .or_default()
                .push(qualified);
        }
    }
    // M01, W25: the types of the built-in modules `ObjC` and `Com`, after every declared handle.
    // They are written with the module name and have no unqualified alias.
    for (module_name, name, kind) in [
        ("ObjC", crate::syntax::OBJC_OBJECT, HandleKind::ObjcLocal),
        ("ObjC", crate::syntax::OBJC_CLASS, HandleKind::Copy),
        ("ObjC", crate::syntax::OBJC_SEL, HandleKind::Copy),
        // M05 D4: the object that a boundary caught; any thread may read and release it.
        ("ObjC", crate::syntax::OBJC_EXCEPTION, HandleKind::ObjcSync),
        ("Com", crate::syntax::COM_IUNKNOWN, HandleKind::Interface),
    ] {
        let info = NameInfo {
            id: names.handles.len(),
            name: name.to_owned(),
            module: module_name.to_owned(),
            visibility: Visibility::Public,
        };
        names.handles.insert(name.to_owned(), info);
        names.handle_kinds.push(kind);
    }
    names.flush_renamed(diagnostics).check()?;
    // The generic declarations behind anonymous unions (A24), after every other union, only when
    // some module writes the syntax: a program without it keeps every id and output.
    let anonymous_declarations = if modules
        .iter()
        .any(|module| module.program.uses_anonymous_unions)
    {
        names
            .modules
            .insert(anonymous_union::MODULE.to_owned(), ModuleOrigin::Std);
        anonymous_union::declarations()
    } else {
        Vec::new()
    };
    let union_declarations: Vec<_> = modules
        .iter()
        .flat_map(|module| {
            module
                .program
                .unions
                .iter()
                .map(|union| (module.name, union))
        })
        .chain(
            anonymous_declarations
                .iter()
                .map(|union| (anonymous_union::MODULE, union)),
        )
        .collect();
    collect_unions(&union_declarations, &mut names, diagnostics)?;
    let first_anonymous = union_declarations.len() - anonymous_declarations.len();
    names.anonymous_unions = (first_anonymous..union_declarations.len()).collect();
    // Classes, records, and unions share one type namespace, so `Name<'a>` always has one meaning.
    names.classes.extend(
        polymorph::BUILTIN_CLASSES
            .iter()
            .map(|name| (*name).to_owned()),
    );
    for module in modules {
        for class in &module.program.classes {
            let qualified = format!("{}.{}", module.name, class.name.text);
            if names.records.contains_key(&qualified)
                || names.unions.contains_key(&qualified)
                || names.handles.contains_key(&qualified)
                || names.classes.contains(&qualified)
                || polymorph::BUILTIN_CLASSES.contains(&class.name.text.as_str())
                || matches!(
                    class.name.text.as_str(),
                    "_" | "Array" | "Vec" | "FnPtr" | "Rc" | "Arc"
                )
            {
                diagnostics.push(names.duplicate_decl(&qualified, &class.name));
                continue;
            }
            names.decl_spans.insert(qualified.clone(), class.name.span);
            names.classes.insert(qualified.clone());
            names
                .class_aliases
                .entry(class.name.text.clone())
                .or_default()
                .push(qualified);
        }
    }
    names.flush_renamed(diagnostics).check()?;
    for module in modules {
        for alias in &module.program.type_aliases {
            if diagnostics.is_full() {
                break;
            }
            if alias.newtype.is_some() {
                continue;
            }
            let qualified = format!("{}.{}", module.name, alias.name.text);
            if reserved_type_name(&alias.name.text)
                || names.records.contains_key(&qualified)
                || names.unions.contains_key(&qualified)
                || names.handles.contains_key(&qualified)
                || names.cases.contains_key(&qualified)
                || names.classes.contains(&qualified)
                || names.type_aliases.contains_key(&qualified)
            {
                diagnostics.push(names.duplicate_decl(&qualified, &alias.name));
                continue;
            }
            names.decl_spans.insert(qualified.clone(), alias.name.span);
            if !starts_uppercase(&alias.name.text) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::TypeNameCase,
                    "a type alias name must start with an uppercase ASCII letter",
                    alias.name.span,
                ));
                continue;
            }
            names.type_aliases.insert(
                qualified.clone(),
                (
                    NameInfo {
                        id: names.type_aliases.len(),
                        name: qualified.clone(),
                        module: module.name.to_owned(),
                        visibility: alias.visibility,
                    },
                    alias.clone(),
                ),
            );
            names
                .type_alias_names
                .entry(alias.name.text.clone())
                .or_default()
                .push(qualified);
        }
    }
    names.flush_renamed(diagnostics).check()?;
    const_type_expr::pre_evaluate_type_constants(
        modules,
        &function_declarations,
        &const_by_id,
        &mut names,
    )?;
    for (info, alias) in names.type_aliases.values() {
        if diagnostics.is_full() {
            break;
        }
        let checked = (|| {
            let parameters =
                declared_parameters("type alias", &alias.name.text, &alias.parameters)?;
            let ty = resolve_type(&alias.target, &info.module, &names)?;
            polymorph::bounded_type(&ty, alias.target.span)?;
            let mut used = polymorph::variables(&ty);
            newtype::collect_refined_const_params(&alias.target, &alias.parameters, &mut used);
            if let Some(variable) = used.iter().find(|variable| !parameters.contains(variable)) {
                if let Some(length) = variable.strip_prefix('#') {
                    return Err(undeclared_length(
                        "type alias",
                        &alias.name.text,
                        length,
                        alias.target.span,
                    ));
                }
                return Err(Diagnostic::of(
                    DiagnosticKind::UndeclaredTypeVariable,
                    format!(
                        "type variable '{variable} is not declared by type alias '{}'; add it to the alias parameters",
                        alias.name.text
                    ),
                    alias.target.span,
                ));
            }
            if let Some(parameter) = alias
                .parameters
                .iter()
                .find(|parameter| !used.contains(&parameter.text))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::UnusedTypeParameter,
                    format!(
                        "{} is not used by the alias target; remove it or use it in the target",
                        parameter_name(&parameter.text)
                    ),
                    parameter.span,
                ));
            }
            if alias.visibility == Visibility::Public {
                validate_public_type(
                    &alias.target,
                    &info.module,
                    ("type alias", &names.type_spelling(&info.name)),
                    &names,
                )?;
            }
            Ok(())
        })();
        if let Err(error) = checked {
            diagnostics.push(error);
        }
    }
    names.flush_renamed(diagnostics).check()?;
    // GB48: finish parameter-count binding for definitions whose trailing parameters were
    // deferred behind a type-alias result in `Parser::define`.
    for (module, function) in &mut function_declarations {
        if diagnostics.is_full() {
            break;
        }
        if function.pure
            || function.constant
            || !matches!(&function.body.kind, ExprKind::Lambda(..))
        {
            continue;
        }
        let Ok(expanded) = expand_type_aliases(&function.result, module, &names) else {
            continue;
        };
        let alias_span = function.result.span;
        let original_body = std::mem::replace(
            &mut function.body,
            Expr {
                kind: ExprKind::Unit,
                span: Span::default(),
                depth: 0,
            },
        );
        let ExprKind::Lambda(mut remaining_extra, inner_body) = original_body.kind else {
            unreachable!("checked above")
        };
        let mut moved = Vec::new();
        let mut cur_ty = expanded;
        let mut stopped_on_pure = false;
        while !remaining_extra.is_empty() {
            match cur_ty.kind {
                TypeExprKind::Function(mut fn_params, ret) => {
                    let take = remaining_extra.len().min(fn_params.len());
                    let taken_names: Vec<_> = remaining_extra.drain(..take).collect();
                    let taken_types: Vec<_> = fn_params.drain(..take).collect();
                    for ((name, mutable), mut ty) in taken_names.into_iter().zip(taken_types) {
                        ty.span = alias_span;
                        moved.push(Parameter {
                            name,
                            mutable,
                            ty,
                            json: None,
                            bits: None,
                        });
                    }
                    cur_ty = if fn_params.is_empty() {
                        *ret
                    } else {
                        TypeExpr {
                            kind: TypeExprKind::Function(fn_params, ret),
                            span: alias_span,
                        }
                    };
                }
                TypeExprKind::Pure(_) => {
                    stopped_on_pure = true;
                    break;
                }
                _ => break,
            }
        }
        if stopped_on_pure {
            let mut moved_all = moved;
            if !moved_all.is_empty() {
                function.parameters.append(&mut moved_all);
                cur_ty.span = alias_span;
                function.result = cur_ty;
            }
            if let Some(first) = function.contracts.first()
                && let Some((first_param, _)) = remaining_extra.first()
                && first.span.start >= first_param.span.start
            {
                diagnostics.push(
                    Diagnostic::of(
                        DiagnosticKind::ContractMisplaced,
                        "a contract line must start the function's own body, not a lambda that the function returns: it would run when the function is called",
                        first.span,
                    )
                    .with_help(
                        "bind the lambda's parameters in the function's call stage, or remove the line",
                    ),
                );
            }
            function.body = Expr {
                kind: ExprKind::Lambda(remaining_extra, inner_body),
                span: original_body.span,
                depth: original_body.depth,
            };
        } else if !remaining_extra.is_empty() {
            let expected_count = function.parameters.len() + moved.len();
            let actual_count = expected_count + remaining_extra.len();
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::DefinitionParameterCountMismatch,
                format!(
                    "signature expects {expected_count} parameters, definition has {actual_count}"
                ),
                function.name.span,
            ));
            function.body = Expr {
                kind: ExprKind::Lambda(remaining_extra, inner_body),
                span: original_body.span,
                depth: original_body.depth,
            };
        } else {
            function.parameters.extend(moved);
            cur_ty.span = alias_span;
            function.result = cur_ty;
            function.body = *inner_body;
        }
    }
    resolve_objc_classes(modules, &mut names, diagnostics);
    // M24: `@link` before an `extern class` asks for its library or framework when the class
    // object's symbol reaches the IR, as W17 and M20 do for an extern symbol.
    for info in names.objc.classes.values() {
        let symbol = crate::llvm::objc_class_symbol(&info.runtime_name);
        if let Some(library) = &info.library {
            link_libraries
                .entry(symbol.clone())
                .or_default()
                .insert(library.clone());
        }
        if let Some(framework) = &info.framework {
            link_frameworks
                .entry(symbol)
                .or_default()
                .insert(framework.clone());
        }
    }
    resolve_com_interfaces(modules, &mut names, diagnostics);
    register_com_methods_names(names.record_names.len(), &mut names);
    names.flush_renamed(diagnostics).check()?;
    let mut c_layout_by_name: BTreeMap<String, crate::syntax::CLayout> = BTreeMap::new();
    for module in modules {
        for attr in &module.program.c_layouts {
            c_layout_by_name.insert(
                format!("{}.{}", module.name, attr.target.text),
                crate::syntax::CLayout { pack: attr.pack },
            );
        }
    }
    let mut records = Vec::new();
    for (module, record) in &record_declarations {
        if diagnostics.is_full() {
            break;
        }
        let checked = (|| {
            let qualified = format!("{module}.{}", record.name.text);
            if let Some((_, packed_span)) = record.packed {
                if c_layout_by_name.contains_key(&qualified) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "a record cannot combine '@packed' and '@c_layout'; choose one layout",
                        packed_span,
                    ));
                }
                if !record.parameters.is_empty() || !record.regions.is_empty() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        format!(
                            "'@packed' record '{}' cannot declare type parameters or regions; remove them to give it a fixed integer layout",
                            record.name.text
                        ),
                        packed_span,
                    ));
                }
            }
            if let Some(soa_span) = record.soa {
                if c_layout_by_name.contains_key(&qualified) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "a record cannot combine '@soa' and '@c_layout'; choose one layout",
                        soa_span,
                    ));
                }
                if record.fields.is_empty() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        format!(
                            "'@soa' record '{}' must declare at least one field",
                            record.name.text
                        ),
                        soa_span,
                    ));
                }
                if !record.regions.is_empty() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        format!(
                            "'@soa' record '{}' cannot declare region parameters; 'Vec' columns cannot hold region-borrowed references",
                            record.name.text
                        ),
                        record.regions[0].span,
                    ));
                }
            }
            // Opaque std records may carry phantom type parameters, as `Arena.Handle<'a>` does (C10).
            let opaque = names.origin(module) == ModuleOrigin::Std
                && crate::stdlib::opaque_record(&qualified);
            let parameters = declared_parameters("record", &record.name.text, &record.parameters)?;
            let regions::RecordRegions {
                count: region_count,
                fields: field_regions,
                targets: field_targets,
            } = regions::field_regions(record)?;
            let mut used = BTreeSet::new();
            let mut field_names = BTreeSet::new();
            let mut fields = Vec::new();
            let mut field_refinements = Vec::new();
            for field in &record.fields {
                if !field_names.insert(&field.name.text) || field.name.text == "_" {
                    // The earlier fields only; `_` is reserved and has no first definition.
                    let first = record
                        .fields
                        .iter()
                        .take_while(|other| other.name.span != field.name.span)
                        .filter(|_| field.name.text != "_")
                        .find(|other| other.name.text == field.name.text);
                    return Err(duplicate_of(
                        &field.name,
                        first.map(|other| other.name.span),
                    ));
                }
                if record.packed.is_none()
                    && let Some((_, bits_span)) = field.bits
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedToken,
                        "'@bits' applies only to fields of a '@packed' record",
                        bits_span,
                    ));
                }
                let ty = match (record.packed, &field.ty.kind) {
                    (Some((backing, _)), TypeExprKind::Length(_)) => {
                        Type::Integer(backing.bits(), false)
                    }
                    _ => {
                        reject_field_constraints(&field.ty, module, &names, "record")?;
                        let ty = resolve_type(&field.ty, module, &names)?;
                        if record.visibility == Visibility::Public && !opaque {
                            validate_public_type(
                                &field.ty,
                                module,
                                ("record", &qualified),
                                &names,
                            )?;
                        }
                        ty
                    }
                };
                polymorph::bounded_type(&ty, field.ty.span)?;
                for variable in polymorph::variables(&ty) {
                    if !parameters.contains(&variable) {
                        if let Some(length) = variable.strip_prefix('#') {
                            return Err(undeclared_length(
                                "record",
                                &record.name.text,
                                length,
                                field.ty.span,
                            ));
                        }
                        return Err(Diagnostic::of(
                            DiagnosticKind::UndeclaredTypeVariable,
                            format!(
                                "type variable '{variable} is not declared by record '{}'; add it in angle brackets after the record name, as in 'record {}<'{variable}> {{ ... }}'",
                                record.name.text, record.name.text
                            ),
                            field.ty.span,
                        ));
                    }
                    used.insert(variable);
                }
                if field.mutable && record.packed.is_none() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MutableRecordField,
                        "record fields are immutable; use an owned update instead of a mutable field",
                        field.name.span,
                    ));
                }
                if record.packed.is_none()
                    && newtype::type_expr_contains_refinement(&field.ty, module, &names)
                {
                    newtype::collect_refined_const_params(&field.ty, &record.parameters, &mut used);
                    let rec_const_params = newtype::const_params_from_idents(&record.parameters);
                    let shape = newtype::extract_refinement_shape(
                        &field.ty,
                        &ty,
                        module,
                        &names,
                        &rec_const_params,
                    )?;
                    if !shape.is_none() {
                        field_refinements.push((fields.len(), shape));
                    }
                }
                fields.push((field.name.text.clone(), ty));
            }
            if let Some(parameter) = record
                .parameters
                .iter()
                .find(|parameter| !opaque && !used.contains(&parameter.text))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::UnusedTypeParameter,
                    format!(
                        "{} is not used by any field; remove it or add a field that mentions it",
                        parameter_name(&parameter.text)
                    ),
                    parameter.span,
                ));
            }
            Ok((
                CheckedRecord {
                    c_layout: c_layout_by_name.get(&qualified).copied(),
                    packed: None,
                    has_soa: record.soa.is_some(),
                    soa_for: None,
                    newtype: None,
                    com_methods_for: None,
                    name: qualified,
                    visibility: record.visibility,
                    origin: names.origin(module),
                    parameters,
                    fields,
                    span: record.name.span,
                    user_drop: false,
                    region_count,
                    field_regions,
                    exclusive_regions: 0,
                    region_targets: vec![0; if region_count >= 2 { region_count } else { 0 }],
                    field_targets,
                    size: None,
                    recursive: Default::default(),
                    facts: Default::default(),
                },
                field_refinements,
            ))
        })();
        match checked {
            Ok((record, field_refs)) => {
                let rec_id = records.len();
                records.push(record);
                for (field_idx, shape) in field_refs {
                    names
                        .record_field_refinements
                        .insert((rec_id, field_idx), shape);
                }
            }
            Err(error) => diagnostics.push(error),
        }
    }
    let mut unions = Vec::new();
    for (module, union) in &union_declarations {
        if diagnostics.is_full() {
            break;
        }
        match check_union(module, union, &names) {
            Ok((union, case_refs)) => {
                let uid = unions.len();
                unions.push(union);
                for (case_idx, shape) in case_refs {
                    names.union_case_refinements.insert((uid, case_idx), shape);
                }
            }
            Err(error) => diagnostics.push(error),
        }
    }
    names.flush_renamed(diagnostics).check()?;
    soa::synthesize_soa_records(&soa_registrations, &mut records);
    newtype::synthesize_newtype_records(
        &newtype_registrations,
        &names,
        &mut records,
        &unions,
        diagnostics,
    );
    synthesize_com_methods_records(&mut names, &mut records, &unions);
    build_packed_records(&record_declarations, &mut records, &unions, diagnostics);
    diagnostics.check()?;
    mark_exclusive_regions(&mut records, &mut unions);
    // Generic declarations are measured with their own parameters as opaque
    // leaves, which rejects every recursive layout before any instance exists.
    let mut layouts = Layouts::new(TypeContext {
        records: &records,
        unions: &unions,
    });
    for (id, record) in records.iter().enumerate() {
        let parameters = record
            .parameters
            .iter()
            .cloned()
            .map(Type::Variable)
            .collect();
        if let Err(error) = layouts.size(&Type::Record(id, parameters), 0, record.span) {
            diagnostics.push(error);
            layouts.visiting.clear();
        }
        if diagnostics.is_full() {
            break;
        }
    }
    for (id, union) in unions.iter().enumerate() {
        let parameters = union
            .parameters
            .iter()
            .cloned()
            .map(Type::Variable)
            .collect();
        if let Err(error) = layouts.size(&Type::Union(id, parameters), 0, union.span) {
            diagnostics.push(error);
            layouts.visiting.clear();
        }
        if diagnostics.is_full() {
            break;
        }
    }
    names.flush_renamed(diagnostics).check()?;
    let record_sizes: Vec<_> = (0..records.len())
        .map(|id| {
            layouts
                .sizes
                .get(&Type::Record(id, Box::default()))
                .copied()
        })
        .collect();
    let union_sizes: Vec<_> = (0..unions.len())
        .map(|id| layouts.sizes.get(&Type::Union(id, Box::default())).copied())
        .collect();
    for (record, size) in records.iter_mut().zip(record_sizes) {
        record.size = size;
    }
    for (union, size) in unions.iter_mut().zip(union_sizes) {
        union.size = size;
    }
    let types = TypeContext {
        records: &records,
        unions: &unions,
    };
    for (record, (_, declaration)) in records.iter().zip(&record_declarations) {
        for (index, (_, ty)) in record.fields.iter().enumerate() {
            let span = declaration.fields[index].ty.span;
            if let Err(error) = validate_exclusive_field(record, index, &types, span) {
                diagnostics.push(error);
                continue;
            }
            if let Err(error) = validate_size(ty, &types, record.span) {
                diagnostics.push(error);
            }
        }
        if diagnostics.is_full() {
            break;
        }
    }
    for (union_id, (union, (_, declaration))) in unions.iter().zip(&union_declarations).enumerate()
    {
        for (index, (_, ty)) in union.cases.iter().enumerate() {
            let Some(ty) = ty.as_ref() else {
                continue;
            };
            let span = declaration.cases[index]
                .payload
                .as_ref()
                .map_or(union.span, |payload| payload.span);
            if let Err(error) = validate_exclusive_case(union_id, union, index, &types, span) {
                diagnostics.push(error);
                continue;
            }
            if let Err(error) = validate_size(ty, &types, union.span) {
                diagnostics.push(error);
            }
        }
        if diagnostics.is_full() {
            break;
        }
    }
    names.flush_renamed(diagnostics).check()?;
    soa::validate_soa_records(
        &soa_registrations,
        &record_declarations,
        &records,
        &unions,
        diagnostics,
    );
    diagnostics.check()?;
    let mut export_names = BTreeSet::new();
    // W14: first lowered C signature, canonical signature, mixed flag, WASM module, and first span per explicit symbol.
    let mut explicit_symbols: BTreeMap<
        String,
        (
            crate::abi::CSignature,
            crate::abi::CSignature,
            bool,
            String,
            Span,
        ),
    > = BTreeMap::new();
    // M06: first read type (if any) and first span per C data symbol.
    let mut data_symbols: BTreeMap<String, (Option<(Type, Span)>, Span)> = BTreeMap::new();
    regions::validate_modules(modules, &names, types)?;
    let mut classes = Classes::collect(modules, &names, &types, diagnostics)?;
    classes.instances(
        modules,
        &names,
        &types,
        &mut function_declarations,
        diagnostics,
    )?;
    // M02: one function for each member of an `extern class` or `extern category` that the
    // program may call, after every other declaration so that their ids stay as they are.
    let objc_members = declare_objc_sends(
        &mut names,
        types,
        &mut function_declarations,
        &mut external_functions,
        &mut trusted_by_id,
    );
    let com_methods = declare_com_methods(
        &mut names,
        &mut function_declarations,
        &mut external_functions,
        &mut trusted_by_id,
    );
    for head in classes.drop_heads() {
        match head {
            Type::Record(id, _) => records[*id].user_drop = true,
            Type::Union(id, _) => unions[*id].user_drop = true,
            _ => unreachable!("Drop instances are validated to name records and unions"),
        }
    }
    // `is_copy`, `needs_drop`, and `can_capture` read `user_drop`; drop any facts queried earlier.
    for record in &mut records {
        record.facts.clear();
    }
    for union in &mut unions {
        union.facts.clear();
    }
    let types = TypeContext {
        records: &records,
        unions: &unions,
    };
    soa::declare_soa_methods(
        &soa_registrations,
        &record_declarations,
        &mut names,
        types,
        &mut function_declarations,
        &mut inline_by_decl,
        &mut cold_by_decl,
        &mut asserts_by_decl,
        diagnostics,
    );
    newtype::declare_newtype_methods(
        &newtype_registrations,
        &mut names,
        types,
        &mut function_declarations,
        &mut inline_by_decl,
        &mut asserts_by_decl,
        diagnostics,
    );
    validate_c_layout_records(&record_declarations, &records, &types, diagnostics);
    diagnostics.check()?;
    classes.check_superclasses(&types, diagnostics)?;
    let mut signatures = Vec::new();
    names.declared = vec![DeclaredFunction::default(); function_declarations.len()];
    let mut default_reads = BTreeMap::new();
    for (id, (module, function)) in function_declarations.iter().enumerate() {
        if diagnostics.is_full() {
            break;
        }
        if test_functions.contains_key(&id) || bench_functions.contains_key(&id) {
            continue;
        }
        names.declared[id] = DeclaredFunction {
            name: function.name.text.clone(),
            parameters: function
                .parameters
                .iter()
                .map(|parameter| parameter.ty.span)
                .collect(),
            bool_partial: false,
        };
        let qualified = format!("{module}.{}", function.name.text);
        let module_symbol = names.symbols.intern(module);
        let name_symbol = names.symbols.intern(&function.name.text);
        names.function_ids.insert((module_symbol, name_symbol), id);
        let info = NameInfo {
            id,
            name: qualified.clone(),
            module: module.clone(),
            visibility: function.visibility,
        };
        if function.constant {
            names.const_functions.insert(id);
        }
        if function.pure {
            names.pure_functions.insert(id);
        }
        let opt_in_std =
            names.origin(module) == ModuleOrigin::Std && crate::stdlib::is_opt_in(module);
        if function.name.text == "_"
            || Builtin::ALL.iter().any(|builtin| {
                (!opt_in_std && builtin.name() == function.name.text) || builtin.name() == qualified
            })
            || names.cases.contains_key(&qualified)
            || names.functions.insert(qualified.clone(), info).is_some()
        {
            diagnostics.push(names.duplicate_decl(&qualified, &function.name));
        } else {
            names
                .decl_spans
                .insert(qualified.clone(), function.name.span);
        }
    }
    names.flush_renamed(diagnostics).check()?;
    let entry_module = modules
        .iter()
        .find(|module| {
            module.origin == ModuleOrigin::User
                && module.entry
                && matches!(module.program.source_kind, None | Some(SourceKind::Code))
        })
        .map(|module| module.name);
    for (id, (module, function)) in function_declarations.iter().enumerate() {
        if diagnostics.is_full() {
            names.flush_renamed(diagnostics).check()?;
        }
        let checked = (|| {
            // Instance methods are reached only through class dispatch, so an
            // instance for a private type does not publish that type.
            let public = function.visibility == Visibility::Public
                && !function.name.text.starts_with("$instance.");
            let owner = display_function_name(module, &function.name.text);
            if public {
                for ty in function
                    .parameters
                    .iter()
                    .map(|parameter| &parameter.ty)
                    .chain(std::iter::once(&function.result))
                    .chain(function.constraints.iter().map(|constraint| &constraint.ty))
                {
                    validate_public_type(ty, module, ("function", &owner), &names)?;
                }
            }
            if function.exported && names.origin(module) == ModuleOrigin::Std {
                return Err(Diagnostic::of(
                    DiagnosticKind::StdExportsFunction,
                    "the standard library cannot export functions; std modules add no C/WASM exports",
                    function.name.span,
                ));
            }
            if function.exported && function.name.text.starts_with("$active.") {
                return Err(Diagnostic::of(
                    DiagnosticKind::ExportActiveRecognizer,
                    "active recognizers cannot be exported; expose an ordinary wrapper",
                    function.name.span,
                ));
            }
            if function.exported && !export_names.insert(&function.name.text) {
                return Err(Diagnostic::of(
                    DiagnosticKind::DuplicateExportName,
                    format!(
                        "duplicate export 'tz_{}'; C/WASM export names must be unique across modules",
                        function.name.text
                    ),
                    function.name.span,
                ));
            }
            let declared_params =
                declared_parameters("function", &function.name.text, &function.type_parameters)?;
            let mut parameter_names = BTreeSet::new();
            let mut parameters = Vec::new();
            let mut reads = Vec::new();
            let borrow_defaults = module_editions
                .get(module.as_str())
                .is_some_and(|edition| edition.borrows_parameters())
                && !external_functions.contains_key(&id)
                && !names.const_functions.contains(&id)
                && !function.pure
                && !function.name.text.starts_with("$instance.")
                && !(entry_module == Some(module.as_str()) && function.name.text == "main");
            let kinds = classes.constraint_kinds(&function.constraints, module, &names)?;
            for parameter in &function.parameters {
                if parameter.name.text != "_" && !parameter_names.insert(&parameter.name.text) {
                    let first = function
                        .parameters
                        .iter()
                        .find(|other| other.name.text == parameter.name.text);
                    return Err(duplicate_of(
                        &parameter.name,
                        first.map(|other| other.name.span),
                    ));
                }
                let mutable = matches!(parameter.ty.kind, TypeExprKind::Mut(_));
                if mutable
                    && !function.name.text.starts_with("$instance.")
                    && !module_editions
                        .get(module.as_str())
                        .is_some_and(|edition| edition.borrows_parameters())
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::MutParameterNeedsEdition2027,
                        "'mut T' parameter conventions require edition 2027",
                        parameter.ty.span,
                    ));
                }
                let mut expression = match &parameter.ty.kind {
                    TypeExprKind::Own(inner) | TypeExprKind::Mut(inner) => (**inner).clone(),
                    _ => parameter.ty.clone(),
                };
                const_type_expr::bind_scoped_const_params(&mut expression, &declared_params, false);
                let ty = resolve_type_with_kinds(&expression, module, &names, &kinds)?;
                validate_size(&ty, &types, parameter.ty.span)?;
                let owned = matches!(parameter.ty.kind, TypeExprKind::Own(_));
                if function.pure {
                    pure_rules::check_parameter(parameter, &ty, owned, &types)?;
                }
                let read = (borrow_defaults
                    && !parameter.mutable
                    && !matches!(
                        parameter.ty.kind,
                        TypeExprKind::Own(_) | TypeExprKind::Mut(_)
                    )
                    && !regions::has_regions(&parameter.ty)
                    && read_by_default(&ty, &types))
                    || (function.pure && pure_rules::borrow_parameter(&ty, owned, &types));
                let ty = if read || mutable {
                    Type::Reference(Box::new(ty), mutable)
                } else {
                    ty
                };
                parameters.push(ty);
                reads.push(read || classes.reads_parameter(&function.name.text, reads.len()));
            }
            let mut result_expr = function.result.clone();
            const_type_expr::bind_scoped_const_params(&mut result_expr, &declared_params, false);
            let result = resolve_type_with_kinds(&result_expr, module, &names, &kinds)?;
            validate_size(&result, &types, function.result.span)?;
            let public_type = Type::function(parameters.clone(), result.clone());
            let Type::Function(public_parameters, public_result) = &public_type else {
                unreachable!()
            };
            // M01, W25: an exported function hands no Objective-C or COM interface type to its host.
            if function.exported
                && (public_parameters
                    .iter()
                    .any(|ty| crate::abi::reaches_objc(ty, &types))
                    || crate::abi::reaches_objc(public_result, &types))
            {
                return Err(objc_position(function.name.span));
            }
            if function.exported
                && (public_parameters
                    .iter()
                    .any(|ty| crate::abi::reaches_com(ty, &types))
                    || crate::abi::reaches_com(public_result, &types))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::ComInterfaceInExport,
                    "COM interface types and 'Com.Iid' cannot appear in 'export def' signatures",
                    function.name.span,
                ));
            }
            if function.exported
                && (public_parameters
                    .iter()
                    .any(|ty| crate::abi::reaches_fnptr(ty, &types))
                    || crate::abi::reaches_fnptr(public_result, &types))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::FnptrFromHost,
                    "FnPtr values pass Tsuzuri callbacks to the host and cannot appear in 'export def' signatures",
                    function.name.span,
                ));
            }
            if function.exported {
                for ty in public_parameters
                    .iter()
                    .chain(std::iter::once(public_result.as_ref()))
                {
                    if let Some((outer, fname, inner)) =
                        crate::abi::plain_record_contains_c_layout(ty, &types)
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::CLayoutInPlainRecord,
                            format!(
                                "record '{outer}' has the '@c_layout' record '{inner}' as field '{fname}'; add '@c_layout' to '{outer}' to pass it to the host"
                            ),
                            function.name.span,
                        ));
                    }
                    let viewed = crate::abi::c_view(ty, &types);
                    let rec = match viewed.as_ref() {
                        Type::Reference(inner, _) => inner.as_ref(),
                        other => other,
                    };
                    if crate::abi::c_layout_has_zstring_field(rec, &types) {
                        let rname = rec.display(&types);
                        return Err(Diagnostic::of(
                            DiagnosticKind::CLayoutInputOnly,
                            format!(
                                "'@c_layout' record '{rname}' holds a borrowed ZString, which the host can only read; pass it as an extern argument '{rname}' or 'ref {rname}'"
                            ),
                            function.name.span,
                        ));
                    }
                }
            }
            if function.exported
                && crate::abi::has_invalid_export_maybe(public_parameters, public_result, &types)
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::AbiNullablePayload,
                    "'Maybe' at the C ABI needs an extern type or 'ref' to one (or, as a parameter, 'ref' to a scalar record); None passes a null pointer",
                    function.name.span,
                ));
            }
            if function.exported
                && function
                    .parameters
                    .iter()
                    .zip(public_parameters.iter())
                    .any(|(param, ty)| {
                        newtype::contains_refined_for_ffi(
                            &param.ty,
                            ty,
                            module,
                            &names,
                            types.records,
                        )
                    })
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::RefinedTypeInFfi,
                    "an 'export def' parameter cannot take a refined type or refined '@newtype' directly; accept the underlying type and validate it with 'try_make'",
                    function.name.span,
                ));
            }
            if function.exported
                && function
                    .contracts
                    .iter()
                    .any(|clause| clause.kind == ContractKind::Refines)
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::RefinedTypeInFfi,
                    "an 'export def' function cannot declare static '@refines' preconditions because external callers are not statically checked; validate inputs dynamically or use '@requires'",
                    function.name.span,
                ));
            }
            if function.exported
                && (public_parameters
                    .iter()
                    .any(|ty| !crate::abi::export_parameter(ty, &types))
                    || !crate::abi::export_result(public_result, &types))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::UnsupportedExportSignature,
                    "exports support scalar values, borrowed arrays of i64, f64 or ubyte (on native targets also of i8, i16, i32, i16u, i32u, i64u and f32), string/utf8string inputs, owned buffer results, strided Tensor.View<T> inputs and owned Tensor<T> results (on native targets for numeric, bool and Complex<f32>/Complex<f64> elements), and scalar-only records (scalars, scalar fixed-length arrays, and such records as fields) with distinct C field names; mutable borrows, owned buffer inputs, wide numbers, and other aggregates are not supported",
                    function.name.span,
                ));
            }
            let errors = try_errors(
                function,
                &parameters,
                &result,
                module,
                &names,
                &classes,
                &kinds,
            )?;
            let result = polymorph::substitute(&result, &errors);
            let signature = Signature { parameters, result };
            if entry_module == Some(module.as_str())
                && function.name.text == "main"
                && !names.constants.contains(&id)
                && (!entry_signature(&signature) || !declared_params.is_empty())
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidMainSignature,
                    "the entry point must be 'def main :: unit -> i32' or 'def main :: Array<string> -> i32'; main returns the process exit code",
                    function.name.span,
                ));
            }
            polymorph::bounded_type(&signature.as_type(), function.name.span)?;
            let explicit_parameters = declared_params.len();
            let mut variables = declared_params;
            for v in polymorph::variables(&signature.as_type()) {
                if !variables.contains(&v) {
                    variables.push(v);
                }
            }
            classes.extend_determined_variables(
                &mut variables,
                &function.constraints,
                module,
                &names,
                &kinds,
            )?;
            if function.exported && !variables.is_empty() {
                return Err(Diagnostic::of(
                    DiagnosticKind::UnsupportedExportSignature,
                    "exported functions must have a concrete signature without type or const parameters",
                    function.name.span,
                ));
            }
            if external_functions.contains_key(&id) {
                if !variables.is_empty() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExternSignatureNotConcrete,
                        "extern signatures must be concrete; provide a scalar ABI type",
                        function.name.span,
                    ));
                }
                if external_functions[&id].objc.is_some() {
                    // M05: every function of a member that returns `Result<R, ObjC.Exception>`
                    // is a boundary, a derived class's too.
                    external_functions.get_mut(&id).unwrap().objc_boundary =
                        crate::abi::objc_boundary_payload(&signature.result, &types).is_some();
                    // M02: a member is validated once, on the class or category that declares
                    // it; the function of a derived class repeats the same declaration.
                    if let Some(check) = objc_members.get(&id) {
                        let send = external_functions[&id]
                            .objc
                            .as_deref()
                            .expect("checked above");
                        validate_objc_member(function, &signature, check, send, &types)?;
                    }
                } else if external_functions[&id].com.is_some() {
                    let com_out =
                        crate::abi::com_out_result(&signature.result, &types).map(|(kind, _)| kind);
                    external_functions.get_mut(&id).unwrap().com_out = com_out;
                    if let Some(check) = com_methods.get(&id) {
                        let call = external_functions[&id]
                            .com
                            .as_deref()
                            .expect("checked above")
                            .clone();
                        let validated_counts =
                            validate_com_method(function, &signature, check, &call, &types)?;
                        external_functions.get_mut(&id).unwrap().counts = validated_counts;
                    } else if let Some(call) = external_functions[&id].com.clone() {
                        let method_name = call
                            .display
                            .rsplit('.')
                            .next()
                            .unwrap_or(call.display.as_str());
                        if let Some(slot) = names.com.slot(&call.owner, method_name) {
                            let mut counts: Vec<(usize, CountLength)> = slot
                                .declaration
                                .counts
                                .iter()
                                .filter_map(|&(pos, len, _)| {
                                    let idx = pos as usize;
                                    (idx > 0 && idx < signature.parameters.len())
                                        .then_some((idx, len))
                                })
                                .collect();
                            counts.sort_by_key(|(idx, _)| *idx);
                            external_functions.get_mut(&id).unwrap().counts = counts;
                        }
                    }
                } else if let Some(data) = external_functions[&id].data.clone() {
                    if let Some((_, _, _, _, first_fn_span)) = explicit_symbols.get(&data.symbol) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ConflictingExternDeclaration,
                            format!(
                                "extern symbol '{}' is declared as a data symbol here but as a function in the first declaration",
                                data.symbol
                            ),
                            function.name.span,
                        )
                        .related(
                            RelatedRole::FirstDefinedHere,
                            "first defined here",
                            *first_fn_span,
                        ));
                    }
                    // M01: a data symbol reads an Objective-C object (with a retain) and
                    // nothing else of the Objective-C types.
                    // M05: no data symbol holds an `ObjC.Exception`, which only a boundary makes.
                    let exception = crate::abi::objc_exception(
                        crate::abi::std_maybe_payload(&signature.result, &types)
                            .unwrap_or(&signature.result),
                    );
                    if crate::abi::reaches_objc(&signature.result, &types)
                        && (exception
                            || !(data.access == crate::syntax::DataAccess::Read
                                && crate::abi::objc_object_result(&signature.result, &types)))
                    {
                        return Err(objc_position(function.name.span));
                    }
                    if crate::abi::reaches_com(&signature.result, &types) {
                        return Err(com_position(function.name.span));
                    }
                    let is_weak = external_functions[&id].weak;
                    match data.access {
                        crate::syntax::DataAccess::Read => {
                            let read_ty = if is_weak {
                                let Some(payload) =
                                    crate::abi::std_maybe_payload(&signature.result, &types)
                                else {
                                    return Err(Diagnostic::of(
                                        DiagnosticKind::WeakDataSymbolResult,
                                        format!(
                                            "'@weak' data symbol '{}' must return 'Maybe<T>' because the symbol may be absent at run time",
                                            function.name.text
                                        ),
                                        function.name.span,
                                    ));
                                };
                                payload
                            } else {
                                &signature.result
                            };
                            if signature.parameters != [Type::Unit]
                                || (is_weak
                                    && crate::abi::std_maybe_payload(read_ty, &types).is_some())
                                || !crate::abi::data_symbol_read_type(
                                    read_ty,
                                    &types,
                                    &function.name.text,
                                )
                            {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::DataSymbolSignature,
                                    format!(
                                        "data symbol '{}' reads '{}', which is not a C scalar, a copy extern type, Maybe of one, or a view record; for a C bool read i8u",
                                        function.name.text,
                                        read_ty.display(&types)
                                    ),
                                    function.name.span,
                                ));
                            }
                            let c_var_ty = if is_weak {
                                read_ty.clone()
                            } else {
                                signature.result.clone()
                            };
                            let entry = data_symbols
                                .entry(data.symbol.clone())
                                .or_insert_with(|| (None, function.name.span));
                            if let Some((first_ty, first_read_span)) = &entry.0 {
                                if *first_ty != c_var_ty {
                                    return Err(Diagnostic::of(
                                        DiagnosticKind::ConflictingExternDeclaration,
                                        format!(
                                            "data symbol '{}' is read as '{}' here but '{}' in the first declaration",
                                            data.symbol,
                                            c_var_ty.display(&types),
                                            first_ty.display(&types)
                                        ),
                                        function.name.span,
                                    )
                                    .related(
                                        RelatedRole::FirstDefinedHere,
                                        "first defined here",
                                        *first_read_span,
                                    ));
                                }
                            } else {
                                entry.0 = Some((c_var_ty, function.name.span));
                            }
                        }
                        crate::syntax::DataAccess::Address => {
                            let addr_ty = if is_weak {
                                let Some(payload) =
                                    crate::abi::std_maybe_payload(&signature.result, &types)
                                else {
                                    return Err(Diagnostic::of(
                                        DiagnosticKind::WeakDataSymbolResult,
                                        format!(
                                            "'@weak' data symbol '{}' must return 'Maybe<H>' because the symbol may be absent at run time",
                                            function.name.text
                                        ),
                                        function.name.span,
                                    ));
                                };
                                payload
                            } else {
                                &signature.result
                            };
                            if signature.parameters != [Type::Unit]
                                || !crate::abi::data_symbol_address_type(addr_ty, &types)
                            {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::DataSymbolSignature,
                                    format!(
                                        "data symbol '{}' takes the address of a C variable and must have signature 'unit -> H' where H is a copy extern type or ExternAddr",
                                        function.name.text
                                    ),
                                    function.name.span,
                                ));
                            }
                            data_symbols
                                .entry(data.symbol.clone())
                                .or_insert_with(|| (None, function.name.span));
                        }
                    }
                } else if external_functions[&id].view.is_some() {
                    let (direction, target_record) = match (
                        signature.parameters.as_slice(),
                        &signature.result,
                    ) {
                        ([addr], rec @ Type::Record(..))
                            if crate::abi::extern_addr(addr, &types) =>
                        {
                            (crate::syntax::ViewDirection::Read, rec)
                        }
                        ([addr, Type::Reference(rec, false)], Type::Unit)
                            if crate::abi::extern_addr(addr, &types)
                                && matches!(rec.as_ref(), Type::Record(..)) =>
                        {
                            (crate::syntax::ViewDirection::Write, rec.as_ref())
                        }
                        _ => {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ExternViewSignature,
                                "an extern view is 'ExternAddr -> R' to read or 'ExternAddr -> ref R -> unit' to write, with R a record (convert a raw address with 'ExternAddr.of_i64')",
                                function.name.span,
                            ));
                        }
                    };
                    // M01, M23: an extern view takes no Objective-C type, also not an
                    // `ObjC.Weak` (or a record that holds one), whose drop would free a box
                    // that the view fabricated from memory.
                    if crate::abi::reaches_objc(target_record, &types) {
                        return Err(objc_position(function.name.span));
                    }
                    if crate::abi::reaches_com(target_record, &types) {
                        return Err(com_position(function.name.span));
                    }
                    if let Err(reason) =
                        crate::abi::view_record(target_record, &types, &function.name.text)
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ExternViewRecord,
                            reason,
                            function.name.span,
                        ));
                    }
                    external_functions.get_mut(&id).unwrap().view = Some(direction);
                } else {
                    let is_last_error = external_functions[&id].last_error;
                    // M05: `Result<R, ObjC.Exception>` declares an exception boundary; the C
                    // function returns `R`, which the rules below check.
                    let boundary = crate::abi::objc_boundary_payload(&signature.result, &types);
                    external_functions.get_mut(&id).unwrap().objc_boundary =
                        boundary.is_some() && !is_last_error;
                    let c_result: &Type = if is_last_error {
                        match &signature.result {
                            Type::Tuple(items)
                                if items.len() == 2 && items[1] == Type::Integer(32, false) =>
                            {
                                &items[0]
                            }
                            _ => {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::LastErrorResultShape,
                                    "'@last_error' externs return the C result paired with the error code; declare the result as 'R * i32u', for example 'bool * i32u'",
                                    function.name.span,
                                ));
                            }
                        }
                    } else if let Some(payload) = boundary {
                        payload
                    } else {
                        &signature.result
                    };
                    // M01: the positions of Objective-C types, before the general ABI rules,
                    // which would accept an object as any other handle.
                    match crate::abi::objc_extern_misuse(&signature.parameters, c_result, &types) {
                        Some(crate::abi::ObjcMisuse::OwnedArgument) => {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ObjcOwnedObjectArgument,
                                "an extern function borrows its Objective-C arguments; write the parameter as 'ref C' or 'Maybe<ref C>'",
                                function.name.span,
                            ));
                        }
                        Some(crate::abi::ObjcMisuse::InoutObject) => {
                            return Err(objc_inout_object(function.name.span));
                        }
                        Some(crate::abi::ObjcMisuse::Position) => {
                            return Err(objc_position(function.name.span));
                        }
                        None => {}
                    }
                    let com_out = match crate::abi::com_extern_signature(
                        &signature.parameters,
                        c_result,
                        &types,
                    ) {
                        Ok(kind) => kind,
                        Err(err) => return Err(com_misuse_error(err, function.name.span)),
                    };
                    external_functions.get_mut(&id).unwrap().com_out = com_out;
                    if let Some(span) = ownership_by_id.get(&id)
                        && !crate::abi::objc_object_result(c_result, &types)
                        && !crate::abi::objc_block_result(c_result, &types)
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ObjcReturnsRetainedNotObject,
                            "'@returns_retained' and '@returns_not_retained' say who owns an Objective-C object result; this function returns no extern class value, so remove the attribute",
                            *span,
                        ));
                    }
                    if crate::abi::has_invalid_extern_maybe(&signature.parameters, c_result, &types)
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::AbiNullablePayload,
                            "'Maybe' at the C ABI needs an extern type or 'ref' to one (or, as an extern parameter, 'ref' to a scalar record); None passes a null pointer",
                            function.name.span,
                        ));
                    }
                    for ty in signature.parameters.iter().chain(std::iter::once(c_result)) {
                        if let Some((outer, fname, inner)) =
                            crate::abi::plain_record_contains_c_layout(ty, &types)
                        {
                            return Err(Diagnostic::of(
                                DiagnosticKind::CLayoutInPlainRecord,
                                format!(
                                    "record '{outer}' has the '@c_layout' record '{inner}' as field '{fname}'; add '@c_layout' to '{outer}' to pass it to the host"
                                ),
                                function.name.span,
                            ));
                        }
                    }
                    if crate::abi::reaches_fnptr(c_result, &types)
                        || signature.parameters.iter().any(|ty| match ty {
                            Type::Function(..) => crate::abi::reaches_fnptr(ty, &types),
                            Type::Reference(inner, true) => {
                                crate::abi::reaches_fnptr(inner, &types)
                            }
                            _ => false,
                        })
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::FnptrFromHost,
                            "FnPtr values pass Tsuzuri callbacks to the host and cannot be returned by 'extern' functions or received inside host callbacks or mutable out-parameters",
                            function.name.span,
                        ));
                    }
                    if crate::abi::c_layout_has_zstring_field(c_result, &types)
                    || signature.parameters.iter().any(|ty| {
                        matches!(ty, Type::Reference(inner, true) if crate::abi::c_layout_has_zstring_field(inner, &types))
                    })
                {
                    let bad_rec = if crate::abi::c_layout_has_zstring_field(c_result, &types) {
                        c_result
                    } else {
                        signature
                            .parameters
                            .iter()
                            .find_map(|ty| match ty {
                                Type::Reference(inner, true)
                                    if crate::abi::c_layout_has_zstring_field(inner, &types) =>
                                {
                                    Some(inner.as_ref())
                                }
                                _ => None,
                            })
                            .unwrap()
                    };
                    let rname = bad_rec.display(&types);
                    return Err(Diagnostic::of(
                        DiagnosticKind::CLayoutInputOnly,
                        format!(
                            "'@c_layout' record '{rname}' holds a borrowed ZString, which the host can only read; pass it as an extern argument '{rname}' or 'ref {rname}'"
                        ),
                        function.name.span,
                    ));
                }
                    if signature
                        .parameters
                        .iter()
                        .any(|ty| matches!(ty, Type::FnPtr(_)) && !crate::abi::fnptr(ty, &types))
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::FnptrSignature,
                            "FnPtr requires a C-callable function signature over scalar, unit, and extern handle types; buffers, records, and nested functions are not supported",
                            function.name.span,
                        ));
                    }
                    if signature.parameters.iter().any(|ty| {
                        matches!(ty, Type::Function(..)) && !crate::abi::callback(ty, &types)
                    }) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::UnsupportedExternSignature,
                            "extern callback parameters support functions over scalar, unit and extern handle types; buffers, records and nested functions are not supported",
                            function.name.span,
                        ));
                    }
                    if is_last_error && !crate::abi::extern_result(c_result, &types) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::LastErrorResultShape,
                            "'@last_error' externs return the C result paired with the error code; declare the result as 'R * i32u', for example 'bool * i32u'",
                            function.name.span,
                        ));
                    }
                    if newtype::contains_refined_for_ffi(
                        &function.result,
                        c_result,
                        module,
                        &names,
                        types.records,
                    ) {
                        return Err(Diagnostic::of(
                            DiagnosticKind::RefinedTypeInFfi,
                            "an 'extern def' result cannot return a refined type or refined '@newtype' directly; return the underlying type and validate it with 'try_make'",
                            function.result.span,
                        ));
                    }
                    if signature.parameters.iter().any(|ty| {
                        !crate::abi::extern_parameter(ty, &types)
                            && *ty != Type::Unit
                            && !matches!(ty, Type::Function(..))
                    }) || (com_out.is_none() && !crate::abi::extern_result(c_result, &types))
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::UnsupportedExternSignature,
                            "extern parameters support scalars, unit, extern handles, callbacks, scalar records by value or by shared or mutable borrow, mutable scalars, and shared or mutable buffers of i8, i16, i32, i64, ubyte, i16u, i32u, i64u, f32, f64, Complex<f32> or Complex<f64> (plus string and utf8string inputs); results support scalars, unit, handles, owned buffers and scalar records",
                            function.name.span,
                        ));
                    }
                    if let Some(raw) = counts_by_id.get(&id) {
                        let mut validated: Vec<(usize, CountLength)> = Vec::new();
                        for attr in raw {
                            let pos = attr.position as usize;
                            if pos == 0 || pos > signature.parameters.len() {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::CountPositionOutOfRange,
                                    format!(
                                        "'@count' position {} is out of range for an extern with {} parameter(s); positions are 1-based",
                                        attr.position,
                                        signature.parameters.len()
                                    ),
                                    attr.span,
                                ));
                            }
                            let index = pos - 1;
                            if crate::abi::extern_buffer_parameter(
                                &signature.parameters[index],
                                &types,
                            )
                            .is_none()
                                && crate::abi::c_layout_array_buffer(
                                    &signature.parameters[index],
                                    &types,
                                )
                                .is_none()
                            {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::CountNotBuffer,
                                    format!(
                                        "'@count' parameter {pos} has type '{}', which is not an ABI buffer; '@count' applies only to shared or mutable slice/string buffers",
                                        signature.parameters[index].display(&types)
                                    ),
                                    attr.span,
                                ));
                            }
                            if validated.iter().any(|(seen, _)| *seen == index) {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::CountRepeated,
                                    format!(
                                        "'@count' is specified more than once for parameter {pos}; keep one '@count' per buffer parameter"
                                    ),
                                    attr.span,
                                ));
                            }
                            validated.push((index, attr.length));
                        }
                        validated.sort_by_key(|(index, _)| *index);
                        external_functions.get_mut(&id).unwrap().counts = validated;
                    }
                    let import = &external_functions[&id];
                    if import.explicit {
                        if let Some((_, first_data_span)) = data_symbols.get(&import.native_symbol)
                        {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ConflictingExternDeclaration,
                                format!(
                                    "extern symbol '{}' is declared as a function here but as a data symbol in the first declaration",
                                    import.native_symbol
                                ),
                                function.name.span,
                            )
                            .related(
                                RelatedRole::FirstDefinedHere,
                                "first defined here",
                                *first_data_span,
                            ));
                        }
                        let declared = crate::abi::c_signature(
                            &signature.parameters,
                            c_result,
                            &import.counts,
                            &types,
                        );
                        match explicit_symbols.entry(import.native_symbol.clone()) {
                            std::collections::btree_map::Entry::Vacant(slot) => {
                                slot.insert((
                                    declared.clone(),
                                    declared,
                                    false,
                                    import.wasm_module.clone(),
                                    function.name.span,
                                ));
                            }
                            std::collections::btree_map::Entry::Occupied(mut slot) => {
                                let (first, canonical, mixed, wasm_module, first_span) =
                                    slot.get_mut();
                                if *wasm_module != import.wasm_module {
                                    return Err(Diagnostic::of(
                                        DiagnosticKind::ConflictingExternDeclaration,
                                        format!(
                                            "extern symbol '{}' is declared with different signatures or import modules; declare it once and call it from other modules",
                                            import.native_symbol
                                        ),
                                        function.name.span,
                                    ));
                                }
                                if let Some(reason) = declared.mismatch(first) {
                                    return Err(Diagnostic::of(
                                    DiagnosticKind::ConflictingExternDeclaration,
                                    format!(
                                        "extern symbol '{}' has a different C ABI here: {reason}; declarations of one symbol may differ only in types that pass the same way",
                                        import.native_symbol
                                    ),
                                    function.name.span,
                                )
                                .related(
                                    RelatedRole::FirstDefinedHere,
                                    "first defined here",
                                    *first_span,
                                ));
                                }
                                if canonical.merge_canonical(&declared) || declared != *first {
                                    *mixed = true;
                                }
                            }
                        }
                    }
                }
            }
            if names.constants.contains(&id) && !variables.is_empty() {
                return Err(constants::failure(
                    DiagnosticKind::ConstantTypeNotConcrete,
                    function.result.span,
                    "constant types must be concrete; remove type variables",
                ));
            }
            if names.const_functions.contains(&id) {
                constants::check_signature(function, &signature, &variables, &types)?;
            }
            let mut constraints = Vec::new();
            let mut members = Vec::new();
            for constraint in &function.constraints {
                let ty = classes.constraint_type(constraint, module, &names, &kinds)?;
                if matches!(&ty, Type::Variable(variable) if errors.contains_key(variable)) {
                    // `@'E : Err` on the caught exception's type, which implements Err.
                    continue;
                }
                if polymorph::variables(&ty)
                    .iter()
                    .any(|variable| !variables.contains(variable))
                {
                    let span = constraint
                        .extra_args
                        .iter()
                        .find(|extra| {
                            resolve_type_with_kinds(extra, module, &names, &kinds).is_ok_and(|t| {
                                polymorph::variables(&t)
                                    .iter()
                                    .any(|v| !variables.contains(v))
                            })
                        })
                        .take_if(|_| {
                            resolve_type_with_kinds(&constraint.ty, module, &names, &kinds)
                                .is_ok_and(|t| {
                                    polymorph::variables(&t)
                                        .iter()
                                        .all(|v| variables.contains(v))
                                })
                        })
                        .map_or(constraint.ty.span, |extra| extra.span);
                    return Err(Diagnostic::of(
                        DiagnosticKind::TypeVariableAbsentFromSignature,
                        "constraint mentions a type variable absent from the signature",
                        span,
                    ));
                }
                match &constraint.name {
                    ConstraintName::Class(name) => constraints.push(Constraint {
                        class: classes.resolve(&names, module, name)?,
                        ty,
                        span: name.span,
                    }),
                    ConstraintName::Function(name, annotation) => {
                        let signature = annotation
                            .as_ref()
                            .map(|annotation| {
                                let ty =
                                    resolve_type_with_kinds(annotation, module, &names, &kinds)?;
                                if polymorph::variables(&ty)
                                    .iter()
                                    .any(|variable| !variables.contains(variable))
                                {
                                    return Err(Diagnostic::of(DiagnosticKind::TypeVariableAbsentFromSignature,
                                        "the function constraint's type mentions a type variable absent from the signature",
                                        annotation.span,
                                    ));
                                }
                                Ok(ty)
                            })
                            .transpose()?;
                        members.push(polymorph::MemberConstraint {
                            receiver: ty,
                            name: name.text.clone(),
                            module: module.clone(),
                            signature,
                            declared: true,
                            span: name.span,
                        })
                    }
                }
            }
            for ty in function
                .parameters
                .iter()
                .map(|parameter| &parameter.ty)
                .chain(std::iter::once(&function.result))
            {
                constraints.extend(classes.inline_constraints(ty, module, &names)?);
            }
            let region_sources = if function.regions.is_empty() {
                None
            } else {
                let normalized: Vec<Parameter> = function
                    .parameters
                    .iter()
                    .enumerate()
                    .map(|(index, parameter)| {
                        let mut parameter = parameter.clone();
                        if let TypeExprKind::Own(inner) = &parameter.ty.kind {
                            parameter.ty = (**inner).clone();
                        } else if let TypeExprKind::Mut(inner) = &parameter.ty.kind {
                            parameter.ty = TypeExpr {
                                kind: TypeExprKind::Reference(inner.clone(), true),
                                span: parameter.ty.span,
                            };
                        } else if reads.get(index) == Some(&true) {
                            parameter.ty = TypeExpr {
                                kind: TypeExprKind::Reference(
                                    Box::new(parameter.ty.clone()),
                                    false,
                                ),
                                span: parameter.ty.span,
                            };
                        }
                        parameter
                    })
                    .collect();
                regions::contract_parts(
                    &function.regions,
                    &normalized,
                    &function.result,
                    module,
                    &names,
                    types,
                )
                .ok()
                .filter(|contracts| {
                    contracts.callbacks.is_empty()
                        && contracts.slots.as_ref().is_none_or(|slots| !slots.writes)
                })
                .and_then(|contracts| contracts.result)
            };
            default_reads.insert(id, reads.clone());
            Ok(Scheme {
                pure: function.pure,
                computation_builder: names.builders.contains_key(module)
                    && computation::is_builder_operation(&function.name.text),
                signature,
                parameter_conventions: reads
                    .into_iter()
                    .zip(&function.parameters)
                    .map(|(read, parameter)| {
                        if matches!(parameter.ty.kind, TypeExprKind::Mut(_)) {
                            ParameterConvention::Mut
                        } else if read {
                            ParameterConvention::Read
                        } else {
                            ParameterConvention::Own
                        }
                    })
                    .collect(),
                region_sources,
                explicit_parameters,
                variables,
                constraints,
                members,
                interned_type: None,
            })
        })();
        signatures.push(match checked {
            Ok(scheme) => scheme,
            Err(error) => {
                diagnostics.push(error);
                Scheme::poisoned()
            }
        });
    }
    newtype::collect_function_refinements(
        &function_declarations,
        &signatures,
        &records,
        &mut names,
        diagnostics,
    );
    if external_functions.values().any(|import| import.last_error) {
        let helpers = [
            (
                "GetLastError",
                crate::abi::CSignature {
                    parameters: Vec::new(),
                    result: crate::abi::CType::I32,
                },
                "i32 ()",
                "a 32-bit integer",
            ),
            (
                "SetLastError",
                crate::abi::CSignature {
                    parameters: vec![crate::abi::CType::I32],
                    result: crate::abi::CType::Void,
                },
                "void (i32)",
                "a 32-bit integer",
            ),
            (
                "__errno_location",
                crate::abi::CSignature {
                    parameters: Vec::new(),
                    result: crate::abi::CType::Ptr,
                },
                "ptr ()",
                "a pointer or 64-bit integer",
            ),
            (
                "__error",
                crate::abi::CSignature {
                    parameters: Vec::new(),
                    result: crate::abi::CType::Ptr,
                },
                "ptr ()",
                "a pointer or 64-bit integer",
            ),
        ];
        for (symbol, expected, c_sig, kind_hint) in helpers {
            if let Some((_, span)) = data_symbols.get(symbol) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::LastErrorHelperConflict,
                    format!(
                        "extern symbol '{symbol}' is also called by '@last_error' as '{c_sig}'; declare it with {kind_hint}"
                    ),
                    *span,
                ));
                continue;
            }
            if let Some((first, canonical, mixed, _, span)) = explicit_symbols.get_mut(symbol) {
                if weak_symbols.contains(symbol) || first.mismatch(&expected).is_some() {
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::LastErrorHelperConflict,
                        format!(
                            "extern symbol '{symbol}' is also called by '@last_error' as '{c_sig}'; declare it with {kind_hint}"
                        ),
                        *span,
                    ));
                } else if canonical.merge_canonical(&expected) || expected != *first {
                    *mixed = true;
                }
            }
        }
    }
    let mut active_results = BTreeMap::new();
    for &ModuleInput {
        name: module,
        program,
        ..
    } in modules
    {
        for active in &program.active_patterns {
            if diagnostics.is_full() {
                names.flush_renamed(diagnostics).check()?;
            }
            let function = names.functions[&format!("{module}.{}", active.function)].clone();
            let id = function.id;
            // G45: whether the partial recognizer has no payload, from its declared result, which
            // stays known when another part of the signature is poisoned.
            let bool_partial = active.partial
                && matches!(
                    resolve_type(&function_declarations[id].1.result, module, &names),
                    Ok(Type::Bool)
                );
            if let Some(declared) = names.declared.get_mut(id) {
                declared.bool_partial = bool_partial;
            }
            let signature = &signatures[id].signature;
            if !signatures[id].is_poisoned() && signature.parameters.is_empty() {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ActiveRecognizerParameters,
                    "an active recognizer needs an input parameter",
                    active.cases[0].span,
                ));
                signatures[id] = Scheme::poisoned();
            }
            let maybe_result = matches!(&signatures[id].signature.result, Type::Union(union_id, _) if names.unions.get("Maybe.Maybe").is_some_and(|info| info.id == *union_id));
            if !signatures[id].is_poisoned()
                && active.partial
                && signatures[id].signature.result != Type::Bool
                && !maybe_result
            {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ActiveRecognizerResult,
                    "a partial active recognizer must return bool or Maybe payload",
                    active.cases[0].span,
                ));
                signatures[id] = Scheme::poisoned();
            }
            if active.cases.len() > 1 && !signatures[id].is_poisoned() {
                active_results.insert(id, active);
                let error = match &signatures[id].signature.result {
                    Type::Union(union_id, _)
                        if unions[*union_id].cases.len() == active.cases.len() =>
                    {
                        None
                    }
                    Type::Union(..) => Some(Diagnostic::of(
                        DiagnosticKind::ActivePatternCaseCount,
                        "active pattern and backing union must have the same case count",
                        active.cases[0].span,
                    )),
                    _ => Some(Diagnostic::of(
                        DiagnosticKind::ActiveRecognizerResult,
                        "a multi-case active recognizer must return a union",
                        active.cases[0].span,
                    )),
                };
                if let Some(error) = error {
                    diagnostics.push(error);
                    signatures[id] = Scheme::poisoned();
                }
            }
            for (index, case) in active.cases.iter().enumerate() {
                let qualified = format!("{module}.{}", case.text);
                let kind = if active.cases.len() > 1 {
                    ActiveCase::TotalCase {
                        index,
                        count: active.cases.len(),
                    }
                } else if !active.partial {
                    ActiveCase::TotalSingle
                } else if maybe_result {
                    ActiveCase::MaybePartial
                } else {
                    ActiveCase::BoolPartial
                };
                let info = NameInfo {
                    name: qualified.clone(),
                    ..function.clone()
                };
                if names.cases.contains_key(&qualified)
                    || names.records.contains_key(&qualified)
                    || names.unions.contains_key(&qualified)
                    || names.handles.contains_key(&qualified)
                    || names.type_aliases.contains_key(&qualified)
                    || names.active_patterns.contains_key(&qualified)
                {
                    diagnostics.push(duplicate(case));
                    continue;
                }
                names
                    .active_patterns
                    .insert(qualified.clone(), (info, kind));
                names
                    .active_aliases
                    .entry(case.text.clone())
                    .or_default()
                    .push(qualified);
            }
        }
    }
    for (&id, active) in &active_results {
        if signatures[id].is_poisoned() {
            continue;
        }
        let (module, function) = &function_declarations[id];
        let reads: Vec<bool> = default_reads.get(&id).cloned().unwrap_or_default();
        match infer_active_result(
            module,
            function,
            &names,
            types,
            &signatures,
            &classes,
            active,
            &reads,
        ) {
            Ok(Some(result)) => {
                signatures[id].signature.result = result;
                let mut vars: Vec<String> =
                    signatures[id].variables[..signatures[id].explicit_parameters].to_vec();
                for v in polymorph::variables(&signatures[id].signature.as_type()) {
                    if !vars.contains(&v) {
                        vars.push(v);
                    }
                }
                let iterator_class = classes.names["Iterator"];
                for _ in 0..signatures[id].constraints.len() {
                    let mut added = false;
                    for constraint in &signatures[id].constraints {
                        if constraint.class == iterator_class
                            && let Type::Tuple(parts) = &constraint.ty
                            && let [c_it, c_item] = parts.as_slice()
                            && polymorph::variables(c_it).iter().all(|v| vars.contains(v))
                        {
                            for v in polymorph::variables(c_item) {
                                if !vars.contains(&v) {
                                    vars.push(v);
                                    added = true;
                                }
                            }
                        }
                    }
                    if !added {
                        break;
                    }
                }
                signatures[id].variables = vars;
            }
            Ok(None) => {}
            Err(errors) => {
                diagnostics.extend(errors);
                signatures[id] = Scheme::poisoned();
            }
        }
    }
    validate_objc_exports(
        &mut names,
        &function_declarations,
        &external_functions,
        &default_reads,
        &signatures,
        &types,
        diagnostics,
    );
    validate_objc_conformance(&names, &types, diagnostics);
    for (&id, import) in &external_functions {
        if import.lowers_inline()
            || signatures[id]
                .signature
                .parameters
                .iter()
                .any(|ty| matches!(ty, Type::Function(..)))
        {
            names.direct_only_externs.insert(id);
        }
    }
    // PB39 Phase 2: cross-module sharded type interner. Pre-intern monomorphic function schemes
    // so every call site shares one canonical `Arc<FunctionParameters>` without heap cloning.
    let type_interner = type_arena::TypeInterner::new();
    for scheme in &mut signatures {
        if !scheme.is_poisoned() && scheme.variables.is_empty() {
            let fn_ty = scheme.as_type();
            scheme.interned_type = Some(type_interner.canonical(&fn_ty));
        }
    }
    let declaration_count = function_declarations.len();
    let user_has_member_constraints = modules
        .iter()
        .filter(|module| module.origin == ModuleOrigin::User)
        .any(|module| {
            module.program.functions.iter().any(|function| {
                function
                    .constraints
                    .iter()
                    .any(|c| matches!(c.name, ConstraintName::Function(..)))
            })
        });
    let mut std_remap = if resident_eligible
        && !user_has_member_constraints
        && diagnostics.is_empty()
        && names.renamed.lock().expect("renamed names").is_empty()
        && let Some(first_std) = embedded_std_from
    {
        std_template::get_or_build(&modules[first_std..], parallelism).and_then(|tpl| {
            std_template::StdRemap::try_new(
                tpl,
                &names,
                &classes,
                &function_declarations,
                first_std,
            )
        })
    } else {
        None
    };
    let body_ctx = BodyCheckContext {
        signatures: &signatures,
        names: &names,
        types,
        classes: &classes,
        indexing,
        active_results: &active_results,
        default_reads: &default_reads,
        external_functions: &external_functions,
        test_functions: &test_functions,
        bench_functions: &bench_functions,
        cpu_levels: &cpu_levels,
        inline_by_decl: &inline_by_decl,
        cold_by_decl: &cold_by_decl,
        asserts_by_decl: &asserts_by_decl,
        trusted_by_id: &trusted_by_id,
    };
    let mut functions = Vec::new();
    let mut ids = Vec::new();
    let mut recovered_functions = Vec::new();
    let mut pending = Vec::new();
    let mut warnings = Vec::new();
    let want_resident_snapshot = resident_eligible
        && declared_attributes.is_empty()
        && contract_mode == contracts::ContractMode::Check
        && names.objc.is_empty()
        && names.com.is_empty()
        && active_results.is_empty()
        && modules.iter().all(|m| m.program.entry.is_none());
    let mut name_uses = Vec::new();
    let mut reference_borrows: Vec<Span> = Vec::new();
    let mut compound_assigns = CompoundOwnershipMeta::default();
    let mut snap_fn_warnings: Vec<Vec<Diagnostic>> = Vec::new();
    let mut snap_fn_borrows: Vec<Vec<Span>> = Vec::new();
    let mut snap_fn_compounds: Vec<CompoundOwnershipMeta> = Vec::new();
    type CapturedFn = (
        CheckedFunction,
        Vec<(Span, NameTarget)>,
        Vec<Span>,
        CompoundOwnershipMeta,
    );
    let mut captured_per_fn: Vec<CapturedFn> = Vec::new();
    let capture_std = std_template_out.is_some();
    let function_names = warnings::function_names(&names);
    let any_member_constraints = function_declarations.iter().any(|(_, function)| {
        function
            .constraints
            .iter()
            .any(|c| matches!(c.name, ConstraintName::Function(..)))
    });
    // PB39 Phase 1: when no function declares `#member` constraints and `std_remap` is inactive,
    // `solve_members` is a guaranteed no-op; fuse `check_one` + `finish_one` per worker so each
    // `Checker` and its `Inference` table drop immediately rather than accumulating in `pending`.
    let fuse_finish = !any_member_constraints && std_remap.is_none();
    let mut deferred_finish_errors: Vec<Diagnostic> = Vec::new();
    // The bodies of different functions are checked in parallel: each reads the shared tables and
    // changes only its own declaration (`computation::expand`). The loop that collects the results
    // runs in declaration order, stops once `diagnostics` is full, and a stage on one thread does
    // not even check the later bodies, so the outcome does not depend on the number of threads.
    let active_body_count = function_declarations
        .len()
        .saturating_sub(std_remap.as_ref().map_or(0, |r| r.by_target_decl.len()));
    let workers = parallelism.workers(active_body_count.max(1), FUNCTIONS_PER_WORKER);
    if fuse_finish {
        #[allow(clippy::large_enum_variant)]
        enum FusedOutcome<'a> {
            Finished {
                recovered: Vec<Diagnostic>,
                multiline: Vec<crate::hints::MultilineCallCandidate>,
                function: CheckedFunction,
                name_use: Vec<(Span, NameTarget)>,
                warns: Vec<Diagnostic>,
                finish_error: Option<Diagnostic>,
                refs: Vec<Span>,
                comps: CompoundOwnershipMeta,
            },
            Poisoned {
                recovered: Vec<Diagnostic>,
                multiline: Vec<crate::hints::MultilineCallCandidate>,
                function: CheckedFunction,
                checker: Box<Checker<'a>>,
            },
            Failed {
                recovered: Vec<Diagnostic>,
                multiline: Vec<crate::hints::MultilineCallCandidate>,
                error: Diagnostic,
            },
        }
        ordered_for_each_owned(
            function_declarations.iter_mut(),
            workers,
            FUNCTION_CHUNK,
            None,
            |id, item| {
                let (recovered, checked, mut checker) = body_ctx.check_one(id, item)?;
                let multiline = std::mem::take(&mut checker.multiline_candidates);
                Some(match checked {
                    Ok(function) if !checker.poisoned => {
                        let (function, name_use, warns, finish_error, refs, comps) =
                            body_ctx.finish_one(function, checker, &function_names);
                        FusedOutcome::Finished {
                            recovered,
                            multiline,
                            function,
                            name_use,
                            warns,
                            finish_error,
                            refs,
                            comps,
                        }
                    }
                    Ok(function) => FusedOutcome::Poisoned {
                        recovered,
                        multiline,
                        function,
                        checker: Box::new(checker),
                    },
                    Err(error) => FusedOutcome::Failed {
                        recovered,
                        multiline,
                        error,
                    },
                })
            },
            |id, outcome| {
                if diagnostics.is_full() {
                    return ControlFlow::Break(());
                }
                let Some(outcome) = outcome.get() else {
                    return ControlFlow::Continue(());
                };
                match outcome {
                    FusedOutcome::Finished {
                        recovered,
                        multiline,
                        function,
                        name_use,
                        warns,
                        finish_error,
                        refs,
                        comps,
                    } => {
                        diagnostics.extend(recovered);
                        if let Some(candidates) = multiline_candidates.as_deref_mut() {
                            candidates.extend(multiline);
                        }
                        if capture_std {
                            captured_per_fn.push((
                                function.clone(),
                                name_use.clone(),
                                refs.clone(),
                                comps.clone(),
                            ));
                        }
                        if want_resident_snapshot {
                            snap_fn_warnings.push(warns.clone());
                            snap_fn_borrows.push(refs.clone());
                            snap_fn_compounds.push(comps.clone());
                        }
                        ids.push(id);
                        functions.push(function);
                        reference_borrows.extend(refs);
                        compound_assigns.extend(comps);
                        name_uses.push(name_use);
                        warnings.extend(warns);
                        if let Some(error) = finish_error {
                            deferred_finish_errors.push(error);
                        }
                    }
                    FusedOutcome::Poisoned {
                        recovered,
                        multiline,
                        function,
                        checker,
                    } => {
                        diagnostics.extend(recovered);
                        if let Some(candidates) = multiline_candidates.as_deref_mut() {
                            candidates.extend(multiline);
                        }
                        recovered_functions.push((id, function, *checker));
                    }
                    FusedOutcome::Failed {
                        recovered,
                        multiline,
                        error,
                    } => {
                        diagnostics.extend(recovered);
                        if let Some(candidates) = multiline_candidates.as_deref_mut() {
                            candidates.extend(multiline);
                        }
                        diagnostics.push(error);
                    }
                }
                ControlFlow::Continue(())
            },
        );
    } else {
        ordered_for_each_owned(
            function_declarations.iter_mut(),
            workers,
            FUNCTION_CHUNK,
            None,
            |id, item| {
                if std_remap
                    .as_ref()
                    .is_some_and(|remap| remap.by_target_decl.contains_key(&id))
                {
                    return None;
                }
                body_ctx.check_one(id, item)
            },
            |id, outcome| {
                if diagnostics.is_full() {
                    return ControlFlow::Break(());
                }
                let Some((recovered, checked, mut checker)) = outcome.get() else {
                    return ControlFlow::Continue(());
                };
                diagnostics.extend(recovered);
                if let Some(candidates) = multiline_candidates.as_deref_mut() {
                    candidates.extend(std::mem::take(&mut checker.multiline_candidates));
                }
                match checked {
                    Ok(function) if !checker.poisoned => {
                        functions.push(function);
                        ids.push(id);
                        pending.push(checker);
                    }
                    Ok(function) => recovered_functions.push((id, function, checker)),
                    Err(error) => diagnostics.push(error),
                }
                ControlFlow::Continue(())
            },
        );
    }
    let mut entry = modules
        .iter()
        .find(|module| {
            module.origin == ModuleOrigin::User
                && module.entry
                && matches!(module.program.source_kind, None | Some(SourceKind::Code))
        })
        .and_then(|module| names.local_function(module.name, "main"))
        .filter(|id| !names.constants.contains(id));
    for &ModuleInput {
        name: module,
        program,
        origin,
        entry: is_entry,
        ..
    } in modules
    {
        if diagnostics.is_full() {
            break;
        }
        let Some(expression) = &program.entry else {
            continue;
        };
        if origin != ModuleOrigin::User || !is_entry {
            diagnostics.push(Diagnostic::of(DiagnosticKind::ToplevelCodeOutsideMain,
                "top-level execution is only allowed in Main.tz; other modules contain record and function declarations",
                expression.span,
            ));
            continue;
        }
        if entry.is_some() {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::AmbiguousEntryPoint,
                "Main.tz must use either top-level entry-point code or 'def main', not both",
                expression.span,
            ));
            continue;
        }
        let mut checker = Checker::new(module, &names, types, &signatures, &classes);
        checker.indexing = indexing;
        let checked = (|| {
            let mut expression = expression.clone();
            computation::expand(&mut expression, &names, module)?;
            computation::direct_entry(&mut expression);
            checker.recovering = true;
            let body = checker.expression(&expression, None)?;
            Ok(CheckedFunction {
                module: module.to_owned(),
                region_sources: None,
                callback_contracts: Vec::new(),
                region_slots: None,
                origin: FunctionOrigin {
                    pure_values: checker.pure_values,
                    provenance: Provenance::Generated,
                    field_borrows: checker.read_conventions,
                    ..FunctionOrigin::source(ModuleOrigin::User)
                },
                name: "$entry".into(),
                read_by_default: Vec::new(),
                visibility: Visibility::Public,
                exported: false,
                parameters: Vec::new(),
                signature: Signature {
                    parameters: Vec::new(),
                    result: body.ty.clone(),
                },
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
            })
        })();
        diagnostics.extend(std::mem::take(&mut checker.recovered));
        if let Some(candidates) = multiline_candidates.as_deref_mut() {
            candidates.extend(std::mem::take(&mut checker.multiline_candidates));
        }
        match checked {
            Ok(function) if !checker.poisoned => {
                if fuse_finish {
                    entry = Some(functions.len());
                    let (function, name_use, warns, finish_error, refs, comps) =
                        body_ctx.finish_one(function, checker, &function_names);
                    if capture_std {
                        captured_per_fn.push((
                            function.clone(),
                            name_use.clone(),
                            refs.clone(),
                            comps.clone(),
                        ));
                    }
                    if want_resident_snapshot {
                        snap_fn_warnings.push(warns.clone());
                        snap_fn_borrows.push(refs.clone());
                        snap_fn_compounds.push(comps.clone());
                    }
                    functions.push(function);
                    ids.push(declaration_count);
                    reference_borrows.extend(refs);
                    compound_assigns.extend(comps);
                    name_uses.push(name_use);
                    warnings.extend(warns);
                    if let Some(error) = finish_error {
                        deferred_finish_errors.push(error);
                    }
                } else {
                    entry = Some(if std_remap.is_some() {
                        declaration_count
                    } else {
                        functions.len()
                    });
                    functions.push(function);
                    ids.push(declaration_count);
                    pending.push(checker);
                }
            }
            Ok(function) => recovered_functions.push((declaration_count, function, checker)),
            Err(error) => diagnostics.push(error),
        }
    }
    if fuse_finish {
        for error in deferred_finish_errors {
            diagnostics.push(error);
        }
    } else {
        // If any checked user function introduced member constraints (`'T.name`), fall back cleanly by
        // checking the skipped std bodies so `solve_members` sees every function's `Checker`.
        if std_remap.is_some() && pending.iter().any(|checker| !checker.members.is_empty()) {
            let remap = std_remap.take().expect("checked above");
            let mut combined: Vec<(usize, CheckedFunction, Checker<'_>)> = ids
                .into_iter()
                .zip(functions)
                .zip(pending)
                .map(|((id, f), c)| (id, f, c))
                .collect();
            for &std_id in remap.by_target_decl.keys() {
                if diagnostics.is_full() {
                    break;
                }
                if let Some((recovered, checked, mut checker)) =
                    body_ctx.check_one(std_id, &mut function_declarations[std_id])
                {
                    diagnostics.extend(recovered);
                    if let Some(candidates) = multiline_candidates.as_deref_mut() {
                        candidates.extend(std::mem::take(&mut checker.multiline_candidates));
                    }
                    match checked {
                        Ok(f) if !checker.poisoned => combined.push((std_id, f, checker)),
                        Ok(f) => recovered_functions.push((std_id, f, checker)),
                        Err(e) => diagnostics.push(e),
                    }
                }
            }
            combined.sort_by_key(|(id, _, _)| *id);
            ids = Vec::with_capacity(combined.len());
            functions = Vec::with_capacity(combined.len());
            pending = Vec::with_capacity(combined.len());
            for (id, f, c) in combined {
                if id == declaration_count {
                    entry = Some(functions.len());
                }
                ids.push(id);
                functions.push(f);
                pending.push(c);
            }
        }
        if std_remap.is_none() && names.flush_renamed(diagnostics).check().is_ok() {
            polymorph::solve_members(&mut functions, &mut pending)?;
        }
        if let Some(ref remap) = std_remap {
            remap.apply_usage_flags(&names);
            enum Slot<'a> {
                User(usize, Box<(CheckedFunction, Checker<'a>)>),
                Std(usize, usize),
            }
            let mut user_by_id: BTreeMap<usize, (CheckedFunction, Checker<'_>)> = ids
                .into_iter()
                .zip(functions)
                .zip(pending)
                .map(|((id, f), c)| (id, (f, c)))
                .collect();
            let total_limit =
                declaration_count + usize::from(user_by_id.contains_key(&declaration_count));
            let mut slots = Vec::with_capacity(total_limit);
            for id in 0..total_limit {
                if let Some(&tpl_idx) = remap.by_target_decl.get(&id) {
                    slots.push(Slot::Std(id, tpl_idx));
                } else if let Some(pair) = user_by_id.remove(&id) {
                    slots.push(Slot::User(id, Box::new(pair)));
                }
            }
            ids = Vec::with_capacity(slots.len());
            functions = Vec::with_capacity(slots.len());
            let workers = parallelism.workers(slots.len().max(1), FUNCTIONS_PER_WORKER);
            ordered_for_each_owned(
                slots,
                workers,
                FUNCTION_CHUNK,
                None,
                |_, slot| match slot {
                    Slot::User(id, pair) => {
                        let (f, c) = *pair;
                        let (f, name_use, warns, error, refs, comps) =
                            body_ctx.finish_one(f, c, &function_names);
                        (id, f, name_use, warns, error, refs, comps)
                    }
                    Slot::Std(id, tpl_idx) => {
                        let (f, name_use, refs, comps) = remap.instantiate_entry(tpl_idx, indexing);
                        (id, f, name_use, Vec::new(), None, refs, comps)
                    }
                },
                |_, outcome| {
                    let (id, f, name_use, function_warnings, error, references, compounds) =
                        outcome.get();
                    if id == declaration_count {
                        entry = Some(functions.len());
                    }
                    if want_resident_snapshot {
                        snap_fn_warnings.push(function_warnings.clone());
                        snap_fn_borrows.push(references.clone());
                        snap_fn_compounds.push(compounds.clone());
                    }
                    ids.push(id);
                    functions.push(f);
                    reference_borrows.extend(references);
                    compound_assigns.extend(compounds);
                    name_uses.push(name_use);
                    warnings.extend(function_warnings);
                    if let Some(error) = error {
                        diagnostics.push(error);
                    }
                    ControlFlow::Continue(())
                },
            );
        } else {
            // Finishing a function reads the shared tables and changes only that function and its checker,
            // so the functions finish in parallel; what each leaves for the shared lists is applied in
            // function order.
            let old_functions = std::mem::take(&mut functions);
            functions.reserve(old_functions.len());
            let workers = parallelism.workers(old_functions.len().max(1), FUNCTIONS_PER_WORKER);
            ordered_for_each_owned(
                old_functions.into_iter().zip(pending),
                workers,
                FUNCTION_CHUNK,
                None,
                |_, (function, checker)| body_ctx.finish_one(function, checker, &function_names),
                |_, outcome| {
                    let (function, name_use, function_warnings, error, references, compounds) =
                        outcome.get();
                    if capture_std {
                        captured_per_fn.push((
                            function.clone(),
                            name_use.clone(),
                            references.clone(),
                            compounds.clone(),
                        ));
                    }
                    if want_resident_snapshot {
                        snap_fn_warnings.push(function_warnings.clone());
                        snap_fn_borrows.push(references.clone());
                        snap_fn_compounds.push(compounds.clone());
                    }
                    functions.push(function);
                    reference_borrows.extend(references);
                    compound_assigns.extend(compounds);
                    name_uses.push(name_use);
                    warnings.extend(function_warnings);
                    if let Some(error) = error {
                        diagnostics.push(error);
                    }
                    ControlFlow::Continue(())
                },
            );
        }
    }
    if let Err(error) = names.flush_renamed(diagnostics).check() {
        if !diagnostics.is_full() {
            let recovered: Vec<_> = recovered_functions
                .into_iter()
                .map(|(id, mut function, mut checker)| {
                    if checker.finish(&mut function.body).is_err() {
                        function.body = TypedExpr::error(function.span);
                    }
                    compound_assigns.extend(checker.take_compound_meta());
                    (id, function)
                })
                .collect();
            let mut module = recovery_module(
                records,
                unions,
                &function_declarations,
                ids.into_iter().zip(functions).chain(recovered),
            );
            module.compound_assigns = compound_assigns;
            // GA35: the recovery check reads the method instances, as the check of a module
            // without type errors does, so an unrelated type error adds no ownership error.
            module.method_instances = classes.method_instances(&module.functions, &module.types());
            diagnostics.extend(crate::ownership::check_recovered(&module));
        }
        return Err(error);
    }
    debug_assert_eq!(
        ids[..declaration_count],
        (0..declaration_count).collect::<Vec<_>>()
    );
    names.flush_renamed(diagnostics).check()?;
    let mut snap_semantic = None;
    if indexing {
        let need_full_index =
            want_resident_snapshot || semantic.is_some() || !deprecations.is_empty();
        if need_full_index {
            let index = semantic::collect_with_declarations(
                modules,
                &functions,
                &name_uses,
                &names,
                types,
                Some(&function_declarations),
            );
            if !deprecations.is_empty() {
                warnings.extend(warnings::deprecated_uses(
                    modules,
                    &index,
                    &names,
                    &deprecations,
                ));
            }
            if want_resident_snapshot {
                snap_semantic = Some(index.clone());
            }
            if let Some(capture) = capture.as_deref_mut() {
                capture.type_uses = semantic::type_uses_from_index(&index);
            }
            if let Some(requested) = semantic.as_deref_mut() {
                *requested = index;
            }
        } else if let Some(capture) = capture.as_deref_mut() {
            capture.type_uses = semantic::collect_type_uses(
                modules,
                &functions,
                &name_uses,
                &names,
                types,
                Some(&function_declarations),
            );
        }
    }
    if !want_resident_snapshot {
        name_uses = Vec::new();
    }
    let zstring_record_id = names.records.get("ZString.ZString").map(|info| info.id);
    if zstring_record_id.is_some() {
        validate_zstring_literals(&functions)?;
    }
    // M02: before the constants are folded, so that a `const` is not taken for a literal.
    validate_objc_literals(&functions)?;
    let zutf8string_record_id = names
        .records
        .get("ZUtf8String.ZUtf8String")
        .map(|info| info.id);
    if zutf8string_record_id.is_some() {
        validate_zutf8string_literals(&functions)?;
    }
    let root_source_editions: BTreeMap<usize, crate::syntax::Edition> = modules
        .iter()
        .enumerate()
        .filter(|(_, input)| input.origin == ModuleOrigin::User && input.package.is_none())
        .map(|(source, input)| (source, input.edition))
        .collect();
    let root_sources: BTreeSet<usize> = root_source_editions.keys().copied().collect();
    let unchecked_unwraps =
        warnings::collect_unchecked_unwraps(&functions, &root_sources, &names.constants, entry);
    let const_uses =
        constants::const_def_uses(&functions, &names.constants, &names.const_functions);
    // Preserve pre-fold user function bodies for `ResidentSnapshot` so incremental
    // `semantic::collect` keeps `const` and `const def` references that `constants::fold` rewrites.
    let snap_semantic_user_fns: Vec<Option<CheckedFunction>> = if want_resident_snapshot {
        functions
            .iter()
            .map(|f| (f.origin.module == ModuleOrigin::User).then(|| f.clone()))
            .collect()
    } else {
        Vec::new()
    };
    let mut saved_constants = None;
    let mut inlined_const_bodies = BTreeMap::new();
    let capture_const_bodies = !names.constants.is_empty()
        && (!names.function_refinements.is_empty() || records.iter().any(|r| r.newtype.is_some()));
    let mut statics = constants::fold_saving(
        &mut functions,
        &names.constants,
        &names.const_functions,
        &types,
        want_resident_snapshot.then_some(&mut saved_constants),
        capture_const_bodies.then_some(&mut inlined_const_bodies),
    )?;
    let refinement_entries = refinement_check::validate_functions(
        &functions,
        &inlined_const_bodies,
        &records,
        &unions,
        &names,
        classes.derived_instance_methods(),
        &compound_assigns.local_refinements,
        diagnostics,
    );
    names.flush_renamed(diagnostics).check()?;
    // M01: after the constants are folded, so that `ObjC.sel` sees a `const` string as a literal.
    validate_objc_builtins(&functions, &names.objc, &statics, &types)?;
    validate_com_builtins(&functions, &names.com, &statics, &types)?;
    if let Some(zstring_id) = zstring_record_id {
        lower_zstring_literals(&mut functions, zstring_id, &mut statics, &types)?;
    }
    if let Some(zutf8string_id) = zutf8string_record_id {
        lower_zutf8string_literals(&mut functions, zutf8string_id, &mut statics, &types)?;
    }
    let precomputed_calls: Vec<Option<Vec<usize>>> = if let Some(ref remap) = std_remap {
        (0..functions.len())
            .map(|id| {
                remap
                    .by_target_decl
                    .get(&id)
                    .and_then(|&tpl_idx| remap.call_targets_for(tpl_idx))
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut references = recursion::check_with_precomputed(
        &functions,
        &function_declarations,
        &classes,
        &names,
        &types,
        &precomputed_calls,
    )?;
    // A `const def` that a constant calls is used, although `fold` replaced the call by a value.
    for (constant, callee) in const_uses {
        references[constant].push(callee);
    }
    let unused_priv_warnings = warnings::unused_private(
        &functions,
        &function_declarations,
        modules,
        &names,
        types,
        &references,
        entry,
    );
    let mut snap_unused_by_source: BTreeMap<usize, Vec<Diagnostic>> = BTreeMap::new();
    if want_resident_snapshot {
        for w in &unused_priv_warnings {
            if let Some(src) = w.span.source {
                snap_unused_by_source
                    .entry(src)
                    .or_default()
                    .push(w.clone());
            }
        }
    }
    warnings.extend(unused_priv_warnings);
    let recursive_functions: BTreeSet<usize> = function_declarations
        .iter()
        .enumerate()
        .filter_map(|(id, (_, declaration))| declaration.recursion.is_some().then_some(id))
        .collect();
    // PB39 Phase 1: drop untyped function body ASTs as soon as `semantic::collect`, `recursion`,
    // and `warnings::unused_private` finish so they never overlap with `specialize`, `closures`,
    // `ownership`, `kg-model`, or `emit`.
    if !want_resident_snapshot && std_template_out.is_none() {
        function_declarations.clear();
        function_declarations.shrink_to_fit();
    }
    let noncanonical = root_noncanonical(modules, &reference_borrows);
    warnings.extend(crate::canonical::default_warnings(
        &noncanonical,
        |source| {
            source
                .and_then(|source| root_source_editions.get(&source).copied())
                .unwrap_or(crate::syntax::Edition::E2026)
        },
    ));
    // Warnings follow source order rather than the order bodies are checked.
    warnings.sort_by_key(|warning: &Diagnostic| (warning.span.source, warning.span.start));
    let extern_abis: BTreeMap<String, crate::abi::CSignature> = explicit_symbols
        .into_iter()
        .filter_map(|(symbol, (_, canonical, mixed, _, _))| mixed.then_some((symbol, canonical)))
        .collect();
    let mut module = CheckedModule {
        records,
        unions,
        functions,
        entry,
        tests,
        benches,
        warnings,
        user_drops: BTreeMap::new(),
        bench_drops: BTreeSet::new(),
        vtables: BTreeMap::new(),
        dyn_layouts: BTreeMap::new(),
        uses_dyn: modules
            .iter()
            .any(|input| !input.program.dyn_types.is_empty()),
        // M01: the values of an `extern class` that is not `sync`, and of `ObjC.Object`, are
        // bound to their thread too.
        thread_bound: modules.iter().any(|input| {
            input
                .program
                .extern_types
                .iter()
                .any(|decl| decl.kind.thread_bound())
                || input
                    .program
                    .extern_classes
                    .iter()
                    .any(|class| class.sync.is_none())
                || !input.program.extern_protocols.is_empty()
                || !input.program.extern_interfaces.is_empty()
        }) || names
            .objc_object_used
            .load(std::sync::atomic::Ordering::Relaxed)
            || names
                .com_iunknown_used
                .load(std::sync::atomic::Ordering::Relaxed),
        main_bound: modules.iter().any(|input| {
            input
                .program
                .extern_types
                .iter()
                .any(|decl| decl.kind.main_thread())
                || input
                    .program
                    .extern_classes
                    .iter()
                    .any(|class| class.main.is_some())
        }),
        gpu: Default::default(),
        statics,
        effects: None,
        noncanonical,
        unchecked_unwraps,
        generic_declarations: Vec::new(),
        extern_abis,
        link_libraries,
        link_frameworks,
        weak_symbols,
        compound_assigns,
        method_instances: BTreeMap::new(),
        objc: crate::objc::ObjcClasses {
            object_used: names
                .objc_object_used
                .load(std::sync::atomic::Ordering::Relaxed),
            exception_used: names
                .objc_exception_used
                .load(std::sync::atomic::Ordering::Relaxed),
            ..names.objc.clone()
        },
        com: crate::com::ComInterfaces {
            iunknown_used: names
                .com_iunknown_used
                .load(std::sync::atomic::Ordering::Relaxed),
            ..names.com.clone()
        },
        generic_recursive_children: std::sync::OnceLock::new(),
        refinement_entries,
    };
    validate_callbacks(&module)?;
    diagnostics.extend(pure_rules::validate_templates(&module));
    diagnostics.extend(contracts::validate_templates(&module));
    names.flush_renamed(diagnostics).check()?;
    regions::validate_contract_calls(&module)?;
    // F09 Phase 2: a program that names a non-CPU `Gpu.Backend` calls the device-aware std functions.
    crate::gpu_devices::retarget_calls(&mut module);
    module.method_instances = classes.method_instances(&module.functions, &module.types());
    let precomputed_copy: Vec<Option<BTreeSet<String>>> = if let Some(ref remap) = std_remap {
        (0..module.functions.len())
            .map(|id| {
                remap
                    .by_target_decl
                    .get(&id)
                    .map(|&tpl_idx| remap.copy_required_for(tpl_idx))
            })
            .collect()
    } else {
        Vec::new()
    };
    let copy_constraints =
        crate::ownership::infer_copy_all_with_precomputed(&module, &precomputed_copy, parallelism)
            .map_err(|errors| {
                let first = errors[0].clone();
                diagnostics.extend(errors);
                first
            })?;
    if let Some(out) = std_template_out {
        let tpl_types = TypeContext {
            records: &module.records,
            unions: &module.unions,
        };
        let mut occ_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
        let mut tpl_functions = Vec::with_capacity(captured_per_fn.len());
        for (id, (function, name_uses, reference_borrows, compounds)) in
            captured_per_fn.into_iter().enumerate()
        {
            let (ref mod_name, ref decl) = function_declarations[id];
            let occ = *occ_counts
                .entry((mod_name.clone(), decl.name.text.clone()))
                .and_modify(|c| *c += 1)
                .or_insert(0);
            let call_targets = if recursion::has_open_targets(&function.body, &classes, &tpl_types)
            {
                None
            } else {
                Some(references.get(id).cloned().unwrap_or_default())
            };
            tpl_functions.push(std_template::StdFunctionEntry {
                key: (mod_name.clone(), decl.name.text.clone(), occ),
                function,
                name_uses,
                reference_borrows,
                compounds,
                call_targets,
                copy_required: copy_constraints.get(id).cloned().unwrap_or_default(),
            });
        }
        let first_anon = module.unions.len() - names.anonymous_unions.len();
        *out = Some(std_template::StdCheckedTemplate {
            record_names: module.records.iter().map(|r| r.name.clone()).collect(),
            union_names: module.unions[..first_anon]
                .iter()
                .map(|u| u.name.clone())
                .collect(),
            anonymous_union_count: names.anonymous_unions.len(),
            class_names: classes.class_names(),
            functions: tpl_functions,
            objc_object_used: names
                .objc_object_used
                .load(std::sync::atomic::Ordering::Relaxed),
            objc_exception_used: names
                .objc_exception_used
                .load(std::sync::atomic::Ordering::Relaxed),
            com_iunknown_used: names
                .com_iunknown_used
                .load(std::sync::atomic::Ordering::Relaxed),
        });
        drop(check_time);
        return Ok(module);
    }
    let mut snap_abstract_fns = Vec::new();
    let mut snap_infer_facts = None;
    let mut snap_copy_constraints = Vec::new();
    let can_save_snapshot = want_resident_snapshot
        && module.gpu.kernels.is_empty()
        && module.functions.len() == declaration_count;
    if can_save_snapshot {
        snap_abstract_fns = module.functions.clone();
        snap_infer_facts = Some(crate::ownership::infer_facts_for_snapshot(&module));
        snap_copy_constraints = copy_constraints.clone();
    }
    drop(check_time);
    // G26: the declaration view of the knowledge graph, while the module still has the abstract
    // bodies; its own phase, so that the phases of `TSUZURI_TIME_PASSES` do not overlap.
    if let Some(capture) = capture {
        let _kg_time = crate::timings::Phase::start("kg-capture");
        kg_capture::collect_abstract(
            capture,
            &kg_capture::Abstract {
                modules,
                module: &module,
                names: &names,
                classes: &classes,
                references: &references,
            },
        );
    }
    if !want_resident_snapshot {
        references.clear();
        references.shrink_to_fit();
    }
    // A21: `off` removes the woven contract lines before specialization numbers the instances,
    // so that the IR is the IR without the lines. Every check before this saw them.
    if contract_mode == contracts::ContractMode::Off {
        for function in &mut module.functions {
            contracts::strip(function);
        }
    }
    let mut saved_spec = None;
    let specialize_time = std_template_out
        .is_none()
        .then(|| crate::timings::Phase::start("specialize"));
    let module = polymorph::specialize_saving(
        module,
        &classes,
        &names,
        &type_interner,
        copy_constraints,
        &recursive_functions,
        parallelism,
        can_save_snapshot.then_some(&mut saved_spec),
        |module| {
            if resolve_api && let Some(index) = semantic {
                index.resolved_api = Some(semantic::collect_api(modules, module, &names, &classes));
            }
            resolve_api
        },
    );
    drop(specialize_time);
    let mut module = module?;
    newtype::erase_newtypes(&mut module);
    validate_com_builtins(
        &module.functions,
        &module.com,
        &module.statics,
        &module.types(),
    )?;
    let mut saved_closures = None;
    let closures_time = std_template_out
        .is_none()
        .then(|| crate::timings::Phase::start("closures"));
    let module = closures::lower_saving(module, can_save_snapshot.then_some(&mut saved_closures));
    drop(closures_time);
    let mut module = module?;
    if module.functions.iter().any(|function| {
        function.module == "$builtin"
            && function
                .region_slots
                .as_ref()
                .is_some_and(|slots| slots.writes)
    }) {
        regions::validate_contract_calls(&module)?;
    }
    let ownership_time = std_template_out
        .is_none()
        .then(|| crate::timings::Phase::start("ownership"));
    let (ownership_errors, facts, consuming_list) =
        crate::ownership::check_all_with_facts(&module, parallelism);
    for (fn_id, ids) in consuming_list {
        strip_borrowed_bindings(&mut module.functions[fn_id].body, &ids);
    }
    diagnostics.extend(ownership_errors);
    drop(ownership_time);
    if let Err(error) = crate::gpu::validate_calls(&module) {
        diagnostics.push(error);
    }
    diagnostics.extend(pure_rules::validate(&module));
    diagnostics.extend(contracts::validate_purity(&module));
    diagnostics.extend(contracts::validate_writes(&module));
    if let Err(error) = validate_cpu_functions(&module) {
        diagnostics.push(error);
    }
    // B10: each call of `Domain.run` passes a pure closure of plain data.
    diagnostics.extend(domain_rules::validate(&module));
    // PB27: the passes from here on decide the effect summaries of every function
    // (`pinned_rules`); an analysis that fails before them decides none.
    crate::package_summary::note(crate::package_summary::Counter::EffectChecks, 1);
    // W19: functions that touch `extern type local` handles stay confined to their OS thread.
    diagnostics.extend(pinned_rules::validate(&module));
    // A20: the effect attributes are checked against the inferred summaries; a program without
    // them computes nothing.
    if !declared_attributes.is_empty() {
        let _effects_time = crate::timings::Phase::start("effects");
        let summary = if effects::needed(&module) {
            match effects::summarize(&module, effects::Options::checking(&module)) {
                Ok(summary) => Some(summary),
                Err(error) => {
                    diagnostics.push(error);
                    None
                }
            }
        } else {
            None
        };
        // E15: an attribute whose `@trusted` property an extern function states gets a summary
        // in which that function is not a source of `extern`.
        let mut trusted = BTreeMap::new();
        if summary.is_some() {
            for kind in effects::trusted_kinds(&module) {
                let options = effects::Options {
                    trusted: Some(effects::trusted_property(kind)),
                    ..effects::Options::checking(&module)
                };
                match effects::summarize(&module, options) {
                    Ok(vouched) => {
                        trusted.insert(kind, vouched);
                    }
                    Err(error) => diagnostics.push(error),
                }
            }
        }
        let validation =
            effects::validate_trusted(&module, summary.as_ref(), &trusted, &declared_attributes);
        diagnostics.extend(validation.errors);
        if !validation.warnings.is_empty() {
            module.warnings.extend(validation.warnings);
            module
                .warnings
                .sort_by_key(|warning| (warning.span.source, warning.span.start));
        }
        module.effects = summary;
    }
    names.flush_renamed(diagnostics).check()?;
    // F09 Phase 2: the calls are validated, so their callbacks are known functions.
    let rewritten = crate::gpu_devices::lower_kernels(&mut module)?;
    // PB08 O4(b): the call facts describe the bodies that the ownership check saw, which nothing
    // after it changes unless `lower_kernels` numbered device calls.
    if let Some(editor) = editor
        && editor.want_copy_facts
        && !rewritten
    {
        editor.copy_facts = Some(facts.clone());
    }
    if can_save_snapshot
        && !rewritten
        && let (Some(infer_facts), Some(saved_constants), Some(saved_spec), Some(saved_closures)) = (
            snap_infer_facts,
            saved_constants,
            saved_spec,
            saved_closures,
        )
    {
        let user_count = embedded_std_from.unwrap_or_else(|| {
            modules
                .iter()
                .position(|m| m.origin == ModuleOrigin::Std)
                .unwrap_or(modules.len())
        });
        if modules[..user_count]
            .iter()
            .all(|m| m.origin == ModuleOrigin::User)
            && modules[user_count..]
                .iter()
                .all(|m| m.origin == ModuleOrigin::Std)
            && let Some(module_hashes) =
                incremental::compute_module_hashes(modules, user_count, parallelism)
        {
            let source_by_name: BTreeMap<&str, usize> = modules
                .iter()
                .enumerate()
                .map(|(i, m)| (m.name, i))
                .collect();
            let decl_owner_source: Option<Vec<usize>> = function_declarations
                .iter()
                .map(|(m, _)| source_by_name.get(m.as_str()).copied())
                .collect();
            if let Some(decl_owner_source) = decl_owner_source {
                let key = incremental::options_key(
                    modules,
                    warning_options,
                    opt_in_candidates,
                    contract_mode,
                );
                let (final_for_snap, direct_return) = if crate::resident::is_check_only() {
                    (module, None)
                } else {
                    let cloned = module.clone();
                    (cloned, Some(module))
                };
                let source_meta = source_inputs.map(|inputs| {
                    incremental::SourceMeta::build(
                        inputs,
                        modules,
                        user_count,
                        warning_options,
                        opt_in_candidates,
                        contract_mode,
                    )
                });
                let snap = Box::new(incremental::ResidentSnapshot {
                    module_hashes,
                    source_meta,
                    user_programs: modules[..user_count]
                        .iter()
                        .map(|m| m.program.clone())
                        .collect(),
                    user_count,
                    decl_owner_source,
                    names,
                    classes,
                    function_declarations,
                    signatures,
                    default_reads,
                    external_functions,
                    test_functions,
                    bench_functions,
                    cpu_levels,
                    inline_by_decl,
                    cold_by_decl,
                    asserts_by_decl,
                    trusted_by_id,
                    abstract_fns: snap_abstract_fns,
                    semantic_user_fns: snap_semantic_user_fns,
                    name_uses,
                    fn_warnings: snap_fn_warnings,
                    fn_borrows: snap_fn_borrows,
                    fn_compounds: snap_fn_compounds,
                    call_targets: references,
                    unused_private_by_source: snap_unused_by_source,
                    copy_constraints: snap_copy_constraints,
                    infer_facts,
                    saved_constants,
                    saved_spec,
                    saved_closures,
                    final_module: final_for_snap,
                    final_semantic: snap_semantic,
                    ownership_facts: facts,
                    summary_counts: crate::package_summary::counts(),
                });
                let result = direct_return.unwrap_or_else(|| snap.check_only_shell());
                let bytes = snap.approx_bytes();
                crate::resident::put_analysis_snapshot(key, bytes, snap);
                return Ok(result);
            }
        }
    }
    if crate::resident::is_check_only() {
        crate::resident::park_for_fast_exit((
            names,
            classes,
            function_declarations,
            signatures,
            name_uses,
            references,
            facts,
        ));
    }
    Ok(module)
}

struct BodyCheckContext<'a> {
    signatures: &'a [Scheme],
    names: &'a Names,
    types: TypeContext<'a>,
    classes: &'a Classes,
    indexing: bool,
    active_results: &'a BTreeMap<usize, &'a ActivePattern>,
    default_reads: &'a BTreeMap<usize, Vec<bool>>,
    external_functions: &'a BTreeMap<usize, HostImport>,
    test_functions: &'a BTreeMap<usize, usize>,
    bench_functions: &'a BTreeMap<usize, usize>,
    cpu_levels: &'a BTreeMap<usize, u8>,
    inline_by_decl: &'a BTreeMap<usize, crate::syntax::InlineHint>,
    cold_by_decl: &'a BTreeSet<usize>,
    asserts_by_decl: &'a BTreeMap<usize, Asserts>,
    trusted_by_id: &'a BTreeMap<usize, u8>,
}

impl<'a> BodyCheckContext<'a> {
    fn check_one(
        &self,
        id: usize,
        (module_owned, function): &mut (String, FunctionDecl),
    ) -> Option<(
        Vec<Diagnostic>,
        Result<CheckedFunction, Diagnostic>,
        Checker<'a>,
    )> {
        let scheme = &self.signatures[id];
        if scheme.is_poisoned() {
            return None;
        }
        let module = self
            .names
            .modules
            .get_key_value(module_owned.as_str())
            .map_or("", |(k, _)| k.as_str());
        let signature = scheme.signature.clone();
        let mut checker = Checker::new(
            module,
            self.names,
            self.types,
            self.signatures,
            self.classes,
        );
        checker.indexing = self.indexing;
        checker.function = Some(id);
        if self.names.soa_generated_fns.contains(&id)
            || self.names.newtype_generated_fns.contains(&id)
        {
            checker.read_conventions = true;
        }
        if self.classes.is_derived_instance_method(id) {
            checker.checking_derived_newtype = true;
        }
        if let Some(active) = self.active_results.get(&id) {
            checker.use_active_result(&signature.result, active);
        }
        let checked = (|| {
            let reads = self.default_reads.get(&id).cloned().unwrap_or_default();
            for (index, parameter) in function.parameters.iter_mut().enumerate() {
                if let TypeExprKind::Own(inner) = &parameter.ty.kind {
                    parameter.ty = (**inner).clone();
                } else if let TypeExprKind::Mut(inner) = &parameter.ty.kind {
                    parameter.ty = TypeExpr {
                        kind: TypeExprKind::Reference(inner.clone(), true),
                        span: parameter.ty.span,
                    };
                } else if reads.get(index) == Some(&true) {
                    parameter.ty = TypeExpr {
                        kind: TypeExprKind::Reference(Box::new(parameter.ty.clone()), false),
                        span: parameter.ty.span,
                    };
                }
            }
            let contracts = regions::contract(function, module, self.names, self.types)?;
            checker.type_parameters = scheme.variables.clone();
            checker.kinds =
                self.classes
                    .constraint_kinds(&function.constraints, module, self.names)?;
            checker.members = scheme.members.clone();
            let parameters = checker.bind_function_parameters(function, scheme, &reads);
            computation::expand(&mut function.body, self.names, module)?;
            for clause in &mut function.contracts {
                computation::expand(&mut clause.condition, self.names, module)?;
            }
            checker.recovering = true;
            let mut shape = contracts::ContractShape::default();
            let body = if let Some(import) = self.external_functions.get(&id) {
                let mut import = import.clone();
                import.callbacks = signature
                    .parameters
                    .iter()
                    .any(|ty| matches!(ty, Type::Function(..)));
                TypedExpr {
                    kind: TypedExprKind::HostCall(
                        Box::new(import),
                        parameters
                            .iter()
                            .map(|local| TypedExpr {
                                kind: TypedExprKind::Local(local.id),
                                ty: local.ty.clone(),
                                span: local.span,
                            })
                            .collect(),
                    ),
                    ty: signature.result.clone(),
                    span: function.name.span,
                }
            } else {
                checker.return_scope = ReturnScope::Target(signature.result.clone());
                let from = checker.recovered.len();
                let mut body = if !function.contracts.iter().any(|c| !c.kind.is_static()) {
                    checker.at_function_body = true;
                    checker.expression(&function.body, Some(&signature.result))
                } else {
                    checker
                        .contracted_body(function, &signature.result)
                        .map(|(body, woven)| {
                            shape = woven;
                            body
                        })
                };
                if (body.is_err() || checker.recovered.len() > from)
                    && function.name.provenance == Provenance::User
                    && !function.name.text.starts_with('$')
                {
                    checker.expected_because(
                        body.as_mut().err(),
                        from,
                        &tail_spans(&function.body),
                        &signature.result,
                        &format!(
                            "the result type of '{}' is declared here",
                            function.name.text
                        ),
                        function.result.span,
                    );
                }
                body?
            };
            let const_generic = function
                .type_parameters
                .iter()
                .any(|p| p.text.starts_with('#'))
                || body_mentions_const_param(&body);
            Ok(CheckedFunction {
                module: module.to_owned(),
                read_by_default: reads,
                region_sources: contracts.result,
                callback_contracts: contracts.callbacks,
                region_slots: contracts.slots,
                origin: FunctionOrigin {
                    provenance: function.name.provenance,
                    test: self.test_functions.get(&id).copied(),
                    bench: self.bench_functions.get(&id).copied(),
                    cpu: self.cpu_levels.get(&id).copied().unwrap_or(0),
                    inline: self.inline_by_decl.get(&id).copied(),
                    cold: self.cold_by_decl.contains(&id),
                    asserts: self.asserts_by_decl.get(&id).copied().unwrap_or_default(),
                    trusted: self.trusted_by_id.get(&id).copied(),
                    pure: function.pure,
                    pure_values: checker.pure_values,
                    index_method: self.classes.index_method(id),
                    arithmetic_method: self.classes.arithmetic_method(id),
                    field_borrows: checker.read_conventions,
                    user_written_body: function.name.provenance == Provenance::User
                        || self.classes.has_user_written_body(id),
                    computation_builder: self.names.builders.contains_key(module)
                        && computation::is_builder_operation(&function.name.text),
                    const_generic,
                    ..FunctionOrigin::source(self.names.origin(module))
                },
                name: function.name.text.clone(),
                visibility: function.visibility,
                exported: function.exported,
                parameters,
                signature,
                body,
                span: function.name.span,
                type_parameters: scheme.variables.clone(),
                constraints: scheme.constraints.clone(),
                declared_captures: scheme.constraints.clone(),
                members: Vec::new(),
                capture_count: 0,
                is_once: false,
                owned_captures: false,
                contracts: shape,
            })
        })();
        let recovered: Vec<_> = std::mem::take(&mut checker.recovered)
            .into_iter()
            .map(|error| self.classes.derived_error(id, error))
            .collect();
        let checked = checked.map_err(|error| self.classes.derived_error(id, error));
        Some((recovered, checked, checker))
    }

    #[allow(clippy::type_complexity)]
    fn finish_one(
        &self,
        mut function: CheckedFunction,
        mut checker: Checker<'a>,
        function_names: &BTreeSet<&str>,
    ) -> (
        CheckedFunction,
        Vec<(Span, NameTarget)>,
        Vec<Diagnostic>,
        Option<Diagnostic>,
        Vec<Span>,
        CompoundOwnershipMeta,
    ) {
        let mut function_warnings = Vec::new();
        let mut references = Vec::new();
        let checked = (|| {
            checker.finish(&mut function.body)?;
            if !checker.local_refinement_exprs.is_empty() {
                let fn_key = checker.function.unwrap_or(usize::MAX);
                let pending = std::mem::take(&mut checker.local_refinement_exprs);
                let fn_const_params = newtype::const_params_from_strings(&checker.type_parameters);
                for (local_id, ty_expr, local_ty, span) in pending {
                    let resolved = checker.inference.resolve(&local_ty);
                    let shape = newtype::extract_refinement_shape(
                        &ty_expr,
                        &resolved,
                        checker.module,
                        checker.names,
                        &fn_const_params,
                    )?;
                    if !shape.is_none() {
                        checker
                            .local_refinements
                            .insert((fn_key, local_id), (shape, span));
                    }
                }
            }
            references = std::mem::take(&mut checker.reference_borrows);
            let coverage = checker.check_coverage()?;
            if function.origin.module == ModuleOrigin::User {
                function_warnings.extend(coverage);
                let shorthand_fields: BTreeSet<(Option<usize>, usize)> =
                    checker.shorthand_fields.iter().copied().collect();
                function_warnings.extend(warnings::unused_locals(
                    &function,
                    function_names,
                    &shorthand_fields,
                ));
                function_warnings.extend(warnings::unreachable_statements(&function));
                function_warnings.append(&mut checker.shadowing_warnings);
                function_warnings.append(&mut checker.contract_warnings);
                if self.names.root_user_modules.contains(&function.module) {
                    function_warnings.append(&mut checker.range_warnings);
                }
            }
            if function.name == "$entry" {
                entry_result(&mut function.body, self.names, self.classes, &self.types);
                function.signature.result = function.body.ty.clone();
            }
            function.constraints.extend(checker.constraints.clone());
            function.members = checker.members.clone();
            Ok(())
        })();
        let name_use = std::mem::take(&mut checker.name_uses);
        let compounds = checker.take_compound_meta();
        let error = checked.err().map(|error| {
            function.body = TypedExpr::error(function.span);
            let id = self
                .names
                .functions
                .get(&function.qualified_name())
                .map_or(usize::MAX, |info| info.id);
            self.classes.derived_error(id, error)
        });
        (
            function,
            name_use,
            function_warnings,
            error,
            references,
            compounds,
        )
    }
}

/// F08 Phase 3: the versions of a `@cpu` function run with different instruction sets, which
/// pass vectors wider than 128 bits in different registers. No such vector may cross its
/// signature, and it calls no function value that passes one; named functions that pass one
/// get versions of their own.
fn validate_cpu_functions(module: &CheckedModule) -> Result<(), Diagnostic> {
    let types = module.types();
    for function in module
        .functions
        .iter()
        .filter(|function| function.origin.cpu != 0)
    {
        let signature = &function.signature;
        if signature
            .parameters
            .iter()
            .chain([&signature.result])
            .any(|ty| ty.holds_wide_vector(&types))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::CpuFunctionWideVectorBoundary,
                "a '@cpu' function cannot take or return a SIMD vector wider than 128 bits, also inside a record, union, tuple, or fixed-length array; pass a slice or return a scalar",
                function.span,
            ));
        }
        let mut pending = vec![&function.body];
        while let Some(expression) = pending.pop() {
            if let TypedExprKind::Call(callee, _) = &expression.kind
                && !matches!(callee.kind, TypedExprKind::Function(_))
                && let Type::Function(parameters, result) = &callee.ty
                && parameters
                    .iter()
                    .chain([result.as_ref()])
                    .any(|ty| ty.holds_wide_vector(&types))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::CpuFunctionWideVectorBoundary,
                    "a '@cpu' function cannot call a function value that takes or returns a SIMD vector wider than 128 bits; call a named function",
                    expression.span,
                ));
            }
            expression.try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// Callback externs run only through direct calls with every argument, and each
/// callback argument names a top-level user function: no lambda, local, partial
/// application, generic function, std function, or extern. The host gets a
/// static C function pointer, so nothing needs a context or a lifetime.
/// W20: validates every `ZString.literal` occurrence before constant folding so `const` strings,
/// variables, `$` string interpolations, function values, and interior U+0000 literals are rejected.
fn validate_zstring_literals(functions: &[CheckedFunction]) -> Result<(), Diagnostic> {
    let is_zstr_lit = |expr: &TypedExpr| {
        matches!(
            &expr.kind,
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::ZStringLiteral
        )
    };
    for function in functions {
        let mut pending = vec![&function.body];
        while let Some(expr) = pending.pop() {
            if let TypedExprKind::Call(callee, arguments) = &expr.kind
                && is_zstr_lit(callee)
            {
                let [argument] = arguments.as_slice() else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ZstringLiteralArgument,
                        "'ZString.literal' must be called directly with one string literal argument",
                        expr.span,
                    ));
                };
                let TypedExprKind::String(StringLiteral::Utf16(units)) = &argument.kind else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ZstringLiteralArgument,
                        "'ZString.literal' requires a plain string literal without interpolation; use 'ZString.of' for dynamic strings",
                        argument.span,
                    ));
                };
                if units.contains(&0) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ZstringLiteralInteriorNul,
                        "string literal passed to 'ZString.literal' contains U+0000, which cannot appear inside a NUL-terminated string",
                        argument.span,
                    ));
                }
                continue;
            }
            if is_zstr_lit(expr) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ZstringLiteralArgument,
                    "'ZString.literal' must be called directly with a string literal argument and cannot be used as a function value",
                    expr.span,
                ));
            }
            expr.try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// M02 spec 7: the argument of `ObjC.literal` is one string literal without interpolation
/// (`E1005` `objc_literal_argument`), as that of `ZString.literal` is. A use that is not a
/// direct call is reported by `validate_objc_builtins`.
fn validate_objc_literals(functions: &[CheckedFunction]) -> Result<(), Diagnostic> {
    for function in functions {
        let mut pending = vec![&function.body];
        while let Some(expr) = pending.pop() {
            if let TypedExprKind::Call(callee, arguments) = &expr.kind
                && matches!(
                    &callee.kind,
                    TypedExprKind::Function(FunctionRef::Builtin(instance))
                        if instance.builtin == Builtin::ObjcLiteral
                )
                && let [argument] = arguments.as_slice()
                && !matches!(argument.kind, TypedExprKind::String(_))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::ObjcLiteralArgument,
                    "'ObjC.literal' requires a plain string literal without interpolation; a text that is known only at run time needs a call of NSString",
                    argument.span,
                ));
            }
            expr.try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// M01: checks every use of the built-in module `ObjC`: each function is called directly, its
/// type arguments are Objective-C object types, the target of an upcast is an ancestor of the
/// argument's class, and the argument of `ObjC.sel` is a string literal that is a selector.
/// A program that names no `ObjC` function passes without a diagnostic.
fn validate_objc_builtins(
    functions: &[CheckedFunction],
    objc: &crate::objc::ObjcClasses,
    statics: &BTreeMap<usize, StaticData>,
    types: &TypeContext<'_>,
) -> Result<(), Diagnostic> {
    let objc_builtin = |expr: &TypedExpr| match &expr.kind {
        TypedExprKind::Function(FunctionRef::Builtin(instance)) if instance.builtin.is_objc() => {
            Some(instance.clone())
        }
        _ => None,
    };
    let class_of = |ty: &Type, builtin: Builtin, span: Span| -> Result<String, Diagnostic> {
        match ty {
            Type::Handle(name, kind) if kind.objc() => Ok(name.to_string()),
            _ => Err(Diagnostic::of(
                DiagnosticKind::ObjcTargetNotClass,
                format!(
                    "'{}' works on Objective-C objects: an extern class or 'ObjC.Object'; {} is not one",
                    builtin.name(),
                    ty.display(types)
                ),
                span,
            )),
        }
    };
    for function in functions {
        let mut pending = vec![&function.body];
        while let Some(expr) = pending.pop() {
            if let TypedExprKind::Call(callee, arguments) = &expr.kind
                && let Some(instance) = objc_builtin(callee)
            {
                let builtin = instance.builtin;
                if builtin == Builtin::ObjcSetState {
                    let [key, object] = arguments.as_slice() else {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ObjcBuiltinNotCalled,
                            "'ObjC.set_state' takes two arguments: the Anchor token and a borrow of the object",
                            expr.span,
                        ));
                    };
                    let valid = matches!(
                        &instance.types[0],
                        Type::Handle(name, kind) if kind.objc() && objc.ivar_root(name).is_some()
                    );
                    if !valid {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ObjcStateTargetNotExportClass,
                            format!(
                                "'ObjC.set_state' stores state on an 'extern class export' (or a class derived from one); {} is not one",
                                instance.types[0].display(types)
                            ),
                            object.span,
                        ));
                    }
                    pending.push(key);
                    pending.push(object);
                    continue;
                }
                if builtin == Builtin::ObjcBlock {
                    let [fn_arg, key_arg] = arguments.as_slice() else {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ObjcBuiltinNotCalled,
                            "'ObjC.block' must be called directly with two arguments: a top-level function and an i64 Anchor token",
                            expr.span,
                        ));
                    };
                    if let Type::Function(params, ret) = &instance.types[1]
                        && !params.iter().any(Type::contains_unknown)
                        && !ret.contains_unknown()
                        && !crate::abi::objc_block_signature(params, ret, types)
                    {
                        return Err(objc_block_type_error(&instance.types[1], types, expr.span));
                    }
                    pending.push(fn_arg);
                    pending.push(key_arg);
                    continue;
                }
                if builtin == Builtin::ObjcCopyBlock {
                    let [arg] = arguments.as_slice() else {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ObjcBuiltinNotCalled,
                            "'ObjC.dup_block' takes one argument",
                            expr.span,
                        ));
                    };
                    if !instance.types[0].contains_unknown() {
                        match &instance.types[0] {
                            Type::Function(params, ret) => {
                                if !crate::abi::objc_block_signature(params, ret, types) {
                                    return Err(objc_block_type_error(
                                        &instance.types[0],
                                        types,
                                        expr.span,
                                    ));
                                }
                            }
                            other => {
                                return Err(objc_block_not_function_error(other, types, expr.span));
                            }
                        }
                    }
                    pending.push(arg);
                    continue;
                }
                if builtin == Builtin::ObjcCallBlock {
                    let expected_arity = match &instance.types[0] {
                        Type::Function(params, ret) => {
                            if !params.iter().any(Type::contains_unknown)
                                && !ret.contains_unknown()
                                && !crate::abi::objc_block_signature(params, ret, types)
                            {
                                return Err(objc_block_type_error(
                                    &instance.types[0],
                                    types,
                                    expr.span,
                                ));
                            }
                            1 + params.len()
                        }
                        other if !other.contains_unknown() => {
                            return Err(objc_block_not_function_error(other, types, expr.span));
                        }
                        _ => 0,
                    };
                    if expected_arity == 0
                        || arguments.len() != expected_arity
                        || matches!(expr.ty, Type::Function(..))
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ObjcBlockNotCalled,
                            "'ObjC.call' must be called directly with the borrowed Block and all its arguments; it cannot be used as a function value or applied in part",
                            expr.span,
                        ));
                    }
                    pending.extend(arguments.iter());
                    continue;
                }
                let [argument] = arguments.as_slice() else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ObjcBuiltinNotCalled,
                        format!("'{}' takes one argument", builtin.name()),
                        expr.span,
                    ));
                };
                match builtin {
                    Builtin::ObjcRetain => {
                        class_of(&instance.types[0], builtin, argument.span)?;
                    }
                    Builtin::ObjcUpcast | Builtin::ObjcUpcastOwned => {
                        let from = class_of(&instance.types[0], builtin, argument.span)?;
                        let to = class_of(&instance.types[1], builtin, expr.span)?;
                        if objc.protocols.contains_key(&to) {
                            if !objc.conforms_to_protocol(&from, &to) {
                                return Err(Diagnostic::of(
                                    DiagnosticKind::ObjcNotConforming,
                                    format!(
                                        "'{}' converts to a protocol declared with 'with': {} does not declare conformance to {}",
                                        builtin.name(),
                                        instance.types[0].display(types),
                                        instance.types[1].display(types)
                                    ),
                                    expr.span,
                                ));
                            }
                        } else if !objc.is_ancestor(&to, &from) {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ObjcNotSuperclass,
                                format!(
                                    "'{}' converts to a base class: {} is not {} or a class of its declared chain of bases; use 'ObjC.downcast' for a checked cast",
                                    builtin.name(),
                                    instance.types[1].display(types),
                                    instance.types[0].display(types)
                                ),
                                expr.span,
                            ));
                        }
                    }
                    Builtin::ObjcDowncast => {
                        class_of(&instance.types[0], builtin, argument.span)?;
                        let target = class_of(&instance.types[1], builtin, expr.span)?;
                        // M05: no class of the runtime tells a caught object from another one.
                        if target == crate::syntax::OBJC_EXCEPTION {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ObjcTargetNotClass,
                                "'ObjC.downcast' converts to an extern class or 'ObjC.Object'; an 'ObjC.Exception' is made only by an exception boundary, which declares its result as 'Result<R, ObjC.Exception>'",
                                expr.span,
                            ));
                        }
                        if objc.protocols.contains_key(&target) {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ObjcTargetNotClass,
                                format!(
                                    "'ObjC.downcast' converts to an extern class or 'ObjC.Object'; {} is an extern protocol",
                                    instance.types[1].display(types)
                                ),
                                expr.span,
                            ));
                        }
                    }
                    // M23: the class of the weak reference.
                    Builtin::ObjcWeak | Builtin::ObjcLoadWeak | Builtin::ObjcCopyWeak => {
                        class_of(&instance.types[0], builtin, argument.span)?;
                    }
                    Builtin::ObjcSel => {
                        let Some(selector) = constant_string(argument, statics) else {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ObjcSelectorNotConstant,
                                "'ObjC.sel' takes a selector that the compiler knows: a string literal without interpolation or a 'const' string",
                                argument.span,
                            ));
                        };
                        objc_selector(&selector, argument.span)?;
                        continue;
                    }
                    // M02 spec 7: the expected type is the class that the runtime knows as
                    // NSString, a class of its declared chain of bases, or `ObjC.Object`. The
                    // argument was checked before the constants were folded.
                    Builtin::ObjcLiteral => {
                        let target = &instance.types[0];
                        let allowed = match target {
                            Type::Handle(name, kind) if kind.objc() => {
                                &**name == crate::syntax::OBJC_OBJECT
                                    || objc.classes.values().any(|class| {
                                        class.runtime_name == "NSString"
                                            && objc.is_ancestor(name, &class.name)
                                    })
                            }
                            _ => false,
                        };
                        if !allowed {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ObjcLiteralType,
                                format!(
                                    "'ObjC.literal' makes a constant NSString: the expected type is the extern class whose runtime name is NSString, one of its bases, or 'ObjC.Object', not {}; a derived class such as NSMutableString needs a call of its own",
                                    target.display(types)
                                ),
                                expr.span,
                            ));
                        }
                        continue;
                    }
                    _ => unreachable!("is_objc lists the builtins of ObjC"),
                }
                pending.push(argument);
                continue;
            }
            if let Some(instance) = objc_builtin(expr) {
                if instance.builtin == Builtin::ObjcCallBlock {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ObjcBlockNotCalled,
                        "'ObjC.call' must be called directly with the borrowed Block and all its arguments; it cannot be used as a function value or applied in part",
                        expr.span,
                    ));
                }
                return Err(Diagnostic::of(
                    DiagnosticKind::ObjcBuiltinNotCalled,
                    format!(
                        "'{}' must be called directly with its argument; it cannot be used as a function value",
                        instance.builtin.name()
                    ),
                    expr.span,
                ));
            }
            expr.try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// M23: the first `T` of an `ObjC.Weak<T>` in `ty` that is not an Objective-C object type: in
#[path = "check/ffi_objc_com.rs"]
mod ffi_objc_com;
pub(crate) use ffi_objc_com::constant_string;
use ffi_objc_com::*;
#[cfg(test)]
pub(crate) fn is_builtin_class(name: &str) -> bool {
    polymorph::BUILTIN_CLASSES.contains(&name)
}

pub(crate) fn polymorph_dispatch_positions(class_name: &str, arity: usize) -> &'static [usize] {
    polymorph::dispatch_positions(class_name, arity)
}

/// Whether no record, extern type, or type alias may be named `name` (`E1001`):
/// primitive and SIMD type names, `_`, the built-in `Array` and `Vec`,
/// and the built-in type classes. `tsuzuri bindgen` renames generated types with it.
pub fn reserved_type_name(name: &str) -> bool {
    crate::numeric::primitive(name).is_some()
        || crate::numeric::fixed_point_bits(name).is_some()
        || matches!(name, "_" | "Array" | "Vec" | "FnPtr" | "Rc" | "Arc")
        || polymorph::BUILTIN_CLASSES.contains(&name)
}

/// Checks the type parameters that a record or union declares.
fn body_mentions_const_param(expr: &TypedExpr) -> bool {
    if matches!(expr.kind, TypedExprKind::ConstParam(_)) {
        return true;
    }
    let mut found = false;
    let _ = expr.try_for_each_child(&mut |child| {
        if found || body_mentions_const_param(child) {
            found = true;
        }
        Ok(())
    });
    found
}

fn declared_parameters(
    kind: &str,
    name: &str,
    parameters: &[Ident],
) -> Result<Vec<String>, Diagnostic> {
    let mut declared: Vec<String> = Vec::new();
    for parameter in parameters {
        if matches!(parameter.text.as_str(), "_" | "#_" | "#?_") {
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidTypeParameterName,
                format!("'_ cannot name a {kind} type parameter; use a variable such as 'a"),
                parameter.span,
            ));
        }
        let const_bare = parameter
            .text
            .strip_prefix("#?")
            .or_else(|| parameter.text.strip_prefix('#'));
        let duplicate = declared.contains(&parameter.text)
            || const_bare.is_some_and(|bare| {
                declared.iter().any(|existing| {
                    existing
                        .strip_prefix("#?")
                        .or_else(|| existing.strip_prefix('#'))
                        == Some(bare)
                })
            });
        if duplicate {
            return Err(Diagnostic::of(
                DiagnosticKind::DuplicateTypeParameter,
                format!(
                    "duplicate {} in {kind} '{name}'; give each parameter a distinct name",
                    parameter_name(&parameter.text)
                ),
                parameter.span,
            ));
        }
        declared.push(parameter.text.clone());
    }
    Ok(declared)
}

/// A declared parameter in diagnostics: `type parameter 'a`, `length parameter N`, or `const parameter B`.
fn parameter_name(text: &str) -> String {
    if let Some(flag) = text.strip_prefix("#?") {
        format!("const parameter {flag}")
    } else if let Some(length) = text.strip_prefix('#') {
        format!("length parameter {length}")
    } else {
        format!("type parameter '{text}")
    }
}

/// A length name in a declaration that is neither a declared length parameter nor a constant.
fn undeclared_length(kind: &str, name: &str, length: &str, span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::UndeclaredLengthParameter,
        format!(
            "length '{length}' is not declared by {kind} '{name}'; add 'const {length}: i64' in angle brackets after the name, or define an 'i64' constant '{length}'"
        ),
        span,
    )
}

fn starts_uppercase(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_uppercase())
}

/// Registers union type names, then their cases. A case shares its module's
/// value namespace with functions, and its type namespace with records and
/// unions, so a `Module.Name` path never has two meanings in one module.
fn collect_unions(
    declarations: &[(&str, &UnionDecl)],
    names: &mut Names,
    diagnostics: &mut Diagnostics,
) -> Result<(), Diagnostic> {
    for (id, (module, union)) in declarations.iter().enumerate() {
        if diagnostics.is_full() {
            break;
        }
        let registered = (|| {
            let name = &union.name;
            if !starts_uppercase(&name.text) {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeNameCase,
                    format!(
                        "union type '{}' must start with an uppercase ASCII letter",
                        name.text
                    ),
                    name.span,
                ));
            }
            let qualified = format!("{module}.{}", name.text);
            if *module == anonymous_union::MODULE {
                // A24: only the tables by id. No name table holds the synthesized declarations
                // or their cases, so no lookup, suggestion or listing can find them.
                names.union_names.push(qualified);
                names.union_arities.push(union.parameters.len());
                names
                    .union_lengths
                    .push(vec![false; union.parameters.len()].into());
                return Ok(());
            }
            if matches!(name.text.as_str(), "Array" | "Vec" | "FnPtr" | "Rc" | "Arc")
                || polymorph::BUILTIN_CLASSES.contains(&name.text.as_str())
                || names.records.contains_key(&qualified)
                || names.unions.contains_key(&qualified)
                || names.handles.contains_key(&qualified)
            {
                return Err(names.duplicate_decl(&qualified, name));
            }
            names.decl_spans.insert(qualified.clone(), name.span);
            names.unions.insert(
                qualified.clone(),
                NameInfo {
                    id,
                    name: qualified.clone(),
                    module: (*module).to_owned(),
                    visibility: union.visibility,
                },
            );
            names.union_names.push(qualified.clone());
            names
                .union_aliases
                .entry(name.text.clone())
                .or_default()
                .push(qualified);
            names.union_arities.push(union.parameters.len());
            names.union_lengths.push(
                union
                    .parameters
                    .iter()
                    .map(|parameter| parameter.text.starts_with('#'))
                    .collect(),
            );
            Ok(())
        })();
        if let Err(error) = registered {
            diagnostics.push(error);
        }
    }
    diagnostics.check()?;
    for (id, (module, union)) in declarations.iter().enumerate() {
        if *module == anonymous_union::MODULE {
            continue;
        }
        for (case, declaration) in union.cases.iter().enumerate() {
            if diagnostics.is_full() {
                break;
            }
            let registered = (|| {
                let name = &declaration.name;
                if !starts_uppercase(&name.text) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::UnionCaseNameCase,
                        format!(
                            "union case '{}' must start with an uppercase ASCII letter; lowercase names in patterns bind variables",
                            name.text
                        ),
                        name.span,
                    ));
                }
                if let Some(first) = union.cases[..case]
                    .iter()
                    .find(|other| other.name.text == name.text)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::DuplicateUnionCase,
                        format!(
                            "duplicate case '{}' in union '{}'; give each case a distinct name",
                            name.text, union.name.text
                        ),
                        name.span,
                    )
                    .related(
                        RelatedRole::FirstDefinedHere,
                        "first defined here",
                        first.name.span,
                    ));
                }
                let qualified = format!("{module}.{}", name.text);
                if matches!(name.text.as_str(), "Array" | "Vec" | "FnPtr" | "Rc" | "Arc")
                    || names.records.contains_key(&qualified)
                    || names.unions.contains_key(&qualified)
                    || names.handles.contains_key(&qualified)
                    || names.cases.contains_key(&qualified)
                {
                    return Err(names.duplicate_decl(&qualified, name));
                }
                names.decl_spans.insert(qualified.clone(), name.span);
                names.cases.insert(
                    qualified.clone(),
                    CaseInfo {
                        info: NameInfo {
                            id,
                            name: qualified.clone(),
                            module: (*module).to_owned(),
                            visibility: union.visibility,
                        },
                        case,
                        has_payload: declaration.payload.is_some(),
                    },
                );
                names
                    .case_aliases
                    .entry(name.text.clone())
                    .or_default()
                    .push(qualified);
                Ok(())
            })();
            if let Err(error) = registered {
                diagnostics.push(error);
            }
        }
        if diagnostics.is_full() {
            break;
        }
    }
    diagnostics.check()
}

/// Resolves the payload types of a union declaration.
#[allow(clippy::type_complexity)]
fn check_union(
    module: &str,
    union: &UnionDecl,
    names: &Names,
) -> Result<
    (
        CheckedUnion,
        Vec<(usize, crate::refinement::RefinementShape)>,
    ),
    Diagnostic,
> {
    let name = &union.name.text;
    let qualified = format!("{module}.{name}");
    let parameters = declared_parameters("union", name, &union.parameters)?;
    let regions::RecordRegions {
        count: region_count,
        fields: case_regions,
        targets: case_targets,
    } = regions::union_regions(union)?;
    let mut used = BTreeSet::new();
    let mut cases = Vec::new();
    let mut case_refinements = Vec::new();
    for (case_idx, case) in union.cases.iter().enumerate() {
        let Some(expression) = &case.payload else {
            cases.push((case.name.text.clone(), None));
            continue;
        };
        reject_field_constraints(expression, module, names, "union")?;
        let ty = resolve_type(expression, module, names)?;
        if union.visibility == Visibility::Public {
            validate_public_type(expression, module, ("union", &qualified), names)?;
        }
        polymorph::bounded_type(&ty, expression.span)?;
        for variable in polymorph::variables(&ty) {
            if !parameters.contains(&variable) {
                if let Some(length) = variable.strip_prefix('#') {
                    return Err(undeclared_length("union", name, length, expression.span));
                }
                return Err(Diagnostic::of(
                    DiagnosticKind::UndeclaredTypeVariable,
                    format!(
                        "type variable '{variable} is not declared by union '{name}'; add it in angle brackets after the union name, as in 'union {name}<'{variable}> = ...'"
                    ),
                    expression.span,
                ));
            }
            used.insert(variable);
        }
        if union.regions.is_empty() && ty.contains_reference() {
            return Err(Diagnostic::of(
                DiagnosticKind::BorrowedUnionPayload,
                "union payloads are owned values unless the union declares a named region, as in 'union Name {r} = ...'",
                expression.span,
            ));
        }
        newtype::collect_refined_const_params(expression, &union.parameters, &mut used);
        let union_const_params = newtype::const_params_from_idents(&union.parameters);
        let shape =
            newtype::extract_refinement_shape(expression, &ty, module, names, &union_const_params)?;
        if !shape.is_none() {
            case_refinements.push((case_idx, shape));
        }
        cases.push((case.name.text.clone(), Some(ty)));
    }
    if let Some(parameter) = union
        .parameters
        .iter()
        .find(|parameter| !used.contains(&parameter.text))
    {
        return Err(Diagnostic::of(
            DiagnosticKind::UnusedTypeParameter,
            format!(
                "{} is not used by any case payload; remove it or add a payload that mentions it",
                parameter_name(&parameter.text)
            ),
            parameter.span,
        ));
    }
    Ok((
        CheckedUnion {
            name: qualified,
            visibility: union.visibility,
            origin: names.origin(module),
            parameters,
            cases,
            span: union.name.span,
            user_drop: false,
            region_count,
            case_regions,
            exclusive_regions: 0,
            case_targets,
            region_targets: vec![0; if region_count >= 2 { region_count } else { 0 }],
            size: None,
            recursive: Default::default(),
            facts: Default::default(),
            payload_niche: None,
        },
        case_refinements,
    ))
}

fn resolve_type(expression: &TypeExpr, module: &str, names: &Names) -> Result<Type, Diagnostic> {
    resolve_type_with_kinds(expression, module, names, &BTreeMap::new())
}

fn is_fnptr_type_name(name: &str) -> bool {
    let name = name
        .strip_prefix(crate::stdlib::NAMESPACE)
        .and_then(|rest| rest.strip_prefix("::"))
        .unwrap_or(name);
    name == "FnPtr"
}

/// Whether an applied type name is a builtin type constructor rather than a declaration:
/// `Vec`, `FnPtr`, or a shared pointer such as `Rc` or `Arc.Weak` (C10).
pub(crate) fn builtin_type_head(name: &str) -> bool {
    name == "Vec" || is_fnptr_type_name(name) || SharedKind::named(name).is_some()
}

fn resolve_type_with_kinds(
    expression: &TypeExpr,
    module: &str,
    names: &Names,
    kinds: &BTreeMap<String, usize>,
) -> Result<Type, Diagnostic> {
    let resolve = |ty: &TypeExpr| resolve_type_with_kinds(ty, module, names, kinds);
    Ok(match &expression.kind {
        TypeExprKind::Regions(inner, _) | TypeExprKind::Quantified(_, inner) => resolve(inner)?,
        TypeExprKind::Refined(refined) => resolve(&refined.base)?,
        TypeExprKind::Dyn(dyn_type) => resolve_dyn(dyn_type, module, names)?,
        TypeExprKind::Apply(head, args) if head.text.starts_with('\'') => {
            let variable = &head.text[1..];
            if kinds.get(variable) != Some(&args.len()) || args.is_empty() {
                return Err(Diagnostic::of(
                    DiagnosticKind::ConstructorVariableKindAnnotation,
                    "type constructor variable requires a matching explicit class kind annotation",
                    head.span,
                ));
            }
            Type::Application(
                Box::new(Type::Variable(variable.into())),
                args.iter().map(resolve).collect::<Result<_, _>>()?,
            )
        }
        TypeExprKind::Apply(head, args) if head.text == "Vec" => {
            let [element] = &**args else {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeArgumentCount,
                    "Vec expects exactly one element type",
                    expression.span,
                ));
            };
            Type::Vec(Box::new(resolve(element)?))
        }
        TypeExprKind::Apply(head, args) if is_fnptr_type_name(&head.text) => {
            let [inner] = &**args else {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeArgumentCount,
                    "FnPtr expects exactly one function type, as in 'FnPtr<i64 -> i64>'",
                    expression.span,
                ));
            };
            Type::FnPtr(Box::new(Type::normalize_fnptr_inner(resolve(inner)?)))
        }
        TypeExprKind::Named(name) if is_fnptr_type_name(name) => {
            return Err(Diagnostic::of(
                DiagnosticKind::TypeArgumentCount,
                "FnPtr expects exactly one function type, as in 'FnPtr<i64 -> i64>'",
                expression.span,
            ));
        }
        TypeExprKind::Apply(head, args) if SharedKind::named(&head.text).is_some() => {
            let kind = SharedKind::named(&head.text).expect("checked by the guard");
            let [value] = &**args else {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeArgumentCount,
                    format!(
                        "{} expects exactly one value type, as in '{}<i64>'",
                        kind.name(),
                        kind.name()
                    ),
                    expression.span,
                ));
            };
            Type::Shared(Box::new(resolve(value)?), kind)
        }
        TypeExprKind::Named(name) if SharedKind::named(name).is_some() => {
            let kind = SharedKind::named(name).expect("checked by the guard");
            return Err(Diagnostic::of(
                DiagnosticKind::TypeArgumentCount,
                format!(
                    "{} expects exactly one value type, as in '{}<i64>'",
                    kind.name(),
                    kind.name()
                ),
                expression.span,
            ));
        }
        TypeExprKind::Named(name) if crate::numeric::fixed_point_bits(name).is_some() => {
            let bits = crate::numeric::fixed_point_bits(name).unwrap();
            let max_s = crate::numeric::fixed_point_max_scale(bits);
            return Err(Diagnostic::of(
                DiagnosticKind::FixedPointScaleArity,
                format!(
                    "type '{name}' requires one scale argument '{name}<S>' with S in 0..={max_s}"
                ),
                expression.span,
            ));
        }
        TypeExprKind::Named(name) => {
            match crate::numeric::primitive(name).filter(|ty| !ty.is_fixed_point()) {
                Some(ty) => ty,
                // `bigint` names the standard arbitrary-precision integer.
                None if name == "bigint" => {
                    names.std_type("BigInt", "BigInt", Box::default(), expression.span)?
                }
                None => {
                    let named = names.named_type(module, name, expression.span)?;
                    record_arity(names, named, name, 0, expression.span).map_err(|error| {
                        if matches!(named, NamedType::Alias(_)) {
                            error
                        } else {
                            error.recode(DiagnosticKind::MissingTypeArguments)
                        }
                    })?;
                    match named {
                        NamedType::Record(info) => Type::Record(info.id, Box::default()),
                        NamedType::Union(info) => Type::Union(info.id, Box::default()),
                        NamedType::Handle(info) => {
                            // M01: `ObjC.Object` is bound to its thread, like a class that is not
                            // `sync`, and makes the `pinned` analysis run. A std signature that borrows
                            // one (M12: `Gpu.surface`) does not: a program holds such a value only
                            // through its own Objective-C declarations, which count.
                            if info.name == crate::syntax::OBJC_OBJECT
                                && names.origin(module) != ModuleOrigin::Std
                            {
                                names
                                    .objc_object_used
                                    .store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                            // M05: object values exist without a declared class.
                            if info.name == crate::syntax::OBJC_EXCEPTION {
                                names
                                    .objc_exception_used
                                    .store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                            if info.name == crate::syntax::COM_IUNKNOWN {
                                names
                                    .com_iunknown_used
                                    .store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                            Type::Handle(info.name.as_str().into(), names.handle_kinds[info.id])
                        }
                        NamedType::Alias(_) => {
                            let expanded = expand_type_aliases(expression, module, names)?;
                            let ty = resolve(&expanded)?;
                            polymorph::bounded_type(&ty, expression.span)?;
                            ty
                        }
                    }
                }
            }
        }
        TypeExprKind::Apply(head, args) => {
            if let Some(bits) = crate::numeric::fixed_point_bits(&head.text) {
                let max_s = crate::numeric::fixed_point_max_scale(bits);
                let [scale_arg] = &**args else {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FixedPointScaleArity,
                        format!(
                            "type '{}' requires one scale argument '{}<S>' with S in 0..={max_s}",
                            head.text, head.text
                        ),
                        expression.span,
                    ));
                };
                let scale = resolve_fixed_scale(scale_arg, bits, module, names, expression.span)?;
                return Ok(Type::FixedPoint(bits, Box::new(scale)));
            }
            if crate::numeric::primitive(&head.text).is_some_and(|ty| !ty.is_fixed_point()) {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeArgumentCount,
                    format!(
                        "type '{}' takes no type arguments; remove the arguments after it",
                        head.text
                    ),
                    expression.span,
                ));
            }
            match names.type_head(module, head)? {
                // `Add<'a>` constrains its argument; `Classes::inline_constraints` records the constraint.
                TypeHead::Class => {
                    let [ty] = &**args else {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ClassConstraintArity,
                            format!(
                                "type class '{}' constrains exactly one type, as in '{}<'a>'",
                                head.text, head.text
                            ),
                            expression.span,
                        ));
                    };
                    resolve(ty)?
                }
                TypeHead::Type(named) => {
                    record_arity(names, named, &head.text, args.len(), expression.span)?;
                    if matches!(named, NamedType::Alias(_)) {
                        let expanded = expand_type_aliases(expression, module, names)?;
                        let ty = resolve(&expanded)?;
                        polymorph::bounded_type(&ty, expression.span)?;
                        return Ok(ty);
                    }
                    let lengths: &[bool] = match named {
                        NamedType::Record(info) => &names.record_lengths[info.id],
                        NamedType::Union(info) => &names.union_lengths[info.id],
                        _ => &[],
                    };
                    let mut args: Vec<Type> = args
                        .iter()
                        .enumerate()
                        .map(|(index, arg)| {
                            resolve_argument(
                                arg,
                                lengths.get(index).copied().unwrap_or(false),
                                module,
                                names,
                                kinds,
                            )
                        })
                        .collect::<Result<_, _>>()?;
                    if let NamedType::Record(info) = named
                        && info.name == "ObjC.Block"
                        && let [inner] = args.as_mut_slice()
                    {
                        *inner = Type::normalize_fnptr_inner(inner.clone());
                    }
                    match named {
                        NamedType::Record(info) => Type::Record(info.id, args.into_boxed_slice()),
                        NamedType::Union(info) => Type::Union(info.id, args.into_boxed_slice()),
                        // `record_arity` rejected the arguments of an extern type.
                        NamedType::Handle(_) => unreachable!("extern types take no arguments"),
                        NamedType::Alias(_) => unreachable!(),
                    }
                }
            }
        }
        TypeExprKind::Variable(name) => {
            if kinds.get(name).is_some_and(|arity| *arity > 0) {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeConstructorNotApplied,
                    "a type constructor must be fully applied in a value type",
                    expression.span,
                ));
            }
            Type::Variable(name.clone())
        }
        TypeExprKind::Reference(ty, mutable) => match &ty.kind {
            TypeExprKind::ArrayView(element) if *mutable => {
                Type::Reference(Box::new(Type::ArrayView(Box::new(resolve(element)?))), true)
            }
            _ => Type::Reference(Box::new(resolve(ty)?), *mutable),
        },
        TypeExprKind::Own(_) => {
            return Err(Diagnostic::of(
                DiagnosticKind::MisplacedOwnConvention,
                "'own' is only valid on the type of a parameter in a 'def' signature",
                expression.span,
            ));
        }
        TypeExprKind::Mut(_) => {
            return Err(Diagnostic::of(
                DiagnosticKind::MisplacedMutConvention,
                "'mut' is only valid on the type of a parameter in a 'def' signature",
                expression.span,
            ));
        }
        TypeExprKind::Pure(inner) => {
            let mut ty = if let TypeExprKind::Function(parameters, result) = &inner.kind {
                Type::function_with_conventions(
                    parameters.iter().map(resolve).collect::<Result<_, _>>()?,
                    resolve(result)?,
                    Vec::new(),
                    true,
                )
            } else {
                resolve(inner)?
            };
            let Type::Function(parameters, _) = &mut ty else {
                return Err(Diagnostic::of(
                    DiagnosticKind::PureOnNonFunctionType,
                    "'pure' qualifies a function type; write 'pure (T -> U)'",
                    expression.span,
                ));
            };
            std::sync::Arc::make_mut(parameters).pure = true;
            ty
        }
        TypeExprKind::ArrayView(_) => {
            return Err(Diagnostic::of(
                DiagnosticKind::UnsizedSliceTypePosition,
                "'[T..]' is only valid directly after 'ref mut'; write 'ref mut [T..]' for an exclusive slice, 'ref [T]' for a shared slice, or '[T]' for an owned array",
                expression.span,
            ));
        }
        TypeExprKind::Array(element) => Type::Array(Box::new(resolve(element)?)),
        TypeExprKind::FixedArray(element, length) => {
            let element = resolve(element)?;
            Type::FixedArray(
                Box::new(element),
                Box::new(resolve_length(length, module, names, expression.span)?),
            )
        }
        TypeExprKind::Length(length) => {
            return Err(Diagnostic::of(
                DiagnosticKind::LengthUsedAsType,
                format!(
                    "expected a type, found the length {length}; a length belongs in '[T; N]' or a length parameter 'const N: i64'"
                ),
                expression.span,
            ));
        }
        TypeExprKind::ConstExpr(_) => {
            return Err(Diagnostic::of(
                DiagnosticKind::LengthUsedAsType,
                "expected a type, found a constant expression; a constant expression belongs in '[T; (N + 1)]' or a 'const' parameter",
                expression.span,
            ));
        }
        TypeExprKind::List(element) => Type::List(Box::new(resolve(element)?)),
        TypeExprKind::Tuple(elements) => {
            Type::Tuple(elements.iter().map(resolve).collect::<Result<_, _>>()?)
        }
        TypeExprKind::Function(parameters, result) => Type::function(
            parameters.iter().map(resolve).collect::<Result<_, _>>()?,
            resolve(result)?,
        ),
        TypeExprKind::AnonymousUnion(members) => anonymous_union::canonicalize(
            members.iter().map(resolve).collect::<Result<_, _>>()?,
            names,
            expression.span,
        )?,
    })
}

/// The type of `dyn` and its classes (A14): `Copy` and `Send` become markers, and every other
/// name must be a type class. The classes are sorted, so their order in the source never matters.
#[inline(never)]
fn resolve_dyn(expression: &DynTypeExpr, module: &str, names: &Names) -> Result<Type, Diagnostic> {
    let mut classes = BTreeSet::new();
    let (mut copy, mut send) = (false, false);
    for name in &expression.classes {
        let Some(key) = names.class(module, &name.text, name.span)? else {
            let kind = if names.named_type(module, &name.text, name.span).is_ok() {
                format!("'{}' is not a type class", name.text)
            } else {
                format!("unknown type class '{}'", name.text)
            };
            return Err(Diagnostic::of(
                DiagnosticKind::DynNeedsTypeClass,
                format!("{kind}; dyn needs a type class such as dyn Shapes.Shape"),
                name.span,
            ));
        };
        match key {
            "Copy" => copy = true,
            "Send" => send = true,
            key => {
                classes.insert(Box::<str>::from(key));
            }
        }
    }
    Ok(Type::Dyn(Box::new(DynType {
        classes: classes.into_iter().collect(),
        copy,
        send,
        borrowed: expression.borrowed,
    })))
}

/// A type argument, or the length argument of a length parameter `const N: i64` (A16 Phase 2).
fn resolve_argument(
    argument: &TypeExpr,
    length: bool,
    module: &str,
    names: &Names,
    kinds: &BTreeMap<String, usize>,
) -> Result<Type, Diagnostic> {
    if length {
        return resolve_length(argument, module, names, argument.span);
    }
    resolve_type_with_kinds(argument, module, names, kinds)
}

/// The length of `[T; N]` or a length argument (A16, A45): a literal, any compile-time `i64`
/// `const` binding, a parenthesized constant integer expression, or a length parameter `#N`.
fn resolve_length(
    expression: &TypeExpr,
    module: &str,
    names: &Names,
    span: Span,
) -> Result<Type, Diagnostic> {
    let resolved = match &expression.kind {
        TypeExprKind::Length(length) => {
            if *length > MAX_FIXED_ARRAY_LENGTH {
                return Err(Diagnostic::of(
                    DiagnosticKind::FixedArrayTooLong,
                    format!(
                        "fixed array length {length} exceeds {MAX_FIXED_ARRAY_LENGTH} elements; use '[T]' for larger arrays"
                    ),
                    span,
                ));
            }
            return Ok(Type::Length(*length));
        }
        TypeExprKind::Variable(name) if name.starts_with("#?") => {
            let stripped = &name[2..];
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidLengthConstant,
                format!("const parameter '{stripped}' has type 'bool', expected 'i64'"),
                expression.span,
            ));
        }
        TypeExprKind::Variable(name) if name.starts_with('#') => {
            return Ok(Type::Variable(name.clone()));
        }
        TypeExprKind::Named(name) => match names.const_scalar(module, name, expression.span) {
            Some((_, Some(const_type_expr::ConstScalarValue::I64(val)))) => {
                if val < 0 {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InvalidLengthConstant,
                        format!(
                            "constant '{name}' evaluates to {val}, which is negative; a fixed array length must be at least 0"
                        ),
                        expression.span,
                    ));
                }
                let length = val as u64;
                if length > MAX_FIXED_ARRAY_LENGTH {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FixedArrayTooLong,
                        format!(
                            "fixed array length {length} exceeds {MAX_FIXED_ARRAY_LENGTH} elements; use '[T]' for larger arrays"
                        ),
                        span,
                    ));
                }
                return Ok(Type::Length(length));
            }
            Some((_, Some(const_type_expr::ConstScalarValue::Bool(_)) | None)) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidLengthConstant,
                    format!(
                        "constant '{name}' cannot be a length; a length constant must have type 'i64'"
                    ),
                    expression.span,
                ));
            }
            None if crate::numeric::primitive(name).is_some()
                || crate::numeric::fixed_point_bits(name).is_some()
                || name == "bigint"
                || names.named_type(module, name, expression.span).is_ok() =>
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeUsedAsLength,
                    format!("expected a length, found the type '{name}'"),
                    expression.span,
                ));
            }
            None if !name.contains(['.', ':']) => {
                return Ok(Type::Variable(format!("#{name}")));
            }
            None => {
                return Err(Diagnostic::of(
                    DiagnosticKind::UnknownLengthConstant,
                    format!(
                        "unknown constant '{name}'; a length is an integer literal, an 'i64' constant, or a length parameter"
                    ),
                    expression.span,
                ));
            }
        },
        TypeExprKind::ConstExpr(expr) => const_type_expr::resolve_expr_in_type(
            expr,
            const_type_expr::ExpectedConstSort::I64,
            module,
            names,
            0,
        )?,
        // In `<...>`, `(A * B)` parses through `type_expr()` as `Tuple([A, B])`; treat `*` as
        // multiplication when in a length parameter position.
        TypeExprKind::Tuple(factors) if factors.len() >= 2 => {
            let mut acc = resolve_length(&factors[0], module, names, span)?;
            for factor in &factors[1..] {
                let rhs = resolve_length(factor, module, names, span)?;
                acc = higher_kinds::apply(
                    Type::Variable("#=b:mul".into()),
                    vec![acc, rhs].into_boxed_slice(),
                );
            }
            acc
        }
        _ => {
            return Err(Diagnostic::of(
                DiagnosticKind::ExpectedLength,
                "expected a length, such as '3', an 'i64' constant, '(N + 1)', or a length parameter 'N'",
                expression.span,
            ));
        }
    };
    const_type_expr::check_immediate_trap(&resolved, expression.span)?;
    if let Some(val) = const_type_expr::concrete_i64(&resolved) {
        if val < 0 {
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidLengthConstant,
                format!(
                    "fixed array length evaluates to {val}, which is negative; a fixed array length must be at least 0"
                ),
                expression.span,
            ));
        }
        let length = val as u64;
        if length > MAX_FIXED_ARRAY_LENGTH {
            return Err(Diagnostic::of(
                DiagnosticKind::FixedArrayTooLong,
                format!(
                    "fixed array length {length} exceeds {MAX_FIXED_ARRAY_LENGTH} elements; use '[T]' for larger arrays"
                ),
                span,
            ));
        }
        return Ok(Type::Length(length));
    }
    Ok(resolved)
}

/// D15: resolves the scale argument `S` of `fix64<S>` (`0..=18`) or `fix128<S>` (`0..=38`).
fn resolve_fixed_scale(
    expression: &TypeExpr,
    bits: u16,
    module: &str,
    names: &Names,
    span: Span,
) -> Result<Type, Diagnostic> {
    let max_s = crate::numeric::fixed_point_max_scale(bits);
    let resolved = match &expression.kind {
        TypeExprKind::Length(s) => {
            if *s > max_s {
                return Err(Diagnostic::of(
                    DiagnosticKind::FixedPointScaleOutOfRange,
                    format!(
                        "scale {s} is out of range for fix{bits}<S>; expected S in 0..={max_s}"
                    ),
                    span,
                ));
            }
            return Ok(Type::Length(*s));
        }
        TypeExprKind::Variable(name) if name.starts_with("#?") => {
            let stripped = &name[2..];
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidLengthConstant,
                format!("const parameter '{stripped}' has type 'bool', expected 'i64'"),
                expression.span,
            ));
        }
        TypeExprKind::Variable(name) if name.starts_with('#') => {
            return Ok(Type::Variable(name.clone()));
        }
        TypeExprKind::Named(name) => match names.const_scalar(module, name, expression.span) {
            Some((_, Some(const_type_expr::ConstScalarValue::I64(val)))) => {
                if val < 0 || (val as u64) > max_s {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FixedPointScaleOutOfRange,
                        format!(
                            "scale {val} is out of range for fix{bits}<S>; expected S in 0..={max_s}"
                        ),
                        span,
                    ));
                }
                return Ok(Type::Length(val as u64));
            }
            Some((_, Some(const_type_expr::ConstScalarValue::Bool(_)) | None)) => {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidLengthConstant,
                    format!(
                        "constant '{name}' cannot be a scale; a scale constant must have type 'i64'"
                    ),
                    expression.span,
                ));
            }
            None if crate::numeric::primitive(name).is_some()
                || crate::numeric::fixed_point_bits(name).is_some()
                || name == "bigint"
                || names.named_type(module, name, expression.span).is_ok() =>
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeUsedAsLength,
                    format!("expected a scale integer, found the type '{name}'"),
                    expression.span,
                ));
            }
            None if !name.contains(['.', ':']) => {
                return Ok(Type::Variable(format!("#{name}")));
            }
            None => {
                return Err(Diagnostic::of(
                    DiagnosticKind::UnknownLengthConstant,
                    format!(
                        "unknown constant '{name}'; a scale is an integer literal, an 'i64' constant, or a parameter 'const S: i64'"
                    ),
                    expression.span,
                ));
            }
        },
        TypeExprKind::ConstExpr(expr) => const_type_expr::resolve_expr_in_type(
            expr,
            const_type_expr::ExpectedConstSort::I64,
            module,
            names,
            0,
        )?,
        TypeExprKind::Tuple(factors) if factors.len() >= 2 => {
            let mut acc = resolve_fixed_scale(&factors[0], bits, module, names, span)?;
            for factor in &factors[1..] {
                let rhs = resolve_fixed_scale(factor, bits, module, names, span)?;
                acc = higher_kinds::apply(
                    Type::Variable("#=b:mul".into()),
                    vec![acc, rhs].into_boxed_slice(),
                );
            }
            acc
        }
        _ => {
            return Err(Diagnostic::of(
                DiagnosticKind::FixedPointScaleOutOfRange,
                format!(
                    "invalid scale for fix{bits}<S>; expected a non-negative integer in 0..={max_s}"
                ),
                span,
            ));
        }
    };
    const_type_expr::check_immediate_trap(&resolved, expression.span)?;
    if let Some(val) = const_type_expr::concrete_i64(&resolved) {
        if val < 0 || (val as u64) > max_s {
            return Err(Diagnostic::of(
                DiagnosticKind::FixedPointScaleOutOfRange,
                format!("scale {val} is out of range for fix{bits}<S>; expected S in 0..={max_s}"),
                span,
            ));
        }
        return Ok(Type::Length(val as u64));
    }
    Ok(resolved)
}

fn record_arity(
    names: &Names,
    named: NamedType<'_>,
    name: &str,
    found: usize,
    span: Span,
) -> Result<(), Diagnostic> {
    let expected = match named {
        NamedType::Record(info) => names.record_arities[info.id],
        NamedType::Union(info) => names.union_arities[info.id],
        NamedType::Alias(info) => names.type_aliases[&info.name].1.parameters.len(),
        NamedType::Handle(_) => 0,
    };
    if expected == found {
        return Ok(());
    }
    let message = if expected == 0 {
        format!(
            "type '{name}' takes no type arguments, found {found}; remove the arguments after it"
        )
    } else {
        format!(
            "type '{name}' expects {expected} type argument{}, found {found}; write comma-separated types in '<...>' after the name",
            if expected == 1 { "" } else { "s" }
        )
    };
    let kind = if matches!(named, NamedType::Alias(_)) {
        DiagnosticKind::AliasArgumentCount
    } else {
        DiagnosticKind::TypeArgumentCount
    };
    Err(Diagnostic::of(kind, message, span))
}

fn expand_type_aliases(
    expression: &TypeExpr,
    module: &str,
    names: &Names,
) -> Result<TypeExpr, Diagnostic> {
    TypeAliasExpansion {
        names,
        active: Vec::new(),
        nodes: 0,
    }
    .expand(expression, module, 0)
}

struct TypeAliasExpansion<'a> {
    names: &'a Names,
    active: Vec<String>,
    nodes: usize,
}

const MAX_ALIAS_EXPANSION_NODES: usize = 4096;

impl TypeAliasExpansion<'_> {
    fn expand(
        &mut self,
        expression: &TypeExpr,
        module: &str,
        depth: usize,
    ) -> Result<TypeExpr, Diagnostic> {
        self.nodes += 1;
        if depth > MAX_NESTING || self.nodes > MAX_ALIAS_EXPANSION_NODES {
            return Err(Diagnostic::of(
                DiagnosticKind::TypeAliasExpansionLimit,
                "type alias expansion exceeds the compiler limit; simplify the aliases",
                expression.span,
            ));
        }
        let kind = match &expression.kind {
            TypeExprKind::Apply(head, args)
                if builtin_type_head(&head.text) || head.text.starts_with('\'') =>
            {
                TypeExprKind::Apply(
                    head.clone(),
                    args.iter()
                        .map(|arg| self.expand(arg, module, depth + 1))
                        .collect::<Result<_, _>>()?,
                )
            }
            TypeExprKind::Apply(head, args)
                if crate::numeric::fixed_point_bits(&head.text).is_some() =>
            {
                TypeExprKind::Apply(
                    head.clone(),
                    self.arguments(args, &[true], module, depth)?.into(),
                )
            }
            TypeExprKind::Named(name)
                if crate::numeric::primitive(name).is_none()
                    && crate::numeric::fixed_point_bits(name).is_none()
                    && name != "bigint" =>
            {
                let named = self.names.named_type(module, name, expression.span)?;
                if let NamedType::Alias(info) = named {
                    return self.alias(info, &[], module, expression.span, depth);
                }
                TypeExprKind::Named(key_path(&named.info().name))
            }
            TypeExprKind::Apply(head, args) if crate::numeric::primitive(&head.text).is_none() => {
                let (name, lengths) = match self.names.type_head(module, head)? {
                    TypeHead::Type(NamedType::Alias(info)) => {
                        return self.alias(info, args, module, expression.span, depth);
                    }
                    TypeHead::Type(named) => (
                        named.info().name.clone(),
                        self.names.length_parameters(named),
                    ),
                    TypeHead::Class => (
                        self.names
                            .class(module, &head.text, head.span)?
                            .expect("a classified class has a resolved name")
                            .to_owned(),
                        Vec::new(),
                    ),
                };
                TypeExprKind::Apply(
                    Box::new(Ident {
                        text: key_path(&name),
                        span: head.span,
                        provenance: head.provenance,
                    }),
                    self.arguments(args, &lengths, module, depth)?.into(),
                )
            }
            TypeExprKind::Reference(inner, mutable) => {
                TypeExprKind::Reference(Box::new(self.expand(inner, module, depth + 1)?), *mutable)
            }
            TypeExprKind::Own(inner) => {
                TypeExprKind::Own(Box::new(self.expand(inner, module, depth + 1)?))
            }
            TypeExprKind::Mut(inner) => {
                TypeExprKind::Mut(Box::new(self.expand(inner, module, depth + 1)?))
            }
            TypeExprKind::Pure(inner) => {
                TypeExprKind::Pure(Box::new(self.expand(inner, module, depth + 1)?))
            }
            TypeExprKind::Regions(inner, regions) => TypeExprKind::Regions(
                Box::new(self.expand(inner, module, depth + 1)?),
                regions.clone(),
            ),
            TypeExprKind::Quantified(regions, inner) => TypeExprKind::Quantified(
                regions.clone(),
                Box::new(self.expand(inner, module, depth + 1)?),
            ),
            TypeExprKind::Array(inner) => {
                TypeExprKind::Array(Box::new(self.expand(inner, module, depth + 1)?))
            }
            TypeExprKind::ArrayView(inner) => {
                TypeExprKind::ArrayView(Box::new(self.expand(inner, module, depth + 1)?))
            }
            TypeExprKind::FixedArray(element, length) => TypeExprKind::FixedArray(
                Box::new(self.expand(element, module, depth + 1)?),
                Box::new(self.length(length, module)),
            ),
            TypeExprKind::Dyn(dyn_type) if !self.active.is_empty() => {
                let mut resolved = dyn_type.clone();
                for class in &mut resolved.classes {
                    if let Some(key) = self.names.class(module, &class.text, class.span)? {
                        class.text = key_path(key);
                    }
                }
                TypeExprKind::Dyn(resolved)
            }
            TypeExprKind::List(inner) => {
                TypeExprKind::List(Box::new(self.expand(inner, module, depth + 1)?))
            }
            TypeExprKind::Tuple(elements) => TypeExprKind::Tuple(
                elements
                    .iter()
                    .map(|element| self.expand(element, module, depth + 1))
                    .collect::<Result<_, _>>()?,
            ),
            // A24: without this arm an alias inside a member, as in `(Meters | string)`, would
            // stay unexpanded and unknown.
            TypeExprKind::AnonymousUnion(members) => TypeExprKind::AnonymousUnion(
                members
                    .iter()
                    .map(|member| self.expand(member, module, depth + 1))
                    .collect::<Result<_, _>>()?,
            ),
            TypeExprKind::Function(parameters, result) => TypeExprKind::Function(
                parameters
                    .iter()
                    .map(|parameter| self.expand(parameter, module, depth + 1))
                    .collect::<Result<_, _>>()?,
                Box::new(self.expand(result, module, depth + 1)?),
            ),
            TypeExprKind::Refined(refined) => {
                let base = self.expand(&refined.base, module, depth + 1)?;
                let mut predicate = refined.predicate.clone();
                if !self.active.is_empty() {
                    let mut shadowed = BTreeSet::new();
                    shadowed.insert(refined.binder.text.clone());
                    if let Some(active_name) = self.active.last()
                        && let Some((_, alias)) = self.names.type_aliases.get(active_name)
                    {
                        for p in &alias.parameters {
                            if let Some(cname) = p
                                .text
                                .strip_prefix("#?")
                                .or_else(|| p.text.strip_prefix('#'))
                            {
                                shadowed.insert(cname.to_owned());
                            }
                        }
                    }
                    const_type_expr::substitute_constants_except(
                        &mut predicate,
                        module,
                        self.names,
                        &shadowed,
                    );
                }
                TypeExprKind::Refined(Box::new(crate::syntax::RefinedTypeExpr {
                    binder: refined.binder.clone(),
                    base,
                    predicate,
                }))
            }
            _ => expression.kind.clone(),
        };
        Ok(TypeExpr {
            kind,
            span: expression.span,
        })
    }

    fn alias(
        &mut self,
        info: &NameInfo,
        args: &[TypeExpr],
        module: &str,
        span: Span,
        depth: usize,
    ) -> Result<TypeExpr, Diagnostic> {
        record_arity(
            self.names,
            NamedType::Alias(info),
            &info.name,
            args.len(),
            span,
        )?;
        let arguments = self.arguments(
            args,
            &self.names.length_parameters(NamedType::Alias(info)),
            module,
            depth,
        )?;
        if self.active.contains(&info.name) {
            return Err(Diagnostic::of(
                DiagnosticKind::CyclicTypeAlias,
                format!(
                    "cyclic type alias '{}'; remove the recursive alias reference",
                    self.names.type_spelling(&info.name)
                ),
                span,
            ));
        }
        self.active.push(info.name.clone());
        let alias = &self.names.type_aliases[&info.name].1;
        let result = self.expand(&alias.target, &info.module, depth + 1);
        self.active.pop();
        let mut result = result?;
        let substitutions = alias
            .parameters
            .iter()
            .map(|parameter| parameter.text.clone())
            .zip(arguments)
            .collect();
        self.substitute(&mut result, &substitutions, depth)?;
        Ok(result)
    }

    /// GD82: replaces constant names in a length, scale, or length argument written in an alias
    /// body with their scalar values evaluated in `module`, before `substitute` runs.
    fn length(&self, expression: &TypeExpr, module: &str) -> TypeExpr {
        if self.active.is_empty() {
            return expression.clone();
        }
        let kind = match &expression.kind {
            TypeExprKind::Named(name) => {
                if let Some((_, Some(value))) =
                    self.names.const_scalar(module, name, expression.span)
                {
                    match value {
                        const_type_expr::ConstScalarValue::I64(n) if n >= 0 => {
                            TypeExprKind::Length(n as u64)
                        }
                        _ => TypeExprKind::ConstExpr(Box::new(const_type_expr::scalar_to_expr(
                            value,
                            expression.span,
                        ))),
                    }
                } else {
                    expression.kind.clone()
                }
            }
            TypeExprKind::ConstExpr(expr) => {
                let mut cloned = expr.clone();
                const_type_expr::substitute_constants(&mut cloned, module, self.names);
                TypeExprKind::ConstExpr(cloned)
            }
            TypeExprKind::Tuple(factors) => TypeExprKind::Tuple(
                factors
                    .iter()
                    .map(|factor| self.length(factor, module))
                    .collect(),
            ),
            _ => expression.kind.clone(),
        };
        TypeExpr {
            kind,
            span: expression.span,
        }
    }

    /// Expands type arguments; a length argument (A16) resolves constants in its declaring module
    /// when expanding an alias body (GD82).
    fn arguments(
        &mut self,
        args: &[TypeExpr],
        lengths: &[bool],
        module: &str,
        depth: usize,
    ) -> Result<Vec<TypeExpr>, Diagnostic> {
        args.iter()
            .enumerate()
            .map(|(index, arg)| {
                if lengths.get(index).copied().unwrap_or(false) {
                    Ok(self.length(arg, module))
                } else {
                    self.expand(arg, module, depth + 1)
                }
            })
            .collect()
    }

    fn substitute(
        &mut self,
        expression: &mut TypeExpr,
        substitutions: &BTreeMap<String, TypeExpr>,
        depth: usize,
    ) -> Result<(), Diagnostic> {
        self.nodes += 1;
        if depth > MAX_NESTING || self.nodes > MAX_ALIAS_EXPANSION_NODES {
            return Err(Diagnostic::of(
                DiagnosticKind::TypeAliasExpansionLimit,
                "type alias expansion exceeds the compiler limit; simplify the aliases",
                expression.span,
            ));
        }
        let empty = BTreeMap::new();
        let substitutions = if let TypeExprKind::Variable(name) = &expression.kind
            && let Some(argument) = substitutions.get(name)
        {
            *expression = argument.clone();
            &empty
        } else if let TypeExprKind::Named(name) = &expression.kind
            && let Some(argument) = substitutions.get(&format!("#{name}"))
        {
            // The alias's length parameter `const N: i64` is written `N` (A16).
            *expression = argument.clone();
            &empty
        } else if let TypeExprKind::ConstExpr(expr) = &mut expression.kind {
            const_type_expr::substitute_alias_in_expr(expr, substitutions, &mut self.nodes)?;
            &empty
        } else if let TypeExprKind::Refined(refined) = &mut expression.kind {
            // Substitute base normally, and substitute const arguments inside the refinement
            // predicate while respecting the refinement binder scope (and alpha-renaming to avoid
            // capturing a caller const parameter of the same name).
            self.substitute(&mut refined.base, substitutions, depth + 1)?;
            if !substitutions.is_empty() {
                let binder_key = format!("#{}", refined.binder.text);
                let bool_key = format!("#?{}", refined.binder.text);
                let mut pred_subs: BTreeMap<String, TypeExpr> = substitutions
                    .iter()
                    .filter(|(k, _)| *k != &binder_key && *k != &bool_key)
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !pred_subs.is_empty() {
                    let binder_name = &refined.binder.text;
                    let captured = pred_subs.values().any(|arg| match &arg.kind {
                        TypeExprKind::Named(n) => n == binder_name,
                        TypeExprKind::ConstExpr(e) => {
                            let mut found = false;
                            e.visit(&mut |sub| {
                                if let ExprKind::Name(id) = &sub.kind
                                    && &id.text == binder_name
                                {
                                    found = true;
                                }
                            });
                            found
                        }
                        _ => false,
                    });
                    if captured {
                        let fresh = format!("$ref${}", self.nodes);
                        refined.predicate =
                            newtype::rename_expr_ident(&refined.predicate, binder_name, &fresh);
                        refined.binder.text = fresh;
                    }
                    const_type_expr::substitute_alias_in_expr(
                        &mut refined.predicate,
                        &pred_subs,
                        &mut self.nodes,
                    )?;
                    pred_subs.clear();
                }
            }
            return Ok(());
        } else {
            substitutions
        };
        let children: Vec<&mut TypeExpr> = match &mut expression.kind {
            TypeExprKind::Apply(_, args) => args.iter_mut().collect(),
            TypeExprKind::Regions(inner, _)
            | TypeExprKind::Own(inner)
            | TypeExprKind::Mut(inner)
            | TypeExprKind::Pure(inner)
            | TypeExprKind::Quantified(_, inner)
            | TypeExprKind::Reference(inner, _)
            | TypeExprKind::Array(inner)
            | TypeExprKind::ArrayView(inner)
            | TypeExprKind::List(inner) => vec![inner],
            TypeExprKind::Refined(refined) => vec![&mut refined.base],
            TypeExprKind::FixedArray(element, length) => vec![element, length],
            TypeExprKind::Tuple(elements) => elements.iter_mut().collect(),
            TypeExprKind::AnonymousUnion(members) => members.iter_mut().collect(),
            TypeExprKind::Function(parameters, result) => parameters
                .iter_mut()
                .chain(std::iter::once(result.as_mut()))
                .collect(),
            TypeExprKind::Named(_)
            | TypeExprKind::Variable(_)
            | TypeExprKind::Length(_)
            | TypeExprKind::ConstExpr(_)
            | TypeExprKind::Dyn(_) => Vec::new(),
        };
        for child in children {
            self.substitute(child, substitutions, depth + 1)?;
        }
        Ok(())
    }
}

/// Record fields and union payloads describe stored values, so they cannot
/// carry the inline class constraints that function signatures accept.
fn reject_field_constraints(
    expression: &TypeExpr,
    module: &str,
    names: &Names,
    owner: &str,
) -> Result<(), Diagnostic> {
    if names.type_aliases.is_empty() {
        return reject_expanded_field_constraints(expression, module, names, owner);
    }
    let expanded = expand_type_aliases(expression, module, names)?;
    reject_expanded_field_constraints(&expanded, module, names, owner)
}

fn reject_expanded_field_constraints(
    expression: &TypeExpr,
    module: &str,
    names: &Names,
    owner: &str,
) -> Result<(), Diagnostic> {
    let children: Vec<&TypeExpr> = match &expression.kind {
        TypeExprKind::Apply(head, _) if crate::numeric::fixed_point_bits(&head.text).is_some() => {
            Vec::new()
        }
        TypeExprKind::Apply(head, args) => {
            if !builtin_type_head(&head.text)
                && matches!(names.type_head(module, head), Ok(TypeHead::Class))
            {
                let parts = if owner == "union" {
                    "union payloads"
                } else {
                    "record fields"
                };
                return Err(Diagnostic::of(
                    DiagnosticKind::FieldTypeConstraint,
                    format!(
                        "{parts} cannot constrain type parameters; put the constraint on the functions that use the {owner}"
                    ),
                    head.span,
                ));
            }
            args.iter().collect()
        }
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::FixedArray(inner, _)
        | TypeExprKind::List(inner) => vec![inner],
        TypeExprKind::Refined(refined) => vec![&refined.base],
        TypeExprKind::Tuple(elements) => elements.iter().collect(),
        TypeExprKind::AnonymousUnion(members) => members.iter().collect(),
        TypeExprKind::Function(parameters, result) => parameters
            .iter()
            .chain(std::iter::once(result.as_ref()))
            .collect(),
        TypeExprKind::Named(_)
        | TypeExprKind::Variable(_)
        | TypeExprKind::Length(_)
        | TypeExprKind::ConstExpr(_)
        | TypeExprKind::Dyn(_) => Vec::new(),
    };
    children
        .into_iter()
        .try_for_each(|child| reject_expanded_field_constraints(child, module, names, owner))
}

/// The message of a union whose value layout contains itself. A named union reads as its
/// qualified name, as before; an anonymous union (A24) reads as its members, never as the
/// synthesized declaration behind it.
fn recursive_union_layout(ty: &Type, types: &TypeContext<'_>) -> String {
    let name = match ty {
        Type::Union(id, _) if !types.unions[*id].is_anonymous() => types.unions[*id].name.clone(),
        _ => ty.display(types),
    };
    format!("recursive union layout for '{name}'; recursive heap types are not supported in 0.1")
}

fn size_error(span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::ValueLayoutTooLarge,
        format!("value layout exceeds {MAX_VALUE_BYTES} bytes; use smaller value types"),
        span,
    )
}

/// Measures value layouts per concrete type. Non-generic records are
/// measured once when they are declared; a generic record instance is
/// measured when it is used because its size depends on its arguments.
/// Heap elements are visited to reject recursive types, but function,
/// tzroutine body, and reference targets do not belong to the layout.
struct Layouts<'a> {
    types: TypeContext<'a>,
    sizes: BTreeMap<Type, usize>,
    visiting: BTreeSet<Type>,
}

impl<'a> Layouts<'a> {
    fn new(types: TypeContext<'a>) -> Self {
        Self {
            types,
            sizes: BTreeMap::new(),
            visiting: BTreeSet::new(),
        }
    }

    fn record(&mut self, ty: &Type, depth: usize, span: Span) -> Result<usize, Diagnostic> {
        self.types.recursive_checked(ty, span)?;
        let Type::Record(id, args) = ty else {
            unreachable!()
        };
        let record = &self.types.records[*id];
        if let Some(packed) = &record.packed {
            let size = packed.backing.bytes();
            self.sizes.insert(ty.clone(), size);
            return Ok(size);
        }
        if args.is_empty() {
            if let Some(size) = record.size {
                return Ok(size);
            }
        }
        if let Some(size) = self.sizes.get(ty) {
            return Ok(*size);
        }
        let span = if args.is_empty() { record.span } else { span };
        if !self.visiting.insert(ty.clone()) {
            return Err(Diagnostic::of(
                DiagnosticKind::InfiniteRecursiveLayout,
                format!(
                    "recursive value layout for '{}'; recursive heap types are not supported in 0.1",
                    record.name
                ),
                span,
            ));
        }
        if depth > MAX_NESTING {
            return Err(Diagnostic::of(
                DiagnosticKind::LayoutNestingLimit,
                format!("record nesting exceeds {MAX_NESTING}"),
                span,
            ));
        }
        let mut size: usize = 0;
        for field in self.types.record_fields(*id, args) {
            // Substitution can grow types; bound them before measuring.
            polymorph::bounded_type(&field, span)?;
            size = size.saturating_add(self.size(&field, depth + 1, span)?.next_multiple_of(16));
            if size > MAX_VALUE_BYTES {
                return Err(size_error(span));
            }
        }
        self.visiting.remove(ty);
        self.sizes.insert(ty.clone(), size);
        Ok(size)
    }

    /// A union value is its tag and the largest payload: an enum takes one
    /// pointer-sized slot, and payload storage adds 16 tag bytes to the
    /// largest payload rounded up to 16 bytes.
    fn union(&mut self, ty: &Type, depth: usize, span: Span) -> Result<usize, Diagnostic> {
        if self.types.recursive_checked(ty, span)? {
            return Ok(8);
        }
        let Type::Union(id, args) = ty else {
            unreachable!()
        };
        let union = &self.types.unions[*id];
        if args.is_empty() {
            if let Some(size) = union.size {
                return Ok(size);
            }
        }
        if let Some(size) = self.sizes.get(ty) {
            return Ok(*size);
        }
        let span = if args.is_empty() { union.span } else { span };
        if !self.visiting.insert(ty.clone()) {
            return Err(Diagnostic::of(
                DiagnosticKind::InfiniteRecursiveLayout,
                recursive_union_layout(ty, &self.types),
                span,
            ));
        }
        if depth > MAX_NESTING {
            return Err(Diagnostic::of(
                DiagnosticKind::LayoutNestingLimit,
                format!("union nesting exceeds {MAX_NESTING}"),
                span,
            ));
        }
        let mut payload = None;
        for ty in self.types.union_payloads(*id, args).into_iter().flatten() {
            polymorph::bounded_type(&ty, span)?;
            let size = self.size(&ty, depth + 1, span)?;
            payload = Some(payload.unwrap_or(0).max(size));
        }
        let size = payload.map_or(8, |size: usize| {
            16usize.saturating_add(size.next_multiple_of(16))
        });
        if size > MAX_VALUE_BYTES {
            return Err(size_error(span));
        }
        self.visiting.remove(ty);
        self.sizes.insert(ty.clone(), size);
        Ok(size)
    }

    fn size(&mut self, ty: &Type, depth: usize, span: Span) -> Result<usize, Diagnostic> {
        if ty.contains_error() {
            return Ok(0);
        }
        Ok(match ty {
            // A 256-bit vector fills 32 bytes (F08); a mask's packed bits count as a small value.
            Type::Simd(vector) => vector.bytes().max(8),
            Type::Vec(element) => {
                self.size(element, depth, span)?;
                32
            }
            // The value lives in the shared block, which may hold the type being measured (C10).
            Type::Shared(..) => 8,
            Type::Reference(..) if ty.is_descriptor_ref() => 16,
            Type::Record(..) => self.record(ty, depth, span)?,
            Type::Union(..) => self.union(ty, depth, span)?,
            Type::Array(element) | Type::List(element) => {
                self.size(element, depth, span)?;
                16
            }
            // Elements are inline at their own stride, so no per-element rounding (A16, A45); a
            // length parameter counts as empty until specialization substitutes it.
            Type::FixedArray(element, _) => {
                const_type_expr::validate_evaluated_lengths(ty, span)?;
                let length = usize::try_from(ty.fixed_length().unwrap_or(0)).unwrap_or(usize::MAX);
                let elem_bytes = match const_type_expr::fixed_scalar_stride(element) {
                    Some(stride) => stride,
                    None => self.size(element, depth + 1, span)?,
                };
                let size = elem_bytes.saturating_mul(length);
                if size > MAX_VALUE_BYTES {
                    return Err(size_error(span));
                }
                size
            }
            Type::Tuple(elements) => {
                let mut size = 0usize;
                for ty in elements {
                    size =
                        size.saturating_add(self.size(ty, depth + 1, span)?.next_multiple_of(16));
                    if size > MAX_VALUE_BYTES {
                        return Err(size_error(span));
                    }
                }
                size
            }
            Type::Rational(128) => 32,
            Type::Integer(128, _)
            | Type::Binary(128)
            | Type::Decimal(128)
            | Type::FixedPoint(128, _)
            | Type::Rational(64)
            | Type::String
            | Type::Utf8String
            | Type::Dyn(_) => 16,
            Type::Function(..) | Type::Once(_) => 32,
            // Small values conservatively occupy at least one pointer-sized slot.
            _ => 8,
        })
    }
}

/// Validates a type at a construction boundary: value size, deep collection
/// immutability, owned tzroutine results, and record instances whose type
/// arguments would put a reference into a field.
fn validate_size(ty: &Type, types: &TypeContext<'_>, span: Span) -> Result<usize, Diagnostic> {
    if ty.contains_error() {
        return Ok(0);
    }
    // M23: a weak reference is to an Objective-C object, wherever the type writes one.
    if let Some(target) = objc_weak_misuse(ty, types, span)? {
        return Err(objc_weak_target_error(&target, types, span));
    }
    // M04: a Block carries a supported function signature `F`, wherever the type writes one.
    if let Some(diag) = objc_block_misuse(ty, types, span)? {
        return Err(diag);
    }
    // W25 Phase 2: `Com.Iid<I>` requires `I` to be a COM interface.
    if let Some(target) = com_iid_misuse(ty, types, span)? {
        return Err(Diagnostic::of(
            DiagnosticKind::ComTargetNotInterface,
            format!(
                "'Com.Iid' requires a COM interface ('extern interface' or 'Com.IUnknown'), not {}",
                target.display(types)
            ),
            span,
        ));
    }
    Validation {
        layouts: Layouts::new(*types),
        instances: BTreeSet::new(),
    }
    .check(ty, span)
}

struct Validation<'a> {
    layouts: Layouts<'a>,
    instances: BTreeSet<Type>,
}

/// A50: validates every `@packed(U)` record declaration and computes field bit offsets/widths.
fn build_packed_records(
    declarations: &[(&str, &RecordDecl)],
    records: &mut [CheckedRecord],
    unions: &[CheckedUnion],
    diagnostics: &mut Diagnostics,
) {
    let decl_by_name: BTreeMap<String, &RecordDecl> = declarations
        .iter()
        .map(|(module, decl)| (format!("{module}.{}", decl.name.text), *decl))
        .collect();
    let mut built = Vec::new();
    {
        let types = TypeContext { records, unions };
        for (rec_idx, record) in records.iter().enumerate() {
            if diagnostics.is_full() {
                break;
            }
            let Some(decl) = decl_by_name.get(&record.name).copied() else {
                continue;
            };
            let Some((backing, packed_span)) = decl.packed else {
                continue;
            };
            let short = record.name.rsplit('.').next().unwrap_or(&record.name);
            let mut offset = 0u16;
            let mut valid = true;
            let mut has_explicit_mut = false;
            let mut packed_fields = Vec::with_capacity(record.fields.len());
            for (index, (field_name, field_ty)) in record.fields.iter().enumerate() {
                let decl_field = &decl.fields[index];
                if decl_field.mutable {
                    has_explicit_mut = true;
                }
                let max_bits = match field_ty {
                    Type::Integer(bits, _) => *bits,
                    Type::Bool => 1,
                    _ => {
                        let shown = field_ty.display(&types);
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::TypeMismatch,
                            format!(
                                "field '{field_name}' of '@packed({})' record '{short}' has type '{shown}'; '@packed' fields must be an integer type (i8..i128 or i8u..i128u) or bool",
                                backing.name()
                            ),
                            decl_field.ty.span,
                        ));
                        valid = false;
                        continue;
                    }
                };
                let (raw_width, width_span) = match (&decl_field.ty.kind, decl_field.bits) {
                    (TypeExprKind::Length(w), _) => (*w, decl_field.ty.span),
                    (_, Some((w, span))) => (w, span),
                    (_, None) => (u64::from(max_bits), decl_field.ty.span),
                };
                if raw_width == 0 {
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::ValueLayoutTooLarge,
                        format!(
                            "field '{field_name}' of '@packed({})' record '{short}' cannot have 0-bit width; specify between 1 and {max_bits} bits",
                            backing.name()
                        ),
                        width_span,
                    ));
                    valid = false;
                    continue;
                }
                if raw_width > u64::from(max_bits) {
                    let shown = field_ty.display(&types);
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::ValueLayoutTooLarge,
                        format!(
                            "field '{field_name}' of '@packed({})' record '{short}' requests {raw_width} bits, exceeding the {max_bits}-bit width of '{shown}'",
                            backing.name()
                        ),
                        width_span,
                    ));
                    valid = false;
                    continue;
                }
                let width = raw_width as u16;
                packed_fields.push(PackedField {
                    offset,
                    width,
                    mutable: decl_field.mutable,
                });
                offset = offset.saturating_add(width);
            }
            if !valid {
                continue;
            }
            if offset > backing.bits() {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::ValueLayoutTooLarge,
                    format!(
                        "'@packed({})' record '{short}' declares {offset} bits across its fields, exceeding the {}-bit backing integer '{}'",
                        backing.name(),
                        backing.bits(),
                        backing.name()
                    ),
                    packed_span,
                ));
                continue;
            }
            built.push((
                rec_idx,
                PackedLayout {
                    backing,
                    total_bits: offset,
                    has_explicit_mut,
                    fields: packed_fields.into_boxed_slice(),
                },
            ));
        }
    }
    for (rec_idx, layout) in built {
        records[rec_idx].packed = Some(layout);
    }
}

/// W21: validates every `@c_layout` record declaration (even when unused at an ABI boundary).
fn validate_c_layout_records(
    declarations: &[(&str, &RecordDecl)],
    records: &[CheckedRecord],
    types: &TypeContext<'_>,
    diagnostics: &mut Diagnostics,
) {
    let decl_by_name: BTreeMap<String, &RecordDecl> = declarations
        .iter()
        .map(|(module, decl)| (format!("{module}.{}", decl.name.text), *decl))
        .collect();
    for record in records {
        if diagnostics.is_full() {
            break;
        }
        if record.c_layout.is_none() {
            continue;
        }
        let short = record.name.rsplit('.').next().unwrap_or(&record.name);
        if !record.parameters.is_empty() || record.region_count > 0 {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::CLayoutGeneric,
                format!(
                    "'@c_layout' record '{short}' cannot declare type parameters or regions; remove them to give it a fixed C layout"
                ),
                record.span,
            ));
            continue;
        }
        if record.fields.is_empty() {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::CLayoutEmpty,
                format!(
                    "'@c_layout' record '{short}' must declare at least one field; ISO C does not allow empty structs"
                ),
                record.span,
            ));
            continue;
        }
        if record.user_drop {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::CLayoutDrop,
                format!(
                    "'@c_layout' record '{short}' cannot implement 'Drop'; remove the Drop instance or '@c_layout'"
                ),
                record.span,
            ));
            continue;
        }
        let decl = decl_by_name.get(&record.name).copied();
        let mut seen_c_names = BTreeSet::new();
        for (index, (field_name, field_ty)) in record.fields.iter().enumerate() {
            let field_span = decl
                .and_then(|d| d.fields.get(index))
                .map_or(record.span, |f| f.ty.span);
            let c_name = crate::abi::field_name(field_name);
            if !seen_c_names.insert(c_name) {
                diagnostics.push(Diagnostic::of(
                    DiagnosticKind::CLayoutFieldType,
                    format!(
                        "field '{field_name}' of '@c_layout' record '{short}' collides with another field's C name"
                    ),
                    field_span,
                ));
                continue;
            }
            match field_ty {
                // M01: a C struct holds no Objective-C type: nothing would retain or release it.
                _ if crate::abi::reaches_objc(field_ty, types) => {
                    diagnostics.push(objc_position(field_span));
                }
                // W25: a '@c_layout' struct holds no COM interface or 'Com.Iid'.
                _ if crate::abi::reaches_com(field_ty, types) => {
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::ComInterfaceField,
                        format!(
                            "field '{field_name}' of '@c_layout' record '{short}' cannot hold a COM interface or 'Com.Iid'; COM interfaces own reference-counted pointers"
                        ),
                        field_span,
                    ));
                }
                Type::Bool => {
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::CLayoutBoolField,
                        format!(
                            "field '{field_name}' of '@c_layout' record '{short}' is bool, whose C width is 4 bytes as BOOL and 1 byte as _Bool; declare it i32 or i8u"
                        ),
                        field_span,
                    ));
                }
                _ if crate::abi::c_layout_number(field_ty) => {}
                Type::FixedArray(element, _)
                    if field_ty.fixed_length().is_some_and(|length| length > 0) =>
                {
                    if **element == Type::Bool {
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::CLayoutBoolField,
                            format!(
                                "field '{field_name}' of '@c_layout' record '{short}' contains bool, whose C width is 4 bytes as BOOL and 1 byte as _Bool; declare it i32 or i8u"
                            ),
                            field_span,
                        ));
                    } else if !crate::abi::c_layout_number(element) {
                        let shown = field_ty.display(types);
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::CLayoutFieldType,
                            format!(
                                "field '{field_name}' of '@c_layout' record '{short}' has type '{shown}', which has no C layout; fixed-length arrays in '@c_layout' records hold exact-width numbers"
                            ),
                            field_span,
                        ));
                    }
                }
                Type::Record(nested_id, nested_args) => {
                    let nested = &records[*nested_id];
                    if nested.c_layout.is_none() || !nested_args.is_empty() {
                        let nested_short = nested.name.rsplit('.').next().unwrap_or(&nested.name);
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::CLayoutNestedRecord,
                            format!(
                                "field '{field_name}' of '@c_layout' record '{short}' is the record '{nested_short}', which has no '@c_layout'; add '@c_layout' to '{nested_short}'"
                            ),
                            field_span,
                        ));
                    }
                }
                Type::Handle(_, crate::syntax::HandleKind::Copy) => {}
                Type::Handle(hname, _) => {
                    let hshort = hname.rsplit('.').next().unwrap_or(hname);
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::CLayoutOwnedHandleField,
                        format!(
                            "field '{field_name}' of '@c_layout' record '{short}' holds the owning handle '{hshort}'; declare the handle 'extern type copy' if it does not own a resource, or keep the owning handle outside the C struct"
                        ),
                        field_span,
                    ));
                }
                Type::FnPtr(_) => {
                    if !crate::abi::fnptr(field_ty, types) {
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::FnptrSignature,
                            "FnPtr requires a C-callable function signature over scalar, unit, and extern handle types; buffers, records, and nested functions are not supported",
                            field_span,
                        ));
                    }
                }
                Type::Reference(inner, false) if crate::abi::any_zstring(inner, types) => {}
                _ if matches!(
                    crate::abi::nullable(field_ty, types),
                    Some(
                        crate::abi::Nullable::Handle(_)
                            | crate::abi::Nullable::BorrowedZString(_)
                            | crate::abi::Nullable::BorrowedZUtf8String(_)
                    )
                ) => {}
                _ => {
                    let shown = field_ty.display(types);
                    diagnostics.push(Diagnostic::of(
                        DiagnosticKind::CLayoutFieldType,
                        format!(
                            "field '{field_name}' of '@c_layout' record '{short}' has type '{shown}', which has no C layout; use an exact-width number, a fixed-length array of numbers, another '@c_layout' record, an 'extern type copy' handle, 'Maybe' of an extern type, 'FnPtr', or 'ref ZString'"
                        ),
                        field_span,
                    ));
                }
            }
        }
    }
}

/// A13 / A46: the regions of each record and union that hold an exclusive borrow and the regions
/// of the borrows behind each region's references, to a fixed point over nested records and unions.
/// A pass only adds bits, so the loop ends even before layouts reject by-value cycles.
fn mark_exclusive_regions(records: &mut [CheckedRecord], unions: &mut [CheckedUnion]) {
    let bits = |mask: RegionMask| (0..MAX_RECORD_REGIONS).filter(move |bit| mask & (1 << bit) != 0);
    loop {
        let mut changed = false;
        for id in 0..records.len() {
            let record = &records[id];
            let mut exclusive = record.exclusive_regions;
            let mut targets = record.region_targets.clone();
            for (index, (_, ty)) in record.fields.iter().enumerate() {
                let (slots, inner) = match ty {
                    Type::Reference(_, true) => (1, None),
                    Type::Record(inner, _) => (
                        records[*inner].exclusive_regions,
                        Some(records[*inner].region_targets.as_slice()),
                    ),
                    Type::Union(inner, _) => (
                        unions[*inner].exclusive_regions,
                        Some(unions[*inner].region_targets.as_slice()),
                    ),
                    _ => (0, None),
                };
                exclusive |=
                    member_slot_regions(record.region_count, &record.field_regions, index, slots);
                if record.region_count < 2 {
                    continue;
                }
                let masks = &record.field_regions[index];
                for region in bits(masks[0]) {
                    targets[region] |= record.field_targets[index];
                }
                if let Some(inner) = inner
                    && masks.len() >= 2
                    && masks.len() == inner.len()
                {
                    for (slot, inner_targets) in inner.iter().enumerate() {
                        let mapped =
                            bits(*inner_targets).fold(0, |all, target| all | masks[target]);
                        for region in bits(masks[slot]) {
                            targets[region] |= mapped;
                        }
                    }
                }
            }
            if exclusive != record.exclusive_regions || targets != record.region_targets {
                changed = true;
                records[id].exclusive_regions = exclusive;
                records[id].region_targets = targets;
            }
        }
        for id in 0..unions.len() {
            let union = &unions[id];
            let mut exclusive = union.exclusive_regions;
            let mut targets = union.region_targets.clone();
            for (index, (_, ty)) in union.cases.iter().enumerate() {
                let Some(ty) = ty else {
                    continue;
                };
                let (slots, inner) = match ty {
                    Type::Reference(_, true) => (1, None),
                    Type::Record(inner, _) => (
                        records[*inner].exclusive_regions,
                        Some(records[*inner].region_targets.as_slice()),
                    ),
                    Type::Union(inner, _) => (
                        unions[*inner].exclusive_regions,
                        Some(unions[*inner].region_targets.as_slice()),
                    ),
                    _ => (0, None),
                };
                exclusive |=
                    member_slot_regions(union.region_count, &union.case_regions, index, slots);
                if union.region_count < 2 {
                    continue;
                }
                let masks = &union.case_regions[index];
                if let Some(&first) = masks.first() {
                    for region in bits(first) {
                        targets[region] |= union.case_targets[index];
                    }
                }
                if let Some(inner) = inner
                    && masks.len() >= 2
                    && masks.len() == inner.len()
                {
                    for (slot, inner_targets) in inner.iter().enumerate() {
                        let mapped =
                            bits(*inner_targets).fold(0, |all, target| all | masks[target]);
                        for region in bits(masks[slot]) {
                            targets[region] |= mapped;
                        }
                    }
                }
            }
            if exclusive != union.exclusive_regions || targets != union.region_targets {
                changed = true;
                unions[id].exclusive_regions = exclusive;
                unions[id].region_targets = targets;
            }
        }
        if !changed {
            return;
        }
    }
}

/// The regions of an aggregate (`region_count`, `member_regions`) that hold the region slots
/// `slots` of the value of its field or case `index`.
fn member_slot_regions(
    region_count: usize,
    member_regions: &[Vec<RegionMask>],
    index: usize,
    slots: RegionMask,
) -> RegionMask {
    match region_count {
        _ if slots == 0 => 0,
        0 => 0,
        1 => 1,
        _ => {
            let masks = &member_regions[index];
            masks
                .iter()
                .enumerate()
                .filter(|(slot, _)| masks.len() < 2 || slots & (1 << slot) != 0)
                .fold(0, |all, (_, mask)| all | mask)
        }
    }
}

/// A13 / A46: a record field holds an exclusive borrow only as a direct `ref mut {r} T` to data without
/// borrows or as a record or union with exclusive regions; `regions::validate_modules` checks the regions.
fn validate_exclusive_field(
    record: &CheckedRecord,
    index: usize,
    types: &TypeContext<'_>,
    span: Span,
) -> Result<(), Diagnostic> {
    let (name, ty) = &record.fields[index];
    let named_target = record
        .field_targets
        .get(index)
        .is_some_and(|mask| *mask != 0);
    let message = match ty {
        Type::Reference(target, true) if target.carries_loans(types) && !named_target => format!(
            "exclusive borrow field '{name}' must point to data without borrows; store borrowed parts in separate fields, or name the target's region as in 'ref mut {{r}} T {{s}}'"
        ),
        Type::Reference(_, true) => return Ok(()),
        Type::Record(id, _) if types.records[*id].exclusive_regions != 0 => return Ok(()),
        Type::Union(id, _) if types.unions[*id].exclusive_regions != 0 => return Ok(()),
        _ if ty.contains_stored_mutable_reference(types) || ty.reaches_exclusive(types) => {
            "record fields can hold an exclusive reference only as a direct 'ref mut {r} T' field or inside a record or union with named regions; arrays, lists, Vec, tuples, and shared references cannot hold one".to_owned()
        }
        _ => return Ok(()),
    };
    Err(Diagnostic::of(
        DiagnosticKind::ExclusiveBorrowFieldShape,
        message,
        span,
    ))
}

/// A46: a non-recursive union case payload holds an exclusive borrow only as a direct `ref mut {r} T`
/// to data without borrows or as a record or union with exclusive regions.
fn validate_exclusive_case(
    union_id: usize,
    union: &CheckedUnion,
    index: usize,
    types: &TypeContext<'_>,
    span: Span,
) -> Result<(), Diagnostic> {
    let (name, Some(ty)) = &union.cases[index] else {
        return Ok(());
    };
    if union.exclusive_regions != 0 {
        let own_params = union
            .parameters
            .iter()
            .cloned()
            .map(Type::Variable)
            .collect();
        if types.recursive(&Type::Union(union_id, own_params)) {
            let short = union.name.rsplit('.').next().unwrap_or(&union.name);
            return Err(Diagnostic::of(
                DiagnosticKind::ExclusiveBorrowFieldShape,
                format!(
                    "recursive union '{short}' cannot hold exclusive borrows; use shared borrows or keep the exclusive borrow outside the recursive type"
                ),
                span,
            ));
        }
    }
    let named_target = union.case_targets.get(index).is_some_and(|mask| *mask != 0);
    let message = match ty {
        Type::Reference(target, true) if target.carries_loans(types) && !named_target => format!(
            "exclusive borrow payload of case '{name}' must point to data without borrows; name the target's region as in 'ref mut {{r}} T {{s}}'"
        ),
        Type::Reference(_, true) => return Ok(()),
        Type::Record(id, _) if types.records[*id].exclusive_regions != 0 => return Ok(()),
        Type::Union(id, _) if types.unions[*id].exclusive_regions != 0 => return Ok(()),
        _ if ty.contains_stored_mutable_reference(types) || ty.reaches_exclusive(types) => format!(
            "union case '{name}' can hold an exclusive reference only as a direct 'ref mut {{r}} T' payload or inside a record or union with named regions; arrays, lists, Vec, tuples, and shared references cannot hold one"
        ),
        _ => return Ok(()),
    };
    Err(Diagnostic::of(
        DiagnosticKind::ExclusiveBorrowFieldShape,
        message,
        span,
    ))
}

/// A13: why the field `index` of the record instance `owner` cannot hold its substituted type
/// `field`, given the declared type `declared`.
#[inline(never)]
fn instance_field_error(
    owner: &Type,
    record: &CheckedRecord,
    index: usize,
    field: &Type,
    types: &TypeContext<'_>,
) -> Option<String> {
    let (name, declared) = &record.fields[index];
    let named_target = record
        .field_targets
        .get(index)
        .is_some_and(|mask| *mask != 0);
    match (declared, field) {
        (Type::Reference(_, true), Type::Reference(target, true))
            if named_target && target.reaches_exclusive(types) =>
        {
            Some(format!(
                "{} would store exclusive borrows behind the exclusive field '{name}'; the target of a field with a named target region holds shared borrows only",
                owner.display(types)
            ))
        }
        (Type::Reference(_, true), Type::Reference(target, true)) => {
            (!named_target && target.carries_loans(types)).then(|| format!(
                "{} would store borrowed data behind the exclusive field '{name}'; exclusive borrow fields must point to data without borrows",
                owner.display(types)
            ))
        }
        (Type::Record(id, _), _) if types.records[*id].exclusive_regions != 0 => None,
        (Type::Union(id, _), _) if types.unions[*id].exclusive_regions != 0 => None,
        _ if field.contains_stored_mutable_reference(types) || field.reaches_exclusive(types) => {
            Some(format!(
                "{} would store a mutable reference in field '{name}'; use a shared borrow",
                owner.display(types)
            ))
        }
        _ => None,
    }
}

/// A46: why case `index` of the union instance `owner` cannot hold its substituted payload type
/// `payload`, given the declared payload type.
#[inline(never)]
fn instance_case_error(
    owner: &Type,
    union: &CheckedUnion,
    index: usize,
    payload: &Type,
    types: &TypeContext<'_>,
) -> Option<(DiagnosticKind, String)> {
    let (name, Some(declared)) = &union.cases[index] else {
        return None;
    };
    let named_target = union.case_targets.get(index).is_some_and(|mask| *mask != 0);
    match (declared, payload) {
        (Type::Reference(_, true), Type::Reference(target, true))
            if named_target && target.reaches_exclusive(types) =>
        {
            Some((
                DiagnosticKind::ExclusiveBorrowFieldShape,
                format!(
                    "{} would store exclusive borrows behind the exclusive payload of case '{name}'; the target of a payload with a named target region holds shared borrows only",
                    owner.display(types)
                ),
            ))
        }
        (Type::Reference(_, true), Type::Reference(target, true)) => {
            (!named_target && target.carries_loans(types)).then(|| {
                (
                    DiagnosticKind::ExclusiveBorrowFieldShape,
                    format!(
                        "{} would store borrowed data behind the exclusive payload of case '{name}'; exclusive borrow payloads must point to data without borrows",
                        owner.display(types)
                    ),
                )
            })
        }
        (Type::Record(id, _), _) if types.records[*id].exclusive_regions != 0 => None,
        (Type::Union(id, _), _) if types.unions[*id].exclusive_regions != 0 => None,
        _ if union.origin == ModuleOrigin::Std
            && union.name == "Maybe.Maybe"
            && matches!(
                payload,
                Type::Reference(target, true) if !target.reaches_exclusive(types)
            ) =>
        {
            None
        }
        _ if payload.contains_stored_mutable_reference(types)
            || payload.reaches_exclusive(types) =>
        {
            Some((
                DiagnosticKind::UnionPayloadExclusiveBorrow,
                format!(
                    "union payloads cannot store mutable references; {} would store one in case '{name}'; use a shared borrow",
                    owner.display(types)
                ),
            ))
        }
        _ => None,
    }
}

impl Validation<'_> {
    fn check(&mut self, ty: &Type, span: Span) -> Result<usize, Diagnostic> {
        let size = match ty {
            Type::Record(id, args) => {
                // Declared fields were validated with the record; an instance
                // only needs its substituted fields checked, once per call.
                if self.instances.insert(ty.clone()) {
                    let types = self.layouts.types;
                    let record = &types.records[*id];
                    for (index, field) in types.record_fields(*id, args).into_iter().enumerate() {
                        polymorph::bounded_type(&field, span)?;
                        if let Some(message) =
                            instance_field_error(ty, record, index, &field, &types)
                        {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ExclusiveBorrowFieldShape,
                                message,
                                span,
                            ));
                        }
                        self.check(&field, span)?;
                        if (record.has_soa || record.soa_for.is_some())
                            && field.contains_stored_reference(&types)
                        {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ExpectedToken,
                                format!(
                                    "type '{}' instantiates '@soa' record with a borrowed reference; 'Vec' columns require owned elements",
                                    ty.display(&types)
                                ),
                                span,
                            ));
                        }
                    }
                }
                self.layouts.record(ty, 0, span)?
            }
            Type::Union(id, args) => {
                if self.instances.insert(ty.clone()) {
                    let types = self.layouts.types;
                    let union = &types.unions[*id];
                    for (index, payload) in types.union_payloads(*id, args).into_iter().enumerate()
                    {
                        let Some(payload) = payload else {
                            continue;
                        };
                        polymorph::bounded_type(&payload, span)?;
                        if let Some((kind, message)) =
                            instance_case_error(ty, union, index, &payload, &types)
                        {
                            return Err(Diagnostic::of(kind, message, span));
                        }
                        self.check(&payload, span)?;
                    }
                }
                self.layouts.union(ty, 0, span)?
            }
            Type::Tuple(elements) => {
                let mut size = 0usize;
                for ty in elements {
                    size = size.saturating_add(self.check(ty, span)?.next_multiple_of(16));
                }
                size
            }
            Type::Array(element)
            | Type::ArrayView(element)
            | Type::FixedArray(element, _)
            | Type::List(element)
            | Type::Vec(element) => {
                if element.contains_stored_mutable_reference(&self.layouts.types) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::CollectionElementExclusiveBorrow,
                        "array and list elements cannot contain mutable references; collections cannot hold exclusive borrows, so keep exclusive slices in locals or split them with 'Array.split_at_mut'",
                        span,
                    ));
                }
                let element_size = self.check(element, span)?;
                match ty {
                    Type::Vec(_) => 32,
                    Type::FixedArray(..) => {
                        const_type_expr::validate_evaluated_lengths(ty, span)?;
                        let length =
                            usize::try_from(ty.fixed_length().unwrap_or(0)).unwrap_or(usize::MAX);
                        let elem_bytes =
                            const_type_expr::fixed_scalar_stride(element).unwrap_or(element_size);
                        let size = elem_bytes.saturating_mul(length);
                        if size > MAX_VALUE_BYTES {
                            return Err(size_error(span));
                        }
                        size
                    }
                    _ => 16,
                }
            }
            Type::Function(parameters, result) => {
                if parameters.pure {
                    pure_rules::check_function_type(ty, &self.layouts.types, span)?;
                }
                for parameter in parameters.iter() {
                    self.check(parameter, span)?;
                }
                self.check(result, span)?;
                32
            }
            Type::Shared(value, kind) => {
                if value.contains_stored_mutable_reference(&self.layouts.types) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::SharedContainerExclusiveBorrow,
                        format!(
                            "{} cannot hold a mutable reference; its owners only read the shared value, so share the data itself or keep the exclusive borrow in a local",
                            kind.name()
                        ),
                        span,
                    ));
                }
                self.check(value, span)?;
                8
            }
            Type::FnPtr(inner) => {
                if !polymorph::variables(inner).is_empty() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExternSignatureNotConcrete,
                        "FnPtr signatures must be concrete; type variables cannot cross the C callback ABI",
                        span,
                    ));
                }
                if let Type::Function(cb_params, cb_result) = inner.as_ref() {
                    let types = &self.layouts.types;
                    let is_block_form = |t: &Type| {
                        let p = crate::abi::std_maybe_payload(t, types).unwrap_or(t);
                        p.is_objc_block(types)
                            || matches!(p, Type::Reference(i, false) if i.is_objc_block(types))
                    };
                    if cb_params.iter().any(is_block_form) || is_block_form(cb_result) {
                        return Err(objc_position(span));
                    }
                    if crate::abi::reaches_com(inner, types) && !crate::abi::callback(inner, types)
                    {
                        return Err(com_position(span));
                    }
                }
                if !crate::abi::callback(inner, &self.layouts.types) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FnptrSignature,
                        "FnPtr requires a C-callable function signature over scalar, unit, and extern handle types; buffers, records, and nested functions are not supported",
                        span,
                    ));
                }
                8
            }
            Type::Once(result) => {
                if result.contains_stored_reference(&self.layouts.types) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::TaskResultIsReference,
                        "the result of a tzroutine body must be an owned value, not a reference",
                        span,
                    ));
                }
                self.check(result, span)?;
                32
            }
            Type::Reference(value, _) => {
                self.check(value, span)?;
                if ty.is_descriptor_ref() { 16 } else { 8 }
            }
            // The same sizes as `Layouts::size`, which fixed-length arrays multiply (A16).
            Type::Simd(vector) => vector.bytes().max(8),
            Type::Rational(128) => 32,
            Type::Integer(128, _)
            | Type::Binary(128)
            | Type::Decimal(128)
            | Type::FixedPoint(128, _)
            | Type::Rational(64)
            | Type::String
            | Type::Utf8String
            | Type::Dyn(_) => 16,
            _ => 8,
        };
        if size > MAX_VALUE_BYTES {
            Err(size_error(span))
        } else {
            Ok(size)
        }
    }
}

fn expression_path(expression: &Expr) -> Option<(String, &Ident)> {
    let mut names = Vec::new();
    let mut current = expression;
    while let ExprKind::Field(value, field) = &current.kind {
        names.push(field.text.as_str());
        current = value;
    }
    let ExprKind::Name(root) = &current.kind else {
        return None;
    };
    names.push(&root.text);
    names.reverse();
    Some((names.join("."), root))
}

struct ActiveResult {
    union_id: usize,
    arguments: Box<[Type]>,
    cases: BTreeMap<String, usize>,
}

/// A27: the argument hint of a call passed to a `ref T` parameter while its result type is still
/// open. It waits until an argument could see the result (`Checker::settle_argument_hint`).
struct PendingHint {
    expected: Type,
    /// The number of arguments, for `partial_application`.
    passed: usize,
    span: Span,
}

#[derive(Clone, Debug)]
pub(super) enum ReturnScope {
    OutsideFunction,
    ComputationBoundary,
    TryFinally,
    Target(Type),
}

struct DeferredHeapAdapter {
    referents: Vec<Type>,
    constraints: Vec<Constraint>,
}

struct CheckerWatermark {
    inference: polymorph::InferenceWatermark,
    constraints_len: usize,
    members_len: usize,
    scopes_len: usize,
    old_locals_len: usize,
    open_locals_len: usize,
    next_local: usize,
    normal_loop_depth: usize,
    return_scope: ReturnScope,
    computation_depth: usize,
    undecided_borrows_len: usize,
    deferred_heap_adapters_len: usize,
    undecided_compound_targets_len: usize,
    undecided_compound_elements_len: usize,
    compound_assigns_len: usize,
    compound_calls_len: usize,
    compound_blocks_len: usize,
    compound_element_helps_len: usize,
    chained_window_helps_len: usize,
    explicit_rvalue_borrows_len: usize,
    arena_bracket_writes_len: usize,
    scoped_exclusive_lambdas_len: usize,
    exclusive_capture_borrows_len: usize,
    scoped_callback_lambda: bool,
    tuple_assign_arms_len: usize,
    symbolic_borrows_len: usize,
    reference_borrows_len: usize,
    format_specs_len: usize,
    use_bindings_len: usize,
    piped: Option<Type>,
    pipe_topics_len: usize,
    operand_len: usize,
    integer_literals_len: usize,
    float_literals_len: usize,
    families_len: usize,
    coverage_len: usize,
    shadowing_warnings_len: usize,
    shorthand_fields_len: usize,
    shorthand_value_fields_len: usize,
    contract_warnings_len: usize,
    range_warnings_len: usize,
    poisoned: bool,
    recovering: bool,
    recovered_len: usize,
    indexing: bool,
    name_uses_len: usize,
    checked_arithmetic: bool,
    dyn_callee: bool,
    holes_searched: usize,
    call_constraints_len: usize,
    soft_hint_class: Option<usize>,
    in_mut_place_spine: bool,
}

#[derive(Clone)]
struct RecoveryMark {
    scopes: usize,
    pipe_topics: usize,
    normal_loop_depth: usize,
    return_scope: ReturnScope,
    computation_depth: usize,
}

/// A source name that the typed tree does not keep, recorded for the semantic index.
#[derive(Clone, Debug)]
pub(crate) enum NameTarget {
    Function(usize),
    Record(usize),
    Union(usize),
    Field(usize, usize, bool),
    Case(usize, usize),
    /// A later OR-pattern alternative binding an earlier alternative's local.
    Local(usize),
    /// An elided pipe-topic place expression (`lhs |> rhs`, A58/A59/GA02) preserved for semantic indexing.
    ElidedExpr(Box<TypedExpr>),
    /// A written `$` occurrence in a place stage (A58/GA06/GA07): carries `$`'s own type and the
    /// root variable of the place so semantic indexing does not depend on zero-length inner spans.
    PipeTopic {
        ty: Type,
        root: usize,
        single_local: bool,
    },
    Builtin(Builtin),
}

struct Checker<'a> {
    module: &'a str,
    names: &'a Names,
    types: TypeContext<'a>,
    signatures: &'a [Scheme],
    classes: &'a Classes,
    inference: Inference,
    constraints: Vec<Constraint>,
    members: Vec<polymorph::MemberConstraint>,
    type_parameters: Vec<String>,
    active_result: Option<Box<ActiveResult>>,
    scopes: Vec<BTreeMap<String, Local>>,
    /// A21 Phase 6: the locals that hold the `@old` values of the `@ensures` line being checked.
    old_locals: Vec<(Span, Local)>,
    /// A27: the id and the scope key of each local that `bind` gave a type with an open variable,
    /// until `locals_mention` finds the type closed or the local out of scope. A closed type stays
    /// closed (a solved variable stays solved), and a scope entry that has been replaced or popped
    /// never comes back, so the locals left out cannot mention an open result.
    open_locals: Vec<(usize, String)>,
    kinds: BTreeMap<String, usize>,
    next_local: usize,
    normal_loop_depth: usize,
    return_scope: ReturnScope,
    computation_depth: usize,
    /// W38, W43: the expected types of the last expressions that `last_value` is checking. An implicit
    /// body that takes one of them runs directly, as it does for the `unit` it stood for before.
    last_value_hints: Vec<Type>,
    /// GD81: open hints for discarded statement expressions whose value positions hold `$implicit`.
    discarded_do_hints: Vec<Type>,
    /// Operands of keyword `ref` whose type was still unknown; `finish` rejects any that became references.
    undecided_borrows: Vec<(Type, Span)>,
    /// GA47: read-callback adapters whose referent was still open when checked; `finish` enforces
    /// GA29 D8 if the referent later resolves to a heap-owning `Copy` type.
    deferred_heap_adapters: Vec<DeferredHeapAdapter>,
    /// NC20: targets of `op=` whose type was still `Infer` when checked; `finish` rejects non-builtin types.
    pub(super) undecided_compound_targets: Vec<(Type, BinaryOp, Span, Option<String>)>,
    /// NC20: element types of `t[k] op= e` whose type was still `Infer` when checked.
    pub(super) undecided_compound_elements: Vec<(Type, Type, BinaryOp, Span)>,
    /// NC20: recorded built-in `E::Assign` compound-assignment sites.
    compound_assigns: Vec<(CompoundSpanKey, CompoundAssignInfo)>,
    /// NC20: recorded `AddAssign`..`RemAssign` call sites.
    compound_calls: Vec<(CompoundSpanKey, CompoundCallInfo)>,
    /// NC20: recorded §7 block sites.
    compound_blocks: Vec<(CompoundSpanKey, CompoundBlockInfo)>,
    /// NC20: recorded element-projection target borrow helps (`ts[i] += y`).
    compound_element_helps: Vec<(CompoundSpanKey, String)>,
    /// NC20: recorded D14 chained writable window helps.
    chained_window_helps: Vec<(CompoundSpanKey, String)>,
    /// A48: recorded explicit `ref <rvalue>` shared borrow sites.
    explicit_rvalue_borrows: Vec<CompoundSpanKey>,
    /// GD88: recorded bracket-form `Arena` write call spans.
    arena_bracket_writes: Vec<CompoundSpanKey>,
    /// A52: recorded scoped callback lambdas that captured `ref mut`.
    pub(super) scoped_exclusive_lambdas: Vec<CompoundSpanKey>,
    /// A52: recorded `(lambda_span, local_id)` pairs promoted from `let mut` to `ref mut` captures.
    pub(super) exclusive_capture_borrows: Vec<(CompoundSpanKey, usize)>,
    /// A52: true when checking an `ExprKind::Lambda` directly in a scoped callback position.
    pub(super) scoped_callback_lambda: bool,
    /// B14: recorded desugared tuple-assignment arm body spans and their leaf `Assign` spans.
    tuple_assign_arms: Vec<(CompoundSpanKey, BTreeSet<CompoundSpanKey>)>,
    /// A22: each symbolic borrow `&x` with the type of `x`, until `finish` resolves it.
    symbolic_borrows: Vec<(Type, Span)>,
    /// A22: the symbolic borrows whose operand is a reference (`&r`), which `ref r` cannot say.
    reference_borrows: Vec<Span>,
    /// Format specs of interpolation holes; `finish` checks them against the final hole types.
    format_specs: Vec<(Type, FormatSpec)>,
    /// Values of `use` bindings whose `Drop` requirement waits for inference.
    use_bindings: Vec<Span>,
    /// The type of the value that `xs |> f a` passes to the call `f a`.
    piped: Option<Type>,
    /// A58: active pipeline stages binding `$`, innermost last (`Some(place)` for place stages, `None` for bound stages).
    pipe_topics: Vec<Option<TypedExpr>>,
    /// A25: the result positions of the operands that take their sibling's type in the binary
    /// operators being checked, by span and depth (`Checker::operand_results`).
    /// `injected_expression` does not widen an expression found here to an anonymous union.
    operand: Vec<(Span, usize)>,
    /// Spans of unsuffixed integer literals whose type waits for inference.
    integer_literals: Vec<Span>,
    /// Spans of unsuffixed floating-point literals whose type waits for inference.
    float_literals: Vec<Span>,
    /// Builtin result types that wait for a concrete integer argument type.
    families: Vec<polymorph::Family>,
    /// Explicit matches and function guards, in the order the checker reaches
    /// them; `check_coverage` inspects them once inference has finished.
    coverage: Vec<exhaustiveness::MatchCoverage>,
    shadowing_warnings: Vec<Diagnostic>,
    /// GC39: starts of shorthand record pattern field bindings (`{ y }` -> `y: _y`).
    shorthand_fields: Vec<(Option<usize>, usize)>,
    /// GC39: starts of shorthand record literal/update fields (`{ to_string }` -> `to_string: str`).
    shorthand_value_fields: Vec<(Option<usize>, usize)>,
    /// A21: `W1009` for the contract lines of the function being checked.
    contract_warnings: Vec<Diagnostic>,
    /// NC17: `W1014` (`negative_literal_range_bound`, `negative_literal_index`) in the function body.
    range_warnings: Vec<Diagnostic>,
    /// Locals that alias borrowed storage: `for...in` elements, match
    /// subjects bound to such a place, and pattern variables that may view it.
    borrowed: BTreeSet<usize>,
    mutable_locals: BTreeSet<usize>,
    default_reads: BTreeMap<usize, (String, String, bool)>,
    read_value_parameters: BTreeSet<usize>,
    read_conventions: bool,
    checking_derived_newtype: bool,
    /// A60: deferred refined `let` annotations `(local_id, ty_expr, local_ty, span)` resolved in `finish_one`.
    local_refinement_exprs: Vec<(usize, TypeExpr, Type, Span)>,
    /// A60: resolved refined `let` annotations exported through `CompoundOwnershipMeta`.
    local_refinements: BTreeMap<(usize, usize), (crate::refinement::RefinementShape, Span)>,
    pure_values: bool,
    poisoned: bool,
    recovering: bool,
    recovered: Vec<Diagnostic>,
    indexing: bool,
    name_uses: Vec<(Span, NameTarget)>,
    /// Inside `@checked`: integer `+ - * **` and negation raise OverflowException.
    checked_arithmetic: bool,
    /// The callee being checked is `Dyn.of` applied to one argument, the only place it may appear (A14).
    dyn_callee: bool,
    /// The id of the function whose body is checked, which its own holes do not suggest (G25).
    function: Option<usize>,
    /// The holes of this checker that have looked for candidates (at most `MAX_HOLE_SEARCHES`).
    holes_searched: usize,
    /// The declared constraints of the generic functions that this body instantiated, over their
    /// fresh variables. Specialization checks them; only typed holes read them here (G25).
    call_constraints: Vec<(usize, Type)>,
    /// A40: inside the outermost operator tree on today's path, or inside the A40 reference-stripping trial.
    in_a40_tree: bool,
    in_a40_trial: bool,
    /// GA46: inside a `retries_hint_with_adapter` diagnostic replay to avoid exponential retries.
    in_callback_retry: bool,
    /// NC19: when `Some(class_id)`, the expected type passed into the next `expression` call is a
    /// soft operator hint for arithmetic class `class_id` (Specification §3.1).
    pub(super) soft_hint_class: Option<usize>,
    /// C24: true along the place spine of a mutable assignment target, compound-assignment target,
    /// or exclusive borrow in editions with parameter/field borrows.
    pub(super) in_mut_place_spine: bool,
    /// G69: AST-exact sibling statement spans for non-final function-valued block statements that
    /// failed `expected unit`.
    multiline_candidates: Vec<crate::hints::MultilineCallCandidate>,
    /// GD38: true only for the immediate expression of a function or lambda body (D1).
    pub(super) at_function_body: bool,
    /// GD38: suppresses re-entering `try_implicit_control_expr` for one span during its plain-block trial.
    pub(super) suppress_implicit_control_at: Option<Span>,
    /// GD38: memoized failed implicit computation trials (survives watermark rollback).
    pub(super) failed_implicit_trials: BTreeSet<computation::ImplicitTrialKey>,
    /// GD91: memoized builders probed across destructuring `let` statements (survives rollback).
    pub(super) probed_implicit_builders: BTreeMap<(Option<usize>, usize, usize), (String, bool)>,
}

#[path = "check/checker_expr.rs"]
mod checker_expr;
#[cfg(test)]
#[path = "check/tests.rs"]
mod unit_tests;
