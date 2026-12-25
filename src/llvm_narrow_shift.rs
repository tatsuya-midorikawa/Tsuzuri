//! GD84 (D-77): lowers lane-varying 8- and 16-bit logical right shifts (`lshr`) and funnel shifts
//! (`@llvm.fshl` / `@llvm.fshr`) on WebAssembly `simd128` to table-multiply sequences (or scalar
//! lane-by-lane sequences for 2-lane post-optimization vectors) so upper register bits never leak
//! into narrow lanes during LLVM WebAssembly instruction selection.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::FunctionEmitter;
use crate::simd::SimdType;

const DECL_SWIZZLE: &str = "declare <16 x i8> @llvm.wasm.swizzle(<16 x i8>, <16 x i8>)";
const DECL_NARROW_8: &str =
    "declare <16 x i8> @llvm.wasm.narrow.unsigned.v16i8.v8i16(<8 x i16>, <8 x i16>)";
const DECL_NARROW_16: &str =
    "declare <8 x i16> @llvm.wasm.narrow.unsigned.v8i16.v4i32(<4 x i32>, <4 x i32>)";
const POW2_TABLE_8: &str = "<i8 -128, i8 64, i8 32, i8 16, i8 8, i8 4, i8 2, i8 1, i8 0, i8 0, i8 0, i8 0, i8 0, i8 0, i8 0, i8 0>";

