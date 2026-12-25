use std::collections::BTreeSet;

use crate::check::{Type, TypeContext};
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::syntax::LinkName;

/// C names that generated code declares or defines itself, in ascending order:
/// the C library functions it calls, `main`, and the helpers and tables of the
/// embedded numeric and math runtime. An explicit extern symbol cannot reuse
/// them, because LLVM rejects a second declaration whose type differs and a
/// redefinition of an internal function. `reserved_symbols_cover_the_runtime_names`
/// keeps the runtime part in step with `src/runtime/*.ll`.
pub const RESERVED_HOST_SYMBOLS: &[&str] = &[
    "PIo2",
    "_setmode",
    "_write",
    "atan_centers",
    "atan_series",
    "atanhi",
    "atanlo",
    "decimal_digits",
    "decimal_scaled",
    "decode",
    "divide",
    "divide_u128_small",
    "eight_decimal_digits",
    "eisel_lemire",
    "format_binary_fast",
    "format_exponent",
    "format_fixed",
    "format_float",
    "free",
    "init_jk",
    "ipio2",
    "layout_decimal",
    "magnitude",
    "main",
    "malloc",
    "multiply_small",
    "pack",
    "parse_binary_fast",
    "parse_float",
    "power",
    "putchar",
    "realloc",
    "specialcase",
    "store",
    "subtract",
    "tzrt_pow5",
    "tzrt_schubfach_g",
    "write",
];

/// Prefixes an explicit extern symbol cannot start with: `tz_` names exports, `tsuzuri`
/// the runtime and the default host imports, and `__` the C implementation.
pub const RESERVED_SYMBOL_PREFIXES: &[&str] = &["tz_", "tsuzuri", "__"];

/// The error for an extern link name that cannot become a host import, if any.
pub fn link_name_error(link: &LinkName) -> Option<Diagnostic> {
    let symbol = &link.symbol;
    let mut bytes = symbol.bytes();
    let identifier = bytes
        .next()
        .is_some_and(|byte| byte == b'_' || byte.is_ascii_alphabetic())
        && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric());
    if !identifier || symbol.len() > 255 {
        return Some(Diagnostic::of(
            DiagnosticKind::InvalidExternSymbol,
            format!("invalid extern symbol '{symbol}'; use a C identifier of at most 255 bytes"),
            link.span,
        ));
    }
    if RESERVED_SYMBOL_PREFIXES
        .iter()
        .any(|prefix| symbol.starts_with(prefix))
    {
        return Some(Diagnostic::of(
            DiagnosticKind::ReservedExternSymbol,
            format!(
                "extern symbol '{symbol}' is reserved by Tsuzuri; choose a name that does not start with 'tz_', 'tsuzuri' or '__'"
            ),
            link.span,
        ));
    }
    if RESERVED_HOST_SYMBOLS.contains(&symbol.as_str()) {
        return Some(Diagnostic::of(
            DiagnosticKind::ReservedExternSymbol,
            format!(
                "extern symbol '{symbol}' is reserved by Tsuzuri because the generated code declares it; wrap the host function under another symbol"
            ),
            link.span,
        ));
    }
    let (module, span) = link.module.as_ref()?;
    let valid = !module.is_empty()
        && module.len() <= 255
        && module
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        && !module.starts_with("tsuzuri_");
    (!valid).then(|| {
        Diagnostic::of(DiagnosticKind::InvalidWasmImportModule,
            format!(
                "invalid WASM import module '{module}'; use 1 to 255 ASCII letters, digits, '_', '-' or '.' not starting with 'tsuzuri_'"
            ),
            *span,
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Buffer {
    I64,
    F64,
    UByte,
    I16U,
    I32,
    I32U,
    /// NC12: the numeric elements that complete the set of C number types.
    I8,
    I16,
    I64U,
    F32,
    /// NC12: `[Complex<f32>]`: two adjacent `float` per element, as C99 `float _Complex`.
    Complex32,
    /// NC12: `[Complex<f64>]`: two adjacent `double` per element, as C99 `double _Complex`.
    Complex64,
    String,
    Utf8String,
}

/// NC12: the float width of `ty` when it is the standard `Complex<f32>` or `Complex<f64>`.
/// `std/Complex.tz` declares `record Complex<'a> { re: 'a, im: 'a }`, and a std record keeps
/// the declared order of its fields, so an element is `[re, im]` in memory.
pub fn complex_float(ty: &Type, types: &TypeContext<'_>) -> Option<u16> {
    let Type::Record(id, arguments) = ty else {
        return None;
    };
    let record = &types.records[*id];
    if record.origin != crate::check::ModuleOrigin::Std || record.name != "Complex.Complex" {
        return None;
    }
    match arguments.as_ref() {
        [Type::Binary(bits @ (32 | 64))] => Some(*bits),
        _ => None,
    }
}

impl Buffer {
    /// The portable buffers: results, and the buffers of WASM and of every binding generator.
    pub fn of(ty: &Type) -> Option<Self> {
        match ty {
            Type::Array(element) => match element.as_ref() {
                Type::Integer(64, true) => Some(Self::I64),
                Type::Binary(64) => Some(Self::F64),
                Type::Integer(8, false) => Some(Self::UByte),
                _ => None,
            },
            Type::String => Some(Self::String),
            Type::Utf8String => Some(Self::Utf8String),
            _ => None,
        }
    }

    /// W13 / NC12: the element of a buffer of plain numbers: the 8-bit to 64-bit integers, `f32`
    /// and `f64`, which C has at the same width. Every bit pattern of these types is a value, so
    /// the host may write any of them. `bool` and `char` are not elements, and neither are the
    /// numbers without a C type of their width on every target (`i128`, `f16`, `f128`, decimals).
    fn of_number(element: &Type) -> Option<Self> {
        match element {
            Type::Integer(64, true) => Some(Self::I64),
            Type::Binary(64) => Some(Self::F64),
            Type::Integer(8, false) => Some(Self::UByte),
            Type::Integer(16, false) => Some(Self::I16U),
            Type::Integer(32, true) => Some(Self::I32),
            Type::Integer(32, false) => Some(Self::I32U),
            Type::Integer(8, true) => Some(Self::I8),
            Type::Integer(16, true) => Some(Self::I16),
            Type::Integer(64, false) => Some(Self::I64U),
            Type::Binary(32) => Some(Self::F32),
            _ => None,
        }
    }

    fn of_element(element: &Type, types: &TypeContext<'_>) -> Option<Self> {
        Self::of_number(element).or_else(|| match complex_float(element, types)? {
            32 => Some(Self::Complex32),
            _ => Some(Self::Complex64),
        })
    }

    /// W13 / NC12: shared buffer targets accepted on native `extern` parameters: arrays of the
    /// ten number types of `of_number` and of `Complex<f32>` and `Complex<f64>`, `string` and
    /// `utf8string`.
    pub fn of_extern(ty: &Type, types: &TypeContext<'_>) -> Option<Self> {
        match ty {
            Type::Array(element) => Self::of_element(element, types),
            Type::String => Some(Self::String),
            Type::Utf8String => Some(Self::Utf8String),
            _ => None,
        }
    }

    /// W13 / NC12: mutable buffer targets (`[T]` and `[T..]`) accepted on native `extern`
    /// `ref mut` parameters.
    pub fn of_extern_mutable(ty: &Type, types: &TypeContext<'_>) -> Option<Self> {
        match ty {
            Type::Array(element) | Type::ArrayView(element) => Self::of_element(element, types),
            _ => None,
        }
    }

    /// NC12: the shared buffers that an `export def` takes: the portable ones, and on native
    /// targets the arrays of the ten number types of `of_number` (8-bit to 64-bit integers, `f32`
    /// and `f64`). A `Complex` array is an `extern` buffer only.
    pub fn of_export_parameter(ty: &Type) -> Option<Self> {
        Self::of(ty).or_else(|| match ty {
            Type::Array(element) => Self::of_number(element),
            _ => None,
        })
    }

    /// Whether WASM and every binding generator know the buffer (`Buffer::of`).
    pub fn portable(self) -> bool {
        matches!(
            self,
            Self::I64 | Self::F64 | Self::UByte | Self::String | Self::Utf8String
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::I64 => "i64",
            Self::F64 => "f64",
            Self::UByte => "ubyte",
            Self::I16U => "i16u",
            Self::I32 => "i32",
            Self::I32U => "i32u",
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I64U => "i64u",
            Self::F32 => "f32",
            Self::Complex32 => "complex_f32",
            Self::Complex64 => "complex_f64",
            Self::String => "string",
            Self::Utf8String => "utf8string",
        }
    }

    /// The C type of one element. A `Complex` element is two of them (`components`).
    pub fn c_element(self) -> &'static str {
        match self {
            Self::I64 => "int64_t",
            Self::F64 | Self::Complex64 => "double",
            Self::UByte | Self::Utf8String => "uint8_t",
            Self::I16U | Self::String => "uint16_t",
            Self::I32 => "int32_t",
            Self::I32U => "uint32_t",
            Self::I8 => "int8_t",
            Self::I16 => "int16_t",
            Self::I64U => "uint64_t",
            Self::F32 | Self::Complex32 => "float",
        }
    }

    /// The C numbers in one element: 2 for a `Complex` element (`re`, then `im`), 1 otherwise.
    pub fn components(self) -> usize {
        match self {
            Self::Complex32 | Self::Complex64 => 2,
            _ => 1,
        }
    }

    /// The bytes of one element.
    pub fn width(self) -> usize {
        match self {
            Self::Complex64 => 16,
            Self::I64 | Self::F64 | Self::I64U | Self::Complex32 => 8,
            Self::I32 | Self::I32U | Self::F32 => 4,
            Self::I16U | Self::I16 | Self::String => 2,
            Self::UByte | Self::I8 | Self::Utf8String => 1,
        }
    }

    /// The alignment of one element in bytes: that of its C number type.
    pub fn align(self) -> usize {
        self.width() / self.components()
    }
}

/// NC14: element types supported by `export def` strided tensor views (`ref Tensor.View<T>`) and
/// owned tensor results (`Tensor<T>`) at the native C ABI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TensorElement {
    I8,
    I16,
    I32,
    I64,
    UByte,
    I16U,
    I32U,
    I64U,
    F32,
    F64,
    Bool,
    Complex32,
    Complex64,
}

impl TensorElement {
    pub const ALL: [Self; 13] = [
        Self::I8,
        Self::I16,
        Self::I32,
        Self::I64,
        Self::UByte,
        Self::I16U,
        Self::I32U,
        Self::I64U,
        Self::F32,
        Self::F64,
        Self::Bool,
        Self::Complex32,
        Self::Complex64,
    ];

    pub fn of(ty: &Type, types: &TypeContext<'_>) -> Option<Self> {
        Some(match ty {
            Type::Integer(8, true) => Self::I8,
            Type::Integer(16, true) => Self::I16,
            Type::Integer(32, true) => Self::I32,
            Type::Integer(64, true) => Self::I64,
            Type::Integer(8, false) => Self::UByte,
            Type::Integer(16, false) => Self::I16U,
            Type::Integer(32, false) => Self::I32U,
            Type::Integer(64, false) => Self::I64U,
            Type::Binary(32) => Self::F32,
            Type::Binary(64) => Self::F64,
            Type::Bool => Self::Bool,
            _ => match complex_float(ty, types)? {
                32 => Self::Complex32,
                _ => Self::Complex64,
            },
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::UByte => "ubyte",
            Self::I16U => "i16u",
            Self::I32U => "i32u",
            Self::I64U => "i64u",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::Bool => "bool",
            Self::Complex32 => "complex_f32",
            Self::Complex64 => "complex_f64",
        }
    }

    pub fn c_element(self) -> &'static str {
        match self {
            Self::I8 => "int8_t",
            Self::I16 => "int16_t",
            Self::I32 => "int32_t",
            Self::I64 => "int64_t",
            Self::UByte | Self::Bool => "uint8_t",
            Self::I16U => "uint16_t",
            Self::I32U => "uint32_t",
            Self::I64U => "uint64_t",
            Self::F32 => "float",
            Self::F64 => "double",
            Self::Complex32 => "tsuzuri_complex_f32",
            Self::Complex64 => "tsuzuri_complex_f64",
        }
    }

    pub fn width(self) -> usize {
        match self {
            Self::Complex64 => 16,
            Self::I64 | Self::I64U | Self::F64 | Self::Complex32 => 8,
            Self::I32 | Self::I32U | Self::F32 => 4,
            Self::I16 | Self::I16U => 2,
            Self::I8 | Self::UByte | Self::Bool => 1,
        }
    }

    pub fn align(self) -> usize {
        match self {
            Self::Complex64 | Self::I64 | Self::I64U | Self::F64 => 8,
            Self::Complex32 | Self::I32 | Self::I32U | Self::F32 => 4,
            Self::I16 | Self::I16U => 2,
            Self::I8 | Self::UByte | Self::Bool => 1,
        }
    }
}

/// NC14: whether `ty` is `std::Tensor.Tensor`, `std::Tensor.View`, or `std::Tensor.Mut`.
pub fn any_tensor(ty: &Type, types: &TypeContext<'_>) -> bool {
    let Type::Record(id, _) = ty else {
        return false;
    };
    types.records[*id].origin == crate::check::ModuleOrigin::Std
        && matches!(
            types.records[*id].name.as_str(),
            "Tensor.Tensor" | "Tensor.View" | "Tensor.Mut"
        )
}

/// NC14: returns the element kind when `ty` is an owned `Tensor<T>` supported at the C ABI.
pub fn tensor_owned(ty: &Type, types: &TypeContext<'_>) -> Option<TensorElement> {
    let Type::Record(id, arguments) = ty else {
        return None;
    };
    let record = &types.records[*id];
    if record.origin != crate::check::ModuleOrigin::Std || record.name != "Tensor.Tensor" {
        return None;
    }
    match arguments.as_ref() {
        [element] => TensorElement::of(element, types),
        _ => None,
    }
}

/// NC14: returns the element kind when `ty` is a borrowed `ref Tensor.View<T>` supported at the C ABI.
pub fn tensor_view(ty: &Type, types: &TypeContext<'_>) -> Option<TensorElement> {
    let Type::Reference(inner, false) = ty else {
        return None;
    };
    let Type::Record(id, arguments) = inner.as_ref() else {
        return None;
    };
    let record = &types.records[*id];
    if record.origin != crate::check::ModuleOrigin::Std || record.name != "Tensor.View" {
        return None;
    }
    match arguments.as_ref() {
        [element] => TensorElement::of(element, types),
        _ => None,
    }
}

/// NC14: whether an `export def` signature uses `ref Tensor.View<T>` or `Tensor<T>`.
pub fn uses_tensor_abi(parameters: &[Type], result: &Type, types: &TypeContext<'_>) -> bool {
    parameters.iter().any(|ty| tensor_view(ty, types).is_some())
        || tensor_owned(result, types).is_some()
}

pub fn scalar_record(ty: &Type, types: &TypeContext<'_>) -> bool {
    fn valid(ty: &Type, types: &TypeContext<'_>, depth: usize) -> bool {
        if ty.exportable() {
            return true;
        }
        // A16 Phase 2: a C array field `T name[N]` of scalars. ISO C has no zero-length
        // arrays, so `[T; 0]` stays inside Tsuzuri.
        if let Type::FixedArray(element, _) = ty {
            return element.exportable() && ty.fixed_length().is_some_and(|length| length > 0);
        }
        let Type::Record(id, arguments) = ty else {
            return false;
        };
        if depth >= crate::syntax::MAX_NESTING {
            return false;
        }
        // A Drop record carries a hidden live flag and owns a resource, not plain data.
        // A `@c_layout` record uses exact C layout and cannot sit inside an unmarked normalized record (W21).
        // `ExternAddr` is an opaque verified non-zero address wrapper, not a plain C struct (NS07).
        if types.records[*id].user_drop
            || types.records[*id].c_layout.is_some()
            || types.records[*id].packed.is_some()
            || types.records[*id].newtype.is_some()
            || types.records[*id].com_methods_for.is_some()
            || extern_addr(ty, types)
            || any_tensor(ty, types)
        {
            return false;
        }
        let names: BTreeSet<_> = types.records[*id]
            .fields
            .iter()
            .map(|(name, _)| field_name(name))
            .collect();
        names.len() == types.records[*id].fields.len()
            && types
                .record_fields(*id, arguments)
                .iter()
                .all(|field| valid(field, types, depth + 1))
    }
    matches!(ty, Type::Record(..)) && valid(ty, types, 0)
}

/// W21: exact-width scalar number types allowed as `@c_layout` fields (not `bool`).
pub fn c_layout_number(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Integer(8 | 16 | 32 | 64, _) | Type::Binary(32 | 64)
    )
}

