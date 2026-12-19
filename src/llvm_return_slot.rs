use super::*;

/// The largest union result that gets a return slot. A function that returns a bigger union keeps its `ret`s.
const MAX_SLOT_BYTES: usize = 1024;

/// Whether a function that returns `ty` may return through a slot: a union stored as a first-class
/// aggregate of a tag and a payload (not a bare tag, and not a niche union, which is its payload
/// alone: a `ptr` or a `%tz.string`) of a size that an entry-block `alloca` can hold cheaply. A
/// layout that is a scalar must not match here, because a scalar result never becomes an aggregate
/// `phi`.
pub(super) fn uses_return_slot(ty: &Type, module: &CheckedModule) -> bool {
    let Type::Union(id, arguments) = ty else {
        return false;
    };
    !module.types().recursive(ty)
        && union_layout(*id, arguments, module).is_aggregate()
        && storage_layout(ty, module).0 <= MAX_SLOT_BYTES
}

/// The union exits that a function wrote with `emit_tail`, as they were reported to `note_union_return`.
#[derive(Default)]
pub(super) struct Exits {
    eligible: Option<bool>,
    /// How many `ret` lines may move into the slot.
    count: usize,
    /// An exit may hold the result of a call, so this function keeps all of its `ret`s.
    keeps_ret: bool,
}

impl FunctionEmitter<'_, '_> {
    /// Called right after `emit_tail` wrote the `ret` of `expression`.
    pub(super) fn note_union_return(&mut self, expression: &TypedExpr) {
        let result = &self.function.signature.result;
        let eligible = self.return_exits.eligible.unwrap_or_else(|| {
            // Where LLVM inlines the body, its `ret`s meet in a `phi`, like any branches (PR63).
            uses_return_slot(result, self.module) || self.stays_in_slot(result)
        });
        self.return_exits.eligible = Some(eligible);
        if !eligible {
            return;
        }
        if self.may_leave_through_slot(expression) {
            self.return_exits.count += 1;
        } else {
            self.return_exits.keeps_ret = true;
        }
    }

    /// Whether returning `expression` through the slot keeps LLVM's tail calls. LLVM turns `ret (call f)`
    /// into a sibling call or a loop, which is what lets a mutual recursion, a recursion through a
    /// local, or a continuation-passing recursion over a union run in a constant stack. A slot hides
    /// the call, and no analysis of the call graph proves that a callee cannot lead back: the recursion
    /// may run through a closure that a caller passes as an argument. So an exit that may hold the result
    /// of a call (a call, a pipeline, a local that is not a parameter, a field of such a value, or any
    /// other shape) keeps the `ret`s of its function. An exit that builds a value, or reads one from
    /// storage or from a parameter, has no call to hide.
    fn may_leave_through_slot(&self, expression: &TypedExpr) -> bool {
        matches!(
            expression.kind,
            TypedExprKind::Construct { .. }
                | TypedExprKind::Record(_)
                | TypedExprKind::Tuple(_)
                | TypedExprKind::RecordUpdate { .. }
        ) || self.reads_storage(expression)
    }

    /// Whether `expression` reads a parameter or storage, so that no value that a call or a
    /// constructor produced reaches it, not even as a field.
    fn reads_storage(&self, expression: &TypedExpr) -> bool {
        use TypedExprKind::*;
        match &expression.kind {
            Static(_) | Dereference(_) => true,
            Local(id) => self
                .function
                .parameters
                .iter()
                .any(|parameter| parameter.id == *id && !parameter.mutable),
            Field(value, _) | Index(value, _) | UnionPayload { value, .. } => {
                self.reads_storage(value)
            }
            _ => false,
        }
    }

    /// Called in `emit` after `facts::apply`, so that the facts see the plain `ret`s. Slotting only
    /// some of the exits would leave several `ret`s, which is what the slot removes, so a function
    /// that has to keep one `ret` keeps them all.
    pub(super) fn apply_return_slot(&mut self) {
        self.rewrite_large_aggregates();
        let exits = std::mem::take(&mut self.return_exits);
        if facts::uses_sret_return(&self.function.signature.result, self.module).is_some()
            || exits.keeps_ret
            || exits.count < 2
        {
            return;
        }
        let ty = self.ty(&self.function.signature.result);
        rewrite(&mut self.lines, &mut self.allocas, exits.count, &ty);
    }

