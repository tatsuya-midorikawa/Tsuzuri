//! Compile-time constant expressions and evaluated `const` bindings in type-level positions
//! (`[T; N]`, `Grid<..., N>`, `fix64<S>`, and function const-generic arguments: A45, A49).

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConstScalarValue {
    I64(i64),
    Bool(bool),
}

pub(crate) const NEG_I64_HEAD: &str = "#=neg_i64";
pub(crate) const BOOL_HEAD: &str = "#=bool";
pub(crate) const TRAP_PREFIX: &str = "#=trap:";
pub(crate) const UNARY_PREFIX: &str = "#=u:";
pub(crate) const BINARY_PREFIX: &str = "#=b:";
pub(crate) const IF_HEAD: &str = "#=if";

pub(crate) fn encode_i64(value: i64) -> Type {
    if value >= 0 {
        Type::Length(value as u64)
    } else {
        Type::Application(
            Box::new(Type::Variable(NEG_I64_HEAD.into())),
            vec![Type::Length(value as u64)].into_boxed_slice(),
        )
    }
}

pub(crate) fn encode_bool(value: bool) -> Type {
    Type::Application(
        Box::new(Type::Variable(BOOL_HEAD.into())),
        vec![Type::Length(u64::from(value))].into_boxed_slice(),
    )
}

pub(crate) fn encode_trap(message: &str) -> Type {
    Type::Application(
        Box::new(Type::Variable(format!("{TRAP_PREFIX}{message}"))),
        Box::new([]),
    )
}

