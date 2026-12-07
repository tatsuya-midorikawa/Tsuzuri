//! The flow-sensitive index proofs (PR10). One walk over the body, in the order that the emitter
//! evaluates it, carries what the enclosing `if` conditions, the earlier `assert`s of each block,
//! the `let` values and the loop counters prove, and records each index expression that it finds
//! in range in `RangeFacts::proven`. The walk runs in every mode, with a step budget of its own,
//! so that the checks that the emitter removes do not depend on the overflow flags (PR02), and so
//! that the effect summary (`@no_trap`) and the knowledge graph read the same verdicts.
//!
//! An index `e` of an array `a` whose length cannot change in the function is proved when
//! - the interval of `e` lies in `[0, n - 1]`, where `n` is a length that `a` has at least: its
//!   literal length, or `len(a) >= n` from a condition or an `assert` (`h & 0xFFFF`, `b as i64`
//!   of a byte, `(h & 0x7FFF) <<< 1`), or
//! - `e` is bounded by an immutable local `m` that a guard proves `0 <= m < len(a)`: `m` itself, a
//!   `let` copy of it, a cast of it to 64 bits or more, or `x & e'` with `e'` bounded so (a mask
//!   with the sign bit clear keeps any `x` in `[0, e']`).
//!
//! The vector of `L` lanes that `Simd.load s e` reads (or `Simd.store s e v` writes) is in range
//! (F19) when the interval of `e` lies in `[0, n - L]` for a length `n` that `s` has at least, or
//! when `e` is `b` or `b + c` and a window of a condition proves `0 <= b` and `b + k <= len(s)`
//! with `c + L <= k`. The base `b` is an immutable local, or a counter (`RangeFacts::counters`)
//! whose window lasts until its next assignment or the start of a loop; each `b = b + c` must run
//! inside a window of `b` with `k >= c`, or no proof keeps that counter.

use super::*;

/// The nesting of casts, masks and `let` copies that one bound follows.
const MAX_DEPTH: u32 = 32;

