use rustc_apfloat::ieee::{Double, Half, Quad, Single};
use rustc_apfloat::{Float, Round, Status};

use crate::check::Type;
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};

pub const NUMERIC_NAMES: [&str; 22] = [
    "i8", "i16", "i32", "i64", "i128", "i8u", "i16u", "i32u", "i64u", "i128u", "f16", "f32", "f64",
    "f128", "d32", "d64", "d128", "r64", "r128", "ubyte", "sbyte", "byte",
];

/// The short literal suffixes and the type each one names (`86uy` is `86i8u`).
const SHORT_SUFFIXES: [(&str, &str); 20] = [
    ("y", "i8"),
    ("uy", "i8u"),
    ("s", "i16"),
    ("us", "i16u"),
    ("i", "i32"),
    ("u", "i32u"),
    ("il", "i64"),
    ("ul", "i64u"),
    ("q", "i128"),
    ("iq", "i128"),
    ("uq", "i128u"),
    ("hf", "f16"),
    ("f", "f32"),
    ("lf", "f64"),
    ("qf", "f128"),
    ("hm", "d32"),
    ("m", "d64"),
    ("qm", "d128"),
    ("r", "r64"),
    ("qr", "r128"),
];

/// Returns the canonical lowercase short suffix when `suffix` is a full type-name suffix or
/// non-canonical alias (`iq`, `I`), or `None` when `suffix` is already canonical (or `fx`/`qfx`).
pub fn canonical_short_suffix(suffix: &str) -> Option<&'static str> {
    Some(match suffix {
        "i8" | "sbyte" => "y",
        "i8u" | "ubyte" | "byte" => "uy",
        "i16" => "s",
        "i16u" => "us",
        "i32" => "i",
        "i32u" => "u",
        "i64" => "il",
        "i64u" => "ul",
        "i128" | "iq" => "q",
        "i128u" => "uq",
        "I" => "n",
        "f16" => "hf",
        "f32" => "f",
        "f64" => "lf",
        "f128" => "qf",
        "d32" => "hm",
        "d64" => "m",
        "d128" => "qm",
        "r64" => "r",
        "r128" => "qr",
        _ => return None,
    })
}

pub fn is_numeric_name(name: &str) -> bool {
    NUMERIC_NAMES.contains(&name)
}

/// D15: bit width of a decimal fixed-point primitive constructor (`fix64` or `fix128`).
pub fn fixed_point_bits(name: &str) -> Option<u16> {
    match name {
        "fix64" => Some(64),
        "fix128" => Some(128),
        _ => None,
    }
}

/// D15: maximum decimal scale `S` (`10^-S`) for `fix64<S>` (`18`) and `fix128<S>` (`38`).
pub const fn fixed_point_max_scale(bits: u16) -> u64 {
    match bits {
        64 => 18,
        128 => 38,
        _ => unreachable!(),
    }
}

