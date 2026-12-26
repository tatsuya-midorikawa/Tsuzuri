use super::*;
use rustc_apfloat::ieee::{Double, Half, Quad, Single};
use rustc_apfloat::{Float, FloatConvert};
use std::rc::Rc;

#[path = "const_machine.rs"]
mod machine;
#[path = "const_rules.rs"]
mod rules;
#[path = "const_static.rs"]
mod statics;
pub(super) use statics::{
    MAX_STATIC_BYTES, intern_zstring, intern_zutf8string, total_static_bytes,
};

use machine::{Machine, Value};
pub(super) use rules::{check_signature, value_type};

pub(super) fn failure(kind: DiagnosticKind, span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic::of(kind, message, span)
}

fn limit(span: Span) -> Diagnostic {
    failure(
        DiagnosticKind::ConstLimitExceeded,
        span,
        "const evaluation exceeds the compiler limit; split or simplify the constants",
    )
}

/// The name that a call's callee spells: the function itself, or the member of a module path.
fn callee_name(callee: &Expr) -> Option<&str> {
    match &callee.kind {
        ExprKind::Name(name) | ExprKind::QualifiedFunction(name) => {
            Some(name.text.rsplit(['.', ':']).next().unwrap_or(&name.text))
        }
        ExprKind::Field(_, name) => Some(&name.text),
        _ => None,
    }
}

fn is_fnptr_of(callee: &Expr) -> bool {
    match &callee.kind {
        ExprKind::Field(base, name) if name.text == "of" => {
            matches!(
                &base.kind,
                ExprKind::Name(ident) if matches!(ident.text.as_str(), "FnPtr" | "std::FnPtr")
            )
        }
        ExprKind::Name(name) | ExprKind::QualifiedFunction(name) => {
            matches!(name.text.as_str(), "FnPtr.of" | "std::FnPtr.of")
        }
        _ => false,
    }
}

fn qualified_const_callee(callee: &Expr) -> Option<&'static str> {
    let match_mod_member = |module: &str, member: &str| -> Option<&'static str> {
        let module = module.strip_prefix("std::").unwrap_or(module);
        match (module, member) {
            ("FixedArray", "init") => Some("FixedArray.init"),
            ("Bool", "likely") => Some("Bool.likely"),
            ("Bool", "unlikely") => Some("Bool.unlikely"),
            ("String", "len" | "length" | "char_count") => Some("String.len"),
            ("String", "slice") => Some("String.slice"),
            ("String", "sub") => Some("String.sub"),
            ("String", "decode_at") => Some("String.decode_at"),
            ("String", "chars") => Some("String.chars"),
            ("String", "to_u16" | "to_code_units") => Some("String.to_u16"),
            ("String", "of_u16" | "from_code_units") => Some("String.of_u16"),
            ("String", "compare") => Some("String.compare"),
            ("String", "from_utf8") => Some("String.from_utf8"),
            ("String", "from_utf8_lossy") => Some("String.from_utf8_lossy"),
            ("String", "is_well_formed") => Some("String.is_well_formed"),
            ("String", "to_well_formed") => Some("String.to_well_formed"),
            ("Utf8String", "len" | "length") => Some("Utf8String.len"),
            ("Utf8String", "slice") => Some("Utf8String.slice"),
            ("Utf8String", "sub") => Some("Utf8String.sub"),
            ("Utf8String", "count_chars" | "char_count") => Some("Utf8String.count_chars"),
            ("Utf8String", "chars") => Some("Utf8String.chars"),
            ("Utf8String", "to_bytes") => Some("Utf8String.to_bytes"),
            ("Utf8String", "from_bytes") => Some("Utf8String.from_bytes"),
            ("Utf8String", "as_bytes") => Some("Utf8String.as_bytes"),
            ("Utf8String", "is_valid") => Some("Utf8String.is_valid"),
            ("Utf8String", "valid_up_to") => Some("Utf8String.valid_up_to"),
            ("Utf8String", "from_slice") => Some("Utf8String.from_slice"),
            ("Utf8String", "from_slice_lossy") => Some("Utf8String.from_slice_lossy"),
            ("Utf8String", "decode_at") => Some("Utf8String.decode_at"),
            ("Utf8String", "compare") => Some("Utf8String.compare"),
            ("Utf8String", "of_str" | "from_string") => Some("Utf8String.of_str"),
            ("Utf8String", "clone") => Some("Utf8String.clone"),
            ("Char", "to_u16") => Some("Char.to_u16"),
            ("Char", "of_u16") => Some("Char.of_u16"),
            ("Utf8Char", "to_u32") => Some("Utf8Char.to_u32"),
            ("Utf8Char", "of_u32") => Some("Utf8Char.of_u32"),
            ("Utf8Char", "of_u32_unchecked") => Some("Utf8Char.of_u32_unchecked"),
            ("Unicode", "property_ranges") => Some("Unicode.property_ranges"),
            ("Int", member) => Builtin::ALL
                .iter()
                .copied()
                .find(|builtin| {
                    rules::is_const_builtin(*builtin)
                        && builtin.name().strip_prefix("Int.") == Some(member)
                })
                .map(Builtin::name),
            _ => None,
        }
    };
    match &callee.kind {
        ExprKind::Name(ident) | ExprKind::QualifiedFunction(ident) => {
            let text = ident.text.strip_prefix("std::").unwrap_or(&ident.text);
            if text == "not" {
                return Some("not");
            }
            if matches!(text, "strdup" | "clone_string") {
                return Some("strdup");
            }
            let (module, member) = text.split_once('.')?;
            match_mod_member(module, member)
        }
        ExprKind::Field(base, member) => match &base.kind {
            ExprKind::Name(ident) => match_mod_member(&ident.text, &member.text),
            _ => None,
        },
        _ => None,
    }
}

fn syntactic_borrow_arg(name: &str, index: usize, total: usize) -> bool {
    matches!(
        (name, total, index),
        (
            "String.len"
                | "String.chars"
                | "String.from_utf8"
                | "String.from_utf8_lossy"
                | "String.is_well_formed"
                | "String.to_well_formed"
                | "strdup"
                | "Utf8String.len"
                | "Utf8String.count_chars"
                | "Utf8String.chars"
                | "Utf8String.as_bytes"
                | "Utf8String.is_valid"
                | "Utf8String.valid_up_to"
                | "Utf8String.from_slice"
                | "Utf8String.from_slice_lossy"
                | "Utf8String.of_str"
                | "Utf8String.clone"
                | "Unicode.property_ranges",
            1,
            0,
        ) | ("String.decode_at" | "Utf8String.decode_at", 2, 1)
            | ("String.compare" | "Utf8String.compare", 2, 0 | 1)
            | (
                "String.slice" | "String.sub" | "Utf8String.slice" | "Utf8String.sub",
                3,
                2,
            )
    )
}

fn is_allowed_const_callee(callee: &Expr, const_names: &BTreeSet<String>) -> bool {
    let newtype_const_member = matches!(
        &callee.kind,
        ExprKind::Field(_, member)
            if matches!(member.text.as_str(), "make" | "try_make" | "get")
    );
    !is_fnptr_of(callee)
        && (callee_name(callee).is_some_and(|name| const_names.contains(name))
            || newtype_const_member
            || qualified_const_callee(callee).is_some())
}

fn validate_fixed_init_arg(arg: &Expr, const_names: &BTreeSet<String>) -> Result<(), Diagnostic> {
    match &arg.kind {
        ExprKind::Lambda(params, _) if params.len() == 1 => Ok(()),
        _ if is_allowed_const_callee(arg, const_names) => Ok(()),
        _ => validate(arg, const_names),
    }
}

fn validate_bound(bound: &Expr, const_names: &BTreeSet<String>) -> Result<(), Diagnostic> {
    validate(bound, const_names)
}

fn validate_text_arg(arg: &Expr, const_names: &BTreeSet<String>) -> Result<(), Diagnostic> {
    match &arg.kind {
        ExprKind::Borrow(inner, false, _) => validate(inner, const_names),
        _ => validate(arg, const_names),
    }
}

