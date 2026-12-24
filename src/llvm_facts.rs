//! Conservative facts for internal functions, not the public ABI or closure adapters (PR01).
use super::*;

const BUDGET: usize = 200_000;

/// Minimum portable lower-bound size (in bytes) above which an immutable `Copy` aggregate
/// value parameter is promoted to a read-only pointer in internal function signatures (PR20).
pub(in crate::llvm) const PROMOTED_BYVAL_THRESHOLD: usize = 32;

/// Minimum portable lower-bound size (in bytes) above which an internal `fastcc` `own` aggregate
/// parameter that does not keep its slot (a `Copy` or `!needs_drop` value, see `stays_in_slot`) is
/// promoted to move-by-pointer (PR57). Kept at 512 B so medium loop-carried records (`64..=512 B`)
/// remain SSA values that LLVM SROA/mem2reg/DSE can promote into registers.
pub(in crate::llvm) const PROMOTED_OWNED_THRESHOLD: usize = 512;

/// Minimum portable lower-bound size (in bytes) above which an internal `fastcc` aggregate return
/// that does not keep its slot uses caller-allocated `ptr noalias nonnull sret(%T)`
/// destination-passing (PR57). Kept at 256 B for the same reason as `PROMOTED_OWNED_THRESHOLD`.
pub(in crate::llvm) const SRET_THRESHOLD: usize = 256;

/// PR64 (D3, D4): the size in bytes above which an owned aggregate that keeps its slot inside
/// functions (`stays_in_slot`) crosses a call in memory: as a pointer parameter (`OwnedMove`), in
/// the storage of its caller where a function returns what it was given (`InOut`, see
/// `llvm_inplace.rs`), and through an `sret` otherwise. Such a value is no SSA value inside a
/// function either, so registers gain nothing at a call and every parameter or result is a whole
/// copy. A smaller one stays a value, which LLVM keeps in registers (the completion record of PR64
/// has the measurements of 32, 64, 128 and 256 bytes).
pub(in crate::llvm) const INOUT_THRESHOLD: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::llvm) enum PromotedParam {
    /// PR20: immutable frozen `Copy` `!needs_drop` aggregate (`> 32 B`).
    ReadOnlyByVal { size: usize, align: usize },
    /// PR57: large owned aggregate (`> 64 B` if it keeps its slot, `> 512 B` otherwise; may be
    /// `!is_copy` / `needs_drop`).
    OwnedMove { size: usize, align: usize },
}

/// Whether a value parameter of type `ty` is promoted to
/// `ptr readonly nocapture noundef nonnull align A dereferenceable(S)` in internal
/// `@tz.fn.*` / `@tz.specialized.*` signatures (PR20). Depends only on `(ty, module)` so
/// PB07 split codegen units agree on declarations without inspecting callee bodies.
pub(in crate::llvm) fn promoted_byval_param(
    ty: &Type,
    module: &CheckedModule,
) -> Option<(usize, usize)> {
    if !matches!(
        ty,
        Type::Record(..) | Type::Tuple(..) | Type::FixedArray(..)
    ) {
        return None;
    }
    let types = module.types();
    if !ty.is_copy(&types)
        || ty.needs_drop(&types)
        || !ty.is_frozen(&types)
        || ty.carries_loans(&types)
    {
        return None;
    }
    let (size, align) = layout_bound(ty, module, true);
    (size > PROMOTED_BYVAL_THRESHOLD).then_some((size, align))
}

/// PR57 Phase 1: whether an `own` aggregate parameter (including `!is_copy` / `needs_drop`
/// records, tuples, unions, and fixed arrays) of more than `INOUT_THRESHOLD` bytes if it keeps its
/// slot (`stays_in_slot`), or `PROMOTED_OWNED_THRESHOLD` bytes if not, is promoted to a
/// move-by-pointer `ptr noalias noundef nonnull align A dereferenceable(S)` in internal `fastcc`
/// signatures. Depends solely on `(ty, module)` so PB07 split codegen units compute identical
/// declarations.
pub(in crate::llvm) fn promoted_owned_param(
    ty: &Type,
    module: &CheckedModule,
) -> Option<(usize, usize)> {
    if !matches!(
        ty,
        Type::Record(..) | Type::Tuple(..) | Type::Union(..) | Type::FixedArray(..)
    ) {
        return None;
    }
    if promoted_byval_param(ty, module).is_some() {
        return None;
    }
    let types = module.types();
    if ty.carries_loans(&types) {
        return None;
    }
    if matches!(ty, Type::Union(..)) && types.recursive(ty) {
        return None;
    }
    let (size, align) = layout_bound(ty, module, true);
    let threshold = if stays_in_slot(ty, module) {
        INOUT_THRESHOLD
    } else {
        PROMOTED_OWNED_THRESHOLD
    };
    (size > threshold).then_some((size, align))
}

/// Whether an owned value of type `ty` keeps its slot while it moves inside a function, instead of
/// being loaded and stored whole (PR63): an aggregate of more than 32 bytes that needs a drop. A
/// smaller one, and one that needs no drop, is better off as an SSA value (PR17).
pub(super) fn stays_in_slot(ty: &Type, module: &CheckedModule) -> bool {
    let types = module.types();
    let aggregate = match ty {
        Type::Record(id, _) => module.records[*id].packed.is_none(),
        Type::Union(id, arguments) => {
            !types.recursive(ty) && union_layout(*id, arguments, module).is_aggregate()
        }
        Type::Tuple(_) | Type::FixedArray(..) => true,
        _ => false,
    };
    aggregate
        && ty.needs_drop(&types)
        && layout_bound(ty, module, true).0 > PROMOTED_BYVAL_THRESHOLD
}

/// Unified promotion query for internal `fastcc` parameters (PR20 read-only + PR57 owned move).
pub(in crate::llvm) fn promoted_param(ty: &Type, module: &CheckedModule) -> Option<PromotedParam> {
    if let Some((size, align)) = promoted_byval_param(ty, module) {
        Some(PromotedParam::ReadOnlyByVal { size, align })
    } else {
        promoted_owned_param(ty, module)
            .map(|(size, align)| PromotedParam::OwnedMove { size, align })
    }
}

/// PR57 Phase 2: whether an internal `fastcc` function returning `ty` uses destination-passing
/// `void @fn(ptr noalias nonnull sret(%T) align A %tz.sret, ...)`. Depends solely on
/// `(ty, module)` so PB07 split codegen units agree on declarations.
pub(in crate::llvm) fn uses_sret_return(
    ty: &Type,
    module: &CheckedModule,
) -> Option<(usize, usize)> {
    if !matches!(
        ty,
        Type::Record(..) | Type::Tuple(..) | Type::Union(..) | Type::FixedArray(..)
    ) {
        return None;
    }
    let types = module.types();
    if matches!(ty, Type::Union(..)) && types.recursive(ty) {
        return None;
    }
    if let Type::Union(id, args) = ty
        && !union_layout(*id, args, module).is_aggregate()
    {
        return None;
    }
    let (size, align) = layout_bound(ty, module, true);
    let threshold = if stays_in_slot(ty, module) {
        INOUT_THRESHOLD
    } else {
        SRET_THRESHOLD
    };
    (size > threshold).then_some((size, align))
}

/// GA59: computes the deterministic set of `(function_id, param_index)` pairs whose PR20
/// promoted `Copy` parameter drops `readonly nocapture` so mutually recursive `musttail` calls
/// can store a newly constructed value into the caller-provided `%arg{index}` slot.
/// Buckets whose tail calls only forward static constants or unmodified promoted parameters
/// stay `readonly nocapture` to preserve PR25 frozen-reference alias scopes and zero-copy calls.
pub(in crate::llvm) fn tail_reusable_byval_params(
    module: &CheckedModule,
    tail_groups: &[usize],
    multiversion: bool,
) -> BTreeSet<(usize, usize)> {
    if tail_groups.is_empty() {
        return BTreeSet::new();
    }
    let types = module.types();
    let eligible = |id: usize| {
        let f = &module.functions[id];
        f.capture_count == 0
            && !f.is_once
            && !(multiversion && f.origin.cpu != 0)
            && !f
                .signature
                .parameters
                .iter()
                .chain(std::iter::once(&f.signature.result))
                .any(|ty| ty.carries_loans(&types))
            && escape::guaranteed_result(&f.signature.result)
    };
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (id, &group) in tail_groups.iter().enumerate() {
        if eligible(id) {
            groups.entry(group).or_default().push(id);
        }
    }
    let mut reusable = BTreeSet::new();
    for members in groups.into_values() {
        if members.len() < 2 {
            continue;
        }
        let mut buckets: BTreeMap<(Vec<String>, String), Vec<usize>> = BTreeMap::new();
        for id in members {
            let sig = &module.functions[id].signature;
            let param_tys: Vec<String> = sig
                .parameters
                .iter()
                .map(|ty| param_llvm_type(ty, module))
                .collect();
            let res_ty = llvm_type(&sig.result, module);
            buckets.entry((param_tys, res_ty)).or_default().push(id);
        }
        for bucket in buckets.into_values() {
            if bucket.len() < 2 {
                continue;
            }
            let arity = module.functions[bucket[0]].signature.parameters.len();
            let mut candidates: Vec<(usize, BTreeSet<usize>)> = Vec::new();
            for index in 0..arity {
                let mut by_ty: BTreeMap<Type, Vec<usize>> = BTreeMap::new();
                for &id in &bucket {
                    let param_ty = &module.functions[id].signature.parameters[index];
                    if promoted_byval_param(param_ty, module).is_some() {
                        by_ty.entry(param_ty.clone()).or_default().push(id);
                    }
                }
                for ids in by_ty.into_values() {
                    if ids.len() >= 2 {
                        candidates.push((index, ids.into_iter().collect()));
                    }
                }
            }
            if candidates.is_empty() {
                continue;
            }
            let bucket_set: BTreeSet<usize> = bucket.iter().copied().collect();
            let mut self_tails: BTreeMap<usize, Option<crate::self_tail::Plan>> = BTreeMap::new();
            let mut tail_calls: Vec<(usize, usize, &[TypedExpr])> = Vec::new();
            for &caller_id in &bucket {
                let caller = &module.functions[caller_id];
                let self_tail = crate::self_tail::plan(caller_id, caller, &types);
                collect_tail_direct_calls(
                    &caller.body,
                    arity,
                    self_tail.as_ref(),
                    |callee_id, args| {
                        if callee_id != caller_id && bucket_set.contains(&callee_id) {
                            tail_calls.push((caller_id, callee_id, args));
                        }
                    },
                );
                self_tails.insert(caller_id, self_tail);
            }
            let mut rebinds_cache: BTreeMap<(usize, usize), bool> = BTreeMap::new();
            let arg_needs_write =
                |caller_id: usize,
                 arg: &TypedExpr,
                 reusable: &BTreeSet<(usize, usize)>,
                 rebinds_cache: &mut BTreeMap<(usize, usize), bool>| {
                    if matches!(arg.kind, TypedExprKind::Static(_)) {
                        return false;
                    }
                    let TypedExprKind::Local(local_id) = arg.kind else {
                        return true;
                    };
                    let caller = &module.functions[caller_id];
                    let Some(param_index) = caller
                        .parameters
                        .iter()
                        .position(|param| param.id == local_id)
                    else {
                        return true;
                    };
                    let param = &caller.parameters[param_index];
                    if param.mutable
                        || promoted_byval_param(&param.ty, module).is_none()
                        || reusable.contains(&(caller_id, param_index))
                    {
                        return true;
                    }
                    *rebinds_cache
                        .entry((caller_id, param_index))
                        .or_insert_with(|| {
                            function_rebinds_promoted_param(
                                caller,
                                param_index,
                                self_tails.get(&caller_id).and_then(Option::as_ref),
                            )
                        })
                };
            // Compute previously guaranteed forwarding calls (with `reusable = ∅`) so enabling
            // writable reuse never regresses an existing `musttail` path.
            let empty_reusable = BTreeSet::new();
            let forwarding_calls: Vec<(usize, usize, &[TypedExpr])> = tail_calls
                .iter()
                .copied()
                .filter(|&(caller_id, callee_id, args)| {
                    let caller_params = &module.functions[caller_id].signature.parameters;
                    let callee_params = &module.functions[callee_id].signature.parameters;
                    callee_params.iter().enumerate().all(|(pos, param_ty)| {
                        if promoted_owned_param(param_ty, module).is_some() {
                            return caller_params.get(pos) == Some(param_ty);
                        }
                        promoted_byval_param(param_ty, module).is_none()
                            || !arg_needs_write(
                                caller_id,
                                &args[pos],
                                &empty_reusable,
                                &mut rebinds_cache,
                            )
                    })
                })
                .collect();
            let breaks_forwarding =
                |index: usize, ids: &BTreeSet<usize>, allowed_pairs: &BTreeSet<(usize, usize)>| {
                    forwarding_calls
                        .iter()
                        .any(|&(caller_id, callee_id, args)| {
                            if ids.contains(&callee_id) && !ids.contains(&caller_id) {
                                return true;
                            }
                            if !ids.contains(&caller_id) {
                                return false;
                            }
                            let param_id = module.functions[caller_id].parameters[index].id;
                            let callee_params = &module.functions[callee_id].signature.parameters;
                            callee_params.iter().enumerate().any(|(pos, param_ty)| {
                                promoted_byval_param(param_ty, module).is_some()
                                    && matches!(args[pos].kind, TypedExprKind::Local(id) if id == param_id)
                                    && !allowed_pairs.contains(&(callee_id, pos))
                            })
                        })
                };
            // Step 1: greatest fixed point over candidates that preserve every forwarding call,
            // allowing coordinated/one-sided swaps where cross-forwarded positions stay allowed.
            let mut allowed: Vec<usize> = (0..candidates.len()).collect();
            let allowed_pairs: BTreeSet<(usize, usize)> = loop {
                let pairs: BTreeSet<(usize, usize)> = allowed
                    .iter()
                    .flat_map(|&cand_idx| {
                        let (index, ids) = &candidates[cand_idx];
                        ids.iter().map(move |&id| (id, *index))
                    })
                    .collect();
                let before = allowed.len();
                allowed.retain(|&cand_idx| {
                    let (index, ids) = &candidates[cand_idx];
                    !breaks_forwarding(*index, ids, &pairs)
                });
                if allowed.len() == before {
                    break pairs;
                }
            };
            // Step 2: least fixed point over allowed candidates, requiring non-forwarding
            // argument positions to remain allowed so partially pruned calls keep `readonly`.
            let call_tail_compatible =
                |caller_id: usize,
                 callee_id: usize,
                 args: &[TypedExpr],
                 reusable: &BTreeSet<(usize, usize)>,
                 rebinds_cache: &mut BTreeMap<(usize, usize), bool>| {
                    let caller_params = &module.functions[caller_id].signature.parameters;
                    let callee_params = &module.functions[callee_id].signature.parameters;
                    callee_params.iter().enumerate().all(|(pos, param_ty)| {
                        if promoted_owned_param(param_ty, module).is_some() {
                            return caller_params.get(pos) == Some(param_ty);
                        }
                        if promoted_byval_param(param_ty, module).is_none() {
                            return true;
                        }
                        if reusable.contains(&(callee_id, pos)) {
                            return reusable.contains(&(caller_id, pos))
                                && caller_params.get(pos) == Some(param_ty);
                        }
                        !arg_needs_write(caller_id, &args[pos], reusable, rebinds_cache)
                            || (caller_params.get(pos) == Some(param_ty)
                                && allowed_pairs.contains(&(caller_id, pos))
                                && allowed_pairs.contains(&(callee_id, pos)))
                    })
                };
            let mut changed = true;
            while changed {
                changed = false;
                for &cand_idx in &allowed {
                    let (index, ids) = &candidates[cand_idx];
                    if ids.iter().all(|&id| reusable.contains(&(id, *index))) {
                        continue;
                    }
                    let needs_write = tail_calls.iter().any(|&(caller_id, callee_id, args)| {
                        ids.contains(&caller_id)
                            && ids.contains(&callee_id)
                            && call_tail_compatible(
                                caller_id,
                                callee_id,
                                args,
                                &reusable,
                                &mut rebinds_cache,
                            )
                            && arg_needs_write(
                                caller_id,
                                &args[*index],
                                &reusable,
                                &mut rebinds_cache,
                            )
                    });
                    if needs_write {
                        for &id in ids {
                            changed |= reusable.insert((id, *index));
                        }
                    }
                }
            }
        }
    }
    reusable
}

