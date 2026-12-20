//! Typed holes and name suggestions (G25). A hole `?` or `?name` in an expression is always an
//! error (`E1030`, kind `typed_hole`) that reports the type expected at its position, the locals
//! in scope, and the declarations whose result fits there. The checker recovers from it like from
//! any other error of an expression, so a hole never reaches the typed IR. An unresolved name
//! (`E1002`, `E1004`, `E1007`, `E1020`) gets the names near it as candidates.
//!
//! The index of declarations (`Entry`) is built once per check, on the first hole, from the
//! checker's own tables: the `def`s and `const`s with their schemes, the builtins with the type a
//! throwaway checker gives them, the fields of records and the cases of unions. `tsuzuri find`
//! searches the knowledge graph instead (`kg::find`, D-60).

use super::polymorph::{self, Classes, Inference, Scheme};
use super::*;
use crate::diagnostic::{Candidate, Fix};

/// The module whose point of view the index takes for a throwaway checker of a builtin.
pub const REQUESTER: &str = "Main";
/// The entries that one hole examines at most.
pub const MAX_ENTRIES_EXAMINED: usize = 5_000;
/// The holes of one function (one checker) that get candidates.
pub const MAX_HOLE_SEARCHES: usize = 16;
/// The longest candidate text; a longer one is dropped.
const MAX_CANDIDATE_TEXT: usize = 200;
/// The locals that the `scope` of a hole lists at most (D-51).
const MAX_SCOPE_ENTRIES: usize = 32;

impl Checker<'_> {
    /// The `E1030` of a hole: the expected type if it is known, the visible locals (those that
    /// fit the type first), and the candidates of the first `MAX_HOLE_SEARCHES` holes.
    pub(super) fn typed_hole(
        &mut self,
        name: Option<&Ident>,
        expected: Option<&Type>,
        span: Span,
    ) -> Diagnostic {
        let wanted = expected
            .map(|ty| self.inference.resolve(ty))
            .filter(|ty| !matches!(ty, Type::Infer(_)) && !ty.contains_error());
        let label = name.map_or_else(|| "'?'".to_owned(), |name| format!("'?{}'", name.text));
        let (message, help, shown) = match &wanted {
            Some(ty) => {
                let shown = self.hole_type(ty);
                (
                    format!(
                        "typed hole {label} of type '{shown}'; replace it with an expression of that type"
                    ),
                    format!("fill the hole with a value of type '{shown}'"),
                    shown,
                )
            }
            None => (
                format!("typed hole {label} of unknown type; replace it with an expression"),
                "fill the hole with an expression; its type is not known here".to_owned(),
                "_".to_owned(),
            ),
        };
        let scope = self.hole_scope(wanted.as_ref());
        let entries = scope
            .iter()
            .map(|(name, ty)| ScopeEntry {
                name: name.clone(),
                ty: self.hole_type(ty),
            })
            .collect();
        let mut diagnostic = Diagnostic::of(DiagnosticKind::TypedHole, message, span)
            .with_help(help)
            .with_scope(entries);
        diagnostic.detail.expected = Some(shown);
        if let Some(wanted) = &wanted
            && self.holes_searched < MAX_HOLE_SEARCHES
        {
            self.holes_searched += 1;
            let (candidates, fixes) = self.hole_candidates(wanted, &scope, name, span);
            diagnostic = diagnostic.with_candidates(candidates);
            for fix in fixes {
                diagnostic = diagnostic.fix(fix.title, fix.applicability, fix.edits);
            }
        }
        diagnostic
    }

    /// A type as a hole's diagnostic shows it: the open type of a number literal is its default
    /// (`i64`), and what inference has not decided, or got wrong, is `_`.
    pub(super) fn hole_type(&self, ty: &Type) -> String {
        let ty = self.inference.resolve(ty);
        polymorph::map_type(&ty, &mut |t| match t {
            Type::Infer(_) => self
                .inference
                .numeric_default(t)
                .unwrap_or_else(|| Type::Handle("_".into(), crate::syntax::HandleKind::Owned)),
            Type::Error => Type::Handle("_".into(), crate::syntax::HandleKind::Owned),
            _ => t.clone(),
        })
        .display(&self.types)
    }

    /// The user's locals that the hole sees, an inner one hiding an outer one of the same name:
    /// those whose type unifies with `wanted` first, each group in declaration order.
    fn hole_scope(&self, wanted: Option<&Type>) -> Vec<(String, Type)> {
        let mut seen = BTreeSet::new();
        let mut locals: Vec<&Local> = Vec::new();
        for frame in self.scopes.iter().rev() {
            for (local_name, local) in frame {
                if local.provenance == Provenance::User
                    && !local_name.starts_with('$')
                    && seen.insert(local_name.as_str())
                {
                    locals.push(local);
                }
            }
        }
        locals.sort_by_key(|local| local.id);
        let (first, rest): (Vec<&Local>, Vec<&Local>) = locals.into_iter().partition(|local| {
            wanted.is_some_and(|wanted| self.fits(&self.effective_type(local), wanted))
        });
        first
            .into_iter()
            .chain(rest)
            .take(MAX_SCOPE_ENTRIES)
            .map(|local| (local.name.clone(), self.effective_type(local)))
            .collect()
    }

    /// The type of a bare use of `local`: a parameter that the checker reads through its reference
    /// (`read_value_parameters`) is dereferenced.
    fn effective_type(&self, local: &Local) -> Type {
        let ty = self.inference.resolve(&local.ty);
        if self.reads_through(&local.name) {
            ty.dereferenced().unwrap_or(ty)
        } else {
            ty
        }
    }

    /// Whether the local named `name` is a parameter whose bare use reads through its reference.
    fn reads_through(&self, name: &str) -> bool {
        self.local(name)
            .is_some_and(|local| self.read_value_parameters.contains(&local.id))
    }

    /// `ty` with each open number literal type at its default (`i32`, `f64`).
    fn with_numeric_defaults(&self, ty: &Type) -> Type {
        let ty = self.inference.resolve(ty);
        polymorph::map_type(&ty, &mut |t| match t {
            Type::Infer(_) => self
                .inference
                .numeric_default(t)
                .unwrap_or_else(|| t.clone()),
            _ => t.clone(),
        })
    }

    /// Whether `ty`, decided, is a `Copy` type: a value read through a reference may be used
    /// as an owned value only then.
    fn copies(&self, ty: &Type) -> bool {
        let ty = self.inference.resolve(ty);
        ground(&ty) && self.classes.holds("Copy", &ty, &self.types)
    }

    /// Whether a value of type `ty` can stand where `wanted` is expected, on a copy of both
    /// types: nothing of the checker's inference changes. The open parts of `ty` keep the class
    /// constraints that wait on them (`let n = 1` is an `Integer`, never a `bool`).
    fn fits(&self, ty: &Type, wanted: &Type) -> bool {
        let mut search = Inference::default();
        let mut map = BTreeMap::new();
        let (goal, mut pending) = self.import_with_constraints(wanted, &mut search, &mut map);
        let (ty, more) = self.import_with_constraints(ty, &mut search, &mut map);
        pending.extend(more);
        search
            .unify(&ty, &goal, &self.types, Span::default())
            .is_ok()
            && constraints_hold(&pending, &search, &self.types, self.classes)
    }

    /// `ty` imported into `search` (`import_type`) with the class constraints that wait on its
    /// inference variables (the checker's own and those of the generic functions it instantiated),
    /// imported through the same `map`.
    fn import_with_constraints(
        &self,
        ty: &Type,
        search: &mut Inference,
        map: &mut BTreeMap<usize, Type>,
    ) -> (Type, Vec<(usize, Type)>) {
        let ty = self.inference.resolve(ty);
        let mut open = BTreeSet::new();
        polymorph::map_type(&ty, &mut |t| {
            if let Type::Infer(k) = t {
                open.insert(*k);
            }
            t.clone()
        });
        let imported = import_type(&ty, search, map);
        if open.is_empty() {
            return (imported, Vec::new());
        }
        let mut pending = Vec::new();
        let waiting = self
            .constraints
            .iter()
            .map(|constraint| (constraint.class, &constraint.ty))
            .chain(self.call_constraints.iter().map(|(class, ty)| (*class, ty)));
        for (class, ty) in waiting {
            let resolved = self.inference.resolve(ty);
            let mut mentions = false;
            polymorph::map_type(&resolved, &mut |t| {
                mentions |= matches!(t, Type::Infer(k) if open.contains(k));
                t.clone()
            });
            if mentions {
                pending.push((class, import_type(&resolved, search, map)));
            }
        }
        (imported, pending)
    }
}

