//! `tsuzuri bindgen --winmd` (W27): generates typed Tsuzuri FFI modules from a Windows
//! Win32 metadata (`.winmd`, ECMA-335) file and an explicit API allowlist (`--api`).
//!
//! Pure function of its inputs (`Metadata`, API list, file metadata) so identical inputs always
//! emit byte-for-byte identical modules. Unsupported declarations emit a `// skipped` comment and
//! a `W2002` warning instead of guessing types.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

use crate::bindgen::{
    MARKER, TRUSTED_NOTE, ascii_identifier, field_name, pascal_case, sanitize, snake_case,
    type_name, value_name,
};
use crate::winmd::{
    AttrParent, ConstantValue, DecodedAttr, FIELD_ATTR_STATIC, IUNKNOWN_IID, Metadata, MethodSig,
    PARAM_ATTR_IN, PARAM_ATTR_OPTIONAL, PARAM_ATTR_OUT, PINVOKE_SUPPORTS_LAST_ERROR, SigType,
    TYPE_ATTR_CLASS_SEMANTICS_MASK, TYPE_ATTR_EXPLICIT_LAYOUT, TYPE_ATTR_INTERFACE,
    TYPE_ATTR_LAYOUT_MASK, TypeDefOrRef, WinmdError,
};

/// Maximum number of declarations in the transitive closure (`E1017`).
pub const MAX_API_CLOSURE: usize = 65_536;

/// CLI arguments for `tsuzuri bindgen --winmd FILE --api LIST -o DIR [--json]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinmdArguments {
    pub winmd: PathBuf,
    pub api: PathBuf,
    pub output: PathBuf,
    pub json: bool,
}

/// Metadata recorded in every generated module header (no absolute paths or timestamps).
pub struct WinmdHeaderInfo<'a> {
    pub winmd_name: &'a str,
    pub winmd_sha256: &'a str,
    pub api_name: &'a str,
    pub api_sha256: &'a str,
}

/// One skipped Win32 declaration, reported as `W2002`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinmdSkipped {
    pub name: String,
    pub reason: String,
}

/// Result of generating Tsuzuri modules from a `.winmd` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinmdGenerated {
    /// Relative path using `/` separators (for example `UI/WindowsAndMessaging.tz`) → module text.
    pub files: BTreeMap<String, String>,
    pub skipped: Vec<WinmdSkipped>,
}

/// Structured error returned by [`generate_winmd`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WinmdGenError {
    UnknownApi { message: String, line: usize },
    ApiLimit(String),
    AmbiguousModule(String),
    Unreadable(String),
}

impl From<WinmdError> for WinmdGenError {
    fn from(error: WinmdError) -> Self {
        Self::Unreadable(error.0)
    }
}

/// Handles bound to the thread that obtained them (`extern type local`, W19).
const THREAD_LOCAL_HANDLES: &[&str] = &["HDC", "HGLRC", "HDESK", "HWINSTA"];

/// Message `lParam` structs for which Phase 2 generates `extern view def read_*` / `write_*` (W24, NS07).
const MESSAGE_VIEW_STRUCTS: &[&str] = &[
    "NMHDR",
    "MINMAXINFO",
    "WINDOWPOS",
    "PAINTSTRUCT",
    "MEASUREITEMSTRUCT",
    "DRAWITEMSTRUCT",
    "COPYDATASTRUCT",
];

/// Architecture bitmask in `Windows.Win32.Foundation.Metadata.Architecture`.
const ARCH_X64: i64 = 2;
const ARCH_ARM64: i64 = 4;
const ARCH_BOTH_64: i64 = ARCH_X64 | ARCH_ARM64;

/// Maps an `ImplMap` module name (`USER32.dll`, `api-ms-win-*`) to the import library name for `@link`.
pub fn map_import_library(module_name: &str) -> String {
    let lower = module_name.trim().to_ascii_lowercase();
    let stem = lower
        .strip_suffix(".dll")
        .or_else(|| lower.strip_suffix(".drv"))
        .unwrap_or(&lower);
    if stem.starts_with("api-ms-win-") {
        if stem.starts_with("api-ms-win-shcore-scaling-") {
            return "shcore".to_owned();
        }
        if stem.starts_with("api-ms-win-service-core-") {
            return "sechost".to_owned();
        }
        if stem.starts_with("api-ms-win-core-ioring-")
            || stem.starts_with("api-ms-win-core-marshal-")
            || stem.starts_with("api-ms-win-core-memory-")
            || stem.starts_with("api-ms-win-core-apiquery-")
            || stem.starts_with("api-ms-win-core-psm-appnotify-")
        {
            return "kernelbase".to_owned();
        }
        if stem.starts_with("api-ms-win-appmodel-runtime-") {
            return "kernelbase".to_owned();
        }
        if stem.starts_with("api-ms-win-mm-misc-") {
            return "winmm".to_owned();
        }
    }
    stem.to_owned()
}

/// One entry in the `--api` allowlist.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ApiPattern {
    /// `Windows.Win32.UI.Shell.*`
    Namespace { namespace: String, line: usize },
    /// `WM_*` (constants and functions only)
    Prefix { prefix: String, line: usize },
    /// `CreateWindowExW` or `Windows.Win32.UI.WindowsAndMessaging.CreateWindowExW`
    Exact {
        namespace: Option<String>,
        name: String,
        line: usize,
    },
}

fn valid_dotted_ident(text: &str) -> bool {
    !text.is_empty() && text.split('.').all(ascii_identifier)
}

fn parse_api_list(text: &str) -> Result<Vec<ApiPattern>, WinmdGenError> {
    let mut patterns = Vec::new();
    for (index, raw_line) in text.lines().enumerate() {
        let line_no = index + 1;
        let stripped = raw_line.split('#').next().unwrap_or("").trim();
        if stripped.is_empty() {
            continue;
        }
        if let Some(ns) = stripped.strip_suffix(".*") {
            if !ns.contains('.') || !valid_dotted_ident(ns) {
                return Err(WinmdGenError::UnknownApi {
                    message: format!(
                        "invalid API namespace pattern '{stripped}' on line {line_no}"
                    ),
                    line: line_no,
                });
            }
            patterns.push(ApiPattern::Namespace {
                namespace: ns.to_owned(),
                line: line_no,
            });
        } else if let Some(prefix) = stripped.strip_suffix('*') {
            if prefix.is_empty() || prefix.contains('.') || !ascii_identifier(prefix) {
                return Err(WinmdGenError::UnknownApi {
                    message: format!("invalid API prefix pattern '{stripped}' on line {line_no}"),
                    line: line_no,
                });
            }
            patterns.push(ApiPattern::Prefix {
                prefix: prefix.to_owned(),
                line: line_no,
            });
        } else if stripped.contains('*') {
            return Err(WinmdGenError::UnknownApi {
                message: format!("invalid wildcard in API pattern '{stripped}' on line {line_no}"),
                line: line_no,
            });
        } else if let Some((ns, name)) = stripped.rsplit_once('.') {
            if !valid_dotted_ident(ns) || !ascii_identifier(name) {
                return Err(WinmdGenError::UnknownApi {
                    message: format!("invalid API name '{stripped}' on line {line_no}"),
                    line: line_no,
                });
            }
            patterns.push(ApiPattern::Exact {
                namespace: Some(ns.to_owned()),
                name: name.to_owned(),
                line: line_no,
            });
        } else {
            if !ascii_identifier(stripped) {
                return Err(WinmdGenError::UnknownApi {
                    message: format!("invalid API name '{stripped}' on line {line_no}"),
                    line: line_no,
                });
            }
            patterns.push(ApiPattern::Exact {
                namespace: None,
                name: stripped.to_owned(),
                line: line_no,
            });
        }
    }
    if patterns.is_empty() {
        return Err(WinmdGenError::UnknownApi {
            message: "API list contains no entries".to_owned(),
            line: 1,
        });
    }
    Ok(patterns)
}

/// Converts a winmd namespace (for example `Windows.Win32.System.Com`) into module segments
/// (`["System", "Com_"]`), appending `_` to the module name if it collides with `RESERVED_MODULES`.
/// Rejects metadata namespaces containing non-identifier segments (path separators, drive letters,
/// `..`, etc.) with `WinmdGenError::Unreadable`.
fn namespace_to_segments(namespace: &str) -> Result<Option<Vec<String>>, WinmdGenError> {
    let rest = namespace
        .strip_prefix("Windows.Win32.")
        .or_else(|| (namespace == "Windows.Win32").then_some("Win32"))
        .unwrap_or(namespace);
    if rest.is_empty() {
        return Ok(None);
    }
    let mut segments: Vec<String> = Vec::new();
    for raw in rest.split('.') {
        if raw.is_empty() || !ascii_identifier(raw) {
            return Err(WinmdGenError::Unreadable(format!(
                "invalid metadata namespace segment '{raw}' in '{namespace}'"
            )));
        }
        let mut name = pascal_case(raw);
        if !name.starts_with(|c: char| c.is_ascii_uppercase()) {
            name.insert(0, 'M');
        }
        segments.push(name);
    }
    if segments.is_empty() {
        return Ok(None);
    }
    if let Some(last) = segments.last_mut()
        && crate::stdlib::is_reserved_module(last)
    {
        last.push('_');
    }
    Ok(Some(segments))
}

fn skipped_comment(name: &str, reason: &str) -> String {
    format!("// skipped {}: {}", sanitize(name), sanitize(reason))
}

fn segments_to_rel_path(segments: &[String]) -> String {
    format!("{}.tz", segments.join("/"))
}

fn segments_to_module_ref(segments: &[String]) -> String {
    segments.join("::")
}

/// Identifies a Win32 item in the metadata.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Item {
    /// Non-`Apis` TypeDef (struct, enum, handle, delegate, COM interface, CLSID class) identified
    /// by `(namespace, name)` so multi-architecture duplicate TypeDefs are grouped together.
    Type(String, String),
    /// Method on `Apis` class (`method_row` is 1-based).
    Function(u32),
    /// Static field constant on `Apis` class (`field_row` is 1-based).
    Constant(u32),
}

/// Classification of a grouped `(namespace, name)` TypeDef set.
#[derive(Clone, Debug)]
enum TypeKind {
    /// `BOOL`, `HRESULT`, `LPARAM`, `WPARAM`, `COLORREF`, etc.
    ScalarAlias(&'static str),
    /// `PWSTR` (`char*`).
    Pwstr,
    /// `PSTR` (`byte*`, ANSI).
    Pstr,
    /// `BSTR` (COM BSTR, skipped).
    Bstr,
    /// `System.Guid`.
    GuidStruct,
    /// `[NativeTypedef]` opaque pointer handle.
    Handle {
        local: bool,
        invalid_zero: bool,
        invalid_minus_one: bool,
        raii_free: Option<String>,
    },
    /// Enum with underlying scalar type.
    Enum { row: u32, underlying: &'static str },
    /// `[UnmanagedFunctionPointer]` delegate.
    Delegate { invoke_row: u32 },
    /// `Windows.Win32.System.Com.IUnknown` (IID match).
    IUnknown,
    /// COM interface (`[Guid]`).
    ComInterface { row: u32, iid: String },
    /// Empty class/struct carrying `[Guid]` (COM coclass CLSID).
    Coclass { iid: String },
    /// Sequential struct (`@c_layout`).
    Struct { row: u32, pack: Option<u16> },
    /// Unsupported type with an explicit skip reason.
    Skipped(String),
}

struct Index<'a> {
    md: &'a Metadata,
    /// `(namespace, name)` -> all TypeDef rows with that name (1-based, excludes nested types).
    type_rows: BTreeMap<(String, String), Vec<u32>>,
    /// All `Apis` methods: `(namespace, method_name, method_row)`.
    api_functions: Vec<(String, String, u32)>,
    /// Lookup `(method_name)` -> list of `method_row`s (for `RAIIFree` resolution).
    functions_by_name: BTreeMap<String, Vec<u32>>,
    /// All `Apis` constants: `(namespace, field_name, field_row)`.
    api_constants: Vec<(String, String, u32)>,
    /// Classified types cache.
    kinds: BTreeMap<(String, String), TypeKind>,
}

const WIN32_META_NS: &str = "Windows.Win32.Foundation.Metadata";
const INTEROP_NS: &str = "System.Runtime.InteropServices";
const COMPILER_NS: &str = "System.Runtime.CompilerServices";

fn attr_is(attr: &DecodedAttr, namespace: &str, name: &str) -> bool {
    attr.namespace == namespace && attr.name == name
}

fn is_win32_attr(attr: &DecodedAttr, name: &str) -> bool {
    attr_is(attr, WIN32_META_NS, name)
}

fn supported_arch_mask(attrs: &[DecodedAttr]) -> Option<i64> {
    for attr in attrs {
        if is_win32_attr(attr, "SupportedArchitectureAttribute")
            && let Some(first) = attr.fixed.first()
            && let Some(val) = first.as_i64()
        {
            return Some(val);
        }
    }
    None
}

fn supports_x64_and_arm64(attrs: &[DecodedAttr]) -> bool {
    match supported_arch_mask(attrs) {
        None => true,
        Some(mask) => (mask & ARCH_BOTH_64) == ARCH_BOTH_64,
    }
}

fn scalar_from_sig(ty: &SigType) -> Option<&'static str> {
    match ty {
        SigType::I1 => Some("i8"),
        SigType::U1 => Some("i8u"),
        SigType::I2 => Some("i16"),
        SigType::U2 | SigType::Char => Some("i16u"),
        SigType::I4 => Some("i32"),
        SigType::U4 => Some("i32u"),
        SigType::I8 => Some("i64"),
        SigType::U8 => Some("i64u"),
        SigType::R4 => Some("f32"),
        SigType::R8 => Some("f64"),
        SigType::IntPtr => Some("i64"),
        SigType::UIntPtr => Some("i64u"),
        _ => None,
    }
}

fn scalar_byte_size(scalar: &str) -> u64 {
    match scalar {
        "i8" | "i8u" => 1,
        "i16" | "i16u" => 2,
        "i32" | "i32u" | "f32" => 4,
        _ => 8,
    }
}