fn collect_tail_direct_calls<'a>(
    body: &'a TypedExpr,
    arity: usize,
    self_tail: Option<&crate::self_tail::Plan>,
    mut on_call: impl FnMut(usize, &'a [TypedExpr]),
) {
    let mut stack = vec![body];
    while let Some(expr) = stack.pop() {
        match &expr.kind {
            TypedExprKind::Block { result, .. } => stack.push(result),
            TypedExprKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                stack.push(then_branch);
                stack.push(else_branch);
            }
            TypedExprKind::Match(m) => {
                for arm in &m.arms {
                    stack.push(&arm.body);
                }
            }
            TypedExprKind::Binary(BinaryOp::And | BinaryOp::Or, _, right)
                if self_tail.is_some_and(|plan| plan.has_jump_in(right)) =>
            {
                stack.push(right);
            }
            TypedExprKind::Call(callee, args) if args.len() == arity => {
                if let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind {
                    on_call(id, args);
                }
            }
            TypedExprKind::Binary(BinaryOp::Pipe, arg, callee) if arity == 1 => {
                if let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind {
                    on_call(id, std::slice::from_ref(arg.as_ref()));
                }
            }
            _ => {}
        }
    }
}

fn function_rebinds_promoted_param(
    function: &CheckedFunction,
    param_index: usize,
    self_tail: Option<&crate::self_tail::Plan>,
) -> bool {
    let Some(plan) = self_tail else {
        return false;
    };
    let param_id = function.parameters[param_index].id;
    let param_mutable = function.parameters[param_index].mutable;
    let arity = function.parameters.len();
    let mut stack = vec![&function.body];
    while let Some(expr) = stack.pop() {
        let args = match &expr.kind {
            TypedExprKind::Call(_, args) if plan.is_jump(expr) => Some(args.as_slice()),
            TypedExprKind::Binary(BinaryOp::Pipe, arg, _) if plan.is_jump(expr) => {
                Some(std::slice::from_ref(arg.as_ref()))
            }
            _ => None,
        };
        if let Some(args) = args
            && args.len() == arity
        {
            let arg = &args[param_index];
            let caller_owned = matches!(arg.kind, TypedExprKind::Static(_))
                || (!param_mutable
                    && matches!(arg.kind, TypedExprKind::Local(id) if id == param_id));
            if !caller_owned {
                return true;
            }
        }
        let _ = expr.try_for_each_child(&mut |child| {
            stack.push(child);
            Ok(())
        });
    }
    false
}

/// The LLVM IR parameter type of an internal `@tz.fn.*` / `@tz.specialized.*` parameter:
/// `ptr` when PR20 or PR57 promotes a large aggregate, otherwise `llvm_type(ty, module)`.
pub(in crate::llvm) fn param_llvm_type(ty: &Type, module: &CheckedModule) -> String {
    if promoted_param(ty, module).is_some() {
        "ptr".into()
    } else {
        llvm_type(ty, module)
    }
}

#[derive(Default)]
pub(super) struct Metadata {
    tbaa: BTreeMap<String, usize>,
    nonnull: Option<usize>,
    frozen_views: Option<std::sync::Arc<BTreeMap<String, BufferKind>>>,
    trap_branch_weights: Option<usize>,
}

pub(super) struct Facts {
    pub parameters: Vec<String>,
    pub result: &'static str,
    pub memory: String,
    pub entry_lines: Vec<String>,
}

fn scalar(ty: &Type, module: &CheckedModule) -> bool {
    matches!(
        ty,
        Type::Integer(..)
            | Type::Binary(_)
            | Type::Decimal(_)
            | Type::FixedPoint(..)
            | Type::Rational(_)
            | Type::Bool
            | Type::Unit
            | Type::Char
            | Type::Utf8Char
    ) || matches!(ty, Type::Record(id, _) if module.records[*id].packed.is_some())
}

fn hidden(ty: &Type, module: &CheckedModule) -> bool {
    matches!(
        ty,
        Type::Shared(..)
            | Type::Handle(..)
            | Type::FnPtr(_)
            | Type::Function(..)
            | Type::Once(_)
            | Type::Dyn(_)
    ) || matches!(ty, Type::Record(id, _) if module.records[*id].opaque())
}

fn parameter_facts(
    function: &CheckedFunction,
    module: &CheckedModule,
    reusable: &dyn Fn(usize) -> bool,
) -> Vec<String> {
    let types = module.types();
    let mut captures = None;
    function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| {
            let is_capture = index < function.capture_count;
            let ty = &parameter.ty;
            if scalar(ty, module) {
                return " noundef".into();
            }
            if let Some((size, align)) = promoted_byval_param(ty, module) {
                if reusable(index) {
                    return format!(
                        " noalias noundef nonnull align {align} dereferenceable({size})"
                    );
                }
                return format!(
                    " readonly nocapture noundef nonnull align {align} dereferenceable({size})"
                );
            }
            if let Some((size, align)) = promoted_owned_param(ty, module) {
                if is_capture {
                    return String::new();
                }
                return format!(" noalias noundef nonnull align {align} dereferenceable({size})");
            }
            let Type::Reference(target, mutable) = ty else {
                return String::new();
            };
            if is_capture && *mutable {
                return String::new();
            }
            if ty.is_descriptor_ref() {
                return String::new();
            }
            let (size, align) = layout_bound(target, module, true);
            if size == 0 {
                return String::new();
            }
            // Stored references and hidden shared state are not unique just because their slot is.
            let isolated =
                !target.carries_loans(&types) && !types.reaches(target, |ty| hidden(ty, module));
            let frozen = target.is_frozen(&types);
            let mut attributes = String::new();
            if isolated && (*mutable || frozen) {
                attributes.push_str(" noalias");
            }
            if !*captures.get_or_insert_with(|| {
                function.signature.result.carries_loans(&types)
                    || function.parameters.iter().any(|parameter| {
                        !scalar(&parameter.ty, module)
                            && types.reaches_with_views(&parameter.ty, |ty| {
                                hidden(ty, module)
                                    || matches!(
                                        ty,
                                        Type::Reference(target, true) | Type::ArrayView(target)
                                            if target.carries_loans(&types)
                                    )
                            })
                    })
            }) {
                attributes.push_str(" nocapture");
            }
            attributes.push_str(" noundef nonnull");
            if !mutable && frozen {
                attributes.push_str(" readonly");
            }
            let _ = write!(attributes, " align {align} dereferenceable({size})");
            attributes
        })
        .collect()
}

/// Whether a value of type `ty` is a descriptor whose field 1 is a length word that is never
/// negative (PR09): an array, a slice, a list, a `Vec`, a `string` or a `utf8string`. A `Maybe` of
/// an array or a string is not, even with the same LLVM type: its `None` is a negative length.
fn has_length_word(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Array(_) | Type::List(_) | Type::Vec(_) | Type::String | Type::Utf8String
    ) || ty.is_descriptor_ref()
}

impl FunctionEmitter<'_, '_> {
    /// PR09: tells LLVM that `word`, the length word (field 1) of a collection or string descriptor,
    /// is in `0 ..= i64::MAX`. Every descriptor of these types holds this (a string's word keeps
    /// bit 63 clear beside the Latin-1 mark of bit 62), and an unsigned bounds check is only sound
    /// because of it, so the fact trusts nothing new. An aggregate load cannot carry `!range` and an
    /// aggregate parameter cannot carry `range(...)`, so the fact is an `llvm.assume`, which
    /// code generation drops at every level.
    pub(super) fn assume_length(&mut self, word: &str) {
        let nonnegative = self.value(format!("icmp sge i64 {word}, 0"));
        self.intrinsics
            .insert("declare void @llvm.assume(i1)".into());
        self.instruction(format!("call void @llvm.assume(i1 {nonnegative})"));
    }

