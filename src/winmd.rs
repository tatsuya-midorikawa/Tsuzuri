//! ECMA-335 (`.winmd` / CLI metadata) reader (W27).
//!
//! Reads PE / CLI headers, metadata streams (`#~`, `#Strings`, `#Blob`, `#GUID`), metadata tables,
//! type / method / field signatures (ECMA-335 Partition II §23.2), and custom attributes (§23.3).
//! This module knows nothing about Tsuzuri's FFI mapping so it can be reused by other metadata
//! generators. Every read is bounds-checked and returns [`WinmdError`] without `unsafe` code.

use std::collections::BTreeMap;
use std::fmt;

/// The largest `.winmd` input accepted (`E2002`). Matches `bindgen::MAX_AST_BYTES`.
pub const MAX_WINMD_BYTES: usize = 256 * 1024 * 1024;
/// Maximum recursion depth while decoding signatures (`E2002`).
pub const MAX_SIGNATURE_DEPTH: usize = 32;
/// Standard `IUnknown` IID (lowercase hyphenated).
pub const IUNKNOWN_IID: &str = "00000000-0000-0000-c000-000000000046";

/// Error returned when a `.winmd` input is truncated, malformed, or exceeds resource limits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinmdError(pub String);

impl WinmdError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for WinmdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WinmdError {}

// Table IDs (ECMA-335 II.22)
const TABLE_COUNT: usize = 0x2D;
const T_MODULE: usize = 0x00;
const T_TYPE_REF: usize = 0x01;
const T_TYPE_DEF: usize = 0x02;
const T_FIELD_PTR: usize = 0x03;
const T_FIELD: usize = 0x04;
const T_METHOD_PTR: usize = 0x05;
const T_METHOD_DEF: usize = 0x06;
const T_PARAM_PTR: usize = 0x07;
const T_PARAM: usize = 0x08;
const T_INTERFACE_IMPL: usize = 0x09;
const T_MEMBER_REF: usize = 0x0A;
const T_CONSTANT: usize = 0x0B;
const T_CUSTOM_ATTRIBUTE: usize = 0x0C;
const T_FIELD_MARSHAL: usize = 0x0D;
const T_DECL_SECURITY: usize = 0x0E;
const T_CLASS_LAYOUT: usize = 0x0F;
const T_FIELD_LAYOUT: usize = 0x10;
const T_STAND_ALONE_SIG: usize = 0x11;
const T_EVENT_MAP: usize = 0x12;
const T_EVENT_PTR: usize = 0x13;
const T_EVENT: usize = 0x14;
const T_PROPERTY_MAP: usize = 0x15;
const T_PROPERTY_PTR: usize = 0x16;
const T_PROPERTY: usize = 0x17;
const T_METHOD_SEMANTICS: usize = 0x18;
const T_METHOD_IMPL: usize = 0x19;
const T_MODULE_REF: usize = 0x1A;
const T_TYPE_SPEC: usize = 0x1B;
const T_IMPL_MAP: usize = 0x1C;
const T_FIELD_RVA: usize = 0x1D;
const T_ENC_LOG: usize = 0x1E;
const T_ENC_MAP: usize = 0x1F;
const T_ASSEMBLY: usize = 0x20;
const T_ASSEMBLY_PROCESSOR: usize = 0x21;
const T_ASSEMBLY_OS: usize = 0x22;
const T_ASSEMBLY_REF: usize = 0x23;
const T_ASSEMBLY_REF_PROCESSOR: usize = 0x24;
const T_ASSEMBLY_REF_OS: usize = 0x25;
const T_FILE: usize = 0x26;
const T_EXPORTED_TYPE: usize = 0x27;
const T_MANIFEST_RESOURCE: usize = 0x28;
const T_NESTED_CLASS: usize = 0x29;
const T_GENERIC_PARAM: usize = 0x2A;
const T_METHOD_SPEC: usize = 0x2B;
const T_GENERIC_PARAM_CONSTRAINT: usize = 0x2C;

// TypeAttributes flags (II.23.1.15)
pub const TYPE_ATTR_CLASS_SEMANTICS_MASK: u32 = 0x0000_0020;
pub const TYPE_ATTR_INTERFACE: u32 = 0x0000_0020;
pub const TYPE_ATTR_LAYOUT_MASK: u32 = 0x0000_0018;
pub const TYPE_ATTR_SEQUENTIAL_LAYOUT: u32 = 0x0000_0008;
pub const TYPE_ATTR_EXPLICIT_LAYOUT: u32 = 0x0000_0010;
pub const TYPE_ATTR_VISIBILITY_MASK: u32 = 0x0000_0007;
pub const TYPE_ATTR_NESTED_PUBLIC: u32 = 0x0000_0002;
pub const TYPE_ATTR_NESTED_PRIVATE: u32 = 0x0000_0003;
pub const TYPE_ATTR_NESTED_FAMILY: u32 = 0x0000_0004;
pub const TYPE_ATTR_NESTED_ASSEMBLY: u32 = 0x0000_0005;
pub const TYPE_ATTR_NESTED_FAM_AND_ASSEM: u32 = 0x0000_0006;
pub const TYPE_ATTR_NESTED_FAM_OR_ASSEM: u32 = 0x0000_0007;

// FieldAttributes flags (II.23.1.5)
pub const FIELD_ATTR_STATIC: u16 = 0x0010;
pub const FIELD_ATTR_LITERAL: u16 = 0x0040;
pub const FIELD_ATTR_HAS_DEFAULT: u16 = 0x8000;

// ParamAttributes flags (II.23.1.13)
pub const PARAM_ATTR_IN: u16 = 0x0001;
pub const PARAM_ATTR_OUT: u16 = 0x0002;
pub const PARAM_ATTR_OPTIONAL: u16 = 0x0010;

// PInvokeAttributes / ImplMap flags (II.23.1.8)
pub const PINVOKE_SUPPORTS_LAST_ERROR: u16 = 0x0040;

// Calling convention flags (II.23.2.1)
pub const CALL_CONV_MASK: u8 = 0x0F;
pub const CALL_CONV_VARARG: u8 = 0x05;
pub const CALL_CONV_HASTHIS: u8 = 0x20;

// ELEMENT_TYPE constants (II.23.1.16)
pub const ELEMENT_TYPE_VOID: u8 = 0x01;
pub const ELEMENT_TYPE_BOOLEAN: u8 = 0x02;
pub const ELEMENT_TYPE_CHAR: u8 = 0x03;
pub const ELEMENT_TYPE_I1: u8 = 0x04;
pub const ELEMENT_TYPE_U1: u8 = 0x05;
pub const ELEMENT_TYPE_I2: u8 = 0x06;
pub const ELEMENT_TYPE_U2: u8 = 0x07;
pub const ELEMENT_TYPE_I4: u8 = 0x08;
pub const ELEMENT_TYPE_U4: u8 = 0x09;
pub const ELEMENT_TYPE_I8: u8 = 0x0A;
pub const ELEMENT_TYPE_U8: u8 = 0x0B;
pub const ELEMENT_TYPE_R4: u8 = 0x0C;
pub const ELEMENT_TYPE_R8: u8 = 0x0D;
pub const ELEMENT_TYPE_STRING: u8 = 0x0E;
pub const ELEMENT_TYPE_PTR: u8 = 0x0F;
pub const ELEMENT_TYPE_BYREF: u8 = 0x10;
pub const ELEMENT_TYPE_VALUETYPE: u8 = 0x11;
pub const ELEMENT_TYPE_CLASS: u8 = 0x12;
pub const ELEMENT_TYPE_ARRAY: u8 = 0x14;
pub const ELEMENT_TYPE_TYPEDBYREF: u8 = 0x16;
pub const ELEMENT_TYPE_I: u8 = 0x18;
pub const ELEMENT_TYPE_U: u8 = 0x19;
pub const ELEMENT_TYPE_FNPTR: u8 = 0x1B;
pub const ELEMENT_TYPE_OBJECT: u8 = 0x1C;
pub const ELEMENT_TYPE_SZARRAY: u8 = 0x1D;
pub const ELEMENT_TYPE_CMOD_REQD: u8 = 0x1F;
pub const ELEMENT_TYPE_CMOD_OPT: u8 = 0x20;
pub const ELEMENT_TYPE_PINNED: u8 = 0x45;

/// Decoded `TypeDefOrRef` coded index (1-based row indices).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TypeDefOrRef {
    Null,
    TypeDef(u32),
    TypeRef(u32),
    TypeSpec(u32),
}

/// Decoded `MemberRefParent` coded index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MemberRefParent {
    Null,
    TypeDef(u32),
    TypeRef(u32),
    ModuleRef(u32),
    MethodDef(u32),
    TypeSpec(u32),
}

/// Decoded `HasCustomAttribute` coded index (only parents used by winmd generators need tagging,
/// others are preserved by `(table_id, row)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AttrParent {
    pub table: u8,
    pub row: u32,
}

impl AttrParent {
    pub const fn type_def(row: u32) -> Self {
        Self {
            table: T_TYPE_DEF as u8,
            row,
        }
    }
    pub const fn field(row: u32) -> Self {
        Self {
            table: T_FIELD as u8,
            row,
        }
    }
    pub const fn method_def(row: u32) -> Self {
        Self {
            table: T_METHOD_DEF as u8,
            row,
        }
    }
    pub const fn param(row: u32) -> Self {
        Self {
            table: T_PARAM as u8,
            row,
        }
    }
}

/// Decoded `CustomAttributeType` coded index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CustomAttributeCtor {
    MethodDef(u32),
    MemberRef(u32),
}

/// Decoded `HasConstant` coded index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConstantParent {
    Field(u32),
    Param(u32),
    Property(u32),
}

