use super::*;

#[path = "semantic_api.rs"]
mod api;
pub use api::ResolvedApi;
pub(super) use api::collect as collect_api;
pub(crate) use api::key as api_key;

#[derive(Clone, Debug)]
pub struct SemanticEntry {
    pub span: Span,
    pub detail: String,
    pub target: Option<Span>,
    pub priority: u8,
}

#[derive(Clone, Debug)]
pub struct DocumentSymbol {
    pub name: String,
    pub detail: String,
    pub kind: u8,
    pub span: Span,
    pub selection: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SymbolKind {
    Module,
    Record,
    Union,
    Case,
    Field,
    Alias,
    Class,
    Method,
    Function,
    Extern,
    Const,
    Parameter,
    Local,
}

impl SymbolKind {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Record => "record",
            Self::Union => "union",
            Self::Case => "union case",
            Self::Field => "field",
            Self::Alias => "type alias",
            Self::Class => "class",
            Self::Method => "method",
            Self::Function => "function",
            Self::Extern => "extern function",
            Self::Const => "const",
            Self::Parameter => "parameter",
            Self::Local => "local",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Declaration,
    Write,
    Read,
}

#[derive(Clone, Debug)]
pub struct Definition {
    pub name: String,
    pub kind: SymbolKind,
    /// The name identifier only.
    pub span: Span,
    pub module: String,
    /// The record of a field or the union of a case.
    pub container: Option<usize>,
    pub detail: String,
    pub public: bool,
    pub exported: bool,
    /// `name: type` for each parameter of a function or extern.
    pub parameters: Vec<String>,
    pub result: String,
    /// A function whose calls depend only on `detail` (`CheckedFunction::plain_signature`).
    pub plain_signature: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Reference {
    pub span: Span,
    pub definition: usize,
    pub role: Role,
}

#[derive(Clone, Copy, Debug)]
pub struct LocalScope {
    pub definition: usize,
    pub visible: Span,
}

#[derive(Clone, Debug, Default)]
pub struct SemanticIndex {
    pub entries: Vec<SemanticEntry>,
    pub symbols: Vec<DocumentSymbol>,
    pub documentation: Vec<(Span, String)>,
    pub definitions: Vec<Definition>,
    /// Sorted by source and start.
    pub references: Vec<Reference>,
    pub scopes: Vec<LocalScope>,
    /// Record-typed expressions and the definition of their record.
    pub receivers: Vec<(Span, usize)>,
    pub builtin_references: Vec<(Span, Builtin)>,
    /// C15: spans of shorthand record fields (`Rec { x }`, `{ r with x }`, `Rec { x }` pattern)
    /// where one source token names both the field and the local variable.
    pub shorthand_fields: BTreeSet<(Option<usize>, usize, usize)>,
    /// Set before analysis to request resolved API facts; ordinary indexing leaves this absent.
    pub resolved_api: Option<Result<ResolvedApi, Diagnostic>>,
}

impl SemanticIndex {
    pub fn is_shorthand_field(&self, span: Span) -> bool {
        self.shorthand_fields
            .contains(&(span.source, span.start, span.end))
    }
    /// The definition or reference at `offset`, or else one that ends there.
    pub fn occurrence_at(&self, source: usize, offset: usize) -> Option<Reference> {
        let mut touching = None;
        for occurrence in self.all_occurrences() {
            if occurrence.span.source != Some(source) {
                continue;
            }
            if occurrence.span.start <= offset && offset < occurrence.span.end {
                return Some(occurrence);
            }
            if occurrence.span.end == offset && touching.is_none() {
                touching = Some(occurrence);
            }
        }
        touching
    }

    /// Every spelling of `definition`, ordered by source and start.
    pub fn occurrences(&self, definition: usize) -> Vec<Reference> {
        let mut found: Vec<_> = self
            .all_occurrences()
            .filter(|occurrence| occurrence.definition == definition)
            .collect();
        found.sort_by_key(|occurrence| (occurrence.span.source, occurrence.span.start));
        found.dedup_by_key(|occurrence| (occurrence.span.source, occurrence.span.start));
        found
    }

    /// Definitions as declarations, then references.
    pub fn all_occurrences(&self) -> impl Iterator<Item = Reference> + '_ {
        self.definitions
            .iter()
            .enumerate()
            .map(|(definition, item)| Reference {
                span: item.span,
                definition,
                role: Role::Declaration,
            })
            .chain(self.references.iter().copied())
    }

    /// Keeps only references whose source text spells their definition or its owning alias.
    pub(crate) fn retain_spelled(&mut self, texts: &[&str]) {
        self.retain_spelled_subset(texts, None);
    }

    /// `retain_spelled`, skipping sources marked `true` in `skip_sources`.
    pub(crate) fn retain_spelled_subset(&mut self, texts: &[&str], skip_sources: Option<&[bool]>) {
        let definitions = &self.definitions;
        self.references.retain(|reference| {
            if let (Some(skip), Some(source)) = (skip_sources, reference.span.source)
                && skip.get(source).copied().unwrap_or(false)
            {
                return false;
            }
            let spelling = reference
                .span
                .source
                .and_then(|source| texts.get(source))
                .and_then(|text| text.get(reference.span.start..reference.span.end));
            let definition = &definitions[reference.definition];
            spelling == Some(definition.name.as_str())
                || (definition.kind == SymbolKind::Function
                    && BORROWING_APIS.iter().any(|(value, _, owned)| {
                        value.split_once('.')
                            == Some((definition.module.as_str(), definition.name.as_str()))
                            && spelling == owned.rsplit('.').next()
                    }))
        });
        let shorthands = &self.shorthand_fields;
        let key = |reference: &Reference| {
            (
                reference.span.source,
                reference.span.start,
                reference.span.end,
                shorthands
                    .contains(&(
                        reference.span.source,
                        reference.span.start,
                        reference.span.end,
                    ))
                    .then_some(reference.definition),
            )
        };
        self.references.sort_by_key(key);
        self.references.dedup_by_key(|reference| key(reference));
    }

    fn define(&mut self, definition: Definition) -> usize {
        self.definitions.push(definition);
        self.definitions.len() - 1
    }

    fn reference(&mut self, span: Span, definition: usize, role: Role) {
        self.references.push(Reference {
            span,
            definition,
            role,
        });
    }

    pub fn doc_for(&self, target: Span) -> Option<&str> {
        self.documentation
            .iter()
            .find(|(span, _)| *span == target)
            .map(|(_, text)| text.as_str())
    }

    fn document(&mut self, name: &Ident, doc: Option<&Documentation>) {
        if let Some(doc) = doc {
            self.documentation
                .push((name.span, crate::doctest::render_doc(&doc.text)));
        }
    }

    pub fn at(&self, source: usize, offset: usize) -> Option<&SemanticEntry> {
        self.entries
            .iter()
            .filter(|entry| {
                entry.span.source == Some(source)
                    && entry.span.start <= offset
                    && offset < entry.span.end
            })
            .min_by_key(|entry| (entry.span.end - entry.span.start, entry.priority))
    }

