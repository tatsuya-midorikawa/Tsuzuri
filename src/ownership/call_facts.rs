use super::*;

impl StoreFacts {
    pub(in crate::ownership) fn top() -> Self {
        Self {
            top: true,
            ..Self::default()
        }
    }

    pub(in crate::ownership) fn is_empty(&self) -> bool {
        !self.top && self.stores.is_empty() && self.calls.is_empty() && self.hidden.is_empty()
    }

    /// The union of `self` and `other`; whether it grew.
    pub(in crate::ownership) fn join(&mut self, other: &StoreFacts) -> bool {
        if self.top {
            return false;
        }
        if other.top {
            *self = Self::top();
            return true;
        }
        let before = (self.stores.len(), self.calls.len(), self.hidden.len());
        // An entry that either side makes by a store that is no drop is no longer drop-only.
        let drop_only: BTreeSet<(usize, Part, usize)> = self
            .drop_only
            .iter()
            .filter(|entry| !other.stores.contains(entry) || other.drop_only.contains(entry))
            .chain(
                other
                    .drop_only
                    .iter()
                    .filter(|entry| !self.stores.contains(entry)),
            )
            .copied()
            .collect();
        // An entry that either side makes by a store of an exclusive borrow is no longer
        // shared-only.
        let shared_only: BTreeSet<(usize, Part, usize)> = self
            .shared_only
            .iter()
            .filter(|entry| !other.stores.contains(entry) || other.shared_only.contains(entry))
            .chain(
                other
                    .shared_only
                    .iter()
                    .filter(|entry| !self.stores.contains(entry)),
            )
            .copied()
            .collect();
        // As for `shared_only`: an entry that either side makes by a store whose drop order its
        // value does not keep is no longer ordered.
        let ordered: BTreeSet<(usize, Part, usize)> = self
            .ordered
            .iter()
            .filter(|entry| !other.stores.contains(entry) || other.ordered.contains(entry))
            .chain(
                other
                    .ordered
                    .iter()
                    .filter(|entry| !self.stores.contains(entry)),
            )
            .copied()
            .collect();
        let hidden_shared: BTreeSet<(usize, Part)> = self
            .hidden_shared
            .iter()
            .filter(|entry| !other.hidden.contains(entry) || other.hidden_shared.contains(entry))
            .chain(
                other
                    .hidden_shared
                    .iter()
                    .filter(|entry| !self.hidden.contains(entry)),
            )
            .copied()
            .collect();
        let shared_some = self.shared_some.len();
        self.shared_some.extend(other.shared_some.iter().copied());
        let mut paths = false;
        for (parameter, found) in &other.self_paths {
            let known = self.self_paths.entry(*parameter).or_default();
            for path in found {
                paths |= add_self_path(known, path.clone());
            }
        }
        // An entry that a side has without paths stands for the whole target there.
        for (entry, found) in &other.kept_paths {
            let whole = self.stores.contains(&(entry.0, Part::Value, entry.1))
                && !self.kept_paths.contains_key(entry);
            let known = self.kept_paths.entry(*entry).or_default();
            if whole {
                known.insert(Vec::new());
            }
            for path in found {
                paths |= add_self_path(known, path.clone());
            }
        }
        for &(from, part, to) in &other.stores {
            if from != to
                && part == Part::Value
                && !other.kept_paths.contains_key(&(from, to))
                && let Some(known) = self.kept_paths.get_mut(&(from, to))
            {
                paths |= add_self_path(known, Vec::new());
            }
        }
        self.stores.extend(other.stores.iter().copied());
        self.calls.extend(other.calls.iter().cloned());
        self.hidden.extend(other.hidden.iter().copied());
        let narrowed = paths
            || drop_only != self.drop_only
            || shared_some != self.shared_some.len()
            || shared_only != self.shared_only
            || ordered != self.ordered
            || hidden_shared != self.hidden_shared;
        self.drop_only = drop_only;
        self.shared_only = shared_only;
        self.ordered = ordered;
        self.hidden_shared = hidden_shared;
        narrowed || before != (self.stores.len(), self.calls.len(), self.hidden.len())
    }
}

/// A31: how many fields a path of `StoreFacts::self_paths` keeps (a longer one is cut to them, a
/// borrow of a larger part), and how many paths one parameter keeps (more stand for the whole
/// target), so that the facts of recursive functions settle.
pub(in crate::ownership) const SELF_PATH_FIELDS: usize = 4;
pub(in crate::ownership) const SELF_PATHS: usize = 4;

/// A31: adds `path` to the places `paths` of the borrows of a value's own parts
/// (`StoreFacts::self_paths`): cut to `SELF_PATH_FIELDS` fields, left out when a path that it
/// starts with is there, in place of the paths that start with it; more than `SELF_PATHS` paths
/// become the whole value (`[]`). Whether `paths` changed.
pub(in crate::ownership) fn add_self_path(
    paths: &mut BTreeSet<Vec<usize>>,
    mut path: Vec<usize>,
) -> bool {
    path.truncate(SELF_PATH_FIELDS);
    if paths.iter().any(|known| path.starts_with(known)) {
        return false;
    }
    paths.retain(|known| !known.starts_with(&path));
    paths.insert(path);
    if paths.len() > SELF_PATHS {
        paths.clear();
        paths.insert(Vec::new());
    }
    true
}

/// A31: adds `path` to the places `paths` of the parts that an argument borrows
/// (`Source::paths`, `Source::element_paths`) as `add_self_path` does, and gives whether that made
/// a recorded place stand for a larger part: it cut `path`, left it out for a path that it starts
/// with, or put it in place of paths that start with it. Such paths name parts that hold the
/// borrowed places, not those places (`Source::coarse`).
pub(in crate::ownership) fn add_place_path(
    paths: &mut BTreeSet<Vec<usize>>,
    path: Vec<usize>,
) -> bool {
    let coarse = path.len() > SELF_PATH_FIELDS
        || paths
            .iter()
            .any(|known| *known != path && (path.starts_with(known) || known.starts_with(&path)));
    add_self_path(paths, path);
    coarse
}

/// What the bodies of the functions prove about their direct calls: the results that hold no
/// borrow at all (`closed_returns`) and, for the others, the arguments whose loans a result can
/// hold (A28, `parameter_retention`).
pub(in crate::ownership) struct CallFacts {
    pub(in crate::ownership) closed: Vec<bool>,
    /// By function: whether its result can hold each argument's loans. `None` holds them all.
    pub(in crate::ownership) retained: Vec<Option<Box<[bool]>>>,
    /// By function: whether its body, a body that encloses it (that of the function a lambda is
    /// lifted from) or the body of a lambda lifted from it, lends a way to write or hands a value
    /// to code that the analysis does not see (`lending_bodies`).
    pub(in crate::ownership) lending: Lending,
    /// A31: by function, what a complete call of it may store (`store_facts`); empty in the
    /// abstract bodies of the inference, which keep A28's guard instead (`lending_bodies`).
    pub(in crate::ownership) stores: Vec<StoreFacts>,
    /// A31: some `Drop.drop` of the module may store (`store_candidates`), so dropping a value
    /// whose type may run code when it is dropped stores what it holds where it reaches
    /// (`Checker::drop_stores`).
    pub(in crate::ownership) drops_write: bool,
    /// A31: some function of the specialized module stores a value that may hold loans with a
    /// seed builtin (`StoreCandidates::seeded`); without one, no store escapes the checks and the
    /// store facts are not applied at all.
    pub(in crate::ownership) seeded: bool,
    /// A31: by function, whether `joint_facts` revoked the closed result that `closed_returns`
    /// proved: its check returns a loan that a store into a local cell put there, so the same
    /// syntactic proof of a callback's result (`Checker::callback_returns_closed`) fails as well.
    pub(in crate::ownership) revoked: Vec<bool>,
    /// A31: some function value of the module stores what it is given (or what its environment
    /// holds) where its environment reaches (`sink_flags`): a call of a function value that the
    /// check does not see may then store its arguments' loans where the value's loans reach. In a
    /// module without one, no function value does, so such a call stores only where its arguments
    /// reach.
    pub(in crate::ownership) sinks: bool,
    /// A31: one of them owns the cell that it writes (a lambda that captured an
    /// `Arc<Mutex<...>>` by value, a dyn value that stores one): its copies share the cell
    /// without holding a loan, so a store into it reaches every value that may be a copy
    /// (`Checker::store_hidden`).
    pub(in crate::ownership) owned_sinks: bool,
    /// A31: the types (`sink_type`) of the function values that may be such an owner, or may
    /// hold one in their environment (`sink_flags`): a call of a function value of any other type,
    /// with arguments that hide no environment, reaches none.
    pub(in crate::ownership) owned_types: BTreeSet<Type>,
    /// A31: the types (`sink_type`) of the function values that may store into what their
    /// environment reaches, or hold such a value in their environment (`sink_flags`): a call of a
    /// function value of any other type stores nothing where the value's environment reaches, and
    /// a place that holds only function values of other types is no place to store into.
    pub(in crate::ownership) sink_types: BTreeSet<Type>,
    /// GD22: types (`sink_type`) of function values that may pass a borrow of their own local
    /// value, an overwritten target, or a temporary to a callback (and holders thereof).
    pub(in crate::ownership) lend_types: BTreeSet<Type>,
    /// GD22: types (`sink_type`) of function values that may pass a borrow of a lock's contents
    /// to a callback (and holders thereof).
    pub(in crate::ownership) lock_types: BTreeSet<Type>,
    /// A31: the module hands a value that may hold such a function value to code that runs it
    /// later, where no check follows it: the captures of a tzroutine, the item of a channel, an
    /// owned function that a builtin takes (`Routine.go`), the result of an `OnceValue`
    /// initializer, a host function with callbacks, the value of a dyn value without a region.
    /// Those are checked to hold no borrow where they are handed over (A30), which a later store
    /// into the cell that they share would undo, so no borrow may be stored in a hidden
    /// environment at all (`Checker::store_hidden`).
    pub(in crate::ownership) escapes: bool,
    /// A31: some function of the module stores a shared reference that it gets as a parameter
    /// (the reference itself, `Part::Value`, not what its target holds), or stores anything
    /// (`top`): only then may code that the check does not see keep the reference that a read
    /// parameter or an operator lends (`Arg::reference`, `Arg::dying`).
    pub(in crate::ownership) reference_sinks: bool,
    /// A31: the dyn types (`DynType::vtable_key`) that have vtables in the module, and those
    /// whose methods may store or give back a value through which a store may reach
    /// (`sink_flags`): a store through a borrow of a place that holds a dyn value reaches what the
    /// value stores only for those (`Checker::store_target`). A dyn type without vtables counts
    /// as one of them.
    pub(in crate::ownership) dyn_types: BTreeSet<crate::check::DynType>,
    pub(in crate::ownership) dyn_targets: BTreeSet<crate::check::DynType>,
    /// A31: by function, whether the latest `check_facts` pass for its body failed; cleared on
    /// budget exhaustion and asserted all-false when `check_functions_precomputed_with_list_moves`
    /// succeeds (GD62). Callers always apply `stores.top` via `apply_opaque` regardless of this
    /// flag.
    pub(in crate::ownership) failed: Vec<bool>,
    /// A31: by function, what the result of a complete call of it may hold that shares a hidden
    /// environment (`owner_facts`); computed once some function value owns its cell
    /// (`owned_sinks`), empty before (every call then counts as fresh).
    pub(in crate::ownership) owners: Vec<Own>,
    /// A31: the function values whose environment may hold a value with a user `Drop` instance
    /// (`drop_environments`), for the order of the drops at the end of a block
    /// (`Checker::drop_reads`).
    pub(in crate::ownership) drop_environments: DropEnvironments,
    /// A31: the types `T` (`without_views`) of the values that some function of the module keeps
    /// a borrow of a part of in the value itself, through a `ref mut T` or `ref T` parameter
    /// (`self_borrow_types`), each with whether every such function kept it in the drop order of
    /// the value's parts (`StoreFacts::ordered`): code that the check does not see and that gets a
    /// reference to a `T` may do the same (`Checker::apply_opaque`), and only such code. With
    /// `self_borrow_any`, any type, in any order (a function that may store anything,
    /// `StoreFacts::top`).
    pub(in crate::ownership) self_borrow_types: BTreeMap<Type, bool>,
    /// A31: for each type of `self_borrow_types`, the places of the borrowed parts
    /// (`StoreFacts::self_paths`) that those functions kept.
    pub(in crate::ownership) self_borrow_paths: BTreeMap<Type, BTreeSet<Vec<usize>>>,
    pub(in crate::ownership) self_borrow_any: bool,
    /// A34 (`shareparam`): by function and parameter index, whether a complete call returns only
    /// a `Loan::share` of that parameter's block (`fn dup r = Rc.share r`).
    pub(in crate::ownership) share_returns: Vec<Option<Box<[bool]>>>,
    /// GD63 (D): by function and parameter index, whether a complete call returns only a direct
    /// `Loan::share` of that parameter's own `Rc`/`Arc` block (`Checker::direct_shares`), not of a
    /// nested block reached through the parameter.
    pub(in crate::ownership) direct_share_returns: Vec<Option<Box<[bool]>>>,
    /// A37: by function and parameter index, whether a complete call returns loans from a shared
    /// reference parameter only as contents read through its target (`Part::Contents`).
    pub(in crate::ownership) contents_returns: Vec<Option<Box<[bool]>>>,
    /// A52: by function, parameter indices proven to be synchronous, non-escaping, serial
    /// callbacks eligible to capture `ref mut` borrows at call sites.
    pub(in crate::ownership) serial_callbacks: Vec<BTreeSet<usize>>,
    /// PR71 Phase 4: whether any function body calls `Seq.__state`, which type-erases `env` and
    /// `state` inside a `Seq<'a>` box so `Seq.next` must conservatively account for module sinks.
    pub(in crate::ownership) seq_state: bool,
}

impl CallFacts {
    /// A37: whether parameter `index` reaches `function`'s result only as contents behind a
    /// shared reference target (or not at all).
    pub(in crate::ownership) fn returns_contents(&self, function: usize, index: usize) -> bool {
        self.contents_returns
            .get(function)
            .and_then(Option::as_deref)
            .is_some_and(|flags| flags.get(index) == Some(&true))
    }

    /// A34 (`shareparam`): whether parameter `index` reaches `function`'s result only as a shared
    /// block owner (`Loan::share`).
    pub(in crate::ownership) fn returns_share(&self, function: usize, index: usize) -> bool {
        self.share_returns
            .get(function)
            .and_then(Option::as_deref)
            .is_some_and(|shares| shares.get(index) == Some(&true))
    }

    /// GD63 (D): whether parameter `index` reaches `function`'s result only as a direct share of
    /// that parameter's own `Rc`/`Arc` block (`Checker::direct_shares`).
    pub(in crate::ownership) fn returns_direct_share(&self, function: usize, index: usize) -> bool {
        self.direct_share_returns
            .get(function)
            .and_then(Option::as_deref)
            .is_some_and(|shares| shares.get(index) == Some(&true))
    }
    /// A31: whether a store may reach through a dyn value of type `dyn_type` (`dyn_targets`).
    pub(in crate::ownership) fn dyn_target(&self, dyn_type: &crate::check::DynType) -> bool {
        let key = dyn_type.vtable_key();
        !self.dyn_types.contains(&key) || self.dyn_targets.contains(&key)
    }

    /// Whether a complete direct call of `function` passes none of the loans of its argument
    /// `index` to its result.
    pub(in crate::ownership) fn temporary(&self, function: usize, index: usize) -> bool {
        self.retained
            .get(function)
            .and_then(Option::as_deref)
            .is_some_and(|retained| retained.get(index) == Some(&false))
    }

