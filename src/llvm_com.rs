//! COM vtable lowering (W25): indirect slot calls, `Release` on drop, `Com.clone` (`AddRef`),
//! `Com.cast` (`QueryInterface`), `Com.create` (`CoCreateInstance`), `Com.iid` (`REFIID`),
//! `[out]` interface and `CoTaskMemAlloc` `ZString` `HRESULT` unpacking, and deduplicated
//! 16-byte IID / CLSID constants.

use super::*;

/// `E_POINTER` (`0x80004003` as signed 32-bit `HRESULT`), returned when a COM call succeeds
/// (`hr >= 0`) while leaving a non-nullable `[out]` pointer NULL (W25 spec 4), or when a caller
/// passes NULL to a non-nullable COM object method parameter (W26 spec 3).
const E_POINTER: i32 = -2_147_467_261;

/// `E_NOINTERFACE` (`0x80004002` as signed 32-bit `HRESULT`, W26 spec 5).
const E_NOINTERFACE: i32 = -2_147_467_262;

/// W26 spec 6: standard COM `HRESULT` values for `Anchor.Error` variants.
const RPC_E_DISCONNECTED: i32 = -2_147_417_848; // 0x80010108 (Stale)
const E_UNEXPECTED: i32 = -2_147_418_113; // 0x8000FFFF (WrongType)
const RPC_E_WRONG_THREAD: i32 = -2_147_417_842; // 0x8001010E (WrongThread)
const E_ILLEGAL_METHOD_CALL: i32 = -2_147_483_634; // 0x8000000E (Busy)

/// Maximum UTF-16 code units before NUL accepted from a `CoTaskMemAlloc` `LPWSTR` (`2^31`, W25 spec 8).
const MAX_COM_ZSTRING_UNITS: u64 = 1u64 << 31;

/// Module-wide COM constants and helper markers accumulated while emitting functions (W25/W26).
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
    /// W26: COM object classes reached by `Com.object`, keyed by deterministic length-prefixed
    /// class name -> ordered qualified interface names `[I0, ..., I_{k-1}]`.
    pub(super) classes: BTreeMap<String, Vec<String>>,
}

impl ComGlobals {
    pub(super) fn is_used(&self) -> bool {
        !self.iids.is_empty()
            || !self.clsids.is_empty()
            || self.co_create
            || self.free_zstring
            || self.next_slot_call > 0
            || !self.classes.is_empty()
    }

    pub(super) fn merge_from(&mut self, mut other: ComGlobals) {
        self.iids.append(&mut other.iids);
        self.clsids.append(&mut other.clsids);
        self.co_create |= other.co_create;
        self.free_zstring |= other.free_zstring;
        self.next_slot_call = self.next_slot_call.max(other.next_slot_call);
        self.classes.append(&mut other.classes);
    }
}

/// W26: deterministic length-prefixed class identifier for a `Com.object` interface list.
fn com_class_name(interfaces: &[String]) -> String {
    let mut out = String::new();
    for (idx, name) in interfaces.iter().enumerate() {
        if idx > 0 {
            out.push_str("__");
        }
        use std::fmt::Write;
        let _ = write!(out, "{}_", name.len());
        for b in name.bytes() {
            if b.is_ascii_alphanumeric() {
                out.push(b as char);
            } else {
                let _ = write!(out, "_{b:02x}");
            }
        }
    }
    out
}

fn com_add_ref_symbol(k: usize, j: usize) -> String {
    if k == 1 && j == 0 {
        "@tz.com.object_add_ref".to_owned()
    } else {
        format!("@tz.com.add_ref.{k}.{j}")
    }
}

