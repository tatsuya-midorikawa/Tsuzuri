use super::*;

impl FunctionEmitter<'_, '_> {
    pub(in crate::llvm) fn sequence_next(&mut self, ty: &Type) -> String {
        let Type::Function(parameters, _) = ty else {
            unreachable!("builtin function type");
        };
        let sequence = &parameters[0];
        let Type::Record(id, arguments) = sequence else {
            unreachable!("validated sequence representation");
        };
        let fields = self.module.types().record_fields(*id, arguments);
        let head_type = &fields[0];
        let step_type = &fields[1];
        let result_type = ty.after_arguments(1);
        let callback_type = Type::function(vec![Type::Unit], result_type.clone());
        let result_slot = self.slot(&result_type);
        let head = self.value(format!("extractvalue {} %arg0, 0", self.ty(sequence)));
        let step = self.value(format!("extractvalue {} %arg0, 1", self.ty(sequence)));
        // The remainder of a finished sequence is `Seq.empty`, and an exhausted result holds
        // `None`. Both are built rather than zeroed, because a layout may encode `None` in
        // bytes other than zero (PM01).
        let none_head = self.nullary_value(head_type, "None");
        let none_step = self.nullary_value(step_type, "None");
        let sequence_ty = self.ty(sequence);
        let empty_sequence = self.value(format!(
            "insertvalue {sequence_ty} zeroinitializer, {} {none_head}, 0",
            self.ty(head_type)
        ));
        let empty_sequence = self.value(format!(
            "insertvalue {sequence_ty} {empty_sequence}, {} {none_step}, 1",
            self.ty(step_type)
        ));
        let tag = self.tag_value(head_type, &head);
        let has_head = self.value(format!("icmp eq i32 {tag}, 1"));
        let ready = self.label();
        let deferred = self.label();
        let invoke = self.label();
        let empty = self.label();
        let done = self.label();
        self.branch(&has_head, &ready, &deferred);
        self.begin(&ready);
        self.drop_value(step_type, &step);
        let result = self.value(format!(
            "insertvalue {} zeroinitializer, {sequence_ty} {empty_sequence}, 0",
            self.ty(&result_type)
        ));
        let result = self.value(format!(
            "insertvalue {} {result}, {} {head}, 1",
            self.ty(&result_type),
            self.ty(head_type)
        ));
        self.instruction(format!(
            "store {} {result}, ptr {result_slot}",
            self.ty(&result_type)
        ));
        self.jump(&done);
        self.begin(&deferred);
        self.drop_value(head_type, &head);
        let tag = self.tag_value(step_type, &step);
        let has_step = self.value(format!("icmp eq i32 {tag}, 1"));
        self.branch(&has_step, &invoke, &empty);
        self.begin(&invoke);
        let callback = self.payload_value(step_type, &step, &callback_type);
        let result = self
            .apply_value(&callback, &callback_type, Some((&Type::Unit, "0")), false)
            .0;
        self.instruction(format!(
            "store {} {result}, ptr {result_slot}",
            self.ty(&result_type)
        ));
        self.jump(&done);
        self.begin(&empty);
        let result = self.value(format!(
            "insertvalue {} zeroinitializer, {sequence_ty} {empty_sequence}, 0",
            self.ty(&result_type)
        ));
        let result = self.value(format!(
            "insertvalue {} {result}, {} {none_head}, 1",
            self.ty(&result_type),
            self.ty(head_type)
        ));
        self.instruction(format!(
            "store {} {result}, ptr {result_slot}",
            self.ty(&result_type)
        ));
        self.jump(&done);
        self.begin(&done);
        self.value(format!("load {}, ptr {result_slot}", self.ty(&result_type)))
    }

