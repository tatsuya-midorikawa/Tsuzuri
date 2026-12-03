use super::*;
use crate::check::{PatternStep, TypedMatchArm};

/// A match whose arms select on constants, lowered to one `switch`.
struct SwitchPlan {
    /// The type of the switched value: the subject's, or `i32` for a union tag.
    selector: Type,
    /// Whether the selector is the union tag of the subject.
    tag: bool,
    /// The first arm for each constant.
    cases: BTreeMap<u128, usize>,
    default: Option<usize>,
    /// Whether some arm binds a union payload.
    payloads: bool,
}

impl FunctionEmitter<'_, '_> {
    fn loop_body(&mut self, body: &TypedExpr, exit: &str, advance: &str) {
        self.loop_targets.push(LoopTargets {
            exit: exit.to_owned(),
            advance: advance.to_owned(),
            scope_base: self.scopes.len(),
            temporary_base: self.temporaries.len(),
        });
        self.cover(crate::coverage::RegionKind::Loop, body.span);
        self.expression(body);
        self.loop_targets.pop();
    }

    pub(super) fn emit_loop_jump(&mut self, breaking: bool) {
        let target = self
            .loop_targets
            .last()
            .expect("loop context checked before lowering");
        let label = if breaking {
            &target.exit
        } else {
            &target.advance
        }
        .clone();
        let scope_base = target.scope_base;
        let temporary_base = target.temporary_base;
        let temporaries = self.temporaries.clone();
        for (ty, value, frames) in temporaries[temporary_base..].iter().rev() {
            self.drop_framed(ty, value, frames);
        }
        for scope in self.scopes[scope_base..].to_vec().iter().rev() {
            self.drop_scope(scope);
        }
        self.temporaries = temporaries;
        self.jump(&label);
        let dead = self.label();
        self.begin(&dead);
    }

