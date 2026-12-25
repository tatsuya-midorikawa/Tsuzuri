use super::*;
use crate::simd::{SimdKind, SimdType};

/// The LLVM types of the 256-bit numeric vectors (F08 Phase 2).
const WIDE_VECTORS: [&str; 6] = [
    "<32 x i8>",
    "<16 x i16>",
    "<8 x i32>",
    "<4 x i64>",
    "<8 x float>",
    "<4 x double>",
];

/// On x86-64, LLVM passes `<32 x i1>` (`mask8x32`) in `ymm` under AVX2/AVX-512 but as 32 scalar
/// bytes in portable and SSE4.2 versions (GB39). Kept separate from [`WIDE_VECTORS`] because
/// `with_vector_alignment` assumes 16-byte alignment, which `<32 x i1>` slots do not guarantee.
pub(super) const WIDE_BOUNDARY_VECTORS: [&str; 7] = [
    "<32 x i8>",
    "<16 x i16>",
    "<8 x i32>",
    "<4 x i64>",
    "<8 x float>",
    "<4 x double>",
    "<32 x i1>",
];

/// LLVM aligns a 256-bit vector to 32 bytes, but the heap, array elements, frames, and union
/// payloads guarantee 16. Every load and store of a type that holds such a vector states
/// `align 16` or less, so no access assumes more alignment than its storage has.
pub(super) fn has_wide_vectors(ir: &str) -> bool {
    ir.contains(" x ") && WIDE_VECTORS.iter().any(|vector| ir.contains(vector))
}

/// The text is searched for the six vector types, and only the lines of the hits are looked at (PB22): the string
/// runtime of every native program has such vectors, and its accesses state their alignment already, so a program's
/// text comes back without being copied. A named type that holds a wide vector is defined on the line of a hit; then
/// every access of the type is a candidate, and all lines are looked at.
pub(super) fn with_vector_alignment(ir: String) -> String {
    if !ir.contains(" x ") {
        return ir;
    }
    let mut hits: Vec<usize> = WIDE_VECTORS
        .iter()
        .flat_map(|vector| ir.match_indices(vector).map(|(at, _)| at))
        .collect();
    if hits.is_empty() {
        return ir;
    }
    hits.sort_unstable();
    let mut edits = Vec::new();
    // The end of the line of the hit before: a line with many hits (a long constant) is read once.
    let mut read = 0;
    for at in hits {
        if at < read {
            continue;
        }
        let start = ir[..at].rfind('\n').map_or(0, |line| line + 1);
        let end = ir[at..].find('\n').map_or(ir.len(), |line| at + line + 1);
        read = end;
        let line = &ir[start..end];
        if line.starts_with('%') && line.contains(" = type ") {
            return with_vector_alignment_by_lines(ir);
        }
        if let Some(aligned) = aligned_access(line, &BTreeSet::new()) {
            edits.push((start..end, aligned));
        }
    }
    if edits.is_empty() {
        return ir;
    }
    let mut output = String::with_capacity(ir.len() + 16 * edits.len());
    let mut copied = 0;
    for (range, aligned) in edits {
        output.push_str(&ir[copied..range.start]);
        output.push_str(&aligned);
        copied = range.end;
    }
    output.push_str(&ir[copied..]);
    output
}

/// [`with_vector_alignment`] over every line, for a text that names a type holding a wide vector.
fn with_vector_alignment_by_lines(ir: String) -> String {
    let wide = wide_types(&ir);
    let mut output = String::with_capacity(ir.len());
    for line in ir.split_inclusive('\n') {
        match aligned_access(line, &wide) {
            Some(aligned) => output.push_str(&aligned),
            None => output.push_str(line),
        }
    }
    output
}

/// The named types of `ir` that hold a wide vector directly or through other named types.
pub(super) fn wide_types(ir: &str) -> BTreeSet<&str> {
    wide_types_for(ir, &WIDE_VECTORS)
}

pub(super) fn wide_types_for<'a>(ir: &'a str, vectors: &[&str]) -> BTreeSet<&'a str> {
    let mut wide = BTreeSet::new();
    if !ir.contains(" x ") || !vectors.iter().any(|vector| ir.contains(vector)) {
        return wide;
    }
    let definitions: Vec<(&str, &str)> = ir
        .lines()
        .filter(|line| line.starts_with('%'))
        .filter_map(|line| line.split_once(" = type "))
        .collect();
    loop {
        let before = wide.len();
        for (name, body) in &definitions {
            if !wide.contains(name) && holds_wide_vector_for(body, &wide, vectors) {
                wide.insert(*name);
            }
        }
        if wide.len() == before {
            return wide;
        }
    }
}

/// Whether the IR text names a wide vector type or one of the `wide` named types.
pub(super) fn holds_wide_vector(ty: &str, wide: &BTreeSet<&str>) -> bool {
    holds_wide_vector_for(ty, wide, &WIDE_VECTORS)
}

pub(super) fn holds_wide_vector_for(ty: &str, wide: &BTreeSet<&str>, vectors: &[&str]) -> bool {
    vectors.iter().any(|vector| ty.contains(vector))
        || wide.iter().any(|name| {
            ty.match_indices(name).any(|(at, _)| {
                !ty[at + name.len()..]
                    .starts_with(|c: char| c.is_ascii_alphanumeric() || "._$-\"".contains(c))
            })
        })
}

/// The line with `align 16` when it loads or stores a type that holds a wide vector without
/// already stating an alignment of at most 16.
fn aligned_access(line: &str, wide: &BTreeSet<&str>) -> Option<String> {
    let trimmed = line.trim_start();
    let accessed = match trimmed.strip_prefix("store ") {
        Some(rest) => rest,
        None => trimmed.split_once(" = load ")?.1,
    };
    if !holds_wide_vector(leading_type(accessed)?, wide) {
        return None;
    }
    let (body, newline) = if let Some(body) = line.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = line.strip_suffix('\n') {
        (body, "\n")
    } else {
        (line, "")
    };
    let (code, metadata) = body.split_at(body.find(", !").unwrap_or(body.len()));
    let code = match code.rsplit_once(", align ") {
        Some((_, align)) if align.trim().parse::<u64>().is_ok_and(|align| align <= 16) => {
            return None;
        }
        Some((head, _)) => head,
        None => code,
    };
    Some(format!("{code}, align 16{metadata}{newline}"))
}