/// D15: parses an integer or decimal/scientific literal directly into the exact scaled signed
/// two's-complement integer `m = value * 10^scale` without any binary floating-point intermediate,
/// rejecting nonzero digits finer than `10^-scale` (`fixed_point_literal_inexact`) and values
/// outside `[-2^(bits-1), 2^(bits-1)-1]` (`fixed_point_literal_out_of_range`).
pub fn fixed_point_literal(
    text: &str,
    bits: u16,
    scale: u64,
    negative: bool,
    span: Span,
) -> Result<u128, Diagnostic> {
    let type_label = format!("fix{bits}<{scale}>");
    let out_of_range = || {
        Diagnostic::of(
            DiagnosticKind::FixedPointLiteralOutOfRange,
            format!("fixed-point literal is outside the range of {type_label}"),
            span,
        )
    };
    let clean = text.replace('_', "");
    if clean.starts_with("0x")
        || clean.starts_with("0X")
        || clean.starts_with("0b")
        || clean.starts_with("0B")
    {
        let radix = if clean.starts_with("0x") || clean.starts_with("0X") {
            16
        } else {
            2
        };
        let int_val = u128::from_str_radix(&clean[2..], radix).map_err(|_| out_of_range())?;
        let pow10 = 10u128.checked_pow(scale as u32).ok_or_else(out_of_range)?;
        let mag = int_val.checked_mul(pow10).ok_or_else(out_of_range)?;
        let max_mag = if bits == 128 {
            (1u128 << 127) - u128::from(!negative)
        } else {
            (1u128 << (bits - 1)) - u128::from(!negative)
        };
        if mag > max_mag {
            return Err(out_of_range());
        }
        let raw = if negative { mag.wrapping_neg() } else { mag };
        return Ok(if bits == 128 {
            raw
        } else {
            raw & ((1u128 << bits) - 1)
        });
    }
    let (mantissa, exp_part) = match clean.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i64>().map_err(|_| out_of_range())?),
        None => (clean.as_str(), 0i64),
    };
    let fractional = mantissa.split_once('.').map_or(0usize, |(_, f)| f.len());
    let digits_all = mantissa.replace('.', "");
    let trimmed_lead = digits_all.trim_start_matches('0');
    if trimmed_lead.is_empty() {
        return Ok(0);
    }
    let trimmed = trimmed_lead.trim_end_matches('0');
    let trailing_zeros = (trimmed_lead.len() - trimmed.len()) as i64;
    let effective_exp = exp_part
        .checked_sub(fractional as i64)
        .and_then(|e| e.checked_add(trailing_zeros))
        .ok_or_else(out_of_range)?;
    let net_shift = effective_exp
        .checked_add(scale as i64)
        .ok_or_else(out_of_range)?;
    if net_shift < 0 {
        let needed = effective_exp.unsigned_abs();
        let max_s = fixed_point_max_scale(bits);
        let help = if needed <= max_s {
            format!(
                "use at least scale {needed} ('fix{bits}<{needed}>'), or convert with an explicit rounding function"
            )
        } else {
            format!("fix{bits}<S> supports scales up to {max_s}; round the literal or use d128")
        };
        return Err(Diagnostic::of(
            DiagnosticKind::FixedPointLiteralInexact,
            format!(
                "literal '{}{text}' has more decimal places than {type_label} can represent without rounding",
                if negative { "-" } else { "" }
            ),
            span,
        )
        .with_help(help));
    }
    if net_shift > 39 {
        return Err(out_of_range());
    }
    let coeff = trimmed.parse::<u128>().map_err(|_| out_of_range())?;
    let pow10 = 10u128
        .checked_pow(net_shift as u32)
        .ok_or_else(out_of_range)?;
    let mag = coeff.checked_mul(pow10).ok_or_else(out_of_range)?;
    let max_mag = (1u128 << (bits - 1)) - u128::from(!negative);
    if mag > max_mag {
        return Err(out_of_range());
    }
    let raw = if negative { mag.wrapping_neg() } else { mag };
    Ok(if bits == 128 {
        raw
    } else {
        raw & ((1u128 << bits) - 1)
    })
}

/// The type name of a literal suffix: a numeric type name or a short suffix such as `uy`.
pub fn suffix_type(suffix: &str) -> Option<&'static str> {
    match suffix {
        "sbyte" => return Some("i8"),
        "ubyte" | "byte" => return Some("i8u"),
        _ => {}
    }
    NUMERIC_NAMES
        .iter()
        .copied()
        .find(|name| *name == suffix)
        .or_else(|| {
            SHORT_SUFFIXES
                .iter()
                .find(|(short, _)| *short == suffix)
                .map(|(_, name)| *name)
        })
}

pub fn primitive(name: &str) -> Option<Type> {
    Some(match name {
        "bool" => Type::Bool,
        "unit" => Type::Unit,
        "string" => Type::String,
        "utf8string" => Type::Utf8String,
        "char" => Type::Char,
        "utf8char" => Type::Utf8Char,
        "sbyte" => Type::Integer(8, true),
        "byte" | "ubyte" => Type::Integer(8, false),
        _ if name.starts_with('i') && is_numeric_name(name) => Type::Integer(
            name[1..].trim_end_matches('u').parse().unwrap(),
            !name.ends_with('u'),
        ),
        _ if name.starts_with('f') && is_numeric_name(name) => {
            Type::Binary(name[1..].parse().unwrap())
        }
        _ if name.starts_with('d') && is_numeric_name(name) => {
            Type::Decimal(name[1..].parse().unwrap())
        }
        _ if name.starts_with('r') && is_numeric_name(name) => {
            Type::Rational(name[1..].parse().unwrap())
        }
        _ if name.starts_with("fix64_") || name.starts_with("fix128_") => {
            let (bits, rest) = if let Some(rest) = name.strip_prefix("fix64_") {
                (64, rest)
            } else {
                (128, &name["fix128_".len()..])
            };
            if rest.is_empty() || (rest != "0" && rest.starts_with('0')) {
                return None;
            }
            let scale: u64 = rest.parse().ok()?;
            if scale > fixed_point_max_scale(bits) {
                return None;
            }
            Type::FixedPoint(bits, Box::new(Type::Length(scale)))
        }
        _ => return crate::simd::SimdType::named(name).map(Type::Simd),
    })
}

pub fn literal_parts(text: &str) -> (&str, Option<&str>) {
    if !text.starts_with("0x") && !text.starts_with("0X") {
        for prefix in ["fix64_", "fix128_"] {
            if let Some(pos) = text.rfind(prefix) {
                let scale_part = &text[pos + prefix.len()..];
                if !scale_part.is_empty() && scale_part.bytes().all(|b| b.is_ascii_digit()) {
                    return (&text[..pos], Some(&text[pos..]));
                }
            }
        }
    }
    for name in NUMERIC_NAMES {
        if text.starts_with("0x") && name.starts_with(['f', 'd', 'r']) {
            continue;
        }
        if let Some(number) = text.strip_suffix(name) {
            return (number, Some(name));
        }
    }
    (text, None)
}