/// Path 1 lowering used by `simd_binary` for `wasm_simd128` 8-/16-bit vector `lshr` with a
/// lane-varying vector shift count (already masked to `bits - 1`).
pub(super) fn emit_lshr(
    emitter: &mut FunctionEmitter<'_, '_>,
    vector: SimdType,
    left: &str,
    right: &str,
) -> String {
    let lanes = vector.lanes();
    let bits = vector.bits;
    debug_assert!(matches!(bits, 8 | 16));
    let mut decls = BTreeSet::new();
    let mut lines = Vec::new();
    let mut fresh = || emitter.fresh();
    let result = emit_op_value(
        ShiftOp::Lshr,
        bits.into(),
        lanes.into(),
        left,
        None,
        right,
        false,
        &mut fresh,
        &mut decls,
        &mut lines,
    );
    for decl in decls {
        emitter.intrinsics.insert(decl.to_owned());
    }
    for line in lines {
        emitter.instruction(line.trim_start());
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShiftOp {
    Lshr,
    Fshl,
    Fshr,
}

/// Scans post-optimization WebAssembly `simd128` LLVM IR and rewrites lane-varying 8-/16-bit
/// `lshr`, `@llvm.fshl`, and `@llvm.fshr` instructions. Returns `None` when no instruction needs
/// rewriting so the caller can reuse the object produced by the first compile without recompiling.
pub(crate) fn rewrite_ir(ir: &str) -> Option<String> {
    if !ir.contains("lshr ") && !ir.contains("@llvm.fshl.") && !ir.contains("@llvm.fshr.") {
        return None;
    }
    let mut changed = false;
    let mut decls: BTreeSet<&'static str> = BTreeSet::new();
    let mut counter = 0usize;
    let mut out = String::with_capacity(ir.len() + 256);

    // Track `insertelement poison, %s, 0` and uniform `shufflevector ..., zeroinitializer` per
    // function and basic block so uniform `lshr` stays untouched when already in the same block,
    // and rotations (or cross-block uniform `lshr`) re-splat right before the instruction.
    let mut insert0_bb: BTreeSet<String> = BTreeSet::new();
    let mut insert0_fn: BTreeSet<String> = BTreeSet::new();
    let mut uniform_bb: BTreeSet<String> = BTreeSet::new();
    let mut uniform_fn: BTreeSet<String> = BTreeSet::new();

    for raw_line in ir.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start();
        if trimmed.starts_with("define ") {
            insert0_bb.clear();
            insert0_fn.clear();
            uniform_bb.clear();
            uniform_fn.clear();
            out.push_str(raw_line);
            continue;
        }
        if is_label_line(trimmed) {
            insert0_bb.clear();
            uniform_bb.clear();
            out.push_str(raw_line);
            continue;
        }
        if trimmed.starts_with("uselistorder") {
            // Dropped only if we actually emit a rewrite; buffer? Simpler: strip in a final pass
            // when `changed` is true so unmodified IR is returned as `None`.
            out.push_str(raw_line);
            continue;
        }

        if let Some((lhs, rhs)) = split_assignment(trimmed) {
            if is_insert_lane0(rhs) {
                insert0_bb.insert(lhs.to_owned());
                insert0_fn.insert(lhs.to_owned());
            } else if let Some(src) = uniform_shuffle_src(rhs) {
                if insert0_bb.contains(src) {
                    uniform_bb.insert(lhs.to_owned());
                }
                if insert0_fn.contains(src) {
                    uniform_fn.insert(lhs.to_owned());
                }
            }
        }

        if let Some(parsed) = parse_shift_line(trimmed)
            && matches!(parsed.bits, 8 | 16)
            && parsed.lanes >= 2
        {
            if is_constant_splat(parsed.count) {
                out.push_str(raw_line);
                continue;
            }
            if parsed.op == ShiftOp::Lshr && uniform_bb.contains(parsed.count) {
                out.push_str(raw_line);
                continue;
            }
            changed = true;
            if uniform_fn.contains(parsed.count) {
                // Re-splat uniform count immediately before the shift/rotate so the backend emits
                // the fast scalar-count sequence.
                let vec_ty = format!("<{} x i{}>", parsed.lanes, parsed.bits);
                let elem_ty = format!("i{}", parsed.bits);
                let s = next_name(&mut counter);
                let ins = next_name(&mut counter);
                let splat = next_name(&mut counter);
                let _ = writeln!(
                    out,
                    "  {s} = extractelement {vec_ty} {}, i32 0",
                    parsed.count
                );
                let _ = writeln!(
                    out,
                    "  {ins} = insertelement {vec_ty} poison, {elem_ty} {s}, i32 0"
                );
                let _ = writeln!(
                    out,
                    "  {splat} = shufflevector {vec_ty} {ins}, {vec_ty} poison, <{} x i32> zeroinitializer",
                    parsed.lanes
                );
                match parsed.op {
                    ShiftOp::Lshr => {
                        let _ = writeln!(
                            out,
                            "  {} = lshr {vec_ty} {}, {splat}{}",
                            parsed.result, parsed.lhs, parsed.meta
                        );
                    }
                    ShiftOp::Fshl | ShiftOp::Fshr => {
                        let name = if parsed.op == ShiftOp::Fshl {
                            "fshl"
                        } else {
                            "fshr"
                        };
                        let _ = writeln!(
                            out,
                            "  {} = call {vec_ty} @llvm.{name}.v{}i{}({vec_ty} {}, {vec_ty} {}, {vec_ty} {splat}){}",
                            parsed.result,
                            parsed.lanes,
                            parsed.bits,
                            parsed.lhs,
                            parsed.rhs.unwrap(),
                            parsed.meta
                        );
                    }
                }
                continue;
            }

            let mut lines = Vec::new();
            let mut fresh = || next_name(&mut counter);
            let value = emit_op_value(
                parsed.op,
                parsed.bits,
                parsed.lanes,
                parsed.lhs,
                parsed.rhs,
                parsed.count,
                true,
                &mut fresh,
                &mut decls,
                &mut lines,
            );
            for line in lines {
                out.push_str(&line);
                out.push('\n');
            }
            // Alias `%result` to the computed value using `bitcast` (always legal and zero-cost
            // in LLVM IR with `-disable-llvm-passes`) while preserving trailing metadata.
            let vec_ty = format!("<{} x i{}>", parsed.lanes, parsed.bits);
            let _ = writeln!(
                out,
                "  {} = bitcast {vec_ty} {value} to {vec_ty}{}",
                parsed.result, parsed.meta
            );
            continue;
        }

        out.push_str(raw_line);
    }

    if !changed {
        return None;
    }

    let mut final_out = String::with_capacity(out.len() + 256);
    for raw_line in out.split_inclusive('\n') {
        if raw_line.trim_start().starts_with("uselistorder") {
            continue;
        }
        final_out.push_str(raw_line);
    }
    if !final_out.ends_with('\n') {
        final_out.push('\n');
    }
    for decl in decls {
        if !final_out.contains(decl) {
            final_out.push_str(decl);
            final_out.push('\n');
        }
    }
    Some(final_out)
}

fn next_name(counter: &mut usize) -> String {
    *counter += 1;
    format!("%__tzns_{}", *counter)
}

fn is_label_line(trimmed: &str) -> bool {
    let Some((label, rest)) = trimmed.split_once(':') else {
        return false;
    };
    !label.is_empty()
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$' | b'-'))
        && (rest.is_empty() || rest.trim_start().starts_with(';'))
}

fn split_assignment(trimmed: &str) -> Option<(&str, &str)> {
    let (lhs, rhs) = trimmed.split_once(" = ")?;
    lhs.starts_with('%').then_some((lhs.trim(), rhs.trim()))
}

fn is_insert_lane0(rhs: &str) -> bool {
    let Some(rest) = rhs.strip_prefix("insertelement ") else {
        return false;
    };
    let args = split_top_level(rest);
    if args.len() != 3 {
        return false;
    }
    let base_is_undef = args[0].ends_with(" poison") || args[0].ends_with(" undef");
    let idx_is_zero = args[2].ends_with(" 0");
    base_is_undef && idx_is_zero
}

fn uniform_shuffle_src(rhs: &str) -> Option<&str> {
    let rest = rhs.strip_prefix("shufflevector ")?;
    let args = split_top_level(rest);
    if args.len() != 3 {
        return None;
    }
    if !args[2].ends_with(" zeroinitializer") {
        return None;
    }
    let (_, src) = args[0].rsplit_once(' ')?;
    src.starts_with('%').then_some(src)
}

struct ParsedShift<'a> {
    result: &'a str,
    op: ShiftOp,
    bits: u32,
    lanes: usize,
    lhs: &'a str,
    rhs: Option<&'a str>,
    count: &'a str,
    meta: &'a str,
}