/// The type at the start of a load or store operand list.
fn leading_type(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut quoted = false;
    for (at, character) in text.char_indices() {
        match character {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '<' | '{' | '[' | '(' => depth += 1,
            '>' | '}' | ']' | ')' => depth = depth.checked_sub(1)?,
            ' ' | ',' if depth == 0 => return Some(&text[..at]),
            _ => {}
        }
    }
    None
}

impl FunctionEmitter<'_, '_> {
    fn vector_constant(&self, vector: SimdType, value: &str) -> String {
        let element = self.ty(&vector.element());
        format!(
            "<{}>",
            vec![format!("{element} {value}"); usize::from(vector.lanes())].join(", ")
        )
    }

    fn f16_vec_splat_i16(&self, lanes: u16, value: i16) -> String {
        format!(
            "<{}>",
            vec![format!("i16 {value}"); usize::from(lanes)].join(", ")
        )
    }

    fn f16_vec_splat_i32(&self, lanes: u16, value: u32) -> String {
        format!(
            "<{}>",
            vec![format!("i32 {}", value as i32); usize::from(lanes)].join(", ")
        )
    }

    /// Replaces any NaN lane of `<lanes x i16>` with canonical `0x7E00` carrying `sign_src`'s sign bit.
    fn f16_vec_canon_nan(&mut self, lanes: u16, bits: &str, sign_src: &str) -> String {
        let vty = format!("<{lanes} x i16>");
        let mask_abs = self.f16_vec_splat_i16(lanes, 0x7FFF);
        let inf = self.f16_vec_splat_i16(lanes, 0x7C00);
        let mask_sign = self.f16_vec_splat_i16(lanes, -32768);
        let qnan = self.f16_vec_splat_i16(lanes, 0x7E00);
        let mag = self.value(format!("and {vty} {bits}, {mask_abs}"));
        let is_nan = self.value(format!("icmp ugt {vty} {mag}, {inf}"));
        let sign = self.value(format!("and {vty} {sign_src}, {mask_sign}"));
        let canon = self.value(format!("or {vty} {sign}, {qnan}"));
        self.value(format!(
            "select <{lanes} x i1> {is_nan}, {vty} {canon}, {vty} {bits}"
        ))
    }

    /// Pure-SIMD IEEE 754 binary16 -> binary32 conversion for `F16Path::Soft` (no `half`, no libcalls).
    fn f16_vec_to_f32_soft(&mut self, lanes: u16, h: &str) -> String {
        let i16v = format!("<{lanes} x i16>");
        let i32v = format!("<{lanes} x i32>");
        let f32v = format!("<{lanes} x float>");
        let m1 = format!("<{lanes} x i1>");
        let u = self.value(format!("zext {i16v} {h} to {i32v}"));
        let c_8000 = self.f16_vec_splat_i32(lanes, 0x8000);
        let c_16 = self.f16_vec_splat_i32(lanes, 16);
        let c_10 = self.f16_vec_splat_i32(lanes, 10);
        let c_1f = self.f16_vec_splat_i32(lanes, 0x1F);
        let c_3ff = self.f16_vec_splat_i32(lanes, 0x03FF);
        let c_112 = self.f16_vec_splat_i32(lanes, 112);
        let c_23 = self.f16_vec_splat_i32(lanes, 23);
        let c_13 = self.f16_vec_splat_i32(lanes, 13);
        let c_7f80 = self.f16_vec_splat_i32(lanes, 0x7F80_0000);
        let c_0040 = self.f16_vec_splat_i32(lanes, 0x0040_0000);

        let sign_raw = self.value(format!("and {i32v} {u}, {c_8000}"));
        let sign = self.value(format!("shl {i32v} {sign_raw}, {c_16}"));
        let exp_shifted = self.value(format!("lshr {i32v} {u}, {c_10}"));
        let exp = self.value(format!("and {i32v} {exp_shifted}, {c_1f}"));
        let mant = self.value(format!("and {i32v} {u}, {c_3ff}"));

        let exp_bi = self.value(format!("add {i32v} {exp}, {c_112}"));
        let exp_f32 = self.value(format!("shl {i32v} {exp_bi}, {c_23}"));
        let mant_f32 = self.value(format!("shl {i32v} {mant}, {c_13}"));
        let norm0 = self.value(format!("or {i32v} {sign}, {exp_f32}"));
        let norm_bits = self.value(format!("or {i32v} {norm0}, {mant_f32}"));

        let mant_nz = self.value(format!("icmp ne {i32v} {mant}, zeroinitializer"));
        let qpayload = self.value(format!("or {i32v} {mant_f32}, {c_0040}"));
        let nan_extra = self.value(format!(
            "select {m1} {mant_nz}, {i32v} {qpayload}, {i32v} zeroinitializer"
        ));
        let inf0 = self.value(format!("or {i32v} {sign}, {c_7f80}"));
        let inf_nan_bits = self.value(format!("or {i32v} {inf0}, {nan_extra}"));

        let mant_fp = self.value(format!("uitofp {i32v} {mant} to {f32v}"));
        let scale_bits = self.f16_vec_splat_i32(lanes, 0x3380_0000);
        let scale_fp = self.value(format!("bitcast {i32v} {scale_bits} to {f32v}"));
        let sub_fp = self.value(format!("fmul {f32v} {mant_fp}, {scale_fp}"));
        let sub_u = self.value(format!("bitcast {f32v} {sub_fp} to {i32v}"));
        let sub_bits = self.value(format!("or {i32v} {sub_u}, {sign}"));

        let is_zero_exp = self.value(format!("icmp eq {i32v} {exp}, zeroinitializer"));
        let is_max_exp = self.value(format!("icmp eq {i32v} {exp}, {c_1f}"));
        let sel1 = self.value(format!(
            "select {m1} {is_max_exp}, {i32v} {inf_nan_bits}, {i32v} {norm_bits}"
        ));
        let out_bits = self.value(format!(
            "select {m1} {is_zero_exp}, {i32v} {sub_bits}, {i32v} {sel1}"
        ));
        self.value(format!("bitcast {i32v} {out_bits} to {f32v}"))
    }

