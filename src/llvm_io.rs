use super::*;

pub(super) fn entry(mut emitter: FunctionEmitter<'_, '_>) -> String {
    let main = emitter.function;
    let Type::Record(_, arguments) = &main.signature.result else {
        unreachable!()
    };
    let payload = &arguments[0];
    let result_type = emitter.ty(&main.signature.result);
    let action = emitter.value(format!(
        "call fastcc {result_type} @tz.fn.{}()",
        emitter.globals.function_name(emitter.function_id)
    ));
    let work = emitter.value(format!("extractvalue {result_type} {action}, 0"));
    let (code, environment) = emitter.closure_parts(&work);
    let result = emitter.value(format!(
        "call {} {code}(i8 0, ptr {environment}, i1 false)",
        emitter.ty(payload)
    ));
    if *payload == Type::Integer(32, true) {
        // An `IO<i32>` entry returns its value as the process exit code.
        emitter.instruction(format!("ret i32 {result}"));
    } else {
        emitter.drop_value(payload, &result);
        emitter.instruction("ret i32 0");
    }
    let mut output = String::from("define i32 @tsuzuri_main() {\nentry:\n");
    for line in emitter.allocas {
        let _ = writeln!(output, "  {line}");
    }
    for line in emitter.lines {
        let _ = writeln!(output, "{line}");
    }
    output.push_str("}\n");
    output
}

#[derive(Clone, Copy)]
struct DirectOutput {
    output_id: usize,
    destination: i32,
    newline: bool,
    tries: bool,
}

