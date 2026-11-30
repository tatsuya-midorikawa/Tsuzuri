//! Swift host bindings (`--emit bindings-swift`, M11): a single `.swift` wrapper over the C header
//! emitted by `tsuzuri build --emit header` for the same sources.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::super::{banner, exports, signatures};
use super::{Scalar, Shape, identifier, shape, signature_text, trap_kinds, unique};
use crate::abi::Buffer;
use crate::check::{CheckedFunction, CheckedModule, Type, TypedExprKind};
use crate::llvm::host_abi::handle_c_name;

const SWIFT_KEYWORDS: &[&str] = &[
    "Any",
    "Protocol",
    "Self",
    "Type",
    "_",
    "as",
    "associatedtype",
    "borrowing",
    "break",
    "case",
    "catch",
    "class",
    "consuming",
    "continue",
    "default",
    "defer",
    "deinit",
    "do",
    "else",
    "enum",
    "extension",
    "fallthrough",
    "false",
    "fileprivate",
    "for",
    "func",
    "guard",
    "if",
    "import",
    "in",
    "init",
    "inout",
    "internal",
    "is",
    "isolated",
    "let",
    "nil",
    "nonisolated",
    "open",
    "operator",
    "precedencegroup",
    "private",
    "protocol",
    "public",
    "repeat",
    "rethrows",
    "return",
    "self",
    "sending",
    "static",
    "struct",
    "subscript",
    "super",
    "switch",
    "throw",
    "throws",
    "true",
    "try",
    "typealias",
    "var",
    "where",
    "while",
];

const SWIFT_STDLIB_TYPES: &[&str] = &[
    "Any",
    "Array",
    "Bool",
    "CustomStringConvertible",
    "Double",
    "Error",
    "Float",
    "Hashable",
    "Int",
    "Int8",
    "Int16",
    "Int32",
    "Int64",
    "Never",
    "OpaquePointer",
    "Optional",
    "Protocol",
    "Self",
    "Sendable",
    "String",
    "Type",
    "UInt",
    "UInt8",
    "UInt16",
    "UInt32",
    "UInt64",
    "UTF8",
    "UTF16",
    "UnsafeBufferPointer",
    "UnsafeMutableBufferPointer",
    "UnsafeMutablePointer",
    "UnsafeMutableRawPointer",
    "UnsafePointer",
    "Void",
];

/// Converts a library stem into the Swift caseless `enum` namespace name (M11 spec 4).
fn swift_namespace(name: &str) -> String {
    let mut namespace = identifier(name)
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<String>();
    if namespace.is_empty() || namespace.starts_with(|c: char| c.is_ascii_digit()) {
        namespace.insert_str(0, "Library");
    }
    if SWIFT_KEYWORDS.contains(&namespace.as_str())
        || SWIFT_STDLIB_TYPES.contains(&namespace.as_str())
    {
        namespace.push_str("Library");
    }
    namespace
}

/// Escapes a Tsuzuri export name as a Swift function identifier.
fn swift_function_name(name: &str) -> String {
    if SWIFT_KEYWORDS.contains(&name) {
        format!("`{name}`")
    } else {
        name.to_owned()
    }
}

/// Collects handle C names mapped to their Tsuzuri short type names, ordered by C name.
fn handle_short_names(module: &CheckedModule) -> BTreeMap<String, String> {
    fn visit(
        ty: &Type,
        types: &crate::check::TypeContext<'_>,
        handles: &mut BTreeMap<String, String>,
        seen: &mut BTreeSet<Type>,
    ) {
        let viewed = crate::abi::c_view(ty, types);
        match viewed.as_ref() {
            Type::Handle(name, kind) if !kind.objc() => {
                let short = name.rsplit('.').next().unwrap_or(name).to_owned();
                handles.entry(handle_c_name(name)).or_insert(short);
            }
            Type::Reference(inner, _) => visit(inner, types, handles, seen),
            Type::FnPtr(inner) => visit(inner, types, handles, seen),
            Type::Function(parameters, result) => {
                parameters
                    .iter()
                    .for_each(|ty| visit(ty, types, handles, seen));
                visit(result, types, handles, seen);
            }
            Type::Record(id, arguments) if types.records[*id].c_layout.is_some() => {
                if !seen.insert(viewed.as_ref().clone()) {
                    return;
                }
                for field in types.record_fields(*id, arguments) {
                    visit(&field, types, handles, seen);
                }
            }
            _ => {}
        }
    }

    let types = module.types();
    let mut handles = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for function in signatures(module) {
        let sig_result = match &function.body.kind {
            TypedExprKind::HostCall(import, _) => import.c_result(&function.signature.result),
            _ => &function.signature.result,
        };
        for ty in function.signature.parameters.iter().chain([sig_result]) {
            visit(ty, &types, &mut handles, &mut seen);
        }
    }
    handles
}

