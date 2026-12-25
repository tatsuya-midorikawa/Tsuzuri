use super::*;

/// PR23: Outlined `cold noinline` slow-path growth helper shared by `Vec.push` and `Vec.push_mut`.
/// Takes `(data, capacity, elem_size)` when `length == capacity` and returns `{ new_data,
/// new_capacity }`, keeping the .NET `List<T>` growth rule (0 -> 4, otherwise `capacity * 2`) and
/// trapping with `TrapKind::AllocationSize` when doubling or byte-size multiplication overflows
/// `i64::MAX`.
pub(super) fn emit_vec_grow_one(
    module: &CheckedModule,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
) -> String {
    let function = &module.functions[0];
    let mut emitter = FunctionEmitter::new(
        module,
        function,
        0,
        builtins,
        intrinsics,
        globals,
        specializations,
    );
    let fits = emitter.value("icmp ule i64 %arg1, 4611686018427387903");
    emitter.guard(&fits, TrapKind::AllocationSize);
    let empty = emitter.value("icmp eq i64 %arg1, 0");
    let doubled = emitter.value("mul i64 %arg1, 2");
    let next_capacity = emitter.value(format!("select i1 {empty}, i64 4, i64 {doubled}"));
    let zero = emitter.value("icmp eq i64 %arg2, 0");
    let stride = emitter.value(format!("select i1 {zero}, i64 1, i64 %arg2"));
    let limit = emitter.value(format!("udiv i64 {}, {stride}", i64::MAX));
    let valid = emitter.value(format!("icmp ule i64 {next_capacity}, {limit}"));
    emitter.guard(&valid, TrapKind::AllocationSize);
    let old_size = emitter.value(format!("mul i64 %arg1, {stride}"));
    let new_size = emitter.value(format!("mul i64 {next_capacity}, {stride}"));
    let data = emitter.value(format!(
        "call ptr @tz.realloc(ptr %arg0, i64 {old_size}, i64 {new_size})"
    ));
    let pair = emitter.value(format!(
        "insertvalue {{ ptr, i64 }} zeroinitializer, ptr {data}, 0"
    ));
    let pair = emitter.value(format!(
        "insertvalue {{ ptr, i64 }} {pair}, i64 {next_capacity}, 1"
    ));
    emitter.instruction(format!("ret {{ ptr, i64 }} {pair}"));
    emitter.auxiliary_with(
        "{ ptr, i64 } @tz.vec.grow_one(ptr %arg0, i64 %arg1, i64 %arg2)",
        "cold noinline nounwind",
    )
}

/// D24: Shared LZ77 periodic overlapping repeat-copy kernel `@tz.bytes.repeat_copy(ptr %dst, i64 %distance, i64 %count)`.
/// Assumes `distance >= 1`, `count >= 0`, `[dst - distance, dst)` is readable/initialized, and `[dst, dst + count)` is
/// writable; never reads outside `[dst - distance, dst + count)` and never overwrites past `dst + count`.
pub(super) fn emit_bytes_repeat_copy(
    module: &CheckedModule,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
) -> String {
    use std::fmt::Write as _;
    let swizzle_fn = if globals.wasm_simd128 {
        Some("@llvm.wasm.swizzle")
    } else if !globals.wasm && crate::target::current_platform().aarch64() {
        Some("@llvm.aarch64.neon.tbl1.v16i8")
    } else if !globals.wasm && crate::target::native_x86_simd() >= 1 {
        Some("@llvm.x86.ssse3.pshuf.b.128")
    } else {
        None
    };
    let vector16 = !globals.wasm || globals.wasm_simd128;
    let copy16 = |emitter: &mut FunctionEmitter<'_, '_>, dst: &str, src: &str| {
        if vector16 {
            let v = emitter.value(format!("load <16 x i8>, ptr {src}, align 1"));
            emitter.instruction(format!("store <16 x i8> {v}, ptr {dst}, align 1"));
        } else {
            let lo = emitter.value(format!("load i64, ptr {src}, align 1"));
            let src_hi = emitter.value(format!("getelementptr inbounds i8, ptr {src}, i64 8"));
            let hi = emitter.value(format!("load i64, ptr {src_hi}, align 1"));
            emitter.instruction(format!("store i64 {lo}, ptr {dst}, align 1"));
            let dst_hi = emitter.value(format!("getelementptr inbounds i8, ptr {dst}, i64 8"));
            emitter.instruction(format!("store i64 {hi}, ptr {dst_hi}, align 1"));
        }
    };
    let write_small_from_buf =
        |emitter: &mut FunctionEmitter<'_, '_>, buf: &str, dst: &str, rem: &str, done: &str| {
            let b_8_15 = emitter.label();
            let b_1_7 = emitter.label();
            let b_4_7 = emitter.label();
            let b_1_3 = emitter.label();
            let b_2_3 = emitter.label();
            let b_1 = emitter.label();
            let ge8 = emitter.value(format!("icmp uge i64 {rem}, 8"));
            emitter.branch(&ge8, &b_8_15, &b_1_7);
            emitter.begin(&b_8_15);
            let w0 = emitter.value(format!("load i64, ptr {buf}, align 16"));
            let off = emitter.value(format!("sub i64 {rem}, 8"));
            let s1 = emitter.value(format!("getelementptr inbounds i8, ptr {buf}, i64 {off}"));
            let w1 = emitter.value(format!("load i64, ptr {s1}, align 1"));
            emitter.instruction(format!("store i64 {w0}, ptr {dst}, align 1"));
            let d1 = emitter.value(format!("getelementptr inbounds i8, ptr {dst}, i64 {off}"));
            emitter.instruction(format!("store i64 {w1}, ptr {d1}, align 1"));
            emitter.jump(done);
            emitter.begin(&b_1_7);
            let ge4 = emitter.value(format!("icmp uge i64 {rem}, 4"));
            emitter.branch(&ge4, &b_4_7, &b_1_3);
            emitter.begin(&b_4_7);
            let w0 = emitter.value(format!("load i32, ptr {buf}, align 16"));
            let off = emitter.value(format!("sub i64 {rem}, 4"));
            let s1 = emitter.value(format!("getelementptr inbounds i8, ptr {buf}, i64 {off}"));
            let w1 = emitter.value(format!("load i32, ptr {s1}, align 1"));
            emitter.instruction(format!("store i32 {w0}, ptr {dst}, align 1"));
            let d1 = emitter.value(format!("getelementptr inbounds i8, ptr {dst}, i64 {off}"));
            emitter.instruction(format!("store i32 {w1}, ptr {d1}, align 1"));
            emitter.jump(done);
            emitter.begin(&b_1_3);
            let ge2 = emitter.value(format!("icmp uge i64 {rem}, 2"));
            emitter.branch(&ge2, &b_2_3, &b_1);
            emitter.begin(&b_2_3);
            let w0 = emitter.value(format!("load i16, ptr {buf}, align 16"));
            let off = emitter.value(format!("sub i64 {rem}, 2"));
            let s1 = emitter.value(format!("getelementptr inbounds i8, ptr {buf}, i64 {off}"));
            let w1 = emitter.value(format!("load i16, ptr {s1}, align 1"));
            emitter.instruction(format!("store i16 {w0}, ptr {dst}, align 1"));
            let d1 = emitter.value(format!("getelementptr inbounds i8, ptr {dst}, i64 {off}"));
            emitter.instruction(format!("store i16 {w1}, ptr {d1}, align 1"));
            emitter.jump(done);
            emitter.begin(&b_1);
            let b0 = emitter.value(format!("load i8, ptr {buf}, align 16"));
            emitter.instruction(format!("store i8 {b0}, ptr {dst}, align 1"));
            emitter.jump(done);
        };

    let function = &module.functions[0];
    let mut emitter = FunctionEmitter::new(
        module,
        function,
        0,
        builtins,
        intrinsics,
        globals,
        specializations,
    );
    let ret_done = emitter.label();
    let non_zero = emitter.label();
    let non_overlap = emitter.label();
    let overlap = emitter.label();
    let rle_one = emitter.label();
    let dist_gt1 = emitter.label();
    let dist_ge16 = emitter.label();
    let dist_2_15 = emitter.label();
    let ge16_entry = emitter.label();

    let is_zero = emitter.value("icmp eq i64 %arg2, 0");
    emitter.branch(&is_zero, &ret_done, &non_zero);

    emitter.begin(&non_zero);
    let disjoint = emitter.value("icmp uge i64 %arg1, %arg2");
    emitter.branch(&disjoint, &non_overlap, &overlap);

    emitter.begin(&non_overlap);
    let neg_d0 = emitter.value("sub i64 0, %arg1");
    let src0 = emitter.value(format!(
        "getelementptr inbounds i8, ptr %arg0, i64 {neg_d0}"
    ));
    let (width, bytes) = if emitter.globals.wasm && !emitter.globals.memory64 {
        ("i32", emitter.value("trunc i64 %arg2 to i32"))
    } else {
        ("i64", "%arg2".to_owned())
    };
    emitter.intrinsics.insert(format!(
        "declare void @llvm.memcpy.p0.p0.{width}(ptr noalias writeonly, ptr noalias readonly, {width}, i1 immarg)"
    ));
    emitter.instruction(format!(
        "call void @llvm.memcpy.p0.p0.{width}(ptr %arg0, ptr {src0}, {width} {bytes}, i1 false)"
    ));
    emitter.jump(&ret_done);

    emitter.begin(&overlap);
    let is_one = emitter.value("icmp eq i64 %arg1, 1");
    emitter.branch(&is_one, &rle_one, &dist_gt1);

    emitter.begin(&rle_one);
    let prev = emitter.value("getelementptr inbounds i8, ptr %arg0, i64 -1");
    let fill_byte = emitter.value(format!("load i8, ptr {prev}, align 1"));
    emitter.memset_bytes("%arg0", &fill_byte, "%arg2");
    emitter.jump(&ret_done);

    emitter.begin(&dist_gt1);
    let ge16 = emitter.value("icmp uge i64 %arg1, 16");
    emitter.branch(&ge16, &dist_ge16, &dist_2_15);

    emitter.begin(&dist_ge16);
    let pred_dist_ge16 = emitter.block.clone();
    emitter.jump(&ge16_entry);

    emitter.begin(&dist_2_15);
    let neg_d = emitter.value("sub i64 0, %arg1");
    let src = emitter.value(format!("getelementptr inbounds i8, ptr %arg0, i64 {neg_d}"));
    let seed_8_15 = emitter.label();
    let seed_2_7 = emitter.label();
    let seed_4_7 = emitter.label();
    let seed_2_3 = emitter.label();
    let seed_done = emitter.label();
    let d_ge8 = emitter.value("icmp uge i64 %arg1, 8");
    emitter.branch(&d_ge8, &seed_8_15, &seed_2_7);

    emitter.begin(&seed_8_15);
    let lo8 = emitter.value(format!("load i64, ptr {src}, align 1"));
    let off8 = emitter.value("sub i64 %arg1, 8");
    let p_hi8 = emitter.value(format!("getelementptr inbounds i8, ptr {src}, i64 {off8}"));
    let raw_hi8 = emitter.value(format!("load i64, ptr {p_hi8}, align 1"));
    let is8 = emitter.value("icmp eq i64 %arg1, 8");
    let rem8 = emitter.value("sub i64 16, %arg1");
    let safe8 = emitter.value(format!("select i1 {is8}, i64 0, i64 {rem8}"));
    let sh8 = emitter.value(format!("shl i64 {safe8}, 3"));
    let shr_hi8 = emitter.value(format!("lshr i64 {raw_hi8}, {sh8}"));
    let hi8 = emitter.value(format!("select i1 {is8}, i64 0, i64 {shr_hi8}"));
    let pred_8_15 = emitter.block.clone();
    emitter.jump(&seed_done);

    emitter.begin(&seed_2_7);
    let d_ge4 = emitter.value("icmp uge i64 %arg1, 4");
    emitter.branch(&d_ge4, &seed_4_7, &seed_2_3);

    emitter.begin(&seed_4_7);
    let lo4 = emitter.value(format!("load i32, ptr {src}, align 1"));
    let off4 = emitter.value("sub i64 %arg1, 4");
    let p_hi4 = emitter.value(format!("getelementptr inbounds i8, ptr {src}, i64 {off4}"));
    let raw_hi4 = emitter.value(format!("load i32, ptr {p_hi4}, align 1"));
    let is4 = emitter.value("icmp eq i64 %arg1, 4");
    let rem4 = emitter.value("sub i64 8, %arg1");
    let safe4 = emitter.value(format!("select i1 {is4}, i64 0, i64 {rem4}"));
    let sh4_64 = emitter.value(format!("shl i64 {safe4}, 3"));
    let sh4 = emitter.value(format!("trunc i64 {sh4_64} to i32"));
    let shr_hi4 = emitter.value(format!("lshr i32 {raw_hi4}, {sh4}"));
    let hi4 = emitter.value(format!("select i1 {is4}, i32 0, i32 {shr_hi4}"));
    let lo4_64 = emitter.value(format!("zext i32 {lo4} to i64"));
    let hi4_64 = emitter.value(format!("zext i32 {hi4} to i64"));
    let hi4_up = emitter.value(format!("shl i64 {hi4_64}, 32"));
    let w4_7 = emitter.value(format!("or i64 {lo4_64}, {hi4_up}"));
    let pred_4_7 = emitter.block.clone();
    emitter.jump(&seed_done);

    emitter.begin(&seed_2_3);
    let lo2 = emitter.value(format!("load i16, ptr {src}, align 1"));
    let off2 = emitter.value("sub i64 %arg1, 1");
    let p_last = emitter.value(format!("getelementptr inbounds i8, ptr {src}, i64 {off2}"));
    let last_b = emitter.value(format!("load i8, ptr {p_last}, align 1"));
    let lo2_64 = emitter.value(format!("zext i16 {lo2} to i64"));
    let last_64 = emitter.value(format!("zext i8 {last_b} to i64"));
    let last_up = emitter.value(format!("shl i64 {last_64}, 16"));
    let w2_3 = emitter.value(format!("or i64 {lo2_64}, {last_up}"));
    let pred_2_3 = emitter.block.clone();
    emitter.jump(&seed_done);

    emitter.begin(&seed_done);
    let lo64 = emitter.value(format!(
        "phi i64 [ {lo8}, %{pred_8_15} ], [ {w4_7}, %{pred_4_7} ], [ {w2_3}, %{pred_2_3} ]"
    ));
    let hi64 = emitter.value(format!(
        "phi i64 [ {hi8}, %{pred_8_15} ], [ 0, %{pred_4_7} ], [ 0, %{pred_2_3} ]"
    ));

    let extra_ge16_pred: Option<(String, String, String, String)> = if let Some(swizzle) =
        swizzle_fn
    {
        emitter
            .intrinsics
            .insert(format!("declare <16 x i8> {swizzle}(<16 x i8>, <16 x i8>)"));
        let tbuf = emitter.fresh();
        emitter
            .allocas
            .push(format!("{tbuf} = alloca [16 x i8], align 16"));
        let v0 = emitter.value(format!("insertelement <2 x i64> poison, i64 {lo64}, i32 0"));
        let v1 = emitter.value(format!("insertelement <2 x i64> {v0}, i64 {hi64}, i32 1"));
        let seed_vec = emitter.value(format!("bitcast <2 x i64> {v1} to <16 x i8>"));
        let mask_off = emitter.value("shl i64 %arg1, 4");
        let mask_ptr = emitter.value(format!(
            "getelementptr inbounds i8, ptr @tz.bytes.repeat_masks, i64 {mask_off}"
        ));
        let mask = emitter.value(format!("load <16 x i8>, ptr {mask_ptr}, align 16"));
        let chunk0 = emitter.value(format!(
            "call <16 x i8> {swizzle}(<16 x i8> {seed_vec}, <16 x i8> {mask})"
        ));
        let swiz_pre = emitter.label();
        let swiz_loop = emitter.label();
        let swiz_after = emitter.label();
        let tail_write = emitter.label();
        let short = emitter.value("icmp ult i64 %arg2, 16");
        let pred_short = emitter.block.clone();
        emitter.branch(&short, &tail_write, &swiz_pre);

        emitter.begin(&swiz_pre);
        let rot_ptr = emitter.value(format!(
            "getelementptr inbounds i8, ptr @tz.bytes.repeat_rots, i64 {mask_off}"
        ));
        let rot = emitter.value(format!("load <16 x i8>, ptr {rot_ptr}, align 16"));
        let pred_swiz_pre = emitter.block.clone();
        emitter.jump(&swiz_loop);

        emitter.begin(&swiz_loop);
        let p_cur = emitter.fresh();
        let rem_cur = emitter.fresh();
        let chunk_cur = emitter.fresh();
        let p_next = emitter.fresh();
        let rem_next = emitter.fresh();
        let chunk_next = emitter.fresh();
        emitter.instruction(format!(
            "{p_cur} = phi ptr [ %arg0, %{pred_swiz_pre} ], [ {p_next}, %{swiz_loop} ]"
        ));
        emitter.instruction(format!(
            "{rem_cur} = phi i64 [ %arg2, %{pred_swiz_pre} ], [ {rem_next}, %{swiz_loop} ]"
        ));
        emitter.instruction(format!(
            "{chunk_cur} = phi <16 x i8> [ {chunk0}, %{pred_swiz_pre} ], [ {chunk_next}, %{swiz_loop} ]"
        ));
        emitter.instruction(format!("store <16 x i8> {chunk_cur}, ptr {p_cur}, align 1"));
        emitter.instruction(format!(
            "{chunk_next} = call <16 x i8> {swizzle}(<16 x i8> {chunk_cur}, <16 x i8> {rot})"
        ));
        emitter.instruction(format!(
            "{p_next} = getelementptr inbounds i8, ptr {p_cur}, i64 16"
        ));
        emitter.instruction(format!("{rem_next} = sub i64 {rem_cur}, 16"));
        let more = emitter.value(format!("icmp uge i64 {rem_next}, 16"));
        emitter.branch(&more, &swiz_loop, &swiz_after);

        emitter.begin(&swiz_after);
        let nz = emitter.value(format!("icmp ne i64 {rem_next}, 0"));
        let pred_after = emitter.block.clone();
        emitter.branch(&nz, &tail_write, &ret_done);

        emitter.begin(&tail_write);
        let tail_chunk = emitter.value(format!(
            "phi <16 x i8> [ {chunk0}, %{pred_short} ], [ {chunk_next}, %{pred_after} ]"
        ));
        let tail_ptr = emitter.value(format!(
            "phi ptr [ %arg0, %{pred_short} ], [ {p_next}, %{pred_after} ]"
        ));
        let tail_rem = emitter.value(format!(
            "phi i64 [ %arg2, %{pred_short} ], [ {rem_next}, %{pred_after} ]"
        ));
        emitter.instruction(format!(
            "store <16 x i8> {tail_chunk}, ptr {tbuf}, align 16"
        ));
        write_small_from_buf(&mut emitter, &tbuf, &tail_ptr, &tail_rem, &ret_done);
        None
    } else {
        let pat = emitter.fresh();
        emitter
            .allocas
            .push(format!("{pat} = alloca [48 x i8], align 16"));
        emitter.instruction(format!("store i64 {lo64}, ptr {pat}, align 16"));
        let pat8 = emitter.value(format!("getelementptr inbounds i8, ptr {pat}, i64 8"));
        emitter.instruction(format!("store i64 {hi64}, ptr {pat8}, align 8"));

        let dbl4 = emitter.label();
        let after4 = emitter.label();
        let lt4 = emitter.value("icmp ult i64 %arg1, 4");
        let pred_a0 = emitter.block.clone();
        emitter.branch(&lt4, &dbl4, &after4);
        emitter.begin(&dbl4);
        let v4 = emitter.value(format!("load i32, ptr {pat}, align 16"));
        let pd1 = emitter.value(format!("getelementptr inbounds i8, ptr {pat}, i64 %arg1"));
        emitter.instruction(format!("store i32 {v4}, ptr {pd1}, align 1"));
        let d_a = emitter.value("shl i64 %arg1, 1");
        let pred_a1 = emitter.block.clone();
        emitter.jump(&after4);
        emitter.begin(&after4);
        let d1 = emitter.value(format!(
            "phi i64 [ %arg1, %{pred_a0} ], [ {d_a}, %{pred_a1} ]"
        ));

        let dbl8 = emitter.label();
        let after8 = emitter.label();
        let lt8 = emitter.value(format!("icmp ult i64 {d1}, 8"));
        let pred_b0 = emitter.block.clone();
        emitter.branch(&lt8, &dbl8, &after8);
        emitter.begin(&dbl8);
        let v8 = emitter.value(format!("load i64, ptr {pat}, align 16"));
        let pd2 = emitter.value(format!("getelementptr inbounds i8, ptr {pat}, i64 {d1}"));
        emitter.instruction(format!("store i64 {v8}, ptr {pd2}, align 1"));
        let d_b = emitter.value(format!("shl i64 {d1}, 1"));
        let pred_b1 = emitter.block.clone();
        emitter.jump(&after8);
        emitter.begin(&after8);
        let d2 = emitter.value(format!(
            "phi i64 [ {d1}, %{pred_b0} ], [ {d_b}, %{pred_b1} ]"
        ));

        let pd3 = emitter.value(format!("getelementptr inbounds i8, ptr {pat}, i64 {d2}"));
        copy16(&mut emitter, &pd3, &pat);
        let period = emitter.value(format!("shl i64 {d2}, 1"));
        let pext = emitter.value(format!(
            "getelementptr inbounds i8, ptr {pat}, i64 {period}"
        ));
        copy16(&mut emitter, &pext, &pat);

        let pat_small = emitter.label();
        let pat_ge16 = emitter.label();
        let pat_mid = emitter.label();
        let pat_mid32 = emitter.label();
        let pat_mid_tail = emitter.label();
        let pat_mid_last = emitter.label();
        let pat_long = emitter.label();
        let short = emitter.value("icmp ult i64 %arg2, 16");
        emitter.branch(&short, &pat_small, &pat_ge16);

        emitter.begin(&pat_small);
        write_small_from_buf(&mut emitter, &pat, "%arg0", "%arg2", &ret_done);

        emitter.begin(&pat_ge16);
        let lim = emitter.value(format!("add i64 {period}, 16"));
        let mid = emitter.value(format!("icmp ule i64 %arg2, {lim}"));
        emitter.branch(&mid, &pat_mid, &pat_long);

        emitter.begin(&pat_mid);
        copy16(&mut emitter, "%arg0", &pat);
        let gt32 = emitter.value("icmp ugt i64 %arg2, 32");
        emitter.branch(&gt32, &pat_mid32, &pat_mid_tail);

        emitter.begin(&pat_mid32);
        let pat16 = emitter.value(format!("getelementptr inbounds i8, ptr {pat}, i64 16"));
        let dst16 = emitter.value("getelementptr inbounds i8, ptr %arg0, i64 16");
        copy16(&mut emitter, &dst16, &pat16);
        emitter.jump(&pat_mid_tail);

        emitter.begin(&pat_mid_tail);
        let gt16 = emitter.value("icmp ugt i64 %arg2, 16");
        emitter.branch(&gt16, &pat_mid_last, &ret_done);

        emitter.begin(&pat_mid_last);
        let toff = emitter.value("sub i64 %arg2, 16");
        let psrc = emitter.value(format!("getelementptr inbounds i8, ptr {pat}, i64 {toff}"));
        let pdst = emitter.value(format!("getelementptr inbounds i8, ptr %arg0, i64 {toff}"));
        copy16(&mut emitter, &pdst, &psrc);
        emitter.jump(&ret_done);

        emitter.begin(&pat_long);
        copy16(&mut emitter, "%arg0", &pat);
        let poff = emitter.value(format!("sub i64 {period}, 16"));
        let psrc_p = emitter.value(format!("getelementptr inbounds i8, ptr {pat}, i64 {poff}"));
        let pdst_p = emitter.value(format!("getelementptr inbounds i8, ptr %arg0, i64 {poff}"));
        copy16(&mut emitter, &pdst_p, &psrc_p);
        let start_p = emitter.value(format!(
            "getelementptr inbounds i8, ptr %arg0, i64 {period}"
        ));
        let rem0 = emitter.value(format!("sub i64 %arg2, {period}"));
        let pred_pat_long = emitter.block.clone();
        emitter.jump(&ge16_entry);
        Some((pred_pat_long, start_p, period, rem0))
    };

    emitter.begin(&ge16_entry);
    let (init_p, step_dist, init_rem) =
        if let Some((pred_long, start_p, period, rem0)) = extra_ge16_pred {
            (
                emitter.value(format!(
                    "phi ptr [ %arg0, %{pred_dist_ge16} ], [ {start_p}, %{pred_long} ]"
                )),
                emitter.value(format!(
                    "phi i64 [ %arg1, %{pred_dist_ge16} ], [ {period}, %{pred_long} ]"
                )),
                emitter.value(format!(
                    "phi i64 [ %arg2, %{pred_dist_ge16} ], [ {rem0}, %{pred_long} ]"
                )),
            )
        } else {
            ("%arg0".to_owned(), "%arg1".to_owned(), "%arg2".to_owned())
        };
    let neg_step = emitter.value(format!("sub i64 0, {step_dist}"));
    let ge16_loop = emitter.label();
    let ge16_after = emitter.label();
    let ge16_tail = emitter.label();
    let pred_ge16_pre = emitter.block.clone();
    emitter.jump(&ge16_loop);

    emitter.begin(&ge16_loop);
    let gp = emitter.fresh();
    let grem = emitter.fresh();
    let gp_next = emitter.fresh();
    let grem_next = emitter.fresh();
    emitter.instruction(format!(
        "{gp} = phi ptr [ {init_p}, %{pred_ge16_pre} ], [ {gp_next}, %{ge16_loop} ]"
    ));
    emitter.instruction(format!(
        "{grem} = phi i64 [ {init_rem}, %{pred_ge16_pre} ], [ {grem_next}, %{ge16_loop} ]"
    ));
    let gfrom = emitter.value(format!(
        "getelementptr inbounds i8, ptr {gp}, i64 {neg_step}"
    ));
    copy16(&mut emitter, &gp, &gfrom);
    emitter.instruction(format!(
        "{gp_next} = getelementptr inbounds i8, ptr {gp}, i64 16"
    ));
    emitter.instruction(format!("{grem_next} = sub i64 {grem}, 16"));
    let gmore = emitter.value(format!("icmp uge i64 {grem_next}, 16"));
    emitter.branch(&gmore, &ge16_loop, &ge16_after);

    emitter.begin(&ge16_after);
    let gnz = emitter.value(format!("icmp ne i64 {grem_next}, 0"));
    emitter.branch(&gnz, &ge16_tail, &ret_done);

    emitter.begin(&ge16_tail);
    let end = emitter.value("getelementptr inbounds i8, ptr %arg0, i64 %arg2");
    let tdst = emitter.value(format!("getelementptr inbounds i8, ptr {end}, i64 -16"));
    let tsrc = emitter.value(format!(
        "getelementptr inbounds i8, ptr {tdst}, i64 {neg_step}"
    ));
    copy16(&mut emitter, &tdst, &tsrc);
    emitter.jump(&ret_done);

    emitter.begin(&ret_done);
    emitter.instruction("ret void");

    let mut out = String::new();
    if swizzle_fn.is_some() {
        let mut masks = String::with_capacity(256 * 3);
        let mut rots = String::with_capacity(256 * 3);
        for d in 0u8..16 {
            for k in 0u8..16 {
                let m = if d == 0 { 0 } else { k % d };
                let r = if d == 0 { 0 } else { (16 + k) % d };
                let _ = write!(masks, "\\{m:02X}");
                let _ = write!(rots, "\\{r:02X}");
            }
        }
        let _ = writeln!(
            out,
            "@tz.bytes.repeat_masks = private unnamed_addr constant [256 x i8] c\"{masks}\", align 16"
        );
        let _ = writeln!(
            out,
            "@tz.bytes.repeat_rots = private unnamed_addr constant [256 x i8] c\"{rots}\", align 16\n"
        );
    }
    out.push_str(&emitter.auxiliary("void @tz.bytes.repeat_copy(ptr %arg0, i64 %arg1, i64 %arg2)"));
    out
}