pub(crate) fn concrete_i64(ty: &Type) -> Option<i64> {
    match ty {
        Type::Length(bits) if *bits <= i64::MAX as u64 => Some(*bits as i64),
        Type::Application(head, args) if matches!(&**head, Type::Variable(name) if name == NEG_I64_HEAD) => {
            match args.as_ref() {
                [Type::Length(bits)] => Some(*bits as i64),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(crate) fn concrete_bool(ty: &Type) -> Option<bool> {
    match ty {
        Type::Application(head, args) if matches!(&**head, Type::Variable(name) if name == BOOL_HEAD) => {
            match args.as_ref() {
                [Type::Length(bits)] => Some(*bits != 0),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(crate) fn trap_message(ty: &Type) -> Option<&str> {
    match ty {
        Type::Application(head, _) => match &**head {
            Type::Variable(name) => name.strip_prefix(TRAP_PREFIX),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn is_const_app_head(name: &str) -> bool {
    name.starts_with("#=")
}

pub(crate) fn is_const_type(ty: &Type) -> bool {
    match ty {
        Type::Length(_) => true,
        Type::Variable(name) => name.starts_with('#'),
        Type::Application(head, _) => {
            matches!(&**head, Type::Variable(name) if is_const_app_head(name))
        }
        _ => false,
    }
}

/// Whether `ty` is an un-evaluated open constant expression (or trap marker) that must not reach
/// monomorphized codegen as a concrete specialization argument.
pub(crate) fn is_open_const_expr(ty: &Type) -> bool {
    match ty {
        Type::Application(head, _) => match &**head {
            Type::Variable(name) => {
                name.starts_with(UNARY_PREFIX)
                    || name.starts_with(BINARY_PREFIX)
                    || name == IF_HEAD
                    || name.starts_with(TRAP_PREFIX)
            }
            _ => false,
        },
        _ => false,
    }
}

fn unary_code(op: UnaryOp) -> &'static str {
    match op {
        UnaryOp::Negate => "neg",
        UnaryOp::Plus => "plus",
        UnaryOp::BitNot => "bnot",
        UnaryOp::Not => "not",
    }
}

fn unary_from_code(code: &str) -> Option<UnaryOp> {
    Some(match code {
        "neg" => UnaryOp::Negate,
        "plus" => UnaryOp::Plus,
        "bnot" => UnaryOp::BitNot,
        "not" => UnaryOp::Not,
        _ => return None,
    })
}

fn binary_code(op: BinaryOp) -> Option<&'static str> {
    Some(match op {
        BinaryOp::Add => "add",
        BinaryOp::Subtract => "sub",
        BinaryOp::Multiply => "mul",
        BinaryOp::Divide => "div",
        BinaryOp::Remainder => "rem",
        BinaryOp::Power => "pow",
        BinaryOp::BitAnd => "bitand",
        BinaryOp::BitOr => "bitor",
        BinaryOp::BitXor => "bitxor",
        BinaryOp::ShiftLeft => "shl",
        BinaryOp::ShiftRight => "shr",
        BinaryOp::ShiftRightUnsigned => "ushr",
        BinaryOp::Equal => "eq",
        BinaryOp::NotEqual => "ne",
        BinaryOp::Less => "lt",
        BinaryOp::LessEqual => "le",
        BinaryOp::Greater => "gt",
        BinaryOp::GreaterEqual => "ge",
        BinaryOp::And => "land",
        BinaryOp::Or => "lor",
        BinaryOp::Pipe => return None,
    })
}

fn binary_from_code(code: &str) -> Option<BinaryOp> {
    Some(match code {
        "add" => BinaryOp::Add,
        "sub" => BinaryOp::Subtract,
        "mul" => BinaryOp::Multiply,
        "div" => BinaryOp::Divide,
        "rem" => BinaryOp::Remainder,
        "pow" => BinaryOp::Power,
        "bitand" => BinaryOp::BitAnd,
        "bitor" => BinaryOp::BitOr,
        "bitxor" => BinaryOp::BitXor,
        "shl" => BinaryOp::ShiftLeft,
        "shr" => BinaryOp::ShiftRight,
        "ushr" => BinaryOp::ShiftRightUnsigned,
        "eq" => BinaryOp::Equal,
        "ne" => BinaryOp::NotEqual,
        "lt" => BinaryOp::Less,
        "le" => BinaryOp::LessEqual,
        "gt" => BinaryOp::Greater,
        "ge" => BinaryOp::GreaterEqual,
        "land" => BinaryOp::And,
        "lor" => BinaryOp::Or,
        _ => return None,
    })
}

fn binary_symbol(op: BinaryOp) -> &'static str {
    match op {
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
    }
}

/// Evaluates `Application(Variable("#=..."), args)` when its operands are concrete, preserving
/// exact Tsuzuri `i64` two's-complement wrapping, shift masking (`& 63`), division/power trap
/// conditions, and short-circuiting of `&&`, `||`, and `if ... then ... else ...`.
pub(crate) fn eval_apply(head: &Type, arguments: &[Type]) -> Option<Type> {
    let Type::Variable(name) = head else {
        return None;
    };
    if !is_const_app_head(name) {
        return None;
    }
    if name == NEG_I64_HEAD || name == BOOL_HEAD || name.starts_with(TRAP_PREFIX) {
        return None;
    }
    if name == IF_HEAD {
        let [cond, then_ty, else_ty] = arguments else {
            return None;
        };
        if trap_message(cond).is_some() {
            return Some(cond.clone());
        }
        let cond_val = concrete_bool(cond)?;
        return Some(if cond_val {
            then_ty.clone()
        } else {
            else_ty.clone()
        });
    }
    if let Some(code) = name.strip_prefix(UNARY_PREFIX) {
        let op = unary_from_code(code)?;
        let [arg] = arguments else {
            return None;
        };
        if trap_message(arg).is_some() {
            return Some(arg.clone());
        }
        return match op {
            UnaryOp::Negate => Some(encode_i64(concrete_i64(arg)?.wrapping_neg())),
            UnaryOp::Plus => Some(encode_i64(concrete_i64(arg)?)),
            UnaryOp::BitNot => Some(encode_i64(!concrete_i64(arg)?)),
            UnaryOp::Not => Some(encode_bool(!concrete_bool(arg)?)),
        };
    }
    if let Some(code) = name.strip_prefix(BINARY_PREFIX) {
        let op = binary_from_code(code)?;
        let [left, right] = arguments else {
            return None;
        };
        if trap_message(left).is_some() {
            return Some(left.clone());
        }
        match op {
            BinaryOp::And => {
                let lb = concrete_bool(left)?;
                if !lb {
                    return Some(encode_bool(false));
                }
                if trap_message(right).is_some() {
                    return Some(right.clone());
                }
                return Some(encode_bool(concrete_bool(right)?));
            }
            BinaryOp::Or => {
                let lb = concrete_bool(left)?;
                if lb {
                    return Some(encode_bool(true));
                }
                if trap_message(right).is_some() {
                    return Some(right.clone());
                }
                return Some(encode_bool(concrete_bool(right)?));
            }
            _ => {}
        }
        if trap_message(right).is_some() {
            return Some(right.clone());
        }
        if matches!(
            op,
            BinaryOp::Equal
                | BinaryOp::NotEqual
                | BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual
        ) && let (Some(lb), Some(rb)) = (concrete_bool(left), concrete_bool(right))
        {
            let res = match op {
                BinaryOp::Equal => lb == rb,
                BinaryOp::NotEqual => lb != rb,
                BinaryOp::Less => !lb & rb,
                BinaryOp::LessEqual => lb <= rb,
                BinaryOp::Greater => lb & !rb,
                BinaryOp::GreaterEqual => lb >= rb,
                _ => unreachable!(),
            };
            return Some(encode_bool(res));
        }
        let l = concrete_i64(left)?;
        let r = concrete_i64(right)?;
        return Some(eval_i64_binary(op, l, r));
    }
    None
}

fn eval_i64_binary(op: BinaryOp, l: i64, r: i64) -> Type {
    match op {
        BinaryOp::Add => encode_i64(l.wrapping_add(r)),
        BinaryOp::Subtract => encode_i64(l.wrapping_sub(r)),
        BinaryOp::Multiply => encode_i64(l.wrapping_mul(r)),
        BinaryOp::Divide | BinaryOp::Remainder => {
            if r == 0 || (l == i64::MIN && r == -1) {
                encode_trap(
                    "const division trapped on zero or signed overflow; use a nonzero divisor without overflow",
                )
            } else if op == BinaryOp::Divide {
                encode_i64(l / r)
            } else {
                encode_i64(l % r)
            }
        }
        BinaryOp::Power => {
            if r < 0 {
                encode_trap(
                    "const power trapped on a negative exponent; use a nonnegative exponent",
                )
            } else {
                let (mut base, mut exp, mut prod) = (l, r as u64, 1i64);
                while exp != 0 {
                    if exp & 1 == 1 {
                        prod = prod.wrapping_mul(base);
                    }
                    exp >>= 1;
                    base = base.wrapping_mul(base);
                }
                encode_i64(prod)
            }
        }
        BinaryOp::BitAnd => encode_i64(l & r),
        BinaryOp::BitOr => encode_i64(l | r),
        BinaryOp::BitXor => encode_i64(l ^ r),
        BinaryOp::ShiftLeft => encode_i64(l.wrapping_shl((r as u32) & 63)),
        BinaryOp::ShiftRight => encode_i64(l.wrapping_shr((r as u32) & 63)),
        BinaryOp::ShiftRightUnsigned => {
            encode_i64(((l as u64).wrapping_shr((r as u32) & 63)) as i64)
        }
        BinaryOp::Equal => encode_bool(l == r),
        BinaryOp::NotEqual => encode_bool(l != r),
        BinaryOp::Less => encode_bool(l < r),
        BinaryOp::LessEqual => encode_bool(l <= r),
        BinaryOp::Greater => encode_bool(l > r),
        BinaryOp::GreaterEqual => encode_bool(l >= r),
        BinaryOp::And | BinaryOp::Or | BinaryOp::Pipe => unreachable!(),
    }
}

pub(crate) fn display_const_app(
    head: &Type,
    arguments: &[Type],
    names: &dyn DeclarationNames,
) -> Option<String> {
    let Type::Variable(name) = head else {
        return None;
    };
    if !is_const_app_head(name) {
        return None;
    }
    if name == NEG_I64_HEAD
        && let [Type::Length(bits)] = arguments
    {
        return Some((*bits as i64).to_string());
    }
    if name == BOOL_HEAD
        && let [Type::Length(bits)] = arguments
    {
        return Some(if *bits != 0 { "true" } else { "false" }.to_owned());
    }
    if name.starts_with(TRAP_PREFIX) {
        return Some("<trapped const>".to_owned());
    }
    if name == IF_HEAD
        && let [cond, then_ty, else_ty] = arguments
    {
        return Some(format!(
            "(if {} then {} else {})",
            cond.display_with(names),
            then_ty.display_with(names),
            else_ty.display_with(names)
        ));
    }
    if let Some(code) = name.strip_prefix(UNARY_PREFIX)
        && let Some(op) = unary_from_code(code)
        && let [arg] = arguments
    {
        let prefix = match op {
            UnaryOp::Negate => "-",
            UnaryOp::Plus => "+",
            UnaryOp::BitNot => "~~~",
            UnaryOp::Not => "!",
        };
        return Some(format!("({prefix}{})", arg.display_with(names)));
    }
    if let Some(code) = name.strip_prefix(BINARY_PREFIX)
        && let Some(op) = binary_from_code(code)
        && let [left, right] = arguments
    {
        return Some(format!(
            "({} {} {})",
            left.display_with(names),
            binary_symbol(op),
            right.display_with(names)
        ));
    }
    None
}

pub(crate) fn to_type_expr(
    head: &Type,
    arguments: &[Type],
    types: &TypeContext<'_>,
    span: Span,
) -> Option<TypeExprKind> {
    let Type::Variable(name) = head else {
        return None;
    };
    if !is_const_app_head(name) {
        return None;
    }
    let expr = to_expr(head, arguments, types, span)?;
    Some(TypeExprKind::ConstExpr(Box::new(expr)))
}

fn to_expr_part(ty: &Type, types: &TypeContext<'_>, span: Span) -> Option<Expr> {
    match ty {
        Type::Length(n) => Some(Expr {
            kind: ExprKind::Integer(*n as u128, None),
            span,
            depth: 1,
        }),
        Type::Variable(name) => {
            let clean = name
                .strip_prefix("#?")
                .or_else(|| name.strip_prefix('#'))
                .unwrap_or(name);
            Some(Expr {
                kind: ExprKind::Name(Ident {
                    text: clean.to_owned(),
                    span,
                    provenance: Provenance::Generated,
                }),
                span,
                depth: 1,
            })
        }
        Type::Application(head, args) => to_expr(head, args, types, span),
        _ => None,
    }
}

fn to_expr(head: &Type, arguments: &[Type], types: &TypeContext<'_>, span: Span) -> Option<Expr> {
    let Type::Variable(name) = head else {
        return None;
    };
    if name == NEG_I64_HEAD
        && let [Type::Length(bits)] = arguments
    {
        let val = *bits as i64;
        let mag = val.unsigned_abs() as u128;
        return Some(Expr {
            kind: ExprKind::Unary(
                UnaryOp::Negate,
                Box::new(Expr {
                    kind: ExprKind::Integer(mag, None),
                    span,
                    depth: 1,
                }),
            ),
            span,
            depth: 2,
        });
    }
    if name == BOOL_HEAD
        && let [Type::Length(bits)] = arguments
    {
        return Some(Expr {
            kind: ExprKind::Bool(*bits != 0),
            span,
            depth: 1,
        });
    }
    if name == IF_HEAD
        && let [c, t, e] = arguments
    {
        return Some(Expr {
            kind: ExprKind::If {
                condition: Box::new(to_expr_part(c, types, span)?),
                then_branch: Box::new(to_expr_part(t, types, span)?),
                else_branch: Box::new(to_expr_part(e, types, span)?),
            },
            span,
            depth: 2,
        });
    }
    if let Some(code) = name.strip_prefix(UNARY_PREFIX)
        && let Some(op) = unary_from_code(code)
        && let [arg] = arguments
    {
        return Some(Expr {
            kind: ExprKind::Unary(op, Box::new(to_expr_part(arg, types, span)?)),
            span,
            depth: 2,
        });
    }
    if let Some(code) = name.strip_prefix(BINARY_PREFIX)
        && let Some(op) = binary_from_code(code)
        && let [left, right] = arguments
    {
        return Some(Expr {
            kind: ExprKind::Binary(
                op,
                Box::new(to_expr_part(left, types, span)?),
                Box::new(to_expr_part(right, types, span)?),
            ),
            span,
            depth: 2,
        });
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExpectedConstSort {
    I64,
    Bool,
}

fn expr_qualified_name(expr: &Expr) -> Option<(String, Span)> {
    match &expr.kind {
        ExprKind::Name(ident) | ExprKind::QualifiedFunction(ident) => {
            Some((ident.text.clone(), ident.span))
        }
        ExprKind::Field(_, _) => {
            let (path, _) = expression_path(expr)?;
            Some((path, expr.span))
        }
        _ => None,
    }
}

pub(crate) fn scalar_to_expr(value: ConstScalarValue, span: Span) -> Expr {
    match value {
        ConstScalarValue::I64(n) if n >= 0 => Expr {
            kind: ExprKind::Integer(n as u128, None),
            span,
            depth: 1,
        },
        ConstScalarValue::I64(n) => Expr {
            kind: ExprKind::Unary(
                UnaryOp::Negate,
                Box::new(Expr {
                    kind: ExprKind::Integer(u128::from(n.unsigned_abs()), None),
                    span,
                    depth: 1,
                }),
            ),
            span,
            depth: 2,
        },
        ConstScalarValue::Bool(b) => Expr {
            kind: ExprKind::Bool(b),
            span,
            depth: 1,
        },
    }
}

/// GD82: replaces qualified and unqualified constant names inside a type-level `ConstExpr`
/// with their evaluated literals in `module`, without descending into replacements.
pub(super) fn substitute_constants(expr: &mut Expr, module: &str, names: &Names) {
    substitute_constants_except(expr, module, names, &BTreeSet::new());
}

/// Replaces qualified and unqualified constant names inside `expr` with their evaluated literals
/// in `module`, skipping any unqualified name (or field base) present in `shadowed` (such as a
/// refinement binder or an active alias's const parameter).
pub(super) fn substitute_constants_except(
    expr: &mut Expr,
    module: &str,
    names: &Names,
    shadowed: &BTreeSet<String>,
) {
    expr.visit_mut(&mut |node| {
        if let ExprKind::Name(ident) = &node.kind
            && shadowed.contains(&ident.text)
        {
            return false;
        }
        if let ExprKind::Field(base, _) = &node.kind
            && let ExprKind::Name(ident) = &base.kind
            && shadowed.contains(&ident.text)
        {
            return false;
        }
        if let Some((name, span)) = expr_qualified_name(node)
            && let Some((_, Some(value))) = names.const_scalar(module, &name, span)
        {
            *node = scalar_to_expr(value, span);
            return false;
        }
        true
    });
}

/// Resolves a type-level constant expression `expr` (expected to produce `sort`: `I64` or `Bool`)
/// into either a concrete `Type` (`Length`, `#=neg_i64`, `#=bool`) or an open `Type::Application`
/// over `#N` / `#?B` parameters.
pub(super) fn resolve_expr_in_type(
    expr: &Expr,
    sort: ExpectedConstSort,
    module: &str,
    names: &Names,
    depth: usize,
) -> Result<Type, Diagnostic> {
    resolve_expr_in_type_mode(expr, sort, module, names, depth, true)
}

pub(super) fn resolve_expr_in_type_mode(
    expr: &Expr,
    sort: ExpectedConstSort,
    module: &str,
    names: &Names,
    depth: usize,
    allow_implicit: bool,
) -> Result<Type, Diagnostic> {
    if depth > MAX_NESTING {
        return Err(Diagnostic::of(
            DiagnosticKind::SyntaxNestingTooDeep,
            format!("syntax nesting exceeds {MAX_NESTING}"),
            expr.span,
        ));
    }
    let result = match &expr.kind {
        ExprKind::Block { bindings, result } if bindings.is_empty() => {
            resolve_expr_in_type_mode(result, sort, module, names, depth + 1, allow_implicit)
        }
        ExprKind::WideInteger(_) => {
            if sort != ExpectedConstSort::I64 {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeMismatch,
                    "expected a 'bool' constant expression, found an integer literal",
                    expr.span,
                ));
            }
            Err(Diagnostic::of(
                DiagnosticKind::IntegerLiteralOutOfRange,
                "integer literal is out of range for 'i64'",
                expr.span,
            ))
        }
        ExprKind::Integer(mag, suffix) => {
            if sort != ExpectedConstSort::I64 {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeMismatch,
                    "expected a 'bool' constant expression, found an integer literal",
                    expr.span,
                ));
            }
            if suffix.as_deref().is_some_and(|s| s != "i64") {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidLengthConstant,
                    "a constant integer in type position must have type 'i64'",
                    expr.span,
                ));
            }
            let Ok(v) = i64::try_from(*mag) else {
                return Err(Diagnostic::of(
                    DiagnosticKind::IntegerLiteralOutOfRange,
                    "integer literal is out of range for 'i64'",
                    expr.span,
                ));
            };
            Ok(encode_i64(v))
        }
        ExprKind::Bool(b) => {
            if sort != ExpectedConstSort::Bool {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidLengthConstant,
                    "expected an 'i64' constant expression, found 'bool'",
                    expr.span,
                ));
            }
            Ok(encode_bool(*b))
        }
        ExprKind::Unary(UnaryOp::Negate, inner)
            if matches!(
                &inner.kind,
                ExprKind::Integer(mag, suffix)
                    if *mag == (1u128 << 63) && suffix.as_deref().is_none_or(|s| s == "i64")
            ) =>
        {
            if sort != ExpectedConstSort::I64 {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeMismatch,
                    "expected a 'bool' constant expression, found an 'i64' expression",
                    expr.span,
                ));
            }
            Ok(encode_i64(i64::MIN))
        }
        ExprKind::Unary(op, inner) => {
            let (inner_sort, out_sort) = match op {
                UnaryOp::Negate | UnaryOp::Plus | UnaryOp::BitNot => {
                    (ExpectedConstSort::I64, ExpectedConstSort::I64)
                }
                UnaryOp::Not => (ExpectedConstSort::Bool, ExpectedConstSort::Bool),
            };
            if out_sort != sort {
                return Err(sort_mismatch(sort, expr.span));
            }
            let inner_ty = resolve_expr_in_type_mode(
                inner,
                inner_sort,
                module,
                names,
                depth + 1,
                allow_implicit,
            )?;
            let head = Type::Variable(format!("{UNARY_PREFIX}{}", unary_code(*op)));
            Ok(higher_kinds::apply(head, vec![inner_ty].into_boxed_slice()))
        }
        ExprKind::Call(callee, args)
            if args.len() == 1
                && matches!(&callee.kind, ExprKind::Name(id) if id.text == "not") =>
        {
            if sort != ExpectedConstSort::Bool {
                return Err(sort_mismatch(sort, expr.span));
            }
            let inner_ty = resolve_expr_in_type_mode(
                &args[0],
                ExpectedConstSort::Bool,
                module,
                names,
                depth + 1,
                allow_implicit,
            )?;
            let head = Type::Variable(format!("{UNARY_PREFIX}not"));
            Ok(higher_kinds::apply(head, vec![inner_ty].into_boxed_slice()))
        }
        ExprKind::Binary(BinaryOp::Pipe, left, right) => {
            if let ExprKind::Name(id) = &right.kind
                && id.text == "not"
            {
                let call = Expr {
                    kind: ExprKind::Call(right.clone(), vec![(**left).clone()]),
                    span: expr.span,
                    depth: expr.depth,
                };
                return resolve_expr_in_type_mode(
                    &call,
                    sort,
                    module,
                    names,
                    depth + 1,
                    allow_implicit,
                );
            }
            Err(Diagnostic::of(
                DiagnosticKind::InvalidLengthConstant,
                "unsupported operation in type-level constant expression; bind complex computations to a top-level 'const'",
                expr.span,
            ))
        }
        ExprKind::Binary(op, left, right) => {
            let Some(code) = binary_code(*op) else {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidLengthConstant,
                    "unsupported operator in type-level constant expression",
                    expr.span,
                ));
            };
            match op {
                BinaryOp::Add
                | BinaryOp::Subtract
                | BinaryOp::Multiply
                | BinaryOp::Divide
                | BinaryOp::Remainder
                | BinaryOp::Power
                | BinaryOp::BitAnd
                | BinaryOp::BitOr
                | BinaryOp::BitXor
                | BinaryOp::ShiftLeft
                | BinaryOp::ShiftRight
                | BinaryOp::ShiftRightUnsigned => {
                    if sort != ExpectedConstSort::I64 {
                        return Err(sort_mismatch(sort, expr.span));
                    }
                    let l = resolve_expr_in_type_mode(
                        left,
                        ExpectedConstSort::I64,
                        module,
                        names,
                        depth + 1,
                        allow_implicit,
                    )?;
                    let r = resolve_expr_in_type_mode(
                        right,
                        ExpectedConstSort::I64,
                        module,
                        names,
                        depth + 1,
                        allow_implicit,
                    )?;
                    let head = Type::Variable(format!("{BINARY_PREFIX}{code}"));
                    Ok(higher_kinds::apply(head, vec![l, r].into_boxed_slice()))
                }
                BinaryOp::And | BinaryOp::Or => {
                    if sort != ExpectedConstSort::Bool {
                        return Err(sort_mismatch(sort, expr.span));
                    }
                    let l = resolve_expr_in_type_mode(
                        left,
                        ExpectedConstSort::Bool,
                        module,
                        names,
                        depth + 1,
                        allow_implicit,
                    )?;
                    let r = resolve_expr_in_type_mode(
                        right,
                        ExpectedConstSort::Bool,
                        module,
                        names,
                        depth + 1,
                        allow_implicit,
                    )?;
                    let head = Type::Variable(format!("{BINARY_PREFIX}{code}"));
                    Ok(higher_kinds::apply(head, vec![l, r].into_boxed_slice()))
                }
                BinaryOp::Equal
                | BinaryOp::NotEqual
                | BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual => {
                    if sort != ExpectedConstSort::Bool {
                        return Err(sort_mismatch(sort, expr.span));
                    }
                    let (l, r) = if let Ok(l_int) = resolve_expr_in_type_mode(
                        left,
                        ExpectedConstSort::I64,
                        module,
                        names,
                        depth + 1,
                        allow_implicit,
                    ) {
                        let r_int = resolve_expr_in_type_mode(
                            right,
                            ExpectedConstSort::I64,
                            module,
                            names,
                            depth + 1,
                            allow_implicit,
                        )?;
                        (l_int, r_int)
                    } else {
                        let l_bool = resolve_expr_in_type_mode(
                            left,
                            ExpectedConstSort::Bool,
                            module,
                            names,
                            depth + 1,
                            allow_implicit,
                        )?;
                        let r_bool = resolve_expr_in_type_mode(
                            right,
                            ExpectedConstSort::Bool,
                            module,
                            names,
                            depth + 1,
                            allow_implicit,
                        )?;
                        (l_bool, r_bool)
                    };
                    let head = Type::Variable(format!("{BINARY_PREFIX}{code}"));
                    Ok(higher_kinds::apply(head, vec![l, r].into_boxed_slice()))
                }
                BinaryOp::Pipe => unreachable!(),
            }
        }
        ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let cond = resolve_expr_in_type_mode(
                condition,
                ExpectedConstSort::Bool,
                module,
                names,
                depth + 1,
                allow_implicit,
            )?;
            let then_ty = resolve_expr_in_type_mode(
                then_branch,
                sort,
                module,
                names,
                depth + 1,
                allow_implicit,
            )?;
            let else_ty = resolve_expr_in_type_mode(
                else_branch,
                sort,
                module,
                names,
                depth + 1,
                allow_implicit,
            )?;
            let head = Type::Variable(IF_HEAD.into());
            Ok(higher_kinds::apply(
                head,
                vec![cond, then_ty, else_ty].into_boxed_slice(),
            ))
        }
        _ => {
            if let Some((name, span)) = expr_qualified_name(expr) {
                resolve_named_const_or_param_mode(&name, sort, module, names, span, allow_implicit)
            } else {
                Err(Diagnostic::of(
                    DiagnosticKind::InvalidLengthConstant,
                    "unsupported expression in type-level constant; use literals, 'const' names, const parameters, or integer/boolean operators, or bind complex computations to a top-level 'const'",
                    expr.span,
                ))
            }
        }
    }?;
    if depth == 0 && trap_message(&result).is_some() {
        let span = find_trap_span(expr, module, names, allow_implicit, 1);
        check_immediate_trap(&result, span)?;
    }
    Ok(result)
}