    pub(in crate::llvm) fn sequence_state(
        &mut self,
        instance: &BuiltinInstance,
        ty: &Type,
        extra_definitions: &mut String,
    ) -> String {
        let Type::Function(parameters, _) = ty else {
            unreachable!("builtin function type");
        };
        let env_val_ty = &instance.types[0];
        let state_ty = &instance.types[1];
        let item_ty = &instance.types[2];
        let step_ty = &parameters[0];
        let sequence_ty = ty.after_arguments(3);
        let Type::Record(seq_id, seq_args) = &sequence_ty else {
            unreachable!("validated sequence representation");
        };
        let seq_fields = self.module.types().record_fields(*seq_id, seq_args);
        let head_ty = &seq_fields[0];
        let step_field_ty = &seq_fields[1];
        let next_result_ty = Type::Tuple(vec![sequence_ty.clone(), head_ty.clone()]);
        let callback_ty = Type::function(vec![Type::Unit], next_result_ty.clone());
        let Type::Function(_, maybe_pair_ty) = step_ty else {
            unreachable!("Seq.__state step is a function");
        };
        let maybe_pair_ty = maybe_pair_ty.as_ref().clone();
        let ref_env_ty = Type::Reference(Box::new(env_val_ty.clone()), false);
        let step_arg_ty = Type::Tuple(vec![ref_env_ty, state_ty.clone()]);
        let pair_ty = Type::Tuple(vec![state_ty.clone(), item_ty.clone()]);

        let env_val_llvm = self.ty(env_val_ty);
        let state_llvm = self.ty(state_ty);
        let item_llvm = self.ty(item_ty);
        let step_arg_llvm = self.ty(&step_arg_ty);
        let pair_llvm = self.ty(&pair_ty);
        let sequence_llvm = self.ty(&sequence_ty);
        let next_result_llvm = self.ty(&next_result_ty);
        // Box layout: { step closure, immutable env (borrowed per step), mutable state (moved per step) }.
        let box_llvm = format!("{{ %tz.closure, {env_val_llvm}, {state_llvm} }}");
        let key = format!(
            "{}.{}.{}",
            mangled_type(item_ty, self.module),
            mangled_type(env_val_ty, self.module),
            mangled_type(state_ty, self.module)
        );
        let desc_sym = format!("@tz.desc.seq_state.{key}");
        let apply_sym = format!("@tz.seq.apply.{key}");
        let clone_sym = format!("@tz.seq.clone.{key}");
        let drop_sym = format!("@tz.seq.drop.{key}");

        // Clone helper: allocates a new box and clones step, immutable env, and remaining state.
        let mut clone_em = FunctionEmitter::new(
            self.module,
            self.function,
            self.function_id,
            self.builtins,
            self.intrinsics,
            self.globals,
            self.specializations,
        );
        clone_em.current_span = self.current_span;
        let allocation = clone_em.value(format!(
            "call ptr @tz.alloc(i64 ptrtoint (ptr getelementptr ({box_llvm}, ptr null, i32 1) to i64))"
        ));
        let c_step_ptr = clone_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr %env, i32 0, i32 0"
        ));
        let c_step = clone_em.value(format!("load %tz.closure, ptr {c_step_ptr}"));
        let c_step = clone_em.clone_value(step_ty, &c_step);
        let c_step_dst = clone_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr {allocation}, i32 0, i32 0"
        ));
        clone_em.instruction(format!("store %tz.closure {c_step}, ptr {c_step_dst}"));
        let c_env_ptr = clone_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr %env, i32 0, i32 1"
        ));
        let c_env = clone_em.value(format!("load {env_val_llvm}, ptr {c_env_ptr}"));
        let c_env = clone_em.clone_value(env_val_ty, &c_env);
        let c_env_dst = clone_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr {allocation}, i32 0, i32 1"
        ));
        clone_em.instruction(format!("store {env_val_llvm} {c_env}, ptr {c_env_dst}"));
        let c_state_ptr = clone_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr %env, i32 0, i32 2"
        ));
        let c_state = clone_em.value(format!("load {state_llvm}, ptr {c_state_ptr}"));
        let c_state = clone_em.clone_value(state_ty, &c_state);
        let c_state_dst = clone_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr {allocation}, i32 0, i32 2"
        ));
        clone_em.instruction(format!("store {state_llvm} {c_state}, ptr {c_state_dst}"));
        clone_em.instruction(format!("ret ptr {allocation}"));
        extra_definitions.push_str(&clone_em.auxiliary(&format!("ptr {clone_sym}(ptr %env)")));

        // Drop helper: drops step, immutable env, and remaining state (for early loop exits).
        let mut drop_em = FunctionEmitter::new(
            self.module,
            self.function,
            self.function_id,
            self.builtins,
            self.intrinsics,
            self.globals,
            self.specializations,
        );
        drop_em.current_span = self.current_span;
        let d_step_ptr = drop_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr %env, i32 0, i32 0"
        ));
        let d_step = drop_em.value(format!("load %tz.closure, ptr {d_step_ptr}"));
        drop_em.drop_value(step_ty, &d_step);
        let d_env_ptr = drop_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr %env, i32 0, i32 1"
        ));
        let d_env = drop_em.value(format!("load {env_val_llvm}, ptr {d_env_ptr}"));
        drop_em.drop_value(env_val_ty, &d_env);
        let d_state_ptr = drop_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr %env, i32 0, i32 2"
        ));
        let d_state = drop_em.value(format!("load {state_llvm}, ptr {d_state_ptr}"));
        drop_em.drop_value(state_ty, &d_state);
        drop_em.instruction("call void @tz.free(ptr %env)");
        drop_em.instruction("ret void");
        extra_definitions.push_str(&drop_em.auxiliary(&format!("void {drop_sym}(ptr %env)")));

        // Apply helper: borrows env in place, moves state into step, reuses %env on Some, frees on None.
        let attributes = apply_attributes(self.globals);
        let section = macho_relocated_const_section(self.globals.wasm);
        let mut apply_em = FunctionEmitter::new(
            self.module,
            self.function,
            self.function_id,
            self.builtins,
            self.intrinsics,
            self.globals,
            self.specializations,
        );
        apply_em.current_span = self.current_span;
        let result_slot = apply_em.slot(&next_result_ty);
        let a_step_ptr = apply_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr %env, i32 0, i32 0"
        ));
        let a_step = apply_em.value(format!("load %tz.closure, ptr {a_step_ptr}"));
        let a_env_ptr = apply_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr %env, i32 0, i32 1"
        ));
        let a_state_ptr = apply_em.value(format!(
            "getelementptr inbounds {box_llvm}, ptr %env, i32 0, i32 2"
        ));
        let a_state = apply_em.value(format!("load {state_llvm}, ptr {a_state_ptr}"));
        let step_arg = apply_em.value(format!(
            "insertvalue {step_arg_llvm} zeroinitializer, ptr {a_env_ptr}, 0"
        ));
        let step_arg = apply_em.value(format!(
            "insertvalue {step_arg_llvm} {step_arg}, {state_llvm} {a_state}, 1"
        ));
        let maybe_pair = apply_em
            .apply_value(&a_step, step_ty, Some((&step_arg_ty, &step_arg)), true)
            .0;
        let tag = apply_em.tag_value(&maybe_pair_ty, &maybe_pair);
        let has_item = apply_em.value(format!("icmp eq i32 {tag}, 1"));
        let yield_lbl = apply_em.label();
        let done_lbl = apply_em.label();
        let exit_lbl = apply_em.label();
        apply_em.branch(&has_item, &yield_lbl, &done_lbl);

        apply_em.begin(&yield_lbl);
        let pair = apply_em.payload_value(&maybe_pair_ty, &maybe_pair, &pair_ty);
        let next_state = apply_em.value(format!("extractvalue {pair_llvm} {pair}, 0"));
        let item = apply_em.value(format!("extractvalue {pair_llvm} {pair}, 1"));
        apply_em.instruction(format!(
            "store {state_llvm} {next_state}, ptr {a_state_ptr}"
        ));
        let none_head = apply_em.nullary_value(head_ty, "None");
        let same_closure = apply_em.value(format!(
            "insertvalue %tz.closure zeroinitializer, ptr {desc_sym}, 0"
        ));
        let same_closure = apply_em.value(format!(
            "insertvalue %tz.closure {same_closure}, ptr %env, 1"
        ));
        let some_step = apply_em.construct_value(
            step_field_ty,
            1,
            Some((same_closure, "%tz.closure".to_owned())),
        );
        let same_seq = apply_em.value(format!(
            "insertvalue {sequence_llvm} zeroinitializer, {} {none_head}, 0",
            apply_em.ty(head_ty)
        ));
        let same_seq = apply_em.value(format!(
            "insertvalue {sequence_llvm} {same_seq}, {} {some_step}, 1",
            apply_em.ty(step_field_ty)
        ));
        let some_head = apply_em.construct_value(head_ty, 1, Some((item, item_llvm)));
        let y_res = apply_em.value(format!(
            "insertvalue {next_result_llvm} zeroinitializer, {sequence_llvm} {same_seq}, 0"
        ));
        let y_res = apply_em.value(format!(
            "insertvalue {next_result_llvm} {y_res}, {} {some_head}, 1",
            apply_em.ty(head_ty)
        ));
        apply_em.instruction(format!(
            "store {next_result_llvm} {y_res}, ptr {result_slot}"
        ));
        apply_em.jump(&exit_lbl);

        // On None, %a_state was already consumed by step; drop %a_step and %a_env, then free %env.
        apply_em.begin(&done_lbl);
        apply_em.drop_value(step_ty, &a_step);
        let a_env = apply_em.value(format!("load {env_val_llvm}, ptr {a_env_ptr}"));
        apply_em.drop_value(env_val_ty, &a_env);
        apply_em.instruction("call void @tz.free(ptr %env)");
        let e_none_head = apply_em.nullary_value(head_ty, "None");
        let e_none_step = apply_em.nullary_value(step_field_ty, "None");
        let empty_seq = apply_em.value(format!(
            "insertvalue {sequence_llvm} zeroinitializer, {} {e_none_head}, 0",
            apply_em.ty(head_ty)
        ));
        let empty_seq = apply_em.value(format!(
            "insertvalue {sequence_llvm} {empty_seq}, {} {e_none_step}, 1",
            apply_em.ty(step_field_ty)
        ));
        let d_res = apply_em.value(format!(
            "insertvalue {next_result_llvm} zeroinitializer, {sequence_llvm} {empty_seq}, 0"
        ));
        let d_res = apply_em.value(format!(
            "insertvalue {next_result_llvm} {d_res}, {} {e_none_head}, 1",
            apply_em.ty(head_ty)
        ));
        apply_em.instruction(format!(
            "store {next_result_llvm} {d_res}, ptr {result_slot}"
        ));
        apply_em.jump(&exit_lbl);

        apply_em.begin(&exit_lbl);
        let final_res = apply_em.value(format!("load {next_result_llvm}, ptr {result_slot}"));
        apply_em.instruction(format!("ret {next_result_llvm} {final_res}"));
        extra_definitions.push_str(&apply_em.auxiliary_with(
            &format!("{next_result_llvm} {apply_sym}(i8 %arg0, ptr %env, i1 %borrow)"),
            attributes,
        ));
        extra_definitions.push_str(&format!(
            "{desc_sym} = internal unnamed_addr constant %tz.closure.desc {{ ptr {apply_sym}, ptr {clone_sym}, ptr {drop_sym} }}{section}\n\n"
        ));

        // Allocate state box once and wrap it in `Seq { head: None, step: Some { desc, env } }`.
        let env = self.value(format!(
            "call ptr @tz.alloc(i64 ptrtoint (ptr getelementptr ({box_llvm}, ptr null, i32 1) to i64))"
        ));
        let step_ptr = self.value(format!(
            "getelementptr inbounds {box_llvm}, ptr {env}, i32 0, i32 0"
        ));
        self.instruction(format!("store %tz.closure %arg0, ptr {step_ptr}"));
        let env_ptr = self.value(format!(
            "getelementptr inbounds {box_llvm}, ptr {env}, i32 0, i32 1"
        ));
        self.instruction(format!("store {env_val_llvm} %arg1, ptr {env_ptr}"));
        let state_ptr = self.value(format!(
            "getelementptr inbounds {box_llvm}, ptr {env}, i32 0, i32 2"
        ));
        self.instruction(format!("store {state_llvm} %arg2, ptr {state_ptr}"));
        let closure = self.value(format!(
            "insertvalue %tz.closure zeroinitializer, ptr {desc_sym}, 0"
        ));
        let closure = self.value(format!("insertvalue %tz.closure {closure}, ptr {env}, 1"));
        let none_head = self.nullary_value(head_ty, "None");
        let some_step =
            self.construct_value(step_field_ty, 1, Some((closure, self.ty(&callback_ty))));
        let seq = self.value(format!(
            "insertvalue {sequence_llvm} zeroinitializer, {} {none_head}, 0",
            self.ty(head_ty)
        ));
        self.value(format!(
            "insertvalue {sequence_llvm} {seq}, {} {some_step}, 1",
            self.ty(step_field_ty)
        ))
    }

    pub(in crate::llvm) fn integer_builtin(
        &mut self,
        instance: &BuiltinInstance,
        signature: &Type,
    ) -> String {
        use Builtin::*;
        let Type::Integer(bits, signed) = instance.types[0] else {
            unreachable!("integer constraints checked")
        };
        let ty = format!("i{bits}");
        let order = if signed { "s" } else { "u" };
        match instance.builtin {
            IntMin | IntMax => {
                let operation = if instance.builtin == IntMin {
                    "min"
                } else {
                    "max"
                };
                let name = format!("@llvm.{order}{operation}.{ty}");
                self.intrinsics
                    .insert(format!("declare {ty} {name}({ty}, {ty})"));
                self.value(format!("call {ty} {name}({ty} %arg0, {ty} %arg1)"))
            }
            IntClamp => {
                let valid = self.value(format!("icmp {order}le {ty} %arg1, %arg2"));
                self.guard(&valid, TrapKind::NumericRuntime);
                let low = self.value(format!("icmp {order}lt {ty} %arg0, %arg1"));
                let value = self.value(format!("select i1 {low}, {ty} %arg1, {ty} %arg0"));
                let high = self.value(format!("icmp {order}gt {ty} {value}, %arg2"));
                self.value(format!("select i1 {high}, {ty} %arg2, {ty} {value}"))
            }
            IntSelect => self.value(format!("select i1 %arg0, {ty} %arg1, {ty} %arg2")),
            IntAbs | IntUnsignedAbs => {
                let negative = self.value(format!("icmp slt {ty} %arg0, 0"));
                let negated = self.value(format!("sub {ty} 0, %arg0"));
                self.value(format!("select i1 {negative}, {ty} {negated}, {ty} %arg0"))
            }
            IntAbsDiff => {
                let order = self.value(format!("icmp {order}lt {ty} %arg0, %arg1"));
                let left = self.value(format!("sub {ty} %arg1, %arg0"));
                let right = self.value(format!("sub {ty} %arg0, %arg1"));
                self.value(format!("select i1 {order}, {ty} {left}, {ty} {right}"))
            }
            IntCountOnes | IntLeadingZeros | IntTrailingZeros => {
                let operation = match instance.builtin {
                    IntCountOnes => "ctpop",
                    IntLeadingZeros => "ctlz",
                    _ => "cttz",
                };
                let name = format!("@llvm.{operation}.{ty}");
                let zero = instance.builtin != IntCountOnes;
                self.intrinsics.insert(format!(
                    "declare {ty} {name}({ty}{})",
                    if zero { ", i1" } else { "" }
                ));
                let value = self.value(format!(
                    "call {ty} {name}({ty} %arg0{})",
                    if zero { ", i1 false" } else { "" }
                ));
                if bits == 64 {
                    value
                } else {
                    self.value(format!(
                        "{} {ty} {value} to i64",
                        if bits < 64 { "zext" } else { "trunc" }
                    ))
                }
            }
            IntRotateLeft | IntRotateRight => {
                let amount = self.value(format!("and i64 %arg1, {}", bits - 1));
                let amount = if bits == 64 {
                    amount
                } else {
                    self.value(format!(
                        "{} i64 {amount} to {ty}",
                        if bits < 64 { "trunc" } else { "zext" }
                    ))
                };
                let operation = if instance.builtin == IntRotateLeft {
                    "fshl"
                } else {
                    "fshr"
                };
                let name = format!("@llvm.{operation}.{ty}");
                self.intrinsics
                    .insert(format!("declare {ty} {name}({ty}, {ty}, {ty})"));
                self.value(format!(
                    "call {ty} {name}({ty} %arg0, {ty} %arg0, {ty} {amount})"
                ))
            }
            IntSwapBytes if bits == 8 => "%arg0".into(),
            IntSwapBytes | IntReverseBits => {
                let operation = if instance.builtin == IntSwapBytes {
                    "bswap"
                } else {
                    "bitreverse"
                };
                let name = format!("@llvm.{operation}.{ty}");
                self.intrinsics.insert(format!("declare {ty} {name}({ty})"));
                self.value(format!("call {ty} {name}({ty} %arg0)"))
            }
            IntIsPowerOfTwo => {
                let nonzero = self.value(format!("icmp ne {ty} %arg0, 0"));
                let previous = self.value(format!("sub {ty} %arg0, 1"));
                let common = self.value(format!("and {ty} %arg0, {previous}"));
                let single = self.value(format!("icmp eq {ty} {common}, 0"));
                self.value(format!("and i1 {nonzero}, {single}"))
            }
            IntWideningMul => {
                let result = self.ty(&signature.after_arguments(2));
                let extension = if signed { "sext" } else { "zext" };
                let left = self.value(format!("{extension} {ty} %arg0 to {result}"));
                let right = self.value(format!("{extension} {ty} %arg1 to {result}"));
                self.value(format!("mul {result} {left}, {right}"))
            }
            IntSaturatingAdd | IntSaturatingSub => {
                let operation = if instance.builtin == IntSaturatingAdd {
                    "add"
                } else {
                    "sub"
                };
                let name = format!("@llvm.{order}{operation}.sat.{ty}");
                self.intrinsics
                    .insert(format!("declare {ty} {name}({ty}, {ty})"));
                self.value(format!("call {ty} {name}({ty} %arg0, {ty} %arg1)"))
            }
            IntCheckedAdd | IntCheckedSub | IntCheckedMul | IntSaturatingMul | IntCheckedNeg => {
                let operation = match instance.builtin {
                    IntCheckedAdd => "add",
                    IntCheckedSub | IntCheckedNeg => "sub",
                    _ => "mul",
                };
                let (left, right) = if instance.builtin == IntCheckedNeg {
                    ("0", "%arg0")
                } else {
                    ("%arg0", "%arg1")
                };
                let (value, overflow) =
                    self.checked_integer_arithmetic(bits, signed, operation, left, right);
                if instance.builtin == IntSaturatingMul {
                    let maximum = if signed {
                        (1u128 << (bits - 1)) - 1
                    } else {
                        u128::MAX >> (128 - bits)
                    };
                    let limit = if signed {
                        let signs = self.value(format!("xor {ty} {left}, {right}"));
                        let negative = self.value(format!("icmp slt {ty} {signs}, 0"));
                        self.value(format!(
                            "select i1 {negative}, {ty} {}, {ty} {maximum}",
                            1u128 << (bits - 1)
                        ))
                    } else {
                        maximum.to_string()
                    };
                    self.value(format!("select i1 {overflow}, {ty} {limit}, {ty} {value}"))
                } else {
                    let result =
                        signature.after_arguments(instance.builtin.scheme().parameters.len());
                    self.integer_none_on(&result, &overflow);
                    self.integer_some(&result, &instance.types[0], &value)
                }
            }
            IntCheckedDiv | IntCheckedRem => {
                let result = signature.after_arguments(2);
                let mut invalid = self.value(format!("icmp eq {ty} %arg1, 0"));
                if signed {
                    let minimum =
                        self.value(format!("icmp eq {ty} %arg0, {}", 1u128 << (bits - 1)));
                    let minus_one = self.value(format!("icmp eq {ty} %arg1, -1"));
                    let overflow = self.value(format!("and i1 {minimum}, {minus_one}"));
                    invalid = self.value(format!("or i1 {invalid}, {overflow}"));
                }
                self.integer_none_on(&result, &invalid);
                let operation = if instance.builtin == IntCheckedDiv {
                    "div"
                } else {
                    "rem"
                };
                let value = self.value(format!("{order}{operation} {ty} %arg0, %arg1"));
                self.integer_some(&result, &instance.types[0], &value)
            }
            IntWrappingAdd | IntWrappingSub | IntWrappingMul => {
                let instruction = wrapping_instruction(instance.builtin);
                self.value(format!("{instruction} {ty} %arg0, %arg1"))
            }
            IntWrappingNeg => self.value(format!("sub {ty} 0, %arg0")),
            IntWrappingPow | IntCheckedPow => self.integer_power(
                &instance.types[0],
                &signature.after_arguments(2),
                instance.builtin == IntCheckedPow,
            ),
            IntDivFloor | IntRemFloor => {
                let nonzero = self.value(format!("icmp ne {ty} %arg1, 0"));
                self.guard(&nonzero, TrapKind::IntegerDivisionByZero);
                if !signed {
                    let op = if instance.builtin == IntDivFloor {
                        "udiv"
                    } else {
                        "urem"
                    };
                    self.value(format!("{op} {ty} %arg0, %arg1"))
                } else {
                    let min_val = 1u128 << (bits - 1);
                    let is_min = self.value(format!("icmp eq {ty} %arg0, {min_val}"));
                    let is_m1 = self.value(format!("icmp eq {ty} %arg1, -1"));
                    let ovf = self.value(format!("and i1 {is_min}, {is_m1}"));
                    let safe = self.value(format!("xor i1 {ovf}, true"));
                    self.guard(&safe, TrapKind::IntegerDivisionOverflow);
                    let q = self.value(format!("sdiv {ty} %arg0, %arg1"));
                    let r = self.value(format!("srem {ty} %arg0, %arg1"));
                    let r_nz = self.value(format!("icmp ne {ty} {r}, 0"));
                    let xored = self.value(format!("xor {ty} {r}, %arg1"));
                    let diff_sign = self.value(format!("icmp slt {ty} {xored}, 0"));
                    let adjust = self.value(format!("and i1 {r_nz}, {diff_sign}"));
                    if instance.builtin == IntDivFloor {
                        let q_adj = self.value(format!("sub {ty} {q}, 1"));
                        self.value(format!("select i1 {adjust}, {ty} {q_adj}, {ty} {q}"))
                    } else {
                        let r_adj = self.value(format!("add {ty} {r}, %arg1"));
                        self.value(format!("select i1 {adjust}, {ty} {r_adj}, {ty} {r}"))
                    }
                }
            }
            IntGcd | IntCheckedGcd | IntLcm | IntCheckedLcm => {
                let mag = |emitter: &mut Self, arg: &str| -> String {
                    if !signed {
                        arg.to_owned()
                    } else {
                        let neg = emitter.value(format!("icmp slt {ty} {arg}, 0"));
                        let flipped = emitter.value(format!("sub {ty} 0, {arg}"));
                        emitter.value(format!("select i1 {neg}, {ty} {flipped}, {ty} {arg}"))
                    }
                };
                let ua = mag(self, "%arg0");
                let ub = mag(self, "%arg1");
                let entry_blk = self.block.clone();
                let loop_blk = self.label();
                let step_blk = self.label();
                let done_blk = self.label();
                self.jump(&loop_blk);
                self.begin(&loop_blk);
                let ga = self.fresh();
                let gb = self.fresh();
                let gr = self.fresh();
                self.instruction(format!(
                    "{ga} = phi {ty} [ {ua}, %{entry_blk} ], [ {gb}, %{step_blk} ]"
                ));
                self.instruction(format!(
                    "{gb} = phi {ty} [ {ub}, %{entry_blk} ], [ {gr}, %{step_blk} ]"
                ));
                let gdone = self.value(format!("icmp eq {ty} {gb}, 0"));
                self.branch(&gdone, &done_blk, &step_blk);
                self.begin(&step_blk);
                self.instruction(format!("{gr} = urem {ty} {ga}, {gb}"));
                self.jump(&loop_blk);
                self.begin(&done_blk);

                match instance.builtin {
                    IntGcd => ga,
                    IntCheckedGcd => {
                        let result = signature.after_arguments(2);
                        if signed {
                            let invalid = self.value(format!("icmp slt {ty} {ga}, 0"));
                            self.integer_none_on(&result, &invalid);
                        }
                        self.integer_some(&result, &instance.types[0], &ga)
                    }
                    IntLcm => {
                        let a_zero = self.value(format!("icmp eq {ty} {ua}, 0"));
                        let b_zero = self.value(format!("icmp eq {ty} {ub}, 0"));
                        let any_zero = self.value(format!("or i1 {a_zero}, {b_zero}"));
                        let z_blk = self.label();
                        let nz_blk = self.label();
                        let end_blk = self.label();
                        self.branch(&any_zero, &z_blk, &nz_blk);
                        self.begin(&z_blk);
                        self.jump(&end_blk);
                        self.begin(&nz_blk);
                        let q = self.value(format!("udiv {ty} {ua}, {ga}"));
                        let prod = self.value(format!("mul {ty} {q}, {ub}"));
                        self.jump(&end_blk);
                        self.begin(&end_blk);
                        self.value(format!("phi {ty} [ 0, %{z_blk} ], [ {prod}, %{nz_blk} ]"))
                    }
                    IntCheckedLcm => {
                        let result = signature.after_arguments(2);
                        let a_zero = self.value(format!("icmp eq {ty} {ua}, 0"));
                        let b_zero = self.value(format!("icmp eq {ty} {ub}, 0"));
                        let any_zero = self.value(format!("or i1 {a_zero}, {b_zero}"));
                        let z_blk = self.label();
                        let nz_blk = self.label();
                        self.branch(&any_zero, &z_blk, &nz_blk);
                        self.begin(&z_blk);
                        let some_zero = self.integer_some(&result, &instance.types[0], "0");
                        self.instruction(format!("ret {} {some_zero}", self.ty(&result)));
                        self.begin(&nz_blk);
                        let q = self.value(format!("udiv {ty} {ua}, {ga}"));
                        self.intrinsics.insert(format!(
                            "declare {{ {ty}, i1 }} @llvm.umul.with.overflow.{ty}({ty}, {ty})"
                        ));
                        let pair = self.value(format!(
                            "call {{ {ty}, i1 }} @llvm.umul.with.overflow.{ty}({ty} {q}, {ty} {ub})"
                        ));
                        let prod = self.value(format!("extractvalue {{ {ty}, i1 }} {pair}, 0"));
                        let mut invalid =
                            self.value(format!("extractvalue {{ {ty}, i1 }} {pair}, 1"));
                        if signed {
                            let neg = self.value(format!("icmp slt {ty} {prod}, 0"));
                            invalid = self.value(format!("or i1 {invalid}, {neg}"));
                        }
                        self.integer_none_on(&result, &invalid);
                        self.integer_some(&result, &instance.types[0], &prod)
                    }
                    _ => unreachable!(),
                }
            }
            _ => unreachable!("integer builtins only"),
        }
    }

    /// A23 D8: the value of a full application of `Int.wrapping_add`, `wrapping_sub`,
    /// `wrapping_mul` or `wrapping_neg`, written inline: one instruction without `nsw` or `nuw`,
    /// operands from left to right. `None` for any other call.
    pub(in crate::llvm) fn wrapping_call(
        &mut self,
        builtin: Builtin,
        arguments: &[TypedExpr],
    ) -> Option<String> {
        match (builtin, arguments) {
            (
                Builtin::IntWrappingAdd | Builtin::IntWrappingSub | Builtin::IntWrappingMul,
                [left, right],
            ) => {
                let ty = self.ty(&left.ty);
                let left = self.expression(left);
                let right = self.expression(right);
                let instruction = wrapping_instruction(builtin);
                Some(self.value(format!("{instruction} {ty} {left}, {right}")))
            }
            (Builtin::IntWrappingNeg, [operand]) => {
                let ty = self.ty(&operand.ty);
                let operand = self.expression(operand);
                Some(self.value(format!("sub {ty} 0, {operand}")))
            }
            (Builtin::IntSelect, [cond, when_true, when_false]) => {
                let ty = self.ty(&when_true.ty);
                let cond = self.expression(cond);
                let when_true = self.expression(when_true);
                let when_false = self.expression(when_false);
                Some(self.value(format!(
                    "select i1 {cond}, {ty} {when_true}, {ty} {when_false}"
                )))
            }
            (Builtin::BoolLikely | Builtin::BoolUnlikely, [operand]) => {
                let operand = self.expression(operand);
                Some(self.emit_bool_expect(builtin, &operand))
            }
            _ => None,
        }
    }

    /// F24: emits `@llvm.expect.i1` for `Bool.likely` (`true`) or `Bool.unlikely` (`false`).
    pub(in crate::llvm) fn emit_bool_expect(&mut self, builtin: Builtin, operand: &str) -> String {
        let expected = if builtin == Builtin::BoolLikely {
            "true"
        } else {
            "false"
        };
        self.intrinsics
            .insert("declare i1 @llvm.expect.i1(i1, i1)".into());
        self.value(format!(
            "call i1 @llvm.expect.i1(i1 {operand}, i1 {expected})"
        ))
    }

    pub(in crate::llvm) fn integer_none_on(&mut self, result: &Type, invalid: &str) {
        let Type::Union(id, _) = result else {
            unreachable!("checked result is Maybe")
        };
        let none = self.module.unions[*id]
            .cases
            .iter()
            .position(|(name, _)| name == "None")
            .expect("Maybe.None exists");
        let failure = self.label();
        let success = self.label();
        self.branch(invalid, &failure, &success);
        self.begin(&failure);
        let value = self.construct_value(result, none, None);
        self.instruction(format!("ret {} {value}", self.ty(result)));
        self.begin(&success);
    }

    pub(in crate::llvm) fn integer_some(
        &mut self,
        result: &Type,
        element: &Type,
        value: &str,
    ) -> String {
        let Type::Union(id, _) = result else {
            unreachable!("checked result is Maybe")
        };
        let some = self.module.unions[*id]
            .cases
            .iter()
            .position(|(name, _)| name == "Some")
            .expect("Maybe.Some exists");
        self.construct_value(result, some, Some((value.to_owned(), self.ty(element))))
    }

    pub(in crate::llvm) fn checked_integer_arithmetic(
        &mut self,
        bits: u16,
        signed: bool,
        operation: &str,
        left: &str,
        right: &str,
    ) -> (String, String) {
        let ty = format!("i{bits}");
        if bits == 128 && operation == "mul" {
            let magnitude = |emitter: &mut Self, value: &str| {
                if !signed {
                    return value.to_owned();
                }
                let negative = emitter.value(format!("icmp slt i128 {value}, 0"));
                let negated = emitter.value(format!("sub i128 0, {value}"));
                emitter.value(format!(
                    "select i1 {negative}, i128 {negated}, i128 {value}"
                ))
            };
            let left_abs = magnitude(self, left);
            let right_abs = magnitude(self, right);
            let left_low = self.value(format!("and i128 {left_abs}, 18446744073709551615"));
            let left_high = self.value(format!("lshr i128 {left_abs}, 64"));
            let right_low = self.value(format!("and i128 {right_abs}, 18446744073709551615"));
            let right_high = self.value(format!("lshr i128 {right_abs}, 64"));
            let low = self.value(format!("mul i128 {left_low}, {right_low}"));
            let cross_left = self.value(format!("mul i128 {left_high}, {right_low}"));
            let cross_right = self.value(format!("mul i128 {left_low}, {right_high}"));
            let left_nonzero = self.value(format!("icmp ne i128 {left_high}, 0"));
            let right_nonzero = self.value(format!("icmp ne i128 {right_high}, 0"));
            let high_product = self.value(format!("and i1 {left_nonzero}, {right_nonzero}"));
            let high_left = self.value(format!("icmp ugt i128 {cross_left}, 18446744073709551615"));
            let high_right =
                self.value(format!("icmp ugt i128 {cross_right}, 18446744073709551615"));
            let low_carry = self.value(format!("lshr i128 {low}, 64"));
            let cross_left_low = self.value(format!("and i128 {cross_left}, 18446744073709551615"));
            let cross_right_low =
                self.value(format!("and i128 {cross_right}, 18446744073709551615"));
            let high = self.value(format!("add i128 {low_carry}, {cross_left_low}"));
            let high = self.value(format!("add i128 {high}, {cross_right_low}"));
            let carry = self.value(format!("icmp ugt i128 {high}, 18446744073709551615"));
            let overflow = self.value(format!("or i1 {high_product}, {high_left}"));
            let overflow = self.value(format!("or i1 {overflow}, {high_right}"));
            let mut overflow = self.value(format!("or i1 {overflow}, {carry}"));
            if signed {
                let signs = self.value(format!("xor i128 {left}, {right}"));
                let negative = self.value(format!("icmp slt i128 {signs}, 0"));
                let limit = self.value(format!(
                    "select i1 {negative}, i128 {}, i128 {}",
                    1u128 << 127,
                    (1u128 << 127) - 1
                ));
                let magnitude = self.value(format!("mul i128 {left_abs}, {right_abs}"));
                let too_large = self.value(format!("icmp ugt i128 {magnitude}, {limit}"));
                overflow = self.value(format!("or i1 {overflow}, {too_large}"));
            }
            let value = self.value(format!("mul i128 {left}, {right}"));
            return (value, overflow);
        }
        let name = format!(
            "@llvm.{}{operation}.with.overflow.{ty}",
            if signed { "s" } else { "u" }
        );
        self.intrinsics
            .insert(format!("declare {{ {ty}, i1 }} {name}({ty}, {ty})"));
        let pair = self.value(format!(
            "call {{ {ty}, i1 }} {name}({ty} {left}, {ty} {right})"
        ));
        (
            self.value(format!("extractvalue {{ {ty}, i1 }} {pair}, 0")),
            self.value(format!("extractvalue {{ {ty}, i1 }} {pair}, 1")),
        )
    }

    pub(in crate::llvm) fn integer_power(
        &mut self,
        element: &Type,
        result: &Type,
        checked: bool,
    ) -> String {
        let Type::Integer(bits, signed) = *element else {
            unreachable!("integer power type checked")
        };
        let ty = self.ty(element);
        let negative = self.value("icmp slt i64 %arg1, 0");
        if checked {
            self.integer_none_on(result, &negative);
        } else {
            let valid = self.value(format!("xor i1 {negative}, true"));
            self.guard(&valid, TrapKind::NumericRuntime);
        }
        let accumulator = self.spill(element, "1");
        let base = self.spill(element, "%arg0");
        let exponent = self.spill(&Type::I64, "%arg1");
        let test = self.label();
        let work = self.label();
        let multiply = self.label();
        let advance = self.label();
        let square = self.label();
        let done = self.label();
        self.jump(&test);
        self.begin(&test);
        let remaining = self.value(format!("load i64, ptr {exponent}"));
        let more = self.value(format!("icmp ne i64 {remaining}, 0"));
        self.branch(&more, &work, &done);
        self.begin(&work);
        let low = self.value(format!("and i64 {remaining}, 1"));
        let odd = self.value(format!("icmp ne i64 {low}, 0"));
        self.branch(&odd, &multiply, &advance);
        self.begin(&multiply);
        let value = self.value(format!("load {ty}, ptr {accumulator}"));
        let factor = self.value(format!("load {ty}, ptr {base}"));
        let product = if checked {
            let (product, overflow) =
                self.checked_integer_arithmetic(bits, signed, "mul", &value, &factor);
            self.integer_none_on(result, &overflow);
            product
        } else {
            self.value(format!("mul {ty} {value}, {factor}"))
        };
        self.instruction(format!("store {ty} {product}, ptr {accumulator}"));
        self.jump(&advance);
        self.begin(&advance);
        let remaining = self.value(format!("lshr i64 {remaining}, 1"));
        self.instruction(format!("store i64 {remaining}, ptr {exponent}"));
        let more = self.value(format!("icmp ne i64 {remaining}, 0"));
        self.branch(&more, &square, &done);
        self.begin(&square);
        let factor = self.value(format!("load {ty}, ptr {base}"));
        let product = if checked {
            let (product, overflow) =
                self.checked_integer_arithmetic(bits, signed, "mul", &factor, &factor);
            self.integer_none_on(result, &overflow);
            product
        } else {
            self.value(format!("mul {ty} {factor}, {factor}"))
        };
        self.instruction(format!("store {ty} {product}, ptr {base}"));
        self.jump(&test);
        self.begin(&done);
        let value = self.value(format!("load {ty}, ptr {accumulator}"));
        if checked {
            self.integer_some(result, element, &value)
        } else {
            value
        }
    }

    /// `Bytes.load_*` and `Bytes.store_*` (D18): after all the arguments, one check that the `W` bytes from the
    /// position lie inside the bytes (unsigned, so a negative position fails too), then one unaligned load or store
    /// of the word. Every supported target is little-endian, so only a big-endian word goes through `llvm.bswap`.
    /// The check comes first, so a store out of range writes no byte.
    pub(in crate::llvm) fn bytes_word_access(&mut self, builtin: Builtin) -> String {
        let (bits, _, store) = builtin.bytes_word().expect("a Bytes word builtin");
        let operands: &[&str] = if store {
            &["%arg0", "%arg1", "%arg2"]
        } else {
            &["%arg0", "%arg1"]
        };
        let bytes = operands[operands.len() - 1];
        let width = bits / 8;
        let length = self.value(format!("extractvalue %tz.array {bytes}, 1"));
        let enough = self.value(format!("icmp uge i64 {length}, {width}"));
        let last = self.value(format!("sub i64 {length}, {width}"));
        let inside = self.value(format!("icmp ule i64 %arg0, {last}"));
        let valid = self.value(format!("and i1 {enough}, {inside}"));
        self.guard(&valid, TrapKind::BoundsCheck);
        self.bytes_word(builtin, operands)
    }

    /// PR15: a `Bytes` word load or store whose position the range facts prove in range, at its call: the
    /// arguments in order, then the access of `bytes_word_access` without its check. The bytes are a place
    /// (`RangeFacts::view_target`), so their value needs no cleanup.
    pub(in crate::llvm) fn unchecked_bytes_access(
        &mut self,
        builtin: Builtin,
        arguments: &[TypedExpr],
    ) -> String {
        let temporary_base = self.temporaries.len();
        let values: Vec<String> = arguments
            .iter()
            .map(|argument| self.expression(argument))
            .collect();
        let operands: Vec<&str> = values.iter().map(String::as_str).collect();
        let result = self.bytes_word(builtin, &operands);
        self.temporaries.truncate(temporary_base);
        result
    }

    /// The unaligned load or store of the word of `builtin`; `operands` are the position, the word of a store and
    /// the bytes, as the arguments of the builtin.
    fn bytes_word(&mut self, builtin: Builtin, operands: &[&str]) -> String {
        let (bits, big_endian, store) = builtin.bytes_word().expect("a Bytes word builtin");
        let bytes = operands[operands.len() - 1];
        let data = self.value(format!("extractvalue %tz.array {bytes}, 0"));
        let pointer = self.value(format!(
            "getelementptr inbounds i8, ptr {data}, i64 {}",
            operands[0]
        ));
        let ty = format!("i{bits}");
        let swap = format!("@llvm.bswap.{ty}");
        if big_endian {
            self.intrinsics.insert(format!("declare {ty} {swap}({ty})"));
        }
        if store {
            let word = if big_endian {
                self.value(format!("call {ty} {swap}({ty} {})", operands[1]))
            } else {
                operands[1].to_owned()
            };
            self.instruction(format!("store {ty} {word}, ptr {pointer}, align 1"));
            "0".to_owned()
        } else {
            let word = self.value(format!("load {ty}, ptr {pointer}, align 1"));
            if big_endian {
                self.value(format!("call {ty} {swap}({ty} {word})"))
            } else {
                word
            }
        }
    }

    /// `Bytes.__write_i64_ascii`, `Bytes.__write_u64_ascii`, and `Bytes.__write_u64_hex_ascii`
    /// (D20): compute the exact ASCII byte width first, guard `(length >= width) && (pos <=u length - width)`
    /// once with `TrapKind::BoundsCheck` so no byte is written on failure, then emit directly into
    /// `[data + pos, data + pos + width)` via `integer.ll` and return `pos + width`.
    pub(in crate::llvm) fn bytes_write_ascii(&mut self, builtin: Builtin) -> String {
        let (digits, target) = match builtin {
            Builtin::BytesWriteU64Ascii => (
                self.value("call i64 @tz.integer.digits_u64(i64 %arg1)"),
                "%arg2",
            ),
            Builtin::BytesWriteI64Ascii => {
                let negative = self.value("icmp slt i64 %arg1, 0");
                let negated = self.value("sub i64 0, %arg1");
                let magnitude =
                    self.value(format!("select i1 {negative}, i64 {negated}, i64 %arg1"));
                let mag_digits =
                    self.value(format!("call i64 @tz.integer.digits_u64(i64 {magnitude})"));
                let sign_len = self.value(format!("zext i1 {negative} to i64"));
                (
                    self.value(format!("add i64 {mag_digits}, {sign_len}")),
                    "%arg2",
                )
            }
            Builtin::BytesWriteU64HexAscii => {
                self.intrinsics
                    .insert("declare i64 @llvm.ctlz.i64(i64, i1)".into());
                let lz = self.value("call i64 @llvm.ctlz.i64(i64 %arg1, i1 false)");
                let is_zero = self.value("icmp eq i64 %arg1, 0");
                let span = self.value(format!("sub i64 67, {lz}"));
                let nonzero = self.value(format!("lshr i64 {span}, 2"));
                (
                    self.value(format!("select i1 {is_zero}, i64 1, i64 {nonzero}")),
                    "%arg3",
                )
            }
            _ => unreachable!("a Bytes ASCII writer builtin"),
        };
        let length = self.value(format!("extractvalue %tz.array {target}, 1"));
        let enough = self.value(format!("icmp uge i64 {length}, {digits}"));
        let last = self.value(format!("sub i64 {length}, {digits}"));
        let inside = self.value(format!("icmp ule i64 %arg0, {last}"));
        let valid = self.value(format!("and i1 {enough}, {inside}"));
        self.guard(&valid, TrapKind::BoundsCheck);
        let data = self.value(format!("extractvalue %tz.array {target}, 0"));
        let end_offset = self.value(format!("add i64 %arg0, {digits}"));
        let end = self.value(format!(
            "getelementptr inbounds i8, ptr {data}, i64 {end_offset}"
        ));
        match builtin {
            Builtin::BytesWriteU64Ascii => {
                let _ = self.value(format!(
                    "call i32 @tz.integer.digits(ptr {end}, i64 %arg1, i32 1)"
                ));
            }
            Builtin::BytesWriteI64Ascii => {
                let _ = self.value(format!(
                    "call i32 @tz.integer.format(ptr {end}, i64 %arg1, i1 true)"
                ));
            }
            Builtin::BytesWriteU64HexAscii => {
                let _ = self.value(format!(
                    "call i32 @tz.integer.radix(ptr {end}, i64 0, i64 %arg1, i32 4, i1 %arg2)"
                ));
            }
            _ => unreachable!("a Bytes ASCII writer builtin"),
        }
        end_offset
    }

    /// `ByteWriter.__format_f64*` and `ByteWriter.__write_vec_*` (D31): zero-allocation numeric
    /// ASCII formatters writing either into an exclusive byte slice (`-1` on overflow) or directly
    /// into a `ref mut Vec<ubyte>`'s spare capacity (growing only if capacity is insufficient).
    pub(in crate::llvm) fn byte_writer_builtin(&mut self, builtin: Builtin) -> String {
        match builtin {
            Builtin::ByteWriterFormatF64 | Builtin::ByteWriterFormatF64Fixed => {
                self.byte_writer_format_f64(builtin == Builtin::ByteWriterFormatF64Fixed)
            }
            Builtin::ByteWriterWriteVecI64 => {
                let negative = self.value("icmp slt i64 %arg0, 0");
                let negated = self.value("sub i64 0, %arg0");
                let magnitude =
                    self.value(format!("select i1 {negative}, i64 {negated}, i64 %arg0"));
                let mag_digits =
                    self.value(format!("call i64 @tz.integer.digits_u64(i64 {magnitude})"));
                let sign_len = self.value(format!("zext i1 {negative} to i64"));
                let digits = self.value(format!("add i64 {mag_digits}, {sign_len}"));
                let (_, end) = self.append_byte_vec_tail("%arg1", &digits);
                let _ = self.value(format!(
                    "call i32 @tz.integer.format(ptr {end}, i64 %arg0, i1 true)"
                ));
                "0".to_owned()
            }
            Builtin::ByteWriterWriteVecU64 => {
                let digits = self.value("call i64 @tz.integer.digits_u64(i64 %arg0)");
                let (_, end) = self.append_byte_vec_tail("%arg1", &digits);
                let _ = self.value(format!(
                    "call i32 @tz.integer.digits(ptr {end}, i64 %arg0, i32 1)"
                ));
                "0".to_owned()
            }
            Builtin::ByteWriterWriteVecHex => {
                self.intrinsics
                    .insert("declare i64 @llvm.ctlz.i64(i64, i1)".into());
                let lz = self.value("call i64 @llvm.ctlz.i64(i64 %arg0, i1 false)");
                let is_zero = self.value("icmp eq i64 %arg0, 0");
                let span = self.value(format!("sub i64 67, {lz}"));
                let nonzero = self.value(format!("lshr i64 {span}, 2"));
                let digits = self.value(format!("select i1 {is_zero}, i64 1, i64 {nonzero}"));
                let (_, end) = self.append_byte_vec_tail("%arg2", &digits);
                let _ = self.value(format!(
                    "call i32 @tz.integer.radix(ptr {end}, i64 0, i64 %arg0, i32 4, i1 %arg1)"
                ));
                "0".to_owned()
            }
            Builtin::ByteWriterWriteVecF64 | Builtin::ByteWriterWriteVecF64Fixed => {
                let fixed = builtin == Builtin::ByteWriterWriteVecF64Fixed;
                let (value_arg, target_ptr, capacity) = if fixed {
                    let non_negative = self.value("icmp sge i64 %arg0, 0");
                    let within = self.value("icmp sle i64 %arg0, 4096");
                    let ok = self.value(format!("and i1 {non_negative}, {within}"));
                    self.guard(&ok, TrapKind::NumericRuntime);
                    ("%arg1", "%arg2", 4432usize)
                } else {
                    ("%arg0", "%arg1", 128usize)
                };
                let operand = self.fresh();
                self.allocas
                    .push(format!("{operand} = alloca double, align 8"));
                self.instruction(format!("store double {value_arg}, ptr {operand}"));
                let buffer = self.fresh();
                self.allocas
                    .push(format!("{buffer} = alloca [{capacity} x i8], align 16"));
                let count32 = if fixed {
                    let precision = self.value("trunc i64 %arg0 to i32");
                    self.value(format!(
                        "call i32 @tsuzuri_soft_format_fixed(ptr {buffer}, ptr {operand}, i32 2, i32 16, i32 {precision})"
                    ))
                } else {
                    self.value(format!(
                        "call i32 @tsuzuri_soft_format(ptr {buffer}, ptr {operand}, i32 2)"
                    ))
                };
                let count = self.value(format!("zext i32 {count32} to i64"));
                let (start, _) = self.append_byte_vec_tail(target_ptr, &count);
                self.vector_copy_slots(&Type::Integer(8, false), &start, &buffer, &count, false);
                "0".to_owned()
            }
            _ => unreachable!("a ByteWriter builtin"),
        }
    }

    pub(super) fn checksum_builtin(&mut self, builtin: Builtin) -> String {
        let symbol = match builtin {
            Builtin::ChecksumCrc32Update => "@tz.checksum.crc32",
            Builtin::ChecksumCrc32cUpdate => "@tz.checksum.crc32c",
            Builtin::ChecksumAdler32Update => "@tz.checksum.adler32",
            _ => unreachable!("a Checksum builtin"),
        };
        let data = self.value("extractvalue %tz.array %arg1, 0");
        let length = self.value("extractvalue %tz.array %arg1, 1");
        self.value(format!(
            "call i32 {symbol}(i32 %arg0, ptr {data}, i64 {length})"
        ))
    }

    fn append_byte_vec_tail(&mut self, target_ptr: &str, count: &str) -> (String, String) {
        let byte_ty = Type::Integer(8, false);
        let value = self.value(format!("load %tz.vec, ptr {target_ptr}"));
        let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
        let room = self.value(format!("sub i64 9223372036854775807, {length}"));
        let fits = self.value(format!("icmp ule i64 {count}, {room}"));
        self.guard(&fits, TrapKind::AllocationSize);
        let next_length = self.value(format!("add i64 {length}, {count}"));
        let grown = self.grow_vector(&byte_ty, &value, &next_length);
        let data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
        let start = self.value(format!(
            "getelementptr inbounds i8, ptr {data}, i64 {length}"
        ));
        let end = self.value(format!(
            "getelementptr inbounds i8, ptr {data}, i64 {next_length}"
        ));
        let updated = self.value(format!("insertvalue %tz.vec {grown}, i64 {next_length}, 1"));
        self.instruction(format!("store %tz.vec {updated}, ptr {target_ptr}"));
        (start, end)
    }

    fn byte_writer_format_f64(&mut self, fixed: bool) -> String {
        let (value_arg, target_arg, capacity) = if fixed {
            let non_negative = self.value("icmp sge i64 %arg0, 0");
            let within = self.value("icmp sle i64 %arg0, 4096");
            let ok = self.value(format!("and i1 {non_negative}, {within}"));
            self.guard(&ok, TrapKind::NumericRuntime);
            ("%arg1", "%arg2", 4432usize)
        } else {
            ("%arg0", "%arg1", 128usize)
        };
        let operand = self.fresh();
        self.allocas
            .push(format!("{operand} = alloca double, align 8"));
        self.instruction(format!("store double {value_arg}, ptr {operand}"));
        let buffer = self.fresh();
        self.allocas
            .push(format!("{buffer} = alloca [{capacity} x i8], align 16"));
        let count32 = if fixed {
            let precision = self.value("trunc i64 %arg0 to i32");
            self.value(format!(
                "call i32 @tsuzuri_soft_format_fixed(ptr {buffer}, ptr {operand}, i32 2, i32 16, i32 {precision})"
            ))
        } else {
            self.value(format!(
                "call i32 @tsuzuri_soft_format(ptr {buffer}, ptr {operand}, i32 2)"
            ))
        };
        let count = self.value(format!("zext i32 {count32} to i64"));
        let length = self.value(format!("extractvalue %tz.array {target_arg}, 1"));
        let fits = self.value(format!("icmp ule i64 {count}, {length}"));
        let copy_blk = self.label();
        let short_blk = self.label();
        self.branch(&fits, &copy_blk, &short_blk);
        self.begin(&short_blk);
        self.instruction("ret i64 -1");
        self.begin(&copy_blk);
        let data = self.value(format!("extractvalue %tz.array {target_arg}, 0"));
        self.vector_copy_slots(&Type::Integer(8, false), &data, &buffer, &count, false);
        count
    }
}