impl FunctionEmitter<'_, '_> {
    pub(super) fn string_buffer_builtin(
        &mut self,
        instance: &BuiltinInstance,
        signature: &Type,
    ) -> String {
        use Builtin::*;
        let Type::Function(parameters, _) = signature else {
            unreachable!()
        };
        let result = signature.after_arguments(instance.builtin.scheme().parameters.len());
        if matches!(instance.builtin, StringCompare | Utf8StringCompare) {
            let Type::Reference(text, _) = &parameters[0] else {
                unreachable!()
            };
            let ty = self.ty(text);
            let (left, right) = if instance.builtin == Utf8StringCompare {
                ("%arg0".to_owned(), "%arg1".to_owned())
            } else {
                (
                    self.value(format!("load {ty}, ptr %arg0")),
                    self.value(format!("load {ty}, ptr %arg1")),
                )
            };
            let order = self.value(format!(
                "call i32 @{}.compare({ty} {left}, {ty} {right})",
                &ty[1..]
            ));
            return self.value(format!("sext i32 {order} to i64"));
        }
        if instance.builtin == Utf8StringDecodeAt {
            // (offset, text): the text comes last, passed directly as `%tz.utf8string`.
            let length = self.value("extractvalue %tz.utf8string %arg1, 1");
            let valid = self.value(format!("icmp ult i64 %arg0, {length}"));
            self.guard(&valid, TrapKind::BoundsCheck);
            let data = self.value("extractvalue %tz.utf8string %arg1, 0");
            return self.value(format!("call {{ i32, i64 }} @tz.string.decode_utf8(ptr {data}, i64 {length}, i64 %arg0, i1 false)"));
        }
        if instance.builtin == Utf8StringAsBytes {
            // The bytes of the text, lent as they are: the same pointer and length.
            let data = self.value("extractvalue %tz.utf8string %arg0, 0");
            let length = self.value("extractvalue %tz.utf8string %arg0, 1");
            let view = self.value(format!(
                "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
            ));
            return self.value(format!("insertvalue %tz.array {view}, i64 {length}, 1"));
        }
        if matches!(
            instance.builtin,
            Utf8StringBorrowValidBytes | Utf8StringValidateDetail
        ) {
            // D32: clamp `[first, last]` into `0..=bytes.length` without trapping, then lend or validate.
            let data = self.value("extractvalue %tz.array %arg2, 0");
            let length = self.value("extractvalue %tz.array %arg2, 1");
            let f_pos = self.value("icmp sgt i64 %arg0, 0");
            let f0 = self.value(format!("select i1 {f_pos}, i64 %arg0, i64 0"));
            let f_lt = self.value(format!("icmp slt i64 {f0}, {length}"));
            let first = self.value(format!("select i1 {f_lt}, i64 {f0}, i64 {length}"));
            let l_gt = self.value(format!("icmp sgt i64 %arg1, {first}"));
            let l0 = self.value(format!("select i1 {l_gt}, i64 %arg1, i64 {first}"));
            let l_lt = self.value(format!("icmp slt i64 {l0}, {length}"));
            let last = self.value(format!("select i1 {l_lt}, i64 {l0}, i64 {length}"));
            let ptr = self.value(format!("getelementptr i8, ptr {data}, i64 {first}"));
            let span = self.value(format!("sub nsw i64 {last}, {first}"));
            if instance.builtin == Utf8StringBorrowValidBytes {
                let view = self.value(format!(
                    "insertvalue %tz.utf8string zeroinitializer, ptr {ptr}, 0"
                ));
                return self.value(format!("insertvalue %tz.utf8string {view}, i64 {span}, 1"));
            }
            return self.value(format!(
                "call {{ i64, i64 }} @tz.utf8string.validate_detail(ptr {ptr}, i64 {span})"
            ));
        }
        if instance.builtin == Utf8StringFromSliceLossy {
            let data = self.value("extractvalue %tz.array %arg0, 0");
            let length = self.value("extractvalue %tz.array %arg0, 1");
            return self.value(format!(
                "call %tz.utf8string @tz.utf8string.from_slice_lossy(ptr {data}, i64 {length})"
            ));
        }
        if instance.builtin == StringFromUtf8Lossy {
            let data = self.value("extractvalue %tz.array %arg0, 0");
            let length = self.value("extractvalue %tz.array %arg0, 1");
            return self.value(format!(
                "call %tz.string @tz.string.from_utf8_lossy(ptr {data}, i64 {length})"
            ));
        }
        if instance.builtin == Utf8StringIsValid {
            let data = self.value("extractvalue %tz.array %arg0, 0");
            let length = self.value("extractvalue %tz.array %arg0, 1");
            return self.value(format!(
                "call i1 @tz.string.validate_utf8(ptr {data}, i64 {length})"
            ));
        }
        if matches!(
            instance.builtin,
            StringTryFromUtf8Slice | StringTryFromUtf8Owned
        ) {
            let data = self.value("extractvalue %tz.array %arg0, 0");
            let length = self.value("extractvalue %tz.array %arg0, 1");
            let runtime = if instance.builtin == StringTryFromUtf8Owned {
                "@tz.string.try_from_utf8.owned"
            } else {
                "@tz.string.try_from_utf8"
            };
            let decoded = self.value(format!(
                "call %tz.string {runtime}(ptr {data}, i64 {length})"
            ));
            let word = self.value(format!("extractvalue %tz.string {decoded}, 1"));
            let valid = self.value(format!("icmp sge i64 {word}, 0"));
            let ok = self.label();
            let invalid = self.label();
            self.branch(&valid, &ok, &invalid);
            self.begin(&invalid);
            let Type::Union(id, _) = &result else {
                unreachable!()
            };
            let none = self.module.unions[*id]
                .cases
                .iter()
                .position(|(name, _)| name == "None")
                .unwrap();
            let empty = self.construct_value(&result, none, None);
            self.instruction(format!("ret {} {empty}", self.ty(&result)));
            self.begin(&ok);
            return self.integer_some(&result, &Type::String, &decoded);
        }
        if matches!(
            instance.builtin,
            Utf8StringFromSlice | Utf8StringFromValidSlice
        ) {
            let (source, count) = if instance.builtin == Utf8StringFromSlice {
                let data = self.value("extractvalue %tz.array %arg0, 0");
                let length = self.value("extractvalue %tz.array %arg0, 1");
                // Invalid bytes give `None` before anything is allocated.
                self.return_none_unless_utf8(&result, &data, &length, false);
                (data, length)
            } else {
                // (first, last, text): the caller checked the character boundaries, and the range is checked here.
                let length = self.value("extractvalue %tz.utf8string %arg2, 1");
                // Unsigned comparisons reject a negative position as well as one past the end.
                let ordered = self.value("icmp ule i64 %arg0, %arg1");
                let inside = self.value(format!("icmp ule i64 %arg1, {length}"));
                let valid = self.value(format!("and i1 {ordered}, {inside}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let data = self.value("extractvalue %tz.utf8string %arg2, 0");
                let from = self.value(format!("getelementptr inbounds i8, ptr {data}, i64 %arg0"));
                let count = self.value("sub i64 %arg1, %arg0");
                (from, count)
            };
            // One block of exactly the bytes (none for an empty text), filled by one `llvm.memcpy`.
            let text = self.value(format!(
                "call %tz.utf8string @tz.utf8string.allocate(i64 {count})"
            ));
            let target = self.value(format!("extractvalue %tz.utf8string {text}, 0"));
            self.vector_copy_slots(&Type::Integer(8, false), &target, &source, &count, false);
            return if instance.builtin == Utf8StringFromSlice {
                self.integer_some(&result, &Type::Utf8String, &text)
            } else {
                text
            };
        }
        let input_type = self.ty(&parameters[0]);
        let mut input = "%arg0".to_owned();
        if instance.builtin == StringToCodeUnits && self.globals.strings == StringForm::Compact {
            // The array of units owns UTF-16 units: a Latin-1 string is widened first.
            input = self.value("call %tz.string @tz.string.to_utf16(%tz.string %arg0)");
        }
        let data = self.value(format!("extractvalue {input_type} {input}, 0"));
        let length = self.value(format!("extractvalue {input_type} {input}, 1"));
        if instance.builtin == StringFromCodeUnits {
            let valid = self.value(format!("icmp ule i64 {length}, 9007199254740991"));
            self.guard(&valid, TrapKind::AllocationSize);
            if self.globals.strings == StringForm::Compact {
                // Units that are all at most 0xFF become a Latin-1 string.
                return self.value(format!(
                    "call %tz.string @tz.string.from_units(ptr {data}, i64 {length})"
                ));
            }
        }
        if instance.builtin == Utf8StringFromBytes {
            // The validator of `is_valid` and `from_slice`; invalid bytes are freed.
            self.return_none_unless_utf8(&result, &data, &length, true);
        }
        let value_type = if instance.builtin == Utf8StringFromBytes {
            Type::Utf8String
        } else {
            result.clone()
        };
        let value = self.value(format!(
            "insertvalue {} zeroinitializer, ptr {data}, 0",
            self.ty(&value_type)
        ));
        let value = self.value(format!(
            "insertvalue {} {value}, i64 {length}, 1",
            self.ty(&value_type)
        ));
        if instance.builtin == Utf8StringFromBytes {
            self.integer_some(&result, &value_type, &value)
        } else {
            value
        }
    }

    /// D19: returns `None` (a `Maybe<utf8string>`) from the builtin unless the bytes are well-formed UTF-8, after
    /// freeing them when the builtin owns them (`Utf8String.from_bytes`); the PR05 validator, which every target and
    /// form of the runtime defines.
    fn return_none_unless_utf8(&mut self, result: &Type, data: &str, length: &str, owned: bool) {
        let valid = self.value(format!(
            "call i1 @tz.string.validate_utf8(ptr {data}, i64 {length})"
        ));
        let invalid = self.label();
        let done = self.label();
        self.branch(&valid, &done, &invalid);
        self.begin(&invalid);
        if owned {
            self.instruction(format!("call void @tz.free(ptr {data})"));
        }
        let Type::Union(id, _) = result else {
            unreachable!()
        };
        let none = self.module.unions[*id]
            .cases
            .iter()
            .position(|(name, _)| name == "None")
            .unwrap();
        let empty = self.construct_value(result, none, None);
        self.instruction(format!("ret {} {empty}", self.ty(result)));
        self.begin(&done);
    }

    /// NC11: the storage of numeric elements as bytes (`TensorCodec.__to_bytes`) and back
    /// (`TensorCodec.__of_bytes`), each one `llvm.memcpy` in the byte order of the target, and the shared slice
    /// of a read-only mapping (`TensorIO.__mmap_slice`), which allocates and copies nothing.
    pub(super) fn tensor_storage_builtin(&mut self, instance: &BuiltinInstance) -> String {
        let byte = Type::Integer(8, false);
        match instance.builtin {
            Builtin::TensorCodecToBytes => {
                let element = &instance.types[0];
                let source = self.value("extractvalue %tz.array %arg0, 0");
                let count = self.value("extractvalue %tz.array %arg0, 1");
                let bytes = self.allocation_size(&self.ty(element), &count);
                let (array, data) = self.allocate_array(&byte, &bytes);
                self.vector_copy_slots(&byte, &data, &source, &bytes, false);
                array
            }
            Builtin::TensorCodecOfBytes => {
                let element = &instance.types[0];
                let source = self.value("extractvalue %tz.array %arg2, 0");
                let length = self.value("extractvalue %tz.array %arg2, 1");
                // Unsigned comparisons reject a negative offset or count as well as a range past the end.
                let inside = self.value(format!("icmp ule i64 %arg0, {length}"));
                self.guard(&inside, TrapKind::BoundsCheck);
                let bytes = self.allocation_size(&self.ty(element), "%arg1");
                let rest = self.value(format!("sub i64 {length}, %arg0"));
                let fits = self.value(format!("icmp ule i64 {bytes}, {rest}"));
                self.guard(&fits, TrapKind::BoundsCheck);
                let (array, data) = self.allocate_array(element, "%arg1");
                let from = self.value(format!(
                    "getelementptr inbounds i8, ptr {source}, i64 %arg0"
                ));
                self.vector_copy_slots(&byte, &data, &from, &bytes, false);
                array
            }
            _ => {
                let data = self.value("inttoptr i64 %arg0 to ptr");
                let view = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
                ));
                self.value(format!("insertvalue %tz.array {view}, i64 %arg1, 1"))
            }
        }
    }

    pub(super) fn make_vector(&mut self, data: &str, length: &str, capacity: &str) -> String {
        let value = self.value(format!(
            "insertvalue %tz.vec zeroinitializer, ptr {data}, 0"
        ));
        let value = self.value(format!("insertvalue %tz.vec {value}, i64 {length}, 1"));
        self.value(format!("insertvalue %tz.vec {value}, i64 {capacity}, 2"))
    }

    pub(super) fn vector_buffer(&mut self, element: &Type, capacity: &str) -> String {
        let size = self.allocation_size(&self.ty(element), capacity);
        let zero = self.value(format!("icmp eq i64 {capacity}, 0"));
        let empty = self.label();
        let allocate = self.label();
        let done = self.label();
        self.branch(&zero, &empty, &allocate);
        self.begin(&empty);
        self.jump(&done);
        self.begin(&allocate);
        let pointer = self.value(format!("call ptr @tz.alloc(i64 {size})"));
        self.jump(&done);
        self.begin(&done);
        self.value(format!(
            "phi ptr [ null, %{empty} ], [ {pointer}, %{allocate} ]"
        ))
    }