/// D16: symmetric magnitude bound `2^(bits - 1) - 1` (`i64::MAX` for `r64`, `i128::MAX` for `r128`).
pub const fn rational_max_mag(bits: u16) -> u128 {
    match bits {
        64 => i64::MAX as u128,
        128 => i128::MAX as u128,
        _ => unreachable!(),
    }
}

/// D16: Stein's Binary GCD on `u128`.
pub fn binary_gcd128(mut u: u128, mut v: u128) -> u128 {
    if u == 0 {
        return v;
    }
    if v == 0 {
        return u;
    }
    let shift = (u | v).trailing_zeros();
    u >>= u.trailing_zeros();
    loop {
        v >>= v.trailing_zeros();
        if u > v {
            std::mem::swap(&mut u, &mut v);
        }
        v -= u;
        if v == 0 {
            return u << shift;
        }
    }
}

/// D16: canonicalizes `(num, den)` and validates `|p| <= 2^(bits-1)-1 && 1 <= d <= 2^(bits-1)-1`.
/// Returns `Err(true)` on division by zero (`den == 0`), `Err(false)` on range overflow.
pub fn rational_canonical_checked(bits: u16, num: i128, den: i128) -> Result<(i128, i128), bool> {
    if den == 0 {
        return Err(true);
    }
    if num == 0 {
        return Ok((0, 1));
    }
    let neg = (num < 0) ^ (den < 0);
    let mut mn = num.unsigned_abs();
    let mut md = den.unsigned_abs();
    let g = binary_gcd128(mn, md);
    if g > 1 {
        mn /= g;
        md /= g;
    }
    let max_mag = rational_max_mag(bits);
    if mn > max_mag || md > max_mag {
        return Err(false);
    }
    let sn = if neg { -(mn as i128) } else { mn as i128 };
    Ok((sn, md as i128))
}

fn big_mul_small(limbs: &mut Vec<u64>, m: u64) {
    let mut carry = 0u128;
    for w in limbs.iter_mut() {
        let p = u128::from(*w) * u128::from(m) + carry;
        *w = p as u64;
        carry = p >> 64;
    }
    if carry != 0 {
        limbs.push(carry as u64);
    }
}

fn big_add_small(limbs: &mut Vec<u64>, add: u64) {
    let mut carry = u128::from(add);
    for w in limbs.iter_mut() {
        if carry == 0 {
            return;
        }
        let s = u128::from(*w) + carry;
        *w = s as u64;
        carry = s >> 64;
    }
    if carry != 0 {
        limbs.push(carry as u64);
    }
}

fn big_rem_small(limbs: &[u64], d: u64) -> u64 {
    let mut rem = 0u128;
    for &w in limbs.iter().rev() {
        rem = ((rem << 64) | u128::from(w)) % u128::from(d);
    }
    rem as u64
}

fn big_div_small(limbs: &mut Vec<u64>, d: u64) {
    let mut rem = 0u128;
    for w in limbs.iter_mut().rev() {
        let cur = (rem << 64) | u128::from(*w);
        *w = (cur / u128::from(d)) as u64;
        rem = cur % u128::from(d);
    }
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
}

fn big_to_u128(limbs: &[u64]) -> Option<u128> {
    match limbs.len() {
        0 => Some(0),
        1 => Some(u128::from(limbs[0])),
        2 => Some((u128::from(limbs[1]) << 64) | u128::from(limbs[0])),
        _ => None,
    }
}

