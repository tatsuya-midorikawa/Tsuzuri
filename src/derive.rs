use super::*;
use std::cell::Cell;

pub(super) fn instances(
    modules: &[ModuleInput<'_>],
    names: &Names,
    types: &TypeContext<'_>,
) -> Result<Vec<(String, InstanceDecl)>, Diagnostic> {
    let mut output = Vec::new();
    for input in modules {
        for record in &input.program.records {
            json_names(
                record
                    .fields
                    .iter()
                    .map(|field| (&field.name, field.json.as_ref())),
                &record.derives,
                "field",
            )?;
            let ty = declared_type(input.name, &record.name, &record.parameters, names)?;
            let Type::Record(id, arguments) = &ty else {
                unreachable!()
            };
            for &(class, span) in &record.derives {
                if class == DeriveClass::Arbitrary && types.recursive(&ty) {
                    return Err(recursive_arbitrary(span));
                }
                let build = Build {
                    span,
                    nodes: Cell::new(0),
                    module: input.name,
                };
                let methods = build.record(record, class)?;
                output.push((
                    input.name.to_owned(),
                    build.instance(
                        class,
                        &ty,
                        types.record_fields(*id, arguments),
                        methods,
                        types,
                    ),
                ));
            }
            if let Some(soa_span) = record.soa
                && names.classes.contains("Default")
                && let Some(soa_info) = names
                    .records
                    .get(&format!("{}.{}Soa", input.name, record.name.text))
            {
                let soa_ty = Type::Record(soa_info.id, arguments.clone());
                let build = Build {
                    span: soa_span,
                    nodes: Cell::new(0),
                    module: input.name,
                };
                let empty_fn = format!("{}.$soa${}Soa$empty", input.name, record.name.text);
                let body = build.apply(&empty_fn, vec![build.make(ExprKind::Unit)?])?;
                let methods = vec![build.definition("default", &[], body)];
                output.push((
                    input.name.to_owned(),
                    build.instance(DeriveClass::Default, &soa_ty, Vec::new(), methods, types),
                ));
            }
        }
        for alias in &input.program.type_aliases {
            if alias.newtype.is_none() || alias.derives.is_empty() {
                continue;
            }
            let ty = declared_type(input.name, &alias.name, &alias.parameters, names)?;
            let Type::Record(id, arguments) = &ty else {
                unreachable!()
            };
            let rec = &types.records[*id];
            let Some(nt_info) = rec.newtype.as_ref() else {
                continue;
            };
            let base_fields = types.record_fields(*id, arguments);
            let Some(base_ty) = base_fields.first() else {
                continue;
            };
            for &(class, span) in &alias.derives {
                if class == DeriveClass::Arbitrary && types.recursive(&ty) {
                    return Err(recursive_arbitrary(span));
                }
                if class == DeriveClass::Default {
                    newtype::validate_newtype_default(&alias.name.text, nt_info, base_ty, span)?;
                }
                let build = Build {
                    span,
                    nodes: Cell::new(0),
                    module: input.name,
                };
                let methods = build.newtype_methods(alias, nt_info, base_ty, class)?;
                let constraint_components = if class == DeriveClass::Arbitrary
                    && newtype_integer_range(nt_info, base_ty).is_some()
                {
                    Vec::new()
                } else {
                    base_fields.clone()
                };
                output.push((
                    input.name.to_owned(),
                    build.instance(class, &ty, constraint_components, methods, types),
                ));
            }
        }
        for union in &input.program.unions {
            json_names(
                union
                    .cases
                    .iter()
                    .map(|case| (&case.name, case.json.as_ref())),
                &union.derives,
                "case",
            )?;
            let ty = declared_type(input.name, &union.name, &union.parameters, names)?;
            let Type::Union(id, arguments) = &ty else {
                unreachable!()
            };
            for &(class, span) in &union.derives {
                if class == DeriveClass::Arbitrary && types.recursive(&ty) {
                    return Err(recursive_arbitrary(span));
                }
                let build = Build {
                    span,
                    nodes: Cell::new(0),
                    module: input.name,
                };
                let methods = build.union(union, class)?;
                let payloads = types.union_payloads(*id, arguments);
                let count = if class == DeriveClass::Default {
                    1
                } else {
                    payloads.len()
                };
                output.push((
                    input.name.to_owned(),
                    build.instance(
                        class,
                        &ty,
                        payloads.into_iter().take(count).flatten().collect(),
                        methods,
                        types,
                    ),
                ));
            }
        }
    }
    if output.len() > 1024 {
        return Err(Diagnostic::of(
            DiagnosticKind::DerivingInstanceLimit,
            "deriving exceeds 1024 instances",
            output[1024].1.class.span,
        ));
    }
    Ok(output)
}

fn newtype_integer_range(
    info: &newtype::NewtypeInfo,
    base_ty: &Type,
) -> Option<(i64, i64, &'static str)> {
    let spec = info.refinement.as_ref()?;
    let Type::Integer(bits, signed) = *base_ty else {
        return None;
    };
    let type_name = match (bits, signed) {
        (8, true) => "i8",
        (8, false) => "ubyte",
        (16, true) => "i16",
        (16, false) => "i16u",
        (32, true) => "i32",
        (32, false) => "i32u",
        (64, true) => "i64",
        _ => return None,
    };
    let mut env = crate::refinement::FactEnv::default();
    env.declare_var(crate::refinement::VarKey::SelfVal, base_ty);
    env.assume_pred(&spec.pred);
    if env.unreachable {
        return None;
    }
    let &(lo, hi) = env.intervals.get(&crate::refinement::VarKey::SelfVal)?;
    let lo64 = i64::try_from(lo).ok()?;
    let hi64 = i64::try_from(hi).ok()?;
    if lo64 > hi64 {
        return None;
    }
    // Only use direct `Gen.range` when the full refinement predicate is statically proved to hold
    // for every integer in `[lo64, hi64]` (rejects disjunctions with holes, `v != k`, modulus, etc.).
    let mut interval_env = crate::refinement::FactEnv::default();
    interval_env.declare_var(crate::refinement::VarKey::SelfVal, base_ty);
    interval_env.assume_pred(&crate::refinement::RefPred::IntCmp {
        op: crate::refinement::CmpOp::Ge,
        lhs: crate::refinement::RefIntExpr::Var(crate::refinement::VarKey::SelfVal),
        rhs: crate::refinement::RefIntExpr::Const(lo),
    });
    interval_env.assume_pred(&crate::refinement::RefPred::IntCmp {
        op: crate::refinement::CmpOp::Le,
        lhs: crate::refinement::RefIntExpr::Var(crate::refinement::VarKey::SelfVal),
        rhs: crate::refinement::RefIntExpr::Const(hi),
    });
    if !interval_env.proves_pred(&spec.pred) {
        return None;
    }
    Some((lo64, hi64, type_name))
}

fn recursive_arbitrary(span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::DerivingUnavailable,
        "deriving (Arbitrary) cannot build a recursive type; write the instance by hand",
        span,
    )
}

/// Checks the `@json` names of record fields or union cases: they serve only derived `Encode` and
/// `Decode`, and with them every field or case needs a distinct JSON name (D08).
fn json_names<'a>(
    names: impl Iterator<Item = (&'a Ident, Option<&'a JsonName>)>,
    derives: &[(DeriveClass, Span)],
    place: &str,
) -> Result<(), Diagnostic> {
    let json = derives
        .iter()
        .any(|(class, _)| matches!(class, DeriveClass::Encode | DeriveClass::Decode));
    let mut seen = BTreeSet::new();
    for (name, attribute) in names {
        if let Some(attribute) = attribute
            && !json
        {
            return Err(Diagnostic::of(
                DiagnosticKind::JsonNameWithoutDeriving,
                format!(
                    "'@json' names a {place} only for deriving (Encode, Decode); derive one of them or remove the attribute"
                ),
                attribute.span,
            ));
        }
        let units = json_units(name, attribute);
        if json && !seen.insert(units.clone()) {
            return Err(Diagnostic::of(
                DiagnosticKind::DuplicateJsonName,
                format!(
                    "the JSON name \"{}\" of {place} '{}' repeats another; give each {place} a distinct '@json' name",
                    String::from_utf16_lossy(&units),
                    name.text
                ),
                attribute.map_or(name.span, |attribute| attribute.span),
            ));
        }
    }
    Ok(())
}