    /// A45: Replaces first-class aggregate SSA `load`, `insertvalue`, `extractvalue`, and `store`
    /// instructions on aggregates larger than 4 KiB (`> 4096` bytes) with slot-backed GEP,
    /// `@llvm.memcpy`, and `@llvm.memset` operations so LLVM's unoptimized SelectionDAG never
    /// scalarizes tens of thousands of aggregate leaves.
    fn rewrite_large_aggregates(&mut self) {
        const LARGE_AGGREGATE_BYTES: usize = 4096;

        let mut large_tys = BTreeSet::new();
        let mut field_tys: BTreeMap<(String, usize), String> = BTreeMap::new();
        for (agg, fields) in [
            ("%tz.string", &["ptr", "i64"][..]),
            ("%tz.utf8string", &["ptr", "i64"][..]),
            ("%tz.array", &["ptr", "i64"][..]),
            ("%tz.list", &["ptr", "i64"][..]),
            ("%tz.vec", &["ptr", "i64", "i64"][..]),
            ("%tz.closure", &["ptr", "ptr"][..]),
        ] {
            for (slot, ft) in fields.iter().enumerate() {
                field_tys.insert((agg.into(), slot), (*ft).into());
            }
        }
        fn record_widened_fields(
            owner_llvm: &str,
            ty: &Type,
            path: &[usize],
            module: &CheckedModule,
            field_tys: &mut BTreeMap<(String, usize), String>,
        ) {
            if path.is_empty() {
                return;
            }
            let (first, rest) = (path[0], &path[1..]);
            let pfields = layout::flat_payload_field_types(ty, module);
            for (slot, fty) in pfields.iter().enumerate() {
                if slot == first {
                    let child_llvm = layout::widened_bool_llvm_type(fty, rest, module);
                    field_tys.insert((owner_llvm.to_owned(), slot), child_llvm.clone());
                    record_widened_fields(&child_llvm, fty, rest, module, field_tys);
                } else {
                    field_tys.insert((owner_llvm.to_owned(), slot), llvm_type(fty, module));
                }
            }
            if drop_flag(ty, module).is_some() {
                field_tys.insert((owner_llvm.to_owned(), pfields.len()), "i8".into());
            }
        }
        let mut seen = BTreeSet::new();
        let mut record_type = |ty: &Type| {
            let mut stack = vec![ty.clone()];
            while let Some(cur) = stack.pop() {
                if !seen.insert(cur.clone()) {
                    continue;
                }
                if matches!(
                    cur,
                    Type::FixedArray(..) | Type::Record(..) | Type::Tuple(..) | Type::Union(..)
                ) {
                    let llvm_ty = llvm_type(&cur, self.module);
                    match &cur {
                        Type::FixedArray(el, _) => {
                            field_tys
                                .insert((llvm_ty.clone(), usize::MAX), llvm_type(el, self.module));
                        }
                        Type::Tuple(els) => {
                            for (i, el) in els.iter().enumerate() {
                                field_tys.insert((llvm_ty.clone(), i), llvm_type(el, self.module));
                            }
                        }
                        Type::Record(id, args) if self.module.records[*id].packed.is_none() => {
                            let rfields = self.module.types().record_fields(*id, args);
                            for (i, fty) in rfields.iter().enumerate() {
                                let slot = self.field_slot(&cur, i);
                                field_tys
                                    .insert((llvm_ty.clone(), slot), llvm_type(fty, self.module));
                            }
                            field_tys.insert((llvm_ty.clone(), rfields.len()), "i8".into());
                        }
                        Type::Union(id, args) if !self.module.types().recursive(&cur) => {
                            match union_layout(*id, args, self.module) {
                                UnionLayout::Common(payload) => {
                                    field_tys.insert(
                                        (llvm_ty.clone(), 0),
                                        tag_type(&cur, self.module).into(),
                                    );
                                    field_tys.insert(
                                        (llvm_ty.clone(), 1),
                                        llvm_type(&payload, self.module),
                                    );
                                }
                                UnionLayout::General { unit, units } => {
                                    field_tys.insert(
                                        (llvm_ty.clone(), 0),
                                        tag_type(&cur, self.module).into(),
                                    );
                                    field_tys.insert(
                                        (llvm_ty.clone(), 1),
                                        format!("[{units} x i{}]", 8 * unit),
                                    );
                                }
                                UnionLayout::TagInPadding {
                                    flat_payload: Some((payload, tag_field)),
                                    ..
                                } => {
                                    let pfields =
                                        layout::flat_payload_field_types(&payload, self.module);
                                    for (index, fty) in pfields.iter().enumerate() {
                                        let slot =
                                            if index < tag_field { index } else { index + 1 };
                                        field_tys.insert(
                                            (llvm_ty.clone(), slot),
                                            llvm_type(fty, self.module),
                                        );
                                    }
                                    field_tys.insert(
                                        (llvm_ty.clone(), tag_field),
                                        tag_type(&cur, self.module).into(),
                                    );
                                }
                                UnionLayout::TagInPadding {
                                    unit,
                                    units,
                                    flat_payload: None,
                                    ..
                                } => {
                                    field_tys.insert(
                                        (llvm_ty.clone(), 0),
                                        format!("[{units} x i{}]", 8 * unit),
                                    );
                                }
                                UnionLayout::Niche { niche, payload, .. }
                                    if niche.needs_widened_type() =>
                                {
                                    record_widened_fields(
                                        &llvm_ty,
                                        &payload,
                                        &niche.field_path,
                                        self.module,
                                        &mut field_tys,
                                    );
                                }
                                UnionLayout::Enum | UnionLayout::Niche { .. } => {}
                            }
                        }
                        _ => {}
                    }
                    if layout_bound(&cur, self.module, false).0 > LARGE_AGGREGATE_BYTES
                        && !self
                            .lines
                            .iter()
                            .any(|l| l.contains(&format!(" = phi {llvm_ty} ")))
                    {
                        large_tys.insert(llvm_ty);
                    }
                }
                match cur {
                    Type::FixedArray(el, _)
                    | Type::Array(el)
                    | Type::List(el)
                    | Type::Vec(el)
                    | Type::Reference(el, _)
                    | Type::Shared(el, _)
                    | Type::Once(el) => stack.push(*el),
                    Type::Tuple(els) => stack.extend(els),
                    Type::Record(id, args) => {
                        stack.extend(self.module.types().record_fields(id, &args));
                    }
                    Type::Union(id, args) => {
                        stack.extend(
                            self.module
                                .types()
                                .union_payloads(id, &args)
                                .into_iter()
                                .flatten(),
                        );
                    }
                    _ => {}
                }
            }
        };
        for param in &self.function.parameters {
            record_type(&param.ty);
        }
        record_type(&self.function.signature.result);
        fn walk_expr_tys(expr: &TypedExpr, f: &mut impl FnMut(&Type)) {
            f(&expr.ty);
            if let TypedExprKind::Block { bindings, .. } = &expr.kind {
                for (local, _) in bindings {
                    f(&local.ty);
                }
            }
            if let TypedExprKind::Match(m) = &expr.kind {
                f(&m.local.ty);
                for arm in &m.arms {
                    for alt in &arm.alternatives {
                        for (b, _) in &alt.bindings {
                            f(&b.ty);
                        }
                    }
                }
            }
            let _ = expr.try_for_each_child(&mut |child| {
                walk_expr_tys(child, f);
                Ok(())
            });
        }
        walk_expr_tys(&self.function.body, &mut record_type);
        if large_tys.is_empty() {
            return;
        }

        let width = if self.globals.wasm && !self.globals.memory64 {
            "i32"
        } else {
            "i64"
        };
        let mut uses: BTreeMap<String, usize> = BTreeMap::new();
        for line in &self.lines {
            let body = line.trim_start();
            let rhs = body.split_once(" = ").map_or(body, |(_, r)| r);
            let bytes = rhs.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'%' {
                    let start = i;
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'"' {
                        i += 1;
                        while i < bytes.len() && bytes[i] != b'"' {
                            i += 1;
                        }
                        if i < bytes.len() {
                            i += 1;
                        }
                    } else {
                        while i < bytes.len()
                            && (bytes[i].is_ascii_alphanumeric()
                                || matches!(bytes[i], b'.' | b'_' | b'$'))
                        {
                            i += 1;
                        }
                    }
                    let token = &rhs[start..i];
                    *uses.entry(token.to_owned()).or_insert(0) += 1;
                } else {
                    i += 1;
                }
            }
        }

