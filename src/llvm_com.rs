//! COM vtable lowering (W25): indirect slot calls, `Release` on drop, `Com.clone` (`AddRef`),
//! `Com.cast` (`QueryInterface`), `Com.create` (`CoCreateInstance`), `Com.iid` (`REFIID`),
//! `[out]` interface and `CoTaskMemAlloc` `ZString` `HRESULT` unpacking, and deduplicated
//! 16-byte IID / CLSID constants.

use super::*;

/// `E_POINTER` (`0x80004003` as signed 32-bit `HRESULT`), returned when a COM call succeeds
/// (`hr >= 0`) while leaving a non-nullable `[out]` pointer NULL (W25 spec 4).
const E_POINTER: i32 = -2_147_467_261;

/// Maximum UTF-16 code units before NUL accepted from a `CoTaskMemAlloc` `LPWSTR` (`2^31`, W25 spec 8).
const MAX_COM_ZSTRING_UNITS: u64 = 1u64 << 31;

/// Module-wide COM constants and helper markers accumulated while emitting functions (W25).
#[derive(Default)]
pub(super) struct ComGlobals {
    /// 16-byte IID constants referenced by `Com.cast`, `Com.create`, or `Com.Iid<I>` parameters.
    pub(super) iids: BTreeSet<[u8; 16]>,
    /// 16-byte CLSID constants referenced by `Com.create`.
    pub(super) clsids: BTreeSet<[u8; 16]>,
    /// Whether emitted code calls `@CoCreateInstance` via `Com.create`.
    pub(super) co_create: bool,
    /// Whether emitted code frees `CoTaskMemAlloc` `LPWSTR` buffers via `@tz.com.free_zstring`.
    pub(super) free_zstring: bool,
    /// Counter for `%tz.com.slot.<n>` SSA names (recognized by `with_blocking_externs`).
    pub(super) next_slot_call: usize,
}

impl ComGlobals {
    pub(super) fn is_used(&self) -> bool {
        !self.iids.is_empty()
            || !self.clsids.is_empty()
            || self.co_create
            || self.free_zstring
            || self.next_slot_call > 0
    }

    pub(super) fn merge_from(&mut self, mut other: ComGlobals) {
        self.iids.append(&mut other.iids);
        self.clsids.append(&mut other.clsids);
        self.co_create |= other.co_create;
        self.free_zstring |= other.free_zstring;
        self.next_slot_call = self.next_slot_call.max(other.next_slot_call);
    }
}

/// Global symbol name `@tz.com.iid.<32 lowercase hex>` for 16-byte COM `GUID` `bytes` (W25).
pub fn iid_constant(bytes: &[u8; 16]) -> String {
    format!("@tz.com.iid.{}", crate::com::uuid_bytes_hex(bytes))
}

/// Global symbol name `@tz.com.clsid.<32 lowercase hex>` for 16-byte COM `CLSID` `bytes`.
fn clsid_constant(bytes: &[u8; 16]) -> String {
    format!("@tz.com.clsid.{}", crate::com::uuid_bytes_hex(bytes))
}

fn format_llvm_bytes_16(bytes: &[u8; 16]) -> String {
    let mut text = String::with_capacity(64);
    for &byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut text, "\\{byte:02X}");
    }
    text
}

/// Whether `ir` contains compiler-emitted `ole32` calls (`Com.create` or `Result<ZString, i32>`).
pub fn uses_com_ole32(ir: &str) -> bool {
    ir.contains("@tz.com.clsid.") || ir.contains("@tz.com.free_zstring(")
}