    /// Pure-SIMD IEEE 754 round-to-nearest-even binary32 -> binary16 conversion for `F16Path::Soft`.
    fn f32_vec_to_f16_soft(&mut self, lanes: u16, f: &str) -> String {
        let i16v = format!("<{lanes} x i16>");
        let i32v = format!("<{lanes} x i32>");
        let f32v = format!("<{lanes} x float>");
        let m1 = format!("<{lanes} x i1>");
        let x = self.value(format!("bitcast {f32v} {f} to {i32v}"));
        let c_16 = self.f16_vec_splat_i32(lanes, 16);
        let c_8000 = self.f16_vec_splat_i32(lanes, 0x8000);
        let c_7fff_ffff = self.f16_vec_splat_i32(lanes, 0x7FFF_FFFF);
        let c_7f80_0000 = self.f16_vec_splat_i32(lanes, 0x7F80_0000);
        let c_477f_f000 = self.f16_vec_splat_i32(lanes, 0x477F_F000);
        let c_3300_0000 = self.f16_vec_splat_i32(lanes, 0x3300_0000);
        let c_3880_0000 = self.f16_vec_splat_i32(lanes, 0x3880_0000);
        let c_7e00 = self.f16_vec_splat_i32(lanes, 0x7E00);
        let c_7c00 = self.f16_vec_splat_i32(lanes, 0x7C00);
        let c_23 = self.f16_vec_splat_i32(lanes, 23);
        let c_13 = self.f16_vec_splat_i32(lanes, 13);
        let c_1 = self.f16_vec_splat_i32(lanes, 1);

        let sign_sh = self.value(format!("lshr {i32v} {x}, {c_16}"));
        let sign = self.value(format!("and {i32v} {sign_sh}, {c_8000}"));
        let abs_x = self.value(format!("and {i32v} {x}, {c_7fff_ffff}"));

        let c_bias = self.f16_vec_splat_i32(lanes, 0xC800_0FFF);
        let q13 = self.value(format!("lshr {i32v} {abs_x}, {c_13}"));
        let odd = self.value(format!("and {i32v} {q13}, {c_1}"));
        let r0 = self.value(format!("add {i32v} {abs_x}, {c_bias}"));
        let r1 = self.value(format!("add {i32v} {r0}, {odd}"));
        let norm_mag = self.value(format!("lshr {i32v} {r1}, {c_13}"));
        let norm_res = self.value(format!("or {i32v} {sign}, {norm_mag}"));

        let fexp = self.value(format!("lshr {i32v} {abs_x}, {c_23}"));
        let c_102 = self.f16_vec_splat_i32(lanes, 102);
        let c_112 = self.f16_vec_splat_i32(lanes, 112);
        let c_126 = self.f16_vec_splat_i32(lanes, 126);
        let lt_102 = self.value(format!("icmp ult {i32v} {fexp}, {c_102}"));
        let gt_112 = self.value(format!("icmp ugt {i32v} {fexp}, {c_112}"));
        let fexp_lo = self.value(format!(
            "select {m1} {lt_102}, {i32v} {c_102}, {i32v} {fexp}"
        ));
        let fexp_clamped = self.value(format!(
            "select {m1} {gt_112}, {i32v} {c_112}, {i32v} {fexp_lo}"
        ));
        let shift = self.value(format!("sub {i32v} {c_126}, {fexp_clamped}"));
        let c_7fffff = self.f16_vec_splat_i32(lanes, 0x007F_FFFF);
        let c_800000 = self.f16_vec_splat_i32(lanes, 0x0080_0000);
        let frac = self.value(format!("and {i32v} {abs_x}, {c_7fffff}"));
        let sig = self.value(format!("or {i32v} {frac}, {c_800000}"));
        let sub_q = self.value(format!("lshr {i32v} {sig}, {shift}"));
        let sh_bit = self.value(format!("shl {i32v} {c_1}, {shift}"));
        let rem_mask = self.value(format!("sub {i32v} {sh_bit}, {c_1}"));
        let rem = self.value(format!("and {i32v} {sig}, {rem_mask}"));
        let shift_m1 = self.value(format!("sub {i32v} {shift}, {c_1}"));
        let half = self.value(format!("shl {i32v} {c_1}, {shift_m1}"));
        let gt_half = self.value(format!("icmp ugt {i32v} {rem}, {half}"));
        let eq_half = self.value(format!("icmp eq {i32v} {rem}, {half}"));
        let q_odd_bits = self.value(format!("and {i32v} {sub_q}, {c_1}"));
        let q_odd = self.value(format!("icmp ne {i32v} {q_odd_bits}, zeroinitializer"));
        let tie_up = self.value(format!("and {m1} {eq_half}, {q_odd}"));
        let do_inc = self.value(format!("or {m1} {gt_half}, {tie_up}"));
        let inc = self.value(format!(
            "select {m1} {do_inc}, {i32v} {c_1}, {i32v} zeroinitializer"
        ));
        let sub_mag = self.value(format!("add {i32v} {sub_q}, {inc}"));
        let sub_res = self.value(format!("or {i32v} {sign}, {sub_mag}"));

        let nan_res = self.value(format!("or {i32v} {sign}, {c_7e00}"));
        let inf_res = self.value(format!("or {i32v} {sign}, {c_7c00}"));

        let is_nan = self.value(format!("icmp ugt {i32v} {abs_x}, {c_7f80_0000}"));
        let is_ovf = self.value(format!("icmp uge {i32v} {abs_x}, {c_477f_f000}"));
        let is_zero = self.value(format!("icmp ule {i32v} {abs_x}, {c_3300_0000}"));
        let is_sub = self.value(format!("icmp ult {i32v} {abs_x}, {c_3880_0000}"));

        let s1 = self.value(format!(
            "select {m1} {is_sub}, {i32v} {sub_res}, {i32v} {norm_res}"
        ));
        let s2 = self.value(format!("select {m1} {is_zero}, {i32v} {sign}, {i32v} {s1}"));
        let s3 = self.value(format!(
            "select {m1} {is_ovf}, {i32v} {inf_res}, {i32v} {s2}"
        ));
        let s4 = self.value(format!(
            "select {m1} {is_nan}, {i32v} {nan_res}, {i32v} {s3}"
        ));
        self.value(format!("trunc {i32v} {s4} to {i16v}"))
    }