/// Walks a trapping constant expression in evaluation order (short-circuiting `&&`, `||`, and
/// `if`) to point `E1026` at the first operator that trapped.
fn find_trap_span(
    expr: &Expr,
    module: &str,
    names: &Names,
    allow_implicit: bool,
    depth: usize,
) -> Span {
    if depth > MAX_NESTING {
        return expr.span;
    }
    let eval = |sub: &Expr, sub_sort: ExpectedConstSort| {
        resolve_expr_in_type_mode(sub, sub_sort, module, names, depth + 1, allow_implicit).ok()
    };
    match &expr.kind {
        ExprKind::Block { bindings, result } if bindings.is_empty() => {
            find_trap_span(result, module, names, allow_implicit, depth + 1)
        }
        ExprKind::Unary(op, inner) => {
            let inner_sort = match op {
                UnaryOp::Not => ExpectedConstSort::Bool,
                _ => ExpectedConstSort::I64,
            };
            if eval(inner, inner_sort).is_some_and(|ty| trap_message(&ty).is_some()) {
                find_trap_span(inner, module, names, allow_implicit, depth + 1)
            } else {
                expr.span
            }
        }
        ExprKind::Call(callee, args)
            if args.len() == 1
                && matches!(&callee.kind, ExprKind::Name(id) if id.text == "not") =>
        {
            if eval(&args[0], ExpectedConstSort::Bool).is_some_and(|ty| trap_message(&ty).is_some())
            {
                find_trap_span(&args[0], module, names, allow_implicit, depth + 1)
            } else {
                expr.span
            }
        }
        ExprKind::Binary(BinaryOp::Pipe, left, right) if matches!(&right.kind, ExprKind::Name(id) if id.text == "not") => {
            if eval(left, ExpectedConstSort::Bool).is_some_and(|ty| trap_message(&ty).is_some()) {
                find_trap_span(left, module, names, allow_implicit, depth + 1)
            } else {
                expr.span
            }
        }
        ExprKind::Binary(op, left, right) => {
            let (left_sort, right_sort) = match op {
                BinaryOp::And | BinaryOp::Or => (ExpectedConstSort::Bool, ExpectedConstSort::Bool),
                BinaryOp::Equal
                | BinaryOp::NotEqual
                | BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual => {
                    if eval(left, ExpectedConstSort::I64).is_some() {
                        (ExpectedConstSort::I64, ExpectedConstSort::I64)
                    } else {
                        (ExpectedConstSort::Bool, ExpectedConstSort::Bool)
                    }
                }
                _ => (ExpectedConstSort::I64, ExpectedConstSort::I64),
            };
            if let Some(l) = eval(left, left_sort) {
                if trap_message(&l).is_some() {
                    return find_trap_span(left, module, names, allow_implicit, depth + 1);
                }
                if matches!(op, BinaryOp::And) && concrete_bool(&l) == Some(false) {
                    return expr.span;
                }
                if matches!(op, BinaryOp::Or) && concrete_bool(&l) == Some(true) {
                    return expr.span;
                }
            }
            if eval(right, right_sort).is_some_and(|r| trap_message(&r).is_some()) {
                find_trap_span(right, module, names, allow_implicit, depth + 1)
            } else {
                expr.span
            }
        }
        ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            if let Some(cond) = eval(condition, ExpectedConstSort::Bool) {
                if trap_message(&cond).is_some() {
                    return find_trap_span(condition, module, names, allow_implicit, depth + 1);
                }
                match concrete_bool(&cond) {
                    Some(true) => {
                        return find_trap_span(
                            then_branch,
                            module,
                            names,
                            allow_implicit,
                            depth + 1,
                        );
                    }
                    Some(false) => {
                        return find_trap_span(
                            else_branch,
                            module,
                            names,
                            allow_implicit,
                            depth + 1,
                        );
                    }
                    None => {}
                }
            }
            expr.span
        }
        _ => expr.span,
    }
}

fn sort_mismatch(expected: ExpectedConstSort, span: Span) -> Diagnostic {
    match expected {
        ExpectedConstSort::I64 => Diagnostic::of(
            DiagnosticKind::InvalidLengthConstant,
            "expected an 'i64' constant expression, found 'bool'",
            span,
        ),
        ExpectedConstSort::Bool => Diagnostic::of(
            DiagnosticKind::TypeMismatch,
            "expected a 'bool' constant expression, found 'i64'",
            span,
        ),
    }
}

pub(crate) fn check_immediate_trap(ty: &Type, span: Span) -> Result<(), Diagnostic> {
    if let Some(msg) = trap_message(ty) {
        return Err(Diagnostic::of(
            DiagnosticKind::ConstEvaluationTrapped,
            msg.to_owned(),
            span,
        ));
    }
    Ok(())
}