enum Step<'a> {
    Visit(&'a TypedExpr),
    /// The `then` branch of this condition begins.
    Enter(&'a TypedExpr),
    /// The innermost `then` branch ends.
    Leave,
    /// A block begins: what its `assert`s prove lasts until its `Close`.
    Open,
    /// The value of this binding has been computed.
    Bind(&'a Local, &'a TypedExpr),
    Close,
    /// The body of this `for` range loop begins.
    Counter(&'a TypedExpr),
    /// A loop begins: what changes in its body may have changed before the code that it repeats,
    /// so the windows of counters end (F19).
    Loop,
    /// The counter has been assigned `counter + c` (F19).
    Assigned(usize, u64),
}

/// How many guards, length bounds and narrowings were there when a block began.
struct Mark {
    guards: usize,
    lengths: usize,
    narrowed: usize,
    windows: usize,
}

struct Walk<'a, 'f> {
    module: &'a CheckedModule,
    facts: &'f mut RangeFacts,
    /// Immutable integer local -> the value that it was bound to.
    definitions: BTreeMap<usize, &'a TypedExpr>,
    entered: Vec<Entered>,
    marks: Vec<Mark>,
    /// The offsets of the `Simd.load`/`Simd.store` calls proved in range, with the counter that
    /// the proof assumes (F19).
    accesses: Vec<(usize, Option<usize>)>,
    /// The counters assigned outside a window that bounds the step.
    broken: BTreeSet<usize>,
}

/// Fills `facts.proven` from the walk of `body`; the facts are as before it otherwise.
pub(super) fn prove(module: &CheckedModule, body: &TypedExpr, facts: &mut RangeFacts) {
    let steps = std::mem::replace(&mut facts.steps, intervals::STEP_BUDGET);
    let mut walk = Walk {
        module,
        facts,
        definitions: BTreeMap::new(),
        entered: Vec::new(),
        marks: Vec::new(),
        accesses: Vec::new(),
        broken: BTreeSet::new(),
    };
    walk.run(body);
    let Walk {
        accesses, broken, ..
    } = walk;
    facts.proven.extend(
        accesses
            .into_iter()
            .filter(|(_, counter)| counter.is_none_or(|counter| !broken.contains(&counter)))
            .map(|(offset, _)| offset),
    );
    facts.windows.clear();
    facts.values.clear();
    facts.undo.clear();
    facts.steps = steps;
}

impl<'a> Walk<'a, '_> {
    fn run(&mut self, body: &'a TypedExpr) {
        let mut stack = vec![Step::Visit(body)];
        while let Some(step) = stack.pop() {
            match step {
                Step::Visit(expression) => self.visit(expression, &mut stack),
                Step::Enter(condition) => {
                    let entered = self.facts.enter_condition(self.module, condition);
                    self.entered.push(entered);
                }
                Step::Leave => {
                    let entered = self.entered.pop().expect("a condition was entered");
                    self.facts.leave_condition(entered);
                }
                Step::Open => self.marks.push(Mark {
                    guards: self.facts.guards.len(),
                    lengths: self.facts.min_lengths.len(),
                    narrowed: self.facts.undo.len(),
                    windows: self.facts.windows.len(),
                }),
                Step::Bind(local, value) => self.bind(local, value),
                Step::Close => {
                    let mark = self.marks.pop().expect("a block was opened");
                    self.facts.guards.truncate(mark.guards);
                    self.facts.min_lengths.truncate(mark.lengths);
                    self.facts.windows.truncate(mark.windows);
                    self.facts.restore(mark.narrowed);
                }
                Step::Loop => {
                    for window in &mut self.facts.windows {
                        if self.facts.counters.contains(&window.base) {
                            window.live = false;
                        }
                    }
                }
                Step::Assigned(counter, step) => {
                    let bounded = self.facts.windows.iter().any(|window| {
                        window.live && window.base == counter && window.slack >= step
                    });
                    if !bounded {
                        self.broken.insert(counter);
                    }
                    for window in &mut self.facts.windows {
                        if window.base == counter {
                            window.live = false;
                        }
                    }
                }
                Step::Counter(expression) => {
                    if let TypedExprKind::ForRange {
                        local,
                        start,
                        step,
                        finish,
                        descending,
                        ..
                    } = &expression.kind
                    {
                        self.facts.enter_counter(
                            self.module,
                            local,
                            start,
                            step,
                            finish,
                            *descending,
                        );
                    }
                }
            }
        }
    }

    fn visit(&mut self, expression: &'a TypedExpr, stack: &mut Vec<Step<'a>>) {
        match &expression.kind {
            TypedExprKind::Index(array, index) => {
                if self.proves(array, index) {
                    self.facts.proven.insert(address(index));
                }
                stack.push(Step::Visit(index));
                stack.push(Step::Visit(array));
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                stack.push(Step::Visit(else_branch));
                stack.push(Step::Leave);
                stack.push(Step::Visit(then_branch));
                stack.push(Step::Enter(condition));
                stack.push(Step::Visit(condition));
            }
            TypedExprKind::Block { bindings, result } => {
                stack.push(Step::Close);
                stack.push(Step::Visit(result));
                for (local, value) in bindings.iter().rev() {
                    stack.push(Step::Bind(local, value));
                    stack.push(Step::Visit(value));
                }
                stack.push(Step::Open);
            }
            TypedExprKind::ForRange {
                start,
                step,
                finish,
                body,
                ..
            } => {
                stack.push(Step::Visit(body));
                stack.push(Step::Counter(expression));
                stack.push(Step::Loop);
                stack.push(Step::Visit(finish));
                stack.push(Step::Visit(step));
                stack.push(Step::Visit(start));
            }
            // The body runs where the condition held, which it evaluates again before each turn
            // (F19).
            TypedExprKind::While { condition, body } => {
                stack.push(Step::Leave);
                stack.push(Step::Visit(body));
                stack.push(Step::Enter(condition));
                stack.push(Step::Visit(condition));
                stack.push(Step::Loop);
            }
            TypedExprKind::ForEach { source, body, .. } => {
                stack.push(Step::Visit(body));
                stack.push(Step::Loop);
                stack.push(Step::Visit(source));
            }
            TypedExprKind::Assign(target, value) => {
                if let TypedExprKind::Local(id) = target.kind
                    && self.facts.counters.contains(&id)
                    && let Some(step) = increment(id, value)
                {
                    stack.push(Step::Assigned(id, step));
                }
                stack.push(Step::Visit(value));
                stack.push(Step::Visit(target));
            }
            TypedExprKind::Call(callee, arguments) => {
                if let Some((_, vector)) = simd_access(self.module, callee, arguments.len())
                    && let Some(counter) = self.simd_proof(&arguments[0], &arguments[1], vector)
                {
                    self.accesses.push((address(&arguments[1]), counter));
                }
                stack.extend(expression.children().into_iter().rev().map(Step::Visit));
            }
            // A lambda's body is a function of its own, with facts of its own.
            TypedExprKind::Lambda { .. } => {}
            _ => stack.extend(expression.children().into_iter().rev().map(Step::Visit)),
        }
    }

    /// Whether the vector at `offset` of the slice `array` lies in it, and the counter that the
    /// proof assumes (F19); `None` when it is not proved.
    fn simd_proof(
        &mut self,
        array: &TypedExpr,
        offset: &TypedExpr,
        vector: crate::simd::SimdType,
    ) -> Option<Option<usize>> {
        let target = self.facts.view_target(array)?;
        let lanes = u64::from(vector.lanes());
        let length = self.facts.min_length(&target);
        if length >= lanes
            && self
                .facts
                .interval(self.module, offset)
                .is_some_and(|values| values.low >= 0 && values.high <= i128::from(length - lanes))
        {
            return Some(None);
        }
        let (base, start) = match &offset.kind {
            TypedExprKind::Local(id) if offset.ty == Type::I64 => (*id, 0),
            _ => {
                let TypedExprKind::Binary(BinaryOp::Add, first, second) = &offset.kind else {
                    return None;
                };
                match (&first.kind, &second.kind) {
                    (TypedExprKind::Local(id), _) => (*id, offset_literal(second)?),
                    (_, TypedExprKind::Local(id)) => (*id, offset_literal(first)?),
                    _ => return None,
                }
            }
        };
        let needed = start.checked_add(lanes)?;
        self.facts
            .windows
            .iter()
            .any(|window| {
                window.live
                    && window.base == base
                    && window.array == target
                    && window.slack >= needed
            })
            .then(|| self.facts.counters.contains(&base).then_some(base))
    }

    fn bind(&mut self, local: &'a Local, value: &'a TypedExpr) {
        self.facts.bind(self.module, local, value);
        if self.facts.fixed.contains(&local.id) && matches!(local.ty, Type::Integer(..)) {
            self.definitions.insert(local.id, value);
        }
        // The rest of the block runs only where the condition held; `Close` ends its facts.
        if let Some(condition) = asserted(self.module, value) {
            self.facts.enter_condition(self.module, condition);
        }
    }

    fn proves(&mut self, array: &TypedExpr, index: &TypedExpr) -> bool {
        if self.facts.local_proof(array, index) {
            return true;
        }
        let Some(target) = self.facts.array_target(array) else {
            return false;
        };
        if self.masked(index, &target, 0) {
            return true;
        }
        let length = self.facts.min_length(&target);
        length > 0
            && self
                .facts
                .interval(self.module, index)
                .is_some_and(|values| values.low >= 0 && values.high < i128::from(length))
    }

    /// Whether `0 <= expression < len(array)` follows from a guard of an immutable local that
    /// bounds `expression` (see the module comment).
    fn masked(&self, expression: &TypedExpr, array: &Target, depth: u32) -> bool {
        if depth == MAX_DEPTH {
            return false;
        }
        match &expression.kind {
            TypedExprKind::Local(id) => {
                (expression.ty == Type::I64 && self.facts.guarded(*id, array))
                    || self
                        .definitions
                        .get(id)
                        .is_some_and(|value| self.masked(value, array, depth + 1))
            }
            // A value in `[0, len(array))` is below 2^63, which every integer type of 64 bits or
            // more holds as it is.
            TypedExprKind::Cast(operand) => {
                matches!(expression.ty, Type::Integer(bits, _) if bits >= 64)
                    && matches!(operand.ty, Type::Integer(..))
                    && self.masked(operand, array, depth + 1)
            }
            TypedExprKind::Binary(BinaryOp::BitAnd, left, right)
                if matches!(expression.ty, Type::Integer(..)) =>
            {
                self.masked(left, array, depth + 1) || self.masked(right, array, depth + 1)
            }
            _ => false,
        }
    }
}

/// The condition of a binding `assert condition` or of a `@requires` check, which traps unless
/// the condition holds: the rest of the block runs only where it does.
fn asserted<'a>(module: &CheckedModule, value: &'a TypedExpr) -> Option<&'a TypedExpr> {
    let (callee, condition) = match &value.kind {
        TypedExprKind::Call(callee, arguments) if arguments.len() == 1 => {
            (callee.as_ref(), &arguments[0])
        }
        TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => {
            (callee.as_ref(), argument.as_ref())
        }
        _ => return None,
    };
    matches!(
        crate::kg::sites::called_builtin(module, callee),
        Some(Builtin::Assert | Builtin::ContractRequires)
    )
    .then_some(condition)
}