    /// Scalar `f16 + f16` for sequential `Simd.sum_lanes` across all `F16Path` variants.
    fn f16_scalar_add(&mut self, left: &str, right: &str) -> String {
        if self.globals.f16.arithmetic() {
            return self.half_binary(BinaryOp::Add, left, right);
        }
        if self.globals.f16 == F16Path::Conversions {
            let ha = self.value(format!("bitcast i16 {left} to half"));
            let hb = self.value(format!("bitcast i16 {right} to half"));
            let fa = self.value(format!("fpext half {ha} to float"));
            let fb = self.value(format!("fpext half {hb} to float"));
            let fc = self.value(format!("fadd float {fa}, {fb}"));
            let hc = self.value(format!("fptrunc float {fc} to half"));
            let bits = self.value(format!("bitcast half {hc} to i16"));
            let mag = self.value(format!("and i16 {bits}, 32767"));
            let nan = self.value(format!("icmp ugt i16 {mag}, 31744"));
            let sign = self.value(format!("and i16 {left}, -32768"));
            let canon = self.value(format!("or i16 {sign}, 32256"));
            return self.value(format!("select i1 {nan}, i16 {canon}, i16 {bits}"));
        }
        let ty = Type::Binary(16);
        let a = self.spill(&ty, left);
        let b = self.spill(&ty, right);
        let out = self.slot(&ty);
        self.instruction(format!(
            "call void @tsuzuri_soft_op(ptr {out}, ptr {a}, ptr {b}, i32 0, i32 0)"
        ));
        self.value(format!("load i16, ptr {out}"))
    }

    pub(super) fn simd_unary(
        &mut self,
        operator: UnaryOp,
        vector: SimdType,
        value: &str,
    ) -> String {
        let ty = self.ty(&Type::Simd(vector));
        if operator == UnaryOp::Negate {
            if vector.kind == SimdKind::Float && vector.bits == 16 {
                let sign = self.f16_vec_splat_i16(vector.lanes(), -32768);
                return self.value(format!("xor {ty} {value}, {sign}"));
            }
            self.value(if vector.kind == SimdKind::Float {
                format!("fneg {ty} {value}")
            } else {
                format!("sub {ty} zeroinitializer, {value}")
            })
        } else {
            let ones = self.vector_constant(
                vector,
                if vector.kind == SimdKind::Mask {
                    "true"
                } else {
                    "-1"
                },
            );
            self.value(format!("xor {ty} {value}, {ones}"))
        }
    }

    pub(super) fn simd_binary(
        &mut self,
        operator: BinaryOp,
        vector: SimdType,
        left: &str,
        right: &str,
        right_ty: &Type,
    ) -> String {
        use BinaryOp::*;
        let ty = self.ty(&Type::Simd(vector));
        if vector.kind == SimdKind::Float && vector.bits == 16 {
            let lanes = vector.lanes();
            let (opcode, product) = match operator {
                Add => ("fadd", false),
                Subtract => ("fsub", false),
                Multiply => ("fmul", true),
                Divide => ("fdiv", true),
                _ => unreachable!("f16 SIMD arithmetic validated"),
            };
            let bits = match self.globals.f16 {
                F16Path::Hardware => {
                    let hty = format!("<{lanes} x half>");
                    let ha = self.value(format!("bitcast {ty} {left} to {hty}"));
                    let hb = self.value(format!("bitcast {ty} {right} to {hty}"));
                    let hc = self.value(format!("{opcode} {hty} {ha}, {hb}"));
                    self.value(format!("bitcast {hty} {hc} to {ty}"))
                }
                F16Path::Conversions => {
                    let hty = format!("<{lanes} x half>");
                    let fty = format!("<{lanes} x float>");
                    let ha = self.value(format!("bitcast {ty} {left} to {hty}"));
                    let hb = self.value(format!("bitcast {ty} {right} to {hty}"));
                    let fa = self.value(format!("fpext {hty} {ha} to {fty}"));
                    let fb = self.value(format!("fpext {hty} {hb} to {fty}"));
                    let fc = self.value(format!("{opcode} {fty} {fa}, {fb}"));
                    let hc = self.value(format!("fptrunc {fty} {fc} to {hty}"));
                    self.value(format!("bitcast {hty} {hc} to {ty}"))
                }
                F16Path::Soft => {
                    let fty = format!("<{lanes} x float>");
                    let fa = self.f16_vec_to_f32_soft(lanes, left);
                    let fb = self.f16_vec_to_f32_soft(lanes, right);
                    let fc = self.value(format!("{opcode} {fty} {fa}, {fb}"));
                    self.f32_vec_to_f16_soft(lanes, &fc)
                }
            };
            let sign_src = if product {
                self.value(format!("xor {ty} {left}, {right}"))
            } else {
                left.to_owned()
            };
            return self.f16_vec_canon_nan(lanes, &bits, &sign_src);
        }
        let float = vector.kind == SimdKind::Float;
        let opcode = match operator {
            Add => {
                if float {
                    "fadd"
                } else {
                    "add"
                }
            }
            Subtract => {
                if float {
                    "fsub"
                } else {
                    "sub"
                }
            }
            Multiply => {
                if float {
                    "fmul"
                } else {
                    "mul"
                }
            }
            Divide => "fdiv",
            BitAnd => "and",
            BitOr => "or",
            BitXor => "xor",
            ShiftLeft => "shl",
            ShiftRight if vector.kind == SimdKind::Signed => "ashr",
            ShiftRight | ShiftRightUnsigned => "lshr",
            _ => unreachable!("SIMD arithmetic validated"),
        };
        let right = if matches!(operator, ShiftLeft | ShiftRight | ShiftRightUnsigned) {
            let bits = if vector.kind == SimdKind::Mask {
                1
            } else {
                vector.bits
            };
            if let Type::Integer(rhs_bits, _) = *right_ty {
                let elem_ty = self.ty(&vector.element());
                let mut scalar = right.to_owned();
                if rhs_bits > bits {
                    scalar = self.value(format!("trunc i{rhs_bits} {scalar} to {elem_ty}"));
                } else if rhs_bits < bits {
                    scalar = self.value(format!("zext i{rhs_bits} {scalar} to {elem_ty}"));
                }
                let masked = self.value(format!("and {elem_ty} {scalar}, {}", bits - 1));
                let lanes = vector.lanes();
                let inserted = self.value(format!(
                    "insertelement {ty} poison, {elem_ty} {masked}, i32 0"
                ));
                self.value(format!(
                    "shufflevector {ty} {inserted}, {ty} poison, <{lanes} x i32> zeroinitializer"
                ))
            } else {
                let counts = self.vector_constant(vector, &(bits - 1).to_string());
                self.value(format!("and {ty} {right}, {counts}"))
            }
        } else {
            right.to_owned()
        };
        if self.globals.wasm_simd128
            && vector.kind != SimdKind::Mask
            && matches!(vector.bits, 8 | 16)
            && opcode == "lshr"
            && !matches!(*right_ty, Type::Integer(..))
        {
            return super::narrow_shift::emit_lshr(self, vector, left, &right);
        }
        self.value(format!("{opcode} {ty} {left}, {right}"))
    }

