use super::*;
use crate::check::TypeContext;

const ANCHOR_CREATE: &str = "declare i64 @tsuzuri_tz_anchor_create(ptr, ptr, ptr, ptr, ptr)";
const ANCHOR_BEGIN: &str = "declare i32 @tsuzuri_tz_anchor_begin(i64, ptr, i32, ptr)";
const ANCHOR_END: &str = "declare i32 @tsuzuri_tz_anchor_end(i64, i32)";
const ANCHOR_RELEASE: &str = "declare void @tsuzuri_tz_anchor_release(i64)";
const ANCHOR_CREATE_SHARED: &str =
    "declare i64 @tsuzuri_tz_anchor_create_shared(ptr, ptr, ptr, ptr, ptr)";
const ANCHOR_BEGIN_SHARED: &str = "declare i32 @tsuzuri_tz_anchor_begin_shared(i64, ptr, ptr, ptr)";
const ANCHOR_END_SHARED: &str = "declare void @tsuzuri_tz_anchor_end_shared(i64, ptr)";
const ANCHOR_JOINS: &str = "declare void @tsuzuri_tz_anchor_joins()";
const ANCHOR_DETACH: &str = "declare void @tsuzuri_tz_anchor_detach(i64)";
const ANCHOR_RELEASE_SHARED: &str = "declare i32 @tsuzuri_tz_anchor_release_shared(i64)";

/// Whether a value of `ty` may carry something that can wake a parked wait after a shared anchor
/// read ends (a std handle/sync record, closure, reference-counted block, handle, or custom `Drop`).
pub(super) fn type_may_wake_wait(ty: &Type, types: &TypeContext<'_>) -> bool {
    if types.recursive(ty) || ty.has_user_drop(types) {
        return true;
    }
    match ty {
        Type::Integer(..)
        | Type::Binary(..)
        | Type::Decimal(..)
        | Type::FixedPoint(..)
        | Type::Rational(..)
        | Type::Simd(..)
        | Type::Bool
        | Type::Unit
        | Type::Char
        | Type::Utf8Char
        | Type::String
        | Type::Utf8String
        | Type::Length(..) => false,
        Type::Array(element)
        | Type::List(element)
        | Type::Vec(element)
        | Type::FixedArray(element, _) => type_may_wake_wait(element, types),
        Type::Tuple(elements) => elements.iter().any(|el| type_may_wake_wait(el, types)),
        Type::Reference(inner, _) => type_may_wake_wait(inner, types),
        Type::Record(id, args) => {
            types.records[*id].origin == ModuleOrigin::Std
                || !types.record_fields_all(*id, args, |field| !type_may_wake_wait(field, types))
        }
        Type::Union(id, args) => {
            !types.union_payloads_all(*id, args, |payload| !type_may_wake_wait(payload, types))
        }
        Type::Error
        | Type::Variable(..)
        | Type::Infer(..)
        | Type::Partial(..)
        | Type::Application(..)
        | Type::ArrayView(..)
        | Type::Once(_)
        | Type::Handle(..)
        | Type::Function(..)
        | Type::Dyn(_)
        | Type::Shared(..)
        | Type::FnPtr(_) => true,
    }
}

/// Emits the unique type descriptor (`unnamed_addr` omitted so `llvm_split` keeps one symbol
/// across codegen units) and box drop helper for an anchored value type `value`.
pub(super) fn emit_type_helpers(
    value: &Type,
    module: &CheckedModule,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
) -> String {
    let mangled = mangled_type(value, module);
    let mut output = format!("@tz.anchor.type.{mangled} = internal constant i8 0\n");
    let mut drop = FunctionEmitter::new(
        module,
        &module.functions[0],
        0,
        builtins,
        intrinsics,
        globals,
        specializations,
    );
    if value.needs_drop(&module.types()) {
        let stored = drop.value(format!("load {}, ptr %box", drop.ty(value)));
        drop.drop_value(value, &stored);
    }
    drop.instruction("call void @tz.free(ptr %box)");
    drop.instruction("ret void");
    output.push_str(&drop.auxiliary(&format!("void @tz.anchor.drop.{mangled}(ptr %box)")));
    output
}