pub(in crate::llvm) fn emit_character_conversion(
    instance: &BuiltinInstance,
    ty: &Type,
    module: &CheckedModule,
) -> String {
    let symbol = builtin_symbol(instance, module);
    let result = ty.after_arguments(1);
    let llvm = llvm_type(&result, module);
    let input = if matches!(instance.builtin, Builtin::CharToU16 | Builtin::CharOfU16) {
        "i16"
    } else {
        "i32"
    };
    let body = if matches!(
        instance.builtin,
        Builtin::Utf8CharOfU32 | Builtin::Utf8CharOfU32Unchecked
    ) {
        let mut body = String::from(
            "  %below = icmp ult i32 %value, 55296\n  %above = icmp ugt i32 %value, 57343\n  %outside = or i1 %below, %above\n  %within = icmp ule i32 %value, 1114111\n  %valid = and i1 %outside, %within\n  br i1 %valid, label %valid_value, label %invalid\ninvalid:\n",
        );
        if instance.builtin == Builtin::Utf8CharOfU32 {
            let Type::Union(id, _) = &result else {
                unreachable!()
            };
            let cases = &module.unions[*id].cases;
            let none = cases.iter().position(|(name, _)| name == "None").unwrap();
            let some = cases.iter().position(|(name, _)| name == "Some").unwrap();
            let tag = tag_type(&result, module);
            let _ = writeln!(
                body,
                "  %none = insertvalue {llvm} zeroinitializer, {tag} {none}, 0\n  ret {llvm} %none\nvalid_value:\n  %some = insertvalue {llvm} zeroinitializer, {tag} {some}, 0\n  %result = insertvalue {llvm} %some, i32 %value, 1\n  ret {llvm} %result"
            );
        } else {
            body.push_str(
                "  call void @llvm.trap()\n  unreachable\nvalid_value:\n  ret i32 %value\n",
            );
        }
        body
    } else {
        format!("  ret {llvm} %value\n")
    };
    format!("define internal {llvm} {symbol}({input} %value) nounwind {{\nentry:\n{body}}}\n\n")
}