    /// The contract of the body of function `id`, with whether it or a related body lends a way
    /// to write or hands a value that may hold loans to code that the analysis does not see.
    pub(in crate::ownership) fn contract<'a>(
        &self,
        module: &'a CheckedModule,
        id: usize,
    ) -> Contract<'a> {
        Contract {
            lends_mutable: Some(self.lending.no_reads(id)),
            ..Contract::of(&module.functions[id])
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many times `call_facts` ran on this thread (PB08 O4(b)).
    pub(crate) static CALL_FACTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(in crate::ownership) fn call_facts(module: &CheckedModule, infer: bool) -> CallFacts {
    call_facts_with_growth(module, infer, None)
}

pub(in crate::ownership) fn call_facts_with_growth(
    module: &CheckedModule,
    infer: bool,
    growth: Option<&std::cell::RefCell<SettledLoopGrowth>>,
) -> CallFacts {
    #[cfg(test)]
    CALL_FACTS.with(|count| count.set(count.get() + 1));
    let closed = closed_returns(module);
    let lending = lending_bodies(module, infer);
    let joint = joint_facts(module, &closed, &lending, infer, None, growth);
    CallFacts {
        revoked: closed
            .iter()
            .zip(&joint.closed)
            .map(|(proved, kept)| *proved && !*kept)
            .collect(),
        closed: joint.closed,
        retained: joint.retained,
        lending,
        stores: joint.stores,
        drops_write: joint.drops_write,
        seeded: joint.seeded,
        sinks: joint.sinks,
        owned_sinks: joint.owned_sinks,
        owned_types: joint.owned_types,
        sink_types: joint.sink_types,
        lend_types: joint.lend_types,
        lock_types: joint.lock_types,
        escapes: joint.escapes,
        reference_sinks: joint.reference_sinks,
        dyn_types: joint.dyn_types,
        dyn_targets: joint.dyn_targets,
        failed: joint.failed,
        owners: joint.owners,
        drop_environments: joint.drop_environments,
        self_borrow_types: joint.self_borrow_types,
        self_borrow_paths: joint.self_borrow_paths,
        self_borrow_any: joint.self_borrow_any,
        share_returns: joint.share_returns,
        direct_share_returns: joint.direct_share_returns,
        contents_returns: joint.contents_returns,
        serial_callbacks: joint.serial_callbacks,
        seq_state: uses_seq_state(module),
    }
}

fn callback_function_arity(ty: &Type) -> Option<usize> {
    if ty.function_purity() == Some(true) {
        return None;
    }
    match ty {
        Type::Function(params, _) => Some(params.len()),
        Type::Reference(inner, false) if inner.function_purity() != Some(true) => {
            match inner.as_ref() {
                Type::Function(params, _) => Some(params.len()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn expr_mentions_local(expr: &TypedExpr, local_id: usize) -> bool {
    let mut found = false;
    let mut pending = vec![expr];
    while let Some(cur) = pending.pop() {
        match &cur.kind {
            E::Local(id) if *id == local_id => return true,
            E::Lambda(lam) => {
                if lam.captures.iter().any(|c| c.id == local_id) {
                    return true;
                }
                continue;
            }
            _ => {}
        }
        let _ = cur.try_for_each_child(&mut |child| {
            pending.push(child);
            Ok(())
        });
        if found {
            return true;
        }
    }
    let _ = &mut found;
    false
}

fn is_param_ref_expr(mut expr: &TypedExpr, local_id: usize) -> bool {
    loop {
        match &expr.kind {
            E::Local(id) => return *id == local_id,
            E::Dereference(inner)
            | E::ReferenceOperand(inner)
            | E::Borrow(inner, false)
            | E::BorrowOperand(inner)
            | E::Cast(inner) => expr = inner,
            _ => return false,
        }
    }
}

pub(in crate::ownership) fn builtin_serial_callback_arity(
    builtin: crate::check::Builtin,
    index: usize,
) -> Option<usize> {
    if !crate::check::scoped_serial_builtin_callback_params(builtin).contains(&index) {
        return None;
    }
    match builtin.scheme().parameters.get(index)? {
        crate::check::BuiltinType::Function(params, _) => Some(params.len()),
        _ => None,
    }
}

/// Number of arguments passed by user function (or `$builtin` wrapper) `id` to callback slot
/// `index`, or `None` if that slot is not proven synchronous and serial (GA95).
pub(in crate::ownership) fn user_serial_callback_arity(
    module: &CheckedModule,
    serial: &[BTreeSet<usize>],
    id: usize,
    index: usize,
) -> Option<usize> {
    let target = module.functions.get(id)?;
    let slot = target.capture_count + index;
    if !serial[id].contains(&slot) {
        return None;
    }
    if target.module == "$builtin"
        && let E::Call(callee, _) = &target.body.kind
        && let E::Function(crate::check::FunctionRef::Builtin(inst)) = &callee.kind
    {
        return builtin_serial_callback_arity(inst.builtin, index);
    }
    callback_function_arity(&target.parameters.get(slot)?.ty)
}

fn serial_call_slot_arity(
    module: &CheckedModule,
    serial: &[BTreeSet<usize>],
    mut callee: &TypedExpr,
    index: usize,
    total_args: usize,
) -> Option<usize> {
    while let E::Cast(inner) = &callee.kind {
        callee = inner;
    }
    match &callee.kind {
        E::Function(crate::check::FunctionRef::User(cid)) | E::GenericFunction(cid, _) => {
            let target = module.functions.get(*cid)?;
            let arity = target.parameters.len() - target.capture_count;
            (total_args == arity)
                .then(|| user_serial_callback_arity(module, serial, *cid, index))
                .flatten()
        }
        E::Function(crate::check::FunctionRef::Builtin(instance)) => {
            let arity = instance.builtin.scheme().parameters.len();
            (total_args == arity)
                .then(|| builtin_serial_callback_arity(instance.builtin, index))
                .flatten()
        }
        _ => None,
    }
}

fn body_uses_callback_serially(
    module: &CheckedModule,
    serial: &[BTreeSet<usize>],
    expr: &TypedExpr,
    local_id: usize,
    arity: usize,
    approved_closure_slot: Option<usize>,
) -> bool {
    if !expr_mentions_local(expr, local_id) {
        return true;
    }
    match &expr.kind {
        E::Local(_)
        | E::Dereference(_)
        | E::ReferenceOperand(_)
        | E::Borrow(_, false)
        | E::BorrowOperand(_)
            if is_param_ref_expr(expr, local_id) =>
        {
            approved_closure_slot.is_some_and(|args| arity <= args)
        }
        E::Cast(inner) | E::BorrowOperand(inner) => body_uses_callback_serially(
            module,
            serial,
            inner,
            local_id,
            arity,
            approved_closure_slot,
        ),
        E::Closure(cid, captures) => {
            let Some(max_args) = approved_closure_slot else {
                return false;
            };
            if module
                .functions
                .get(*cid)
                .is_none_or(|f| f.parameters.len().saturating_sub(f.capture_count) > max_args)
            {
                return false;
            }
            let matching: Vec<usize> = captures
                .iter()
                .enumerate()
                .filter_map(|(i, cap)| expr_mentions_local(cap, local_id).then_some(i))
                .collect();
            matching.len() == 1 && {
                let idx = matching[0];
                is_param_ref_expr(&captures[idx], local_id) && serial[*cid].contains(&idx)
            }
        }
        E::Lambda(lam) => {
            let Some(max_args) = approved_closure_slot else {
                return false;
            };
            if lam.parameters.len() > max_args
                || lam.owned
                || !lam.recursive.is_empty()
                || matches!(expr.ty, Type::Once(_))
                || expr.ty.function_purity() == Some(true)
            {
                return false;
            }
            if lam.parameters.iter().any(|p| p.id == local_id) {
                return true;
            }
            !lam.captures.iter().any(|c| c.id == local_id)
                || body_uses_callback_serially(module, serial, &lam.body, local_id, arity, None)
        }
        E::Call(callee, arguments) => {
            if let E::Function(crate::check::FunctionRef::Builtin(inst)) = &callee.kind
                && inst.builtin.is_parallel()
            {
                return false;
            }
            if is_param_ref_expr(callee, local_id) {
                return arguments.len() == arity
                    && arguments
                        .iter()
                        .all(|arg| !expr_mentions_local(arg, local_id));
            }
            if expr_mentions_local(callee, local_id) {
                return false;
            }
            let mentioning: Vec<usize> = arguments
                .iter()
                .enumerate()
                .filter_map(|(i, arg)| expr_mentions_local(arg, local_id).then_some(i))
                .collect();
            if mentioning.is_empty() {
                return true;
            }
            if mentioning.len() > 1 {
                return false;
            }
            let idx = mentioning[0];
            let slot_ok = serial_call_slot_arity(module, serial, callee, idx, arguments.len());
            body_uses_callback_serially(module, serial, &arguments[idx], local_id, arity, slot_ok)
        }
        E::Binary(crate::syntax::BinaryOp::Pipe, left, right) => {
            let left_has = expr_mentions_local(left, local_id);
            let right_has = expr_mentions_local(right, local_id);
            if left_has && right_has {
                return false;
            }
            let (callee, prefix) = super::piped_application(right);
            if left_has {
                let slot_ok =
                    serial_call_slot_arity(module, serial, callee, prefix.len(), prefix.len() + 1);
                return body_uses_callback_serially(module, serial, left, local_id, arity, slot_ok);
            }
            if prefix.is_empty() {
                return is_param_ref_expr(right, local_id) && arity == 1;
            }
            if expr_mentions_local(callee, local_id) {
                return false;
            }
            let mentioning: Vec<usize> = prefix
                .iter()
                .enumerate()
                .filter_map(|(i, arg)| expr_mentions_local(arg, local_id).then_some(i))
                .collect();
            if mentioning.len() > 1 {
                return false;
            }
            let idx = mentioning[0];
            let slot_ok = serial_call_slot_arity(module, serial, callee, idx, prefix.len() + 1);
            body_uses_callback_serially(module, serial, &prefix[idx], local_id, arity, slot_ok)
        }
        E::NewArray(length, init) | E::NewList(length, init) => {
            if expr_mentions_local(length, local_id) && expr_mentions_local(init, local_id) {
                return false;
            }
            body_uses_callback_serially(module, serial, length, local_id, arity, None)
                && body_uses_callback_serially(module, serial, init, local_id, arity, Some(1))
        }
        E::RoutineGo(_) | E::HostCall(..) | E::DynDispatch { .. } => false,
        E::Block { bindings, result } => {
            let mut active = local_id;
            for (pos, (local, value)) in bindings.iter().enumerate() {
                if local.id != active && !local.mutable && is_param_ref_expr(value, active) {
                    let rest_mentions_old = bindings[pos + 1..]
                        .iter()
                        .any(|(_, v)| expr_mentions_local(v, active))
                        || expr_mentions_local(result, active);
                    if rest_mentions_old {
                        return false;
                    }
                    active = local.id;
                    continue;
                }
                if !body_uses_callback_serially(module, serial, value, active, arity, None) {
                    return false;
                }
                if local.id == active {
                    return true;
                }
            }
            body_uses_callback_serially(
                module,
                serial,
                result,
                active,
                arity,
                approved_closure_slot,
            )
        }
        _ => {
            let mut ok = true;
            let _ = expr.try_for_each_child(&mut |child| {
                if ok && !body_uses_callback_serially(module, serial, child, local_id, arity, None)
                {
                    ok = false;
                }
                Ok(())
            });
            ok
        }
    }
}

fn expr_has_exclusive_lambda_capture(expr: &TypedExpr) -> bool {
    if let E::Lambda(lam) = &expr.kind
        && lam
            .captures
            .iter()
            .any(|c| matches!(c.ty, Type::Reference(_, true)))
    {
        return true;
    }
    let mut found = false;
    let _ = expr.try_for_each_child(&mut |child| {
        if !found && expr_has_exclusive_lambda_capture(child) {
            found = true;
        }
        Ok(())
    });
    found
}

/// A52: greatest fixed point over the call graph identifying synchronous, non-escaping, serial
/// callback parameters (both lifted capture slots and explicit parameters).
pub(in crate::ownership) fn compute_serial_callbacks(
    module: &CheckedModule,
) -> Vec<BTreeSet<usize>> {
    let count = module.functions.len();
    let has_exclusive_capture = module.functions.iter().any(|func| {
        func.parameters[..func.capture_count]
            .iter()
            .any(|c| matches!(c.ty, Type::Reference(_, true)))
            || (func.module != "$builtin" && expr_has_exclusive_lambda_capture(&func.body))
    });
    if !has_exclusive_capture {
        return vec![BTreeSet::new(); count];
    }
    let mut serial: Vec<BTreeSet<usize>> = (0..count)
        .map(|id| {
            let func = &module.functions[id];
            if func.module == "$builtin" {
                if let E::Call(callee, _) = &func.body.kind
                    && let E::Function(crate::check::FunctionRef::Builtin(inst)) = &callee.kind
                {
                    return crate::check::scoped_serial_builtin_callback_params(inst.builtin)
                        .iter()
                        .copied()
                        .filter(|&idx| {
                            func.parameters
                                .get(idx)
                                .and_then(|p| callback_function_arity(&p.ty))
                                .is_some()
                        })
                        .collect();
                }
                return BTreeSet::new();
            }
            if func.is_once
                || func.owned_captures
                || func.origin.computation_builder
                || (func.module == "IO" && func.name == "thunk")
            {
                return BTreeSet::new();
            }
            func.parameters
                .iter()
                .enumerate()
                .filter_map(|(idx, param)| callback_function_arity(&param.ty).map(|_| idx))
                .collect()
        })
        .collect();
    loop {
        let mut changed = false;
        for id in 0..count {
            let func = &module.functions[id];
            if func.module == "$builtin" || serial[id].is_empty() {
                continue;
            }
            let current: Vec<usize> = serial[id].iter().copied().collect();
            for idx in current {
                let param = &func.parameters[idx];
                let Some(arity) = callback_function_arity(&param.ty) else {
                    serial[id].remove(&idx);
                    changed = true;
                    continue;
                };
                if !body_uses_callback_serially(module, &serial, &func.body, param.id, arity, None)
                {
                    serial[id].remove(&idx);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    serial
}

/// Whether the facts of `parameter_retention` decide the loans of a call result of type `result`:
/// one that may hold borrows only through function environments (and type variables, in the
/// abstract bodies). A result whose type stores a reference keeps the borrows of every argument
/// unless named regions say otherwise: the signature, not the body, is the contract of a reference
/// (`ownership-and-memory/lifetimes.md`), so a caller does not break when the body changes which
/// input it returns. A function type cannot name the borrows of its environment, so only the body
/// can tell which arguments it captures.
pub(in crate::ownership) fn retention_applies(
    result: &Type,
    types: &crate::check::TypeContext<'_>,
) -> bool {
    result.carries_loans(types) && !result.contains_stored_reference(types)
}

/// Whether `parameter_retention` computes the facts of function `id`: not those whose results
/// named regions already decide (A12, A13), the generated functions that apply builtins, tzroutine
/// bodies and `Drop.drop` bodies.
pub(in crate::ownership) fn retention_eligible(module: &CheckedModule, id: usize) -> bool {
    let function = &module.functions[id];
    function.module != "$builtin"
        && !function.is_once
        && !function.parameters.is_empty()
        && function.region_sources.is_none()
        && function.region_slots.is_none()
        && function.callback_contracts.is_empty()
        && !module.user_drops.values().any(|drop| *drop == id)
}

/// The callee and the arguments that the right side of a pipeline, `x |> right`, applies before
/// the piped one: those of `f a` in `x |> f a`, and none for a bare `f` in `x |> f`.
pub(in crate::ownership) fn piped_application(right: &TypedExpr) -> (&TypedExpr, &[TypedExpr]) {
    match &right.kind {
        E::Call(callee, arguments) => (callee, arguments),
        _ => (right, &[]),
    }
}

/// A31: the reference parameters of function `id` one of which its result is, unchanged: its
/// body's result is an immutable parameter of a reference type, or a choice of such parameters
/// (`if`, `match`, the result of a block), as in `pick k x y = if k > 0 then x else y`. The
/// result then points where the argument for one of them does (`Checker::points_at`). `None` for
/// any other body, and for a function whose parameters have region slots.
pub(in crate::ownership) fn returned_parameters(
    module: &CheckedModule,
    id: usize,
) -> Option<BTreeSet<usize>> {
    let function = module.functions.get(id)?;
    if function.region_slots.is_some() || !matches!(function.body.ty, Type::Reference(..)) {
        return None;
    }
    let mut has_return = false;
    let mut scan = vec![&function.body];
    while let Some(node) = scan.pop() {
        match &node.kind {
            E::Lambda(..) => continue,
            E::Return(_) => {
                has_return = true;
                break;
            }
            _ => {
                let _ = node.try_for_each_child(&mut |child| {
                    scan.push(child);
                    Ok(())
                });
            }
        }
    }
    if has_return {
        return None;
    }
    let mut returned = BTreeSet::new();
    let mut pending = vec![&function.body];
    while let Some(expression) = pending.pop() {
        match &expression.kind {
            E::Local(local) => {
                let index = function.parameters.iter().position(|parameter| {
                    parameter.id == *local
                        && !parameter.mutable
                        && matches!(parameter.ty, Type::Reference(..))
                })?;
                returned.insert(index);
            }
            E::If {
                then_branch,
                else_branch,
                ..
            } => {
                pending.push(then_branch);
                pending.push(else_branch);
            }
            E::Match(m) if !m.arms.is_empty() => {
                pending.extend(m.arms.iter().map(|arm| &arm.body));
            }
            E::Block { result, .. } => pending.push(result),
            _ => return None,
        }
    }
    (!returned.is_empty()).then_some(returned)
}

/// The function that a call's callee names directly.
pub(in crate::ownership) fn direct_callee(callee: &TypedExpr) -> Option<usize> {
    match callee.kind {
        E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _) => Some(id),
        _ => None,
    }
}

/// GA35: the function that a call's callee names directly, or the instance function that a call
/// of a class method in an abstract body runs when its receiver type already determines it
/// (`CheckedModule::method_instances`): specialization makes the call a call of that function.
pub(in crate::ownership) fn known_callee(
    module: &CheckedModule,
    callee: &TypedExpr,
) -> Option<usize> {
    match &callee.kind {
        E::Method(method) => module
            .method_instances
            .get(&(method.0, method.1))?
            .get(&method.2)
            .copied(),
        _ => direct_callee(callee),
    }
}

/// A31: the expressions of the known local `id` (`known_functions`), each that is another known
/// local replaced by that local's expressions (`let b = a` after `let a = cross`). `None` when one
/// is a local that is not known, or past `STORE_SUBSTITUTION_DEPTH` locals.
pub(in crate::ownership) fn known_heads<'a>(
    known: &BTreeMap<usize, Vec<&'a TypedExpr>>,
    id: usize,
    depth: usize,
) -> Option<Vec<&'a TypedExpr>> {
    if depth > STORE_SUBSTITUTION_DEPTH {
        return None;
    }
    let mut heads = Vec::new();
    for head in known.get(&id)? {
        match &head.kind {
            E::Local(other) => heads.extend(known_heads(known, *other, depth + 1)?),
            _ => heads.push(*head),
        }
    }
    Some(heads)
}

/// A31: how many more arguments the function value `expression` (one of the expressions of a
/// known local, `known_functions`) takes before its code runs: a named function's parameters, a
/// lifted lambda's beyond its captures, a partial application's beyond its bound arguments (of a
/// named function, or of a known local whose expressions all take the same number). `None` for
/// any other expression.
pub(in crate::ownership) fn known_arity(
    module: &CheckedModule,
    known: &BTreeMap<usize, Vec<&TypedExpr>>,
    expression: &TypedExpr,
    depth: usize,
) -> Option<usize> {
    match &expression.peel_callable_cast().kind {
        E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _) => {
            Some(module.functions[*id].parameters.len())
        }
        E::Closure(id, captures) => module.functions[*id]
            .parameters
            .len()
            .checked_sub(captures.len()),
        E::Call(function, bound) => {
            let function = function.peel_callable_cast();
            let arity = match (&function.kind, direct_callee(function)) {
                (_, Some(id)) => module.functions[id].parameters.len(),
                (E::Local(id), None) if depth <= STORE_SUBSTITUTION_DEPTH => {
                    let heads = known_heads(known, *id, 0)?;
                    let arities: BTreeSet<Option<usize>> = heads
                        .iter()
                        .map(|head| known_arity(module, known, head, depth + 1))
                        .collect();
                    match arities.into_iter().collect::<Vec<_>>().as_slice() {
                        [Some(arity)] => *arity,
                        _ => return None,
                    }
                }
                _ => return None,
            };
            arity.checked_sub(bound.len())
        }
        _ => None,
    }
}

/// A31: whether every expression of the known local `id` (`known_heads`) takes more than `given`
/// arguments (`known_arity`), so that a call of the local with `given` arguments is a partial
/// application, which runs none of them.
pub(in crate::ownership) fn partial_heads(
    module: &CheckedModule,
    known: &BTreeMap<usize, Vec<&TypedExpr>>,
    id: usize,
    given: usize,
) -> bool {
    known_heads(known, id, 0).is_some_and(|heads| {
        heads
            .iter()
            .all(|head| known_arity(module, known, head, 0).is_some_and(|arity| arity > given))
    })
}

/// How many bodies `parameter_retention` may check for each function that it computes, and in
/// all beyond that; past it every result keeps all its arguments' loans, as before A28.
pub(in crate::ownership) const RETENTION_CHECKS_PER_FUNCTION: usize = 8;
pub(in crate::ownership) const RETENTION_EXTRA_CHECKS: usize = 1024;

/// A28: for each function that some complete direct call needs it for, which arguments its result
/// can hold the loans of. The body is checked as any body is, with a loan standing for each
/// parameter's borrows from its caller, and the parameters whose loans reach its result (directly
/// or as the parents of a loan in it) are retained. Signatures alone cannot tell `pass _key f = f`
/// from `keep text = \() -> String.len text`; the specialized bodies can, so each instance of a
/// generic function has its own facts.
///
/// The facts are the least fixed point over the call graph: every argument starts temporary and is
/// raised to retained when a check of the body, under the current facts of its callees, shows that
/// it reaches the result. A recursive call is thus assumed not to retain until its own body shows
/// that it does, which holds by induction on the depth of the calls. A body that fails its check
/// retains everything, as does a parameter that gets no loan in the body although it may hold
/// borrows: one of a type variable, whose borrows the abstract body of a generic function does not
/// see, and one whose borrows can only be in owned functions (`Owned.Function`, or a record,
/// tuple, container or union of them: `carries_loans_beside_owned_functions` is false), which
/// `start_checker` gives no caller loan as A30 has it. The abstract bodies give
/// facts only to the inference of the Copy constraints; the specialized bodies, whose types are
/// concrete, give the facts of the check that accepts or rejects the program.
/// Functions whose results named regions already decide (A12, A13), the generated functions that
/// apply builtins, `Drop.drop` bodies and tzroutine bodies keep all their arguments' loans.
#[cfg(test)]
pub(in crate::ownership) fn parameter_retention(
    module: &CheckedModule,
    closed: &[bool],
    lending: &Lending,
    infer: bool,
) -> Vec<Option<Box<[bool]>>> {
    parameter_retention_within(module, closed, lending, infer, None)
}

/// `parameter_retention` with `budget` checks of bodies in place of the default.
#[cfg(test)]
pub(in crate::ownership) fn parameter_retention_within(
    module: &CheckedModule,
    closed: &[bool],
    lending: &Lending,
    infer: bool,
    budget: Option<usize>,
) -> Vec<Option<Box<[bool]>>> {
    joint_facts(module, closed, lending, infer, budget, None).retained
}

/// What `joint_facts` finds: the closed results that survive the store facts, A28's retention
/// facts and A31's store facts.
pub(in crate::ownership) struct JointFacts {
    pub(in crate::ownership) closed: Vec<bool>,
    pub(in crate::ownership) retained: Vec<Option<Box<[bool]>>>,
    pub(in crate::ownership) stores: Vec<StoreFacts>,
    pub(in crate::ownership) drops_write: bool,
    pub(in crate::ownership) seeded: bool,
    pub(in crate::ownership) sinks: bool,
    pub(in crate::ownership) owned_sinks: bool,
    pub(in crate::ownership) owned_types: BTreeSet<Type>,
    pub(in crate::ownership) sink_types: BTreeSet<Type>,
    pub(in crate::ownership) lend_types: BTreeSet<Type>,
    pub(in crate::ownership) lock_types: BTreeSet<Type>,
    pub(in crate::ownership) escapes: bool,
    pub(in crate::ownership) reference_sinks: bool,
    pub(in crate::ownership) dyn_types: BTreeSet<crate::check::DynType>,
    pub(in crate::ownership) dyn_targets: BTreeSet<crate::check::DynType>,
    pub(in crate::ownership) failed: Vec<bool>,
    pub(in crate::ownership) owners: Vec<Own>,
    pub(in crate::ownership) drop_environments: DropEnvironments,
    pub(in crate::ownership) self_borrow_types: BTreeMap<Type, bool>,
    pub(in crate::ownership) self_borrow_paths: BTreeMap<Type, BTreeSet<Vec<usize>>>,
    pub(in crate::ownership) self_borrow_any: bool,
    pub(in crate::ownership) share_returns: Vec<Option<Box<[bool]>>>,
    pub(in crate::ownership) direct_share_returns: Vec<Option<Box<[bool]>>>,
    pub(in crate::ownership) contents_returns: Vec<Option<Box<[bool]>>>,
    pub(in crate::ownership) serial_callbacks: Vec<BTreeSet<usize>>,
}

/// A31: the builtins that store a value that they get where an exclusive reference that they get
/// reaches: (stored argument, the part of it that is stored, target argument). `Array.write` (which
/// `Array.set`, `Array.fill`, `Array.blit` and the other std functions that write in place call),
/// `SyncMap.__replace` (through the `ref mut` that `RwMutex.with_write` lends), `Vec.push_mut`
/// (whose region slots add the pushed value's loans to the vector's owner only at a direct call,
/// not when a lock or another function calls it) and `Vec.__push_mut` (C23: the std-only A31 seed
/// for polymorphic containers such as `HashMap.insert_mut`) store the value itself (`Part::Value`).
/// `Vec.__extend_slice` and `Vec.__insert_slice` (C14) copy the elements of the
/// shared slice that they get into the vector, so they store what the slice's target holds
/// (`Part::Contents`), not the borrow of the slice: the source stays free once the call returns.
///
/// Every builtin of `Builtin::ALL` whose scheme has a `ref mut` parameter, or that takes a shared
/// reference to a cell and a value, was decided (A28, 8th review; A31):
///
/// - Seeds: the five above.
/// - Store numbers only, so never a loan: `Simd.store` (a lane value: `SimdNumeric` holds only for
///   SIMD vectors of numbers), the `Bytes.store_*` and `Bytes.push_*` words (D18, C16: an unsigned
///   integer), the `Bytes.__write_*_ascii` writers (D20: ASCII byte digits only), the
///   `ByteWriter.__format_f64*` and `ByteWriter.__write_vec_*` formatters (D31: ASCII byte digits
///   only), `Os.__read_into` (E27: writes raw `ubyte` bytes into the caller's slice), and
///   `Atomic.store`, `Atomic.swap`, `Atomic.compare_exchange` and the `Atomic.fetch_*` operations
///   (`AtomicValue` holds only for the integers and `bool`, and a program cannot give a builtin
///   class an instance).
/// - Tracked otherwise: `Channel.send`, `Channel.try_send`, `SendOnly.send`, `SendOnly.try_send`
///   and `DataChannel.send` (the item is checked to hold no borrow, `Checker::sent_item`),
///   `OnceValue.get` (the initializer's result is checked to hold no borrow,
///   `Checker::locked_result`), `WaitGroup.go` and `Context.__after_func` (an `Owned.Function`,
///   which holds no borrow, A30).
/// - Store no loan: `Array.__blit`, `Array.__fill` and `Array.__copy_within` (C13) write only
///   element types that hold no loan and decline the others, which the std loop that runs then
///   writes with `Array.write`.
/// - Store nothing that they get: `Vec.__extend_from_within` (C16: copies elements of the vector
///   into the same vector, whose owner already holds their loans), `Vec.__pop_mut`, `Vec.__clear_mut`,
///   `Vec.__truncate_mut`, `Vec.__reserve_mut` and `Vec.__set_capacity_mut` (C23: shrink or resize the
///   buffer without inserting any external value), `Array.swap_in` (exchanges two
///   elements of the same view),
///   `Array.split_at_mut`, `Array.try_as_fixed_mut`, `Array.sub_fixed_mut`, `Array.at_mut`,
///   `Array.try_at_mut`, `Vec.__view` and `Vec.__at_mut` (return views of what they get),
///   `RwMutex.with_read` (lends a shared reference), `Rc.ptr_eq` and `Arc.ptr_eq` (compare), and
///   `Timer.__reset`,
///   `Ticker.__reset`,
///   `BumpArena.__reset`,
///   `WaitGroup.add`, `Semaphore.acquire`, `Semaphore.try_acquire`, `Semaphore.release`,
///   `Context.__with_timeout` and `Context.__with_deadline` (take integers).
/// - Lend a `ref mut` to a callback and store nothing themselves: `Mutex.with_lock`,
///   `RwMutex.with_write`, `Cond.wait_with` and `Parallel.for_each_chunk`. What the callback
///   stores, it stores with an assignment (tracked), a seed or a call, and its body is a function
///   of the module: the facts of the call run it (`Checker::builtin_stores`).
/// - Run a function value that they get with an input that they get: `Owned.call`, which is a
///   call of the owned function with the input (`Checker::builtin_stores`).
///
/// The builtins that take an array, a vector or a map by value and return the updated one
/// (`Array.__set`, `Array.update`, `Array.swap`, `Vec.push`, ...) store nothing through a reference:
/// their result holds the loans of every argument. Whether a call stores a reference to a temporary
/// argument into a place that outlives the call is checked separately by `checker_body` (GA97).
fn uses_seq_state(module: &CheckedModule) -> bool {
    fn in_expr(expr: &TypedExpr) -> bool {
        if matches!(
            &expr.kind,
            E::Function(crate::check::FunctionRef::Builtin(instance))
                if instance.builtin == crate::check::Builtin::SeqState
        ) {
            return true;
        }
        expr.children().into_iter().any(in_expr)
    }
    module.functions.iter().any(|f| in_expr(&f.body))
}

pub(in crate::ownership) fn store_seed(
    builtin: crate::check::Builtin,
) -> Option<(usize, Part, usize)> {
    use crate::check::Builtin::{
        ArrayWrite, SyncMapReplace, VecExtendSlice, VecInsertSlice, VecPushMut, VecPushMutStd,
        VecPushUnchecked, VecPushWithinStd, VecSetUnchecked,
    };
    match builtin {
        ArrayWrite | VecPushUnchecked | VecSetUnchecked => Some((1, Part::Value, 2)),
        SyncMapReplace | VecPushMut | VecPushMutStd | VecPushWithinStd => Some((0, Part::Value, 1)),
        VecExtendSlice => Some((0, Part::Contents, 1)),
        VecInsertSlice => Some((1, Part::Contents, 2)),
        _ => None,
    }
}

/// A31: the type whose values a seed stores (`store_seed`), from the type of its stored
/// parameter: the parameter's own type, or for `Part::Contents` the target of the reference.
pub(in crate::ownership) fn seed_stored_type(parameter: &Type, part: Part) -> &Type {
    match (part, parameter) {
        (Part::Contents, Type::Reference(target, _)) => target,
        _ => parameter,
    }
}

/// A31: which functions may store, from their bodies alone: `may_store` names a builtin that
/// stores a value that may hold loans (`Array.write`, `SyncMap.__replace`) or runs a callback,
/// calls a function value (or the result of a call given more arguments than the named function
/// has parameters), runs an initializer, a host function with callbacks, or the methods of dyn
/// values, or names a function that may store (the least fixed point over `mentions`). A body that
/// dispatches to a dyn method runs one of the slot functions of the vtables (`dispatch`), and
/// may store anything (`top`) when none takes as many parameters. When some `Drop.drop` may store,
/// a body that holds a value of a type that may run it does too. The other bodies store nothing
/// that may hold loans: their stores are assignments and region contracts, which every check
/// tracks.
///
/// Every store that the check of a body does not track goes through a seed (`store_seed`) whose
/// stored value may hold loans: assignments are tracked, a store through a reference that a body
/// gets needs named regions, which the check of that body enforces, and the code of a function
/// value, a dyn method, a callback or a `Drop.drop` is a body of the module. So a module with no
/// such seed (`seeded` false) has no store facts at all, and none of the rest is needed.
pub(in crate::ownership) struct StoreCandidates {
    pub(in crate::ownership) seeded: bool,
    pub(in crate::ownership) may_store: Vec<bool>,
    pub(in crate::ownership) top: Vec<bool>,
    pub(in crate::ownership) mentions: Vec<BTreeSet<usize>>,
    /// The functions that dispatch a dyn method, with the slot functions of the vtables that
    /// take as many parameters: the dispatch runs one of them, so its facts are their join.
    pub(in crate::ownership) dispatch: BTreeMap<usize, Vec<usize>>,
}

impl StoreCandidates {
    pub(in crate::ownership) fn none(count: usize) -> Self {
        Self {
            seeded: false,
            may_store: vec![false; count],
            top: vec![false; count],
            mentions: vec![BTreeSet::new(); count],
            dispatch: BTreeMap::new(),
        }
    }
}

pub(in crate::ownership) fn store_candidates(
    module: &CheckedModule,
    infer: bool,
) -> StoreCandidates {
    let types = module.types();
    let count = module.functions.len();
    let mut seeded = false;
    let mut may_store = vec![false; count];
    let mut top = vec![false; count];
    let mut mentions = vec![BTreeSet::new(); count];
    // `Owned.call` runs the owned function that it gets, and `Seq.next` the step function that
    // the sequence holds.
    let callback_builtin = |builtin: crate::check::Builtin| {
        matches!(
            builtin,
            crate::check::Builtin::OwnedCall | crate::check::Builtin::SeqNext
        ) || builtin
            .scheme()
            .parameters
            .iter()
            .any(|parameter| matches!(parameter, crate::check::BuiltinType::Function(..)))
    };
    let mut dispatch: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    // In the abstract bodies of the inference a type variable carries no loans: each instance of
    // a generic writer is a function of the specialized module, which has its own facts.
    let stores_loans = |expression: &TypedExpr, index: usize, part: Part| match &expression.ty {
        Type::Function(parameters, _) => parameters.get(index).is_none_or(|stored| {
            let stored = seed_stored_type(stored, part);
            stored.carries_loans(&types) || (!infer && stored.contains_unknown())
        }),
        _ => true,
    };
    // Whether a call of `callee` with `arguments` arguments runs code that is not a complete call
    // of a named function.
    let opaque = |callee: &TypedExpr, arguments: usize| match &callee.kind {
        E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _) => {
            arguments > module.functions[*id].parameters.len()
        }
        E::Function(crate::check::FunctionRef::Builtin(_)) | E::CaseConstructor { .. } => false,
        _ => true,
    };
    for (id, function) in module.functions.iter().enumerate() {
        let mut pending = vec![&function.body];
        while let Some(expression) = pending.pop() {
            match &expression.kind {
                E::Function(crate::check::FunctionRef::User(callee))
                | E::GenericFunction(callee, _)
                | E::Closure(callee, _) => {
                    mentions[id].insert(*callee);
                }
                E::Function(crate::check::FunctionRef::Builtin(instance)) => {
                    let seed = store_seed(instance.builtin)
                        .is_some_and(|(stored, part, _)| stores_loans(expression, stored, part));
                    seeded |= seed;
                    if seed || callback_builtin(instance.builtin) {
                        may_store[id] = true;
                    }
                }
                E::Call(callee, arguments) => may_store[id] |= opaque(callee, arguments.len()),
                E::Binary(BinaryOp::Pipe, _, right) => {
                    let (callee, arguments) = piped_application(right);
                    may_store[id] |= opaque(callee, arguments.len() + 1);
                }
                E::NewArray(..) | E::NewList(..) | E::Parallel(..) => may_store[id] = true,
                E::HostCall(import, _) => may_store[id] |= import.callbacks,
                E::Interpolated(interpolation) => {
                    may_store[id] |= interpolation
                        .holes
                        .iter()
                        .any(|hole| hole.method.as_ref().is_some_and(|method| opaque(method, 1)));
                }
                E::StructuralCompare(_, operands)
                | E::StructuralHash(operands)
                | E::StructuralDisplay(operands) => {
                    may_store[id] |= operands
                        .iter()
                        .any(|operand| types.reaches(&operand.ty, |ty| matches!(ty, Type::Dyn(_))));
                }
                E::DynDispatch { slot, .. } => {
                    // The slot functions take the dispatch's parameters in the same order
                    // (`llvm::dyn_dispatch` passes them on), so their facts are the dispatch's.
                    let targets: BTreeSet<usize> =
                        crate::llvm::concurrency::dyn_dispatch_vtable_key(function)
                            .map(|key| {
                                module
                                    .vtables
                                    .iter()
                                    .filter(|((table_key, _), _)| table_key == &key)
                                    .filter_map(|(_, table)| table.get(*slot as usize).copied())
                                    .collect()
                            })
                            .unwrap_or_default();
                    if targets.is_empty()
                        || targets.iter().any(|&target| {
                            module.functions[target].parameters.len() != function.parameters.len()
                                || matches!(
                                    module.functions[target].body.kind,
                                    E::DynDispatch { .. }
                                )
                        })
                    {
                        top[id] = true;
                    } else {
                        mentions[id].extend(&targets);
                        dispatch.insert(id, targets.into_iter().collect());
                    }
                }
                _ => {}
            }
            expression
                .try_for_each_child(&mut |child| {
                    pending.push(child);
                    Ok(())
                })
                .expect("collecting calls cannot fail");
        }
    }
    let mut mentioned_by = vec![Vec::new(); count];
    for (id, mentioned) in mentions.iter().enumerate() {
        for &callee in mentioned {
            mentioned_by[callee].push(id);
        }
    }
    if !seeded {
        return StoreCandidates::none(count);
    }
    let mut marks: Vec<bool> = (0..count).map(|id| may_store[id] || top[id]).collect();
    close_marks(&mut marks, &mentioned_by);
    // A value whose drop may store stores where it is dropped, with no call in the body: a body
    // that holds a value of a type that may run such a `Drop.drop` (`drop_runs_code`) may store
    // (`Checker::drop_stores`), and so may the bodies that name it.
    if module.user_drops.values().any(|drop| marks[*drop]) {
        let mut runs: BTreeMap<&Type, bool> = BTreeMap::new();
        for (id, function) in module.functions.iter().enumerate() {
            if marks[id] {
                continue;
            }
            let drops = |ty: &'_ Type| -> bool { drop_runs_code(ty, &types) };
            let mut found = function
                .parameters
                .iter()
                .any(|parameter| *runs.entry(&parameter.ty).or_insert_with_key(|ty| drops(ty)));
            let mut pending = vec![&function.body];
            while let Some(expression) = pending.pop() {
                if found {
                    break;
                }
                found = *runs
                    .entry(&expression.ty)
                    .or_insert_with_key(|ty| drops(ty));
                expression
                    .try_for_each_child(&mut |child| {
                        pending.push(child);
                        Ok(())
                    })
                    .expect("collecting types cannot fail");
            }
            marks[id] = found;
        }
        close_marks(&mut marks, &mentioned_by);
    }
    for (id, mark) in marks.into_iter().enumerate() {
        may_store[id] = mark && !top[id];
    }
    StoreCandidates {
        seeded,
        may_store,
        top,
        mentions,
        dispatch,
    }
}

/// A28 and A31: the facts of the calls, the least fixed point over the call graph of A28's
/// retention facts (`parameter_retention`), A31's store facts (`StoreFacts`) and the closed
/// results that survive them. One check of a body under the facts so far gives all three:
///
/// - the retention facts of a function that a complete call needs them for (`callers`), when the
///   body may have them (`Lending::no_facts`);
/// - the store facts of a function that may store (`store_candidates`): what the check stores
///   where a parameter reaches (`Checker::store_external`), and the calls of its function-valued
///   parameters (`Checker::apply_higher`); a body that does not check stores anything (`top`);
/// - whether a closed function (`closed_returns`) that may store and whose result may hold loans
///   still returns no loan: `closed` assumes that a local's loans do not grow after it is bound,
///   and a store into a cell that the local is (`let m = Mutex.create ...` written by a lock's
///   callback) breaks that. A check whose result holds a loan revokes the closed result, which then
///   goes through the retention facts like any other.
///
/// Store facts grow while `contents_returns` refines downward from its conservative initial value
/// (`joint_facts`); a failing check returns only the stores recorded before failure rather than
/// `top`, and `failed` records only the latest check of each body so callers never skip `top`
/// (GD62). A change of a function's facts requeues the functions that name it. The store facts
/// decide three flags of the module
/// (`sink_flags`: whether some function value stores into what its environment reaches, whether
/// one owns the cell that it writes, whether some function keeps a shared reference parameter),
/// which widen what a call of a function value that the check does not see may store; when one
/// rises, every body is checked again under it (they only rise). Past the budget, every function
/// still to check, and every function whose facts were computed from theirs, keeps all its
/// arguments' loans, stores anything and returns what it may (every function that may store,
/// when the flags were not yet the highest). The abstract bodies of the inference (`infer`) have
/// no store facts and no revocation: their type variables carry no loans, and each instance of a
/// generic body is a function of the specialized module, which has them.
pub(in crate::ownership) fn joint_facts(
    module: &CheckedModule,
    closed: &[bool],
    lending: &Lending,
    infer: bool,
    budget: Option<usize>,
    growth: Option<&std::cell::RefCell<SettledLoopGrowth>>,
) -> JointFacts {
    let count = module.functions.len();
    let types = module.types();
    // The complete direct calls whose results may hold loans, and the pipelines that complete one
    // (`f |> pass (ref key)`, and `ref key |> make` into a unary function, which binds no argument
    // before the piped one). A closed callee needs no facts until a check revokes its result.
    let mut callers: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    let mut callees: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (caller, function) in module.functions.iter().enumerate() {
        let mut pending = vec![&function.body];
        while let Some(expression) = pending.pop() {
            let call = match &expression.kind {
                E::Call(callee, arguments) => Some((&**callee, arguments.len())),
                E::Binary(BinaryOp::Pipe, _, right) => {
                    let (callee, arguments) = piped_application(right);
                    Some((callee, arguments.len() + 1))
                }
                _ => None,
            };
            if let Some((callee, arguments)) = call
                && let Some(id) = known_callee(module, callee)
                && retention_eligible(module, id)
                && arguments >= module.functions[id].parameters.len()
                && if arguments == module.functions[id].parameters.len() {
                    retention_applies(&expression.ty, &types)
                } else {
                    retention_applies(
                        &callee
                            .ty
                            .after_arguments(module.functions[id].parameters.len()),
                        &types,
                    )
                }
            {
                callers.entry(id).or_default().insert(caller);
                callees.entry(caller).or_default().insert(id);
            }
            expression
                .try_for_each_child(&mut |child| {
                    pending.push(child);
                    Ok(())
                })
                .expect("collecting calls cannot fail");
        }
    }
    let candidates = if infer {
        StoreCandidates::none(count)
    } else {
        store_candidates(module, false)
    };
    let drops_write = candidates.seeded
        && module
            .user_drops
            .values()
            .any(|drop| candidates.may_store[*drop] || candidates.top[*drop]);
    let mut contents_targets: BTreeSet<usize> = (0..count)
        .filter(|id| {
            let function = &module.functions[*id];
            let result_may_carry = function.signature.result.carries_loans(&types)
                || (infer && function.signature.result.contains_unknown());
            function
                .origin
                .index_method
                .is_some_and(crate::check::IndexMethodKind::is_view)
                || (result_may_carry && function.origin.arithmetic_method)
                || (result_may_carry
                    && function.parameters.iter().any(|parameter| {
                        matches!(
                            &parameter.ty,
                            Type::Reference(target, true)
                                if (target.carries_loans(&types)
                                    || (infer && target.contains_unknown()))
                                    && !target.reaches_exclusive(&types)
                        )
                    }))
        })
        .collect();
    let mut pending_contents: Vec<usize> = contents_targets.iter().copied().collect();
    let mut contents_callees: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    while let Some(caller_id) = pending_contents.pop() {
        let mut exprs = vec![&module.functions[caller_id].body];
        while let Some(expr) = exprs.pop() {
            if let E::Call(callee, _) | E::Binary(BinaryOp::Pipe, _, callee) = &expr.kind
                && let Some(callee_id) = known_callee(module, callee)
            {
                contents_callees
                    .entry(caller_id)
                    .or_default()
                    .insert(callee_id);
                if contents_targets.insert(callee_id) {
                    pending_contents.push(callee_id);
                }
            }
            expr.try_for_each_child(&mut |child| {
                exprs.push(child);
                Ok(())
            })
            .expect("collecting contents callees cannot fail");
        }
    }
    let mut facts = CallFacts {
        closed: closed.to_vec(),
        retained: vec![None; count],
        lending: lending.clone(),
        drops_write,
        seeded: candidates.seeded,
        sinks: false,
        owned_sinks: false,
        owned_types: BTreeSet::new(),
        sink_types: BTreeSet::new(),
        lend_types: BTreeSet::new(),
        lock_types: BTreeSet::new(),
        escapes: false,
        reference_sinks: false,
        dyn_types: module.vtables.keys().map(|(key, _)| key.clone()).collect(),
        dyn_targets: BTreeSet::new(),
        failed: vec![false; count],
        owners: Vec::new(),
        drop_environments: drop_environments(module),
        self_borrow_types: BTreeMap::new(),
        self_borrow_paths: BTreeMap::new(),
        self_borrow_any: false,
        share_returns: vec![None; count],
        direct_share_returns: vec![None; count],
        contents_returns: vec![None; count],
        serial_callbacks: compute_serial_callbacks(module),
        seq_state: uses_seq_state(module),
        revoked: vec![false; count],
        stores: (0..count)
            .map(|id| {
                if candidates.top[id] {
                    StoreFacts::top()
                } else {
                    StoreFacts::default()
                }
            })
            .collect(),
    };
    let initial = |id: usize| -> Box<[bool]> {
        module.functions[id]
            .parameters
            .iter()
            .map(|parameter| {
                // The parameters that may hold borrows but get no loan in the body: those that
                // `start_checker` gives no caller loan (borrows only in owned functions, as A30
                // has it) and type variables of an abstract body.
                (parameter.ty.carries_loans(&types) || parameter.ty.contains_unknown())
                    && !parameter.ty.carries_loans_beside_owned_functions(&types)
            })
            .collect()
    };
    let revocable =
        |id: usize| candidates.may_store[id] && !owned(&module.functions[id].body.ty, module);
    let mut retention: BTreeSet<usize> =
        callers.keys().copied().filter(|id| !closed[*id]).collect();
    for &id in &retention {
        facts.retained[id] = Some(initial(id));
    }
    // A store fact stores where a parameter reaches, or runs a function-valued parameter: a
    // function none of whose parameters a store may reach through (`may_reach_store`: an `i64`, a
    // `ref string`) has no store facts to compute, whatever its body stores into its own locals.
    let storing: Vec<bool> = (0..count)
        .map(|id| {
            candidates.may_store[id]
                && module.functions[id]
                    .parameters
                    .iter()
                    .any(|parameter| may_reach_store(&parameter.ty, &types))
        })
        .collect();
    let checked: BTreeSet<usize> = callers
        .keys()
        .copied()
        .chain(contents_targets.iter().copied())
        .chain((0..count).filter(|id| storing[*id] || (closed[*id] && revocable(*id))))
        .collect();
    // The functions whose checks read the facts of each function.
    let mut dependents: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (&callee, users) in &callers {
        dependents
            .entry(callee)
            .or_default()
            .extend(users.iter().filter(|user| checked.contains(user)));
    }
    for (&caller, used) in &contents_callees {
        for &callee in used {
            if checked.contains(&caller) {
                dependents.entry(callee).or_default().insert(caller);
            }
        }
    }
    for &user in &checked {
        for &callee in &candidates.mentions[user] {
            dependents.entry(callee).or_default().insert(user);
        }
    }
    // A body that drops a value runs a `Drop.drop` without naming it, and reads its facts
    // (`Checker::drop_borrows_self`): every body depends on the facts of every `Drop.drop`.
    if drops_write {
        for drop in module.user_drops.values() {
            dependents
                .entry(*drop)
                .or_default()
                .extend(checked.iter().filter(|user| *user != drop));
        }
    }
    // Callees before their callers, so that a chain without recursion settles in one pass.
    let mut order = Vec::with_capacity(checked.len());
    let mut visited = BTreeSet::new();
    let children = |id: usize| -> Vec<usize> {
        callees
            .get(&id)
            .into_iter()
            .flatten()
            .chain(contents_callees.get(&id).into_iter().flatten())
            .chain(&candidates.mentions[id])
            .copied()
            .filter(|callee| checked.contains(callee))
            .collect::<BTreeSet<usize>>()
            .into_iter()
            .rev()
            .collect()
    };
    for &root in &checked {
        if !visited.insert(root) {
            continue;
        }
        let mut stack = vec![(root, children(root))];
        while let Some((_, next)) = stack.last_mut() {
            match next.pop() {
                Some(child) => {
                    if visited.insert(child) {
                        stack.push((child, children(child)));
                    }
                }
                None => {
                    let (id, _) = stack.pop().expect("the stack is not empty");
                    order.push(id);
                }
            }
        }
    }
    // The functions whose facts the sink flags read (`sink_flags`: the code of the function
    // values that the module makes, and the slot functions of the vtables) and the `Drop.drop`
    // bodies, whose facts every body that drops a value reads, with the functions whose facts
    // theirs come from. They settle first, with the flags, before the other bodies
    // are checked under the flags that result: a large body that calls function values is then
    // checked once rather than once more for each rise of the flags.
    let mut first = if infer || !candidates.seeded {
        BTreeSet::new()
    } else {
        let mut sites = flag_sites(module);
        sites.extend(module.user_drops.values().copied());
        sites
    };
    let mut pending: Vec<usize> = first.iter().copied().collect();
    while let Some(id) = pending.pop() {
        for &callee in callees
            .get(&id)
            .into_iter()
            .flatten()
            .chain(contents_callees.get(&id).into_iter().flatten())
            .chain(&candidates.mentions[id])
        {
            if first.insert(callee) {
                pending.push(callee);
            }
        }
    }
    first.retain(|id| checked.contains(id));
    let mut staged = !first.is_empty() && first.len() < order.len();
    let mut queued: BTreeSet<usize> = order
        .iter()
        .copied()
        .filter(|id| !staged || first.contains(id))
        .collect();
    let mut work: std::collections::VecDeque<usize> = order
        .iter()
        .copied()
        .filter(|id| queued.contains(id))
        .collect();
    let mut budget =
        budget.unwrap_or(checked.len() * RETENTION_CHECKS_PER_FUNCTION + RETENTION_EXTRA_CHECKS);
    let mut exhausted = false;
    // `sink_flags` reads only `StoreFacts`: a failing check returns the stores recorded before it
    // failed rather than `top`, so `top` represents only budget exhaustion or unknown dyn dispatch
    // (GD62). The sink flags widen what checks store, so the fixed point is taken again when they
    // rise; they only rise.
    loop {
        while let Some(id) = work.pop_front() {
            if budget == 0 {
                exhausted = true;
                facts.failed.fill(false);
                // The functions still to check, and every function whose facts were computed from
                // theirs, keep all their arguments' loans, store anything and return what they may.
                // The others were checked under the facts that their callees have now, so they stay a
                // fixed point of their part of the graph.
                let mut unsettled = std::mem::take(&mut queued);
                // The bodies that wait for the functions that the flags read have no facts yet.
                if staged {
                    unsettled.extend(order.iter().copied().filter(|id| !first.contains(id)));
                }
                let mut pending: Vec<usize> = unsettled.iter().copied().collect();
                while let Some(callee) = pending.pop() {
                    for user in dependents.get(&callee).into_iter().flatten() {
                        if unsettled.insert(*user) {
                            pending.push(*user);
                        }
                    }
                }
                for id in unsettled {
                    facts.retained[id] = None;
                    facts.share_returns[id] = None;
                    facts.direct_share_returns[id] = None;
                    facts.contents_returns[id] = None;
                    if candidates.may_store[id] {
                        facts.stores[id] = StoreFacts::top();
                    }
                    if revocable(id) && facts.closed[id] {
                        facts.closed[id] = false;
                        facts.revoked[id] = true;
                    }
                }
                break;
            }
            queued.remove(&id);
            budget -= 1;
            let outcome = check_facts(
                module,
                id,
                infer,
                &facts,
                retention.contains(&id),
                contents_targets.contains(&id),
                storing[id],
                facts.closed[id] && revocable(id),
                growth,
            );
            facts.failed[id] = outcome.failed;
            let mut changed = false;
            if retention.contains(&id) {
                let old = facts.retained[id].as_deref().expect("a computed function");
                let new: Box<[bool]> = match &outcome.retained {
                    Some(found) => old
                        .iter()
                        .zip(found.iter())
                        .map(|(old, new)| *old || *new)
                        .collect(),
                    None => vec![true; old.len()].into_boxed_slice(),
                };
                if *old != *new {
                    facts.retained[id] = Some(new);
                    changed = true;
                }
            }
            if facts.share_returns[id] != outcome.share_returns {
                facts.share_returns[id] = outcome.share_returns;
                changed = true;
            }
            if facts.direct_share_returns[id] != outcome.direct_share_returns {
                facts.direct_share_returns[id] = outcome.direct_share_returns;
                changed = true;
            }
            if contents_targets.contains(&id)
                && facts.contents_returns[id] != outcome.contents_returns
            {
                facts.contents_returns[id] = outcome.contents_returns;
                changed = true;
            }
            if storing[id] {
                changed |= facts.stores[id].join(&outcome.stores);
                // A dyn method's dispatch runs one of the slot functions of the vtables.
                if let Some(targets) = candidates.dispatch.get(&id) {
                    for target in targets {
                        let found = facts.stores[*target].clone();
                        changed |= facts.stores[id].join(&found);
                    }
                }
            }
            if outcome.revoke {
                facts.closed[id] = false;
                facts.revoked[id] = true;
                changed = true;
                // The callers now need the retention facts that the closed result made needless.
                if callers.contains_key(&id) && retention.insert(id) {
                    facts.retained[id] = Some(initial(id));
                    if queued.insert(id) {
                        work.push_back(id);
                    }
                }
            }
            if changed {
                for user in dependents.get(&id).into_iter().flatten() {
                    if (!staged || first.contains(user)) && queued.insert(*user) {
                        work.push_back(*user);
                    }
                }
            }
        }
        if infer || !candidates.seeded {
            break;
        }
        if exhausted {
            // The checks that were made saw the flags of their time: when those were not the
            // highest, every function that may store stores anything.
            if !(facts.sinks && facts.owned_sinks && facts.reference_sinks && facts.escapes) {
                for id in 0..count {
                    if candidates.may_store[id] {
                        facts.stores[id] = StoreFacts::top();
                        facts.retained[id] = None;
                    }
                    if revocable(id) && facts.closed[id] {
                        facts.closed[id] = false;
                        facts.revoked[id] = true;
                    }
                }
                facts.sinks = true;
                facts.owned_sinks = true;
                facts.reference_sinks = true;
                facts.escapes = true;
                facts.self_borrow_any = true;
            }
            if facts.owners.is_empty() {
                facts.owners = owner_facts(module);
            }
            // The facts that stand now (`top` for the unsettled functions) may make more
            // function values owners than the checks saw, and the calls that the settled
            // functions recorded judged their arguments by the types of their time: every
            // argument may now hold an owner or be a place to store into, and every dyn type
            // may be one.
            let found = sink_flags(module, &facts.stores);
            facts.owned_types.extend(found.owned_types);
            facts.sink_types.extend(found.sink_types);
            facts.lend_types.extend(found.lend_types);
            facts.lock_types.extend(found.lock_types);
            for stores in &mut facts.stores {
                if !stores.calls.is_empty() {
                    stores.calls = std::mem::take(&mut stores.calls)
                        .into_iter()
                        .map(|mut call| {
                            for source in &mut call.arguments {
                                source.hides = true;
                                source.target = true;
                            }
                            call
                        })
                        .collect();
                }
            }
            facts.dyn_targets = facts.dyn_types.clone();
            break;
        }
        let found = sink_flags(module, &facts.stores);
        let flags = (
            found.sinks || found.owned || facts.sinks,
            found.owned || facts.owned_sinks,
            found.references || facts.reference_sinks,
        );
        let mut types = std::mem::take(&mut facts.owned_types);
        let known = types.len();
        if flags.1 {
            types.extend(found.owned_types.iter().cloned());
        }
        let escapes = facts.escapes || (flags.1 && found.escapes(module, &types));
        let dyn_known = facts.dyn_targets.len();
        facts.dyn_targets.extend(found.dyn_targets);
        let sinks_known = facts.sink_types.len();
        if flags.0 {
            facts.sink_types.extend(found.sink_types);
        }
        let lends_known = facts.lend_types.len();
        facts.lend_types.extend(found.lend_types);
        let locks_known = facts.lock_types.len();
        facts.lock_types.extend(found.lock_types);
        let self_known = (
            facts.self_borrow_types.clone(),
            facts.self_borrow_paths.clone(),
            facts.self_borrow_any,
        );
        let (self_types, self_paths, self_any) = self_borrow_types(module, &facts.stores);
        for (ty, ordered) in self_types {
            *facts.self_borrow_types.entry(ty).or_insert(true) &= ordered;
        }
        for (ty, paths) in self_paths {
            let known = facts.self_borrow_paths.entry(ty).or_default();
            for path in paths {
                add_self_path(known, path);
            }
        }
        facts.self_borrow_any |= self_any;
        let grew = types.len() != known
            || escapes != facts.escapes
            || facts.dyn_targets.len() != dyn_known
            || facts.sink_types.len() != sinks_known
            || facts.lend_types.len() != lends_known
            || facts.lock_types.len() != locks_known
            || (
                &facts.self_borrow_types,
                &facts.self_borrow_paths,
                facts.self_borrow_any,
            ) != (&self_known.0, &self_known.1, self_known.2);
        facts.owned_types = types;
        facts.escapes = escapes;
        if flags == (facts.sinks, facts.owned_sinks, facts.reference_sinks) && !grew {
            if !staged {
                break;
            }
            // The functions that the flags read have settled: the others now get their checks.
            staged = false;
            for &id in &order {
                if !first.contains(&id) && queued.insert(id) {
                    work.push_back(id);
                }
            }
            continue;
        }
        (facts.sinks, facts.owned_sinks, facts.reference_sinks) = flags;
        if facts.owned_sinks && facts.owners.is_empty() {
            facts.owners = owner_facts(module);
        }
        for &id in &order {
            if (!staged || first.contains(&id)) && queued.insert(id) {
                work.push_back(id);
            }
        }
    }
    JointFacts {
        closed: facts.closed,
        retained: facts.retained,
        stores: facts.stores,
        drops_write,
        seeded: candidates.seeded,
        sinks: facts.sinks,
        owned_sinks: facts.owned_sinks,
        owned_types: facts.owned_types,
        sink_types: facts.sink_types,
        lend_types: facts.lend_types,
        lock_types: facts.lock_types,
        escapes: facts.escapes,
        reference_sinks: facts.reference_sinks,
        dyn_types: facts.dyn_types,
        dyn_targets: facts.dyn_targets,
        failed: facts.failed,
        owners: facts.owners,
        drop_environments: facts.drop_environments,
        self_borrow_types: facts.self_borrow_types,
        self_borrow_paths: facts.self_borrow_paths,
        self_borrow_any: facts.self_borrow_any,
        share_returns: facts.share_returns,
        direct_share_returns: facts.direct_share_returns,
        contents_returns: facts.contents_returns,
        serial_callbacks: facts.serial_callbacks,
    }
}

/// A31: the types `T` (`without_views`) of the values that a function of the module keeps a
/// borrow of a part of in the value itself, through a `ref mut T` parameter (`StoreFacts::
/// shared_some` of an entry `(p, Part::Value, p)`) or a `ref T` one (the entry itself), with
/// whether every such entry is ordered (`StoreFacts::ordered`) and the places of the borrowed
/// parts (`StoreFacts::self_paths`), and whether a function that may store anything
/// (`StoreFacts::top`, representing budget exhaustion or unknown dyn dispatch) may do so for any
/// type (`CallFacts::self_borrow_types`).
#[allow(clippy::type_complexity)]
pub(in crate::ownership) fn self_borrow_types(
    module: &CheckedModule,
    stores: &[StoreFacts],
) -> (
    BTreeMap<Type, bool>,
    BTreeMap<Type, BTreeSet<Vec<usize>>>,
    bool,
) {
    let mut found: BTreeMap<Type, bool> = BTreeMap::new();
    let mut places: BTreeMap<Type, BTreeSet<Vec<usize>>> = BTreeMap::new();
    let mut any = false;
    for (function, facts) in module.functions.iter().zip(stores) {
        let target = |index: usize| match function.parameters.get(index).map(|p| &p.ty) {
            Some(Type::Reference(target, exclusive)) => Some((without_views(target), *exclusive)),
            _ => None,
        };
        if facts.top {
            any |= (0..function.parameters.len()).any(|index| target(index).is_some());
            continue;
        }
        for &(from, part, to) in &facts.stores {
            if from != to || part != Part::Value {
                continue;
            }
            let Some((ty, exclusive)) = target(from) else {
                continue;
            };
            if exclusive && !facts.shared_some.contains(&(from, part, to)) {
                continue;
            }
            let ordered = facts.ordered.contains(&(from, part, to));
            *found.entry(ty.clone()).or_insert(true) &= ordered;
            let known = places.entry(ty).or_default();
            match facts.self_paths.get(&from) {
                Some(paths) => {
                    for path in paths {
                        add_self_path(known, path.clone());
                    }
                }
                None => {
                    add_self_path(known, Vec::new());
                }
            }
        }
    }
    (found, places, any)
}

/// A31: what `sink_flags` finds at one place where a function value is made: whether it is a sink,
/// whether it owns its cell, and the types of the values that hide an environment that it holds.
pub(in crate::ownership) type SinkSite = (bool, bool, Vec<Type>, bool, bool);

/// A31: whether some function value of the module stores into what its environment reaches
/// (`CallFacts::sinks`), and whether one owns the cell that it writes (`CallFacts::owned_sinks`),
/// from the store facts `stores` of the functions and the places where the module makes a
/// function value with an environment:
///
/// - a lifted lambda with its captures and a partial application of a named function with the
///   arguments that it binds (a pipeline that leaves parameters open too): the value is a sink
///   when the facts of its code store into a bound parameter, pass a bound parameter to a call of
///   a function value (which may store there), store in a hidden environment, or are unknown
///   (`top`); it owns its cell when a bound value owns a mutable cell (`owns_mutable_cell`);
/// - a partial application of a builtin that runs a callback (`Mutex.with_lock (ref m)`), whose
///   callback stores where the bound lock reaches;
/// - a call of a function value that this scan does not see (or of the function that a named
///   function returns) whose result is a function: the result may be that value with the
///   arguments bound, so it is a sink when an argument can be stored into or holds a loan, and
///   owns its cell when an argument does;
/// - a builtin that applies a function value it gets to fewer arguments than the value takes
///   (`builtin_partial_applications`: `Owned.call (ref w) cell` with `w` wrapping a named
///   function of two parameters, `List.mapr wr (ref cells)`), whose partial application binds
///   values that the builtin makes from its other arguments: as the call above;
/// - `Dyn.of value`, whose methods get the stored value through the receiver: it owns its cell
///   when the value owns a mutable cell or hides an environment itself.
///
/// A function value that takes more than one argument before its code runs (a lambda
/// `\k f -> ...`, a partial application that leaves two parameters) gives its environment to its
/// partial applications, whatever makes them (`w 0`, `Owned.call (ref w) 0`, the elements of
/// `new [T](1, w)`): their types, the rest of its parameters (`partial_types`), count as its own
/// does, when the module may make a partial application of that type (`partial_results`). A call
/// that runs the code gives what the body returns, whose function values are sites of their own.
///
/// A named function has no environment, and a function value that only calls a captured function
/// value with its own arguments stores where that value's code does, which is a site of its own.
/// So in a module where no site is a sink, a call of any function value stores only where its
/// arguments reach, by induction over the calls that it makes.
///
/// `references` (`CallFacts::reference_sinks`) says that some function stores a shared
/// reference parameter itself, or anything. `owned_types` (`CallFacts::owned_types`) are the types
/// of the function values that own their cell and of those that hold, in their environment, a
/// value that may hold one of them (to a fixed point); `sink_types` (`CallFacts::sink_types`) are
/// those of the sinks and of the function values that hold one in the same way. A bound value that
/// names a function holds nothing. The dyn types whose methods may store or give back a place to
/// store into are `dyn_targets` (`CallFacts::dyn_targets`).
pub(in crate::ownership) fn sink_flags(module: &CheckedModule, stores: &[StoreFacts]) -> SinkFlags {
    let types = module.types();
    // A function keeps a shared reference parameter when it stores the parameter's own loan, or
    // hands a value that holds it (not the reference itself, which the function value gets as a
    // parameter of its own) to a function value, which may store that value.
    let references = module
        .functions
        .iter()
        .zip(stores)
        .any(|(function, facts)| {
            let reference = |from: &usize| {
                matches!(
                    function
                        .parameters
                        .get(*from)
                        .map(|parameter| &parameter.ty),
                    Some(Type::Reference(_, false))
                )
            };
            facts.top
                || facts
                    .stores
                    .iter()
                    .any(|(from, part, _)| *part == Part::Value && reference(from))
                || facts
                    .hidden
                    .iter()
                    .any(|(from, part)| *part == Part::Value && reference(from))
                || facts.calls.iter().any(|call| {
                    call.arguments.iter().any(|source| {
                        !source.lent
                            && source
                                .parameters
                                .iter()
                                .any(|(from, part)| *part == Part::Value && reference(from))
                    })
                })
        });
    let (mut sinks, mut owned) = (false, false);
    // The types of the function values that own the cell that they write, and of those that
    // may hold a function value in their environment, which may be such an owner.
    let mut owned_types = BTreeSet::new();
    // The types of the function values that store into what their environment reaches, and of
    // those that may hold such a value in their environment.
    let mut sink_types = BTreeSet::new();
    let mut lend_types = BTreeSet::new();
    let mut lock_types = BTreeSet::new();
    // The function values that hold values that hide an environment, with the types of those
    // values: such a function value reaches the owners and the sinks that those values reach.
    let mut holders: Vec<(Type, Vec<Type>)> = Vec::new();
    // The types of the values that the module hands to code that runs later (`SinkFlags::escapes`).
    let mut escaping: BTreeSet<Type> = BTreeSet::new();
    // The types of the function values that `Owned.function` wraps, and whether a builtin takes
    // an owned function to run it later.
    let mut wrapped: BTreeSet<Type> = BTreeSet::new();
    let mut takes_owned = false;
    // A bound value that names a function (`plus_one`, or the local that the adapter of a
    // function with other parameter conventions binds it to) has no environment.
    let named = |value: &TypedExpr, locals: &BTreeSet<usize>| match &value.peel_callable_cast().kind
    {
        E::Function(_) | E::GenericFunction(..) => true,
        E::Local(id) => locals.contains(id),
        _ => false,
    };
    let site = |id: usize,
                bound: &mut dyn Iterator<Item = &TypedExpr>,
                locals: &BTreeSet<usize>|
     -> SinkSite {
        let bound: Vec<&TypedExpr> = bound.collect();
        let facts = &stores[id];
        let count = bound.len();
        // A bound value that a call of a function value gets counts when a store may reach through
        // it other than by its own code (`Source::target`), or when the passed value may hold a
        // function value (`Source::ty` satisfies `hides_environment`, or is unknown) and the
        // bound value's type satisfies `may_reach_store_beside_code` (for example a closure created
        // from a captured cell or exclusive reference). A bound function value alone stays excluded
        // here because only its own code stores into its environment, and the holders below carry
        // its type.
        let sink = facts.top
            || !facts.hidden.is_empty()
            || facts.stores.iter().any(|(_, _, to)| *to < count)
            || facts.calls.iter().any(|call| {
                call.arguments.iter().any(|source| {
                    let may_pass_fn = source
                        .ty
                        .as_ref()
                        .is_none_or(|ty| hides_environment(&without_views(ty), &types));
                    source.parameters.iter().any(|(parameter, _)| {
                        *parameter < count
                            && (source.target
                                || (may_pass_fn
                                    && may_reach_store_beside_code(&bound[*parameter].ty, &types)))
                    }) || source.reaches.iter().any(|parameter| *parameter < count)
                })
            });
        let owns = sink
            && (!facts.hidden.is_empty()
                || bound
                    .iter()
                    .any(|value| !named(value, locals) && value.ty.owns_mutable_cell(&types)));
        let held = bound
            .iter()
            .filter(|value| !named(value, locals))
            .map(|value| without_views(&value.ty))
            .filter(|ty| hides_environment(ty, &types))
            .collect();
        let lends = facts.top
            || facts.calls.iter().any(|call| {
                call.arguments
                    .iter()
                    .any(|source| source.local || source.overwritten || source.dying)
            });
        let locks = facts.top
            || facts
                .calls
                .iter()
                .any(|call| call.arguments.iter().any(|source| source.locked));
        (sink, owns, held, lends, locks)
    };
    // A call of a function value that the scan does not see (or of the function that a named
    // function returns) whose result is a function: it may be that function value with the
    // arguments bound, which the rest of its parameters complete, so it is a sink when an argument
    // is a place that a store may reach (`may_reach_store_beside_code`), or hides an environment.
    // An argument that only holds a loan (the `ref i64` that edition 2027 lends to a read
    // parameter) is no place to store into. A builtin that applies a function value it gets to
    // fewer arguments than the value takes (`builtin_partial_applications`) makes such a value
    // with the values that it passes, whose types (`bound`) are given.
    let staged_types = |bound: Vec<Type>, result: &Type| -> SinkSite {
        if !matches!(result, Type::Function(..)) {
            return (false, false, Vec::new(), false, false);
        }
        let held: Vec<Type> = bound
            .iter()
            .filter(|ty| hides_environment(ty, &types))
            .cloned()
            .collect();
        let sink = !held.is_empty()
            || bound
                .iter()
                .any(|ty| may_reach_store_beside_code(ty, &types));
        let owns = sink && bound.iter().any(|ty| ty.owns_mutable_cell(&types));
        (sink, owns, held, false, false)
    };
    let staged = |bound: &mut dyn Iterator<Item = &TypedExpr>, result: &Type| {
        staged_types(
            bound.map(|value| without_views(&value.ty)).collect(),
            result,
        )
    };
    // A function value made at a site, of type `ty`, that takes `arity` arguments before its code
    // runs (`None`: not known): its partial applications hold its environment and have the types
    // of the rest of its parameters (`partial_types`), so they are sinks, owners and holders as it
    // is. `w 0`, `Owned.call (ref w) 0`, `0 |> w` and the elements of `new [T](1, w)` are such
    // applications of `w = mk (...)` with `mk a = \k f -> ...`, whatever applies them.
    // Only the partial applications that the module may make (`partial_results`) count: a value
    // of the type of one that it never makes holds no environment of the site.
    let partials = partial_results(module);
    let mut found =
        |(sink, owns, held, lends, locks): SinkSite, ty: &Type, arity: Option<usize>| {
            sinks |= sink;
            owned |= owns;
            if !sink && !owns && !lends && !locks && held.is_empty() {
                return;
            }
            let made = partial_types(ty, arity)
                .into_iter()
                .filter(|partial| partials.contains(partial));
            for ty in std::iter::once(sink_type(ty)).chain(made) {
                if sink {
                    sink_types.insert(ty.clone());
                }
                if owns {
                    owned_types.insert(ty.clone());
                }
                if lends {
                    lend_types.insert(ty.clone());
                }
                if locks {
                    lock_types.insert(ty.clone());
                }
                if !held.is_empty() {
                    holders.push((ty, held.clone()));
                }
            }
        };
    for function in &module.functions {
        let locals = named_locals(&function.body);
        let mut pending = vec![(&function.body, false)];
        while let Some((expression, is_callee)) = pending.pop() {
            match &expression.kind {
                E::Closure(id, captures) => {
                    let arity = module.functions[*id]
                        .parameters
                        .len()
                        .checked_sub(captures.len());
                    found(
                        site(*id, &mut captures.iter(), &locals),
                        &expression.ty,
                        arity,
                    );
                    if matches!(expression.ty, Type::Once(_)) {
                        escaping.extend(captures.iter().map(|capture| without_views(&capture.ty)));
                    }
                }
                // A send keeps its item and `OnceValue.get` the result of its initializer: the
                // parameter types of the builtin name them. `Owned.function` wraps its argument
                // in a value that the builtins that take an owned function run later
                // (`Routine.go`, `WaitGroup.go`, `Time.after_func`).
                E::Function(func_ref) => {
                    if !is_callee
                        && let crate::check::FunctionRef::User(id) = func_ref
                        && let Some(facts) = stores.get(*id)
                    {
                        let lends = facts.top
                            || facts.calls.iter().any(|call| {
                                call.arguments.iter().any(|source| {
                                    source.local || source.overwritten || source.dying
                                })
                            });
                        let locks = facts.top
                            || facts
                                .calls
                                .iter()
                                .any(|call| call.arguments.iter().any(|source| source.locked));
                        if lends || locks {
                            found(
                                (false, false, Vec::new(), lends, locks),
                                &expression.ty,
                                Some(module.functions[*id].parameters.len()),
                            );
                        }
                    }
                    use crate::check::Builtin::{
                        AnchorCreate, AnchorCreateShared, AnchorUpdate, ChannelSend,
                        ChannelTrySend, DataChannelSend, OnceValueGet, OwnedCall, OwnedFunction,
                        SendOnlySend, SendOnlyTrySend,
                    };
                    let builtin = builtin_called(module, expression);
                    if let (Some(builtin), Type::Function(parameters, _)) =
                        (builtin, &expression.ty)
                    {
                        let kept = match builtin {
                            AnchorCreate | AnchorCreateShared | OnceValueGet => {
                                parameters.types.first().map(without_views)
                            }
                            AnchorUpdate => match parameters.types.first() {
                                Some(Type::Function(_, result)) => Some(without_views(result)),
                                _ => None,
                            },
                            ChannelSend | ChannelTrySend | DataChannelSend | SendOnlySend
                            | SendOnlyTrySend => parameters.types.get(1).map(without_views),
                            _ => None,
                        };
                        if let Some(ty) = kept {
                            escaping.insert(ty);
                        }
                        if builtin == OwnedFunction {
                            wrapped.extend(parameters.types.first().map(without_views));
                        } else if builtin != OwnedCall {
                            takes_owned |= parameters.types.iter().any(|ty| {
                                types.reaches(&without_views(ty), |part| {
                                    part.is_owned_function(&types)
                                })
                            });
                        }
                    }
                }
                E::GenericFunction(id, _) => {
                    if !is_callee && let Some(facts) = stores.get(*id) {
                        let lends = facts.top
                            || facts.calls.iter().any(|call| {
                                call.arguments.iter().any(|source| {
                                    source.local || source.overwritten || source.dying
                                })
                            });
                        let locks = facts.top
                            || facts
                                .calls
                                .iter()
                                .any(|call| call.arguments.iter().any(|source| source.locked));
                        if lends || locks {
                            found(
                                (false, false, Vec::new(), lends, locks),
                                &expression.ty,
                                Some(module.functions[*id].parameters.len()),
                            );
                        }
                    }
                }
                E::SelectWait(wait) => {
                    escaping.extend(wait.arms.iter().map(|arm| without_views(&arm.item)));
                }
                E::HostCall(import, arguments) if import.callbacks => {
                    escaping.extend(arguments.iter().map(|value| without_views(&value.ty)));
                }
                E::Call(callee, arguments) if !arguments.is_empty() => {
                    if let Some(id) = known_callee(module, callee) {
                        let count = module.functions[id].parameters.len();
                        if arguments.len() < count {
                            found(
                                site(id, &mut arguments.iter(), &locals),
                                &expression.ty,
                                Some(count - arguments.len()),
                            );
                        } else if arguments.len() > count {
                            // The function that the call returns binds the arguments beyond.
                            found(
                                staged(&mut arguments[count..].iter(), &expression.ty),
                                &expression.ty,
                                None,
                            );
                        }
                    } else if !matches!(
                        callee.kind,
                        E::Function(crate::check::FunctionRef::Builtin(_))
                            | E::CaseConstructor { .. }
                    ) {
                        found(
                            staged(&mut arguments.iter(), &expression.ty),
                            &expression.ty,
                            None,
                        );
                    } else if let E::Function(crate::check::FunctionRef::Builtin(instance)) =
                        &callee.kind
                    {
                        // The builtin runs the callback with what its other arguments reach (the
                        // contents that a lock lends): the partial application stores into what
                        // it binds only when a store may reach through a bound value.
                        let scheme = instance.builtin.scheme();
                        let locks = matches!(
                            instance.builtin,
                            crate::check::Builtin::MutexWith
                                | crate::check::Builtin::RwMutexWithRead
                                | crate::check::Builtin::RwMutexWithWrite
                                | crate::check::Builtin::CondWaitWith
                        );
                        let reaches_store = arguments
                            .iter()
                            .any(|value| may_reach_store(&value.ty, &types));
                        if arguments.len() < scheme.parameters.len()
                            && (locks
                                || (scheme.parameters.iter().any(|parameter| {
                                    matches!(parameter, crate::check::BuiltinType::Function(..))
                                }) && reaches_store))
                        {
                            found(
                                (reaches_store, false, Vec::new(), false, locks),
                                &expression.ty,
                                scheme.parameters.len().checked_sub(arguments.len()),
                            );
                        }
                        // A dyn value without a region holds no borrow where it is made
                        // (A30), and its type says so wherever it goes afterwards.
                        if owned_dyn_of(callee) {
                            escaping.extend(arguments.iter().map(|value| without_views(&value.ty)));
                        }
                        if instance.builtin == crate::check::Builtin::DynOf
                            && arguments.iter().any(|value| {
                                value.ty.owns_mutable_cell(&types)
                                    || hides_environment(&value.ty, &types)
                            })
                        {
                            found(
                                (true, true, Vec::new(), false, false),
                                &expression.ty,
                                Some(0),
                            );
                        }
                        // A partial application that the builtin makes of a function value that
                        // it gets (`Owned.call (ref w) cell`, `List.mapr wr (ref cells)`) binds
                        // what it passes: a site as a call of an unseen function value is.
                        let all: Vec<&TypedExpr> = arguments.iter().collect();
                        for (applied, bound) in builtin_partial_applications(
                            module,
                            instance.builtin,
                            &all,
                            &expression.ty,
                        ) {
                            found(staged_types(bound, &applied), &applied, None);
                        }
                    }
                }
                E::Parallel(builtin, arguments) => {
                    let all: Vec<&TypedExpr> = arguments.iter().collect();
                    for (applied, bound) in
                        builtin_partial_applications(module, *builtin, &all, &expression.ty)
                    {
                        found(staged_types(bound, &applied), &applied, None);
                    }
                }
                E::Binary(BinaryOp::Pipe, left, right) => {
                    let (callee, arguments) = piped_application(right);
                    if let E::Function(crate::check::FunctionRef::Builtin(instance)) = &callee.kind
                    {
                        let all: Vec<&TypedExpr> = arguments.iter().chain([&**left]).collect();
                        for (applied, bound) in builtin_partial_applications(
                            module,
                            instance.builtin,
                            &all,
                            &expression.ty,
                        ) {
                            found(staged_types(bound, &applied), &applied, None);
                        }
                    }
                    let mut all = arguments.iter().chain([&**left]);
                    match known_callee(module, callee) {
                        Some(id) => {
                            let count = module.functions[id].parameters.len();
                            if arguments.len() + 1 < count {
                                found(
                                    site(id, &mut all, &locals),
                                    &expression.ty,
                                    Some(count - arguments.len() - 1),
                                );
                            } else if arguments.len() + 1 > count {
                                found(staged(&mut all, &expression.ty), &expression.ty, None);
                            }
                        }
                        None if !matches!(
                            callee.kind,
                            E::Function(crate::check::FunctionRef::Builtin(_))
                                | E::CaseConstructor { .. }
                        ) =>
                        {
                            found(staged(&mut all, &expression.ty), &expression.ty, None);
                        }
                        None => {}
                    }
                }
                _ => {}
            }
            if let E::Call(callee, arguments) = &expression.kind
                && !arguments.is_empty()
                && known_callee(module, callee).is_some()
            {
                pending.push((callee, true));
                for argument in arguments {
                    pending.push((argument, false));
                }
                continue;
            }
            if let E::Binary(BinaryOp::Pipe, left, right) = &expression.kind
                && matches!(
                    &right.kind,
                    E::Function(crate::check::FunctionRef::User(_)) | E::GenericFunction(..)
                )
            {
                pending.push((left, false));
                pending.push((right, true));
                continue;
            }
            expression
                .try_for_each_child(&mut |child| {
                    pending.push((child, false));
                    Ok(())
                })
                .expect("collecting function values cannot fail");
        }
    }
    // A function value that holds another in its environment reaches whatever that one does:
    // its type joins those of the owners (and of the sinks) when a value that it holds may hold
    // one of them, until no more do. A closure that captured a `ref` to a record whose cell holds
    // functions of no such type reaches none.
    if (sinks || owned || !lend_types.is_empty() || !lock_types.is_empty()) && !holders.is_empty() {
        let reach = HolderReach::new(&holders, &types);
        if sinks {
            reach.close(&holders, &mut sink_types);
        }
        if owned {
            reach.close(&holders, &mut owned_types);
        }
        if !lend_types.is_empty() {
            reach.close(&holders, &mut lend_types);
        }
        if !lock_types.is_empty() {
            reach.close(&holders, &mut lock_types);
        }
    }
    // Code that gets a dyn value reaches the value that it stores only through the methods of
    // the vtables: a store reaches through it when one of them may store (its facts), or gives
    // back a value through which a store may reach (a reference to a cell inside the value).
    let mut dyn_targets = BTreeSet::new();
    for ((key, _), slots) in &module.vtables {
        if slots.iter().any(|&slot| {
            stores.get(slot).is_none_or(|facts| {
                facts.top
                    || !facts.stores.is_empty()
                    || !facts.calls.is_empty()
                    || !facts.hidden.is_empty()
            }) || module
                .functions
                .get(slot)
                .is_none_or(|function| may_reach_store(&function.body.ty, &types))
        }) {
            dyn_targets.insert(key.clone());
        }
    }
    SinkFlags {
        sinks,
        owned,
        owned_types,
        sink_types,
        lend_types,
        lock_types,
        references,
        escaping,
        wrapped,
        takes_owned,
        dyn_targets,
    }
}

/// A31: the functions whose store facts `sink_flags` reads: the lifted lambdas that the module
/// makes into function values, the named functions that it applies partially (in a call or a
/// pipeline), and the slot functions of the vtables.
pub(in crate::ownership) fn flag_sites(module: &CheckedModule) -> BTreeSet<usize> {
    let mut sites: BTreeSet<usize> = module.vtables.values().flatten().copied().collect();
    for function in &module.functions {
        let mut pending = vec![(&function.body, false)];
        while let Some((expression, is_callee)) = pending.pop() {
            match &expression.kind {
                E::Closure(id, _) => {
                    sites.insert(*id);
                }
                E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _)
                    if !is_callee =>
                {
                    sites.insert(*id);
                }
                E::Call(callee, arguments) => {
                    if let Some(id) = direct_callee(callee)
                        && arguments.len() < module.functions[id].parameters.len()
                    {
                        sites.insert(id);
                    }
                    if !arguments.is_empty() && known_callee(module, callee).is_some() {
                        pending.push((callee, true));
                        for argument in arguments {
                            pending.push((argument, false));
                        }
                        continue;
                    }
                }
                E::Binary(BinaryOp::Pipe, left, right) => {
                    let (callee, arguments) = piped_application(right);
                    if let Some(id) = known_callee(module, callee)
                        && arguments.len() + 1 < module.functions[id].parameters.len()
                    {
                        sites.insert(id);
                    }
                    if matches!(
                        &right.kind,
                        E::Function(crate::check::FunctionRef::User(_)) | E::GenericFunction(..)
                    ) {
                        pending.push((left, false));
                        pending.push((right, true));
                        continue;
                    }
                }
                _ => {}
            }
            expression
                .try_for_each_child(&mut |child| {
                    pending.push((child, false));
                    Ok(())
                })
                .expect("collecting function values cannot fail");
        }
    }
    sites
}

/// A31: the function types of a set of `CallFacts::owned_types` or `CallFacts::sink_types` as
/// `owned_suffix` compares them, as paths of a trie: a type `(p1, ..., pn) -> r` (a `sink_type`,
/// whose result is no function) is the path of its result `r` and then of its parameters from the
/// last to the first. The types that a value of it gives after some of its arguments (`r`,
/// `pn -> r`, ..., the type itself) are the nodes along that path, so whether one of them is in a
/// set costs one lookup of each parameter rather than a copy and a comparison of every suffix.
/// The result and parameter types are numbered once each (`symbols`).
#[derive(Default)]
pub(in crate::ownership) struct SuffixTrie {
    pub(in crate::ownership) symbols: BTreeMap<Type, usize>,
    pub(in crate::ownership) nodes: BTreeMap<(usize, usize), usize>,
}

impl SuffixTrie {
    /// The parent of the nodes of the results.
    pub(in crate::ownership) const ROOT: usize = usize::MAX;

    /// The steps of the path of `ty`: its result, then its parameters from the last.
    pub(in crate::ownership) fn steps(ty: &Type) -> (&Type, &[Type]) {
        match ty {
            Type::Function(parameters, result) => (&**result, &parameters.types[..]),
            _ => (ty, &[]),
        }
    }

    /// The nodes along the path of the `sink_type` `ty`, made when missing: the first is the node of
    /// its result (`owned_suffix` with every argument applied), the last the node of `ty` itself.
    pub(in crate::ownership) fn path(&mut self, ty: &Type) -> Vec<usize> {
        let (result, parameters) = Self::steps(ty);
        let mut path = Vec::with_capacity(parameters.len() + 1);
        let mut node = Self::ROOT;
        for step in std::iter::once(result).chain(parameters.iter().rev()) {
            let next = self.symbols.len();
            let symbol = *self.symbols.entry(step.clone()).or_insert(next);
            let next = self.nodes.len();
            node = *self.nodes.entry((node, symbol)).or_insert(next);
            path.push(node);
        }
        path
    }

    /// The node of the type `ty` itself, when the trie has its whole path. A function type that no
    /// `sink_type` has (pure, with conventions, without parameters or with a function result) is
    /// no suffix of one, and has none.
    pub(in crate::ownership) fn node(&self, ty: &Type) -> Option<usize> {
        if let Type::Function(parameters, result) = ty
            && (parameters.pure
                || !parameters.conventions.is_empty()
                || parameters.types.is_empty()
                || matches!(**result, Type::Function(..)))
        {
            return None;
        }
        let (result, parameters) = Self::steps(ty);
        let mut node = Self::ROOT;
        for step in std::iter::once(result).chain(parameters.iter().rev()) {
            node = *self.nodes.get(&(node, *self.symbols.get(step)?))?;
        }
        Some(node)
    }
}

/// A31: what the values that the holders of `sink_flags` hold reach, for closing a set of types
/// (`CallFacts::owned_types` or `CallFacts::sink_types`) under them: a holder joins the set when a
/// function value that its held values reach (through stored values and references) gives a type
/// of the set after some of its arguments (`owned_suffix`), when they reach a dyn value and the set
/// has a dyn type, or when they reach an `Owned.Function`. The function values are paths of `trie`,
/// and `watchers` lists, for each node, the holders whose function values pass through it, so a
/// holder is looked at again only when a type that it may reach joins the set, rather than every
/// holder after each one that joins (a chain of closures that each capture the one before at a
/// longer type joined one type per pass over all of them).
pub(in crate::ownership) struct HolderReach {
    pub(in crate::ownership) trie: SuffixTrie,
    pub(in crate::ownership) watchers: BTreeMap<usize, Vec<usize>>,
    /// The holders whose held values reach an `Owned.Function`, and those that reach a dyn value.
    pub(in crate::ownership) owned: Vec<usize>,
    pub(in crate::ownership) dynamic: Vec<usize>,
}

impl HolderReach {
    pub(in crate::ownership) fn new(
        holders: &[(Type, Vec<Type>)],
        types: &crate::check::TypeContext<'_>,
    ) -> Self {
        let mut reach = Self {
            trie: SuffixTrie::default(),
            watchers: BTreeMap::new(),
            owned: Vec::new(),
            dynamic: Vec::new(),
        };
        for (index, (_, held)) in holders.iter().enumerate() {
            let functions = std::cell::RefCell::new(Vec::new());
            let (owned, dynamic) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
            for value in held {
                types.reaches(value, |part| {
                    match part {
                        Type::Function(..) => functions.borrow_mut().push(sink_type(part)),
                        Type::Dyn(_) => dynamic.set(true),
                        _ => owned.set(owned.get() || part.is_owned_function(types)),
                    }
                    false
                });
            }
            if owned.get() {
                reach.owned.push(index);
            }
            if dynamic.get() {
                reach.dynamic.push(index);
            }
            for function in functions.into_inner() {
                for node in reach.trie.path(&function) {
                    let watchers = reach.watchers.entry(node).or_default();
                    if watchers.last() != Some(&index) {
                        watchers.push(index);
                    }
                }
            }
        }
        reach
    }

    /// Adds to `set` the types of the holders that reach one of its types, to a fixed point. It
    /// gives how many times it looked at a holder, for the tests of its cost: at most once for
    /// each node that the holder's function values pass through, beside `owned` and `dynamic`.
    pub(in crate::ownership) fn close(
        &self,
        holders: &[(Type, Vec<Type>)],
        set: &mut BTreeSet<Type>,
    ) -> usize {
        let mut looks = 0;
        let mut done = vec![false; holders.len()];
        let mut marked = BTreeSet::new();
        let mut pending: Vec<usize> = self.owned.clone();
        let mut dynamic = false;
        for ty in set.iter() {
            dynamic |= matches!(ty, Type::Dyn(_));
            if let Some(node) = self.trie.node(ty)
                && marked.insert(node)
            {
                pending.extend(self.watchers.get(&node).into_iter().flatten());
            }
        }
        if dynamic {
            pending.extend(&self.dynamic);
        }
        while let Some(index) = pending.pop() {
            looks += 1;
            if std::mem::replace(&mut done[index], true) {
                continue;
            }
            let ty = &holders[index].0;
            if !set.insert(ty.clone()) {
                continue;
            }
            if !dynamic && matches!(ty, Type::Dyn(_)) {
                dynamic = true;
                pending.extend(&self.dynamic);
            }
            if let Some(node) = self.trie.node(ty)
                && marked.insert(node)
            {
                pending.extend(self.watchers.get(&node).into_iter().flatten());
            }
        }
        looks
    }
}

/// A31: the values whose types do not show that dropping them may run a user `Drop.drop`
/// (`drop_environments`, `Checker::drop_reads`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::ownership) struct DropEnvironments {
    /// The types (`sink_type`) of the function values whose environment may hold a value with a
    /// user `Drop` instance: those of the closures and partial applications that bind such a value,
    /// and of those that hold a function value of one of these types (closed under the holders,
    /// `HolderReach`).
    pub(in crate::ownership) functions: BTreeSet<Type>,
    /// A dyn value, an `Owned.Function` or a tzroutine body of the module may hold such a value
    /// (or a function value of one of `functions`, a dyn value or an `Owned.Function`): then every
    /// function value may.
    pub(in crate::ownership) others: bool,
}

/// A31: the function values of `module` whose environment may hold a value with a user `Drop`
/// instance, so that dropping them may run its `Drop.drop` (`DropEnvironments`). A function type
/// does not show its environment, but the module makes every function value that has one: a
/// lifted lambda with its captures, a partial application with its bound arguments, the function
/// that a call returns with the arguments beyond its parameters, `Dyn.of` and `Owned.function`
/// with their argument. A module without a user `Drop` instance has none.
pub(in crate::ownership) fn drop_environments(module: &CheckedModule) -> DropEnvironments {
    let mut found = DropEnvironments::default();
    if module.user_drops.is_empty() {
        return found;
    }
    let types = module.types();
    let mut holders: Vec<(Type, Vec<Type>)> = Vec::new();
    // The values that hide an environment that dyn values, owned functions and tzroutine bodies
    // hold: they decide `others` once `functions` is known.
    let mut others_held: Vec<Type> = Vec::new();
    // The types of the values that a site binds, a bound named function left out (it has no
    // environment).
    let bound_types = |bound: Vec<&TypedExpr>| -> Vec<Type> {
        bound
            .into_iter()
            .filter(|value| {
                !matches!(
                    value.peel_callable_cast().kind,
                    E::Function(_) | E::GenericFunction(..)
                )
            })
            .map(|value| value.ty.clone())
            .collect()
    };
    let mut site = |ty: &Type, bound: Vec<Type>, found: &mut DropEnvironments| {
        let drops = |bound: &Type| bound.drops_some(&types, |part| part.has_user_drop(&types));
        if !matches!(ty, Type::Function(..)) {
            // A dyn value, an `Owned.Function` or a tzroutine body.
            found.others |= bound.iter().any(drops);
            others_held.extend(
                bound
                    .iter()
                    .map(without_views)
                    .filter(|ty| hides_environment(ty, &types)),
            );
            return;
        }
        if bound.iter().any(drops) {
            found.functions.insert(sink_type(ty));
        }
        let held: Vec<Type> = bound
            .iter()
            .map(without_views)
            .filter(|ty| hides_environment(ty, &types))
            .collect();
        if !held.is_empty() {
            holders.push((sink_type(ty), held));
        }
    };
    for function in &module.functions {
        let mut pending = vec![&function.body];
        while let Some(expression) = pending.pop() {
            match &expression.kind {
                E::Closure(_, captures) => {
                    site(
                        &expression.ty,
                        bound_types(captures.iter().collect()),
                        &mut found,
                    );
                }
                E::Call(callee, arguments) if !arguments.is_empty() => {
                    if let Some(id) = known_callee(module, callee) {
                        let count = module.functions[id].parameters.len();
                        if arguments.len() < count {
                            site(
                                &expression.ty,
                                bound_types(arguments.iter().collect()),
                                &mut found,
                            );
                        } else if arguments.len() > count {
                            site(
                                &expression.ty,
                                bound_types(arguments[count..].iter().collect()),
                                &mut found,
                            );
                        }
                    } else if let E::Function(crate::check::FunctionRef::Builtin(instance)) =
                        &callee.kind
                    {
                        use crate::check::Builtin::{DynOf, OwnedFunction};
                        if matches!(instance.builtin, DynOf | OwnedFunction)
                            || arguments.len() < instance.builtin.scheme().parameters.len()
                        {
                            site(
                                &expression.ty,
                                bound_types(arguments.iter().collect()),
                                &mut found,
                            );
                        }
                        // The partial applications that the builtin makes of a function value
                        // that it gets (`builtin_partial_applications`).
                        let all: Vec<&TypedExpr> = arguments.iter().collect();
                        for (applied, bound) in builtin_partial_applications(
                            module,
                            instance.builtin,
                            &all,
                            &expression.ty,
                        ) {
                            site(&applied, bound, &mut found);
                        }
                    } else if !matches!(callee.kind, E::CaseConstructor { .. })
                        && matches!(expression.ty, Type::Function(..))
                    {
                        site(
                            &expression.ty,
                            bound_types(arguments.iter().collect()),
                            &mut found,
                        );
                    }
                }
                E::Binary(BinaryOp::Pipe, left, right)
                    if matches!(expression.ty, Type::Function(..)) =>
                {
                    let (_, arguments) = piped_application(right);
                    site(
                        &expression.ty,
                        bound_types(arguments.iter().chain([&**left]).collect()),
                        &mut found,
                    );
                }
                E::Binary(BinaryOp::Pipe, left, right) => {
                    let (callee, arguments) = piped_application(right);
                    if let E::Function(crate::check::FunctionRef::Builtin(instance)) = &callee.kind
                    {
                        let all: Vec<&TypedExpr> = arguments.iter().chain([&**left]).collect();
                        for (applied, bound) in builtin_partial_applications(
                            module,
                            instance.builtin,
                            &all,
                            &expression.ty,
                        ) {
                            site(&applied, bound, &mut found);
                        }
                    }
                }
                E::Parallel(builtin, arguments) => {
                    let all: Vec<&TypedExpr> = arguments.iter().collect();
                    for (applied, bound) in
                        builtin_partial_applications(module, *builtin, &all, &expression.ty)
                    {
                        site(&applied, bound, &mut found);
                    }
                }
                _ => {}
            }
            expression
                .try_for_each_child(&mut |child| {
                    pending.push(child);
                    Ok(())
                })
                .expect("collecting function values cannot fail");
        }
    }
    if !found.functions.is_empty() && !holders.is_empty() {
        let reach = HolderReach::new(&holders, &types);
        reach.close(&holders, &mut found.functions);
    }
    let functions = &found.functions;
    found.others |= others_held.iter().any(|ty| {
        types.reaches(ty, |part| match part {
            Type::Function(..) => owned_suffix(part, usize::MAX, functions),
            Type::Dyn(_) => true,
            _ => part.is_owned_function(&types),
        })
    });
    found
}

/// A31: how many arguments the function value of `value` takes before its code runs, when its
/// expression shows it: the parameters of a named function, those of a lifted lambda after its
/// captures, the rest of the parameters of a partial application of a named function. `None` for
/// any other value (a local, a parameter, the result of a call).
pub(in crate::ownership) fn shown_arity(
    module: &CheckedModule,
    value: &TypedExpr,
) -> Option<usize> {
    match &value.peel_callable_cast().kind {
        E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _) => {
            Some(module.functions[*id].parameters.len())
        }
        E::Closure(id, captures) => module.functions[*id]
            .parameters
            .len()
            .checked_sub(captures.len()),
        E::Call(callee, arguments) => known_callee(module, callee)
            .and_then(|id| {
                module.functions[id]
                    .parameters
                    .len()
                    .checked_sub(arguments.len())
            })
            .filter(|rest| *rest > 0),
        _ => None,
    }
}

/// A31: the partial applications that a call of the builtin `builtin` with `arguments` (whose
/// type is `result`) may make of a function value that it gets, each with its type (`sink_type`)
/// and the types of the values that it may bind (`sink_flags`, `drop_environments`,
/// `partial_results`). The builtin applies a callback (a parameter of a function type in its
/// scheme) to as many arguments as that type has parameters, made from its other arguments (the
/// elements of a list, a reference to one, the state of a fold, the contents of a lock), and
/// `Owned.call` applies the owned function to its argument. When the function value takes more
/// arguments before its code runs (a named function, a partial application of one or a lambda
/// with more parameters, or a value whose expression does not show it: `shown_arity`), the result
/// is a partial application that holds those values, whose types the other arguments, and the
/// arguments that a partial application of the builtin leaves (the parameters of `result`),
/// reach. A call with more arguments than the builtin takes applies its result to the rest, which
/// may bind them all. A bound named function has no environment.
pub(in crate::ownership) fn builtin_partial_applications(
    module: &CheckedModule,
    builtin: crate::check::Builtin,
    arguments: &[&TypedExpr],
    result: &Type,
) -> Vec<(Type, Vec<Type>)> {
    let scheme = builtin.scheme();
    let named = |value: &TypedExpr| {
        matches!(
            value.peel_callable_cast().kind,
            E::Function(_) | E::GenericFunction(..)
        )
    };
    // The values that the builtin passes to a callback come from its other arguments, and from
    // those that it does not get yet when the call applies it partially.
    let later: Vec<Type> = match result {
        Type::Function(parameters, _) if arguments.len() < scheme.parameters.len() => {
            parameters.types.iter().map(without_views).collect()
        }
        _ => Vec::new(),
    };
    let bound = |skip: Option<usize>| -> Vec<Type> {
        arguments
            .iter()
            .enumerate()
            .filter(|(index, value)| Some(*index) != skip && !named(value))
            .map(|(_, value)| without_views(&value.ty))
            .chain(later.iter().cloned())
            .collect()
    };
    let mut made = Vec::new();
    if matches!(result, Type::Function(..)) {
        if builtin == crate::check::Builtin::OwnedCall && arguments.len() >= 2 {
            made.push((sink_type(result), bound(Some(0))));
        } else if arguments.len() > scheme.parameters.len() {
            made.push((sink_type(result), bound(None)));
        }
    }
    for (index, parameter) in scheme.parameters.iter().enumerate() {
        let (crate::check::BuiltinType::Function(parameters, _), Some(callback)) =
            (parameter, arguments.get(index))
        else {
            continue;
        };
        let count = parameters.len();
        if shown_arity(module, callback).is_some_and(|arity| arity <= count) {
            continue;
        }
        if let Type::Function(types, last) = sink_type(&callback.ty)
            && types.types.len() > count
        {
            let applied = Type::Function(
                std::sync::Arc::new(crate::check::FunctionParameters {
                    types: types.types[count..].to_vec(),
                    conventions: Box::default(),
                    pure: false,
                }),
                last,
            );
            made.push((applied, bound(Some(index))));
        }
    }
    made
}

/// A31: the types (`sink_type`) of the partial applications of function values that `module` may
/// make. A partial application of a function value is made only where something applies the value
/// to fewer arguments than it takes before its code runs:
///
/// - a call or a pipeline of a function value (a local, a parameter, a field, the result of a
///   call, a method), or of the function that a named function or a builtin returns, applied to
///   the arguments beyond its parameters: the call's type, when it is a function;
/// - a builtin that applies a function value it gets (`builtin_partial_applications`);
/// - `new [T](n, f)` and `new [|T|](n, f)`, which apply `f` to an index;
/// - code outside the module that runs a callback that a host import gets (any partial
///   application of the callback's type).
///
/// A partial application of a named function is a site of its own (`sink_flags`). Specialization
/// gives every body its concrete types, so the type of an application is that of the partial
/// application that it may make. `sink_flags` counts the types of the partial applications of a
/// function value made at a site (`partial_types`) only when one of them is here: a value of such
/// a type that the module never makes as a partial application holds no environment of the site.
/// The match over the kinds of expressions names each kind, so a new kind has to say whether it
/// applies a function value.
pub(in crate::ownership) fn partial_results(module: &CheckedModule) -> BTreeSet<Type> {
    let mut made = BTreeSet::new();
    let function_type = |ty: &Type| matches!(ty, Type::Function(..)).then(|| sink_type(ty));
    for function in &module.functions {
        let mut pending = vec![&function.body];
        while let Some(expression) = pending.pop() {
            match &expression.kind {
                E::Call(callee, arguments) => {
                    let all: Vec<&TypedExpr> = arguments.iter().collect();
                    applications(module, expression, callee, &all, &mut made);
                }
                E::Binary(BinaryOp::Pipe, left, right) => {
                    let (callee, arguments) = piped_application(right);
                    let all: Vec<&TypedExpr> = arguments.iter().chain([&**left]).collect();
                    applications(module, expression, callee, &all, &mut made);
                }
                E::Parallel(builtin, arguments) => {
                    let all: Vec<&TypedExpr> = arguments.iter().collect();
                    made.extend(
                        builtin_partial_applications(module, *builtin, &all, &expression.ty)
                            .into_iter()
                            .map(|(applied, _)| applied),
                    );
                }
                E::NewArray(_, initializer) | E::NewList(_, initializer) => {
                    if !shown_arity(module, initializer).is_some_and(|arity| arity <= 1)
                        && let Some(Type::Function(parameters, result)) =
                            function_type(&initializer.ty)
                        && parameters.types.len() > 1
                    {
                        made.insert(Type::Function(
                            std::sync::Arc::new(crate::check::FunctionParameters {
                                types: parameters.types[1..].to_vec(),
                                conventions: Box::default(),
                                pure: false,
                            }),
                            result,
                        ));
                    }
                }
                E::HostCall(import, arguments) => {
                    if import.callbacks {
                        for argument in arguments {
                            if matches!(argument.ty, Type::Function(..)) {
                                made.extend(partial_types(&argument.ty, None));
                            }
                        }
                    }
                }
                // Values, places, control and the values that the module makes: none applies a
                // function value. An operator, an index, a format or a structural comparison of a
                // user type calls its instance's named functions with all their arguments, a
                // tzroutine body takes none, and a `select` runs its arms as a `match`.
                E::Error
                | E::Int(_)
                | E::Float(_)
                | E::Rational(_)
                | E::String(_)
                | E::ByteString(_)
                | E::Bool(_)
                | E::Unit
                | E::Break
                | E::Continue
                | E::Return(_)
                | E::Local(_)
                | E::Static(_)
                | E::Function(_)
                | E::GenericFunction(..)
                | E::Method(..)
                | E::TypeFunction(..)
                | E::GenericInteger(..)
                | E::GenericFloat(_)
                | E::ConstParam(_)
                | E::Unary(..)
                | E::Binary(..)
                | E::Lambda(..)
                | E::Closure(..)
                | E::RoutineGo(_)
                | E::SelectWait(_)
                | E::StructuralCompare(..)
                | E::StructuralHash(_)
                | E::StructuralDisplay(_)
                | E::Interpolated(_)
                | E::If { .. }
                | E::While { .. }
                | E::ForRange(..)
                | E::ForEach(..)
                | E::Match(..)
                | E::Block { .. }
                | E::Record(_)
                | E::RecordUpdate { .. }
                | E::Array(_)
                | E::List(_)
                | E::Tuple(_)
                | E::ListTail(..)
                | E::NewLiteral(_)
                | E::Field(..)
                | E::Index(..)
                | E::Slice { .. }
                | E::Length(_)
                | E::StringLength(_)
                | E::Borrow(..)
                | E::BorrowOperand(_)
                | E::Dereference(_)
                | E::ReferenceOperand(_)
                | E::Assign(..)
                | E::Cast(_)
                | E::SaturatingIndex(_)
                | E::FromEnd { .. }
                | E::CaseConstructor { .. }
                | E::Construct { .. }
                | E::UnionTag(_)
                | E::UnionPayload { .. }
                | E::Checked(_)
                | E::Try(_)
                | E::RaisedException
                | E::Reraise
                | E::DynDispatch { .. } => {}
            }
            expression
                .try_for_each_child(&mut |child| {
                    pending.push(child);
                    Ok(())
                })
                .expect("collecting applications cannot fail");
        }
    }
    made
}

/// A31: the partial applications (`partial_results`) that the call or pipeline `expression` of
/// `callee` with `arguments` may make.
pub(in crate::ownership) fn applications(
    module: &CheckedModule,
    expression: &TypedExpr,
    callee: &TypedExpr,
    arguments: &[&TypedExpr],
    made: &mut BTreeSet<Type>,
) {
    let result = matches!(expression.ty, Type::Function(..)).then(|| sink_type(&expression.ty));
    if let Some(id) = known_callee(module, callee) {
        // A partial application of a named function is a site of its own; the arguments beyond
        // its parameters apply the function that it returns.
        if arguments.len() > module.functions[id].parameters.len() {
            made.extend(result);
        }
    } else if let E::Function(crate::check::FunctionRef::Builtin(instance)) = &callee.kind {
        made.extend(
            builtin_partial_applications(module, instance.builtin, arguments, &expression.ty)
                .into_iter()
                .map(|(applied, _)| applied),
        );
    } else if !matches!(callee.kind, E::CaseConstructor { .. }) {
        made.extend(result);
    }
}

/// A31: the types (`sink_type`) of the partial applications of a function value of type `ty` that
/// takes `arity` arguments before its code runs (`None`: any number up to all its parameters): the
/// rest of its parameters after each number of arguments short of `arity` (`sink_flags`).
pub(in crate::ownership) fn partial_types(ty: &Type, arity: Option<usize>) -> Vec<Type> {
    let Type::Function(parameters, result) = sink_type(ty) else {
        return Vec::new();
    };
    let count = parameters.types.len();
    let given = arity.map_or(count, |arity| arity.min(count));
    (1..given)
        .map(|applied| {
            Type::Function(
                std::sync::Arc::new(crate::check::FunctionParameters {
                    types: parameters.types[applied..].to_vec(),
                    conventions: Box::default(),
                    pure: false,
                }),
                result.clone(),
            )
        })
        .collect()
}

/// A31: the immutable locals of `body` bound to a named function, which has no environment.
pub(in crate::ownership) fn named_locals(body: &TypedExpr) -> BTreeSet<usize> {
    let mut locals = BTreeSet::new();
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        if let E::Block { bindings, .. } = &expression.kind {
            for (local, value) in bindings {
                if !local.mutable
                    && matches!(
                        value.peel_callable_cast().kind,
                        E::Function(_) | E::GenericFunction(..)
                    )
                {
                    locals.insert(local.id);
                }
            }
        }
        expression
            .try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })
            .expect("collecting bindings cannot fail");
    }
    locals
}