/// W21: whether `ty` is a validated `@c_layout` record.
pub fn c_layout_record(ty: &Type, types: &TypeContext<'_>) -> bool {
    let Type::Record(id, arguments) = ty else {
        return false;
    };
    let record = &types.records[*id];
    arguments.is_empty()
        && record.c_layout.is_some()
        && !record.user_drop
        && !record.fields.is_empty()
}

/// W21: whether `ty` is either a normalized scalar record or a `@c_layout` record.
pub fn host_record(ty: &Type, types: &TypeContext<'_>) -> bool {
    scalar_record(ty, types) || c_layout_record(ty, types)
}

/// W21: whether a `@c_layout` record contains any pointer-width field (`Handle`, `Maybe<H>`,
/// `FnPtr`, `ref ZString`, `ref ZUtf8String`, or `Maybe` of one) that is native-only on WASM.
pub fn c_layout_has_pointer_field(ty: &Type, types: &TypeContext<'_>) -> bool {
    fn visit(ty: &Type, types: &TypeContext<'_>, depth: usize) -> bool {
        if depth >= crate::syntax::MAX_NESTING {
            return false;
        }
        let Type::Record(id, arguments) = ty else {
            return false;
        };
        if types.records[*id].c_layout.is_none() {
            return false;
        }
        types
            .record_fields(*id, arguments)
            .iter()
            .any(|field| match field {
                Type::Handle(..) | Type::FnPtr(_) => true,
                Type::Reference(inner, false) if any_zstring(inner, types) => true,
                Type::Record(..) => visit(field, types, depth + 1),
                _ => matches!(
                    nullable(field, types),
                    Some(
                        Nullable::Handle(_)
                            | Nullable::BorrowedZString(_)
                            | Nullable::BorrowedZUtf8String(_)
                    )
                ),
            })
    }
    visit(ty, types, 0)
}

/// W21 Phase 2 / M06 Phase 2: whether a `@c_layout` record contains a borrowed `ZString` or
/// `ZUtf8String` field (directly or inside `Maybe`).
pub fn c_layout_has_zstring_field(ty: &Type, types: &TypeContext<'_>) -> bool {
    fn visit(ty: &Type, types: &TypeContext<'_>, depth: usize) -> bool {
        if depth >= crate::syntax::MAX_NESTING {
            return false;
        }
        let Type::Record(id, arguments) = ty else {
            return false;
        };
        if types.records[*id].c_layout.is_none() {
            return false;
        }
        types
            .record_fields(*id, arguments)
            .iter()
            .any(|field| match field {
                Type::Reference(inner, false) if any_zstring(inner, types) => true,
                Type::Record(..) => visit(field, types, depth + 1),
                _ => matches!(
                    nullable(field, types),
                    Some(Nullable::BorrowedZString(_) | Nullable::BorrowedZUtf8String(_))
                ),
            })
    }
    visit(ty, types, 0)
}

/// W21 Phase 2: whether a `@c_layout` record holds any input-only field (`FnPtr` or borrowed `ZString`).
pub fn c_layout_input_only(ty: &Type, types: &TypeContext<'_>) -> bool {
    c_layout_has_zstring_field(ty, types) || reaches_fnptr(ty, types)
}

/// W21: whether a record can appear in bidirectional ABI positions (export, extern result, extern `ref mut`).
pub fn host_record_bidirectional(ty: &Type, types: &TypeContext<'_>) -> bool {
    scalar_record(ty, types) || (c_layout_record(ty, types) && !c_layout_input_only(ty, types))
}