/// D16: parses an integer or decimal/scientific literal directly into an exact canonical rational
/// `(num, den)` without any binary floating-point intermediate, rejecting values whose reduced
/// fraction falls outside `[-M_W, M_W]` / `[1, M_W]` (`rational_literal_out_of_range`).
pub fn rational_literal(
    text: &str,
    bits: u16,
    negative: bool,
    span: Span,
) -> Result<(i128, i128), Diagnostic> {
    let type_label = format!("r{bits}");
    let out_of_range = || {
        Diagnostic::of(
            DiagnosticKind::RationalLiteralOutOfRange,
            format!("rational literal is outside the range of {type_label}"),
            span,
        )
    };
    let max_mag = rational_max_mag(bits);
    let clean = text.replace('_', "");
    if clean.starts_with("0x")
        || clean.starts_with("0X")
        || clean.starts_with("0b")
        || clean.starts_with("0B")
    {
        let radix = if clean.starts_with("0x") || clean.starts_with("0X") {
            16
        } else {
            2
        };
        let mag = u128::from_str_radix(&clean[2..], radix).map_err(|_| out_of_range())?;
        if mag == 0 {
            return Ok((0, 1));
        }
        if mag > max_mag {
            return Err(out_of_range());
        }
        let sn = if negative {
            -(mag as i128)
        } else {
            mag as i128
        };
        return Ok((sn, 1));
    }
    let (mantissa, exp_part) = match clean.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i64>().map_err(|_| out_of_range())?),
        None => (clean.as_str(), 0i64),
    };
    let fractional = mantissa.split_once('.').map_or(0usize, |(_, f)| f.len());
    let digits_all = mantissa.replace('.', "");
    if digits_all.is_empty() || !digits_all.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Diagnostic::of(
            DiagnosticKind::InvalidFloatLiteral,
            "invalid rational literal",
            span,
        ));
    }
    let trimmed_lead = digits_all.trim_start_matches('0');
    if trimmed_lead.is_empty() {
        return Ok((0, 1));
    }
    let trimmed = trimmed_lead.trim_end_matches('0');
    let trailing_zeros = (trimmed_lead.len() - trimmed.len()) as i64;
    let effective_exp = exp_part
        .checked_sub(fractional as i64)
        .and_then(|e| e.checked_add(trailing_zeros))
        .ok_or_else(out_of_range)?;

    let mut num = Vec::<u64>::new();
    for b in trimmed.bytes() {
        big_mul_small(&mut num, 10);
        big_add_small(&mut num, u64::from(b - b'0'));
    }
    if effective_exp >= 0 {
        if effective_exp > 40 {
            return Err(out_of_range());
        }
        for _ in 0..effective_exp {
            big_mul_small(&mut num, 10);
            if num.len() > 2 {
                return Err(out_of_range());
            }
        }
        let mn = big_to_u128(&num).ok_or_else(out_of_range)?;
        if mn > max_mag {
            return Err(out_of_range());
        }
        let sn = if negative { -(mn as i128) } else { mn as i128 };
        return Ok((sn, 1));
    }

    let k = (-effective_exp) as u64;
    // Strip up to `k` factors of 2 and 5 from `num`; remaining powers form the reduced denominator.
    let mut rem2 = k;
    while rem2 > 0 && num.first().is_some_and(|w| w & 1 == 0) {
        big_div_small(&mut num, 2);
        rem2 -= 1;
    }
    let mut rem5 = k;
    while rem5 > 0 && big_rem_small(&num, 5) == 0 {
        big_div_small(&mut num, 5);
        rem5 -= 1;
    }
    if rem2 >= u64::from(bits) || rem5 > 55 {
        return Err(out_of_range());
    }
    let mn = big_to_u128(&num).ok_or_else(out_of_range)?;
    if mn > max_mag {
        return Err(out_of_range());
    }
    let p2 = 1u128 << rem2;
    let p5 = 5u128.checked_pow(rem5 as u32).ok_or_else(out_of_range)?;
    let md = p2.checked_mul(p5).ok_or_else(out_of_range)?;
    if md > max_mag {
        return Err(out_of_range());
    }
    let sn = if negative { -(mn as i128) } else { mn as i128 };
    Ok((sn, md as i128))
}

