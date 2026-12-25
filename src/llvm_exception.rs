//! Lowering of `try ... with ... finally`, `@checked` arithmetic, and `**`.
//! A raised exception is an `i32` code. It jumps to the handler of the
//! innermost `try` of the same function body, dropping the scopes and
//! temporaries that the jump leaves, and traps when no `try` encloses it.
use super::*;
use crate::check::TypedTry;

/// The code of `OverflowException`: its case index in `Exception.ExceptionKind`.
const OVERFLOW: &str = "0";

impl FunctionEmitter<'_, '_> {
    /// Raises the exception `code` and continues in an unreachable block.
    pub(super) fn raise(&mut self, code: &str) {
        let Some(target) = self.try_targets.last() else {
            self.emit_trap(TrapKind::Overflow);
            self.instruction("unreachable");
            let dead = self.label();
            self.begin(&dead);
            return;
        };
        let handler = target.handler.clone();
        let slot = target.slot.clone();
        let scope_base = target.scope_base;
        let temporary_base = target.temporary_base;
        self.instruction(format!("store i32 {code}, ptr {slot}"));
        // The drop plan does not follow an exception out of the middle of an expression.
        self.drop_on_jump(temporary_base, scope_base, None);
        self.jump(&handler);
        let dead = self.label();
        self.begin(&dead);
    }

    /// Raises `OverflowException` when `overflow` is true.
    fn raise_overflow_if(&mut self, overflow: &str) {
        let failure = self.label();
        let success = self.label();
        self.branch(overflow, &failure, &success);
        self.begin(&failure);
        self.raise(OVERFLOW);
        self.jump(&success);
        self.begin(&success);
    }

    /// Lowers a `std/Fixed.tz` scalar `Mul` / `Div` OEI call when `@checked` or `--overflow-report`
    /// is active so scalar overflow raises `OverflowException` or records the caller's operator site.
    pub(super) fn fixed_scalar_oei_call(
        &mut self,
        callee: &TypedExpr,
        arguments: &[TypedExpr],
        ty: &Type,
        span: Span,
        checked: bool,
    ) -> Option<String> {
        let Type::FixedPoint(bits, _) = *ty else {
            return None;
        };
        if arguments.len() != 2 {
            return None;
        }
        let TypedExprKind::Function(FunctionRef::User(id)) = &callee.kind else {
            return None;
        };
        let func = &self.module.functions[*id];
        let base = func.name.split(".$mono.").next().unwrap_or(&func.name);
        if func.module != "Fixed" || !base.starts_with("$instance.") {
            return None;
        }
        let is_mul = if base.ends_with(".mul") {
            true
        } else if base.ends_with(".div") {
            false
        } else {
            return None;
        };
        let eval_scalar = |emitter: &mut Self, arg: &TypedExpr| match &arg.kind {
            TypedExprKind::BorrowOperand(inner) | TypedExprKind::Borrow(inner, false) => {
                emitter.expression(inner)
            }
            _ => {
                let p = emitter.expression(arg);
                emitter.value(format!("load i{bits}, ptr {p}"))
            }
        };
        let lhs = eval_scalar(self, &arguments[0]);
        let rhs = eval_scalar(self, &arguments[1]);
        let (result, overflow) = if is_mul {
            self.checked_integer_arithmetic(bits, true, "mul", &lhs, &rhs)
        } else {
            self.fixed_div_with_overflow(bits, 0, &lhs, &rhs)
        };
        if checked {
            self.raise_overflow_if(&overflow);
        } else {
            let anchor = self.overflow_anchor(
                span,
                arguments[0].span.end,
                arguments[1].span.start,
                if is_mul { "*" } else { "/" },
            );
            self.overflow_flag(
                if is_mul {
                    crate::overflow::Operation::Multiply
                } else {
                    crate::overflow::Operation::Divide
                },
                ty,
                span,
                anchor,
                &overflow,
            );
        }
        Some(result)
    }