/// `ty` for a search's own `Inference`: each `Infer(k)` becomes one new variable (the same for
/// the same `k`, through `map`), and each `Error` a new variable of its own.
pub(super) fn import_type(
    ty: &Type,
    fresh: &mut Inference,
    map: &mut BTreeMap<usize, Type>,
) -> Type {
    polymorph::map_type(ty, &mut |t| match t {
        Type::Infer(k) => map.entry(*k).or_insert_with(|| fresh.fresh()).clone(),
        Type::Error => fresh.fresh(),
        _ => t.clone(),
    })
}

/// What an entry of the index declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Def,
    Const,
    Builtin,
    Field,
    Case,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Def => "def",
            Self::Const => "const",
            Self::Builtin => "builtin",
            Self::Field => "field",
            Self::Case => "case",
        }
    }
}

/// One declaration with its type, in the form that holes search.
#[derive(Clone, Debug)]
pub struct Entry {
    pub kind: Kind,
    /// The name as source code writes it from the root namespace.
    pub name: String,
    /// The key of the owning module (the part before the first `.` for a builtin).
    pub module: String,
    pub public: bool,
    pub origin: ModuleOrigin,
    /// The function id of a `def` or `const`.
    pub id: Option<usize>,
    pub variables: Vec<String>,
    pub parameters: Vec<Type>,
    pub result: Type,
    /// `(class, type)` pairs over `variables`.
    pub constraints: Vec<(usize, Type)>,
    /// `Numeric<'a> => ref ['a] -> 'a`
    pub text: String,
    /// Whether the entry is a function, which is applied even without parameters
    /// (`Main.answer()`), unlike a constant or a union case.
    pub call: bool,
}

impl Entry {
    pub fn visible_from(&self, requester: &str) -> bool {
        self.public || self.module == requester
    }
}

fn render(
    types: &TypeContext<'_>,
    classes: &Classes,
    parameters: &[Type],
    result: &Type,
    constraints: &[(usize, Type)],
) -> String {
    let function = if parameters.is_empty() {
        result.display(types)
    } else {
        Type::function(parameters.to_vec(), result.clone()).display(types)
    };
    if constraints.is_empty() {
        return function;
    }
    let prefix: Vec<String> = constraints
        .iter()
        .map(|(class, ty)| {
            format!(
                "{}<{}>",
                type_display(classes.declared_name(*class)),
                ty.display(types)
            )
        })
        .collect();
    format!("{} => {function}", prefix.join(", "))
}

/// The spelling of `name` that means the same in every edition: a legacy entry point of
/// `BORROWING_APIS` (`Vec.push`, `Array.map`) names another function in edition 2027, so the
/// index writes its explicitly owning name (`Vec.push_owned`), which has the legacy type.
fn stable_name(name: String) -> String {
    BORROWING_APIS
        .iter()
        .find(|(legacy, _, _)| *legacy == name)
        .map_or(name, |(_, _, owned)| (*owned).to_owned())
}