    /// F19: `Simd.load slice offset` or `Simd.store slice offset vector` where the range facts prove
    /// `0 <= offset` and `offset + lanes <= len(slice)`: the access of the builtin without its check.
    /// The slice is a place (`RangeFacts::view_target`), so its value needs no cleanup.
    pub(super) fn unchecked_simd_access(
        &mut self,
        builtin: Builtin,
        vector: SimdType,
        arguments: &[TypedExpr],
    ) -> String {
        let temporary_base = self.temporaries.len();
        let values: Vec<String> = arguments
            .iter()
            .map(|argument| self.expression(argument))
            .collect();
        let slice = self.ty(&arguments[0].ty);
        let ty = self.ty(&Type::Simd(vector));
        let scalar = self.ty(&vector.element());
        let data = self.value(format!("extractvalue {slice} {}, 0", values[0]));
        let pointer = self.value(format!(
            "getelementptr inbounds {scalar}, ptr {data}, i64 {}",
            values[1]
        ));
        let result = if builtin == Builtin::SimdLoad {
            self.value(format!("load {ty}, ptr {pointer}, align 1"))
        } else {
            self.instruction(format!("store {ty} {}, ptr {pointer}, align 1", values[2]));
            "0".to_owned()
        };
        self.temporaries.truncate(temporary_base);
        result
    }

    pub(super) fn simd_swizzle16(&mut self, table: &str, indices: &str) -> String {
        if self.globals.wasm_simd128 {
            self.intrinsics
                .insert("declare <16 x i8> @llvm.wasm.swizzle(<16 x i8>, <16 x i8>)".into());
            return self.value(format!(
                "call <16 x i8> @llvm.wasm.swizzle(<16 x i8> {table}, <16 x i8> {indices})"
            ));
        }
        if !self.globals.wasm && crate::target::current_platform().aarch64() {
            self.intrinsics.insert(
                "declare <16 x i8> @llvm.aarch64.neon.tbl1.v16i8(<16 x i8>, <16 x i8>)".into(),
            );
            return self.value(format!(
                "call <16 x i8> @llvm.aarch64.neon.tbl1.v16i8(<16 x i8> {table}, <16 x i8> {indices})"
            ));
        }
        let u8x16 = SimdType {
            bits: 8,
            kind: SimdKind::Unsigned,
            width: 128,
        };
        if !self.globals.wasm && crate::target::native_x86_simd() >= 1 {
            let bias = self.vector_constant(u8x16, "112");
            self.intrinsics
                .insert("declare <16 x i8> @llvm.uadd.sat.v16i8(<16 x i8>, <16 x i8>)".into());
            self.intrinsics.insert(
                "declare <16 x i8> @llvm.x86.ssse3.pshuf.b.128(<16 x i8>, <16 x i8>)".into(),
            );
            let shifted = self.value(format!(
                "call <16 x i8> @llvm.uadd.sat.v16i8(<16 x i8> {indices}, <16 x i8> {bias})"
            ));
            return self.value(format!(
                "call <16 x i8> @llvm.x86.ssse3.pshuf.b.128(<16 x i8> {table}, <16 x i8> {shifted})"
            ));
        }
        let mask15 = self.vector_constant(u8x16, "15");
        let limit16 = self.vector_constant(u8x16, "16");
        let clamped = self.value(format!("and <16 x i8> {indices}, {mask15}"));
        let in_range = self.value(format!("icmp ult <16 x i8> {indices}, {limit16}"));
        let mut gathered = "poison".to_owned();
        for lane in 0..16 {
            let idx8 = self.value(format!("extractelement <16 x i8> {clamped}, i32 {lane}"));
            let idx64 = self.value(format!("zext i8 {idx8} to i64"));
            let picked = self.value(format!("extractelement <16 x i8> {table}, i64 {idx64}"));
            gathered = self.value(format!(
                "insertelement <16 x i8> {gathered}, i8 {picked}, i32 {lane}"
            ));
        }
        self.value(format!(
            "select <16 x i1> {in_range}, <16 x i8> {gathered}, <16 x i8> zeroinitializer"
        ))
    }

    pub(super) fn simd_swizzle32_lanes16(&mut self, table: &str, indices: &str) -> String {
        if !self.globals.wasm && crate::target::native_x86_simd() >= 2 {
            let u8x32 = SimdType {
                bits: 8,
                kind: SimdKind::Unsigned,
                width: 256,
            };
            let bias = self.vector_constant(u8x32, "112");
            self.intrinsics
                .insert("declare <32 x i8> @llvm.uadd.sat.v32i8(<32 x i8>, <32 x i8>)".into());
            self.intrinsics
                .insert("declare <32 x i8> @llvm.x86.avx2.pshuf.b(<32 x i8>, <32 x i8>)".into());
            let shifted = self.value(format!(
                "call <32 x i8> @llvm.uadd.sat.v32i8(<32 x i8> {indices}, <32 x i8> {bias})"
            ));
            return self.value(format!(
                "call <32 x i8> @llvm.x86.avx2.pshuf.b(<32 x i8> {table}, <32 x i8> {shifted})"
            ));
        }
        let halves = [0, 16].map(|first| {
            let mask = (first..first + 16)
                .map(|lane| format!("i32 {lane}"))
                .collect::<Vec<_>>()
                .join(", ");
            let t_half = self.value(format!(
                "shufflevector <32 x i8> {table}, <32 x i8> poison, <16 x i32> <{mask}>"
            ));
            let i_half = self.value(format!(
                "shufflevector <32 x i8> {indices}, <32 x i8> poison, <16 x i32> <{mask}>"
            ));
            self.simd_swizzle16(&t_half, &i_half)
        });
        let concat = (0..32)
            .map(|lane| format!("i32 {lane}"))
            .collect::<Vec<_>>()
            .join(", ");
        self.value(format!(
            "shufflevector <16 x i8> {}, <16 x i8> {}, <32 x i32> <{concat}>",
            halves[0], halves[1]
        ))
    }