    fn symbol(&mut self, name: &Ident, kind: u8, end: Span, detail: String) {
        self.symbols.push(DocumentSymbol {
            name: name.text.clone(),
            detail: detail.clone(),
            kind,
            span: name.span.through(end),
            selection: name.span,
        });
        self.entries.push(SemanticEntry {
            span: name.span,
            detail,
            target: Some(name.span),
            priority: 2,
        });
    }
}

fn packed_field_suffix(pf: crate::check::PackedField) -> String {
    if pf.width == 1 {
        format!(" (bit {}, 1 bit)", pf.offset)
    } else {
        format!(
            " (bits {}..{}, {} bits)",
            pf.offset,
            pf.offset + pf.width - 1,
            pf.width
        )
    }
}

fn record_header_detail(record: &RecordDecl, typed_name: &str) -> String {
    if let Some((backing, _)) = record.packed {
        format!("@packed({}) record {typed_name}", backing.name())
    } else if record.soa.is_some() {
        format!("@soa record {typed_name}")
    } else {
        format!("record {typed_name}")
    }
}
/// Checker ids linked to the definitions of their declarations.
struct Links {
    records: Vec<Option<usize>>,
    unions: Vec<Option<usize>>,
    /// Extern types by qualified name.
    handles: BTreeMap<String, usize>,
    /// Functions, externs, and constants by qualified name. A function that stands for a message
    /// send (M02) is here under its own name and refers to the member that the send calls.
    callables: BTreeMap<String, usize>,
}

impl Links {
    fn type_reference(
        &self,
        index: &mut SemanticIndex,
        text: &str,
        span: Span,
        ty: &Type,
        types: &TypeContext<'_>,
    ) {
        let (definition, name) = match ty {
            Type::Record(id, _) => (self.records[*id], types.records[*id].name.as_str()),
            Type::Union(id, _) => (self.unions[*id], types.unions[*id].name.as_str()),
            Type::Handle(name, _) => (self.handles.get(name.as_ref()).copied(), name.as_ref()),
            _ => return,
        };
        let last = text.rsplit(['.', ':']).next().unwrap_or(text);
        // An alias spells another name; aliases have no references yet.
        if let Some(definition) = definition
            && name.rsplit('.').next() == Some(last)
        {
            let start = span.end.saturating_sub(last.len());
            index.reference(Span { start, ..span }, definition, Role::Read);
        }
    }
}

fn plain(
    name: &Ident,
    kind: SymbolKind,
    module: &str,
    detail: String,
    visibility: Visibility,
) -> Definition {
    Definition {
        name: name.text.clone(),
        kind,
        span: name.span,
        module: module.to_owned(),
        container: None,
        detail,
        public: visibility == Visibility::Public,
        exported: false,
        parameters: Vec::new(),
        result: String::new(),
        plain_signature: false,
    }
}

/// A type declared in the module `key` whose full name is `shown`, as source
/// code writes it: a type named after its module has the module's name.
fn type_name(shown: &str, key: &str, declared: &str) -> String {
    if module_stem(key) == declared {
        shown.to_owned()
    } else {
        format!("{shown}.{declared}")
    }
}

fn source_parameter_text(
    declaration: &FunctionDecl,
    function: &CheckedFunction,
    position: usize,
) -> Option<String> {
    let parameter = declaration.parameters.get(position)?;
    (matches!(
        parameter.ty.kind,
        TypeExprKind::Own(_) | TypeExprKind::Mut(_)
    ) || function.read_by_default.get(position) == Some(&true))
    .then(|| crate::docgen::type_text(&parameter.ty))
}

fn declaration_signature(
    declaration: &FunctionDecl,
    function: &CheckedFunction,
    types: &TypeContext<'_>,
) -> String {
    if !declaration
        .parameters
        .iter()
        .enumerate()
        .any(|(position, parameter)| {
            matches!(
                parameter.ty.kind,
                TypeExprKind::Own(_) | TypeExprKind::Mut(_)
            ) || function.read_by_default.get(position) == Some(&true)
        })
    {
        return function.signature.as_type().display(types);
    }
    function
        .signature
        .parameters
        .iter()
        .enumerate()
        .map(|(position, ty)| {
            source_parameter_text(declaration, function, position).unwrap_or_else(|| {
                let text = ty.display(types);
                if matches!(ty, Type::Function(..)) {
                    format!("({text})")
                } else {
                    text
                }
            })
        })
        .chain(std::iter::once(function.signature.result.display(types)))
        .collect::<Vec<_>>()
        .join(" -> ")
}

/// Defines every source declaration; fields and cases follow their container.
fn define_declarations(
    index: &mut SemanticIndex,
    modules: &[ModuleInput<'_>],
    functions: &[CheckedFunction],
    names: &Names,
    types: &TypeContext<'_>,
) -> Links {
    let record_ids: BTreeMap<&str, usize> = types
        .records
        .iter()
        .enumerate()
        .map(|(id, record)| (record.name.as_str(), id))
        .collect();
    let union_ids: BTreeMap<&str, usize> = types
        .unions
        .iter()
        .enumerate()
        .map(|(id, union)| (union.name.as_str(), id))
        .collect();
    let checked: BTreeMap<String, &CheckedFunction> = functions
        .iter()
        .map(|function| (function.qualified_name(), function))
        .collect();
    let mut links = Links {
        records: vec![None; types.records.len()],
        unions: vec![None; types.unions.len()],
        handles: BTreeMap::new(),
        callables: BTreeMap::new(),
    };
    // M02: the members of Objective-C classes and categories by the qualified name of their
    // owner and their own name.
    let mut objc_members: BTreeMap<(String, String), usize> = BTreeMap::new();
    for module in modules {
        let program = module.program;
        let name = module.name;
        let shown = names.module_display(name);
        let typed = |declared: &str| type_name(&shown, name, declared);
        for record in &program.records {
            if record.name.provenance == Provenance::Generated {
                continue;
            }
            let qualified = format!("{name}.{}", record.name.text);
            let id = record_ids.get(qualified.as_str()).copied();
            let container = index.define(plain(
                &record.name,
                SymbolKind::Record,
                name,
                record_header_detail(record, &typed(&record.name.text)),
                record.visibility,
            ));
            if let Some(id) = id {
                links.records[id] = Some(container);
            }
            if record.soa.is_some()
                && let Some(soa_id) = record_ids
                    .get(format!("{name}.{}Soa", record.name.text).as_str())
                    .copied()
            {
                links.records[soa_id] = Some(container);
            }
            for (position, field) in record.fields.iter().enumerate() {
                let detail = id
                    .and_then(|id| {
                        let checked = &types.records[id];
                        let (fname, ty) = checked.fields.get(position)?;
                        let suffix = checked
                            .packed
                            .as_ref()
                            .and_then(|p| p.fields.get(position).copied())
                            .map(packed_field_suffix)
                            .unwrap_or_default();
                        let mut_prefix = if field.mutable { "mut " } else { "" };
                        Some(format!(
                            "{mut_prefix}{fname}: {}{suffix}",
                            ty.display(types)
                        ))
                    })
                    .unwrap_or_else(|| field.name.text.clone());
                index.define(Definition {
                    container: Some(container),
                    ..plain(
                        &field.name,
                        SymbolKind::Field,
                        name,
                        detail,
                        record.visibility,
                    )
                });
            }
        }
        for union in &program.unions {
            if union.name.provenance == Provenance::Generated {
                continue;
            }
            let qualified = format!("{name}.{}", union.name.text);
            let id = union_ids.get(qualified.as_str()).copied();
            let container = index.define(plain(
                &union.name,
                SymbolKind::Union,
                name,
                format!("union {}", typed(&union.name.text)),
                union.visibility,
            ));
            if let Some(id) = id {
                links.unions[id] = Some(container);
            }
            for (position, case) in union.cases.iter().enumerate() {
                let payload = id
                    .and_then(|id| types.unions[id].cases.get(position))
                    .and_then(|(_, payload)| payload.as_ref());
                let case_name = format!("{}.{}", typed(&union.name.text), case.name.text);
                let detail = match payload {
                    Some(ty) => format!("{case_name} of {}", ty.display(types)),
                    None => case_name,
                };
                index.define(Definition {
                    container: Some(container),
                    ..plain(&case.name, SymbolKind::Case, name, detail, union.visibility)
                });
            }
        }
        for alias in &program.type_aliases {
            index.define(plain(
                &alias.name,
                SymbolKind::Alias,
                name,
                format!("type {}", typed(&alias.name.text)),
                alias.visibility,
            ));
        }
        for handle in &program.extern_types {
            let definition = index.define(plain(
                &handle.name,
                SymbolKind::Record,
                name,
                handle.header_with(&typed(&handle.name.text)),
                handle.visibility,
            ));
            links
                .handles
                .insert(format!("{name}.{}", handle.name.text), definition);
        }
        for class in &program.extern_classes {
            let definition = index.define(plain(
                &class.name,
                SymbolKind::Record,
                name,
                class.header_with(&typed(&class.name.text)),
                class.visibility,
            ));
            links
                .handles
                .insert(format!("{name}.{}", class.name.text), definition);
        }
        for protocol in &program.extern_protocols {
            let definition = index.define(plain(
                &protocol.name,
                SymbolKind::Record,
                name,
                protocol.header_with(&typed(&protocol.name.text)),
                protocol.visibility,
            ));
            links
                .handles
                .insert(format!("{name}.{}", protocol.name.text), definition);
        }
        for iface in &program.extern_interfaces {
            let definition = index.define(plain(
                &iface.name,
                SymbolKind::Record,
                name,
                iface.header_with(&typed(&iface.name.text)),
                iface.visibility,
            ));
            links
                .handles
                .insert(format!("{name}.{}", iface.name.text), definition);
            let qualified = format!("{name}.{}", iface.name.text);
            let container = Some(definition);
            for method in &iface.methods {
                let send = format!(
                    "{name}.$com${}${}",
                    qualified.replace('.', "$"),
                    method.name.text
                );
                let Some(function) = checked.get(&send) else {
                    continue;
                };
                let mut parameters = vec![format!("this: ref {}", iface.name.text)];
                let takes_nothing = matches!(
                    method.parameters.as_slice(),
                    [TypeExpr { kind: TypeExprKind::Named(word), .. }] if word == "unit"
                );
                if !takes_nothing {
                    parameters.extend(method.parameters.iter().enumerate().map(
                        |(position, parameter)| {
                            format!(
                                "arg{}: {}",
                                position + 1,
                                crate::docgen::type_text(parameter)
                            )
                        },
                    ));
                }
                let method_def = index.define(Definition {
                    container,
                    parameters,
                    result: crate::docgen::type_text(&method.result),
                    plain_signature: function.plain_signature(),
                    ..plain(
                        &method.name,
                        SymbolKind::Method,
                        name,
                        format!("{}.{}: {}", shown, iface.name.text, method.header()),
                        iface.visibility,
                    )
                });
                objc_members.insert((qualified.clone(), method.name.text.clone()), method_def);
            }
        }
        // M02, M03: a member is a method of its class, category or protocol. Its parameters are
        // those of the send, as the call writes them: the receiver first, then the declared ones,
        // in the words of the declaration (`Self` is the class or protocol that the call names).
        let owners = program
            .extern_classes
            .iter()
            .map(|class| {
                (
                    &class.name,
                    class.name.text.clone(),
                    class.visibility,
                    &class.members,
                )
            })
            .chain(program.extern_categories.iter().map(|category| {
                (
                    &category.name,
                    crate::docgen::type_text(&category.class),
                    category.visibility,
                    &category.members,
                )
            }))
            .chain(program.extern_protocols.iter().map(|protocol| {
                (
                    &protocol.name,
                    protocol.name.text.clone(),
                    protocol.visibility,
                    &protocol.members,
                )
            }));
        for (owner, receiver, visibility, members) in owners {
            let qualified = format!("{name}.{}", owner.text);
            let container = links.handles.get(&qualified).copied();
            for member in members {
                let send = format!(
                    "{name}.$objc${}${}",
                    qualified.replace('.', "$"),
                    member.name.text
                );
                let Some(function) = checked.get(&send) else {
                    continue;
                };
                let mut parameters = Vec::new();
                if member.class_method.is_none() {
                    // `init` consumes its receiver; every other member borrows it.
                    let mode = match function.signature.parameters.first() {
                        Some(Type::Reference(..)) => "ref",
                        _ => "own",
                    };
                    parameters.push(format!("receiver: {mode} {receiver}"));
                }
                // A method without arguments is written `unit -> R`; with a receiver the
                // `unit` is no argument of the call.
                let takes_nothing = matches!(
                    member.parameters.as_slice(),
                    [TypeExpr { kind: TypeExprKind::Named(word), .. }] if word == "unit"
                );
                if member.class_method.is_some() || !takes_nothing {
                    parameters.extend(member.parameters.iter().enumerate().map(
                        |(position, parameter)| {
                            format!(
                                "arg{}: {}",
                                position + 1,
                                crate::docgen::type_text(parameter)
                            )
                        },
                    ));
                }
                let definition = index.define(Definition {
                    container,
                    parameters,
                    result: crate::docgen::type_text(&member.result),
                    plain_signature: function.plain_signature(),
                    ..plain(
                        &member.name,
                        SymbolKind::Method,
                        name,
                        format!("{}.{}: {}", shown, owner.text, member.header()),
                        visibility,
                    )
                });
                objc_members.insert((qualified.clone(), member.name.text.clone()), definition);
            }
        }
        for constant in &program.constants {
            let detail = resolve_type(&constant.ty, name, names)
                .map(|ty| {
                    format!(
                        "const {shown}.{}: {}",
                        constant.name.text,
                        ty.display(types)
                    )
                })
                .unwrap_or_else(|_| constant.name.text.clone());
            let definition = index.define(plain(
                &constant.name,
                SymbolKind::Const,
                name,
                detail,
                constant.visibility,
            ));
            links
                .callables
                .insert(format!("{name}.{}", constant.name.text), definition);
        }
        let callables = program
            .functions
            .iter()
            .map(|declaration| {
                let labels = declaration
                    .parameters
                    .iter()
                    .map(|parameter| &parameter.name);
                (
                    &declaration.name,
                    labels.collect::<Vec<_>>(),
                    SymbolKind::Function,
                    declaration.visibility,
                    declaration.exported,
                    declaration.constant,
                    declaration.pure,
                    Some(declaration),
                )
            })
            .chain(program.externs.iter().map(|external| {
                (
                    &external.name,
                    Vec::new(),
                    SymbolKind::Extern,
                    external.visibility,
                    external.exported,
                    false,
                    false,
                    None,
                )
            }));
        for (declared, labels, kind, visibility, exported, constant, pure, declaration) in callables
        {
            let qualified = format!("{name}.{}", declared.text);
            let Some(function) = checked.get(&qualified) else {
                continue;
            };
            if declared.provenance == Provenance::Generated {
                continue;
            }
            let parameters = function
                .signature
                .parameters
                .iter()
                .enumerate()
                .map(|(position, ty)| {
                    let label = labels
                        .get(position)
                        .filter(|label| {
                            label.provenance == Provenance::User && !label.text.starts_with('$')
                        })
                        .map_or_else(
                            || format!("arg{}", position + 1),
                            |label| label.text.clone(),
                        );
                    let text = declaration
                        .and_then(|declaration| {
                            source_parameter_text(declaration, function, position)
                        })
                        .unwrap_or_else(|| ty.display(types));
                    format!("{label}: {text}")
                })
                .collect();
            let detail = if kind == SymbolKind::Extern {
                format!("extern def {shown}.{}", declared.text)
            } else {
                format!(
                    "{}{}def {shown}.{}{} :: {}",
                    function.origin.attribute_prefix(),
                    if constant {
                        "const "
                    } else if pure {
                        "pure "
                    } else {
                        ""
                    },
                    declared.text,
                    declaration.map_or_else(String::new, |d| {
                        crate::docgen::parameters_text(&d.type_parameters)
                    }),
                    declaration.map_or_else(
                        || function.signature.as_type().display(types),
                        |declaration| declaration_signature(declaration, function, types)
                    )
                ) + &declaration
                    .map(|declaration| {
                        crate::docgen::contract_lines(&declaration.contracts)
                            .into_iter()
                            .map(|line| format!("\n    {line}"))
                            .collect::<String>()
                    })
                    .unwrap_or_default()
            };
            let definition = index.define(Definition {
                exported,
                parameters,
                result: function.signature.result.display(types),
                plain_signature: function.plain_signature(),
                ..plain(declared, kind, name, detail, visibility)
            });
            links.callables.insert(qualified, definition);
        }
        for class in &program.classes {
            let container = index.define(plain(
                &class.name,
                SymbolKind::Class,
                name,
                format!("class {shown}.{}", class.name.text),
                Visibility::Public,
            ));
            for method in &class.methods {
                index.define(Definition {
                    container: Some(container),
                    ..plain(
                        &method.name,
                        SymbolKind::Method,
                        name,
                        format!(
                            "{}def {shown}.{}.{}",
                            if method.pure { "pure " } else { "" },
                            class.name.text,
                            method.name.text
                        ),
                        method.visibility,
                    )
                });
            }
        }
    }
    // M02: a call `Owner.member` calls the function that stands for the send. It refers to the
    // member's declaration, which a base class holds when `Owner` inherits the member.
    for function in functions {
        if let TypedExprKind::HostCall(import, _) = &function.body.kind
            && let Some(send) = &import.objc
            && let Some(member) = send.display.rsplit('.').next()
            && let Some(&definition) =
                objc_members.get(&(send.declaring.clone(), member.to_owned()))
        {
            links
                .callables
                .insert(function.qualified_name(), definition);
        }
        if let TypedExprKind::HostCall(import, _) = &function.body.kind
            && let Some(com) = &import.com
            && let Some(member) = com.display.rsplit('.').next()
            && let Some(&definition) = objc_members.get(&(com.declaring.clone(), member.to_owned()))
        {
            links
                .callables
                .insert(function.qualified_name(), definition);
        }
    }
    for ((owner, member), &fn_id) in &names.soa_calls {
        let Some(soa_id) = record_ids.get(owner.as_str()).copied() else {
            continue;
        };
        let Some(container) = links.records[soa_id] else {
            continue;
        };
        let target_def = match names
            .soa_field_calls
            .get(&(owner.clone(), member.clone()))
            .copied()
        {
            Some(field_idx) => container + 1 + field_idx,
            None => container,
        };
        if let Some(function) = functions.get(fn_id) {
            links
                .callables
                .insert(function.qualified_name(), target_def);
        }
    }
    links
}

#[cfg(test)]
thread_local! {
    /// How many times `collect` ran on this thread, which the W1005 tests count (G19).
    pub(crate) static COLLECTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn collect(
    modules: &[ModuleInput<'_>],
    functions: &[CheckedFunction],
    name_uses: &[Vec<(Span, NameTarget)>],
    names: &Names,
    types: TypeContext<'_>,
) -> SemanticIndex {
    collect_with_declarations(modules, functions, name_uses, names, types, None)
}

pub(super) fn collect_with_declarations(
    modules: &[ModuleInput<'_>],
    functions: &[CheckedFunction],
    name_uses: &[Vec<(Span, NameTarget)>],
    names: &Names,
    types: TypeContext<'_>,
    declarations: Option<&[(String, FunctionDecl)]>,
) -> SemanticIndex {
    #[cfg(test)]
    COLLECTIONS.with(|count| count.set(count.get() + 1));
    let mut index = SemanticIndex::default();
    let links = define_declarations(&mut index, modules, functions, names, &types);
    let links = &links;
    for module in modules {
        let program = module.program;
        let shown = names.module_display(module.name);
        let typed = |declared: &str| type_name(&shown, module.name, declared);
        let no_const_params = BTreeSet::new();
        for external in &program.externs {
            index.document(&external.name, external.doc.as_ref());
            index.symbol(
                &external.name,
                12,
                external.result.span,
                format!("extern def {shown}.{}", external.name.text),
            );
            for ty in external.parameters.iter().chain([&external.result]) {
                type_entry(
                    &mut index,
                    ty,
                    module.name,
                    functions,
                    names,
                    &types,
                    links,
                    &no_const_params,
                    true,
                );
            }
        }
        for record in &program.records {
            index.document(&record.name, record.doc.as_ref());
            let record_const_params = const_params_of(&record.parameters);
            let record_id = names
                .record(module.name, &record.name.text, record.name.span)
                .ok();
            index.symbol(
                &record.name,
                23,
                record
                    .fields
                    .last()
                    .map_or(record.name.span, |field| field.ty.span),
                record_header_detail(record, &typed(&record.name.text)),
            );
            for (position, field) in record.fields.iter().enumerate() {
                if let Some(id) = record_id
                    && types.records[id].packed.is_some()
                    && let Some(def_id) = links.records[id].map(|base| base + 1 + position)
                {
                    index.entries.push(SemanticEntry {
                        span: field.name.span,
                        detail: index.definitions[def_id].detail.clone(),
                        target: Some(field.name.span),
                        priority: 2,
                    });
                }
                if !matches!(field.ty.kind, TypeExprKind::Length(_)) {
                    type_entry(
                        &mut index,
                        &field.ty,
                        module.name,
                        functions,
                        names,
                        &types,
                        links,
                        &record_const_params,
                        true,
                    );
                }
            }
        }
        for union in &program.unions {
            if union.name.provenance == Provenance::Generated {
                continue;
            }
            let union_const_params = const_params_of(&union.parameters);
            index.document(&union.name, union.doc.as_ref());
            index.symbol(
                &union.name,
                10,
                union.cases.last().map_or(union.name.span, |case| {
                    case.payload.as_ref().map_or(case.name.span, |ty| ty.span)
                }),
                format!("union {}", typed(&union.name.text)),
            );
            for case in &union.cases {
                if let Some(ty) = &case.payload {
                    type_entry(
                        &mut index,
                        ty,
                        module.name,
                        functions,
                        names,
                        &types,
                        links,
                        &union_const_params,
                        true,
                    );
                }
            }
        }
        for handle in &program.extern_types {
            index.document(&handle.name, handle.doc.as_ref());
            index.symbol(
                &handle.name,
                23,
                handle.name.span,
                handle.header_with(&typed(&handle.name.text)),
            );
        }
        for class in &program.extern_classes {
            index.document(&class.name, class.doc.as_ref());
            index.symbol(
                &class.name,
                23,
                class.name.span,
                class.header_with(&typed(&class.name.text)),
            );
            for proto in &class.protocols {
                type_entry(
                    &mut index,
                    proto,
                    module.name,
                    functions,
                    names,
                    &types,
                    links,
                    &no_const_params,
                    true,
                );
            }
            let objc_info = names
                .objc
                .classes
                .get(&format!("{}.{}", module.name, class.name.text));
            for (mi, member) in class.members.iter().enumerate() {
                index.document(&member.name, member.doc.as_ref());
                if let (Some(imp), Some(imp_id)) = (
                    &member.implementation,
                    objc_info
                        .and_then(|c| c.members.get(mi))
                        .and_then(|m| m.implementation),
                ) && imp.span.source.is_some()
                    && let Some(&definition) =
                        links.callables.get(&functions[imp_id].qualified_name())
                {
                    let start = imp
                        .span
                        .end
                        .saturating_sub(index.definitions[definition].name.len());
                    if start >= imp.span.start {
                        index.reference(Span { start, ..imp.span }, definition, Role::Read);
                    }
                }
            }
        }
        for category in &program.extern_categories {
            for member in &category.members {
                index.document(&member.name, member.doc.as_ref());
            }
        }
        for iface in &program.extern_interfaces {
            index.document(&iface.name, iface.doc.as_ref());
            index.symbol(
                &iface.name,
                23,
                iface.name.span,
                iface.header_with(&typed(&iface.name.text)),
            );
            type_entry(
                &mut index,
                &iface.base,
                module.name,
                functions,
                names,
                &types,
                links,
                &no_const_params,
                true,
            );
            for method in &iface.methods {
                index.document(&method.name, method.doc.as_ref());
                for ty in method.parameters.iter().chain([&method.result]) {
                    type_entry(
                        &mut index,
                        ty,
                        module.name,
                        functions,
                        names,
                        &types,
                        links,
                        &no_const_params,
                        true,
                    );
                }
            }
        }
        for protocol in &program.extern_protocols {
            index.document(&protocol.name, protocol.doc.as_ref());
            index.symbol(
                &protocol.name,
                23,
                protocol.name.span,
                protocol.header_with(&typed(&protocol.name.text)),
            );
            for base in &protocol.bases {
                type_entry(
                    &mut index,
                    base,
                    module.name,
                    functions,
                    names,
                    &types,
                    links,
                    &no_const_params,
                    true,
                );
            }
            for member in &protocol.members {
                index.document(&member.name, member.doc.as_ref());
            }
        }
        for alias in &program.type_aliases {
            let alias_const_params = const_params_of(&alias.parameters);
            index.document(&alias.name, alias.doc.as_ref());
            index.symbol(
                &alias.name,
                26,
                alias.target.span,
                format!("type {}", typed(&alias.name.text)),
            );
            type_entry(
                &mut index,
                &alias.target,
                module.name,
                functions,
                names,
                &types,
                links,
                &alias_const_params,
                true,
            );
        }
        for constant in &program.constants {
            index.document(&constant.name, constant.doc.as_ref());
            let detail = resolve_type(&constant.ty, module.name, names)
                .map(|ty| {
                    format!(
                        "const {shown}.{}: {}",
                        constant.name.text,
                        ty.display(&types)
                    )
                })
                .unwrap_or_else(|_| constant.name.text.clone());
            index.symbol(&constant.name, 14, constant.value.span, detail);
            type_entry(
                &mut index,
                &constant.ty,
                module.name,
                functions,
                names,
                &types,
                links,
                &no_const_params,
                true,
            );
        }
        for declaration in &program.functions {
            let fn_const_params = const_params_of(&declaration.type_parameters);
            index.document(&declaration.name, declaration.doc.as_ref());
            if let Some(function) = functions.iter().find(|function| {
                function.module == module.name && function.name == declaration.name.text
            }) {
                index.symbol(
                    &declaration.name,
                    12,
                    declaration.body.span,
                    format!(
                        "{}{}def {shown}.{}{} :: {}",
                        function.origin.attribute_prefix(),
                        if declaration.constant {
                            "const "
                        } else if declaration.pure {
                            "pure "
                        } else {
                            ""
                        },
                        function.name,
                        crate::docgen::parameters_text(&declaration.type_parameters),
                        declaration_signature(declaration, function, &types)
                    ) + &crate::docgen::contract_lines(&declaration.contracts)
                        .into_iter()
                        .map(|line| format!("\n    {line}"))
                        .collect::<String>(),
                );
            }
            for parameter in &declaration.parameters {
                type_entry(
                    &mut index,
                    &parameter.ty,
                    module.name,
                    functions,
                    names,
                    &types,
                    links,
                    &fn_const_params,
                    true,
                );
            }
            type_entry(
                &mut index,
                &declaration.result,
                module.name,
                functions,
                names,
                &types,
                links,
                &fn_const_params,
                true,
            );
            for ty in constraint_types(&declaration.constraints) {
                type_entry(
                    &mut index,
                    ty,
                    module.name,
                    functions,
                    names,
                    &types,
                    links,
                    &fn_const_params,
                    true,
                );
            }
        }
        for class in &program.classes {
            index.document(&class.name, class.doc.as_ref());
            index.symbol(
                &class.name,
                5,
                class
                    .methods
                    .last()
                    .map_or(class.name.span, |method| method.result.span),
                format!("class {shown}.{}", class.name.text),
            );
            for ty in constraint_types(&class.superclasses) {
                type_entry(
                    &mut index,
                    ty,
                    module.name,
                    functions,
                    names,
                    &types,
                    links,
                    &no_const_params,
                    true,
                );
            }
            for method in &class.methods {
                index.document(&method.name, method.doc.as_ref());
                for ty in method.parameters.iter().chain([&method.result]) {
                    type_entry(
                        &mut index,
                        ty,
                        module.name,
                        functions,
                        names,
                        &types,
                        links,
                        &no_const_params,
                        true,
                    );
                }
                index.symbol(
                    &method.name,
                    6,
                    method.result.span,
                    format!(
                        "{}def {shown}.{}.{}",
                        if method.pure { "pure " } else { "" },
                        class.name.text,
                        method.name.text
                    ),
                );
            }
        }
        for instance in &program.instances {
            type_entry(
                &mut index,
                &instance.ty,
                module.name,
                functions,
                names,
                &types,
                links,
                &no_const_params,
                true,
            );
            for ty in instance
                .extra_args
                .iter()
                .chain(constraint_types(&instance.constraints))
            {
                type_entry(
                    &mut index,
                    ty,
                    module.name,
                    functions,
                    names,
                    &types,
                    links,
                    &no_const_params,
                    true,
                );
            }
            index.symbol(
                &instance.class,
                5,
                instance
                    .methods
                    .last()
                    .map_or(instance.ty.span, |method| method.body.span),
                format!("instance {}", instance.class.text),
            );
        }
        for test in &program.tests {
            index.symbol(
                &Ident {
                    text: test.name.clone(),
                    span: test.name_span,
                    provenance: Provenance::User,
                },
                12,
                test.span,
                format!("test {:?}", test.name),
            );
        }
        for bench in &program.benches {
            index.symbol(
                &Ident {
                    text: bench.name.clone(),
                    span: bench.name_span,
                    provenance: Provenance::User,
                },
                12,
                bench.span,
                format!("bench {:?}", bench.name),
            );
        }
    }
    // A parenthesized name keeps the span of its parentheses (`(Legacy.old)`); the span of the
    // name itself, for the references of `index_function`.
    let mut names_in_parentheses: BTreeMap<(Option<usize>, usize, usize), Span> = BTreeMap::new();
    // The result names of the `@ensures` lines of each function (A21), by the function's name.
    let mut result_names: BTreeMap<(Option<usize>, usize), Vec<ResultName<'_>>> = BTreeMap::new();
    let mut decl_offset = 0usize;
    for module in modules {
        let program = module.program;
        let mod_fn_count = program.functions.len();
        let mod_decl_start = decl_offset;
        decl_offset += mod_fn_count;
        if module.origin != ModuleOrigin::User {
            continue;
        }
        for declaration in &program.functions {
            let names: Vec<_> = declaration
                .contracts
                .iter()
                .filter_map(|clause| {
                    let binder = clause.binder.as_ref().filter(|binder| binder.text != "_")?;
                    Some((binder, clause.condition.span))
                })
                .collect();
            if !names.is_empty() {
                let span = declaration.name.span;
                result_names.insert((span.source, span.start), names);
            }
        }
        // A function's contract lines are expressions of its own, outside its body (A21).
        let fn_bodies: Vec<(&Expr, BTreeSet<String>)> = match declarations {
            Some(decls) => decls[mod_decl_start..mod_decl_start + mod_fn_count]
                .iter()
                .flat_map(|(_, function)| {
                    let params = const_params_of(&function.type_parameters);
                    std::iter::once((&function.body, params.clone())).chain(
                        function
                            .contracts
                            .iter()
                            .map(move |clause| (&clause.condition, params.clone())),
                    )
                })
                .collect(),
            None => program
                .functions
                .iter()
                .flat_map(|function| {
                    let params = const_params_of(&function.type_parameters);
                    std::iter::once((&function.body, params.clone())).chain(
                        function
                            .contracts
                            .iter()
                            .map(move |clause| (&clause.condition, params.clone())),
                    )
                })
                .collect(),
        };
        let bodies = fn_bodies
            .into_iter()
            .chain(
                program
                    .classes
                    .iter()
                    .flat_map(|class| &class.defaults)
                    .chain(
                        program
                            .instances
                            .iter()
                            .flat_map(|instance| &instance.methods),
                    )
                    .map(|method| (&method.body, BTreeSet::new())),
            )
            .chain(
                program
                    .constants
                    .iter()
                    .map(|constant| (&constant.value, BTreeSet::new())),
            )
            .chain(
                program
                    .tests
                    .iter()
                    .map(|test| (&test.body, BTreeSet::new())),
            )
            .chain(
                program
                    .benches
                    .iter()
                    .map(|bench| (&bench.body, BTreeSet::new())),
            )
            .chain(program.entry.as_ref().map(|e| (e, BTreeSet::new())));
        for (body, body_const_params) in bodies {
            body.visit(&mut |expression| {
                if let ExprKind::Name(name)
                | ExprKind::Field(_, name)
                | ExprKind::OptionalField(_, name) = &expression.kind
                    && name.provenance == Provenance::User
                    && name.span.end != expression.span.end
                {
                    let span = expression.span;
                    names_in_parentheses.insert((span.source, span.start, span.end), name.span);
                }
                let mut annotations = Vec::new();
                expression_annotations(expression, &mut annotations);
                for ty in annotations {
                    type_entry(
                        &mut index,
                        ty,
                        module.name,
                        functions,
                        names,
                        &types,
                        links,
                        &body_const_params,
                        false,
                    );
                }
                // A type test `:? T` names a type as an annotation does (A24). Only a program
                // with anonymous unions has one, so no other index changes.
                let mut tested = Vec::new();
                type_tests(expression, &mut tested);
                for ty in tested {
                    type_entry(
                        &mut index,
                        ty,
                        module.name,
                        functions,
                        names,
                        &types,
                        links,
                        &body_const_params,
                        true,
                    );
                }
            });
        }
    }
    // A developer inspecting std itself needs its bodies, without inflating ordinary user indexes.
    let std_only = modules
        .iter()
        .all(|module| module.origin == ModuleOrigin::Std);
    for (position, function) in functions.iter().enumerate().filter(|(_, function)| {
        (std_only || function.origin.module == ModuleOrigin::User)
            && !function.name.starts_with("$soa$")
    }) {
        let uses = name_uses.get(position).map_or(&[][..], Vec::as_slice);
        let results = result_names
            .get(&(function.span.source, function.span.start))
            .map_or(&[][..], Vec::as_slice);
        index_function(
            &mut index,
            function,
            uses,
            results,
            functions,
            links,
            &types,
            &names_in_parentheses,
        );
    }
    index.entries.sort_by_key(|entry| {
        (
            entry.span.source,
            entry.span.start,
            entry.span.end,
            entry.priority,
        )
    });
    index
        .symbols
        .sort_by_key(|symbol| (symbol.selection.source, symbol.selection.start));
    // Keep distinct definitions at the same span so a synthetic builder operation cannot shadow
    // a spelled user reference before `retain_spelled_subset` drops unspelled entries (GB61).
    let key = |reference: &Reference| {
        (
            reference.span.source,
            reference.span.start,
            reference.span.end,
            reference.definition,
        )
    };
    index.references.sort_by_key(key);
    index.references.dedup_by_key(|reference| key(reference));
    index
}

/// Extracts `uses_type` entries from an already-built `SemanticIndex` without cloning the index
/// (PB35).
pub(super) fn type_uses_from_index(index: &SemanticIndex) -> Vec<kg_capture::TypeUse> {
    index
        .references
        .iter()
        .filter(|reference| reference.role == Role::Read)
        .filter_map(|reference| {
            let definition = &index.definitions[reference.definition];
            matches!(
                definition.kind,
                SymbolKind::Record | SymbolKind::Union | SymbolKind::Class
            )
            .then(|| kg_capture::TypeUse {
                span: reference.span,
                module: definition.module.clone(),
                name: definition.name.clone(),
            })
        })
        .collect()
}

/// Lightweight equivalent of [`collect`] when only KG `uses_type` edges are needed (PB35):
/// skips hover entries, document symbols, docs, scopes, and full expression walks.
pub(super) fn collect_type_uses(
    modules: &[ModuleInput<'_>],
    functions: &[CheckedFunction],
    name_uses: &[Vec<(Span, NameTarget)>],
    names: &Names,
    types: TypeContext<'_>,
    declarations: Option<&[(String, FunctionDecl)]>,
) -> Vec<kg_capture::TypeUse> {
    let record_ids: BTreeMap<&str, usize> = types
        .records
        .iter()
        .enumerate()
        .map(|(id, record)| (record.name.as_str(), id))
        .collect();
    let union_ids: BTreeMap<&str, usize> = types
        .unions
        .iter()
        .enumerate()
        .map(|(id, union)| (union.name.as_str(), id))
        .collect();
    let mut defs: Vec<(String, String)> = Vec::new();
    let mut record_defs: Vec<Option<usize>> = vec![None; types.records.len()];
    let mut union_defs: Vec<Option<usize>> = vec![None; types.unions.len()];
    let mut handle_defs: BTreeMap<String, usize> = BTreeMap::new();
    for module in modules {
        let program = module.program;
        let name = module.name;
        for record in &program.records {
            if record.name.provenance == Provenance::Generated {
                continue;
            }
            let def = defs.len();
            defs.push((name.to_owned(), record.name.text.clone()));
            let qualified = format!("{name}.{}", record.name.text);
            if let Some(&id) = record_ids.get(qualified.as_str()) {
                record_defs[id] = Some(def);
            }
            if record.soa.is_some()
                && let Some(&soa_id) =
                    record_ids.get(format!("{name}.{}Soa", record.name.text).as_str())
            {
                record_defs[soa_id] = Some(def);
            }
        }
        for union in &program.unions {
            if union.name.provenance == Provenance::Generated {
                continue;
            }
            let def = defs.len();
            defs.push((name.to_owned(), union.name.text.clone()));
            let qualified = format!("{name}.{}", union.name.text);
            if let Some(&id) = union_ids.get(qualified.as_str()) {
                union_defs[id] = Some(def);
            }
        }
        for handle in &program.extern_types {
            let def = defs.len();
            defs.push((name.to_owned(), handle.name.text.clone()));
            handle_defs.insert(format!("{name}.{}", handle.name.text), def);
        }
        for class in &program.extern_classes {
            let def = defs.len();
            defs.push((name.to_owned(), class.name.text.clone()));
            handle_defs.insert(format!("{name}.{}", class.name.text), def);
        }
        for protocol in &program.extern_protocols {
            let def = defs.len();
            defs.push((name.to_owned(), protocol.name.text.clone()));
            handle_defs.insert(format!("{name}.{}", protocol.name.text), def);
        }
        for iface in &program.extern_interfaces {
            let def = defs.len();
            defs.push((name.to_owned(), iface.name.text.clone()));
            handle_defs.insert(format!("{name}.{}", iface.name.text), def);
        }
    }

    struct TypeDefLinks<'a> {
        records: &'a [Option<usize>],
        unions: &'a [Option<usize>],
        handles: &'a BTreeMap<String, usize>,
    }

    fn walk_type_expr(
        out: &mut Vec<(Span, usize)>,
        expression: &TypeExpr,
        module: &str,
        names: &Names,
        types: &TypeContext<'_>,
        links: &TypeDefLinks<'_>,
    ) {
        if let Ok(ty) = resolve_type(expression, module, names) {
            let head = match &expression.kind {
                TypeExprKind::Named(text) => Some((text.as_str(), expression.span)),
                TypeExprKind::Apply(head, _) => Some((head.text.as_str(), head.span)),
                _ => None,
            };
            if let Some((text, span)) = head {
                let target = match &ty {
                    Type::Record(id, _) => {
                        Some((links.records[*id], types.records[*id].name.as_str()))
                    }
                    Type::Union(id, _) => {
                        Some((links.unions[*id], types.unions[*id].name.as_str()))
                    }
                    Type::Handle(name, _) => {
                        Some((links.handles.get(name.as_ref()).copied(), name.as_ref()))
                    }
                    _ => None,
                };
                if let Some((Some(def), full_name)) = target {
                    let last = text.rsplit(['.', ':']).next().unwrap_or(text);
                    if full_name.rsplit('.').next() == Some(last) {
                        let start = span.end.saturating_sub(last.len());
                        out.push((Span { start, ..span }, def));
                    }
                }
            }
        }
        let mut recurse =
            |inner: &TypeExpr| walk_type_expr(out, inner, module, names, types, links);
        match &expression.kind {
            TypeExprKind::Apply(head, arguments) => {
                if crate::numeric::fixed_point_bits(&head.text).is_none() {
                    arguments.iter().for_each(&mut recurse);
                }
            }
            TypeExprKind::Regions(inner, _)
            | TypeExprKind::Own(inner)
            | TypeExprKind::Mut(inner)
            | TypeExprKind::Pure(inner)
            | TypeExprKind::Quantified(_, inner)
            | TypeExprKind::Reference(inner, _)
            | TypeExprKind::Array(inner)
            | TypeExprKind::ArrayView(inner)
            | TypeExprKind::List(inner) => recurse(inner),
            TypeExprKind::FixedArray(element, _) => recurse(element),
            TypeExprKind::Tuple(elements) => elements.iter().for_each(&mut recurse),
            TypeExprKind::AnonymousUnion(elements) => elements.iter().for_each(&mut recurse),
            TypeExprKind::Function(parameters, result) => {
                parameters.iter().for_each(&mut recurse);
                recurse(result);
            }
            _ => {}
        }
    }

    let links = TypeDefLinks {
        records: &record_defs,
        unions: &union_defs,
        handles: &handle_defs,
    };
    let mut raw: Vec<(Span, usize)> = Vec::new();
    for module in modules {
        let program = module.program;
        let mut visit_ty =
            |ty: &TypeExpr| walk_type_expr(&mut raw, ty, module.name, names, &types, &links);
        for external in &program.externs {
            for ty in external.parameters.iter().chain([&external.result]) {
                visit_ty(ty);
            }
        }
        for record in &program.records {
            for field in &record.fields {
                if !matches!(field.ty.kind, TypeExprKind::Length(_)) {
                    visit_ty(&field.ty);
                }
            }
        }
        for union in &program.unions {
            if union.name.provenance == Provenance::Generated {
                continue;
            }
            for case in &union.cases {
                if let Some(ty) = &case.payload {
                    visit_ty(ty);
                }
            }
        }
        for class in &program.extern_classes {
            for proto in &class.protocols {
                visit_ty(proto);
            }
        }
        for iface in &program.extern_interfaces {
            visit_ty(&iface.base);
            for method in &iface.methods {
                for ty in method.parameters.iter().chain([&method.result]) {
                    visit_ty(ty);
                }
            }
        }
        for protocol in &program.extern_protocols {
            for base in &protocol.bases {
                visit_ty(base);
            }
        }
        for alias in &program.type_aliases {
            visit_ty(&alias.target);
        }
        for constant in &program.constants {
            visit_ty(&constant.ty);
        }
        for declaration in &program.functions {
            for parameter in &declaration.parameters {
                visit_ty(&parameter.ty);
            }
            visit_ty(&declaration.result);
            for ty in constraint_types(&declaration.constraints) {
                visit_ty(ty);
            }
        }
        for class in &program.classes {
            for ty in constraint_types(&class.superclasses) {
                visit_ty(ty);
            }
            for method in &class.methods {
                for ty in method.parameters.iter().chain([&method.result]) {
                    visit_ty(ty);
                }
            }
        }
        for instance in &program.instances {
            visit_ty(&instance.ty);
            for ty in instance
                .extra_args
                .iter()
                .chain(constraint_types(&instance.constraints))
            {
                visit_ty(ty);
            }
        }
    }
    let mut decl_offset = 0usize;
    for module in modules {
        let program = module.program;
        let mod_fn_count = program.functions.len();
        let mod_decl_start = decl_offset;
        decl_offset += mod_fn_count;
        if module.origin != ModuleOrigin::User {
            continue;
        }
        let fn_bodies: Vec<&Expr> = match declarations {
            Some(decls) => decls[mod_decl_start..mod_decl_start + mod_fn_count]
                .iter()
                .flat_map(|(_, function)| {
                    std::iter::once(&function.body)
                        .chain(function.contracts.iter().map(|clause| &clause.condition))
                })
                .collect(),
            None => program
                .functions
                .iter()
                .flat_map(|function| {
                    std::iter::once(&function.body)
                        .chain(function.contracts.iter().map(|clause| &clause.condition))
                })
                .collect(),
        };
        let bodies = fn_bodies
            .into_iter()
            .chain(
                program
                    .classes
                    .iter()
                    .flat_map(|class| &class.defaults)
                    .chain(
                        program
                            .instances
                            .iter()
                            .flat_map(|instance| &instance.methods),
                    )
                    .map(|method| &method.body),
            )
            .chain(program.constants.iter().map(|constant| &constant.value))
            .chain(program.tests.iter().map(|test| &test.body))
            .chain(program.benches.iter().map(|bench| &bench.body))
            .chain(program.entry.as_ref());
        for body in bodies {
            body.visit(&mut |expression| {
                let mut visit_ty = |ty: &TypeExpr| {
                    walk_type_expr(&mut raw, ty, module.name, names, &types, &links)
                };
                let mut annotations = Vec::new();
                expression_annotations(expression, &mut annotations);
                for ty in annotations {
                    visit_ty(ty);
                }
                let mut tested = Vec::new();
                type_tests(expression, &mut tested);
                for ty in tested {
                    visit_ty(ty);
                }
            });
        }
    }
    let std_only = modules
        .iter()
        .all(|module| module.origin == ModuleOrigin::Std);
    for (position, _) in functions.iter().enumerate().filter(|(_, function)| {
        (std_only || function.origin.module == ModuleOrigin::User)
            && !function.name.starts_with("$soa$")
    }) {
        let uses = name_uses.get(position).map_or(&[][..], Vec::as_slice);
        for &(span, ref target) in uses {
            let def = match *target {
                NameTarget::Record(id) => record_defs[id],
                NameTarget::Union(id) => union_defs[id],
                _ => None,
            };
            if let Some(def) = def {
                raw.push((span, def));
            }
        }
    }
    raw.sort_by_key(|(span, _)| (span.source, span.start, span.end));
    raw.dedup_by_key(|(span, _)| (span.source, span.start, span.end));
    raw.into_iter()
        .map(|(span, def)| {
            let (module, name) = &defs[def];
            kg_capture::TypeUse {
                span,
                module: module.clone(),
                name: name.clone(),
            }
        })
        .collect()
}

/// The name that an `@ensures` line gives the result (A21), with the line's condition, where it
/// is seen.
type ResultName<'a> = (&'a Ident, Span);

/// The `@ensures` line of `results` whose condition holds `span`.
fn ensures_line(results: &[ResultName<'_>], span: Span) -> Option<usize> {
    results.iter().position(|(_, condition)| {
        condition.source == span.source
            && condition.start <= span.start
            && span.end <= condition.end
    })
}

/// Hover entries, local definitions and scopes, and references of one body.
#[allow(clippy::too_many_arguments)]
fn index_function(
    index: &mut SemanticIndex,
    function: &CheckedFunction,
    uses: &[(Span, NameTarget)],
    results: &[ResultName<'_>],
    functions: &[CheckedFunction],
    links: &Links,
    types: &TypeContext<'_>,
    names_in_parentheses: &BTreeMap<(Option<usize>, usize, usize), Span>,
) {
    let mut locals: BTreeMap<usize, &Local> = function
        .parameters
        .iter()
        .map(|local| (local.id, local))
        .collect();
    let mut parameters: BTreeSet<usize> = locals.keys().copied().collect();
    let body_end = function.body.span.end;
    let mut scopes: Vec<(usize, usize, usize)> = function
        .parameters
        .iter()
        .map(|local| (local.id, local.span.end, body_end))
        .collect();
    let mut writes = BTreeSet::new();
    let pipe_topic_spans: BTreeSet<(Option<usize>, usize, usize)> = uses
        .iter()
        .filter_map(|(span, target)| match target {
            NameTarget::PipeTopic { .. } => Some((span.source, span.start, span.end)),
            _ => None,
        })
        .collect();
    let mut expressions = Vec::new();
    let mut pending: Vec<&TypedExpr> = uses
        .iter()
        .filter_map(|(_, target)| match target {
            NameTarget::ElidedExpr(expr) => Some(expr.as_ref()),
            _ => None,
        })
        .chain(std::iter::once(&function.body))
        .collect();
    while let Some(expression) = pending.pop() {
        // GA07: inner nodes of a place-stage `$` copy carry `$`'s span for ownership diagnostics;
        // `NameTarget::PipeTopic` supplies the single semantic entry and receiver at that span.
        if pipe_topic_spans.contains(&(
            expression.span.source,
            expression.span.start,
            expression.span.end,
        )) {
            continue;
        }
        let end = expression.span.end;
        match &expression.kind {
            TypedExprKind::Block { bindings, .. } => {
                for (local, value) in bindings {
                    locals.insert(local.id, local);
                    // A `let rec` name is in scope in its own function, and every member of a group
                    // in all of them (B09): its scope starts where the group's first name ends.
                    let start = match &value.kind {
                        TypedExprKind::Lambda(lam) if !lam.recursive.is_empty() => {
                            lam.recursive[0].span.end
                        }
                        _ => value.span.end,
                    };
                    scopes.push((local.id, start, end));
                }
            }
            TypedExprKind::Lambda(lam) => {
                for local in &lam.parameters {
                    locals.insert(local.id, local);
                    parameters.insert(local.id);
                    scopes.push((local.id, local.span.end, end));
                }
            }
            TypedExprKind::ForRange(fr) => {
                locals.insert(fr.local.id, &fr.local);
                scopes.push((fr.local.id, fr.local.span.end, end));
            }
            TypedExprKind::ForEach(fe) => {
                locals.insert(fe.local.id, &fe.local);
                scopes.push((fe.local.id, fe.local.span.end, end));
            }
            TypedExprKind::Match(m) => {
                for arm in &m.arms {
                    for alternative in &arm.alternatives {
                        for (local, _) in &alternative.bindings {
                            locals.insert(local.id, local);
                            scopes.push((local.id, local.span.end, arm.body.span.end));
                        }
                    }
                }
            }
            TypedExprKind::Assign(target, _) if matches!(target.kind, TypedExprKind::Local(_)) => {
                writes.insert((target.span.start, target.span.end));
            }
            _ => {}
        }
        // A conversion or implicit borrow that the checker inserts (an index to `i64`, a pure
        // function passed as an effectful one, an argument lent to a read parameter) has the span
        // of its operand, so a hover there shows the operand's type.
        if !matches!(&expression.kind,
            TypedExprKind::Cast(operand)
                | TypedExprKind::SaturatingIndex(operand)
                | TypedExprKind::Borrow(operand, _)
                if operand.span == expression.span)
            && !matches!(&expression.kind, TypedExprKind::FromEnd { .. })
            && !(expression.span.source.is_some() && expression.span.start == expression.span.end)
        {
            expressions.push(expression);
        }
        // GA08: the builtin callee of an implicit `Rc.get`/`Arc.get` has no entry of its own.
        match &expression.kind {
            TypedExprKind::Call(_, arguments) if implicit_dereference(expression) => {
                pending.extend(arguments);
            }
            _ => pending.extend(expression.children()),
        }
    }
    let mut definitions = BTreeMap::new();
    let mut by_span: BTreeMap<(Option<usize>, usize, usize), usize> = BTreeMap::new();
    for local in locals
        .values()
        .filter(|local| local.provenance == Provenance::User)
    {
        let key = (local.span.source, local.span.start, local.span.end);
        if let Some(&definition) = by_span.get(&key) {
            definitions.insert(local.id, definition);
            continue;
        }
        let detail = format!("{}: {}", local.name, local.ty.display(types));
        index.entries.push(SemanticEntry {
            span: local.span,
            detail: detail.clone(),
            target: Some(local.span),
            priority: 0,
        });
        let kind = if parameters.contains(&local.id) {
            SymbolKind::Parameter
        } else {
            SymbolKind::Local
        };
        let definition = index.define(Definition {
            name: local.name.clone(),
            kind,
            span: local.span,
            module: function.module.clone(),
            container: None,
            detail,
            public: false,
            exported: false,
            parameters: Vec::new(),
            result: String::new(),
            plain_signature: false,
        });
        by_span.insert(key, definition);
        definitions.insert(local.id, definition);
    }
    // A21: the woven body binds the result once, as a generated local that every `@ensures` line
    // reads; each line's name is a definition of its own, seen in that line's condition.
    let result = locals
        .values()
        .find(|local| local.provenance == Provenance::Generated && local.name == "$contract.result")
        .map(|local| (local.id, local.ty.display(types)));
    let mut result_definitions = Vec::new();
    if let Some((_, ty)) = &result {
        for (name, condition) in results {
            let detail = format!("{}: {ty}", name.text);
            index.entries.push(SemanticEntry {
                span: name.span,
                detail: detail.clone(),
                target: Some(name.span),
                priority: 0,
            });
            let definition = index.define(Definition {
                name: name.text.clone(),
                kind: SymbolKind::Parameter,
                span: name.span,
                module: function.module.clone(),
                container: None,
                detail,
                public: false,
                exported: false,
                parameters: Vec::new(),
                result: String::new(),
                plain_signature: false,
            });
            index.scopes.push(LocalScope {
                definition,
                visible: *condition,
            });
            result_definitions.push(definition);
        }
    }
    let mut scoped = BTreeSet::new();
    for (id, start, end) in scopes {
        if let Some(&definition) = definitions.get(&id)
            && start <= end
            && scoped.insert(id)
        {
            let source = index.definitions[definition].span.source;
            index.scopes.push(LocalScope {
                definition,
                visible: Span { start, end, source },
            });
        }
    }
    for expression in expressions {
        // A parenthesized name (`(x)`) keeps the span of its parentheses; it is spelled by the
        // name inside.
        let spelled = names_in_parentheses
            .get(&(
                expression.span.source,
                expression.span.start,
                expression.span.end,
            ))
            .copied()
            .unwrap_or(expression.span);
        // The result read in an `@ensures` line is that line's name; the woven body's own read of
        // it is no source.
        let line = match (&expression.kind, &result) {
            (TypedExprKind::Local(id), Some((result, _))) if id == result => {
                let line = ensures_line(results, expression.span);
                if line.is_none() {
                    continue;
                }
                line
            }
            _ => None,
        };
        if let Some(line) = line {
            let (name, _) = results[line];
            index.entries.push(SemanticEntry {
                span: expression.span,
                detail: format!("{}: {}", name.text, expression.ty.display(types)),
                target: Some(name.span),
                priority: 0,
            });
            index.reference(spelled, result_definitions[line], Role::Read);
            continue;
        }
        // GA10: an omitted `$` of `lhs |?> fn` shares `lhs`'s span (`pipe_stage`); skip its
        // payload-typed entry so hover at `lhs` shows the written expression's type.
        if let TypedExprKind::Local(id) = expression.kind
            && locals.get(&id).is_some_and(|local| {
                local.provenance == Provenance::Generated
                    && local.name == crate::parser::PIPE_TOPIC
                    && expression.span == local.span
            })
        {
            continue;
        }
        if let TypedExprKind::UnionPayload { value, .. } = &expression.kind
            && value.span == expression.span
        {
            continue;
        }
        let target = match &expression.kind {
            TypedExprKind::Local(id) => locals.get(id).map(|local| local.span),
            TypedExprKind::Function(FunctionRef::User(id))
            | TypedExprKind::GenericFunction(id, _) => Some(functions[*id].span),
            TypedExprKind::Record(_) => type_target(&expression.ty, types),
            _ => None,
        };
        // A generated local (an `@old` value, say) has no name that the source spells.
        let detail = if let TypedExprKind::Local(id) = expression.kind {
            locals
                .get(&id)
                .filter(|local| !local.name.starts_with('$'))
                .map(|local| format!("{}: {}", local.name, expression.ty.display(types)))
                .unwrap_or_else(|| expression.ty.display(types))
        } else {
            expression.ty.display(types)
        };
        // GA08: an implicit dereference ranks below the expression written at its span, which
        // has the same span; it stays an entry for the receivers of `.` below.
        let priority = if implicit_dereference(expression) {
            2
        } else {
            u8::from(!matches!(expression.kind, TypedExprKind::Local(_)))
        };
        index.entries.push(SemanticEntry {
            span: expression.span,
            detail,
            target,
            priority,
        });
        let callee = match &expression.kind {
            TypedExprKind::Function(FunctionRef::User(id))
            | TypedExprKind::GenericFunction(id, _) => Some(*id),
            // A constant is a call whose callee has no span.
            TypedExprKind::Call(callee, arguments)
                if arguments.is_empty() && callee.span.source.is_none() =>
            {
                match callee.kind {
                    TypedExprKind::Function(FunctionRef::User(id)) => Some(id),
                    _ => None,
                }
            }
            _ => None,
        };
        if let TypedExprKind::Local(id) = &expression.kind
            && let Some(&definition) = definitions.get(id)
        {
            let span = (expression.span.start, expression.span.end);
            let role = if writes.contains(&span) {
                Role::Write
            } else {
                Role::Read
            };
            index.reference(spelled, definition, role);
        }
        if let Some(id) = callee
            && expression.span.source.is_some()
            && let Some(&definition) = links.callables.get(&functions[id].qualified_name())
        {
            if let Some(fn_rest) = functions[id].name.strip_prefix("$soa$") {
                let end_trim = if fn_rest.contains("$col_mut$") {
                    Some(4usize)
                } else if fn_rest.contains("$col$") {
                    Some(0usize)
                } else {
                    None
                };
                if let Some(trim) = end_trim {
                    let end = spelled.end.saturating_sub(trim);
                    let start = end.saturating_sub(index.definitions[definition].name.len());
                    if start >= spelled.start && start < end {
                        index.reference(
                            Span {
                                start,
                                end,
                                ..spelled
                            },
                            definition,
                            Role::Read,
                        );
                    }
                }
            } else {
                // A qualified spelling ends with the function name: the declared one, which is the
                // member's name for the function that stands for a message send (M02).
                let start = spelled
                    .end
                    .saturating_sub(index.definitions[definition].name.len());
                if start >= spelled.start {
                    index.reference(Span { start, ..spelled }, definition, Role::Read);
                }
            }
        }
        let mut ty = &expression.ty;
        while let Type::Reference(inner, _) = ty {
            ty = inner;
        }
        if let Type::Record(id, _) = ty
            && let Some(definition) = links.records[*id]
        {
            index.receivers.push((expression.span, definition));
        }
    }
    for &(span, ref target) in uses {
        let (definition, role) = match *target {
            NameTarget::Function(id) => (
                links
                    .callables
                    .get(&functions[id].qualified_name())
                    .copied(),
                Role::Read,
            ),
            NameTarget::Record(id) => {
                if types.records[id].soa_for.is_some()
                    && let Some(def_id) = links.records[id]
                {
                    index.entries.push(SemanticEntry {
                        span,
                        detail: index.definitions[def_id].detail.clone(),
                        target: Some(index.definitions[def_id].span),
                        priority: 0,
                    });
                }
                (links.records[id], Role::Read)
            }
            NameTarget::Union(id) => (links.unions[id], Role::Read),
            NameTarget::Field(id, field, shorthand) => {
                if shorthand {
                    index
                        .shorthand_fields
                        .insert((span.source, span.start, span.end));
                } else if types.records[id].packed.is_some()
                    && let Some(def_id) = links.records[id].map(|record| record + 1 + field)
                {
                    index.entries.push(SemanticEntry {
                        span,
                        detail: index.definitions[def_id].detail.clone(),
                        target: Some(index.definitions[def_id].span),
                        priority: 0,
                    });
                }
                (
                    links.records[id].map(|record| record + 1 + field),
                    Role::Read,
                )
            }
            NameTarget::Case(id, case) => {
                (links.unions[id].map(|union| union + 1 + case), Role::Read)
            }
            NameTarget::Local(id) => (definitions.get(&id).copied(), Role::Declaration),
            NameTarget::ElidedExpr(_) => continue,
            NameTarget::PipeTopic {
                ref ty,
                root,
                single_local,
            } => {
                let target = locals.get(&root).map(|local| local.span);
                let detail = if single_local {
                    locals
                        .get(&root)
                        .filter(|local| !local.name.starts_with('$'))
                        .map(|local| format!("{}: {}", local.name, ty.display(types)))
                        .unwrap_or_else(|| ty.display(types))
                } else {
                    ty.display(types)
                };
                index.entries.push(SemanticEntry {
                    span,
                    detail,
                    target,
                    priority: 0,
                });
                let mut receiver_ty = ty;
                while let Type::Reference(inner, _)
                | Type::Shared(inner, SharedKind::Rc | SharedKind::Arc) = receiver_ty
                {
                    receiver_ty = inner;
                }
                if let Type::Record(id, _) = receiver_ty
                    && let Some(definition) = links.records[*id]
                {
                    index.receivers.push((span, definition));
                }
                continue;
            }
            NameTarget::Builtin(builtin) => {
                index.builtin_references.push((span, builtin));
                continue;
            }
        };
        if let Some(definition) = definition {
            index.reference(span, definition, role);
        }
    }
}

/// GA08: whether `expression` is a dereference that the checker inserts with the span of its
/// operand: the `Dereference` of a reborrow (`reborrow_operand`) or of `autoderef_read`, and the
/// `Rc.get`/`Arc.get` call under the latter. A hover there shows the type of the expression
/// written at the span, not the dereferenced one.
fn implicit_dereference(expression: &TypedExpr) -> bool {
    match &expression.kind {
        TypedExprKind::Dereference(operand) => operand.span == expression.span,
        TypedExprKind::Call(callee, arguments) => {
            arguments.len() == 1
                && callee.span == expression.span
                && matches!(
                    callee.kind,
                    TypedExprKind::Function(FunctionRef::Builtin(BuiltinInstance {
                        builtin: Builtin::RcGet | Builtin::ArcGet,
                        ..
                    }))
                )
        }
        _ => false,
    }
}

/// The types of the type tests `:? T` (A24) in the patterns that `expression` holds itself: the
/// arms of a `match`, of a function with guards and of a handler, the pattern of a `for`, and the
/// statements of a computation. The expressions inside those patterns and statements are visited
/// by themselves.
fn constraint_types(constraints: &[ConstraintExpr]) -> impl Iterator<Item = &TypeExpr> {
    constraints
        .iter()
        .flat_map(|constraint| std::iter::once(&constraint.ty).chain(&constraint.extra_args))
}

fn expression_annotations<'e>(expression: &'e Expr, found: &mut Vec<&'e TypeExpr>) {
    match &expression.kind {
        ExprKind::Block { bindings, .. } => {
            found.extend(
                bindings
                    .iter()
                    .filter_map(|binding| binding.annotation.as_ref()),
            );
        }
        ExprKind::ArenaCyclic(cyclic) => {
            found.extend(
                cyclic
                    .bindings
                    .iter()
                    .filter_map(|(_, ann, _)| ann.as_ref()),
            );
        }
        ExprKind::Cast(_, ty) => found.push(ty),
        ExprKind::NewArray(ty, ..) | ExprKind::NewList(ty, ..) => found.push(ty),
        ExprKind::TypeApply(_, args) => found.extend(args.iter()),
        ExprKind::Computation(_, block) => computation_annotations(block, found),
        _ => {}
    }
}

fn computation_annotations<'e>(block: &'e ComputationBlock, found: &mut Vec<&'e TypeExpr>) {
    use ComputationStatementKind::*;
    for statement in &block.statements {
        match &statement.kind {
            Let(binding, _) => found.extend(binding.annotation.as_ref()),
            LetAnd(bindings) => {
                found.extend(
                    bindings
                        .iter()
                        .filter_map(|binding| binding.annotation.as_ref()),
                );
            }
            Match(_, arms) => {
                for arm in arms {
                    computation_annotations(&arm.body, found);
                }
            }
            If(_, then_block, else_block) => {
                computation_annotations(then_block, found);
                if let Some(block) = else_block {
                    computation_annotations(block, found);
                }
            }
            IfLet(if_let) => {
                computation_annotations(&if_let.then_branch, found);
                if let Some(block) = &if_let.else_branch {
                    computation_annotations(block, found);
                }
            }
            For(_, _, body) | While(_, body) => computation_annotations(body, found),
            WhileLet(while_let) => computation_annotations(&while_let.body, found),
            Do(_) | Operation(..) | Expression(_) => {}
        }
    }
}

fn type_tests<'e>(expression: &'e Expr, found: &mut Vec<&'e TypeExpr>) {
    match &expression.kind {
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                pattern_type_tests(&arm.pattern, found);
            }
        }
        ExprKind::Try(handled) => {
            for arm in &handled.arms {
                pattern_type_tests(&arm.pattern, found);
            }
        }
        ExprKind::Block { bindings, .. } => {
            for binding in bindings {
                if let Some((pattern, _)) = binding.pattern.as_deref() {
                    pattern_type_tests(pattern, found);
                }
            }
        }
        ExprKind::For { pattern, .. } => pattern_type_tests(pattern, found),
        ExprKind::IfLet(if_let) => pattern_type_tests(&if_let.pattern, found),
        ExprKind::WhileLet(while_let) => pattern_type_tests(&while_let.pattern, found),
        ExprKind::Computation(_, block) => computation_type_tests(block, found),
        _ => {}
    }
}

fn computation_type_tests<'e>(block: &'e ComputationBlock, found: &mut Vec<&'e TypeExpr>) {
    use ComputationStatementKind::*;
    for statement in &block.statements {
        match &statement.kind {
            Match(_, arms) => {
                for arm in arms {
                    pattern_type_tests(&arm.pattern, found);
                    computation_type_tests(&arm.body, found);
                }
            }
            If(_, then_block, else_block) => {
                computation_type_tests(then_block, found);
                if let Some(block) = else_block {
                    computation_type_tests(block, found);
                }
            }
            IfLet(if_let) => {
                pattern_type_tests(&if_let.pattern, found);
                computation_type_tests(&if_let.then_branch, found);
                if let Some(block) = &if_let.else_branch {
                    computation_type_tests(block, found);
                }
            }
            For(pattern, _, body) => {
                pattern_type_tests(pattern, found);
                computation_type_tests(body, found);
            }
            While(_, body) => computation_type_tests(body, found),
            WhileLet(while_let) => {
                pattern_type_tests(&while_let.pattern, found);
                computation_type_tests(&while_let.body, found);
            }
            Let(binding, _) => {
                if let Some((pattern, _)) = binding.pattern.as_deref() {
                    pattern_type_tests(pattern, found);
                }
            }
            LetAnd(bindings) => {
                for binding in bindings {
                    if let Some((pattern, _)) = binding.pattern.as_deref() {
                        pattern_type_tests(pattern, found);
                    }
                }
            }
            Do(_) | Operation(..) | Expression(_) => {}
        }
    }
}

