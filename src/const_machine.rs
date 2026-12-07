//! The explicit-stack evaluator behind constants and `const def` calls (D11).
//!
//! It runs a typed body by value, like the code that the compiler emits for it, without Rust
//! recursion: pending work is a stack of `Task`s, intermediate results are a stack of `Value`s, and
//! a call is a `Frame`. Every step and every copy of a value is charged to the budget that the
//! whole program shares, so a program that does not end, or that builds too much, stops with
//! `E1026` instead of exhausting the compiler.

use super::*;

/// A value of the evaluator: a literal tree of `Int`, `Float`, `String`, `Bool`, `Unit`, `Array`,
/// `Tuple`, `Record`, and `Construct` nodes, and its measures.
#[derive(Clone)]
pub(super) struct Value {
    pub(super) expr: TypedExpr,
    /// The nodes of the tree.
    pub(super) size: usize,
    /// The levels of the tree; a leaf is one.
    pub(super) depth: usize,
}

impl Value {
    fn leaf(kind: TypedExprKind, template: &TypedExpr) -> Self {
        Self {
            expr: TypedExpr {
                kind,
                ty: template.ty.clone(),
                span: template.span,
            },
            size: 1,
            depth: 1,
        }
    }

    /// A value of a tree that is already built.
    pub(super) fn measured(expr: TypedExpr) -> Self {
        let (size, depth) = measure(&expr);
        Self { expr, size, depth }
    }

    fn relabel(mut self, template: &TypedExpr) -> Self {
        self.expr.ty = template.ty.clone();
        self.expr.span = template.span;
        self
    }
}

/// The nodes and the levels of a literal tree.
fn measure(expression: &TypedExpr) -> (usize, usize) {
    let (mut size, mut depth) = (0, 0);
    let mut pending = vec![(expression, 1)];
    while let Some((node, level)) = pending.pop() {
        size += 1;
        depth = depth.max(level);
        pending.extend(node.children().into_iter().map(|child| (child, level + 1)));
    }
    (size, depth)
}

struct Frame {
    locals: BTreeMap<usize, Value>,
    /// The height of the value stack when the call began, without its arguments.
    stack: usize,
}

/// The elements that a `for` loop still enumerates.
enum Source {
    Items(std::vec::IntoIter<TypedExpr>),
    Units(std::vec::IntoIter<u16>),
    Bytes(std::vec::IntoIter<u8>),
}

enum Loop<'a> {
    While(&'a TypedExpr),
    /// The next value of the loop variable, and whether it is still inside the range.
    Range {
        expression: &'a TypedExpr,
        current: u128,
        step: u128,
        finish: u128,
        active: bool,
    },
    Each {
        expression: &'a TypedExpr,
        source: Source,
    },
}

/// A position in a `match`: the alternative of the arm that is being tried, and the step of it.
#[derive(Clone, Copy)]
struct Cursor<'a> {
    expression: &'a TypedExpr,
    arm: usize,
    alternative: usize,
    step: usize,
}