/// The key or tag of a field or case in JSON: its `@json` name, or its declared name.
fn json_units(name: &Ident, attribute: Option<&JsonName>) -> Vec<u16> {
    attribute.map_or_else(
        || name.text.encode_utf16().collect(),
        |attribute| attribute.units.clone(),
    )
}

/// Escapes UTF-16 code units as the interior of a JSON string (RFC 8259 / ECMAScript `JSON.stringify`),
/// matching `emit_string` in `std/Json.tz` byte-for-byte, including `\udxxx` for lone surrogates.
fn json_escape_utf8(units: &[u16]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(units.len());
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        match unit {
            0x22 => out.push_str("\\\""),
            0x5C => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x0C => out.push_str("\\f"),
            0x0A => out.push_str("\\n"),
            0x0D => out.push_str("\\r"),
            0x09 => out.push_str("\\t"),
            0x00..=0x1F => {
                let _ = write!(out, "\\u{unit:04x}");
            }
            0xD800..=0xDBFF
                if index + 1 < units.len() && (0xDC00..=0xDFFF).contains(&units[index + 1]) =>
            {
                let high = u32::from(unit - 0xD800);
                let low = u32::from(units[index + 1] - 0xDC00);
                let scalar = char::from_u32(0x10000 + (high << 10) + low).expect("valid surrogate");
                out.push(scalar);
                index += 1;
            }
            0xD800..=0xDFFF => {
                let _ = write!(out, "\\u{unit:04x}");
            }
            _ => {
                out.push(char::from_u32(u32::from(unit)).expect("BMP scalar"));
            }
        }
        index += 1;
    }
    out
}

/// Length-prefixed UTF-8 key table (`<byte_len>:<bytes>...`) for zero-alloc key lookup on large
/// records and unions (`N > 16`).
fn packed_key_table(keys: &[&str]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for key in keys {
        let _ = write!(out, "{}:{key}", key.len());
    }
    out
}

fn declared_type(
    module: &str,
    name: &Ident,
    parameters: &[Ident],
    names: &Names,
) -> Result<Type, Diagnostic> {
    let head = Ident {
        text: key_path(&format!("{module}.{}", name.text)),
        ..name.clone()
    };
    let kind = if parameters.is_empty() {
        TypeExprKind::Named(head.text)
    } else {
        TypeExprKind::Apply(
            Box::new(head),
            parameters
                .iter()
                .map(|parameter| TypeExpr {
                    kind: TypeExprKind::Variable(parameter.text.clone()),
                    span: parameter.span,
                })
                .collect(),
        )
    };
    resolve_type(
        &TypeExpr {
            kind,
            span: name.span,
        },
        module,
        names,
    )
}

pub(super) struct Build<'a> {
    pub(super) module: &'a str,
    pub(super) span: Span,
    pub(super) nodes: Cell<usize>,
}

