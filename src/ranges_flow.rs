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
//! with `c + L <= k`. The same proofs hold for the `W` bytes of a `Bytes` word access at `e`
//! (PR15), and the windows also prove the index `b + c` of an array (`W = 1`) and the slice
//! `b + c1 .. b + c2` (`c1 <= c2 <= k`). The base `b` is a tracked local (`RangeFacts::tracked`):
//! a window of an immutable local lasts as long as its condition, and a window of any other lasts
//! until the next assignment of `b` or the start of a loop; `b = b + c` keeps it with the slack
//! `k - c` when `c <= k` (PR15). A counter (`RangeFacts::counters`) needs no `b >= 0` of its own,
//! but a proof that relies on that (`Window::counted`) holds only if each `b = b + c` runs inside a
//! window of `b` with `k >= c`. The walk sees the value of an assignment before its place, as the
//! emitter computes them.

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
    /// so the windows of the locals that can change end (F19, PR15).
    Loop,
    /// The tracked local has been assigned, `local + c` for `Some(c)` (F19, PR15).
    Assigned(usize, Option<u64>),
    /// The alternatives of an `if` or a `match` begin (PR15): each starts from the windows here,
    /// and the code after them keeps what all of them leave.
    Fork,
    /// The guard of a `match` arm has been computed: the next arm starts from the windows here.
    Guarded,
    /// One alternative ends and the next one begins.
    Next,
    /// The last alternative ends.
    Join,
}

/// Whether each window is live and its slack.
type WindowState = Vec<(bool, u64)>;