/// W21: if `ty` (or the inner record of `ref R` / `ref mut R` / `Maybe<ref R>`) is an unmarked record
/// containing a `@c_layout` record field, returns `(outer_name, field_name, inner_name)`.
pub fn plain_record_contains_c_layout(
    ty: &Type,
    types: &TypeContext<'_>,
) -> Option<(String, String, String)> {
    fn find(ty: &Type, types: &TypeContext<'_>, depth: usize) -> Option<(String, String, String)> {
        if depth >= crate::syntax::MAX_NESTING {
            return None;
        }
        let Type::Record(id, arguments) = ty else {
            return None;
        };
        let record = &types.records[*id];
        if record.c_layout.is_some() {
            return None;
        }
        for ((fname, _), fty) in record
            .fields
            .iter()
            .zip(types.record_fields(*id, arguments))
        {
            if let Type::Record(inner_id, _) = &fty {
                if types.records[*inner_id].c_layout.is_some() {
                    let outer = record
                        .name
                        .rsplit('.')
                        .next()
                        .unwrap_or(&record.name)
                        .to_owned();
                    let inner = types.records[*inner_id]
                        .name
                        .rsplit('.')
                        .next()
                        .unwrap_or(&types.records[*inner_id].name)
                        .to_owned();
                    return Some((outer, fname.clone(), inner));
                }
                if let Some(found) = find(&fty, types, depth + 1) {
                    return Some(found);
                }
            }
        }
        None
    }
    let candidate = match ty {
        Type::Reference(inner, _) => inner.as_ref(),
        _ => match std_maybe_payload(ty, types) {
            Some(Type::Reference(inner, _)) => inner.as_ref(),
            _ => ty,
        },
    };
    find(candidate, types, 0)
}

/// W24 (Phase 1 & Phase 2): validates that `ty` is a record allowed as the target of `extern view`.
/// Phase 1 accepts non-empty `scalar_record`s whose leaves are 32/64-bit numbers (`i32`, `i32u`,
/// `i64`, `i64u`, `f32`, `f64`), and Phase 2 additionally accepts bidirectional `@c_layout` records
/// (exact-width numbers, fixed arrays, nested `@c_layout` records, `copy` handles, `Maybe<Handle>`,
/// without `FnPtr` or borrowed `ZString` fields).
pub fn view_record(ty: &Type, types: &TypeContext<'_>, view_name: &str) -> Result<(), String> {
    fn check_plain_leaves(
        ty: &Type,
        types: &TypeContext<'_>,
        record_name: &str,
        view_name: &str,
        depth: usize,
    ) -> Result<(), String> {
        if depth >= crate::syntax::MAX_NESTING {
            return Err(format!(
                "extern view '{view_name}' copies the record '{record_name}', which exceeds the maximum record nesting"
            ));
        }
        let Type::Record(id, arguments) = ty else {
            return Err(format!("extern view '{view_name}' must copy a record type"));
        };
        // M23/M04/W25: an `ObjC.Weak` or `ObjC.Block` owns runtime-allocated state freed on drop,
        // and `Com.Iid` stands for a compiler-checked static IID constant.
        if ty.objc_weak_target(types).is_some()
            || ty.is_objc_block(types)
            || ty.com_iid_target(types).is_some()
        {
            return Err(format!(
                "extern view '{view_name}' cannot copy '{record_name}': it holds an Objective-C weak reference, Block, or COM IID"
            ));
        }
        let rec = &types.records[*id];
        if rec.fields.is_empty() {
            return Err(format!(
                "extern view '{view_name}' copies the empty record '{record_name}'; a view record must have at least one field"
            ));
        }
        for ((fname, _), fty) in rec.fields.iter().zip(types.record_fields(*id, arguments)) {
            let leaf = match &fty {
                Type::FixedArray(element, _) => element.as_ref(),
                other => other,
            };
            match leaf {
                Type::Integer(32 | 64, _) | Type::Binary(32 | 64) => {}
                Type::Record(..) => {
                    check_plain_leaves(leaf, types, record_name, view_name, depth + 1)?;
                }
                _ => {
                    let shown = leaf.display(types);
                    return Err(format!(
                        "extern view '{view_name}' copies the record '{record_name}', whose field '{fname}' is {shown}; the record ABI widens it, so its layout differs from C; use 32-bit or 64-bit fields or declare '{record_name}' with '@c_layout'"
                    ));
                }
            }
        }
        Ok(())
    }

    let Type::Record(id, _) = ty else {
        return Err(format!("extern view '{view_name}' must copy a record type"));
    };
    if extern_addr(ty, types) {
        return Err(format!(
            "extern view '{view_name}' copies the record 'ExternAddr', which is an opaque address rather than a C struct"
        ));
    }
    if any_zstring(ty, types) {
        let short = types.records[*id]
            .name
            .rsplit('.')
            .next()
            .unwrap_or(&types.records[*id].name);
        return Err(format!(
            "extern view '{view_name}' copies the record '{short}', which is an opaque NUL-terminated string rather than a C struct"
        ));
    }
    let rec = &types.records[*id];
    let short = rec.name.rsplit('.').next().unwrap_or(&rec.name);
    if let Some(packed) = &rec.packed {
        return Err(format!(
            "extern view '{view_name}' copies '@packed({})' record '{short}'; pass its backing '{}' integer explicitly at the host boundary",
            packed.backing.name(),
            packed.backing.name()
        ));
    }
    if rec.newtype.is_some() {
        return Err(format!(
            "extern view '{view_name}' copies '@newtype' '{short}'; pass its underlying value explicitly at the host boundary"
        ));
    }
    if rec.c_layout.is_some() {
        if c_layout_input_only(ty, types) {
            return Err(format!(
                "extern view '{view_name}' copies '@c_layout' record '{short}', which holds a FnPtr or borrowed ZString field; extern views only copy data and handle fields"
            ));
        }
        if c_layout_record(ty, types) {
            return Ok(());
        }
        return Err(format!(
            "extern view '{view_name}' copies invalid '@c_layout' record '{short}'"
        ));
    }
    if !scalar_record(ty, types) {
        if let Some((_, fname, inner)) = plain_record_contains_c_layout(ty, types) {
            return Err(format!(
                "extern view '{view_name}' copies the record '{short}', whose field '{fname}' is the '@c_layout' record '{inner}'; declare '{short}' with '@c_layout'"
            ));
        }
        return Err(format!(
            "extern view '{view_name}' copies the record '{short}', which is not a C-compatible record; use 32-bit or 64-bit scalar fields or declare '{short}' with '@c_layout'"
        ));
    }
    check_plain_leaves(ty, types, short, view_name, 0)
}

pub fn parameter(ty: &Type, types: &TypeContext<'_>) -> bool {
    abi_scalar(ty)
        || host_record_bidirectional(ty, types)
        || matches!(ty, Type::Reference(inner, false) if Buffer::of_export_parameter(inner).is_some() || host_record_bidirectional(inner, types))
        || matches!(
            nullable(ty, types),
            Some(Nullable::Handle(_) | Nullable::BorrowedHandle(_))
        )
        || matches!(
            nullable(ty, types),
            Some(Nullable::BorrowedRecord(inner)) if host_record_bidirectional(inner, types)
        )
}

/// NC14: parameter types supported on `export def` (everything in `parameter` plus `ref Tensor.View<T>`).
pub fn export_parameter(ty: &Type, types: &TypeContext<'_>) -> bool {
    parameter(ty, types) || tensor_view(ty, types).is_some()
}

pub fn result(ty: &Type, types: &TypeContext<'_>) -> bool {
    ty.exportable()
        || is_handle(ty)
        || *ty == Type::Unit
        || Buffer::of(ty).is_some()
        || host_record_bidirectional(ty, types)
        || matches!(nullable(ty, types), Some(Nullable::Handle(_)))
}

/// NC14: result types supported on `export def` (everything in `result` plus owned `Tensor<T>`).
pub fn export_result(ty: &Type, types: &TypeContext<'_>) -> bool {
    result(ty, types) || tensor_owned(ty, types).is_some()
}

/// Whether `ty` is an `extern type` handle.
pub fn is_handle(ty: &Type) -> bool {
    matches!(ty, Type::Handle(..))
}

/// A parameter the C ABI passes as one machine scalar: a number, a bool, an
/// extern handle, or a shared reference to one (which passes the handle itself).
/// Unlike `Type::exportable`, this is not a valid record field.
pub fn abi_scalar(ty: &Type) -> bool {
    ty.exportable()
        || is_handle(ty)
        || matches!(ty, Type::Reference(inner, false) if is_handle(inner))
}

/// Returns the payload `P` when `ty` is `std::Maybe<P>`.
pub fn std_maybe_payload<'a>(ty: &'a Type, types: &TypeContext<'_>) -> Option<&'a Type> {
    let Type::Union(id, arguments) = ty else {
        return None;
    };
    let union = &types.unions[*id];
    (union.origin == crate::check::ModuleOrigin::Std && union.name == "Maybe.Maybe")
        .then(|| &arguments[0])
}

/// M05: the `R` of `Result<R, ObjC.Exception>`, the result that declares an Objective-C exception
/// boundary. `None` for any other type, a `Result` with another error type included.
pub fn objc_boundary_payload<'a>(ty: &'a Type, types: &TypeContext<'_>) -> Option<&'a Type> {
    let Type::Union(id, arguments) = ty else {
        return None;
    };
    let union = &types.unions[*id];
    match &**arguments {
        [payload, Type::Handle(error, _)]
            if union.origin == crate::check::ModuleOrigin::Std
                && union.name == "Result.Result"
                && &**error == crate::syntax::OBJC_EXCEPTION =>
        {
            Some(payload)
        }
        _ => None,
    }
}

/// W20: whether `ty` is the standard `ZString` opaque record.
pub fn zstring(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(
        ty,
        Type::Record(id, args)
            if args.is_empty()
                && types.records[*id].origin == crate::check::ModuleOrigin::Std
                && types.records[*id].name == "ZString.ZString"
    )
}

/// M06 Phase 2: whether `ty` is the standard `ZUtf8String` opaque record.
pub fn zutf8string(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(
        ty,
        Type::Record(id, args)
            if args.is_empty()
                && types.records[*id].origin == crate::check::ModuleOrigin::Std
                && types.records[*id].name == "ZUtf8String.ZUtf8String"
    )
}

/// Whether `ty` is either `ZString` or `ZUtf8String`.
pub fn any_zstring(ty: &Type, types: &TypeContext<'_>) -> bool {
    zstring(ty, types) || zutf8string(ty, types)
}

/// NS07: whether `ty` is the standard `ExternAddr` non-zero address opaque record.
pub fn extern_addr(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(
        ty,
        Type::Record(id, args)
            if args.is_empty()
                && types.records[*id].origin == crate::check::ModuleOrigin::Std
                && types.records[*id].name == "ExternAddr.ExternAddr"
    )
}

