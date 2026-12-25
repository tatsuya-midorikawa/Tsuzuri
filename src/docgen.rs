use crate::check::ModuleOrigin;
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::driver::Project;
use crate::syntax::*;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn render_project(project: &Project) -> Result<BTreeMap<String, String>, Diagnostic> {
    // E31: a package whose sources are all for other targets is a package, not std.
    let has_user = project
        .sources
        .iter()
        .chain(&project.inactive)
        .any(|source| source.origin == ModuleOrigin::User);
    let mut pages: BTreeMap<String, String> = BTreeMap::new();
    let mut filenames = BTreeSet::from(["index.md".to_owned()]);
    let mut modules = BTreeMap::new();
    for (id, source) in project.sources.iter().enumerate() {
        if has_user && source.origin != ModuleOrigin::User {
            continue;
        }
        let mut program = crate::parser::parse_with_source(&source.text, id, source.edition)?;
        program.filter_cfg(project.target);
        let name = match (source.origin, &program.namespace) {
            (ModuleOrigin::User, Some(declared)) => {
                crate::module_identity(
                    &source.relative_path.to_string_lossy(),
                    Some(&declared.path),
                    &source.namespace,
                    project
                        .scope(source)
                        .map_or("", |scope| scope.instance.as_str()),
                )
                .map_err(|mut error| {
                    error.span = error.span.in_source(id);
                    error
                })?
                .0
            }
            _ => source.name.clone(),
        };
        let filename = match crate::package::instance_tag(&name) {
            Some(tag) => format!("{}@{tag}.md", crate::package::without_instance(&name)),
            None => format!("{name}.md"),
        };
        if !pages.contains_key(&filename) && !filenames.insert(filename.to_ascii_lowercase()) {
            return Err(Diagnostic::of(
                DiagnosticKind::DocFilenameCollision,
                "documentation filenames collide, including the reserved index.md name",
                Span::default().in_source(id),
            ));
        }
        if let Some(page) = pages.get_mut(&filename) {
            page.push_str(&render_declarations(&program));
        } else {
            let namespace = match source.origin {
                ModuleOrigin::Std => Some(crate::stdlib::NAMESPACE),
                ModuleOrigin::User => program
                    .namespace
                    .as_ref()
                    .map(|declared| declared.path.text.as_str()),
            };
            pages.insert(
                filename.clone(),
                module_page(&module_title(&name), namespace, &program),
            );
        }
        modules.insert(name, filename);
    }
    let mut index = "# Modules\n\n".to_owned();
    for (name, filename) in modules {
        index.push_str(&format!("- [{}]({filename})\n", module_title(&name)));
    }
    pages.insert("index.md".into(), index);
    Ok(pages)
}

/// The module `key` as a page names it: as source code writes it, and for a module of a package
/// that shares its namespace with another loaded package (E30) followed by the package and its
/// version, as `Acme::Common::Token (package common 1.2.0)`. The page's file keeps the key.
fn module_title(key: &str) -> String {
    crate::package::without_instance(key).replace('.', "::") + &crate::package::package_note(key)
}

