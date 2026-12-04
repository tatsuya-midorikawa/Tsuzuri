//! COM interop: pure rules and resolved interface tables shared by the checker and codegen (W25).
//!
//! An `extern interface` is a handle type (`HandleKind::Interface`) whose values own one COM
//! reference (released via vtable slot 2 on drop) and are thread-bound (`local` / `pinned`).

use std::collections::BTreeMap;

use crate::diagnostic::Span;

/// Maximum inheritance depth from a declared `extern interface` to `Com.IUnknown` (W25 spec 1).
pub const MAX_INTERFACE_DEPTH: usize = 32;
/// Maximum total methods across an interface's flattened vtable chain (excluding `IUnknown`'s 3 slots).
pub const MAX_INTERFACE_METHODS: usize = 1024;
/// Maximum number of interfaces implemented by one `Com.object` (W26 Phase 2 spec 7).
pub const MAX_COM_OBJECT_INTERFACES: usize = 8;

/// The 16-byte COM IID of `IUnknown` (`00000000-0000-0000-c000-000000000046`), in COM binary layout.
pub const IID_IUNKNOWN: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// Parses an 8-4-4-4-12 UUID string (`xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`, case-insensitive,
/// without braces) into the 16-byte COM `GUID` layout (`Data1` u32 LE, `Data2` u16 LE,
/// `Data3` u16 LE, `Data4` 8 bytes).
pub fn parse_uuid(text: &str) -> Option<[u8; 16]> {
    if text.len() != 36 {
        return None;
    }
    let bytes = text.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return None;
            }
        } else if !byte.is_ascii_hexdigit() {
            return None;
        }
    }
    let data1 = u32::from_str_radix(&text[0..8], 16).ok()?;
    let data2 = u16::from_str_radix(&text[9..13], 16).ok()?;
    let data3 = u16::from_str_radix(&text[14..18], 16).ok()?;
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&data1.to_le_bytes());
    out[4..6].copy_from_slice(&data2.to_le_bytes());
    out[6..8].copy_from_slice(&data3.to_le_bytes());
    out[8] = u8::from_str_radix(&text[19..21], 16).ok()?;
    out[9] = u8::from_str_radix(&text[21..23], 16).ok()?;
    for i in 0..6 {
        let start = 24 + i * 2;
        out[10 + i] = u8::from_str_radix(&text[start..start + 2], 16).ok()?;
    }
    Some(out)
}