fn pattern_type_tests<'e>(pattern: &'e Pattern, found: &mut Vec<&'e TypeExpr>) {
    use PatternKind::*;
    match &pattern.kind {
        TypeTest(ty, ..) => found.push(ty),
        Apply(_, patterns) | Tuple(patterns) | Array(patterns) | List(patterns) => {
            for pattern in patterns {
                pattern_type_tests(pattern, found);
            }
        }
        ArrayRest(rest_pat) => {
            for pattern in rest_pat.prefix.iter().chain(&rest_pat.suffix) {
                pattern_type_tests(pattern, found);
            }
        }
        Record(_, fields) => {
            for field in fields {
                pattern_type_tests(&field.pattern, found);
            }
        }
        Cons(left, right) | Or(left, right) | And(left, right) => {
            pattern_type_tests(left, found);
            pattern_type_tests(right, found);
        }
        As(pattern, _) | Annotated(pattern, _) => pattern_type_tests(pattern, found),
        Wildcard | Binding(_) | Literal(_) | Argument(_, None) => {}
        Argument(_, Some(alternative)) => pattern_type_tests(alternative, found),
    }
}

fn type_target(ty: &Type, types: &TypeContext<'_>) -> Option<Span> {
    match ty {
        Type::Record(id, _) => Some(types.records[*id].span),
        // An anonymous union (A24) has no definition to go to: its synthesized declaration has no
        // source, and a default span would send the editor to the start of the current file.
        Type::Union(id, _) if types.unions[*id].is_anonymous() => None,
        Type::Union(id, _) => Some(types.unions[*id].span),
        _ => None,
    }
}