    /// D16: lowers a `std/Rational.tz` scalar `Add`/`Sub`/`Mul`/`Div` OEI call inside `@checked`
    /// so symmetric-range overflow raises `OverflowException` instead of trapping.
    pub(super) fn rational_scalar_oei_call(
        &mut self,
        callee: &TypedExpr,
        arguments: &[TypedExpr],
        bits: u16,
    ) -> Option<String> {
        if arguments.len() != 2 {
            return None;
        }
        let TypedExprKind::Function(FunctionRef::User(id)) = &callee.kind else {
            return None;
        };
        let func = &self.module.functions[*id];
        let base = func.name.split(".$mono.").next().unwrap_or(&func.name);
        if func.module != "Rational" || !base.starts_with("$instance.") {
            return None;
        }
        let op_name = base.rsplit('.').next()?;
        let left_is_rat = matches!(
            &arguments[0].ty,
            Type::Reference(inner, false) if matches!(**inner, Type::Rational(_))
        );
        let mode: i32 = match (op_name, left_is_rat) {
            ("add", _) => 0,
            ("sub", true) => 1,
            ("sub", false) => 2,
            ("mul", _) => 3,
            ("div", true) => 4,
            ("div", false) => 5,
            _ => return None,
        };
        let load_arg = |emitter: &mut Self, arg: &TypedExpr, elem_ty: &Type| match &arg.kind {
            TypedExprKind::BorrowOperand(inner) | TypedExprKind::Borrow(inner, false) => {
                emitter.expression(inner)
            }
            _ => {
                let p = emitter.expression(arg);
                emitter.value(format!("load {}, ptr {p}", emitter.ty(elem_ty)))
            }
        };
        let rat_ty = Type::Rational(bits);
        let int_ty = Type::Integer(bits, true);
        let (rat_val, int_val) = if left_is_rat {
            let l = load_arg(self, &arguments[0], &rat_ty);
            let r = load_arg(self, &arguments[1], &int_ty);
            (l, r)
        } else {
            let l = load_arg(self, &arguments[0], &int_ty);
            let r = load_arg(self, &arguments[1], &rat_ty);
            (r, l)
        };
        let (res, ovf) = self.rational_scalar_op_with_overflow(bits, mode, &rat_val, &int_val);
        self.raise_overflow_if(&ovf);
        Some(res)
    }

    /// `@checked` integer `+ - * **` and negation, fixed-point `+ - * /` and negation, and
    /// rational `+ - * / %` raise `OverflowException` instead of wrapping/trapping.
    pub(super) fn checked(&mut self, value: &TypedExpr) -> String {
        if let Type::Rational(bits) = value.ty {
            return match &value.kind {
                TypedExprKind::Binary(
                    operator @ (BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::Multiply
                    | BinaryOp::Divide
                    | BinaryOp::Remainder),
                    left,
                    right,
                ) => {
                    let left = self.expression(left);
                    let right = self.expression(right);
                    let op = match operator {
                        BinaryOp::Add => 0,
                        BinaryOp::Subtract => 1,
                        BinaryOp::Multiply => 2,
                        BinaryOp::Divide => 3,
                        BinaryOp::Remainder => 4,
                        _ => unreachable!(),
                    };
                    let (result, overflow) =
                        self.rational_op_with_overflow(bits, op, &left, &right);
                    self.raise_overflow_if(&overflow);
                    result
                }
                TypedExprKind::Call(callee, arguments) => self
                    .rational_scalar_oei_call(callee, arguments, bits)
                    .unwrap_or_else(|| self.expression(value)),
                _ => self.expression(value),
            };
        }
        if let Type::FixedPoint(bits, ref scale_ty) = value.ty {
            let Type::Length(scale) = **scale_ty else {
                unreachable!("specialization substitutes fixed-point scale");
            };
            let scale = scale as u8;
            return match &value.kind {
                TypedExprKind::Binary(
                    operator @ (BinaryOp::Add | BinaryOp::Subtract),
                    left,
                    right,
                ) => {
                    let left = self.expression(left);
                    let right = self.expression(right);
                    let operation = if *operator == BinaryOp::Add {
                        "add"
                    } else {
                        "sub"
                    };
                    let (result, overflow) =
                        self.checked_integer_arithmetic(bits, true, operation, &left, &right);
                    self.raise_overflow_if(&overflow);
                    result
                }
                TypedExprKind::Binary(BinaryOp::Multiply, left, right) => {
                    let left = self.expression(left);
                    let right = self.expression(right);
                    let (result, overflow) =
                        self.fixed_mul_with_overflow(bits, scale, &left, &right);
                    self.raise_overflow_if(&overflow);
                    result
                }
                TypedExprKind::Binary(BinaryOp::Divide, left, right) => {
                    let left = self.expression(left);
                    let right = self.expression(right);
                    let (result, overflow) =
                        self.fixed_div_with_overflow(bits, scale, &left, &right);
                    self.raise_overflow_if(&overflow);
                    result
                }
                TypedExprKind::Unary(UnaryOp::Negate, operand) => {
                    let operand = self.expression(operand);
                    let (result, overflow) =
                        self.checked_integer_arithmetic(bits, true, "sub", "0", &operand);
                    self.raise_overflow_if(&overflow);
                    result
                }
                TypedExprKind::Call(callee, arguments) => self
                    .fixed_scalar_oei_call(callee, arguments, &value.ty, value.span, true)
                    .unwrap_or_else(|| self.expression(value)),
                _ => self.expression(value),
            };
        }
        let Type::Integer(bits, signed) = value.ty else {
            return self.expression(value);
        };
        match &value.kind {
            TypedExprKind::Binary(
                operator @ (BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply),
                left,
                right,
            ) => {
                let left_val = self.expression(left);
                let right_val = self.expression(right);
                let operation = match operator {
                    BinaryOp::Add => "add",
                    BinaryOp::Subtract => "sub",
                    _ => "mul",
                };
                if self.globals.range_flags == RangeFlags::Proven
                    && !self.module.refinement_entries.is_empty()
                    && self.ranges.checked_arithmetic_safe(self.module, value)
                {
                    let flag = if signed { "nsw" } else { "nuw" };
                    return self.value(format!(
                        "{operation} {flag} i{bits} {left_val}, {right_val}"
                    ));
                }
                let (result, overflow) =
                    self.checked_integer_arithmetic(bits, signed, operation, &left_val, &right_val);
                self.raise_overflow_if(&overflow);
                result
            }
            TypedExprKind::Binary(BinaryOp::Power, left, right) => {
                let left = self.expression(left);
                let right = self.expression(right);
                self.power(&value.ty, &left, &right, true, 0)
            }
            TypedExprKind::Unary(UnaryOp::Negate, operand) => {
                let operand_val = self.expression(operand);
                if self.globals.range_flags == RangeFlags::Proven
                    && !self.module.refinement_entries.is_empty()
                    && self.ranges.checked_arithmetic_safe(self.module, value)
                {
                    let flag = if signed { "nsw" } else { "nuw" };
                    return self.value(format!("sub {flag} i{bits} 0, {operand_val}"));
                }
                let (result, overflow) =
                    self.checked_integer_arithmetic(bits, signed, "sub", "0", &operand_val);
                self.raise_overflow_if(&overflow);
                result
            }
            _ => self.expression(value),
        }
    }