/// Checks the initializer of a constant as written: a call is allowed when it names a `const def`
/// or an allowed pure builtin; whether the name resolves to one is decided after type checking.
pub(super) fn validate(
    expression: &Expr,
    const_names: &BTreeSet<String>,
) -> Result<(), Diagnostic> {
    use ExprKind as Expr;
    if is_fnptr_of(expression) {
        return Err(failure(
            DiagnosticKind::ConstFnptr,
            expression.span,
            "FnPtr values cannot be used in const declarations; bind the function pointer with let at run time",
        ));
    }
    match &expression.kind {
        Expr::Integer(..)
        | Expr::WideInteger(_)
        | Expr::Float(..)
        | Expr::String(_)
        | Expr::ByteString(_)
        | Expr::Char(_)
        | Expr::Utf8Char(_)
        | Expr::Bool(_)
        | Expr::Unit
        | Expr::Name(_)
        // A typed hole reaches the checker, which reports it with the constant's type (G25).
        | Expr::Hole(_) => Ok(()),
        Expr::Unary(_, value)
        | Expr::Cast(value, _)
        | Expr::Field(value, _)
        | Expr::Dereference(value, _) => validate(value, const_names),
        Expr::Borrow(value, false, _) if matches!(value.kind, Expr::Slice { .. }) => {
            validate(value, const_names)
        }
        Expr::Index(value, index) | Expr::PostfixAt(index, value) => {
            validate(value, const_names)?;
            validate_bound(index, const_names)
        }
        Expr::Slice {
            value,
            range,
            mutable: Some(false) | None,
        } if range.step.is_none() => {
            validate(value, const_names)?;
            if let Some(start) = &range.start {
                validate_bound(start, const_names)?;
            }
            if let Some(end) = &range.end {
                validate_bound(end, const_names)?;
            }
            Ok(())
        }
        Expr::Binary(BinaryOp::Pipe, left, right) => {
            if is_fnptr_of(right) || matches!(&right.kind, Expr::Call(c, _) if is_fnptr_of(c)) {
                return Err(failure(
                    DiagnosticKind::ConstFnptr,
                    expression.span,
                    "FnPtr values cannot be used in const declarations; bind the function pointer with let at run time",
                ));
            }
            if qualified_const_callee(right) == Some("FixedArray.init") {
                return validate_fixed_init_arg(left, const_names);
            }
            match &right.kind {
                Expr::Call(callee, arguments) if is_allowed_const_callee(callee, const_names) => {
                    let total = arguments.len() + 1;
                    let qname = qualified_const_callee(callee);
                    if qname.is_some_and(|name| syntactic_borrow_arg(name, arguments.len(), total))
                    {
                        validate_text_arg(left, const_names)?;
                    } else {
                        validate(left, const_names)?;
                    }
                    arguments.iter().enumerate().try_for_each(|(i, argument)| {
                        if qname.is_some_and(|name| syntactic_borrow_arg(name, i, total)) {
                            validate_text_arg(argument, const_names)
                        } else {
                            validate(argument, const_names)
                        }
                    })
                }
                _ if is_allowed_const_callee(right, const_names) => {
                    if qualified_const_callee(right)
                        .is_some_and(|name| syntactic_borrow_arg(name, 0, 1))
                    {
                        validate_text_arg(left, const_names)
                    } else {
                        validate(left, const_names)
                    }
                }
                _ => Err(failure(
                    DiagnosticKind::ConstExpressionNotAllowed,
                    expression.span,
                    "this expression is not allowed in a phase-1 const; precompute it or use a runtime let",
                )),
            }
        }
        Expr::Binary(_, left, right) => {
            validate(left, const_names)?;
            validate(right, const_names)
        }
        Expr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            validate(condition, const_names)?;
            validate(then_branch, const_names)?;
            validate(else_branch, const_names)
        }
        Expr::Array(values) | Expr::Tuple(values) => values
            .iter()
            .try_for_each(|value| validate(value, const_names)),
        Expr::Record { fields, .. } => fields
            .iter()
            .try_for_each(|field| validate(&field.value, const_names)),
        Expr::Block { bindings, result } if bindings.is_empty() => validate(result, const_names),
        Expr::Call(callee, _) if is_fnptr_of(callee) => Err(failure(
            DiagnosticKind::ConstFnptr,
            expression.span,
            "FnPtr values cannot be used in const declarations; bind the function pointer with let at run time",
        )),
        Expr::Call(callee, arguments)
            if qualified_const_callee(callee) == Some("FixedArray.init") =>
        {
            if arguments.len() == 1 {
                validate_fixed_init_arg(&arguments[0], const_names)
            } else {
                arguments
                    .iter()
                    .try_for_each(|argument| validate(argument, const_names))
            }
        }
        Expr::Call(callee, arguments) if is_allowed_const_callee(callee, const_names) => {
            let qname = qualified_const_callee(callee);
            let total = arguments.len();
            arguments.iter().enumerate().try_for_each(|(i, argument)| {
                if qname.is_some_and(|name| syntactic_borrow_arg(name, i, total)) {
                    validate_text_arg(argument, const_names)
                } else {
                    validate(argument, const_names)
                }
            })
        }
        _ => Err(failure(
            DiagnosticKind::ConstExpressionNotAllowed,
            expression.span,
            "this expression is not allowed in a phase-1 const; precompute it or use a runtime let",
        )),
    }
}

/// What the body of a function names, in the order a walk of it meets the names: a constant, with
/// the span of its use, or a `const def`.
#[derive(Clone, Copy)]
enum Named {
    Constant(usize, Span),
    ConstDef(usize),
}

/// The names in the body of `function`, not following the `const def`s it names: a constant that
/// the body calls is not walked into (its own initializer is a node of the dependency graph), and a
/// `const def` is a name of the body, expanded where it is first met by [`ConstDefWalk`].
fn named_in(
    functions: &[CheckedFunction],
    constants: &BTreeSet<usize>,
    const_functions: &BTreeSet<usize>,
    function: usize,
) -> Vec<Named> {
    let mut names = Vec::new();
    let mut expressions = vec![&functions[function].body];
    while let Some(expression) = expressions.pop() {
        if let Some(dependency) = constant_id(expression).filter(|id| constants.contains(id)) {
            names.push(Named::Constant(dependency, expression.span));
            continue;
        }
        if let TypedExprKind::Function(FunctionRef::User(callee)) = expression.kind
            && const_functions.contains(&callee)
        {
            names.push(Named::ConstDef(callee));
        }
        expression
            .try_for_each_child(&mut |child| {
                expressions.push(child);
                Ok(())
            })
            .expect("collecting dependencies cannot fail");
    }
    names
}

/// The names that the initializer of one constant reaches, directly and through the `const def`s
/// it names, with each `const def` expanded once, where it is first met: the order in which a walk
/// of the initializer that goes into each `const def` as it meets it would find them. The names of
/// one function are walked once, however many constants reach it, and the walk keeps no Rust stack
/// of its own depth.
struct ConstDefWalk<'a> {
    functions: &'a [CheckedFunction],
    constants: &'a BTreeSet<usize>,
    const_functions: &'a BTreeSet<usize>,
    names: BTreeMap<usize, Rc<Vec<Named>>>,
}

impl<'a> ConstDefWalk<'a> {
    fn new(
        functions: &'a [CheckedFunction],
        constants: &'a BTreeSet<usize>,
        const_functions: &'a BTreeSet<usize>,
    ) -> Self {
        Self {
            functions,
            constants,
            const_functions,
            names: BTreeMap::new(),
        }
    }

    fn names_of(&mut self, function: usize) -> Rc<Vec<Named>> {
        if let Some(names) = self.names.get(&function) {
            return Rc::clone(names);
        }
        let names = Rc::new(named_in(
            self.functions,
            self.constants,
            self.const_functions,
            function,
        ));
        self.names.insert(function, Rc::clone(&names));
        names
    }

    /// Calls `visit` with each name that the body of `root` reaches, in order; `visit` gets the
    /// `const def` that was expanded to find a name too, so that it can see the edge.
    fn walk(&mut self, root: usize, mut visit: impl FnMut(Named)) {
        let mut scanned = BTreeSet::new();
        let mut frames = vec![(self.names_of(root), 0)];
        while let Some((names, index)) = frames.pop() {
            let Some(&named) = names.get(index) else {
                continue;
            };
            frames.push((names, index + 1));
            match named {
                Named::Constant(..) => visit(named),
                Named::ConstDef(callee) => {
                    if scanned.insert(callee) {
                        visit(named);
                        frames.push((self.names_of(callee), 0));
                    }
                }
            }
        }
    }
}

/// The `const def`s that each constant's initializer reaches, directly or through other `const
/// def`s, as (constant, `const def`) pairs. `fold` replaces the initializers by their values, so
/// the unused-private-function warning takes these edges from here.
pub(super) fn const_def_uses(
    functions: &[CheckedFunction],
    constants: &BTreeSet<usize>,
    const_functions: &BTreeSet<usize>,
) -> Vec<(usize, usize)> {
    let mut uses = Vec::new();
    let mut walk = ConstDefWalk::new(functions, constants, const_functions);
    for &constant in constants {
        walk.walk(constant, |named| {
            if let Named::ConstDef(callee) = named {
                uses.push((constant, callee));
            }
        });
    }
    uses
}

/// Evaluates every constant, calls of `const def`s included (D11), and expands the references to
/// them with their values. The bodies of the `const def`s are checked first, so that one that no
/// constant calls is judged too. A constant of plain data that a use reads in place or borrows is
/// not expanded there; the use names its static data, which the result holds (D11 Phase 2).
pub(super) struct SavedConstants {
    values: BTreeMap<usize, Value>,
    eligible: BTreeSet<usize>,
    large_byval: BTreeSet<usize>,
}

pub(super) fn fold_saving(
    functions: &mut [CheckedFunction],
    constants: &BTreeSet<usize>,
    const_functions: &BTreeSet<usize>,
    types: &TypeContext<'_>,
    save: Option<&mut Option<SavedConstants>>,
    mut inlined_const_bodies: Option<&mut BTreeMap<usize, TypedExpr>>,
) -> Result<BTreeMap<usize, StaticData>, Diagnostic> {
    for &id in const_functions {
        rules::validate_function(id, functions, constants, const_functions, types)?;
    }
    let mut constants_with_lambdas = Vec::new();
    for &id in constants {
        if !rules::value_type(&functions[id].signature.result, types) {
            return Err(failure(
                DiagnosticKind::ConstUnbuildableType,
                functions[id].span,
                format!(
                    "a const declaration must have a plain value type; '{}' cannot be a const value (freeze Vec with Vec.to_array)",
                    functions[id].signature.result.display(types)
                ),
            ));
        }
        let mut has_lambda = false;
        let mut stack = vec![&functions[id].body];
        while let Some(node) = stack.pop() {
            match &node.kind {
                TypedExprKind::Lambda(lam) => {
                    has_lambda = true;
                    rules::validate_expr(&lam.body, functions, constants, const_functions, types)?;
                }
                TypedExprKind::Function(FunctionRef::User(callee)) => {
                    if !constants.contains(callee)
                        && !const_functions.contains(callee)
                        && rules::const_std_op(&functions[*callee]).is_none()
                    {
                        return Err(rules::not_const_def(node.span, &functions[*callee].name));
                    }
                }
                TypedExprKind::GenericFunction(callee, _) => {
                    return Err(rules::not_const_def(node.span, &functions[*callee].name));
                }
                TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                    if !rules::is_const_builtin(instance.builtin) {
                        return Err(rules::not_const_def(node.span, instance.builtin.name()));
                    }
                }
                _ => {
                    node.try_for_each_child(&mut |child| {
                        stack.push(child);
                        Ok(())
                    })?;
                }
            }
        }
        if has_lambda {
            constants_with_lambdas.push(id);
        }
    }
    if !constants_with_lambdas.is_empty() {
        check_constant_lambdas_ownership(&constants_with_lambdas, functions, types)?;
    }
    let mut evaluator = Evaluator {
        functions,
        constants,
        const_functions,
        types: *types,
        walk: ConstDefWalk::new(functions, constants, const_functions),
        values: BTreeMap::new(),
        active: BTreeSet::new(),
        references: 0,
        remaining: 1 << 20,
    };
    evaluator.run()?;
    let values = evaluator.values;
    let eligible: BTreeSet<usize> = constants
        .iter()
        .copied()
        .filter(|&id| statics::eligible(&functions[id].signature.result, types))
        .collect();
    let large_byval: BTreeSet<usize> = eligible
        .iter()
        .copied()
        .filter(|&id| {
            let ty = &functions[id].signature.result;
            !ty.needs_drop(types) && statics::value_bytes(ty, types) > 32
        })
        .collect();
    let mut used = BTreeSet::new();
    for (id, function) in functions.iter_mut().enumerate() {
        let mut remaining = 1 << 20;
        if constants.contains(&id) {
            inline(&mut function.body, &values, &mut remaining, 0)?;
            if let Some(out_map) = inlined_const_bodies.as_deref_mut() {
                out_map.insert(id, function.body.clone());
            }
            function.body = values[&id].expr.clone();
            function.visibility = Visibility::Private;
        } else {
            statics::mark_uses(&mut function.body, &eligible, &large_byval, &mut used);
            inline(&mut function.body, &values, &mut remaining, 0)?;
            resolve_simd_alignr(&mut function.body)?;
        }
    }
    let out = statics::collect(&used, &values, types)
        .map_err(|id| statics::too_big(functions[id].span))?;
    // PB20: the static data of the constants that the bodies of the whole program read in place.
    crate::package_summary::note(
        crate::package_summary::Counter::StaticBytes,
        statics::total_static_bytes(&out, types),
    );
    if let Some(slot) = save {
        *slot = Some(SavedConstants {
            values,
            eligible,
            large_byval,
        });
    }
    Ok(out)
}