    /// A copy of the vector with the capacity of `source`: the implicit copy that a closure environment makes of a vector
    /// it captured, which has to behave as the original does, spare capacity included.
    pub(super) fn clone_vector(&mut self, element: &Type, source: &str) -> String {
        let data = self.value(format!("extractvalue %tz.vec {source}, 0"));
        let length = self.value(format!("extractvalue %tz.vec {source}, 1"));
        let capacity = self.value(format!("extractvalue %tz.vec {source}, 2"));
        let output = self.vector_buffer(element, &capacity);
        self.clone_slots(element, &output, &data, &length);
        self.make_vector(&output, &length, &capacity)
    }

    /// Whether an element of `element` is plain bytes (C13, PR12): it owns nothing and holds no loan, so its copy is
    /// the same bytes and an overwritten element drops nothing.
    pub(super) fn plain_element(&self, element: &Type) -> bool {
        let types = self.module.types();
        !element.needs_drop(&types) && !element.carries_loans(&types)
    }

    /// Copies `count` elements of `element` from `source` into the fresh slots from `target` (PR12): a plain element
    /// as bytes with `llvm.memcpy`, any other element by cloning it in a loop. The two ranges do not overlap.
    pub(super) fn clone_slots(&mut self, element: &Type, target: &str, source: &str, count: &str) {
        if self.plain_element(element) {
            return self.vector_copy_slots(element, target, source, count, false);
        }
        self.array_loop(count, |emitter, index| {
            let from = emitter.element_pointer(element, source, index);
            let value = emitter.value(format!("load {}, ptr {from}", emitter.ty(element)));
            let copy = emitter.clone_value(element, &value);
            let to = emitter.element_pointer(element, target, index);
            emitter.instruction(format!("store {} {copy}, ptr {to}", emitter.ty(element)));
        });
    }

