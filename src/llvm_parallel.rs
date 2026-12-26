use super::*;

const PARALLEL_INLINE_CUTOFF: u64 = 512;

fn parallel_type_holds_function(ty: &Type, types: &crate::check::TypeContext<'_>) -> bool {
    types.reaches(ty, |part| {
        matches!(part, Type::Function(..) | Type::Dyn(_) | Type::Once(_))
    })
}

fn parallel_capture_impure(ty: &Type, types: &crate::check::TypeContext<'_>) -> bool {
    parallel_type_holds_function(ty, types)
        || ty.holds_cell(types)
        || types.reaches(ty, |part| {
            matches!(part, Type::Shared(..) | Type::Handle(..)) || part.has_user_drop(types)
        })
}

fn adapted_parallel_callback<'a>(
    module: &CheckedModule,
    callback: &'a TypedExpr,
) -> Option<&'a TypedExpr> {
    let TypedExprKind::Block { bindings, result } = &callback.kind else {
        return None;
    };
    let [(local, value)] = bindings.as_slice() else {
        return None;
    };
    let TypedExprKind::Closure(id, captures) = &result.kind else {
        return None;
    };
    let [capture] = captures.as_slice() else {
        return None;
    };
    if local.provenance != crate::syntax::Provenance::Generated
        || !local.name.starts_with("$convention.")
        || !matches!(capture.kind, TypedExprKind::Local(captured) if captured == local.id)
    {
        return None;
    }
    let adapter = &module.functions[*id];
    let (captured, parameters) = adapter.parameters.split_first()?;
    let TypedExprKind::Call(called, arguments) = &adapter.body.kind else {
        return None;
    };
    let forwarded = arguments.iter().all(|argument| {
        let mut argument = argument;
        while let TypedExprKind::Borrow(inner, _)
        | TypedExprKind::BorrowOperand(inner)
        | TypedExprKind::Dereference(inner)
        | TypedExprKind::Cast(inner) = &argument.kind
        {
            argument = inner;
        }
        matches!(argument.kind, TypedExprKind::Local(local)
            if parameters.iter().any(|parameter| parameter.id == local))
    });
    (adapter.capture_count == 1
        && forwarded
        && matches!(called.kind, TypedExprKind::Local(local) if local == captured.id))
    .then_some(value)
}

fn unwrapped_parallel_callback<'a>(
    module: &CheckedModule,
    mut callback: &'a TypedExpr,
) -> &'a TypedExpr {
    loop {
        let next = callback.peel_callable_cast();
        if let TypedExprKind::Borrow(inner, _) | TypedExprKind::BorrowOperand(inner) = &next.kind {
            callback = inner;
        } else if let Some(inner) = adapted_parallel_callback(module, next) {
            callback = inner;
        } else {
            return next;
        }
    }
}

struct Kernel<'a> {
    operation: Builtin,
    input: &'a Type,
    element: &'a Type,
    callback: &'a Type,
    direct: Option<&'a BorrowedCall>,
}

struct Data<'a> {
    length: &'a str,
    chunks: &'a str,
    input: &'a str,
    output: &'a str,
    identity: &'a str,
    callback: &'a str,
}

impl FunctionEmitter<'_, '_> {
    fn parallel_materialized_call(
        &mut self,
        target: ClosureTarget,
        callback: &str,
    ) -> Option<BorrowedCall> {
        if !self.specializations.can_borrow(target, self.module) {
            return None;
        }
        let function = &self.module.functions[target.function];
        let symbol = if target.bound == 0 {
            format!("@tz.fn.{}", self.globals.function_name(target.function))
        } else {
            self.specializations.request_symbol(
                self.globals,
                Specialization {
                    function: target.function,
                    callbacks: Vec::new(),
                    borrowed: target.bound,
                    owned_captures: Vec::new(),
                },
            )?
        };
        let environment = self.value(format!("extractvalue %tz.closure {callback}, 1"));
        let captures = (0..target.bound)
            .map(|index| self.closure_capture_value(function, target.bound, index, &environment))
            .collect();
        Some(BorrowedCall {
            target,
            symbol,
            captures,
            lent: None,
            cleanup: Vec::new(),
        })
    }

    fn parallel_count(&mut self, length: &str) -> String {
        let chunks = self.value(format!("udiv i64 {length}, 4096"));
        let remainder = self.value(format!("urem i64 {length}, 4096"));
        let extra = self.value(format!("icmp ne i64 {remainder}, 0"));
        let extra = self.value(format!("zext i1 {extra} to i64"));
        let chunks = self.value(format!("add i64 {chunks}, {extra}"));
        let bounded = self.value(format!("icmp ugt i64 {chunks}, 1024"));
        self.value(format!("select i1 {bounded}, i64 1024, i64 {chunks}"))
    }

    fn parallel_bound(&mut self, index: &str, length: &str, chunks: &str) -> String {
        let base = self.value(format!("udiv i64 {length}, {chunks}"));
        let remainder = self.value(format!("urem i64 {length}, {chunks}"));
        let prefix = self.value(format!("mul i64 {base}, {index}"));
        let extra = self.value(format!("mul i64 {remainder}, {index}"));
        let extra = self.value(format!("udiv i64 {extra}, {chunks}"));
        self.value(format!("add i64 {prefix}, {extra}"))
    }

    fn parallel_apply(
        &mut self,
        callback: &str,
        callback_type: &Type,
        direct: Option<&BorrowedCall>,
        arguments: &[(Type, String)],
    ) -> String {
        if let Some(call) = direct {
            return self.emit_borrowed_call(
                call,
                &arguments
                    .iter()
                    .map(|(_, value)| value.clone())
                    .collect::<Vec<_>>(),
            );
        }
        let mut callback = self.clone_value(callback_type, callback);
        let mut ty = callback_type.clone();
        for (argument_type, value) in arguments {
            (callback, ty) = self.apply_value(&callback, &ty, Some((argument_type, value)), false);
        }
        callback
    }