    /// `base ** exponent`: `pow` for `f32` and `f64`, and square-and-multiply
    /// for integers, whose negative exponent traps. Checked products raise
    /// `OverflowException`; unchecked products wrap.
    /// `anchor`: the offset of the `**` for the overflow report (A23); unused when `checked`.
    pub(super) fn power(
        &mut self,
        ty: &Type,
        base: &str,
        exponent: &str,
        checked: bool,
        anchor: usize,
    ) -> String {
        let llvm = self.ty(ty);
        let Type::Integer(bits, signed) = *ty else {
            let Type::Binary(bits) = *ty else {
                unreachable!("power is checked to integers, f32 and f64")
            };
            return self.value(format!(
                "call {llvm} @tsuzuri_math_pow_f{bits}({llvm} {base}, {llvm} {exponent})"
            ));
        };
        // Every product of the loop reports to the one site of the `**` (A23).
        let span = self.current_span;
        if signed {
            let valid = self.value(format!("icmp sge {llvm} {exponent}, 0"));
            self.guard(&valid, TrapKind::NumericRuntime);
        }
        let accumulator = self.spill(ty, "1");
        let factor = self.spill(ty, base);
        let remaining = self.spill(ty, exponent);
        let test = self.label();
        let work = self.label();
        let multiply = self.label();
        let advance = self.label();
        let square = self.label();
        let done = self.label();
        let multiplied = |emitter: &mut Self, left: &str, right: &str| {
            if checked {
                let (product, overflow) =
                    emitter.checked_integer_arithmetic(bits, signed, "mul", left, right);
                emitter.raise_overflow_if(&overflow);
                product
            } else {
                emitter.overflow_check(
                    crate::overflow::Operation::Power,
                    ty,
                    span,
                    anchor,
                    left,
                    right,
                );
                emitter.value(format!("mul {llvm} {left}, {right}"))
            }
        };
        self.jump(&test);
        self.begin(&test);
        let count = self.value(format!("load {llvm}, ptr {remaining}"));
        let more = self.value(format!("icmp ne {llvm} {count}, 0"));
        self.branch(&more, &work, &done);
        self.begin(&work);
        let low = self.value(format!("and {llvm} {count}, 1"));
        let odd = self.value(format!("icmp ne {llvm} {low}, 0"));
        self.branch(&odd, &multiply, &advance);
        self.begin(&multiply);
        let value = self.value(format!("load {llvm}, ptr {accumulator}"));
        let current = self.value(format!("load {llvm}, ptr {factor}"));
        let product = multiplied(self, &value, &current);
        self.instruction(format!("store {llvm} {product}, ptr {accumulator}"));
        self.jump(&advance);
        self.begin(&advance);
        let count = self.value(format!("lshr {llvm} {count}, 1"));
        self.instruction(format!("store {llvm} {count}, ptr {remaining}"));
        let more = self.value(format!("icmp ne {llvm} {count}, 0"));
        // The last factor is never squared, so only products that the result uses can overflow.
        self.branch(&more, &square, &done);
        self.begin(&square);
        let current = self.value(format!("load {llvm}, ptr {factor}"));
        let product = multiplied(self, &current, &current);
        self.instruction(format!("store {llvm} {product}, ptr {factor}"));
        self.jump(&test);
        self.begin(&done);
        self.value(format!("load {llvm}, ptr {accumulator}"))
    }