/// D16: exact compile-time rational arithmetic (`0=add, 1=sub, 2=mul, 3=div, 4=rem`) for `const` / `const def`.
/// Returns `Err(true)` on division by zero, `Err(false)` on symmetric-range overflow.
pub fn rational_op_const(
    bits: u16,
    a: (i128, i128),
    b: (i128, i128),
    op: u8,
) -> Result<(i128, i128), bool> {
    let (na, da) = rational_canonical_checked(bits, a.0, a.1)?;
    let (nb, db) = rational_canonical_checked(bits, b.0, b.1)?;
    if matches!(op, 3 | 4) && nb == 0 {
        return Err(true);
    }
    let max_mag = rational_max_mag(bits);
    let mut neg_a = na < 0;
    let mut neg_b = nb < 0;
    let ma = na.unsigned_abs();
    let mut mb = nb.unsigned_abs();
    let cda = da.unsigned_abs();
    let mut cdb = db.unsigned_abs();

    let mul256 = |x: u128, y: u128| -> [u64; 4] {
        let (x0, x1) = (x as u64, (x >> 64) as u64);
        let (y0, y1) = (y as u64, (y >> 64) as u64);
        let p00 = u128::from(x0) * u128::from(y0);
        let p01 = u128::from(x0) * u128::from(y1);
        let p10 = u128::from(x1) * u128::from(y0);
        let p11 = u128::from(x1) * u128::from(y1);
        let mid = (p00 >> 64) + u128::from(p01 as u64) + u128::from(p10 as u64);
        let hi = (mid >> 64) + (p01 >> 64) + (p10 >> 64) + u128::from(p11 as u64);
        [
            p00 as u64,
            mid as u64,
            hi as u64,
            ((hi >> 64) + (p11 >> 64)) as u64,
        ]
    };
    let cmp256 = |x: &[u64; 4], y: &[u64; 4]| -> std::cmp::Ordering {
        for i in (0..4).rev() {
            if x[i] != y[i] {
                return x[i].cmp(&y[i]);
            }
        }
        std::cmp::Ordering::Equal
    };
    let add256 = |x: [u64; 4], y: [u64; 4]| -> [u64; 4] {
        let mut out = [0u64; 4];
        let mut c = 0u128;
        for i in 0..4 {
            let s = u128::from(x[i]) + u128::from(y[i]) + c;
            out[i] = s as u64;
            c = s >> 64;
        }
        out
    };
    let sub256 = |x: [u64; 4], y: [u64; 4]| -> [u64; 4] {
        let mut out = [0u64; 4];
        let mut b = 0u64;
        for i in 0..4 {
            let (d1, o1) = x[i].overflowing_sub(y[i]);
            let (d2, o2) = d1.overflowing_sub(b);
            out[i] = d2;
            b = u64::from(o1 || o2);
        }
        out
    };
    let bits256 = |x: &[u64; 4]| -> u32 {
        for i in (0..4).rev() {
            if x[i] != 0 {
                return (i as u32) * 64 + (64 - x[i].leading_zeros());
            }
        }
        0
    };
    let shl256 = |x: [u64; 4], s: u32| -> [u64; 4] {
        if s == 0 {
            return x;
        }
        let words = (s / 64) as usize;
        let b = s % 64;
        let mut out = [0u64; 4];
        for i in (0..4).rev() {
            let mut v = if i >= words { x[i - words] } else { 0 };
            if b != 0 && i > words {
                v = (v << b) | (x[i - words - 1] >> (64 - b));
            } else if b != 0 {
                v <<= b;
            }
            out[i] = v;
        }
        out
    };
    let shr1_256 = |x: [u64; 4]| -> [u64; 4] {
        [
            (x[0] >> 1) | (x[1] << 63),
            (x[1] >> 1) | (x[2] << 63),
            (x[2] >> 1) | (x[3] << 63),
            x[3] >> 1,
        ]
    };
    let divmod256 = |mut rem: [u64; 4], den: [u64; 4]| -> ([u64; 4], [u64; 4]) {
        let mut q = [0u64; 4];
        let rb = bits256(&rem);
        let db = bits256(&den);
        if rb < db {
            return (q, rem);
        }
        let dist = rb - db;
        let mut d = shl256(den, dist);
        for i in (0..=dist).rev() {
            if cmp256(&rem, &d).is_ge() {
                rem = sub256(rem, d);
                q[(i / 64) as usize] |= 1u64 << (i % 64);
            }
            d = shr1_256(d);
        }
        (q, rem)
    };
    let from128 = |v: u128| -> [u64; 4] { [v as u64, (v >> 64) as u64, 0, 0] };
    let to128 = |x: [u64; 4]| -> Option<u128> {
        if x[2] != 0 || x[3] != 0 {
            None
        } else {
            Some((u128::from(x[1]) << 64) | u128::from(x[0]))
        }
    };

    if op == 2 || op == 3 {
        if op == 3 {
            std::mem::swap(&mut mb, &mut cdb);
        }
        if ma == 0 || mb == 0 {
            return Ok((0, 1));
        }
        let g1 = binary_gcd128(ma, cdb);
        let g2 = binary_gcd128(mb, cda);
        let pn = to128(mul256(ma / g1, mb / g2)).ok_or(false)?;
        let pd = to128(mul256(cda / g2, cdb / g1)).ok_or(false)?;
        if pn > max_mag || pd > max_mag {
            return Err(false);
        }
        let neg = neg_a ^ neg_b;
        return Ok((if neg { -(pn as i128) } else { pn as i128 }, pd as i128));
    }

    if op == 4 {
        if ma == 0 {
            return Ok((0, 1));
        }
        let mut g = binary_gcd128(cda, cdb);
        let mut ua = cda / g;
        let mut ub = cdb / g;
        let (_, mut rem) = divmod256(mul256(ma, ub), mul256(mb, ua));
        if rem == [0, 0, 0, 0] {
            return Ok((0, 1));
        }
        for factor in [&mut ua, &mut ub, &mut g] {
            if *factor > 1 {
                let (_, r) = divmod256(rem, from128(*factor));
                let gf = binary_gcd128(to128(r).unwrap(), *factor);
                if gf > 1 {
                    rem = divmod256(rem, from128(gf)).0;
                    *factor /= gf;
                }
            }
        }
        let rn = to128(rem).ok_or(false)?;
        let pd_mid = to128(mul256(ua, ub)).ok_or(false)?;
        let pd = to128(mul256(pd_mid, g)).ok_or(false)?;
        if rn > max_mag || pd > max_mag {
            return Err(false);
        }
        return Ok((if neg_a { -(rn as i128) } else { rn as i128 }, pd as i128));
    }

    if op == 1 {
        neg_b = !neg_b;
    }
    let _ = &mut neg_a;
    if ma == 0 {
        return Ok((if neg_b { -(mb as i128) } else { mb as i128 }, cdb as i128));
    }
    if mb == 0 {
        return Ok((if neg_a { -(ma as i128) } else { ma as i128 }, cda as i128));
    }
    let g = binary_gcd128(cda, cdb);
    let ua = cda / g;
    let ub = cdb / g;
    let t1 = mul256(ma, ub);
    let t2 = mul256(mb, ua);
    let (mut mag_n, neg) = if neg_a == neg_b {
        (add256(t1, t2), neg_a)
    } else if cmp256(&t1, &t2).is_ge() {
        (sub256(t1, t2), neg_a)
    } else {
        (sub256(t2, t1), neg_b)
    };
    if mag_n == [0, 0, 0, 0] {
        return Ok((0, 1));
    }
    if g > 1 {
        let (_, r) = divmod256(mag_n, from128(g));
        let g2 = binary_gcd128(to128(r).unwrap(), g);
        if g2 > 1 {
            mag_n = divmod256(mag_n, from128(g2)).0;
            cdb /= g2;
        }
    }
    let rn = to128(mag_n).ok_or(false)?;
    let pd = to128(mul256(ua, cdb)).ok_or(false)?;
    if rn > max_mag || pd > max_mag {
        return Err(false);
    }
    Ok((if neg { -(rn as i128) } else { rn as i128 }, pd as i128))
}