impl Build<'_> {
    pub(super) fn ident(&self, name: impl Into<String>) -> Ident {
        Ident {
            text: name.into(),
            span: self.span,
            provenance: Provenance::Generated,
        }
    }

    pub(super) fn make(&self, kind: ExprKind) -> Result<Expr, Diagnostic> {
        use ExprKind::*;
        let depth = 1 + match &kind {
            Name(_) | QualifiedFunction(_) | Integer(..) | Bool(_) | String(_) | Unit => 0,
            Lambda(_, body) => body.depth,
            Array(values) => values.iter().map(|value| value.depth).max().unwrap_or(0),
            Field(value, _)
            | Borrow(value, ..)
            | Dereference(value, _)
            | Cast(value, _)
            | Unary(_, value) => value.depth,
            Binary(_, left, right) => left.depth.max(right.depth),
            Call(callee, arguments) => arguments
                .iter()
                .map(|value| value.depth)
                .max()
                .unwrap_or(0)
                .max(callee.depth),
            If {
                condition,
                then_branch,
                else_branch,
            } => condition
                .depth
                .max(then_branch.depth)
                .max(else_branch.depth),
            While { condition, body } => condition.depth.max(body.depth),
            Block { bindings, result } => bindings
                .iter()
                .map(|binding| binding.value.depth)
                .max()
                .unwrap_or(0)
                .max(result.depth),
            Match { value, arms, .. } => arms
                .iter()
                .map(|arm| arm.body.depth.max(arm.pattern.depth))
                .max()
                .unwrap_or(0)
                .max(value.depth),
            Record { fields, .. } => fields
                .iter()
                .map(|field| field.value.depth)
                .max()
                .unwrap_or(0),
            _ => unreachable!(),
        };
        self.nodes.set(self.nodes.get() + 1);
        if depth > MAX_NESTING || self.nodes.get() > 4096 {
            return Err(Diagnostic::of(
                DiagnosticKind::DerivingExpressionLimit,
                "deriving exceeds the expression depth or node limit",
                self.span,
            ));
        }
        Ok(Expr {
            kind,
            span: self.span,
            depth,
        })
    }

    pub(super) fn name(&self, name: &str) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Name(self.ident(name)))
    }
    pub(super) fn boolean(&self, value: bool) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Bool(value))
    }
    fn integer(&self, value: usize) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Integer(value as u128, Some("i64".into())))
    }
    fn word(&self, value: u64) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Integer(value.into(), Some("i64u".into())))
    }
    fn text(&self, value: &str) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::String(StringLiteral::Utf16(
            value.encode_utf16().collect(),
        )))
    }
    fn utf8_text(&self, value: &str) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::String(StringLiteral::Utf8(value.into())))
    }
    fn borrow_expr(&self, value: Expr, mutable: bool) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Borrow(
            Box::new(value),
            mutable,
            Notation::Keyword,
        ))
    }
    fn borrow_mut(&self, name: &str) -> Result<Expr, Diagnostic> {
        self.borrow_expr(self.name(name)?, true)
    }
    fn mut_bind(&self, name: impl Into<String>, value: Expr) -> Binding {
        Binding {
            name: self.ident(name),
            pattern: None,
            mutable: true,
            using: false,
            recursion: Recursion::None,
            annotation: None,
            value,
            else_branch: None,
        }
    }
    fn stmt(&self, value: Expr) -> Binding {
        self.bind("_", value)
    }
    fn while_loop(&self, condition: Expr, body: Expr) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::While {
            condition: Box::new(condition),
            body: Box::new(body),
        })
    }
    fn negative_one(&self) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Unary(UnaryOp::Negate, Box::new(self.integer(1)?)))
    }
    /// Generates an expression returning the matched 0-based index of the current key token in
    /// `$state` against `names`, or `-1` when none matches. Uses inline `if`/`elif` for up to 16
    /// entries so LLVM specializes constant key comparisons, and a packed UTF-8 table above 16 to
    /// keep AST depth and node count O(1).
    fn key_matcher(
        &self,
        names: &[(Vec<u16>, Option<String>)],
        eq_fn: &str,
        eq_utf16_fn: &str,
        table_fn: &str,
        utf16_fn: &str,
    ) -> Result<Expr, Diagnostic> {
        if names.len() <= 16 {
            let mut expr = self.negative_one()?;
            for (index, (units, utf8)) in names.iter().enumerate().rev() {
                let matches = if let Some(text) = utf8 {
                    self.apply(
                        eq_fn,
                        vec![
                            self.borrow_expr(self.utf8_text(text)?, false)?,
                            self.name("$input")?,
                            self.borrow("$state")?,
                        ],
                    )?
                } else {
                    let lit = self.make(ExprKind::String(StringLiteral::Utf16(units.clone())))?;
                    self.apply(
                        eq_utf16_fn,
                        vec![
                            self.borrow_expr(lit, false)?,
                            self.name("$input")?,
                            self.borrow("$state")?,
                        ],
                    )?
                };
                expr = self.conditional(matches, self.integer(index)?, expr)?;
            }
            return Ok(expr);
        }
        if names.iter().all(|(_, utf8)| utf8.is_some()) {
            let refs: Vec<&str> = names
                .iter()
                .map(|(_, utf8)| utf8.as_deref().unwrap())
                .collect();
            let packed = packed_key_table(&refs);
            return self.apply(
                table_fn,
                vec![
                    self.borrow_expr(self.utf8_text(&packed)?, false)?,
                    self.name("$input")?,
                    self.borrow("$state")?,
                ],
            );
        }
        let array = names
            .iter()
            .map(|(units, _)| self.make(ExprKind::String(StringLiteral::Utf16(units.clone()))))
            .collect::<Result<Vec<_>, _>>()?;
        let bindings = vec![self.bind("$keys", self.make(ExprKind::Array(array))?)];
        let call = self.apply(
            utf16_fn,
            vec![
                self.borrow("$keys")?,
                self.name("$input")?,
                self.borrow("$state")?,
            ],
        )?;
        self.block(bindings, call)
    }
    fn json_name(&self, name: &Ident, attribute: Option<&JsonName>) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::String(StringLiteral::Utf16(json_units(
            name, attribute,
        ))))
    }
    fn quoted(&self, value: Expr) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Call(
            Box::new(self.name("$builtin.display_quoted")?),
            vec![value],
        ))
    }
    fn mix(&self, state: Expr, word: Expr) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Call(
            Box::new(self.name("$builtin.hash_mix")?),
            vec![state, word],
        ))
    }
    fn hash_start(&self, tag: u64, count: u64) -> Result<Expr, Diagnostic> {
        self.mix(
            self.mix(self.word(14695981039346656037)?, self.word(tag)?)?,
            self.word(count)?,
        )
    }
    pub(super) fn binary(
        &self,
        operator: BinaryOp,
        left: Expr,
        right: Expr,
    ) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Binary(operator, Box::new(left), Box::new(right)))
    }
    pub(super) fn conditional(
        &self,
        condition: Expr,
        then_branch: Expr,
        else_branch: Expr,
    ) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::If {
            condition: Box::new(condition),
            then_branch: Box::new(then_branch),
            else_branch: Box::new(else_branch),
        })
    }
    pub(super) fn call(
        &self,
        class: &str,
        method: &str,
        arguments: Vec<Expr>,
    ) -> Result<Expr, Diagnostic> {
        let callee = self.make(ExprKind::Field(
            Box::new(self.name(&format!("$class.{class}"))?),
            self.ident(method),
        ))?;
        self.make(ExprKind::Call(Box::new(callee), arguments))
    }
    fn field(&self, owner: &str, name: &str) -> Result<Expr, Diagnostic> {
        let field = self.make(ExprKind::Field(
            Box::new(self.name(owner)?),
            self.ident(name),
        ))?;
        self.make(ExprKind::Borrow(Box::new(field), false, Notation::Keyword))
    }
    /// A call of the std function `function`, named by its module key so that user modules and
    /// namespaces cannot shadow it (GUIDE D-07).
    pub(super) fn apply(&self, function: &str, arguments: Vec<Expr>) -> Result<Expr, Diagnostic> {
        let callee = self.make(ExprKind::QualifiedFunction(self.ident(function)))?;
        self.make(ExprKind::Call(Box::new(callee), arguments))
    }
    /// The case `case` of the union `owner` (`Module.Union`) as a value or constructor.
    pub(super) fn case(&self, owner: &str, case: &str) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Field(
            Box::new(self.name(&key_path(owner))?),
            self.ident(case),
        ))
    }
    pub(super) fn construct(
        &self,
        owner: &str,
        case: &str,
        value: Expr,
    ) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Call(
            Box::new(self.case(owner, case)?),
            vec![value],
        ))
    }
    fn borrow(&self, name: &str) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Borrow(
            Box::new(self.name(name)?),
            false,
            Notation::Keyword,
        ))
    }
    pub(super) fn bind(&self, name: impl Into<String>, value: Expr) -> Binding {
        Binding {
            name: self.ident(name),
            pattern: None,
            mutable: false,
            using: false,
            recursion: Recursion::None,
            annotation: None,
            value,
            else_branch: None,
        }
    }
    pub(super) fn block(&self, bindings: Vec<Binding>, result: Expr) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Block {
            bindings,
            result: Box::new(result),
        })
    }
    fn integer_pattern(&self, value: usize) -> Result<Pattern, Diagnostic> {
        Ok(Pattern {
            kind: PatternKind::Literal(Box::new(self.integer(value)?)),
            span: self.span,
            depth: 2,
        })
    }
    pub(super) fn lambda(&self, parameters: &[&str], body: Expr) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Lambda(
            parameters
                .iter()
                .map(|name| (self.ident(*name), false))
                .collect(),
            Box::new(body),
        ))
    }
    /// A21: `Arbitrary.arbitrary()` paired from the right for `count` values, and the pattern of
    /// the same shape that binds `$f0`, `$f1`, ...
    pub(super) fn arbitrary_pairs(&self, count: usize) -> Result<(Expr, Pattern), Diagnostic> {
        let binding = |index: usize| Pattern {
            kind: PatternKind::Binding(self.ident(format!("$f{index}"))),
            span: self.span,
            depth: 1,
        };
        let mut generator = self.call("Arbitrary", "arbitrary", Vec::new())?;
        let mut pattern = binding(count - 1);
        for index in (0..count - 1).rev() {
            generator = self.apply(
                "Gen.pair",
                vec![self.call("Arbitrary", "arbitrary", Vec::new())?, generator],
            )?;
            let depth = pattern.depth + 1;
            pattern = Pattern {
                kind: PatternKind::Tuple(vec![binding(index), pattern]),
                span: self.span,
                depth,
            };
        }
        Ok((generator, pattern))
    }
    /// `Gen.map (\$t -> match $t with | <pattern> -> body) generator`, without the match for one
    /// value.
    fn mapped(&self, count: usize, body: Expr) -> Result<Expr, Diagnostic> {
        let (generator, pattern) = self.arbitrary_pairs(count)?;
        let function = if count == 1 {
            self.lambda(&["$f0"], body)?
        } else {
            self.lambda(&["$t"], self.matched("$t", vec![self.arm(pattern, body)])?)?
        };
        self.apply("Gen.map", vec![function, generator])
    }
    fn definition(&self, name: &str, parameters: &[&str], body: Expr) -> Definition {
        Definition {
            pure: false,
            name: self.ident(name),
            recursion: Some(name.into()),
            parameters: parameters
                .iter()
                .map(|name| (self.ident(*name), false))
                .collect(),
            body,
        }
    }
    fn instance(
        &self,
        class: DeriveClass,
        ty: &Type,
        components: Vec<Type>,
        methods: Vec<Definition>,
        types: &TypeContext<'_>,
    ) -> InstanceDecl {
        let constraints = components
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|ty| ConstraintExpr {
                name: ConstraintName::Class(self.ident(class.name())),
                ty: polymorph::type_expression(&ty, types, self.span),
                extra_args: Vec::new(),
            })
            .collect();
        InstanceDecl {
            class: self.ident(class.name()),
            ty: polymorph::type_expression(ty, types, self.span),
            extra_args: Vec::new(),
            constraints,
            methods,
        }
    }
    fn operators(
        &self,
        class: DeriveClass,
    ) -> Result<&'static [(&'static str, BinaryOp)], Diagnostic> {
        use BinaryOp::*;
        match class {
            DeriveClass::Eq => Ok(&[("eq", Equal), ("ne", NotEqual)]),
            DeriveClass::Ord => Ok(&[
                ("lt", Less),
                ("le", LessEqual),
                ("gt", Greater),
                ("ge", GreaterEqual),
            ]),
            _ => Err(Diagnostic::of(
                DiagnosticKind::DerivingUnavailable,
                "this deriving implementation is not available yet",
                self.span,
            )),
        }
    }
    fn negate_equal(&self) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Unary(
            UnaryOp::Not,
            Box::new(self.call("Eq", "eq", vec![self.name("$left")?, self.name("$right")?])?),
        ))
    }
    fn packed_raw(&self, owner: &str, backing: PackedWidth) -> Result<Expr, Diagnostic> {
        let deref = self.make(ExprKind::Dereference(
            Box::new(self.name(owner)?),
            Notation::Keyword,
        ))?;
        self.make(ExprKind::Cast(
            Box::new(deref),
            TypeExpr {
                kind: TypeExprKind::Named(backing.name().into()),
                span: self.span,
            },
        ))
    }
    /// Synthesizes derived class methods for `@newtype type Name = ...` (A60).
    fn newtype_methods(
        &self,
        alias: &TypeAliasDecl,
        info: &newtype::NewtypeInfo,
        base_ty: &Type,
        class: DeriveClass,
    ) -> Result<Vec<Definition>, Diagnostic> {
        let nt_key = key_path(&format!("{}.{}", self.module, alias.name.text));
        let wrap = |value: Expr| -> Result<Expr, Diagnostic> {
            self.make(ExprKind::Record {
                name: Box::new(self.ident(&nt_key)),
                fields: vec![RecordField {
                    name: self.ident("value"),
                    value,
                    shorthand: false,
                }],
            })
        };
        match class {
            DeriveClass::Eq => {
                let eq_body = self.call(
                    "Eq",
                    "eq",
                    vec![
                        self.field("$left", "value")?,
                        self.field("$right", "value")?,
                    ],
                )?;
                let ne_body = self.negate_equal()?;
                Ok(vec![
                    self.definition("eq", &["$left", "$right"], eq_body),
                    self.definition("ne", &["$left", "$right"], ne_body),
                ])
            }
            DeriveClass::Ord => self
                .operators(class)?
                .iter()
                .map(|&(method, _)| {
                    let body = self.call(
                        "Ord",
                        method,
                        vec![
                            self.field("$left", "value")?,
                            self.field("$right", "value")?,
                        ],
                    )?;
                    Ok(self.definition(method, &["$left", "$right"], body))
                })
                .collect(),
            DeriveClass::Display => {
                let body = self.call("Display", "display", vec![self.field("$value", "value")?])?;
                Ok(vec![self.definition("display", &["$value"], body)])
            }
            DeriveClass::Hash => {
                let body = self.call("Hash", "hash", vec![self.field("$value", "value")?])?;
                Ok(vec![self.definition("hash", &["$value"], body)])
            }
            DeriveClass::Default => {
                let def_val = self.call("Default", "default", Vec::new())?;
                Ok(vec![self.definition("default", &[], wrap(def_val)?)])
            }
            DeriveClass::Encode => {
                let encode_body =
                    self.call("Encode", "encode", vec![self.field("$value", "value")?])?;
                let encode_into_body = self.call(
                    "Encode",
                    "encode_into",
                    vec![self.field("$value", "value")?, self.name("$out")?],
                )?;
                Ok(vec![
                    self.definition("encode", &["$value"], encode_body),
                    self.definition("encode_into", &["$value", "$out"], encode_into_body),
                ])
            }
            DeriveClass::Decode => {
                let try_make_fn = format!("{}.$newtype${}$try_make", self.module, alias.name.text);
                let wrap_result = |decoded_expr: Expr| -> Result<Expr, Diagnostic> {
                    let ok_pat = Pattern {
                        kind: PatternKind::Apply(
                            self.ident(key_path("Result.Result.Ok")),
                            vec![Pattern {
                                kind: PatternKind::Binding(self.ident("$raw")),
                                span: self.span,
                                depth: 1,
                            }],
                        ),
                        span: self.span,
                        depth: 2,
                    };
                    let err_pat = Pattern {
                        kind: PatternKind::Apply(
                            self.ident(key_path("Result.Result.Err")),
                            vec![Pattern {
                                kind: PatternKind::Binding(self.ident("$err")),
                                span: self.span,
                                depth: 1,
                            }],
                        ),
                        span: self.span,
                        depth: 2,
                    };
                    let tried = self.apply(&try_make_fn, vec![self.name("$raw")?])?;
                    let some_pat = Pattern {
                        kind: PatternKind::Apply(
                            self.ident(key_path("Maybe.Maybe.Some")),
                            vec![Pattern {
                                kind: PatternKind::Binding(self.ident("$valid")),
                                span: self.span,
                                depth: 1,
                            }],
                        ),
                        span: self.span,
                        depth: 2,
                    };
                    let none_pat = Pattern {
                        kind: PatternKind::Apply(
                            self.ident(key_path("Maybe.Maybe.None")),
                            Vec::new(),
                        ),
                        span: self.span,
                        depth: 1,
                    };
                    let range_err = self.make(ExprKind::Record {
                        name: Box::new(self.ident(key_path("Json.Error"))),
                        fields: vec![
                            RecordField {
                                name: self.ident("kind"),
                                value: self.case("Json.ErrorKind", "NumberRange")?,
                                shorthand: false,
                            },
                            RecordField {
                                name: self.ident("offset"),
                                value: self.negative_one()?,
                                shorthand: false,
                            },
                        ],
                    })?;
                    let check_maybe = self.make(ExprKind::Match {
                        value: Box::new(tried),
                        arms: vec![
                            self.arm(
                                some_pat,
                                self.construct("Result.Result", "Ok", self.name("$valid")?)?,
                            ),
                            self.arm(none_pat, self.construct("Result.Result", "Err", range_err)?),
                        ],
                        origin: MatchOrigin::Explicit,
                    })?;
                    let err_pass = self.construct("Result.Result", "Err", self.name("$err")?)?;
                    self.make(ExprKind::Match {
                        value: Box::new(decoded_expr),
                        arms: vec![self.arm(ok_pat, check_maybe), self.arm(err_pat, err_pass)],
                        origin: MatchOrigin::Explicit,
                    })
                };
                let dec = self.call("Decode", "decode", vec![self.name("$json")?])?;
                let dec_from = self.call(
                    "Decode",
                    "decode_from",
                    vec![self.name("$input")?, self.name("$reader")?],
                )?;
                Ok(vec![
                    self.definition("decode", &["$json"], wrap_result(dec)?),
                    self.definition(
                        "decode_from",
                        &["$input", "$reader"],
                        wrap_result(dec_from)?,
                    ),
                ])
            }
            DeriveClass::Arbitrary => {
                if let Some((lo, hi, target_name)) = newtype_integer_range(info, base_ty) {
                    let lo_expr = self.signed_i64(lo)?;
                    let hi_expr = self.signed_i64(hi)?;
                    let generator = self.apply("Gen.range", vec![lo_expr, hi_expr])?;
                    let v = self.name("$f0")?;
                    let val = if target_name == "i64" {
                        v
                    } else {
                        self.make(ExprKind::Cast(
                            Box::new(v),
                            TypeExpr {
                                kind: TypeExprKind::Named(target_name.into()),
                                span: self.span,
                            },
                        ))?
                    };
                    let body = self.apply(
                        "Gen.map",
                        vec![self.lambda(&["$f0"], wrap(val)?)?, generator],
                    )?;
                    Ok(vec![self.definition("arbitrary", &[], body)])
                } else if info.refinement.is_some() {
                    Err(Diagnostic::of(
                        DiagnosticKind::DerivingUnavailable,
                        format!(
                            "deriving (Arbitrary) for refined '@newtype' '{}' requires a single contiguous i64-representable integer range proved to satisfy its predicate; implement 'instance Arbitrary<{}>' manually using '{}.try_make' or '{}.make'",
                            alias.name.text, alias.name.text, alias.name.text, alias.name.text
                        ),
                        self.span,
                    ))
                } else {
                    let body = wrap(self.name("$f0")?)?;
                    Ok(vec![self.definition(
                        "arbitrary",
                        &[],
                        self.mapped(1, body)?,
                    )])
                }
            }
        }
    }

    fn signed_i64(&self, value: i64) -> Result<Expr, Diagnostic> {
        if value >= 0 {
            self.make(ExprKind::Integer(value as u128, None))
        } else {
            let mag = value.unsigned_abs() as u128;
            let lit = self.make(ExprKind::Integer(mag, None))?;
            self.make(ExprKind::Unary(UnaryOp::Negate, Box::new(lit)))
        }
    }

    fn record(
        &self,
        record: &RecordDecl,
        class: DeriveClass,
    ) -> Result<Vec<Definition>, Diagnostic> {
        if let Some((backing, _)) = record.packed {
            match class {
                DeriveClass::Eq => {
                    let eq_body = self.binary(
                        BinaryOp::Equal,
                        self.packed_raw("$left", backing)?,
                        self.packed_raw("$right", backing)?,
                    )?;
                    let ne_body = self.binary(
                        BinaryOp::NotEqual,
                        self.packed_raw("$left", backing)?,
                        self.packed_raw("$right", backing)?,
                    )?;
                    return Ok(vec![
                        self.definition("eq", &["$left", "$right"], eq_body),
                        self.definition("ne", &["$left", "$right"], ne_body),
                    ]);
                }
                DeriveClass::Hash => {
                    let raw = self.packed_raw("$value", backing)?;
                    let body = self.call("Hash", "hash", vec![self.borrow_expr(raw, false)?])?;
                    return Ok(vec![self.definition("hash", &["$value"], body)]);
                }
                DeriveClass::Default => {
                    let zero = self.make(ExprKind::Integer(0, Some(backing.name().into())))?;
                    let target = TypeExpr {
                        kind: TypeExprKind::Named(key_path(&format!(
                            "{}.{}",
                            self.module, record.name.text
                        ))),
                        span: self.span,
                    };
                    let body = self.make(ExprKind::Cast(Box::new(zero), target))?;
                    return Ok(vec![self.definition("default", &[], body)]);
                }
                _ => {}
            }
        }
        if class == DeriveClass::Encode {
            // Method 0: `encode` (Value AST, backward-compatible).
            let mut bindings = vec![self.bind(
                "$object0",
                self.apply(
                    "Json.begin_object",
                    vec![self.integer(record.fields.len())?],
                )?,
            )];
            for (index, field) in record.fields.iter().enumerate() {
                let value = self.apply(
                    "Json.encode_field",
                    vec![
                        self.name(&format!("$object{index}"))?,
                        self.json_name(&field.name, field.json.as_ref())?,
                        self.field("$value", &field.name.text)?,
                    ],
                )?;
                bindings.push(self.bind(format!("$object{}", index + 1), value));
            }
            let result = self.apply(
                "Json.end_object",
                vec![self.name(&format!("$object{}", record.fields.len()))?],
            )?;
            let encode_def = self.definition("encode", &["$value"], self.block(bindings, result)?);

            // Method 1: `encode_into` (D29 direct UTF-8 streaming without intermediate Value).
            self.nodes.set(0);
            let encode_into_body = if record.fields.is_empty() {
                self.apply("Json.empty_object_into", vec![self.name("$out")?])?
            } else {
                let mut sbindings = vec![self.bind(
                    "$r0",
                    self.construct("Result.Result", "Ok", self.make(ExprKind::Unit)?)?,
                )];
                for (index, field) in record.fields.iter().enumerate() {
                    let units = json_units(&field.name, field.json.as_ref());
                    let prefix = format!(
                        "{}\"{}\":",
                        if index == 0 { "{" } else { "," },
                        json_escape_utf8(&units)
                    );
                    let value = self.apply(
                        "Json.write_field_into",
                        vec![
                            self.name(&format!("$r{index}"))?,
                            self.borrow_expr(self.utf8_text(&prefix)?, false)?,
                            self.field("$value", &field.name.text)?,
                            self.name("$out")?,
                        ],
                    )?;
                    sbindings.push(self.bind(format!("$r{}", index + 1), value));
                }
                let sresult = self.apply(
                    "Json.close_object_into",
                    vec![
                        self.name(&format!("$r{}", record.fields.len()))?,
                        self.name("$out")?,
                    ],
                )?;
                self.block(sbindings, sresult)?
            };
            let encode_into_def =
                self.definition("encode_into", &["$value", "$out"], encode_into_body);
            return Ok(vec![encode_def, encode_into_def]);
        }
        if class == DeriveClass::Decode {
            // Method 0: `decode` (Value AST, backward-compatible).
            // Every field is decoded in declaration order; the first error in that order wins.
            let count = record.fields.len();
            let mut bindings = vec![self.bind(
                "$shape",
                self.apply("Json.expect_object", vec![self.name("$json")?])?,
            )];
            for (index, field) in record.fields.iter().enumerate() {
                bindings.push(self.bind(
                    format!("$field{index}"),
                    self.apply(
                        "Json.decode_field",
                        vec![
                            self.name("$json")?,
                            self.json_name(&field.name, field.json.as_ref())?,
                        ],
                    )?,
                ));
            }
            bindings.push(self.bind(
                "$failed0",
                self.apply("Result.is_err", vec![self.borrow("$shape")?])?,
            ));
            for index in 0..count {
                let failed = self.binary(
                    BinaryOp::Or,
                    self.name(&format!("$failed{index}"))?,
                    self.apply(
                        "Result.is_err",
                        vec![self.borrow(&format!("$field{index}"))?],
                    )?,
                )?;
                bindings.push(self.bind(format!("$failed{}", index + 1), failed));
            }
            let mut errors = vec![self.bind(
                "$error0",
                self.apply(
                    "Json.keep_error",
                    vec![self.case("Maybe.Maybe", "None")?, self.name("$shape")?],
                )?,
            )];
            for index in 0..count {
                errors.push(self.bind(
                    format!("$error{}", index + 1),
                    self.apply(
                        "Json.keep_error",
                        vec![
                            self.name(&format!("$error{index}"))?,
                            self.name(&format!("$field{index}"))?,
                        ],
                    )?,
                ));
            }
            let failure = self.block(
                errors,
                self.construct(
                    "Result.Result",
                    "Error",
                    self.apply("Maybe.get", vec![self.name(&format!("$error{count}"))?])?,
                )?,
            )?;
            let fields = record
                .fields
                .iter()
                .enumerate()
                .map(|(index, field)| {
                    Ok(RecordField {
                        name: self.ident(&field.name.text),
                        value: self
                            .apply("Result.get", vec![self.name(&format!("$field{index}"))?])?,
                        shorthand: false,
                    })
                })
                .collect::<Result<_, Diagnostic>>()?;
            let value = self.make(ExprKind::Record {
                name: Box::new(
                    self.ident(key_path(&format!("{}.{}", self.module, record.name.text))),
                ),
                fields,
            })?;
            let success = self.construct("Result.Result", "Ok", value)?;
            let result =
                self.conditional(self.name(&format!("$failed{count}"))?, failure, success)?;
            let decode_def = self.definition("decode", &["$json"], self.block(bindings, result)?);

            // Method 1: `decode_from` (D29 direct pull decoding via `Json.SliceReader`).
            self.nodes.set(0);
            let field_names: Vec<(Vec<u16>, Option<String>)> = record
                .fields
                .iter()
                .map(|field| {
                    let units = json_units(&field.name, field.json.as_ref());
                    let utf8 = String::from_utf16(&units).ok();
                    (units, utf8)
                })
                .collect();
            let mut sbindings = vec![self.mut_bind(
                "$state",
                self.apply(
                    "Json.begin_decode_object",
                    vec![
                        self.integer(count)?,
                        self.name("$input")?,
                        self.name("$reader")?,
                    ],
                )?,
            )];
            for index in 0..count {
                sbindings.push(
                    self.mut_bind(format!("$slot{index}"), self.case("Maybe.Maybe", "None")?),
                );
            }
            let loop_cond = self.apply(
                "Json.next_object_key",
                vec![
                    self.name("$input")?,
                    self.name("$reader")?,
                    self.borrow_mut("$state")?,
                ],
            )?;
            let loop_body = if count == 0 {
                self.apply(
                    "Json.skip_unknown_field",
                    vec![
                        self.name("$input")?,
                        self.name("$reader")?,
                        self.borrow_mut("$state")?,
                    ],
                )?
            } else {
                let matcher = self.key_matcher(
                    &field_names,
                    "Json.key_equals",
                    "Json.key_equals_utf16",
                    "Json.find_key_in_table",
                    "Json.find_key_utf16",
                )?;
                let mut arms = Vec::with_capacity(count + 1);
                for index in 0..count {
                    let arm_body = self.apply(
                        "Json.decode_slot",
                        vec![
                            self.integer(index)?,
                            self.name("$input")?,
                            self.name("$reader")?,
                            self.borrow_mut(&format!("$slot{index}"))?,
                            self.borrow_mut("$state")?,
                        ],
                    )?;
                    arms.push(self.arm(self.integer_pattern(index)?, arm_body));
                }
                arms.push(self.arm(
                    Pattern {
                        kind: PatternKind::Wildcard,
                        span: self.span,
                        depth: 1,
                    },
                    self.apply(
                        "Json.skip_unknown_field",
                        vec![
                            self.name("$input")?,
                            self.name("$reader")?,
                            self.borrow_mut("$state")?,
                        ],
                    )?,
                ));
                let dispatch = self.make(ExprKind::Match {
                    value: Box::new(self.name("$index")?),
                    arms,
                    origin: MatchOrigin::Explicit,
                })?;
                self.block(vec![self.bind("$index", matcher)], dispatch)?
            };
            sbindings.push(self.stmt(self.while_loop(loop_cond, loop_body)?));
            for (index, (units, utf8)) in field_names.iter().enumerate() {
                let finish = if let Some(text) = utf8 {
                    self.apply(
                        "Json.finish_slot",
                        vec![
                            self.integer(index)?,
                            self.borrow_expr(self.utf8_text(text)?, false)?,
                            self.borrow_mut(&format!("$slot{index}"))?,
                            self.borrow_mut("$state")?,
                        ],
                    )?
                } else {
                    let lit = self.make(ExprKind::String(StringLiteral::Utf16(units.clone())))?;
                    self.apply(
                        "Json.finish_slot_utf16",
                        vec![
                            self.integer(index)?,
                            self.borrow_expr(lit, false)?,
                            self.borrow_mut(&format!("$slot{index}"))?,
                            self.borrow_mut("$state")?,
                        ],
                    )?
                };
                sbindings.push(self.stmt(finish));
            }
            let sfailure = self.construct(
                "Result.Result",
                "Error",
                self.apply("Json.object_error", vec![self.name("$state")?])?,
            )?;
            let sfields = record
                .fields
                .iter()
                .enumerate()
                .map(|(index, field)| {
                    Ok(RecordField {
                        name: self.ident(&field.name.text),
                        value: self
                            .apply("Maybe.get", vec![self.name(&format!("$slot{index}"))?])?,
                        shorthand: false,
                    })
                })
                .collect::<Result<_, Diagnostic>>()?;
            let svalue = self.make(ExprKind::Record {
                name: Box::new(
                    self.ident(key_path(&format!("{}.{}", self.module, record.name.text))),
                ),
                fields: sfields,
            })?;
            let ssuccess = self.construct("Result.Result", "Ok", svalue)?;
            let sresult = self.conditional(
                self.apply("Json.object_failed", vec![self.borrow("$state")?])?,
                sfailure,
                ssuccess,
            )?;
            let decode_from_def = self.definition(
                "decode_from",
                &["$input", "$reader"],
                self.block(sbindings, sresult)?,
            );
            return Ok(vec![decode_def, decode_from_def]);
        }
        if class == DeriveClass::Display {
            let mut text = self.text(&format!("{} {{", record.name.text))?;
            let mut bindings = Vec::new();
            for (index, field) in record.fields.iter().enumerate() {
                let label = self.text(&format!(
                    "{}{}: ",
                    if index == 0 { " " } else { ", " },
                    field.name.text
                ))?;
                let value = self.binary(
                    BinaryOp::Add,
                    self.binary(BinaryOp::Add, text, label)?,
                    self.quoted(self.field("$value", &field.name.text)?)?,
                )?;
                let name = format!("$text{index}");
                bindings.push(Binding {
                    name: self.ident(&name),
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: None,
                    value,
                    else_branch: None,
                });
                text = self.name(&name)?;
            }
            let result = self.binary(BinaryOp::Add, text, self.text(" }")?)?;
            let body = self.make(ExprKind::Block {
                bindings,
                result: Box::new(result),
            })?;
            return Ok(vec![self.definition("display", &["$value"], body)]);
        }
        if class == DeriveClass::Hash {
            let mut state = self.hash_start(0x52, record.fields.len() as u64)?;
            let mut bindings = Vec::new();
            for (index, field) in record.fields.iter().enumerate() {
                let value = self.mix(
                    self.mix(state, self.word(index as u64)?)?,
                    self.call(
                        "Hash",
                        "hash",
                        vec![self.field("$value", &field.name.text)?],
                    )?,
                )?;
                let name = format!("$hash{index}");
                bindings.push(Binding {
                    name: self.ident(&name),
                    pattern: None,
                    mutable: false,
                    using: false,
                    recursion: Recursion::None,
                    annotation: None,
                    value,
                    else_branch: None,
                });
                state = self.name(&name)?;
            }
            let body = self.make(ExprKind::Block {
                bindings,
                result: Box::new(state),
            })?;
            return Ok(vec![self.definition("hash", &["$value"], body)]);
        }
        if class == DeriveClass::Arbitrary {
            if record.fields.is_empty() {
                return Err(Diagnostic::of(
                    DiagnosticKind::DerivingUnavailable,
                    "deriving (Arbitrary) needs at least one field",
                    self.span,
                ));
            }
            let fields = record
                .fields
                .iter()
                .enumerate()
                .map(|(index, field)| {
                    Ok(RecordField {
                        name: self.ident(&field.name.text),
                        value: self.name(&format!("$f{index}"))?,
                        shorthand: false,
                    })
                })
                .collect::<Result<_, Diagnostic>>()?;
            let body = self.make(ExprKind::Record {
                name: Box::new(
                    self.ident(key_path(&format!("{}.{}", self.module, record.name.text))),
                ),
                fields,
            })?;
            return Ok(vec![self.definition(
                "arbitrary",
                &[],
                self.mapped(record.fields.len(), body)?,
            )]);
        }
        if class == DeriveClass::Default {
            let fields = record
                .fields
                .iter()
                .map(|field| {
                    Ok(RecordField {
                        name: self.ident(&field.name.text),
                        value: self.call("Default", "default", Vec::new())?,
                        shorthand: false,
                    })
                })
                .collect::<Result<_, Diagnostic>>()?;
            let body = self.make(ExprKind::Record {
                name: Box::new(
                    self.ident(key_path(&format!("{}.{}", self.module, record.name.text))),
                ),
                fields,
            })?;
            return Ok(vec![self.definition("default", &[], body)]);
        }
        self.operators(class)?
            .iter()
            .map(|&(method, operator)| {
                let mut body = self.boolean(matches!(
                    operator,
                    BinaryOp::Equal | BinaryOp::LessEqual | BinaryOp::GreaterEqual
                ))?;
                if operator == BinaryOp::NotEqual {
                    body = self.negate_equal()?;
                } else {
                    for field in record.fields.iter().rev() {
                        let equal = self.call(
                            "Eq",
                            "eq",
                            vec![
                                self.field("$left", &field.name.text)?,
                                self.field("$right", &field.name.text)?,
                            ],
                        )?;
                        body = if class == DeriveClass::Eq {
                            self.binary(BinaryOp::And, equal, body)?
                        } else {
                            let compared = self.call(
                                "Ord",
                                method,
                                vec![
                                    self.field("$left", &field.name.text)?,
                                    self.field("$right", &field.name.text)?,
                                ],
                            )?;
                            self.conditional(equal, body, compared)?
                        };
                    }
                }
                Ok(self.definition(method, &["$left", "$right"], body))
            })
            .collect()
    }
    fn pattern(&self, union: &UnionDecl, index: usize, binding: Option<&str>) -> Pattern {
        let case = &union.cases[index];
        let arguments = case
            .payload
            .as_ref()
            .map(|_| Pattern {
                kind: binding.map_or(PatternKind::Wildcard, |name| {
                    PatternKind::Binding(self.ident(name))
                }),
                span: self.span,
                depth: 1,
            })
            .into_iter()
            .collect();
        Pattern {
            kind: PatternKind::Apply(
                self.ident(key_path(&format!(
                    "{}.{}.{}",
                    self.module, union.name.text, case.name.text
                ))),
                arguments,
            ),
            span: self.span,
            depth: 2,
        }
    }
    pub(super) fn matched(&self, name: &str, arms: Vec<MatchArm>) -> Result<Expr, Diagnostic> {
        self.make(ExprKind::Match {
            value: Box::new(self.name(name)?),
            arms,
            origin: MatchOrigin::Explicit,
        })
    }
    pub(super) fn arm(&self, pattern: Pattern, body: Expr) -> MatchArm {
        MatchArm {
            pattern,
            body,
            guard: None,
            span: self.span,
        }
    }
    fn tag(&self, union: &UnionDecl, name: &str) -> Result<Expr, Diagnostic> {
        self.matched(
            name,
            (0..union.cases.len())
                .map(|index| Ok(self.arm(self.pattern(union, index, None), self.integer(index)?)))
                .collect::<Result<_, Diagnostic>>()?,
        )
    }
    fn union(&self, union: &UnionDecl, class: DeriveClass) -> Result<Vec<Definition>, Diagnostic> {
        let owner = format!("{}.{}", self.module, union.name.text);
        if class == DeriveClass::Encode {
            // Method 0: `encode` (Value AST, backward-compatible).
            // `"Case"` without a payload, `{"Case": payload}` with one.
            let mut arms = Vec::new();
            for (index, case) in union.cases.iter().enumerate() {
                let body = if case.payload.is_some() {
                    self.apply(
                        "Json.encode_case",
                        vec![
                            self.json_name(&case.name, case.json.as_ref())?,
                            self.name("$payload")?,
                        ],
                    )?
                } else {
                    self.apply(
                        "Json.encode_tag",
                        vec![self.json_name(&case.name, case.json.as_ref())?],
                    )?
                };
                arms.push(self.arm(self.pattern(union, index, Some("$payload")), body));
            }
            let encode_def = self.definition("encode", &["$value"], self.matched("$value", arms)?);

            // Method 1: `encode_into` (D29 direct UTF-8 streaming without intermediate Value).
            self.nodes.set(0);
            let mut sarms = Vec::new();
            for (index, case) in union.cases.iter().enumerate() {
                let units = json_units(&case.name, case.json.as_ref());
                let escaped = json_escape_utf8(&units);
                let body = if case.payload.is_some() {
                    let prefix = format!("{{\"{escaped}\":");
                    self.apply(
                        "Json.write_case_into",
                        vec![
                            self.borrow_expr(self.utf8_text(&prefix)?, false)?,
                            self.name("$payload")?,
                            self.name("$out")?,
                        ],
                    )?
                } else {
                    let raw = format!("\"{escaped}\"");
                    self.apply(
                        "Json.write_raw_into",
                        vec![
                            self.borrow_expr(self.utf8_text(&raw)?, false)?,
                            self.name("$out")?,
                        ],
                    )?
                };
                sarms.push(self.arm(self.pattern(union, index, Some("$payload")), body));
            }
            let encode_into_def = self.definition(
                "encode_into",
                &["$value", "$out"],
                self.matched("$value", sarms)?,
            );
            return Ok(vec![encode_def, encode_into_def]);
        }
        if class == DeriveClass::Decode {
            // Method 0: `decode` (Value AST, backward-compatible).
            let names = union
                .cases
                .iter()
                .map(|case| self.json_name(&case.name, case.json.as_ref()))
                .collect::<Result<_, Diagnostic>>()?;
            let payloads = union
                .cases
                .iter()
                .map(|case| self.boolean(case.payload.is_some()))
                .collect::<Result<_, Diagnostic>>()?;
            let bindings = vec![
                self.bind("$names", self.make(ExprKind::Array(names))?),
                self.bind("$payloads", self.make(ExprKind::Array(payloads))?),
                self.bind(
                    "$index",
                    self.apply(
                        "Json.case_index",
                        vec![
                            self.name("$json")?,
                            self.borrow("$names")?,
                            self.borrow("$payloads")?,
                        ],
                    )?,
                ),
            ];
            let mut arms = Vec::new();
            for (index, case) in union.cases.iter().enumerate() {
                let body = if case.payload.is_some() {
                    let payload = self.apply("Json.decode_payload", vec![self.name("$json")?])?;
                    self.apply(
                        "Result.map",
                        vec![self.case(&owner, &case.name.text)?, payload],
                    )?
                } else {
                    self.construct("Result.Result", "Ok", self.case(&owner, &case.name.text)?)?
                };
                // The last case takes every other index, so the match is exhaustive.
                let pattern = if index + 1 == union.cases.len() {
                    Pattern {
                        kind: PatternKind::Wildcard,
                        span: self.span,
                        depth: 1,
                    }
                } else {
                    self.integer_pattern(index)?
                };
                arms.push(self.arm(pattern, body));
            }
            let selected = self.make(ExprKind::Match {
                value: Box::new(self.apply("Result.get", vec![self.name("$index")?])?),
                arms,
                origin: MatchOrigin::Explicit,
            })?;
            let failure = self.construct(
                "Result.Result",
                "Error",
                self.apply("Result.err", vec![self.name("$index")?])?,
            )?;
            let result = self.conditional(
                self.apply("Result.is_err", vec![self.borrow("$index")?])?,
                failure,
                selected,
            )?;
            let decode_def = self.definition("decode", &["$json"], self.block(bindings, result)?);

            // Method 1: `decode_from` (D29 direct pull decoding via `Json.SliceReader`).
            self.nodes.set(0);
            let case_names: Vec<(Vec<u16>, Option<String>)> = union
                .cases
                .iter()
                .map(|case| {
                    let units = json_units(&case.name, case.json.as_ref());
                    let utf8 = String::from_utf16(&units).ok();
                    (units, utf8)
                })
                .collect();
            let sbindings = vec![self.bind(
                "$state",
                self.apply(
                    "Json.begin_decode_union",
                    vec![self.name("$input")?, self.name("$reader")?],
                )?,
            )];
            let matcher = self.key_matcher(
                &case_names,
                "Json.union_key_equals",
                "Json.union_key_equals_utf16",
                "Json.find_union_key_in_table",
                "Json.find_union_key_utf16",
            )?;
            let mut sarms = Vec::with_capacity(union.cases.len() + 1);
            for (index, case) in union.cases.iter().enumerate() {
                let arm_body = if case.payload.is_some() {
                    self.apply(
                        "Json.decode_union_case",
                        vec![
                            self.case(&owner, &case.name.text)?,
                            self.name("$input")?,
                            self.name("$reader")?,
                            self.name("$state")?,
                        ],
                    )?
                } else {
                    self.apply(
                        "Json.decode_union_tag",
                        vec![
                            self.case(&owner, &case.name.text)?,
                            self.name("$input")?,
                            self.name("$reader")?,
                            self.name("$state")?,
                        ],
                    )?
                };
                sarms.push(self.arm(self.integer_pattern(index)?, arm_body));
            }
            sarms.push(self.arm(
                Pattern {
                    kind: PatternKind::Wildcard,
                    span: self.span,
                    depth: 1,
                },
                self.apply(
                    "Json.unknown_union_case",
                    vec![
                        self.name("$input")?,
                        self.name("$reader")?,
                        self.name("$state")?,
                    ],
                )?,
            ));
            let sdispatch = self.make(ExprKind::Match {
                value: Box::new(self.name("$index")?),
                arms: sarms,
                origin: MatchOrigin::Explicit,
            })?;
            let smatched = self.block(vec![self.bind("$index", matcher)], sdispatch)?;
            let sfailure = self.construct(
                "Result.Result",
                "Error",
                self.apply("Json.union_error", vec![self.name("$state")?])?,
            )?;
            let sresult = self.conditional(
                self.apply("Json.union_failed", vec![self.borrow("$state")?])?,
                sfailure,
                smatched,
            )?;
            let decode_from_def = self.definition(
                "decode_from",
                &["$input", "$reader"],
                self.block(sbindings, sresult)?,
            );
            return Ok(vec![decode_def, decode_from_def]);
        }
        if class == DeriveClass::Display {
            let mut arms = Vec::new();
            for (index, case) in union.cases.iter().enumerate() {
                let body = if case.payload.is_some() {
                    self.binary(
                        BinaryOp::Add,
                        self.text(&format!("{} ", case.name.text))?,
                        self.quoted(self.name("$payload")?)?,
                    )?
                } else {
                    self.text(&case.name.text)?
                };
                arms.push(self.arm(self.pattern(union, index, Some("$payload")), body));
            }
            return Ok(vec![self.definition(
                "display",
                &["$value"],
                self.matched("$value", arms)?,
            )]);
        }
        if class == DeriveClass::Hash {
            let mut arms = Vec::new();
            for (index, case) in union.cases.iter().enumerate() {
                let payload = if case.payload.is_some() {
                    self.call("Hash", "hash", vec![self.name("$payload")?])?
                } else {
                    self.word(u64::MAX)?
                };
                let value = self.mix(self.hash_start(0x55, index as u64)?, payload)?;
                arms.push(self.arm(self.pattern(union, index, Some("$payload")), value));
            }
            return Ok(vec![self.definition(
                "hash",
                &["$value"],
                self.matched("$value", arms)?,
            )]);
        }
        if class == DeriveClass::Arbitrary {
            let owner = format!("{}.{}", self.module, union.name.text);
            let mut generators = Vec::new();
            for case in &union.cases {
                generators.push(if case.payload.is_some() {
                    let value = self.construct(&owner, &case.name.text, self.name("$f0")?)?;
                    self.mapped(1, value)?
                } else {
                    let value = self.case(&owner, &case.name.text)?;
                    self.apply(
                        "Gen.map",
                        vec![
                            self.lambda(&["_"], value)?,
                            self.apply("Gen.constant", vec![self.make(ExprKind::Unit)?])?,
                        ],
                    )?
                });
            }
            let body = self.apply("Gen.one_of", vec![self.make(ExprKind::Array(generators))?])?;
            return Ok(vec![self.definition("arbitrary", &[], body)]);
        }
        if class == DeriveClass::Default {
            let case = &union.cases[0];
            let owner = self.name(&key_path(&format!("{}.{}", self.module, union.name.text)))?;
            let mut body = self.make(ExprKind::Field(
                Box::new(owner),
                self.ident(&case.name.text),
            ))?;
            if case.payload.is_some() {
                body = self.make(ExprKind::Call(
                    Box::new(body),
                    vec![self.call("Default", "default", Vec::new())?],
                ))?;
            }
            return Ok(vec![self.definition("default", &[], body)]);
        }
        self.operators(class)?
            .iter()
            .map(|&(method, operator)| {
                if operator == BinaryOp::NotEqual {
                    return Ok(self.definition(method, &["$left", "$right"], self.negate_equal()?));
                }
                let mut arms = Vec::new();
                for (index, case) in union.cases.iter().enumerate() {
                    let compared = if case.payload.is_some() {
                        self.call(
                            class.name(),
                            method,
                            vec![self.name("$payload_left")?, self.name("$payload_right")?],
                        )?
                    } else {
                        self.boolean(matches!(
                            operator,
                            BinaryOp::Equal | BinaryOp::LessEqual | BinaryOp::GreaterEqual
                        ))?
                    };
                    let mut right = vec![
                        self.arm(self.pattern(union, index, Some("$payload_right")), compared),
                    ];
                    if union.cases.len() > 1 {
                        right.push(self.arm(
                            Pattern {
                                kind: PatternKind::Wildcard,
                                span: self.span,
                                depth: 1,
                            },
                            self.boolean(false)?,
                        ));
                    }
                    arms.push(self.arm(
                        self.pattern(union, index, Some("$payload_left")),
                        self.matched("$right", right)?,
                    ));
                }
                let mut body = self.matched("$left", arms)?;
                if class == DeriveClass::Ord {
                    let bindings = ["$left", "$right"]
                        .into_iter()
                        .map(|name| {
                            Ok(Binding {
                                name: self.ident(format!("{name}_tag")),
                                pattern: None,
                                mutable: false,
                                using: false,
                                recursion: Recursion::None,
                                annotation: None,
                                value: self.tag(union, name)?,
                                else_branch: None,
                            })
                        })
                        .collect::<Result<_, Diagnostic>>()?;
                    body = self.conditional(
                        self.binary(
                            BinaryOp::Equal,
                            self.name("$left_tag")?,
                            self.name("$right_tag")?,
                        )?,
                        body,
                        self.binary(operator, self.name("$left_tag")?, self.name("$right_tag")?)?,
                    )?;
                    body = self.make(ExprKind::Block {
                        bindings,
                        result: Box::new(body),
                    })?;
                }
                Ok(self.definition(method, &["$left", "$right"], body))
            })
            .collect()
    }
}