    /// PR09: the length facts of the descriptor parameters, once at the head of the body. The
    /// parameter `%pN` is the head's phi, so a fact holds for every round of a self tail call too.
    pub(super) fn assume_parameter_lengths(&mut self) {
        let function = self.function;
        for (index, parameter) in function.parameters.iter().enumerate() {
            if has_length_word(&parameter.ty) {
                let pname = self.param_name(index);
                let ty = self.ty(&parameter.ty);
                let word = self.value(format!("extractvalue {ty} {pname}, 1"));
                self.assume_length(&word);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Stack,
    Argument(usize),
    /// PR20: promoted large frozen `Copy` aggregate parameter (`ptr readonly nocapture`).
    ReadOnlyArgument(usize),
    /// PR25: non-record, non-scalar frozen shared-borrow parameter (`ref Vec`, `ref string`,
    /// `ref utf8string`, `ref Tuple`, `ref FixedArray`, `ref Union`, etc.).
    Frozen(usize),
    /// PR31: slot of field 0 (`data` pointer) of a direct frozen `ref Vec<T>` parameter.
    VecParamData(usize),
    Buffer(usize),
    Allocation,
    Descriptor(usize),
    /// PR25: descriptor of a frozen `%tz.vec` (field 0 is data pointer).
    VecDescriptor(usize),
    /// PR25: descriptor of a frozen `%tz.string` or `%tz.utf8string` (field 0 is data pointer).
    StringDescriptor(usize),
    /// PR16: the record that the parameter root borrows: the parameter or a reload of it.
    Record(usize),
    /// PR16: exactly the slot of the field at LLVM position `.1` of that record.
    Field(usize, usize),
    /// PR31: slot of field 0 (`data` pointer) of a `%tz.vec` field `.1` of borrowed record `.0`.
    VecFieldData(usize, usize),
    /// PR16: another place inside that record: a GEP whose first index is 0 from one of these.
    Inside(usize),
    /// PR31: slot of field 0 (`data` pointer) of a nested `%tz.vec` inside borrowed record `.0`.
    VecNestedData(usize),
    /// PR25: pointer into a `private unnamed_addr constant` `@tz.static.*` global or its `.data`.
    StaticConstant,
    /// PR25: `%tz.array` / `%tz.string` / `%tz.utf8string` descriptor loaded from `@tz.static.*`.
    StaticDescriptor,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum BufferKind {
    Array,
    Vec,
    String,
    Utf8String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum BufferSource {
    /// PR16/PR25: an owned array/vec/string field of a borrowed record parameter.
    Field(usize, usize),
    /// PR25: the owned buffer of a direct frozen `ref Vec<T>` / `ref string` / `ref utf8string`.
    Param(usize),
    /// PR25: any owned array/vec/string buffer loaded from a nested place (`Origin::Inside`) of
    /// an immutable frozen `ref Record`.
    Nested(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RootKind {
    Parameter(usize),
    FieldBuffer(usize, usize),
    ParamBuffer(usize),
    NestedBuffer(usize),
}

struct Root {
    storage: String,
    exclusive: bool,
    kind: RootKind,
}

/// PR16: at most this many array fields get a scope of their own in one function, the first in
/// the order of the parameters and the positions of the fields.
const FIELD_SCOPES: usize = 16;

/// PR25: a type whose storage and transitively owned buffers hold no borrows, no hidden/shared
/// state, and no interior mutability (`Atomic`, `Mutex`, `RwMutex`, `SyncMap`, channels, etc.).
fn frozen_isolated(ty: &Type, module: &CheckedModule) -> bool {
    let types = module.types();
    !ty.carries_loans(&types)
        && !types.reaches(ty, |inner| hidden(inner, module))
        && ty.is_frozen(&types)
}

/// PR16: a borrowed record whose storage, and the buffers of whose arrays, no other root reaches
/// while the call runs: it holds no loan and no hidden or shared state, and under a shared borrow
/// nothing in it changes (the condition of `noalias` in `parameter_facts`).
fn record_root(target: &Type, exclusive: bool, module: &CheckedModule) -> bool {
    let types = module.types();
    matches!(target, Type::Record(id, _) if module.records[*id].packed.is_none())
        && !target.carries_loans(&types)
        && !types.reaches(target, |ty| hidden(ty, module))
        && (exclusive || target.is_frozen(&types))
}

fn is_static_constant(token: &str) -> bool {
    token.starts_with("@tz.static.")
}

/// PR31: whether `getelementptr inbounds {ty}, ptr {base}{indices}` addresses field 0 (`data`
/// pointer) of a `%tz.vec` descriptor.
fn is_vec_data_gep(ty: &str, indices: &str) -> bool {
    ty == "%tz.vec" && indices == ", i32 0, i32 0"
}

/// PR16: the origin of `getelementptr inbounds {ty}, ptr {base}{indices}` from a pointer into a
/// borrowed record. A first index of 0 keeps the address inside the object at the base (the
/// emitter types each step by the value that it is in); `{record}, ptr %pN, i32 0, i32 K` is the
/// slot of field K. Any other step has no origin, and the scan of `provenance` counts it as an
/// escape of the record.
fn record_step(
    ty: &str,
    indices: &str,
    base: Origin,
    record: &str,
    fields: &[(Type, String)],
) -> Option<Origin> {
    let (Origin::Record(root) | Origin::Field(root, _) | Origin::Inside(root)) = base else {
        return None;
    };
    let mut parts = indices.split(", ").skip(1);
    if !matches!(parts.next(), Some("i32 0" | "i64 0")) {
        return None;
    }
    match base {
        Origin::Field(root, field) => {
            if matches!(fields[field].0, Type::Vec(_)) && is_vec_data_gep(ty, indices) {
                return Some(Origin::VecFieldData(root, field));
            }
            return Some(Origin::Inside(root));
        }
        Origin::Inside(root) => {
            if is_vec_data_gep(ty, indices) {
                return Some(Origin::VecNestedData(root));
            }
            return Some(Origin::Inside(root));
        }
        Origin::Record(_) => {}
        _ => unreachable!(),
    }
    if ty != record {
        return None;
    }
    let field = parts
        .next()
        .and_then(|index| index.strip_prefix("i32 ")?.parse::<usize>().ok())
        .filter(|field| *field < fields.len());
    Some(match (field, parts.next()) {
        (Some(field), None) => Origin::Field(root, field),
        _ => Origin::Inside(root),
    })
}

fn instruction(line: &str) -> (Option<&str>, &str) {
    let line = line.trim();
    let line = if line.contains('!') {
        line.split(", !").next().unwrap()
    } else {
        line
    };
    let Some((value, rhs)) = line.split_once('=') else {
        return (None, line);
    };
    if let Some(value) = value.strip_suffix(' ')
        && let Some(rhs) = rhs.strip_prefix(' ')
    {
        return (Some(value), rhs);
    }
    match line.split_once(" = ") {
        Some((value, rhs)) => (Some(value), rhs),
        None => (None, line),
    }
}

fn operand(text: &str) -> &str {
    text.split([',', ' ', ')', ']']).next().unwrap_or("")
}

/// Only the emitted simple load/store grammar; atomics, aggregates with inline types, and
/// unfamiliar instructions fail closed instead of acquiring a guessed access type.
fn access(rhs: &str) -> Option<(&str, &str, bool)> {
    if let Some(load) = rhs.strip_prefix("load ") {
        let (ty, address) = load.split_once(", ptr ")?;
        return (!ty.contains(' ')).then(|| (ty, operand(address), false));
    }
    let store = rhs.strip_prefix("store ")?;
    let (value, address) = store.split_once(", ptr ")?;
    let (ty, _) = value.split_once(' ')?;
    Some((ty, operand(address), true))
}

fn memory_free_call(rhs: &str) -> bool {
    if !rhs.contains("call ") {
        return false;
    }
    let Some((_, name)) = rhs.split_once('@') else {
        return false;
    };
    let name = name.split('(').next().unwrap_or("");
    // An assumption (a length fact of PR09, the counter of a narrow range loop) holds by
    // construction and only informs the optimizer; Clang too keeps `memory(none)` on a function
    // with an `llvm.assume`.
    if name == "llvm.assume" {
        return true;
    }
    // Do not classify constrained FP, memory, pointer, target-specific or experimental intrinsics.
    [
        "llvm.sqrt.",
        "llvm.fma.",
        "llvm.fabs.",
        "llvm.copysign.",
        "llvm.floor.",
        "llvm.ceil.",
        "llvm.trunc.",
        "llvm.roundeven.",
        "llvm.ctpop.",
        "llvm.bswap.",
        "llvm.bitreverse.",
        "llvm.sadd.with.overflow.",
        "llvm.uadd.with.overflow.",
        "llvm.ssub.with.overflow.",
        "llvm.usub.with.overflow.",
        "llvm.smul.with.overflow.",
        "llvm.umul.with.overflow.",
        "llvm.fptosi.sat.",
        "llvm.fptoui.sat.",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

fn nonmemory_instruction(rhs: &str) -> bool {
    if rhs.ends_with(':') || rhs == "]" {
        return true;
    }
    let opcode = rhs.split_whitespace().next().unwrap_or("");
    matches!(
        opcode,
        "ret"
            | "br"
            | "switch"
            | "unreachable"
            | "phi"
            | "select"
            | "add"
            | "sub"
            | "mul"
            | "udiv"
            | "sdiv"
            | "urem"
            | "srem"
            | "shl"
            | "lshr"
            | "ashr"
            | "and"
            | "or"
            | "xor"
            | "fneg"
            | "fadd"
            | "fsub"
            | "fmul"
            | "fdiv"
            | "frem"
            | "icmp"
            | "fcmp"
            | "trunc"
            | "zext"
            | "sext"
            | "fptrunc"
            | "fpext"
            | "fptoui"
            | "fptosi"
            | "uitofp"
            | "sitofp"
            | "ptrtoint"
            | "inttoptr"
            | "bitcast"
            | "getelementptr"
            | "alloca"
            | "extractvalue"
            | "insertvalue"
            | "extractelement"
            | "insertelement"
            | "shufflevector"
    ) || (opcode
        .strip_prefix('i')
        .is_some_and(|bits| bits.parse::<u16>().is_ok())
        && rhs.contains(", label %"))
}

#[derive(Clone, Copy)]
pub(super) enum MetaId {
    Concrete(usize),
    Deferred(u32),
}

impl std::fmt::Display for MetaId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Concrete(id) => write!(f, "{id}"),
            Self::Deferred(slot) => write!(f, "\x1f{slot}\x1f"),
        }
    }
}

fn metadata(globals: &mut Globals, content: impl AsRef<str>) -> MetaId {
    if let Some(deferred) = &mut globals.deferred {
        let slot = deferred.push(DeferredOp::Metadata(content.as_ref().to_owned()));
        return MetaId::Deferred(slot);
    }
    let id = globals.next_metadata;
    globals.next_metadata += 1;
    globals
        .definitions
        .push(format!("!{id} = {}", content.as_ref()));
    MetaId::Concrete(id)
}

fn metadata_distinct(globals: &mut Globals, render: impl FnOnce(MetaId) -> String) -> MetaId {
    if let Some(deferred) = &mut globals.deferred {
        let slot = deferred.reserve();
        let body = render(MetaId::Deferred(slot));
        deferred.set(slot, DeferredOp::Metadata(body));
        return MetaId::Deferred(slot);
    }
    let id = globals.next_metadata;
    globals.next_metadata += 1;
    let body = render(MetaId::Concrete(id));
    globals.definitions.push(format!("!{id} = {body}"));
    MetaId::Concrete(id)
}

pub(super) fn concrete_tbaa(globals: &mut Globals, storage: &str) -> usize {
    if let Some(id) = globals.facts.tbaa.get(storage) {
        return *id;
    }
    let byte = if let Some(id) = globals.facts.tbaa.get("byte") {
        *id
    } else {
        let MetaId::Concrete(root) = metadata(globals, "!{!\"Tsuzuri scalar storage\"}") else {
            unreachable!("concrete_tbaa requires concrete globals");
        };
        let MetaId::Concrete(byte) = metadata(
            globals,
            format!("!{{!\"omnipotent byte\", !{root}, i64 0}}"),
        ) else {
            unreachable!("concrete_tbaa requires concrete globals");
        };
        globals.facts.tbaa.insert("byte".into(), byte);
        byte
    };
    let MetaId::Concrete(base) = metadata(globals, format!("!{{!\"{storage}\", !{byte}, i64 0}}"))
    else {
        unreachable!("concrete_tbaa requires concrete globals");
    };
    let MetaId::Concrete(tag) = metadata(globals, format!("!{{!{base}, !{base}, i64 0}}")) else {
        unreachable!("concrete_tbaa requires concrete globals");
    };
    globals.facts.tbaa.insert(storage.into(), tag);
    tag
}

pub(super) fn concrete_nonnull(globals: &mut Globals) -> usize {
    match globals.facts.nonnull {
        Some(id) => id,
        None => {
            let MetaId::Concrete(id) = metadata(globals, "!{}") else {
                unreachable!("concrete_nonnull requires concrete globals");
            };
            globals.facts.nonnull = Some(id);
            id
        }
    }
}

/// PR18: shared module-level `!prof` metadata node for trap-guard branches
/// (`br i1 %valid, label %success, label %failure, !prof !N`), using LLVM's exact
/// unreachable-branch ratio (`1048575 : 1`, denominator `2^20`) so `MachineBlockPlacement`
/// keeps failure pads out-of-line even under `--trap-mode return`, failure domains, or
/// `SimplifyCFG` guard merging without diluting loop `BlockFrequencyInfo` estimates.
pub(super) fn concrete_trap_branch_weights(globals: &mut Globals) -> usize {
    match globals.facts.trap_branch_weights {
        Some(id) => id,
        None => {
            let MetaId::Concrete(id) =
                metadata(globals, "!{!\"branch_weights\", i32 1048575, i32 1}")
            else {
                unreachable!("concrete_trap_branch_weights requires concrete globals");
            };
            globals.facts.trap_branch_weights = Some(id);
            id
        }
    }
}

fn tbaa(globals: &mut Globals, storage: &str) -> MetaId {
    if let Some(deferred) = &mut globals.deferred {
        if let Some(&slot) = deferred.local_tbaa.get(storage) {
            return MetaId::Deferred(slot);
        }
        let slot = deferred.push(DeferredOp::Tbaa(storage.to_owned()));
        deferred.local_tbaa.insert(storage.to_owned(), slot);
        return MetaId::Deferred(slot);
    }
    MetaId::Concrete(concrete_tbaa(globals, storage))
}

fn nonnull_meta(globals: &mut Globals) -> MetaId {
    if let Some(deferred) = &mut globals.deferred {
        if let Some(slot) = deferred.local_nonnull {
            return MetaId::Deferred(slot);
        }
        let slot = deferred.push(DeferredOp::Nonnull);
        deferred.local_nonnull = Some(slot);
        return MetaId::Deferred(slot);
    }
    MetaId::Concrete(concrete_nonnull(globals))
}

fn tbaa_scalar(storage: &str) -> bool {
    // Byte accesses remain untagged and alias every typed access. Signedness and decimal/binary
    // encodings sharing an LLVM integer representation intentionally share their node.
    matches!(storage, "i16" | "i32" | "i64" | "i128" | "float" | "double")
}

struct Scopes {
    by_root: BTreeMap<usize, (MetaId, Option<MetaId>)>,
    /// PR25: list of all frozen (`!exclusive`) scopes in `by_root`, attached as `!noalias` to
    /// clobbering calls and non-root stores so LLVM LICM/GVN can hoist frozen loads across calls
    /// while remaining strictly function-scoped across inlining.
    frozen_all: Option<MetaId>,
}

fn scopes(
    roots: &BTreeMap<usize, Root>,
    loaded_frozen: &BTreeSet<usize>,
    has_clobber: bool,
    globals: &mut Globals,
) -> Scopes {
    let has_exclusive_scopes = roots.len() >= 2 && roots.values().any(|root| root.exclusive);
    let has_frozen_clobber = has_clobber && !loaded_frozen.is_empty();
    if !has_exclusive_scopes && !has_frozen_clobber {
        return Scopes {
            by_root: BTreeMap::new(),
            frozen_all: None,
        };
    }
    let active: Vec<usize> = if has_exclusive_scopes {
        roots.keys().copied().collect()
    } else {
        loaded_frozen.iter().copied().collect()
    };
    let domain = metadata_distinct(globals, |domain| {
        format!("distinct !{{!{domain}, !\"Tsuzuri loans\"}}")
    });
    let mut nodes = BTreeMap::new();
    for &index in &active {
        let name = match roots[&index].kind {
            RootKind::Parameter(parameter) => format!("argument {parameter}"),
            RootKind::FieldBuffer(parameter, field) => {
                format!("argument {parameter} field {field}")
            }
            RootKind::ParamBuffer(parameter) => format!("argument {parameter} buffer"),
            RootKind::NestedBuffer(parameter) => format!("argument {parameter} nested buffer"),
        };
        let node = metadata_distinct(globals, |node| {
            format!("distinct !{{!{node}, !{domain}, !\"{name}\"}}")
        });
        nodes.insert(index, node);
    }
    let by_root: BTreeMap<usize, (MetaId, Option<MetaId>)> = active
        .iter()
        .map(|&index| {
            let root = &roots[&index];
            let own = metadata(globals, format!("!{{!{}}}", nodes[&index]));
            let others = active
                .iter()
                .filter(|&&other| other != index && (root.exclusive || roots[&other].exclusive))
                .map(|other| format!("!{}", nodes[other]))
                .collect::<Vec<_>>();
            let other = (!others.is_empty())
                .then(|| metadata(globals, format!("!{{{}}}", others.join(", "))));
            (index, (own, other))
        })
        .collect();
    let frozen_all = if has_clobber {
        let frozen_keys: Vec<usize> = active
            .iter()
            .copied()
            .filter(|index| !roots[index].exclusive && loaded_frozen.contains(index))
            .collect();
        match frozen_keys.as_slice() {
            [] => None,
            [single] => Some(by_root[single].0),
            many => {
                let items = many
                    .iter()
                    .map(|index| format!("!{}", nodes[index]))
                    .collect::<Vec<_>>();
                Some(metadata(globals, format!("!{{{}}}", items.join(", "))))
            }
        }
    } else {
        None
    };
    Scopes {
        by_root,
        frozen_all,
    }
}

fn origin_root(origin: Origin) -> Option<usize> {
    match origin {
        Origin::Argument(root)
        | Origin::ReadOnlyArgument(root)
        | Origin::Frozen(root)
        | Origin::VecParamData(root)
        | Origin::Buffer(root)
        | Origin::Record(root)
        | Origin::Field(root, _)
        | Origin::VecFieldData(root, _)
        | Origin::Inside(root)
        | Origin::VecNestedData(root) => Some(root),
        _ => None,
    }
}

/// PR25: recognizes the lifted `Utf8String.as_bytes` / `Vec.__as_slice` builtins as well as public
/// stdlib forwarding wrappers (`Vec.as_slice`), which return a `%tz.array` slice viewing the
/// buffer of a borrowed `utf8string` or `Vec<T>` without writing.
fn forwarded_param(expr: &TypedExpr, param_id: usize) -> bool {
    match &expr.kind {
        TypedExprKind::Local(id) => *id == param_id,
        TypedExprKind::Borrow(inner, false) => matches!(
            &inner.kind,
            TypedExprKind::Dereference(base) if forwarded_param(base, param_id)
        ),
        TypedExprKind::Block { bindings, result } if bindings.is_empty() => {
            forwarded_param(result, param_id)
        }
        _ => false,
    }
}

fn unwrap_empty_block(mut expr: &TypedExpr) -> &TypedExpr {
    while let TypedExprKind::Block { bindings, result } = &expr.kind
        && bindings.is_empty()
    {
        expr = result;
    }
    expr
}

fn frozen_view_kind(function: &CheckedFunction, module: &CheckedModule) -> Option<BufferKind> {
    if function.parameters.len() != 1 {
        return None;
    }
    let param_id = function.parameters[0].id;
    let TypedExprKind::Call(callee, arguments) = &unwrap_empty_block(&function.body).kind else {
        return None;
    };
    if arguments.len() != 1 || !forwarded_param(&arguments[0], param_id) {
        return None;
    }
    match &callee.kind {
        TypedExprKind::Function(FunctionRef::Builtin(instance)) => match instance.builtin {
            Builtin::Utf8StringAsBytes => Some(BufferKind::Utf8String),
            Builtin::VecAsSlice => Some(BufferKind::Vec),
            _ => None,
        },
        TypedExprKind::Function(FunctionRef::User(inner_id)) => {
            let inner = module.functions.get(*inner_id)?;
            if inner.parameters.len() != 1 {
                return None;
            }
            let inner_param = inner.parameters[0].id;
            let TypedExprKind::Call(inner_callee, inner_args) =
                &unwrap_empty_block(&inner.body).kind
            else {
                return None;
            };
            if inner_args.len() != 1 || !forwarded_param(&inner_args[0], inner_param) {
                return None;
            }
            let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &inner_callee.kind else {
                return None;
            };
            match instance.builtin {
                Builtin::Utf8StringAsBytes => Some(BufferKind::Utf8String),
                Builtin::VecAsSlice => Some(BufferKind::Vec),
                _ => None,
            }
        }
        _ => None,
    }
}

fn frozen_view_map(
    module: &CheckedModule,
    function_names: &[String],
) -> std::sync::Arc<BTreeMap<String, BufferKind>> {
    let mut map = BTreeMap::new();
    for (id, function) in module.functions.iter().enumerate() {
        let Some(kind) = frozen_view_kind(function, module) else {
            continue;
        };
        let symbol = function_names
            .get(id)
            .filter(|name| !name.is_empty())
            .cloned()
            .unwrap_or_else(|| function.qualified_name());
        map.insert(symbol, kind);
    }
    std::sync::Arc::new(map)
}

fn frozen_view_call<'a>(
    rhs: &'a str,
    frozen_views: &BTreeMap<String, BufferKind>,
) -> Option<(BufferKind, &'a str)> {
    if frozen_views.is_empty() {
        return None;
    }
    let call = rhs
        .strip_prefix("call fastcc %tz.array @tz.fn.")
        .or_else(|| rhs.strip_prefix("call %tz.array @tz.fn."))?;
    let (symbol, arguments) = call.split_once('(')?;
    let kind = *frozen_views.get(symbol)?;
    let argument = arguments
        .strip_prefix("ptr ")
        .or_else(|| arguments.strip_prefix("%tz.utf8string "))?;
    Some((kind, operand(argument)))
}

fn extract_origin(
    extract: &str,
    values: &BTreeMap<String, Origin>,
    buffers: &BTreeMap<BufferSource, (usize, BufferKind)>,
) -> Option<Origin> {
    let rest = extract.strip_suffix(", 0")?;
    if let Some(descriptor) = rest.strip_prefix("%tz.array ") {
        if descriptor.starts_with("{ ptr @tz.static.") {
            return Some(Origin::StaticConstant);
        }
        return match values.get(descriptor) {
            Some(Origin::Descriptor(root)) => Some(Origin::Buffer(*root)),
            Some(Origin::StaticDescriptor) => Some(Origin::StaticConstant),
            _ => None,
        };
    }
    if let Some(descriptor) = rest.strip_prefix("%tz.vec ") {
        return match values.get(descriptor) {
            Some(Origin::VecDescriptor(root)) => Some(Origin::Buffer(*root)),
            _ => None,
        };
    }
    if let Some(descriptor) = rest
        .strip_prefix("%tz.string ")
        .or_else(|| rest.strip_prefix("%tz.utf8string "))
    {
        if descriptor.starts_with("{ ptr @tz.static.") {
            return Some(Origin::StaticConstant);
        }
        return match values.get(descriptor) {
            Some(Origin::StringDescriptor(root)) => Some(Origin::Buffer(*root)),
            Some(Origin::Frozen(root)) => buffers
                .get(&BufferSource::Param(*root))
                .filter(|(_, kind)| *kind == BufferKind::Utf8String)
                .map(|(key, _)| Origin::Buffer(*key)),
            Some(Origin::StaticDescriptor) => Some(Origin::StaticConstant),
            _ => None,
        };
    }
    None
}

fn buffer_descriptor_origin(kind: BufferKind, key: usize) -> Origin {
    match kind {
        BufferKind::Array => Origin::Descriptor(key),
        BufferKind::Vec => Origin::VecDescriptor(key),
        BufferKind::String | BufferKind::Utf8String => Origin::StringDescriptor(key),
    }
}

fn load_buffer_kind(ty: &str) -> Option<BufferKind> {
    match ty {
        "%tz.array" => Some(BufferKind::Array),
        "%tz.vec" => Some(BufferKind::Vec),
        "%tz.string" => Some(BufferKind::String),
        "%tz.utf8string" => Some(BufferKind::Utf8String),
        _ => None,
    }
}

/// A small, closed SSA grammar over the emitter's own instructions. In particular a loaded
/// pointer is NOT based on the pointer it was loaded through. Only a private single-store spill
/// forwards an already-proven value; arbitrary loads, phi/select and pointer casts do not. The
/// other loads that yield a root are descriptors of kept arrays/vecs/strings in borrowed records
/// or frozen parameters (PR16, PR25) and constant `@tz.static.*` globals (PR25).
fn provenance(
    function: &CheckedFunction,
    module: &CheckedModule,
    frozen_views: &BTreeMap<String, BufferKind>,
    allocas: &[String],
    instructions: &[(Option<&str>, &str)],
    back_edge_unchanged: Option<&[bool]>,
    reusable: &dyn Fn(usize) -> bool,
) -> (
    BTreeMap<String, Origin>,
    BTreeMap<usize, Root>,
    BTreeSet<String>,
) {
    let mut values = BTreeMap::new();
    let mut roots = BTreeMap::new();
    // PR16: the LLVM type of each borrowed record, and the types of its fields in LLVM order.
    let mut records = BTreeMap::new();
    // PR25: frozen direct `ref Vec<T>` / `ref string` / `ref utf8string` parameters whose
    // owned buffer can be tracked alongside the parameter slot itself.
    let mut direct_buffers = BTreeMap::new();
    for (index, parameter) in function.parameters.iter().enumerate() {
        if back_edge_unchanged.is_some_and(|flags| !flags.get(index).copied().unwrap_or(false)) {
            continue;
        }
        let ty = &parameter.ty;
        if !reusable(index) && promoted_byval_param(ty, module).is_some() {
            roots.insert(
                index,
                Root {
                    storage: String::new(),
                    exclusive: false,
                    kind: RootKind::Parameter(index),
                },
            );
            values.insert(format!("%p{index}"), Origin::ReadOnlyArgument(index));
            values.insert(format!("%arg{index}"), Origin::ReadOnlyArgument(index));
            continue;
        }
        let Type::Reference(target, exclusive) = ty else {
            continue;
        };
        let (storage, origin) = if let Some(element) = ty.slice_element() {
            if scalar(element, module) {
                (llvm_type(element, module), Origin::Descriptor(index))
            } else if !*exclusive && frozen_isolated(element, module) {
                (String::new(), Origin::Descriptor(index))
            } else {
                continue;
            }
        } else if scalar(target, module) {
            (llvm_type(target, module), Origin::Argument(index))
        } else if record_root(target, *exclusive, module) {
            let fields: Vec<_> = layout::physical_fields(target, module)
                .into_iter()
                .map(|(_, field)| {
                    let storage = llvm_type(&field, module);
                    (field, storage)
                })
                .collect();
            records.insert(index, (llvm_type(target, module), fields));
            // A record is no scalar storage, so its accesses get no TBAA tag.
            (String::new(), Origin::Record(index))
        } else if !*exclusive
            && frozen_isolated(target, module)
            && layout_bound(target, module, true).0 > 0
        {
            match target.as_ref() {
                Type::Vec(element) => {
                    let storage = if scalar(element, module) {
                        llvm_type(element, module)
                    } else {
                        String::new()
                    };
                    direct_buffers.insert(index, (BufferKind::Vec, storage));
                }
                Type::String => {
                    direct_buffers.insert(index, (BufferKind::String, String::new()));
                }
                Type::Utf8String => {
                    direct_buffers.insert(index, (BufferKind::Utf8String, String::new()));
                }
                _ => {}
            }
            (String::new(), Origin::Frozen(index))
        } else {
            continue;
        };
        roots.insert(
            index,
            Root {
                storage,
                exclusive: *exclusive,
                kind: RootKind::Parameter(index),
            },
        );
        values.insert(format!("%p{index}"), origin);
        values.insert(format!("%arg{index}"), origin);
    }
    let mut slots = BTreeSet::new();
    for line in allocas {
        let (Some(value), rhs) = instruction(line) else {
            continue;
        };
        if rhs.starts_with("alloca ") {
            slots.insert(value.to_owned());
            values.insert(value.to_owned(), Origin::Stack);
        }
    }
    let mut stored = BTreeMap::<String, Option<String>>::new();
    let mut exposed = BTreeSet::new();
    for &(_, rhs) in instructions {
        let memory = access(rhs);
        if let Some((_, address, true)) = memory
            && slots.contains(address)
        {
            let source = rhs
                .strip_prefix("store ")
                .and_then(|text| text.split_once(' '))
                .map(|(_, value)| operand(value).to_owned());
            stored
                .entry(address.to_owned())
                .and_modify(|value| *value = None)
                .or_insert(source);
        }
        // A slot used anywhere except as the direct address of a load/store can be aliased.
        for token in
            rhs.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')' | '[' | ']'))
        {
            if token.starts_with('%')
                && slots.contains(token)
                && !memory.is_some_and(|(_, address, _)| address == token)
            {
                exposed.insert(token.to_owned());
            }
        }
    }
    stored
        .retain(|slot, source| slots.contains(slot) && !exposed.contains(slot) && source.is_some());
    let candidates: Vec<_> = instructions
        .iter()
        .copied()
        .filter(|(value, rhs)| {
            value.is_some()
                && (rhs.starts_with("call ptr @tz.alloc(")
                    || rhs.starts_with("call fastcc %tz.array @tz.fn.")
                    || rhs.starts_with("call %tz.array @tz.fn.")
                    || rhs.starts_with("getelementptr inbounds ")
                    || rhs.starts_with("extractvalue %tz.array ")
                    || rhs.starts_with("extractvalue %tz.vec ")
                    || rhs.starts_with("extractvalue %tz.string ")
                    || rhs.starts_with("extractvalue %tz.utf8string ")
                    || rhs.starts_with("insertvalue %tz.array ")
                    || rhs.starts_with("load %tz.array, ptr ")
                    || rhs.starts_with("load %tz.vec, ptr ")
                    || rhs.starts_with("load %tz.string, ptr ")
                    || rhs.starts_with("load %tz.utf8string, ptr ")
                    || rhs.starts_with("load ptr, ptr ")
                    || access(rhs)
                        .is_some_and(|(_, address, store)| !store && stored.contains_key(address)))
        })
        .collect();
    // `buffers` maps a field/param/nested buffer source to `(root_key, kind)` (PR16, PR25).
    let propagate = |values: &mut BTreeMap<String, Origin>,
                     buffers: &BTreeMap<BufferSource, (usize, BufferKind)>| {
        for _ in 0..8 {
            let previous = values.len();
            for &(value, rhs) in &candidates {
                let value = value.unwrap();
                if values.contains_key(value) {
                    continue;
                }
                let origin = if rhs.starts_with("call ptr @tz.alloc(") {
                    Some(Origin::Allocation)
                } else if let Some((kind, pointer)) = frozen_view_call(rhs, frozen_views) {
                    match values.get(pointer) {
                        Some(&Origin::Frozen(root)) => buffers
                            .get(&BufferSource::Param(root))
                            .filter(|(_, expected)| *expected == kind)
                            .map(|(key, _)| Origin::Descriptor(*key)),
                        Some(&Origin::StringDescriptor(key)) if kind == BufferKind::Utf8String => {
                            Some(Origin::Descriptor(key))
                        }
                        Some(&Origin::Field(root, field)) => buffers
                            .get(&BufferSource::Field(root, field))
                            .filter(|(_, expected)| *expected == kind)
                            .map(|(key, _)| Origin::Descriptor(*key)),
                        Some(&Origin::Inside(root)) => buffers
                            .get(&BufferSource::Nested(root))
                            .map(|(key, _)| Origin::Descriptor(*key)),
                        _ => None,
                    }
                } else if let Some(gep) = rhs.strip_prefix("getelementptr inbounds ") {
                    gep.split_once(", ptr ").and_then(|(ty, pointer)| {
                        let base = operand(pointer);
                        if is_static_constant(base) {
                            return Some(Origin::StaticConstant);
                        }
                        let indices = &pointer[base.len()..];
                        match values.get(base).copied()? {
                            Origin::Descriptor(_)
                            | Origin::VecDescriptor(_)
                            | Origin::StringDescriptor(_)
                            | Origin::StaticDescriptor
                            | Origin::VecParamData(_)
                            | Origin::VecFieldData(..)
                            | Origin::VecNestedData(_) => None,
                            Origin::Frozen(root)
                                if is_vec_data_gep(ty, indices)
                                    && direct_buffers
                                        .get(&root)
                                        .is_some_and(|(kind, _)| *kind == BufferKind::Vec) =>
                            {
                                Some(Origin::VecParamData(root))
                            }
                            origin @ (Origin::Record(root)
                            | Origin::Field(root, _)
                            | Origin::Inside(root)) => {
                                let (record, fields) = &records[&root];
                                record_step(ty, indices, origin, record, fields)
                            }
                            origin => Some(origin),
                        }
                    })
                } else if let Some(extract) = rhs.strip_prefix("extractvalue ") {
                    extract_origin(extract, values, buffers)
                } else if let Some(insert) = rhs.strip_prefix("insertvalue %tz.array ") {
                    insert.split_once(", ").and_then(|(descriptor, field)| {
                        if let Some(data) = field.strip_prefix("ptr ")
                            && let Some((data, "0")) = data.split_once(", ")
                            && let Some(Origin::Buffer(root)) = values.get(data)
                        {
                            return Some(Origin::Descriptor(*root));
                        }
                        if field.starts_with("i64 ") && field.ends_with(", 1") {
                            return values
                                .get(descriptor)
                                .copied()
                                .filter(|origin| matches!(origin, Origin::Descriptor(_)));
                        }
                        None
                    })
                } else if let Some((ty, address, false)) = access(rhs) {
                    if let Some(source) = stored.get(address) {
                        source.as_deref().and_then(|source| {
                            if is_static_constant(source) {
                                Some(Origin::StaticConstant)
                            } else {
                                values.get(source).copied()
                            }
                        })
                    } else if is_static_constant(address)
                        || values.get(address) == Some(&Origin::StaticConstant)
                    {
                        matches!(ty, "%tz.array" | "%tz.string" | "%tz.utf8string")
                            .then_some(Origin::StaticDescriptor)
                    } else if ty == "ptr" {
                        match values.get(address) {
                            Some(&Origin::VecParamData(root)) => buffers
                                .get(&BufferSource::Param(root))
                                .filter(|(_, expected)| *expected == BufferKind::Vec)
                                .map(|&(key, _)| Origin::Buffer(key)),
                            Some(&Origin::VecFieldData(root, field)) => buffers
                                .get(&BufferSource::Field(root, field))
                                .filter(|(_, expected)| *expected == BufferKind::Vec)
                                .map(|&(key, _)| Origin::Buffer(key)),
                            Some(&Origin::VecNestedData(root)) => buffers
                                .get(&BufferSource::Nested(root))
                                .map(|&(key, _)| Origin::Buffer(key)),
                            _ => None,
                        }
                    } else if let Some(kind) = load_buffer_kind(ty) {
                        match values.get(address) {
                            Some(&Origin::Field(root, field)) => buffers
                                .get(&BufferSource::Field(root, field))
                                .filter(|(_, expected)| *expected == kind)
                                .map(|&(key, kind)| buffer_descriptor_origin(kind, key)),
                            Some(&Origin::Frozen(root)) => buffers
                                .get(&BufferSource::Param(root))
                                .filter(|(_, expected)| *expected == kind)
                                .map(|&(key, kind)| buffer_descriptor_origin(kind, key)),
                            Some(&Origin::Inside(root)) => buffers
                                .get(&BufferSource::Nested(root))
                                .map(|&(key, _)| buffer_descriptor_origin(kind, key)),
                            _ => None,
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(origin) = origin {
                    values.insert(value.to_owned(), origin);
                }
            }
            if values.len() == previous {
                break;
            }
        }
    };
    propagate(&mut values, &BTreeMap::new());
    if records.is_empty() && direct_buffers.is_empty() {
        return (values, roots, exposed);
    }
    // PR16: an array keeps the buffer that its field held at the call for the whole call when
    // nothing writes the field's slot: no store to the slot, no other store into the record (it
    // may cover the slot), and no use of a pointer into the record except as the address of a
    // load or store, the base of a GEP that stays inside, or the value of the one store of a
    // private slot. A callee or a merged pointer that gets the slot of field K can replace only
    // field K's array (there is no pointer arithmetic in the language). Otherwise the old and the
    // new buffer of a replaced array, or a buffer swapped in from another field, would share one
    // scope. `(root, None)` stands for every field of the record.
    // PR25: an immutable frozen `ref Record` (`!exclusive`) can never have any field written or
    // replaced by the function or any callee (when `!callbacks`), even if passed by `ref` to a
    // helper.
    let mut replaced = BTreeSet::new();
    let inside = |token: &str| match values.get(token) {
        Some(Origin::Record(root) | Origin::Inside(root) | Origin::VecNestedData(root)) => {
            Some((*root, None))
        }
        Some(Origin::Field(root, field) | Origin::VecFieldData(root, field)) => {
            Some((*root, Some(*field)))
        }
        _ => None,
    };
    for &(value, rhs) in instructions {
        let memory = access(rhs);
        let gep = rhs
            .strip_prefix("getelementptr inbounds ")
            .and_then(|gep| gep.split_once(", ptr "))
            .map(|(_, pointer)| operand(pointer));
        let mut allowed = match memory {
            Some((_, address, _)) => Some(address),
            None => gep.filter(|_| value.and_then(inside).is_some()),
        };
        for token in
            rhs.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')' | '[' | ']'))
        {
            let Some((root, field)) = inside(token) else {
                continue;
            };
            if !roots[&root].exclusive {
                if let Some((_, _, true)) = memory
                    && allowed == Some(token)
                {
                    replaced.insert((root, None));
                }
                continue;
            }
            if allowed == Some(token) {
                allowed = None;
                if let Some((ty, _, true)) = memory {
                    let slot = field.filter(|field| records[&root].1[*field].1 == ty);
                    replaced.insert((root, slot));
                }
            } else if gep == Some(token) {
                // A step that leaves the record: its result has no origin to follow.
                replaced.insert((root, None));
            } else if !memory
                .is_some_and(|(_, address, store)| store && stored.contains_key(address))
            {
                replaced.insert((root, field));
            }
        }
    }
    let mut kept: BTreeMap<BufferSource, (usize, BufferKind, String)> = BTreeMap::new();
    let mut record_kept =
        |source: BufferSource, owner: usize, kind: BufferKind, storage: String| {
            kept.entry(source).or_insert((owner, kind, storage));
        };
    for &(_, rhs) in instructions {
        if let Some((ty, address, false)) = access(rhs)
            && let Some(kind) = load_buffer_kind(ty)
        {
            match values.get(address) {
                Some(&Origin::Field(root, field))
                    if !replaced.contains(&(root, None))
                        && !replaced.contains(&(root, Some(field))) =>
                {
                    let frozen = !roots[&root].exclusive;
                    match (&records[&root].1[field].0, kind) {
                        (Type::Array(element), BufferKind::Array)
                            if scalar(element, module)
                                || (frozen && frozen_isolated(element, module)) =>
                        {
                            let storage = if scalar(element, module) {
                                llvm_type(element, module)
                            } else {
                                String::new()
                            };
                            record_kept(BufferSource::Field(root, field), root, kind, storage);
                        }
                        (Type::Vec(element), BufferKind::Vec)
                            if frozen && frozen_isolated(element, module) =>
                        {
                            let storage = if scalar(element, module) {
                                llvm_type(element, module)
                            } else {
                                String::new()
                            };
                            record_kept(BufferSource::Field(root, field), root, kind, storage);
                        }
                        (Type::String, BufferKind::String)
                        | (Type::Utf8String, BufferKind::Utf8String)
                            if frozen =>
                        {
                            // Compact `string` can store i8 or i16 bytes in the same buffer, so
                            // string buffers carry a scope but never scalar TBAA.
                            record_kept(
                                BufferSource::Field(root, field),
                                root,
                                kind,
                                String::new(),
                            );
                        }
                        _ => {}
                    }
                }
                Some(&Origin::Frozen(root)) => {
                    if let Some((expected, storage)) = direct_buffers.get(&root)
                        && *expected == kind
                    {
                        record_kept(BufferSource::Param(root), root, kind, storage.clone());
                    }
                }
                Some(&Origin::Inside(root))
                    if !roots[&root].exclusive && !replaced.contains(&(root, None)) =>
                {
                    // All nested buffers of a frozen `ref Record` share one no-TBAA frozen scope.
                    record_kept(BufferSource::Nested(root), root, kind, String::new());
                }
                _ => {}
            }
        } else if let Some(("ptr", address, false)) = access(rhs) {
            match values.get(address) {
                Some(&Origin::VecParamData(root)) => {
                    if let Some((BufferKind::Vec, storage)) = direct_buffers.get(&root) {
                        record_kept(
                            BufferSource::Param(root),
                            root,
                            BufferKind::Vec,
                            storage.clone(),
                        );
                    }
                }
                Some(&Origin::VecFieldData(root, field))
                    if !replaced.contains(&(root, None))
                        && !replaced.contains(&(root, Some(field))) =>
                {
                    let frozen = !roots[&root].exclusive;
                    if let Type::Vec(element) = &records[&root].1[field].0
                        && frozen
                        && frozen_isolated(element, module)
                    {
                        let storage = if scalar(element, module) {
                            llvm_type(element, module)
                        } else {
                            String::new()
                        };
                        record_kept(
                            BufferSource::Field(root, field),
                            root,
                            BufferKind::Vec,
                            storage,
                        );
                    }
                }
                Some(&Origin::VecNestedData(root))
                    if !roots[&root].exclusive && !replaced.contains(&(root, None)) =>
                {
                    record_kept(
                        BufferSource::Nested(root),
                        root,
                        BufferKind::Vec,
                        String::new(),
                    );
                }
                _ => {}
            }
        } else if let Some((kind, pointer)) = frozen_view_call(rhs, frozen_views) {
            match values.get(pointer) {
                Some(&Origin::Frozen(root)) => {
                    if let Some((expected, storage)) = direct_buffers.get(&root)
                        && *expected == kind
                    {
                        record_kept(BufferSource::Param(root), root, kind, storage.clone());
                    }
                }
                Some(&Origin::Field(root, field))
                    if !roots[&root].exclusive
                        && !replaced.contains(&(root, None))
                        && !replaced.contains(&(root, Some(field))) =>
                {
                    match (&records[&root].1[field].0, kind) {
                        (Type::Vec(element), BufferKind::Vec)
                            if frozen_isolated(element, module) =>
                        {
                            let storage = if scalar(element, module) {
                                llvm_type(element, module)
                            } else {
                                String::new()
                            };
                            record_kept(BufferSource::Field(root, field), root, kind, storage);
                        }
                        (Type::Utf8String, BufferKind::Utf8String) => {
                            record_kept(
                                BufferSource::Field(root, field),
                                root,
                                kind,
                                String::new(),
                            );
                        }
                        _ => {}
                    }
                }
                Some(&Origin::Inside(root))
                    if !roots[&root].exclusive && !replaced.contains(&(root, None)) =>
                {
                    record_kept(BufferSource::Nested(root), root, kind, String::new());
                }
                _ => {}
            }
        } else if let Some(rest) = rhs
            .strip_prefix("extractvalue %tz.utf8string ")
            .and_then(|s| s.strip_suffix(", 0"))
            && let Some(&Origin::Frozen(root)) = values.get(rest)
            && let Some((BufferKind::Utf8String, storage)) = direct_buffers.get(&root)
        {
            record_kept(
                BufferSource::Param(root),
                root,
                BufferKind::Utf8String,
                storage.clone(),
            );
        }
    }
    let mut buffers = BTreeMap::new();
    for (source, (owner, kind, storage)) in kept.into_iter().take(FIELD_SCOPES) {
        let key = function.parameters.len() + buffers.len();
        let exclusive = roots[&owner].exclusive;
        let root_kind = match source {
            BufferSource::Field(root, field) => RootKind::FieldBuffer(root, field),
            BufferSource::Param(root) => RootKind::ParamBuffer(root),
            BufferSource::Nested(root) => RootKind::NestedBuffer(root),
        };
        roots.insert(
            key,
            Root {
                storage,
                exclusive,
                kind: root_kind,
            },
        );
        buffers.insert(source, (key, kind));
    }
    if !buffers.is_empty() {
        propagate(&mut values, &buffers);
    }
    (values, roots, exposed)
}

fn memory_summarizable(instructions: &[(Option<&str>, &str)]) -> bool {
    instructions.iter().all(|&(_, rhs)| {
        // LLVM may discard an unused call described as memory-free, including at WASM -O0.
        // Language traps and termination are observable. Do not summarize branching bodies
        // without a separate totality proof, and never classify llvm.trap as a pure intrinsic.
        if rhs.starts_with("br ") || rhs.starts_with("switch ") || rhs == "unreachable" {
            return false;
        }
        if rhs.contains("call ") && !memory_free_call(rhs) {
            return false;
        }
        if [
            "atomicrmw ",
            "cmpxchg ",
            "fence ",
            "load atomic ",
            "load volatile ",
            "store atomic ",
            "store volatile ",
        ]
        .iter()
        .any(|word| rhs.starts_with(word))
        {
            return false;
        }
        access(rhs).is_some()
            || (!rhs.starts_with("load ")
                && !rhs.starts_with("store ")
                && (rhs.contains("call ") || nonmemory_instruction(rhs)))
    })
}

fn memory_effects(
    instructions: &[(Option<&str>, &str)],
    values: &BTreeMap<String, Origin>,
) -> String {
    let (mut read, mut write) = (false, false);
    for &(_, rhs) in instructions {
        if let Some((_, address, storing)) = access(rhs) {
            match values.get(address) {
                Some(Origin::Stack) => {}
                Some(Origin::Argument(_) | Origin::ReadOnlyArgument(_)) => {
                    read |= !storing;
                    write |= storing;
                }
                _ => return String::new(),
            }
        }
    }
    match (read, write) {
        (false, false) => " memory(none)",
        (true, false) => " memory(argmem: read)",
        (false, true) => " memory(argmem: write)",
        (true, true) => " memory(argmem: readwrite)",
    }
    .into()
}

fn defined_result(
    function: &CheckedFunction,
    module: &CheckedModule,
    instructions: &[(Option<&str>, &str)],
) -> bool {
    scalar(&function.signature.result, module)
        && function.parameters.iter().all(|parameter| {
            scalar(&parameter.ty, module)
                || matches!(&parameter.ty, Type::Reference(target, _) if scalar(target, module))
        })
        && instructions.iter().all(|&(_, rhs)| {
            (access(rhs).is_some() || nonmemory_instruction(rhs) || memory_free_call(rhs))
                && (!rhs.contains("call ") || memory_free_call(rhs))
                && !rhs
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| matches!(word, "poison" | "undef" | "nsw" | "nuw" | "exact"))
                && ![
                    "sdiv ",
                    "udiv ",
                    "srem ",
                    "urem ",
                    "shl ",
                    "lshr ",
                    "ashr ",
                    "fptosi ",
                    "fptoui ",
                    "extractelement ",
                    "shufflevector ",
                ]
                .iter()
                .any(|opcode| rhs.starts_with(opcode))
        })
}

/// These two lifted builtins access only their scalar slice (plus disjoint trap state). Their
/// call-site scopes follow the accesses when LLVM inlines the wrapper and the builtin. Never
/// extend this to element Drop, callbacks or an arbitrary function with a similar signature.
fn scalar_slice_call(
    rhs: &str,
    module: &CheckedModule,
    values: &BTreeMap<String, Origin>,
) -> Option<usize> {
    if !rhs.contains('@') {
        return None;
    }
    let (_, call) = rhs.split_once(" @tz.fn.$builtin.")?;
    let (name, arguments) = call.split_once('(')?;
    let id = name.rsplit_once('.')?.1.parse::<usize>().ok()?;
    let function = module.functions.get(id)?;
    if function.module != "$builtin" || function.name != name {
        return None;
    }
    let TypedExprKind::Call(callee, _) = &function.body.kind else {
        return None;
    };
    let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind else {
        return None;
    };
    if !matches!(instance.builtin, Builtin::ArrayWrite | Builtin::ArraySwapIn)
        || !function
            .signature
            .parameters
            .last()?
            .slice_element()
            .is_some_and(|element| scalar(element, module))
    {
        return None;
    }
    // The slice is the last argument, after the scalars (an index and a value or a second index).
    let descriptor = operand(arguments.rsplit_once(", ")?.1.strip_prefix("%tz.array ")?);
    match values.get(descriptor) {
        Some(Origin::Descriptor(root)) => Some(*root),
        _ => None,
    }
}

/// Whether a `call` instruction may write memory visible to LLVM (excluding pure intrinsics,
/// metadata/lifetime/trap intrinsics, `musttail`, and inline assembly).
fn clobbering_call(rhs: &str) -> bool {
    if !rhs.starts_with("call ") || rhs.contains(" asm ") || memory_free_call(rhs) {
        return false;
    }
    let head = rhs.split('(').next().unwrap_or("");
    if let Some((_, name)) = head.split_once('@') {
        let name = name.trim_end();
        if name.starts_with("llvm.") {
            return name.starts_with("llvm.memcpy.")
                || name.starts_with("llvm.memmove.")
                || name.starts_with("llvm.memset.");
        }
    }
    true
}

/// Whether a plain `store` writes outside unexposed private stack slots and outside known roots
/// (for example to a `ref mut Vec<T>`, `ref mut Union`, heap allocation, or escaped stack slot).
fn clobbering_store(
    address: &str,
    values: &BTreeMap<String, Origin>,
    exposed: &BTreeSet<String>,
) -> bool {
    match values.get(address) {
        Some(Origin::Stack) => exposed.contains(address),
        Some(origin) if origin_root(*origin).is_some() => false,
        _ => true,
    }
}

/// When the function has back-edges, `back_edge_unchanged` holds `Some(per_param)` marking which
/// parameters keep `%p{index}` unchanged across every back-edge; `None` means a single-entry body
/// with no back-edges.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply(
    module: &CheckedModule,
    function_id: usize,
    is_specialized: bool,
    function: &CheckedFunction,
    allocas: &[String],
    lines: &mut [String],
    back_edge_unchanged: Option<&[bool]>,
    globals: &mut Globals,
    intrinsics: &mut BTreeSet<String>,
) -> Facts {
    let mut facts = Facts {
        parameters: vec![String::new(); function.parameters.len()],
        result: "",
        memory: String::new(),
        entry_lines: Vec::new(),
    };
    if function.is_once || function.owned_captures {
        return facts;
    }
    let tail_reusable = std::sync::Arc::clone(&globals.tail_reusable_byval);
    let reusable = |index: usize| !is_specialized && tail_reusable.contains(&(function_id, index));
    let single_entry = back_edge_unchanged.is_none();
    facts.parameters = parameter_facts(function, module, &reusable);
    // A larger or unfamiliar body simply has fewer optimization facts, not different semantics.
    if lines
        .iter()
        .try_fold(BUDGET, |remaining, line| {
            remaining.checked_sub(line.len().saturating_add(16))
        })
        .is_none()
        || function.parameters.len() > 64
        || lines.iter().any(|line| line.contains('\n'))
    {
        return facts;
    }
    let instructions: Vec<_> = lines.iter().map(|line| instruction(line)).collect();
    let uses_sret = uses_sret_return(&function.signature.result, module).is_some();
    let has_owned_promoted = function
        .parameters
        .iter()
        .enumerate()
        .any(|(index, parameter)| {
            promoted_owned_param(&parameter.ty, module).is_some() || reusable(index)
        });
    if single_entry && !uses_sret && defined_result(function, module, &instructions) {
        facts.result = "noundef ";
    }
    let summarize_memory =
        single_entry && !uses_sret && !has_owned_promoted && memory_summarizable(&instructions);
    let has_roots = function
        .parameters
        .iter()
        .enumerate()
        .any(|(index, parameter)| {
            back_edge_unchanged.is_none_or(|flags| flags.get(index).copied().unwrap_or(false))
                && ((!reusable(index) && promoted_byval_param(&parameter.ty, module).is_some())
                    || matches!(
                        &parameter.ty,
                        Type::Reference(target, exclusive)
                            if scalar(target, module)
                                || parameter.ty.slice_element().is_some_and(|element| {
                                    scalar(element, module)
                                        || (!*exclusive && frozen_isolated(element, module))
                                })
                                || (!*exclusive && **target == Type::Utf8String)
                                || record_root(target, *exclusive, module)
                                || (!*exclusive
                                    && frozen_isolated(target, module)
                                    && layout_bound(target, module, true).0 > 0)
                    ))
        });
    let has_static = instructions
        .iter()
        .any(|&(_, rhs)| rhs.contains("@tz.static."));
    let metadata_needed = has_roots
        || has_static
        || instructions
            .iter()
            .any(|&(_, rhs)| rhs.starts_with("call ptr @tz.alloc("));
    // Without a loan root, static constant, or allocation there is no access metadata to emit.
    // A body already excluded from memory summaries needs no pointer/spill analysis either.
    if !metadata_needed && !summarize_memory {
        return facts;
    }
    let frozen_views = std::sync::Arc::clone(
        globals
            .facts
            .frozen_views
            .get_or_insert_with(|| frozen_view_map(module, &globals.function_names)),
    );
    let (values, roots, exposed) = provenance(
        function,
        module,
        &frozen_views,
        allocas,
        &instructions,
        back_edge_unchanged,
        &reusable,
    );
    if summarize_memory {
        facts.memory = memory_effects(&instructions, &values);
    }
    if !metadata_needed {
        return facts;
    }
    let callbacks = !roots.is_empty()
        && function.parameters.iter().any(|parameter| {
            !scalar(&parameter.ty, module)
                && module
                    .types()
                    .reaches_with_views(&parameter.ty, |ty| hidden(ty, module))
        });
    let mut loaded_frozen = BTreeSet::new();
    let mut has_clobber = false;
    if !callbacks && roots.values().any(|root| !root.exclusive) {
        for &(_, rhs) in &instructions {
            if let Some((_, address, store)) = access(rhs) {
                if !store {
                    if let Some(root) = values.get(address).copied().and_then(origin_root)
                        && !roots[&root].exclusive
                    {
                        loaded_frozen.insert(root);
                    }
                } else if clobbering_store(address, &values, &exposed) {
                    has_clobber = true;
                }
            } else if clobbering_call(rhs)
                && scalar_slice_call(rhs, module, &values).is_none()
                && frozen_view_call(rhs, &frozen_views).is_none()
            {
                has_clobber = true;
            }
        }
    }
    drop(instructions);
    let scope = if callbacks {
        Scopes {
            by_root: BTreeMap::new(),
            frozen_all: None,
        }
    } else {
        scopes(&roots, &loaded_frozen, has_clobber, globals)
    };
    for line in lines.iter_mut() {
        let (value, rhs) = instruction(line);
        let mut suffix = String::new();
        let call_root = (!scope.by_root.is_empty())
            .then(|| scalar_slice_call(rhs, module, &values))
            .flatten();
        let allocation = rhs.starts_with("call ptr @tz.alloc(");
        if let Some(root) = call_root
            && let Some((own, other)) = scope.by_root.get(&root)
        {
            let _ = write!(suffix, ", !alias.scope !{own}");
            if let Some(other) = other {
                let _ = write!(suffix, ", !noalias !{other}");
            }
        } else if let Some(frozen_all) = scope.frozen_all
            && clobbering_call(rhs)
            && frozen_view_call(rhs, &frozen_views).is_none()
        {
            let _ = write!(suffix, ", !noalias !{frozen_all}");
        }
        if let Some((ty, address, store)) = access(rhs) {
            if !store
                && (is_static_constant(address)
                    || values.get(address) == Some(&Origin::StaticConstant))
            {
                let id = nonnull_meta(globals);
                let _ = write!(suffix, ", !invariant.load !{id}");
            } else if let Some(origin) = values.get(address) {
                // Non-scalar roots have empty storage: their accesses get a scope but no TBAA tag.
                if let Some(root) = origin_root(*origin)
                    && !callbacks
                {
                    if let Some((own, other)) = scope.by_root.get(&root) {
                        let _ = write!(suffix, ", !alias.scope !{own}");
                        if let Some(other) = other {
                            let _ = write!(suffix, ", !noalias !{other}");
                        }
                    }
                    if roots[&root].storage == ty && tbaa_scalar(ty) {
                        let tag = tbaa(globals, ty);
                        let _ = write!(suffix, ", !tbaa !{tag}");
                    }
                } else if store
                    && let Some(frozen_all) = scope.frozen_all
                    && clobbering_store(address, &values, &exposed)
                {
                    let _ = write!(suffix, ", !noalias !{frozen_all}");
                }
                if !store
                    && ty == "ptr"
                    && let Some(value) = value
                    && matches!(
                        values.get(value),
                        Some(Origin::Allocation | Origin::Argument(_))
                    )
                {
                    let id = nonnull_meta(globals);
                    let _ = write!(suffix, ", !nonnull !{id}");
                }
            } else if store
                && let Some(frozen_all) = scope.frozen_all
                && clobbering_store(address, &values, &exposed)
            {
                let _ = write!(suffix, ", !noalias !{frozen_all}");
            }
        }
        if allocation {
            let at = line.find("call ptr @tz.alloc(").unwrap() + "call ".len();
            line.insert_str(at, "nonnull ");
        }
        if !suffix.is_empty() {
            // Keep `, !tz.site !N` last so `llvm_traps::marked` strips it cleanly.
            if let Some(at) = line.rfind(", !tz.site !") {
                line.insert_str(at, &suffix);
            } else {
                line.push_str(&suffix);
            }
        }
    }
    if !scope.by_root.is_empty() {
        // The declaration models dynamic scope state, not ordinary argument memory.
        facts.memory.clear();
        intrinsics.insert("declare void @llvm.experimental.noalias.scope.decl(metadata)".into());
        facts
            .entry_lines
            .extend(scope.by_root.values().map(|(own, _)| {
                format!("call void @llvm.experimental.noalias.scope.decl(metadata !{own})")
            }));
    }
    facts
}

fn local_tokens(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let bytes = text.as_bytes();
    let mut cursor = 0;
    std::iter::from_fn(move || {
        while cursor < bytes.len() {
            match bytes[cursor] {
                b';' => {
                    cursor = bytes.len();
                    return None;
                }
                b'"' => cursor = traps::quoted_end(bytes, cursor).unwrap_or(bytes.len()),
                b'%' => {
                    let start = cursor;
                    cursor += 1;
                    while bytes.get(cursor).is_some_and(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$' | b'-')
                    }) {
                        cursor += 1;
                    }
                    return Some((start, &text[start..cursor]));
                }
                _ => cursor += 1,
            }
        }
        None
    })
}

fn replace_locals(text: &str, aliases: &BTreeMap<String, String>) -> String {
    let mut output = String::new();
    let mut copied = 0;
    for (start, token) in local_tokens(text) {
        if let Some(value) = aliases.get(token) {
            output.push_str(&text[copied..start]);
            output.push_str(value);
            copied = start + token.len();
        }
    }
    output.push_str(&text[copied..]);
    output
}

fn unquoted_local(value: &str) -> bool {
    local_tokens(value)
        .next()
        .is_some_and(|(start, token)| start == 0 && token == value && token.len() > 1)
}

fn integer_ir(ty: &str) -> bool {
    ty.strip_prefix('i').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn private_integer_slots<'a>(lines: &[&'a str]) -> BTreeSet<&'a str> {
    let mut slots: BTreeSet<_> = lines
        .iter()
        .filter_map(|line| {
            let (value, rhs) = instruction(line);
            let ty = rhs.strip_prefix("alloca ")?.split([',', ' ']).next()?;
            integer_ir(ty)
                .then_some(value?)
                .filter(|value| unquoted_local(value))
        })
        .collect();
    let mut escaped = BTreeSet::new();
    for line in lines {
        let (value, rhs) = instruction(line);
        for (_, token) in local_tokens(line) {
            if slots.contains(token)
                && value != Some(token)
                && !access(rhs).is_some_and(|(ty, address, _)| integer_ir(ty) && address == token)
            {
                escaped.insert(token);
            }
        }
    }
    slots.retain(|slot| !escaped.contains(slot));
    slots
}

