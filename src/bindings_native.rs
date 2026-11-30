//! The bindings of a native shared library (`--emit shared`, E13 Phase 2): C# `LibraryImport`,
//! Python `ctypes` and a C++20 wrapper over the C header. Each reads the same exports, records and
//! handles as the JavaScript glue, in the C ABI of `--emit header`.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::{banner, exports, fields, handles, records};
use crate::abi::Buffer;
use crate::check::{CheckedFunction, CheckedModule, Type};
use crate::llvm::fixed_length;
use crate::llvm::host_abi::{handle_c_name, record_name};
use crate::trap::TrapKind;

/// A scalar of the C ABI.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scalar {
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
    Bool,
}

impl Scalar {
    fn of(ty: &Type) -> Option<Self> {
        Some(match ty {
            Type::Integer(8, true) => Self::I8,
            Type::Integer(16, true) => Self::I16,
            Type::Integer(32, true) => Self::I32,
            Type::Integer(64, true) => Self::I64,
            Type::Integer(8, false) => Self::U8,
            Type::Integer(16, false) => Self::U16,
            Type::Integer(32, false) => Self::U32,
            Type::Integer(64, false) => Self::U64,
            Type::Binary(32) => Self::F32,
            Type::Binary(64) => Self::F64,
            Type::Bool => Self::Bool,
            _ => return None,
        })
    }

    /// The Tsuzuri spelling, for messages.
    fn tsuzuri(self) -> &'static str {
        match self {
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::U8 => "i8u",
            Self::U16 => "i16u",
            Self::U32 => "i32u",
            Self::U64 => "i64u",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::Bool => "bool",
        }
    }

    /// The inclusive range of an integer, as Python and C# literals.
    fn range(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::I8 => Some(("-128", "127")),
            Self::I16 => Some(("-32768", "32767")),
            Self::I32 => Some(("-2147483648", "2147483647")),
            Self::I64 => Some(("-9223372036854775808", "9223372036854775807")),
            Self::U8 => Some(("0", "255")),
            Self::U16 => Some(("0", "65535")),
            Self::U32 => Some(("0", "4294967295")),
            Self::U64 => Some(("0", "18446744073709551615")),
            _ => None,
        }
    }

    /// Whether the C ABI passes the value in a wider 32-bit integer (bool and 8/16-bit integers).
    fn normalized(self) -> bool {
        matches!(
            self,
            Self::I8 | Self::I16 | Self::U8 | Self::U16 | Self::Bool
        )
    }

    fn csharp(self) -> &'static str {
        match self {
            Self::I8 => "sbyte",
            Self::I16 => "short",
            Self::I32 => "int",
            Self::I64 => "long",
            Self::U8 => "byte",
            Self::U16 => "ushort",
            Self::U32 => "uint",
            Self::U64 => "ulong",
            Self::F32 => "float",
            Self::F64 => "double",
            Self::Bool => "bool",
        }
    }

    /// The C# type of the C ABI value.
    fn csharp_abi(self) -> &'static str {
        match self {
            Self::I8 | Self::I16 | Self::I32 | Self::Bool => "int",
            Self::U8 | Self::U16 | Self::U32 => "uint",
            other => other.csharp(),
        }
    }

    fn ctypes(self) -> &'static str {
        match self {
            Self::I8 | Self::I16 | Self::I32 | Self::Bool => "_ctypes.c_int32",
            Self::U8 | Self::U16 | Self::U32 => "_ctypes.c_uint32",
            Self::I64 => "_ctypes.c_int64",
            Self::U64 => "_ctypes.c_uint64",
            Self::F32 => "_ctypes.c_float",
            Self::F64 => "_ctypes.c_double",
        }
    }

    fn ctypes_exact(self) -> &'static str {
        match self {
            Self::I8 => "_ctypes.c_int8",
            Self::U8 => "_ctypes.c_uint8",
            Self::I16 => "_ctypes.c_int16",
            Self::U16 => "_ctypes.c_uint16",
            Self::I32 | Self::Bool => "_ctypes.c_int32",
            Self::U32 => "_ctypes.c_uint32",
            Self::I64 => "_ctypes.c_int64",
            Self::U64 => "_ctypes.c_uint64",
            Self::F32 => "_ctypes.c_float",
            Self::F64 => "_ctypes.c_double",
        }
    }

    fn cpp(self) -> &'static str {
        match self {
            Self::I8 => "std::int8_t",
            Self::I16 => "std::int16_t",
            Self::I32 => "std::int32_t",
            Self::I64 => "std::int64_t",
            Self::U8 => "std::uint8_t",
            Self::U16 => "std::uint16_t",
            Self::U32 => "std::uint32_t",
            Self::U64 => "std::uint64_t",
            Self::F32 => "float",
            Self::F64 => "double",
            Self::Bool => "bool",
        }
    }

    fn swift(self) -> &'static str {
        match self {
            Self::I8 => "Int8",
            Self::I16 => "Int16",
            Self::I32 => "Int32",
            Self::I64 => "Int64",
            Self::U8 => "UInt8",
            Self::U16 => "UInt16",
            Self::U32 => "UInt32",
            Self::U64 => "UInt64",
            Self::F32 => "Float",
            Self::F64 => "Double",
            Self::Bool => "Bool",
        }
    }

    /// The Swift type of the C ABI value imported from the C header.
    fn swift_abi(self) -> &'static str {
        match self {
            Self::I8 | Self::I16 | Self::I32 | Self::Bool => "Int32",
            Self::U8 | Self::U16 | Self::U32 => "UInt32",
            other => other.swift(),
        }
    }
}

#[path = "bindings_swift.rs"]
mod swift;
pub use swift::swift;

/// How an ABI type crosses the C boundary of a shared library.
enum Shape {
    Scalar(Scalar),
    Unit,
    /// An `extern type` handle, by value or shared borrow: the pointer itself.
    Handle(String),
    /// `Maybe<H>` or `Maybe<ref H>`: a nullable handle pointer (`None` <-> null).
    NullableHandle(String),
    /// A borrowed input buffer: pointer and length.
    Slice(Buffer),
    /// An owned result buffer, written to the leading `out` descriptor.
    Owned(Buffer),
    /// A scalar record, by value or shared borrow: a pointer to the normalized C struct.
    Record(String),
    /// `Maybe<ref R>`: a nullable pointer to the normalized C struct (`None` <-> null).
    NullableRecord(String),
    /// NC14: borrowed `ref Tensor.View<T>` input descriptor (`const tsuzuri_tensor_view_<t> *`).
    TensorView(crate::abi::TensorElement),
    /// NC14: owned `Tensor<T>` result descriptor (`tsuzuri_tensor_buffer_<t> *out`).
    TensorOwned(crate::abi::TensorElement),
}

fn shape(ty: &Type, module: &CheckedModule) -> Shape {
    if let Some(scalar) = Scalar::of(ty) {
        return Shape::Scalar(scalar);
    }
    let types = module.types();
    if let Some(elem) = crate::abi::tensor_view(ty, &types) {
        return Shape::TensorView(elem);
    }
    if let Some(elem) = crate::abi::tensor_owned(ty, &types) {
        return Shape::TensorOwned(elem);
    }
    if let Some(nullable) = crate::abi::nullable(ty, &types) {
        return match nullable {
            crate::abi::Nullable::Handle(Type::Handle(name, _))
            | crate::abi::Nullable::BorrowedHandle(Type::Handle(name, _)) => {
                Shape::NullableHandle(handle_c_name(name))
            }
            crate::abi::Nullable::BorrowedRecord(record) => {
                Shape::NullableRecord(record_name(record, module))
            }
            _ => unreachable!("export nullable ABI type checked"),
        };
    }
    match ty {
        Type::Unit => Shape::Unit,
        Type::Handle(name, _) => Shape::Handle(handle_c_name(name)),
        Type::Record(..) => Shape::Record(record_name(ty, module)),
        Type::Reference(inner, false) => match Buffer::of_export_parameter(inner) {
            Some(buffer) => Shape::Slice(buffer),
            None => shape(inner, module),
        },
        _ => Shape::Owned(Buffer::of(ty).expect("ABI type checked")),
    }
}

/// The trap kinds by their `repr(u32)` value, as `tsuzuri_trap_info.kind` reports them.
fn trap_kinds() -> Vec<&'static str> {
    TrapKind::ALL
        .iter()
        .map(|kind| kind.description())
        .collect()
}

/// The records in name order, each after the records of its fields, so that a definition never
/// names a later one.
fn ordered_records(module: &CheckedModule) -> Vec<(String, Type)> {
    fn visit(
        name: &str,
        ty: &Type,
        module: &CheckedModule,
        done: &mut BTreeSet<String>,
        order: &mut Vec<(String, Type)>,
    ) {
        if !done.insert(name.to_owned()) {
            return;
        }
        for (_, _, field) in fields(ty, module) {
            if matches!(field, Type::Record(..)) {
                visit(&record_name(&field, module), &field, module, done, order);
            }
        }
        order.push((name.to_owned(), ty.clone()));
    }
    let mut done = BTreeSet::new();
    let mut order = Vec::new();
    for (name, ty) in records(module) {
        visit(&name, &ty, module, &mut done, &mut order);
    }
    order
}

/// `name`, or `name` with `suffix` repeated until it is not in `taken`.
fn unique(name: String, taken: &BTreeSet<String>, suffix: &str) -> String {
    let mut name = name;
    while taken.contains(&name) {
        name.push_str(suffix);
    }
    name
}

/// The stem as an identifier: other characters become `_`, and a leading digit gets one.
fn identifier(stem: &str) -> String {
    let mut text: String = stem
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if text.is_empty() || text.starts_with(|character: char| character.is_ascii_digit()) {
        text.insert(0, '_');
    }
    text
}

const CSHARP_KEYWORDS: &[&str] = &[
    "abstract",
    "as",
    "base",
    "bool",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "checked",
    "class",
    "const",
    "continue",
    "decimal",
    "default",
    "delegate",
    "do",
    "double",
    "else",
    "enum",
    "event",
    "explicit",
    "extern",
    "false",
    "finally",
    "fixed",
    "float",
    "for",
    "foreach",
    "goto",
    "if",
    "implicit",
    "in",
    "int",
    "interface",
    "internal",
    "is",
    "lock",
    "long",
    "namespace",
    "new",
    "null",
    "object",
    "operator",
    "out",
    "override",
    "params",
    "private",
    "protected",
    "public",
    "readonly",
    "ref",
    "return",
    "sbyte",
    "sealed",
    "short",
    "sizeof",
    "stackalloc",
    "static",
    "string",
    "struct",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "uint",
    "ulong",
    "unchecked",
    "unsafe",
    "ushort",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
];

/// A Tsuzuri name as a C# identifier: keywords take the verbatim prefix `@`.
fn csharp_name(name: &str) -> String {
    if CSHARP_KEYWORDS.contains(&name) {
        format!("@{name}")
    } else {
        name.to_owned()
    }
}

fn csharp_owned(buffer: Buffer) -> &'static str {
    match buffer {
        Buffer::I64 => "OwnedBuffer<long>",
        Buffer::F64 => "OwnedBuffer<double>",
        Buffer::UByte => "OwnedBuffer<byte>",
        Buffer::String => "OwnedString",
        Buffer::Utf8String => "OwnedUtf8String",
        _ => unreachable!("an owned result is a portable buffer"),
    }
}

/// The C# element of a borrowed input buffer (`Buffer::of_export_parameter`).
fn csharp_element(buffer: Buffer) -> &'static str {
    match buffer {
        Buffer::I64 => "long",
        Buffer::F64 => "double",
        Buffer::UByte | Buffer::Utf8String => "byte",
        Buffer::String => "char",
        Buffer::I16U => "ushort",
        Buffer::I32 => "int",
        Buffer::I32U => "uint",
        Buffer::I8 => "sbyte",
        Buffer::I16 => "short",
        Buffer::I64U => "ulong",
        Buffer::F32 => "float",
        Buffer::Complex32 | Buffer::Complex64 => {
            unreachable!("a Complex buffer is an extern parameter only")
        }
    }
}

/// NC12: how the Python wrapper converts a borrowed buffer of numbers: the `ctypes` element, the
/// `struct` formats of a buffer object that it takes without a conversion, and the check of an
/// element of a sequence.
fn python_numbers(buffer: Buffer) -> (&'static str, &'static str, String) {
    let integer = |low: &str, high: &str| {
        format!(
            "lambda item, where: _integer(item, {low}, {high}, \"{}\", where)",
            buffer.name()
        )
    };
    match buffer {
        Buffer::I64 => (
            "_ctypes.c_int64",
            "(\"q\", \"l\")",
            integer("-9223372036854775808", "9223372036854775807"),
        ),
        Buffer::F64 => ("_ctypes.c_double", "(\"d\",)", "_float".to_owned()),
        Buffer::UByte => ("_ctypes.c_uint8", "(\"B\",)", integer("0", "255")),
        Buffer::I16U => ("_ctypes.c_uint16", "(\"H\",)", integer("0", "65535")),
        Buffer::I32 => (
            "_ctypes.c_int32",
            "(\"i\", \"l\")",
            integer("-2147483648", "2147483647"),
        ),
        Buffer::I32U => (
            "_ctypes.c_uint32",
            "(\"I\", \"L\")",
            integer("0", "4294967295"),
        ),
        Buffer::I8 => ("_ctypes.c_int8", "(\"b\",)", integer("-128", "127")),
        Buffer::I16 => ("_ctypes.c_int16", "(\"h\",)", integer("-32768", "32767")),
        Buffer::I64U => (
            "_ctypes.c_uint64",
            "(\"Q\", \"L\")",
            integer("0", "18446744073709551615"),
        ),
        Buffer::F32 => ("_ctypes.c_float", "(\"f\",)", "_float".to_owned()),
        Buffer::String | Buffer::Utf8String | Buffer::Complex32 | Buffer::Complex64 => {
            unreachable!("not a buffer of numbers of an export")
        }
    }
}