    pub(super) fn while_loop(&mut self, condition: &TypedExpr, body: &TypedExpr) {
        let test = self.label();
        let work = self.label();
        let exit = self.label();
        self.jump(&test);
        self.begin(&test);
        let condition = self.expression(condition);
        self.branch(&condition, &work, &exit);
        self.begin(&work);
        let reads = self.proven_reads;
        self.loop_body(body, &exit, &test);
        self.jump(&test);
        self.hint_loop(body, reads);
        self.begin(&exit);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn range_loop(
        &mut self,
        local: &Local,
        start: &TypedExpr,
        step: &TypedExpr,
        finish: &TypedExpr,
        body: &TypedExpr,
        descending: bool,
        exclusive: bool,
        start_open: bool,
    ) {
        let first = self.expression(start);
        let stride = self.expression(step);
        // ranges.rs (R1, R2) relies on start, step and finish being evaluated once, before the loop.
        let last = self.expression(finish);
        // A half-open or start-open range keeps the closed range's facts: its bounds are inside
        // `[start, finish]`.
        self.ranges
            .enter_counter(self.module, local, start, step, finish, descending);
        if start_open {
            let Type::Integer(bits, signed) = local.ty else {
                unreachable!("integer range checked")
            };
            let ty = self.ty(&local.ty);
            let max_bits = if signed {
                (1u128 << (bits - 1)) - 1
            } else {
                u128::MAX >> (128 - bits)
            };
            let join = self.label();
            let after_start = self.label();
            let has_room = self.value(format!("icmp ne {ty} {first}, {max_bits}"));
            self.branch(&has_room, &after_start, &join);
            self.begin(&after_start);
            let first = self.value(format!("add {ty} {first}, 1"));
            if exclusive {
                let last = self.half_open_last(local, step, &first, &stride, &last, &join);
                self.closed_range_loop(local, step, &first, &stride, &last, body, false);
            } else {
                self.closed_range_loop(local, step, &first, &stride, &last, body, descending);
            }
            self.jump(&join);
            self.begin(&join);
            return;
        }
        if !exclusive {
            self.closed_range_loop(local, step, &first, &stride, &last, body, descending);
            return;
        }
        // A22 `start ..< finish`: an empty range skips the loop, and a non-empty one runs the closed
        // loop up to the value before `finish` in the direction of the step.
        let join = self.label();
        let last = self.half_open_last(local, step, &first, &stride, &last, &join);
        self.closed_range_loop(local, step, &first, &stride, &last, body, false);
        self.jump(&join);
        self.begin(&join);
    }

    /// The closed end of a non-empty half-open range, in a block that only a non-empty range
    /// reaches; an empty one branches to `join`. A zero step traps first, as a closed range's does.
    fn half_open_last(
        &mut self,
        local: &Local,
        step: &TypedExpr,
        first: &str,
        stride: &str,
        last: &str,
        join: &str,
    ) -> String {
        let Type::Integer(bits, signed) = local.ty else {
            unreachable!("integer range checked")
        };
        let ty = self.ty(&local.ty);
        let one = matches!(step.kind, TypedExprKind::Int(1));
        let minus_one =
            signed && matches!(step.kind, TypedExprKind::Int(n) if n == u128::MAX >> (128 - bits));
        let mut positive = None;
        let nonempty = if one {
            let order = if signed { "slt" } else { "ult" };
            self.value(format!("icmp {order} {ty} {first}, {last}"))
        } else if minus_one {
            self.value(format!("icmp sgt {ty} {first}, {last}"))
        } else {
            let nonzero = self.value(format!("icmp ne {ty} {stride}, 0"));
            self.guard(&nonzero, TrapKind::RangeStepZero);
            if signed {
                let up = self.value(format!("icmp sgt {ty} {stride}, 0"));
                let below = self.value(format!("icmp slt {ty} {first}, {last}"));
                let above = self.value(format!("icmp sgt {ty} {first}, {last}"));
                let nonempty = self.value(format!("select i1 {up}, i1 {below}, i1 {above}"));
                positive = Some(up);
                nonempty
            } else {
                self.value(format!("icmp ult {ty} {first}, {last}"))
            }
        };
        let prep = self.label();
        self.branch(&nonempty, &prep, join);
        self.begin(&prep);
        // No overflow flags: the non-empty branch keeps `last` away from the type's edge.
        if minus_one {
            return self.value(format!("add {ty} {last}, 1"));
        }
        let below = self.value(format!("sub {ty} {last}, 1"));
        match positive {
            Some(up) => {
                let above = self.value(format!("add {ty} {last}, 1"));
                self.value(format!("select i1 {up}, {ty} {below}, {ty} {above}"))
            }
            None => below,
        }
    }

    /// The loop of a closed range `first .. stride .. last` over `local`, with the three values
    /// already evaluated.
    #[allow(clippy::too_many_arguments)]
    fn closed_range_loop(
        &mut self,
        local: &Local,
        step: &TypedExpr,
        first: &str,
        stride: &str,
        last: &str,
        body: &TypedExpr,
        descending: bool,
    ) {
        let (first, stride, last) = (first.to_owned(), stride.to_owned(), last.to_owned());
        let Type::Integer(bits, signed) = local.ty else {
            unreachable!("integer range checked")
        };
        debug_assert!(
            !descending || matches!(step.kind, TypedExprKind::Int(1)),
            "downto steps by the literal 1"
        );
        let ty = self.ty(&local.ty);
        let one = !descending && matches!(step.kind, TypedExprKind::Int(1));
        // Counts down by one: `downto` in any integer type, or a signed range with the step `-1`.
        let minus_one = descending
            || signed
                && matches!(step.kind, TypedExprKind::Int(n) if n == u128::MAX >> (128 - bits));
        let test = self.label();
        let work = self.label();
        let advance = self.label();
        let exit = self.label();
        let current = self.fresh();
        let next = self.fresh();
        self.bind_local(local, &first);
        if bits < 64 && (one || minus_one) {
            self.narrow_range_loop(local, &first, &last, minus_one, body);
            return;
        }
        if one || minus_one {
            let latch = self.label();
            let step = self.increment_block(&advance);
            let order = match (signed, minus_one) {
                (true, false) => "sle",
                (true, true) => "sge",
                (false, false) => "ule",
                (false, true) => "uge",
            };
            let nonempty = self.value(format!("icmp {order} {ty} {first}, {last}"));
            let entry = self.block.clone();
            self.branch(&nonempty, &work, &exit);
            self.begin(&work);
            self.instruction(format!(
                "{current} = phi {ty} [ {first}, %{entry} ], [ {next}, %{step} ]"
            ));
            self.set_counter(local, &current);
            let reads = self.proven_reads;
            self.loop_body(body, &exit, &latch);
            self.jump(&latch);
            self.begin(&latch);
            // Test the inclusive endpoint before incrementing, including MIN/MAX.
            let done = self.value(format!("icmp eq {ty} {current}, {last}"));
            self.branch(&done, &exit, &advance);
            self.begin(&advance);
            // `first` is on the right side of `last` (`nonempty`) and `current` has not reached
            // `last`, so the step stays between them: the signed view cannot overflow, and an
            // unsigned counter cannot pass 0 or its maximum (R1).
            let flags = Flags {
                nsw: signed,
                nuw: !signed,
            };
            let (operation, stride) = match (signed, descending) {
                (false, true) => ("sub", "1"),
                (true, true) => ("add", "-1"),
                (_, false) => ("add", stride.as_str()),
            };
            self.audit_step(&step, operation, bits, &current, stride, flags);
            let words = self.flag_text(flags);
            self.instruction(format!(
                "{next} = {operation} {words}{ty} {current}, {stride}"
            ));
            self.jump(&work);
            self.hint_loop(body, reads);
        } else {
            let nonzero = self.value(format!("icmp ne {ty} {stride}, 0"));
            self.guard(&nonzero, TrapKind::RangeStepZero);
            let positive = if signed {
                self.value(format!("icmp sgt {ty} {stride}, 0"))
            } else {
                "true".into()
            };
            let entry = self.block.clone();
            self.jump(&test);
            self.begin(&test);
            self.instruction(format!(
                "{current} = phi {ty} [ {first}, %{entry} ], [ {next}, %{advance} ]"
            ));
            let low = self.value(format!(
                "icmp {} {ty} {current}, {last}",
                if signed { "sle" } else { "ule" }
            ));
            let within = if signed {
                let high = self.value(format!("icmp sge {ty} {current}, {last}"));
                self.value(format!("select i1 {positive}, i1 {low}, i1 {high}"))
            } else {
                low
            };
            self.branch(&within, &work, &exit);
            self.begin(&work);
            self.set_counter(local, &current);
            let reads = self.proven_reads;
            self.loop_body(body, &exit, &advance);
            self.jump(&advance);
            self.begin(&advance);
            let intrinsic = format!(
                "@llvm.{}add.with.overflow.i{bits}",
                if signed { "s" } else { "u" }
            );
            self.intrinsics
                .insert(format!("declare {{ {ty}, i1 }} {intrinsic}({ty}, {ty})"));
            let sum = self.value(format!(
                "call {{ {ty}, i1 }} {intrinsic}({ty} {current}, {ty} {stride})"
            ));
            self.instruction(format!("{next} = extractvalue {{ {ty}, i1 }} {sum}, 0"));
            let overflow = self.value(format!("extractvalue {{ {ty}, i1 }} {sum}, 1"));
            self.branch(&overflow, &exit, &test);
            self.hint_loop(body, reads);
        }
        self.begin(&exit);
    }

    /// Gives the counter `local`, which `bind_local` has bound, its value for one iteration.
    fn set_counter(&mut self, local: &Local, value: &str) {
        match self.ssa_locals.get_mut(&local.id) {
            Some(held) => value.clone_into(held),
            None => self.instruction(format!(
                "store {} {value}, ptr {}",
                self.ty(&local.ty),
                self.locals[&local.id]
            )),
        }
    }

    fn narrow_range_loop(
        &mut self,
        local: &Local,
        first: &str,
        last: &str,
        descending: bool,
        body: &TypedExpr,
    ) {
        let Type::Integer(_, signed) = local.ty else {
            unreachable!()
        };
        let extension = if signed { "sext" } else { "zext" };
        let ty = self.ty(&local.ty);
        let first = self.value(format!("{extension} {ty} {first} to i64"));
        let last = self.value(format!("{extension} {ty} {last} to i64"));
        let entry = self.block.clone();
        let test = self.label();
        let work = self.label();
        let advance = self.label();
        let step = self.increment_block(&advance);
        let exit = self.label();
        let current = self.fresh();
        let next = self.fresh();
        self.jump(&test);
        self.begin(&test);
        self.instruction(format!(
            "{current} = phi i64 [ {first}, %{entry} ], [ {next}, %{step} ]"
        ));
        let valid = self.value(format!(
            "icmp {} i64 {current}, {last}",
            if descending { "sge" } else { "sle" }
        ));
        self.branch(&valid, &work, &exit);
        self.begin(&work);
        let narrowed = self.value(format!("trunc i64 {current} to {ty}"));
        // The body is bounded by extended narrow endpoints; expose this proven range without overflow flags.
        let restored = self.value(format!("{extension} {ty} {narrowed} to i64"));
        let in_range = self.value(format!("icmp eq i64 {current}, {restored}"));
        self.intrinsics
            .insert("declare void @llvm.assume(i1)".into());
        self.instruction(format!("call void @llvm.assume(i1 {in_range})"));
        self.set_counter(local, &narrowed);
        let reads = self.proven_reads;
        self.loop_body(body, &exit, &advance);
        self.jump(&advance);
        self.begin(&advance);
        // A narrow range's first out-of-range value still fits i64, including signed/unsigned extrema.
        // `current` is between the two extended endpoints, so the i64 step cannot overflow when read
        // as signed, and it cannot when read as unsigned either while an unsigned counter counts up;
        // counting down past 0 reaches -1, which wraps when read as unsigned (R2).
        let stride = if descending { "-1" } else { "1" };
        let flags = Flags {
            nsw: true,
            nuw: !signed && !descending,
        };
        self.audit_increment(&step, 64, &current, stride, flags);
        let words = self.flag_text(flags);
        self.instruction(format!("{next} = add {words}i64 {current}, {stride}"));
        self.jump(&test);
        self.hint_loop(body, reads);
        self.begin(&exit);
    }

    pub(super) fn for_each(&mut self, local: &Local, source: &TypedExpr, body: &TypedExpr) {
        let (collection, frames) = self.read_operand(source);
        let data = self.value(format!(
            "extractvalue {} {collection}, 0",
            self.ty(&source.ty)
        ));
        let word = self.string_word(&source.ty, &collection);
        let length = self.string_count(&source.ty, &word);
        self.borrowed_locals.insert(local.id);
        if let Type::List(element) = &source.ty {
            self.list_loop_control(
                element,
                &data,
                &length,
                |emitter, pointer, exit, advance| {
                    emitter.bind_storage(local.id, pointer.to_owned());
                    emitter.loop_body(body, exit, advance);
                },
            );
        } else if self.marks_length(&source.ty) {
            // A unit of a Latin-1 string is a byte: the loop variable points at a widened copy in one slot that
            // each iteration overwrites. That is sound because the checker ends a borrow of the variable with its
            // iteration (`ForEach` in ownership_control.rs).
            let latin1 = self.string_is_latin1(&word);
            let slot = self.slot(&local.ty);
            self.array_loop_control(&length, |emitter, index, exit, advance| {
                let pointer = emitter.string_unit_pointer(&latin1, &data, index, &slot);
                emitter.bind_storage(local.id, pointer);
                emitter.loop_body(body, exit, advance);
            });
        } else {
            self.array_loop_control(&length, |emitter, index, exit, advance| {
                let pointer = emitter.element_pointer(&local.ty, &data, index);
                emitter.bind_storage(local.id, pointer);
                emitter.loop_body(body, exit, advance);
            });
        }
        self.borrowed_locals.remove(&local.id);
        self.release_operand(source, &collection, &frames);
    }

    /// Recognizes arms that only compare the subject, or a union subject's tag, with constants.
    fn switch_plan(&self, local: &Local, arms: &[TypedMatchArm]) -> Option<SwitchPlan> {
        let tag = match local.ty {
            Type::Integer(..) | Type::Bool | Type::Unit | Type::Char | Type::Utf8Char => false,
            Type::Union(..) => true,
            _ => return None,
        };
        let subject =
            |value: &TypedExpr| matches!(value.kind, TypedExprKind::Local(id) if id == local.id);
        let mut cases = BTreeMap::new();
        let mut default = None;
        let mut payloads = false;
        for (index, arm) in arms.iter().enumerate() {
            if arm.guard.is_some() {
                return None;
            }
            // Switched arms bind storage at the same address in every alternative.
            let mut paths = BTreeMap::new();
            for alternative in &arm.alternatives {
                for (binding, value) in &alternative.bindings {
                    let path = Self::binding_path(value, local.id)?;
                    payloads |= !path.is_empty();
                    if paths.entry(binding.id).or_insert_with(|| path.clone()) != &path {
                        return None;
                    }
                }
                let condition = match alternative.steps.as_slice() {
                    [] => None,
                    [PatternStep::Test(condition)] => Some(&condition.kind),
                    _ => return None,
                };
                match condition {
                    None | Some(TypedExprKind::Bool(true)) => {
                        default.get_or_insert(index);
                    }
                    Some(TypedExprKind::Binary(BinaryOp::Equal, left, right))
                        if match &left.kind {
                            TypedExprKind::UnionTag(value) => tag && subject(value),
                            _ => !tag && subject(left),
                        } =>
                    {
                        let constant = match right.kind {
                            TypedExprKind::Int(n) => n,
                            TypedExprKind::Bool(b) => u128::from(b),
                            TypedExprKind::Unit => 0,
                            _ => return None,
                        };
                        if default.is_none() {
                            cases.entry(constant).or_insert(index);
                        }
                    }
                    _ => return None,
                }
            }
        }
        Some(SwitchPlan {
            selector: if tag {
                Type::Integer(32, true)
            } else {
                local.ty.clone()
            },
            tag,
            cases,
            default,
            payloads,
        })
    }

    /// The storage path of a pattern binding below the subject or its union payload storage,
    /// with the type that each step projects from.
    fn binding_path(value: &TypedExpr, subject: usize) -> Option<Vec<(Option<usize>, Type)>> {
        match &value.kind {
            TypedExprKind::Local(id) if *id == subject => Some(Vec::new()),
            TypedExprKind::UnionPayload { value: union, .. } if matches!(union.kind, TypedExprKind::Local(id) if id == subject) => {
                Some(vec![(None, union.ty.clone())])
            }
            TypedExprKind::Field(record, index) => {
                let mut path = Self::binding_path(record, subject)?;
                path.push((Some(*index), record.ty.clone()));
                Some(path)
            }
            _ => None,
        }
    }

    /// The switched value of `matched`: the value itself, or its union tag.
    fn selector(&mut self, plan: &SwitchPlan, matched: &TypedExpr) -> String {
        if plan.tag {
            self.union_tag(matched)
        } else {
            self.expression_mode(matched, false)
        }
    }

    fn constant_result(expression: &TypedExpr) -> Option<String> {
        match &expression.kind {
            TypedExprKind::Int(value) => Some(value.to_string()),
            TypedExprKind::Bool(value) => Some(u8::from(*value).to_string()),
            TypedExprKind::Unit => Some("0".into()),
            TypedExprKind::Block { bindings, result } if bindings.is_empty() => {
                Self::constant_result(result)
            }
            _ => None,
        }
    }

    fn lookup_match(
        &mut self,
        local: &Local,
        matched: &TypedExpr,
        arms: &[TypedMatchArm],
        result_type: &Type,
    ) -> Option<String> {
        // A table has no block per arm to count coverage in.
        if !matches!(result_type, Type::Integer(..) | Type::Bool | Type::Unit) || self.counted {
            return None;
        }
        let plan = self.switch_plan(local, arms)?;
        if plan.payloads {
            return None;
        }
        let default = Self::constant_result(&arms[plan.default?].body)?;
        let cases = &plan.cases;
        let first = *cases.keys().next()?;
        let last = *cases.keys().next_back()?;
        let width = last.checked_sub(first)?.checked_add(1)?;
        if !(4..=256).contains(&width) || width > (cases.len() as u128) * 2 {
            return None;
        }
        let width = (width as usize).next_power_of_two();
        let mut constants = vec![default.clone(); width];
        for (key, arm) in cases {
            constants[(key - first) as usize] = Self::constant_result(&arms[*arm].body)?;
        }
        let source = self.selector(&plan, matched);
        let source_type = self.ty(&plan.selector);
        let offset = self.value(format!("sub {source_type} {source}, {first}"));
        let valid = self.value(format!("icmp ule {source_type} {offset}, {}", width - 1));
        let yes = self.label();
        let no = self.label();
        let merge = self.label();
        self.branch(&valid, &yes, &no);
        self.begin(&yes);
        let index = match plan.selector {
            Type::Integer(64, _) => offset,
            Type::Integer(128, _) => self.value(format!("trunc i128 {offset} to i64")),
            _ => self.value(format!("zext {source_type} {offset} to i64")),
        };
        let ty = self.ty(result_type);
        let rhs = format!(
            "private unnamed_addr constant [{width} x {ty}] [{}]",
            constants
                .into_iter()
                .map(|value| format!("{ty} {value}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let name = self.globals.define_numbered("@tz.match.table.", rhs);
        let pointer = self.value(format!(
            "getelementptr inbounds [{width} x {ty}], ptr {name}, i64 0, i64 {index}"
        ));
        let result = self.value(format!("load {ty}, ptr {pointer}"));
        let result_block = self.block.clone();
        self.jump(&merge);
        self.begin(&no);
        self.jump(&merge);
        self.begin(&merge);
        Some(self.value(format!(
            "phi {ty} [ {result}, %{result_block} ], [ {default}, %{no} ]"
        )))
    }

    pub(super) fn match_expression(
        &mut self,
        local: &Local,
        matched: &TypedExpr,
        arms: &[TypedMatchArm],
        result_type: &Type,
        tail: bool,
        mut delivered: Option<&mut Vec<Frame>>,
    ) -> String {
        if let Some(result) = self.lookup_match(local, matched, arms, result_type) {
            if tail {
                self.drop_all();
                self.instruction(format!("ret {} {result}", self.ty(result_type)));
            }
            return result;
        }
        self.scopes.push(Vec::new());
        // A binding takes its value out of the matched local only where this function owns the
        // local. A worker that borrows its parameters (the call of a closure that does not consume
        // its captures, `can_borrow`) and an owned function's captures leave their storage to the
        // caller, so a binding out of them copies, as a read of them does (`clones_on_take`).
        // `LastUses` decides once for the function and every worker of it.
        let lent =
            matches!(matched.kind, TypedExprKind::Local(id) if self.borrowed_locals.contains(&id));
        if Self::is_place(matched) {
            self.bind_alias(local.id, matched);
            self.borrowed_locals.insert(local.id);
            let frames = self.frame_of_place(matched);
            if !frames.is_empty() {
                self.frame_locals.insert(local.id, frames);
            }
        } else {
            let (value, frames) = self.frame_value(matched);
            self.bind_local(local, &value);
            self.bind_frames(local, frames);
        }
        let done = self.label();
        let failure = self.label();
        let labels: Vec<_> = arms.iter().map(|_| self.label()).collect();
        let switch = self.switch_plan(local, arms);
        if let Some(plan) = &switch {
            let subject = if plan.tag {
                let slot = self.locals[&local.id].clone();
                self.load_tag(&local.ty, &slot)
            } else if let Some(value) = self.ssa_locals.get(&local.id) {
                value.clone()
            } else {
                self.value(format!(
                    "load {}, ptr {}",
                    self.ty(&plan.selector),
                    self.locals[&local.id]
                ))
            };
            let default = plan
                .default
                .map_or(failure.as_str(), |index| labels[index].as_str());
            self.instruction(format!(
                "switch {} {subject}, label %{default} [",
                self.ty(&plan.selector)
            ));
            for (constant, index) in &plan.cases {
                self.instruction(format!(
                    "  {} {constant}, label %{}",
                    self.ty(&plan.selector),
                    labels[*index]
                ));
            }
            self.instruction("]");
        } else {
            self.jump(&labels[0]);
        }
        let mut incoming = Vec::new();
        let temporary_base = self.temporaries.len();
        for (index, arm) in arms.iter().enumerate() {
            self.temporaries.truncate(temporary_base);
            self.begin(&labels[index]);
            let next_arm = labels.get(index + 1).unwrap_or(&failure);
            let bindings = &arm.alternatives[0].bindings;
            self.scopes.push(Vec::new());
            let mut prepared = BTreeSet::new();
            for alternative in &arm.alternatives {
                for step in &alternative.steps {
                    if let PatternStep::Bind(local, _) = step {
                        if prepared.insert(local.id) {
                            // Each alternative stores its own value, so the binding has a slot.
                            self.bind_slot(local, "zeroinitializer");
                        }
                    }
                }
            }
            let temporaries = self.scopes.last().unwrap().clone();
            if switch.is_none() {
                let ready = self.label();
                // The block of an only alternative is the one way to the body, so its bindings name
                // their storage there; several alternatives meet through a slot per binding. With
                // debug information an only alternative goes through the slots too: their stores
                // are the code that the line of the `match` has in a `--backend fast` line table.
                let single = arm.alternatives.len() == 1 && self.globals.debug.is_none();
                let pointers: BTreeMap<_, _> = bindings
                    .iter()
                    .filter(|_| !single)
                    .map(|(local, _)| {
                        (
                            local.id,
                            self.slot(&Type::Reference(Box::new(local.ty.clone()), false)),
                        )
                    })
                    .collect();
                for (index, alternative) in arm.alternatives.iter().enumerate() {
                    let no = if index + 1 == arm.alternatives.len() {
                        next_arm.clone()
                    } else {
                        self.label()
                    };
                    for step in &alternative.steps {
                        match step {
                            PatternStep::Bind(local, expression) => {
                                let value = self.expression(expression);
                                self.forget_temporary(&value);
                                self.instruction(format!(
                                    "store {} {value}, ptr {}",
                                    self.ty(&local.ty),
                                    self.locals[&local.id]
                                ));
                            }
                            PatternStep::Test(condition) => {
                                let yes = self.label();
                                let failed = self.label();
                                let condition = self.expression(condition);
                                self.branch(&condition, &yes, &failed);
                                self.begin(&failed);
                                self.clear_pattern_temporaries(&temporaries);
                                self.jump(&no);
                                self.begin(&yes);
                            }
                        }
                    }
                    for (binding, projection) in &alternative.bindings {
                        if single {
                            self.bind_alias(binding.id, projection);
                            continue;
                        }
                        let pointer = self.place(projection);
                        self.instruction(format!(
                            "store ptr {pointer}, ptr {}",
                            pointers[&binding.id]
                        ));
                    }
                    self.jump(&ready);
                    if index + 1 != arm.alternatives.len() {
                        self.begin(&no);
                    }
                }
                self.begin(&ready);
                for (binding, _) in bindings.iter().filter(|_| !single) {
                    let pointer = self.value(format!("load ptr, ptr {}", pointers[&binding.id]));
                    self.bind_storage(binding.id, pointer);
                }
            } else {
                // Every alternative of a switched arm binds the subject or its payload storage.
                for (binding, projection) in bindings {
                    self.bind_alias(binding.id, projection);
                }
            }
            for (binding, _) in bindings {
                self.borrowed_locals.insert(binding.id);
                // A binding aliases part of the scrutinee in whichever alternative matched.
                let frames: Vec<Frame> = arm
                    .alternatives
                    .iter()
                    .flat_map(|alternative| &alternative.bindings)
                    .filter(|(other, _)| other.id == binding.id)
                    .flat_map(|(_, projection)| self.frame_of_place(projection))
                    .collect();
                if !frames.is_empty() {
                    self.frame_locals.insert(binding.id, frames);
                }
            }
            if let Some(guard) = &arm.guard {
                let condition = self.expression(guard);
                let success = self.label();
                let failed = self.label();
                self.branch(&condition, &success, &failed);
                self.begin(&failed);
                self.clear_pattern_temporaries(&temporaries);
                self.jump(next_arm);
                self.begin(&success);
            }
            self.scopes.push(Vec::new());
            let types = self.module.types();
            let views: Vec<usize> = bindings
                .iter()
                .filter(|(binding, _)| arm.views(binding, &types))
                .map(|(binding, _)| binding.id)
                .collect();
            for (binding, _) in bindings {
                if views.contains(&binding.id) {
                    // The body keeps reading the matched storage in place.
                    continue;
                }
                let expression = TypedExpr {
                    kind: TypedExprKind::Local(binding.id),
                    ty: binding.ty.clone(),
                    span: binding.span,
                };
                if !lent && self.last_uses.moves_binding(binding.span) {
                    self.moving_bindings.insert(binding.id);
                }
                let value = self.expression(&expression);
                self.moving_bindings.remove(&binding.id);
                self.borrowed_locals.remove(&binding.id);
                self.frame_locals.remove(&binding.id);
                self.bind_local(binding, &value);
            }
            self.cover(crate::coverage::RegionKind::Arm, arm.body.span);
            if tail {
                self.tail(&arm.body);
            } else {
                let value = match delivered.as_deref_mut() {
                    Some(frames) => {
                        // Several arms are alternatives for the one value (see `slots_bytes`).
                        let alternatives = usize::from(arms.len() > 1);
                        self.unmarked_frames += alternatives;
                        let (value, arm_frames) = self.frame_inner(&arm.body);
                        self.unmarked_frames -= alternatives;
                        frames.extend(arm_frames);
                        value
                    }
                    None => self.expression(&arm.body),
                };
                let scope = self.scopes.last().unwrap().clone();
                self.drop_scope(&scope);
                self.drop_scope(&temporaries);
                incoming.push(format!("[ {value}, %{} ]", self.block));
                self.jump(&done);
            }
            for id in &views {
                self.borrowed_locals.remove(id);
                self.frame_locals.remove(id);
            }
            self.scopes.pop();
            self.scopes.pop();
        }
        self.temporaries.truncate(temporary_base);
        self.begin(&failure);
        self.emit_trap(TrapKind::PatternMismatch);
        self.instruction("unreachable");
        self.borrowed_locals.remove(&local.id);
        self.frame_locals.remove(&local.id);
        let scope = self.scopes.pop().unwrap();
        if tail {
            return String::new();
        }
        self.begin(&done);
        let result = self.value(format!(
            "phi {} {}",
            self.ty(result_type),
            incoming.join(", ")
        ));
        self.drop_scope(&scope);
        result
    }

    fn clear_pattern_temporaries(&mut self, temporaries: &[(String, Type)]) {
        for (slot, ty) in temporaries.iter().rev() {
            self.drop_slot(slot, ty);
            self.instruction(format!("store {} zeroinitializer, ptr {slot}", self.ty(ty)));
        }
    }
}