/// Entry-block buffer allocation paired with [`integer_text_in_buffer`].
/// Maximum ASCII code-unit length accepted by `@tz.string.to_ascii` (GD66).
const PARSE_ASCII_BUFFER: usize = 4096;

pub(in crate::llvm) const INTEGER_TEXT_BUFFER: &str = "  %buffer = alloca [40 x i8], align 16\n";

/// The IR that writes the decimal text of the integer `value` (of `bits` bits) into a new 40-byte
/// `%buffer` with `tz.integer.format`; it leaves the text in `%text` and its length in `%length`
/// (an i64). The formatter writes from the end of the buffer backwards.
pub(in crate::llvm) fn integer_text(value: &str, bits: u16, signed: bool) -> String {
    integer_text_with(value, bits, signed, true)
}

/// Same as [`integer_text`], writing into a `%buffer` already allocated at the top of `entry:` via
/// [`INTEGER_TEXT_BUFFER`] so callers like `console_main` keep allocas before every call (GA25).
pub(in crate::llvm) fn integer_text_in_buffer(value: &str, bits: u16, signed: bool) -> String {
    integer_text_with(value, bits, signed, false)
}

fn integer_text_with(value: &str, bits: u16, signed: bool, allocate: bool) -> String {
    let flag = if signed { "true" } else { "false" };
    let mut output = String::new();
    let call = if bits == 128 {
        format!("call i32 @tz.integer.format128(ptr %end, i128 {value}, i1 {flag})")
    } else if bits == 64 {
        format!("call i32 @tz.integer.format(ptr %end, i64 {value}, i1 {flag})")
    } else {
        let extension = if signed { "sext" } else { "zext" };
        let _ = writeln!(output, "  %wide = {extension} i{bits} {value} to i64");
        format!("call i32 @tz.integer.format(ptr %end, i64 %wide, i1 {flag})")
    };
    if allocate {
        output.push_str(INTEGER_TEXT_BUFFER);
    }
    let _ = write!(
        output,
        "%end = getelementptr inbounds i8, ptr %buffer, i64 40\n\
           %count = {call}\n\
           %length = zext i32 %count to i64\n\
           %offset = sub i64 40, %length\n\
           %text = getelementptr inbounds i8, ptr %buffer, i64 %offset\n"
    );
    output
}