fn const_params_of(parameters: &[Ident]) -> BTreeSet<String> {
    parameters
        .iter()
        .filter_map(|p| {
            p.text
                .strip_prefix("#?")
                .or_else(|| p.text.strip_prefix('#'))
                .map(str::to_owned)
        })
        .collect()
}

fn const_ref_entry(
    index: &mut SemanticIndex,
    expression: &TypeExpr,
    module: &str,
    functions: &[CheckedFunction],
    names: &Names,
    links: &Links,
    const_params: &BTreeSet<String>,
) {
    let record = |index: &mut SemanticIndex, id: usize, span: Span| {
        if let Some(&definition) = links.callables.get(&functions[id].qualified_name()) {
            let start = span
                .end
                .saturating_sub(index.definitions[definition].name.len());
            if start >= span.start {
                index.reference(Span { start, ..span }, definition, Role::Read);
            }
        }
    };
    match &expression.kind {
        TypeExprKind::Named(name) => {
            if !const_params.contains(name)
                && let Some((id, _)) = names.const_scalar(module, name, expression.span)
            {
                record(index, id, expression.span);
            }
        }
        TypeExprKind::ConstExpr(expr) => {
            crate::check::const_type_expr::visit_referenced_const_spans_excluding(
                expr,
                module,
                names,
                const_params,
                &mut |id, span| record(index, id, span),
            );
        }
        TypeExprKind::Tuple(factors) => {
            for factor in factors {
                const_ref_entry(index, factor, module, functions, names, links, const_params);
            }
        }
        _ => {}
    }
}