        let mut next_id = 0usize;
        let mut fresh = || {
            let name = format!("%tz.lagg.{next_id}");
            next_id += 1;
            name
        };
        let mut used_memcpy = false;
        let mut used_memset = false;
        let emit_sizeof = |ty: &str, out: &mut Vec<String>, fresh: &mut dyn FnMut() -> String| {
            let gep = fresh();
            let sz = fresh();
            out.push(format!("  {gep} = getelementptr {ty}, ptr null, i32 1"));
            out.push(format!("  {sz} = ptrtoint ptr {gep} to {width}"));
            sz
        };

        let old_lines = std::mem::take(&mut self.lines);
        let mut out = Vec::with_capacity(old_lines.len());
        let mut ptr_of: BTreeMap<String, (String, String)> = BTreeMap::new();

        fn split_dbg(s: &str) -> (&str, String) {
            if let Some((before, dbg)) = s.rsplit_once(", !dbg !") {
                (before, format!(", !dbg !{dbg}"))
            } else {
                (s, String::new())
            }
        }

        let is_adjacent_single_use = |idx: usize, ssa: &str| -> bool {
            if uses.get(ssa).copied().unwrap_or(0) != 1 {
                return false;
            }
            let Some(next_line) = old_lines.get(idx + 1) else {
                return false;
            };
            let nb = next_line.trim_start();
            nb.starts_with("store ") && mentions_ssa(nb, ssa)
        };

