use super::*;

impl Classes {
    /// The name of a class: a built-in class's name, or a user class's `Module.Name`.
    pub(in crate::check) fn declared_name(&self, class: usize) -> &str {
        &self.declarations[class].name
    }

    pub(in crate::check) fn class_is_builtin(&self, class: usize) -> bool {
        self.declarations[class].builtin
    }

    /// The class named `name` (`Add`, or a user class as `Module.Name`).
    pub(in crate::check) fn class_id(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied()
    }

    pub(in crate::check) fn method_name(&self, class: usize, method: usize) -> &str {
        &self.declarations[class].methods[method].name
    }

    pub(in crate::check) fn method_signature_at(
        &self,
        class: usize,
        method: usize,
    ) -> Option<&Signature> {
        self.declarations[class]
            .methods
            .get(method)
            .and_then(|method| method.signature.as_ref().ok())
    }

    pub(in crate::check) fn index_method(
        &self,
        function: usize,
    ) -> Option<crate::check::IndexMethodKind> {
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

    /// GC34: whether `function` is a method of a non-derived built-in arithmetic operator instance
    /// (`Add`, `Sub`, `Mul`, `Div`, `Rem`, `Pow`, or `Neg`), which receives borrowed operands.
    pub(in crate::check) fn arithmetic_method(&self, function: usize) -> bool {
        self.instances.iter().any(|inst| {
            let class = &self.declarations[inst.class];
            class.builtin
                && borrowed_arithmetic_class(&class.name)
                && !inst.derived
                && inst.methods.iter().any(|(method, _)| *method == function)
        })
    }

    pub(in crate::check) fn instance_views(&self) -> Vec<InstanceView<'_>> {
        let mut views: Vec<InstanceView<'_>> = self
            .instances
            .iter()
            .map(|instance| {
                let (head, extra_args) = if self.declarations[instance.class].name == "Iterator"
                    && let Type::Tuple(parts) = &instance.head
                    && let [it_ty, item_ty] = parts.as_slice()
                {
                    (it_ty, vec![item_ty])
                } else {
                    (&instance.head, Vec::new())
                };
                InstanceView {
                    class: instance.class,
                    head,
                    extra_args,
                    derived: instance.derived,
                    span: instance.span,
                    methods: instance
                        .methods
                        .iter()
                        .zip(&self.declarations[instance.class].methods)
                        .map(|((function, _), method)| (*function, method.name.as_str()))
                        .collect(),
                }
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

    pub(in crate::check) fn reads_parameter(&self, function: &str, index: usize) -> bool {
        self.function_reads
            .get(function)
            .and_then(|reads| reads.get(index))
            == Some(&true)
    }

    pub(in crate::check) fn has_user_written_body(&self, function: usize) -> bool {
        self.user_written_methods.contains(&function)
    }

    pub(in crate::check) fn is_derived_instance_method(&self, function: usize) -> bool {
        self.derived_instance_methods.contains(&function)
    }

    pub(in crate::check) fn derived_instance_methods(&self) -> &BTreeSet<usize> {
        &self.derived_instance_methods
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
            iterator_instances: Vec::new(),
            iterator_heads: BTreeMap::new(),
            operator_instances: Vec::new(),
            operator_heads: BTreeMap::new(),
            oei_classes: BTreeSet::new(),
            oei_lr_heads: BTreeMap::new(),
            oei_lro_heads: BTreeMap::new(),
            lookup: BTreeMap::new(),
            function_reads: BTreeMap::new(),
            user_written_methods: BTreeSet::new(),
            derived_instance_methods: BTreeSet::new(),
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
        // `Encode` and `Decode` convert through `Json.Value` (D08) or directly via UTF-8 byte
        // buffers / `Json.SliceReader` (D29). Std and user source instances implement them, so the
        // methods have no operation; an anonymous union alone has built-in instances
        // (`Specializer::union_codec`, A26).
        let json = |class: &str| {
            let span = Span::default();
            let value = names.std_type("Json", "Value", Box::default(), span);
            let error = names.std_type("Json", "Error", Box::default(), span);
            let slice_reader = names.std_type("Json", "SliceReader", Box::default(), span);
            value
                .and_then(|value| Ok((value, error?, slice_reader?)))
                .map_err(|_| {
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
        let byte = Type::Integer(8, false);
        let encode = json("Encode").and_then(|(value, error, _)| {
            Ok(Signature {
                parameters: vec![Type::Reference(Box::new(a.clone()), false)],
                result: result(value, error)?,
            })
        });
        let encode_into = json("Encode").and_then(|(_, error, _)| {
            Ok(Signature {
                parameters: vec![
                    Type::Reference(Box::new(a.clone()), false),
                    Type::Reference(Box::new(Type::Vec(Box::new(byte.clone()))), true),
                ],
                result: result(Type::Unit, error)?,
            })
        });
        let decode = json("Decode").and_then(|(value, error, _)| {
            Ok(Signature {
                parameters: vec![Type::Reference(Box::new(value), false)],
                result: result(a.clone(), error)?,
            })
        });
        let decode_from = json("Decode").and_then(|(_, error, slice_reader)| {
            Ok(Signature {
                parameters: vec![
                    Type::Reference(Box::new(Type::Array(Box::new(byte.clone()))), false),
                    Type::Reference(Box::new(slice_reader), true),
                ],
                result: result(a.clone(), error)?,
            })
        });
        for (class, name, signature) in [
            ("Encode", "encode", encode),
            ("Encode", "encode_into", encode_into),
            ("Decode", "decode", decode),
            ("Decode", "decode_from", decode_from),
        ] {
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
        // C19: `Iterator.next :: ref mut Self -> Maybe<Item>` advances a stack-allocated iterator.
        let iterator_next = names
            .std_type(
                "Maybe",
                "Maybe",
                vec![Type::Variable("$item".into())].into(),
                Span::default(),
            )
            .map(|result| Signature {
                parameters: vec![Type::Reference(Box::new(Type::Variable("a".into())), true)],
                result,
            })
            .map_err(|_| {
                Diagnostic::of(
                    DiagnosticKind::StdItemMissing,
                    "Iterator needs the standard module Maybe",
                    Span::default(),
                )
            });
        classes.declarations[classes.names["Iterator"]]
            .methods
            .push(Method {
                name: "next".into(),
                signature: iterator_next,
                operation: None,
                default: None,
            });
        // PR71: `Iterator.__step :: ref mut Self -> Iter.Step<Item>` is std-only (`E1022`) and
        // yields `Done`/`Skip`/`Yield` without nested search loops inside adapter `next` bodies.
        let iterator_step = names
            .std_type(
                "Iter",
                "Step",
                vec![Type::Variable("$item".into())].into(),
                Span::default(),
            )
            .map(|result| Signature {
                parameters: vec![Type::Reference(Box::new(Type::Variable("a".into())), true)],
                result,
            })
            .map_err(|_| {
                Diagnostic::of(
                    DiagnosticKind::StdItemMissing,
                    "Iterator.__step needs the standard module Iter",
                    Span::default(),
                )
            });
        classes.declarations[classes.names["Iterator"]]
            .methods
            .push(Method {
                name: "__step".into(),
                signature: iterator_step,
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
                                            bits: None,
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

    pub(in crate::check) fn class_name(
        &self,
        name: &Ident,
        module: &str,
        names: &Names,
    ) -> Result<&str, Diagnostic> {
        Ok(&self.declarations[self.resolve(names, module, name)?].name)
    }

    pub(in crate::check) fn method_signature(
        &self,
        class: &str,
        method: &str,
    ) -> Option<&Signature> {
        self.declarations[*self.names.get(class)?]
            .methods
            .iter()
            .find(|candidate| candidate.name == method)?
            .signature
            .as_ref()
            .ok()
    }

    pub(in crate::check) fn default_function(&self, class: &str, method: &str) -> Option<usize> {
        self.declarations[*self.names.get(class)?]
            .methods
            .iter()
            .find(|candidate| candidate.name == method)?
            .default
    }

    pub(in crate::check) fn instance_functions(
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

    pub(in crate::check) fn constraint_kinds(
        &self,
        expressions: &[ConstraintExpr],
        module: &str,
        names: &Names,
    ) -> Result<BTreeMap<String, usize>, Diagnostic> {
        let mut kinds = BTreeMap::new();
        for expression in expressions {
            if let ConstraintName::Class(name) = &expression.name {
                let class = self.resolve(names, module, name)?;
                let arity = self.declarations[class].arity;
                if let TypeExprKind::Variable(variable) = &expression.ty.kind
                    && kinds
                        .insert(variable.clone(), arity)
                        .is_some_and(|previous| previous != arity)
                {
                    return Err(Diagnostic::of(
                        DiagnosticKind::TypeVariableKindConflict,
                        "type variable is constrained at incompatible kinds",
                        expression.ty.span,
                    ));
                }
                for extra in &expression.extra_args {
                    if let TypeExprKind::Variable(variable) = &extra.kind
                        && kinds
                            .insert(variable.clone(), 0)
                            .is_some_and(|previous| previous != 0)
                    {
                        return Err(Diagnostic::of(
                            DiagnosticKind::TypeVariableKindConflict,
                            "type variable is constrained at incompatible kinds",
                            extra.span,
                        ));
                    }
                }
            }
        }
        Ok(kinds)
    }

    pub(in crate::check) fn extend_determined_variables(
        &self,
        determined: &mut Vec<String>,
        expressions: &[ConstraintExpr],
        module: &str,
        names: &Names,
        kinds: &BTreeMap<String, usize>,
    ) -> Result<(), Diagnostic> {
        let iterator_class = self.names["Iterator"];
        for _ in 0..expressions.len() {
            let mut added = false;
            for expression in expressions {
                let ConstraintName::Class(name) = &expression.name else {
                    continue;
                };
                if self.resolve(names, module, name).ok() != Some(iterator_class)
                    || expression.extra_args.len() != 1
                {
                    continue;
                }
                let it_ty = resolve_type_with_kinds(&expression.ty, module, names, kinds)?;
                if variables(&it_ty).iter().all(|v| determined.contains(v)) {
                    let item_ty =
                        resolve_type_with_kinds(&expression.extra_args[0], module, names, kinds)?;
                    for v in variables(&item_ty) {
                        if !determined.contains(&v) {
                            determined.push(v);
                            added = true;
                        }
                    }
                }
            }
            if !added {
                break;
            }
        }
        Ok(())
    }

    pub(in crate::check) fn constraint_type(
        &self,
        expression: &ConstraintExpr,
        module: &str,
        names: &Names,
        kinds: &BTreeMap<String, usize>,
    ) -> Result<Type, Diagnostic> {
        if let ConstraintName::Class(name) = &expression.name {
            let class = self.resolve(names, module, name)?;
            if class == self.names["Iterator"] {
                if expression.extra_args.len() != 1 {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ExpectedSingleTypeArgument,
                        "Iterator constraints take two type arguments: Iterator<Self, Item>",
                        name.span,
                    ));
                }
                let it_ty = resolve_type_with_kinds(&expression.ty, module, names, kinds)?;
                let item_ty =
                    resolve_type_with_kinds(&expression.extra_args[0], module, names, kinds)?;
                return Ok(Type::Tuple(vec![it_ty, item_ty]));
            }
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

    pub(in crate::check) fn resolve_constraints(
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
        let kinds = self
            .constraint_kinds(expressions, module, names)
            .map_err(|error| {
                if error.code == "E1016" {
                    error.recode(DiagnosticKind::UnknownClassInContext)
                } else {
                    error
                }
            })?;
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
                if class == self.names["Iterator"] {
                    if expression.extra_args.len() != 1 {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ExpectedSingleTypeArgument,
                            "Iterator constraints take two type arguments: Iterator<Self, Item>",
                            name.span,
                        ));
                    }
                    let it_ty = resolve_type_with_kinds(&expression.ty, module, names, &kinds)?;
                    bounded_type(&it_ty, expression.ty.span)?;
                    let item_ty =
                        resolve_type_with_kinds(&expression.extra_args[0], module, names, &kinds)?;
                    bounded_type(&item_ty, expression.extra_args[0].span)?;
                    return Ok(Constraint {
                        class,
                        ty: Type::Tuple(vec![it_ty, item_ty]),
                        span: name.span,
                    });
                }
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

    pub(in crate::check) fn validate_superclasses(&self) -> Result<(), Diagnostic> {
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

    pub(in crate::check) fn superclasses(
        &self,
        constraint: &Constraint,
    ) -> Result<Vec<Constraint>, Diagnostic> {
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
    pub(in crate::check) fn vtable_classes(&self, roots: &[usize]) -> Vec<usize> {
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
    pub(in crate::check) fn dyn_roots(&self, dyn_type: &DynType) -> Vec<usize> {
        dyn_type
            .classes
            .iter()
            .map(|name| self.names[name.as_ref()])
            .collect()
    }

    /// Whether a dyn value of `source` becomes one of `target` by switching its vtable (A14
    /// Phase 2): `source` dispatches every class of `target`, so the slots of `target` are
    /// slots of `source` too. `Dyn.of` checks the markers as constraints.
    pub(in crate::check) fn upcasts(&self, source: &DynType, target: &DynType) -> bool {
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
    pub(in crate::check) fn dyn_slots(
        &self,
        dyn_type: &DynType,
    ) -> Result<Vec<(usize, usize)>, String> {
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
            if class.builtin && class.name == "Iterator" {
                return Err(
                    "Iterator has an associated item type and is dispatched statically".into(),
                );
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
    pub(in crate::check) fn dyn_error(
        &self,
        dyn_type: &DynType,
        reason: &str,
        span: Span,
    ) -> Diagnostic {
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
    pub(in crate::check) fn find(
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

    pub(in crate::check) fn inline_constraints(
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

    pub(in crate::check) fn expanded_inline_constraints(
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
                        extra_args: Vec::new(),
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
        // D29: default streaming methods for hand-written `Encode` / `Decode` instances that only
        // implement `encode` / `decode` (synthesized only when std's `Json` module is loaded).
        if modules
            .iter()
            .any(|input| input.name == "Json" && names.origin(input.name) == ModuleOrigin::Std)
        {
            for (class_name, method_index, helper, params) in [
                (
                    "Encode",
                    1,
                    "Json.__encode_into_default",
                    ["$value", "$output"],
                ),
                (
                    "Decode",
                    1,
                    "Json.__decode_from_default",
                    ["$input", "$reader"],
                ),
            ] {
                let id = self.names[class_name];
                let class = &mut self.declarations[id];
                let method = &mut class.methods[method_index];
                let Ok(signature) = &method.signature else {
                    continue;
                };
                let span = Span::default();
                let ident = |text: String| Ident {
                    text,
                    span,
                    provenance: Provenance::Generated,
                };
                let call = Expr {
                    kind: ExprKind::Call(
                        Box::new(Expr {
                            kind: ExprKind::QualifiedFunction(ident(helper.into())),
                            span,
                            depth: 1,
                        }),
                        params
                            .iter()
                            .map(|name| Expr {
                                kind: ExprKind::Name(ident((*name).into())),
                                span,
                                depth: 1,
                            })
                            .collect(),
                    ),
                    span,
                    depth: 2,
                };
                let definition = Definition {
                    pure: false,
                    name: ident(method.name.clone()),
                    recursion: Some(method.name.clone()),
                    parameters: params
                        .iter()
                        .map(|name| (ident((*name).into()), false))
                        .collect(),
                    body: call,
                };
                let constraints = vec![ConstraintExpr {
                    name: ConstraintName::Class(ident(class_name.into())),
                    ty: TypeExpr {
                        kind: TypeExprKind::Variable(class.variable.clone()),
                        span,
                    },
                    extra_args: Vec::new(),
                }];
                let function = functions.len();
                functions.push((
                    "Json".to_owned(),
                    instance_function(
                        signature,
                        None,
                        &BTreeMap::new(),
                        &definition,
                        format!("$instance.default.{function}.{}", method.name),
                        constraints,
                        types,
                    )?,
                ));
                method.default = Some(function);
            }
        }
        // PR71: default `__step` for `Iterator` instances that only implement `next` (synthesized
        // only when std's `Iter` module is loaded). Putting the body directly in `Iter` keeps
        // `Iter.Step` private and lets `recursion_targets` exclude adapters that override `__step`.
        if modules
            .iter()
            .any(|input| input.name == "Iter" && names.origin(input.name) == ModuleOrigin::Std)
        {
            let id = self.names["Iterator"];
            let class = &mut self.declarations[id];
            let method = &mut class.methods[1];
            if let Ok(signature) = &method.signature {
                let span = Span::default();
                let ident = |text: String| Ident {
                    text,
                    span,
                    provenance: Provenance::Generated,
                };
                let make_expr = |kind: ExprKind, depth: usize| Expr { kind, span, depth };
                let next_call = make_expr(
                    ExprKind::Call(
                        Box::new(make_expr(
                            ExprKind::Field(
                                Box::new(make_expr(
                                    ExprKind::Name(ident("$class.Iterator".into())),
                                    1,
                                )),
                                ident("next".into()),
                            ),
                            1,
                        )),
                        vec![make_expr(ExprKind::Name(ident("$self".into())), 1)],
                    ),
                    2,
                );
                let arms = vec![
                    MatchArm {
                        pattern: Pattern {
                            kind: PatternKind::Apply(
                                ident("::Maybe.Maybe.Some".into()),
                                vec![Pattern {
                                    kind: PatternKind::Binding(ident("$item".into())),
                                    span,
                                    depth: 1,
                                }],
                            ),
                            span,
                            depth: 2,
                        },
                        guard: None,
                        body: make_expr(
                            ExprKind::Call(
                                Box::new(make_expr(
                                    ExprKind::Field(
                                        Box::new(make_expr(
                                            ExprKind::Name(ident("Step".into())),
                                            1,
                                        )),
                                        ident("Yield".into()),
                                    ),
                                    1,
                                )),
                                vec![make_expr(ExprKind::Name(ident("$item".into())), 1)],
                            ),
                            2,
                        ),
                        span,
                    },
                    MatchArm {
                        pattern: Pattern {
                            kind: PatternKind::Binding(ident("::Maybe.Maybe.None".into())),
                            span,
                            depth: 1,
                        },
                        guard: None,
                        body: make_expr(
                            ExprKind::Field(
                                Box::new(make_expr(ExprKind::Name(ident("Step".into())), 1)),
                                ident("Done".into()),
                            ),
                            1,
                        ),
                        span,
                    },
                ];
                let body = make_expr(
                    ExprKind::Match {
                        value: Box::new(next_call),
                        arms,
                        origin: MatchOrigin::Explicit,
                    },
                    3,
                );
                let definition = Definition {
                    pure: false,
                    name: ident("__step".into()),
                    recursion: None,
                    parameters: vec![(ident("$self".into()), false)],
                    body,
                };
                let constraints = vec![ConstraintExpr {
                    name: ConstraintName::Class(ident("Iterator".into())),
                    ty: TypeExpr {
                        kind: TypeExprKind::Variable("a".into()),
                        span,
                    },
                    extra_args: vec![TypeExpr {
                        kind: TypeExprKind::Variable("$item".into()),
                        span,
                    }],
                }];
                let function = functions.len();
                functions.push((
                    "Iter".to_owned(),
                    instance_function(
                        signature,
                        None,
                        &BTreeMap::new(),
                        &definition,
                        format!("$instance.default.{function}.__step"),
                        constraints,
                        types,
                    )?,
                ));
                method.default = Some(function);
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
                .entry((instance.class, overlap_head(&instance.head)))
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
                    if class.builtin && class.name == "Iterator" {
                        return self.register_iterator_instance(
                            id,
                            module,
                            instance,
                            names,
                            types,
                            functions,
                            &mut heads,
                            &mut overlap_pairs,
                        );
                    }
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
                    validate_orphan_instance(
                        &class.name,
                        std::slice::from_ref(&ty),
                        types,
                        names,
                        module,
                        &instance.class,
                    )?;
                    let key = overlap_head(&ty);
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
                                    "unknown method '{}' for {}{}",
                                    definition.name.text,
                                    crate::package::without_instance(&class.name),
                                    crate::package::package_note(&class.name)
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
                                format!(
                                    "missing method '{}.{}'{}",
                                    crate::package::without_instance(&class.name),
                                    method.name,
                                    crate::package::package_note(&class.name)
                                ),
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
                        if is_derived {
                            // Only derived methods of `@newtype` declarations (whose Default /
                            // Arbitrary / Decode invariants are separately verified) may access
                            // `@newtype` representation and bypass general refinement checks.
                            if matches!(
                                ty,
                                Type::Record(rid, _)
                                    if types
                                        .records
                                        .get(rid)
                                        .is_some_and(|r| r.newtype.is_some())
                            ) {
                                self.derived_instance_methods.insert(function_id);
                            }
                        } else if definition.name.provenance == Provenance::User {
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
                    let lookup = head_constructor(&ty).filter(|_| !ty.contains_error());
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
    pub(in crate::check) fn dyn_instances(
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
    pub(in crate::check) fn register_index_instance(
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
            module,
            &instance.class,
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
    pub(in crate::check) fn register_index_borrow_mut_instance(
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

    /// C19: registers a 2-argument `Iterator<Self, Item>` instance (`next :: ref mut Self -> Maybe<Item>`).
    /// `Self` uniquely determines `Item`; overlapping `Self` heads and overrides of built-in `for`
    /// sources are rejected with `E1016`.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn register_iterator_instance(
        &mut self,
        class_id: usize,
        module: &str,
        instance: &InstanceDecl,
        names: &Names,
        types: &TypeContext<'_>,
        functions: &mut Vec<(String, FunctionDecl)>,
        heads: &mut BTreeMap<(usize, Option<HeadKey>), Vec<usize>>,
        overlap_pairs: &mut usize,
    ) -> Result<(), Diagnostic> {
        let class_name = "Iterator";
        let method_name = "next";
        let self_ty = resolve_type(&instance.ty, module, names)?;
        bounded_type(&self_ty, instance.ty.span)?;
        if instance.extra_args.len() != 1 {
            return Err(Diagnostic::of(
                DiagnosticKind::ExpectedSingleTypeArgument,
                "Iterator instances take two type arguments: Iterator<Self, Item>",
                instance.class.span,
            ));
        }
        let item_ty = resolve_type(&instance.extra_args[0], module, names)?;
        bounded_type(&item_ty, instance.extra_args[0].span)?;

        if matches!(
            self_ty,
            Type::Variable(_)
                | Type::Reference(..)
                | Type::Array(_)
                | Type::ArrayView(_)
                | Type::List(_)
                | Type::Vec(_)
                | Type::FixedArray(..)
                | Type::String
                | Type::Utf8String
        ) || Checker::is_any_builtin_type(&self_ty)
            || self_ty.sequence_element(types).is_some()
            || self_ty.channel_element(types).is_some()
        {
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
        if let Type::Union(union, _) = &item_ty
            && names.is_anonymous_union(*union)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AnonymousUnionInstance,
                format!(
                    "instances cannot be declared for the anonymous union {}; wrap it in a record, or declare a union with named cases",
                    item_ty.display_with(names)
                ),
                instance.extra_args[0].span,
            ));
        }

        let kinds = self.constraint_kinds(&instance.constraints, module, names)?;
        let mut determined = variables(&self_ty);
        self.extend_determined_variables(
            &mut determined,
            &instance.constraints,
            module,
            names,
            &kinds,
        )?;
        if variables(&item_ty).iter().any(|v| !determined.contains(v)) {
            return Err(Diagnostic::of(
                DiagnosticKind::InstanceContextVariable,
                "Iterator item type may only mention type variables determined by its iterator type",
                instance.extra_args[0].span,
            ));
        }
        let context = self.resolve_constraints(&instance.constraints, module, names)?;
        if context.iter().any(|constraint| {
            variables(&constraint.ty)
                .iter()
                .any(|variable| !determined.contains(variable))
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
            &[self_ty.clone(), item_ty.clone()],
            types,
            names,
            module,
            &instance.class,
        )?;

        let self_key = overlap_head(&self_ty);
        let candidates: Vec<usize> = if self_key.is_some() {
            [self_key, None]
                .iter()
                .filter_map(|key| self.iterator_heads.get(key))
                .flatten()
                .copied()
                .collect()
        } else {
            self.iterator_heads
                .values()
                .flat_map(|indices| indices.iter().copied())
                .collect()
        };
        for prev in candidates
            .into_iter()
            .map(|idx| &self.iterator_instances[idx])
        {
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
            let subs2: BTreeMap<String, Type> = determined
                .iter()
                .map(|v| (v.clone(), inf.fresh()))
                .collect();
            let s1 = substitute(&prev.self_ty, &subs1);
            let s2 = substitute(&self_ty, &subs2);
            if inf.unify(&s1, &s2, types, instance.class.span).is_ok() {
                return Err(overlapping_instance_diagnostic(
                    class_name,
                    std::slice::from_ref(&prev.self_ty),
                    prev.origin,
                    prev.span,
                    std::slice::from_ref(&self_ty),
                    current_origin,
                    instance.class.span,
                    types,
                ));
            }
        }

        let mut method_def = None;
        let mut step_def = None;
        for definition in &instance.methods {
            match definition.name.text.as_str() {
                "next" => {
                    if method_def.replace(definition).is_some() {
                        return Err(duplicate(&definition.name));
                    }
                }
                "__step" => {
                    if current_origin != ModuleOrigin::Std || module != "Iter" {
                        return Err(Diagnostic::of(
                            DiagnosticKind::PrivateStdPrimitive,
                            "Iterator.__step is private to the standard library",
                            definition.name.span,
                        ));
                    }
                    if step_def.replace(definition).is_some() {
                        return Err(duplicate(&definition.name));
                    }
                }
                _ => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InstanceUnknownMethod,
                        format!("unknown method '{}' for {class_name}", definition.name.text),
                        definition.name.span,
                    ));
                }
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
        let fn_decl = iterator_instance_function(
            &self_ty,
            &item_ty,
            definition,
            format!("$instance.{function_id}.{method_name}"),
            instance.constraints.clone(),
            ("Maybe", "Maybe"),
            names,
            types,
        )?;
        let maybe_item = names
            .std_type(
                "Maybe",
                "Maybe",
                vec![item_ty.clone()].into(),
                definition.name.span,
            )
            .expect("validated above");
        let sig_for_vars = Signature {
            parameters: vec![Type::Reference(Box::new(self_ty.clone()), true)],
            result: maybe_item,
        };
        let mut sig_vars = variables(&sig_for_vars.as_type());
        self.extend_determined_variables(
            &mut sig_vars,
            &instance.constraints,
            module,
            names,
            &kinds,
        )?;
        if definition.name.provenance == Provenance::User {
            self.user_written_methods.insert(function_id);
        }
        functions.push((module.into(), fn_decl));

        let mut methods = vec![(
            function_id,
            sig_vars.iter().cloned().map(Type::Variable).collect(),
        )];
        if let Some(sdef) = step_def {
            let step_function_id = functions.len();
            let decl = iterator_instance_function(
                &self_ty,
                &item_ty,
                sdef,
                format!("$instance.{step_function_id}.__step"),
                instance.constraints.clone(),
                ("Iter", "Step"),
                names,
                types,
            )?;
            if sdef.name.provenance == Provenance::User {
                self.user_written_methods.insert(step_function_id);
            }
            functions.push((module.to_owned(), decl));
            methods.push((
                step_function_id,
                sig_vars.iter().cloned().map(Type::Variable).collect(),
            ));
        } else if let Some(default_step_fn) = self.declarations[class_id].methods[1].default {
            // `variables()` sorts `BTreeSet` names, so `["$item", "a"]` maps `[item_ty, self_ty]`.
            methods.push((default_step_fn, vec![item_ty.clone(), self_ty.clone()]));
        }

        let iterator_index = self.iterator_instances.len();
        self.iterator_instances.push(IteratorInstanceTemplate {
            self_ty: self_ty.clone(),
            item_ty: item_ty.clone(),
            variables: sig_vars.clone(),
            constraints: context.clone(),
            span: instance.class.span,
            origin: current_origin,
        });
        self.iterator_heads
            .entry(self_key)
            .or_default()
            .push(iterator_index);
        let head = Type::Tuple(vec![self_ty, item_ty]);
        let key = overlap_head(&head);
        let lookup = head_constructor(&head).filter(|_| !head.contains_error());
        self.instances.push(InstanceTemplate {
            class: class_id,
            head,
            variables: sig_vars,
            constraints: context,
            methods,
            span: instance.class.span,
            origin: current_origin,
            derived: false,
        });
        heads
            .entry((class_id, key))
            .or_default()
            .push(self.instances.len() - 1);
        self.lookup
            .entry((class_id, lookup))
            .or_default()
            .push(self.instances.len() - 1);
        Ok(())
    }

    /// C19: resolves the concrete `Item` type of a closed `Iterator` type `it_ty`.
    pub(super) fn concrete_iterator_item(
        &self,
        it_ty: &Type,
        types: &TypeContext<'_>,
        depth: usize,
    ) -> Option<Type> {
        if depth >= 64 || is_unknown(it_ty) || !variables(it_ty).is_empty() {
            return None;
        }
        let iterator_class = self.names["Iterator"];
        for cand in &self.iterator_instances {
            let mut inf = Inference::quiet();
            let subs: BTreeMap<String, Type> = cand
                .variables
                .iter()
                .map(|v| (v.clone(), inf.fresh()))
                .collect();
            let cand_self = substitute(&cand.self_ty, &subs);
            if inf.unify(&cand_self, it_ty, types, cand.span).is_err() {
                continue;
            }
            for _ in 0..cand.constraints.len() {
                let mut progressed = false;
                for constraint in &cand.constraints {
                    if constraint.class != iterator_class {
                        continue;
                    }
                    let Type::Tuple(parts) = &constraint.ty else {
                        continue;
                    };
                    let [c_it, c_item] = parts.as_slice() else {
                        continue;
                    };
                    let sub_it = inf.resolve(&substitute(c_it, &subs));
                    let sub_item_target = inf.resolve(&substitute(c_item, &subs));
                    if !is_unknown(&sub_item_target) {
                        continue;
                    }
                    let sub_item = self.concrete_iterator_item(&sub_it, types, depth + 1)?;
                    inf.unify(&sub_item_target, &sub_item, types, cand.span)
                        .ok()?;
                    progressed = true;
                }
                if !progressed {
                    break;
                }
            }
            let item = inf.resolve(&substitute(&cand.item_ty, &subs));
            let mut has_infer = false;
            map_type(&item, &mut |part| {
                has_infer |= matches!(part, Type::Infer(_));
                part.clone()
            });
            return (!has_infer).then_some(item);
        }
        None
    }

    /// NC20 (D1, D4): registers a 2-argument `AddAssign<Target, Rhs>`..`RemAssign<Target, Rhs>`
    /// instance (`add_assign :: ref Rhs -> ref mut Target -> unit`).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::check) fn register_assign_instance(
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
            module,
            &instance.class,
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

    pub(in crate::check) fn is_named_non_builtin_type(ty: &Type, names: &Names) -> bool {
        match ty {
            Type::Record(..) | Type::Handle(..) => true,
            Type::Union(id, _) => !names.is_anonymous_union(*id),
            _ => false,
        }
    }

    pub(in crate::check) fn can_dispatch_oei(ty: &Type, names: &Names) -> bool {
        Self::is_named_non_builtin_type(ty, names) || ty.is_fixed_point() || ty.is_rational()
    }

    pub(in crate::check) fn insert_operator_template(
        &mut self,
        template: OperatorInstanceTemplate,
    ) {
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
    pub(in crate::check) fn check_operator_table_overlap(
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
    pub(in crate::check) fn register_operator_instance(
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
        validate_orphan_instance(&class_name, &header, types, names, module, &instance.class)?;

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

    pub(in crate::check) fn has_oei(&self, class_id: usize) -> bool {
        self.oei_classes.contains(&class_id)
    }

    pub(in crate::check) fn head_in_oei_lr(&self, class_id: usize, ty: &Type) -> bool {
        let Some(h) = head_constructor(ty) else {
            return false;
        };
        self.oei_lr_heads
            .get(&class_id)
            .is_some_and(|set| set.contains(&h))
    }

    pub(in crate::check) fn head_in_oei_lro(&self, class_id: usize, ty: &Type) -> bool {
        let Some(h) = head_constructor(ty) else {
            return false;
        };
        self.oei_lro_heads
            .get(&class_id)
            .is_some_and(|set| set.contains(&h))
    }

    pub(in crate::check) fn has_same_type_operator_head(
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

    pub(in crate::check) fn candidate_indices_for_operator(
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

    pub(in crate::check) fn format_operator_candidate(
        &self,
        cand: &OperatorInstanceTemplate,
        names: &Names,
    ) -> String {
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
    pub(in crate::check) fn operator_literal_hint(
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
    pub(in crate::check) fn resolve_operator(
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

    pub(in crate::check) fn matching_oei_headers_for_help(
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

    pub(in crate::check) fn has_index_instances(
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
    pub(in crate::check) fn has_element_tuple_key(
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
    pub(in crate::check) fn has_element_array_key(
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
    pub(in crate::check) fn has_exact_index_key(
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
    pub(in crate::check) fn min_sel_tuple_arity(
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
    pub(in crate::check) fn index_key_hint(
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
    pub(in crate::check) fn resolve_index(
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
    pub(in crate::check) fn resolve_index_borrow_mut(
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

    pub(in crate::check) fn assign_candidate_indices(
        &self,
        class_id: usize,
        target_ty: &Type,
    ) -> Vec<usize> {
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
    pub(in crate::check) fn assign_op_rhs_hint(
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
    pub(in crate::check) fn resolve_assign_op(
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

    pub(in crate::check) fn has_operator_for_assign_help(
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
        if binary_class(op) == "Bits" {
            return self.has_direct_candidate(arith_class, &t_res, types)
                && inference.unifies(&t_res, &r_res, types, |_| true);
        }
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
    pub(in crate::check) fn drop_heads(&self) -> impl Iterator<Item = &Type> {
        let drop = self.names["Drop"];
        self.instances
            .iter()
            .filter(move |instance| instance.class == drop)
            .map(|instance| &instance.head)
    }

    /// Whether `function_id` is the `Drop.drop` method of a `Drop` instance (B07, A42).
    pub(in crate::check) fn is_drop_function(&self, function_id: usize) -> bool {
        let drop = self.names["Drop"];
        self.instances
            .iter()
            .filter(|instance| instance.class == drop)
            .any(|instance| instance.methods.iter().any(|(id, _)| *id == function_id))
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

    pub(super) fn matching_instance(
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
    pub(in crate::check) fn instance_candidates(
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
    pub(super) fn unifying_instance(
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
            if instance.class == self.names["Iterator"] {
                for _ in 0..instance.constraints.len() {
                    let mut progressed = false;
                    for constraint in &instance.constraints {
                        if constraint.class != instance.class {
                            continue;
                        }
                        let Type::Tuple(parts) = &constraint.ty else {
                            continue;
                        };
                        let [c_it, c_item] = parts.as_slice() else {
                            continue;
                        };
                        let resolved_it = inference.resolve(&substitute(c_it, &substitutions));
                        let resolved_item = inference.resolve(&substitute(c_item, &substitutions));
                        if !is_unknown(&resolved_it)
                            && variables(&resolved_it).is_empty()
                            && is_unknown(&resolved_item)
                            && let Some(item) = self.concrete_iterator_item(&resolved_it, types, 0)
                        {
                            inference
                                .unify(&resolved_item, &item, types, instance.span)
                                .ok()?;
                            progressed = true;
                        }
                    }
                    if !progressed {
                        break;
                    }
                }
            }
            let substitutions: BTreeMap<String, Type> = substitutions
                .into_iter()
                .map(|(name, ty)| (name, inference.resolve(&ty)))
                .collect();
            let mut has_infer = false;
            for bound in substitutions.values() {
                map_type(bound, &mut |part| {
                    has_infer |= matches!(part, Type::Infer(_));
                    part.clone()
                });
            }
            (!has_infer).then_some(substitutions)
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

    pub(in crate::check) fn derived_error(
        &self,
        function: usize,
        mut error: Diagnostic,
    ) -> Diagnostic {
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
    pub(in crate::check) fn holds(&self, name: &str, ty: &Type, types: &TypeContext<'_>) -> bool {
        self.holds_class(self.names[name], ty, types)
    }

    /// Whether the class with id `class` has an instance for `ty`, a type without variables.
    pub(in crate::check) fn holds_class(
        &self,
        class: usize,
        ty: &Type,
        types: &TypeContext<'_>,
    ) -> bool {
        let constraint = Constraint {
            class,
            ty: ty.clone(),
            span: Span::default(),
        };
        self.normalize(&constraint, types)
            .is_ok_and(|residual| residual.is_empty())
    }

    pub(in crate::check) fn constraint_expressions(
        &self,
        constraints: &[Constraint],
        types: &TypeContext<'_>,
    ) -> Result<Vec<ConstraintExpr>, Diagnostic> {
        let mut expressions = Vec::new();
        for constraint in constraints {
            for required in self.normalize(constraint, types)? {
                let (ty, extra_args) = if self.declarations[required.class].name == "Iterator"
                    && let Type::Tuple(parts) = &required.ty
                    && let [it_ty, item_ty] = parts.as_slice()
                {
                    (
                        type_expression(it_ty, types, Span::default()),
                        vec![type_expression(item_ty, types, Span::default())],
                    )
                } else {
                    (
                        type_expression(&required.ty, types, Span::default()),
                        Vec::new(),
                    )
                };
                expressions.push(ConstraintExpr {
                    name: ConstraintName::Class(Ident {
                        text: key_path(&self.declarations[required.class].name),
                        span: Span::default(),
                        provenance: Provenance::Generated,
                    }),
                    ty,
                    extra_args,
                });
            }
        }
        Ok(expressions)
    }

    /// The function that implements `method` of `class` for the closed type `ty` (an instance's method, or the
    /// class's default when the instance does not define it), and its type arguments; `None` when `ty` is still open
    /// or no declared instance matches (a builtin instance, or a type parameter of a generic body).
    pub(in crate::check) fn resolved_method(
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

    /// GA35 / GA52: the function that specialization makes a call of `method` of `class` call when
    /// the receiver type `ty` still carries type variables (`Type::Variable`), provided no
    /// unsolved inference variable, error, higher-kinded application, partial type, or open const
    /// expression remains, the receiver head is not a bare type variable, no builtin class other
    /// than `Iterator` is involved, and a single declared instance both can unify under arbitrary
    /// instantiation of `ty`'s variables and rigidly subsumes `ty`.
    fn unique_generic_method(
        &self,
        class: usize,
        method: usize,
        ty: &Type,
        types: &TypeContext<'_>,
    ) -> Option<usize> {
        let mut rejected = false;
        map_type(ty, &mut |part| {
            rejected |= matches!(
                part,
                Type::Infer(_) | Type::Error | Type::Application(..) | Type::Partial(_)
            );
            part.clone()
        });
        if rejected || const_type_expr::is_open_const_expr(ty) {
            return None;
        }
        let class_name = self.declarations[class].name.as_str();
        let receiver_head = if class_name == "Iterator"
            && let Type::Tuple(parts) = ty
            && parts.len() == 2
        {
            &parts[0]
        } else {
            ty
        };
        if matches!(receiver_head, Type::Variable(_)) {
            return None;
        }
        // Builtin classes other than `Iterator` may have intrinsic, structural, or built-in
        // instances that are not listed in `self.instances`.
        if self.declarations[class].builtin && class_name != "Iterator" {
            return None;
        }
        let mut matched = None;
        for instance in self.instances.iter().filter(|inst| inst.class == class) {
            let mut inf = Inference::quiet();
            let mut ty_vars = BTreeMap::new();
            let freshened_head = map_type(receiver_head, &mut |part| match part {
                Type::Variable(name) => ty_vars
                    .entry(name.clone())
                    .or_insert_with(|| inf.fresh())
                    .clone(),
                _ => part.clone(),
            });
            let inst_subs: BTreeMap<String, Type> = instance
                .variables
                .iter()
                .map(|name| (name.clone(), inf.fresh()))
                .collect();
            let inst_head = if class_name == "Iterator"
                && let Type::Tuple(parts) = &instance.head
                && parts.len() == 2
            {
                substitute(&parts[0], &inst_subs)
            } else {
                substitute(&instance.head, &inst_subs)
            };
            if inf
                .unify(&inst_head, &freshened_head, types, instance.span)
                .is_ok()
            {
                if matched.is_some() {
                    return None;
                }
                matched = Some(instance);
            }
        }
        let instance = matched?;
        // Rigid subsumption: keep `ty`'s type variables rigid while instantiating only
        // `instance.variables`.
        let mut inf = Inference::quiet();
        let inst_subs: BTreeMap<String, Type> = instance
            .variables
            .iter()
            .map(|name| (name.clone(), inf.fresh()))
            .collect();
        let inst_head = substitute(&instance.head, &inst_subs);
        inf.unify(&inst_head, ty, types, instance.span)
            .ok()
            .and_then(|()| instance.methods.get(method).map(|(id, _)| *id))
    }

    pub(in crate::check) fn method_instances<'a>(
        &self,
        functions: impl IntoIterator<Item = &'a CheckedFunction>,
        types: &TypeContext<'_>,
    ) -> BTreeMap<(usize, usize), BTreeMap<Type, usize>> {
        let mut instances: BTreeMap<(usize, usize), BTreeMap<Type, usize>> = BTreeMap::new();
        for function in functions {
            let mut pending = vec![&function.body];
            while let Some(expression) = pending.pop() {
                if let TypedExprKind::Method(method) = &expression.kind {
                    let (class, index, ty) = method.as_ref();
                    if !instances
                        .get(&(*class, *index))
                        .is_some_and(|known| known.contains_key(ty))
                        && !borrowed_arithmetic_class(&self.declarations[*class].name)
                        && !ty.contains_error()
                    {
                        let resolved = if !ty.contains_unknown() {
                            self.resolved_method(*class, *index, ty, types)
                                .map(|(id, _)| id)
                        } else {
                            self.unique_generic_method(*class, *index, ty, types)
                        };
                        if let Some(id) = resolved {
                            instances
                                .entry((*class, *index))
                                .or_default()
                                .insert(ty.clone(), id);
                        }
                    }
                }
                expression
                    .try_for_each_child(&mut |child| {
                        pending.push(child);
                        Ok(())
                    })
                    .expect("collecting method calls cannot fail");
            }
        }
        instances
    }

    pub(in crate::check) fn normalize(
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
    pub(super) fn reduce(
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
    pub(super) fn settle(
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

    pub(in crate::check) fn marker_class(&self, class: usize) -> Option<MarkerClass> {
        let decl = &self.declarations[class];
        if !decl.builtin {
            return None;
        }
        match decl.name.as_str() {
            "Copy" => Some(MarkerClass::Copy),
            "Send" => Some(MarkerClass::Send),
            "Sync" => Some(MarkerClass::Sync),
            _ => None,
        }
    }

    pub(in crate::check) fn entails(
        &self,
        context: &[Constraint],
        required: &Constraint,
        types: &TypeContext<'_>,
    ) -> Result<bool, Diagnostic> {
        let target_marker = self.marker_class(required.class);
        let mut assumptions = Vec::new();
        for constraint in context {
            for available in self.normalize(constraint, types)? {
                if available.class == required.class && available.ty == required.ty {
                    return Ok(true);
                }
                if target_marker.is_some()
                    && let Some(marker) = self.marker_class(available.class)
                {
                    assumptions.push((marker, available.ty));
                }
            }
        }
        if let Some(marker) = target_marker
            && !assumptions.is_empty()
        {
            let assumed = |class: MarkerClass, ty: &Type| {
                assumptions.iter().any(|(c, t)| *c == class && t == ty)
            };
            let ok = match marker {
                MarkerClass::Copy => required.ty.is_copy_assuming(types, &assumed),
                MarkerClass::Send => required.ty.can_send_assuming(types, &assumed),
                MarkerClass::Sync => required.ty.can_sync_assuming(types, &assumed),
            };
            return Ok(ok);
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

    pub(in crate::check) fn call_method<'a>(
        &self,
        expression: &'a TypedExpr,
    ) -> Option<(usize, usize, &'a Type)> {
        Some(match &expression.kind {
            TypedExprKind::Method(m) => (m.0, m.1, &m.2),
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

    pub(in crate::check) fn recursion_targets(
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
            if self.declarations[class].name == "Iterator"
                && let (Type::Tuple(head_parts), Type::Tuple(ty_parts)) = (&instance.head, ty)
                && let ([head_self, _], [ty_self, _]) = (head_parts.as_slice(), ty_parts.as_slice())
            {
                if head_self == ty_self {
                    return false;
                }
                let mut contains = false;
                map_type(head_self, &mut |part| {
                    contains |= part == ty_self;
                    part.clone()
                });
                return contains;
            }
            let mut contains = false;
            map_type(&instance.head, &mut |part| {
                contains |= part == ty;
                part.clone()
            });
            contains
        });
        if !variables(ty).is_empty() && !descending {
            let only_default_step = self.declarations[class].name == "Iterator"
                && method == 0
                && self.declarations[class].methods[1].default == Some(caller);
            targets.extend(
                self.instances
                    .iter()
                    .filter(|instance| instance.class == class)
                    .filter(|instance| {
                        !only_default_step
                            || instance
                                .methods
                                .get(1)
                                .is_some_and(|(fn_id, _)| *fn_id == caller)
                    })
                    .map(|instance| instance.methods[method].0),
            );
        }
        targets.into_iter().collect()
    }

    pub(in crate::check) fn has_open_recursion_target(
        &self,
        expression: &TypedExpr,
        types: &TypeContext<'_>,
    ) -> bool {
        let Some((class, method, ty)) = self.call_method(expression) else {
            return false;
        };
        self.resolved_method(class, method, ty, types).is_none() && !variables(ty).is_empty()
    }

    /// Whether the instance of `class` for `ty` is the built-in one that the instances of the parts
    /// of `ty` make: the elements of an array, a list or a tuple, the members of an anonymous union
    /// (A26). `structural_elements` gives those parts.
    pub(in crate::check) fn structural(&self, class: usize, ty: &Type) -> bool {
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
    pub(in crate::check) fn anonymous_union(&self, ty: &Type) -> bool {
        matches!(ty, Type::Union(id, _) if self.anonymous.contains(id))
    }

    /// The kinds of JSON values that the `Decode` instance of `member`, a member of an anonymous
    /// union, reads (A26, D7). The head of the type decides, so type arguments do not change the
    /// answer: the types that std gives an instance of one shape, and a record whose instance is
    /// derived, which reads an object. Any other type with an instance could read several kinds.
    pub(in crate::check) fn decode_kinds(
        &self,
        member: &Type,
        types: &TypeContext<'_>,
    ) -> anonymous_union::JsonKinds {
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
    pub(in crate::check) fn decode_members(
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

    pub(in crate::check) fn intrinsic(
        &self,
        class: usize,
        ty: &Type,
        types: &TypeContext<'_>,
    ) -> bool {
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
                "SimdNumeric128" => vector.width == 128 && vector.kind != SimdKind::Mask,
                "SimdInt" => matches!(vector.kind, SimdKind::Signed | SimdKind::Unsigned),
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

    pub(in crate::check) fn validate(
        &self,
        constraint: &Constraint,
        types: &TypeContext<'_>,
    ) -> Result<(), Diagnostic> {
        self.normalize(constraint, types).map(|_| ())
    }

    /// GC42: validates `class<ty>` at `span` when `class`'s superclasses or the matched
    /// instance chain contain `Capture`, which `normalize` discards on type variables.
    pub(in crate::check) fn validate_if_capture_required(
        &self,
        class: usize,
        ty: &Type,
        span: Span,
        types: &TypeContext<'_>,
    ) -> Result<(), Diagnostic> {
        if !self.mentions_capture(class, ty, types) {
            return Ok(());
        }
        self.validate(
            &Constraint {
                class,
                ty: ty.clone(),
                span,
            },
            types,
        )
    }

    fn mentions_capture(&self, class: usize, ty: &Type, types: &TypeContext<'_>) -> bool {
        let Some(&capture) = self.names.get("Capture") else {
            return false;
        };
        if class == capture {
            return true;
        }
        if self.declarations[class].superclasses.is_empty()
            && !self.structural(class, ty)
            && self
                .matching_instance(class, ty, types)
                .is_none_or(|(instance, _)| instance.constraints.is_empty())
        {
            return false;
        }
        let mut pending = vec![(class, ty.clone(), 0usize)];
        let mut seen = BTreeSet::new();
        while let Some((current, current_ty, depth)) = pending.pop() {
            if current == capture {
                return true;
            }
            if depth >= 64 || seen.len() >= MAX_CONSTRAINTS {
                return true;
            }
            if !seen.insert((current, current_ty.clone())) {
                continue;
            }
            let decl = &self.declarations[current];
            let substitutions = BTreeMap::from([(decl.variable.clone(), current_ty.clone())]);
            for superclass in &decl.superclasses {
                pending.push((
                    superclass.class,
                    substitute(&superclass.ty, &substitutions),
                    depth + 1,
                ));
            }
            if self.structural(current, &current_ty) {
                for element in structural_elements(&current_ty) {
                    pending.push((current, element.clone(), depth + 1));
                }
                continue;
            }
            if let Some((instance, inst_subs)) = self.matching_instance(current, &current_ty, types)
            {
                for obligation in &instance.constraints {
                    pending.push((
                        obligation.class,
                        substitute(&obligation.ty, &inst_subs),
                        depth + 1,
                    ));
                }
            }
        }
        false
    }

    /// A40: whether `ty` (typically `ref T` with a known referent head) has any direct built-in,
    /// structural, or declared `instance` candidate for `class` without stripping its outer reference.
    pub(in crate::check) fn has_direct_candidate(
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

    pub(in crate::check) fn validate_instance(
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
                        "cannot capture {} in a reusable function; an ObjC.Block owns a heap Block reference released on drop, and a copy of the function value would release it twice; pass it as an argument, copy it with ObjC.dup_block, or move it into an Owned.function or tzroutine body",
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
            if self.declarations[constraint.class].name == "Iterator"
                && let Type::Tuple(parts) = &constraint.ty
                && let [it_ty, item_ty] = parts.as_slice()
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::NoInstance,
                    format!(
                        "no instance for Iterator<{}, {}>",
                        it_ty.display(types),
                        item_ty.display(types)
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

    pub(super) fn operation(&self, operation: Operation) -> (usize, usize) {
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
