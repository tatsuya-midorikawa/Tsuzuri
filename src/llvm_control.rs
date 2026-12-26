use super::drop_plan::{Exit, Owned};
use super::forward::Storage;
use super::*;
use crate::check::{PatternStep, TypedMatchArm};

/// Maximum remaining byte span verified with inline unaligned 2/4/8-byte word loads
/// instead of a bulk byte comparison call (PR28).
const INLINE_SEQ_COMPARE_MAX: usize = 32;

/// Sequence representation of a `match` subject eligible for length-switch + word-trie lowering (PR28).
#[derive(Clone, Copy, PartialEq, Eq)]
enum SeqKind {
    /// `string`: UTF-16 code units, or Latin-1 bytes when bit 62 is set in compact mode.
    Utf16,
    /// `utf8string`: contiguous UTF-8 bytes.
    Utf8,
    /// `[ubyte]`: contiguous unsigned bytes.
    Bytes,
}

/// Binding projection path allowed on an arm dispatched by a sequence trie.
#[derive(Clone, PartialEq, Eq)]
enum SeqBindingPath {
    Subject(usize),
    ByteIndex(usize, usize),
}

/// One constant literal extracted from a sequence-match alternative.
enum SeqLiteral {
    Utf16(Vec<u16>),
    Bytes(Vec<u8>),
}

/// Contiguous run `[start, end)` of pure literal arms dispatched via length `switch` + word trie.
struct SeqRun {
    end: usize,
    buckets: BTreeMap<u64, Vec<(Vec<u8>, usize)>>,
    latin1_buckets: BTreeMap<u64, Vec<(Vec<u8>, usize)>>,
}

/// Sequence-match dispatch plan for one `match` expression.
struct SeqDispatchPlan {
    kind: SeqKind,
    runs: BTreeMap<usize, SeqRun>,
    body_labels: BTreeMap<usize, String>,
}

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

