//! The explicit-stack evaluator behind constants and `const def` calls (D11).
//!
//! It runs a typed body by value, like the code that the compiler emits for it, without Rust
//! recursion: pending work is a stack of `Task`s, intermediate results are a stack of `Value`s, and
//! a call is a `Frame`. Every step and every copy of a value is charged to the budget that the
//! whole program shares, so a program that does not end, or that builds too much, stops with
//! `E1026` instead of exhausting the compiler.

use super::*;

/// Maximum cumulative virtual bytes allocated by local `Vec<T>` buffers during a single `const`
/// evaluation (D26).
pub(super) const MAX_CONST_VIRTUAL_BYTES: usize = 16 << 20;
/// Maximum capacity / element count of a single local `Vec<T>` during `const` evaluation (D26).
pub(super) const MAX_CONST_VEC_ELEMENTS: usize = 1 << 18;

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

/// An evaluator-local mutable `Vec<T>` buffer (D26). Never escapes into a final `const` value.
#[derive(Clone)]
struct ConstVec {
    items: Rc<Vec<EvalValue>>,
    capacity: usize,
    max_elem_depth: usize,
    ty: Type,
}

impl ConstVec {
    fn element_ty(&self) -> Option<&Type> {
        match &self.ty {
            Type::Vec(elem) => Some(elem),
            _ => None,
        }
    }

    fn recompute_depth(&mut self) {
        self.max_elem_depth = self.items.iter().map(EvalValue::depth).max().unwrap_or(0);
    }
}

/// Internal runtime value during `const` / `const def` evaluation: either a frozen plain `Value`
/// literal tree, a local `Vec<T>`, an aggregate temporarily holding a `Vec<T>`, or `Moved`.
#[derive(Clone)]
enum EvalValue {
    Expr(Box<Value>),
    Vec(ConstVec),
    Tuple {
        items: Vec<EvalValue>,
        depth: usize,
    },
    Record {
        fields: Vec<(usize, EvalValue)>,
        depth: usize,
    },
    Array {
        items: Vec<EvalValue>,
        depth: usize,
    },
    Construct {
        case_id: usize,
        payload: Option<Box<EvalValue>>,
        depth: usize,
    },
    Moved,
}

impl EvalValue {
    fn leaf(kind: TypedExprKind, template: &TypedExpr) -> Self {
        Self::Expr(Box::new(Value::leaf(kind, template)))
    }

    fn expr(value: Value) -> Self {
        Self::Expr(Box::new(value))
    }

    fn depth(&self) -> usize {
        match self {
            Self::Expr(v) => v.depth,
            Self::Vec(cv) => 1 + cv.max_elem_depth,
            Self::Tuple { depth, .. }
            | Self::Record { depth, .. }
            | Self::Array { depth, .. }
            | Self::Construct { depth, .. } => *depth,
            Self::Moved => 1,
        }
    }

    fn size(&self) -> usize {
        match self {
            Self::Expr(v) => v.size,
            Self::Vec(cv) => 1 + cv.items.iter().map(Self::size).sum::<usize>(),
            Self::Tuple { items, .. } | Self::Array { items, .. } => {
                1 + items.iter().map(Self::size).sum::<usize>()
            }
            Self::Record { fields, .. } => 1 + fields.iter().map(|(_, v)| v.size()).sum::<usize>(),
            Self::Construct { payload, .. } => 1 + payload.as_deref().map_or(0, Self::size),
            Self::Moved => 0,
        }
    }

    /// Nodes copied by `Clone`: a `Vec` clone only increments its `Rc` count.
    fn clone_size(&self) -> usize {
        match self {
            Self::Expr(v) => v.size,
            Self::Vec(_) => 1,
            Self::Tuple { items, .. } | Self::Array { items, .. } => {
                1 + items.iter().map(Self::clone_size).sum::<usize>()
            }
            Self::Record { fields, .. } => {
                1 + fields.iter().map(|(_, v)| v.clone_size()).sum::<usize>()
            }
            Self::Construct { payload, .. } => 1 + payload.as_deref().map_or(0, Self::clone_size),
            Self::Moved => 0,
        }
    }

    fn relabel(self, template: &TypedExpr) -> Self {
        match self {
            Self::Expr(v) => Self::Expr(Box::new((*v).relabel(template))),
            Self::Vec(mut cv) => {
                cv.ty = template.ty.clone();
                Self::Vec(cv)
            }
            other => other,
        }
    }

    fn as_expr(&self) -> Option<&TypedExpr> {
        match self {
            Self::Expr(v) => Some(&v.expr),
            _ => None,
        }
    }

    fn into_frozen(self, span: Span) -> Result<Value, Diagnostic> {
        match self {
            Self::Expr(v) => Ok(*v),
            _ => Err(failure(
                DiagnosticKind::ConstUnbuildableType,
                span,
                "a const value cannot contain a Vec; freeze it with Vec.to_array",
            )),
        }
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

/// Lazily parsed Unicode 17.0.0 runtime tables from `src/runtime/unicode.ll` (single source of
/// truth shared with the runtime, D26).
fn unicode_tables() -> &'static [Vec<i32>] {
    static TABLES: std::sync::OnceLock<Vec<Vec<i32>>> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let ir = include_str!("runtime/unicode.ll");
        let mut tables: Vec<Vec<i32>> = vec![Vec::new(); 19];
        let mut expected_lens = [0usize; 19];
        let mut current: Option<usize> = None;
        for line in ir.lines() {
            if let Some(rest) = line.strip_prefix("@tz.unicode.table.") {
                if let Some((num_str, tail)) = rest.split_once(' ')
                    && let Ok(id) = num_str.parse::<usize>()
                    && id < tables.len()
                {
                    if let Some((_, bracket)) = tail.split_once('[')
                        && let Some((len_str, _)) = bracket.split_once(" x ")
                        && let Ok(cap) = len_str.trim().parse::<usize>()
                    {
                        expected_lens[id] = cap;
                        tables[id].reserve(cap);
                    }
                    current = Some(id);
                }
                continue;
            }
            let Some(id) = current else { continue };
            if line.trim() == "]" {
                debug_assert_eq!(tables[id].len(), expected_lens[id], "unicode table {id}");
                current = None;
                continue;
            }
            for token in line.split(',') {
                if let Some(num) = token.trim().strip_prefix("i32 ")
                    && let Ok(v) = num.trim().parse::<i32>()
                {
                    tables[id].push(v);
                }
            }
        }
        tables
    })
}

struct Frame {
    locals: BTreeMap<usize, EvalValue>,
    /// The height of the value stack when the call began, without its arguments.
    stack: usize,
    function_id: Option<usize>,
}