fn has_duplicate_eligible_call_in_block(
    lines: &[&str],
    eligible: &std::collections::HashSet<&str>,
) -> bool {
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for &line in lines {
        let text = line.trim_start();
        let label = if text.starts_with('"') {
            traps::quoted_end(text.as_bytes(), 0).is_some_and(|end| text[end..].starts_with(':'))
        } else {
            text.split_once(':').is_some_and(|(name, _)| {
                !name.is_empty()
                    && name.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$' | b'-')
                    })
            })
        };
        if label {
            seen.clear();
            continue;
        }
        if !text.contains(" = call ") {
            continue;
        }
        let (_, rhs) = instruction(line);
        if !rhs.starts_with("call ") {
            continue;
        }
        if let Some(call) = traps::callable(rhs, false)
            && eligible.contains(call.name)
            && call.close + 1 == rhs.len()
            && !seen.insert(call.name)
        {
            return true;
        }
    }
    false
}

fn reuse_in_function_opt(
    lines: &[&str],
    eligible: &std::collections::HashSet<&str>,
) -> Option<String> {
    if lines
        .iter()
        .try_fold(BUDGET, |remaining, line| remaining.checked_sub(line.len()))
        .is_none()
        || !has_duplicate_eligible_call_in_block(lines, eligible)
    {
        return None;
    }
    let private = private_integer_slots(lines);
    let mut stored = BTreeMap::new();
    let mut values = BTreeMap::new();
    let mut calls = BTreeMap::<String, String>::new();
    let mut aliases = BTreeMap::new();
    let mut removed = BTreeSet::new();
    for (position, line) in lines.iter().enumerate() {
        let text = line.trim_start();
        let label = if text.starts_with('"') {
            traps::quoted_end(text.as_bytes(), 0).is_some_and(|end| text[end..].starts_with(':'))
        } else {
            text.split_once(':').is_some_and(|(name, _)| {
                !name.is_empty()
                    && name.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$' | b'-')
                    })
            })
        };
        if label {
            calls.clear();
            stored.clear();
        }
        let (value, rhs) = instruction(line);
        // A source scalar is spilled even at -O0. Only slots whose address never escapes may
        // supply a known value across calls; borrowed, atomic and volatile slots never do.
        if let Some((ty, address, storing)) = access(rhs)
            && integer_ir(ty)
            && private.contains(address)
        {
            if storing {
                let contents = rhs
                    .strip_prefix("store ")
                    .and_then(|text| text.split_once(' '))
                    .and_then(|(_, text)| text.split_once(", ptr "))
                    .map(|(value, _)| value);
                match contents {
                    Some(value) if !matches!(value, "undef" | "poison") => {
                        stored.insert(address, replace_locals(value, &values));
                    }
                    _ => {
                        stored.remove(address);
                    }
                }
            } else if let Some(value) = value
                && let Some(contents) = stored.get(address)
            {
                values.insert(value.to_owned(), contents.clone());
            }
        }
        let Some(value) = value else {
            continue;
        };
        if !rhs.starts_with("call ")
            || !unquoted_local(value)
            || value.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        {
            continue;
        }
        let Some(call) = traps::callable(rhs, false) else {
            continue;
        };
        if !eligible.contains(call.name) || call.close + 1 != rhs.len() {
            continue;
        };
        let key = replace_locals(rhs, &values);
        match calls.get(&key) {
            Some(previous) => {
                values.insert(value.to_owned(), previous.clone());
                aliases.insert(value.to_owned(), previous.clone());
                removed.insert(position);
            }
            None => {
                calls.insert(key, value.to_owned());
            }
        }
    }
    if aliases.is_empty() {
        return None;
    }
    // A loop phi can precede the call that supplies its back edge. Rewrite the whole function
    // only after collecting aliases; replacing later lines alone leaves an undefined SSA value.
    Some(
        lines
            .iter()
            .enumerate()
            .filter(|(position, _)| !removed.contains(position))
            .map(|(_, line)| replace_locals(line, &aliases))
            .collect(),
    )
}

