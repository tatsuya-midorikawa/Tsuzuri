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
//!   of a byte, `(h & 0x7FFF) <<< 1`),
//! - `e` is bounded by an immutable local `m` that a guard proves `0 <= m < len(a)`: `m` itself, a
//!   `let` copy of it, a cast of it to 64 bits or more, or `x & e'` with `e'` bounded so (a mask
//!   with the sign bit clear keeps any `x` in `[0, e']`),
//! - `e` is the counter of a general `ForRange` (`start ..< finish` with `0 <= start` and
//!   `finish <= len(a)`, or `start ..= finish` with `0 <= start` and `finish < len(a)`, including
//!   transitive bounds and `min` clamps `if x < n then x else n`, PR33), or
//! - `e` is a monotone shrinking expression (`x >>> k`, `(x - c) >>> k` under `x >= c`, `x / d`
//!   for `d >= 1`, `x & y`, `x - c` under `x >= c`) or a mutable tracked local whose initial value
//!   and every assignment in scope inductively preserve `0 <= m < len(a)` (PR33).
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
use crate::syntax::UnaryOp;

/// The nesting of casts, masks, shrinking operations and `let` copies that one bound follows.
const MAX_DEPTH: u32 = 32;
/// Maximum fixed-point passes for inductive mutable-local refutations (PR33).
const MAX_INDUCTIVE_PASSES: usize = 16;