fn swift_slice_element(buffer: Buffer) -> &'static str {
    match buffer {
        Buffer::I8 => "Int8",
        Buffer::I16 => "Int16",
        Buffer::I32 => "Int32",
        Buffer::I64 => "Int64",
        Buffer::UByte => "UInt8",
        Buffer::I16U => "UInt16",
        Buffer::I32U => "UInt32",
        Buffer::I64U => "UInt64",
        Buffer::F32 => "Float",
        Buffer::F64 => "Double",
        Buffer::String | Buffer::Utf8String | Buffer::Complex32 | Buffer::Complex64 => {
            unreachable!("numeric slice buffer expected")
        }
    }
}

/// Generates Swift bindings (`--emit bindings-swift`) over `<name>.h`.
pub fn swift(module: &CheckedModule, name: &str, trap_return: bool) -> String {
    let namespace = swift_namespace(name);
    let c_module = format!("{namespace}C");
    let exported = exports(module);
    let uses_nullable_record = exported.iter().any(|function| {
        function
            .signature
            .parameters
            .iter()
            .any(|ty| matches!(shape(ty, module), Shape::NullableRecord(_)))
    });
    let uses_string = exported.iter().any(|function| {
        function
            .signature
            .parameters
            .iter()
            .chain([&function.signature.result])
            .any(|ty| {
                matches!(
                    shape(ty, module),
                    Shape::Slice(Buffer::String) | Shape::Owned(Buffer::String)
                )
            })
    });

    let mut taken: BTreeSet<String> = [
        namespace.as_str(),
        "TrapError",
        "NestedCallError",
        "check",
        "withOptionalPointer",
    ]
    .into_iter()
    .chain(SWIFT_KEYWORDS.iter().copied())
    .chain(SWIFT_STDLIB_TYPES.iter().copied())
    .map(str::to_owned)
    .chain(exported.iter().map(|function| function.name.clone()))
    .collect();

    let mut handle_map = BTreeMap::new();
    for (c_name, short) in handle_short_names(module) {
        let base = if short.is_empty() || short.starts_with(|c: char| c.is_ascii_digit()) {
            format!("Handle{short}")
        } else {
            short
        };
        let chosen = unique(base, &taken, "_");
        taken.insert(chosen.clone());
        handle_map.insert(c_name, chosen);
    }

    let mut output = banner("//");
    let _ = write!(
        output,
        "// Swift bindings over \"{name}.h\": generate it from the same sources with\n\
         // tsuzuri build --emit header{}, and link the object of tsuzuri build --emit object\n\
         // (or the library of --emit shared). Read {name}.h with -import-objc-header {name}.h\n\
         // (an Xcode bridging header), or with a module map of the module {c_module}.\n\
         // An export call returns after every tzroutine that it started has finished: call a long\n\
         // export from a background queue or detached task, not from the main thread.{}\n\
         #if canImport({c_module})\n\
         import {c_module}\n\
         #endif\n\n\
         nonisolated public enum {namespace} {{\n",
        if trap_return {
            " --trap-mode return"
        } else {
            ""
        },
        if uses_string {
            "\n// Note: lone UTF-16 surrogates in a returned Tsuzuri `string` become U+FFFD in Swift `String`."
        } else {
            ""
        },
    );

    if trap_return {
        output.push_str(
            "    /// A trap inside the library, which --trap-mode return reports instead of ending the process.\n\
             \x20   /// `site` is an id of the library's .trap.json.\n\
             \x20   public struct TrapError: Error, CustomStringConvertible, Hashable, Sendable {\n\
             \x20       public let site: UInt32\n\
             \x20       public let kind: UInt32\n\
             \x20       public var kindName: String { Self.name(of: kind) }\n\
             \x20       public var description: String { \"trap: \\(kindName) (site \\(site))\" }\n\n\
             \x20       public init(site: UInt32, kind: UInt32) {\n\
             \x20           self.site = site\n\
             \x20           self.kind = kind\n\
             \x20       }\n\n\
             \x20       private static func name(of kind: UInt32) -> String {\n\
             \x20           switch kind {\n",
        );
        for (index, description) in trap_kinds().iter().enumerate() {
            let _ = writeln!(output, "            case {index}: return \"{description}\"");
        }
        output.push_str(
            "            default: return \"unknown trap\"\n\
             \x20           }\n\
             \x20       }\n\
             \x20   }\n\n\
             \x20   /// Thrown when a Tsuzuri export is called while another call on the same thread is running.\n\
             \x20   public struct NestedCallError: Error, CustomStringConvertible, Hashable, Sendable {\n\
             \x20       public var description: String {\n\
             \x20           \"a Tsuzuri export was called while another call of the same thread was running\"\n\
             \x20       }\n\n\
             \x20       public init() {}\n\
             \x20   }\n\n\
             \x20   private static func check(_ status: Int32, _ trap: tsuzuri_trap_info) throws {\n\
             \x20       if status == 1 { throw TrapError(site: trap.site, kind: trap.kind) }\n\
             \x20       if status != 0 { throw NestedCallError() }\n\
             \x20   }\n\n",
        );
    }

    if uses_nullable_record {
        output.push_str(
            "    private static func withOptionalPointer<T, R>(_ value: T?, _ body: (UnsafePointer<T>?) throws -> R) rethrows -> R {\n\
             \x20       if let value {\n\
             \x20           return try withUnsafePointer(to: value, body)\n\
             \x20       }\n\
             \x20       return try body(nil)\n\
             \x20   }\n\n",
        );
    }

    for swift_handle in handle_map.values() {
        let _ = write!(
            output,
            "    public struct {swift_handle}: Hashable {{\n\
             \x20       public let raw: OpaquePointer\n\n\
             \x20       public init(raw: OpaquePointer) {{\n\
             \x20           self.raw = raw\n\
             \x20       }}\n\
             \x20   }}\n\n"
        );
    }

    for (index, function) in exported.iter().enumerate() {
        if index > 0 {
            output.push('\n');
        }
        swift_export(&mut output, function, module, &handle_map, trap_return);
    }

    output.push_str("}\n");
    output
}