    pub(super) fn vector_builtin(
        &mut self,
        instance: &BuiltinInstance,
        signature: &Type,
    ) -> String {
        use Builtin::*;
        let element = &instance.types[0];
        match instance.builtin {
            VecEmpty => "zeroinitializer".into(),
            VecWithCapacity => {
                let data = self.vector_buffer(element, "%arg0");
                self.make_vector(&data, "0", "%arg0")
            }
            VecLength | VecCapacity | VecIsEmpty => {
                let part = if instance.builtin == VecCapacity {
                    2
                } else {
                    1
                };
                let field = self.value(format!(
                    "getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 {part}"
                ));
                let size = self.value(format!("load i64, ptr {field}"));
                if instance.builtin == VecLength {
                    self.assume_length(&size);
                }
                if instance.builtin == VecIsEmpty {
                    self.value(format!("icmp eq i64 {size}, 0"))
                } else {
                    size
                }
            }
            VecClone => {
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 1");
                let length = self.value(format!("load i64, ptr {len_field}"));
                let output = self.vector_buffer(element, &length);
                self.clone_slots(element, &output, &data, &length);
                self.make_vector(&output, &length, &length)
            }
            VecReserve => self.reserve_vector(element, "%arg1", "%arg0"),
            VecPushWithinStd => {
                // PR71: bounded builder append — traps `BoundsCheck` if `len >= cap`, never grows.
                let elem_ty = self.ty(element);
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1");
                let length = self.value(format!("load i64, ptr {len_field}"));
                let cap_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 2");
                let capacity = self.value(format!("load i64, ptr {cap_field}"));
                let room = self.value(format!("icmp ult i64 {length}, {capacity}"));
                self.guard(&room, TrapKind::BoundsCheck);
                let pointer = self.element_pointer(element, &data, &length);
                self.instruction(format!("store {elem_ty} %arg0, ptr {pointer}"));
                let next_length = self.value(format!("add i64 {length}, 1"));
                self.instruction(format!("store i64 {next_length}, ptr {len_field}"));
                "0".into()
            }
            WasmHeapFits => {
                let elem_ty = self.ty(element);
                let bytes = self.allocation_size(&elem_ty, "%arg0");
                if self.globals.wasm_limited_heap {
                    let empty = self.value("icmp eq i64 %arg0, 0");
                    let req = self.value(format!("select i1 {empty}, i64 1, i64 {bytes}"));
                    self.instruction(format!("call void @tz.wasm.heap_fits(i64 {req})"));
                }
                "0".into()
            }
            VecTryCapacity => {
                let wasm32 = self.globals.wasm && !self.globals.memory64;
                let first = &instance.types[1];
                let out_size = super::target_storage_layout(element, self.module, wasm32)
                    .0
                    .max(1);
                let first_size = super::target_storage_layout(first, self.module, wasm32)
                    .0
                    .max(1);
                if out_size <= first_size {
                    let data = self.vector_buffer(element, "%arg0");
                    self.make_vector(&data, "0", "%arg0")
                } else {
                    let elem_ty = self.ty(element);
                    let size =
                        format!("ptrtoint (ptr getelementptr ({elem_ty}, ptr null, i32 1) to i64)");
                    let zero_size = self.value(format!("icmp eq i64 {size}, 0"));
                    let stride = self.value(format!("select i1 {zero_size}, i64 1, i64 {size}"));
                    let limit = self.value(format!("udiv i64 {}, {stride}", i64::MAX));
                    let zero = self.value("icmp eq i64 %arg0, 0");
                    let empty = self.label();
                    let check = self.label();
                    let allocate = self.label();
                    let overflow = self.label();
                    let done = self.label();
                    self.branch(&zero, &empty, &check);
                    self.begin(&empty);
                    // Keep the canonical `{ null, 0, 0 }` empty Vec so drops never free a bogus pointer.
                    self.jump(&done);
                    self.begin(&check);
                    let valid = self.value(format!("icmp ule i64 %arg0, {limit}"));
                    self.branch(&valid, &allocate, &overflow);
                    self.begin(&allocate);
                    let bytes = self.value(format!("mul i64 %arg0, {stride}"));
                    let pointer = self.value(format!("call ptr @tz.alloc.try(i64 {bytes})"));
                    self.jump(&done);
                    self.begin(&overflow);
                    self.jump(&done);
                    self.begin(&done);
                    let data = self.value(format!(
                        "phi ptr [ null, %{empty} ], [ {pointer}, %{allocate} ], [ null, %{overflow} ]"
                    ));
                    self.make_vector(&data, "0", "%arg0")
                }
            }
            VecCapMissing => {
                let wasm32 = self.globals.wasm && !self.globals.memory64;
                let first = &instance.types[1];
                let out_size = super::target_storage_layout(element, self.module, wasm32)
                    .0
                    .max(1);
                let first_size = super::target_storage_layout(first, self.module, wasm32)
                    .0
                    .max(1);
                if out_size <= first_size {
                    "false".into()
                } else {
                    let data_field =
                        self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 0");
                    let data = self.value(format!("load ptr, ptr {data_field}"));
                    let is_null = self.value(format!("icmp eq ptr {data}, null"));
                    let cap_field =
                        self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 2");
                    let cap = self.value(format!("load i64, ptr {cap_field}"));
                    let non_empty = self.value(format!("icmp ne i64 {cap}, 0"));
                    self.value(format!("and i1 {is_null}, {non_empty}"))
                }
            }
            VecCapFailed => {
                let elem_ty = self.ty(element);
                let _ = self.allocation_size(&elem_ty, "%arg0");
                self.guard("false", TrapKind::AllocationFailure);
                "0".into()
            }
            VecPush | VecPushMut | VecPushMutStd => {
                // PR23: hot path is a single `length < capacity` unsigned comparison with zero
                // allocas and zero calls. Since `0 <= length <= capacity <= i64::MAX`, `length <
                // capacity` guarantees `length + 1 <= capacity <= i64::MAX` without a separate
                // overflow check; capacity growth and `AllocationSize` traps live in the shared
                // `cold noinline` `@tz.vec.grow_one` helper.
                self.globals.vec_grow_one = true;
                let elem_ty = self.ty(element);
                let elem_size =
                    format!("ptrtoint (ptr getelementptr ({elem_ty}, ptr null, i32 1) to i64)");
                if matches!(instance.builtin, VecPushMut | VecPushMutStd) {
                    let data_field =
                        self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 0");
                    let data = self.value(format!("load ptr, ptr {data_field}"));
                    let len_field =
                        self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1");
                    let length = self.value(format!("load i64, ptr {len_field}"));
                    let cap_field =
                        self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 2");
                    let capacity = self.value(format!("load i64, ptr {cap_field}"));
                    let room = self.value(format!("icmp ult i64 {length}, {capacity}"));
                    let ready = self.block.clone();
                    let grow = self.label();
                    let append = self.label();
                    self.branch(&room, &append, &grow);
                    self.begin(&grow);
                    let grown = self.value(format!(
                        "call {{ ptr, i64 }} @tz.vec.grow_one(ptr {data}, i64 {capacity}, i64 {elem_size})"
                    ));
                    let moved = self.value(format!("extractvalue {{ ptr, i64 }} {grown}, 0"));
                    let next_capacity =
                        self.value(format!("extractvalue {{ ptr, i64 }} {grown}, 1"));
                    self.instruction(format!("store ptr {moved}, ptr {data_field}"));
                    self.instruction(format!("store i64 {next_capacity}, ptr {cap_field}"));
                    let grown_block = self.block.clone();
                    self.jump(&append);
                    self.begin(&append);
                    let buffer = self.value(format!(
                        "phi ptr [ {data}, %{ready} ], [ {moved}, %{grown_block} ]"
                    ));
                    let pointer = self.element_pointer(element, &buffer, &length);
                    self.instruction(format!("store {elem_ty} %arg0, ptr {pointer}"));
                    let next_length = self.value(format!("add i64 {length}, 1"));
                    self.instruction(format!("store i64 {next_length}, ptr {len_field}"));
                    "0".into()
                } else {
                    let data = self.value("extractvalue %tz.vec %arg1, 0");
                    let length = self.value("extractvalue %tz.vec %arg1, 1");
                    let capacity = self.value("extractvalue %tz.vec %arg1, 2");
                    let room = self.value(format!("icmp ult i64 {length}, {capacity}"));
                    let ready = self.block.clone();
                    let grow = self.label();
                    let append = self.label();
                    self.branch(&room, &append, &grow);
                    self.begin(&grow);
                    let grown = self.value(format!(
                        "call {{ ptr, i64 }} @tz.vec.grow_one(ptr {data}, i64 {capacity}, i64 {elem_size})"
                    ));
                    let moved = self.value(format!("extractvalue {{ ptr, i64 }} {grown}, 0"));
                    let next_capacity =
                        self.value(format!("extractvalue {{ ptr, i64 }} {grown}, 1"));
                    let resized = self.make_vector(&moved, &length, &next_capacity);
                    let grown_block = self.block.clone();
                    self.jump(&append);
                    self.begin(&append);
                    let value = self.value(format!(
                        "phi %tz.vec [ %arg1, %{ready} ], [ {resized}, %{grown_block} ]"
                    ));
                    let buffer = self.value(format!("extractvalue %tz.vec {value}, 0"));
                    let pointer = self.element_pointer(element, &buffer, &length);
                    self.instruction(format!("store {elem_ty} %arg0, ptr {pointer}"));
                    let next_length = self.value(format!("add i64 {length}, 1"));
                    self.value(format!("insertvalue %tz.vec {value}, i64 {next_length}, 1"))
                }
            }
            VecToArray => {
                let data = self.value("extractvalue %tz.vec %arg0, 0");
                let length = self.value("extractvalue %tz.vec %arg0, 1");
                let value = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
                ));
                self.value(format!("insertvalue %tz.array {value}, i64 {length}, 1"))
            }
            VecIntoArray => {
                let data = self.value("extractvalue %tz.vec %arg0, 0");
                let length = self.value("extractvalue %tz.vec %arg0, 1");
                let capacity = self.value("extractvalue %tz.vec %arg0, 2");
                let is_empty = self.value(format!("icmp eq i64 {length}, 0"));
                let empty = self.label();
                let free_empty = self.label();
                let make_empty = self.label();
                let nonempty = self.label();
                let exact = self.label();
                let shrink = self.label();
                let done = self.label();
                self.branch(&is_empty, &empty, &nonempty);
                // S1: empty Vec has null ptr (or reserved buffer); empty %tz.array holds a 1B non-null block.
                self.begin(&empty);
                let has_buf = self.value(format!("icmp ne i64 {capacity}, 0"));
                self.branch(&has_buf, &free_empty, &make_empty);
                self.begin(&free_empty);
                self.instruction(format!("call void @tz.free(ptr {data})"));
                self.jump(&make_empty);
                self.begin(&make_empty);
                let empty_ptr = self.value("call ptr @tz.alloc(i64 1)");
                let empty_arr = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {empty_ptr}, 0"
                ));
                let empty_block = self.block.clone();
                self.jump(&done);
                // Exact-fit transfers `{ ptr, len }` with zero allocation/copy; excess capacity shrinks cleanly.
                self.begin(&nonempty);
                let exact_fit = self.value(format!("icmp eq i64 {length}, {capacity}"));
                self.branch(&exact_fit, &exact, &shrink);
                self.begin(&exact);
                let exact_a = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
                ));
                let exact_arr =
                    self.value(format!("insertvalue %tz.array {exact_a}, i64 {length}, 1"));
                let exact_block = self.block.clone();
                self.jump(&done);
                self.begin(&shrink);
                let old_bytes = self.allocation_size(&self.ty(element), &capacity);
                let new_bytes = self.allocation_size(&self.ty(element), &length);
                let shrunk_ptr = self.value(format!(
                    "call ptr @tz.realloc(ptr {data}, i64 {old_bytes}, i64 {new_bytes})"
                ));
                let shrink_a = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {shrunk_ptr}, 0"
                ));
                let shrink_arr =
                    self.value(format!("insertvalue %tz.array {shrink_a}, i64 {length}, 1"));
                let shrink_block = self.block.clone();
                self.jump(&done);
                self.begin(&done);
                self.value(format!(
                    "phi %tz.array [ {empty_arr}, %{empty_block} ], [ {exact_arr}, %{exact_block} ], [ {shrink_arr}, %{shrink_block} ]"
                ))
            }
            VecOfArray => {
                let data = self.value("extractvalue %tz.array %arg0, 0");
                let length = self.value("extractvalue %tz.array %arg0, 1");
                let zero = self.value(format!("icmp eq i64 {length}, 0"));
                let empty = self.label();
                let nonempty = self.label();
                let done = self.label();
                self.branch(&zero, &empty, &nonempty);
                self.begin(&empty);
                self.instruction(format!("call void @tz.free(ptr {data})"));
                self.jump(&done);
                self.begin(&nonempty);
                let value = self.make_vector(&data, &length, &length);
                self.jump(&done);
                self.begin(&done);
                self.value(format!(
                    "phi %tz.vec [ zeroinitializer, %{empty} ], [ {value}, %{nonempty} ]"
                ))
            }
            VecAt => {
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1");
                let length = self.value(format!("load i64, ptr {len_field}"));
                let valid = self.value(format!("icmp ult i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let pointer = self.element_pointer(element, &data, "%arg0");
                self.borrowed_element(element, &pointer)
            }
            VecGet => {
                let result_type =
                    signature.after_arguments(instance.builtin.scheme().parameters.len());
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1");
                let length = self.value(format!("load i64, ptr {len_field}"));
                let invalid = self.value(format!("icmp uge i64 %arg0, {length}"));
                self.integer_none_on(&result_type, &invalid);
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let pointer = self.element_pointer(element, &data, "%arg0");
                let previous = self.value(format!("load {}, ptr {pointer}", self.ty(element)));
                let cloned = self.clone_value(element, &previous);
                self.integer_some(&result_type, element, &cloned)
            }
            VecSet | VecSwap => {
                // The index (and for `Swap` the second index, for `Set` the item) come first, the vector last.
                let value = "%arg2".to_owned();
                let vector = Type::Vec(Box::new(element.clone()));
                let pointer = self.checked_element_pointer(&vector, &value, "%arg0");
                let previous = self.value(format!("load {}, ptr {pointer}", self.ty(element)));
                match instance.builtin {
                    VecSet => {
                        self.drop_value(element, &previous);
                        self.instruction(format!(
                            "store {} %arg1, ptr {pointer}",
                            self.ty(element)
                        ));
                        value
                    }
                    VecSwap => {
                        let other = self.checked_element_pointer(&vector, &value, "%arg1");
                        let second = self.value(format!("load {}, ptr {other}", self.ty(element)));
                        self.instruction(format!(
                            "store {} {second}, ptr {pointer}",
                            self.ty(element)
                        ));
                        self.instruction(format!(
                            "store {} {previous}, ptr {other}",
                            self.ty(element)
                        ));
                        value
                    }
                    _ => unreachable!(),
                }
            }
            VecTruncate | VecClear => {
                let (requested, vector) = if instance.builtin == VecClear {
                    ("0", "%arg0")
                } else {
                    ("%arg0", "%arg1")
                };
                let valid = self.value(format!("icmp sge i64 {requested}, 0"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let data = self.value(format!("extractvalue %tz.vec {vector}, 0"));
                let length = self.value(format!("extractvalue %tz.vec {vector}, 1"));
                let shorter = self.value(format!("icmp ult i64 {requested}, {length}"));
                let next_length = self.value(format!(
                    "select i1 {shorter}, i64 {requested}, i64 {length}"
                ));
                let count = self.value(format!("sub i64 {length}, {next_length}"));
                if element.needs_drop(&self.module.types()) {
                    self.array_loop(&count, |emitter, index| {
                        let index = emitter.value(format!("add i64 {next_length}, {index}"));
                        let pointer = emitter.element_pointer(element, &data, &index);
                        let value =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        emitter.drop_value(element, &value);
                        emitter.instruction(format!(
                            "store {} zeroinitializer, ptr {pointer}",
                            emitter.ty(element)
                        ));
                    });
                }
                self.value(format!(
                    "insertvalue %tz.vec {vector}, i64 {next_length}, 1"
                ))
            }
            // An exclusive or a shared slice of the initialized elements: the same pointer and length.
            VecView | VecAsSlice => {
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 1");
                let length = self.value(format!("load i64, ptr {len_field}"));
                let view = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
                ));
                self.value(format!("insertvalue %tz.array {view}, i64 {length}, 1"))
            }
            // The element's slot itself: a `ref mut` is a pointer whatever the element type.
            VecAtMut => {
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1");
                let length = self.value(format!("load i64, ptr {len_field}"));
                let valid = self.value(format!("icmp ult i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                self.element_pointer(element, &data, "%arg0")
            }
            VecExtendFromWithin => {
                // (start, count, vector): one check that [start, start + count) lies inside the elements, before
                // anything changes. Unsigned, so a negative start or count fails too, and the sum is never formed.
                let value = self.value("load %tz.vec, ptr %arg2");
                let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
                let starts = self.value(format!("icmp ule i64 %arg0, {length}"));
                let rest = self.value(format!("sub i64 {length}, %arg0"));
                let fits = self.value(format!("icmp ule i64 %arg1, {rest}"));
                let valid = self.value(format!("and i1 {starts}, {fits}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                // `count <= length`; a sum past `i64::MAX` exceeds every capacity, and the growth traps on it.
                let next_length = self.value(format!("add i64 {length}, %arg1"));
                let grown = self.grow_vector(element, &value, &next_length);
                // Both ends come from the buffer after the growth, which may have moved it. The source
                // [start, start + count) and the target [length, length + count) never overlap.
                let data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
                let source = self.element_pointer(element, &data, "%arg0");
                let slot = self.element_pointer(element, &data, &length);
                if element.needs_drop(&self.module.types()) {
                    self.clone_slots(element, &slot, &source, "%arg1");
                } else {
                    self.vector_copy_slots(element, &slot, &source, "%arg1", false);
                }
                let result =
                    self.value(format!("insertvalue %tz.vec {grown}, i64 {next_length}, 1"));
                self.instruction(format!("store %tz.vec {result}, ptr %arg2"));
                "0".into()
            }
            VecExtendSlice | VecInsertSlice => {
                // The slice comes before the vector, and the index of `__insert_slice` before both.
                let (index, items, target) = if instance.builtin == VecInsertSlice {
                    (Some("%arg0"), "%arg1", "%arg2")
                } else {
                    (None, "%arg0", "%arg1")
                };
                let value = self.value(format!("load %tz.vec, ptr {target}"));
                let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
                if let Some(index) = index {
                    let valid = self.value(format!("icmp ule i64 {index}, {length}"));
                    self.guard(&valid, TrapKind::BoundsCheck);
                }
                let source = self.value(format!("extractvalue %tz.array {items}, 0"));
                let count = self.value(format!("extractvalue %tz.array {items}, 1"));
                let room = self.value(format!("sub i64 9223372036854775807, {length}"));
                let fits = self.value(format!("icmp ule i64 {count}, {room}"));
                self.guard(&fits, TrapKind::AllocationSize);
                let next_length = self.value(format!("add i64 {length}, {count}"));
                let grown = self.grow_vector(element, &value, &next_length);
                let data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
                let at = index.map_or_else(|| length.clone(), str::to_owned);
                let slot = self.element_pointer(element, &data, &at);
                if let Some(index) = index {
                    let above = self.value(format!("add i64 {index}, {count}"));
                    let moved = self.element_pointer(element, &data, &above);
                    let tail = self.value(format!("sub i64 {length}, {index}"));
                    self.vector_copy_slots(element, &moved, &slot, &tail, true);
                }
                // The borrow check keeps the slice out of the vector, so the two never overlap.
                if element.needs_drop(&self.module.types()) {
                    self.array_loop(&count, |emitter, offset| {
                        let from = emitter.element_pointer(element, &source, offset);
                        let item =
                            emitter.value(format!("load {}, ptr {from}", emitter.ty(element)));
                        let copy = emitter.clone_value(element, &item);
                        let position = emitter.value(format!("add i64 {at}, {offset}"));
                        let to = emitter.element_pointer(element, &data, &position);
                        emitter
                            .instruction(format!("store {} {copy}, ptr {to}", emitter.ty(element)));
                    });
                } else {
                    self.vector_copy_slots(element, &slot, &source, &count, false);
                }
                let result =
                    self.value(format!("insertvalue %tz.vec {grown}, i64 {next_length}, 1"));
                self.instruction(format!("store %tz.vec {result}, ptr {target}"));
                "0".into()
            }
            VecSetCapacity => {
                let length = self.value("extractvalue %tz.vec %arg1, 1");
                let capacity = self.value("extractvalue %tz.vec %arg1, 2");
                let valid = self.value(format!("icmp sge i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let same = self.value(format!("icmp eq i64 %arg0, {capacity}"));
                let unchanged = self.label();
                let resize = self.label();
                let done = self.label();
                self.branch(&same, &unchanged, &resize);
                self.begin(&unchanged);
                self.jump(&done);
                self.begin(&resize);
                let data = self.value("extractvalue %tz.vec %arg1, 0");
                let old_size = self.allocation_size(&self.ty(element), &capacity);
                let new_size = self.allocation_size(&self.ty(element), "%arg0");
                let data = self.value(format!(
                    "call ptr @tz.realloc(ptr {data}, i64 {old_size}, i64 {new_size})"
                ));
                let resized = self.make_vector(&data, &length, "%arg0");
                let resized_block = self.block.clone();
                self.jump(&done);
                self.begin(&done);
                self.value(format!(
                    "phi %tz.vec [ %arg1, %{unchanged} ], [ {resized}, %{resized_block} ]"
                ))
            }
            VecInsert | VecInsertAt => {
                let length = self.value("extractvalue %tz.vec %arg2, 1");
                let valid = self.value(format!("icmp ule i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let room = self.value(format!("icmp ult i64 {length}, 9223372036854775807"));
                self.guard(&room, TrapKind::AllocationSize);
                let required = self.value(format!("add i64 {length}, 1"));
                let grown = self.grow_vector(element, "%arg2", &required);
                let data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
                let slot = self.element_pointer(element, &data, "%arg0");
                let above = self.value("add i64 %arg0, 1");
                let target = self.element_pointer(element, &data, &above);
                let tail = self.value(format!("sub i64 {length}, %arg0"));
                self.vector_copy_slots(element, &target, &slot, &tail, true);
                self.instruction(format!("store {} %arg1, ptr {slot}", self.ty(element)));
                self.value(format!("insertvalue %tz.vec {grown}, i64 {required}, 1"))
            }
            VecRemoveAt => {
                let result = signature.after_arguments(2);
                let length = self.value("extractvalue %tz.vec %arg1, 1");
                let valid = self.value(format!("icmp ult i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let data = self.value("extractvalue %tz.vec %arg1, 0");
                let slot = self.element_pointer(element, &data, "%arg0");
                let removed = self.value(format!("load {}, ptr {slot}", self.ty(element)));
                let next_length = self.value(format!("sub i64 {length}, 1"));
                let tail = self.value(format!("sub i64 {next_length}, %arg0"));
                let after = self.value("add i64 %arg0, 1");
                let source = self.element_pointer(element, &data, &after);
                self.vector_copy_slots(element, &slot, &source, &tail, true);
                let updated =
                    self.value(format!("insertvalue %tz.vec %arg1, i64 {next_length}, 1"));
                let tuple = self.value(format!(
                    "insertvalue {} zeroinitializer, %tz.vec {updated}, 0",
                    self.ty(&result)
                ));
                self.value(format!(
                    "insertvalue {} {tuple}, {} {removed}, 1",
                    self.ty(&result),
                    self.ty(element)
                ))
            }
            VecSplitOff => {
                let result = signature.after_arguments(2);
                let length = self.value("extractvalue %tz.vec %arg1, 1");
                let valid = self.value(format!("icmp ule i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let tail_len = self.value(format!("sub i64 {length}, %arg0"));
                let empty_tail = self.value(format!("icmp eq i64 {tail_len}, 0"));
                let empty = self.label();
                let nonempty = self.label();
                let done = self.label();
                self.branch(&empty_tail, &empty, &nonempty);
                self.begin(&empty);
                self.jump(&done);
                self.begin(&nonempty);
                let tail_data = self.vector_buffer(element, &tail_len);
                let head_data = self.value("extractvalue %tz.vec %arg1, 0");
                let source = self.element_pointer(element, &head_data, "%arg0");
                self.vector_copy_slots(element, &tail_data, &source, &tail_len, false);
                let tail_vec = self.make_vector(&tail_data, &tail_len, &tail_len);
                let nonempty_block = self.block.clone();
                self.jump(&done);
                self.begin(&done);
                let tail = self.value(format!(
                    "phi %tz.vec [ zeroinitializer, %{empty} ], [ {tail_vec}, %{nonempty_block} ]"
                ));
                let head = self.value("insertvalue %tz.vec %arg1, i64 %arg0, 1");
                let tuple = self.value(format!(
                    "insertvalue {} zeroinitializer, %tz.vec {head}, 0",
                    self.ty(&result)
                ));
                self.value(format!(
                    "insertvalue {} {tuple}, %tz.vec {tail}, 1",
                    self.ty(&result)
                ))
            }
            VecAppend => {
                let tail_data = self.value("extractvalue %tz.vec %arg1, 0");
                let tail_len = self.value("extractvalue %tz.vec %arg1, 1");
                let tail_cap = self.value("extractvalue %tz.vec %arg1, 2");
                let tail_empty = self.value(format!("icmp eq i64 {tail_len}, 0"));
                let empty = self.label();
                let free_empty = self.label();
                let nonempty = self.label();
                let done = self.label();
                self.branch(&tail_empty, &empty, &nonempty);
                self.begin(&empty);
                let has_buf = self.value(format!("icmp ne i64 {tail_cap}, 0"));
                self.branch(&has_buf, &free_empty, &done);
                self.begin(&free_empty);
                self.instruction(format!("call void @tz.free(ptr {tail_data})"));
                self.jump(&done);
                self.begin(&nonempty);
                let head_len = self.value("extractvalue %tz.vec %arg0, 1");
                let room = self.value(format!("sub i64 9223372036854775807, {head_len}"));
                let fits = self.value(format!("icmp ule i64 {tail_len}, {room}"));
                self.guard(&fits, TrapKind::AllocationSize);
                let next_len = self.value(format!("add i64 {head_len}, {tail_len}"));
                let grown = self.grow_vector(element, "%arg0", &next_len);
                let head_data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
                let target = self.element_pointer(element, &head_data, &head_len);
                self.vector_copy_slots(element, &target, &tail_data, &tail_len, false);
                self.instruction(format!("call void @tz.free(ptr {tail_data})"));
                let merged = self.value(format!("insertvalue %tz.vec {grown}, i64 {next_len}, 1"));
                let nonempty_block = self.block.clone();
                self.jump(&done);
                self.begin(&done);
                self.value(format!(
                    "phi %tz.vec [ %arg0, %{empty} ], [ %arg0, %{free_empty} ], [ {merged}, %{nonempty_block} ]"
                ))
            }
            VecSplice => {
                let length = self.value("extractvalue %tz.vec %arg3, 1");
                let valid = self.value(format!("icmp ule i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let rest = self.value(format!("sub i64 {length}, %arg0"));
                let valid = self.value(format!("icmp ule i64 %arg1, {rest}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let items = self.value("extractvalue %tz.array %arg2, 0");
                let count = self.value("extractvalue %tz.array %arg2, 1");
                let kept = self.value(format!("sub i64 {length}, %arg1"));
                let room = self.value(format!("sub i64 9223372036854775807, {kept}"));
                let fits = self.value(format!("icmp ule i64 {count}, {room}"));
                self.guard(&fits, TrapKind::AllocationSize);
                let next_length = self.value(format!("add i64 {kept}, {count}"));
                if element.needs_drop(&self.module.types()) {
                    let data = self.value("extractvalue %tz.vec %arg3, 0");
                    self.array_loop("%arg1", |emitter, index| {
                        let index = emitter.value(format!("add i64 %arg0, {index}"));
                        let pointer = emitter.element_pointer(element, &data, &index);
                        let value =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        emitter.drop_value(element, &value);
                    });
                }
                let grown = self.grow_vector(element, "%arg3", &next_length);
                let data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
                let from = self.value("add i64 %arg0, %arg1");
                let source = self.element_pointer(element, &data, &from);
                let to = self.value(format!("add i64 %arg0, {count}"));
                let target = self.element_pointer(element, &data, &to);
                let tail = self.value(format!("sub i64 {rest}, %arg1"));
                self.vector_copy_slots(element, &target, &source, &tail, true);
                let slot = self.element_pointer(element, &data, "%arg0");
                self.vector_copy_slots(element, &slot, &items, &count, false);
                self.instruction(format!("call void @tz.free(ptr {items})"));
                self.value(format!("insertvalue %tz.vec {grown}, i64 {next_length}, 1"))
            }
            VecPop => {
                let result = signature.after_arguments(1);
                let Type::Tuple(fields) = &result else {
                    unreachable!()
                };
                let option = &fields[1];
                let length = self.value("extractvalue %tz.vec %arg0, 1");
                let zero = self.value(format!("icmp eq i64 {length}, 0"));
                let empty = self.label();
                let populated = self.label();
                self.branch(&zero, &empty, &populated);
                self.begin(&empty);
                let Type::Union(id, _) = option else {
                    unreachable!()
                };
                let none = self.module.unions[*id]
                    .cases
                    .iter()
                    .position(|(name, _)| name == "None")
                    .unwrap();
                let none = self.construct_value(option, none, None);
                let tuple = self.value(format!(
                    "insertvalue {} zeroinitializer, %tz.vec %arg0, 0",
                    self.ty(&result)
                ));
                let tuple = self.value(format!(
                    "insertvalue {} {tuple}, {} {none}, 1",
                    self.ty(&result),
                    self.ty(option)
                ));
                self.instruction(format!("ret {} {tuple}", self.ty(&result)));
                self.begin(&populated);
                let index = self.value(format!("sub i64 {length}, 1"));
                let data = self.value("extractvalue %tz.vec %arg0, 0");
                let pointer = self.element_pointer(element, &data, &index);
                let value = self.value(format!("load {}, ptr {pointer}", self.ty(element)));
                self.instruction(format!(
                    "store {} zeroinitializer, ptr {pointer}",
                    self.ty(element)
                ));
                let option_value = self.integer_some(option, element, &value);
                let vector = self.value(format!("insertvalue %tz.vec %arg0, i64 {index}, 1"));
                let tuple = self.value(format!(
                    "insertvalue {} zeroinitializer, %tz.vec {vector}, 0",
                    self.ty(&result)
                ));
                self.value(format!(
                    "insertvalue {} {tuple}, {} {option_value}, 1",
                    self.ty(&result),
                    self.ty(option)
                ))
            }
            VecPopMut => {
                let option = signature.after_arguments(1);
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 1");
                let length = self.value(format!("load i64, ptr {len_field}"));
                let zero = self.value(format!("icmp eq i64 {length}, 0"));
                let empty = self.label();
                let populated = self.label();
                self.branch(&zero, &empty, &populated);
                self.begin(&empty);
                let Type::Union(id, _) = &option else {
                    unreachable!()
                };
                let none = self.module.unions[*id]
                    .cases
                    .iter()
                    .position(|(name, _)| name == "None")
                    .unwrap();
                let none = self.construct_value(&option, none, None);
                self.instruction(format!("ret {} {none}", self.ty(&option)));
                self.begin(&populated);
                let index = self.value(format!("sub i64 {length}, 1"));
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let pointer = self.element_pointer(element, &data, &index);
                let value = self.value(format!("load {}, ptr {pointer}", self.ty(element)));
                if element.needs_drop(&self.module.types()) {
                    self.instruction(format!(
                        "store {} zeroinitializer, ptr {pointer}",
                        self.ty(element)
                    ));
                }
                self.instruction(format!("store i64 {index}, ptr {len_field}"));
                self.integer_some(&option, element, &value)
            }
            VecClearMut => {
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 1");
                if element.needs_drop(&self.module.types()) {
                    let length = self.value(format!("load i64, ptr {len_field}"));
                    let data_field =
                        self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 0");
                    let data = self.value(format!("load ptr, ptr {data_field}"));
                    self.instruction(format!("store i64 0, ptr {len_field}"));
                    self.array_loop(&length, |emitter, index| {
                        let pointer = emitter.element_pointer(element, &data, index);
                        let value =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        emitter.instruction(format!(
                            "store {} zeroinitializer, ptr {pointer}",
                            emitter.ty(element)
                        ));
                        emitter.drop_value(element, &value);
                    });
                } else {
                    self.instruction(format!("store i64 0, ptr {len_field}"));
                }
                "0".into()
            }
            VecTruncateMut => {
                let valid = self.value("icmp sge i64 %arg0, 0");
                self.guard(&valid, TrapKind::BoundsCheck);
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1");
                let length = self.value(format!("load i64, ptr {len_field}"));
                let shorter = self.value(format!("icmp ult i64 %arg0, {length}"));
                let next_length =
                    self.value(format!("select i1 {shorter}, i64 %arg0, i64 {length}"));
                if element.needs_drop(&self.module.types()) {
                    let data_field =
                        self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 0");
                    let data = self.value(format!("load ptr, ptr {data_field}"));
                    let count = self.value(format!("sub i64 {length}, {next_length}"));
                    self.instruction(format!("store i64 {next_length}, ptr {len_field}"));
                    self.array_loop(&count, |emitter, index| {
                        let index = emitter.value(format!("add i64 {next_length}, {index}"));
                        let pointer = emitter.element_pointer(element, &data, &index);
                        let value =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        emitter.instruction(format!(
                            "store {} zeroinitializer, ptr {pointer}",
                            emitter.ty(element)
                        ));
                        emitter.drop_value(element, &value);
                    });
                } else {
                    self.instruction(format!("store i64 {next_length}, ptr {len_field}"));
                }
                "0".into()
            }
            VecReserveMut => {
                let vector = self.value("load %tz.vec, ptr %arg1");
                let grown = self.reserve_vector(element, &vector, "%arg0");
                self.instruction(format!("store %tz.vec {grown}, ptr %arg1"));
                "0".into()
            }
            VecSetCapacityMut => {
                let vector = self.value("load %tz.vec, ptr %arg1");
                let length = self.value(format!("extractvalue %tz.vec {vector}, 1"));
                let capacity = self.value(format!("extractvalue %tz.vec {vector}, 2"));
                let valid = self.value(format!("icmp sge i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let same = self.value(format!("icmp eq i64 %arg0, {capacity}"));
                let unchanged = self.label();
                let resize = self.label();
                let done = self.label();
                self.branch(&same, &unchanged, &resize);
                self.begin(&unchanged);
                self.jump(&done);
                self.begin(&resize);
                let data = self.value(format!("extractvalue %tz.vec {vector}, 0"));
                let old_size = self.allocation_size(&self.ty(element), &capacity);
                let new_size = self.allocation_size(&self.ty(element), "%arg0");
                let data = self.value(format!(
                    "call ptr @tz.realloc(ptr {data}, i64 {old_size}, i64 {new_size})"
                ));
                let resized = self.make_vector(&data, &length, "%arg0");
                self.instruction(format!("store %tz.vec {resized}, ptr %arg1"));
                self.jump(&done);
                self.begin(&done);
                "0".into()
            }
            VecGrowOneMut => {
                self.globals.vec_grow_one = true;
                let elem_ty = self.ty(element);
                let elem_size =
                    format!("ptrtoint (ptr getelementptr ({elem_ty}, ptr null, i32 1) to i64)");
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let cap_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg0, i32 0, i32 2");
                let capacity = self.value(format!("load i64, ptr {cap_field}"));
                let grown = self.value(format!(
                    "call {{ ptr, i64 }} @tz.vec.grow_one(ptr {data}, i64 {capacity}, i64 {elem_size})"
                ));
                let moved = self.value(format!("extractvalue {{ ptr, i64 }} {grown}, 0"));
                let next_capacity = self.value(format!("extractvalue {{ ptr, i64 }} {grown}, 1"));
                self.instruction(format!("store ptr {moved}, ptr {data_field}"));
                self.instruction(format!("store i64 {next_capacity}, ptr {cap_field}"));
                next_capacity
            }
            VecPushUnchecked => {
                let elem_ty = self.ty(element);
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg2, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg2, i32 0, i32 1");
                let pointer = self.element_pointer(element, &data, "%arg0");
                self.instruction(format!("store {elem_ty} %arg1, ptr {pointer}"));
                let next_length = self.value("add i64 %arg0, 1");
                self.instruction(format!("store i64 {next_length}, ptr {len_field}"));
                "0".into()
            }
            VecAtUnchecked => {
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let pointer = self.element_pointer(element, &data, "%arg0");
                let previous = self.value(format!("load {}, ptr {pointer}", self.ty(element)));
                self.clone_value(element, &previous)
            }
            VecSetUnchecked => {
                let elem_ty = self.ty(element);
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg2, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let pointer = self.element_pointer(element, &data, "%arg0");
                if element.needs_drop(&self.module.types()) {
                    let previous = self.value(format!("load {elem_ty}, ptr {pointer}"));
                    self.instruction(format!("store {elem_ty} %arg1, ptr {pointer}"));
                    self.drop_value(element, &previous);
                } else {
                    self.instruction(format!("store {elem_ty} %arg1, ptr {pointer}"));
                }
                "0".into()
            }
            VecPopUnchecked => {
                let len_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1");
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let pointer = self.element_pointer(element, &data, "%arg0");
                let value = self.value(format!("load {}, ptr {pointer}", self.ty(element)));
                if element.needs_drop(&self.module.types()) {
                    self.instruction(format!(
                        "store {} zeroinitializer, ptr {pointer}",
                        self.ty(element)
                    ));
                }
                self.instruction(format!("store i64 %arg0, ptr {len_field}"));
                value
            }
            VecSliceWithLen | VecMutSliceWithLen => {
                self.assume_length("%arg0");
                let data_field =
                    self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 0");
                let data = self.value(format!("load ptr, ptr {data_field}"));
                let view = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
                ));
                self.value(format!("insertvalue %tz.array {view}, i64 %arg0, 1"))
            }
            _ => unreachable!("vector builtins only"),
        }
    }

    fn reserve_vector(&mut self, element: &Type, value: &str, additional: &str) -> String {
        let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
        let capacity = self.value(format!("extractvalue %tz.vec {value}, 2"));
        let available = self.value(format!("sub i64 9223372036854775807, {length}"));
        let valid = self.value(format!("icmp ule i64 {additional}, {available}"));
        self.guard(&valid, TrapKind::AllocationSize);
        let required = self.value(format!("add i64 {length}, {additional}"));
        let enough = self.value(format!("icmp ule i64 {required}, {capacity}"));
        let unchanged = self.label();
        let grow = self.label();
        let test = self.label();
        let double = self.label();
        let resize = self.label();
        let done = self.label();
        self.branch(&enough, &unchanged, &grow);
        self.begin(&unchanged);
        self.jump(&done);
        self.begin(&grow);
        let empty = self.value(format!("icmp eq i64 {capacity}, 0"));
        let initial = self.value(format!("select i1 {empty}, i64 4, i64 {capacity}"));
        let slot = self.spill(&Type::I64, &initial);
        self.jump(&test);
        self.begin(&test);
        let next_capacity = self.value(format!("load i64, ptr {slot}"));
        let enough = self.value(format!("icmp uge i64 {next_capacity}, {required}"));
        self.branch(&enough, &resize, &double);
        self.begin(&double);
        let fits = self.value(format!("icmp ule i64 {next_capacity}, 4611686018427387903"));
        self.guard(&fits, TrapKind::AllocationSize);
        let doubled = self.value(format!("mul i64 {next_capacity}, 2"));
        self.instruction(format!("store i64 {doubled}, ptr {slot}"));
        self.jump(&test);
        self.begin(&resize);
        let data = self.value(format!("extractvalue %tz.vec {value}, 0"));
        let old_size = self.allocation_size(&self.ty(element), &capacity);
        let new_size = self.allocation_size(&self.ty(element), &next_capacity);
        let data = self.value(format!(
            "call ptr @tz.realloc(ptr {data}, i64 {old_size}, i64 {new_size})"
        ));
        let resized = self.make_vector(&data, &length, &next_capacity);
        let resized_block = self.block.clone();
        self.jump(&done);
        self.begin(&done);
        self.value(format!(
            "phi %tz.vec [ {value}, %{unchanged} ], [ {resized}, %{resized_block} ]"
        ))
    }

    /// Grows the buffer of the vector `value` to hold at least `required` elements by the rule of .NET's `List<T>`:
    /// twice the capacity (4 for an empty vector), or `required` when that is more. The length stays.
    pub(in crate::llvm) fn grow_vector(
        &mut self,
        element: &Type,
        value: &str,
        required: &str,
    ) -> String {
        let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
        let capacity = self.value(format!("extractvalue %tz.vec {value}, 2"));
        let enough = self.value(format!("icmp ule i64 {required}, {capacity}"));
        let unchanged = self.label();
        let grow = self.label();
        let done = self.label();
        self.branch(&enough, &unchanged, &grow);
        self.begin(&unchanged);
        self.jump(&done);
        self.begin(&grow);
        let resized = self.reallocate_vector(element, value, &length, &capacity, required);
        let resized_block = self.block.clone();
        self.jump(&done);
        self.begin(&done);
        self.value(format!(
            "phi %tz.vec [ {value}, %{unchanged} ], [ {resized}, %{resized_block} ]"
        ))
    }

    /// The vector `value`, of `length` and `capacity`, in a buffer of the next capacity for `required` elements, which
    /// is more than `capacity`: twice the capacity (4 for an empty vector), or `required` when that is more. A
    /// `required` past `i64::MAX` is more as an unsigned number and fails the size check of the allocation.
    fn reallocate_vector(
        &mut self,
        element: &Type,
        value: &str,
        length: &str,
        capacity: &str,
        required: &str,
    ) -> String {
        let empty = self.value(format!("icmp eq i64 {capacity}, 0"));
        let doubled = self.value(format!("mul i64 {capacity}, 2"));
        let next = self.value(format!("select i1 {empty}, i64 4, i64 {doubled}"));
        let doubles = self.value(format!("icmp ule i64 {capacity}, 4611686018427387903"));
        let next = self.value(format!("select i1 {doubles}, i64 {next}, i64 {required}"));
        let larger = self.value(format!("icmp ugt i64 {required}, {next}"));
        let next_capacity = self.value(format!("select i1 {larger}, i64 {required}, i64 {next}"));
        let data = self.value(format!("extractvalue %tz.vec {value}, 0"));
        let old_size = self.allocation_size(&self.ty(element), capacity);
        let new_size = self.allocation_size(&self.ty(element), &next_capacity);
        let data = self.value(format!(
            "call ptr @tz.realloc(ptr {data}, i64 {old_size}, i64 {new_size})"
        ));
        self.make_vector(&data, length, &next_capacity)
    }

    /// `Bytes.push_*` (C16): appends the `W` bytes of the word to the `Vec<ubyte>` in place. With room for them
    /// (`length + W <= capacity`, which `Vec.with_cap` of the final size gives every push) this is one
    /// comparison, one unaligned store of the word and one store of the length; only otherwise does the buffer grow
    /// first, by the rule of `Vec.extend_slice`. A length past `i64::MAX` exceeds every capacity, and the growth traps
    /// on it. As for `Bytes.store_*`, every target is little-endian, so only a big-endian word goes through
    /// `llvm.bswap`.
    pub(super) fn bytes_push(&mut self, builtin: Builtin) -> String {
        let (bits, big_endian) = builtin.bytes_push().expect("a Bytes push builtin");
        let value = self.value("load %tz.vec, ptr %arg1");
        let data = self.value(format!("extractvalue %tz.vec {value}, 0"));
        let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
        let capacity = self.value(format!("extractvalue %tz.vec {value}, 2"));
        let required = self.value(format!("add i64 {length}, {}", bits / 8));
        let room = self.value(format!("icmp ule i64 {required}, {capacity}"));
        let ready = self.block.clone();
        let grow = self.label();
        let append = self.label();
        self.branch(&room, &append, &grow);
        self.begin(&grow);
        let byte = Type::Integer(8, false);
        let grown = self.reallocate_vector(&byte, &value, &length, &capacity, &required);
        self.instruction(format!("store %tz.vec {grown}, ptr %arg1"));
        let moved = self.value(format!("extractvalue %tz.vec {grown}, 0"));
        let grown_block = self.block.clone();
        self.jump(&append);
        self.begin(&append);
        let buffer = self.value(format!(
            "phi ptr [ {data}, %{ready} ], [ {moved}, %{grown_block} ]"
        ));
        let slot = self.value(format!(
            "getelementptr inbounds i8, ptr {buffer}, i64 {length}"
        ));
        let ty = format!("i{bits}");
        let word = if big_endian {
            let swap = format!("@llvm.bswap.{ty}");
            self.intrinsics.insert(format!("declare {ty} {swap}({ty})"));
            self.value(format!("call {ty} {swap}({ty} %arg0)"))
        } else {
            "%arg0".to_owned()
        };
        self.instruction(format!("store {ty} {word}, ptr {slot}, align 1"));
        let field = self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1");
        self.instruction(format!("store i64 {required}, ptr {field}"));
        "0".into()
    }

    /// `Bytes.copy_within_repeat` and `Bytes.extend_repeat_within` (D24): validates bounds once (`TrapKind::BoundsCheck`)
    /// before modifying or reallocating anything, then invokes `@tz.bytes.repeat_copy`.
    pub(super) fn bytes_repeat(&mut self, builtin: Builtin) -> String {
        self.globals.bytes_repeat_copy = true;
        match builtin {
            Builtin::BytesCopyWithinRepeat => {
                // (target_index, distance, count, bytes)
                let length = self.value("extractvalue %tz.array %arg3, 1");
                let dist_ok = self.value("icmp sge i64 %arg1, 1");
                let count_fits = self.value(format!("icmp ule i64 %arg2, {length}"));
                let room = self.value(format!("sub i64 {length}, %arg2"));
                let target_fits = self.value(format!("icmp ule i64 %arg0, {room}"));
                let target_after = self.value("icmp uge i64 %arg0, %arg1");
                let ok1 = self.value(format!("and i1 {dist_ok}, {count_fits}"));
                let ok2 = self.value(format!("and i1 {target_fits}, {target_after}"));
                let valid = self.value(format!("and i1 {ok1}, {ok2}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let data = self.value("extractvalue %tz.array %arg3, 0");
                let dst = self.value(format!("getelementptr inbounds i8, ptr {data}, i64 %arg0"));
                self.instruction(format!(
                    "call void @tz.bytes.repeat_copy(ptr {dst}, i64 %arg1, i64 %arg2)"
                ));
                "0".into()
            }
            Builtin::BytesExtendRepeatWithin => {
                // (distance, count, vec)
                let value = self.value("load %tz.vec, ptr %arg2");
                let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
                let dist_ok = self.value("icmp sge i64 %arg0, 1");
                let dist_in = self.value(format!("icmp ule i64 %arg0, {length}"));
                let count_ok = self.value("icmp sge i64 %arg1, 0");
                let ok1 = self.value(format!("and i1 {dist_ok}, {dist_in}"));
                let valid = self.value(format!("and i1 {ok1}, {count_ok}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let some = self.value("icmp ne i64 %arg1, 0");
                let write = self.label();
                let done = self.label();
                self.branch(&some, &write, &done);
                self.begin(&write);
                let room = self.value(format!("sub i64 9223372036854775807, {length}"));
                let fits = self.value(format!("icmp ule i64 %arg1, {room}"));
                self.guard(&fits, TrapKind::AllocationSize);
                let next_length = self.value(format!("add i64 {length}, %arg1"));
                let byte = Type::Integer(8, false);
                let grown = self.grow_vector(&byte, &value, &next_length);
                let data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
                let dst = self.value(format!(
                    "getelementptr inbounds i8, ptr {data}, i64 {length}"
                ));
                self.instruction(format!(
                    "call void @tz.bytes.repeat_copy(ptr {dst}, i64 %arg0, i64 %arg1)"
                ));
                let updated =
                    self.value(format!("insertvalue %tz.vec {grown}, i64 {next_length}, 1"));
                self.instruction(format!("store %tz.vec {updated}, ptr %arg2"));
                self.jump(&done);
                self.begin(&done);
                "0".into()
            }
            _ => unreachable!("a Bytes repeat builtin"),
        }
    }

    /// Copies `count` slots of `element` from `source` to `target` as bytes: with `llvm.memmove` when the two may
    /// overlap, else with `llvm.memcpy`. Nothing is read or written for no bytes, so the pointers may be null then.
    pub(super) fn vector_copy_slots(
        &mut self,
        element: &Type,
        target: &str,
        source: &str,
        count: &str,
        overlapping: bool,
    ) {
        let ty = self.ty(element);
        let bytes = self.value(format!(
            "mul i64 {count}, ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64)"
        ));
        let some = self.value(format!("icmp ne i64 {bytes}, 0"));
        let copy = self.label();
        let done = self.label();
        self.branch(&some, &copy, &done);
        self.begin(&copy);
        // The buffers exist, so the byte count fits the pointer width of a 32-bit target.
        let (width, bytes) = if self.globals.wasm && !self.globals.memory64 {
            ("i32", self.value(format!("trunc i64 {bytes} to i32")))
        } else {
            ("i64", bytes)
        };
        if overlapping {
            self.intrinsics.insert(format!(
                "declare void @llvm.memmove.p0.p0.{width}(ptr writeonly, ptr readonly, {width}, i1 immarg)"
            ));
            self.instruction(format!(
                "call void @llvm.memmove.p0.p0.{width}(ptr {target}, ptr {source}, {width} {bytes}, i1 false)"
            ));
        } else {
            self.intrinsics.insert(format!(
                "declare void @llvm.memcpy.p0.p0.{width}(ptr noalias writeonly, ptr noalias readonly, {width}, i1 immarg)"
            ));
            self.instruction(format!(
                "call void @llvm.memcpy.p0.p0.{width}(ptr {target}, ptr {source}, {width} {bytes}, i1 false)"
            ));
        }
        self.jump(&done);
        self.begin(&done);
    }

    /// Stores `value` into `count` slots of `element` from `target` (C13): with `llvm.memset` when every byte of
    /// the slots is the same (a one-byte element, or a number whose bits are all zero), else with a store loop.
    /// `element` owns nothing, so no old slot needs a drop.
    pub(super) fn fill_slots(&mut self, element: &Type, target: &str, value: &str, count: &str) {
        let ty = self.ty(element);
        let stores = |emitter: &mut Self| {
            emitter.array_loop(count, |emitter, index| {
                let slot = emitter.element_pointer(element, target, index);
                emitter.instruction(format!("store {ty} {value}, ptr {slot}"));
            });
        };
        // The bits of a float compare with zero, so -0.0 and NaN keep their stores.
        let bits = match ty.as_str() {
            "i8" => {
                self.memset_bytes(target, value, count);
                return;
            }
            "i16" | "i32" | "i64" | "i128" => value.to_owned(),
            "float" => self.value(format!("bitcast float {value} to i32")),
            "double" => self.value(format!("bitcast double {value} to i64")),
            _ => return stores(self),
        };
        let width = match ty.as_str() {
            "float" => "i32",
            "double" => "i64",
            integer => integer,
        };
        let zero = self.value(format!("icmp eq {width} {bits}, 0"));
        let clear = self.label();
        let store = self.label();
        let done = self.label();
        self.branch(&zero, &clear, &store);
        self.begin(&clear);
        let bytes = self.value(format!(
            "mul i64 {count}, ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64)"
        ));
        self.memset_bytes(target, "0", &bytes);
        self.jump(&done);
        self.begin(&store);
        stores(self);
        self.jump(&done);
        self.begin(&done);
    }

    /// `llvm.memset` of `bytes` (an `i64` that fits the target's pointer width, as the size of memory that exists
    /// does) bytes from `target` to `byte`, an `i8`.
    pub(super) fn memset_bytes(&mut self, target: &str, byte: &str, bytes: &str) {
        let (width, bytes) = if self.globals.wasm && !self.globals.memory64 {
            ("i32", self.value(format!("trunc i64 {bytes} to i32")))
        } else {
            ("i64", bytes.to_owned())
        };
        self.intrinsics.insert(format!(
            "declare void @llvm.memset.p0.{width}(ptr writeonly, i8, {width}, i1 immarg)"
        ));
        self.instruction(format!(
            "call void @llvm.memset.p0.{width}(ptr {target}, i8 {byte}, {width} {bytes}, i1 false)"
        ));
    }

    /// The bulk paths of the std `Array.blit`, `fill` and `copy_within` (C13). Both ranges are checked first
    /// (`BoundsCheck`): `copy_within` has no other check, and the path stays inside the arrays whatever its caller
    /// checked before (`blit` and `fill` assert first, so the check never fails for them). An element type that
    /// owns nothing and holds no loan is plain bytes: its copy is the same bytes and an overwritten element drops
    /// nothing, so the elements move with `llvm.memcpy`, `llvm.memmove` or `fill_slots` and the result is true. Any
    /// other element type writes nothing and returns false: the std function then clones and drops element by
    /// element, and the borrow check follows the loans through that loop's `Array.write` (A31).
    pub(super) fn array_bulk_write(&mut self, builtin: Builtin, element: &Type) -> String {
        // (source index, target index, count, source, slice), (start, count, value, slice) or (source index,
        // target index, count, slice).
        let (start, count, view) = match builtin {
            Builtin::ArrayBlit => ("%arg1", "%arg2", "%arg4"),
            Builtin::ArrayFill => ("%arg0", "%arg1", "%arg3"),
            _ => ("%arg1", "%arg2", "%arg3"),
        };
        let source = match builtin {
            Builtin::ArrayBlit => Some("%arg3"),
            Builtin::ArrayCopyWithin => Some(view),
            _ => None,
        };
        // `count <= length` and `start <= length - count` as unsigned numbers: both are non-negative and the range
        // ends inside, and the subtraction cannot wrap once `count <= length`.
        let inside = |emitter: &mut Self, start: &str, array: &str| {
            let length = emitter.value(format!("extractvalue %tz.array {array}, 1"));
            let fits = emitter.value(format!("icmp ule i64 {count}, {length}"));
            let room = emitter.value(format!("sub i64 {length}, {count}"));
            let from = emitter.value(format!("icmp ule i64 {start}, {room}"));
            emitter.value(format!("and i1 {fits}, {from}"))
        };
        let mut valid = inside(self, start, view);
        if let Some(array) = source {
            let read = inside(self, "%arg0", array);
            valid = self.value(format!("and i1 {valid}, {read}"));
        }
        self.guard(&valid, TrapKind::BoundsCheck);
        if !self.plain_element(element) {
            return "false".to_owned();
        }
        let data = self.value(format!("extractvalue %tz.array {view}, 0"));
        let target = self.element_pointer(element, &data, start);
        match source {
            Some(array) => {
                let data = self.value(format!("extractvalue %tz.array {array}, 0"));
                let from = self.element_pointer(element, &data, "%arg0");
                self.vector_copy_slots(
                    element,
                    &target,
                    &from,
                    count,
                    builtin == Builtin::ArrayCopyWithin,
                );
            }
            None => {
                let value = self.value(format!("load {}, ptr %arg2", self.ty(element)));
                self.fill_slots(element, &target, &value, count);
            }
        }
        "true".to_owned()
    }

    /// C21: `Array.try_as_fixed`, `Array.try_as_fixed_mut`, `Array.sub_fixed`, and
    /// `Array.sub_fixed_mut` — zero-copy fixed-array reference views of a slice.
    pub(super) fn array_fixed_view(
        &mut self,
        builtin: Builtin,
        element: &Type,
        signature: &Type,
    ) -> String {
        let arity = builtin.scheme().parameters.len();
        let result_type = signature.after_arguments(arity);
        let Type::Union(_, args) = &result_type else {
            unreachable!("fixed view returns Maybe<ref [mut] [T; N]>")
        };
        let [ref_type @ Type::Reference(fixed_ty, _)] = args.as_ref() else {
            unreachable!("Maybe payload is a fixed-array reference")
        };
        let count = fixed_length(fixed_ty);
        let (start, slice) = if arity == 1 {
            (None, "%arg0")
        } else {
            (Some("%arg0"), "%arg1")
        };
        let length = self.value(format!("extractvalue %tz.array {slice}, 1"));
        let invalid = match start {
            None => self.value(format!("icmp ne i64 {length}, {count}")),
            Some(start) => {
                let too_short = self.value(format!("icmp ult i64 {length}, {count}"));
                let room = self.value(format!("sub i64 {length}, {count}"));
                let past_end = self.value(format!("icmp ugt i64 {start}, {room}"));
                self.value(format!("or i1 {too_short}, {past_end}"))
            }
        };
        self.integer_none_on(&result_type, &invalid);
        let data = self.value(format!("extractvalue %tz.array {slice}, 0"));
        let pointer = match start {
            None => data,
            Some(start) => self.element_pointer(element, &data, start),
        };
        // An empty array or slice (`[]`, `Vec.empty()`) may carry a null data pointer, while
        // native `Maybe<ref [mut] [T; 0]>` uses `Niche::NullPointer` (`null` = `None`).
        let pointer = if count == 0 {
            let align = layout_bound(element, self.module, false).1.max(1);
            let is_null = self.value(format!("icmp eq ptr {pointer}, null"));
            let dangling = format!("inttoptr (i64 {align} to ptr)");
            self.value(format!(
                "select i1 {is_null}, ptr {dangling}, ptr {pointer}"
            ))
        } else {
            pointer
        };
        self.integer_some(&result_type, ref_type, &pointer)
    }

    /// A51: `Array.at_mut` and `Array.try_at_mut` — zero-copy exclusive element borrow of an
    /// exclusive slice (`ref mut ['a..]`).
    pub(super) fn array_element_mut(
        &mut self,
        builtin: Builtin,
        element: &Type,
        signature: &Type,
    ) -> String {
        if builtin == Builtin::ArrayAtMut {
            let array = Type::Array(Box::new(element.clone()));
            return self.checked_element_pointer(&array, "%arg1", "%arg0");
        }
        let result_type = signature.after_arguments(2);
        let ref_type = Type::Reference(Box::new(element.clone()), true);
        let length = self.value("extractvalue %tz.array %arg1, 1");
        let invalid = self.value(format!("icmp uge i64 %arg0, {length}"));
        self.integer_none_on(&result_type, &invalid);
        let data = self.value("extractvalue %tz.array %arg1, 0");
        let pointer = self.element_pointer(element, &data, "%arg0");
        self.integer_some(&result_type, &ref_type, &pointer)
    }

    pub(super) fn borrowed_element(&mut self, element: &Type, pointer: &str) -> String {
        if matches!(element, Type::Array(_) | Type::Utf8String) {
            self.value(format!("load {}, ptr {pointer}", self.ty(element)))
        } else {
            pointer.to_owned()
        }
    }

    pub(super) fn bulk_collection_builtin(
        &mut self,
        instance: &BuiltinInstance,
        signature: &Type,
    ) -> String {
        let Type::Function(parameters, _) = signature else {
            unreachable!()
        };
        // The instance types follow the order in which the scheme first names its variables, and
        // `List.foldr` names its state before the element, so its element comes from the list.
        let element = match (instance.builtin, parameters.get(2)) {
            (Builtin::ListFoldRef, Some(Type::Reference(list, false))) => match list.as_ref() {
                Type::List(element) => element.as_ref(),
                _ => unreachable!("List.foldr reads a borrowed list"),
            },
            _ => &instance.types[0],
        };
        match instance.builtin {
            Builtin::ArrayConcat => {
                let rows = self.value("extractvalue %tz.array %arg0, 0");
                let count = self.value("extractvalue %tz.array %arg0, 1");
                let total = self.spill(&Type::I64, "0");
                self.array_loop(&count, |emitter, index| {
                    let pointer = emitter.element_pointer(
                        &Type::Array(Box::new(element.clone())),
                        &rows,
                        index,
                    );
                    let row = emitter.value(format!("load %tz.array, ptr {pointer}"));
                    let length = emitter.value(format!("extractvalue %tz.array {row}, 1"));
                    let before = emitter.value(format!("load i64, ptr {total}"));
                    let available = emitter.value(format!("sub i64 9223372036854775807, {before}"));
                    let valid = emitter.value(format!("icmp ule i64 {length}, {available}"));
                    emitter.guard(&valid, TrapKind::AllocationSize);
                    let after = emitter.value(format!("add i64 {before}, {length}"));
                    emitter.instruction(format!("store i64 {after}, ptr {total}"));
                });
                let length = self.value(format!("load i64, ptr {total}"));
                let (result, output) = self.allocate_array(element, &length);
                let offset = self.spill(&Type::I64, "0");
                self.array_loop(&count, |emitter, index| {
                    let pointer = emitter.element_pointer(
                        &Type::Array(Box::new(element.clone())),
                        &rows,
                        index,
                    );
                    let row = emitter.value(format!("load %tz.array, ptr {pointer}"));
                    let data = emitter.value(format!("extractvalue %tz.array {row}, 0"));
                    let length = emitter.value(format!("extractvalue %tz.array {row}, 1"));
                    let start = emitter.value(format!("load i64, ptr {offset}"));
                    let target = emitter.element_pointer(element, &output, &start);
                    emitter.clone_slots(element, &target, &data, &length);
                    let next = emitter.value(format!("add i64 {start}, {length}"));
                    emitter.instruction(format!("store i64 {next}, ptr {offset}"));
                });
                result
            }
            // PR12: the std `Array.append` asserts first that the total length is an `i64`.
            Builtin::ArrayAppend => {
                let (left, right) = ("%arg0", "%arg1");
                let left_data = self.value(format!("extractvalue %tz.array {left}, 0"));
                let left_length = self.value(format!("extractvalue %tz.array {left}, 1"));
                let right_data = self.value(format!("extractvalue %tz.array {right}, 0"));
                let right_length = self.value(format!("extractvalue %tz.array {right}, 1"));
                let length = self.value(format!("add i64 {left_length}, {right_length}"));
                let (result, output) = self.allocate_array(element, &length);
                self.clone_slots(element, &output, &left_data, &left_length);
                let target = self.element_pointer(element, &output, &left_length);
                self.clone_slots(element, &target, &right_data, &right_length);
                result
            }
            Builtin::ArrayToList => {
                let data = self.value("extractvalue %tz.array %arg0, 0");
                let length = self.value("extractvalue %tz.array %arg0, 1");
                let builder = self.list_builder(element, &length);
                if element.needs_drop(&self.module.types()) {
                    self.array_loop(&length, |emitter, index| {
                        let pointer = emitter.element_pointer(element, &data, index);
                        let value =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        let value = emitter.clone_value(element, &value);
                        emitter.list_append(element, &builder, index, &value);
                    });
                } else {
                    self.list_copy_in(element, &builder, &data, &length);
                }
                self.list_finish(element, &builder, &length)
            }
            Builtin::ArraySortBy => self.stable_array_sort(
                element,
                "%arg1",
                Some(("%arg0", &parameters[0])),
                None,
                false,
            ),
            Builtin::ArraySortWith => self.stable_array_sort(
                element,
                "%arg1",
                Some(("%arg0", &parameters[0])),
                None,
                true,
            ),
            Builtin::ListMap
            | Builtin::ListMapRef
            | Builtin::ListReverse
            | Builtin::ListToArray
            | Builtin::ListFoldRef => {
                // Callbacks come first, as in `List.map f xs` and `List.foldr f state xs`.
                let source = match instance.builtin {
                    Builtin::ListMap | Builtin::ListMapRef => "%arg1",
                    Builtin::ListFoldRef => "%arg2",
                    _ => "%arg0",
                };
                let list = self.value(format!("load %tz.list, ptr {source}"));
                let head = self.value(format!("extractvalue %tz.list {list}, 0"));
                let length = self.value(format!("extractvalue %tz.list {list}, 1"));
                if instance.builtin == Builtin::ListToArray {
                    let (array, data) = self.allocate_array(element, &length);
                    if element.needs_drop(&self.module.types()) {
                        let index = self.spill(&Type::I64, "0");
                        self.list_each(element, &head, &length, |emitter, pointer| {
                            let value = emitter
                                .value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                            let value = emitter.clone_value(element, &value);
                            let offset = emitter.value(format!("load i64, ptr {index}"));
                            let output = emitter.element_pointer(element, &data, &offset);
                            emitter.instruction(format!(
                                "store {} {value}, ptr {output}",
                                emitter.ty(element)
                            ));
                            let next = emitter.value(format!("add i64 {offset}, 1"));
                            emitter.instruction(format!("store i64 {next}, ptr {index}"));
                        });
                    } else {
                        self.list_copy_out(element, &head, &length, &data);
                    }
                    return array;
                }
                if instance.builtin == Builtin::ListFoldRef {
                    let state_type = &parameters[1];
                    let state = self.spill(state_type, "%arg1");
                    self.list_each(element, &head, &length, |emitter, pointer| {
                        let borrowed = emitter.borrowed_element(element, pointer);
                        let previous =
                            emitter.value(format!("load {}, ptr {state}", emitter.ty(state_type)));
                        let (partial, rest) = emitter.apply_value(
                            "%arg0",
                            &parameters[0],
                            Some((state_type, &previous)),
                            true,
                        );
                        let borrowed_type = Type::Reference(Box::new(element.clone()), false);
                        let next = emitter
                            .apply_value(&partial, &rest, Some((&borrowed_type, &borrowed)), false)
                            .0;
                        emitter.instruction(format!(
                            "store {} {next}, ptr {state}",
                            emitter.ty(state_type)
                        ));
                    });
                    self.drop_value(&parameters[0], "%arg0");
                    return self.value(format!("load {}, ptr {state}", self.ty(state_type)));
                }
                let output_element =
                    if matches!(instance.builtin, Builtin::ListMap | Builtin::ListMapRef) {
                        &instance.types[1]
                    } else {
                        element
                    };
                let builder = self.list_builder(output_element, &length);
                self.list_loop(element, &head, &length, |emitter, pointer, index| {
                    let value = if instance.builtin == Builtin::ListMapRef {
                        let borrowed = emitter.borrowed_element(element, pointer);
                        let borrowed_type = Type::Reference(Box::new(element.clone()), false);
                        emitter
                            .apply_value(
                                "%arg0",
                                &parameters[0],
                                Some((&borrowed_type, &borrowed)),
                                true,
                            )
                            .0
                    } else {
                        let value =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        let value = emitter.clone_value(element, &value);
                        if instance.builtin == Builtin::ListMap {
                            emitter
                                .apply_value("%arg0", &parameters[0], Some((element, &value)), true)
                                .0
                        } else {
                            value
                        }
                    };
                    if instance.builtin == Builtin::ListReverse {
                        emitter.list_prepend(output_element, &builder, index, &length, &value);
                    } else {
                        emitter.list_append(output_element, &builder, index, &value);
                    }
                });
                if matches!(instance.builtin, Builtin::ListMap | Builtin::ListMapRef) {
                    self.drop_value(&parameters[0], "%arg0");
                }
                self.list_finish(output_element, &builder, &length)
            }
            _ => unreachable!("bulk collection builtins only"),
        }
    }

    pub(in crate::llvm) fn stable_array_sort(
        &mut self,
        element: &Type,
        array_value: &str,
        dynamic_comparator: Option<(&str, &Type)>,
        direct: Option<&BorrowedCall>,
        by_value: bool,
    ) -> String {
        const SORT_RUN_WIDTH: u64 = 16;
        let elem_ty = self.ty(element);
        let align = layout_bound(element, self.module, true).1.max(1);
        let array_type = Type::Array(Box::new(element.clone()));
        let copied = self.clone_value(&array_type, array_value);
        let data = self.value(format!("extractvalue %tz.array {copied}, 0"));
        let length = self.value(format!("extractvalue %tz.array {array_value}, 1"));
        let (_, scratch) = self.allocate_array(element, &length);

        // PR37: stable small-run insertion sort in place on the cloned `data` buffer before
        // bottom-up merge passes begin at `width = SORT_RUN_WIDTH`.
        let block_slot = self.spill(&Type::I64, "0");
        let i_slot = self.slot(&Type::I64);
        let j_slot = self.slot(&Type::I64);
        let key_slot = self.slot(element);
        let ins_block = self.label();
        let ins_block_body = self.label();
        let ins_outer = self.label();
        let ins_check = self.label();
        let ins_shift_init = self.label();
        let ins_inner = self.label();
        let ins_inner_cmp = self.label();
        let ins_inner_shift = self.label();
        let ins_place = self.label();
        let ins_outer_next = self.label();
        let ins_block_next = self.label();
        let merge_init = self.label();

        self.jump(&ins_block);
        self.begin(&ins_block);
        let block_start = self.value(format!("load i64, ptr {block_slot}"));
        let has_block = self.value(format!("icmp ult i64 {block_start}, {length}"));
        self.branch(&has_block, &ins_block_body, &merge_init);

        self.begin(&ins_block_body);
        let rem = self.value(format!("sub i64 {length}, {block_start}"));
        let short_run = self.value(format!("icmp ult i64 {rem}, {SORT_RUN_WIDTH}"));
        let run_len = self.value(format!(
            "select i1 {short_run}, i64 {rem}, i64 {SORT_RUN_WIDTH}"
        ));
        let block_end = self.value(format!("add i64 {block_start}, {run_len}"));
        let first_i = self.value(format!("add i64 {block_start}, 1"));
        self.instruction(format!("store i64 {first_i}, ptr {i_slot}"));
        self.jump(&ins_outer);

        self.begin(&ins_outer);
        let idx_i = self.value(format!("load i64, ptr {i_slot}"));
        let more_i = self.value(format!("icmp ult i64 {idx_i}, {block_end}"));
        self.branch(&more_i, &ins_check, &ins_block_next);

        self.begin(&ins_check);
        let prev_idx = self.value(format!("sub i64 {idx_i}, 1"));
        let prev_ptr = self.element_pointer(element, &data, &prev_idx);
        let curr_ptr = self.element_pointer(element, &data, &idx_i);
        let need_shift = self.compare_sort_elements(
            element,
            align,
            &prev_ptr,
            &curr_ptr,
            dynamic_comparator,
            direct,
            by_value,
        );
        self.branch(&need_shift, &ins_shift_init, &ins_outer_next);

        self.begin(&ins_shift_init);
        let key_val = self.value(format!("load {elem_ty}, ptr {curr_ptr}, align {align}"));
        let prev_val = self.value(format!("load {elem_ty}, ptr {prev_ptr}, align {align}"));
        self.instruction(format!(
            "store {elem_ty} {key_val}, ptr {key_slot}, align {align}"
        ));
        self.instruction(format!(
            "store {elem_ty} {prev_val}, ptr {curr_ptr}, align {align}"
        ));
        self.instruction(format!("store i64 {prev_idx}, ptr {j_slot}"));
        self.jump(&ins_inner);

        self.begin(&ins_inner);
        let idx_j = self.value(format!("load i64, ptr {j_slot}"));
        let can_shift = self.value(format!("icmp ugt i64 {idx_j}, {block_start}"));
        self.branch(&can_shift, &ins_inner_cmp, &ins_place);

        self.begin(&ins_inner_cmp);
        let jm1 = self.value(format!("sub i64 {idx_j}, 1"));
        let jm1_ptr = self.element_pointer(element, &data, &jm1);
        let shift_more = self.compare_sort_elements(
            element,
            align,
            &jm1_ptr,
            &key_slot,
            dynamic_comparator,
            direct,
            by_value,
        );
        self.branch(&shift_more, &ins_inner_shift, &ins_place);

        self.begin(&ins_inner_shift);
        let jm1_val = self.value(format!("load {elem_ty}, ptr {jm1_ptr}, align {align}"));
        let j_ptr = self.element_pointer(element, &data, &idx_j);
        self.instruction(format!(
            "store {elem_ty} {jm1_val}, ptr {j_ptr}, align {align}"
        ));
        self.instruction(format!("store i64 {jm1}, ptr {j_slot}"));
        self.jump(&ins_inner);

        self.begin(&ins_place);
        let final_j = self.value(format!("load i64, ptr {j_slot}"));
        let final_j_ptr = self.element_pointer(element, &data, &final_j);
        let key_final = self.value(format!("load {elem_ty}, ptr {key_slot}, align {align}"));
        self.instruction(format!(
            "store {elem_ty} {key_final}, ptr {final_j_ptr}, align {align}"
        ));
        self.jump(&ins_outer_next);

        self.begin(&ins_outer_next);
        let next_i = self.value(format!("add i64 {idx_i}, 1"));
        self.instruction(format!("store i64 {next_i}, ptr {i_slot}"));
        self.jump(&ins_outer);

        self.begin(&ins_block_next);
        self.instruction(format!("store i64 {block_end}, ptr {block_slot}"));
        self.jump(&ins_block);

        self.begin(&merge_init);
        let pointer_type = Type::Reference(Box::new(Type::Unit), false);
        let source_slot = self.spill(&pointer_type, &data);
        let target_slot = self.spill(&pointer_type, &scratch);
        let width_slot = self.spill(&Type::I64, &SORT_RUN_WIDTH.to_string());
        let base_slot = self.spill(&Type::I64, "0");
        let left_slot = self.slot(&Type::I64);
        let right_slot = self.slot(&Type::I64);
        let output_slot = self.slot(&Type::I64);
        let pass = self.label();
        let runs = self.label();
        let merge_start = self.label();
        let copy_only_left = self.label();
        let choose = self.label();
        let take_l = self.label();
        let take_r = self.label();
        let copy_right_tail = self.label();
        let copy_left_tail = self.label();
        let next_run = self.label();
        let next_pass = self.label();
        let done = self.label();
        self.jump(&pass);
        self.begin(&pass);
        let width = self.value(format!("load i64, ptr {width_slot}"));
        let more = self.value(format!("icmp ult i64 {width}, {length}"));
        self.branch(&more, &runs, &done);
        self.begin(&runs);
        let source = self.value(format!("load ptr, ptr {source_slot}"));
        let target = self.value(format!("load ptr, ptr {target_slot}"));
        let base = self.value(format!("load i64, ptr {base_slot}"));
        let remaining = self.value(format!("sub i64 {length}, {base}"));
        let short = self.value(format!("icmp ult i64 {remaining}, {width}"));
        let count = self.value(format!("select i1 {short}, i64 {remaining}, i64 {width}"));
        let middle = self.value(format!("add i64 {base}, {count}"));
        let remaining = self.value(format!("sub i64 {length}, {middle}"));
        let short = self.value(format!("icmp ult i64 {remaining}, {width}"));
        let count = self.value(format!("select i1 {short}, i64 {remaining}, i64 {width}"));
        let finish = self.value(format!("add i64 {middle}, {count}"));
        let has_right_run = self.value(format!("icmp ult i64 {middle}, {finish}"));
        self.branch(&has_right_run, &merge_start, &copy_only_left);
        self.begin(&copy_only_left);
        self.move_array_run(element, &source, &target, &base, &middle, &base);
        self.jump(&next_run);
        self.begin(&merge_start);
        self.instruction(format!("store i64 {base}, ptr {left_slot}"));
        self.instruction(format!("store i64 {middle}, ptr {right_slot}"));
        self.instruction(format!("store i64 {base}, ptr {output_slot}"));
        self.jump(&choose);
        self.begin(&choose);
        let left = self.value(format!("load i64, ptr {left_slot}"));
        let right = self.value(format!("load i64, ptr {right_slot}"));
        let output = self.value(format!("load i64, ptr {output_slot}"));
        let left_pointer = self.element_pointer(element, &source, &left);
        let right_pointer = self.element_pointer(element, &source, &right);
        let output_pointer = self.element_pointer(element, &target, &output);
        let take_right = self.compare_sort_elements(
            element,
            align,
            &left_pointer,
            &right_pointer,
            dynamic_comparator,
            direct,
            by_value,
        );
        self.branch(&take_right, &take_r, &take_l);
        self.begin(&take_l);
        let left_val = self.value(format!("load {elem_ty}, ptr {left_pointer}, align {align}"));
        self.instruction(format!(
            "store {elem_ty} {left_val}, ptr {output_pointer}, align {align}"
        ));
        let next_left = self.value(format!("add i64 {left}, 1"));
        let next_output_l = self.value(format!("add i64 {output}, 1"));
        self.instruction(format!("store i64 {next_left}, ptr {left_slot}"));
        self.instruction(format!("store i64 {next_output_l}, ptr {output_slot}"));
        let more_left = self.value(format!("icmp ult i64 {next_left}, {middle}"));
        self.branch(&more_left, &choose, &copy_right_tail);
        self.begin(&take_r);
        let right_val = self.value(format!(
            "load {elem_ty}, ptr {right_pointer}, align {align}"
        ));
        self.instruction(format!(
            "store {elem_ty} {right_val}, ptr {output_pointer}, align {align}"
        ));
        let next_right = self.value(format!("add i64 {right}, 1"));
        let next_output_r = self.value(format!("add i64 {output}, 1"));
        self.instruction(format!("store i64 {next_right}, ptr {right_slot}"));
        self.instruction(format!("store i64 {next_output_r}, ptr {output_slot}"));
        let more_right = self.value(format!("icmp ult i64 {next_right}, {finish}"));
        self.branch(&more_right, &choose, &copy_left_tail);
        self.begin(&copy_right_tail);
        let tail_right = self.value(format!("load i64, ptr {right_slot}"));
        let tail_out_r = self.value(format!("load i64, ptr {output_slot}"));
        self.move_array_run(element, &source, &target, &tail_right, &finish, &tail_out_r);
        self.jump(&next_run);
        self.begin(&copy_left_tail);
        let tail_left = self.value(format!("load i64, ptr {left_slot}"));
        let tail_out_l = self.value(format!("load i64, ptr {output_slot}"));
        self.move_array_run(element, &source, &target, &tail_left, &middle, &tail_out_l);
        self.jump(&next_run);
        self.begin(&next_run);
        self.instruction(format!("store i64 {finish}, ptr {base_slot}"));
        let more = self.value(format!("icmp ult i64 {finish}, {length}"));
        self.branch(&more, &runs, &next_pass);
        self.begin(&next_pass);
        self.instruction(format!("store ptr {target}, ptr {source_slot}"));
        self.instruction(format!("store ptr {source}, ptr {target_slot}"));
        let remaining = self.value(format!("sub i64 {length}, {width}"));
        let last = self.value(format!("icmp uge i64 {width}, {remaining}"));
        let doubled = self.value(format!("add i64 {width}, {width}"));
        let width = self.value(format!("select i1 {last}, i64 {length}, i64 {doubled}"));
        self.instruction(format!("store i64 {width}, ptr {width_slot}"));
        self.instruction(format!("store i64 0, ptr {base_slot}"));
        self.jump(&pass);
        self.begin(&done);
        let final_data = self.value(format!("load ptr, ptr {source_slot}"));
        let empty_data = self.value(format!("load ptr, ptr {target_slot}"));
        self.instruction(format!("call void @tz.free(ptr {empty_data})"));
        if let Some((comparator_value, comparator_type)) = dynamic_comparator {
            self.drop_value(comparator_type, comparator_value);
        }
        self.value(format!(
            "insertvalue %tz.array {copied}, ptr {final_data}, 0"
        ))
    }

    /// Evaluates whether `right_pointer` must precede `left_pointer` in stable sort order:
    /// strictly `compare(left, right) > 0`, with `f32`/`f64` NaN placed after numbers while
    /// preserving original order for equal keys and two NaNs.
    #[allow(clippy::too_many_arguments)]
    fn compare_sort_elements(
        &mut self,
        element: &Type,
        align: usize,
        left_pointer: &str,
        right_pointer: &str,
        dynamic_comparator: Option<(&str, &Type)>,
        direct: Option<&BorrowedCall>,
        by_value: bool,
    ) -> String {
        let elem_ty = self.ty(element);
        let (arg_type, left_arg, right_arg, loaded_pair) = if by_value {
            let left_raw = self.value(format!("load {elem_ty}, ptr {left_pointer}, align {align}"));
            let left_val = self.clone_value(element, &left_raw);
            let right_raw = self.value(format!(
                "load {elem_ty}, ptr {right_pointer}, align {align}"
            ));
            let right_val = self.clone_value(element, &right_raw);
            (
                element.clone(),
                left_val,
                right_val,
                Some((left_raw, right_raw)),
            )
        } else {
            let left_borrow = self.borrowed_element(element, left_pointer);
            let right_borrow = self.borrowed_element(element, right_pointer);
            (
                Type::Reference(Box::new(element.clone()), false),
                left_borrow,
                right_borrow,
                None,
            )
        };
        let comparison = if let Some(call) = direct {
            self.emit_borrowed_call(call, &[left_arg, right_arg])
        } else {
            let (comparator_value, comparator_type) =
                dynamic_comparator.expect("dynamic sort passes comparator closure");
            let (partial, rest) = self.apply_value(
                comparator_value,
                comparator_type,
                Some((&arg_type, &left_arg)),
                true,
            );
            self.apply_value(&partial, &rest, Some((&arg_type, &right_arg)), false)
                .0
        };
        let mut take_right = self.value(format!("icmp sgt i64 {comparison}, 0"));
        if matches!(element, Type::Binary(32 | 64)) {
            let (left_value, right_value) = if let Some((left_raw, right_raw)) = &loaded_pair {
                (left_raw.clone(), right_raw.clone())
            } else {
                (
                    self.value(format!("load {elem_ty}, ptr {left_pointer}, align {align}")),
                    self.value(format!(
                        "load {elem_ty}, ptr {right_pointer}, align {align}"
                    )),
                )
            };
            let left_nan = self.value(format!("fcmp uno {elem_ty} {left_value}, {left_value}"));
            let right_nan = self.value(format!("fcmp uno {elem_ty} {right_value}, {right_value}"));
            let unordered = self.value(format!("or i1 {left_nan}, {right_nan}"));
            let right_number = self.value(format!("xor i1 {right_nan}, true"));
            let nan_order = self.value(format!("and i1 {left_nan}, {right_number}"));
            take_right = self.value(format!(
                "select i1 {unordered}, i1 {nan_order}, i1 {take_right}"
            ));
        }
        take_right
    }

    fn move_array_run(
        &mut self,
        element: &Type,
        source: &str,
        target: &str,
        start: &str,
        finish: &str,
        output: &str,
    ) {
        let count = self.value(format!("sub i64 {finish}, {start}"));
        let source_ptr = self.element_pointer(element, source, start);
        let target_ptr = self.element_pointer(element, target, output);
        self.vector_copy_slots(element, &target_ptr, &source_ptr, &count, false);
    }

    fn bump_arena_state(&mut self, arena_ty: &Type, arena_ptr: &str) -> String {
        let slot = self.field_slot(arena_ty, 0);
        let field_ptr = self.value(format!(
            "getelementptr inbounds {}, ptr {arena_ptr}, i32 0, i32 {slot}",
            self.ty(arena_ty)
        ));
        let word = self.value(format!("load i64, ptr {field_ptr}"));
        self.value(format!("inttoptr i64 {word} to ptr"))
    }

    /// C17: inline O(1) bump-pointer fast path; falls back to `@tz.bump.alloc_slow` on chunk
    /// overflow or initial allocation. `bytes` must be positive and bounded by `allocation_size`.
    fn emit_bump_alloc(&mut self, state: &str, bytes: &str, align: usize) -> String {
        const STATE: &str = "{ ptr, ptr, ptr, ptr, i64, i64, i64 }";
        let cursor_slot = self.value(format!(
            "getelementptr inbounds {STATE}, ptr {state}, i32 0, i32 0"
        ));
        let end_slot = self.value(format!(
            "getelementptr inbounds {STATE}, ptr {state}, i32 0, i32 1"
        ));
        let cursor = self.value(format!("load ptr, ptr {cursor_slot}"));
        let end = self.value(format!("load ptr, ptr {end_slot}"));
        let cur_i = self.value(format!("ptrtoint ptr {cursor} to i64"));
        let end_i = self.value(format!("ptrtoint ptr {end} to i64"));
        let avail = self.value(format!("sub i64 {end_i}, {cur_i}"));
        let (fits, pad) = if align <= 1 {
            (self.value(format!("icmp ule i64 {bytes}, {avail}")), None)
        } else {
            let neg = self.value(format!("sub i64 0, {cur_i}"));
            let pad = self.value(format!("and i64 {neg}, {}", align - 1));
            let pad_ok = self.value(format!("icmp ule i64 {pad}, {avail}"));
            let rem = self.value(format!("sub i64 {avail}, {pad}"));
            let bytes_ok = self.value(format!("icmp ule i64 {bytes}, {rem}"));
            let fits = self.value(format!("and i1 {pad_ok}, {bytes_ok}"));
            (fits, Some(pad))
        };
        let fast = self.label();
        let slow = self.label();
        let done = self.label();
        self.branch(&fits, &fast, &slow);
        self.begin(&fast);
        let aligned = match pad {
            Some(pad) => self.value(format!(
                "getelementptr inbounds i8, ptr {cursor}, i64 {pad}"
            )),
            None => cursor,
        };
        let next = self.value(format!(
            "getelementptr inbounds i8, ptr {aligned}, i64 {bytes}"
        ));
        self.instruction(format!("store ptr {next}, ptr {cursor_slot}"));
        let alloc_slot = self.value(format!(
            "getelementptr inbounds {STATE}, ptr {state}, i32 0, i32 4"
        ));
        let old_alloc = self.value(format!("load i64, ptr {alloc_slot}"));
        let new_alloc = self.value(format!("add i64 {old_alloc}, {bytes}"));
        self.instruction(format!("store i64 {new_alloc}, ptr {alloc_slot}"));
        self.jump(&done);
        self.begin(&slow);
        let slow_ptr = self.value(format!(
            "call ptr @tz.bump.alloc_slow(ptr {state}, i64 {bytes}, i64 {})",
            align.max(1)
        ));
        self.jump(&done);
        self.begin(&done);
        self.value(format!(
            "phi ptr [ {aligned}, %{fast} ], [ {slow_ptr}, %{slow} ]"
        ))
    }

    /// C17: lowers the private `BumpArena.__*` builtins.
    pub(super) fn bump_arena_builtin(
        &mut self,
        instance: &BuiltinInstance,
        signature: &Type,
    ) -> String {
        use Builtin::*;
        const STATE: &str = "{ ptr, ptr, ptr, ptr, i64, i64, i64 }";
        let Type::Function(parameters, _) = signature else {
            unreachable!("bump arena builtin has function type")
        };
        match instance.builtin {
            BumpArenaNew => {
                // Reject negative capacity and capacity + 16 overflow with AllocationSize.
                let valid = self.value("icmp ule i64 %arg0, 9223372036854775791");
                self.guard(&valid, TrapKind::AllocationSize);
                self.value("call i64 @tz.bump.new(i64 %arg0)")
            }
            BumpArenaDrop => {
                let state = self.value("inttoptr i64 %arg0 to ptr");
                self.instruction(format!("call void @tz.bump.drop(ptr {state})"));
                "0".to_owned()
            }
            BumpArenaReset => {
                let Type::Reference(arena_ty, true) = &parameters[0] else {
                    unreachable!("BumpArena.__reset takes ref mut BumpArena")
                };
                let state = self.bump_arena_state(arena_ty, "%arg0");
                self.instruction(format!("call void @tz.bump.reset(ptr {state})"));
                "0".to_owned()
            }
            BumpArenaAllocatedBytes | BumpArenaCapacity => {
                let Type::Reference(arena_ty, false) = &parameters[0] else {
                    unreachable!("BumpArena reader takes ref BumpArena")
                };
                let state = self.bump_arena_state(arena_ty, "%arg0");
                let field = if instance.builtin == BumpArenaAllocatedBytes {
                    4
                } else {
                    5
                };
                let ptr = self.value(format!(
                    "getelementptr inbounds {STATE}, ptr {state}, i32 0, i32 {field}"
                ));
                self.value(format!("load i64, ptr {ptr}"))
            }
            BumpArenaAllocBytes => {
                let Type::Reference(arena_ty, false) = &parameters[1] else {
                    unreachable!("BumpArena.__alloc_bytes takes ref BumpArena")
                };
                let valid = self.value("icmp sge i64 %arg0, 0");
                self.guard(&valid, TrapKind::AllocationSize);
                let zero = self.value("icmp eq i64 %arg0, 0");
                let empty = self.label();
                let alloc = self.label();
                let done = self.label();
                self.branch(&zero, &empty, &alloc);
                self.begin(&empty);
                self.jump(&done);
                self.begin(&alloc);
                let state = self.bump_arena_state(arena_ty, "%arg1");
                let data = self.emit_bump_alloc(&state, "%arg0", 1);
                self.memset_bytes(&data, "0", "%arg0");
                let alloc_end = self.block.clone();
                self.jump(&done);
                self.begin(&done);
                let ptr = self.value(format!(
                    "phi ptr [ null, %{empty} ], [ {data}, %{alloc_end} ]"
                ));
                let view = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {ptr}, 0"
                ));
                self.value(format!("insertvalue %tz.array {view}, i64 %arg0, 1"))
            }
            BumpArenaCopySlice => {
                let element = &instance.types[0];
                let Type::Reference(arena_ty, false) = &parameters[1] else {
                    unreachable!("BumpArena.__copy_slice takes ref BumpArena")
                };
                let source = self.value("extractvalue %tz.array %arg0, 0");
                let length = self.value("extractvalue %tz.array %arg0, 1");
                let zero = self.value(format!("icmp eq i64 {length}, 0"));
                let empty = self.label();
                let alloc = self.label();
                let done = self.label();
                self.branch(&zero, &empty, &alloc);
                self.begin(&empty);
                self.jump(&done);
                self.begin(&alloc);
                let elem_ty = self.ty(element);
                let bytes = self.allocation_size(&elem_ty, &length);
                let align = storage_layout(element, self.module).1.max(1);
                let state = self.bump_arena_state(arena_ty, "%arg1");
                let target = self.emit_bump_alloc(&state, &bytes, align);
                self.vector_copy_slots(element, &target, &source, &length, false);
                let alloc_end = self.block.clone();
                self.jump(&done);
                self.begin(&done);
                let ptr = self.value(format!(
                    "phi ptr [ null, %{empty} ], [ {target}, %{alloc_end} ]"
                ));
                let view = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {ptr}, 0"
                ));
                self.value(format!("insertvalue %tz.array {view}, i64 {length}, 1"))
            }
            BumpArenaInitSlice => {
                let element = &instance.types[0];
                let initializer = parameters[1].clone();
                let Type::Reference(arena_ty, false) = &parameters[2] else {
                    unreachable!("BumpArena.__init_slice takes ref BumpArena")
                };
                let elem_ty = self.ty(element);
                let bytes = self.allocation_size(&elem_ty, "%arg0");
                let zero = self.value("icmp eq i64 %arg0, 0");
                let empty = self.label();
                let alloc = self.label();
                let done = self.label();
                self.branch(&zero, &empty, &alloc);
                self.begin(&empty);
                self.jump(&done);
                self.begin(&alloc);
                let align = storage_layout(element, self.module).1.max(1);
                let state = self.bump_arena_state(arena_ty, "%arg2");
                let target = self.emit_bump_alloc(&state, &bytes, align);
                self.array_loop("%arg0", |emitter, index| {
                    let value = emitter
                        .apply_value("%arg1", &initializer, Some((&Type::I64, index)), true)
                        .0;
                    let slot = emitter.element_pointer(element, &target, index);
                    emitter.instruction(format!("store {elem_ty} {value}, ptr {slot}"));
                });
                let alloc_end = self.block.clone();
                self.jump(&done);
                self.begin(&done);
                let ptr = self.value(format!(
                    "phi ptr [ null, %{empty} ], [ {target}, %{alloc_end} ]"
                ));
                self.drop_value(&initializer, "%arg1");
                let view = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {ptr}, 0"
                ));
                self.value(format!("insertvalue %tz.array {view}, i64 %arg0, 1"))
            }
            BumpArenaFillSlice => {
                let element = &instance.types[0];
                let Type::Reference(arena_ty, false) = &parameters[2] else {
                    unreachable!("BumpArena.__fill_slice takes ref BumpArena")
                };
                let elem_ty = self.ty(element);
                let bytes = self.allocation_size(&elem_ty, "%arg0");
                let zero = self.value("icmp eq i64 %arg0, 0");
                let empty = self.label();
                let alloc = self.label();
                let done = self.label();
                self.branch(&zero, &empty, &alloc);
                self.begin(&empty);
                self.jump(&done);
                self.begin(&alloc);
                let align = storage_layout(element, self.module).1.max(1);
                let state = self.bump_arena_state(arena_ty, "%arg2");
                let target = self.emit_bump_alloc(&state, &bytes, align);
                self.fill_slots(element, &target, "%arg1", "%arg0");
                let alloc_end = self.block.clone();
                self.jump(&done);
                self.begin(&done);
                let ptr = self.value(format!(
                    "phi ptr [ null, %{empty} ], [ {target}, %{alloc_end} ]"
                ));
                let view = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {ptr}, 0"
                ));
                self.value(format!("insertvalue %tz.array {view}, i64 %arg0, 1"))
            }
            BumpArenaAlloc => {
                let element = &instance.types[0];
                let Type::Reference(arena_ty, false) = &parameters[1] else {
                    unreachable!("BumpArena.__alloc takes ref BumpArena")
                };
                let elem_ty = self.ty(element);
                let bytes = self.allocation_size(&elem_ty, "1");
                let align = storage_layout(element, self.module).1.max(1);
                let state = self.bump_arena_state(arena_ty, "%arg1");
                let target = self.emit_bump_alloc(&state, &bytes, align);
                self.instruction(format!("store {elem_ty} %arg0, ptr {target}"));
                target
            }
            _ => unreachable!("not a BumpArena builtin"),
        }
    }

    /// Evaluates a callback argument to a synchronous higher-order builtin without heap-allocating
    /// its capture environment whenever the target is known or fits in the frame buffer budget
    /// (PR27).
    fn prepare_callback(
        &mut self,
        argument: &TypedExpr,
        arity: usize,
        single_shot: bool,
        later: &[&TypedExpr],
        drop_before_end: bool,
    ) -> CallbackArg {
        let is_place = self.is_place(argument);
        let later_mutates = later
            .iter()
            .any(|later| call_specialization::may_mutate(later, self.module));
        if (!is_place || !later_mutates)
            && let Some(target) =
                call_specialization::target(argument, &self.known_closures, self.module)
        {
            let function = &self.module.functions[target.function];
            if target.bound + arity == function.parameters.len()
                && self.specializations.can_borrow(target, self.module)
            {
                let take_place = is_place
                    && (!argument.ty.is_copy(&self.module.types())
                        || (drop_before_end && !self.clones_on_take(argument)));
                if take_place {
                    if let Some(call) = self.prepare_taken_place_call(argument, target) {
                        return CallbackArg::Borrowed(call);
                    }
                } else if !self.is_place(call_specialization::transparent(argument, self.module))
                    && target.bound > 0
                    && function.signature.parameters[..target.bound]
                        .iter()
                        .all(|ty| !ty.needs_drop(&self.module.types()))
                {
                    let captures = self
                        .capture_values(argument)
                        .into_iter()
                        .map(|(value, _)| value)
                        .collect();
                    return CallbackArg::Borrowed(BorrowedCall {
                        target,
                        symbol: format!("@tz.fn.{}", self.globals.function_name(target.function)),
                        captures,
                        lent: None,
                        cleanup: Vec::new(),
                    });
                } else if let Some(call) = self.prepare_borrowed_call(argument, target, later) {
                    return CallbackArg::Borrowed(call);
                }
            }
        }
        if single_shot {
            let inner = self.skip_identity_calls(argument);
            if !self.is_place(inner)
                && let Some(target) =
                    call_specialization::target(inner, &self.known_closures, self.module)
            {
                let function = &self.module.functions[target.function];
                if !function.owned_captures && target.bound + arity == function.parameters.len() {
                    let values = match &inner.kind {
                        TypedExprKind::Closure(_, values) => {
                            self.owned_capture_values(values, inner.span)
                        }
                        TypedExprKind::Call(_, values) => {
                            values.iter().map(|value| self.expression(value)).collect()
                        }
                        TypedExprKind::Function(_) => Vec::new(),
                        _ => unreachable!("known temporary closures have explicit captures"),
                    };
                    let captures = values
                        .into_iter()
                        .zip(&function.signature.parameters[..target.bound])
                        .map(|(value, ty)| (ty.clone(), value))
                        .collect();
                    let symbol = format!("@tz.fn.{}", self.globals.function_name(target.function));
                    return CallbackArg::Owned {
                        symbol,
                        target,
                        captures,
                    };
                }
            }
        }
        if !is_place {
            let (value, frames) = self.take_operand(argument);
            let borrowed = !frames.is_empty() || !single_shot || drop_before_end;
            return CallbackArg::Closure {
                value,
                ty: argument.ty.clone(),
                frames,
                borrowed,
                owned: true,
            };
        }
        if !later_mutates
            && !self.frees_lent(argument, later)
            && argument.ty.is_copy(&self.module.types())
            && !(drop_before_end && !self.clones_on_take(argument))
        {
            let value = self.expression_mode(argument, false);
            return CallbackArg::Closure {
                value,
                ty: argument.ty.clone(),
                frames: Vec::new(),
                borrowed: true,
                owned: false,
            };
        }
        let (value, frames) = self.take_operand(argument);
        let borrowed = !frames.is_empty() || !single_shot || drop_before_end;
        CallbackArg::Closure {
            value,
            ty: argument.ty.clone(),
            frames,
            borrowed,
            owned: true,
        }
    }

    /// Like `prepare_borrowed_call`, but moves a place closure out without relocating its stack
    /// frame so its drop runs immediately on `finish_borrowed_call` (e.g. before autorelease pool
    /// pop or for a non-Copy closure).
    fn prepare_taken_place_call(
        &mut self,
        callee: &TypedExpr,
        target: ClosureTarget,
    ) -> Option<BorrowedCall> {
        let function = &self.module.functions[target.function];
        let symbol = if target.bound == 0
            || function.signature.parameters[..target.bound]
                .iter()
                .all(|ty| !ty.needs_drop(&self.module.types()))
        {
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
        let callee = self.skip_identity_calls(callee);
        let (value, frames) = self.take_operand(callee);
        let environment = self.value(format!("extractvalue %tz.closure {value}, 1"));
        let mut captures = Vec::with_capacity(target.bound);
        for index in 0..target.bound {
            captures.push(self.closure_capture_value(function, target.bound, index, &environment));
        }
        let mut cleanup = Vec::new();
        if callee.ty.needs_drop(&self.module.types()) {
            cleanup.push((callee.ty.clone(), value, frames));
        }
        Some(BorrowedCall {
            target,
            symbol,
            captures,
            lent: None,
            cleanup,
        })
    }

    fn invoke_callback(&mut self, callback: &CallbackArg, argument: (&Type, &str)) -> String {
        match callback {
            CallbackArg::Borrowed(call) => self.emit_borrowed_call(call, &[argument.1.to_owned()]),
            CallbackArg::Owned {
                symbol,
                target,
                captures,
            } => {
                let mut values: Vec<String> = Vec::with_capacity(captures.len() + 1);
                for (_, value) in captures {
                    self.forget_temporary(value);
                    values.push(value.clone());
                }
                values.push(argument.1.to_owned());
                let passed = self.pass_values(target.function, 0, &values);
                self.emit_fastcc_call(target.function, 0, symbol, &passed, None)
            }
            CallbackArg::Closure {
                value,
                ty,
                borrowed,
                ..
            } => {
                if !*borrowed {
                    self.forget_temporary(value);
                }
                self.apply_value(value, ty, Some(argument), *borrowed).0
            }
        }
    }

    fn finish_callback_called(&mut self, callback: &CallbackArg) {
        match callback {
            CallbackArg::Borrowed(call) => self.finish_borrowed_call(call),
            CallbackArg::Owned { .. } => {}
            CallbackArg::Closure {
                value,
                ty,
                frames,
                borrowed,
                owned,
            } => {
                if *borrowed && *owned {
                    self.drop_framed(ty, value, frames);
                }
            }
        }
    }

    fn finish_callback_uncalled(&mut self, callback: &CallbackArg) {
        match callback {
            CallbackArg::Borrowed(call) => self.finish_borrowed_call(call),
            CallbackArg::Owned { captures, .. } => {
                for (ty, value) in captures.iter().rev() {
                    self.forget_temporary(value);
                    if ty.needs_drop(&self.module.types()) {
                        self.drop_value(ty, value);
                    }
                }
            }
            CallbackArg::Closure {
                value,
                ty,
                frames,
                owned,
                ..
            } => {
                if *owned {
                    self.drop_framed(ty, value, frames);
                }
            }
        }
    }

    /// Lowers a direct full call to a synchronous higher-order builtin inline (PR27), preserving
    /// left-to-right argument evaluation order and exact trap/lock/drop semantics.
    pub(super) fn higher_order_builtin_call(
        &mut self,
        instance: &BuiltinInstance,
        callee_ty: &Type,
        arguments: &[TypedExpr],
    ) -> String {
        let order: Vec<usize> = (0..arguments.len()).collect();
        self.emit_higher_order_builtin(instance, callee_ty, arguments, &order)
    }

    /// Lowers `piped |> builtin prefix...` inline (PR27): evaluates `piped` first (left-to-right),
    /// then `prefix` left-to-right, then emits the builtin body.
    pub(super) fn higher_order_builtin_pipe(
        &mut self,
        instance: &BuiltinInstance,
        callee_ty: &Type,
        piped: &TypedExpr,
        prefix: &[TypedExpr],
    ) -> String {
        let mut arguments = Vec::with_capacity(prefix.len() + 1);
        arguments.extend(prefix.iter().cloned());
        arguments.push(piped.clone());
        let mut order = Vec::with_capacity(arguments.len());
        order.push(prefix.len());
        order.extend(0..prefix.len());
        self.emit_higher_order_builtin(instance, callee_ty, &arguments, &order)
    }

    fn emit_higher_order_builtin(
        &mut self,
        instance: &BuiltinInstance,
        callee_ty: &Type,
        arguments: &[TypedExpr],
        eval_order: &[usize],
    ) -> String {
        let count = arguments.len();
        let result_ty = callee_ty.after_arguments(count);
        let temporary_base = self.temporaries.len();
        let mut borrow_cleanup = Vec::new();
        let mut values = vec![String::new(); count];
        let mut callbacks: Vec<Option<CallbackArg>> = (0..count).map(|_| None).collect();
        let callback_slots = call_specialization::inline_builtin_callback_params(instance.builtin);
        let drop_before_end = matches!(
            instance.builtin,
            Builtin::ObjcWithAutoreleasePool | Builtin::RoutineWithLockedThread
        );

        for (step, &index) in eval_order.iter().enumerate() {
            let argument = &arguments[index];
            if instance.builtin == Builtin::DomainRun && index == 0 {
                // `Domain.__run` keeps the runtime thunk ABI; only avoid heap allocation when the
                // closure is borrowed from a caller specialization or fits in frame storage.
                continue;
            }
            if callback_slots.contains(&index) {
                let single_shot = !(instance.builtin == Builtin::CondWaitWith && index == 2);
                let later: Vec<&TypedExpr> = eval_order[step + 1..]
                    .iter()
                    .map(|&later| &arguments[later])
                    .collect();
                callbacks[index] =
                    Some(self.prepare_callback(argument, 1, single_shot, &later, drop_before_end));
            } else if let TypedExprKind::BorrowOperand(operand) = &argument.kind {
                values[index] = self.operand_borrow(argument, operand, &mut borrow_cleanup);
            } else {
                values[index] = self.expression(argument);
            }
        }

        let result = match instance.builtin {
            Builtin::ArrayUpdate => {
                let element = instance.types[0].clone();
                let element_type = self.ty(&element);
                let collection = Type::Array(Box::new(element.clone()));
                let cb = callbacks[1].as_ref().unwrap();
                let first = self.checked_element_pointer(&collection, &values[2], &values[0]);
                let previous = self.value(format!("load {element_type}, ptr {first}"));
                let replacement = self.invoke_callback(cb, (&element, &previous));
                self.instruction(format!("store {element_type} {replacement}, ptr {first}"));
                self.finish_callback_called(cb);
                values[2].clone()
            }
            Builtin::MutexWith => {
                let Type::Reference(record, false) = &arguments[0].ty else {
                    unreachable!("Mutex.with_lock borrows the mutex")
                };
                let value = instance.types[0].clone();
                let cb = callbacks[1].as_ref().unwrap();
                self.emit_mutex_with(record, &value, &values[0], |emitter, borrow, pointer| {
                    let output = emitter.invoke_callback(cb, (borrow, pointer));
                    emitter.finish_callback_called(cb);
                    output
                })
            }
            Builtin::RwMutexWithRead | Builtin::RwMutexWithWrite => {
                let Type::Reference(record, false) = &arguments[0].ty else {
                    unreachable!("an RwMutex operation borrows the lock")
                };
                let value = instance.types[0].clone();
                let write = instance.builtin == Builtin::RwMutexWithWrite;
                let cb = callbacks[1].as_ref().unwrap();
                self.emit_rw_mutex_with(
                    record,
                    &value,
                    write,
                    &values[0],
                    |emitter, borrow, lent| {
                        let output = emitter.invoke_callback(cb, (borrow, lent));
                        emitter.finish_callback_called(cb);
                        output
                    },
                )
            }
            Builtin::AnchorRead | Builtin::AnchorReadShared => {
                let value_ty = codegen_identity(&instance.types[0]);
                let out_ty = &instance.types[1];
                let cb = callbacks[0].as_ref().unwrap();
                let shared = instance.builtin == Builtin::AnchorReadShared;
                let joins = shared && {
                    let types = self.module.types();
                    anchor::type_may_wake_wait(out_ty, &types)
                        || match cb {
                            CallbackArg::Borrowed(call) => self.module.functions
                                [call.target.function]
                                .signature
                                .parameters[..call.target.bound]
                                .iter()
                                .any(|ty| anchor::type_may_wake_wait(ty, &types)),
                            CallbackArg::Owned { captures, .. } => captures
                                .iter()
                                .any(|(ty, _)| anchor::type_may_wake_wait(ty, &types)),
                            CallbackArg::Closure { .. } => true,
                        }
                };
                self.emit_anchor_read(
                    shared,
                    joins,
                    &value_ty,
                    out_ty,
                    &result_ty,
                    &values[1],
                    |emitter, borrow_ty, box_ptr| {
                        let produced = emitter.invoke_callback(cb, (borrow_ty, box_ptr));
                        emitter.finish_callback_called(cb);
                        produced
                    },
                    |emitter| emitter.finish_callback_uncalled(cb),
                )
            }
            Builtin::AnchorUpdate => {
                let value_ty = codegen_identity(&instance.types[0]);
                let cb = callbacks[0].as_ref().unwrap();
                self.emit_anchor_update(
                    &value_ty,
                    &result_ty,
                    &values[1],
                    |emitter, val_ty, old_val| {
                        let updated = emitter.invoke_callback(cb, (val_ty, old_val));
                        emitter.finish_callback_called(cb);
                        updated
                    },
                    |emitter| emitter.finish_callback_uncalled(cb),
                )
            }
            Builtin::OnceValueGet => {
                let Type::Reference(record, false) = &arguments[0].ty else {
                    unreachable!("OnceValue.get borrows the cell")
                };
                let value = instance.types[0].clone();
                let cb = callbacks[1].as_ref().unwrap();
                self.emit_once_value_get(
                    record,
                    &value,
                    &values[0],
                    |emitter| emitter.invoke_callback(cb, (&Type::Unit, "0")),
                    |emitter| emitter.finish_callback_called(cb),
                    |emitter| emitter.finish_callback_uncalled(cb),
                )
            }
            Builtin::CondWaitWith => {
                let Type::Reference(cond_record, false) = &arguments[0].ty else {
                    unreachable!("Cond.wait_with borrows the condition")
                };
                let Type::Reference(lock_record, false) = &arguments[1].ty else {
                    unreachable!("Cond.wait_with borrows the mutex")
                };
                let value = instance.types[0].clone();
                let ready = callbacks[2].as_ref().unwrap();
                let body = callbacks[3].as_ref().unwrap();
                self.emit_cond_wait_with(
                    cond_record,
                    lock_record,
                    &value,
                    &values[0],
                    &values[1],
                    |emitter, shared, viewed| emitter.invoke_callback(ready, (shared, viewed)),
                    |emitter| emitter.finish_callback_called(ready),
                    |emitter, exclusive, pointer| {
                        let output = emitter.invoke_callback(body, (exclusive, pointer));
                        emitter.finish_callback_called(body);
                        output
                    },
                )
            }
            Builtin::RoutineWithLockedThread => {
                let cb = callbacks[0].as_ref().unwrap();
                let value = self.emit_routine_with_locked_thread(|emitter| {
                    emitter.invoke_callback(cb, (&Type::Unit, "0"))
                });
                self.finish_callback_called(cb);
                value
            }
            Builtin::ObjcWithAutoreleasePool => {
                let cb = callbacks[0].as_ref().unwrap();
                self.emit_objc_with_autorelease_pool(|emitter| {
                    let value = emitter.invoke_callback(cb, (&Type::Unit, "0"));
                    emitter.finish_callback_called(cb);
                    value
                })
            }
            Builtin::DomainRun => {
                let arg = &arguments[0];
                let borrowed_param = matches!(arg.kind, TypedExprKind::Local(id) if self.borrowed_locals.contains(&id));
                if borrowed_param || (self.is_place(arg) && arg.ty.is_copy(&self.module.types())) {
                    let closure = self.expression_mode(arg, false);
                    self.domain_run_borrowed(instance, callee_ty, &closure)
                } else {
                    let (closure, frames) = self.take_operand(arg);
                    let output = self.domain_run_borrowed(instance, callee_ty, &closure);
                    self.drop_framed(&arg.ty, &closure, &frames);
                    output
                }
            }
            _ => unreachable!("not a synchronous higher-order builtin"),
        };

        self.release_operands(borrow_cleanup);
        self.temporaries.truncate(temporary_base);
        self.remember_temporary(&result_ty, &result, &[]);
        result
    }

    /// Calls `Domain.run` through its single `borrowed: 1` specialization so the callback
    /// environment stays in the caller's entry-block `alloca` (within PM06's 1 KiB / 4 KiB budget)
    /// while preserving `tsuzuri_domain_run`'s function-call trap boundary (PR27).
    pub(super) fn domain_run_call(&mut self, id: usize, argument: &TypedExpr) -> Option<String> {
        let symbol = self.specializations.request_symbol(
            self.globals,
            Specialization {
                function: id,
                callbacks: Vec::new(),
                borrowed: 1,
                owned_captures: Vec::new(),
            },
        )?;
        let temporary_base = self.temporaries.len();
        let (closure, frames, drop_after) =
            if self.is_place(argument) && argument.ty.is_copy(&self.module.types()) {
                (self.expression_mode(argument, false), Vec::new(), false)
            } else {
                let (value, frames) = self.take_operand(argument);
                (value, frames, true)
            };
        let result_ty = self.module.functions[id].signature.result.clone();
        let arg = format!("{} {closure}", self.ty(&argument.ty));
        let result = self.emit_fastcc_call(id, 1, &symbol, &[arg], None);
        if drop_after {
            self.drop_framed(&argument.ty, &closure, &frames);
        }
        self.temporaries.truncate(temporary_base);
        self.remember_temporary(&result_ty, &result, &[]);
        Some(result)
    }
}

enum CallbackArg {
    Borrowed(BorrowedCall),
    Owned {
        symbol: String,
        target: ClosureTarget,
        captures: Vec<(Type, String)>,
    },
    Closure {
        value: String,
        ty: Type,
        frames: Vec<Frame>,
        borrowed: bool,
        owned: bool,
    },
}

/// C17: chunk management runtime for `BumpArena` (appended only when a program reaches `BumpArena`).
/// State layout: `{ ptr cursor, ptr end, ptr current, ptr first, i64 allocated, i64 total_cap, i64 next_cap }`.
/// Chunk header layout: `{ ptr next, i64 capacity }` (16 bytes on both 64-bit and wasm32; payload at +16).
pub(super) const BUMP_ARENA_RUNTIME: &str = "\
define internal i64 @tz.bump.new(i64 %capacity) nounwind {\n\
entry:\n\
  %state = call ptr @tz.alloc(i64 ptrtoint (ptr getelementptr ({ ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr null, i32 1) to i64))\n\
  %s0 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 0\n\
  %s1 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 1\n\
  %s2 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 2\n\
  %s3 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 3\n\
  %s4 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 4\n\
  %s5 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 5\n\
  %s6 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 6\n\
  store i64 0, ptr %s4\n\
  %has_cap = icmp ne i64 %capacity, 0\n\
  br i1 %has_cap, label %alloc_chunk, label %empty_state\n\
empty_state:\n\
  store ptr null, ptr %s0\n\
  store ptr null, ptr %s1\n\
  store ptr null, ptr %s2\n\
  store ptr null, ptr %s3\n\
  store i64 0, ptr %s5\n\
  store i64 0, ptr %s6\n\
  br label %done\n\
alloc_chunk:\n\
  %total = add i64 %capacity, 16\n\
  %chunk = call ptr @tz.alloc(i64 %total)\n\
  %c_next = getelementptr inbounds { ptr, i64 }, ptr %chunk, i32 0, i32 0\n\
  %c_cap = getelementptr inbounds { ptr, i64 }, ptr %chunk, i32 0, i32 1\n\
  store ptr null, ptr %c_next\n\
  store i64 %capacity, ptr %c_cap\n\
  %base = getelementptr inbounds i8, ptr %chunk, i64 16\n\
  %end = getelementptr inbounds i8, ptr %base, i64 %capacity\n\
  store ptr %base, ptr %s0\n\
  store ptr %end, ptr %s1\n\
  store ptr %chunk, ptr %s2\n\
  store ptr %chunk, ptr %s3\n\
  store i64 %capacity, ptr %s5\n\
  store i64 %capacity, ptr %s6\n\
  br label %done\n\
done:\n\
  %word = ptrtoint ptr %state to i64\n\
  ret i64 %word\n\
}\n\
define internal void @tz.bump.reset(ptr %state) nounwind {\n\
entry:\n\
  %null_state = icmp eq ptr %state, null\n\
  br i1 %null_state, label %done, label %live\n\
live:\n\
  %s0 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 0\n\
  %s1 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 1\n\
  %s2 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 2\n\
  %s3 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 3\n\
  %s4 = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 4\n\
  store i64 0, ptr %s4\n\
  %first = load ptr, ptr %s3\n\
  store ptr %first, ptr %s2\n\
  %has_first = icmp ne ptr %first, null\n\
  br i1 %has_first, label %rewind, label %clear\n\
rewind:\n\
  %cap_slot = getelementptr inbounds { ptr, i64 }, ptr %first, i32 0, i32 1\n\
  %cap = load i64, ptr %cap_slot\n\
  %base = getelementptr inbounds i8, ptr %first, i64 16\n\
  %end = getelementptr inbounds i8, ptr %base, i64 %cap\n\
  store ptr %base, ptr %s0\n\
  store ptr %end, ptr %s1\n\
  br label %done\n\
clear:\n\
  store ptr null, ptr %s0\n\
  store ptr null, ptr %s1\n\
  br label %done\n\
done:\n\
  ret void\n\
}\n\
define internal void @tz.bump.drop(ptr %state) nounwind {\n\
entry:\n\
  %null_state = icmp eq ptr %state, null\n\
  br i1 %null_state, label %done, label %start\n\
start:\n\
  %first_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 3\n\
  %first = load ptr, ptr %first_slot\n\
  br label %loop\n\
loop:\n\
  %chunk = phi ptr [ %first, %start ], [ %next, %free_chunk ]\n\
  %more = icmp ne ptr %chunk, null\n\
  br i1 %more, label %free_chunk, label %free_state\n\
free_chunk:\n\
  %next_slot = getelementptr inbounds { ptr, i64 }, ptr %chunk, i32 0, i32 0\n\
  %next = load ptr, ptr %next_slot\n\
  call void @tz.free(ptr %chunk)\n\
  br label %loop\n\
free_state:\n\
  call void @tz.free(ptr %state)\n\
  br label %done\n\
done:\n\
  ret void\n\
}\n\
define internal ptr @tz.bump.alloc_slow(ptr %state, i64 %bytes, i64 %align) cold noinline nounwind {\n\
entry:\n\
  %align_mask = sub i64 %align, 1\n\
  %max_bytes = sub i64 9223372036854775791, %align_mask\n\
  %too_big = icmp ugt i64 %bytes, %max_bytes\n\
  br i1 %too_big, label %trap, label %scan_init\n\
trap:\n\
  call void @llvm.trap()\n\
  unreachable\n\
scan_init:\n\
  %cur_chunk_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 2\n\
  %cur_chunk = load ptr, ptr %cur_chunk_slot\n\
  %has_cur = icmp ne ptr %cur_chunk, null\n\
  br i1 %has_cur, label %scan_loop, label %alloc_new\n\
scan_loop:\n\
  %prev = phi ptr [ %cur_chunk, %scan_init ], [ %cand, %scan_next ]\n\
  %next_ptr_slot = getelementptr inbounds { ptr, i64 }, ptr %prev, i32 0, i32 0\n\
  %cand = load ptr, ptr %next_ptr_slot\n\
  %cand_null = icmp eq ptr %cand, null\n\
  br i1 %cand_null, label %alloc_new, label %check_cand\n\
check_cand:\n\
  %cand_cap_slot = getelementptr inbounds { ptr, i64 }, ptr %cand, i32 0, i32 1\n\
  %cand_cap = load i64, ptr %cand_cap_slot\n\
  %cand_base = getelementptr inbounds i8, ptr %cand, i64 16\n\
  %cand_base_i = ptrtoint ptr %cand_base to i64\n\
  %cand_neg = sub i64 0, %cand_base_i\n\
  %cand_pad = and i64 %cand_neg, %align_mask\n\
  %cand_pad_ok = icmp ule i64 %cand_pad, %cand_cap\n\
  %cand_rem = sub i64 %cand_cap, %cand_pad\n\
  %cand_fits = icmp ule i64 %bytes, %cand_rem\n\
  %cand_ok = and i1 %cand_pad_ok, %cand_fits\n\
  br i1 %cand_ok, label %reuse_cand, label %scan_next\n\
scan_next:\n\
  br label %scan_loop\n\
reuse_cand:\n\
  %reuse_out = getelementptr inbounds i8, ptr %cand_base, i64 %cand_pad\n\
  %reuse_cursor = getelementptr inbounds i8, ptr %reuse_out, i64 %bytes\n\
  %reuse_end = getelementptr inbounds i8, ptr %cand_base, i64 %cand_cap\n\
  %r_cursor_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 0\n\
  %r_end_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 1\n\
  %r_alloc_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 4\n\
  store ptr %reuse_cursor, ptr %r_cursor_slot\n\
  store ptr %reuse_end, ptr %r_end_slot\n\
  store ptr %cand, ptr %cur_chunk_slot\n\
  %r_old_alloc = load i64, ptr %r_alloc_slot\n\
  %r_new_alloc = add i64 %r_old_alloc, %bytes\n\
  store i64 %r_new_alloc, ptr %r_alloc_slot\n\
  ret ptr %reuse_out\n\
alloc_new:\n\
  %tail = phi ptr [ null, %scan_init ], [ %prev, %scan_loop ]\n\
  %needed = add i64 %bytes, %align_mask\n\
  %next_cap_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 6\n\
  %prev_cap = load i64, ptr %next_cap_slot\n\
  %has_prev_cap = icmp sgt i64 %prev_cap, 0\n\
  %can_double = icmp ule i64 %prev_cap, 4611686018427387895\n\
  %doubled_raw = shl i64 %prev_cap, 1\n\
  %doubled = select i1 %can_double, i64 %doubled_raw, i64 9223372036854775791\n\
  %base_cap = select i1 %has_prev_cap, i64 %doubled, i64 4096\n\
  %use_needed = icmp ugt i64 %needed, %base_cap\n\
  %cap = select i1 %use_needed, i64 %needed, i64 %base_cap\n\
  %total_size = add i64 %cap, 16\n\
  %chunk = call ptr @tz.alloc(i64 %total_size)\n\
  %chunk_next_slot = getelementptr inbounds { ptr, i64 }, ptr %chunk, i32 0, i32 0\n\
  %chunk_cap_slot = getelementptr inbounds { ptr, i64 }, ptr %chunk, i32 0, i32 1\n\
  store ptr null, ptr %chunk_next_slot\n\
  store i64 %cap, ptr %chunk_cap_slot\n\
  %has_tail = icmp ne ptr %tail, null\n\
  br i1 %has_tail, label %link_tail, label %link_first\n\
link_tail:\n\
  %tail_next_slot = getelementptr inbounds { ptr, i64 }, ptr %tail, i32 0, i32 0\n\
  store ptr %chunk, ptr %tail_next_slot\n\
  br label %finish_new\n\
link_first:\n\
  %first_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 3\n\
  store ptr %chunk, ptr %first_slot\n\
  br label %finish_new\n\
finish_new:\n\
  %new_base = getelementptr inbounds i8, ptr %chunk, i64 16\n\
  %new_base_i = ptrtoint ptr %new_base to i64\n\
  %new_neg = sub i64 0, %new_base_i\n\
  %new_pad = and i64 %new_neg, %align_mask\n\
  %new_out = getelementptr inbounds i8, ptr %new_base, i64 %new_pad\n\
  %new_cursor = getelementptr inbounds i8, ptr %new_out, i64 %bytes\n\
  %new_end = getelementptr inbounds i8, ptr %new_base, i64 %cap\n\
  %n_cursor_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 0\n\
  %n_end_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 1\n\
  %n_alloc_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 4\n\
  %n_tcap_slot = getelementptr inbounds { ptr, ptr, ptr, ptr, i64, i64, i64 }, ptr %state, i32 0, i32 5\n\
  store ptr %new_cursor, ptr %n_cursor_slot\n\
  store ptr %new_end, ptr %n_end_slot\n\
  store ptr %chunk, ptr %cur_chunk_slot\n\
  %n_old_alloc = load i64, ptr %n_alloc_slot\n\
  %n_new_alloc = add i64 %n_old_alloc, %bytes\n\
  store i64 %n_new_alloc, ptr %n_alloc_slot\n\
  %n_old_tcap = load i64, ptr %n_tcap_slot\n\
  %n_new_tcap = add i64 %n_old_tcap, %cap\n\
  store i64 %n_new_tcap, ptr %n_tcap_slot\n\
  store i64 %cap, ptr %next_cap_slot\n\
  ret ptr %new_out\n\
}\n\n";