fn check_constant_lambdas_ownership(
    roots: &[usize],
    functions: &[CheckedFunction],
    types: &TypeContext<'_>,
) -> Result<(), Diagnostic> {
    let mut needed = BTreeSet::new();
    let mut work: Vec<usize> = roots.to_vec();
    while let Some(fn_id) = work.pop() {
        if !needed.insert(fn_id) {
            continue;
        }
        let mut stack = vec![&functions[fn_id].body];
        while let Some(expr) = stack.pop() {
            if let TypedExprKind::Function(FunctionRef::User(callee)) = expr.kind
                && !needed.contains(&callee)
            {
                work.push(callee);
            }
            expr.try_for_each_child(&mut |child| {
                stack.push(child);
                Ok(())
            })
            .expect("infallible child scan");
        }
    }
    let remap: BTreeMap<usize, usize> = needed
        .iter()
        .copied()
        .enumerate()
        .map(|(new_id, old_id)| (old_id, new_id))
        .collect();
    fn remap_expr(expr: &mut TypedExpr, remap: &BTreeMap<usize, usize>) {
        if let TypedExprKind::Function(FunctionRef::User(callee)) = &mut expr.kind {
            *callee = remap[callee];
        }
        expr.try_for_each_child_mut(&mut |child| {
            remap_expr(child, remap);
            Ok(())
        })
        .expect("infallible child scan");
    }
    let mut subset_functions: Vec<CheckedFunction> = needed
        .iter()
        .map(|&old_id| functions[old_id].clone())
        .collect();
    for function in &mut subset_functions {
        remap_expr(&mut function.body, &remap);
    }
    let shell = CheckedModule {
        records: types.records.to_vec(),
        unions: types.unions.to_vec(),
        functions: subset_functions,
        entry: None,
        tests: Vec::new(),
        benches: Vec::new(),
        warnings: Vec::new(),
        user_drops: BTreeMap::new(),
        bench_drops: BTreeSet::new(),
        vtables: BTreeMap::new(),
        dyn_layouts: BTreeMap::new(),
        uses_dyn: false,
        thread_bound: false,
        main_bound: false,
        gpu: Default::default(),
        statics: BTreeMap::new(),
        effects: None,
        noncanonical: Vec::new(),
        unchecked_unwraps: Vec::new(),
        generic_declarations: Vec::new(),
        extern_abis: BTreeMap::new(),
        link_libraries: BTreeMap::new(),
        link_frameworks: BTreeMap::new(),
        weak_symbols: BTreeSet::new(),
        compound_assigns: Default::default(),
        method_instances: BTreeMap::new(),
        objc: Default::default(),
        com: Default::default(),
        generic_recursive_children: std::sync::OnceLock::new(),
        refinement_entries: BTreeMap::new(),
    };
    crate::ownership::check(&shell)
}

/// Folds constant references inside one non-constant `function` using `saved`. Returns `None` if
/// the edited body borrows a plain constant whose static data was not already in `existing_statics`.
pub(super) fn fold_single_in_place(
    function: &mut CheckedFunction,
    saved: &SavedConstants,
    existing_statics: &BTreeMap<usize, StaticData>,
) -> Option<()> {
    let mut used = BTreeSet::new();
    statics::mark_uses(
        &mut function.body,
        &saved.eligible,
        &saved.large_byval,
        &mut used,
    );
    if used.iter().any(|id| !existing_statics.contains_key(id)) {
        return None;
    }
    let mut remaining = 1 << 20;
    inline(&mut function.body, &saved.values, &mut remaining, 0).ok()?;
    resolve_simd_alignr(&mut function.body).ok()
}

fn eval_const_scalar(expr: &TypedExpr) -> Result<Option<TypedExpr>, Diagnostic> {
    let kind = match &expr.kind {
        TypedExprKind::Int(_)
        | TypedExprKind::Bool(_)
        | TypedExprKind::Float(_)
        | TypedExprKind::Rational(_)
        | TypedExprKind::Unit => expr.kind.clone(),
        TypedExprKind::GenericInteger(mag, negative) => {
            let Type::Integer(bits, _) = expr.ty else {
                return Ok(None);
            };
            let raw = if *negative { mag.wrapping_neg() } else { *mag };
            TypedExprKind::Int(raw & mask(bits))
        }
        TypedExprKind::Unary(op, inner) => {
            let Some(val) = eval_const_scalar(inner)? else {
                return Ok(None);
            };
            match unary(*op, &val, expr.span) {
                Ok(kind) => kind,
                Err(diag) if diag.kind == Some(DiagnosticKind::ConstEvaluationTrapped.id()) => {
                    return Err(diag);
                }
                Err(_) => return Ok(None),
            }
        }
        TypedExprKind::Binary(op, left, right) => {
            let Some(l) = eval_const_scalar(left)? else {
                return Ok(None);
            };
            let Some(r) = eval_const_scalar(right)? else {
                return Ok(None);
            };
            match binary(*op, &l, &r, expr.span) {
                Ok(kind) => kind,
                Err(diag) if diag.kind == Some(DiagnosticKind::ConstEvaluationTrapped.id()) => {
                    return Err(diag);
                }
                Err(_) => return Ok(None),
            }
        }
        TypedExprKind::Cast(inner) => {
            let Some(val) = eval_const_scalar(inner)? else {
                return Ok(None);
            };
            match cast(&val, &expr.ty, expr.span) {
                Ok(kind) => kind,
                Err(diag) if diag.kind == Some(DiagnosticKind::ConstEvaluationTrapped.id()) => {
                    return Err(diag);
                }
                Err(_) => return Ok(None),
            }
        }
        TypedExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let Some(c) = eval_const_scalar(condition)? else {
                return Ok(None);
            };
            let TypedExprKind::Bool(flag) = c.kind else {
                return Ok(None);
            };
            return eval_const_scalar(if flag { then_branch } else { else_branch });
        }
        _ => return Ok(None),
    };
    Ok(Some(TypedExpr {
        kind,
        ty: expr.ty.clone(),
        span: expr.span,
    }))
}

fn constant_i64_expr(expr: &TypedExpr) -> Result<Option<i64>, Diagnostic> {
    Ok(match eval_const_scalar(expr)? {
        Some(TypedExpr {
            kind: TypedExprKind::Int(raw),
            ..
        }) => Some(signed(raw, 64) as i64),
        _ => None,
    })
}

/// F23: validates that every `Simd.alignr` occurrence is a direct 3-argument call with a
/// compile-time constant `offset` in `0..=lanes`, and records `Type::Length(offset)` on the
/// `BuiltinInstance` so each constant shift lowers to a constant `shufflevector`.
fn resolve_simd_alignr(expr: &mut TypedExpr) -> Result<(), Diagnostic> {
    if let TypedExprKind::Binary(BinaryOp::Pipe, _, right) = &expr.kind
        && let TypedExprKind::Call(callee, pre_args) = &right.kind
        && pre_args.len() == 2
        && matches!(
            &callee.kind,
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::SimdAlignr
        )
    {
        let dummy = TypedExpr::error(expr.span);
        let TypedExprKind::Binary(BinaryOp::Pipe, left, right) =
            std::mem::replace(&mut expr.kind, dummy.kind)
        else {
            unreachable!();
        };
        let TypedExprKind::Call(callee, mut args) = right.kind else {
            unreachable!();
        };
        args.push(*left);
        expr.kind = TypedExprKind::Call(callee, args);
    }
    if let TypedExprKind::Call(callee, arguments) = &mut expr.kind
        && let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &mut callee.kind
        && instance.builtin == Builtin::SimdAlignr
    {
        if arguments.len() != 3 {
            return Err(failure(
                DiagnosticKind::InvalidLengthConstant,
                expr.span,
                "'Simd.alignr' must be called directly with three arguments (prev, curr, offset); it cannot be partially applied",
            ));
        }
        for argument in arguments.iter_mut() {
            resolve_simd_alignr(argument)?;
        }
        let offset_span = arguments[2].span;
        let Some(offset) = constant_i64_expr(&arguments[2])? else {
            return Err(failure(
                DiagnosticKind::InvalidLengthConstant,
                offset_span,
                "'Simd.alignr' requires a compile-time constant integer offset in 0..=lanes",
            ));
        };
        let max_lanes = match instance.types.first() {
            Some(Type::Simd(vector)) => i64::from(vector.lanes()),
            _ => 16,
        };
        if offset < 0 || offset > max_lanes {
            let detail = match instance.types.first() {
                Some(Type::Simd(vector)) => {
                    format!("0..={} for {}", vector.lanes(), vector.name())
                }
                _ => "0..=16".to_owned(),
            };
            return Err(failure(
                DiagnosticKind::SimdLaneCountMismatch,
                offset_span,
                format!("'Simd.alignr' offset {offset} is out of range {detail}"),
            ));
        }
        arguments[2].kind = TypedExprKind::Int((offset as u64) as u128);
        instance.types.truncate(1);
        instance.types.push(Type::Length(offset as u64));
        return Ok(());
    }
    if matches!(
        &expr.kind,
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin == Builtin::SimdAlignr
    ) {
        return Err(failure(
            DiagnosticKind::InvalidLengthConstant,
            expr.span,
            "'Simd.alignr' must be called directly with three arguments (prev, curr, offset); it cannot be used as a function value",
        ));
    }
    expr.try_for_each_child_mut(&mut resolve_simd_alignr)
}

pub(in crate::check) fn constant_id(expression: &TypedExpr) -> Option<usize> {
    if let TypedExprKind::Call(callee, arguments) = &expression.kind
        && arguments.is_empty()
        && let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind
    {
        Some(id)
    } else {
        None
    }
}