fn swift_export(
    output: &mut String,
    function: &CheckedFunction,
    module: &CheckedModule,
    handle_map: &BTreeMap<String, String>,
    trap_return: bool,
) {
    let name = &function.name;
    let fn_ident = swift_function_name(name);
    let result = shape(&function.signature.result, module);
    let mut parameters = Vec::new();
    let mut pre_lines = Vec::new();
    let mut wrappers: Vec<String> = Vec::new();
    let mut c_args = Vec::new();

    for (index, ty) in function.signature.parameters.iter().enumerate() {
        let arg = format!("arg{index}");
        match shape(ty, module) {
            Shape::Scalar(scalar) => {
                parameters.push(format!("_ {arg}: {}", scalar.swift()));
                let passed = match scalar {
                    Scalar::Bool => format!("{arg} ? 1 : 0"),
                    Scalar::I8 | Scalar::I16 => format!("Int32({arg})"),
                    Scalar::U8 | Scalar::U16 => format!("UInt32({arg})"),
                    _ => arg,
                };
                c_args.push(passed);
            }
            Shape::Handle(c_name) => {
                let handle = &handle_map[&c_name];
                parameters.push(format!("_ {arg}: {handle}"));
                c_args.push(format!("{arg}.raw"));
            }
            Shape::NullableHandle(c_name) => {
                let handle = &handle_map[&c_name];
                parameters.push(format!("_ {arg}: {handle}?"));
                c_args.push(format!("{arg}?.raw"));
            }
            Shape::Slice(Buffer::String) => {
                parameters.push(format!("_ {arg}: String"));
                wrappers.push(format!(
                    "Array({arg}.utf16).withUnsafeBufferPointer {{ buf{index} in"
                ));
                c_args.push(format!("buf{index}.baseAddress"));
                c_args.push(format!("Int64(buf{index}.count)"));
            }
            Shape::Slice(Buffer::Utf8String) => {
                parameters.push(format!("_ {arg}: String"));
                pre_lines.push(format!("var utf8_{index} = {arg}"));
                wrappers.push(format!("utf8_{index}.withUTF8 {{ buf{index} in"));
                c_args.push(format!("buf{index}.baseAddress"));
                c_args.push(format!("Int64(buf{index}.count)"));
            }
            Shape::Slice(buffer) => {
                let elem = swift_slice_element(buffer);
                parameters.push(format!("_ {arg}: [{elem}]"));
                wrappers.push(format!("{arg}.withUnsafeBufferPointer {{ buf{index} in"));
                c_args.push(format!("buf{index}.baseAddress"));
                c_args.push(format!("Int64(buf{index}.count)"));
            }
            Shape::Record(record) => {
                parameters.push(format!("_ {arg}: {record}"));
                wrappers.push(format!("withUnsafePointer(to: {arg}) {{ ptr{index} in"));
                c_args.push(format!("ptr{index}"));
            }
            Shape::NullableRecord(record) => {
                parameters.push(format!("_ {arg}: {record}?"));
                wrappers.push(format!("withOptionalPointer({arg}) {{ ptr{index} in"));
                c_args.push(format!("ptr{index}"));
            }
            Shape::Unit | Shape::Owned(_) | Shape::TensorView(_) | Shape::TensorOwned(_) => {
                unreachable!("export parameters are checked")
            }
        }
    }

    let (return_type, out_slot, value_slot) = match &result {
        Shape::Unit => (None, None, None),
        Shape::Scalar(scalar) => (
            Some(scalar.swift().to_owned()),
            None,
            Some((
                scalar.swift_abi(),
                match scalar {
                    Scalar::F32 | Scalar::F64 => "0.0",
                    _ => "0",
                },
            )),
        ),
        Shape::Handle(c_name) => (
            Some(handle_map[c_name].clone()),
            None,
            Some(("OpaquePointer?", "nil")),
        ),
        Shape::NullableHandle(c_name) => (
            Some(format!("{}?", handle_map[c_name])),
            None,
            Some(("OpaquePointer?", "nil")),
        ),
        Shape::Owned(buffer) => {
            let swift_ty = match buffer {
                Buffer::I64 => "[Int64]",
                Buffer::F64 => "[Double]",
                Buffer::UByte => "[UInt8]",
                Buffer::String | Buffer::Utf8String => "String",
                _ => unreachable!("an owned result is a portable buffer"),
            };
            (
                Some(swift_ty.to_owned()),
                Some(format!("tsuzuri_{}_buffer", buffer.name())),
                None,
            )
        }
        Shape::Record(record) => (Some(record.clone()), Some(record.clone()), None),
        Shape::Slice(_)
        | Shape::NullableRecord(_)
        | Shape::TensorView(_)
        | Shape::TensorOwned(_) => {
            unreachable!("export results are checked")
        }
    };

    let throws_clause = if trap_return { " throws" } else { "" };
    let return_clause = match &return_type {
        Some(ty) => format!(" -> {ty}"),
        None => String::new(),
    };
    let _ = writeln!(
        output,
        "    /// tz_{name}: {}\n    public static func {fn_ident}({}){throws_clause}{return_clause} {{",
        signature_text(function, module),
        parameters.join(", "),
    );

    for line in &pre_lines {
        let _ = writeln!(output, "        {line}");
    }

    let mut call_args = Vec::new();
    if trap_return {
        output.push_str("        var trap = tsuzuri_trap_info()\n");
        call_args.push("&trap".to_owned());
    }
    if let Some(slot_ty) = &out_slot {
        let _ = writeln!(output, "        var out = {slot_ty}()");
        call_args.push("&out".to_owned());
    } else if trap_return && let Some((abi_ty, zero)) = value_slot {
        let _ = writeln!(output, "        var value: {abi_ty} = {zero}");
        call_args.push("&value".to_owned());
    }
    call_args.extend(c_args);

    let symbol = if trap_return {
        format!("tsuzuri_try_{name}")
    } else {
        format!("tz_{name}")
    };
    let raw_call = format!("{symbol}({})", call_args.join(", "));

    let convert_scalar = |scalar: Scalar, expr: &str| match scalar {
        Scalar::Bool => format!("{expr} != 0"),
        Scalar::I8 | Scalar::I16 | Scalar::U8 | Scalar::U16 => {
            format!("{}(truncatingIfNeeded: {expr})", scalar.swift())
        }
        _ => expr.to_owned(),
    };

    if wrappers.is_empty() && !trap_return && out_slot.is_none() {
        match &result {
            Shape::Unit => {
                let _ = writeln!(output, "        {raw_call}");
            }
            Shape::Scalar(scalar) => {
                let _ = writeln!(output, "        {}", convert_scalar(*scalar, &raw_call));
            }
            Shape::Handle(c_name) => {
                let handle = &handle_map[c_name];
                let _ = writeln!(
                    output,
                    "        guard let raw = {raw_call} else {{\n            fatalError(\"result of '{name}' is a null handle\")\n        }}\n        return {handle}(raw: raw)"
                );
            }
            Shape::NullableHandle(c_name) => {
                let handle = &handle_map[c_name];
                let _ = writeln!(output, "        {raw_call}.map {{ {handle}(raw: $0) }}");
            }
            _ => unreachable!(),
        }
        output.push_str("    }\n");
        return;
    }

    let captures_raw = !trap_return && out_slot.is_none() && !matches!(result, Shape::Unit);
    let inner_stmt = if trap_return {
        format!("try check({raw_call}, trap)")
    } else {
        raw_call
    };

    if wrappers.is_empty() {
        let _ = writeln!(output, "        {inner_stmt}");
    } else {
        let try_prefix = if trap_return { "try " } else { "" };
        let assign_prefix = if captures_raw { "let raw = " } else { "" };
        for (depth, wrapper) in wrappers.iter().enumerate() {
            let indent = "        ".to_owned() + &"    ".repeat(depth);
            if depth == 0 {
                let _ = writeln!(output, "{indent}{assign_prefix}{try_prefix}{wrapper}");
            } else {
                let _ = writeln!(output, "{indent}{try_prefix}{wrapper}");
            }
        }
        let body_indent = "        ".to_owned() + &"    ".repeat(wrappers.len());
        let _ = writeln!(output, "{body_indent}{inner_stmt}");
        for depth in (0..wrappers.len()).rev() {
            let indent = "        ".to_owned() + &"    ".repeat(depth);
            let _ = writeln!(output, "{indent}}}");
        }
    }

    let raw_name = if trap_return { "value" } else { "raw" };
    match &result {
        Shape::Unit => {}
        Shape::Scalar(scalar) => {
            let _ = writeln!(
                output,
                "        return {}",
                convert_scalar(*scalar, raw_name)
            );
        }
        Shape::Handle(c_name) => {
            let handle = &handle_map[c_name];
            let _ = writeln!(
                output,
                "        guard let unwrapped = {raw_name} else {{\n            fatalError(\"result of '{name}' is a null handle\")\n        }}\n        return {handle}(raw: unwrapped)"
            );
        }
        Shape::NullableHandle(c_name) => {
            let handle = &handle_map[c_name];
            let _ = writeln!(
                output,
                "        return {raw_name}.map {{ {handle}(raw: $0) }}"
            );
        }
        Shape::Record(_) => {
            output.push_str("        return out\n");
        }
        Shape::Owned(Buffer::String) => {
            output.push_str(
                "        defer { tsuzuri_free(out.ptr) }\n        return String(decoding: UnsafeBufferPointer(start: out.ptr, count: Int(out.len)), as: UTF16.self)\n",
            );
        }
        Shape::Owned(Buffer::Utf8String) => {
            output.push_str(
                "        defer { tsuzuri_free(out.ptr) }\n        return String(decoding: UnsafeBufferPointer(start: out.ptr, count: Int(out.len)), as: UTF8.self)\n",
            );
        }
        Shape::Owned(_) => {
            output.push_str(
                "        defer { tsuzuri_free(out.ptr) }\n        return Array(UnsafeBufferPointer(start: out.ptr, count: Int(out.len)))\n",
            );
        }
        Shape::Slice(_)
        | Shape::NullableRecord(_)
        | Shape::TensorView(_)
        | Shape::TensorOwned(_) => unreachable!(),
    }

    output.push_str("    }\n");
}
