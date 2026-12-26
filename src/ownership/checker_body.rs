use super::*;

impl<'a, 'run> Checker<'a, 'run> {
    pub(in crate::ownership) fn eval_function_body(
        &mut self,
        body: &TypedExpr,
    ) -> Result<(Value, Vec<(Value, Span)>), Diagnostic> {
        self.bound_next = true;
        let mut result = self.eval_root(body)?;
        if self.reachable {
            self.absorb_hidden(0, &mut result, &body.ty, Some(body));
        } else {
            result = Value::empty_join();
        }
        let exits = std::mem::take(&mut self.return_flow.exits);
        let mut early = Vec::with_capacity(exits.len());
        for (edge_state, edge_val, edge_span) in exits {
            self.merge_reachable(&edge_state, true);
            join(&mut result, edge_val.clone());
            early.push((edge_val, edge_span));
        }
        Ok((result, early))
    }

    pub(in crate::ownership) fn callback_returns_closed(
        &self,
        expression: &TypedExpr,
        arity: usize,
    ) -> bool {
        if let E::Call(callee, arguments) = &expression.kind {
            return self.callback_returns_closed(callee, arity + arguments.len());
        }
        if let E::Binary(BinaryOp::Pipe, _, right) = &expression.kind {
            return self.callback_returns_closed(right, arity + 1);
        }
        let (body, parameters, captures) = match &expression.kind {
            E::Lambda(lam) => (
                lam.body.as_ref(),
                lam.parameters.as_slice(),
                lam.captures.as_slice(),
            ),
            E::Function(crate::check::FunctionRef::User(id))
            | E::GenericFunction(id, _)
            | E::Closure(id, _) => {
                if self.facts.revoked.get(*id) == Some(&true) {
                    return false;
                }
                let function = &self.module.functions[*id];
                (
                    &function.body,
                    &function.parameters[function.capture_count..],
                    &function.parameters[..function.capture_count],
                )
            }
            _ => return false,
        };
        if matches!(body.kind, E::Error) {
            return true;
        }
        if parameters.len() > arity {
            return parameters[..arity]
                .iter()
                .all(|parameter| !parameter.ty.contains_stored_reference(&self.module.types()));
        }
        if parameters.len() < arity {
            return false;
        }
        let mut locals: BTreeMap<_, _> = parameters
            .iter()
            .map(|parameter| {
                (
                    parameter.id,
                    !parameter.ty.contains_stored_reference(&self.module.types()),
                )
            })
            .collect();
        locals.extend(captures.iter().map(|capture| (capture.id, true)));
        closed(body, self.module, &self.facts.closed, &locals)
            && all_early_returns_closed(body, self.module, &self.facts.closed, &locals)
    }

    /// The builtin that `callee` is, or that the generated function it names calls on its own
    /// parameters after lowering (every builtin is called through one).
    pub(in crate::ownership) fn builtin_called(
        &self,
        callee: &TypedExpr,
    ) -> Option<crate::check::Builtin> {
        builtin_called(self.module, callee)
    }

    /// A28: the function whose call the pipeline `expression`, `x |> right`, completes, when its
    /// facts decide the loans of the result: `right` applies a function that has facts to all its
    /// arguments but the last, or is a unary function itself (`ref key |> make`).
    pub(in crate::ownership) fn piped_callee(
        &self,
        expression: &TypedExpr,
        right: &TypedExpr,
    ) -> Option<usize> {
        let (callee, arguments) = piped_application(right);
        let id = known_callee(self.module, callee)?;
        (retention_eligible(self.module, id)
            && arguments.len() + 1 == self.module.functions[id].parameters.len()
            && retention_applies(&expression.ty, &self.module.types()))
        .then_some(id)
    }

    /// The loans that `right`, the partial application of function `id` that a pipeline
    /// completes (or the unary function itself), passes to the result of the call: those of the
    /// callee and of each argument that the facts of `id` do not show to be temporary. Each
    /// argument is evaluated, and stays lent while the next ones are, as in `eval_call`.
    pub(in crate::ownership) fn eval_piped_arguments(
        &mut self,
        id: usize,
        right: &TypedExpr,
        live: &BTreeSet<usize>,
    ) -> Result<(Value, Vec<Value>), Diagnostic> {
        let (callee, arguments) = piped_application(right);
        let arg_lives = part_liveness(self.module, arguments.iter(), live);
        let after_callee = arg_lives.first().map_or(live, |(before, _)| before);
        let start = self.held.len();
        let mut pinned = BTreeSet::new();
        let mut result = self.eval(callee, Use::Consume, after_callee)?;
        if !result.loans.is_empty() {
            uses(callee, &mut pinned);
        }
        self.held.push(result.clone());
        for (index, argument) in arguments.iter().enumerate() {
            let (before, after) = &arg_lives[index];
            let mut step_before = before.clone();
            step_before.extend(pinned.iter().copied());
            self.retain_after_part(&step_before);
            let mut step_after = after.clone();
            step_after.extend(pinned.iter().copied());
            let mark = self.events.as_ref().map_or(0, |events| events.len());
            self.approved_exclusive_callback = super::call_facts::user_serial_callback_arity(
                self.module,
                &self.facts.serial_callbacks,
                id,
                index,
            );
            let value = self.eval(argument, Use::Consume, &step_after)?;
            self.approved_exclusive_callback = None;
            self.event_targets(mark, argument.span, callee);
            if !value.loans.is_empty()
                || matches!(
                    &argument.kind,
                    E::BorrowOperand(inner) if inner.ty.carries_loans(&self.module.types())
                )
            {
                uses(argument, &mut pinned);
            }
            if !self.facts.temporary(id, index) {
                result.absorb(&value);
            }
            self.exclusive_argument(argument, &value, argument.span)?;
            self.held.push(value);
        }
        let values = self.held.split_off(start + 1);
        self.held.truncate(start);
        result.regions = None;
        Ok((result, values))
    }

    /// A31: the stores of the pipeline `left |> right`, with `value` and `callee` the values of
    /// its sides (`arguments`, those of the arguments that `right` applies, when they were
    /// evaluated one by one): the facts of a named function that the pipeline completes, with the
    /// value of `right` standing for each argument that it applies when they were not, and the
    /// rule of a function value for anything else that the pipeline calls.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::ownership) fn pipe_stores(
        &mut self,
        left: &TypedExpr,
        right: &TypedExpr,
        value: &Value,
        callee: &Value,
        arguments: Option<Vec<Value>>,
        span: Span,
        live: &BTreeSet<usize>,
    ) {
        let (head, bound) = piped_application(right);
        if let Some(id) = known_callee(self.module, head) {
            let count = self.module.functions[id].parameters.len();
            if bound.len() + 1 < count {
                if self
                    .facts
                    .stores
                    .get(id)
                    .is_some_and(|s| !s.calls.is_empty())
                {
                    let mut all: Vec<Arg<'_>> = match arguments {
                        Some(values) if values.len() == bound.len() => bound
                            .iter()
                            .zip(values)
                            .map(|(argument, value)| Arg::of(Some(argument), value))
                            .collect(),
                        _ => bound
                            .iter()
                            .map(|argument| {
                                let own = self.bound_value(argument, callee);
                                Arg {
                                    approximate: true,
                                    pointing: own.is_some(),
                                    ..Arg::of(Some(argument), own.unwrap_or_else(|| callee.clone()))
                                }
                            })
                            .collect(),
                    };
                    all.push(self.argument(left, value.clone(), live));
                    self.bound_calls(id, &all, span);
                }
                return;
            }
            if bound.len() + 1 == count {
                if self.facts.stores.get(id).is_none_or(StoreFacts::is_empty) {
                    return;
                }
                let mut all: Vec<Arg<'_>> = match arguments {
                    Some(values) if values.len() == bound.len() => bound
                        .iter()
                        .zip(values)
                        .map(|(argument, value)| Arg::of(Some(argument), value))
                        .collect(),
                    // Each argument that the right side applies has the value of the whole function
                    // value, or the part of it that a reference to an exact place made
                    // (`bound_value`).
                    _ => bound
                        .iter()
                        .map(|argument| {
                            let own = self.bound_value(argument, callee);
                            Arg {
                                approximate: true,
                                pointing: own.is_some(),
                                ..Arg::of(Some(argument), own.unwrap_or_else(|| callee.clone()))
                            }
                        })
                        .collect(),
                };
                all.push(self.argument(left, value.clone(), live));
                self.apply_facts(id, &all, span, 0);
                return;
            }
        }
        let function = Arg::of(Some(right), callee.clone());
        let piped = self.argument(left, value.clone(), live);
        self.apply_higher(&function, &[piped], span, 0);
    }

    /// A28: whether `callee` is `share`, `downgrade` or `upgrade` of `Rc` or `Arc` (or the generated
    /// function that applies one). Each makes a new owner of the block that its first argument
    /// borrows, so its result holds what the block holds, not the borrow of the owner: the owner
    /// may move or be dropped while the result lives. `get` returns the borrow itself, and other
    /// builtins may pass their references to callbacks, so they keep every argument's loans.
    pub(in crate::ownership) fn reads_through(&self, callee: &TypedExpr) -> bool {
        reads_through(self.module, callee)
    }

    /// Whether the checked body, or a related one, lends a mutable cell (`lends_mutable`) or hands
    /// a value to code that the analysis does not see (`opaque_calls`, `opaque_bodies`): a store
    /// that the check does not track may then have put in the owner, or in a value that a lambda
    /// captured, what its loans miss, so nothing is read through the owner's borrow
    /// (`lending_bodies`).
    pub(in crate::ownership) fn body_lends_mutable(&mut self) -> bool {
        if let Some(lends) = self.lends_mutable {
            return lends;
        }
        let lends = lends_mutable(self.body, &self.module.types(), false) || {
            let found = opaque_calls(self.body, self.module, &mut BTreeMap::new());
            found.direct
                || found
                    .callees
                    .iter()
                    .any(|callee| self.facts.lending.opaque[*callee])
        };
        self.lends_mutable = Some(lends);
        lends
    }

    /// What a value read through the borrows `loans` holds, as `read_places` reads a place: a
    /// borrow of a local holds the loans that the local held when it was borrowed (its parents);
    /// a borrow from the caller, or of static data, says nothing about what its target holds, so
    /// it stands for itself.
    ///
    /// A borrow whose target holds a loan from the caller (an external loan: the target is a
    /// parameter, a capture of a lifted lambda, or a local that took a value from one) is not read
    /// through: it stands for itself, as before A28. The store facts make the loans of this body's
    /// own values complete (A31, the argument at `lends_mutable`), and, as defense in depth, the
    /// body lends no way to write and drops no value that may store what it holds
    /// (`body_lends_mutable`, `drops_stop_reads`). An external loan stands for what the caller's
    /// value holds, which this body cannot see: in `fn wrap arr = Arc.share (ref arr[0])`, a caller
    /// whose loans missed what it stored into `arr` (as with `Array.write` before A31) passes `arr`
    /// with the loans that it held before the store. Reading through, the share held only `arr`'s
    /// external loan, the caller's result held the caller's incomplete loans, and the share
    /// outlived the borrowed value. Kept as the borrow of `arr`, the share is a borrow of a local
    /// that `wrap` drops, which the check rejects as the A30 tip does.
    ///
    /// The result holds a copy of each loan read through, with the same place, mutability and
    /// parents: it keeps the same data borrowed, and the block checks and conflicts see it as they
    /// see the original. It is not the original because a live borrow of the owner (`Rc.get (ref
    /// shared)`, `let r = ref shared`) has the original as a parent, and a value that holds an
    /// exclusive (or caller-opaque) loan that some active loan reborrows cannot move; moving the
    /// new owner reborrows nothing. A borrow kept for itself stays the original, as it is without
    /// the read-through.
    pub(in crate::ownership) fn read_through(
        &mut self,
        loans: &BTreeSet<usize>,
    ) -> BTreeSet<usize> {
        let mut kept = BTreeSet::new();
        let mut held = BTreeSet::new();
        for &loan in loans {
            let through = self.read_through_loan(loan);
            let from_caller = !self.external.contains(&self.loans[loan].place.root)
                && through
                    .iter()
                    .any(|id| self.external.contains(&self.loans[*id].place.root));
            if from_caller {
                // A31: the borrow of the owner stands for a share of its block (`Loan::share`).
                kept.extend(self.share_loans(&BTreeSet::from([loan])));
            } else {
                held.extend(through);
            }
        }
        let copies: Vec<usize> = held
            .into_iter()
            .map(|id| {
                let mut copy = self.loans[id].clone();
                // Inside `Drop.drop`, a borrow of a place of the dropped value stands for a share
                // of its block (`share_loans`).
                if self.drop_root == Some(copy.place.root) && !copy.mutable {
                    copy.share = true;
                }
                self.loans.push(copy);
                self.loans.len() - 1
            })
            .collect();
        kept.extend(copies);
        kept
    }

    /// A31: copies of the loans `loans` that stand for shares of the blocks that their places
    /// own (`Loan::share`): what the result of `Rc.share (ref owner)` and its kin holds when the
    /// check does not read through the borrow of the owner. A copy keeps the same data borrowed,
    /// as the original does, and has it as its parent.
    ///
    /// Inside `Drop.drop`, the borrow of a place of the dropped value (`Arc.share (ref s.out)`) is
    /// A31/A34 (`shareparam`): marks non-mutable loans (including external reference-parameter
    /// loans) with `Loan::share = true`, because a share owns the heap block rather than borrowing
    /// the local or parameter itself.
    pub(in crate::ownership) fn share_loans(&mut self, loans: &BTreeSet<usize>) -> BTreeSet<usize> {
        self.share_loans_marked(loans, false)
    }

    pub(in crate::ownership) fn share_loans_marked(
        &mut self,
        loans: &BTreeSet<usize>,
        direct: bool,
    ) -> BTreeSet<usize> {
        let mut pending: Vec<usize> = loans.iter().copied().collect();
        let mut seen = BTreeSet::new();
        while let Some(cur) = pending.pop() {
            if !seen.insert(cur) {
                continue;
            }
            self.fresh_locals.remove(&self.loans[cur].place.root);
            pending.extend(self.loans[cur].parents.iter().copied());
        }
        loans
            .iter()
            .map(|&id| {
                let root = self.loans[id].place.root;
                if is_static_root(root) || self.loans[id].mutable {
                    return id;
                }
                let mut copy = self.loans[id].clone();
                copy.share = true;
                copy.parents.insert(id);
                self.loans.push(copy);
                let created = self.loans.len() - 1;
                if direct {
                    self.direct_shares.insert(created);
                }
                created
            })
            .collect()
    }

    /// The loans that the target of the borrow `loan` holds (`read_through`).
    pub(in crate::ownership) fn read_through_loan(&self, loan: usize) -> BTreeSet<usize> {
        let mut held = BTreeSet::new();
        let mut pending = vec![loan];
        let mut seen = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let loan = &self.loans[id];
            if self.external.contains(&loan.place.root) || is_static_root(loan.place.root) {
                held.insert(id);
                continue;
            }
            // A reborrow of the same place, as `(ref shared) |> Arc.share` makes, has the borrow
            // that it reborrows as a parent: read through that one too.
            for parent in &loan.parents {
                if self.loans[*parent].place == loan.place {
                    pending.push(*parent);
                } else {
                    held.insert(*parent);
                }
            }
        }
        held
    }

    /// What `Mutex.with_lock` returns when `callee` is that builtin, or the generated function
    /// that calls it after lowering: the type after its lock and callback, which is a function
    /// when the callback's result is one (F10). The same holds for the callbacks that run under
    /// the locks of TZ06, `RwMutex.with_read`, `RwMutex.with_write` and the body of
    /// `Cond.wait_with`. Also the index of that callback among the arguments.
    pub(in crate::ownership) fn locked_result(&self, callee: &TypedExpr) -> Option<(Type, usize)> {
        use crate::check::Builtin::{
            AnchorRead, AnchorReadShared, AnchorUpdate, CondWaitWith, MutexWith, OnceValueGet,
            RwMutexWithRead, RwMutexWithWrite,
        };
        let builtin = self.builtin_called(callee)?;
        let callback = match builtin {
            AnchorRead | AnchorReadShared | AnchorUpdate => 0,
            MutexWith | RwMutexWithRead | RwMutexWithWrite | OnceValueGet => 1,
            CondWaitWith => 3,
            _ => return None,
        };
        match &callee.ty {
            Type::Function(parameters, _)
                if matches!(builtin, AnchorRead | AnchorReadShared) && parameters.len() >= 2 =>
            {
                Some((callee.ty.after_arguments(2), callback))
            }
            Type::Function(parameters, _) if builtin == AnchorUpdate && !parameters.is_empty() => {
                match &parameters[0] {
                    Type::Function(cb_params, _) if !cb_params.is_empty() => {
                        Some((cb_params[0].clone(), callback))
                    }
                    _ => None,
                }
            }
            // `OnceValue.get` keeps what its initializer returns in the cell, which outlives the
            // call: that value, the `'a` of the borrowed `OnceValue<'a>`, is the one checked (TZ06;
            // a curried initializer's own type is flattened).
            Type::Function(parameters, _) if builtin == OnceValueGet && parameters.len() > 1 => {
                match &parameters[0] {
                    Type::Reference(cell, _) => match cell.as_ref() {
                        Type::Record(_, arguments) if arguments.len() == 1 => {
                            Some((arguments[0].clone(), callback))
                        }
                        _ => None,
                    },
                    _ => None,
                }
            }
            Type::Function(parameters, _) if parameters.len() > callback => {
                Some((callee.ty.after_arguments(callback + 1), callback))
            }
            _ => None,
        }
    }

    pub(in crate::ownership) fn anchored_value(&self, callee: &TypedExpr) -> Option<Type> {
        match &callee.ty {
            Type::Function(parameters, _)
                if matches!(
                    self.builtin_called(callee),
                    Some(
                        crate::check::Builtin::AnchorCreate
                            | crate::check::Builtin::AnchorCreateShared
                    )
                ) =>
            {
                parameters.first().cloned()
            }
            _ => None,
        }
    }

    /// The type of the item that `callee` puts in a channel when it is `DataChannel.send` (F10),
    /// `Channel.send` or `Channel.try_send` (TZ03), or the generated function that calls one. The
    /// item stays in the channel after the call.
    pub(in crate::ownership) fn sent_item(&self, callee: &TypedExpr) -> Option<Type> {
        use crate::check::Builtin::{
            ChannelSend, ChannelTrySend, DataChannelSend, SendOnlySend, SendOnlyTrySend,
        };
        match &callee.ty {
            Type::Function(parameters, _)
                if matches!(
                    self.builtin_called(callee),
                    Some(
                        DataChannelSend
                            | ChannelSend
                            | ChannelTrySend
                            | SendOnlySend
                            | SendOnlyTrySend
                    )
                ) && parameters.len() >= 2 =>
            {
                Some(parameters[1].clone())
            }
            _ => None,
        }
    }

    /// A parameter of the generated function that applies a builtin to its own parameters
    /// (`$builtin`): it passes on what its callers gave it, and they are checked. Other generated
    /// locals, such as the result of `do!` or the pipeline topic `$`, hold what the program put in
    /// them (A30, GD70).
    pub(in crate::ownership) fn is_builtin_wrapper_parameter(&self, argument: &TypedExpr) -> bool {
        self.builtin_wrapper
            && matches!(&argument.kind, E::Local(id)
                if self.state.locals.get(id).is_some_and(|(local, _)| local.provenance == crate::syntax::Provenance::Generated))
    }

    /// Whether the tasks of a parallel operation that share the borrow `argument`, which evaluated
    /// to `value`, could reach a borrowed environment through it (F10). The loans of a place that
    /// is borrowed have the loans of the place as parents, and a loan of an external place says
    /// nothing about what the place holds. A temporary is borrowed where it is made, so the loans
    /// in `value` are the loans that the temporary holds itself: a loan with no parents on a plain
    /// local does not prove the environment owned, because the closure, not the local, is shared.
    pub(in crate::ownership) fn shares_borrowed_environment(
        &self,
        argument: &TypedExpr,
        value: &Value,
    ) -> bool {
        (matches!(argument.kind, E::BorrowOperand(_)) && !value.loans.is_empty())
            || value.loans.iter().any(|id| {
                !self.loans[*id].parents.is_empty()
                    || self.external.contains(&self.loans[*id].place.root)
            })
    }

    pub(in crate::ownership) fn is_copy(&self, ty: &Type) -> bool {
        if matches!(ty, Type::Record(_, arguments) | Type::Union(_, arguments) if !arguments.iter().any(Type::contains_var_or_infer))
        {
            return ty.is_copy(&self.module.types());
        }
        if self.module.types().recursive(ty) || ty.is_noncopy_record(&self.module.types()) {
            return false;
        }
        match ty {
            Type::Variable(name) => self.copy_variables.contains(name),
            Type::Array(element) | Type::List(element) | Type::FixedArray(element, _) => {
                self.is_copy(element)
            }
            Type::Tuple(elements) => elements.iter().all(|ty| self.is_copy(ty)),
            Type::Record(id, arguments) if !arguments.is_empty() => self
                .module
                .types()
                .record_fields(*id, arguments)
                .iter()
                .all(|ty| self.is_copy(ty)),
            Type::Union(id, arguments) if !arguments.is_empty() => self
                .module
                .types()
                .union_payloads(*id, arguments)
                .iter()
                .flatten()
                .all(|ty| self.is_copy(ty)),
            _ => ty.is_copy(&self.module.types()),
        }
    }

    pub(in crate::ownership) fn require_copy(&mut self, ty: &Type) -> bool {
        if ty.is_noncopy_record(&self.module.types()) {
            return false;
        }
        if self.module.types().recursive(ty) {
            return false;
        }
        if !self.infer {
            return false;
        }
        match ty {
            Type::Variable(name) => {
                self.copy_variables.insert(name.clone());
                true
            }
            Type::Array(element) | Type::List(element) | Type::FixedArray(element, _) => {
                self.require_copy(element)
            }
            Type::Tuple(elements) => {
                let mut changed = false;
                for ty in elements {
                    changed |= self.require_copy(ty);
                }
                changed
            }
            Type::Record(id, arguments) if !arguments.is_empty() => {
                if !arguments.iter().any(Type::contains_var_or_infer) {
                    return false;
                }
                let mut changed = false;
                for ty in self.module.types().record_fields(*id, arguments) {
                    changed |= self.require_copy(&ty);
                }
                changed
            }
            Type::Union(id, arguments) if !arguments.is_empty() => {
                if !arguments.iter().any(Type::contains_var_or_infer) {
                    return false;
                }
                let mut changed = false;
                for ty in self
                    .module
                    .types()
                    .union_payloads(*id, arguments)
                    .into_iter()
                    .flatten()
                {
                    changed |= self.require_copy(&ty);
                }
                changed
            }
            _ => false,
        }
    }

    fn covered_by_overwritten(moved: &Place, place: &Place, overwritten: &BTreeSet<usize>) -> bool {
        moved.root == place.root
            && moved.fields.starts_with(&place.fields)
            && moved
                .fields
                .get(place.fields.len())
                .is_some_and(|field| overwritten.contains(field))
    }

    fn field_moved_whole(&self, place: &Place, field: usize) -> bool {
        self.state.moved.keys().any(|moved| {
            moved.root == place.root
                && moved.fields.len() == place.fields.len() + 1
                && moved.fields.starts_with(&place.fields)
                && moved.fields[place.fields.len()] == field
        })
    }

    pub(in crate::ownership) fn revive_generic_moves(&mut self, place: &Place) {
        self.revive_generic_moves_except(place, None);
    }

    fn revive_generic_moves_except(
        &mut self,
        place: &Place,
        overwritten: Option<&BTreeSet<usize>>,
    ) {
        let moved: Vec<_> = self
            .state
            .generic_moves
            .iter()
            .filter(|(moved, _)| {
                moved.overlaps(place)
                    && !overwritten.is_some_and(|overwritten| {
                        Self::covered_by_overwritten(moved, place, overwritten)
                    })
            })
            .map(|(moved, ty)| (moved.clone(), ty.clone()))
            .collect();
        for (moved, ty) in moved {
            if self.require_copy(&ty) {
                self.state.moved.remove(&moved);
                if moved.fields.is_empty() {
                    self.state.moved_always.remove(&moved.root);
                }
                self.state.generic_moves.remove(&moved);
            }
        }
    }

    pub(in crate::ownership) fn loan(
        &mut self,
        place: Place,
        mutable: bool,
        mut parents: BTreeSet<usize>,
        span: Span,
    ) -> usize {
        if let Some((_, value)) = self.state.locals.get(&place.root) {
            parents.extend(&value.loans);
        }
        let id = self.loans.len();
        self.loans.push(Loan {
            place,
            mutable,
            parents,
            view: None,
            span,
            share: false,
        });
        id
    }

    /// The loans that a parameter's value holds from its caller: one per region slot (A12 D7).
    /// Exclusive references and the exclusive regions of records allow writes (A13). A parameter
    /// written `ref {r} T {s}` also has a loan for the borrows inside its target, which reads of
    /// borrowed data through the reference return (A13 Phase 2).
    #[inline(never)]
    pub(in crate::ownership) fn external_loans(
        &mut self,
        parameter: &Local,
        index: usize,
        slots: Option<&RegionSlots>,
        value: &mut Value,
    ) {
        let root = usize::MAX - parameter.id;
        self.external.insert(root);
        let target = slots.is_some_and(|slots| slots.targets.get(index) == Some(&true));
        let count = if target {
            2
        } else {
            self.region_count(&parameter.ty)
        };
        let (exclusive, targets) = match &parameter.ty {
            Type::Reference(_, mutable) => (RegionMask::from(*mutable), vec![2]),
            Type::Record(id, _) => {
                let record = &self.module.records[*id];
                (record.exclusive_regions, record.region_targets.clone())
            }
            Type::Union(id, _) => {
                let union = &self.module.unions[*id];
                let exclusive = if union.exclusive_regions != 0 {
                    union.exclusive_regions
                } else {
                    RegionMask::from(parameter.ty.reaches_exclusive(&self.module.types()))
                };
                (exclusive, union.region_targets.clone())
            }
            _ => (0, Vec::new()),
        };
        let mut loans = Vec::new();
        for slot in 0..count {
            let fields = if count >= 2 {
                vec![region_field(slot)]
            } else {
                Vec::new()
            };
            let place = Place {
                root,
                fields,
                through_drop: false,
                non_record_step: false,
                element_step: false,
            };
            let mutable = exclusive & (1 << slot) != 0;
            loans.push(self.loan(place, mutable, BTreeSet::new(), parameter.span));
        }
        if target {
            value.loans = BTreeSet::from([loans[0]]);
        } else {
            value.loans = loans.iter().copied().collect();
            if count >= 2 {
                value.regions = Some(loans.iter().map(|id| BTreeSet::from([*id])).collect());
            }
        }
        let regions = slots
            .and_then(|slots| slots.parameters.get(index))
            .filter(|regions| regions.len() == count);
        for (slot, region) in regions.into_iter().flatten().enumerate() {
            self.slots.entry((root, slot)).or_default().region = *region;
        }
        if count < 2 || (!target && targets.len() != count) {
            return;
        }
        for (slot, mask) in targets.iter().enumerate() {
            let entry = self.slots.entry((root, slot)).or_default();
            for target in mask_slots(*mask).filter(|target| *target < count) {
                entry.target.insert(loans[target]);
                entry
                    .target_regions
                    .extend(regions.and_then(|regions| regions[target]));
            }
        }
    }

    /// A returned borrow comes from a parameter and, under a named result region, from an
    /// input slot with that region. Loans are checked in id order. The target slot of a result
    /// written `ref {r} T {s}` holds no loans of the result's own (A13 Phase 2).
    #[inline(never)]
    pub(in crate::ownership) fn check_result(
        &self,
        parameters: impl Clone + Iterator<Item = &'a Local>,
        body: &TypedExpr,
        task: bool,
        contract: Contract<'_>,
        result: Value,
    ) -> Result<(), Diagnostic> {
        let region_sources = contract.result;
        let result_target = contract.slots.is_some_and(|slots| slots.result_target);
        let slots = self.slots(&result, &body.ty);
        let exclusive_capture_roots: BTreeSet<usize> = parameters
            .clone()
            .take(contract.captures)
            .filter(|parameter| matches!(parameter.ty, Type::Reference(_, true)))
            .map(|parameter| usize::MAX - parameter.id)
            .collect();
        for id in &result.loans {
            let place = &self.loans[*id].place;
            if self.reported.contains(&place.root) {
                continue;
            }
            if exclusive_capture_roots.contains(&place.root) {
                return Err(error(
                    DiagnosticKind::BorrowOutlivesBlock,
                    "a callback that captures an exclusive borrow cannot return a value that borrows from that exclusive capture; a later invocation could replace or mutate the target while the returned borrow is still live",
                    body.span,
                )
                .with_help(
                    "clone or copy the value inside the callback before returning it, or return a borrow from a callback parameter instead",
                ));
            }
            // Static data lives for the whole run, so a result may borrow it (D11 Phase 2); a
            // task's result still holds no borrow.
            if is_static_root(place.root) && !task {
                continue;
            }
            if task || !self.external.contains(&place.root) {
                let mut diagnostic = error(
                    DiagnosticKind::TaskResultRetainsBorrow,
                    if task {
                        "the result of a tzroutine body cannot retain borrowed values"
                    } else {
                        "cannot return a reference to a local value"
                    },
                    body.span,
                );
                if !task
                    && matches!(
                        &self.body.kind,
                        E::Call(callee, _)
                            if known_callee(self.module, callee)
                                .is_some_and(|id| self.module.functions[id].origin.arithmetic_method)
                    )
                {
                    diagnostic = diagnostic.with_help(
                        "an operator result borrows its operands when its instance captures them; move the field reads into a helper 'def' taking 'own' parameters",
                    );
                }
                return Err(if task {
                    diagnostic
                } else {
                    self.escape(
                        *id,
                        body.span,
                        "'{name}' is declared here and is dropped when the function returns",
                        diagnostic,
                    )
                    .with_help(
                        "return the value itself, or return a reference that comes from a reference parameter",
                    )
                });
            }
            let Some(sources) = region_sources else {
                continue;
            };
            let owner = parameters
                .clone()
                .position(|parameter| usize::MAX - parameter.id == place.root);
            let slot = place_slot(place);
            for (index, allowed) in sources.iter().enumerate() {
                if result_target && index == 1 {
                    continue;
                }
                let held = slots
                    .is_none_or(|slots| slots.get(index).is_some_and(|loans| loans.contains(id)));
                if held && !owner.is_some_and(|owner| allowed.contains(&(owner, slot))) {
                    return Err(error(
                        DiagnosticKind::ResultRegionMismatch,
                        "returned borrow does not match the declared result region; return a borrow from an input with that region",
                        body.span,
                    ));
                }
            }
        }
        if !exclusive_capture_roots.is_empty() {
            for id in &self.state.kept_elsewhere {
                let root = self.loans[*id].place.root;
                if !self.reported.contains(&root) && exclusive_capture_roots.contains(&root) {
                    return Err(error(
                        DiagnosticKind::BorrowOutlivesBlock,
                        "a callback that captures an exclusive borrow cannot store a borrow of that exclusive capture outside the callback; a later invocation could replace or mutate the target while the stored borrow is still live",
                        self.loans[*id].span,
                    ));
                }
            }
        }
        Ok(())
    }

    /// The region slots of a value of `ty`: the regions of a record or union with several, otherwise 1.
    pub(in crate::ownership) fn region_count(&self, ty: &Type) -> usize {
        match ty {
            Type::Record(id, _) if self.module.records[*id].region_count >= 2 => {
                self.module.records[*id].region_count
            }
            Type::Union(id, _) if self.module.unions[*id].region_count >= 2 => {
                self.module.unions[*id].region_count
            }
            _ => 1,
        }
    }

    /// The loans of each region slot of `value`, when they partition its loans for `ty`.
    pub(in crate::ownership) fn slots<'v>(
        &self,
        value: &'v Value,
        ty: &Type,
    ) -> Option<&'v [BTreeSet<usize>]> {
        let slots = value.regions.as_deref()?;
        let count = self.region_count(ty);
        (count >= 2
            && slots.len() == count
            && slots.iter().flatten().copied().collect::<BTreeSet<_>>() == value.loans)
            .then_some(slots)
    }

    /// The loans of the slots in `mask`, or every loan when `value` has no valid slots.
    pub(in crate::ownership) fn slot_loans(
        &self,
        value: &Value,
        ty: &Type,
        mask: RegionMask,
    ) -> BTreeSet<usize> {
        match self.slots(value, ty) {
            Some(slots) => mask_slots(mask)
                .filter_map(|slot| slots.get(slot))
                .flatten()
                .copied()
                .collect(),
            None => value.loans.clone(),
        }
    }

    /// The value of the field/case path `path` of `value`, a value of type `root`, with type `ty`:
    /// only the loans of the slots that the path reaches, and their slots when `ty` has several.
    #[inline(never)]
    pub(in crate::ownership) fn project(
        &self,
        value: &Value,
        root: &Type,
        path: &[ProjectionStep],
        ty: &Type,
    ) -> Value {
        let Some(slots) = self.slots(value, root) else {
            return Value {
                loans: value.loans.clone(),
                regions: None,
                closed_result: value.closed_result,
                through: value.through.clone(),
                stored: value.stored.clone(),
                non_direct_share: true,
            };
        };
        let records = &self.module.records;
        let unions = &self.module.unions;
        let types = self.module.types();
        // For each slot of the current type, the root slots it may hold.
        let mut maps: Vec<RegionMask> = (0..slots.len()).map(|slot| 1 << slot).collect();
        let mut current = root.clone();
        for &step in path {
            let step_result = match (&current, step) {
                (Type::Record(id, arguments), ProjectionStep::Field(field))
                    if records[*id].region_count >= 2 && field < records[*id].fields.len() =>
                {
                    let next = types.record_fields(*id, arguments).swap_remove(field);
                    Some((next, &records[*id].field_regions[field]))
                }
                (Type::Union(id, arguments), ProjectionStep::Case(case_id))
                    if unions[*id].region_count >= 2 && case_id < unions[*id].cases.len() =>
                {
                    types
                        .union_payload(*id, arguments, case_id)
                        .map(|next| (next, &unions[*id].case_regions[case_id]))
                }
                _ => None,
            };
            let Some((next, masks)) = step_result else {
                maps = vec![maps.iter().fold(0, |all, mask| all | mask)];
                break;
            };
            let via = |mask: RegionMask| {
                mask_slots(mask).fold(0, |all, slot| all | maps.get(slot).copied().unwrap_or(0))
            };
            maps = if masks.len() >= 2 && masks.len() == self.region_count(&next) {
                masks.iter().map(|mask| via(*mask)).collect()
            } else {
                vec![masks.iter().fold(0, |all, mask| all | via(*mask))]
            };
            current = next;
        }
        let loans = |mask: RegionMask| -> BTreeSet<usize> {
            mask_slots(mask)
                .filter_map(|slot| slots.get(slot))
                .flatten()
                .copied()
                .collect()
        };
        let mut projected = if maps.len() >= 2 && maps.len() == self.region_count(ty) {
            let regions: Box<[_]> = maps.iter().map(|mask| loans(*mask)).collect();
            Value {
                loans: regions.iter().flatten().copied().collect(),
                regions: Some(regions),
                closed_result: value.closed_result,
                through: BTreeSet::new(),
                stored: BTreeSet::new(),
                non_direct_share: true,
            }
        } else {
            Value {
                loans: loans(maps.iter().fold(0, |all, mask| all | mask)),
                regions: None,
                closed_result: value.closed_result,
                through: BTreeSet::new(),
                stored: BTreeSet::new(),
                non_direct_share: true,
            }
        };
        projected.through = value
            .through
            .intersection(&projected.loans)
            .copied()
            .collect();
        projected.stored = value
            .stored
            .intersection(&projected.loans)
            .copied()
            .collect();
        projected
    }

    pub(in crate::ownership) fn projection_steps(
        &self,
        expression: &TypedExpr,
        place: &Place,
        direct: bool,
    ) -> Vec<ProjectionStep> {
        let field_step = |field: usize| {
            if field < REGION_SLOT + 1 - MAX_RECORD_REGIONS {
                ProjectionStep::Field(field)
            } else {
                ProjectionStep::Other
            }
        };
        let allow_case = direct || self.exact_place(expression);
        let mut tail = Vec::new();
        let mut cur = expression;
        loop {
            match &cur.kind {
                E::Field(inner, field) => {
                    tail.push(ProjectionStep::Field(*field));
                    cur = inner;
                }
                E::UnionPayload {
                    value: inner,
                    case_id,
                } => {
                    tail.push(if allow_case {
                        ProjectionStep::Case(*case_id)
                    } else {
                        ProjectionStep::Other
                    });
                    cur = inner;
                }
                E::Index(inner, _) | E::ListTail(inner, _) => {
                    tail.push(ProjectionStep::Other);
                    cur = inner;
                }
                E::Local(id) if *id == place.root && !self.state.aliases.contains_key(id) => {
                    tail.reverse();
                    return tail;
                }
                _ => {
                    let prefix_len = place.fields.len().saturating_sub(tail.len());
                    let mut steps: Vec<_> = place.fields[..prefix_len]
                        .iter()
                        .copied()
                        .map(field_step)
                        .collect();
                    tail.reverse();
                    steps.extend(tail);
                    return steps;
                }
            }
        }
    }

    /// The value that reading `place` yields from its owner's stored value: only the reached
    /// region slots of an immutable local with several regions (A12 D6, A46).
    #[inline(never)]
    pub(in crate::ownership) fn stored_value(
        &self,
        expression: &TypedExpr,
        place: &Place,
        direct: bool,
        ty: &Type,
        single: bool,
    ) -> Option<Value> {
        let (local, stored) = self.state.locals.get(&place.root)?;
        Some(
            if single && !local.mutable && self.region_count(&local.ty) >= 2 {
                let steps = self.projection_steps(expression, place, direct);
                self.project(stored, &local.ty, &steps, ty)
            } else {
                Value {
                    loans: stored.loans.clone(),
                    through: stored.through.clone(),
                    stored: stored.stored.clone(),
                    ..Value::default()
                }
            },
        )
    }

    /// The value of a field or case payload read from the temporary aggregate `record`.
    #[inline(never)]
    pub(in crate::ownership) fn field_value(&self, expression: &TypedExpr, record: Value) -> Value {
        match &expression.kind {
            E::Field(inner, index) if self.region_count(&inner.ty) >= 2 => self.project(
                &record,
                &inner.ty,
                &[ProjectionStep::Field(*index)],
                &expression.ty,
            ),
            E::UnionPayload {
                value: inner,
                case_id,
            } if self.region_count(&inner.ty) >= 2 => self.project(
                &record,
                &inner.ty,
                &[ProjectionStep::Case(*case_id)],
                &expression.ty,
            ),
            _ => Value {
                regions: None,
                ..record
            },
        }
    }

    /// A record literal or update: every field's loans, kept per region slot (A12, A43).
    #[inline(never)]
    pub(in crate::ownership) fn record_value(
        &mut self,
        expression: &TypedExpr,
        live: &BTreeSet<usize>,
        _during: &BTreeSet<usize>,
    ) -> Result<Value, Diagnostic> {
        let module = self.module;
        let (base, fields) = match &expression.kind {
            E::Record(fields) => (None, fields.as_slice()),
            E::RecordUpdate { base, fields } => (Some(base.as_ref()), fields.as_slice()),
            _ => unreachable!("record values are literals or updates"),
        };
        let field_regions = match &expression.ty {
            Type::Record(id, _) if module.records[*id].region_count >= 2 => {
                Some(&module.records[*id].field_regions)
            }
            _ => None,
        };
        let mut slots =
            field_regions.map(|_| vec![BTreeSet::new(); self.region_count(&expression.ty)]);
        let mut result = Value::default();
        let start = self.held.len();
        if let Some(base) = base.filter(|base| Self::is_place(base)) {
            let overwritten: BTreeSet<usize> = fields.iter().map(|(index, _)| *index).collect();
            let mut after_fields = live.clone();
            uses(base, &mut after_fields);
            let part_lives =
                part_liveness(self.module, fields.iter().map(|(_, f)| f), &after_fields);
            let mut pinned = BTreeSet::new();
            let mut updates = Vec::with_capacity(fields.len());
            for (pos, (index, field)) in fields.iter().enumerate() {
                let (before, after) = &part_lives[pos];
                if pos > 0 {
                    let mut step_before = before.clone();
                    step_before.extend(pinned.iter().copied());
                    self.retain_after_part(&step_before);
                }
                let mut field_live = after.clone();
                field_live.extend(pinned.iter().copied());
                let value = self.eval(field, Use::Consume, &field_live)?;
                if !value.loans.is_empty() {
                    uses(field, &mut pinned);
                }
                self.held.push(value.clone());
                updates.push((*index, field, value));
            }
            if !fields.is_empty() {
                let mut keep = after_fields.clone();
                keep.extend(pinned.iter().copied());
                self.retain_after_part(&keep);
            }
            let base_value =
                self.read_record_update_base(base, &expression.ty, &overwritten, &after_fields)?;
            if let Some(slots) = slots.as_mut() {
                for (slot, loans) in slots.iter_mut().enumerate() {
                    loans.extend(self.slot_loans(&base_value, &expression.ty, 1 << slot));
                }
            }
            result.absorb(&base_value);
            for (index, field, value) in updates {
                if let (Some(slots), Some(field_regions)) = (slots.as_mut(), field_regions) {
                    let masks = &field_regions[index];
                    if masks.len() >= 2 && masks.len() == self.region_count(&field.ty) {
                        for (inner, mask) in masks.iter().enumerate() {
                            let loans = self.slot_loans(&value, &field.ty, 1 << inner);
                            for slot in mask_slots(*mask) {
                                slots[slot].extend(&loans);
                            }
                        }
                    } else {
                        let mask = masks.iter().fold(0, |all, mask| all | mask);
                        for slot in mask_slots(mask) {
                            slots[slot].extend(&value.loans);
                        }
                    }
                }
                result.absorb(&value);
            }
            self.held.truncate(start);
            result.regions = slots.map(Vec::into_boxed_slice);
            return Ok(result);
        }
        let parts: Vec<(Option<usize>, &TypedExpr)> = base
            .map(|base| (None, base))
            .into_iter()
            .chain(fields.iter().map(|(index, value)| (Some(*index), value)))
            .collect();
        let part_lives = part_liveness(self.module, parts.iter().map(|(_, expr)| *expr), live);
        let mut pinned = BTreeSet::new();
        for (pos, (index, field)) in parts.iter().enumerate() {
            let (before, after) = &part_lives[pos];
            if pos > 0 {
                let mut step_before = before.clone();
                step_before.extend(pinned.iter().copied());
                self.retain_after_part(&step_before);
            }
            let mut field_live = after.clone();
            field_live.extend(pinned.iter().copied());
            let value = self.eval(field, Use::Consume, &field_live)?;
            if !value.loans.is_empty() {
                uses(field, &mut pinned);
            }
            if let (Some(slots), Some(field_regions)) = (slots.as_mut(), field_regions) {
                match index {
                    None => {
                        for (slot, loans) in slots.iter_mut().enumerate() {
                            loans.extend(self.slot_loans(&value, &expression.ty, 1 << slot));
                        }
                    }
                    Some(index) => {
                        let masks = &field_regions[*index];
                        if masks.len() >= 2 && masks.len() == self.region_count(&field.ty) {
                            for (inner, mask) in masks.iter().enumerate() {
                                let loans = self.slot_loans(&value, &field.ty, 1 << inner);
                                for slot in mask_slots(*mask) {
                                    slots[slot].extend(&loans);
                                }
                            }
                        } else {
                            let mask = masks.iter().fold(0, |all, mask| all | mask);
                            for slot in mask_slots(mask) {
                                slots[slot].extend(&value.loans);
                            }
                        }
                    }
                }
            }
            result.absorb(&value);
            self.held.push(value);
        }
        self.held.truncate(start);
        result.regions = slots.map(Vec::into_boxed_slice);
        Ok(result)
    }

    #[inline(never)]
    fn read_record_update_base(
        &mut self,
        base: &TypedExpr,
        record_ty: &Type,
        overwritten: &BTreeSet<usize>,
        live: &BTreeSet<usize>,
    ) -> Result<Value, Diagnostic> {
        let Type::Record(record_id, record_args) = record_ty else {
            unreachable!("record update requires a record type")
        };
        let record_id = *record_id;
        let field_types = self.module.types().record_fields(record_id, record_args);
        let field_regions = (self.module.records[record_id].region_count >= 2)
            .then_some(&self.module.records[record_id].field_regions);
        let places = self.place(base, live)?;
        self.note_copy(base, base.span, read_kind(base), true, None);
        let mut moving = !self.is_copy(&base.ty);
        if moving
            && matches!(
                base.kind,
                E::Index(..) | E::ListTail(..) | E::Dereference(_)
            )
            && self.require_copy(&base.ty)
        {
            moving = false;
        }
        if moving && matches!(base.kind, E::Index(..)) {
            return Err(error(
                DiagnosticKind::MoveOutOfCollectionElement,
                "cannot move a non-Copy element out of an array or list; borrow the element instead",
                base.span,
            ));
        }
        let mut value = Value {
            closed_result: std::array::from_fn(|index| {
                places.iter().all(|(place, _)| {
                    place.fields.is_empty()
                        && self
                            .state
                            .locals
                            .get(&place.root)
                            .is_some_and(|(_, value)| value.closed_result[index])
                })
            }),
            ..Value::default()
        };
        let single = places.len() == 1;
        for (place, via) in places {
            self.revive_generic_moves_except(&place, Some(overwritten));
            if moving
                && (!via.is_empty()
                    || place.fields.contains(&ELEMENT)
                    || place.through_drop
                    || self
                        .active()
                        .iter()
                        .any(|id| self.loans[*id].place.overlaps(&place)))
            {
                self.require_copy(&base.ty);
            }
            moving = !self.is_copy(&base.ty);
            if moving && place.fields.contains(&ELEMENT) {
                return Err(error(
                    DiagnosticKind::MoveOutOfCollectionElement,
                    "cannot move a non-Copy value out of an array or list element; borrow it instead",
                    base.span,
                ));
            }
            if moving && !via.is_empty() {
                self.note_list_view_move(&via);
                return Err(error(
                    DiagnosticKind::MoveOutOfReferenceBinding,
                    if via.iter().any(|id| self.loans[*id].view.is_some()) {
                        "cannot move a non-Copy pattern variable bound through a reference or a collection element; borrow it with 'ref' instead"
                    } else {
                        "cannot move a non-Copy value out of a reference"
                    },
                    base.span,
                ));
            }
            if moving && place.through_drop {
                return Err(error(
                    DiagnosticKind::MoveOutOfDropType,
                    MOVE_OUT_OF_DROP,
                    base.span,
                ));
            }
            self.access_except(
                &place,
                &via,
                if moving { Use::Consume } else { Use::Read },
                base.span,
                Some(overwritten),
            )?;
            let unmoved_fields: Vec<usize> = (0..field_types.len())
                .filter(|&field| !self.field_moved_whole(&place, field))
                .collect();
            let any_unmoved_carries = unmoved_fields
                .iter()
                .any(|&field| field_types[field].carries_loans(&self.module.types()));
            let mut place_value = Value::default();
            if base.ty.carries_loans(&self.module.types()) && any_unmoved_carries {
                let whole_stored = if let Some(stored) =
                    self.stored_value(base, &place, via.is_empty(), &base.ty, single)
                {
                    stored
                } else if self.external.contains(&place.root) {
                    match self
                        .slots
                        .get(&(place.root, place_slot(&place)))
                        .filter(|slot| !slot.target.is_empty())
                    {
                        Some(slot) => {
                            let mut v = Value::default();
                            v.hold(slot.target.iter().copied());
                            v
                        }
                        None => self.external_contents_value(place.root, via.clone()),
                    }
                } else {
                    return Err(error(
                        DiagnosticKind::NestedBorrowUnsupported,
                        "nested borrowed values require explicit lifetime parameters, which are not supported",
                        base.span,
                    ));
                };
                if unmoved_fields.len() == field_types.len() {
                    place_value = whole_stored;
                } else if let Some(field_regions) = field_regions {
                    let mut slots = vec![BTreeSet::new(); self.region_count(&base.ty)];
                    for &field in &unmoved_fields {
                        let fty = &field_types[field];
                        if !fty.carries_loans(&self.module.types()) {
                            continue;
                        }
                        let projected = self.project(
                            &whole_stored,
                            &base.ty,
                            &[ProjectionStep::Field(field)],
                            fty,
                        );
                        let masks = &field_regions[field];
                        if masks.len() >= 2 && masks.len() == self.region_count(fty) {
                            for (inner, mask) in masks.iter().enumerate() {
                                let loans = self.slot_loans(&projected, fty, 1 << inner);
                                for slot in mask_slots(*mask) {
                                    slots[slot].extend(&loans);
                                }
                            }
                        } else {
                            let mask = masks.iter().fold(0, |all, mask| all | mask);
                            for slot in mask_slots(mask) {
                                slots[slot].extend(&projected.loans);
                            }
                        }
                        place_value.absorb(&projected);
                    }
                    place_value.regions = Some(slots.into_boxed_slice());
                    place_value.closed_result = whole_stored.closed_result;
                } else {
                    place_value = whole_stored;
                }
                if moving
                    && let Some(diagnostic) = self.moved_while_reborrowed(&place_value, base.span)
                {
                    return Err(diagnostic);
                }
            }
            for &field in overwritten {
                if !unmoved_fields.contains(&field) {
                    continue;
                }
                let fty = &field_types[field];
                let dropped_field = if self.region_count(&base.ty) >= 2 {
                    self.project(&place_value, &base.ty, &[ProjectionStep::Field(field)], fty)
                } else {
                    Value {
                        regions: None,
                        ..place_value.clone()
                    }
                };
                if self.dropped.is_some() && !dropped_field.loans.is_empty() && self.drop_runs(fty)
                {
                    self.dropped
                        .as_mut()
                        .expect("checked above")
                        .extend(&dropped_field.loans);
                }
                if self.facts.drops_write
                    && self.tracks_stores()
                    && (!dropped_field.loans.is_empty()
                        || (self.facts.owned_sinks
                            && self.runs_drop_code(fty)
                            && self.drop_hidden(fty).itself))
                {
                    let drop_span = self.drop_site.unwrap_or(base.span);
                    self.drop_stores(&dropped_field, fty, drop_span, Some(base), Some(base));
                }
            }
            join(&mut value, place_value.clone());
            if moving {
                self.state.moved.retain(|moved, _| {
                    !(moved.root == place.root
                        && moved.fields.len() > place.fields.len()
                        && moved.fields.starts_with(&place.fields))
                });
                self.state.moved.insert(place.clone(), base.span);
                if place.fields.is_empty() {
                    self.state.moved_always.insert(place.root);
                }
                if !self.handed.is_empty() {
                    let places: Vec<Place> = place_value
                        .loans
                        .iter()
                        .map(|loan| self.loans[*loan].place.clone())
                        .collect();
                    for place in &places {
                        self.overwrite_handed(place);
                    }
                }
                self.event(place.root, EventKind::Move, base.span, Some(&base.ty));
                if self.infer {
                    self.state.generic_moves.retain(|moved, _| {
                        !(moved.root == place.root
                            && moved.fields.len() > place.fields.len()
                            && moved.fields.starts_with(&place.fields))
                    });
                    self.state
                        .generic_moves
                        .insert(place.clone(), base.ty.clone());
                }
                if place.fields.is_empty() {
                    self.state
                        .locals
                        .get_mut(&place.root)
                        .unwrap()
                        .1
                        .clear_loans();
                }
            }
        }
        Ok(value)
    }

    /// Adds to a direct call's result the loans of `argument` that its named result regions select.
    /// The target slot of a result written `ref {r} T {s}` gets none (A13 Phase 2). A result slot
    /// with the region of the borrows inside the target of an exclusive reference gets what that
    /// target holds, read as C23 reads it (`pop_contents_value`), and never the reborrow of the
    /// reference: `check_result` let the callee return only borrows with that region (GA27).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::ownership) fn argument_regions(
        &self,
        known: Option<usize>,
        sources: &RegionSources,
        slots: Option<&RegionSlots>,
        index: usize,
        argument: &TypedExpr,
        value: &Value,
        current: &mut Value,
    ) {
        let result_target = slots.is_some_and(|slots| slots.result_target);
        let from_contents = self.checking_contents
            && known.is_some_and(|id| self.facts.returns_contents(id, index));
        for (result_slot, allowed) in sources.iter().enumerate() {
            if result_target && result_slot == 1 {
                continue;
            }
            for &(input, slot) in allowed {
                if input != index {
                    continue;
                }
                let contents = (slot != 0
                    && slots.is_some_and(|slots| slots.targets.get(index) == Some(&true))
                    && known.is_some_and(|id| {
                        matches!(
                            self.module.functions[id].parameters[index].ty,
                            Type::Reference(_, true)
                        )
                    }))
                .then(|| self.pop_contents_value(value));
                let (loans, through, stored) = match &contents {
                    Some(contents) => (contents.loans.clone(), &contents.through, &contents.stored),
                    None => (
                        self.input_slot_loans(slots, index, slot, argument, value),
                        &value.through,
                        &value.stored,
                    ),
                };
                if let Some(slots) = current.regions.as_mut() {
                    slots[result_slot].extend(&loans);
                }
                if self.checking_contents {
                    for loan in loans {
                        let as_contents = from_contents || through.contains(&loan);
                        let as_stored = !from_contents && stored.contains(&loan);
                        if current.loans.insert(loan) {
                            if as_contents {
                                current.through.insert(loan);
                            }
                            if as_stored {
                                current.stored.insert(loan);
                            }
                        } else {
                            if !as_contents {
                                current.through.remove(&loan);
                            }
                            if !as_stored {
                                current.stored.remove(&loan);
                            }
                        }
                    }
                } else if let Some(contents) = &contents {
                    current.absorb(contents);
                } else {
                    current.hold(loans);
                }
            }
        }
    }

    pub(in crate::ownership) fn retain_live_loans(&mut self, live: &BTreeSet<usize>) {
        let mut keep = live.clone();
        let mut pending: Vec<_> = self
            .state
            .locals
            .iter()
            .filter(|(id, _)| live.contains(id))
            .flat_map(|(_, (_, value))| value.loans.iter())
            .chain(self.held.iter().flat_map(|value| value.loans.iter()))
            .chain(self.operand_guards.iter())
            .chain(self.state.kept.iter())
            .copied()
            .collect();
        let mut visited = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if visited.insert(id) {
                let root = self.loans[id].place.root;
                pending.extend(&self.loans[id].parents);
                // A31: a local that stays borrowed keeps what it holds now, not only what it
                // held when the borrow was made: a store through a shared borrow of a cell adds
                // loans to it afterwards, and those keep their own roots alive in turn.
                if keep.insert(root)
                    && let Some((_, value)) = self.state.locals.get(&root)
                {
                    pending.extend(&value.loans);
                }
            }
        }
        for (id, (_, value)) in &mut self.state.locals {
            if !keep.contains(id) {
                if !value.loans.is_empty() {
                    self.state.cleared.insert(*id);
                }
                value.clear_loans();
            }
        }
    }

    /// GD42 A: keeps drop-observed owners live and releases loans of locals dead at `next_live`.
    pub(in crate::ownership) fn retain_after_part(&mut self, next_live: &BTreeSet<usize>) {
        let mut keep = next_live.clone();
        self.keep_for_drop(&mut keep);
        self.retain_live_loans(&keep);
    }

    /// GD42 B: whether reading `expression` traverses a local whose loans were cleared as dead.
    fn reads_cleared(&self, expression: &TypedExpr) -> bool {
        if self.state.cleared.is_empty() {
            return false;
        }
        let mut cur = expression;
        loop {
            match &cur.kind {
                E::Local(id) => return self.state.cleared.contains(id),
                E::Field(inner, _)
                | E::UnionPayload { value: inner, .. }
                | E::Index(inner, _)
                | E::ListTail(inner, _)
                | E::Dereference(inner)
                | E::ReferenceOperand(inner) => cur = inner,
                _ => return false,
            }
        }
    }

    /// GD42 B: whether `expression`'s place root already has a reported error.
    fn has_reported_root(&self, expression: &TypedExpr) -> bool {
        !self.reported.is_empty()
            && place_root(expression).is_some_and(|id| self.reported.contains(&id))
    }

    /// The `E1014` of moving the exclusive reference `value` while an active loan reborrows it.
    /// Shared loans may be reborrowed concurrently and still move; external loans whose parameter
    /// type is unknown, reaches an exclusive reference, or hides an environment stay conservative
    /// because `external_loans` only sets `Loan::mutable` on references, records, and unions.
    /// A reborrow with a help of its own (the pin of an index target, G86) passes the help on.
    fn moved_while_reborrowed(&self, value: &Value, span: Span) -> Option<Diagnostic> {
        if value.loans.is_empty() {
            return None;
        }
        let types = self.module.types();
        let blocks_move = |id: &usize| {
            let loan = &self.loans[*id];
            loan.mutable
                || (self.external.contains(&loan.place.root)
                    && self
                        .declarations
                        .get(&(usize::MAX - loan.place.root))
                        .is_none_or(|local| {
                            local.ty.reaches_exclusive(&types)
                                || hides_environment(&local.ty, &types)
                        }))
        };
        if !value.loans.iter().any(blocks_move) {
            return None;
        }
        let reborrows: Vec<_> = self
            .active()
            .into_iter()
            .filter(|id| {
                self.loans[*id]
                    .parents
                    .iter()
                    .any(|parent| value.loans.contains(parent) && blocks_move(parent))
            })
            .collect();
        if reborrows.is_empty() {
            return None;
        }
        let diagnostic = error(
            DiagnosticKind::MoveReborrowedExclusiveReference,
            "cannot move an exclusive reference while it is reborrowed",
            span,
        );
        let help = reborrows
            .iter()
            .find_map(|id| self.compound_guard_help.get(id));
        Some(match help {
            Some(help) => diagnostic.with_help(help.clone()),
            None => diagnostic,
        })
    }

    pub(in crate::ownership) fn active(&self) -> BTreeSet<usize> {
        let mut active: BTreeSet<_> = self
            .state
            .locals
            .values()
            .flat_map(|(_, value)| value.loans.iter())
            .chain(self.held.iter().flat_map(|value| value.loans.iter()))
            .chain(self.operand_guards.iter())
            .chain(self.state.kept.iter())
            .copied()
            .collect();
        let mut pending: Vec<_> = active.iter().copied().collect();
        while let Some(id) = pending.pop() {
            for parent in &self.loans[id].parents {
                if active.insert(*parent) {
                    pending.push(*parent);
                }
            }
        }
        active
    }

    pub(in crate::ownership) fn report(
        &mut self,
        place: &Place,
        diagnostic: Diagnostic,
    ) -> Result<(), Diagnostic> {
        if !self.reported.insert(place.root) {
            return Ok(());
        }
        if self.recovered.len() >= MAX_UNIQUE_DIAGNOSTICS {
            return Err(diagnostic);
        }
        self.recovered.push(diagnostic);
        Ok(())
    }

    /// `value` as the source spells it, when it is a local that the source names or a record
    /// field of one (`r.u`, `r.inner.u`).
    pub(in crate::ownership) fn spelled(&self, value: &TypedExpr) -> Option<String> {
        match &value.kind {
            E::Local(id) => self
                .state
                .locals
                .get(id)
                .map(|(local, _)| local)
                .filter(|local| {
                    local.provenance != crate::syntax::Provenance::Generated
                        && !local.name.starts_with('$')
                })
                .map(|local| local.name.clone()),
            E::Field(inner, index) => {
                let Type::Record(id, _) = &inner.ty else {
                    return None;
                };
                let (field, _) = self.module.records.get(*id)?.fields.get(*index)?;
                Some(format!("{}.{field}", self.spelled(inner)?))
            }
            _ => None,
        }
    }

    pub(in crate::ownership) fn access(
        &mut self,
        place: &Place,
        via: &BTreeSet<usize>,
        usage: Use,
        span: Span,
    ) -> Result<(), Diagnostic> {
        self.access_except(place, via, usage, span, None)
    }

    pub(in crate::ownership) fn access_except(
        &mut self,
        place: &Place,
        via: &BTreeSet<usize>,
        usage: Use,
        span: Span,
        overwritten: Option<&BTreeSet<usize>>,
    ) -> Result<(), Diagnostic> {
        if usage != Use::Write {
            self.revive_generic_moves_except(place, overwritten);
        }
        if matches!(usage, Use::MutBorrow | Use::Write) && !self.state.block_shares.is_empty() {
            self.forget_block_share(place.root);
        }
        // GD69 B: writes through an exclusive borrow cannot be tracked to their value here.
        if usage == Use::MutBorrow
            && let Some((_, value)) = self.state.locals.get_mut(&place.root)
        {
            value.closed_result = [false; 3];
        }
        if !self.handed.is_empty() && matches!(usage, Use::MutBorrow | Use::Write | Use::Consume) {
            self.overwrite_handed(place);
        }
        if usage != Use::Write
            && let Some((moved, origin)) = self
                .state
                .moved
                .iter()
                .filter(|(moved, _)| {
                    moved.overlaps(place)
                        && !overwritten.is_some_and(|overwritten| {
                            Self::covered_by_overwritten(moved, place, overwritten)
                        })
                })
                .max_by_key(|(_, origin)| (origin.start, origin.end))
                .map(|(moved, origin)| (moved.clone(), *origin))
        {
            let (name, declared) = self
                .state
                .locals
                .get(&place.root)
                .map_or(("value", None), |(local, _)| {
                    (local.name.as_str(), Some(local.span))
                });
            let name = name.to_owned();
            // A hidden pattern parameter is read by its own name, at its declaration, only as the
            // subject of a `match`: its pattern's, which comes first, or the function clauses'.
            let rematched = (declared == Some(span)).then(|| self.matched_by.unwrap_or(span));
            let widening = (!moved.fields.is_empty() && origin.end > origin.start)
                .then(|| widened_at(self.body, origin))
                .flatten();
            // Only the control flow tells whether the move reached the use through a loop: the
            // `where` bindings of a guarded function run before its arms, and an assignment's value
            // before its place.
            let reached = (origin.end > origin.start)
                .then(|| {
                    moved_in_previous_iteration(self.body, origin, span, &mut self.later_use_budget)
                })
                .flatten();
            // The nodes of a widening (A25) all have the span of the widened expression, so the
            // flow cannot order its move and a use of that expression; the use reads the value
            // before the binding moves it, so it reads what an earlier pass of a loop moved
            // (review round 3).
            let previous_iteration = reached == Some(true)
                || (reached.is_some() && widening.is_some() && origin == span);
            // A widening moves the payload, all that the value holds besides its tag, into the
            // wider union: the widened value moved, the local itself or a field of it (`r.u`,
            // review round 3), as the source spells it. A value that the source does not spell
            // keeps the message of a partial move.
            let widened = widening.and_then(|(wider, value)| {
                let part = !matches!(value.kind, E::Local(_));
                Some((wider, self.spelled(value)?, part))
            });
            let message = match (moved.fields.is_empty(), previous_iteration) {
                _ if widened.as_ref().is_some_and(|(_, _, part)| *part) => {
                    if previous_iteration {
                        "part of the value moved here into a wider anonymous union, in the previous iteration of the loop"
                    } else {
                        "part of the value moved here into a wider anonymous union"
                    }
                }
                _ if widened.is_some() && previous_iteration => {
                    "value moved here into a wider anonymous union, in the previous iteration of the loop"
                }
                _ if widened.is_some() => "value moved here into a wider anonymous union",
                (true, false) => "value moved here",
                (false, false) => "part of the value moved here",
                (true, true) => "value moved here, in the previous iteration of the loop",
                (false, true) => {
                    "part of the value moved here, in the previous iteration of the loop"
                }
            };
            // The local that holds a matched temporary has a generated name, which no source
            // spells; only the bindings of one pattern take from it.
            let matched = self
                .state
                .locals
                .get(&place.root)
                .is_some_and(|(local, _)| {
                    local.provenance == crate::syntax::Provenance::Generated
                        && local.name.starts_with("$match")
                });
            // A widening or an injection (A24, A25, A26) explains the move of a value that the
            // source names. Any other generated name (a hidden pattern parameter) takes the
            // message of `use_after_move`, which shows no generated name.
            let explained = if name.starts_with('$') {
                None
            } else if let Some((wider, path, part)) = &widened {
                // `ref` of the narrower value is never widened: the wider value is bound once.
                let wider = wider.display(&self.module.types());
                let out_of = if *part {
                    format!(" out of '{name}'")
                } else {
                    String::new()
                };
                Some(format!(
                    "a widening moves '{path}'{out_of}; bind the wider value once with 'let wide: {wider} = {path}' and borrow 'wide', or move it last"
                ))
            } else if self
                .injections
                .contains(&(origin.source, origin.start, origin.end))
            {
                // A24, A26: a value injected into an anonymous union, also by a comparison
                // (`v == s`), moves; `ref s` cannot be injected.
                Some(if moved.fields.is_empty() {
                    let ty = self
                        .state
                        .locals
                        .get(&place.root)
                        .map(|(local, _)| &local.ty);
                    let copy = match ty {
                        Some(Type::String) => format!(" (strdup ref {name})"),
                        Some(Type::Utf8String) => format!(" (Utf8String.clone ref {name})"),
                        _ => String::new(),
                    };
                    format!(
                        "an anonymous union holds its value, so injecting '{name}' moved it; use '{name}' before that, or inject a copy{copy}"
                    )
                } else {
                    format!(
                        "an anonymous union holds its value, so injecting the field moved it out of '{name}'; use the field before that, or inject a copy"
                    )
                })
            } else {
                None
            };
            let mut diagnostic = if matched {
                Diagnostic::of(
                    DiagnosticKind::UseAfterMove,
                    "use of moved or partially moved matched value: two bindings of the pattern take the same part of it",
                    span,
                )
                .with_help(
                    "bind the whole value with 'as' or bind its parts, not both, and match the bound value again in the arm",
                )
            } else if let Some(help) = explained {
                Diagnostic::of(
                    DiagnosticKind::UseAfterMove,
                    format!("use of moved or partially moved value '{name}'"),
                    span,
                )
                .with_help(help)
            } else {
                use_after_move(
                    &name,
                    moved.fields.is_empty(),
                    span,
                    rematched,
                    self.in_ensures,
                )
            };
            if origin.end > origin.start {
                diagnostic = diagnostic.related(RelatedRole::MovedHere, message, origin);
            }
            return self.report(place, diagnostic);
        }
        if usage == Use::Write && Some(place.root) == self.drop_root {
            return Err(error(
                DiagnosticKind::DropReplaceWholeValue,
                if place.fields.is_empty() {
                    "cannot replace the whole value inside Drop.drop; read or borrow its fields instead"
                } else {
                    "cannot assign to a field or element inside Drop.drop; read or borrow its fields instead"
                },
                span,
            ));
        }
        let max_via_fields = via
            .iter()
            .filter(|id| self.loans[**id].place.overlaps(place))
            .map(|id| self.loans[*id].place.fields.len())
            .max()
            .unwrap_or(0);
        let added_fields = place.fields.len() > max_via_fields;
        if usage == Use::MutBorrow
            && Some(place.root) == self.drop_root
            && !place.fields.is_empty()
            && !place.element_step
            && ((self.field_borrows && (!place.non_record_step || !added_fields))
                || self.in_pattern_borrow
                || !added_fields)
        {
            return Err(error(
                DiagnosticKind::DropReplaceWholeValue,
                if place.fields.contains(&PAYLOAD) {
                    "cannot borrow a union payload exclusively inside Drop.drop; read it or borrow it with 'ref' instead"
                } else if place.fields.contains(&ELEMENT) {
                    "cannot borrow an array element exclusively inside Drop.drop; read it or borrow it with 'ref' instead"
                } else {
                    "cannot borrow a field exclusively inside Drop.drop; read it or borrow it with 'ref' instead"
                },
                span,
            ));
        }
        // Replacing the value reruns this drop, and a `ref mut` callee could replace it too.
        if place.fields.is_empty() {
            // A move of the parameter (`usize::MAX - drop_root`) passes the reference on.
            if (usage == Use::MutBorrow && Some(place.root) == self.drop_root)
                || (usage == Use::Consume && Some(usize::MAX - place.root) == self.drop_root)
            {
                return Err(error(
                    DiagnosticKind::DropPassExclusiveValue,
                    "cannot pass the value on as 'ref mut' inside Drop.drop; read it or borrow it with 'ref' instead",
                    span,
                ));
            }
        }
        if matches!(usage, Use::MutBorrow | Use::Write) {
            // Only the loans that lead to the place are on its path; a reference's loan also
            // keeps its owner's stored loans as parents, and those point elsewhere.
            let mut path = via
                .iter()
                .filter(|id| self.loans[**id].place.overlaps(place))
                .peekable();
            let mutable = if via.is_empty() {
                self.state
                    .locals
                    .get(&place.root)
                    .is_some_and(|(local, _)| local.mutable)
            } else if path.peek().is_some() {
                path.all(|id| self.loans[*id].mutable)
            } else {
                via.iter().all(|id| self.loans[*id].mutable)
            };
            let has_fields = !unmarked_fields(place).is_empty();
            let pattern_or_reborrow =
                !place.element_step && (self.in_pattern_borrow || !added_fields);
            let field_borrow_ok = self.field_borrows && !place.element_step;
            let disallow_field_borrow =
                usage != Use::Write && has_fields && !(pattern_or_reborrow || field_borrow_ok);
            if !mutable || disallow_field_borrow {
                let diagnostic = if !has_fields {
                    let diagnostic = Diagnostic::of(
                        DiagnosticKind::MutateImmutableValue,
                        "mutable access requires 'let mut' or an exclusive reference ('ref mut' or '&mut'); record fields, array elements, and list elements are immutable",
                        span,
                    );
                    let declared = self
                        .state
                        .locals
                        .get(&place.root)
                        .map(|(local, _)| *local)
                        .filter(|local| {
                            via.is_empty()
                                && !local.mutable
                                && local.span.end > local.span.start
                                && !local.name.starts_with('$')
                        });
                    match declared {
                        Some(local) => diagnostic
                            .related(
                                RelatedRole::DeclaredHere,
                                format!("'{}' is declared here without 'mut'", local.name),
                                local.span,
                            )
                            .with_help(format!(
                                "declare '{}' with 'let mut', or take it by 'ref mut'",
                                local.name
                            )),
                        None => diagnostic.with_help(
                            "write through a 'let mut' variable that holds the whole value, or take it by 'ref mut'",
                        ),
                    }
                } else if !self.field_borrows {
                    let diagnostic = Diagnostic::of(
                        DiagnosticKind::MutateImmutableValue,
                        "mutable access requires 'let mut' or an exclusive reference ('ref mut' or '&mut'); record fields, array elements, and list elements are immutable",
                        span,
                    );
                    if let Some(help) = self.module.compound_assigns.element_helps.get(&(
                        span.source,
                        span.start,
                        span.end,
                    )) {
                        diagnostic.with_help(help.clone())
                    } else if mutable && !place.element_step {
                        if place.fields.contains(&ELEMENT) {
                            diagnostic.with_help(
                                "array elements are immutable in edition 2026: use 'Array.at_mut' or 'Array.write' on an exclusive slice, or switch to edition 2027 to borrow with 'ref mut xs[i]'",
                            )
                        } else {
                            diagnostic.with_help(
                                "record fields are immutable in edition 2026: copy the field into a 'let mut' local, change it, and rebuild the record with '{ b with f = ... }'; edition 2027 can borrow it with 'ref mut b.f'",
                            )
                        }
                    } else {
                        diagnostic.with_help(
                            "write through a 'let mut' variable that holds the whole value, or take it by 'ref mut'",
                        )
                    }
                } else if place.element_step {
                    let diagnostic = Diagnostic::of(
                        DiagnosticKind::MutateImmutableValue,
                        "mutable access requires 'let mut' or an exclusive reference ('ref mut' or '&mut'); list elements, Vec elements, union payloads, and tuple components cannot be borrowed exclusively",
                        span,
                    );
                    if let Some(help) = self.module.compound_assigns.element_helps.get(&(
                        span.source,
                        span.start,
                        span.end,
                    )) {
                        diagnostic.with_help(help.clone())
                    } else {
                        diagnostic.with_help(
                            "use 'Vec.at_mut' for a Vec element, or keep the value in a 'let mut' local, an array, or a record field",
                        )
                    }
                } else {
                    let diagnostic = Diagnostic::of(
                        DiagnosticKind::MutateImmutableValue,
                        "mutable access requires 'let mut' or an exclusive reference ('ref mut' or '&mut')",
                        span,
                    );
                    let captured_name = if via.is_empty()
                        && self.capture_roots.contains(&(usize::MAX - place.root))
                    {
                        self.state
                            .locals
                            .get(&place.root)
                            .map(|(local, _)| local.name.as_str())
                            .filter(|name| !name.starts_with('$'))
                    } else {
                        via.iter().find_map(|id| {
                            let root = self.loans[*id].place.root;
                            self.capture_roots
                                .contains(&root)
                                .then(|| self.declarations.get(&(usize::MAX - root)))
                                .flatten()
                                .map(|local| local.name.as_str())
                                .filter(|name| !name.starts_with('$'))
                        })
                    };
                    let is_view = self.views.contains(&place.root)
                        || self.pattern_locals.contains(&place.root)
                        || via.iter().any(|id| self.loans[*id].view.is_some());
                    if let Some(name) = captured_name {
                        let name = name.to_owned();
                        diagnostic.with_help(format!(
                            "a closure captures '{name}' as an immutable value; pass it by 'ref mut' as an argument instead"
                        ))
                    } else if !is_view
                        && via.is_empty()
                        && let Some(local) = self
                            .state
                            .locals
                            .get(&place.root)
                            .map(|(local, _)| *local)
                            .filter(|local| {
                                !local.mutable
                                    && local.span.end > local.span.start
                                    && !local.name.starts_with('$')
                            })
                    {
                        diagnostic
                            .related(
                                RelatedRole::DeclaredHere,
                                format!("'{}' is declared here without 'mut'", local.name),
                                local.span,
                            )
                            .with_help(format!(
                                "declare '{}' with 'let mut', or take it by 'ref mut'",
                                local.name
                            ))
                    } else {
                        diagnostic.with_help(
                            "write through a 'let mut' variable that holds the whole value, or take it by 'ref mut'",
                        )
                    }
                };
                return self.report(place, diagnostic);
            }
        }
        for id in self.active() {
            let loan = &self.loans[id];
            if via.contains(&id) || !loan.place.overlaps(place) {
                continue;
            }
            let write_or_move = matches!(usage, Use::Consume | Use::MutBorrow | Use::Write);
            if (loan.mutable && !self.reserved_loans.contains(&id)) || write_or_move {
                if let Some(ty) = loan.view.clone() {
                    self.require_copy(&ty);
                    if self.is_copy(&ty) {
                        continue;
                    }
                }
                // `conflict` searches the body, so a root that is reported already is not searched again.
                if self.reported.contains(&place.root) {
                    return Ok(());
                }
                let diagnostic = self.conflict(id, span);
                return self.report(place, diagnostic);
            }
        }
        if matches!(usage, Use::MutBorrow | Use::Borrow) {
            self.check_reborrowed_holder(place, via, usage == Use::MutBorrow, span)?;
        } else if usage == Use::Write
            && !self.module.user_drops.is_empty()
            && self
                .place_type(place)
                .is_some_and(|ty| self.drop_reads_cached(&ty))
        {
            self.check_reborrowed_holder(place, via, false, span)?;
        }
        if matches!(usage, Use::MutBorrow | Use::Write) && !via.is_empty() {
            let deref_excl: BTreeSet<usize> = via
                .iter()
                .copied()
                .filter(|&id| self.loans[id].mutable && self.loans[id].place.overlaps(place))
                .collect();
            if !deref_excl.is_empty() {
                for id in self.active() {
                    if via.contains(&id) {
                        continue;
                    }
                    let holder_excl = self.stored_exclusive_loans(&self.loans[id].place);
                    if !holder_excl.is_disjoint(&deref_excl) {
                        let loan = &self.loans[id];
                        if let Some(ty) = loan.view.clone() {
                            self.require_copy(&ty);
                            if self.is_copy(&ty) {
                                continue;
                            }
                        }
                        if self.reported.contains(&place.root) {
                            return Ok(());
                        }
                        let diagnostic = self.conflict(id, span);
                        return self.report(place, diagnostic);
                    }
                }
            }
        }
        Ok(())
    }

    /// G88: exclusive loans directly held by `place` (projected to the reached region slots of an
    /// immutable multi-region local, and empty for a path whose type holds no exclusive borrow).
    fn stored_exclusive_loans(&self, place: &Place) -> BTreeSet<usize> {
        let Some((local, stored)) = self.state.locals.get(&place.root) else {
            return BTreeSet::new();
        };
        if !stored
            .loans
            .iter()
            .any(|&id| self.loans[id].mutable && !stored.through.contains(&id))
        {
            return BTreeSet::new();
        }
        let place_ty = self.place_type(place);
        if let Some(ref ty) = place_ty
            && !ty.holds_exclusive_record(&self.module.types())
        {
            return BTreeSet::new();
        }
        if !local.mutable
            && self.region_count(&local.ty) >= 2
            && !place.fields.is_empty()
            && let Some(ref ty) = place_ty
        {
            let steps: Vec<_> = place
                .fields
                .iter()
                .map(|&field| {
                    if field < REGION_SLOT + 1 - MAX_RECORD_REGIONS {
                        ProjectionStep::Field(field)
                    } else {
                        ProjectionStep::Other
                    }
                })
                .collect();
            let projected = self.project(stored, &local.ty, &steps, ty);
            return projected
                .loans
                .into_iter()
                .filter(|&id| self.loans[id].mutable && !projected.through.contains(&id))
                .collect();
        }
        stored
            .loans
            .iter()
            .copied()
            .filter(|&id| self.loans[id].mutable && !stored.through.contains(&id))
            .collect()
    }

    /// GD20: passing a value that directly holds an exclusive borrow (a `ref mut` variable or a
    /// record/tuple containing one) acts like an exclusive access to its target, so any live
    /// overlapping shared borrow (including a parentless `shared_copy`) conflicts with `E1014`.
    fn exclusive_argument(
        &mut self,
        argument: &TypedExpr,
        value: &Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if matches!(argument.kind, E::BorrowOperand(_)) || value.loans.is_empty() {
            return Ok(());
        }
        let exclusive: Vec<(usize, Place)> = value
            .loans
            .iter()
            .copied()
            .filter(|id| {
                !value.through.contains(id)
                    && self.loans[*id].mutable
                    && !self.reserved_loans.contains(id)
            })
            .map(|id| (id, self.loans[id].place.clone()))
            .collect();
        if exclusive.is_empty() {
            return Ok(());
        }
        let active = self.active();
        for (loan_id, place) in exclusive {
            for &id in &active {
                if id == loan_id || value.loans.contains(&id) {
                    continue;
                }
                let other = &self.loans[id];
                if other.mutable || !other.place.overlaps(&place) {
                    continue;
                }
                if let Some(ty) = other.view.clone() {
                    self.require_copy(&ty);
                    if self.is_copy(&ty) {
                        continue;
                    }
                }
                if self.reported.contains(&place.root) {
                    return Ok(());
                }
                let diagnostic = self.conflict(id, span);
                return self.report(&place, diagnostic);
            }
        }
        Ok(())
    }

    fn borrow_conflict_reported(&self, span: Span, borrowed_here: Span) -> bool {
        self.recovered.iter().any(|d| {
            d.kind == Some("borrow_conflict")
                && d.span.source == span.source
                && span.start <= d.span.start
                && d.span.end <= span.end
                && d.related
                    .iter()
                    .any(|r| r.role == RelatedRole::BorrowedHere && r.span == borrowed_here)
        })
    }

    /// G88: whether `loan_id` is a reborrow of one of `stored_exclusive` (derived from it via
    /// `parents` and borrowing an overlapping target place, rather than an unrelated field of the
    /// holder). GD20: for a shared borrow (which may be a parentless `shared_copy`), any overlap
    /// with one of `stored_exclusive` counts.
    fn reborrows_stored_exclusive(
        &self,
        loan_id: usize,
        stored_exclusive: &BTreeSet<usize>,
    ) -> bool {
        if stored_exclusive.is_empty() {
            return false;
        }
        let loan = &self.loans[loan_id];
        if !loan.mutable {
            return stored_exclusive
                .iter()
                .any(|parent| self.loans[*parent].place.overlaps(&loan.place));
        }
        loan.parents.iter().any(|parent| {
            stored_exclusive.contains(parent) && self.loans[*parent].place.overlaps(&loan.place)
        })
    }

    fn check_reborrowed_holder(
        &mut self,
        place: &Place,
        via: &BTreeSet<usize>,
        mutable_access: bool,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let stored_exclusive = self.stored_exclusive_loans(place);
        if stored_exclusive.is_empty() {
            return Ok(());
        }
        for id in self.active() {
            if via.contains(&id) || !self.reborrows_stored_exclusive(id, &stored_exclusive) {
                continue;
            }
            let loan = &self.loans[id];
            if (loan.mutable && !self.reserved_loans.contains(&id)) || mutable_access {
                let borrowed_here = loan.span;
                if let Some(ty) = loan.view.clone() {
                    self.require_copy(&ty);
                    if self.is_copy(&ty) {
                        continue;
                    }
                }
                if self.reported.contains(&place.root)
                    || self.borrow_conflict_reported(span, borrowed_here)
                {
                    return Ok(());
                }
                let diagnostic = self.conflict(id, span);
                return self.report(place, diagnostic);
            }
        }
        Ok(())
    }

    /// Names where the owner of `loan` is declared (`owner_message`, with `{name}` for its name)
    /// and where the loan was taken, in an `E1013` that says the borrow outlives its owner.
    #[cold]
    #[inline(never)]
    pub(in crate::ownership) fn escape(
        &self,
        loan: usize,
        primary: Span,
        owner_message: &str,
        mut diagnostic: Diagnostic,
    ) -> Diagnostic {
        let loan = &self.loans[loan];
        if let Some(owner) = self.declarations.get(&loan.place.root)
            && owner.span.end > owner.span.start
            && !owner.name.starts_with('$')
        {
            diagnostic.add_related(
                RelatedRole::DeclaredHere,
                owner_message.replace("{name}", &owner.name),
                owner.span,
            );
        }
        if loan.span.end > loan.span.start && loan.span != primary {
            diagnostic.add_related(RelatedRole::BorrowedHere, "value borrowed here", loan.span);
        }
        diagnostic
    }

    /// The `E1013` of `Owned.function argument` whose `value` holds a borrow (A30 D2): the message
    /// says whether a lambda's capture or the function value holds it, a note shows where the
    /// borrow was taken (the parameter, for a borrow of the caller's), and the help names the
    /// parameter type that takes an owned function, `own {owned}`.
    #[cold]
    #[inline(never)]
    pub(in crate::ownership) fn owned_function_holds_borrow(
        &self,
        argument: &TypedExpr,
        value: &Value,
        owned: &Type,
    ) -> Diagnostic {
        // The message follows the source form. A generic body is checked for an instance after its
        // lambdas are lifted: a lambda written as the argument, or piped into `Owned.function`,
        // becomes an `E::Closure` in place, which keeps the lambda's span, the span of the lifted
        // function. A `let rec` name becomes an `E::Closure` only inside the bodies of its group,
        // at the name's span, which lies inside the span of its function.
        let lambda = match &argument.kind {
            E::Lambda(..) => true,
            E::Closure(id, _) => {
                let function = &self.module.functions[*id];
                function.owned_captures || function.span == argument.span
            }
            _ => false,
        };
        let message = if lambda {
            "an owned function captures only owned values; a captured value holds a borrow"
        } else {
            "an owned function captures only owned values; this function value holds a borrow"
        };
        let mut diagnostic = Diagnostic::of(
            DiagnosticKind::OwnedFunctionCapturesReference,
            message,
            argument.span,
        );
        // The first loan, followed through its parents to the borrow that it was taken from. The
        // loans are a set and the parents point at older loans, so the choice is deterministic and
        // the walk ends.
        if let Some(&first) = value.loans.first() {
            let mut id = first;
            for _ in 0..self.loans.len() {
                match self.loans[id].parents.first() {
                    Some(&parent) => id = parent,
                    None => break,
                }
            }
            let loan = &self.loans[id];
            if loan.span.end > loan.span.start && loan.span != argument.span {
                let note = if self.external.contains(&loan.place.root) {
                    "a parameter may hold a borrow of its caller's values"
                } else {
                    "value borrowed here"
                };
                diagnostic.add_related(RelatedRole::BorrowedHere, note, loan.span);
            }
        }
        diagnostic.with_help(format!(
            "capture an owned value, such as the owner itself or a copy, instead of a borrow; a function that receives work to run later takes an 'own {}' parameter instead of a function value",
            owned.display(&self.module.types())
        ))
    }

    /// The `E1014` of an access at `span` that conflicts with the live loan `loan`: where the loan
    /// was taken, and where the reference that keeps it alive is used later.
    #[cold]
    #[inline(never)]
    pub(in crate::ownership) fn conflict(&mut self, loan: usize, span: Span) -> Diagnostic {
        let mut diagnostic = Diagnostic::of(
            DiagnosticKind::BorrowConflict,
            "access conflicts with a live borrow; use the reference or end its last use before moving, replacing, or borrowing exclusively",
            span,
        );
        let created = &self.loans[loan];
        // A parameter's own loan was taken by the caller; a reborrow of it has parents.
        if !(self.external.contains(&created.place.root) && created.parents.is_empty())
            && created.span.end > created.span.start
            && created.span != span
        {
            diagnostic = diagnostic.related(
                RelatedRole::BorrowedHere,
                if created.mutable {
                    "value mutably borrowed here"
                } else {
                    "value borrowed here"
                },
                created.span,
            );
        }
        let holders = self.holders(loan);
        let use_of = self.later_use(loan, &holders, span);
        // The help names the holder whose use is shown, else the first one.
        let named = |id: &usize| {
            self.state
                .locals
                .get(id)
                .map(|(local, _)| local.name.as_str())
                .filter(|name| !name.starts_with('$'))
        };
        let holder = use_of
            .and_then(|(_, _, id)| named(&id))
            .or_else(|| holders.iter().find_map(named))
            .map(str::to_owned);
        if let Some((used, repeated, _)) = use_of {
            diagnostic = diagnostic.related(
                RelatedRole::BorrowUsedHere,
                if repeated {
                    "the borrow is used here, in the next iteration of the loop, so it is still alive"
                } else {
                    "the borrow is used here, so it is still alive"
                },
                used,
            );
        }
        if let Some(custom_help) = self.compound_guard_help.get(&loan).cloned() {
            return diagnostic.with_help(custom_help);
        }
        // A31: a borrow that the body stored where the caller's data or a hidden environment
        // reaches (`State::kept`) is held by no local of the body.
        if self.state.kept.contains(&loan) {
            return diagnostic.with_help(
                "this function stored the borrow where its caller's data or a function value's environment reaches, so the borrow stays alive after the function returns: make this access before the borrow is stored, or store an owned value",
            );
        }
        match holder {
            Some(name) => diagnostic.with_help(format!(
                "end the borrow before this access: stop using '{name}' first, or move this access after its last use"
            )),
            None => diagnostic.with_help(
                "end the borrow before this access: evaluate this access before the borrow is taken, or borrow a copy",
            ),
        }
    }

    /// Whether an argument held by a call that is being evaluated keeps `loan` alive.
    pub(in crate::ownership) fn held_keeps(&self, loan: usize) -> bool {
        let mut pending: Vec<usize> = self
            .held
            .iter()
            .flat_map(|value| value.loans.iter().copied())
            .collect();
        let mut seen = BTreeSet::new();
        while let Some(current) = pending.pop() {
            if current == loan {
                return true;
            }
            if seen.insert(current) {
                pending.extend(&self.loans[current].parents);
            }
        }
        false
    }

    /// The locals whose values keep `loan` alive, directly or through the parents of a loan they hold.
    pub(in crate::ownership) fn holders(&self, loan: usize) -> BTreeSet<usize> {
        let mut holders = BTreeSet::new();
        for (id, (_, value)) in &self.state.locals {
            let mut pending: Vec<usize> = value.loans.iter().copied().collect();
            let mut seen = BTreeSet::new();
            while let Some(current) = pending.pop() {
                if !seen.insert(current) {
                    continue;
                }
                if current == loan {
                    holders.insert(*id);
                    break;
                }
                pending.extend(&self.loans[current].parents);
            }
        }
        holders
    }

    /// Where a holder keeps `loan` alive after an access at `after` (`find_later_use`): a later
    /// use, else (`true`) an earlier use in a loop that holds the access too, unless an argument
    /// held by a call keeps the loan alive instead.
    pub(in crate::ownership) fn later_use(
        &mut self,
        loan: usize,
        holders: &BTreeSet<usize>,
        after: Span,
    ) -> Option<(Span, bool, usize)> {
        let held = self.held_keeps(loan);
        let created = (self.loans[loan].span, self.loans[loan].mutable);
        find_later_use(
            self.body,
            holders,
            after,
            created,
            held,
            &mut self.later_use_budget,
        )
    }

    pub(in crate::ownership) fn place(
        &mut self,
        expression: &TypedExpr,
        live: &BTreeSet<usize>,
    ) -> Result<Vec<(Place, BTreeSet<usize>)>, Diagnostic> {
        match &expression.kind {
            E::Local(id) if self.state.aliases.contains_key(id) => {
                Ok(self.state.aliases[id].clone())
            }
            E::Local(id) => Ok(vec![(
                Place {
                    root: *id,
                    fields: Vec::new(),
                    through_drop: false,
                    non_record_step: false,
                    element_step: false,
                },
                BTreeSet::new(),
            )]),
            E::Static(id) => Ok(vec![(
                Place {
                    root: STATIC_ROOT + 1 + *id,
                    fields: Vec::new(),
                    through_drop: false,
                    non_record_step: false,
                    element_step: false,
                },
                BTreeSet::new(),
            )]),
            E::Field(value, field) => {
                let through_drop = value.ty.has_user_drop(&self.module.types());
                let non_record = !matches!(value.ty, Type::Record(..));
                let mut places = self.place(value, live)?;
                for (place, _) in &mut places {
                    place.fields.push(*field);
                    place.through_drop |= through_drop;
                    place.non_record_step |= non_record;
                }
                Ok(places)
            }
            E::UnionPayload { value, .. } => {
                let through_drop = value.ty.has_user_drop(&self.module.types());
                let mut places = self.place(value, live)?;
                for (place, _) in &mut places {
                    place.fields.push(PAYLOAD);
                    place.through_drop |= through_drop;
                    place.non_record_step = true;
                }
                Ok(places)
            }
            E::ListTail(value, _) => {
                let mut places = self.place(value, live)?;
                for (place, _) in &mut places {
                    place.fields.push(ELEMENT);
                    place.non_record_step = true;
                    place.element_step = true;
                }
                Ok(places)
            }
            E::Index(value, index)
                if matches!(
                    value.ty,
                    Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
                ) =>
            {
                let array_element = matches!(value.ty, Type::Array(_) | Type::FixedArray(..));
                let mut value_live = live.clone();
                uses(index, &mut value_live);
                let mut places = self.place(value, &value_live)?;
                let mut guard = Value::default();
                for (place, via) in &places {
                    self.access(place, via, Use::Borrow, value.span)?;
                    guard
                        .loans
                        .insert(self.loan(place.clone(), false, via.clone(), value.span));
                }
                self.held.push(guard);
                self.eval(index, Use::Consume, live)?;
                self.held.pop();
                for (place, _) in &mut places {
                    // Collection loans conservatively cover every element.
                    place.fields.push(ELEMENT);
                    place.non_record_step |= !array_element;
                    place.element_step |= !array_element;
                }
                Ok(places)
            }
            E::Dereference(reference) | E::ReferenceOperand(reference) => {
                let outer_via = std::mem::take(&mut self.last_read_via);
                let value = self.eval(reference, Use::Read, live);
                let holder_via = std::mem::replace(&mut self.last_read_via, outer_via);
                let value = value?;
                let mut places: Vec<(Place, BTreeSet<usize>)> = Vec::new();
                // PR87: merge shared loans that share `loan_key`, `view`, and the set of
                // exclusive borrows on `via`, keeping the first entry's position and uniting
                // `via` so chained calls over borrowed arguments do not multiply duplicate loans.
                let mut merged_shared: BTreeMap<_, usize> = BTreeMap::new();
                // A34 (`loopplace`) / GD63 (A): only loans in `value.stored` represent borrows
                // stored into cells reached through a reference (`store_hidden_except`), not
                // targets the reference itself points at (including `read_places` loans in
                // `value.through`). Skip `stored` loans when at least one non-`stored` loan exists;
                // keep `last_deref_all_through` driven by `value.through`.
                let has_direct = value.loans.iter().any(|id| !value.through.contains(id));
                self.last_deref_all_through = !value.loans.is_empty() && !has_direct;
                let has_non_stored = value.loans.iter().any(|id| !value.stored.contains(id));
                for id in &value.loans {
                    if has_non_stored && value.stored.contains(id) {
                        continue;
                    }
                    let loan = &self.loans[*id];
                    let mut via = loan.parents.clone();
                    via.insert(*id);
                    via.extend(holder_via.iter().copied());
                    if !loan.mutable {
                        let key = self.loan_key(
                            *id,
                            value.through.contains(id),
                            value.stored.contains(id),
                        );
                        let exclusive_via: Vec<usize> = via
                            .iter()
                            .copied()
                            .filter(|v| self.loans[*v].mutable)
                            .collect();
                        let merge_key = (key, loan.view.clone(), exclusive_via);
                        if let Some(&index) = merged_shared.get(&merge_key) {
                            places[index].1.extend(via);
                            continue;
                        }
                        merged_shared.insert(merge_key, places.len());
                    }
                    places.push((loan.place.clone(), via));
                }
                if places.is_empty() {
                    if matches!(reference.kind, E::Local(id) if self.reported.contains(&id))
                        || !self.reads_cleared(reference)
                    {
                        return Ok(places);
                    }
                    return Err(error(
                        DiagnosticKind::ReferenceWithoutOwner,
                        "reference has no live owner",
                        expression.span,
                    ));
                }
                Ok(places)
            }
            _ => Err(self.borrow_of_temporary(expression)),
        }
    }

    /// E1013 for a borrow of a value that is not a place. A local converted into an anonymous
    /// union, by a widening (A25, the `match` of `Checker::retag`) or an injection (A24, a
    /// `Construct` of a case of the anonymous union), is a temporary although the source names
    /// the local, so the error says how to bind the converted value.
    #[inline(never)]
    pub(in crate::ownership) fn borrow_of_temporary(&self, expression: &TypedExpr) -> Diagnostic {
        let converted = match &expression.kind {
            E::Match(m)
                if m.arms.iter().any(|arm| {
                    arm.alternatives.iter().any(|alternative| {
                        alternative.bindings.iter().any(|(binding, _)| {
                            binding.provenance == crate::syntax::Provenance::Generated
                                && binding.name.starts_with("$retag")
                        })
                    })
                }) =>
            {
                Some(&m.value)
            }
            E::Construct {
                union_id,
                payload: Some(value),
                ..
            } if self.module.unions[*union_id].is_anonymous() => Some(value),
            _ => None,
        };
        let name = converted.and_then(|value| match value.kind {
            E::Local(id) => self.declarations.get(&id).map(|local| local.name.as_str()),
            _ => None,
        });
        let Some(name) = name else {
            let mut diag = error(
                DiagnosticKind::BorrowOfTemporary,
                "borrow requires a local place; bind the temporary with 'let' first",
                expression.span,
            );
            if let Some(help) = self.module.compound_assigns.chained_window_helps.get(&(
                expression.span.source,
                expression.span.start,
                expression.span.end,
            )) {
                diag = diag.with_help(help.clone());
            }
            return diag;
        };
        let union = expression.ty.display(&self.module.types());
        Diagnostic::of(
            DiagnosticKind::BorrowOfTemporary,
            format!(
                "borrow requires a local place; '{name}' converted into {union} is a temporary value"
            ),
            expression.span,
        )
        .with_help(format!(
            "bind the converted value first, as in 'let wide: {union} = {name}', and pass 'wide'; or take the parameter with 'own'"
        ))
    }

    /// A13 M8 / GD48 (A): a write or an exclusive reborrow cannot pass through any shared reference
    /// (`Type::Reference(_, false)`), regardless of the loans carried by the dereferenced value
    /// (which may mix shared and exclusive loans or share a single parameter loan).
    #[inline(never)]
    pub(in crate::ownership) fn shared_exclusive(
        &self,
        mut target: &TypedExpr,
        span: Span,
    ) -> Result<(), Diagnostic> {
        loop {
            target = match &target.kind {
                E::Dereference(reference) => {
                    if matches!(&reference.ty, Type::Reference(_, false)) {
                        return Err(error(
                            DiagnosticKind::MutateThroughSharedReference,
                            "cannot mutate or exclusively reborrow through a shared reference",
                            span,
                        )
                        .with_help(
                            "write through a 'let mut' variable that holds the whole value, or take it by 'ref mut'",
                        ));
                    }
                    reference
                }
                E::Field(value, _)
                | E::Index(value, _)
                | E::ListTail(value, _)
                | E::UnionPayload { value, .. } => value,
                _ => return Ok(()),
            };
        }
    }

    /// An exclusive slice `ref mut source[start..end]` (C08). The source descriptor is read first,
    /// so a shared guard covers the bounds, which may read but not change it; the exclusive loan
    /// starts after them.
    #[inline(never)]
    pub(in crate::ownership) fn exclusive_slice(
        &mut self,
        source: &TypedExpr,
        start: &Option<Box<TypedExpr>>,
        end: &Option<Box<TypedExpr>>,
        during: &BTreeSet<usize>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let reserve_this =
            std::mem::take(&mut self.reserving_borrow) && start.is_none() && end.is_none();
        self.shared_exclusive(source, span)?;
        let places = self.exclusive_places(source, during)?;
        let mut guard = Value::default();
        for (place, via) in &places {
            self.access(place, via, Use::Borrow, span)?;
            guard
                .loans
                .insert(self.loan(place.clone(), false, via.clone(), span));
        }
        self.held.push(guard);
        for bound in start.iter().chain(end) {
            self.eval(bound, Use::Consume, during)?;
        }
        self.held.pop();
        let mut result = Value::default();
        for (place, via) in places {
            self.access(&place, &via, Use::MutBorrow, span)?;
            self.borrow_event(&place, via.is_empty(), true, span);
            let saved_via = reserve_this.then(|| via.clone());
            let loan = self.loan(place, true, via, span);
            if let Some(saved_via) = saved_via {
                self.reserved_loans.insert(loan);
                self.just_reserved.push((loan, saved_via));
            }
            result.loans.insert(loan);
        }
        Ok(result)
    }

    /// The places that a write or an exclusive borrow of `target` reaches (A13). A dereferenced
    /// value that holds exclusive loans refers to their places; its shared loans come from the
    /// shared fields of a record or from the other arguments of a call that it was merged with.
    /// `shared_exclusive` verifies beforehand that every reference on the target path is exclusive
    /// (GD48).
    #[inline(never)]
    pub(in crate::ownership) fn exclusive_places(
        &mut self,
        target: &TypedExpr,
        live: &BTreeSet<usize>,
    ) -> Result<Vec<(Place, BTreeSet<usize>)>, Diagnostic> {
        let places = self.place(target, live)?;
        let mut through_deref = false;
        let mut cur = target;
        loop {
            match &cur.kind {
                E::Dereference(_) => {
                    through_deref = true;
                    break;
                }
                E::Field(inner, _)
                | E::UnionPayload { value: inner, .. }
                | E::Index(inner, _)
                | E::ListTail(inner, _) => cur = inner,
                _ => break,
            }
        }
        if !through_deref {
            return Ok(places);
        }
        let exclusive = |(place, via): &(Place, BTreeSet<usize>)| {
            let mut path = via
                .iter()
                .filter(|id| self.loans[**id].place.overlaps(place))
                .peekable();
            path.peek().is_some() && path.all(|id| self.loans[*id].mutable)
        };
        if places.iter().any(exclusive) {
            Ok(places
                .into_iter()
                .filter(|place| exclusive(place))
                .collect())
        } else {
            Ok(places)
        }
    }

    /// A13 Phase 2: stores a value with `value`'s loans in `place` through a reference. A local
    /// owner keeps the new loans with its old ones; a parameter's target accepts only borrows of
    /// the inputs with the region that its type names for the target, which callers keep.
    #[inline(never)]
    pub(in crate::ownership) fn store_through(
        &mut self,
        place: &Place,
        value: &Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        const UNNAMED: &str =
            "assigning borrowed values through references requires explicit lifetimes";
        if self.external.contains(&place.root) {
            let Some(target) = self
                .slots
                .get(&(place.root, place_slot(place)))
                .filter(|slot| !slot.target_regions.is_empty())
            else {
                return Err(error(
                    DiagnosticKind::StoreRegionUnnamed,
                    format!(
                        "{UNNAMED}; name the target's region apart from the reference's, as in 'ref mut {{r}} T {{s}}', and store borrows of inputs with region 's'"
                    ),
                    span,
                ));
            };
            for id in &value.loans {
                let place = &self.loans[*id].place;
                // Static data outlives the caller's data, so storing a borrow of it is fine.
                if is_static_root(place.root) {
                    continue;
                }
                if !self.external.contains(&place.root) {
                    return Err(error(
                        DiagnosticKind::StoreLocalBorrowThroughReference,
                        "cannot store a borrow of a local value through a reference parameter; the caller's data would outlive it",
                        span,
                    ));
                }
                let region = self
                    .slots
                    .get(&(place.root, place_slot(place)))
                    .and_then(|slot| slot.region);
                if !region.is_some_and(|region| target.target_regions.contains(&region)) {
                    return Err(error(
                        DiagnosticKind::StoreRegionMismatch,
                        "the stored borrow does not have the region of the reference's target; store a borrow of an input with that region",
                        span,
                    ));
                }
            }
            return Ok(());
        }
        let Some((local, owner)) = self.state.locals.get_mut(&place.root) else {
            return Err(error(DiagnosticKind::StoreRegionUnnamed, UNNAMED, span));
        };
        let ty = local.ty.clone();
        owner.absorb(value);
        owner.regions = None;
        for (owned, stored) in owner.closed_result.iter_mut().zip(value.closed_result) {
            *owned &= stored;
        }
        // A31: an owner that may run code when it is dropped now holds what was stored (A28's
        // `dropped`).
        if self.dropped.is_some() && !value.loans.is_empty() && self.drop_runs(&ty) {
            self.dropped
                .as_mut()
                .expect("checked above")
                .extend(&value.loans);
        }
        let root = place.root;
        self.store_exported(root, value, span, false);
        self.drop_hides_owner(root, &ty, value, span);
        Ok(())
    }

    /// A13 Phase 2: the loans of the borrows inside the targets of the references `references`:
    /// a local owner's stored loans, or a parameter's target loans.
    pub(in crate::ownership) fn target_loans(
        &self,
        references: &BTreeSet<usize>,
    ) -> BTreeSet<usize> {
        let mut loans = BTreeSet::new();
        for id in references {
            let place = &self.loans[*id].place;
            if let Some((_, value)) = self.state.locals.get(&place.root) {
                loans.extend(&value.loans);
            } else if let Some(slot) = self
                .slots
                .get(&(place.root, place_slot(place)))
                .filter(|slot| !slot.target.is_empty())
            {
                loans.extend(&slot.target);
            } else {
                loans.insert(*id);
            }
        }
        loans
    }

    /// The loans that slot `slot` of the input `index` passes to a call of a function with named
    /// regions: the slot's own loans, and the borrows inside the targets of the references whose
    /// targets have the slot's region (A13 Phase 2).
    pub(in crate::ownership) fn input_slot_loans(
        &self,
        slots: Option<&RegionSlots>,
        index: usize,
        slot: usize,
        argument: &TypedExpr,
        value: &Value,
    ) -> BTreeSet<usize> {
        if slots.is_some_and(|slots| slots.targets.get(index) == Some(&true)) {
            return if slot == 0 || matches!(argument.kind, E::BorrowOperand(_)) {
                value.loans.clone()
            } else {
                self.target_loans(&value.loans)
            };
        }
        let mut loans = self.slot_loans(value, &argument.ty, 1 << slot);
        let region_targets = match &argument.ty {
            Type::Record(id, _) => self.module.records[*id].region_targets.as_slice(),
            Type::Union(id, _) => self.module.unions[*id].region_targets.as_slice(),
            _ => &[],
        };
        for (references, targets) in region_targets.iter().enumerate() {
            if targets & (1 << slot) != 0 {
                let references = self.slot_loans(value, &argument.ty, 1 << references);
                loans.extend(self.target_loans(&references));
            }
        }
        loans
    }

    /// A13 Phase 2: a direct call of `function` may store the inputs with a target's region in the
    /// targets of its exclusive references, so their owners keep those loans. The callee value
    /// and the arguments are on `held` from `start`.
    #[inline(never)]
    pub(in crate::ownership) fn store_arguments(
        &mut self,
        function: usize,
        arguments: &[TypedExpr],
        start: usize,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let module = self.module;
        let function = &module.functions[function];
        let Some(slots) = function.region_slots.as_ref().filter(|slots| slots.writes) else {
            return Ok(());
        };
        for (index, parameter) in function.parameters.iter().enumerate() {
            for (slot, regions) in slots.written_targets(index, &parameter.ty, module.types()) {
                let value = &self.held[start + 1 + index];
                let references = if slots.targets[index] {
                    value.loans.clone()
                } else {
                    self.slot_loans(value, &arguments[index].ty, 1 << slot)
                };
                let mut stored = Value::default();
                for (input, input_slots) in slots.parameters.iter().enumerate() {
                    for (input_slot, region) in input_slots.iter().enumerate() {
                        if region.is_some_and(|region| regions.contains(&region)) {
                            if matches!(
                                &arguments[input].kind,
                                E::BorrowOperand(inner) if !Self::is_place(inner)
                            ) && matches!(
                                function.parameters[input].ty,
                                Type::Reference(_, false)
                            ) && (!slots.targets[input] || input_slot == 0)
                            {
                                return Err(Self::temporary_borrow_stored(span));
                            }
                            stored.loans.extend(self.input_slot_loans(
                                Some(slots),
                                input,
                                input_slot,
                                &arguments[input],
                                &self.held[start + 1 + input],
                            ));
                        }
                    }
                }
                for reference in references {
                    let loan = &self.loans[reference];
                    if !loan.mutable {
                        continue;
                    }
                    let place = loan.place.clone();
                    if stored.loans.iter().any(|id| {
                        *id != reference
                            && (self.loans[*id].place.overlaps(&place)
                                || (!unmarked_fields(&place).is_empty()
                                    && self.loans[*id].place.root == place.root))
                    }) {
                        return Err(error(
                            DiagnosticKind::SelfReferentialStore,
                            "cannot store a reference inside its own owner",
                            span,
                        ));
                    }
                    self.store_through(&place, &stored, span)?;
                }
            }
        }
        Ok(())
    }

    /// A31: whether store facts apply in this check: the specialized bodies, whose types are
    /// concrete and whose lambdas are lifted, of a module that has a seed (`CallFacts::seeded`).
    /// The abstract bodies of the inference keep A28's guard where they lend a way to write and
    /// may store (`lending_bodies`).
    pub(in crate::ownership) fn tracks_stores(&self) -> bool {
        !self.infer && self.facts.seeded
    }

    /// A31: whether a value of type `ty` reaches a mutable cell whose contents may hold a loan
    /// (`Type::is_mutable_cell`), through stored values, references and shared pointers.
    pub(in crate::ownership) fn reaches_cell(&mut self, ty: &Type) -> bool {
        if let Some(known) = self.cell_types.get(ty) {
            return *known;
        }
        let types = self.module.types();
        let found = types.reaches(&without_views(ty), |part| part.is_mutable_cell(&types));
        self.cell_types.insert(ty.clone(), found);
        found
    }

    /// A31: the type of the local `id` when it is an owned parameter of the body (`own m`, or a
    /// by-value parameter of edition 2026): one whose type is no reference, whose external loan
    /// (`external_loans`) stands for what the caller's value holds. A capture of a lifted lambda
    /// is none: the environment owns it (`capture_roots`).
    pub(in crate::ownership) fn owned_parameter(&self, id: usize) -> Option<Type> {
        let root = usize::MAX - id;
        if !self.parameter_roots.contains_key(&root) || self.capture_roots.contains(&root) {
            return None;
        }
        self.declarations
            .get(&id)
            .map(|local| local.ty.clone())
            .filter(|ty| !matches!(ty, Type::Reference(..)))
    }

    /// A31: whether the place at `fields` in a value of type `ty` is a mutable cell
    /// (`Type::is_mutable_cell`) that the value stores itself: a field of a record, an element of
    /// a tuple or of a collection on the way (a payload or a region slot names no type, and counts
    /// as none).
    pub(in crate::ownership) fn place_is_cell(&self, ty: &Type, fields: &[usize]) -> bool {
        let types = self.module.types();
        let mut current = ty.clone();
        for &field in fields {
            current = match &current {
                Type::Record(id, arguments) if field < types.records[*id].fields.len() => {
                    types.record_field(*id, arguments, field)
                }
                Type::Tuple(elements) if field < elements.len() => elements[field].clone(),
                Type::Array(inner)
                | Type::List(inner)
                | Type::Vec(inner)
                | Type::FixedArray(inner, _)
                    if field == ELEMENT =>
                {
                    (**inner).clone()
                }
                _ => return false,
            };
        }
        current.is_mutable_cell(&types)
    }

    /// A31: whether a value of type `ty` reaches a mutable cell whose contents may hold a loan
    /// (`reaches_cell`) behind a reference or a shared pointer (`Rc`, `Arc` or a weak pointer):
    /// a cell that other values than one that owns the value may reach. Cached by type.
    pub(in crate::ownership) fn reaches_shared_cell(&mut self, ty: &Type) -> bool {
        if let Some(known) = self.shared_cell_types.get(ty) {
            return *known;
        }
        let types = self.module.types();
        let found = types.reaches(&without_views(ty), |part| {
            matches!(part, Type::Reference(..) | Type::Shared(..))
                && types.reaches(part, |inner| inner.is_mutable_cell(&types))
        });
        self.shared_cell_types.insert(ty.clone(), found);
        found
    }

    /// A31: what the type `ty` says about the stores that reach a value of it, cached by type:
    ///
    /// - `hides`: it reaches (through stored values, references and shared pointers) a value
    ///   whose type does not show what it holds or reaches: a function value, a dyn value or an
    ///   `Owned.Function` (`hides_environment`);
    /// - `holds`: a place of the type can hold a stored loan: the type carries loans, hides an
    ///   environment or reaches a cell whose contents may hold one (a `[i64]` or an `i64` cannot);
    /// - `dynamic`: it reaches a dyn value, whose stored value a method gets through its receiver.
    pub(in crate::ownership) fn hidden_type(&mut self, ty: &Type) -> (bool, bool, bool) {
        if let Some(known) = self.hidden_types.get(ty) {
            return *known;
        }
        let types = self.module.types();
        let plain = without_views(ty);
        let hides = hides_environment(&plain, &types);
        let dynamic = types.reaches(&plain, |part| matches!(part, Type::Dyn(_)));
        let holds = hides || plain.carries_loans(&types) || self.reaches_cell(ty);
        self.hidden_types
            .insert(ty.clone(), (hides, holds, dynamic));
        (hides, holds, dynamic)
    }

    /// A31: the provenance scan of the body (`OwnerScan`), made with every binding of the body.
    /// It keeps the answers for the expressions of the body only (`OwnerScan::lasting_in`): the
    /// check also asks about expressions that it makes for a moment.
    pub(in crate::ownership) fn owner_scan(&mut self) -> &mut OwnerScan<'a, 'run> {
        if self.owner_scan.is_none() {
            let facts: &'run CallFacts = self.facts;
            // A mutable parameter counts as fresh (`OwnerScan::params`).
            let declarations = &self.declarations;
            let parameters = self
                .parameter_roots
                .iter()
                .map(|(root, index)| (usize::MAX - root, *index))
                .filter(|(id, _)| declarations.get(id).is_some_and(|local| !local.mutable));
            let mut scan =
                OwnerScan::new(self.module, &facts.owners, parameters).lasting_in(self.body);
            scan.walk(self.body);
            self.owner_scan = Some(scan);
        }
        self.owner_scan.as_mut().expect("made above")
    }

    /// A31: whether the value of `expression` may share a hidden environment (`Own`): be or hold
    /// a function value that owns its cell (or a copy of one), or reach a cell. One that cannot
    /// gives a call no way into such an environment, and keeps nothing that is stored there.
    pub(in crate::ownership) fn may_own(&mut self, expression: &TypedExpr) -> bool {
        !self.owner_scan().query(expression).is_none()
    }

    /// A31: whether the immutable local `id` is bound to a value that cannot share a hidden
    /// environment (`may_own`).
    pub(in crate::ownership) fn holds_no_owner(&mut self, id: usize) -> bool {
        self.owner_scan()
            .env
            .get(&id)
            .is_some_and(|(own, _)| own.is_none())
    }

    /// A31: whether a value of type `ty` may share, with values that hold no loan of it, the cell
    /// that a function value that owns it writes (`store_hidden`): it may hold such a function
    /// value (a type of `CallFacts::owned_types`, a dyn value when one is, an `Owned.Function`),
    /// or reaches a cell (`argument_type`). A closure that captured a `ref string`, and a function
    /// of a type that no such owner has, share nothing.
    pub(in crate::ownership) fn shares_hidden(&mut self, ty: &Type) -> bool {
        self.argument_type(ty).1
    }

    /// A31: whether a store through the borrow `loan` reaches what its place holds. An exclusive
    /// borrow does when a place of the type that it borrows can hold a stored loan (`ref mut
    /// [i64..]` and `ref mut i64` cannot). A shared borrow does when the type of its place reaches
    /// a mutable cell, a dyn value whose methods may store or give back a place to store into
    /// (`CallFacts::dyn_target`), or, in a module where some function value stores into what its
    /// environment reaches (`CallFacts::sinks`), a function value or an `Owned.Function`. The
    /// type of a local root is its declaration's and that of an external root its parameter's
    /// (the target of a reference parameter, for an exclusive borrow); a root without a
    /// declaration counts as reaching one.
    pub(in crate::ownership) fn store_target(&mut self, loan: usize) -> bool {
        let root = self.loans[loan].place.root;
        if is_static_root(root) {
            return false;
        }
        let external = self.external.contains(&root);
        let id = if external { usize::MAX - root } else { root };
        let Some(ty) = self.declarations.get(&id).map(|local| local.ty.clone()) else {
            return true;
        };
        // A shared borrow of a part of the root that can hold nothing (no cell, no loan, no
        // environment, no dyn value: a string or a number, `ref p1.s`) leads nowhere, whatever
        // the rest of the root reaches: a store reaches no place through it. So a borrow of
        // `p1.s` that a call kept in the cell of `p2.h` (`StoreFacts::kept_paths`) does not make
        // a later store where `p2` reaches a store into `p1`. Only a place that is the part that
        // the loan borrows (`exact_loan`) tells its type: the fields of a borrow through a
        // reference that a value holds name a part of another value.
        if !self.loans[loan].mutable
            && !self.loans[loan].place.fields.is_empty()
            && self.exact_loan(loan)
            && let Some(part) = self.place_type(&self.loans[loan].place.clone())
            && !part.contains_unknown()
            && self.hidden_type(&part) == (false, false, false)
        {
            return false;
        }
        if self.loans[loan].mutable {
            let types = self.module.types();
            let place = match ty {
                Type::Reference(target, _) if external => *target,
                ref union_ty
                    if external
                        && matches!(
                            crate::abi::std_maybe_payload(union_ty, &types),
                            Some(Type::Reference(..))
                        ) =>
                {
                    let Some(Type::Reference(target, _)) =
                        crate::abi::std_maybe_payload(union_ty, &types)
                    else {
                        unreachable!()
                    };
                    (**target).clone()
                }
                ty => ty,
            };
            return self.hidden_type(&place).1;
        }
        // An owned parameter (`own m`, or a by-value parameter of edition 2026) owns the cells that
        // it stores itself: the caller moved it in, and a plain cell cannot be shared. Only a cell
        // behind a reference or a shared pointer (`Arc<Mutex<...>>`) may be the caller's too, so
        // only through one does a store into the parameter's cells reach the caller's data. A
        // capture of a lifted lambda is the environment's, which outlives the call: its cells are
        // the caller's data (`capture_roots`).
        if self.reaches_cell(&ty)
            && (!external
                || matches!(ty, Type::Reference(..))
                || self.capture_roots.contains(&root)
                || self.reaches_shared_cell(&ty))
        {
            return true;
        }
        let (hides, _, dynamic) = self.hidden_type(&ty);
        if !hides {
            return false;
        }
        if let Some(known) = self.shared_targets.get(&ty) {
            return *known;
        }
        let types = self.module.types();
        let facts: &CallFacts = self.facts;
        let plain = without_views(&ty);
        // A dyn value is reached through the methods of its vtables (`CallFacts::dyn_targets`);
        // a function value of a type that may store into what its environment reaches
        // (`CallFacts::sink_types`), or an `Owned.Function`, in a module where some function value
        // does.
        let found = (dynamic
            && types.reaches(
                &plain,
                |part| matches!(part, Type::Dyn(dyn_type) if facts.dyn_target(dyn_type)),
            ))
            || (facts.sinks
                && types.reaches(&plain, |part| match part {
                    Type::Function(..) => owned_suffix(part, usize::MAX, &facts.sink_types),
                    _ => {
                        part.is_owned_function(&types)
                            || (facts.seq_state
                                && !facts.sink_types.is_empty()
                                && part.sequence_element(&types).is_some())
                    }
                }));
        self.shared_targets.insert(ty, found);
        found
    }

    /// A31: whether a store where `target` reaches stores anywhere (`store_target`).
    pub(in crate::ownership) fn has_targets(&mut self, target: &Value) -> bool {
        let loans: Vec<usize> = target.loans.iter().copied().collect();
        loans.into_iter().any(|loan| self.store_target(loan))
    }

    /// A31: the first deferred error of the body (`deferred`).
    pub(in crate::ownership) fn defer(&mut self, diagnostic: Diagnostic) {
        if self.deferred.is_empty() {
            self.deferred.push(diagnostic);
            self.store_changes += 1;
        }
    }

    #[cold]
    pub(in crate::ownership) fn local_borrow_stored(span: Span) -> Diagnostic {
        error(
            DiagnosticKind::StoreLocalBorrowThroughReference,
            "cannot store a borrow of a local value through a reference parameter; the caller's data would outlive it",
            span,
        )
    }

    /// A31: the error of a call of a callee whose body passes a borrow of its own local value to
    /// the function value that the call hands it, when that function value may keep the borrow
    /// where the caller's data reaches: one whose body the check does not see (`seen` false), or
    /// one whose facts store it there. The local value is the callee's, so the error names the
    /// callee (`callee`, the named function of the call) rather than a local of this body.
    #[cold]
    pub(in crate::ownership) fn callee_borrow_stored(
        &self,
        callee: Option<usize>,
        span: Span,
        seen: bool,
        overwritten: bool,
    ) -> Diagnostic {
        let subject = callee.map_or_else(
            || "the function value".to_owned(),
            |id| self.callee_subject(id),
        );
        // A31: a borrow of the target of a 'ref mut' parameter that the callee writes afterwards.
        if overwritten {
            let message = if seen {
                format!(
                    "cannot pass this function value here: {subject} passes it a borrow of what one of its own 'ref mut' parameters points at and writes there afterwards, and the function value stores what it is given where it outlives that write"
                )
            } else {
                format!(
                    "cannot pass this function value here: {subject} passes it a borrow of what one of its own 'ref mut' parameters points at and writes there afterwards, and a function value whose body the check does not see may keep what it is given beyond that write"
                )
            };
            return error(DiagnosticKind::StoreLocalBorrowThroughReference, message, span)
                .with_help(if seen {
                    "pass a function value that does not store its argument, or make the callee write before it passes the borrow"
                } else {
                    "pass a lambda or a named function directly, so that the check sees what it stores, or make the callee write before it passes the borrow"
                });
        }
        let message = if seen {
            format!(
                "cannot pass this function value here: {subject} passes it a borrow of a local value of its own, and the function value stores what it is given where the caller's data would outlive that value"
            )
        } else {
            format!(
                "cannot pass this function value here: {subject} passes it a borrow of a local value of its own, and a function value whose body the check does not see may keep what it is given where the caller's data would outlive that value"
            )
        };
        error(DiagnosticKind::StoreLocalBorrowThroughReference, message, span).with_help(
            if seen {
                "pass a function value that does not store its argument, or make the callee pass an owned value"
            } else {
                "pass a lambda or a named function directly, so that the check sees what it stores, or make the callee pass an owned value"
            },
        )
    }

    /// A31: how an error names the callee `id`: its declared name (an instance of a generic
    /// function is `leak.$mono.2`); for a method of an instance (`$instance.816.leak`), the
    /// method; for a lambda (lifted to a function named by its number), the local of this body
    /// that is bound to it (`let leak = \r k -> ...`, or a `let rec`), else "the lambda".
    #[cold]
    pub(in crate::ownership) fn callee_subject(&self, id: usize) -> String {
        let function = &self.module.functions[id];
        let name = function.name.as_str();
        let name = name.split(".$mono.").next().unwrap_or(name);
        if name.starts_with("$instance.")
            || matches!(
                function.module.as_str(),
                "$intrinsic" | "$builtin" | "$case"
            )
        {
            return crate::check::effects::display_name(&self.module.functions, id);
        }
        if !matches!(function.module.as_str(), "$lambda" | "$once") {
            return format!("'{name}'");
        }
        let mut pending = vec![self.body];
        while let Some(expression) = pending.pop() {
            if let E::Block { bindings, .. } = &expression.kind
                && let Some((local, _)) = bindings
                    .iter()
                    .find(|(_, value)| matches!(value.kind, E::Closure(lifted, _) if lifted == id))
            {
                return format!("'{}'", local.name);
            }
            pending.extend(expression.children());
        }
        "the lambda".to_owned()
    }

    /// A31: whether `argument` is a fresh exclusive borrow (`ref mut v0`), which ends with the
    /// call: where the callee keeps only shared borrows of what it points at
    /// (`StoreFacts::shared_only`), the caller keeps a shared borrow of the same place
    /// (`shared_copy`). An exclusive reference that lives on after the call (a `ref mut` variable
    /// or parameter) keeps its exclusive loan there.
    pub(in crate::ownership) fn fresh_exclusive(argument: &Arg<'_>) -> bool {
        argument
            .expression
            .is_some_and(|expression| matches!(expression.kind, E::Borrow(_, true)))
    }

    /// A31: the error of a lock's callback that keeps the borrow of the locked value that the lock
    /// lends it (`Arg::locked`) where it outlives the call: in a cell or a value that another
    /// argument or the callback's environment reaches, in a hidden environment, or in code that
    /// may keep it. F10 rejects a result of the callback that holds the borrow for the same reason.
    #[cold]
    pub(in crate::ownership) fn locked_borrow_kept(span: Span) -> Diagnostic {
        error(
            DiagnosticKind::MutexResultRetainsBorrow,
            "a lock's callback cannot keep a borrow of the locked value beyond the call: it stores the borrow, or a value that holds it, where it outlives the lock, and a later write under the lock (through any reference to the lock) may replace and free what it points at",
            span,
        )
        .with_help(
            "store an owned copy of what the callback reads, or read the locked value again under the lock where it is needed",
        )
    }

    /// A31: the error of a call that stores a reference to a temporary argument: the callee keeps
    /// the reference that a read parameter or an operator gets (not what the value holds) where
    /// one of its arguments reaches, and the temporary is dropped right after the call returns.
    #[cold]
    pub(in crate::ownership) fn temporary_borrow_stored(span: Span) -> Diagnostic {
        error(
            DiagnosticKind::StoreLocalBorrowThroughReference,
            "cannot store a borrow of a temporary value: the call keeps a reference to this argument where another argument reaches, and the temporary is dropped when the call returns",
            span,
        )
        .with_help("bind the value with 'let' before the call, in a scope that outlives the place that keeps the reference")
    }

    /// A31: the error of a call that keeps a reference to a temporary argument in itself or in a
    /// temporary made after it (`temporary_dropped_first`).
    #[cold]
    pub(in crate::ownership) fn temporary_dropped_first_error(span: Span) -> Diagnostic {
        error(
            DiagnosticKind::AssignmentExtendsBorrow,
            "cannot keep a borrow of a temporary value in itself or in a temporary made after it: the temporaries that a call borrows are dropped when it returns, in the order in which they were made, as are the parts of a value, and dropping the later one may run a Drop.drop that uses the borrow",
            span,
        )
        .with_help("bind the borrowed value with 'let' before the statement, or make the temporary that keeps the borrow first")
    }

    /// A31: the type of the temporary that the value of `argument` may be or point at, whose
    /// drop the drop-order rule asks about: for a borrowed temporary (`E::BorrowOperand`), the
    /// temporary's; for a reference (or a view), what it points at (`ref Pair` that a callee
    /// passes on points at a `Pair`, or at a part of a temporary that drops one); for a value that
    /// holds no borrow, its own (the element of an `[i64]` that `Array.map` passes on); for any
    /// other value (a closure or a record that holds references), `None`: what it borrows does
    /// not show (`value_type`).
    pub(in crate::ownership) fn temporary_type(&self, argument: &Arg<'_>) -> Option<Type> {
        if let Some(expression) = argument.expression.or(argument.origin)
            && let E::BorrowOperand(inner) = &expression.kind
        {
            return Some(inner.ty.clone());
        }
        match Self::value_type(argument)? {
            Type::Reference(target, _) => Some(without_views(&target)),
            ty @ Type::ArrayView(_) => Some(without_views(&ty)),
            ty if !ty.carries_loans(&self.module.types()) => Some(ty),
            _ => None,
        }
    }

    /// A31: the type of the value of `argument`: its expression's, the outer argument's that it
    /// is (`Arg::origin`), or the type that the callee that passed it on saw (`Arg::ty`).
    pub(in crate::ownership) fn value_type(argument: &Arg<'_>) -> Option<Type> {
        argument
            .expression
            .or(argument.origin)
            .map(|expression| expression.ty.clone())
            .or_else(|| argument.ty.clone())
    }

    /// A31: the parameter of the body that `argument` is, passed on unchanged (`Source::passed`):
    /// an immutable parameter itself, or a reborrow of the whole target of a reference parameter
    /// (`ref *p`, as a reference argument is passed on), written as such or reached as the outer
    /// argument that a callee passed on (`Arg::origin`).
    pub(in crate::ownership) fn passed_parameter(&self, argument: &Arg<'_>) -> Option<usize> {
        let mut expression = argument.expression.or(argument.origin)?;
        if let E::Borrow(inner, _) = &expression.kind
            && let E::Dereference(reference) = &inner.kind
            && matches!(reference.ty, Type::Reference(..))
        {
            expression = reference;
        }
        let E::Local(id) = &expression.kind else {
            return None;
        };
        let index = *self.parameter_roots.get(&(usize::MAX - *id))?;
        self.declarations
            .get(id)
            .is_some_and(|local| !local.mutable)
            .then_some(index)
    }

    /// A31: where the borrowed temporary argument `argument` is dropped (`DropSlot`): the
    /// temporaries that a call borrows are dropped right after it returns, in the order in which
    /// they were made (`f (ref (T { id: 1 })) (ref (T { id: 2 }))` drops 1, then 2; an early exit
    /// drops them in the reverse order, but only before the call: `DropSlot::Temporary`), which
    /// is the order of their operands in the source: arguments are evaluated from left to right,
    /// and the left side of a pipeline first. A value without an expression (one that a callee
    /// passed on, a part of a temporary or a value that the callee made) has no known position.
    pub(in crate::ownership) fn temporary_slot(argument: &Arg<'_>) -> DropSlot {
        match argument.expression.or(argument.origin) {
            Some(expression) => DropSlot::Temporary(expression.span.start),
            None => DropSlot::Unknown,
        }
    }

    /// A31: whether a borrow of the temporary argument `source` that a call keeps in the
    /// temporary argument `target` (the same argument when they are one) may be read by a
    /// `Drop.drop` of `target` after `source` is gone: the drop-order rule
    /// (`borrow_dropped_first`) for two temporaries of a statement (`temporary_slot`), decided by
    /// what a drop of the target's type may read (`temporary_type`; unknown counts). A borrow of
    /// a temporary kept in itself is checked against the drop order of its parts; with
    /// `proven`, the callee showed that order (`StoreFacts::ordered`).
    pub(in crate::ownership) fn temporary_dropped_first(
        &mut self,
        source: &Arg<'_>,
        target: &Arg<'_>,
        proven: bool,
    ) -> bool {
        if !source.dying || !target.dying || self.module.user_drops.is_empty() {
            return false;
        }
        let ty = self.temporary_type(target);
        // A part of what an outer argument points at, kept in another part of it or in it.
        let to = target
            .part
            .as_ref()
            .map(|(outer, _)| *outer)
            .or(target.expression)
            .or(target.origin);
        if let Some((from, fields)) = &source.part
            && to.is_some_and(|to| std::ptr::eq(*from, to))
        {
            let ty = match &from.kind {
                E::BorrowOperand(inner) => Some(inner.ty.clone()),
                _ => match &from.ty {
                    Type::Reference(target, _) => Some(without_views(target)),
                    _ => None,
                },
            };
            let borrowed = Borrowed::Part {
                fields,
                proven: false,
            };
            return self.borrow_dropped_first(DropSlot::Unknown, ty.as_ref(), borrowed);
        }
        let borrowed = if std::ptr::eq(source, target) {
            Borrowed::Part {
                fields: &[],
                proven,
            }
        } else {
            Borrowed::Other(Self::temporary_slot(source))
        };
        self.borrow_dropped_first(Self::temporary_slot(target), ty.as_ref(), borrowed)
    }

    /// A31: the drop-order rule, one for every kind of storage. A value that keeps a borrow
    /// (`holder`, of type `ty`) may run a user `Drop.drop` that reads it when it is dropped, so
    /// what the borrow points at must still be there: a borrow of another storage (`source`) must
    /// be of one that is dropped strictly after the holder (`DropSlot::dropped_before`), and a
    /// borrow of a part of the holder itself must be of a part that its parts that may read are
    /// dropped before (`self_borrow_dropped_first`). Only a holder whose drop may read a borrow
    /// counts (`drop_reads`: a user `Drop` instance that may hold a borrow, reached through the
    /// stored parts of its type or the environments of its function values); an unknown type
    /// counts. Where the borrow came from (an assignment, a write in place, a lock's callback, a
    /// store fact of a callee, a hidden environment) does not matter: the callers look at what
    /// each holder keeps where it is dropped.
    pub(in crate::ownership) fn borrow_dropped_first(
        &mut self,
        holder: DropSlot,
        ty: Option<&Type>,
        borrowed: Borrowed<'_>,
    ) -> bool {
        let Some(ty) = ty else {
            return true;
        };
        match borrowed {
            Borrowed::Part { fields, proven } => self.self_borrow_dropped_first(ty, fields, proven),
            Borrowed::Other(source) => source.dropped_before(holder) && self.drop_reads_cached(ty),
        }
    }

    /// A31: `temporary_dropped_first` for a borrow of the temporary argument `source` that a call
    /// keeps in a hidden environment: one that a temporary argument whose type (`temporary_type`,
    /// for a value that a callee passed on the type that it saw) hides an environment
    /// (`hidden_type`) reaches.
    pub(in crate::ownership) fn temporary_hidden_first(
        &mut self,
        source: &Arg<'_>,
        arguments: &[Arg<'_>],
    ) -> bool {
        if !source.dying || self.module.user_drops.is_empty() {
            return false;
        }
        arguments.iter().any(|target| {
            target.dying
                && self
                    .temporary_type(target)
                    .is_none_or(|ty| self.hidden_type(&ty).0)
                && self.temporary_dropped_first(source, target, false)
        })
    }

    /// A31: `temporary_dropped_first` for code that the check does not see, given `arguments`:
    /// it may keep a borrow of any temporary argument in itself or in any other that may be a
    /// place to store into (`may_reach_store` of `temporary_type`: the element of an `[i64]`
    /// that `Array.map` passes to its callback is none).
    pub(in crate::ownership) fn temporaries_dropped_first(
        &mut self,
        arguments: &[Arg<'_>],
    ) -> bool {
        if self.module.user_drops.is_empty() || !arguments.iter().any(|a| a.dying) {
            return false;
        }
        let types = self.module.types();
        arguments.iter().any(|source| {
            source.dying
                && arguments.iter().any(|target| {
                    target.dying
                        && self
                            .temporary_type(target)
                            .is_none_or(|ty| may_reach_store(&ty, &types))
                        && self.temporary_dropped_first(source, target, false)
                })
        })
    }

    /// A31: adds what `kept` holds to the local owner `root`, as an assignment into it does.
    pub(in crate::ownership) fn absorb_owner(&mut self, root: usize, kept: &Value) {
        self.absorb_owner_with_regions(root, kept, false);
    }

    /// A34 (`cellslots`): like `absorb_owner`, optionally preserving `owner.regions` when the
    /// store is known to target only a region-free field (`field_regions[f] == 0`) of an
    /// immutable multi-region record; `owner.loans` still records `kept` for whole-value checks.
    pub(in crate::ownership) fn absorb_owner_with_regions(
        &mut self,
        root: usize,
        kept: &Value,
        keep_regions: bool,
    ) {
        if kept.loans.is_empty() {
            return;
        }
        let Some((local, owner)) = self.state.locals.get_mut(&root) else {
            return;
        };
        let ty = local.ty.clone();
        let before = (owner.loans.len(), owner.through.len(), owner.stored.len());
        owner.absorb(kept);
        if before != (owner.loans.len(), owner.through.len(), owner.stored.len()) {
            self.store_changes += 1;
        }
        if !keep_regions {
            owner.regions = None;
        }
        for (owned, stored) in owner.closed_result.iter_mut().zip(kept.closed_result) {
            *owned &= stored;
        }
        if self.dropped.is_some() && self.drop_runs(&ty) {
            let loans = kept.loans.clone();
            self.dropped.as_mut().expect("checked above").extend(loans);
        }
    }

    /// A34 (`cellslots`): whether `loan` targets an owned (non-reference-bearing) field such as
    /// `c: Mutex<...>` inside an immutable multi-region record local `root`, so storing into its
    /// cell cannot change any declared region slot (`ref {r}`, `ref {s}`) of `root`.
    pub(in crate::ownership) fn loan_targets_region_free_field(
        &self,
        root: usize,
        loan: usize,
    ) -> bool {
        let Some((local, _)) = self.state.locals.get(&root) else {
            return false;
        };
        if local.mutable {
            return false;
        }
        let Type::Record(record_id, args) = &local.ty else {
            return false;
        };
        let record = &self.module.records[*record_id];
        if record.region_count < 2 {
            return false;
        }
        let place = &self.loans[loan].place;
        if place.root != root {
            return false;
        }
        let Some(&field) = place.fields.first() else {
            return false;
        };
        if field >= record.fields.len() {
            return false;
        }
        let types = self.module.types();
        !types
            .record_field(*record_id, args, field)
            .contains_stored_reference(&types)
    }

    /// A31: stores a value that holds `stored`'s loans where `target` reaches, as `arr[i] = v`
    /// does: the owner of each local place that a target loan (`store_target`) borrows keeps the
    /// loans, and so do the places that its own target loans borrow (the array behind a
    /// `MatrixView.Mut` window, the block that several `Arc`s share). A target of the caller's
    /// (an external root) becomes a store fact of the body, unless what is stored borrows a local
    /// value of the body, which is an error: the caller's data would outlive it.
    pub(in crate::ownership) fn apply_store(&mut self, stored: &Value, target: &Value, span: Span) {
        self.apply_store_within(stored, target, span, false);
    }

    /// `apply_store`; with `local_only`, the targets of the caller's (the external roots) are
    /// left out: the caller substitutes the code that stores there.
    pub(in crate::ownership) fn apply_store_within(
        &mut self,
        stored: &Value,
        target: &Value,
        span: Span,
        local_only: bool,
    ) {
        if stored.loans.is_empty() || target.loans.is_empty() {
            return;
        }
        // The places that the store reaches: (root, whether through exclusive borrows only).
        let mut pending: Vec<(usize, bool)> = Vec::new();
        for &loan in &target.loans {
            if self.replaced_root == Some(self.loans[loan].place.root) {
                continue;
            }
            if self.store_target(loan) {
                pending.push((loan, self.loans[loan].mutable));
            }
        }
        let mut seen = BTreeSet::new();
        let mut reached: Vec<(usize, bool)> = Vec::new();
        // A34 (`cellslots`): tracks for each reached local root whether every target loan reaching
        // it stayed inside a region-free field of an immutable multi-region record.
        let mut region_free_target: BTreeMap<usize, bool> = BTreeMap::new();
        // The reached owners whose loans the store followed (all but a store into an owned
        // parameter's own cell).
        let mut followed: BTreeSet<(usize, bool)> = BTreeSet::new();
        // The external roots, and whether only exclusive borrows reach each.
        let mut external: BTreeMap<usize, bool> = BTreeMap::new();
        // The external roots that a target loan reaches at a place that is not the storage of the
        // parameter's target itself (`place_leaves_storage`).
        let mut leaving: BTreeSet<usize> = BTreeSet::new();
        while let Some((loan, exclusive)) = pending.pop() {
            if !seen.insert((loan, exclusive)) {
                continue;
            }
            let root = self.loans[loan].place.root;
            if is_static_root(root) {
                continue;
            }
            if self.external.contains(&root) {
                *external.entry(root).or_insert(true) &= exclusive;
                if !leaving.contains(&root) && self.place_leaves_storage(&self.loans[loan].place) {
                    leaving.insert(root);
                }
                continue;
            }
            let rf = self.loan_targets_region_free_field(root, loan);
            *region_free_target.entry(root).or_insert(true) &= rf;
            // A store into a cell that an owned parameter stores itself (`Mutex.with_lock (ref
            // c.cell)`, `ref m` for `own m: Mutex<...>`) stays in the parameter's storage: it
            // reaches none of what the caller's value holds (the parameter's own loan), neither a
            // cell behind a reference or a shared pointer nor the environment of a function value
            // that the parameter holds, which only a call of that function value writes.
            let own_cell = self.owned_parameter(root).is_some_and(|ty| {
                let fields = self.loans[loan].place.fields.clone();
                self.place_is_cell(&ty, &fields)
            });
            if reached.contains(&(root, exclusive)) {
                if own_cell || followed.contains(&(root, exclusive)) {
                    continue;
                }
            } else {
                reached.push((root, exclusive));
            }
            let Some((_, owner)) = self.state.locals.get(&root) else {
                continue;
            };
            let held: Vec<usize> = owner.loans.iter().copied().collect();
            if !own_cell {
                followed.insert((root, exclusive));
            }
            for loan in held {
                if own_cell && self.loans[loan].place.root == usize::MAX - root {
                    continue;
                }
                // A borrow of a part of the owner that the owner keeps (`ref p.s` in the cell of
                // `p.h`) leads back to the owner, which the store reached already: following it
                // would reach the owner through a shared borrow too, so that an exclusive borrow of
                // the owner stored there would no longer be a write back.
                if self.loans[loan].place.root == root {
                    continue;
                }
                if self.store_target(loan) {
                    let mutable = self.loans[loan].mutable;
                    pending.push((loan, exclusive && mutable));
                }
            }
        }
        if !local_only {
            for (root, exclusive) in external {
                let leaves = leaving.contains(&root);
                self.store_external(root, exclusive, leaves, stored, span);
            }
        }
        // Through exclusive borrows, an exclusive loan of a place on the way can only be one of
        // those borrows or a reborrow of one (any other exclusive borrow of the place would
        // conflict with them): storing it writes back what the place holds. A shared loan of such
        // a place is none of them: it is what a callee kept of the place in the place itself (the
        // shared borrow `ref p.s` that a `ref mut p` callee wrote into the cell of `p.h`, whose
        // copy `shared_copy` made after the call), a borrow of a part of the owner kept in the
        // owner, which the owner keeps like any other, so that the drop order of its parts is
        // checked and a later write of the borrowed part conflicts with it. Through a shared
        // borrow of a cell, it is a borrow of the cell kept inside it, which the owner keeps too.
        let exclusive_roots: BTreeSet<usize> = reached
            .iter()
            .filter(|(_, exclusive)| *exclusive)
            .map(|(root, _)| *root)
            .collect();
        let mut through_exclusive = stored.clone();
        {
            let loans = &self.loans;
            through_exclusive.loans.retain(|id| {
                !(loans[*id].mutable && exclusive_roots.contains(&loans[*id].place.root))
            });
            let kept = &through_exclusive.loans;
            through_exclusive.through.retain(|id| kept.contains(id));
            through_exclusive.stored.retain(|id| kept.contains(id));
        }
        for (root, exclusive) in reached {
            let mut kept = if exclusive {
                through_exclusive.clone()
            } else {
                stored.clone()
            };
            // The loan that the result of `Rc.share (ref owner)` or `Arc.share (ref owner)` holds
            // in place of what the block holds (`Loan::share`; A28 did not read it through) is no
            // pointer to the owner: kept in the block that the owner shares, it is a cycle that
            // keeps the block alive, which moving the owner does not invalidate. A real borrow
            // of the owner (`ref owner`) stays: it points at the owner's own storage.
            if !exclusive {
                let loans = &self.loans;
                kept.loans
                    .retain(|id| !(loans[*id].share && loans[*id].place.root == root));
                let held = &kept.loans;
                kept.through.retain(|id| held.contains(id));
                kept.stored.retain(|id| held.contains(id));
            }
            let keep_regions = region_free_target.get(&root).copied().unwrap_or(false);
            self.absorb_owner_with_regions(root, &kept, keep_regions);
            // A block that the owner may share went to the caller's data or to a hidden
            // environment earlier: what it took goes there too.
            self.store_exported(root, &kept, span, false);
            // What the owner's drop may hand to a function value that owns the cell that it
            // writes now includes what was stored.
            if let Some(ty) = self
                .state
                .locals
                .get(&root)
                .map(|(local, _)| local.ty.clone())
            {
                self.drop_hides_owner(root, &ty, &kept, span);
            }
        }
    }

    /// A31: a store of `stored` where the parameter with external root `root` reaches: a store
    /// fact from each parameter whose loan it holds, and the error of a borrow of a local value.
    /// A store of the contents of a parameter's own target into that target, through exclusive
    /// borrows only (`exclusive`), writes back what the caller's value holds (`rotate`, `sort`),
    /// which is no fact. Through a cell it is one: the cell may be shared with other owners
    /// (an `Arc<Mutex<...>>` in the value), which do not hold what the value holds. A share of a
    /// local `Rc` or `Arc` owner (`Loan::share`) is an owner of the block, not a borrow of the
    /// local: it stores what the local holds, and the block, which outlives the local in the
    /// caller's data, takes what the body stores into a cell of it later (`export_block`).
    ///
    /// With `leaves`, the store may reach a place that is not the storage of the target itself (a
    /// cell in the block of an `Rc` or `Arc` that it holds, `place_leaves_storage`): a borrow of
    /// the target kept there outlives a replacement of the target (`State::kept_elsewhere`).
    pub(in crate::ownership) fn store_external(
        &mut self,
        root: usize,
        exclusive: bool,
        leaves: bool,
        stored: &Value,
        span: Span,
    ) {
        let Some(&to) = self.parameter_roots.get(&root) else {
            return;
        };
        let stored = &self.expand_views(stored);
        let mut pending: Vec<(usize, bool)> = stored
            .loans
            .iter()
            .map(|loan| (*loan, stored.through.contains(loan)))
            .collect();
        let mut seen = BTreeSet::new();
        while let Some((loan, through)) = pending.pop() {
            if !seen.insert(loan) {
                continue;
            }
            let source = self.loans[loan].place.root;
            if is_static_root(source) {
                continue;
            }
            if let Some(&from) = self.parameter_roots.get(&source) {
                // A share of a block of the dropped value (`share_loans`) stands for what the
                // value holds.
                let part = if through || self.loans[loan].share {
                    Part::Contents
                } else {
                    Part::Value
                };
                if exclusive && from == to && part == Part::Contents {
                    continue;
                }
                // A borrow of the target of a parameter through which the body may write stays
                // live in the caller's data after the store: a later write through the parameter
                // (a push that moves a vector's elements) must not invalidate it. It stays live
                // for the rest of the body (`State::kept`), so that such a write conflicts with it
                // as with a live local borrow, and a write of a disjoint place does not.
                if part == Part::Value && self.writable_external(source) {
                    self.state.kept.insert(loan);
                    if from != to || leaves {
                        self.state.kept_elsewhere.insert(loan);
                    }
                }
                if part == Part::Contents && from != to {
                    let copied: Vec<usize> = self
                        .state
                        .kept
                        .iter()
                        .copied()
                        .filter(|k| self.loans[*k].place.root == source)
                        .collect();
                    if !copied.is_empty() {
                        self.state
                            .contents_elsewhere
                            .entry(source)
                            .or_default()
                            .extend(copied);
                    }
                }
                let dropping = self.dropping.contains(&from);
                // A shared borrow of what an exclusive reference parameter points at.
                let shared = part == Part::Value && self.shared_borrow_of_exclusive(loan);
                // A borrow of a part of the parameter's target kept in that target, which the drop
                // order of the target's parts keeps valid (`StoreFacts::ordered`): one that the
                // body borrowed itself, or the copy of what a callee kept in the same target and
                // proved so (`ordered_loans`: `fn target p = inner p` passes on what `inner`
                // proved).
                // Only a place that is the part that the loan borrows (`exact_loan`) tells it: `let
                // q = child b; ref q.s` borrows a part of a value that `b`'s target reaches.
                let ordered = part == Part::Value
                    && from == to
                    && self.exact_loan(loan)
                    && self.ordered_self_borrow(loan);
                // The place of a borrow of a part of a reference parameter's target, kept in it or
                // where another parameter reaches (`StoreFacts::self_paths`, `kept_paths`: only a
                // place that is the part that the loan borrows, and the whole target otherwise,
                // `self_path`).
                let path = (part == Part::Value)
                    .then(|| self.self_path(loan))
                    .flatten();
                if let Some(stores) = self.stores.as_mut() {
                    let entry = (from, part, to);
                    let some = shared && stores.shared_some.insert(entry);
                    let placed = path.is_some_and(|path| {
                        let paths = if from == to {
                            stores.self_paths.entry(from).or_default()
                        } else {
                            stores.kept_paths.entry((from, to)).or_default()
                        };
                        add_self_path(paths, path)
                    });
                    let changed = if stores.stores.insert(entry) {
                        if dropping {
                            stores.drop_only.insert(entry);
                        }
                        if shared {
                            stores.shared_only.insert(entry);
                        }
                        if ordered {
                            stores.ordered.insert(entry);
                        }
                        true
                    } else {
                        let widened = !dropping && stores.drop_only.remove(&entry);
                        let exclusive = !shared && stores.shared_only.remove(&entry);
                        let unordered = !ordered && stores.ordered.remove(&entry);
                        widened || exclusive || unordered || some || placed
                    };
                    if changed {
                        self.store_changes += 1;
                    }
                }
            } else if !self.external.contains(&source) {
                if self.loans[loan].share
                    && let Some(held) = self.owner_held(source)
                {
                    pending.extend(held.into_iter().map(|(loan, through, _)| (loan, through)));
                    self.export_block(source, ExportTarget::External(root));
                    continue;
                }
                self.defer(Self::local_borrow_stored(span));
                return;
            }
        }
    }

    /// A31: `value` with each borrow of a read-only view of matched storage (`views`) in place of
    /// the loans of the view, through views of views. A view is no value of its own: the code
    /// generation binds the pattern variable to the address of the matched storage (`match m with
    /// Maybe.Some s` reads `s` inside `*m`), so `ref s` points where the view's loans do, into the
    /// caller's data for a view of a shared reference parameter's target, as `ref r.name` does. A
    /// view of a local value or of a temporary has loans of that local, which stay local. So does
    /// a view of the target of a parameter through which the body may write (`writable_external`):
    /// the body may replace the matched value afterwards (`deref m = Maybe.None`), and the stored
    /// borrow would then read the storage of another case.
    pub(in crate::ownership) fn expand_views(&self, value: &Value) -> Value {
        if self.views.is_empty()
            || !value
                .loans
                .iter()
                .any(|loan| self.views.contains(&self.loans[*loan].place.root))
        {
            return value.clone();
        }
        let mut expanded = Value {
            closed_result: value.closed_result,
            ..Value::default()
        };
        let mut pending: Vec<(usize, bool, bool)> = value
            .loans
            .iter()
            .map(|loan| {
                (
                    *loan,
                    value.through.contains(loan),
                    value.stored.contains(loan),
                )
            })
            .collect();
        let mut seen = BTreeSet::new();
        while let Some((loan, through, stored)) = pending.pop() {
            if !seen.insert(loan) {
                continue;
            }
            let root = self.loans[loan].place.root;
            if self.views.contains(&root)
                && let Some(held) = self.owner_held(root)
                && !held
                    .iter()
                    .any(|(held, _, _)| self.writable_external(self.loans[*held].place.root))
            {
                pending.extend(held);
                continue;
            }
            expanded.loans.insert(loan);
            if through {
                expanded.through.insert(loan);
            }
            if stored {
                expanded.stored.insert(loan);
            }
        }
        expanded
    }

    /// A31: whether `root` is the external root of a parameter (or capture) whose type reaches an
    /// exclusive reference, through which the body may write into the caller's data.
    pub(in crate::ownership) fn writable_external(&self, root: usize) -> bool {
        self.external.contains(&root)
            && self
                .declarations
                .get(&(usize::MAX - root))
                .is_some_and(|local| local.ty.reaches_exclusive(&self.module.types()))
    }

    /// A31: the loans that the local owner `root` holds, each with whether it holds it only as
    /// what it read through a reference parameter (`Value::through`) or stored in a cell behind
    /// one (`Value::stored`).
    pub(in crate::ownership) fn owner_held(&self, root: usize) -> Option<Vec<(usize, bool, bool)>> {
        let (_, owner) = self.state.locals.get(&root)?;
        Some(
            owner
                .loans
                .iter()
                .map(|held| {
                    (
                        *held,
                        owner.through.contains(held),
                        owner.stored.contains(held),
                    )
                })
                .collect(),
        )
    }

    /// A31: the type of the strong owner of the block that a value of the `Rc`, `Arc` or weak
    /// pointer type `ty` shares (`Rc<T>` for `Rc.Weak<T>`), which identifies the block's type
    /// apart from how a value points at it.
    pub(in crate::ownership) fn block_owner_type(ty: &Type) -> Option<Type> {
        let Type::Shared(value, kind) = ty else {
            return None;
        };
        let strong = match kind {
            crate::check::SharedKind::Rc | crate::check::SharedKind::RcWeak => {
                crate::check::SharedKind::Rc
            }
            crate::check::SharedKind::Arc | crate::check::SharedKind::ArcWeak => {
                crate::check::SharedKind::Arc
            }
        };
        Some(Type::Shared(value.clone(), strong))
    }

    /// A31: a share of a block of the local owner `owner` (`Loan::share`) went to `target`, which
    /// outlives the local: the caller's data (`store_external`) or a hidden environment
    /// (`store_hidden`). What went there is what the owner held then; a block with a cell takes
    /// more when the body writes into the cell later, through the owner, another share of the
    /// block, a borrow of its contents, a weak pointer that it upgrades or the value that the
    /// owner moves into. The check does not follow the block through those values, so it keeps the
    /// types of the blocks with a cell that the owner may share (`exports`): a later store into a
    /// local whose value may own such a block goes to `target` too (`store_exported`). A block
    /// without a cell takes nothing after it is made. A block that the owner holds behind a dyn
    /// value or a value of a type that the check does not know is not walked by types, and may
    /// hold a cell although the type of its owner shows none (`Rc<B>` of `record B {r} { n: i64,
    /// d: dyn C {r} }`), so such an owner also takes `HIDDEN_BLOCK` there.
    pub(in crate::ownership) fn export_block(&mut self, owner: usize, target: ExportTarget) {
        let Some((local, _)) = self.state.locals.get(&owner) else {
            return;
        };
        let ty = local.ty.clone();
        let mut blocks = self.export_walk(&ty);
        if self.hides_blocks(&ty) {
            blocks.push(HIDDEN_BLOCK);
        }
        self.add_exports(blocks, target);
    }

    /// A31: `export_block(holder, ExportTarget::Local(source))` for a local `holder` whose shares
    /// of the block of the local owner `source` `keep_for_drop` expanded, limited to the types of
    /// blocks that `source`'s type reaches too, when that type shows every block that a value of
    /// it may own. `source`'s drop frees only blocks that it owns: the shared block, each block
    /// that the shared block may hold (`Rc<Leaf>` in `Tree { child: Maybe<Rc<Leaf>> }`), and the
    /// blocks of `source`'s other parts. A block that only `holder`'s type reaches (the
    /// `Rc<Other>` of `RH2 { rc: Rc.share (ref r2), other: Rc<Other> }`) is not one of them, so a
    /// store into it does not concern `source`.
    ///
    /// The walk by types does not see into a dyn value, whose methods get a reference to its data
    /// and may return a reference into it (`Rc.share (C.leaf (ref (Rc.get (ref r2)).d))` shares
    /// an `Rc<Leaf>` that `r2`'s dyn field owns), nor into a value of a type that the check does not
    /// know (a type parameter, whose class methods may do the same). When `source`'s type reaches
    /// one of these (`walk_hides_blocks`), the shared block may be of a type that the walk of
    /// `source`'s type misses, so every block type of `holder`'s type goes to `source`. When
    /// `holder`'s type reaches one, the share itself may be inside it (`H { d: Dyn.of (Box1 { l:
    /// Rc.share (ref r2) }) }`), and so may the blocks that a store into `holder` reaches: a store
    /// into any local whose type reaches one goes to `source` too (`HIDDEN_BLOCK`). A function
    /// value hands out no place inside its environment (a lambda that returns a reference to what
    /// it captured is `E1013`), so no share of a block of the environment is made; a store into
    /// such a block is a store into a hidden environment (`store_hidden`), which every local that
    /// may hold such a value takes.
    pub(in crate::ownership) fn export_shared_block(&mut self, holder: usize, source: usize) {
        let (Some((holder_local, _)), Some((source_local, _))) = (
            self.state.locals.get(&holder),
            self.state.locals.get(&source),
        ) else {
            return;
        };
        let (holder_ty, source_ty) = (holder_local.ty.clone(), source_local.ty.clone());
        let (holder_hides, source_hides) =
            (self.hides_blocks(&holder_ty), self.hides_blocks(&source_ty));
        let blocks = self.export_walk(&holder_ty);
        let mut blocks: Vec<Type> = if source_hides {
            blocks
        } else {
            let freed = self.export_walk(&source_ty);
            blocks
                .into_iter()
                .filter(|block| freed.contains(block))
                .collect()
        };
        if holder_hides {
            blocks.push(HIDDEN_BLOCK);
        }
        self.add_exports(blocks, ExportTarget::Local(source));
    }

    /// A31: the types of the blocks with a cell that a value of type `ty` may own
    /// (`export_block`), by the type of their strong owner, cached by type.
    pub(in crate::ownership) fn export_walk(&mut self, ty: &Type) -> Vec<Type> {
        if let Some(blocks) = self.export_walks.get(ty) {
            return blocks.clone();
        }
        let types = self.module.types();
        let blocks = std::cell::RefCell::new(Vec::new());
        types.reaches(ty, |part| {
            if let Some(block) = Self::block_owner_type(part)
                && let Type::Shared(value, _) = part
                && value.owns_mutable_cell(&types)
            {
                blocks.borrow_mut().push(block);
            }
            false
        });
        let blocks = blocks.into_inner();
        self.export_walks.insert(ty.clone(), blocks.clone());
        blocks
    }

    /// A31: `walk_hides_blocks` of `ty`, cached by type.
    pub(in crate::ownership) fn hides_blocks(&mut self, ty: &Type) -> bool {
        if let Some(hides) = self.hidden_walks.get(ty) {
            return *hides;
        }
        let hides = walk_hides_blocks(ty, &self.module.types());
        self.hidden_walks.insert(ty.clone(), hides);
        hides
    }

    /// A31: the entries of `exports` for `blocks` that went to `target`.
    pub(in crate::ownership) fn add_exports(&mut self, blocks: Vec<Type>, target: ExportTarget) {
        for block in blocks {
            if self.exported.insert((block.clone(), target)) {
                self.exports.push((block, target));
                self.store_changes += 1;
            }
        }
    }

    /// A31: `stored` with each share of a block of a local owner (`Loan::share`) in place of what
    /// the owner holds, through shares of shares, for a store in `target` (`export_block`).
    pub(in crate::ownership) fn expand_shares(
        &mut self,
        stored: &Value,
        target: ExportTarget,
    ) -> Value {
        if !stored.loans.iter().any(|loan| self.loans[*loan].share) {
            return stored.clone();
        }
        let mut expanded = Value {
            closed_result: stored.closed_result,
            ..Value::default()
        };
        let mut pending: Vec<(usize, bool, bool)> = stored
            .loans
            .iter()
            .map(|loan| {
                (
                    *loan,
                    stored.through.contains(loan),
                    stored.stored.contains(loan),
                )
            })
            .collect();
        let mut seen = BTreeSet::new();
        let mut owners = Vec::new();
        while let Some((loan, through, stored_flag)) = pending.pop() {
            if !seen.insert(loan) {
                continue;
            }
            let source = self.loans[loan].place.root;
            if self.loans[loan].share
                && !is_static_root(source)
                && !self.external.contains(&source)
                && let Some(held) = self.owner_held(source)
            {
                pending.extend(held);
                owners.push(source);
                continue;
            }
            expanded.loans.insert(loan);
            if through {
                expanded.through.insert(loan);
            }
            if stored_flag {
                expanded.stored.insert(loan);
            }
        }
        // What a block owner exports depends on its type only: one walk per type, so that a chain
        // of shares (`let s2 = Rc.share (ref s1)`, ...) costs one walk, not one per owner.
        let mut walked: Vec<Type> = Vec::new();
        for owner in owners {
            let Some((local, _)) = self.state.locals.get(&owner) else {
                continue;
            };
            if walked.contains(&local.ty) {
                continue;
            }
            walked.push(local.ty.clone());
            self.export_block(owner, target);
        }
        expanded
    }

    /// A31: the local `root` took `kept` (`absorb_owner`). When its value may own a block that went
    /// to the caller's data or to a hidden environment (`exports`), the store may have been into
    /// that block, so `kept` goes there too. `hidden` is a store of `store_hidden`, which every
    /// hidden environment took already.
    pub(in crate::ownership) fn store_exported(
        &mut self,
        root: usize,
        kept: &Value,
        span: Span,
        hidden: bool,
    ) {
        if self.exports.is_empty() || self.exporting || kept.loans.is_empty() {
            return;
        }
        let Some((local, _)) = self.state.locals.get(&root) else {
            return;
        };
        let ty = local.ty.clone();
        let skip_local_exports = self.fresh_locals.contains(&root);
        self.store_exported_into_filtered(&ty, kept, span, hidden, skip_local_exports);
    }

    pub(in crate::ownership) fn store_exported_into(
        &mut self,
        ty: &Type,
        kept: &Value,
        span: Span,
        hidden: bool,
    ) {
        self.store_exported_into_filtered(ty, kept, span, hidden, false);
    }

    fn export_reaches(&self, block: &Type, ty: &Type, hides: bool) -> bool {
        if hides {
            return true;
        }
        let types = self.module.types();
        if *block == HIDDEN_BLOCK {
            return types.reaches(
                ty,
                |part| matches!(part, Type::Shared(value, _) if value.owns_mutable_cell(&types)),
            );
        }
        types.reaches(ty, |part| {
            Self::block_owner_type(part).is_some_and(|owner| owner == *block)
        })
    }

    fn has_exported_targets(&mut self, ty: &Type) -> bool {
        if self.exports.is_empty() || self.exporting {
            return false;
        }
        let hides = self.hides_blocks(ty);
        self.exports
            .iter()
            .any(|(block, _)| self.export_reaches(block, ty, hides))
    }

    pub(in crate::ownership) fn store_exported_into_filtered(
        &mut self,
        ty: &Type,
        kept: &Value,
        span: Span,
        hidden: bool,
        skip_local_exports: bool,
    ) {
        if self.exports.is_empty() || self.exporting || kept.loans.is_empty() {
            return;
        }
        let hides = self.hides_blocks(ty);
        let exports = &self.exports;
        let mut targets: Vec<ExportTarget> = Vec::new();
        let mut seen: BTreeSet<ExportTarget> = BTreeSet::new();
        // One walk of `ty` per type of block, however many places it went to.
        let mut reached: BTreeMap<&Type, bool> = BTreeMap::new();
        for (block, target) in exports {
            if (hidden && *target == ExportTarget::Hidden)
                || (skip_local_exports && matches!(target, ExportTarget::Local(_)))
                || seen.contains(target)
            {
                continue;
            }
            let reaches = *reached
                .entry(block)
                .or_insert_with(|| self.export_reaches(block, ty, hides));
            if reaches {
                seen.insert(*target);
                targets.push(*target);
            }
        }
        if targets.is_empty() {
            return;
        }
        self.exporting = true;
        for target in targets {
            match target {
                ExportTarget::External(external) => {
                    self.store_external(external, false, true, kept, span);
                }
                ExportTarget::Hidden => self.store_hidden(kept, span),
                ExportTarget::Local(holder) => self.absorb_owner(holder, kept),
            }
        }
        self.exporting = false;
    }

    /// A31: a store of `stored` in an environment that the check cannot name: that of a function
    /// value, a dyn value or an `Owned.Function` that owns the cell that its code writes (a
    /// lambda that captured an `Arc<Mutex<...>>` by value), in a module that makes such a value
    /// (`CallFacts::owned_sinks`). The value may be a copy, and a copy shares the cell without
    /// holding a loan of anything, so every value that may share it holds what was stored: every
    /// local whose type may hold such a function value or reaches a cell (`shares_hidden`), the values bound
    /// later that were made before (`hidden_log`), and the caller's values of such types (a fact of
    /// the body, `StoreFacts::hidden`, when a parameter has such a type). A borrow of a local value
    /// of the body cannot go where the caller's data reaches.
    pub(in crate::ownership) fn store_hidden(&mut self, stored: &Value, span: Span) {
        self.store_hidden_except(stored, span, None);
    }

    /// `store_hidden`, where the local `except` does not take what is stored (the borrow of a
    /// local that its own drop keeps, `drop_keeps_self`).
    pub(in crate::ownership) fn store_hidden_except(
        &mut self,
        stored: &Value,
        span: Span,
        except: Option<usize>,
    ) {
        if stored.loans.is_empty() || !self.facts.owned_sinks {
            return;
        }
        // A share of a block of a local owner (`Loan::share`) is no borrow of the local: the
        // environment takes what the block holds, and what the body stores into the block later
        // (`expand_shares`, `export_block`).
        let stored = &self.expand_shares(stored, ExportTarget::Hidden);
        let stored = &self.expand_views(stored);
        if stored.loans.is_empty() {
            return;
        }
        // A value that may share the environment is handed, somewhere in the module, to code
        // that runs it later: it was checked to hold no borrow there, and no check follows it.
        if self.facts.escapes
            && stored
                .loans
                .iter()
                .any(|loan| !is_static_root(self.loans[*loan].place.root))
        {
            self.defer(error(
                DiagnosticKind::TaskCaptureRetainsBorrow,
                "cannot store a borrow in the environment of a function value here: this program hands a function value that may share that environment to a tzroutine, a channel or other code that runs it later, which may use the borrow after the borrowed value is gone",
                span,
            ).with_help("store an owned value, or a function that captures a copy"));
        }
        let kept = Value {
            loans: stored.loans.clone(),
            through: stored.through.clone(),
            stored: stored.stored.clone(),
            ..Value::default()
        };
        if !self
            .hidden_log
            .iter()
            .any(|logged| kept.loans.is_subset(&logged.loans))
        {
            self.hidden_log.push(kept.clone());
            self.store_changes += 1;
        }
        // A parameter keeps only the caller's loans here: a loan of a local value of the body
        // that reaches the caller's values is the error below, which names what happened.
        let outside = {
            let loans = &self.loans;
            let external = &self.external;
            let mut outside = kept.clone();
            outside.loans.retain(|loan| {
                let root = loans[*loan].place.root;
                is_static_root(root) || external.contains(&root)
            });
            let held = &outside.loans;
            outside.through.retain(|loan| held.contains(loan));
            outside.stored.retain(|loan| held.contains(loan));
            outside
        };
        let ids: Vec<usize> = self.state.locals.keys().copied().collect();
        for id in ids {
            let local = self.state.locals[&id].0;
            if Some(id) == except || !self.shares_hidden(&local.ty) {
                continue;
            }
            if self.parameter_roots.contains_key(&(usize::MAX - id)) {
                // A34 (`loopplace`) / GD63 (A): for a reference parameter, loans absorbed from a
                // hidden sink live inside the target's cells (`through` and `stored`), never as
                // pointer targets of the reference itself.
                if matches!(local.ty, Type::Reference(..)) {
                    let mut marked = outside.clone();
                    marked.through.extend(outside.loans.iter().copied());
                    marked.stored.extend(outside.loans.iter().copied());
                    self.absorb_owner(id, &marked);
                } else {
                    self.absorb_owner(id, &outside);
                }
                self.store_exported(id, &outside, span, true);
            } else if !self.holds_no_owner(id) {
                // A local bound to a value that cannot share the environment (`let base =
                // seven`, a lambda that captured a `ref string`, handlers that `Array.map` made)
                // keeps nothing of it.
                // A34 (`loopplace`) / GD63 (A): a reference local (including an annotated lambda
                // parameter bound from a hidden parameter) cannot be repointed by a hidden sink
                // store; the absorbed loans live only in the target's cells (`through` and
                // `stored`).
                if matches!(local.ty, Type::Reference(..)) {
                    let mut marked = kept.clone();
                    marked.through.extend(kept.loans.iter().copied());
                    marked.stored.extend(kept.loans.iter().copied());
                    self.absorb_owner(id, &marked);
                } else {
                    self.absorb_owner(id, &kept);
                }
                self.store_exported(id, &kept, span, true);
            }
        }
        let parameters: Vec<Type> = self
            .parameter_roots
            .keys()
            .filter_map(|root| self.declarations.get(&(usize::MAX - *root)))
            .map(|local| local.ty.clone())
            .collect();
        if !parameters.into_iter().any(|ty| self.shares_hidden(&ty)) {
            return;
        }
        let mut pending: Vec<(usize, bool)> = kept
            .loans
            .iter()
            .map(|loan| (*loan, kept.through.contains(loan)))
            .collect();
        let mut seen = BTreeSet::new();
        while let Some((loan, through)) = pending.pop() {
            if !seen.insert(loan) {
                continue;
            }
            let source = self.loans[loan].place.root;
            if is_static_root(source) {
                continue;
            }
            if let Some(&from) = self.parameter_roots.get(&source) {
                let part = if through || self.loans[loan].share {
                    Part::Contents
                } else {
                    Part::Value
                };
                // A borrow of the target of a parameter through which the body may write, in an
                // environment that the caller's values may share, stays live for the rest of the
                // body, as one stored into the caller's data does (`store_external`).
                if part == Part::Value && self.writable_external(source) {
                    self.state.kept.insert(loan);
                    self.state.kept_elsewhere.insert(loan);
                }
                if part == Part::Contents {
                    let copied: Vec<usize> = self
                        .state
                        .kept
                        .iter()
                        .copied()
                        .filter(|k| self.loans[*k].place.root == source)
                        .collect();
                    if !copied.is_empty() {
                        self.state
                            .contents_elsewhere
                            .entry(source)
                            .or_default()
                            .extend(copied);
                    }
                }
                let shared = part == Part::Value && self.shared_borrow_of_exclusive(loan);
                if let Some(stores) = self.stores.as_mut() {
                    let entry = (from, part);
                    let changed = if stores.hidden.insert(entry) {
                        if shared {
                            stores.hidden_shared.insert(entry);
                        }
                        true
                    } else {
                        !shared && stores.hidden_shared.remove(&entry)
                    };
                    if changed {
                        self.store_changes += 1;
                    }
                }
            } else if !self.external.contains(&source) {
                self.defer(Self::local_borrow_stored(span));
                return;
            }
        }
    }

    /// A31: gives `value`, which a local of type `ty` is bound to (or which the body returns),
    /// what was stored in hidden environments since `mark` (`store_hidden`): the value may be a
    /// copy, made before the store, of a value that shares such an environment.
    pub(in crate::ownership) fn absorb_hidden(
        &mut self,
        mark: usize,
        value: &mut Value,
        ty: &Type,
        origin: Option<&TypedExpr>,
    ) {
        if mark >= self.hidden_log.len() || !self.shares_hidden(ty) {
            return;
        }
        // A value that cannot share the environment (`may_own`) is no copy made before the store.
        if origin.is_some_and(|origin| !self.may_own(origin)) {
            return;
        }
        for logged in &self.hidden_log[mark..] {
            value.absorb(logged);
        }
    }

    /// GD63 (C): the value read from the target of an external parameter `root`: its `via` loans
    /// marked `through`, plus any loans that this body wrote into `root` (`State::kept`) held
    /// directly (not `through`) so a later `deref p = ...` still conflicts with a live copy.
    pub(in crate::ownership) fn external_contents_value(
        &self,
        root: usize,
        via: BTreeSet<usize>,
    ) -> Value {
        let mut value = Value {
            loans: via.clone(),
            through: via,
            ..Value::default()
        };
        let kept: Vec<usize> = self
            .state
            .kept
            .iter()
            .copied()
            .filter(|&loan| self.loans[loan].place.root == root)
            .collect();
        value.hold(kept);
        value
    }

    /// A31: the value of the borrows inside the targets of the references `references`: what a
    /// local owner holds, the target loans of a parameter's slot with a named target region, and a
    /// parameter's own loan as what it reads through (`Value::through`) plus any `State::kept`
    /// loans of that parameter root (GD63).
    pub(in crate::ownership) fn contents_value(&self, references: &Value) -> Value {
        let mut value = Value::default();
        for &id in &references.loans {
            let place = &self.loans[id].place;
            if let Some((_, owner)) = self.state.locals.get(&place.root) {
                value.absorb(&Value {
                    loans: owner.loans.clone(),
                    through: owner.through.clone(),
                    stored: owner.stored.clone(),
                    ..Value::default()
                });
            } else if let Some(slot) = self
                .slots
                .get(&(place.root, place_slot(place)))
                .filter(|slot| !slot.target.is_empty())
            {
                value.hold(slot.target.iter().copied());
            } else {
                value.absorb(&self.external_contents_value(place.root, BTreeSet::from([id])));
            }
        }
        value
    }

    /// C23: whether `callee` is `Vec.__pop_mut` or its direct forwarding wrapper `Vec.pop_mut`
    /// (`fn pop_mut values = Vec.__pop_mut values`), which moves one owned element out without
    /// dropping anything or borrowing the vector's storage.
    pub(in crate::ownership) fn is_vec_pop_mut(&self, callee: &TypedExpr) -> bool {
        if self.builtin_called(callee) == Some(crate::check::Builtin::VecPopMut) {
            return true;
        }
        let Some(id) = direct_callee(callee) else {
            return false;
        };
        let function = &self.module.functions[id];
        function.parameters.len() == 1
            && matches!(
                &function.body.kind,
                E::Call(inner, args)
                    if args.len() == 1
                        && matches!(args[0].kind, E::Local(local) if local == function.parameters[0].id)
                        && self.builtin_called(inner) == Some(crate::check::Builtin::VecPopMut)
            )
    }

    /// C23: the loans of an owned value moved out of the target of `references` (e.g.
    /// `Vec.__pop_mut`, `HashMap.insert_mut`, `HashMap.remove_mut`). For a local owner this is its
    /// stored loans (releasing the exclusive borrow of the container itself); for an external
    /// reference parameter this walks to the parameter's root loan marked `through`, so later
    /// field borrows through that parameter do not conflict with the moved-out element.
    pub(in crate::ownership) fn pop_contents_value(&self, references: &Value) -> Value {
        let mut value = Value::default();
        for &id in &references.loans {
            let place = &self.loans[id].place;
            if is_static_root(place.root) {
                value.hold([id]);
            } else if let Some((_, owner)) = self.state.locals.get(&place.root) {
                value.absorb(&Value {
                    loans: owner.loans.clone(),
                    through: owner.through.clone(),
                    stored: owner.stored.clone(),
                    ..Value::default()
                });
            } else if let Some(slot) = self
                .slots
                .get(&(place.root, place_slot(place)))
                .filter(|slot| !slot.target.is_empty())
            {
                value.hold(slot.target.iter().copied());
            } else {
                let root = place.root;
                let mut root_loans = BTreeSet::new();
                let mut pending = vec![id];
                let mut seen = BTreeSet::new();
                while let Some(cur) = pending.pop() {
                    if !seen.insert(cur) {
                        continue;
                    }
                    let loan = &self.loans[cur];
                    if loan.place.root == root
                        && unmarked_fields(&loan.place).is_empty()
                        && !loan
                            .parents
                            .iter()
                            .any(|&parent| self.loans[parent].place.root == root)
                    {
                        root_loans.insert(cur);
                    } else {
                        pending.extend(loan.parents.iter().copied());
                    }
                }
                if root_loans.is_empty() {
                    root_loans.insert(id);
                }
                value.absorb(&self.external_contents_value(root, root_loans));
            }
        }
        value
    }

    pub(in crate::ownership) fn part_value(&self, value: &Value, part: Part) -> Value {
        match part {
            Part::Value => Value {
                loans: value.loans.clone(),
                through: value.through.clone(),
                stored: value.stored.clone(),
                ..Value::default()
            },
            Part::Contents => self.contents_value(value),
        }
    }

    /// A31: what a fact's `part` of `argument` stores. The contents of a borrowed temporary
    /// (`Arg::temporary`) are its value: its loans are what the temporary holds, which is what the
    /// reference that the parameter gets points at. The targets of those loans are kept as well,
    /// for a temporary that `apply_higher` approximates by a whole function value. The value of
    /// a borrowed operand that is a place is the borrow of the place (`Arg::reference`), which the
    /// operand's own value, what the place holds, does not show.
    pub(in crate::ownership) fn argument_part(&self, argument: &Arg<'_>, part: Part) -> Value {
        if part == Part::Contents
            && let Some(contents) = &argument.contents
        {
            return contents.clone();
        }
        let mut value = self.part_value(&argument.value, part);
        if argument.temporary && part == Part::Contents {
            value.absorb(&self.part_value(&argument.value, Part::Value));
        }
        if part == Part::Value
            && let Some(reference) = &argument.reference
        {
            value.hold(reference.iter().copied());
        }
        value
    }

    /// A31: what code that the check does not see may keep of `argument`: its value, and the
    /// borrow of a borrowed operand that is a place (`Arg::reference`) in a module where some
    /// function keeps a shared reference that it gets (`CallFacts::reference_sinks`). In any other
    /// module the code, which is a function of the module, keeps at most what the operand holds.
    pub(in crate::ownership) fn handed(&self, argument: &Arg<'_>) -> Value {
        if self.facts.reference_sinks {
            self.argument_part(argument, Part::Value)
        } else {
            self.part_value(&argument.value, Part::Value)
        }
    }

    /// A31: what the type `ty` of an argument says (`argument_types`): whether a store may reach
    /// through a value of it other than by running the code of a function value that it holds
    /// (`may_reach_store_beside_code`, for `Source::target`), and whether it may hold a function
    /// value that may own the cell that it writes, or reaches a cell (`argument_hides`).
    pub(in crate::ownership) fn argument_type(&mut self, ty: &Type) -> (bool, bool) {
        if let Some(known) = self.argument_types.get(ty) {
            return *known;
        }
        let types = self.module.types();
        let reach = may_reach_store(ty, &types);
        let target = reach && may_reach_store_beside_code(ty, &types);
        let facts: &CallFacts = self.facts;
        let dynamic = facts
            .owned_types
            .iter()
            .any(|owned| matches!(owned, Type::Dyn(_)));
        let plain = without_views(ty);
        let hides = reach
            && (types.reaches(&plain, |part| match part {
                Type::Function(..) => owned_suffix(part, usize::MAX, &facts.owned_types),
                Type::Dyn(_) => dynamic,
                _ => {
                    part.is_owned_function(&types)
                        || (facts.seq_state
                            && !facts.owned_types.is_empty()
                            && part.sequence_element(&types).is_some())
                }
            }) || self.reaches_cell(ty));
        self.argument_types.insert(ty.clone(), (target, hides));
        (target, hides)
    }

    /// A31: whether the value of `argument` may hold a function value of one of the types that
    /// may own the cell that they write (`CallFacts::owned_types`, or a type whose function after
    /// some arguments is one), a dyn value when a dyn type is one of them, or an `Owned.Function`,
    /// or reaches a cell. Unseen code that gets the argument reaches an environment that the check
    /// cannot name only through such a value: a closure that captured a `ref string` and a
    /// function of a type that no owner has are neither.
    pub(in crate::ownership) fn argument_hides(&mut self, argument: &Arg<'_>) -> bool {
        match argument.expression {
            Some(expression) => self.argument_type(&expression.ty).1 && self.may_own(expression),
            None => argument.hides,
        }
    }

    /// A31: whether a store may reach through the value of `argument` other than by running the
    /// code of a function value that it holds (`may_reach_store_beside_code`).
    pub(in crate::ownership) fn argument_target(&mut self, argument: &Arg<'_>) -> bool {
        match argument.expression {
            Some(expression) => self.argument_type(&expression.ty).0,
            None => argument.target,
        }
    }

    /// A31: whether a call of `callee` with `arguments` arguments may run a function value that
    /// owns the cell that it writes, or reach one through its environment: its type, or the type
    /// of the function that it gives after some of the arguments, is one of
    /// `CallFacts::owned_types`. A value that is not of a function type (an `Owned.Function`) may.
    /// A value without an expression (an argument that a callee's facts pass on) may when the
    /// callee saw that its type may (`Arg::hides`).
    pub(in crate::ownership) fn may_own_sink(
        &mut self,
        callee: &Arg<'_>,
        arguments: usize,
    ) -> bool {
        let Some(expression) = callee.expression else {
            return callee.hides;
        };
        // A value that cannot share a hidden environment (`may_own`) runs code that reaches none.
        if !self.may_own(expression) {
            return false;
        }
        let mut ty = &expression.ty;
        while let Type::Reference(target, _) = ty {
            ty = target;
        }
        if !matches!(ty, Type::Function(..)) {
            return self.sequence_steps(ty, &self.facts.owned_types);
        }
        owned_suffix(ty, arguments, &self.facts.owned_types)
    }

    /// A31: whether `Seq.next` on a value of type `ty` may run a step function of one of the
    /// types `set` (`CallFacts::owned_types` or `CallFacts::sink_types`): the step functions of a
    /// sequence are of the function types that its type reaches. Any other value that is not a
    /// function value (an `Owned.Function`) may run anything.
    pub(in crate::ownership) fn sequence_steps(&self, ty: &Type, set: &BTreeSet<Type>) -> bool {
        let types = self.module.types();
        if ty.sequence_element(&types).is_none() {
            return true;
        }
        // PR71 Phase 4: `Seq.__state` type-erases its `env` and `state` inside the box, so `Seq`'s
        // visible `step` type does not list callback types stored inside it.
        if self.facts.seq_state && !set.is_empty() {
            return true;
        }
        types.reaches(ty, |part| match part {
            Type::Function(..) => owned_suffix(part, usize::MAX, set),
            Type::Dyn(_) => true,
            _ => part.is_owned_function(&types),
        })
    }

    /// A31: whether a call of `callee` with `arguments` arguments may run code that stores into
    /// what the function value's environment reaches: in a module where some function value does
    /// (`CallFacts::sinks`), when its type, or the type of the function that it gives after some of
    /// the arguments, is one of `CallFacts::sink_types`. A value that is not of a function type
    /// (an `Owned.Function`), or whose expression is not known here, may.
    pub(in crate::ownership) fn may_be_sink(&self, callee: &Arg<'_>, arguments: usize) -> bool {
        if !self.facts.sinks {
            return false;
        }
        let Some(expression) = callee.expression else {
            return true;
        };
        let mut ty = &expression.ty;
        while let Type::Reference(target, _) = ty {
            ty = target;
        }
        if !matches!(ty, Type::Function(..)) {
            return self.sequence_steps(ty, &self.facts.sink_types);
        }
        owned_suffix(ty, arguments, &self.facts.sink_types)
    }

    /// A31: where the loans of `value` come from, for a fact of a call of a function-valued
    /// parameter: the parameters (or the contents of their targets) and the local values, and
    /// the parameters whose `Part::Value` loans there are all shared borrows of what an exclusive
    /// reference parameter points at (`Source::shared`).
    pub(in crate::ownership) fn source_of(&self, value: &Value) -> Source {
        let mut source = Source::default();
        let mut exclusive = BTreeSet::new();
        // The parameters with a loan that borrows its whole target, or not as a shared borrow.
        let mut whole = BTreeSet::new();
        // The same, with a place that steps into elements counted as a part (`element_paths`).
        let mut elements = BTreeSet::new();
        // Whether each loan is a whole target of a parameter or a part of one at `paths`, which a
        // caller's value for it replaces place for place (`Source::pointing`); for each parameter,
        // whether all its loans are its whole target.
        let mut precise = !value.loans.is_empty()
            && !value
                .loans
                .iter()
                .any(|loan| self.views.contains(&self.loans[*loan].place.root));
        let mut targets: BTreeMap<usize, bool> = BTreeMap::new();
        // The parameters whose `paths` and whose `element_paths` stand for a larger part than a
        // loan's place (`Source::coarse`).
        let (mut coarse_paths, mut coarse_elements) = (BTreeSet::new(), BTreeSet::new());
        let value = &self.expand_views(value);
        for &loan in &value.loans {
            let root = self.loans[loan].place.root;
            if is_static_root(root) {
                precise = false;
                continue;
            }
            match self.parameter_roots.get(&root) {
                Some(&index) => {
                    let part = if value.through.contains(&loan) || self.loans[loan].share {
                        Part::Contents
                    } else {
                        Part::Value
                    };
                    source.parameters.insert((index, part));
                    if part == Part::Contents {
                        precise = false;
                    } else {
                        *targets.entry(index).or_insert(true) &=
                            self.loans[loan].place.fields.is_empty();
                    }
                    if part == Part::Value {
                        if self.shared_borrow_of_exclusive(loan) {
                            source.shared.insert(index);
                        } else {
                            exclusive.insert(index);
                        }
                        // Only fields: an element or a payload is one place for every element or
                        // case, so its borrow stays one of the whole target (the element of
                        // `ref values[index]` that `Array.iterir` passes on). A place that also
                        // steps into elements is one of `element_paths`. A copy whose place holds
                        // the borrowed part (a coarse path of a callee that this body passes its
                        // parameter on to, `holding_path`) gives that place as a coarse path.
                        let holding = self.holding_path(loan);
                        let held = holding.is_some();
                        match holding.or_else(|| self.self_path(loan)) {
                            Some(path)
                                if !path.is_empty()
                                    && !self.loans[loan].mutable
                                    && path.iter().all(|step| *step != PAYLOAD) =>
                            {
                                if path.contains(&ELEMENT) {
                                    whole.insert(index);
                                } else if add_place_path(
                                    source.paths.entry(index).or_default(),
                                    path.clone(),
                                ) || held
                                {
                                    coarse_paths.insert(index);
                                }
                                if add_place_path(
                                    source.element_paths.entry(index).or_default(),
                                    path,
                                ) || held
                                {
                                    coarse_elements.insert(index);
                                }
                            }
                            _ => {
                                whole.insert(index);
                                elements.insert(index);
                            }
                        }
                    }
                }
                None => {
                    source.local = true;
                    precise = false;
                }
            }
        }
        source.shared.retain(|index| !exclusive.contains(index));
        source
            .paths
            .retain(|index, paths| !whole.contains(index) && !paths.contains(&Vec::new()));
        let paths = &source.paths;
        source.element_paths.retain(|index, element_paths| {
            whole.contains(index)
                && !elements.contains(index)
                && !paths.contains_key(index)
                && !element_paths.contains(&Vec::new())
        });
        source.coarse = source
            .paths
            .keys()
            .filter(|index| coarse_paths.contains(*index))
            .chain(
                source
                    .element_paths
                    .keys()
                    .filter(|index| coarse_elements.contains(*index)),
            )
            .copied()
            .collect();
        source.pointing = precise
            && targets.iter().all(|(index, target)| {
                *target
                    || ((source.paths.contains_key(index)
                        || source.element_paths.contains_key(index))
                        && !source.coarse.contains(index))
            });
        source
    }

    /// A31: whether the `Part::Value` loan `loan` of a parameter is a shared borrow of what an
    /// exclusive reference parameter points at (`ref r.name` with `r: ref mut Rec`), never the
    /// exclusive reference itself (`StoreFacts::shared_only`).
    pub(in crate::ownership) fn shared_borrow_of_exclusive(&self, loan: usize) -> bool {
        !self.loans[loan].mutable
            && self
                .declarations
                .get(&(usize::MAX - self.loans[loan].place.root))
                .is_some_and(|local| {
                    matches!(local.ty, Type::Reference(_, true))
                        || local.ty.holds_exclusive_record(&self.module.types())
                })
    }

    /// A31: `value` with each exclusive loan in place of a shared loan of the same place
    /// (`StoreFacts::shared_only`): what a callee kept of a fresh exclusive borrow that it got,
    /// which ends with the call, when it stored only shared borrows of what the borrow points at.
    /// The copy has no parents: it is a borrow of the place itself, kept where the callee stored
    /// it, not one reached through the reference that the caller passed. A reborrow through a
    /// `ref mut` variable (`let r = ref mut p0; target r`) or the left side of a pipeline has the
    /// variable's borrow of the whole value as a parent, which would keep the whole value borrowed
    /// for as long as the copy lives; a later access through the variable that reaches the copied
    /// place conflicts with the copy itself. The copy of a loan is made once (`shared_copies`), so
    /// that applying the facts again adds nothing new.
    pub(in crate::ownership) fn shared_copy(&mut self, value: &Value) -> Value {
        let mut copied = Value {
            closed_result: value.closed_result,
            ..Value::default()
        };
        for &loan in &value.loans {
            let held = if self.loans[loan].mutable {
                match self.shared_copies.get(&loan) {
                    Some(copy) => *copy,
                    None => {
                        let original = &self.loans[loan];
                        let copy = Loan {
                            place: original.place.clone(),
                            mutable: false,
                            parents: BTreeSet::new(),
                            view: None,
                            span: original.span,
                            share: false,
                        };
                        let exact = self.exact_loan(loan);
                        self.loans.push(copy);
                        let id = self.loans.len() - 1;
                        self.shared_copies.insert(loan, id);
                        // The same place, as exact as the original's (`exact_loans`), and holding
                        // the borrowed part when the original's does (`holding_loans`).
                        if exact {
                            self.exact_loans.insert(id);
                        }
                        if self.holding_loans.contains(&loan) {
                            self.holding_loans.insert(id);
                        }
                        id
                    }
                }
            } else {
                loan
            };
            copied.loans.insert(held);
            if value.through.contains(&loan) {
                copied.through.insert(held);
            }
            if value.stored.contains(&loan) {
                copied.stored.insert(held);
            }
        }
        copied
    }

    /// A31: the value of a reference argument split by the places that it may point at, for the
    /// store of a borrow of a part of what the reference points at in that same value (a self
    /// entry of the store facts, or a function value that keeps one as a function of the module
    /// does). The reference points at one of the places that the loans that the value holds itself
    /// borrow (`if c then ref a else ref b`, an element of `[ref a, ref b]`, the result of a
    /// function that returns one of its reference arguments), or at a part of what one of those
    /// places reaches: the callee keeps a borrow of a part of that place in that place, which
    /// `apply_store` extends to what the place reaches, and not in the other places. So each piece
    /// holds one of those loans with every loan that the value holds as contents
    /// (`Value::through`), and is both what is stored and where. `None` (one piece, the whole
    /// value stored where all of it reaches) when the value holds at most one loan itself, or the
    /// argument is a borrowed operand whose borrow `argument_part` adds (`Arg::reference`).
    pub(in crate::ownership) fn referent_pieces(
        argument: &Arg<'_>,
        value: &Value,
    ) -> Option<Vec<Value>> {
        if argument.reference.is_some() {
            return None;
        }
        let own: Vec<usize> = value
            .loans
            .iter()
            .copied()
            .filter(|loan| !value.through.contains(loan))
            .collect();
        if own.len() < 2 {
            return None;
        }
        Some(
            own.into_iter()
                .map(|loan| {
                    let mut piece = Value {
                        closed_result: value.closed_result,
                        ..Value::default()
                    };
                    piece.loans.insert(loan);
                    for &held in &value.through {
                        piece.loans.insert(held);
                        piece.through.insert(held);
                        if value.stored.contains(&held) {
                            piece.stored.insert(held);
                        }
                    }
                    piece
                })
                .collect(),
        )
    }

    /// A31: whether the borrow `loan` of a part of what a reference parameter points at, stored
    /// in that same value, is one that the drop order of the value's parts keeps valid
    /// (`StoreFacts::ordered`): the borrowed part is dropped after every part of the value whose
    /// drop may read borrows (`self_borrow_dropped_first`). A place behind a region slot of a
    /// record parameter names no field of the value, and counts as none. The copy of a borrow
    /// that a callee kept in the same target and proved so (`ordered_loans`, `ordered_copy`)
    /// needs only the levels above the place that it borrows, so that a function that passes
    /// its parameter on (`fn target p = inner p`) passes on what `inner` proved.
    pub(in crate::ownership) fn ordered_self_borrow(&mut self, loan: usize) -> bool {
        let place = self.loans[loan].place.clone();
        if place
            .fields
            .first()
            .is_some_and(|field| is_region_field(*field))
        {
            return false;
        }
        let Some(Type::Reference(target, _)) = self
            .declarations
            .get(&(usize::MAX - place.root))
            .map(|local| local.ty.clone())
        else {
            return false;
        };
        // The copy of what a callee proved inside the borrowed place needs only the levels above.
        let proven = self.ordered_loans.contains(&loan);
        !self.self_borrow_dropped_first(&target, &place.fields, proven)
    }

    /// A31: whether the places of a borrow of `expression` (`place`) are the parts that it
    /// borrows (`exact_loans`): a chain of fields and elements (`p.s`, `arr[i].s`) of a local
    /// value, or of what a reference local points at (`b.s` for a parameter `b: ref Pair`) when
    /// the local points at the places of its loans (`pointing`), each loan is exact itself
    /// (`exact_loan`) and borrows a value of the reference's target type. Any other dereference
    /// (of a field, an element or the result of a call: `w.p.s`, `(geth q).n`) gives the places of
    /// the loans that the dereferenced value holds, to which the borrow adds fields of another
    /// value. So does a local bound to the result of a call (`let q = child b; ref q.s`): the
    /// result holds `b`'s loan, whose place is `b`'s target, while it points at a value that
    /// `b`'s target reaches (`Rc.get (ref n.kids[0])`), which may even be of the same type.
    pub(in crate::ownership) fn exact_place(&self, expression: &TypedExpr) -> bool {
        match &expression.kind {
            E::Local(id) => !self.state.aliases.contains_key(id),
            E::Field(value, _) | E::UnionPayload { value, .. } | E::ListTail(value, _) => {
                self.exact_place(value)
            }
            E::Index(value, _)
                if matches!(
                    value.ty,
                    Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
                ) =>
            {
                self.exact_place(value)
            }
            // What a reference that points at its loans' places points at (`points_at`): a
            // reborrow, `ref (deref (ref p))`, which a pipeline makes of its left side, or `ref
            // (deref (if c then ref a else ref b))`, which a call makes of a reference argument.
            E::Dereference(reference) if !matches!(reference.kind, E::Local(_)) => {
                self.points_at(reference)
            }
            E::Dereference(reference) => {
                let E::Local(id) = &reference.kind else {
                    return false;
                };
                let Type::Reference(target, _) = &reference.ty else {
                    return false;
                };
                if self.state.aliases.contains_key(id) {
                    return false;
                }
                let target = without_views(target);
                self.pointing_local(*id)
                    && self.state.locals.get(id).is_some_and(|(_, value)| {
                        value.loans.iter().all(|loan| {
                            self.exact_loan(*loan)
                                && self.place_type(&self.loans[*loan].place).as_ref()
                                    == Some(&target)
                        })
                    })
            }
            _ => false,
        }
    }

    /// A31: records the immutable `local`, bound to `bound` whose value is `value`, as a local that
    /// points at its loans' places (`pointing`) when `bound` does (`points_at`).
    pub(in crate::ownership) fn note_pointing(
        &mut self,
        local: &Local,
        bound: &TypedExpr,
        value: &Value,
    ) {
        if local.mutable || !self.points_at(bound) {
            return;
        }
        let own = value
            .loans
            .iter()
            .copied()
            .filter(|loan| !value.through.contains(loan));
        self.pointing.entry(local.id).or_default().extend(own);
    }

    /// A31: records what the capture `capture` of a lambda, a local, held where the lambda was
    /// made (`value`), when the local pointed at its loans' places there (`pointing_local`), for
    /// `bound_value`; or that it did not, at some making of the lambda (`inexact_captures`).
    pub(in crate::ownership) fn note_capture(
        &mut self,
        capture: &TypedExpr,
        pointing: bool,
        value: &Value,
    ) {
        let key = std::ptr::from_ref(capture) as usize;
        if !pointing {
            self.inexact_captures.insert(key);
            return;
        }
        let own = value
            .loans
            .iter()
            .copied()
            .filter(|loan| !value.through.contains(loan));
        self.captured_loans.entry(key).or_default().extend(own);
    }

    /// A31: whether the local `id` holds a reference that points at the place of one of its
    /// loans (`pointing`): it does when it was bound, and holds no other loan now.
    pub(in crate::ownership) fn pointing_local(&self, id: usize) -> bool {
        !self.state.aliases.contains_key(&id) && self.holds_pointing(id, id)
    }

    /// A31: whether the local `holder` holds only loans that the local `bound`, which points at
    /// its loans' places, held when it was bound (`pointing`).
    pub(in crate::ownership) fn holds_pointing(&self, bound: usize, holder: usize) -> bool {
        let (Some(bound), Some((_, value))) =
            (self.pointing.get(&bound), self.state.locals.get(&holder))
        else {
            return false;
        };
        !value.loans.is_empty()
            && value
                .loans
                .iter()
                .all(|loan| !value.through.contains(loan) && bound.contains(loan))
    }

    /// GD63 (D): whether `argument` directly points at the owner of an `Rc`/`Arc` block for
    /// `note_block_share` / `direct_share_returns`. Call lowering turns `r` into `ref (deref r)`,
    /// which `exact_place` compares against the unwrapped type, so unwrap that form before calling
    /// `points_at`.
    pub(in crate::ownership) fn points_at_share_source(&self, argument: &TypedExpr) -> bool {
        let mut expr = argument;
        while let E::Cast(inner) | E::BorrowOperand(inner) = &expr.kind {
            expr = inner;
        }
        if let E::Borrow(inner, false) = &expr.kind
            && let E::Dereference(target) = &inner.kind
        {
            expr = target;
        }
        self.points_at(expr)
    }

    /// A31: whether the value of `expression` is a reference that points at the place of one of
    /// the loans that it holds itself, not at a part of what that place reaches: a borrow of an
    /// exact place (`exact_place`), a local that points so (`pointing_local`), a choice of them,
    /// and `Rc.get` or `Arc.get` of one (the block is the place of the owner's loan, as
    /// `place_type` reads it). The result of any other call holds the loans of its arguments
    /// while it may point at what they reach (`Rc.get (ref n.kids[0])` returned by a function).
    pub(in crate::ownership) fn points_at(&self, expression: &TypedExpr) -> bool {
        match &expression.kind {
            E::Borrow(place, _) => {
                self.rvalue_temps
                    .contains_key(&(std::ptr::from_ref(expression) as usize))
                    || self.exact_place(place)
            }
            // The subject of a `match` of such a local is that local (`alias_source`).
            E::Local(id) if self.state.aliases.contains_key(id) => {
                match self.state.aliases[id].as_slice() {
                    [(place, _)] if place.fields.is_empty() => self.holds_pointing(place.root, *id),
                    _ => false,
                }
            }
            E::Local(id) => self.pointing_local(*id),
            E::If {
                then_branch,
                else_branch,
                ..
            } => self.points_at(then_branch) && self.points_at(else_branch),
            E::Match(m) => !m.arms.is_empty() && m.arms.iter().all(|arm| self.points_at(&arm.body)),
            E::Block { bindings, result } if bindings.is_empty() => self.points_at(result),
            E::Call(callee, arguments)
                if arguments.len() == 1
                    && matches!(
                        self.builtin_called(callee),
                        Some(crate::check::Builtin::RcGet | crate::check::Builtin::ArcGet)
                    ) =>
            {
                self.points_at(&arguments[0])
            }
            // A complete call of a function that returns one of its reference parameters
            // (`pick k x y = if k > 0 then x else y`), with arguments that point so there: the
            // result holds their loans (`parameter_retention`).
            E::Call(callee, arguments) => direct_callee(callee).is_some_and(|id| {
                arguments.len() == self.module.functions[id].parameters.len()
                    && returned_parameters(self.module, id).is_some_and(|returned| {
                        returned
                            .iter()
                            .all(|index| self.points_at(&arguments[*index]))
                    })
            }),
            _ => false,
        }
    }

    /// A31: whether the value of `argument` points at the place of one of its own loans
    /// (`points_at`): the value of its expression, or what a callee's facts or a partial
    /// application say of a value without one (`Arg::pointing`). A borrowed operand points at
    /// its place when that place is exact (its borrow is `Arg::reference`; what the place holds,
    /// which the value adds, is stored as well, as before); a borrowed temporary is none.
    pub(in crate::ownership) fn argument_points(&self, argument: &Arg<'_>) -> bool {
        if let Some(E::BorrowOperand(inner)) = argument.expression.map(|e| &e.kind)
            && !argument.environment
            && !argument.approximate
        {
            return argument.reference.is_some() && self.exact_place(inner);
        }
        if argument.reference.is_some() || argument.temporary {
            return false;
        }
        match argument.expression {
            Some(expression) if !argument.environment && !argument.approximate => {
                self.points_at(expression)
            }
            _ => argument.pointing,
        }
    }

    /// A31: the value of `expression`, an argument that a partial application bound, a capture of
    /// a lambda (or an argument that the right side of a pipeline applies), out of `whole`, the
    /// value of the function value: the loans of `whole` that the borrow of an exact place made
    /// (`borrow_loans`), that a captured local held where it pointed at their places when the
    /// lambda was made (`captured_loans`), or that a local that points at its loans' places holds
    /// (`pointing_local`). They are the reference that the parameter gets, which points at the
    /// place of one of them. `None` for any other value, when `whole` holds none of them, or when
    /// some evaluation of the borrow or the capture was not one of those
    /// (`inexact_borrows`, `inexact_captures`): its loans, which `whole` may hold, point at a
    /// part of what their places reach.
    ///
    /// What the function value holds was made where the borrow or the capture was evaluated,
    /// which may be before the local or the reference that it reads stops being live (`let g =
    /// cross a; g b`, whose `a` holds nothing once `cross a` has read it), so the evaluation
    /// records whether it was exact, rather than the state where the function value runs.
    pub(in crate::ownership) fn bound_value(
        &self,
        expression: &TypedExpr,
        whole: &Value,
    ) -> Option<Value> {
        let key = std::ptr::from_ref(expression) as usize;
        let own: &BTreeSet<usize> = match &expression.kind {
            E::Borrow(..) => {
                if self.inexact_borrows.contains(&key) {
                    return None;
                }
                self.borrow_loans.get(&key)?
            }
            E::Local(_) if self.inexact_captures.contains(&key) => return None,
            E::Local(_) if self.captured_loans.contains_key(&key) => &self.captured_loans[&key],
            E::Local(id) if self.pointing_local(*id) => &self.state.locals.get(id)?.1.loans,
            _ => return None,
        };
        let loans: BTreeSet<usize> = whole
            .loans
            .iter()
            .copied()
            .filter(|loan| {
                own.contains(loan) && !whole.through.contains(loan) && self.exact_loan(*loan)
            })
            .collect();
        (!loans.is_empty()).then(|| Value {
            loans,
            closed_result: whole.closed_result,
            ..Value::default()
        })
    }

    /// A31: whether the place of `loan` is the part that it borrows: the whole root, or a part
    /// that an exact borrow named (`exact_loans`). A view's loan and a share are none.
    pub(in crate::ownership) fn exact_loan(&self, loan: usize) -> bool {
        let loan_ref = &self.loans[loan];
        loan_ref.view.is_none()
            && !loan_ref.share
            && (loan_ref.place.fields.is_empty() || self.exact_loans.contains(&loan))
    }

    /// A31: `value` with each loan of a `target` (`place_type`) whose place is the part that it
    /// borrows (`exact_loan`) replaced by shared borrows of the parts at `paths` of that place
    /// (`StoreFacts::kept_paths`): what a callee stored of the target of its reference parameter
    /// where another parameter reaches. Only a value that `points` at the place of one of its
    /// loans (`argument_points`) is so replaced: the result of a call holds its argument's loan
    /// while it may point at a value that the loan's place reaches (`Rc.get (ref n.kids[0])`
    /// returned by a function), whose parts are not those of the place. With `exclusive`, the
    /// value is a fresh exclusive borrow, which ends with the call, of which the callee stored
    /// only shared borrows (`StoreFacts::shared_only`): any other loan becomes a shared copy
    /// (`shared_copy`); without it, exclusive loans stay as they are. Unlike `path_copy`'s, a copy
    /// keeps the original's parents, as the original that the caller stored before did, so it
    /// keeps live what the borrowed value holds; it is exact. Any other loan (one held as
    /// contents, a view, a share, a loan of a larger value) is kept whole. One copy per loan and
    /// path, so that the check of a loop settles.
    pub(in crate::ownership) fn kept_copy(
        &mut self,
        value: &Value,
        paths: &BTreeSet<Vec<usize>>,
        target: Option<&Type>,
        exclusive: bool,
        points: bool,
    ) -> Value {
        let mut copied = Value {
            closed_result: value.closed_result,
            ..Value::default()
        };
        for &loan in &value.loans {
            let through = value.through.contains(&loan);
            let stored = value.stored.contains(&loan);
            let plain = points
                && !through
                && (exclusive || !self.loans[loan].mutable)
                && self.exact_loan(loan)
                && target.is_some_and(|target| {
                    self.place_type(&self.loans[loan].place).as_ref() == Some(target)
                });
            // The loan itself, or its shared copy for a fresh exclusive borrow.
            let whole = |checker: &mut Self| {
                if exclusive && checker.loans[loan].mutable {
                    let single = Value {
                        loans: BTreeSet::from([loan]),
                        ..Value::default()
                    };
                    let shared = checker.shared_copy(&single);
                    *shared.loans.first().expect("one loan in, one out")
                } else {
                    loan
                }
            };
            if !plain || paths.is_empty() {
                let held = whole(self);
                copied.loans.insert(held);
                if through {
                    copied.through.insert(held);
                }
                if stored {
                    copied.stored.insert(held);
                }
                continue;
            }
            for path in paths {
                if path.is_empty() {
                    let held = whole(self);
                    copied.loans.insert(held);
                    continue;
                }
                let held = if let Some(copy) = self.kept_copies.get(&(loan, path.clone())) {
                    *copy
                } else {
                    let types = self.module.types();
                    let original = &self.loans[loan];
                    // A step that starts at a value whose type implements Drop, as `place` marks it.
                    let mut through_drop = original.place.through_drop;
                    let mut non_record_step = original.place.non_record_step;
                    let mut element_step = original.place.element_step;
                    let mut current = target.cloned();
                    for &field in path {
                        let Some(ty) = current.take() else {
                            non_record_step = true;
                            element_step = true;
                            break;
                        };
                        through_drop |= ty.has_user_drop(&types);
                        non_record_step |= !matches!(ty, Type::Record(..));
                        element_step |= !matches!(ty, Type::Record(..) | Type::Tuple(..));
                        current = match ty {
                            Type::Record(id, arguments)
                                if field < types.records[id].fields.len() =>
                            {
                                Some(types.record_field(id, &arguments, field))
                            }
                            Type::Tuple(elements) if field < elements.len() => {
                                Some(elements[field].clone())
                            }
                            _ => None,
                        };
                    }
                    let mut fields = original.place.fields.clone();
                    fields.extend_from_slice(path);
                    let orig_root = original.place.root;
                    let orig_fields = original.place.fields.clone();
                    let orig_span = original.span;
                    let orig_parents: Vec<usize> = original.parents.iter().copied().collect();
                    let mut narrowed_parents = BTreeSet::new();
                    for parent in orig_parents {
                        narrowed_parents.insert(self.narrow_outer_parent(
                            parent,
                            orig_root,
                            &orig_fields,
                            &fields,
                            through_drop,
                            non_record_step,
                            element_step,
                        ));
                    }
                    let copy = Loan {
                        place: Place {
                            root: orig_root,
                            fields,
                            through_drop,
                            non_record_step,
                            element_step,
                        },
                        mutable: false,
                        parents: narrowed_parents,
                        view: None,
                        span: orig_span,
                        share: false,
                    };
                    self.loans.push(copy);
                    let id = self.loans.len() - 1;
                    self.kept_copies.insert((loan, path.clone()), id);
                    self.exact_loans.insert(id);
                    id
                };
                copied.loans.insert(held);
            }
        }
        copied
    }

    /// A34 (`refsrc`): when `kept_copy` narrows a borrow of `orig_fields` to `target_fields`
    /// (`orig_fields + path`), any parent that is an outer reborrow of a prefix of the same root
    /// (added by reborrowing a reference local such as `let q1 = ref p1`) is narrowed to
    /// `target_fields` as well so unrelated sibling fields stay movable. Parents pointing at
    /// other values (borrows held inside the borrowed value) are preserved unchanged.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::ownership) fn narrow_outer_parent(
        &mut self,
        parent: usize,
        orig_root: usize,
        orig_fields: &[usize],
        target_fields: &[usize],
        through_drop: bool,
        non_record_step: bool,
        element_step: bool,
    ) -> usize {
        let p = &self.loans[parent];
        let is_outer_same = !p.mutable
            && !p.share
            && p.view.is_none()
            && p.place.root == orig_root
            && p.place.fields.len() <= orig_fields.len()
            && orig_fields.starts_with(&p.place.fields);
        if !is_outer_same {
            return parent;
        }
        let suffix: Vec<usize> = target_fields[p.place.fields.len()..].to_vec();
        if let Some(&cached) = self.kept_copies.get(&(parent, suffix.clone())) {
            return cached;
        }
        let p_fields = p.place.fields.clone();
        let p_span = p.span;
        let p_through_drop = p.place.through_drop || through_drop;
        let p_non_record_step = p.place.non_record_step || non_record_step;
        let p_element_step = p.place.element_step || element_step;
        let grand_parents: Vec<usize> = p.parents.iter().copied().collect();
        let mut narrowed = BTreeSet::new();
        for gp in grand_parents {
            narrowed.insert(self.narrow_outer_parent(
                gp,
                orig_root,
                &p_fields,
                target_fields,
                p_through_drop,
                p_non_record_step,
                p_element_step,
            ));
        }
        let copy = Loan {
            place: Place {
                root: orig_root,
                fields: target_fields.to_vec(),
                through_drop: p_through_drop,
                non_record_step: p_non_record_step,
                element_step: p_element_step,
            },
            mutable: false,
            parents: narrowed,
            view: None,
            span: p_span,
            share: false,
        };
        self.loans.push(copy);
        let id = self.loans.len() - 1;
        self.kept_copies.insert((parent, suffix), id);
        self.exact_loans.insert(id);
        id
    }

    /// A31: the place, as fields from what a reference parameter points at, of the borrow `loan`
    /// of a part of that target, kept in it (`StoreFacts::self_paths`): `None` for a parameter
    /// that is no reference; the whole target (`[]`) for a view (`ref mut [Pair..]`, whose caller
    /// may pass a part of an array), a reference to a reference, a borrow through a view, or a
    /// place that is not the part that the loan borrows (`exact_loan`: `let q = child b; ref q.s`
    /// borrows a part of a value that `b`'s target reaches, not `b.s`); the fields up to a region
    /// slot.
    pub(in crate::ownership) fn self_path(&self, loan: usize) -> Option<Vec<usize>> {
        let place = &self.loans[loan].place;
        let Some(Type::Reference(target, _)) = self
            .declarations
            .get(&(usize::MAX - place.root))
            .map(|local| &local.ty)
        else {
            return None;
        };
        if matches!(**target, Type::ArrayView(_) | Type::Reference(..))
            || self.loans[loan].view.is_some()
            || !self.exact_loan(loan)
        {
            return Some(Vec::new());
        }
        Some(
            place
                .fields
                .iter()
                .copied()
                .take_while(|field| !is_region_field(*field))
                .collect(),
        )
    }

    /// A31: the place, as fields from what a reference parameter points at, of the copy `loan`
    /// whose place holds the part that it borrows (`holding_loans`): `self_path` takes it for the
    /// whole target, as it is not exact, but its place names a part of the parameter's target
    /// that holds the borrowed part, which `source_of` records as a coarse path (`Source::coarse`).
    /// `None` for any other loan, and where `self_path` gives the whole target for another reason
    /// (a view, a reference to a reference).
    pub(in crate::ownership) fn holding_path(&self, loan: usize) -> Option<Vec<usize>> {
        let loan_ref = &self.loans[loan];
        if !self.holding_loans.contains(&loan) || loan_ref.view.is_some() || loan_ref.share {
            return None;
        }
        let Some(Type::Reference(target, _)) = self
            .declarations
            .get(&(usize::MAX - loan_ref.place.root))
            .map(|local| &local.ty)
        else {
            return None;
        };
        if matches!(**target, Type::ArrayView(_) | Type::Reference(..)) {
            return None;
        }
        Some(
            loan_ref
                .place
                .fields
                .iter()
                .copied()
                .take_while(|field| !is_region_field(*field))
                .collect(),
        )
    }

    /// A31: the type of the value at `place`: its root's (what a reference parameter points at,
    /// for an external root), then each field, element or block of an `Rc` or `Arc` (which a
    /// field of the place names directly) on the way; `None` when a step names no type (a payload
    /// or a region slot) or the root has no declaration.
    pub(in crate::ownership) fn place_type(&self, place: &Place) -> Option<Type> {
        let types = self.module.types();
        let mut current = if self.external.contains(&place.root) {
            match &self.declarations.get(&(usize::MAX - place.root))?.ty {
                Type::Reference(target, _) => (**target).clone(),
                ty => ty.clone(),
            }
        } else {
            self.declarations.get(&place.root)?.ty.clone()
        };
        let unwrap = |mut ty: Type| {
            while let Type::Shared(
                inner,
                crate::check::SharedKind::Rc | crate::check::SharedKind::Arc,
            ) = ty
            {
                ty = *inner;
            }
            ty
        };
        for &field in &place.fields {
            current = match unwrap(current) {
                Type::Record(id, arguments) if field < types.records[id].fields.len() => {
                    types.record_field(id, &arguments, field)
                }
                Type::Tuple(elements) if field < elements.len() => elements[field].clone(),
                Type::Array(inner)
                | Type::ArrayView(inner)
                | Type::List(inner)
                | Type::Vec(inner)
                | Type::FixedArray(inner, _)
                    if field == ELEMENT =>
                {
                    *inner
                }
                _ => return None,
            };
        }
        Some(without_views(&unwrap(current)))
    }

    /// A31: `value` with each loan replaced by shared borrows of the parts at `paths` of the place
    /// that it borrows (`StoreFacts::self_paths`): what a callee kept of its reference argument,
    /// which points at a `target`, in the argument's value. A path `[]` is the place itself (a
    /// shared copy, `shared_copy`). A loan is extended only when its place is a `target`
    /// (`place_type`), so that it is the value that the callee's parameter pointed at: a loan of
    /// a larger value (the array whose element a callee passed on to the function value), one
    /// held as contents, one through a view and a share are kept whole. A copy has no parents, as
    /// one of `shared_copy` has none. A copy is exact (`exact_loans`) when the value `points` at
    /// the place of one of its loans (`argument_points`) and the loan is exact: the result of a
    /// call holds its argument's loan while it may point at a value that the loan's place reaches,
    /// whose part the copy does not name. With `coarse`, a path stands for a part that holds the
    /// borrowed place (`Source::coarse`): the copy is not exact either, but it names a part that
    /// holds what the loan's value points at when that value points so. One copy per loan, path,
    /// exactness and parent, so that the check of a loop settles.
    pub(in crate::ownership) fn path_copy(
        &mut self,
        value: &Value,
        paths: &BTreeSet<Vec<usize>>,
        target: Option<&Type>,
        points: bool,
        coarse: bool,
    ) -> Value {
        let whole = BTreeSet::from([Vec::new()]);
        let mut copied = Value {
            closed_result: value.closed_result,
            ..Value::default()
        };
        for &loan in &value.loans {
            let through = value.through.contains(&loan);
            let stored = value.stored.contains(&loan);
            let plain = !through
                && self.loans[loan].view.is_none()
                && !self.loans[loan].share
                && target.is_some_and(|target| {
                    self.place_type(&self.loans[loan].place).as_ref() == Some(target)
                });
            let paths = if !plain || paths.is_empty() {
                &whole
            } else {
                paths
            };
            for path in paths {
                let held = if path.is_empty() {
                    let single = Value {
                        loans: BTreeSet::from([loan]),
                        ..Value::default()
                    };
                    let shared = self.shared_copy(&single);
                    *shared.loans.first().expect("one loan in, one out")
                } else {
                    // The copy's place holds the borrowed part; it is that part unless `coarse`.
                    let holds = points && self.exact_loan(loan);
                    let exact = holds && !coarse;
                    let key = (loan, path.clone(), exact, holds);
                    if let Some(copy) = self.path_copies.get(&key) {
                        *copy
                    } else {
                        let original = &self.loans[loan];
                        let mut fields = original.place.fields.clone();
                        fields.extend_from_slice(path);
                        // A copy that may name a part of another value than the one borrowed
                        // keeps the original live as its parent (`active`): the borrowed part is
                        // somewhere that the original's place reaches (`let q = child (ref n1)`
                        // points into a block of `n1.kids`), so that a write that may free it
                        // (`n1.kids = []`) conflicts with the copy wherever it went. A copy whose
                        // place holds the borrowed part conflicts with such a write itself.
                        let parents = if holds {
                            BTreeSet::new()
                        } else {
                            BTreeSet::from([loan])
                        };
                        let copy = Loan {
                            place: Place {
                                root: original.place.root,
                                fields,
                                through_drop: original.place.through_drop,
                                non_record_step: true,
                                element_step: true,
                            },
                            mutable: false,
                            parents,
                            view: None,
                            span: original.span,
                            share: false,
                        };
                        self.loans.push(copy);
                        let id = self.loans.len() - 1;
                        self.path_copies.insert(key, id);
                        if exact {
                            self.exact_loans.insert(id);
                        } else if holds {
                            // Coarse: the place holds the borrowed part (`holding_loans`).
                            self.holding_loans.insert(id);
                        }
                        id
                    }
                };
                copied.loans.insert(held);
                if through {
                    copied.through.insert(held);
                }
                if stored {
                    copied.stored.insert(held);
                }
            }
        }
        copied
    }

    /// A31: `value` with each loan replaced by a copy that `check_drop_order_of` takes for a
    /// self-borrow whose drop order a callee proved inside the place that the loan borrows
    /// (`StoreFacts::ordered`, `ordered_loans`). The copy borrows the same place in the same way;
    /// one copy per loan, so that the check of a loop settles.
    pub(in crate::ownership) fn ordered_copy(&mut self, value: &Value) -> Value {
        let mut copied = Value {
            closed_result: value.closed_result,
            ..Value::default()
        };
        for &loan in &value.loans {
            let copy = match self.ordered_copies.get(&loan) {
                Some(copy) => *copy,
                None => {
                    let copy = self.loans[loan].clone();
                    self.loans.push(copy);
                    let id = self.loans.len() - 1;
                    self.ordered_copies.insert(loan, id);
                    self.ordered_loans.insert(id);
                    // The same place, as exact as the original's (`exact_loans`), and holding the
                    // borrowed part when the original's does (`holding_loans`).
                    if self.exact_loans.contains(&loan) {
                        self.exact_loans.insert(id);
                    }
                    if self.holding_loans.contains(&loan) {
                        self.holding_loans.insert(id);
                    }
                    id
                }
            };
            copied.loans.insert(copy);
            if value.through.contains(&loan) {
                copied.through.insert(copy);
            }
            if value.stored.contains(&loan) {
                copied.stored.insert(copy);
            }
        }
        copied
    }

    /// A31: the key of an application of the facts of `id` to `arguments` (`store_memo`).
    pub(in crate::ownership) fn store_key(id: usize, arguments: &[Arg<'_>]) -> StoreKey {
        (
            id,
            arguments
                .iter()
                .map(|argument| {
                    let Arg {
                        expression,
                        value,
                        local,
                        external,
                        temporary,
                        dying,
                        reference,
                        environment,
                        lent,
                        hides,
                        target,
                        overwritten,
                        locked,
                        ty,
                        origin,
                        part,
                        approximate,
                        pointing,
                        level,
                        keeps,
                        reach,
                        contents,
                    } = argument;
                    let Value {
                        loans,
                        regions,
                        closed_result,
                        through,
                        stored,
                        non_direct_share,
                    } = value;
                    StoreArgKey {
                        expression: expression.map_or(0, |expr| std::ptr::from_ref(expr) as usize),
                        loans: loans.iter().copied().collect(),
                        through: through.iter().copied().collect(),
                        stored: stored.iter().copied().collect(),
                        regions: regions.clone(),
                        closed_result: *closed_result,
                        reference: reference.as_ref().map(|set| set.iter().copied().collect()),
                        ty: ty.clone(),
                        origin: origin.map_or(0, |expr| std::ptr::from_ref(expr) as usize),
                        part: part.as_ref().map(|(expr, fields)| {
                            (std::ptr::from_ref(*expr) as usize, fields.clone())
                        }),
                        level: *level,
                        keeps: *keeps,
                        reach: reach.loans.iter().copied().collect(),
                        contents: contents.as_ref().map(|v| StoreValueKey {
                            loans: v.loans.iter().copied().collect(),
                            through: v.through.iter().copied().collect(),
                            stored: v.stored.iter().copied().collect(),
                            regions: v.regions.clone(),
                            closed_result: v.closed_result,
                            non_direct_share: v.non_direct_share,
                        }),
                        flags: u16::from(*local)
                            | u16::from(*external) << 1
                            | u16::from(*temporary) << 2
                            | u16::from(*dying) << 3
                            | u16::from(*environment) << 4
                            | u16::from(*lent) << 5
                            | u16::from(*hides) << 6
                            | u16::from(*target) << 7
                            | u16::from(*overwritten) << 8
                            | u16::from(*locked) << 9
                            | u16::from(*approximate) << 10
                            | u16::from(*pointing) << 11
                            | u16::from(*non_direct_share) << 12,
                    }
                })
                .collect(),
        )
    }

    /// A31: runs `apply`, which applies store facts to a call, until a pass changes nothing: a
    /// store of one fact can widen what the target of another reaches (a reference stored into a
    /// cell, then a value stored through it), and a callee runs its stores in any order and any
    /// number of times. Within a pass, an application of the same facts to the same arguments is
    /// made once (`store_memo`), which keeps the substitution of nested function values linear in
    /// the distinct applications. Past the limit the call counts as one of code that the check
    /// does not see (`fallback`).
    pub(in crate::ownership) fn settle(
        &mut self,
        mut apply: impl FnMut(&mut Self),
        fallback: impl FnOnce(&mut Self),
    ) {
        if self.store_memo.is_some() {
            apply(self);
            return;
        }
        let mut settled = false;
        for _ in 0..STORE_PASSES {
            self.store_memo = Some(BTreeSet::new());
            let before = self.store_changes;
            apply(self);
            if self.store_changes == before {
                settled = true;
                break;
            }
        }
        self.store_memo = None;
        if !settled {
            fallback(self);
        }
    }

    /// A31: applies the store facts of function `id` to a complete call of it with `arguments`.
    pub(in crate::ownership) fn apply_facts<'e>(
        &mut self,
        id: usize,
        arguments: &[Arg<'e>],
        span: Span,
        depth: usize,
    ) where
        'a: 'e,
    {
        self.settle(
            |checker| checker.apply_facts_once(id, arguments, span, depth, id),
            |checker| checker.apply_opaque(None, arguments, span, false, Some(id)),
        );
    }

    /// One pass of `apply_facts`. `named` is the named callee of the call in the source, for the
    /// errors that name it.
    pub(in crate::ownership) fn apply_facts_once<'e>(
        &mut self,
        id: usize,
        arguments: &[Arg<'e>],
        span: Span,
        depth: usize,
        named: usize,
    ) where
        'a: 'e,
    {
        let facts: &CallFacts = self.facts;
        // GA27 / GD62: when a standard-library specialization itself failed ownership checking,
        // `instance_call_site` reports that std error at the user call site with a note; skip
        // applying partial store facts at the user call site during the final diagnostic pass so
        // the call does not also receive a duplicate partial-store error.
        if self.stores.is_none()
            && !self.in_std
            && facts.failed.get(id) == Some(&true)
            && self.module.functions[id].origin.module == crate::check::ModuleOrigin::Std
        {
            return;
        }
        let Some(stores) = facts.stores.get(id) else {
            return;
        };
        if stores.is_empty() {
            return;
        }
        let key = Self::store_key(id, arguments);
        if let Some(memo) = self.store_memo.as_mut()
            && !memo.insert(key)
        {
            return;
        }
        if stores.top {
            self.apply_opaque(None, arguments, span, false, Some(named));
            return;
        }
        for &(from, part, to) in &stores.stores {
            let (Some(source), Some(target)) = (arguments.get(from), arguments.get(to)) else {
                self.apply_opaque(None, arguments, span, false, Some(named));
                return;
            };
            // A store that only the drop of a part of the argument's value makes happens only when
            // that value may run code when it is dropped, as the expression that makes it shows;
            // applied to a part of a parameter's value, it is a drop-only store of this body too.
            let drop_only = stores.drop_only.contains(&(from, part, to));
            let mut dropping_part = BTreeSet::new();
            if drop_only && let Some(expression) = source.expression {
                let checked_expr = match &expression.kind {
                    E::BorrowOperand(inner) => inner.as_ref(),
                    _ => expression,
                };
                if !self.value_runs_drop_code(Some(checked_expr), &checked_expr.ty, 0) {
                    continue;
                }
                if let Some(parts) = self.parameter_parts(checked_expr) {
                    dropping_part = parts;
                }
            }
            let dropping = std::mem::replace(&mut self.dropping, dropping_part);
            if source.local
                && (part == Part::Value || source.overwritten || source.contents.is_none())
                && (target.external
                    || target.keeps.is_some_and(|k| k < source.level)
                    || (from != to && self.has_targets(&target.reach)))
            {
                self.defer(self.callee_borrow_stored(Some(named), span, true, source.overwritten));
            }
            // The borrow of a lock's contents, stored where it outlives the callback.
            if source.locked && part == Part::Value {
                self.defer(Self::locked_borrow_kept(span));
            }
            // A shared borrow of what an exclusive reference parameter points at, kept in that
            // same value (`StoreFacts::shared_some`): the caller's value keeps a shared borrow of
            // itself, whatever reference it passed (a fresh `ref mut p0`, a `ref mut` variable, a
            // value that a callee passed on), which `apply_store_within` keeps where the exclusive
            // borrow itself is a write back. It borrows the parts that the callee borrowed
            // (`StoreFacts::self_paths`, `path_copy`), as does what a callee kept of a shared
            // reference parameter's target in that target.
            let entry = (from, part, to);
            let self_entry = from == to && part == Part::Value;
            let self_shared = self_entry && stores.shared_some.contains(&entry);
            let reference = if self_entry {
                match self.module.functions[id]
                    .parameters
                    .get(from)
                    .map(|p| &p.ty)
                {
                    Some(Type::Reference(_, exclusive)) => Some(*exclusive),
                    _ => None,
                }
            } else {
                None
            };
            let whole = BTreeSet::from([Vec::new()]);
            let paths = stores.self_paths.get(&from).unwrap_or(&whole);
            // What the callee's parameter points at, whose parts the paths name.
            let pointed = match self.module.functions[id]
                .parameters
                .get(from)
                .map(|p| &p.ty)
            {
                Some(Type::Reference(target, _)) => Some(without_views(target)),
                _ => None,
            };
            // Borrows of parts of what a reference parameter points at, stored where another
            // parameter reaches (`StoreFacts::kept_paths`): borrows of those parts of the
            // argument's place, for a shared reference parameter and for the shared borrows that a
            // fresh exclusive borrow leaves (`shared_only`). They reach no further than those parts
            // (`store_target`), and when the target is the same value, the drop order of the
            // borrowed part decides them.
            let kept_paths = if !self_entry
                && part == Part::Value
                && matches!(
                    self.module.functions[id]
                        .parameters
                        .get(from)
                        .map(|p| &p.ty),
                    Some(Type::Reference(..))
                ) {
                stores
                    .kept_paths
                    .get(&(from, to))
                    .filter(|paths| !paths.contains(&Vec::new()))
            } else {
                None
            };
            // A reference argument that may point at one of several places (`if c then ref a
            // else ref b`) is one of them at run time, and the callee keeps a borrow of a part of
            // what its parameter points at in that same value: each place keeps a borrow of its
            // own part, not of the others' (`referent_pieces`). Anything else is one piece, stored
            // where the whole argument reaches.
            let whole_value = self.argument_part(source, part);
            // Whether the argument points at the place of one of its loans, whose parts the paths
            // then name (`argument_points`).
            let points = self.argument_points(source);
            let pieces = match reference {
                Some(_) => Self::referent_pieces(source, &whole_value),
                None => None,
            };
            let pieces: Vec<(Value, Value)> = match pieces {
                Some(pieces) => pieces
                    .into_iter()
                    .map(|piece| (piece.clone(), piece))
                    .collect(),
                None => {
                    let mut reached = self.argument_part(target, Part::Value);
                    reached.hold(target.reach.loans.iter().copied());
                    vec![(whole_value, reached)]
                }
            };
            let mut applied: Vec<(Value, Value)> = Vec::with_capacity(pieces.len());
            for (mut stored, reached) in pieces {
                let mut kept_self = None;
                // A fresh exclusive borrow passed where the callee stores only shared borrows of
                // what it points at leaves a shared borrow of the same place.
                let by_value_exclusive = self.module.functions[id]
                    .parameters
                    .get(from)
                    .is_some_and(|p| p.ty.holds_exclusive_record(&self.module.types()));
                if stores.shared_only.contains(&entry)
                    && (Self::fresh_exclusive(source) || self_shared || by_value_exclusive)
                {
                    stored = if self_shared {
                        self.path_copy(&stored, paths, pointed.as_ref(), points, false)
                    } else if let Some(kept) = kept_paths {
                        self.kept_copy(&stored, kept, pointed.as_ref(), true, points)
                    } else {
                        self.shared_copy(&stored)
                    };
                } else if self_shared {
                    kept_self =
                        Some(self.path_copy(&stored, paths, pointed.as_ref(), points, false));
                } else if reference == Some(false) {
                    stored = self.path_copy(&stored, paths, pointed.as_ref(), points, false);
                } else if let Some(kept) = kept_paths
                    && matches!(
                        self.module.functions[id]
                            .parameters
                            .get(from)
                            .map(|p| &p.ty),
                        Some(Type::Reference(_, false))
                    )
                {
                    stored = self.kept_copy(&stored, kept, pointed.as_ref(), false, points);
                }
                // A borrow of a part of the argument's place kept in that place, in the drop order
                // of its parts (`StoreFacts::ordered`).
                if stores.ordered.contains(&entry) {
                    stored = self.ordered_copy(&stored);
                    kept_self = kept_self.map(|kept| self.ordered_copy(&kept));
                }
                if let Some(kept) = &kept_self {
                    self.apply_store(kept, &reached, span);
                }
                applied.push((stored, reached));
            }
            if part == Part::Value && source.dying {
                let mut reached = self.argument_part(target, Part::Value);
                reached.hold(target.reach.loans.iter().copied());
                let exported =
                    Self::value_type(target).is_some_and(|ty| self.has_exported_targets(&ty));
                if self.has_targets(&reached) || target.environment || exported {
                    self.defer(Self::temporary_borrow_stored(span));
                } else if self.temporary_dropped_first(
                    source,
                    target,
                    stores.ordered.contains(&(from, part, to)),
                ) {
                    self.defer(Self::temporary_dropped_first_error(span));
                }
            }
            for (piece, reached) in &applied {
                self.apply_store(piece, reached, span);
            }
            let mut pieces = applied.into_iter().map(|(piece, _)| piece);
            let mut stored = pieces.next().unwrap_or_default();
            for piece in pieces {
                stored.absorb(&piece);
            }
            // A store into an owner that the call took by value reaches its block, which may have
            // gone where an earlier share took it (`exports`); no local root leads there now.
            if !self.exports.is_empty()
                && let Some(ty) = Self::value_type(target)
            {
                self.store_exported_into(&ty, &stored, span, false);
            }
            // A store into a capture of a function value goes into its environment, which its
            // copies share when the capture owns the cell.
            if target.environment
                && target
                    .expression
                    .is_some_and(|capture| self.shares_hidden(&capture.ty))
            {
                self.store_hidden(&stored, span);
            }
            self.dropping = dropping;
        }
        for &(from, part) in &stores.hidden {
            let Some(source) = arguments.get(from) else {
                self.apply_opaque(None, arguments, span, false, Some(named));
                return;
            };
            if source.local
                && (part == Part::Value || source.overwritten || source.contents.is_none())
            {
                self.defer(self.callee_borrow_stored(Some(named), span, false, source.overwritten));
            }
            if source.locked && part == Part::Value {
                self.defer(Self::locked_borrow_kept(span));
            }
            if part == Part::Value
                && source.dying
                && self.facts.reference_sinks
                && self.facts.owned_sinks
            {
                self.defer(Self::temporary_borrow_stored(span));
            }
            // A hidden environment that a temporary argument made after this one reaches.
            if part == Part::Value && self.temporary_hidden_first(source, arguments) {
                self.defer(Self::temporary_dropped_first_error(span));
            }
            let mut stored = if part == Part::Value {
                self.handed(source)
            } else {
                self.argument_part(source, part)
            };
            // As for the stores above (`StoreFacts::hidden_shared`).
            if stores.hidden_shared.contains(&(from, part)) && Self::fresh_exclusive(source) {
                stored = self.shared_copy(&stored);
            }
            self.store_hidden(&stored, span);
        }
        for call in &stores.calls {
            self.apply_higher_call(id, call, arguments, span, depth, named);
        }
    }

    /// GD22: substitutes a single `HigherOrderCall` fact of function `id` with `arguments`.
    /// Shared by `apply_facts_once` and `bound_calls`.
    fn apply_higher_call<'e>(
        &mut self,
        id: usize,
        call: &'run HigherOrderCall,
        arguments: &[Arg<'e>],
        span: Span,
        depth: usize,
        named: usize,
    ) where
        'a: 'e,
    {
        let Some(callee) = arguments.get(call.callee) else {
            self.apply_opaque(None, arguments, span, false, Some(named));
            return;
        };
        let mut sources = Vec::with_capacity(call.arguments.len());
        for source in &call.arguments {
            let mut value = Value::default();
            let mut reach = Value::default();
            let mut local = source.local;
            let mut overwritten = source.overwritten;
            let mut external = false;
            let mut dying = source.dying;
            let mut locked = source.locked;
            let mut level = if source.local || source.overwritten || source.locked {
                depth + 1
            } else {
                0
            };
            let mut keeps = source.keeps.then_some(depth + 1);
            let mut temporary = source.temporary;
            let mut pointing = source.pointing && !source.local && !source.overwritten;
            for &(index, part) in &source.parameters {
                if let Some(argument) = arguments.get(index) {
                    let points = self.argument_points(argument);
                    pointing &= part == Part::Value && points;
                    let mut passed = self.argument_part(argument, part);
                    let paths = (part == Part::Value)
                        .then(|| {
                            source.paths.get(&index).or_else(|| {
                                points.then(|| source.element_paths.get(&index)).flatten()
                            })
                        })
                        .flatten();
                    if let Some(paths) = paths {
                        let pointed = match self.module.functions[id]
                            .parameters
                            .get(index)
                            .map(|p| &p.ty)
                        {
                            Some(Type::Reference(target, _)) => Some(without_views(target)),
                            _ => None,
                        };
                        let coarse = source.coarse.contains(&index);
                        passed = self.path_copy(&passed, paths, pointed.as_ref(), points, coarse);
                    } else if part == Part::Value
                        && source.shared.contains(&index)
                        && Self::fresh_exclusive(argument)
                    {
                        passed = self.shared_copy(&passed);
                    }
                    value.absorb(&passed);
                    if argument.local
                        && !argument.overwritten
                        && (part == Part::Value || argument.contents.is_none())
                    {
                        local = true;
                    }
                    overwritten |= argument.overwritten;
                    external |= argument.external || argument.expression.is_some();
                    temporary |= argument.temporary && part == Part::Value;
                    dying |= argument.dying && part == Part::Value;
                    locked |= argument.locked && part == Part::Value;
                    level = level.max(argument.level);
                    if let Some(k) = argument.keeps
                        && source
                            .ty
                            .as_ref()
                            .is_none_or(|ty| may_reach_store(ty, &self.module.types()))
                    {
                        keeps = Some(keeps.map_or(k, |current| current.min(k)));
                    }
                    if source
                        .ty
                        .as_ref()
                        .is_none_or(|ty| may_reach_store(ty, &self.module.types()))
                    {
                        reach.hold(argument.reach.loans.iter().copied());
                    }
                } else {
                    pointing = false;
                }
            }
            if source
                .ty
                .as_ref()
                .is_none_or(|ty| may_reach_store(ty, &self.module.types()))
            {
                for &index in &source.reaches {
                    if let Some(argument) = arguments.get(index) {
                        reach.hold(self.argument_part(argument, Part::Value).loans);
                        reach.hold(argument.reach.loans.iter().copied());
                    }
                }
            }
            let origin = source
                .passed
                .and_then(|index| arguments.get(index))
                .and_then(|argument| argument.expression.or(argument.origin));
            let part = match (source.parameters.iter().next(), source.parameters.len()) {
                (Some(&(index, Part::Value)), 1) => source
                    .paths
                    .get(&index)
                    .filter(|paths| paths.len() == 1)
                    .and_then(|paths| paths.first())
                    .zip(arguments.get(index))
                    .and_then(|(path, argument)| {
                        argument
                            .expression
                            .or(argument.origin)
                            .map(|outer| (outer, path.clone()))
                    }),
                _ => None,
            };
            let mut contents = source.contents.as_ref().map(|_| Value::default());
            if let Some(c_params) = &source.contents {
                for &(index, part) in c_params {
                    let Some(argument) = arguments.get(index) else {
                        contents = None;
                        break;
                    };
                    if argument.overwritten
                        || (argument.local && (part == Part::Value || argument.contents.is_none()))
                    {
                        contents = None;
                        break;
                    }
                    if let Some(cval) = contents.as_mut() {
                        cval.absorb(&self.argument_part(argument, part));
                    }
                }
            }
            sources.push(Arg {
                expression: None,
                value,
                local: local || overwritten,
                overwritten: overwritten && !local,
                external,
                temporary,
                dying,
                reference: None,
                environment: false,
                lent: source.lent,
                hides: source.hides,
                target: source.target,
                locked,
                ty: source.ty.clone(),
                origin,
                part,
                approximate: false,
                pointing: pointing && !temporary && !dying,
                level,
                keeps,
                reach,
                contents,
            });
        }
        let callee = callee.clone();
        self.apply_higher_once(&callee, &call.path, &sources, span, depth + 1, Some(named));
    }

    /// GD22 (C): when constructing a closure or partial application of `id` with `bound`
    /// arguments, substitute each higher-order call whose callee is one of `bound`.
    fn bound_calls<'e>(&mut self, id: usize, bound: &[Arg<'e>], span: Span)
    where
        'a: 'e,
    {
        let facts: &CallFacts = self.facts;
        let Some(stores) = facts.stores.get(id) else {
            return;
        };
        if stores.calls.is_empty() {
            return;
        }
        let types = self.module.types();
        let params = &self.module.functions[id].parameters;
        let relevant: Vec<&'run HigherOrderCall> = stores
            .calls
            .iter()
            .filter(|call| {
                call.callee < bound.len()
                    && call.arguments.iter().any(|source| {
                        source.local
                            || source.overwritten
                            || source.dying
                            || source.locked
                            || source.keeps
                            || (source
                                .ty
                                .as_ref()
                                .is_none_or(|ty| may_reach_store(ty, &types))
                                && source.parameters.iter().any(|&(p, _)| {
                                    p < bound.len()
                                        || params.get(p).is_some_and(|param| {
                                            may_reach_store_beside_code(&param.ty, &types)
                                        })
                                }))
                    })
            })
            .collect();
        if relevant.is_empty() {
            return;
        }
        let mut all: Vec<Arg<'e>> = bound.to_vec();
        for param in &params[bound.len()..] {
            let mut fake = Arg::of(None, Value::default());
            fake.ty = Some(param.ty.clone());
            fake.lent = matches!(param.ty, Type::Reference(..));
            let (target, hides) = self.argument_type(&param.ty);
            fake.target = target;
            fake.hides = hides;
            if may_reach_store_beside_code(&param.ty, &types) {
                fake.keeps = Some(0);
            }
            all.push(fake);
        }
        for call in relevant {
            self.apply_higher_call(id, call, &all, span, 0, id);
        }
    }

    /// A31: a call of the function value `callee` with `arguments`: the facts of the lambda,
    /// named function or partial application that it is, substituted; those of the expressions
    /// that an immutable local is bound to (`known`); a record of the call in this body's facts
    /// when it is a parameter of the body (and the conservative rule for its local targets); the
    /// conservative rule for any other value (`apply_opaque`).
    pub(in crate::ownership) fn apply_higher<'e>(
        &mut self,
        callee: &Arg<'e>,
        arguments: &[Arg<'e>],
        span: Span,
        depth: usize,
    ) where
        'a: 'e,
    {
        self.settle(
            |checker| checker.apply_higher_once(callee, &[], arguments, span, depth, None),
            |checker| checker.apply_opaque(Some(callee), arguments, span, false, None),
        );
    }

    /// One pass of `apply_higher`. With a `path`, the function value that runs is the one at those
    /// tuple or record fields of the value of `callee` (`HigherOrderCall::path`).
    pub(in crate::ownership) fn apply_higher_once<'e>(
        &mut self,
        callee: &Arg<'e>,
        path: &[usize],
        arguments: &[Arg<'e>],
        span: Span,
        depth: usize,
        named: Option<usize>,
    ) where
        'a: 'e,
    {
        let module = self.module;
        if depth > STORE_SUBSTITUTION_DEPTH {
            let unknown = self.unknown_part(callee, path);
            self.apply_opaque(Some(&unknown), arguments, span, false, named);
            return;
        }
        if !path.is_empty() {
            self.apply_part(callee, path, arguments, span, depth, named);
            return;
        }
        // The captures of a lambda and the arguments of a partial application come from where the
        // function value was made: outside any body whose locals a substitution tracks. One that
        // is a reference to an exact place, or a local that points at its places, where the
        // function value was made, is the part of the function value's loans that it made
        // (`bound_value`); any other has the value of the whole function value.
        let bound = |checker: &Self,
                     expressions: &'e [TypedExpr],
                     value: &Value,
                     narrow: bool|
         -> Vec<Arg<'e>> {
            expressions
                .iter()
                .map(|expression| {
                    let own = narrow
                        .then(|| checker.bound_value(expression, value))
                        .flatten();
                    (expression, own)
                })
                .map(|(expression, own)| Arg {
                    expression: Some(expression),
                    pointing: own.is_some(),
                    level: callee.level,
                    keeps: callee.keeps,
                    reach: if own.is_some() {
                        Value::default()
                    } else {
                        callee.reach.clone()
                    },
                    value: own.unwrap_or_else(|| value.clone()),
                    approximate: false,
                    local: callee.local,
                    external: true,
                    // A bound value that was lent as a borrowed temporary is one here too. Any
                    // other is the value that the parameter gets: its contents are those of
                    // the whole function value's loans (`contents_value`), so a reference that
                    // a lambda captured keeps the level of what it points at.
                    temporary: matches!(expression.kind, E::BorrowOperand(_)),
                    dying: false,
                    reference: None,
                    environment: true,
                    lent: matches!(expression.ty, Type::Reference(..)),
                    hides: true,
                    target: true,
                    overwritten: callee.overwritten,
                    // What the function value holds is its own environment, not a borrow of the
                    // contents of a lock that holds it (`Arg::locked`).
                    locked: false,
                    ty: None,
                    origin: None,
                    part: None,
                    contents: None,
                })
                .collect()
        };
        // A function value lent to a read parameter is a borrowed temporary whose value is the
        // function value's own.
        let expression = callee.expression.map(|expression| match &expression.kind {
            E::BorrowOperand(inner) => &**inner,
            _ => expression,
        });
        // A shared borrow of a local whose code the body shows (`Owned.call (ref w) x`, `apply
        // (ref w) f`) calls that code with what the local holds.
        if let Some(E::Borrow(inner, false)) = expression.map(|e| &e.kind)
            && let E::Local(id) = &inner.kind
            && self.known.contains_key(id)
        {
            let lent = Arg {
                expression: Some(&**inner),
                value: self.contents_value(&callee.value),
                ..callee.clone()
            };
            self.apply_higher_once(&lent, &[], arguments, span, depth + 1, named);
            return;
        }
        // An element or a field of an immutable local bound to a literal of such values.
        let part = expression.and_then(|expression| match &expression.kind {
            E::Index(base, _) => match &base.kind {
                E::Local(id) => self.known_parts.get(&(*id, None)),
                _ => None,
            },
            E::Field(base, field) => match &base.kind {
                E::Local(id) => self.known_parts.get(&(*id, Some(*field))),
                _ => None,
            },
            _ => None,
        });
        // A call of a known local that gives each of its expressions fewer arguments than it
        // takes is a partial application, which runs no code (`let g = chosen (ref p2)` after
        // `let chosen = cross`), as one of a named function is (`call_stores`).
        if let Some(E::Local(id)) = expression.map(|e| &e.kind)
            && partial_heads(module, &self.known, *id, arguments.len())
        {
            return;
        }
        let shown = match expression.map(|e| &e.kind) {
            Some(E::Local(id)) => self.known.get(id).cloned(),
            _ => part.cloned(),
        };
        if let Some(shown) = shown {
            for expression in shown {
                let one = Arg {
                    expression: Some(expression),
                    ..callee.clone()
                };
                self.apply_higher_once(&one, &[], arguments, span, depth + 1, named);
            }
            return;
        }
        // A partial application of an immutable local whose code the body shows (`ref p1 |>
        // chosen (ref p2)` or `let g = chosen (ref p2)` after `let chosen = cross`): each of the
        // local's expressions runs with the bound arguments before `arguments`, as a partial
        // application of it does, when each takes exactly that many.
        if let Some(E::Call(function, partial)) = expression.map(|e| &e.kind)
            && let E::Local(id) = &function.kind
            && let Some(heads) = known_heads(&self.known, *id, 0)
            && heads.iter().all(|head| {
                known_arity(module, &self.known, head, 0) == Some(partial.len() + arguments.len())
            })
        {
            let mut all = bound(self, partial, &callee.value, true);
            all.extend(arguments.iter().cloned());
            for head in heads {
                let one = Arg {
                    expression: Some(head),
                    ..callee.clone()
                };
                self.apply_higher_once(&one, &[], &all, span, depth + 1, named);
            }
            return;
        }
        let substituted: Option<(usize, Vec<Arg<'e>>)> = match expression
            .map(|e| &e.peel_callable_cast().kind)
        {
            Some(E::Closure(id, captures))
                if module.functions[*id].parameters.len() == captures.len() + arguments.len() =>
            {
                Some((*id, bound(self, captures, &callee.value, true)))
            }
            Some(E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _))
                if module.functions[*id].parameters.len() == arguments.len() =>
            {
                Some((*id, Vec::new()))
            }
            Some(E::Call(function, partial))
                if direct_callee(function).is_some_and(|id| {
                    module.functions[id].parameters.len() == partial.len() + arguments.len()
                }) =>
            {
                Some((
                    direct_callee(function).expect("checked above"),
                    bound(self, partial, &callee.value, true),
                ))
            }
            _ => None,
        };
        if let Some((id, mut all)) = substituted {
            all.extend(arguments.iter().cloned());
            self.apply_facts_once(id, &all, span, depth, named.unwrap_or(id));
            return;
        }
        // A parameter of the body that is the function value, or a shared reference to it (a read
        // parameter of edition 2027, or a `ref` parameter, is called through `deref`), or a part
        // of one that a field or a pattern takes (`parameter_path`): the caller's argument is the
        // function that runs, or holds it there.
        let parameter = expression
            .and_then(|expression| self.parameter_path(expression, 0))
            .filter(|(_, path)| path.len() <= HIGHER_ORDER_PATH);
        if let Some((index, path)) = parameter {
            self.record_higher(index, path, callee, arguments, span, named);
            return;
        }
        self.apply_opaque(Some(callee), arguments, span, false, named);
    }

    /// A31: the call of the function value at `path` in the value of the parameter `index` of the
    /// body (`apply_higher_once`): a fact of the body (`HigherOrderCall`), whose caller substitutes
    /// the function that its argument holds there, and the conservative rule for the local targets.
    pub(in crate::ownership) fn record_higher(
        &mut self,
        index: usize,
        path: Vec<usize>,
        callee: &Arg<'_>,
        arguments: &[Arg<'_>],
        span: Span,
        named: Option<usize>,
    ) {
        // A share of the block of a local `Rc` or `Arc` owner (`Loan::share`) is an owner of the
        // block, not a borrow of the local: it passes on what the owner holds, and the block,
        // which the function value may keep where its environment reaches in the caller's data,
        // or in an environment of its own that the check cannot name, takes what the body stores
        // into a cell of it later (`export_block`), as when the body stores the share there itself
        // (`store_external`, `store_hidden`).
        let target = self
            .parameter_roots
            .iter()
            .find(|(_, at)| **at == index)
            .map(|(root, _)| ExportTarget::External(*root));
        let passed: Vec<Value> = arguments
            .iter()
            .map(|argument| {
                let value = self.argument_part(argument, Part::Value);
                let expanded = self.expand_shares(&value, ExportTarget::Hidden);
                match target {
                    Some(target) => self.expand_shares(&value, target),
                    None => expanded,
                }
            })
            .collect();
        if self.stores.is_some() {
            let call = HigherOrderCall {
                callee: index,
                path,
                arguments: arguments
                    .iter()
                    .zip(&passed)
                    .map(|(argument, passed)| {
                        let mut source = self.source_of(passed);
                        source.local |= argument.local && !argument.overwritten;
                        source.overwritten |= argument.overwritten;
                        source.temporary |= argument.temporary;
                        source.dying |= argument.dying;
                        source.lent = argument.lent;
                        source.locked |= argument.locked;
                        source
                    })
                    .collect::<Vec<Source>>()
                    .into_iter()
                    .zip(arguments.iter().zip(&passed))
                    .map(|(mut source, (argument, passed))| {
                        source.hides = self.argument_hides(argument);
                        source.target = self.argument_target(argument);
                        source.ty = Self::value_type(argument);
                        source.passed = self.passed_parameter(argument);
                        source.pointing &= self.argument_points(argument);
                        source.keeps = self.keeps_local(argument);
                        source.reaches = self.reaches_of(passed);
                        source.contents = if argument.lent {
                            let raw_contents = self.argument_part(argument, Part::Contents);
                            let expanded = self.expand_shares(&raw_contents, ExportTarget::Hidden);
                            let expanded = match target {
                                Some(target) => self.expand_shares(&raw_contents, target),
                                None => expanded,
                            };
                            let csrc = self.source_of(&expanded);
                            (!csrc.local && !csrc.overwritten).then_some(csrc.parameters)
                        } else {
                            None
                        };
                        source
                    })
                    .collect(),
            };
            // A borrow of the target of a parameter through which the body may write, which a
            // later write may invalidate (`overwrite_handed`).
            let mut handed = Vec::new();
            for (at, argument) in arguments.iter().enumerate() {
                let value = self.expand_views(&self.argument_part(argument, Part::Value));
                for loan in &value.loans {
                    let root = self.loans[*loan].place.root;
                    if self.parameter_roots.contains_key(&root)
                        && !value.through.contains(loan)
                        && !self.loans[*loan].share
                        && self.writable_external(root)
                    {
                        handed.push((self.loans[*loan].place.clone(), at));
                    }
                }
            }
            for (place, at) in handed {
                self.handed.insert((place, call.clone(), at));
            }
            if let Some(stores) = self.stores.as_mut()
                && stores.calls.insert(call)
            {
                self.store_changes += 1;
            }
        }
        self.apply_opaque(Some(callee), arguments, span, true, named);
    }

    /// GD21: parameter indices reachable from `value`'s store-target loans by following local
    /// owners in the same order as `apply_store_within` (without adding direct parameter loans,
    /// which `source_of` already records in `Source::parameters`).
    fn reaches_of(&mut self, value: &Value) -> BTreeSet<usize> {
        let mut reaches = BTreeSet::new();
        if value.loans.is_empty() {
            return reaches;
        }
        let loans: Vec<usize> = value.loans.iter().copied().collect();
        let mut pending = Vec::new();
        for loan in loans {
            let root = self.loans[loan].place.root;
            if is_static_root(root) || self.parameter_roots.contains_key(&root) {
                continue;
            }
            if self.store_target(loan) {
                pending.push(loan);
            }
        }
        let mut seen = BTreeSet::new();
        while let Some(loan) = pending.pop() {
            if !seen.insert(loan) {
                continue;
            }
            let root = self.loans[loan].place.root;
            if is_static_root(root) {
                continue;
            }
            if let Some(&index) = self.parameter_roots.get(&root) {
                reaches.insert(index);
                continue;
            }
            let own_cell = self.owned_parameter(root).is_some_and(|ty| {
                let fields = self.loans[loan].place.fields.clone();
                self.place_is_cell(&ty, &fields)
            });
            let Some((_, owner)) = self.state.locals.get(&root) else {
                continue;
            };
            let held: Vec<usize> = owner.loans.iter().copied().collect();
            for next in held {
                let next_root = self.loans[next].place.root;
                if own_cell && next_root == usize::MAX - root {
                    continue;
                }
                if next_root == root {
                    continue;
                }
                if self.store_target(next) {
                    pending.push(next);
                }
            }
        }
        reaches
    }

    /// GD23: whether a write through `argument` may reach a local variable of this body.
    fn keeps_local(&mut self, argument: &Arg<'_>) -> bool {
        if argument.keeps.is_some() {
            return true;
        }
        if let Some(expression) = argument.expression {
            let mut ty = &expression.ty;
            while let Type::Reference(inner, _) = ty {
                ty = inner;
            }
            if matches!(ty, Type::Function(..) | Type::Dyn(_))
                || ty.is_owned_function(&self.module.types())
            {
                return self.keeps_function(expression, 0);
            }
        }
        let value = self.expand_views(&self.argument_part(argument, Part::Value));
        let loans: Vec<usize> = value.loans.iter().copied().collect();
        loans.into_iter().any(|loan| {
            let root = self.loans[loan].place.root;
            !self.parameter_roots.contains_key(&root)
                && !is_static_root(root)
                && self.store_target(loan)
        })
    }

    /// GD23: whether a function-valued expression may write an argument into a captured local of
    /// this body or pass it to another function value (unseen values, including full calls such as
    /// `same (\...)`, return `true`; strictly partial applications check the callee's facts).
    fn keeps_function(&self, expression: &TypedExpr, depth: usize) -> bool {
        if depth > STORE_SUBSTITUTION_DEPTH {
            return true;
        }
        let expression = match &expression.kind {
            E::BorrowOperand(inner) | E::Borrow(inner, false) => inner.as_ref(),
            _ => expression,
        };
        let stores_into = |id: usize, bound: usize| match self.facts.stores.get(id) {
            None => false,
            Some(stores) => {
                stores.top
                    || stores
                        .stores
                        .iter()
                        .any(|&(from, _, to)| from >= bound && to < bound)
                    || stores.hidden.iter().any(|&(from, _)| from >= bound)
                    || stores.calls.iter().any(|call| {
                        call.arguments
                            .iter()
                            .any(|s| s.keeps || s.parameters.iter().any(|&(p, _)| p >= bound))
                    })
            }
        };
        match &expression.kind {
            E::Closure(id, captures) => stores_into(*id, captures.len()),
            E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _) => {
                let _ = id;
                false
            }
            E::Call(function, partial)
                if direct_callee(function).is_some_and(|id| {
                    partial.len() < self.module.functions[id].parameters.len()
                }) =>
            {
                stores_into(
                    direct_callee(function).expect("checked above"),
                    partial.len(),
                )
            }
            E::Local(id) => {
                if let Some(shown) = self.known.get(id) {
                    shown
                        .iter()
                        .any(|expr| self.keeps_function(expr, depth + 1))
                } else if let Some(&value) = self.bound.get(id) {
                    self.keeps_function(value, depth + 1)
                } else {
                    !self.parameter_roots.contains_key(&(usize::MAX - *id))
                }
            }
            _ => true,
        }
    }

    /// A31: a write that may reach `place` (an access through a parameter that writes, or the move
    /// of a reference that passes on what it may write through): each call of a function-valued
    /// parameter that was handed a borrow of an overlapping place earlier (`handed`) is recorded
    /// again with that argument as one that the function value must not keep beyond the call
    /// (`Source::overwritten`). The caller rejects a function value that keeps it, as one that
    /// keeps a borrow of a local value of the body. The write comes after the call on some path
    /// (in the order of the evaluation, or in the next iteration of a loop).
    pub(in crate::ownership) fn overwrite_handed(&mut self, place: &Place) {
        let marked: Vec<HigherOrderCall> = self
            .handed
            .iter()
            .filter(|(handed, _, _)| handed.overlaps(place))
            .map(|(_, call, at)| {
                let mut call = call.clone();
                call.arguments[*at].overwritten = true;
                call
            })
            .collect();
        if let Some(stores) = self.stores.as_mut() {
            for call in marked {
                if stores.calls.insert(call) {
                    self.store_changes += 1;
                }
            }
        }
    }

    /// A31: the parameter of the body whose value, or the part of it at the tuple or record fields
    /// of the path, the value of `expression` is: the immutable parameter itself, a shared
    /// reference to it (a read parameter of edition 2027, or a `ref` parameter, is called through
    /// `deref`), a field or a union payload of either, or an immutable local that a pattern binds
    /// to one of those (`projections`). The annotated or destructured parameter of a lambda is such a local:
    /// `\(use: T) -> use x` is `\p -> match p with use -> use x`, and `\(use, z) -> use x` takes
    /// field 0. A local that the alternatives of an OR pattern bind gives the parameter only when
    /// they all agree.
    pub(in crate::ownership) fn parameter_path(
        &self,
        expression: &TypedExpr,
        depth: usize,
    ) -> Option<ParameterPath> {
        self.parameter_path_at(expression, depth).0
    }

    /// `parameter_path`, with the height of the walk below `depth` that the answer needed. The
    /// walk ends past `STORE_SUBSTITUTION_DEPTH`; an answer that the limit did not cut (`depth`
    /// plus the height within the limit) is the same from any depth that leaves the walk room, and
    /// from a deeper one the limit would cut it (any cut answers `None`). So the answer for a
    /// local is kept with its height (`parameter_paths`; the projections are those of the body),
    /// and the walk visits each local once rather than once for each way to reach it through the
    /// alternatives of nested OR patterns, which grows as their number to the power of the depth.
    pub(in crate::ownership) fn parameter_path_at(
        &self,
        expression: &TypedExpr,
        depth: usize,
    ) -> (Option<ParameterPath>, usize) {
        self.parameter_path_steps
            .set(self.parameter_path_steps.get() + 1);
        if depth > STORE_SUBSTITUTION_DEPTH {
            return (None, 0);
        }
        match &expression.kind {
            E::Local(id) => {
                if let Some(&index) = self.parameter_roots.get(&(usize::MAX - *id)) {
                    let immutable = self
                        .declarations
                        .get(id)
                        .is_some_and(|local| !local.mutable);
                    return (immutable.then(|| (index, Vec::new())), 0);
                }
                let cached = self.parameter_paths.borrow().get(id).cloned();
                if let Some((answer, height)) = cached {
                    if depth + height > STORE_SUBSTITUTION_DEPTH {
                        return (None, height);
                    }
                    return (answer, height);
                }
                let Some(sources) = self.projections.get(id) else {
                    return (None, 0);
                };
                let mut found: Option<ParameterPath> = None;
                let mut height = 0;
                let mut agreed = true;
                for source in sources {
                    let (one, below) = self.parameter_path_at(source, depth + 1);
                    height = height.max(below + 1);
                    match one {
                        Some(one) if found.as_ref().is_none_or(|found| *found == one) => {
                            found = Some(one);
                        }
                        _ => {
                            agreed = false;
                            break;
                        }
                    }
                }
                let answer = if agreed { found } else { None };
                if depth + height <= STORE_SUBSTITUTION_DEPTH {
                    self.parameter_paths
                        .borrow_mut()
                        .insert(*id, (answer.clone(), height));
                }
                (answer, height)
            }
            E::Dereference(reference) if matches!(reference.ty, Type::Reference(_, false)) => {
                let (answer, below) = self.parameter_path_at(reference, depth + 1);
                (answer, below + 1)
            }
            // A shared borrow of the value (a function value that the body lends on to a read
            // parameter of edition 2027, `put v use`) runs the value's code.
            E::Borrow(inner, false) => {
                let (answer, below) = self.parameter_path_at(inner, depth + 1);
                (answer, below + 1)
            }
            E::Field(base, field) => {
                let (answer, below) = self.parameter_path_at(base, depth + 1);
                let answer = answer.map(|(index, mut path)| {
                    path.push(*field);
                    (index, path)
                });
                (answer, below + 1)
            }
            E::UnionPayload { value, .. } => {
                let (answer, below) = self.parameter_path_at(value, depth + 1);
                let answer = answer.map(|(index, mut path)| {
                    path.push(PAYLOAD);
                    (index, path)
                });
                (answer, below + 1)
            }
            _ => (None, 0),
        }
    }

    /// A31: a call of the function value at the tuple or record fields (or union payloads) `path`
    /// of the value of `callee` (`HigherOrderCall::path`): the component of a tuple or record
    /// literal or the payload of a case, one of the functions that a field of an immutable local
    /// bound to a record literal may be (`known_parts`), the part of the value that another
    /// immutable local is bound to (`bound`); the part of a parameter of this body, which its own
    /// caller substitutes (`record_higher`); and the conservative rule for any other value
    /// (`unknown_part`).
    pub(in crate::ownership) fn apply_part<'e>(
        &mut self,
        callee: &Arg<'e>,
        path: &[usize],
        arguments: &[Arg<'e>],
        span: Span,
        depth: usize,
        named: Option<usize>,
    ) where
        'a: 'e,
    {
        let Some((&field, rest)) = path.split_first() else {
            self.apply_higher_once(callee, &[], arguments, span, depth, named);
            return;
        };
        if depth > STORE_SUBSTITUTION_DEPTH {
            let unknown = self.unknown_part(callee, path);
            self.apply_opaque(Some(&unknown), arguments, span, false, named);
            return;
        }
        // A value lent to a read parameter or borrowed for a `ref` parameter holds the part
        // where the value does.
        let expression = callee.expression.map(|expression| match &expression.kind {
            E::BorrowOperand(inner) | E::Borrow(inner, false) => &**inner,
            _ => expression,
        });
        let component = expression.and_then(|expression| match &expression.kind {
            E::Tuple(items) if field != PAYLOAD => items.get(field),
            E::Record(fields) if field != PAYLOAD => fields
                .iter()
                .find(|(id, _)| *id == field)
                .map(|(_, value)| value),
            E::Construct {
                payload: Some(payload),
                ..
            } if field == PAYLOAD => Some(&**payload),
            _ => None,
        });
        if let Some(component) = component {
            let one = Arg {
                expression: Some(component),
                ..callee.clone()
            };
            self.apply_part(&one, rest, arguments, span, depth + 1, named);
            return;
        }
        if let Some(E::Local(id)) = expression.map(|e| &e.kind)
            && field != PAYLOAD
            && let Some(shown) = self.known_parts.get(&(*id, Some(field))).cloned()
        {
            for expression in shown {
                let one = Arg {
                    expression: Some(expression),
                    ..callee.clone()
                };
                self.apply_part(&one, rest, arguments, span, depth + 1, named);
            }
            return;
        }
        // An immutable local holds the value that it is bound to (`bound`).
        if let Some(E::Local(id)) = expression.map(|e| &e.kind)
            && let Some(&value) = self.bound.get(id)
        {
            let one = Arg {
                expression: Some(value),
                ..callee.clone()
            };
            self.apply_part(&one, path, arguments, span, depth + 1, named);
            return;
        }
        // A path longer than `HIGHER_ORDER_PATH` (a recursive function that passes on a part of
        // a recursive value, `chain_total rest text`, would lengthen it at each pass) is taken for
        // a call of code that the analysis does not see, so that the facts settle.
        if let Some((index, mut prefix)) =
            expression.and_then(|expression| self.parameter_path(expression, 0))
            && prefix.len() + path.len() <= HIGHER_ORDER_PATH
        {
            prefix.extend_from_slice(path);
            self.record_higher(index, prefix, callee, arguments, span, named);
            return;
        }
        let unknown = self.unknown_part(callee, path);
        self.apply_opaque(Some(&unknown), arguments, span, false, named);
    }

    /// A31: `callee` as the function value at `path` in its value, when the check does not see
    /// which one that is: no expression, the loans of the whole value, and whether the whole
    /// value may hold a function value that owns the cell that it writes (`argument_hides`).
    pub(in crate::ownership) fn unknown_part<'e>(
        &mut self,
        callee: &Arg<'e>,
        path: &[usize],
    ) -> Arg<'e> {
        if path.is_empty() {
            return callee.clone();
        }
        Arg {
            expression: None,
            hides: self.argument_hides(callee),
            target: self.argument_target(callee),
            ..callee.clone()
        }
    }

    /// A31: the conservative rule for code that the analysis does not see, given `callee` (the
    /// function value that runs, when there is one) and `arguments`:
    ///
    /// - what any of them holds may be stored wherever an argument reaches (`store_target`): the
    ///   code gets the arguments, and may call the function values that it finds in them;
    /// - what the arguments and the function value hold may be stored where the function value's
    ///   environment reaches, in a module where some function value stores into what its
    ///   environment reaches (`CallFacts::sinks`; in any other module no function value does,
    ///   whatever value this is), when the value's type is one that such a function value may
    ///   have (`may_be_sink`);
    /// - and in the environment itself, in a module where one owns the cell that it writes
    ///   (`store_hidden`), when the function value's type, or the type of an argument, may hold
    ///   such an owner (`may_own_sink`, `argument_hides`).
    ///
    /// With `local_only`, only the local targets get it (the caller substitutes the code for the
    /// rest). `named` is the named callee whose facts lead here, for the error that names it.
    pub(in crate::ownership) fn apply_opaque(
        &mut self,
        callee: Option<&Arg<'_>>,
        arguments: &[Arg<'_>],
        span: Span,
        local_only: bool,
        named: Option<usize>,
    ) {
        // Unseen code keeps the reference that an operand lends only in a module where some
        // function stores a reference parameter itself (`handed`); it may write wherever the
        // operand reaches in any module.
        let references = self.facts.reference_sinks;
        let handed: Vec<Value> = arguments
            .iter()
            .map(|argument| self.handed(argument))
            .collect();
        // The code of the function value gets its own environment, not the reference to the
        // function value that the call goes through (`Owned.call (ref w) x`): through one, it may
        // store what the environment holds (the contents), but not the borrow of itself.
        let own = match callee {
            Some(callee) if callee.lent => self.contents_value(&callee.value),
            Some(callee) => self.handed(callee),
            None => Value::default(),
        };
        let mut stored = own.clone();
        for value in &handed {
            stored.absorb(value);
        }
        // The arguments that are references, with what they point at (`without_views`): the code
        // keeps a borrow of a part of what one points at in that same value only as a function
        // of the module does (below); the others are where any of it may go.
        let referents: Vec<Option<Type>> = arguments
            .iter()
            .map(|argument| match Self::value_type(argument) {
                Some(Type::Reference(target, _)) => Some(without_views(&target)),
                _ => None,
            })
            .collect();
        let mut reached = Value::default();
        for (argument, referent) in arguments.iter().zip(&referents) {
            if referent.is_none() {
                reached.hold(self.argument_part(argument, Part::Value).loans);
            }
            reached.hold(argument.reach.loans.iter().copied());
        }
        // The function value's own loans are where its environment reaches, when its code, or
        // the code of the function that it gives after some of the arguments, may store there.
        let sink = callee.is_some_and(|callee| self.may_be_sink(callee, arguments.len()));
        let mut environment = Value::default();
        if let Some(callee) = callee.filter(|_| sink) {
            environment.hold(self.argument_part(callee, Part::Value).loans);
            environment.hold(callee.reach.loans.iter().copied());
        }
        // A loan of a local value of the body that a callee's facts substitute here may go
        // wherever the code reaches: an argument from outside that body, or the environment of
        // the function value. A reference to a temporary argument may go wherever any does.
        // The store reaches a hidden environment when the function value that runs may own a
        // cell or hold a value that does (`may_own_sink`), or an argument may: unseen code may
        // call the function values that it finds in its arguments.
        let mut hidden = !local_only && self.facts.owned_sinks;
        if hidden && callee.is_some_and(|callee| !self.may_own_sink(callee, arguments.len())) {
            hidden = false;
            for argument in arguments {
                hidden |= self.argument_hides(argument);
            }
        }
        let operands = || callee.into_iter().chain(arguments);
        if !local_only && operands().any(|operand| operand.local) {
            let local_level = operands()
                .filter(|operand| operand.local)
                .map(|operand| operand.level)
                .max()
                .unwrap_or(0);
            // The places that the code may store the local loan into: what an argument from
            // outside the callee's body reaches, and, in a module where a function value may store
            // into what its environment reaches, what the function value's own loans reach. A
            // function value made in the callee's body (a local operand with no other loans) has
            // an environment of the callee's own values, and a call with no argument hands it
            // nothing: `get ()` in `\get -> get () * 2` stores nothing anywhere.
            let outside: Vec<Value> = operands()
                .filter(|operand| operand.external)
                .map(|operand| operand.value.clone())
                .collect();
            let outer_arg = arguments
                .iter()
                .any(|operand| operand.keeps.is_some_and(|k| k < local_level));
            let has_callee = callee.is_some();
            let other_reach = operands().enumerate().any(|(i, a)| {
                a.local
                    && operands().enumerate().any(|(j, b)| {
                        i != j && (j != 0 || !has_callee || sink) && self.has_targets(&b.reach)
                    })
            });
            if callee.is_some_and(|callee| {
                sink && (self.has_targets(&callee.value)
                    || callee.keeps.is_some_and(|k| k < local_level))
            }) || hidden
                || outside.iter().any(|value| self.has_targets(value))
                || outer_arg
                || other_reach
            {
                let overwritten = operands()
                    .filter(|operand| operand.local)
                    .all(|operand| operand.overwritten);
                self.defer(self.callee_borrow_stored(named, span, false, overwritten));
            }
        }
        // The borrow of a lock's contents (`Arg::locked`) that the code gets may be kept where it
        // may store the loan of a local value of a callee, and in the contents themselves, which
        // outlive the call. A function value that the contents hold and that runs here gets its
        // own environment, which is what the contents hold, not the borrow of them.
        if !local_only && arguments.iter().any(|argument| argument.locked) {
            let locked_level = arguments
                .iter()
                .filter(|argument| argument.locked)
                .map(|argument| argument.level)
                .max()
                .unwrap_or(0);
            let outside = operands()
                .filter(|operand| operand.external || operand.locked)
                .any(|operand| self.has_targets(&operand.value));
            let outer_arg = arguments
                .iter()
                .any(|operand| operand.keeps.is_some_and(|k| k < locked_level));
            if callee.is_some_and(|callee| {
                sink && (self.has_targets(&callee.value)
                    || callee.keeps.is_some_and(|k| k < locked_level))
            }) || hidden
                || outside
                || outer_arg
                || self.has_targets(&reached)
                || self.has_targets(&environment)
            {
                self.defer(Self::locked_borrow_kept(span));
            }
        }
        // A reference to a temporary: an argument before the last may be kept by the function
        // that the first arguments give (`w (temporary) (ref mut arr)` applies `w` in stages),
        // and the last one by code that keeps a reference parameter (`reference_sinks`).
        let last = arguments.len().saturating_sub(1);
        let dying = arguments
            .iter()
            .enumerate()
            .any(|(index, argument)| argument.dying && (references || index < last));
        let exported = !self.exports.is_empty()
            && operands().any(|operand| {
                Self::value_type(operand).is_some_and(|ty| self.has_exported_targets(&ty))
            });
        if !local_only
            && dying
            && (self.has_targets(&reached) || self.has_targets(&environment) || hidden || exported)
        {
            self.defer(Self::temporary_borrow_stored(span));
        }
        // A borrowed temporary that the code may keep in another one, made after it, whose drop
        // may read it (`temporary_dropped_first`).
        if !local_only && self.temporaries_dropped_first(arguments) {
            self.defer(Self::temporary_dropped_first_error(span));
        }
        // The code of the function value may store what its own environment holds where that
        // environment reaches, as well as what it is given: a closure that captured a borrow and
        // a cell puts the borrow into the cell (`ts[0] ()`).
        self.apply_store_within(&stored, &reached, span, local_only);
        // What a reference argument points at may keep what the function value and the other
        // arguments hand the code, and what this one holds beyond the borrow that it is.
        for (at, argument) in arguments.iter().enumerate() {
            let Some(referent) = &referents[at] else {
                continue;
            };
            let value = self.argument_part(argument, Part::Value);
            let mut into = own.clone();
            for (other, given) in handed.iter().enumerate() {
                if other != at {
                    into.absorb(given);
                }
            }
            let mut beyond = handed[at].clone();
            beyond.loans.retain(|loan| !value.loans.contains(loan));
            beyond.through.retain(|loan| !value.loans.contains(loan));
            beyond.stored.retain(|loan| !value.loans.contains(loan));
            into.absorb(&beyond);
            self.apply_store_within(&into, &value, span, local_only);
            // The code may keep a borrow of a part of what the reference points at in that value
            // itself, as a function of the module does through a reference parameter to a value
            // of that type (`CallFacts::self_borrow_types`), at the parts that those functions
            // borrowed (`self_borrow_paths`): the value keeps a shared borrow of those parts of
            // itself, which the store above leaves out (and which a write back through an
            // exclusive borrow would not keep).
            let whole = BTreeSet::from([Vec::new()]);
            let facts: &CallFacts = self.facts;
            let (ordered, paths) = if facts.self_borrow_any {
                (false, &whole)
            } else if let Some(ordered) = facts.self_borrow_types.get(referent) {
                (
                    *ordered,
                    facts.self_borrow_paths.get(referent).unwrap_or(&whole),
                )
            } else {
                continue;
            };
            // The reference points at one of the places that its loans borrow, which keeps a
            // borrow of its own part (`referent_pieces`).
            let pieces =
                Self::referent_pieces(argument, &value).unwrap_or_else(|| vec![value.clone()]);
            let points = self.argument_points(argument);
            for piece in pieces {
                let mut kept = self.path_copy(&piece, paths, Some(referent), points, false);
                // Every function that does so keeps the drop order of the value's parts.
                if ordered {
                    kept = self.ordered_copy(&kept);
                }
                self.apply_store_within(&kept, &piece, span, local_only);
            }
        }
        self.apply_store_within(&stored, &environment, span, local_only);
        // An owner that the code took by value reaches its block, which may have gone where an
        // earlier share took it (`exports`), whichever code runs.
        if !self.exports.is_empty() {
            let types: Vec<Type> = operands().filter_map(Self::value_type).collect();
            for ty in types {
                self.store_exported_into(&ty, &stored, span, false);
            }
        }
        if hidden {
            // Unseen code may call the function values that it finds in its arguments, whose
            // environments are as hidden as that of the function value that runs.
            self.store_hidden(&stored, span);
        }
        if !local_only && self.unseen_depth < 2 {
            self.unseen_calls(callee, arguments, &environment, span);
        }
    }

    /// GD22 (A/B): assumes an unseen function value may call callable values found in its
    /// arguments (directly or inside tuples, records, or union payloads up to
    /// `HIGHER_ORDER_PATH`), passing synthetic `local`/`locked` or `keeps = Some(0)` arguments
    /// according to `lend_types`, `lock_types`, `sink_types`, and the other arguments' targets.
    fn unseen_calls<'e>(
        &mut self,
        callee: Option<&Arg<'e>>,
        arguments: &[Arg<'e>],
        environment: &Value,
        span: Span,
    ) where
        'a: 'e,
    {
        let mut callee_ty = callee.and_then(Self::value_type);
        while let Some(Type::Reference(inner, _)) = callee_ty {
            callee_ty = Some(*inner);
        }
        let facts: &CallFacts = self.facts;
        let lends = match &callee_ty {
            Some(ty) => owned_suffix(ty, arguments.len(), &facts.lend_types),
            None => !facts.lend_types.is_empty(),
        };
        let locks = match &callee_ty {
            Some(ty) => owned_suffix(ty, arguments.len(), &facts.lock_types),
            None => !facts.lock_types.is_empty(),
        };
        let types = self.module.types();
        let mut targets: Vec<(usize, Vec<usize>, Type)> = Vec::new();
        for (arg_index, argument) in arguments.iter().enumerate() {
            let Some(ty) = Self::value_type(argument) else {
                continue;
            };
            let mut seen: BTreeSet<(Vec<usize>, Type)> = BTreeSet::new();
            let mut stack = vec![(Vec::new(), ty)];
            while let Some((path, current)) = stack.pop() {
                let mut inner = &current;
                while let Type::Reference(next, _) = inner {
                    inner = next;
                }
                match inner {
                    Type::Function(..) => {
                        let key = (path.clone(), sink_type(inner));
                        if seen.insert(key) {
                            targets.push((arg_index, path, inner.clone()));
                        }
                    }
                    Type::Tuple(items) if path.len() < HIGHER_ORDER_PATH => {
                        for (index, item) in items.iter().enumerate() {
                            let mut next_path = path.clone();
                            next_path.push(index);
                            stack.push((next_path, item.clone()));
                        }
                    }
                    Type::Record(id, args) if path.len() < HIGHER_ORDER_PATH => {
                        for (index, field_ty) in
                            types.record_fields(*id, args).into_iter().enumerate()
                        {
                            let mut next_path = path.clone();
                            next_path.push(index);
                            stack.push((next_path, field_ty));
                        }
                    }
                    Type::Union(id, args) if path.len() < HIGHER_ORDER_PATH => {
                        for payload in types.union_payloads(*id, args).into_iter().flatten() {
                            let mut next_path = path.clone();
                            next_path.push(PAYLOAD);
                            stack.push((next_path, payload));
                        }
                    }
                    _ => {}
                }
            }
        }
        if targets.is_empty() {
            return;
        }
        self.unseen_depth += 1;
        for (arg_index, path, fn_ty) in targets {
            let Type::Function(params, _) = fn_ty else {
                continue;
            };
            let mut target_loans = environment.clone();
            for (other_index, other) in arguments.iter().enumerate() {
                if other_index == arg_index && path.is_empty() {
                    continue;
                }
                target_loans.hold(self.argument_part(other, Part::Value).loans);
                target_loans.hold(other.reach.loans.iter().copied());
            }
            let target_has_stores = self.has_targets(&target_loans);
            let mut fake_args = Vec::with_capacity(params.types.len());
            let mut any_keeps = false;
            for param_ty in &params.types {
                let carries = param_ty.carries_loans(&types) || param_ty.contains_unknown();
                let reaches_store = may_reach_store(param_ty, &types);
                let mut param_inner = param_ty;
                while let Type::Reference(next, _) = param_inner {
                    param_inner = next;
                }
                let plain = without_views(param_inner);
                let param_sink = self.facts.sinks
                    && (owned_suffix(param_inner, usize::MAX, &self.facts.sink_types)
                        || matches!(plain, Type::Dyn(_))
                        || plain.is_owned_function(&types));
                let mut fake = Arg::of(
                    None,
                    if reaches_store {
                        target_loans.clone()
                    } else {
                        Value::default()
                    },
                );
                fake.ty = Some(param_ty.clone());
                fake.lent = matches!(param_ty, Type::Reference(..));
                let (target, hides) = self.argument_type(param_ty);
                fake.target = target;
                fake.hides = hides;
                if lends && carries {
                    fake.local = true;
                    fake.level = usize::MAX;
                }
                if locks && carries {
                    fake.locked = true;
                    fake.level = usize::MAX;
                }
                if param_sink || (reaches_store && target_has_stores) {
                    fake.keeps = Some(0);
                    any_keeps = true;
                }
                fake_args.push(fake);
            }
            if !lends && !locks && !any_keeps {
                continue;
            }
            self.apply_higher_once(&arguments[arg_index], &path, &fake_args, span, 0, None);
        }
        self.unseen_depth -= 1;
    }

    /// A31: the stores of a call that the facts of a named callee do not cover (`eval_call`, whose
    /// argument values are on `held` from `start`): those of a builtin (`builtin_stores`), of a
    /// function value (`apply_higher`), and of the function that a complete call of a named
    /// function returns, called with the arguments beyond its parameters.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::ownership) fn call_stores(
        &mut self,
        callee: &TypedExpr,
        arguments: &[TypedExpr],
        known: Option<usize>,
        boundary: Option<usize>,
        start: usize,
        span: Span,
        live: &BTreeSet<usize>,
    ) {
        if let E::Function(crate::check::FunctionRef::Builtin(instance)) = &callee.kind {
            self.builtin_stores(callee, instance.builtin, arguments, start, span, live);
            return;
        }
        let (callee, first) = match (known, boundary) {
            (Some(id), None) if arguments.len() < self.module.functions[id].parameters.len() => {
                let bound: Vec<Arg<'_>> = arguments
                    .iter()
                    .enumerate()
                    .map(|(at, argument)| {
                        self.argument(argument, self.held[start + 1 + at].clone(), live)
                    })
                    .collect();
                self.bound_calls(id, &bound, span);
                return;
            }
            (Some(_), Some(boundary)) if arguments.len() > boundary => (None, boundary),
            (None, _) if !matches!(callee.kind, E::CaseConstructor { .. }) => (Some(callee), 0),
            _ => return,
        };
        let function = Arg::of(callee, self.held[start].clone());
        let rest: Vec<Arg<'_>> = arguments[first..]
            .iter()
            .enumerate()
            .map(|(at, argument)| self.argument(argument, self.held[start + 1 + at].clone(), live))
            .collect();
        self.apply_higher(&function, &rest, span, 0);
    }

    /// A31: the argument `expression` of a call, whose value is `value`. For a borrowed operand
    /// that is a place (`a == b` with a user instance, a place lent to a read parameter by an
    /// operator), the loans of the borrow of the place are found here, where the liveness is
    /// known, for the facts that store the reference itself (`Arg::reference`).
    pub(in crate::ownership) fn argument<'e>(
        &mut self,
        expression: &'e TypedExpr,
        value: Value,
        live: &BTreeSet<usize>,
    ) -> Arg<'e> {
        let mut argument = Arg::of(Some(expression), value);
        if let E::BorrowOperand(inner) = &expression.kind
            && Self::is_place(inner)
            && inner.ty.carries_loans(&self.module.types())
            && let Ok(places) = self.place(inner, live)
        {
            let mut loans = BTreeSet::new();
            // A31: the borrow of an exact place is exact (`exact_loans`).
            let exact = self.exact_place(inner);
            for (place, via) in places {
                let loan = self.loan(place, false, via, expression.span);
                if exact {
                    self.exact_loans.insert(loan);
                }
                loans.insert(loan);
            }
            argument.reference = Some(loans);
        }
        argument
    }

    /// A31: the stores of a direct call of `builtin` with the argument values on `held` from
    /// `start` (the callee first): `Array.write` stores its value where its view reaches, and
    /// `SyncMap.__replace` its value where its `ref mut` reaches, when the value's type may hold a
    /// loan (`Vec.__extend_slice` and `Vec.__insert_slice` store what their slice's elements
    /// hold); a builtin that runs a callback runs it with what its other arguments reach (the locks
    /// lend their contents), and with what the callback itself holds when its result comes back
    /// as an argument of a later call (the state of `List.foldr`); `Owned.call` runs the owned
    /// function with its input. The other builtins store nothing that may hold a loan (the audit
    /// at `store_seed`).
    pub(in crate::ownership) fn builtin_stores(
        &mut self,
        callee: &TypedExpr,
        builtin: crate::check::Builtin,
        arguments: &[TypedExpr],
        start: usize,
        span: Span,
        live: &BTreeSet<usize>,
    ) {
        let scheme = builtin.scheme();
        if arguments.len() < scheme.parameters.len() {
            return;
        }
        let value = |checker: &Self, index: usize| checker.held[start + 1 + index].clone();
        if let Some((from, part, to)) = store_seed(builtin) {
            let parameter = match &callee.ty {
                Type::Function(parameters, _) => parameters.get(from),
                _ => None,
            };
            if parameter.is_none_or(|ty| {
                let ty = seed_stored_type(ty, part);
                ty.carries_loans(&self.module.types()) || ty.contains_unknown()
            }) {
                let stored = match part {
                    Part::Value => value(self, from),
                    // The elements of the slice are copied (`Vec.__extend_slice`): what its target
                    // holds, or a borrowed temporary's own value, not the borrow of the slice.
                    Part::Contents => self
                        .argument_part(&Arg::of(Some(&arguments[from]), value(self, from)), part),
                };
                let target = value(self, to);
                self.apply_store(&stored, &target, span);
            }
            return;
        }
        if builtin == crate::check::Builtin::OwnedCall {
            let function = Arg::of(Some(&arguments[0]), value(self, 0));
            let input = self.argument(&arguments[1], value(self, 1), live);
            self.apply_higher(&function, &[input], span, 0);
            return;
        }
        // `Seq.next` runs the step function that the sequence holds, with `()`: a function value
        // of the module whose code the check does not see here, and whose environment the
        // sequence's loans are. The sequence goes in as the function value that runs (its type
        // narrows the rule by the step function's type, `may_be_sink` and `may_own_sink`). In a
        // body whose parameter is the sequence, what it stores where the parameter reaches is a
        // store fact of the body (`store_external`), which a caller applies to its argument.
        if builtin == crate::check::Builtin::SeqNext {
            let sequence = Arg::of(Some(&arguments[0]), value(self, 0));
            self.apply_opaque(Some(&sequence), &[], span, false, None);
            return;
        }
        let callbacks: Vec<(usize, usize, bool)> = scheme
            .parameters
            .iter()
            .enumerate()
            .filter_map(|(index, parameter)| match parameter {
                crate::check::BuiltinType::Function(parameters, result) => {
                    let returned = format!("{result:?}");
                    let feeds_back = parameters
                        .iter()
                        .any(|parameter| format!("{parameter:?}") == returned);
                    Some((index, parameters.len(), feeds_back))
                }
                _ => None,
            })
            .collect();
        if callbacks.is_empty() {
            return;
        }
        let mut others = Value::default();
        for index in 0..scheme.parameters.len() {
            if !callbacks.iter().any(|(callback, ..)| *callback == index) {
                others.absorb(&value(self, index));
            }
        }
        // The locks lend their callbacks a borrow of the locked value (`Arg::locked`).
        let locks = matches!(
            builtin,
            crate::check::Builtin::AnchorRead
                | crate::check::Builtin::AnchorReadShared
                | crate::check::Builtin::MutexWith
                | crate::check::Builtin::RwMutexWithRead
                | crate::check::Builtin::RwMutexWithWrite
                | crate::check::Builtin::CondWaitWith
        );
        for (index, arity, feeds_back) in callbacks {
            let callee = Arg::of(Some(&arguments[index]), value(self, index));
            let mut given = others.clone();
            if feeds_back {
                given.absorb(&callee.value);
            }
            // What a builtin gives its callback is a reference that it makes or an element.
            let mut callback_ty = &arguments[index].ty;
            while let Type::Reference(inner, _) = callback_ty {
                callback_ty = inner;
            }
            let params = match callback_ty {
                Type::Function(params, _) => Some(params),
                _ => None,
            };
            let sources: Vec<Arg<'_>> = (0..arity)
                .map(|param| {
                    let mut source = Arg {
                        lent: true,
                        locked: locks,
                        ty: params.and_then(|params| params.get(param).cloned()),
                        ..Arg::of(None, given.clone())
                    };
                    // A lock lends a reference to its contents, whose type says what code that gets it
                    // may reach through it (`argument_type`), as the type of an argument's expression does.
                    if locks && let Some(ty) = &source.ty {
                        let (target, hides) = self.argument_type(ty);
                        source.target = target;
                        source.hides = hides;
                    }
                    source
                })
                .collect();
            self.apply_higher(&callee, &sources, span, 0);
        }
    }

    pub(in crate::ownership) fn is_place(expression: &TypedExpr) -> bool {
        match &expression.kind {
            E::Local(_) | E::Dereference(_) | E::ReferenceOperand(_) => true,
            E::Field(value, _) | E::ListTail(value, _) | E::UnionPayload { value, .. } => {
                Self::is_place(value)
            }
            E::Index(value, _) => {
                matches!(
                    value.ty,
                    Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
                ) && Self::is_place(value)
            }
            _ => false,
        }
    }

    pub(in crate::ownership) fn read_place(
        &mut self,
        expression: &TypedExpr,
        usage: Use,
        live: &BTreeSet<usize>,
    ) -> Result<Value, Diagnostic> {
        let places = self.place(expression, live)?;
        self.read_places(expression, usage, places)
    }

    /// Notes that the value of `expression` is copied when it is consumed (A15).
    #[inline(never)]
    pub(in crate::ownership) fn note_copy(
        &mut self,
        expression: &TypedExpr,
        span: Span,
        kind: CopyKind,
        whole: bool,
        binding: Option<usize>,
    ) {
        if self.copies.is_none()
            || !self.is_copy(&expression.ty)
            || !expression.ty.needs_drop(&self.module.types())
        {
            return;
        }
        let local = whole
            .then(|| crate::llvm::call_specialization::field_root(expression))
            .flatten()
            .filter(|(id, ty)| {
                !self.state.aliases.contains_key(id)
                    && (matches!(expression.kind, E::Local(_)) || ty.is_copy(&self.module.types()))
            })
            .map(|(id, _)| id);
        let ty = expression.ty.clone();
        if let Some(copies) = self.copies.as_mut() {
            copies.push(CopyRead {
                expression: crate::self_tail::address(expression),
                span,
                ty,
                kind,
                local,
                binding,
            });
        }
    }

    pub(in crate::ownership) fn note_list_view_move(&mut self, via: &BTreeSet<usize>) {
        let mut stack: Vec<usize> = via.iter().copied().collect();
        let mut seen = BTreeSet::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(arm_ids) = self.list_view_loans.get(&id) {
                self.retry_consuming_list.extend(arm_ids.iter().copied());
            }
            if let Some(loan) = self.loans.get(id) {
                stack.extend(loan.parents.iter().copied());
            }
        }
    }

    pub(in crate::ownership) fn read_places(
        &mut self,
        expression: &TypedExpr,
        usage: Use,
        places: Vec<(Place, BTreeSet<usize>)>,
    ) -> Result<Value, Diagnostic> {
        if usage == Use::Consume {
            self.note_copy(
                expression,
                expression.span,
                read_kind(expression),
                true,
                None,
            );
        }
        let mut moving = usage == Use::Consume && !self.is_copy(&expression.ty);
        if moving
            && matches!(
                expression.kind,
                E::Index(..) | E::ListTail(..) | E::Dereference(_)
            )
            && self.require_copy(&expression.ty)
        {
            moving = false;
        }
        if moving && matches!(expression.kind, E::Index(..)) {
            return Err(error(
                DiagnosticKind::MoveOutOfCollectionElement,
                "cannot move a non-Copy element out of an array or list; borrow the element instead",
                expression.span,
            ));
        }
        if moving
            && places.is_empty()
            && !self.has_reported_root(expression)
            && matches!(
                expression.kind,
                E::Dereference(_) | E::Field(..) | E::ListTail(..)
            )
        {
            return Err(error(
                DiagnosticKind::MoveOutOfReferenceBinding,
                "cannot move a non-Copy value out of a reference",
                expression.span,
            ));
        }
        let mut value = Value {
            closed_result: std::array::from_fn(|index| {
                !places.is_empty()
                    && places.iter().all(|(place, _)| {
                        place.fields.is_empty()
                            && self
                                .state
                                .locals
                                .get(&place.root)
                                .is_some_and(|(_, value)| value.closed_result[index])
                    })
            }),
            ..Value::default()
        };
        let single = places.len() == 1;
        if usage == Use::Read {
            self.last_read_places.clear();
        }
        for (place, via) in places {
            self.revive_generic_moves(&place);
            if moving
                && (!via.is_empty()
                    || place.fields.contains(&ELEMENT)
                    || place.through_drop
                    || self
                        .active()
                        .iter()
                        .any(|id| self.loans[*id].place.overlaps(&place)))
            {
                self.require_copy(&expression.ty);
            }
            moving = usage == Use::Consume && !self.is_copy(&expression.ty);
            if moving && place.fields.contains(&ELEMENT) {
                return Err(error(
                    DiagnosticKind::MoveOutOfCollectionElement,
                    "cannot move a non-Copy value out of an array or list element; borrow it instead",
                    expression.span,
                ));
            }
            if moving && !via.is_empty() {
                self.note_list_view_move(&via);
                return Err(error(
                    DiagnosticKind::MoveOutOfReferenceBinding,
                    if via.iter().any(|id| self.loans[*id].view.is_some()) {
                        "cannot move a non-Copy pattern variable bound through a reference or a collection element; borrow it with 'ref' instead"
                    } else {
                        "cannot move a non-Copy value out of a reference"
                    },
                    expression.span,
                ));
            }
            if moving && place.through_drop {
                return Err(error(
                    DiagnosticKind::MoveOutOfDropType,
                    MOVE_OUT_OF_DROP,
                    expression.span,
                ));
            }
            self.access(
                &place,
                &via,
                if moving { Use::Consume } else { Use::Read },
                expression.span,
            )?;
            if expression.ty.carries_loans(&self.module.types()) {
                if usage == Use::Read {
                    if !via.is_empty() {
                        self.last_read_via.extend(via.iter().copied());
                    }
                    self.last_read_places.push((place.clone(), via.clone()));
                }
                if let Some(stored) =
                    self.stored_value(expression, &place, via.is_empty(), &expression.ty, single)
                {
                    if single
                        && matches!(expression.kind, E::Local(id) if id == place.root && !self.state.aliases.contains_key(&id))
                        && via.is_empty()
                        && place.fields.is_empty()
                    {
                        value.non_direct_share = stored.non_direct_share;
                    }
                    value.absorb(&stored);
                    value.regions = stored.regions;
                } else if self.external.contains(&place.root) {
                    // Borrowed data behind a reference with a named target region has that region.
                    match self
                        .slots
                        .get(&(place.root, place_slot(&place)))
                        .filter(|slot| !slot.target.is_empty())
                    {
                        Some(slot) => value.hold(slot.target.iter().copied()),
                        // A31 / GD63 (C): the reference's loans stand for what its target holds,
                        // plus any loans that this body wrote into the parameter root (`kept`).
                        None => {
                            value.absorb(&self.external_contents_value(place.root, via.clone()))
                        }
                    }
                } else {
                    return Err(error(
                        DiagnosticKind::NestedBorrowUnsupported,
                        "nested borrowed values require explicit lifetime parameters, which are not supported",
                        expression.span,
                    ));
                }
                if moving
                    && let Some(diagnostic) = self.moved_while_reborrowed(&value, expression.span)
                {
                    return Err(diagnostic);
                }
            } else if usage == Use::Read {
                value
                    .loans
                    .insert(self.loan(place.clone(), false, via, expression.span));
            }
            if moving {
                self.state.moved.insert(place.clone(), expression.span);
                if place.fields.is_empty() {
                    self.state.moved_always.insert(place.root);
                }
                // A31: moving a reference passes on what it may write through.
                if !self.handed.is_empty() {
                    let places: Vec<Place> = value
                        .loans
                        .iter()
                        .map(|loan| self.loans[*loan].place.clone())
                        .collect();
                    for place in &places {
                        self.overwrite_handed(place);
                    }
                }
                self.event(
                    place.root,
                    EventKind::Move,
                    expression.span,
                    Some(&expression.ty),
                );
                if self.infer {
                    self.state
                        .generic_moves
                        .insert(place.clone(), expression.ty.clone());
                }
                if place.fields.is_empty() {
                    self.state
                        .locals
                        .get_mut(&place.root)
                        .unwrap()
                        .1
                        .clear_loans();
                }
            }
        }
        Ok(value)
    }

    pub(in crate::ownership) fn serial_callback_arity(
        &self,
        mut callee: &TypedExpr,
        index: usize,
        total_args: usize,
    ) -> Option<usize> {
        while let E::Cast(inner) = &callee.kind {
            callee = inner;
        }
        match &callee.kind {
            E::Function(crate::check::FunctionRef::User(cid)) | E::GenericFunction(cid, _) => {
                let target = self.module.functions.get(*cid)?;
                let arity = target.parameters.len() - target.capture_count;
                (total_args == arity)
                    .then(|| {
                        super::call_facts::user_serial_callback_arity(
                            self.module,
                            &self.facts.serial_callbacks,
                            *cid,
                            index,
                        )
                    })
                    .flatten()
            }
            E::Function(crate::check::FunctionRef::Builtin(instance)) => {
                let arity = instance.builtin.scheme().parameters.len();
                (total_args == arity)
                    .then(|| {
                        super::call_facts::builtin_serial_callback_arity(instance.builtin, index)
                    })
                    .flatten()
            }
            _ => None,
        }
    }

    fn reject_exclusive_capture(&self, ty: &Type, span: Span) -> Diagnostic {
        Diagnostic::of(
            DiagnosticKind::CaptureExclusiveInReusableFunction,
            format!(
                "cannot capture {} in a reusable function; exclusive borrows can only be captured by synchronous, non-escaping, serial callbacks",
                ty.display(&self.module.types())
            ),
            span,
        )
    }

    pub(in crate::ownership) fn eval(
        &mut self,
        expression: &TypedExpr,
        usage: Use,
        live: &BTreeSet<usize>,
    ) -> Result<Value, Diagnostic> {
        // A31: whether the value goes into a binding, which applies the drop hook itself; a
        // block and an `if` pass that on to their results (`tail_bound`).
        let bound = std::mem::take(&mut self.bound_next);
        self.tail_bound = bound;
        let reserve_mut = std::mem::take(&mut self.reserving_mut_arg);
        self.reserving_borrow = reserve_mut;
        let approved_callback = std::mem::take(&mut self.approved_exclusive_callback);
        let piped_call = std::mem::take(&mut self.piped_call_arg);
        let value = match &expression.kind {
            E::While { .. } | E::ForRange(..) | E::ForEach(..) | E::Match(..) => {
                self.reserving_borrow = false;
                self.eval_control(expression, live)
            }
            E::Block { .. } => {
                self.reserving_borrow = false;
                self.eval_block(expression, live)
            }
            E::Call(callee, _) => {
                self.reserving_borrow = false;
                self.call_has_piped = piped_call;
                if self.builtin_called(callee) == Some(crate::check::Builtin::ContractEnsures) {
                    let outer = std::mem::replace(&mut self.in_ensures, true);
                    let result = self.eval_call(expression, live);
                    self.in_ensures = outer;
                    result
                } else {
                    self.eval_call(expression, live)
                }
            }
            E::Lambda(lam) => {
                self.reserving_borrow = false;
                if approved_callback.is_none_or(|args| lam.parameters.len() > args)
                    && let Some(cap) = lam
                        .captures
                        .iter()
                        .find(|c| matches!(c.ty, Type::Reference(_, true)))
                {
                    return Err(self.reject_exclusive_capture(&cap.ty, expression.span));
                }
                self.eval_lambda(expression, live)
            }
            E::Closure(cid, _) => {
                let allowed = approved_callback.is_some_and(|args| {
                    self.module
                        .functions
                        .get(*cid)
                        .is_some_and(|f| f.parameters.len().saturating_sub(f.capture_count) <= args)
                });
                if !allowed
                    && let Some(func) = self.module.functions.get(*cid)
                    && let Some(cap) = func.parameters[..func.capture_count]
                        .iter()
                        .find(|c| matches!(c.ty, Type::Reference(_, true)))
                {
                    return Err(self.reject_exclusive_capture(&cap.ty, expression.span));
                }
                self.eval_value(expression, usage, live)
            }
            E::BorrowOperand(_) | E::Cast(_) => {
                self.approved_exclusive_callback = approved_callback;
                self.eval_value(expression, usage, live)
            }
            _ => self.eval_value(expression, usage, live),
        }?;
        self.bound_next = false;
        self.reserving_borrow = false;
        self.approved_exclusive_callback = None;
        self.piped_call_arg = false;
        if self.dropped.is_some() && !value.loans.is_empty() && self.drop_runs(&expression.ty) {
            let dropped = self.dropped.as_mut().expect("checked above");
            dropped.extend(&value.loans);
        }
        // A31: a value that is not bound is a temporary, dropped where its use ends, by the end
        // of the statement at the latest (the scrutinee of a `match`, a value lent to a call right
        // after it returns, a record that a field is read from), or handed to code that drops it.
        // A temporary whose drop may hand a borrow of itself to a hidden environment is checked
        // even when it holds no loan.
        if !bound
            && self.facts.drops_write
            && self.tracks_stores()
            && (!value.loans.is_empty()
                || (self.facts.owned_sinks
                    && self.runs_drop_code(&expression.ty)
                    && self.drop_hidden(&expression.ty).itself))
        {
            let span = self.drop_site.unwrap_or(expression.span);
            self.drop_stores(
                &value,
                &expression.ty,
                span,
                Some(expression),
                Some(expression),
            );
        }
        Ok(value)
    }

    /// `drop_runs_code`, cached by type; no type when no `Drop.drop` of the module may make a store
    /// that the check does not track (`Lending::drops_store`).
    pub(in crate::ownership) fn drop_runs(&mut self, ty: &Type) -> bool {
        self.facts.lending.drops_store && self.drop_code(ty).0
    }

    /// Whether dropping a value of type `ty` may run code, cached by type: `drop_runs_code` (A28's
    /// `dropped`), and the answer of the A31 drop hooks (`runs_drop_code`).
    pub(in crate::ownership) fn drop_code(&mut self, ty: &Type) -> (bool, bool) {
        if let Some(known) = self.drop_types.get(ty) {
            return *known;
        }
        let types = self.module.types();
        let runs = drop_runs_code(ty, &types);
        let hooks = runs && ty.drops_some(&types, |part| part.runs_on_drop(&types));
        self.drop_types.insert(ty.clone(), (runs, hooks));
        (runs, hooks)
    }

    /// A31: whether dropping a value of type `ty` may run code (`drop_runs_code`), for the drop
    /// hooks: a weak pointer runs nothing of what it points at, since the last strong owner drops
    /// the block's value (`Type::drops_some`).
    pub(in crate::ownership) fn runs_drop_code(&mut self, ty: &Type) -> bool {
        self.drop_code(ty).1
    }

    /// A31: a value of type `ty` that is dropped, or handed by value to code that may drop it,
    /// runs the `Drop.drop` of the values with a user `Drop` instance that it stores (or that the
    /// environment of a function value or the vtable of a dyn value holds, `drop_runs_code`), and
    /// that `Drop.drop` gets only the value: what it stores is what the value holds, where the
    /// value reaches (`Stash { cell: a, f }` puts `f` into the cell that `a` shares). When some
    /// `Drop.drop` of the module may store (`CallFacts::drops_write`), the value's loans are stored
    /// where its own target loans reach, as the check of an assignment would: a local cell keeps
    /// them, and one of the caller's records a fact, or the error of a borrow of a local value.
    /// The hook runs where the value is bound or assigned over and wherever a value that is not
    /// bound is evaluated (`eval`: a temporary, or an argument that a callee drops), which is no
    /// later than its drop.
    ///
    /// `temporary` is the expression of a value that is not bound. A `Drop.drop` may also store a
    /// borrow of the dropped value itself (`let nm = ref s.name`, kept in a function that it
    /// writes into `s.cell`), which dangles once the value is gone: for a temporary, or a value
    /// that a callee drops, that is an error wherever the value reaches a place to store in; a
    /// bound value stores a borrow of its local instead (`drop_keeps_self`).
    ///
    /// `origin` is the expression that gives the value, when it is known: a lambda whose captures
    /// run no code when they are dropped (`\() -> String.len bt`) runs none either, whatever its
    /// type says (`value_runs_drop_code`).
    ///
    /// A `Drop.drop` may also hand what the value holds, or a borrow of the value, to a function
    /// value that owns the cell that it writes (`s.out` holds a copy of a registry): its hidden
    /// facts (`drop_hidden`) store that in the hidden environments (`store_hidden`), as a call of
    /// the `Drop.drop` with the value would. A value that cannot share such an environment
    /// (`may_own` of `origin`) reaches none of them.
    pub(in crate::ownership) fn drop_stores(
        &mut self,
        value: &Value,
        ty: &Type,
        span: Span,
        temporary: Option<&TypedExpr>,
        origin: Option<&TypedExpr>,
    ) {
        if !self.tracks_stores() || !self.facts.drops_write {
            return;
        }
        let hidden = if self.facts.owned_sinks && self.runs_drop_code(ty) {
            self.drop_hidden(ty)
        } else {
            DropHidden::default()
        };
        let temporary =
            temporary.is_some_and(|expression| !Self::is_place(expression) || !self.is_copy(ty));
        let hides_itself = hidden.itself && temporary;
        if (value.loans.is_empty() && !hides_itself) || !self.value_runs_drop_code(origin, ty, 0) {
            return;
        }
        let parts = origin
            .and_then(|origin| self.parameter_parts(origin))
            .unwrap_or_default();
        let dropping = std::mem::replace(&mut self.dropping, parts);
        self.apply_store(value, value, span);
        self.dropping = dropping;
        let shares =
            (hidden.contents || hides_itself) && origin.is_none_or(|origin| self.may_own(origin));
        if shares && hidden.contents {
            self.drop_hides(value, span);
        }
        if !temporary {
            return;
        }
        let message = if self.drop_borrows_self(ty) && self.has_targets(value) {
            "cannot drop this value here: its Drop.drop stores a borrow of the dropped value in a place that the value shares, and the value is a temporary or is handed to a callee, so the borrow would outlive it"
        } else if shares && hidden.itself {
            "cannot drop this value here: its Drop.drop hands a borrow of the dropped value to a function value that may keep it in a cell that other values share, and the value is a temporary or is handed to a callee, so the borrow would outlive it"
        } else {
            return;
        };
        self.defer(
            error(DiagnosticKind::StoreLocalBorrowThroughReference, message, span).with_help(
                "bind the value with 'let' in a scope that outlives every other owner of the place, or make Drop.drop store owned values only",
            ),
        );
    }

    /// A31: what dropping a value of type `ty` may store in hidden environments (`DropHidden`):
    /// the hidden facts of the `Drop.drop` of each type with a user `Drop` instance that `ty`
    /// stores, or of all of them when `ty` stores a dyn value. `top`, or a call of a function-valued
    /// parameter (a `Drop.drop` has none), may store both. A weak pointer drops nothing of what it
    /// points at (`Type::drops_some`).
    pub(in crate::ownership) fn drop_hidden(&mut self, ty: &Type) -> DropHidden {
        if let Some(known) = self.drop_hidden_types.get(ty) {
            return *known;
        }
        let module = self.module;
        let facts: &CallFacts = self.facts;
        let types = module.types();
        let any = ty.drops_some(&types, |part| matches!(part, Type::Dyn(_)));
        let mut found = DropHidden::default();
        for (dropped, id) in &module.user_drops {
            if !(any || ty.drops_some(&types, |part| part == dropped)) {
                continue;
            }
            let Some(stores) = facts.stores.get(*id) else {
                continue;
            };
            if stores.top || !stores.calls.is_empty() {
                found = DropHidden {
                    contents: true,
                    itself: true,
                };
                break;
            }
            for &(from, part) in &stores.hidden {
                if from != 0 {
                    continue;
                }
                match part {
                    Part::Value => found.itself = true,
                    Part::Contents => found.contents = true,
                }
            }
        }
        self.drop_hidden_types.insert(ty.clone(), found);
        found
    }

    /// A31: stores `stored`, what a dropped value holds, in the hidden environments that its
    /// `Drop.drop` may reach (`drop_stores`, `drop_hides_owner`). Nested stores of the same
    /// loans are left out (`drop_hiding`).
    pub(in crate::ownership) fn drop_hides(&mut self, stored: &Value, span: Span) {
        if self.drop_hiding || stored.loans.is_empty() {
            return;
        }
        self.drop_hiding = true;
        let kept = Value {
            loans: stored.loans.clone(),
            through: stored.through.clone(),
            stored: stored.stored.clone(),
            ..Value::default()
        };
        self.store_hidden(&kept, span);
        self.drop_hiding = false;
    }

    /// A31: the local owner `root`, of type `ty`, now holds `stored` as well (a store into its
    /// cell, an assignment to a field): when its drop may hand what it holds to a function value
    /// that owns the cell that it writes (`drop_hidden`), that goes into the hidden environments
    /// now, since the binding's hook saw only what the owner held then.
    pub(in crate::ownership) fn drop_hides_owner(
        &mut self,
        root: usize,
        ty: &Type,
        stored: &Value,
        span: Span,
    ) {
        if self.drop_hiding
            || stored.loans.is_empty()
            || !self.facts.owned_sinks
            || !self.tracks_stores()
            || !self.facts.drops_write
            || !self.runs_drop_code(ty)
            || !self.drop_hidden(ty).contents
            || self.holds_no_owner(root)
        {
            return;
        }
        self.drop_hides(stored, span);
    }

    /// A31: whether dropping the value of `origin`, of type `ty`, may run code (`drop_runs_code`).
    /// A function value's type does not show its environment, but the expression that makes it
    /// may: a lambda drops its captures, a partial application of a named function the arguments
    /// that it binds (one of a known local also what the local drops), a named function nothing,
    /// and an immutable local bound to such values (`Checker::known`) what they drop. An array,
    /// list, tuple, record or union literal drops what its elements drop, and a record or union
    /// value runs its type's own `Drop.drop`. Any other value counts as its type says.
    pub(in crate::ownership) fn value_runs_drop_code(
        &mut self,
        origin: Option<&TypedExpr>,
        ty: &Type,
        depth: usize,
    ) -> bool {
        if !self.runs_drop_code(ty) {
            return false;
        }
        let Some(origin) = origin.filter(|_| depth <= STORE_SUBSTITUTION_DEPTH) else {
            return true;
        };
        let module = self.module;
        match &origin.kind {
            E::Closure(_, captures) => captures
                .iter()
                .any(|capture| self.value_runs_drop_code(Some(capture), &capture.ty, depth + 1)),
            E::Function(crate::check::FunctionRef::User(_)) | E::GenericFunction(..) => false,
            E::Call(callee, bound)
                if direct_callee(callee)
                    .is_some_and(|id| bound.len() < module.functions[id].parameters.len()) =>
            {
                bound
                    .iter()
                    .any(|value| self.value_runs_drop_code(Some(value), &value.ty, depth + 1))
            }
            // A partial application of a known local (`chosen (ref p2)` after `let chosen =
            // cross`) drops a copy of the local's function value and the arguments that it binds.
            E::Call(callee, bound)
                if matches!(&callee.kind, E::Local(id)
                    if partial_heads(module, &self.known, *id, bound.len())) =>
            {
                self.value_runs_drop_code(Some(callee), &callee.ty, depth + 1)
                    || bound
                        .iter()
                        .any(|value| self.value_runs_drop_code(Some(value), &value.ty, depth + 1))
            }
            // A literal drops its elements, and a record or union value its own `Drop.drop` when
            // its type has one: `Ctx { buf: ref mut arr, cb: \() -> String.len nr }` drops a
            // reference and a lambda that captured one, which run nothing.
            E::Array(elements) | E::List(elements) | E::Tuple(elements) => elements
                .iter()
                .any(|value| self.value_runs_drop_code(Some(value), &value.ty, depth + 1)),
            E::Record(fields) => {
                self.has_own_drop(ty)
                    || fields.iter().any(|(_, value)| {
                        self.value_runs_drop_code(Some(value), &value.ty, depth + 1)
                    })
            }
            E::Construct { payload, .. } => {
                self.has_own_drop(ty)
                    || payload.as_deref().is_some_and(|value| {
                        self.value_runs_drop_code(Some(value), &value.ty, depth + 1)
                    })
            }
            // A choice is the value of one of its branches or arms (`if n < 0 then cross (ref p2)
            // else cross3 (ref p3)`), and a block's value that of its result: its bindings are
            // dropped where it ends.
            E::If {
                then_branch,
                else_branch,
                ..
            } => {
                self.value_runs_drop_code(Some(then_branch), &then_branch.ty, depth + 1)
                    || self.value_runs_drop_code(Some(else_branch), &else_branch.ty, depth + 1)
            }
            E::Match(m) => m
                .arms
                .iter()
                .any(|arm| self.value_runs_drop_code(Some(&arm.body), &arm.body.ty, depth + 1)),
            E::Block { result, .. } => {
                self.value_runs_drop_code(Some(result), &result.ty, depth + 1)
            }
            E::Local(id) if self.known.contains_key(id) => {
                let shown = self.known[id].clone();
                shown
                    .into_iter()
                    .any(|value| self.value_runs_drop_code(Some(value), &value.ty, depth + 1))
            }
            // An immutable local runs what its binding runs, unless it reaches a cell, whose
            // contents may change after it is bound.
            E::Local(id) if self.bound.contains_key(id) && !self.reaches_cell(ty) => {
                let value = self.bound[id];
                self.value_runs_drop_code(Some(value), &value.ty, depth + 1)
            }
            _ => true,
        }
    }

    /// A31/A34 (`fvdrop`): parameter indices whose parts (plus drop-inert values) completely
    /// compose `expression`, when `expression`'s own type has no user `Drop` (`!has_own_drop`).
    /// Covers immutable non-reference and edition-2027 read-by-default parameters, match/lambda
    /// pattern aliases, immutable local bindings of parameter parts, fields/elements, and
    /// record/union/tuple/array/list literals.
    pub(in crate::ownership) fn parameter_parts(
        &mut self,
        expression: &TypedExpr,
    ) -> Option<BTreeSet<usize>> {
        match &expression.kind {
            E::Local(id) => {
                if let Some(&index) = self.parameter_roots.get(&(usize::MAX - *id)) {
                    let local = self.declarations.get(id)?;
                    let allowed = !local.mutable
                        && (!matches!(local.ty, Type::Reference(..))
                            || self.read_by_default.get(index) == Some(&true));
                    return allowed.then(|| BTreeSet::from([index]));
                }
                if let Some(parts) = self.local_param_parts.get(id) {
                    return Some(parts.clone());
                }
                if let Some(places) = self.state.aliases.get(id)
                    && !places.is_empty()
                {
                    let mut found = BTreeSet::new();
                    for (place, _) in places {
                        let param_info = self
                            .parameter_roots
                            .get(&(usize::MAX - place.root))
                            .map(|&index| (place.root, index))
                            .or_else(|| {
                                self.parameter_roots
                                    .get(&place.root)
                                    .map(|&index| (usize::MAX - place.root, index))
                            });
                        if let Some((local_id, index)) = param_info
                            && let Some(local) = self.declarations.get(&local_id)
                            && !local.mutable
                            && (!matches!(local.ty, Type::Reference(..))
                                || self.read_by_default.get(index) == Some(&true))
                        {
                            found.insert(index);
                        } else {
                            let parts = self.local_param_parts.get(&place.root)?;
                            found.extend(parts.iter().copied());
                        }
                    }
                    return (!found.is_empty()).then_some(found);
                }
                None
            }
            E::BorrowOperand(inner) | E::Dereference(inner) => self.parameter_parts(inner),
            E::Field(base, _) => {
                if let E::Local(id) = &base.kind
                    && let Some(&index) = self.parameter_roots.get(&(usize::MAX - *id))
                    && self.read_by_default.get(index) == Some(&true)
                {
                    return Some(BTreeSet::from([index]));
                }
                if !matches!(base.ty, Type::Reference(..)) {
                    self.parameter_parts(base)
                } else {
                    None
                }
            }
            E::Index(base, _)
                if matches!(
                    base.ty,
                    Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::FixedArray(..)
                ) =>
            {
                self.parameter_parts(base)
            }
            E::Record(fields) if !self.has_own_drop(&expression.ty) => {
                let mut found = BTreeSet::new();
                for (_, value) in fields {
                    if !self.value_runs_drop_code(Some(value), &value.ty, 0) {
                        continue;
                    }
                    found.extend(self.parameter_parts(value)?);
                }
                (!found.is_empty()).then_some(found)
            }
            E::Construct { payload, .. } if !self.has_own_drop(&expression.ty) => {
                let Some(value) = payload else {
                    return None;
                };
                if !self.value_runs_drop_code(Some(value), &value.ty, 0) {
                    return None;
                }
                self.parameter_parts(value)
            }
            E::Tuple(elements) | E::Array(elements) | E::List(elements) => {
                let mut found = BTreeSet::new();
                for element in elements {
                    if !self.value_runs_drop_code(Some(element), &element.ty, 0) {
                        continue;
                    }
                    found.extend(self.parameter_parts(element)?);
                }
                (!found.is_empty()).then_some(found)
            }
            _ => None,
        }
    }

    /// A34 (`sharetype`): whether `expression` constructs a fresh value that cannot contain any
    /// pre-existing `Rc`/`Arc` block shared with another local of the body. Conservative on
    /// `dyn`, type parameters, parameter reads, cell/lock reads, `Rc.share`/`Arc.share`, and
    /// calls whose return type reaches a shared block or `dyn`.
    pub(in crate::ownership) fn is_fresh_non_shared(&self, expression: &TypedExpr) -> bool {
        let types = self.module.types();
        let ty_hides_or_shares = |ty: &Type| {
            types.reaches(ty, |part| {
                matches!(
                    part,
                    Type::Shared(
                        _,
                        crate::check::SharedKind::Rc | crate::check::SharedKind::Arc
                    ) | Type::Dyn(_)
                        | Type::Variable(_)
                        | Type::Infer(_)
                )
            })
        };
        match &expression.kind {
            E::Int(_)
            | E::Float(_)
            | E::Rational(_)
            | E::String(_)
            | E::ByteString(_)
            | E::Bool(_)
            | E::Unit
            | E::Error
            | E::GenericInteger(..)
            | E::GenericFloat(_)
            | E::ConstParam(_)
            | E::Static(_)
            | E::CaseConstructor { .. } => true,
            E::Local(id) => {
                self.fresh_locals.contains(id)
                    || self
                        .declarations
                        .get(id)
                        .is_some_and(|local| !ty_hides_or_shares(&local.ty))
            }
            E::Record(fields) => fields.iter().all(|(_, v)| self.is_fresh_non_shared(v)),
            E::Construct { payload, .. } => {
                payload.as_ref().is_none_or(|p| self.is_fresh_non_shared(p))
            }
            E::Tuple(items) | E::Array(items) | E::List(items) => {
                items.iter().all(|item| self.is_fresh_non_shared(item))
            }
            E::Call(callee, arguments) => {
                if matches!(
                    self.builtin_called(callee),
                    Some(crate::check::Builtin::RcNew | crate::check::Builtin::ArcNew)
                ) && arguments.len() == 1
                {
                    return self.is_fresh_non_shared(&arguments[0]);
                }
                !ty_hides_or_shares(&expression.ty)
            }
            _ => !ty_hides_or_shares(&expression.ty),
        }
    }

    /// A31: whether the record or union type `ty` has a user `Drop` instance of its own (with any
    /// type arguments), which dropping a value of it runs.
    pub(in crate::ownership) fn has_own_drop(&self, ty: &Type) -> bool {
        self.module
            .user_drops
            .keys()
            .any(|dropped| match (dropped, ty) {
                (Type::Record(a, _), Type::Record(b, _))
                | (Type::Union(a, _), Type::Union(b, _)) => a == b,
                _ => dropped == ty,
            })
    }

    /// A31: whether dropping a value of type `ty` may run a `Drop.drop` whose facts store a
    /// borrow of the dropped value itself (its parameter's own loan, `Part::Value`), or anything
    /// (`top`): that of a type with a user `Drop` instance that `ty` stores (not through a weak
    /// pointer, `Type::drops_some`), or any of them when `ty` stores a dyn value, whose stored type
    /// it does not show.
    pub(in crate::ownership) fn drop_borrows_self(&mut self, ty: &Type) -> bool {
        let module = self.module;
        let facts: &CallFacts = self.facts;
        let types = module.types();
        let keeps = |id: usize| {
            facts.stores.get(id).is_some_and(|stores| {
                stores.top
                    || stores
                        .stores
                        .iter()
                        .any(|(from, part, _)| *from == 0 && *part == Part::Value)
                    || stores.hidden.contains(&(0, Part::Value))
                    || stores.calls.iter().any(|call| {
                        call.arguments
                            .iter()
                            .any(|source| source.parameters.contains(&(0, Part::Value)))
                    })
            })
        };
        let any = ty.drops_some(&types, |part| matches!(part, Type::Dyn(_)));
        module.user_drops.iter().any(|(dropped, id)| {
            keeps(*id) && (any || ty.drops_some(&types, |part| part == dropped))
        })
    }

    /// A31: the local `id` of type `ty` was bound to a value whose `Drop.drop` may store a borrow
    /// of the dropped value itself (`drop_borrows_self`): a borrow of the local goes where the
    /// value's own target loans reach, so that a place that keeps it cannot outlive the local.
    /// A `Drop.drop` that may hand a borrow of the dropped value to a function value that owns the
    /// cell that it writes (`DropHidden::itself`) puts the borrow of the local in the hidden
    /// environments (`store_hidden`), unless the local cannot share one (`holds_no_owner`).
    pub(in crate::ownership) fn drop_keeps_self(&mut self, id: usize, ty: &Type, span: Span) {
        if !self.tracks_stores() || !self.facts.drops_write || !self.runs_drop_code(ty) {
            return;
        }
        let Some((_, value)) = self.state.locals.get(&id) else {
            return;
        };
        let value = value.clone();
        let targets =
            !value.loans.is_empty() && self.drop_borrows_self(ty) && self.has_targets(&value);
        let hidden =
            self.facts.owned_sinks && self.drop_hidden(ty).itself && !self.holds_no_owner(id);
        if !targets && !hidden {
            return;
        }
        let loan = self.loan(
            Place {
                root: id,
                fields: Vec::new(),
                through_drop: false,
                non_record_step: false,
                element_step: false,
            },
            false,
            BTreeSet::new(),
            span,
        );
        let stored = Value {
            loans: BTreeSet::from([loan]),
            ..Value::default()
        };
        if targets {
            self.apply_store(&stored, &value, span);
        }
        if hidden {
            // The local itself does not keep a borrow of itself.
            self.store_hidden_except(&stored, span, Some(id));
        }
    }

    /// Starts `dropped` with the parameters' loans: a parameter whose type may run code when it is
    /// dropped, or that reaches through an exclusive reference a value whose type may (the body
    /// can replace it, `deref target = value`, and so drop it), may be dropped in the body.
    pub(in crate::ownership) fn collect_drops(&mut self) {
        let types = self.module.types();
        let mut dropped = BTreeSet::new();
        let locals = self
            .state
            .locals
            .values()
            .filter(|_| self.facts.lending.drops_store);
        for (local, value) in locals {
            if !value.loans.is_empty()
                && (drop_runs_code(&local.ty, &types)
                    || (local.ty.reaches_exclusive(&types)
                        && types.reaches(&local.ty, |part| part.runs_on_drop(&types))))
            {
                dropped.extend(&value.loans);
            }
        }
        self.dropped = Some(dropped);
    }

    /// Whether a call of `Rc.share` or its kin may read through the borrow of its owner: the body
    /// lends no way to write and hands no value to code that the analysis does not see
    /// (`body_lends_mutable`), and drops no value that holds loans and may run code when it is
    /// dropped (`drops_stop_reads`).
    pub(in crate::ownership) fn may_read_through(&mut self) -> bool {
        let allowed = !self.drops_stop_reads && !self.body_lends_mutable();
        self.read_through_used |= allowed;
        allowed
    }

    /// Records an ownership event of the variable at `root` (G26 phase 5).
    pub(in crate::ownership) fn event(
        &mut self,
        root: usize,
        kind: EventKind,
        span: Span,
        moved: Option<&Type>,
    ) {
        if self.events.is_none() || is_static_root(root) {
            return;
        }
        let id = if self.external.contains(&root) {
            usize::MAX - root
        } else {
            root
        };
        let Some(local) = self.declarations.get(&id) else {
            return;
        };
        // A variable that the compiler generated is no variable of the source.
        if local.provenance != crate::syntax::Provenance::User || local.name.starts_with('$') {
            return;
        }
        let var = local.name.clone();
        if let Some(events) = self.events.as_deref_mut() {
            events.push(OwnershipEvent {
                var,
                kind,
                to: None,
                span,
                moved: moved.cloned(),
            });
        }
    }

    /// A borrow event: a borrow of a variable itself, or a reborrow through a reference.
    pub(in crate::ownership) fn borrow_event(
        &mut self,
        place: &Place,
        direct: bool,
        mutable: bool,
        span: Span,
    ) {
        let kind = match (direct, mutable) {
            (false, _) => EventKind::Reborrow,
            (true, false) => EventKind::Borrow,
            (true, true) => EventKind::BorrowMut,
        };
        self.event(place.root, kind, span, None);
    }

    /// `drop` events at `end` for the locals `ids` that are dropped there: declared in the source,
    /// needing a drop, and not moved (in part or whole) on the way.
    pub(in crate::ownership) fn drop_events(&mut self, ids: &[usize], end: Span) {
        let types = self.module.types();
        for &id in ids {
            let Some(local) = self.declarations.get(&id).copied() else {
                continue;
            };
            if local.provenance != crate::syntax::Provenance::User
                || !local.ty.needs_drop(&types)
                || self.state.moved.keys().any(|place| place.root == id)
            {
                continue;
            }
            if let Some(events) = self.events.as_deref_mut() {
                events.push(OwnershipEvent {
                    var: local.name.clone(),
                    kind: EventKind::Drop,
                    to: None,
                    span: end,
                    moved: None,
                });
            }
        }
    }

    /// Gives the events of an argument at `span`, recorded from `mark` on, the callee as target.
    pub(in crate::ownership) fn event_targets(
        &mut self,
        mark: usize,
        span: Span,
        callee: &TypedExpr,
    ) {
        let Some(events) = self.events.as_deref_mut() else {
            return;
        };
        let target = match &callee.kind {
            E::Function(crate::check::FunctionRef::User(id)) | E::GenericFunction(id, _) => {
                EventTarget::User(*id)
            }
            E::Function(crate::check::FunctionRef::Builtin(instance)) => {
                EventTarget::Builtin(instance.builtin)
            }
            E::Method(m) => EventTarget::Method(m.0, m.1),
            _ => return,
        };
        for event in events.iter_mut().skip(mark) {
            if event.span == span && event.to.is_none() {
                event.to = Some(target.clone());
            }
        }
    }

    pub(in crate::ownership) fn eval_block(
        &mut self,
        expression: &TypedExpr,
        live: &BTreeSet<usize>,
    ) -> Result<Value, Diagnostic> {
        let E::Block {
            bindings,
            result: tail,
        } = &expression.kind
        else {
            unreachable!("eval dispatches blocks here")
        };
        let tail_bound = self.tail_bound;
        // A53: only locals already in scope before this block can remain live after it; an
        // enclosing `uses` walk (such as `entry_result`'s wrapper call around top-level code)
        // visits inner bindings too and must not keep their borrows alive past their last use.
        let live: BTreeSet<_> = live
            .iter()
            .copied()
            .filter(|id| self.state.locals.contains_key(id))
            .collect();
        let mut future = BTreeMap::new();
        count_uses(tail, &mut future);
        for (_, value) in bindings {
            count_uses(value, &mut future);
        }
        let killed_after: Option<Vec<Vec<usize>>> =
            if self.loop_flows.is_empty() && self.try_flows.is_empty() {
                let mut assigned = BTreeSet::new();
                for (_, value) in bindings {
                    collect_whole_assigns(value, &mut assigned);
                }
                if assigned.is_empty() {
                    None
                } else {
                    let mut cur = live.clone();
                    live_before(self.module, tail, &mut cur);
                    let mut killed = vec![Vec::new(); bindings.len()];
                    for (index, (local, value)) in bindings.iter().enumerate().rev() {
                        killed[index] = assigned
                            .iter()
                            .copied()
                            .filter(|id| !cur.contains(id))
                            .collect();
                        cur.remove(&local.id);
                        live_before(self.module, value, &mut cur);
                    }
                    Some(killed)
                }
            } else {
                None
            };
        let compound_block_meta = self
            .module
            .compound_assigns
            .blocks
            .get(&(
                expression.span.source,
                expression.span.start,
                expression.span.end,
            ))
            .cloned();
        let compound_mut_base = compound_block_meta.as_ref().and_then(|_| {
            bindings
                .iter()
                .find_map(|(loc, val)| {
                    if loc.name.starts_with("$compound.win.")
                        && let E::Call(_, args) = &val.kind
                    {
                        args.get(1)
                    } else {
                        None
                    }
                })
                .or_else(|| match &tail.kind {
                    E::Call(_, args) => args.get(2),
                    _ => None,
                })
        });
        let mut ids = BTreeSet::new();
        for (binding_index, (local, value)) in bindings.iter().enumerate() {
            let mut current = live.clone();
            current.extend(future.keys().copied());
            if let Some(killed) = killed_after.as_ref().map(|v| &v[binding_index]) {
                for id in killed {
                    current.remove(id);
                }
            }
            let is_compound_key = local.name.starts_with("$compound.key.");
            let is_compound_rhs = local.name.starts_with("$compound.rhs.");
            let is_compound_idx = local.name.starts_with("$compound.idx.");
            let binding_guard = if (is_compound_key || is_compound_rhs)
                && let (Some(base_arg), Some((op, base_span, base_name, _))) =
                    (compound_mut_base, &compound_block_meta)
            {
                let guard_help = is_compound_rhs.then(|| {
                    format!(
                        "the right side of '{}' cannot change {}; compute it into a 'let' first",
                        op.compound_symbol(),
                        base_name
                            .as_deref()
                            .map_or_else(|| "the target".to_owned(), |n| format!("'{n}'"))
                    )
                });
                self.exclusive_base_guard(base_arg, &current, *base_span, guard_help.as_deref())?
            } else if is_compound_idx
                && let E::Assign(assign_place, _) = &tail.kind
                && let Some(idx_base) = Self::find_compound_idx_base(assign_place, local.id)
            {
                let places = self.place(idx_base, &current)?;
                let mut guard = Value::default();
                for (place, via) in &places {
                    self.access(place, via, Use::Borrow, idx_base.span)?;
                    guard
                        .loans
                        .insert(self.loan(place.clone(), false, via.clone(), idx_base.span));
                }
                Some(guard)
            } else {
                None
            };
            if let Some(guard) = &binding_guard {
                self.held.push(guard.clone());
            }
            let mut consumed = BTreeMap::new();
            count_uses(value, &mut consumed);
            for (id, count) in consumed {
                let remaining = future.get_mut(&id).unwrap();
                *remaining -= count;
                if *remaining == 0 {
                    future.remove(&id);
                }
            }
            let mut after = live.clone();
            after.extend(future.keys().copied());
            if let Some(killed) = killed_after.as_ref().map(|v| &v[binding_index]) {
                for id in killed {
                    after.remove(id);
                }
            }
            let loan_mark = self.loans.len();
            // A31: the drops of the temporaries of the bound value are reported at the binding.
            let mark = self.hidden_log.len();
            let is_contract_result = local.name == "$contract.result"
                && local.provenance == crate::syntax::Provenance::Generated;
            let outer_return_flow = is_contract_result.then(|| {
                let outer_locals = self.state.locals.keys().copied().collect();
                std::mem::replace(
                    &mut self.return_flow,
                    control::ReturnFlow {
                        locals: outer_locals,
                        exits: Vec::new(),
                    },
                )
            });
            let site = self.drop_site.replace(local.span);
            self.bound_next = true;
            self.stmt_temps.push(Vec::new());
            let value_result = self.eval(value, Use::Consume, &after);
            let init_temps = self.stmt_temps.pop().unwrap_or_default();
            self.drop_site = site;
            let inner_exits = outer_return_flow
                .map(|outer| std::mem::replace(&mut self.return_flow, outer).exits);
            if binding_guard.is_some() {
                self.held.pop();
            }
            let mut value_result = value_result?;
            if let Some(exits) = inner_exits {
                if self.reachable {
                    self.absorb_hidden(mark, &mut value_result, &local.ty, Some(value));
                } else {
                    value_result = Value::empty_join();
                }
                for (edge_state, edge_val, _) in exits {
                    self.merge_reachable(&edge_state, true);
                    join(&mut value_result, edge_val);
                }
            }
            if is_compound_rhs && let Some((_, _, _, Some(overlap_help))) = &compound_block_meta {
                for lid in loan_mark..self.loans.len() {
                    self.compound_guard_help
                        .entry(lid)
                        .or_insert_with(|| overlap_help.clone());
                }
            }
            // G86: a conflict with the reborrow that pins an index target in front of its key.
            if local.name.starts_with("$index.pin.") {
                for lid in loan_mark..self.loans.len() {
                    self.compound_guard_help.entry(lid).or_insert_with(|| {
                        "the index target is fixed before its key, which assigns the reference that the target is read through or a value that holds it; compute the key into a 'let' first".to_owned()
                    });
                }
            }
            // A31: an immutable local bound to a reference that points at its loans' places.
            self.note_pointing(local, value, &value_result);
            if !is_contract_result {
                self.absorb_hidden(mark, &mut value_result, &local.ty, Some(value));
            }
            self.drop_stores(&value_result, &local.ty, local.span, None, Some(value));
            let bound_escape = (local.provenance == crate::syntax::Provenance::User
                && local.name != "_")
                .then(|| value_result.clone());
            self.state
                .locals
                .insert(local.id, (self.declarations[&local.id], value_result));
            self.state.cleared.remove(&local.id);
            if !local.mutable {
                if let Some(parts) = self.parameter_parts(value) {
                    self.local_param_parts.insert(local.id, parts);
                }
                if self.is_fresh_non_shared(value) {
                    self.fresh_locals.insert(local.id);
                }
            }
            self.note_block_share(local.id, value);
            self.state.moved.retain(|place, _| place.root != local.id);
            self.state.moved_always.remove(&local.id);
            self.state
                .generic_moves
                .retain(|place, _| place.root != local.id);
            self.note_binding(local.id);
            ids.insert(local.id);
            self.drop_keeps_self(local.id, &local.ty, local.span);
            let mut keep = live.clone();
            keep.extend(future.keys().copied());
            if let Some(killed) = killed_after.as_ref().map(|v| &v[binding_index]) {
                for id in killed {
                    keep.remove(id);
                }
            }
            self.keep_for_drop(&mut keep);
            self.retain_live_loans(&keep);
            if self.reachable {
                self.finish_stmt_temps(&init_temps, bound_escape.as_ref(), local.span)?;
            } else {
                self.discard_stmt_temps(&init_temps);
            }
        }
        self.bound_next = tail_bound;
        self.stmt_temps.push(Vec::new());
        let result = self.eval(tail, Use::Consume, &live);
        let tail_temps = self.stmt_temps.pop().unwrap_or_default();
        let result = result?;
        if self.reachable {
            self.finish_stmt_temps(&tail_temps, Some(&result), tail.span)?;
        } else {
            self.discard_stmt_temps(&tail_temps);
        }
        for id in &result.loans {
            if ids.contains(&self.loans[*id].place.root)
                && !self.reported.contains(&self.loans[*id].place.root)
            {
                return Err(self
                    .escape(
                        *id,
                        tail.span,
                        "'{name}' is declared here and dropped at the end of this block",
                        Diagnostic::of(
                            DiagnosticKind::BorrowOutlivesBlock,
                            "borrowed value does not live long enough to leave this block",
                            tail.span,
                        ),
                    )
                    .with_help(
                        "return the value itself instead of a reference to it, or declare it in an outer scope",
                    ));
            }
        }
        // A31: a borrow of the block of an outer `Rc` or `Arc` owner taken through a share of the
        // block that this block drops (`same_block_loan`) points into the block, which the outer
        // owner keeps: the drop order of the block's parts decides it.
        let groups = self.block_groups();
        let mut block_parts: Vec<(usize, usize)> = Vec::new();
        for (id, (_, value)) in &self.state.locals {
            if ids.contains(id) {
                continue;
            }
            for loan in &value.loans {
                let root = self.loans[*loan].place.root;
                if ids.contains(&root)
                    && !self.reported.contains(&root)
                    && self.same_block_loan(&groups, *loan, *id)
                {
                    block_parts.push((*id, *loan));
                }
            }
        }
        for (id, loan) in block_parts {
            let Some((holder, _)) = self.state.locals.get(&id) else {
                continue;
            };
            let holder: &'a Local = holder;
            let ty = holder.ty.clone();
            if self.loans[loan].share || !self.drop_reads_cached(&ty) {
                continue;
            }
            let fields = self.loans[loan].place.fields.clone();
            let proven = self.ordered_loans.contains(&loan);
            let borrowed = Borrowed::Part {
                fields: &fields,
                proven,
            };
            if self.borrow_dropped_first(DropSlot::Unknown, Some(&ty), borrowed) {
                return Err(self.self_borrow_error(holder, loan, expression.span));
            }
        }
        for (id, (_, value)) in &self.state.locals {
            if !ids.contains(id)
                && let Some(loan) = value.loans.iter().find(|loan| {
                    ids.contains(&self.loans[**loan].place.root)
                        && !self.reported.contains(&self.loans[**loan].place.root)
                        && !self.same_block_loan(&groups, **loan, *id)
                })
            {
                return Err(self
                    .escape(
                        *loan,
                        expression.span,
                        "'{name}' is declared here and dropped at the end of this block",
                        error(DiagnosticKind::AssignmentExtendsBorrow,
                            "assignment lets a reference outlive its owner",
                            expression.span,
                        ),
                    )
                    .with_help(
                        "declare the owner before the variable that keeps the reference, in the same block or an outer one",
                    ));
            }
        }
        self.check_drop_order(bindings, expression.span)?;
        if self.events.is_some() {
            let end = Span {
                start: expression.span.end,
                ..expression.span
            };
            let ids: Vec<usize> = ids.iter().copied().collect();
            self.drop_events(&ids, end);
        }
        for id in ids {
            self.state.locals.remove(&id);
        }
        Ok(result)
    }

    /// A31: the locals of a block are dropped at its end in the reverse order of their
    /// declarations, so a value whose drop may run a user `Drop.drop` (`drop_reads`) must not hold
    /// a borrow of a local declared after it in the same block: that local is gone when the
    /// `Drop.drop` runs and may read the borrow (`holder = Caller { f: \() -> String.len t }`
    /// with `holder` declared before the string). The check looks at what each local holds when
    /// the block ends, however it got there: an assignment, a write in place, a lock's callback, or
    /// a store in a hidden environment. A value moved away whole on every path is not dropped
    /// here; one that only some path moved is (`State::moved_always`). A local that holds a
    /// borrow of a part of itself is checked too, against the drop order of its own parts
    /// (`self_borrow_dropped_first`), so one local is enough.
    pub(in crate::ownership) fn eval_root(
        &mut self,
        body: &TypedExpr,
    ) -> Result<Value, Diagnostic> {
        self.eval_scoped(body, Use::Consume, &BTreeSet::new())
    }

    pub(in crate::ownership) fn eval_scoped(
        &mut self,
        expression: &TypedExpr,
        usage: Use,
        live: &BTreeSet<usize>,
    ) -> Result<Value, Diagnostic> {
        self.stmt_temps.push(Vec::new());
        let result = self.eval(expression, usage, live);
        let temps = self.stmt_temps.pop().unwrap_or_default();
        let result = result?;
        if self.reachable {
            self.finish_stmt_temps(&temps, Some(&result), expression.span)?;
        } else {
            self.discard_stmt_temps(&temps);
        }
        Ok(result)
    }

    pub(in crate::ownership) fn discard_stmt_temps(&mut self, temps: &[usize]) {
        if temps.is_empty() {
            return;
        }
        let ids: BTreeSet<usize> = temps.iter().copied().collect();
        for id in &ids {
            self.state.locals.remove(id);
            self.state.aliases.remove(id);
        }
        self.state
            .moved
            .retain(|place, _| !ids.contains(&place.root));
        self.state.moved_always.retain(|id| !ids.contains(id));
        self.state
            .generic_moves
            .retain(|place, _| !ids.contains(&place.root));
    }

    pub(in crate::ownership) fn finish_stmt_temps(
        &mut self,
        temps: &[usize],
        escaping_value: Option<&Value>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if temps.is_empty() {
            return Ok(());
        }
        let ids: BTreeSet<usize> = temps.iter().copied().collect();
        if let Some(val) = escaping_value
            && let Some(&loan) = val.loans.iter().find(|loan| {
                ids.contains(&self.loans[**loan].place.root)
                    && !self.reported.contains(&self.loans[**loan].place.root)
            })
        {
            return Err(self
                .escape(
                    loan,
                    span,
                    "'{name}' is dropped at the end of this statement",
                    Diagnostic::of(
                        DiagnosticKind::BorrowOfTemporary,
                        "temporary value borrowed with 'ref' does not live beyond this statement; bind it with 'let' first",
                        span,
                    ),
                )
                .with_help(
                    "bind the temporary value with 'let' before borrowing it, or return an owned value instead",
                ));
        }
        let groups = self.block_groups();
        let mut block_parts: Vec<(usize, usize)> = Vec::new();
        for (id, (_, value)) in &self.state.locals {
            if ids.contains(id) {
                continue;
            }
            for loan in &value.loans {
                let root = self.loans[*loan].place.root;
                if ids.contains(&root)
                    && !self.reported.contains(&root)
                    && self.same_block_loan(&groups, *loan, *id)
                {
                    block_parts.push((*id, *loan));
                }
            }
        }
        for (id, loan) in block_parts {
            let Some((holder, _)) = self.state.locals.get(&id) else {
                continue;
            };
            let holder: &'a Local = holder;
            let ty = holder.ty.clone();
            if self.loans[loan].share || !self.drop_reads_cached(&ty) {
                continue;
            }
            let fields = self.loans[loan].place.fields.clone();
            let proven = self.ordered_loans.contains(&loan);
            let borrowed = Borrowed::Part {
                fields: &fields,
                proven,
            };
            if self.borrow_dropped_first(DropSlot::Unknown, Some(&ty), borrowed) {
                return Err(self.self_borrow_error(holder, loan, span));
            }
        }
        for (id, (_, value)) in &self.state.locals {
            if !ids.contains(id)
                && let Some(loan) = value.loans.iter().find(|loan| {
                    ids.contains(&self.loans[**loan].place.root)
                        && !self.reported.contains(&self.loans[**loan].place.root)
                        && !self.same_block_loan(&groups, **loan, *id)
                })
            {
                return Err(self
                    .escape(
                        *loan,
                        span,
                        "'{name}' is dropped at the end of this statement",
                        error(
                            DiagnosticKind::AssignmentExtendsBorrow,
                            "assignment lets a reference to a temporary value outlive this statement",
                            span,
                        ),
                    )
                    .with_help(
                        "bind the borrowed value with 'let' in a scope that outlives the variable keeping the reference",
                    ));
            }
        }
        if !self.module.user_drops.is_empty() {
            self.check_drop_order_of(temps, span)?;
        }
        self.discard_stmt_temps(temps);
        Ok(())
    }

    pub(in crate::ownership) fn check_drop_order(
        &mut self,
        bindings: &[(Local, TypedExpr)],
        span: Span,
    ) -> Result<(), Diagnostic> {
        if self.module.user_drops.is_empty() || bindings.is_empty() {
            return Ok(());
        }
        let order: Vec<usize> = bindings.iter().map(|(local, _)| local.id).collect();
        self.check_drop_order_of(&order, span)
    }

    /// A31: `check_drop_order` for the parameters of a body, which are dropped when the body ends
    /// (after its locals) in the reverse order of their declarations: in `fn keep mut c s`, `s` is
    /// gone when the `Drop.drop` of `c` runs. A parameter that the body does not own (a `ref`
    /// parameter, or a read parameter of edition 2027) is a reference, whose drop runs nothing,
    /// and a borrow of one has the root of the caller's data, which outlives the call.
    pub(in crate::ownership) fn check_parameter_drop_order(
        &mut self,
        parameters: impl Iterator<Item = &'a Local>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if self.module.user_drops.is_empty() {
            return Ok(());
        }
        let order: Vec<usize> = parameters.map(|parameter| parameter.id).collect();
        if order.is_empty() {
            return Ok(());
        }
        self.check_drop_order_of(&order, span)
    }

    /// A31: `check_drop_order` where a `break` or `continue` (or an exception that a `try`
    /// handles) leaves the scopes of `locals` at `span`: they are dropped there in the reverse
    /// order of their bindings (`binding_order`; the locals of the scopes that the jump leaves
    /// form a stack), whatever the code after the jump puts into them.
    pub(in crate::ownership) fn check_exit_drop_order(
        &mut self,
        locals: &BTreeSet<usize>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if self.module.user_drops.is_empty() || locals.is_empty() {
            return Ok(());
        }
        let mut order: Vec<(usize, usize)> = locals
            .iter()
            .filter_map(|id| self.binding_order.get(id).map(|at| (*at, *id)))
            .collect();
        order.sort_unstable();
        let order: Vec<usize> = order.into_iter().map(|(_, id)| id).collect();
        self.check_drop_order_of(&order, span)
    }

    /// A31: records that the local `id` is bound now (`binding_order`).
    pub(in crate::ownership) fn note_binding(&mut self, id: usize) {
        self.binding_order.insert(id, self.next_binding);
        self.next_binding += 1;
    }

    /// A31: the drop-order test of `check_drop_order` for the locals `order`, in the order of
    /// their declarations (or bindings), which are dropped in the reverse order at `span`: the
    /// drop-order rule (`borrow_dropped_first`) for each local that is dropped here, with the
    /// locals of `order` as `DropSlot::Scoped` by their positions, against each borrow that it
    /// keeps of one of them or of a part of itself.
    pub(in crate::ownership) fn check_drop_order_of(
        &mut self,
        order: &[usize],
        span: Span,
    ) -> Result<(), Diagnostic> {
        // The position of each local in the order of the declarations.
        let positions: BTreeMap<usize, usize> =
            order.iter().enumerate().map(|(at, id)| (*id, at)).collect();
        let moved = self.moved_always();
        let groups = self.block_groups();
        for (at, id) in order.iter().enumerate() {
            let Some((holder, value)) = self.state.locals.get(id) else {
                continue;
            };
            let holder: &'a Local = holder;
            if value.loans.is_empty() || moved.contains(id) {
                continue;
            }
            // Every borrow that the rule counts needs a holder whose drop may read one (a part
            // that may read is a part of the holder's stored parts): the common case stops here.
            let ty = holder.ty.clone();
            if !self.drop_reads_cached(&ty) {
                continue;
            }
            let Some((_, cur_val)) = self.state.locals.get(id) else {
                continue;
            };
            let held_excl: BTreeSet<usize> = cur_val
                .loans
                .iter()
                .copied()
                .filter(|&l| self.loans[l].mutable && !cur_val.through.contains(&l))
                .collect();
            if !held_excl.is_empty() {
                let reborrow_conflict = self
                    .state
                    .locals
                    .iter()
                    .filter(|(other_id, _)| {
                        *other_id != id
                            && !moved.contains(other_id)
                            && positions.get(other_id).is_none_or(|&pos| pos < at)
                    })
                    .flat_map(|(_, (_, v))| v.loans.iter().copied())
                    .find(|&reb| {
                        self.loans[reb].mutable && self.reborrows_stored_exclusive(reb, &held_excl)
                    });
                if let Some(reb) = reborrow_conflict {
                    return Err(self.conflict(reb, span));
                }
            }
            // A share of the block of a local owner holds what the block holds, and a borrow of a
            // local is read through: the holder may read what that local holds now.
            let Some((_, value)) = self.state.locals.get(id) else {
                continue;
            };
            let held = self.expand_shares_read(value, *id);
            let slot = DropSlot::Scoped(at);
            let later = held.iter().copied().find(|loan| {
                let root = self.loans[*loan].place.root;
                root != *id
                    && !self.reported.contains(&root)
                    && !self.same_block_loan(&groups, *loan, *id)
                    && positions.get(&root).is_some_and(|position| {
                        // A34 (`rcgetowner`): a borrow of a part inside an `Rc`/`Arc` block stays
                        // valid as long as any live, never-moved owner of the same shared block
                        // group in this scope outlives `holder` (was declared before `holder`).
                        let effective = if !self.loans[*loan].share
                            && !self.loans[*loan].place.fields.is_empty()
                            && self.state.locals.get(&root).is_some_and(|(local, _)| {
                                matches!(
                                    local.ty,
                                    Type::Shared(
                                        _,
                                        crate::check::SharedKind::Rc
                                            | crate::check::SharedKind::Arc
                                    )
                                )
                            }) {
                            groups
                                .get(&root)
                                .and_then(|&group_id| {
                                    groups
                                        .iter()
                                        .filter(|(_, g)| **g == group_id)
                                        .map(|(&owner, _)| owner)
                                        .chain(std::iter::once(group_id))
                                        .filter(|&owner| {
                                            self.state.locals.get(&owner).is_some_and(
                                                |(local, _)| {
                                                    matches!(
                                                        local.ty,
                                                        Type::Shared(
                                                            _,
                                                            crate::check::SharedKind::Rc
                                                                | crate::check::SharedKind::Arc
                                                        )
                                                    )
                                                },
                                            ) && !self
                                                .state
                                                .moved
                                                .keys()
                                                .any(|place| place.root == owner)
                                        })
                                        .filter_map(|owner| positions.get(&owner).copied())
                                        .min()
                                })
                                .unwrap_or(*position)
                        } else {
                            *position
                        };
                        let source = DropSlot::Scoped(effective);
                        self.borrow_dropped_first(slot, Some(&ty), Borrowed::Other(source))
                    })
            });
            let Some(loan) = later else {
                // A borrow of a part of the local itself (a lock's callback wrote a borrow of
                // `p.s` into the cell of `p.h`), or of the block that it owns, taken through
                // another owner of the block.
                if self.reported.contains(id) {
                    continue;
                }
                if let Some(loan) = held.iter().copied().find(|loan| {
                    if (self.loans[*loan].place.root != *id
                        && !self.same_block_loan(&groups, *loan, *id))
                        || self.loans[*loan].share
                    {
                        return false;
                    }
                    let fields = self.loans[*loan].place.fields.clone();
                    let proven = self.ordered_loans.contains(loan);
                    let borrowed = Borrowed::Part {
                        fields: &fields,
                        proven,
                    };
                    self.borrow_dropped_first(slot, Some(&ty), borrowed)
                }) {
                    return Err(self.self_borrow_error(holder, loan, span));
                }
                continue;
            };
            let mut diagnostic = self
                .escape(
                    loan,
                    span,
                    &format!(
                        "'{{name}}' is declared here, after '{}', so it is dropped before it",
                        holder.name
                    ),
                    error(
                        DiagnosticKind::AssignmentExtendsBorrow,
                        format!(
                            "'{}' keeps a borrow of a value that is dropped before it, and dropping '{}' may run a Drop.drop that uses the borrow",
                            holder.name, holder.name
                        ),
                        span,
                    ),
                )
                .with_help(
                    "declare the borrowed value before the variable that keeps the borrow, so that it is dropped after it",
                );
            if holder.span.end > holder.span.start {
                diagnostic.add_related(
                    RelatedRole::DeclaredHere,
                    format!("'{}' is declared here", holder.name),
                    holder.span,
                );
            }
            return Err(diagnostic);
        }
        Ok(())
    }

    /// A31: an assignment of a whole local `root` (`p = v`) drops the old value after the new one
    /// is made, so the borrows of the old value's own parts that it keeps (a lock's callback put a
    /// borrow of `p.s` into the cell of `p.h`, or a callee kept one, `shared_copy`) end with it:
    /// they must stay valid while it is dropped, which the drop order of its parts decides as
    /// where its scope ends (`borrow_dropped_first`, `Borrowed::Part`), and they do not conflict
    /// with the write. This checks the first, and leaves those borrows out of the old value for
    /// the check of the write, whose caller puts back the value that it returns. A borrow that
    /// something else holds as well (a live `ref p.s`, the new value) still conflicts.
    pub(in crate::ownership) fn replaced_value(
        &mut self,
        root: usize,
        span: Span,
    ) -> Result<Option<Value>, Diagnostic> {
        let Some((holder, value)) = self.state.locals.get(&root) else {
            return Ok(None);
        };
        // A borrow of a part of the block of an `Rc` or `Arc` owner through another owner of that
        // block (`same_block_loan`) is one of a part of the old value too: the block keeps it in
        // itself, and its last owner drops it with the block.
        let groups = self.block_groups();
        let own: Vec<usize> = value
            .loans
            .iter()
            .copied()
            .filter(|loan| {
                self.loans[*loan].place.root == root || self.same_block_loan(&groups, *loan, root)
            })
            .collect();
        if own.is_empty() {
            return Ok(None);
        }
        let holder: &'a Local = holder;
        let saved = value.clone();
        let ty = holder.ty.clone();
        if self.drop_reads_cached(&ty) {
            for &loan in &own {
                if self.loans[loan].share {
                    continue;
                }
                let fields = self.loans[loan].place.fields.clone();
                let proven = self.ordered_loans.contains(&loan);
                let borrowed = Borrowed::Part {
                    fields: &fields,
                    proven,
                };
                if self.borrow_dropped_first(DropSlot::Unknown, Some(&ty), borrowed) {
                    return Err(self.self_borrow_error(holder, loan, span));
                }
            }
        }
        if let Some((_, value)) = self.state.locals.get_mut(&root) {
            for loan in &own {
                value.loans.remove(loan);
                value.through.remove(loan);
                value.stored.remove(loan);
            }
        }
        Ok(Some(saved))
    }

    /// A31/A33 (`g08`)/A34 (`shareparam`): records whether the local `id` is a share of the
    /// block of a local owner (`Rc.share (ref owner)`, `ref owner |> Rc.share`, or a call to a
    /// `returns_share` helper such as `dup (ref owner)`).
    pub(in crate::ownership) fn note_block_share(&mut self, id: usize, value: &TypedExpr) {
        let (mut callee, argument) = match &value.kind {
            E::Call(callee, arguments) if arguments.len() == 1 => (&**callee, &arguments[0]),
            E::Binary(BinaryOp::Pipe, argument, callee) => (&**callee, &**argument),
            _ => {
                self.state.block_shares.remove(&id);
                return;
            }
        };
        while let E::Cast(inner) = &callee.kind {
            callee = inner;
        }
        let is_share = matches!(
            self.builtin_called(callee),
            Some(crate::check::Builtin::RcShare | crate::check::Builtin::ArcShare)
        ) || direct_callee(callee)
            .is_some_and(|fn_id| self.facts.returns_direct_share(fn_id, 0));
        let owner = if is_share {
            let mut arg = argument;
            while let E::Borrow(inner, false)
            | E::BorrowOperand(inner)
            | E::Dereference(inner)
            | E::Cast(inner) = &arg.kind
            {
                arg = inner;
            }
            match arg.kind {
                E::Local(owner) => match self.state.locals.get(&owner) {
                    Some((local, _))
                        if matches!(
                            local.ty,
                            Type::Shared(
                                _,
                                crate::check::SharedKind::Rc | crate::check::SharedKind::Arc
                            )
                        ) =>
                    {
                        Some(owner)
                    }
                    Some((local, owner_value)) if matches!(local.ty, Type::Reference(_, false)) => {
                        // GD63 (D): a shared reference keeps the block alive only when it points
                        // directly at a single parentless, fieldless `Rc`/`Arc` local; otherwise
                        // keep the reference local only as a group name (ignored as an owner by
                        // `check_drop_order_of`).
                        let direct_target = (self.pointing_local(owner)
                            && owner_value.loans.len() == 1)
                            .then(|| owner_value.loans.iter().next().copied())
                            .flatten()
                            .map(|loan_id| &self.loans[loan_id])
                            .filter(|loan| {
                                loan.parents.is_empty()
                                    && loan.place.fields.is_empty()
                                    && self.state.locals.get(&loan.place.root).is_some_and(
                                        |(target, _)| {
                                            matches!(
                                                target.ty,
                                                Type::Shared(
                                                    _,
                                                    crate::check::SharedKind::Rc
                                                        | crate::check::SharedKind::Arc
                                                )
                                            )
                                        },
                                    )
                            })
                            .map(|loan| loan.place.root);
                        Some(direct_target.unwrap_or(owner))
                    }
                    _ => None,
                },
                _ => None,
            }
        } else {
            None
        };
        match owner {
            Some(owner) => {
                self.state.block_shares.insert(id, BTreeSet::from([owner]));
            }
            None => {
                self.state.block_shares.remove(&id);
            }
        }
    }

    /// A31: forgets that the local `id` shares the block of other owners and that others share
    /// its block (`State::block_shares`): a write of it, or an exclusive borrow through which code
    /// may write it (`renew (ref mut inner)` whose body does `deref r = Rc.new (...)`, `let r =
    /// ref mut inner`), may make it the owner of another block. An assignment of the whole local
    /// records what its new value is afterwards (`note_block_share`).
    pub(in crate::ownership) fn forget_block_share(&mut self, id: usize) {
        self.state.block_shares.remove(&id);
        self.state
            .block_shares
            .retain(|_, owners| !owners.contains(&id));
    }

    /// A31: whether `loan`, which the local `holder` keeps, borrows a part of the block that
    /// `holder` owns through another owner of that block: both are `Rc` or `Arc` locals, one a
    /// share of the other (through shares of shares, `State::block_shares`), and the loan names a
    /// part of the block's value (`ref (Rc.get (ref inner)).s`; a place without fields may be the
    /// owner itself). Such a borrow is one of a part of the holder itself, which the drop order
    /// of the value's parts decides (`self_borrow_dropped_first`), whichever owner is dropped
    /// first.
    pub(in crate::ownership) fn same_block_loan(
        &self,
        groups: &BTreeMap<usize, usize>,
        loan: usize,
        holder: usize,
    ) -> bool {
        let place = &self.loans[loan].place;
        let root = place.root;
        if root == holder || place.fields.is_empty() || self.state.block_shares.is_empty() {
            return false;
        }
        let block_owner = |id: usize| {
            self.declarations.get(&id).is_some_and(|local| {
                matches!(
                    local.ty,
                    Type::Shared(
                        _,
                        crate::check::SharedKind::Rc | crate::check::SharedKind::Arc
                    )
                )
            })
        };
        if !block_owner(root) || !block_owner(holder) {
            return false;
        }
        // The owners of one block form a connected group of `block_shares` (`block_groups`).
        let group = |id: usize| groups.get(&id).copied().unwrap_or(id);
        group(root) == group(holder)
    }

    /// A31: the group of the owners of one block (`State::block_shares`) of each local that is a
    /// share of another, by one member of the group; a local that is no share is in the group that
    /// it names itself. A share names one owner (`note_block_share`), so a group is a tree (or a
    /// cycle) whose root (or cycle) every owner's chain of shares reaches: its member is that root
    /// (the least local of the cycle). Made once for a check that asks `same_block_loan` of many
    /// loans, so that each answer costs a lookup, not a walk of the shares.
    pub(in crate::ownership) fn block_groups(&self) -> BTreeMap<usize, usize> {
        let shares = &self.state.block_shares;
        let mut groups: BTreeMap<usize, usize> = BTreeMap::new();
        for &start in shares.keys() {
            if groups.contains_key(&start) {
                continue;
            }
            let mut path = vec![start];
            let mut on_path = BTreeSet::from([start]);
            let mut current = start;
            let member = loop {
                let Some(next) = shares
                    .get(&current)
                    .and_then(|owners| owners.first())
                    .copied()
                else {
                    break current;
                };
                if let Some(&known) = groups.get(&next) {
                    break known;
                }
                if !on_path.insert(next) {
                    let at = path.iter().position(|id| *id == next).unwrap_or(0);
                    break path[at..].iter().copied().min().unwrap_or(next);
                }
                path.push(next);
                current = next;
            };
            for id in path {
                groups.insert(id, member);
            }
        }
        groups
    }

    /// A31: the type of the part at `place` (a field path of a local, written directly) when that
    /// part holds all that the local may hold: no other field or element on the way may hold a
    /// borrow (`drop_part_holds_loans`; `Box { p: Pair, n: i64 }` for `bx.p`). An assignment of
    /// such a part then replaces what the local holds, as one of the whole local does
    /// (`replaced_field`). A step into an element or a payload, or a sibling that may hold a
    /// borrow, gives `None`: the local keeps what the old part held with the new one (`join`).
    pub(in crate::ownership) fn replaced_part(&self, place: &Place) -> Option<Type> {
        let (local, _) = self.state.locals.get(&place.root)?;
        let types = self.module.types();
        let mut current = local.ty.clone();
        for &field in &place.fields {
            let parts = match &current {
                Type::Record(id, arguments) if field < types.records[*id].fields.len() => {
                    types.record_fields(*id, arguments)
                }
                Type::Tuple(elements) if field < elements.len() => elements.clone(),
                _ => return None,
            };
            if parts
                .iter()
                .enumerate()
                .any(|(at, part)| at != field && Self::drop_part_holds_loans(part, &types))
            {
                return None;
            }
            current = parts[field].clone();
        }
        Some(current)
    }

    /// A31: `replaced_value` for an assignment of the part at `place` of a local, of type `ty`,
    /// that holds all that the local holds (`replaced_part`: `bx.p = mkpo ()`). The old part is
    /// dropped after the new one is made, with the borrows of its own parts that it keeps (a
    /// lock's callback put a borrow of `bx.p.s` into the cell of `bx.p.h`): the drop order of the
    /// part's parts decides whether they stay valid while it is dropped (`borrow_dropped_first`,
    /// `Borrowed::Part`), and they do not conflict with the write. The caller puts back the value
    /// that this returns before it replaces what the local holds with the new part's loans. A
    /// borrow that something else holds as well still conflicts.
    pub(in crate::ownership) fn replaced_field(
        &mut self,
        place: &Place,
        ty: &Type,
        span: Span,
    ) -> Result<Option<Value>, Diagnostic> {
        let Some((holder, value)) = self.state.locals.get(&place.root) else {
            return Ok(None);
        };
        let own: Vec<usize> = value
            .loans
            .iter()
            .copied()
            .filter(|loan| {
                let borrowed = &self.loans[*loan].place;
                borrowed.root == place.root && borrowed.fields.starts_with(&place.fields)
            })
            .collect();
        if own.is_empty() {
            return Ok(None);
        }
        let holder: &'a Local = holder;
        let saved = value.clone();
        if self.drop_reads_cached(ty) {
            for &loan in &own {
                if self.loans[loan].share {
                    continue;
                }
                let fields = self.loans[loan].place.fields[place.fields.len()..].to_vec();
                let proven = self.ordered_loans.contains(&loan);
                let borrowed = Borrowed::Part {
                    fields: &fields,
                    proven,
                };
                if self.borrow_dropped_first(DropSlot::Unknown, Some(ty), borrowed) {
                    return Err(self.self_borrow_error(holder, loan, span));
                }
            }
        }
        if let Some((_, value)) = self.state.locals.get_mut(&place.root) {
            for loan in &own {
                value.loans.remove(loan);
                value.through.remove(loan);
                value.stored.remove(loan);
            }
        }
        Ok(Some(saved))
    }

    /// A31: `replaced_value` for a whole write of the target of a reference parameter whose
    /// external root is `root` (`deref p = mkp 7`): the old value of the caller's is dropped after
    /// the new one is made, with the borrows of its own parts that the body kept in it (a lock's
    /// callback put a borrow of `p.s` into the cell of `p.h`, or a callee kept one,
    /// `State::kept`). They must stay valid while it is dropped, which the drop order of its parts
    /// decides (`borrow_dropped_first`, `Borrowed::Part`), and then they end: the write does not
    /// conflict with them. A borrow that the body stored elsewhere as well (another parameter's
    /// target, a hidden environment: `State::kept_elsewhere`), or that a local of the body holds,
    /// still conflicts. The store facts of the body stay as they are (the caller keeps a copy of
    /// the borrow, the conservative choice).
    pub(in crate::ownership) fn replaced_target(
        &mut self,
        root: usize,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let copied_elsewhere = self.state.contents_elsewhere.get(&root);
        let own: Vec<usize> = self
            .state
            .kept
            .iter()
            .copied()
            .filter(|loan| {
                self.loans[*loan].place.root == root
                    && !self.state.kept_elsewhere.contains(loan)
                    && !copied_elsewhere.is_some_and(|copied| copied.contains(loan))
            })
            .collect();
        if own.is_empty() {
            return Ok(());
        }
        let Some(holder) = self.declarations.get(&(usize::MAX - root)).copied() else {
            return Ok(());
        };
        let ty = match &holder.ty {
            Type::Reference(target, _) => (**target).clone(),
            ty => ty.clone(),
        };
        // The borrows end with the old value only when every copy of them goes with it: loans that
        // were live when the target's cells were copied elsewhere (`State::contents_elsewhere`)
        // were already excluded above, and the places in the value that may keep them must be its
        // own (`replacement_frees_kept`). Otherwise they stay kept, and the write conflicts with
        // them.
        if !self.replacement_frees_kept(&ty) {
            return Ok(());
        }
        if self.drop_reads_cached(&ty) {
            for &loan in &own {
                if self.loans[loan].share {
                    continue;
                }
                let fields = self.loans[loan].place.fields.clone();
                let proven = self.ordered_loans.contains(&loan);
                let borrowed = Borrowed::Part {
                    fields: &fields,
                    proven,
                };
                if self.borrow_dropped_first(DropSlot::Unknown, Some(&ty), borrowed) {
                    return Err(self.self_borrow_error(holder, loan, span));
                }
            }
        }
        for loan in &own {
            self.state.kept.remove(loan);
        }
        Ok(())
    }

    /// A31: whether a whole replacement of a value of type `ty` that the body reaches through a
    /// reference parameter (`replaced_target`) frees every place in it that may keep a borrow of
    /// its own parts. A store into the value may reach a place that is not its own: the block of
    /// an `Rc` or `Arc` (or what a weak pointer upgrades to), which another owner of the caller's
    /// may share (`store_external`); the target of a reference that it holds, when a store may go
    /// there (`may_reach_store`); a dyn value or a value of a type that the check does not know.
    /// Its drop may copy what its cells hold where it reaches, when the `Drop.drop` of a type that
    /// it stores has store facts, or it stores a value of a type that may be any (a dyn value, a
    /// type variable) and some `Drop.drop` of the module has them: the hook of a local's
    /// replacement (`drop_stores`) has no counterpart here.
    pub(in crate::ownership) fn replacement_frees_kept(&mut self, ty: &Type) -> bool {
        if !self.tracks_stores() || !self.facts.drops_write || !self.runs_drop_code(ty) {
            return true;
        }
        let module = self.module;
        let types = module.types();
        let facts: &CallFacts = self.facts;
        let storing = |id: &usize| {
            facts
                .stores
                .get(*id)
                .is_none_or(|stores| !stores.is_empty())
        };
        // A dyn value, a value of a type that the check does not know, an `Owned.Function` or a
        // tzroutine body (whose environments own what they captured) may hold any of them. The
        // environment of a function value owns no value with a `Drop` instance (`E1005`): what its
        // drop reaches of the value is a borrow of a part of the value kept in the value, which the
        // drop order of the parts checks, or a block of an `Rc` or `Arc`, whose cells are no
        // places of the value's own.
        let unseen = ty.drops_some(&types, |part| {
            matches!(
                part,
                Type::Once(_)
                    | Type::Dyn(_)
                    | Type::Variable(_)
                    | Type::Infer(_)
                    | Type::Partial(_)
                    | Type::Application(..)
                    | Type::Error
            ) || part.is_owned_function(&types)
        });
        !module.user_drops.iter().any(|(dropped, id)| {
            storing(id) && (unseen || ty.drops_some(&types, |part| part == dropped))
        })
    }

    /// A31: whether a store into the place `place` of a parameter's target may reach a place that
    /// is not the storage of that target itself (`store_external`'s `leaves`): a step of the place,
    /// or a part of the value at it, is the block of an `Rc` or `Arc` (or a weak pointer to one),
    /// which another owner of the caller's may share, a reference through which a store may go
    /// (`may_reach_store`), a dyn value, or a value of a type that the check does not know. A step
    /// that names no type (a payload, a region slot) counts as one.
    pub(in crate::ownership) fn place_leaves_storage(&self, place: &Place) -> bool {
        let types = self.module.types();
        let leaves = |part: &Type| match part {
            Type::Shared(..)
            | Type::Dyn(_)
            | Type::Variable(_)
            | Type::Infer(_)
            | Type::Partial(_)
            | Type::Application(..)
            | Type::Error => true,
            Type::Reference(target, exclusive) => *exclusive || may_reach_store(target, &types),
            _ => false,
        };
        let Some(declared) = self.declarations.get(&(usize::MAX - place.root)) else {
            return true;
        };
        let mut current = match &declared.ty {
            Type::Reference(target, _) => without_views(target),
            _ => return true,
        };
        for &field in &place.fields {
            if matches!(current, Type::Shared(..) | Type::Reference(..)) || leaves(&current) {
                return true;
            }
            current = match current {
                Type::Record(id, arguments) if field < types.records[id].fields.len() => {
                    types.record_field(id, &arguments, field)
                }
                Type::Tuple(elements) if field < elements.len() => elements[field].clone(),
                Type::Array(inner)
                | Type::ArrayView(inner)
                | Type::List(inner)
                | Type::Vec(inner)
                | Type::FixedArray(inner, _)
                    if field == ELEMENT =>
                {
                    *inner
                }
                _ => return true,
            };
        }
        current.stores_some(&types, leaves)
    }

    /// A31: whether the part at `fields` of a value of type `ty`, which a borrow that the value
    /// itself holds points at (`check_drop_order_of`), may be gone when a `Drop.drop` of the value
    /// reads the borrow. A value's own `Drop.drop` runs before its parts are dropped, and the
    /// fields of a record and the elements of a tuple are dropped in the order of their
    /// declarations (`Pair { s, h }` drops `s` before `h`): a borrow of `p.s` kept in the cell of
    /// `p.h` is read after `p.s` is gone, and one of `p.h` kept in `p.s` is read while `p.h` is
    /// still there. So the borrowed part is gone too early when a part dropped after it on the
    /// way (a later field at some level) or a part of the borrowed value itself may read borrows
    /// (`drop_reads`). An element of a collection, a payload, or another step that the place does
    /// not order counts as gone too early whenever its container may read borrows. With `proven`,
    /// a callee showed that the parts of the borrowed place keep the order inside it
    /// (`StoreFacts::ordered`), and only the levels above it count.
    ///
    /// A view (`[Pair..]`, the target of a `ref mut [Pair..]` parameter) drops nothing itself: its
    /// elements are those of the array behind it, which that array drops, so the parts are those of
    /// the array (`without_views`). The block of an `Rc` or `Arc` holds one value, which a field of
    /// the place names directly (`ref (Rc.get (ref rc)).s` borrows `rc` at the field `s`): when the
    /// block is dropped, by whichever owner is the last, the value's parts are dropped in their
    /// order, so a step into the block keeps the order of the value inside it. A place without
    /// fields may be the owner itself, which other owners of the block may outlive, and keeps the
    /// rule of the whole value.
    ///
    /// A proven borrow (`ordered_loans`) is one that a callee kept in the value that its reference
    /// parameter pointed at, where the argument's place may step into an element (`ref arr[0]`,
    /// or the element that `Array.iterr` lends, `Source::element_paths`): the borrow and the part
    /// that keeps it are in that one element, which is dropped as a whole, so the step keeps the
    /// order inside the element (the other elements keep no borrow of it).
    pub(in crate::ownership) fn self_borrow_dropped_first(
        &mut self,
        ty: &Type,
        fields: &[usize],
        proven: bool,
    ) -> bool {
        let types = self.module.types();
        let mut current = without_views(ty);
        for &field in fields {
            while let Type::Shared(
                inner,
                crate::check::SharedKind::Rc | crate::check::SharedKind::Arc,
            ) = &current
            {
                current = (**inner).clone();
            }
            if proven
                && field == ELEMENT
                && let Type::Array(inner)
                | Type::List(inner)
                | Type::Vec(inner)
                | Type::FixedArray(inner, _)
                | Type::ArrayView(inner) = &current
            {
                current = without_views(inner);
                continue;
            }
            let parts = match &current {
                Type::Record(id, arguments) if field < types.records[*id].fields.len() => {
                    types.record_fields(*id, arguments)
                }
                Type::Tuple(elements) if field < elements.len() => elements.clone(),
                _ => return self.parts_drop_read(&current),
            };
            if parts[field + 1..]
                .iter()
                .any(|later| self.drop_reads_cached(later))
            {
                return true;
            }
            current = parts[field].clone();
        }
        !proven && self.parts_drop_read(&current)
    }

    /// A31: whether dropping the parts of a value of type `ty` may run a user `Drop.drop` that
    /// reads a borrow (`drop_reads`): the value's own `Drop.drop` runs first, while every part is
    /// there, and reads nothing that is gone; the parts are dropped after it, one after another
    /// (`self_borrow_dropped_first`).
    pub(in crate::ownership) fn parts_drop_read(&mut self, ty: &Type) -> bool {
        let types = self.module.types();
        let parts: Vec<Type> = match ty {
            Type::Record(id, arguments) => types.record_fields(*id, arguments),
            Type::Tuple(elements) => elements.clone(),
            Type::Union(id, arguments) => types
                .union_payloads(*id, arguments)
                .into_iter()
                .flatten()
                .collect(),
            _ => return self.drop_reads_cached(ty),
        };
        parts.iter().any(|part| self.drop_reads_cached(part))
    }

    /// A31: the error of `check_drop_order_of` for a local `holder` that keeps the borrow `loan`
    /// of a part of itself, which is dropped before a part whose `Drop.drop` may read it
    /// (`self_borrow_dropped_first`).
    #[cold]
    pub(in crate::ownership) fn self_borrow_error(
        &self,
        holder: &Local,
        loan: usize,
        span: Span,
    ) -> Diagnostic {
        let mut diagnostic = error(
            DiagnosticKind::SelfReferentialStore,
            format!(
                "'{}' keeps a borrow of a part of itself, and the parts of a value are dropped in the order of their declarations: the borrowed part may be gone when a Drop.drop of a part dropped after it uses the borrow",
                holder.name
            ),
            span,
        )
        .with_help(format!(
            "declare the borrowed field after the fields whose drops may use it, or keep the borrowed value in its own variable declared before '{}'",
            holder.name
        ));
        let borrowed = self.loans[loan].span;
        if borrowed.end > borrowed.start {
            diagnostic.add_related(
                RelatedRole::BorrowedHere,
                format!("a part of '{}' is borrowed here", holder.name),
                borrowed,
            );
        }
        if holder.span.end > holder.span.start {
            diagnostic.add_related(
                RelatedRole::DeclaredHere,
                format!("'{}' is declared here", holder.name),
                holder.span,
            );
        }
        diagnostic
    }

    /// A31: a local whose drop may run a user `Drop.drop` uses what it holds where its scope ends
    /// (`check_drop_order`), so its loans stay live until then (`dropped_later`), as the loans of
    /// a local that the rest of the block reads do. A share of the block of a local owner
    /// (`Loan::share`) that such a local holds, and that the rest of the body does not use, stands
    /// for what the block holds rather than a borrow of the owner: the owner may move, as it may
    /// while the share is dead. It holds what the owner holds now, and the block's later contents
    /// (`expand_shares` to an `ExportTarget::Local`).
    ///
    /// The share was also the way from the local to the owners of its block: a store into the
    /// local (through `Rc.get (ref r)` of `let r = Rc.share (ref r2)`, or of an `Rc` that a field or
    /// an element holds) followed it to `r2` (`apply_store_within`), whose drop may be the one
    /// that frees the block. The expanded value leads nowhere, so a store into a value whose type
    /// reaches the type of a block that the local's type and such an owner's type both reach (the
    /// shared block, the blocks that it may hold, and the blocks of the owner's other parts; every
    /// block type of the local's type when the owner's type reaches a dyn value or a type that the
    /// check does not know) goes to that owner too (`export_shared_block`, `store_exported`); when
    /// the local's own type reaches one, so does a store into a value whose type reaches one or a
    /// block with a cell (`HIDDEN_BLOCK`). The test is by type: a store into another value that
    /// may hold a block of such a type (another `Rc<PairOk>`, a record with a `Maybe<Rc<PairOk>>`
    /// field) goes there as well.
    pub(in crate::ownership) fn keep_for_drop(&mut self, keep: &mut BTreeSet<usize>) {
        // A33: skip locals already in `keep` before consulting `local_drop_reads` so a long chain
        // of `Rc.share` bindings only inspects newly-dead owners instead of rescanning all locals.
        for id in self.dropped_later_except(keep) {
            if keep.insert(id)
                && let Some((_, value)) = self.state.locals.get(&id)
                && value.loans.iter().any(|loan| self.loans[*loan].share)
            {
                let value = value.clone();
                let sources = self.share_sources(&value);
                let expanded = self.expand_shares(&value, ExportTarget::Local(id));
                if let Some((_, owner)) = self.state.locals.get_mut(&id) {
                    owner.loans = expanded.loans;
                    owner.through = expanded.through;
                    owner.stored = expanded.stored;
                    owner.regions = None;
                }
                for source in sources {
                    self.fresh_locals.remove(&source);
                    if source != id {
                        self.export_shared_block(id, source);
                    }
                }
            }
        }
    }

    /// A31: the local owners of the blocks whose shares (`Loan::share`) `value` holds, through
    /// shares of shares, as `expand_shares` walks them.
    pub(in crate::ownership) fn share_sources(&self, value: &Value) -> Vec<usize> {
        let mut pending: Vec<usize> = value.loans.iter().copied().collect();
        let mut seen = BTreeSet::new();
        let mut sources = Vec::new();
        while let Some(loan) = pending.pop() {
            if !seen.insert(loan) || !self.loans[loan].share {
                continue;
            }
            let source = self.loans[loan].place.root;
            if is_static_root(source) || self.external.contains(&source) {
                continue;
            }
            if let Some((_, owner)) = self.state.locals.get(&source) {
                pending.extend(owner.loans.iter().copied());
                if !sources.contains(&source) {
                    sources.push(source);
                }
            }
        }
        sources
    }

    /// A31: the locals that are not moved away whole on every path and whose drops may run a
    /// user `Drop.drop` (`drop_reads`).
    pub(in crate::ownership) fn dropped_later_except(
        &mut self,
        skip: &BTreeSet<usize>,
    ) -> Vec<usize> {
        if self.module.user_drops.is_empty() {
            return Vec::new();
        }
        let moved = self.moved_always();
        let candidates: Vec<usize> = self
            .state
            .locals
            .iter()
            .filter(|(id, (_, value))| {
                !skip.contains(*id) && !value.loans.is_empty() && !moved.contains(*id)
            })
            .map(|(id, _)| *id)
            .collect();
        candidates
            .into_iter()
            .filter(|id| self.local_drop_reads(*id))
            .collect()
    }

    /// `drop_reads` of the type of the local `id`, cached by local.
    pub(in crate::ownership) fn local_drop_reads(&mut self, id: usize) -> bool {
        if let Some(known) = self.drop_read_locals.get(&id) {
            return *known;
        }
        let reads = match self.state.locals.get(&id) {
            Some((local, _)) => {
                let ty = local.ty.clone();
                self.drop_reads_cached(&ty)
            }
            None => false,
        };
        self.drop_read_locals.insert(id, reads);
        reads
    }

    /// A31: the locals moved away whole on every path (`State::moved_always`), which are not
    /// dropped where their scopes end. A local that some path did not move is dropped there.
    pub(in crate::ownership) fn moved_always(&self) -> BTreeSet<usize> {
        self.state
            .moved_always
            .iter()
            .copied()
            .filter(|id| {
                let whole = Place {
                    root: *id,
                    fields: Vec::new(),
                    through_drop: false,
                    non_record_step: false,
                    element_step: false,
                };
                self.state
                    .moved
                    .range(whole..)
                    .next()
                    .is_some_and(|(place, _)| place.root == *id && place.fields.is_empty())
            })
            .collect()
    }

    /// `drop_reads`, cached by type.
    pub(in crate::ownership) fn drop_reads_cached(&mut self, ty: &Type) -> bool {
        if let Some(known) = self.drop_read_types.get(ty) {
            return *known;
        }
        let reads = self.drop_reads(ty);
        self.drop_read_types.insert(ty.clone(), reads);
        reads
    }

    /// A31: the loans that the local `holder`, whose value is `value`, may read where it is
    /// dropped: those of `value`, with each share of the block of a local owner (`Loan::share`) in
    /// place of what the owner holds, through shares of shares (`expand_shares`, without recording
    /// where the block went), and, for each borrow of another local, what that local holds now.
    /// A `Drop.drop` reads through a borrow that its value holds (`Caller { f: read_cell (ref m)
    /// }` reads the cell of `m`), and a lock's callback or a callee may have put a borrow of a
    /// local declared after the holder into the borrowed local after the borrow was taken, which
    /// the drop order must then cover as if the holder held it itself.
    pub(in crate::ownership) fn expand_shares_read(
        &self,
        value: &Value,
        holder: usize,
    ) -> BTreeSet<usize> {
        let mut held = BTreeSet::new();
        let mut pending: Vec<usize> = value.loans.iter().copied().collect();
        let mut seen = BTreeSet::new();
        let mut read = BTreeSet::new();
        while let Some(loan) = pending.pop() {
            if !seen.insert(loan) {
                continue;
            }
            let root = self.loans[loan].place.root;
            let local = !is_static_root(root) && !self.external.contains(&root);
            if self.loans[loan].share
                && local
                && let Some((_, owner)) = self.state.locals.get(&root)
            {
                pending.extend(owner.loans.iter().copied());
                continue;
            }
            held.insert(loan);
            if local
                && root != holder
                && read.insert(root)
                && let Some((_, owner)) = self.state.locals.get(&root)
            {
                pending.extend(owner.loans.iter().copied());
            }
        }
        held
    }

    /// A31: whether dropping a value of type `ty` may run a user `Drop.drop` that reads a borrow
    /// that the value holds: the type stores (not through a reference or a weak pointer,
    /// `Type::drops_some`) a type with a user `Drop` instance that may itself hold a borrow
    /// (`drop_part_holds_loans`), or a function value whose environment may hold such a value
    /// (`drop_environments`), or a dyn value, an `Owned.Function` or a tzroutine body when some
    /// environment may hold one. A `Drop.drop` gets only its own value, so the drop of a part that
    /// cannot hold a borrow (`Guard { id: i64 }` beside a `label: ref string`) reads none of the
    /// borrows of the parts beside it, as Rust's drop check does not ask a field without a
    /// reference to outlive anything.
    pub(in crate::ownership) fn drop_reads(&self, ty: &Type) -> bool {
        let types = self.module.types();
        let environments = &self.facts.drop_environments;
        let any = environments.others || !environments.functions.is_empty();
        ty.drops_some(&types, |part| {
            (part.has_user_drop(&types) && Self::drop_part_holds_loans(part, &types))
                || match part {
                    Type::Function(..) => {
                        environments.others
                            || owned_suffix(part, usize::MAX, &environments.functions)
                    }
                    Type::Dyn(_) | Type::Once(_) => any,
                    _ => any && part.is_owned_function(&types),
                }
        })
    }

    /// A31: whether a value of the user `Drop` type `ty` may hold a borrow that its `Drop.drop`
    /// reads: a reference, a function value, a dyn value, a tzroutine body or an `Owned.Function`
    /// (whose environments may own cells that hold borrows), or a type that the check does not
    /// know yet, stored anywhere in it: in fields, payloads, elements, cells and the blocks of
    /// strong and weak pointers (a `Drop.drop` may upgrade a weak pointer and read the block).
    pub(in crate::ownership) fn drop_part_holds_loans(
        ty: &Type,
        types: &crate::check::TypeContext<'_>,
    ) -> bool {
        ty.stores_some(types, |part| {
            matches!(
                part,
                Type::Reference(..)
                    | Type::Function(..)
                    | Type::Dyn(_)
                    | Type::Once(_)
                    | Type::Variable(_)
                    | Type::Infer(_)
                    | Type::Partial(_)
                    | Type::Application(..)
                    | Type::Error
            ) || part.is_owned_function(types)
        })
    }

    fn find_compound_idx_base(place: &TypedExpr, local_id: usize) -> Option<&TypedExpr> {
        fn index_uses_local(idx: &TypedExpr, local_id: usize) -> bool {
            match &idx.kind {
                E::Local(id) => *id == local_id,
                E::SaturatingIndex(inner) | E::FromEnd { offset: inner, .. } => {
                    index_uses_local(inner, local_id)
                }
                _ => false,
            }
        }
        match &place.kind {
            E::Index(base, idx) => {
                if index_uses_local(idx, local_id) {
                    Some(base)
                } else {
                    Self::find_compound_idx_base(base, local_id)
                }
            }
            E::Field(base, _) | E::Dereference(base) => {
                Self::find_compound_idx_base(base, local_id)
            }
            _ => None,
        }
    }

    fn is_guardable_index_key(expr: &TypedExpr) -> bool {
        match &expr.kind {
            E::Local(_) | E::Int(_) => true,
            E::SaturatingIndex(inner) | E::FromEnd { offset: inner, .. } => {
                Self::is_guardable_index_key(inner)
            }
            _ => false,
        }
    }

    fn eval_read_with_holder_guard(
        &mut self,
        expr: &TypedExpr,
        during: &BTreeSet<usize>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let prev_places = std::mem::take(&mut self.last_read_places);
        let res = self.eval(expr, Use::Read, during);
        let read_places = std::mem::replace(&mut self.last_read_places, prev_places);
        let value = res?;
        if Self::is_place(expr) {
            for (place, via) in &read_places {
                self.access(place, via, Use::Borrow, span)?;
                if self.operand_guard_depth > 0 {
                    let lid = self.loan(place.clone(), false, via.clone(), span);
                    self.operand_guards.push(lid);
                }
            }
        }
        Ok(value)
    }

    pub(in crate::ownership) fn is_guardable_index_place(expr: &TypedExpr) -> bool {
        match &expr.kind {
            E::Local(_) => true,
            E::Field(inner, _) | E::Dereference(inner) => Self::is_guardable_index_place(inner),
            E::Index(inner, idx) => {
                Self::is_guardable_index_place(inner) && Self::is_guardable_index_key(idx)
            }
            _ => false,
        }
    }

    pub(in crate::ownership) fn collect_mutable_chain_locals(
        &self,
        expr: &TypedExpr,
        out: &mut BTreeSet<usize>,
    ) {
        match &expr.kind {
            E::Local(id) => {
                if self.declarations.get(id).is_some_and(|local| local.mutable) {
                    out.insert(*id);
                }
            }
            E::Field(inner, _) | E::Dereference(inner) => {
                self.collect_mutable_chain_locals(inner, out);
            }
            _ => {}
        }
    }

    pub(in crate::ownership) fn place_ref_roots(
        &self,
        expr: &TypedExpr,
        out: &mut BTreeSet<usize>,
    ) {
        match &expr.kind {
            E::Field(inner, _) => self.place_ref_roots(inner, out),
            E::Dereference(inner) => {
                self.collect_mutable_chain_locals(inner, out);
                self.place_ref_roots(inner, out);
            }
            _ => {}
        }
    }

    pub(in crate::ownership) fn collect_d9_mutable_ref_roots(
        &self,
        base_arg: &TypedExpr,
        out: &mut BTreeSet<usize>,
    ) {
        if let E::Borrow(raw_target, true) = &base_arg.kind {
            self.place_ref_roots(raw_target, out);
        } else {
            self.collect_mutable_chain_locals(base_arg, out);
        }
    }

    pub(in crate::ownership) fn exclusive_base_guard(
        &mut self,
        base_arg: &TypedExpr,
        during: &BTreeSet<usize>,
        loan_span: Span,
        help_text: Option<&str>,
    ) -> Result<Option<Value>, Diagnostic> {
        let places = if let E::Borrow(raw_target, true) = &base_arg.kind {
            if !Self::is_guardable_index_place(raw_target) {
                return Ok(None);
            }
            self.shared_exclusive(raw_target, base_arg.span)?;
            self.exclusive_places(raw_target, during)?
        } else {
            if !Self::is_guardable_index_place(base_arg) {
                return Ok(None);
            }
            let Some(inner_ty) = base_arg.ty.dereferenced() else {
                return Ok(None);
            };
            let deref_expr = TypedExpr {
                kind: E::Dereference(Box::new(base_arg.clone())),
                ty: inner_ty,
                span: base_arg.span,
            };
            self.shared_exclusive(&deref_expr, base_arg.span)?;
            self.exclusive_places(&deref_expr, during)?
        };
        let mut guard = Value::default();
        for (place, via) in &places {
            self.access(place, via, Use::Borrow, loan_span)?;
            let lid = self.loan(place.clone(), false, via.clone(), loan_span);
            if let Some(help) = help_text {
                self.compound_guard_help.insert(lid, help.to_owned());
            }
            guard.loans.insert(lid);
        }
        let mut mut_ref_roots = BTreeSet::new();
        self.collect_d9_mutable_ref_roots(base_arg, &mut mut_ref_roots);
        for root in mut_ref_roots {
            let place = Place {
                root,
                fields: Vec::new(),
                through_drop: false,
                non_record_step: false,
                element_step: false,
            };
            let via = BTreeSet::new();
            self.access(&place, &via, Use::Borrow, loan_span)?;
            let lid = self.loan(place, false, via, loan_span);
            if let Some(help) = help_text {
                self.compound_guard_help.insert(lid, help.to_owned());
            }
            guard.loans.insert(lid);
        }
        Ok(Some(guard))
    }

    pub(in crate::ownership) fn index_base_guard(
        &mut self,
        index_method: crate::check::IndexMethodKind,
        arguments: &[TypedExpr],
        during: &BTreeSet<usize>,
        compound_call_meta: Option<&(crate::syntax::BinaryOp, Span, Option<String>, String)>,
    ) -> Result<Option<Value>, Diagnostic> {
        let key_is_const = match &arguments[0].kind {
            E::BorrowOperand(inner) => inner.is_index_const(),
            E::Borrow(inner, false) => matches!(inner.kind, E::Static(_)),
            _ => false,
        };
        if key_is_const {
            return Ok(None);
        }
        let base_arg = &arguments[index_method.base_param_index()];
        match index_method {
            crate::check::IndexMethodKind::Read { .. } => {
                let (E::Borrow(base, false) | E::BorrowOperand(base)) = &base_arg.kind else {
                    return Ok(None);
                };
                if matches!(base.kind, E::Local(id) if self.declarations.get(&id).is_some_and(|l| l.is_temp_index_base()))
                    || !Self::is_guardable_index_place(base)
                {
                    return Ok(None);
                }
                let places = self.place(base, during)?;
                let mut guard = Value::default();
                for (place, via) in &places {
                    self.access(place, via, Use::Borrow, base_arg.span)?;
                    guard
                        .loans
                        .insert(self.loan(place.clone(), false, via.clone(), base_arg.span));
                }
                Ok(Some(guard))
            }
            crate::check::IndexMethodKind::Write
            | crate::check::IndexMethodKind::BorrowMut
            | crate::check::IndexMethodKind::AssignOp(_) => {
                let (loan_span, help_opt) = if let Some((op, target_span, target_name, _)) =
                    compound_call_meta
                {
                    let help = format!(
                        "the right side of '{}' cannot change {}; compute it into a 'let' first",
                        op.compound_symbol(),
                        target_name
                            .as_deref()
                            .map_or_else(|| "the target".to_owned(), |n| format!("'{n}'"))
                    );
                    (*target_span, Some(help))
                } else {
                    (base_arg.span, None)
                };
                self.exclusive_base_guard(base_arg, during, loan_span, help_opt.as_deref())
            }
        }
    }

    pub(in crate::ownership) fn eval_call(
        &mut self,
        expression: &TypedExpr,
        live: &BTreeSet<usize>,
    ) -> Result<Value, Diagnostic> {
        let has_piped = std::mem::take(&mut self.call_has_piped);
        let E::Call(callee, arguments) = &expression.kind else {
            unreachable!("eval dispatches calls here")
        };
        let total_call_args = arguments.len() + usize::from(has_piped);
        let arg_lives = part_liveness(self.module, arguments.iter(), live);
        let after_callee = arg_lives.first().map_or(live, |(before, _)| before);
        let mut pinned = BTreeSet::new();
        let mut result = Value::default();
        let start = self.held.len();
        // A direct call of `Mutex.with_lock` checks its callback's result with its arguments below,
        // and one of `DataChannel.send` checks its item; any other use of either builtin as a value is
        // checked where it is evaluated.
        let locked = self
            .locked_result(callee)
            .filter(|(_, callback)| arguments.len() > *callback);
        let sent = self.sent_item(callee).filter(|_| arguments.len() >= 2);
        let anchored = self
            .anchored_value(callee)
            .filter(|_| !arguments.is_empty());
        // A direct call of `Owned.function` checks its argument for borrows below (A30), so the
        // callee is not evaluated as a value, which `eval_value` rejects.
        let owned_function = !arguments.is_empty()
            && self.builtin_called(callee) == Some(crate::check::Builtin::OwnedFunction);
        // The result of a full call of `Owned.call` borrows only what its input lends: the owned
        // function holds no borrow (A30), and its body cannot return one of its own environment.
        // `Owned.call (ref f)` alone is a function that keeps the borrow of `f`.
        let owned_call = arguments.len() >= 2
            && self.builtin_called(callee) == Some(crate::check::Builtin::OwnedCall);
        // What comes out of a channel was checked when it went in; `Channel.try_send` gives back
        // the item that it checked. Only a full call gives that: `Channel.try_send ch` is a function
        // that borrows the channel.
        let received = match self.builtin_called(callee) {
            Some(
                crate::check::Builtin::DataChannelRecv
                | crate::check::Builtin::ChannelRecv
                | crate::check::Builtin::ChannelTryRecv
                | crate::check::Builtin::ReceiveOnlyRecv
                | crate::check::Builtin::ReceiveOnlyTryRecv,
            ) => !arguments.is_empty(),
            Some(
                crate::check::Builtin::ChannelTrySend | crate::check::Builtin::SendOnlyTrySend,
            ) => arguments.len() >= 2,
            _ => false,
        };
        let value = if locked.is_some() || sent.is_some() || anchored.is_some() || owned_function {
            Value::default()
        } else {
            // A31: a callee read from a place is called where it is, not copied: the call drops
            // nothing of it (the place's own drop is accounted where the place is bound).
            self.bound_next = Self::is_place(callee);
            self.eval(callee, Use::Consume, after_callee)?
        };
        if !value.loans.is_empty() {
            uses(callee, &mut pinned);
        }
        let (known, region_sources, callback) = self.call_contract(callee, arguments)?;
        let module = self.module;
        let slots = known
            .filter(|_| !callback)
            .and_then(|id| module.functions[id].region_slots.as_ref());
        let boundary = known
            .map(|id| self.module.functions[id].parameters.len())
            .filter(|count| *count <= arguments.len());
        // A47: direct full calls evaluate all `direct_arity` arguments left-to-right before
        // invoking the callee, so a direct `E::Borrow(p, true)` argument at `index + 1 < count`
        // stays `Reserved` during `index + 1 .. count` and activates right before invocation.
        let direct_arity = boundary
            .or_else(|| match &callee.kind {
                E::Function(crate::check::FunctionRef::Builtin(instance)) => {
                    let count = instance.builtin.scheme().parameters.len();
                    (count <= arguments.len()).then_some(count)
                }
                E::Method(..) if self.infer => match &callee.ty {
                    Type::Function(params, _) if params.len() <= arguments.len() => {
                        Some(params.len())
                    }
                    _ => None,
                },
                _ => None,
            })
            .filter(|&count| count >= 2);
        // A28: the arguments of a complete call whose result holds borrows only through function
        // environments, which the callee's facts select.
        let retention = boundary.filter(|boundary| {
            !callee
                .ty
                .after_arguments(*boundary)
                .contains_stored_reference(&self.module.types())
        });
        let read_through = self.reads_through(callee) && self.may_read_through();
        // A region-quantified parameter's result borrows only from the inputs that its type names.
        let mut current = if callback {
            Value::default()
        } else {
            value.clone()
        };
        current.regions = region_sources.and_then(call_slots);
        self.held.push(value);
        let mut non_direct_added = false;
        let mut deferred_contents: Vec<usize> = Vec::new();
        let compound_call_meta = self
            .module
            .compound_assigns
            .calls
            .get(&(
                expression.span.source,
                expression.span.start,
                expression.span.end,
            ))
            .cloned();
        type ReservedGroup = (Vec<(usize, BTreeSet<usize>)>, BTreeSet<usize>, Span, usize);
        let mut reserved_groups: Vec<ReservedGroup> = Vec::new();
        let operand_guard_mark = self.operand_guards.len();
        self.operand_guard_depth += 1;
        let eval_args_res: Result<(), Diagnostic> = (|| {
            for (index, argument) in arguments.iter().enumerate() {
                let (before_arg, after_arg) = &arg_lives[index];
                let mut step_before = before_arg.clone();
                step_before.extend(pinned.iter().copied());
                // A38 / NC20: while evaluating the key / RHS (`index == 0`) of an `Index`, `IndexMut`,
                // `IndexBorrowMut`, or `AddAssign`..`RemAssign` call, hold a shared guard on the base
                // place so it may be read but cannot be assigned, moved, or exclusively borrowed (`E1014`).
                let index_guard_meta = if index == 0
                    && let Some(id) = known
                    && let Some(index_method) = self.module.functions[id].origin.index_method
                    && arguments.len() > index_method.base_param_index()
                {
                    Some((index_method, index_method.base_param_index()))
                } else {
                    None
                };
                if let Some((_, base_index)) = index_guard_meta {
                    uses(&arguments[base_index], &mut step_before);
                }
                self.retain_after_part(&step_before);
                let mut step_live = after_arg.clone();
                step_live.extend(pinned.iter().copied());
                let index_guard = if let Some((index_method, _)) = index_guard_meta {
                    self.index_base_guard(
                        index_method,
                        arguments,
                        &step_before,
                        compound_call_meta.as_ref(),
                    )?
                } else if index == 0
                    && let [_, base_arg] = arguments.as_slice()
                    && let E::Borrow(base, true) = &base_arg.kind
                    && self
                        .module
                        .compound_assigns
                        .arena_bracket_writes
                        .contains(&(
                            expression.span.source,
                            expression.span.start,
                            expression.span.end,
                        ))
                    && known.is_some()
                {
                    let places = self.place(base, &step_before)?;
                    let mut guard = Value::default();
                    for (place, via) in &places {
                        self.access(place, via, Use::Borrow, base_arg.span)?;
                        guard.loans.insert(self.loan(
                            place.clone(),
                            false,
                            via.clone(),
                            base_arg.span,
                        ));
                    }
                    Some(guard)
                } else {
                    None
                };
                if let Some(guard) = &index_guard {
                    self.held.push(guard.clone());
                }
                let rhs_loan_mark = self.loans.len();
                // A37/A38: a base-borrowing `Index` rejects a temporary base (`BorrowOperand` of a
                // non-place, or a `$index.temp_base` local bound for evaluation order) unless the
                // instance body is proven to return only contents behind `self` (`returns_contents(id, 1)`).
                if index == 1
                    && let Some(id) = known
                    && self.module.functions[id]
                        .origin
                        .index_method
                        .is_some_and(crate::check::IndexMethodKind::is_view)
                    && let E::BorrowOperand(inner) = &argument.kind
                    && (!Self::is_place(inner)
                        || matches!(inner.kind, E::Local(lid) if self.declarations.get(&lid).is_some_and(|l| l.is_temp_index_base())))
                    && !self.facts.returns_contents(id, 1)
                {
                    return Err(self.borrow_of_temporary(inner).with_help(
                        "the result of 'x[k]' borrows 'x'; bind the value with 'let' first, as in 'let base = ...', and index 'base'",
                    ));
                }
                // GA97: an `Index` instance whose result has no region contract and may borrow the
                // key itself (not only its contents) rejects temporary keys and records a loan of
                // named key places.
                let borrow_key = index == 0
                    && known.is_some_and(|id| {
                        self.module.functions[id]
                            .origin
                            .index_method
                            .is_some_and(crate::check::IndexMethodKind::is_view)
                            && self.module.functions[id].region_sources.is_none()
                            && !self.facts.temporary(id, 0)
                            && !self.facts.returns_contents(id, 0)
                    })
                    && matches!(argument.kind, E::BorrowOperand(_));
                if borrow_key
                    && let E::BorrowOperand(inner) = &argument.kind
                    && !Self::is_place(inner)
                {
                    if index_guard.is_some() {
                        self.held.pop();
                    }
                    return Err(self.borrow_of_temporary(inner).with_help(
                        "the result of 'x[k]' borrows 'k'; bind the key with 'let' first, as in 'let key = ...', and index with 'key'",
                    ));
                }
                // GC34: an arithmetic operator instance whose result may borrow this operand
                // rejects temporary operands and borrows place operands (unless `closed`,
                // `returns_contents`, or reference-free `temporary`).
                let borrow_arith = known.is_some_and(|id| {
                    self.module.functions[id].origin.arithmetic_method
                        && expression.ty.carries_loans(&self.module.types())
                        && !(index < self.module.functions[id].parameters.len()
                            && self.facts.closed[id])
                        && !self.facts.returns_contents(id, index)
                        && (expression
                            .ty
                            .contains_stored_reference(&self.module.types())
                            || !self.facts.temporary(id, index))
                }) && matches!(argument.kind, E::BorrowOperand(_));
                let mark = self.events.as_ref().map_or(0, |events| events.len());
                let try_reserve = !borrow_arith
                    && direct_arity.is_some_and(|count| index + 1 < count)
                    && (matches!(argument.kind, E::Borrow(_, true))
                        || (matches!(
                            argument.kind,
                            E::Slice {
                                start: None,
                                end: None,
                                ..
                            }
                        ) && argument.ty.is_view()));
                if try_reserve {
                    self.just_reserved.clear();
                    self.reserving_mut_arg = true;
                }
                self.approved_exclusive_callback =
                    self.serial_callback_arity(callee, index, total_call_args);
                // A31: an argument that the callee may drop, and the temporaries of the argument,
                // are reported at the call.
                let site = self.drop_site.replace(expression.span);
                let value = if borrow_arith && let E::BorrowOperand(inner) = &argument.kind {
                    if !Self::is_place(inner) {
                        self.approved_exclusive_callback = None;
                        self.drop_site = site;
                        self.reserving_mut_arg = false;
                        return Err(self.borrow_of_temporary(inner).with_help(
                            "an operator result borrows this operand; bind it with 'let' first, or move the field reads into a helper 'def' taking 'own' parameters",
                        ));
                    }
                    self.eval_borrow_place(argument, inner, false, false, &step_live)
                } else {
                    self.eval(argument, Use::Consume, &step_live)
                };
                self.approved_exclusive_callback = None;
                self.drop_site = site;
                self.reserving_mut_arg = false;
                let newly_reserved = if try_reserve {
                    std::mem::take(&mut self.just_reserved)
                } else {
                    Vec::new()
                };
                if index_guard.is_some() {
                    self.held.pop();
                }
                let mut value = value?;
                if !value.loans.is_empty()
                    || matches!(
                        &argument.kind,
                        E::BorrowOperand(inner) if inner.ty.carries_loans(&self.module.types())
                    )
                {
                    uses(argument, &mut pinned);
                    step_live.extend(pinned.iter().copied());
                }
                if borrow_key
                    && let E::BorrowOperand(inner) = &argument.kind
                    && Self::is_place(inner)
                    && let Ok(places) = self.place(inner, &step_live)
                {
                    let exact = self.exact_place(inner);
                    for (place, via) in places {
                        let loan = self.loan(place, false, via, argument.span);
                        if exact {
                            self.exact_loans.insert(loan);
                        }
                        value.loans.insert(loan);
                    }
                }
                if !newly_reserved.is_empty() {
                    let group_ids: BTreeSet<usize> =
                        newly_reserved.iter().map(|(id, _)| *id).collect();
                    reserved_groups.push((newly_reserved, group_ids, argument.span, index));
                }
                if index == 0
                    && let Some((_, _, _, ref overlap_help)) = compound_call_meta
                {
                    for lid in rhs_loan_mark..self.loans.len() {
                        self.compound_guard_help
                            .entry(lid)
                            .or_insert_with(|| overlap_help.clone());
                    }
                }
                self.event_targets(mark, argument.span, callee);
                // A34 (`sharetype`): passing a fresh local's `Rc`/`Arc` (or `dyn`) to a callee other
                // than `Rc.get`/`Arc.get` may clone/share its block internally, so it is no longer
                // guaranteed to be unshared.
                if !self.fresh_locals.is_empty()
                    && !matches!(
                        self.builtin_called(callee),
                        Some(
                            crate::check::Builtin::RcGet
                                | crate::check::Builtin::ArcGet
                                | crate::check::Builtin::RcNew
                                | crate::check::Builtin::ArcNew
                        )
                    )
                {
                    let types = self.module.types();
                    let arg_reaches_shared = types.reaches(&argument.ty, |part| {
                        matches!(
                            part,
                            Type::Shared(
                                _,
                                crate::check::SharedKind::Rc | crate::check::SharedKind::Arc
                            ) | Type::Dyn(_)
                        )
                    });
                    if arg_reaches_shared {
                        let mut pending: Vec<usize> = value.loans.iter().copied().collect();
                        let mut seen = BTreeSet::new();
                        while let Some(cur) = pending.pop() {
                            if !seen.insert(cur) {
                                continue;
                            }
                            self.fresh_locals.remove(&self.loans[cur].place.root);
                            pending.extend(self.loans[cur].parents.iter().copied());
                        }
                        if let E::Local(id) = argument.kind {
                            self.fresh_locals.remove(&id);
                        }
                    }
                }
                // The callback runs under the lock, so a result that holds a borrow of the locked value
                // would use it after the lock is released: the value may be replaced and freed, or be
                // written by another tzroutine, by then. Only a result that is proven free of borrows made
                // inside the callback may hold borrows at all (F10). The generated function that
                // applies the builtin to its own parameters proves nothing: its callers are checked.
                // `OnceValue.get` keeps the value in the cell, which outlives any borrow: its
                // initializer may hold none, from outside either (TZ06).
                let kept = matches!(
                    self.builtin_called(callee),
                    Some(crate::check::Builtin::OnceValueGet | crate::check::Builtin::AnchorUpdate)
                );
                if let Some((returned, callback)) = &locked
                    && index == *callback
                    && returned.carries_loans(&self.module.types())
                    && (!value.closed_result[0] || (kept && !value.loans.is_empty()))
                    && !self.is_builtin_wrapper_parameter(argument)
                {
                    let builtin = self.builtin_called(callee);
                    let name = builtin.map_or("Mutex.with_lock", |b| b.name());
                    let (kind, message) = match builtin {
                        Some(crate::check::Builtin::OnceValueGet) => (
                            DiagnosticKind::MutexResultRetainsBorrow,
                            format!(
                                "{name} initializers must return values proven free of borrowed environments: the cell keeps the value after the borrowed data is gone; return an owned value, or a function that captures a copy"
                            ),
                        ),
                        Some(crate::check::Builtin::AnchorUpdate) => (
                            DiagnosticKind::AnchorValueRetainsBorrow,
                            format!(
                                "{name} callbacks must return values proven free of borrowed environments: the anchor table keeps the value beyond borrowed scopes; return an owned value, or a function that captures a copy"
                            ),
                        ),
                        Some(
                            crate::check::Builtin::AnchorRead
                            | crate::check::Builtin::AnchorReadShared,
                        ) => (
                            DiagnosticKind::AnchorResultRetainsBorrow,
                            format!(
                                "{name} results must be proven free of borrowed environments: a reference or function borrowing the anchored value would use it after the read ends; return an owned value, or a function that captures a copy"
                            ),
                        ),
                        _ => (
                            DiagnosticKind::MutexResultRetainsBorrow,
                            format!(
                                "{name} results must be proven free of borrowed environments: a function or other value that holds a borrow of the locked value would use it after the lock is released; return an owned value, or a function that captures a copy"
                            ),
                        ),
                    };
                    return Err(error(kind, message, argument.span));
                }
                if index == 0
                    && let Some(item) = &anchored
                    && item.carries_loans(&self.module.types())
                    && (!value.loans.is_empty() || matches!(argument.kind, E::BorrowOperand(_)))
                    && !self.is_builtin_wrapper_parameter(argument)
                {
                    return Err(error(
                        DiagnosticKind::AnchorValueRetainsBorrow,
                        "Anchor.create values must be proven free of borrowed environments: the anchor table keeps the value beyond borrowed scopes; pass an owned value, or a function that captures a copy",
                        argument.span,
                    ));
                }
                // A30: an `Owned.Function` owns what it captures, and `Routine.go`, `WaitGroup.go`,
                // `ErrGroup.go`, `Time.after_func` and `Context.after_func` run it later, perhaps after
                // the data it borrows is gone, without looking at its loans (D1: the check is where it
                // is made). A named function holds no loan. A lambda written here whose captures are
                // references is reported by `src/closures.rs` before this check runs; one that gets
                // here holds a loan only through a captured value, such as a function value that
                // captured a reference. A parameter of the generated function that applies the builtin
                // passes on what its callers gave it, and `eval_value` rejects those callers.
                if owned_function
                    && index == 0
                    && !value.loans.is_empty()
                    && !self.is_builtin_wrapper_parameter(argument)
                {
                    return Err(self.owned_function_holds_borrow(argument, &value, &expression.ty));
                }
                if !value.loans.is_empty() && owned_dyn_of(callee) {
                    return Err(error(
                        DiagnosticKind::DynHoldsBorrowWithoutRegion,
                        "a dyn value without a region cannot hold borrowed data; pass an owned value to Dyn.of, or name a region, as in 'dyn Shapes.Shape {r}'",
                        argument.span,
                    ));
                }
                // The item stays in the channel and is received later, perhaps on another thread and
                // after the data it borrows is gone. The type of the channel's end does not show the
                // item type (`Sender<T>` stores one integer), so no later check can see the borrow; a
                // parameter of a generated function passes on what its callers gave it, and they are
                // checked (F10).
                if index == 1
                    && let Some(item) = &sent
                    && item.carries_loans(&self.module.types())
                    && !value.loans.is_empty()
                    && !self.is_builtin_wrapper_parameter(argument)
                {
                    return Err(error(
                        DiagnosticKind::ChannelItemHoldsBorrow,
                        "a channel item cannot hold a borrow, including a borrowed function environment: it is received later, perhaps after the borrowed data is gone; send an owned value, or a function that captures a copy, or an Owned.Function built where it is sent",
                        argument.span,
                    ));
                }
                match region_sources {
                    _ if owned_call && index == 0 => {}
                    Some(sources) => {
                        non_direct_added = true;
                        current.non_direct_share = true;
                        self.argument_regions(
                            known,
                            sources,
                            slots,
                            index,
                            argument,
                            &value,
                            &mut current,
                        );
                    }
                    // The reference of `OnceValue.get` points into the cell, never into what its
                    // initializer borrowed: that was checked above to stay out of the cell.
                    None if kept && index == 1 => {}
                    None if self.builtin_called(callee)
                        == Some(crate::check::Builtin::AnchorUpdate)
                        && index == 0 => {}
                    // C17: `BumpArena.__copy_slice` and `BumpArena.__init_slice` copy or construct flat
                    // values (checked to hold no borrows), so the returned slice borrows only the arena.
                    None if self.builtin_called(callee)
                        == Some(crate::check::Builtin::BumpArenaCopySlice)
                        && index == 0 => {}
                    None if self.builtin_called(callee)
                        == Some(crate::check::Builtin::BumpArenaInitSlice)
                        && index == 1 => {}
                    // A28: `Rc.share` and its kin hold what the borrowed owner holds, when that is
                    // the body's own (`read_through`).
                    None if index == 0 && read_through => {
                        // A borrowed temporary's value already has only what the temporary holds.
                        let loans = if matches!(argument.kind, E::BorrowOperand(_)) {
                            value.loans.clone()
                        } else {
                            self.read_through(&value.loans)
                        };
                        non_direct_added = true;
                        current.non_direct_share = true;
                        current.hold(loans);
                    }
                    // A28: the callee's body never puts this argument in its result. The argument
                    // stays lent until the call returns (it is on `held`).
                    None if retention.is_some_and(|boundary| index < boundary)
                        && known.is_some_and(|id| self.facts.temporary(id, index)) => {}
                    // A31/A34 (`shareparam`): without the read-through, the result of `Rc.share`,
                    // `Arc.share`, or a helper that returns only a `Loan::share` of this parameter
                    // holds a share loan of the owner in place of what the block holds.
                    None if (index == 0 && self.reads_through(callee))
                        || (boundary.is_some_and(|b| index < b)
                            && known.is_some_and(|id| self.facts.returns_share(id, index))) =>
                    {
                        let is_direct = (matches!(
                            self.builtin_called(callee),
                            Some(crate::check::Builtin::RcShare | crate::check::Builtin::ArcShare)
                        ) || (boundary.is_some_and(|b| index < b)
                            && known.is_some_and(|id| self.facts.returns_direct_share(id, index))))
                            && self.points_at_share_source(argument);
                        let shares = self.share_loans_marked(&value.loans, is_direct);
                        if is_direct && !shares.is_empty() && !non_direct_added {
                            current.non_direct_share = false;
                        } else {
                            non_direct_added = true;
                            current.non_direct_share = true;
                        }
                        current.hold(shares);
                    }
                    // C23: `Vec.__pop_mut` (and its direct wrapper `Vec.pop_mut`) moves an owned
                    // element out of the vector without dropping anything, returning only the loans
                    // stored in the vector's contents rather than borrowing the vector.
                    None if index == 0 && self.is_vec_pop_mut(callee) => {
                        let popped = self.pop_contents_value(&value);
                        non_direct_added = true;
                        current.non_direct_share = true;
                        current.absorb(&popped);
                    }
                    None if index == 1
                        && self.builtin_called(callee)
                            == Some(crate::check::Builtin::VecPopUnchecked) =>
                    {
                        let popped = self.pop_contents_value(&value);
                        non_direct_added = true;
                        current.non_direct_share = true;
                        current.absorb(&popped);
                    }
                    // C23: a function proven to return only contents behind a `ref mut` parameter
                    // (`Vec.pop_mut`, `HashMap.insert_mut`, `HashMap.remove_mut`, ...) reads the
                    // target's stored loans right after `apply_facts` so stores made by the same call
                    // are included.
                    None if boundary.is_some_and(|b| index < b)
                        && known.is_some_and(|id| {
                            self.facts.returns_contents(id, index)
                                && matches!(
                                    self.module.functions[id].parameters[index].ty,
                                    Type::Reference(_, true)
                                )
                        }) =>
                    {
                        non_direct_added = true;
                        current.non_direct_share = true;
                        deferred_contents.push(index);
                    }
                    None => {
                        non_direct_added = true;
                        current.non_direct_share = true;
                        current.absorb(&value);
                    }
                }
                self.exclusive_argument(argument, &value, argument.span)?;
                self.held.push(value);
                // A47: activate all reserved exclusive borrows once all direct arguments have
                // been evaluated, before executing the call's store/body effects.
                if direct_arity == Some(index + 1) && !reserved_groups.is_empty() {
                    for (group, _, _, _) in &reserved_groups {
                        for (loan_id, _) in group {
                            self.reserved_loans.remove(loan_id);
                        }
                    }
                    let active = self.active();
                    for (group, group_ids, arg_span, arg_idx) in &reserved_groups {
                        for (res_loan, via) in group {
                            let place = self.loans[*res_loan].place.clone();
                            let stored_excl = self.stored_exclusive_loans(&place);
                            if !self.state.block_shares.is_empty() {
                                self.forget_block_share(place.root);
                            }
                            if !self.handed.is_empty() {
                                self.overwrite_handed(&place);
                            }
                            for &id in &active {
                                if id == *res_loan || group_ids.contains(&id) || via.contains(&id) {
                                    continue;
                                }
                                let other = &self.loans[id];
                                let other_stored_excl = self.stored_exclusive_loans(&other.place);
                                if !other.place.overlaps(&place)
                                    && !self.reborrows_stored_exclusive(id, &stored_excl)
                                    && !self
                                        .reborrows_stored_exclusive(*res_loan, &other_stored_excl)
                                {
                                    continue;
                                }
                                let other_span = other.span;
                                if let Some(ty) = other.view.clone() {
                                    self.require_copy(&ty);
                                    if self.is_copy(&ty) {
                                        continue;
                                    }
                                }
                                if !self.reported.contains(&place.root) {
                                    let use_other =
                                        id > *res_loan && other_span.end > other_span.start;
                                    let (primary_loan, span) = if use_other {
                                        (*res_loan, other_span)
                                    } else {
                                        (id, *arg_span)
                                    };
                                    let borrowed_here = self.loans[primary_loan].span;
                                    if !self.borrow_conflict_reported(span, borrowed_here) {
                                        let diagnostic = self.conflict(primary_loan, span);
                                        self.report(&place, diagnostic)?;
                                    }
                                }
                            }
                            for (other_idx, other_arg) in arguments[..=index].iter().enumerate() {
                                if other_idx == *arg_idx {
                                    continue;
                                }
                                if let E::BorrowOperand(inner) = &other_arg.kind
                                    && Self::is_place(inner)
                                {
                                    let arg_excl: BTreeSet<usize> = self.held
                                        [start + 1 + other_idx]
                                        .loans
                                        .iter()
                                        .copied()
                                        .filter(|&l| {
                                            self.loans[l].mutable
                                                && !self.held[start + 1 + other_idx]
                                                    .through
                                                    .contains(&l)
                                        })
                                        .collect();
                                    if self.reborrows_stored_exclusive(*res_loan, &arg_excl)
                                        && !self.reported.contains(&place.root)
                                    {
                                        let span = if other_idx > *arg_idx {
                                            other_arg.span
                                        } else {
                                            *arg_span
                                        };
                                        let diagnostic = self.conflict(*res_loan, span);
                                        self.report(&place, diagnostic)?;
                                    }
                                }
                            }
                        }
                    }
                    reserved_groups.clear();
                }
                if boundary == Some(index + 1) {
                    let id = known.unwrap();
                    self.store_arguments(id, arguments, start, expression.span)?;
                    // A31: what the callee's body stores where its arguments reach, before a closed
                    // result drops the arguments' loans.
                    if self.tracks_stores()
                        && self
                            .facts
                            .stores
                            .get(id)
                            .is_some_and(|facts| !facts.is_empty())
                    {
                        let mut held: Vec<Arg<'_>> = Vec::with_capacity(index + 1);
                        for (at, argument) in arguments[..=index].iter().enumerate() {
                            let value = self.held[start + 1 + at].clone();
                            held.push(self.argument(argument, value, &step_live));
                        }
                        self.apply_facts(id, &held, expression.span, 0);
                    }
                    for &arg_index in &deferred_contents {
                        let popped = self.pop_contents_value(&self.held[start + 1 + arg_index]);
                        current.absorb(&popped);
                    }
                    if self.facts.closed[id]
                        || !callee
                            .ty
                            .after_arguments(index + 1)
                            .carries_loans(&self.module.types())
                    {
                        current = Value::default();
                    }
                    self.held.truncate(start);
                    self.held.push(current.clone());
                }
            }
            Ok(())
        })();
        self.operand_guard_depth -= 1;
        self.operand_guards.truncate(operand_guard_mark);
        for (group, _, _, _) in &reserved_groups {
            for (loan_id, _) in group {
                self.reserved_loans.remove(loan_id);
            }
        }
        eval_args_res?;
        if self.tracks_stores() {
            let mut call_live = live.clone();
            call_live.extend(pinned.iter().copied());
            self.call_stores(
                callee,
                arguments,
                known,
                boundary,
                start,
                expression.span,
                &call_live,
            );
        }
        if expression.ty.carries_loans(&self.module.types()) {
            // An item that a receiver takes out of a channel was checked when it went in: it holds
            // no borrow, and it was moved out of the channel, so it does not borrow the receiver.
            result = if received { Value::default() } else { current };
            // A reference that no argument lent can only point at static data, which no call
            // result outlives (D11 Phase 2); a callee returns only borrows of its inputs.
            if !received {
                self.hold_static_reference(&mut result, &expression.ty, expression.span);
            }
            result.closed_result =
                std::array::from_fn(|index| self.callback_returns_closed(expression, index + 1));
        }
        self.held.truncate(start);
        Ok(result)
    }

    fn hold_static_reference(&mut self, result: &mut Value, ty: &Type, span: Span) {
        if result.loans.is_empty() && ty.contains_stored_reference(&self.module.types()) {
            let loan = self.loan(
                Place {
                    root: STATIC_ROOT,
                    fields: Vec::new(),
                    through_drop: false,
                    non_record_step: false,
                    element_step: false,
                },
                false,
                BTreeSet::new(),
                span,
            );
            result.hold([loan]);
            for slot in result.regions.iter_mut().flat_map(|slots| slots.iter_mut()) {
                slot.insert(loan);
            }
        }
    }

    fn eval_borrow_place(
        &mut self,
        expression: &TypedExpr,
        value: &TypedExpr,
        mutable: bool,
        reserve_this: bool,
        during: &BTreeSet<usize>,
    ) -> Result<Value, Diagnostic> {
        let mut result = Value::default();
        let key = std::ptr::from_ref(expression) as usize;
        // A31: whether the places of this borrow are the parts that it borrows.
        let exact = self.exact_place(value);
        self.last_deref_all_through = false;
        let places = if mutable {
            self.shared_exclusive(value, expression.span)?;
            self.exclusive_places(value, during)?
        } else {
            self.place(value, during)?
        };
        let reborrows_contents = self.checking_contents
            && !mutable
            && matches!(value.kind, E::Dereference(_))
            && self.last_deref_all_through;
        let borrow_key = (
            expression.span.source,
            expression.span.start,
            expression.span.end,
        );
        for (place, via) in places {
            if mutable
                && let Some((leaves, seen)) = self.tuple_assign_stack.last_mut()
                && leaves.contains(&borrow_key)
            {
                let mut tracked = place.clone();
                if !tracked.fields.contains(&ELEMENT) {
                    tracked.fields.push(ELEMENT);
                }
                if let Some((_, prev_span)) = seen.iter().find(|(prev, _)| {
                    prev.overlaps(&tracked)
                        && (!prev.fields.contains(&ELEMENT) || !tracked.fields.contains(&ELEMENT))
                }) {
                    let diagnostic = Diagnostic::of(
                        DiagnosticKind::BorrowConflict,
                        "cannot assign to duplicate or overlapping places in the same tuple assignment",
                        expression.span,
                    )
                    .related(
                        RelatedRole::Note,
                        "first assigned here in the same tuple assignment",
                        *prev_span,
                    );
                    self.report(&place, diagnostic)?;
                    continue;
                }
                seen.push((tracked, expression.span));
            }
            self.access(
                &place,
                &via,
                if mutable { Use::MutBorrow } else { Use::Borrow },
                expression.span,
            )?;
            self.borrow_event(&place, via.is_empty(), mutable, expression.span);
            if reborrows_contents {
                for id in via {
                    result.loans.insert(id);
                    result.through.insert(id);
                }
                continue;
            }
            // The place of an exact borrow is of the borrowed value's type, as far as
            // `place_type` reads it (unwrapping `Rc`/`Arc`, A34 `rcgetpart`).
            let expected_ty = {
                let mut ty = value.ty.clone();
                while let Type::Shared(
                    inner,
                    crate::check::SharedKind::Rc | crate::check::SharedKind::Arc,
                ) = ty
                {
                    ty = *inner;
                }
                without_views(&ty)
            };
            let typed = self.place_type(&place).is_none_or(|ty| ty == expected_ty);
            let saved_via = reserve_this.then(|| via.clone());
            let loan = self.loan(place, mutable, via, expression.span);
            if let Some(saved_via) = saved_via {
                self.reserved_loans.insert(loan);
                self.just_reserved.push((loan, saved_via));
            }
            if exact && typed {
                self.exact_loans.insert(loan);
            }
            result.loans.insert(loan);
        }
        if exact {
            self.borrow_loans
                .entry(key)
                .or_default()
                .extend(result.loans.iter().copied());
        } else {
            self.inexact_borrows.insert(key);
        }
        Ok(result)
    }

    pub(in crate::ownership) fn eval_lambda(
        &mut self,
        expression: &TypedExpr,
        live: &BTreeSet<usize>,
    ) -> Result<Value, Diagnostic> {
        let E::Lambda(lam) = &expression.kind else {
            unreachable!("eval dispatches lambdas here")
        };
        let (parameters, captures, body, recursive) =
            (&lam.parameters, &lam.captures, &lam.body, &lam.recursive);
        let mut during = live.clone();
        uses(expression, &mut during);
        let mut result = Value {
            closed_result: std::array::from_fn(|index| {
                self.callback_returns_closed(expression, index + 1)
            }),
            ..Value::default()
        };
        // The functions of a `let rec` group are in scope in the body like captured function values.
        let locals: Vec<_> = captures.iter().chain(recursive).chain(parameters).collect();
        let captured = locals.len() - parameters.len();
        // A lambda of a body that reads nothing through reads nothing through either
        // (`lending_bodies`).
        let lends_mutable = self.body_lends_mutable().then_some(true);
        self.copy_variables.extend(check_body_with_growth(
            self.module,
            locals.into_iter(),
            body,
            self.infer,
            self.facts,
            matches!(expression.ty, Type::Once(_)),
            false,
            Contract {
                lends_mutable,
                captures: captured,
                field_borrows: self.field_borrows,
                in_std: self.in_std,
                ..Contract::default()
            },
            self.recovered,
            None,
            None,
            self.growth_stats,
        )?);
        self.capture_loans(expression, &during, &mut result)?;
        Ok(result)
    }

    /// Evaluates the captures of the lambda `expression` into the loans of its function value. It
    /// is a function of its own so that a lambda in a lambda does not pay for its locals on the
    /// stack while the body is checked.
    pub(in crate::ownership) fn capture_loans(
        &mut self,
        expression: &TypedExpr,
        during: &BTreeSet<usize>,
        result: &mut Value,
    ) -> Result<(), Diagnostic> {
        let E::Lambda(lam) = &expression.kind else {
            unreachable!("eval dispatches lambdas here")
        };
        let (captures, recursive) = (&lam.captures, &lam.recursive);
        let types = self.module.types();
        let span_key = (
            expression.span.source,
            expression.span.start,
            expression.span.end,
        );
        for capture in captures {
            let value = if let Type::Reference(inner, true) = &capture.ty {
                if let Type::ArrayView(element) = inner.as_ref() {
                    let deref_place = TypedExpr {
                        kind: E::Dereference(Box::new(TypedExpr {
                            kind: E::Local(capture.id),
                            ty: capture.ty.clone(),
                            span: expression.span,
                        })),
                        ty: Type::Array(element.clone()),
                        span: expression.span,
                    };
                    TypedExpr {
                        ty: capture.ty.clone(),
                        kind: E::Slice {
                            value: Box::new(deref_place),
                            start: None,
                            end: None,
                        },
                        span: expression.span,
                    }
                } else {
                    let place = if self
                        .module
                        .compound_assigns
                        .exclusive_capture_borrows
                        .contains(&(span_key, capture.id))
                    {
                        TypedExpr {
                            kind: E::Local(capture.id),
                            ty: (**inner).clone(),
                            span: expression.span,
                        }
                    } else {
                        TypedExpr {
                            kind: E::Dereference(Box::new(TypedExpr {
                                kind: E::Local(capture.id),
                                ty: capture.ty.clone(),
                                span: expression.span,
                            })),
                            ty: (**inner).clone(),
                            span: expression.span,
                        }
                    };
                    TypedExpr {
                        ty: capture.ty.clone(),
                        kind: E::Borrow(Box::new(place), true),
                        span: expression.span,
                    }
                }
            } else {
                let local_expr = if let Some(decl) = self.declarations.get(&capture.id)
                    && let Type::Reference(inner, true) = &decl.ty
                    && inner.as_ref() == &capture.ty
                {
                    TypedExpr {
                        kind: E::Dereference(Box::new(TypedExpr {
                            kind: E::Local(capture.id),
                            ty: decl.ty.clone(),
                            span: expression.span,
                        })),
                        ty: capture.ty.clone(),
                        span: expression.span,
                    }
                } else {
                    TypedExpr {
                        kind: E::Local(capture.id),
                        ty: capture.ty.clone(),
                        span: expression.span,
                    }
                };
                // A `let rec` function holds a shared borrow of what it captures, unless the capture
                // copies for free or is a function value, which the lowering expands (B09). So the
                // functions of a group can capture one value, and none of them moves it.
                if recursive.is_empty()
                    || matches!(capture.ty, Type::Function(..))
                    || (capture.ty.is_copy(&types) && !capture.ty.needs_drop(&types))
                {
                    local_expr
                } else {
                    TypedExpr {
                        ty: Type::Reference(Box::new(capture.ty.clone()), false),
                        kind: E::Borrow(Box::new(local_expr), false),
                        span: expression.span,
                    }
                }
            };
            let value = self.eval(&value, Use::Consume, during)?;
            if matches!(expression.ty, Type::Once(_)) && !value.loans.is_empty() {
                return Err(error(
                    DiagnosticKind::TaskCaptureRetainsBorrow,
                    "the captures of a tzroutine cannot retain borrowed values, including borrowed function environments",
                    expression.span,
                ));
            }
            result.absorb(&value);
        }
        Ok(())
    }

    pub(in crate::ownership) fn eval_value(
        &mut self,
        expression: &TypedExpr,
        usage: Use,
        live: &BTreeSet<usize>,
    ) -> Result<Value, Diagnostic> {
        if Self::is_place(expression)
            && !matches!(expression.kind, E::Index(ref value, _) if value.ty.is_string())
        {
            return self.read_place(expression, usage, live);
        }
        let usage = Use::Consume;
        let mut during = live.clone();
        uses(expression, &mut during);
        let mut result = Value::default();
        match &expression.kind {
            E::Function(crate::check::FunctionRef::Builtin(instance))
                if instance.builtin.is_parallel() =>
            {
                return Err(error(DiagnosticKind::MustApplyDirectly,
                    "parallel operations must be fully applied directly; their ownership boundary cannot be erased into an ordinary function value",
                    expression.span,
                ));
            }
            // A result that may hold a borrow is checked at the direct call, so the builtin
            // cannot be applied in stages or kept as a function value then.
            E::Function(_)
                if self
                    .locked_result(expression)
                    .is_some_and(|(returned, _)| returned.carries_loans(&self.module.types())) =>
            {
                let name = self.builtin_called(expression).map_or("Mutex.with_lock", |b| b.name());
                return Err(error(DiagnosticKind::MustApplyDirectly,
                    format!("{name} must be fully applied directly when its result may hold borrowed values, so that the result can be checked: call it with the lock and the callback together"),
                    expression.span,
                ));
            }
            // The same for the item of `DataChannel.send`, `Channel.send` and `Channel.try_send`.
            E::Function(_)
                if self
                    .sent_item(expression)
                    .is_some_and(|item| item.carries_loans(&self.module.types())) =>
            {
                let builtin = self.builtin_called(expression).expect("a send builtin");
                let end = if builtin.is_data_channel() { "sender" } else { "channel" };
                return Err(error(DiagnosticKind::MustApplyDirectly,
                    format!("{} must be fully applied directly when its item may hold a borrow, so that the item can be checked: call it with the {end} and the item together", builtin.name()),
                    expression.span,
                ));
            }
            E::Function(_)
                if self
                    .anchored_value(expression)
                    .is_some_and(|item| item.carries_loans(&self.module.types())) =>
            {
                return Err(error(
                    DiagnosticKind::MustApplyDirectly,
                    "Anchor.create must be applied directly when its value may hold a borrow, so that the value can be checked: call it with the value directly",
                    expression.span,
                ));
            }
            // `Owned.function` checks its argument at the direct call (A30); as a function value,
            // the borrows of its argument would pass into an `Owned.Function` unchecked.
            E::Function(_)
                if self.builtin_called(expression)
                    == Some(crate::check::Builtin::OwnedFunction) =>
            {
                return Err(error(DiagnosticKind::MustApplyDirectly,
                    "Owned.function must be applied directly, so that its argument can be checked for borrows: call it with the function value together",
                    expression.span,
                ));
            }
            E::Function(_) | E::GenericFunction(..) | E::Method(..) | E::TypeFunction(..) => {
                result.closed_result = std::array::from_fn(|index| {
                    self.callback_returns_closed(expression, index + 1)
                });
            }
            E::Break | E::Continue => {
                self.eval_loop_jump(matches!(expression.kind, E::Break), expression.span)?;
            }
            E::Return(value) => {
                result = self.eval_return(value, live, expression.span)?;
            }
            E::Checked(value) => {
                result = self.eval(value, Use::Consume, live)?;
                self.raise_edge(expression.span)?;
            }
            E::Try(handled) => {
                result = self.eval_try(handled, live, expression.span)?;
            }
            E::Reraise => {
                self.raise_edge(expression.span)?;
                self.reachable = false;
            }
            E::RaisedException => {}
            E::BorrowOperand(value) => {
                result = self.eval_read_with_holder_guard(value, &during, expression.span)?;
            }
            E::Slice { value, start, end } if expression.ty.is_view() => {
                result = self.exclusive_slice(value, start, end, &during, expression.span)?;
            }
            E::Slice { value, start, end } => {
                self.last_deref_all_through = false;
                let places = self.place(value, &during)?;
                let reborrows_contents = self.checking_contents
                    && matches!(value.kind, E::Dereference(_))
                    && self.last_deref_all_through;
                for (place, via) in places {
                    self.access(&place, &via, Use::Borrow, expression.span)?;
                    self.borrow_event(&place, via.is_empty(), false, expression.span);
                    if reborrows_contents {
                        for id in via {
                            result.loans.insert(id);
                            result.through.insert(id);
                        }
                        continue;
                    }
                    result
                        .loans
                        .insert(self.loan(place, false, via, expression.span));
                }
                self.held.push(result.clone());
                let bounds: Vec<&TypedExpr> =
                    start.as_deref().into_iter().chain(end.as_deref()).collect();
                let bound_lives = part_liveness(self.module, bounds.iter().copied(), live);
                let mut pinned = BTreeSet::new();
                if !result.loans.is_empty() {
                    uses(value, &mut pinned);
                }
                for (bound, (before, after)) in bounds.into_iter().zip(&bound_lives) {
                    let mut step_before = before.clone();
                    step_before.extend(pinned.iter().copied());
                    self.retain_after_part(&step_before);
                    let mut step_after = after.clone();
                    step_after.extend(pinned.iter().copied());
                    let bound_val = self.eval(bound, Use::Consume, &step_after)?;
                    if !bound_val.loans.is_empty() {
                        uses(bound, &mut pinned);
                    }
                }
                self.held.pop();
            }
            E::Borrow(value, mutable) => {
                let reserve_this = std::mem::take(&mut self.reserving_borrow) && *mutable;
                let key = std::ptr::from_ref(expression) as usize;
                if !*mutable
                    && let Some(&temp_id) = self.rvalue_temps.get(&key)
                {
                    let local = self.declarations[&temp_id];
                    let mark = self.hidden_log.len();
                    let site = self.drop_site.replace(expression.span);
                    self.bound_next = true;
                    let value_result = self.eval(value, Use::Consume, &during);
                    self.drop_site = site;
                    let mut value_result = value_result?;
                    self.note_pointing(local, value, &value_result);
                    self.absorb_hidden(mark, &mut value_result, &local.ty, Some(value));
                    self.drop_stores(&value_result, &local.ty, local.span, None, Some(value));
                    if let Some(parts) = self.parameter_parts(value) {
                        self.local_param_parts.insert(temp_id, parts);
                    }
                    if self.is_fresh_non_shared(value) {
                        self.fresh_locals.insert(temp_id);
                    }
                    self.note_block_share(temp_id, value);
                    self.state.locals.insert(temp_id, (local, value_result));
                    self.note_binding(temp_id);
                    self.drop_keeps_self(temp_id, &local.ty, local.span);
                    if let Some(frame) = self.stmt_temps.last_mut() {
                        frame.push(temp_id);
                    }
                    let place = Place {
                        root: temp_id,
                        fields: Vec::new(),
                        through_drop: false,
                        non_record_step: false,
                        element_step: false,
                    };
                    let via = BTreeSet::new();
                    self.access(&place, &via, Use::Borrow, expression.span)?;
                    self.borrow_event(&place, true, false, expression.span);
                    let loan = self.loan(place, false, via, expression.span);
                    self.exact_loans.insert(loan);
                    result.loans.insert(loan);
                    self.borrow_loans
                        .entry(key)
                        .or_default()
                        .insert(loan);
                } else {
                    result = self.eval_borrow_place(expression, value, *mutable, reserve_this, &during)?;
                }
            }
            E::Assign(place, value) => {
                self.shared_exclusive(place, expression.span)?;
                let assigned = &**value;
                let whole_local = matches!(place.kind, E::Local(_));
                let mut after_value = live.clone();
                if whole_local {
                    if let E::Local(id) = place.kind
                        && self.loop_flows.is_empty()
                        && self.try_flows.is_empty()
                    {
                        after_value.remove(&id);
                        let mut before = after_value.clone();
                        live_before(self.module, value, &mut before);
                        self.retain_after_part(&before);
                    }
                } else {
                    live_before(self.module, place, &mut after_value);
                }
                let value = if let Some((op, target_span, target_name)) = self
                    .module
                    .compound_assigns
                    .assigns
                    .get(&(
                        expression.span.source,
                        expression.span.start,
                        expression.span.end,
                    ))
                    .cloned()
                {
                    let inner_val = match &value.kind {
                        E::Checked(inner) => inner.as_ref(),
                        _ => value,
                    };
                    if let E::Binary(_, read_place, rhs) = &inner_val.kind {
                        let help_text = format!(
                            "the right side of '{}' cannot change {}; compute it into a 'let' first",
                            op.compound_symbol(),
                            target_name
                                .as_deref()
                                .map_or_else(|| "the target".to_owned(), |n| format!("'{n}'"))
                        );
                        let mut guard = Value::default();
                        let guard_places = self.exclusive_places(place, &during)?;
                        for (gplace, via) in &guard_places {
                            self.access(gplace, via, Use::Borrow, target_span)?;
                            let lid =
                                self.loan(gplace.clone(), false, via.clone(), target_span);
                            self.compound_guard_help.insert(lid, help_text.clone());
                            guard.loans.insert(lid);
                        }
                        let mut mut_ref_roots = BTreeSet::new();
                        self.place_ref_roots(place, &mut mut_ref_roots);
                        for root in mut_ref_roots {
                            let rplace = Place {
                                root,
                                fields: Vec::new(),
                                through_drop: false,
                                non_record_step: false,
                                element_step: false,
                            };
                            let via = BTreeSet::new();
                            self.access(&rplace, &via, Use::Borrow, target_span)?;
                            let lid = self.loan(rplace, false, via, target_span);
                            self.compound_guard_help.insert(lid, help_text.clone());
                            guard.loans.insert(lid);
                        }
                        let right_usage = if rhs.ty.is_string()
                            && matches!(rhs.kind, E::ReferenceOperand(_))
                        {
                            Use::Read
                        } else {
                            Use::Consume
                        };
                        let left_usage = if read_place.ty.is_string()
                            && matches!(read_place.kind, E::ReferenceOperand(_))
                        {
                            Use::Read
                        } else {
                            Use::Consume
                        };
                        self.held.push(guard);
                        let rhs_res = self.eval(rhs, right_usage, &during);
                        self.held.pop();
                        let rhs_val = rhs_res?;
                        self.held.push(rhs_val);
                        let read_res = self.eval(read_place, left_usage, &during);
                        self.held.pop();
                        let _ = read_res?;
                        Value::default()
                    } else {
                        self.eval(value, Use::Consume, &after_value)?
                    }
                } else {
                    self.eval(value, Use::Consume, &after_value)?
                };
                self.held.push(value.clone());
                let mut write_live = if whole_local {
                    after_value.clone()
                } else {
                    live.clone()
                };
                if !value.loans.is_empty() {
                    uses(assigned, &mut write_live);
                }
                let mut place_live = write_live.clone();
                if !whole_local {
                    live_before(self.module, place, &mut place_live);
                }
                self.retain_after_part(&place_live);
                let target_span = place.span;
                let assign_key = (
                    expression.span.source,
                    expression.span.start,
                    expression.span.end,
                );
                let is_array_at_mut = {
                    let mut cur = place;
                    loop {
                        match &cur.kind {
                            E::Field(inner, _)
                            | E::Dereference(inner)
                            | E::ReferenceOperand(inner)
                            | E::Borrow(inner, true)
                            | E::Block { result: inner, .. } => cur = inner,
                            E::Call(callee, _) => {
                                if builtin_called(self.module, callee)
                                    == Some(crate::check::Builtin::ArrayAtMut)
                                {
                                    break true;
                                }
                                break match &callee.kind {
                                    E::Function(crate::check::FunctionRef::User(id))
                                    | E::GenericFunction(id, _) => {
                                        let func = &self.module.functions[*id];
                                        func.origin.module == crate::ModuleOrigin::Std
                                            && func.module == "Arena"
                                            && (func.name == "at_mut"
                                                || func.name.starts_with("at_mut.$mono."))
                                    }
                                    _ => false,
                                };
                            }
                            _ => break false,
                        }
                    }
                };
                let target_places = self.exclusive_places(place, &place_live)?;
                if !whole_local {
                    if let Some(root) = place_root(place) {
                        write_live.insert(root);
                    }
                    self.retain_after_part(&write_live);
                }
                for (place, via) in target_places {
                    if let Some((leaves, seen)) = self.tuple_assign_stack.last_mut()
                        && leaves.contains(&assign_key)
                    {
                        let mut tracked = place.clone();
                        if is_array_at_mut && !tracked.fields.contains(&ELEMENT) {
                            tracked.fields.push(ELEMENT);
                        }
                        if let Some((_, prev_span)) = seen.iter().find(|(prev, _)| {
                            prev.overlaps(&tracked)
                                && (!prev.fields.contains(&ELEMENT)
                                    || !tracked.fields.contains(&ELEMENT))
                        }) {
                            let diagnostic = Diagnostic::of(
                                DiagnosticKind::BorrowConflict,
                                "cannot assign to duplicate or overlapping places in the same tuple assignment",
                                target_span,
                            )
                            .related(
                                RelatedRole::Note,
                                "first assigned here in the same tuple assignment",
                                *prev_span,
                            );
                            self.report(&place, diagnostic)?;
                            continue;
                        }
                        seen.push((tracked, target_span));
                    }
                    if !unmarked_fields(&place).is_empty() {
                        self.access(&place, &via, Use::Borrow, expression.span)?;
                    }
                    // A31: an assignment of a whole local drops the old value, with the borrows
                    // of its own parts that it keeps (`replaced_value`).
                    let part = if via.is_empty() && !place.fields.is_empty() {
                        self.replaced_part(&place)
                    } else {
                        None
                    };
                    let saved = if via.is_empty() && place.fields.is_empty() {
                        self.replaced_value(place.root, expression.span)?
                    } else if let Some(part) = &part {
                        self.replaced_field(&place, part, expression.span)?
                    } else {
                        if place.fields.is_empty() && self.external.contains(&place.root) {
                            self.replaced_target(place.root, expression.span)?;
                        }
                        None
                    };
                    let written = self.access(&place, &via, Use::Write, expression.span);
                    if let Some(saved) = saved
                        && let Some((_, stored)) = self.state.locals.get_mut(&place.root)
                    {
                        *stored = saved;
                    }
                    written?;
                    if value.loans.iter().any(|id| {
                        let source = &self.loans[*id].place;
                        source.overlaps(&place)
                            || (!unmarked_fields(&place).is_empty()
                                && source.root == place.root)
                    })
                    {
                        return Err(error(DiagnosticKind::SelfReferentialStore,
                            "cannot store a reference inside its own owner",
                            expression.span,
                        ));
                    }
                    self.state.moved.retain(|moved, _| !moved.overlaps(&place));
                    self.state.moved_always.remove(&place.root);
                    self.state
                        .generic_moves
                        .retain(|moved, _| !moved.overlaps(&place));
                    if via.is_empty() {
                        let (local, stored) = self.state.locals.get_mut(&place.root).unwrap();
                        let ty = local.ty.clone();
                        let whole = place.fields.is_empty();
                        let old = if whole {
                            self.state.cleared.remove(&place.root);
                            Some(std::mem::replace(stored, value.clone()))
                        } else if part.is_some() {
                            // The replaced part holds all that the local holds.
                            let mut new = value.clone();
                            new.regions = None;
                            new.closed_result = [false; 3];
                            Some(std::mem::replace(stored, new))
                        } else {
                            join(stored, value.clone());
                            stored.regions = None;
                            stored.closed_result = [false; 3];
                            None
                        };
                        // A31: the old value is dropped, and a value that may run code when it
                        // is dropped now holds what was stored (A28's `dropped`), which its drop
                        // may store where it reaches.
                        match old {
                            Some(old) => {
                                let replaced = self.replaced_root.replace(place.root);
                                self.drop_stores(&old, &ty, expression.span, None, None);
                                self.replaced_root = replaced;
                            }
                            None => {
                                let owner = self.state.locals[&place.root].1.clone();
                                self.drop_stores(&owner, &ty, expression.span, None, None);
                            }
                        }
                        if whole {
                            self.note_block_share(place.root, assigned);
                        }
                        self.drop_keeps_self(place.root, &ty, expression.span);
                        if self.dropped.is_some() && !value.loans.is_empty() && self.drop_runs(&ty) {
                            self.dropped
                                .as_mut()
                                .expect("checked above")
                                .extend(&value.loans);
                        }
                    } else if !value.loans.is_empty() {
                        self.store_through(&place, &value, expression.span)?;
                    }
                }
                self.held.pop();
            }
            E::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let tail_bound = self.tail_bound;
                let mut then_live = live.clone();
                live_before(self.module, then_branch, &mut then_live);
                let mut else_live = live.clone();
                live_before(self.module, else_branch, &mut else_live);
                let mut branch_live = then_live.clone();
                branch_live.extend(else_live.iter().copied());
                self.eval_scoped(condition, Use::Consume, &branch_live)?;
                let before = self.state.clone();
                let before_reachable = self.reachable;
                self.retain_after_part(&then_live);
                self.bound_next = tail_bound;
                let then_value = self.eval_scoped(then_branch, usage, live)?;
                let then_state = self.state.clone();
                let then_reachable = self.reachable;
                self.state = before;
                self.reachable = before_reachable;
                self.retain_after_part(&else_live);
                self.bound_next = tail_bound;
                let else_value = self.eval_scoped(else_branch, usage, live)?;
                result.closed_result = std::array::from_fn(|index| {
                    then_value.closed_result[index] && else_value.closed_result[index]
                });
                let else_reachable = self.reachable;
                if then_reachable || else_reachable {
                    result.non_direct_share = false;
                }
                if else_reachable {
                    join(&mut result, else_value);
                }
                self.merge_reachable(&then_state, then_reachable);
                if then_reachable {
                    join(&mut result, then_value);
                }
            }
            E::Binary(BinaryOp::And | BinaryOp::Or, left, right) => {
                let mut right_live = live.clone();
                live_before(self.module, right, &mut right_live);
                let mut left_after = live.clone();
                left_after.extend(right_live.iter().copied());
                self.eval_scoped(left, Use::Consume, &left_after)?;
                let before = self.state.clone();
                let before_reachable = self.reachable;
                self.retain_after_part(&right_live);
                self.eval_scoped(right, Use::Consume, live)?;
                self.merge_reachable(&before, before_reachable);
            }
            E::Closure(id, captures) => {
                result.closed_result = std::array::from_fn(|index| {
                    self.callback_returns_closed(expression, index + 1)
                });
                let capture_lives = part_liveness(self.module, captures.iter(), live);
                let mut pinned = BTreeSet::new();
                let mut bound = Vec::with_capacity(captures.len());
                for (index, capture) in captures.iter().enumerate() {
                    let (before, after) = &capture_lives[index];
                    if index > 0 {
                        let mut step_before = before.clone();
                        step_before.extend(pinned.iter().copied());
                        self.retain_after_part(&step_before);
                    }
                    let mut step_after = after.clone();
                    step_after.extend(pinned.iter().copied());
                    // A31: whether the capture is an immutable local that points at its loans'
                    // places here, where the lambda is made (`bound_value`).
                    let pointing = match &capture.kind {
                        E::Local(local_id) => Some(self.pointing_local(*local_id)),
                        _ => None,
                    };
                    let value = self.eval(capture, Use::Consume, &step_after)?;
                    if !value.loans.is_empty() {
                        uses(capture, &mut pinned);
                    }
                    if matches!(expression.ty, Type::Once(_)) && !value.loans.is_empty() {
                        return Err(error(DiagnosticKind::TaskCaptureRetainsBorrow,
                            "the captures of a tzroutine cannot retain borrowed values, including borrowed function environments",
                            expression.span,
                        ));
                    }
                    if let Some(pointing) = pointing {
                        self.note_capture(capture, pointing, &value);
                    }
                    result.absorb(&value);
                    bound.push(self.argument(capture, value, &step_after));
                }
                if self.tracks_stores() && !bound.is_empty() {
                    self.bound_calls(*id, &bound, expression.span);
                }
            }
            E::RoutineGo(value) => {
                self.eval(value, Use::Consume, &during)?;
            }
            // A select (TZ04): the arms in order. A channel is lent until the wait, so a later
            // arm cannot consume it, and a send's value goes into the select (it is dropped there
            // when its arm is not chosen), so it holds no borrow, as the item of `Channel.send`
            // does. A false guard skips its arm's channel and value, which are then a branch, as
            // the right of `&&` is. What comes out holds none.
            E::SelectWait(wait) => {
                let start = self.held.len();
                // A place stays lent through one loan of it: an arm on a channel that an earlier
                // arm lends adds no loan, so a select of many arms on one channel stays linear.
                let mut lent = BTreeSet::new();
                for arm in &wait.arms {
                    if let Some(guard) = &arm.guard {
                        self.eval_scoped(guard, Use::Consume, &during)?;
                    }
                    let skipped = arm
                        .guard
                        .is_some()
                        .then(|| (self.state.clone(), self.reachable));
                    let mut channel = self.eval(&arm.channel, Use::Consume, &during)?;
                    channel.loans.retain(|id| {
                        let loan = &self.loans[*id];
                        lent.insert((loan.place.clone(), loan.mutable))
                    });
                    if !channel.loans.is_empty() {
                        self.held.push(channel);
                    }
                    if let Some(value) = &arm.send {
                        let sent = self.eval_scoped(value, Use::Consume, &during)?;
                        if arm.item.carries_loans(&self.module.types()) && !sent.loans.is_empty() {
                            return Err(error(
                                DiagnosticKind::ChannelItemHoldsBorrow,
                                "a channel item cannot hold a borrow, including a borrowed function environment: it is received later, perhaps after the borrowed data is gone; send an owned value, or a function that captures a copy, or an Owned.Function built where it is sent",
                                value.span,
                            ));
                        }
                    }
                    if let Some((before, before_reachable)) = skipped {
                        self.merge_reachable(&before, before_reachable);
                    }
                }
                self.held.truncate(start);
            }
            E::StructuralCompare(_, arguments)
            | E::StructuralHash(arguments)
            | E::StructuralDisplay(arguments) => {
                let arg_lives = part_liveness(self.module, arguments.iter(), live);
                let mut pinned = BTreeSet::new();
                let mut values = Vec::with_capacity(arguments.len());
                for (index, argument) in arguments.iter().enumerate() {
                    let (before, after) = &arg_lives[index];
                    if index > 0 {
                        let mut step_before = before.clone();
                        step_before.extend(pinned.iter().copied());
                        self.retain_after_part(&step_before);
                    }
                    let mut step_after = after.clone();
                    step_after.extend(pinned.iter().copied());
                    let value = self.eval(argument, Use::Consume, &step_after)?;
                    if !value.loans.is_empty() {
                        uses(argument, &mut pinned);
                    }
                    values.push(value);
                }
                // A31: they run the methods of the dyn values that they reach, and the method of
                // each element type (`Eq.eq`, `Hash.hash` or `Display.display`: the function
                // values after the operands), with references to the elements of the operands.
                let types = self.module.types();
                if self.tracks_stores() {
                    let operands: Vec<Arg<'_>> = arguments
                        .iter()
                        .zip(values)
                        .map(|(argument, value)| Arg::of(Some(argument), value))
                        .collect();
                    if arguments
                        .iter()
                        .any(|argument| types.reaches(&argument.ty, |ty| matches!(ty, Type::Dyn(_))))
                    {
                        self.apply_opaque(None, &operands, expression.span, false, None);
                    }
                    let compared = operands
                        .iter()
                        .take_while(|operand| {
                            !matches!(
                                operand.expression.map(|e| &e.ty),
                                Some(Type::Function(..))
                            )
                        })
                        .count();
                    for method in &operands[compared..] {
                        let Some(Type::Function(parameters, _)) =
                            method.expression.map(|e| &e.ty)
                        else {
                            continue;
                        };
                        // For structural comparison, argument `i` receives an element of operand `i`.
                        let elements = if matches!(expression.kind, E::StructuralCompare(..))
                            && parameters.len() == compared
                        {
                            operands[..compared]
                                .iter()
                                .map(|operand| Arg::of(None, operand.value.clone()))
                                .collect()
                        } else {
                            let mut element = Value::default();
                            for operand in &operands[..compared] {
                                element.absorb(&operand.value);
                            }
                            vec![Arg::of(None, element); parameters.len()]
                        };
                        self.apply_higher(method, &elements, expression.span, 0);
                    }
                }
            }
            E::Parallel(operation, arguments) => {
                use crate::check::Builtin;
                let callback = operation.parallel_callback();
                let scope = operation.is_scope();
                let chunk_with = *operation == Builtin::ParallelForEachChunkWith;
                let init_with = *operation == Builtin::ParallelInitWith;
                let init_with_worker = *operation == Builtin::ParallelInitWithWorker;
                let shared_arg = chunk_with || init_with || init_with_worker;
                let input = if matches!(
                    operation,
                    Builtin::ParallelInit
                        | Builtin::ParallelInitWith
                        | Builtin::ParallelInitWithWorker
                        | Builtin::RoutineScope
                ) {
                    None
                } else {
                    Some(arguments.len() - 1)
                };
                // `closed_result` is indexed by `arity - 1` (0 for 1-arg, 1 for 2-arg, 2 for 3-arg).
                let result_arity = match operation {
                    Builtin::ParallelInitWithWorker => 2,
                    Builtin::ParallelReduce | Builtin::ParallelInitWith | Builtin::RoutineScope => {
                        1
                    }
                    _ => 0,
                };
                let base = self.held.len();
                let arg_lives = part_liveness(self.module, arguments.iter(), live);
                let mut pinned = BTreeSet::new();
                for (index, argument) in arguments.iter().enumerate() {
                    let (before, after) = &arg_lives[index];
                    if index > 0 {
                        let mut step_before = before.clone();
                        step_before.extend(pinned.iter().copied());
                        self.retain_after_part(&step_before);
                    }
                    let mut step_after = after.clone();
                    step_after.extend(pinned.iter().copied());
                    let value = self.eval(argument, Use::Consume, &step_after)?;
                    if !value.loans.is_empty() {
                        uses(argument, &mut pinned);
                    }
                    if scope && index == 0 {
                        // Every child reads the shared borrow, which lasts for the call. A value
                        // that may hold function values needs an environment proven to hold no
                        // loans, as the elements of `Parallel.map_ref` do.
                        let referent = argument
                            .ty
                            .dereferenced()
                            .expect("Routine.scope shares a borrow");
                        if referent.carries_loans(&self.module.types())
                            && self.shares_borrowed_environment(argument, &value)
                        {
                            return Err(error(DiagnosticKind::TaskScopeSharesBorrowedEnvironment,
                                "Routine.scope can share only values with proven owned environments",
                                argument.span,
                            ));
                        }
                    } else if shared_arg && index == 1 {
                        // NC15 / F22: plain shared borrows (`ref [f64]`, `Tensor.View`, tuples
                        // thereof) live for the synchronous call; only function/closure
                        // environments must be proven owned.
                        let referent = argument
                            .ty
                            .dereferenced()
                            .expect("parallel shared operation shares a borrow");
                        if referent.reaches_unproven_function(&self.module.types())
                            && self.shares_borrowed_environment(argument, &value)
                        {
                            return Err(error(
                                DiagnosticKind::TaskScopeSharesBorrowedEnvironment,
                                format!(
                                    "{} can share only values whose function environments are proven owned",
                                    operation.name()
                                ),
                                argument.span,
                            ));
                        }
                    } else if Some(index) == input {
                        let element = argument
                            .ty
                            .slice_element()
                            .expect("parallel input is a slice");
                        if element.carries_loans(&self.module.types())
                            && self.shares_borrowed_environment(argument, &value)
                        {
                            return Err(error(DiagnosticKind::ParallelInputBorrowsEnvironment,
                                "parallel input elements must have proven owned environments",
                                argument.span,
                            ));
                        }
                    } else if !value.loans.is_empty() {
                        return Err(error(DiagnosticKind::ParallelCallbackBorrowsEnvironment,
                            "parallel callbacks and values cannot retain borrowed environments",
                            argument.span,
                        ));
                    }
                    if init_with_worker
                        && index == 2
                        && let Type::Function(_, worker_ty) = &argument.ty
                        && worker_ty.carries_loans(&self.module.types())
                        && !value.closed_result[0]
                    {
                        return Err(error(DiagnosticKind::ParallelResultRetainsBorrow,
                            "parallel callback results must be proven free of borrowed environments",
                            argument.span,
                        ));
                    }
                    if index == callback
                        && expression.ty.carries_loans(&self.module.types())
                        && !value.closed_result[result_arity]
                    {
                        return Err(error(DiagnosticKind::ParallelResultRetainsBorrow,
                            "parallel callback results must be proven free of borrowed environments",
                            argument.span,
                        ));
                    }
                    self.held.push(value);
                }
                // A31: the callback runs with what the other arguments reach (the chunks of an
                // exclusive slice, the elements of the input, and for `init_with_worker` a scoped
                // exclusive worker borrow that ends before the call returns).
                if self.tracks_stores() && callback < arguments.len() {
                    if init_with_worker && arguments.len() == 4 {
                        let make_callee =
                            Arg::of(Some(&arguments[2]), self.held[base + 2].clone());
                        let make_sources = vec![Arg::of(None, Value::default())];
                        self.apply_higher(&make_callee, &make_sources, expression.span, 0);
                    }
                    let mut others = Value::default();
                    for (index, value) in self.held[base..].iter().enumerate() {
                        if !operation.is_parallel_callback(index) {
                            others.absorb(value);
                        }
                    }
                    let function = &arguments[callback];
                    let arity = match &function.kind {
                        E::Closure(id, captures) => self.module.functions[*id]
                            .parameters
                            .len()
                            .saturating_sub(captures.len()),
                        _ => match &function.ty {
                            Type::Function(parameters, _) => parameters.len(),
                            _ => 1,
                        },
                    };
                    let callee = Arg::of(Some(function), self.held[base + callback].clone());
                    let sources = if chunk_with && arity == 3 && arguments.len() == 4 {
                        vec![
                            Arg::of(Some(&arguments[1]), self.held[base + 1].clone()),
                            Arg::of(None, Value::default()),
                            Arg::of(Some(&arguments[3]), self.held[base + 3].clone()),
                        ]
                    } else if init_with && arity == 2 && arguments.len() == 3 {
                        vec![
                            Arg::of(Some(&arguments[1]), self.held[base + 1].clone()),
                            Arg::of(None, Value::default()),
                        ]
                    } else if init_with_worker && arity == 3 && arguments.len() == 4 {
                        let mut worker_arg = Arg {
                            lent: true,
                            locked: true,
                            ..Arg::of(None, Value::default())
                        };
                        if let Type::Function(params, _) = &arguments[3].ty
                            && let Some(ty) = params.get(1)
                        {
                            let (target, hides) = self.argument_type(ty);
                            worker_arg.target = target;
                            worker_arg.hides = hides;
                        }
                        vec![
                            Arg::of(Some(&arguments[1]), self.held[base + 1].clone()),
                            worker_arg,
                            Arg::of(None, Value::default()),
                        ]
                    } else if shared_arg && arguments.len() > 1 {
                        let shared_source = Arg::of(Some(&arguments[1]), Value::default());
                        let mut merged = Arg::of(None, others);
                        merged.temporary |= shared_source.temporary;
                        merged.dying |= shared_source.dying;
                        if init_with_worker {
                            merged.lent = true;
                            merged.locked = true;
                        }
                        vec![merged; arity]
                    } else {
                        vec![Arg::of(None, others); arity]
                    };
                    self.apply_higher(&callee, &sources, expression.span, 0);
                }
                self.held.truncate(base);
            }
            E::Binary(operator, left, right) => {
                let usage = if matches!(
                    operator,
                    BinaryOp::Equal
                        | BinaryOp::NotEqual
                        | BinaryOp::Less
                        | BinaryOp::LessEqual
                        | BinaryOp::Greater
                        | BinaryOp::GreaterEqual
                ) || (matches!(
                    operator,
                    BinaryOp::Add
                        | BinaryOp::Subtract
                        | BinaryOp::Multiply
                        | BinaryOp::Divide
                        | BinaryOp::Remainder
                        | BinaryOp::Power
                ) && !matches!(
                    left.ty,
                    Type::Integer(..)
                        | Type::Binary(_)
                        | Type::Decimal(_)
                        | Type::FixedPoint(..)
                        | Type::Rational(_)
                        | Type::Simd(_)
                        | Type::String
                        | Type::Utf8String
                )) {
                    Use::Read
                } else {
                    Use::Consume
                };
                let left_usage = if *operator == BinaryOp::Add
                    && left.ty.is_string()
                    && matches!(left.kind, E::ReferenceOperand(_))
                {
                    Use::Read
                } else {
                    usage
                };
                let right_usage = if *operator == BinaryOp::Add
                    && right.ty.is_string()
                    && matches!(right.kind, E::ReferenceOperand(_))
                {
                    Use::Read
                } else {
                    usage
                };
                let mark = self.events.as_ref().map_or(0, |events| events.len());
                if *operator == BinaryOp::Pipe {
                    let (pipe_callee, pipe_args) = piped_application(right);
                    self.approved_exclusive_callback = self.serial_callback_arity(
                        pipe_callee,
                        pipe_args.len(),
                        pipe_args.len() + 1,
                    );
                }
                let completed = (*operator == BinaryOp::Pipe)
                    .then(|| self.piped_callee(expression, right))
                    .flatten();
                let mut right_before = live.clone();
                live_before(self.module, right, &mut right_before);
                let mut piped = None;
                let mut pinned = BTreeSet::new();
                let operand_guard_mark = self.operand_guards.len();
                self.operand_guard_depth += 1;
                let bin_eval_res = (|| -> Result<(Value, Value), Diagnostic> {
                    let value = if left_usage == Use::Read
                        && !matches!(left.kind, E::BorrowOperand(_))
                    {
                        let res = self.eval_read_with_holder_guard(left, &right_before, left.span);
                        self.approved_exclusive_callback = None;
                        res?
                    } else {
                        let res = self.eval(left, left_usage, &right_before);
                        self.approved_exclusive_callback = None;
                        res?
                    };
                    if !value.loans.is_empty()
                        || (*operator == BinaryOp::Pipe
                            && matches!(
                                &left.kind,
                                E::BorrowOperand(inner) if inner.ty.carries_loans(&self.module.types())
                            ))
                    {
                        uses(left, &mut pinned);
                    }
                    if *operator == BinaryOp::Pipe {
                        // `text |> consume` gives its argument to `consume`, as `consume text` does.
                        self.event_targets(mark, left.span, right);
                    }
                    // `g |> Owned.function` is `Owned.function g`: its argument is checked here as in
                    // `eval_call` (A30), and the builtin is not evaluated as a value.
                    let owned_function = *operator == BinaryOp::Pipe
                        && self.builtin_called(right) == Some(crate::check::Builtin::OwnedFunction);
                    if owned_function
                        && !value.loans.is_empty()
                        && !self.is_builtin_wrapper_parameter(left)
                    {
                        return Err(self.owned_function_holds_borrow(
                            left,
                            &value,
                            &expression.ty,
                        ));
                    }
                    let anchor_create = *operator == BinaryOp::Pipe
                        && matches!(
                            self.builtin_called(right),
                            Some(
                                crate::check::Builtin::AnchorCreate
                                    | crate::check::Builtin::AnchorCreateShared
                            )
                        );
                    if anchor_create
                        && left.ty.carries_loans(&self.module.types())
                        && (!value.loans.is_empty() || matches!(left.kind, E::BorrowOperand(_)))
                        && !self.is_builtin_wrapper_parameter(left)
                    {
                        return Err(error(
                            DiagnosticKind::AnchorValueRetainsBorrow,
                            "Anchor.create values must be proven free of borrowed environments: the anchor table keeps the value beyond borrowed scopes; pass an owned value, or a function that captures a copy",
                            left.span,
                        ));
                    }
                    if *operator == BinaryOp::Pipe {
                        self.exclusive_argument(left, &value, left.span)?;
                    }
                    self.held.push(value.clone());
                    let mut step_before = right_before.clone();
                    step_before.extend(pinned.iter().copied());
                    self.retain_after_part(&step_before);
                    let mut right_live = live.clone();
                    right_live.extend(pinned.iter().copied());
                    let callee_res = if owned_function || anchor_create {
                        Ok(Value::default())
                    } else if let Some(id) = completed {
                        self.eval_piped_arguments(id, right, &right_live)
                            .map(|(callee, values)| {
                                piped = Some(values);
                                callee
                            })
                    } else {
                        // A31: a function value read from a place is called where it is.
                        self.bound_next = Self::is_place(right);
                        if *operator == BinaryOp::Pipe && matches!(right.kind, E::Call(..)) {
                            self.piped_call_arg = true;
                        }
                        let res = if right_usage == Use::Read
                            && !matches!(right.kind, E::BorrowOperand(_))
                        {
                            self.eval_read_with_holder_guard(right, &right_live, right.span)
                        } else {
                            self.eval(right, right_usage, &right_live)
                        };
                        self.piped_call_arg = false;
                        res
                    };
                    self.held.pop();
                    Ok((value, callee_res?))
                })();
                self.operand_guard_depth -= 1;
                self.operand_guards.truncate(operand_guard_mark);
                let (value, callee) = bin_eval_res?;
                let owned_function = *operator == BinaryOp::Pipe
                    && self.builtin_called(right) == Some(crate::check::Builtin::OwnedFunction);
                if *operator == BinaryOp::Pipe && !owned_function && self.tracks_stores() {
                    let mut pipe_live = live.clone();
                    pipe_live.extend(pinned.iter().copied());
                    if !callee.loans.is_empty()
                        || piped
                            .as_ref()
                            .is_some_and(|vals| vals.iter().any(|v| !v.loans.is_empty()))
                    {
                        uses(right, &mut pipe_live);
                    }
                    self.drop_stores(&value, &left.ty, expression.span, Some(left), Some(left));
                    self.pipe_stores(
                        left,
                        right,
                        &value,
                        &callee,
                        piped,
                        expression.span,
                        &pipe_live,
                    );
                }
                if *operator == BinaryOp::Pipe && expression.ty.carries_loans(&self.module.types())
                {
                    result = value;
                    // `x |> Owned.call (ref f)` is `Owned.call (ref f) x`, whose result does not
                    // borrow `f` (see `eval_call`).
                    let owned_call = matches!(&right.kind, E::Call(inner, arguments)
                        if arguments.len() == 1
                            && self.builtin_called(inner) == Some(crate::check::Builtin::OwnedCall));
                    if self.reads_through(right) && self.may_read_through() {
                        // `ref shared |> Arc.share` is `Arc.share (ref shared)`.
                        if !matches!(left.kind, E::BorrowOperand(_)) {
                            result.loans = self.read_through(&result.loans);
                            result.through.clear();
                            result.stored.clear();
                        }
                        result.absorb(&callee);
                    } else if self.reads_through(right) {
                        let is_direct = matches!(
                            self.builtin_called(right),
                            Some(crate::check::Builtin::RcShare | crate::check::Builtin::ArcShare)
                        ) && self.points_at_share_source(left);
                        result.loans = self.share_loans_marked(&result.loans, is_direct);
                        result.through.clear();
                        result.stored.clear();
                        result.non_direct_share =
                            !(is_direct && !result.loans.is_empty() && callee.loans.is_empty());
                        result.absorb(&callee);
                    } else if let Some(id) = completed {
                        let piped = piped_application(right).1.len();
                        // A closed result holds no loan, as at a direct call: `joint_facts` revokes
                        // the closed result of a function whose check returns a loan that a store
                        // into a local cell put there (A31).
                        if self.facts.closed[id] {
                            result.clear_loans();
                        } else if self.facts.temporary(id, piped) {
                            result.loans = callee.loans;
                            result.through = callee.through;
                            result.stored = callee.stored;
                            result.non_direct_share = callee.non_direct_share;
                        } else if self.facts.returns_share(id, piped) {
                            let is_direct = self.facts.returns_direct_share(id, piped)
                                && self.points_at_share_source(left);
                            result.loans = self.share_loans_marked(&result.loans, is_direct);
                            result.through.clear();
                            result.stored.clear();
                            result.non_direct_share =
                                !(is_direct && !result.loans.is_empty() && callee.loans.is_empty());
                            result.absorb(&callee);
                        } else if self.facts.returns_contents(id, piped)
                            && matches!(
                                self.module.functions[id].parameters[piped].ty,
                                Type::Reference(_, true)
                            )
                        {
                            // C23: piped calls such as `(ref mut v) |> Vec.pop_mut` and
                            // `(ref mut m) |> HashMap.insert_mut k val` release the exclusive
                            // container borrow just like direct calls (`pipe_stores` ran above).
                            result = self.pop_contents_value(&result);
                            result.absorb(&callee);
                        } else {
                            result.absorb(&callee);
                        }
                    } else if self.is_vec_pop_mut(right) {
                        result = self.pop_contents_value(&result);
                        result.absorb(&callee);
                    } else if let Some((id, sources)) = {
                        let (head, args) = piped_application(right);
                        args.is_empty()
                            .then(|| known_callee(self.module, head))
                            .flatten()
                            .and_then(|id| {
                                let function = &self.module.functions[id];
                                (function.parameters.len() == 1)
                                    .then_some(function.region_sources.as_ref())
                                    .flatten()
                                    .map(|sources| (id, sources))
                            })
                    } {
                        let slots = self.module.functions[id].region_slots.as_ref();
                        let mut current = Value {
                            regions: call_slots(sources),
                            ..Value::default()
                        };
                        self.argument_regions(
                            Some(id),
                            sources,
                            slots,
                            0,
                            left,
                            &result,
                            &mut current,
                        );
                        current.absorb(&callee);
                        result = current;
                    } else if let Some(id) = {
                        let (head, args) = piped_application(right);
                        known_callee(self.module, head).filter(|&id| {
                            let piped = args.len();
                            piped + 1 == self.module.functions[id].parameters.len()
                                && self.facts.returns_contents(id, piped)
                                && matches!(
                                    self.module.functions[id].parameters[piped].ty,
                                    Type::Reference(_, true)
                                )
                        })
                    } {
                        let _ = id;
                        result = self.pop_contents_value(&result);
                        result.absorb(&callee);
                    } else if !owned_call {
                        result.absorb(&callee);
                    }
                    result.regions = None;
                    result.closed_result = std::array::from_fn(|index| {
                        self.callback_returns_closed(expression, index + 1)
                    });
                } else if matches!(
                    operator,
                    BinaryOp::Add
                        | BinaryOp::Subtract
                        | BinaryOp::Multiply
                        | BinaryOp::Divide
                        | BinaryOp::Remainder
                        | BinaryOp::Power
                ) && !matches!(
                    left.ty,
                    Type::Integer(..)
                        | Type::Binary(_)
                        | Type::Decimal(_)
                        | Type::FixedPoint(..)
                        | Type::Rational(_)
                        | Type::Simd(_)
                        | Type::String
                        | Type::Utf8String
                ) {
                    self.hold_static_reference(&mut result, &expression.ty, expression.span);
                }
            }
            E::Record(_) | E::RecordUpdate { .. } => {
                if matches!(expression.kind, E::RecordUpdate { .. })
                    && expression.ty.has_user_drop(&self.module.types())
                {
                    return Err(error(DiagnosticKind::UpdateDropTypeValue,
                        "cannot update a value whose type implements Drop; construct a new value instead",
                        expression.span,
                    ));
                }
                result = self.record_value(expression, live, &during)?;
            }
            E::Array(elements)
            | E::List(elements)
            | E::Tuple(elements)
            | E::HostCall(_, elements) => {
                let start = self.held.len();
                let elem_lives = part_liveness(self.module, elements.iter(), live);
                let mut pinned = BTreeSet::new();
                for (index, element) in elements.iter().enumerate() {
                    let (before, after) = &elem_lives[index];
                    if index > 0 {
                        let mut step_before = before.clone();
                        step_before.extend(pinned.iter().copied());
                        self.retain_after_part(&step_before);
                    }
                    let mut step_after = after.clone();
                    step_after.extend(pinned.iter().copied());
                    let value = self.eval(element, Use::Consume, &step_after)?;
                    if !value.loans.is_empty() {
                        uses(element, &mut pinned);
                    }
                    if !matches!(expression.kind, E::HostCall(..)) {
                        result.absorb(&value);
                    }
                    self.held.push(value);
                }
                // A31: a host function that takes callbacks may run them with its arguments.
                if let E::HostCall(import, _) = &expression.kind
                    && import.callbacks
                    && self.tracks_stores()
                {
                    let arguments: Vec<Arg<'_>> = elements
                        .iter()
                        .zip(&self.held[start..])
                        .map(|(element, value)| Arg::of(Some(element), value.clone()))
                        .collect();
                    self.apply_opaque(None, &arguments, expression.span, false, None);
                }
                self.held.truncate(start);
            }
            E::Interpolated(interpolation) => {
                // Every hole stays borrowed until the pieces are joined, as call arguments do.
                let start = self.held.len();
                let hole_lives = part_liveness(
                    self.module,
                    interpolation.holes.iter().map(|h| &h.operand),
                    live,
                );
                let mut pinned = BTreeSet::new();
                for (index, hole) in interpolation.holes.iter().enumerate() {
                    let (before, after) = &hole_lives[index];
                    if index > 0 {
                        let mut step_before = before.clone();
                        step_before.extend(pinned.iter().copied());
                        self.retain_after_part(&step_before);
                    }
                    let mut step_after = after.clone();
                    step_after.extend(pinned.iter().copied());
                    let value = self.eval(&hole.operand, Use::Consume, &step_after)?;
                    if !value.loans.is_empty()
                        || matches!(
                            &hole.operand.kind,
                            E::BorrowOperand(inner) if inner.ty.carries_loans(&self.module.types())
                        )
                    {
                        uses(&hole.operand, &mut pinned);
                    }
                    self.held.push(value);
                }
                // A31/A33: a hole's method is a call of the instance (or of a dyn value's method).
                // Custom `Format` holes take `(ref self, ref spec)` (2 arguments).
                if self.tracks_stores() {
                    let mut hole_live = live.clone();
                    hole_live.extend(pinned.iter().copied());
                    for (hole, value) in interpolation.holes.iter().zip(start..) {
                        if let Some(method) = &hole.method {
                            let operand =
                                self.argument(&hole.operand, self.held[value].clone(), &hole_live);
                            let method = Arg::of(Some(method), Value::default());
                            if hole.custom {
                                self.apply_higher(
                                    &method,
                                    &[operand, Arg::of(None, Value::default())],
                                    expression.span,
                                    0,
                                );
                            } else {
                                self.apply_higher(&method, &[operand], expression.span, 0);
                            }
                        }
                    }
                }
                self.held.truncate(start);
            }
            E::NewArray(length, initializer) | E::NewList(length, initializer) => {
                let mut after_length = live.clone();
                live_before(self.module, initializer, &mut after_length);
                let len_val = self.eval(length, Use::Consume, &after_length)?;
                let mut init_before = after_length;
                let mut init_live = live.clone();
                if !len_val.loans.is_empty() {
                    uses(length, &mut init_before);
                    uses(length, &mut init_live);
                }
                self.retain_after_part(&init_before);
                self.approved_exclusive_callback = Some(1);
                let value_res = self.eval(initializer, Use::Consume, &init_live);
                self.approved_exclusive_callback = None;
                let value = value_res?;
                // A31: the initializer runs with each index.
                if self.tracks_stores() {
                    let function = Arg::of(Some(initializer), value.clone());
                    self.apply_higher(
                        &function,
                        &[Arg::of(None, Value::default())],
                        expression.span,
                        0,
                    );
                }
                if expression.ty.carries_loans(&self.module.types()) {
                    result = value;
                    result.closed_result = [false; 3];
                }
            }
            E::NewLiteral(literal) => {
                result = self.eval(literal, Use::Consume, &during)?;
            }
            E::Construct {
                union_id,
                case_id,
                payload,
            } => {
                let count = self.module.unions[*union_id].region_count;
                let mut slots = (count >= 2).then(|| vec![BTreeSet::new(); count]);
                if let Some(payload) = payload {
                    // An injection has the span of its value: no source names an anonymous
                    // union's case.
                    if payload.span == expression.span
                        && self.module.unions[*union_id].is_anonymous()
                    {
                        let span = payload.span;
                        self.injections.insert((span.source, span.start, span.end));
                    }
                    let value = self.eval(payload, Use::Consume, &during)?;
                    if let Some(slots) = slots.as_mut() {
                        let masks = &self.module.unions[*union_id].case_regions[*case_id];
                        if masks.len() >= 2 && masks.len() == self.region_count(&payload.ty) {
                            for (inner, mask) in masks.iter().enumerate() {
                                let loans = self.slot_loans(&value, &payload.ty, 1 << inner);
                                for slot in mask_slots(*mask) {
                                    slots[slot].extend(&loans);
                                }
                            }
                        } else {
                            let mask = masks.iter().fold(0, |all, mask| all | mask);
                            for slot in mask_slots(mask) {
                                slots[slot].extend(&value.loans);
                            }
                        }
                    }
                    result.absorb(&value);
                }
                result.regions = slots.map(Vec::into_boxed_slice);
            }
            E::Length(value) | E::StringLength(value) | E::UnionTag(value) => {
                self.eval(value, Use::Read, &during)?;
            }
            E::Index(value, index) => {
                if !self.is_copy(&expression.ty) && !self.require_copy(&expression.ty) {
                    return Err(error(DiagnosticKind::MoveOutOfCollectionElement,
                        "cannot move a non-Copy array or list element; borrow it instead",
                        expression.span,
                    ));
                }
                self.note_copy(expression, expression.span, CopyKind::Temporary, false, None);
                let mut after_value = live.clone();
                live_before(self.module, index, &mut after_value);
                let container = self.eval(value, Use::Read, &after_value)?;
                let mut index_before = after_value;
                let mut index_live = live.clone();
                if !container.loans.is_empty() {
                    uses(value, &mut index_before);
                    uses(value, &mut index_live);
                }
                self.retain_after_part(&index_before);
                self.held.push(container.clone());
                self.eval(index, Use::Consume, &index_live)?;
                self.held.pop();
                if expression.ty.carries_loans(&self.module.types()) {
                    result = container;
                    result.regions = None;
                }
            }
            E::Field(value, _) | E::UnionPayload { value, .. } => {
                // The glue drops a temporary Drop value whole, so only Copy parts leave it.
                if value.ty.has_user_drop(&self.module.types()) {
                    if !self.is_copy(&expression.ty) && !self.require_copy(&expression.ty) {
                        return Err(error(DiagnosticKind::MoveOutOfDropType, MOVE_OUT_OF_DROP, expression.span));
                    }
                    self.note_copy(expression, expression.span, CopyKind::Temporary, false, None);
                }
                let value = self.eval(value, Use::Consume, &during)?;
                if expression.ty.carries_loans(&self.module.types()) {
                    result = self.field_value(expression, value);
                }
            }
            E::Cast(value) if expression.ty.function_purity().is_some() => {
                result = self.eval(value, Use::Consume, &during)?;
            }
            E::Unary(crate::syntax::UnaryOp::Negate, value)
                if !matches!(
                    value.ty,
                    Type::Integer(..)
                        | Type::Binary(_)
                        | Type::Decimal(_)
                        | Type::FixedPoint(..)
                        | Type::Rational(_)
                        | Type::Simd(_)
                ) =>
            {
                self.eval(value, Use::Read, &during)?;
                self.hold_static_reference(&mut result, &expression.ty, expression.span);
            }
            E::Unary(_, value)
            | E::Cast(value)
            | E::SaturatingIndex(value)
            | E::FromEnd { offset: value, .. } => {
                self.eval(value, Use::Consume, &during)?;
            }
            E::Int(_)
            | E::Float(_)
            | E::Rational(_)
            | E::String(_)
            | E::ByteString(_)
            | E::Bool(_)
            | E::Unit
            | E::Error
            // Static data is a value that no one moves; its borrows are made by `place`.
            | E::Static(_)
            | E::CaseConstructor { .. }
            | E::GenericInteger(..)
            | E::GenericFloat(_)
            | E::ConstParam(_)
            // A dispatch passes its parameters on; `closed` keeps its result tied to them (A14).
            | E::DynDispatch { .. } => {}
            E::Local(_) | E::Dereference(_) | E::ReferenceOperand(_) | E::ListTail(..) => {
                unreachable!("places handled above")
            }
            E::While { .. } | E::ForRange(..) | E::ForEach(..) | E::Match(..) => {
                unreachable!("control expressions use their own evaluator")
            }
            E::Block { .. } | E::Call(..) | E::Lambda(..) => {
                unreachable!("composed expressions use their own evaluator")
            }
        }
        Ok(result)
    }

    pub(in crate::ownership) fn merge(&mut self, other: &State<'a>) {
        // A31: a local is moved on every path only when both paths moved it.
        self.state
            .moved_always
            .retain(|id| other.moved_always.contains(id));
        self.state.kept.extend(other.kept.iter().copied());
        self.state
            .kept_elsewhere
            .extend(other.kept_elsewhere.iter().copied());
        for (root, loans) in &other.contents_elsewhere {
            self.state
                .contents_elsewhere
                .entry(*root)
                .or_default()
                .extend(loans.iter().copied());
        }
        self.state
            .block_shares
            .retain(|id, owners| other.block_shares.get(id) == Some(owners));
        self.state.cleared.extend(other.cleared.iter().copied());
        // The latest move of a place is kept, so the result does not depend on the order of the
        // merged branches.
        for (place, span) in &other.moved {
            self.state
                .moved
                .entry(place.clone())
                .and_modify(|kept| {
                    if (span.start, span.end) > (kept.start, kept.end) {
                        *kept = *span;
                    }
                })
                .or_insert(*span);
        }
        self.state.generic_moves.extend(other.generic_moves.clone());
        for (id, (_, value)) in &mut self.state.locals {
            if let Some((_, other_value)) = other.locals.get(id) {
                value.non_direct_share |= other_value.non_direct_share;
                for (slot, other_slot) in value
                    .closed_result
                    .iter_mut()
                    .zip(other_value.closed_result)
                {
                    *slot &= other_slot;
                }
                value.absorb(other_value);
                if value.regions != other_value.regions {
                    value.regions = None;
                }
            }
        }
    }
}