    /// `try body with arms [finally cleanup]`: `Ok` of the body, or `Error` of
    /// the handler arm that matched the raised exception. Every path, including
    /// an exception that leaves the handler, runs `finally` first.
    pub(super) fn try_expression(&mut self, handled: &TypedTry, ty: &Type) -> String {
        let Type::Union(id, _) = ty else {
            unreachable!("try is checked to Result")
        };
        let case = |name: &str| {
            self.module.unions[*id]
                .cases
                .iter()
                .position(|(case, _)| case == name)
                .expect("Result has Ok and Error")
        };
        let (ok, error) = (case("Ok"), case("Error"));
        let llvm = self.ty(ty);
        let code = self.slot(&Type::Integer(32, true));
        let result = self.slot(ty);
        let handler = self.label();
        let finish = self.label();
        // The body's and the handler's values move into `result`, so a later
        // raise must not drop them; they are also defined on different paths.
        let temporary_base = self.temporaries.len();
        let escape = handled.finally.as_ref().map(|_| {
            let flag = self.slot(&Type::Bool);
            self.instruction(format!("store i1 0, ptr {flag}"));
            (self.label(), self.slot(&Type::Integer(32, true)), flag)
        });
        self.try_targets.push(TryTarget {
            handler: handler.clone(),
            slot: code.clone(),
            scope_base: self.scopes.len(),
            temporary_base: self.temporaries.len(),
        });
        let value = self.with_temp_scope(|this| this.expression(&handled.body));
        self.try_targets.pop();
        let body = self.ty(&handled.body.ty);
        let value = self.construct_value(ty, ok, Some((value, body)));
        self.temporaries.truncate(temporary_base);
        self.instruction(format!("store {llvm} {value}, ptr {result}"));
        self.jump(&finish);
        self.begin(&handler);
        self.cover(crate::coverage::RegionKind::Handler, handled.handler.span);
        self.caught.push(code);
        if let Some((label, slot, _)) = &escape {
            self.try_targets.push(TryTarget {
                handler: label.clone(),
                slot: slot.clone(),
                scope_base: self.scopes.len(),
                temporary_base: self.temporaries.len(),
            });
        }
        let caught = self.with_temp_scope(|this| this.expression(&handled.handler));
        if escape.is_some() {
            self.try_targets.pop();
        }
        self.caught.pop();
        let payload = self.ty(&handled.handler.ty);
        let value = self.construct_value(ty, error, Some((caught, payload)));
        self.temporaries.truncate(temporary_base);
        self.instruction(format!("store {llvm} {value}, ptr {result}"));
        self.jump(&finish);
        if let (Some((label, slot, flag)), Some(finally)) = (&escape, &handled.finally) {
            self.begin(label);
            self.instruction(format!("store i1 1, ptr {flag}"));
            // No value reached `result` on this path; a zeroed value drops as a no-op.
            self.instruction(format!("store {llvm} zeroinitializer, ptr {result}"));
            self.jump(&finish);
            self.begin(&finish);
            // A raise in `finally` leaves this `try`, so it drops the pending result.
            let pending = self.value(format!("load {llvm}, ptr {result}"));
            self.remember_temporary(ty, &pending, &[]);
            self.with_temp_scope(|this| {
                this.expression(finally);
            });
            self.temporaries.truncate(temporary_base);
            let escaping = self.value(format!("load i1, ptr {flag}"));
            let rethrow = self.label();
            let done = self.label();
            self.branch(&escaping, &rethrow, &done);
            self.begin(&rethrow);
            let code = self.value(format!("load i32, ptr {slot}"));
            self.raise(&code);
            self.jump(&done);
            self.begin(&done);
        } else {
            self.begin(&finish);
        }
        self.value(format!("load {llvm}, ptr {result}"))
    }
}