pub(crate) fn type_text(ty: &TypeExpr) -> String {
    match &ty.kind {
        TypeExprKind::Named(name) => name.clone(),
        TypeExprKind::Variable(name) => format!("'{name}"),
        TypeExprKind::Apply(name, arguments) => format!(
            "{}<{}>",
            name.text,
            arguments
                .iter()
                .map(type_text)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TypeExprKind::Regions(inner, names) => {
            let regions = region_text(names);
            if let TypeExprKind::Reference(value, mutable) = &inner.kind {
                format!(
                    "ref{}{regions} {}",
                    if *mutable { " mut" } else { "" },
                    type_text(value)
                )
            } else {
                format!("{}{regions}", type_text(inner))
            }
        }
        TypeExprKind::Array(element) => format!("[{}]", type_text(element)),
        TypeExprKind::ArrayView(element) => format!("[{}..]", type_text(element)),
        TypeExprKind::FixedArray(element, length) => {
            format!("[{}; {}]", type_text(element), type_text(length))
        }
        TypeExprKind::Length(length) => length.to_string(),
        TypeExprKind::ConstExpr(expr) => match &expr.kind {
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Unary(UnaryOp::Negate, inner)
                if matches!(inner.kind, ExprKind::Integer(_, None)) =>
            {
                const_expr_text(expr, false)
            }
            _ => format!("({})", const_expr_text(expr, false)),
        },
        TypeExprKind::Dyn(dyn_type) => dyn_text(dyn_type),
        TypeExprKind::Quantified(names, inner) => {
            let regions = names
                .iter()
                .map(|name| name.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let inner = type_text(inner);
            // A function type's text is already parenthesized.
            let inner = inner
                .strip_prefix('(')
                .and_then(|text| text.strip_suffix(')'))
                .unwrap_or(&inner);
            format!("({{{regions}}} {inner})")
        }
        TypeExprKind::List(element) => format!("[|{}|]", type_text(element)),
        TypeExprKind::Tuple(elements) => format!(
            "({})",
            elements
                .iter()
                .map(type_text)
                .collect::<Vec<_>>()
                .join(" * ")
        ),
        // A24: in the order written; a function member is already parenthesized.
        TypeExprKind::AnonymousUnion(members) => format!(
            "({})",
            members
                .iter()
                .map(type_text)
                .collect::<Vec<_>>()
                .join(" | ")
        ),
        TypeExprKind::Function(parameters, result) => {
            let arguments = if parameters.is_empty() {
                "fn()".into()
            } else {
                parameters
                    .iter()
                    .map(type_text)
                    .collect::<Vec<_>>()
                    .join(" -> ")
            };
            format!("({arguments} -> {})", type_text(result))
        }
        TypeExprKind::Reference(inner, mutable) => format!(
            "ref{} {}",
            if *mutable { " mut" } else { "" },
            type_text(inner)
        ),
        TypeExprKind::Own(inner) => format!("own {}", type_text(inner)),
        TypeExprKind::Mut(inner) => format!("mut {}", type_text(inner)),
        TypeExprKind::Pure(inner) => format!("pure ({})", type_text(inner)),
        TypeExprKind::Refined(refined) => format!(
            "{{ {}: {} | {} }}",
            refined.binder.text,
            type_text(&refined.base),
            const_expr_text(&refined.predicate, false)
        ),
    }
}

pub(crate) fn region_text(regions: &[Ident]) -> String {
    if regions.is_empty() {
        String::new()
    } else {
        format!(
            " {{{}}}",
            regions
                .iter()
                .map(|name| name.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        )
    }
}

/// `dyn Shape` or `dyn (Shape, Send)` as written (A14).
pub(crate) fn dyn_text(dyn_type: &DynTypeExpr) -> String {
    let names: Vec<&str> = dyn_type
        .classes
        .iter()
        .map(|name| name.text.as_str())
        .collect();
    match names.as_slice() {
        [name] => format!("dyn {name}"),
        _ => format!("dyn ({})", names.join(", ")),
    }
}

pub(crate) fn parameters_text(parameters: &[Ident]) -> String {
    if parameters.is_empty() {
        String::new()
    } else {
        format!(
            "<{}>",
            parameters
                .iter()
                .map(|name| {
                    if let Some(param) = name.text.strip_prefix("#?") {
                        format!("const {param}: bool")
                    } else if let Some(param) = name.text.strip_prefix('#') {
                        format!("const {param}: i64")
                    } else {
                        format!("'{}", name.text)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

fn const_expr_text(expr: &Expr, nested: bool) -> String {
    match &expr.kind {
        ExprKind::Integer(n, Some(suffix)) => format!("{n}{suffix}"),
        ExprKind::Integer(n, None) => n.to_string(),
        ExprKind::Float(text, Some(suffix)) => format!("{text}{suffix}"),
        ExprKind::Float(text, None) => text.clone(),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Char(c) => char::from_u32(u32::from(*c))
            .map_or_else(|| format!("'\\u{{{:x}}}'", c), |ch| format!("{ch:?}")),
        ExprKind::Utf8Char(c) => {
            char::from_u32(*c).map_or_else(|| format!("b'\\u{{{:x}}}'", c), |ch| format!("b{ch:?}"))
        }
        ExprKind::Name(id) | ExprKind::QualifiedFunction(id) => id.text.clone(),
        ExprKind::Dereference(inner, _) => {
            let body = format!("deref {}", const_expr_text(inner, true));
            if nested {
                return format!("({body})");
            }
            body
        }
        ExprKind::Field(base, member) => {
            format!("{}.{}", const_expr_text(base, true), member.text)
        }
        ExprKind::Unary(op, inner) => {
            let p = match op {
                UnaryOp::Negate => "-",
                UnaryOp::Plus => "+",
                UnaryOp::BitNot => "~~~",
                UnaryOp::Not => "!",
            };
            format!("{p}{}", const_expr_text(inner, true))
        }
        ExprKind::Binary(op, left, right) => {
            let sym = match op {
                BinaryOp::Add => "+",
                BinaryOp::Subtract => "-",
                BinaryOp::Multiply => "*",
                BinaryOp::Divide => "/",
                BinaryOp::Remainder => "%",
                BinaryOp::Power => "**",
                BinaryOp::BitAnd => "&&&",
                BinaryOp::BitOr => "|||",
                BinaryOp::BitXor => "^^^",
                BinaryOp::ShiftLeft => "<<<",
                BinaryOp::ShiftRight => ">>>",
                BinaryOp::ShiftRightUnsigned => ">>>>",
                BinaryOp::Equal => "==",
                BinaryOp::NotEqual => "!=",
                BinaryOp::Less => "<",
                BinaryOp::LessEqual => "<=",
                BinaryOp::Greater => ">",
                BinaryOp::GreaterEqual => ">=",
                BinaryOp::And => "&&",
                BinaryOp::Or => "||",
                BinaryOp::Pipe => "|>",
            };
            let body = format!(
                "{} {sym} {}",
                const_expr_text(left, true),
                const_expr_text(right, true)
            );
            if nested {
                return format!("({body})");
            }
            body
        }
        ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let body = format!(
                "if {} then {} else {}",
                const_expr_text(condition, false),
                const_expr_text(then_branch, false),
                const_expr_text(else_branch, false)
            );
            if nested {
                return format!("({body})");
            }
            body
        }
        ExprKind::Call(callee, args) if !args.is_empty() => {
            let mut parts = Vec::with_capacity(args.len() + 1);
            parts.push(const_expr_text(callee, true));
            for arg in args {
                parts.push(const_expr_text(arg, true));
            }
            let body = parts.join(" ");
            if nested {
                return format!("({body})");
            }
            body
        }
        ExprKind::Call(callee, _) => format!("{}()", const_expr_text(callee, true)),
        ExprKind::Cast(inner, ty) => {
            let body = format!("{} as {}", const_expr_text(inner, true), type_text(ty));
            if nested {
                return format!("({body})");
            }
            body
        }
        ExprKind::Block { bindings, result } if bindings.is_empty() => {
            const_expr_text(result, nested)
        }
        _ => "_".to_owned(),
    }
}

pub(crate) fn constraints_text(constraints: &[ConstraintExpr]) -> String {
    let constraints = constraints
        .iter()
        .filter_map(|constraint| {
            if let ConstraintName::Class(name) = &constraint.name {
                let args = std::iter::once(&constraint.ty)
                    .chain(constraint.extra_args.iter())
                    .map(type_text)
                    .collect::<Vec<_>>()
                    .join(", ");
                Some(format!("{}<{args}>", name.text))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    match constraints.len() {
        0 => String::new(),
        1 => format!("{} => ", constraints[0]),
        _ => format!("({}) => ", constraints.join(", ")),
    }
}

pub(crate) fn signature<'a>(
    prefix: &str,
    name: &str,
    regions: &[Ident],
    constraints: &[ConstraintExpr],
    parameters: impl Iterator<Item = &'a TypeExpr>,
    result: &'a TypeExpr,
) -> String {
    let types = parameters
        .chain([result])
        .map(type_text)
        .collect::<Vec<_>>()
        .join(" -> ");
    let mut text = format!(
        "{prefix} {name}{} :: {}{types}",
        region_text(regions),
        constraints_text(constraints)
    );
    for constraint in constraints {
        if let ConstraintName::Function(name, annotation) = &constraint.name {
            let function = match annotation {
                Some(ty) => format!("(#{}: {})", name.text, type_text(ty)),
                None => format!("#{}", name.text),
            };
            text.push_str(&format!("\n    @{}: {function}", type_text(&constraint.ty)));
        }
    }
    text
}

fn section(name: &str, code: &str, doc: Option<&Documentation>, level: usize) -> String {
    let mut text = format!(
        "{} `{name}`\n\n```tsuzuri\n{code}\n```\n",
        "#".repeat(level)
    );
    if let Some(doc) = doc {
        text.push('\n');
        text.push_str(&crate::doctest::render_doc(&doc.text));
        text.push('\n');
    }
    text.push('\n');
    text
}

/// `@json "name" ` before a field or case, with the name escaped as a string literal.
pub(crate) fn json_text(json: Option<&JsonName>) -> String {
    let Some(json) = json else {
        return String::new();
    };
    let mut text = String::from("@json \"");
    for unit in char::decode_utf16(json.units.iter().copied()) {
        match unit {
            Ok('"') => text.push_str("\\\""),
            Ok('\\') => text.push_str("\\\\"),
            Ok(character) if character.is_control() => {
                text.push_str(&format!("\\u{{{:x}}}", u32::from(character)))
            }
            Ok(character) => text.push(character),
            Err(error) => text.push_str(&format!("\\u{{{:x}}}", error.unpaired_surrogate())),
        }
    }
    text.push_str("\" ");
    text
}

fn derives_text(derives: &[(DeriveClass, crate::diagnostic::Span)]) -> String {
    if derives.is_empty() {
        String::new()
    } else {
        format!(
            " deriving ({})",
            derives
                .iter()
                .map(|(class, _)| class.name())
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

pub fn render_module(name: &str, program: &Program) -> String {
    let namespace = program
        .namespace
        .as_ref()
        .map(|declared| declared.path.text.as_str());
    module_page(name, namespace, program)
}

fn module_page(name: &str, namespace: Option<&str>, program: &Program) -> String {
    let namespace = namespace
        .map(|namespace| format!("Namespace: `{namespace}`\n\n"))
        .unwrap_or_default();
    let aliases = match program.aliases.as_slice() {
        [] => String::new(),
        aliases => format!(
            "Builder {}: {}\n\n",
            if aliases.len() == 1 {
                "alias"
            } else {
                "aliases"
            },
            aliases
                .iter()
                .map(|alias| format!("`{}`", alias.text))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    format!(
        "# {name}\n\n{namespace}{aliases}{}",
        render_declarations(program)
    )
}

/// The contract lines of a function as written, with each condition on one line (A21, A60).
pub(crate) fn contract_lines(contracts: &[ContractClause]) -> Vec<String> {
    contracts
        .iter()
        .map(|clause| match &clause.binder {
            Some(binder) => format!(
                "@{} \\{} -> {}",
                clause.kind.name(),
                binder.text,
                clause.text
            ),
            None => format!("@{} {}", clause.kind.name(), clause.text),
        })
        .collect()
}

fn render_declarations(program: &Program) -> String {
    let mut declarations = Vec::new();
    for declaration in &program.functions {
        if declaration.visibility == Visibility::Private {
            continue;
        }
        let mut attrs: Vec<(usize, String)> = program
            .codegen_attributes
            .iter()
            .filter(|attribute| attribute.function.text == declaration.name.text)
            .map(|attribute| {
                (
                    attribute.span.start,
                    format!("{} ", attribute.kind.display()),
                )
            })
            .chain(
                program
                    .effect_attributes
                    .iter()
                    .filter(|attribute| attribute.function.text == declaration.name.text)
                    .map(|attribute| {
                        (attribute.span.start, format!("@{} ", attribute.kind.name()))
                    }),
            )
            .collect();
        attrs.sort_by_key(|(start, _)| *start);
        let attributes: String = attrs.into_iter().map(|(_, text)| text).collect();
        let prefix = format!(
            "{attributes}{}{}def{}",
            if declaration.exported { "export " } else { "" },
            if declaration.constant {
                "const "
            } else if declaration.pure {
                "pure "
            } else {
                ""
            },
            if declaration.recursion.is_some() {
                " rec"
            } else {
                ""
            }
        );
        let pattern = program
            .active_patterns
            .iter()
            .find(|pattern| pattern.function == declaration.name.text);
        let name = if let Some(pattern) = pattern {
            let mut cases: Vec<_> = pattern
                .cases
                .iter()
                .map(|case| case.text.as_str())
                .collect();
            if pattern.partial {
                cases.push("_");
            }
            format!("(|{}|)", cases.join("|"))
        } else {
            declaration.name.text.clone()
        };
        let implicit_result = pattern
            .filter(|pattern| pattern.cases.len() > 1)
            .map(|_| TypeExpr {
                kind: TypeExprKind::Variable("T".into()),
                span: declaration.result.span,
            });
        let name_with_params = format!("{name}{}", parameters_text(&declaration.type_parameters));
        let mut code = signature(
            &prefix,
            &name_with_params,
            &declaration.regions,
            &declaration.constraints,
            declaration.parameters.iter().map(|parameter| &parameter.ty),
            implicit_result.as_ref().unwrap_or(&declaration.result),
        );
        // A21: the contract lines follow the signature, as the body starts with them.
        for line in contract_lines(&declaration.contracts) {
            code.push_str("\n    ");
            code.push_str(&line);
        }
        let position = declaration
            .parameters
            .first()
            .map_or(declaration.result.span.start, |parameter| {
                parameter.ty.span.start
            });
        declarations.push((position, section(&name, &code, declaration.doc.as_ref(), 2)));
    }
    for declaration in &program.externs {
        if declaration.visibility == Visibility::Private {
            continue;
        }
        let prefix = declaration.extern_header_prefix();
        let code = signature(
            &prefix,
            &declaration.name.text,
            &declaration.regions,
            &declaration.constraints,
            declaration.parameters.iter(),
            &declaration.result,
        );
        declarations.push((
            declaration.name.span.start,
            section(&declaration.name.text, &code, declaration.doc.as_ref(), 2),
        ));
    }
    for declaration in &program.extern_types {
        if declaration.visibility == Visibility::Private {
            continue;
        }
        let code = declaration.header();
        declarations.push((
            declaration.name.span.start,
            section(&declaration.name.text, &code, declaration.doc.as_ref(), 2),
        ));
    }
    // M01, M02: an Objective-C class or category with its members, as the source writes them.
    let objc_body = |header: String, body: bool, members: &[ObjcMember]| {
        if !body {
            return header;
        }
        let mut code = header;
        code.push_str(" {");
        for member in members {
            code.push_str("\n    ");
            code.push_str(&member.header());
        }
        code.push_str(if members.is_empty() { "}" } else { "\n}" });
        code
    };
    for declaration in &program.extern_classes {
        if declaration.visibility == Visibility::Private {
            continue;
        }
        let code = objc_body(declaration.header(), declaration.body, &declaration.members);
        declarations.push((
            declaration.name.span.start,
            section(&declaration.name.text, &code, declaration.doc.as_ref(), 2),
        ));
    }
    for declaration in &program.extern_categories {
        if declaration.visibility == Visibility::Private {
            continue;
        }
        let code = objc_body(declaration.header(), true, &declaration.members);
        declarations.push((
            declaration.name.span.start,
            section(&declaration.name.text, &code, declaration.doc.as_ref(), 2),
        ));
    }
    for declaration in &program.extern_protocols {
        if declaration.visibility == Visibility::Private {
            continue;
        }
        let code = objc_body(declaration.header(), declaration.body, &declaration.members);
        declarations.push((
            declaration.name.span.start,
            section(&declaration.name.text, &code, declaration.doc.as_ref(), 2),
        ));
    }
    for declaration in &program.extern_interfaces {
        if declaration.visibility == Visibility::Private {
            continue;
        }
        let mut code = declaration.header();
        code.push_str(" {");
        for method in &declaration.methods {
            code.push_str("\n    ");
            code.push_str(&method.header());
        }
        code.push_str(if declaration.methods.is_empty() {
            "}"
        } else {
            "\n}"
        });
        declarations.push((
            declaration.name.span.start,
            section(&declaration.name.text, &code, declaration.doc.as_ref(), 2),
        ));
    }
    for declaration in &program.records {
        if declaration.visibility == Visibility::Private {
            continue;
        }
        let layout_prefix = if let Some((backing, _)) = declaration.packed {
            format!("@packed({})\n", backing.name())
        } else if declaration.soa.is_some() {
            "@soa\n".to_owned()
        } else {
            program
                .c_layouts
                .iter()
                .find(|attribute| attribute.target.text == declaration.name.text)
                .map(|attribute| match attribute.pack {
                    Some(pack) => format!("@c_layout(pack = {pack})\n"),
                    None => "@c_layout\n".to_owned(),
                })
                .unwrap_or_default()
        };
        let fields = declaration
            .fields
            .iter()
            .map(|field| {
                let mut_prefix = if field.mutable { "mut " } else { "" };
                let bits_suffix = match field.bits {
                    Some((width, _)) => format!(" @bits({width})"),
                    None => String::new(),
                };
                format!(
                    "  {}{mut_prefix}{}: {}{bits_suffix}",
                    json_text(field.json.as_ref()),
                    field.name.text,
                    type_text(&field.ty)
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let code = format!(
            "{layout_prefix}record {}{}{} {{\n{fields}\n}}{}",
            declaration.name.text,
            parameters_text(&declaration.parameters),
            region_text(&declaration.regions),
            derives_text(&declaration.derives)
        );
        declarations.push((
            declaration.name.span.start,
            section(&declaration.name.text, &code, declaration.doc.as_ref(), 2),
        ));
    }
    for declaration in &program.unions {
        if declaration.visibility == Visibility::Private
            || declaration.name.provenance == Provenance::Generated
        {
            continue;
        }
        let cases = declaration
            .cases
            .iter()
            .map(|case| {
                format!(
                    "  | {}{}{}",
                    json_text(case.json.as_ref()),
                    case.name.text,
                    case.payload
                        .as_ref()
                        .map_or(String::new(), |ty| format!(" of {}", type_text(ty)))
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let code = format!(
            "union {}{}{} =\n{cases}{}",
            declaration.name.text,
            parameters_text(&declaration.parameters),
            region_text(&declaration.regions),
            derives_text(&declaration.derives)
        );
        declarations.push((
            declaration.name.span.start,
            section(&declaration.name.text, &code, declaration.doc.as_ref(), 2),
        ));
    }
    for declaration in &program.type_aliases {
        if declaration.visibility == Visibility::Private {
            continue;
        }
        let prefix = if declaration.newtype.is_some() {
            "@newtype\n"
        } else {
            ""
        };
        let code = format!(
            "{prefix}type {}{} = {}{}",
            declaration.name.text,
            parameters_text(&declaration.parameters),
            type_text(&declaration.target),
            derives_text(&declaration.derives)
        );
        declarations.push((
            declaration.name.span.start,
            section(&declaration.name.text, &code, declaration.doc.as_ref(), 2),
        ));
    }
    for declaration in &program.constants {
        if declaration.visibility == Visibility::Private {
            continue;
        }
        let code = format!(
            "const {}: {}",
            declaration.name.text,
            type_text(&declaration.ty)
        );
        declarations.push((
            declaration.name.span.start,
            section(&declaration.name.text, &code, declaration.doc.as_ref(), 2),
        ));
    }
    for declaration in &program.classes {
        let methods = declaration
            .methods
            .iter()
            .map(|method| {
                signature(
                    if method.pure { "pure def" } else { "def" },
                    &method.name.text,
                    &method.regions,
                    &method.constraints,
                    method.parameters.iter(),
                    &method.result,
                )
            })
            .collect::<Vec<_>>();
        let code = format!(
            "class {}{}<'{}{}> {{\n{}\n}}",
            constraints_text(&declaration.superclasses),
            declaration.name.text,
            declaration.variable.text,
            if declaration.kind == crate::syntax::Kind::Type {
                String::new()
            } else {
                format!(": {}", declaration.kind.display())
            },
            methods
                .iter()
                .map(|method| format!("  {method}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let mut text = section(&declaration.name.text, &code, declaration.doc.as_ref(), 2);
        for (method, code) in declaration.methods.iter().zip(methods) {
            if method.doc.is_some() {
                text.push_str(&section(
                    &format!("{}.{}", declaration.name.text, method.name.text),
                    &code,
                    method.doc.as_ref(),
                    3,
                ));
            }
        }
        declarations.push((declaration.name.span.start, text));
    }
    declarations.sort_by_key(|(position, _)| *position);
    let mut text = String::new();
    for (_, declaration) in declarations {
        text.push_str(&declaration);
    }
    text
}