/// D16: exact 256-bit comparison of two rationals `a` and `b`.
pub fn rational_cmp_const(a: (i128, i128), b: (i128, i128)) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    if a.0 == 0 && b.0 == 0 {
        return Equal;
    }
    if a.0 == 0 {
        return if b.0 < 0 { Greater } else { Less };
    }
    if b.0 == 0 {
        return if a.0 < 0 { Less } else { Greater };
    }
    let neg_a = a.0 < 0;
    let neg_b = b.0 < 0;
    if neg_a != neg_b {
        return if neg_a { Less } else { Greater };
    }
    let mul = |x: u128, y: u128| -> [u64; 4] {
        let (x0, x1) = (x as u64, (x >> 64) as u64);
        let (y0, y1) = (y as u64, (y >> 64) as u64);
        let p00 = u128::from(x0) * u128::from(y0);
        let p01 = u128::from(x0) * u128::from(y1);
        let p10 = u128::from(x1) * u128::from(y0);
        let p11 = u128::from(x1) * u128::from(y1);
        let mid = (p00 >> 64) + u128::from(p01 as u64) + u128::from(p10 as u64);
        let hi = (mid >> 64) + (p01 >> 64) + (p10 >> 64) + u128::from(p11 as u64);
        [
            p00 as u64,
            mid as u64,
            hi as u64,
            ((hi >> 64) + (p11 >> 64)) as u64,
        ]
    };
    let lhs = mul(a.0.unsigned_abs(), b.1.unsigned_abs());
    let rhs = mul(b.0.unsigned_abs(), a.1.unsigned_abs());
    let mut ord = Equal;
    for i in (0..4).rev() {
        if lhs[i] != rhs[i] {
            ord = lhs[i].cmp(&rhs[i]);
            break;
        }
    }
    if neg_a { ord.reverse() } else { ord }
}

fn binary_bits<F: Float>(text: &str, span: Span) -> Result<u128, Diagnostic> {
    let value = F::from_str_r(text, Round::NearestTiesToEven).map_err(|_| {
        Diagnostic::of(
            DiagnosticKind::InvalidFloatLiteral,
            "invalid floating-point literal",
            span,
        )
    })?;
    if value.status.contains(Status::OVERFLOW) || !value.value.is_finite() {
        return Err(Diagnostic::of(
            DiagnosticKind::FloatLiteralOutOfRange,
            "floating-point literal is out of range",
            span,
        ));
    }
    Ok(value.value.to_bits())
}

pub fn float_literal(text: &str, ty: &Type, span: Span) -> Result<String, Diagnostic> {
    Ok(match ty {
        Type::Binary(16) => binary_bits::<Half>(text, span)?.to_string(),
        Type::Binary(32) => {
            let bits = binary_bits::<Single>(text, span)? as u32;
            format!("0x{:016X}", (f32::from_bits(bits) as f64).to_bits())
        }
        Type::Binary(64) => format!("0x{:016X}", binary_bits::<Double>(text, span)?),
        Type::Binary(128) => binary_bits::<Quad>(text, span)?.to_string(),
        Type::Decimal(bits) => decimal_literal(text, *bits, span)?.to_string(),
        _ => unreachable!("numeric literal type checked"),
    })
}

fn div_by_2_decimal(buf: &mut Vec<u8>) {
    let mut rem = 0u8;
    let mut write = 0usize;
    for i in 0..buf.len() {
        let cur = rem * 10 + buf[i];
        let q = cur / 2;
        rem = cur % 2;
        if write > 0 || q > 0 {
            buf[write] = q;
            write += 1;
        }
    }
    buf.truncate(write);
}