impl FunctionEmitter<'_, '_> {
    pub(super) fn anchor_builtin(&mut self, instance: &BuiltinInstance, ty: &Type) -> String {
        let Type::Function(parameters, _) = ty else {
            unreachable!("a builtin has function type")
        };
        let count = instance.builtin.scheme().parameters.len();
        let result = ty.after_arguments(count);
        match instance.builtin {
            Builtin::AnchorRelease => {
                self.intrinsics.insert(ANCHOR_RELEASE.into());
                self.instruction("call void @tsuzuri_tz_anchor_release(i64 %arg0)");
                "0".to_owned()
            }
            Builtin::AnchorDetach => {
                self.intrinsics.insert(ANCHOR_DETACH.into());
                self.instruction("call void @tsuzuri_tz_anchor_detach(i64 %arg0)");
                "0".to_owned()
            }
            Builtin::AnchorReleaseShared => {
                self.intrinsics.insert(ANCHOR_RELEASE_SHARED.into());
                let released = self.value("call i32 @tsuzuri_tz_anchor_release_shared(i64 %arg0)");
                self.value(format!("icmp ne i32 {released}, 0"))
            }
            Builtin::AnchorCreate | Builtin::AnchorCreateShared => {
                let (declaration, create) = if instance.builtin == Builtin::AnchorCreateShared {
                    (ANCHOR_CREATE_SHARED, "tsuzuri_tz_anchor_create_shared")
                } else {
                    (ANCHOR_CREATE, "tsuzuri_tz_anchor_create")
                };
                let value_ty = codegen_identity(&instance.types[0]);
                let mangled = mangled_type(&value_ty, self.module);
                self.globals.anchor_types.insert(value_ty.clone());
                let llvm_val = self.ty(&value_ty);
                let raw =
                    format!("ptrtoint (ptr getelementptr ({llvm_val}, ptr null, i32 1) to i64)");
                let empty = self.value(format!("icmp eq i64 {raw}, 0"));
                let size = self.value(format!("select i1 {empty}, i64 1, i64 {raw}"));
                let boxed = self.value(format!("call ptr @tz.alloc(i64 {size})"));
                self.instruction(format!("store {llvm_val} %arg0, ptr {boxed}"));
                self.intrinsics.insert(declaration.into());
                let token = self.value(format!(
                    "call i64 @{create}(ptr {boxed}, ptr @tz.anchor.type.{mangled}, ptr @tz.anchor.drop.{mangled}, ptr @tz.alloc, ptr @tz.free)"
                ));
                let handle = self.value(format!(
                    "insertvalue {} zeroinitializer, i64 {token}, 0",
                    self.ty(&result)
                ));
                self.mark_live(&result, handle)
            }
            Builtin::AnchorRead | Builtin::AnchorReadShared => {
                let value_ty = codegen_identity(&instance.types[0]);
                let out_ty = &instance.types[1];
                let shared = instance.builtin == Builtin::AnchorReadShared;
                self.emit_anchor_read(
                    shared,
                    shared,
                    &value_ty,
                    out_ty,
                    &result,
                    "%arg1",
                    |emitter, borrow_ty, box_ptr| {
                        emitter
                            .apply_value("%arg0", &parameters[0], Some((borrow_ty, box_ptr)), false)
                            .0
                    },
                    |emitter| {
                        if parameters[0].needs_drop(&emitter.module.types()) {
                            emitter.drop_value(&parameters[0], "%arg0");
                        }
                    },
                )
            }
            Builtin::AnchorUpdate => {
                let value_ty = codegen_identity(&instance.types[0]);
                self.emit_anchor_update(
                    &value_ty,
                    &result,
                    "%arg1",
                    |emitter, val_ty, old_val| {
                        emitter
                            .apply_value("%arg0", &parameters[0], Some((val_ty, old_val)), false)
                            .0
                    },
                    |emitter| {
                        if parameters[0].needs_drop(&emitter.module.types()) {
                            emitter.drop_value(&parameters[0], "%arg0");
                        }
                    },
                )
            }
            _ => unreachable!("not an Anchor builtin"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_anchor_read(
        &mut self,
        shared: bool,
        joins: bool,
        value_ty: &Type,
        out_ty: &Type,
        result: &Type,
        token: &str,
        run: impl FnOnce(&mut Self, &Type, &str) -> String,
        on_error: impl FnOnce(&mut Self),
    ) -> String {
        let mangled = mangled_type(value_ty, self.module);
        self.globals.anchor_types.insert(value_ty.clone());
        let box_slot = self.fresh();
        self.allocas
            .push(format!("{box_slot} = alloca ptr, align 8"));
        self.instruction(format!("store ptr null, ptr {box_slot}"));
        // A shared read begins on any thread and ends lock-free through the returned slot pointer
        // (M09 Phase 3, GB37).
        let (status, slot_slot) = if shared {
            self.intrinsics.insert(ANCHOR_BEGIN_SHARED.into());
            self.intrinsics.insert(ANCHOR_END_SHARED.into());
            let slot_slot = self.fresh();
            self.allocas
                .push(format!("{slot_slot} = alloca ptr, align 8"));
            let status = self.value(format!(
                "call i32 @tsuzuri_tz_anchor_begin_shared(i64 {token}, ptr @tz.anchor.type.{mangled}, ptr {box_slot}, ptr {slot_slot})"
            ));
            (status, Some(slot_slot))
        } else {
            self.intrinsics.insert(ANCHOR_BEGIN.into());
            self.intrinsics.insert(ANCHOR_END.into());
            let status = self.value(format!(
                "call i32 @tsuzuri_tz_anchor_begin(i64 {token}, ptr @tz.anchor.type.{mangled}, i32 0, ptr {box_slot})"
            ));
            (status, None)
        };
        let ok_cond = self.value(format!("icmp eq i32 {status}, 0"));
        let ok_bb = self.label();
        let err_bb = self.label();
        let join_bb = self.label();
        self.branch(&ok_cond, &ok_bb, &err_bb);

        self.begin(&ok_bb);
        let box_ptr = self.value(format!("load ptr, ptr {box_slot}"));
        let borrowed = self.borrowed_element(value_ty, &box_ptr);
        let borrow_ty = Type::Reference(Box::new(value_ty.clone()), false);
        let produced = run(self, &borrow_ty, &borrowed);
        if let Some(slot_slot) = slot_slot {
            if joins {
                self.intrinsics.insert(ANCHOR_JOINS.into());
                self.instruction("call void @tsuzuri_tz_anchor_joins()");
            }
            let slot_ptr = self.value(format!("load ptr, ptr {slot_slot}"));
            self.instruction(format!(
                "call void @tsuzuri_tz_anchor_end_shared(i64 {token}, ptr {slot_ptr})"
            ));
        } else {
            let _alive = self.value(format!(
                "call i32 @tsuzuri_tz_anchor_end(i64 {token}, i32 0)"
            ));
        }
        let (ok_case, err_case) = self.anchor_result_cases(result);
        let ok_result = self.construct_value(result, ok_case, Some((produced, self.ty(out_ty))));
        let ok_end = self.block.clone();
        self.jump(&join_bb);

        self.begin(&err_bb);
        on_error(self);
        let err_result = self.anchor_error_result(result, err_case, &status);
        let err_end = self.block.clone();
        self.jump(&join_bb);

        self.begin(&join_bb);
        self.value(format!(
            "phi {} [ {ok_result}, %{ok_end} ], [ {err_result}, %{err_end} ]",
            self.ty(result)
        ))
    }

    pub(super) fn emit_anchor_update(
        &mut self,
        value_ty: &Type,
        result: &Type,
        token: &str,
        run: impl FnOnce(&mut Self, &Type, &str) -> String,
        on_error: impl FnOnce(&mut Self),
    ) -> String {
        let mangled = mangled_type(value_ty, self.module);
        self.globals.anchor_types.insert(value_ty.clone());
        self.intrinsics.insert(ANCHOR_BEGIN.into());
        self.intrinsics.insert(ANCHOR_END.into());
        let box_slot = self.fresh();
        self.allocas
            .push(format!("{box_slot} = alloca ptr, align 8"));
        self.instruction(format!("store ptr null, ptr {box_slot}"));
        let status = self.value(format!(
            "call i32 @tsuzuri_tz_anchor_begin(i64 {token}, ptr @tz.anchor.type.{mangled}, i32 1, ptr {box_slot})"
        ));
        let ok_cond = self.value(format!("icmp eq i32 {status}, 0"));
        let ok_bb = self.label();
        let err_bb = self.label();
        let join_bb = self.label();
        self.branch(&ok_cond, &ok_bb, &err_bb);

        let (ok_case, err_case) = self.anchor_result_cases(result);

        self.begin(&ok_bb);
        let box_ptr = self.value(format!("load ptr, ptr {box_slot}"));
        let llvm_val = self.ty(value_ty);
        let old_val = self.value(format!("load {llvm_val}, ptr {box_ptr}"));
        let new_val = run(self, value_ty, &old_val);
        let alive = self.value(format!(
            "call i32 @tsuzuri_tz_anchor_end(i64 {token}, i32 1)"
        ));
        let live_cond = self.value(format!("icmp ne i32 {alive}, 0"));
        let store_bb = self.label();
        let stale_bb = self.label();
        self.branch(&live_cond, &store_bb, &stale_bb);

        self.begin(&store_bb);
        self.instruction(format!("store {llvm_val} {new_val}, ptr {box_ptr}"));
        let ok_result =
            self.construct_value(result, ok_case, Some(("0".to_owned(), "i8".to_owned())));
        let store_end = self.block.clone();
        self.jump(&join_bb);

        self.begin(&stale_bb);
        if value_ty.needs_drop(&self.module.types()) {
            self.drop_value(value_ty, &new_val);
        }
        self.instruction(format!("call void @tz.free(ptr {box_ptr})"));
        let stale_status = "1";
        let stale_result = self.anchor_error_result(result, err_case, stale_status);
        let stale_end = self.block.clone();
        self.jump(&join_bb);

        self.begin(&err_bb);
        on_error(self);
        let err_result = self.anchor_error_result(result, err_case, &status);
        let err_end = self.block.clone();
        self.jump(&join_bb);

        self.begin(&join_bb);
        self.value(format!(
            "phi {} [ {ok_result}, %{store_end} ], [ {stale_result}, %{stale_end} ], [ {err_result}, %{err_end} ]",
            self.ty(result)
        ))
    }

    fn anchor_result_cases(&self, result: &Type) -> (usize, usize) {
        let Type::Union(id, _) = result else {
            unreachable!("Anchor result is std::Result")
        };
        let cases = &self.module.unions[*id].cases;
        let ok = cases.iter().position(|(name, _)| name == "Ok").unwrap();
        let err = cases.iter().position(|(name, _)| name == "Error").unwrap();
        (ok, err)
    }

    fn anchor_error_result(&mut self, result: &Type, err_case: usize, status: &str) -> String {
        let Type::Union(_, args) = result else {
            unreachable!("Anchor result is std::Result")
        };
        let err_ty = &args[1];
        let stale = self.construct_value(err_ty, 0, None);
        let wrong_type = self.construct_value(err_ty, 1, None);
        let wrong_thread = self.construct_value(err_ty, 2, None);
        let busy = self.construct_value(err_ty, 3, None);
        let llvm_err = self.ty(err_ty);
        let is_2 = self.value(format!("icmp eq i32 {status}, 2"));
        let is_3 = self.value(format!("icmp eq i32 {status}, 3"));
        let is_4 = self.value(format!("icmp eq i32 {status}, 4"));
        let s1 = self.value(format!(
            "select i1 {is_2}, {llvm_err} {wrong_type}, {llvm_err} {stale}"
        ));
        let s2 = self.value(format!(
            "select i1 {is_3}, {llvm_err} {wrong_thread}, {llvm_err} {s1}"
        ));
        let chosen = self.value(format!(
            "select i1 {is_4}, {llvm_err} {busy}, {llvm_err} {s2}"
        ));
        self.construct_value(result, err_case, Some((chosen, llvm_err)))
    }
}