/// What `sink_flags` finds.
pub(in crate::ownership) struct SinkFlags {
    pub(in crate::ownership) sinks: bool,
    pub(in crate::ownership) owned: bool,
    pub(in crate::ownership) owned_types: BTreeSet<Type>,
    /// The types (`sink_type`) of the function values that store into what their environment
    /// reaches, and of those that may hold one in their environment (`CallFacts::sink_types`).
    pub(in crate::ownership) sink_types: BTreeSet<Type>,
    pub(in crate::ownership) lend_types: BTreeSet<Type>,
    pub(in crate::ownership) lock_types: BTreeSet<Type>,
    pub(in crate::ownership) references: bool,
    /// The types of the values that the module hands to code that runs later.
    pub(in crate::ownership) escaping: BTreeSet<Type>,
    /// The types of the function values that the module wraps with `Owned.function`.
    pub(in crate::ownership) wrapped: BTreeSet<Type>,
    /// Some builtin of the module takes an owned function, to run it later.
    pub(in crate::ownership) takes_owned: bool,
    /// The dyn types (`DynType::vtable_key`) whose methods may store, or give back a value
    /// through which a store may reach (`CallFacts::dyn_targets`).
    pub(in crate::ownership) dyn_targets: BTreeSet<crate::check::DynType>,
}