/// Adds the hover entry (when `hover`) and the record, union, or constant reference of
/// a type expression and its parts.
#[allow(clippy::too_many_arguments)]
fn type_entry(
    index: &mut SemanticIndex,
    expression: &TypeExpr,
    module: &str,
    functions: &[CheckedFunction],
    names: &Names,
    types: &TypeContext<'_>,
    links: &Links,
    const_params: &BTreeSet<String>,
    hover: bool,
) {
    if let Ok(ty) = resolve_type(expression, module, names) {
        if hover {
            index.entries.push(SemanticEntry {
                span: expression.span,
                detail: ty.display(types),
                target: type_target(&ty, types),
                priority: 1,
            });
        }
        let head = match &expression.kind {
            TypeExprKind::Named(text) => Some((text.as_str(), expression.span)),
            TypeExprKind::Apply(head, _) => Some((head.text.as_str(), head.span)),
            _ => None,
        };
        if let Some((text, span)) = head {
            links.type_reference(index, text, span, &ty, types);
        }
    }
    let mut recurse = |inner: &TypeExpr| {
        type_entry(
            index,
            inner,
            module,
            functions,
            names,
            types,
            links,
            const_params,
            hover,
        );
    };
    match &expression.kind {
        TypeExprKind::Apply(head, arguments) => {
            if crate::numeric::fixed_point_bits(&head.text).is_none() {
                let lengths = names
                    .named_type(module, &head.text, head.span)
                    .map(|named| names.length_parameters(named))
                    .unwrap_or_default();
                for (position, argument) in arguments.iter().enumerate() {
                    if lengths.get(position).copied().unwrap_or(false) {
                        const_ref_entry(
                            index,
                            argument,
                            module,
                            functions,
                            names,
                            links,
                            const_params,
                        );
                    } else {
                        type_entry(
                            index,
                            argument,
                            module,
                            functions,
                            names,
                            types,
                            links,
                            const_params,
                            hover,
                        );
                    }
                }
            }
        }
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner) => recurse(inner),
        TypeExprKind::FixedArray(element, length) => {
            type_entry(
                index,
                element,
                module,
                functions,
                names,
                types,
                links,
                const_params,
                hover,
            );
            const_ref_entry(index, length, module, functions, names, links, const_params);
        }
        TypeExprKind::Tuple(elements) => elements.iter().for_each(&mut recurse),
        TypeExprKind::AnonymousUnion(elements) => elements.iter().for_each(&mut recurse),
        TypeExprKind::Function(parameters, result) => {
            parameters.iter().for_each(&mut recurse);
            recurse(result);
        }
        _ => {}
    }
}