fn parse_shift_line(trimmed: &str) -> Option<ParsedShift<'_>> {
    let (result, rhs) = split_assignment(trimmed)?;
    let (body, meta) = match rhs.find(", !") {
        Some(idx) => (&rhs[..idx], &rhs[idx..]),
        None => (rhs, ""),
    };
    if let Some(after) = body.strip_prefix("lshr ") {
        let after = after.strip_prefix("exact ").unwrap_or(after);
        let (lanes, bits, rest) = parse_vec_type_prefix(after)?;
        let args = split_top_level(rest);
        if args.len() != 2 {
            return None;
        }
        return Some(ParsedShift {
            result,
            op: ShiftOp::Lshr,
            bits,
            lanes,
            lhs: args[0].trim(),
            rhs: None,
            count: args[1].trim(),
            meta,
        });
    }
    let after_call = body
        .strip_prefix("tail call ")
        .or_else(|| body.strip_prefix("musttail call "))
        .or_else(|| body.strip_prefix("notail call "))
        .or_else(|| body.strip_prefix("call "))?;
    let after_call = after_call
        .strip_prefix("noundef ")
        .or_else(|| after_call.strip_prefix("nonnull "))
        .unwrap_or(after_call);
    let (lanes, bits, rest) = parse_vec_type_prefix(after_call)?;
    let (op, args_str) = if let Some(r) = rest.strip_prefix("@llvm.fshl.v") {
        (ShiftOp::Fshl, r)
    } else {
        let r = rest.strip_prefix("@llvm.fshr.v")?;
        (ShiftOp::Fshr, r)
    };
    let expected_suffix = format!("{lanes}i{bits}(");
    let inner = args_str.strip_prefix(&expected_suffix)?.rsplit_once(')')?.0;
    let args = split_top_level(inner);
    if args.len() != 3 {
        return None;
    }
    Some(ParsedShift {
        result,
        op,
        bits,
        lanes,
        lhs: strip_ty(args[0])?,
        rhs: Some(strip_ty(args[1])?),
        count: strip_ty(args[2])?,
        meta,
    })
}

fn strip_ty(arg: &str) -> Option<&str> {
    let arg = arg.trim();
    let (_, val) = arg.split_once("> ")?;
    let val = val.trim();
    let val = val.strip_prefix("noundef ").unwrap_or(val);
    Some(val.trim())
}