pub(super) fn resolve_named_const_or_param_mode(
    name: &str,
    sort: ExpectedConstSort,
    module: &str,
    names: &Names,
    span: Span,
    allow_implicit: bool,
) -> Result<Type, Diagnostic> {
    if let Some(stripped) = name.strip_prefix("#?") {
        if sort != ExpectedConstSort::Bool {
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidLengthConstant,
                format!("const parameter '{stripped}' has type 'bool', expected 'i64'"),
                span,
            ));
        }
        return Ok(Type::Variable(name.to_owned()));
    }
    if let Some(stripped) = name.strip_prefix('#') {
        if sort != ExpectedConstSort::I64 {
            return Err(Diagnostic::of(
                DiagnosticKind::TypeMismatch,
                format!("const parameter '{stripped}' has type 'i64', expected 'bool'"),
                span,
            ));
        }
        return Ok(Type::Variable(name.to_owned()));
    }
    match names.const_scalar(module, name, span) {
        Some((_, Some(ConstScalarValue::I64(val)))) => {
            if sort != ExpectedConstSort::I64 {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeMismatch,
                    format!("constant '{name}' has type 'i64', expected 'bool'"),
                    span,
                ));
            }
            Ok(encode_i64(val))
        }
        Some((_, Some(ConstScalarValue::Bool(val)))) => {
            if sort != ExpectedConstSort::Bool {
                return Err(Diagnostic::of(
                    DiagnosticKind::InvalidLengthConstant,
                    format!(
                        "constant '{name}' cannot be a length; a length constant must have type 'i64'"
                    ),
                    span,
                ));
            }
            Ok(encode_bool(val))
        }
        Some((_, None)) => {
            let expected_ty = match sort {
                ExpectedConstSort::I64 => "i64",
                ExpectedConstSort::Bool => "bool",
            };
            Err(Diagnostic::of(
                DiagnosticKind::InvalidLengthConstant,
                format!(
                    "constant '{name}' cannot be used here; expected a compile-time constant of type '{expected_ty}'"
                ),
                span,
            ))
        }
        None if crate::numeric::primitive(name).is_some()
            || crate::numeric::fixed_point_bits(name).is_some()
            || name == "bigint"
            || names.named_type(module, name, span).is_ok() =>
        {
            Err(Diagnostic::of(
                DiagnosticKind::TypeUsedAsLength,
                format!("expected a length, found the type '{name}'"),
                span,
            ))
        }
        None if allow_implicit && !name.contains(['.', ':']) => match sort {
            ExpectedConstSort::I64 => Ok(Type::Variable(format!("#{name}"))),
            ExpectedConstSort::Bool => Ok(Type::Variable(format!("#?{name}"))),
        },
        None => Err(Diagnostic::of(
            DiagnosticKind::UnknownLengthConstant,
            format!(
                "unknown constant '{name}'; expected a literal, a 'const' binding, or a const parameter"
            ),
            span,
        )),
    }
}

/// Binds any declared `#N` / `#?B` parameters from `params` inside `ty` so scoped const parameters
/// take precedence over module-level constants and resolve in both `i64` and `bool` positions.
pub(crate) fn bind_scoped_const_params(ty: &mut TypeExpr, params: &[String], in_const_pos: bool) {
    if !params.iter().any(|p| p.starts_with('#')) {
        return;
    }
    match &mut ty.kind {
        TypeExprKind::Named(name) if in_const_pos => {
            if params
                .iter()
                .any(|p| p.strip_prefix("#?") == Some(name.as_str()))
            {
                ty.kind = TypeExprKind::Variable(format!("#?{name}"));
            } else if params
                .iter()
                .any(|p| p.strip_prefix('#') == Some(name.as_str()))
            {
                ty.kind = TypeExprKind::Variable(format!("#{name}"));
            }
        }
        TypeExprKind::ConstExpr(expr) => {
            expr.visit_mut(&mut |sub| {
                if let ExprKind::Name(ident) = &mut sub.kind {
                    if params
                        .iter()
                        .any(|p| p.strip_prefix("#?") == Some(ident.text.as_str()))
                    {
                        ident.text = format!("#?{}", ident.text);
                    } else if params
                        .iter()
                        .any(|p| p.strip_prefix('#') == Some(ident.text.as_str()))
                    {
                        ident.text = format!("#{}", ident.text);
                    }
                }
                true
            });
        }
        TypeExprKind::FixedArray(elem, len) => {
            bind_scoped_const_params(elem, params, false);
            bind_scoped_const_params(len, params, true);
        }
        TypeExprKind::Apply(_, args) => {
            for arg in args.iter_mut() {
                bind_scoped_const_params(arg, params, true);
            }
        }
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner) => bind_scoped_const_params(inner, params, false),
        TypeExprKind::Tuple(items) => {
            for item in items.iter_mut() {
                bind_scoped_const_params(item, params, in_const_pos);
            }
        }
        TypeExprKind::AnonymousUnion(items) => {
            for item in items.iter_mut() {
                bind_scoped_const_params(item, params, false);
            }
        }
        TypeExprKind::Function(ps, ret) => {
            for p in ps.iter_mut() {
                bind_scoped_const_params(p, params, false);
            }
            bind_scoped_const_params(ret, params, false);
        }
        _ => {}
    }
}

/// Resolves an explicit `::<...>` const argument `arg` for `sort` (`I64` or `Bool`).
pub(super) fn resolve_const_arg(
    arg: &TypeExpr,
    sort: ExpectedConstSort,
    module: &str,
    names: &Names,
) -> Result<Type, Diagnostic> {
    let resolved = match &arg.kind {
        TypeExprKind::Length(bits) => {
            if sort != ExpectedConstSort::I64 {
                return Err(Diagnostic::of(
                    DiagnosticKind::TypeMismatch,
                    "expected a 'bool' const argument, found an integer literal",
                    arg.span,
                ));
            }
            let Ok(v) = i64::try_from(*bits) else {
                return Err(Diagnostic::of(
                    DiagnosticKind::IntegerLiteralOutOfRange,
                    "integer literal is out of range for 'i64'",
                    arg.span,
                ));
            };
            encode_i64(v)
        }
        TypeExprKind::Variable(name) if name.starts_with('#') => {
            resolve_named_const_or_param_mode(name, sort, module, names, arg.span, false)?
        }
        TypeExprKind::Named(name) => {
            resolve_named_const_or_param_mode(name, sort, module, names, arg.span, false)?
        }
        TypeExprKind::ConstExpr(expr) => {
            resolve_expr_in_type_mode(expr, sort, module, names, 0, false)?
        }
        TypeExprKind::Tuple(factors) if factors.len() >= 2 && sort == ExpectedConstSort::I64 => {
            let mut acc = resolve_const_arg(&factors[0], sort, module, names)?;
            for factor in &factors[1..] {
                let rhs = resolve_const_arg(factor, sort, module, names)?;
                acc = higher_kinds::apply(
                    Type::Variable("#=b:mul".into()),
                    vec![acc, rhs].into_boxed_slice(),
                );
            }
            acc
        }
        _ => {
            let expected_ty = match sort {
                ExpectedConstSort::I64 => "i64",
                ExpectedConstSort::Bool => "bool",
            };
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidLengthConstant,
                format!("expected a compile-time '{expected_ty}' constant expression"),
                arg.span,
            ));
        }
    };
    check_immediate_trap(&resolved, arg.span)?;
    Ok(resolved)
}

/// Validates any evaluated constant lengths / traps inside `ty`.
pub(crate) fn validate_evaluated_lengths(ty: &Type, span: Span) -> Result<(), Diagnostic> {
    if let Some(msg) = trap_message(ty) {
        return Err(Diagnostic::of(
            DiagnosticKind::ConstEvaluationTrapped,
            msg.to_owned(),
            span,
        ));
    }
    match ty {
        Type::FixedArray(element, length) => {
            if let Some(msg) = trap_message(length) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ConstEvaluationTrapped,
                    msg.to_owned(),
                    span,
                ));
            }
            if let Some(val) = concrete_i64(length) {
                if val < 0 {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InvalidLengthConstant,
                        format!(
                            "fixed array length evaluates to {val}, which is negative; a fixed array length must be at least 0"
                        ),
                        span,
                    ));
                }
                if (val as u64) > MAX_FIXED_ARRAY_LENGTH {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FixedArrayTooLong,
                        format!(
                            "fixed array length {val} exceeds {MAX_FIXED_ARRAY_LENGTH} elements; use '[T]' for larger arrays"
                        ),
                        span,
                    ));
                }
            } else if let Type::Length(n) = **length
                && n > MAX_FIXED_ARRAY_LENGTH
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::FixedArrayTooLong,
                    format!(
                        "fixed array length {n} exceeds {MAX_FIXED_ARRAY_LENGTH} elements; use '[T]' for larger arrays"
                    ),
                    span,
                ));
            }
            validate_evaluated_lengths(element, span)
        }
        Type::FixedPoint(bits, scale) => {
            if let Some(msg) = trap_message(scale) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ConstEvaluationTrapped,
                    msg.to_owned(),
                    span,
                ));
            }
            let max_s = crate::numeric::fixed_point_max_scale(*bits);
            if let Some(val) = concrete_i64(scale) {
                if val < 0 || (val as u64) > max_s {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FixedPointScaleOutOfRange,
                        format!(
                            "scale {val} is out of range for fix{bits}<S>; expected S in 0..={max_s}"
                        ),
                        span,
                    ));
                }
            } else if let Type::Length(s) = **scale
                && s > max_s
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::FixedPointScaleOutOfRange,
                    format!(
                        "scale {s} is out of range for fix{bits}<S>; expected S in 0..={max_s}"
                    ),
                    span,
                ));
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
        | Type::Reference(inner, _) => validate_evaluated_lengths(inner, span),
        Type::Tuple(elements) => elements
            .iter()
            .try_for_each(|el| validate_evaluated_lengths(el, span)),
        Type::Function(parameters, result) => {
            parameters
                .iter()
                .try_for_each(|p| validate_evaluated_lengths(p, span))?;
            validate_evaluated_lengths(result, span)
        }
        Type::Record(_, args) | Type::Union(_, args) => args
            .iter()
            .try_for_each(|a| validate_evaluated_lengths(a, span)),
        Type::Application(head, args) => {
            validate_evaluated_lengths(head, span)?;
            args.iter()
                .try_for_each(|a| validate_evaluated_lengths(a, span))
        }
        Type::Partial(partial) => partial
            .trailing
            .iter()
            .try_for_each(|a| validate_evaluated_lengths(a, span)),
        _ => Ok(()),
    }
}

/// Exact scalar byte stride of `element` inside `[T; N]`. For composite types, returns `None` so
/// the caller uses its recursive layout/stack estimator.
pub(crate) fn fixed_scalar_stride(element: &Type) -> Option<usize> {
    Some(match element {
        Type::Integer(bits, _)
        | Type::Binary(bits)
        | Type::Decimal(bits)
        | Type::FixedPoint(bits, _) => usize::from(*bits).div_ceil(8),
        Type::Bool | Type::Unit => 1,
        Type::Char => 2,
        Type::Utf8Char => 4,
        _ => return None,
    })
}

fn bump_alias_nodes(nodes: &mut usize, span: Span) -> Result<(), Diagnostic> {
    *nodes += 1;
    if *nodes > MAX_ALIAS_EXPANSION_NODES {
        return Err(Diagnostic::of(
            DiagnosticKind::TypeAliasExpansionLimit,
            "type alias expansion exceeds the compiler limit; simplify the aliases",
            span,
        ));
    }
    Ok(())
}

fn type_expr_to_length_expr(
    arg: &TypeExpr,
    expr_span: Span,
    provenance: Provenance,
    nodes: &mut usize,
    count_leaf: bool,
) -> Result<Expr, Diagnostic> {
    match &arg.kind {
        TypeExprKind::Length(n) => {
            if count_leaf {
                bump_alias_nodes(nodes, arg.span)?;
            }
            Ok(Expr {
                kind: ExprKind::Integer(*n as u128, None),
                span: expr_span,
                depth: 0,
            })
        }
        TypeExprKind::Named(target) => {
            if count_leaf {
                bump_alias_nodes(nodes, arg.span)?;
            }
            Ok(Expr {
                kind: ExprKind::Name(Ident {
                    text: target.clone(),
                    span: expr_span,
                    provenance,
                }),
                span: expr_span,
                depth: 0,
            })
        }
        TypeExprKind::Variable(name) if name.starts_with('#') => {
            if count_leaf {
                bump_alias_nodes(nodes, arg.span)?;
            }
            Ok(Expr {
                kind: ExprKind::Name(Ident {
                    text: name.clone(),
                    span: arg.span,
                    provenance,
                }),
                span: arg.span,
                depth: 0,
            })
        }
        TypeExprKind::ConstExpr(inner) => {
            if count_leaf {
                bump_alias_nodes(nodes, arg.span)?;
            }
            Ok((**inner).clone())
        }
        TypeExprKind::Tuple(factors) if factors.len() >= 2 => {
            let mut acc =
                type_expr_to_length_expr(&factors[0], factors[0].span, provenance, nodes, true)?;
            for factor in &factors[1..] {
                let rhs = type_expr_to_length_expr(factor, factor.span, provenance, nodes, true)?;
                bump_alias_nodes(nodes, arg.span)?;
                let depth = acc.depth.max(rhs.depth) + 1;
                acc = Expr {
                    kind: ExprKind::Binary(BinaryOp::Multiply, Box::new(acc), Box::new(rhs)),
                    span: arg.span,
                    depth,
                };
            }
            Ok(acc)
        }
        _ => Err(Diagnostic::of(
            DiagnosticKind::ExpectedLength,
            "expected a length, such as '3', an 'i64' constant, '(N + 1)', or a length parameter 'N'",
            arg.span,
        )),
    }
}