/// The index of every declaration that a hole may use, in the order of the checker's tables.
pub(super) fn build(
    names: &Names,
    types: TypeContext<'_>,
    signatures: &[Scheme],
    classes: &Classes,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (key, info) in &names.functions {
        let scheme = &signatures[info.id];
        if key.contains('$') || key.contains("__") || scheme.is_poisoned() {
            continue;
        }
        let constraints: Vec<(usize, Type)> = scheme
            .constraints
            .iter()
            .map(|constraint| (constraint.class, constraint.ty.clone()))
            .collect();
        let kind = if names.constants.contains(&info.id) {
            Kind::Const
        } else {
            Kind::Def
        };
        entries.push(Entry {
            call: kind == Kind::Def,
            kind,
            name: stable_name(names.source_spelling(key, &info.module)),
            module: info.module.clone(),
            public: info.visibility == Visibility::Public,
            origin: names.origin(&info.module),
            id: Some(info.id),
            variables: scheme.variables.clone(),
            parameters: scheme.signature.parameters.clone(),
            result: scheme.signature.result.clone(),
            text: render(
                &types,
                classes,
                &scheme.signature.parameters,
                &scheme.signature.result,
                &constraints,
            ),
            constraints,
        });
    }
    for builtin in Builtin::ALL {
        let name = builtin.name();
        if name.contains('$') || name.contains("__") {
            continue;
        }
        // A throwaway checker: `names`, `types` and `signatures` are shared references, so nothing
        // of the checker that is running changes. Builtins private to a std module fail here.
        let mut checker = Checker::new(REQUESTER, names, types, signatures, classes);
        let Ok((_, ty)) = checker.builtin(*builtin, Span::default()) else {
            continue;
        };
        // A result that a type family computes from an argument (`Int.abs_diff`) is not a
        // variable that unification could bind to anything; the index leaves the builtin out.
        if !checker.families.is_empty() {
            continue;
        }
        let mut letters: BTreeMap<usize, String> = BTreeMap::new();
        let mut letter = |k: usize| -> String {
            let next = letters.len();
            letters
                .entry(k)
                .or_insert_with(|| ((b'a' + (next % 26) as u8) as char).to_string())
                .clone()
        };
        let named = polymorph::map_type(&ty, &mut |t| match t {
            Type::Infer(k) => Type::Variable(letter(*k)),
            _ => t.clone(),
        });
        let constraints: Vec<(usize, Type)> = checker
            .constraints
            .iter()
            .map(|constraint| {
                let ty = polymorph::map_type(
                    &checker.inference.resolve(&constraint.ty),
                    &mut |t| match t {
                        Type::Infer(k) => Type::Variable(letter(*k)),
                        _ => t.clone(),
                    },
                );
                (constraint.class, ty)
            })
            .collect();
        let call = matches!(named, Type::Function(..));
        let (parameters, result) = match named {
            Type::Function(parameters, result) => (parameters.types.clone(), (*result).clone()),
            other => (Vec::new(), other),
        };
        entries.push(Entry {
            call,
            kind: Kind::Builtin,
            name: stable_name(name.to_owned()),
            module: name
                .split_once('.')
                .map_or_else(String::new, |(prefix, _)| prefix.to_owned()),
            public: true,
            origin: ModuleOrigin::Std,
            id: None,
            variables: polymorph::variables(&Type::function(parameters.clone(), result.clone())),
            text: render(&types, classes, &parameters, &result, &constraints),
            parameters,
            result,
            constraints,
        });
    }
    for (key, info) in &names.records {
        if key.contains('$') {
            continue;
        }
        let record = &types.records[info.id];
        let arguments: Box<[Type]> = record
            .parameters
            .iter()
            .map(|parameter| Type::Variable(parameter.clone()))
            .collect();
        let whole = Type::Record(info.id, arguments);
        for (field, ty) in &record.fields {
            entries.push(Entry {
                call: false,
                kind: Kind::Field,
                name: format!("{}.{field}", type_display(key)),
                module: info.module.clone(),
                public: info.visibility == Visibility::Public,
                origin: names.origin(&info.module),
                id: None,
                variables: record.parameters.clone(),
                parameters: vec![whole.clone()],
                result: ty.clone(),
                constraints: Vec::new(),
                text: render(&types, classes, std::slice::from_ref(&whole), ty, &[]),
            });
        }
    }
    for (key, case) in &names.cases {
        // A24: the synthesized cases behind anonymous unions are in no name table; this keeps
        // them out should one ever be.
        if names.is_anonymous_union(case.info.id) {
            continue;
        }
        let union = &types.unions[case.info.id];
        let arguments: Box<[Type]> = union
            .parameters
            .iter()
            .map(|parameter| Type::Variable(parameter.clone()))
            .collect();
        let whole = Type::Union(case.info.id, arguments);
        let parameters: Vec<Type> = union.cases[case.case].1.clone().into_iter().collect();
        entries.push(Entry {
            call: false,
            kind: Kind::Case,
            name: names.source_spelling(key, &case.info.module),
            module: case.info.module.clone(),
            public: case.info.visibility == Visibility::Public,
            origin: names.origin(&case.info.module),
            id: None,
            variables: union.parameters.clone(),
            text: render(&types, classes, &parameters, &whole, &[]),
            parameters,
            result: whole,
            constraints: Vec::new(),
        });
    }
    entries
}

/// Whether `ty` has no unresolved variable, so that a class constraint over it can be decided.
pub(super) fn ground(ty: &Type) -> bool {
    let mut ground = true;
    polymorph::map_type(ty, &mut |t| {
        if matches!(t, Type::Infer(_) | Type::Variable(_) | Type::Error) {
            ground = false;
        }
        t.clone()
    });
    ground
}

/// The entry's parameters, result and constraints with its variables replaced by new variables of
/// `search`.
pub(super) fn instantiate(
    entry: &Entry,
    search: &mut Inference,
) -> (Vec<Type>, Type, Vec<(usize, Type)>) {
    let substitutions: BTreeMap<String, Type> = entry
        .variables
        .iter()
        .map(|variable| (variable.clone(), search.fresh()))
        .collect();
    (
        entry
            .parameters
            .iter()
            .map(|ty| polymorph::substitute(ty, &substitutions))
            .collect(),
        polymorph::substitute(&entry.result, &substitutions),
        entry
            .constraints
            .iter()
            .map(|(class, ty)| (*class, polymorph::substitute(ty, &substitutions)))
            .collect(),
    )
}

/// Whether every constraint whose type `search` has decided holds; one with a variable left may
/// still hold.
pub(super) fn constraints_hold(
    constraints: &[(usize, Type)],
    search: &Inference,
    types: &TypeContext<'_>,
    classes: &Classes,
) -> bool {
    constraints.iter().all(|(class, ty)| {
        let resolved = search.resolve(ty);
        !ground(&resolved) || classes.holds_class(*class, &resolved, types)
    })
}

/// A candidate before the cut: its sort key and what the diagnostic shows.
struct Ranked {
    rank: u8,
    generic: bool,
    unfilled: usize,
    name: String,
    candidate: Candidate,
}