/// The C# struct that holds a C array field `T name[N]`, with its ABI element type.
fn csharp_fixed(ty: &Type, exact: bool) -> (String, &'static str, usize) {
    let Type::FixedArray(element, _) = ty else {
        unreachable!("fixed-length array field")
    };
    let scalar = Scalar::of(element).expect("scalar elements");
    let element = if exact {
        scalar.csharp()
    } else {
        scalar.csharp_abi()
    };
    let length = fixed_length(ty);
    let title = match element {
        "sbyte" => "SByte",
        "byte" => "Byte",
        "short" => "Int16",
        "ushort" => "UInt16",
        "int" => "Int32",
        "uint" => "UInt32",
        "long" => "Int64",
        "ulong" => "UInt64",
        "float" => "Single",
        _ => "Double",
    };
    (format!("Fixed{length}_{title}"), element, length)
}

const CSHARP_SUPPORT: &str = r#"    [StructLayout(LayoutKind.Sequential)]
    internal struct Descriptor
    {
        public nint Pointer;
        public long Length;
    }

    /// <summary>An owned result of the library. <see cref="SafeHandle.Dispose()"/> or the finalizer
    /// passes its memory to <c>tsuzuri_free</c>.</summary>
    public class OwnedBuffer<T> : SafeHandle where T : unmanaged
    {
        private int length;

        internal OwnedBuffer() : base(IntPtr.Zero, ownsHandle: true)
        {
        }

        internal void Own(Descriptor descriptor)
        {
            SetHandle(descriptor.Pointer);
            length = checked((int)descriptor.Length);
        }

        public override bool IsInvalid => handle == IntPtr.Zero;

        /// <summary>The number of elements.</summary>
        public int Length => length;

        /// <summary>The elements, valid until the buffer is disposed. Keep the buffer alive while
        /// the span is in use (for example with <c>using</c>): the finalizer of an unreachable
        /// buffer frees the memory under the span. <see cref="ToArray"/> copies safely.</summary>
        public ReadOnlySpan<T> Span
        {
            get
            {
                ObjectDisposedException.ThrowIf(IsClosed, this);
                return Elements;
            }
        }

        internal ReadOnlySpan<T> Elements => length == 0 ? default : new ReadOnlySpan<T>((void*)handle, length);

        /// <summary>Reads the elements while neither <see cref="SafeHandle.Dispose()"/> nor the
        /// finalizer can free them.</summary>
        internal TResult Read<TResult>(Func<OwnedBuffer<T>, TResult> read)
        {
            bool added = false;
            try
            {
                DangerousAddRef(ref added);
                return read(this);
            }
            finally
            {
                if (added)
                {
                    DangerousRelease();
                }
            }
        }

        /// <summary>A managed copy of the elements.</summary>
        public T[] ToArray() => Read(static buffer => buffer.Elements.ToArray());

        protected override bool ReleaseHandle()
        {
            Library.tsuzuri_free(handle);
            return true;
        }
    }

    /// <summary>An owned <c>string</c> result: UTF-16 code units, lone surrogates included.</summary>
    public sealed class OwnedString : OwnedBuffer<char>
    {
        internal OwnedString()
        {
        }

        public override string ToString() => Read(static buffer => new string(buffer.Elements));
    }

    /// <summary>An owned <c>utf8string</c> result: valid UTF-8 bytes.</summary>
    public sealed class OwnedUtf8String : OwnedBuffer<byte>
    {
        internal OwnedUtf8String()
        {
        }

        public override string ToString() => Read(static buffer => System.Text.Encoding.UTF8.GetString(buffer.Elements));
    }

"#;

/// The C# bindings of `--emit bindings-cs`: a static class whose methods call the library `name`
/// through `LibraryImport`. With `trap_return` they call `tsuzuri_try_<name>` and throw
/// `TsuzuriTrapException` (`--trap-mode return`).
pub fn csharp(module: &CheckedModule, name: &str, trap_return: bool) -> String {
    let mut class = identifier(name)
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut characters = part.chars();
            characters
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + characters.as_str())
                .unwrap_or_default()
        })
        .collect::<String>();
    if class.is_empty() || class.starts_with(|character: char| character.is_ascii_digit()) {
        class.insert_str(0, "Library");
    }
    // The nested class of the C entry points is `Library`; a member cannot share its type's name.
    if class == "Library" {
        class.push_str("Bindings");
    }
    let records = records(module);
    let handles = handles(module);
    let owned = exports(module)
        .iter()
        .any(|function| Buffer::of(&function.signature.result).is_some());
    let mut fixed = BTreeSet::new();
    let mut taken: BTreeSet<String> = [
        "LibraryName",
        "Library",
        "Descriptor",
        "OwnedBuffer",
        "OwnedString",
        "OwnedUtf8String",
        "TrapInfo",
        "TsuzuriTrapException",
        "Check",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain(records.keys().cloned())
    .chain(handles.iter().cloned())
    .collect();
    let mut output = banner("//");
    output.push_str("// <auto-generated/>\n#nullable enable\nusing System;\nusing System.Runtime.CompilerServices;\nusing System.Runtime.InteropServices;\n\nnamespace Tsuzuri.Bindings;\n\n");
    let _ = write!(
        output,
        "/// <summary>The exports of the Tsuzuri shared library <c>{name}</c>, built from the same sources with\n/// <c>tsuzuri build --emit shared{}</c>.</summary>\npublic static unsafe partial class {class}\n{{\n    /// <summary>The library that <see cref=\"LibraryImportAttribute\"/> loads: the runtime probes\n    /// {name}.dll, lib{name}.so, lib{name}.dylib and {name}.dylib. Register a\n    /// <see cref=\"NativeLibrary.SetDllImportResolver\"/> to load it from another path.</summary>\n    public const string LibraryName = \"{name}\";\n\n",
        if trap_return {
            " --trap-mode return"
        } else {
            ""
        }
    );
    // Records, in the normalized C layout of the header.
    for (record, ty) in &records {
        let fields = fields(ty, module);
        let names: BTreeSet<String> = fields.iter().map(|(field, ..)| field.clone()).collect();
        let c_layout = match &ty {
            Type::Record(id, _) => module.records[*id].c_layout,
            _ => None,
        };
        let is_c = c_layout.is_some();
        let types = module.types();
        let mut backing = names.clone();
        let mut storage = Vec::new();
        let mut accessors = Vec::new();
        for (field, _, field_type) in &fields {
            let public = csharp_name(field);
            if let Some(scalar) = Scalar::of(field_type) {
                if !is_c && scalar.normalized() {
                    let store = unique(format!("{field}__abi"), &backing, "_");
                    backing.insert(store.clone());
                    storage.push(format!("private {} {store};", scalar.csharp_abi()));
                    let (get, set) = match scalar {
                        Scalar::Bool => {
                            (format!("{store} != 0"), format!("{store} = value ? 1 : 0"))
                        }
                        _ => (
                            format!("({}){store}", scalar.csharp()),
                            format!("{store} = value"),
                        ),
                    };
                    accessors.push(format!(
                        "public {} {public} {{ readonly get => {get}; set => {set}; }}",
                        scalar.csharp()
                    ));
                } else {
                    storage.push(format!("public {} {public};", scalar.csharp()));
                }
            } else if matches!(field_type, Type::FixedArray(..)) {
                let (array, element, length) = csharp_fixed(field_type, is_c);
                fixed.insert((array.clone(), element, length));
                storage.push(format!("public {array} {public};"));
            } else if let Type::Handle(hname, _) = crate::abi::c_view(field_type, &types).as_ref() {
                storage.push(format!("public {} {public};", handle_c_name(hname)));
            } else if matches!(field_type, Type::FnPtr(_))
                || is_borrowed_zstring(field_type, &types)
            {
                storage.push(format!("public nint {public};"));
            } else {
                storage.push(format!(
                    "public {} {public};",
                    record_name(field_type, module)
                ));
            }
        }
        if fields.is_empty() {
            storage.push(format!(
                "private byte {};",
                unique("empty__abi".into(), &backing, "_")
            ));
        }
        if let Some(layout) = c_layout {
            let attr = match layout.pack {
                Some(pack) => format!("[StructLayout(LayoutKind.Sequential, Pack = {pack})]"),
                None => "[StructLayout(LayoutKind.Sequential)]".to_owned(),
            };
            let _ = writeln!(
                output,
                "    /// <summary>The <c>@c_layout</c> Tsuzuri record <c>{}</c> in its exact C layout.</summary>\n    {attr}\n    public struct {record}\n    {{",
                xml_text(&ty.display(&module.types()))
            );
        } else {
            let _ = writeln!(
                output,
                "    /// <summary>The Tsuzuri record <c>{}</c> in the C layout of the header: bool and 8/16-bit\n    /// integers are stored as 32-bit values.</summary>\n    [StructLayout(LayoutKind.Sequential)]\n    public struct {record}\n    {{",
                xml_text(&ty.display(&module.types()))
            );
        }
        for line in storage.iter().chain(&accessors) {
            let _ = writeln!(output, "        {line}");
        }
        output.push_str("    }\n\n");
    }
    for (array, element, length) in &fixed {
        let _ = writeln!(
            output,
            "    /// <summary>A C array field of {length} elements, in its 32/64-bit ABI type.</summary>\n    [InlineArray({length})]\n    public struct {array}\n    {{\n        private {element} element0;\n    }}\n"
        );
        taken.insert(array.clone());
    }
    for handle in &handles {
        let _ = writeln!(
            output,
            "    /// <summary>An <c>extern type</c> handle: a pointer that the host owns.</summary>\n    public readonly record struct {handle}(nint Value);\n"
        );
    }
    if owned {
        output.push_str(CSHARP_SUPPORT);
    }
    if trap_return {
        let kinds: Vec<_> = trap_kinds()
            .iter()
            .map(|kind| format!("\"{kind}\""))
            .collect();
        let _ = writeln!(
            output,
            "    [StructLayout(LayoutKind.Sequential)]\n    internal struct TrapInfo\n    {{\n        public uint Site;\n        public uint Kind;\n    }}\n\n    /// <summary>A trap inside the library, which <c>--trap-mode return</c> reports instead of ending the\n    /// process. <see cref=\"Site\"/> is an id of the library's <c>.trap.json</c>.</summary>\n    public sealed class TsuzuriTrapException : Exception\n    {{\n        private static readonly string[] Kinds = [{}];\n\n        internal TsuzuriTrapException(uint site, uint kind)\n            : base($\"trap: {{(kind < Kinds.Length ? Kinds[kind] : \"unknown trap\")}} (site {{site}})\")\n        {{\n            Site = site;\n            Kind = kind;\n        }}\n\n        public uint Site {{ get; }}\n\n        public uint Kind {{ get; }}\n\n        public string KindName => Kind < Kinds.Length ? Kinds[Kind] : \"unknown trap\";\n    }}\n\n    private static void Check(int status, in TrapInfo trap)\n    {{\n        if (status == 1)\n        {{\n            throw new TsuzuriTrapException(trap.Site, trap.Kind);\n        }}\n        if (status != 0)\n        {{\n            throw new InvalidOperationException(\"a Tsuzuri export was called while another call of the same thread was running\");\n        }}\n    }}\n",
            kinds.join(", ")
        );
    }
    let mut imports = String::new();
    for function in exports(module) {
        let method = unique(csharp_name(&function.name), &taken, "_");
        taken.insert(method.clone());
        csharp_export(
            &mut output,
            &mut imports,
            function,
            module,
            &method,
            trap_return,
        );
    }
    if owned {
        imports.push_str(
            "        [LibraryImport(LibraryName)]\n        internal static partial void tsuzuri_free(nint ptr);\n",
        );
    }
    let _ = write!(
        output,
        "    /// <summary>The C entry points of the library.</summary>\n    internal static unsafe partial class Library\n    {{\n{imports}    }}\n}}\n"
    );
    output
}