/// Stable cross-run identity of a `Definition` when merging a cached dependency-package semantic
/// slice into a reduced analysis's `SemanticIndex` (PB29 Phase 3).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum DefKey {
    /// A definition inside a dependency source: exact span, kind, and name.
    Dep {
        source: usize,
        start: usize,
        end: usize,
        kind: SymbolKind,
        name: String,
    },
    /// A top-level definition in a root or std source: `(module, kind, container_name, name)` so
    /// line-offset shifts in root files still bind references from retained dependency bodies.
    External {
        module: String,
        kind: SymbolKind,
        container: Option<String>,
        name: String,
    },
}

fn def_key_of(defs: &[Definition], index: usize, is_dep: &[bool]) -> DefKey {
    let def = &defs[index];
    if let Some(source) = def
        .span
        .source
        .filter(|&s| is_dep.get(s).copied().unwrap_or(false))
    {
        DefKey::Dep {
            source,
            start: def.span.start,
            end: def.span.end,
            kind: def.kind,
            name: def.name.clone(),
        }
    } else {
        let container = def
            .container
            .and_then(|c| defs.get(c))
            .map(|parent| parent.name.clone());
        DefKey::External {
            module: def.module.clone(),
            kind: def.kind,
            container,
            name: def.name.clone(),
        }
    }
}