/// The elements that a `for` loop still enumerates.
enum Source {
    Items(std::vec::IntoIter<EvalValue>),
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
    /// Mutates a local `Vec` place in place (`Vec.push_mut`, `Vec.__extend_slice`, `Vec.__insert_slice`).
    MutVecCall(&'a TypedExpr),
    /// Reads a local `Vec` place in place (`Vec.len`, `Vec.cap`, `Vec.is_empty`, `Vec.get`, `Vec.clone`, `Vec.__as_slice`).
    ReadVecPlace(&'a TypedExpr),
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
    /// Unwinds the current `const def` frame early with the value on top of the stack (B11).
    EarlyReturn(Span),
    /// Marks the stack height at entry to an inline initializer lambda so `return` stays inside the lambda.
    LambdaReturn(usize),
    /// Starts the call of a `const def` whose arguments are on the stack.
    Invoke(&'a TypedExpr),
    /// Reads an element, field, or length of a local in place; its index operands are on the stack.
    Place(&'a TypedExpr),
    /// The loop that `break` and `continue` leave or restart, and the stack height at its start.
    Loop(Loop<'a>, usize),
    /// Tests the condition of a `while` loop on the stack, carrying the stack height at loop entry.
    WhileTest(&'a TypedExpr, usize),
    RangeStart(&'a TypedExpr),
    EachStart(&'a TypedExpr),
    /// Starts a `for x in vec` loop by reading the local `Vec` in place without moving it.
    EachPlaceStart(&'a TypedExpr),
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

enum PlaceTarget<'v> {
    Eval(&'v EvalValue),
    Expr(&'v TypedExpr),
    Scalar(u128),
    Bool(bool),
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
    stack: Vec<EvalValue>,
    frames: Vec<Frame>,
    virtual_bytes: usize,
}

fn trapped(span: Span, message: &str) -> Diagnostic {
    failure(
        DiagnosticKind::ConstEvaluationTrapped,
        span,
        format!("const evaluation trapped: {message}"),
    )
}

fn virtual_limit(span: Span) -> Diagnostic {
    failure(
        DiagnosticKind::ConstLimitExceeded,
        span,
        "const evaluation exceeds the compiler limit for virtual Vec memory (16 MiB) or element count (262144); reduce the intermediate buffer size",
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
                function_id: None,
            }],
            virtual_bytes: 0,
        };
        while let Some(task) = run.tasks.pop() {
            run.step(task)?;
        }
        let value = run.stack.pop();
        debug_assert!(run.stack.is_empty() && run.frames.len() == 1);
        value
            .ok_or_else(|| unsupported(body.span))?
            .into_frozen(body.span)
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

    fn charge_virtual(
        &mut self,
        count: usize,
        element_ty: &Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if count > MAX_CONST_VEC_ELEMENTS {
            return Err(virtual_limit(span));
        }
        if count == 0 {
            return Ok(());
        }
        let elem_bytes = statics::element_size_bound(element_ty, &self.machine.types);
        let added = count.saturating_mul(elem_bytes);
        self.virtual_bytes = self.virtual_bytes.saturating_add(added);
        if self.virtual_bytes > MAX_CONST_VIRTUAL_BYTES {
            return Err(virtual_limit(span));
        }
        Ok(())
    }

    fn moved_error(&self, span: Span) -> Diagnostic {
        if let Some(fn_id) = self.frames.last().and_then(|frame| frame.function_id)
            && let Err(diag) = check_constant_lambdas_ownership(
                &[fn_id],
                self.machine.functions,
                &self.machine.types,
            )
        {
            return diag;
        }
        unsupported(span)
    }

    fn pop(&mut self, span: Span) -> Result<EvalValue, Diagnostic> {
        self.stack.pop().ok_or_else(|| unsupported(span))
    }

    fn take(&mut self, count: usize) -> Vec<EvalValue> {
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
            Task::MutVecCall(expression) => self.mut_vec_call(expression),
            Task::ReadVecPlace(expression) => self.read_vec_place(expression),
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
            Task::LambdaReturn(_) => Ok(()),
            Task::EarlyReturn(span) => {
                let result = self.pop(span)?;
                while let Some(task) = self.tasks.pop() {
                    match task {
                        Task::Return => {
                            let frame = self.frames.pop().expect("a call has a frame");
                            self.stack.truncate(frame.stack);
                            self.stack.push(result);
                            return Ok(());
                        }
                        Task::LambdaReturn(height) => {
                            self.stack.truncate(height);
                            self.stack.push(result);
                            return Ok(());
                        }
                        _ => {}
                    }
                }
                Err(unsupported(span))
            }
            Task::Invoke(expression) => self.invoke(expression),
            Task::Place(expression) => self.read_place(expression),
            Task::Loop(state, height) => self.run_loop(state, height),
            Task::WhileTest(expression, height) => self.while_test(expression, height),
            Task::RangeStart(expression) => self.range_start(expression),
            Task::EachStart(expression) => self.each_start(expression),
            Task::EachPlaceStart(expression) => self.each_place_start(expression),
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

    fn bind(&mut self, id: usize, value: EvalValue) {
        self.frame().locals.insert(id, value);
    }

    fn unit(&mut self, template: &TypedExpr) {
        self.stack
            .push(EvalValue::leaf(TypedExprKind::Unit, template));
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
                    .push(EvalValue::leaf(expression.kind.clone(), expression));
            }
            K::ByteString(bytes) => {
                let total_size = 1usize.saturating_add(bytes.len());
                if total_size > *self.machine.remaining {
                    return Err(limit(span));
                }
                self.charge(total_size, span)?;
                let byte_ty = Type::Integer(8, false);
                let items = bytes
                    .iter()
                    .map(|byte| TypedExpr {
                        kind: TypedExprKind::Int(u128::from(*byte)),
                        ty: byte_ty.clone(),
                        span,
                    })
                    .collect();
                self.stack.push(EvalValue::expr(Value {
                    expr: TypedExpr {
                        kind: TypedExprKind::Array(items),
                        ty: expression.ty.clone(),
                        span,
                    },
                    size: total_size,
                    depth: if bytes.is_empty() { 1 } else { 2 },
                }));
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
                self.stack.push(EvalValue::leaf(kind, expression));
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
                    let bits = crate::numeric::float_literal(value, &expression.ty, span)?;
                    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
                        crate::numeric::ensure_exact_integer_digits_in_float(
                            value,
                            false,
                            &expression.ty,
                            span,
                        )?;
                    }
                    TypedExprKind::Float(bits)
                };
                self.stack.push(EvalValue::leaf(kind, expression));
            }
            K::Local(id) => {
                let kind_and_size = match self.frame().locals.get(id) {
                    Some(EvalValue::Expr(v)) => Ok((false, v.size)),
                    Some(EvalValue::Moved) => Err(self.moved_error(span)),
                    Some(_) => Ok((true, 0)),
                    None => Err(unsupported(span)),
                }?;
                if kind_and_size.0 {
                    let slot = self.frame().locals.get_mut(id).expect("local present");
                    let moved = std::mem::replace(slot, EvalValue::Moved);
                    self.stack.push(moved.relabel(expression));
                } else {
                    self.charge(kind_and_size.1, span)?;
                    let value = self.frame().locals[id].clone();
                    self.stack.push(value.relabel(expression));
                }
            }
            K::Unary(op, operand) => {
                if *op == UnaryOp::Negate
                    && let K::GenericFloat(value) = &operand.kind
                    && expression.ty.is_float()
                    && !value.is_empty()
                    && value.bytes().all(|b| b.is_ascii_digit())
                {
                    crate::numeric::float_literal(value, &expression.ty, span)?;
                    crate::numeric::ensure_exact_integer_digits_in_float(
                        value,
                        true,
                        &expression.ty,
                        span,
                    )?;
                }
                self.tasks.push(Task::Finish(expression));
                self.tasks.push(Task::Eval(operand));
            }
            K::Cast(operand) | K::SaturatingIndex(operand) | K::NewLiteral(operand) => {
                self.tasks.push(Task::Finish(expression));
                self.tasks.push(Task::Eval(operand));
            }
            K::Binary(BinaryOp::Pipe, left, right) => {
                if let K::Function(FunctionRef::Builtin(instance)) =
                    &right.peel_callable_cast().kind
                    && instance.builtin == Builtin::FixedArrayInit
                {
                    return self.start_fixed_array_init(expression, left);
                }
                if let K::Call(callee, pre_args) = &right.kind
                    && let K::Function(FunctionRef::Builtin(instance)) = &callee.kind
                    && rules::is_mutating_vec_builtin(instance.builtin)
                    && let K::Borrow(target_place, true) = &left.kind
                    && let Some((_, steps)) = Self::assign_steps(target_place)
                {
                    self.tasks.push(Task::MutVecCall(expression));
                    for argument in pre_args.iter().rev() {
                        self.tasks.push(Task::Eval(argument));
                    }
                    for step in steps.iter().rev() {
                        if let Step::Index(index) = step {
                            self.tasks.push(Task::Eval(bound_inner(index)));
                        }
                    }
                    return Ok(());
                }
                let piped_vec_read = match &right.kind {
                    K::Function(FunctionRef::Builtin(instance))
                        if rules::is_borrowed_vec_read_builtin(instance.builtin) =>
                    {
                        Some((&[][..], true))
                    }
                    K::Call(callee, pre_args) => match &callee.kind {
                        K::Function(FunctionRef::Builtin(instance))
                            if rules::is_borrowed_vec_read_builtin(instance.builtin) =>
                        {
                            Some((pre_args.as_slice(), true))
                        }
                        _ => None,
                    },
                    _ => None,
                };
                if let Some((pre_args, _)) = piped_vec_read
                    && let Some((_, steps, Read::Value)) = Self::place_of(left)
                {
                    self.tasks.push(Task::ReadVecPlace(expression));
                    for argument in pre_args.iter().rev() {
                        self.tasks.push(Task::Eval(argument));
                    }
                    for step in steps.iter().rev() {
                        if let Step::Index(index) = step {
                            self.tasks.push(Task::Eval(bound_inner(index)));
                        }
                    }
                    return Ok(());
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
            K::While { condition, .. } => {
                let height = self.stack.len();
                self.tasks.push(Task::WhileTest(expression, height));
                self.tasks.push(Task::Eval(condition));
            }
            K::ForRange(fr) => {
                self.tasks.push(Task::RangeStart(expression));
                self.tasks.push(Task::Eval(&fr.finish));
                self.tasks.push(Task::Eval(&fr.step));
                self.tasks.push(Task::Eval(&fr.start));
            }
            K::ForEach(fe) => {
                let source = &fe.source;
                if matches!(source.ty, Type::Vec(_))
                    && let Some((_, steps, Read::Value)) = Self::place_of(source)
                {
                    self.tasks.push(Task::EachPlaceStart(expression));
                    for step in steps.iter().rev() {
                        if let Step::Index(index) = step {
                            self.tasks.push(Task::Eval(bound_inner(index)));
                        }
                    }
                } else {
                    self.tasks.push(Task::EachStart(expression));
                    self.push_read_value(source);
                }
            }
            K::Match(m) => {
                self.tasks.push(Task::Subject(expression));
                self.push_read_value(&m.value);
            }
            K::Break | K::Continue => {
                return self.jump(matches!(expression.kind, K::Break), expression);
            }
            K::Return(value) => {
                self.tasks.push(Task::EarlyReturn(span));
                self.tasks.push(Task::Eval(value));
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
                    if rules::const_std_op(&self.machine.functions[*id])
                        .is_some_and(|op| arguments.len() == op.arity()) =>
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
                    if rules::is_mutating_vec_builtin(instance.builtin)
                        && arguments.len() == instance.builtin.scheme().parameters.len() =>
                {
                    let Some(K::Borrow(target_place, true)) = arguments.last().map(|arg| &arg.kind)
                    else {
                        return Err(unsupported(span));
                    };
                    let Some((_, steps)) = Self::assign_steps(target_place) else {
                        return Err(unsupported(span));
                    };
                    self.tasks.push(Task::MutVecCall(expression));
                    for step in steps.iter().rev() {
                        if let Step::Index(index) = step {
                            self.tasks.push(Task::Eval(bound_inner(index)));
                        }
                    }
                    for argument in arguments[..arguments.len() - 1].iter().rev() {
                        self.tasks.push(Task::Eval(argument));
                    }
                }
                K::Function(FunctionRef::Builtin(instance))
                    if rules::is_borrowed_vec_read_builtin(instance.builtin)
                        && arguments.len() == instance.builtin.scheme().parameters.len()
                        && let Some(last) = arguments.last()
                        && let Some((_, steps, Read::Value)) = Self::place_of(last) =>
                {
                    self.tasks.push(Task::ReadVecPlace(expression));
                    for step in steps.iter().rev() {
                        if let Step::Index(index) = step {
                            self.tasks.push(Task::Eval(bound_inner(index)));
                        }
                    }
                    for argument in arguments[..arguments.len() - 1].iter().rev() {
                        self.tasks.push(Task::Eval(argument));
                    }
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
                if base.is_place() {
                    self.tasks.push(Task::Eval(base));
                    for (_, value) in fields.iter().rev() {
                        self.tasks.push(Task::Eval(value));
                    }
                } else {
                    for (_, value) in fields.iter().rev() {
                        self.tasks.push(Task::Eval(value));
                    }
                    self.tasks.push(Task::Eval(base));
                }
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
            | K::ConstParam(_)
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
        self.stack.push(EvalValue::expr(value));
        Ok(())
    }

    /// Combines the values of the operands of `expression`, which `eval` evaluated left to right.
    #[inline(never)]
    fn finish(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        use TypedExprKind as K;
        let span = expression.span;
        match &expression.kind {
            K::Unary(operator, _) => {
                let operand = self.pop(span)?.into_frozen(span)?;
                let kind = unary(*operator, &operand.expr, span)?;
                self.stack.push(EvalValue::leaf(kind, expression));
            }
            K::Cast(_) => {
                let operand = self.pop(span)?.into_frozen(span)?;
                let kind = if operand.expr.ty == expression.ty {
                    operand.expr.kind
                } else if let Type::Record(id, _) = &expression.ty
                    && let Some(packed) = &self.machine.types.records[*id].packed
                {
                    let TypedExprKind::Int(raw) = operand.expr.kind else {
                        return Err(unsupported(span));
                    };
                    TypedExprKind::Int(raw & packed.total_mask())
                } else if let Type::Record(id, _) = &operand.expr.ty
                    && self.machine.types.records[*id].packed.is_some()
                {
                    let TypedExprKind::Int(raw) = operand.expr.kind else {
                        return Err(unsupported(span));
                    };
                    TypedExprKind::Int(raw)
                } else {
                    cast(&operand.expr, &expression.ty, span)?
                };
                self.stack.push(EvalValue::leaf(kind, expression));
            }
            K::SaturatingIndex(_) => {
                let operand = self.pop(span)?.into_frozen(span)?;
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
                self.stack.push(EvalValue::leaf(kind, expression));
            }
            K::Binary(operator, ..) => {
                let right = self.pop(span)?.into_frozen(span)?;
                let left = self.pop(span)?.into_frozen(span)?;
                let kind = binary(*operator, &left.expr, &right.expr, span)?;
                self.stack.push(EvalValue::leaf(kind, expression));
            }
            K::NewLiteral(_) => {
                let value = self.pop(span)?;
                self.stack.push(value.relabel(expression));
            }
            K::Array(values) => {
                let items = self.take(values.len());
                let value = self.aggregate_array(expression, items)?;
                self.stack.push(value);
            }
            K::Tuple(values) => {
                let items = self.take(values.len());
                let value = self.aggregate_tuple(expression, items)?;
                self.stack.push(value);
            }
            K::Record(fields) => {
                let items = self.take(fields.len());
                if let Type::Record(id, _) = &expression.ty
                    && let Some(packed) = &self.machine.types.records[*id].packed
                {
                    let mut frozen = Vec::with_capacity(items.len());
                    for ((index, _), item) in fields.iter().zip(items) {
                        frozen.push((*index, item.into_frozen(span)?.expr));
                    }
                    let raw = packed
                        .pack_fields(frozen.iter().map(|(idx, ex)| (*idx, ex)))
                        .ok_or_else(|| unsupported(span))?;
                    self.stack
                        .push(EvalValue::leaf(TypedExprKind::Int(raw), expression));
                } else {
                    let indices: Vec<usize> = fields.iter().map(|(index, _)| *index).collect();
                    let value = self.aggregate_record(expression, indices, items)?;
                    self.stack.push(value);
                }
            }
            K::RecordUpdate { base, fields } => {
                let (base, updates) = if base.is_place() {
                    let base = self.pop(span)?;
                    let updates = self.take(fields.len());
                    (base, updates)
                } else {
                    let updates = self.take(fields.len());
                    let base = self.pop(span)?;
                    (base, updates)
                };
                if let Type::Record(id, _) = &expression.ty
                    && let Some(packed) = &self.machine.types.records[*id].packed
                {
                    let base_val = base.into_frozen(span)?;
                    let TypedExprKind::Int(mut raw) = base_val.expr.kind else {
                        return Err(unsupported(span));
                    };
                    for ((index, _), update) in fields.iter().zip(updates) {
                        let upd = update.into_frozen(span)?;
                        raw = packed
                            .insert_field(*index, raw, &upd.expr)
                            .ok_or_else(|| unsupported(span))?;
                    }
                    self.stack
                        .push(EvalValue::leaf(TypedExprKind::Int(raw), expression));
                } else {
                    let mut updates: BTreeMap<usize, EvalValue> = fields
                        .iter()
                        .map(|(index, _)| *index)
                        .zip(updates)
                        .collect();
                    let (indices, items): (Vec<usize>, Vec<EvalValue>) = match base {
                        EvalValue::Expr(v) => {
                            let TypedExprKind::Record(existing) = v.expr.kind else {
                                return Err(unsupported(span));
                            };
                            existing
                                .into_iter()
                                .map(|(index, value)| match updates.remove(&index) {
                                    Some(update) => (index, update),
                                    None => (index, EvalValue::expr(Value::measured(value))),
                                })
                                .unzip()
                        }
                        EvalValue::Record {
                            fields: existing, ..
                        } => existing
                            .into_iter()
                            .map(|(index, value)| match updates.remove(&index) {
                                Some(update) => (index, update),
                                None => (index, value),
                            })
                            .unzip(),
                        _ => return Err(unsupported(span)),
                    };
                    let value = self.aggregate_record(expression, indices, items)?;
                    self.stack.push(value);
                }
            }
            K::Construct {
                union_id,
                case_id,
                payload,
            } => {
                let items = self.take(usize::from(payload.is_some()));
                let payload = items.into_iter().next();
                let value = self.aggregate_construct(expression, *union_id, *case_id, payload)?;
                self.stack.push(value);
            }
            K::Call(callee, arguments) => match &callee.kind {
                K::Function(FunctionRef::Builtin(instance)) => {
                    let args = self.take(arguments.len());
                    let value = self.eval_builtin(instance, args, expression)?;
                    self.stack.push(value);
                }
                K::Function(FunctionRef::User(id)) => {
                    let Some(op) = rules::const_std_op(&self.machine.functions[*id]) else {
                        return Err(unsupported(span));
                    };
                    let args = self.take(arguments.len());
                    let value = self.eval_std_op(op, args, expression)?;
                    self.stack.push(value);
                }
                _ => return Err(unsupported(span)),
            },
            K::Slice { start, end, .. } => {
                let raw_end = match end {
                    Some(_) => Some(
                        self.pop(span)?
                            .as_expr()
                            .and_then(integer)
                            .ok_or_else(|| unsupported(span))?,
                    ),
                    None => None,
                };
                let raw_start = match start {
                    Some(_) => Some(
                        self.pop(span)?
                            .as_expr()
                            .and_then(integer)
                            .ok_or_else(|| unsupported(span))?,
                    ),
                    None => None,
                };
                let base = self.pop(span)?.into_frozen(span)?;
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
                let selected: Vec<EvalValue> = items
                    .into_iter()
                    .skip(lo)
                    .take(hi - lo)
                    .map(|e| EvalValue::expr(Value::measured(e)))
                    .collect();
                let value = self.aggregate_array(expression, selected)?;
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

    fn aggregate_array(
        &mut self,
        expression: &TypedExpr,
        items: Vec<EvalValue>,
    ) -> Result<EvalValue, Diagnostic> {
        let depth = 1 + items.iter().map(EvalValue::depth).max().unwrap_or(0);
        if depth > MAX_NESTING {
            return Err(limit(expression.span));
        }
        if items.iter().all(|item| matches!(item, EvalValue::Expr(_))) {
            let mut size = 1usize;
            let mut children = Vec::with_capacity(items.len());
            for item in items {
                let EvalValue::Expr(v) = item else {
                    unreachable!()
                };
                size += v.size;
                children.push(v.expr);
            }
            Ok(EvalValue::expr(Value {
                expr: TypedExpr {
                    kind: TypedExprKind::Array(children),
                    ty: expression.ty.clone(),
                    span: expression.span,
                },
                size,
                depth,
            }))
        } else {
            Ok(EvalValue::Array { items, depth })
        }
    }

    fn aggregate_tuple(
        &mut self,
        expression: &TypedExpr,
        items: Vec<EvalValue>,
    ) -> Result<EvalValue, Diagnostic> {
        let depth = 1 + items.iter().map(EvalValue::depth).max().unwrap_or(0);
        if depth > MAX_NESTING {
            return Err(limit(expression.span));
        }
        if items.iter().all(|item| matches!(item, EvalValue::Expr(_))) {
            let mut size = 1usize;
            let mut children = Vec::with_capacity(items.len());
            for item in items {
                let EvalValue::Expr(v) = item else {
                    unreachable!()
                };
                size += v.size;
                children.push(v.expr);
            }
            Ok(EvalValue::expr(Value {
                expr: TypedExpr {
                    kind: TypedExprKind::Tuple(children),
                    ty: expression.ty.clone(),
                    span: expression.span,
                },
                size,
                depth,
            }))
        } else {
            Ok(EvalValue::Tuple { items, depth })
        }
    }

    fn aggregate_record(
        &mut self,
        expression: &TypedExpr,
        indices: Vec<usize>,
        items: Vec<EvalValue>,
    ) -> Result<EvalValue, Diagnostic> {
        let depth = 1 + items.iter().map(EvalValue::depth).max().unwrap_or(0);
        if depth > MAX_NESTING {
            return Err(limit(expression.span));
        }
        if items.iter().all(|item| matches!(item, EvalValue::Expr(_))) {
            let mut size = 1usize;
            let mut children = Vec::with_capacity(items.len());
            for (index, item) in indices.into_iter().zip(items) {
                let EvalValue::Expr(v) = item else {
                    unreachable!()
                };
                size += v.size;
                children.push((index, v.expr));
            }
            Ok(EvalValue::expr(Value {
                expr: TypedExpr {
                    kind: TypedExprKind::Record(children),
                    ty: expression.ty.clone(),
                    span: expression.span,
                },
                size,
                depth,
            }))
        } else {
            Ok(EvalValue::Record {
                fields: indices.into_iter().zip(items).collect(),
                depth,
            })
        }
    }

    fn aggregate_construct(
        &mut self,
        expression: &TypedExpr,
        union_id: usize,
        case_id: usize,
        payload: Option<EvalValue>,
    ) -> Result<EvalValue, Diagnostic> {
        let depth = 1 + payload.as_ref().map_or(0, EvalValue::depth);
        if depth > MAX_NESTING {
            return Err(limit(expression.span));
        }
        match payload {
            None => Ok(EvalValue::expr(Value {
                expr: TypedExpr {
                    kind: TypedExprKind::Construct {
                        union_id,
                        case_id,
                        payload: None,
                    },
                    ty: expression.ty.clone(),
                    span: expression.span,
                },
                size: 1,
                depth: 1,
            })),
            Some(EvalValue::Expr(v)) => Ok(EvalValue::expr(Value {
                expr: TypedExpr {
                    kind: TypedExprKind::Construct {
                        union_id,
                        case_id,
                        payload: Some(Box::new(v.expr)),
                    },
                    ty: expression.ty.clone(),
                    span: expression.span,
                },
                size: 1 + v.size,
                depth,
            })),
            Some(other) => Ok(EvalValue::Construct {
                case_id,
                payload: Some(Box::new(other)),
                depth,
            }),
        }
    }

    fn truth(&mut self, span: Span) -> Result<bool, Diagnostic> {
        match self.pop(span)?.as_expr().map(|e| &e.kind) {
            Some(TypedExprKind::Bool(value)) => Ok(*value),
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
            (operator, left.as_expr().map(|e| &e.kind)),
            (BinaryOp::And, Some(TypedExprKind::Bool(false)))
                | (BinaryOp::Or, Some(TypedExprKind::Bool(true)))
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

    fn call(&mut self, id: usize, arguments: Vec<EvalValue>, span: Span) -> Result<(), Diagnostic> {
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
            function_id: Some(id),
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
                self.tasks.push(Task::WhileTest(expression, height));
                self.tasks.push(Task::Eval(condition));
            }
            Loop::Range {
                expression,
                current,
                step,
                finish,
                active,
            } => {
                let TypedExprKind::ForRange(fr) = &expression.kind else {
                    return Err(unsupported(expression.span));
                };
                let (local, body, descending) = (&fr.local, &fr.body, &fr.descending);
                let Type::Integer(bits, signed) = local.ty else {
                    return Err(unsupported(expression.span));
                };
                if !active {
                    self.unit(expression);
                    return Ok(());
                }
                self.bind(
                    local.id,
                    EvalValue::leaf(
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
                let TypedExprKind::ForEach(fe) = &expression.kind else {
                    return Err(unsupported(expression.span));
                };
                let (local, body) = (&fe.local, &fe.body);
                let mut source = source;
                let item = match &mut source {
                    Source::Items(items) => items.next(),
                    Source::Units(units) => units.next().map(|unit| {
                        EvalValue::leaf(
                            TypedExprKind::Int(u128::from(unit)),
                            &TypedExpr {
                                kind: TypedExprKind::Unit,
                                ty: local.ty.clone(),
                                span: expression.span,
                            },
                        )
                    }),
                    Source::Bytes(bytes) => bytes.next().map(|byte| {
                        EvalValue::leaf(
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

    fn while_test(&mut self, expression: &'a TypedExpr, height: usize) -> Result<(), Diagnostic> {
        let TypedExprKind::While { body, .. } = &expression.kind else {
            return Err(unsupported(expression.span));
        };
        if self.truth(expression.span)? {
            self.tasks.push(Task::Loop(Loop::While(expression), height));
            self.tasks.push(Task::Discard);
            self.tasks.push(Task::Eval(body));
        } else {
            self.unit(expression);
        }
        Ok(())
    }

    fn range_start(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let TypedExprKind::ForRange(fr) = &expression.kind else {
            return Err(unsupported(expression.span));
        };
        let (local, descending, exclusive, start_open) =
            (&fr.local, &fr.descending, &fr.exclusive, &fr.start_open);
        let Type::Integer(bits, signed_type) = local.ty else {
            return Err(unsupported(expression.span));
        };
        let (Some(finish), Some(step), Some(start)) = (
            self.stack
                .pop()
                .and_then(|value| value.as_expr().and_then(integer)),
            self.stack
                .pop()
                .and_then(|value| value.as_expr().and_then(integer)),
            self.stack
                .pop()
                .and_then(|value| value.as_expr().and_then(integer)),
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
        let source = match source {
            EvalValue::Expr(v) => match v.expr.kind {
                TypedExprKind::Array(items) => Source::Items(
                    items
                        .into_iter()
                        .map(|e| EvalValue::expr(Value::measured(e)))
                        .collect::<Vec<_>>()
                        .into_iter(),
                ),
                TypedExprKind::String(StringLiteral::Utf16(units)) => {
                    Source::Units(units.into_iter())
                }
                TypedExprKind::String(StringLiteral::Utf8(text)) => {
                    Source::Bytes(text.into_bytes().into_iter())
                }
                _ => return Err(unsupported(expression.span)),
            },
            EvalValue::Vec(cv) => {
                let items = Rc::try_unwrap(cv.items).unwrap_or_else(|rc| (*rc).clone());
                Source::Items(items.into_iter())
            }
            EvalValue::Array { items, .. } => Source::Items(items.into_iter()),
            _ => return Err(unsupported(expression.span)),
        };
        let height = self.stack.len();
        self.tasks
            .push(Task::Loop(Loop::Each { expression, source }, height));
        Ok(())
    }

    fn each_place_start(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        let span = expression.span;
        let TypedExprKind::ForEach(fe) = &expression.kind else {
            return Err(unsupported(span));
        };
        let source = &fe.source;
        let Some((root, steps, Read::Value)) = Self::place_of(source) else {
            return Err(unsupported(span));
        };
        let operands = steps
            .iter()
            .filter(|step| matches!(step, Step::Index(_)))
            .count();
        let indices = self.take(operands);
        let items = {
            let target = self.resolve_place_ref(root, &steps, indices, span)?;
            let PlaceTarget::Eval(EvalValue::Vec(cv)) = target else {
                return Err(unsupported(span));
            };
            let cost = cv.items.len();
            if cost > *self.machine.remaining {
                return Err(limit(span));
            }
            (cv.items.as_ref().clone(), cost)
        };
        self.charge(items.1, span)?;
        let height = self.stack.len();
        self.tasks.push(Task::Loop(
            Loop::Each {
                expression,
                source: Source::Items(items.0.into_iter()),
            },
            height,
        ));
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
            initializer: initializer.peel_callable_cast(),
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
        let Some(length) = length.as_expr().and_then(integer) else {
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
            initializer: initializer.peel_callable_cast(),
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
            let value = if fixed {
                self.aggregate_tuple(expression, items)?
            } else {
                self.aggregate_array(expression, items)?
            };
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
            TypedExprKind::Lambda(lam) if lam.parameters.len() == 1 => {
                let (parameters, body) = (&lam.parameters, &lam.body);
                let index = EvalValue::leaf(
                    TypedExprKind::Int(next as u128),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: parameters[0].ty.clone(),
                        span,
                    },
                );
                self.bind(parameters[0].id, index);
                self.tasks.push(Task::LambdaReturn(self.stack.len()));
                self.tasks.push(Task::Eval(body));
                Ok(())
            }
            TypedExprKind::Function(FunctionRef::User(id))
                if self.machine.const_functions.contains(id) =>
            {
                let index = EvalValue::leaf(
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
                let index = EvalValue::leaf(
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
        let TypedExprKind::Match(m) = &expression.kind else {
            return Err(unsupported(expression.span));
        };
        let local = &m.local;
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
            TypedExprKind::Match(m) => Ok(&m.arms),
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

    /// Schedules reading `expression` without moving a local or its sub-places when possible.
    fn push_read_value(&mut self, expression: &'a TypedExpr) {
        if let Some((_, steps, Read::Value)) = Self::place_of(expression) {
            self.tasks.push(Task::Place(expression));
            for step in steps.iter().rev() {
                if let Step::Index(index) = step {
                    self.tasks.push(Task::Eval(bound_inner(index)));
                }
            }
        } else {
            self.tasks.push(Task::Eval(expression));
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

    fn resolve_place_ref<'v>(
        &'v self,
        root: usize,
        steps: &[Step<'a>],
        indices: Vec<EvalValue>,
        span: Span,
    ) -> Result<PlaceTarget<'v>, Diagnostic> {
        let mut indices = indices.into_iter();
        let frame = self.frames.last().expect("the root frame stays");
        let Some(local) = frame.locals.get(&root) else {
            return Err(unsupported(span));
        };
        let mut current = match local {
            EvalValue::Moved => return Err(self.moved_error(span)),
            EvalValue::Expr(v) => PlaceTarget::Expr(&v.expr),
            other => PlaceTarget::Eval(other),
        };
        for step in steps {
            match current {
                PlaceTarget::Scalar(_) | PlaceTarget::Bool(_) => return Err(unsupported(span)),
                PlaceTarget::Eval(eval) => match (step, eval) {
                    (_, EvalValue::Moved) => return Err(self.moved_error(span)),
                    (step, EvalValue::Expr(v)) => {
                        current = Self::step_expr(
                            &v.expr,
                            step,
                            &mut indices,
                            &self.machine.types,
                            span,
                        )?;
                    }
                    (Step::Field(index), EvalValue::Record { fields, .. }) => {
                        let Some((_, field)) = fields.iter().find(|(field, _)| field == index)
                        else {
                            return Err(unsupported(span));
                        };
                        current = PlaceTarget::Eval(field);
                    }
                    (Step::Field(index), EvalValue::Tuple { items, .. }) => {
                        let Some(item) = items.get(*index) else {
                            return Err(unsupported(span));
                        };
                        current = PlaceTarget::Eval(item);
                    }
                    (
                        Step::Payload,
                        EvalValue::Construct {
                            payload: Some(payload),
                            ..
                        },
                    ) => current = PlaceTarget::Eval(payload),
                    (Step::Index(index_expr), EvalValue::Vec(ConstVec { items, .. })) => {
                        let Some(index) =
                            indices.next().and_then(|v| v.as_expr().and_then(integer))
                        else {
                            return Err(unsupported(span));
                        };
                        let pos = resolve_bound(index_expr, index, items.len());
                        let Some(item) = usize::try_from(pos).ok().and_then(|idx| items.get(idx))
                        else {
                            return Err(out_of_bounds(span));
                        };
                        current = PlaceTarget::Eval(item);
                    }
                    (
                        Step::Index(index_expr),
                        EvalValue::Array { items, .. } | EvalValue::Tuple { items, .. },
                    ) => {
                        let Some(index) =
                            indices.next().and_then(|v| v.as_expr().and_then(integer))
                        else {
                            return Err(unsupported(span));
                        };
                        let pos = resolve_bound(index_expr, index, items.len());
                        let Some(item) = usize::try_from(pos).ok().and_then(|idx| items.get(idx))
                        else {
                            return Err(out_of_bounds(span));
                        };
                        current = PlaceTarget::Eval(item);
                    }
                    _ => return Err(unsupported(span)),
                },
                PlaceTarget::Expr(expr) => {
                    current = Self::step_expr(expr, step, &mut indices, &self.machine.types, span)?;
                }
            }
        }
        Ok(current)
    }

    fn step_expr<'v>(
        expr: &'v TypedExpr,
        step: &Step<'a>,
        indices: &mut std::vec::IntoIter<EvalValue>,
        types: &TypeContext<'_>,
        span: Span,
    ) -> Result<PlaceTarget<'v>, Diagnostic> {
        match (step, &expr.kind) {
            (Step::Field(index), TypedExprKind::Int(raw)) if matches!(expr.ty, Type::Record(id, _) if types.records[id].packed.is_some()) =>
            {
                let Type::Record(id, _) = expr.ty else {
                    unreachable!()
                };
                let record = &types.records[id];
                let kind = record
                    .packed
                    .as_ref()
                    .and_then(|packed| packed.extract_field(&record.fields, *index, *raw))
                    .ok_or_else(|| unsupported(span))?;
                match kind {
                    TypedExprKind::Int(v) => Ok(PlaceTarget::Scalar(v)),
                    TypedExprKind::Bool(b) => Ok(PlaceTarget::Bool(b)),
                    _ => Err(unsupported(span)),
                }
            }
            (Step::Field(index), TypedExprKind::Record(fields)) => {
                let Some((_, field)) = fields.iter().find(|(field, _)| field == index) else {
                    return Err(unsupported(span));
                };
                Ok(PlaceTarget::Expr(field))
            }
            (Step::Field(index), TypedExprKind::Tuple(items)) => {
                let Some(item) = items.get(*index) else {
                    return Err(unsupported(span));
                };
                Ok(PlaceTarget::Expr(item))
            }
            (
                Step::Payload,
                TypedExprKind::Construct {
                    payload: Some(payload),
                    ..
                },
            ) => Ok(PlaceTarget::Expr(payload)),
            (Step::Index(index_expr), kind) => {
                let Some(index) = indices.next().and_then(|v| v.as_expr().and_then(integer)) else {
                    return Err(unsupported(span));
                };
                match kind {
                    TypedExprKind::Array(items) | TypedExprKind::Tuple(items) => {
                        let pos = resolve_bound(index_expr, index, items.len());
                        let Some(item) = usize::try_from(pos).ok().and_then(|idx| items.get(idx))
                        else {
                            return Err(out_of_bounds(span));
                        };
                        Ok(PlaceTarget::Expr(item))
                    }
                    TypedExprKind::String(text) => {
                        let pos = resolve_bound(index_expr, index, string_length(text));
                        let unit = usize::try_from(pos).ok().and_then(|idx| match text {
                            StringLiteral::Utf16(units) => units.get(idx).map(|u| u128::from(*u)),
                            StringLiteral::Utf8(s) => s.as_bytes().get(idx).map(|b| u128::from(*b)),
                        });
                        match unit {
                            Some(unit) => Ok(PlaceTarget::Scalar(unit)),
                            None => Err(out_of_bounds(span)),
                        }
                    }
                    _ => Err(unsupported(span)),
                }
            }
            _ => Err(unsupported(span)),
        }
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
        let indices = self.take(operands);
        let budget = *self.machine.remaining;
        let (value, cost) = {
            let target = self.resolve_place_ref(root, &steps, indices, span)?;
            match (target, read) {
                (PlaceTarget::Scalar(unit), Read::Value) => {
                    (EvalValue::leaf(TypedExprKind::Int(unit), expression), 0)
                }
                (PlaceTarget::Bool(flag), Read::Value) => {
                    (EvalValue::leaf(TypedExprKind::Bool(flag), expression), 0)
                }
                (PlaceTarget::Scalar(_) | PlaceTarget::Bool(_), _) => {
                    return Err(unsupported(span));
                }
                (PlaceTarget::Expr(current), read) => match (read, &current.kind) {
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
                        (EvalValue::expr(value.relabel(expression)), size)
                    }
                    (Read::Length, TypedExprKind::Array(items) | TypedExprKind::Tuple(items)) => (
                        EvalValue::leaf(TypedExprKind::Int(items.len() as u128), expression),
                        0,
                    ),
                    (Read::StringLength, TypedExprKind::String(text)) => (
                        EvalValue::leaf(
                            TypedExprKind::Int(string_length(text) as u128),
                            expression,
                        ),
                        0,
                    ),
                    (Read::Tag, TypedExprKind::Construct { case_id, .. }) => (
                        EvalValue::leaf(TypedExprKind::Int(*case_id as u128), expression),
                        0,
                    ),
                    _ => return Err(unsupported(span)),
                },
                (PlaceTarget::Eval(current), read) => match (read, current) {
                    (_, EvalValue::Moved) => return Err(self.moved_error(span)),
                    (Read::Value, EvalValue::Expr(v)) => {
                        if v.size > budget {
                            return Err(limit(span));
                        }
                        (EvalValue::expr((**v).clone().relabel(expression)), v.size)
                    }
                    (Read::Value, EvalValue::Vec(cv)) => {
                        // O(1) Rc handle clone (safe across failing match guards).
                        (EvalValue::Vec(cv.clone()).relabel(expression), 0)
                    }
                    (Read::Value, other) => {
                        let size = other.clone_size();
                        if size > budget {
                            return Err(limit(span));
                        }
                        (other.clone().relabel(expression), size)
                    }
                    (Read::Length, EvalValue::Vec(cv)) => (
                        EvalValue::leaf(TypedExprKind::Int(cv.items.len() as u128), expression),
                        0,
                    ),
                    (
                        Read::Length,
                        EvalValue::Array { items, .. } | EvalValue::Tuple { items, .. },
                    ) => (
                        EvalValue::leaf(TypedExprKind::Int(items.len() as u128), expression),
                        0,
                    ),
                    (Read::Tag, EvalValue::Construct { case_id, .. }) => (
                        EvalValue::leaf(TypedExprKind::Int(*case_id as u128), expression),
                        0,
                    ),
                    (Read::Length, EvalValue::Expr(v)) => match &v.expr.kind {
                        TypedExprKind::Array(items) | TypedExprKind::Tuple(items) => (
                            EvalValue::leaf(TypedExprKind::Int(items.len() as u128), expression),
                            0,
                        ),
                        _ => return Err(unsupported(span)),
                    },
                    (Read::StringLength, EvalValue::Expr(v)) => match &v.expr.kind {
                        TypedExprKind::String(text) => (
                            EvalValue::leaf(
                                TypedExprKind::Int(string_length(text) as u128),
                                expression,
                            ),
                            0,
                        ),
                        _ => return Err(unsupported(span)),
                    },
                    (Read::Tag, EvalValue::Expr(v)) => match &v.expr.kind {
                        TypedExprKind::Construct { case_id, .. } => (
                            EvalValue::leaf(TypedExprKind::Int(*case_id as u128), expression),
                            0,
                        ),
                        _ => return Err(unsupported(span)),
                    },
                    _ => return Err(unsupported(span)),
                },
            }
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
                let Some(index) = index.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                match base {
                    EvalValue::Expr(v) => match v.expr.kind {
                        K::Array(items) | K::Tuple(items) => {
                            let pos = resolve_bound(index_expr, index, items.len());
                            let Some(item) = usize::try_from(pos)
                                .ok()
                                .and_then(|idx| items.into_iter().nth(idx))
                            else {
                                return Err(out_of_bounds(span));
                            };
                            EvalValue::expr(Value::measured(item).relabel(expression))
                        }
                        K::String(text) => {
                            let pos = resolve_bound(index_expr, index, string_length(&text));
                            EvalValue::leaf(
                                string_unit(&text, u128::from(pos), expression)?.kind,
                                expression,
                            )
                        }
                        _ => return Err(unsupported(span)),
                    },
                    EvalValue::Vec(cv) => {
                        let pos = resolve_bound(index_expr, index, cv.items.len());
                        let Some(item) =
                            usize::try_from(pos).ok().and_then(|idx| cv.items.get(idx))
                        else {
                            return Err(out_of_bounds(span));
                        };
                        item.clone().relabel(expression)
                    }
                    EvalValue::Array { items, .. } | EvalValue::Tuple { items, .. } => {
                        let pos = resolve_bound(index_expr, index, items.len());
                        let Some(item) = usize::try_from(pos)
                            .ok()
                            .and_then(|idx| items.into_iter().nth(idx))
                        else {
                            return Err(out_of_bounds(span));
                        };
                        item.relabel(expression)
                    }
                    _ => return Err(unsupported(span)),
                }
            }
            K::Field(_, index) => {
                let base = self.pop(span)?;
                match base {
                    EvalValue::Expr(v) => {
                        if let Type::Record(id, _) = v.expr.ty
                            && let Some(packed) = &self.machine.types.records[id].packed
                            && let K::Int(raw) = v.expr.kind
                        {
                            let kind = packed
                                .extract_field(&self.machine.types.records[id].fields, *index, raw)
                                .ok_or_else(|| unsupported(span))?;
                            EvalValue::leaf(kind, expression)
                        } else {
                            let child = match v.expr.kind {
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
                            EvalValue::expr(Value::measured(child).relabel(expression))
                        }
                    }
                    EvalValue::Record { fields, .. } => {
                        let Some((_, field)) = fields.into_iter().find(|(field, _)| field == index)
                        else {
                            return Err(unsupported(span));
                        };
                        field.relabel(expression)
                    }
                    EvalValue::Tuple { items, .. } => {
                        let Some(item) = items.into_iter().nth(*index) else {
                            return Err(unsupported(span));
                        };
                        item.relabel(expression)
                    }
                    _ => return Err(unsupported(span)),
                }
            }
            K::UnionPayload { case_id, .. } => {
                let base = self.pop(span)?;
                match base {
                    EvalValue::Expr(v) => match v.expr.kind {
                        K::Construct {
                            case_id: held,
                            payload: Some(payload),
                            ..
                        } if held == *case_id => {
                            EvalValue::expr(Value::measured(*payload).relabel(expression))
                        }
                        _ => return Err(unsupported(span)),
                    },
                    EvalValue::Construct {
                        case_id: held,
                        payload: Some(payload),
                        ..
                    } if held == *case_id => payload.relabel(expression),
                    _ => return Err(unsupported(span)),
                }
            }
            K::Length(_) => {
                let base = self.pop(span)?;
                let len = match base {
                    EvalValue::Expr(v) => match v.expr.kind {
                        K::Array(items) | K::Tuple(items) => items.len(),
                        _ => return Err(unsupported(span)),
                    },
                    EvalValue::Vec(cv) => cv.items.len(),
                    EvalValue::Array { items, .. } | EvalValue::Tuple { items, .. } => items.len(),
                    _ => return Err(unsupported(span)),
                };
                EvalValue::leaf(K::Int(len as u128), expression)
            }
            K::StringLength(_) => {
                let base = self.pop(span)?.into_frozen(span)?;
                let K::String(text) = base.expr.kind else {
                    return Err(unsupported(span));
                };
                EvalValue::leaf(K::Int(string_length(&text) as u128), expression)
            }
            K::UnionTag(_) => {
                let base = self.pop(span)?;
                let case_id = match base {
                    EvalValue::Expr(v) => match v.expr.kind {
                        K::Construct { case_id, .. } => case_id,
                        _ => return Err(unsupported(span)),
                    },
                    EvalValue::Construct { case_id, .. } => case_id,
                    _ => return Err(unsupported(span)),
                };
                EvalValue::leaf(K::Int(case_id as u128), expression)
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
        let indices = self.take(operands);
        let rhs = self.pop(span)?;
        if steps.len() + rhs.depth() > MAX_NESTING {
            return Err(limit(span));
        }
        let moved = matches!(
            self.frames
                .last()
                .expect("the root frame stays")
                .locals
                .get(&root),
            Some(EvalValue::Moved)
        );
        if moved {
            return Err(self.moved_error(target.span));
        }
        let budget = *self.machine.remaining;
        let Some(local) = self
            .frames
            .last_mut()
            .expect("the root frame stays")
            .locals
            .get_mut(&root)
        else {
            return Err(unsupported(span));
        };
        let mut extra_cost = 0usize;
        Self::assign_into_eval(
            local,
            &steps,
            &mut indices.into_iter(),
            rhs,
            &self.machine.types,
            target.span,
            budget,
            &mut extra_cost,
        )?;
        self.charge(extra_cost, span)?;
        self.unit(expression);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn assign_into_eval(
        slot: &mut EvalValue,
        steps: &[Step<'a>],
        indices: &mut std::vec::IntoIter<EvalValue>,
        rhs: EvalValue,
        types: &TypeContext<'_>,
        target_span: Span,
        budget: usize,
        extra_cost: &mut usize,
    ) -> Result<(), Diagnostic> {
        let Some((first, rest)) = steps.split_first() else {
            *slot = rhs;
            return Ok(());
        };
        match slot {
            EvalValue::Expr(local) => {
                if !matches!(rhs, EvalValue::Expr(_)) {
                    if !matches!(
                        local.expr.kind,
                        TypedExprKind::Record(_)
                            | TypedExprKind::Tuple(_)
                            | TypedExprKind::Array(_)
                    ) {
                        return Err(unsupported(target_span));
                    }
                    let EvalValue::Expr(local) = std::mem::replace(slot, EvalValue::Moved) else {
                        unreachable!()
                    };
                    let depth = local.depth;
                    *slot = match local.expr.kind {
                        TypedExprKind::Record(fields) => EvalValue::Record {
                            fields: fields
                                .into_iter()
                                .map(|(index, value)| {
                                    (index, EvalValue::expr(Value::measured(value)))
                                })
                                .collect(),
                            depth,
                        },
                        TypedExprKind::Tuple(items) => EvalValue::Tuple {
                            items: items
                                .into_iter()
                                .map(|value| EvalValue::expr(Value::measured(value)))
                                .collect(),
                            depth,
                        },
                        TypedExprKind::Array(items) => EvalValue::Array {
                            items: items
                                .into_iter()
                                .map(|value| EvalValue::expr(Value::measured(value)))
                                .collect(),
                            depth,
                        },
                        _ => unreachable!(),
                    };
                    return Self::assign_into_eval(
                        slot,
                        steps,
                        indices,
                        rhs,
                        types,
                        target_span,
                        budget,
                        extra_cost,
                    );
                }
                let rhs = rhs.into_frozen(target_span)?;
                let mut current = &mut local.expr;
                for (step_idx, step) in steps.iter().enumerate() {
                    if step_idx + 1 == steps.len()
                        && let Step::Field(index) = step
                        && let Type::Record(id, _) = current.ty
                        && let Some(packed) = &types.records[id].packed
                    {
                        let TypedExprKind::Int(raw) = &mut current.kind else {
                            return Err(unsupported(target_span));
                        };
                        *raw = packed
                            .insert_field(*index, *raw, &rhs.expr)
                            .ok_or_else(|| unsupported(target_span))?;
                        return Ok(());
                    }
                    match (step, &mut current.kind) {
                        (Step::Field(index), TypedExprKind::Record(fields)) => {
                            let Some((_, field)) =
                                fields.iter_mut().find(|(field, _)| field == index)
                            else {
                                return Err(unsupported(target_span));
                            };
                            current = field;
                        }
                        (Step::Field(index), TypedExprKind::Tuple(items)) => {
                            let Some(item) = items.get_mut(*index) else {
                                return Err(unsupported(target_span));
                            };
                            current = item;
                        }
                        (
                            Step::Index(index_expr),
                            TypedExprKind::Array(items) | TypedExprKind::Tuple(items),
                        ) => {
                            let Some(index) =
                                indices.next().and_then(|v| v.as_expr().and_then(integer))
                            else {
                                return Err(unsupported(target_span));
                            };
                            let pos = resolve_bound(index_expr, index, items.len());
                            let Some(item) =
                                usize::try_from(pos).ok().and_then(|idx| items.get_mut(idx))
                            else {
                                return Err(out_of_bounds(target_span));
                            };
                            current = item;
                        }
                        _ => return Err(unsupported(target_span)),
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
                Ok(())
            }
            EvalValue::Vec(cv) => {
                let Step::Index(index_expr) = first else {
                    return Err(unsupported(target_span));
                };
                let Some(index) = indices.next().and_then(|v| v.as_expr().and_then(integer)) else {
                    return Err(unsupported(target_span));
                };
                let pos = resolve_bound(index_expr, index, cv.items.len());
                let Some(idx) = usize::try_from(pos).ok().filter(|&i| i < cv.items.len()) else {
                    return Err(out_of_bounds(target_span));
                };
                if Rc::strong_count(&cv.items) > 1 {
                    let copy_cost = cv.items.len();
                    *extra_cost = extra_cost.saturating_add(copy_cost);
                    if *extra_cost > budget {
                        return Err(limit(target_span));
                    }
                }
                let vec = Rc::make_mut(&mut cv.items);
                Self::assign_into_eval(
                    &mut vec[idx],
                    rest,
                    indices,
                    rhs,
                    types,
                    target_span,
                    budget,
                    extra_cost,
                )?;
                let elem_depth = vec[idx].depth();
                if elem_depth > cv.max_elem_depth {
                    cv.max_elem_depth = elem_depth;
                }
                Ok(())
            }
            EvalValue::Record { fields, depth, .. } => {
                let Step::Field(index) = first else {
                    return Err(unsupported(target_span));
                };
                let Some((_, field)) = fields.iter_mut().find(|(field, _)| field == index) else {
                    return Err(unsupported(target_span));
                };
                Self::assign_into_eval(
                    field,
                    rest,
                    indices,
                    rhs,
                    types,
                    target_span,
                    budget,
                    extra_cost,
                )?;
                *depth = 1 + fields.iter().map(|(_, v)| v.depth()).max().unwrap_or(0);
                Ok(())
            }
            EvalValue::Tuple { items, depth, .. } => {
                let idx = match first {
                    Step::Field(index) => *index,
                    Step::Index(index_expr) => {
                        let Some(index) =
                            indices.next().and_then(|v| v.as_expr().and_then(integer))
                        else {
                            return Err(unsupported(target_span));
                        };
                        let pos = resolve_bound(index_expr, index, items.len());
                        let Some(i) = usize::try_from(pos).ok().filter(|&i| i < items.len()) else {
                            return Err(out_of_bounds(target_span));
                        };
                        i
                    }
                    Step::Payload => return Err(unsupported(target_span)),
                };
                let Some(item) = items.get_mut(idx) else {
                    return Err(unsupported(target_span));
                };
                Self::assign_into_eval(
                    item,
                    rest,
                    indices,
                    rhs,
                    types,
                    target_span,
                    budget,
                    extra_cost,
                )?;
                *depth = 1 + items.iter().map(EvalValue::depth).max().unwrap_or(0);
                Ok(())
            }
            EvalValue::Array { items, depth, .. } => {
                let Step::Index(index_expr) = first else {
                    return Err(unsupported(target_span));
                };
                let Some(index) = indices.next().and_then(|v| v.as_expr().and_then(integer)) else {
                    return Err(unsupported(target_span));
                };
                let pos = resolve_bound(index_expr, index, items.len());
                let Some(item) = usize::try_from(pos).ok().and_then(|i| items.get_mut(i)) else {
                    return Err(out_of_bounds(target_span));
                };
                Self::assign_into_eval(
                    item,
                    rest,
                    indices,
                    rhs,
                    types,
                    target_span,
                    budget,
                    extra_cost,
                )?;
                *depth = 1 + items.iter().map(EvalValue::depth).max().unwrap_or(0);
                Ok(())
            }
            EvalValue::Construct { .. } | EvalValue::Moved => Err(unsupported(target_span)),
        }
    }

    fn mut_vec_call(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        use TypedExprKind as K;
        let span = expression.span;
        let (instance, value_args, target_place, piped) = match &expression.kind {
            K::Call(callee, arguments) => {
                let K::Function(FunctionRef::Builtin(instance)) = &callee.kind else {
                    return Err(unsupported(span));
                };
                let Some(K::Borrow(place, true)) = arguments.last().map(|a| &a.kind) else {
                    return Err(unsupported(span));
                };
                (instance, arguments.len() - 1, place.as_ref(), false)
            }
            K::Binary(BinaryOp::Pipe, left, right) => {
                let K::Call(callee, pre_args) = &right.kind else {
                    return Err(unsupported(span));
                };
                let K::Function(FunctionRef::Builtin(instance)) = &callee.kind else {
                    return Err(unsupported(span));
                };
                let K::Borrow(place, true) = &left.kind else {
                    return Err(unsupported(span));
                };
                (instance, pre_args.len(), place.as_ref(), true)
            }
            _ => return Err(unsupported(span)),
        };
        let Some((root, steps)) = Self::assign_steps(target_place) else {
            return Err(unsupported(span));
        };
        let index_count = steps
            .iter()
            .filter(|step| matches!(step, Step::Index(_)))
            .count();
        let (args, indices) = if piped {
            let args = self.take(value_args);
            let indices = self.take(index_count);
            (args, indices)
        } else {
            let indices = self.take(index_count);
            let args = self.take(value_args);
            (args, indices)
        };
        let moved = matches!(
            self.frames
                .last()
                .expect("the root frame stays")
                .locals
                .get(&root),
            Some(EvalValue::Moved)
        );
        if moved {
            return Err(self.moved_error(target_place.span));
        }
        // Take the target ConstVec temporarily? No, we can mutate it through a helper that
        // computes growth charges before/after.
        let mut target_vec = {
            let Some(local) = self
                .frames
                .last_mut()
                .expect("the root frame stays")
                .locals
                .get_mut(&root)
            else {
                return Err(unsupported(span));
            };
            let target_ref = Self::resolve_place_mut_vec(
                local,
                &steps,
                &mut indices.clone().into_iter(),
                None,
                span,
            )?;
            std::mem::replace(
                target_ref,
                ConstVec {
                    items: Rc::new(Vec::new()),
                    capacity: 0,
                    max_elem_depth: 0,
                    ty: Type::Unit,
                },
            )
        };
        let result = match instance.builtin {
            Builtin::VecPushMut => {
                let [item] = <[EvalValue; 1]>::try_from(args).map_err(|_| unsupported(span))?;
                self.vec_push_into(&mut target_vec, item, span)
            }
            Builtin::VecExtendSlice => {
                let [slice] = <[EvalValue; 1]>::try_from(args).map_err(|_| unsupported(span))?;
                let items = self.slice_elements(slice, span)?;
                let at = target_vec.items.len();
                self.vec_insert_items(&mut target_vec, at, items, span)
            }
            Builtin::VecInsertSlice => {
                let [idx_val, slice] =
                    <[EvalValue; 2]>::try_from(args).map_err(|_| unsupported(span))?;
                let Some(idx_raw) = idx_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                let len = target_vec.items.len();
                let Some(idx) = usize::try_from(idx_raw).ok().filter(|&i| i <= len) else {
                    return Err(out_of_bounds(span));
                };
                let items = self.slice_elements(slice, span)?;
                self.vec_insert_items(&mut target_vec, idx, items, span)
            }
            _ => Err(unsupported(span)),
        };
        let new_vec_depth = 1 + target_vec.max_elem_depth;
        let depth_limit_exceeded = result.is_ok() && steps.len() + new_vec_depth > MAX_NESTING;
        // Always restore the vector before propagating any error.
        if let Some(local) = self
            .frames
            .last_mut()
            .expect("the root frame stays")
            .locals
            .get_mut(&root)
            && let Ok(target_ref) = Self::resolve_place_mut_vec(
                local,
                &steps,
                &mut indices.into_iter(),
                (result.is_ok() && !depth_limit_exceeded).then_some(new_vec_depth),
                span,
            )
        {
            *target_ref = target_vec;
        }
        result?;
        if depth_limit_exceeded {
            return Err(limit(span));
        }
        self.unit(expression);
        Ok(())
    }

    fn resolve_place_mut_vec<'v>(
        mut current: &'v mut EvalValue,
        steps: &[Step<'a>],
        indices: &mut std::vec::IntoIter<EvalValue>,
        raise_depth: Option<usize>,
        span: Span,
    ) -> Result<&'v mut ConstVec, Diagnostic> {
        let step_count = steps.len();
        for (i, step) in steps.iter().enumerate() {
            let raised = raise_depth.map(|d| (step_count - i).saturating_add(d));
            match (step, current) {
                (Step::Field(index), EvalValue::Record { fields, depth }) => {
                    if let Some(min_depth) = raised {
                        *depth = (*depth).max(min_depth);
                    }
                    let Some((_, field)) = fields.iter_mut().find(|(field, _)| field == index)
                    else {
                        return Err(unsupported(span));
                    };
                    current = field;
                }
                (Step::Field(index), EvalValue::Tuple { items, depth }) => {
                    if let Some(min_depth) = raised {
                        *depth = (*depth).max(min_depth);
                    }
                    let Some(item) = items.get_mut(*index) else {
                        return Err(unsupported(span));
                    };
                    current = item;
                }
                (
                    Step::Index(index_expr),
                    EvalValue::Array { items, depth } | EvalValue::Tuple { items, depth },
                ) => {
                    if let Some(min_depth) = raised {
                        *depth = (*depth).max(min_depth);
                    }
                    let Some(index) = indices.next().and_then(|v| v.as_expr().and_then(integer))
                    else {
                        return Err(unsupported(span));
                    };
                    let pos = resolve_bound(index_expr, index, items.len());
                    let Some(item) = usize::try_from(pos).ok().and_then(|i| items.get_mut(i))
                    else {
                        return Err(out_of_bounds(span));
                    };
                    current = item;
                }
                (Step::Index(index_expr), EvalValue::Vec(cv)) => {
                    if let Some(min_depth) = raised {
                        cv.max_elem_depth = cv.max_elem_depth.max(min_depth.saturating_sub(1));
                    }
                    let Some(index) = indices.next().and_then(|v| v.as_expr().and_then(integer))
                    else {
                        return Err(unsupported(span));
                    };
                    let pos = resolve_bound(index_expr, index, cv.items.len());
                    let Some(idx) = usize::try_from(pos).ok().filter(|&i| i < cv.items.len())
                    else {
                        return Err(out_of_bounds(span));
                    };
                    let vec = Rc::make_mut(&mut cv.items);
                    current = &mut vec[idx];
                }
                _ => return Err(unsupported(span)),
            }
        }
        match current {
            EvalValue::Vec(cv) => Ok(cv),
            _ => Err(unsupported(span)),
        }
    }

    fn read_vec_place(&mut self, expression: &'a TypedExpr) -> Result<(), Diagnostic> {
        use TypedExprKind as K;
        let span = expression.span;
        let (instance, pre_count, vec_place, piped) = match &expression.kind {
            K::Call(callee, arguments) => {
                let K::Function(FunctionRef::Builtin(instance)) = &callee.kind else {
                    return Err(unsupported(span));
                };
                let Some(last) = arguments.last() else {
                    return Err(unsupported(span));
                };
                (instance, arguments.len() - 1, last, false)
            }
            K::Binary(BinaryOp::Pipe, left, right) => match &right.kind {
                K::Function(FunctionRef::Builtin(instance)) => (instance, 0, left.as_ref(), true),
                K::Call(callee, pre_args) => {
                    let K::Function(FunctionRef::Builtin(instance)) = &callee.kind else {
                        return Err(unsupported(span));
                    };
                    (instance, pre_args.len(), left.as_ref(), true)
                }
                _ => return Err(unsupported(span)),
            },
            _ => return Err(unsupported(span)),
        };
        let Some((root, steps, Read::Value)) = Self::place_of(vec_place) else {
            return Err(unsupported(span));
        };
        let index_count = steps
            .iter()
            .filter(|step| matches!(step, Step::Index(_)))
            .count();
        let (args, indices) = if piped {
            let args = self.take(pre_count);
            let indices = self.take(index_count);
            (args, indices)
        } else {
            let indices = self.take(index_count);
            let args = self.take(pre_count);
            (args, indices)
        };
        let cv_ref = {
            let target = self.resolve_place_ref(root, &steps, indices, span)?;
            let PlaceTarget::Eval(EvalValue::Vec(cv)) = target else {
                return Err(unsupported(span));
            };
            cv.clone()
        };
        let value = self.eval_borrowed_vec_read(instance, &cv_ref, args, expression)?;
        self.stack.push(value);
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
                let value = self.aggregate_construct(
                    expression,
                    *union_id,
                    *case_id,
                    arguments.into_iter().next(),
                )?;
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
                if rules::const_std_op(&self.machine.functions[*id])
                    .is_some_and(|op| arguments.len() == op.arity()) =>
            {
                let op = rules::const_std_op(&self.machine.functions[*id]).unwrap();
                let value = self.eval_std_op(op, arguments, expression)?;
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
        self.stack.push(EvalValue::expr(Value {
            expr: TypedExpr {
                kind: TypedExprKind::Array(selected),
                ty: expression.ty.clone(),
                span,
            },
            size: total_size,
            depth: 1 + max_child_depth,
        }));
        Ok(())
    }

    fn slice_const(&mut self, expression: &'a TypedExpr, id: usize) -> Result<(), Diagnostic> {
        let span = expression.span;
        let TypedExprKind::Slice { start, end, .. } = &expression.kind else {
            return Err(unsupported(span));
        };
        let raw_end = match end {
            Some(_) => Some(
                self.pop(span)?
                    .as_expr()
                    .and_then(integer)
                    .ok_or_else(|| unsupported(span))?,
            ),
            None => None,
        };
        let raw_start = match start {
            Some(_) => Some(
                self.pop(span)?
                    .as_expr()
                    .and_then(integer)
                    .ok_or_else(|| unsupported(span))?,
            ),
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
            Some(_) => Some(
                self.pop(span)?
                    .as_expr()
                    .and_then(integer)
                    .ok_or_else(|| unsupported(span))?,
            ),
            None => None,
        };
        let raw_start = match start {
            Some(_) => Some(
                self.pop(span)?
                    .as_expr()
                    .and_then(integer)
                    .ok_or_else(|| unsupported(span))?,
            ),
            None => None,
        };
        let operands = steps
            .iter()
            .filter(|step| matches!(step, Step::Index(_)))
            .count();
        let indices = self.take(operands);
        let selected = {
            let target = self.resolve_place_ref(root, &steps, indices, span)?;
            let PlaceTarget::Expr(current) = target else {
                return Err(unsupported(span));
            };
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
        payload: Option<EvalValue>,
    ) -> Result<EvalValue, Diagnostic> {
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
                self.aggregate_construct(template, union_id, case_id, None)
            }
            Some(value) => {
                let Some(case_id) = cases.iter().position(|(name, _)| name == "Some") else {
                    return Err(unsupported(template.span));
                };
                self.aggregate_construct(template, union_id, case_id, Some(value))
            }
        }
    }

    fn slice_elements(
        &mut self,
        slice: EvalValue,
        span: Span,
    ) -> Result<Vec<EvalValue>, Diagnostic> {
        match slice {
            EvalValue::Expr(v) => match v.expr.kind {
                TypedExprKind::Array(items) => Ok(items
                    .into_iter()
                    .map(|e| EvalValue::expr(Value::measured(e)))
                    .collect()),
                _ => Err(unsupported(span)),
            },
            EvalValue::Array { items, .. } => Ok(items),
            _ => Err(unsupported(span)),
        }
    }

    fn vec_reserve_capacity(
        &mut self,
        cv: &mut ConstVec,
        additional: usize,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let len = cv.items.len();
        let Some(required) = len.checked_add(additional) else {
            return Err(trapped(span, "allocation size overflow"));
        };
        if required > i64::MAX as usize {
            return Err(trapped(span, "allocation size overflow"));
        }
        if required <= cv.capacity {
            return Ok(());
        }
        let mut next = if cv.capacity == 0 { 4 } else { cv.capacity };
        while next < required {
            if next > (i64::MAX as usize) / 2 {
                return Err(trapped(span, "allocation size overflow"));
            }
            next *= 2;
        }
        let elem_ty = cv.element_ty().cloned().ok_or_else(|| unsupported(span))?;
        self.charge_virtual(next, &elem_ty, span)?;
        cv.capacity = next;
        Ok(())
    }

    fn vec_grow_capacity(
        &mut self,
        cv: &mut ConstVec,
        required: usize,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if required > i64::MAX as usize {
            return Err(trapped(span, "allocation size overflow"));
        }
        if required <= cv.capacity {
            return Ok(());
        }
        let doubled = if cv.capacity == 0 {
            4
        } else if cv.capacity <= (i64::MAX as usize) / 2 {
            cv.capacity * 2
        } else {
            required
        };
        let next = required.max(doubled);
        let elem_ty = cv.element_ty().cloned().ok_or_else(|| unsupported(span))?;
        self.charge_virtual(next, &elem_ty, span)?;
        cv.capacity = next;
        Ok(())
    }

    fn vec_make_mut<'v>(
        &mut self,
        cv: &'v mut ConstVec,
        span: Span,
    ) -> Result<&'v mut Vec<EvalValue>, Diagnostic> {
        if Rc::strong_count(&cv.items) > 1 {
            let cost = cv.items.len();
            self.charge(cost, span)?;
        }
        Ok(Rc::make_mut(&mut cv.items))
    }

    fn vec_push_into(
        &mut self,
        cv: &mut ConstVec,
        item: EvalValue,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let item_depth = item.depth();
        if 1 + item_depth > MAX_NESTING {
            return Err(limit(span));
        }
        self.vec_reserve_capacity(cv, 1, span)?;
        let vec = self.vec_make_mut(cv, span)?;
        vec.push(item);
        cv.max_elem_depth = cv.max_elem_depth.max(item_depth);
        Ok(())
    }

    fn vec_insert_items(
        &mut self,
        cv: &mut ConstVec,
        index: usize,
        items: Vec<EvalValue>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let count = items.len();
        let Some(next_len) = cv.items.len().checked_add(count) else {
            return Err(trapped(span, "allocation size overflow"));
        };
        let mut max_added_depth = 0usize;
        for item in &items {
            max_added_depth = max_added_depth.max(item.depth());
        }
        if 1 + max_added_depth > MAX_NESTING {
            return Err(limit(span));
        }
        self.vec_grow_capacity(cv, next_len, span)?;
        let vec = self.vec_make_mut(cv, span)?;
        vec.splice(index..index, items);
        cv.max_elem_depth = cv.max_elem_depth.max(max_added_depth);
        Ok(())
    }

    fn eval_borrowed_vec_read(
        &mut self,
        instance: &BuiltinInstance,
        cv: &ConstVec,
        arguments: Vec<EvalValue>,
        template: &TypedExpr,
    ) -> Result<EvalValue, Diagnostic> {
        use Builtin::*;
        let span = template.span;
        match instance.builtin {
            VecLength => Ok(EvalValue::leaf(
                TypedExprKind::Int(cv.items.len() as u128),
                template,
            )),
            VecCapacity => Ok(EvalValue::leaf(
                TypedExprKind::Int(cv.capacity as u128),
                template,
            )),
            VecIsEmpty => Ok(EvalValue::leaf(
                TypedExprKind::Bool(cv.items.is_empty()),
                template,
            )),
            VecGet => {
                let [idx_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(idx_raw) = idx_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                match usize::try_from(idx_raw)
                    .ok()
                    .and_then(|idx| cv.items.get(idx))
                {
                    Some(item) => {
                        let cost = item.size();
                        self.charge(cost, span)?;
                        self.maybe_value(template, Some(item.clone()))
                    }
                    None => self.maybe_value(template, None),
                }
            }
            VecClone => {
                let len = cv.items.len();
                let cost = 1 + cv.items.iter().map(EvalValue::size).sum::<usize>();
                self.charge(cost, span)?;
                let elem_ty = cv.element_ty().cloned().ok_or_else(|| unsupported(span))?;
                self.charge_virtual(len, &elem_ty, span)?;
                Ok(EvalValue::Vec(ConstVec {
                    items: Rc::new(cv.items.as_ref().clone()),
                    capacity: len,
                    max_elem_depth: cv.max_elem_depth,
                    ty: template.ty.clone(),
                }))
            }
            VecAsSlice => {
                let cost = 1 + cv.items.iter().map(EvalValue::size).sum::<usize>();
                self.charge(cost, span)?;
                self.aggregate_array(template, cv.items.as_ref().clone())
            }
            _ => Err(unsupported(span)),
        }
    }

    fn eval_std_op(
        &mut self,
        op: rules::ConstStdOp,
        arguments: Vec<EvalValue>,
        template: &TypedExpr,
    ) -> Result<EvalValue, Diagnostic> {
        use rules::ConstStdOp as Op;
        let span = template.span;
        match op {
            Op::StringLength => {
                let [text_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf16(units))) =
                    text_val.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                Ok(EvalValue::leaf(
                    TypedExprKind::Int(units.len() as u128),
                    template,
                ))
            }
            Op::Utf8StringLength => {
                let [text_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf8(text))) =
                    text_val.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                Ok(EvalValue::leaf(
                    TypedExprKind::Int(text.len() as u128),
                    template,
                ))
            }
            Op::Utf8StringCharCount => {
                let [text_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf8(text))) =
                    text_val.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                Ok(EvalValue::leaf(
                    TypedExprKind::Int(text.chars().count() as u128),
                    template,
                ))
            }
            Op::StringChars => {
                let [text_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf16(units))) =
                    text_val.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                self.charge(1 + units.len(), span)?;
                let elem_tpl = TypedExpr {
                    kind: TypedExprKind::Unit,
                    ty: Type::Char,
                    span,
                };
                let items: Vec<EvalValue> = units
                    .iter()
                    .map(|&u| EvalValue::leaf(TypedExprKind::Int(u128::from(u)), &elem_tpl))
                    .collect();
                self.aggregate_array(template, items)
            }
            Op::Utf8StringChars => {
                let [text_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf8(text))) =
                    text_val.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                let elem_tpl = TypedExpr {
                    kind: TypedExprKind::Unit,
                    ty: Type::Utf8Char,
                    span,
                };
                let items: Vec<EvalValue> = text
                    .chars()
                    .map(|ch| EvalValue::leaf(TypedExprKind::Int(u128::from(ch as u32)), &elem_tpl))
                    .collect();
                self.charge(1 + items.len(), span)?;
                self.aggregate_array(template, items)
            }
            Op::Utf8StringValidUpTo => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::Array(items)) = v.as_expr().map(|e| &e.kind) else {
                    return Err(unsupported(span));
                };
                let bytes = extract_bytes(items, span)?;
                self.charge(1 + bytes.len(), span)?;
                let up_to = match std::str::from_utf8(&bytes) {
                    Ok(_) => bytes.len() as i64,
                    Err(err) => err.valid_up_to() as i64,
                };
                Ok(EvalValue::leaf(TypedExprKind::Int(up_to as u128), template))
            }
            Op::StringDecodeAt => {
                let [offset_val, text_val] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(offset_raw) = offset_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                let Some(TypedExprKind::String(StringLiteral::Utf16(units))) =
                    text_val.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                let Some(&unit) = usize::try_from(offset_raw)
                    .ok()
                    .and_then(|idx| units.get(idx))
                else {
                    return Err(out_of_bounds(span));
                };
                let ch_val = EvalValue::leaf(
                    TypedExprKind::Int(u128::from(unit)),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::Char,
                        span,
                    },
                );
                let next_val = EvalValue::leaf(
                    TypedExprKind::Int((offset_raw as u64).wrapping_add(1) as u128),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::I64,
                        span,
                    },
                );
                self.aggregate_tuple(template, vec![ch_val, next_val])
            }
            Op::UnicodePropertyRanges => {
                let [name_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf16(units))) =
                    name_val.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                self.eval_unicode_property_ranges(units, template)
            }
            Op::StringSlice | Op::StringSub | Op::Utf8StringSlice | Op::Utf8StringSub => {
                let [first_val, second_val, text_val] =
                    <[EvalValue; 3]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (Some(first_raw), Some(second_raw)) = (
                    first_val.as_expr().and_then(integer),
                    second_val.as_expr().and_then(integer),
                ) else {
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
                    _ => unreachable!(),
                };
                match (op, text_val.as_expr().map(|e| &e.kind)) {
                    (
                        Op::StringSlice | Op::StringSub,
                        Some(TypedExprKind::String(StringLiteral::Utf16(units))),
                    ) => {
                        let len = units.len() as i64;
                        if first < 0 || last < first || last > len {
                            return self.maybe_value(template, None);
                        }
                        let slice = units[first as usize..last as usize].to_vec();
                        let payload = EvalValue::leaf(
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
                        Some(TypedExprKind::String(StringLiteral::Utf8(text))),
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
                        let payload = EvalValue::leaf(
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
        }
    }

    fn eval_unicode_property_ranges(
        &mut self,
        name_units: &[u16],
        template: &TypedExpr,
    ) -> Result<EvalValue, Diagnostic> {
        let span = template.span;
        let Ok(name) = String::from_utf16(name_units) else {
            return self.maybe_value(template, None);
        };
        let mask: u64 = match name.as_str() {
            "L" => 31,
            "M" => 224,
            "N" => 1792,
            "P" => 260_096,
            "S" => 3_932_160,
            "Z" => 29_360_128,
            "C" => 1_040_187_392,
            "LC" => 7,
            other if other.len() == 2 => {
                const NAMES: [&str; 30] = [
                    "Lu", "Ll", "Lt", "Lm", "Lo", "Mn", "Mc", "Me", "Nd", "Nl", "No", "Pc", "Pd",
                    "Ps", "Pe", "Pi", "Pf", "Po", "Sm", "Sc", "Sk", "So", "Zs", "Zl", "Zp", "Cc",
                    "Cf", "Cs", "Co", "Cn",
                ];
                NAMES
                    .iter()
                    .position(|&entry| entry == other)
                    .map_or(0, |idx| 1u64 << idx)
            }
            _ => 0,
        };
        let tables = unicode_tables();
        let pairs: Vec<(i64, i64)> = if mask != 0 {
            let mut out = Vec::new();
            let mut open: i64 = -1;
            for &entry in &tables[0] {
                let entry = i64::from(entry);
                let start = entry >> 5;
                let selected = ((mask >> (entry & 31)) & 1) == 1;
                if selected && open < 0 {
                    open = start;
                } else if !selected && open >= 0 {
                    out.push((open, start - 1));
                    open = -1;
                }
            }
            if open >= 0 {
                out.push((open, 1_114_111));
            }
            out
        } else {
            let table_id = match name.as_str() {
                "Alphabetic" => 1,
                "White_Space" => 2,
                "Join_Control" => 3,
                _ => return self.maybe_value(template, None),
            };
            tables[table_id]
                .chunks_exact(2)
                .map(|pair| (i64::from(pair[0]), i64::from(pair[1])))
                .collect()
        };
        self.charge(1 + pairs.len() * 3, span)?;
        let pair_ty = Type::Tuple(vec![Type::I64, Type::I64]);
        let pair_tpl = TypedExpr {
            kind: TypedExprKind::Unit,
            ty: pair_ty.clone(),
            span,
        };
        let i64_tpl = TypedExpr {
            kind: TypedExprKind::Unit,
            ty: Type::I64,
            span,
        };
        let array_tpl = TypedExpr {
            kind: TypedExprKind::Unit,
            ty: Type::Array(Box::new(pair_ty)),
            span,
        };
        let mut items = Vec::with_capacity(pairs.len());
        for (lo, hi) in pairs {
            let a = EvalValue::leaf(TypedExprKind::Int((lo as u64) as u128), &i64_tpl);
            let b = EvalValue::leaf(TypedExprKind::Int((hi as u64) as u128), &i64_tpl);
            items.push(self.aggregate_tuple(&pair_tpl, vec![a, b])?);
        }
        let array = self.aggregate_array(&array_tpl, items)?;
        self.maybe_value(template, Some(array))
    }

    #[inline(never)]
    fn eval_vec_or_text_builtin(
        &mut self,
        instance: &BuiltinInstance,
        arguments: Vec<EvalValue>,
        template: &TypedExpr,
    ) -> Result<EvalValue, Diagnostic> {
        use Builtin::*;
        let span = template.span;
        match instance.builtin {
            CharToU16 | CharOfU16 => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(raw) = v.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                Ok(EvalValue::leaf(
                    TypedExprKind::Int(raw & mask(16)),
                    template,
                ))
            }
            Utf8CharToU32 => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(raw) = v.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                Ok(EvalValue::leaf(
                    TypedExprKind::Int(raw & mask(32)),
                    template,
                ))
            }
            Utf8CharOfU32 | Utf8CharOfU32Unchecked => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(raw) = v.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                let code = (raw & mask(32)) as u32;
                let valid = !(0xD800..=0xDFFF).contains(&code) && code <= 0x10_FFFF;
                if instance.builtin == Utf8CharOfU32 {
                    let payload = valid.then(|| {
                        EvalValue::leaf(
                            TypedExprKind::Int(u128::from(code)),
                            &TypedExpr {
                                kind: TypedExprKind::Unit,
                                ty: Type::Utf8Char,
                                span,
                            },
                        )
                    });
                    return self.maybe_value(template, payload);
                }
                if !valid {
                    return Err(trapped(span, "invalid Unicode scalar value"));
                }
                Ok(EvalValue::leaf(
                    TypedExprKind::Int(u128::from(code)),
                    template,
                ))
            }
            CloneString | CloneUtf8String => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                Ok(v.relabel(template))
            }
            StringFromUtf8 => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf8(text))) =
                    v.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                let units: Vec<u16> = text.encode_utf16().collect();
                self.charge(1 + units.len(), span)?;
                Ok(EvalValue::leaf(
                    TypedExprKind::String(StringLiteral::Utf16(units)),
                    template,
                ))
            }
            Utf8StringFromString => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf16(units))) =
                    v.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                let mut text = String::with_capacity(units.len());
                for item in char::decode_utf16(units.iter().copied()) {
                    match item {
                        Ok(ch) => text.push(ch),
                        Err(_) => {
                            return Err(trapped(span, "unpaired surrogate in Utf8String.of_str"));
                        }
                    }
                }
                self.charge(1 + text.len(), span)?;
                Ok(EvalValue::leaf(
                    TypedExprKind::String(StringLiteral::Utf8(text)),
                    template,
                ))
            }
            StringIsWellFormed => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf16(units))) =
                    v.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                let ok = char::decode_utf16(units.iter().copied()).all(|r| r.is_ok());
                Ok(EvalValue::leaf(TypedExprKind::Bool(ok), template))
            }
            StringToWellFormed => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf16(units))) =
                    v.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                let mut repaired = Vec::with_capacity(units.len());
                let mut buf = [0u16; 2];
                for item in char::decode_utf16(units.iter().copied()) {
                    match item {
                        Ok(ch) => repaired.extend_from_slice(ch.encode_utf16(&mut buf)),
                        Err(_) => repaired.push(0xFFFD),
                    }
                }
                self.charge(1 + repaired.len(), span)?;
                Ok(EvalValue::leaf(
                    TypedExprKind::String(StringLiteral::Utf16(repaired)),
                    template,
                ))
            }
            StringToCodeUnits => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf16(units))) =
                    v.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                self.charge(1 + units.len(), span)?;
                let u16_tpl = TypedExpr {
                    kind: TypedExprKind::Unit,
                    ty: Type::Integer(16, false),
                    span,
                };
                let items = units
                    .iter()
                    .map(|&u| EvalValue::leaf(TypedExprKind::Int(u128::from(u)), &u16_tpl))
                    .collect();
                self.aggregate_array(template, items)
            }
            StringFromCodeUnits => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::Array(items)) = v.as_expr().map(|e| &e.kind) else {
                    return Err(unsupported(span));
                };
                if items.len() > 9_007_199_254_740_991 {
                    return Err(trapped(span, "string length exceeds limit"));
                }
                let mut units = Vec::with_capacity(items.len());
                for item in items {
                    let Some(u) = integer(item) else {
                        return Err(unsupported(span));
                    };
                    units.push(u as u16);
                }
                self.charge(1 + units.len(), span)?;
                Ok(EvalValue::leaf(
                    TypedExprKind::String(StringLiteral::Utf16(units)),
                    template,
                ))
            }
            Utf8StringToBytes | Utf8StringAsBytes => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::String(StringLiteral::Utf8(text))) =
                    v.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                self.charge(1 + text.len(), span)?;
                let u8_tpl = TypedExpr {
                    kind: TypedExprKind::Unit,
                    ty: Type::Integer(8, false),
                    span,
                };
                let items = text
                    .as_bytes()
                    .iter()
                    .map(|&b| EvalValue::leaf(TypedExprKind::Int(u128::from(b)), &u8_tpl))
                    .collect();
                self.aggregate_array(template, items)
            }
            Utf8StringIsValid => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::Array(items)) = v.as_expr().map(|e| &e.kind) else {
                    return Err(unsupported(span));
                };
                let bytes = extract_bytes(items, span)?;
                Ok(EvalValue::leaf(
                    TypedExprKind::Bool(std::str::from_utf8(&bytes).is_ok()),
                    template,
                ))
            }
            Utf8StringValidateDetail => {
                let [first, last, v] =
                    <[EvalValue; 3]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (Some(TypedExprKind::Int(first_raw)), Some(TypedExprKind::Int(last_raw))) = (
                    first.as_expr().map(|e| &e.kind),
                    last.as_expr().map(|e| &e.kind),
                ) else {
                    return Err(unsupported(span));
                };
                let Some(TypedExprKind::Array(items)) = v.as_expr().map(|e| &e.kind) else {
                    return Err(unsupported(span));
                };
                let bytes = extract_bytes(items, span)?;
                let len = bytes.len() as i64;
                let f = ((*first_raw as i64).max(0)).min(len) as usize;
                let l = ((*last_raw as i64).max(f as i64)).min(len) as usize;
                let sub = &bytes[f..l];
                self.charge(1 + sub.len(), span)?;
                let (up_to, code) = match std::str::from_utf8(sub) {
                    Ok(_) => (sub.len() as i64, 0i64),
                    Err(err) => (
                        err.valid_up_to() as i64,
                        err.error_len().map_or(-1i64, |n| n as i64),
                    ),
                };
                let i64_tpl = TypedExpr {
                    kind: TypedExprKind::Unit,
                    ty: Type::I64,
                    span,
                };
                self.aggregate_tuple(
                    template,
                    vec![
                        EvalValue::leaf(TypedExprKind::Int(up_to as u128), &i64_tpl),
                        EvalValue::leaf(TypedExprKind::Int((code as u64) as u128), &i64_tpl),
                    ],
                )
            }
            Utf8StringFromSliceLossy | StringFromUtf8Lossy => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::Array(items)) = v.as_expr().map(|e| &e.kind) else {
                    return Err(unsupported(span));
                };
                let bytes = extract_bytes(items, span)?;
                let lossy = String::from_utf8_lossy(&bytes).into_owned();
                if instance.builtin == Utf8StringFromSliceLossy {
                    self.charge(1 + lossy.len(), span)?;
                    Ok(EvalValue::leaf(
                        TypedExprKind::String(StringLiteral::Utf8(lossy)),
                        template,
                    ))
                } else {
                    let units: Vec<u16> = lossy.encode_utf16().collect();
                    if units.len() > 9_007_199_254_740_991 {
                        return Err(trapped(span, "string length exceeds limit"));
                    }
                    self.charge(1 + units.len(), span)?;
                    Ok(EvalValue::leaf(
                        TypedExprKind::String(StringLiteral::Utf16(units)),
                        template,
                    ))
                }
            }
            Utf8StringFromBytes | Utf8StringFromSlice | Utf8StringFromValidBytes => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::Array(items)) = v.as_expr().map(|e| &e.kind) else {
                    return Err(unsupported(span));
                };
                let bytes = extract_bytes(items, span)?;
                self.charge(1 + bytes.len(), span)?;
                let text = String::from_utf8(bytes);
                if instance.builtin == Utf8StringFromValidBytes {
                    let Ok(s) = text else {
                        return Err(trapped(span, "invalid UTF-8 bytes"));
                    };
                    return Ok(EvalValue::leaf(
                        TypedExprKind::String(StringLiteral::Utf8(s)),
                        template,
                    ));
                }
                let payload = text.ok().map(|s| {
                    EvalValue::leaf(
                        TypedExprKind::String(StringLiteral::Utf8(s)),
                        &TypedExpr {
                            kind: TypedExprKind::Unit,
                            ty: Type::Utf8String,
                            span,
                        },
                    )
                });
                self.maybe_value(template, payload)
            }
            StringTryFromUtf8Slice => {
                let [v] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(TypedExprKind::Array(items)) = v.as_expr().map(|e| &e.kind) else {
                    return Err(unsupported(span));
                };
                let bytes = extract_bytes(items, span)?;
                self.charge(1 + bytes.len(), span)?;
                let payload = match String::from_utf8(bytes) {
                    Ok(s) => {
                        let units: Vec<u16> = s.encode_utf16().collect();
                        if units.len() > 9_007_199_254_740_991 {
                            None
                        } else {
                            Some(EvalValue::leaf(
                                TypedExprKind::String(StringLiteral::Utf16(units)),
                                &TypedExpr {
                                    kind: TypedExprKind::Unit,
                                    ty: Type::String,
                                    span,
                                },
                            ))
                        }
                    }
                    Err(_) => None,
                };
                self.maybe_value(template, payload)
            }
            Utf8StringFromValidSlice => {
                let [first_val, last_val, text_val] =
                    <[EvalValue; 3]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (Some(first_raw), Some(last_raw)) = (
                    first_val.as_expr().and_then(integer),
                    last_val.as_expr().and_then(integer),
                ) else {
                    return Err(unsupported(span));
                };
                let Some(TypedExprKind::String(StringLiteral::Utf8(text))) =
                    text_val.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                let first = first_raw as u64;
                let last = last_raw as u64;
                if first > last || last > text.len() as u64 {
                    return Err(out_of_bounds(span));
                }
                let (lo, hi) = (first as usize, last as usize);
                if !text.is_char_boundary(lo) || !text.is_char_boundary(hi) {
                    return Err(trapped(span, "invalid UTF-8 boundary"));
                }
                let slice = text[lo..hi].to_owned();
                self.charge(1 + slice.len(), span)?;
                Ok(EvalValue::leaf(
                    TypedExprKind::String(StringLiteral::Utf8(slice)),
                    template,
                ))
            }
            Utf8StringDecodeAt => {
                let [offset_val, text_val] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(offset_raw) = offset_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                let Some(TypedExprKind::String(StringLiteral::Utf8(text))) =
                    text_val.as_expr().map(|e| &e.kind)
                else {
                    return Err(unsupported(span));
                };
                let Some(offset) = usize::try_from(offset_raw)
                    .ok()
                    .filter(|&idx| idx < text.len())
                else {
                    return Err(out_of_bounds(span));
                };
                if !text.is_char_boundary(offset) {
                    return Err(trapped(span, "invalid UTF-8 character boundary"));
                }
                let ch = text[offset..].chars().next().expect("valid UTF-8 char");
                let next = offset + ch.len_utf8();
                let ch_val = EvalValue::leaf(
                    TypedExprKind::Int(u128::from(ch as u32)),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::Utf8Char,
                        span,
                    },
                );
                let next_val = EvalValue::leaf(
                    TypedExprKind::Int(next as u128),
                    &TypedExpr {
                        kind: TypedExprKind::Unit,
                        ty: Type::I64,
                        span,
                    },
                );
                self.aggregate_tuple(template, vec![ch_val, next_val])
            }
            StringCompare => {
                let [a, b] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (
                    Some(TypedExprKind::String(StringLiteral::Utf16(left))),
                    Some(TypedExprKind::String(StringLiteral::Utf16(right))),
                ) = (a.as_expr().map(|e| &e.kind), b.as_expr().map(|e| &e.kind))
                else {
                    return Err(unsupported(span));
                };
                let ord: i64 = match left.cmp(right) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                };
                Ok(EvalValue::leaf(
                    TypedExprKind::Int((ord as u64) as u128),
                    template,
                ))
            }
            StringFindFrom => {
                let [start_val, needle_val, text_val] =
                    <[EvalValue; 3]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(start_raw) = start_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                let (
                    Some(TypedExprKind::String(StringLiteral::Utf16(needle))),
                    Some(TypedExprKind::String(StringLiteral::Utf16(text))),
                ) = (
                    needle_val.as_expr().map(|e| &e.kind),
                    text_val.as_expr().map(|e| &e.kind),
                )
                else {
                    return Err(unsupported(span));
                };
                let start = start_raw as i64;
                if start < 0 || (start as usize) > text.len() {
                    return self.maybe_value(template, None);
                }
                let start_usize = start as usize;
                let found = if needle.is_empty() {
                    Some(start_usize)
                } else if needle.len() > text.len() - start_usize {
                    None
                } else {
                    text[start_usize..]
                        .windows(needle.len())
                        .position(|window| window == needle.as_slice())
                        .map(|offset| start_usize + offset)
                };
                match found {
                    Some(at) => {
                        let payload = EvalValue::leaf(
                            TypedExprKind::Int((at as u64) as u128),
                            &TypedExpr {
                                kind: TypedExprKind::Int(0),
                                ty: Type::I64,
                                span,
                            },
                        );
                        self.maybe_value(template, Some(payload))
                    }
                    None => self.maybe_value(template, None),
                }
            }
            StringSplitSingle => {
                let [sep_val, text_val] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (
                    Some(TypedExprKind::String(StringLiteral::Utf16(sep))),
                    Some(TypedExprKind::String(StringLiteral::Utf16(text))),
                ) = (
                    sep_val.as_expr().map(|e| &e.kind),
                    text_val.as_expr().map(|e| &e.kind),
                )
                else {
                    return Err(unsupported(span));
                };
                if sep.len() != 1 {
                    return Err(unsupported(span));
                }
                let unit = sep[0];
                let str_tpl = TypedExpr {
                    kind: TypedExprKind::Int(0),
                    ty: Type::String,
                    span,
                };
                let mut parts = Vec::new();
                let mut start = 0usize;
                for (i, &u) in text.iter().enumerate() {
                    if u == unit {
                        parts.push(EvalValue::leaf(
                            TypedExprKind::String(StringLiteral::Utf16(text[start..i].to_vec())),
                            &str_tpl,
                        ));
                        start = i + 1;
                    }
                }
                parts.push(EvalValue::leaf(
                    TypedExprKind::String(StringLiteral::Utf16(text[start..].to_vec())),
                    &str_tpl,
                ));
                self.aggregate_array(template, parts)
            }
            StringReplaceSingle => {
                let [needle_val, repl_val, text_val] =
                    <[EvalValue; 3]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (
                    Some(TypedExprKind::String(StringLiteral::Utf16(needle))),
                    Some(TypedExprKind::String(StringLiteral::Utf16(repl))),
                    Some(TypedExprKind::String(StringLiteral::Utf16(text))),
                ) = (
                    needle_val.as_expr().map(|e| &e.kind),
                    repl_val.as_expr().map(|e| &e.kind),
                    text_val.as_expr().map(|e| &e.kind),
                )
                else {
                    return Err(unsupported(span));
                };
                if needle.len() != 1 {
                    return Err(unsupported(span));
                }
                let unit = needle[0];
                let mut out = Vec::with_capacity(text.len());
                for &u in text {
                    if u == unit {
                        out.extend_from_slice(repl);
                    } else {
                        out.push(u);
                    }
                }
                if out.len() > 9_007_199_254_740_991 {
                    return Err(trapped(span, "string length exceeds limit"));
                }
                Ok(EvalValue::leaf(
                    TypedExprKind::String(StringLiteral::Utf16(out)),
                    template,
                ))
            }
            StringRfind => {
                let [needle_val, text_val] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (
                    Some(TypedExprKind::String(StringLiteral::Utf16(needle))),
                    Some(TypedExprKind::String(StringLiteral::Utf16(text))),
                ) = (
                    needle_val.as_expr().map(|e| &e.kind),
                    text_val.as_expr().map(|e| &e.kind),
                )
                else {
                    return Err(unsupported(span));
                };
                let found = if needle.is_empty() {
                    Some(text.len())
                } else if needle.len() > text.len() {
                    None
                } else {
                    text.windows(needle.len())
                        .rposition(|window| window == needle.as_slice())
                };
                match found {
                    Some(at) => {
                        let payload = EvalValue::leaf(
                            TypedExprKind::Int((at as u64) as u128),
                            &TypedExpr {
                                kind: TypedExprKind::Int(0),
                                ty: Type::I64,
                                span,
                            },
                        );
                        self.maybe_value(template, Some(payload))
                    }
                    None => self.maybe_value(template, None),
                }
            }
            Utf8StringCompare => {
                let [a, b] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (
                    Some(TypedExprKind::String(StringLiteral::Utf8(left))),
                    Some(TypedExprKind::String(StringLiteral::Utf8(right))),
                ) = (a.as_expr().map(|e| &e.kind), b.as_expr().map(|e| &e.kind))
                else {
                    return Err(unsupported(span));
                };
                let ord: i64 = match left.as_bytes().cmp(right.as_bytes()) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                };
                Ok(EvalValue::leaf(
                    TypedExprKind::Int((ord as u64) as u128),
                    template,
                ))
            }
            UnicodeTableLength => {
                let [table_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(table_raw) = table_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                let tables = unicode_tables();
                let Some(table) = usize::try_from(table_raw)
                    .ok()
                    .and_then(|id| tables.get(id))
                else {
                    return Err(trapped(span, "Unicode table index out of bounds"));
                };
                Ok(EvalValue::leaf(
                    TypedExprKind::Int(table.len() as u128),
                    template,
                ))
            }
            UnicodeTableEntry => {
                let [table_val, index_val] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (Some(table_raw), Some(index_raw)) = (
                    table_val.as_expr().and_then(integer),
                    index_val.as_expr().and_then(integer),
                ) else {
                    return Err(unsupported(span));
                };
                let tables = unicode_tables();
                let Some(&entry) = usize::try_from(table_raw)
                    .ok()
                    .and_then(|id| tables.get(id))
                    .and_then(|t| usize::try_from(index_raw).ok().and_then(|i| t.get(i)))
                else {
                    return Err(trapped(span, "Unicode table entry out of bounds"));
                };
                Ok(EvalValue::leaf(
                    TypedExprKind::Int((i64::from(entry) as u64) as u128),
                    template,
                ))
            }
            VecEmpty => Ok(EvalValue::Vec(ConstVec {
                items: Rc::new(Vec::new()),
                capacity: 0,
                max_elem_depth: 0,
                ty: template.ty.clone(),
            })),
            VecWithCapacity => {
                let [cap_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(cap_raw) = cap_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                if cap_raw >> 63 != 0 {
                    return Err(trapped(
                        span,
                        "negative Vec capacity; use a capacity of at least 0",
                    ));
                }
                let cap = usize::try_from(cap_raw).map_err(|_| virtual_limit(span))?;
                let elem_ty = instance.types.first().ok_or_else(|| unsupported(span))?;
                self.charge_virtual(cap, elem_ty, span)?;
                Ok(EvalValue::Vec(ConstVec {
                    items: Rc::new(Vec::with_capacity(cap)),
                    capacity: cap,
                    max_elem_depth: 0,
                    ty: template.ty.clone(),
                }))
            }
            VecOfArray => {
                let [arr_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let items = self.slice_elements(arr_val, span)?;
                let len = items.len();
                let elem_ty = instance.types.first().ok_or_else(|| unsupported(span))?;
                self.charge_virtual(len, elem_ty, span)?;
                let max_elem_depth = items.iter().map(EvalValue::depth).max().unwrap_or(0);
                Ok(EvalValue::Vec(ConstVec {
                    items: Rc::new(items),
                    capacity: len,
                    max_elem_depth,
                    ty: template.ty.clone(),
                }))
            }
            VecToArray | VecIntoArray => {
                let [vec_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let EvalValue::Vec(cv) = vec_val else {
                    return Err(unsupported(span));
                };
                let items = Rc::try_unwrap(cv.items).unwrap_or_else(|rc| (*rc).clone());
                self.aggregate_array(template, items)
            }
            VecLength | VecCapacity | VecIsEmpty | VecGet | VecClone | VecAsSlice => {
                let mut args = arguments;
                let Some(EvalValue::Vec(cv)) = args.pop() else {
                    return Err(unsupported(span));
                };
                self.eval_borrowed_vec_read(instance, &cv, args, template)
            }
            VecPush => {
                let [item, vec_val] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let EvalValue::Vec(mut cv) = vec_val else {
                    return Err(unsupported(span));
                };
                self.vec_push_into(&mut cv, item, span)?;
                Ok(EvalValue::Vec(cv).relabel(template))
            }
            VecPop => {
                let [vec_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let EvalValue::Vec(mut cv) = vec_val else {
                    return Err(unsupported(span));
                };
                let Type::Tuple(parts) = &template.ty else {
                    return Err(unsupported(span));
                };
                let maybe_tpl = TypedExpr {
                    kind: TypedExprKind::Unit,
                    ty: parts[1].clone(),
                    span,
                };
                let popped = if cv.items.is_empty() {
                    None
                } else {
                    let vec = self.vec_make_mut(&mut cv, span)?;
                    let item = vec.pop();
                    cv.recompute_depth();
                    item
                };
                let opt = self.maybe_value(&maybe_tpl, popped)?;
                self.aggregate_tuple(template, vec![EvalValue::Vec(cv), opt])
            }
            VecClear => {
                let [vec_val] =
                    <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let EvalValue::Vec(mut cv) = vec_val else {
                    return Err(unsupported(span));
                };
                if !cv.items.is_empty() {
                    let vec = self.vec_make_mut(&mut cv, span)?;
                    vec.clear();
                    cv.max_elem_depth = 0;
                }
                Ok(EvalValue::Vec(cv).relabel(template))
            }
            VecTruncate => {
                let [len_val, vec_val] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(len_raw) = len_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                if len_raw >> 63 != 0 {
                    return Err(out_of_bounds(span));
                }
                let EvalValue::Vec(mut cv) = vec_val else {
                    return Err(unsupported(span));
                };
                let target = usize::try_from(len_raw).unwrap_or(usize::MAX);
                if target < cv.items.len() {
                    let vec = self.vec_make_mut(&mut cv, span)?;
                    vec.truncate(target);
                    cv.recompute_depth();
                }
                Ok(EvalValue::Vec(cv).relabel(template))
            }
            VecReserve => {
                let [add_val, vec_val] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(add_raw) = add_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                if add_raw >> 63 != 0 {
                    return Err(trapped(span, "allocation size overflow"));
                }
                let additional = usize::try_from(add_raw).map_err(|_| virtual_limit(span))?;
                let EvalValue::Vec(mut cv) = vec_val else {
                    return Err(unsupported(span));
                };
                self.vec_reserve_capacity(&mut cv, additional, span)?;
                Ok(EvalValue::Vec(cv).relabel(template))
            }
            VecSetCapacity => {
                let [cap_val, vec_val] =
                    <[EvalValue; 2]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(cap_raw) = cap_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                let EvalValue::Vec(mut cv) = vec_val else {
                    return Err(unsupported(span));
                };
                if cap_raw >> 63 != 0 {
                    return Err(out_of_bounds(span));
                }
                let cap = usize::try_from(cap_raw).map_err(|_| virtual_limit(span))?;
                if cap < cv.items.len() {
                    return Err(out_of_bounds(span));
                }
                if cap != cv.capacity {
                    let elem_ty = cv.element_ty().cloned().ok_or_else(|| unsupported(span))?;
                    self.charge_virtual(cap, &elem_ty, span)?;
                    cv.capacity = cap;
                }
                Ok(EvalValue::Vec(cv).relabel(template))
            }
            VecSet => {
                let [idx_val, item, vec_val] =
                    <[EvalValue; 3]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(idx_raw) = idx_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                let EvalValue::Vec(mut cv) = vec_val else {
                    return Err(unsupported(span));
                };
                let Some(idx) = usize::try_from(idx_raw)
                    .ok()
                    .filter(|&i| i < cv.items.len())
                else {
                    return Err(out_of_bounds(span));
                };
                let item_depth = item.depth();
                if 1 + item_depth > MAX_NESTING {
                    return Err(limit(span));
                }
                let vec = self.vec_make_mut(&mut cv, span)?;
                vec[idx] = item;
                cv.max_elem_depth = cv.max_elem_depth.max(item_depth);
                Ok(EvalValue::Vec(cv).relabel(template))
            }
            VecSwap => {
                let [i_val, j_val, vec_val] =
                    <[EvalValue; 3]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (Some(i_raw), Some(j_raw)) = (
                    i_val.as_expr().and_then(integer),
                    j_val.as_expr().and_then(integer),
                ) else {
                    return Err(unsupported(span));
                };
                let EvalValue::Vec(mut cv) = vec_val else {
                    return Err(unsupported(span));
                };
                let len = cv.items.len();
                let (Some(i), Some(j)) = (
                    usize::try_from(i_raw).ok().filter(|&x| x < len),
                    usize::try_from(j_raw).ok().filter(|&x| x < len),
                ) else {
                    return Err(out_of_bounds(span));
                };
                if i != j {
                    let vec = self.vec_make_mut(&mut cv, span)?;
                    vec.swap(i, j);
                }
                Ok(EvalValue::Vec(cv).relabel(template))
            }
            VecInsert => {
                let [idx_val, item, vec_val] =
                    <[EvalValue; 3]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let Some(idx_raw) = idx_val.as_expr().and_then(integer) else {
                    return Err(unsupported(span));
                };
                let EvalValue::Vec(mut cv) = vec_val else {
                    return Err(unsupported(span));
                };
                let Some(idx) = usize::try_from(idx_raw)
                    .ok()
                    .filter(|&i| i <= cv.items.len())
                else {
                    return Err(out_of_bounds(span));
                };
                self.vec_insert_items(&mut cv, idx, vec![item], span)?;
                Ok(EvalValue::Vec(cv).relabel(template))
            }
            VecSplice => {
                let [idx_val, count_val, arr_val, vec_val] =
                    <[EvalValue; 4]>::try_from(arguments).map_err(|_| unsupported(span))?;
                let (Some(idx_raw), Some(count_raw)) = (
                    idx_val.as_expr().and_then(integer),
                    count_val.as_expr().and_then(integer),
                ) else {
                    return Err(unsupported(span));
                };
                let EvalValue::Vec(mut cv) = vec_val else {
                    return Err(unsupported(span));
                };
                let len = cv.items.len();
                let Some(idx) = usize::try_from(idx_raw).ok().filter(|&i| i <= len) else {
                    return Err(out_of_bounds(span));
                };
                let Some(count) = usize::try_from(count_raw).ok().filter(|&c| c <= len - idx)
                else {
                    return Err(out_of_bounds(span));
                };
                let items = self.slice_elements(arr_val, span)?;
                let kept = len - count;
                let Some(next_len) = kept.checked_add(items.len()) else {
                    return Err(trapped(span, "allocation size overflow"));
                };
                let mut max_added_depth = 0usize;
                for item in &items {
                    max_added_depth = max_added_depth.max(item.depth());
                }
                if 1 + max_added_depth > MAX_NESTING {
                    return Err(limit(span));
                }
                self.vec_grow_capacity(&mut cv, next_len, span)?;
                let vec = self.vec_make_mut(&mut cv, span)?;
                vec.splice(idx..idx + count, items);
                cv.recompute_depth();
                Ok(EvalValue::Vec(cv).relabel(template))
            }
            _ => Err(unsupported(span)),
        }
    }

    #[inline(never)]
    fn eval_builtin(
        &mut self,
        instance: &BuiltinInstance,
        arguments: Vec<EvalValue>,
        template: &TypedExpr,
    ) -> Result<EvalValue, Diagnostic> {
        use Builtin::*;
        let span = template.span;
        if instance.builtin == Not {
            let [operand] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
            let Some(TypedExprKind::Bool(value)) = operand.as_expr().map(|e| &e.kind) else {
                return Err(unsupported(span));
            };
            return Ok(EvalValue::leaf(TypedExprKind::Bool(!value), template));
        }
        if matches!(instance.builtin, BoolLikely | BoolUnlikely) {
            let [operand] = <[EvalValue; 1]>::try_from(arguments).map_err(|_| unsupported(span))?;
            let Some(TypedExprKind::Bool(value)) = operand.as_expr().map(|e| &e.kind) else {
                return Err(unsupported(span));
            };
            return Ok(EvalValue::leaf(TypedExprKind::Bool(*value), template));
        }
        if !instance.builtin.name().starts_with("Int.") {
            return self.eval_vec_or_text_builtin(instance, arguments, template);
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
        let maybe_int = |this: &mut Self, value: Option<u128>| -> Result<EvalValue, Diagnostic> {
            let payload = value.map(|v| {
                EvalValue::leaf(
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
        if instance.builtin == IntSelect {
            let [cond, when_true, when_false] =
                <[EvalValue; 3]>::try_from(arguments).map_err(|_| unsupported(span))?;
            let Some(TypedExprKind::Bool(flag)) = cond.as_expr().map(|e| &e.kind) else {
                return Err(unsupported(span));
            };
            let Some(t) = when_true.as_expr().and_then(integer) else {
                return Err(unsupported(span));
            };
            let Some(f) = when_false.as_expr().and_then(integer) else {
                return Err(unsupported(span));
            };
            let chosen = if *flag { t } else { f };
            return Ok(EvalValue::leaf(TypedExprKind::Int(chosen & m), template));
        }
        let ints: Vec<u128> = arguments
            .iter()
            .map(|arg| arg.as_expr().and_then(integer))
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
                return Ok(EvalValue::leaf(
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
        Ok(EvalValue::leaf(TypedExprKind::Int(raw), template))
    }
}

fn extract_bytes(items: &[TypedExpr], span: Span) -> Result<Vec<u8>, Diagnostic> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(b) = integer(item) else {
            return Err(unsupported(span));
        };
        out.push(b as u8);
    }
    Ok(out)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_validate_detail_masks_negative_code_to_64_bits() {
        let module = crate::analyze("0i64").unwrap();
        let constants = BTreeSet::new();
        let const_functions = BTreeSet::new();
        let values = BTreeMap::new();
        let mut remaining = 1024usize;
        let mut machine = Machine {
            functions: &[],
            constants: &constants,
            const_functions: &const_functions,
            values: &values,
            types: module.types(),
            remaining: &mut remaining,
        };
        let mut run = Run {
            machine: &mut machine,
            tasks: Vec::new(),
            stack: Vec::new(),
            frames: Vec::new(),
            virtual_bytes: 0,
        };
        let span = Span::default();
        let i64_tpl = TypedExpr {
            kind: TypedExprKind::Unit,
            ty: Type::I64,
            span,
        };
        let u8_ty = Type::Integer(8, false);
        let bytes_tpl = TypedExpr {
            kind: TypedExprKind::Unit,
            ty: Type::Array(Box::new(u8_ty.clone())),
            span,
        };
        let byte_expr = |b: u8| TypedExpr {
            kind: TypedExprKind::Int(u128::from(b)),
            ty: u8_ty.clone(),
            span,
        };
        let bytes = EvalValue::leaf(
            TypedExprKind::Array(vec![byte_expr(0xE3), byte_expr(0x81)]),
            &bytes_tpl,
        );
        let template = TypedExpr {
            kind: TypedExprKind::Unit,
            ty: Type::Tuple(vec![Type::I64, Type::I64]),
            span,
        };
        let instance = BuiltinInstance {
            builtin: Builtin::Utf8StringValidateDetail,
            types: Vec::new(),
        };
        let result = run
            .eval_vec_or_text_builtin(
                &instance,
                vec![
                    EvalValue::leaf(TypedExprKind::Int(0), &i64_tpl),
                    EvalValue::leaf(TypedExprKind::Int(2), &i64_tpl),
                    bytes,
                ],
                &template,
            )
            .unwrap();
        let TypedExprKind::Tuple(elements) = &result.as_expr().unwrap().kind else {
            panic!("expected tuple result");
        };
        assert_eq!(elements.len(), 2);
        assert!(matches!(elements[0].kind, TypedExprKind::Int(0)));
        assert!(matches!(
            elements[1].kind,
            TypedExprKind::Int(raw) if raw == u64::MAX as u128
        ));
    }
}