/// One public method of the C# bindings and its `LibraryImport` declaration.
fn csharp_export(
    output: &mut String,
    imports: &mut String,
    function: &CheckedFunction,
    module: &CheckedModule,
    method: &str,
    trap_return: bool,
) {
    let name = &function.name;
    let result = shape(&function.signature.result, module);
    let mut public = Vec::new();
    let mut native = Vec::new();
    let mut arguments = Vec::new();
    let mut guards = Vec::new();
    let mut locals = Vec::new();
    let mut pins = Vec::new();
    let out = match &result {
        Shape::Owned(_) => Some("Descriptor".to_owned()),
        Shape::Record(record) => Some(record.clone()),
        _ => None,
    };
    for (index, ty) in function.signature.parameters.iter().enumerate() {
        let argument = format!("arg{index}");
        match shape(ty, module) {
            Shape::Scalar(scalar) => {
                public.push(format!("{} {argument}", scalar.csharp()));
                native.push(format!("{} {argument}", scalar.csharp_abi()));
                arguments.push(if scalar == Scalar::Bool {
                    format!("{argument} ? 1 : 0")
                } else {
                    argument
                });
            }
            Shape::Handle(handle) => {
                public.push(format!("{handle} {argument}"));
                native.push(format!("nint {argument}"));
                guards.push(format!(
                    "if ({argument}.Value == 0)\n        {{\n            throw new ArgumentNullException(nameof({argument}), \"argument {index} of '{name}' cannot be a null handle\");\n        }}"
                ));
                arguments.push(format!("{argument}.Value"));
            }
            Shape::NullableHandle(handle) => {
                public.push(format!("{handle}? {argument}"));
                native.push(format!("nint {argument}"));
                guards.push(format!(
                    "if ({argument} is {{ Value: 0 }})\n        {{\n            throw new ArgumentException(\"argument {index} of '{name}' cannot wrap a null handle; pass null for None\", nameof({argument}));\n        }}"
                ));
                arguments.push(format!("{argument}?.Value ?? 0"));
            }
            Shape::Slice(buffer) => {
                let element = csharp_element(buffer);
                public.push(format!("ReadOnlySpan<{element}> {argument}"));
                native.push(format!("{element}* {argument}_ptr"));
                native.push(format!("long {argument}_len"));
                if buffer == Buffer::Utf8String {
                    guards.push(format!(
                        "if (!System.Text.Unicode.Utf8.IsValid({argument}))\n        {{\n            throw new ArgumentException(\"argument {index} of '{name}' must be valid UTF-8\", nameof({argument}));\n        }}"
                    ));
                }
                pins.push(format!("fixed ({element}* pointer{index} = {argument})"));
                arguments.push(format!("pointer{index}"));
                arguments.push(format!("{argument}.Length"));
            }
            Shape::Record(record) => {
                public.push(format!("in {record} {argument}"));
                native.push(format!("{record}* {argument}"));
                pins.push(format!("fixed ({record}* pointer{index} = &{argument})"));
                arguments.push(format!("pointer{index}"));
            }
            Shape::NullableRecord(record) => {
                public.push(format!("in {record}? {argument}"));
                native.push(format!("{record}* {argument}"));
                locals.push(format!(
                    "{record} record{index} = {argument}.GetValueOrDefault();"
                ));
                arguments.push(format!("{argument}.HasValue ? &record{index} : null"));
            }
            Shape::Unit | Shape::Owned(_) | Shape::TensorView(_) | Shape::TensorOwned(_) => {
                unreachable!("export parameters are checked")
            }
        }
    }
    let (public_result, native_result) = match &result {
        Shape::Scalar(scalar) => (scalar.csharp().to_owned(), scalar.csharp_abi().to_owned()),
        Shape::Handle(handle) => (handle.clone(), "nint".to_owned()),
        Shape::NullableHandle(handle) => (format!("{handle}?"), "nint".to_owned()),
        Shape::Unit => ("void".to_owned(), "void".to_owned()),
        Shape::Owned(buffer) => (csharp_owned(*buffer).to_owned(), "void".to_owned()),
        Shape::Record(record) => (record.clone(), "void".to_owned()),
        Shape::Slice(_)
        | Shape::NullableRecord(_)
        | Shape::TensorView(_)
        | Shape::TensorOwned(_) => unreachable!("export results are checked"),
    };
    // The C call: the out slot leads, and `--trap-mode return` puts the trap and result slots first.
    let mut call_arguments = Vec::new();
    let mut native_parameters = Vec::new();
    let symbol = if trap_return {
        native_parameters.push("TrapInfo* trap".to_owned());
        call_arguments.push("&trap".to_owned());
        if !matches!(result, Shape::Unit) && out.is_none() {
            native_parameters.push(format!("{native_result}* result"));
            call_arguments.push("&value".to_owned());
        }
        format!("tsuzuri_try_{name}")
    } else {
        format!("tz_{name}")
    };
    if let Some(slot) = &out {
        native_parameters.push(format!("{slot}* @out"));
        call_arguments.push(if slot == "Descriptor" {
            "&descriptor".to_owned()
        } else {
            "&value".to_owned()
        });
    }
    native_parameters.extend(native);
    call_arguments.extend(arguments);
    let native_return = if trap_return {
        "int"
    } else {
        native_result.as_str()
    };
    let _ = writeln!(
        imports,
        "        [LibraryImport(LibraryName)]\n        internal static partial {native_return} {symbol}({});\n",
        native_parameters.join(", ")
    );
    let _ = writeln!(
        output,
        "    /// <summary><c>tz_{name}</c>: <c>{}</c>.</summary>\n    public static {public_result} {method}({})\n    {{",
        xml_text(&signature_text(function, module)),
        public.join(", ")
    );
    for guard in &guards {
        let _ = writeln!(output, "        {guard}");
    }
    let mut body = locals;
    if trap_return {
        body.push("TrapInfo trap;".to_owned());
    }
    match &result {
        Shape::Owned(buffer) => {
            body.push(format!("var result = new {}();", csharp_owned(*buffer)));
            body.push("Descriptor descriptor;".to_owned());
        }
        Shape::Record(record) => body.push(format!("{record} value;")),
        Shape::Unit => {}
        _ if trap_return => body.push(format!("{native_result} value;")),
        _ => {}
    }
    let call = format!("Library.{symbol}({})", call_arguments.join(", "));
    let invoke = if trap_return {
        format!("Check({call}, trap);")
    } else if out.is_some() || matches!(result, Shape::Unit) {
        format!("{call};")
    } else {
        format!("value = {call};")
    };
    if !trap_return && out.is_none() && !matches!(result, Shape::Unit) {
        body.push(format!("{native_result} value;"));
    }
    let finish = match &result {
        Shape::Owned(_) => "result.Own(descriptor);\nreturn result;".to_owned(),
        Shape::Record(_) => "return value;".to_owned(),
        Shape::Unit => String::new(),
        Shape::Scalar(Scalar::Bool) => "return value != 0;".to_owned(),
        Shape::Scalar(scalar) if scalar.normalized() => {
            format!("return ({})value;", scalar.csharp())
        }
        Shape::Scalar(_) => "return value;".to_owned(),
        Shape::Handle(handle) => format!(
            "if (value == 0)\n        {{\n            throw new InvalidOperationException(\"result of '{name}' is a null handle\");\n        }}\n        return new {handle}(value);"
        ),
        Shape::NullableHandle(handle) => {
            format!("return value == 0 ? null : new {handle}(value);")
        }
        Shape::Slice(_)
        | Shape::NullableRecord(_)
        | Shape::TensorView(_)
        | Shape::TensorOwned(_) => unreachable!("export results are checked"),
    };
    for line in &body {
        let _ = writeln!(output, "        {line}");
    }
    if pins.is_empty() {
        let _ = writeln!(output, "        {invoke}");
    } else {
        for pin in &pins {
            let _ = writeln!(output, "        {pin}");
        }
        let _ = writeln!(output, "        {{\n            {invoke}\n        }}");
    }
    for line in finish.lines() {
        let _ = writeln!(output, "        {line}");
    }
    output.push_str("    }\n\n");
}

/// The Tsuzuri signature of an export, for documentation comments.
fn signature_text(function: &CheckedFunction, module: &CheckedModule) -> String {
    let types = module.types();
    function
        .signature
        .parameters
        .iter()
        .chain([&function.signature.result])
        .map(|ty| ty.display(&types))
        .collect::<Vec<_>>()
        .join(" -> ")
}

fn xml_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

const PYTHON_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

/// A Tsuzuri name as a Python attribute: keywords and names that end with `_` get one more `_`
/// (so no two names meet), and a leading `__` gets `tz` before it (no name mangling).
fn python_name(name: &str) -> String {
    let mut text = if name.starts_with("__") {
        format!("tz{name}")
    } else {
        name.to_owned()
    };
    if PYTHON_KEYWORDS.contains(&text.as_str()) || text.ends_with('_') {
        text.push('_');
    }
    text
}

/// The converters and ctypes declarations that every Python module shares.
const PYTHON_SUPPORT: &str = r#"
_POINTER_MAX = (1 << (_ctypes.sizeof(_ctypes.c_void_p) * 8)) - 1


class _Buffer(_ctypes.Structure):
    _fields_ = [("ptr", _ctypes.c_void_p), ("len", _ctypes.c_int64)]


class _Trap(_ctypes.Structure):
    _fields_ = [("site", _ctypes.c_uint32), ("kind", _ctypes.c_uint32)]


def _integer(value, low, high, kind, where):
    if isinstance(value, bool):
        raise TypeError(f"{where} must be an int")
    try:
        value = _operator.index(value)
    except TypeError:
        raise TypeError(f"{where} must be an int") from None
    if not low <= value <= high:
        raise OverflowError(f"{where} is out of range for {kind}")
    return value


def _float(value, where):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise TypeError(f"{where} must be a float")
    return float(value)


def _bool(value, where):
    if not isinstance(value, bool):
        raise TypeError(f"{where} must be a bool")
    return 1 if value else 0


def _numbers(value, ctype, formats, check, where):
    """A C array of `ctype` with the elements of a buffer or a sequence: (array or None, length)."""
    try:
        view = memoryview(value)
    except TypeError:
        view = None
    if view is not None:
        if view.ndim != 1 or view.itemsize != _ctypes.sizeof(ctype) or view.format.lstrip("@=<") not in formats:
            raise TypeError(f"{where} must be a buffer of {formats[0]!r} items or a sequence")
        length = len(view)
        if length == 0:
            return None, 0
        if not view.c_contiguous:
            view = memoryview(view.tobytes())
        if not view.readonly:
            array = (ctype * length).from_buffer(view)
            if _ctypes.addressof(array) % _ctypes.alignment(ctype) == 0:
                return array, length
        return (ctype * length).from_buffer_copy(view), length
    if isinstance(value, (str, bytes)):
        raise TypeError(f"{where} must be a buffer or a sequence of numbers")
    try:
        items = list(value)
    except TypeError:
        raise TypeError(f"{where} must be a buffer or a sequence of numbers") from None
    if not items:
        return None, 0
    return (ctype * len(items))(*(check(item, f"{where} element {index}") for index, item in enumerate(items))), len(items)