impl Checker<'_> {
    /// The candidates of a hole of type `wanted` (known), best first, and a `maybe` fix when one
    /// local alone fits. `scope` is the hole's `scope`.
    fn hole_candidates(
        &self,
        wanted: &Type,
        scope: &[(String, Type)],
        name: Option<&Ident>,
        hole: Span,
    ) -> (Vec<Candidate>, Vec<Fix>) {
        let span = Span::default();
        let mut ranked: Vec<Ranked> = Vec::new();
        let fits = |ty: &Type| self.fits(ty, wanted);
        // Rank 0: a local of the type. Rank 1: a field of a local record whose representation
        // this module may read.
        for (local_name, local_type) in scope {
            // A parameter read through its reference gives an owned value only of a Copy type.
            let through = self.reads_through(local_name);
            if fits(local_type) && (!through || self.copies(local_type)) {
                ranked.push(Ranked {
                    rank: 0,
                    generic: false,
                    unfilled: 0,
                    name: local_name.clone(),
                    candidate: Candidate {
                        name: local_name.clone(),
                        signature: format!("{local_name}: {}", self.hole_type(local_type)),
                        how: "value".to_owned(),
                    },
                });
            }
            let (record, borrowed) = match local_type {
                Type::Reference(inner, _) => (inner.as_ref(), true),
                other => (other, through),
            };
            if let Type::Record(id, arguments) = record
                && self.record_storage(*id, span).is_ok()
            {
                let record = &self.types.records[*id];
                let fields = self.types.record_fields(*id, arguments);
                for ((field, _), ty) in record.fields.iter().zip(fields) {
                    // `r.field` through a reference copies the field; a non-Copy one would move
                    // out of the borrowed record.
                    let resolved = self.inference.resolve(&ty);
                    let readable = !borrowed
                        || (ground(&resolved)
                            && self.classes.holds("Copy", &resolved, &self.types));
                    if readable && fits(&ty) {
                        let text = format!("{local_name}.{field}");
                        ranked.push(Ranked {
                            rank: 1,
                            generic: false,
                            unfilled: 0,
                            name: text.clone(),
                            candidate: Candidate {
                                signature: format!("{text}: {}", self.hole_type(&ty)),
                                name: text,
                                how: "value".to_owned(),
                            },
                        });
                    }
                }
            }
        }
        let entries = self
            .names
            .search_index
            .get_or_init(|| build(self.names, self.types, self.signatures, self.classes));
        let mut examined = 0;
        for entry in entries {
            // A field is a projection of a value (`p.x`), which the locals above give. A user's
            // generic `def` may require classes that its body infers and that are not known until
            // the body is checked, so its candidates could not be trusted.
            if !entry.visible_from(self.module)
                || !self.names.in_sight_module(self.module, &entry.module)
                || (entry.id.is_some() && entry.id == self.function)
                || entry.kind == Kind::Field
                || (entry.kind == Kind::Def
                    && entry.origin == ModuleOrigin::User
                    && !entry.variables.is_empty())
            {
                continue;
            }
            examined += 1;
            if examined > MAX_ENTRIES_EXAMINED {
                break;
            }
            let mut search = Inference::default();
            let (parameters, result, mut constraints) = instantiate(entry, &mut search);
            let mut map = BTreeMap::new();
            // The classes that the hole's own open type waits on hold for the whole call.
            let (goal, pending) = self.import_with_constraints(wanted, &mut search, &mut map);
            constraints.extend(pending);
            if search.unify(&result, &goal, &self.types, span).is_err()
                || !constraints_hold(&constraints, &search, &self.types, self.classes)
            {
                continue;
            }
            let mut filled: Vec<Option<String>> = Vec::new();
            for parameter in &parameters {
                let parameter = search.resolve(parameter);
                let mut hit = None;
                for (local_name, local_type) in scope {
                    // A local whose type is still open fits anything; it fills no argument.
                    if matches!(local_type, Type::Infer(_)) {
                        continue;
                    }
                    let through = self.reads_through(local_name);
                    let copyable = !through || self.copies(local_type);
                    let mut trial = search.clone();
                    let mut local_map = map.clone();
                    // An argument takes the open parts of number literals at their defaults, as
                    // the program would if nothing else decides them.
                    let decided = self.with_numeric_defaults(local_type);
                    let (local_type, pending) =
                        self.import_with_constraints(&decided, &mut trial, &mut local_map);
                    let mutable = self.local(local_name).is_some_and(|local| local.mutable);
                    let text = match (&parameter, &local_type) {
                        // A value read through a parameter's reference fills a shared `ref T`
                        // by the call's implicit borrow, and a value parameter only when Copy.
                        (Type::Reference(_, true), _) if through => None,
                        (Type::Reference(inner, false), _) if through => trial
                            .unify(&local_type, inner, &self.types, span)
                            .is_ok()
                            .then(|| local_name.clone()),
                        _ if !copyable => None,
                        (
                            Type::Reference(inner, wants_mut),
                            Type::Reference(local_inner, local_mut),
                        ) => (wants_mut == local_mut
                            && trial.unify(local_inner, inner, &self.types, span).is_ok())
                        .then(|| local_name.clone()),
                        (Type::Reference(inner, wants_mut), _) => ((!*wants_mut || mutable)
                            && trial.unify(&local_type, inner, &self.types, span).is_ok())
                        .then(|| {
                            let borrow = if *wants_mut { "ref mut" } else { "ref" };
                            format!("({borrow} {local_name})")
                        }),
                        _ => trial
                            .unify(&local_type, &parameter, &self.types, span)
                            .is_ok()
                            .then(|| local_name.clone()),
                    };
                    // A local after which a constraint fails (`Int.count_ones xs` of `[i64]`)
                    // does not fit.
                    if text.is_some()
                        && constraints_hold(&constraints, &trial, &self.types, self.classes)
                        && constraints_hold(&pending, &trial, &self.types, self.classes)
                    {
                        // The local's own classes hold for the arguments after it too.
                        constraints.extend(pending);
                        search = trial;
                        map = local_map;
                        hit = text;
                        break;
                    }
                }
                filled.push(hit);
            }
            let unfilled = filled.iter().filter(|fill| fill.is_none()).count();
            let rank = if parameters.is_empty() {
                4
            } else if unfilled == 0 {
                2
            } else if unfilled < filled.len() {
                3
            } else {
                5
            };
            let mut text = entry.name.clone();
            for fill in &filled {
                text.push(' ');
                text.push_str(fill.as_deref().unwrap_or("?"));
            }
            // A function without parameters is still called: `Main.answer()`.
            let call = !parameters.is_empty() || entry.call;
            if parameters.is_empty() && entry.call {
                text.push_str("()");
            }
            if text.len() > MAX_CANDIDATE_TEXT {
                continue;
            }
            ranked.push(Ranked {
                rank,
                generic: matches!(entry.result, Type::Variable(_)),
                unfilled,
                name: entry.name.clone(),
                candidate: Candidate {
                    name: text,
                    signature: format!("{} :: {}", entry.name, entry.text),
                    how: if call { "call" } else { "value" }.to_owned(),
                },
            });
        }
        ranked.sort_by(|a, b| {
            (a.rank, a.generic, a.unfilled, &a.name, &a.candidate.name).cmp(&(
                b.rank,
                b.generic,
                b.unfilled,
                &b.name,
                &b.candidate.name,
            ))
        });
        let mut seen = BTreeSet::new();
        ranked.retain(|item| seen.insert(item.candidate.name.clone()));
        let locals: Vec<&Ranked> = ranked.iter().filter(|item| item.rank == 0).collect();
        let fixes = match locals.as_slice() {
            [only] => {
                let label = name.map_or_else(|| "?".to_owned(), |name| format!("?{}", name.text));
                vec![Fix {
                    title: format!("Replace '{label}' with '{}'", only.candidate.name),
                    applicability: Applicability::Maybe,
                    edits: vec![Edit {
                        span: hole,
                        text: only.candidate.name.clone(),
                    }],
                }]
            }
            _ => Vec::new(),
        };
        let candidates = ranked
            .into_iter()
            .take(crate::diagnostic::MAX_CANDIDATES)
            .map(|item| item.candidate)
            .collect();
        (candidates, fixes)
    }
}

/// The Damerau-Levenshtein distance (optimal string alignment: insert, delete, replace, and swap
/// of two neighbors each cost 1) of `a` and `b` when it is at most `limit`, else `None`. Only the
/// band `|i - j| <= limit` is computed: each row is `2 * limit + 3` cells (the band and a sentinel
/// on each side), cell `j` of row `i` at `j + limit + 1 - i`, in three rolling rows. Time is linear
/// in the length of `a`, memory is constant.
fn distance_within(a: &[char], b: &[char], limit: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > limit {
        return None;
    }
    let over = limit + 1;
    let width = 2 * limit + 3;
    // The column `j` of cell `k` of row `i`, if the cell is inside the matrix.
    let column = |i: usize, k: usize| (i + k).checked_sub(limit + 1).filter(|j| *j <= b.len());
    let mut before = vec![over; width];
    let mut previous = vec![over; width];
    for (k, cell) in previous.iter_mut().enumerate() {
        if let Some(j) = column(0, k) {
            *cell = j.min(over);
        }
    }
    let mut current = vec![over; width];
    for i in 1..=a.len() {
        current.fill(over);
        let mut smallest = over;
        for k in 1..width - 1 {
            let Some(j) = column(i, k) else {
                continue;
            };
            let value = if j == 0 {
                i.min(over)
            } else {
                let cost = usize::from(a[i - 1] != b[j - 1]);
                // (i - 1, j) is at k + 1, (i, j - 1) at k - 1, (i - 1, j - 1) and (i - 2, j - 2) at k.
                let mut best = (previous[k + 1] + 1)
                    .min(current[k - 1] + 1)
                    .min(previous[k] + cost);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    best = best.min(before[k] + 1);
                }
                best.min(over)
            };
            current[k] = value;
            smallest = smallest.min(value);
        }
        if smallest > limit {
            return None;
        }
        std::mem::swap(&mut before, &mut previous);
        std::mem::swap(&mut previous, &mut current);
    }
    let found = previous[b.len() + limit + 1 - a.len()];
    (found <= limit).then_some(found)
}