/// Formats 16 COM `GUID` bytes back into canonical lowercase `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`.
pub fn format_uuid(bytes: &[u8; 16]) -> String {
    let data1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let data2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let data3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    format!(
        "{data1:08x}-{data2:04x}-{data3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

/// Hex key of 16 COM `GUID` bytes in memory byte order (`32` lowercase hex digits), used for
/// `@tz.com.iid.<hex>` / `@tz.com.clsid.<hex>` global names.
pub fn uuid_bytes_hex(bytes: &[u8; 16]) -> String {
    let mut out = String::with_capacity(32);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// One method in an interface's flattened vtable chain (slots 0..2 are `IUnknown`).
#[derive(Clone, Debug)]
pub struct InterfaceSlot {
    pub name: String,
    /// Zero-based vtable slot index (`>= 3` for user-declared methods).
    pub index: u32,
    /// Qualified handle name (`Module.Interface`) of the interface that declared this method.
    pub declared_in: String,
    /// Module in which `declaration` was written (where its types resolve).
    pub module: String,
    pub span: Span,
    pub declaration: crate::syntax::InterfaceMethod,
    /// W26: resolved explicit method parameter types (excluding implicit `ref Self` / `i64` token;
    /// empty when the method was declared `m :: unit -> R`).
    pub param_types: Vec<crate::check::Type>,
    /// W26: resolved method return type.
    pub result_type: crate::check::Type,
    /// W26: whether the method takes no arguments (`m :: unit -> R`).
    pub takes_nothing: bool,
    /// W26: COM `[out]` return kind when `result_type` is `Result<J, i32>` / `Result<Maybe<J>, i32>` / `Result<ZString, i32>`.
    pub com_out: Option<ComOutKind>,
    /// W26 Phase 3: validated `@count` parameter annotations `(1-based method param index, length type)`.
    pub counts: Vec<(usize, crate::syntax::CountLength)>,
}

/// Resolved metadata for a declared `extern interface` (W25).
#[derive(Clone, Debug)]
pub struct InterfaceInfo {
    /// Qualified handle name `Module.Name`.
    pub name: String,
    /// Qualified name of the base interface, or `None` when the base is `Com.IUnknown`.
    pub base: Option<String>,
    /// 16-byte IID in COM `GUID` binary layout.
    pub iid: [u8; 16],
    pub trusted: bool,
    pub public: bool,
    pub depth: usize,
    pub span: Span,
    /// Methods declared directly on this interface, in source order.
    pub own_methods: Vec<InterfaceSlot>,
    /// Flattened methods from the root-most interface down to `self`, starting at slot 3.
    pub slots: Vec<InterfaceSlot>,
}

/// How an `extern interface` method call lowers via `HostImport` (W25).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComSlotCall {
    /// Vtable slot index (`>= 3`).
    pub slot: u32,
    /// Source-facing display name `Interface.method` for diagnostics and `tsuzuri audit`.
    pub display: String,
    /// Qualified name of the interface on which the call was written.
    pub owner: String,
    /// Qualified name of the ancestor (or `owner`) that declared the method.
    pub declaring: String,
}

/// COM `[out]` HRESULT return convention on an `extern def` or `extern interface` method (W25).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComOutKind {
    /// `Result<J, i32>`: C returns `HRESULT` (`i32`) and writes `J **` to trailing out-parameter;
    /// `hr >= 0` with NULL yields `Error(-2147467261)` (`E_POINTER`).
    Interface,
    /// `Result<Maybe<J>, i32>`: `hr >= 0` with NULL yields `Ok(None)`.
    NullableInterface,
    /// `Result<ZString, i32>` (Phase 2): C writes `LPWSTR *` allocated with `CoTaskMemAlloc`;
    /// `hr >= 0` with NULL yields `Error(-2147467261)` (`E_POINTER`); non-NULL copies UTF-16 units
    /// and calls `CoTaskMemFree`.
    ZString,
}

/// All `extern interface` declarations of a checked program (W25).
#[derive(Clone, Debug, Default)]
pub struct ComInterfaces {
    pub interfaces: BTreeMap<String, InterfaceInfo>,
    /// Whether `Com.IUnknown` was referenced in the program.
    pub iunknown_used: bool,
}

impl ComInterfaces {
    pub fn is_empty(&self) -> bool {
        self.interfaces.is_empty()
    }

    /// Whether the program can hold a COM interface value at all.
    pub fn has_interfaces(&self) -> bool {
        !self.interfaces.is_empty() || self.iunknown_used
    }

    /// Returns the 16-byte IID of `qualified` (`Com.IUnknown` or a declared `extern interface`).
    pub fn iid(&self, qualified: &str) -> Option<[u8; 16]> {
        if qualified == crate::syntax::COM_IUNKNOWN {
            Some(IID_IUNKNOWN)
        } else {
            self.interfaces.get(qualified).map(|info| info.iid)
        }
    }

    /// Finds a method `member` on `qualified` (including inherited slots).
    pub fn slot(&self, qualified: &str, member: &str) -> Option<&InterfaceSlot> {
        self.interfaces
            .get(qualified)?
            .slots
            .iter()
            .find(|slot| slot.name == member)
    }

    /// W26: returns `qualified` followed by all ancestor interfaces up to (not including) `Com.IUnknown`.
    pub fn ancestors(&self, qualified: &str) -> Vec<String> {
        let mut chain = Vec::new();
        let mut current = Some(qualified.to_owned());
        while let Some(name) = current {
            let next = self
                .interfaces
                .get(&name)
                .and_then(|info| info.base.clone());
            chain.push(name);
            current = next;
        }
        chain
    }
}