/// Cached dependency-package portion of `SemanticIndex` extracted from a full editor analysis
/// (`PB29` Phase 3): preserves all dependency definitions, references inside skipped bodies,
/// workspace symbols, documentation, scopes, hover entries, receivers, and builtin references.
#[derive(Clone, Debug, Default)]
pub(crate) struct DependencySemantic {
    entries: Vec<(SemanticEntry, Option<DefKey>)>,
    symbols: Vec<DocumentSymbol>,
    documentation: Vec<(Span, String)>,
    definitions: Vec<Definition>,
    references: Vec<(Span, DefKey, Role)>,
    scopes: Vec<LocalScope>,
    receivers: Vec<(Span, DefKey)>,
    builtin_references: Vec<(Span, Builtin)>,
    shorthand_fields: BTreeSet<(Option<usize>, usize, usize)>,
}

pub(crate) fn extract_dependency_semantic(
    index: &SemanticIndex,
    is_dep: &[bool],
) -> DependencySemantic {
    let in_dep = |span: Span| {
        span.source
            .is_some_and(|s| is_dep.get(s).copied().unwrap_or(false))
    };
    let mut old_to_dep: BTreeMap<usize, usize> = BTreeMap::new();
    let mut ext_target_defs: BTreeMap<(Option<usize>, usize, usize), usize> = BTreeMap::new();
    let mut definitions = Vec::new();
    for (old_idx, def) in index.definitions.iter().enumerate() {
        if in_dep(def.span) {
            let local_idx = definitions.len();
            old_to_dep.insert(old_idx, local_idx);
            definitions.push(def.clone());
        } else {
            ext_target_defs
                .entry((def.span.source, def.span.start, def.span.end))
                .or_insert(old_idx);
        }
    }
    for def in &mut definitions {
        def.container = def.container.and_then(|c| old_to_dep.get(&c).copied());
    }
    let references = index
        .references
        .iter()
        .filter(|r| in_dep(r.span))
        .map(|r| {
            (
                r.span,
                def_key_of(&index.definitions, r.definition, is_dep),
                r.role,
            )
        })
        .collect();
    let scopes = index
        .scopes
        .iter()
        .filter(|sc| in_dep(sc.visible))
        .filter_map(|sc| {
            Some(LocalScope {
                definition: *old_to_dep.get(&sc.definition)?,
                visible: sc.visible,
            })
        })
        .collect();
    let receivers = index
        .receivers
        .iter()
        .filter(|(span, _)| in_dep(*span))
        .map(|&(span, def)| (span, def_key_of(&index.definitions, def, is_dep)))
        .collect();
    DependencySemantic {
        entries: index
            .entries
            .iter()
            .filter(|e| in_dep(e.span))
            .map(|e| {
                let ext_key = e
                    .target
                    .filter(|t| !in_dep(*t))
                    .and_then(|t| ext_target_defs.get(&(t.source, t.start, t.end)).copied())
                    .map(|def_idx| def_key_of(&index.definitions, def_idx, is_dep));
                (e.clone(), ext_key)
            })
            .collect(),
        symbols: index
            .symbols
            .iter()
            .filter(|s| in_dep(s.selection))
            .cloned()
            .collect(),
        documentation: index
            .documentation
            .iter()
            .filter(|(sp, _)| in_dep(*sp))
            .cloned()
            .collect(),
        definitions,
        references,
        scopes,
        receivers,
        builtin_references: index
            .builtin_references
            .iter()
            .filter(|(sp, _)| in_dep(*sp))
            .cloned()
            .collect(),
        shorthand_fields: index
            .shorthand_fields
            .iter()
            .filter(|&&(source, _, _)| {
                source.is_some_and(|s| is_dep.get(s).copied().unwrap_or(false))
            })
            .copied()
            .collect(),
    }
}