/// Substitutes type-alias length parameters (`#N -> TypeExpr`) inside a parenthesized `ConstExpr`.
pub(crate) fn substitute_alias_in_expr(
    expr: &mut Expr,
    substitutions: &BTreeMap<String, TypeExpr>,
    nodes: &mut usize,
) -> Result<(), Diagnostic> {
    if let ExprKind::Name(ident) = &expr.kind
        && let Some(arg) = substitutions
            .get(&format!("#{}", ident.text))
            .or_else(|| substitutions.get(&format!("#?{}", ident.text)))
    {
        *expr = type_expr_to_length_expr(arg, expr.span, ident.provenance, nodes, false)?;
        return Ok(());
    }
    match &mut expr.kind {
        ExprKind::Unary(_, inner)
        | ExprKind::Cast(inner, _)
        | ExprKind::Field(inner, _)
        | ExprKind::Dereference(inner, _) => {
            substitute_alias_in_expr(inner, substitutions, nodes)?;
        }
        ExprKind::Binary(_, left, right) => {
            substitute_alias_in_expr(left, substitutions, nodes)?;
            substitute_alias_in_expr(right, substitutions, nodes)?;
        }
        ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            substitute_alias_in_expr(condition, substitutions, nodes)?;
            substitute_alias_in_expr(then_branch, substitutions, nodes)?;
            substitute_alias_in_expr(else_branch, substitutions, nodes)?;
        }
        ExprKind::Call(callee, args) => {
            substitute_alias_in_expr(callee, substitutions, nodes)?;
            for arg in args {
                substitute_alias_in_expr(arg, substitutions, nodes)?;
            }
        }
        ExprKind::Block { bindings, result } if bindings.is_empty() => {
            substitute_alias_in_expr(result, substitutions, nodes)?;
        }
        _ => {}
    }
    Ok(())
}

/// Visits every `const` referenced inside `expr` in `module`, calling `on_const(id, span)`.
pub(super) fn visit_referenced_const_spans_excluding(
    expr: &Expr,
    module: &str,
    names: &Names,
    excluded: &BTreeSet<String>,
    on_const: &mut impl FnMut(usize, Span),
) {
    expr.visit(&mut |sub| {
        if let Some((name, span)) = expr_qualified_name(sub)
            && !excluded.contains(&name)
            && let Some((id, _)) = names.const_scalar(module, &name, span)
        {
            on_const(id, span);
        }
    });
}

pub(super) fn visit_referenced_const_spans(
    expr: &Expr,
    module: &str,
    names: &Names,
    on_const: &mut impl FnMut(usize, Span),
) {
    let empty = BTreeSet::new();
    visit_referenced_const_spans_excluding(expr, module, names, &empty, on_const);
}

/// Visits every `const` referenced inside `expr` in `module`, calling `on_const(id)`.
pub(super) fn visit_referenced_consts(
    expr: &Expr,
    module: &str,
    names: &Names,
    on_const: &mut impl FnMut(usize),
) {
    visit_referenced_const_spans(expr, module, names, &mut |id, _| on_const(id));
}

// ---- Pre-evaluation of top-level `const` bindings referenced in type-level positions ----

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PreDepNode {
    Const(usize),
    ConstDef(String, String),
    TypeDecl(String, String),
}

enum FastEvalOutcome {
    Val(ConstScalarValue),
    Defer,
}

fn declared_scalar_sort(ty: &TypeExpr) -> Option<ExpectedConstSort> {
    match &ty.kind {
        TypeExprKind::Named(name) if name == "i64" => Some(ExpectedConstSort::I64),
        TypeExprKind::Named(name) if name == "bool" => Some(ExpectedConstSort::Bool),
        _ => None,
    }
}

fn has_i64_operand(
    expr: &Expr,
    module: &str,
    const_by_id: &BTreeMap<usize, (String, ConstDecl)>,
    names: &Names,
    depth: usize,
) -> bool {
    if depth > MAX_NESTING {
        return false;
    }
    match &expr.kind {
        ExprKind::Block { bindings, result } if bindings.is_empty() => {
            has_i64_operand(result, module, const_by_id, names, depth + 1)
        }
        ExprKind::Integer(_, suffix) => suffix.as_deref() == Some("i64"),
        ExprKind::Unary(UnaryOp::Negate | UnaryOp::Plus | UnaryOp::BitNot, inner) => {
            has_i64_operand(inner, module, const_by_id, names, depth + 1)
        }
        ExprKind::Binary(
            BinaryOp::Add
            | BinaryOp::Subtract
            | BinaryOp::Multiply
            | BinaryOp::Divide
            | BinaryOp::Remainder
            | BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
            | BinaryOp::ShiftLeft
            | BinaryOp::ShiftRight
            | BinaryOp::ShiftRightUnsigned
            | BinaryOp::Power,
            left,
            right,
        ) => {
            has_i64_operand(left, module, const_by_id, names, depth + 1)
                || has_i64_operand(right, module, const_by_id, names, depth + 1)
        }
        ExprKind::If {
            then_branch,
            else_branch,
            ..
        } => {
            has_i64_operand(then_branch, module, const_by_id, names, depth + 1)
                || has_i64_operand(else_branch, module, const_by_id, names, depth + 1)
        }
        _ => expr_qualified_name(expr)
            .and_then(|(qname, span)| names.const_scalar(module, &qname, span))
            .and_then(|(dep_id, _)| const_by_id.get(&dep_id))
            .is_some_and(|(_, dep_decl)| {
                declared_scalar_sort(&dep_decl.ty) == Some(ExpectedConstSort::I64)
            }),
    }
}

fn fast_eval_expr(
    expr: &Expr,
    expected: Option<ExpectedConstSort>,
    module: &str,
    const_by_id: &BTreeMap<usize, (String, ConstDecl)>,
    names: &Names,
    active: &mut BTreeSet<usize>,
    depth: usize,
) -> Result<FastEvalOutcome, Diagnostic> {
    if depth > MAX_NESTING {
        return Ok(FastEvalOutcome::Defer);
    }
    match &expr.kind {
        ExprKind::Block { bindings, result } if bindings.is_empty() => fast_eval_expr(
            result,
            expected,
            module,
            const_by_id,
            names,
            active,
            depth + 1,
        ),
        ExprKind::WideInteger(_) => Ok(FastEvalOutcome::Defer),
        ExprKind::Integer(mag, suffix) => {
            if expected == Some(ExpectedConstSort::Bool) {
                return Ok(FastEvalOutcome::Defer);
            }
            if suffix.as_deref().is_some_and(|s| s != "i64") {
                return Ok(FastEvalOutcome::Defer);
            }
            let Ok(v) = i64::try_from(*mag) else {
                return Ok(FastEvalOutcome::Defer);
            };
            Ok(FastEvalOutcome::Val(ConstScalarValue::I64(v)))
        }
        ExprKind::Bool(b) => {
            if expected == Some(ExpectedConstSort::I64) {
                return Ok(FastEvalOutcome::Defer);
            }
            Ok(FastEvalOutcome::Val(ConstScalarValue::Bool(*b)))
        }
        ExprKind::Unary(UnaryOp::Negate, inner)
            if matches!(
                &inner.kind,
                ExprKind::Integer(mag, suffix)
                    if *mag == (1u128 << 63) && suffix.as_deref().is_none_or(|s| s == "i64")
            ) =>
        {
            if expected == Some(ExpectedConstSort::Bool) {
                return Ok(FastEvalOutcome::Defer);
            }
            Ok(FastEvalOutcome::Val(ConstScalarValue::I64(i64::MIN)))
        }
        ExprKind::Unary(op, inner) => {
            let sub_expected = match op {
                UnaryOp::Negate | UnaryOp::Plus | UnaryOp::BitNot => Some(ExpectedConstSort::I64),
                UnaryOp::Not => Some(ExpectedConstSort::Bool),
            };
            let FastEvalOutcome::Val(v) = fast_eval_expr(
                inner,
                sub_expected,
                module,
                const_by_id,
                names,
                active,
                depth + 1,
            )?
            else {
                return Ok(FastEvalOutcome::Defer);
            };
            match (op, v) {
                (UnaryOp::Negate, ConstScalarValue::I64(n)) => Ok(FastEvalOutcome::Val(
                    ConstScalarValue::I64(n.wrapping_neg()),
                )),
                (UnaryOp::Plus, ConstScalarValue::I64(n)) => {
                    Ok(FastEvalOutcome::Val(ConstScalarValue::I64(n)))
                }
                (UnaryOp::BitNot, ConstScalarValue::I64(n)) => {
                    Ok(FastEvalOutcome::Val(ConstScalarValue::I64(!n)))
                }
                (UnaryOp::Not, ConstScalarValue::Bool(b)) => {
                    Ok(FastEvalOutcome::Val(ConstScalarValue::Bool(!b)))
                }
                _ => Ok(FastEvalOutcome::Defer),
            }
        }
        ExprKind::Binary(op, left, right) if *op != BinaryOp::Pipe => match op {
            BinaryOp::And | BinaryOp::Or => {
                let FastEvalOutcome::Val(ConstScalarValue::Bool(lb)) = fast_eval_expr(
                    left,
                    Some(ExpectedConstSort::Bool),
                    module,
                    const_by_id,
                    names,
                    active,
                    depth + 1,
                )?
                else {
                    return Ok(FastEvalOutcome::Defer);
                };
                if *op == BinaryOp::And && !lb {
                    return Ok(FastEvalOutcome::Val(ConstScalarValue::Bool(false)));
                }
                if *op == BinaryOp::Or && lb {
                    return Ok(FastEvalOutcome::Val(ConstScalarValue::Bool(true)));
                }
                let FastEvalOutcome::Val(ConstScalarValue::Bool(rb)) = fast_eval_expr(
                    right,
                    Some(ExpectedConstSort::Bool),
                    module,
                    const_by_id,
                    names,
                    active,
                    depth + 1,
                )?
                else {
                    return Ok(FastEvalOutcome::Defer);
                };
                Ok(FastEvalOutcome::Val(ConstScalarValue::Bool(rb)))
            }
            BinaryOp::Equal
            | BinaryOp::NotEqual
            | BinaryOp::Less
            | BinaryOp::LessEqual
            | BinaryOp::Greater
            | BinaryOp::GreaterEqual => {
                if !has_i64_operand(left, module, const_by_id, names, depth + 1)
                    && !has_i64_operand(right, module, const_by_id, names, depth + 1)
                {
                    return Ok(FastEvalOutcome::Defer);
                }
                let lv = fast_eval_expr(left, None, module, const_by_id, names, active, depth + 1)?;
                let rv =
                    fast_eval_expr(right, None, module, const_by_id, names, active, depth + 1)?;
                match (lv, rv) {
                    (
                        FastEvalOutcome::Val(ConstScalarValue::I64(l)),
                        FastEvalOutcome::Val(ConstScalarValue::I64(r)),
                    ) => {
                        let ty = eval_i64_binary(*op, l, r);
                        check_immediate_trap(&ty, expr.span)?;
                        Ok(FastEvalOutcome::Val(ConstScalarValue::Bool(
                            concrete_bool(&ty).unwrap(),
                        )))
                    }
                    _ => Ok(FastEvalOutcome::Defer),
                }
            }
            _ => {
                let FastEvalOutcome::Val(ConstScalarValue::I64(l)) = fast_eval_expr(
                    left,
                    Some(ExpectedConstSort::I64),
                    module,
                    const_by_id,
                    names,
                    active,
                    depth + 1,
                )?
                else {
                    return Ok(FastEvalOutcome::Defer);
                };
                let FastEvalOutcome::Val(ConstScalarValue::I64(r)) = fast_eval_expr(
                    right,
                    Some(ExpectedConstSort::I64),
                    module,
                    const_by_id,
                    names,
                    active,
                    depth + 1,
                )?
                else {
                    return Ok(FastEvalOutcome::Defer);
                };
                let ty = eval_i64_binary(*op, l, r);
                check_immediate_trap(&ty, expr.span)?;
                Ok(FastEvalOutcome::Val(ConstScalarValue::I64(
                    concrete_i64(&ty).unwrap(),
                )))
            }
        },
        ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let FastEvalOutcome::Val(ConstScalarValue::Bool(c)) = fast_eval_expr(
                condition,
                Some(ExpectedConstSort::Bool),
                module,
                const_by_id,
                names,
                active,
                depth + 1,
            )?
            else {
                return Ok(FastEvalOutcome::Defer);
            };
            let chosen = if c { then_branch } else { else_branch };
            fast_eval_expr(
                chosen,
                expected,
                module,
                const_by_id,
                names,
                active,
                depth + 1,
            )
        }
        _ => {
            let Some((qname, span)) = expr_qualified_name(expr) else {
                return Ok(FastEvalOutcome::Defer);
            };
            let Some((dep_id, cached)) = names.const_scalar(module, &qname, span) else {
                return Ok(FastEvalOutcome::Defer);
            };
            if let Some(val) = cached {
                return Ok(FastEvalOutcome::Val(val));
            }
            if !active.insert(dep_id) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ConstCycle,
                    "cyclic const definition; break the cycle or make one value a function",
                    span,
                ));
            }
            let res = if let Some((dep_mod, dep_decl)) = const_by_id.get(&dep_id)
                && let Some(dep_sort) = declared_scalar_sort(&dep_decl.ty)
            {
                fast_eval_expr(
                    &dep_decl.value,
                    Some(dep_sort),
                    dep_mod,
                    const_by_id,
                    names,
                    active,
                    depth + 1,
                )
            } else {
                Ok(FastEvalOutcome::Defer)
            };
            active.remove(&dep_id);
            res
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConstPos {
    None,
    Required,
    Ambiguous,
}