/// The most edits that still count as similar: 1 for a name of up to 4 characters, else 2.
fn limit(target: &str) -> usize {
    if target.chars().count() <= 4 { 1 } else { 2 }
}

/// A name that an unresolved name may have meant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Pooled {
    /// The text to write in place of the target.
    pub text: String,
    /// The name that is compared with the target (the last segment of a qualified `text`).
    pub name: String,
    /// 0 a local, 1 a function, constant or builtin, 2 a case or active pattern, 3 a module,
    /// 4 a type or field.
    pub group: u8,
    /// What the candidate's `signature` says: the local's type, or the kind of name.
    pub signature: String,
}

impl Pooled {
    fn new(text: impl Into<String>, group: u8, signature: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            name: text.clone(),
            text,
            group,
            signature: signature.into(),
        }
    }

    /// `text` qualifies `name`: the two are at distance 0.
    fn qualified(text: String, name: &str, group: u8, signature: &str) -> Self {
        Self {
            text,
            name: name.to_owned(),
            group,
            signature: signature.to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Suggestion {
    pub text: String,
    /// 0 when `name` equals the target and `text` only qualifies it.
    pub distance: usize,
    pub group: u8,
    pub signature: String,
}

/// The names of `pool` near `target`, best first: by distance, group and text, at most 10.
pub(super) fn suggest(target: &str, pool: &[Pooled]) -> Vec<Suggestion> {
    let mut found: Vec<Suggestion> = Vec::new();
    for item in pool {
        if item.text == target {
            continue;
        }
        let distance = if item.name == target {
            0
        } else if target.chars().count() < 2 {
            continue;
        } else {
            let wanted: Vec<char> = target.chars().collect();
            let name: Vec<char> = item.name.chars().collect();
            match distance_within(&wanted, &name, limit(target)) {
                Some(distance) => distance,
                None => continue,
            }
        };
        found.push(Suggestion {
            text: item.text.clone(),
            distance,
            group: item.group,
            signature: item.signature.clone(),
        });
    }
    found.sort_by(|a, b| (a.distance, a.group, &a.text).cmp(&(b.distance, b.group, &b.text)));
    found.dedup_by(|a, b| a.text == b.text);
    found.truncate(crate::diagnostic::MAX_CANDIDATES);
    found
}

/// The one text a `maybe` fix may write: the only suggestion, or one that is strictly closer
/// than the next.
pub(super) fn best(found: &[Suggestion]) -> Option<&Suggestion> {
    match found {
        [only] => Some(only),
        [first, second, ..] if (first.distance, first.group) < (second.distance, second.group) => {
            Some(first)
        }
        _ => None,
    }
}

/// `diagnostic` with the names of `pool` near `target`: the candidates, a `help` that replaces
/// the one it had, and a `maybe` fix that writes the best name over `replace` when one is best.
/// Without a near name the diagnostic does not change.
pub(super) fn with_suggestions(
    diagnostic: Diagnostic,
    target: &str,
    replace: Span,
    pool: &[Pooled],
) -> Diagnostic {
    let found = suggest(target, pool);
    if found.is_empty() {
        return diagnostic;
    }
    let candidates = found
        .iter()
        .map(|suggestion| Candidate {
            name: suggestion.text.clone(),
            signature: suggestion.signature.clone(),
            how: if suggestion.group == 0 {
                "local"
            } else if suggestion.distance == 0 {
                "qualify"
            } else {
                "similar"
            }
            .to_owned(),
        })
        .collect();
    let best = best(&found);
    let help = match best {
        Some(best) => format!("did you mean '{}'?", best.text),
        None => {
            let names: Vec<String> = found
                .iter()
                .take(3)
                .map(|suggestion| format!("'{}'", suggestion.text))
                .collect();
            format!("did you mean one of: {}?", names.join(", "))
        }
    };
    let diagnostic = diagnostic.with_candidates(candidates).with_help(help);
    match best {
        Some(best) if !target.contains(['.', ':']) => diagnostic.fix(
            format!("Replace '{target}' with '{}'", best.text),
            Applicability::Maybe,
            vec![Edit {
                span: replace,
                text: best.text.clone(),
            }],
        ),
        _ => diagnostic,
    }
}

/// `with_suggestions` for a pool that holds functions of the program. An analysis that leaves
/// functions of the dependencies out (PB20) has fewer of them in the pool, so it never reports a
/// diagnostic of such a kind (`package_summary::searches_functions`).
pub(super) fn with_function_suggestions(
    diagnostic: Diagnostic,
    target: &str,
    replace: Span,
    pool: &[Pooled],
) -> Diagnostic {
    debug_assert!(crate::package_summary::searches_functions(&diagnostic));
    with_suggestions(diagnostic, target, replace, pool)
}

/// The word of a function's candidate signature.
fn function_word(names: &Names, id: usize) -> &'static str {
    if names.constants.contains(&id) {
        "constant"
    } else {
        "function"
    }
}

fn last_segment(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

/// A name that the index and suggestions leave out: generated or internal.
fn hidden(name: &str) -> bool {
    name.contains('$') || name.contains("__")
}

impl Checker<'_> {
    /// The pool of `unknown value 'target'`: the locals, this module's functions, the unqualified
    /// builtins and cases, the modules for a capitalized name, and every visible function, case or
    /// builtin whose last part is `target`, qualified.
    pub(super) fn value_pool(&self, target: &str) -> Vec<Pooled> {
        let mut pool = Vec::new();
        let mut seen = BTreeSet::new();
        for frame in self.scopes.iter().rev() {
            for (name, local) in frame {
                if local.provenance == Provenance::User
                    && !name.starts_with('$')
                    && name != "_"
                    && seen.insert(name.as_str())
                {
                    pool.push(Pooled::new(
                        name.clone(),
                        0,
                        format!("{name}: {}", self.hole_type(&local.ty)),
                    ));
                }
            }
        }
        for (key, info) in &self.names.functions {
            if hidden(key) || !self.names.in_sight_module(self.module, &info.module) {
                continue;
            }
            let word = function_word(self.names, info.id);
            if info.module == self.module {
                pool.push(Pooled::new(last_segment(key), 1, word));
            } else if last_segment(key) == target && info.visible_from(self.module) {
                pool.push(Pooled::qualified(
                    self.names.source_spelling(key, &info.module),
                    target,
                    1,
                    word,
                ));
            }
        }
        for builtin in Builtin::ALL {
            let name = builtin.name();
            if hidden(name) {
                continue;
            }
            match name.split_once('.') {
                None => pool.push(Pooled::new(name, 1, "builtin")),
                Some((_, last)) if last == target => {
                    pool.push(Pooled::qualified(name.to_owned(), target, 1, "builtin"));
                }
                Some(_) => {}
            }
        }
        for alias in self.names.case_aliases.keys() {
            if self.names.resolves_case(self.module, alias) {
                pool.push(Pooled::new(alias.clone(), 2, "union case"));
            }
        }
        for (key, case) in &self.names.cases {
            if last_segment(key) == target
                && case.info.module != self.module
                && case.info.visible_from(self.module)
                && self.names.in_sight_module(self.module, &case.info.module)
            {
                pool.push(Pooled::qualified(
                    self.names.source_spelling(key, &case.info.module),
                    target,
                    2,
                    "union case",
                ));
            }
        }
        if target.starts_with(|c: char| c.is_ascii_uppercase()) {
            for key in self.names.modules.keys() {
                // The pseudo-module of the anonymous unions (A24) is no module a program names.
                if hidden(key)
                    || !self.names.searchable(self.module, key)
                    || !self.names.in_sight_module(self.module, key)
                {
                    continue;
                }
                // The stem is compared with the target; it is written alone only where it names
                // this module, and with its namespace elsewhere (as a check that loads every std
                // module sees it, PB08 O6).
                let stem = module_stem(key);
                if self.names.candidate_module_path(self.module, stem) == Some(key.as_str()) {
                    pool.push(Pooled::new(stem, 3, "module"));
                } else {
                    pool.push(Pooled::qualified(
                        if self.names.origin(key) == ModuleOrigin::Std {
                            namespace_display(key)
                        } else {
                            self.names.module_display(key)
                        },
                        stem,
                        3,
                        "module",
                    ));
                }
            }
            for builtin in Builtin::ALL {
                if let Some((prefix, _)) = builtin.name().split_once('.') {
                    pool.push(Pooled::new(prefix, 3, "module"));
                }
            }
        }
        // PB08 O6: what the opt-in std modules that the check does not load add, as above. They are
        // std modules that only qualified names reach: a function or case whose last part is
        // `target`, written as std's pages write it, and the module (its key is its name).
        if self.names.opt_in_candidates {
            let capitalized = target.starts_with(|c: char| c.is_ascii_uppercase());
            for module in opt_in_names().unloaded(self.names) {
                for (key, word) in &module.functions {
                    if last_segment(key) == target {
                        pool.push(Pooled::qualified(declaration_display(key), target, 1, word));
                    }
                }
                for key in &module.cases {
                    if last_segment(key) == target {
                        pool.push(Pooled::qualified(
                            declaration_display(key),
                            target,
                            2,
                            "union case",
                        ));
                    }
                }
                if capitalized {
                    pool.push(Pooled::new(module.key, 3, "module"));
                }
            }
        }
        pool
    }

    /// The pool of `module 'M' has no function or union case 'x'`: the members of `M`.
    pub(super) fn member_pool(&self, spelled: &str) -> Vec<Pooled> {
        let mut pool = Vec::new();
        if let Some(key) = self.names.module_path(self.module, spelled) {
            for (name, info) in &self.names.functions {
                if info.module == key && !hidden(name) && info.visible_from(self.module) {
                    pool.push(Pooled::new(
                        last_segment(name),
                        1,
                        function_word(self.names, info.id),
                    ));
                }
            }
            for (name, case) in &self.names.cases {
                if case.info.module == key && case.info.visible_from(self.module) {
                    pool.push(Pooled::new(last_segment(name), 2, "union case"));
                }
            }
        }
        let prefix = format!("{spelled}.");
        for builtin in Builtin::ALL {
            if let Some(member) = builtin.name().strip_prefix(&prefix)
                && !hidden(member)
            {
                pool.push(Pooled::new(member, 1, "builtin"));
            }
        }
        pool
    }

    /// The pool of `unknown function 'n'`: the visible functions, cases and qualified builtins by
    /// their whole names.
    pub(super) fn function_pool(&self) -> Vec<Pooled> {
        let mut pool = Vec::new();
        for (key, info) in &self.names.functions {
            if !hidden(key)
                && info.visible_from(self.module)
                && self.names.in_sight_module(self.module, &info.module)
            {
                pool.push(Pooled::new(
                    self.names.source_spelling(key, &info.module),
                    1,
                    function_word(self.names, info.id),
                ));
            }
        }
        for (key, case) in &self.names.cases {
            if case.info.visible_from(self.module)
                && self.names.in_sight_module(self.module, &case.info.module)
            {
                pool.push(Pooled::new(
                    self.names.source_spelling(key, &case.info.module),
                    2,
                    "union case",
                ));
            }
        }
        for builtin in Builtin::ALL {
            let name = builtin.name();
            if name.contains('.') && !hidden(name) {
                pool.push(Pooled::new(name, 1, "builtin"));
            }
        }
        // PB08 O6: the functions and cases of the opt-in std modules that the check does not load.
        if self.names.opt_in_candidates {
            for module in opt_in_names().unloaded(self.names) {
                for (key, word) in &module.functions {
                    pool.push(Pooled::new(declaration_display(key), 1, *word));
                }
                for key in &module.cases {
                    pool.push(Pooled::new(declaration_display(key), 2, "union case"));
                }
            }
        }
        pool
    }

    /// The pool of an unknown field of record `id`: its fields.
    pub(super) fn field_pool(&self, id: usize) -> Vec<Pooled> {
        self.types.records[id]
            .fields
            .iter()
            .map(|(name, _)| Pooled::new(name.clone(), 4, "field"))
            .collect()
    }

    /// The pool of `unknown union case or active pattern 'c'`: the cases and active patterns.
    pub(super) fn pattern_pool(&self) -> Vec<Pooled> {
        let names = self.names;
        let cases = names
            .case_aliases
            .keys()
            .filter(|alias| names.resolves_case(self.module, alias))
            .map(|alias| Pooled::new(alias.clone(), 2, "union case"));
        let actives = names
            .active_aliases
            .keys()
            .filter(|alias| {
                names
                    .active_pattern(self.module, alias, Span::default())
                    .is_ok_and(|found| found.is_some())
            })
            .map(|alias| Pooled::new(alias.clone(), 2, "active pattern"));
        cases.chain(actives).collect()
    }
}

impl Names {
    /// How source code names the declaration `key` of `module`: a user declaration with its
    /// package's namespace (`Finder::Shapes::Square.answer`), a std one as std's pages write it
    /// (`Maybe.get`).
    fn source_spelling(&self, key: &str, module: &str) -> String {
        if self.origin(module) == ModuleOrigin::Std {
            declaration_display(key)
        } else {
            self.spelling(key)
        }
    }

    /// `module_path` as a check that loads every std module answers it, for the candidates of an
    /// unresolved name (PB08 O6): with `opt_in_candidates`, an opt-in module that the check does
    /// not load counts as loaded. Only the one named like the last segment of `path` can change
    /// the answer, as the module of `std::Name`, of the bare key `Name`, or of a bare `Name` that
    /// `using std` imports, which makes the name ambiguous when another `using` namespace holds a
    /// module of that name.
    fn candidate_module_path(&self, requester: &str, path: &str) -> Option<&str> {
        let name = path.rsplit("::").next().unwrap_or(path);
        let unloaded = self
            .opt_in_candidates
            .then(|| {
                opt_in_names()
                    .unloaded(self)
                    .find(|module| module.key == name)
                    .map(|module| module.key)
            })
            .flatten();
        self.module_path_with(requester, path, unloaded)
    }

    /// Whether the unqualified case name `alias` resolves from `module`: visible and not ambiguous.
    fn resolves_case(&self, module: &str, alias: &str) -> bool {
        self.case(module, alias, Span::default())
            .is_ok_and(|found| found.is_some())
    }

    /// The pool of `unknown record, union, or type alias 'n'` in `module`: the type names that
    /// resolve there (visible and not ambiguous) and the primitive types.
    pub(super) fn type_pool(&self, module: &str) -> Vec<Pooled> {
        #[cfg(test)]
        TYPE_POOLS.with(|count| count.set(count.get() + 1));
        let declared = self
            .record_aliases
            .keys()
            .chain(self.union_aliases.keys())
            .chain(self.type_alias_names.keys())
            .chain(self.handle_aliases.keys())
            .map(String::as_str)
            .filter(|name| matches!(self.type_choice(module, name), Choice::Found(..)));
        // PB08 O6: the types that a user module names bare in the opt-in std modules that the
        // check does not load (`OptInModule::types`), where a check that loads them finds them:
        // `type_choice` reaches such a type, named after its module, through the module path of
        // the bare name, which a user module of that name may answer first (`Sample::Tensor` from
        // the namespace `Sample`, an enclosed one or `using Sample`) or make ambiguous (`using
        // Sample` and `using std`), and the requester's own type of that name is in `declared`
        // already.
        let unloaded = (self.opt_in_candidates && self.origin(module) == ModuleOrigin::User)
            .then(|| {
                opt_in_names().unloaded(self).flat_map(move |opt_in| {
                    opt_in.types.iter().copied().filter(move |name| {
                        self.candidate_module_path(module, name) == Some(opt_in.key)
                    })
                })
            })
            .into_iter()
            .flatten();
        let primitive = crate::numeric::NUMERIC_NAMES.into_iter().chain([
            "bool",
            "unit",
            "string",
            "utf8string",
            "char",
            "utf8char",
            "bigint",
        ]);
        declared
            .chain(unloaded)
            .chain(primitive)
            .map(|name| Pooled::new(name, 4, "type"))
            .collect()
    }
}

/// The names that the opt-in std modules give to the candidates of unresolved names (PB08 O6),
/// read once per process from their sources: what `Names` holds of each module when a check loads
/// it and a user module looks it up. The language server loads only the opt-in modules that the
/// sources name; with `Names::opt_in_candidates`, `value_pool`, `function_pool` and `type_pool`
/// add the entries of the others, so that an unknown name gets the candidates, help and fix of a
/// check that loads every std module, as the language server's did before. `value_pool` and
/// `function_pool` spell a std declaration and a std module the same from every requester (a
/// std declaration as std's pages write it, a std module by its key, which has no namespace to
/// qualify it), so their entries need no resolution; `type_pool` offers an opt-in type only where
/// the module path of its bare name reaches it (`OptInModule::types`), and the module path of
/// both (`Names::candidate_module_path`) counts the unloaded modules as loaded, which can make a
/// user module's bare name ambiguous (`using Sample` and `using std` beside `Sample::Tensor`, which
/// `value_pool` then spells in full). The other pools need
/// none: `member_pool` and `field_pool` serve a module or record that the source names (which
/// loads it), and `pattern_pool` holds only the cases and active patterns that resolve bare, which
/// an opt-in module's never do (`choose`). `opt_in_names_are_the_checker_names` (in `warnings.rs`)
/// keeps this equal to `Names`.
pub(crate) struct OptInNames {
    modules: Vec<OptInModule>,
}

pub(crate) struct OptInModule {
    /// The module's key, which is its name.
    key: &'static str,
    /// Its public functions, constants and extern functions that are not `hidden`, as
    /// `Names::functions` keys them (`Module.name`), with the word of their candidate signature.
    functions: Vec<(String, &'static str)>,
    /// The cases of its public unions, as `Names::cases` keys them (`Module.Case`).
    cases: Vec<String>,
    /// The types that a user module may name bare: its public record, union, extern type or type
    /// alias named after the module (`Tensor`, `WaitGroup`), if it has one. `type_choice` follows
    /// the module path of a bare name and takes the own type of the module it reaches when that
    /// type is visible; the other declarations of an opt-in module resolve only qualified
    /// (`choose`). The path reaches this std module unless a user module of the same name answers
    /// first (`Sample::Tensor` from the namespace `Sample`), so `type_pool` offers the type only
    /// where `Names::module_path_with`, with this module as if loaded, reaches it.
    types: Vec<&'static str>,
}

impl OptInNames {
    /// The names of the opt-in modules among `sources` (std paths and texts), in their order.
    pub(crate) fn read(sources: &[(&'static str, &'static str)]) -> Self {
        let modules = sources
            .iter()
            .filter_map(|(path, text)| {
                let key = crate::stdlib::module_name(path)?;
                if !crate::stdlib::is_opt_in(key) {
                    return None;
                }
                let program =
                    crate::parser::parse_with_source_all(text, 0, crate::syntax::Edition::LATEST)
                        .unwrap_or_else(|_| panic!("{path} parses"));
                let public = |visibility: Visibility| visibility == Visibility::Public;
                let functions =
                    program
                        .functions
                        .iter()
                        .map(|function| (&function.name.text, function.visibility, "function"))
                        .chain(
                            program.constants.iter().map(|constant| {
                                (&constant.name.text, constant.visibility, "constant")
                            }),
                        )
                        .chain(
                            program.externs.iter().map(|external| {
                                (&external.name.text, external.visibility, "function")
                            }),
                        )
                        .filter(|(_, visibility, _)| public(*visibility))
                        .map(|(name, _, word)| (format!("{key}.{name}"), word))
                        .filter(|(qualified, _)| !hidden(qualified))
                        .collect();
                let cases = program
                    .unions
                    .iter()
                    .filter(|union| public(union.visibility))
                    .flat_map(|union| &union.cases)
                    .map(|case| format!("{key}.{}", case.name.text))
                    .collect();
                let own_type = program
                    .records
                    .iter()
                    .map(|record| (&record.name, record.visibility))
                    .chain(
                        program
                            .unions
                            .iter()
                            .map(|union| (&union.name, union.visibility)),
                    )
                    .chain(
                        program
                            .extern_types
                            .iter()
                            .map(|handle| (&handle.name, handle.visibility)),
                    )
                    .chain(
                        program
                            .extern_classes
                            .iter()
                            .map(|class| (&class.name, class.visibility)),
                    )
                    .chain(
                        program
                            .extern_protocols
                            .iter()
                            .map(|protocol| (&protocol.name, protocol.visibility)),
                    )
                    .chain(
                        program
                            .extern_interfaces
                            .iter()
                            .map(|iface| (&iface.name, iface.visibility)),
                    )
                    .chain(
                        program
                            .type_aliases
                            .iter()
                            .map(|alias| (&alias.name, alias.visibility)),
                    )
                    .any(|(name, visibility)| name.text == key && public(visibility));
                Some(OptInModule {
                    key,
                    functions,
                    cases,
                    types: own_type.then_some(key).into_iter().collect(),
                })
            })
            .collect();
        Self { modules }
    }

    /// Every entry, as `module M`, `function M.f <word>`, `case M.C` and `type T M.T`, sorted
    /// (PB08 tests).
    #[cfg(test)]
    pub(super) fn entries(&self) -> Vec<String> {
        let mut entries = Vec::new();
        for module in &self.modules {
            entries.push(format!("module {}", module.key));
            for (key, word) in &module.functions {
                entries.push(format!("function {key} {word}"));
            }
            for key in &module.cases {
                entries.push(format!("case {key}"));
            }
            for name in &module.types {
                entries.push(format!("type {name} {}.{name}", module.key));
            }
        }
        entries.sort();
        entries
    }

    /// The modules that `names` does not hold: those that the check does not load.
    fn unloaded<'s>(&'s self, names: &'s Names) -> impl Iterator<Item = &'s OptInModule> {
        self.modules
            .iter()
            .filter(|module| !names.modules.contains_key(module.key))
    }
}

/// The opt-in names of the embedded std sources, read on the first use in this process.
fn opt_in_names() -> &'static OptInNames {
    static NAMES: std::sync::OnceLock<OptInNames> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| OptInNames::read(crate::stdlib::SOURCES))
}