pub(crate) fn merge_dependency_semantic(
    reduced: &mut SemanticIndex,
    cached: &DependencySemantic,
    is_dep: &[bool],
) {
    let in_dep = |span: Span| {
        span.source
            .is_some_and(|s| is_dep.get(s).copied().unwrap_or(false))
    };
    let old_defs = std::mem::take(&mut reduced.definitions);
    let mut reduced_remap: Vec<Option<usize>> = vec![None; old_defs.len()];
    let mut new_defs: Vec<Definition> =
        Vec::with_capacity(old_defs.len() + cached.definitions.len());
    for (old_idx, def) in old_defs.iter().enumerate() {
        if !in_dep(def.span) {
            let new_idx = new_defs.len();
            reduced_remap[old_idx] = Some(new_idx);
            new_defs.push(def.clone());
        }
    }
    for def in &mut new_defs {
        def.container = def
            .container
            .and_then(|c| reduced_remap.get(c).copied().flatten());
    }
    let dep_base = new_defs.len();
    for def in &cached.definitions {
        let mut cloned = def.clone();
        cloned.container = cloned.container.map(|c| dep_base + c);
        new_defs.push(cloned);
    }
    let mut lookup: BTreeMap<DefKey, usize> = BTreeMap::new();
    for idx in 0..new_defs.len() {
        lookup
            .entry(def_key_of(&new_defs, idx, is_dep))
            .or_insert(idx);
    }
    for (old_idx, def) in old_defs.iter().enumerate() {
        if in_dep(def.span) {
            let key = def_key_of(&old_defs, old_idx, is_dep);
            reduced_remap[old_idx] = lookup.get(&key).copied();
        }
    }
    reduced.definitions = new_defs;
    reduced.entries.retain(|e| !in_dep(e.span));
    reduced
        .entries
        .extend(cached.entries.iter().map(|(entry, ext_key)| {
            let mut cloned = entry.clone();
            if let Some(key) = ext_key {
                cloned.target = lookup.get(key).map(|&idx| reduced.definitions[idx].span);
            }
            cloned
        }));
    reduced.entries.sort_by_key(|entry| {
        (
            entry.span.source,
            entry.span.start,
            entry.span.end,
            entry.priority,
        )
    });
    reduced.symbols.retain(|s| !in_dep(s.selection));
    reduced.symbols.extend(cached.symbols.iter().cloned());
    reduced
        .symbols
        .sort_by_key(|symbol| (symbol.selection.source, symbol.selection.start));
    reduced.documentation.retain(|(sp, _)| !in_dep(*sp));
    reduced
        .documentation
        .extend(cached.documentation.iter().cloned());
    reduced.builtin_references.retain(|(sp, _)| !in_dep(*sp));
    reduced
        .builtin_references
        .extend(cached.builtin_references.iter().cloned());
    reduced
        .shorthand_fields
        .retain(|&(source, _, _)| !source.is_some_and(|s| is_dep.get(s).copied().unwrap_or(false)));
    reduced
        .shorthand_fields
        .extend(cached.shorthand_fields.iter().copied());
    let old_scopes = std::mem::take(&mut reduced.scopes);
    reduced.scopes = old_scopes
        .into_iter()
        .filter(|sc| !in_dep(sc.visible))
        .filter_map(|sc| {
            Some(LocalScope {
                definition: reduced_remap.get(sc.definition).copied().flatten()?,
                visible: sc.visible,
            })
        })
        .chain(cached.scopes.iter().map(|sc| LocalScope {
            definition: dep_base + sc.definition,
            visible: sc.visible,
        }))
        .collect();
    let old_receivers = std::mem::take(&mut reduced.receivers);
    reduced.receivers = old_receivers
        .into_iter()
        .filter(|(sp, _)| !in_dep(*sp))
        .filter_map(|(sp, def)| Some((sp, reduced_remap.get(def).copied().flatten()?)))
        .chain(
            cached
                .receivers
                .iter()
                .filter_map(|(sp, key)| Some((*sp, *lookup.get(key)?))),
        )
        .collect();
    let old_refs = std::mem::take(&mut reduced.references);
    reduced.references = old_refs
        .into_iter()
        .filter(|r| !in_dep(r.span))
        .filter_map(|r| {
            Some(Reference {
                span: r.span,
                definition: reduced_remap.get(r.definition).copied().flatten()?,
                role: r.role,
            })
        })
        .chain(cached.references.iter().filter_map(|(span, key, role)| {
            Some(Reference {
                span: *span,
                definition: *lookup.get(key)?,
                role: *role,
            })
        }))
        .collect();
    let shorthands = &reduced.shorthand_fields;
    let ref_key = |reference: &Reference| {
        (
            reference.span.source,
            reference.span.start,
            reference.span.end,
            shorthands
                .contains(&(
                    reference.span.source,
                    reference.span.start,
                    reference.span.end,
                ))
                .then_some(reference.definition),
        )
    };
    reduced.references.sort_by_key(ref_key);
    reduced
        .references
        .dedup_by_key(|reference| ref_key(reference));
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    #[test]
    fn std_only_inspections_include_builtin_references_in_unused_bodies() {
        let source = "def make :: unit -> Vec<i64> = \\() -> Vec.push 1 (Vec.empty())\n";
        let inputs = [crate::SourceInput {
            path: "std/Builder.tz",
            text: source,
            origin: ModuleOrigin::Std,
            namespace: "",
            edition: crate::syntax::Edition::E2026,
            package: None,
            scope: None,
            target: crate::target::TargetProfile::host(),
            orphan_as_dependency: false,
        }];
        let mut index = SemanticIndex::default();
        crate::analyze_inputs_semantic(&inputs, &mut index).unwrap();
        assert!(index.builtin_references.iter().any(|(span, builtin)| {
            *builtin == Builtin::VecPush && &source[span.start..span.end] == "Vec.push"
        }));
    }

    #[test]
    fn dependency_semantic_rebinds_external_entry_targets_on_root_offset_shift() {
        let dep_src = "def call_back :: i64 -> i64 = \\x -> Main.root_helper x\ndef unused_fn :: i64 -> i64 = \\x -> x * 2\n";
        let main_v1 =
            "def root_helper :: i64 -> i64 = \\n -> n + 10\ndef main :: unit -> i32 = \\() -> 0\n";
        let main_v2 = "// line 1\n// line 2\n// line 3\ndef root_helper :: i64 -> i64 = \\n -> n + 10\ndef main :: unit -> i32 = \\() ->\n    let _ = Dep.call_back 3\n    0\n";
        let sdk_pkg = crate::package::PackageId {
            name: "sdk".into(),
            root: std::path::PathBuf::from("sdk"),
        };
        let inputs_v1 = [
            crate::SourceInput {
                path: "Main.tz",
                text: main_v1,
                origin: ModuleOrigin::User,
                namespace: "",
                edition: crate::syntax::Edition::E2027,
                package: None,
                scope: None,
                target: crate::target::TargetProfile::host(),
                orphan_as_dependency: false,
            },
            crate::SourceInput {
                path: "Dep.tz",
                text: dep_src,
                origin: ModuleOrigin::User,
                namespace: "",
                edition: crate::syntax::Edition::E2027,
                package: Some(&sdk_pkg),
                scope: None,
                target: crate::target::TargetProfile::host(),
                orphan_as_dependency: false,
            },
        ];
        let mut cache = Vec::new();
        let mut warm_v1 = SemanticIndex::default();
        crate::analyze_inputs_for_editor_cached(
            &inputs_v1,
            &mut warm_v1,
            crate::parallel::Parallelism::SEQUENTIAL,
            true,
            &mut cache,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(cache.len(), 1);

        let inputs_v2 = [
            crate::SourceInput {
                path: "Main.tz",
                text: main_v2,
                origin: ModuleOrigin::User,
                namespace: "",
                edition: crate::syntax::Edition::E2027,
                package: None,
                scope: None,
                target: crate::target::TargetProfile::host(),
                orphan_as_dependency: false,
            },
            crate::SourceInput {
                path: "Dep.tz",
                text: dep_src,
                origin: ModuleOrigin::User,
                namespace: "",
                edition: crate::syntax::Edition::E2027,
                package: Some(&sdk_pkg),
                scope: None,
                target: crate::target::TargetProfile::host(),
                orphan_as_dependency: false,
            },
        ];
        let mut warm_v2 = SemanticIndex::default();
        crate::analyze_inputs_for_editor_cached(
            &inputs_v2,
            &mut warm_v2,
            crate::parallel::Parallelism::SEQUENTIAL,
            true,
            &mut cache,
            |_, _| {},
        )
        .unwrap();
        let mut cold_v2 = SemanticIndex::default();
        let mut empty = Vec::new();
        crate::analyze_inputs_for_editor_cached(
            &inputs_v2,
            &mut cold_v2,
            crate::parallel::Parallelism::SEQUENTIAL,
            false,
            &mut empty,
            |_, _| {},
        )
        .unwrap();
        let call_offset = dep_src.find("Main.root_helper").unwrap() + "Main.".len();
        let warm_target = warm_v2.at(1, call_offset).and_then(|e| e.target);
        let cold_target = cold_v2.at(1, call_offset).and_then(|e| e.target);
        assert!(warm_target.is_some());
        assert_eq!(warm_target, cold_target);
        let expected_start = main_v2.find("root_helper").unwrap();
        assert_eq!(warm_target.unwrap().start, expected_start);
    }
}