#[derive(Default)]
struct TypeConstRefs {
    referenced: Vec<(usize, Span)>,
    ambiguous: Vec<(usize, Span)>,
}

fn collect_type_const_refs(
    ty: &TypeExpr,
    module: &str,
    names: &Names,
    pos: ConstPos,
    out: &mut TypeConstRefs,
) {
    match &ty.kind {
        TypeExprKind::Named(name) if pos != ConstPos::None => {
            if let Some((id, _)) = names.const_scalar(module, name, ty.span) {
                if pos == ConstPos::Ambiguous && names.named_type(module, name, ty.span).is_ok() {
                    out.ambiguous.push((id, ty.span));
                } else {
                    out.referenced.push((id, ty.span));
                }
            }
        }
        TypeExprKind::ConstExpr(expr) => {
            visit_referenced_consts(expr, module, names, &mut |id| {
                out.referenced.push((id, expr.span));
            });
        }
        TypeExprKind::FixedArray(elem, len) => {
            collect_type_const_refs(elem, module, names, ConstPos::None, out);
            collect_type_const_refs(len, module, names, ConstPos::Required, out);
        }
        TypeExprKind::Apply(_, args) => {
            for arg in args {
                collect_type_const_refs(arg, module, names, ConstPos::Ambiguous, out);
            }
        }
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner) => {
            collect_type_const_refs(inner, module, names, ConstPos::None, out);
        }
        TypeExprKind::Tuple(items) => {
            for item in items {
                collect_type_const_refs(item, module, names, pos, out);
            }
        }
        TypeExprKind::AnonymousUnion(items) => {
            for item in items {
                collect_type_const_refs(item, module, names, ConstPos::None, out);
            }
        }
        TypeExprKind::Function(params, ret) => {
            for p in params {
                collect_type_const_refs(p, module, names, ConstPos::None, out);
            }
            collect_type_const_refs(ret, module, names, ConstPos::None, out);
        }
        _ => {}
    }
}

fn collect_constraint_const_refs(
    constraint: &ConstraintExpr,
    module: &str,
    names: &Names,
    out: &mut TypeConstRefs,
) {
    let ConstraintExpr {
        name,
        ty,
        extra_args,
    } = constraint;
    collect_type_const_refs(ty, module, names, ConstPos::None, out);
    for extra in extra_args {
        collect_type_const_refs(extra, module, names, ConstPos::None, out);
    }
    if let ConstraintName::Function(_, Some(fn_ty)) = name {
        collect_type_const_refs(fn_ty, module, names, ConstPos::None, out);
    }
}

fn visit_pattern_types(pat: &Pattern, on_type: &mut impl FnMut(&TypeExpr)) {
    match &pat.kind {
        PatternKind::Annotated(inner, ty) => {
            on_type(ty);
            visit_pattern_types(inner, on_type);
        }
        PatternKind::TypeTest(ty, _, _) => on_type(ty),
        PatternKind::Apply(_, items)
        | PatternKind::Tuple(items)
        | PatternKind::Array(items)
        | PatternKind::List(items) => {
            for item in items {
                visit_pattern_types(item, on_type);
            }
        }
        PatternKind::ArrayRest(rest) => {
            for item in rest.prefix.iter().chain(&rest.suffix) {
                visit_pattern_types(item, on_type);
            }
        }
        PatternKind::Cons(left, right)
        | PatternKind::Or(left, right)
        | PatternKind::And(left, right) => {
            visit_pattern_types(left, on_type);
            visit_pattern_types(right, on_type);
        }
        PatternKind::Record(_, fields) => {
            for f in fields {
                visit_pattern_types(&f.pattern, on_type);
            }
        }
        PatternKind::As(inner, _) => visit_pattern_types(inner, on_type),
        PatternKind::Argument(_, Some(inner)) => visit_pattern_types(inner, on_type),
        _ => {}
    }
}

fn visit_computation_types(block: &ComputationBlock, on_type: &mut impl FnMut(&TypeExpr)) {
    for stmt in &block.statements {
        match &stmt.kind {
            ComputationStatementKind::Let(b, _) => {
                if let Some(ty) = &b.annotation {
                    on_type(ty);
                }
                if let Some((pat, _)) = b.pattern.as_deref() {
                    visit_pattern_types(pat, on_type);
                }
            }
            ComputationStatementKind::LetAnd(bs) => {
                for b in bs {
                    if let Some(ty) = &b.annotation {
                        on_type(ty);
                    }
                    if let Some((pat, _)) = b.pattern.as_deref() {
                        visit_pattern_types(pat, on_type);
                    }
                }
            }
            ComputationStatementKind::Match(_, arms) => {
                for arm in arms {
                    visit_pattern_types(&arm.pattern, on_type);
                    visit_computation_types(&arm.body, on_type);
                }
            }
            ComputationStatementKind::If(_, yes, no) => {
                visit_computation_types(yes, on_type);
                if let Some(no) = no {
                    visit_computation_types(no, on_type);
                }
            }
            ComputationStatementKind::IfLet(il) => {
                visit_pattern_types(&il.pattern, on_type);
                visit_computation_types(&il.then_branch, on_type);
                if let Some(no) = &il.else_branch {
                    visit_computation_types(no, on_type);
                }
            }
            ComputationStatementKind::For(pat, _, body) => {
                visit_pattern_types(pat, on_type);
                visit_computation_types(body, on_type);
            }
            ComputationStatementKind::While(_, body) => {
                visit_computation_types(body, on_type);
            }
            ComputationStatementKind::WhileLet(wl) => {
                visit_pattern_types(&wl.pattern, on_type);
                visit_computation_types(&wl.body, on_type);
            }
            ComputationStatementKind::Do(_)
            | ComputationStatementKind::Operation(_, _)
            | ComputationStatementKind::Expression(_) => {}
        }
    }
}

fn visit_expr_types(expr: &Expr, on_type: &mut impl FnMut(&TypeExpr, ConstPos)) {
    expr.visit(&mut |sub| match &sub.kind {
        ExprKind::Cast(_, ty) => on_type(ty, ConstPos::None),
        ExprKind::NewArray(ty, _, _) | ExprKind::NewList(ty, _, _) => on_type(ty, ConstPos::None),
        ExprKind::TypeApply(_, args) => {
            for arg in args {
                on_type(arg, ConstPos::Ambiguous);
            }
        }
        ExprKind::Block { bindings, .. } => {
            for b in bindings {
                if let Some(ty) = &b.annotation {
                    on_type(ty, ConstPos::None);
                }
                if let Some((pat, _)) = b.pattern.as_deref() {
                    visit_pattern_types(pat, &mut |t| on_type(t, ConstPos::None));
                }
            }
        }
        ExprKind::ArenaCyclic(cyclic) => {
            for (_, ann, _) in &cyclic.bindings {
                if let Some(ty) = ann {
                    on_type(ty, ConstPos::None);
                }
            }
        }
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                visit_pattern_types(&arm.pattern, &mut |t| on_type(t, ConstPos::None));
            }
        }
        ExprKind::Try(handled) => {
            for arm in &handled.arms {
                visit_pattern_types(&arm.pattern, &mut |t| on_type(t, ConstPos::None));
            }
        }
        ExprKind::IfLet(if_let) => {
            visit_pattern_types(&if_let.pattern, &mut |t| on_type(t, ConstPos::None));
        }
        ExprKind::WhileLet(while_let) => {
            visit_pattern_types(&while_let.pattern, &mut |t| on_type(t, ConstPos::None));
        }
        ExprKind::For { pattern, .. } => {
            visit_pattern_types(pattern, &mut |t| on_type(t, ConstPos::None));
        }
        ExprKind::Computation(_, block) => {
            visit_computation_types(block, &mut |t| on_type(t, ConstPos::None));
        }
        _ => {}
    });
}

fn collect_expr_type_const_refs(
    expr: &Expr,
    module: &str,
    names: &Names,
    scoped_const_params: &[String],
    out: &mut TypeConstRefs,
) {
    visit_expr_types(expr, &mut |ty, pos| {
        if scoped_const_params.is_empty() {
            collect_type_const_refs(ty, module, names, pos, out);
        } else {
            let mut bound = ty.clone();
            bind_scoped_const_params(&mut bound, scoped_const_params, pos != ConstPos::None);
            collect_type_const_refs(&bound, module, names, pos, out);
        }
    });
}