    pub(super) fn simd_builtin(&mut self, instance: &BuiltinInstance) -> String {
        use Builtin::*;
        if instance.builtin == SimdSwizzle {
            return self.simd_swizzle16("%arg0", "%arg1");
        }
        if instance.builtin == SimdSwizzleLanes16 {
            return self.simd_swizzle32_lanes16("%arg0", "%arg1");
        }
        let Type::Simd(vector) = instance.types[0] else {
            unreachable!("SIMD marker and family validated");
        };
        let ty = self.ty(&Type::Simd(vector));
        let element = vector.element();
        let scalar = self.ty(&element);
        let lanes = vector.lanes();
        match instance.builtin {
            SimdSplat => self.simd_splat(vector, "%arg0"),
            SimdOfLanes2 | SimdOfLanes4 | SimdOfLanes8 | SimdOfLanes16 | SimdOfLanes32 => {
                let mut result = "poison".to_owned();
                for index in 0..lanes {
                    result = self.value(format!(
                        "insertelement {ty} {result}, {scalar} %arg{index}, i32 {index}"
                    ));
                }
                result
            }
            SimdExtract | SimdReplace => {
                let valid = self.value(format!("icmp ult i64 %arg1, {lanes}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                if instance.builtin == SimdExtract {
                    self.value(format!("extractelement {ty} %arg0, i64 %arg1"))
                } else {
                    self.value(format!(
                        "insertelement {ty} %arg0, {scalar} %arg2, i64 %arg1"
                    ))
                }
            }
            SimdLoad | SimdStore => {
                // Every lane is checked before the access, so a store never writes part of a vector.
                let length = self.value("extractvalue %tz.array %arg0, 1");
                let enough = self.value(format!("icmp uge i64 {length}, {lanes}"));
                let maximum = self.value(format!("sub i64 {length}, {lanes}"));
                let offset = self.value(format!("icmp ule i64 %arg1, {maximum}"));
                let valid = self.value(format!("and i1 {enough}, {offset}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let data = self.value("extractvalue %tz.array %arg0, 0");
                let pointer = self.value(format!(
                    "getelementptr inbounds {scalar}, ptr {data}, i64 %arg1"
                ));
                if instance.builtin == SimdLoad {
                    self.value(format!("load {ty}, ptr {pointer}, align 1"))
                } else {
                    self.instruction(format!("store {ty} %arg2, ptr {pointer}, align 1"));
                    "0".to_owned()
                }
            }
            SimdAll | SimdAny if lanes == 32 && self.globals.wasm_simd128 => {
                // G73: LLVM 22 and older miscompile `@llvm.vector.reduce.{and,or}.v32i1` on WebAssembly simd128 via
                // the same buggy 256-bit bitcast combine that F19 bypassed in `SimdToBitmask`. Reduce each 16-lane
                // half with `@llvm.wasm.{alltrue,anytrue}.v16i8` directly instead.
                let bytes = self.value(format!("sext {ty} %arg0 to <32 x i8>"));
                let (name, combine) = if instance.builtin == SimdAll {
                    ("@llvm.wasm.alltrue.v16i8", "and")
                } else {
                    ("@llvm.wasm.anytrue.v16i8", "or")
                };
                self.intrinsics
                    .insert(format!("declare i32 {name}(<16 x i8>)"));
                let halves = [0, 16].map(|first| {
                    let indices = (first..first + 16)
                        .map(|index| format!("i32 {index}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let half = self.value(format!(
                        "shufflevector <32 x i8> {bytes}, <32 x i8> poison, <16 x i32> <{indices}>"
                    ));
                    self.value(format!("call i32 {name}(<16 x i8> {half})"))
                });
                let combined = self.value(format!("{combine} i32 {}, {}", halves[0], halves[1]));
                self.value(format!("icmp ne i32 {combined}, 0"))
            }
            SimdAll | SimdAny => {
                // F19: one horizontal reduction (`umaxv`/`uminv`, `pmovmskb`, `v128.any_true`/`all_true`), which LLVM
                // merges with a neighbouring reduction; an `extractelement` chain stayed a scalar chain.
                let operation = if instance.builtin == SimdAll {
                    "and"
                } else {
                    "or"
                };
                let name = format!("@llvm.vector.reduce.{operation}.v{lanes}i1");
                self.intrinsics.insert(format!("declare i1 {name}({ty})"));
                self.value(format!("call i1 {name}({ty} %arg0)"))
            }
            SimdToBitmask if lanes == 32 && self.globals.wasm_simd128 => {
                // F19: LLVM 23 (and older) puts lanes 0..15 above lanes 16..31 when it turns this bitcast of a 256-bit
                // compare into two `i8x16.bitmask`, and scalarizes it otherwise: each half takes its own `bitmask`.
                let bytes = self.value(format!("sext {ty} %arg0 to <32 x i8>"));
                let name = "@llvm.wasm.bitmask.v16i8";
                self.intrinsics
                    .insert(format!("declare i32 {name}(<16 x i8>)"));
                let mut halves = [0, 16].map(|first| {
                    let indices = (first..first + 16)
                        .map(|index| format!("i32 {index}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let half = self.value(format!(
                        "shufflevector <32 x i8> {bytes}, <32 x i8> poison, <16 x i32> <{indices}>"
                    ));
                    self.value(format!("call i32 {name}(<16 x i8> {half})"))
                });
                halves[1] = self.value(format!("shl i32 {}, 16", halves[1]));
                self.value(format!("or i32 {}, {}", halves[0], halves[1]))
            }
            SimdToBitmask => {
                // F19: lane i is bit i on every target, which are all little-endian; the bits above the lanes are 0.
                let bits = self.value(format!("bitcast {ty} %arg0 to i{lanes}"));
                if lanes == 32 {
                    bits
                } else {
                    self.value(format!("zext i{lanes} {bits} to i32"))
                }
            }
            SimdSum if vector.kind != SimdKind::Float && lanes >= 8 && !self.globals.wasm => {
                // PR22: integer lanes add modulo 2^bits without a trap, so any order of the additions gives the value
                // of the ordered chain below, and one reduction (`addv`, `psadbw`) replaces its 7 to 31 additions.
                // Two and four lanes keep the chain: LLVM splits a loaded vector that only the chain reads into
                // scalar loads, which its loop vectorizer interleaves across iterations (`ld2`, `ld4`). WebAssembly
                // keeps it too: there the reduction becomes shuffles or an add tree, which V8 ran slower than the
                // chain for some shapes.
                let name = format!("@llvm.vector.reduce.add.v{lanes}i{}", vector.bits);
                self.intrinsics
                    .insert(format!("declare {scalar} {name}({ty})"));
                self.value(format!("call {scalar} {name}({ty} %arg0)"))
            }
            SimdSum => {
                let mut total = self.value(format!("extractelement {ty} %arg0, i32 0"));
                if vector.kind == SimdKind::Float && vector.bits == 16 {
                    for index in 1..lanes {
                        let next = self.value(format!("extractelement {ty} %arg0, i32 {index}"));
                        total = self.f16_scalar_add(&total, &next);
                    }
                    return total;
                }
                let opcode = if vector.kind == SimdKind::Float {
                    "fadd"
                } else {
                    "add"
                };
                for index in 1..lanes {
                    let next = self.value(format!("extractelement {ty} %arg0, i32 {index}"));
                    total = self.value(format!("{opcode} {scalar} {total}, {next}"));
                }
                total
            }
            SimdSelect => {
                let mask = self.ty(&Type::Simd(vector.mask()));
                self.value(format!("select {mask} %arg0, {ty} %arg1, {ty} %arg2"))
            }
            SimdSaturatingAdd | SimdSaturatingSub | SimdMin | SimdMax => {
                let order = if vector.kind == SimdKind::Signed {
                    "s"
                } else {
                    "u"
                };
                let operation = match instance.builtin {
                    SimdSaturatingAdd => "add.sat",
                    SimdSaturatingSub => "sub.sat",
                    SimdMin => "min",
                    SimdMax => "max",
                    _ => unreachable!(),
                };
                let name = format!("@llvm.{order}{operation}.v{lanes}i{}", vector.bits);
                self.intrinsics
                    .insert(format!("declare {ty} {name}({ty}, {ty})"));
                self.value(format!("call {ty} {name}({ty} %arg0, {ty} %arg1)"))
            }
            SimdReduceMin | SimdReduceMax => {
                let order = if vector.kind == SimdKind::Signed {
                    "s"
                } else {
                    "u"
                };
                let operation = if instance.builtin == SimdReduceMin {
                    "min"
                } else {
                    "max"
                };
                let name = format!(
                    "@llvm.vector.reduce.{order}{operation}.v{lanes}i{}",
                    vector.bits
                );
                self.intrinsics
                    .insert(format!("declare {scalar} {name}({ty})"));
                self.value(format!("call {scalar} {name}({ty} %arg0)"))
            }
            SimdAlignr => {
                let Some(Type::Length(offset)) = instance.types.get(1) else {
                    unreachable!("Simd.alignr constant offset validated");
                };
                let offset = *offset as u16;
                if offset == 0 {
                    "%arg0".to_owned()
                } else if offset == lanes {
                    "%arg1".to_owned()
                } else {
                    let mask = (offset..offset + lanes)
                        .map(|lane| format!("i32 {lane}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.value(format!(
                        "shufflevector {ty} %arg0, {ty} %arg1, <{lanes} x i32> <{mask}>"
                    ))
                }
            }
            operation => self.simd_compare(operation, vector, "%arg0", "%arg1"),
        }
    }

    /// The mask vector type of a full 1-argument `Simd.splat` call, directly or through its
    /// `$builtin` wrapper, so direct mask splats do not return `<N x i1>` across a call boundary
    /// (which hits an LLVM 21-22 x86-64 AVX-512 FastISel physreg copy crash at `-O0`).
    pub(super) fn simd_mask_splat_target(
        module: &CheckedModule,
        callee: &TypedExpr,
        count: usize,
    ) -> Option<SimdType> {
        if count != 1 {
            return None;
        }
        let instance = match &callee.kind {
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => instance,
            TypedExprKind::Function(FunctionRef::User(id))
                if module.functions.get(*id)?.module == "$builtin" =>
            {
                let TypedExprKind::Call(inner, _) = &module.functions[*id].body.kind else {
                    return None;
                };
                let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &inner.kind else {
                    return None;
                };
                instance
            }
            _ => return None,
        };
        if instance.builtin != Builtin::SimdSplat {
            return None;
        }
        match instance.types.first() {
            Some(Type::Simd(vector)) if vector.kind == SimdKind::Mask => Some(*vector),
            _ => None,
        }
    }

    pub(super) fn simd_splat(&mut self, vector: SimdType, value: &str) -> String {
        let ty = self.ty(&Type::Simd(vector));
        let scalar = self.ty(&vector.element());
        let lanes = vector.lanes();
        let first = self.value(format!(
            "insertelement {ty} poison, {scalar} {value}, i32 0"
        ));
        self.value(format!(
            "shufflevector {ty} {first}, {ty} poison, <{lanes} x i32> zeroinitializer"
        ))
    }

    /// The built-in and vector type of a full 2-argument call to a SIMD comparison
    /// (`Simd.eq`/`ne`/`lt`/`le`/`gt`/`ge`), directly or through its `$builtin` wrapper.
    pub(super) fn simd_compare_target(
        module: &CheckedModule,
        callee: &TypedExpr,
        count: usize,
    ) -> Option<(Builtin, SimdType)> {
        if count != 2 {
            return None;
        }
        let instance = match &callee.kind {
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => instance,
            TypedExprKind::Function(FunctionRef::User(id))
                if module.functions.get(*id)?.module == "$builtin" =>
            {
                let TypedExprKind::Call(inner, _) = &module.functions[*id].body.kind else {
                    return None;
                };
                let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &inner.kind else {
                    return None;
                };
                instance
            }
            _ => return None,
        };
        if !matches!(
            instance.builtin,
            Builtin::SimdEq
                | Builtin::SimdNe
                | Builtin::SimdLt
                | Builtin::SimdLe
                | Builtin::SimdGt
                | Builtin::SimdGe
        ) {
            return None;
        }
        match instance.types.first() {
            Some(Type::Simd(vector)) => Some((instance.builtin, *vector)),
            _ => None,
        }
    }

    /// Lowers a SIMD comparison inline so direct calls never cross a `<N x i1>` call boundary
    /// (which hits an LLVM 21 x86-64 AVX-512 FastISel physreg copy crash at `-O0`).
    pub(super) fn simd_compare(
        &mut self,
        operation: Builtin,
        vector: SimdType,
        left: &str,
        right: &str,
    ) -> String {
        use Builtin::*;
        let ty = self.ty(&Type::Simd(vector));
        let lanes = vector.lanes();
        let float = vector.kind == SimdKind::Float;
        let prefix = if float {
            "o"
        } else if vector.kind == SimdKind::Signed {
            "s"
        } else {
            "u"
        };
        let predicate = match operation {
            SimdEq => {
                if float {
                    "oeq".to_owned()
                } else {
                    "eq".to_owned()
                }
            }
            SimdNe => {
                if float {
                    "une".to_owned()
                } else {
                    "ne".to_owned()
                }
            }
            SimdLt => format!("{prefix}lt"),
            SimdLe => format!("{prefix}le"),
            SimdGt => format!("{prefix}gt"),
            SimdGe => format!("{prefix}ge"),
            _ => unreachable!("SIMD comparison builtin"),
        };
        if float && vector.bits == 16 {
            return match self.globals.f16 {
                F16Path::Hardware => {
                    let hty = format!("<{lanes} x half>");
                    let ha = self.value(format!("bitcast {ty} {left} to {hty}"));
                    let hb = self.value(format!("bitcast {ty} {right} to {hty}"));
                    self.value(format!("fcmp {predicate} {hty} {ha}, {hb}"))
                }
                F16Path::Conversions => {
                    let hty = format!("<{lanes} x half>");
                    let fty = format!("<{lanes} x float>");
                    let ha = self.value(format!("bitcast {ty} {left} to {hty}"));
                    let hb = self.value(format!("bitcast {ty} {right} to {hty}"));
                    let fa = self.value(format!("fpext {hty} {ha} to {fty}"));
                    let fb = self.value(format!("fpext {hty} {hb} to {fty}"));
                    self.value(format!("fcmp {predicate} {fty} {fa}, {fb}"))
                }
                F16Path::Soft => {
                    let fty = format!("<{lanes} x float>");
                    let fa = self.f16_vec_to_f32_soft(lanes, left);
                    let fb = self.f16_vec_to_f32_soft(lanes, right);
                    self.value(format!("fcmp {predicate} {fty} {fa}, {fb}"))
                }
            };
        }
        self.value(format!(
            "{} {predicate} {ty} {left}, {right}",
            if float { "fcmp" } else { "icmp" }
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_lines_of_wide_vectors_are_read() {
        // PB22: the search for the vector types gives the text that the pass over every line gives.
        for ir in [
            "define void @f(ptr %p) {\n  %v = load <16 x i16>, ptr %p, align 2\n  store <16 x i16> %v, ptr %p, align 2\n  ret void\n}\n",
            "  %v = load <8 x i32>, ptr %p\n  store <4 x double> %w, ptr %p, align 32\n  %u = load <4 x i32>, ptr %p\n",
            "%T = type { <8 x float>, i64 }\n%U = type { %T }\n  %t = load %U, ptr %p, align 32\n  store %T %t, ptr %q\n  %v = load <8 x float>, ptr %p, align 4",
            "  %v = load <32 x i8>, ptr %p, !nontemporal !1\n  %w = load <4 x i64>, ptr %p, align 8, !nontemporal !1\nno vectors\n",
            "  %s = shufflevector <16 x i8> %a, <16 x i8> %b, <8 x i32> <i32 0, i32 1, i32 2, i32 3, i32 4, i32 5, i32 6, i32 7>\n",
            "an array [4 x i8] and no vector\n",
            "  %m = load <32 x i1>, ptr %p, align 4\n  store <32 x i1> %m, ptr %p\n",
        ] {
            assert_eq!(
                with_vector_alignment(ir.to_owned()),
                with_vector_alignment_by_lines(ir.to_owned()),
                "{ir}"
            );
        }
        // GB39: `with_vector_alignment` must never add `align 16` to `<32 x i1>` loads or stores.
        let mask_ir = "  %m = load <32 x i1>, ptr %p\n  store <32 x i1> %m, ptr %p\n";
        assert_eq!(with_vector_alignment(mask_ir.to_owned()), mask_ir);
        // A long constant with many hits on its one line, which is read once.
        let constant = format!(
            "@c = constant [9000 x i8] c\"{}\"\n  %v = load <8 x i32>, ptr @c\n",
            "<8 x i32>".repeat(1000)
        );
        assert_eq!(
            with_vector_alignment(constant.clone()),
            with_vector_alignment_by_lines(constant)
        );
        let runtime = include_str!("runtime/string_v128.ll");
        assert!(has_wide_vectors(runtime));
        assert_eq!(with_vector_alignment(runtime.to_owned()), runtime);
        // CRLF checkouts (e.g. Git for Windows default core.autocrlf=true) must keep `align 2`
        // untouched rather than failing to parse `"2\r"` and upgrading it to `align 16` (`movaps`).
        let crlf_runtime = include_str!("runtime/string_latin1_v128.ll").replace('\n', "\r\n");
        assert!(has_wide_vectors(&crlf_runtime));
        assert_eq!(with_vector_alignment(crlf_runtime.clone()), crlf_runtime);
        let crlf_cases = "  %v = load <16 x i16>, ptr %p, align 2\r\n  store <16 x i16> %v, ptr %p, align 2\r\n  store <4 x double> %w, ptr %q, align 32\r\n  %u = load <8 x i32>, ptr %r\r\n";
        let expected = "  %v = load <16 x i16>, ptr %p, align 2\r\n  store <16 x i16> %v, ptr %p, align 2\r\n  store <4 x double> %w, ptr %q, align 16\r\n  %u = load <8 x i32>, ptr %r, align 16\r\n";
        assert_eq!(with_vector_alignment(crlf_cases.to_owned()), expected);
        assert_eq!(
            with_vector_alignment_by_lines(crlf_cases.to_owned()),
            expected
        );
    }
}