#[cfg(test)]
thread_local! {
    /// How many times `type_pool` ran on this thread: each run looks up every type name of the
    /// program, so only a diagnostic that is reported may build one (PB08).
    pub(crate) static TYPE_POOLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pooled(text: &str, group: u8) -> Pooled {
        let name = text.rsplit('.').next().unwrap().to_owned();
        Pooled {
            text: text.to_owned(),
            name,
            group,
            signature: String::new(),
        }
    }

    fn distance(a: &str, b: &str) -> usize {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        distance_within(&a, &b, a.len().max(b.len())).unwrap()
    }

    /// The full-matrix optimal string alignment distance, the reference of the band.
    fn reference(a: &[char], b: &[char]) -> usize {
        let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for (i, row) in rows.iter_mut().enumerate() {
            row[0] = i;
        }
        for (j, cell) in rows[0].iter_mut().enumerate() {
            *cell = j;
        }
        for i in 1..=a.len() {
            for j in 1..=b.len() {
                let cost = usize::from(a[i - 1] != b[j - 1]);
                let mut best = (rows[i - 1][j] + 1)
                    .min(rows[i][j - 1] + 1)
                    .min(rows[i - 1][j - 1] + cost);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    best = best.min(rows[i - 2][j - 2] + 1);
                }
                rows[i][j] = best;
            }
        }
        rows[a.len()][b.len()]
    }

    #[test]
    fn the_band_agrees_with_the_full_matrix() {
        let mut words: Vec<Vec<char>> = vec![Vec::new()];
        for length in 1..=5 {
            for bits in 0..(3usize.pow(length)) {
                let mut word = Vec::new();
                let mut rest = bits;
                for _ in 0..length {
                    word.push(['a', 'b', 'c'][rest % 3]);
                    rest /= 3;
                }
                words.push(word);
            }
        }
        for a in words.iter().step_by(7) {
            for b in words.iter().step_by(5) {
                let expected = reference(a, b);
                for limit in 0..=3 {
                    assert_eq!(
                        distance_within(a, b, limit),
                        (expected <= limit).then_some(expected),
                        "{a:?} {b:?} {limit}"
                    );
                }
            }
        }
    }

    #[test]
    fn distances_are_damerau_levenshtein() {
        assert_eq!(distance("cnt", "count"), 2);
        assert_eq!(distance("lenght", "length"), 1);
        assert_eq!(distance("Strng", "string"), 2);
        assert_eq!(distance("Circl", "Circle"), 1);
        assert_eq!(distance("abc", "abc"), 0);
        assert_eq!(distance("", "ab"), 2);
        assert_eq!(limit("cnt"), 1);
        assert_eq!(limit("count"), 2);
        // The band gives the same answers, and a long name is cheap.
        let chars = |text: &str| text.chars().collect::<Vec<_>>();
        assert_eq!(
            distance_within(&chars("lenght"), &chars("length"), 2),
            Some(1)
        );
        assert_eq!(distance_within(&chars("cnt"), &chars("count"), 1), None);
        assert_eq!(distance_within(&chars("abcdef"), &chars("badcfe"), 2), None);
        assert_eq!(
            distance_within(&chars("abcdef"), &chars("badcfe"), 3),
            Some(3)
        );
        let long: Vec<char> = "x".repeat(32_768).chars().collect();
        let mut near = long.clone();
        near[100] = 'y';
        assert_eq!(distance_within(&long, &near, 2), Some(1));
        assert_eq!(distance_within(&long, &long[..10], 2), None);
    }

    #[test]
    fn qualified_names_come_first_and_win_when_alone() {
        let pool = vec![
            pooled("String.len", 1),
            pooled("Utf8String.len", 1),
            pooled("count", 0),
        ];
        let found = suggest("len", &pool);
        assert_eq!(
            found.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
            ["String.len", "Utf8String.len"]
        );
        assert!(best(&found).is_none());
        let found = suggest("len", &pool[..1]);
        assert_eq!(best(&found).unwrap().text, "String.len");
    }

    #[test]
    fn near_names_are_limited_by_length_and_ranked() {
        let pool = vec![
            pooled("count", 0),
            pooled("cnt2", 1),
            pooled("counts", 1),
            pooled("cut", 1),
        ];
        let found = suggest("cnt", &pool);
        assert_eq!(
            found
                .iter()
                .map(|s| (s.text.as_str(), s.distance))
                .collect::<Vec<_>>(),
            [("cnt2", 1), ("cut", 1)]
        );
        assert!(suggest("cnt", &pool[..1]).is_empty());
        let found = suggest("countt", &pool);
        assert_eq!(found[0].text, "count");
        assert_eq!(best(&found).unwrap().text, "count");
        let found = suggest("x", &[pooled("y", 0), pooled("M.x", 1)]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, "M.x");
    }
}