#[cfg(test)]
fn reuse_in_function(lines: &[&str], eligible: &BTreeSet<&str>) -> String {
    let set: std::collections::HashSet<&str> = eligible.iter().copied().collect();
    reuse_in_function_opt(lines, &set).unwrap_or_else(|| lines.concat())
}

/// Reuse only an already executed integer-scalar call in its own basic block. Source purity
/// and the independently emitted memory(none) proof are both necessary, never interchangeable.
pub(super) fn reuse_pure_calls(
    module: &CheckedModule,
    function_names: &[String],
    ir: String,
) -> String {
    let pure: std::collections::HashSet<String> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            function.origin.pure
                && function.capture_count == 0
                && !function.is_once
                && function.origin.cpu == 0
                && matches!(function.signature.result, Type::Integer(..))
                && function
                    .signature
                    .parameters
                    .iter()
                    .all(|ty| matches!(ty, Type::Integer(..)))
        })
        .filter_map(|(id, _)| {
            let name = function_names.get(id).map(String::as_str).unwrap_or("");
            (!name.is_empty()).then(|| format!("@tz.fn.{name}"))
        })
        .collect();
    if pure.is_empty() {
        return ir;
    }
    let eligible: std::collections::HashSet<&str> = ir
        .lines()
        .filter(|line| line.starts_with("define internal ") && line.contains(" memory(none)"))
        .filter_map(|line| traps::callable(line, true))
        .map(|call| call.name)
        .filter(|name| pure.contains(*name))
        .collect();
    if eligible.is_empty() {
        return ir;
    }
    // Collect top-level spans `(start..end, is_function)` so untouched functions are copied directly
    // by byte slice and large function lists run across worker threads (PB10).
    let mut spans: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
    let mut cursor = 0usize;
    let bytes = ir.as_bytes();
    while cursor < bytes.len() {
        if ir[cursor..].starts_with("define ") {
            let start = cursor;
            let mut line_start = cursor;
            let mut end = bytes.len();
            while line_start < bytes.len() {
                let nl = bytes[line_start..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(bytes.len(), |pos| line_start + pos + 1);
                let trimmed = ir[line_start..nl].trim_end();
                line_start = nl;
                if trimmed == "}" {
                    end = line_start;
                    break;
                }
            }
            spans.push((start..end, true));
            cursor = end;
        } else {
            let start = cursor;
            while cursor < bytes.len() && !ir[cursor..].starts_with("define ") {
                cursor = bytes[cursor..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(bytes.len(), |pos| cursor + pos + 1);
            }
            spans.push((start..cursor, false));
        }
    }
    let fn_indices: Vec<usize> = spans
        .iter()
        .enumerate()
        .filter_map(|(i, (_, is_fn))| (*is_fn).then_some(i))
        .collect();
    let workers = if fn_indices.len() < 64 {
        1
    } else {
        crate::parallel::active().workers(fn_indices.len(), 16)
    };
    let mut rewrites: Vec<Option<String>> = (0..spans.len()).map(|_| None).collect();
    let mut any_rewritten = false;
    crate::parallel::ordered_for_each(
        fn_indices.len(),
        workers,
        16,
        None,
        |idx| {
            let range = &spans[fn_indices[idx]].0;
            let lines: Vec<&str> = ir[range.clone()].split_inclusive('\n').collect();
            reuse_in_function_opt(&lines, &eligible)
        },
        |idx, item| {
            if let Some(rewritten) = item.get() {
                any_rewritten = true;
                rewrites[fn_indices[idx]] = Some(rewritten);
            }
            std::ops::ControlFlow::Continue(())
        },
    );
    if !any_rewritten {
        return ir;
    }
    let mut output = String::with_capacity(ir.len());
    for (index, (range, _)) in spans.into_iter().enumerate() {
        match rewrites[index].take() {
            Some(rewritten) => output.push_str(&rewritten),
            None => output.push_str(&ir[range]),
        }
    }
    output
}

pub(super) fn reuse_pure_calls_sections(
    module: &CheckedModule,
    function_names: &[String],
    sections: &mut [String],
) {
    let pure: std::collections::HashSet<String> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            function.origin.pure
                && function.capture_count == 0
                && !function.is_once
                && function.origin.cpu == 0
                && matches!(function.signature.result, Type::Integer(..))
                && function
                    .signature
                    .parameters
                    .iter()
                    .all(|ty| matches!(ty, Type::Integer(..)))
        })
        .filter_map(|(id, _)| {
            let name = function_names.get(id).map(String::as_str).unwrap_or("");
            (!name.is_empty()).then(|| format!("@tz.fn.{name}"))
        })
        .collect();
    if pure.is_empty() {
        return;
    }
    let eligible_owned: Vec<String> = sections
        .iter()
        .flat_map(|sec| sec.lines())
        .filter(|line| line.starts_with("define internal ") && line.contains(" memory(none)"))
        .filter_map(|line| traps::callable(line, true))
        .map(|call| call.name)
        .filter(|name| pure.contains(*name))
        .map(str::to_owned)
        .collect();
    if eligible_owned.is_empty() {
        return;
    }
    let eligible: std::collections::HashSet<&str> =
        eligible_owned.iter().map(String::as_str).collect();
    let workers = if sections.len() < 64 {
        1
    } else {
        crate::parallel::active().workers(sections.len(), 16)
    };
    let mut updated: Vec<Option<String>> = (0..sections.len()).map(|_| None).collect();
    crate::parallel::ordered_for_each(
        sections.len(),
        workers,
        16,
        None,
        |idx| {
            let sec = &sections[idx];
            if !sec.contains("define ") {
                return None;
            }
            if !sec.starts_with("define ") || sec.matches("\ndefine ").count() > 0 {
                // Multi-function postamble section: run `reuse_pure_calls` on this small chunk.
                let mut out = String::new();
                let mut cur = 0usize;
                let bytes = sec.as_bytes();
                let mut changed = false;
                while cur < bytes.len() {
                    if sec[cur..].starts_with("define ") {
                        let start = cur;
                        let mut ls = cur;
                        let mut end = bytes.len();
                        while ls < bytes.len() {
                            let nl = bytes[ls..]
                                .iter()
                                .position(|&b| b == b'\n')
                                .map_or(bytes.len(), |p| ls + p + 1);
                            let trimmed = sec[ls..nl].trim_end();
                            ls = nl;
                            if trimmed == "}" {
                                end = ls;
                                break;
                            }
                        }
                        let lines: Vec<&str> = sec[start..end].split_inclusive('\n').collect();
                        if let Some(rewritten) = reuse_in_function_opt(&lines, &eligible) {
                            changed = true;
                            out.push_str(&rewritten);
                        } else {
                            out.push_str(&sec[start..end]);
                        }
                        cur = end;
                    } else {
                        let start = cur;
                        while cur < bytes.len() && !sec[cur..].starts_with("define ") {
                            cur = bytes[cur..]
                                .iter()
                                .position(|&b| b == b'\n')
                                .map_or(bytes.len(), |p| cur + p + 1);
                        }
                        out.push_str(&sec[start..cur]);
                    }
                }
                return changed.then_some(out);
            }
            let lines: Vec<&str> = sec.split_inclusive('\n').collect();
            reuse_in_function_opt(&lines, &eligible)
        },
        |idx, item| {
            if let Some(rewritten) = item.get() {
                updated[idx] = Some(rewritten);
            }
            std::ops::ControlFlow::Continue(())
        },
    );
    for (sec, repl) in sections.iter_mut().zip(updated) {
        if let Some(rewritten) = repl {
            *sec = rewritten;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_reuse_preserves_first_calls_blocks_and_forward_phis() {
        let source = "entry:\n  br label %loop\nloop:\n  %p = phi i64 [ 0, %entry ], [ %v1, %loop ]\n  %v0 = call i64 @f(i64 %p)\n  %v1 = call i64 @f(i64 %p), !dbg !12\n  %v10 = add i64 %v1, 1\n  br label %other\nother: ; a label may carry a comment\n  %v2 = call i64 @f(i64 %p)\n  ret i64 %v2\n";
        let lines: Vec<_> = source.split_inclusive('\n').collect();
        let actual = reuse_in_function(&lines, &BTreeSet::from(["@f"]));
        assert_eq!(actual.matches("call i64 @f").count(), 2);
        assert!(actual.contains("%v0 = call i64 @f(i64 %p)\n"));
        assert!(actual.contains("[ %v0, %loop ]"));
        assert!(actual.contains("%v10 = add i64 %v0, 1"));
        assert!(actual.contains("%v2 = call i64 @f(i64 %p)"));
    }

    #[test]
    fn scalar_reuse_tracks_only_non_escaping_integer_spills() {
        for (middle, count) in [
            ("call void @unrelated()", 1),
            ("store i64 2, ptr %slot", 2),
            ("call void @mutate(ptr %slot)", 2),
            ("%\"esc=ape\" = call i64 @mutate(ptr %slot)", 2),
            (
                "%alias = getelementptr i64, ptr %slot, i64 0\nstore i64 2, ptr %alias",
                2,
            ),
            ("store volatile i64 2, ptr %slot", 2),
            ("store atomic i64 2, ptr %slot seq_cst, align 8", 2),
            ("store ptr %slot, ptr %outside", 2),
        ] {
            let source = format!(
                "entry:\n  %slot = alloca i64, align 8\n  store i64 1, ptr %slot\n  %a = load i64, ptr %slot\n  %first = call i64 @f(i64 %a)\n  {middle}\n  %b = load i64, ptr %slot\n  %second = call i64 @f(i64 %b)\n  ret i64 %second\n"
            );
            let lines: Vec<_> = source.split_inclusive('\n').collect();
            let actual = reuse_in_function(&lines, &BTreeSet::from(["@f"]));
            assert_eq!(actual.matches("call i64 @f").count(), count, "{actual}");
        }
    }

    #[test]
    fn scalar_reuse_rewrites_only_complete_unquoted_ssa_tokens() {
        let aliases = BTreeMap::from([("%v1".into(), "%v0".into())]);
        let source = "%v10 = add i64 %v1, %v11 ; %v1 stays in a comment\n";
        assert_eq!(
            replace_locals(source, &aliases),
            "%v10 = add i64 %v0, %v11 ; %v1 stays in a comment\n"
        );
        let source = "call void @debug(ptr c\"%v1\\22%v1\", i64 %v1)";
        assert_eq!(
            replace_locals(source, &aliases),
            "call void @debug(ptr c\"%v1\\22%v1\", i64 %v0)"
        );
    }

    #[test]
    fn scalar_reuse_leaves_quoted_and_numbered_local_definitions_unchanged() {
        let source = "entry:\n  %0 = call i64 @f(i64 1)\n  %1 = call i64 @f(i64 1)\n  %\"left\" = call i64 @f(i64 1)\n  %\"right\" = call i64 @f(i64 1)\n  ret i64 %1\n";
        let lines: Vec<_> = source.split_inclusive('\n').collect();
        assert_eq!(reuse_in_function(&lines, &BTreeSet::from(["@f"])), source);
        let source = "entry:\n  %\"slot\" = alloca i64, align 8\n  store i64 1, ptr %\"slot\"\n  %a = load i64, ptr %\"slot\"\n  %first = call i64 @f(i64 %a)\n  call void @mutate(ptr %\"slot\")\n  %b = load i64, ptr %\"slot\"\n  %second = call i64 @f(i64 %b)\n  ret i64 %second\n";
        let lines: Vec<_> = source.split_inclusive('\n').collect();
        assert_eq!(reuse_in_function(&lines, &BTreeSet::from(["@f"])), source);
    }

    #[test]
    fn scalar_reuse_normalizes_arguments_but_keeps_different_calls_and_bundles() {
        let source = "entry:\n  %a = call i64 @f(i64 1)\n  %b = call i64 @f(i64 1)\n  %c = call i64 @f(i64 %a)\n  %d = call i64 @f(i64 %b)\n  %e = call i64 @f(i64 2)\n  %f = call i64 @f(i64 2) [ \"deopt\"(i64 0) ]\n  %g = call i64 @other(i64 2)\n  ret i64 %d\n";
        let lines: Vec<_> = source.split_inclusive('\n').collect();
        let actual = reuse_in_function(&lines, &BTreeSet::from(["@f"]));
        assert_eq!(actual.matches("call i64 @f").count(), 4);
        assert!(actual.contains("ret i64 %c"));
        assert!(actual.contains("%f = call i64 @f(i64 2) [ \"deopt\"(i64 0) ]"));
        assert!(actual.contains("%g = call i64 @other(i64 2)"));
        assert_eq!(reuse_in_function(&lines, &BTreeSet::new()), source);
        let large = format!("; {}\n{source}", "x".repeat(BUDGET));
        let lines: Vec<_> = large.split_inclusive('\n').collect();
        assert_eq!(reuse_in_function(&lines, &BTreeSet::from(["@f"])), large);
    }

    fn annotate(source: &str, allocas: &[&str], instructions: &[&str]) -> Vec<String> {
        let module = crate::analyze(source).unwrap();
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "f")
            .unwrap();
        let mut lines = instructions
            .iter()
            .map(|line| (*line).to_owned())
            .collect::<Vec<_>>();
        let mut facts = apply(
            &module,
            0,
            false,
            function,
            &allocas
                .iter()
                .map(|line| (*line).to_owned())
                .collect::<Vec<_>>(),
            &mut lines,
            None,
            &mut Globals::default(),
            &mut BTreeSet::new(),
        );
        facts.entry_lines.extend(lines);
        facts.entry_lines
    }

    #[test]
    fn allocator_reload_nonnull_requires_a_private_single_store_slot() {
        let source = "def f :: unit -> unit = \\unused -> ()";
        let initial = [
            "%allocation = call ptr @tz.alloc(i64 8)",
            "store ptr %allocation, ptr %slot",
            "%loaded = load ptr, ptr %slot",
        ];
        let lines = annotate(source, &["%slot = alloca ptr, align 16"], &initial);
        assert!(lines[0].contains("call nonnull ptr"));
        assert!(lines[2].contains("!nonnull"));
        for instructions in [
            vec![
                initial[0],
                initial[1],
                "store ptr null, ptr %slot",
                initial[2],
            ],
            vec![
                initial[0],
                initial[1],
                "call void @unknown(ptr %slot)",
                initial[2],
            ],
            vec![
                initial[0],
                initial[1],
                "%alias = getelementptr inbounds ptr, ptr %slot, i64 0",
                initial[2],
            ],
        ] {
            assert!(
                !annotate(source, &["%slot = alloca ptr, align 16"], &instructions)
                    .iter()
                    .any(|line| line.contains("!nonnull"))
            );
        }
    }

    #[test]
    fn arbitrary_loaded_pointers_and_changed_reference_spills_have_no_provenance() {
        let source = "def f :: ref i64 -> i64 = \\value -> deref value";
        for instructions in [
            vec![
                "store ptr %p0, ptr %slot",
                "store ptr null, ptr %slot",
                "%loaded = load ptr, ptr %slot",
                "%number = load i64, ptr %loaded",
            ],
            vec![
                "%address = ptrtoint ptr %p0 to i64",
                "%pointer = inttoptr i64 %address to ptr",
                "%number = load i64, ptr %pointer",
            ],
            vec![
                "%pointer = load ptr, ptr %p0",
                "%number = load i64, ptr %pointer",
            ],
        ] {
            let lines = annotate(source, &["%slot = alloca ptr, align 16"], &instructions);
            assert!(
                !lines
                    .iter()
                    .any(|line| line.contains("!tbaa") || line.contains("!nonnull"))
            );
        }
    }

    #[test]
    fn field_buffers_need_a_slot_that_nothing_but_loads_and_contained_steps_use() {
        // PR16: field 0's descriptor is read from its slot, and an element of its buffer written.
        let source = "record S { a: [i64], b: [i64] }\n\
                      def f :: ref mut S -> ref mut [i64..] -> unit = \\s out -> ()";
        let module = crate::analyze(source).unwrap();
        let record = module.records.iter().position(|r| r.name == "Main.S");
        let ty = Type::Record(record.unwrap(), Box::default());
        assert_eq!(llvm_type(&ty, &module), "%tz.record.Main.S");
        let base = [
            "%a = getelementptr inbounds %tz.record.Main.S, ptr %p0, i32 0, i32 0",
            "%da = load %tz.array, ptr %a",
            "%ba = extractvalue %tz.array %da, 0",
            "%ea = getelementptr inbounds i64, ptr %ba, i64 1",
            "store i64 7, ptr %ea",
            "%bo = extractvalue %tz.array %p1, 0",
            "store i64 1, ptr %bo",
        ];
        let element = |allocas: &[&str], extra: &[&str]| {
            let instructions: Vec<_> = extra.iter().chain(&base).copied().collect();
            let lines = annotate(source, allocas, &instructions);
            let line = |start: &str| lines.iter().find(|line| line.starts_with(start)).unwrap();
            // The record's own storage keeps its scope in every case.
            assert!(line("%da = ").contains("!alias.scope"), "{lines:?}");
            line("store i64 7,").contains("!alias.scope")
        };
        assert!(element(&[], &[]));
        // A store to the other field's slot, and a reload of the record from a private slot.
        assert!(element(
            &[],
            &[
                "%b = getelementptr inbounds %tz.record.Main.S, ptr %p0, i32 0, i32 1",
                "store %tz.array zeroinitializer, ptr %b",
            ]
        ));
        let spilled = [
            "store ptr %p0, ptr %slot",
            "%r = load ptr, ptr %slot",
            "%a2 = getelementptr inbounds %tz.record.Main.S, ptr %r, i32 0, i32 0",
            "%d2 = load %tz.array, ptr %a2",
        ];
        assert!(element(&["%slot = alloca ptr, align 16"], &spilled));
        for extra in [
            // The slot of field 0 is written, or written with another type.
            &["store %tz.array zeroinitializer, ptr %a"][..],
            &["store i64 0, ptr %a"],
            // A step that may leave the record, or one through another type.
            &["%x = getelementptr inbounds i8, ptr %p0, i64 16"],
            &["%x = getelementptr inbounds %tz.array, ptr %p0, i32 0, i32 0"],
            // The record or the slot escapes.
            &["call void @g(ptr %p0)"],
            &["%q = phi ptr [ %a, %entry ]"],
            &["store ptr %a, ptr %outside"],
            // A store elsewhere in the record.
            &[
                "%i = getelementptr inbounds %tz.array, ptr %a, i32 0, i32 1",
                "store i64 0, ptr %i",
            ],
        ] {
            assert!(!element(&[], extra), "{extra:?}");
        }
        // The record escapes through a slot that is not private.
        let exposed = ["store ptr %p0, ptr %slot", "call void @g(ptr %slot)"];
        assert!(!element(&["%slot = alloca ptr, align 16"], &exposed));
    }

    #[test]
    fn analysis_budget_exhaustion_omits_optional_facts() {
        let source = "def f :: ref i64 -> i64 = \\value -> deref value";
        let instructions = vec!["%number = load i64, ptr %p0"; BUDGET / 16 + 1];
        let lines = annotate(source, &[], &instructions);
        assert!(!lines.iter().any(|line| line.contains("!tbaa")));
    }

    #[test]
    fn skipped_and_linear_bodies_keep_exact_ir_and_facts() {
        let module = crate::analyze("def f :: i64 -> i64 = \\value -> value").unwrap();
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "f")
            .unwrap();
        for (single_entry, body, result, memory) in [
            (
                true,
                vec!["  %sum = add i64 %p0, 1, !dbg !0", "  ret i64 %sum"],
                "noundef ",
                " memory(none)",
            ),
            (
                true,
                vec![
                    "  br i1 true, label %yes, label %no",
                    "yes:",
                    "  ret i64 %p0",
                    "no:",
                    "  ret i64 0",
                ],
                "noundef ",
                "",
            ),
            (
                false,
                vec!["  %sum = add i64 %p0, 1", "  ret i64 %sum"],
                "",
                "",
            ),
        ] {
            let original: Vec<_> = body.into_iter().map(str::to_owned).collect();
            let mut lines = original.clone();
            let unchanged = vec![false; function.parameters.len()];
            let mut globals = Globals::default();
            let mut intrinsics = BTreeSet::new();
            let facts = apply(
                &module,
                0,
                false,
                function,
                &[],
                &mut lines,
                (!single_entry).then_some(unchanged.as_slice()),
                &mut globals,
                &mut intrinsics,
            );
            assert_eq!(lines, original);
            assert_eq!(facts.parameters, [" noundef"]);
            assert_eq!(facts.result, result);
            assert_eq!(facts.memory, memory);
            assert!(globals.definitions.is_empty());
            assert!(intrinsics.is_empty());
        }
    }

    #[test]
    fn frozen_shared_record_scopes_protect_loads_across_calls_and_skip_non_clobber_intrinsics() {
        let source = "record Engine { tab: [i64], offset: i64 }\n\
                      def f :: ref Engine -> i64 = \\e -> e.offset";
        let instructions = [
            "%a = getelementptr inbounds %tz.record.Main.Engine, ptr %p0, i32 0, i32 0",
            "%da = load %tz.array, ptr %a",
            "%ba = extractvalue %tz.array %da, 0",
            "%ea = getelementptr inbounds i64, ptr %ba, i64 0",
            "%v = load i64, ptr %ea",
            "call void @llvm.trap()",
            "call void @llvm.assume(i1 true)",
            "%r = call i64 @external_sink(i64 %v)",
            "%t = musttail call i64 @other(ptr %p0)",
            "ret i64 %t",
        ];
        let lines = annotate(source, &[], &instructions);
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("noalias.scope.decl"))
                .count(),
            2,
            "{lines:?}"
        );
        let find = |prefix: &str| lines.iter().find(|line| line.starts_with(prefix)).unwrap();
        assert!(find("%da = ").contains("!alias.scope"), "{lines:?}");
        assert!(find("%v = ").contains("!alias.scope"), "{lines:?}");
        assert!(find("%v = ").contains("!tbaa"), "{lines:?}");
        assert!(find("%r = ").contains("!noalias"), "{lines:?}");
        assert!(!find("call void @llvm.trap()").contains("!noalias"));
        assert!(!find("call void @llvm.assume(").contains("!noalias"));
        assert!(!find("%t = musttail call ").contains("!noalias"));
        assert!(!lines.iter().any(|line| line.contains("!invariant.load")));
    }

    #[test]
    fn static_constant_loads_receive_invariant_load_metadata() {
        let source = "def f :: i64 -> i64 = \\i -> i";
        let instructions = [
            "%d = extractvalue %tz.array { ptr @tz.static.0.data, i64 4 }, 0",
            "%e = getelementptr inbounds i64, ptr %d, i64 %p0",
            "%v1 = load i64, ptr %e",
            "%g = getelementptr inbounds %tz.record.Main.Cfg, ptr @tz.static.1, i32 0, i32 0",
            "%arr = load %tz.array, ptr %g",
            "%buf = extractvalue %tz.array %arr, 0",
            "%v2 = load i64, ptr %buf",
            "%v3 = load i64, ptr @tz.static.2",
        ];
        let lines = annotate(source, &[], &instructions);
        for prefix in ["%v1 = ", "%arr = ", "%v2 = ", "%v3 = "] {
            let line = lines.iter().find(|line| line.starts_with(prefix)).unwrap();
            assert!(line.contains("!invariant.load !"), "{line}");
        }
        assert!(!lines.iter().any(|line| line.contains("noalias.scope.decl")));
    }

    #[test]
    fn scalar_vec_field_loads_preserve_scopes_tbaa_and_skip_nonnull() {
        let source = "record Inner { nested: Vec<i64> }\n\
                      record Holder { items: Vec<i64>, inner: Inner }\n\
                      def f :: ref Vec<i64> -> ref Holder -> i64 = \\_v _h -> 0";
        let instructions = [
            "%vp = getelementptr inbounds %tz.vec, ptr %p0, i32 0, i32 0",
            "%vd = load ptr, ptr %vp",
            "%vl = getelementptr inbounds %tz.vec, ptr %p0, i32 0, i32 1",
            "%vn = load i64, ptr %vl",
            "%ve = getelementptr inbounds i64, ptr %vd, i64 0",
            "%vx = load i64, ptr %ve",
            "%hf = getelementptr inbounds %tz.record.Main.Holder, ptr %p1, i32 0, i32 0",
            "%hp = getelementptr inbounds %tz.vec, ptr %hf, i32 0, i32 0",
            "%hd = load ptr, ptr %hp",
            "%he = getelementptr inbounds i64, ptr %hd, i64 0",
            "%hx = load i64, ptr %he",
            "%hi = getelementptr inbounds %tz.record.Main.Holder, ptr %p1, i32 0, i32 1",
            "%hn = getelementptr inbounds %tz.record.Main.Inner, ptr %hi, i32 0, i32 0",
            "%np = getelementptr inbounds %tz.vec, ptr %hn, i32 0, i32 0",
            "%nd = load ptr, ptr %np",
            "%ne = getelementptr inbounds i64, ptr %nd, i64 0",
            "%nx = load i64, ptr %ne",
            "%sink = call i64 @external_sink(i64 %vn)",
            "ret i64 %sink",
        ];
        let lines = annotate(source, &[], &instructions);
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("noalias.scope.decl"))
                .count(),
            5,
            "{lines:?}"
        );
        let find = |prefix: &str| lines.iter().find(|line| line.starts_with(prefix)).unwrap();
        // Descriptor field loads carry the parameter/record scope, never scalar TBAA or `!nonnull`
        // (an empty `Vec` holds a null `data` pointer).
        for prefix in ["%vd = ", "%vn = ", "%hd = ", "%nd = "] {
            let line = find(prefix);
            assert!(line.contains("!alias.scope"), "{line}");
            assert!(!line.contains("!tbaa"), "{line}");
            assert!(!line.contains("!nonnull"), "{line}");
        }
        // Direct and record-field `Vec<i64>` buffers get their own scopes and `i64` TBAA; nested
        // frozen buffers get the shared nested scope without scalar TBAA.
        for prefix in ["%vx = ", "%hx = "] {
            let line = find(prefix);
            assert!(line.contains("!alias.scope"), "{line}");
            assert!(line.contains("!tbaa"), "{line}");
        }
        assert!(find("%nx = ").contains("!alias.scope"));
        assert!(!find("%nx = ").contains("!tbaa"));
        assert!(find("%sink = ").contains("!noalias"));
    }
}