/// Emits deduplicated `@tz.com.iid.*` / `@tz.com.clsid.*` constants and `@tz.com.free_zstring`.
pub(super) fn finish(globals: &mut Globals, module: &CheckedModule, output: &mut String) {
    if globals.com.iids.is_empty() && globals.com.clsids.is_empty() && !globals.com.free_zstring {
        return;
    }
    for bytes in &globals.com.iids {
        let name = iid_constant(bytes);
        let encoded = format_llvm_bytes_16(bytes);
        let _ = writeln!(
            output,
            "{name} = private unnamed_addr constant [16 x i8] c\"{encoded}\", align 4"
        );
    }
    for bytes in &globals.com.clsids {
        let name = clsid_constant(bytes);
        let encoded = format_llvm_bytes_16(bytes);
        let _ = writeln!(
            output,
            "{name} = private unnamed_addr constant [16 x i8] c\"{encoded}\", align 4"
        );
    }
    if globals.com.free_zstring {
        let param_ty = module
            .extern_abis
            .get("CoTaskMemFree")
            .and_then(|sig| sig.parameters.first())
            .and_then(|cty| cty.llvm())
            .unwrap_or("ptr");
        let ret_ty = module
            .extern_abis
            .get("CoTaskMemFree")
            .and_then(|sig| sig.result.llvm())
            .unwrap_or("void");
        let decl = imports::extern_declare(
            module,
            false,
            "",
            "",
            "CoTaskMemFree",
            ret_ty,
            &[param_ty.to_owned()],
        );
        let _ = writeln!(output, "{decl}");
        let call_prefix = if ret_ty == "void" {
            "call void".to_owned()
        } else {
            format!("%unused = call {ret_ty}")
        };
        if param_ty == "ptr" {
            let _ = writeln!(
                output,
                "define internal void @tz.com.free_zstring(ptr %p) nounwind {{\n\
                 entry:\n  {call_prefix} @CoTaskMemFree(ptr %p)\n  ret void\n}}"
            );
        } else {
            let _ = writeln!(
                output,
                "define internal void @tz.com.free_zstring(ptr %p) nounwind {{\n\
                 entry:\n  %raw = ptrtoint ptr %p to {param_ty}\n  {call_prefix} @CoTaskMemFree({param_ty} %raw)\n  ret void\n}}"
            );
        }
    }
    output.push('\n');
}

/// Validates that a WebAssembly build reaches no COM interface, `Com.*` built-in, or COM `extern` (W25 spec 6).
pub(crate) fn validate_com_target(
    module: &CheckedModule,
    reachable: &BTreeSet<usize>,
    wasm: bool,
) -> Result<(), Diagnostic> {
    if !wasm {
        return Ok(());
    }
    let types = module.types();
    let find_com_expr = |root: &TypedExpr| -> Option<Span> {
        let mut stack = vec![root];
        while let Some(expr) = stack.pop() {
            if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &expr.kind
                && instance.builtin.is_com()
            {
                return Some(expr.span);
            }
            if crate::abi::reaches_com(&expr.ty, &types) {
                return Some(expr.span);
            }
            stack.extend(expr.children());
        }
        None
    };
    for &id in reachable {
        let function = &module.functions[id];
        if let TypedExprKind::HostCall(import, _) = &function.body.kind {
            if import.com.is_some()
                || import.com_out.is_some()
                || function
                    .signature
                    .parameters
                    .iter()
                    .chain(std::iter::once(&function.signature.result))
                    .any(|ty| crate::abi::reaches_com(ty, &types))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::AbiNativeOnly,
                    "COM interfaces and 'Com' require a native target; WebAssembly targets do not support COM vtables",
                    function.span,
                ));
            }
            continue;
        }
        for param in &function.parameters {
            if crate::abi::reaches_com(&param.ty, &types) {
                return Err(Diagnostic::of(
                    DiagnosticKind::AbiNativeOnly,
                    "COM interfaces and 'Com' require a native target; WebAssembly targets do not support COM vtables",
                    if param.span == Span::default() {
                        function.span
                    } else {
                        param.span
                    },
                ));
            }
        }
        if let Some(span) = find_com_expr(&function.body) {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "COM interfaces and 'Com' require a native target; WebAssembly targets do not support COM vtables",
                span,
            ));
        }
    }
    Ok(())
}

impl FunctionEmitter<'_, '_> {
    /// Fresh `%tz.com.slot.<n>` SSA register for an indirect COM vtable method call.
    pub(super) fn fresh_com_slot(&mut self) -> String {
        let n = self.globals.com.next_slot_call;
        self.globals.com.next_slot_call += 1;
        // Also bump local SSA counter so local numbering remains monotonic and distinct.
        let _ = self.fresh();
        format!("%tz.com.slot.{n}")
    }

    /// Registers and returns `@tz.com.iid.<hex>` for COM interface type `ty`.
    pub(super) fn com_iid_for_type(&mut self, ty: &Type) -> String {
        let Type::Handle(name, kind) = ty else {
            unreachable!("validated COM interface type: {ty:?}")
        };
        debug_assert!(kind.interface());
        let bytes = self
            .module
            .com
            .iid(name)
            .expect("resolved COM interface has IID");
        self.globals.com.iids.insert(bytes);
        iid_constant(&bytes)
    }