def _utf16(value, where):
    if not isinstance(value, str):
        raise TypeError(f"{where} must be a str")
    data = value.encode("utf-16-le", "surrogatepass")
    if not data:
        return None, 0
    return (_ctypes.c_uint16 * (len(data) // 2)).from_buffer_copy(data), len(data) // 2


def _utf8(value, where):
    if isinstance(value, str):
        try:
            data = value.encode("utf-8")
        except UnicodeEncodeError:
            raise ValueError(f"{where} must be a well-formed str") from None
    else:
        try:
            data = bytes(memoryview(value).cast("B"))
        except TypeError:
            raise TypeError(f"{where} must be a str or bytes") from None
        try:
            data.decode("utf-8")
        except UnicodeDecodeError:
            raise ValueError(f"{where} must be valid UTF-8") from None
    if not data:
        return None, 0
    return (_ctypes.c_uint8 * len(data)).from_buffer_copy(data), len(data)


def _fixed(value, length, ctype, check, where):
    """The C array of a fixed-length array field from a sequence of exactly `length` elements."""
    if isinstance(value, (str, bytes)):
        raise TypeError(f"{where} must be a sequence of {length} elements")
    try:
        items = list(value)
    except TypeError:
        raise TypeError(f"{where} must be a sequence of {length} elements") from None
    if len(items) != length:
        raise TypeError(f"{where} must be a sequence of {length} elements")
    return (ctype * length)(*(check(item, f"{where}[{index}]") for index, item in enumerate(items)))


def _take(library, descriptor, kind):
    """Copies an owned result out of the library and frees it at once."""
    pointer, length = descriptor.ptr, descriptor.len
    try:
        width = {"q": 8, "d": 8, "B": 1, "string": 2, "utf8string": 1}[kind]
        data = _ctypes.string_at(pointer, length * width) if length else b""
    finally:
        library.tsuzuri_free(pointer)
    if kind == "string":
        return data.decode("utf-16-le", "surrogatepass")
    if kind == "utf8string":
        return data.decode("utf-8")
    if kind == "B":
        return data
    values = _array.array(kind)
    values.frombytes(data)
    return values


def _find(path):
    if path is not None:
        return _os.fspath(path)
    directory = _os.path.dirname(_os.path.abspath(__file__))
    if _sys.platform == "darwin":
        patterns = ("lib{}.dylib", "{}.dylib")
    elif _sys.platform == "win32":
        patterns = ("{}.dll",)
    else:
        patterns = ("lib{}.so", "{}.so")
    for pattern in patterns:
        candidate = _os.path.join(directory, pattern.format(LIBRARY_NAME))
        if _os.path.exists(candidate):
            return candidate
    raise OSError(f"cannot find the shared library {LIBRARY_NAME!r} next to {__file__}; build it with 'tsuzuri build --emit shared' or pass its path to load()")
"#;

/// The ctypes type of an ABI value at the C boundary.
fn python_ctype(shape: &Shape) -> String {
    match shape {
        Shape::Scalar(scalar) => scalar.ctypes().to_owned(),
        Shape::Handle(_) | Shape::NullableHandle(_) => "_ctypes.c_void_p".to_owned(),
        Shape::Record(record) | Shape::NullableRecord(record) => {
            format!("_ctypes.POINTER(_{record})")
        }
        Shape::Unit => "None".to_owned(),
        Shape::Slice(_) | Shape::Owned(_) | Shape::TensorView(_) | Shape::TensorOwned(_) => {
            unreachable!("buffers and tensors use out/descriptor pointers")
        }
    }
}

const PYTHON_TENSOR_SUPPORT: &str = r#"

class _TensorView(_ctypes.Structure):
    _fields_ = [
        ("data", _ctypes.c_void_p),
        ("data_len", _ctypes.c_int64),
        ("offset", _ctypes.c_int64),
        ("rank", _ctypes.c_int64),
        ("shape", _ctypes.POINTER(_ctypes.c_int64)),
        ("strides", _ctypes.POINTER(_ctypes.c_int64)),
    ]


class _TensorBuffer(_ctypes.Structure):
    _fields_ = [
        ("data", _ctypes.c_void_p),
        ("data_len", _ctypes.c_int64),
        ("rank", _ctypes.c_int64),
        ("shape", _ctypes.POINTER(_ctypes.c_int64)),
    ]


class _PyBuffer(_ctypes.Structure):
    _fields_ = [
        ("buf", _ctypes.c_void_p),
        ("obj", _ctypes.c_void_p),
        ("len", _ctypes.c_ssize_t),
        ("itemsize", _ctypes.c_ssize_t),
        ("readonly", _ctypes.c_int),
        ("ndim", _ctypes.c_int),
        ("format", _ctypes.c_char_p),
        ("shape", _ctypes.POINTER(_ctypes.c_ssize_t)),
        ("strides", _ctypes.POINTER(_ctypes.c_ssize_t)),
        ("suboffsets", _ctypes.c_void_p),
        ("internal", _ctypes.c_void_p),
    ]


class _DLDevice(_ctypes.Structure):
    _fields_ = [("device_type", _ctypes.c_int32), ("device_id", _ctypes.c_int32)]


class _DLDataType(_ctypes.Structure):
    _fields_ = [("code", _ctypes.c_uint8), ("bits", _ctypes.c_uint8), ("lanes", _ctypes.c_uint16)]


class _DLTensor(_ctypes.Structure):
    _fields_ = [
        ("data", _ctypes.c_void_p),
        ("device", _DLDevice),
        ("ndim", _ctypes.c_int32),
        ("dtype", _DLDataType),
        ("shape", _ctypes.POINTER(_ctypes.c_int64)),
        ("strides", _ctypes.POINTER(_ctypes.c_int64)),
        ("byte_offset", _ctypes.c_uint64),
    ]


_DL_DELETER_FN = _ctypes.CFUNCTYPE(None, _ctypes.c_void_p)
_CAPSULE_DESTRUCTOR = _ctypes.CFUNCTYPE(None, _ctypes.c_void_p)


class _DLManagedTensor(_ctypes.Structure):
    _fields_ = [
        ("dl_tensor", _DLTensor),
        ("manager_ctx", _ctypes.c_void_p),
        ("deleter", _DL_DELETER_FN),
    ]


class _DLPackVersion(_ctypes.Structure):
    _fields_ = [("major", _ctypes.c_uint32), ("minor", _ctypes.c_uint32)]


class _DLManagedTensorVersioned(_ctypes.Structure):
    _fields_ = [
        ("version", _DLPackVersion),
        ("manager_ctx", _ctypes.c_void_p),
        ("deleter", _DL_DELETER_FN),
        ("flags", _ctypes.c_uint64),
        ("dl_tensor", _DLTensor),
    ]


_DLPACK_NAME = _ctypes.create_string_buffer(b"dltensor")
_USED_DLPACK_NAME = _ctypes.create_string_buffer(b"used_dltensor")
_USED_DLPACK_VER_NAME = _ctypes.create_string_buffer(b"used_dltensor_versioned")

_PYAPI = _ctypes.pythonapi
_PYAPI.PyObject_GetBuffer.argtypes = (_ctypes.py_object, _ctypes.POINTER(_PyBuffer), _ctypes.c_int)
_PYAPI.PyObject_GetBuffer.restype = _ctypes.c_int
_PYAPI.PyBuffer_Release.argtypes = (_ctypes.POINTER(_PyBuffer),)
_PYAPI.PyBuffer_Release.restype = None
_PYAPI.PyErr_Clear.argtypes = ()
_PYAPI.PyErr_Clear.restype = None
_PYAPI.PyCapsule_New.argtypes = (_ctypes.c_void_p, _ctypes.c_void_p, _CAPSULE_DESTRUCTOR)
_PYAPI.PyCapsule_New.restype = _ctypes.py_object
_PYAPI.PyCapsule_IsValid.argtypes = (_ctypes.c_void_p, _ctypes.c_char_p)
_PYAPI.PyCapsule_IsValid.restype = _ctypes.c_int
_PYAPI.PyCapsule_GetPointer.argtypes = (_ctypes.c_void_p, _ctypes.c_char_p)
_PYAPI.PyCapsule_GetPointer.restype = _ctypes.c_void_p
_PYAPI.PyCapsule_SetName.argtypes = (_ctypes.py_object, _ctypes.c_void_p)
_PYAPI.PyCapsule_SetName.restype = _ctypes.c_int

_DLPACK_LIVE = {}


@_DL_DELETER_FN
def _dlpack_deleter(ptr):
    _DLPACK_LIVE.pop(ptr, None)


@_CAPSULE_DESTRUCTOR
def _dlpack_capsule_destructor(cap_ptr):
    if _PYAPI.PyCapsule_IsValid(cap_ptr, b"dltensor"):
        ptr = _PYAPI.PyCapsule_GetPointer(cap_ptr, b"dltensor")
        _DLPACK_LIVE.pop(ptr, None)


_INT_FMTS_4 = tuple(c for c in ("i", "l") if _ctypes.sizeof(getattr(_ctypes, f"c_{'int' if c == 'i' else 'long'}")) == 4)
_UINT_FMTS_4 = tuple(c.upper() for c in _INT_FMTS_4)
_INT_FMTS_8 = tuple(c for c in ("q", "l") if _ctypes.sizeof(getattr(_ctypes, f"c_{'longlong' if c == 'q' else 'long'}")) == 8)
_UINT_FMTS_8 = tuple(c.upper() for c in _INT_FMTS_8)

# kind -> (itemsize, align, typestr, accepted_typestrs, accepted_buf_formats, dl_code, dl_bits, mv_cast_fmt)
_TENSOR_SPECS = {
    "i8": (1, 1, "|i1", ("|i1", "<i1", "=i1", "i1"), ("b",), 0, 8, "b"),
    "ubyte": (1, 1, "|u1", ("|u1", "<u1", "=u1", "u1"), ("B",), 1, 8, "B"),
    "bool": (1, 1, "|b1", ("|b1", "<b1", "=b1", "b1"), ("?",), 6, 8, "?"),
    "i16": (2, 2, "<i2", ("<i2", "=i2"), ("h",), 0, 16, "h"),
    "i16u": (2, 2, "<u2", ("<u2", "=u2"), ("H",), 1, 16, "H"),
    "i32": (4, 4, "<i4", ("<i4", "=i4"), _INT_FMTS_4, 0, 32, "i"),
    "i32u": (4, 4, "<u4", ("<u4", "=u4"), _UINT_FMTS_4, 1, 32, "I"),
    "i64": (8, 8, "<i8", ("<i8", "=i8"), _INT_FMTS_8, 0, 64, "q"),
    "i64u": (8, 8, "<u8", ("<u8", "=u8"), _UINT_FMTS_8, 1, 64, "Q"),
    "f32": (4, 4, "<f4", ("<f4", "=f4"), ("f",), 2, 32, "f"),
    "f64": (8, 8, "<f8", ("<f8", "=f8"), ("d",), 2, 64, "d"),
    "complex_f32": (8, 4, "<c8", ("<c8", "=c8"), ("Zf",), 5, 64, "B"),
    "complex_f64": (16, 8, "<c16", ("<c16", "=c16"), ("Zd",), 5, 128, "B"),
}


def _dense_elem_strides(shape):
    rank = len(shape)
    strides = [1] * rank
    running = 1
    for d in range(rank - 1, -1, -1):
        strides[d] = running
        running *= shape[d]
    return strides


def _normalize_tensor_view(data_ptr, shape, elem_strides, itemsize, align, keepalive, cleanup, where):
    rank = len(shape)
    if rank > 64:
        if cleanup is not None:
            cleanup()
        raise ValueError(f"{where} has rank {rank}, exceeding maximum rank 64")
    for ext in shape:
        if ext < 0:
            if cleanup is not None:
                cleanup()
            raise ValueError(f"{where} has negative axis extent {ext}")
    empty = any(ext == 0 for ext in shape)
    if empty:
        base_ptr = 0
        offset = 0
        data_len = 0
    else:
        if data_ptr == 0:
            if cleanup is not None:
                cleanup()
            raise ValueError(f"{where} has a null data pointer for a non-empty tensor")
        if data_ptr % align != 0:
            if cleanup is not None:
                cleanup()
            raise ValueError(f"{where} data pointer {data_ptr:#x} is not {align}-byte aligned")
        min_rel = 0
        max_rel = 0
        for ext, st in zip(shape, elem_strides):
            delta = (ext - 1) * st
            if delta < 0:
                min_rel += delta
            else:
                max_rel += delta
        base_ptr = data_ptr + min_rel * itemsize
        if base_ptr <= 0:
            if cleanup is not None:
                cleanup()
            raise ValueError(f"{where} negative strides step before address 0")
        offset = -min_rel
        data_len = max_rel - min_rel + 1
    c_shape = (_ctypes.c_int64 * rank)(*shape) if rank > 0 else None
    c_strides = (_ctypes.c_int64 * rank)(*elem_strides) if rank > 0 else None
    view = _TensorView(base_ptr, data_len, offset, rank, c_shape, c_strides)
    return view, (keepalive, c_shape, c_strides), cleanup


def _call_dlpack(dlpack_fn):
    try:
        return dlpack_fn(max_version=(1, 0))
    except TypeError:
        return dlpack_fn()


def _tensor_view(value, kind, where):
    itemsize, align, _, accepted_typestrs, accepted_fmts, dl_code, dl_bits, _ = _TENSOR_SPECS[kind]
    iface = getattr(value, "__array_interface__", None)
    if isinstance(iface, dict):
        if iface.get("mask") is not None:
            raise TypeError(f"{where} does not accept masked arrays")
        typestr = iface.get("typestr")
        if typestr not in accepted_typestrs:
            raise TypeError(f"{where} expected dtype {accepted_typestrs[0]!r}, got {typestr!r}")
        shape = tuple(int(x) for x in iface["shape"])
        raw_data = iface.get("data")
        if not isinstance(raw_data, tuple) or len(raw_data) < 2 or not isinstance(raw_data[0], int):
            raise TypeError(f"{where} __array_interface__['data'] must be a (pointer, readonly) tuple")
        data_ptr = raw_data[0]
        raw_strides = iface.get("strides")
        if raw_strides is None:
            elem_strides = _dense_elem_strides(shape)
        else:
            if len(raw_strides) != len(shape):
                raise ValueError(f"{where} strides length {len(raw_strides)} does not match rank {len(shape)}")
            elem_strides = []
            for bstride in raw_strides:
                if bstride % itemsize != 0:
                    raise ValueError(f"{where} byte stride {bstride} is not a multiple of element size {itemsize}")
                elem_strides.append(bstride // itemsize)
        return _normalize_tensor_view(data_ptr, shape, elem_strides, itemsize, align, value, None, where)

    dlpack_fn = getattr(value, "__dlpack__", None)
    is_raw_capsule = not callable(dlpack_fn) and (
        _PYAPI.PyCapsule_IsValid(id(value), b"dltensor")
        or _PYAPI.PyCapsule_IsValid(id(value), b"dltensor_versioned")
    )
    if callable(dlpack_fn) or is_raw_capsule:
        if callable(dlpack_fn):
            dev_fn = getattr(value, "__dlpack_device__", None)
            if callable(dev_fn):
                dev = dev_fn()
                if not isinstance(dev, tuple) or len(dev) < 1 or dev[0] != 1:
                    raise ValueError(f"{where} DLPack tensor must reside on CPU (kDLCPU=1), got {dev!r}")
            cap = _call_dlpack(dlpack_fn)
        else:
            cap = value
        cap_ptr = id(cap)
        if _PYAPI.PyCapsule_IsValid(cap_ptr, b"dltensor"):
            raw_mt = _PYAPI.PyCapsule_GetPointer(cap_ptr, b"dltensor")
            mt = _DLManagedTensor.from_address(raw_mt)
            dlt = mt.dl_tensor
            deleter = mt.deleter
            used_name = _USED_DLPACK_NAME
        elif _PYAPI.PyCapsule_IsValid(cap_ptr, b"dltensor_versioned"):
            raw_mt = _PYAPI.PyCapsule_GetPointer(cap_ptr, b"dltensor_versioned")
            mt = _DLManagedTensorVersioned.from_address(raw_mt)
            dlt = mt.dl_tensor
            deleter = mt.deleter
            used_name = _USED_DLPACK_VER_NAME
        else:
            raise TypeError(f"{where} __dlpack__() did not return a valid 'dltensor' capsule")

        def _cleanup_dl():
            if bool(deleter):
                deleter(raw_mt)

        _PYAPI.PyCapsule_SetName(cap, _ctypes.addressof(used_name))
        if dlt.device.device_type != 1:
            _cleanup_dl()
            raise ValueError(f"{where} DLPack tensor must reside on CPU (kDLCPU=1), got device_type={dlt.device.device_type}")
        if dlt.dtype.lanes != 1 or dlt.dtype.code != dl_code or dlt.dtype.bits != dl_bits:
            _cleanup_dl()
            raise TypeError(
                f"{where} expected DLPack dtype (code={dl_code}, bits={dl_bits}, lanes=1), "
                f"got (code={dlt.dtype.code}, bits={dlt.dtype.bits}, lanes={dlt.dtype.lanes})"
            )
        if dlt.byte_offset % itemsize != 0:
            _cleanup_dl()
            raise ValueError(f"{where} DLPack byte_offset {dlt.byte_offset} is not a multiple of {itemsize}")
        ndim = int(dlt.ndim)
        shape = tuple(int(dlt.shape[d]) for d in range(ndim)) if ndim > 0 else ()
        if bool(dlt.strides):
            elem_strides = [int(dlt.strides[d]) for d in range(ndim)]
        else:
            elem_strides = _dense_elem_strides(shape)
        base_addr = (dlt.data or 0) + int(dlt.byte_offset)
        return _normalize_tensor_view(base_addr, shape, elem_strides, itemsize, align, (value, cap), _cleanup_dl, where)

    pb = _PyBuffer()
    if _PYAPI.PyObject_GetBuffer(value, _ctypes.byref(pb), 0x001C) != 0:
        _PYAPI.PyErr_Clear()
        raise TypeError(f"{where} must expose __array_interface__, __dlpack__, or the Python buffer protocol")

    def _cleanup_buf():
        _PYAPI.PyBuffer_Release(_ctypes.byref(pb))

    if pb.suboffsets:
        _cleanup_buf()
        raise ValueError(f"{where} does not accept indirect (suboffset) buffers")
    raw_fmt = (pb.format or b"B").decode("ascii", "replace")
    stripped_fmt = raw_fmt.lstrip("@=<|!")
    if raw_fmt.startswith((">", "!")) or pb.itemsize != itemsize or stripped_fmt not in accepted_fmts:
        _cleanup_buf()
        raise TypeError(f"{where} expected little-endian buffer of {accepted_fmts[0]!r} ({itemsize} bytes), got format {raw_fmt!r} ({pb.itemsize} bytes)")
    ndim = int(pb.ndim)
    shape = tuple(int(pb.shape[d]) for d in range(ndim)) if ndim > 0 else ()
    if bool(pb.strides):
        elem_strides = []
        for d in range(ndim):
            bstride = int(pb.strides[d])
            if bstride % itemsize != 0:
                _cleanup_buf()
                raise ValueError(f"{where} byte stride {bstride} is not a multiple of element size {itemsize}")
            elem_strides.append(bstride // itemsize)
    else:
        elem_strides = _dense_elem_strides(shape)
    return _normalize_tensor_view(pb.buf or 0, shape, elem_strides, itemsize, align, (value, pb), _cleanup_buf, where)


_DLPACK_DTYPE_SPECS = {
    (spec[5], spec[6]): (spec[0], spec[2]) for spec in _TENSOR_SPECS.values()
}


class DLPackTensor:
    """Zero-copy CPU view imported from a DLPack producer or capsule (`from_dlpack`)."""

    def __init__(self, producer):
        self._closed = True
        dlpack_fn = getattr(producer, "__dlpack__", None)
        if callable(dlpack_fn):
            dev_fn = getattr(producer, "__dlpack_device__", None)
            if callable(dev_fn):
                dev = dev_fn()
                if not isinstance(dev, tuple) or len(dev) < 1 or dev[0] != 1:
                    raise ValueError(f"from_dlpack requires CPU tensor (kDLCPU=1), got {dev!r}")
            cap = _call_dlpack(dlpack_fn)
        else:
            cap = producer
        cap_ptr = id(cap)
        if _PYAPI.PyCapsule_IsValid(cap_ptr, b"dltensor"):
            raw_mt = _PYAPI.PyCapsule_GetPointer(cap_ptr, b"dltensor")
            mt = _DLManagedTensor.from_address(raw_mt)
            dlt = mt.dl_tensor
            deleter = mt.deleter
            used_name = _USED_DLPACK_NAME
        elif _PYAPI.PyCapsule_IsValid(cap_ptr, b"dltensor_versioned"):
            raw_mt = _PYAPI.PyCapsule_GetPointer(cap_ptr, b"dltensor_versioned")
            mt = _DLManagedTensorVersioned.from_address(raw_mt)
            dlt = mt.dl_tensor
            deleter = mt.deleter
            used_name = _USED_DLPACK_VER_NAME
        else:
            raise TypeError("from_dlpack expected an object with __dlpack__ or a valid 'dltensor' capsule")
        _PYAPI.PyCapsule_SetName(cap, _ctypes.addressof(used_name))
        self._raw_mt = raw_mt
        self._deleter = deleter
        self._keepalive = (producer, cap)
        self._closed = False
        if dlt.device.device_type != 1:
            self.close()
            raise ValueError(f"from_dlpack requires CPU tensor (kDLCPU=1), got device_type={dlt.device.device_type}")
        key = (int(dlt.dtype.code), int(dlt.dtype.bits))
        if int(dlt.dtype.lanes) != 1 or key not in _DLPACK_DTYPE_SPECS:
            self.close()
            raise TypeError(
                f"from_dlpack unsupported DLPack dtype (code={dlt.dtype.code}, bits={dlt.dtype.bits}, lanes={dlt.dtype.lanes})"
            )
        itemsize, typestr = _DLPACK_DTYPE_SPECS[key]
        if int(dlt.byte_offset) % itemsize != 0:
            self.close()
            raise ValueError(f"from_dlpack byte_offset {dlt.byte_offset} is not a multiple of {itemsize}")
        ndim = int(dlt.ndim)
        self.itemsize = itemsize
        self._typestr = typestr
        self.shape = tuple(int(dlt.shape[d]) for d in range(ndim)) if ndim > 0 else ()
        elem_strides = (
            [int(dlt.strides[d]) for d in range(ndim)]
            if bool(dlt.strides)
            else _dense_elem_strides(self.shape)
        )
        self.strides = tuple(st * itemsize for st in elem_strides)
        self.data_ptr = int((dlt.data or 0) + int(dlt.byte_offset))

    def close(self):
        if not self._closed:
            self._closed = True
            if bool(self._deleter):
                self._deleter(self._raw_mt)

    def __del__(self):
        self.close()

    @property
    def __array_interface__(self):
        if self._closed:
            raise ValueError("DLPackTensor has been closed")
        return {
            "version": 3,
            "shape": self.shape,
            "strides": self.strides,
            "typestr": self._typestr,
            "data": (self.data_ptr, True),
        }


def from_dlpack(producer):
    """Imports a CPU DLPack producer or `'dltensor'` capsule without copying."""
    return DLPackTensor(producer)


class TensorBuffer:
    """Zero-copy owner of a `Tensor<T>` returned by Tsuzuri (`__array_interface__` and DLPack)."""

    def __init__(self, free_fn, out, kind):
        itemsize, _, typestr, _, _, dl_code, dl_bits, mv_fmt = _TENSOR_SPECS[kind]
        self._free = free_fn
        self._buf = out
        self._freed = False
        self._kind = kind
        self.itemsize = itemsize
        self._typestr = typestr
        self._dl_code = dl_code
        self._dl_bits = dl_bits
        self._mv_fmt = mv_fmt
        rank = int(out.rank)
        self.shape = tuple(int(out.shape[d]) for d in range(rank)) if rank > 0 else ()
        elem_strides = _dense_elem_strides(self.shape)
        self.strides = tuple(st * itemsize for st in elem_strides)
        self._elem_strides = tuple(elem_strides)

    @property
    def data_ptr(self):
        return int(self._buf.data or 0)

    def close(self):
        if not self._freed:
            self._freed = True
            self._free(_ctypes.byref(self._buf))

    def __del__(self):
        self.close()

    @property
    def __array_interface__(self):
        if self._freed:
            raise ValueError("TensorBuffer has been closed")
        return {
            "version": 3,
            "shape": self.shape,
            "strides": self.strides,
            "typestr": self._typestr,
            "data": (self._buf.data or 0, False),
        }

    def __dlpack_device__(self):
        return (1, 0)

    def __dlpack__(self, *, stream=None, max_version=None, dl_device=None, copy=None):
        if self._freed:
            raise BufferError("TensorBuffer has been closed")
        if dl_device is not None and dl_device != (1, 0):
            raise BufferError(f"Tsuzuri Tensor resides on CPU (1, 0), cannot export to {dl_device!r}")
        if copy is True:
            try:
                import numpy as _np
            except ImportError:
                raise BufferError("copy=True requires NumPy") from None
            return _np.array(self, copy=True).__dlpack__(
                stream=stream, max_version=max_version, dl_device=dl_device, copy=False
            )
        rank = len(self.shape)
        c_shape = (_ctypes.c_int64 * rank)(*self.shape) if rank > 0 else None
        c_strides = (_ctypes.c_int64 * rank)(*self._elem_strides) if rank > 0 else None
        mt = _DLManagedTensor()
        mt.dl_tensor.data = self._buf.data or 0
        mt.dl_tensor.device = _DLDevice(1, 0)
        mt.dl_tensor.ndim = rank
        mt.dl_tensor.dtype = _DLDataType(self._dl_code, self._dl_bits, 1)
        mt.dl_tensor.shape = c_shape
        mt.dl_tensor.strides = c_strides
        mt.dl_tensor.byte_offset = 0
        mt.manager_ctx = None
        mt.deleter = _dlpack_deleter
        addr = _ctypes.addressof(mt)
        _DLPACK_LIVE[addr] = (mt, c_shape, c_strides, self)
        return _PYAPI.PyCapsule_New(addr, _ctypes.addressof(_DLPACK_NAME), _dlpack_capsule_destructor)

    def memoryview(self):
        """Returns a standard Python `memoryview` over the owned tensor without NumPy."""
        if self._freed:
            raise ValueError("TensorBuffer has been closed")
        nbytes = int(self._buf.data_len) * self.itemsize
        raw = (_ctypes.c_uint8 * nbytes).from_address(self._buf.data) if nbytes > 0 else (_ctypes.c_uint8 * 0)()
        raw._owner = self
        mv = memoryview(raw).cast("B")
        if self._kind in ("complex_f32", "complex_f64"):
            comp = "f" if self._kind == "complex_f32" else "d"
            return mv.cast(comp, shape=self.shape + (2,)) if nbytes > 0 else mv.cast(comp)
        if nbytes == 0:
            return mv.cast(self._mv_fmt)
        return mv.cast(self._mv_fmt, shape=self.shape) if self.shape else mv.cast(self._mv_fmt, shape=())


def _wrap_tensor(free_fn, out, kind):
    owner = TensorBuffer(free_fn, out, kind)
    try:
        import numpy as _np
    except ImportError:
        return owner
    if _np is None:
        return owner
    return _np.asarray(owner)
"#;

fn is_borrowed_zstring(ty: &Type, types: &crate::check::TypeContext<'_>) -> bool {
    matches!(
        crate::abi::c_view(ty, types).as_ref(),
        Type::Reference(inner, false) if crate::abi::any_zstring(inner, types)
    )
}

/// The Python expression that checks `value` and makes the C value of `ty`.
fn python_lower(ty: &Type, module: &CheckedModule, value: &str, at: &str, exact: bool) -> String {
    if let Some(scalar) = Scalar::of(ty) {
        return match (scalar, scalar.range()) {
            (Scalar::Bool, _) => format!("_bool({value}, {at})"),
            (_, Some((low, high))) => {
                format!(
                    "_integer({value}, {low}, {high}, \"{}\", {at})",
                    scalar.tsuzuri()
                )
            }
            _ => format!("_float({value}, {at})"),
        };
    }
    let types = module.types();
    if let Type::Handle(hname, _) = ty {
        let h = handle_c_name(hname);
        return format!(
            "_integer({value}.value if isinstance({value}, {h}) else {value}, 1, _POINTER_MAX, \"{h}\", {at})"
        );
    }
    if let Some(crate::abi::Nullable::Handle(Type::Handle(hname, _))) =
        crate::abi::nullable(ty, &types)
    {
        let h = handle_c_name(hname);
        return format!(
            "(None if {value} is None else _integer({value}.value if isinstance({value}, {h}) else {value}, 1, _POINTER_MAX, \"{h}\", {at}))"
        );
    }
    if matches!(ty, Type::FnPtr(_)) {
        return format!("_integer({value}, 1, _POINTER_MAX, \"FnPtr\", {at})");
    }
    if matches!(
        crate::abi::nullable(ty, &types),
        Some(
            crate::abi::Nullable::BorrowedZString(_) | crate::abi::Nullable::BorrowedZUtf8String(_)
        )
    ) {
        return format!(
            "(None if {value} is None else _integer({value}, 1, _POINTER_MAX, \"ZString\", {at}))"
        );
    }
    if is_borrowed_zstring(ty, &types) {
        return format!("_integer({value}, 1, _POINTER_MAX, \"ZString\", {at})");
    }
    match ty {
        Type::Record(..) => format!("_to_{}({value}, {at})", record_name(ty, module)),
        Type::FixedArray(element, _) => {
            let scalar = Scalar::of(element).expect("scalar elements");
            format!(
                "_fixed({value}, {}, {}, lambda item, where: {}, {at})",
                fixed_length(ty),
                if exact {
                    scalar.ctypes_exact()
                } else {
                    scalar.ctypes()
                },
                python_lower(element, module, "item", "where", exact)
            )
        }
        _ => unreachable!("record fields are scalars, arrays, handles and records"),
    }
}

/// The Python expression that reads the C value `raw` of a record field.
fn python_lift(ty: &Type, module: &CheckedModule, raw: &str) -> String {
    let types = module.types();
    if let Type::Handle(hname, _) = ty {
        return format!("{}({raw})", handle_c_name(hname));
    }
    if let Some(crate::abi::Nullable::Handle(Type::Handle(hname, _))) =
        crate::abi::nullable(ty, &types)
    {
        return format!("(None if not {raw} else {}({raw}))", handle_c_name(hname));
    }
    if matches!(ty, Type::FnPtr(_)) || is_borrowed_zstring(ty, &types) {
        return raw.to_owned();
    }
    match ty {
        Type::Bool => format!("{raw} != 0"),
        Type::Record(..) => format!("_from_{}({raw})", record_name(ty, module)),
        Type::FixedArray(element, _) => {
            format!("tuple({})", python_lift_items(element, raw))
        }
        _ => raw.to_owned(),
    }
}

fn python_lift_items(element: &Type, raw: &str) -> String {
    if *element == Type::Bool {
        format!("item != 0 for item in {raw}")
    } else {
        raw.to_owned()
    }
}

/// The Python bindings of `--emit bindings-py`: a `ctypes` module whose `Library` methods check
/// their arguments, call the library `name`, and copy owned results before `tsuzuri_free`. With
/// `trap_return` they call `tsuzuri_try_<name>` and raise `TsuzuriTrap`.
pub fn python(module: &CheckedModule, name: &str, trap_return: bool) -> String {
    let records = ordered_records(module);
    let handles = handles(module);
    let mut output = banner("#");
    let _ = writeln!(
        output,
        "\"\"\"ctypes bindings for the exports of the Tsuzuri shared library {name:?}.\n\nBuild the library from the same sources with `tsuzuri build --emit shared{}`, then call\n`load()` (or `load(path)`) and the methods of the returned `Library`.\n\"\"\"\n\nimport array as _array\nimport ctypes as _ctypes\nimport dataclasses as _dataclasses\nimport operator as _operator\nimport os as _os\nimport sys as _sys\n",
        if trap_return {
            " --trap-mode return"
        } else {
            ""
        }
    );
    let uses_tensor = exports(module).iter().any(|function| {
        let types = module.types();
        crate::abi::uses_tensor_abi(
            &function.signature.parameters,
            &function.signature.result,
            &types,
        )
    });
    let mut public = vec![
        "Library".to_owned(),
        "load".to_owned(),
        "LIBRARY_NAME".to_owned(),
    ];
    if uses_tensor {
        public.push("TensorBuffer".to_owned());
    }
    if trap_return {
        public.push("TsuzuriTrap".to_owned());
    }
    public.extend(records.iter().map(|(record, _)| record.clone()));
    public.extend(handles.iter().cloned());
    let _ = writeln!(
        output,
        "__all__ = [{}]\n\nLIBRARY_NAME = {name:?}",
        public
            .iter()
            .map(|item| format!("{item:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    output.push_str(PYTHON_SUPPORT);
    if uses_tensor {
        output.push_str(PYTHON_TENSOR_SUPPORT);
    }
    if trap_return {
        let kinds: Vec<_> = trap_kinds()
            .iter()
            .map(|kind| format!("{kind:?}"))
            .collect();
        let _ = writeln!(
            output,
            "\n\nTRAP_KINDS = ({},)\n\n\nclass TsuzuriTrap(Exception):\n    \"\"\"A trap inside the library, which --trap-mode return reports instead of ending the process.\n\n    `site` is an id of the library's .trap.json; `kind` indexes TRAP_KINDS.\n    \"\"\"\n\n    def __init__(self, site, kind):\n        self.site = site\n        self.kind = kind\n        self.kind_name = TRAP_KINDS[kind] if kind < len(TRAP_KINDS) else \"unknown trap\"\n        super().__init__(f\"trap: {{self.kind_name}} (site {{site}})\")\n\n\ndef _check(status, trap):\n    if status == 1:\n        raise TsuzuriTrap(trap.site, trap.kind)\n    if status != 0:\n        raise RuntimeError(\"a Tsuzuri export was called while another call of the same thread was running\")",
            kinds.join(", ")
        );
    }
    for handle in &handles {
        let _ = writeln!(
            output,
            "\n\n@_dataclasses.dataclass(frozen=True)\nclass {handle}:\n    \"\"\"An extern type handle: a pointer that the host owns.\"\"\"\n\n    value: int\n\n    def __post_init__(self):\n        if type(self.value) is not int or not 1 <= self.value <= _POINTER_MAX:\n            raise ValueError(\"{handle} requires a non-null integer pointer\")"
        );
    }
    for (record, ty) in &records {
        let fields = fields(ty, module);
        let _ = writeln!(
            output,
            "\n\n@_dataclasses.dataclass\nclass {record}:\n    \"\"\"A Tsuzuri record; fixed-length array fields are tuples.\"\"\"\n"
        );
        let c_layout = match &ty {
            Type::Record(id, _) => module.records[*id].c_layout,
            _ => None,
        };
        let is_c = c_layout.is_some();
        let types = module.types();
        if fields.is_empty() {
            output.push_str("    pass\n");
        }
        for (field, _, field_type) in &fields {
            let annotation = match field_type {
                Type::Record(..) => record_name(field_type, module),
                Type::FixedArray(..) => "tuple".to_owned(),
                Type::Bool => "bool".to_owned(),
                Type::Binary(_) => "float".to_owned(),
                Type::FnPtr(_) => "int".to_owned(),
                _ if matches!(
                    crate::abi::nullable(field_type, &types),
                    Some(crate::abi::Nullable::Handle(_))
                ) =>
                {
                    "int | None".to_owned()
                }
                _ if matches!(
                    crate::abi::nullable(field_type, &types),
                    Some(
                        crate::abi::Nullable::BorrowedZString(_)
                            | crate::abi::Nullable::BorrowedZUtf8String(_)
                    )
                ) =>
                {
                    "int | None".to_owned()
                }
                _ if is_borrowed_zstring(field_type, &types) => "int".to_owned(),
                _ => "int".to_owned(),
            };
            let _ = writeln!(output, "    {}: {annotation}", python_name(field));
        }
        let structure: Vec<_> = fields
            .iter()
            .enumerate()
            .map(|(index, (_, _, field_type))| {
                let ctype = if matches!(
                    crate::abi::c_view(field_type, &types).as_ref(),
                    Type::Handle(..)
                ) || matches!(field_type, Type::FnPtr(_))
                    || is_borrowed_zstring(field_type, &types)
                {
                    "_ctypes.c_void_p".to_owned()
                } else {
                    match field_type {
                        Type::Record(..) => format!("_{}", record_name(field_type, module)),
                        Type::FixedArray(element, _) => {
                            let scalar = Scalar::of(element).expect("scalar elements");
                            format!(
                                "{} * {}",
                                if is_c {
                                    scalar.ctypes_exact()
                                } else {
                                    scalar.ctypes()
                                },
                                fixed_length(field_type)
                            )
                        }
                        _ => {
                            let scalar = Scalar::of(field_type).expect("scalar field");
                            if is_c {
                                scalar.ctypes_exact().to_owned()
                            } else {
                                scalar.ctypes().to_owned()
                            }
                        }
                    }
                };
                format!("(\"f{index}\", {ctype})")
            })
            .collect();
        let structure = if fields.is_empty() {
            "(\"empty\", _ctypes.c_uint8)".to_owned()
        } else {
            structure.join(", ")
        };
        let pack_line = match c_layout.and_then(|c| c.pack) {
            Some(pack) => format!("    _pack_ = {pack}\n"),
            None => String::new(),
        };
        let _ = write!(
            output,
            "\n\nclass _{record}(_ctypes.Structure):\n{pack_line}    _fields_ = [{structure}]\n\n\ndef _to_{record}(value, where):\n    try:\n        return _{record}(\n"
        );
        for (field, _, field_type) in &fields {
            let attribute = python_name(field);
            let at = format!("f\"{{where}} field '{field}'\"");
            let _ = writeln!(
                output,
                "            {},",
                python_lower(field_type, module, &format!("value.{attribute}"), &at, is_c)
            );
        }
        let lifted: Vec<_> = fields
            .iter()
            .enumerate()
            .map(|(index, (_, _, field_type))| {
                python_lift(field_type, module, &format!("raw.f{index}"))
            })
            .collect();
        let _ = writeln!(
            output,
            "        )\n    except AttributeError as error:\n        raise TypeError(f\"{{where}} must be a {record}: {{error}}\") from None\n\n\ndef _from_{record}(raw):\n    return {record}({})",
            lifted.join(", ")
        );
    }
    let mut setup = String::new();
    let mut methods = String::new();
    let mut taken = BTreeSet::from(["_tz_library".to_owned()]);
    for function in exports(module) {
        let method = unique(python_name(&function.name), &taken, "_");
        taken.insert(method.clone());
        python_export(
            &mut setup,
            &mut methods,
            function,
            module,
            &method,
            trap_return,
        );
    }
    if exports(module)
        .iter()
        .any(|function| Buffer::of(&function.signature.result).is_some())
    {
        setup.push_str("        library.tsuzuri_free.argtypes = (_ctypes.c_void_p,)\n        library.tsuzuri_free.restype = None\n");
    }
    let tensor_free_kinds: BTreeSet<_> = exports(module)
        .iter()
        .filter_map(|function| match shape(&function.signature.result, module) {
            Shape::TensorOwned(elem) => Some(elem),
            _ => None,
        })
        .collect();
    for elem in tensor_free_kinds {
        let fname = format!("tsuzuri_free_tensor_{}", elem.name());
        let _ = writeln!(
            setup,
            "        library.{fname}.argtypes = (_ctypes.POINTER(_TensorBuffer),)\n        library.{fname}.restype = None"
        );
    }
    let _ = write!(
        output,
        "\n\nclass Library:\n    \"\"\"One loaded copy of the shared library; its methods are the library's exports.\"\"\"\n\n    def __init__(self, path=None):\n        library = _ctypes.CDLL(_find(path))\n{setup}        self._tz_library = library\n{methods}\n\ndef load(path=None):\n    \"\"\"Loads the shared library: `path`, or lib{name} next to this module.\"\"\"\n    return Library(path)\n"
    );
    output
}

/// One method of the Python `Library` and the ctypes signature it sets up.
fn python_export(
    setup: &mut String,
    methods: &mut String,
    function: &CheckedFunction,
    module: &CheckedModule,
    method: &str,
    trap_return: bool,
) {
    let name = &function.name;
    let result = shape(&function.signature.result, module);
    let symbol = if trap_return {
        format!("tsuzuri_try_{name}")
    } else {
        format!("tz_{name}")
    };
    let mut argtypes = Vec::new();
    let mut parameters = Vec::new();
    let mut prepare = Vec::new();
    let mut cleanups = Vec::new();
    let mut arguments = Vec::new();
    if trap_return {
        argtypes.push("_ctypes.POINTER(_Trap)".to_owned());
        arguments.push("_ctypes.byref(trap)".to_owned());
        prepare.push("trap = _Trap()".to_owned());
        if !matches!(
            result,
            Shape::Unit | Shape::Owned(_) | Shape::Record(_) | Shape::TensorOwned(_)
        ) {
            argtypes.push(format!("_ctypes.POINTER({})", python_ctype(&result)));
            arguments.push("_ctypes.byref(result)".to_owned());
            prepare.push(format!("result = {}()", python_ctype(&result)));
        }
    }
    match &result {
        Shape::Owned(_) => {
            argtypes.push("_ctypes.POINTER(_Buffer)".to_owned());
            arguments.push("_ctypes.byref(out)".to_owned());
            prepare.push("out = _Buffer()".to_owned());
        }
        Shape::TensorOwned(_) => {
            argtypes.push("_ctypes.POINTER(_TensorBuffer)".to_owned());
            arguments.push("_ctypes.byref(out)".to_owned());
            prepare.push("out = _TensorBuffer()".to_owned());
        }
        Shape::Record(record) => {
            argtypes.push(format!("_ctypes.POINTER(_{record})"));
            arguments.push("_ctypes.byref(out)".to_owned());
            prepare.push(format!("out = _{record}()"));
        }
        _ => {}
    }
    for (index, ty) in function.signature.parameters.iter().enumerate() {
        let argument = format!("arg{index}");
        parameters.push(argument.clone());
        let at = format!("\"argument {index} of '{name}'\"");
        match shape(ty, module) {
            Shape::Scalar(scalar) => {
                argtypes.push(scalar.ctypes().to_owned());
                arguments.push(python_lower(ty, module, &argument, &at, false));
            }
            Shape::Handle(handle) => {
                argtypes.push("_ctypes.c_void_p".to_owned());
                prepare.push(format!(
                    "if not isinstance({argument}, {handle}):\n            raise TypeError(f\"argument {index} of '{name}' must be a {handle}\")\n        if type({argument}.value) is not int or not 1 <= {argument}.value <= _POINTER_MAX:\n            raise ValueError(f\"argument {index} of '{name}' cannot be a null handle\")"
                ));
                arguments.push(format!("{argument}.value"));
            }
            Shape::NullableHandle(handle) => {
                argtypes.push("_ctypes.c_void_p".to_owned());
                prepare.push(format!(
                    "if {argument} is not None:\n            if not isinstance({argument}, {handle}):\n                raise TypeError(f\"argument {index} of '{name}' must be a {handle} or None\")\n            if type({argument}.value) is not int or not 1 <= {argument}.value <= _POINTER_MAX:\n                raise ValueError(f\"argument {index} of '{name}' cannot be a null handle\")"
                ));
                arguments.push(format!(
                    "(None if {argument} is None else {argument}.value)"
                ));
            }
            Shape::Slice(buffer) => {
                let (ctype, convert) = match buffer {
                    Buffer::String => ("_ctypes.c_uint16", format!("_utf16({argument}, {at})")),
                    Buffer::Utf8String => ("_ctypes.c_uint8", format!("_utf8({argument}, {at})")),
                    _ => {
                        let (ctype, formats, check) = python_numbers(buffer);
                        (
                            ctype,
                            format!("_numbers({argument}, {ctype}, {formats}, {check}, {at})"),
                        )
                    }
                };
                argtypes.push(format!("_ctypes.POINTER({ctype})"));
                argtypes.push("_ctypes.c_int64".to_owned());
                prepare.push(format!("data{index}, length{index} = {convert}"));
                arguments.push(format!("data{index}"));
                arguments.push(format!("length{index}"));
            }
            Shape::Record(record) => {
                argtypes.push(format!("_ctypes.POINTER(_{record})"));
                prepare.push(format!("record{index} = _to_{record}({argument}, {at})"));
                arguments.push(format!("_ctypes.byref(record{index})"));
            }
            Shape::NullableRecord(record) => {
                argtypes.push(format!("_ctypes.POINTER(_{record})"));
                prepare.push(format!(
                    "record{index} = None if {argument} is None else _to_{record}({argument}, {at})"
                ));
                arguments.push(format!(
                    "(None if record{index} is None else _ctypes.byref(record{index}))"
                ));
            }
            Shape::TensorView(elem) => {
                argtypes.push("_ctypes.POINTER(_TensorView)".to_owned());
                prepare.push(format!(
                    "tview{index}, _keep{index}, _clean{index} = _tensor_view({argument}, {:?}, {at})",
                    elem.name()
                ));
                cleanups.push(format!("_clean{index}"));
                arguments.push(format!("_ctypes.byref(tview{index})"));
            }
            Shape::Unit | Shape::Owned(_) | Shape::TensorOwned(_) => {
                unreachable!("export parameters are checked")
            }
        }
    }
    let restype = if trap_return {
        "_ctypes.c_int32".to_owned()
    } else {
        match &result {
            Shape::Scalar(_) | Shape::Handle(_) | Shape::NullableHandle(_) => python_ctype(&result),
            _ => "None".to_owned(),
        }
    };
    let _ = writeln!(
        setup,
        "        library.{symbol}.argtypes = ({}{})\n        library.{symbol}.restype = {restype}",
        argtypes.join(", "),
        if argtypes.len() == 1 { "," } else { "" }
    );
    let call = format!("library.{symbol}({})", arguments.join(", "));
    let raw = if trap_return { "result.value" } else { "raw" };
    let finish = match &result {
        Shape::Unit => "return None".to_owned(),
        Shape::Owned(buffer) => {
            let kind = match buffer {
                Buffer::I64 => "q",
                Buffer::F64 => "d",
                Buffer::UByte => "B",
                Buffer::String => "string",
                Buffer::Utf8String => "utf8string",
                _ => unreachable!("an owned result is a portable buffer"),
            };
            format!("return _take(library, out, \"{kind}\")")
        }
        Shape::TensorOwned(elem) => {
            let ename = elem.name();
            format!("return _wrap_tensor(library.tsuzuri_free_tensor_{ename}, out, {ename:?})")
        }
        Shape::Record(record) => format!("return _from_{record}(out)"),
        Shape::Scalar(Scalar::Bool) => format!("return {raw} != 0"),
        Shape::Scalar(_) => format!("return {raw}"),
        Shape::Handle(handle) => format!(
            "if {raw} is None or {raw} == 0:\n            raise RuntimeError(\"result of '{name}' is a null handle\")\n        return {handle}({raw})"
        ),
        Shape::NullableHandle(handle) => {
            format!("return None if {raw} is None or {raw} == 0 else {handle}({raw})")
        }
        Shape::Slice(_) | Shape::NullableRecord(_) | Shape::TensorView(_) => {
            unreachable!("export results are checked")
        }
    };
    let invoke = if trap_return {
        format!("_check({call}, trap)")
    } else if matches!(
        result,
        Shape::Scalar(_) | Shape::Handle(_) | Shape::NullableHandle(_)
    ) {
        format!("raw = {call}")
    } else {
        call
    };
    let _ = writeln!(
        methods,
        "\n    def {method}({}):\n        \"\"\"tz_{name}: {}\"\"\"\n        library = self._tz_library",
        ["self".to_owned()]
            .into_iter()
            .chain(parameters)
            .collect::<Vec<_>>()
            .join(", "),
        signature_text(function, module)
    );
    if cleanups.is_empty() {
        for line in prepare {
            let _ = writeln!(methods, "        {line}");
        }
        let _ = writeln!(methods, "        {invoke}\n        {finish}");
    } else {
        for cname in &cleanups {
            let _ = writeln!(methods, "        {cname} = None");
        }
        let _ = writeln!(methods, "        try:");
        for line in prepare {
            let _ = writeln!(methods, "            {line}");
        }
        let _ = writeln!(methods, "            {invoke}");
        let _ = writeln!(methods, "        finally:");
        for cname in cleanups.iter().rev() {
            let _ = writeln!(
                methods,
                "            if {cname} is not None:\n                {cname}()"
            );
        }
        let _ = writeln!(methods, "        {finish}");
    }
}

const CPP_KEYWORDS: &[&str] = &[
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
];

/// A name as a C++ identifier: keywords and the names of the wrapper's own types get a trailing `_`.
fn cpp_name(name: &str, taken: &BTreeSet<String>) -> String {
    let name = if CPP_KEYWORDS.contains(&name) {
        format!("{name}_")
    } else {
        name.to_owned()
    };
    unique(name, taken, "_")
}

const CPP_SUPPORT: &str = r#"/// An owned result: tsuzuri_free releases its memory when the buffer is destroyed.
template <class T>
class buffer {
public:
    buffer() noexcept = default;
    buffer(T *data, std::int64_t size) noexcept : data_(data), size_(static_cast<std::size_t>(size)) {}
    // A moved-from buffer is empty: no memory and size 0.
    buffer(buffer &&other) noexcept : data_(std::move(other.data_)), size_(std::exchange(other.size_, 0)) {}
    buffer &operator=(buffer &&other) noexcept {
        data_ = std::move(other.data_);
        size_ = std::exchange(other.size_, 0);
        return *this;
    }
    buffer(const buffer &) = delete;
    buffer &operator=(const buffer &) = delete;
    [[nodiscard]] T *data() const noexcept { return data_.get(); }
    [[nodiscard]] std::size_t size() const noexcept { return size_; }
    [[nodiscard]] bool empty() const noexcept { return size_ == 0; }
    [[nodiscard]] T *begin() const noexcept { return data_.get(); }
    // An empty buffer (default-constructed or moved-from) holds no memory, so its range is built
    // without pointer arithmetic on the null pointer.
    [[nodiscard]] T *end() const noexcept { return size_ == 0 ? data_.get() : data_.get() + size_; }
    [[nodiscard]] std::span<T> span() const noexcept { return size_ == 0 ? std::span<T>{} : std::span<T>{data_.get(), size_}; }
    T &operator[](std::size_t index) const noexcept { return data_.get()[index]; }

private:
    struct release {
    void operator()(T *pointer) const noexcept { detail::free_owned(pointer); }
    };
    std::unique_ptr<T, release> data_;
    std::size_t size_ = 0;
};

/// An owned string result: UTF-16 code units, lone surrogates included.
class string_buffer : public buffer<char16_t> {
public:
    using buffer::buffer;
    [[nodiscard]] std::u16string_view view() const noexcept { return empty() ? std::u16string_view{} : std::u16string_view{data(), size()}; }
};

/// An owned utf8string result: valid UTF-8 bytes.
class utf8string_buffer : public buffer<char> {
public:
    using buffer::buffer;
    [[nodiscard]] std::string_view view() const noexcept { return empty() ? std::string_view{} : std::string_view{data(), size()}; }
};

"#;

const CPP_UTF8: &str = r#"/// Whether `text` is valid UTF-8; the library traps on anything else.
[[nodiscard]] inline bool valid_utf8(std::string_view text) noexcept {
    const auto *bytes = reinterpret_cast<const unsigned char *>(text.data());
    std::size_t index = 0;
    while (index < text.size()) {
        const unsigned char lead = bytes[index];
        std::size_t count = 0;
        std::uint32_t scalar = 0;
        if (lead < 0x80) {
            ++index;
            continue;
        }
        if (lead >= 0xC2 && lead <= 0xDF) {
            count = 1;
            scalar = lead & 0x1F;
        } else if (lead >= 0xE0 && lead <= 0xEF) {
            count = 2;
            scalar = lead & 0x0F;
        } else if (lead >= 0xF0 && lead <= 0xF4) {
            count = 3;
            scalar = lead & 0x07;
        } else {
            return false;
        }
        if (text.size() - index <= count) return false;
        for (std::size_t next = 1; next <= count; ++next) {
            const unsigned char byte = bytes[index + next];
            if ((byte & 0xC0) != 0x80) return false;
            scalar = (scalar << 6) | (byte & 0x3F);
        }
        const std::uint32_t minimum = count == 1 ? 0x80 : count == 2 ? 0x800 : 0x10000;
        if (scalar < minimum || scalar > 0x10FFFF || (scalar >= 0xD800 && scalar <= 0xDFFF)) return false;
        index += count + 1;
    }
    return true;
}

"#;

/// The C++ bindings of `--emit bindings-cpp`: a header-only C++20 wrapper over `<name>.h`, the C
/// header of the same sources, with `std::span` and string-view inputs and RAII owned results.
/// With `trap_return` the functions call `tsuzuri_try_<name>` and throw `trap_error`.
pub fn cpp(module: &CheckedModule, name: &str, trap_return: bool) -> String {
    let mut namespace = identifier(name);
    if CPP_KEYWORDS.contains(&namespace.as_str()) {
        namespace.push('_');
    }
    let utf8 = exports(module).iter().any(|function| {
        function
            .signature
            .parameters
            .iter()
            .any(|ty| matches!(shape(ty, module), Shape::Slice(Buffer::Utf8String)))
    });
    let owned = exports(module)
        .iter()
        .any(|function| Buffer::of(&function.signature.result).is_some());
    let optional = exports(module).iter().any(|function| {
        function
            .signature
            .parameters
            .iter()
            .chain([&function.signature.result])
            .any(|ty| {
                matches!(
                    shape(ty, module),
                    Shape::NullableHandle(_) | Shape::NullableRecord(_)
                )
            })
    });
    let mut taken: BTreeSet<String> = [
        "buffer",
        "string_buffer",
        "utf8string_buffer",
        "trap_error",
        "detail",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let exported_functions: Vec<(&CheckedFunction, String)> = exports(module)
        .into_iter()
        .map(|function| {
            let function_name = cpp_name(&function.name, &taken);
            taken.insert(function_name.clone());
            (function, function_name)
        })
        .collect();
    let mut shielded = BTreeSet::new();
    let mut add_shield = |ident: &str| {
        if !ident.is_empty()
            && !CPP_KEYWORDS.contains(&ident)
            && !matches!(ident, "GetModuleHandleW" | "GetProcAddress")
        {
            shielded.insert(ident.to_owned());
        }
    };
    for builtin_macro in ["near", "far", "cdecl", "pascal"] {
        add_shield(builtin_macro);
    }
    add_shield(&namespace);
    for (function, function_name) in &exported_functions {
        add_shield(function_name);
        add_shield(&format!("tz_{}", function.name));
        if trap_return {
            add_shield(&format!("tsuzuri_try_{}", function.name));
        }
    }
    for (rname, record_ty) in records(module) {
        add_shield(&rname);
        for (fname, _, _) in fields(&record_ty, module) {
            add_shield(&crate::abi::field_name(&fname));
        }
    }
    for handle in handles(module) {
        add_shield(&handle_c_name(&handle));
    }
    let push_macros: String = shielded
        .iter()
        .map(|ident| format!("#pragma push_macro(\"{ident}\")\n"))
        .collect();
    let undef_macros: String = shielded
        .iter()
        .map(|ident| format!("#undef {ident}\n"))
        .collect();
    let pop_macros: String = shielded
        .iter()
        .rev()
        .map(|ident| format!("#pragma pop_macro(\"{ident}\")\n"))
        .collect();
    let mut output = banner("//");
    let win32_loader = if owned {
        "#ifdef _WIN32\n\
         #pragma push_macro(\"NOMINMAX\")\n\
         #ifndef NOMINMAX\n\
         #define NOMINMAX\n\
         #endif\n\
         #include <windows.h>\n\
         #pragma pop_macro(\"NOMINMAX\")\n\
         #endif\n"
    } else {
        ""
    };
    let _ = write!(
        output,
        "// A header-only C++20 wrapper over \"{name}.h\": generate it from the same sources with\n\
         // tsuzuri build --emit header{} and link the library of tsuzuri build --emit shared (or --emit object).\n\
         #pragma once\n\
         #include <cstddef>\n\
         #include <cstdint>\n\
         #include <memory>\n\
         {}#include <span>\n\
         #include <stdexcept>\n\
         #include <string>\n\
         #include <string_view>\n\
         #include <utility>\n\n\
         #ifdef _WIN32\n\
         {push_macros}#endif\n\
         {win32_loader}#ifdef _WIN32\n\
         {undef_macros}#endif\n\
         #include \"{name}.h\"\n\n\
         namespace tsuzuri::{namespace} {{\n\n",
        if trap_return {
            " --trap-mode return"
        } else {
            ""
        },
        if optional {
            "#include <optional>\n"
        } else {
            ""
        }
    );
    if owned {
        let escaped_dll = format!("{name}.dll")
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let _ = write!(
            output,
            "namespace detail {{\n\n\
             #ifdef _WIN32\n\
             inline void free_owned(void *pointer) noexcept {{\n\
                 using free_fn = void (*)(void *);\n\
                 static const free_fn release = []() noexcept -> free_fn {{\n\
                     if (auto *module = ::GetModuleHandleW(L\"{escaped_dll}\")) {{\n\
                         if (auto proc = ::GetProcAddress(module, \"tsuzuri_free\")) {{\n\
                             return reinterpret_cast<free_fn>(reinterpret_cast<std::uintptr_t>(proc));\n\
                         }}\n\
                     }}\n\
                     return &::tsuzuri_free;\n\
                 }}();\n\
                 release(pointer);\n\
             }}\n\
             #else\n\
             inline void free_owned(void *pointer) noexcept {{ ::tsuzuri_free(pointer); }}\n\
             #endif\n\n\
             }} // namespace detail\n\n"
        );
        output.push_str(CPP_SUPPORT);
    }
    if trap_return {
        let kinds: Vec<_> = trap_kinds()
            .iter()
            .map(|kind| format!("\"{kind}\""))
            .collect();
        let _ = write!(
            output,
            "/// A trap inside the library, which --trap-mode return reports instead of ending the process.\n/// site() is an id of the library's .trap.json.\nclass trap_error : public std::runtime_error {{\npublic:\n    trap_error(std::uint32_t site, std::uint32_t kind)\n        : std::runtime_error(std::string(\"trap: \") + name(kind) + \" (site \" + std::to_string(site) + \")\"), site_(site), kind_(kind) {{}}\n    [[nodiscard]] std::uint32_t site() const noexcept {{ return site_; }}\n    [[nodiscard]] std::uint32_t kind() const noexcept {{ return kind_; }}\n    [[nodiscard]] const char *kind_name() const noexcept {{ return name(kind_); }}\n\nprivate:\n    static const char *name(std::uint32_t kind) noexcept {{\n        static constexpr const char *kinds[] = {{{}}};\n        return kind < sizeof kinds / sizeof kinds[0] ? kinds[kind] : \"unknown trap\";\n    }}\n    std::uint32_t site_;\n    std::uint32_t kind_;\n}};\n\n",
            kinds.join(", ")
        );
    }
    if trap_return || utf8 {
        output.push_str("namespace detail {\n\n");
        if utf8 {
            output.push_str(CPP_UTF8);
        }
        if trap_return {
            output.push_str("inline void check(std::int32_t status, const tsuzuri_trap_info &trap) {\n    if (status == 1) throw trap_error(trap.site, trap.kind);\n    if (status != 0) throw std::logic_error(\"a Tsuzuri export was called while another call of the same thread was running\");\n}\n\n");
        }
        output.push_str("} // namespace detail\n\n");
    }
    for (function, function_name) in &exported_functions {
        cpp_export(&mut output, function, module, function_name, trap_return);
    }
    let _ = writeln!(
        output,
        "}} // namespace tsuzuri::{namespace}\n\
         #ifdef _WIN32\n\
         {pop_macros}#endif"
    );
    output
}

/// One inline function of the C++ wrapper.
fn cpp_export(
    output: &mut String,
    function: &CheckedFunction,
    module: &CheckedModule,
    function_name: &str,
    trap_return: bool,
) {
    let name = &function.name;
    let result = shape(&function.signature.result, module);
    let mut parameters = Vec::new();
    let mut guards = Vec::new();
    let mut arguments = Vec::new();
    for (index, ty) in function.signature.parameters.iter().enumerate() {
        let argument = format!("arg{index}");
        match shape(ty, module) {
            Shape::Scalar(scalar) => {
                parameters.push(format!("{} {argument}", scalar.cpp()));
                arguments.push(match scalar {
                    Scalar::Bool => format!("{argument} ? 1 : 0"),
                    _ => argument,
                });
            }
            Shape::Handle(handle) => {
                guards.push(format!(
                    "if ({argument} == nullptr) throw std::invalid_argument(\"argument {index} of '{name}' cannot be a null handle\");"
                ));
                parameters.push(format!("{handle} {argument}"));
                arguments.push(argument);
            }
            Shape::NullableHandle(handle) => {
                guards.push(format!(
                    "if ({argument}.has_value() && *{argument} == nullptr) throw std::invalid_argument(\"argument {index} of '{name}' cannot wrap a null handle; pass std::nullopt for None\");"
                ));
                parameters.push(format!("std::optional<{handle}> {argument}"));
                arguments.push(format!("{argument}.value_or(nullptr)"));
            }
            Shape::Slice(buffer) => {
                let (parameter, pointer) = match buffer {
                    Buffer::I64 => (
                        "std::span<const std::int64_t>",
                        format!("{argument}.data()"),
                    ),
                    Buffer::F64 => ("std::span<const double>", format!("{argument}.data()")),
                    Buffer::UByte => (
                        "std::span<const std::uint8_t>",
                        format!("{argument}.data()"),
                    ),
                    Buffer::I16U => (
                        "std::span<const std::uint16_t>",
                        format!("{argument}.data()"),
                    ),
                    Buffer::I32 => (
                        "std::span<const std::int32_t>",
                        format!("{argument}.data()"),
                    ),
                    Buffer::I32U => (
                        "std::span<const std::uint32_t>",
                        format!("{argument}.data()"),
                    ),
                    Buffer::I8 => ("std::span<const std::int8_t>", format!("{argument}.data()")),
                    Buffer::I16 => (
                        "std::span<const std::int16_t>",
                        format!("{argument}.data()"),
                    ),
                    Buffer::I64U => (
                        "std::span<const std::uint64_t>",
                        format!("{argument}.data()"),
                    ),
                    Buffer::F32 => ("std::span<const float>", format!("{argument}.data()")),
                    Buffer::String => (
                        "std::u16string_view",
                        format!("reinterpret_cast<const std::uint16_t *>({argument}.data())"),
                    ),
                    Buffer::Utf8String => (
                        "std::string_view",
                        format!("reinterpret_cast<const std::uint8_t *>({argument}.data())"),
                    ),
                    Buffer::Complex32 | Buffer::Complex64 => {
                        unreachable!("a Complex buffer is an extern parameter only")
                    }
                };
                if buffer == Buffer::Utf8String {
                    guards.push(format!(
                        "if (!detail::valid_utf8({argument})) throw std::invalid_argument(\"argument {index} of '{name}' must be valid UTF-8\");"
                    ));
                }
                parameters.push(format!("{parameter} {argument}"));
                arguments.push(pointer);
                arguments.push(format!("static_cast<std::int64_t>({argument}.size())"));
            }
            Shape::Record(record) => {
                parameters.push(format!("const {record} &{argument}"));
                arguments.push(format!("&{argument}"));
            }
            Shape::NullableRecord(record) => {
                parameters.push(format!("const std::optional<{record}> &{argument}"));
                arguments.push(format!("{argument}.has_value() ? &*{argument} : nullptr"));
            }
            Shape::Unit | Shape::Owned(_) | Shape::TensorView(_) | Shape::TensorOwned(_) => {
                unreachable!("export parameters are checked")
            }
        }
    }
    let (returned, c_result, slot) = match &result {
        Shape::Scalar(scalar) => (scalar.cpp().to_owned(), c_scalar(*scalar), None),
        Shape::Handle(handle) => (handle.clone(), handle.clone(), None),
        Shape::NullableHandle(handle) => (format!("std::optional<{handle}>"), handle.clone(), None),
        Shape::Unit => ("void".to_owned(), "void".to_owned(), None),
        Shape::Owned(buffer) => {
            let (owner, descriptor) = match buffer {
                Buffer::I64 => ("buffer<std::int64_t>", "tsuzuri_i64_buffer"),
                Buffer::F64 => ("buffer<double>", "tsuzuri_f64_buffer"),
                Buffer::UByte => ("buffer<std::uint8_t>", "tsuzuri_ubyte_buffer"),
                Buffer::String => ("string_buffer", "tsuzuri_string_buffer"),
                Buffer::Utf8String => ("utf8string_buffer", "tsuzuri_utf8string_buffer"),
                _ => unreachable!("an owned result is a portable buffer"),
            };
            (
                owner.to_owned(),
                "void".to_owned(),
                Some(descriptor.to_owned()),
            )
        }
        Shape::Record(record) => (record.clone(), "void".to_owned(), Some(record.clone())),
        Shape::Slice(_)
        | Shape::NullableRecord(_)
        | Shape::TensorView(_)
        | Shape::TensorOwned(_) => {
            unreachable!("export results are checked")
        }
    };
    let _ = writeln!(
        output,
        "/// tz_{name}: {}\ninline {returned} {function_name}({}) {{",
        signature_text(function, module),
        parameters.join(", ")
    );
    for guard in &guards {
        let _ = writeln!(output, "    {guard}");
    }
    let mut call_arguments = Vec::new();
    if trap_return {
        output.push_str("    tsuzuri_trap_info trap{};\n");
        call_arguments.push("&trap".to_owned());
    }
    if let Some(slot) = &slot {
        let _ = writeln!(output, "    {slot} out{{}};");
        call_arguments.push("&out".to_owned());
    } else if trap_return && c_result != "void" {
        let _ = writeln!(output, "    {c_result} value{{}};");
        call_arguments.insert(1, "&value".to_owned());
    }
    call_arguments.extend(arguments);
    let symbol = if trap_return {
        format!("tsuzuri_try_{name}")
    } else {
        format!("tz_{name}")
    };
    let call = format!("::{symbol}({})", call_arguments.join(", "));
    let value = if trap_return {
        let _ = writeln!(output, "    detail::check({call}, trap);");
        "value".to_owned()
    } else if slot.is_some() || c_result == "void" {
        let _ = writeln!(output, "    {call};");
        String::new()
    } else if matches!(result, Shape::Handle(_) | Shape::NullableHandle(_)) {
        let _ = writeln!(output, "    {c_result} value = {call};");
        "value".to_owned()
    } else {
        call
    };
    if matches!(result, Shape::Handle(_)) {
        let _ = writeln!(
            output,
            "    if ({value} == nullptr) throw std::runtime_error(\"result of '{name}' is a null handle\");"
        );
    }
    let returned_value = match &result {
        Shape::Unit => None,
        Shape::Owned(buffer) => Some(match buffer {
            Buffer::String => "{reinterpret_cast<char16_t *>(out.ptr), out.len}".to_owned(),
            Buffer::Utf8String => "{reinterpret_cast<char *>(out.ptr), out.len}".to_owned(),
            _ => "{out.ptr, out.len}".to_owned(),
        }),
        Shape::Record(_) => Some("out".to_owned()),
        Shape::Scalar(Scalar::Bool) => Some(format!("{value} != 0")),
        Shape::Scalar(scalar) if scalar.normalized() => {
            Some(format!("static_cast<{}>({value})", scalar.cpp()))
        }
        Shape::Scalar(_) | Shape::Handle(_) => Some(value),
        Shape::NullableHandle(handle) => Some(format!(
            "{value} == nullptr ? std::optional<{handle}>{{}} : std::optional<{handle}>{{{value}}}"
        )),
        Shape::Slice(_)
        | Shape::NullableRecord(_)
        | Shape::TensorView(_)
        | Shape::TensorOwned(_) => {
            unreachable!("export results are checked")
        }
    };
    if let Some(returned_value) = returned_value {
        let _ = writeln!(output, "    return {returned_value};");
    }
    output.push_str("}\n\n");
}

/// The C type of a scalar result in the header: bool and 8/16-bit integers are 32-bit.
fn c_scalar(scalar: Scalar) -> String {
    match scalar {
        Scalar::I8 | Scalar::I16 | Scalar::I32 | Scalar::Bool => "std::int32_t",
        Scalar::U8 | Scalar::U16 | Scalar::U32 => "std::uint32_t",
        Scalar::I64 => "std::int64_t",
        Scalar::U64 => "std::uint64_t",
        Scalar::F32 => "float",
        Scalar::F64 => "double",
    }
    .to_owned()
}