fn scalar_from_clr_type_name(name: &str) -> Option<&'static str> {
    let short = name.split(',').next().unwrap_or(name).trim();
    match short {
        "System.SByte" => Some("i8"),
        "System.Byte" => Some("i8u"),
        "System.Int16" => Some("i16"),
        "System.UInt16" | "System.Char" => Some("i16u"),
        "System.Int32" => Some("i32"),
        "System.UInt32" => Some("i32u"),
        "System.Int64" => Some("i64"),
        "System.UInt64" => Some("i64u"),
        "System.Single" => Some("f32"),
        "System.Double" => Some("f64"),
        _ => None,
    }
}

impl<'a> Index<'a> {
    fn build(md: &'a Metadata) -> Result<Self, WinmdGenError> {
        let mut type_rows: BTreeMap<(String, String), Vec<u32>> = BTreeMap::new();
        let mut api_functions = Vec::new();
        let mut functions_by_name: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        let mut api_constants = Vec::new();

        for (idx, td) in md.type_defs.iter().enumerate() {
            let row = (idx + 1) as u32;
            if md.is_nested_type(row) {
                continue;
            }
            let ns = md.string(td.namespace)?;
            let name = md.string(td.name)?;
            if name == "<Module>" || ns == "Windows.Win32.Foundation.Metadata" {
                continue;
            }
            if name == "Apis" {
                for mrow in md.type_def_method_range(row)? {
                    let m = md.method_def(mrow)?;
                    let mname = md.string(m.name)?;
                    if mname.starts_with('.') {
                        continue;
                    }
                    api_functions.push((ns.to_owned(), mname.to_owned(), mrow));
                    functions_by_name
                        .entry(mname.to_owned())
                        .or_default()
                        .push(mrow);
                }
                for frow in md.type_def_field_range(row)? {
                    let f = md.field(frow)?;
                    if f.flags & FIELD_ATTR_STATIC == 0 {
                        continue;
                    }
                    let fname = md.string(f.name)?;
                    api_constants.push((ns.to_owned(), fname.to_owned(), frow));
                }
            } else {
                type_rows
                    .entry((ns.to_owned(), name.to_owned()))
                    .or_default()
                    .push(row);
            }
        }

        let mut index = Self {
            md,
            type_rows,
            api_functions,
            functions_by_name,
            api_constants,
            kinds: BTreeMap::new(),
        };
        let keys: Vec<(String, String)> = index.type_rows.keys().cloned().collect();
        for key in keys {
            let kind = index.classify_type(&key.0, &key.1)?;
            index.kinds.insert(key, kind);
        }
        Ok(index)
    }

    fn classify_type(&self, ns: &str, name: &str) -> Result<TypeKind, WinmdGenError> {
        if !ascii_identifier(name) {
            return Ok(TypeKind::Skipped("non-identifier type name".to_owned()));
        }
        let Some(rows) = self.type_rows.get(&(ns.to_owned(), name.to_owned())) else {
            return Ok(TypeKind::Skipped(format!("unresolved type {ns}.{name}")));
        };
        // Pick the single definition covering both x64 and Arm64 if multiple architecture variants exist.
        let mut matching = Vec::new();
        for &row in rows {
            let attrs = self.md.custom_attributes_for(AttrParent::type_def(row))?;
            if supports_x64_and_arm64(&attrs) {
                matching.push((row, attrs));
            }
        }
        if matching.len() != 1 {
            return Ok(TypeKind::Skipped("architecture-specific layout".to_owned()));
        }
        let (row, attrs) = matching.pop().unwrap();
        let td = self.md.type_def(row)?;

        // Check well-known Win32 typedefs by name first where semantics are fixed by specification.
        if ns == "Windows.Win32.Foundation" {
            match name {
                "BOOL" | "HRESULT" | "NTSTATUS" => return Ok(TypeKind::ScalarAlias("i32")),
                "BOOLEAN" => return Ok(TypeKind::ScalarAlias("i8u")),
                "WCHAR" => return Ok(TypeKind::ScalarAlias("i16u")),
                "LPARAM" | "LRESULT" | "LONG_PTR" | "INT_PTR" | "SHANDLE_PTR" => {
                    return Ok(TypeKind::ScalarAlias("i64"));
                }
                "WPARAM" | "UINT_PTR" | "ULONG_PTR" | "SIZE_T" | "HANDLE_PTR" => {
                    return Ok(TypeKind::ScalarAlias("i64u"));
                }
                "PWSTR" | "PCWSTR" => return Ok(TypeKind::Pwstr),
                "PSTR" | "PCSTR" => return Ok(TypeKind::Pstr),
                "BSTR" => return Ok(TypeKind::Bstr),
                _ => {}
            }
        }
        if ns == "System" && name == "Guid" {
            return Ok(TypeKind::GuidStruct);
        }

        // COM interface?
        if (td.flags & TYPE_ATTR_CLASS_SEMANTICS_MASK) == TYPE_ATTR_INTERFACE {
            let guid = attrs
                .iter()
                .find(|a| is_win32_attr(a, "GuidAttribute"))
                .and_then(DecodedAttr::guid_string);
            if guid.as_deref() == Some(IUNKNOWN_IID) {
                return Ok(TypeKind::IUnknown);
            }
            let Some(iid) = guid else {
                return Ok(TypeKind::Skipped(
                    "interface without Guid attribute".to_owned(),
                ));
            };
            return Ok(TypeKind::ComInterface { row, iid });
        }

        let base = self.md.type_name(td.extends)?;
        // Enum?
        if base == ("System", "Enum") {
            let mut underlying = None;
            for frow in self.md.type_def_field_range(row)? {
                let f = self.md.field(frow)?;
                if f.flags & FIELD_ATTR_STATIC == 0 {
                    let sig = self.md.decode_field_sig(f.signature)?;
                    underlying = scalar_from_sig(&sig);
                    break;
                }
            }
            let Some(underlying) = underlying else {
                return Ok(TypeKind::Skipped(
                    "enum with unsupported underlying type".to_owned(),
                ));
            };
            return Ok(TypeKind::Enum { row, underlying });
        }

        // Delegate?
        if base == ("System", "MulticastDelegate") || base == ("System", "Delegate") {
            let has_unmanaged = attrs
                .iter()
                .any(|a| attr_is(a, INTEROP_NS, "UnmanagedFunctionPointerAttribute"));
            if !has_unmanaged {
                return Ok(TypeKind::Skipped(
                    "delegate without UnmanagedFunctionPointer".to_owned(),
                ));
            }
            for mrow in self.md.type_def_method_range(row)? {
                let m = self.md.method_def(mrow)?;
                if self.md.string(m.name)? == "Invoke" {
                    return Ok(TypeKind::Delegate { invoke_row: mrow });
                }
            }
            return Ok(TypeKind::Skipped(
                "delegate without Invoke method".to_owned(),
            ));
        }

        let field_range = self.md.type_def_field_range(row)?;
        let method_range = self.md.type_def_method_range(row)?;

        // COM Coclass (empty class/struct with [Guid])?
        if field_range.is_empty() && method_range.is_empty() {
            if let Some(iid) = attrs
                .iter()
                .find(|a| is_win32_attr(a, "GuidAttribute"))
                .and_then(DecodedAttr::guid_string)
            {
                return Ok(TypeKind::Coclass { iid });
            }
            return Ok(TypeKind::Skipped("empty struct".to_owned()));
        }

        // `[NativeTypedef]` handle or scalar alias?
        if attrs
            .iter()
            .any(|a| is_win32_attr(a, "NativeTypedefAttribute"))
        {
            let instance_fields: Vec<u32> = field_range
                .filter(|&frow| {
                    self.md
                        .field(frow)
                        .is_ok_and(|f| f.flags & FIELD_ATTR_STATIC == 0)
                })
                .collect();
            if instance_fields.len() == 1 {
                let sig = self
                    .md
                    .decode_field_sig(self.md.field(instance_fields[0])?.signature)?;
                match &sig {
                    SigType::Ptr(inner) if matches!(**inner, SigType::Void) => {
                        let mut invalid_zero = false;
                        let mut invalid_minus_one = false;
                        let mut raii_free = None;
                        for attr in &attrs {
                            if is_win32_attr(attr, "InvalidHandleValueAttribute")
                                && let Some(v) = attr.fixed.first().and_then(|v| v.as_i64())
                            {
                                if v == 0 {
                                    invalid_zero = true;
                                } else if v == -1 {
                                    invalid_minus_one = true;
                                }
                            } else if is_win32_attr(attr, "RAIIFreeAttribute")
                                && let Some(s) = attr.fixed.first().and_then(|v| v.as_str())
                            {
                                raii_free = Some(s.to_owned());
                            }
                        }
                        let local = THREAD_LOCAL_HANDLES.contains(&name);
                        return Ok(TypeKind::Handle {
                            local,
                            invalid_zero,
                            invalid_minus_one,
                            raii_free,
                        });
                    }
                    SigType::Ptr(inner) if matches!(**inner, SigType::Char) => {
                        return Ok(TypeKind::Pwstr);
                    }
                    SigType::Ptr(inner) if matches!(**inner, SigType::U1 | SigType::I1) => {
                        return Ok(TypeKind::Pstr);
                    }
                    other => {
                        if let Some(scalar) = scalar_from_sig(other) {
                            // `IntPtr`/`UIntPtr` NativeTypedef with `InvalidHandleValue` or `RAIIFree` is a handle.
                            if matches!(other, SigType::IntPtr | SigType::UIntPtr)
                                && attrs.iter().any(|a| {
                                    is_win32_attr(a, "InvalidHandleValueAttribute")
                                        || is_win32_attr(a, "RAIIFreeAttribute")
                                })
                            {
                                let mut invalid_zero = false;
                                let mut invalid_minus_one = false;
                                let mut raii_free = None;
                                for attr in &attrs {
                                    if is_win32_attr(attr, "InvalidHandleValueAttribute")
                                        && let Some(v) = attr.fixed.first().and_then(|v| v.as_i64())
                                    {
                                        if v == 0 {
                                            invalid_zero = true;
                                        } else if v == -1 {
                                            invalid_minus_one = true;
                                        }
                                    } else if is_win32_attr(attr, "RAIIFreeAttribute")
                                        && let Some(s) = attr.fixed.first().and_then(|v| v.as_str())
                                    {
                                        raii_free = Some(s.to_owned());
                                    }
                                }
                                let local = THREAD_LOCAL_HANDLES.contains(&name);
                                return Ok(TypeKind::Handle {
                                    local,
                                    invalid_zero,
                                    invalid_minus_one,
                                    raii_free,
                                });
                            }
                            return Ok(TypeKind::ScalarAlias(scalar));
                        }
                    }
                }
            }
            return Ok(TypeKind::Skipped(
                "unsupported NativeTypedef representation".to_owned(),
            ));
        }

        // Struct / union check
        if (td.flags & TYPE_ATTR_LAYOUT_MASK) == TYPE_ATTR_EXPLICIT_LAYOUT {
            return Ok(TypeKind::Skipped(
                "union (no union layout in Tsuzuri)".to_owned(),
            ));
        }
        // Check fields for explicit FieldLayout, bitfields, or flexible arrays.
        let mut has_instance_field = false;
        for frow in field_range {
            let f = self.md.field(frow)?;
            if f.flags & FIELD_ATTR_STATIC != 0 {
                continue;
            }
            has_instance_field = true;
            if self.md.field_layout_for_field(frow).is_some() {
                return Ok(TypeKind::Skipped(
                    "union (no union layout in Tsuzuri)".to_owned(),
                ));
            }
            let fattrs = self.md.custom_attributes_for(AttrParent::field(frow))?;
            if fattrs
                .iter()
                .any(|a| is_win32_attr(a, "NativeBitfieldAttribute"))
            {
                return Ok(TypeKind::Skipped(
                    "bitfield layout is not supported".to_owned(),
                ));
            }
            if fattrs
                .iter()
                .any(|a| is_win32_attr(a, "FlexibleArrayAttribute"))
            {
                return Ok(TypeKind::Skipped(
                    "flexible array member is not supported".to_owned(),
                ));
            }
        }
        if !has_instance_field {
            return Ok(TypeKind::Skipped("empty struct".to_owned()));
        }

        if let Some(layout) = self.md.class_layout_for_type(row) {
            if layout.class_size > 0 {
                return Ok(TypeKind::Skipped(
                    "explicit class size layout is not supported".to_owned(),
                ));
            }
            if !matches!(layout.packing_size, 0 | 1 | 2 | 4 | 8 | 16) {
                return Ok(TypeKind::Skipped(
                    "unsupported struct packing size".to_owned(),
                ));
            }
        }
        let pack = self
            .md
            .class_layout_for_type(row)
            .map(|l| l.packing_size)
            .filter(|&p| p > 0);
        Ok(TypeKind::Struct { row, pack })
    }

    fn resolve_tdr(&self, tdr: TypeDefOrRef) -> Result<Option<(String, String)>, WinmdGenError> {
        match tdr {
            TypeDefOrRef::TypeDef(r) => {
                let td = self.md.type_def(r)?;
                Ok(Some((
                    self.md.string(td.namespace)?.to_owned(),
                    self.md.string(td.name)?.to_owned(),
                )))
            }
            TypeDefOrRef::TypeRef(r) => {
                let tr = self.md.type_ref(r)?;
                Ok(Some((
                    self.md.string(tr.namespace)?.to_owned(),
                    self.md.string(tr.name)?.to_owned(),
                )))
            }
            TypeDefOrRef::TypeSpec(_) | TypeDefOrRef::Null => Ok(None),
        }
    }

    fn type_kind(&self, ns: &str, name: &str) -> Option<&TypeKind> {
        if ns == "System" && name == "Guid" {
            return Some(&TypeKind::GuidStruct);
        }
        self.kinds.get(&(ns.to_owned(), name.to_owned()))
    }
}

/// Collects types referenced by a signature for closure expansion.
fn collect_sig_type_refs(
    index: &Index<'_>,
    ty: &SigType,
    out: &mut Vec<(String, String)>,
) -> Result<(), WinmdGenError> {
    match ty {
        SigType::Ptr(inner) | SigType::ByRef(inner) | SigType::SzArray(inner) => {
            collect_sig_type_refs(index, inner, out)?;
        }
        SigType::Array { element, .. } => {
            collect_sig_type_refs(index, element, out)?;
        }
        SigType::ValueType(tdr) | SigType::Class(tdr) => {
            if let Some((ns, name)) = index.resolve_tdr(*tdr)?
                && index.type_rows.contains_key(&(ns.clone(), name.clone()))
            {
                out.push((ns, name));
            }
        }
        _ => {}
    }
    Ok(())
}