enum Step<'a> {
    Visit(&'a TypedExpr),
    /// Check an array index after both the array and index expressions have been visited (PR33).
    CheckIndex(&'a TypedExpr, &'a TypedExpr),
    /// Check a `Vec.at index vec` call after both arguments have been visited (PR24).
    CheckVecAt(&'a TypedExpr, &'a TypedExpr),
    /// The `then` branch of this condition begins.
    Enter(&'a TypedExpr),
    /// The `else` branch of this condition begins (PR24).
    EnterElse(&'a TypedExpr),
    /// The innermost `then` or `else` branch ends.
    Leave,
    /// A block begins: what its `assert`s prove lasts until its `Close`.
    Open,
    /// The value of this binding has been computed.
    Bind(&'a Local, &'a TypedExpr),
    Close,
    /// The body of this `for` range loop begins.
    Counter(&'a TypedExpr),
    /// A loop begins: what changes in its body may have changed before the code that it repeats,
    /// so the windows and floors of the locals that can change end (F19, PR15, PR33).
    Loop,
    /// The tracked local has been assigned `value`, which is `local + c` for `Some(c)` (F19,
    /// PR15, PR33).
    Assigned(usize, Option<u64>, &'a TypedExpr),
    /// The alternatives of an `if` or a `match` begin (PR15): each starts from the state here,
    /// and the code after them keeps what all of them leave.
    Fork,
    /// The guard of a `match` arm has been computed: the next arm starts from the state here.
    Guarded,
    /// One alternative ends and the next one begins.
    Next,
    /// The last alternative ends.
    Join,
}

/// Live state of windows and floors across branch forks (PR15, PR33).
#[derive(Clone)]
struct FlowState {
    windows: Vec<(bool, u64)>,
    floors: Vec<bool>,
}

/// The state where the alternatives of an `if` or a `match` begin, and what the alternatives
/// walked so far leave of them: live where all are, with the least slack (PR15, PR33).
struct Fork {
    start: FlowState,
    merged: Option<FlowState>,
}

/// How many scoped facts were present when a block or `ForRange` began.
struct Mark {
    guards: usize,
    lengths: usize,
    narrowed: usize,
    windows: usize,
    upper_bounds: usize,
    floors: usize,
    bounded: usize,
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
    /// `(local, array)` inductive candidates refuted by an unproven assignment (PR33).
    refuted: &'f mut BTreeSet<(usize, Target)>,
    /// Whether inductive mutable-local bounds may be entered during this pass (PR33).
    allow_inductive: bool,
    /// Whether any inductive mutable-local bound was entered during this pass (PR33).
    used_inductive: bool,
}

/// Fills `facts.proven` from the walk of `body`; the facts are as before it otherwise.
pub(super) fn prove(module: &CheckedModule, body: &TypedExpr, facts: &mut RangeFacts) {
    let steps = std::mem::replace(&mut facts.steps, intervals::STEP_BUDGET);
    facts.in_flow = true;
    let mut refuted: BTreeSet<(usize, Target)> = BTreeSet::new();
    let mut allow_inductive = true;
    for pass in 0..=MAX_INDUCTIVE_PASSES {
        facts.proven.clear();
        facts.windows.clear();
        facts.values.clear();
        facts.undo.clear();
        facts.upper_bounds.clear();
        facts.floors.clear();
        facts.bounded.clear();
        facts.guards.clear();
        facts.min_lengths.clear();
        facts.steps = intervals::STEP_BUDGET;

        let before = refuted.len();
        let mut walk = Walk {
            module,
            facts,
            definitions: BTreeMap::new(),
            entered: Vec::new(),
            marks: Vec::new(),
            accesses: Vec::new(),
            broken: BTreeSet::new(),
            forks: Vec::new(),
            refuted: &mut refuted,
            allow_inductive,
            used_inductive: false,
        };
        walk.run(body);
        let Walk {
            accesses,
            broken,
            used_inductive,
            ..
        } = walk;
        let converged = !used_inductive || refuted.len() == before;
        if converged {
            facts.proven.extend(
                accesses
                    .into_iter()
                    .filter(|(_, counter)| counter.is_none_or(|counter| !broken.contains(&counter)))
                    .map(|(offset, _)| offset),
            );
            break;
        }
        if pass + 1 == MAX_INDUCTIVE_PASSES {
            // Conservative fallback if refutation chains exceed the pass cap.
            allow_inductive = false;
        }
    }
    facts.windows.clear();
    facts.values.clear();
    facts.undo.clear();
    facts.upper_bounds.clear();
    facts.floors.clear();
    facts.bounded.clear();
    facts.guards.clear();
    facts.min_lengths.clear();
    facts.in_flow = false;
    facts.steps = steps;
}

impl<'a> Walk<'a, '_> {
    fn run(&mut self, body: &'a TypedExpr) {
        let mut stack = vec![Step::Visit(body)];
        while let Some(step) = stack.pop() {
            match step {
                Step::Visit(expression) => self.visit(expression, &mut stack),
                Step::CheckIndex(array, index) => {
                    if self.proves(array, index) {
                        self.facts.proven.insert(address(index));
                    } else if let Some(target) = self.facts.array_target(array)
                        && let Some((base, start)) = based(index)
                        && let Some(counter) = self.window(&target, base, start.checked_add(1))
                    {
                        self.accesses.push((address(index), counter));
                    }
                }
                Step::CheckVecAt(vec_arg, index) => {
                    if let Some(target) = self.facts.vec_ref_target(vec_arg) {
                        if self.proves_target(&target, index) {
                            self.facts.proven.insert(address(index));
                        } else if let Some((base, start)) = based(index)
                            && let Some(counter) = self.window(&target, base, start.checked_add(1))
                        {
                            self.accesses.push((address(index), counter));
                        }
                    }
                }
                Step::Enter(condition) => {
                    let entered = self.enter_condition_facts(condition, true);
                    self.entered.push(entered);
                }
                Step::EnterElse(condition) => {
                    let entered = self.enter_condition_facts(condition, false);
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
                    upper_bounds: self.facts.upper_bounds.len(),
                    floors: self.facts.floors.len(),
                    bounded: self.facts.bounded.len(),
                }),
                Step::Bind(local, value) => self.bind(local, value),
                Step::Close => {
                    let mark = self.marks.pop().expect("a block was opened");
                    self.facts.guards.truncate(mark.guards);
                    self.facts.min_lengths.truncate(mark.lengths);
                    self.facts.windows.truncate(mark.windows);
                    self.facts.upper_bounds.truncate(mark.upper_bounds);
                    self.facts.floors.truncate(mark.floors);
                    self.facts.bounded.truncate(mark.bounded);
                    self.facts.restore(mark.narrowed);
                }
                Step::Loop => {
                    for window in &mut self.facts.windows {
                        if !self.facts.fixed.contains(&window.base) {
                            window.live = false;
                        }
                    }
                    for floor in &mut self.facts.floors {
                        if !self.facts.fixed.contains(&floor.base) {
                            floor.live = false;
                        }
                    }
                }
                Step::Assigned(local, step, value) => {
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
                    // PR33: check that the RHS preserves every active inductive bound on `local`
                    // before killing `local`'s floors (the RHS ran before the write).
                    let active: Vec<Target> = self
                        .facts
                        .bounded
                        .iter()
                        .filter(|(id, _)| *id == local)
                        .map(|(_, array)| array.clone())
                        .collect();
                    for array in active {
                        if !self.expr_in_bounds(value, &array, 0) {
                            self.refuted.insert((local, array));
                        }
                    }
                    for floor in &mut self.facts.floors {
                        if floor.base == local {
                            floor.live = false;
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
                Step::Counter(expression) => self.enter_for_range(expression),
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

    /// The windows and floors as they are here. Entries opened inside an alternative are truncated
    /// when it ends, so the state of a fork covers the entries below it.
    fn state(&self) -> FlowState {
        FlowState {
            windows: self
                .facts
                .windows
                .iter()
                .map(|window| (window.live, window.slack))
                .collect(),
            floors: self.facts.floors.iter().map(|floor| floor.live).collect(),
        }
    }

    fn restore(&mut self, state: &FlowState) {
        for (window, &(live, slack)) in self.facts.windows.iter_mut().zip(&state.windows) {
            window.live = live;
            window.slack = slack;
        }
        for (floor, &live) in self.facts.floors.iter_mut().zip(&state.floors) {
            floor.live = live;
        }
    }

    /// Enters `condition` (`positive == true`) or its negation (`positive == false`), and, when
    /// inductive proofs are enabled, activates `bounded` scopes for mutable tracked locals proven
    /// `0 <= m < len(arr)` by the entered condition (PR24, PR33).
    fn enter_condition_facts(&mut self, condition: &TypedExpr, positive: bool) -> Entered {
        let mut entered = if positive {
            self.facts.enter_condition(self.module, condition)
        } else {
            self.facts.enter_else_condition(self.module, condition)
        };
        if !self.allow_inductive {
            return entered;
        }
        let comparisons = extract_condition_comparisons(condition, positive);
        if comparisons.is_empty() {
            return entered;
        }
        let assigned = assigned_locals(condition);
        for (operator, left, right) in comparisons {
            let pairs: [Option<(&TypedExpr, &TypedExpr, bool)>; 2] = match operator {
                BinaryOp::Less => [Some((left, right, true)), None],
                BinaryOp::LessEqual => [Some((left, right, false)), None],
                BinaryOp::Greater => [Some((right, left, true)), None],
                BinaryOp::GreaterEqual => [Some((right, left, false)), None],
                BinaryOp::Equal => [Some((left, right, false)), Some((right, left, false))],
                _ => [None, None],
            };
            for (small, large, strict) in pairs.into_iter().flatten() {
                let Some(m) = index_local(small) else {
                    continue;
                };
                if !self.facts.tracked.contains(&m)
                    || self.facts.fixed.contains(&m)
                    || assigned.contains(&m)
                    || !self.facts.non_negative_local(m)
                {
                    continue;
                }
                for array in self.arrays_bounding_expr(large, !strict, 0) {
                    if !self.refuted.contains(&(m, array.clone()))
                        && !self.facts.bounded_mut(m, &array)
                    {
                        self.facts.bounded.push((m, array));
                        entered.bounded += 1;
                        self.used_inductive = true;
                    }
                }
            }
        }
        entered
    }

    /// Enters interval and general range bounds for a `ForRange` loop counter (PR33).
    fn enter_for_range(&mut self, expression: &TypedExpr) {
        let TypedExprKind::ForRange {
            local,
            start,
            step,
            finish,
            descending,
            exclusive,
            start_open,
            ..
        } = &expression.kind
        else {
            return;
        };
        self.facts
            .enter_counter(self.module, local, start, step, finish, *descending);
        if local.ty != Type::I64 || !self.facts.fixed.contains(&local.id) {
            return;
        }
        let ascending_positive = !*descending && offset_literal(step).is_some_and(|s| s >= 1);
        if *exclusive
            && ascending_positive
            && let Some(last_iv) = self.facts.interval(self.module, finish)
            && let Some(current) = self.facts.values.get(&local.id).copied()
        {
            let high = current.high.min(last_iv.high - 1);
            if current.low <= high && high < current.high {
                self.facts.undo.push((local.id, Some(current)));
                self.facts
                    .values
                    .insert(local.id, Interval::new(current.low, high));
            }
        }
        if ascending_positive {
            let min_start = if *start_open { -1 } else { 0 };
            if self.expr_ge(start, min_start) {
                for array in self.arrays_bounding_expr(finish, !*exclusive, 0) {
                    self.facts.guards.push((local.id, array.clone()));
                    self.facts.upper_bounds.push(UpperBound {
                        local: local.id,
                        target: BoundTarget::Length(array),
                        scale: 1,
                        extra: 1,
                    });
                }
            }
        } else {
            let descending_one = (*descending && matches!(step.kind, TypedExprKind::Int(1)))
                || (!*descending && matches!(step.kind, TypedExprKind::Int(MINUS_ONE)));
            if descending_one && !*start_open {
                let min_finish = if *exclusive { -1 } else { 0 };
                if self.expr_ge(finish, min_finish) {
                    for array in self.arrays_bounding_expr(start, true, 0) {
                        self.facts.guards.push((local.id, array.clone()));
                        self.facts.upper_bounds.push(UpperBound {
                            local: local.id,
                            target: BoundTarget::Length(array),
                            scale: 1,
                            extra: 1,
                        });
                    }
                }
            }
        }
    }

    fn visit(&mut self, expression: &'a TypedExpr, stack: &mut Vec<Step<'a>>) {
        match &expression.kind {
            TypedExprKind::Index(array, index) => {
                stack.push(Step::CheckIndex(array, index));
                stack.push(Step::Visit(index));
                stack.push(Step::Visit(array));
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                stack.push(Step::Join);
                stack.push(Step::Leave);
                stack.push(Step::Visit(else_branch));
                stack.push(Step::EnterElse(condition));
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
                stack.push(Step::Close);
                stack.push(Step::Visit(body));
                stack.push(Step::Loop);
                stack.push(Step::Counter(expression));
                stack.push(Step::Open);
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
                    stack.push(Step::Assigned(id, increment(id, value), value));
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
                } else if vec_at_access(self.module, callee, arguments.len()).is_some() {
                    stack.push(Step::CheckVecAt(&arguments[1], &arguments[0]));
                }
                stack.extend(expression.children().into_iter().rev().map(Step::Visit));
            }
            TypedExprKind::Slice { value, start, end } if start.is_some() || end.is_some() => {
                if let Some(counter) = self.slice_proof(value, start.as_deref(), end.as_deref()) {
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

    /// Whether `bound` is provably in `0..=len(array)` (not a `FromEnd` bound), and the counter
    /// that the proof assumes; `None` when it is not proved.
    fn bound_in_range(&self, array: &Target, bound: &TypedExpr) -> Option<Option<usize>> {
        if let Some(value) = offset_literal(bound) {
            return (value <= self.facts.min_length(array)).then_some(None);
        }
        if length_root(self.module, bound).as_ref() == Some(array) {
            return Some(None);
        }
        let (base, offset) = based(bound)?;
        if offset <= 1
            && (self.facts.below_length.get(&base) == Some(array)
                || self.facts.guarded(base, array))
        {
            return Some(None);
        }
        self.window(array, base, Some(offset))
    }

    /// Whether `ref value[start .. end]` lies in its array, with the bounds as the typed IR holds
    /// them (an inclusive end `e` is `e + 1`): `b + c1` and `b + c2` with `c1 <= c2` and a window
    /// of `b` with `k >= c2` (PR15), a prefix `[0 .. end]` / `[.. end]` with `0 <= end <= len`,
    /// or a suffix `[start ..]` / `[start .. len]` with `0 <= start <= len`; the counter that the
    /// proof assumes.
    fn slice_proof(
        &self,
        value: &TypedExpr,
        start: Option<&TypedExpr>,
        end: Option<&TypedExpr>,
    ) -> Option<Option<usize>> {
        let target = self.facts.slice_target(value)?;
        let is_zero = |expr: &TypedExpr| offset_literal(expr) == Some(0);
        let is_len = |expr: &TypedExpr| length_root(self.module, expr).as_ref() == Some(&target);
        match (start, end) {
            (None, Some(end)) => self.bound_in_range(&target, end),
            (Some(start), None) => self.bound_in_range(&target, start),
            (Some(start), Some(end)) if is_zero(start) => self.bound_in_range(&target, end),
            (Some(start), Some(end)) if is_len(end) => self.bound_in_range(&target, start),
            (Some(start), Some(end)) => {
                let (base, first) = based(start)?;
                let (other, last) = based(end)?;
                if other != base || first > last {
                    return None;
                }
                self.window(&target, base, Some(last))
            }
            (None, None) => None,
        }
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

    /// All length-stable array targets currently referenced by facts in scope, in deterministic
    /// order (PR33).
    fn candidate_arrays(&self) -> Vec<Target> {
        let mut arrays = BTreeSet::new();
        for array in self.facts.below_length.values() {
            arrays.insert(array.clone());
        }
        for (_, array) in &self.facts.guards {
            arrays.insert(array.clone());
        }
        for (_, array) in &self.facts.bounded {
            arrays.insert(array.clone());
        }
        for bound in &self.facts.upper_bounds {
            if let BoundTarget::Length(array) = &bound.target {
                arrays.insert(array.clone());
            }
        }
        for window in &self.facts.windows {
            if window.live {
                arrays.insert(window.array.clone());
            }
        }
        for (array, _) in &self.facts.min_lengths {
            arrays.insert(array.clone());
        }
        for target in self.facts.lengths.keys() {
            if self.facts.length_stable(target) {
                arrays.insert(target.clone());
            }
        }
        arrays.into_iter().collect()
    }

    /// Records relational upper bounds (`<= other` / `<= len(arr)` / `min` idiom / scaled length
    /// quotients, PR24, PR33) for a newly bound `fixed` `i64` local `local_id = value`.
    fn record_value_upper_bounds(&mut self, local_id: usize, value: &TypedExpr) {
        let mut targets = Vec::new();
        self.collect_direct_upper_bounds(value, &mut targets, 0);
        for (target, scale, extra) in targets {
            self.facts.upper_bounds.push(UpperBound {
                local: local_id,
                target,
                scale,
                extra,
            });
        }
    }

    fn collect_direct_upper_bounds(
        &mut self,
        expr: &TypedExpr,
        out: &mut Vec<(BoundTarget, u64, u64)>,
        depth: u32,
    ) {
        if depth >= MAX_DEPTH || expr.ty != Type::I64 {
            return;
        }
        if let Some(array) = length_root(self.module, expr)
            && self.facts.length_stable(&array)
        {
            out.push((BoundTarget::Length(array), 1, 0));
            return;
        }
        if let Some(array) = last_index_root(self.module, expr)
            && self.facts.length_stable(&array)
        {
            out.push((BoundTarget::Length(array), 1, 1));
            return;
        }
        match &expr.kind {
            TypedExprKind::Local(id) if self.facts.fixed.contains(id) => {
                out.push((BoundTarget::Local(*id), 1, 0));
            }
            TypedExprKind::Binary(BinaryOp::Subtract, lhs, rhs) => {
                if let Some(c) = offset_literal(rhs)
                    && c >= 1
                    && self.expr_ge(lhs, 0)
                {
                    let mut inner = Vec::new();
                    self.collect_direct_upper_bounds(lhs, &mut inner, depth + 1);
                    for (target, scale, extra) in inner {
                        if let Some(added) =
                            scale.checked_mul(c).and_then(|sc| extra.checked_add(sc))
                        {
                            out.push((target, scale, added));
                        }
                    }
                }
            }
            TypedExprKind::Binary(
                BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned,
                lhs,
                rhs,
            ) => {
                if let TypedExprKind::Int(count) = rhs.kind {
                    let shift = (count & 63) as u32;
                    if shift < 63
                        && let Some(array) = length_root(self.module, lhs)
                        && self.facts.length_stable(&array)
                    {
                        out.push((BoundTarget::Length(array), 1_u64 << shift, 0));
                    }
                }
            }
            TypedExprKind::Binary(BinaryOp::Divide, lhs, rhs) => {
                if let Some(divisor) = offset_literal(rhs)
                    && divisor >= 1
                    && let Some(array) = length_root(self.module, lhs)
                    && self.facts.length_stable(&array)
                {
                    out.push((BoundTarget::Length(array), divisor, 0));
                }
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                if let Some((a, b)) = self.min_operands(condition, then_branch, else_branch) {
                    self.collect_direct_upper_bounds(a, out, depth + 1);
                    self.collect_direct_upper_bounds(b, out, depth + 1);
                } else {
                    let then_le: BTreeSet<Target> = self
                        .arrays_bounding_expr(then_branch, false, depth + 1)
                        .into_iter()
                        .collect();
                    let else_le: BTreeSet<Target> = self
                        .arrays_bounding_expr(else_branch, false, depth + 1)
                        .into_iter()
                        .collect();
                    let then_lt: BTreeSet<Target> = self
                        .arrays_bounding_expr(then_branch, true, depth + 1)
                        .into_iter()
                        .collect();
                    let else_lt: BTreeSet<Target> = self
                        .arrays_bounding_expr(else_branch, true, depth + 1)
                        .into_iter()
                        .collect();
                    for array in then_le.intersection(&else_le) {
                        let strict = then_lt.contains(array) && else_lt.contains(array);
                        out.push((BoundTarget::Length(array.clone()), 1, u64::from(strict)));
                    }
                }
            }
            _ => {}
        }
    }

    /// Recognizes `min(a, b)` expressed as `if a < b then a else b` (or `<=`, `>`, `>=` with
    /// swapped branches) for pure `i64` expressions (PR33).
    fn min_operands<'e>(
        &self,
        condition: &'e TypedExpr,
        then_branch: &'e TypedExpr,
        else_branch: &'e TypedExpr,
    ) -> Option<(&'e TypedExpr, &'e TypedExpr)> {
        let TypedExprKind::Binary(operator, lhs, rhs) = &condition.kind else {
            return None;
        };
        if lhs.ty != Type::I64 || rhs.ty != Type::I64 {
            return None;
        }
        match operator {
            BinaryOp::Less | BinaryOp::LessEqual
                if self.same_pure_expr(lhs, then_branch, 0)
                    && self.same_pure_expr(rhs, else_branch, 0) =>
            {
                Some((lhs, rhs))
            }
            BinaryOp::Greater | BinaryOp::GreaterEqual
                if self.same_pure_expr(rhs, then_branch, 0)
                    && self.same_pure_expr(lhs, else_branch, 0) =>
            {
                Some((lhs, rhs))
            }
            _ => None,
        }
    }

    /// Whether `a` and `b` are syntactically identical side-effect-free expressions that evaluate to
    /// the same value (PR33).
    fn same_pure_expr(&self, a: &TypedExpr, b: &TypedExpr, depth: u32) -> bool {
        if depth >= MAX_DEPTH || a.ty != b.ty {
            return false;
        }
        if let (Some(a_arr), Some(b_arr)) =
            (length_root(self.module, a), length_root(self.module, b))
        {
            return a_arr == b_arr && self.facts.length_stable(&a_arr);
        }
        match (&a.kind, &b.kind) {
            (TypedExprKind::Int(x), TypedExprKind::Int(y)) => x == y,
            (TypedExprKind::Local(x), TypedExprKind::Local(y)) => {
                x == y && self.facts.tracked.contains(x)
            }
            (TypedExprKind::Binary(op1, l1, r1), TypedExprKind::Binary(op2, l2, r2))
                if op1 == op2
                    && matches!(
                        op1,
                        BinaryOp::Add
                            | BinaryOp::Subtract
                            | BinaryOp::Multiply
                            | BinaryOp::BitAnd
                            | BinaryOp::BitOr
                            | BinaryOp::BitXor
                            | BinaryOp::ShiftLeft
                            | BinaryOp::ShiftRight
                            | BinaryOp::ShiftRightUnsigned
                    ) =>
            {
                self.same_pure_expr(l1, l2, depth + 1) && self.same_pure_expr(r1, r2, depth + 1)
            }
            (TypedExprKind::Unary(op1, o1), TypedExprKind::Unary(op2, o2))
                if op1 == op2
                    && matches!(op1, UnaryOp::Negate | UnaryOp::BitNot | UnaryOp::Plus) =>
            {
                self.same_pure_expr(o1, o2, depth + 1)
            }
            (TypedExprKind::Cast(o1), TypedExprKind::Cast(o2)) => {
                self.same_pure_expr(o1, o2, depth + 1)
            }
            _ => false,
        }
    }

    /// Every length-stable array `arr` such that `expr <= len(arr)` (or `< len(arr)` when
    /// `strict_required` is true) at the current program point (PR33).
    fn arrays_bounding_expr(
        &mut self,
        expr: &TypedExpr,
        strict_required: bool,
        depth: u32,
    ) -> Vec<Target> {
        if depth >= MAX_DEPTH || expr.ty != Type::I64 {
            return Vec::new();
        }
        let mut arrays = BTreeSet::new();
        if let Some(arr) = length_root(self.module, expr)
            && self.facts.length_stable(&arr)
            && !strict_required
        {
            arrays.insert(arr);
        }
        if let Some(arr) = last_index_root(self.module, expr)
            && self.facts.length_stable(&arr)
        {
            arrays.insert(arr);
        }
        match &expr.kind {
            TypedExprKind::Local(id) => {
                if self.facts.fixed.contains(id) {
                    arrays.extend(self.facts.upper_bound_arrays(*id, strict_required));
                }
                for (bounded_id, arr) in &self.facts.bounded {
                    if *bounded_id == *id {
                        arrays.insert(arr.clone());
                    }
                }
                for window in &self.facts.windows {
                    if window.live
                        && window.base == *id
                        && !window.counted
                        && (!strict_required || window.slack >= 1)
                    {
                        arrays.insert(window.array.clone());
                    }
                }
            }
            TypedExprKind::Binary(BinaryOp::Subtract, lhs, rhs)
                if offset_literal(rhs).is_some_and(|c| c >= 1) =>
            {
                if let Some(arr) = length_root(self.module, lhs)
                    && self.facts.length_stable(&arr)
                {
                    arrays.insert(arr);
                } else if let Some(c) = offset_literal(rhs).and_then(|c| i64::try_from(c).ok())
                    && self.expr_ge(lhs, c)
                {
                    arrays.extend(self.arrays_bounding_expr(lhs, false, depth + 1));
                }
            }
            TypedExprKind::Binary(BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned, lhs, _)
                if self.expr_ge(lhs, 0) =>
            {
                arrays.extend(self.arrays_bounding_expr(lhs, strict_required, depth + 1));
            }
            TypedExprKind::Binary(BinaryOp::Divide, lhs, rhs)
                if self.expr_ge(lhs, 0)
                    && self
                        .facts
                        .interval(self.module, rhs)
                        .is_some_and(|iv| iv.low >= 1) =>
            {
                arrays.extend(self.arrays_bounding_expr(lhs, strict_required, depth + 1));
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                if let Some((a, b)) = self.min_operands(condition, then_branch, else_branch) {
                    arrays.extend(self.arrays_bounding_expr(a, strict_required, depth + 1));
                    arrays.extend(self.arrays_bounding_expr(b, strict_required, depth + 1));
                } else {
                    let left: BTreeSet<Target> = self
                        .arrays_bounding_expr(then_branch, strict_required, depth + 1)
                        .into_iter()
                        .collect();
                    let right: BTreeSet<Target> = self
                        .arrays_bounding_expr(else_branch, strict_required, depth + 1)
                        .into_iter()
                        .collect();
                    arrays.extend(left.intersection(&right).cloned());
                }
            }
            _ => {}
        }
        if let Some(iv) = self.facts.interval(self.module, expr) {
            for arr in self.candidate_arrays() {
                let len = self.facts.min_length(&arr);
                if len > 0
                    && if strict_required {
                        iv.high < i128::from(len)
                    } else {
                        iv.high <= i128::from(len)
                    }
                {
                    arrays.insert(arr);
                }
            }
        }
        arrays.into_iter().collect()
    }

    /// Whether `expr >= min` is provable at the current program point (PR33).
    fn expr_ge(&mut self, expr: &TypedExpr, min: i64) -> bool {
        if expr.ty != Type::I64 {
            return false;
        }
        if self
            .facts
            .interval(self.module, expr)
            .is_some_and(|values| values.low >= i128::from(min))
        {
            return true;
        }
        if let Some(arr) = length_root(self.module, expr)
            && self.facts.length_stable(&arr)
            && i128::from(self.facts.min_length(&arr)) >= i128::from(min)
        {
            return true;
        }
        if let TypedExprKind::Local(id) = expr.kind {
            if self.facts.floor_at(id, min) {
                return true;
            }
            if min <= 0 && self.facts.non_negative_local(id) {
                return true;
            }
        }
        false
    }

    /// Guaranteed number of zero low bits (`0..=64`) of `expr` (PR24).
    fn trailing_zero_bits(&self, expr: &TypedExpr, depth: u32) -> u32 {
        if depth >= MAX_DEPTH {
            return 0;
        }
        match &expr.kind {
            TypedExprKind::Int(0) => 64,
            TypedExprKind::Int(v) => v.trailing_zeros().min(64),
            TypedExprKind::Local(id) => self
                .definitions
                .get(id)
                .map_or(0, |def| self.trailing_zero_bits(def, depth + 1)),
            TypedExprKind::Binary(BinaryOp::ShiftLeft, left, right)
                if matches!(expr.ty, Type::Integer(64, _)) =>
            {
                let TypedExprKind::Int(count) = right.kind else {
                    return 0;
                };
                let shift = (count & 63) as u32;
                (self.trailing_zero_bits(left, depth + 1) + shift).min(64)
            }
            TypedExprKind::Binary(BinaryOp::BitAnd, left, right) => self
                .trailing_zero_bits(left, depth + 1)
                .max(self.trailing_zero_bits(right, depth + 1)),
            TypedExprKind::Binary(BinaryOp::BitOr | BinaryOp::BitXor, left, right) => self
                .trailing_zero_bits(left, depth + 1)
                .min(self.trailing_zero_bits(right, depth + 1)),
            TypedExprKind::Cast(inner)
                if matches!(expr.ty, Type::Integer(64, _))
                    && matches!(inner.ty, Type::Integer(64, _)) =>
            {
                self.trailing_zero_bits(inner, depth + 1)
            }
            _ => 0,
        }
    }

    /// Non-negative affine upper bounds `(local, scale, rem)` such that over mathematical integers
    /// `0 <= expr <= scale * local + rem` holds whenever `scale * local + rem <= i64::MAX` (PR24).
    fn nonneg_scaled_bounds(&mut self, expr: &TypedExpr, depth: u32) -> Vec<(usize, u64, u64)> {
        if depth >= MAX_DEPTH || !matches!(expr.ty, Type::Integer(64, _)) {
            return Vec::new();
        }
        let mut out = Vec::new();
        match &expr.kind {
            TypedExprKind::Local(id) => {
                if expr.ty == Type::I64
                    && self.facts.fixed.contains(id)
                    && self.facts.non_negative_local(*id)
                {
                    out.push((*id, 1, 0));
                }
                if let Some(def) = self.definitions.get(id).copied() {
                    out.extend(self.nonneg_scaled_bounds(def, depth + 1));
                }
            }
            TypedExprKind::Cast(operand) if matches!(operand.ty, Type::Integer(64, _)) => {
                out.extend(self.nonneg_scaled_bounds(operand, depth + 1));
            }
            TypedExprKind::Binary(BinaryOp::BitAnd, left, right) => {
                out.extend(self.nonneg_scaled_bounds(left, depth + 1));
                out.extend(self.nonneg_scaled_bounds(right, depth + 1));
            }
            TypedExprKind::Binary(BinaryOp::ShiftLeft, left, right) if expr.ty == Type::I64 => {
                if let TypedExprKind::Int(count) = right.kind {
                    let shift = (count & 63) as u32;
                    if shift < 63 {
                        let factor = 1_u64 << shift;
                        for (m, scale, rem) in self.nonneg_scaled_bounds(left, depth + 1) {
                            if let (Some(ns), Some(nr)) =
                                (scale.checked_mul(factor), rem.checked_mul(factor))
                            {
                                out.push((m, ns, nr));
                            }
                        }
                    }
                }
            }
            TypedExprKind::Binary(BinaryOp::Add, left, right) if expr.ty == Type::I64 => {
                if let Some(r_iv) = self.facts.interval(self.module, right)
                    && r_iv.low >= 0
                    && let Ok(r_max) = u64::try_from(r_iv.high)
                {
                    for (m, scale, rem) in self.nonneg_scaled_bounds(left, depth + 1) {
                        if let Some(nr) = rem.checked_add(r_max) {
                            out.push((m, scale, nr));
                        }
                    }
                }
                if let Some(l_iv) = self.facts.interval(self.module, left)
                    && l_iv.low >= 0
                    && let Ok(l_max) = u64::try_from(l_iv.high)
                {
                    for (m, scale, rem) in self.nonneg_scaled_bounds(right, depth + 1) {
                        if let Some(nr) = rem.checked_add(l_max) {
                            out.push((m, scale, nr));
                        }
                    }
                }
            }
            TypedExprKind::Binary(BinaryOp::BitOr | BinaryOp::BitXor, left, right)
                if expr.ty == Type::I64 =>
            {
                let tz_left = self.trailing_zero_bits(left, depth + 1);
                if (1..63).contains(&tz_left)
                    && let Some(r_iv) = self.facts.interval(self.module, right)
                    && r_iv.low >= 0
                    && r_iv.high < (1_i128 << tz_left)
                    && let Ok(r_max) = u64::try_from(r_iv.high)
                {
                    for (m, scale, rem) in self.nonneg_scaled_bounds(left, depth + 1) {
                        if let Some(nr) = rem.checked_add(r_max) {
                            out.push((m, scale, nr));
                        }
                    }
                }
                let tz_right = self.trailing_zero_bits(right, depth + 1);
                if (1..63).contains(&tz_right)
                    && let Some(l_iv) = self.facts.interval(self.module, left)
                    && l_iv.low >= 0
                    && l_iv.high < (1_i128 << tz_right)
                    && let Ok(l_max) = u64::try_from(l_iv.high)
                {
                    for (m, scale, rem) in self.nonneg_scaled_bounds(right, depth + 1) {
                        if let Some(nr) = rem.checked_add(l_max) {
                            out.push((m, scale, nr));
                        }
                    }
                }
            }
            _ => {}
        }
        out
    }

    /// Whether `0 <= expr < len(array)` is provable at the current program point, including
    /// transitive upper bounds, dynamic scaled bitmasks, inductive mutable locals, and monotone
    /// shrinking expressions (PR24, PR33).
    fn expr_in_bounds(&mut self, expr: &TypedExpr, array: &Target, depth: u32) -> bool {
        if depth >= MAX_DEPTH || expr.ty != Type::I64 || !self.facts.length_stable(array) {
            return false;
        }
        let length = self.facts.min_length(array);
        if length > 0
            && self
                .facts
                .interval(self.module, expr)
                .is_some_and(|values| values.low >= 0 && values.high < i128::from(length))
        {
            return true;
        }
        if self.masked(expr, array, depth) {
            return true;
        }
        for (m, scale, rem) in self.nonneg_scaled_bounds(expr, depth) {
            if let Some(needed_extra) = rem.checked_add(1)
                && self
                    .facts
                    .has_scaled_upper_bound(m, array, scale, needed_extra)
            {
                return true;
            }
        }
        match &expr.kind {
            TypedExprKind::Local(id) => {
                if self.facts.below_length.get(id) == Some(array)
                    || self.facts.guarded(*id, array)
                    || self.facts.bounded_mut(*id, array)
                {
                    return true;
                }
                if self.facts.windows.iter().any(|window| {
                    window.live
                        && window.base == *id
                        && window.array == *array
                        && window.slack >= 1
                        && !window.counted
                }) {
                    return true;
                }
                if self.facts.fixed.contains(id)
                    && self.facts.non_negative_local(*id)
                    && self.facts.has_upper_bound(*id, array, true)
                {
                    return true;
                }
                false
            }
            // For `0 <= left < len(array)`, arithmetic/logical right shift by `(right & 63)` keeps
            // the result in `[0, left]`, hence `< len(array)`.
            TypedExprKind::Binary(BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned, left, _) => {
                self.expr_in_bounds(left, array, depth + 1)
            }
            // For `0 <= left < len(array)` and `right >= 1`, integer division toward zero keeps
            // the result in `[0, left]`, hence `< len(array)`.
            TypedExprKind::Binary(BinaryOp::Divide, left, right) => {
                self.facts
                    .interval(self.module, right)
                    .is_some_and(|iv| iv.low >= 1)
                    && self.expr_in_bounds(left, array, depth + 1)
            }
            // For `0 <= left < len(array)` and `left >= c >= 1`, `left - c` cannot underflow and
            // lies in `[0, left - 1]`, hence `< len(array)`.
            TypedExprKind::Binary(BinaryOp::Subtract, left, right) => {
                let Some(c) = offset_literal(right) else {
                    return false;
                };
                if c == 0 {
                    return self.expr_in_bounds(left, array, depth + 1);
                }
                let Ok(c_i64) = i64::try_from(c) else {
                    return false;
                };
                if let Some(lhs_arr) = length_root(self.module, left)
                    && &lhs_arr == array
                    && self.expr_ge(left, c_i64)
                {
                    return true;
                }
                self.expr_ge(left, c_i64) && self.expr_in_bounds(left, array, depth + 1)
            }
            // For `0 <= side < len(array)` (sign bit clear), `left & right` clears bits only, so
            // it lies in `[0, side]`, hence `< len(array)`.
            TypedExprKind::Binary(BinaryOp::BitAnd, left, right) => {
                self.expr_in_bounds(left, array, depth + 1)
                    || self.expr_in_bounds(right, array, depth + 1)
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let clean = assigned_locals(condition).is_empty();
                let then_ok = if clean {
                    let entered = self.facts.enter_condition(self.module, condition);
                    let ok = self.expr_in_bounds(then_branch, array, depth + 1);
                    self.facts.leave_condition(entered);
                    ok
                } else {
                    self.expr_in_bounds(then_branch, array, depth + 1)
                };
                if !then_ok {
                    return false;
                }
                if clean {
                    let entered = self.facts.enter_else_condition(self.module, condition);
                    let ok = self.expr_in_bounds(else_branch, array, depth + 1);
                    self.facts.leave_condition(entered);
                    ok
                } else {
                    self.expr_in_bounds(else_branch, array, depth + 1)
                }
            }
            _ => false,
        }
    }

    fn bind(&mut self, local: &'a Local, value: &'a TypedExpr) {
        self.facts.bind(self.module, local, value);
        if self.facts.fixed.contains(&local.id) && matches!(local.ty, Type::Integer(..)) {
            self.definitions.insert(local.id, value);
        }
        if local.ty == Type::I64 {
            if self.facts.fixed.contains(&local.id) {
                self.record_value_upper_bounds(local.id, value);
                let mut bounded_any = false;
                for array in self.candidate_arrays() {
                    if self.expr_in_bounds(value, &array, 0) {
                        self.facts.guards.push((local.id, array.clone()));
                        self.facts.upper_bounds.push(UpperBound {
                            local: local.id,
                            target: BoundTarget::Length(array),
                            scale: 1,
                            extra: 1,
                        });
                        bounded_any = true;
                    }
                }
                if bounded_any {
                    let prev = self.facts.values.get(&local.id).copied();
                    let high = prev.map_or(i128::from(i64::MAX), |iv| iv.high);
                    if prev.is_none_or(|iv| iv.low < 0) && high >= 0 {
                        self.facts.undo.push((local.id, prev));
                        self.facts.values.insert(local.id, Interval::new(0, high));
                    }
                }
            } else if local.mutable
                && self.facts.tracked.contains(&local.id)
                && self.allow_inductive
            {
                for array in self.candidate_arrays() {
                    if !self.refuted.contains(&(local.id, array.clone()))
                        && self.expr_in_bounds(value, &array, 0)
                    {
                        self.facts.bounded.push((local.id, array));
                        self.used_inductive = true;
                    }
                }
            }
        }
        // The rest of the block runs only where the condition held; `Close` ends its facts.
        if let Some(condition) = asserted(self.module, value) {
            let _ = self.enter_condition_facts(condition, true);
        }
    }

    fn proves(&mut self, array: &TypedExpr, index: &TypedExpr) -> bool {
        if self.facts.local_proof(array, index) {
            return true;
        }
        if let Some(target) = self.facts.array_target(array) {
            return self.proves_target(&target, index);
        }
        if let Some(length) = direct_literal_length(array)
            && length > 0
        {
            return self
                .facts
                .interval(self.module, index)
                .is_some_and(|values| values.low >= 0 && values.high < i128::from(length));
        }
        false
    }

    fn proves_target(&mut self, target: &Target, index: &TypedExpr) -> bool {
        if self.masked(index, target, 0) {
            return true;
        }
        let length = self.facts.min_length(target);
        if length > 0
            && self
                .facts
                .interval(self.module, index)
                .is_some_and(|values| values.low >= 0 && values.high < i128::from(length))
        {
            return true;
        }
        self.expr_in_bounds(index, target, 0)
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

/// What two alternatives leave of the windows and floors: live where both are, with the smaller
/// slack.
fn meet(merged: Option<FlowState>, state: FlowState) -> FlowState {
    let Some(merged) = merged else {
        return state;
    };
    FlowState {
        windows: merged
            .windows
            .into_iter()
            .zip(state.windows)
            .map(|((live, slack), (other_live, other_slack))| {
                (live && other_live, slack.min(other_slack))
            })
            .collect(),
        floors: merged
            .floors
            .into_iter()
            .zip(state.floors)
            .map(|(live, other_live)| live && other_live)
            .collect(),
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