/// What becomes of the values of the arms of a `match`.
pub(super) enum Arms<'d> {
    /// Each arm returns its value from the body.
    Return,
    /// The values meet in a `phi`. The stack parts that they may have go to the list.
    Meet(Option<&'d mut Vec<Frame>>),
    /// Each arm writes its value to the storage (PR63).
    Store {
        storage: &'d mut Storage,
        framed: bool,
        frames: &'d mut Vec<Frame>,
    },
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
        self.with_temp_scope(|this| {
            this.expression(body);
        });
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
        self.drop_on_jump(
            temporary_base,
            scope_base,
            Some(Exit::Jump(last_use::key(self.current_span))),
        );
        self.jump(&label);
        let dead = self.label();
        self.begin(&dead);
    }

    pub(super) fn emit_return(&mut self, value_expr: &TypedExpr) {
        let base = self.temporaries.len();
        let value = self.with_temp_scope(|this| this.expression(value_expr));
        self.temporaries.truncate(base);
        let exit = Some(Exit::Jump(last_use::key(self.current_span)));
        if let Some(target) = self.ensures_target.clone() {
            self.drop_on_jump(target.temporary_base, target.scope_base, exit);
            self.instruction(format!(
                "store {} {value}, ptr {}",
                self.ty(&value_expr.ty),
                target.slot
            ));
            self.jump(&target.exit);
            let dead = self.label();
            self.begin(&dead);
            return;
        }
        self.drop_on_jump(0, 0, exit);
        self.instruction(format!("ret {} {value}", self.ty(&value_expr.ty)));
        self.note_union_return(value_expr);
        let dead = self.label();
        self.begin(&dead);
    }

    pub(super) fn while_loop(&mut self, condition: &TypedExpr, body: &TypedExpr) {
        let test = self.label();
        let work = self.label();
        let exit = self.label();
        self.jump(&test);
        self.begin(&test);
        let condition = self.with_temp_scope(|this| this.expression(condition));
        self.branch(&condition, &work, &exit);
        self.begin(&work);
        self.loop_body(body, &exit, &test);
        self.jump(&test);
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
        let first = self.with_temp_scope(|this| this.expression(start));
        let stride = self.with_temp_scope(|this| this.expression(step));
        // ranges.rs (R1, R2) relies on start, step and finish being evaluated once, before the loop.
        let last = self.with_temp_scope(|this| this.expression(finish));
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
            if bits == 64 {
                self.hint_loop(body);
            }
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
        self.begin(&exit);
    }

    pub(super) fn for_each(&mut self, local: &Local, source: &TypedExpr, body: &TypedExpr) {
        let (collection, frames) = self.read_operand(source);
        // A temporary collection that a `return` or exception can escape must live in an outer
        // scope so body locals (which may borrow its elements for their `Drop`) drop before it
        // (GC59).
        let scoped_source = (!self.is_place(source)
            && source.ty.needs_drop(&self.module.types())
            && (self.has_early_return || !self.try_targets.is_empty()))
        .then(|| {
            self.forget_temporary(&collection);
            let slot = self.spill(&source.ty, &collection);
            if !frames.is_empty() {
                self.frame_slots.insert(slot.clone(), frames.clone());
            }
            if self.is_unowned_ssa(&source.ty, &collection) && self.try_targets.is_empty() {
                self.unowned_slots.insert(slot.clone());
            }
            self.scopes.push(vec![Owned::temporary(&slot, &source.ty)]);
        });
        let word = self.string_word(&source.ty, &collection);
        let data = self.string_data(&source.ty, &collection, &word);
        let length = self.string_count(&source.ty, &word);
        self.borrowed_locals.insert(local.id);
        self.loop_items.insert(local.id);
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
        self.loop_items.remove(&local.id);
        self.borrowed_locals.remove(&local.id);
        if scoped_source.is_some() {
            let scope = self.scopes.pop().expect("for_each source scope");
            self.drop_scope(&scope);
        } else {
            self.release_operand(source, &collection, &frames);
        }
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

    /// Whether a union tag `switch` covers every declared case without a default arm (PR67 D5).
    fn covers_all_cases(&self, plan: &SwitchPlan, ty: &Type) -> bool {
        plan.tag
            && plan.default.is_none()
            && matches!(ty, Type::Union(id, _) if plan.cases.len() == self.module.unions[*id].cases.len())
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
        let source = self.with_temp_scope(|this| this.selector(&plan, matched));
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

    /// Classifies a `match` subject type (after peeling any `ref` / `ref mut` layers) for
    /// PR28 length-switch + unaligned word-trie lowering.
    fn seq_subject(mut ty: &Type) -> Option<(SeqKind, usize)> {
        let mut derefs = 0;
        while let Type::Reference(inner, _) = ty {
            derefs += 1;
            ty = inner;
        }
        let kind = match ty {
            Type::String => SeqKind::Utf16,
            Type::Utf8String => SeqKind::Utf8,
            Type::Array(element) if **element == Type::Integer(8, false) => SeqKind::Bytes,
            _ => return None,
        };
        Some((kind, derefs))
    }

    fn subject_derefs(mut expr: &TypedExpr, subject: usize) -> Option<usize> {
        let mut derefs = 0;
        while let TypedExprKind::Dereference(inner) = &expr.kind {
            derefs += 1;
            expr = inner;
        }
        matches!(expr.kind, TypedExprKind::Local(id) if id == subject).then_some(derefs)
    }

    fn seq_binding_path(expr: &TypedExpr, subject: usize) -> Option<SeqBindingPath> {
        if let Some(derefs) = Self::subject_derefs(expr, subject) {
            return Some(SeqBindingPath::Subject(derefs));
        }
        if let TypedExprKind::Index(base, index) = &expr.kind
            && let Some(derefs) = Self::subject_derefs(base, subject)
            && let TypedExprKind::Int(i) = index.kind
            && let Ok(i) = usize::try_from(i)
        {
            return Some(SeqBindingPath::ByteIndex(derefs, i));
        }
        None
    }

    fn extract_seq_literal(
        alternative: &crate::check::PatternAlternative,
        subject: usize,
        kind: SeqKind,
        derefs: usize,
    ) -> Option<SeqLiteral> {
        match kind {
            SeqKind::Utf16 => {
                let [PatternStep::Test(condition)] = alternative.steps.as_slice() else {
                    return None;
                };
                let TypedExprKind::Binary(BinaryOp::Equal, left, right) = &condition.kind else {
                    return None;
                };
                if Self::subject_derefs(left, subject) != Some(derefs) {
                    return None;
                }
                let TypedExprKind::String(StringLiteral::Utf16(units)) = &right.kind else {
                    return None;
                };
                Some(SeqLiteral::Utf16(units.clone()))
            }
            SeqKind::Utf8 => {
                let [PatternStep::Test(condition)] = alternative.steps.as_slice() else {
                    return None;
                };
                let TypedExprKind::Binary(BinaryOp::Equal, left, right) = &condition.kind else {
                    return None;
                };
                if Self::subject_derefs(left, subject) != Some(derefs) {
                    return None;
                }
                let TypedExprKind::String(StringLiteral::Utf8(text)) = &right.kind else {
                    return None;
                };
                Some(SeqLiteral::Bytes(text.as_bytes().to_vec()))
            }
            SeqKind::Bytes => {
                if let [PatternStep::Test(condition)] = alternative.steps.as_slice()
                    && let TypedExprKind::Binary(BinaryOp::Equal, left, right) = &condition.kind
                    && Self::subject_derefs(left, subject) == Some(derefs)
                    && let TypedExprKind::ByteString(bytes) = &right.kind
                {
                    return Some(SeqLiteral::Bytes(bytes.to_vec()));
                }
                let (first, rest) = alternative.steps.split_first()?;
                let PatternStep::Test(len_cond) = first else {
                    return None;
                };
                let TypedExprKind::Binary(BinaryOp::Equal, len_lhs, len_rhs) = &len_cond.kind
                else {
                    return None;
                };
                let TypedExprKind::Length(target) = &len_lhs.kind else {
                    return None;
                };
                if Self::subject_derefs(target, subject) != Some(derefs) {
                    return None;
                }
                let TypedExprKind::Int(expected_len) = len_rhs.kind else {
                    return None;
                };
                let expected_len = usize::try_from(expected_len).ok()?;
                if rest.len() != expected_len {
                    return None;
                }
                let mut bytes = Vec::with_capacity(expected_len);
                for (expected_index, step) in rest.iter().enumerate() {
                    let PatternStep::Test(elem_cond) = step else {
                        return None;
                    };
                    let TypedExprKind::Binary(BinaryOp::Equal, elem_lhs, elem_rhs) =
                        &elem_cond.kind
                    else {
                        return None;
                    };
                    let TypedExprKind::Index(base, idx) = &elem_lhs.kind else {
                        return None;
                    };
                    if Self::subject_derefs(base, subject) != Some(derefs) {
                        return None;
                    }
                    if !matches!(idx.kind, TypedExprKind::Int(i) if i == expected_index as u128) {
                        return None;
                    }
                    let TypedExprKind::Int(byte) = elem_rhs.kind else {
                        return None;
                    };
                    bytes.push(u8::try_from(byte).ok()?);
                }
                Some(SeqLiteral::Bytes(bytes))
            }
        }
    }

    fn extract_seq_arm(
        arm: &TypedMatchArm,
        subject: usize,
        kind: SeqKind,
        derefs: usize,
    ) -> Option<Vec<SeqLiteral>> {
        if arm.alternatives.is_empty() {
            return None;
        }
        let mut paths = BTreeMap::new();
        let mut literals = Vec::with_capacity(arm.alternatives.len());
        for alternative in &arm.alternatives {
            for (binding, value) in &alternative.bindings {
                let path = Self::seq_binding_path(value, subject)?;
                if paths.entry(binding.id).or_insert_with(|| path.clone()) != &path {
                    return None;
                }
            }
            literals.push(Self::extract_seq_literal(
                alternative,
                subject,
                kind,
                derefs,
            )?);
        }
        Some(literals)
    }

    /// Plans length-switch + word-trie dispatch runs across pure literal arms of a `string`,
    /// `utf8string`, or `[ubyte]` match (PR28). Guarded literal arms form singleton runs so guard
    /// side effects and fallthrough order match sequential evaluation exactly.
    fn seq_dispatch_plan(
        &mut self,
        local: &Local,
        arms: &[TypedMatchArm],
    ) -> Option<SeqDispatchPlan> {
        let (kind, derefs) = Self::seq_subject(&local.ty)?;
        let compact =
            kind == SeqKind::Utf16 && self.globals.strings == strings::StringForm::Compact;
        let mut runs = BTreeMap::new();
        let mut body_labels = BTreeMap::new();
        let mut index = 0;
        while index < arms.len() {
            let Some(first_literals) = Self::extract_seq_arm(&arms[index], local.id, kind, derefs)
            else {
                index += 1;
                continue;
            };
            let start = index;
            let mut collected = vec![(index, first_literals)];
            index += 1;
            if arms[start].guard.is_none() {
                while index < arms.len() && arms[index].guard.is_none() {
                    let Some(literals) =
                        Self::extract_seq_arm(&arms[index], local.id, kind, derefs)
                    else {
                        break;
                    };
                    collected.push((index, literals));
                    index += 1;
                }
            }
            let end = index;
            let mut buckets: BTreeMap<u64, Vec<(Vec<u8>, usize)>> = BTreeMap::new();
            let mut latin1_buckets: BTreeMap<u64, Vec<(Vec<u8>, usize)>> = BTreeMap::new();
            let mut seen: BTreeSet<(u64, Vec<u8>)> = BTreeSet::new();
            let mut seen_latin1: BTreeSet<(u64, Vec<u8>)> = BTreeSet::new();
            for (arm_index, literals) in collected {
                for literal in literals {
                    match literal {
                        SeqLiteral::Bytes(bytes) => {
                            let key = bytes.len() as u64;
                            if seen.insert((key, bytes.clone())) {
                                buckets.entry(key).or_default().push((bytes, arm_index));
                            }
                        }
                        SeqLiteral::Utf16(units) => {
                            let len_key = units.len() as u64;
                            let mut utf16_bytes = Vec::with_capacity(units.len() * 2);
                            for unit in &units {
                                utf16_bytes.extend_from_slice(&unit.to_le_bytes());
                            }
                            if seen.insert((len_key, utf16_bytes.clone())) {
                                buckets
                                    .entry(len_key)
                                    .or_default()
                                    .push((utf16_bytes, arm_index));
                            }
                            // In compact mode a runtime non-empty `string` whose units are all <= 0xFF
                            // may be stored either as Latin-1 bytes or as UTF-16 code units.
                            // The empty string always carries word `0` (UTF-16 path).
                            if compact && !units.is_empty() && units.iter().all(|&u| u <= 0xFF) {
                                let latin1_bytes: Vec<u8> =
                                    units.iter().map(|&u| u as u8).collect();
                                if seen_latin1.insert((len_key, latin1_bytes.clone())) {
                                    latin1_buckets
                                        .entry(len_key)
                                        .or_default()
                                        .push((latin1_bytes, arm_index));
                                }
                            }
                        }
                    }
                }
            }
            for arm_index in start..end {
                body_labels.insert(arm_index, self.label());
            }
            runs.insert(
                start,
                SeqRun {
                    end,
                    buckets,
                    latin1_buckets,
                },
            );
        }
        (!runs.is_empty()).then_some(SeqDispatchPlan {
            kind,
            runs,
            body_labels,
        })
    }

    fn load_seq_header(&mut self, local: &Local, kind: SeqKind) -> (String, String) {
        let mut value = if let Some(held) = self.ssa_locals.get(&local.id) {
            held.clone()
        } else {
            self.value(format!(
                "load {}, ptr {}",
                self.ty(&local.ty),
                self.locals[&local.id]
            ))
        };
        let mut ty = &local.ty;
        while let Type::Reference(inner, _) = ty {
            // Shared slices `ref [T]` and borrowed `ref utf8string` are already passed as descriptors.
            if !ty.is_descriptor_ref() {
                value = self.value(format!("load {}, ptr {value}", self.ty(inner)));
            }
            ty = inner;
        }
        let aggregate = match kind {
            SeqKind::Utf16 => "%tz.string",
            SeqKind::Utf8 => "%tz.utf8string",
            SeqKind::Bytes => "%tz.array",
        };
        let word = self.value(format!("extractvalue {aggregate} {value}, 1"));
        let data = if kind == SeqKind::Utf16 {
            self.string_data(&Type::String, &value, &word)
        } else {
            self.value(format!("extractvalue {aggregate} {value}, 0"))
        };
        (data, word)
    }

    fn le_word(bytes: &[u8], offset: usize, width: usize) -> u64 {
        let mut word = 0u64;
        for i in 0..width {
            word |= u64::from(bytes[offset + i]) << (i * 8);
        }
        word
    }

    fn load_unaligned_word(&mut self, data: &str, offset: usize, width: usize) -> String {
        let ptr = if offset == 0 {
            data.to_owned()
        } else {
            self.value(format!(
                "getelementptr inbounds i8, ptr {data}, i64 {offset}"
            ))
        };
        let ty = format!("i{}", width * 8);
        if width == 1 {
            self.value(format!("load i8, ptr {ptr}"))
        } else {
            self.value(format!("load {ty}, ptr {ptr}, align 1"))
        }
    }

    /// Chooses an in-bounds `(offset, width)` word probe (`width` in {1, 2, 4, 8},
    /// `offset + width <= total_len`) that splits `candidates` into the largest number of groups.
    fn choose_discriminant(candidates: &[(&[u8], usize)], verified: &[bool]) -> (usize, usize) {
        let total_len = candidates[0].0.len();
        let unverified_lo = verified.iter().position(|&v| !v).unwrap();
        let unverified_hi = verified.iter().rposition(|&v| !v).unwrap() + 1;
        let span = unverified_hi - unverified_lo;
        let max_w = if total_len >= 8 {
            8
        } else if total_len >= 4 {
            4
        } else if total_len >= 2 {
            2
        } else {
            1
        };
        let span_w = if span >= 5 {
            8
        } else if span >= 3 {
            4
        } else if span == 2 {
            2
        } else {
            1
        };
        let width = max_w.min(span_w);
        let max_off = total_len - width;
        let first = candidates[0].0;
        let diff_positions: Vec<usize> = (0..total_len)
            .filter(|&pos| {
                candidates[1..]
                    .iter()
                    .any(|(bytes, _)| bytes[pos] != first[pos])
            })
            .collect();
        let mut offsets = BTreeSet::new();
        offsets.insert(unverified_lo.min(max_off));
        offsets.insert(unverified_hi.saturating_sub(width));
        for &pos in diff_positions.iter().take(16).chain(diff_positions.last()) {
            offsets.insert(((pos / width) * width).min(max_off));
            offsets.insert(pos.min(max_off));
            offsets.insert((pos + 1).saturating_sub(width));
        }
        let mut best = None;
        for offset in offsets {
            let mut values = BTreeSet::new();
            for &(bytes, _) in candidates {
                values.insert(Self::le_word(bytes, offset, width));
            }
            let distinct = values.len();
            if distinct < 2 {
                continue;
            }
            let newly_verified = (offset..offset + width).filter(|&p| !verified[p]).count();
            let split_sides = usize::from((0..offset).any(|p| !verified[p]))
                + usize::from((offset + width..total_len).any(|p| !verified[p]));
            let score = (
                distinct,
                newly_verified,
                std::cmp::Reverse(split_sides),
                std::cmp::Reverse(offset),
            );
            let replace = match best {
                None => true,
                Some((best_score, _)) => score > best_score,
            };
            if replace {
                best = Some((score, offset));
            }
        }
        let (_, offset) = best.expect("distinct equal-length candidates differ at some byte");
        (offset, width)
    }

    /// Covers `[lo, hi)` with in-bounds `(offset, width)` loads (`offset + width <= total_len`),
    /// using overlapping loads inside `[0, total_len)` when that minimizes load count and keeps
    /// a uniform register width.
    fn plan_interval_loads(
        lo: usize,
        hi: usize,
        total_len: usize,
        loads: &mut Vec<(usize, usize)>,
    ) {
        let mut pos = lo;
        let mut used_width = 0usize;
        while pos < hi {
            let rem = hi - pos;
            if rem >= 8 {
                loads.push((pos, 8));
                used_width = used_width.max(8);
                pos += 8;
            } else if rem >= 5 {
                if total_len >= 8 {
                    loads.push((hi.saturating_sub(8), 8));
                    used_width = used_width.max(8);
                    pos = hi;
                } else {
                    loads.push((pos, 4));
                    loads.push((hi - 4, 4));
                    used_width = used_width.max(4);
                    pos = hi;
                }
            } else if rem == 4 {
                loads.push((pos, 4));
                used_width = used_width.max(4);
                pos += 4;
            } else if rem == 3 {
                if total_len >= 4 {
                    loads.push((hi.saturating_sub(4), 4));
                    used_width = used_width.max(4);
                    pos = hi;
                } else {
                    loads.push((0, 2));
                    loads.push((1, 2));
                    used_width = used_width.max(2);
                    pos = hi;
                }
            } else if rem == 2 {
                if used_width >= 8 && total_len >= 8 && hi >= 8 {
                    loads.push((hi - 8, 8));
                } else if used_width >= 4 && total_len >= 4 && hi >= 4 {
                    loads.push((hi - 4, 4));
                } else {
                    loads.push((pos, 2));
                }
                pos = hi;
            } else {
                if used_width >= 8 && total_len >= 8 && hi >= 8 {
                    loads.push((hi - 8, 8));
                } else if used_width >= 4 && total_len >= 4 && hi >= 4 {
                    loads.push((hi - 4, 4));
                } else if used_width >= 2 && total_len >= 2 && hi >= 2 {
                    loads.push((hi - 2, 2));
                } else {
                    loads.push((pos, 1));
                }
                pos = hi;
            }
        }
    }

    fn emit_seq_leaf(
        &mut self,
        data: &str,
        expected: &[u8],
        verified: &[bool],
        target: &str,
        fallback: &str,
    ) {
        let total_len = expected.len();
        let mut intervals = Vec::new();
        let mut pos = 0;
        while pos < total_len {
            if verified[pos] {
                pos += 1;
                continue;
            }
            let lo = pos;
            while pos < total_len && !verified[pos] {
                pos += 1;
            }
            intervals.push((lo, pos));
        }
        if intervals.is_empty() {
            self.jump(target);
            return;
        }
        let first = intervals[0].0;
        let last = intervals.last().unwrap().1;
        let span = last - first;
        let total_unverified: usize = intervals.iter().map(|(lo, hi)| hi - lo).sum();
        let mut loads = Vec::new();
        if total_unverified <= INLINE_SEQ_COMPARE_MAX {
            for &(lo, hi) in &intervals {
                Self::plan_interval_loads(lo, hi, total_len, &mut loads);
            }
        }
        if (loads.is_empty() || loads.len() > 4) && span <= INLINE_SEQ_COMPARE_MAX {
            loads.clear();
            Self::plan_interval_loads(first, last, total_len, &mut loads);
        }
        if loads.is_empty() || loads.len() > 4 {
            let slice = &expected[first..last];
            let escaped: String = slice.iter().map(|byte| format!("\\{byte:02X}")).collect();
            let global = self.globals.define_numbered(
                "@tz.match.bytes.",
                format!(
                    "private unnamed_addr constant [{} x i8] c\"{escaped}\"",
                    slice.len()
                ),
            );
            let ptr = if first == 0 {
                data.to_owned()
            } else {
                self.value(format!(
                    "getelementptr inbounds i8, ptr {data}, i64 {first}"
                ))
            };
            let equal = if self.globals.wasm {
                let lhs = self.value(format!(
                    "insertvalue %tz.utf8string zeroinitializer, ptr {ptr}, 0"
                ));
                let lhs = self.value(format!("insertvalue %tz.utf8string {lhs}, i64 {span}, 1"));
                let rhs = self.value(format!(
                    "insertvalue %tz.utf8string zeroinitializer, ptr {global}, 0"
                ));
                let rhs = self.value(format!("insertvalue %tz.utf8string {rhs}, i64 {span}, 1"));
                self.value(format!(
                    "call i1 @tz.utf8string.equal(%tz.utf8string {lhs}, %tz.utf8string {rhs})"
                ))
            } else {
                self.intrinsics
                    .insert("declare i32 @memcmp(ptr, ptr, i64)".to_owned());
                let order = self.value(format!(
                    "call i32 @memcmp(ptr {ptr}, ptr {global}, i64 {span})"
                ));
                self.value(format!("icmp eq i32 {order}, 0"))
            };
            self.branch(&equal, target, fallback);
            return;
        }
        if loads.len() == 1 {
            let (offset, width) = loads[0];
            debug_assert!(offset + width <= total_len);
            let loaded = self.load_unaligned_word(data, offset, width);
            let expected_word = Self::le_word(expected, offset, width);
            let ty = format!("i{}", width * 8);
            let equal = self.value(format!("icmp eq {ty} {loaded}, {expected_word}"));
            self.branch(&equal, target, fallback);
            return;
        }
        let max_width = loads.iter().map(|&(_, w)| w).max().unwrap();
        let acc_ty = format!("i{}", max_width * 8);
        let mut acc: Option<String> = None;
        for (offset, width) in loads {
            debug_assert!(offset + width <= total_len);
            let loaded = self.load_unaligned_word(data, offset, width);
            let expected_word = Self::le_word(expected, offset, width);
            let ty = format!("i{}", width * 8);
            let mut diff = self.value(format!("xor {ty} {loaded}, {expected_word}"));
            if width < max_width {
                diff = self.value(format!("zext {ty} {diff} to {acc_ty}"));
            }
            acc = Some(match acc {
                None => diff,
                Some(prev) => self.value(format!("or {acc_ty} {prev}, {diff}")),
            });
        }
        let diff = acc.unwrap();
        let equal = self.value(format!("icmp eq {acc_ty} {diff}, 0"));
        self.branch(&equal, target, fallback);
    }

    fn emit_seq_trie(
        &mut self,
        data: &str,
        candidates: &[(&[u8], usize)],
        verified: &[bool],
        body_labels: &BTreeMap<usize, String>,
        fallback: &str,
    ) {
        debug_assert!(!candidates.is_empty());
        if candidates.len() == 1 {
            let (expected, arm) = candidates[0];
            self.emit_seq_leaf(data, expected, verified, &body_labels[&arm], fallback);
            return;
        }
        let (offset, width) = Self::choose_discriminant(candidates, verified);
        let word = self.load_unaligned_word(data, offset, width);
        let mut groups: BTreeMap<u64, Vec<(&[u8], usize)>> = BTreeMap::new();
        for &(bytes, arm) in candidates {
            groups
                .entry(Self::le_word(bytes, offset, width))
                .or_default()
                .push((bytes, arm));
        }
        let mut next_verified = verified.to_vec();
        for slot in &mut next_verified[offset..offset + width] {
            *slot = true;
        }
        let all_done = next_verified.iter().all(|&v| v);
        let word_ty = format!("i{}", width * 8);
        let mut branches = Vec::with_capacity(groups.len());
        for (key, group) in groups {
            if group.len() == 1 && all_done {
                branches.push((key, body_labels[&group[0].1].clone(), None));
            } else {
                let label = self.label();
                branches.push((key, label, Some(group)));
            }
        }
        self.instruction(format!("switch {word_ty} {word}, label %{fallback} ["));
        for (key, target, _) in &branches {
            self.instruction(format!("  {word_ty} {key}, label %{target}"));
        }
        self.instruction("]");
        for (_, label, group) in branches {
            let Some(group) = group else {
                continue;
            };
            self.begin(&label);
            self.emit_seq_trie(data, &group, &next_verified, body_labels, fallback);
        }
    }

    fn emit_seq_length_switch(
        &mut self,
        data: &str,
        length: &str,
        buckets: &BTreeMap<u64, Vec<(Vec<u8>, usize)>>,
        body_labels: &BTreeMap<usize, String>,
        fallback: &str,
    ) {
        let mut cases = Vec::with_capacity(buckets.len());
        for (&key, candidates) in buckets {
            if candidates.len() == 1 && candidates[0].0.is_empty() {
                cases.push((key, body_labels[&candidates[0].1].clone(), None));
            } else {
                let label = self.label();
                cases.push((key, label, Some(candidates.as_slice())));
            }
        }
        self.instruction(format!("switch i64 {length}, label %{fallback} ["));
        for (key, target, _) in &cases {
            self.instruction(format!("  i64 {key}, label %{target}"));
        }
        self.instruction("]");
        for (_, label, candidates) in cases {
            let Some(candidates) = candidates else {
                continue;
            };
            self.begin(&label);
            let total_len = candidates[0].0.len();
            let refs: Vec<(&[u8], usize)> = candidates
                .iter()
                .map(|(bytes, arm)| (bytes.as_slice(), *arm))
                .collect();
            let verified = vec![false; total_len];
            self.emit_seq_trie(data, &refs, &verified, body_labels, fallback);
        }
    }

    fn emit_seq_run(
        &mut self,
        local: &Local,
        kind: SeqKind,
        run: &SeqRun,
        body_labels: &BTreeMap<usize, String>,
        fallback: &str,
    ) {
        let (data, word) = self.load_seq_header(local, kind);
        let compact =
            kind == SeqKind::Utf16 && self.globals.strings == strings::StringForm::Compact;
        if compact {
            let latin1 = self.string_is_latin1(&word);
            let length = self.string_count(&Type::String, &word);
            let utf16_label = self.label();
            if run.latin1_buckets.is_empty() {
                self.branch(&latin1, fallback, &utf16_label);
            } else {
                let latin1_label = self.label();
                self.branch(&latin1, &latin1_label, &utf16_label);
                self.begin(&latin1_label);
                self.emit_seq_length_switch(
                    &data,
                    &length,
                    &run.latin1_buckets,
                    body_labels,
                    fallback,
                );
            }
            self.begin(&utf16_label);
            self.emit_seq_length_switch(&data, &length, &run.buckets, body_labels, fallback);
        } else {
            self.emit_seq_length_switch(&data, &word, &run.buckets, body_labels, fallback);
        }
    }

    /// Writes an `if` that does not end the body. `arm` evaluates each branch in a scope of its own;
    /// the result is what it returns for them, with the block that each branch ends in. The code goes
    /// on where the two meet.
    pub(super) fn meet_branches<R>(
        &mut self,
        condition: &TypedExpr,
        then_branch: &TypedExpr,
        else_branch: &TypedExpr,
        mut arm: impl FnMut(&mut Self, &TypedExpr) -> R,
    ) -> [(R, String); 2] {
        let test = self.with_temp_scope(|this| this.expression(condition));
        let temporary_base = self.temporaries.len();
        let yes = self.label();
        let no = self.label();
        let merge = self.label();
        self.branch(&test, &yes, &no);
        self.begin(&yes);
        self.cover(crate::coverage::RegionKind::Then, then_branch.span);
        let facts = self.ranges.enter_condition(self.module, condition);
        let then_value = self.with_temp_scope(|this| arm(this, then_branch));
        self.ranges.leave_condition(facts);
        let then_end = self.block.clone();
        self.jump(&merge);
        self.temporaries.truncate(temporary_base);
        self.begin(&no);
        self.cover(crate::coverage::RegionKind::Else, else_branch.span);
        let facts = self.ranges.enter_else_condition(self.module, condition);
        let else_value = self.with_temp_scope(|this| arm(this, else_branch));
        self.ranges.leave_condition(facts);
        let else_end = self.block.clone();
        self.jump(&merge);
        self.temporaries.truncate(temporary_base);
        self.begin(&merge);
        [(then_value, then_end), (else_value, else_end)]
    }

    pub(super) fn match_expression(
        &mut self,
        local: &Local,
        matched: &TypedExpr,
        arms: &[TypedMatchArm],
        result_type: &Type,
        mut delivery: Arms<'_>,
    ) -> String {
        let tail = matches!(delivery, Arms::Return);
        if let Some(result) = self.lookup_match(local, matched, arms, result_type) {
            debug_assert!(
                !matches!(delivery, Arms::Store { .. }),
                "a table holds numbers"
            );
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
        if self.is_place(matched) {
            self.bind_alias(local.id, matched);
            self.borrowed_locals.insert(local.id);
            let frames = self.frame_of_place(matched);
            if !frames.is_empty() {
                self.frame_locals.insert(local.id, frames);
            }
        } else if !self.store_subject(local, matched, arms) {
            let (value, frames) = self.frame_value(matched);
            self.bind_local(local, &value);
            self.bind_frames(local, frames);
        }
        let done = self.label();
        let failure = self.label();
        let labels: Vec<_> = arms.iter().map(|_| self.label()).collect();
        // LLVM AArch64 `-O0` GlobalISel lowers `switch i128` jump tables using only the low 64 bits
        // (Apple clang 21.0.0, clang 23.1.7), and the fast backend does not translate switches
        // wider than 64 bits. Keep `switch_plan` unchanged so `lookup_match` still emits tables.
        let switch = self
            .switch_plan(local, arms)
            .filter(|plan| !matches!(plan.selector, Type::Integer(bits, _) if bits > 64));
        let seq_plan = if switch.is_none() {
            self.seq_dispatch_plan(local, arms)
        } else {
            None
        };
        if let Some(plan) = &switch {
            let subject = if plan.tag {
                let slot = self.locals[&local.id].clone();
                let tag = self.load_tag(&local.ty, &slot);
                self.note_tag(&local.ty, &tag);
                tag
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
            let dispatched_by_seq = seq_plan
                .as_ref()
                .and_then(|plan| plan.body_labels.get(&index))
                .cloned();
            if let Some(plan) = &seq_plan
                && let Some(run) = plan.runs.get(&index)
            {
                self.begin(&labels[index]);
                let run_fallback = labels.get(run.end).unwrap_or(&failure);
                self.emit_seq_run(local, plan.kind, run, &plan.body_labels, run_fallback);
            }
            if let Some(body_label) = &dispatched_by_seq {
                self.begin(body_label);
            } else {
                self.begin(&labels[index]);
            }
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
            let ref_bindings: BTreeSet<usize> = arm
                .alternatives
                .iter()
                .flat_map(|alternative| &alternative.bindings)
                .filter(|(_, projection)| matches!(projection.kind, TypedExprKind::Borrow(_, true)))
                .map(|(binding, _)| binding.id)
                .collect();
            let slice_bindings: BTreeSet<usize> = arm
                .alternatives
                .iter()
                .flat_map(|alternative| &alternative.bindings)
                .filter(|(_, projection)| {
                    matches!(projection.kind, TypedExprKind::Slice { .. })
                        || self.is_packed_field(projection)
                })
                .map(|(binding, _)| binding.id)
                .collect();
            let types = self.module.types();
            let tail_handoff = if !lent && !self.ssa_locals.contains_key(&local.id) {
                bindings.iter().find_map(|(binding, projection)| {
                    let depth = last_use::list_tail_depth(projection, local.id)?;
                    // An ownership-promoted non-Copy tail owns the rest of the list even when
                    // `LastUses` exhausts its visit budget and returns empty facts.
                    let owns_non_copy_tail = arm.alternatives.len() == 1
                        && !binding.ty.is_copy(&types)
                        && !crate::check::TypedMatchArm::binding_carries_loans(&binding.ty, &types)
                        && !binding.hides_narrowed()
                        && !arm.borrowed.contains(&binding.id);
                    ((owns_non_copy_tail || self.last_uses.moves_binding(binding.span))
                        && !arm.views(binding, &types)
                        && !self.last_uses.views_readonly_copy(binding.id))
                    .then_some((binding.id, depth))
                })
            } else {
                None
            };
            let mut guard_array_refs: Vec<(&Local, String)> = Vec::new();
            if switch.is_none() && dispatched_by_seq.is_none() {
                let ready = self.label();
                // The block of an only alternative is the one way to the body, so its bindings name
                // their storage there; several alternatives meet through a slot per binding. With
                // debug information an only alternative goes through the slots too: their stores
                // are the code that the line of the `match` has in a `--backend fast` line table.
                let single = arm.alternatives.len() == 1 && self.globals.debug.is_none();
                let pointers: BTreeMap<_, _> = bindings
                    .iter()
                    .filter(|(local, _)| !single && !slice_bindings.contains(&local.id))
                    .map(|(local, _)| {
                        (
                            local.id,
                            self.slot(&Type::Reference(Box::new(local.ty.clone()), false)),
                        )
                    })
                    .collect();
                let slice_slots: BTreeMap<_, _> = bindings
                    .iter()
                    .filter(|(local, _)| !single && slice_bindings.contains(&local.id))
                    .map(|(local, _)| (local.id, self.slot(&local.ty)))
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
                        if slice_bindings.contains(&binding.id) {
                            let view = self.expression_mode(projection, false);
                            if single {
                                self.bind_local(binding, &view);
                            } else {
                                self.instruction(format!(
                                    "store {} {view}, ptr {}",
                                    self.ty(&binding.ty),
                                    slice_slots[&binding.id]
                                ));
                            }
                            continue;
                        }
                        if ref_bindings.contains(&binding.id) {
                            let pointer = self.expression_mode(projection, false);
                            if single {
                                if arm.guard.is_some()
                                    && matches!(
                                        &binding.ty,
                                        Type::Reference(inner, true)
                                            if matches!(inner.as_ref(), Type::Array(_) | Type::Utf8String)
                                    )
                                {
                                    guard_array_refs.push((binding, pointer));
                                } else {
                                    self.bind_local(binding, &pointer);
                                }
                            } else {
                                self.instruction(format!(
                                    "store ptr {pointer}, ptr {}",
                                    pointers[&binding.id]
                                ));
                            }
                            continue;
                        }
                        if single {
                            if arm.guard.is_some()
                                || tail_handoff.is_none_or(|(id, _)| id != binding.id)
                            {
                                self.bind_alias(binding.id, projection);
                            }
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
                    if slice_bindings.contains(&binding.id) {
                        let view = self.value(format!(
                            "load {}, ptr {}",
                            self.ty(&binding.ty),
                            slice_slots[&binding.id]
                        ));
                        self.bind_local(binding, &view);
                        continue;
                    }
                    let pointer = self.value(format!("load ptr, ptr {}", pointers[&binding.id]));
                    if ref_bindings.contains(&binding.id) {
                        if arm.guard.is_some()
                            && matches!(
                                &binding.ty,
                                Type::Reference(inner, true)
                                    if matches!(inner.as_ref(), Type::Array(_) | Type::Utf8String)
                            )
                        {
                            guard_array_refs.push((binding, pointer));
                        } else {
                            self.bind_local(binding, &pointer);
                        }
                    } else {
                        self.bind_storage(binding.id, pointer);
                    }
                }
            } else {
                // Every alternative of a switched arm binds the subject or its payload storage.
                for (binding, projection) in bindings {
                    if slice_bindings.contains(&binding.id) {
                        let view = self.expression_mode(projection, false);
                        self.bind_local(binding, &view);
                    } else {
                        self.bind_alias(binding.id, projection);
                    }
                }
            }
            for (binding, _) in bindings {
                if ref_bindings.contains(&binding.id) || slice_bindings.contains(&binding.id) {
                    continue;
                }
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
                // A42 / D32: in `when` guards, exclusive descriptor-backed payload bindings
                // (`ref mut [T]`, `ref mut utf8string`) are typed as shared descriptor refs
                // (`%tz.array`, `%tz.utf8string`), not `ptr`; bind a shared view for the guard
                // and rebind the exclusive `ptr` once the guard passes.
                for (binding, pointer) in &guard_array_refs {
                    let Type::Reference(inner, true) = &binding.ty else {
                        unreachable!()
                    };
                    let shared_ty = Type::Reference(inner.clone(), false);
                    let desc_ty = self.ty(&shared_ty);
                    let view = self.value(format!("load {desc_ty}, ptr {pointer}"));
                    let guard_slot = self.slot(&shared_ty);
                    self.instruction(format!("store {desc_ty} {view}, ptr {guard_slot}"));
                    self.bind_storage(binding.id, guard_slot);
                }
                let condition = self.with_temp_scope(|this| this.expression(guard));
                let success = self.label();
                let failed = self.label();
                self.branch(&condition, &success, &failed);
                self.begin(&failed);
                self.clear_pattern_temporaries(&temporaries);
                self.jump(next_arm);
                self.begin(&success);
                for (binding, pointer) in guard_array_refs {
                    self.bind_local(binding, &pointer);
                }
            }
            self.scopes.push(Vec::new());
            let views: Vec<usize> = bindings
                .iter()
                .filter(|(binding, _)| {
                    arm.views(binding, &types) || self.last_uses.views_readonly_copy(binding.id)
                })
                .map(|(binding, _)| binding.id)
                .collect();
            for (binding, _) in bindings {
                if tail_handoff.is_some_and(|(id, _)| id == binding.id) {
                    continue;
                }
                if views.contains(&binding.id)
                    || ref_bindings.contains(&binding.id)
                    || slice_bindings.contains(&binding.id)
                {
                    if self.last_uses.views_readonly_copy(binding.id)
                        && !ref_bindings.contains(&binding.id)
                        && !slice_bindings.contains(&binding.id)
                        && let Some(scope) = self.debug_scope
                        && binding.provenance == crate::syntax::Provenance::User
                        && binding.name != "_"
                        && let Some(pointer) = self.locals.get(&binding.id).cloned()
                        && let Some((variable, location)) =
                            self.globals
                                .debug_variable(self.module, scope, binding, None)
                    {
                        let dbg_slot = self.fresh();
                        self.allocas
                            .push(format!("{dbg_slot} = alloca ptr, align 8"));
                        let previous = if binding.span == Span::default() {
                            None
                        } else {
                            Some(std::mem::replace(&mut self.current_span, binding.span))
                        };
                        self.instruction(format!("store ptr {pointer}, ptr {dbg_slot}"));
                        if let Some(previous) = previous {
                            self.current_span = previous;
                        }
                        self.intrinsics.insert(
                            "declare void @llvm.dbg.declare(metadata, metadata, metadata)".into(),
                        );
                        self.debug_declarations.push(format!(
                            "call void @llvm.dbg.declare(metadata ptr {dbg_slot}, metadata !{variable}, metadata !DIExpression(DW_OP_deref)), !dbg !{location}"
                        ));
                    }
                    // The body keeps reading the matched storage in place (or already holds its
                    // direct payload `ref mut` pointer).
                    continue;
                }
                let expression = TypedExpr {
                    kind: TypedExprKind::Local(binding.id),
                    ty: binding.ty.clone(),
                    span: binding.span,
                };
                if !lent
                    && (self.last_uses.moves_binding(binding.span)
                        || (tail_handoff.is_some()
                            && !binding.ty.is_copy(&types)
                            && !arm.borrowed.contains(&binding.id)))
                {
                    self.moving_bindings.insert(binding.id);
                }
                let taken = self.take_part(local.id, binding, &expression);
                let value = (!taken).then(|| self.expression(&expression));
                self.moving_bindings.remove(&binding.id);
                let Some(value) = value else {
                    continue;
                };
                self.borrowed_locals.remove(&binding.id);
                self.frame_locals.remove(&binding.id);
                self.bind_local(binding, &value);
            }
            let mut restore_subject_moved = None;
            if let Some((tail_id, depth)) = tail_handoff {
                let (binding, _) = bindings
                    .iter()
                    .find(|(binding, _)| binding.id == tail_id)
                    .expect("tail handoff binding belongs to the arm");
                let subject_slot = self.locals.get(&local.id).cloned();
                let was_moved = subject_slot
                    .as_ref()
                    .is_some_and(|slot| self.moved_slots.contains(slot));
                if !was_moved {
                    restore_subject_moved = subject_slot;
                }
                let subject_expr = TypedExpr {
                    kind: TypedExprKind::Local(local.id),
                    ty: local.ty.clone(),
                    span: binding.span,
                };
                self.moving_bindings.insert(local.id);
                let mut value = self.read_place(&subject_expr, true, true);
                self.moving_bindings.remove(&local.id);
                let Type::List(element) = &local.ty else {
                    unreachable!("a list tail pattern matches a list")
                };
                let element = element.clone();
                for _ in 0..depth {
                    let head = self.value(format!("extractvalue %tz.list {value}, 0"));
                    let length = self.value(format!("extractvalue %tz.list {value}, 1"));
                    value = self.list_pop_front(&element, &head, &length);
                }
                self.borrowed_locals.remove(&binding.id);
                self.frame_locals.remove(&binding.id);
                self.bind_local(binding, &value);
            }
            let guard_facts = arm
                .guard
                .as_ref()
                .map(|guard| self.ranges.enter_condition(self.module, guard));
            self.cover(crate::coverage::RegionKind::Arm, arm.body.span);
            if tail && self.ty(&arm.body.ty) == self.ty(result_type) {
                self.tail(&arm.body);
            } else if tail {
                let _ = self.expression(&arm.body);
                self.instruction("unreachable");
            } else {
                // Several arms are alternatives for the one value (see `slots_bytes`).
                let alternatives = usize::from(arms.len() > 1);
                let value = match &mut delivery {
                    Arms::Meet(Some(frames)) => {
                        self.unmarked_frames += alternatives;
                        let (value, arm_frames) = self.frame_inner(&arm.body);
                        self.unmarked_frames -= alternatives;
                        if self.ty(&arm.body.ty) == self.ty(result_type) {
                            frames.extend(arm_frames);
                        }
                        value
                    }
                    Arms::Store {
                        storage,
                        framed,
                        frames,
                    } if self.ty(&arm.body.ty) == self.ty(result_type) => {
                        let alternatives = if *framed { alternatives } else { 0 };
                        self.unmarked_frames += alternatives;
                        frames.extend(self.store(&arm.body, storage, *framed));
                        self.unmarked_frames -= alternatives;
                        String::new()
                    }
                    _ => self.expression(&arm.body),
                };
                let scope = self.scopes.last().unwrap().clone();
                self.drop_scope(&scope);
                self.drop_scope(&temporaries);
                let incoming_value = if self.ty(&arm.body.ty) == self.ty(result_type) {
                    value.as_str()
                } else {
                    "poison"
                };
                incoming.push(format!("[ {incoming_value}, %{} ]", self.block));
                self.jump(&done);
            }
            if let Some(facts) = guard_facts {
                self.ranges.leave_condition(facts);
            }
            if let Some(slot) = restore_subject_moved {
                self.moved_slots.remove(&slot);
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
        if self.globals.tag_facts != TagFacts::Proven
            || !switch
                .as_ref()
                .is_some_and(|plan| self.covers_all_cases(plan, &local.ty))
        {
            self.emit_trap(TrapKind::PatternMismatch);
        }
        self.instruction("unreachable");
        self.borrowed_locals.remove(&local.id);
        self.frame_locals.remove(&local.id);
        let scope = self.scopes.pop().unwrap();
        if tail {
            return String::new();
        }
        self.begin(&done);
        let result = if matches!(delivery, Arms::Store { .. }) {
            String::new()
        } else {
            self.value(format!(
                "phi {} {}",
                self.ty(result_type),
                incoming.join(", ")
            ))
        };
        self.drop_scope(&scope);
        result
    }

    fn clear_pattern_temporaries(&mut self, temporaries: &[Owned]) {
        for owned in temporaries.iter().rev() {
            self.drop_slot(owned, None);
            let Owned { slot, ty, .. } = owned;
            self.instruction(format!("store {} zeroinitializer, ptr {slot}", self.ty(ty)));
        }
    }
}