impl SinkFlags {
    /// Whether a value that the module hands to code that runs later may hold a function value
    /// of one of the types `owned` (`CallFacts::owned_types`): directly, in a dyn value (when
    /// some dyn type is among them), or in an `Owned.Function` (when `Owned.function` wraps such
    /// a value somewhere), whose types do not show what they store. An owned function that wraps
    /// such a value is itself handed over when a builtin takes one to run it later.
    pub(in crate::ownership) fn escapes(
        &self,
        module: &CheckedModule,
        owned: &BTreeSet<Type>,
    ) -> bool {
        let types = module.types();
        let dynamic = owned.iter().any(|ty| matches!(ty, Type::Dyn(_)));
        let holds = |ty: &Type, wrapped: bool| {
            types.reaches(ty, |part| match part {
                Type::Function(..) => owned.contains(&sink_type(part)),
                Type::Dyn(_) => dynamic,
                _ => wrapped && part.is_owned_function(&types),
            })
        };
        let wrapped = self.wrapped.iter().any(|ty| holds(ty, false));
        (wrapped && self.takes_owned) || self.escaping.iter().any(|ty| holds(ty, wrapped))
    }
}

/// A31: the type `ty` of a function value as `CallFacts::owned_types` compares it: the purity,
/// which a cast changes, is left out, and so are the parameter conventions and the references
/// around a parameter's type (a lambda's read parameter of edition 2027 is `ref (unit -> i64)`
/// where the declared type of a value that holds the lambda says `unit -> i64`); a curried chain
/// is one list of parameters. Two types that a value may have both compare equal, which is what
/// a test of membership needs; a few more compare equal too, which only widens it.
pub(in crate::ownership) fn sink_type(ty: &Type) -> Type {
    match ty {
        Type::Function(parameters, result) => {
            let mut types: Vec<Type> = parameters
                .types
                .iter()
                .map(|parameter| {
                    let mut parameter = parameter;
                    while let Type::Reference(target, _) = parameter {
                        parameter = target;
                    }
                    sink_type(parameter)
                })
                .collect();
            let mut result = sink_type(result);
            while let Type::Function(more, last) = result {
                types.extend(more.types.iter().cloned());
                result = (*last).clone();
            }
            Type::Function(
                std::sync::Arc::new(crate::check::FunctionParameters {
                    types,
                    conventions: Box::default(),
                    pure: false,
                }),
                std::sync::Arc::new(result),
            )
        }
        Type::Reference(target, mutable) => Type::Reference(Box::new(sink_type(target)), *mutable),
        Type::Array(element) | Type::ArrayView(element) => {
            Type::Array(Box::new(sink_type(element)))
        }
        Type::FixedArray(element, length) => {
            Type::FixedArray(Box::new(sink_type(element)), length.clone())
        }
        Type::List(element) => Type::List(Box::new(sink_type(element))),
        Type::Vec(element) => Type::Vec(Box::new(sink_type(element))),
        Type::Shared(element, kind) => Type::Shared(Box::new(sink_type(element)), *kind),
        Type::Tuple(elements) => Type::Tuple(elements.iter().map(sink_type).collect()),
        Type::Record(id, arguments) => Type::Record(*id, arguments.iter().map(sink_type).collect()),
        Type::Union(id, arguments) => Type::Union(*id, arguments.iter().map(sink_type).collect()),
        _ => ty.clone(),
    }
}