/// M01/M04: whether `ty` holds an Objective-C type anywhere: an object (an `extern class`,
/// `extern protocol`, or `ObjC.Object`), `ObjC.Class`, `ObjC.Sel`, or `ObjC.Block<F>`, also inside
/// a function or `FnPtr` type.
pub fn reaches_objc(ty: &Type, types: &TypeContext<'_>) -> bool {
    let objc = |part: &Type| {
        part.is_objc_object() || part.is_objc_runtime_handle() || part.is_objc_block(types)
    };
    match ty {
        Type::Function(parameters, result) => {
            parameters.iter().any(|ty| reaches_objc(ty, types)) || reaches_objc(result, types)
        }
        Type::FnPtr(inner) => reaches_objc(inner, types),
        Type::Reference(inner, _) => reaches_objc(inner, types),
        _ => types.reaches(ty, objc),
    }
}

/// M01: `ObjC.Class` or `ObjC.Sel`, a shared borrow of one, or a `Maybe` of either: the forms
/// that an extern function and a static callback take and that an extern function returns.
fn objc_runtime_value(ty: &Type, types: &TypeContext<'_>) -> bool {
    let plain = |ty: &Type| {
        ty.is_objc_runtime_handle()
            || matches!(ty, Type::Reference(inner, false) if inner.is_objc_runtime_handle())
    };
    plain(ty) || std_maybe_payload(ty, types).is_some_and(plain)
}

/// M23: whether `ty` is `ref mut Maybe<C>` with `C` an Objective-C object type: an object
/// out-parameter (C's `C * __autoreleasing *`), which an `extern def` and a member pass by
/// writeback.
pub fn objc_out_parameter(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(ty, Type::Reference(inner, true)
        if std_maybe_payload(inner, types).is_some_and(Type::is_objc_object))
}

/// M01: how an `extern def` signature misuses an Objective-C type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjcMisuse {
    /// An owned object as an argument: the host borrows its arguments (`ref C`).
    OwnedArgument,
    /// M23: `ref mut C`, an in-out object that may not be nil: an out-parameter is
    /// `ref mut Maybe<C>`.
    InoutObject,
    /// A position that takes no Objective-C type.
    Position,
}

/// M01 spec 3: the first misuse of an Objective-C type in the signature of an `extern def`.
/// An object is an argument as `ref C` or `Maybe<ref C>` (+0), or as the out-parameter
/// `ref mut Maybe<C>` (M23), and a result as `C` or `Maybe<C>`; `ObjC.Class` and `ObjC.Sel` are
/// also arguments of a static callback. `ref mut Maybe<ref C>` is left to the rule of `Maybe` at
/// the C ABI (`abi_nullable_payload`), as for any other payload that is not a handle.
pub fn objc_extern_misuse(
    parameters: &[Type],
    result: &Type,
    types: &TypeContext<'_>,
) -> Option<ObjcMisuse> {
    let borrowed_object = |ty: &Type| matches!(ty, Type::Reference(inner, false) if inner.is_objc_object() || inner.is_objc_block(types));
    for parameter in parameters {
        if !reaches_objc(parameter, types) {
            continue;
        }
        if let Type::Function(callback_parameters, callback_result) = parameter {
            if reaches_objc(callback_result, types)
                || callback_parameters
                    .iter()
                    .any(|ty| reaches_objc(ty, types) && !objc_runtime_value(ty, types))
            {
                return Some(ObjcMisuse::Position);
            }
            continue;
        }
        if let Type::Reference(inner, true) = parameter {
            // M05: what the host writes to an out-parameter is no exception that a boundary
            // caught.
            if std_maybe_payload(inner, types).is_some_and(objc_exception) {
                return Some(ObjcMisuse::Position);
            }
            if objc_out_parameter(parameter, types)
                || std_maybe_payload(inner, types)
                    .is_some_and(|p| matches!(p, Type::Reference(i, false) if i.is_objc_object()))
            {
                continue;
            }
            if inner.is_objc_object() {
                return Some(ObjcMisuse::InoutObject);
            }
        }
        let payload = std_maybe_payload(parameter, types).unwrap_or(parameter);
        if borrowed_object(payload) || objc_runtime_value(parameter, types) {
            continue;
        }
        return Some(
            if payload.is_objc_object() || payload.is_objc_block(types) {
                ObjcMisuse::OwnedArgument
            } else {
                ObjcMisuse::Position
            },
        );
    }
    if reaches_objc(result, types) {
        let payload = std_maybe_payload(result, types).unwrap_or(result);
        // M05: only a boundary makes an `ObjC.Exception`; a host's return value is no exception.
        if (!payload.is_objc_object()
            && !payload.is_objc_runtime_handle()
            && !payload.is_objc_block(types))
            || objc_exception(payload)
        {
            return Some(ObjcMisuse::Position);
        }
    }
    None
}

/// M05: whether `ty` is `ObjC.Exception`, the object that an exception boundary caught.
pub fn objc_exception(ty: &Type) -> bool {
    matches!(ty, Type::Handle(name, _) if &**name == crate::syntax::OBJC_EXCEPTION)
}

/// M01: whether `ty` is an Objective-C object or a `Maybe` of one: the results that
/// `@returns_retained` applies to and that a data symbol reads with a retain.
pub fn objc_object_result(ty: &Type, types: &TypeContext<'_>) -> bool {
    std_maybe_payload(ty, types).unwrap_or(ty).is_objc_object()
}

/// M04 Phase 2: whether `ty` is `ObjC.Block<F>` or `Maybe<ObjC.Block<F>>`: an extern/member
/// result retained with `objc_retainBlock` unless `@returns_retained` is present.
pub fn objc_block_result(ty: &Type, types: &TypeContext<'_>) -> bool {
    std_maybe_payload(ty, types)
        .unwrap_or(ty)
        .is_objc_block(types)
}

/// M04 spec 5: whether `ty` is allowed as a parameter of `F` inside `ObjC.Block<F>`.
pub fn objc_block_parameter(ty: &Type, types: &TypeContext<'_>) -> bool {
    if let Some(payload) = std_maybe_payload(ty, types) {
        return match payload {
            Type::Handle(_, kind) => !kind.objc() && !kind.interface(),
            Type::Reference(inner, false) => {
                (matches!(inner.as_ref(), Type::Handle(_, kind) if !kind.objc() && !kind.interface()))
                    || (inner.is_objc_object() && !objc_exception(inner))
                    || inner.is_objc_block(types)
            }
            _ => false,
        };
    }
    match ty {
        Type::Bool | Type::Integer(8 | 16 | 32 | 64, _) | Type::Binary(32 | 64) => true,
        _ if ty.is_objc_runtime_handle() => true,
        Type::Handle(_, kind) => !kind.objc() && !kind.interface(),
        Type::Reference(inner, false) => {
            (matches!(inner.as_ref(), Type::Handle(_, kind) if !kind.objc() && !kind.interface()))
                || (inner.is_objc_object() && !objc_exception(inner))
                || inner.is_objc_block(types)
        }
        Type::Reference(inner, true) => matches!(
            inner.as_ref(),
            Type::Bool | Type::Integer(8 | 16 | 32 | 64, _) | Type::Binary(32 | 64)
        ),
        _ => false,
    }
}

/// W25: whether `ty` reaches any COM interface (`extern interface` or `Com.IUnknown`) or `Com.Iid<I>`,
/// including through references, functions or `FnPtr`.
pub fn reaches_com(ty: &Type, types: &TypeContext<'_>) -> bool {
    let com = |part: &Type| part.is_com_interface() || part.com_iid_target(types).is_some();
    match ty {
        Type::Function(parameters, result) => {
            parameters.iter().any(|ty| reaches_com(ty, types)) || reaches_com(result, types)
        }
        Type::FnPtr(inner) | Type::Reference(inner, _) => reaches_com(inner, types),
        _ => {
            com(ty)
                || types.reaches(ty, com)
                || match ty {
                    Type::Record(_, args) | Type::Union(_, args) => {
                        args.iter().any(|arg| reaches_com(arg, types))
                    }
                    _ => false,
                }
        }
    }
}

/// W25: inspects `Result<Ok, i32>` for COM `[out]` return conventions (`Result<J, i32>`,
/// `Result<Maybe<J>, i32>`, and Phase 2's `Result<ZString, i32>`), returning `(kind, Some(J))`
/// for interface out-results and `(ZString, None)` for `CoTaskMemAlloc` out-strings.
pub fn com_out_result<'a>(
    ty: &'a Type,
    types: &TypeContext<'_>,
) -> Option<(crate::com::ComOutKind, Option<&'a Type>)> {
    let Type::Union(id, arguments) = ty else {
        return None;
    };
    let union = &types.unions[*id];
    if union.origin != crate::check::ModuleOrigin::Std || union.name != "Result.Result" {
        return None;
    }
    let [ok, Type::Integer(32, true)] = &**arguments else {
        return None;
    };
    if ok.is_com_interface() {
        return Some((crate::com::ComOutKind::Interface, Some(ok)));
    }
    if let Some(inner) = std_maybe_payload(ok, types)
        && inner.is_com_interface()
    {
        return Some((crate::com::ComOutKind::NullableInterface, Some(inner)));
    }
    if zstring(ok, types) {
        return Some((crate::com::ComOutKind::ZString, None));
    }
    None
}

/// W25: how an `extern def` or COM interface method misuses a COM interface or `Com.Iid<I>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComMisuse {
    /// Owned `J` or `Maybe<J>` passed as an argument (`com_owned_interface_argument`).
    OwnedArgument,
    /// `J` or `Maybe<J>` returned directly without `Result<..., i32>` (`com_interface_result`).
    DirectResult,
    /// `Com.Iid<T>` instantiated with a non-interface `T` (`com_target_not_interface`).
    TargetNotInterface,
    /// `Com.Iid<I>` where the signature does not return `Result<I, i32>` / `Result<Maybe<I>, i32>`,
    /// or `Com.Iid` placed in a borrow/result/compound position (`com_iid_mismatch`).
    IidMismatch,
    /// Any other disallowed position (`ref mut J`, callback, `FnPtr`, etc.).
    Position,
}