/// The windows where the alternatives of an `if` or a `match` begin, and what the alternatives
/// walked so far leave of them: live where all are, with the least slack (PR15).
struct Fork {
    start: WindowState,
    merged: Option<WindowState>,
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
    /// The expressions that a window proves in range, with the counter that the proof assumes: the
    /// offsets of `Simd.load`/`Simd.store` calls (F19), and the indexes, the positions of `Bytes`
    /// word accesses and the slices (PR15).
    accesses: Vec<(usize, Option<usize>)>,
    /// The counters assigned outside a window that bounds the step.
    broken: BTreeSet<usize>,
    forks: Vec<Fork>,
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
        forks: Vec::new(),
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
                        if !self.facts.fixed.contains(&window.base) {
                            window.live = false;
                        }
                    }
                }
                Step::Assigned(local, step) => {
                    if self.facts.counters.contains(&local) {
                        let bounded = step.is_some_and(|step| {
                            self.facts.windows.iter().any(|window| {
                                window.live && window.base == local && window.slack >= step
                            })
                        });
                        if !bounded {
                            self.broken.insert(local);
                        }
                    }
                    // `0 <= b` and `b + k <= len` before `b = b + c` give `0 <= b` and
                    // `b + (k - c) <= len` after it, without a wrap (PR15).
                    for window in &mut self.facts.windows {
                        if window.base == local {
                            match step {
                                Some(step) if window.live && window.slack >= step => {
                                    window.slack -= step;
                                }
                                _ => window.live = false,
                            }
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
                Step::Fork => {
                    let start = self.state();
                    self.forks.push(Fork {
                        start,
                        merged: None,
                    });
                }
                Step::Guarded => {
                    let state = self.state();
                    self.forks.last_mut().expect("a match began").start = state;
                }
                Step::Next => {
                    let state = self.state();
                    let fork = self.forks.last_mut().expect("alternatives began");
                    fork.merged = Some(meet(fork.merged.take(), state));
                    let start = fork.start.clone();
                    self.restore(&start);
                }
                Step::Join => {
                    let fork = self.forks.pop().expect("alternatives began");
                    let state = meet(fork.merged, self.state());
                    self.restore(&state);
                }
            }
        }
    }

    /// The windows as they are here. The windows that an alternative opens are closed again when
    /// it ends, so the state of a fork covers the windows below it.
    fn state(&self) -> WindowState {
        self.facts
            .windows
            .iter()
            .map(|window| (window.live, window.slack))
            .collect()
    }

    fn restore(&mut self, state: &WindowState) {
        for (window, &(live, slack)) in self.facts.windows.iter_mut().zip(state) {
            window.live = live;
            window.slack = slack;
        }
    }

    fn visit(&mut self, expression: &'a TypedExpr, stack: &mut Vec<Step<'a>>) {
        match &expression.kind {
            TypedExprKind::Index(array, index) => {
                if self.proves(array, index) {
                    self.facts.proven.insert(address(index));
                } else if let Some(target) = self.facts.array_target(array)
                    && let Some((base, start)) = based(index)
                    && let Some(counter) = self.window(&target, base, start.checked_add(1))
                {
                    self.accesses.push((address(index), counter));
                }
                stack.push(Step::Visit(index));
                stack.push(Step::Visit(array));
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                stack.push(Step::Join);
                stack.push(Step::Visit(else_branch));
                stack.push(Step::Next);
                stack.push(Step::Leave);
                stack.push(Step::Visit(then_branch));
                stack.push(Step::Enter(condition));
                stack.push(Step::Fork);
                stack.push(Step::Visit(condition));
            }
            // An arm begins where the tests and guards of the arms before it left the windows; its
            // body does not reach the next arm (PR15).
            TypedExprKind::Match { value, arms, .. } => {
                stack.push(Step::Join);
                for (index, arm) in arms.iter().enumerate().rev() {
                    if index + 1 < arms.len() {
                        stack.push(Step::Next);
                    }
                    stack.push(Step::Visit(&arm.body));
                    stack.push(Step::Guarded);
                    if let Some(guard) = &arm.guard {
                        stack.push(Step::Visit(guard));
                    }
                    for alternative in arm.alternatives.iter().rev() {
                        for (_, value) in alternative.bindings.iter().rev() {
                            stack.push(Step::Visit(value));
                        }
                        for step in alternative.steps.iter().rev() {
                            stack.push(Step::Visit(step.expression()));
                        }
                    }
                }
                stack.push(Step::Fork);
                stack.push(Step::Visit(value));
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
            // The emitter computes the value before the place, whose index can read the local
            // that the value assigns (PR15).
            TypedExprKind::Assign(target, value) => {
                if let TypedExprKind::Local(id) = target.kind
                    && self.facts.tracked.contains(&id)
                {
                    stack.push(Step::Assigned(id, increment(id, value)));
                }
                stack.push(Step::Visit(target));
                stack.push(Step::Visit(value));
            }
            TypedExprKind::Call(callee, arguments) => {
                if let Some((_, vector)) = simd_access(self.module, callee, arguments.len())
                    && let Some(counter) =
                        self.access_proof(&arguments[0], &arguments[1], u64::from(vector.lanes()))
                {
                    self.accesses.push((address(&arguments[1]), counter));
                } else if let Some((_, width)) = bytes_access(self.module, callee, arguments.len())
                    && let Some(counter) =
                        self.access_proof(&arguments[arguments.len() - 1], &arguments[0], width)
                {
                    self.accesses.push((address(&arguments[0]), counter));
                }
                stack.extend(expression.children().into_iter().rev().map(Step::Visit));
            }
            TypedExprKind::Slice {
                value,
                start: Some(start),
                end: Some(end),
            } => {
                if let Some(counter) = self.slice_proof(value, start, end) {
                    self.accesses.push((address(expression), counter));
                }
                stack.extend(expression.children().into_iter().rev().map(Step::Visit));
            }
            // A lambda's body is a function of its own, with facts of its own.
            TypedExprKind::Lambda { .. } => {}
            _ => stack.extend(expression.children().into_iter().rev().map(Step::Visit)),
        }
    }

    /// Whether the `width` elements at `offset` of the slice `array` lie in it (the vector of a
    /// `Simd.load`/`Simd.store`, F19, or the word of a `Bytes` access, PR15), and the counter that
    /// the proof assumes; `None` when it is not proved.
    fn access_proof(
        &mut self,
        array: &TypedExpr,
        offset: &TypedExpr,
        width: u64,
    ) -> Option<Option<usize>> {
        let target = self.facts.view_target(array)?;
        let length = self.facts.min_length(&target);
        if length >= width
            && self
                .facts
                .interval(self.module, offset)
                .is_some_and(|values| values.low >= 0 && values.high <= i128::from(length - width))
        {
            return Some(None);
        }
        let (base, start) = based(offset)?;
        self.window(&target, base, start.checked_add(width))
    }

    /// Whether `ref value[start .. end]` lies in its array, with the bounds as the typed IR holds
    /// them (an inclusive end `e` is `e + 1`): `b + c1` and `b + c2` with `c1 <= c2` and a window
    /// of `b` with `k >= c2` (PR15); the counter that the proof assumes.
    fn slice_proof(
        &self,
        value: &TypedExpr,
        start: &TypedExpr,
        end: &TypedExpr,
    ) -> Option<Option<usize>> {
        let target = self.facts.array_target(value)?;
        let (base, first) = based(start)?;
        let (other, last) = based(end)?;
        if other != base || first > last {
            return None;
        }
        self.window(&target, base, Some(last))
    }

    /// `Some(counter)` when a live window of `base` on `array` has a slack of `needed` or more,
    /// with the counter that the proof assumes when every such window needs it (F19, PR15).
    fn window(&self, array: &Target, base: usize, needed: Option<u64>) -> Option<Option<usize>> {
        let needed = needed?;
        let mut proof = None;
        for window in &self.facts.windows {
            if window.live
                && window.base == base
                && window.array == *array
                && window.slack >= needed
            {
                if !window.counted {
                    return Some(None);
                }
                proof = Some(Some(base));
            }
        }
        proof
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

/// What two alternatives leave of the windows: live where both are, with the smaller slack.
fn meet(merged: Option<WindowState>, state: WindowState) -> WindowState {
    let Some(merged) = merged else {
        return state;
    };
    merged
        .into_iter()
        .zip(state)
        .map(|((live, slack), (other_live, other_slack))| {
            (live && other_live, slack.min(other_slack))
        })
        .collect()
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