    /// Releases an owned COM interface pointer via vtable slot 2 (`Release`). Moved-out local
    /// slots hold `null` and skip the call.
    pub(super) fn com_release(&mut self, object: &str) {
        let present = self.value(format!("icmp ne ptr {object}, null"));
        let release_block = self.label();
        let done_block = self.label();
        self.branch(&present, &release_block, &done_block);
        self.begin(&release_block);
        let vt = self.value(format!("load ptr, ptr {object}"));
        let sp = self.value(format!("getelementptr inbounds ptr, ptr {vt}, i64 2"));
        let rel_fn = self.value(format!("load ptr, ptr {sp}"));
        let _ = self.value(format!("call i32 {rel_fn}(ptr {object})"));
        self.jump(&done_block);
        self.begin(&done_block);
    }

    /// Lowers `Com.clone`, `Com.cast`, `Com.create`, and `Com.iid` inline at the call site.
    pub(super) fn com_builtin(
        &mut self,
        instance: &BuiltinInstance,
        arguments: &[TypedExpr],
        result: &Type,
    ) -> String {
        match instance.builtin {
            Builtin::ComIid => {
                let _ = self.com_iid_for_type(&instance.types[0]);
                for arg in arguments {
                    let _ = self.expression(arg);
                }
                "zeroinitializer".into()
            }
            Builtin::ComClone => {
                let mut operands = Vec::new();
                let argument = &arguments[0];
                let borrowed = if let TypedExprKind::BorrowOperand(operand) = &argument.kind {
                    self.operand_borrow(argument, operand, &mut operands)
                } else {
                    self.expression(argument)
                };
                let object = self.value(format!("load ptr, ptr {borrowed}"));
                let vt = self.value(format!("load ptr, ptr {object}"));
                let sp = self.value(format!("getelementptr inbounds ptr, ptr {vt}, i64 1"));
                let addref_fn = self.value(format!("load ptr, ptr {sp}"));
                let _ = self.value(format!("call i32 {addref_fn}(ptr {object})"));
                self.release_operands(operands);
                object
            }
            Builtin::ComCast => {
                let mut operands = Vec::new();
                let argument = &arguments[0];
                let borrowed = if let TypedExprKind::BorrowOperand(operand) = &argument.kind {
                    self.operand_borrow(argument, operand, &mut operands)
                } else {
                    self.expression(argument)
                };
                let object = self.value(format!("load ptr, ptr {borrowed}"));
                let iid_const = self.com_iid_for_type(&instance.types[1]);
                let out_slot = self.fresh();
                self.allocas
                    .push(format!("{out_slot} = alloca ptr, align 8"));
                self.instruction(format!("store ptr null, ptr {out_slot}, align 8"));
                let vt = self.value(format!("load ptr, ptr {object}"));
                let qi_fn = self.value(format!("load ptr, ptr {vt}"));
                let hr = self.value(format!(
                    "call i32 {qi_fn}(ptr {object}, ptr {iid_const}, ptr {out_slot})"
                ));
                self.release_operands(operands);
                self.com_finish_out_result(
                    crate::com::ComOutKind::Interface,
                    result,
                    &hr,
                    &out_slot,
                )
            }
            Builtin::ComCreate => {
                let clsid_str = crate::check::constant_string(&arguments[0], &self.module.statics)
                    .expect("validate_com_builtins checked Com.create CLSID");
                let clsid_bytes =
                    crate::com::parse_uuid(&clsid_str).expect("validate_com_builtins checked UUID");
                self.globals.com.clsids.insert(clsid_bytes);
                self.globals.com.co_create = true;
                let clsid_const = clsid_constant(&clsid_bytes);
                let ctx_val = self.expression(&arguments[1]);
                let iid_const = self.com_iid_for_type(&instance.types[0]);
                let out_slot = self.fresh();
                self.allocas
                    .push(format!("{out_slot} = alloca ptr, align 8"));
                self.instruction(format!("store ptr null, ptr {out_slot}, align 8"));

                let default_params = [
                    "ptr".to_owned(),
                    "ptr".to_owned(),
                    "i32".to_owned(),
                    "ptr".to_owned(),
                    "ptr".to_owned(),
                ];
                let (decl_params, decl_ret) =
                    if let Some(canonical) = self.module.extern_abis.get("CoCreateInstance") {
                        let params: Vec<String> = canonical
                            .parameters
                            .iter()
                            .map(|p| p.llvm().unwrap_or("ptr").to_owned())
                            .collect();
                        let ret = canonical.result.llvm().unwrap_or("i32").to_owned();
                        (params, ret)
                    } else {
                        (default_params.to_vec(), "i32".to_owned())
                    };
                self.intrinsics.insert(imports::extern_declare(
                    self.module,
                    false,
                    "",
                    "",
                    "CoCreateInstance",
                    &decl_ret,
                    &decl_params,
                ));
                let raw_args = [
                    ("ptr", clsid_const),
                    ("ptr", "null".to_owned()),
                    ("i32", ctx_val),
                    ("ptr", iid_const),
                    ("ptr", out_slot.clone()),
                ];
                let mut call_args = Vec::with_capacity(5);
                for ((actual_ty, val), target_ty) in raw_args.into_iter().zip(&decl_params) {
                    if actual_ty == target_ty {
                        call_args.push(format!("{actual_ty} {val}"));
                    } else if val == "null" {
                        call_args.push(format!("{target_ty} 0"));
                    } else {
                        let casted = self.value(format!("ptrtoint ptr {val} to {target_ty}"));
                        call_args.push(format!("{target_ty} {casted}"));
                    }
                }
                let hr_raw = self.value(format!(
                    "call {decl_ret} @CoCreateInstance({})",
                    call_args.join(", ")
                ));
                let hr = if decl_ret == "i32" {
                    hr_raw
                } else {
                    self.value(format!("trunc {decl_ret} {hr_raw} to i32"))
                };
                self.com_finish_out_result(
                    crate::com::ComOutKind::Interface,
                    result,
                    &hr,
                    &out_slot,
                )
            }
            _ => unreachable!("not a Com built-in"),
        }
    }