/// A31: whether the function type `ty`, or the type of the function that a value of it gives after
/// at most `arguments` arguments, is one of `owned` (`CallFacts::owned_types`, compared as
/// `sink_type` has it).
pub(in crate::ownership) fn owned_suffix(
    ty: &Type,
    arguments: usize,
    owned: &BTreeSet<Type>,
) -> bool {
    let Type::Function(parameters, result) = sink_type(ty) else {
        return owned.contains(&sink_type(ty));
    };
    (0..=arguments.min(parameters.types.len())).any(|applied| {
        let rest = if applied == parameters.types.len() {
            (*result).clone()
        } else {
            Type::Function(
                std::sync::Arc::new(crate::check::FunctionParameters {
                    types: parameters.types[applied..].to_vec(),
                    conventions: Box::default(),
                    pure: false,
                }),
                result.clone(),
            )
        };
        owned.contains(&rest)
    })
}

/// What one check of a body gives `joint_facts`.
pub(in crate::ownership) struct FactsOutcome {
    /// The parameters whose loans the result holds; `None` holds them all.
    pub(in crate::ownership) retained: Option<Box<[bool]>>,
    /// A34 (`shareparam`): parameters that reach the result exclusively via `Loan::share`.
    pub(in crate::ownership) share_returns: Option<Box<[bool]>>,
    /// GD63 (D): parameters whose own `Rc`/`Arc` block is directly returned as a `Loan::share`.
    pub(in crate::ownership) direct_share_returns: Option<Box<[bool]>>,
    /// A37: parameters that reach the result only as contents read through their reference target.
    pub(in crate::ownership) contents_returns: Option<Box<[bool]>>,
    pub(in crate::ownership) stores: StoreFacts,
    /// The closed result is revoked: the result holds a loan.
    pub(in crate::ownership) revoke: bool,
    /// The latest check of the body failed; the program is rejected unless a later iteration
    /// under refined facts succeeds.
    pub(in crate::ownership) failed: bool,
}