/// Computes the transitive closure of items matching `patterns` (specification §2).
fn collect_closure(
    index: &Index<'_>,
    patterns: &[ApiPattern],
) -> Result<BTreeSet<Item>, WinmdGenError> {
    let mut closure: BTreeSet<Item> = BTreeSet::new();
    let mut queue: VecDeque<Item> = VecDeque::new();

    let enqueue = |item: Item,
                   closure: &mut BTreeSet<Item>,
                   queue: &mut VecDeque<Item>|
     -> Result<(), WinmdGenError> {
        if closure.insert(item.clone()) {
            if closure.len() > MAX_API_CLOSURE {
                return Err(WinmdGenError::ApiLimit(format!(
                    "bindgen API closure exceeds {MAX_API_CLOSURE} declarations; narrow the --api list"
                )));
            }
            queue.push_back(item);
        }
        Ok(())
    };

    for pattern in patterns {
        let mut matched = 0usize;
        match pattern {
            ApiPattern::Namespace { namespace, .. } => {
                for (ns, name) in index.type_rows.keys() {
                    if ns == namespace {
                        enqueue(
                            Item::Type(ns.clone(), name.clone()),
                            &mut closure,
                            &mut queue,
                        )?;
                        matched += 1;
                    }
                }
                for (ns, _, mrow) in &index.api_functions {
                    if ns == namespace {
                        enqueue(Item::Function(*mrow), &mut closure, &mut queue)?;
                        matched += 1;
                    }
                }
                for (ns, _, frow) in &index.api_constants {
                    if ns == namespace {
                        enqueue(Item::Constant(*frow), &mut closure, &mut queue)?;
                        matched += 1;
                    }
                }
            }
            ApiPattern::Prefix { prefix, .. } => {
                // Specification §2: prefix wildcards match constants and functions only.
                for (_, mname, mrow) in &index.api_functions {
                    if mname.starts_with(prefix) {
                        enqueue(Item::Function(*mrow), &mut closure, &mut queue)?;
                        matched += 1;
                    }
                }
                for (_, fname, frow) in &index.api_constants {
                    if fname.starts_with(prefix) {
                        enqueue(Item::Constant(*frow), &mut closure, &mut queue)?;
                        matched += 1;
                    }
                }
            }
            ApiPattern::Exact {
                namespace, name, ..
            } => {
                for (ns, tname) in index.type_rows.keys() {
                    if tname == name && namespace.as_deref().is_none_or(|want| want == ns) {
                        enqueue(
                            Item::Type(ns.clone(), tname.clone()),
                            &mut closure,
                            &mut queue,
                        )?;
                        matched += 1;
                    }
                }
                for (ns, mname, mrow) in &index.api_functions {
                    if mname == name && namespace.as_deref().is_none_or(|want| want == ns) {
                        enqueue(Item::Function(*mrow), &mut closure, &mut queue)?;
                        matched += 1;
                    }
                }
                for (ns, fname, frow) in &index.api_constants {
                    if fname == name && namespace.as_deref().is_none_or(|want| want == ns) {
                        enqueue(Item::Constant(*frow), &mut closure, &mut queue)?;
                        matched += 1;
                    }
                }
            }
        }
        if matched == 0 {
            let (desc, line) = match pattern {
                ApiPattern::Namespace { namespace, line } => (format!("{namespace}.*"), *line),
                ApiPattern::Prefix { prefix, line } => (format!("{prefix}*"), *line),
                ApiPattern::Exact {
                    namespace: Some(ns),
                    name,
                    line,
                } => (format!("{ns}.{name}"), *line),
                ApiPattern::Exact {
                    namespace: None,
                    name,
                    line,
                } => (name.clone(), *line),
            };
            return Err(WinmdGenError::UnknownApi {
                message: format!("API entry '{desc}' (line {line}) matched nothing in the winmd"),
                line,
            });
        }
    }

    while let Some(item) = queue.pop_front() {
        let mut refs = Vec::new();
        match &item {
            Item::Function(mrow) => {
                let md = index.md.method_def(*mrow)?;
                let sig = index.md.decode_method_sig(md.signature)?;
                collect_sig_type_refs(index, &sig.ret, &mut refs)?;
                for p in &sig.params {
                    collect_sig_type_refs(index, p, &mut refs)?;
                }
            }
            Item::Type(ns, name) => match index.type_kind(ns, name) {
                Some(TypeKind::Struct { row, .. }) => {
                    for frow in index.md.type_def_field_range(*row)? {
                        let f = index.md.field(frow)?;
                        if f.flags & FIELD_ATTR_STATIC != 0 {
                            continue;
                        }
                        let fattrs = index.md.custom_attributes_for(AttrParent::field(frow))?;
                        if fattrs
                            .iter()
                            .any(|a| attr_is(a, COMPILER_NS, "FixedBufferAttribute"))
                        {
                            continue;
                        }
                        let sig = index.md.decode_field_sig(f.signature)?;
                        collect_sig_type_refs(index, &sig, &mut refs)?;
                    }
                }
                Some(TypeKind::Delegate { invoke_row, .. }) => {
                    let md = index.md.method_def(*invoke_row)?;
                    let sig = index.md.decode_method_sig(md.signature)?;
                    collect_sig_type_refs(index, &sig.ret, &mut refs)?;
                    for p in &sig.params {
                        collect_sig_type_refs(index, p, &mut refs)?;
                    }
                }
                Some(TypeKind::ComInterface { row, .. }) => {
                    for &iface in index.md.interfaces_for_type(*row) {
                        if let Some((ins, iname)) = index.resolve_tdr(iface)?
                            && index.type_rows.contains_key(&(ins.clone(), iname.clone()))
                        {
                            refs.push((ins, iname));
                        }
                    }
                    for mrow in index.md.type_def_method_range(*row)? {
                        let md = index.md.method_def(mrow)?;
                        let sig = index.md.decode_method_sig(md.signature)?;
                        collect_sig_type_refs(index, &sig.ret, &mut refs)?;
                        for p in &sig.params {
                            collect_sig_type_refs(index, p, &mut refs)?;
                        }
                    }
                }
                Some(TypeKind::Handle {
                    raii_free: Some(free_name),
                    local: false,
                    ..
                }) => {
                    if let Some(mrows) = index.functions_by_name.get(free_name)
                        && mrows.len() == 1
                    {
                        enqueue(Item::Function(mrows[0]), &mut closure, &mut queue)?;
                    }
                }
                _ => {}
            },
            Item::Constant(_) => {}
        }
        for (rns, rname) in refs {
            // Do not pull in scalar aliases / PWSTR / PSTR / IUnknown as separate module items
            // unless the user explicitly listed them — they expand inline or to `Com.IUnknown`.
            if matches!(
                index.type_kind(&rns, &rname),
                Some(
                    TypeKind::ScalarAlias(_)
                        | TypeKind::Pwstr
                        | TypeKind::Pstr
                        | TypeKind::Bstr
                        | TypeKind::IUnknown
                        | TypeKind::GuidStruct
                )
            ) {
                continue;
            }
            enqueue(Item::Type(rns, rname), &mut closure, &mut queue)?;
        }
    }

    Ok(closure)
}

#[derive(Clone, Debug)]
struct TypePlan {
    module_segments: Vec<String>,
    tsuzuri_name: String,
    input_only: bool,
    emitted: bool,
}

#[derive(Clone, Debug)]
struct ModuleNames {
    types: BTreeSet<String>,
    values: BTreeSet<String>,
}

impl ModuleNames {
    fn alloc_type(&mut self, base: String) -> String {
        let candidate = type_name(base);
        if self.types.insert(candidate.clone()) {
            return candidate;
        }
        for n in 2.. {
            let next = format!("{candidate}_{n}");
            if self.types.insert(next.clone()) {
                return next;
            }
        }
        unreachable!()
    }

    fn alloc_value(&mut self, base: String) -> String {
        let candidate = value_name(base);
        if self.values.insert(candidate.clone()) {
            return candidate;
        }
        for n in 2.. {
            let next = format!("{candidate}_{n}");
            if self.values.insert(next.clone()) {
                return next;
            }
        }
        unreachable!()
    }
}