fn parse_vec_type_prefix(s: &str) -> Option<(usize, u32, &str)> {
    let s = s.strip_prefix('<')?;
    let (inside, rest) = s.split_once("> ")?;
    let (n_str, b_str) = inside.split_once(" x i")?;
    let lanes = n_str.trim().parse::<usize>().ok()?;
    let bits = b_str.trim().parse::<u32>().ok()?;
    Some((lanes, bits, rest.trim_start()))
}

fn split_top_level(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            ',' if angle == 0 && paren == 0 => {
                parts.push(s[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn is_constant_splat(operand: &str) -> bool {
    let op = operand.trim();
    if op == "zeroinitializer" || op == "poison" || op == "undef" {
        return true;
    }
    if let Some(inner) = op.strip_prefix("splat (").and_then(|r| r.strip_suffix(')')) {
        return inner
            .rsplit_once(' ')
            .is_some_and(|(_, v)| v.parse::<i128>().is_ok());
    }
    if let Some(inner) = op.strip_prefix('<').and_then(|r| r.strip_suffix('>')) {
        let items = split_top_level(inner);
        if items.is_empty() {
            return false;
        }
        let mut first: Option<&str> = None;
        for item in items {
            let Some((_, val)) = item.rsplit_once(' ') else {
                return false;
            };
            if val.parse::<i128>().is_err() {
                return false;
            }
            match first {
                None => first = Some(val),
                Some(prev) if prev != val => return false,
                _ => {}
            }
        }
        return true;
    }
    false
}

fn splat_const(ty_elem: &str, lanes: usize, value: impl std::fmt::Display) -> String {
    let parts: Vec<String> = (0..lanes).map(|_| format!("{ty_elem} {value}")).collect();
    format!("<{}>", parts.join(", "))
}

fn iota_mask(start: usize, count: usize) -> String {
    let parts: Vec<String> = (start..start + count).map(|i| format!("i32 {i}")).collect();
    format!("<{}>", parts.join(", "))
}

#[expect(clippy::too_many_arguments)]
fn emit_op_value(
    op: ShiftOp,
    bits: u32,
    lanes: usize,
    lhs: &str,
    rhs: Option<&str>,
    count: &str,
    allow_lane_by_lane: bool,
    fresh: &mut impl FnMut() -> String,
    decls: &mut BTreeSet<&'static str>,
    out: &mut Vec<String>,
) -> String {
    if allow_lane_by_lane && lanes == 2 {
        return emit_two_lane_scalar(op, bits, lhs, rhs, count, fresh, out);
    }
    let full_lanes = 128 / bits as usize; // 16 for i8, 8 for i16
    if lanes <= full_lanes {
        let a_pad = pad_to(lhs, bits, lanes, full_lanes, fresh, out);
        let b_pad = rhs.map(|b| pad_to(b, bits, lanes, full_lanes, fresh, out));
        let c_pad = pad_to(count, bits, lanes, full_lanes, fresh, out);
        let only_low_half = lanes <= full_lanes / 2;
        let res_pad = emit_chunk_128(
            op,
            bits,
            &a_pad,
            b_pad.as_deref(),
            &c_pad,
            only_low_half,
            fresh,
            decls,
            out,
        );
        return extract_lanes(&res_pad, bits, full_lanes, lanes, 0, fresh, out);
    }
    // Split wider vectors into 128-bit chunks (handling any non-multiple tail via padding).
    let mut chunks = Vec::new();
    let mut offset = 0usize;
    while offset < lanes {
        let take = (lanes - offset).min(full_lanes);
        let a_chunk = extract_lanes(lhs, bits, lanes, full_lanes, offset, fresh, out);
        let b_chunk = rhs.map(|b| extract_lanes(b, bits, lanes, full_lanes, offset, fresh, out));
        let c_chunk = extract_lanes(count, bits, lanes, full_lanes, offset, fresh, out);
        let only_low_half = take <= full_lanes / 2;
        chunks.push(emit_chunk_128(
            op,
            bits,
            &a_chunk,
            b_chunk.as_deref(),
            &c_chunk,
            only_low_half,
            fresh,
            decls,
            out,
        ));
        offset += full_lanes;
    }
    let vec_full = format!("<{full_lanes} x i{bits}>");
    let mut combined = chunks[0].clone();
    let mut cur_lanes = full_lanes;
    for chunk in chunks.into_iter().skip(1) {
        let next_lanes = cur_lanes + full_lanes;
        let target_chunk = if cur_lanes == full_lanes {
            chunk
        } else {
            pad_to(&chunk, bits, full_lanes, cur_lanes, fresh, out)
        };
        let cur_ty = format!("<{cur_lanes} x i{bits}>");
        let mask: Vec<String> = (0..next_lanes).map(|i| format!("i32 {i}")).collect();
        let next = fresh();
        out.push(format!(
            "  {next} = shufflevector {cur_ty} {combined}, {cur_ty} {target_chunk}, <{next_lanes} x i32> <{}>",
            mask.join(", ")
        ));
        combined = next;
        cur_lanes = next_lanes;
    }
    if cur_lanes == lanes {
        combined
    } else {
        let _ = vec_full;
        extract_lanes(&combined, bits, cur_lanes, lanes, 0, fresh, out)
    }
}

fn pad_to(
    val: &str,
    bits: u32,
    from_lanes: usize,
    to_lanes: usize,
    fresh: &mut impl FnMut() -> String,
    out: &mut Vec<String>,
) -> String {
    if from_lanes == to_lanes {
        return val.to_owned();
    }
    let from_ty = format!("<{from_lanes} x i{bits}>");
    let mask: Vec<String> = (0..to_lanes)
        .map(|i| {
            if i < from_lanes {
                format!("i32 {i}")
            } else {
                "i32 poison".to_owned()
            }
        })
        .collect();
    let name = fresh();
    out.push(format!(
        "  {name} = shufflevector {from_ty} {val}, {from_ty} poison, <{to_lanes} x i32> <{}>",
        mask.join(", ")
    ));
    name
}

fn extract_lanes(
    val: &str,
    bits: u32,
    from_lanes: usize,
    to_lanes: usize,
    offset: usize,
    fresh: &mut impl FnMut() -> String,
    out: &mut Vec<String>,
) -> String {
    if offset == 0 && from_lanes == to_lanes {
        return val.to_owned();
    }
    let from_ty = format!("<{from_lanes} x i{bits}>");
    let mask: Vec<String> = (0..to_lanes)
        .map(|i| {
            let src = offset + i;
            if src < from_lanes {
                format!("i32 {src}")
            } else {
                "i32 poison".to_owned()
            }
        })
        .collect();
    let name = fresh();
    out.push(format!(
        "  {name} = shufflevector {from_ty} {val}, {from_ty} poison, <{to_lanes} x i32> <{}>",
        mask.join(", ")
    ));
    name
}

fn emit_two_lane_scalar(
    op: ShiftOp,
    bits: u32,
    lhs: &str,
    rhs: Option<&str>,
    count: &str,
    fresh: &mut impl FnMut() -> String,
    out: &mut Vec<String>,
) -> String {
    let vec_ty = format!("<2 x i{bits}>");
    let elem_ty = format!("i{bits}");
    let mask_val = bits - 1;
    let mut acc = "poison".to_owned();
    for lane in 0..2 {
        let c = fresh();
        let cm = fresh();
        let cz = fresh();
        out.push(format!(
            "  {c} = extractelement {vec_ty} {count}, i32 {lane}"
        ));
        out.push(format!("  {cm} = and {elem_ty} {c}, {mask_val}"));
        out.push(format!("  {cz} = zext {elem_ty} {cm} to i32"));
        let res_lane = match op {
            ShiftOp::Lshr => {
                let x = fresh();
                let xz = fresh();
                let s = fresh();
                let t = fresh();
                out.push(format!("  {x} = extractelement {vec_ty} {lhs}, i32 {lane}"));
                out.push(format!("  {xz} = zext {elem_ty} {x} to i32"));
                out.push(format!("  {s} = lshr i32 {xz}, {cz}"));
                out.push(format!("  {t} = trunc i32 {s} to {elem_ty}"));
                t
            }
            ShiftOp::Fshl => {
                let a = fresh();
                let b = fresh();
                let az = fresh();
                let bz = fresh();
                let hi = fresh();
                let rev = fresh();
                let lo = fresh();
                let joined = fresh();
                let t = fresh();
                out.push(format!("  {a} = extractelement {vec_ty} {lhs}, i32 {lane}"));
                out.push(format!(
                    "  {b} = extractelement {vec_ty} {}, i32 {lane}",
                    rhs.unwrap()
                ));
                out.push(format!("  {az} = zext {elem_ty} {a} to i32"));
                out.push(format!("  {bz} = zext {elem_ty} {b} to i32"));
                out.push(format!("  {hi} = shl i32 {az}, {cz}"));
                out.push(format!("  {rev} = sub i32 {bits}, {cz}"));
                out.push(format!("  {lo} = lshr i32 {bz}, {rev}"));
                out.push(format!("  {joined} = or i32 {hi}, {lo}"));
                out.push(format!("  {t} = trunc i32 {joined} to {elem_ty}"));
                t
            }
            ShiftOp::Fshr => {
                let a = fresh();
                let b = fresh();
                let az = fresh();
                let bz = fresh();
                let rev = fresh();
                let hi = fresh();
                let lo = fresh();
                let joined = fresh();
                let t = fresh();
                out.push(format!("  {a} = extractelement {vec_ty} {lhs}, i32 {lane}"));
                out.push(format!(
                    "  {b} = extractelement {vec_ty} {}, i32 {lane}",
                    rhs.unwrap()
                ));
                out.push(format!("  {az} = zext {elem_ty} {a} to i32"));
                out.push(format!("  {bz} = zext {elem_ty} {b} to i32"));
                out.push(format!("  {rev} = sub i32 {bits}, {cz}"));
                out.push(format!("  {hi} = shl i32 {az}, {rev}"));
                out.push(format!("  {lo} = lshr i32 {bz}, {cz}"));
                out.push(format!("  {joined} = or i32 {hi}, {lo}"));
                out.push(format!("  {t} = trunc i32 {joined} to {elem_ty}"));
                t
            }
        };
        let next = fresh();
        out.push(format!(
            "  {next} = insertelement {vec_ty} {acc}, {elem_ty} {res_lane}, i32 {lane}"
        ));
        acc = next;
    }
    acc
}

#[expect(clippy::too_many_arguments)]
fn emit_chunk_128(
    op: ShiftOp,
    bits: u32,
    a: &str,
    b: Option<&str>,
    c: &str,
    only_low_half: bool,
    fresh: &mut impl FnMut() -> String,
    decls: &mut BTreeSet<&'static str>,
    out: &mut Vec<String>,
) -> String {
    decls.insert(DECL_SWIZZLE);
    if bits == 8 {
        decls.insert(DECL_NARROW_8);
        let cm = fresh();
        out.push(format!(
            "  {cm} = and <16 x i8> {c}, {}",
            splat_const("i8", 16, 7)
        ));
        let idx = if op == ShiftOp::Fshl {
            let x = fresh();
            out.push(format!(
                "  {x} = xor <16 x i8> {cm}, {}",
                splat_const("i8", 16, 7)
            ));
            x
        } else {
            cm
        };
        let p = fresh();
        out.push(format!(
            "  {p} = call <16 x i8> @llvm.wasm.swizzle(<16 x i8> {POW2_TABLE_8}, <16 x i8> {idx})"
        ));
        let halves = if only_low_half { 1 } else { 2 };
        let mut wide_results = Vec::new();
        for half in 0..halves {
            let start = half * 8;
            let pl = fresh();
            let pzl = fresh();
            out.push(format!(
                "  {pl} = shufflevector <16 x i8> {p}, <16 x i8> poison, <8 x i32> {}",
                iota_mask(start, 8)
            ));
            out.push(format!("  {pzl} = zext <8 x i8> {pl} to <8 x i16>"));
            let wide_lhs = match op {
                ShiftOp::Lshr => {
                    let xl = fresh();
                    let xzl = fresh();
                    out.push(format!(
                        "  {xl} = shufflevector <16 x i8> {a}, <16 x i8> poison, <8 x i32> {}",
                        iota_mask(start, 8)
                    ));
                    out.push(format!("  {xzl} = zext <8 x i8> {xl} to <8 x i16>"));
                    xzl
                }
                ShiftOp::Fshl | ShiftOp::Fshr => {
                    let inter: Vec<String> = (start..start + 8)
                        .flat_map(|i| [format!("i32 {i}"), format!("i32 {}", i + 16)])
                        .collect();
                    let bytes = fresh();
                    let pair = fresh();
                    out.push(format!(
                        "  {bytes} = shufflevector <16 x i8> {}, <16 x i8> {a}, <16 x i32> <{}>",
                        b.unwrap(),
                        inter.join(", ")
                    ));
                    out.push(format!("  {pair} = bitcast <16 x i8> {bytes} to <8 x i16>"));
                    if op == ShiftOp::Fshr {
                        let doubled = fresh();
                        out.push(format!(
                            "  {doubled} = shl <8 x i16> {pair}, {}",
                            splat_const("i16", 8, 1)
                        ));
                        doubled
                    } else {
                        pair
                    }
                }
            };
            let prod = fresh();
            let shr_amt = if op == ShiftOp::Lshr { 7 } else { 8 };
            let shifted = fresh();
            out.push(format!("  {prod} = mul <8 x i16> {wide_lhs}, {pzl}"));
            out.push(format!(
                "  {shifted} = lshr <8 x i16> {prod}, {}",
                splat_const("i16", 8, shr_amt)
            ));
            wide_results.push(shifted);
        }
        let hi = if only_low_half {
            "poison".to_owned()
        } else {
            wide_results[1].clone()
        };
        let r = fresh();
        out.push(format!(
            "  {r} = call <16 x i8> @llvm.wasm.narrow.unsigned.v16i8.v8i16(<8 x i16> {}, <8 x i16> {hi})",
            wide_results[0]
        ));
        return r;
    }

    // 16-bit lanes (`<8 x i16>`).
    decls.insert(DECL_NARROW_16);
    let cm = fresh();
    out.push(format!(
        "  {cm} = and <8 x i16> {c}, {}",
        splat_const("i16", 8, 15)
    ));
    let c_eff = if op == ShiftOp::Fshl {
        let x = fresh();
        out.push(format!(
            "  {x} = xor <8 x i16> {cm}, {}",
            splat_const("i16", 8, 15)
        ));
        x
    } else {
        cm
    };
    let ci = fresh();
    let idx16 = fresh();
    let idx8 = fresh();
    let p8 = fresh();
    let p = fresh();
    out.push(format!(
        "  {ci} = mul <8 x i16> {c_eff}, {}",
        splat_const("i16", 8, 257)
    ));
    out.push(format!(
        "  {idx16} = xor <8 x i16> {ci}, {}",
        splat_const("i16", 8, 8)
    ));
    out.push(format!("  {idx8} = bitcast <8 x i16> {idx16} to <16 x i8>"));
    out.push(format!(
        "  {p8} = call <16 x i8> @llvm.wasm.swizzle(<16 x i8> {POW2_TABLE_8}, <16 x i8> {idx8})"
    ));
    out.push(format!("  {p} = bitcast <16 x i8> {p8} to <8 x i16>"));

    let halves = if only_low_half { 1 } else { 2 };
    let mut wide_results = Vec::new();
    for half in 0..halves {
        let start = half * 4;
        let pl = fresh();
        let pzl = fresh();
        out.push(format!(
            "  {pl} = shufflevector <8 x i16> {p}, <8 x i16> poison, <4 x i32> {}",
            iota_mask(start, 4)
        ));
        out.push(format!("  {pzl} = zext <4 x i16> {pl} to <4 x i32>"));
        let wide_lhs = match op {
            ShiftOp::Lshr => {
                let xl = fresh();
                let xzl = fresh();
                out.push(format!(
                    "  {xl} = shufflevector <8 x i16> {a}, <8 x i16> poison, <4 x i32> {}",
                    iota_mask(start, 4)
                ));
                out.push(format!("  {xzl} = zext <4 x i16> {xl} to <4 x i32>"));
                xzl
            }
            ShiftOp::Fshl | ShiftOp::Fshr => {
                let inter: Vec<String> = (start..start + 4)
                    .flat_map(|i| [format!("i32 {i}"), format!("i32 {}", i + 8)])
                    .collect();
                let words = fresh();
                let pair = fresh();
                out.push(format!(
                    "  {words} = shufflevector <8 x i16> {}, <8 x i16> {a}, <8 x i32> <{}>",
                    b.unwrap(),
                    inter.join(", ")
                ));
                out.push(format!("  {pair} = bitcast <8 x i16> {words} to <4 x i32>"));
                if op == ShiftOp::Fshr {
                    let doubled = fresh();
                    out.push(format!(
                        "  {doubled} = shl <4 x i32> {pair}, {}",
                        splat_const("i32", 4, 1)
                    ));
                    doubled
                } else {
                    pair
                }
            }
        };
        let prod = fresh();
        let shr_amt = if op == ShiftOp::Lshr { 15 } else { 16 };
        let shifted = fresh();
        out.push(format!("  {prod} = mul <4 x i32> {wide_lhs}, {pzl}"));
        out.push(format!(
            "  {shifted} = lshr <4 x i32> {prod}, {}",
            splat_const("i32", 4, shr_amt)
        ));
        wide_results.push(shifted);
    }
    let hi = if only_low_half {
        "poison".to_owned()
    } else {
        wide_results[1].clone()
    };
    let r = fresh();
    out.push(format!(
        "  {r} = call <8 x i16> @llvm.wasm.narrow.unsigned.v8i16.v4i32(<4 x i32> {}, <4 x i32> {hi})",
        wide_results[0]
    ));
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_all_lane_counts_and_intrinsics() {
        for (lanes, bits) in [
            (2, 8),
            (4, 8),
            (8, 8),
            (16, 8),
            (32, 8),
            (2, 16),
            (4, 16),
            (8, 16),
            (16, 16),
        ] {
            let lshr_ir = format!(
                "define <{lanes} x i{bits}> @f(<{lanes} x i{bits}> %x, <{lanes} x i{bits}> %c) {{\n\
                 entry:\n  %r = lshr <{lanes} x i{bits}> %x, %c, !dbg !1\n  ret <{lanes} x i{bits}> %r\n}}\n"
            );
            let out = rewrite_ir(&lshr_ir).expect("must rewrite lshr");
            assert!(
                !out.contains("lshr <")
                    || lanes > 2
                    || out.contains("lshr <8 x i16>")
                    || out.contains("lshr <4 x i32>"),
                "{out}"
            );
            assert!(out.contains("!dbg !1"), "{out}");
            if lanes == 2 {
                assert!(out.contains("lshr i32 "), "{out}");
            } else {
                assert!(out.contains("@llvm.wasm.swizzle"), "{out}");
            }

            for op in ["fshl", "fshr"] {
                let rot_ir = format!(
                    "define <{lanes} x i{bits}> @g(<{lanes} x i{bits}> %a, <{lanes} x i{bits}> %b, <{lanes} x i{bits}> %c) {{\n\
                     entry:\n  %r = tail call <{lanes} x i{bits}> @llvm.{op}.v{lanes}i{bits}(<{lanes} x i{bits}> %a, <{lanes} x i{bits}> %b, <{lanes} x i{bits}> %c), !dbg !2\n  ret <{lanes} x i{bits}> %r\n}}\n"
                );
                let out = rewrite_ir(&rot_ir).expect("must rewrite rotate");
                assert!(!out.contains(&format!("@llvm.{op}.v")), "{out}");
                assert!(out.contains("!dbg !2"), "{out}");
            }
        }
    }

    #[test]
    fn preserves_constant_splat_and_same_block_uniform_lshr_and_drops_uselistorder() {
        let same = "define <16 x i8> @f(<16 x i8> %x, i8 %s) {\n\
                    entry:\n  %a = insertelement <16 x i8> poison, i8 %s, i32 0\n\
                    %c = shufflevector <16 x i8> %a, <16 x i8> poison, <16 x i32> zeroinitializer\n\
                    %r = lshr <16 x i8> %x, %c\n  %k = lshr <16 x i8> %r, splat (i8 3)\n  ret <16 x i8> %k\n}\n";
        assert!(rewrite_ir(same).is_none());

        let with_order = "define <16 x i8> @f(<16 x i8> %x, <16 x i8> %c) {\n\
                          entry:\n  %r = lshr <16 x i8> %x, %c\n  ret <16 x i8> %r\n}\n\
                          uselistorder ptr @f, { 0 }\n";
        let out = rewrite_ir(with_order).unwrap();
        assert!(!out.contains("uselistorder"), "{out}");
    }
}