enum Task<'a> {
    /// Evaluates the expression and pushes its value.
    Eval(&'a TypedExpr),
    /// Combines the values of the operands of the expression, which are on the stack.
    Finish(&'a TypedExpr),
    /// Gives the value on top of the stack the type and the position of the expression.
    Relabel(&'a TypedExpr),
    /// Chooses the branch of an `if` by the condition on the stack.
    Branch(&'a TypedExpr),
    /// Evaluates the right operand of `&&` or `||` unless the left value on the stack decides.
    Logic(&'a TypedExpr),
    /// Binds the value on the stack to a local, which the expression has no value of.
    Bind(usize),
    /// Stores the value on the stack in a local and pushes unit.
    Assign(usize, &'a TypedExpr),
    /// Stores the value on the stack into a field or element of a local and pushes unit.
    AssignPlace(&'a TypedExpr),
    /// Finishes `left |> right` once `left` and any pre-applied arguments of `right` are on the stack.
    FinishPipe(&'a TypedExpr),
    /// Evaluates a shared slice of a local place without cloning the whole container.
    SlicePlace(&'a TypedExpr),
    /// Evaluates a shared slice of a constant without cloning the whole constant.
    SliceConst(&'a TypedExpr, usize),
    /// Drops the value on top of the stack.
    Discard,
    /// Ends a call: the result stays, the frame goes.
    Return,
    /// Starts the call of a `const def` whose arguments are on the stack.
    Invoke(&'a TypedExpr),
    /// Reads an element, field, or length of a local in place; its index operands are on the stack.
    Place(&'a TypedExpr),
    /// The loop that `break` and `continue` leave or restart, and the stack height at its start.
    Loop(Loop<'a>, usize),
    /// Tests the condition of a `while` loop on the stack.
    WhileTest(&'a TypedExpr),
    RangeStart(&'a TypedExpr),
    EachStart(&'a TypedExpr),
    /// Starts `new [T](n, f)` with the length on the stack.
    FillStart(&'a TypedExpr),
    /// Computes element `next` of `new [T](n, f)` or `FixedArray.init f`; elements so far are above `base`.
    Fill {
        expression: &'a TypedExpr,
        initializer: &'a TypedExpr,
        next: usize,
        length: usize,
        base: usize,
        fixed: bool,
    },
    /// Binds the subject of a `match`, which is on the stack, and tries the first arm.
    Subject(&'a TypedExpr),
    Arm(Cursor<'a>),
    Test(Cursor<'a>),
    Guard(Cursor<'a>),
}

/// The last step into a place, and what the read yields.
#[derive(Clone, Copy)]
enum Read {
    Value,
    Length,
    StringLength,
    Tag,
}

enum Step<'a> {
    Field(usize),
    Payload,
    Index(&'a TypedExpr),
}

pub(super) struct Machine<'a> {
    pub(super) functions: &'a [CheckedFunction],
    pub(super) constants: &'a BTreeSet<usize>,
    pub(super) const_functions: &'a BTreeSet<usize>,
    pub(super) values: &'a BTreeMap<usize, Value>,
    pub(super) types: TypeContext<'a>,
    pub(super) remaining: &'a mut usize,
}

/// One run of the machine on one body.
struct Run<'a, 'm> {
    machine: &'m mut Machine<'a>,
    tasks: Vec<Task<'a>>,
    stack: Vec<Value>,
    frames: Vec<Frame>,
}

fn trapped(span: Span, message: &str) -> Diagnostic {
    failure(
        DiagnosticKind::ConstEvaluationTrapped,
        span,
        format!("const evaluation trapped: {message}"),
    )
}

fn unsupported(span: Span) -> Diagnostic {
    failure(
        DiagnosticKind::ConstOperationNotAllowed,
        span,
        "this operation is not allowed in a const def; move it to a runtime def",
    )
}

impl<'a> Machine<'a> {
    /// Evaluates `body`, the initializer of a constant, as a function of no parameters.
    pub(super) fn run(&mut self, body: &'a TypedExpr) -> Result<Value, Diagnostic> {
        let mut run = Run {
            machine: self,
            tasks: vec![Task::Eval(body)],
            stack: Vec::new(),
            frames: vec![Frame {
                locals: BTreeMap::new(),
                stack: 0,
            }],
        };
        while let Some(task) = run.tasks.pop() {
            run.step(task)?;
        }
        let value = run.stack.pop();
        debug_assert!(run.stack.is_empty() && run.frames.len() == 1);
        value.ok_or_else(|| unsupported(body.span))
    }
}

impl<'a> Run<'a, '_> {
    fn charge(&mut self, amount: usize, span: Span) -> Result<(), Diagnostic> {
        match self.machine.remaining.checked_sub(amount) {
            Some(rest) => {
                *self.machine.remaining = rest;
                Ok(())
            }
            None => Err(limit(span)),
        }
    }

    fn pop(&mut self, span: Span) -> Result<Value, Diagnostic> {
        self.stack.pop().ok_or_else(|| unsupported(span))
    }

    fn take(&mut self, count: usize) -> Vec<Value> {
        let start = self.stack.len() - count;
        self.stack.split_off(start)
    }

    fn step(&mut self, task: Task<'a>) -> Result<(), Diagnostic> {
        match task {
            Task::Eval(expression) => self.eval(expression),
            Task::Finish(expression) => self.finish(expression),
            Task::Relabel(expression) => {
                let value = self.pop(expression.span)?;
                self.stack.push(value.relabel(expression));
                Ok(())
            }
            Task::Branch(expression) => self.branch(expression),
            Task::Logic(expression) => self.logic(expression),
            Task::Bind(id) => {
                let value = self.pop(Span::default())?;
                self.bind(id, value);
                Ok(())
            }
            Task::Assign(id, expression) => {
                let value = self.pop(expression.span)?;
                self.bind(id, value);
                self.unit(expression);
                Ok(())
            }
            Task::AssignPlace(expression) => self.assign_place(expression),
            Task::FinishPipe(expression) => self.finish_pipe(expression),
            Task::SlicePlace(expression) => self.slice_place(expression),
            Task::SliceConst(expression, id) => self.slice_const(expression, id),
            Task::Discard => {
                self.stack.pop();
                Ok(())
            }
            Task::Return => {
                let result = self.pop(Span::default())?;
                let frame = self.frames.pop().expect("a call has a frame");
                self.stack.truncate(frame.stack);
                self.stack.push(result);
                Ok(())
            }
            Task::Invoke(expression) => self.invoke(expression),
            Task::Place(expression) => self.read_place(expression),
            Task::Loop(state, height) => self.run_loop(state, height),
            Task::WhileTest(expression) => self.while_test(expression),
            Task::RangeStart(expression) => self.range_start(expression),
            Task::EachStart(expression) => self.each_start(expression),
            Task::FillStart(expression) => self.fill_start(expression),
            Task::Fill {
                expression,
                initializer,
                next,
                length,
                base,
                fixed,
            } => self.fill(expression, initializer, next, length, base, fixed),
            Task::Subject(expression) => self.subject(expression),
            Task::Arm(cursor) => self.arm(cursor),
            Task::Test(cursor) => self.test(cursor),
            Task::Guard(cursor) => self.guard(cursor),
        }
    }

    fn frame(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("the root frame stays")
    }

    fn bind(&mut self, id: usize, value: Value) {
        self.frame().locals.insert(id, value);
    }

    fn unit(&mut self, template: &TypedExpr) {
        self.stack.push(Value::leaf(TypedExprKind::Unit, template));
    }

    #[inline(never)]
    fn eval(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        use TypedExprKind as K;
        let span = expression.span;
        self.charge(1, span)?;
        if let Some(id) = constant_id(expression).filter(|id| self.machine.constants.contains(id)) {
            return self.constant(id, span);
        }
        match &expression.kind {
            K::Int(_) | K::Float(_) | K::Rational(_) | K::String(_) | K::Bool(_) | K::Unit => {
                self.stack
                    .push(Value::leaf(expression.kind.clone(), expression));
            }
            // A literal whose type inference settled; specialization would write it like this.
            K::GenericInteger(value, negative) => {
                let (kind, _) = Checker::integer_literal(
                    *value,
                    None,
                    Some(&expression.ty),
                    *negative,
                    span,
                    &self.machine.types,
                )?;
                self.stack.push(Value::leaf(kind, expression));
            }
            K::GenericFloat(value) => {
                let kind = if let Some((bits, scale)) = expression.ty.fixed_point_scale() {
                    TypedExprKind::Int(crate::numeric::fixed_point_literal(
                        value, bits, scale, false, span,
                    )?)
                } else if let Type::Rational(bits) = expression.ty {
                    TypedExprKind::Rational(Box::new(crate::numeric::rational_literal(
                        value, bits, false, span,
                    )?))
                } else {
                    TypedExprKind::Float(crate::numeric::float_literal(
                        value,
                        &expression.ty,
                        span,
                    )?)
                };
                self.stack.push(Value::leaf(kind, expression));
            }
            K::Local(id) => {
                let size = self
                    .frame()
                    .locals
                    .get(id)
                    .map(|value| value.size)
                    .ok_or_else(|| unsupported(span))?;
                self.charge(size, span)?;
                let value = self.frame().locals[id].clone();
                self.stack.push(value.relabel(expression));
            }
            K::Unary(_, operand)
            | K::Cast(operand)
            | K::SaturatingIndex(operand)
            | K::NewLiteral(operand) => {
                self.tasks.push(Task::Finish(expression));
                self.tasks.push(Task::Eval(operand));
            }
            K::Binary(BinaryOp::Pipe, left, right) => {
                if let K::Function(FunctionRef::Builtin(instance)) =
                    &rules::peel_callable_cast(right).kind
                    && instance.builtin == Builtin::FixedArrayInit
                {
                    return self.start_fixed_array_init(expression, left);
                }
                self.tasks.push(Task::FinishPipe(expression));
                if let K::Call(_, pre_args) = &right.kind {
                    for argument in pre_args.iter().rev() {
                        self.tasks.push(Task::Eval(argument));
                    }
                }
                self.tasks.push(Task::Eval(left));
            }
            K::Binary(BinaryOp::And | BinaryOp::Or, left, _) => {
                self.tasks.push(Task::Logic(expression));
                self.tasks.push(Task::Eval(left));
            }
            K::Binary(_, left, right) => {
                self.tasks.push(Task::Finish(expression));
                self.tasks.push(Task::Eval(right));
                self.tasks.push(Task::Eval(left));
            }
            K::If { condition, .. } => {
                self.tasks.push(Task::Branch(expression));
                self.tasks.push(Task::Eval(condition));
            }
            K::Block { bindings, result } => {
                self.tasks.push(Task::Relabel(expression));
                self.tasks.push(Task::Eval(result));
                for (local, value) in bindings.iter().rev() {
                    self.tasks.push(Task::Bind(local.id));
                    self.tasks.push(Task::Eval(value));
                }
            }
            K::While { .. } => {
                let height = self.stack.len();
                self.tasks.push(Task::Loop(Loop::While(expression), height));
            }
            K::ForRange {
                start,
                step,
                finish,
                ..
            } => {
                self.tasks.push(Task::RangeStart(expression));
                self.tasks.push(Task::Eval(finish));
                self.tasks.push(Task::Eval(step));
                self.tasks.push(Task::Eval(start));
            }
            K::ForEach { source, .. } => {
                self.tasks.push(Task::EachStart(expression));
                self.tasks.push(Task::Eval(source));
            }
            K::Match { value, .. } => {
                self.tasks.push(Task::Subject(expression));
                self.tasks.push(Task::Eval(value));
            }
            K::Break | K::Continue => {
                return self.jump(matches!(expression.kind, K::Break), expression);
            }
            K::Assign(target, value) => {
                if let K::Local(id) = target.kind {
                    self.tasks.push(Task::Assign(id, expression));
                    self.tasks.push(Task::Eval(value));
                } else {
                    let Some((_, steps)) = Self::assign_steps(target) else {
                        return Err(unsupported(span));
                    };
                    self.tasks.push(Task::AssignPlace(expression));
                    for step in steps.iter().rev() {
                        if let Step::Index(index) = step {
                            self.tasks.push(Task::Eval(bound_inner(index)));
                        }
                    }
                    self.tasks.push(Task::Eval(value));
                }
            }
            K::NewArray(length, _) => {
                self.tasks.push(Task::FillStart(expression));
                self.tasks.push(Task::Eval(length));
            }
            K::Call(callee, arguments) => match &callee.kind {
                K::Function(FunctionRef::User(id))
                    if self.machine.const_functions.contains(id)
                        && arguments.len() == self.machine.functions[*id].parameters.len() =>
                {
                    self.tasks.push(Task::Invoke(expression));
                    for argument in arguments.iter().rev() {
                        self.tasks.push(Task::Eval(argument));
                    }
                }
                K::Function(FunctionRef::User(id))
                    if rules::const_std_string_op(&self.machine.functions[*id]).is_some()
                        && arguments.len() == 3 =>
                {
                    self.tasks.push(Task::Finish(expression));
                    for argument in arguments.iter().rev() {
                        self.tasks.push(Task::Eval(argument));
                    }
                }
                K::Function(FunctionRef::Builtin(instance))
                    if instance.builtin == Builtin::FixedArrayInit && arguments.len() == 1 =>
                {
                    return self.start_fixed_array_init(expression, &arguments[0]);
                }
                K::Function(FunctionRef::Builtin(instance))
                    if rules::is_const_builtin(instance.builtin)
                        && arguments.len() == instance.builtin.scheme().parameters.len() =>
                {
                    self.tasks.push(Task::Finish(expression));
                    for argument in arguments.iter().rev() {
                        self.tasks.push(Task::Eval(argument));
                    }
                }
                _ => return Err(unsupported(span)),
            },
            K::Slice { value, start, end } => {
                if expression.ty.is_view() || expression.ty.slice_element().is_none() {
                    return Err(unsupported(span));
                }
                if let Some(id) =
                    constant_id(value).filter(|id| self.machine.constants.contains(id))
                {
                    self.tasks.push(Task::SliceConst(expression, id));
                    if let Some(end) = end {
                        self.tasks.push(Task::Eval(bound_inner(end)));
                    }
                    if let Some(start) = start {
                        self.tasks.push(Task::Eval(bound_inner(start)));
                    }
                } else if let Some((_, steps, Read::Value)) = Self::place_of(value) {
                    self.tasks.push(Task::SlicePlace(expression));
                    if let Some(end) = end {
                        self.tasks.push(Task::Eval(bound_inner(end)));
                    }
                    if let Some(start) = start {
                        self.tasks.push(Task::Eval(bound_inner(start)));
                    }
                    for step in steps.iter().rev() {
                        if let Step::Index(index) = step {
                            self.tasks.push(Task::Eval(bound_inner(index)));
                        }
                    }
                } else {
                    self.tasks.push(Task::Finish(expression));
                    if let Some(end) = end {
                        self.tasks.push(Task::Eval(bound_inner(end)));
                    }
                    if let Some(start) = start {
                        self.tasks.push(Task::Eval(bound_inner(start)));
                    }
                    self.tasks.push(Task::Eval(value));
                }
            }
            K::Index(..)
            | K::Field(..)
            | K::Length(_)
            | K::StringLength(_)
            | K::UnionTag(_)
            | K::UnionPayload { .. }
            | K::Borrow(_, false)
            | K::BorrowOperand(_)
            | K::Dereference(_)
            | K::ReferenceOperand(_) => return self.eval_projection(expression),
            K::Array(values) | K::Tuple(values) => {
                self.tasks.push(Task::Finish(expression));
                for value in values.iter().rev() {
                    self.tasks.push(Task::Eval(value));
                }
            }
            K::Record(fields) => {
                self.tasks.push(Task::Finish(expression));
                for (_, value) in fields.iter().rev() {
                    self.tasks.push(Task::Eval(value));
                }
            }
            K::RecordUpdate { base, fields } => {
                self.tasks.push(Task::Finish(expression));
                for (_, value) in fields.iter().rev() {
                    self.tasks.push(Task::Eval(value));
                }
                self.tasks.push(Task::Eval(base));
            }
            K::Construct { payload, .. } => {
                self.tasks.push(Task::Finish(expression));
                if let Some(payload) = payload {
                    self.tasks.push(Task::Eval(payload));
                }
            }
            K::Error
            | K::Function(_)
            | K::GenericFunction(..)
            | K::Method(..)
            | K::TypeFunction { .. }
            | K::HostCall(..)
            | K::Lambda { .. }
            | K::Closure(..)
            | K::RoutineGo(_)
            | K::SelectWait(_)
            | K::Parallel(..)
            | K::StructuralCompare(..)
            | K::StructuralHash(_)
            | K::StructuralDisplay(_)
            | K::Interpolated(_)
            | K::List(_)
            | K::ListTail(..)
            | K::NewList(..)
            | K::FromEnd { .. }
            | K::Borrow(_, true)
            | K::CaseConstructor { .. }
            | K::Checked(_)
            | K::Try(_)
            | K::RaisedException
            | K::Reraise
            | K::DynDispatch { .. }
            | K::Static(_) => return Err(unsupported(span)),
        }
        Ok(())
    }

    fn constant(&mut self, id: usize, span: Span) -> Result<(), Diagnostic> {
        let Some(value) = self.machine.values.get(&id) else {
            return Err(failure(
                DiagnosticKind::ConstCycle,
                span,
                "cyclic const definition; break the cycle or make one value a function",
            ));
        };
        let value = value.clone();
        self.charge(value.size, span)?;
        self.stack.push(value);
        Ok(())
    }

    /// Combines the values of the operands of `expression`, which `eval` evaluated left to right.
    #[inline(never)]
    fn finish(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        use TypedExprKind as K;
        let span = expression.span;
        match &expression.kind {
            K::Unary(operator, _) => {
                let operand = self.pop(span)?;
                let kind = unary(*operator, &operand.expr, span)?;
                self.stack.push(Value::leaf(kind, expression));
            }
            K::Cast(_) => {
                let operand = self.pop(span)?;
                let kind = cast(&operand.expr, &expression.ty, span)?;
                self.stack.push(Value::leaf(kind, expression));
            }
            K::SaturatingIndex(_) => {
                let operand = self.pop(span)?;
                let (TypedExprKind::Int(value), Type::Integer(bits, signed_type)) =
                    (&operand.expr.kind, &operand.expr.ty)
                else {
                    return Err(unsupported(span));
                };
                let wide = if *signed_type {
                    signed(*value, *bits)
                } else {
                    i128::try_from(*value).unwrap_or(i128::MAX)
                };
                let index = wide.clamp(i128::from(i64::MIN), i128::from(i64::MAX));
                let kind = TypedExprKind::Int(index as u128 & mask(64));
                self.stack.push(Value::leaf(kind, expression));
            }
            K::Binary(operator, ..) => {
                let right = self.pop(span)?;
                let left = self.pop(span)?;
                let kind = binary(*operator, &left.expr, &right.expr, span)?;
                self.stack.push(Value::leaf(kind, expression));
            }
            K::NewLiteral(_) => {
                let value = self.pop(span)?;
                self.stack.push(value.relabel(expression));
            }
            K::Array(values) => {
                let items = self.take(values.len());
                let value = self.aggregate(expression, items, TypedExprKind::Array)?;
                self.stack.push(value);
            }
            K::Tuple(values) => {
                let items = self.take(values.len());
                let value = self.aggregate(expression, items, TypedExprKind::Tuple)?;
                self.stack.push(value);
            }
            K::Record(fields) => {
                let items = self.take(fields.len());
                let indices: Vec<usize> = fields.iter().map(|(index, _)| *index).collect();
                let value = self.aggregate(expression, items, |children| {
                    TypedExprKind::Record(indices.into_iter().zip(children).collect())
                })?;
                self.stack.push(value);
            }
            K::RecordUpdate { fields, .. } => {
                let updates = self.take(fields.len());
                let base = self.pop(span)?;
                let TypedExprKind::Record(existing) = base.expr.kind else {
                    return Err(unsupported(span));
                };
                let mut updates: BTreeMap<usize, Value> = fields
                    .iter()
                    .map(|(index, _)| *index)
                    .zip(updates)
                    .collect();
                let (indices, items): (Vec<usize>, Vec<Value>) = existing
                    .into_iter()
                    .map(|(index, value)| match updates.remove(&index) {
                        Some(update) => (index, update),
                        None => (index, Value::measured(value)),
                    })
                    .unzip();
                let value = self.aggregate(expression, items, |children| {
                    TypedExprKind::Record(indices.into_iter().zip(children).collect())
                })?;
                self.stack.push(value);
            }
            K::Construct {
                union_id,
                case_id,
                payload,
            } => {
                let items = self.take(usize::from(payload.is_some()));
                let (union_id, case_id, present) = (*union_id, *case_id, payload.is_some());
                let value =
                    self.aggregate(expression, items, |mut children| TypedExprKind::Construct {
                        union_id,
                        case_id,
                        payload: present.then(|| Box::new(children.remove(0))),
                    })?;
                self.stack.push(value);
            }
            K::Call(callee, arguments) => match &callee.kind {
                K::Function(FunctionRef::Builtin(instance)) => {
                    let args = self.take(arguments.len());
                    let value = self.eval_builtin(instance, args, expression)?;
                    self.stack.push(value);
                }
                K::Function(FunctionRef::User(id)) => {
                    let Some(op) = rules::const_std_string_op(&self.machine.functions[*id]) else {
                        return Err(unsupported(span));
                    };
                    let args = self.take(arguments.len());
                    let value = self.eval_std_string_op(op, args, expression)?;
                    self.stack.push(value);
                }
                _ => return Err(unsupported(span)),
            },
            K::Slice { start, end, .. } => {
                let raw_end = match end {
                    Some(_) => {
                        Some(integer(&self.pop(span)?.expr).ok_or_else(|| unsupported(span))?)
                    }
                    None => None,
                };
                let raw_start = match start {
                    Some(_) => {
                        Some(integer(&self.pop(span)?.expr).ok_or_else(|| unsupported(span))?)
                    }
                    None => None,
                };
                let base = self.pop(span)?;
                let (K::Array(items) | K::Tuple(items)) = base.expr.kind else {
                    return Err(unsupported(span));
                };
                let (lo, hi) = slice_bounds(
                    start.as_deref(),
                    raw_start,
                    end.as_deref(),
                    raw_end,
                    items.len(),
                    span,
                )?;
                let selected: Vec<Value> = items
                    .into_iter()
                    .skip(lo)
                    .take(hi - lo)
                    .map(Value::measured)
                    .collect();
                let value = self.aggregate(expression, selected, TypedExprKind::Array)?;
                self.stack.push(value);
            }
            K::Index(..)
            | K::Field(..)
            | K::Length(_)
            | K::StringLength(_)
            | K::UnionTag(_)
            | K::UnionPayload { .. } => return self.finish_projection(expression),
            _ => return Err(unsupported(span)),
        }
        Ok(())
    }

    /// An aggregate of `items`, whose tree may not nest deeper than the compiler allows.
    fn aggregate(
        &mut self,
        expression: &TypedExpr,
        items: Vec<Value>,
        make: impl FnOnce(Vec<TypedExpr>) -> TypedExprKind,
    ) -> Result<Value, Diagnostic> {
        let depth = 1 + items.iter().map(|item| item.depth).max().unwrap_or(0);
        if depth > MAX_NESTING {
            return Err(limit(expression.span));
        }
        let size = 1 + items.iter().map(|item| item.size).sum::<usize>();
        let children = items.into_iter().map(|item| item.expr).collect();
        Ok(Value {
            expr: TypedExpr {
                kind: make(children),
                ty: expression.ty.clone(),
                span: expression.span,
            },
            size,
            depth,
        })
    }

    fn truth(&mut self, span: Span) -> Result<bool, Diagnostic> {
        match self.pop(span)?.expr.kind {
            TypedExprKind::Bool(value) => Ok(value),
            _ => Err(failure(
                DiagnosticKind::ConstConditionNotBool,
                span,
                "a const condition must be bool",
            )),
        }
    }

    fn branch(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let TypedExprKind::If {
            then_branch,
            else_branch,
            ..
        } = &expression.kind
        else {
            return Err(unsupported(expression.span));
        };
        let chosen = if self.truth(expression.span)? {
            then_branch
        } else {
            else_branch
        };
        self.tasks.push(Task::Relabel(expression));
        self.tasks.push(Task::Eval(chosen));
        Ok(())
    }

    fn logic(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let TypedExprKind::Binary(operator, _, right) = &expression.kind else {
            return Err(unsupported(expression.span));
        };
        let left = self.pop(expression.span)?;
        let decided = matches!(
            (operator, &left.expr.kind),
            (BinaryOp::And, TypedExprKind::Bool(false)) | (BinaryOp::Or, TypedExprKind::Bool(true))
        );
        if decided {
            self.stack.push(left.relabel(expression));
        } else {
            self.tasks.push(Task::Relabel(expression));
            self.tasks.push(Task::Eval(right));
        }
        Ok(())
    }

    fn invoke(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let TypedExprKind::Call(callee, arguments) = &expression.kind else {
            return Err(unsupported(expression.span));
        };
        let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
            return Err(unsupported(expression.span));
        };
        let arguments = self.take(arguments.len());
        self.call(id, arguments, expression.span)
    }

    fn call(&mut self, id: usize, arguments: Vec<Value>, span: Span) -> Result<(), Diagnostic> {
        if self.frames.len() > MAX_NESTING {
            return Err(failure(
                DiagnosticKind::ConstCallDepthLimit,
                span,
                format!(
                    "const evaluation exceeds the compiler limit of {MAX_NESTING} nested const def calls; reduce the recursion depth or compute the value at runtime"
                ),
            ));
        }
        let functions: &'a [CheckedFunction] = self.machine.functions;
        let function = &functions[id];
        let locals = function
            .parameters
            .iter()
            .map(|parameter| parameter.id)
            .zip(arguments)
            .collect();
        self.frames.push(Frame {
            locals,
            stack: self.stack.len(),
        });
        self.tasks.push(Task::Return);
        self.tasks.push(Task::Eval(&function.body));
        Ok(())
    }

    /// `break` leaves the innermost loop and `continue` starts its next round; both drop the work
    /// that the round had pending.
    fn jump(&mut self, breaking: bool, expression: &TypedExpr) -> Result<(), Diagnostic> {
        while let Some(task) = self.tasks.pop() {
            if let Task::Loop(state, height) = task {
                self.stack.truncate(height);
                if breaking {
                    self.unit(expression);
                } else {
                    self.tasks.push(Task::Loop(state, height));
                }
                return Ok(());
            }
        }
        Err(unsupported(expression.span))
    }

    fn run_loop(&mut self, state: Loop<'a>, height: usize) -> Result<(), Diagnostic> {
        match state {
            Loop::While(expression) => {
                let TypedExprKind::While { condition, .. } = &expression.kind else {
                    return Err(unsupported(expression.span));
                };
                self.tasks.push(Task::Loop(Loop::While(expression), height));
                self.tasks.push(Task::WhileTest(expression));
                self.tasks.push(Task::Eval(condition));
            }
            Loop::Range {
                expression,
                current,
                step,
                finish,
                active,
            } => {
                let TypedExprKind::ForRange {
                    local,
                    body,
                    descending,
                    ..
                } = &expression.kind
                else {
                    return Err(unsupported(expression.span));
                };
                let Type::Integer(bits, signed) = local.ty else {
                    return Err(unsupported(expression.span));
                };
                if !active {
                    self.unit(expression);
                    return Ok(());
                }
                self.bind(
                    local.id,
                    Value::leaf(
                        TypedExprKind::Int(current),
                        &TypedExpr {
                            kind: TypedExprKind::Unit,
                            ty: local.ty.clone(),
                            span: expression.span,
                        },
                    ),
                );
                let (next, active) = advance(current, step, finish, bits, signed, *descending);
                self.tasks.push(Task::Loop(
                    Loop::Range {
                        expression,
                        current: next,
                        step,
                        finish,
                        active,
                    },
                    height,
                ));
                self.tasks.push(Task::Discard);
                self.tasks.push(Task::Eval(body));
            }
            Loop::Each { expression, source } => {
                let TypedExprKind::ForEach { local, body, .. } = &expression.kind else {
                    return Err(unsupported(expression.span));
                };
                let mut source = source;
                let item = match &mut source {
                    Source::Items(items) => items.next().map(Value::measured),
                    Source::Units(units) => units.next().map(|unit| {
                        Value::leaf(
                            TypedExprKind::Int(u128::from(unit)),
                            &TypedExpr {
                                kind: TypedExprKind::Unit,
                                ty: local.ty.clone(),
                                span: expression.span,
                            },
                        )
                    }),
                    Source::Bytes(bytes) => bytes.next().map(|byte| {
                        Value::leaf(
                            TypedExprKind::Int(u128::from(byte)),
                            &TypedExpr {
                                kind: TypedExprKind::Unit,
                                ty: local.ty.clone(),
                                span: expression.span,
                            },
                        )
                    }),
                };
                let Some(item) = item else {
                    self.unit(expression);
                    return Ok(());
                };
                self.bind(local.id, item);
                self.tasks
                    .push(Task::Loop(Loop::Each { expression, source }, height));
                self.tasks.push(Task::Discard);
                self.tasks.push(Task::Eval(body));
            }
        }
        Ok(())
    }

    fn while_test(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let TypedExprKind::While { body, .. } = &expression.kind else {
            return Err(unsupported(expression.span));
        };
        if self.truth(expression.span)? {
            self.tasks.push(Task::Discard);
            self.tasks.push(Task::Eval(body));
        } else {
            self.tasks.pop();
            self.unit(expression);
        }
        Ok(())
    }

    fn range_start(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let TypedExprKind::ForRange {
            local,
            descending,
            exclusive,
            start_open,
            ..
        } = &expression.kind
        else {
            return Err(unsupported(expression.span));
        };
        let Type::Integer(bits, signed_type) = local.ty else {
            return Err(unsupported(expression.span));
        };
        let (Some(finish), Some(step), Some(start)) = (
            self.stack.pop().and_then(|value| integer(&value.expr)),
            self.stack.pop().and_then(|value| integer(&value.expr)),
            self.stack.pop().and_then(|value| integer(&value.expr)),
        ) else {
            return Err(unsupported(expression.span));
        };
        if step == 0 {
            return Err(trapped(
                expression.span,
                "range step is zero; use a nonzero step",
            ));
        }
        let mut start = start;
        let mut finish = finish;
        let mut nonempty = true;
        if *start_open {
            let type_max = if signed_type {
                (1u128 << (bits - 1)) - 1
            } else {
                mask(bits)
            };
            if start == type_max {
                nonempty = false;
            } else {
                start = start.wrapping_add(1) & mask(bits);
            }
        }
        // A22 `start ..< finish`: a non-empty range runs as the closed range that ends one value
        // before `finish`, in the direction of the step.
        if nonempty && *exclusive {
            let up = !signed_type || signed(step, bits) > 0;
            let (below, above) = if signed_type {
                (
                    signed(start, bits) < signed(finish, bits),
                    signed(start, bits) > signed(finish, bits),
                )
            } else {
                (start < finish, start > finish)
            };
            nonempty = if up { below } else { above };
            if nonempty {
                finish = if up {
                    finish.wrapping_sub(1) & mask(bits)
                } else {
                    finish.wrapping_add(1) & mask(bits)
                };
            }
        }
        let height = self.stack.len();
        self.tasks.push(Task::Loop(
            Loop::Range {
                expression,
                current: start,
                step,
                finish,
                active: nonempty && within(start, step, finish, bits, signed_type, *descending),
            },
            height,
        ));
        Ok(())
    }

    fn each_start(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let source = self.pop(expression.span)?;
        let source = match source.expr.kind {
            TypedExprKind::Array(items) => Source::Items(items.into_iter()),
            TypedExprKind::String(StringLiteral::Utf16(units)) => Source::Units(units.into_iter()),
            TypedExprKind::String(StringLiteral::Utf8(text)) => {
                Source::Bytes(text.into_bytes().into_iter())
            }
            _ => return Err(unsupported(expression.span)),
        };
        let height = self.stack.len();
        self.tasks
            .push(Task::Loop(Loop::Each { expression, source }, height));
        Ok(())
    }

    fn start_fixed_array_init(
        &mut self,
        expression: &'a TypedExpr,
        initializer: &'a TypedExpr,
    ) -> Result<(), Diagnostic> {
        let span = expression.span;
        let Some(length) = expression.ty.fixed_length() else {
            return Err(unsupported(span));
        };
        let length = usize::try_from(length).map_err(|_| limit(span))?;
        if length > *self.machine.remaining {
            return Err(limit(span));
        }
        self.tasks.push(Task::Fill {
            expression,
            initializer: rules::peel_callable_cast(initializer),
            next: 0,
            length,
            base: self.stack.len(),
            fixed: true,
        });
        Ok(())
    }

    fn fill_start(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let span = expression.span;
        let TypedExprKind::NewArray(_, initializer) = &expression.kind else {
            return Err(unsupported(span));
        };
        let length = self.pop(span)?;
        let Some(length) = integer(&length.expr) else {
            return Err(unsupported(span));
        };
        if length >> 63 != 0 {
            return Err(trapped(
                span,
                "negative array length; use a length of at least 0",
            ));
        }
        let length = length as usize;
        if length > *self.machine.remaining {
            return Err(limit(span));
        }
        self.tasks.push(Task::Fill {
            expression,
            initializer: rules::peel_callable_cast(initializer),
            next: 0,
            length,
            base: self.stack.len(),
            fixed: false,
        });
        Ok(())
    }

    fn fill(
        &mut self,
        expression: &'a TypedExpr,
        initializer: &'a TypedExpr,
        next: usize,
        length: usize,
        base: usize,
        fixed: bool,
    ) -> Result<(), Diagnostic> {
        let span = expression.span;
        if next == length {
            let items = self.stack.split_off(base);
            let make = if fixed {
                TypedExprKind::Tuple
            } else {
                TypedExprKind::Array
            };
            let value = self.aggregate(expression, items, make)?;
            self.stack.push(value);
            return Ok(());
        }
        self.tasks.push(Task::Fill {
            expression,
            initializer,
            next: next + 1,
            length,
            base,
            fixed,
        });
        match &initializer.kind {
            TypedExprKind::Lambda {
                parameters, body, ..
            } if parameters.len() == 1 => {
                let index = Value::leaf(
                    TypedExprKind::Int(next as u128),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: parameters[0].ty.clone(),
                        span,
                    },
                );
                self.bind(parameters[0].id, index);
                self.tasks.push(Task::Eval(body));
                Ok(())
            }
            TypedExprKind::Function(FunctionRef::User(id))
                if self.machine.const_functions.contains(id) =>
            {
                let index = Value::leaf(
                    TypedExprKind::Int(next as u128),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::I64,
                        span,
                    },
                );
                self.call(*id, vec![index], span)
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if rules::is_const_builtin(instance.builtin)
                    && instance.builtin != Builtin::FixedArrayInit
                    && instance.builtin.scheme().parameters.len() == 1 =>
            {
                let Some(element_ty) = (match &expression.ty {
                    Type::Array(el) | Type::FixedArray(el, _) => Some(el.as_ref().clone()),
                    _ => None,
                }) else {
                    return Err(unsupported(span));
                };
                let index = Value::leaf(
                    TypedExprKind::Int(next as u128),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::I64,
                        span,
                    },
                );
                let element_template = TypedExpr {
                    kind: TypedExprKind::Unit,
                    ty: element_ty,
                    span,
                };
                let value = self.eval_builtin(instance, vec![index], &element_template)?;
                self.stack.push(value);
                Ok(())
            }
            _ => Err(unsupported(span)),
        }
    }

    fn subject(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let TypedExprKind::Match { local, .. } = &expression.kind else {
            return Err(unsupported(expression.span));
        };
        let value = self.pop(expression.span)?;
        self.bind(local.id, value);
        self.tasks.push(Task::Relabel(expression));
        self.tasks.push(Task::Arm(Cursor {
            expression,
            arm: 0,
            alternative: 0,
            step: 0,
        }));
        Ok(())
    }

    fn arms(cursor: Cursor<'a>) -> Result<&'a [TypedMatchArm], Diagnostic> {
        match &cursor.expression.kind {
            TypedExprKind::Match { arms, .. } => Ok(arms),
            _ => Err(unsupported(cursor.expression.span)),
        }
    }

    /// Tries the step `cursor.step` of the alternative: a failed test moves on to the next
    /// alternative, and then the next arm. An arm whose guard fails also moves on to the next arm.
    fn arm(&mut self, cursor: Cursor<'a>) -> Result<(), Diagnostic> {
        let arms = Self::arms(cursor)?;
        let Some(arm) = arms.get(cursor.arm) else {
            return Err(trapped(
                cursor.expression.span,
                "no pattern matched; handle every value or compute it at runtime",
            ));
        };
        let Some(alternative) = arm.alternatives.get(cursor.alternative) else {
            self.tasks.push(Task::Arm(Cursor {
                arm: cursor.arm + 1,
                alternative: 0,
                step: 0,
                ..cursor
            }));
            return Ok(());
        };
        match alternative.steps.get(cursor.step) {
            Some(PatternStep::Test(condition)) => {
                self.tasks.push(Task::Test(cursor));
                self.tasks.push(Task::Eval(condition));
            }
            Some(PatternStep::Bind(local, value)) => {
                self.tasks.push(Task::Arm(Cursor {
                    step: cursor.step + 1,
                    ..cursor
                }));
                self.tasks.push(Task::Bind(local.id));
                self.tasks.push(Task::Eval(value));
            }
            None => {
                match &arm.guard {
                    Some(guard) => {
                        self.tasks.push(Task::Guard(cursor));
                        self.tasks.push(Task::Eval(guard));
                    }
                    None => self.tasks.push(Task::Eval(&arm.body)),
                }
                for (local, projection) in alternative.bindings.iter().rev() {
                    self.tasks.push(Task::Bind(local.id));
                    self.tasks.push(Task::Eval(projection));
                }
            }
        }
        Ok(())
    }

    fn test(&mut self, cursor: Cursor<'a>) -> Result<(), Diagnostic> {
        let passed = self.truth(cursor.expression.span)?;
        self.tasks.push(Task::Arm(if passed {
            Cursor {
                step: cursor.step + 1,
                ..cursor
            }
        } else {
            Cursor {
                alternative: cursor.alternative + 1,
                step: 0,
                ..cursor
            }
        }));
        Ok(())
    }

    fn guard(&mut self, cursor: Cursor<'a>) -> Result<(), Diagnostic> {
        let arms = Self::arms(cursor)?;
        if self.truth(cursor.expression.span)? {
            self.tasks.push(Task::Eval(&arms[cursor.arm].body));
        } else {
            self.tasks.push(Task::Arm(Cursor {
                arm: cursor.arm + 1,
                alternative: 0,
                step: 0,
                ..cursor
            }));
        }
        Ok(())
    }

    /// The local that a chain of fields, payloads, and elements starts at, the steps from it, and
    /// what the read of the whole expression yields; `None` when the base is not a local.
    fn place_of(expression: &'a TypedExpr) -> Option<(usize, Vec<Step<'a>>, Read)> {
        use TypedExprKind as K;
        let (mut current, read) = match &expression.kind {
            K::Length(base) => (base.as_ref(), Read::Length),
            K::StringLength(base) => (base.as_ref(), Read::StringLength),
            K::UnionTag(base) => (base.as_ref(), Read::Tag),
            _ => (expression, Read::Value),
        };
        let mut steps = Vec::new();
        loop {
            match &current.kind {
                K::Local(id) => {
                    steps.reverse();
                    return Some((*id, steps, read));
                }
                K::Field(base, index) => {
                    steps.push(Step::Field(*index));
                    current = base;
                }
                K::UnionPayload { value, .. } => {
                    steps.push(Step::Payload);
                    current = value;
                }
                K::Index(base, index) => {
                    steps.push(Step::Index(index));
                    current = base;
                }
                K::Borrow(base, false)
                | K::BorrowOperand(base)
                | K::Dereference(base)
                | K::ReferenceOperand(base) => {
                    current = base;
                }
                _ => return None,
            }
        }
    }

    /// A field, element, length, or tag. A local is read in place, so that an element of a big
    /// array does not copy the array; any other base is evaluated whole first.
    fn eval_projection(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let Some((_, steps, _)) = Self::place_of(expression) else {
            use TypedExprKind as K;
            match &expression.kind {
                K::Borrow(base, false)
                | K::BorrowOperand(base)
                | K::Dereference(base)
                | K::ReferenceOperand(base) => {
                    self.tasks.push(Task::Relabel(expression));
                    self.tasks.push(Task::Eval(base));
                }
                K::Index(base, index) => {
                    self.tasks.push(Task::Finish(expression));
                    self.tasks.push(Task::Eval(bound_inner(index)));
                    self.tasks.push(Task::Eval(base));
                }
                K::Field(base, _)
                | K::Length(base)
                | K::StringLength(base)
                | K::UnionTag(base)
                | K::UnionPayload { value: base, .. } => {
                    self.tasks.push(Task::Finish(expression));
                    self.tasks.push(Task::Eval(base));
                }
                _ => return Err(unsupported(expression.span)),
            }
            return Ok(());
        };
        self.tasks.push(Task::Place(expression));
        for step in steps.iter().rev() {
            if let Step::Index(index) = step {
                self.tasks.push(Task::Eval(bound_inner(index)));
            }
        }
        Ok(())
    }

    fn read_place(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let span = expression.span;
        let Some((root, steps, read)) = Self::place_of(expression) else {
            return Err(unsupported(span));
        };
        let operands = steps
            .iter()
            .filter(|step| matches!(step, Step::Index(_)))
            .count();
        let mut indices = self.take(operands).into_iter();
        let frame = self.frames.last().expect("the root frame stays");
        let Some(local) = frame.locals.get(&root) else {
            return Err(unsupported(span));
        };
        let mut current = &local.expr;
        let mut scalar: Option<TypedExpr> = None;
        for step in &steps {
            if scalar.is_some() {
                return Err(unsupported(span));
            }
            match (step, &current.kind) {
                (Step::Field(index), TypedExprKind::Record(fields)) => {
                    let Some((_, field)) = fields.iter().find(|(field, _)| field == index) else {
                        return Err(unsupported(span));
                    };
                    current = field;
                }
                (Step::Field(index), TypedExprKind::Tuple(items)) => {
                    let Some(item) = items.get(*index) else {
                        return Err(unsupported(span));
                    };
                    current = item;
                }
                (
                    Step::Payload,
                    TypedExprKind::Construct {
                        payload: Some(payload),
                        ..
                    },
                ) => current = payload,
                (Step::Index(index_expr), kind) => {
                    let index = indices.next().and_then(|value| integer(&value.expr));
                    let Some(index) = index else {
                        return Err(unsupported(span));
                    };
                    match kind {
                        // A fixed-length array literal is a tuple-like node of the array type.
                        TypedExprKind::Array(items) | TypedExprKind::Tuple(items) => {
                            let pos = resolve_bound(index_expr, index, items.len());
                            let Some(item) =
                                usize::try_from(pos).ok().and_then(|index| items.get(index))
                            else {
                                return Err(out_of_bounds(span));
                            };
                            current = item;
                        }
                        TypedExprKind::String(text) => {
                            let pos = resolve_bound(index_expr, index, string_length(text));
                            scalar = Some(string_unit(text, u128::from(pos), expression)?);
                        }
                        _ => return Err(unsupported(span)),
                    }
                }
                _ => return Err(unsupported(span)),
            }
        }
        let budget = *self.machine.remaining;
        let (value, cost) = match (scalar, read) {
            (Some(unit), Read::Value) => (Value::leaf(unit.kind, expression), 0),
            (Some(_), _) => return Err(unsupported(span)),
            (None, read) => match (read, &current.kind) {
                (Read::Value, _) => {
                    let (size, depth) = measure(current);
                    if size > budget {
                        return Err(limit(span));
                    }
                    let value = Value {
                        expr: current.clone(),
                        size,
                        depth,
                    };
                    (value.relabel(expression), size)
                }
                (Read::Length, TypedExprKind::Array(items) | TypedExprKind::Tuple(items)) => (
                    Value::leaf(TypedExprKind::Int(items.len() as u128), expression),
                    0,
                ),
                (Read::StringLength, TypedExprKind::String(text)) => (
                    Value::leaf(TypedExprKind::Int(string_length(text) as u128), expression),
                    0,
                ),
                (Read::Tag, TypedExprKind::Construct { case_id, .. }) => (
                    Value::leaf(TypedExprKind::Int(*case_id as u128), expression),
                    0,
                ),
                _ => return Err(unsupported(span)),
            },
        };
        self.charge(cost, span)?;
        self.stack.push(value);
        Ok(())
    }

    /// A field, element, length, or tag of a value that is not a local: the operands are on the
    /// stack, the base first.
    fn finish_projection(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        use TypedExprKind as K;
        let span = expression.span;
        let value = match &expression.kind {
            K::Index(_, index_expr) => {
                let index = self.pop(span)?;
                let base = self.pop(span)?;
                let Some(index) = integer(&index.expr) else {
                    return Err(unsupported(span));
                };
                match base.expr.kind {
                    K::Array(items) | K::Tuple(items) => {
                        let pos = resolve_bound(index_expr, index, items.len());
                        let Some(item) = usize::try_from(pos)
                            .ok()
                            .and_then(|index| items.into_iter().nth(index))
                        else {
                            return Err(out_of_bounds(span));
                        };
                        Value::measured(item).relabel(expression)
                    }
                    K::String(text) => {
                        let pos = resolve_bound(index_expr, index, string_length(&text));
                        Value::leaf(
                            string_unit(&text, u128::from(pos), expression)?.kind,
                            expression,
                        )
                    }
                    _ => return Err(unsupported(span)),
                }
            }
            K::Field(_, index) => {
                let base = self.pop(span)?;
                let child = match base.expr.kind {
                    K::Record(fields) => fields
                        .into_iter()
                        .find(|(field, _)| field == index)
                        .map(|(_, field)| field),
                    K::Tuple(items) => items.into_iter().nth(*index),
                    _ => None,
                };
                let Some(child) = child else {
                    return Err(unsupported(span));
                };
                Value::measured(child).relabel(expression)
            }
            K::UnionPayload { case_id, .. } => {
                let base = self.pop(span)?;
                match base.expr.kind {
                    K::Construct {
                        case_id: held,
                        payload: Some(payload),
                        ..
                    } if held == *case_id => Value::measured(*payload).relabel(expression),
                    _ => return Err(unsupported(span)),
                }
            }
            K::Length(_) => {
                let base = self.pop(span)?;
                let (K::Array(items) | K::Tuple(items)) = base.expr.kind else {
                    return Err(unsupported(span));
                };
                Value::leaf(K::Int(items.len() as u128), expression)
            }
            K::StringLength(_) => {
                let base = self.pop(span)?;
                let K::String(text) = base.expr.kind else {
                    return Err(unsupported(span));
                };
                Value::leaf(K::Int(string_length(&text) as u128), expression)
            }
            K::UnionTag(_) => {
                let base = self.pop(span)?;
                let K::Construct { case_id, .. } = base.expr.kind else {
                    return Err(unsupported(span));
                };
                Value::leaf(K::Int(case_id as u128), expression)
            }
            _ => return Err(unsupported(span)),
        };
        self.stack.push(value);
        Ok(())
    }

    fn assign_steps(target: &'a TypedExpr) -> Option<(usize, Vec<Step<'a>>)> {
        use TypedExprKind as K;
        let mut current = target;
        let mut steps = Vec::new();
        loop {
            match &current.kind {
                K::Local(id) => {
                    steps.reverse();
                    return Some((*id, steps));
                }
                K::Field(base, index) => {
                    steps.push(Step::Field(*index));
                    current = base;
                }
                K::Index(base, index) => {
                    steps.push(Step::Index(index));
                    current = base;
                }
                _ => return None,
            }
        }
    }

    fn assign_place(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let span = expression.span;
        let TypedExprKind::Assign(target, _) = &expression.kind else {
            return Err(unsupported(span));
        };
        let Some((root, steps)) = Self::assign_steps(target) else {
            return Err(unsupported(span));
        };
        let operands = steps
            .iter()
            .filter(|step| matches!(step, Step::Index(_)))
            .count();
        let mut indices = self.take(operands).into_iter();
        let rhs = self.pop(span)?;
        if steps.len() + rhs.depth > MAX_NESTING {
            return Err(limit(span));
        }
        let Some(local) = self
            .frames
            .last_mut()
            .expect("the root frame stays")
            .locals
            .get_mut(&root)
        else {
            return Err(unsupported(span));
        };
        let mut current = &mut local.expr;
        for step in &steps {
            match (step, &mut current.kind) {
                (Step::Field(index), TypedExprKind::Record(fields)) => {
                    let Some((_, field)) = fields.iter_mut().find(|(field, _)| field == index)
                    else {
                        return Err(unsupported(span));
                    };
                    current = field;
                }
                (Step::Field(index), TypedExprKind::Tuple(items)) => {
                    let Some(item) = items.get_mut(*index) else {
                        return Err(unsupported(span));
                    };
                    current = item;
                }
                (
                    Step::Index(index_expr),
                    TypedExprKind::Array(items) | TypedExprKind::Tuple(items),
                ) => {
                    let Some(index) = indices.next().and_then(|value| integer(&value.expr)) else {
                        return Err(unsupported(span));
                    };
                    let pos = resolve_bound(index_expr, index, items.len());
                    let Some(item) = usize::try_from(pos)
                        .ok()
                        .and_then(|index| items.get_mut(index))
                    else {
                        return Err(out_of_bounds(target.span));
                    };
                    current = item;
                }
                _ => return Err(unsupported(span)),
            }
        }
        let (old_size, old_depth) = measure(current);
        *current = rhs.expr;
        local.size = local.size - old_size + rhs.size;
        if rhs.depth >= old_depth {
            local.depth = local.depth.max(steps.len() + rhs.depth);
        } else if steps.len() + old_depth == local.depth {
            local.depth = measure(&local.expr).1;
        }
        self.unit(expression);
        Ok(())
    }

    fn finish_pipe(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        use TypedExprKind as K;
        let span = expression.span;
        let K::Binary(BinaryOp::Pipe, _, right) = &expression.kind else {
            return Err(unsupported(span));
        };
        let (callee, pre_count) = match &right.kind {
            K::Call(callee, pre_args) => (callee.as_ref(), pre_args.len()),
            _ => (right.as_ref(), 0),
        };
        let mut arguments = self.take(pre_count);
        let piped = self.pop(span)?;
        arguments.push(piped);
        match &callee.kind {
            K::CaseConstructor {
                union_id, case_id, ..
            } if arguments.len() == 1 => {
                let (union_id, case_id) = (*union_id, *case_id);
                let value = self.aggregate(expression, arguments, |mut children| K::Construct {
                    union_id,
                    case_id,
                    payload: Some(Box::new(children.remove(0))),
                })?;
                self.stack.push(value);
                Ok(())
            }
            K::Function(FunctionRef::User(id))
                if self.machine.const_functions.contains(id)
                    && arguments.len() == self.machine.functions[*id].parameters.len() =>
            {
                self.call(*id, arguments, span)
            }
            K::Function(FunctionRef::User(id))
                if rules::const_std_string_op(&self.machine.functions[*id]).is_some()
                    && arguments.len() == 3 =>
            {
                let op = rules::const_std_string_op(&self.machine.functions[*id]).unwrap();
                let value = self.eval_std_string_op(op, arguments, expression)?;
                self.stack.push(value);
                Ok(())
            }
            K::Function(FunctionRef::Builtin(instance))
                if rules::is_const_builtin(instance.builtin)
                    && arguments.len() == instance.builtin.scheme().parameters.len() =>
            {
                let value = self.eval_builtin(instance, arguments, expression)?;
                self.stack.push(value);
                Ok(())
            }
            _ => Err(failure(
                DiagnosticKind::ConstPipeNotAllowed,
                span,
                "this pipe target is not allowed in const evaluation; pipe directly into a const def or pure builtin",
            )),
        }
    }

    fn slice_items(
        &mut self,
        expression: &'a TypedExpr,
        items: &[TypedExpr],
        start: Option<&TypedExpr>,
        raw_start: Option<u128>,
        end: Option<&TypedExpr>,
        raw_end: Option<u128>,
    ) -> Result<(), Diagnostic> {
        let span = expression.span;
        let (lo, hi) = slice_bounds(start, raw_start, end, raw_end, items.len(), span)?;
        let mut selected = Vec::with_capacity(hi - lo);
        let mut total_size = 1usize;
        let mut max_child_depth = 0usize;
        let budget = *self.machine.remaining;
        for item in &items[lo..hi] {
            let (size, depth) = measure(item);
            total_size = total_size.saturating_add(size);
            if total_size > budget {
                return Err(limit(span));
            }
            max_child_depth = max_child_depth.max(depth);
            selected.push(item.clone());
        }
        if 1 + max_child_depth > MAX_NESTING {
            return Err(limit(span));
        }
        self.charge(total_size, span)?;
        self.stack.push(Value {
            expr: TypedExpr {
                kind: TypedExprKind::Array(selected),
                ty: expression.ty.clone(),
                span,
            },
            size: total_size,
            depth: 1 + max_child_depth,
        });
        Ok(())
    }

    fn slice_const(&mut self, expression: &'a TypedExpr, id: usize) -> Result<(), Diagnostic> {
        let span = expression.span;
        let TypedExprKind::Slice { start, end, .. } = &expression.kind else {
            return Err(unsupported(span));
        };
        let raw_end = match end {
            Some(_) => Some(integer(&self.pop(span)?.expr).ok_or_else(|| unsupported(span))?),
            None => None,
        };
        let raw_start = match start {
            Some(_) => Some(integer(&self.pop(span)?.expr).ok_or_else(|| unsupported(span))?),
            None => None,
        };
        let Some(constant) = self.machine.values.get(&id) else {
            return Err(failure(
                DiagnosticKind::ConstCycle,
                span,
                "cyclic const definition; break the cycle or make one value a function",
            ));
        };
        let (TypedExprKind::Array(items) | TypedExprKind::Tuple(items)) = &constant.expr.kind
        else {
            return Err(unsupported(span));
        };
        let items_ref: Vec<TypedExpr> = {
            let (lo, hi) = slice_bounds(
                start.as_deref(),
                raw_start,
                end.as_deref(),
                raw_end,
                items.len(),
                span,
            )?;
            let mut total_size = 1usize;
            for item in &items[lo..hi] {
                total_size = total_size.saturating_add(measure(item).0);
                if total_size > *self.machine.remaining {
                    return Err(limit(span));
                }
            }
            items[lo..hi].to_vec()
        };
        self.slice_items(expression, &items_ref, None, None, None, None)
    }

    fn slice_place(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let span = expression.span;
        let TypedExprKind::Slice {
            value, start, end, ..
        } = &expression.kind
        else {
            return Err(unsupported(span));
        };
        let Some((root, steps, Read::Value)) = Self::place_of(value) else {
            return Err(unsupported(span));
        };
        let raw_end = match end {
            Some(_) => Some(integer(&self.pop(span)?.expr).ok_or_else(|| unsupported(span))?),
            None => None,
        };
        let raw_start = match start {
            Some(_) => Some(integer(&self.pop(span)?.expr).ok_or_else(|| unsupported(span))?),
            None => None,
        };
        let operands = steps
            .iter()
            .filter(|step| matches!(step, Step::Index(_)))
            .count();
        let mut indices = self.take(operands).into_iter();
        let selected = {
            let frame = self.frames.last().expect("the root frame stays");
            let Some(local) = frame.locals.get(&root) else {
                return Err(unsupported(span));
            };
            let mut current = &local.expr;
            for step in &steps {
                match (step, &current.kind) {
                    (Step::Field(index), TypedExprKind::Record(fields)) => {
                        let Some((_, field)) = fields.iter().find(|(field, _)| field == index)
                        else {
                            return Err(unsupported(span));
                        };
                        current = field;
                    }
                    (Step::Field(index), TypedExprKind::Tuple(items)) => {
                        let Some(item) = items.get(*index) else {
                            return Err(unsupported(span));
                        };
                        current = item;
                    }
                    (
                        Step::Payload,
                        TypedExprKind::Construct {
                            payload: Some(payload),
                            ..
                        },
                    ) => current = payload,
                    (
                        Step::Index(index_expr),
                        TypedExprKind::Array(items) | TypedExprKind::Tuple(items),
                    ) => {
                        let Some(index) = indices.next().and_then(|v| integer(&v.expr)) else {
                            return Err(unsupported(span));
                        };
                        let pos = resolve_bound(index_expr, index, items.len());
                        let Some(item) =
                            usize::try_from(pos).ok().and_then(|index| items.get(index))
                        else {
                            return Err(out_of_bounds(value.span));
                        };
                        current = item;
                    }
                    _ => return Err(unsupported(span)),
                }
            }
            let (TypedExprKind::Array(items) | TypedExprKind::Tuple(items)) = &current.kind else {
                return Err(unsupported(span));
            };
            let (lo, hi) = slice_bounds(
                start.as_deref(),
                raw_start,
                end.as_deref(),
                raw_end,
                items.len(),
                span,
            )?;
            let mut total_size = 1usize;
            for item in &items[lo..hi] {
                total_size = total_size.saturating_add(measure(item).0);
                if total_size > *self.machine.remaining {
                    return Err(limit(span));
                }
            }
            items[lo..hi].to_vec()
        };
        self.slice_items(expression, &selected, None, None, None, None)
    }

    fn maybe_value(
        &mut self,
        template: &TypedExpr,
        payload: Option<Value>,
    ) -> Result<Value, Diagnostic> {
        let Type::Union(union_id, _) = &template.ty else {
            return Err(unsupported(template.span));
        };
        let union_id = *union_id;
        let cases = &self.machine.types.unions[union_id].cases;
        match payload {
            None => {
                let Some(case_id) = cases.iter().position(|(name, _)| name == "None") else {
                    return Err(unsupported(template.span));
                };
                Ok(Value::leaf(
                    TypedExprKind::Construct {
                        union_id,
                        case_id,
                        payload: None,
                    },
                    template,
                ))
            }
            Some(value) => {
                let Some(case_id) = cases.iter().position(|(name, _)| name == "Some") else {
                    return Err(unsupported(template.span));
                };
                self.aggregate(template, vec![value], |mut children| {
                    TypedExprKind::Construct {
                        union_id,
                        case_id,
                        payload: Some(Box::new(children.remove(0))),
                    }
                })
            }
        }
    }

    fn eval_std_string_op(
        &mut self,
        op: rules::ConstStdStringOp,
        arguments: Vec<Value>,
        template: &TypedExpr,
    ) -> Result<Value, Diagnostic> {
        use rules::ConstStdStringOp as Op;
        let span = template.span;
        let [first_val, second_val, text_val] =
            <[Value; 3]>::try_from(arguments).map_err(|_| unsupported(span))?;
        let (Some(first_raw), Some(second_raw)) =
            (integer(&first_val.expr), integer(&second_val.expr))
        else {
            return Err(unsupported(span));
        };
        let first = signed(first_raw, 64) as i64;
        let second = signed(second_raw, 64) as i64;
        let (first, last) = match op {
            Op::StringSlice | Op::Utf8StringSlice => (first, second),
            Op::StringSub | Op::Utf8StringSub => {
                if first < 0 || second < 0 || first > i64::MAX - second {
                    return self.maybe_value(template, None);
                }
                (first, first + second)
            }
        };
        match (op, &text_val.expr.kind) {
            (
                Op::StringSlice | Op::StringSub,
                TypedExprKind::String(StringLiteral::Utf16(units)),
            ) => {
                let len = units.len() as i64;
                if first < 0 || last < first || last > len {
                    return self.maybe_value(template, None);
                }
                let slice = units[first as usize..last as usize].to_vec();
                let payload = Value::leaf(
                    TypedExprKind::String(StringLiteral::Utf16(slice)),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::String,
                        span,
                    },
                );
                self.maybe_value(template, Some(payload))
            }
            (
                Op::Utf8StringSlice | Op::Utf8StringSub,
                TypedExprKind::String(StringLiteral::Utf8(text)),
            ) => {
                let len = text.len() as i64;
                if first < 0 || last < first || last > len {
                    return self.maybe_value(template, None);
                }
                let (lo, hi) = (first as usize, last as usize);
                if !text.is_char_boundary(lo) || !text.is_char_boundary(hi) {
                    return self.maybe_value(template, None);
                }
                let slice = text[lo..hi].to_owned();
                let payload = Value::leaf(
                    TypedExprKind::String(StringLiteral::Utf8(slice)),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::Utf8String,
                        span,
                    },
                );
                self.maybe_value(template, Some(payload))
            }
            _ => Err(unsupported(span)),
        }
    }

    #[inline(never)]
    fn eval_builtin(
        &mut self,
        instance: &BuiltinInstance,
        arguments: Vec<Value>,
        template: &TypedExpr,
    ) -> Result<Value, Diagnostic> {
        use Builtin::*;
        let span = template.span;
        if instance.builtin == Not {
            let [operand] = <[Value; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
            let TypedExprKind::Bool(value) = operand.expr.kind else {
                return Err(unsupported(span));
            };
            return Ok(Value::leaf(TypedExprKind::Bool(!value), template));
        }
        if matches!(instance.builtin, BoolLikely | BoolUnlikely) {
            let [operand] = <[Value; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
            let TypedExprKind::Bool(value) = operand.expr.kind else {
                return Err(unsupported(span));
            };
            return Ok(Value::leaf(TypedExprKind::Bool(value), template));
        }
        let Some(&Type::Integer(bits, is_signed)) = instance.types.first() else {
            return Err(unsupported(span));
        };
        let m = mask(bits);
        let min_s = if bits == 128 {
            i128::MIN
        } else {
            -(1i128 << (bits - 1))
        };
        let max_s = if bits == 128 {
            i128::MAX
        } else {
            (1i128 << (bits - 1)) - 1
        };
        let cmp_int = |a: u128, b: u128| {
            if is_signed {
                signed(a, bits).cmp(&signed(b, bits))
            } else {
                a.cmp(&b)
            }
        };
        let checked_add_val = |a: u128, b: u128| -> Option<u128> {
            if is_signed {
                signed(a, bits)
                    .checked_add(signed(b, bits))
                    .filter(|&v| v >= min_s && v <= max_s)
                    .map(|v| (v as u128) & m)
            } else {
                a.checked_add(b).filter(|&v| v <= m)
            }
        };
        let checked_sub_val = |a: u128, b: u128| -> Option<u128> {
            if is_signed {
                signed(a, bits)
                    .checked_sub(signed(b, bits))
                    .filter(|&v| v >= min_s && v <= max_s)
                    .map(|v| (v as u128) & m)
            } else {
                a.checked_sub(b)
            }
        };
        let checked_mul_val = |a: u128, b: u128| -> Option<u128> {
            if is_signed {
                signed(a, bits)
                    .checked_mul(signed(b, bits))
                    .filter(|&v| v >= min_s && v <= max_s)
                    .map(|v| (v as u128) & m)
            } else {
                a.checked_mul(b).filter(|&v| v <= m)
            }
        };
        let elem_ty = Type::Integer(bits, is_signed);
        let maybe_int = |this: &mut Self, value: Option<u128>| -> Result<Value, Diagnostic> {
            let payload = value.map(|v| {
                Value::leaf(
                    TypedExprKind::Int(v & m),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: elem_ty.clone(),
                        span,
                    },
                )
            });
            this.maybe_value(template, payload)
        };
        let ints: Vec<u128> = arguments
            .iter()
            .map(|arg| integer(&arg.expr))
            .collect::<Option<_>>()
            .ok_or_else(|| unsupported(span))?;
        let raw = match (instance.builtin, ints.as_slice()) {
            (IntMin, &[a, b]) => {
                if cmp_int(a, b).is_le() {
                    a
                } else {
                    b
                }
            }
            (IntMax, &[a, b]) => {
                if cmp_int(a, b).is_ge() {
                    a
                } else {
                    b
                }
            }
            (IntClamp, &[val, lo, hi]) => {
                if cmp_int(lo, hi).is_gt() {
                    return Err(trapped(span, "Int.clamp lower bound exceeds upper bound"));
                }
                if cmp_int(val, lo).is_lt() {
                    lo
                } else if cmp_int(val, hi).is_gt() {
                    hi
                } else {
                    val
                }
            }
            (IntAbs, &[a]) => {
                if signed(a, bits) < 0 {
                    a.wrapping_neg() & m
                } else {
                    a
                }
            }
            (IntUnsignedAbs, &[a]) => signed(a, bits).unsigned_abs() & m,
            (IntAbsDiff, &[a, b]) => {
                if cmp_int(a, b).is_lt() {
                    b.wrapping_sub(a) & m
                } else {
                    a.wrapping_sub(b) & m
                }
            }
            (IntCountOnes, &[a]) => u128::from((a & m).count_ones()),
            (IntLeadingZeros, &[a]) => {
                u128::from((a & m).leading_zeros() - (128 - u32::from(bits)))
            }
            (IntTrailingZeros, &[a]) => {
                let v = a & m;
                if v == 0 {
                    u128::from(bits)
                } else {
                    u128::from(v.trailing_zeros())
                }
            }
            (IntRotateLeft, &[a, amt]) => {
                let s = (amt & u128::from(bits - 1)) as u32;
                let v = a & m;
                if s == 0 {
                    v
                } else {
                    ((v << s) | (v >> (u32::from(bits) - s))) & m
                }
            }
            (IntRotateRight, &[a, amt]) => {
                let s = (amt & u128::from(bits - 1)) as u32;
                let v = a & m;
                if s == 0 {
                    v
                } else {
                    ((v >> s) | (v << (u32::from(bits) - s))) & m
                }
            }
            (IntSwapBytes, &[a]) => match bits {
                8 => a & m,
                16 => u128::from((a as u16).swap_bytes()),
                32 => u128::from((a as u32).swap_bytes()),
                64 => u128::from((a as u64).swap_bytes()),
                128 => a.swap_bytes(),
                _ => return Err(unsupported(span)),
            },
            (IntReverseBits, &[a]) => match bits {
                8 => u128::from((a as u8).reverse_bits()),
                16 => u128::from((a as u16).reverse_bits()),
                32 => u128::from((a as u32).reverse_bits()),
                64 => u128::from((a as u64).reverse_bits()),
                128 => a.reverse_bits(),
                _ => return Err(unsupported(span)),
            },
            (IntIsPowerOfTwo, &[a]) => {
                let v = a & m;
                return Ok(Value::leaf(
                    TypedExprKind::Bool(v != 0 && (v & (v - 1)) == 0),
                    template,
                ));
            }
            (IntWideningMul, &[a, b]) => {
                let wide_bits = bits * 2;
                let prod = if is_signed {
                    (signed(a, bits) * signed(b, bits)) as u128
                } else {
                    a * b
                };
                prod & mask(wide_bits)
            }
            (IntCheckedAdd, &[a, b]) => return maybe_int(self, checked_add_val(a, b)),
            (IntCheckedSub, &[a, b]) => return maybe_int(self, checked_sub_val(a, b)),
            (IntCheckedMul, &[a, b]) => return maybe_int(self, checked_mul_val(a, b)),
            (IntCheckedNeg, &[a]) => return maybe_int(self, checked_sub_val(0, a)),
            (IntCheckedDiv, &[a, b]) => {
                let res = if b == 0 || (is_signed && a == 1u128 << (bits - 1) && b == m) {
                    None
                } else if is_signed {
                    Some(((signed(a, bits) / signed(b, bits)) as u128) & m)
                } else {
                    Some((a / b) & m)
                };
                return maybe_int(self, res);
            }
            (IntCheckedRem, &[a, b]) => {
                let res = if b == 0 || (is_signed && a == 1u128 << (bits - 1) && b == m) {
                    None
                } else if is_signed {
                    Some(((signed(a, bits) % signed(b, bits)) as u128) & m)
                } else {
                    Some((a % b) & m)
                };
                return maybe_int(self, res);
            }
            (IntSaturatingAdd, &[a, b]) => {
                if is_signed {
                    (signed(a, bits)
                        .saturating_add(signed(b, bits))
                        .clamp(min_s, max_s) as u128)
                        & m
                } else {
                    a.saturating_add(b).min(m)
                }
            }
            (IntSaturatingSub, &[a, b]) => {
                if is_signed {
                    (signed(a, bits)
                        .saturating_sub(signed(b, bits))
                        .clamp(min_s, max_s) as u128)
                        & m
                } else {
                    a.saturating_sub(b)
                }
            }
            (IntSaturatingMul, &[a, b]) => {
                if is_signed {
                    (signed(a, bits)
                        .saturating_mul(signed(b, bits))
                        .clamp(min_s, max_s) as u128)
                        & m
                } else {
                    a.saturating_mul(b).min(m)
                }
            }
            (IntWrappingAdd, &[a, b]) => a.wrapping_add(b) & m,
            (IntWrappingSub, &[a, b]) => a.wrapping_sub(b) & m,
            (IntWrappingMul, &[a, b]) => a.wrapping_mul(b) & m,
            (IntWrappingNeg, &[a]) => a.wrapping_neg() & m,
            (IntWrappingPow, &[a, exp_raw]) => {
                if signed(exp_raw, 64) < 0 {
                    return Err(failure(
                        DiagnosticKind::ConstEvaluationTrapped,
                        span,
                        "const power trapped on a negative exponent; use a nonnegative exponent",
                    ));
                }
                let (mut rem, mut acc, mut base) = (exp_raw as u64, 1u128 & m, a & m);
                while rem != 0 {
                    if rem & 1 != 0 {
                        acc = acc.wrapping_mul(base) & m;
                    }
                    rem >>= 1;
                    if rem != 0 {
                        base = base.wrapping_mul(base) & m;
                    }
                }
                acc
            }
            (IntCheckedPow, &[a, exp_raw]) => {
                if signed(exp_raw, 64) < 0 {
                    return maybe_int(self, None);
                }
                let (mut rem, mut acc, mut base) = (exp_raw as u64, 1u128 & m, a & m);
                while rem != 0 {
                    if rem & 1 != 0 {
                        let Some(next_acc) = checked_mul_val(acc, base) else {
                            return maybe_int(self, None);
                        };
                        acc = next_acc;
                    }
                    rem >>= 1;
                    if rem != 0 {
                        let Some(next_base) = checked_mul_val(base, base) else {
                            return maybe_int(self, None);
                        };
                        base = next_base;
                    }
                }
                return maybe_int(self, Some(acc));
            }
            (IntDivFloor | IntRemFloor, &[a, b]) => {
                if b == 0 || (is_signed && a == 1u128 << (bits - 1) && b == m) {
                    return Err(failure(
                        DiagnosticKind::ConstEvaluationTrapped,
                        span,
                        "const division trapped on zero or signed overflow; use a nonzero divisor without overflow",
                    ));
                }
                let is_div = instance.builtin == IntDivFloor;
                if !is_signed {
                    if is_div { (a / b) & m } else { (a % b) & m }
                } else {
                    let (sa, sb) = (signed(a, bits), signed(b, bits));
                    let (q, r) = (sa / sb, sa % sb);
                    let adjust = r != 0 && (r < 0) != (sb < 0);
                    if is_div {
                        ((if adjust { q - 1 } else { q }) as u128) & m
                    } else {
                        ((if adjust { r + sb } else { r }) as u128) & m
                    }
                }
            }
            (IntGcd | IntCheckedGcd | IntLcm | IntCheckedLcm, &[a, b]) => {
                let ua = if is_signed && signed(a, bits) < 0 {
                    a.wrapping_neg() & m
                } else {
                    a & m
                };
                let ub = if is_signed && signed(b, bits) < 0 {
                    b.wrapping_neg() & m
                } else {
                    b & m
                };
                let (mut ga, mut gb) = (ua, ub);
                while gb != 0 {
                    (ga, gb) = (gb, ga % gb);
                }
                match instance.builtin {
                    IntGcd => ga,
                    IntCheckedGcd => {
                        let res = if is_signed && signed(ga, bits) < 0 {
                            None
                        } else {
                            Some(ga)
                        };
                        return maybe_int(self, res);
                    }
                    IntLcm => {
                        if ua == 0 || ub == 0 {
                            0
                        } else {
                            (ua / ga).wrapping_mul(ub) & m
                        }
                    }
                    IntCheckedLcm => {
                        let res = if ua == 0 || ub == 0 {
                            Some(0)
                        } else {
                            let q = ua / ga;
                            q.checked_mul(ub)
                                .filter(|&p| p <= m && (!is_signed || signed(p, bits) >= 0))
                        };
                        return maybe_int(self, res);
                    }
                    _ => unreachable!(),
                }
            }
            _ => return Err(unsupported(span)),
        };
        Ok(Value::leaf(TypedExprKind::Int(raw), template))
    }
}

fn bound_inner(expression: &TypedExpr) -> &TypedExpr {
    match &expression.kind {
        TypedExprKind::FromEnd { offset, .. } => offset,
        _ => expression,
    }
}

fn resolve_bound(bound: &TypedExpr, raw: u128, len: usize) -> u64 {
    let raw64 = raw as u64;
    if let TypedExprKind::FromEnd { after, .. } = bound.kind {
        let shifted = (len as u64).wrapping_sub(raw64);
        if after {
            shifted
        } else {
            shifted.wrapping_sub(1)
        }
    } else {
        raw64
    }
}

fn slice_bounds(
    start: Option<&TypedExpr>,
    raw_start: Option<u128>,
    end: Option<&TypedExpr>,
    raw_end: Option<u128>,
    len: usize,
    span: Span,
) -> Result<(usize, usize), Diagnostic> {
    let len64 = len as u64;
    let start_pos = match (start, raw_start) {
        (Some(expr), Some(raw)) => resolve_bound(expr, raw, len),
        (None, None) => 0,
        _ => return Err(unsupported(span)),
    };
    let end_pos = match (end, raw_end) {
        (Some(expr), Some(raw)) => resolve_bound(expr, raw, len),
        (None, None) => len64,
        _ => return Err(unsupported(span)),
    };
    if start_pos > end_pos || end_pos > len64 {
        return Err(out_of_bounds(span));
    }
    Ok((start_pos as usize, end_pos as usize))
}

fn out_of_bounds(span: Span) -> Diagnostic {
    trapped(
        span,
        "index out of bounds; check the index against the length",
    )
}

/// The bits of an integer value, as `unary` and `binary` keep them.
fn integer(value: &TypedExpr) -> Option<u128> {
    match value.kind {
        TypedExprKind::Int(bits) => Some(bits),
        _ => None,
    }
}

fn string_length(text: &StringLiteral) -> usize {
    match text {
        StringLiteral::Utf16(units) => units.len(),
        StringLiteral::Utf8(text) => text.len(),
    }
}

/// The code unit or byte at `index` of a string, as the runtime reads it.
fn string_unit(
    text: &StringLiteral,
    index: u128,
    template: &TypedExpr,
) -> Result<TypedExpr, Diagnostic> {
    let unit = usize::try_from(index).ok().and_then(|index| match text {
        StringLiteral::Utf16(units) => units.get(index).map(|unit| u128::from(*unit)),
        StringLiteral::Utf8(text) => text.as_bytes().get(index).map(|byte| u128::from(*byte)),
    });
    match unit {
        Some(unit) => Ok(TypedExpr {
            kind: TypedExprKind::Int(unit),
            ty: template.ty.clone(),
            span: template.span,
        }),
        None => Err(out_of_bounds(template.span)),
    }
}

/// Whether `current` is still in the range that runs to `finish` by `step`: an unsigned range
/// goes up; a signed range goes up or down with the sign of the step.
/// Whether `current` is still in the range that ends at `finish`; a `downto` range is
/// `descending`, and its step `1` moves down.
fn within(
    current: u128,
    step: u128,
    finish: u128,
    bits: u16,
    signed_type: bool,
    descending: bool,
) -> bool {
    if !signed_type {
        return if descending {
            current >= finish
        } else {
            current <= finish
        };
    }
    if descending {
        return signed(current, bits) >= signed(finish, bits);
    }
    if signed(step, bits) > 0 {
        signed(current, bits) <= signed(finish, bits)
    } else {
        signed(current, bits) >= signed(finish, bits)
    }
}

/// The value after `current` and whether it is still in the range. A step that overflows the
/// type ends the range, as it does in the compiled loop.
fn advance(
    current: u128,
    step: u128,
    finish: u128,
    bits: u16,
    signed_type: bool,
    descending: bool,
) -> (u128, bool) {
    let next = if descending {
        if signed_type {
            let low = if bits == 128 {
                i128::MIN
            } else {
                -(1i128 << (bits - 1))
            };
            signed(current, bits)
                .checked_sub(signed(step, bits))
                .filter(|difference| *difference >= low)
                .map(|difference| difference as u128 & mask(bits))
        } else {
            current.checked_sub(step)
        }
    } else if signed_type {
        let sum = signed(current, bits).checked_add(signed(step, bits));
        sum.filter(|sum| bits == 128 || (-(1i128 << (bits - 1))..1i128 << (bits - 1)).contains(sum))
            .map(|sum| sum as u128 & mask(bits))
    } else {
        current.checked_add(step).filter(|sum| *sum <= mask(bits))
    };
    match next {
        Some(next) => (
            next,
            within(next, step, finish, bits, signed_type, descending),
        ),
        None => (current, false),
    }
}