    /// Unpacks `(hr, *out_slot)` into `Result<J, i32>`, `Result<Maybe<J>, i32>`, or
    /// `Result<ZString, i32>` according to W25 specs 4 and 8.
    pub(super) fn com_finish_out_result(
        &mut self,
        kind: crate::com::ComOutKind,
        result_ty: &Type,
        hr: &str,
        out_slot: &str,
    ) -> String {
        let Type::Union(id, arguments) = result_ty else {
            unreachable!("COM out-result is Result<..., i32>")
        };
        let ok_case = self.module.unions[*id]
            .cases
            .iter()
            .position(|(name, _)| name == "Ok")
            .expect("Result has Ok");
        let err_case = self.module.unions[*id]
            .cases
            .iter()
            .position(|(name, _)| name == "Error")
            .expect("Result has Error");
        let ok_ty = &arguments[0];

        let err_block = self.label();
        let nonneg_block = self.label();
        let null_block = self.label();
        let nonnull_block = self.label();
        let done_block = self.label();

        let failed = self.value(format!("icmp slt i32 {hr}, 0"));
        self.branch(&failed, &err_block, &nonneg_block);

        // `hr < 0`: never read or release `*out_slot` (W25 spec 4).
        self.begin(&err_block);
        let err_val =
            self.construct_value(result_ty, err_case, Some((hr.to_owned(), "i32".into())));
        let from_err = self.block.clone();
        self.jump(&done_block);

        self.begin(&nonneg_block);
        let raw = self.value(format!("load ptr, ptr {out_slot}, align 8"));
        let is_null = self.value(format!("icmp eq ptr {raw}, null"));
        self.branch(&is_null, &null_block, &nonnull_block);

        // `hr >= 0` and `*out == NULL`.
        self.begin(&null_block);
        let null_val = match kind {
            crate::com::ComOutKind::Interface | crate::com::ComOutKind::ZString => self
                .construct_value(
                    result_ty,
                    err_case,
                    Some((E_POINTER.to_string(), "i32".into())),
                ),
            crate::com::ComOutKind::NullableInterface => {
                let none_val = self.nullable_from_c(ok_ty, "null");
                let ok_llvm = self.ty(ok_ty);
                self.construct_value(result_ty, ok_case, Some((none_val, ok_llvm)))
            }
        };
        let from_null = self.block.clone();
        self.jump(&done_block);

        // `hr >= 0` and `*out != NULL`.
        self.begin(&nonnull_block);
        let ok_val = match kind {
            crate::com::ComOutKind::Interface => {
                let addr = self.value(format!("ptrtoint ptr {raw} to i64"));
                let low = self.value(format!("and i64 {addr}, 7"));
                let aligned = self.value(format!("icmp eq i64 {low}, 0"));
                self.guard(&aligned, TrapKind::BoundsCheck);
                self.construct_value(result_ty, ok_case, Some((raw, "ptr".into())))
            }
            crate::com::ComOutKind::NullableInterface => {
                let addr = self.value(format!("ptrtoint ptr {raw} to i64"));
                let low = self.value(format!("and i64 {addr}, 7"));
                let aligned = self.value(format!("icmp eq i64 {low}, 0"));
                self.guard(&aligned, TrapKind::BoundsCheck);
                let some_val = self.nullable_from_c(ok_ty, &raw);
                let ok_llvm = self.ty(ok_ty);
                self.construct_value(result_ty, ok_case, Some((some_val, ok_llvm)))
            }
            crate::com::ComOutKind::ZString => {
                let zstr = self.com_read_zstring(&raw, ok_ty);
                let zstr_llvm = self.ty(ok_ty);
                self.construct_value(result_ty, ok_case, Some((zstr, zstr_llvm)))
            }
        };
        let from_nonnull = self.block.clone();
        self.jump(&done_block);

        self.begin(&done_block);
        let result_llvm = self.ty(result_ty);
        self.value(format!(
            "phi {result_llvm} [ {err_val}, %{from_err} ], [ {null_val}, %{from_null} ], [ {ok_val}, %{from_nonnull} ]"
        ))
    }