/// One check of the body of function `id` under `facts`, for `joint_facts`: the parameters whose
/// loans its result holds (`retention`; `None` when the body does not check, when its result holds
/// a loan of its own locals, or when it lends a way to write or makes an opaque call,
/// `lending_bodies`), its store facts (`stores`; when the body fails, only the stores recorded
/// before failure rather than `top`, GD62), and whether its result holds a loan (`revocable`).
#[allow(clippy::too_many_arguments)]
pub(in crate::ownership) fn check_facts(
    module: &CheckedModule,
    id: usize,
    infer: bool,
    facts: &CallFacts,
    retention: bool,
    contents: bool,
    stores: bool,
    revocable: bool,
    growth: Option<&std::cell::RefCell<SettledLoopGrowth>>,
) -> FactsOutcome {
    let function = &module.functions[id];
    let types = module.types();
    let retention = retention && !facts.lending.no_facts(id);
    let shared_contents = contents && !facts.lending.no_reads(id);
    let mut_contents = contents
        && function.parameters.iter().any(|parameter| {
            matches!(
                &parameter.ty,
                Type::Reference(target, true)
                    if (target.carries_loans(&types) || (infer && target.contains_unknown()))
                        && !target.reaches_exclusive(&types)
            )
        });
    let contents = shared_contents || mut_contents;
    if !retention && !contents && !stores && !revocable {
        return FactsOutcome {
            retained: None,
            share_returns: None,
            direct_share_returns: None,
            contents_returns: None,
            stores: StoreFacts::default(),
            revoke: false,
            failed: false,
        };
    }
    let user_drop = module.user_drops.values().any(|drop| *drop == id);
    let drops_stop = drops_stop_reads(
        module,
        function.parameters.iter(),
        &function.body,
        infer,
        facts,
        function.is_once,
        user_drop,
        facts.contract(module, id),
        growth.map(|stats| (id, stats)),
    );
    let mut recovered = Vec::new();
    let rvalue_temps =
        collect_rvalue_borrow_locals(module, function.parameters.iter(), &function.body);
    let mut last_stores = StoreFacts::default();
    let (outcome, _) = check_with_list_moves(|forced_consuming| {
        recovered.clear();
        let mut checker = start_checker(
            module,
            function.parameters.iter(),
            &function.body,
            &rvalue_temps,
            infer,
            facts,
            function.is_once,
            user_drop,
            facts.contract(module, id),
            &mut recovered,
            None,
            None,
        );
        checker.forced_consuming_list = forced_consuming.clone();
        checker.checking_contents = contents;
        checker.drops_stop_reads = drops_stop;
        checker.growth_stats = growth.map(|stats| (id, stats));
        checker.collect_drops();
        if stores {
            checker.stores = Some(StoreFacts::default());
        }
        let evaluated = checker
            .eval_function_body(&function.body)
            .and_then(|(result, _)| match checker.deferred.first() {
                Some(deferred) => Err(deferred.clone()),
                None => Ok(result),
            });
        let retry = std::mem::take(&mut checker.retry_consuming_list);
        let found = checker.stores.take().unwrap_or_default();
        last_stores = found.clone();
        let result = match evaluated {
            Ok(result) if checker.recovered.is_empty() => result,
            Ok(_) => {
                return (
                    Ok(FactsOutcome {
                        retained: None,
                        share_returns: None,
                        direct_share_returns: None,
                        contents_returns: None,
                        stores: found,
                        revoke: revocable,
                        failed: true,
                    }),
                    BTreeSet::new(),
                );
            }
            Err(err) => return (Err(err), retry),
        };
        let revoke = revocable
            && result
                .loans
                .iter()
                .any(|loan| !is_static_root(checker.loans[*loan].place.root));
        let roots: BTreeMap<usize, usize> = function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, parameter)| (usize::MAX - parameter.id, index))
            .collect();
        // A34 (`shareparam`) and GD63 (D): identify parameters whose loans appear in the returned
        // `Rc`/`Arc` value exclusively as `Loan::share` (and directly from the parameter's own
        // block in `direct_share_returns`).
        let (share_returns, direct_share_returns) = if !infer
            && matches!(
                function.signature.result,
                Type::Shared(
                    _,
                    crate::check::SharedKind::Rc | crate::check::SharedKind::Arc
                )
            )
            && !result.loans.is_empty()
            && result.loans.iter().all(|loan| {
                let root = checker.loans[*loan].place.root;
                roots.contains_key(&root) || is_static_root(root)
            }) {
            let mut has_share = vec![false; function.parameters.len()];
            let mut has_non_share = vec![false; function.parameters.len()];
            let mut has_non_direct = vec![false; function.parameters.len()];
            let mut non_static_roots = BTreeSet::new();
            for &loan_id in &result.loans {
                let loan = &checker.loans[loan_id];
                if let Some(&index) = roots.get(&loan.place.root) {
                    non_static_roots.insert(index);
                    if loan.share && loan.place.fields.is_empty() {
                        has_share[index] = true;
                        if !checker.direct_shares.contains(&loan_id) {
                            has_non_direct[index] = true;
                        }
                    } else {
                        has_non_share[index] = true;
                        has_non_direct[index] = true;
                    }
                }
            }
            let flags: Box<[bool]> = has_share
                .iter()
                .zip(&has_non_share)
                .map(|(s, ns)| *s && !*ns)
                .collect();
            let direct_flags: Box<[bool]> = has_share
                .into_iter()
                .zip(has_non_direct)
                .map(|(s, nd)| s && !nd && !result.non_direct_share && non_static_roots.len() == 1)
                .collect();
            (
                flags.iter().any(|&f| f).then_some(flags),
                direct_flags.iter().any(|&f| f).then_some(direct_flags),
            )
        } else {
            (None, None)
        };
        let contents_returns = if contents
            && result.loans.iter().all(|loan| {
                let root = checker.loans[*loan].place.root;
                roots.contains_key(&root) || is_static_root(root)
            }) {
            let types = module.types();
            let dropped = checker.dropped.as_ref();
            let mut flags = vec![false; function.parameters.len()];
            for (index, parameter) in function.parameters.iter().enumerate() {
                let carries = match &parameter.ty {
                    Type::Reference(target, false) => {
                        shared_contents
                            && target.carries_loans(&types)
                            && !target.reaches_exclusive(&types)
                    }
                    Type::Reference(target, true) => {
                        mut_contents
                            && (target.carries_loans(&types)
                                || (infer && target.contains_unknown()))
                            && !target.reaches_exclusive(&types)
                    }
                    _ => false,
                };
                let param_root = usize::MAX - parameter.id;
                let mut reaches_param = false;
                let mut all_contents = true;
                let mut pending: Vec<(usize, bool)> = result
                    .loans
                    .iter()
                    .map(|&l| (l, result.through.contains(&l)))
                    .collect();
                if facts.drops_write
                    && let Some(dropped_set) = dropped
                {
                    let mut_contents_safe = matches!(&parameter.ty, Type::Reference(_, true))
                        && !found.top
                        && !found.hidden.contains(&(index, Part::Value));
                    if !mut_contents_safe {
                        for &l in dropped_set {
                            pending.push((l, false));
                        }
                    }
                }
                let mut seen = BTreeSet::new();
                while let Some((loan_id, is_through)) = pending.pop() {
                    if !seen.insert((loan_id, is_through)) {
                        continue;
                    }
                    let loan = &checker.loans[loan_id];
                    if loan.place.root == param_root {
                        reaches_param = true;
                        let is_dropped = checker
                            .slots
                            .get(&(param_root, 0))
                            .is_some_and(|slot| slot.target.contains(&loan_id));
                        let valid_place = loan.place.fields.is_empty() && !loan.share;
                        if !(carries && valid_place && (is_through || is_dropped)) {
                            all_contents = false;
                            break;
                        }
                        for &parent in &loan.parents {
                            pending.push((parent, is_through));
                        }
                        continue;
                    }
                    for &parent in &loan.parents {
                        pending.push((parent, false));
                    }
                }
                if !reaches_param || all_contents {
                    flags[index] = true;
                }
            }
            flags.iter().any(|&f| f).then_some(flags.into_boxed_slice())
        } else {
            None
        };
        if !retention {
            return (
                Ok(FactsOutcome {
                    retained: None,
                    share_returns,
                    direct_share_returns,
                    contents_returns,
                    stores: found,
                    revoke,
                    failed: false,
                }),
                BTreeSet::new(),
            );
        }
        if result.loans.iter().any(|loan| {
            let root = checker.loans[*loan].place.root;
            !roots.contains_key(&root) && !is_static_root(root)
        }) {
            return (
                Ok(FactsOutcome {
                    retained: None,
                    share_returns,
                    direct_share_returns,
                    contents_returns,
                    stores: found,
                    revoke,
                    failed: false,
                }),
                BTreeSet::new(),
            );
        }
        let mut retained = if infer {
            hidden_parameters(module, function)
        } else {
            vec![false; function.parameters.len()]
        };
        // A value that the body drops, or hands to a callee that may drop it, runs its `Drop.drop`,
        // which may store what the value holds in a cell inside it that the result reaches as well
        // (`drop_runs_code`): the parameters whose loans such a value holds are retained.
        let dropped = checker.dropped.take().unwrap_or_default();
        let mut pending: Vec<usize> = result.loans.iter().chain(&dropped).copied().collect();
        let mut seen = BTreeSet::new();
        while let Some(loan) = pending.pop() {
            if !seen.insert(loan) {
                continue;
            }
            let loan = &checker.loans[loan];
            if let Some(index) = roots.get(&loan.place.root) {
                retained[*index] = true;
            }
            pending.extend(&loan.parents);
        }
        (
            Ok(FactsOutcome {
                retained: Some(retained.into_boxed_slice()),
                share_returns,
                direct_share_returns,
                contents_returns,
                stores: found,
                revoke,
                failed: false,
            }),
            BTreeSet::new(),
        )
    });
    outcome.unwrap_or(FactsOutcome {
        retained: None,
        share_returns: None,
        direct_share_returns: None,
        contents_returns: None,
        stores: last_stores,
        revoke: revocable,
        failed: true,
    })
}

/// Whether `body` hands to other code a way to write into a place that its values reach: an
/// operand of a call, a pipeline, an operator, a host or parallel call, or the captures of a
/// closure, whose type `lends_mutable` (`Type::lends_mutable`): it reaches an exclusive reference
/// (`ref mut values`, `ref mut values[0..1]`, a `ref mut` parameter or local, a tuple or a record
/// that holds one, a `MatrixView.Mut`) or a mutable cell (a `Mutex`, `RwMutex`, `OnceValue`,
/// `SyncMap`, channel or `ErrGroup` whose contents may hold a borrow), through stored values, the
/// targets of references, the contents of `Rc` and `Arc`, and the parameter and result types of
/// function types (a callback `put text : ref mut [T] -> unit`). Exclusive references count when
/// `exclusive` is true.
///
/// A28 trusts the loans that the check of a body gives its result: the facts drop the arguments
/// that do not reach it, and `read_through` takes what a borrowed local owner holds. Both are
/// sound when the loans that the check gives the values are complete: a value that holds another
/// holds its loans.
///
/// The primary argument is A31's store facts. The check tracks every store that the language
/// makes: an assignment, `deref r = v` and a function with a region contract add the stored
/// value's loans to the owner of the place; a store through a reference that a body gets (a
/// `ref mut` parameter, or the `ref mut` that a lock lends its callback) needs a named region for
/// a value that holds loans, and a function with such a contract runs only in direct calls
/// (`regions::validate_contract_calls`); a channel's items, an `OnceValue`'s initializer and an
/// `Owned.Function` are checked to hold no borrow; and the builtins that store a value where an
/// exclusive reference or a cell that they get reaches (`store_seed`: `Array.write`, which
/// `Array.set`, `Array.fill`, `Array.blit` and the other std functions that write in place call,
/// `SyncMap.__replace` and `Vec.push_mut`) have store facts, which every call of them or of a
/// function that calls them applies, directly, through a pipeline, as a callback or as a function
/// value (`StoreFacts`, `Checker::apply_store`); the other writers store numbers. Code that runs
/// without a call in the source (a drop, an operator, a class method, a dyn method) and the code of
/// a function value are bodies of the module, checked under the same rules, and a store of a value
/// that holds no loan cannot make a loan incomplete. So every value's loans are complete wherever
/// the check meets it, through any number of calls and callbacks: the facts hold (a callee leaves
/// out of its result the arguments that do not reach it, whatever they hold) and so does the
/// read-through (a share holds what its owner's loans say the owner holds), beside the stores of
/// code whose body the analysis does not see and of drops, which the local guards below handle.
/// Before A31 the seeds had no facts, and a program that stored a value that may hold loans with
/// one had no facts at all and read nothing through (A28, 8th review).
///
/// The local guards of the third to seventh reviews keep a body that may make a store its check
/// misses from using facts or reading through, whatever the rest of the program does. The rest of
/// this comment is their argument, which enumerates the ways a value can reach a place that the
/// check misses rather than the writers. A store that the check does not track writes through an
/// exclusive reference or through a mutable cell: other stores are tracked, and a shared reference
/// to anything else lends no way to write.
///
/// A body's value (a parameter's loan included) can thus reach a place that its result does not
/// show in four ways only. Each of the first three makes the body lending (`lending_bodies`: no
/// facts, no read-through, the rule from before A28; a call that is opaque only through the
/// callee's environment drops the facts alone, `OpaqueCalls::environment`), and the fourth keeps
/// the facts but retains what the dropped values hold. Since A31, (a) keeps only part of its
/// guard (`lending_bodies`): what code stores through an exclusive reference or a cell that the
/// body hands it is applied at the call (the store facts), so the body keeps its facts, and it
/// reads through unless it hands out a cell, which an `Rc` or `Arc` may share with other owners
/// whose loans a store into it does not reach. `Lending::drops_store` keeps all four:
///
/// - (a) A store through an exclusive reference or a cell that the body hands to code as one of
///   the operands above, which this function finds. The reference or the cell comes from the body:
///   a parameter, a capture, a local, or a value made from them, and the only ways a body hands a
///   value to code are those operands and the captures of the lambdas that it makes.
/// - (b) Code whose body the analysis does not see, which receives the value and may store it in a
///   cell that it captured and that another input of the body reaches as well (a writer and a
///   reader closure over one `Arc<Mutex<…>>`, `w` and `r` of `pass w r text`): a function type,
///   a dyn type or an `Owned.Function` does not show its environment, so neither its parameter
///   types nor `lends_mutable` can tell. `opaque_calls` finds these calls, and a named callee
///   that makes one (`opaque_bodies`) counts as one when it gets a value that can run code.
/// - (c) A lambda that the body makes, whose body does (a) or (b) with what it captured or gets:
///   `lending_bodies` marks the bodies related to it.
/// - (d) A drop. Dropping a value runs the `Drop.drop` of every value with a user `Drop` instance
///   that it stores, with no call in the body: at the end of a scope, at a reassignment, for a
///   moved-in parameter that is not moved on, for a temporary, for the elements of a container, in
///   `Owned.drop`, before a tail call, and in a callee that the value is handed to. `Drop.drop`
///   gets only the dropped value, so what it stores is what that value holds, and the place is a
///   cell inside the value, which another input or the result may share (`Stash { cell: a, f }`
///   with `r` reading `a`). Its body makes a store that its check misses only as (a), (b) or (c)
///   do, which `Lending::drops_store` asks of every `Drop.drop` of the module. When one may, every
///   value that the body gets or makes whose type may run code when it is dropped
///   (`Type::drop_runs_code`: it stores a user `Drop` type, or a function value, dyn value,
///   `Owned.Function` or tzroutine body, whose environment or vtable may hold one) counts as
///   dropped: `retained_parameters` retains the parameters whose loans it holds, and
///   `drops_stop_reads` keeps a body that drops one that holds loans from reading through. A
///   parameter that reaches such a value through an exclusive reference counts too
///   (`deref target = value` drops the old one). Counting every such value, not only those that
///   the body drops itself, covers a value handed to a named callee that drops it and returns
///   what cannot hold its loans (`consume s; r`): the callee's facts keep the loans in its result,
///   and that result has none. `HashMap.remove` keeps its facts: the entry that it drops holds
///   the loans of `map`, which its result holds anyway.
///
/// Nothing else runs code with the body's values. The code that the language runs without a call
/// in the source is analyzed as the body of a named function, counted as code that the analysis
/// does not see, or checked to get no borrow:
///
/// - Operators on user types (`+`, `-x`, `==`, `<`) are direct calls of the named instance
///   functions (`polymorph::operator_call`).
/// - Class methods (`Display` in an interpolation hole, the `Eq`, `Hash`, `Ord` and `Default`
///   that std collections call, the instances that `src/derive.rs` derives, which are checked as
///   written instances) are named instance functions after specialization, or the vtable's
///   dispatch of a dyn value (`E::DynDispatch`, opaque). An interpolation hole's method is a call
///   for `opaque_calls`; structural comparison, hashing and display of an array, a list or a
///   tuple run the methods of the element types, which the expression lists as function values
///   after its operands (the store facts apply them, `Checker::eval_value`), and the methods of
///   the dyn values that they reach, which `opaque_calls` counts.
/// - `for x in seq` is a loop of calls of `Seq` functions (`control::sequence_loop`), and `for x
///   in channel` calls `recv`; a loop over an array, list or string runs no code.
/// - `as` (`E::Cast`) converts numbers and the purity of a function type only, `deref` reads a
///   place, and a pattern guard or a `finally` block is an expression of the body.
/// - `new [T](n, f)` runs `f` (`opaque_calls`).
/// - A tzroutine's captures, a channel's items, an `OnceValue`'s initializer and an
///   `Owned.function`'s argument are checked to hold no borrow.
/// - A named callee that does none of the four keeps its facts, which hold whatever its arguments
///   hold.
///
/// So a body for which neither this function nor `opaque_bodies` is true makes no store that its
/// check misses into a place that its result or another input reaches, beside those of its drops,
/// whose loans its facts keep.
///
/// That makes the loans of the body's own values complete, not those of its parameters: a
/// parameter's external loans stand for what the caller's value holds, and a caller that lends a
/// way to write may have stored in that value what its loans miss. The facts do not depend on
/// that (a callee that leaves an argument out of its result leaves it out whatever it holds), but
/// a read through a parameter's contents would, so `read_through` keeps the borrow of an owner
/// whose contents come from the caller.
///
/// In an abstract body a type variable counts as neither an exclusive reference nor the contents
/// of a cell that may hold a borrow: those facts only infer Copy constraints, and each instance,
/// whose types are concrete, is checked with its own facts. The same holds for `opaque_calls`.
pub(in crate::ownership) fn lends_mutable(
    body: &TypedExpr,
    types: &crate::check::TypeContext<'_>,
    exclusive: bool,
) -> bool {
    let lends = |operand: &TypedExpr| operand.ty.lends_mutable(types, exclusive);
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        let lending = match &expression.kind {
            E::Call(_, arguments)
            | E::HostCall(_, arguments)
            | E::Parallel(_, arguments)
            | E::Closure(_, arguments) => arguments.iter().any(lends),
            // The right side of a pipeline is the callee; its argument is the left side.
            E::Binary(BinaryOp::Pipe, left, _) => lends(left),
            E::Binary(_, left, right) => lends(left) || lends(right),
            _ => false,
        };
        if lending {
            return true;
        }
        expression
            .try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })
            .expect("collecting calls cannot fail");
    }
    false
}

/// Whether a value of type `ty` can run code when other code gets it: it reaches a function value
/// (an `Owned.Function`, a lazy sequence and an `IO` action hold one), a dyn value (its methods
/// are the vtable's) or a tzroutine body. A type variable counts as none, as in `lends_mutable`.
pub(in crate::ownership) fn may_run_code(ty: &Type, types: &crate::check::TypeContext<'_>) -> bool {
    types.reaches(ty, |ty| {
        matches!(ty, Type::Function(..) | Type::Dyn(_) | Type::Once(_))
    })
}

/// Whether dropping a value of type `ty` may run code that the body does not show: the value
/// stores (not through a reference) a value of a type with a user `Drop` instance, a function
/// value (its environment may hold one), an `Owned.Function`, a dyn value (its drop is the
/// vtable's) or a tzroutine body (`runs_on_drop`). A type variable counts as none, as in
/// `lends_mutable`.
pub(in crate::ownership) fn drop_runs_code(
    ty: &Type,
    types: &crate::check::TypeContext<'_>,
) -> bool {
    ty.drop_runs_code(types)
}

/// Whether the value of `expression` may hold loans: a closure holds those of its captures, a
/// named function none; anything else as its type says.
pub(in crate::ownership) fn value_may_carry_loans(
    expression: &TypedExpr,
    types: &crate::check::TypeContext<'_>,
) -> bool {
    match &expression.peel_callable_cast().kind {
        E::Closure(_, captures) => captures
            .iter()
            .any(|capture| capture.ty.carries_loans(types)),
        E::Function(_) | E::GenericFunction(..) => false,
        _ => expression.ty.carries_loans(types),
    }
}

/// Whether a parameter of a builtin's scheme can hold code that the builtin may run: a function
/// type, a std type whose declaration holds one (`Owned.Function`, `Seq`), or a container of
/// them. A scheme variable cannot: the builtin knows nothing of its values, beyond the instances
/// of its constraints (`builtin_runs_arguments`).
pub(in crate::ownership) fn scheme_runs_code(
    ty: &crate::check::BuiltinType,
    types: &crate::check::TypeContext<'_>,
) -> bool {
    use crate::check::BuiltinType as B;
    match ty {
        B::Function(..) => true,
        B::Var(_) => false,
        B::Concrete(ty) => may_run_code(ty, types),
        B::Std { module, name, args } => {
            let name = format!("{module}.{name}");
            let declared = types
                .records
                .iter()
                .find(|record| {
                    record.origin == crate::check::ModuleOrigin::Std && record.name == name
                })
                .map(|record| record.fields.iter().any(|(_, ty)| may_run_code(ty, types)))
                .or_else(|| {
                    types
                        .unions
                        .iter()
                        .find(|union| {
                            union.origin == crate::check::ModuleOrigin::Std && union.name == name
                        })
                        .map(|union| {
                            union
                                .cases
                                .iter()
                                .flat_map(|(_, payload)| payload)
                                .any(|ty| may_run_code(ty, types))
                        })
                });
            // A std type that this module does not declare cannot be an argument here; judge it
            // as one that holds code.
            declared.unwrap_or(true) || args.iter().any(|ty| scheme_runs_code(ty, types))
        }
        B::Array(element)
        | B::ArrayView(element)
        | B::List(element)
        | B::Vec(element)
        | B::Shared(element, _)
        | B::Reference(element, _)
        | B::FixedArrayOf(element) => scheme_runs_code(element, types),
        B::Tuple(elements) => elements.iter().any(|ty| scheme_runs_code(ty, types)),
        B::FnPtr(_)
        | B::UnsignedOf(_)
        | B::WidenOf(_)
        | B::SimdLane(..)
        | B::SimdMask(_)
        | B::FixedRawOf(_)
        | B::RationalIntOf(_) => false,
    }
}