pub(in crate::llvm) fn emit_display(
    instance: &BuiltinInstance,
    module: &CheckedModule,
    sso: bool,
) -> String {
    let symbol = builtin_symbol(instance, module);
    let ty = &instance.types[0];
    let value_type = llvm_type(ty, module);
    let borrowed = instance.builtin == Builtin::Display;
    let parameter = if borrowed && *ty != Type::Utf8String {
        "ptr"
    } else {
        &value_type
    };
    let mut globals = String::new();
    let mut body = String::new();
    match ty {
        Type::Char | Type::Utf8Char => {
            let value = if borrowed {
                let _ = writeln!(body, "  %value = load {value_type}, ptr %x");
                "%value"
            } else {
                "%x"
            };
            let value = if *ty == Type::Char {
                let _ = writeln!(body, "  %wide = zext i16 {value} to i32");
                "%wide"
            } else {
                value
            };
            let _ = writeln!(
                body,
                "  %result = call %tz.string @tz.character.display(i32 {value})\n  ret %tz.string %result"
            );
        }
        Type::String if !borrowed => body.push_str("  ret %tz.string %x\n"),
        Type::String if sso => {
            let _ = writeln!(
                body,
                "  %s = load %tz.string, ptr %x\n\
                   %length = extractvalue %tz.string %s, 1\n\
                   %inl_bit = and i64 %length, {}\n\
                   %is_inl = icmp ne i64 %inl_bit, 0\n\
                   br i1 %is_inl, label %inline, label %heap\n\
                 inline:\n\
                   ret %tz.string %s\n\
                 heap:\n\
                   %data = extractvalue %tz.string %s, 0\n\
                   %r = call %tz.string @tz.string.new(ptr %data, i64 %length)\n\
                   ret %tz.string %r",
                strings::INLINE,
            );
        }
        Type::String => body.push_str(
            "  %s = load %tz.string, ptr %x\n\
               %data = extractvalue %tz.string %s, 0\n\
               %length = extractvalue %tz.string %s, 1\n\
               %r = call %tz.string @tz.string.new(ptr %data, i64 %length)\n\
               ret %tz.string %r\n",
        ),
        Type::Utf8String => {
            let value = "%x";
            let _ = writeln!(
                body,
                "  %data = extractvalue %tz.utf8string {value}, 0\n\
                   %length = extractvalue %tz.utf8string {value}, 1\n\
                   %r = call %tz.string @tz.string.from_valid_utf8(ptr %data, i64 %length)"
            );
            if !borrowed {
                body.push_str("  call void @tz.free(ptr %data)\n");
            }
            body.push_str("  ret %tz.string %r\n");
        }
        Type::Bool => {
            let _ = writeln!(
                globals,
                "{symbol}.true = private unnamed_addr constant [4 x i16] [i16 116, i16 114, i16 117, i16 101]\n\
                 {symbol}.false = private unnamed_addr constant [5 x i16] [i16 102, i16 97, i16 108, i16 115, i16 101]"
            );
            let value = if borrowed {
                body.push_str("  %value = load i1, ptr %x\n");
                "%value"
            } else {
                "%x"
            };
            let _ = writeln!(
                body,
                "  %data = select i1 {value}, ptr {symbol}.true, ptr {symbol}.false\n\
                   %length = select i1 {value}, i64 4, i64 5\n\
                   %r = call %tz.string @tz.string.new(ptr %data, i64 %length)\n\
                   ret %tz.string %r"
            );
        }
        Type::Unit => {
            let _ = writeln!(
                globals,
                "{symbol}.unit = private unnamed_addr constant [2 x i16] [i16 40, i16 41]"
            );
            let _ = writeln!(
                body,
                "  %r = call %tz.string @tz.string.new(ptr {symbol}.unit, i64 2)\n\
                   ret %tz.string %r"
            );
        }
        Type::Integer(bits, signed) => {
            let value = if borrowed {
                let _ = writeln!(body, "  %value = load {value_type}, ptr %x");
                "%value"
            } else {
                "%x"
            };
            body.push_str(&integer_text(value, *bits, *signed));
            body.push_str(
                "  %r = call %tz.string @tz.string.from_ascii(ptr %text, i64 %length)\n  ret %tz.string %r\n",
            );
        }
        Type::Decimal(bits @ (32 | 64)) => {
            let value = if borrowed {
                let _ = writeln!(body, "  %value = load {value_type}, ptr %x");
                "%value"
            } else {
                "%x"
            };
            let _ = writeln!(
                body,
                "  %buffer = alloca [128 x i8], align 16\n\
                   %count = call i32 @tsuzuri_bid{bits}_format(ptr %buffer, {value_type} {value})\n\
                   %length = zext i32 %count to i64\n\
                   %r = call %tz.string @tz.string.from_ascii(ptr %buffer, i64 %length)\n\
                   ret %tz.string %r"
            );
        }
        Type::FixedPoint(bits, scale_ty) => {
            let Type::Length(scale) = **scale_ty else {
                unreachable!("specialization substitutes fixed-point scale");
            };
            let value = if borrowed {
                let _ = writeln!(body, "  %value = load {value_type}, ptr %x");
                "%value"
            } else {
                "%x"
            };
            let (split, lo, hi) = if *bits == 64 {
                (String::new(), value, "0")
            } else {
                (
                    format!(
                        "  %lo = trunc i128 {value} to i64\n  %sh = lshr i128 {value}, 64\n  %hi = trunc i128 %sh to i64\n"
                    ),
                    "%lo",
                    "%hi",
                )
            };
            let _ = writeln!(
                body,
                "  %buffer = alloca [64 x i8], align 16\n\
                 {split}\
                   %count = call i32 @tsuzuri_fix_format(ptr %buffer, i64 {lo}, i64 {hi}, i32 {bits}, i32 {scale})\n\
                   %length = zext i32 %count to i64\n\
                   %r = call %tz.string @tz.string.from_ascii(ptr %buffer, i64 %length)\n\
                   ret %tz.string %r"
            );
        }
        Type::Rational(bits) => {
            let value = if borrowed {
                let _ = writeln!(body, "  %value = load {value_type}, ptr %x");
                "%value"
            } else {
                "%x"
            };
            let split = if *bits == 64 {
                format!(
                    "  %na = extractvalue {value_type} {value}, 0\n  %da = extractvalue {value_type} {value}, 1\n"
                )
            } else {
                format!(
                    "  %na128 = extractvalue {value_type} {value}, 0\n\
                       %da128 = extractvalue {value_type} {value}, 1\n\
                       %na = trunc i128 %na128 to i64\n\
                       %nash = lshr i128 %na128, 64\n\
                       %nahi = trunc i128 %nash to i64\n\
                       %da = trunc i128 %da128 to i64\n\
                       %dash = lshr i128 %da128, 64\n\
                       %dahi = trunc i128 %dash to i64\n"
                )
            };
            let (nahi, dahi) = if *bits == 64 {
                ("0", "0")
            } else {
                ("%nahi", "%dahi")
            };
            let _ = writeln!(
                body,
                "  %buffer = alloca [96 x i8], align 16\n\
                 {split}\
                   %count = call i32 @tsuzuri_rat_format(ptr %buffer, i64 %na, i64 {nahi}, i64 %da, i64 {dahi}, i32 {bits})\n\
                   %length = zext i32 %count to i64\n\
                   %r = call %tz.string @tz.string.from_ascii(ptr %buffer, i64 %length)\n\
                   ret %tz.string %r"
            );
        }
        _ => {
            let pointer = if borrowed {
                "%x"
            } else {
                let _ = writeln!(
                    body,
                    "  %slot = alloca {value_type}, align 16\n  store {value_type} %x, ptr %slot"
                );
                "%slot"
            };
            let _ = writeln!(
                body,
                "  %buffer = alloca [128 x i8], align 16\n\
                   %count = call i32 @tsuzuri_soft_format(ptr %buffer, ptr {pointer}, i32 {})\n\
                   %length = zext i32 %count to i64\n\
                   %r = call %tz.string @tz.string.from_ascii(ptr %buffer, i64 %length)\n\
                   ret %tz.string %r",
                numeric_kind(ty),
            );
        }
    }
    format!(
        "{globals}define internal %tz.string {symbol}({parameter} %x) nounwind {{\nentry:\n{body}}}\n\n"
    )
}