/// NL02 / GD58: verifies that an unsuffixed base-10 integer literal `(-)?digits` (already checked
/// to be in finite range of `ty`) can be represented in `ty` without rounding.
pub fn ensure_exact_integer_digits_in_float(
    digits: &str,
    negative: bool,
    ty: &Type,
    span: Span,
) -> Result<(), Diagnostic> {
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Ok(());
    }
    if let Ok(mag) = digits.parse::<u128>() {
        return ensure_exact_integer_in_float(mag, negative, ty, span);
    }
    let sign = if negative { "-" } else { "" };
    match ty {
        Type::Binary(bits) => {
            let (prec_bits, suffix) = match bits {
                16 => (11u32, "hf"),
                32 => (24, "f"),
                64 => (53, "lf"),
                128 => (113, "qf"),
                _ => unreachable!("binary float width checked"),
            };
            let mut buf: Vec<u8> = digits.bytes().map(|b| b - b'0').collect();
            while buf.last().is_some_and(|d| d % 2 == 0) {
                div_by_2_decimal(&mut buf);
            }
            let mut sig_bits = 0u32;
            while !buf.is_empty() {
                div_by_2_decimal(&mut buf);
                sig_bits += 1;
                if sig_bits > prec_bits {
                    return Err(Diagnostic::of(
                        DiagnosticKind::FloatLiteralInexact,
                        format!(
                            "integer literal '{sign}{digits}' cannot be represented in f{bits} without rounding"
                        ),
                        span,
                    )
                    .with_help(format!(
                        "write '{sign}{digits}{suffix}' to round explicitly, or use a wider numeric type"
                    )));
                }
            }
            Ok(())
        }
        Type::Decimal(bits) => {
            let (prec_digits, _, _, _) = decimal_format(*bits);
            let suffix = match bits {
                32 => "hm",
                64 => "m",
                128 => "qm",
                _ => unreachable!("decimal float width checked"),
            };
            let trimmed = digits.trim_end_matches('0');
            if trimmed.len() > prec_digits {
                return Err(Diagnostic::of(
                    DiagnosticKind::FloatLiteralInexact,
                    format!(
                        "integer literal '{sign}{digits}' cannot be represented in d{bits} without rounding"
                    ),
                    span,
                )
                .with_help(format!(
                    "write '{sign}{digits}{suffix}' to round explicitly, or use a wider decimal type"
                )));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// NL02 (D-71): verifies that an unsuffixed integer literal `(-)?mag` (already checked to be in
/// finite range of `ty`) can be represented in `ty` (`Type::Binary` or `Type::Decimal`) without
/// rounding.
pub fn ensure_exact_integer_in_float(
    mag: u128,
    negative: bool,
    ty: &Type,
    span: Span,
) -> Result<(), Diagnostic> {
    if mag == 0 {
        return Ok(());
    }
    let sign = if negative { "-" } else { "" };
    match ty {
        Type::Binary(bits) => {
            let (prec_bits, suffix) = match bits {
                16 => (11u32, "hf"),
                32 => (24, "f"),
                64 => (53, "lf"),
                128 => (113, "qf"),
                _ => unreachable!("binary float width checked"),
            };
            let odd = mag >> mag.trailing_zeros();
            let sig_bits = 128 - odd.leading_zeros();
            if sig_bits > prec_bits {
                return Err(Diagnostic::of(
                    DiagnosticKind::FloatLiteralInexact,
                    format!(
                        "integer literal '{sign}{mag}' cannot be represented in f{bits} without rounding"
                    ),
                    span,
                )
                .with_help(format!(
                    "write '{sign}{mag}{suffix}' to round explicitly, or use a wider numeric type"
                )));
            }
            Ok(())
        }
        Type::Decimal(bits) => {
            let (prec_digits, _, _, _) = decimal_format(*bits);
            let suffix = match bits {
                32 => "hm",
                64 => "m",
                128 => "qm",
                _ => unreachable!("decimal float width checked"),
            };
            let digits = mag.to_string();
            let trimmed = digits.trim_end_matches('0');
            if trimmed.len() > prec_digits {
                return Err(Diagnostic::of(
                    DiagnosticKind::FloatLiteralInexact,
                    format!(
                        "integer literal '{sign}{mag}' cannot be represented in d{bits} without rounding"
                    ),
                    span,
                )
                .with_help(format!(
                    "write '{sign}{mag}{suffix}' to round explicitly, or use a wider decimal type"
                )));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

pub fn decimal_format(bits: u16) -> (usize, i32, i32, u32) {
    match bits {
        32 => (7, -101, 90, 23),
        64 => (16, -398, 369, 53),
        128 => (34, -6176, 6111, 113),
        _ => unreachable!("decimal width checked"),
    }
}

fn decimal_literal(text: &str, bits: u16, span: Span) -> Result<u128, Diagnostic> {
    let error = || {
        Diagnostic::of(
            DiagnosticKind::DecimalLiteralOutOfRange,
            "decimal literal is out of range",
            span,
        )
    };
    let (precision, minimum, maximum, coefficient_bits) = decimal_format(bits);
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, exponent.parse::<i32>().map_err(|_| error())?),
        None => (text, 0),
    };
    let fractional = mantissa.split_once('.').map_or(0, |(_, part)| part.len());
    let digits = mantissa.replace('.', "");
    let digits = digits.trim_start_matches('0');
    let mut exponent = exponent.checked_sub(fractional as i32).ok_or_else(error)?;
    if digits.is_empty() {
        return Ok(((-minimum) as u128) << coefficient_bits);
    }
    let discard = (digits.len() as i64 - precision as i64)
        .max(i64::from(minimum) - i64::from(exponent))
        .max(0);
    let kept = (digits.len() as i64 - discard).max(0) as usize;
    let mut coefficient = if kept == 0 {
        0
    } else {
        digits[..kept].parse::<u128>().map_err(|_| error())?
    };
    if discard > 0 && discard <= digits.len() as i64 {
        let round = digits.as_bytes()[kept];
        let sticky = digits[kept + 1..].bytes().any(|byte| byte != b'0');
        if round > b'5' || (round == b'5' && (sticky || coefficient & 1 != 0)) {
            coefficient += 1;
        }
    }
    exponent = (i64::from(exponent) + discard)
        .try_into()
        .map_err(|_| error())?;
    if coefficient == 10u128.pow(precision as u32) {
        coefficient /= 10;
        exponent += 1;
    }
    if coefficient == 0 {
        exponent = exponent.clamp(minimum, maximum);
    }
    while exponent > maximum && coefficient < 10u128.pow(precision as u32 - 1) {
        coefficient *= 10;
        exponent -= 1;
    }
    if exponent > maximum {
        return Err(error());
    }
    let biased = (exponent - minimum) as u128;
    Ok(
        if bits != 128 && coefficient >= (1u128 << coefficient_bits) {
            (3u128 << (bits - 3))
                | (biased << (coefficient_bits - 2))
                | (coefficient & ((1u128 << (coefficient_bits - 2)) - 1))
        } else {
            (biased << coefficient_bits) | coefficient
        },
    )
}

/// Converts an unsuffixed wide integer literal's digits (`0x...`, `0b...`, or decimal) to decimal
/// when it fits within 21,000 significant bits (above IEEE binary128/decimal128 limits). Returns
/// `None` in O(N) time for larger radix literals so type checking can reject them without
/// quadratic conversion (GD58).
pub fn wide_radix_to_decimal(digits: &str) -> Option<String> {
    let (radix, bits_per_digit, raw) = if let Some(hex) = digits.strip_prefix("0x") {
        (16u64, 4usize, hex)
    } else if let Some(bin) = digits.strip_prefix("0b") {
        (2u64, 1usize, bin)
    } else {
        return Some(digits.to_owned());
    };
    let trimmed = raw.trim_start_matches('0');
    if trimmed.is_empty() {
        return Some("0".to_owned());
    }
    if trimmed.len().saturating_mul(bits_per_digit) > 21_000 {
        return None;
    }
    let mut limbs: Vec<u64> = Vec::new();
    for ch in trimmed.chars() {
        let mut carry = u64::from(ch.to_digit(radix as u32)?);
        for limb in &mut limbs {
            let value = *limb * radix + carry;
            *limb = value % 1_000_000_000;
            carry = value / 1_000_000_000;
        }
        while carry > 0 {
            limbs.push(carry % 1_000_000_000);
            carry /= 1_000_000_000;
        }
    }
    let Some((&head, rest)) = limbs.split_last() else {
        return Some("0".to_owned());
    };
    let mut out = format!("{head}");
    for &limb in rest.iter().rev() {
        use std::fmt::Write;
        let _ = write!(out, "{limb:09}");
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_decimal_and_binary_literals_without_binary64_intermediates() {
        assert_eq!(literal_parts("230ubyte"), ("230", Some("ubyte")));
        let span = Span::default();
        assert_eq!(
            float_literal(
                "1.0000000000000000000000000000000002",
                &Type::Binary(128),
                span
            )
            .unwrap(),
            ((16383u128 << 112) + 1).to_string()
        );
        assert_eq!(
            float_literal("1.0004882812500000000001", &Type::Binary(16), span).unwrap(),
            "15361"
        );
        assert_eq!(
            decimal_literal("1.2345665", 32, span).unwrap(),
            decimal_literal("1.234566", 32, span).unwrap()
        );
        assert!(decimal_literal("1e96", 32, span).is_ok());
        assert!(decimal_literal("1e97", 32, span).is_err());
        assert!(float_literal("65536.0", &Type::Binary(16), span).is_err());
    }
}