/// Decoded `MemberForwarded` coded index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MemberForwarded {
    Field(u32),
    MethodDef(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeRefRow {
    pub resolution_scope: u32,
    pub name: u32,
    pub namespace: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeDefRow {
    pub flags: u32,
    pub name: u32,
    pub namespace: u32,
    pub extends: TypeDefOrRef,
    pub field_list: u32,
    pub method_list: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldRow {
    pub flags: u16,
    pub name: u32,
    pub signature: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodDefRow {
    pub rva: u32,
    pub impl_flags: u16,
    pub flags: u16,
    pub name: u32,
    pub signature: u32,
    pub param_list: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParamRow {
    pub flags: u16,
    pub sequence: u16,
    pub name: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterfaceImplRow {
    pub class: u32,
    pub interface: TypeDefOrRef,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRefRow {
    pub class: MemberRefParent,
    pub name: u32,
    pub signature: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConstantRow {
    pub element_type: u8,
    pub parent: ConstantParent,
    pub value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomAttributeRow {
    pub parent: AttrParent,
    pub ctor: CustomAttributeCtor,
    pub value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassLayoutRow {
    pub packing_size: u16,
    pub class_size: u32,
    pub parent: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldLayoutRow {
    pub offset: u32,
    pub field: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleRefRow {
    pub name: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeSpecRow {
    pub signature: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImplMapRow {
    pub mapping_flags: u16,
    pub member_forwarded: MemberForwarded,
    pub import_name: u32,
    pub import_scope: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NestedClassRow {
    pub nested: u32,
    pub enclosing: u32,
}

/// Decoded ECMA-335 signature type (II.23.2.12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SigType {
    Void,
    Bool,
    Char,
    I1,
    U1,
    I2,
    U2,
    I4,
    U4,
    I8,
    U8,
    R4,
    R8,
    String,
    IntPtr,
    UIntPtr,
    Object,
    Ptr(Box<SigType>),
    ByRef(Box<SigType>),
    ValueType(TypeDefOrRef),
    Class(TypeDefOrRef),
    Array {
        element: Box<SigType>,
        rank: u32,
        sizes: Vec<u32>,
        lo_bounds: Vec<i32>,
    },
    SzArray(Box<SigType>),
    FnPtr,
    Unsupported(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodSig {
    pub calling_convention: u8,
    pub has_this: bool,
    pub vararg: bool,
    pub ret: SigType,
    pub params: Vec<SigType>,
}

/// Decoded constant value from the `Constant` table.
#[derive(Clone, Debug, PartialEq)]
pub enum ConstantValue {
    Bool(bool),
    Char(u16),
    I1(i8),
    U1(u8),
    I2(i16),
    U2(u16),
    I4(i32),
    U4(u32),
    I8(i64),
    U8(u64),
    R4(f32),
    R8(f64),
    String(String),
    Null,
}

/// Decoded custom attribute argument value (II.23.3).
#[derive(Clone, Debug, PartialEq)]
pub enum AttrValue {
    Bool(bool),
    Char(u16),
    I1(i8),
    U1(u8),
    I2(i16),
    U2(u16),
    I4(i32),
    U4(u32),
    I8(i64),
    U8(u64),
    R4(f32),
    R8(f64),
    String(Option<String>),
    Type(Option<String>),
}

impl AttrValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(Some(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::I1(v) => Some(i64::from(v)),
            Self::U1(v) => Some(i64::from(v)),
            Self::I2(v) => Some(i64::from(v)),
            Self::U2(v) => Some(i64::from(v)),
            Self::I4(v) => Some(i64::from(v)),
            Self::U4(v) => Some(i64::from(v)),
            Self::I8(v) => Some(v),
            Self::U8(v) => i64::try_from(v).ok(),
            _ => None,
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        match *self {
            Self::U1(v) => Some(u32::from(v)),
            Self::U2(v) => Some(u32::from(v)),
            Self::U4(v) => Some(v),
            Self::I1(v) => u32::try_from(v).ok(),
            Self::I2(v) => u32::try_from(v).ok(),
            Self::I4(v) => u32::try_from(v).ok(),
            _ => None,
        }
    }

    pub fn as_u16(&self) -> Option<u16> {
        match *self {
            Self::U1(v) => Some(u16::from(v)),
            Self::U2(v) => Some(v),
            Self::I2(v) => u16::try_from(v).ok(),
            _ => None,
        }
    }

    pub fn as_u8(&self) -> Option<u8> {
        match *self {
            Self::U1(v) => Some(v),
            _ => None,
        }
    }
}

/// Decoded custom attribute with full attribute name and fixed / named arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedAttr {
    pub namespace: String,
    pub name: String,
    pub fixed: Vec<AttrValue>,
    pub named: Vec<(String, AttrValue)>,
}

impl DecodedAttr {
    pub fn full_name(&self) -> String {
        if self.namespace.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.namespace, self.name)
        }
    }

    pub fn named_arg(&self, name: &str) -> Option<&AttrValue> {
        self.named
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, value)| value)
    }

    /// Formats a `GuidAttribute(u32, u16, u16, u8×8)` into lowercase `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`.
    pub fn guid_string(&self) -> Option<String> {
        if self.fixed.len() == 11 {
            let d1 = self.fixed[0].as_u32()?;
            let d2 = self.fixed[1].as_u16()?;
            let d3 = self.fixed[2].as_u16()?;
            let mut b = [0u8; 8];
            for (slot, val) in b.iter_mut().zip(&self.fixed[3..11]) {
                *slot = val.as_u8()?;
            }
            return Some(format!(
                "{d1:08x}-{d2:04x}-{d3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
                b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]
            ));
        }
        if self.fixed.len() == 1
            && let Some(text) = self.fixed[0].as_str()
        {
            let lower = text.to_ascii_lowercase();
            let valid_uuid = lower.len() == 36
                && lower.bytes().enumerate().all(|(i, b)| match i {
                    8 | 13 | 18 | 23 => b == b'-',
                    _ => b.is_ascii_hexdigit(),
                });
            if valid_uuid {
                return Some(lower);
            }
        }
        None
    }
}

/// Parsed ECMA-335 metadata tables and heaps.
#[derive(Clone, Debug)]
pub struct Metadata {
    strings: Vec<u8>,
    blobs: Vec<u8>,
    guids: Vec<u8>,
    pub type_refs: Vec<TypeRefRow>,
    pub type_defs: Vec<TypeDefRow>,
    pub fields: Vec<FieldRow>,
    pub method_defs: Vec<MethodDefRow>,
    pub params: Vec<ParamRow>,
    pub interface_impls: Vec<InterfaceImplRow>,
    pub member_refs: Vec<MemberRefRow>,
    pub constants: Vec<ConstantRow>,
    pub custom_attributes: Vec<CustomAttributeRow>,
    pub class_layouts: Vec<ClassLayoutRow>,
    pub field_layouts: Vec<FieldLayoutRow>,
    pub module_refs: Vec<ModuleRefRow>,
    pub type_specs: Vec<TypeSpecRow>,
    pub impl_maps: Vec<ImplMapRow>,
    pub nested_classes: Vec<NestedClassRow>,
    // Pre-indexed lookups for O(log N) access during closure and codegen.
    attrs_by_parent: BTreeMap<AttrParent, Vec<usize>>,
    impl_map_by_method: BTreeMap<u32, usize>,
    class_layout_by_type: BTreeMap<u32, usize>,
    field_layout_by_field: BTreeMap<u32, usize>,
    constant_by_field: BTreeMap<u32, usize>,
    interfaces_by_type: BTreeMap<u32, Vec<TypeDefOrRef>>,
    enclosing_by_nested: BTreeMap<u32, u32>,
}

struct Section {
    virtual_address: u32,
    virtual_size: u32,
    raw_size: u32,
    raw_pointer: u32,
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, WinmdError> {
    let slice = bytes
        .get(
            offset
                ..offset
                    .checked_add(2)
                    .ok_or_else(|| WinmdError::new("offset overflow"))?,
        )
        .ok_or_else(|| WinmdError::new("unexpected end of winmd while reading u16"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, WinmdError> {
    let slice = bytes
        .get(
            offset
                ..offset
                    .checked_add(4)
                    .ok_or_else(|| WinmdError::new("offset overflow"))?,
        )
        .ok_or_else(|| WinmdError::new("unexpected end of winmd while reading u32"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn rva_to_offset(sections: &[Section], rva: u32, size: u32) -> Result<usize, WinmdError> {
    for section in sections {
        let span = section.virtual_size.max(section.raw_size);
        if rva >= section.virtual_address && rva.saturating_sub(section.virtual_address) < span {
            let delta = rva - section.virtual_address;
            if delta
                .checked_add(size)
                .is_none_or(|end| end > section.raw_size)
            {
                return Err(WinmdError::new(
                    "RVA range extends past PE section raw data",
                ));
            }
            let offset = section
                .raw_pointer
                .checked_add(delta)
                .ok_or_else(|| WinmdError::new("file offset overflow"))?;
            return Ok(offset as usize);
        }
    }
    Err(WinmdError::new(format!(
        "RVA 0x{rva:x} does not fall within any PE section"
    )))
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], WinmdError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| WinmdError::new("cursor offset overflow"))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| WinmdError::new("unexpected end of metadata stream"))?;
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, WinmdError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, WinmdError> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }

    fn u32(&mut self) -> Result<u32, WinmdError> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn u64(&mut self) -> Result<u64, WinmdError> {
        let s = self.take(8)?;
        Ok(u64::from_le_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }

    fn index(&mut self, wide: bool) -> Result<u32, WinmdError> {
        if wide {
            self.u32()
        } else {
            Ok(u32::from(self.u16()?))
        }
    }

    /// Compressed unsigned integer (ECMA-335 II.23.2).
    fn compressed_u32(&mut self) -> Result<u32, WinmdError> {
        let b0 = self.u8()?;
        if b0 & 0x80 == 0 {
            Ok(u32::from(b0))
        } else if b0 & 0xC0 == 0x80 {
            let b1 = self.u8()?;
            Ok((u32::from(b0 & 0x3F) << 8) | u32::from(b1))
        } else if b0 & 0xE0 == 0xC0 {
            let b1 = self.u8()?;
            let b2 = self.u8()?;
            let b3 = self.u8()?;
            Ok((u32::from(b0 & 0x1F) << 24)
                | (u32::from(b1) << 16)
                | (u32::from(b2) << 8)
                | u32::from(b3))
        } else {
            Err(WinmdError::new("invalid compressed unsigned integer"))
        }
    }

    /// Compressed signed integer (ECMA-335 II.23.2).
    fn compressed_i32(&mut self) -> Result<i32, WinmdError> {
        let b0 = self.u8()?;
        let (raw, bits) = if b0 & 0x80 == 0 {
            (u32::from(b0), 7u32)
        } else if b0 & 0xC0 == 0x80 {
            let b1 = self.u8()?;
            ((u32::from(b0 & 0x3F) << 8) | u32::from(b1), 14u32)
        } else if b0 & 0xE0 == 0xC0 {
            let b1 = self.u8()?;
            let b2 = self.u8()?;
            let b3 = self.u8()?;
            (
                (u32::from(b0 & 0x1F) << 24)
                    | (u32::from(b1) << 16)
                    | (u32::from(b2) << 8)
                    | u32::from(b3),
                29u32,
            )
        } else {
            return Err(WinmdError::new("invalid compressed signed integer"));
        };
        let sign = raw & 1;
        let magnitude = raw >> 1;
        if sign == 0 {
            Ok(magnitude as i32)
        } else {
            let mask = !0u32 << (bits - 1);
            Ok((magnitude | mask) as i32)
        }
    }

    /// CustomAttribute SerString (II.23.3): `0xFF` = null, otherwise compressed length + UTF-8 bytes.
    fn ser_string(&mut self) -> Result<Option<String>, WinmdError> {
        let peek = *self
            .bytes
            .get(self.pos)
            .ok_or_else(|| WinmdError::new("unexpected end of custom attribute string"))?;
        if peek == 0xFF {
            self.pos += 1;
            return Ok(None);
        }
        let len = self.compressed_u32()? as usize;
        let slice = self.take(len)?;
        let text = std::str::from_utf8(slice)
            .map_err(|_| WinmdError::new("custom attribute string is not valid UTF-8"))?;
        Ok(Some(text.to_owned()))
    }
}

fn coded_wide(row_counts: &[u32; TABLE_COUNT], tag_bits: u32, tables: &[usize]) -> bool {
    let limit = 1u32 << (16 - tag_bits);
    tables.iter().any(|&t| row_counts[t] >= limit)
}

fn simple_wide(row_counts: &[u32; TABLE_COUNT], table: usize) -> bool {
    row_counts[table] >= 65_536
}

fn decode_type_def_or_ref(
    raw: u32,
    row_counts: &[u32; TABLE_COUNT],
) -> Result<TypeDefOrRef, WinmdError> {
    if raw == 0 {
        return Ok(TypeDefOrRef::Null);
    }
    let tag = raw & 0x03;
    let row = raw >> 2;
    if row == 0 {
        return Ok(TypeDefOrRef::Null);
    }
    let (table, result) = match tag {
        0 => (T_TYPE_DEF, TypeDefOrRef::TypeDef(row)),
        1 => (T_TYPE_REF, TypeDefOrRef::TypeRef(row)),
        2 => (T_TYPE_SPEC, TypeDefOrRef::TypeSpec(row)),
        _ => return Err(WinmdError::new("invalid TypeDefOrRef coded index tag")),
    };
    if row > row_counts[table] {
        return Err(WinmdError::new("TypeDefOrRef row out of bounds"));
    }
    Ok(result)
}

fn decode_member_ref_parent(
    raw: u32,
    row_counts: &[u32; TABLE_COUNT],
) -> Result<MemberRefParent, WinmdError> {
    if raw == 0 {
        return Ok(MemberRefParent::Null);
    }
    let tag = raw & 0x07;
    let row = raw >> 3;
    if row == 0 {
        return Ok(MemberRefParent::Null);
    }
    let (table, result) = match tag {
        0 => (T_TYPE_DEF, MemberRefParent::TypeDef(row)),
        1 => (T_TYPE_REF, MemberRefParent::TypeRef(row)),
        2 => (T_MODULE_REF, MemberRefParent::ModuleRef(row)),
        3 => (T_METHOD_DEF, MemberRefParent::MethodDef(row)),
        4 => (T_TYPE_SPEC, MemberRefParent::TypeSpec(row)),
        _ => return Err(WinmdError::new("invalid MemberRefParent coded index tag")),
    };
    if row > row_counts[table] {
        return Err(WinmdError::new("MemberRefParent row out of bounds"));
    }
    Ok(result)
}

const HAS_CUSTOM_ATTRIBUTE_TABLES: [usize; 22] = [
    T_METHOD_DEF,
    T_FIELD,
    T_TYPE_REF,
    T_TYPE_DEF,
    T_PARAM,
    T_INTERFACE_IMPL,
    T_MEMBER_REF,
    T_MODULE,
    T_DECL_SECURITY,
    T_PROPERTY,
    T_EVENT,
    T_STAND_ALONE_SIG,
    T_MODULE_REF,
    T_TYPE_SPEC,
    T_ASSEMBLY,
    T_ASSEMBLY_REF,
    T_FILE,
    T_EXPORTED_TYPE,
    T_MANIFEST_RESOURCE,
    T_GENERIC_PARAM,
    T_GENERIC_PARAM_CONSTRAINT,
    T_METHOD_SPEC,
];

fn decode_has_custom_attribute(
    raw: u32,
    row_counts: &[u32; TABLE_COUNT],
) -> Result<AttrParent, WinmdError> {
    let tag = (raw & 0x1F) as usize;
    let row = raw >> 5;
    let &table = HAS_CUSTOM_ATTRIBUTE_TABLES
        .get(tag)
        .ok_or_else(|| WinmdError::new("invalid HasCustomAttribute coded index tag"))?;
    if row == 0 || row > row_counts[table] {
        return Err(WinmdError::new("HasCustomAttribute row out of bounds"));
    }
    Ok(AttrParent {
        table: table as u8,
        row,
    })
}

fn decode_custom_attribute_type(
    raw: u32,
    row_counts: &[u32; TABLE_COUNT],
) -> Result<CustomAttributeCtor, WinmdError> {
    let tag = raw & 0x07;
    let row = raw >> 3;
    let (table, ctor) = match tag {
        2 => (T_METHOD_DEF, CustomAttributeCtor::MethodDef(row)),
        3 => (T_MEMBER_REF, CustomAttributeCtor::MemberRef(row)),
        _ => return Err(WinmdError::new("invalid CustomAttributeType tag")),
    };
    if row == 0 || row > row_counts[table] {
        return Err(WinmdError::new("CustomAttributeType row out of bounds"));
    }
    Ok(ctor)
}

fn decode_has_constant(
    raw: u32,
    row_counts: &[u32; TABLE_COUNT],
) -> Result<ConstantParent, WinmdError> {
    let tag = raw & 0x03;
    let row = raw >> 2;
    let (table, parent) = match tag {
        0 => (T_FIELD, ConstantParent::Field(row)),
        1 => (T_PARAM, ConstantParent::Param(row)),
        2 => (T_PROPERTY, ConstantParent::Property(row)),
        _ => return Err(WinmdError::new("invalid HasConstant coded index tag")),
    };
    if row == 0 || row > row_counts[table] {
        return Err(WinmdError::new("HasConstant row out of bounds"));
    }
    Ok(parent)
}

fn decode_member_forwarded(
    raw: u32,
    row_counts: &[u32; TABLE_COUNT],
) -> Result<MemberForwarded, WinmdError> {
    let tag = raw & 0x01;
    let row = raw >> 1;
    let (table, member) = match tag {
        0 => (T_FIELD, MemberForwarded::Field(row)),
        1 => (T_METHOD_DEF, MemberForwarded::MethodDef(row)),
        _ => unreachable!(),
    };
    if row == 0 || row > row_counts[table] {
        return Err(WinmdError::new("MemberForwarded row out of bounds"));
    }
    Ok(member)
}

fn check_row(row: u32, count: u32, what: &str) -> Result<u32, WinmdError> {
    if row == 0 || row > count {
        return Err(WinmdError::new(format!("{what} row {row} out of bounds")));
    }
    Ok(row)
}

fn check_list_start(start: u32, count: u32, what: &str) -> Result<u32, WinmdError> {
    if start == 0 || start - 1 > count {
        return Err(WinmdError::new(format!(
            "{what} list start {start} out of bounds"
        )));
    }
    Ok(start)
}

impl Metadata {
    /// Parses a PE/CLI `.winmd` byte buffer.
    pub fn read(bytes: &[u8]) -> Result<Self, WinmdError> {
        if bytes.len() > MAX_WINMD_BYTES {
            return Err(WinmdError::new(format!(
                "winmd file exceeds {MAX_WINMD_BYTES} bytes"
            )));
        }
        // DOS header
        if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" {
            return Err(WinmdError::new("missing PE DOS header ('MZ')"));
        }
        let pe_offset = read_u32(bytes, 0x3C)? as usize;
        if bytes.get(
            pe_offset
                ..pe_offset
                    .checked_add(4)
                    .ok_or_else(|| WinmdError::new("overflow"))?,
        ) != Some(b"PE\0\0")
        {
            return Err(WinmdError::new("missing PE signature ('PE\\0\\0')"));
        }
        let coff = pe_offset
            .checked_add(4)
            .ok_or_else(|| WinmdError::new("overflow"))?;
        let num_sections = usize::from(read_u16(bytes, coff + 2)?);
        let opt_size = usize::from(read_u16(bytes, coff + 16)?);
        let opt_offset = coff
            .checked_add(20)
            .ok_or_else(|| WinmdError::new("overflow"))?;
        let sections_offset = opt_offset
            .checked_add(opt_size)
            .ok_or_else(|| WinmdError::new("overflow"))?;
        if sections_offset > bytes.len() || opt_size < 2 {
            return Err(WinmdError::new("truncated PE optional header"));
        }
        let magic = read_u16(bytes, opt_offset)?;
        let (data_dir_offset, num_rva_offset) = match magic {
            0x010B => (96usize, 92usize),   // PE32
            0x020B => (112usize, 108usize), // PE32+
            _ => {
                return Err(WinmdError::new(format!(
                    "unsupported PE magic 0x{magic:04x}"
                )));
            }
        };
        if opt_size < data_dir_offset + 15 * 8 {
            return Err(WinmdError::new(
                "PE optional header lacks CLR data directory",
            ));
        }
        let num_rva = read_u32(bytes, opt_offset + num_rva_offset)?;
        if num_rva <= 14 {
            return Err(WinmdError::new("PE image has no CLR runtime header entry"));
        }
        let cli_rva = read_u32(bytes, opt_offset + data_dir_offset + 14 * 8)?;
        let cli_size = read_u32(bytes, opt_offset + data_dir_offset + 14 * 8 + 4)?;
        if cli_rva == 0 || cli_size < 72 {
            return Err(WinmdError::new("missing or truncated CLR runtime header"));
        }
        let mut sections = Vec::with_capacity(num_sections);
        for index in 0..num_sections {
            let entry = sections_offset
                .checked_add(index * 40)
                .ok_or_else(|| WinmdError::new("section table overflow"))?;
            if entry.checked_add(40).is_none_or(|end| end > bytes.len()) {
                return Err(WinmdError::new("truncated PE section table"));
            }
            sections.push(Section {
                virtual_size: read_u32(bytes, entry + 8)?,
                virtual_address: read_u32(bytes, entry + 12)?,
                raw_size: read_u32(bytes, entry + 16)?,
                raw_pointer: read_u32(bytes, entry + 20)?,
            });
        }
        let cli_offset = rva_to_offset(&sections, cli_rva, cli_size)?;
        let cli_cb = read_u32(bytes, cli_offset)?;
        if cli_cb < 72 {
            return Err(WinmdError::new("invalid CLI header size"));
        }
        let md_rva = read_u32(bytes, cli_offset + 8)?;
        let md_size = read_u32(bytes, cli_offset + 12)?;
        if md_rva == 0 || md_size < 20 {
            return Err(WinmdError::new("missing or empty CLI metadata root"));
        }
        let md_offset = rva_to_offset(&sections, md_rva, md_size)?;
        let md_end = md_offset
            .checked_add(md_size as usize)
            .ok_or_else(|| WinmdError::new("metadata range overflow"))?;
        let md_bytes = bytes
            .get(md_offset..md_end)
            .ok_or_else(|| WinmdError::new("truncated CLI metadata region"))?;
        Self::read_metadata_root(md_bytes)
    }

    fn read_metadata_root(md: &[u8]) -> Result<Self, WinmdError> {
        // Metadata root signature: 0x424A5342 ("BSJB")
        if read_u32(md, 0)? != 0x424A_5342 {
            return Err(WinmdError::new("missing metadata root signature ('BSJB')"));
        }
        let version_len = read_u32(md, 12)? as usize;
        let after_version = 16usize
            .checked_add(version_len)
            .ok_or_else(|| WinmdError::new("version string overflow"))?;
        // Flags (2) + Streams (2)
        let stream_count = usize::from(read_u16(md, after_version + 2)?);
        let mut cursor = after_version
            .checked_add(4)
            .ok_or_else(|| WinmdError::new("stream header overflow"))?;
        let mut tables_stream: Option<&[u8]> = None;
        let mut strings_stream: Option<&[u8]> = None;
        let mut blobs_stream: Option<&[u8]> = None;
        let mut guids_stream: Option<&[u8]> = None;
        for _ in 0..stream_count {
            let offset = read_u32(md, cursor)? as usize;
            let size = read_u32(md, cursor + 4)? as usize;
            let name_start = cursor + 8;
            let nul = md
                .get(name_start..)
                .and_then(|rest| rest.iter().position(|&b| b == 0))
                .ok_or_else(|| WinmdError::new("unterminated metadata stream name"))?;
            let name = std::str::from_utf8(&md[name_start..name_start + nul])
                .map_err(|_| WinmdError::new("metadata stream name is not valid UTF-8"))?;
            // Stream header name is padded to a 4-byte boundary including the NUL byte.
            let name_bytes = (nul + 1 + 3) & !3;
            cursor = name_start
                .checked_add(name_bytes)
                .ok_or_else(|| WinmdError::new("stream header cursor overflow"))?;
            let end = offset
                .checked_add(size)
                .ok_or_else(|| WinmdError::new("stream slice overflow"))?;
            let data = md
                .get(offset..end)
                .ok_or_else(|| WinmdError::new(format!("stream '{name}' extends past metadata")))?;
            match name {
                "#~" => tables_stream = Some(data),
                "#-" => {
                    return Err(WinmdError::new(
                        "unoptimized #- metadata stream is not supported",
                    ));
                }
                "#Strings" => strings_stream = Some(data),
                "#Blob" => blobs_stream = Some(data),
                "#GUID" => guids_stream = Some(data),
                _ => {}
            }
        }
        let tables = tables_stream.ok_or_else(|| WinmdError::new("missing #~ tables stream"))?;
        let strings = strings_stream.unwrap_or(&[]).to_vec();
        let blobs = blobs_stream.unwrap_or(&[]).to_vec();
        let guids = guids_stream.unwrap_or(&[]).to_vec();
        Self::read_tables(tables, strings, blobs, guids)
    }

    fn read_tables(
        tables: &[u8],
        strings: Vec<u8>,
        blobs: Vec<u8>,
        guids: Vec<u8>,
    ) -> Result<Self, WinmdError> {
        let mut cur = Cursor::new(tables);
        let _reserved = cur.u32()?;
        let _major = cur.u8()?;
        let _minor = cur.u8()?;
        let heap_sizes = cur.u8()?;
        let _reserved2 = cur.u8()?;
        let valid = cur.u64()?;
        let _sorted = cur.u64()?;
        let str_wide = heap_sizes & 0x01 != 0;
        let guid_wide = heap_sizes & 0x02 != 0;
        let blob_wide = heap_sizes & 0x04 != 0;
        let has_extra_data = heap_sizes & 0x40 != 0;

        let mut row_counts = [0u32; TABLE_COUNT];
        for id in 0..64usize {
            if (valid >> id) & 1 != 0 {
                let count = cur.u32()?;
                let Some(slot) = row_counts.get_mut(id) else {
                    return Err(WinmdError::new(format!(
                        "unsupported metadata table 0x{id:02x}"
                    )));
                };
                *slot = count;
            }
        }
        if has_extra_data {
            let _extra = cur.u32()?;
        }

        let s = if str_wide { 4usize } else { 2 };
        let g = if guid_wide { 4usize } else { 2 };
        let b = if blob_wide { 4usize } else { 2 };
        let t_sz = |id: usize| {
            if simple_wide(&row_counts, id) {
                4usize
            } else {
                2
            }
        };
        let c_sz = |bits: u32, ids: &[usize]| {
            if coded_wide(&row_counts, bits, ids) {
                4usize
            } else {
                2
            }
        };

        let type_def_or_ref_wide =
            coded_wide(&row_counts, 2, &[T_TYPE_DEF, T_TYPE_REF, T_TYPE_SPEC]);
        let has_constant_wide = coded_wide(&row_counts, 2, &[T_FIELD, T_PARAM, T_PROPERTY]);
        let has_custom_attr_wide = coded_wide(&row_counts, 5, &HAS_CUSTOM_ATTRIBUTE_TABLES);
        let member_ref_parent_wide = coded_wide(
            &row_counts,
            3,
            &[
                T_TYPE_DEF,
                T_TYPE_REF,
                T_MODULE_REF,
                T_METHOD_DEF,
                T_TYPE_SPEC,
            ],
        );
        let member_forwarded_wide = coded_wide(&row_counts, 1, &[T_FIELD, T_METHOD_DEF]);
        let custom_attr_type_wide = coded_wide(&row_counts, 3, &[T_METHOD_DEF, T_MEMBER_REF]);
        let resolution_scope_wide = coded_wide(
            &row_counts,
            2,
            &[T_MODULE, T_MODULE_REF, T_ASSEMBLY_REF, T_TYPE_REF],
        );

        let type_def_or_ref_sz = if type_def_or_ref_wide { 4 } else { 2 };
        let has_field_marshal_sz = c_sz(1, &[T_FIELD, T_PARAM]);
        let has_decl_sec_sz = c_sz(2, &[T_TYPE_DEF, T_METHOD_DEF, T_ASSEMBLY]);
        let has_semantics_sz = c_sz(1, &[T_EVENT, T_PROPERTY]);
        let method_def_or_ref_sz = c_sz(1, &[T_METHOD_DEF, T_MEMBER_REF]);
        let implementation_sz = c_sz(2, &[T_FILE, T_ASSEMBLY_REF, T_EXPORTED_TYPE]);
        let type_or_method_def_sz = c_sz(1, &[T_TYPE_DEF, T_METHOD_DEF]);

        let mut type_refs = Vec::new();
        let mut type_defs = Vec::new();
        let mut fields = Vec::new();
        let mut method_defs = Vec::new();
        let mut params = Vec::new();
        let mut interface_impls = Vec::new();
        let mut member_refs = Vec::new();
        let mut constants = Vec::new();
        let mut custom_attributes = Vec::new();
        let mut class_layouts = Vec::new();
        let mut field_layouts = Vec::new();
        let mut module_refs = Vec::new();
        let mut type_specs = Vec::new();
        let mut impl_maps = Vec::new();
        let mut nested_classes = Vec::new();

        let skip_table =
            |cur: &mut Cursor<'_>, rows: u32, row_size: usize| -> Result<(), WinmdError> {
                let total = (rows as usize)
                    .checked_mul(row_size)
                    .ok_or_else(|| WinmdError::new("table byte length overflow"))?;
                cur.take(total)?;
                Ok(())
            };
        let check_capacity =
            |cur: &Cursor<'_>, rows: u32, row_size: usize| -> Result<usize, WinmdError> {
                let n = rows as usize;
                let needed = n
                    .checked_mul(row_size)
                    .ok_or_else(|| WinmdError::new("table byte length overflow"))?;
                if needed > cur.remaining() {
                    return Err(WinmdError::new(
                        "table row count exceeds metadata stream size",
                    ));
                }
                Ok(n)
            };

        for id in 0..TABLE_COUNT {
            let count = row_counts[id];
            if count == 0 {
                continue;
            }
            match id {
                T_MODULE => skip_table(&mut cur, count, 2 + s + g + g + g)?,
                T_TYPE_REF => {
                    let row_size = (if resolution_scope_wide { 4 } else { 2 }) + s + s;
                    type_refs.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let resolution_scope = cur.index(resolution_scope_wide)?;
                        let name = cur.index(str_wide)?;
                        let namespace = cur.index(str_wide)?;
                        type_refs.push(TypeRefRow {
                            resolution_scope,
                            name,
                            namespace,
                        });
                    }
                }
                T_TYPE_DEF => {
                    let f_wide = simple_wide(&row_counts, T_FIELD);
                    let m_wide = simple_wide(&row_counts, T_METHOD_DEF);
                    let row_size =
                        4 + s + s + type_def_or_ref_sz + t_sz(T_FIELD) + t_sz(T_METHOD_DEF);
                    type_defs.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let flags = cur.u32()?;
                        let name = cur.index(str_wide)?;
                        let namespace = cur.index(str_wide)?;
                        let extends =
                            decode_type_def_or_ref(cur.index(type_def_or_ref_wide)?, &row_counts)?;
                        let field_list =
                            check_list_start(cur.index(f_wide)?, row_counts[T_FIELD], "FieldList")?;
                        let method_list = check_list_start(
                            cur.index(m_wide)?,
                            row_counts[T_METHOD_DEF],
                            "MethodList",
                        )?;
                        type_defs.push(TypeDefRow {
                            flags,
                            name,
                            namespace,
                            extends,
                            field_list,
                            method_list,
                        });
                    }
                }
                T_FIELD_PTR => skip_table(&mut cur, count, t_sz(T_FIELD))?,
                T_FIELD => {
                    fields.reserve(check_capacity(&cur, count, 2 + s + b)?);
                    for _ in 0..count {
                        let flags = cur.u16()?;
                        let name = cur.index(str_wide)?;
                        let signature = cur.index(blob_wide)?;
                        fields.push(FieldRow {
                            flags,
                            name,
                            signature,
                        });
                    }
                }
                T_METHOD_PTR => skip_table(&mut cur, count, t_sz(T_METHOD_DEF))?,
                T_METHOD_DEF => {
                    let p_wide = simple_wide(&row_counts, T_PARAM);
                    let row_size = 4 + 2 + 2 + s + b + t_sz(T_PARAM);
                    method_defs.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let rva = cur.u32()?;
                        let impl_flags = cur.u16()?;
                        let flags = cur.u16()?;
                        let name = cur.index(str_wide)?;
                        let signature = cur.index(blob_wide)?;
                        let param_list =
                            check_list_start(cur.index(p_wide)?, row_counts[T_PARAM], "ParamList")?;
                        method_defs.push(MethodDefRow {
                            rva,
                            impl_flags,
                            flags,
                            name,
                            signature,
                            param_list,
                        });
                    }
                }
                T_PARAM_PTR => skip_table(&mut cur, count, t_sz(T_PARAM))?,
                T_PARAM => {
                    params.reserve(check_capacity(&cur, count, 2 + 2 + s)?);
                    for _ in 0..count {
                        let flags = cur.u16()?;
                        let sequence = cur.u16()?;
                        let name = cur.index(str_wide)?;
                        params.push(ParamRow {
                            flags,
                            sequence,
                            name,
                        });
                    }
                }
                T_INTERFACE_IMPL => {
                    let td_wide = simple_wide(&row_counts, T_TYPE_DEF);
                    let row_size = t_sz(T_TYPE_DEF) + type_def_or_ref_sz;
                    interface_impls.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let class = check_row(
                            cur.index(td_wide)?,
                            row_counts[T_TYPE_DEF],
                            "InterfaceImpl.Class",
                        )?;
                        let interface =
                            decode_type_def_or_ref(cur.index(type_def_or_ref_wide)?, &row_counts)?;
                        interface_impls.push(InterfaceImplRow { class, interface });
                    }
                }
                T_MEMBER_REF => {
                    let row_size = (if member_ref_parent_wide { 4 } else { 2 }) + s + b;
                    member_refs.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let class = decode_member_ref_parent(
                            cur.index(member_ref_parent_wide)?,
                            &row_counts,
                        )?;
                        let name = cur.index(str_wide)?;
                        let signature = cur.index(blob_wide)?;
                        member_refs.push(MemberRefRow {
                            class,
                            name,
                            signature,
                        });
                    }
                }
                T_CONSTANT => {
                    let row_size = 2 + (if has_constant_wide { 4 } else { 2 }) + b;
                    constants.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let element_type = cur.u8()?;
                        let _pad = cur.u8()?;
                        let parent =
                            decode_has_constant(cur.index(has_constant_wide)?, &row_counts)?;
                        let value = cur.index(blob_wide)?;
                        constants.push(ConstantRow {
                            element_type,
                            parent,
                            value,
                        });
                    }
                }
                T_CUSTOM_ATTRIBUTE => {
                    let row_size = (if has_custom_attr_wide { 4 } else { 2 })
                        + (if custom_attr_type_wide { 4 } else { 2 })
                        + b;
                    custom_attributes.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let parent = decode_has_custom_attribute(
                            cur.index(has_custom_attr_wide)?,
                            &row_counts,
                        )?;
                        let ctor = decode_custom_attribute_type(
                            cur.index(custom_attr_type_wide)?,
                            &row_counts,
                        )?;
                        let value = cur.index(blob_wide)?;
                        custom_attributes.push(CustomAttributeRow {
                            parent,
                            ctor,
                            value,
                        });
                    }
                }
                T_FIELD_MARSHAL => skip_table(&mut cur, count, has_field_marshal_sz + b)?,
                T_DECL_SECURITY => skip_table(&mut cur, count, 2 + has_decl_sec_sz + b)?,
                T_CLASS_LAYOUT => {
                    let td_wide = simple_wide(&row_counts, T_TYPE_DEF);
                    let row_size = 2 + 4 + t_sz(T_TYPE_DEF);
                    class_layouts.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let packing_size = cur.u16()?;
                        let class_size = cur.u32()?;
                        let parent = check_row(
                            cur.index(td_wide)?,
                            row_counts[T_TYPE_DEF],
                            "ClassLayout.Parent",
                        )?;
                        class_layouts.push(ClassLayoutRow {
                            packing_size,
                            class_size,
                            parent,
                        });
                    }
                }
                T_FIELD_LAYOUT => {
                    let f_wide = simple_wide(&row_counts, T_FIELD);
                    let row_size = 4 + t_sz(T_FIELD);
                    field_layouts.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let offset = cur.u32()?;
                        let field = check_row(
                            cur.index(f_wide)?,
                            row_counts[T_FIELD],
                            "FieldLayout.Field",
                        )?;
                        field_layouts.push(FieldLayoutRow { offset, field });
                    }
                }
                T_STAND_ALONE_SIG => skip_table(&mut cur, count, b)?,
                T_EVENT_MAP => skip_table(&mut cur, count, t_sz(T_TYPE_DEF) + t_sz(T_EVENT))?,
                T_EVENT_PTR => skip_table(&mut cur, count, t_sz(T_EVENT))?,
                T_EVENT => skip_table(&mut cur, count, 2 + s + type_def_or_ref_sz)?,
                T_PROPERTY_MAP => skip_table(&mut cur, count, t_sz(T_TYPE_DEF) + t_sz(T_PROPERTY))?,
                T_PROPERTY_PTR => skip_table(&mut cur, count, t_sz(T_PROPERTY))?,
                T_PROPERTY => skip_table(&mut cur, count, 2 + s + b)?,
                T_METHOD_SEMANTICS => {
                    skip_table(&mut cur, count, 2 + t_sz(T_METHOD_DEF) + has_semantics_sz)?
                }
                T_METHOD_IMPL => skip_table(
                    &mut cur,
                    count,
                    t_sz(T_TYPE_DEF) + method_def_or_ref_sz + method_def_or_ref_sz,
                )?,
                T_MODULE_REF => {
                    module_refs.reserve(check_capacity(&cur, count, s)?);
                    for _ in 0..count {
                        let name = cur.index(str_wide)?;
                        module_refs.push(ModuleRefRow { name });
                    }
                }
                T_TYPE_SPEC => {
                    type_specs.reserve(check_capacity(&cur, count, b)?);
                    for _ in 0..count {
                        let signature = cur.index(blob_wide)?;
                        type_specs.push(TypeSpecRow { signature });
                    }
                }
                T_IMPL_MAP => {
                    let mr_wide = simple_wide(&row_counts, T_MODULE_REF);
                    let row_size =
                        2 + (if member_forwarded_wide { 4 } else { 2 }) + s + t_sz(T_MODULE_REF);
                    impl_maps.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let mapping_flags = cur.u16()?;
                        let member_forwarded = decode_member_forwarded(
                            cur.index(member_forwarded_wide)?,
                            &row_counts,
                        )?;
                        let import_name = cur.index(str_wide)?;
                        let import_scope = check_row(
                            cur.index(mr_wide)?,
                            row_counts[T_MODULE_REF],
                            "ImplMap.ImportScope",
                        )?;
                        impl_maps.push(ImplMapRow {
                            mapping_flags,
                            member_forwarded,
                            import_name,
                            import_scope,
                        });
                    }
                }
                T_FIELD_RVA => skip_table(&mut cur, count, 4 + t_sz(T_FIELD))?,
                T_ENC_LOG => skip_table(&mut cur, count, 8)?,
                T_ENC_MAP => skip_table(&mut cur, count, 4)?,
                T_ASSEMBLY => skip_table(&mut cur, count, 4 + 8 + 4 + b + s + s)?,
                T_ASSEMBLY_PROCESSOR => skip_table(&mut cur, count, 4)?,
                T_ASSEMBLY_OS => skip_table(&mut cur, count, 12)?,
                T_ASSEMBLY_REF => skip_table(&mut cur, count, 8 + 4 + b + s + s + b)?,
                T_ASSEMBLY_REF_PROCESSOR => skip_table(&mut cur, count, 4 + t_sz(T_ASSEMBLY_REF))?,
                T_ASSEMBLY_REF_OS => skip_table(&mut cur, count, 12 + t_sz(T_ASSEMBLY_REF))?,
                T_FILE => skip_table(&mut cur, count, 4 + s + b)?,
                T_EXPORTED_TYPE => skip_table(&mut cur, count, 4 + 4 + s + s + implementation_sz)?,
                T_MANIFEST_RESOURCE => skip_table(&mut cur, count, 4 + 4 + s + implementation_sz)?,
                T_NESTED_CLASS => {
                    let td_wide = simple_wide(&row_counts, T_TYPE_DEF);
                    let row_size = t_sz(T_TYPE_DEF) * 2;
                    nested_classes.reserve(check_capacity(&cur, count, row_size)?);
                    for _ in 0..count {
                        let nested = check_row(
                            cur.index(td_wide)?,
                            row_counts[T_TYPE_DEF],
                            "NestedClass.NestedClass",
                        )?;
                        let enclosing = check_row(
                            cur.index(td_wide)?,
                            row_counts[T_TYPE_DEF],
                            "NestedClass.EnclosingClass",
                        )?;
                        nested_classes.push(NestedClassRow { nested, enclosing });
                    }
                }
                T_GENERIC_PARAM => skip_table(&mut cur, count, 2 + 2 + type_or_method_def_sz + s)?,
                T_METHOD_SPEC => skip_table(&mut cur, count, method_def_or_ref_sz + b)?,
                T_GENERIC_PARAM_CONSTRAINT => {
                    skip_table(&mut cur, count, t_sz(T_GENERIC_PARAM) + type_def_or_ref_sz)?
                }
                _ => unreachable!(),
            }
        }

        // Validate monotonic list pointers for TypeDef.field_list, TypeDef.method_list, and MethodDef.param_list.
        for pair in type_defs.windows(2) {
            if pair[1].field_list < pair[0].field_list {
                return Err(WinmdError::new("TypeDef.FieldList is not monotonic"));
            }
            if pair[1].method_list < pair[0].method_list {
                return Err(WinmdError::new("TypeDef.MethodList is not monotonic"));
            }
        }
        for pair in method_defs.windows(2) {
            if pair[1].param_list < pair[0].param_list {
                return Err(WinmdError::new("MethodDef.ParamList is not monotonic"));
            }
        }

        let mut attrs_by_parent: BTreeMap<AttrParent, Vec<usize>> = BTreeMap::new();
        for (idx, row) in custom_attributes.iter().enumerate() {
            attrs_by_parent.entry(row.parent).or_default().push(idx);
        }
        let mut impl_map_by_method = BTreeMap::new();
        for (idx, row) in impl_maps.iter().enumerate() {
            if let MemberForwarded::MethodDef(method_row) = row.member_forwarded {
                impl_map_by_method.insert(method_row, idx);
            }
        }
        let mut class_layout_by_type = BTreeMap::new();
        for (idx, row) in class_layouts.iter().enumerate() {
            class_layout_by_type.insert(row.parent, idx);
        }
        let mut field_layout_by_field = BTreeMap::new();
        for (idx, row) in field_layouts.iter().enumerate() {
            field_layout_by_field.insert(row.field, idx);
        }
        let mut constant_by_field = BTreeMap::new();
        for (idx, row) in constants.iter().enumerate() {
            if let ConstantParent::Field(field_row) = row.parent {
                constant_by_field.insert(field_row, idx);
            }
        }
        let mut interfaces_by_type: BTreeMap<u32, Vec<TypeDefOrRef>> = BTreeMap::new();
        for row in &interface_impls {
            interfaces_by_type
                .entry(row.class)
                .or_default()
                .push(row.interface);
        }
        let mut enclosing_by_nested = BTreeMap::new();
        for row in &nested_classes {
            enclosing_by_nested.insert(row.nested, row.enclosing);
        }

        Ok(Self {
            strings,
            blobs,
            guids,
            type_refs,
            type_defs,
            fields,
            method_defs,
            params,
            interface_impls,
            member_refs,
            constants,
            custom_attributes,
            class_layouts,
            field_layouts,
            module_refs,
            type_specs,
            impl_maps,
            nested_classes,
            attrs_by_parent,
            impl_map_by_method,
            class_layout_by_type,
            field_layout_by_field,
            constant_by_field,
            interfaces_by_type,
            enclosing_by_nested,
        })
    }

    /// Reads a NUL-terminated UTF-8 string from `#Strings`.
    pub fn string(&self, index: u32) -> Result<&str, WinmdError> {
        let start = index as usize;
        if start == 0 {
            return Ok("");
        }
        let rest = self
            .strings
            .get(start..)
            .ok_or_else(|| WinmdError::new("string heap index out of bounds"))?;
        let end = rest
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| WinmdError::new("unterminated string in #Strings heap"))?;
        std::str::from_utf8(&rest[..end])
            .map_err(|_| WinmdError::new("non-UTF-8 string in #Strings heap"))
    }

    /// Reads a length-prefixed slice from `#Blob`.
    pub fn blob(&self, index: u32) -> Result<&[u8], WinmdError> {
        let start = index as usize;
        if start == 0 {
            return Ok(&[]);
        }
        let rest = self
            .blobs
            .get(start..)
            .ok_or_else(|| WinmdError::new("blob heap index out of bounds"))?;
        let mut cur = Cursor::new(rest);
        let len = cur.compressed_u32()? as usize;
        cur.take(len)
    }

    /// Reads a 1-based 16-byte GUID from `#GUID`.
    pub fn guid(&self, index: u32) -> Result<[u8; 16], WinmdError> {
        if index == 0 {
            return Err(WinmdError::new("GUID index 0 is null"));
        }
        let start = ((index - 1) as usize)
            .checked_mul(16)
            .ok_or_else(|| WinmdError::new("GUID offset overflow"))?;
        let slice = self
            .guids
            .get(start..start + 16)
            .ok_or_else(|| WinmdError::new("GUID heap index out of bounds"))?;
        let mut out = [0u8; 16];
        out.copy_from_slice(slice);
        Ok(out)
    }

    pub fn type_def(&self, row: u32) -> Result<&TypeDefRow, WinmdError> {
        row.checked_sub(1)
            .and_then(|i| self.type_defs.get(i as usize))
            .ok_or_else(|| WinmdError::new(format!("TypeDef row {row} out of bounds")))
    }

    pub fn type_ref(&self, row: u32) -> Result<&TypeRefRow, WinmdError> {
        row.checked_sub(1)
            .and_then(|i| self.type_refs.get(i as usize))
            .ok_or_else(|| WinmdError::new(format!("TypeRef row {row} out of bounds")))
    }

    pub fn field(&self, row: u32) -> Result<&FieldRow, WinmdError> {
        row.checked_sub(1)
            .and_then(|i| self.fields.get(i as usize))
            .ok_or_else(|| WinmdError::new(format!("Field row {row} out of bounds")))
    }

    pub fn method_def(&self, row: u32) -> Result<&MethodDefRow, WinmdError> {
        row.checked_sub(1)
            .and_then(|i| self.method_defs.get(i as usize))
            .ok_or_else(|| WinmdError::new(format!("MethodDef row {row} out of bounds")))
    }

    pub fn param(&self, row: u32) -> Result<&ParamRow, WinmdError> {
        row.checked_sub(1)
            .and_then(|i| self.params.get(i as usize))
            .ok_or_else(|| WinmdError::new(format!("Param row {row} out of bounds")))
    }

    pub fn module_ref(&self, row: u32) -> Result<&ModuleRefRow, WinmdError> {
        row.checked_sub(1)
            .and_then(|i| self.module_refs.get(i as usize))
            .ok_or_else(|| WinmdError::new(format!("ModuleRef row {row} out of bounds")))
    }

    /// 1-based inclusive..exclusive range of Field rows belonging to `type_row` (1-based).
    pub fn type_def_field_range(&self, type_row: u32) -> Result<std::ops::Range<u32>, WinmdError> {
        let td = self.type_def(type_row)?;
        let end = match self.type_defs.get(type_row as usize) {
            Some(next) => next.field_list,
            None => (self.fields.len() as u32) + 1,
        };
        Ok(td.field_list..end)
    }

    /// 1-based inclusive..exclusive range of MethodDef rows belonging to `type_row` (1-based).
    pub fn type_def_method_range(&self, type_row: u32) -> Result<std::ops::Range<u32>, WinmdError> {
        let td = self.type_def(type_row)?;
        let end = match self.type_defs.get(type_row as usize) {
            Some(next) => next.method_list,
            None => (self.method_defs.len() as u32) + 1,
        };
        Ok(td.method_list..end)
    }

    /// 1-based inclusive..exclusive range of Param rows belonging to `method_row` (1-based).
    pub fn method_def_param_range(
        &self,
        method_row: u32,
    ) -> Result<std::ops::Range<u32>, WinmdError> {
        let md = self.method_def(method_row)?;
        let end = match self.method_defs.get(method_row as usize) {
            Some(next) => next.param_list,
            None => (self.params.len() as u32) + 1,
        };
        Ok(md.param_list..end)
    }

    /// Returns `(namespace, name)` of a `TypeDefOrRef`.
    pub fn type_name(&self, tdr: TypeDefOrRef) -> Result<(&str, &str), WinmdError> {
        match tdr {
            TypeDefOrRef::TypeDef(r) => {
                let td = self.type_def(r)?;
                Ok((self.string(td.namespace)?, self.string(td.name)?))
            }
            TypeDefOrRef::TypeRef(r) => {
                let tr = self.type_ref(r)?;
                Ok((self.string(tr.namespace)?, self.string(tr.name)?))
            }
            TypeDefOrRef::TypeSpec(_) | TypeDefOrRef::Null => Ok(("", "")),
        }
    }

    pub fn impl_map_for_method(&self, method_row: u32) -> Option<&ImplMapRow> {
        self.impl_map_by_method
            .get(&method_row)
            .map(|&idx| &self.impl_maps[idx])
    }

    pub fn class_layout_for_type(&self, type_row: u32) -> Option<&ClassLayoutRow> {
        self.class_layout_by_type
            .get(&type_row)
            .map(|&idx| &self.class_layouts[idx])
    }

    pub fn field_layout_for_field(&self, field_row: u32) -> Option<&FieldLayoutRow> {
        self.field_layout_by_field
            .get(&field_row)
            .map(|&idx| &self.field_layouts[idx])
    }

    pub fn interfaces_for_type(&self, type_row: u32) -> &[TypeDefOrRef] {
        self.interfaces_by_type
            .get(&type_row)
            .map_or(&[], Vec::as_slice)
    }

    pub fn enclosing_type(&self, nested_row: u32) -> Option<u32> {
        self.enclosing_by_nested.get(&nested_row).copied()
    }

    pub fn is_nested_type(&self, type_row: u32) -> bool {
        self.enclosing_by_nested.contains_key(&type_row)
    }

    /// Reads the `Constant` table value of a field, if present.
    pub fn constant_for_field(&self, field_row: u32) -> Result<Option<ConstantValue>, WinmdError> {
        let Some(&idx) = self.constant_by_field.get(&field_row) else {
            return Ok(None);
        };
        let row = &self.constants[idx];
        let blob = self.blob(row.value)?;
        let mut cur = Cursor::new(blob);
        let value = match row.element_type {
            ELEMENT_TYPE_BOOLEAN => ConstantValue::Bool(cur.u8()? != 0),
            ELEMENT_TYPE_CHAR => ConstantValue::Char(cur.u16()?),
            ELEMENT_TYPE_I1 => ConstantValue::I1(cur.u8()? as i8),
            ELEMENT_TYPE_U1 => ConstantValue::U1(cur.u8()?),
            ELEMENT_TYPE_I2 => ConstantValue::I2(cur.u16()? as i16),
            ELEMENT_TYPE_U2 => ConstantValue::U2(cur.u16()?),
            ELEMENT_TYPE_I4 => ConstantValue::I4(cur.u32()? as i32),
            ELEMENT_TYPE_U4 => ConstantValue::U4(cur.u32()?),
            ELEMENT_TYPE_I8 => ConstantValue::I8(cur.u64()? as i64),
            ELEMENT_TYPE_U8 => ConstantValue::U8(cur.u64()?),
            ELEMENT_TYPE_R4 => ConstantValue::R4(f32::from_bits(cur.u32()?)),
            ELEMENT_TYPE_R8 => ConstantValue::R8(f64::from_bits(cur.u64()?)),
            ELEMENT_TYPE_STRING => {
                if blob.len() % 2 != 0 {
                    return Err(WinmdError::new(
                        "UTF-16 string constant has odd byte length",
                    ));
                }
                let units: Vec<u16> = blob
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                ConstantValue::String(String::from_utf16_lossy(&units))
            }
            ELEMENT_TYPE_CLASS => ConstantValue::Null,
            other => {
                return Err(WinmdError::new(format!(
                    "unsupported Constant element type 0x{other:02x}"
                )));
            }
        };
        Ok(Some(value))
    }

    /// Decodes a `FieldSig` blob (II.23.2.4).
    pub fn decode_field_sig(&self, blob_index: u32) -> Result<SigType, WinmdError> {
        let blob = self.blob(blob_index)?;
        let mut cur = Cursor::new(blob);
        let prolog = cur.u8()?;
        if prolog != 0x06 {
            return Err(WinmdError::new(format!(
                "invalid field signature prolog 0x{prolog:02x}"
            )));
        }
        self.decode_sig_type(&mut cur, 0)
    }

    /// Decodes a `MethodDefSig` or `MemberRefSig` blob (II.23.2.1 / II.23.2.2).
    pub fn decode_method_sig(&self, blob_index: u32) -> Result<MethodSig, WinmdError> {
        let blob = self.blob(blob_index)?;
        let mut cur = Cursor::new(blob);
        let calling_convention = cur.u8()?;
        let has_this = calling_convention & CALL_CONV_HASTHIS != 0;
        let kind = calling_convention & CALL_CONV_MASK;
        let vararg = kind == CALL_CONV_VARARG;
        if calling_convention & 0x10 != 0 {
            // GENERIC: skip GenParamCount
            let _gen_count = cur.compressed_u32()?;
        }
        let param_count = cur.compressed_u32()? as usize;
        if param_count > 1024 {
            return Err(WinmdError::new(
                "method signature parameter count exceeds 1024",
            ));
        }
        let ret = self.decode_sig_type(&mut cur, 0)?;
        let mut params = Vec::with_capacity(param_count);
        for _ in 0..param_count {
            // Skip SENTINEL (0x41) in VARARG signatures.
            if cur.bytes.get(cur.pos) == Some(&0x41) {
                cur.pos += 1;
            }
            params.push(self.decode_sig_type(&mut cur, 0)?);
        }
        Ok(MethodSig {
            calling_convention,
            has_this,
            vararg,
            ret,
            params,
        })
    }

    fn decode_type_def_or_ref_compressed(
        &self,
        cur: &mut Cursor<'_>,
    ) -> Result<TypeDefOrRef, WinmdError> {
        let raw = cur.compressed_u32()?;
        let tag = raw & 0x03;
        let row = raw >> 2;
        if row == 0 {
            return Ok(TypeDefOrRef::Null);
        }
        match tag {
            0 => {
                check_row(row, self.type_defs.len() as u32, "Sig TypeDef")?;
                Ok(TypeDefOrRef::TypeDef(row))
            }
            1 => {
                check_row(row, self.type_refs.len() as u32, "Sig TypeRef")?;
                Ok(TypeDefOrRef::TypeRef(row))
            }
            2 => {
                check_row(row, self.type_specs.len() as u32, "Sig TypeSpec")?;
                Ok(TypeDefOrRef::TypeSpec(row))
            }
            _ => Err(WinmdError::new("invalid signature TypeDefOrRef tag")),
        }
    }

    fn decode_sig_type(&self, cur: &mut Cursor<'_>, depth: usize) -> Result<SigType, WinmdError> {
        if depth >= MAX_SIGNATURE_DEPTH {
            return Err(WinmdError::new("signature nesting exceeds maximum depth"));
        }
        loop {
            let elem = cur.u8()?;
            match elem {
                ELEMENT_TYPE_CMOD_REQD | ELEMENT_TYPE_CMOD_OPT => {
                    let _ = self.decode_type_def_or_ref_compressed(cur)?;
                    continue;
                }
                ELEMENT_TYPE_PINNED => continue,
                ELEMENT_TYPE_VOID => return Ok(SigType::Void),
                ELEMENT_TYPE_BOOLEAN => return Ok(SigType::Bool),
                ELEMENT_TYPE_CHAR => return Ok(SigType::Char),
                ELEMENT_TYPE_I1 => return Ok(SigType::I1),
                ELEMENT_TYPE_U1 => return Ok(SigType::U1),
                ELEMENT_TYPE_I2 => return Ok(SigType::I2),
                ELEMENT_TYPE_U2 => return Ok(SigType::U2),
                ELEMENT_TYPE_I4 => return Ok(SigType::I4),
                ELEMENT_TYPE_U4 => return Ok(SigType::U4),
                ELEMENT_TYPE_I8 => return Ok(SigType::I8),
                ELEMENT_TYPE_U8 => return Ok(SigType::U8),
                ELEMENT_TYPE_R4 => return Ok(SigType::R4),
                ELEMENT_TYPE_R8 => return Ok(SigType::R8),
                ELEMENT_TYPE_STRING => return Ok(SigType::String),
                ELEMENT_TYPE_I => return Ok(SigType::IntPtr),
                ELEMENT_TYPE_U => return Ok(SigType::UIntPtr),
                ELEMENT_TYPE_OBJECT => return Ok(SigType::Object),
                ELEMENT_TYPE_PTR => {
                    let inner = self.decode_sig_type(cur, depth + 1)?;
                    return Ok(SigType::Ptr(Box::new(inner)));
                }
                ELEMENT_TYPE_BYREF => {
                    let inner = self.decode_sig_type(cur, depth + 1)?;
                    return Ok(SigType::ByRef(Box::new(inner)));
                }
                ELEMENT_TYPE_VALUETYPE => {
                    let tdr = self.decode_type_def_or_ref_compressed(cur)?;
                    return Ok(SigType::ValueType(tdr));
                }
                ELEMENT_TYPE_CLASS => {
                    let tdr = self.decode_type_def_or_ref_compressed(cur)?;
                    return Ok(SigType::Class(tdr));
                }
                ELEMENT_TYPE_ARRAY => {
                    let element = self.decode_sig_type(cur, depth + 1)?;
                    let rank = cur.compressed_u32()?;
                    let num_sizes = cur.compressed_u32()? as usize;
                    if num_sizes > 32 {
                        return Err(WinmdError::new("array signature num_sizes exceeds 32"));
                    }
                    let mut sizes = Vec::with_capacity(num_sizes);
                    for _ in 0..num_sizes {
                        sizes.push(cur.compressed_u32()?);
                    }
                    let num_lo_bounds = cur.compressed_u32()? as usize;
                    if num_lo_bounds > 32 {
                        return Err(WinmdError::new("array signature num_lo_bounds exceeds 32"));
                    }
                    let mut lo_bounds = Vec::with_capacity(num_lo_bounds);
                    for _ in 0..num_lo_bounds {
                        lo_bounds.push(cur.compressed_i32()?);
                    }
                    return Ok(SigType::Array {
                        element: Box::new(element),
                        rank,
                        sizes,
                        lo_bounds,
                    });
                }
                ELEMENT_TYPE_SZARRAY => {
                    let element = self.decode_sig_type(cur, depth + 1)?;
                    return Ok(SigType::SzArray(Box::new(element)));
                }
                ELEMENT_TYPE_FNPTR => {
                    // Consume nested method signature
                    let cc = cur.u8()?;
                    if cc & 0x10 != 0 {
                        let _ = cur.compressed_u32()?;
                    }
                    let count = cur.compressed_u32()? as usize;
                    if count > 1024 {
                        return Err(WinmdError::new(
                            "fnptr signature parameter count exceeds 1024",
                        ));
                    }
                    let _ = self.decode_sig_type(cur, depth + 1)?;
                    for _ in 0..count {
                        if cur.bytes.get(cur.pos) == Some(&0x41) {
                            cur.pos += 1;
                        }
                        let _ = self.decode_sig_type(cur, depth + 1)?;
                    }
                    return Ok(SigType::FnPtr);
                }
                ELEMENT_TYPE_TYPEDBYREF => return Ok(SigType::Unsupported(elem)),
                // Generic instantiations / variables — consume their payload so callers can skip cleanly.
                0x13 | 0x1E => {
                    let _ = cur.compressed_u32()?;
                    return Ok(SigType::Unsupported(elem));
                }
                0x15 => {
                    let _ = self.decode_sig_type(cur, depth + 1)?;
                    let arg_count = cur.compressed_u32()? as usize;
                    if arg_count > 64 {
                        return Err(WinmdError::new(
                            "generic instantiation exceeds 64 type arguments",
                        ));
                    }
                    for _ in 0..arg_count {
                        let _ = self.decode_sig_type(cur, depth + 1)?;
                    }
                    return Ok(SigType::Unsupported(elem));
                }
                other => return Ok(SigType::Unsupported(other)),
            }
        }
    }

    /// Resolves a CustomAttribute constructor to `(namespace, type_name, signature_blob)`.
    fn attr_ctor_info(&self, ctor: CustomAttributeCtor) -> Result<(&str, &str, u32), WinmdError> {
        match ctor {
            CustomAttributeCtor::MethodDef(row) => {
                let md = self.method_def(row)?;
                // Find the owning TypeDef via binary search on method_list.
                let idx = self
                    .type_defs
                    .partition_point(|td| td.method_list <= row)
                    .checked_sub(1)
                    .ok_or_else(|| WinmdError::new("MethodDef has no declaring TypeDef"))?;
                let td = &self.type_defs[idx];
                Ok((
                    self.string(td.namespace)?,
                    self.string(td.name)?,
                    md.signature,
                ))
            }
            CustomAttributeCtor::MemberRef(row) => {
                let mr = row
                    .checked_sub(1)
                    .and_then(|i| self.member_refs.get(i as usize))
                    .ok_or_else(|| WinmdError::new("MemberRef row out of bounds"))?;
                let (ns, name) = match mr.class {
                    MemberRefParent::TypeRef(r) => {
                        let tr = self.type_ref(r)?;
                        (self.string(tr.namespace)?, self.string(tr.name)?)
                    }
                    MemberRefParent::TypeDef(r) => {
                        let td = self.type_def(r)?;
                        (self.string(td.namespace)?, self.string(td.name)?)
                    }
                    _ => ("", ""),
                };
                Ok((ns, name, mr.signature))
            }
        }
    }

    /// Resolves an enum underlying primitive type when a CustomAttribute constructor or named
    /// argument has an enum `VALUETYPE` (for example `CallingConvention` or `Architecture`).
    /// Accepts only primitive integer / char / bool types so a corrupt self-referential `value__`
    /// field cannot cause unbounded recursion.
    fn enum_underlying_type(&self, tdr: TypeDefOrRef) -> Option<SigType> {
        let TypeDefOrRef::TypeDef(row) = tdr else {
            // Known BCL / Win32 metadata enums referenced by TypeRef are 32-bit ints.
            return Some(SigType::I4);
        };
        let range = self.type_def_field_range(row).ok()?;
        for field_row in range {
            let f = self.field(field_row).ok()?;
            if f.flags & FIELD_ATTR_STATIC == 0 && self.string(f.name).ok() == Some("value__") {
                let sig = self.decode_field_sig(f.signature).ok()?;
                return matches!(
                    sig,
                    SigType::Bool
                        | SigType::Char
                        | SigType::I1
                        | SigType::U1
                        | SigType::I2
                        | SigType::U2
                        | SigType::I4
                        | SigType::U4
                        | SigType::I8
                        | SigType::U8
                )
                .then_some(sig);
            }
        }
        None
    }

    fn decode_attr_value(
        &self,
        ty: &SigType,
        cur: &mut Cursor<'_>,
    ) -> Result<AttrValue, WinmdError> {
        match ty {
            SigType::Bool => Ok(AttrValue::Bool(cur.u8()? != 0)),
            SigType::Char => Ok(AttrValue::Char(cur.u16()?)),
            SigType::I1 => Ok(AttrValue::I1(cur.u8()? as i8)),
            SigType::U1 => Ok(AttrValue::U1(cur.u8()?)),
            SigType::I2 => Ok(AttrValue::I2(cur.u16()? as i16)),
            SigType::U2 => Ok(AttrValue::U2(cur.u16()?)),
            SigType::I4 => Ok(AttrValue::I4(cur.u32()? as i32)),
            SigType::U4 => Ok(AttrValue::U4(cur.u32()?)),
            SigType::I8 => Ok(AttrValue::I8(cur.u64()? as i64)),
            SigType::U8 => Ok(AttrValue::U8(cur.u64()?)),
            SigType::R4 => Ok(AttrValue::R4(f32::from_bits(cur.u32()?))),
            SigType::R8 => Ok(AttrValue::R8(f64::from_bits(cur.u64()?))),
            SigType::String => Ok(AttrValue::String(cur.ser_string()?)),
            SigType::Class(tdr) => {
                if self.type_name(*tdr)? == ("System", "Type") {
                    Ok(AttrValue::Type(cur.ser_string()?))
                } else {
                    Ok(AttrValue::String(cur.ser_string()?))
                }
            }
            SigType::ValueType(tdr) => {
                let underlying = self.enum_underlying_type(*tdr).ok_or_else(|| {
                    WinmdError::new("invalid enum underlying type in custom attribute")
                })?;
                self.decode_attr_value(&underlying, cur)
            }
            _ => Err(WinmdError::new(
                "unsupported custom attribute fixed argument type",
            )),
        }
    }

    fn decode_named_attr_type(&self, cur: &mut Cursor<'_>) -> Result<SigType, WinmdError> {
        let tag = cur.u8()?;
        match tag {
            ELEMENT_TYPE_BOOLEAN => Ok(SigType::Bool),
            ELEMENT_TYPE_CHAR => Ok(SigType::Char),
            ELEMENT_TYPE_I1 => Ok(SigType::I1),
            ELEMENT_TYPE_U1 => Ok(SigType::U1),
            ELEMENT_TYPE_I2 => Ok(SigType::I2),
            ELEMENT_TYPE_U2 => Ok(SigType::U2),
            ELEMENT_TYPE_I4 => Ok(SigType::I4),
            ELEMENT_TYPE_U4 => Ok(SigType::U4),
            ELEMENT_TYPE_I8 => Ok(SigType::I8),
            ELEMENT_TYPE_U8 => Ok(SigType::U8),
            ELEMENT_TYPE_R4 => Ok(SigType::R4),
            ELEMENT_TYPE_R8 => Ok(SigType::R8),
            ELEMENT_TYPE_STRING => Ok(SigType::String),
            0x50 => Ok(SigType::Class(TypeDefOrRef::Null)), // System.Type
            0x55 => {
                // Enum: SerString enum name, then value as enum underlying type (usually I4).
                let enum_name = cur.ser_string()?.unwrap_or_default();
                let short = enum_name.split(',').next().unwrap_or(&enum_name).trim();
                let underlying = self
                    .find_type_def_by_full_name(short)
                    .and_then(|row| self.enum_underlying_type(TypeDefOrRef::TypeDef(row)))
                    .unwrap_or(SigType::I4);
                Ok(underlying)
            }
            other => Err(WinmdError::new(format!(
                "unsupported custom attribute named argument type 0x{other:02x}"
            ))),
        }
    }

    /// Finds a TypeDef row by full `Namespace.Name` (returns first match if any).
    pub fn find_type_def_by_full_name(&self, full_name: &str) -> Option<u32> {
        let (ns, name) = full_name.rsplit_once('.').unwrap_or(("", full_name));
        for (idx, td) in self.type_defs.iter().enumerate() {
            if self.string(td.name).ok() == Some(name) && self.string(td.namespace).ok() == Some(ns)
            {
                return Some((idx + 1) as u32);
            }
        }
        None
    }

    /// Decodes all custom attributes attached to `parent`.
    pub fn custom_attributes_for(
        &self,
        parent: AttrParent,
    ) -> Result<Vec<DecodedAttr>, WinmdError> {
        let Some(indices) = self.attrs_by_parent.get(&parent) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::with_capacity(indices.len());
        for &idx in indices {
            let row = &self.custom_attributes[idx];
            let (ns, name, sig_blob) = self.attr_ctor_info(row.ctor)?;
            let sig = self.decode_method_sig(sig_blob)?;
            let blob = self.blob(row.value)?;
            if blob.is_empty() {
                if !sig.params.is_empty() {
                    return Err(WinmdError::new(
                        "empty custom attribute blob for constructor with parameters",
                    ));
                }
                out.push(DecodedAttr {
                    namespace: ns.to_owned(),
                    name: name.to_owned(),
                    fixed: Vec::new(),
                    named: Vec::new(),
                });
                continue;
            }
            let mut cur = Cursor::new(blob);
            let prolog = cur.u16()?;
            if prolog != 0x0001 {
                return Err(WinmdError::new(format!(
                    "invalid custom attribute prolog 0x{prolog:04x}"
                )));
            }
            let mut fixed = Vec::with_capacity(sig.params.len());
            for param_ty in &sig.params {
                fixed.push(self.decode_attr_value(param_ty, &mut cur)?);
            }
            let num_named = usize::from(cur.u16()?);
            let mut named = Vec::with_capacity(num_named.min(64));
            for _ in 0..num_named {
                let kind = cur.u8()?;
                if kind != 0x53 && kind != 0x54 {
                    return Err(WinmdError::new(format!(
                        "invalid custom attribute named argument tag 0x{kind:02x}"
                    )));
                }
                let arg_ty = self.decode_named_attr_type(&mut cur)?;
                let arg_name = cur
                    .ser_string()?
                    .ok_or_else(|| WinmdError::new("null custom attribute named argument name"))?;
                let val = self.decode_attr_value(&arg_ty, &mut cur)?;
                named.push((arg_name, val));
            }
            if cur.remaining() != 0 {
                return Err(WinmdError::new("trailing bytes in custom attribute blob"));
            }
            out.push(DecodedAttr {
                namespace: ns.to_owned(),
                name: name.to_owned(),
                fixed,
                named,
            });
        }
        Ok(out)
    }
}