    /// Copies a `CoTaskMemAlloc`-allocated `LPWSTR` up to its first NUL into an owned `ZString`
    /// and frees the host buffer with `CoTaskMemFree` (W25 Phase 2, spec 8).
    fn com_read_zstring(&mut self, raw: &str, zstring_ty: &Type) -> String {
        self.globals.com.free_zstring = true;
        self.intrinsics.insert(
            "declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg)"
                .into(),
        );
        let idx_slot = self.fresh();
        self.allocas
            .push(format!("{idx_slot} = alloca i64, align 8"));
        self.instruction(format!("store i64 0, ptr {idx_slot}, align 8"));

        let scan_block = self.label();
        let check_unit_block = self.label();
        let too_long_block = self.label();
        let next_block = self.label();
        let copy_block = self.label();
        self.jump(&scan_block);

        self.begin(&scan_block);
        let idx = self.value(format!("load i64, ptr {idx_slot}, align 8"));
        let within = self.value(format!("icmp ult i64 {idx}, {MAX_COM_ZSTRING_UNITS}"));
        self.branch(&within, &check_unit_block, &too_long_block);

        self.begin(&too_long_block);
        self.instruction(format!("call void @tz.com.free_zstring(ptr {raw})"));
        self.emit_trap(TrapKind::AllocationSize);
        self.instruction("unreachable");

        self.begin(&check_unit_block);
        let unit_ptr = self.value(format!("getelementptr inbounds i16, ptr {raw}, i64 {idx}"));
        let unit = self.value(format!("load i16, ptr {unit_ptr}, align 1"));
        let is_nul = self.value(format!("icmp eq i16 {unit}, 0"));
        self.branch(&is_nul, &copy_block, &next_block);

        self.begin(&next_block);
        let next_idx = self.value(format!("add nuw nsw i64 {idx}, 1"));
        self.instruction(format!("store i64 {next_idx}, ptr {idx_slot}, align 8"));
        self.jump(&scan_block);

        self.begin(&copy_block);
        let total_units = self.value(format!("add nuw nsw i64 {idx}, 1"));
        let bytes = self.value(format!("shl nuw nsw i64 {total_units}, 1"));
        let buf = self.value(format!("call ptr @tz.alloc(i64 {bytes})"));
        self.instruction(format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {buf}, ptr {raw}, i64 {bytes}, i1 false)"
        ));
        self.instruction(format!("call void @tz.com.free_zstring(ptr {raw})"));
        let arr0 = self.value(format!(
            "insertvalue %tz.array zeroinitializer, ptr {buf}, 0"
        ));
        let arr = self.value(format!(
            "insertvalue %tz.array {arr0}, i64 {total_units}, 1"
        ));
        let zstr_llvm = self.ty(zstring_ty);
        self.value(format!(
            "insertvalue {zstr_llvm} zeroinitializer, %tz.array {arr}, 0"
        ))
    }
}