        fn split_trailing_indices(mut s: &str) -> Option<(&str, Vec<usize>)> {
            let mut indices = Vec::new();
            while let Some((before, tail)) = s.rsplit_once(", ") {
                if let Ok(idx) = tail.trim().parse::<usize>() {
                    indices.push(idx);
                    s = before;
                } else {
                    break;
                }
            }
            if indices.is_empty() {
                return None;
            }
            indices.reverse();
            Some((s, indices))
        }

        // 1. `%dst = load TY, ptr SRC[, !...]`
        for (idx, line) in old_lines.iter().enumerate() {
            let trimmed = line.trim_start();
            let (core, dbg) = split_dbg(trimmed);

            if let Some((lhs, rhs)) = core.split_once(" = load ")
                && let Some((ty, rest)) = rhs.split_once(", ptr ")
                && large_tys.contains(ty)
            {
                let src = rest.split(',').next().unwrap().trim();
                if src.starts_with("@tz.static.") || is_adjacent_single_use(idx, lhs) {
                    ptr_of.insert(lhs.to_owned(), (src.to_owned(), ty.to_owned()));
                } else {
                    let snap = fresh();
                    self.allocas.push(format!("{snap} = alloca {ty}, align 16"));
                    let sz = emit_sizeof(ty, &mut out, &mut fresh);
                    used_memcpy = true;
                    out.push(format!(
                        "  call void @llvm.memcpy.p0.p0.{width}(ptr {snap}, ptr {src}, {width} {sz}, i1 false){dbg}"
                    ));
                    ptr_of.insert(lhs.to_owned(), (snap, ty.to_owned()));
                }
                continue;
            }

            // 2. `%dst = insertvalue REC BASE, FIELD_TY VAL, IDX[, IDX2, ...]`
            if let Some((lhs, rhs)) = core.split_once(" = insertvalue ")
                && let Some(ty) = large_tys
                    .iter()
                    .find(|t| rhs.starts_with(&format!("{t} ")))
                    .cloned()
            {
                let after_ty = &rhs[ty.len() + 1..];
                if let Some((base, field_part)) = after_ty.split_once(", ")
                    && let Some((field_and_val, indices)) = split_trailing_indices(field_part)
                {
                    let slot = if base == "zeroinitializer" {
                        let s = fresh();
                        self.allocas.push(format!("{s} = alloca {ty}, align 16"));
                        let sz = emit_sizeof(&ty, &mut out, &mut fresh);
                        used_memset = true;
                        out.push(format!(
                            "  call void @llvm.memset.p0.{width}(ptr {s}, i8 0, {width} {sz}, i1 false){dbg}"
                        ));
                        s
                    } else if let Some((prev_slot, _)) = ptr_of.get(base).cloned() {
                        if prev_slot.starts_with("%tz.lagg.")
                            && uses.get(base).copied().unwrap_or(0) == 1
                        {
                            prev_slot
                        } else {
                            let s = fresh();
                            self.allocas.push(format!("{s} = alloca {ty}, align 16"));
                            let sz = emit_sizeof(&ty, &mut out, &mut fresh);
                            used_memcpy = true;
                            out.push(format!(
                                "  call void @llvm.memcpy.p0.p0.{width}(ptr {s}, ptr {prev_slot}, {width} {sz}, i1 false){dbg}"
                            ));
                            s
                        }
                    } else {
                        let s = fresh();
                        self.allocas.push(format!("{s} = alloca {ty}, align 16"));
                        out.push(format!("  store {ty} {base}, ptr {s}{dbg}"));
                        s
                    };

                    if let Some((fty, fval)) = split_typed_operand(field_and_val) {
                        let gep_indices = indices
                            .iter()
                            .map(|i| format!("i32 {i}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let fptr = fresh();
                        out.push(format!(
                            "  {fptr} = getelementptr inbounds {ty}, ptr {slot}, i32 0, {gep_indices}"
                        ));
                        if fval == "zeroinitializer" && large_tys.contains(fty) {
                            let fsz = emit_sizeof(fty, &mut out, &mut fresh);
                            used_memset = true;
                            out.push(format!(
                                "  call void @llvm.memset.p0.{width}(ptr {fptr}, i8 0, {width} {fsz}, i1 false){dbg}"
                            ));
                        } else if let Some((vptr, _)) = ptr_of.get(fval).cloned() {
                            let fsz = emit_sizeof(fty, &mut out, &mut fresh);
                            used_memcpy = true;
                            out.push(format!(
                                "  call void @llvm.memcpy.p0.p0.{width}(ptr {fptr}, ptr {vptr}, {width} {fsz}, i1 false){dbg}"
                            ));
                        } else {
                            out.push(format!("  store {fty} {fval}, ptr {fptr}{dbg}"));
                        }
                        ptr_of.insert(lhs.to_owned(), (slot, ty));
                        continue;
                    }
                }
            }

            // 3. `%dst = extractvalue REC AGG, IDX[, IDX2, ...]` where `AGG` is in `ptr_of`
            if let Some((lhs, rhs)) = core.split_once(" = extractvalue ")
                && let Some(ty) = large_tys
                    .iter()
                    .find(|t| rhs.starts_with(&format!("{t} ")))
                    .cloned()
            {
                let after_ty = &rhs[ty.len() + 1..];
                if let Some((agg_val, indices)) = split_trailing_indices(after_ty)
                    && let Some((agg_ptr, _)) = ptr_of.get(agg_val.trim()).cloned()
                    && let Some(fty) = indices.iter().try_fold(ty.clone(), |cur_ty, &idx_num| {
                        field_tys
                            .get(&(cur_ty.clone(), idx_num))
                            .or_else(|| field_tys.get(&(cur_ty, usize::MAX)))
                            .cloned()
                    })
                {
                    let gep_indices = indices
                        .iter()
                        .map(|i| format!("i32 {i}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let fptr = fresh();
                    out.push(format!(
                        "  {fptr} = getelementptr inbounds {ty}, ptr {agg_ptr}, i32 0, {gep_indices}"
                    ));
                    if large_tys.contains(&fty) {
                        let snap = fresh();
                        self.allocas
                            .push(format!("{snap} = alloca {fty}, align 16"));
                        let fsz = emit_sizeof(&fty, &mut out, &mut fresh);
                        used_memcpy = true;
                        out.push(format!(
                            "  call void @llvm.memcpy.p0.p0.{width}(ptr {snap}, ptr {fptr}, {width} {fsz}, i1 false){dbg}"
                        ));
                        ptr_of.insert(lhs.to_owned(), (snap, fty));
                    } else if uses.get(lhs).copied().unwrap_or(0) > 0 {
                        out.push(format!("  {lhs} = load {fty}, ptr {fptr}{dbg}"));
                    }
                    continue;
                }
            }

            // 4. `store TY VAL, ptr DST`
            if let Some(rest) = core.strip_prefix("store ")
                && let Some((typed_val, dst_part)) = rest.rsplit_once(", ptr ")
                && let Some(ty) = large_tys
                    .iter()
                    .find(|t| typed_val.starts_with(&format!("{t} ")))
                    .cloned()
            {
                let val = typed_val[ty.len() + 1..].trim();
                let dst = dst_part.split(',').next().unwrap().trim();
                if val == "zeroinitializer" {
                    let sz = emit_sizeof(&ty, &mut out, &mut fresh);
                    used_memset = true;
                    out.push(format!(
                        "  call void @llvm.memset.p0.{width}(ptr {dst}, i8 0, {width} {sz}, i1 false){dbg}"
                    ));
                    continue;
                }
                if let Some((src_ptr, _)) = ptr_of.get(val).cloned() {
                    if src_ptr != dst {
                        let sz = emit_sizeof(&ty, &mut out, &mut fresh);
                        used_memcpy = true;
                        out.push(format!(
                            "  call void @llvm.memcpy.p0.p0.{width}(ptr {dst}, ptr {src_ptr}, {width} {sz}, i1 false){dbg}"
                        ));
                    }
                    continue;
                }
            }

            // 5. Fallback: materialize any `ptr_of` SSA value referenced by an unhandled instruction.
            // Mint a fresh SSA temporary per referencing line so multi-branch code (such as
            // devirtualized `dyn_dispatch`) never redefines the same SSA local across sibling blocks.
            let mut rewritten = line.clone();
            for (ssa, (src_ptr, ty)) in &ptr_of {
                if mentions_ssa(&rewritten, ssa)
                    && !rewritten.trim_start().starts_with(&format!("{ssa} = "))
                {
                    let tmp = fresh();
                    out.push(format!("  {tmp} = load {ty}, ptr {src_ptr}"));
                    rewritten = replace_ssa(&rewritten, ssa, &tmp);
                }
            }
            out.push(rewritten);
        }

        if used_memcpy {
            self.intrinsics.insert(format!(
                "declare void @llvm.memcpy.p0.p0.{width}(ptr noalias writeonly, ptr noalias readonly, {width}, i1 immarg)"
            ));
        }
        if used_memset {
            self.intrinsics.insert(format!(
                "declare void @llvm.memset.p0.{width}(ptr writeonly, i8, {width}, i1 immarg)"
            ));
        }
        self.lines = out;
    }
}

fn is_ssa_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$' | b'"')
}

fn mentions_ssa(text: &str, needle: &str) -> bool {
    let bytes = text.as_bytes();
    let mut offset = 0;
    while let Some(rel) = text[offset..].find(needle) {
        let pos = offset + rel;
        let end = pos + needle.len();
        let after_ok = bytes.get(end).is_none_or(|&b| !is_ssa_ident_byte(b));
        if after_ok {
            return true;
        }
        offset = pos + 1;
    }
    false
}

fn replace_ssa(text: &str, needle: &str, replacement: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut offset = 0;
    while let Some(rel) = text[offset..].find(needle) {
        let pos = offset + rel;
        let end = pos + needle.len();
        let after_ok = bytes.get(end).is_none_or(|&b| !is_ssa_ident_byte(b));
        if after_ok {
            out.push_str(&text[offset..pos]);
            out.push_str(replacement);
            offset = end;
        } else {
            out.push_str(&text[offset..pos + 1]);
            offset = pos + 1;
        }
    }
    out.push_str(&text[offset..]);
    out
}

fn split_typed_operand(s: &str) -> Option<(&str, &str)> {
    let s = s.trim();
    let idx = s.rfind(' ')?;
    Some((s[..idx].trim(), s[idx + 1..].trim()))
}

/// Moves each `ret` of `lines` into `%tz.return.slot` and adds the shared `tz.return` block. The
/// exits are found in the final lines, because `facts::apply` puts scope declarations in front of the
/// body. Everything stays as it was unless the function has exactly `exits` `ret` lines, all of them of
/// type `ty`.
fn rewrite(lines: &mut Vec<String>, allocas: &mut Vec<String>, exits: usize, ty: &str) -> bool {
    let prefix = format!("  ret {ty} ");
    let returns: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.starts_with("  ret "))
        .map(|(index, _)| index)
        .collect();
    if exits == 0
        || returns.len() != exits
        || returns
            .iter()
            .any(|&index| !lines[index].starts_with(&prefix))
    {
        return false;
    }
    allocas.push(format!("%tz.return.slot = alloca {ty}, align 16"));
    let mut rewritten = Vec::with_capacity(lines.len() + exits + 3);
    let mut next = returns.iter().copied().peekable();
    for (index, line) in std::mem::take(lines).into_iter().enumerate() {
        if next.next_if_eq(&index).is_none() {
            rewritten.push(line);
            continue;
        }
        let operand = &line[prefix.len()..];
        // `instruction` appends the debug location, which both new instructions keep.
        let (value, location) = operand
            .rsplit_once(", !dbg !")
            .map_or((operand, String::new()), |(value, scope)| {
                (value, format!(", !dbg !{scope}"))
            });
        rewritten.push(format!(
            "  store {ty} {value}, ptr %tz.return.slot{location}"
        ));
        rewritten.push(format!("  br label %tz.return{location}"));
    }
    rewritten.push("tz.return:".to_owned());
    rewritten.push(format!(
        "  %tz.return.value = load {ty}, ptr %tz.return.slot"
    ));
    rewritten.push(format!("  ret {ty} %tz.return.value"));
    *lines = rewritten;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const TY: &str = "%\"tz.union.Maybe.Maybe[i64]\"";

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn moves_every_exit_through_one_slot() {
        let mut body = lines(&[
            "  br i1 %v0, label %b0, label %b1",
            "b0:",
            "  ret %\"tz.union.Maybe.Maybe[i64]\" %v1",
            "b1:",
            "  ret %\"tz.union.Maybe.Maybe[i64]\" zeroinitializer",
        ]);
        let mut allocas = vec!["%v9 = alloca i64, align 16".to_owned()];
        assert!(rewrite(&mut body, &mut allocas, 2, TY));
        assert_eq!(
            allocas,
            [
                "%v9 = alloca i64, align 16".to_owned(),
                format!("%tz.return.slot = alloca {TY}, align 16"),
            ]
        );
        assert_eq!(
            body,
            lines(&[
                "  br i1 %v0, label %b0, label %b1",
                "b0:",
                &format!("  store {TY} %v1, ptr %tz.return.slot"),
                "  br label %tz.return",
                "b1:",
                &format!("  store {TY} zeroinitializer, ptr %tz.return.slot"),
                "  br label %tz.return",
                "tz.return:",
                &format!("  %tz.return.value = load {TY}, ptr %tz.return.slot"),
                &format!("  ret {TY} %tz.return.value"),
            ])
        );
    }

    #[test]
    fn keeps_the_debug_location_of_each_exit() {
        let mut body = lines(&[
            &format!("  ret {TY} %v3, !dbg !7"),
            "b1:",
            &format!("  ret {TY} %v4, !dbg !8"),
        ]);
        let mut allocas = Vec::new();
        assert!(rewrite(&mut body, &mut allocas, 2, TY));
        assert_eq!(
            body[..2],
            [
                format!("  store {TY} %v3, ptr %tz.return.slot, !dbg !7"),
                "  br label %tz.return, !dbg !7".to_owned(),
            ]
        );
        assert_eq!(
            body[3..5],
            [
                format!("  store {TY} %v4, ptr %tz.return.slot, !dbg !8"),
                "  br label %tz.return, !dbg !8".to_owned(),
            ]
        );
        assert_eq!(body.len(), 8);
    }

    #[test]
    fn finds_the_exits_behind_lines_that_facts_put_in_front() {
        let scope = "  call void @llvm.experimental.noalias.scope.decl(metadata !3)";
        let mut body = lines(&[
            scope,
            scope,
            "  br i1 %v0, label %b0, label %b1",
            "b0:",
            &format!("  ret {TY} %v1"),
            "b1:",
            &format!("  ret {TY} zeroinitializer"),
        ]);
        let mut allocas = Vec::new();
        assert!(rewrite(&mut body, &mut allocas, 2, TY));
        assert_eq!(body[..2], [scope.to_owned(), scope.to_owned()]);
        assert_eq!(body[4], format!("  store {TY} %v1, ptr %tz.return.slot"));
        assert_eq!(
            body[7],
            format!("  store {TY} zeroinitializer, ptr %tz.return.slot")
        );
        assert_eq!(body.len(), 12);
    }

    #[test]
    fn leaves_the_function_alone_unless_it_has_exactly_the_reported_rets_of_the_result_type() {
        let plain = lines(&[
            &format!("  ret {TY} %v1"),
            "b1:",
            &format!("  ret {TY} %v2"),
        ]);
        let other = lines(&[
            &format!("  ret {TY} %v1"),
            "b1:",
            "  ret %\"tz.union.Result.Result[i64,i64]\" %v2",
        ]);
        // No exit was reported, one more or one fewer than the lines hold, or a `ret` of another type.
        for (body, exits) in [(&plain, 0), (&plain, 1), (&plain, 3), (&other, 2)] {
            let mut copy = body.clone();
            let mut allocas = Vec::new();
            assert!(!rewrite(&mut copy, &mut allocas, exits, TY));
            assert_eq!(&copy, body);
            assert!(allocas.is_empty());
        }
    }
}