/// Checks whether a reference from `caller_segments` to `target_segments` (rendered as
/// `target_segments.join("::")`) would accidentally hit an inner generated module first.
fn check_reference_ambiguity(
    caller_segments: &[String],
    target_segments: &[String],
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<(), WinmdGenError> {
    if caller_segments == target_segments {
        return Ok(());
    }
    // Outer namespace resolution tries caller's enclosing scopes from innermost outward:
    // `caller_segments[..depth] + target_segments`.
    let max_depth = caller_segments.len().saturating_sub(1);
    for depth in (1..=max_depth).rev() {
        let mut candidate = caller_segments[..depth].to_vec();
        candidate.extend(target_segments.iter().cloned());
        if all_modules.contains(&candidate) {
            return Err(WinmdGenError::AmbiguousModule(format!(
                "generated module reference '{}' from '{}' would resolve to inner module '{}'",
                segments_to_module_ref(target_segments),
                segments_to_module_ref(caller_segments),
                segments_to_module_ref(&candidate),
            )));
        }
    }
    Ok(())
}

fn qualify_type(
    caller_segments: &[String],
    target: &TypePlan,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<String, WinmdGenError> {
    if caller_segments == target.module_segments.as_slice() {
        Ok(target.tsuzuri_name.clone())
    } else {
        check_reference_ambiguity(caller_segments, &target.module_segments, all_modules)?;
        Ok(format!(
            "{}.{}",
            segments_to_module_ref(&target.module_segments),
            target.tsuzuri_name
        ))
    }
}

fn qualify_value(
    caller_segments: &[String],
    target_segments: &[String],
    fn_name: &str,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<String, WinmdGenError> {
    if caller_segments == target_segments {
        Ok(fn_name.to_owned())
    } else {
        check_reference_ambiguity(caller_segments, target_segments, all_modules)?;
        Ok(format!(
            "{}.{fn_name}",
            segments_to_module_ref(target_segments)
        ))
    }
}

/// Formats an integer constant value with its Tsuzuri suffix (handling minimum signed integers safely).
fn format_int_constant(ty: &str, val: i128) -> String {
    match ty {
        "i8" if val == i128::from(i8::MIN) => "(-127i8 - 1i8)".to_owned(),
        "i16" if val == i128::from(i16::MIN) => "(-32767i16 - 1i16)".to_owned(),
        "i32" if val == i128::from(i32::MIN) => "(-2147483647i32 - 1i32)".to_owned(),
        "i64" if val == i128::from(i64::MIN) => "(-9223372036854775807i64 - 1i64)".to_owned(),
        _ => format!("{val}{ty}"),
    }
}

fn format_uint_constant(ty: &str, val: u64) -> String {
    format!("{val}{ty}")
}

struct StructBody {
    fields: Vec<(String, String)>,
    input_only: bool,
}

struct MappedFunction {
    lines: Vec<String>,
    single_handle_param: Option<(String, String, bool)>,
}

/// Checks if a `SigType` is a pointer or byref, returning the pointee type.
fn as_pointer(ty: &SigType) -> Option<&SigType> {
    match ty {
        SigType::Ptr(inner) | SigType::ByRef(inner) => Some(inner),
        _ => None,
    }
}

/// Extracts `NativeArrayInfoAttribute.CountParamIndex` (0-based parameter index).
fn native_array_count_param(attrs: &[DecodedAttr]) -> Option<usize> {
    for attr in attrs {
        if is_win32_attr(attr, "NativeArrayInfoAttribute")
            && let Some(val) = attr.named_arg("CountParamIndex").and_then(|v| v.as_i64())
            && val >= 0
        {
            return Some(val as usize);
        }
    }
    None
}

fn has_win32_attr(attrs: &[DecodedAttr], short: &str) -> bool {
    attrs.iter().any(|a| is_win32_attr(a, short))
}

/// Allowed element types for Tsuzuri `@count` / `ref [T]` / `ref mut [T]` buffers (W13).
fn buffer_element_scalar(ty: &str) -> bool {
    matches!(
        ty,
        "i8" | "i16" | "i32" | "i64" | "i8u" | "i16u" | "i32u" | "i64u" | "f32" | "f64"
    )
}

/// Allowed `@count(pos, len_type)` length types (W13).
fn count_length_type(ty: &str) -> bool {
    matches!(ty, "i32" | "i32u" | "i64" | "i64u")
}

/// Public test helper exposing [`namespace_to_segments`] validation.
pub fn validate_namespace_segments(namespace: &str) -> Result<Option<Vec<String>>, WinmdGenError> {
    namespace_to_segments(namespace)
}

/// Generates Tsuzuri modules from `md` according to `api_list_text`.
pub fn generate_winmd(
    md: &Metadata,
    api_list_text: &str,
    header: &WinmdHeaderInfo<'_>,
) -> Result<WinmdGenerated, WinmdGenError> {
    let patterns = parse_api_list(api_list_text)?;
    let index = Index::build(md)?;
    let closure = collect_closure(&index, &patterns)?;

    // Group items by namespace (O(N log N) via pre-indexed maps).
    let fn_by_row: BTreeMap<u32, (&str, &str)> = index
        .api_functions
        .iter()
        .map(|(ns, name, row)| (*row, (ns.as_str(), name.as_str())))
        .collect();
    let const_by_row: BTreeMap<u32, (&str, &str)> = index
        .api_constants
        .iter()
        .map(|(ns, name, row)| (*row, (ns.as_str(), name.as_str())))
        .collect();
    let mut namespaces: BTreeSet<String> = BTreeSet::new();
    let mut type_items: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut fn_items: BTreeMap<String, Vec<(String, u32)>> = BTreeMap::new();
    let mut const_items: BTreeMap<String, Vec<(String, u32)>> = BTreeMap::new();

    for item in &closure {
        match item {
            Item::Type(ns, name) => {
                // Skip scalar aliases / PWSTR / PSTR / IUnknown / Guid from emitting standalone declarations.
                if matches!(
                    index.type_kind(ns, name),
                    Some(
                        TypeKind::ScalarAlias(_)
                            | TypeKind::Pwstr
                            | TypeKind::Pstr
                            | TypeKind::Bstr
                            | TypeKind::IUnknown
                            | TypeKind::GuidStruct
                    )
                ) {
                    continue;
                }
                namespaces.insert(ns.clone());
                type_items.entry(ns.clone()).or_default().push(name.clone());
            }
            Item::Function(mrow) => {
                if let Some(&(ns, mname)) = fn_by_row.get(mrow) {
                    namespaces.insert(ns.to_owned());
                    fn_items
                        .entry(ns.to_owned())
                        .or_default()
                        .push((mname.to_owned(), *mrow));
                }
            }
            Item::Constant(frow) => {
                if let Some(&(ns, fname)) = const_by_row.get(frow) {
                    namespaces.insert(ns.to_owned());
                    const_items
                        .entry(ns.to_owned())
                        .or_default()
                        .push((fname.to_owned(), *frow));
                }
            }
        }
    }

    // Map each namespace to its module segments and collect the set of all generated modules,
    // rejecting distinct namespaces that normalize to colliding (including case-insensitive) paths.
    let mut ns_segments: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut all_modules: BTreeSet<Vec<String>> = BTreeSet::new();
    let mut seen_paths_ci: BTreeMap<String, String> = BTreeMap::new();
    for ns in &namespaces {
        let Some(segs) = namespace_to_segments(ns)? else {
            continue;
        };
        let rel = segments_to_rel_path(&segs);
        let key_ci = rel.to_ascii_lowercase();
        if let Some(previous_ns) = seen_paths_ci.insert(key_ci, ns.clone()) {
            return Err(WinmdGenError::AmbiguousModule(format!(
                "namespaces '{previous_ns}' and '{ns}' both normalize to module path '{rel}'"
            )));
        }
        ns_segments.insert(ns.clone(), segs.clone());
        all_modules.insert(segs);
    }

    // Reserve deterministic Tsuzuri names for all types first so cross-module references resolve cleanly.
    let mut module_names: BTreeMap<String, ModuleNames> = BTreeMap::new();
    let mut type_plans: BTreeMap<(String, String), TypePlan> = BTreeMap::new();

    for (ns, names) in &type_items {
        let Some(segs) = ns_segments.get(ns) else {
            continue;
        };
        let mnames = module_names
            .entry(ns.clone())
            .or_insert_with(|| ModuleNames {
                types: BTreeSet::new(),
                values: BTreeSet::new(),
            });
        let mut sorted = names.clone();
        sorted.sort();
        for name in sorted {
            let Some(kind) = index.type_kind(ns, &name) else {
                continue;
            };
            match kind {
                TypeKind::Handle { .. }
                | TypeKind::Struct { .. }
                | TypeKind::Delegate { .. }
                | TypeKind::ComInterface { .. } => {
                    let tz_name = mnames.alloc_type(pascal_case(&name));
                    type_plans.insert(
                        (ns.clone(), name),
                        TypePlan {
                            module_segments: segs.clone(),
                            tsuzuri_name: tz_name,
                            input_only: false,
                            emitted: false,
                        },
                    );
                }
                _ => {}
            }
        }
    }

    // Determine which structs, delegates, handles, and COM interfaces can be emitted (fixed point
    // so a struct referencing a skipped struct is also skipped rather than emitting dangling names).
    // Step A: handles are always emittable.
    for ((ns, name), plan) in &mut type_plans {
        if matches!(index.type_kind(ns, name), Some(TypeKind::Handle { .. })) {
            plan.emitted = true;
        }
    }

    // Step B: delegates (only depend on scalars and handles).
    let mut delegate_sigs: BTreeMap<(String, String), Result<String, String>> = BTreeMap::new();
    let delegate_keys: Vec<(String, String)> = type_plans
        .keys()
        .filter(|(ns, name)| matches!(index.type_kind(ns, name), Some(TypeKind::Delegate { .. })))
        .cloned()
        .collect();
    for (ns, name) in &delegate_keys {
        let Some(TypeKind::Delegate { invoke_row, .. }) = index.type_kind(ns, name) else {
            continue;
        };
        let caller_segs = &ns_segments[ns];
        match map_callback_sig(&index, *invoke_row, caller_segs, &type_plans, &all_modules)? {
            Ok(sig_text) => {
                if let Some(plan) = type_plans.get_mut(&(ns.clone(), name.clone())) {
                    plan.emitted = true;
                }
                delegate_sigs.insert((ns.clone(), name.clone()), Ok(sig_text));
            }
            Err(reason) => {
                delegate_sigs.insert((ns.clone(), name.clone()), Err(reason));
            }
        }
    }

    // Step C: structs (iterative fixed point because structs can nest other structs).
    let struct_keys: Vec<(String, String)> = type_plans
        .keys()
        .filter(|(ns, name)| matches!(index.type_kind(ns, name), Some(TypeKind::Struct { .. })))
        .cloned()
        .collect();
    let mut struct_bodies: BTreeMap<(String, String), Result<StructBody, String>> = BTreeMap::new();
    loop {
        let mut progress = false;
        for (ns, name) in &struct_keys {
            if type_plans[&(ns.clone(), name.clone())].emitted {
                continue;
            }
            let Some(TypeKind::Struct { row, .. }) = index.type_kind(ns, name) else {
                continue;
            };
            let caller_segs = &ns_segments[ns];
            match map_struct_fields(&index, *row, caller_segs, &type_plans, &all_modules)? {
                Ok(body) => {
                    let plan = type_plans.get_mut(&(ns.clone(), name.clone())).unwrap();
                    plan.emitted = true;
                    plan.input_only = body.input_only;
                    struct_bodies.insert((ns.clone(), name.clone()), Ok(body));
                    progress = true;
                }
                Err(reason) => {
                    struct_bodies.insert((ns.clone(), name.clone()), Err(reason));
                }
            }
        }
        if !progress {
            break;
        }
    }

    // Step D: COM interfaces (iterative fixed point over base interfaces and referenced interfaces).
    let iface_keys: Vec<(String, String)> = type_plans
        .keys()
        .filter(|(ns, name)| {
            matches!(
                index.type_kind(ns, name),
                Some(TypeKind::ComInterface { .. })
            )
        })
        .cloned()
        .collect();
    // Pre-mark COM interfaces whose inheritance chain reaches `IUnknown` as tentatively emittable
    // so mutually/self-referencing interface methods (e.g. `ISample::OpenChild(out ISample)`) resolve,
    // then prune any interface whose methods or base cannot be mapped.
    // Note: C# compilers emit transitive InterfaceImpl rows (e.g. both `ISample` and `IUnknown` on
    // `ISampleChild`); pick the unique most-derived direct base by dropping any base that is an
    // ancestor of another base in the same list.
    let mut raw_bases: BTreeMap<(String, String), Vec<(String, String)>> = BTreeMap::new();
    for (ns, name) in &iface_keys {
        let Some(TypeKind::ComInterface { row, .. }) = index.type_kind(ns, name) else {
            continue;
        };
        let mut list = Vec::new();
        for &iface in index.md.interfaces_for_type(*row) {
            if let Some(pair) = index.resolve_tdr(iface)? {
                list.push(pair);
            }
        }
        raw_bases.insert((ns.clone(), name.clone()), list);
    }
    let mut iface_bases: BTreeMap<(String, String), Option<(String, String)>> = BTreeMap::new();
    for (ns, name) in &iface_keys {
        let key = (ns.clone(), name.clone());
        let Some(list) = raw_bases.get(&key) else {
            continue;
        };
        let direct: Vec<&(String, String)> = list
            .iter()
            .filter(|candidate| {
                !list.iter().any(|other| {
                    other != *candidate
                        && raw_bases
                            .get(other)
                            .is_some_and(|anc| anc.contains(candidate))
                })
            })
            .collect();
        if direct.len() == 1 {
            let (bns, bname) = direct[0];
            if matches!(index.type_kind(bns, bname), Some(TypeKind::IUnknown)) {
                iface_bases.insert(key.clone(), None);
                type_plans.get_mut(&key).unwrap().emitted = true;
            } else if type_plans.contains_key(&(bns.clone(), bname.clone())) {
                iface_bases.insert(key.clone(), Some((bns.clone(), bname.clone())));
                type_plans.get_mut(&key).unwrap().emitted = true;
            }
        }
    }
    // Verify each tentatively emittable COM interface reaches `IUnknown` without cycles (depth <= 32).
    for key in &iface_keys {
        if !type_plans[key].emitted {
            continue;
        }
        let mut cursor = key.clone();
        let mut reached = false;
        for _ in 0..32 {
            match iface_bases.get(&cursor) {
                Some(None) => {
                    reached = true;
                    break;
                }
                Some(Some(parent)) if type_plans.get(parent).is_some_and(|p| p.emitted) => {
                    cursor = parent.clone();
                }
                _ => break,
            }
        }
        if !reached {
            type_plans.get_mut(key).unwrap().emitted = false;
        }
    }

    // Validate COM interface methods; if any method fails, drop the whole interface (preserving vtable slot integrity) and re-check dependents.
    let mut iface_methods: BTreeMap<(String, String), Result<Vec<String>, String>> =
        BTreeMap::new();
    loop {
        let mut pruned = false;
        // Collect inherited method names in base-before-derived order.
        let mut inherited_names: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
        for key in &iface_keys {
            if !type_plans[key].emitted {
                continue;
            }
            if let Some(Some(parent)) = iface_bases.get(key)
                && !type_plans[parent].emitted
            {
                type_plans.get_mut(key).unwrap().emitted = false;
                iface_methods.insert(
                    key.clone(),
                    Err(format!("base interface '{}' was skipped", parent.1)),
                );
                pruned = true;
                continue;
            }
            // Build ancestor chain from root down to parent.
            let mut chain = Vec::new();
            let mut cur = key.clone();
            while let Some(Some(parent)) = iface_bases.get(&cur) {
                chain.push(parent.clone());
                cur = parent.clone();
            }
            chain.reverse();
            let mut used = BTreeSet::new();
            used.insert("methods".to_owned());
            for anc in chain {
                if let Some(TypeKind::ComInterface { row, .. }) = index.type_kind(&anc.0, &anc.1) {
                    for mrow in index.md.type_def_method_range(*row)? {
                        let m = index.md.method_def(mrow)?;
                        let mname = alloc_com_method_name(index.md.string(m.name)?, &mut used);
                        used.insert(mname);
                    }
                }
            }
            inherited_names.insert(key.clone(), used);
        }
        if pruned {
            continue;
        }
        for key in &iface_keys {
            if !type_plans[key].emitted {
                if !iface_methods.contains_key(key) {
                    iface_methods.insert(
                        key.clone(),
                        Err("interface does not inherit from IUnknown".to_owned()),
                    );
                }
                continue;
            }
            let Some(TypeKind::ComInterface { row, .. }) = index.type_kind(&key.0, &key.1) else {
                continue;
            };
            let caller_segs = &ns_segments[&key.0];
            let mut used = inherited_names.remove(key).unwrap_or_default();
            match map_com_interface_methods(
                &index,
                *row,
                caller_segs,
                &type_plans,
                &all_modules,
                &mut used,
            )? {
                Ok(lines) => {
                    iface_methods.insert(key.clone(), Ok(lines));
                }
                Err(reason) => {
                    type_plans.get_mut(key).unwrap().emitted = false;
                    iface_methods.insert(key.clone(), Err(reason));
                    pruned = true;
                }
            }
        }
        if !pruned {
            break;
        }
    }

    // Pre-plan function names and signatures so RAIIFree wrappers know whether their free function
    // is emitted and how to call it (for example `let _ = free_library self.handle`).
    #[derive(Clone)]
    struct FnPlan {
        module_segments: Vec<String>,
        tsuzuri_name: String,
        win32_name: String,
        /// Whether this function takes a single parameter matching a handle (or Maybe<handle>).
        single_handle_param: Option<(String, String, bool)>,
        lines: Result<Vec<String>, String>,
    }

    let mut fn_plans: BTreeMap<u32, FnPlan> = BTreeMap::new();
    let mut fn_by_win32_name: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for (ns, list) in &fn_items {
        let Some(segs) = ns_segments.get(ns) else {
            continue;
        };
        let mnames = module_names
            .entry(ns.clone())
            .or_insert_with(|| ModuleNames {
                types: BTreeSet::new(),
                values: BTreeSet::new(),
            });
        let mut sorted = list.clone();
        sorted.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        for (mname, mrow) in sorted {
            let tz_name = mnames.alloc_value(snake_case(&mname));
            let mapped = map_api_function(
                &index,
                mrow,
                &mname,
                &tz_name,
                segs,
                &type_plans,
                &all_modules,
            )?;
            let (lines, single_handle_param) = match mapped {
                Ok(m) => (Ok(m.lines), m.single_handle_param),
                Err(reason) => (Err(reason), None),
            };
            if lines.is_ok() {
                fn_by_win32_name
                    .entry(mname.clone())
                    .or_default()
                    .push(mrow);
            }
            fn_plans.insert(
                mrow,
                FnPlan {
                    module_segments: segs.clone(),
                    tsuzuri_name: tz_name,
                    win32_name: mname,
                    single_handle_param,
                    lines,
                },
            );
        }
    }

    // Emit each module deterministically in specification §6 order:
    // constants -> enums -> handles (+ Owned RAIIFree wrappers) -> structs (+ extern view) -> delegates -> COM interfaces -> functions.
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    let mut skipped: Vec<WinmdSkipped> = Vec::new();

    for ns in &namespaces {
        let Some(segs) = ns_segments.get(ns) else {
            continue;
        };
        let mnames = module_names
            .entry(ns.clone())
            .or_insert_with(|| ModuleNames {
                types: BTreeSet::new(),
                values: BTreeSet::new(),
            });
        let mut out = Vec::new();
        out.push(MARKER.to_owned());
        out.push(format!(
            "// winmd: {} sha256={}",
            sanitize(header.winmd_name),
            header.winmd_sha256
        ));
        out.push(format!(
            "// api: {} sha256={}",
            sanitize(header.api_name),
            header.api_sha256
        ));
        out.push("// target: windows x86_64 aarch64".to_owned());
        out.push(TRUSTED_NOTE.to_owned());

        let mut body_sections: Vec<Vec<String>> = Vec::new();

        // 1. Constants (Apis static fields + CLSID coclasses)
        let mut const_lines = Vec::new();
        if let Some(list) = const_items.get(ns) {
            let mut sorted = list.clone();
            sorted.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            for (fname, frow) in sorted {
                match emit_api_constant(&index, frow, &fname, mnames)? {
                    Ok(line) => const_lines.push(line),
                    Err(reason) => {
                        const_lines.push(skipped_comment(&fname, &reason));
                        skipped.push(WinmdSkipped {
                            name: sanitize(&fname),
                            reason: sanitize(&reason),
                        });
                    }
                }
            }
        }
        if let Some(tnames) = type_items.get(ns) {
            let mut sorted = tnames.clone();
            sorted.sort();
            for tname in sorted {
                if let Some(TypeKind::Coclass { iid }) = index.type_kind(ns, &tname) {
                    if !ascii_identifier(&tname) {
                        const_lines.push(skipped_comment(&tname, "non-identifier coclass name"));
                        skipped.push(WinmdSkipped {
                            name: sanitize(&tname),
                            reason: "non-identifier coclass name".to_owned(),
                        });
                        continue;
                    }
                    let cname = mnames.alloc_value(format!("CLSID_{tname}"));
                    const_lines.push(format!("const {cname}: string = \"{iid}\""));
                }
            }
        }
        if !const_lines.is_empty() {
            body_sections.push(const_lines);
        }

        // 2. Enums
        let mut enum_lines = Vec::new();
        if let Some(tnames) = type_items.get(ns) {
            let mut sorted = tnames.clone();
            sorted.sort();
            for tname in sorted {
                if let Some(TypeKind::Enum { row, underlying }) = index.type_kind(ns, &tname) {
                    for frow in index.md.type_def_field_range(*row)? {
                        let f = index.md.field(frow)?;
                        if f.flags & FIELD_ATTR_STATIC == 0 {
                            continue;
                        }
                        let ename = index.md.string(f.name)?;
                        if !ascii_identifier(ename) {
                            enum_lines
                                .push(skipped_comment(ename, "non-identifier enum constant name"));
                            skipped.push(WinmdSkipped {
                                name: sanitize(ename),
                                reason: "non-identifier enum constant name".to_owned(),
                            });
                            continue;
                        }
                        if let Some(cval) = index.md.constant_for_field(frow)?
                            && let Some(lit) = format_constant_for_scalar(underlying, &cval)
                        {
                            let cname = mnames.alloc_value(ename.to_owned());
                            enum_lines.push(format!("const {cname}: {underlying} = {lit}"));
                        }
                    }
                }
            }
        }
        if !enum_lines.is_empty() {
            body_sections.push(enum_lines);
        }

        // 3. Handles (+ RAIIFree Owned* wrappers)
        let mut handle_lines = Vec::new();
        if let Some(tnames) = type_items.get(ns) {
            let mut sorted = tnames.clone();
            sorted.sort();
            for tname in sorted {
                if let Some(TypeKind::Handle {
                    local, raii_free, ..
                }) = index.type_kind(ns, &tname)
                {
                    let plan = &type_plans[&(ns.clone(), tname.clone())];
                    let modifier = if *local { "local" } else { "copy" };
                    handle_lines.push(format!("extern type {modifier} {}", plan.tsuzuri_name));
                    if !*local
                        && let Some(free_name) = raii_free
                        && let Some(mrows) = fn_by_win32_name.get(free_name)
                        && mrows.len() == 1
                        && let Some(fplan) = fn_plans.get(&mrows[0])
                        && let Some((hns, hname, optional)) = &fplan.single_handle_param
                        && hns == ns
                        && hname == &tname
                    {
                        let owned_name = mnames.alloc_type(format!("Owned{}", plan.tsuzuri_name));
                        let callee = qualify_value(
                            segs,
                            &fplan.module_segments,
                            &fplan.tsuzuri_name,
                            &all_modules,
                        )?;
                        let arg_expr = if *optional {
                            "Maybe.Some value.handle".to_owned()
                        } else {
                            "value.handle".to_owned()
                        };
                        handle_lines.push(format!(
                            "record {owned_name} {{ handle: {} }}",
                            plan.tsuzuri_name
                        ));
                        handle_lines.push(format!(
                            "instance Drop<{owned_name}> {{ fn drop value = {{ let _ = {callee} ({arg_expr}); () }} }}"
                        ));
                    }
                }
            }
        }
        if !handle_lines.is_empty() {
            body_sections.push(handle_lines);
        }

        // 4. Structs (+ Phase 2 message `extern view`) + skipped non-struct types
        let mut struct_lines = Vec::new();
        if let Some(tnames) = type_items.get(ns) {
            let mut sorted = tnames.clone();
            sorted.sort();
            for tname in sorted {
                match index.type_kind(ns, &tname) {
                    Some(TypeKind::Struct { pack, .. }) => {
                        let key = (ns.clone(), tname.clone());
                        let plan = &type_plans[&key];
                        match struct_bodies.get(&key) {
                            Some(Ok(body)) => {
                                if let Some(p) = pack {
                                    struct_lines.push(format!("@c_layout(pack = {p})"));
                                } else {
                                    struct_lines.push("@c_layout".to_owned());
                                }
                                let field_list: Vec<String> = body
                                    .fields
                                    .iter()
                                    .map(|(fname, fty)| format!("{fname}: {fty}"))
                                    .collect();
                                struct_lines.push(format!(
                                    "record {} {{ {} }}",
                                    plan.tsuzuri_name,
                                    field_list.join(", ")
                                ));
                                if !body.input_only
                                    && MESSAGE_VIEW_STRUCTS.contains(&tname.as_str())
                                {
                                    let read_name =
                                        mnames.alloc_value(format!("read_{}", snake_case(&tname)));
                                    let write_name =
                                        mnames.alloc_value(format!("write_{}", snake_case(&tname)));
                                    struct_lines.push(format!(
                                        "extern view def {read_name} :: ExternAddr -> {}",
                                        plan.tsuzuri_name
                                    ));
                                    struct_lines.push(format!(
                                        "extern view def {write_name} :: ExternAddr -> ref {} -> unit",
                                        plan.tsuzuri_name
                                    ));
                                }
                            }
                            Some(Err(reason)) => {
                                struct_lines.push(skipped_comment(&tname, reason));
                                skipped.push(WinmdSkipped {
                                    name: sanitize(&tname),
                                    reason: sanitize(reason),
                                });
                            }
                            None => {}
                        }
                    }
                    Some(TypeKind::Skipped(reason)) => {
                        struct_lines.push(skipped_comment(&tname, reason));
                        skipped.push(WinmdSkipped {
                            name: sanitize(&tname),
                            reason: sanitize(reason),
                        });
                    }
                    _ => {}
                }
            }
        }
        if !struct_lines.is_empty() {
            body_sections.push(struct_lines);
        }

        // 5. Delegates
        let mut delegate_lines = Vec::new();
        if let Some(tnames) = type_items.get(ns) {
            let mut sorted = tnames.clone();
            sorted.sort();
            for tname in sorted {
                if matches!(index.type_kind(ns, &tname), Some(TypeKind::Delegate { .. })) {
                    let key = (ns.clone(), tname.clone());
                    let plan = &type_plans[&key];
                    match delegate_sigs.get(&key) {
                        Some(Ok(sig_text)) => {
                            delegate_lines.push(format!("type {} = {sig_text}", plan.tsuzuri_name));
                        }
                        Some(Err(reason)) => {
                            delegate_lines.push(skipped_comment(&tname, reason));
                            skipped.push(WinmdSkipped {
                                name: sanitize(&tname),
                                reason: sanitize(reason),
                            });
                        }
                        None => {}
                    }
                }
            }
        }
        if !delegate_lines.is_empty() {
            body_sections.push(delegate_lines);
        }

        // 6. COM Interfaces (Phase 2)
        let mut iface_lines = Vec::new();
        if let Some(tnames) = type_items.get(ns) {
            let mut sorted = tnames.clone();
            sorted.sort();
            for tname in sorted {
                if let Some(TypeKind::ComInterface { iid, .. }) = index.type_kind(ns, &tname) {
                    let key = (ns.clone(), tname.clone());
                    let plan = &type_plans[&key];
                    match iface_methods.get(&key) {
                        Some(Ok(methods)) if plan.emitted => {
                            let base_text = match iface_bases.get(&key) {
                                Some(Some(parent)) => {
                                    qualify_type(segs, &type_plans[parent], &all_modules)?
                                }
                                _ => "Com.IUnknown".to_owned(),
                            };
                            if methods.is_empty() {
                                iface_lines.push(format!(
                                    "extern interface {} : {base_text} \"{iid}\" {{}}",
                                    plan.tsuzuri_name
                                ));
                            } else {
                                iface_lines.push(format!(
                                    "extern interface {} : {base_text} \"{iid}\" {{",
                                    plan.tsuzuri_name
                                ));
                                for m in methods {
                                    iface_lines.push(format!("    {m}"));
                                }
                                iface_lines.push("}".to_owned());
                            }
                        }
                        Some(Err(reason)) => {
                            iface_lines.push(skipped_comment(&tname, reason));
                            skipped.push(WinmdSkipped {
                                name: sanitize(&tname),
                                reason: sanitize(reason),
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        if !iface_lines.is_empty() {
            body_sections.push(iface_lines);
        }

        // 7. Functions
        let mut fn_lines = Vec::new();
        if let Some(list) = fn_items.get(ns) {
            let mut sorted = list.clone();
            sorted.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            for (_, mrow) in sorted {
                let fplan = &fn_plans[&mrow];
                match &fplan.lines {
                    Ok(lines) => fn_lines.extend(lines.iter().cloned()),
                    Err(reason) => {
                        fn_lines.push(skipped_comment(&fplan.win32_name, reason));
                        skipped.push(WinmdSkipped {
                            name: sanitize(&fplan.win32_name),
                            reason: sanitize(reason),
                        });
                    }
                }
            }
        }
        if !fn_lines.is_empty() {
            body_sections.push(fn_lines);
        }

        for section in body_sections {
            out.push(String::new());
            out.extend(section);
        }
        out.push(String::new());
        files.insert(segments_to_rel_path(segs), out.join("\n"));
    }

    Ok(WinmdGenerated { files, skipped })
}

fn format_constant_for_scalar(ty: &str, value: &ConstantValue) -> Option<String> {
    match (ty, value) {
        ("i8", ConstantValue::I1(v)) => Some(format_int_constant("i8", i128::from(*v))),
        ("i8u", ConstantValue::U1(v)) => Some(format_uint_constant("i8u", u64::from(*v))),
        ("i16", ConstantValue::I2(v)) => Some(format_int_constant("i16", i128::from(*v))),
        ("i16u", ConstantValue::U2(v)) => Some(format_uint_constant("i16u", u64::from(*v))),
        ("i16u", ConstantValue::Char(v)) => Some(format_uint_constant("i16u", u64::from(*v))),
        ("i32", ConstantValue::I4(v)) => Some(format_int_constant("i32", i128::from(*v))),
        ("i32u", ConstantValue::U4(v)) => Some(format_uint_constant("i32u", u64::from(*v))),
        ("i64", ConstantValue::I8(v)) => Some(format_int_constant("i64", i128::from(*v))),
        ("i64u", ConstantValue::U8(v)) => Some(format_uint_constant("i64u", *v)),
        _ => None,
    }
}

fn emit_api_constant(
    index: &Index<'_>,
    frow: u32,
    fname: &str,
    mnames: &mut ModuleNames,
) -> Result<Result<String, String>, WinmdGenError> {
    if !ascii_identifier(fname) {
        return Ok(Err("non-identifier constant name".to_owned()));
    }
    let f = index.md.field(frow)?;
    let fattrs = index.md.custom_attributes_for(AttrParent::field(frow))?;
    // GUID constant?
    if let Some(guid) = fattrs
        .iter()
        .find(|a| is_win32_attr(a, "GuidAttribute"))
        .and_then(DecodedAttr::guid_string)
    {
        let cname = mnames.alloc_value(fname.to_owned());
        return Ok(Ok(format!("const {cname}: string = \"{guid}\"")));
    }
    let sig = index.md.decode_field_sig(f.signature)?;
    if matches!(sig, SigType::String) {
        return Ok(Err("string constant".to_owned()));
    }
    if let Some(cval) = index.md.constant_for_field(frow)? {
        if matches!(cval, ConstantValue::String(_)) {
            return Ok(Err("string constant".to_owned()));
        }
        let target_scalar = if let Some(s) = scalar_from_sig(&sig) {
            Some(s)
        } else if let SigType::ValueType(tdr) = &sig
            && let Some((tns, tname)) = index.resolve_tdr(*tdr)?
        {
            match index.type_kind(&tns, &tname) {
                Some(TypeKind::ScalarAlias(s)) => Some(*s),
                Some(TypeKind::Enum { underlying, .. }) => Some(*underlying),
                _ => None,
            }
        } else {
            None
        };
        if let Some(scalar) = target_scalar
            && let Some(lit) = format_constant_for_scalar(scalar, &cval)
        {
            let cname = mnames.alloc_value(fname.to_owned());
            return Ok(Ok(format!("const {cname}: {scalar} = {lit}")));
        }
    }
    // `[ConstantAttribute("123")]` on typed Win32 constants (for example `HRESULT` / `COLORREF`)
    if let Some(text) = fattrs
        .iter()
        .find(|a| is_win32_attr(a, "ConstantAttribute"))
        .and_then(|a| a.fixed.first())
        .and_then(|v| v.as_str())
    {
        let scalar = match &sig {
            SigType::ValueType(tdr) => {
                if let Some((tns, tname)) = index.resolve_tdr(*tdr)? {
                    match index.type_kind(&tns, &tname) {
                        Some(TypeKind::ScalarAlias(s)) => Some(*s),
                        Some(TypeKind::Enum { underlying, .. }) => Some(*underlying),
                        _ => None,
                    }
                } else {
                    None
                }
            }
            other => scalar_from_sig(other),
        };
        if let Some(scalar) = scalar {
            let trimmed = text.trim();
            if let Ok(v) = trimmed.parse::<i128>() {
                let cname = mnames.alloc_value(fname.to_owned());
                let lit = if scalar.ends_with('u') {
                    if let Ok(uv) = u64::try_from(v) {
                        format_uint_constant(scalar, uv)
                    } else {
                        return Ok(Err("constant value out of range".to_owned()));
                    }
                } else {
                    format_int_constant(scalar, v)
                };
                return Ok(Ok(format!("const {cname}: {scalar} = {lit}")));
            }
        }
    }
    Ok(Err("unsupported constant type".to_owned()))
}

/// Maps a delegate's `Invoke` method signature to a Tsuzuri callback function type string.
fn map_callback_sig(
    index: &Index<'_>,
    invoke_row: u32,
    caller_segs: &[String],
    type_plans: &BTreeMap<(String, String), TypePlan>,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<Result<String, String>, WinmdGenError> {
    let md = index.md.method_def(invoke_row)?;
    let sig = index.md.decode_method_sig(md.signature)?;
    if sig.vararg {
        return Ok(Err("variadic callback".to_owned()));
    }
    let param_rows = collect_param_meta(index.md, invoke_row)?;
    let mut param_types = Vec::new();
    for (idx, pty) in sig.params.iter().enumerate() {
        let pmeta = param_rows.get(&(idx + 1));
        let optional = pmeta.is_some_and(|p| p.flags & PARAM_ATTR_OPTIONAL != 0);
        let mapped = map_callback_value_type(
            index,
            pty,
            optional,
            true,
            caller_segs,
            type_plans,
            all_modules,
        )?;
        match mapped {
            Ok(s) => param_types.push(s),
            Err(reason) => return Ok(Err(reason)),
        }
    }
    if param_types.is_empty() {
        param_types.push("unit".to_owned());
    }
    let ret = match &sig.ret {
        SigType::Void => "unit".to_owned(),
        other => match map_callback_value_type(
            index,
            other,
            false,
            false,
            caller_segs,
            type_plans,
            all_modules,
        )? {
            Ok(s) => s,
            Err(reason) => return Ok(Err(reason)),
        },
    };
    param_types.push(ret);
    Ok(Ok(param_types.join(" -> ")))
}

fn map_callback_value_type(
    index: &Index<'_>,
    ty: &SigType,
    optional: bool,
    allow_handle: bool,
    caller_segs: &[String],
    type_plans: &BTreeMap<(String, String), TypePlan>,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<Result<String, String>, WinmdGenError> {
    if let Some(s) = scalar_from_sig(ty) {
        return Ok(Ok(s.to_owned()));
    }
    match ty {
        SigType::Bool => Ok(Ok("bool".to_owned())),
        SigType::Ptr(inner) if matches!(**inner, SigType::Void) => Ok(Ok("i64".to_owned())),
        SigType::ValueType(tdr) => {
            let Some((tns, tname)) = index.resolve_tdr(*tdr)? else {
                return Ok(Err("unresolved callback type".to_owned()));
            };
            match index.type_kind(&tns, &tname) {
                Some(TypeKind::ScalarAlias(s)) => Ok(Ok((*s).to_owned())),
                Some(TypeKind::Enum { underlying, .. }) => Ok(Ok((*underlying).to_owned())),
                Some(TypeKind::Handle { local, .. }) => {
                    if !allow_handle {
                        return Ok(Err("handle return in callback is not supported".to_owned()));
                    }
                    let Some(plan) = type_plans.get(&(tns, tname)).filter(|p| p.emitted) else {
                        return Ok(Err("unresolved handle type".to_owned()));
                    };
                    let q = qualify_type(caller_segs, plan, all_modules)?;
                    let inner = if *local { format!("ref {q}") } else { q };
                    if optional {
                        Ok(Ok(format!("Maybe<{inner}>")))
                    } else {
                        Ok(Ok(inner))
                    }
                }
                _ => Ok(Err(format!("unsupported callback parameter type {tname}"))),
            }
        }
        _ => Ok(Err("unsupported callback signature".to_owned())),
    }
}

/// Maps all instance fields of a sequential `@c_layout` struct. Returns `(fields, input_only)`.
fn map_struct_fields(
    index: &Index<'_>,
    type_row: u32,
    caller_segs: &[String],
    type_plans: &BTreeMap<(String, String), TypePlan>,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<Result<StructBody, String>, WinmdGenError> {
    let mut fields = Vec::new();
    let mut used_names = BTreeSet::new();
    let mut input_only = false;

    for frow in index.md.type_def_field_range(type_row)? {
        let f = index.md.field(frow)?;
        if f.flags & FIELD_ATTR_STATIC != 0 {
            continue;
        }
        let raw_name = index.md.string(f.name)?;
        if !ascii_identifier(raw_name) {
            return Ok(Err("non-identifier field name".to_owned()));
        }
        let fattrs = index.md.custom_attributes_for(AttrParent::field(frow))?;
        let is_const = has_win32_attr(&fattrs, "ConstAttribute");

        // C# `fixed T name[N]` compiles to `[FixedBufferAttribute(typeof(T), N)]`.
        let field_ty = if let Some(fb) = fattrs
            .iter()
            .find(|a| attr_is(a, COMPILER_NS, "FixedBufferAttribute"))
        {
            let elem_name = fb.fixed.first().and_then(|v| match v {
                crate::winmd::AttrValue::Type(Some(s))
                | crate::winmd::AttrValue::String(Some(s)) => Some(s.as_str()),
                _ => None,
            });
            let len = fb.fixed.get(1).and_then(|v| v.as_i64());
            match (elem_name.and_then(scalar_from_clr_type_name), len) {
                (Some(scalar), Some(n))
                    if n > 0
                        && u64::try_from(n).ok().is_some_and(|count| {
                            count <= crate::check::MAX_FIXED_ARRAY_LENGTH
                                && count.saturating_mul(scalar_byte_size(scalar))
                                    <= crate::check::MAX_VALUE_BYTES as u64
                        }) =>
                {
                    format!("[{scalar}; {n}]")
                }
                (Some(_), Some(n)) if n > 0 => {
                    return Ok(Err(format!(
                        "fixed-length array exceeds {} bytes",
                        crate::check::MAX_VALUE_BYTES
                    )));
                }
                _ => return Ok(Err("unsupported fixed buffer field".to_owned())),
            }
        } else {
            let sig = index.md.decode_field_sig(f.signature)?;
            match map_struct_field_type(
                index,
                &sig,
                is_const,
                caller_segs,
                type_plans,
                all_modules,
            )? {
                Ok((ty_str, field_input_only)) => {
                    input_only |= field_input_only;
                    ty_str
                }
                Err(reason) => return Ok(Err(reason)),
            }
        };

        let mut fname = field_name(raw_name);
        if !used_names.insert(fname.clone()) {
            for n in 2.. {
                let next = format!("{fname}_{n}");
                if used_names.insert(next.clone()) {
                    fname = next;
                    break;
                }
            }
        }
        fields.push((fname, field_ty));
    }

    if fields.is_empty() {
        return Ok(Err("empty struct".to_owned()));
    }
    Ok(Ok(StructBody { fields, input_only }))
}

fn map_struct_field_type(
    index: &Index<'_>,
    ty: &SigType,
    is_const: bool,
    caller_segs: &[String],
    type_plans: &BTreeMap<(String, String), TypePlan>,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<Result<(String, bool), String>, WinmdGenError> {
    if let Some(s) = scalar_from_sig(ty) {
        return Ok(Ok((s.to_owned(), false)));
    }
    match ty {
        SigType::Bool => Ok(Ok(("i8u".to_owned(), false))),
        SigType::Ptr(inner) if matches!(**inner, SigType::Void) => {
            Ok(Ok(("i64".to_owned(), false)))
        }
        SigType::Array {
            element,
            rank,
            sizes,
            ..
        } => {
            if *rank != 1 || sizes.len() != 1 || sizes[0] == 0 {
                return Ok(Err(
                    "unsupported multi-dimensional or empty array field".to_owned()
                ));
            }
            let Some(elem_scalar) = scalar_from_sig(element) else {
                return Ok(Err(
                    "fixed-length array field requires numeric element type".to_owned(),
                ));
            };
            let count = u64::from(sizes[0]);
            if count > crate::check::MAX_FIXED_ARRAY_LENGTH
                || count.saturating_mul(scalar_byte_size(elem_scalar))
                    > crate::check::MAX_VALUE_BYTES as u64
            {
                return Ok(Err(format!(
                    "fixed-length array exceeds {} bytes",
                    crate::check::MAX_VALUE_BYTES
                )));
            }
            Ok(Ok((format!("[{elem_scalar}; {}]", sizes[0]), false)))
        }
        SigType::ValueType(tdr) | SigType::Class(tdr) => {
            let Some((tns, tname)) = index.resolve_tdr(*tdr)? else {
                return Ok(Err("unresolved struct field type".to_owned()));
            };
            match index.type_kind(&tns, &tname) {
                Some(TypeKind::ScalarAlias(s)) => Ok(Ok(((*s).to_owned(), false))),
                Some(TypeKind::Enum { underlying, .. }) => {
                    Ok(Ok(((*underlying).to_owned(), false)))
                }
                Some(TypeKind::Pwstr) => {
                    if is_const {
                        Ok(Ok(("Maybe<ref ZString>".to_owned(), true)))
                    } else {
                        Ok(Err("mutable PWSTR field".to_owned()))
                    }
                }
                Some(TypeKind::Pstr) => Ok(Err("ANSI variant; use the W function".to_owned())),
                Some(TypeKind::Handle { local: false, .. }) => {
                    let Some(plan) = type_plans.get(&(tns, tname)).filter(|p| p.emitted) else {
                        return Ok(Err("unresolved handle field".to_owned()));
                    };
                    let q = qualify_type(caller_segs, plan, all_modules)?;
                    // Win32 struct handle fields are commonly NULL (e.g. WNDCLASSEXW.hIcon, MSG.hwnd).
                    Ok(Ok((format!("Maybe<{q}>"), false)))
                }
                Some(TypeKind::Handle { local: true, .. }) => {
                    Ok(Err("thread-local handle in @c_layout struct".to_owned()))
                }
                Some(TypeKind::Delegate { invoke_row, .. }) => {
                    match map_callback_sig(
                        index,
                        *invoke_row,
                        caller_segs,
                        type_plans,
                        all_modules,
                    )? {
                        Ok(sig_text) => Ok(Ok((format!("FnPtr<({sig_text})>"), true))),
                        Err(reason) => Ok(Err(reason)),
                    }
                }
                Some(TypeKind::Struct { .. }) => {
                    let Some(plan) = type_plans.get(&(tns, tname)).filter(|p| p.emitted) else {
                        return Ok(Err("contains unsupported nested struct".to_owned()));
                    };
                    let q = qualify_type(caller_segs, plan, all_modules)?;
                    Ok(Ok((q, plan.input_only)))
                }
                Some(TypeKind::Skipped(reason)) => Ok(Err(reason.clone())),
                _ => Ok(Err(format!("unsupported struct field type {tname}"))),
            }
        }
        _ => Ok(Err("unsupported struct field type".to_owned())),
    }
}

struct ParamMeta {
    flags: u16,
    attrs: Vec<DecodedAttr>,
}

fn collect_param_meta(
    md: &Metadata,
    method_row: u32,
) -> Result<BTreeMap<usize, ParamMeta>, WinmdGenError> {
    let mut map = BTreeMap::new();
    for prow in md.method_def_param_range(method_row)? {
        let p = md.param(prow)?;
        let attrs = md.custom_attributes_for(AttrParent::param(prow))?;
        map.insert(
            usize::from(p.sequence),
            ParamMeta {
                flags: p.flags,
                attrs,
            },
        );
    }
    Ok(map)
}

fn alloc_com_method_name(raw: &str, used: &mut BTreeSet<String>) -> String {
    let base = value_name(snake_case(raw));
    let base = if base == "methods" {
        "methods_".to_owned()
    } else {
        base
    };
    if used.insert(base.clone()) {
        return base;
    }
    for n in 2.. {
        let next = format!("{base}_{n}");
        if used.insert(next.clone()) {
            return next;
        }
    }
    unreachable!()
}

fn is_guid_ptr(index: &Index<'_>, ty: &SigType) -> Result<bool, WinmdGenError> {
    let Some(inner) = as_pointer(ty) else {
        return Ok(false);
    };
    if let SigType::ValueType(tdr) = inner
        && let Some((ns, name)) = index.resolve_tdr(*tdr)?
    {
        return Ok(ns == "System" && name == "Guid");
    }
    Ok(false)
}

fn is_void_ptr_ptr(ty: &SigType) -> bool {
    if let Some(SigType::Ptr(inner)) = as_pointer(ty) {
        matches!(**inner, SigType::Void)
    } else {
        false
    }
}

fn is_hresult_sig(index: &Index<'_>, ty: &SigType) -> Result<bool, WinmdGenError> {
    if let SigType::ValueType(tdr) = ty
        && let Some((ns, name)) = index.resolve_tdr(*tdr)?
    {
        return Ok(ns == "Windows.Win32.Foundation" && name == "HRESULT");
    }
    Ok(false)
}

/// Maps all methods of a COM interface (Phase 2, W25). If any method is unsupported, returns
/// `Ok(Err(reason))` so the whole interface is skipped and vtable slot offsets never drift.
fn map_com_interface_methods(
    index: &Index<'_>,
    type_row: u32,
    caller_segs: &[String],
    type_plans: &BTreeMap<(String, String), TypePlan>,
    all_modules: &BTreeSet<Vec<String>>,
    used_names: &mut BTreeSet<String>,
) -> Result<Result<Vec<String>, String>, WinmdGenError> {
    let mut out = Vec::new();
    for mrow in index.md.type_def_method_range(type_row)? {
        let md = index.md.method_def(mrow)?;
        let raw_name = index.md.string(md.name)?;
        if !ascii_identifier(raw_name) {
            return Ok(Err("non-identifier COM method name".to_owned()));
        }
        let mattrs = index
            .md
            .custom_attributes_for(AttrParent::method_def(mrow))?;
        if !supports_x64_and_arm64(&mattrs) {
            return Ok(Err(format!(
                "COM method {raw_name}: architecture-specific layout"
            )));
        }
        let sig = index.md.decode_method_sig(md.signature)?;
        if sig.vararg {
            return Ok(Err(format!("variadic COM method {raw_name}")));
        }
        let param_meta = collect_param_meta(index.md, mrow)?;
        // Reject any COM method carrying `NativeArrayInfoAttribute` before both out-to-result
        // conversion and ordinary parameter mapping so an array pointer is never mapped to a
        // scalar temporary (`ref mut T`).
        for idx in 0..sig.params.len() {
            if param_meta
                .get(&(idx + 1))
                .is_some_and(|p| has_win32_attr(&p.attrs, "NativeArrayInfoAttribute"))
            {
                return Ok(Err(format!(
                    "COM method {raw_name}: array parameter is not supported"
                )));
            }
        }
        let nparams = sig.params.len();
        let is_hr = is_hresult_sig(index, &sig.ret)?;

        // Detect COM out-parameter return patterns (W25 Phase 1-2):
        // (a) `REFIID riid` + `[Out][ComOutPtr] void** ppv` -> `Com.Iid<Com.IUnknown>` + `Result<Com.IUnknown, i32>`
        // (b) trailing `[Out] I**` (or `out I`) -> `Result<I, i32>` (or `Result<Maybe<I>, i32>`)
        // (c) trailing `[Out] PWSTR*` -> `Result<ZString, i32>`
        let mut drop_last = false;
        let mut refiid_param: Option<usize> = None;
        let mut ret_override: Option<String> = None;

        if is_hr && nparams >= 1 {
            let last_idx = nparams - 1;
            let last_ty = &sig.params[last_idx];
            let last_meta = param_meta.get(&(last_idx + 1));
            // Out-parameter to `Result<...>` conversion null-initializes the out slot, so only
            // pure `[Out]` parameters (without `[In]`) may be converted.
            let last_out = last_meta
                .is_some_and(|p| p.flags & PARAM_ATTR_OUT != 0 && p.flags & PARAM_ATTR_IN == 0);
            let last_opt = last_meta.is_some_and(|p| p.flags & PARAM_ATTR_OPTIONAL != 0);
            let last_com_out =
                last_meta.is_some_and(|p| has_win32_attr(&p.attrs, "ComOutPtrAttribute"));

            if last_out
                && last_com_out
                && is_void_ptr_ptr(last_ty)
                && nparams >= 2
                && is_guid_ptr(index, &sig.params[last_idx - 1])?
            {
                drop_last = true;
                refiid_param = Some(last_idx - 1);
                ret_override = Some("Result<Com.IUnknown, i32>".to_owned());
            } else if last_out && let Some(pointee) = as_pointer(last_ty) {
                match pointee {
                    SigType::Class(tdr) => {
                        if let Some((ins, iname)) = index.resolve_tdr(*tdr)? {
                            let iface_ty = match index.type_kind(&ins, &iname) {
                                Some(TypeKind::IUnknown) => Some("Com.IUnknown".to_owned()),
                                Some(TypeKind::ComInterface { .. }) => type_plans
                                    .get(&(ins, iname))
                                    .filter(|p| p.emitted)
                                    .map(|p| qualify_type(caller_segs, p, all_modules))
                                    .transpose()?,
                                _ => None,
                            };
                            if let Some(iface_ty) = iface_ty {
                                drop_last = true;
                                ret_override = Some(if last_opt {
                                    format!("Result<Maybe<{iface_ty}>, i32>")
                                } else {
                                    format!("Result<{iface_ty}, i32>")
                                });
                            }
                        }
                    }
                    SigType::ValueType(tdr) => {
                        if let Some((tns, tname)) = index.resolve_tdr(*tdr)?
                            && matches!(index.type_kind(&tns, &tname), Some(TypeKind::Pwstr))
                            && !last_meta
                                .is_some_and(|p| has_win32_attr(&p.attrs, "ConstAttribute"))
                        {
                            drop_last = true;
                            ret_override = Some("Result<ZString, i32>".to_owned());
                        }
                    }
                    _ => {}
                }
            }
        }

        let effective_count = if drop_last { nparams - 1 } else { nparams };
        let mut params_out = Vec::new();
        for (idx, pty) in sig.params.iter().enumerate().take(effective_count) {
            if refiid_param == Some(idx) {
                params_out.push("Com.Iid<Com.IUnknown>".to_owned());
                continue;
            }
            let pmeta = param_meta.get(&(idx + 1));
            match map_com_param(index, pty, pmeta, caller_segs, type_plans, all_modules)? {
                Ok(s) => params_out.push(s),
                Err(reason) => return Ok(Err(format!("COM method {raw_name}: {reason}"))),
            }
        }
        if params_out.is_empty() {
            params_out.push("unit".to_owned());
        }
        let ret_str = if let Some(r) = ret_override {
            r
        } else {
            match map_com_return(index, &sig.ret, caller_segs, type_plans, all_modules)? {
                Ok(r) => r,
                Err(reason) => return Ok(Err(format!("COM method {raw_name}: {reason}"))),
            }
        };
        params_out.push(ret_str);
        let mname = alloc_com_method_name(raw_name, used_names);
        out.push(format!("{mname} :: {}", params_out.join(" -> ")));
    }
    Ok(Ok(out))
}

fn map_com_param(
    index: &Index<'_>,
    ty: &SigType,
    meta: Option<&ParamMeta>,
    caller_segs: &[String],
    type_plans: &BTreeMap<(String, String), TypePlan>,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<Result<String, String>, WinmdGenError> {
    let flags = meta.map_or(0, |m| m.flags);
    let attrs = meta.map_or(&[][..], |m| m.attrs.as_slice());
    let is_out = flags & PARAM_ATTR_OUT != 0;
    let is_in = flags & PARAM_ATTR_IN != 0;
    let is_opt = flags & PARAM_ATTR_OPTIONAL != 0;
    let is_const = has_win32_attr(attrs, "ConstAttribute");

    if has_win32_attr(attrs, "MemorySizeAttribute")
        || has_win32_attr(attrs, "NullNullTerminatedAttribute")
        || has_win32_attr(attrs, "NativeArrayInfoAttribute")
    {
        return Ok(Err("pointer without a length".to_owned()));
    }
    if let Some(s) = scalar_from_sig(ty) {
        return Ok(Ok(s.to_owned()));
    }
    match ty {
        SigType::Bool => Ok(Ok("bool".to_owned())),
        SigType::Ptr(inner) if matches!(**inner, SigType::Void) => Ok(Ok("i64".to_owned())),
        SigType::Class(tdr) => {
            let Some((ins, iname)) = index.resolve_tdr(*tdr)? else {
                return Ok(Err("unresolved interface parameter".to_owned()));
            };
            let iface_ty = match index.type_kind(&ins, &iname) {
                Some(TypeKind::IUnknown) => "Com.IUnknown".to_owned(),
                Some(TypeKind::ComInterface { .. }) => {
                    let Some(plan) = type_plans.get(&(ins, iname.clone())).filter(|p| p.emitted)
                    else {
                        return Ok(Err(format!("skipped interface {iname}")));
                    };
                    qualify_type(caller_segs, plan, all_modules)?
                }
                _ => return Ok(Err(format!("unsupported COM parameter class {iname}"))),
            };
            if is_opt {
                Ok(Ok(format!("Maybe<ref {iface_ty}>")))
            } else {
                Ok(Ok(format!("ref {iface_ty}")))
            }
        }
        SigType::ValueType(tdr) => {
            let Some((tns, tname)) = index.resolve_tdr(*tdr)? else {
                return Ok(Err("unresolved COM parameter type".to_owned()));
            };
            match index.type_kind(&tns, &tname) {
                Some(TypeKind::ScalarAlias(s)) => Ok(Ok((*s).to_owned())),
                Some(TypeKind::Enum { underlying, .. }) => Ok(Ok((*underlying).to_owned())),
                Some(TypeKind::Pwstr) if is_const => {
                    if is_opt {
                        Ok(Ok("Maybe<ref ZString>".to_owned()))
                    } else {
                        Ok(Ok("ref ZString".to_owned()))
                    }
                }
                Some(TypeKind::Pstr) => Ok(Err("ANSI variant; use the W function".to_owned())),
                Some(TypeKind::Handle { local, .. }) => {
                    let Some(plan) = type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                    else {
                        return Ok(Err(format!("unresolved handle {tname}")));
                    };
                    let q = qualify_type(caller_segs, plan, all_modules)?;
                    let inner = if *local { format!("ref {q}") } else { q };
                    Ok(Ok(if is_opt {
                        format!("Maybe<{inner}>")
                    } else {
                        inner
                    }))
                }
                Some(TypeKind::Struct { .. }) => {
                    let Some(plan) = type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                    else {
                        return Ok(Err(format!("skipped struct {tname}")));
                    };
                    Ok(Ok(qualify_type(caller_segs, plan, all_modules)?))
                }
                _ => Ok(Err(format!("unsupported COM parameter type {tname}"))),
            }
        }
        SigType::Ptr(inner) | SigType::ByRef(inner) => {
            if let Some(s) = scalar_from_sig(inner) {
                if is_out {
                    return Ok(Ok(format!("ref mut {s}")));
                }
                return Ok(Err("pointer without a length".to_owned()));
            }
            if let SigType::ValueType(tdr) = inner.as_ref()
                && let Some((tns, tname)) = index.resolve_tdr(*tdr)?
            {
                match index.type_kind(&tns, &tname) {
                    Some(TypeKind::ScalarAlias(s)) if is_out => {
                        return Ok(Ok(format!("ref mut {s}")));
                    }
                    Some(TypeKind::Enum { underlying, .. }) if is_out => {
                        return Ok(Ok(format!("ref mut {underlying}")));
                    }
                    Some(TypeKind::Handle { local: false, .. }) if is_out => {
                        let Some(plan) =
                            type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                        else {
                            return Ok(Err(format!("unresolved handle {tname}")));
                        };
                        let q = qualify_type(caller_segs, plan, all_modules)?;
                        return Ok(Ok(format!("ref mut {q}")));
                    }
                    Some(TypeKind::Struct { .. }) => {
                        let Some(plan) =
                            type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                        else {
                            return Ok(Err(format!("skipped struct {tname}")));
                        };
                        let q = qualify_type(caller_segs, plan, all_modules)?;
                        if is_out {
                            if plan.input_only {
                                return Ok(Err(format!(
                                    "out parameter of input-only struct {tname}"
                                )));
                            }
                            return Ok(Ok(format!("ref mut {q}")));
                        }
                        if is_in || is_const {
                            return Ok(Ok(if is_opt {
                                format!("Maybe<ref {q}>")
                            } else {
                                format!("ref {q}")
                            }));
                        }
                    }
                    _ => {}
                }
            }
            Ok(Err("pointer without a length".to_owned()))
        }
        _ => Ok(Err("unsupported COM parameter type".to_owned())),
    }
}

fn map_com_return(
    index: &Index<'_>,
    ty: &SigType,
    caller_segs: &[String],
    type_plans: &BTreeMap<(String, String), TypePlan>,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<Result<String, String>, WinmdGenError> {
    if matches!(ty, SigType::Void) {
        return Ok(Ok("unit".to_owned()));
    }
    if let Some(s) = scalar_from_sig(ty) {
        return Ok(Ok(s.to_owned()));
    }
    match ty {
        SigType::Bool => Ok(Ok("bool".to_owned())),
        SigType::Ptr(inner) if matches!(**inner, SigType::Void) => Ok(Ok("i64".to_owned())),
        SigType::ValueType(tdr) => {
            let Some((tns, tname)) = index.resolve_tdr(*tdr)? else {
                return Ok(Err("unresolved COM return type".to_owned()));
            };
            match index.type_kind(&tns, &tname) {
                Some(TypeKind::ScalarAlias(s)) => Ok(Ok((*s).to_owned())),
                Some(TypeKind::Enum { underlying, .. }) => Ok(Ok((*underlying).to_owned())),
                Some(TypeKind::Struct { .. }) => {
                    let Some(plan) = type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                    else {
                        return Ok(Err(format!("skipped struct {tname}")));
                    };
                    if plan.input_only {
                        return Ok(Err(format!("input-only struct {tname} cannot be returned")));
                    }
                    Ok(Ok(qualify_type(caller_segs, plan, all_modules)?))
                }
                _ => Ok(Err(format!("unsupported COM return type {tname}"))),
            }
        }
        _ => Ok(Err("unsupported COM return type".to_owned())),
    }
}

/// Maps one Win32 `Apis` P/Invoke function.
/// Returns `Ok(Ok((emitted_lines, single_handle_param_info)))` or `Ok(Err(skip_reason))`.
#[allow(clippy::too_many_arguments)]
fn map_api_function(
    index: &Index<'_>,
    mrow: u32,
    mname: &str,
    tz_name: &str,
    caller_segs: &[String],
    type_plans: &BTreeMap<(String, String), TypePlan>,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<Result<MappedFunction, String>, WinmdGenError> {
    let md = index.md.method_def(mrow)?;
    let mattrs = index
        .md
        .custom_attributes_for(AttrParent::method_def(mrow))?;
    if !supports_x64_and_arm64(&mattrs) {
        return Ok(Err("architecture-specific layout".to_owned()));
    }
    if has_win32_attr(&mattrs, "AnsiAttribute") {
        return Ok(Err("ANSI variant; use the W function".to_owned()));
    }
    let Some(impl_map) = index.md.impl_map_for_method(mrow) else {
        return Ok(Err("missing DllImport metadata".to_owned()));
    };
    let module_name = index
        .md
        .string(index.md.module_ref(impl_map.import_scope)?.name)?;
    let link_lib = map_import_library(module_name);
    if crate::driver::library_name_error(&link_lib).is_some() {
        return Ok(Err("invalid import library name".to_owned()));
    }
    if !ascii_identifier(mname) {
        return Ok(Err("non-identifier function name".to_owned()));
    }
    let entry_raw = index.md.string(impl_map.import_name)?;
    let entry_point = if entry_raw.is_empty() {
        mname
    } else {
        entry_raw
    };
    if !ascii_identifier(entry_point) {
        return Ok(Err("non-identifier entry point name".to_owned()));
    }
    if crate::abi::RESERVED_SYMBOL_PREFIXES
        .iter()
        .any(|prefix| entry_point.starts_with(prefix))
    {
        return Ok(Err(
            "symbol uses the reserved tz_, tsuzuri, or __ prefix".to_owned()
        ));
    }
    if crate::abi::RESERVED_HOST_SYMBOLS.contains(&entry_point) {
        return Ok(Err("symbol is reserved by the Tsuzuri runtime".to_owned()));
    }
    if entry_point.len() > 255 {
        return Ok(Err("symbol is longer than 255 bytes".to_owned()));
    }
    let supports_last_error = impl_map.mapping_flags & PINVOKE_SUPPORTS_LAST_ERROR != 0;

    let sig: MethodSig = index.md.decode_method_sig(md.signature)?;
    if sig.vararg {
        return Ok(Err("variadic function".to_owned()));
    }
    let param_meta = collect_param_meta(index.md, mrow)?;

    // Check if any parameter uses `PSTR` (ANSI) even if `[Ansi]` was not on the method.
    for pty in &sig.params {
        if let SigType::ValueType(tdr) = pty
            && let Some((tns, tname)) = index.resolve_tdr(*tdr)?
            && matches!(index.type_kind(&tns, &tname), Some(TypeKind::Pstr))
        {
            return Ok(Err("ANSI variant; use the W function".to_owned()));
        }
    }

    // Map parameters, handling `[NativeArrayInfo(CountParamIndex = n)]` buffer/count pairing.
    let mut ts_params: Vec<String> = Vec::new();
    let mut count_attrs: Vec<String> = Vec::new();
    let mut absorbed_count_indices: BTreeSet<usize> = BTreeSet::new();
    let mut single_handle_param: Option<(String, String, bool)> = None;

    for (idx, pty) in sig.params.iter().enumerate() {
        if absorbed_count_indices.contains(&idx) {
            continue;
        }
        let pmeta = param_meta.get(&(idx + 1));
        let flags = pmeta.map_or(0, |m| m.flags);
        let attrs = pmeta.map_or(&[][..], |m| m.attrs.as_slice());
        let is_out = flags & PARAM_ATTR_OUT != 0;
        let is_in = flags & PARAM_ATTR_IN != 0;
        let is_opt = flags & PARAM_ATTR_OPTIONAL != 0;
        let is_const = has_win32_attr(attrs, "ConstAttribute");

        if has_win32_attr(attrs, "MemorySizeAttribute")
            || has_win32_attr(attrs, "NullNullTerminatedAttribute")
        {
            return Ok(Err("pointer without a length".to_owned()));
        }

        // `[Out] PWSTR` + `[NativeArrayInfo(CountParamIndex = n)]` -> `ref mut [i16u]` + `@count`
        if let SigType::ValueType(tdr) = pty
            && let Some((tns, tname)) = index.resolve_tdr(*tdr)?
            && matches!(index.type_kind(&tns, &tname), Some(TypeKind::Pwstr))
            && !is_const
        {
            let Some(count_idx) = native_array_count_param(attrs) else {
                return Ok(Err("pointer without a length".to_owned()));
            };
            if !is_out {
                return Ok(Err("pointer without a length".to_owned()));
            }
            let ts_pos = ts_params.len() + 1;
            if count_idx == idx + 1
                && let Some(count_ty) = sig.params.get(count_idx)
                && let Some(len_scalar) = scalar_from_sig(count_ty)
                && count_length_type(len_scalar)
            {
                absorbed_count_indices.insert(count_idx);
                count_attrs.push(format!("@count({ts_pos}, {len_scalar})"));
            } else {
                count_attrs.push(format!("@count({ts_pos}, none)"));
            }
            ts_params.push("ref mut [i16u]".to_owned());
            continue;
        }

        // Scalar pointer + `[NativeArrayInfo(CountParamIndex = n)]` -> `ref [T]` / `ref mut [T]` + `@count`
        if let Some(count_idx) = native_array_count_param(attrs)
            && let Some(inner) = as_pointer(pty)
            && let Some(elem_scalar) = scalar_from_sig(inner)
            && buffer_element_scalar(elem_scalar)
        {
            let ts_pos = ts_params.len() + 1;
            if count_idx == idx + 1
                && let Some(count_ty) = sig.params.get(count_idx)
                && let Some(len_scalar) = scalar_from_sig(count_ty)
                && count_length_type(len_scalar)
            {
                absorbed_count_indices.insert(count_idx);
                count_attrs.push(format!("@count({ts_pos}, {len_scalar})"));
            } else {
                count_attrs.push(format!("@count({ts_pos}, none)"));
            }
            if is_out {
                ts_params.push(format!("ref mut [{elem_scalar}]"));
            } else {
                ts_params.push(format!("ref [{elem_scalar}]"));
            }
            continue;
        }

        // Never fall back to a scalar pointer (`ref mut T`) when a parameter carries
        // `NativeArrayInfoAttribute` (for example `CountConst = 4` or an unsupported element type),
        // which would let native code write past a single-element temporary.
        if has_win32_attr(attrs, "NativeArrayInfoAttribute") {
            return Ok(Err("unsupported NativeArrayInfo array parameter".to_owned()));
        }

        // Track single-handle parameter for RAIIFree wrapper synthesis.
        if sig.params.len() == 1
            && let SigType::ValueType(tdr) = pty
            && let Some((tns, tname)) = index.resolve_tdr(*tdr)?
            && matches!(index.type_kind(&tns, &tname), Some(TypeKind::Handle { .. }))
        {
            single_handle_param = Some((tns, tname, is_opt));
        }

        let mapped = map_api_param(
            index,
            mname,
            pty,
            is_in,
            is_out,
            is_opt,
            is_const,
            caller_segs,
            type_plans,
            all_modules,
        )?;
        match mapped {
            Ok(s) => ts_params.push(s),
            Err(reason) => return Ok(Err(reason)),
        }
    }

    if ts_params.is_empty() {
        ts_params.push("unit".to_owned());
    }

    let ret_meta = param_meta.get(&0);
    let ret_opt = ret_meta.is_some_and(|m| m.flags & PARAM_ATTR_OPTIONAL != 0);
    let mapped_ret = map_api_return(
        index,
        &sig.ret,
        ret_opt,
        caller_segs,
        type_plans,
        all_modules,
    )?;
    let ret_ty = match mapped_ret {
        Ok(r) => r,
        Err(reason) => return Ok(Err(reason)),
    };
    let final_ret = if supports_last_error {
        format!("{ret_ty} * i32u")
    } else {
        ret_ty
    };
    ts_params.push(final_ret);

    let mut lines = Vec::new();
    lines.push(format!("@link(\"{link_lib}\")"));
    if supports_last_error {
        lines.push("@last_error".to_owned());
    }
    lines.extend(count_attrs);
    lines.push(format!(
        "extern \"{entry_point}\" def {tz_name} :: {}",
        ts_params.join(" -> ")
    ));
    Ok(Ok(MappedFunction {
        lines,
        single_handle_param,
    }))
}

fn is_local_handle_release(fn_name: &str, handle_name: &str, raii_free: Option<&str>) -> bool {
    if raii_free == Some(fn_name) {
        return true;
    }
    matches!(
        (handle_name, fn_name),
        ("HDC", "DeleteDC" | "ReleaseDC")
            | ("HGLRC", "wglDeleteContext")
            | ("HDESK", "CloseDesktop")
            | ("HWINSTA", "CloseWindowStation")
    )
}

#[allow(clippy::too_many_arguments)]
fn map_api_param(
    index: &Index<'_>,
    fn_name: &str,
    ty: &SigType,
    is_in: bool,
    is_out: bool,
    is_opt: bool,
    is_const: bool,
    caller_segs: &[String],
    type_plans: &BTreeMap<(String, String), TypePlan>,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<Result<String, String>, WinmdGenError> {
    if let Some(s) = scalar_from_sig(ty) {
        return Ok(Ok(s.to_owned()));
    }
    match ty {
        SigType::Bool => Ok(Ok("bool".to_owned())),
        SigType::Ptr(inner) if matches!(**inner, SigType::Void) => Ok(Ok("i64".to_owned())),
        SigType::ValueType(tdr) | SigType::Class(tdr) => {
            let Some((tns, tname)) = index.resolve_tdr(*tdr)? else {
                return Ok(Err("unresolved parameter type".to_owned()));
            };
            match index.type_kind(&tns, &tname) {
                Some(TypeKind::ScalarAlias(s)) => Ok(Ok((*s).to_owned())),
                Some(TypeKind::Enum { underlying, .. }) => Ok(Ok((*underlying).to_owned())),
                Some(TypeKind::Pwstr) if is_const => Ok(Ok(if is_opt {
                    "Maybe<ref ZString>".to_owned()
                } else {
                    "ref ZString".to_owned()
                })),
                Some(TypeKind::Pwstr) => Ok(Err("pointer without a length".to_owned())),
                Some(TypeKind::Pstr) => Ok(Err("ANSI variant; use the W function".to_owned())),
                Some(TypeKind::Handle {
                    local, raii_free, ..
                }) => {
                    let Some(plan) = type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                    else {
                        return Ok(Err(format!("unresolved handle {tname}")));
                    };
                    let q = qualify_type(caller_segs, plan, all_modules)?;
                    let inner = if *local
                        && !is_local_handle_release(fn_name, &tname, raii_free.as_deref())
                    {
                        format!("ref {q}")
                    } else {
                        q
                    };
                    Ok(Ok(if is_opt {
                        format!("Maybe<{inner}>")
                    } else {
                        inner
                    }))
                }
                Some(TypeKind::Struct { .. }) => {
                    // W36: by-value `@c_layout` record argument.
                    let Some(plan) = type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                    else {
                        return Ok(Err(format!("skipped struct {tname}")));
                    };
                    Ok(Ok(qualify_type(caller_segs, plan, all_modules)?))
                }
                Some(TypeKind::Delegate { invoke_row, .. }) => {
                    match map_callback_sig(
                        index,
                        *invoke_row,
                        caller_segs,
                        type_plans,
                        all_modules,
                    )? {
                        Ok(sig_text) => Ok(Ok(format!("({sig_text})"))),
                        Err(reason) => Ok(Err(reason)),
                    }
                }
                Some(TypeKind::IUnknown) => Ok(Ok(if is_opt {
                    "Maybe<ref Com.IUnknown>".to_owned()
                } else {
                    "ref Com.IUnknown".to_owned()
                })),
                Some(TypeKind::ComInterface { .. }) => {
                    let Some(plan) = type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                    else {
                        return Ok(Err(format!("skipped interface {tname}")));
                    };
                    let q = qualify_type(caller_segs, plan, all_modules)?;
                    Ok(Ok(if is_opt {
                        format!("Maybe<ref {q}>")
                    } else {
                        format!("ref {q}")
                    }))
                }
                Some(TypeKind::Skipped(reason)) => Ok(Err(reason.clone())),
                _ => Ok(Err(format!("unsupported parameter type {tname}"))),
            }
        }
        SigType::Ptr(inner) | SigType::ByRef(inner) => {
            // `[Out]` scalar pointer -> `ref mut T`
            if let Some(s) = scalar_from_sig(inner) {
                if is_out {
                    return Ok(Ok(format!("ref mut {s}")));
                }
                return Ok(Err("pointer without a length".to_owned()));
            }
            if let SigType::ValueType(tdr) = inner.as_ref()
                && let Some((tns, tname)) = index.resolve_tdr(*tdr)?
            {
                match index.type_kind(&tns, &tname) {
                    Some(TypeKind::ScalarAlias(s)) if is_out => {
                        return Ok(Ok(format!("ref mut {s}")));
                    }
                    Some(TypeKind::Enum { underlying, .. }) if is_out => {
                        return Ok(Ok(format!("ref mut {underlying}")));
                    }
                    Some(TypeKind::Handle { local: false, .. }) if is_out => {
                        let Some(plan) =
                            type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                        else {
                            return Ok(Err(format!("unresolved handle {tname}")));
                        };
                        let q = qualify_type(caller_segs, plan, all_modules)?;
                        return Ok(Ok(format!("ref mut {q}")));
                    }
                    Some(TypeKind::Struct { .. }) => {
                        let Some(plan) =
                            type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                        else {
                            return Ok(Err(format!("skipped struct {tname}")));
                        };
                        let q = qualify_type(caller_segs, plan, all_modules)?;
                        if is_out {
                            if plan.input_only {
                                return Ok(Err(format!(
                                    "out parameter of input-only struct {tname}"
                                )));
                            }
                            return Ok(Ok(format!("ref mut {q}")));
                        }
                        if is_in || is_const {
                            return Ok(Ok(if is_opt {
                                format!("Maybe<ref {q}>")
                            } else {
                                format!("ref {q}")
                            }));
                        }
                    }
                    Some(TypeKind::Skipped(reason)) => return Ok(Err(reason.clone())),
                    _ => {}
                }
            }
            Ok(Err("pointer without a length".to_owned()))
        }
        _ => Ok(Err("unsupported parameter type".to_owned())),
    }
}

fn map_api_return(
    index: &Index<'_>,
    ty: &SigType,
    ret_opt: bool,
    caller_segs: &[String],
    type_plans: &BTreeMap<(String, String), TypePlan>,
    all_modules: &BTreeSet<Vec<String>>,
) -> Result<Result<String, String>, WinmdGenError> {
    if matches!(ty, SigType::Void) {
        return Ok(Ok("unit".to_owned()));
    }
    if let Some(s) = scalar_from_sig(ty) {
        return Ok(Ok(s.to_owned()));
    }
    match ty {
        SigType::Bool => Ok(Ok("bool".to_owned())),
        SigType::Ptr(inner) if matches!(**inner, SigType::Void) => Ok(Ok("i64".to_owned())),
        SigType::ValueType(tdr) => {
            let Some((tns, tname)) = index.resolve_tdr(*tdr)? else {
                return Ok(Err("unresolved return type".to_owned()));
            };
            match index.type_kind(&tns, &tname) {
                Some(TypeKind::ScalarAlias(s)) => Ok(Ok((*s).to_owned())),
                Some(TypeKind::Enum { underlying, .. }) => Ok(Ok((*underlying).to_owned())),
                Some(TypeKind::Handle {
                    invalid_zero,
                    invalid_minus_one,
                    ..
                }) => {
                    if *invalid_minus_one {
                        return Ok(Err(
                            "invalid handle value -1 is not representable".to_owned()
                        ));
                    }
                    let Some(plan) = type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                    else {
                        return Ok(Err(format!("unresolved handle {tname}")));
                    };
                    let q = qualify_type(caller_segs, plan, all_modules)?;
                    if *invalid_zero || ret_opt {
                        Ok(Ok(format!("Maybe<{q}>")))
                    } else {
                        Ok(Ok(q))
                    }
                }
                Some(TypeKind::Struct { .. }) => {
                    let Some(plan) = type_plans.get(&(tns, tname.clone())).filter(|p| p.emitted)
                    else {
                        return Ok(Err(format!("skipped struct {tname}")));
                    };
                    if plan.input_only {
                        return Ok(Err(format!("input-only struct {tname} cannot be returned")));
                    }
                    Ok(Ok(qualify_type(caller_segs, plan, all_modules)?))
                }
                Some(TypeKind::Skipped(reason)) => Ok(Err(reason.clone())),
                _ => Ok(Err(format!("unsupported return type {tname}"))),
            }
        }
        _ => Ok(Err("unsupported return type".to_owned())),
    }
}