/// W25 specs 3, 4, 6, 8: validates COM interface and `Com.Iid<I>` positions in an `extern def`
/// or `extern interface` method signature, returning the COM `[out]` return kind when present.
pub fn com_extern_signature(
    parameters: &[Type],
    result: &Type,
    types: &TypeContext<'_>,
) -> Result<Option<crate::com::ComOutKind>, ComMisuse> {
    let out = com_out_result(result, types);
    let expected_iid_iface = out.and_then(|(_, iface)| iface);
    for parameter in parameters {
        if let Some(target) = parameter.com_iid_target(types) {
            if !target.is_com_interface() {
                return Err(ComMisuse::TargetNotInterface);
            }
            if expected_iid_iface != Some(target) {
                return Err(ComMisuse::IidMismatch);
            }
            continue;
        }
        if !reaches_com(parameter, types) {
            continue;
        }
        // W26: callbacks and `FnPtr` values may carry borrowed COM interfaces and COM out-results.
        if (matches!(parameter, Type::Function(..)) && callback(parameter, types))
            || (matches!(parameter, Type::FnPtr(_)) && fnptr(parameter, types))
        {
            continue;
        }
        let payload = std_maybe_payload(parameter, types).unwrap_or(parameter);
        if matches!(payload, Type::Reference(inner, false) if inner.is_com_interface()) {
            continue;
        }
        if payload.is_com_interface() {
            return Err(ComMisuse::OwnedArgument);
        }
        if let Type::Reference(inner, _) = payload
            && let Some(target) = inner.com_iid_target(types)
        {
            return Err(if target.is_com_interface() {
                ComMisuse::IidMismatch
            } else {
                ComMisuse::TargetNotInterface
            });
        }
        return Err(ComMisuse::Position);
    }
    if let Some((kind, _)) = out {
        return Ok(Some(kind));
    }
    if reaches_com(result, types) {
        if let Some(target) = result.com_iid_target(types) {
            return Err(if target.is_com_interface() {
                ComMisuse::IidMismatch
            } else {
                ComMisuse::TargetNotInterface
            });
        }
        let payload = std_maybe_payload(result, types).unwrap_or(result);
        if payload.is_com_interface() {
            return Err(ComMisuse::DirectResult);
        }
        return Err(ComMisuse::Position);
    }
    Ok(None)
}

/// W25 specs 3, 8, 9: what is wrong with the declared signature of an `extern interface` method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComMethodError {
    Com(ComMisuse),
    Objc(ObjcMisuse),
    /// Unmarked record, input-only `@c_layout` record, or buffer returned from a COM method.
    RecordOrBufferResult,
    /// Unsupported parameter or result type.
    Unsupported,
}

/// W25 specs 3, 8, 9: validates the explicit parameters (after implicit `ref Self`) and result
/// of an `extern interface` method.
pub fn com_method_types(
    parameters: &[Type],
    result: &Type,
    types: &TypeContext<'_>,
) -> Result<Option<crate::com::ComOutKind>, ComMethodError> {
    if let Some(misuse) = objc_extern_misuse(parameters, result, types) {
        return Err(ComMethodError::Objc(misuse));
    }
    let com_out = com_extern_signature(parameters, result, types).map_err(ComMethodError::Com)?;
    let alone = matches!(parameters, [Type::Unit]);
    for parameter in parameters {
        let allowed = match parameter {
            Type::Unit => alone,
            Type::Function(..) => callback(parameter, types),
            Type::FnPtr(_) => fnptr(parameter, types),
            _ => extern_parameter(parameter, types),
        };
        if !allowed || has_invalid_extern_maybe(std::slice::from_ref(parameter), &Type::Unit, types)
        {
            return Err(ComMethodError::Unsupported);
        }
    }
    if com_out.is_some() {
        return Ok(com_out);
    }
    if matches!(result, Type::Record(..)) || Buffer::of(result).is_some() {
        if c_layout_record(result, types) && !c_layout_input_only(result, types) {
            return Ok(None);
        }
        return Err(ComMethodError::RecordOrBufferResult);
    }
    let allowed_result = result.exportable()
        || *result == Type::Unit
        || (is_handle(result) && !result.is_com_interface() && !result.is_objc_object())
        || matches!(
            nullable(result, types),
            Some(Nullable::Handle(h)) if !h.is_com_interface() && !h.is_objc_object()
        );
    if !allowed_result {
        return Err(ComMethodError::Unsupported);
    }
    Ok(None)
}

/// M04 spec 5: whether `(parameters, result)` is a valid function signature `F` for `ObjC.Block<F>`.
pub fn objc_block_signature(
    parameters: &crate::check::FunctionParameters,
    result: &Type,
    types: &TypeContext<'_>,
) -> bool {
    if parameters.pure {
        return false;
    }
    let valid_params = matches!(parameters.as_slice(), [Type::Unit])
        || (!parameters.is_empty()
            && parameters
                .iter()
                .all(|param| objc_block_parameter(param, types)));
    let valid_result = matches!(
        result,
        Type::Unit | Type::Bool | Type::Integer(8 | 16 | 32 | 64, _) | Type::Binary(32 | 64)
    );
    valid_params && valid_result
}

/// M02 spec 5: what is wrong with the type of a member of an `extern class`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjcMemberError {
    /// An owned object as an argument (the receiver of `init` aside).
    OwnedArgument,
    /// M23: `ref mut C` instead of the out-parameter `ref mut Maybe<C>`.
    InoutObject,
    /// An Objective-C type in a position that takes none (M01 spec 3).
    Position,
    /// A type that a message cannot carry: a record without `@c_layout` by value (as a parameter
    /// or a result), a buffer result, a wide number, or any other aggregate.
    Type,
}

/// M02 spec 5: checks the parameters after the receiver and the result of a member. A parameter
/// is what an `extern def` takes (scalars, handles, `ref` and `ref mut` of records and scalars,
/// buffers, callbacks, `FnPtr`) or a `@c_layout` record by value; a record without `@c_layout`
/// by value is refused instead of passed as a pointer. A result is a scalar, `unit`, an object,
/// a handle, a `Maybe` of those, or a `@c_layout` record by value.
pub fn objc_member_types(
    parameters: &[Type],
    result: &Type,
    types: &TypeContext<'_>,
) -> Result<(), ObjcMemberError> {
    match objc_extern_misuse(parameters, result, types) {
        Some(ObjcMisuse::OwnedArgument) => return Err(ObjcMemberError::OwnedArgument),
        Some(ObjcMisuse::InoutObject) => return Err(ObjcMemberError::InoutObject),
        Some(ObjcMisuse::Position) => return Err(ObjcMemberError::Position),
        None => {}
    }
    let alone = matches!(parameters, [Type::Unit]);
    for parameter in parameters {
        let allowed = match parameter {
            Type::Unit => alone,
            Type::Function(..) => callback(parameter, types),
            Type::FnPtr(_) => fnptr(parameter, types),
            Type::Record(..) => c_layout_record(parameter, types),
            _ => extern_parameter(parameter, types),
        };
        if !allowed || has_invalid_extern_maybe(std::slice::from_ref(parameter), &Type::Unit, types)
        {
            return Err(ObjcMemberError::Type);
        }
    }
    let scalar = result.exportable()
        || *result == Type::Unit
        || is_handle(result)
        || result.is_objc_block(types)
        || matches!(
            nullable(result, types),
            Some(Nullable::Handle(_) | Nullable::OwnedBlock(_))
        );
    if !scalar && !c_layout_record(result, types) {
        return Err(ObjcMemberError::Type);
    }
    Ok(())
}

/// M03 specs 2 and Phase 2 / M04 Phase 2: whether `ty` may appear as an explicit parameter
/// (after `self` and the `tz_state` token) of a method on an `extern class export`.
pub fn objc_imp_parameter(ty: &Type, types: &TypeContext<'_>) -> bool {
    if let Some(Type::Reference(inner, false)) = std_maybe_payload(ty, types) {
        return (inner.is_objc_object() && !objc_exception(inner)) || inner.is_objc_block(types);
    }
    match ty {
        Type::Bool | Type::Integer(8 | 16 | 32 | 64, _) | Type::Binary(32 | 64) => true,
        _ if ty.is_objc_runtime_handle() => true,
        Type::Reference(inner, false) => {
            (inner.is_objc_object() && !objc_exception(inner)) || inner.is_objc_block(types)
        }
        Type::Reference(inner, true) => matches!(
            inner.as_ref(),
            Type::Bool | Type::Integer(8 | 16 | 32 | 64, _) | Type::Binary(32 | 64)
        ),
        Type::Record(..) => c_layout_record(ty, types) && !c_layout_input_only(ty, types),
        _ => false,
    }
}

/// M03 specs 2 and Phase 2: whether `ty` may appear as the result of a method on an
/// `extern class export`.
pub fn objc_imp_result(ty: &Type, types: &TypeContext<'_>) -> bool {
    if let Some(payload) = std_maybe_payload(ty, types) {
        return payload.is_objc_object() && !objc_exception(payload);
    }
    match ty {
        Type::Unit | Type::Bool | Type::Integer(8 | 16 | 32 | 64, _) | Type::Binary(32 | 64) => {
            true
        }
        _ if ty.is_objc_runtime_handle() => true,
        _ if ty.is_objc_object() => !objc_exception(ty),
        Type::Record(..) => c_layout_record(ty, types) && !c_layout_has_zstring_field(ty, types),
        _ => false,
    }
}

/// M02 spec 2: the C arguments that the parameters after the receiver lower to: none for `unit`,
/// a pointer and a length for a buffer, one for anything else.
pub fn objc_c_arguments(parameters: &[Type], types: &TypeContext<'_>) -> usize {
    parameters
        .iter()
        .map(|parameter| match parameter {
            Type::Unit => 0,
            _ if extern_buffer_parameter(parameter, types).is_some()
                || c_layout_array_buffer(parameter, types).is_some() =>
            {
                2
            }
            _ => 1,
        })
        .sum()
}

/// M06: whether `ty` is allowed as the read result `T` of `extern "sym" view def f :: unit -> T`.
pub fn data_symbol_read_type(ty: &Type, types: &TypeContext<'_>, name: &str) -> bool {
    match ty {
        Type::Integer(8 | 16 | 32 | 64, _) | Type::Binary(32 | 64) => true,
        Type::Handle(_, crate::syntax::HandleKind::Copy) => true,
        // M01: an Objective-C object is read with a retain, so the value owns a reference.
        Type::Handle(_, kind) if kind.objc() => true,
        Type::Record(..) => !extern_addr(ty, types) && view_record(ty, types, name).is_ok(),
        _ => matches!(
            nullable(ty, types),
            Some(Nullable::Handle(Type::Handle(_, kind)))
                if kind.copy() || kind.objc()
        ),
    }
}