enum DirectOutputArg<'a> {
    Literal(Vec<u8>),
    Integer(&'a TypedExpr, u16, bool),
    Bool(&'a TypedExpr),
}

fn std_io_name(function: &CheckedFunction) -> Option<&str> {
    if function.origin.module != ModuleOrigin::Std || function.module != "IO" {
        return None;
    }
    Some(
        function
            .name
            .split(".$mono.")
            .next()
            .unwrap_or(&function.name),
    )
}

impl FunctionEmitter<'_, '_> {
    fn declare_io_write(&mut self) {
        let attributes = if self.globals.wasm {
            " \"wasm-import-module\"=\"tsuzuri_io\" \"wasm-import-name\"=\"write\""
        } else {
            ""
        };
        self.intrinsics.insert(format!(
            "declare i32 @tsuzuri_io_write(i32, ptr, i64){attributes}"
        ));
    }

    /// PM24: lowers a direct-execution `IO.run (IO.<writer> value)` or `IO.run (value |> IO.<writer>)`
    /// call for a well-formed string literal, integer, or `bool` straight to one `tsuzuri_io_write`,
    /// avoiding string/UTF-8 allocation and closure environments.
    pub(in crate::llvm) fn try_emit_direct_output(
        &mut self,
        callee: &TypedExpr,
        arguments: &[TypedExpr],
    ) -> Option<String> {
        let TypedExprKind::Function(FunctionRef::User(run_id)) = callee.kind else {
            return None;
        };
        if arguments.len() != 1 {
            return None;
        }
        let run_fn = self.module.functions.get(run_id)?;
        if run_fn.parameters.len() != 1 || std_io_name(run_fn) != Some("run") {
            return None;
        }
        let (inner_callee, value) = match &arguments[0].kind {
            TypedExprKind::Call(callee, args) if args.len() == 1 => (callee.as_ref(), &args[0]),
            TypedExprKind::Binary(BinaryOp::Pipe, arg, callee) => (callee.as_ref(), arg.as_ref()),
            _ => return None,
        };
        let TypedExprKind::Function(FunctionRef::User(output_id)) = inner_callee.kind else {
            return None;
        };
        let output_fn = self.module.functions.get(output_id)?;
        if output_fn.parameters.len() != 1 {
            return None;
        }
        let (destination, newline, tries) = match std_io_name(output_fn)? {
            "print" => (1, false, false),
            "puts" => (1, true, false),
            "eprint" => (2, false, false),
            "eputs" => (2, true, false),
            "try_print" => (1, false, true),
            "try_puts" => (1, true, true),
            "try_eprint" => (2, false, true),
            "try_eputs" => (2, true, true),
            _ => return None,
        };
        let output = DirectOutput {
            output_id,
            destination,
            newline,
            tries,
        };
        let arg = match &value.kind {
            TypedExprKind::String(literal)
                if matches!(value.ty, Type::String | Type::Utf8String) =>
            {
                let mut bytes = match literal {
                    StringLiteral::Utf8(text) => text.as_bytes().to_vec(),
                    StringLiteral::Utf16(units) => String::from_utf16(units).ok()?.into_bytes(),
                };
                if output.newline {
                    bytes.push(b'\n');
                }
                DirectOutputArg::Literal(bytes)
            }
            _ => match value.ty {
                Type::Integer(bits, signed) => DirectOutputArg::Integer(value, bits, signed),
                Type::Bool => DirectOutputArg::Bool(value),
                _ => return None,
            },
        };
        let try_layout = if output.tries {
            let result_ty = run_fn.signature.result.clone();
            let layout = self.io_output_result_layout(&result_ty)?;
            Some((result_ty, layout))
        } else {
            if run_fn.signature.result != Type::Unit {
                return None;
            }
            None
        };
        let result_get = if output.tries {
            None
        } else {
            self.find_result_get(&output_fn.body)
        };

        let temporary_base = self.temporaries.len();
        self.declare_io_write();
        let status = match arg {
            DirectOutputArg::Literal(bytes) => {
                if bytes.is_empty() {
                    self.value(format!(
                        "call i32 @tsuzuri_io_write(i32 {}, ptr null, i64 0)",
                        output.destination
                    ))
                } else {
                    let data = self.byte_string_constant(&bytes);
                    self.value(format!(
                        "call i32 @tsuzuri_io_write(i32 {}, ptr {data}, i64 {})",
                        output.destination,
                        bytes.len()
                    ))
                }
            }
            DirectOutputArg::Integer(expr, bits, signed) => {
                let number = self.expression(expr);
                let helper = self.define_io_write_integer(bits, signed, output.newline);
                self.value(format!(
                    "call i32 {helper}(i32 {}, i{bits} {number})",
                    output.destination
                ))
            }
            DirectOutputArg::Bool(expr) => {
                let flag = self.expression(expr);
                let (true_bytes, false_bytes): (&[u8], &[u8]) = if output.newline {
                    (b"true\n", b"false\n")
                } else {
                    (b"true", b"false")
                };
                let true_ptr = self.byte_string_constant(true_bytes);
                let false_ptr = self.byte_string_constant(false_bytes);
                let data = self.value(format!("select i1 {flag}, ptr {true_ptr}, ptr {false_ptr}"));
                let length = self.value(format!(
                    "select i1 {flag}, i64 {}, i64 {}",
                    true_bytes.len(),
                    false_bytes.len()
                ));
                self.value(format!(
                    "call i32 @tsuzuri_io_write(i32 {}, ptr {data}, i64 {length})",
                    output.destination
                ))
            }
        };
        let emitted = if let Some((result_ty, (ok_case, err_case, error_ty))) = try_layout {
            self.emit_output_result(&result_ty, ok_case, err_case, &error_ty, &status)
        } else if let Some((result_get_id, result_ty, (ok_case, err_case, error_ty))) = result_get {
            let result = self.emit_output_result(&result_ty, ok_case, err_case, &error_ty, &status);
            let result_llvm = self.ty(&result_ty);
            let symbol = self.globals.function_name(result_get_id).to_owned();
            self.value(format!(
                "call fastcc i8 @tz.fn.{symbol}({result_llvm} {result})"
            ))
        } else {
            let ok = self.value(format!("icmp eq i32 {status}, 0"));
            self.guard(&ok, TrapKind::MatchFailure);
            "0".into()
        };
        self.temporaries.truncate(temporary_base);
        self.cover_call(output.output_id);
        self.cover_call(run_id);
        Some(emitted)
    }

    fn io_output_result_layout(&self, result_ty: &Type) -> Option<(usize, usize, Type)> {
        let Type::Union(result_union_id, result_args) = result_ty else {
            return None;
        };
        if result_args.len() != 2 || result_args[0] != Type::Unit {
            return None;
        }
        let error_ty = &result_args[1];
        let Type::Union(error_union_id, _) = error_ty else {
            return None;
        };
        let result_union = self.module.unions.get(*result_union_id)?;
        let ok_case = result_union
            .cases
            .iter()
            .position(|(name, _)| name == "Ok")?;
        let err_case = result_union
            .cases
            .iter()
            .position(|(name, _)| name == "Error")?;
        let error_union = self.module.unions.get(*error_union_id)?;
        let has_nullary = |target: &str| {
            error_union
                .cases
                .iter()
                .any(|(name, payload)| name == target && payload.is_none())
        };
        if !has_nullary("Unavailable") || !has_nullary("WriteFailed") {
            return None;
        }
        Some((ok_case, err_case, error_ty.clone()))
    }

    fn find_result_get(&self, expr: &TypedExpr) -> Option<(usize, Type, (usize, usize, Type))> {
        if let TypedExprKind::Function(FunctionRef::User(id)) = expr.kind {
            let function = self.module.functions.get(id)?;
            if function.origin.module == ModuleOrigin::Std
                && function.module == "Result"
                && function
                    .name
                    .split(".$mono.")
                    .next()
                    .unwrap_or(&function.name)
                    == "get"
                && function.signature.parameters.len() == 1
                && function.signature.result == Type::Unit
                && facts::promoted_byval_param(&function.signature.parameters[0], self.module)
                    .is_none()
            {
                let result_ty = function.signature.parameters[0].clone();
                if let Some(layout) = self.io_output_result_layout(&result_ty) {
                    return Some((id, result_ty, layout));
                }
            }
        }
        for child in expr.children() {
            if let Some(found) = self.find_result_get(child) {
                return Some(found);
            }
        }
        None
    }

    fn emit_output_result(
        &mut self,
        result_ty: &Type,
        ok_case: usize,
        err_case: usize,
        error_ty: &Type,
        status: &str,
    ) -> String {
        let ok_block = self.label();
        let unavail_block = self.label();
        let failed_block = self.label();
        let join_block = self.label();
        self.instruction(format!("switch i32 {status}, label %{failed_block} ["));
        self.instruction(format!("  i32 0, label %{ok_block}"));
        self.instruction(format!("  i32 2, label %{unavail_block}"));
        self.instruction("]");

        self.begin(&ok_block);
        let ok_val =
            self.construct_value(result_ty, ok_case, Some(("0".into(), self.ty(&Type::Unit))));
        let ok_end = self.block.clone();
        self.jump(&join_block);

        self.begin(&unavail_block);
        let unavail_err = self.nullary_value(error_ty, "Unavailable");
        let unavail_val =
            self.construct_value(result_ty, err_case, Some((unavail_err, self.ty(error_ty))));
        let unavail_end = self.block.clone();
        self.jump(&join_block);

        self.begin(&failed_block);
        let failed_err = self.nullary_value(error_ty, "WriteFailed");
        let failed_val =
            self.construct_value(result_ty, err_case, Some((failed_err, self.ty(error_ty))));
        let failed_end = self.block.clone();
        self.jump(&join_block);

        self.begin(&join_block);
        let result_llvm = self.ty(result_ty);
        self.value(format!(
            "phi {result_llvm} [ {ok_val}, %{ok_end} ], [ {unavail_val}, %{unavail_end} ], [ {failed_val}, %{failed_end} ]"
        ))
    }

    fn define_io_write_integer(&mut self, bits: u16, signed: bool, newline: bool) -> String {
        let sign = if signed { 's' } else { 'u' };
        let suffix = if newline { ".ln" } else { "" };
        let symbol = format!("@tz.io.write_integer.{bits}{sign}{suffix}");
        let mut body = format!(
            "define internal i32 {symbol}(i32 %destination, i{bits} %value) nounwind {{\nentry:\n  %buffer = alloca [41 x i8], align 16\n"
        );
        body.push_str(&integer_text_in_buffer("%value", bits, signed));
        if newline {
            body.push_str(concat!(
                "  store i8 10, ptr %end\n",
                "  %total = add i64 %length, 1\n",
                "  %status = call i32 @tsuzuri_io_write(i32 %destination, ptr %text, i64 %total)\n",
                "  ret i32 %status\n",
                "}",
            ));
        } else {
            body.push_str(concat!(
                "  %status = call i32 @tsuzuri_io_write(i32 %destination, ptr %text, i64 %length)\n",
                "  ret i32 %status\n",
                "}",
            ));
        }
        self.intrinsics.insert(body);
        symbol
    }

    pub(super) fn io_builtin(&mut self, builtin: Builtin, signature: &Type) -> String {
        if builtin == Builtin::IOWrite {
            self.declare_io_write();
            let pointer = self.value("extractvalue %tz.utf8string %arg1, 0");
            let length = self.value("extractvalue %tz.utf8string %arg1, 1");
            return self.value(format!(
                "call i32 @tsuzuri_io_write(i32 %arg0, ptr {pointer}, i64 {length})"
            ));
        }
        let Builtin::IOReadLine = builtin else {
            unreachable!()
        };
        let attributes = if self.globals.wasm {
            " \"wasm-import-module\"=\"tsuzuri_io\" \"wasm-import-name\"=\"read_line\""
        } else {
            ""
        };
        self.intrinsics.insert(format!(
            "declare i32 @tsuzuri_io_read_line(ptr){attributes}"
        ));
        let bytes = Type::Array(Box::new(Type::Integer(8, false)));
        let slot = self.host_result_slot(&bytes);
        let status = self.value(format!("call i32 @tsuzuri_io_read_line(ptr {slot})"));
        let valid = self.value(format!("icmp ult i32 {status}, 4"));
        self.guard(&valid, TrapKind::BoundsCheck);
        let value = self.read_host_result(&bytes, &slot);
        let result_type = self.ty(&signature.after_arguments(1));
        let result = self.value(format!(
            "insertvalue {result_type} zeroinitializer, i32 {status}, 0"
        ));
        self.value(format!(
            "insertvalue {result_type} {result}, %tz.array {value}, 1"
        ))
    }

    /// The operating-system primitives of the standard `File`, `Dir`, `Env`, `Time`, and
    /// `Random` modules (E08). Each declares a C function that `src/runtime/os.c` defines,
    /// when the program reaches it. A status of 0 is success; otherwise it is
    /// `(kind << 32) | code` with `kind` in 1..=7, and any other value traps like `read_line`.
    /// `Os.__open` returns a handle (not negative) or the negated status.
    pub(super) fn os_builtin(&mut self, builtin: Builtin, signature: &Type) -> String {
        let (name, parameters) = match builtin {
            Builtin::OsRead => ("read", "ptr, i32, ptr, i64"),
            Builtin::OsArgs => ("args", "ptr"),
            Builtin::OsVersion => ("version", "ptr"),
            Builtin::OsExecutablePath => ("executable_path", "ptr"),
            Builtin::OsWrite => ("write", "i32, ptr, i64, ptr, i64"),
            Builtin::OsRandom => ("random", "ptr, i64"),
            Builtin::OsClock => ("clock", "i32"),
            Builtin::OsSleep => ("sleep", "i64"),
            Builtin::OsOpen => ("open", "i32, ptr, i64"),
            Builtin::OsHandle => ("handle", "ptr, i32, i64, i64, ptr, i64"),
            Builtin::OsReadInto => ("read_into", "i64, ptr, i64"),
            Builtin::OsWriteSlice => ("write_slice", "i64, ptr, i64"),
            Builtin::OsClose => ("close", "i64"),
            Builtin::OsSpawn => ("spawn", "ptr, ptr, i64, ptr, i64, ptr, i64"),
            Builtin::OsMap => ("map", "ptr, ptr, i64"),
            Builtin::OsUnmap => ("unmap", "i64, i64"),
            _ => unreachable!(),
        };
        self.intrinsics
            .insert(format!("declare i64 @tsuzuri_os_{name}({parameters})"));
        let owned = matches!(
            builtin,
            Builtin::OsRead
                | Builtin::OsArgs
                | Builtin::OsVersion
                | Builtin::OsExecutablePath
                | Builtin::OsRandom
                | Builtin::OsHandle
                | Builtin::OsSpawn
                | Builtin::OsMap
        );
        let bytes = Type::Array(Box::new(Type::Integer(8, false)));
        let slot = owned.then(|| self.host_result_slot(&bytes));
        let call = match builtin {
            Builtin::OsRead | Builtin::OsOpen => {
                let pointer = self.value("extractvalue %tz.utf8string %arg1, 0");
                let length = self.value("extractvalue %tz.utf8string %arg1, 1");
                if builtin == Builtin::OsOpen {
                    format!("call i64 @tsuzuri_os_open(i32 %arg0, ptr {pointer}, i64 {length})")
                } else {
                    format!(
                        "call i64 @tsuzuri_os_read(ptr {}, i32 %arg0, ptr {pointer}, i64 {length})",
                        slot.as_ref().unwrap()
                    )
                }
            }
            Builtin::OsMap => {
                let pointer = self.value("extractvalue %tz.utf8string %arg0, 0");
                let length = self.value("extractvalue %tz.utf8string %arg0, 1");
                format!(
                    "call i64 @tsuzuri_os_map(ptr {}, ptr {pointer}, i64 {length})",
                    slot.as_ref().unwrap()
                )
            }
            Builtin::OsUnmap => "call i64 @tsuzuri_os_unmap(i64 %arg0, i64 %arg1)".to_owned(),
            Builtin::OsArgs => {
                self.intrinsics
                    .insert("declare void @tsuzuri_os_set_args(i32, ptr)".to_owned());
                format!("call i64 @tsuzuri_os_args(ptr {})", slot.as_ref().unwrap())
            }
            Builtin::OsVersion => {
                format!(
                    "call i64 @tsuzuri_os_version(ptr {})",
                    slot.as_ref().unwrap()
                )
            }
            Builtin::OsExecutablePath => {
                format!(
                    "call i64 @tsuzuri_os_executable_path(ptr {})",
                    slot.as_ref().unwrap()
                )
            }
            Builtin::OsRandom => format!(
                "call i64 @tsuzuri_os_random(ptr {}, i64 %arg0)",
                slot.as_ref().unwrap()
            ),
            Builtin::OsWrite | Builtin::OsHandle => {
                let (array, first) = if builtin == Builtin::OsWrite {
                    ("%arg2", None)
                } else {
                    ("%arg3", slot.as_ref())
                };
                // A shared array is passed as its descriptor, not as a pointer to it.
                let data_pointer = self.value(format!("extractvalue %tz.array {array}, 0"));
                let data_length = self.value(format!("extractvalue %tz.array {array}, 1"));
                if let Some(slot) = first {
                    format!(
                        "call i64 @tsuzuri_os_handle(ptr {slot}, i32 %arg0, i64 %arg1, i64 %arg2, ptr {data_pointer}, i64 {data_length})"
                    )
                } else {
                    let pointer = self.value("extractvalue %tz.utf8string %arg1, 0");
                    let length = self.value("extractvalue %tz.utf8string %arg1, 1");
                    format!(
                        "call i64 @tsuzuri_os_write(i32 %arg0, ptr {pointer}, i64 {length}, ptr {data_pointer}, i64 {data_length})"
                    )
                }
            }
            Builtin::OsReadInto | Builtin::OsWriteSlice => {
                // Both `ref mut [ubyte..]` and `ref [ubyte]` are passed as `%tz.array` descriptors.
                let data_pointer = self.value("extractvalue %tz.array %arg1, 0");
                let data_length = self.value("extractvalue %tz.array %arg1, 1");
                if builtin == Builtin::OsReadInto {
                    format!(
                        "call i64 @tsuzuri_os_read_into(i64 %arg0, ptr {data_pointer}, i64 {data_length})"
                    )
                } else {
                    format!(
                        "call i64 @tsuzuri_os_write_slice(i64 %arg0, ptr {data_pointer}, i64 {data_length})"
                    )
                }
            }
            Builtin::OsSpawn => {
                let program = self.value("extractvalue %tz.utf8string %arg0, 0");
                let program_length = self.value("extractvalue %tz.utf8string %arg0, 1");
                let arguments = self.value("extractvalue %tz.array %arg1, 0");
                let arguments_length = self.value("extractvalue %tz.array %arg1, 1");
                let input = self.value("extractvalue %tz.array %arg2, 0");
                let input_length = self.value("extractvalue %tz.array %arg2, 1");
                format!(
                    "call i64 @tsuzuri_os_spawn(ptr {}, ptr {program}, i64 {program_length}, ptr {arguments}, i64 {arguments_length}, ptr {input}, i64 {input_length})",
                    slot.as_ref().unwrap()
                )
            }
            Builtin::OsClock => "call i64 @tsuzuri_os_clock(i32 %arg0)".to_owned(),
            Builtin::OsClose => "call i64 @tsuzuri_os_close(i64 %arg0)".to_owned(),
            _ => "call i64 @tsuzuri_os_sleep(i64 %arg0)".to_owned(),
        };
        let result = self.value(call);
        if builtin == Builtin::OsClock {
            return result;
        }
        // A handle or read byte count is not an error status; only the negated status of a failure is checked.
        let status = if matches!(builtin, Builtin::OsOpen | Builtin::OsReadInto) {
            let failed = self.value(format!("icmp slt i64 {result}, 0"));
            let negated = self.value(format!("sub i64 0, {result}"));
            if builtin == Builtin::OsReadInto {
                let data_length = self.value("extractvalue %tz.array %arg1, 1");
                let in_bounds = self.value(format!("icmp sle i64 {result}, {data_length}"));
                let ok_length = self.value(format!("or i1 {failed}, {in_bounds}"));
                self.guard(&ok_length, TrapKind::BoundsCheck);
            }
            self.value(format!("select i1 {failed}, i64 {negated}, i64 0"))
        } else {
            result.clone()
        };
        let succeeded = self.value(format!("icmp eq i64 {status}, 0"));
        let kind = self.value(format!("lshr i64 {status}, 32"));
        let offset = self.value(format!("sub i64 {kind}, 1"));
        let known = self.value(format!("icmp ult i64 {offset}, 7"));
        let valid = self.value(format!("or i1 {succeeded}, {known}"));
        self.guard(&valid, TrapKind::BoundsCheck);
        let Some(slot) = slot else {
            return result;
        };
        let value = self.read_host_result(&bytes, &slot);
        let arguments = match builtin {
            Builtin::OsRead => 2,
            Builtin::OsHandle => 4,
            Builtin::OsSpawn => 3,
            _ => 1,
        };
        let result_type = self.ty(&signature.after_arguments(arguments));
        let tuple = self.value(format!(
            "insertvalue {result_type} zeroinitializer, i64 {result}, 0"
        ));
        self.value(format!(
            "insertvalue {result_type} {tuple}, %tz.array {value}, 1"
        ))
    }

    /// The network primitives of the standard `Net` module (E09, E22). Each declares a C function that
    /// `src/runtime/net.c` defines when the program reaches it. A status of 0 is success; otherwise it
    /// is `(kind << 32) | code` with `kind` in 1..=7, and any other value traps like `os_builtin`.
    /// `Net.__open` and `Net.__accept` return a handle (positive) or the negated status, `Net.__read_into`
    /// returns bytes read (`0..=buffer.length`) or the negated status, `Net.__option` returns `0`/`1` or
    /// the negated status, and `Net.__classify` an index below 7.
    pub(super) fn net_builtin(&mut self, builtin: Builtin, signature: &Type) -> String {
        let Type::Function(parameter_types, _) = signature else {
            unreachable!("a builtin has function type")
        };
        let (name, parameters) = match builtin {
            Builtin::NetResolve => ("resolve", "ptr, ptr, i64, i64"),
            Builtin::NetOpen => ("open", "ptr, i32, i64, i64, i64, i64"),
            Builtin::NetOpenCtx => ("open_ctx", "ptr, i32, i64, i64, i64, ptr"),
            Builtin::NetAccept => ("accept", "ptr, i64, i64"),
            Builtin::NetAcceptCtx => ("accept_ctx", "ptr, i64, ptr"),
            Builtin::NetRead => ("read", "ptr, i32, i64, i64, i64"),
            Builtin::NetReadCtx => ("read_ctx", "ptr, i32, i64, i64, ptr"),
            Builtin::NetReadInto => ("read_into", "i64, ptr, i64, i64"),
            Builtin::NetReadIntoCtx => ("read_into_ctx", "i64, ptr, i64, ptr"),
            Builtin::NetWrite => ("write", "i32, i64, ptr, i64, i64, i64, i64, i64"),
            Builtin::NetWriteCtx => ("write_ctx", "i32, i64, ptr, i64, i64, i64, i64, ptr"),
            Builtin::NetWriteVectored => ("write_vectored", "i32, i64, ptr, i64, i64"),
            Builtin::NetWriteVectoredCtx => ("write_vectored_ctx", "i32, i64, ptr, i64, ptr"),
            Builtin::NetOpenUnix => ("open_unix", "i32, ptr, i64, i64"),
            Builtin::NetOpenUnixCtx => ("open_unix_ctx", "i32, ptr, i64, ptr"),
            Builtin::NetAcceptUnix => ("accept_unix", "i64, i64"),
            Builtin::NetAcceptUnixCtx => ("accept_unix_ctx", "i64, ptr"),
            Builtin::NetSendFile => ("send_file", "i32, i64, i64, i64, i64, i64"),
            Builtin::NetClose => ("close", "i32, i64"),
            Builtin::NetOption => ("option", "i32, i64, i64"),
            Builtin::NetClassify => ("classify", "i32"),
            _ => unreachable!(),
        };
        self.intrinsics
            .insert(format!("declare i64 @tsuzuri_net_{name}({parameters})"));
        let is_ctx = matches!(
            builtin,
            Builtin::NetOpenCtx
                | Builtin::NetAcceptCtx
                | Builtin::NetReadCtx
                | Builtin::NetReadIntoCtx
                | Builtin::NetWriteCtx
                | Builtin::NetWriteVectoredCtx
                | Builtin::NetOpenUnixCtx
                | Builtin::NetAcceptUnixCtx
        );
        let ctx_ptr = is_ctx.then(|| {
            let last = parameter_types.len() - 1;
            let Type::Reference(record, false) = &parameter_types[last] else {
                unreachable!("a Net *_ctx builtin takes ref Context last")
            };
            let ptr = self.channel_block(record, &format!("%arg{last}")).0;
            if self.globals.wasm {
                self.intrinsics
                    .insert("declare void @tsuzuri_net_ctx_wake(ptr, i32)".into());
                self.intrinsics.insert(
                    "define internal void @tz.net.ctx_wake.thunk(ptr %ctx, i32 %why) {\nentry:\n  call void @tsuzuri_net_ctx_wake(ptr %ctx, i32 %why)\n  ret void\n}".into(),
                );
                self.intrinsics
                    .insert("declare void @tsuzuri_tz_ctx_precheck(ptr, ptr)".into());
                self.instruction(format!(
                    "call void @tsuzuri_tz_ctx_precheck(ptr {ptr}, ptr @tz.net.ctx_wake.thunk)"
                ));
            }
            ptr
        });
        let owned = matches!(
            builtin,
            Builtin::NetResolve
                | Builtin::NetOpen
                | Builtin::NetOpenCtx
                | Builtin::NetAccept
                | Builtin::NetAcceptCtx
                | Builtin::NetRead
                | Builtin::NetReadCtx
        );
        let bytes = Type::Array(Box::new(Type::Integer(8, false)));
        let slot = owned.then(|| self.host_result_slot(&bytes));
        let mut read_into_length = None;
        let mut sent_file = None;
        let call = match builtin {
            Builtin::NetResolve => {
                let pointer = self.value("extractvalue %tz.utf8string %arg0, 0");
                let length = self.value("extractvalue %tz.utf8string %arg0, 1");
                format!(
                    "call i64 @tsuzuri_net_resolve(ptr {}, ptr {pointer}, i64 {length}, i64 %arg1)",
                    slot.as_ref().unwrap()
                )
            }
            Builtin::NetOpen => format!(
                "call i64 @tsuzuri_net_open(ptr {}, i32 %arg0, i64 %arg1, i64 %arg2, i64 %arg3, i64 %arg4)",
                slot.as_ref().unwrap()
            ),
            Builtin::NetOpenCtx => format!(
                "call i64 @tsuzuri_net_open_ctx(ptr {}, i32 %arg0, i64 %arg1, i64 %arg2, i64 %arg3, ptr {})",
                slot.as_ref().unwrap(),
                ctx_ptr.as_ref().unwrap()
            ),
            Builtin::NetAccept => self.waiting_call(
                "accept",
                slot.as_ref().unwrap(),
                "i64 %arg0",
                "ptr, i64",
                "%arg1",
            ),
            Builtin::NetAcceptCtx => format!(
                "call i64 @tsuzuri_net_accept_ctx(ptr {}, i64 %arg0, ptr {})",
                slot.as_ref().unwrap(),
                ctx_ptr.as_ref().unwrap()
            ),
            Builtin::NetRead => self.waiting_call(
                "read",
                slot.as_ref().unwrap(),
                "i32 %arg0, i64 %arg1, i64 %arg2",
                "ptr, i32, i64, i64",
                "%arg3",
            ),
            Builtin::NetReadCtx => format!(
                "call i64 @tsuzuri_net_read_ctx(ptr {}, i32 %arg0, i64 %arg1, i64 %arg2, ptr {})",
                slot.as_ref().unwrap(),
                ctx_ptr.as_ref().unwrap()
            ),
            Builtin::NetReadInto => {
                // An exclusive byte slice is passed by value as its `%tz.array` descriptor `{ ptr, i64 }`.
                let data = self.value("extractvalue %tz.array %arg1, 0");
                let length = self.value("extractvalue %tz.array %arg1, 1");
                read_into_length = Some(length.clone());
                format!(
                    "call i64 @tsuzuri_net_read_into(i64 %arg0, ptr {data}, i64 {length}, i64 %arg2)"
                )
            }
            Builtin::NetReadIntoCtx => {
                let data = self.value("extractvalue %tz.array %arg1, 0");
                let length = self.value("extractvalue %tz.array %arg1, 1");
                read_into_length = Some(length.clone());
                format!(
                    "call i64 @tsuzuri_net_read_into_ctx(i64 %arg0, ptr {data}, i64 {length}, ptr {})",
                    ctx_ptr.as_ref().unwrap()
                )
            }
            Builtin::NetWrite => {
                // A shared array is passed as its descriptor, not as a pointer to it.
                let data = self.value("extractvalue %tz.array %arg2, 0");
                let length = self.value("extractvalue %tz.array %arg2, 1");
                format!(
                    "call i64 @tsuzuri_net_{name}(i32 %arg0, i64 %arg1, ptr {data}, i64 {length}, i64 %arg3, i64 %arg4, i64 %arg5, i64 %arg6)"
                )
            }
            Builtin::NetWriteCtx => {
                let data = self.value("extractvalue %tz.array %arg2, 0");
                let length = self.value("extractvalue %tz.array %arg2, 1");
                format!(
                    "call i64 @tsuzuri_net_write_ctx(i32 %arg0, i64 %arg1, ptr {data}, i64 {length}, i64 %arg3, i64 %arg4, i64 %arg5, ptr {})",
                    ctx_ptr.as_ref().unwrap()
                )
            }
            Builtin::NetWriteVectored => {
                let data = self.value("extractvalue %tz.array %arg2, 0");
                let length = self.value("extractvalue %tz.array %arg2, 1");
                format!(
                    "call i64 @tsuzuri_net_write_vectored(i32 %arg0, i64 %arg1, ptr {data}, i64 {length}, i64 %arg3)"
                )
            }
            Builtin::NetWriteVectoredCtx => {
                let data = self.value("extractvalue %tz.array %arg2, 0");
                let length = self.value("extractvalue %tz.array %arg2, 1");
                format!(
                    "call i64 @tsuzuri_net_write_vectored_ctx(i32 %arg0, i64 %arg1, ptr {data}, i64 {length}, ptr {})",
                    ctx_ptr.as_ref().unwrap()
                )
            }
            Builtin::NetOpenUnix => {
                let pointer = self.value("extractvalue %tz.utf8string %arg1, 0");
                let length = self.value("extractvalue %tz.utf8string %arg1, 1");
                format!(
                    "call i64 @tsuzuri_net_open_unix(i32 %arg0, ptr {pointer}, i64 {length}, i64 %arg2)"
                )
            }
            Builtin::NetOpenUnixCtx => {
                let pointer = self.value("extractvalue %tz.utf8string %arg1, 0");
                let length = self.value("extractvalue %tz.utf8string %arg1, 1");
                format!(
                    "call i64 @tsuzuri_net_open_unix_ctx(i32 %arg0, ptr {pointer}, i64 {length}, ptr {})",
                    ctx_ptr.as_ref().unwrap()
                )
            }
            Builtin::NetAcceptUnix => {
                "call i64 @tsuzuri_net_accept_unix(i64 %arg0, i64 %arg1)".to_owned()
            }
            Builtin::NetAcceptUnixCtx => format!(
                "call i64 @tsuzuri_net_accept_unix_ctx(i64 %arg0, ptr {})",
                ctx_ptr.as_ref().unwrap()
            ),
            Builtin::NetSendFile => {
                // The file table is os.c's: under its lock it finds the handle and takes a file of this call's
                // own (or gives the negated status, which net.c returns as it is), net.c sends it, and os.c
                // closes it after the send, which is the only way out of the call. The IR names both parts of
                // the runtime (E26).
                self.intrinsics
                    .insert("declare i64 @tsuzuri_os_file_acquire(i64)".into());
                self.intrinsics
                    .insert("declare void @tsuzuri_os_file_release(i64)".into());
                let file = self.value("call i64 @tsuzuri_os_file_acquire(i64 %arg2)");
                let call = format!(
                    "call i64 @tsuzuri_net_send_file(i32 %arg0, i64 %arg1, i64 {file}, i64 %arg3, i64 %arg4, i64 %arg5)"
                );
                sent_file = Some(file);
                call
            }
            Builtin::NetClose => "call i64 @tsuzuri_net_close(i32 %arg0, i64 %arg1)".to_owned(),
            Builtin::NetOption => {
                "call i64 @tsuzuri_net_option(i32 %arg0, i64 %arg1, i64 %arg2)".to_owned()
            }
            _ => "call i64 @tsuzuri_net_classify(i32 %arg0)".to_owned(),
        };
        let result = self.value(call);
        if let Some(file) = sent_file {
            self.instruction(format!("call void @tsuzuri_os_file_release(i64 {file})"));
        }
        if builtin == Builtin::NetClassify {
            let valid = self.value(format!("icmp ult i64 {result}, 7"));
            self.guard(&valid, TrapKind::BoundsCheck);
            return result;
        }
        // A handle, count, or option flag is not an error status; only the negated status of a failure is checked.
        let status = if matches!(
            builtin,
            Builtin::NetOpen
                | Builtin::NetOpenCtx
                | Builtin::NetAccept
                | Builtin::NetAcceptCtx
                | Builtin::NetOpenUnix
                | Builtin::NetOpenUnixCtx
                | Builtin::NetAcceptUnix
                | Builtin::NetAcceptUnixCtx
                | Builtin::NetReadInto
                | Builtin::NetReadIntoCtx
                | Builtin::NetOption
                | Builtin::NetSendFile
        ) {
            let failed = self.value(format!("icmp slt i64 {result}, 0"));
            let negated = self.value(format!("sub i64 0, {result}"));
            self.value(format!("select i1 {failed}, i64 {negated}, i64 0"))
        } else {
            result.clone()
        };
        let succeeded = self.value(format!("icmp eq i64 {status}, 0"));
        let kind = self.value(format!("lshr i64 {status}, 32"));
        let offset = self.value(format!("sub i64 {kind}, 1"));
        let known = self.value(format!("icmp ult i64 {offset}, 7"));
        let valid = self.value(format!("or i1 {succeeded}, {known}"));
        self.guard(&valid, TrapKind::BoundsCheck);
        if matches!(
            builtin,
            Builtin::NetOpenUnix
                | Builtin::NetOpenUnixCtx
                | Builtin::NetAcceptUnix
                | Builtin::NetAcceptUnixCtx
        ) {
            let non_zero = self.value(format!("icmp ne i64 {result}, 0"));
            self.guard(&non_zero, TrapKind::BoundsCheck);
            return result;
        }
        if let Some(length) = read_into_length {
            let failed = self.value(format!("icmp slt i64 {result}, 0"));
            let within = self.value(format!("icmp sle i64 {result}, {length}"));
            let ok = self.value(format!("or i1 {failed}, {within}"));
            self.guard(&ok, TrapKind::BoundsCheck);
            return result;
        }
        if builtin == Builtin::NetSendFile {
            // The bytes sent are at most the `count` asked for.
            let failed = self.value(format!("icmp slt i64 {result}, 0"));
            let within = self.value(format!("icmp sle i64 {result}, %arg4"));
            let ok = self.value(format!("or i1 {failed}, {within}"));
            self.guard(&ok, TrapKind::BoundsCheck);
            return result;
        }
        if builtin == Builtin::NetOption {
            let failed = self.value(format!("icmp slt i64 {result}, 0"));
            let flag = self.value(format!("icmp ult i64 {result}, 2"));
            let ok = self.value(format!("or i1 {failed}, {flag}"));
            self.guard(&ok, TrapKind::BoundsCheck);
            return result;
        }
        let Some(slot) = slot else {
            return result;
        };
        let value = self.read_host_result(&bytes, &slot);
        let arguments = parameter_types.len();
        let result_type = self.ty(&signature.after_arguments(arguments));
        let tuple = self.value(format!(
            "insertvalue {result_type} zeroinitializer, i64 {result}, 0"
        ));
        self.value(format!(
            "insertvalue {result_type} {tuple}, %tz.array {value}, 1"
        ))
    }

    /// The call of a primitive that may wait, with its timeout as the last argument (`%arg` of the builtin). Natively one
    /// function does both, and a timeout of 0 means "try once". On WebAssembly (`--wasm-feature net`) the waiting import is a
    /// JSPI import, which suspends the stack, and a call with a timeout of 0 goes to a plain `try_<name>` import that never
    /// waits. The std `Net` makes no such call since TZ13 removed its async operations, which made them; the branch stays,
    /// so that the code and the imports of a module of `--wasm-feature net` are what they were.
    /// Returns the instruction that gives the status.
    fn waiting_call(
        &mut self,
        name: &str,
        slot: &str,
        arguments: &str,
        types: &str,
        timeout: &str,
    ) -> String {
        let waiting =
            format!("call i64 @tsuzuri_net_{name}(ptr {slot}, {arguments}, i64 {timeout})");
        if !self.globals.wasm {
            return waiting;
        }
        self.intrinsics
            .insert(format!("declare i64 @tsuzuri_net_try_{name}({types})"));
        let immediately = self.value(format!("icmp eq i64 {timeout}, 0"));
        let plain = self.label();
        let suspending = self.label();
        let joined = self.label();
        self.branch(&immediately, &plain, &suspending);
        self.begin(&plain);
        let quick = self.value(format!(
            "call i64 @tsuzuri_net_try_{name}(ptr {slot}, {arguments})"
        ));
        let quick_end = self.block.clone();
        self.instruction(format!("br label %{joined}"));
        self.begin(&suspending);
        let slow = self.value(waiting);
        let slow_end = self.block.clone();
        self.instruction(format!("br label %{joined}"));
        self.begin(&joined);
        format!("phi i64 [ {quick}, %{quick_end} ], [ {slow}, %{slow_end} ]")
    }
}