    fn parallel_launch(&mut self, kernel: Kernel<'_>, data: Data<'_>) {
        let work = self.label();
        let done = self.label();
        let nonempty = self.value(format!("icmp ne i64 {}, 0", data.chunks));
        self.branch(&nonempty, &work, &done);
        self.begin(&work);
        let snapshots = if kernel.direct.is_none() {
            let (array, pointer) = self.allocate_array(kernel.callback, data.chunks);
            self.array_loop(data.chunks, |emitter, chunk| {
                let value = emitter.clone_value(kernel.callback, data.callback);
                let slot = emitter.value(format!(
                    "getelementptr inbounds %tz.closure, ptr {pointer}, i64 {chunk}"
                ));
                emitter.instruction(format!("store %tz.closure {value}, ptr {slot}"));
            });
            Some((array, pointer))
        } else {
            None
        };
        let identity_type = match kernel.operation {
            Builtin::ParallelReduce => self.ty(kernel.element),
            Builtin::ParallelForEachChunk | Builtin::ParallelForEachChunkWith => "i64".into(),
            _ => "i8".into(),
        };
        let mut fields = vec![
            ("i64".to_owned(), data.length.to_owned()),
            ("i64".into(), data.chunks.into()),
            (
                // The shared borrow of `Routine.scope` or `Parallel.init_with` is a `%tz.array`
                // when it borrows a slice.
                if kernel.operation.is_scope() || kernel.operation == Builtin::ParallelInitWith {
                    self.ty(kernel.input)
                } else {
                    "ptr".into()
                },
                data.input.into(),
            ),
            (
                if kernel.operation == Builtin::ParallelForEachChunkWith {
                    self.ty(kernel.input)
                } else {
                    "ptr".into()
                },
                data.output.into(),
            ),
            (identity_type, data.identity.into()),
            (
                "ptr".into(),
                snapshots
                    .as_ref()
                    .map_or("null", |(_, pointer)| pointer)
                    .to_owned(),
            ),
        ];
        if let Some(call) = kernel.direct {
            fields.extend(
                call.captures
                    .iter()
                    .zip(
                        &self.module.functions[call.target.function]
                            .signature
                            .parameters,
                    )
                    .map(|(value, ty)| (self.ty(ty), value.clone())),
            );
        }
        let context_type = format!(
            "{{ {} }}",
            fields
                .iter()
                .map(|(ty, _)| ty.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        let context = self.fresh();
        self.allocas
            .push(format!("{context} = alloca {context_type}, align 16"));
        for (index, (ty, value)) in fields.iter().enumerate() {
            let pointer = self.value(format!(
                "getelementptr inbounds {context_type}, ptr {context}, i32 0, i32 {index}"
            ));
            self.instruction(format!("store {ty} {value}, ptr {pointer}"));
        }
        let id = self.globals.parallel_kernels;
        self.globals.parallel_kernels += 1;
        let symbol = format!("@tz.parallel.chunk.{id}");
        let span = self.current_span;
        if let Some(marks) = &mut self.globals.traps {
            marks.sources.insert(symbol.clone(), (span, false));
        }
        let mut emitter = FunctionEmitter::new(
            self.module,
            self.function,
            self.function_id,
            self.builtins,
            self.intrinsics,
            self.globals,
            self.specializations,
        );
        emitter.current_span = span;
        let loaded: Vec<_> = fields
            .iter()
            .enumerate()
            .map(|(index, (ty, _))| {
                let pointer = emitter.value(format!(
                    "getelementptr inbounds {context_type}, ptr %context, i32 0, i32 {index}"
                ));
                emitter.value(format!("load {ty}, ptr {pointer}"))
            })
            .collect();
        let direct = kernel.direct.map(|call| BorrowedCall {
            target: call.target,
            symbol: call.symbol.clone(),
            captures: loaded[6..].to_vec(),
            lent: None,
            cleanup: Vec::new(),
        });
        let (callback, snapshot) = if direct.is_none() {
            let pointer = emitter.value(format!(
                "getelementptr inbounds %tz.closure, ptr {}, i64 %chunk",
                loaded[5]
            ));
            let callback = emitter.value(format!("load %tz.closure, ptr {pointer}"));
            (callback, Some(pointer))
        } else {
            (String::new(), None)
        };
        if matches!(
            kernel.operation,
            Builtin::ParallelForEachChunk | Builtin::ParallelForEachChunkWith
        ) {
            emitter.parallel_chunk_body(&kernel, &loaded, &callback, direct.as_ref());
        } else if kernel.operation.is_scope() {
            emitter.parallel_scope_child(&kernel, &loaded, &callback, direct.as_ref());
        } else {
            emitter.parallel_items(&kernel, &loaded, &callback, direct.as_ref());
        }
        if let Some(pointer) = snapshot {
            emitter.drop_value(kernel.callback, &callback);
            emitter.instruction(format!("store %tz.closure zeroinitializer, ptr {pointer}"));
        }
        emitter.instruction("ret void");
        let definition = emitter.auxiliary(&format!("void {symbol}(ptr %context, i64 %chunk)"));
        self.intrinsics.insert(definition);
        self.parallel_call(kernel.operation, &symbol, &context, data.chunks);
        if let Some((snapshots, _)) = snapshots {
            self.drop_value(&Type::Array(Box::new(kernel.callback.clone())), &snapshots);
        }
        self.jump(&done);
        self.begin(&done);
    }

    /// Runs `symbol(context, chunk)` for each chunk and returns when they have all run: natively on
    /// the tzroutine scheduler (TZ11; every native program since TZ12), whose `tsuzuri_tz_parallel`
    /// has the caller and helper tzroutines claim the chunks (inside a trap boundary the caller runs
    /// them all), and on WebAssembly on the target's `tsuzuri_task_parallel` (in order, or on the
    /// workers of `--wasm-feature threads`). A `Routine.scope` gives each child a tzroutine of its
    /// own, whose children may wait for each other, so a deadlock among them traps at the call.
    fn parallel_call(&mut self, operation: Builtin, symbol: &str, context: &str, chunks: &str) {
        if operation == Builtin::RoutineScope {
            self.intrinsics
                .insert("declare i32 @tsuzuri_tz_scope_run(ptr, ptr, i64)".into());
            let status = self.value(format!(
                "call i32 @tsuzuri_tz_scope_run(ptr {symbol}, ptr {context}, i64 {chunks})"
            ));
            self.channel_not_deadlocked(&status);
            return;
        }
        if self.globals.wasm {
            self.instruction(format!(
                "call void @tsuzuri_task_parallel(ptr {symbol}, ptr {context}, i64 {chunks})"
            ));
            return;
        }
        self.intrinsics
            .insert("declare i32 @tsuzuri_tz_parallel(ptr, ptr, i64)".into());
        self.instruction(format!(
            "call i32 @tsuzuri_tz_parallel(ptr {symbol}, ptr {context}, i64 {chunks})"
        ));
    }

    /// One job of `Parallel.for_each_chunk`: a contiguous range of chunks, run in order. Chunk `c` holds
    /// elements `[c * size, min(length, (c + 1) * size))`, lent to the callback as an exclusive slice
    /// with its first index (C08 Phase 2).
    fn parallel_chunk_body(
        &mut self,
        kernel: &Kernel<'_>,
        loaded: &[String],
        callback: &str,
        direct: Option<&BorrowedCall>,
    ) {
        let (length, jobs, data, shared, size) =
            (&loaded[0], &loaded[1], &loaded[2], &loaded[3], &loaded[4]);
        let chunks = self.chunk_count(length, size);
        let begin = self.parallel_bound("%chunk", &chunks, jobs);
        let next = self.value("add i64 %chunk, 1");
        let end = self.parallel_bound(&next, &chunks, jobs);
        let count = self.value(format!("sub i64 {end}, {begin}"));
        self.array_loop(&count, |emitter, offset| {
            let chunk = emitter.value(format!("add i64 {begin}, {offset}"));
            let first = emitter.value(format!("mul i64 {chunk}, {size}"));
            let end = emitter.value(format!("add i64 {first}, {size}"));
            let past = emitter.value(format!("icmp ugt i64 {end}, {length}"));
            let last = emitter.value(format!("select i1 {past}, i64 {length}, i64 {end}"));
            let count = emitter.value(format!("sub i64 {last}, {first}"));
            let pointer = emitter.element_pointer(kernel.element, data, &first);
            let view = emitter.value(format!(
                "insertvalue %tz.array zeroinitializer, ptr {pointer}, 0"
            ));
            let view = emitter.value(format!("insertvalue %tz.array {view}, i64 {count}, 1"));
            let view_type = Type::Reference(
                Box::new(Type::ArrayView(Box::new(kernel.element.clone()))),
                true,
            );
            if kernel.operation == Builtin::ParallelForEachChunkWith {
                emitter.parallel_apply(
                    callback,
                    kernel.callback,
                    direct,
                    &[
                        (kernel.input.clone(), shared.clone()),
                        (Type::I64, first),
                        (view_type, view),
                    ],
                );
            } else {
                emitter.parallel_apply(
                    callback,
                    kernel.callback,
                    direct,
                    &[(Type::I64, first), (view_type, view)],
                );
            }
        });
    }

    /// The `Routine.scope` child of group item `%chunk`: the callback gets the shared borrow and the
    /// item's index, and its result goes to the same index of the output (F10).
    fn parallel_scope_child(
        &mut self,
        kernel: &Kernel<'_>,
        loaded: &[String],
        callback: &str,
        direct: Option<&BorrowedCall>,
    ) {
        let (shared, output) = (&loaded[2], &loaded[3]);
        let value = self.parallel_apply(
            callback,
            kernel.callback,
            direct,
            &[
                (kernel.input.clone(), shared.clone()),
                (Type::I64, "%chunk".to_owned()),
            ],
        );
        let pointer = self.element_pointer(kernel.element, output, "%chunk");
        self.instruction(format!(
            "store {} {value}, ptr {pointer}",
            self.ty(kernel.element)
        ));
    }

    /// `ceil(length / size)`: the chunks of `Parallel.for_each_chunk`, for a positive `size`.
    fn chunk_count(&mut self, length: &str, size: &str) -> String {
        let whole = self.value(format!("udiv i64 {length}, {size}"));
        let remainder = self.value(format!("urem i64 {length}, {size}"));
        let partial = self.value(format!("icmp ne i64 {remainder}, 0"));
        let partial = self.value(format!("zext i1 {partial} to i64"));
        self.value(format!("add i64 {whole}, {partial}"))
    }

    fn parallel_callback_is_pure(
        &self,
        arguments: &[TypedExpr],
        callback_index: usize,
        arity: usize,
        result_type: &Type,
    ) -> bool {
        let types = self.module.types();
        if parallel_type_holds_function(result_type, &types)
            || arguments
                .iter()
                .enumerate()
                .filter(|&(index, _)| index != callback_index)
                .any(|(_, argument)| parallel_type_holds_function(&argument.ty, &types))
        {
            return false;
        }
        let callback = unwrapped_parallel_callback(self.module, &arguments[callback_index]);
        let check_user = |id: usize| {
            let function = &self.module.functions[id];
            !parallel_type_holds_function(&function.signature.result, &types)
                && matches!(
                    crate::check::pure_rules::reachable_effect(self.module, id),
                    Ok(None)
                )
        };
        match &callback.kind {
            TypedExprKind::Closure(id, captures) => {
                let function = &self.module.functions[*id];
                captures.len() + arity == function.parameters.len()
                    && !captures
                        .iter()
                        .any(|capture| parallel_capture_impure(&capture.ty, &types))
                    && check_user(*id)
            }
            TypedExprKind::Function(FunctionRef::User(id)) => {
                arity == self.module.functions[*id].parameters.len() && check_user(*id)
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                !crate::check::pure_rules::builtin_impure(instance.builtin)
                    && !crate::check::effects::builtin_facts(instance.builtin).dynamic
            }
            TypedExprKind::Local(local_id) => {
                if let Some(target) = self.known_closures.get(local_id) {
                    let function = &self.module.functions[target.function];
                    target.bound + arity == function.parameters.len()
                        && !function.parameters[..target.bound]
                            .iter()
                            .any(|parameter| parallel_capture_impure(&parameter.ty, &types))
                        && check_user(target.function)
                } else {
                    matches!(
                        &callback.ty,
                        Type::Function(parameters, result)
                            if parameters.pure
                                && parameters.len() == arity
                                && !parallel_type_holds_function(result, &types)
                    )
                }
            }
            _ => false,
        }
    }

    fn parallel_fold_loop(
        &mut self,
        length: &str,
        acc_ty: &str,
        initial: &str,
        body: impl FnOnce(&mut Self, &str, &str) -> String,
    ) -> String {
        let entry = self.block.clone();
        let condition = self.label();
        let element = self.label();
        let advance = self.label();
        let step = self.increment_block(&advance);
        let exit = self.label();
        let index = self.fresh();
        let next = self.fresh();
        let acc = self.fresh();
        self.jump(&condition);
        self.begin(&condition);
        self.instruction(format!(
            "{index} = phi i64 [ 0, %{entry} ], [ {next}, %{step} ]"
        ));
        let acc_phi_line = self.lines.len();
        self.instruction(format!(
            "{acc} = phi {acc_ty} [ {initial}, %{entry} ], [ __TZ_FOLD_NEXT__, %{step} ]"
        ));
        let more = self.value(format!("icmp ult i64 {index}, {length}"));
        self.branch(&more, &element, &exit);
        self.begin(&element);
        let next_acc = body(self, &index, &acc);
        self.jump(&advance);
        self.begin(&advance);
        self.audit_increment(&step, 64, &index, "1", Flags::UNSIGNED);
        let words = self.flag_text(Flags::UNSIGNED);
        self.instruction(format!("{next} = add {words}i64 {index}, 1"));
        self.jump(&condition);
        debug_assert!(self.lines[acc_phi_line].contains("__TZ_FOLD_NEXT__"));
        self.lines[acc_phi_line] =
            self.lines[acc_phi_line].replacen("__TZ_FOLD_NEXT__", &next_acc, 1);
        self.begin(&exit);
        acc
    }

    fn parallel_item_argument(
        &mut self,
        operation: Builtin,
        input_type: &Type,
        input: &str,
        index: &str,
    ) -> (Type, String) {
        if operation == Builtin::ParallelInit {
            return (Type::I64, index.to_owned());
        }
        let pointer = self.value(format!(
            "getelementptr inbounds {}, ptr {input}, i64 {index}",
            self.ty(input_type)
        ));
        if operation == Builtin::ParallelMapRef {
            let value = self.borrowed_element(input_type, &pointer);
            (Type::Reference(Box::new(input_type.clone()), false), value)
        } else {
            let value = self.value(format!("load {}, ptr {pointer}", self.ty(input_type)));
            (input_type.clone(), self.clone_value(input_type, &value))
        }
    }

    /// The element loop of one chunk of `Parallel.init`, `map`, `map_ref`, and `reduce`.
    fn parallel_items(
        &mut self,
        kernel: &Kernel<'_>,
        loaded: &[String],
        callback: &str,
        direct: Option<&BorrowedCall>,
    ) {
        let first = self.parallel_bound("%chunk", &loaded[0], &loaded[1]);
        let next = self.value("add i64 %chunk, 1");
        let last = self.parallel_bound(&next, &loaded[0], &loaded[1]);
        let count = self.value(format!("sub i64 {last}, {first}"));
        if kernel.operation == Builtin::ParallelReduce {
            let ssa_acc = !kernel.element.needs_drop(&self.module.types())
                && Self::direct_ssa_leaves(kernel.element, self.module).is_some();
            let partial = if ssa_acc {
                let elem_ty = self.ty(kernel.element);
                self.parallel_fold_loop(&count, &elem_ty, &loaded[4], |emitter, offset, acc| {
                    let index = emitter.value(format!("add i64 {first}, {offset}"));
                    let argument = emitter.parallel_item_argument(
                        kernel.operation,
                        kernel.input,
                        &loaded[2],
                        &index,
                    );
                    emitter.parallel_apply(
                        callback,
                        kernel.callback,
                        direct,
                        &[(kernel.element.clone(), acc.to_owned()), argument],
                    )
                })
            } else {
                let initial = self.clone_value(kernel.element, &loaded[4]);
                let accumulator = self.spill(kernel.element, &initial);
                self.array_loop(&count, |emitter, offset| {
                    let index = emitter.value(format!("add i64 {first}, {offset}"));
                    let before = emitter.value(format!(
                        "load {}, ptr {accumulator}",
                        emitter.ty(kernel.element)
                    ));
                    let argument = emitter.parallel_item_argument(
                        kernel.operation,
                        kernel.input,
                        &loaded[2],
                        &index,
                    );
                    let value = emitter.parallel_apply(
                        callback,
                        kernel.callback,
                        direct,
                        &[(kernel.element.clone(), before), argument],
                    );
                    emitter.instruction(format!(
                        "store {} {value}, ptr {accumulator}",
                        emitter.ty(kernel.element)
                    ));
                });
                self.value(format!(
                    "load {}, ptr {accumulator}",
                    self.ty(kernel.element)
                ))
            };
            let pointer = self.value(format!(
                "getelementptr inbounds {}, ptr {}, i64 %chunk",
                self.ty(kernel.element),
                loaded[3]
            ));
            self.instruction(format!(
                "store {} {partial}, ptr {pointer}",
                self.ty(kernel.element)
            ));
            return;
        }
        self.array_loop(&count, |emitter, offset| {
            let index = emitter.value(format!("add i64 {first}, {offset}"));
            let arguments = if kernel.operation == Builtin::ParallelInitWith {
                vec![
                    (kernel.input.clone(), loaded[2].clone()),
                    (Type::I64, index.clone()),
                ]
            } else {
                vec![emitter.parallel_item_argument(
                    kernel.operation,
                    kernel.input,
                    &loaded[2],
                    &index,
                )]
            };
            let value = emitter.parallel_apply(callback, kernel.callback, direct, &arguments);
            let pointer = emitter.value(format!(
                "getelementptr inbounds {}, ptr {}, i64 {index}",
                emitter.ty(kernel.element),
                loaded[3]
            ));
            emitter.instruction(format!(
                "store {} {value}, ptr {pointer}",
                emitter.ty(kernel.element)
            ));
        });
    }

    pub(super) fn parallel_expression(
        &mut self,
        operation: Builtin,
        arguments: &[TypedExpr],
        result_type: &Type,
    ) -> String {
        if matches!(
            operation,
            Builtin::ParallelForEachChunk | Builtin::ParallelForEachChunkWith
        ) {
            return self.parallel_chunks(operation, arguments);
        }
        if operation == Builtin::ParallelInitWith {
            return self.parallel_init_with(arguments, result_type);
        }
        if operation == Builtin::ParallelInitWithWorker {
            return self.parallel_init_with_worker(arguments, result_type);
        }
        if operation.is_scope() {
            return self.parallel_scope(operation, arguments, result_type);
        }
        let reduce = operation == Builtin::ParallelReduce;
        let initialize = operation == Builtin::ParallelInit;
        let arity = if reduce { 2 } else { 1 };
        let callback_index = usize::from(reduce || initialize);
        let callback_type = &arguments[callback_index].ty;
        let inline_cutoff = !self.globals.wasm
            && self.parallel_callback_is_pure(arguments, callback_index, arity, result_type);
        let mut direct = None;
        let mut materialized = None;
        let mut values = Vec::new();
        // A borrowed temporary input (`Parallel.map f (Array.map g xs)`) lives in a slot until the
        // chunks finish, as the shared value of `Routine.scope` does.
        let mut operands = Vec::new();
        for (index, argument) in arguments.iter().enumerate() {
            if let TypedExprKind::BorrowOperand(operand) = &argument.kind {
                values.push(self.operand_borrow(argument, operand, &mut operands));
            } else if index == callback_index {
                let target =
                    call_specialization::target(argument, &self.known_closures, self.module)
                        .filter(|target| {
                            target.bound + arity
                                == self.module.functions[target.function].parameters.len()
                        });
                if initialize || target.is_some_and(|target| target.bound == 0) {
                    direct = self.prepare_known_call(argument, arity);
                } else {
                    materialized = target;
                }
                values.push(if direct.is_some() {
                    String::new()
                } else {
                    self.expression(argument)
                });
            } else {
                values.push(self.expression(argument));
            }
        }
        if let Some(target) = materialized {
            direct = self.parallel_materialized_call(target, &values[callback_index]);
        }
        for value in &values {
            self.forget_temporary(value);
        }
        let callback = &values[callback_index];
        let (length, input, input_type) = if initialize {
            (values[0].clone(), "null".into(), Type::I64)
        } else {
            let value = values.last().unwrap();
            let length = self.value(format!("extractvalue %tz.array {value}, 1"));
            let input = self.value(format!("extractvalue %tz.array {value}, 0"));
            let Type::Reference(array, _) = &arguments.last().unwrap().ty else {
                unreachable!()
            };
            let Type::Array(element) = array.as_ref() else {
                unreachable!()
            };
            (length, input, element.as_ref().clone())
        };
        let element = if reduce {
            result_type.clone()
        } else {
            let Type::Array(element) = result_type else {
                unreachable!()
            };
            element.as_ref().clone()
        };
        self.allocation_size(&self.ty(&element), &length);
        let result = if reduce {
            let needs_drop = element.needs_drop(&self.module.types());
            let ssa_acc = !needs_drop && Self::direct_ssa_leaves(&element, self.module).is_some();
            if ssa_acc {
                let elem_ty = self.ty(&element);
                if inline_cutoff {
                    let empty = self.value(format!("icmp eq i64 {length}, 0"));
                    let entry_end = self.block.clone();
                    let nonempty = self.label();
                    let inline = self.label();
                    let work = self.label();
                    let done = self.label();
                    self.branch(&empty, &done, &nonempty);
                    self.begin(&nonempty);
                    let small =
                        self.value(format!("icmp ule i64 {length}, {PARALLEL_INLINE_CUTOFF}"));
                    self.branch(&small, &inline, &work);
                    self.begin(&inline);
                    let partial = self.parallel_fold_loop(
                        &length,
                        &elem_ty,
                        &values[0],
                        |emitter, index, acc| {
                            let argument = emitter.parallel_item_argument(
                                operation,
                                &input_type,
                                &input,
                                index,
                            );
                            emitter.parallel_apply(
                                callback,
                                callback_type,
                                direct.as_ref(),
                                &[(element.clone(), acc.to_owned()), argument],
                            )
                        },
                    );
                    let inline_res = self.parallel_apply(
                        callback,
                        callback_type,
                        direct.as_ref(),
                        &[
                            (element.clone(), values[0].clone()),
                            (element.clone(), partial),
                        ],
                    );
                    let inline_end = self.block.clone();
                    self.jump(&done);
                    self.begin(&work);
                    let chunks = self.parallel_count(&length);
                    let (partials, output) = self.allocate_array(&element, &chunks);
                    self.parallel_launch(
                        Kernel {
                            operation,
                            input: &input_type,
                            element: &element,
                            callback: callback_type,
                            direct: direct.as_ref(),
                        },
                        Data {
                            length: &length,
                            chunks: &chunks,
                            input: &input,
                            output: &output,
                            identity: &values[0],
                            callback,
                        },
                    );
                    let work_res = self.parallel_fold_loop(
                        &chunks,
                        &elem_ty,
                        &values[0],
                        |emitter, chunk, acc| {
                            let pointer = emitter.value(format!(
                                "getelementptr inbounds {elem_ty}, ptr {output}, i64 {chunk}"
                            ));
                            let partial = emitter.value(format!("load {elem_ty}, ptr {pointer}"));
                            emitter.parallel_apply(
                                callback,
                                callback_type,
                                direct.as_ref(),
                                &[
                                    (element.clone(), acc.to_owned()),
                                    (element.clone(), partial),
                                ],
                            )
                        },
                    );
                    self.drop_value(&Type::Array(Box::new(element.clone())), &partials);
                    let work_end = self.block.clone();
                    self.jump(&done);
                    self.begin(&done);
                    self.value(format!(
                        "phi {elem_ty} [ {}, %{entry_end} ], [ {inline_res}, %{inline_end} ], [ {work_res}, %{work_end} ]",
                        values[0]
                    ))
                } else {
                    let chunks = self.parallel_count(&length);
                    let empty = self.value(format!("icmp eq i64 {chunks}, 0"));
                    let entry_end = self.block.clone();
                    let work = self.label();
                    let done = self.label();
                    self.branch(&empty, &done, &work);
                    self.begin(&work);
                    let (partials, output) = self.allocate_array(&element, &chunks);
                    self.parallel_launch(
                        Kernel {
                            operation,
                            input: &input_type,
                            element: &element,
                            callback: callback_type,
                            direct: direct.as_ref(),
                        },
                        Data {
                            length: &length,
                            chunks: &chunks,
                            input: &input,
                            output: &output,
                            identity: &values[0],
                            callback,
                        },
                    );
                    let work_res = self.parallel_fold_loop(
                        &chunks,
                        &elem_ty,
                        &values[0],
                        |emitter, chunk, acc| {
                            let pointer = emitter.value(format!(
                                "getelementptr inbounds {elem_ty}, ptr {output}, i64 {chunk}"
                            ));
                            let partial = emitter.value(format!("load {elem_ty}, ptr {pointer}"));
                            emitter.parallel_apply(
                                callback,
                                callback_type,
                                direct.as_ref(),
                                &[
                                    (element.clone(), acc.to_owned()),
                                    (element.clone(), partial),
                                ],
                            )
                        },
                    );
                    self.drop_value(&Type::Array(Box::new(element.clone())), &partials);
                    let work_end = self.block.clone();
                    self.jump(&done);
                    self.begin(&done);
                    self.value(format!(
                        "phi {elem_ty} [ {}, %{entry_end} ], [ {work_res}, %{work_end} ]",
                        values[0]
                    ))
                }
            } else {
                let result = self.slot(&element);
                let work = self.label();
                let done = self.label();
                if inline_cutoff {
                    let empty = self.value(format!("icmp eq i64 {length}, 0"));
                    let no_work = self.label();
                    let nonempty = self.label();
                    let inline = self.label();
                    self.branch(&empty, &no_work, &nonempty);
                    self.begin(&no_work);
                    self.instruction(format!(
                        "store {} {}, ptr {result}",
                        self.ty(&element),
                        values[0]
                    ));
                    self.jump(&done);
                    self.begin(&nonempty);
                    let small =
                        self.value(format!("icmp ule i64 {length}, {PARALLEL_INLINE_CUTOFF}"));
                    self.branch(&small, &inline, &work);
                    self.begin(&inline);
                    let seed = self.clone_value(&element, &values[0]);
                    self.instruction(format!("store {} {seed}, ptr {result}", self.ty(&element)));
                    self.array_loop(&length, |emitter, index| {
                        let before =
                            emitter.value(format!("load {}, ptr {result}", emitter.ty(&element)));
                        let argument =
                            emitter.parallel_item_argument(operation, &input_type, &input, index);
                        let value = emitter.parallel_apply(
                            callback,
                            callback_type,
                            direct.as_ref(),
                            &[(element.clone(), before), argument],
                        );
                        emitter.instruction(format!(
                            "store {} {value}, ptr {result}",
                            emitter.ty(&element)
                        ));
                    });
                    let partial = self.value(format!("load {}, ptr {result}", self.ty(&element)));
                    let combined = self.parallel_apply(
                        callback,
                        callback_type,
                        direct.as_ref(),
                        &[
                            (element.clone(), values[0].clone()),
                            (element.clone(), partial),
                        ],
                    );
                    self.instruction(format!(
                        "store {} {combined}, ptr {result}",
                        self.ty(&element)
                    ));
                    self.jump(&done);
                } else {
                    let chunks_check = self.parallel_count(&length);
                    let empty = self.value(format!("icmp eq i64 {chunks_check}, 0"));
                    let no_work = self.label();
                    self.branch(&empty, &no_work, &work);
                    self.begin(&no_work);
                    self.instruction(format!(
                        "store {} {}, ptr {result}",
                        self.ty(&element),
                        values[0]
                    ));
                    self.jump(&done);
                }
                self.begin(&work);
                let chunks = self.parallel_count(&length);
                let (partials, output) = self.allocate_array(&element, &chunks);
                self.parallel_launch(
                    Kernel {
                        operation,
                        input: &input_type,
                        element: &element,
                        callback: callback_type,
                        direct: direct.as_ref(),
                    },
                    Data {
                        length: &length,
                        chunks: &chunks,
                        input: &input,
                        output: &output,
                        identity: &values[0],
                        callback,
                    },
                );
                let initial = self.clone_value(&element, &values[0]);
                self.instruction(format!(
                    "store {} {initial}, ptr {result}",
                    self.ty(&element)
                ));
                self.array_loop(&chunks, |emitter, chunk| {
                    let pointer = emitter.value(format!(
                        "getelementptr inbounds {}, ptr {output}, i64 {chunk}",
                        emitter.ty(&element)
                    ));
                    let partial =
                        emitter.value(format!("load {}, ptr {pointer}", emitter.ty(&element)));
                    if needs_drop {
                        emitter.instruction(format!(
                            "store {} zeroinitializer, ptr {pointer}",
                            emitter.ty(&element)
                        ));
                    }
                    let before =
                        emitter.value(format!("load {}, ptr {result}", emitter.ty(&element)));
                    let value = emitter.parallel_apply(
                        callback,
                        callback_type,
                        direct.as_ref(),
                        &[(element.clone(), before), (element.clone(), partial)],
                    );
                    emitter.instruction(format!(
                        "store {} {value}, ptr {result}",
                        emitter.ty(&element)
                    ));
                });
                self.drop_value(&Type::Array(Box::new(element.clone())), &partials);
                self.drop_value(&element, &values[0]);
                self.jump(&done);
                self.begin(&done);
                self.value(format!("load {}, ptr {result}", self.ty(&element)))
            }
        } else {
            let (result, output) = self.allocate_array(&element, &length);
            if inline_cutoff {
                let inline = self.label();
                let parallel = self.label();
                let done = self.label();
                let small = self.value(format!("icmp ule i64 {length}, {PARALLEL_INLINE_CUTOFF}"));
                self.branch(&small, &inline, &parallel);
                self.begin(&inline);
                self.array_loop(&length, |emitter, index| {
                    let argument =
                        emitter.parallel_item_argument(operation, &input_type, &input, index);
                    let value = emitter.parallel_apply(
                        callback,
                        callback_type,
                        direct.as_ref(),
                        &[argument],
                    );
                    let pointer = emitter.value(format!(
                        "getelementptr inbounds {}, ptr {output}, i64 {index}",
                        emitter.ty(&element)
                    ));
                    emitter.instruction(format!(
                        "store {} {value}, ptr {pointer}",
                        emitter.ty(&element)
                    ));
                });
                self.jump(&done);
                self.begin(&parallel);
                let chunks = self.parallel_count(&length);
                self.parallel_launch(
                    Kernel {
                        operation,
                        input: &input_type,
                        element: &element,
                        callback: callback_type,
                        direct: direct.as_ref(),
                    },
                    Data {
                        length: &length,
                        chunks: &chunks,
                        input: &input,
                        output: &output,
                        identity: "0",
                        callback,
                    },
                );
                self.jump(&done);
                self.begin(&done);
            } else {
                let chunks = self.parallel_count(&length);
                self.parallel_launch(
                    Kernel {
                        operation,
                        input: &input_type,
                        element: &element,
                        callback: callback_type,
                        direct: direct.as_ref(),
                    },
                    Data {
                        length: &length,
                        chunks: &chunks,
                        input: &input,
                        output: &output,
                        identity: "0",
                        callback,
                    },
                );
            }
            result
        };
        if let Some(call) = &direct {
            self.finish_borrowed_call(call);
        }
        if !callback.is_empty() {
            self.drop_value(callback_type, callback);
        }
        self.release_operands(operands);
        result
    }

    /// `Routine.scope shared count callback` (TZ11): one child per index below `count`, each on a
    /// tzroutine of its own, calling the callback with the shared borrow and its index, and the
    /// results in index order. A negative count traps where the result array is allocated.
    fn parallel_scope(
        &mut self,
        operation: Builtin,
        arguments: &[TypedExpr],
        result_type: &Type,
    ) -> String {
        let callback_type = &arguments[2].ty;
        let shared_type = &arguments[0].ty;
        // A borrowed temporary (`Routine.scope (ref 5) ...`) lives in a slot until the children finish.
        let mut operands = Vec::new();
        let shared = if let TypedExprKind::BorrowOperand(operand) = &arguments[0].kind {
            self.operand_borrow(&arguments[0], operand, &mut operands)
        } else {
            self.expression(&arguments[0])
        };
        let count = self.expression(&arguments[1]);
        let target = call_specialization::target(&arguments[2], &self.known_closures, self.module)
            .filter(|target| {
                target.bound + 2 == self.module.functions[target.function].parameters.len()
            });
        let mut direct = None;
        let mut materialized = None;
        if target.is_some_and(|target| target.bound == 0) {
            direct = self.prepare_known_call(&arguments[2], 2);
        } else {
            materialized = target;
        }
        let callback = if direct.is_some() {
            String::new()
        } else {
            self.expression(&arguments[2])
        };
        if let Some(target) = materialized {
            direct = self.parallel_materialized_call(target, &callback);
        }
        for value in [&shared, &count, &callback] {
            self.forget_temporary(value);
        }
        let Type::Array(element) = result_type else {
            unreachable!("Routine.scope returns an array")
        };
        let (result, output) = self.allocate_array(element, &count);
        self.parallel_launch(
            Kernel {
                operation,
                input: shared_type,
                element,
                callback: callback_type,
                direct: direct.as_ref(),
            },
            Data {
                length: &count,
                chunks: &count,
                input: &shared,
                output: &output,
                identity: "0",
                callback: &callback,
            },
        );
        if let Some(call) = &direct {
            self.finish_borrowed_call(call);
        }
        if !callback.is_empty() {
            self.drop_value(callback_type, &callback);
        }
        self.release_operands(operands);
        result
    }

    /// `Parallel.for_each_chunk size callback values`: `ceil(length / size)` chunks of an
    /// exclusive slice, disjoint by construction, each lent to one callback run (C08 Phase 2).
    fn parallel_chunks(&mut self, operation: Builtin, arguments: &[TypedExpr]) -> String {
        let with_shared = operation == Builtin::ParallelForEachChunkWith;
        let cb_idx = if with_shared { 2 } else { 1 };
        let val_idx = if with_shared { 3 } else { 2 };
        let arity = if with_shared { 3 } else { 2 };
        let callback_type = &arguments[cb_idx].ty;
        let size = self.expression(&arguments[0]);
        let mut operands = Vec::new();
        let shared = if with_shared {
            if let TypedExprKind::BorrowOperand(operand) = &arguments[1].kind {
                self.operand_borrow(&arguments[1], operand, &mut operands)
            } else {
                self.expression(&arguments[1])
            }
        } else {
            "null".into()
        };
        let target =
            call_specialization::target(&arguments[cb_idx], &self.known_closures, self.module)
                .filter(|target| {
                    target.bound + arity == self.module.functions[target.function].parameters.len()
                });
        let mut direct = None;
        let mut materialized = None;
        if target.is_some_and(|target| target.bound == 0) {
            direct = self.prepare_known_call(&arguments[cb_idx], arity);
        } else {
            materialized = target;
        }
        let callback = if direct.is_some() {
            String::new()
        } else {
            self.expression(&arguments[cb_idx])
        };
        let view = self.expression(&arguments[val_idx]);
        if let Some(target) = materialized {
            direct = self.parallel_materialized_call(target, &callback);
        }
        for value in [&size, &shared, &callback, &view] {
            if value != "null" {
                self.forget_temporary(value);
            }
        }
        let positive = self.value(format!("icmp sgt i64 {size}, 0"));
        self.guard(&positive, TrapKind::RangeStepZero);
        let element = arguments[val_idx]
            .ty
            .slice_element()
            .expect("the chunked input is a slice")
            .clone();
        let shared_type = if with_shared {
            &arguments[1].ty
        } else {
            &element
        };
        let length = self.value(format!("extractvalue %tz.array {view}, 1"));
        let input = self.value(format!("extractvalue %tz.array {view}, 0"));
        let chunks = self.chunk_count(&length, &size);
        // At most 1,024 jobs, as the other parallel operations, each running a range of chunks: a
        // small `size` must not clone one callback snapshot per element before the work starts.
        let bounded = self.value(format!("icmp ugt i64 {chunks}, 1024"));
        let jobs = self.value(format!("select i1 {bounded}, i64 1024, i64 {chunks}"));
        self.parallel_launch(
            Kernel {
                operation,
                input: shared_type,
                element: &element,
                callback: callback_type,
                direct: direct.as_ref(),
            },
            Data {
                length: &length,
                chunks: &jobs,
                input: &input,
                output: &shared,
                identity: &size,
                callback: &callback,
            },
        );
        if let Some(call) = &direct {
            self.finish_borrowed_call(call);
        }
        if !callback.is_empty() {
            self.drop_value(callback_type, &callback);
        }
        self.release_operands(operands);
        "0".into()
    }

    /// `Parallel.init_with count shared body` (F22): builds a new array of `count` elements in
    /// parallel, lending `shared` (`Sync`) without copying it to every job. Jobs are capped at
    /// `min(count, 1024)` so coarse chunked workloads (`count <= 1024`) balance dynamically across
    /// workers while huge counts stay bounded.
    fn parallel_init_with(&mut self, arguments: &[TypedExpr], result_type: &Type) -> String {
        let shared_type = &arguments[1].ty;
        let callback_type = &arguments[2].ty;
        let count = self.expression(&arguments[0]);
        let mut operands = Vec::new();
        let shared = if let TypedExprKind::BorrowOperand(operand) = &arguments[1].kind {
            self.operand_borrow(&arguments[1], operand, &mut operands)
        } else {
            self.expression(&arguments[1])
        };
        let direct = self.prepare_known_call(&arguments[2], 2);
        let callback = if direct.is_some() {
            String::new()
        } else {
            self.expression(&arguments[2])
        };
        for value in [&count, &shared, &callback] {
            self.forget_temporary(value);
        }
        let Type::Array(element) = result_type else {
            unreachable!("Parallel.init_with returns an array")
        };
        let (result, output) = self.allocate_array(element, &count);
        let bounded = self.value(format!("icmp ugt i64 {count}, 1024"));
        let jobs = self.value(format!("select i1 {bounded}, i64 1024, i64 {count}"));
        self.parallel_launch(
            Kernel {
                operation: Builtin::ParallelInitWith,
                input: shared_type,
                element,
                callback: callback_type,
                direct: direct.as_ref(),
            },
            Data {
                length: &count,
                chunks: &jobs,
                input: &shared,
                output: &output,
                identity: "0",
                callback: &callback,
            },
        );
        if let Some(call) = &direct {
            self.finish_borrowed_call(call);
        }
        if !callback.is_empty() {
            self.drop_value(callback_type, &callback);
        }
        self.release_operands(operands);
        result
    }

    /// `Parallel.init_with_worker count shared make_worker step` (F22): launches up to
    /// `min(count, workers)` worker executions, each of which lazily initializes one per-worker
    /// state `'w` on its first claimed index, reuses `ref mut 'w` across every index it claims,
    /// and deterministically drops `'w` before returning.
    fn parallel_init_with_worker(&mut self, arguments: &[TypedExpr], result_type: &Type) -> String {
        let shared_type = &arguments[1].ty;
        let make_type = &arguments[2].ty;
        let step_type = &arguments[3].ty;
        let Type::Function(_, worker_type) = make_type else {
            unreachable!("Parallel.init_with_worker make_worker has function type")
        };
        let worker_type = worker_type.as_ref();
        let worker_ref_type = Type::Reference(Box::new(worker_type.clone()), true);
        let Type::Array(element) = result_type else {
            unreachable!("Parallel.init_with_worker returns an array")
        };

        let count = self.expression(&arguments[0]);
        let mut operands = Vec::new();
        let shared = if let TypedExprKind::BorrowOperand(operand) = &arguments[1].kind {
            self.operand_borrow(&arguments[1], operand, &mut operands)
        } else {
            self.expression(&arguments[1])
        };

        let make_target =
            call_specialization::target(&arguments[2], &self.known_closures, self.module).filter(
                |target| {
                    target.bound + 1 == self.module.functions[target.function].parameters.len()
                },
            );
        let mut make_direct = None;
        let mut make_materialized = None;
        if make_target.is_some_and(|target| {
            if target.bound == 0 {
                true
            } else {
                let inner = self.skip_identity_calls(&arguments[2]);
                !self.is_place(inner)
            }
        }) {
            make_direct = self.prepare_known_call(&arguments[2], 1);
        } else {
            make_materialized = make_target;
        }
        let make_callback = if make_direct.is_some() {
            String::new()
        } else {
            self.expression(&arguments[2])
        };

        let step_direct = self.prepare_known_call(&arguments[3], 3);
        let step_callback = if step_direct.is_some() {
            String::new()
        } else {
            self.expression(&arguments[3])
        };
        if let Some(target) = make_materialized {
            make_direct = self.parallel_materialized_call(target, &make_callback);
        }
        for value in [&count, &shared, &make_callback, &step_callback] {
            self.forget_temporary(value);
        }

        let (result, output) = self.allocate_array(element, &count);
        let work = self.label();
        let done = self.label();
        let nonempty = self.value(format!("icmp ne i64 {count}, 0"));
        self.branch(&nonempty, &work, &done);
        self.begin(&work);

        let (make_snapshots, step_snapshots) = if make_direct.is_none() || step_direct.is_none() {
            let limit = if self.globals.wasm {
                "32".to_owned()
            } else {
                self.intrinsics
                    .insert("declare i64 @tsuzuri_tz_parallel_worker_limit()".into());
                self.value("call i64 @tsuzuri_tz_parallel_worker_limit()")
            };
            let fewer = self.value(format!("icmp ult i64 {count}, {limit}"));
            let slots = self.value(format!("select i1 {fewer}, i64 {count}, i64 {limit}"));
            let snapshot_for = |emitter: &mut Self, cb_ty: &Type, cb_val: &str| {
                let (array, pointer) = emitter.allocate_array(cb_ty, &slots);
                emitter.array_loop(&slots, |emitter, slot_index| {
                    let cloned = emitter.clone_value(cb_ty, cb_val);
                    let slot = emitter.value(format!(
                        "getelementptr inbounds %tz.closure, ptr {pointer}, i64 {slot_index}"
                    ));
                    emitter.instruction(format!("store %tz.closure {cloned}, ptr {slot}"));
                });
                (array, pointer)
            };
            let make_snap = make_direct
                .is_none()
                .then(|| snapshot_for(self, make_type, &make_callback));
            let step_snap = step_direct
                .is_none()
                .then(|| snapshot_for(self, step_type, &step_callback));
            (make_snap, step_snap)
        } else {
            (None, None)
        };

        let mut fields = vec![
            ("i64".to_owned(), "0".to_owned()),
            ("i64".to_owned(), count.clone()),
            (self.ty(shared_type), shared.clone()),
            ("ptr".to_owned(), output.clone()),
            (
                "ptr".to_owned(),
                make_snapshots
                    .as_ref()
                    .map_or("null", |(_, pointer)| pointer)
                    .to_owned(),
            ),
            (
                "ptr".to_owned(),
                step_snapshots
                    .as_ref()
                    .map_or("null", |(_, pointer)| pointer)
                    .to_owned(),
            ),
        ];
        let make_captures_start = fields.len();
        if let Some(call) = &make_direct {
            fields.extend(
                call.captures
                    .iter()
                    .zip(
                        &self.module.functions[call.target.function]
                            .signature
                            .parameters,
                    )
                    .map(|(value, ty)| (self.ty(ty), value.clone())),
            );
        }
        let step_captures_start = fields.len();
        if let Some(call) = &step_direct {
            fields.extend(
                call.captures
                    .iter()
                    .zip(
                        &self.module.functions[call.target.function]
                            .signature
                            .parameters,
                    )
                    .map(|(value, ty)| (self.ty(ty), value.clone())),
            );
        }
        let context_type = format!(
            "{{ {} }}",
            fields
                .iter()
                .map(|(ty, _)| ty.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        let context = self.fresh();
        self.allocas
            .push(format!("{context} = alloca {context_type}, align 16"));
        for (index, (ty, value)) in fields.iter().enumerate() {
            let pointer = self.value(format!(
                "getelementptr inbounds {context_type}, ptr {context}, i32 0, i32 {index}"
            ));
            self.instruction(format!("store {ty} {value}, ptr {pointer}"));
        }

        let id = self.globals.parallel_kernels;
        self.globals.parallel_kernels += 1;
        let symbol = format!("@tz.parallel.chunk.{id}");
        let span = self.current_span;
        if let Some(marks) = &mut self.globals.traps {
            marks.sources.insert(symbol.clone(), (span, false));
        }

        let mut emitter = FunctionEmitter::new(
            self.module,
            self.function,
            self.function_id,
            self.builtins,
            self.intrinsics,
            self.globals,
            self.specializations,
        );
        emitter.current_span = span;
        let next_ptr = emitter.value(format!(
            "getelementptr inbounds {context_type}, ptr %context, i32 0, i32 0"
        ));
        // Field 0 is the shared atomic counter and must never be read non-atomically.
        let mut loaded = vec![String::new()];
        for (index, (ty, _)) in fields.iter().enumerate().skip(1) {
            let pointer = emitter.value(format!(
                "getelementptr inbounds {context_type}, ptr %context, i32 0, i32 {index}"
            ));
            loaded.push(emitter.value(format!("load {ty}, ptr {pointer}")));
        }
        let worker_make_direct = make_direct.as_ref().map(|call| BorrowedCall {
            target: call.target,
            symbol: call.symbol.clone(),
            captures: loaded[make_captures_start..step_captures_start].to_vec(),
            lent: None,
            cleanup: Vec::new(),
        });
        let worker_step_direct = step_direct.as_ref().map(|call| BorrowedCall {
            target: call.target,
            symbol: call.symbol.clone(),
            captures: loaded[step_captures_start..].to_vec(),
            lent: None,
            cleanup: Vec::new(),
        });

        let w_slot = emitter.slot(worker_type);
        let idx_slot = emitter.slot(&Type::I64);
        let first = emitter.value(format!(
            "atomicrmw add ptr {next_ptr}, i64 1 monotonic, align 8"
        ));
        let has_work = emitter.value(format!("icmp ult i64 {first}, {}", loaded[1]));
        let init_label = emitter.label();
        let loop_label = emitter.label();
        let cont_label = emitter.label();
        let cleanup_label = emitter.label();
        let exit_label = emitter.label();
        emitter.branch(&has_work, &init_label, &exit_label);

        emitter.begin(&init_label);
        let (make_cb, make_snap_ptr) = if worker_make_direct.is_none() {
            let pointer = emitter.value(format!(
                "getelementptr inbounds %tz.closure, ptr {}, i64 %worker_id",
                loaded[4]
            ));
            let cb = emitter.value(format!("load %tz.closure, ptr {pointer}"));
            (cb, Some(pointer))
        } else {
            (String::new(), None)
        };
        let (step_cb, step_snap_ptr) = if worker_step_direct.is_none() {
            let pointer = emitter.value(format!(
                "getelementptr inbounds %tz.closure, ptr {}, i64 %worker_id",
                loaded[5]
            ));
            let cb = emitter.value(format!("load %tz.closure, ptr {pointer}"));
            (cb, Some(pointer))
        } else {
            (String::new(), None)
        };
        let worker_init = emitter.parallel_apply(
            &make_cb,
            make_type,
            worker_make_direct.as_ref(),
            &[(Type::Unit, "0".to_owned())],
        );
        if let Some(pointer) = make_snap_ptr {
            emitter.drop_value(make_type, &make_cb);
            emitter.instruction(format!("store %tz.closure zeroinitializer, ptr {pointer}"));
        }
        emitter.instruction(format!(
            "store {} {worker_init}, ptr {w_slot}",
            emitter.ty(worker_type)
        ));
        emitter.instruction(format!("store i64 {first}, ptr {idx_slot}"));
        emitter.jump(&loop_label);

        emitter.begin(&loop_label);
        let index = emitter.value(format!("load i64, ptr {idx_slot}"));
        let value = emitter.parallel_apply(
            &step_cb,
            step_type,
            worker_step_direct.as_ref(),
            &[
                (shared_type.clone(), loaded[2].clone()),
                (worker_ref_type, w_slot.clone()),
                (Type::I64, index.clone()),
            ],
        );
        let out_ptr = emitter.element_pointer(element, &loaded[3], &index);
        emitter.instruction(format!(
            "store {} {value}, ptr {out_ptr}",
            emitter.ty(element)
        ));
        let next_index = emitter.value(format!(
            "atomicrmw add ptr {next_ptr}, i64 1 monotonic, align 8"
        ));
        let more = emitter.value(format!("icmp ult i64 {next_index}, {}", loaded[1]));
        emitter.branch(&more, &cont_label, &cleanup_label);

        emitter.begin(&cont_label);
        emitter.instruction(format!("store i64 {next_index}, ptr {idx_slot}"));
        emitter.jump(&loop_label);

        emitter.begin(&cleanup_label);
        let final_worker = emitter.value(format!("load {}, ptr {w_slot}", emitter.ty(worker_type)));
        emitter.drop_value(worker_type, &final_worker);
        if let Some(pointer) = step_snap_ptr {
            emitter.drop_value(step_type, &step_cb);
            emitter.instruction(format!("store %tz.closure zeroinitializer, ptr {pointer}"));
        }
        emitter.jump(&exit_label);

        emitter.begin(&exit_label);
        emitter.instruction("ret void");
        let definition = emitter.auxiliary(&format!("void {symbol}(ptr %context, i64 %worker_id)"));
        self.intrinsics.insert(definition);

        if self.globals.wasm {
            self.instruction(format!(
                "call void @tsuzuri_task_parallel_worker(ptr {symbol}, ptr {context}, i64 {count})"
            ));
        } else {
            self.intrinsics
                .insert("declare i32 @tsuzuri_tz_parallel_worker(ptr, ptr, i64)".into());
            self.instruction(format!(
                "call i32 @tsuzuri_tz_parallel_worker(ptr {symbol}, ptr {context}, i64 {count})"
            ));
        }

        if let Some((snapshots, _)) = make_snapshots {
            self.drop_value(&Type::Array(Box::new(make_type.clone())), &snapshots);
        }
        if let Some((snapshots, _)) = step_snapshots {
            self.drop_value(&Type::Array(Box::new(step_type.clone())), &snapshots);
        }
        self.jump(&done);
        self.begin(&done);

        if let Some(call) = &step_direct {
            self.finish_borrowed_call(call);
        }
        if !step_callback.is_empty() {
            self.drop_value(step_type, &step_callback);
        }
        if let Some(call) = &make_direct {
            self.finish_borrowed_call(call);
        }
        if !make_callback.is_empty() {
            self.drop_value(make_type, &make_callback);
        }
        self.release_operands(operands);
        result
    }
}