/// M06 / NS07: whether `ty` is allowed as the result `H` of `extern "sym" address def f :: unit -> H`.
pub fn data_symbol_address_type(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(ty, Type::Handle(_, crate::syntax::HandleKind::Copy)) || extern_addr(ty, types)
}

/// W15 / W20 / M06: a `std::Maybe<P>` whose `None` passes or returns as a C null pointer on native targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nullable<'a> {
    Handle(&'a Type),
    BorrowedHandle(&'a Type),
    BorrowedRecord(&'a Type),
    BorrowedZString(&'a Type),
    BorrowedZUtf8String(&'a Type),
    OwnedZUtf8String(&'a Type),
    BorrowedBlock(&'a Type),
    OwnedBlock(&'a Type),
}

pub fn nullable<'a>(ty: &'a Type, types: &TypeContext<'_>) -> Option<Nullable<'a>> {
    let payload = std_maybe_payload(ty, types)?;
    match payload {
        Type::Handle(..) => Some(Nullable::Handle(payload)),
        Type::Reference(inner, false) if is_handle(inner) => Some(Nullable::BorrowedHandle(inner)),
        Type::Reference(inner, false) if zstring(inner, types) => {
            Some(Nullable::BorrowedZString(inner))
        }
        Type::Reference(inner, false) if zutf8string(inner, types) => {
            Some(Nullable::BorrowedZUtf8String(inner))
        }
        Type::Reference(inner, false) if inner.is_objc_block(types) => {
            Some(Nullable::BorrowedBlock(inner))
        }
        Type::Reference(inner, false) if host_record(inner, types) => {
            Some(Nullable::BorrowedRecord(inner))
        }
        _ if zutf8string(payload, types) => Some(Nullable::OwnedZUtf8String(payload)),
        _ if payload.is_objc_block(types) => Some(Nullable::OwnedBlock(payload)),
        _ => None,
    }
}

/// The type as the C side sees it: `Maybe<H>` -> `H`, `Maybe<ref H>` -> `ref H`,
/// `Maybe<ref R>` -> `ref R`, `Maybe<ref ZString>` -> `ref ZString`,
/// `Maybe<ref ZUtf8String>` / `Maybe<ZUtf8String>` -> `ref ZUtf8String`,
/// `ObjC.Block<F>` / `Maybe<ref ObjC.Block<F>>` / `Maybe<ObjC.Block<F>>` -> `ref ObjC.Block<F>`,
/// and any other type unchanged.
pub fn c_view<'a>(ty: &'a Type, types: &TypeContext<'_>) -> std::borrow::Cow<'a, Type> {
    if ty.is_objc_block(types) {
        return std::borrow::Cow::Owned(Type::Reference(Box::new(ty.clone()), false));
    }
    match nullable(ty, types) {
        Some(Nullable::Handle(handle)) => std::borrow::Cow::Borrowed(handle),
        Some(Nullable::BorrowedHandle(handle)) => {
            std::borrow::Cow::Owned(Type::Reference(Box::new(handle.clone()), false))
        }
        Some(
            Nullable::BorrowedRecord(record)
            | Nullable::BorrowedZString(record)
            | Nullable::BorrowedZUtf8String(record)
            | Nullable::OwnedZUtf8String(record)
            | Nullable::BorrowedBlock(record)
            | Nullable::OwnedBlock(record),
        ) => std::borrow::Cow::Owned(Type::Reference(Box::new(record.clone()), false)),
        None => std::borrow::Cow::Borrowed(ty),
    }
}

/// W22: whether `ty` is `FnPtr<F>` for a C-callable function type `F`.
pub fn fnptr(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(ty, Type::FnPtr(inner) if callback(inner, types))
}

/// W22: whether `ty` contains `FnPtr` in a position that receives values from the host.
pub fn reaches_fnptr(ty: &Type, types: &TypeContext<'_>) -> bool {
    types.reaches(ty, |part| matches!(part, Type::FnPtr(_)))
        || matches!(ty, Type::Function(params, res) if params.iter().any(|p| reaches_fnptr(p, types)) || reaches_fnptr(res, types))
}

pub fn extern_scalar(ty: &Type, types: &TypeContext<'_>) -> bool {
    abi_scalar(ty)
        || matches!(
            nullable(ty, types),
            Some(Nullable::Handle(_) | Nullable::BorrowedHandle(_))
        )
}

/// W13: whether `inner` may be passed as `ref mut inner` with copy-in/copy-out on a native `extern`.
pub fn mutable_extern_scalar(inner: &Type) -> bool {
    inner.exportable() || matches!(inner, Type::Handle(_, crate::syntax::HandleKind::Copy))
}

/// W13: returns `(buffer, mutable)` when `ty` is a shared or mutable `extern` buffer parameter.
pub fn extern_buffer_parameter(ty: &Type, types: &TypeContext<'_>) -> Option<(Buffer, bool)> {
    match ty {
        Type::Reference(inner, false) => Buffer::of_extern(inner, types).map(|b| (b, false)),
        Type::Reference(inner, true) => Buffer::of_extern_mutable(inner, types).map(|b| (b, true)),
        _ => None,
    }
}

/// W26 Phase 3: whether `ty` is a shared or mutable array/slice of a bidirectional `@c_layout`
/// record (`ref [R]` / `ref mut [R]`), such as `TS_RUNINFO *` in `ITextStoreACP::GetText`.
pub fn c_layout_array_buffer<'a>(
    ty: &'a Type,
    types: &TypeContext<'_>,
) -> Option<(&'a Type, bool)> {
    let Type::Reference(inner, mutable) = ty else {
        return None;
    };
    let element = match inner.as_ref() {
        Type::Array(elem) => elem.as_ref(),
        Type::ArrayView(elem) if *mutable => elem.as_ref(),
        _ => return None,
    };
    (c_layout_record(element, types) && !c_layout_input_only(element, types))
        .then_some((element, *mutable))
}

/// W13 / W20 / W26 / M06 / NC12: whether an `extern` uses native-only `ref mut`, a buffer that is
/// not portable (`Buffer::portable`), `ref ZString`, `ref ZUtf8String`, `@c_layout` array buffers,
/// W26 native-only callback forms, or `@count`.
pub fn uses_w13_native_only(
    parameters: &[Type],
    counts: &[(usize, crate::syntax::CountLength)],
    types: &TypeContext<'_>,
) -> bool {
    !counts.is_empty()
        || parameters.iter().any(|ty| match ty {
            Type::Reference(_, true) => true,
            Type::Reference(inner, false) => {
                any_zstring(inner, types)
                    || Buffer::of_extern(inner, types).is_some_and(|buffer| !buffer.portable())
                    || c_layout_array_buffer(ty, types).is_some()
            }
            Type::Function(..) => callback_uses_native_only(ty, types),
            Type::FnPtr(inner) => callback_uses_native_only(inner, types),
            _ => false,
        })
}

pub fn extern_parameter(ty: &Type, types: &TypeContext<'_>) -> bool {
    parameter(ty, types)
        || extern_scalar(ty, types)
        || fnptr(ty, types)
        || c_layout_record(ty, types)
        || matches!(ty, Type::Reference(inner, false) if c_layout_record(inner, types))
        || matches!(
            nullable(ty, types),
            Some(
                Nullable::BorrowedRecord(_)
                    | Nullable::BorrowedZString(_)
                    | Nullable::BorrowedZUtf8String(_)
                    | Nullable::BorrowedBlock(_)
            )
        )
        || matches!(
            ty,
            Type::Reference(inner, false) if any_zstring(inner, types) || inner.is_objc_block(types)
        )
        || extern_buffer_parameter(ty, types).is_some()
        || c_layout_array_buffer(ty, types).is_some()
        || matches!(
            ty,
            Type::Reference(inner, true)
                if host_record_bidirectional(inner, types) || mutable_extern_scalar(inner)
        )
        || objc_out_parameter(ty, types)
        || ty.com_iid_target(types).is_some_and(Type::is_com_interface)
}

/// NC12: whether an `export def` takes a shared buffer that only native targets pass: an array
/// of an 8-bit to 64-bit integer type or `f32` that is not one of the portable `[i64]`, `[f64]` and
/// `[ubyte]`.
pub fn uses_native_only_export_buffer(parameters: &[Type]) -> bool {
    parameters.iter().any(|ty| {
        matches!(ty, Type::Reference(inner, false)
            if Buffer::of_export_parameter(inner).is_some_and(|buffer| !buffer.portable()))
    })
}

pub fn extern_result(ty: &Type, types: &TypeContext<'_>) -> bool {
    result(ty, types)
        || ty.is_objc_block(types)
        || matches!(
            nullable(ty, types),
            Some(Nullable::Handle(_) | Nullable::OwnedZUtf8String(_) | Nullable::OwnedBlock(_))
        )
}

/// Whether an `extern` signature uses `std::Maybe` in an unsupported ABI position or payload (W15).
pub fn has_invalid_extern_maybe(
    parameters: &[Type],
    result: &Type,
    types: &TypeContext<'_>,
) -> bool {
    let ref_to_maybe = |ty: &Type| matches!(ty, Type::Reference(inner, _) if std_maybe_payload(inner, types).is_some());
    let bad_param = parameters.iter().any(|param| match param {
        Type::Function(cb_params, cb_result) => {
            cb_params.iter().any(|p| {
                (std_maybe_payload(p, types).is_some() && !callback_parameter(p, types))
                    || ref_to_maybe(p)
            }) || std_maybe_payload(cb_result, types).is_some()
                || ref_to_maybe(cb_result)
        }
        // M23: `ref mut Maybe<C>` is an object out-parameter.
        _ => {
            (std_maybe_payload(param, types).is_some() && !extern_parameter(param, types))
                || (ref_to_maybe(param) && !objc_out_parameter(param, types))
        }
    });
    bad_param
        || (std_maybe_payload(result, types).is_some() && !extern_result(result, types))
        || ref_to_maybe(result)
}

/// Whether an `export def` signature uses `std::Maybe` in an unsupported ABI position or payload (NS02).
pub fn has_invalid_export_maybe(
    parameters: &[Type],
    result_ty: &Type,
    types: &TypeContext<'_>,
) -> bool {
    let ref_to_maybe = |ty: &Type| matches!(ty, Type::Reference(inner, _) if std_maybe_payload(inner, types).is_some());
    parameters.iter().any(|param| {
        (std_maybe_payload(param, types).is_some() && !parameter(param, types))
            || ref_to_maybe(param)
    }) || (std_maybe_payload(result_ty, types).is_some() && !result(result_ty, types))
        || ref_to_maybe(result_ty)
}

/// Whether an `extern` signature uses any native-only `Maybe` ABI form (W15).
pub fn uses_nullable_abi(parameters: &[Type], result: &Type, types: &TypeContext<'_>) -> bool {
    parameters.iter().any(|param| match param {
        Type::Function(cb_params, _) => cb_params.iter().any(|p| nullable(p, types).is_some()),
        Type::FnPtr(inner) => match inner.as_ref() {
            Type::Function(cb_params, _) => cb_params.iter().any(|p| nullable(p, types).is_some()),
            _ => false,
        },
        _ => nullable(param, types).is_some(),
    }) || nullable(result, types).is_some()
}

/// W26: whether `ty` is a valid C callback parameter type (Phases 1–3).
pub fn callback_parameter(ty: &Type, types: &TypeContext<'_>) -> bool {
    // Reject owned COM interfaces (`J` and `Maybe<J>`): callbacks do not AddRef incoming arguments,
    // so consuming an owned interface parameter would prematurely Release a host-owned reference.
    if ty.is_com_interface()
        || matches!(
            nullable(ty, types),
            Some(Nullable::Handle(h)) if h.is_com_interface()
        )
    {
        return false;
    }
    if extern_scalar(ty, types) {
        return true;
    }
    // Phase 1: borrowed COM interface `ref J`, `Maybe<ref J>`, and mutable scalar / copy handle `ref mut T`.
    if matches!(ty, Type::Reference(inner, false) if inner.is_com_interface()) {
        return true;
    }
    if matches!(
        nullable(ty, types),
        Some(Nullable::BorrowedHandle(h)) if h.is_com_interface()
    ) {
        return true;
    }
    if matches!(ty, Type::Reference(inner, true) if mutable_extern_scalar(inner)) {
        return true;
    }
    // Phase 2: `ref R` and `ref mut R` for bidirectional `@c_layout` records.
    if matches!(
        ty,
        Type::Reference(inner, _)
            if c_layout_record(inner, types) && !c_layout_input_only(inner, types)
    ) {
        return true;
    }
    // Phase 3: by-value `@c_layout` record `R`, and scalar / `@c_layout` array buffers (`ref [T]`,
    // `ref mut [T]`, `ref [R]`, `ref mut [R]`). Exclusive slices (`ArrayView`, `ref mut [T..]`)
    // are rejected because callback wrappers spill mutable array parameters as owned `Array` slots.
    if c_layout_record(ty, types) && !c_layout_input_only(ty, types) {
        return true;
    }
    if matches!(
        ty,
        Type::Reference(inner, false)
            if matches!(inner.as_ref(), Type::Array(_))
                && Buffer::of_extern(inner, types).is_some()
    ) {
        return true;
    }
    if matches!(
        ty,
        Type::Reference(inner, true)
            if matches!(inner.as_ref(), Type::Array(_))
                && Buffer::of_extern_mutable(inner, types).is_some()
    ) {
        return true;
    }
    matches!(ty, Type::Reference(inner, _) if matches!(inner.as_ref(), Type::Array(_)))
        && c_layout_array_buffer(ty, types).is_some()
}

/// W26: whether `ty` is a valid C callback result type (Phases 1–3).
pub fn callback_result(ty: &Type, types: &TypeContext<'_>) -> bool {
    ty.exportable()
        || *ty == Type::Unit
        || matches!(
            com_out_result(ty, types),
            Some((
                crate::com::ComOutKind::Interface | crate::com::ComOutKind::NullableInterface,
                _
            ))
        )
        || (c_layout_record(ty, types) && !c_layout_input_only(ty, types))
}

/// W26: whether callback type `ty` uses any W26 native-only extension (COM interfaces, `ref mut`,
/// `@c_layout` records, or array buffers) beyond the portable scalar/handle callback subset.
pub fn callback_uses_native_only(ty: &Type, types: &TypeContext<'_>) -> bool {
    let Type::Function(parameters, result) = ty else {
        return false;
    };
    let param_native = !matches!(parameters.as_slice(), [Type::Unit])
        && parameters.iter().any(|p| !extern_scalar(p, types));
    let result_native = !(result.exportable() || **result == Type::Unit);
    param_native || result_native
}

/// A function type the host can call as a C function pointer (E12, W22, W26 Phases 1–3).
pub fn callback(ty: &Type, types: &TypeContext<'_>) -> bool {
    let Type::Function(parameters, result) = ty else {
        return false;
    };
    if parameters.pure {
        return false;
    }
    (matches!(parameters.as_slice(), [Type::Unit])
        || parameters
            .iter()
            .all(|param| callback_parameter(param, types)))
        && callback_result(result, types)
}

pub fn out_result(ty: &Type) -> bool {
    Buffer::of(ty).is_some() || matches!(ty, Type::Record(..))
}

/// W36: how a record in an `extern def` parameter or result position crosses the C boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordPassing {
    /// `const T *` / `T *` for a parameter, the leading out parameter `T *out` for a result (E05, W21).
    Pointer,
    /// The C struct itself, passed and returned as the C ABI of the target does it.
    ByValue,
}

/// W36: the passing of `ty` in a parameter or result position of an `extern def`. A `@c_layout`
/// record without `ref` is the C struct by value; an unmarked record, `ref R` and `ref mut R` are
/// pointers; anything that is not a record is `None`. `export def` does not use this: its records
/// stay pointers. On native targets, a callback may pass or return `@c_layout` records ([`callback`]).
pub fn extern_record_passing(ty: &Type, types: &TypeContext<'_>) -> Option<RecordPassing> {
    match ty {
        Type::Record(..)
            if any_zstring(ty, types)
                || extern_addr(ty, types)
                || ty.is_objc_block(types)
                || ty.com_iid_target(types).is_some() =>
        {
            None
        }
        Type::Record(..) if c_layout_record(ty, types) => Some(RecordPassing::ByValue),
        Type::Record(..) => Some(RecordPassing::Pointer),
        Type::Reference(inner, _) if matches!(inner.as_ref(), Type::Record(..)) => {
            extern_record_passing(inner, types).map(|_| RecordPassing::Pointer)
        }
        _ => None,
    }
}

/// W36: the C shape of a `@c_layout` record, independent of the target: its packing and the C types
/// of its fields in order. Two records of one shape have one layout and pass the same way on every
/// target, so two declarations of one symbol may name either (W14).
fn c_layout_shape(ty: &Type, types: &TypeContext<'_>, depth: usize, shape: &mut String) {
    match ty {
        Type::Integer(bits, _) => {
            shape.push('i');
            shape.push_str(&bits.to_string());
        }
        Type::Binary(32) => shape.push_str("float"),
        Type::Binary(64) => shape.push_str("double"),
        Type::FixedArray(element, _) => {
            shape.push('[');
            shape.push_str(&ty.fixed_length().unwrap_or(0).to_string());
            shape.push_str(" x ");
            c_layout_shape(element, types, depth + 1, shape);
            shape.push(']');
        }
        Type::Record(id, arguments)
            if depth < crate::syntax::MAX_NESTING && types.records[*id].c_layout.is_some() =>
        {
            shape.push_str("struct");
            if let Some(pack) = types.records[*id].c_layout.and_then(|layout| layout.pack) {
                shape.push_str(" pack(");
                shape.push_str(&pack.to_string());
                shape.push(')');
            }
            shape.push_str(" { ");
            for (index, field) in types.record_fields(*id, arguments).iter().enumerate() {
                if index > 0 {
                    shape.push_str(", ");
                }
                c_layout_shape(field, types, depth + 1, shape);
            }
            shape.push_str(" }");
        }
        // Handles, `Maybe` of one, `FnPtr` and borrowed NUL-terminated strings are one pointer.
        _ => shape.push_str("ptr"),
    }
}

/// The LLVM / C scalar or pointer type of one lowered host parameter or result (W14), or a
/// `@c_layout` record by value (W36), whose lowering depends on the target.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CType {
    I32,
    I64,
    F32,
    F64,
    Ptr,
    Void,
    /// W36: a C struct by value, named by its target-independent shape (`c_layout_shape`).
    ByValue(String),
}

/// The native 64-bit C ABI register/stack class of a `CType` (W14).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AbiClass {
    I32,
    Word64,
    F32,
    F64,
    Void,
    /// W36: a C struct by value. Only a struct of the same shape passes the same way on every target.
    ByValue(String),
}

impl CType {
    pub fn class(&self) -> AbiClass {
        match self {
            Self::I32 => AbiClass::I32,
            Self::I64 | Self::Ptr => AbiClass::Word64,
            Self::F32 => AbiClass::F32,
            Self::F64 => AbiClass::F64,
            Self::Void => AbiClass::Void,
            Self::ByValue(shape) => AbiClass::ByValue(shape.clone()),
        }
    }

    /// The LLVM type of a scalar or pointer; `None` for a struct by value, which
    /// `llvm_byvalue::classify` lowers for the target.
    pub fn llvm(&self) -> Option<&'static str> {
        match self {
            Self::I32 => Some("i32"),
            Self::I64 => Some("i64"),
            Self::F32 => Some("float"),
            Self::F64 => Some("double"),
            Self::Ptr => Some("ptr"),
            Self::Void => Some("void"),
            Self::ByValue(_) => None,
        }
    }

    fn canonical(&self, other: &Self) -> Self {
        debug_assert_eq!(self.class(), other.class());
        if self == other {
            self.clone()
        } else {
            Self::I64
        }
    }
}

impl AbiClass {
    pub fn description(&self) -> String {
        match self {
            Self::I32 => "a 32-bit integer".into(),
            Self::Word64 => "a 64-bit integer or pointer".into(),
            Self::F32 => "a 32-bit float".into(),
            Self::F64 => "a 64-bit float".into(),
            Self::Void => "void".into(),
            Self::ByValue(shape) => format!("the C {shape} by value"),
        }
    }
}

/// The lowered C parameter and result types of an `extern` declaration (W14).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CSignature {
    pub parameters: Vec<CType>,
    pub result: CType,
}

impl CSignature {
    /// Combines another C-ABI-compatible signature into the canonical `declare` signature.
    /// Returns `true` when any position differed in `CType` (`ptr` vs `i64`).
    pub fn merge_canonical(&mut self, other: &Self) -> bool {
        let mut mixed = false;
        for (slot, next) in self.parameters.iter_mut().zip(&other.parameters) {
            if slot != next {
                mixed = true;
                *slot = slot.canonical(next);
            }
        }
        if self.result != other.result {
            mixed = true;
            self.result = self.result.canonical(&other.result);
        }
        mixed
    }

    /// Returns a human-readable mismatch reason against `first`, or `None` when C ABI classes match.
    pub fn mismatch(&self, first: &Self) -> Option<String> {
        if self.parameters.len() != first.parameters.len() {
            let here = self.parameters.len();
            let noun = if here == 1 { "parameter" } else { "parameters" };
            return Some(format!(
                "takes {here} C {noun} here but {} in the first declaration",
                first.parameters.len()
            ));
        }
        for (index, (here, expected)) in self.parameters.iter().zip(&first.parameters).enumerate() {
            if here.class() != expected.class() {
                return Some(format!(
                    "parameter {} is {}, but {} in the first declaration",
                    index + 1,
                    here.class().description(),
                    expected.class().description()
                ));
            }
        }
        if self.result.class() != first.result.class() {
            return Some(format!(
                "the result is {}, but {} in the first declaration",
                self.result.class().description(),
                first.result.class().description()
            ));
        }
        None
    }
}

fn c_scalar(ty: &Type) -> CType {
    match ty {
        Type::Bool | Type::Integer(8 | 16 | 32, _) => CType::I32,
        Type::Integer(64, _) => CType::I64,
        Type::Binary(32) => CType::F32,
        Type::Binary(64) => CType::F64,
        Type::Handle(..) | Type::FnPtr(_) => CType::Ptr,
        Type::Reference(inner, false)
            if is_handle(inner) || matches!(inner.as_ref(), Type::Record(..)) =>
        {
            CType::Ptr
        }
        _ => unreachable!("checked ABI scalar: {ty:?}"),
    }
}

pub fn c_signature(
    parameters: &[Type],
    result: &Type,
    counts: &[(usize, crate::syntax::CountLength)],
    types: &TypeContext<'_>,
) -> CSignature {
    let by_value = |ty: &Type| {
        (extern_record_passing(ty, types) == Some(RecordPassing::ByValue)).then(|| {
            let mut shape = String::new();
            c_layout_shape(ty, types, 0, &mut shape);
            CType::ByValue(shape)
        })
    };
    let mut lowered = Vec::new();
    let is_com_out = com_out_result(result, types).is_some();
    let viewed_result = c_view(result, types);
    // W36: a `@c_layout` record result is the C struct by value, not the leading out pointer. Where
    // the target returns it in memory, the `sret` pointer is not a parameter of this signature.
    let result_by_value = if is_com_out {
        None
    } else {
        by_value(&viewed_result)
    };
    if !is_com_out && result_by_value.is_none() && out_result(&viewed_result) {
        lowered.push(CType::Ptr);
    }
    for (index, parameter) in parameters.iter().enumerate() {
        if *parameter == Type::Unit {
            continue;
        }
        if matches!(parameter, Type::Function(..) | Type::FnPtr(_)) {
            lowered.push(CType::Ptr);
            continue;
        }
        if extern_buffer_parameter(parameter, types).is_some()
            || c_layout_array_buffer(parameter, types).is_some()
        {
            lowered.push(CType::Ptr);
            match counts
                .iter()
                .find_map(|(pos, len)| (*pos == index).then_some(*len))
            {
                Some(crate::syntax::CountLength::None) => {}
                Some(crate::syntax::CountLength::I32 | crate::syntax::CountLength::I32U) => {
                    lowered.push(CType::I32);
                }
                Some(crate::syntax::CountLength::I64 | crate::syntax::CountLength::I64U)
                | Option::None => {
                    lowered.push(CType::I64);
                }
            }
            continue;
        }
        if matches!(parameter, Type::Reference(_, true)) {
            lowered.push(CType::Ptr);
            continue;
        }
        if let Some(record) = by_value(parameter) {
            lowered.push(record);
            continue;
        }
        let viewed = c_view(parameter, types);
        let inner = match viewed.as_ref() {
            Type::Reference(inner, false) => inner.as_ref(),
            other => other,
        };
        if Buffer::of(inner).is_some() {
            lowered.extend([CType::Ptr, CType::I64]);
        } else if matches!(inner, Type::Record(..) | Type::Handle(..)) {
            lowered.push(CType::Ptr);
        } else {
            lowered.push(c_scalar(&viewed));
        }
    }
    if is_com_out {
        lowered.push(CType::Ptr);
    }
    let lowered_result = if is_com_out {
        CType::I32
    } else if let Some(record) = result_by_value {
        record
    } else if *viewed_result == Type::Unit || out_result(&viewed_result) {
        CType::Void
    } else {
        c_scalar(&viewed_result)
    };
    CSignature {
        parameters: lowered,
        result: lowered_result,
    }
}

pub fn field_name(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "alignas",
        "alignof",
        "and",
        "and_eq",
        "asm",
        "auto",
        "bitand",
        "bitor",
        "bool",
        "break",
        "case",
        "catch",
        "char",
        "char8_t",
        "char16_t",
        "char32_t",
        "class",
        "compl",
        "concept",
        "const",
        "consteval",
        "constexpr",
        "constinit",
        "const_cast",
        "continue",
        "co_await",
        "co_return",
        "co_yield",
        "decltype",
        "default",
        "delete",
        "do",
        "double",
        "dynamic_cast",
        "else",
        "enum",
        "explicit",
        "export",
        "extern",
        "false",
        "float",
        "for",
        "friend",
        "goto",
        "if",
        "inline",
        "int",
        "long",
        "mutable",
        "namespace",
        "new",
        "noexcept",
        "not",
        "not_eq",
        "nullptr",
        "operator",
        "or",
        "or_eq",
        "private",
        "protected",
        "public",
        "register",
        "reinterpret_cast",
        "requires",
        "restrict",
        "return",
        "short",
        "signed",
        "sizeof",
        "static",
        "static_assert",
        "static_cast",
        "struct",
        "switch",
        "template",
        "this",
        "thread_local",
        "throw",
        "true",
        "try",
        "typedef",
        "typeid",
        "typename",
        "union",
        "unsigned",
        "using",
        "virtual",
        "void",
        "volatile",
        "wchar_t",
        "while",
        "xor",
        "xor_eq",
        "_Alignas",
        "_Alignof",
        "_Atomic",
        "_BitInt",
        "_Bool",
        "_Complex",
        "_Decimal32",
        "_Decimal64",
        "_Decimal128",
        "_Generic",
        "_Imaginary",
        "_Noreturn",
        "_Static_assert",
        "_Thread_local",
        "typeof",
        "typeof_unqual",
    ];
    if KEYWORDS.contains(&name) || name.starts_with('_') {
        format!("tz_{name}")
    } else {
        name.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_symbols_cover_the_runtime_names() {
        assert!(
            RESERVED_HOST_SYMBOLS
                .windows(2)
                .all(|pair| pair[0] < pair[1])
        );
        let runtime = [
            include_str!("runtime/channel-wasm.ll"),
            include_str!("runtime/character.ll"),
            include_str!("runtime/closure.ll"),
            include_str!("runtime/console.ll"),
            include_str!("runtime/debug-windows.ll"),
            include_str!("runtime/debug.ll"),
            include_str!("runtime/display.ll"),
            include_str!("runtime/heap-native.ll"),
            include_str!("runtime/heap-small-native.ll"),
            include_str!("runtime/heap-small.ll"),
            include_str!("runtime/heap-wasm-threads.ll"),
            include_str!("runtime/heap-wasm.ll"),
            include_str!("runtime/heap-wasm64.ll"),
            include_str!("runtime/i128-windows-x64.ll"),
            include_str!("runtime/integer.ll"),
            include_str!("runtime/math.ll"),
            include_str!("runtime/numeric.ll"),
            include_str!("runtime/recursive.ll"),
            include_str!("runtime/string.ll"),
            include_str!("runtime/sync-wasm.ll"),
            include_str!("runtime/sync.ll"),
            include_str!("runtime/task-wasm.ll"),
            include_str!("runtime/unicode.ll"),
            include_str!("runtime/checksum_scalar.ll"),
            include_str!("runtime/checksum_v128.ll"),
            include_str!("runtime/checksum_cpu.ll"),
            include_str!("runtime/utf8string.ll"),
            include_str!("runtime/wasm.ll"),
        ];
        let mut unreserved = BTreeSet::new();
        let mut colliding_with_exports = BTreeSet::new();
        for line in runtime.iter().flat_map(|text| text.lines()) {
            // `define ... @function(`, `declare ... @function(` and `@global = ...`.
            let is_definition = line.starts_with("define ") || line.starts_with('@');
            let rest = if line.starts_with("define ") || line.starts_with("declare ") {
                line.split_once('@').map(|(_, rest)| rest)
            } else {
                line.strip_prefix('@')
            };
            let Some(rest) = rest else { continue };
            let end = rest
                .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
                .unwrap_or(rest.len());
            let (name, after) = rest.split_at(end);
            let defined = after.starts_with('(') || after.starts_with(" =");
            if is_definition
                && defined
                && (name.starts_with("tz_") || name.starts_with("tsuzuri_try_"))
            {
                colliding_with_exports.insert(name.to_owned());
            }
            let own = RESERVED_SYMBOL_PREFIXES
                .iter()
                .any(|prefix| name.starts_with(prefix));
            if defined && !own && !RESERVED_HOST_SYMBOLS.contains(&name) {
                unreserved.insert(name.to_owned());
            }
        }
        assert!(
            colliding_with_exports.is_empty(),
            "runtime definitions must not share export prefixes (tz_ / tsuzuri_try_): {colliding_with_exports:?}"
        );
        assert!(
            unreserved.is_empty(),
            "add these runtime names to RESERVED_HOST_SYMBOLS: {unreserved:?}"
        );
    }
}