pub(in crate::llvm) fn emit_parse(
    instance: &BuiltinInstance,
    ty: &Type,
    module: &CheckedModule,
    sso: bool,
) -> String {
    let symbol = builtin_symbol(instance, module);
    let payload = &instance.types[0];
    let value_type = llvm_type(payload, module);
    let result = ty.after_arguments(1);
    let result_type = llvm_type(&result, module);
    let Type::Union(id, ref args) = result else {
        unreachable!("Parse returns the checked standard Maybe union")
    };
    let cases = &module.unions[id].cases;
    let some = cases.iter().position(|(name, _)| name == "Some").unwrap();
    let none = cases.iter().position(|(name, _)| name == "None").unwrap();
    let tag = tag_type(&result, module);
    let mut globals = String::new();
    let mut body = String::from("  %text = load %tz.string, ptr %x\n");
    let extract_text = if sso {
        format!(
            "  %raw_data = extractvalue %tz.string %text, 0\n\
               %length = extractvalue %tz.string %text, 1\n\
               %inl_bit = and i64 %length, {}\n\
               %is_inl = icmp ne i64 %inl_bit, 0\n\
               %data = select i1 %is_inl, ptr %x, ptr %raw_data\n",
            strings::INLINE,
        )
    } else {
        String::from(
            "  %data = extractvalue %tz.string %text, 0\n\
               %length = extractvalue %tz.string %text, 1\n",
        )
    };
    let compact_count = || -> (String, &'static str) {
        if sso {
            (
                format!(
                    "  %heap_count = and i64 %length, {}\n\
                       %top_byte = lshr i64 %length, 56\n\
                       %inl_count = and i64 %top_byte, 15\n\
                       %count = select i1 %is_inl, i64 %inl_count, i64 %heap_count\n",
                    strings::MASK,
                ),
                "%count",
            )
        } else {
            (
                format!("  %count = and i64 %length, {}\n", strings::MASK),
                "%count",
            )
        }
    };
    if matches!(payload, Type::Char | Type::Utf8Char) {
        let _ = writeln!(
            body,
            "  %parsed = call i32 @tz.character.parse(ptr %x, i1 {})\n  %ok = icmp sge i32 %parsed, 0\n  br i1 %ok, label %some, label %none\nsome:",
            *payload == Type::Utf8Char
        );
        body.push_str(if *payload == Type::Char {
            "  %value = trunc i32 %parsed to i16\n"
        } else {
            "  %value = add i32 %parsed, 0\n"
        });
    } else if *payload == Type::Bool {
        let _ = writeln!(
            globals,
            "{symbol}.true = private unnamed_addr constant [4 x i16] [i16 116, i16 114, i16 117, i16 101]\n\
             {symbol}.false = private unnamed_addr constant [5 x i16] [i16 102, i16 97, i16 108, i16 115, i16 101]"
        );
        let _ = writeln!(
            body,
            "  %value = call i1 @tz.string.equal(%tz.string %text, %tz.string {{ ptr {symbol}.true, i64 4 }})\n\
               %false = call i1 @tz.string.equal(%tz.string %text, %tz.string {{ ptr {symbol}.false, i64 5 }})\n\
               %ok = or i1 %value, %false\n\
               br i1 %ok, label %some, label %none\nsome:"
        );
    } else if let Type::Integer(bits, signed) = payload {
        // The integer parser reads the UTF-16 units itself and stores its result whole: an i128 for a
        // 128-bit integer, else an i64 whose low bits are the value.
        let (slot_type, call, load) = if *bits == 128 {
            (
                "i128",
                format!(
                    "call i1 @tz.integer.parse128(ptr %data, i64 %length, i1 {signed}, ptr %slot)"
                ),
                "  %value = load i128, ptr %slot".to_string(),
            )
        } else {
            let truncate = if *bits == 64 {
                "  %value = load i64, ptr %slot".to_string()
            } else {
                format!("  %wide = load i64, ptr %slot\n  %value = trunc i64 %wide to {value_type}")
            };
            (
                "i64",
                format!(
                    "call i1 @tz.integer.parse(ptr %data, i64 %length, i32 {bits}, i1 {signed}, ptr %slot)"
                ),
                truncate,
            )
        };
        let _ = writeln!(
            body,
            "{extract_text}\
               %slot = alloca {slot_type}, align 16\n\
               %ok = {call}\n\
               br i1 %ok, label %some, label %none\nsome:\n{load}"
        );
    } else if let Type::Decimal(bits @ (32 | 64)) = payload {
        let (count, count_operand) = compact_count();
        let _ = writeln!(
            body,
            "{extract_text}\
               %slot = alloca {value_type}, align 16\n\
               %buffer = alloca [{PARSE_ASCII_BUFFER} x i8], align 16\n\
               %ascii = call i1 @tz.string.to_ascii(ptr %buffer, ptr %data, i64 %length)\n\
               br i1 %ascii, label %parse, label %none\nparse:\n\
               {count}\
               %parsed = call i32 @tsuzuri_bid{bits}_parse(ptr %slot, ptr %buffer, i64 {count_operand})\n\
               %ok = icmp ne i32 %parsed, 0\n\
               br i1 %ok, label %some, label %none\nsome:\n\
               %value = load {value_type}, ptr %slot"
        );
    } else if let Type::FixedPoint(bits, scale_ty) = payload {
        let Type::Length(scale) = **scale_ty else {
            unreachable!("specialization substitutes fixed-point scale");
        };
        let (count, count_operand) = compact_count();
        let load = if *bits == 64 {
            "  %value = load i64, ptr %lo_slot".to_owned()
        } else {
            "  %lo64 = load i64, ptr %lo_slot\n\
               %hi64 = load i64, ptr %hi_slot\n\
               %lo = zext i64 %lo64 to i128\n\
               %hi_ext = zext i64 %hi64 to i128\n\
               %hi = shl i128 %hi_ext, 64\n\
               %value = or i128 %hi, %lo"
                .to_owned()
        };
        let _ = writeln!(
            body,
            "{extract_text}\
               %lo_slot = alloca i64, align 8\n\
               %hi_slot = alloca i64, align 8\n\
               %buffer = alloca [{PARSE_ASCII_BUFFER} x i8], align 16\n\
               %ascii = call i1 @tz.string.to_ascii(ptr %buffer, ptr %data, i64 %length)\n\
               br i1 %ascii, label %parse, label %none\nparse:\n\
               {count}\
               %parsed = call i32 @tsuzuri_fix_parse(ptr %lo_slot, ptr %hi_slot, ptr %buffer, i64 {count_operand}, i32 {bits}, i32 {scale})\n\
               %ok = icmp ne i32 %parsed, 0\n\
               br i1 %ok, label %some, label %none\nsome:\n\
             {load}"
        );
    } else if let Type::Rational(bits) = payload {
        let (count, count_operand) = compact_count();
        let load = if *bits == 64 {
            "  %rn = load i64, ptr %nlo_slot\n\
               %rd = load i64, ptr %dlo_slot\n\
               %p0 = insertvalue { i64, i64 } undef, i64 %rn, 0\n\
               %value = insertvalue { i64, i64 } %p0, i64 %rd, 1"
                .to_owned()
        } else {
            "  %nlo64 = load i64, ptr %nlo_slot\n\
               %nhi64 = load i64, ptr %nhi_slot\n\
               %nlo = zext i64 %nlo64 to i128\n\
               %nhie = zext i64 %nhi64 to i128\n\
               %nhi = shl i128 %nhie, 64\n\
               %rn = or i128 %nhi, %nlo\n\
               %dlo64 = load i64, ptr %dlo_slot\n\
               %dhi64 = load i64, ptr %dhi_slot\n\
               %dlo = zext i64 %dlo64 to i128\n\
               %dhie = zext i64 %dhi64 to i128\n\
               %dhi = shl i128 %dhie, 64\n\
               %rd = or i128 %dhi, %dlo\n\
               %p0 = insertvalue { i128, i128 } undef, i128 %rn, 0\n\
               %value = insertvalue { i128, i128 } %p0, i128 %rd, 1"
                .to_owned()
        };
        let _ = writeln!(
            body,
            "{extract_text}\
               %nlo_slot = alloca i64, align 8\n\
               %nhi_slot = alloca i64, align 8\n\
               %dlo_slot = alloca i64, align 8\n\
               %dhi_slot = alloca i64, align 8\n\
               %buffer = alloca [{PARSE_ASCII_BUFFER} x i8], align 16\n\
               %ascii = call i1 @tz.string.to_ascii(ptr %buffer, ptr %data, i64 %length)\n\
               br i1 %ascii, label %parse, label %none\nparse:\n\
               {count}\
               %parsed = call i32 @tsuzuri_rat_parse(ptr %nlo_slot, ptr %nhi_slot, ptr %dlo_slot, ptr %dhi_slot, ptr %buffer, i64 {count_operand}, i32 {bits})\n\
               %ok = icmp ne i32 %parsed, 0\n\
               br i1 %ok, label %some, label %none\nsome:\n\
             {load}"
        );
    } else {
        let (count, count_operand) = compact_count();
        let _ = writeln!(
            body,
            "{extract_text}\
               %slot = alloca {value_type}, align 16\n\
               %buffer = alloca [{PARSE_ASCII_BUFFER} x i8], align 16\n\
               %ascii = call i1 @tz.string.to_ascii(ptr %buffer, ptr %data, i64 %length)\n\
               br i1 %ascii, label %parse, label %none\nparse:\n\
               {count}\
               %parsed = call i32 @tsuzuri_soft_parse(ptr %slot, ptr %buffer, i64 {count_operand}, i32 {})\n\
               %ok = icmp ne i32 %parsed, 0\n\
               br i1 %ok, label %some, label %none\nsome:\n\
               %value = load {value_type}, ptr %slot",
            numeric_kind(payload),
        );
    }
    match layout::union_layout(id, args, module) {
        layout::UnionLayout::Niche { niche, .. } if niche.is_bare_bool() => {
            let empty_const = niche.scalar_nullary_const(0);
            let _ = writeln!(
                body,
                "  %result = zext i1 %value to i8\n\
                   ret i8 %result\nnone:\n\
                   ret i8 {empty_const}"
            );
        }
        _ => {
            let _ = writeln!(
                body,
                "  %tag = insertvalue {result_type} zeroinitializer, {tag} {some}, 0\n\
                   %result = insertvalue {result_type} %tag, {value_type} %value, 1\n\
                   ret {result_type} %result\nnone:\n\
                   %empty = insertvalue {result_type} zeroinitializer, {tag} {none}, 0\n\
                   ret {result_type} %empty"
            );
        }
    }
    format!(
        "{globals}define internal {result_type} {symbol}(ptr %x) nounwind {{\nentry:\n{body}}}\n\n"
    )
}