/// Whether `builtin` may run code that it gets: a parameter of its scheme holds code
/// (`scheme_runs_code`: `Array.map`, `Mutex.with_lock`, `Owned.call`, `Seq.next`), or it has a
/// constraint, whose instance for a dyn value is the vtable's.
pub(in crate::ownership) fn builtin_runs_arguments(
    builtin: crate::check::Builtin,
    types: &crate::check::TypeContext<'_>,
    cache: &mut BTreeMap<crate::check::Builtin, bool>,
) -> bool {
    *cache.entry(builtin).or_insert_with(|| {
        let scheme = builtin.scheme();
        !scheme.constraints.is_empty()
            || scheme
                .parameters
                .iter()
                .any(|parameter| scheme_runs_code(parameter, types))
    })
}

/// The calls of a body that hand its values to code whose body the analysis does not see
/// (`lends_mutable`, way (b)).
#[derive(Default, PartialEq, Eq)]
pub(in crate::ownership) struct OpaqueCalls {
    /// The body makes such a call itself, with an argument that may hold loans.
    pub(in crate::ownership) direct: bool,
    /// The body calls a value whose environment may hold loans, with no argument that may: the
    /// environment may store what it holds where another input of the body reaches it, so the
    /// body has no facts, but none of the body's own values gets a loan that it lacks (what the
    /// environment holds came to it through a value that the check followed), so the body still
    /// reads through.
    pub(in crate::ownership) environment: bool,
    /// The named functions that the body calls with all their arguments, one of which may hold
    /// loans and one of which can run code: the body makes such a call when one of them does
    /// (`opaque_bodies`).
    pub(in crate::ownership) callees: Vec<usize>,
}

/// The calls of `body` that may hand a value that holds loans to code whose body the analysis does
/// not see. A call is opaque when its callee is not a direct reference to a named function or
/// builtin (a parameter, capture, local, field, element, call result, or a named function given
/// more arguments than it has parameters, whose result is called), when it is the dispatch of a
/// dyn method (`E::DynDispatch`), when a builtin that may run its arguments
/// (`builtin_runs_arguments`: `Owned.call`, `Array.map`, `Mutex.with_lock`, `Parallel.*`, a host
/// function that takes a callback) gets one that can run code, and when a collection made with
/// `new` runs its initializer. The callee's environment counts as well (`environment`): a closure
/// that captured a writer and a borrow (`\() -> w (\() -> String.len text)`) stores the borrow
/// when it is called with `()`. In an abstract body, a method of a class whose receiver reaches a dyn
/// value is opaque too. A type variable counts as neither a value that can run code nor one that
/// holds loans, and a method of a class whose receiver is one as a named function, as in
/// `lends_mutable`: the abstract body's facts only infer Copy constraints, and the abstract check
/// must not reject what its instances accept (a body that is not generic is checked in both, and
/// `HashMap.remove_ref` calls `Hash.hash` and `Eq.eq` on its key). Each instance, where the
/// method is a named instance or the vtable's dispatch, is checked with its own facts. A call of a
/// named function that may make such a call itself is recorded in `callees`.
pub(in crate::ownership) fn opaque_calls(
    body: &TypedExpr,
    module: &CheckedModule,
    cache: &mut BTreeMap<crate::check::Builtin, bool>,
) -> OpaqueCalls {
    let types = module.types();
    let mut found = OpaqueCalls::default();
    let loans = |arguments: &[&TypedExpr]| {
        arguments
            .iter()
            .any(|argument| value_may_carry_loans(argument, &types))
    };
    let code = |arguments: &[&TypedExpr]| {
        arguments
            .iter()
            .any(|argument| may_run_code(&argument.ty, &types))
    };
    let call = |callee: &TypedExpr,
                arguments: &[&TypedExpr],
                found: &mut OpaqueCalls,
                cache: &mut BTreeMap<crate::check::Builtin, bool>| {
        match &callee.kind {
            E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _) => {
                let arity = module.functions[*id].parameters.len();
                if arguments.len() > arity {
                    // The result, which holds only the arguments, is called with the rest.
                    found.direct |= loans(arguments);
                } else if arguments.len() == arity && loans(arguments) && code(arguments) {
                    found.callees.push(*id);
                }
            }
            E::Function(crate::check::FunctionRef::Builtin(instance)) => {
                if loans(arguments)
                    && (arguments.len() > instance.builtin.scheme().parameters.len()
                        || (builtin_runs_arguments(instance.builtin, &types, cache)
                            && code(arguments)))
                {
                    found.direct = true;
                }
            }
            E::Method(m) => {
                if types.reaches(&m.2, |ty| matches!(ty, Type::Dyn(_))) && loans(arguments) {
                    found.direct = true;
                }
            }
            E::TypeFunction(tf) => {
                if types.reaches(&tf.receiver, |ty| matches!(ty, Type::Dyn(_))) && loans(arguments)
                {
                    found.direct = true;
                }
            }
            E::CaseConstructor { .. } => {}
            _ => {
                if loans(arguments) {
                    found.direct = true;
                } else if value_may_carry_loans(callee, &types) {
                    found.environment = true;
                }
            }
        }
    };
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        match &expression.kind {
            E::Call(callee, arguments) => {
                let arguments: Vec<&TypedExpr> = arguments.iter().collect();
                call(callee, &arguments, &mut found, cache);
            }
            E::Binary(BinaryOp::Pipe, left, right) => match &right.kind {
                E::Call(callee, arguments) => {
                    let arguments: Vec<&TypedExpr> = arguments.iter().chain([&**left]).collect();
                    call(callee, &arguments, &mut found, cache);
                }
                _ => call(right, &[&**left], &mut found, cache),
            },
            E::HostCall(import, arguments) => {
                let arguments: Vec<&TypedExpr> = arguments.iter().collect();
                if import.callbacks && loans(&arguments) && code(&arguments) {
                    found.direct = true;
                }
            }
            E::Parallel(_, arguments) => {
                let arguments: Vec<&TypedExpr> = arguments.iter().collect();
                if loans(&arguments) {
                    found.direct = true;
                }
            }
            E::NewArray(_, initializer) | E::NewList(_, initializer) => {
                call(initializer, &[], &mut found, cache);
            }
            E::Interpolated(interpolation) => {
                for hole in &interpolation.holes {
                    if let Some(method) = &hole.method {
                        call(method, &[&hole.operand], &mut found, cache);
                    }
                }
            }
            E::StructuralCompare(_, operands)
            | E::StructuralHash(operands)
            | E::StructuralDisplay(operands) => {
                let operands: Vec<&TypedExpr> = operands.iter().collect();
                if loans(&operands)
                    && operands
                        .iter()
                        .any(|operand| types.reaches(&operand.ty, |ty| matches!(ty, Type::Dyn(_))))
                {
                    found.direct = true;
                }
            }
            E::DynDispatch { .. } => found.direct = true,
            _ => {}
        }
        expression
            .try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })
            .expect("collecting calls cannot fail");
    }
    found
}

/// The lambdas lifted from each function and the functions they are lifted from, in both
/// directions, through the lambdas in lambdas and the groups of `let rec`.
pub(in crate::ownership) fn related_bodies(module: &CheckedModule) -> Vec<Vec<usize>> {
    let mut related: Vec<Vec<usize>> = vec![Vec::new(); module.functions.len()];
    for (id, function) in module.functions.iter().enumerate() {
        let mut pending = vec![&function.body];
        while let Some(expression) = pending.pop() {
            if let E::Closure(lambda, _) = expression.kind
                && lambda != id
            {
                related[id].push(lambda);
                related[lambda].push(id);
            }
            pending.extend(expression.children());
        }
    }
    related
}

/// Marks every function that `edges` reaches from a marked one.
pub(in crate::ownership) fn close_marks(marks: &mut [bool], edges: &[Vec<usize>]) {
    let mut work: Vec<usize> = (0..marks.len()).filter(|id| marks[*id]).collect();
    while let Some(id) = work.pop() {
        for &other in &edges[id] {
            if !marks[other] {
                marks[other] = true;
                work.push(other);
            }
        }
    }
}

/// By function: whether calling it may hand an argument's value to code whose body the analysis
/// does not see (`opaque_calls`), or the body of a lambda lifted from it, or of the function that
/// it was lifted from, does. Upward: `Array.map` runs the lambda that it makes (in `new`), whose
/// body calls `transform`. Through calls: a body that calls such a function with all its arguments,
/// one of which may hold loans and one of which can run code, may hand the first to the second
/// (`fn pass w text = Array.iter w (ref [\() -> String.len text])` calls `Array.iter`, whose
/// body calls `w`). The least fixed points over these edges: the first vector counts the calls
/// that only an environment makes opaque (`OpaqueCalls::environment`), the second does not.
pub(in crate::ownership) fn opaque_bodies(
    module: &CheckedModule,
    related: &[Vec<usize>],
) -> (Vec<bool>, Vec<bool>) {
    let mut cache = BTreeMap::new();
    let mut edges = related.to_vec();
    let mut any = Vec::with_capacity(module.functions.len());
    let mut direct = Vec::with_capacity(module.functions.len());
    for (id, function) in module.functions.iter().enumerate() {
        let found = opaque_calls(&function.body, module, &mut cache);
        any.push(found.direct || found.environment);
        direct.push(found.direct);
        for callee in found.callees {
            edges[callee].push(id);
        }
    }
    close_marks(&mut any, &edges);
    close_marks(&mut direct, &edges);
    (any, direct)
}

/// What `lending_bodies` finds, by function.
#[derive(Clone)]
pub(in crate::ownership) struct Lending {
    /// The body has no facts: it makes an opaque call.
    pub(in crate::ownership) facts: Vec<bool>,
    /// Nothing is read through in the body: it lends a mutable cell, or makes an opaque call with
    /// an argument that may hold loans.
    pub(in crate::ownership) reads: Vec<bool>,
    /// `opaque_bodies` without the environments, for the bodies that are not functions of the
    /// module.
    pub(in crate::ownership) opaque: Vec<bool>,
    /// Some `Drop.drop` body of the module lends a way to write or hands a value to code that the
    /// analysis does not see (A28's guard, which A31 keeps), so dropping a value may make a store
    /// that the check does not track where its result does not show it (`drop_runs_code`).
    pub(in crate::ownership) drops_store: bool,
}

impl Lending {
    /// Whether the body of function `id` has no facts: it makes an opaque call.
    pub(in crate::ownership) fn no_facts(&self, id: usize) -> bool {
        self.facts[id]
    }

    /// Whether nothing is read through in the body of function `id` (`reads`).
    pub(in crate::ownership) fn no_reads(&self, id: usize) -> bool {
        self.reads[id]
    }
}

/// By function: whether its body has no facts and whether it reads nothing through (`Lending`),
/// because it may hand a value to code whose body the analysis does not see (`opaque_bodies`) or
/// lends a mutable cell (`lends_mutable`), or the body of a lambda lifted from it, or of the
/// function that it was lifted from, does.
///
/// The checks apply the store facts of every call (A31), so a body that lends an exclusive
/// reference or a cell to code keeps its facts: what the code stores there is in the owner's loans
/// after the call. It reads nothing through when it lends a cell: the cell may be in a block that
/// an `Rc` or `Arc` shares, and a store into it through one owner reaches that owner's loans, not
/// the copies that a share read through another owner holds (`Arc.share (ref a)` and then
/// `Mutex.with_lock (Arc.get (ref a)) ...`). An exclusive reference cannot reach into such a block:
/// the contents of `Rc` and `Arc` are read-only but for cells. A `Drop.drop` that lends any way to
/// write keeps A28's guard (`drops_store`), and so does a body of the inference that lends any way
/// to write and may store, since the abstract bodies apply no store facts.
///
/// Downward: a lambda's captures hold what the enclosing body gave them, and that misses what a
/// store that the check misses put there, so a lambda whose captures were made in such a body reads
/// nothing through them either (and `read_through` keeps the borrow of a capture in any lambda,
/// since a capture is a parameter of the lifted function; this mark also drops the lambda's facts,
/// as for its enclosing body). Upward: a lambda that hands a value to unseen code, or lends a cell,
/// may write into what the enclosing body gave it, so the enclosing body keeps the same rule; the
/// scan of an unlifted body sees the bodies of its `E::Lambda`s already. The lifted lambdas follow
/// the `E::Closure` that makes them, through the lambdas in lambdas and the groups of `let rec`.
pub(in crate::ownership) fn lending_bodies(module: &CheckedModule, infer: bool) -> Lending {
    let types = module.types();
    let related = related_bodies(module);
    let (any, direct) = opaque_bodies(module, &related);
    // Only a body that reads something through, or one related to it, asks `reads`
    // (`Checker::may_read_through`, and the lambdas that `eval_lambda` checks with its answer), so
    // the cells are looked for there alone.
    let mut sharing: Vec<bool> = module
        .functions
        .iter()
        .map(|function| calls_read_through(module, &function.body))
        .collect();
    close_marks(&mut sharing, &related);
    let cells: Vec<bool> = module
        .functions
        .iter()
        .zip(&sharing)
        .map(|(function, sharing)| *sharing && lends_mutable(&function.body, &types, false))
        .collect();
    // Whether the body of function `id` lends any way to write; asked only where it matters.
    let lends = |id: usize| cells[id] || lends_mutable(&module.functions[id].body, &types, true);
    let or =
        |a: &[bool], b: &[bool]| -> Vec<bool> { a.iter().zip(b).map(|(a, b)| *a || *b).collect() };
    // A28's guard for the drops: some body related to a `Drop.drop` (`related` is symmetric, so
    // these are the bodies that the marks of `close_marks` would carry to it) lends a way to write
    // or makes an opaque call.
    let mut dropping = vec![false; module.functions.len()];
    for drop in module.user_drops.values() {
        dropping[*drop] = true;
    }
    close_marks(&mut dropping, &related);
    let drops_store = (0..module.functions.len()).any(|id| dropping[id] && (any[id] || lends(id)));
    // The abstract bodies of the inference apply no store facts (their lambdas are not lifted, and
    // a type variable carries no loans): a body there that lends a way to write and may store
    // (`store_candidates`, with the concrete types of the abstract module) keeps the rule from
    // before A28.
    let (mut facts, mut reads) = if infer {
        let candidates = store_candidates(module, true);
        let guarded: Vec<bool> = (0..module.functions.len())
            .map(|id| (candidates.may_store[id] || candidates.top[id]) && lends(id))
            .collect();
        (or(&any, &guarded), or(&or(&cells, &guarded), &direct))
    } else {
        (any, or(&cells, &direct))
    };
    close_marks(&mut facts, &related);
    close_marks(&mut reads, &related);
    // GC34 (D1): a non-closure function whose body performs no call and lends no cell cannot run
    // any lambda it constructs before returning, so `reads` need not suppress `returns_contents`.
    if !drops_store {
        let mut closure_targets = BTreeSet::new();
        for function in &module.functions {
            let mut stack = vec![&function.body];
            while let Some(expr) = stack.pop() {
                if let E::Closure(cid, _) = &expr.kind {
                    closure_targets.insert(*cid);
                }
                expr.try_for_each_child(&mut |child| {
                    stack.push(child);
                    Ok(())
                })
                .expect("collecting closure targets cannot fail");
            }
        }
        for (id, function) in module.functions.iter().enumerate() {
            if !cells[id]
                && !closure_targets.contains(&id)
                && body_has_no_calls(&function.body, infer)
            {
                reads[id] = false;
            }
        }
    }
    Lending {
        facts,
        reads,
        opaque: direct,
        drops_store,
    }
}

fn is_scalar_or_bool(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Integer(..)
            | Type::Binary(_)
            | Type::Decimal(_)
            | Type::FixedPoint(..)
            | Type::Rational(_)
            | Type::Bool
            | Type::Char
            | Type::Utf8Char
    )
}

fn body_has_no_calls(expr: &TypedExpr, infer: bool) -> bool {
    match &expr.kind {
        E::Local(_)
        | E::Int(_)
        | E::Float(_)
        | E::Rational(_)
        | E::Bool(_)
        | E::Unit
        | E::String(_)
        | E::ByteString(_) => true,
        E::Field(inner, _)
        | E::Dereference(inner)
        | E::ReferenceOperand(inner)
        | E::Borrow(inner, _)
        | E::BorrowOperand(inner)
        | E::Cast(inner) => body_has_no_calls(inner, infer),
        E::Lambda(lam) => !infer || body_has_no_calls(&lam.body, infer),
        E::Closure(_, captures) | E::Tuple(captures) => {
            captures.iter().all(|c| body_has_no_calls(c, infer))
        }
        E::Record(fields) => fields
            .iter()
            .all(|(_, value)| body_has_no_calls(value, infer)),
        E::Block { bindings, result } => {
            bindings
                .iter()
                .all(|(_, value)| body_has_no_calls(value, infer))
                && body_has_no_calls(result, infer)
        }
        E::If {
            condition,
            then_branch,
            else_branch,
        } => {
            body_has_no_calls(condition, infer)
                && body_has_no_calls(then_branch, infer)
                && body_has_no_calls(else_branch, infer)
        }
        E::Unary(op, value) => {
            matches!(
                op,
                crate::syntax::UnaryOp::Negate
                    | crate::syntax::UnaryOp::Not
                    | crate::syntax::UnaryOp::BitNot
            ) && is_scalar_or_bool(&value.ty)
                && body_has_no_calls(value, infer)
        }
        E::Binary(op, left, right) => {
            !matches!(op, BinaryOp::Pipe)
                && is_scalar_or_bool(&left.ty)
                && is_scalar_or_bool(&right.ty)
                && body_has_no_calls(left, infer)
                && body_has_no_calls(right, infer)
        }
        _ => false,
    }
}

/// The parameters of an abstract body whose loans may pass through a value whose type has a type
/// variable and carries no loans, as `x` does in `wrap (f x)` with `f x : 'v`: the check of the
/// abstract body gives such a value no loans, although an instance whose `'v` is a function holds
/// there what `x` lends. The abstract body does not see the stores of `Array.write` and of the
/// functions that write through an exclusive reference either. The inference keeps these
/// parameters, as the checks of the instances may. A parameter reaches such a value when the
/// value's expression uses it, or a local bound from it, other than through a part whose concrete
/// type carries no loans (`hash_of key : i64`); a value that such a part consumes whole cannot
/// reach the result, unless it is bound, assigned or stored.
pub(in crate::ownership) fn hidden_parameters(
    module: &CheckedModule,
    function: &crate::check::CheckedFunction,
) -> Vec<bool> {
    let types = module.types();
    let plain = |expression: &TypedExpr| {
        !expression.ty.contains_unknown() && !expression.ty.carries_loans(&types)
    };
    let mentioned = |expression: &TypedExpr| -> BTreeSet<usize> {
        let mut found = BTreeSet::new();
        let mut pending = vec![expression];
        while let Some(expression) = pending.pop() {
            if plain(expression) {
                continue;
            }
            if let E::Local(id) = expression.kind {
                found.insert(id);
            }
            pending.extend(expression.children());
        }
        found
    };
    // A call that may store an argument through an exclusive reference.
    let stores = |callee: &TypedExpr| match &callee.ty {
        Type::Function(parameters, _) => parameters
            .iter()
            .any(|parameter| matches!(parameter, Type::Reference(_, true))),
        _ => false,
    };
    // The locals that each binding makes from the locals that its value uses, and the locals that
    // each hiding value uses.
    let mut bindings: Vec<(Vec<usize>, BTreeSet<usize>)> = Vec::new();
    let mut hiding: Vec<BTreeSet<usize>> = Vec::new();
    // Each expression, and whether a part of a plain type consumes its value whole.
    let mut pending = vec![(&function.body, false)];
    while let Some((expression, consumed)) = pending.pop() {
        if !consumed
            && !matches!(expression.kind, E::Local(_))
            && expression.ty.contains_unknown()
            && !expression.ty.carries_loans(&types)
        {
            hiding.push(mentioned(expression));
        }
        // The values that escape the expression's own value.
        let mut escaping: Vec<&TypedExpr> = Vec::new();
        match &expression.kind {
            E::Block {
                bindings: block, ..
            } => {
                for (local, value) in block {
                    bindings.push((vec![local.id], mentioned(value)));
                    escaping.push(value);
                }
            }
            E::Match(m) => {
                bindings.push((vec![m.local.id], mentioned(&m.value)));
                escaping.push(&m.value);
                for alternative in m.arms.iter().flat_map(|arm| &arm.alternatives) {
                    for step in &alternative.steps {
                        if let crate::check::PatternStep::Bind(bound, value) = step {
                            bindings.push((vec![bound.id], mentioned(value)));
                        }
                    }
                    for (bound, value) in &alternative.bindings {
                        bindings.push((vec![bound.id], mentioned(value)));
                    }
                }
            }
            E::ForEach(fe) => {
                bindings.push((vec![fe.owner.id, fe.local.id], mentioned(&fe.source)))
            }
            E::Assign(place, value) => {
                let mut root = &**place;
                while let E::Field(inner, _) | E::Index(inner, _) | E::Dereference(inner) =
                    &root.kind
                {
                    root = inner;
                }
                if let E::Local(id) = root.kind {
                    bindings.push((vec![id], mentioned(value)));
                }
                escaping.push(value);
            }
            E::Return(value) => escaping.push(value),
            E::Call(callee, arguments) if stores(callee) => {
                for argument in arguments {
                    hiding.push(mentioned(argument));
                }
            }
            _ => {}
        }
        let consumed = consumed || plain(expression);
        for child in expression.children() {
            let escapes = escaping.iter().any(|value| std::ptr::eq(*value, child));
            pending.push((child, consumed && !escapes));
        }
    }
    if hiding.iter().all(BTreeSet::is_empty) {
        return vec![false; function.parameters.len()];
    }
    function
        .parameters
        .iter()
        .map(|parameter| {
            let mut reached = BTreeSet::from([parameter.id]);
            loop {
                let before = reached.len();
                for (bound, uses) in &bindings {
                    if !uses.is_disjoint(&reached) {
                        reached.extend(bound);
                    }
                }
                if reached.len() == before {
                    break;
                }
            }
            hiding.iter().any(|uses| !uses.is_disjoint(&reached))
        })
        .collect()
}

/// Source declarations outlive every branch snapshot. Evaluation also visits synthetic
/// capture expressions, so its expression borrows must remain shorter than these borrows.
pub(in crate::ownership) fn collect_rvalue_borrow_locals<'a>(
    module: &'a CheckedModule,
    parameters: impl Iterator<Item = &'a Local>,
    body: &'a TypedExpr,
) -> Vec<(usize, Local)> {
    if module.compound_assigns.explicit_rvalue_borrows.is_empty()
        && !module.records.iter().any(|record| record.packed.is_some())
    {
        return Vec::new();
    }
    let mut existing = BTreeMap::new();
    for param in parameters {
        existing.insert(param.id, param);
    }
    collect_declarations(body, &mut existing);
    let mut next_id = existing.keys().next_back().map_or(0, |max| max + 1);
    let mut out = Vec::new();
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        if matches!(expression.kind, E::Lambda(..)) {
            continue;
        }
        if let E::Borrow(operand, false) = &expression.kind
            && module.is_explicit_rvalue_borrow(expression, operand)
        {
            let id = next_id;
            next_id += 1;
            out.push((
                std::ptr::from_ref(expression) as usize,
                Local {
                    id,
                    ty: operand.ty.clone(),
                    name: format!("$tmp.{id}"),
                    mutable: false,
                    span: operand.span,
                    provenance: crate::syntax::Provenance::Generated,
                },
            ));
        }
        let mut children = expression.children();
        children.reverse();
        pending.extend(children);
    }
    out
}

pub(in crate::ownership) fn collect_declarations<'a>(
    body: &'a TypedExpr,
    locals: &mut BTreeMap<usize, &'a Local>,
) {
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        match &expression.kind {
            E::Block { bindings, .. } => {
                for (local, _) in bindings {
                    locals.insert(local.id, local);
                }
            }
            E::ForRange(fr) => {
                locals.insert(fr.local.id, &fr.local);
            }
            E::ForEach(fe) => {
                locals.insert(fe.owner.id, &fe.owner);
                locals.insert(fe.local.id, &fe.local);
            }
            E::Match(m) => {
                locals.insert(m.local.id, &m.local);
                for arm in &m.arms {
                    for alternative in &arm.alternatives {
                        for step in &alternative.steps {
                            if let crate::check::PatternStep::Bind(local, _) = step {
                                locals.insert(local.id, local);
                            }
                        }
                        for (local, _) in &alternative.bindings {
                            locals.insert(local.id, local);
                        }
                    }
                }
            }
            // A lambda starts another checker with its own declarations.
            E::Lambda(..) => continue,
            _ => {}
        }
        expression
            .try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })
            .expect("collecting declarations cannot fail");
    }
}