/// Evaluates all non-literal `const` declarations (`i64` or `bool`) that are referenced in any
/// type-level position across `modules`, populating `names.const_scalars` before type aliases,
/// records, unions, and function signatures are resolved.
pub(super) fn pre_evaluate_type_constants(
    modules: &[ModuleInput<'_>],
    declarations: &[(String, crate::syntax::FunctionDecl)],
    const_by_id: &BTreeMap<usize, (String, ConstDecl)>,
    names: &mut Names,
) -> Result<(), Diagnostic> {
    let mut refs = TypeConstRefs::default();
    let mut decl_offset = 0usize;
    for module in modules {
        let mod_fn_count = module.program.functions.len();
        let mod_decl_start = decl_offset;
        decl_offset += mod_fn_count;
        if module.origin == ModuleOrigin::Std {
            continue;
        }
        let m = module.name;
        for alias in &module.program.type_aliases {
            collect_type_const_refs(&alias.target, m, names, ConstPos::None, &mut refs);
        }
        for record in &module.program.records {
            for field in &record.fields {
                collect_type_const_refs(&field.ty, m, names, ConstPos::None, &mut refs);
            }
        }
        for union in &module.program.unions {
            for case in &union.cases {
                if let Some(payload) = &case.payload {
                    collect_type_const_refs(payload, m, names, ConstPos::None, &mut refs);
                }
            }
        }
        for class in &module.program.classes {
            let ClassDecl {
                doc: _,
                name: _,
                variable: _,
                kind: _,
                superclasses,
                methods,
                defaults,
            } = class;
            for constraint in superclasses {
                collect_constraint_const_refs(constraint, m, names, &mut refs);
            }
            for method in methods {
                for p in &method.parameters {
                    collect_type_const_refs(p, m, names, ConstPos::None, &mut refs);
                }
                collect_type_const_refs(&method.result, m, names, ConstPos::None, &mut refs);
                for constraint in &method.constraints {
                    collect_constraint_const_refs(constraint, m, names, &mut refs);
                }
            }
            for default in defaults {
                collect_expr_type_const_refs(&default.body, m, names, &[], &mut refs);
            }
        }
        for inst in &module.program.instances {
            let InstanceDecl {
                class: _,
                ty,
                extra_args,
                constraints,
                methods,
            } = inst;
            collect_type_const_refs(ty, m, names, ConstPos::None, &mut refs);
            for extra in extra_args {
                collect_type_const_refs(extra, m, names, ConstPos::None, &mut refs);
            }
            for constraint in constraints {
                collect_constraint_const_refs(constraint, m, names, &mut refs);
            }
            for method in methods {
                collect_expr_type_const_refs(&method.body, m, names, &[], &mut refs);
            }
        }
        for ext in &module.program.externs {
            for p in &ext.parameters {
                collect_type_const_refs(p, m, names, ConstPos::None, &mut refs);
            }
            collect_type_const_refs(&ext.result, m, names, ConstPos::None, &mut refs);
            for constraint in &ext.constraints {
                collect_constraint_const_refs(constraint, m, names, &mut refs);
            }
        }
        for iface in &module.program.extern_interfaces {
            for method in &iface.methods {
                for p in &method.parameters {
                    collect_type_const_refs(p, m, names, ConstPos::None, &mut refs);
                }
                collect_type_const_refs(&method.result, m, names, ConstPos::None, &mut refs);
            }
        }
        for class in &module.program.extern_classes {
            for member in &class.members {
                for p in &member.parameters {
                    collect_type_const_refs(p, m, names, ConstPos::None, &mut refs);
                }
                collect_type_const_refs(&member.result, m, names, ConstPos::None, &mut refs);
            }
        }
        for category in &module.program.extern_categories {
            for member in &category.members {
                for p in &member.parameters {
                    collect_type_const_refs(p, m, names, ConstPos::None, &mut refs);
                }
                collect_type_const_refs(&member.result, m, names, ConstPos::None, &mut refs);
            }
        }
        for protocol in &module.program.extern_protocols {
            for member in &protocol.members {
                for p in &member.parameters {
                    collect_type_const_refs(p, m, names, ConstPos::None, &mut refs);
                }
                collect_type_const_refs(&member.result, m, names, ConstPos::None, &mut refs);
            }
        }
        for (_, func) in &declarations[mod_decl_start..mod_decl_start + mod_fn_count] {
            let FunctionDecl {
                doc: _,
                name: _,
                type_parameters,
                regions: _,
                recursion: _,
                visibility: _,
                exported: _,
                constant: _,
                pure: _,
                parameters,
                result,
                constraints,
                body,
                contracts,
            } = func;
            let scoped_const_params: Vec<String> = type_parameters
                .iter()
                .map(|ident| ident.text.clone())
                .filter(|name| name.starts_with('#'))
                .collect();
            for p in parameters {
                collect_type_const_refs(&p.ty, m, names, ConstPos::None, &mut refs);
            }
            collect_type_const_refs(result, m, names, ConstPos::None, &mut refs);
            for c in constraints {
                collect_constraint_const_refs(c, m, names, &mut refs);
            }
            collect_expr_type_const_refs(body, m, names, &scoped_const_params, &mut refs);
            for clause in contracts {
                collect_expr_type_const_refs(
                    &clause.condition,
                    m,
                    names,
                    &scoped_const_params,
                    &mut refs,
                );
            }
        }
        for constant in &module.program.constants {
            collect_type_const_refs(&constant.ty, m, names, ConstPos::None, &mut refs);
            collect_expr_type_const_refs(&constant.value, m, names, &[], &mut refs);
        }
        for test in &module.program.tests {
            collect_expr_type_const_refs(&test.body, m, names, &[], &mut refs);
        }
        for bench in &module.program.benches {
            collect_expr_type_const_refs(&bench.body, m, names, &[], &mut refs);
        }
        if let Some(entry) = &module.program.entry {
            collect_expr_type_const_refs(entry, m, names, &[], &mut refs);
        }
    }
    refs.referenced
        .retain(|(id, _)| !names.const_scalars.contains_key(id));
    refs.ambiguous
        .retain(|(id, _)| !names.const_scalars.contains_key(id));
    if !refs.referenced.is_empty() {
        let mut deferred = Vec::new();
        for (id, use_span) in refs.referenced {
            if names.const_scalars.contains_key(&id) {
                continue;
            }
            let Some((c_mod, c_decl)) = const_by_id.get(&id).cloned() else {
                continue;
            };
            let Some(sort) = declared_scalar_sort(&c_decl.ty) else {
                // Non-scalar / non-i64-or-bool const: leave `None` in `const_scalars` so `resolve_length`
                // reports `InvalidLengthConstant`, while still checking cycles if needed.
                continue;
            };
            let mut active = BTreeSet::from([id]);
            match fast_eval_expr(
                &c_decl.value,
                Some(sort),
                &c_mod,
                const_by_id,
                names,
                &mut active,
                0,
            )? {
                FastEvalOutcome::Val(val) => {
                    names.const_scalars.insert(id, val);
                }
                FastEvalOutcome::Defer => {
                    deferred.push((id, use_span));
                }
            }
        }
        if !deferred.is_empty() {
            evaluate_deferred_via_subcheck(modules, declarations, const_by_id, names, &deferred)?;
        }
    }

    // Names in type/const-arg positions that also resolve as types are tried best-effort: if
    // evaluation fails, leave them absent so a true type reference succeeds and a true const use
    // still reports E1005.
    for (id, use_span) in refs.ambiguous {
        if names.const_scalars.contains_key(&id) {
            continue;
        }
        let Some((c_mod, c_decl)) = const_by_id.get(&id).cloned() else {
            continue;
        };
        let Some(sort) = declared_scalar_sort(&c_decl.ty) else {
            continue;
        };
        let mut active = BTreeSet::from([id]);
        match fast_eval_expr(
            &c_decl.value,
            Some(sort),
            &c_mod,
            const_by_id,
            names,
            &mut active,
            0,
        ) {
            Ok(FastEvalOutcome::Val(val)) => {
                names.const_scalars.insert(id, val);
            }
            Ok(FastEvalOutcome::Defer) => {
                let _ = evaluate_deferred_via_subcheck(
                    modules,
                    declarations,
                    const_by_id,
                    names,
                    &[(id, use_span)],
                );
            }
            Err(_) => {}
        }
    }
    Ok(())
}

fn collect_type_decl_deps(
    ty: &TypeExpr,
    module: &str,
    modules: &[ModuleInput<'_>],
    names: &Names,
    in_length_pos: bool,
    out: &mut Vec<(PreDepNode, Span)>,
) {
    match &ty.kind {
        TypeExprKind::Named(name) if in_length_pos => {
            if let Some((id, _)) = names.const_scalar(module, name, ty.span) {
                out.push((PreDepNode::Const(id), ty.span));
            }
            if let Some(node) = resolve_type_decl_node(module, name, modules, names) {
                out.push((node, ty.span));
            }
        }
        TypeExprKind::Named(name) => {
            if let Some(node) = resolve_type_decl_node(module, name, modules, names) {
                out.push((node, ty.span));
            }
        }
        TypeExprKind::ConstExpr(expr) => {
            visit_referenced_consts(expr, module, names, &mut |id| {
                out.push((PreDepNode::Const(id), expr.span))
            });
        }
        TypeExprKind::FixedArray(elem, len) => {
            collect_type_decl_deps(elem, module, modules, names, false, out);
            collect_type_decl_deps(len, module, modules, names, true, out);
        }
        TypeExprKind::Apply(head, args) => {
            if let Some(node) = resolve_type_decl_node(module, &head.text, modules, names) {
                out.push((node, head.span));
            }
            for arg in args {
                collect_type_decl_deps(arg, module, modules, names, true, out);
            }
        }
        TypeExprKind::Regions(inner, _)
        | TypeExprKind::Quantified(_, inner)
        | TypeExprKind::Array(inner)
        | TypeExprKind::ArrayView(inner)
        | TypeExprKind::List(inner)
        | TypeExprKind::Reference(inner, _)
        | TypeExprKind::Own(inner)
        | TypeExprKind::Mut(inner)
        | TypeExprKind::Pure(inner) => {
            collect_type_decl_deps(inner, module, modules, names, false, out);
        }
        TypeExprKind::Tuple(items) => {
            for item in items {
                collect_type_decl_deps(item, module, modules, names, in_length_pos, out);
            }
        }
        TypeExprKind::AnonymousUnion(items) => {
            for item in items {
                collect_type_decl_deps(item, module, modules, names, false, out);
            }
        }
        TypeExprKind::Function(params, ret) => {
            for p in params {
                collect_type_decl_deps(p, module, modules, names, false, out);
            }
            collect_type_decl_deps(ret, module, modules, names, false, out);
        }
        _ => {}
    }
}

fn resolve_type_decl_node(
    module: &str,
    name: &str,
    modules: &[ModuleInput<'_>],
    names: &Names,
) -> Option<PreDepNode> {
    let qualified = if name.contains(['.', ':']) {
        names.declaration_key(module, name)?.into_owned()
    } else {
        format!("{module}.{name}")
    };
    let (target_mod, item) = qualified.rsplit_once('.')?;
    let input = modules
        .iter()
        .find(|m| m.origin == ModuleOrigin::User && m.name == target_mod)?;
    if input.program.records.iter().any(|r| r.name.text == item)
        || input.program.unions.iter().any(|u| u.name.text == item)
        || input
            .program
            .type_aliases
            .iter()
            .any(|a| a.name.text == item)
    {
        Some(PreDepNode::TypeDecl(target_mod.to_owned(), item.to_owned()))
    } else {
        None
    }
}

fn collect_expr_deps(
    expr: &Expr,
    module: &str,
    modules: &[ModuleInput<'_>],
    names: &Names,
    out: &mut Vec<(PreDepNode, Span)>,
) {
    visit_expr_types(expr, &mut |ty, pos| {
        collect_type_decl_deps(ty, module, modules, names, pos != ConstPos::None, out);
    });
    expr.visit(&mut |sub| {
        if let Some((qname, span)) = expr_qualified_name(sub) {
            if let Some((id, _)) = names.const_scalar(module, &qname, span) {
                out.push((PreDepNode::Const(id), span));
            }
            let qualified = if qname.contains(['.', ':']) {
                names
                    .declaration_key(module, &qname)
                    .map(|c| c.into_owned())
                    .unwrap_or(qname.clone())
            } else {
                format!("{module}.{qname}")
            };
            if let Some((target_mod, item)) = qualified.rsplit_once('.')
                && let Some(input) = modules
                    .iter()
                    .find(|m| m.origin == ModuleOrigin::User && m.name == target_mod)
            {
                if input
                    .program
                    .functions
                    .iter()
                    .any(|f| f.constant && f.name.text == item)
                {
                    out.push((
                        PreDepNode::ConstDef(target_mod.to_owned(), item.to_owned()),
                        span,
                    ));
                }
                if input.program.records.iter().any(|r| r.name.text == item)
                    || input
                        .program
                        .unions
                        .iter()
                        .any(|u| u.name.text == item || u.cases.iter().any(|c| c.name.text == item))
                {
                    if let Some(u) = input.program.unions.iter().find(|u| {
                        u.name.text == item || u.cases.iter().any(|c| c.name.text == item)
                    }) {
                        out.push((
                            PreDepNode::TypeDecl(target_mod.to_owned(), u.name.text.clone()),
                            span,
                        ));
                    } else {
                        out.push((
                            PreDepNode::TypeDecl(target_mod.to_owned(), item.to_owned()),
                            span,
                        ));
                    }
                }
            }
        }
        if let ExprKind::Record { name, .. } = &sub.kind
            && let Some(node) = resolve_type_decl_node(module, &name.text, modules, names)
        {
            out.push((node, name.span));
        }
    });
}

fn node_edges(
    node: &PreDepNode,
    modules: &[ModuleInput<'_>],
    declarations: &[(String, crate::syntax::FunctionDecl)],
    const_by_id: &BTreeMap<usize, (String, ConstDecl)>,
    names: &Names,
) -> Vec<(PreDepNode, Span)> {
    let mut out = Vec::new();
    match node {
        PreDepNode::Const(id) => {
            if let Some((m, decl)) = const_by_id.get(id) {
                collect_type_decl_deps(&decl.ty, m, modules, names, false, &mut out);
                collect_expr_deps(&decl.value, m, modules, names, &mut out);
            }
        }
        PreDepNode::ConstDef(m, fname) => {
            if modules
                .iter()
                .any(|inp| inp.origin == ModuleOrigin::User && inp.name == m)
                && let Some((_, func)) = declarations
                    .iter()
                    .find(|(mod_name, f)| mod_name == m && f.constant && f.name.text == *fname)
            {
                for p in &func.parameters {
                    collect_type_decl_deps(&p.ty, m, modules, names, false, &mut out);
                }
                collect_type_decl_deps(&func.result, m, modules, names, false, &mut out);
                for c in &func.constraints {
                    collect_type_decl_deps(&c.ty, m, modules, names, false, &mut out);
                    for extra in &c.extra_args {
                        collect_type_decl_deps(extra, m, modules, names, false, &mut out);
                    }
                }
                collect_expr_deps(&func.body, m, modules, names, &mut out);
            }
        }
        PreDepNode::TypeDecl(m, tname) => {
            if let Some(input) = modules
                .iter()
                .find(|inp| inp.origin == ModuleOrigin::User && inp.name == m)
            {
                if let Some(rec) = input.program.records.iter().find(|r| r.name.text == *tname) {
                    for f in &rec.fields {
                        collect_type_decl_deps(&f.ty, m, modules, names, false, &mut out);
                    }
                }
                if let Some(uni) = input.program.unions.iter().find(|u| u.name.text == *tname) {
                    for c in &uni.cases {
                        if let Some(p) = &c.payload {
                            collect_type_decl_deps(p, m, modules, names, false, &mut out);
                        }
                    }
                }
                if let Some(al) = input
                    .program
                    .type_aliases
                    .iter()
                    .find(|a| a.name.text == *tname)
                {
                    collect_type_decl_deps(&al.target, m, modules, names, false, &mut out);
                }
            }
        }
    }
    out
}

fn evaluate_deferred_via_subcheck(
    modules: &[ModuleInput<'_>],
    declarations: &[(String, crate::syntax::FunctionDecl)],
    const_by_id: &BTreeMap<usize, (String, ConstDecl)>,
    names: &mut Names,
    deferred: &[(usize, Span)],
) -> Result<(), Diagnostic> {
    let mut visited = BTreeSet::new();
    let mut active = BTreeSet::new();
    let mut keep_consts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut keep_fns: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut keep_types: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    #[allow(clippy::too_many_arguments)]
    fn dfs(
        node: PreDepNode,
        use_span: Span,
        modules: &[ModuleInput<'_>],
        declarations: &[(String, crate::syntax::FunctionDecl)],
        const_by_id: &BTreeMap<usize, (String, ConstDecl)>,
        names: &Names,
        visited: &mut BTreeSet<PreDepNode>,
        active: &mut BTreeSet<PreDepNode>,
        keep_consts: &mut BTreeMap<String, BTreeSet<String>>,
        keep_fns: &mut BTreeMap<String, BTreeSet<String>>,
        keep_types: &mut BTreeMap<String, BTreeSet<String>>,
    ) -> Result<(), Diagnostic> {
        if visited.contains(&node) {
            return Ok(());
        }
        if !active.insert(node.clone()) {
            if matches!(node, PreDepNode::Const(_)) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ConstCycle,
                    "cyclic const definition; break the cycle or make one value a function",
                    use_span,
                ));
            }
            return Ok(());
        }
        for (next, edge_span) in node_edges(&node, modules, declarations, const_by_id, names) {
            if active.contains(&next) && matches!(next, PreDepNode::Const(_)) {
                return Err(Diagnostic::of(
                    DiagnosticKind::ConstCycle,
                    "cyclic const definition; break the cycle or make one value a function",
                    edge_span,
                ));
            }
            dfs(
                next,
                edge_span,
                modules,
                declarations,
                const_by_id,
                names,
                visited,
                active,
                keep_consts,
                keep_fns,
                keep_types,
            )?;
        }
        active.remove(&node);
        visited.insert(node.clone());
        match node {
            PreDepNode::Const(id) => {
                if let Some((m, decl)) = const_by_id.get(&id) {
                    keep_consts
                        .entry(m.clone())
                        .or_default()
                        .insert(decl.name.text.clone());
                }
            }
            PreDepNode::ConstDef(m, f) => {
                keep_fns.entry(m).or_default().insert(f);
            }
            PreDepNode::TypeDecl(m, t) => {
                keep_types.entry(m).or_default().insert(t);
            }
        }
        Ok(())
    }

    for &(id, span) in deferred {
        dfs(
            PreDepNode::Const(id),
            span,
            modules,
            declarations,
            const_by_id,
            names,
            &mut visited,
            &mut active,
            &mut keep_consts,
            &mut keep_fns,
            &mut keep_types,
        )?;
    }

    let mut decl_offset = 0usize;
    let stripped_programs: Vec<Option<Program>> = modules
        .iter()
        .map(|m| {
            let mod_fn_count = m.program.functions.len();
            let mod_decl_start = decl_offset;
            decl_offset += mod_fn_count;
            if m.origin == ModuleOrigin::Std {
                let mut prog = m.program.clone();
                prog.functions = declarations[mod_decl_start..mod_decl_start + mod_fn_count]
                    .iter()
                    .map(|(_, f)| f.clone())
                    .collect();
                return Some(prog);
            }
            let cset = keep_consts.get(m.name);
            let fset = keep_fns.get(m.name);
            let tset = keep_types.get(m.name);
            Some(Program {
                source_kind: m.program.source_kind,
                namespace: m.program.namespace.clone(),
                usings: m.program.usings.clone(),
                aliases: m.program.aliases.clone(),
                records: m
                    .program
                    .records
                    .iter()
                    .filter(|r| tset.is_some_and(|s| s.contains(&r.name.text)))
                    .cloned()
                    .collect(),
                unions: m
                    .program
                    .unions
                    .iter()
                    .filter(|u| tset.is_some_and(|s| s.contains(&u.name.text)))
                    .cloned()
                    .collect(),
                type_aliases: m
                    .program
                    .type_aliases
                    .iter()
                    .filter(|a| tset.is_some_and(|s| s.contains(&a.name.text)))
                    .cloned()
                    .collect(),
                classes: Vec::new(),
                instances: Vec::new(),
                extern_types: Vec::new(),
                extern_classes: Vec::new(),
                extern_categories: Vec::new(),
                extern_protocols: Vec::new(),
                extern_interfaces: Vec::new(),
                externs: Vec::new(),
                weaks: Vec::new(),
                last_error: Vec::new(),
                links: Vec::new(),
                c_layouts: Vec::new(),
                extern_counts: Vec::new(),
                returns_retained: Vec::new(),
                cfg_attributes: Vec::new(),
                trusted: Vec::new(),
                functions: declarations[mod_decl_start..mod_decl_start + mod_fn_count]
                    .iter()
                    .filter(|(_, f)| f.constant && fset.is_some_and(|s| s.contains(&f.name.text)))
                    .map(|(_, f)| f.clone())
                    .collect(),
                constants: m
                    .program
                    .constants
                    .iter()
                    .filter(|c| cset.is_some_and(|s| s.contains(&c.name.text)))
                    .cloned()
                    .collect(),
                active_patterns: Vec::new(),
                cpu_attributes: Vec::new(),
                effect_attributes: Vec::new(),
                codegen_attributes: Vec::new(),
                tests: Vec::new(),
                benches: Vec::new(),
                entry: None,
                noncanonical: Vec::new(),
                dyn_types: Vec::new(),
                uses_anonymous_unions: m.program.uses_anonymous_unions,
                declaration_starts: Vec::new(),
                aligned_statements: Vec::new(),
            })
        })
        .collect();

    let sub_inputs: Vec<ModuleInput<'_>> = modules
        .iter()
        .zip(&stripped_programs)
        .map(|(m, stripped)| match stripped {
            Some(prog) => ModuleInput {
                program: prog,
                entry: false,
                ..*m
            },
            None => *m,
        })
        .collect();

    let checked = check_modules(&sub_inputs)?;
    for (&id, (c_mod, c_decl)) in const_by_id {
        if names.const_scalars.contains_key(&id) {
            continue;
        }
        if let Some(func) = checked
            .functions
            .iter()
            .find(|f| f.module == *c_mod && f.name == c_decl.name.text)
        {
            match (&func.body.kind, &func.signature.result) {
                (TypedExprKind::Int(raw), Type::Integer(64, true)) => {
                    names
                        .const_scalars
                        .insert(id, ConstScalarValue::I64(*raw as i64));
                }
                (TypedExprKind::Bool(b), Type::Bool) => {
                    names.const_scalars.insert(id, ConstScalarValue::Bool(*b));
                }
                _ => {}
            }
        }
    }
    Ok(())
}
