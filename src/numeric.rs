use rustc_apfloat::ieee::{Double, Half, Quad, Single};
use rustc_apfloat::{Float, Round, Status};

use crate::check::Type;
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};

pub const NUMERIC_NAMES: [&str; 20] = [
    "i8", "i16", "i32", "i64", "i128", "i8u", "i16u", "i32u", "i64u", "i128u", "f16", "f32", "f64",
    "f128", "d32", "d64", "d128", "ubyte", "sbyte", "byte",
];

/// The short literal suffixes and the type each one names (`86uy` is `86i8u`).
const SHORT_SUFFIXES: [(&str, &str); 15] = [
    ("y", "i8"),
    ("uy", "i8u"),
    ("s", "i16"),
    ("us", "i16u"),
    ("u", "i32u"),
    ("l", "i64"),
    ("ul", "i64u"),
    ("L", "i128"),
    ("UL", "i128u"),
    ("hf", "f16"),
    ("f", "f32"),
    ("F", "f128"),
    ("hm", "d32"),
    ("m", "d64"),
    ("M", "d128"),
];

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

/// The type name that a short suffix such as `uy` stands for (A22: not a type name itself).
pub(crate) fn short_suffix_type(suffix: &str) -> Option<&'static str> {
    SHORT_SUFFIXES
        .iter()
        .find(|(short, _)| *short == suffix)
        .map(|(_, name)| *name)
}

/// The type name of a literal suffix: a numeric type name or a short suffix such as `uy`.
pub fn suffix_type(suffix: &str) -> Option<&'static str> {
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
        _ => return crate::simd::SimdType::named(name).map(Type::Simd),
    })
}

pub fn literal_parts(text: &str) -> (&str, Option<&str>) {
    for name in NUMERIC_NAMES {
        if text.starts_with("0x") && name.starts_with(['f', 'd']) {
            continue;
        }
        if let Some(number) = text.strip_suffix(name) {
            return (number, Some(name));
        }
    }
    (text, None)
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