/// A31: where a value that may share the environment of a function value that owns its cell can
/// come from (`OwnerScan`): from something other than the function's parameters (`fresh`: a
/// value that reaches a mutable cell, whose contents may change after it is made, or one that the
/// scan does not follow), from the values of the parameters in `values`, or from the results of
/// calls of the function-valued parameters in `results`. A value with none of the three holds no
/// such owner, no copy of one, no value that holds one and no cell, whatever happens later: the
/// store into a hidden environment (`Checker::store_hidden`) cannot reach what it holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::ownership) struct Own {
    pub(in crate::ownership) fresh: bool,
    pub(in crate::ownership) values: BTreeSet<usize>,
    pub(in crate::ownership) results: BTreeSet<usize>,
}

impl Own {
    pub(in crate::ownership) fn fresh() -> Self {
        Self {
            fresh: true,
            ..Self::default()
        }
    }

    pub(in crate::ownership) fn is_none(&self) -> bool {
        !self.fresh && self.values.is_empty() && self.results.is_empty()
    }

    pub(in crate::ownership) fn join(&mut self, other: Own) {
        self.fresh |= other.fresh;
        self.values.extend(other.values);
        self.results.extend(other.results);
    }
}

/// How deep `OwnerScan::result_of` follows the locals bound to function values.
pub(in crate::ownership) const OWNER_SCAN_DEPTH: usize = 16;

/// A31: the provenance of the values of a body that may share a hidden environment (`Own`), from
/// its expressions and the facts of the functions that it calls (`owner_facts`). The types narrow
/// it first: a value of a type that reaches no function value, dyn value, `Owned.Function` or
/// mutable cell holds no owner; one whose type reaches a mutable cell counts as fresh (its
/// contents may change after it is made, and it may be the cell of an owner). Otherwise:
///
/// - a named function holds nothing; a lambda (and a partial application) holds what its
///   captures (bound arguments) hold; a literal what its elements hold; a field, an element, a
///   borrow or a dereference what the value that it is read from holds; an `if`, a `match` and a
///   block what their results hold;
/// - an immutable local what its binding holds (`env`, bound in the order of the body, and an
///   element of a `for` loop what the sequence holds); a local of a pattern what the projection
///   of the matched value that the pattern stores in it holds (the steps of an active pattern
///   bind the result of its call), joined over the alternatives of an OR pattern; an immutable
///   parameter its own value (`values`), and a mutable one (`fn f mut a`, `\mut a ->`) is fresh:
///   the body may assign it anything;
/// - a complete call of a named function what its facts say of the arguments (its own `fresh`,
///   the arguments in `values`, the results of the calls of those in `results`); `Owned.function`
///   what its argument holds; a call of a function-valued parameter its result (`results`), its
///   own value and its arguments; `new [T](n, f)` the results of `f`;
/// - anything else (another builtin, a mutable local or pattern local, a call of any other
///   function value) is fresh.
pub(in crate::ownership) struct OwnerScan<'m, 'f> {
    pub(in crate::ownership) module: &'m CheckedModule,
    pub(in crate::ownership) facts: &'f [Own],
    /// The immutable parameters (local id, index). A mutable parameter is left out, so that it
    /// counts as fresh like a `let mut` local.
    pub(in crate::ownership) params: BTreeMap<usize, usize>,
    /// The immutable locals bound so far: what their values hold, and what a call of them gives
    /// (`result_of` of the binding).
    pub(in crate::ownership) env: BTreeMap<usize, (Own, Own)>,
    pub(in crate::ownership) owner_types: BTreeMap<Type, (bool, bool)>,
    /// What `own` found for each expression (by address): a call reads its arguments once for
    /// itself and once more for the callee's facts, so without it a chain of calls that pass
    /// their argument on (`f (f (f x))`, `x |> f a |> f b`) costs twice as much at each level.
    /// The bindings of a body come before their uses, so an expression's answer does not change
    /// once it is found. It keeps only the expressions that outlive the scan (`lasting`): an
    /// address is a key only while its expression lives.
    pub(in crate::ownership) memo: BTreeMap<usize, Own>,
    /// The addresses of the expressions that outlive the scan (those of the body that it
    /// scans), or `None` when every expression that it sees does (the bodies of the module, for
    /// `owner_facts`). The answers for other expressions (a `TypedExpr` that the check makes
    /// for a moment, as `Checker::capture_loans` does for each capture) go to `scratch`, which
    /// lasts one question (`query`): a later expression may take the address of a dropped one.
    pub(in crate::ownership) lasting: Option<BTreeSet<usize>>,
    pub(in crate::ownership) scratch: BTreeMap<usize, Own>,
    pub(in crate::ownership) returned: Own,
    /// How many expressions the scan has looked at (`own_uncached`), for the tests of its cost.
    pub(in crate::ownership) visits: usize,
}

impl<'m, 'f> OwnerScan<'m, 'f> {
    pub(in crate::ownership) fn new(
        module: &'m CheckedModule,
        facts: &'f [Own],
        parameters: impl Iterator<Item = (usize, usize)>,
    ) -> Self {
        Self {
            module,
            facts,
            params: parameters.collect(),
            env: BTreeMap::new(),
            owner_types: BTreeMap::new(),
            memo: BTreeMap::new(),
            lasting: None,
            scratch: BTreeMap::new(),
            returned: Own::default(),
            visits: 0,
        }
    }

    /// The scan for the questions of a check of `body`, which may ask about expressions that it
    /// makes for a moment: only the answers for the expressions of `body` are kept (`lasting`).
    pub(in crate::ownership) fn lasting_in(mut self, body: &TypedExpr) -> Self {
        let mut lasting = BTreeSet::new();
        let mut pending = vec![body];
        while let Some(expression) = pending.pop() {
            lasting.insert(std::ptr::from_ref(expression) as usize);
            pending.extend(expression.children());
        }
        self.lasting = Some(lasting);
        self
    }

    /// What the value of `expression` may hold (`own`), for a question from outside the scan:
    /// the answers for expressions that do not outlive the scan are forgotten afterwards.
    pub(in crate::ownership) fn query(&mut self, expression: &TypedExpr) -> Own {
        let found = self.own(expression);
        self.scratch.clear();
        found
    }

    /// Whether a value of type `ty` may hold an owner at all, and whether it reaches a mutable
    /// cell (then it counts as fresh).
    pub(in crate::ownership) fn owner_type(&mut self, ty: &Type) -> (bool, bool) {
        if let Some(known) = self.owner_types.get(ty) {
            return *known;
        }
        let types = self.module.types();
        let plain = without_views(ty);
        let cell = types.reaches(&plain, |part| part.is_mutable_cell(&types));
        let found = (cell || hides_environment(&plain, &types), cell);
        self.owner_types.insert(ty.clone(), found);
        found
    }

    /// The facts of function `id` applied to a call with `arguments` (more parameters than
    /// arguments: the rest are the call's own, which the call accounts for).
    pub(in crate::ownership) fn apply(
        &mut self,
        id: usize,
        arguments: &[&TypedExpr],
        depth: usize,
    ) -> Own {
        let Some(facts) = self.facts.get(id) else {
            return Own::fresh();
        };
        let facts = facts.clone();
        let mut own = Own {
            fresh: facts.fresh,
            ..Own::default()
        };
        for index in facts.values {
            if let Some(argument) = arguments.get(index) {
                own.join(self.own(argument));
            }
        }
        for index in facts.results {
            match arguments.get(index) {
                Some(argument) => own.join(self.result_of(argument, depth + 1)),
                None => own.fresh = true,
            }
        }
        own
    }

    /// What a call of the function value `callee` gives, beside what its arguments hold (the
    /// call accounts for those).
    pub(in crate::ownership) fn result_of(&mut self, callee: &TypedExpr, depth: usize) -> Own {
        if depth > OWNER_SCAN_DEPTH {
            return Own::fresh();
        }
        let module = self.module;
        match &callee.kind {
            E::Closure(id, captures) => {
                let captures: Vec<&TypedExpr> = captures.iter().collect();
                self.apply(*id, &captures, depth)
            }
            E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _) => {
                self.apply(*id, &[], depth)
            }
            E::Call(function, bound)
                if known_callee(module, function)
                    .is_some_and(|id| bound.len() < module.functions[id].parameters.len()) =>
            {
                let bound: Vec<&TypedExpr> = bound.iter().collect();
                self.apply(
                    known_callee(module, function).expect("checked above"),
                    &bound,
                    depth,
                )
            }
            E::Local(id) => {
                if let Some(&index) = self.params.get(id) {
                    return Own {
                        results: BTreeSet::from([index]),
                        ..Own::default()
                    };
                }
                match self.env.get(id) {
                    Some((_, result)) => result.clone(),
                    None => Own::fresh(),
                }
            }
            E::Dereference(inner) | E::BorrowOperand(inner) => self.result_of(inner, depth),
            _ => Own::fresh(),
        }
    }

    /// Binds the immutable locals of `bindings` (and those of the blocks inside their values).
    pub(in crate::ownership) fn bind(&mut self, local: &crate::check::Local, value: &TypedExpr) {
        let own = self.own(value);
        if local.mutable {
            return;
        }
        let result = self.result_of(value, 1);
        self.env.insert(local.id, (own, result));
    }

    /// Binds the locals of the patterns of `arm` (`PatternAlternative`): each holds what the
    /// projection of the matched value (or, in the steps of an active pattern, the call of its
    /// function) that the pattern stores in it holds. The alternatives of an OR pattern bind the
    /// same locals, so a local holds what any of them stores; the body comes after all of them.
    pub(in crate::ownership) fn bind_patterns(&mut self, arm: &crate::check::TypedMatchArm) {
        for alternative in &arm.alternatives {
            for step in &alternative.steps {
                match step {
                    crate::check::PatternStep::Test(test) => self.walk(test),
                    crate::check::PatternStep::Bind(local, value) => self.bind_joined(local, value),
                }
            }
            for (local, value) in &alternative.bindings {
                self.bind_joined(local, value);
            }
        }
    }

    /// Binds the immutable local of a pattern to what `value` holds, joined with what the
    /// alternatives before bound it to.
    pub(in crate::ownership) fn bind_joined(
        &mut self,
        local: &crate::check::Local,
        value: &TypedExpr,
    ) {
        let own = self.own(value);
        if local.mutable {
            return;
        }
        let result = self.result_of(value, 1);
        match self.env.entry(local.id) {
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let (held, gives) = entry.get_mut();
                held.join(own);
                gives.join(result);
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert((own, result));
            }
        }
    }

    pub(in crate::ownership) fn own(&mut self, expression: &TypedExpr) -> Own {
        let key = std::ptr::from_ref(expression) as usize;
        if let Some(known) = self.memo.get(&key).or_else(|| self.scratch.get(&key)) {
            return known.clone();
        }
        let found = self.own_uncached(expression);
        if self
            .lasting
            .as_ref()
            .is_none_or(|lasting| lasting.contains(&key))
        {
            self.memo.insert(key, found.clone());
        } else {
            self.scratch.insert(key, found.clone());
        }
        found
    }

    pub(in crate::ownership) fn own_uncached(&mut self, expression: &TypedExpr) -> Own {
        self.visits += 1;
        let (may, cell) = self.owner_type(&expression.ty);
        // The bindings of the blocks inside are made whatever the value's type.
        if !may {
            self.walk(expression);
            return Own::default();
        }
        if cell {
            self.walk(expression);
            return Own::fresh();
        }
        match &expression.kind {
            E::Function(_) | E::GenericFunction(..) => Own::default(),
            E::Closure(_, parts) | E::Array(parts) | E::List(parts) | E::Tuple(parts) => {
                let mut own = Own::default();
                for part in parts {
                    own.join(self.own(part));
                }
                own
            }
            E::Record(fields) => {
                let mut own = Own::default();
                for (_, value) in fields {
                    own.join(self.own(value));
                }
                own
            }
            E::RecordUpdate { base, fields } => {
                let mut own = self.own(base);
                for (_, value) in fields {
                    own.join(self.own(value));
                }
                own
            }
            E::Construct { payload, .. } => match payload {
                Some(payload) => self.own(payload),
                None => Own::default(),
            },
            E::NewLiteral(inner)
            | E::Borrow(inner, _)
            | E::BorrowOperand(inner)
            | E::Dereference(inner)
            | E::Field(inner, _)
            | E::ListTail(inner, _)
            | E::Cast(inner)
            | E::Checked(inner)
            | E::UnionPayload { value: inner, .. }
            | E::Slice { value: inner, .. } => {
                let own = self.own(inner);
                self.walk_children_except(expression, inner);
                own
            }
            E::Index(base, index) => {
                let own = self.own(base);
                self.walk(index);
                own
            }
            E::Local(id) => match self.params.get(id) {
                Some(&index) => Own {
                    values: BTreeSet::from([index]),
                    ..Own::default()
                },
                None => self
                    .env
                    .get(id)
                    .map_or_else(Own::fresh, |(own, _)| own.clone()),
            },
            E::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.walk(condition);
                let mut own = self.own(then_branch);
                own.join(self.own(else_branch));
                own
            }
            E::Block { bindings, result } => {
                for (local, value) in bindings {
                    self.bind(local, value);
                }
                self.own(result)
            }
            E::Match(m) => {
                self.bind(&m.local, &m.value);
                let mut own = Own::default();
                for arm in &m.arms {
                    self.bind_patterns(arm);
                    if let Some(guard) = &arm.guard {
                        self.walk(guard);
                    }
                    own.join(self.own(&arm.body));
                }
                own
            }
            E::NewArray(length, initializer) | E::NewList(length, initializer) => {
                self.walk(length);
                self.own(initializer);
                self.result_of(initializer, 0)
            }
            E::Call(callee, arguments) => {
                let parts: Vec<&TypedExpr> = arguments.iter().collect();
                self.call(callee, &parts)
            }
            E::Binary(BinaryOp::Pipe, left, right) => {
                let (callee, bound) = piped_application(right);
                let parts: Vec<&TypedExpr> = bound.iter().chain([&**left]).collect();
                self.call(callee, &parts)
            }
            E::Return(value) => {
                let r = self.own(value);
                self.returned.join(r);
                Own::default()
            }
            _ => {
                self.walk(expression);
                Own::fresh()
            }
        }
    }

    /// A call of `callee` with `arguments`.
    pub(in crate::ownership) fn call(
        &mut self,
        callee: &TypedExpr,
        arguments: &[&TypedExpr],
    ) -> Own {
        let module = self.module;
        let mut values = Own::default();
        for argument in arguments {
            values.join(self.own(argument));
        }
        if let Some(id) = known_callee(module, callee) {
            let count = module.functions[id].parameters.len();
            return match arguments.len().cmp(&count) {
                std::cmp::Ordering::Less => values,
                std::cmp::Ordering::Equal => self.apply(id, arguments, 0),
                std::cmp::Ordering::Greater => Own::fresh(),
            };
        }
        // `Owned.function` holds its argument. The builtins of `Rc` and `Arc` that give back the
        // block, a share or a weak pointer of it, or its value (`Rc.new`, `Rc.get`, `Rc.share`,
        // `Rc.try_unwrap`, `Rc.downgrade`, `Rc.upgrade`) give what their argument holds: nothing
        // replaces the value of a block after it is made (a block of a cell is fresh by its type).
        if arguments.len() == 1
            && matches!(
                builtin_called(module, callee),
                Some(crate::check::Builtin::RcNewCyclic | crate::check::Builtin::ArcNewCyclic)
            )
        {
            return self.result_of(arguments[0], 0);
        }
        if arguments.len() == 1
            && builtin_called(module, callee).is_some_and(|builtin| {
                use crate::check::Builtin::{
                    ArcDowngrade, ArcGet, ArcNew, ArcShare, ArcTryUnwrap, ArcUpgrade,
                    OwnedFunction, RcDowngrade, RcGet, RcNew, RcShare, RcTryUnwrap, RcUpgrade,
                };
                matches!(
                    builtin,
                    OwnedFunction
                        | RcNew
                        | RcGet
                        | RcShare
                        | RcTryUnwrap
                        | RcDowngrade
                        | RcUpgrade
                        | ArcNew
                        | ArcGet
                        | ArcShare
                        | ArcTryUnwrap
                        | ArcDowngrade
                        | ArcUpgrade
                )
            })
        {
            return values;
        }
        let parameter = match &callee.kind {
            E::Local(id) => self.params.get(id).copied(),
            E::Dereference(inner) => match &inner.kind {
                E::Local(id) => self.params.get(id).copied(),
                _ => None,
            },
            _ => None,
        };
        match parameter {
            Some(index) => {
                values.join(self.own(callee));
                values.results.insert(index);
                values
            }
            None => {
                self.walk(callee);
                Own::fresh()
            }
        }
    }

    /// Makes the bindings of the blocks inside `expression`.
    pub(in crate::ownership) fn walk(&mut self, expression: &TypedExpr) {
        match &expression.kind {
            E::Block { bindings, result } => {
                for (local, value) in bindings {
                    self.bind(local, value);
                }
                self.walk(result);
            }
            E::Match(m) => {
                self.bind(&m.local, &m.value);
                for arm in &m.arms {
                    self.bind_patterns(arm);
                    if let Some(guard) = &arm.guard {
                        self.walk(guard);
                    }
                    self.walk(&arm.body);
                }
            }
            E::ForEach(fe) => {
                let own = self.own(&fe.source);
                self.env.insert(fe.owner.id, (own.clone(), Own::fresh()));
                if !fe.local.mutable {
                    self.env.insert(fe.local.id, (own, Own::fresh()));
                }
                self.walk(&fe.body);
            }
            E::Lambda(..) => {}
            E::Return(value) => {
                let r = self.own(value);
                self.returned.join(r);
            }
            _ => {
                for child in expression.children() {
                    self.walk(child);
                }
            }
        }
    }

    pub(in crate::ownership) fn walk_children_except(
        &mut self,
        expression: &TypedExpr,
        skip: &TypedExpr,
    ) {
        for child in expression.children() {
            if !std::ptr::eq(child, skip) {
                self.walk(child);
            }
        }
    }
}

/// A31: the provenance facts of the functions of the module (`Own`, `OwnerScan`): what the result
/// of a complete call of each may hold, as the least fixed point over the calls. Every fact only
/// grows, so the iteration ends. A body is scanned again only when the fact of a function that it
/// names (calls, partially applies or lifts as a lambda) grew: a work list over the callers, which
/// starts from the last function so that a chain declared before its callees (`f1` calls `f2`
/// calls ... `fN`) settles in one pass rather than one function per pass over all of them. The
/// scans share what the types say (`OwnerScan::owner_type`).
pub(in crate::ownership) fn owner_facts(module: &CheckedModule) -> Vec<Own> {
    owner_facts_counted(module).0
}

/// `owner_facts`, with the number of body scans that it made (for the tests of its cost).
pub(in crate::ownership) fn owner_facts_counted(module: &CheckedModule) -> (Vec<Own>, usize) {
    let count = module.functions.len();
    let mut scans = 0;
    let mut facts = vec![Own::default(); count];
    let mut callers: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); count];
    for (id, function) in module.functions.iter().enumerate() {
        let mut pending = vec![&function.body];
        while let Some(expression) = pending.pop() {
            if let E::Function(crate::check::FunctionRef::User(callee))
            | E::GenericFunction(callee, _)
            | E::Closure(callee, _) = &expression.kind
                && *callee < count
            {
                callers[*callee].insert(id);
            }
            for child in expression.children() {
                pending.push(child);
            }
        }
    }
    let mut work: std::collections::VecDeque<usize> = (0..count).rev().collect();
    let mut queued = vec![true; count];
    let mut owner_types = BTreeMap::new();
    while let Some(id) = work.pop_front() {
        queued[id] = false;
        scans += 1;
        let function = &module.functions[id];
        let found = {
            let parameters = function
                .parameters
                .iter()
                .enumerate()
                .filter(|(_, parameter)| !parameter.mutable)
                .map(|(index, parameter)| (parameter.id, index));
            let mut scan = OwnerScan::new(module, &facts, parameters);
            scan.owner_types = std::mem::take(&mut owner_types);
            let mut found = scan.own(&function.body);
            found.join(scan.returned);
            owner_types = scan.owner_types;
            found
        };
        let mut joined = facts[id].clone();
        joined.join(found);
        if joined != facts[id] {
            facts[id] = joined;
            for &caller in &callers[id] {
                if !queued[caller] {
                    queued[caller] = true;
                    work.push_back(caller);
                }
            }
        }
    }
    (facts, scans)
}

/// A31: the immutable locals of `body` that are bound to a function value whose code the body
/// shows, with the expressions that the value may be (`Checker::known`): a lifted lambda, a named
/// function, a partial application of a named function or of a local that is known already and
/// whose every expression takes more arguments (`partial_heads`: `let g = chosen (ref p2)` after
/// `let chosen = cross`), another local, the argument of `Owned.function`, or an `if`, a `match`
/// or a block whose value is one of such. A call of the local runs one of them with the
/// environment that the local holds, so `Checker::apply_higher` substitutes their facts where it
/// would otherwise take the call for one of code that it does not see. The local is immutable and
/// its binding comes before every use, so the expressions name the code of every call. An
/// immutable local bound to an array literal of such values, or to a record literal, gives
/// `parts` the expressions that an element (`(local, None)`) or a field (`(local, Some(field))`)
/// may be: `hs[0] x` with `let hs = [\f -> f () + 1, \f -> f () * 2]` runs one of the two.
///
/// `projections` gets, for the subject of each `match` and each immutable local that a pattern
/// binds (a step of the pattern or a variable of an alternative), the expressions that give its
/// value: the matched value, and the projections of the subject that the code generation binds
/// (`PatternAlternative::bindings`), one for each alternative of an OR pattern
/// (`Checker::parameter_path`).
pub(in crate::ownership) fn known_functions<'a>(
    module: &CheckedModule,
    body: &'a TypedExpr,
    known: &mut BTreeMap<usize, Vec<&'a TypedExpr>>,
    parts: &mut BTreeMap<(usize, Option<usize>), Vec<&'a TypedExpr>>,
    bound: &mut BTreeMap<usize, &'a TypedExpr>,
    projections: &mut BTreeMap<usize, Vec<&'a TypedExpr>>,
) {
    pub(in crate::ownership) fn shown<'a>(
        module: &CheckedModule,
        value: &'a TypedExpr,
        found: &mut Vec<&'a TypedExpr>,
        known: &BTreeMap<usize, Vec<&'a TypedExpr>>,
    ) -> bool {
        match &value.peel_callable_cast().kind {
            E::Closure(..)
            | E::Function(crate::check::FunctionRef::User(_))
            | E::GenericFunction(..)
            | E::Local(_) => {
                found.push(value);
                true
            }
            E::Call(callee, arguments) => {
                if let Some(id) = known_callee(module, callee) {
                    if arguments.len() < module.functions[id].parameters.len() {
                        found.push(value);
                        return true;
                    }
                    return false;
                }
                // A partial application of a known local: every expression of the local takes
                // more arguments, so the call runs none of them yet.
                if let E::Local(id) = &callee.kind {
                    if partial_heads(module, known, *id, arguments.len()) {
                        found.push(value);
                        return true;
                    }
                    return false;
                }
                arguments.len() == 1
                    && builtin_called(module, callee) == Some(crate::check::Builtin::OwnedFunction)
                    && shown(module, &arguments[0], found, known)
            }
            E::If {
                then_branch,
                else_branch,
                ..
            } => {
                shown(module, then_branch, found, known) && shown(module, else_branch, found, known)
            }
            // The value of a `match` is that of one of its arms (`match n with | 0 -> cross | _ ->
            // cross3 (ref p3)`), and that of a block its result (`{ cross }`): the locals that
            // the block binds are immutable or give the whole function value's loans where an
            // argument names them (`Checker::bound_value`).
            E::Match(m) => {
                !m.arms.is_empty()
                    && m.arms
                        .iter()
                        .all(|arm| shown(module, &arm.body, found, known))
            }
            E::Block { result, .. } => shown(module, result, found, known),
            _ => false,
        }
    }
    let mut pending = vec![body];
    while let Some(expression) = pending.pop() {
        match &expression.kind {
            E::Block { bindings, .. } => {
                for (local, value) in bindings {
                    if local.mutable {
                        continue;
                    }
                    bound.insert(local.id, value);
                    let mut found = Vec::new();
                    if shown(module, value, &mut found, known) {
                        known.insert(local.id, found);
                        continue;
                    }
                    // An immutable array or record made of such values: an element or a field
                    // of it is one of them (nothing writes into an immutable local).
                    match &value.kind {
                        E::Array(elements) if !elements.is_empty() => {
                            let mut found = Vec::new();
                            if elements
                                .iter()
                                .all(|element| shown(module, element, &mut found, known))
                            {
                                parts.insert((local.id, None), found);
                            }
                        }
                        E::Record(fields) => {
                            for (field, value) in fields {
                                let mut found = Vec::new();
                                if shown(module, value, &mut found, known) {
                                    parts.insert((local.id, Some(*field)), found);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            E::Match(m) => {
                if !m.local.mutable {
                    projections.entry(m.local.id).or_default().push(&m.value);
                }
                for alternative in m.arms.iter().flat_map(|arm| &arm.alternatives) {
                    for step in &alternative.steps {
                        if let crate::check::PatternStep::Bind(local, value) = step
                            && !local.mutable
                        {
                            projections.entry(local.id).or_default().push(value);
                        }
                    }
                    for (local, projection) in &alternative.bindings {
                        if !local.mutable {
                            projections.entry(local.id).or_default().push(projection);
                        }
                    }
                }
            }
            E::Lambda(..) => continue,
            _ => {}
        }
        expression
            .try_for_each_child(&mut |child| {
                pending.push(child);
                Ok(())
            })
            .expect("collecting bindings cannot fail");
    }
}
