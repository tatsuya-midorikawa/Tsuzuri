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
    /// Check that an argument expression is non-negative right after visiting it (GB90, GC85).
    CheckNonNegative(&'a TypedExpr),
    /// Check that a jumping self-tail call preserves active `p >= 0` candidates (PR69 Phase 2).
    CheckSelfTail(&'a TypedExpr),
    /// Record site argument facts before evaluating a call or closure expression (PR72).
    CheckSite(&'a TypedExpr),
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
    /// so the windows and floors of the locals that can change end (F19, PR15, PR33, PR45).
    Loop(BTreeSet<usize>),
    /// A loop ends: assignments inside its body may have run zero times (PR45).
    EndLoop(BTreeSet<usize>),
    /// Invalidate `mut_locals`, `windows`, and `floors` for locals that may have been assigned on
    /// an earlier branch/alternative/try body (GA62).
    Invalidate(BTreeSet<usize>),
    /// Body of a verified monobound binary search loop begins (PR45).
    EnterMonobound(MonoboundActive),
    /// Verified monobound binary search loop ends (PR45).
    LeaveMonobound {
        assigned: BTreeSet<usize>,
        post_base: Option<(usize, BTreeSet<Target>)>,
    },
    /// The tracked local has been assigned `value`, which is `local + c` for `Some(c)` (F19,
    /// PR15, PR33).
    Assigned(usize, Option<u64>, &'a TypedExpr),
    /// The alternatives of an `if` or a `match` begin (PR15): each starts from the state here,
    /// and the code after them keeps what all of them leave.
    Fork,
    /// The guard of a `match` arm has been computed: the next arm starts from the meet of the
    /// state before this arm and the state after its guard, minus any locals assigned by this
    /// arm's tests, bindings, or guard (GA62).
    Guarded(BTreeSet<usize>),
    /// One alternative ends and the next one begins.
    Next,
    /// The last alternative ends.
    Join,
    /// Save the pre-`try` flow state before entering `try` so `finally` meets with mid-handler
    /// throws invalidated by `body ∪ handler` assignments (GA62).
    PushTry(BTreeSet<usize>),
    /// Meet the current state after `try`/`with` with the saved pre-`try` state invalidated by
    /// `body ∪ handler` assignments before visiting `finally` (GA62).
    MeetTry,
    /// A `$contract.result` binding whose value contains an early `return` begins (GD80).
    PushReturn,
    /// An early `return operand` inside a returning `$contract.result` binding was evaluated
    /// (GD80).
    RecordReturn(&'a TypedExpr),
    /// A returning `$contract.result` binding finishes: meet early returns with the tail path and
    /// bind only the interval hull (GD80).
    BindReturning(&'a Local, &'a TypedExpr),
}

/// Accumulated flow state and interval hull for early `return` paths into one `$contract.result`
/// binding (GD80).
#[derive(Default)]
struct ReturnJoin {
    state: Option<FlowState>,
    interval: Option<Interval>,
    unknown: bool,
}

/// Pre/post-loop facts of a mutable tracked `i64` local at the current program point (PR45).
#[derive(Clone, Debug, Default)]
struct MutLocalState {
    /// `local == 0` holds here.
    is_zero: bool,
    /// `local >= 1` holds here.
    ge_one: bool,
    /// Length-stable arrays `arr` with `local <= len(arr)` here.
    le_arrays: BTreeSet<Target>,
    /// Length-stable arrays `arr` with `0 <= local < len(arr)` here.
    lt_arrays: BTreeSet<Target>,
}

/// Active monobound binary search body scope (`0 <= base < mid < len(arr)`, PR45).
#[derive(Clone, Debug)]
struct MonoboundActive {
    base: usize,
    mid: usize,
    arrays: Vec<Target>,
}

/// Verified structure of a `while rem > C do ...` monobound binary search loop (PR45).
struct MonoboundPattern {
    base: usize,
    rem: usize,
    mid: usize,
}

/// Live state of windows, floors, and mutable local facts across branch forks (PR15, PR33, PR45).
#[derive(Clone)]
struct FlowState {
    windows: Vec<(bool, u64)>,
    floors: Vec<bool>,
    mut_locals: BTreeMap<usize, MutLocalState>,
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
    /// Flow-sensitive facts for mutable tracked `i64` locals (PR45).
    mut_locals: BTreeMap<usize, MutLocalState>,
    /// Facts captured at each read of a mutable tracked `i64` local, keyed by `address(expr)`
    /// (GA68).
    reads: BTreeMap<usize, MutLocalState>,
    /// Enclosing monobound binary search loops currently visiting their body (PR45).
    monobound_active: Vec<MonoboundActive>,
    /// Self-tail plan for the current function (PR69 Phase 2).
    self_tail: Option<&'a crate::self_tail::Plan>,
    /// Candidate parameter indices from closed-function call sites (PR69 Phase 2).
    initial: &'a [usize],
    /// Candidate parameter indices refuted by a jumping self-tail call (PR69 Phase 2).
    refuted_params: &'f mut BTreeSet<usize>,
    /// Whether loop-invariant parameter candidates are active during this pass (PR69 Phase 2).
    allow_params: bool,
    /// Optional site fact recorder for PR72 entry-fact preprocessing.
    site_recorder: Option<&'f mut entry::SiteRecorder>,
    /// Stack of early-return joins for enclosing `$contract.result` bindings (GD80).
    returns: Vec<ReturnJoin>,
    /// Saved pre-`try` states and `body ∪ handler` assigned sets for `finally` joins (GA62).
    try_states: Vec<(FlowState, BTreeSet<usize>)>,
}

/// Fills `facts.proven`, `facts.applied_entry`, and `facts.loop_non_negative` from the walk of
/// `function.body`; the facts are as before it otherwise.
#[allow(clippy::too_many_arguments)]
pub(super) fn prove(
    module: &CheckedModule,
    function: &CheckedFunction,
    facts: &mut RangeFacts,
    self_tail: Option<&crate::self_tail::Plan>,
    initial: &[usize],
    entry: Option<&EntryFacts>,
    static_entry: Option<&crate::refinement::StaticEntryFacts>,
    mut site_recorder: Option<&mut entry::SiteRecorder>,
) {
    let body = &function.body;
    let steps = std::mem::replace(&mut facts.steps, intervals::STEP_BUDGET);
    facts.in_flow = true;
    let mut refuted: BTreeSet<(usize, Target)> = BTreeSet::new();
    let mut refuted_params: BTreeSet<usize> = BTreeSet::new();
    let mut allow_inductive = true;
    let mut allow_params = self_tail.is_some() && !initial.is_empty();
    let mut exhausted = false;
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
        if let Some(recorder) = site_recorder.as_deref_mut() {
            recorder.recorded.clear();
        }
        if let Some(entry) = entry {
            apply_entry_facts(function, facts, entry);
        }
        if let Some(static_entry) = static_entry {
            apply_static_entry_facts(function, facts, static_entry);
        }

        let mut used_params = false;
        if allow_params {
            for &index in initial {
                if !refuted_params.contains(&index)
                    && let Some(param) = function.parameters.get(index)
                    && facts.fixed.contains(&param.id)
                    && let Type::Integer(bits, true) = param.ty
                    && bits <= 64
                {
                    let max = (1_i128 << (bits - 1)) - 1;
                    let iv = Interval::new(0, max);
                    let merged = match facts.values.get(&param.id).copied() {
                        Some(existing) => existing.meet(iv).unwrap_or(iv),
                        None => iv,
                    };
                    facts.values.insert(param.id, merged);
                    used_params = true;
                }
            }
        }

        let before = refuted.len();
        let before_params = refuted_params.len();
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
            mut_locals: BTreeMap::new(),
            reads: BTreeMap::new(),
            monobound_active: Vec::new(),
            self_tail,
            initial,
            refuted_params: &mut refuted_params,
            allow_params,
            site_recorder: site_recorder.as_deref_mut(),
            returns: Vec::new(),
            try_states: Vec::new(),
        };
        walk.run(body);
        let Walk {
            accesses,
            broken,
            used_inductive,
            ..
        } = walk;
        let converged = (!used_inductive || refuted.len() == before)
            && (!used_params || refuted_params.len() == before_params);
        if converged {
            exhausted = facts.steps == 0;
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
            allow_params = false;
            exhausted = true;
        }
    }
    if let Some(recorder) = site_recorder {
        recorder.exhausted = exhausted;
        if exhausted {
            recorder.recorded.clear();
        }
    }
    facts.loop_non_negative.clear();
    if allow_params {
        for &index in initial {
            if !refuted_params.contains(&index)
                && let Some(param) = function.parameters.get(index)
                && facts.fixed.contains(&param.id)
                && let Type::Integer(bits, true) = param.ty
                && bits <= 64
            {
                facts.loop_non_negative.push((index, param.id, bits));
            }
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
    if let Some(entry) = entry {
        apply_entry_facts(function, facts, entry);
    }
    if let Some(static_entry) = static_entry {
        apply_static_entry_facts(function, facts, static_entry);
    }
    for &(_, local_id, bits) in &facts.loop_non_negative {
        let max = (1_i128 << (bits - 1)) - 1;
        facts
            .values
            .entry(local_id)
            .or_insert_with(|| Interval::new(0, max));
    }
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
                Step::CheckNonNegative(expr) => {
                    let mut terms = 0;
                    if self.expr_non_negative(expr)
                        || Self::is_non_negative_length_sum(self.module, expr, &mut terms)
                    {
                        self.facts.proven.insert(address(expr));
                    }
                }
                Step::CheckSelfTail(expression) => {
                    let args: &[TypedExpr] = match &expression.kind {
                        TypedExprKind::Call(_, arguments) => arguments.as_slice(),
                        TypedExprKind::Binary(BinaryOp::Pipe, argument, _) => {
                            std::slice::from_ref(argument.as_ref())
                        }
                        _ => &[],
                    };
                    for &index in self.initial {
                        if self.refuted_params.contains(&index) {
                            continue;
                        }
                        let Some(arg) = args.get(index) else {
                            self.refuted_params.insert(index);
                            continue;
                        };
                        if !self.expr_non_negative(arg) {
                            self.refuted_params.insert(index);
                        }
                    }
                }
                Step::CheckSite(expression) => self.record_site(expression),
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
                Step::Loop(assigned) => {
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
                    for id in assigned {
                        self.mut_locals.remove(&id);
                    }
                }
                Step::EndLoop(assigned) => {
                    for id in assigned {
                        self.mut_locals.remove(&id);
                    }
                }
                Step::Invalidate(assigned) => {
                    let mut state = self.state();
                    self.invalidate_state(&mut state, &assigned);
                    self.restore(&state);
                }
                Step::EnterMonobound(active) => {
                    self.monobound_active.push(active);
                }
                Step::LeaveMonobound {
                    assigned,
                    post_base,
                } => {
                    self.monobound_active.pop();
                    for id in assigned {
                        self.mut_locals.remove(&id);
                    }
                    if let Some((base, lt_arrays)) = post_base {
                        self.mut_locals.insert(
                            base,
                            MutLocalState {
                                is_zero: false,
                                ge_one: false,
                                le_arrays: lt_arrays.clone(),
                                lt_arrays,
                            },
                        );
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
                    let next_mut = self.eval_mut_local_state(value);
                    self.mut_locals.insert(local, next_mut);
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
                Step::Guarded(assigned) => {
                    let state = self.state();
                    let fork = self.forks.last_mut().expect("a match began");
                    let mut start = meet(Some(fork.start.clone()), state);
                    for id in &assigned {
                        start.mut_locals.remove(id);
                    }
                    for (window, (live, _)) in self.facts.windows.iter().zip(&mut start.windows) {
                        if assigned.contains(&window.base) {
                            *live = false;
                        }
                    }
                    for (floor, live) in self.facts.floors.iter().zip(&mut start.floors) {
                        if assigned.contains(&floor.base) {
                            *live = false;
                        }
                    }
                    fork.start = start;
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
                Step::PushTry(assigned) => {
                    self.try_states.push((self.state(), assigned));
                }
                Step::MeetTry => {
                    let (mut pre, assigned) = self.try_states.pop().expect("a try began");
                    self.invalidate_state(&mut pre, &assigned);
                    let state = meet(Some(pre), self.state());
                    self.restore(&state);
                }
                Step::PushReturn => {
                    self.returns.push(ReturnJoin::default());
                }
                Step::RecordReturn(operand) => {
                    if !self.returns.is_empty() {
                        let state = self.state();
                        let interval = if self.returns.last().is_some_and(|join| !join.unknown) {
                            Some(self.facts.interval(self.module, operand))
                        } else {
                            None
                        };
                        let join = self.returns.last_mut().expect("returns is non-empty");
                        join.state = Some(meet(join.state.take(), state));
                        if let Some(measured) = interval {
                            match measured {
                                Some(iv) => {
                                    join.interval = Some(match join.interval {
                                        Some(existing) => existing.hull(iv),
                                        None => iv,
                                    });
                                }
                                None => {
                                    join.interval = None;
                                    join.unknown = true;
                                }
                            }
                        }
                    }
                }
                Step::BindReturning(local, value) => {
                    let join = self.returns.pop().expect("a returning binding began");
                    let state = meet(join.state, self.state());
                    self.restore(&state);
                    if self.facts.trackable(local).is_some()
                        && !join.unknown
                        && let Some(returned) = join.interval
                        && let Some(tail) = self.facts.interval(self.module, value)
                    {
                        self.facts.values.insert(local.id, tail.hull(returned));
                    }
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
            mut_locals: self.mut_locals.clone(),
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
        self.mut_locals.clone_from(&state.mut_locals);
    }

    fn invalidate_state(&self, state: &mut FlowState, assigned: &BTreeSet<usize>) {
        for id in assigned {
            state.mut_locals.remove(id);
        }
        for (window, (live, _)) in self.facts.windows.iter().zip(&mut state.windows) {
            if assigned.contains(&window.base) {
                *live = false;
            }
        }
        for (floor, live) in self.facts.floors.iter().zip(&mut state.floors) {
            if assigned.contains(&floor.base) {
                *live = false;
            }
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
        let TypedExprKind::ForRange(fr) = &expression.kind else {
            return;
        };
        let (local, start, step, finish, descending, exclusive, start_open) = (
            &fr.local,
            &fr.start,
            &fr.step,
            &fr.finish,
            &fr.descending,
            &fr.exclusive,
            &fr.start_open,
        );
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
            // An arm begins where the tests and guards of the arms before it left the windows,
            // meeting the skipped and evaluated paths and clearing `mut_locals` of locals assigned
            // in that arm's pattern tests, bindings, or guard; multi-alternative OR patterns also
            // clear `mut_locals` of locals assigned in any alternative before the guard and body
            // (PR15, GA62).
            TypedExprKind::Match(m) => {
                stack.push(Step::Join);
                for (index, arm) in m.arms.iter().enumerate().rev() {
                    if index + 1 < m.arms.len() {
                        stack.push(Step::Next);
                    }
                    if arm.guard.is_some() {
                        stack.push(Step::Leave);
                    }
                    stack.push(Step::Visit(&arm.body));
                    if let Some(guard) = &arm.guard {
                        stack.push(Step::Enter(guard));
                    }
                    let mut arm_assigned = BTreeSet::new();
                    let mut or_assigned = BTreeSet::new();
                    let mut prior_assigned = Vec::new();
                    let is_or = arm.alternatives.len() > 1;
                    for alternative in &arm.alternatives {
                        if is_or {
                            prior_assigned.push(or_assigned.clone());
                        }
                        for step in &alternative.steps {
                            let ids = assigned_locals(step.expression());
                            if is_or {
                                or_assigned.extend(ids.iter().copied());
                            }
                            arm_assigned.extend(ids);
                        }
                        for (_, value) in &alternative.bindings {
                            let ids = assigned_locals(value);
                            if is_or {
                                or_assigned.extend(ids.iter().copied());
                            }
                            arm_assigned.extend(ids);
                        }
                    }
                    if let Some(guard) = &arm.guard {
                        arm_assigned.extend(assigned_locals(guard));
                    }
                    stack.push(Step::Guarded(arm_assigned));
                    if let Some(guard) = &arm.guard {
                        stack.push(Step::Visit(guard));
                    }
                    if !or_assigned.is_empty() {
                        stack.push(Step::Invalidate(or_assigned));
                    }
                    if is_or {
                        stack.push(Step::Join);
                    }
                    for (alt_index, alternative) in arm.alternatives.iter().enumerate().rev() {
                        for (_, value) in alternative.bindings.iter().rev() {
                            stack.push(Step::Visit(value));
                        }
                        for step in alternative.steps.iter().rev() {
                            stack.push(Step::Visit(step.expression()));
                        }
                        if is_or && alt_index > 0 {
                            if !prior_assigned[alt_index].is_empty() {
                                stack.push(Step::Invalidate(prior_assigned[alt_index].clone()));
                            }
                            stack.push(Step::Next);
                        }
                    }
                    if is_or {
                        stack.push(Step::Fork);
                    }
                }
                stack.push(Step::Fork);
                stack.push(Step::Visit(&m.value));
            }
            TypedExprKind::Block { bindings, result } => {
                stack.push(Step::Close);
                stack.push(Step::Visit(result));
                for (local, value) in bindings.iter().rev() {
                    if self.facts.returning.contains(&local.id) {
                        stack.push(Step::BindReturning(local, value));
                        stack.push(Step::Visit(value));
                        stack.push(Step::PushReturn);
                    } else {
                        stack.push(Step::Bind(local, value));
                        stack.push(Step::Visit(value));
                    }
                }
                stack.push(Step::Open);
            }
            TypedExprKind::Return(operand) => {
                stack.push(Step::RecordReturn(operand));
                stack.push(Step::Visit(operand));
            }
            TypedExprKind::ForRange(fr) => {
                let assigned = assigned_locals(expression);
                stack.push(Step::EndLoop(assigned.clone()));
                stack.push(Step::Close);
                stack.push(Step::Visit(&fr.body));
                stack.push(Step::Loop(assigned));
                stack.push(Step::Counter(expression));
                stack.push(Step::Open);
                stack.push(Step::Visit(&fr.finish));
                stack.push(Step::Visit(&fr.step));
                stack.push(Step::Visit(&fr.start));
            }
            // The body runs where the condition held, which it evaluates again before each turn
            // (F19). When `while rem > C` matches the monobound binary search invariant (PR45),
            // `0 <= base < mid < len(arr)` holds on every iteration, and `0 <= base < len(arr)`
            // holds after the loop whenever `rem >= 1` held before it.
            TypedExprKind::While { condition, body } => {
                let assigned = assigned_locals(expression);
                if let Some(mono) = match_monobound_while(self.facts, condition, body)
                    && self
                        .mut_locals
                        .get(&mono.base)
                        .is_some_and(|state| state.is_zero)
                    && let Some(rem_state) = self.mut_locals.get(&mono.rem)
                {
                    let arrays: Vec<Target> = rem_state
                        .le_arrays
                        .iter()
                        .filter(|arr| self.facts.length_stable(arr))
                        .cloned()
                        .collect();
                    if !arrays.is_empty() {
                        let rem_ge_one = rem_state.ge_one || self.facts.floor_at(mono.rem, 1);
                        let post_base = rem_ge_one.then(|| {
                            (
                                mono.base,
                                arrays.iter().cloned().collect::<BTreeSet<Target>>(),
                            )
                        });
                        stack.push(Step::LeaveMonobound {
                            assigned: assigned.clone(),
                            post_base,
                        });
                        stack.push(Step::Leave);
                        stack.push(Step::Visit(body));
                        stack.push(Step::EnterMonobound(MonoboundActive {
                            base: mono.base,
                            mid: mono.mid,
                            arrays,
                        }));
                        stack.push(Step::Enter(condition));
                        stack.push(Step::Visit(condition));
                        stack.push(Step::Loop(assigned));
                        return;
                    }
                }
                stack.push(Step::EndLoop(assigned.clone()));
                stack.push(Step::Leave);
                stack.push(Step::Visit(body));
                stack.push(Step::Enter(condition));
                stack.push(Step::Visit(condition));
                stack.push(Step::Loop(assigned));
            }
            TypedExprKind::ForEach(fe) => {
                let assigned = assigned_locals(expression);
                stack.push(Step::EndLoop(assigned.clone()));
                stack.push(Step::Visit(&fe.body));
                stack.push(Step::Loop(assigned));
                stack.push(Step::Visit(&fe.source));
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
                if self.allow_params && self.self_tail.is_some_and(|plan| plan.is_jump(expression))
                {
                    stack.push(Step::CheckSelfTail(expression));
                }
                if vec_capacity_call(self.module, callee, arguments.len()).is_some() {
                    // Check the capacity argument immediately after visiting it so later arguments
                    // cannot mutate locals used in the proof (GB90).
                    for argument in arguments[1..].iter().rev() {
                        stack.push(Step::Visit(argument));
                    }
                    stack.push(Step::CheckNonNegative(&arguments[0]));
                    stack.push(Step::Visit(&arguments[0]));
                    stack.push(Step::Visit(callee));
                } else {
                    stack.extend(expression.children().into_iter().rev().map(Step::Visit));
                }
                if self
                    .site_recorder
                    .as_ref()
                    .is_some_and(|recorder| recorder.specs.contains_key(&address(expression)))
                {
                    stack.push(Step::CheckSite(expression));
                }
            }
            TypedExprKind::Binary(op @ (BinaryOp::And | BinaryOp::Or), left, right) => {
                // Always fork/join so assignments on the short-circuited RHS cannot leak past the
                // operator; keep `Enter(left)` scoped to `self_tail` jumps so existing IR and
                // PR15 D12 `lexer` expectations stay unchanged (GA62).
                let enter_left = self.self_tail.is_some_and(|plan| plan.has_jump_in(right));
                stack.push(Step::Join);
                if enter_left {
                    stack.push(Step::Leave);
                }
                stack.push(Step::Visit(right));
                if enter_left {
                    stack.push(if *op == BinaryOp::And {
                        Step::Enter(left)
                    } else {
                        Step::EnterElse(left)
                    });
                }
                stack.push(Step::Next);
                stack.push(Step::Fork);
                stack.push(Step::Visit(left));
            }
            // Fork before the body so the handler starts from the pre-`try` state invalidated by
            // `body_assigned` (preserving outer condition invalidations without trusting assertions
            // after a potential mid-body throw). When `finally` exists, also meet with the pre-`try`
            // state invalidated by `body_assigned ∪ handler_assigned` to cover mid-handler throws
            // (GA62).
            TypedExprKind::Try(t) => {
                let body_assigned = assigned_locals(&t.body);
                let handler_assigned = assigned_locals(&t.handler);
                let has_finally = t.finally.is_some();
                if let Some(finally) = &t.finally {
                    stack.push(Step::Visit(finally));
                    stack.push(Step::MeetTry);
                }
                stack.push(Step::Join);
                stack.push(Step::Visit(&t.handler));
                stack.push(Step::Invalidate(body_assigned.clone()));
                stack.push(Step::Next);
                stack.push(Step::Visit(&t.body));
                stack.push(Step::Fork);
                if has_finally {
                    let mut both = body_assigned;
                    both.extend(handler_assigned);
                    stack.push(Step::PushTry(both));
                }
            }
            // `select.rs` moves arm bodies into an outer `match`; here each arm evaluates its
            // guard, then meets the guard-false (skip) path with the guard-true (`channel` +
            // `send`) path in source order (GA62).
            TypedExprKind::SelectWait(wait) => {
                for arm in wait.arms.iter().rev() {
                    if let Some(guard) = &arm.guard {
                        stack.push(Step::Join);
                        stack.push(Step::Leave);
                        if let Some(send) = &arm.send {
                            stack.push(Step::Visit(send));
                        }
                        stack.push(Step::Visit(&arm.channel));
                        stack.push(Step::Enter(guard));
                        stack.push(Step::Next);
                        stack.push(Step::Fork);
                        stack.push(Step::Visit(guard));
                    } else {
                        if let Some(send) = &arm.send {
                            stack.push(Step::Visit(send));
                        }
                        stack.push(Step::Visit(&arm.channel));
                    }
                }
            }
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => {
                if self.allow_params && self.self_tail.is_some_and(|plan| plan.is_jump(expression))
                {
                    stack.push(Step::CheckSelfTail(expression));
                }
                stack.push(Step::Visit(callee));
                if vec_capacity_call(self.module, callee, 1) == Some(Builtin::VecWithCapacity) {
                    stack.push(Step::CheckNonNegative(argument));
                }
                stack.push(Step::Visit(argument));
                if self
                    .site_recorder
                    .as_ref()
                    .is_some_and(|recorder| recorder.specs.contains_key(&address(expression)))
                {
                    stack.push(Step::CheckSite(expression));
                }
            }
            TypedExprKind::Closure(..) => {
                stack.extend(expression.children().into_iter().rev().map(Step::Visit));
                if self
                    .site_recorder
                    .as_ref()
                    .is_some_and(|recorder| recorder.specs.contains_key(&address(expression)))
                {
                    stack.push(Step::CheckSite(expression));
                }
            }
            TypedExprKind::Slice { value, start, end } if start.is_some() || end.is_some() => {
                if let Some(counter) = self.slice_proof(value, start.as_deref(), end.as_deref()) {
                    self.accesses.push((address(expression), counter));
                }
                stack.extend(expression.children().into_iter().rev().map(Step::Visit));
            }
            TypedExprKind::Parallel(
                Builtin::ParallelInit | Builtin::ParallelInitWith | Builtin::ParallelInitWithWorker,
                arguments,
            ) if !arguments.is_empty() => {
                for argument in arguments[1..].iter().rev() {
                    stack.push(Step::Visit(argument));
                }
                stack.push(Step::CheckNonNegative(&arguments[0]));
                stack.push(Step::Visit(&arguments[0]));
            }
            // A lambda's body is a function of its own, with facts of its own.
            TypedExprKind::Lambda(..) => {}
            TypedExprKind::Local(id)
                if self.facts.tracked.contains(id) && !self.facts.fixed.contains(id) =>
            {
                let mut state = self.mut_locals.get(id).cloned().unwrap_or_default();
                for window in &self.facts.windows {
                    if window.live && window.base == *id && window.slack >= 1 && !window.counted {
                        state.lt_arrays.insert(window.array.clone());
                    }
                }
                if self.facts.floor_at(*id, 1) {
                    state.ge_one = true;
                }
                self.reads.insert(address(expression), state);
            }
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
        for active in &self.monobound_active {
            arrays.extend(active.arrays.iter().cloned());
        }
        for state in self.mut_locals.values() {
            arrays.extend(state.le_arrays.iter().cloned());
            arrays.extend(state.lt_arrays.iter().cloned());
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
                if let Some(state) = self
                    .reads
                    .get(&address(expr))
                    .or_else(|| self.mut_locals.get(id))
                {
                    let tracked = if strict_required {
                        &state.lt_arrays
                    } else {
                        &state.le_arrays
                    };
                    arrays.extend(tracked.iter().cloned());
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

    /// Whether `expr` is a sum of up to 8 terms, each either a non-negative literal below `2^31` or
    /// the length of a collection whose element occupies at least 1 byte (GB90).
    fn is_non_negative_length_sum(
        module: &CheckedModule,
        expr: &TypedExpr,
        terms: &mut usize,
    ) -> bool {
        if expr.ty != Type::I64 || *terms >= 8 {
            return false;
        }
        match &expr.kind {
            TypedExprKind::Binary(BinaryOp::Add, left, right) => {
                Self::is_non_negative_length_sum(module, left, terms)
                    && Self::is_non_negative_length_sum(module, right, terms)
            }
            TypedExprKind::Int(value) if *value < (1u128 << 31) => {
                *terms += 1;
                true
            }
            _ if Self::is_non_zst_length(module, expr) => {
                *terms += 1;
                true
            }
            _ => false,
        }
    }

    fn is_non_zst_length(module: &CheckedModule, expr: &TypedExpr) -> bool {
        let collection = match &expr.kind {
            TypedExprKind::StringLength(_) => return true,
            TypedExprKind::Length(collection) => collection.as_ref(),
            TypedExprKind::Call(callee, arguments) if arguments.len() == 1 => {
                if !is_collection_length_callee(module, callee) {
                    return false;
                }
                &arguments[0]
            }
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => {
                if !is_collection_length_callee(module, callee) {
                    return false;
                }
                argument.as_ref()
            }
            _ => return false,
        };
        let mut ty = &collection.ty;
        while let Type::Reference(next, _) = ty {
            ty = next;
        }
        match ty {
            Type::String | Type::Utf8String => true,
            Type::Array(elem)
            | Type::List(elem)
            | Type::Vec(elem)
            | Type::FixedArray(elem, _)
            | Type::ArrayView(elem) => crate::llvm::layout_bound(elem, module, true).0 > 0,
            _ => false,
        }
    }

    /// Whether `expr >= 0` is provable at the current program point for any signed integer of at
    /// most 64 bits (PR69 Phase 2).
    fn expr_non_negative(&mut self, expr: &TypedExpr) -> bool {
        match expr.ty {
            Type::Integer(bits, true) if bits <= 64 => {
                if self
                    .facts
                    .interval(self.module, expr)
                    .is_some_and(|values| values.low >= 0)
                {
                    return true;
                }
                expr.ty == Type::I64 && self.expr_ge(expr, 0)
            }
            _ => false,
        }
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
            if let Some(state) = self
                .reads
                .get(&address(expr))
                .or_else(|| self.mut_locals.get(&id))
            {
                if min <= 1 && state.ge_one {
                    return true;
                }
                if min <= 0 && (state.is_zero || state.ge_one || !state.lt_arrays.is_empty()) {
                    return true;
                }
            }
        }
        false
    }

    fn eval_mut_local_state(&mut self, value: &TypedExpr) -> MutLocalState {
        if value.ty != Type::I64 || !assigned_locals(value).is_empty() {
            return MutLocalState::default();
        }
        let is_zero = self.facts.interval(self.module, value) == Some(Interval::point(0));
        let ge_one = self.expr_ge(value, 1);
        let le_arrays: BTreeSet<Target> = self
            .arrays_bounding_expr(value, false, 0)
            .into_iter()
            .collect();
        let lt_arrays: BTreeSet<Target> = self
            .candidate_arrays()
            .into_iter()
            .filter(|arr| self.expr_in_bounds(value, arr, 0))
            .collect();
        MutLocalState {
            is_zero,
            ge_one,
            le_arrays,
            lt_arrays,
        }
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
                    || self
                        .reads
                        .get(&address(expr))
                        .or_else(|| self.mut_locals.get(id))
                        .is_some_and(|state| state.lt_arrays.contains(array))
                    || self.monobound_active.iter().any(|active| {
                        (active.mid == *id || active.base == *id) && active.arrays.contains(array)
                    })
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
                self.branch_in_bounds(condition, then_branch, array, depth + 1, clean, true)
                    && self.branch_in_bounds(condition, else_branch, array, depth + 1, clean, false)
            }
            _ => false,
        }
    }

    /// Checks one branch of an `If` inside `expr_in_bounds`: when `condition` has no assignments,
    /// its facts are entered for the branch, and windows/floors of locals assigned by `branch` are
    /// invalidated for the check so a post-assignment read cannot reuse a pre-assignment fact
    /// (GA68).
    fn branch_in_bounds(
        &mut self,
        condition: &TypedExpr,
        branch: &TypedExpr,
        array: &Target,
        depth: u32,
        clean: bool,
        positive: bool,
    ) -> bool {
        let entered = clean.then(|| {
            if positive {
                self.facts.enter_condition(self.module, condition)
            } else {
                self.facts.enter_else_condition(self.module, condition)
            }
        });
        let mut killed_windows = Vec::new();
        let mut killed_floors = Vec::new();
        if !self.facts.windows.is_empty() || !self.facts.floors.is_empty() {
            let assigned = assigned_locals(branch);
            if !assigned.is_empty() {
                for (i, window) in self.facts.windows.iter_mut().enumerate() {
                    if window.live && assigned.contains(&window.base) {
                        window.live = false;
                        killed_windows.push(i);
                    }
                }
                for (i, floor) in self.facts.floors.iter_mut().enumerate() {
                    if floor.live && assigned.contains(&floor.base) {
                        floor.live = false;
                        killed_floors.push(i);
                    }
                }
            }
        }
        let ok = self.expr_in_bounds(branch, array, depth);
        for i in killed_windows {
            self.facts.windows[i].live = true;
        }
        for i in killed_floors {
            self.facts.floors[i].live = true;
        }
        if let Some(entered) = entered {
            self.facts.leave_condition(entered);
        }
        ok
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
                for active in &self.monobound_active {
                    if active.mid == local.id {
                        for array in &active.arrays {
                            self.facts.guards.push((local.id, array.clone()));
                            self.facts.upper_bounds.push(UpperBound {
                                local: local.id,
                                target: BoundTarget::Length(array.clone()),
                                scale: 1,
                                extra: 1,
                            });
                            bounded_any = true;
                        }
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
            } else if local.mutable && self.facts.tracked.contains(&local.id) {
                let mut_state = self.eval_mut_local_state(value);
                self.mut_locals.insert(local.id, mut_state);
                if self.allow_inductive {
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
        }
        // The rest of the block runs only where the condition held; `Close` ends its facts.
        if let Some(condition) = asserted(self.module, value) {
            let _ = self.enter_condition_facts(condition, true);
        }
    }

    fn record_site(&mut self, expression: &'a TypedExpr) {
        let Some(spec) = self
            .site_recorder
            .as_ref()
            .and_then(|recorder| recorder.specs.get(&address(expression)).cloned())
        else {
            return;
        };
        if !assigned_locals(expression).is_empty() {
            return;
        }
        let Some(args) = entry::site_arg_exprs(self.module, expression, spec.mode) else {
            return;
        };
        let mut recorded = entry::RecordedSite::default();
        for &i in &spec.intervals {
            if let Some(arg) = args.get(i)
                && let Some(iv) = self.facts.interval(self.module, arg)
            {
                recorded.intervals.insert(i, iv);
            }
        }
        for &k in &spec.min_lengths {
            if let Some(arg) = args.get(k) {
                let len = if let Some(target) = self.facts.collection_target(arg) {
                    self.facts.min_length(&target)
                } else {
                    direct_literal_length(arg).unwrap_or(0)
                };
                if len >= 1 {
                    recorded.min_lengths.insert(k, len);
                }
            }
        }
        for &(p, k) in &spec.pairs {
            let (Some(arg_p), Some(arg_k)) = (args.get(p), args.get(k)) else {
                continue;
            };
            if arg_p.ty != Type::I64 || !is_tracked_collection(&arg_k.ty) {
                continue;
            }
            if let Some(target_k) = self.facts.collection_target(arg_k) {
                if self.proves_target(&target_k, arg_p) {
                    recorded.in_bounds.insert((p, k));
                    recorded.upper_bounds.insert((p, k));
                } else if self
                    .arrays_bounding_expr(arg_p, false, 0)
                    .contains(&target_k)
                {
                    recorded.upper_bounds.insert((p, k));
                }
            } else if let Some(len) = direct_literal_length(arg_k)
                && let Some(iv) = self.facts.interval(self.module, arg_p)
            {
                if len > 0 && iv.low >= 0 && iv.high < i128::from(len) {
                    recorded.in_bounds.insert((p, k));
                    recorded.upper_bounds.insert((p, k));
                } else if iv.high <= i128::from(len) {
                    recorded.upper_bounds.insert((p, k));
                }
            }
        }
        if let Some(recorder) = self.site_recorder.as_deref_mut() {
            recorder.recorded.insert(address(expression), recorded);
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

/// What two alternatives leave of the windows, floors, and mutable local facts: live where both
/// are, with the smaller slack and intersected bounds.
fn meet(merged: Option<FlowState>, state: FlowState) -> FlowState {
    let Some(merged) = merged else {
        return state;
    };
    let mut mut_locals = BTreeMap::new();
    for (id, left) in merged.mut_locals {
        if let Some(right) = state.mut_locals.get(&id) {
            let is_zero = left.is_zero && right.is_zero;
            let ge_one = left.ge_one && right.ge_one;
            let le_arrays: BTreeSet<Target> = left
                .le_arrays
                .intersection(&right.le_arrays)
                .cloned()
                .collect();
            let lt_arrays: BTreeSet<Target> = left
                .lt_arrays
                .intersection(&right.lt_arrays)
                .cloned()
                .collect();
            if is_zero || ge_one || !le_arrays.is_empty() || !lt_arrays.is_empty() {
                mut_locals.insert(
                    id,
                    MutLocalState {
                        is_zero,
                        ge_one,
                        le_arrays,
                        lt_arrays,
                    },
                );
            }
        }
    }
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
        mut_locals,
    }
}

/// Recognizes a monobound binary search loop `while rem > C do ...` (`C >= 1`, or `rem >= C` with
/// `C >= 2`) whose body computes `half = rem >>> 1` (or `rem / 2`), `mid = base + half`, updates
/// `base` only to `mid` (or `base`) after `mid` is bound, and ends with the unique assignment
/// `rem = rem - half` without any `continue` that could skip it (PR45).
fn match_monobound_while(
    facts: &RangeFacts,
    condition: &TypedExpr,
    body: &TypedExpr,
) -> Option<MonoboundPattern> {
    if !assigned_locals(condition).is_empty() || has_continue_outside_lambda(body) {
        return None;
    }
    let TypedExprKind::Block { bindings, result } = &body.kind else {
        return None;
    };
    let mut stmts: Vec<(Option<&Local>, &TypedExpr)> = bindings
        .iter()
        .map(|(local, value)| (Some(local), value))
        .collect();
    if !matches!(result.kind, TypedExprKind::Unit) {
        stmts.push((None, result.as_ref()));
    }
    if stmts.len() < 3 {
        return None;
    }
    let last_idx = stmts.len() - 1;
    let last_expr = unwrap_unit_stmt(stmts[last_idx].1);
    let TypedExprKind::Assign(rem_target, rem_rhs) = &last_expr.kind else {
        return None;
    };
    let rem = index_local(rem_target)?;
    if !facts.tracked.contains(&rem) || facts.fixed.contains(&rem) {
        return None;
    }
    let comparisons = extract_condition_comparisons(condition, true);
    let rem_ge_two = comparisons.iter().any(|&(op, lhs, rhs)| match op {
        BinaryOp::Greater => {
            index_local(lhs) == Some(rem) && offset_literal(rhs).is_some_and(|c| c >= 1)
        }
        BinaryOp::GreaterEqual => {
            index_local(lhs) == Some(rem) && offset_literal(rhs).is_some_and(|c| c >= 2)
        }
        BinaryOp::Less => {
            index_local(rhs) == Some(rem) && offset_literal(lhs).is_some_and(|c| c >= 1)
        }
        BinaryOp::LessEqual => {
            index_local(rhs) == Some(rem) && offset_literal(lhs).is_some_and(|c| c >= 2)
        }
        _ => false,
    });
    if !rem_ge_two || count_local_assigns(body, rem) != 1 {
        return None;
    }
    let TypedExprKind::Binary(BinaryOp::Subtract, sub_l, sub_r) = &rem_rhs.kind else {
        return None;
    };
    if index_local(sub_l) != Some(rem) {
        return None;
    }
    let half = index_local(sub_r)?;
    if !facts.fixed.contains(&half) {
        return None;
    }
    let idx_half = (0..last_idx).find(|&i| {
        stmts[i]
            .0
            .is_some_and(|local| local.id == half && is_half_of_rem(stmts[i].1, rem))
    })?;
    for idx_mid in (idx_half + 1)..last_idx {
        let (Some(mid_local), mid_expr) = stmts[idx_mid] else {
            continue;
        };
        let mid = mid_local.id;
        if mid_local.ty != Type::I64 || !facts.fixed.contains(&mid) || mid_expr.ty != Type::I64 {
            continue;
        }
        let TypedExprKind::Binary(BinaryOp::Add, add_l, add_r) = &mid_expr.kind else {
            continue;
        };
        let base = match (index_local(add_l), index_local(add_r)) {
            (Some(b), Some(h)) if h == half => b,
            (Some(h), Some(b)) if h == half => b,
            _ => continue,
        };
        if base == rem || !facts.tracked.contains(&base) || facts.fixed.contains(&base) {
            continue;
        }
        if stmts[..=idx_mid]
            .iter()
            .any(|(_, expr)| count_local_assigns(expr, base) != 0)
        {
            continue;
        }
        if stmts[(idx_mid + 1)..last_idx]
            .iter()
            .all(|(_, expr)| all_base_writes_are_mid(expr, mid, base, rem))
        {
            return Some(MonoboundPattern { base, rem, mid });
        }
    }
    None
}

fn unwrap_unit_stmt(mut expr: &TypedExpr) -> &TypedExpr {
    while let TypedExprKind::Block { bindings, result } = &expr.kind {
        if bindings.len() == 1 && matches!(result.kind, TypedExprKind::Unit) {
            expr = &bindings[0].1;
        } else {
            break;
        }
    }
    expr
}

fn is_half_of_rem(expr: &TypedExpr, rem: usize) -> bool {
    if expr.ty != Type::I64 {
        return false;
    }
    match &expr.kind {
        TypedExprKind::Binary(BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned, lhs, rhs) => {
            index_local(lhs) == Some(rem) && matches!(rhs.kind, TypedExprKind::Int(1))
        }
        TypedExprKind::Binary(BinaryOp::Divide, lhs, rhs) => {
            index_local(lhs) == Some(rem) && offset_literal(rhs) == Some(2)
        }
        _ => false,
    }
}

fn has_continue_outside_lambda(expr: &TypedExpr) -> bool {
    let mut work = vec![expr];
    while let Some(node) = work.pop() {
        match &node.kind {
            TypedExprKind::Lambda(..) => continue,
            TypedExprKind::Continue => return true,
            _ => {}
        }
        work.extend(node.children());
    }
    false
}

fn count_local_assigns(expr: &TypedExpr, target_id: usize) -> usize {
    let mut count = 0;
    let mut work = vec![expr];
    while let Some(node) = work.pop() {
        match &node.kind {
            TypedExprKind::Lambda(..) => continue,
            TypedExprKind::Assign(target, _) if matches!(target.kind, TypedExprKind::Local(id) if id == target_id) =>
            {
                count += 1;
            }
            _ => {}
        }
        work.extend(node.children());
    }
    count
}

fn all_base_writes_are_mid(expr: &TypedExpr, mid: usize, base: usize, rem: usize) -> bool {
    let mut work = vec![expr];
    while let Some(node) = work.pop() {
        match &node.kind {
            TypedExprKind::Lambda(..) => continue,
            TypedExprKind::Assign(target, rhs)
                if matches!(target.kind, TypedExprKind::Local(id) if id == base)
                    && !rhs_is_mid_or_base(rhs, mid, base, rem) =>
            {
                return false;
            }
            _ => {}
        }
        work.extend(node.children());
    }
    true
}

fn rhs_is_mid_or_base(expr: &TypedExpr, mid: usize, base: usize, rem: usize) -> bool {
    if expr.ty != Type::I64 {
        return false;
    }
    match &expr.kind {
        TypedExprKind::Local(id) => *id == mid || *id == base,
        TypedExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            let assigned = assigned_locals(condition);
            !assigned.contains(&base)
                && !assigned.contains(&rem)
                && rhs_is_mid_or_base(then_branch, mid, base, rem)
                && rhs_is_mid_or_base(else_branch, mid, base, rem)
        }
        TypedExprKind::Block { bindings, result } => {
            bindings.iter().all(|(_, v)| {
                let assigned = assigned_locals(v);
                !assigned.contains(&base) && !assigned.contains(&rem)
            }) && rhs_is_mid_or_base(result, mid, base, rem)
        }
        _ => false,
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