impl Checker<'_> {
    /// A shared borrow of a temporary argument, such as a constant or the
    /// array in `Array.sum (Array.map double xs)`, borrows a value that lives
    /// until the call returns. The call must apply all of its parameters at
    /// once and return a value that holds no loan; destinations where a callee
    /// may store the reference (including moved owners' shared blocks, `Index`
    /// keys, and `Anchor.create`) are checked separately by ownership analysis
    /// (GA97). Otherwise the ownership check asks for a `let`.
    pub(super) fn temporary_borrows(
        &self,
        callee: &TypedExpr,
        arguments: &mut [TypedExpr],
        result: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        // Pure qualification casts do not change the lifetime of the borrowed operand.
        fn operand_kind(argument: &mut TypedExpr) -> &mut TypedExprKind {
            let mut kind = &mut argument.kind;
            while matches!(&*kind, TypedExprKind::Cast(value) if value.ty.function_purity().is_some())
            {
                let TypedExprKind::Cast(value) = kind else {
                    unreachable!("callable cast checked")
                };
                kind = &mut value.kind;
            }
            kind
        }
        fn make_operand(argument: &mut TypedExpr) {
            argument.kind = match std::mem::replace(&mut argument.kind, TypedExprKind::Error) {
                TypedExprKind::Borrow(value, false) => TypedExprKind::BorrowOperand(value),
                TypedExprKind::Cast(mut value) => {
                    make_operand(&mut value);
                    let TypedExprKind::BorrowOperand(operand) = value.kind else {
                        unreachable!("temporary borrow checked")
                    };
                    TypedExprKind::BorrowOperand(Box::new(TypedExpr {
                        kind: TypedExprKind::Cast(operand),
                        ty: argument.ty.dereferenced().expect("borrowed callable"),
                        span: argument.span,
                    }))
                }
                _ => unreachable!("temporary shared borrow checked"),
            };
        }
        let borrowed: Vec<_> = arguments
            .iter_mut()
            .enumerate()
            .filter_map(|(index, argument)| {
                if let TypedExprKind::Borrow(value, false) = operand_kind(argument)
                    && !is_place(value)
                {
                    Some(index)
                } else {
                    None
                }
            })
            .collect();
        // A constant of plain data is borrowed as static data, which `fold` rewrites, wherever
        // the call is applied and whatever it returns (D11 Phase 2).
        let (plain, borrowed): (Vec<_>, Vec<_>) = borrowed.into_iter().partition(|index| {
            matches!(operand_kind(&mut arguments[*index]), TypedExprKind::Borrow(value, _)
                if self.plain_constant(value) || self.constant_part(value))
        });
        for index in plain {
            make_operand(&mut arguments[index]);
        }
        if borrowed.is_empty() {
            return Ok(());
        }
        let single_stage = match &callee.kind {
            TypedExprKind::Function(FunctionRef::User(id))
            | TypedExprKind::GenericFunction(id, _) => {
                self.signatures[*id].signature.parameters.len() == arguments.len()
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                instance.builtin.scheme().parameters.len() == arguments.len()
            }
            // A class method (`Text.find "a" text`): the implementation that the instance chose takes its
            // arguments in stages of its own, as a user function does (`fn pick text = { ...; \n -> ... }`
            // runs its first stage before the second argument is evaluated), so the call applies them at once
            // only when that implementation names every argument. While the instance is unknown (an open type,
            // a type parameter of a generic body, a builtin instance) the rule of other callees applies.
            TypedExprKind::Method(m) => {
                let (class, method, ty) = m.as_ref();
                self.classes
                    .resolved_method(*class, *method, &self.inference.resolve(ty), &self.types)
                    .map_or(arguments.len() == 1, |(function, _)| {
                        self.signatures[function].signature.parameters.len() == arguments.len()
                    })
            }
            _ => arguments.len() == 1,
        };
        let region_sources = match &callee.kind {
            TypedExprKind::Function(FunctionRef::User(id))
            | TypedExprKind::GenericFunction(id, _) => self.signatures[*id].region_sources.as_ref(),
            _ => None,
        };
        let loan_free = self.loan_free(result);
        let (safe, escaping): (Vec<_>, Vec<_>) = borrowed.into_iter().partition(|&index| {
            single_stage
                && (loan_free
                    || region_sources.is_some_and(|sources| {
                        !sources
                            .iter()
                            .any(|slot| slot.iter().any(|(param, _)| *param == index))
                    }))
        });
        for index in safe {
            make_operand(&mut arguments[index]);
        }
        if !escaping.is_empty() {
            let constant = escaping.iter().any(|index| {
                matches!(operand_kind(&mut arguments[*index]), TypedExprKind::Borrow(value, _)
                    if constant_id(value).is_some_and(|id| self.names.constants.contains(&id)))
            });
            if constant {
                return Err(Diagnostic::of(
                    DiagnosticKind::ConstTemporaryBorrowEscapes,
                    "a temporary const borrow cannot escape or cross application stages; bind the constant with let first",
                    span,
                ));
            }
        }
        Ok(())
    }

    /// The temporary borrows that `temporary_borrows` left alone because a type was still open when the call was
    /// checked, as in `let both = Array.sort >> Array.rev`: the composition applies `Array.rev` to the array that
    /// `Array.sort` returns before the element type is known. Once the function is finished every type is known, and
    /// the same rule settles them. A borrow that the rule still declines stays a borrow, and the ownership check
    /// rejects it as before, so this only accepts programs that were rejected for want of a type.
    pub(super) fn settle_temporary_borrows(
        &self,
        expression: &mut TypedExpr,
    ) -> Result<(), Diagnostic> {
        let span = expression.span;
        let result = expression.ty.clone();
        match &mut expression.kind {
            TypedExprKind::Call(callee, arguments) => {
                self.temporary_borrows(callee, arguments, &result, span)
            }
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => {
                self.temporary_borrows(callee, std::slice::from_mut(&mut **argument), &result, span)
            }
            _ => Ok(()),
        }
    }

    /// Whether `value` names a constant of plain data, which a borrow takes as static data.
    pub(super) fn plain_constant(&self, value: &TypedExpr) -> bool {
        constant_id(value)
            .filter(|id| self.names.constants.contains(id))
            .is_some_and(|id| statics::eligible(&self.signatures[id].signature.result, &self.types))
    }

    /// Whether a value of type `ty` surely holds no loan. A part that is still
    /// open, other than a number literal's type, could become a reference.
    fn loan_free(&self, ty: &Type) -> bool {
        fn open(checker: &Checker<'_>, ty: &Type) -> bool {
            match ty {
                Type::Infer(_) => !checker.inference.is_numeric_literal(ty),
                Type::Partial(_) | Type::Application(..) => true,
                Type::Array(ty)
                | Type::List(ty)
                | Type::Vec(ty)
                | Type::FixedArray(ty, _)
                | Type::Once(ty)
                | Type::Shared(ty, _)
                | Type::Reference(ty, _) => open(checker, ty),
                Type::Function(parameters, result) => {
                    parameters.iter().any(|ty| open(checker, ty)) || open(checker, result)
                }
                Type::Tuple(types) => types.iter().any(|ty| open(checker, ty)),
                Type::Record(_, types) | Type::Union(_, types) => {
                    types.iter().any(|ty| open(checker, ty))
                }
                _ => false,
            }
        }
        let ty = self.inference.resolve(ty);
        !open(self, &ty) && !ty.carries_loans(&self.types)
    }
}

/// Whether a borrow of `expression` names storage that outlives the call: a
/// local, a dereference, or a part of one.
fn is_place(expression: &TypedExpr) -> bool {
    match &expression.kind {
        TypedExprKind::Local(_) | TypedExprKind::Dereference(_) => true,
        TypedExprKind::Field(value, _)
        | TypedExprKind::ListTail(value, _)
        | TypedExprKind::UnionPayload { value, .. } => is_place(value),
        TypedExprKind::Index(value, _) => {
            matches!(
                value.ty,
                Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
            ) && is_place(value)
        }
        _ => false,
    }
}

/// Pays for one more copy of `value` whose root sits at `depth` of a body: its nodes come out of
/// the budget, and its tree may not nest deeper than the compiler allows.
fn charge(
    value: &Value,
    remaining: &mut usize,
    depth: usize,
    span: Span,
) -> Result<(), Diagnostic> {
    if depth + value.depth - 1 > MAX_NESTING || *remaining < value.size {
        return Err(limit(span));
    }
    *remaining -= value.size;
    Ok(())
}