fn com_release_symbol(k: usize, j: usize) -> String {
    if k == 1 && j == 0 {
        "@tz.com.object_release".to_owned()
    } else {
        format!("@tz.com.release.{k}.{j}")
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

/// Emits deduplicated `@tz.com.iid.*` / `@tz.com.clsid.*` constants, `@tz.com.free_zstring`,
/// and W26 COM object vtables, `IUnknown` helpers, and method thunks.
pub(super) fn finish(globals: &mut Globals, module: &CheckedModule, output: &mut String) {
    if globals.com.iids.is_empty()
        && globals.com.clsids.is_empty()
        && !globals.com.free_zstring
        && globals.com.classes.is_empty()
    {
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
    if !globals.com.classes.is_empty() {
        emit_com_object_classes(&globals.com.classes, module, output);
    }
    output.push('\n');
}

/// W26: emits `AddRef`/`Release`/`QueryInterface`, method thunks, and constant vtables for every
/// COM object class reached by `Com.object`, in deterministic `BTreeMap` order.
fn emit_com_object_classes(
    classes: &BTreeMap<String, Vec<String>>,
    module: &CheckedModule,
    output: &mut String,
) {
    let types_ctx = module.types();
    let platform = crate::target::current_platform();
    let _ = writeln!(output, "declare ptr @malloc(i64)");
    let _ = writeln!(output, "declare void @free(ptr)");
    let _ = writeln!(output, "declare void @llvm.trap()");

    let mut add_release_shapes: BTreeSet<(usize, usize)> = BTreeSet::new();
    for ifaces in classes.values() {
        let k = ifaces.len();
        for j in 0..k {
            add_release_shapes.insert((k, j));
        }
    }
    for (k, j) in add_release_shapes {
        let refcount_off = 8 * k;
        let adjust_bytes = -(8 * (j as i64));
        let add_sym = com_add_ref_symbol(k, j);
        let rel_sym = com_release_symbol(k, j);
        let base_expr = if j == 0 {
            "%this".to_owned()
        } else {
            "%base".to_owned()
        };
        let adjust_ir = if j == 0 {
            String::new()
        } else {
            format!("  %base = getelementptr inbounds i8, ptr %this, i64 {adjust_bytes}\n")
        };
        let _ = write!(
            output,
            "define internal i32 {add_sym}(ptr %this) nounwind {{\n\
             entry:\n\
             {adjust_ir}\
               %rc_ptr = getelementptr inbounds i8, ptr {base_expr}, i64 {refcount_off}\n\
               %old = atomicrmw add ptr %rc_ptr, i32 1 monotonic, align 4\n\
               %overflow = icmp uge i32 %old, 2147483647\n\
               br i1 %overflow, label %trap, label %ok\n\
             trap:\n\
               call void @llvm.trap()\n\
               unreachable\n\
             ok:\n\
               %next = add i32 %old, 1\n\
               ret i32 %next\n\
             }}\n\
             define internal i32 {rel_sym}(ptr %this) nounwind {{\n\
             entry:\n\
             {adjust_ir}\
               %rc_ptr = getelementptr inbounds i8, ptr {base_expr}, i64 {refcount_off}\n\
               %old = atomicrmw sub ptr %rc_ptr, i32 1 acq_rel, align 4\n\
               %next = sub i32 %old, 1\n\
               %zero = icmp eq i32 %next, 0\n\
               br i1 %zero, label %drop, label %done\n\
             drop:\n\
               call void @free(ptr {base_expr})\n\
               ret i32 0\n\
             done:\n\
               ret i32 %next\n\
             }}\n"
        );
    }

    let mut needs_memcpy = false;
    let mut classes_ir = String::new();
    for (class, ifaces) in classes {
        let k = ifaces.len();
        let token_off = 8 * k + 8;
        let fns_base_off = 8 * k + 16;

        // Build IID match list: `IUnknown` always returns interface 0 (COM identity rule, W26 spec 7).
        let mut iid_targets: Vec<([u8; 16], usize)> = Vec::new();
        let mut seen_iids: BTreeSet<[u8; 16]> = BTreeSet::new();
        seen_iids.insert(crate::com::IID_IUNKNOWN);
        iid_targets.push((crate::com::IID_IUNKNOWN, 0));
        for (target_j, iface_name) in ifaces.iter().enumerate() {
            for ancestor in module.com.ancestors(iface_name) {
                if let Some(bytes) = module.com.iid(&ancestor)
                    && seen_iids.insert(bytes)
                {
                    iid_targets.push((bytes, target_j));
                }
            }
        }

        // Compute flat function-pointer offset per `(j, slot_name)`.
        let mut fn_offsets: Vec<BTreeMap<String, usize>> = Vec::with_capacity(k);
        let mut next_fn_idx = 0usize;
        for iface_name in ifaces {
            let mut map = BTreeMap::new();
            for slot in &module.com.interfaces[iface_name].slots {
                map.insert(slot.name.clone(), fns_base_off + 8 * next_fn_idx);
                next_fn_idx += 1;
            }
            fn_offsets.push(map);
        }

        let base_add_ref = com_add_ref_symbol(k, 0);
        for (j, iface_name) in ifaces.iter().enumerate() {
            let info = &module.com.interfaces[iface_name];
            let qi_sym = format!("@tz.com.qi.{class}.{j}");
            let add_sym = com_add_ref_symbol(k, j);
            let rel_sym = com_release_symbol(k, j);
            let adjust_bytes = -(8 * (j as i64));
            let base_expr = if j == 0 { "%this" } else { "%base" };
            let adjust_ir = if j == 0 {
                String::new()
            } else {
                format!("  %base = getelementptr inbounds i8, ptr %this, i64 {adjust_bytes}\n")
            };

            // QueryInterface for interface `j`.
            let _ = write!(
                classes_ir,
                "define internal i32 {qi_sym}(ptr %this, ptr %riid, ptr %ppv) nounwind {{\n\
                 entry:\n\
                   %ppv_null = icmp eq ptr %ppv, null\n\
                   br i1 %ppv_null, label %bad_ptr, label %zero_out\n\
                 bad_ptr:\n\
                   ret i32 {E_POINTER}\n\
                 zero_out:\n\
                   store ptr null, ptr %ppv, align 8\n\
                   %riid_null = icmp eq ptr %riid, null\n\
                   br i1 %riid_null, label %bad_ptr, label %load_iid\n\
                 load_iid:\n\
                 {adjust_ir}\
                   %r0 = load i64, ptr %riid, align 1\n\
                   %riid_hi = getelementptr inbounds i8, ptr %riid, i64 8\n\
                   %r1 = load i64, ptr %riid_hi, align 1\n\
                   br label %chk0\n"
            );
            for (idx, (bytes, target_j)) in iid_targets.iter().enumerate() {
                let lo = u64::from_le_bytes(bytes[0..8].try_into().unwrap()) as i64;
                let hi = u64::from_le_bytes(bytes[8..16].try_into().unwrap()) as i64;
                let next_lbl = if idx + 1 < iid_targets.len() {
                    format!("chk{}", idx + 1)
                } else {
                    "no_iface".to_owned()
                };
                let target_off = 8 * (*target_j);
                let out_ptr_ir = if target_off == 0 {
                    format!("  store ptr {base_expr}, ptr %ppv, align 8\n")
                } else {
                    format!(
                        "  %out_{idx} = getelementptr inbounds i8, ptr {base_expr}, i64 {target_off}\n  store ptr %out_{idx}, ptr %ppv, align 8\n"
                    )
                };
                let _ = write!(
                    classes_ir,
                    "chk{idx}:\n\
                       %lo_{idx} = icmp eq i64 %r0, {lo}\n\
                       %hi_{idx} = icmp eq i64 %r1, {hi}\n\
                       %eq_{idx} = and i1 %lo_{idx}, %hi_{idx}\n\
                       br i1 %eq_{idx}, label %hit{idx}, label %{next_lbl}\n\
                     hit{idx}:\n\
                       %_rc_{idx} = call i32 {base_add_ref}(ptr {base_expr})\n\
                     {out_ptr_ir}\
                       ret i32 0\n"
                );
            }
            let _ = write!(classes_ir, "no_iface:\n  ret i32 {E_NOINTERFACE}\n}}\n");

            // Emit one thunk per slot (looking up function-pointer offset by method name).
            let mut vtable_entries: Vec<String> = Vec::with_capacity(3 + info.slots.len());
            vtable_entries.push(format!("ptr {qi_sym}"));
            vtable_entries.push(format!("ptr {add_sym}"));
            vtable_entries.push(format!("ptr {rel_sym}"));

            for slot in &info.slots {
                let thunk_sym = format!("@tz.com.thunk.{class}.{j}.{}", slot.name);
                let fn_off = fn_offsets[j][&slot.name];
                vtable_entries.push(format!("ptr {thunk_sym}"));

                let is_hresult = slot.result_type == Type::I32 || slot.com_out.is_some();
                // W25 Phase 3: a COM interface method returning a `@c_layout` record takes
                // `(ptr %this, ptr %ret, ...)` and returns `ptr %ret` (MSVC C++ member-function
                // struct-return convention, independent of record size and platform).
                let com_record_result = slot.com_out.is_none()
                    && crate::abi::c_layout_record(&slot.result_type, &types_ctx);
                let res_layout = com_record_result.then(|| {
                    byvalue::CLayoutLeaves::of(&slot.result_type, module)
                        .expect("COM by-value record has C layout")
                });
                let res_class = res_layout.as_ref().map(|layout| {
                    byvalue::classify(layout, platform, true)
                        .expect("COM by-value result classified")
                });

                let mut thunk_params: Vec<String> = Vec::new();
                let mut call_args: Vec<String> = Vec::new();
                let mut null_checks: Vec<(String, Option<String>)> = Vec::new();
                let mut prep_ir = String::new();
                let mut marshal_ir = String::new();

                // Whole-signature by-value classification for BOTH the COM thunk signature
                // `(this, [ret], params..., [com_out])` and the `@tz.callback.*` wrapper signature
                // `([sret], this, token, params..., [com_out])` so System V register exhaustion is
                // handled accurately on each side and converted in the thunk when they differ.
                let mut param_layouts: BTreeMap<usize, byvalue::CLayoutLeaves> = BTreeMap::new();
                for (pidx, pty) in slot.param_types.iter().enumerate() {
                    if crate::abi::c_layout_record(pty, &types_ctx) {
                        param_layouts.insert(
                            pidx,
                            byvalue::CLayoutLeaves::of(pty, module)
                                .expect("COM by-value parameter has C layout"),
                        );
                    }
                }
                let mut thunk_bv_classes: BTreeMap<usize, byvalue::ByValue> = BTreeMap::new();
                let mut wrapper_bv_classes: BTreeMap<usize, byvalue::ByValue> = BTreeMap::new();
                if !param_layouts.is_empty() {
                    let mut thunk_positions: Vec<byvalue::Position<'_>> =
                        vec![byvalue::Position::Integer];
                    if com_record_result {
                        thunk_positions.push(byvalue::Position::Integer);
                    }
                    let mut wrapper_positions: Vec<byvalue::Position<'_>> =
                        vec![byvalue::Position::Integer, byvalue::Position::Integer];
                    let mut bv_indices: Vec<usize> = Vec::new();
                    for (pidx, pty) in slot.param_types.iter().enumerate() {
                        let count_kind = slot
                            .counts
                            .iter()
                            .find_map(|(pos, len)| (*pos == pidx + 1).then_some(*len));
                        let is_buf = crate::abi::extern_buffer_parameter(pty, &types_ctx).is_some()
                            || crate::abi::c_layout_array_buffer(pty, &types_ctx).is_some();
                        if is_buf {
                            thunk_positions.push(byvalue::Position::Integer);
                            if count_kind != Some(crate::syntax::CountLength::None) {
                                thunk_positions.push(byvalue::Position::Integer);
                            }
                            wrapper_positions.push(byvalue::Position::Integer);
                            wrapper_positions.push(byvalue::Position::Integer);
                        } else if let Some(layout) = param_layouts.get(&pidx) {
                            thunk_positions.push(byvalue::Position::Record(layout));
                            wrapper_positions.push(byvalue::Position::Record(layout));
                            bv_indices.push(pidx);
                        } else if matches!(pty, Type::Binary(32 | 64)) {
                            thunk_positions.push(byvalue::Position::Sse);
                            wrapper_positions.push(byvalue::Position::Sse);
                        } else {
                            thunk_positions.push(byvalue::Position::Integer);
                            wrapper_positions.push(byvalue::Position::Integer);
                        }
                    }
                    if slot.com_out.is_some() {
                        thunk_positions.push(byvalue::Position::Integer);
                        wrapper_positions.push(byvalue::Position::Integer);
                    }
                    let t_classes = byvalue::classify_call(&thunk_positions, None, platform)
                        .expect("COM thunk by-value parameters classified");
                    let w_classes =
                        byvalue::classify_call(&wrapper_positions, res_layout.as_ref(), platform)
                            .expect("COM callback wrapper by-value parameters classified");
                    for ((pidx, tc), wc) in bv_indices.into_iter().zip(t_classes).zip(w_classes) {
                        thunk_bv_classes.insert(pidx, tc);
                        wrapper_bv_classes.insert(pidx, wc);
                    }
                }

                if com_record_result {
                    thunk_params.push("ptr %this".into());
                    thunk_params.push("ptr %ret".into());
                    if let (Some(layout), Some(byvalue::ByValue::Memory)) =
                        (&res_layout, &res_class)
                    {
                        // Callback wrapper `@tz.callback.<impl>` is a free C function: `sret` is arg 0.
                        call_args
                            .push(format!("{} %ret", byvalue::ByValue::sret_parameter(layout)));
                    }
                    call_args.push("ptr %this".into());
                    call_args.push("i64 %token".into());
                } else {
                    thunk_params.push("ptr %this".into());
                    call_args.push("ptr %this".into());
                    call_args.push("i64 %token".into());
                }

                for (pidx, pty) in slot.param_types.iter().enumerate() {
                    let count_kind = slot
                        .counts
                        .iter()
                        .find_map(|(pos, len)| (*pos == pidx + 1).then_some(*len));
                    let is_buf = crate::abi::extern_buffer_parameter(pty, &types_ctx).is_some()
                        || crate::abi::c_layout_array_buffer(pty, &types_ctx).is_some();
                    if is_buf {
                        let ptr_name = format!("%p{pidx}_ptr");
                        thunk_params.push(format!("ptr {ptr_name}"));
                        let len_i64 = match count_kind {
                            Some(crate::syntax::CountLength::None) => "0".to_owned(),
                            Some(crate::syntax::CountLength::I32) => {
                                let raw = format!("%p{pidx}_len");
                                thunk_params.push(format!("i32 {raw}"));
                                let ext = format!("%p{pidx}_len64");
                                let _ = writeln!(prep_ir, "  {ext} = sext i32 {raw} to i64");
                                ext
                            }
                            Some(crate::syntax::CountLength::I32U) => {
                                let raw = format!("%p{pidx}_len");
                                thunk_params.push(format!("i32 {raw}"));
                                let ext = format!("%p{pidx}_len64");
                                let _ = writeln!(prep_ir, "  {ext} = zext i32 {raw} to i64");
                                ext
                            }
                            Some(
                                crate::syntax::CountLength::I64 | crate::syntax::CountLength::I64U,
                            )
                            | Option::None => {
                                let raw = format!("%p{pidx}_len");
                                thunk_params.push(format!("i64 {raw}"));
                                raw
                            }
                        };
                        if is_hresult {
                            // NULL buffer with nonzero length (or negative signed length) -> E_POINTER.
                            null_checks.push((ptr_name.clone(), Some(len_i64.clone())));
                        }
                        call_args.push(format!("ptr {ptr_name}"));
                        call_args.push(format!("i64 {len_i64}"));
                        continue;
                    }
                    if crate::abi::c_layout_record(pty, &types_ctx) {
                        let layout = &param_layouts[&pidx];
                        let t_class = &thunk_bv_classes[&pidx];
                        let w_class = &wrapper_bv_classes[&pidx];
                        let t_arg_tys = t_class.argument_types(layout, platform);
                        let mut t_names = Vec::with_capacity(t_arg_tys.len());
                        for (sub_idx, arg_ty) in t_arg_tys.iter().enumerate() {
                            let pname = if t_arg_tys.len() == 1 {
                                format!("%p{pidx}")
                            } else {
                                format!("%p{pidx}_{sub_idx}")
                            };
                            thunk_params.push(format!("{arg_ty} {pname}"));
                            if *t_class == byvalue::ByValue::Memory && is_hresult && arg_ty == "ptr"
                            {
                                null_checks.push((pname.clone(), None));
                            }
                            t_names.push(pname);
                        }
                        if t_class == w_class {
                            for (arg_ty, pname) in t_arg_tys.iter().zip(&t_names) {
                                call_args.push(format!("{arg_ty} {pname}"));
                            }
                        } else {
                            // Thunk and wrapper classify this record differently (e.g. System V
                            // register exhaustion shifted by the wrapper's extra `i64 %token`):
                            // materialize into a local buffer and re-encode for the wrapper.
                            let storage = t_class.storage(layout).max(w_class.storage(layout));
                            let buf = format!("%rebuf_{pidx}");
                            let _ =
                                writeln!(prep_ir, "  {buf} = alloca [{storage} x i8], align 16");
                            match t_class {
                                byvalue::ByValue::Memory => {
                                    needs_memcpy = true;
                                    let _ = writeln!(
                                        marshal_ir,
                                        "  call void @llvm.memcpy.p0.p0.i64(ptr {buf}, ptr {}, i64 {}, i1 false)",
                                        t_names[0], layout.size
                                    );
                                }
                                byvalue::ByValue::Integer(bits) => {
                                    let _ = writeln!(
                                        marshal_ir,
                                        "  store i{bits} {}, ptr {buf}, align 8",
                                        t_names[0]
                                    );
                                }
                                byvalue::ByValue::IntegerPair => {
                                    let _ = writeln!(
                                        marshal_ir,
                                        "  store [2 x i64] {}, ptr {buf}, align 8",
                                        t_names[0]
                                    );
                                }
                                byvalue::ByValue::Floats { double, count, .. } => {
                                    let elem = if *double { "double" } else { "float" };
                                    let _ = writeln!(
                                        marshal_ir,
                                        "  store [{count} x {elem}] {}, ptr {buf}, align 8",
                                        t_names[0]
                                    );
                                }
                                byvalue::ByValue::Eightbytes(parts) => {
                                    for (k, (part, pname)) in parts.iter().zip(&t_names).enumerate()
                                    {
                                        let dst = if k == 0 {
                                            buf.clone()
                                        } else {
                                            let d = format!("%rd_{pidx}_{k}");
                                            let _ = writeln!(
                                                marshal_ir,
                                                "  {d} = getelementptr inbounds i8, ptr {buf}, i64 {}",
                                                k * 8
                                            );
                                            d
                                        };
                                        let _ = writeln!(
                                            marshal_ir,
                                            "  store {} {pname}, ptr {dst}, align 8",
                                            part.ty()
                                        );
                                    }
                                }
                            }
                            let w_arg_tys = w_class.argument_types(layout, platform);
                            match w_class {
                                byvalue::ByValue::Memory => {
                                    call_args.push(format!("{} {buf}", w_arg_tys[0]));
                                }
                                byvalue::ByValue::Integer(bits) => {
                                    let rv = format!("%rv_{pidx}");
                                    let _ = writeln!(
                                        marshal_ir,
                                        "  {rv} = load i{bits}, ptr {buf}, align 8"
                                    );
                                    call_args.push(format!("i{bits} {rv}"));
                                }
                                byvalue::ByValue::IntegerPair => {
                                    let rv = format!("%rv_{pidx}");
                                    let _ = writeln!(
                                        marshal_ir,
                                        "  {rv} = load [2 x i64], ptr {buf}, align 8"
                                    );
                                    call_args.push(format!("[2 x i64] {rv}"));
                                }
                                byvalue::ByValue::Floats { .. } => {
                                    let plain = w_arg_tys[0]
                                        .split(" alignstack")
                                        .next()
                                        .unwrap_or(&w_arg_tys[0]);
                                    let rv = format!("%rv_{pidx}");
                                    let _ = writeln!(
                                        marshal_ir,
                                        "  {rv} = load {plain}, ptr {buf}, align 8"
                                    );
                                    call_args.push(format!("{} {rv}", w_arg_tys[0]));
                                }
                                byvalue::ByValue::Eightbytes(parts) => {
                                    for (k, part) in parts.iter().enumerate() {
                                        let src = if k == 0 {
                                            buf.clone()
                                        } else {
                                            let s = format!("%rs_{pidx}_{k}");
                                            let _ = writeln!(
                                                marshal_ir,
                                                "  {s} = getelementptr inbounds i8, ptr {buf}, i64 {}",
                                                k * 8
                                            );
                                            s
                                        };
                                        let rv = format!("%rv_{pidx}_{k}");
                                        let pty_str = part.ty();
                                        let _ = writeln!(
                                            marshal_ir,
                                            "  {rv} = load {pty_str}, ptr {src}, align 8"
                                        );
                                        call_args.push(format!("{pty_str} {rv}"));
                                    }
                                }
                            }
                        }
                        continue;
                    }
                    let pname = format!("%p{pidx}");
                    if matches!(pty, Type::Reference(_, _)) {
                        thunk_params.push(format!("ptr {pname}"));
                        if is_hresult {
                            null_checks.push((pname.clone(), None));
                        }
                        call_args.push(format!("ptr {pname}"));
                    } else if crate::abi::nullable(pty, &types_ctx).is_some() {
                        thunk_params.push(format!("ptr {pname}"));
                        call_args.push(format!("ptr {pname}"));
                    } else {
                        let aty = abi_type(pty);
                        thunk_params.push(format!("{aty} {pname}"));
                        call_args.push(format!("{aty} {pname}"));
                    }
                }

                if slot.com_out.is_some() {
                    thunk_params.push("ptr %com_out".into());
                    call_args.push("ptr %com_out".into());
                    null_checks.push(("%com_out".into(), None));
                }

                let thunk_ret_ty = if slot.com_out.is_some() {
                    "i32".to_owned()
                } else if com_record_result {
                    "ptr".to_owned()
                } else if slot.result_type == Type::Unit {
                    "void".to_owned()
                } else {
                    abi_type(&slot.result_type)
                };
                let fn_ret_ty = if slot.com_out.is_some() {
                    "i32".to_owned()
                } else if let Some(class) = &res_class {
                    class.result_type()
                } else if slot.result_type == Type::Unit {
                    "void".to_owned()
                } else {
                    abi_type(&slot.result_type)
                };

                let _ = write!(
                    classes_ir,
                    "define internal {thunk_ret_ty} {thunk_sym}({}) nounwind {{\nentry:\n{prep_ir}",
                    thunk_params.join(", ")
                );
                if !null_checks.is_empty() && is_hresult {
                    let _ = writeln!(classes_ir, "  br label %nc0");
                    for (idx, (ptr_name, maybe_len)) in null_checks.iter().enumerate() {
                        let next_lbl = if idx + 1 < null_checks.len() {
                            format!("nc{}", idx + 1)
                        } else {
                            "dispatch".to_owned()
                        };
                        let _ = writeln!(classes_ir, "nc{idx}:");
                        if let Some(len_name) = maybe_len {
                            let _ = write!(
                                classes_ir,
                                "  %n_ptr_{idx} = icmp eq ptr {ptr_name}, null\n\
                                   %n_nz_{idx} = icmp ne i64 {len_name}, 0\n\
                                   %n_neg_{idx} = icmp slt i64 {len_name}, 0\n\
                                   %n_pn_{idx} = and i1 %n_ptr_{idx}, %n_nz_{idx}\n\
                                   %n_bad_{idx} = or i1 %n_pn_{idx}, %n_neg_{idx}\n\
                                   br i1 %n_bad_{idx}, label %ret_ep, label %{next_lbl}\n"
                            );
                        } else {
                            let _ = write!(
                                classes_ir,
                                "  %n_bad_{idx} = icmp eq ptr {ptr_name}, null\n\
                                   br i1 %n_bad_{idx}, label %ret_ep, label %{next_lbl}\n"
                            );
                        }
                    }
                    let _ = write!(classes_ir, "ret_ep:\n  ret i32 {E_POINTER}\ndispatch:\n");
                }
                let _ = write!(
                    classes_ir,
                    "{adjust_ir}\
                     {marshal_ir}\
                       %tok_ptr = getelementptr inbounds i8, ptr {base_expr}, i64 {token_off}\n\
                       %token = load i64, ptr %tok_ptr, align 8\n\
                       %fn_slot = getelementptr inbounds i8, ptr {base_expr}, i64 {fn_off}\n\
                       %fn = load ptr, ptr %fn_slot, align 8\n"
                );
                if com_record_result {
                    let layout = res_layout.as_ref().expect("com_record_result has layout");
                    let class = res_class.as_ref().expect("com_record_result has class");
                    if *class == byvalue::ByValue::Memory {
                        let _ = write!(
                            classes_ir,
                            "  call void %fn({})\n  ret ptr %ret\n}}\n",
                            call_args.join(", ")
                        );
                    } else {
                        needs_memcpy = true;
                        let storage = class.storage(layout);
                        let _ = writeln!(
                            classes_ir,
                            "  %res = call {fn_ret_ty} %fn({})",
                            call_args.join(", ")
                        );
                        let _ = writeln!(classes_ir, "  %tmp = alloca [{storage} x i8], align 8");
                        match class {
                            byvalue::ByValue::Integer(bits) => {
                                let _ =
                                    writeln!(classes_ir, "  store i{bits} %res, ptr %tmp, align 8");
                            }
                            byvalue::ByValue::IntegerPair => {
                                let _ = writeln!(
                                    classes_ir,
                                    "  store [2 x i64] %res, ptr %tmp, align 8"
                                );
                            }
                            byvalue::ByValue::Floats { double, count, .. } => {
                                let elem = if *double { "double" } else { "float" };
                                let step = if *double { 8usize } else { 4usize };
                                for i in 0..usize::from(*count) {
                                    let _ = writeln!(
                                        classes_ir,
                                        "  %f{i} = extractvalue {fn_ret_ty} %res, {i}"
                                    );
                                    let _ = writeln!(
                                        classes_ir,
                                        "  %fp{i} = getelementptr inbounds i8, ptr %tmp, i64 {}",
                                        i * step
                                    );
                                    let _ = writeln!(
                                        classes_ir,
                                        "  store {elem} %f{i}, ptr %fp{i}, align {step}"
                                    );
                                }
                            }
                            byvalue::ByValue::Eightbytes(parts) => {
                                if parts.len() == 1 {
                                    let _ = writeln!(
                                        classes_ir,
                                        "  store {} %res, ptr %tmp, align 8",
                                        parts[0].ty()
                                    );
                                } else {
                                    for (i, part) in parts.iter().enumerate() {
                                        let _ = writeln!(
                                            classes_ir,
                                            "  %e{i} = extractvalue {fn_ret_ty} %res, {i}"
                                        );
                                        let _ = writeln!(
                                            classes_ir,
                                            "  %ep{i} = getelementptr inbounds i8, ptr %tmp, i64 {}",
                                            i * 8
                                        );
                                        let _ = writeln!(
                                            classes_ir,
                                            "  store {} %e{i}, ptr %ep{i}, align 8",
                                            part.ty()
                                        );
                                    }
                                }
                            }
                            byvalue::ByValue::Memory => unreachable!(),
                        }
                        let _ = write!(
                            classes_ir,
                            "  call void @llvm.memcpy.p0.p0.i64(ptr %ret, ptr %tmp, i64 {}, i1 false)\n  ret ptr %ret\n}}\n",
                            layout.size
                        );
                    }
                } else if fn_ret_ty == "void" {
                    let _ = write!(
                        classes_ir,
                        "  call void %fn({})\n  ret void\n}}\n",
                        call_args.join(", ")
                    );
                } else {
                    let _ = write!(
                        classes_ir,
                        "  %res = call {fn_ret_ty} %fn({})\n  ret {fn_ret_ty} %res\n}}\n",
                        call_args.join(", ")
                    );
                }
            }

            let _ = writeln!(
                classes_ir,
                "@tz.com.vtable.{class}.{j} = internal constant [{} x ptr] [{}], align 8",
                vtable_entries.len(),
                vtable_entries.join(", ")
            );
        }
    }

    if needs_memcpy {
        output.push_str(
            "declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)\n",
        );
    }
    output.push_str(&classes_ir);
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
            if matches!(&param.ty, Type::FnPtr(inner) if crate::abi::callback_uses_native_only(inner, &types))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::AbiNativeOnly,
                    "this callback signature requires a native target; WebAssembly callbacks support only scalar, unit, and non-COM handle types",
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
        let mut stack = vec![&function.body];
        while let Some(expr) = stack.pop() {
            if let Type::FnPtr(inner) = &expr.ty
                && crate::abi::callback_uses_native_only(inner, &types)
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::AbiNativeOnly,
                    "this callback signature requires a native target; WebAssembly callbacks support only scalar, unit, and non-COM handle types",
                    expr.span,
                ));
            }
            stack.extend(expr.children());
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
            Builtin::ComAnchorError => {
                let err_val = self.expression(&arguments[0]);
                let tag = self.tag_value(&arguments[0].ty, &err_val);
                let Type::Union(union_id, _) = &arguments[0].ty else {
                    unreachable!("Com.anchor_error takes Anchor.Error");
                };
                let case_index = |name: &str| -> usize {
                    self.module.unions[*union_id]
                        .cases
                        .iter()
                        .position(|(c, _)| c == name)
                        .expect("Anchor.Error variant exists")
                };
                let wt_idx = case_index("WrongType");
                let wth_idx = case_index("WrongThread");
                let busy_idx = case_index("Busy");
                let is_wt = self.value(format!("icmp eq i32 {tag}, {wt_idx}"));
                let is_wth = self.value(format!("icmp eq i32 {tag}, {wth_idx}"));
                let is_busy = self.value(format!("icmp eq i32 {tag}, {busy_idx}"));
                let s1 = self.value(format!(
                    "select i1 {is_wt}, i32 {E_UNEXPECTED}, i32 {RPC_E_DISCONNECTED}"
                ));
                let s2 = self.value(format!(
                    "select i1 {is_wth}, i32 {RPC_E_WRONG_THREAD}, i32 {s1}"
                ));
                self.value(format!(
                    "select i1 {is_busy}, i32 {E_ILLEGAL_METHOD_CALL}, i32 {s2}"
                ))
            }
            Builtin::ComObject => {
                let token_val = self.expression(&arguments[0]);
                let methods_val = self.expression(&arguments[1]);
                let methods_ty = &arguments[1].ty;
                let mut rec_entries: Vec<(Type, usize, String, String)> = Vec::new();
                match methods_ty {
                    Type::Record(id, _) => {
                        let iface = self.module.records[*id]
                            .com_methods_for
                            .clone()
                            .expect("validated Com.object methods record");
                        rec_entries.push((methods_ty.clone(), *id, iface, methods_val));
                    }
                    Type::Tuple(elems) => {
                        let tuple_llvm = self.ty(methods_ty);
                        for (idx, elem_ty) in elems.iter().enumerate() {
                            let Type::Record(id, _) = elem_ty else {
                                unreachable!("validated Com.object tuple element");
                            };
                            let iface = self.module.records[*id]
                                .com_methods_for
                                .clone()
                                .expect("validated Com.object methods record");
                            let elem_val = self
                                .value(format!("extractvalue {tuple_llvm} {methods_val}, {idx}"));
                            rec_entries.push((elem_ty.clone(), *id, iface, elem_val));
                        }
                    }
                    _ => unreachable!("validated Com.object argument"),
                }
                let ifaces: Vec<String> = rec_entries
                    .iter()
                    .map(|(_, _, iface, _)| iface.clone())
                    .collect();
                let class = com_class_name(&ifaces);
                let k = ifaces.len();
                let refcount_off = 8 * k;
                let reserved_off = 8 * k + 4;
                let token_off = 8 * k + 8;
                let fns_base_off = 8 * k + 16;
                let total_slots: usize = ifaces
                    .iter()
                    .map(|i| self.module.com.interfaces[i].slots.len())
                    .sum();
                let total_bytes = fns_base_off + 8 * total_slots;
                self.globals.com.classes.insert(class.clone(), ifaces);
                self.intrinsics.insert("declare ptr @malloc(i64)".into());
                let raw = self.value(format!("call ptr @malloc(i64 {total_bytes})"));
                let nonnull = self.value(format!("icmp ne ptr {raw}, null"));
                self.guard(&nonnull, TrapKind::AllocationSize);

                for j in 0..k {
                    let vt_slot = if j == 0 {
                        raw.clone()
                    } else {
                        self.value(format!(
                            "getelementptr inbounds i8, ptr {raw}, i64 {}",
                            8 * j
                        ))
                    };
                    self.instruction(format!(
                        "store ptr @tz.com.vtable.{class}.{j}, ptr {vt_slot}, align 8"
                    ));
                }
                let rc_ptr = self.value(format!(
                    "getelementptr inbounds i8, ptr {raw}, i64 {refcount_off}"
                ));
                self.instruction(format!("store i32 1, ptr {rc_ptr}, align 4"));
                let res_ptr = self.value(format!(
                    "getelementptr inbounds i8, ptr {raw}, i64 {reserved_off}"
                ));
                self.instruction(format!("store i32 0, ptr {res_ptr}, align 4"));
                let tok_ptr = self.value(format!(
                    "getelementptr inbounds i8, ptr {raw}, i64 {token_off}"
                ));
                self.instruction(format!("store i64 {token_val}, ptr {tok_ptr}, align 8"));

                let mut fn_idx = 0usize;
                for (rec_ty, rec_id, iface_name, rec_val) in rec_entries {
                    let rec_llvm = self.ty(&rec_ty);
                    let slots = self.module.com.interfaces[&iface_name].slots.clone();
                    for slot in slots {
                        let field_idx = self.module.records[rec_id]
                            .fields
                            .iter()
                            .position(|(n, _)| n == &slot.name)
                            .expect("I.Methods has every interface slot field");
                        let phys_slot = self.field_slot(&rec_ty, field_idx);
                        let fn_ptr =
                            self.value(format!("extractvalue {rec_llvm} {rec_val}, {phys_slot}"));
                        let dst = self.value(format!(
                            "getelementptr inbounds i8, ptr {raw}, i64 {}",
                            fns_base_off + 8 * fn_idx
                        ));
                        self.instruction(format!("store ptr {fn_ptr}, ptr {dst}, align 8"));
                        fn_idx += 1;
                    }
                }
                raw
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