fn literal_string_operand(expr: &TypedExpr) -> Option<&StringLiteral> {
    match &expr.kind {
        TypedExprKind::String(text) => Some(text),
        TypedExprKind::ReferenceOperand(inner) => match &inner.kind {
            TypedExprKind::Borrow(target, false) => match &target.kind {
                TypedExprKind::String(text) => Some(text),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

fn fold_literal_string_concat(expression: &mut TypedExpr) {
    const MAX_FOLDED_UTF16_UNITS: usize = 131_072;
    const MAX_FOLDED_UTF8_BYTES: usize = 262_144;
    if !matches!(expression.ty, Type::String | Type::Utf8String) {
        return;
    }
    let TypedExprKind::Binary(BinaryOp::Add, left, right) = &expression.kind else {
        return;
    };
    let (Some(lhs), Some(rhs)) = (literal_string_operand(left), literal_string_operand(right))
    else {
        return;
    };
    let folded = match (lhs, rhs) {
        (StringLiteral::Utf16(a), StringLiteral::Utf16(b))
            if a.len().saturating_add(b.len()) <= MAX_FOLDED_UTF16_UNITS =>
        {
            let mut joined = Vec::with_capacity(a.len() + b.len());
            joined.extend_from_slice(a);
            joined.extend_from_slice(b);
            StringLiteral::Utf16(joined)
        }
        (StringLiteral::Utf8(a), StringLiteral::Utf8(b))
            if a.len().saturating_add(b.len()) <= MAX_FOLDED_UTF8_BYTES =>
        {
            let mut joined = String::with_capacity(a.len() + b.len());
            joined.push_str(a);
            joined.push_str(b);
            StringLiteral::Utf8(joined)
        }
        _ => return,
    };
    expression.kind = TypedExprKind::String(folded);
}

fn inline(
    expression: &mut TypedExpr,
    values: &BTreeMap<usize, Value>,
    remaining: &mut usize,
    depth: usize,
) -> Result<(), Diagnostic> {
    if let Some(value) = constant_id(expression).and_then(|id| values.get(&id)) {
        charge(value, remaining, depth, expression.span)?;
        expression.kind = value.expr.kind.clone();
    } else {
        expression
            .try_for_each_child_mut(&mut |child| inline(child, values, remaining, depth + 1))?;
        fold_literal_string_concat(expression);
    }
    Ok(())
}

struct Evaluator<'a> {
    functions: &'a [CheckedFunction],
    constants: &'a BTreeSet<usize>,
    const_functions: &'a BTreeSet<usize>,
    types: TypeContext<'a>,
    walk: ConstDefWalk<'a>,
    values: BTreeMap<usize, Value>,
    active: BTreeSet<usize>,
    references: usize,
    remaining: usize,
}

impl Evaluator<'_> {
    fn run(&mut self) -> Result<(), Diagnostic> {
        for &root in self.constants {
            self.references = 0;
            let mut pending = vec![(root, false, 0, self.functions[root].span)];
            while let Some((id, finishing, depth, span)) = pending.pop() {
                if self.values.contains_key(&id) {
                    continue;
                }
                if finishing {
                    let value = self.evaluate(id)?;
                    charge(&value, &mut self.remaining, 0, value.expr.span)?;
                    self.active.remove(&id);
                    self.values.insert(id, value);
                    continue;
                }
                self.references += 1;
                if depth > MAX_NESTING || self.references > 1024 {
                    return Err(limit(span));
                }
                if !self.active.insert(id) {
                    return Err(failure(
                        DiagnosticKind::ConstCycle,
                        span,
                        "cyclic const definition; break the cycle or make one value a function",
                    ));
                }
                pending.push((id, true, depth, span));
                // The constants that the initializer names, and those that the `const def`s it
                // calls, or passes by name as in `new [T](n, f)`, name in turn.
                self.walk.walk(id, |name| {
                    if let Named::Constant(dependency, span) = name {
                        pending.push((dependency, false, depth + 1, span));
                    }
                });
            }
        }
        Ok(())
    }

    fn evaluate(&mut self, id: usize) -> Result<Value, Diagnostic> {
        let mut machine = Machine {
            functions: self.functions,
            constants: self.constants,
            const_functions: self.const_functions,
            values: &self.values,
            types: self.types,
            remaining: &mut self.remaining,
        };
        machine.run(&self.functions[id].body)
    }
}

fn mask(bits: u16) -> u128 {
    u128::MAX >> (128 - bits)
}

fn signed(value: u128, bits: u16) -> i128 {
    ((value << (128 - bits)) as i128) >> (128 - bits)
}

fn unary(operator: UnaryOp, value: &TypedExpr, span: Span) -> Result<TypedExprKind, Diagnostic> {
    use TypedExprKind as Expr;
    Ok(match (operator, &value.kind, &value.ty) {
        (UnaryOp::Not, Expr::Bool(value), _) => Expr::Bool(!value),
        (
            UnaryOp::Plus,
            Expr::Int(_) | Expr::Float(_) | Expr::Rational(_),
            Type::Integer(..) | Type::Binary(_) | Type::FixedPoint(..) | Type::Rational(_),
        ) => value.kind.clone(),
        (UnaryOp::Negate, Expr::Rational(pair), Type::Rational(_)) => {
            Expr::Rational(Box::new((-pair.0, pair.1)))
        }
        (UnaryOp::Negate, Expr::Int(value), Type::Integer(bits, _) | Type::FixedPoint(bits, _)) => {
            Expr::Int(value.wrapping_neg() & mask(*bits))
        }
        (UnaryOp::BitNot, Expr::Int(value), Type::Integer(bits, _)) => {
            Expr::Int(!value & mask(*bits))
        }
        (UnaryOp::Negate, Expr::Float(value), Type::Binary(32 | 64)) => {
            let bits = u64::from_str_radix(&value[2..], 16).expect("checked float literal");
            Expr::Float(format!("0x{:016X}", bits ^ (1 << 63)))
        }
        (UnaryOp::Negate, Expr::Float(value), Type::Binary(bits) | Type::Decimal(bits)) => {
            Expr::Float(
                (value.parse::<u128>().expect("checked float literal") ^ (1 << (bits - 1)))
                    .to_string(),
            )
        }
        _ => {
            return Err(failure(
                DiagnosticKind::ConstUnsupportedOperation,
                span,
                "this const unary operation is unsupported; use a runtime let",
            ));
        }
    })
}

fn comparison(operator: BinaryOp, order: Option<std::cmp::Ordering>) -> bool {
    use BinaryOp::*;
    use std::cmp::Ordering;
    match operator {
        Equal => order == Some(Ordering::Equal),
        NotEqual => order != Some(Ordering::Equal),
        Less => order == Some(Ordering::Less),
        LessEqual => matches!(order, Some(Ordering::Less | Ordering::Equal)),
        Greater => order == Some(Ordering::Greater),
        GreaterEqual => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
        _ => false,
    }
}

fn binary(
    operator: BinaryOp,
    left: &TypedExpr,
    right: &TypedExpr,
    span: Span,
) -> Result<TypedExprKind, Diagnostic> {
    use BinaryOp::*;
    use TypedExprKind as Expr;
    let comparing = matches!(
        operator,
        Equal | NotEqual | Less | LessEqual | Greater | GreaterEqual
    );
    match (&left.kind, &right.kind, &left.ty) {
        (Expr::Bool(left), Expr::Bool(right), _) => Ok(Expr::Bool(match operator {
            And => *left && *right,
            Or => *left || *right,
            _ => comparison(operator, Some(left.cmp(right))),
        })),
        (Expr::Unit, Expr::Unit, _) if comparing => Ok(Expr::Bool(operator == Equal)),
        (Expr::String(left), Expr::String(right), _) if comparing => {
            Ok(Expr::Bool(comparison(operator, Some(left.cmp(right)))))
        }
        (Expr::Array(left), Expr::Array(right), Type::Array(elem))
            if matches!(operator, Equal | NotEqual) && **elem == Type::Integer(8, false) =>
        {
            let equal = left.len() == right.len()
                && left.iter().zip(right).all(
                    |(a, b)| matches!((&a.kind, &b.kind), (Expr::Int(x), Expr::Int(y)) if x == y),
                );
            Ok(Expr::Bool(if operator == Equal { equal } else { !equal }))
        }
        (
            Expr::String(StringLiteral::Utf16(left)),
            Expr::String(StringLiteral::Utf16(right)),
            Type::String,
        ) if operator == Add => {
            let len = left.len().saturating_add(right.len());
            if len.saturating_mul(2) > MAX_STATIC_BYTES {
                return Err(limit(span));
            }
            let mut units = Vec::with_capacity(len);
            units.extend_from_slice(left);
            units.extend_from_slice(right);
            Ok(Expr::String(StringLiteral::Utf16(units)))
        }
        (
            Expr::String(StringLiteral::Utf8(left)),
            Expr::String(StringLiteral::Utf8(right)),
            Type::Utf8String,
        ) if operator == Add => {
            let len = left.len().saturating_add(right.len());
            if len > MAX_STATIC_BYTES {
                return Err(limit(span));
            }
            let mut bytes = String::with_capacity(len);
            bytes.push_str(left);
            bytes.push_str(right);
            Ok(Expr::String(StringLiteral::Utf8(bytes)))
        }
        (Expr::Int(left), Expr::Int(right), Type::Char | Type::Utf8Char) if comparing => {
            Ok(Expr::Bool(comparison(operator, Some(left.cmp(right)))))
        }
        (Expr::Int(left), Expr::Int(right), Type::Integer(bits, is_signed)) => {
            if comparing {
                return Ok(Expr::Bool(comparison(
                    operator,
                    Some(if *is_signed {
                        signed(*left, *bits).cmp(&signed(*right, *bits))
                    } else {
                        left.cmp(right)
                    }),
                )));
            }
            if matches!(operator, Divide | Remainder)
                && (*right == 0
                    || (*is_signed && *left == 1 << (bits - 1) && *right == mask(*bits)))
            {
                return Err(failure(
                    DiagnosticKind::ConstEvaluationTrapped,
                    span,
                    "const division trapped on zero or signed overflow; use a nonzero divisor without overflow",
                ));
            }
            if operator == Power && *is_signed && signed(*right, *bits) < 0 {
                return Err(failure(
                    DiagnosticKind::ConstEvaluationTrapped,
                    span,
                    "const power trapped on a negative exponent; use a nonnegative exponent",
                ));
            }
            let shift = (*right & u128::from(bits - 1)) as u32;
            let result = match operator {
                Add => left.wrapping_add(*right),
                Subtract => left.wrapping_sub(*right),
                Multiply => left.wrapping_mul(*right),
                Power => {
                    // Products modulo 2^128 keep their low `bits` bits exact.
                    let (mut base, mut exponent, mut product) = (*left, *right, 1u128);
                    while exponent != 0 {
                        if exponent & 1 == 1 {
                            product = product.wrapping_mul(base);
                        }
                        exponent >>= 1;
                        base = base.wrapping_mul(base);
                    }
                    product
                }
                Divide if *is_signed => (signed(*left, *bits) / signed(*right, *bits)) as u128,
                Divide => left / right,
                Remainder if *is_signed => (signed(*left, *bits) % signed(*right, *bits)) as u128,
                Remainder => left % right,
                BitAnd => left & right,
                BitOr => left | right,
                BitXor => left ^ right,
                ShiftLeft => left.wrapping_shl(shift),
                ShiftRight if *is_signed => (signed(*left, *bits) >> shift) as u128,
                ShiftRight | ShiftRightUnsigned => left >> shift,
                _ => {
                    return Err(failure(
                        DiagnosticKind::ConstUnsupportedOperation,
                        span,
                        "unsupported const integer operation; use a runtime let",
                    ));
                }
            };
            Ok(Expr::Int(result & mask(*bits)))
        }
        (Expr::Rational(left), Expr::Rational(right), Type::Rational(bits)) => {
            rational_binary(operator, **left, **right, *bits, comparing, span)
        }
        (Expr::Int(left), Expr::Int(right), Type::FixedPoint(bits, scale_ty)) => {
            let Type::Length(scale) = **scale_ty else {
                return Err(failure(
                    DiagnosticKind::ConstUnsupportedOperation,
                    span,
                    "unresolved fixed-point scale in const evaluation",
                ));
            };
            fixed_binary(
                operator,
                *left,
                *right,
                *bits,
                scale as u32,
                comparing,
                span,
            )
        }
        (Expr::Float(left), Expr::Float(right), Type::Binary(bits)) => match bits {
            16 => float_binary::<Half>(operator, left, right, span),
            32 => float_binary::<Single>(operator, left, right, span),
            64 => float_binary::<Double>(operator, left, right, span),
            128 => float_binary::<Quad>(operator, left, right, span),
            _ => Err(failure(
                DiagnosticKind::ConstUnsupportedOperation,
                span,
                "unsupported binary float width",
            )),
        },
        _ => Err(failure(
            DiagnosticKind::ConstUnsupportedOperation,
            span,
            "this const arithmetic is unsupported; keep decimal arithmetic and overloaded operations in runtime code",
        )),
    }
}

fn float_bits(text: &str, bits: u16) -> u128 {
    match bits {
        32 => {
            let value = Double::from_bits(
                u128::from_str_radix(&text[2..], 16).expect("checked float literal"),
            );
            let value: Single = value.convert(&mut false).value;
            value.to_bits()
        }
        64 => u128::from_str_radix(&text[2..], 16).expect("checked float literal"),
        _ => text.parse().expect("checked float literal"),
    }
}

fn float_text(value: u128, bits: u16) -> String {
    match bits {
        32 => {
            let widened: Double = Single::from_bits(value).convert(&mut false).value;
            format!("0x{:016X}", widened.to_bits())
        }
        64 => format!("0x{value:016X}"),
        _ => value.to_string(),
    }
}

fn float_binary<Binary: Float>(
    operator: BinaryOp,
    left: &str,
    right: &str,
    span: Span,
) -> Result<TypedExprKind, Diagnostic> {
    let left = Binary::from_bits(float_bits(left, Binary::BITS as u16));
    let right = Binary::from_bits(float_bits(right, Binary::BITS as u16));
    let value = match operator {
        BinaryOp::Add => (left + right).value,
        BinaryOp::Subtract => (left - right).value,
        BinaryOp::Multiply => (left * right).value,
        BinaryOp::Divide => (left / right).value,
        BinaryOp::Equal
        | BinaryOp::NotEqual
        | BinaryOp::Less
        | BinaryOp::LessEqual
        | BinaryOp::Greater
        | BinaryOp::GreaterEqual => {
            return Ok(TypedExprKind::Bool(comparison(
                operator,
                left.partial_cmp(&right),
            )));
        }
        _ => {
            return Err(failure(
                DiagnosticKind::ConstUnsupportedOperation,
                span,
                "unsupported const floating-point operation; use a runtime let",
            ));
        }
    };
    // The 16- and 128-bit arithmetic of the program (`tsuzuri_soft_op` in numeric.c) answers an invalid
    // operation or a NaN operand with the canonical quiet NaN, signed by the left operand for `+` and
    // `-` and by the product of the signs for `*` and `/`. APFloat keeps the operand's own NaN or
    // makes a positive one, which `Math.copysign` could tell apart, so a constant takes the rule of
    // the program. `f32` and `f64` use the machine's instructions, whose NaN signs differ between
    // machines, so a constant of those types is only specified up to NaN.
    let value = if matches!(Binary::BITS, 16 | 128) && value.is_nan() {
        let negative = match operator {
            BinaryOp::Add | BinaryOp::Subtract => left.is_negative(),
            _ => left.is_negative() != right.is_negative(),
        };
        if negative {
            -Binary::qnan(None)
        } else {
            Binary::qnan(None)
        }
    } else {
        value
    };
    Ok(TypedExprKind::Float(float_text(
        value.to_bits(),
        Binary::BITS as u16,
    )))
}

fn exact_quad(text: &str, bits: u16) -> Quad {
    let value = float_bits(text, bits);
    match bits {
        16 => Half::from_bits(value).convert(&mut false).value,
        32 => Single::from_bits(value).convert(&mut false).value,
        64 => Double::from_bits(value).convert(&mut false).value,
        _ => Quad::from_bits(value),
    }
}

fn to_float<Binary: Float>(value: &TypedExpr, span: Span) -> Result<TypedExprKind, Diagnostic>
where
    Quad: FloatConvert<Binary>,
{
    let value = match (&value.kind, &value.ty) {
        (TypedExprKind::Int(value), Type::Integer(bits, true)) => {
            Binary::from_i128(signed(*value, *bits)).value
        }
        (TypedExprKind::Int(value), Type::Integer(_, false)) => Binary::from_u128(*value).value,
        (TypedExprKind::Float(value), Type::Binary(bits)) => {
            exact_quad(value, *bits).convert(&mut false).value
        }
        _ => {
            return Err(failure(
                DiagnosticKind::ConstUnsupportedOperation,
                span,
                "decimal const casts are unsupported; use a runtime conversion",
            ));
        }
    };
    Ok(TypedExprKind::Float(float_text(
        value.to_bits(),
        Binary::BITS as u16,
    )))
}

fn cast(value: &TypedExpr, target: &Type, span: Span) -> Result<TypedExprKind, Diagnostic> {
    if &value.ty == target {
        return Ok(value.kind.clone());
    }
    if let (TypedExprKind::Int(value), Type::Integer(bits, is_signed), Type::Integer(target, _)) =
        (&value.kind, &value.ty, target)
    {
        return Ok(TypedExprKind::Int(
            (if *is_signed {
                signed(*value, *bits) as u128
            } else {
                *value
            }) & mask(*target),
        ));
    }
    if let (TypedExprKind::Float(value), Type::Binary(bits), Type::Integer(target, is_signed)) =
        (&value.kind, &value.ty, target)
    {
        let value = exact_quad(value, *bits);
        let integer = if *is_signed {
            value.to_i128(usize::from(*target)).value as u128
        } else {
            value.to_u128(usize::from(*target)).value
        };
        return Ok(TypedExprKind::Int(integer & mask(*target)));
    }
    if let (TypedExprKind::Int(raw), Type::FixedPoint(..), Type::FixedPoint(..)) =
        (&value.kind, &value.ty, target)
    {
        return fixed_cast_to_fixed(*raw, &value.ty, target);
    }
    if let (TypedExprKind::Int(raw), Type::Integer(bits, is_signed), Type::FixedPoint(..)) =
        (&value.kind, &value.ty, target)
    {
        return fixed_cast_from_int(*raw, *bits, *is_signed, target);
    }
    if let (TypedExprKind::Int(raw), Type::FixedPoint(..), Type::Integer(target_bits, is_signed)) =
        (&value.kind, &value.ty, target)
    {
        return fixed_cast_to_int(*raw, &value.ty, *target_bits, *is_signed);
    }
    if let (TypedExprKind::Rational(pair), Type::Rational(from_bits), Type::Rational(to_bits)) =
        (&value.kind, &value.ty, target)
    {
        return rational_cast_to_rational(**pair, *from_bits, *to_bits);
    }
    if let (TypedExprKind::Int(raw), Type::Integer(from_bits, is_signed), Type::Rational(to_bits)) =
        (&value.kind, &value.ty, target)
    {
        return rational_cast_from_int(*raw, *from_bits, *is_signed, *to_bits);
    }
    if let (TypedExprKind::Rational(pair), Type::Rational(_), Type::Integer(to_bits, is_signed)) =
        (&value.kind, &value.ty, target)
    {
        return rational_cast_to_int(**pair, *to_bits, *is_signed);
    }
    if let (TypedExprKind::Int(raw), Type::FixedPoint(..), Type::Rational(to_bits)) =
        (&value.kind, &value.ty, target)
    {
        return rational_cast_from_fixed(*raw, &value.ty, *to_bits);
    }
    if let (TypedExprKind::Rational(pair), Type::Rational(_), Type::FixedPoint(..)) =
        (&value.kind, &value.ty, target)
    {
        return rational_cast_to_fixed(**pair, target);
    }
    match target {
        Type::Binary(16) => return to_float::<Half>(value, span),
        Type::Binary(32) => return to_float::<Single>(value, span),
        Type::Binary(64) => return to_float::<Double>(value, span),
        Type::Binary(128) => return to_float::<Quad>(value, span),
        _ => {}
    }
    Err(failure(
        DiagnosticKind::ConstUnsupportedOperation,
        span,
        "this const cast is unsupported; keep the conversion in runtime code",
    ))
}

fn u256_from128(v: u128) -> [u64; 4] {
    [v as u64, (v >> 64) as u64, 0, 0]
}

fn u256_mul128(a: u128, b: u128) -> [u64; 4] {
    let (a0, a1) = (a as u64, (a >> 64) as u64);
    let (b0, b1) = (b as u64, (b >> 64) as u64);
    let p00 = u128::from(a0) * u128::from(b0);
    let p01 = u128::from(a0) * u128::from(b1);
    let p10 = u128::from(a1) * u128::from(b0);
    let p11 = u128::from(a1) * u128::from(b1);
    let w0 = p00 as u64;
    let mid = (p00 >> 64) + u128::from(p01 as u64) + u128::from(p10 as u64);
    let w1 = mid as u64;
    let hi = (mid >> 64) + (p01 >> 64) + (p10 >> 64) + u128::from(p11 as u64);
    let w2 = hi as u64;
    let w3 = ((hi >> 64) + (p11 >> 64)) as u64;
    [w0, w1, w2, w3]
}

fn u256_mul_u64(a: &mut [u64; 4], m: u64) -> bool {
    let mut carry = 0u64;
    for w in a.iter_mut() {
        let p = u128::from(*w) * u128::from(m) + u128::from(carry);
        *w = p as u64;
        carry = (p >> 64) as u64;
    }
    carry != 0
}

fn u256_mul_pow10(a: &mut [u64; 4], mut k: u32) -> bool {
    while k >= 19 {
        if u256_mul_u64(a, 10_000_000_000_000_000_000) {
            return true;
        }
        k -= 19;
    }
    k > 0 && u256_mul_u64(a, 10u64.pow(k))
}

fn u256_inc(a: &mut [u64; 4]) {
    for w in a.iter_mut() {
        *w = w.wrapping_add(1);
        if *w != 0 {
            break;
        }
    }
}

fn u256_div_u32(a: &mut [u64; 4], d: u32) -> u32 {
    let d64 = u64::from(d);
    let mut rem = 0u64;
    for i in (0..4).rev() {
        let hi = (rem << 32) | (a[i] >> 32);
        let q_hi = hi / d64;
        rem = hi % d64;
        let lo = (rem << 32) | u64::from(a[i] as u32);
        let q_lo = lo / d64;
        rem = lo % d64;
        a[i] = (q_hi << 32) | q_lo;
    }
    rem as u32
}

fn u256_div_pow10_even(v: &mut [u64; 4], mut drop: u32) {
    if drop == 0 {
        return;
    }
    let mut sticky = false;
    while drop > 9 {
        if u256_div_u32(v, 1_000_000_000) != 0 {
            sticky = true;
        }
        drop -= 9;
    }
    let d = 10u32.pow(drop);
    let rem = u256_div_u32(v, d);
    let half = d / 2;
    if rem > half || (rem == half && (sticky || (v[0] & 1) == 1)) {
        u256_inc(v);
    }
}

fn u256_cmp(a: &[u64; 4], b: &[u64; 4]) -> std::cmp::Ordering {
    for i in (0..4).rev() {
        if a[i] != b[i] {
            return a[i].cmp(&b[i]);
        }
    }
    std::cmp::Ordering::Equal
}

fn u256_shl(a: &mut [u64; 4], s: u32) {
    if s == 0 {
        return;
    }
    let words = (s / 64) as usize;
    let bits = s % 64;
    for i in (0..4).rev() {
        let mut v = if i >= words { a[i - words] } else { 0 };
        if bits > 0 {
            if i > words {
                v = (v << bits) | (a[i - words - 1] >> (64 - bits));
            } else {
                v <<= bits;
            }
        }
        a[i] = v;
    }
}

fn u256_div128_even(mut rem: [u64; 4], den128: u128) -> [u64; 4] {
    let mut q = [0u64; 4];
    let mut den = u256_from128(den128);
    let bits_of = |x: &[u64; 4]| -> i32 {
        for i in (0..4).rev() {
            if x[i] != 0 {
                return (i as i32) * 64 + (64 - x[i].leading_zeros() as i32);
            }
        }
        0
    };
    let dist = bits_of(&rem) - bits_of(&den);
    if dist >= 0 {
        u256_shl(&mut den, dist as u32);
        for i in (0..=dist).rev() {
            if u256_cmp(&rem, &den) != std::cmp::Ordering::Less {
                let mut borrow = 0u64;
                for k in 0..4 {
                    let (d1, b1) = rem[k].overflowing_sub(den[k]);
                    let (d2, b2) = d1.overflowing_sub(borrow);
                    rem[k] = d2;
                    borrow = u64::from(b1 || b2);
                }
                q[(i as usize) / 64] |= 1u64 << ((i as usize) % 64);
            }
            den[0] = (den[0] >> 1) | (den[1] << 63);
            den[1] = (den[1] >> 1) | (den[2] << 63);
            den[2] = (den[2] >> 1) | (den[3] << 63);
            den[3] >>= 1;
        }
    }
    if (rem[0] | rem[1] | rem[2] | rem[3]) != 0 {
        let mut twice = rem;
        u256_shl(&mut twice, 1);
        let den_orig = u256_from128(den128);
        let ord = u256_cmp(&twice, &den_orig);
        if ord == std::cmp::Ordering::Greater
            || (ord == std::cmp::Ordering::Equal && (q[0] & 1) == 1)
        {
            u256_inc(&mut q);
        }
    }
    q
}

fn fixed_binary(
    operator: BinaryOp,
    left: u128,
    right: u128,
    bits: u16,
    scale: u32,
    comparing: bool,
    span: Span,
) -> Result<TypedExprKind, Diagnostic> {
    use BinaryOp::*;
    let sl = signed(left, bits);
    let sr = signed(right, bits);
    if comparing {
        return Ok(TypedExprKind::Bool(comparison(operator, Some(sl.cmp(&sr)))));
    }
    let result = match operator {
        Add => left.wrapping_add(right),
        Subtract => left.wrapping_sub(right),
        Remainder => {
            if right == 0 || (left == 1u128 << (bits - 1) && right == mask(bits)) {
                return Err(failure(
                    DiagnosticKind::ConstEvaluationTrapped,
                    span,
                    "const division trapped on zero or signed overflow; use a nonzero divisor without overflow",
                ));
            }
            (sl % sr) as u128
        }
        Multiply => {
            let neg = (sl < 0) ^ (sr < 0);
            let mut prod = u256_mul128(sl.unsigned_abs(), sr.unsigned_abs());
            u256_div_pow10_even(&mut prod, scale);
            let q = (u128::from(prod[1]) << 64) | u128::from(prod[0]);
            if neg { q.wrapping_neg() } else { q }
        }
        Divide => {
            if right == 0 {
                return Err(failure(
                    DiagnosticKind::ConstEvaluationTrapped,
                    span,
                    "const division trapped on zero or signed overflow; use a nonzero divisor without overflow",
                ));
            }
            let neg = (sl < 0) ^ (sr < 0);
            let mut num = u256_from128(sl.unsigned_abs());
            u256_mul_pow10(&mut num, scale);
            let q_wide = u256_div128_even(num, sr.unsigned_abs());
            let q = (u128::from(q_wide[1]) << 64) | u128::from(q_wide[0]);
            if neg { q.wrapping_neg() } else { q }
        }
        _ => {
            return Err(failure(
                DiagnosticKind::ConstUnsupportedOperation,
                span,
                "unsupported const fixed-point operation; use a runtime let",
            ));
        }
    };
    Ok(TypedExprKind::Int(result & mask(bits)))
}

fn fixed_cast_to_fixed(raw: u128, from: &Type, to: &Type) -> Result<TypedExprKind, Diagnostic> {
    let (Some((fb, fs)), Some((tb, ts))) = (from.fixed_point_scale(), to.fixed_point_scale())
    else {
        unreachable!()
    };
    let s = signed(raw, fb);
    let neg = s < 0;
    let mag = s.unsigned_abs();
    if mag == 0 {
        return Ok(TypedExprKind::Int(0));
    }
    let mut w = u256_from128(mag);
    let ovf_mul = if ts > fs {
        u256_mul_pow10(&mut w, (ts - fs) as u32)
    } else if ts < fs {
        u256_div_pow10_even(&mut w, (fs - ts) as u32);
        false
    } else {
        false
    };
    let max_mag = (1u128 << (tb - 1)) - u128::from(!neg);
    let mut q = (u128::from(w[1]) << 64) | u128::from(w[0]);
    if ovf_mul || (w[3] | w[2]) != 0 || q > max_mag {
        q = max_mag;
    }
    let res = if neg { q.wrapping_neg() } else { q };
    Ok(TypedExprKind::Int(res & mask(tb)))
}

fn fixed_cast_from_int(
    raw: u128,
    from_bits: u16,
    is_signed: bool,
    to: &Type,
) -> Result<TypedExprKind, Diagnostic> {
    let Some((tb, ts)) = to.fixed_point_scale() else {
        unreachable!()
    };
    let (neg, mag) = if is_signed {
        let s = signed(raw, from_bits);
        (s < 0, s.unsigned_abs())
    } else {
        (false, raw)
    };
    if mag == 0 {
        return Ok(TypedExprKind::Int(0));
    }
    let mut w = u256_from128(mag);
    let ovf_mul = u256_mul_pow10(&mut w, ts as u32);
    let max_mag = (1u128 << (tb - 1)) - u128::from(!neg);
    let mut q = (u128::from(w[1]) << 64) | u128::from(w[0]);
    if ovf_mul || (w[3] | w[2]) != 0 || q > max_mag {
        q = max_mag;
    }
    let res = if neg { q.wrapping_neg() } else { q };
    Ok(TypedExprKind::Int(res & mask(tb)))
}

fn fixed_cast_to_int(
    raw: u128,
    from: &Type,
    to_bits: u16,
    to_signed: bool,
) -> Result<TypedExprKind, Diagnostic> {
    let Some((fb, fs)) = from.fixed_point_scale() else {
        unreachable!()
    };
    let s = signed(raw, fb);
    let neg = s < 0;
    if neg && !to_signed {
        return Ok(TypedExprKind::Int(0));
    }
    let mut w = u256_from128(s.unsigned_abs());
    let mut drop = fs as u32;
    while drop > 9 {
        u256_div_u32(&mut w, 1_000_000_000);
        drop -= 9;
    }
    if drop > 0 {
        u256_div_u32(&mut w, 10u32.pow(drop));
    }
    let maximum = if to_signed {
        (1u128 << (to_bits - 1)) - u128::from(!neg)
    } else {
        mask(to_bits)
    };
    let mut q = (u128::from(w[1]) << 64) | u128::from(w[0]);
    if (w[3] | w[2]) != 0 || q > maximum {
        q = maximum;
    }
    let res = if neg { q.wrapping_neg() } else { q };
    Ok(TypedExprKind::Int(res & mask(to_bits)))
}

fn rational_binary(
    operator: BinaryOp,
    left: (i128, i128),
    right: (i128, i128),
    bits: u16,
    comparing: bool,
    span: Span,
) -> Result<TypedExprKind, Diagnostic> {
    if comparing {
        let ord = crate::numeric::rational_cmp_const(left, right);
        return Ok(TypedExprKind::Bool(comparison(operator, Some(ord))));
    }
    let op = match operator {
        BinaryOp::Add => 0,
        BinaryOp::Subtract => 1,
        BinaryOp::Multiply => 2,
        BinaryOp::Divide => 3,
        BinaryOp::Remainder => 4,
        _ => {
            return Err(failure(
                DiagnosticKind::ConstUnsupportedOperation,
                span,
                "unsupported const rational operation; use a runtime let",
            ));
        }
    };
    match crate::numeric::rational_op_const(bits, left, right, op) {
        Ok(pair) => Ok(TypedExprKind::Rational(Box::new(pair))),
        Err(true) => Err(failure(
            DiagnosticKind::ConstEvaluationTrapped,
            span,
            "const division trapped on zero; use a nonzero divisor",
        )),
        Err(false) => Err(failure(
            DiagnosticKind::ConstEvaluationTrapped,
            span,
            "const rational operation overflowed the symmetric range",
        )),
    }
}

fn rational_approx_u256(num: [u64; 4], den: [u64; 4], max_mag: u128) -> (u128, u128) {
    if num == [0, 0, 0, 0] {
        return (0, 1);
    }
    let cmp256 = |a: &[u64; 4], b: &[u64; 4]| -> std::cmp::Ordering {
        for i in (0..4).rev() {
            if a[i] != b[i] {
                return a[i].cmp(&b[i]);
            }
        }
        std::cmp::Ordering::Equal
    };
    let sub256 = |a: [u64; 4], b: [u64; 4]| -> [u64; 4] {
        let mut out = [0u64; 4];
        let mut brw = 0u64;
        for i in 0..4 {
            let (d1, o1) = a[i].overflowing_sub(b[i]);
            let (d2, o2) = d1.overflowing_sub(brw);
            out[i] = d2;
            brw = u64::from(o1 || o2);
        }
        out
    };
    let bits256 = |a: &[u64; 4]| -> u32 {
        for i in (0..4).rev() {
            if a[i] != 0 {
                return (i as u32) * 64 + (64 - a[i].leading_zeros());
            }
        }
        0
    };
    let shl256 = |a: [u64; 4], s: u32| -> [u64; 4] {
        if s == 0 {
            return a;
        }
        let words = (s / 64) as usize;
        let b = s % 64;
        let mut out = [0u64; 4];
        for i in (0..4).rev() {
            let mut v = if i >= words { a[i - words] } else { 0 };
            if b != 0 && i > words {
                v = (v << b) | (a[i - words - 1] >> (64 - b));
            } else if b != 0 {
                v <<= b;
            }
            out[i] = v;
        }
        out
    };
    let divmod256 = |mut rem: [u64; 4], den_in: [u64; 4]| -> ([u64; 4], [u64; 4]) {
        let mut q = [0u64; 4];
        let rb = bits256(&rem);
        let db = bits256(&den_in);
        if rb < db {
            return (q, rem);
        }
        let dist = rb - db;
        let mut d = shl256(den_in, dist);
        for i in (0..=dist).rev() {
            if cmp256(&rem, &d).is_ge() {
                rem = sub256(rem, d);
                q[(i / 64) as usize] |= 1u64 << (i % 64);
            }
            d = [
                (d[0] >> 1) | (d[1] << 63),
                (d[1] >> 1) | (d[2] << 63),
                (d[2] >> 1) | (d[3] << 63),
                d[3] >> 1,
            ];
        }
        (q, rem)
    };
    let mul256_u128 = |a: [u64; 4], m: u128| -> [u64; 6] {
        let m0 = m as u64;
        let m1 = (m >> 64) as u64;
        let mut out = [0u64; 6];
        for (j, mj) in [(0usize, m0), (1usize, m1)] {
            let mut carry = 0u128;
            for i in 0..4 {
                let p = u128::from(a[i]) * u128::from(mj) + u128::from(out[i + j]) + carry;
                out[i + j] = p as u64;
                carry = p >> 64;
            }
            out[4 + j] = carry as u64;
        }
        out
    };
    let cmp384 = |a: &[u64; 6], b: &[u64; 6]| -> std::cmp::Ordering {
        for i in (0..6).rev() {
            if a[i] != b[i] {
                return a[i].cmp(&b[i]);
            }
        }
        std::cmp::Ordering::Equal
    };
    let sub384 = |a: [u64; 6], b: [u64; 6]| -> [u64; 6] {
        let mut out = [0u64; 6];
        let mut brw = 0u64;
        for i in 0..6 {
            let (d1, o1) = a[i].overflowing_sub(b[i]);
            let (d2, o2) = d1.overflowing_sub(brw);
            out[i] = d2;
            brw = u64::from(o1 || o2);
        }
        out
    };
    let mul384_u128 = |a: [u64; 6], m: u128| -> [u64; 8] {
        let m0 = m as u64;
        let m1 = (m >> 64) as u64;
        let mut out = [0u64; 8];
        for (j, mj) in [(0usize, m0), (1usize, m1)] {
            let mut carry = 0u128;
            for i in 0..6 {
                let p = u128::from(a[i]) * u128::from(mj) + u128::from(out[i + j]) + carry;
                out[i + j] = p as u64;
                carry = p >> 64;
            }
            out[6 + j] = carry as u64;
        }
        out
    };
    let cmp512 = |a: &[u64; 8], b: &[u64; 8]| -> std::cmp::Ordering {
        for i in (0..8).rev() {
            if a[i] != b[i] {
                return a[i].cmp(&b[i]);
            }
        }
        std::cmp::Ordering::Equal
    };
    let num384 = [num[0], num[1], num[2], num[3], 0, 0];
    let max_prod = mul256_u128(den, max_mag);
    if cmp384(&num384, &max_prod).is_ge() {
        return (max_mag, 1);
    }
    let (mut p0, mut q0, mut p1, mut q1) = (0u128, 1u128, 1u128, 0u128);
    let (mut r0, mut r1) = (num, den);
    while r1 != [0, 0, 0, 0] {
        let (a_w, rem) = divmod256(r0, r1);
        let room_q = (max_mag - q0).checked_div(q1).unwrap_or(max_mag);
        let room_p = (max_mag - p0).checked_div(p1).unwrap_or(max_mag);
        let k = room_q.min(room_p);
        let k_w = [k as u64, (k >> 64) as u64, 0, 0];
        if cmp256(&a_w, &k_w).is_gt() {
            if k == 0 {
                return if q1 == 0 { (0, 1) } else { (p1, q1) };
            }
            let p2 = p0 + k * p1;
            let q2 = q0 + k * q1;
            if q1 == 0 {
                let lhs = mul384_u128(mul256_u128(num, q2), 2);
                let rhs = mul384_u128(mul256_u128(den, p2), 1);
                return if cmp512(&lhs, &rhs).is_le() {
                    (0, 1)
                } else {
                    (p2, q2)
                };
            }
            let nq1 = mul256_u128(num, q1);
            let dp1 = mul256_u128(den, p1);
            let diff1 = if cmp384(&nq1, &dp1).is_ge() {
                sub384(nq1, dp1)
            } else {
                sub384(dp1, nq1)
            };
            let nq2 = mul256_u128(num, q2);
            let dp2 = mul256_u128(den, p2);
            let diff2 = if cmp384(&nq2, &dp2).is_ge() {
                sub384(nq2, dp2)
            } else {
                sub384(dp2, nq2)
            };
            let err1 = mul384_u128(diff1, q2);
            let err2 = mul384_u128(diff2, q1);
            return if cmp512(&err1, &err2).is_le() {
                (p1, q1)
            } else {
                (p2, q2)
            };
        }
        let a = (u128::from(a_w[1]) << 64) | u128::from(a_w[0]);
        let (pn, qn) = (p0 + a * p1, q0 + a * q1);
        p0 = p1;
        q0 = q1;
        p1 = pn;
        q1 = qn;
        r0 = r1;
        r1 = rem;
    }
    (p1, q1.max(1))
}

fn rational_cast_to_rational(
    pair: (i128, i128),
    from_bits: u16,
    to_bits: u16,
) -> Result<TypedExprKind, Diagnostic> {
    if to_bits >= from_bits {
        return Ok(TypedExprKind::Rational(Box::new(pair)));
    }
    let (cn, cd) =
        crate::numeric::rational_canonical_checked(from_bits, pair.0, pair.1).unwrap_or((0, 1));
    if cn == 0 {
        return Ok(TypedExprKind::Rational(Box::new((0, 1))));
    }
    let neg = cn < 0;
    let mn = cn.unsigned_abs();
    let md = cd.unsigned_abs();
    let max_mag = crate::numeric::rational_max_mag(to_bits);
    let (p, q) = if mn <= max_mag && md <= max_mag {
        (mn, md)
    } else {
        rational_approx_u256(u256_from128(mn), u256_from128(md), max_mag)
    };
    let sn = if p != 0 && neg {
        -(p as i128)
    } else {
        p as i128
    };
    Ok(TypedExprKind::Rational(Box::new((sn, q as i128))))
}

fn rational_cast_from_int(
    raw: u128,
    from_bits: u16,
    is_signed: bool,
    to_bits: u16,
) -> Result<TypedExprKind, Diagnostic> {
    let (neg, mag) = if is_signed {
        let s = signed(raw, from_bits);
        (s < 0, s.unsigned_abs())
    } else {
        (false, raw)
    };
    if mag == 0 {
        return Ok(TypedExprKind::Rational(Box::new((0, 1))));
    }
    let max_mag = crate::numeric::rational_max_mag(to_bits);
    let clamped = mag.min(max_mag) as i128;
    Ok(TypedExprKind::Rational(Box::new((
        if neg { -clamped } else { clamped },
        1,
    ))))
}

fn rational_cast_to_int(
    pair: (i128, i128),
    to_bits: u16,
    to_signed: bool,
) -> Result<TypedExprKind, Diagnostic> {
    let neg = pair.0 < 0;
    if neg && !to_signed {
        return Ok(TypedExprKind::Int(0));
    }
    let q = pair.0.unsigned_abs() / pair.1.unsigned_abs();
    let maximum = if to_signed {
        (1u128 << (to_bits - 1)) - u128::from(!neg)
    } else {
        mask(to_bits)
    };
    let clamped = q.min(maximum);
    let res = if neg { clamped.wrapping_neg() } else { clamped };
    Ok(TypedExprKind::Int(res & mask(to_bits)))
}

fn rational_cast_from_fixed(
    raw: u128,
    from: &Type,
    to_bits: u16,
) -> Result<TypedExprKind, Diagnostic> {
    let Some((fb, fs)) = from.fixed_point_scale() else {
        unreachable!()
    };
    let s = signed(raw, fb);
    if s == 0 {
        return Ok(TypedExprKind::Rational(Box::new((0, 1))));
    }
    let neg = s < 0;
    let mag = s.unsigned_abs();
    let mut den = u256_from128(1);
    u256_mul_pow10(&mut den, fs as u32);
    let max_mag = crate::numeric::rational_max_mag(to_bits);
    let (p, q) = rational_approx_u256(u256_from128(mag), den, max_mag);
    let sn = if p != 0 && neg {
        -(p as i128)
    } else {
        p as i128
    };
    Ok(TypedExprKind::Rational(Box::new((sn, q as i128))))
}

fn rational_cast_to_fixed(pair: (i128, i128), to: &Type) -> Result<TypedExprKind, Diagnostic> {
    let Some((tb, ts)) = to.fixed_point_scale() else {
        unreachable!()
    };
    if pair.0 == 0 {
        return Ok(TypedExprKind::Int(0));
    }
    let neg = pair.0 < 0;
    let mn = pair.0.unsigned_abs();
    let md = pair.1.unsigned_abs();
    let mut num = u256_from128(mn);
    let max_mag = (1u128 << (tb - 1)) - u128::from(!neg);
    if u256_mul_pow10(&mut num, ts as u32) {
        let res = if neg { max_mag.wrapping_neg() } else { max_mag };
        return Ok(TypedExprKind::Int(res & mask(tb)));
    }
    let q_wide = u256_div128_even(num, md);
    let mut q = (u128::from(q_wide[1]) << 64) | u128::from(q_wide[0]);
    if (q_wide[2] | q_wide[3]) != 0 || q > max_mag {
        q = max_mag;
    }
    let res = if neg { q.wrapping_neg() } else { q };
    Ok(TypedExprKind::Int(res & mask(tb)))
}
