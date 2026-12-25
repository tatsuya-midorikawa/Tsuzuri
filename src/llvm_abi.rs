use super::*;
use crate::abi::{Buffer, abi_scalar, field_name, out_result};

pub(super) fn extended(function: &CheckedFunction) -> bool {
    function.exported
        && (function
            .signature
            .parameters
            .iter()
            .any(|ty| !abi_scalar(ty))
            || out_result(&function.signature.result)
            || matches!(function.signature.result, Type::Union(..)))
}

/// NS01: native exports taking non-`Maybe` `H` or `ref H` validate non-null entry pointers.
pub(super) fn has_handle_parameter(function: &CheckedFunction) -> bool {
    function.signature.parameters.iter().any(|ty| match ty {
        Type::Handle(..) => true,
        Type::Reference(inner, false) => matches!(inner.as_ref(), Type::Handle(..)),
        _ => false,
    })
}

fn host_function(function: &CheckedFunction) -> bool {
    function.exported
        || matches!(&function.body.kind, TypedExprKind::HostCall(import, _) if !import.lowers_inline())
}

fn function_c_result(function: &CheckedFunction) -> &Type {
    if let TypedExprKind::HostCall(import, _) = &function.body.kind {
        import.c_result(&function.signature.result)
    } else {
        &function.signature.result
    }
}

pub(crate) fn uses_host_abi(module: &CheckedModule) -> bool {
    let types = module.types();
    module.functions.iter().any(|function| {
        (function.exported
            && (function
                .signature
                .parameters
                .iter()
                .any(|ty| !crate::abi::extern_scalar(ty, &types))
                || out_result(&function.signature.result)))
            || (matches!(&function.body.kind, TypedExprKind::HostCall(import, _) if !import.lowers_inline())
                && (function.signature.parameters.iter().any(|ty| {
                    !crate::abi::extern_scalar(ty, &types)
                        && *ty != Type::Unit
                        && !matches!(ty, Type::Function(..) | Type::FnPtr(_))
                }) || out_result(function_c_result(function))))
    })
}

/// The C typedef name of an `extern type`, spelled like `record_name` so that
/// module boundaries cannot collide (`A_B.C` and `A.B_C` differ).
pub(crate) fn handle_c_name(name: &str) -> String {
    let mut text = String::from("tz_handle");
    for segment in name.split('.') {
        let _ = write!(text, "_{}{segment}", segment.len());
    }
    text
}

/// Typedefs for the extern handles that the header's prototypes and `@c_layout` structs mention,
/// in name order.
pub(super) fn handle_typedefs(module: &CheckedModule) -> String {
    fn visit(
        ty: &Type,
        module: &CheckedModule,
        types: &crate::check::TypeContext<'_>,
        names: &mut BTreeSet<String>,
        seen_records: &mut BTreeSet<Type>,
    ) {
        let viewed = crate::abi::c_view(ty, types);
        match viewed.as_ref() {
            Type::Handle(name, _) => {
                names.insert(name.to_string());
            }
            Type::Reference(inner, _) => visit(inner, module, types, names, seen_records),
            Type::FnPtr(inner) => visit(inner, module, types, names, seen_records),
            Type::Function(parameters, result) => {
                parameters
                    .iter()
                    .for_each(|ty| visit(ty, module, types, names, seen_records));
                visit(result, module, types, names, seen_records);
            }
            Type::Record(id, arguments) if module.records[*id].c_layout.is_some() => {
                if !seen_records.insert(viewed.as_ref().clone()) {
                    return;
                }
                for field in types.record_fields(*id, arguments) {
                    visit(&field, module, types, names, seen_records);
                }
            }
            _ => {}
        }
    }
    let types = module.types();
    let mut names = BTreeSet::new();
    let mut seen_records = BTreeSet::new();
    for function in module.functions.iter().filter(|function| {
        // An explicit import has no prototype in the header, though its `@c_layout` structs do.
        host_function(function)
            && !matches!(&function.body.kind, TypedExprKind::HostCall(import, _) if import.explicit)
    }) {
        for ty in function
            .signature
            .parameters
            .iter()
            .chain([function_c_result(function)])
        {
            visit(ty, module, &types, &mut names, &mut seen_records);
        }
    }
    for record in record_types(module) {
        visit(&record, module, &types, &mut names, &mut seen_records);
    }
    // Each behind a guard of its own: the headers of two libraries that pass the same handle then
    // define it once in a translation unit (C11 and C++ accept a second identical typedef, C99 does not).
    let mut output: String = names
        .iter()
        .map(|name| {
            let c_name = handle_c_name(name);
            format!(
                "#ifndef TSUZURI_HANDLE_{c_name}\n#define TSUZURI_HANDLE_{c_name}\ntypedef struct {c_name}_s *{c_name};\n#endif\n"
            )
        })
        .collect();
    if !output.is_empty() {
        output.push('\n');
    }
    output
}

/// Whether the header contains any `@c_layout` struct definition (W21).
pub(super) fn has_c_layout_records(module: &CheckedModule) -> bool {
    record_types(module)
        .iter()
        .any(|ty| matches!(ty, Type::Record(id, _) if module.records[*id].c_layout.is_some()))
}

pub(crate) fn record_name(ty: &Type, module: &CheckedModule) -> String {
    let Type::Record(id, arguments) = ty else {
        unreachable!("ABI record checked")
    };
    let mut name = String::from("tz_record");
    for segment in module.records[*id].name.split('.') {
        let _ = write!(name, "_{}{segment}", segment.len());
    }
    for argument in arguments {
        let text = canonical_type(argument, module);
        let _ = write!(name, "_T{}_", text.len());
        for byte in text.bytes() {
            let _ = write!(name, "{byte:02X}");
        }
    }
    name
}

fn record_types_for(
    module: &CheckedModule,
    include_views: bool,
    emitted: Option<(&[bool], &[String])>,
) -> Vec<Type> {
    fn visit(ty: &Type, module: &CheckedModule, seen: &mut BTreeSet<Type>, result: &mut Vec<Type>) {
        let viewed = crate::abi::c_view(ty, &module.types());
        let ty = if let Type::Reference(inner, _) = viewed.as_ref() {
            inner.as_ref()
        } else {
            viewed.as_ref()
        };
        if let Type::Array(elem) | Type::ArrayView(elem) = ty {
            if crate::abi::c_layout_record(elem, &module.types()) {
                visit(elem, module, seen, result);
            }
            return;
        }
        match ty {
            Type::Function(params, res) => {
                for p in params.iter() {
                    visit(p, module, seen, result);
                }
                visit(res, module, seen, result);
                return;
            }
            Type::FnPtr(inner) => {
                visit(inner, module, seen, result);
                return;
            }
            _ => {}
        }
        if let Type::Record(id, arguments) = ty
            && !crate::abi::any_zstring(ty, &module.types())
            && !crate::abi::extern_addr(ty, &module.types())
            && !crate::abi::any_tensor(ty, &module.types())
            && module.records[*id].com_methods_for.is_none()
            && !(module.records[*id].origin == ModuleOrigin::Std
                && matches!(
                    module.records[*id].name.as_str(),
                    "ObjC.Weak" | "ObjC.Block"
                ))
        {
            // The convention variants of a record are one type (A29).
            let ty = &codegen_identity(ty);
            if !seen.insert(ty.clone()) {
                return;
            }
            for field in module.types().record_fields(*id, arguments) {
                visit(&field, module, seen, result);
            }
            result.push(ty.clone());
        }
    }
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for function in module.functions.iter().filter(|function| {
        host_function(function)
            || (include_views
                && matches!(&function.body.kind, TypedExprKind::HostCall(import, _) if import.lowers_inline()))
    }) {
        for ty in function
            .signature
            .parameters
            .iter()
            .chain([function_c_result(function)])
        {
            visit(ty, module, &mut seen, &mut result);
        }
    }
    // W26: `@c_layout` records used in `FnPtr.of` callbacks also need their C-layout LLVM struct types.
    if include_views {
        let mut cb_ids = BTreeSet::new();
        for (fid, function) in module.functions.iter().enumerate() {
            if emitted.is_some_and(|(flags, _)| !flags[fid]) {
                continue;
            }
            let mut stack = vec![&function.body];
            while let Some(expr) = stack.pop() {
                if let TypedExprKind::Call(callee, args) = &expr.kind
                    && matches!(
                        &callee.kind,
                        TypedExprKind::Function(FunctionRef::Builtin(instance))
                            if instance.builtin == crate::check::Builtin::FnPtrOf
                    )
                    && let Some(mut arg) = args.first()
                {
                    while let TypedExprKind::Cast(inner) = &arg.kind {
                        arg = inner;
                    }
                    if let TypedExprKind::Function(FunctionRef::User(id)) = &arg.kind {
                        cb_ids.insert(*id);
                    }
                }
                stack.extend(expr.children());
            }
        }
        let mut cbs: Vec<usize> = cb_ids.into_iter().collect();
        cbs.sort_by(|&a, &b| match emitted {
            Some((_, names)) => names[a].cmp(&names[b]),
            None => module.functions[a]
                .qualified_name()
                .cmp(&module.functions[b].qualified_name()),
        });
        for id in cbs {
            let cb = &module.functions[id];
            for ty in cb.signature.parameters.iter().chain([&cb.signature.result]) {
                visit(ty, module, &mut seen, &mut result);
            }
        }
    }
    result
}

fn record_types(module: &CheckedModule) -> Vec<Type> {
    record_types_for(module, false, None)
}

/// W21: layout of one field inside a `@c_layout` record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CField {
    pub offset: usize,
    pub size: usize,
    pub align: usize,
    pub llvm_index: usize,
}

fn c_layout_element_layout(ty: &Type, module: &CheckedModule) -> (usize, usize) {
    match ty {
        Type::Integer(8, _) => (1, 1),
        Type::Integer(16, _) => (2, 2),
        Type::Integer(32, _) | Type::Binary(32) => (4, 4),
        Type::Integer(64, _) | Type::Binary(64) => (8, 8),
        Type::Handle(..) | Type::FnPtr(_) | Type::Reference(..) => (8, 8),
        Type::FixedArray(element, _) => {
            let (size, align) = c_layout_element_layout(element, module);
            (size * fixed_length(ty), align)
        }
        Type::Record(..) => record_layout(ty, module),
        _ => {
            debug_assert!(
                crate::abi::nullable(ty, &module.types()).is_some(),
                "unexpected @c_layout field type: {ty:?}"
            );
            (8, 8)
        }
    }
}

/// W21: exact C layout fields, total size, and struct alignment for a `@c_layout` record.
pub(crate) fn c_layout_fields(
    ty: &Type,
    module: &CheckedModule,
) -> Option<(Vec<CField>, usize, usize)> {
    let Type::Record(id, arguments) = ty else {
        return None;
    };
    let layout = module.records[*id].c_layout?;
    let pack = layout.pack.map(usize::from);
    let mut fields = Vec::new();
    let mut offset = 0usize;
    let mut struct_align = 1usize;
    let mut llvm_index = 0usize;
    for field in module.types().record_fields(*id, arguments) {
        let (fsize, natural_align) = c_layout_element_layout(&field, module);
        let eff_align = pack.map_or(natural_align, |cap| natural_align.min(cap));
        let aligned = offset.div_ceil(eff_align) * eff_align;
        if aligned > offset {
            llvm_index += 1;
        }
        fields.push(CField {
            offset: aligned,
            size: fsize,
            align: eff_align,
            llvm_index,
        });
        llvm_index += 1;
        offset = aligned + fsize;
        struct_align = struct_align.max(eff_align);
    }
    let total_size = offset.max(1).div_ceil(struct_align) * struct_align;
    Some((fields, total_size, struct_align))
}

fn c_layout_llvm_field(ty: &Type, module: &CheckedModule) -> String {
    match ty {
        Type::Integer(bits, _) => format!("i{bits}"),
        Type::Binary(32) => "float".into(),
        Type::Binary(64) => "double".into(),
        Type::Record(..) => format!("%{}", record_name(ty, module)),
        Type::FixedArray(element, _) => {
            format!(
                "[{} x {}]",
                fixed_length(ty),
                c_layout_llvm_field(element, module)
            )
        }
        _ => "ptr".into(),
    }
}

fn c_layout_c_number(ty: &Type) -> &'static str {
    match ty {
        Type::Integer(8, true) => "int8_t",
        Type::Integer(8, false) => "uint8_t",
        Type::Integer(16, true) => "int16_t",
        Type::Integer(16, false) => "uint16_t",
        Type::Integer(32, true) => "int32_t",
        Type::Integer(32, false) => "uint32_t",
        Type::Integer(64, true) => "int64_t",
        Type::Integer(64, false) => "uint64_t",
        Type::Binary(32) => "float",
        Type::Binary(64) => "double",
        _ => unreachable!("expected @c_layout number: {ty:?}"),
    }
}

fn c_layout_c_field(ty: &Type, name: &str, module: &CheckedModule) -> String {
    let types = module.types();
    let viewed = crate::abi::c_view(ty, &types);
    match viewed.as_ref() {
        Type::Integer(..) | Type::Binary(..) => {
            format!("{} {name}", c_layout_c_number(viewed.as_ref()))
        }
        Type::FixedArray(element, _) => format!(
            "{} {name}[{}]",
            c_layout_c_number(element),
            fixed_length(viewed.as_ref())
        ),
        Type::Record(..) => format!("{} {name}", record_name(viewed.as_ref(), module)),
        Type::Handle(hname, _) => format!("{} {name}", handle_c_name(hname)),
        Type::Reference(inner, false) if crate::abi::zstring(inner, &types) => {
            format!("const uint16_t *{name}")
        }
        Type::Reference(inner, false) if crate::abi::zutf8string(inner, &types) => {
            format!("const char *{name}")
        }
        Type::FnPtr(inner) => {
            let Type::Function(inputs, output) = inner.as_ref() else {
                unreachable!("validated FnPtr")
            };
            callback_declaration(inputs, output, name, module)
        }
        other => unreachable!("validated @c_layout field type: {other:?}"),
    }
}

pub(super) fn type_definitions(
    module: &CheckedModule,
    emitted: &[bool],
    function_names: &[String],
) -> String {
    let types = record_types_for(module, true, Some((emitted, function_names)));
    if types.is_empty() {
        return String::new();
    }
    let mut output = String::new();
    for ty in types {
        let Type::Record(id, arguments) = &ty else {
            unreachable!()
        };
        if let Some((cfields, total_size, _)) = c_layout_fields(&ty, module) {
            let field_types = module.types().record_fields(*id, arguments);
            let mut parts = Vec::new();
            let mut cursor = 0usize;
            for (cfield, fty) in cfields.iter().zip(&field_types) {
                if cfield.offset > cursor {
                    parts.push(format!("[{} x i8]", cfield.offset - cursor));
                }
                parts.push(c_layout_llvm_field(fty, module));
                cursor = cfield.offset + cfield.size;
            }
            if total_size > cursor {
                parts.push(format!("[{} x i8]", total_size - cursor));
            }
            let _ = writeln!(
                output,
                "%{} = type <{{ {} }}>",
                record_name(&ty, module),
                parts.join(", ")
            );
            continue;
        }
        let fields = module.types().record_fields(*id, arguments);
        let fields = if fields.is_empty() {
            "i8".into()
        } else {
            fields
                .iter()
                .map(|ty| record_field_type(ty, module))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(
            output,
            "%{} = type {{ {fields} }}",
            record_name(&ty, module)
        );
    }
    output
}

fn record_field_type(ty: &Type, module: &CheckedModule) -> String {
    match ty {
        Type::Record(..) => format!("%{}", record_name(ty, module)),
        Type::FixedArray(element, _) => format!("[{} x {}]", fixed_length(ty), abi_type(element)),
        _ => abi_type(ty),
    }
}

/// The version of `common_declarations`. Raise it whenever their text changes, so that headers of an
/// earlier shape and of the new one stop with `#error` in one translation unit instead of
/// disagreeing about a type that crosses every library boundary.
pub(super) const COMMON_DECLARATIONS_VERSION: u32 = 1;

/// The buffer descriptors that a header can name (`Buffer::of`), in the order of `Buffer`.
const HEADER_BUFFERS: [Buffer; 5] = [
    Buffer::I64,
    Buffer::F64,
    Buffer::UByte,
    Buffer::String,
    Buffer::Utf8String,
];

/// The declarations that every header of the host ABI or of `--trap-mode return` shares, whatever
/// its module uses: the buffer descriptors and `tsuzuri_trap_info`. They are the same bytes in
/// every header of one version and stand behind one guard, so the headers of several libraries can
/// be included in one C or C++ translation unit. Each struct has a tag, so a type is one type
/// however many headers name it (two untagged `typedef struct { ... }` of the same shape are two
/// types, and a second one is an error in C and C++).
///
/// Headers of two versions in one translation unit are an error (`#error`): their types would carry
/// the same names with different shapes, which no compiler accepts, and silently keeping the first
/// would give the other library's prototypes the wrong layout. The version changes only with the
/// text, so headers of compilers that agree on it mix freely. `TSUZURI_TRAP_INFO_DEFINED` stays
/// inside, as the runtime's `trap.c` defines the same type under that guard.
///
/// The prototypes of `tsuzuri_alloc` and `tsuzuri_free` stay outside (`header_types`): a header
/// declares them only when its library defines them, and C and C++ accept the same function
/// declared again. `tsuzuri_allocation_stats` keeps its own guard, as only `--allocator counting`
/// has it.
pub(super) fn common_declarations() -> String {
    let version = COMMON_DECLARATIONS_VERSION;
    let mut output = format!(
        "/* Shared by every Tsuzuri header (version {version}), so that the headers of several libraries can be\n   included in one translation unit. Headers with another version of these declarations stop with #error. */\n\
         #ifndef TSUZURI_COMMON_DECLARATIONS_{version}\n\
         #ifdef TSUZURI_COMMON_DECLARATIONS_VERSION\n\
         #error \"Tsuzuri headers with different versions of the common declarations cannot be included together; generate them with the same Tsuzuri release\"\n\
         #else\n\
         #define TSUZURI_COMMON_DECLARATIONS_{version}\n\
         #define TSUZURI_COMMON_DECLARATIONS_VERSION {version}\n"
    );
    for buffer in HEADER_BUFFERS {
        let (name, element) = (buffer.name(), buffer.c_element());
        let _ = writeln!(
            output,
            "typedef struct tsuzuri_{name}_slice {{ const {element} *ptr; int64_t len; }} tsuzuri_{name}_slice;\n\
             typedef struct tsuzuri_{name}_buffer {{ {element} *ptr; int64_t len; }} tsuzuri_{name}_buffer;"
        );
    }
    output.push_str(
        "/* What --trap-mode return reports of a trap: `site` is an id of <output>.trap.json, `kind` a trap kind. */\n\
         #ifndef TSUZURI_TRAP_INFO_DEFINED\n\
         #define TSUZURI_TRAP_INFO_DEFINED\n\
         typedef struct tsuzuri_trap_info {\n    uint32_t site;\n    uint32_t kind;\n} tsuzuri_trap_info;\n\
         #endif\n\
         #endif\n\
         #endif\n\n",
    );
    output
}

/// `definition` behind a guard named after the record, so that the headers of two libraries that
/// export the same record (a module of a shared dependency) define it once. The guard's value
/// identifies the definition's text: a header whose record of that name has other fields (two
/// versions of the module, or two modules of one name such as each library's `Main`) stops with
/// `#error` instead of giving one library's functions the other's layout.
fn guarded_record(output: &mut String, rname: &str, definition: &str) {
    let mut hash = crate::cache::Sha256::new();
    hash.update(definition.as_bytes());
    let layout: String = hash.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let _ = write!(
        output,
        "#ifndef TSUZURI_LAYOUT_{rname}\n#define TSUZURI_LAYOUT_{rname} 0x{layout}\n{definition}\
         #elif TSUZURI_LAYOUT_{rname} != 0x{layout}\n\
         #error \"{rname} has other fields in another Tsuzuri header: two libraries export different records of this name\"\n\
         #endif\n"
    );
}

/// The record structs of the header, each behind its guard (`guarded_record`), and the prototypes
/// of the allocator. The buffer descriptors are in `common_declarations`.
pub(super) fn header_types(module: &CheckedModule) -> String {
    let mut output = String::new();
    for ty in record_types(module) {
        let Type::Record(id, arguments) = &ty else {
            unreachable!()
        };
        let rname = record_name(&ty, module);
        let mut definition = String::new();
        if let Some((cfields, total_size, _)) = c_layout_fields(&ty, module) {
            let pack = module.records[*id].c_layout.and_then(|c| c.pack);
            if let Some(n) = pack {
                let _ = writeln!(definition, "#pragma pack(push, {n})");
            }
            let _ = writeln!(definition, "typedef struct {rname} {{");
            for ((name, _), field) in module.records[*id]
                .fields
                .iter()
                .zip(module.types().record_fields(*id, arguments))
            {
                let cname = field_name(name);
                let declaration = c_layout_c_field(&field, &cname, module);
                let _ = writeln!(definition, "    {declaration};");
            }
            let _ = writeln!(definition, "}} {rname};");
            if pack.is_some() {
                definition.push_str("#pragma pack(pop)\n");
            }
            let _ = writeln!(
                definition,
                "typedef char {rname}__size[(sizeof({rname}) == {total_size}) ? 1 : -1];"
            );
            for ((name, _), cfield) in module.records[*id].fields.iter().zip(&cfields) {
                let cname = field_name(name);
                let _ = writeln!(
                    definition,
                    "typedef char {rname}__f_{cname}[(offsetof({rname}, {cname}) == {}) ? 1 : -1];",
                    cfield.offset
                );
            }
        } else {
            let _ = writeln!(definition, "typedef struct {rname} {{");
            if module.records[*id].fields.is_empty() {
                definition.push_str("    uint8_t tz_empty;\n");
            }
            for ((name, _), field) in module.records[*id]
                .fields
                .iter()
                .zip(module.types().record_fields(*id, arguments))
            {
                let declaration = match &field {
                    Type::Record(..) => {
                        format!("{} {}", record_name(&field, module), field_name(name))
                    }
                    Type::FixedArray(element, _) => format!(
                        "{} {}[{}]",
                        c_type(element),
                        field_name(name),
                        fixed_length(&field)
                    ),
                    _ => format!("{} {}", c_type(&field), field_name(name)),
                };
                let _ = writeln!(definition, "    {declaration};");
            }
            let _ = writeln!(definition, "}} {rname};");
        }
        guarded_record(&mut output, &rname, &definition);
    }
    if !output.is_empty() {
        output.push('\n');
    }
    if uses_host_abi(module) {
        output.push_str(&tensor_declarations(module));
        output.push_str("void *tsuzuri_alloc(int64_t size);\nvoid tsuzuri_free(void *ptr);\n\n");
    }
    output
}

fn mutable_scalar_c_type(inner: &Type) -> String {
    match inner {
        Type::Integer(8, true) => "int8_t".to_owned(),
        Type::Integer(8, false) => "uint8_t".to_owned(),
        Type::Integer(16, true) => "int16_t".to_owned(),
        Type::Integer(16, false) => "uint16_t".to_owned(),
        Type::Integer(32, true) | Type::Bool => "int32_t".to_owned(),
        Type::Integer(32, false) => "uint32_t".to_owned(),
        Type::Integer(64, true) => "int64_t".to_owned(),
        Type::Integer(64, false) => "uint64_t".to_owned(),
        Type::Binary(32) => "float".to_owned(),
        Type::Binary(64) => "double".to_owned(),
        Type::Handle(name, _) => handle_c_name(name),
        _ => unreachable!("validated mutable extern scalar: {inner:?}"),
    }
}

/// GD56: formats a C function-pointer declarator matching `wrapper`'s native callback ABI.
fn callback_declaration(
    inputs: &[Type],
    output: &Type,
    declarator: &str,
    module: &CheckedModule,
) -> String {
    let types = module.types();
    let inputs = if matches!(inputs, [Type::Unit]) {
        "void".to_owned()
    } else {
        let mut parts = Vec::new();
        for input in inputs {
            if let Some((elem_ty, mutable)) = crate::abi::c_layout_array_buffer(input, &types) {
                let qual = if mutable { "" } else { "const " };
                parts.push(format!("{qual}{} *", record_name(elem_ty, module)));
                parts.push("int64_t".to_owned());
            } else if let Some((buffer, mutable)) =
                crate::abi::extern_buffer_parameter(input, &types)
            {
                let qual = if mutable { "" } else { "const " };
                parts.push(format!("{qual}{} *", buffer.c_element()));
                parts.push("int64_t".to_owned());
            } else if let Type::Reference(inner, mutable) = input
                && crate::abi::c_layout_record(inner, &types)
            {
                let qual = if *mutable { "" } else { "const " };
                parts.push(format!("{qual}{} *", record_name(inner, module)));
            } else if crate::abi::c_layout_record(input, &types) {
                parts.push(record_name(input, module));
            } else if let Type::Reference(inner, true) = input
                && crate::abi::mutable_extern_scalar(inner)
            {
                parts.push(format!("{} *", mutable_scalar_c_type(inner)));
            } else {
                parts.push(c_type(&crate::abi::c_view(input, &types)));
            }
        }
        parts.join(", ")
    };
    let result = if crate::abi::c_layout_record(output, &types) {
        record_name(output, module)
    } else {
        c_type(output)
    };
    format!("{result} (*{declarator})({inputs})")
}

/// NC14: tensor element types returned as owned `Tensor<T>` by exported functions of `module`.
pub(super) fn exported_tensor_results(
    module: &CheckedModule,
) -> BTreeSet<crate::abi::TensorElement> {
    let types = module.types();
    module
        .functions
        .iter()
        .filter(|function| function.exported)
        .filter_map(|function| crate::abi::tensor_owned(&function.signature.result, &types))
        .collect()
}

/// NC14: guarded C declarations for `tsuzuri_tensor_view_<t>`, `tsuzuri_tensor_buffer_<t>`, and
/// `tsuzuri_free_tensor_<t>`, emitted only for element types actually exported by `module` so that
/// headers of modules without tensor exports do not change by a single byte.
fn tensor_declarations(module: &CheckedModule) -> String {
    let types = module.types();
    let mut views = BTreeSet::new();
    let mut buffers = BTreeSet::new();
    for function in module.functions.iter().filter(|f| f.exported) {
        for param in &function.signature.parameters {
            if let Some(elem) = crate::abi::tensor_view(param, &types) {
                views.insert(elem);
            }
        }
        if let Some(elem) = crate::abi::tensor_owned(&function.signature.result, &types) {
            buffers.insert(elem);
        }
    }
    if views.is_empty() && buffers.is_empty() {
        return String::new();
    }
    let mut output = String::new();
    if views.contains(&crate::abi::TensorElement::Complex32)
        || buffers.contains(&crate::abi::TensorElement::Complex32)
    {
        output.push_str(
            "#ifndef TSUZURI_COMPLEX_F32_DEFINED\n\
             #define TSUZURI_COMPLEX_F32_DEFINED\n\
             typedef struct tsuzuri_complex_f32 { float re; float im; } tsuzuri_complex_f32;\n\
             #endif\n",
        );
    }
    if views.contains(&crate::abi::TensorElement::Complex64)
        || buffers.contains(&crate::abi::TensorElement::Complex64)
    {
        output.push_str(
            "#ifndef TSUZURI_COMPLEX_F64_DEFINED\n\
             #define TSUZURI_COMPLEX_F64_DEFINED\n\
             typedef struct tsuzuri_complex_f64 { double re; double im; } tsuzuri_complex_f64;\n\
             #endif\n",
        );
    }
    for elem in views {
        let name = elem.name();
        let upper = name.to_ascii_uppercase();
        let c_elem = elem.c_element();
        let _ = write!(
            output,
            "#ifndef TSUZURI_TENSOR_VIEW_{upper}_DEFINED\n\
             #define TSUZURI_TENSOR_VIEW_{upper}_DEFINED\n\
             typedef struct tsuzuri_tensor_view_{name} {{\n\
                 const {c_elem} *data;\n\
                 int64_t data_len;\n\
                 int64_t offset;\n\
                 int64_t rank;\n\
                 const int64_t *shape;\n\
                 const int64_t *strides;\n\
             }} tsuzuri_tensor_view_{name};\n\
             #endif\n"
        );
    }
    for elem in buffers {
        let name = elem.name();
        let upper = name.to_ascii_uppercase();
        let c_elem = elem.c_element();
        let _ = write!(
            output,
            "#ifndef TSUZURI_TENSOR_BUFFER_{upper}_DEFINED\n\
             #define TSUZURI_TENSOR_BUFFER_{upper}_DEFINED\n\
             typedef struct tsuzuri_tensor_buffer_{name} {{\n\
                 {c_elem} *data;\n\
                 int64_t data_len;\n\
                 int64_t rank;\n\
                 int64_t *shape;\n\
             }} tsuzuri_tensor_buffer_{name};\n\
             void tsuzuri_free_tensor_{name}(tsuzuri_tensor_buffer_{name} *buffer);\n\
             #endif\n"
        );
    }
    output.push('\n');
    output
}

/// NC14: LLVM IR definition of `tsuzuri_free_tensor_<t>`, which releases `data` and `shape` once
/// via `@tsuzuri_free`.
pub(super) fn tensor_free_ir(elem: crate::abi::TensorElement) -> String {
    let name = elem.name();
    format!(
        "\ndefine weak void @tsuzuri_free_tensor_{name}(ptr %buffer) nounwind {{\n\
         entry:\n  \
         %null = icmp eq ptr %buffer, null\n  \
         br i1 %null, label %done, label %release\n\
         release:\n  \
         %data = load ptr, ptr %buffer, align 8\n  \
         %shape_slot = getelementptr inbounds {{ ptr, i64, i64, ptr }}, ptr %buffer, i32 0, i32 3\n  \
         %shape = load ptr, ptr %shape_slot, align 8\n  \
         store {{ ptr, i64, i64, ptr }} zeroinitializer, ptr %buffer, align 8\n  \
         call void @tsuzuri_free(ptr %data)\n  \
         call void @tsuzuri_free(ptr %shape)\n  \
         br label %done\n\
         done:\n  \
         ret void\n\
         }}\n"
    )
}

pub(super) fn c_parameters(function: &CheckedFunction, module: &CheckedModule) -> String {
    let types = module.types();
    let import = match &function.body.kind {
        TypedExprKind::HostCall(import, _) => Some(import.as_ref()),
        _ => None,
    };
    // W36: an `extern def` passes and returns a `@c_layout` record without `ref` as the C struct
    // itself. An `export def` keeps the pointer forms for every record.
    let by_value = |ty: &Type| {
        import.is_some()
            && crate::abi::extern_record_passing(ty, &types)
                == Some(crate::abi::RecordPassing::ByValue)
    };
    let mut parameters = Vec::new();
    let result = function_c_result(function);
    if let Some(buffer) = Buffer::of(result) {
        parameters.push(format!("tsuzuri_{}_buffer *out", buffer.name()));
    } else if let Some(elem) = crate::abi::tensor_owned(result, &types) {
        parameters.push(format!("tsuzuri_tensor_buffer_{} *out", elem.name()));
    } else if matches!(result, Type::Record(..)) && !by_value(result) {
        parameters.push(format!("{} *out", record_name(result, module)));
    }
    for (index, ty) in function.signature.parameters.iter().enumerate() {
        if *ty == Type::Unit {
            continue;
        }
        if by_value(ty) {
            parameters.push(format!("{} arg{index}", record_name(ty, module)));
            continue;
        }
        if let Type::Function(inputs, output) = match ty {
            Type::FnPtr(inner) => inner.as_ref(),
            other => other,
        } {
            // A callback is a C function pointer; a lone `unit` input is `void`.
            parameters.push(callback_declaration(
                inputs,
                output,
                &format!("arg{index}"),
                module,
            ));
            continue;
        }
        if let Some((buffer, mutable)) = crate::abi::extern_buffer_parameter(ty, &types) {
            let qual = if mutable { "" } else { "const " };
            parameters.push(format!("{qual}{} *arg{index}_ptr", buffer.c_element()));
            let count_len = import.and_then(|imp| imp.count_at(index));
            if let Some(len_c_ty) =
                count_len.map_or(Some("int64_t"), crate::syntax::CountLength::c_type)
            {
                parameters.push(format!("{len_c_ty} arg{index}_len"));
            }
            continue;
        }
        if let Some((elem_ty, mutable)) = crate::abi::c_layout_array_buffer(ty, &types) {
            let qual = if mutable { "" } else { "const " };
            parameters.push(format!(
                "{qual}{} *arg{index}_ptr",
                record_name(elem_ty, module)
            ));
            let count_len = import.and_then(|imp| imp.count_at(index));
            if let Some(len_c_ty) =
                count_len.map_or(Some("int64_t"), crate::syntax::CountLength::c_type)
            {
                parameters.push(format!("{len_c_ty} arg{index}_len"));
            }
            continue;
        }
        if let Type::Reference(inner, true) = ty {
            if matches!(inner.as_ref(), Type::Record(..)) {
                parameters.push(format!("{} *arg{index}", record_name(inner, module)));
            } else if crate::abi::objc_out_parameter(ty, &types) {
                // M23: an object out-parameter is a pointer to the object pointer (`NSError **`).
                parameters.push(format!(
                    "{} *arg{index}",
                    c_type(&crate::abi::c_view(inner, &types))
                ));
            } else {
                let pointee = mutable_scalar_c_type(inner);
                parameters.push(format!("{pointee} *arg{index}"));
            }
            continue;
        }
        let viewed = crate::abi::c_view(ty, &types);
        let ty = viewed.as_ref();
        if let Some(elem) = crate::abi::tensor_view(ty, &types) {
            parameters.push(format!(
                "const tsuzuri_tensor_view_{} *arg{index}",
                elem.name()
            ));
            continue;
        }
        if let Type::Reference(inner, false) = ty
            && crate::abi::zstring(inner, &types)
        {
            parameters.push(format!("const uint16_t *arg{index}"));
            continue;
        }
        if let Type::Reference(inner, false) = ty
            && crate::abi::zutf8string(inner, &types)
        {
            parameters.push(format!("const char *arg{index}"));
            continue;
        }
        if let Type::Reference(inner, false) = ty
            && inner.is_objc_block(&types)
        {
            parameters.push(format!("void *arg{index}"));
            continue;
        }
        let inner = if let Type::Reference(inner, false) = ty {
            inner.as_ref()
        } else {
            ty
        };
        if let Some(buffer) = Buffer::of_export_parameter(inner) {
            parameters.push(format!("const {} *arg{index}_ptr", buffer.c_element()));
            parameters.push(format!("int64_t arg{index}_len"));
        } else if matches!(inner, Type::Record(..)) {
            parameters.push(format!("const {} *arg{index}", record_name(inner, module)));
        } else {
            parameters.push(format!("{} arg{index}", c_type(ty)));
        }
    }
    if parameters.is_empty() {
        "void".into()
    } else {
        parameters.join(", ")
    }
}

/// The result type and `(type, name)` parameters of the `define` of `symbol` in `ir`.
fn defined_signature(ir: &str, symbol: &str) -> Option<(String, Vec<(String, String)>)> {
    ir.lines().find_map(|line| {
        if !line.starts_with("define ") {
            return None;
        }
        let call = super::traps::callable(line, true).filter(|call| call.name == symbol)?;
        let result = line["define ".len()..line.find('@')?].trim().to_owned();
        let parameters = line[call.open + 1..call.close]
            .split(',')
            .map(str::trim)
            .filter(|parameter| !parameter.is_empty())
            .map(|parameter| {
                let mut words = parameter.split_whitespace();
                let ty = words.next().unwrap_or_default().to_owned();
                (ty, words.next_back().unwrap_or_default().to_owned())
            })
            .collect();
        Some((result, parameters))
    })
}

/// `tsuzuri_try_<name>` for every export (E14 Phase 2): the same arguments as `tz_<name>` behind a
/// trap boundary, with the result in `*result` (or the export's own `out`) and status 0, 1 or 2.
pub(super) fn try_wrappers(ir: &str, module: &CheckedModule) -> String {
    let mut output = String::from("\ndeclare i32 @tsuzuri_boundary_run(ptr, ptr, ptr)\n");
    for function in module.functions.iter().filter(|function| function.exported) {
        let name = &function.name;
        let Some((result, parameters)) = defined_signature(ir, &format!("@tz_{name}")) else {
            continue;
        };
        let slot = result != "void";
        let mut fields = vec!["ptr"];
        fields.extend(parameters.iter().map(|(ty, _)| ty.as_str()));
        let frame = format!("{{ {} }}", fields.join(", "));
        let mut signature = vec!["ptr %trap".to_owned()];
        if slot {
            signature.push("ptr %result".to_owned());
        }
        signature.extend(parameters.iter().map(|(ty, value)| format!("{ty} {value}")));
        let _ = write!(
            output,
            "define i32 @tsuzuri_try_{name}({}) nounwind {{\nentry:\n  %frame = alloca {frame}, align 16\n  %slot0 = getelementptr inbounds {frame}, ptr %frame, i32 0, i32 0\n  store ptr {}, ptr %slot0\n",
            signature.join(", "),
            if slot { "%result" } else { "null" }
        );
        for (index, (ty, value)) in parameters.iter().enumerate() {
            let slot = index + 1;
            let _ = writeln!(
                output,
                "  %slot{slot} = getelementptr inbounds {frame}, ptr %frame, i32 0, i32 {slot}\n  store {ty} {value}, ptr %slot{slot}"
            );
        }
        let _ = write!(
            output,
            "  %status = call i32 @tsuzuri_boundary_run(ptr @tz.try.{name}, ptr %frame, ptr %trap)\n  ret i32 %status\n}}\ndefine internal void @tz.try.{name}(ptr %frame) nounwind {{\nentry:\n  %slot0 = getelementptr inbounds {frame}, ptr %frame, i32 0, i32 0\n  %destination = load ptr, ptr %slot0\n"
        );
        let mut arguments = Vec::new();
        for (index, (ty, _)) in parameters.iter().enumerate() {
            let slot = index + 1;
            let _ = writeln!(
                output,
                "  %slot{slot} = getelementptr inbounds {frame}, ptr %frame, i32 0, i32 {slot}\n  %value{slot} = load {ty}, ptr %slot{slot}"
            );
            arguments.push(format!("{ty} %value{slot}"));
        }
        if slot {
            let _ = writeln!(
                output,
                "  %result = call {result} @tz_{name}({})\n  store {result} %result, ptr %destination",
                arguments.join(", ")
            );
        } else {
            let _ = writeln!(output, "  call void @tz_{name}({})", arguments.join(", "));
        }
        output.push_str("  ret void\n}\n");
    }
    output
}

/// The C prototype of `tsuzuri_try_<name>`: the trap record, then the result slot, then the arguments.
pub(super) fn try_prototype(function: &CheckedFunction, module: &CheckedModule) -> String {
    let viewed = crate::abi::c_view(&function.signature.result, &module.types());
    let parameters = c_parameters(function, module);
    let mut list = vec!["tsuzuri_trap_info *trap".to_owned()];
    if !out_result(&viewed) && *viewed != Type::Unit {
        list.push(format!("{} *result", c_type(&viewed)));
    }
    if parameters != "void" {
        list.push(parameters);
    }
    format!(
        "int32_t tsuzuri_try_{}({});",
        function.name,
        list.join(", ")
    )
}

/// Whether a function of the program can call itself again through direct calls. Only such a program
/// can exhaust its stack, so only its native executable carries the overflow report (E14 Phase 3).
/// Closures and other indirect calls are not followed, and runtime helpers are not considered.
pub(super) fn has_recursion(ir: &str) -> bool {
    use std::collections::HashMap;
    let tracked = |name: &str| {
        ["@tz.fn.", "@tz.specialized.", "@tz.apply."]
            .iter()
            .any(|prefix| name.starts_with(prefix))
    };
    let mut ids = HashMap::new();
    for line in ir.lines().filter(|line| line.starts_with("define ")) {
        if let Some(call) = super::traps::callable(line, true).filter(|call| tracked(call.name)) {
            let next = ids.len();
            ids.entry(call.name).or_insert(next);
        }
    }
    let mut edges = vec![Vec::new(); ids.len()];
    let mut current = None;
    for line in ir.lines() {
        if line.starts_with("define ") {
            current =
                super::traps::callable(line, true).and_then(|call| ids.get(call.name).copied());
        } else if line == "}" {
            current = None;
        } else if let Some(from) = current
            && line.contains("call ")
            && let Some(to) =
                super::traps::callable(line, false).and_then(|call| ids.get(call.name))
        {
            edges[from].push(*to);
        }
    }
    // 0: unvisited, 1: on the path being walked, 2: finished.
    let mut state = vec![0u8; edges.len()];
    for start in 0..edges.len() {
        if state[start] != 0 {
            continue;
        }
        state[start] = 1;
        let mut path = vec![(start, 0usize)];
        while let Some(&(node, next)) = path.last() {
            let Some(&to) = edges[node].get(next) else {
                state[node] = 2;
                path.pop();
                continue;
            };
            path.last_mut().unwrap().1 += 1;
            match state[to] {
                1 => return true,
                0 => {
                    state[to] = 1;
                    path.push((to, 0));
                }
                _ => {}
            }
        }
    }
    false
}

const PLAIN_ALLOCATOR: &str = "\ndefine weak ptr @tsuzuri_alloc(i64 %size) nounwind {\nentry:\n  %valid = icmp sge i64 %size, 0\n  br i1 %valid, label %allocate, label %bad\nbad:\n  call void @llvm.trap()\n  unreachable\nallocate:\n  %empty = icmp eq i64 %size, 0\n  %bytes = select i1 %empty, i64 1, i64 %size\n  %value = call ptr @tz.alloc(i64 %bytes)\n  ret ptr %value\n}\ndefine weak void @tsuzuri_free(ptr %value) nounwind {\nentry:\n  call void @tz.free(ptr %value)\n  ret void\n}\n";

pub(super) fn allocator() -> &'static str {
    "\ndefine weak ptr @tsuzuri_alloc(i64 %size) nounwind {\nentry:\n  %valid = icmp sge i64 %size, 0\n  br i1 %valid, label %allocate, label %bad\nbad:\n  call void @llvm.trap()\n  unreachable\nallocate:\n  %empty = icmp eq i64 %size, 0\n  %bytes = select i1 %empty, i64 1, i64 %size\n  %value = call ptr @tz.alloc(i64 %bytes)\n  ret ptr %value\n}\ndefine weak void @tsuzuri_free(ptr %value) nounwind {\nentry:\n  call void @tz.free(ptr %value)\n  ret void\n}\ndefine internal void @tz.abi.take(ptr %value) nounwind alwaysinline {\nentry:\n  ret void\n}\n"
}

pub(super) fn trap_return_allocator() -> &'static str {
    "\ndeclare void @tsuzuri_tracked_release(ptr)\n\
     declare i32 @tsuzuri_tracked_adopt(ptr)\n\
     define weak ptr @tsuzuri_alloc(i64 %size) nounwind {\nentry:\n  %valid = icmp sge i64 %size, 0\n  br i1 %valid, label %allocate, label %bad\nbad:\n  call void @llvm.trap()\n  unreachable\nallocate:\n  %empty = icmp eq i64 %size, 0\n  %bytes = select i1 %empty, i64 1, i64 %size\n  %value = call ptr @tz.alloc(i64 %bytes)\n  ret ptr %value\n}\ndefine weak void @tsuzuri_free(ptr %value) nounwind {\nentry:\n  call void @tsuzuri_tracked_release(ptr %value)\n  ret void\n}\ndefine internal void @tz.abi.take(ptr %value) nounwind {\nentry:\n  %ok = call i32 @tsuzuri_tracked_adopt(ptr %value)\n  %failed = icmp eq i32 %ok, 0\n  br i1 %failed, label %fail, label %done\nfail:\n  call void @llvm.trap()\n  unreachable\ndone:\n  ret void\n}\n"
}

/// The functions a host defines for `--allocator host` (F13).
pub(super) const HOST_ALLOCATOR_PROTOTYPES: &str = "\n/* --allocator host: the host defines these. align is 16 and every size includes a 16-byte header;\n   free and realloc receive the size of the block's allocation. Return null to trap. */\n\
void *tsuzuri_host_alloc(uint64_t size, uint64_t align);\n\
void tsuzuri_host_free(void *ptr, uint64_t size, uint64_t align);\n\
void *tsuzuri_host_realloc(void *ptr, uint64_t old_size, uint64_t new_size, uint64_t align);\n";

/// The statistics of `--allocator counting` (F13 Phase 2). The headers of several such libraries
/// share the struct by its guard alone, so a new shape renames the guard (`llvm.rs` pins the text).
pub(super) const ALLOCATION_STATS_PROTOTYPE: &str = "\n/* --allocator counting: allocations and frees since the start, and the requested bytes\n   that are live now and were live at most. */\n\
#ifndef TSUZURI_ALLOCATION_STATS_DEFINED\n\
#define TSUZURI_ALLOCATION_STATS_DEFINED\n\
typedef struct tsuzuri_allocation_stats {\n    uint64_t allocations;\n    uint64_t frees;\n    uint64_t live_bytes;\n    uint64_t peak_bytes;\n} tsuzuri_allocation_stats;\n\
#endif\n\
void tsuzuri_alloc_stats(tsuzuri_allocation_stats *stats);\n";

pub(super) fn native_allocator() -> String {
    let mut output = PLAIN_ALLOCATOR
        .replace("call ptr @tz.alloc(", "call ptr @tz.abi.alloc(")
        .replace("call void @tz.free(", "call void @tz.abi.free(");
    output.push_str(
                "\n@tsuzuri_trap_hooks = weak hidden global [5 x ptr] zeroinitializer, align 8\n\
                 define internal ptr @tz.abi.alloc(i64 %size) nounwind {\nentry:\n\
                     %slot = getelementptr inbounds [5 x ptr], ptr @tsuzuri_trap_hooks, i32 0, i32 3\n\
                     %allocate = load ptr, ptr %slot\n\
                     %tracked = icmp ne ptr %allocate, null\n\
                     br i1 %tracked, label %boundary, label %ordinary\n\
                 boundary:\n  %tracked_value = call ptr %allocate(i64 %size)\n\
                     %failed = icmp eq ptr %tracked_value, null\n\
                     br i1 %failed, label %fail, label %done\n\
                 fail:\n  call void @llvm.trap()\n  unreachable\n\
                 done:\n  ret ptr %tracked_value\n\
                 ordinary:\n  %value = call ptr @tz.alloc(i64 %size)\n  ret ptr %value\n}\n\
                 define internal void @tz.abi.free(ptr %value) nounwind {\nentry:\n\
                     %slot = getelementptr inbounds [5 x ptr], ptr @tsuzuri_trap_hooks, i32 0, i32 4\n\
                     %release = load ptr, ptr %slot\n\
                     %tracked = icmp ne ptr %release, null\n\
                     br i1 %tracked, label %boundary, label %ordinary\n\
                 boundary:\n  call void %release(ptr %value)\n  ret void\n\
                 ordinary:\n  call void @tz.free(ptr %value)\n  ret void\n}\n\
                 define internal void @tz.abi.take(ptr %value) nounwind {\nentry:\n\
                     %slot = getelementptr inbounds [5 x ptr], ptr @tsuzuri_trap_hooks, i32 0, i32 1\n\
                     %disown = load ptr, ptr %slot\n\
                     %tracked = icmp ne ptr %disown, null\n\
                     br i1 %tracked, label %boundary, label %done\n\
                 boundary:\n  call void %disown(ptr %value)\n  br label %done\n\
                 done:\n  ret void\n}\n",
        );
    output
}

/// What a C-ABI wrapper is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WrapperKind<'a> {
    /// The public `tz_<name>` of an `export def`.
    Export,
    /// An internal `tz.callback.<name>` whose address goes to the host.
    Callback,
    /// M03: an Objective-C method implementation `tz.callback.objc-imp.<class>.<member>`.
    ObjcImp {
        class_runtime: &'a str,
        ivar_runtime: &'a str,
        member_name: &'a str,
        class_main: bool,
        member_params: &'a [Type],
        member_result: &'a Type,
    },
    /// M04: an Objective-C / Apple C Block invoke function `tz.callback.objc-block.<name>`.
    ObjcBlock {
        block_params: &'a [Type],
        block_result: &'a Type,
    },
}

#[allow(clippy::too_many_arguments)]
pub(super) fn wrapper(
    module: &CheckedModule,
    function: &CheckedFunction,
    id: usize,
    kind: WrapperKind<'_>,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
) -> String {
    let mut emitter = FunctionEmitter::new(
        module,
        function,
        id,
        builtins,
        intrinsics,
        globals,
        specializations,
    );
    emitter.current_span = function.span;
    if matches!(
        kind,
        WrapperKind::Callback | WrapperKind::ObjcImp { .. } | WrapperKind::ObjcBlock { .. }
    ) && emitter.globals.guard_callbacks_after_main
    {
        let done = emitter.value("load atomic i32, ptr @tz.main.done acquire, align 4");
        let after = emitter.value(format!("icmp ne i32 {done}, 0"));
        let trap_label = emitter.label();
        let ready_label = emitter.label();
        emitter.branch(&after, &trap_label, &ready_label);
        emitter.begin(&trap_label);
        emitter.instruction("call void @tz.callback.after_main()");
        emitter.instruction("unreachable");
        emitter.begin(&ready_label);
    }
    // M09: the host chooses the thread that calls an export or a callback; a body that uses
    // handles of the main thread runs only there.
    let requires_main = emitter.globals.main_thread.contains(&id)
        || matches!(
            kind,
            WrapperKind::ObjcImp {
                class_main: true,
                ..
            }
        );
    if requires_main {
        emitter.globals.main_thread_checked = true;
        emitter.instruction("call void @tz.main_thread.check()");
    }
    if let WrapperKind::ObjcImp {
        class_runtime,
        ivar_runtime,
        member_name,
        member_params,
        member_result,
        ..
    } = kind
    {
        return objc_callable_body(
            emitter,
            module,
            function,
            ObjcCallableTarget::Imp {
                class_runtime,
                ivar_runtime,
                member_name,
            },
            member_params,
            member_result,
        );
    }
    if let WrapperKind::ObjcBlock {
        block_params,
        block_result,
    } = kind
    {
        return objc_callable_body(
            emitter,
            module,
            function,
            ObjcCallableTarget::Block,
            block_params,
            block_result,
        );
    }
    let result = &function.signature.result;
    let is_callback = matches!(kind, WrapperKind::Callback);
    let types_ctx = module.types();
    let platform = crate::target::current_platform();
    let com_out = is_callback
        .then(|| crate::abi::com_out_result(result, &types_ctx))
        .flatten();
    let cb_by_value_result = is_callback && crate::abi::c_layout_record(result, &types_ctx);
    let cb_result_layout = cb_by_value_result.then(|| emitter.by_value_layout(result));
    let cb_result_class = cb_result_layout.as_ref().map(|layout| {
        byvalue::classify(layout, platform, true)
            .expect("byvalue::validate checked callback by-value records")
    });
    let mut parameters = Vec::new();
    if let (Some(layout), Some(byvalue::ByValue::Memory)) = (&cb_result_layout, &cb_result_class) {
        parameters.push(format!("{} %out", byvalue::ByValue::sret_parameter(layout)));
    } else if !cb_by_value_result && com_out.is_none() && out_result(result) {
        parameters.push("ptr %out".into());
        let (size, align) = if crate::abi::tensor_owned(result, &module.types()).is_some() {
            (32, 8)
        } else if matches!(result, Type::Record(..)) {
            record_layout(result, module)
        } else {
            (16, 8)
        };
        emitter.host_pointer("%out", &size.to_string(), align, false);
    }
    enum CallbackCopyBack {
        Scalar {
            slot: String,
            dest: String,
            c_ty: &'static str,
            align: usize,
            is_bool: bool,
        },
        Record {
            slot: String,
            dest: String,
            ty: Type,
        },
        ScalarBuffer {
            slot: String,
            dest_ptr: String,
            orig_len: String,
            elem_width: usize,
            array_ty: Type,
        },
        RecordBuffer {
            slot: String,
            dest_ptr: String,
            orig_len: String,
            elem_ty: Type,
            c_size: usize,
            array_ty: Type,
        },
        DropSharedArray {
            descriptor: String,
            array_ty: Type,
        },
    }
    let mut copy_backs: Vec<CallbackCopyBack> = Vec::new();
    let mut values = Vec::new();
    // W26 Phase 3: whole-signature System V / AAPCS64 / Win64 by-value classification across all
    // callback parameters (accounting for prior integer/SSE register usage and `sret`).
    let mut cb_by_value_layouts: BTreeMap<usize, byvalue::CLayoutLeaves> = BTreeMap::new();
    let mut cb_by_value_classes: BTreeMap<usize, byvalue::ByValue> = BTreeMap::new();
    if is_callback {
        for (index, ty) in function.signature.parameters.iter().enumerate() {
            if crate::abi::c_layout_record(ty, &types_ctx) {
                cb_by_value_layouts.insert(index, emitter.by_value_layout(ty));
            }
        }
        if !cb_by_value_layouts.is_empty() {
            let mut cb_positions: Vec<byvalue::Position<'_>> = Vec::new();
            let mut record_indices: Vec<usize> = Vec::new();
            for (index, ty) in function.signature.parameters.iter().enumerate() {
                if *ty == Type::Unit {
                    continue;
                }
                if crate::abi::tensor_view(ty, &module.types()).is_some() {
                    cb_positions.push(byvalue::Position::Integer);
                } else if crate::abi::c_layout_array_buffer(ty, &types_ctx).is_some()
                    || matches!(
                        ty,
                        Type::Reference(inner, true)
                            if Buffer::of_extern_mutable(inner, &types_ctx).is_some()
                    )
                    || matches!(
                        ty,
                        Type::Reference(inner, false)
                            if matches!(inner.as_ref(), Type::Array(_))
                                && Buffer::of_extern(inner, &types_ctx).is_some()
                    )
                {
                    cb_positions.push(byvalue::Position::Integer);
                    cb_positions.push(byvalue::Position::Integer);
                } else if let Some(layout) = cb_by_value_layouts.get(&index) {
                    cb_positions.push(byvalue::Position::Record(layout));
                    record_indices.push(index);
                } else if matches!(ty, Type::Binary(32 | 64)) {
                    cb_positions.push(byvalue::Position::Sse);
                } else {
                    cb_positions.push(byvalue::Position::Integer);
                }
            }
            if com_out.is_some() {
                cb_positions.push(byvalue::Position::Integer);
            }
            let classes =
                byvalue::classify_call(&cb_positions, cb_result_layout.as_ref(), platform)
                    .expect("byvalue::validate checked callback by-value records");
            for (index, class) in record_indices.into_iter().zip(classes) {
                cb_by_value_classes.insert(index, class);
            }
        }
    }
    if com_out.is_some() {
        let out_null = emitter.value("icmp eq ptr %com_out, null");
        let null_lbl = emitter.label();
        let ok_lbl = emitter.label();
        emitter.branch(&out_null, &null_lbl, &ok_lbl);
        emitter.begin(&null_lbl);
        // `E_POINTER` (`0x80004003` as signed i32). Check before allocating any copy-in buffers.
        emitter.instruction("ret i32 -2147467261");
        emitter.begin(&ok_lbl);
        emitter.instruction("store ptr null, ptr %com_out, align 8");
    }
    for (index, ty) in function.signature.parameters.iter().enumerate() {
        // A callback over `unit` has no C parameter.
        if *ty == Type::Unit {
            values.push(format!("{} 0", emitter.ty(ty)));
            continue;
        }
        if let Some(elem) = crate::abi::tensor_view(ty, &module.types()) {
            let Type::Reference(inner, false) = ty else {
                unreachable!();
            };
            let arg = format!("%arg{index}");
            parameters.push(format!("ptr {arg}"));
            let slot = emitter.read_host_tensor_view(inner, elem, &arg);
            values.push(format!("ptr {slot}"));
            continue;
        }
        // W26 Phase 3: `@c_layout` array buffers (`ref [R]` and `ref mut [R]`) in callbacks.
        if is_callback
            && let Some((elem_ty, mutable)) = crate::abi::c_layout_array_buffer(ty, &types_ctx)
        {
            let Type::Reference(inner, _) = ty else {
                unreachable!();
            };
            let pointer = format!("%arg{index}_ptr");
            let length = format!("%arg{index}_len");
            parameters.extend([format!("ptr {pointer}"), format!("i64 {length}")]);
            let (c_size, c_align) = record_layout(elem_ty, module);
            let max_len = if c_size == 0 {
                i64::MAX as u64
            } else {
                i64::MAX as u64 / c_size as u64
            };
            let valid = emitter.value(format!("icmp ule i64 {length}, {max_len}"));
            emitter.guard(&valid, TrapKind::AllocationSize);
            let bytes = emitter.value(format!("mul i64 {length}, {c_size}"));
            emitter.host_pointer(&pointer, &bytes, c_align, true);
            let tz_elem_llvm = emitter.ty(elem_ty);
            let tz_stride =
                format!("ptrtoint (ptr getelementptr ({tz_elem_llvm}, ptr null, i32 1) to i64)");
            emitter
                .intrinsics
                .insert("declare { i64, i1 } @llvm.umul.with.overflow.i64(i64, i64)".into());
            let tz_mul = emitter.value(format!(
                "call {{ i64, i1 }} @llvm.umul.with.overflow.i64(i64 {length}, i64 {tz_stride})"
            ));
            let tz_bytes = emitter.value(format!("extractvalue {{ i64, i1 }} {tz_mul}, 0"));
            let tz_ov = emitter.value(format!("extractvalue {{ i64, i1 }} {tz_mul}, 1"));
            let tz_neg = emitter.value(format!("icmp slt i64 {tz_bytes}, 0"));
            let tz_bad = emitter.value(format!("or i1 {tz_ov}, {tz_neg}"));
            let tz_ok = emitter.value(format!("xor i1 {tz_bad}, true"));
            emitter.guard(&tz_ok, TrapKind::AllocationSize);
            let zero_alloc = emitter.value(format!("icmp eq i64 {tz_bytes}, 0"));
            let alloc_bytes =
                emitter.value(format!("select i1 {zero_alloc}, i64 1, i64 {tz_bytes}"));
            let tmp_data = emitter.value(format!("call ptr @tz.alloc(i64 {alloc_bytes})"));
            let idx_slot = emitter.fresh();
            emitter
                .allocas
                .push(format!("{idx_slot} = alloca i64, align 8"));
            emitter.instruction(format!("store i64 0, ptr {idx_slot}, align 8"));
            let cond_lbl = emitter.label();
            let body_lbl = emitter.label();
            let done_lbl = emitter.label();
            emitter.jump(&cond_lbl);
            emitter.begin(&cond_lbl);
            let cur_i = emitter.value(format!("load i64, ptr {idx_slot}, align 8"));
            let more = emitter.value(format!("icmp slt i64 {cur_i}, {length}"));
            emitter.branch(&more, &body_lbl, &done_lbl);
            emitter.begin(&body_lbl);
            let c_off = emitter.value(format!("mul i64 {cur_i}, {c_size}"));
            let c_elem_ptr = emitter.value(format!(
                "getelementptr inbounds i8, ptr {pointer}, i64 {c_off}"
            ));
            let rec_val = emitter.read_host_record(elem_ty, &c_elem_ptr);
            let tz_elem_ptr = emitter.value(format!(
                "getelementptr inbounds {tz_elem_llvm}, ptr {tmp_data}, i64 {cur_i}"
            ));
            emitter.instruction(format!("store {tz_elem_llvm} {rec_val}, ptr {tz_elem_ptr}"));
            let next_i = emitter.value(format!("add i64 {cur_i}, 1"));
            emitter.instruction(format!("store i64 {next_i}, ptr {idx_slot}, align 8"));
            emitter.jump(&cond_lbl);
            emitter.begin(&done_lbl);
            let arr_ty = Type::Array(Box::new(elem_ty.clone()));
            let descriptor = emitter.value(format!(
                "insertvalue %tz.array zeroinitializer, ptr {tmp_data}, 0"
            ));
            let descriptor = emitter.value(format!(
                "insertvalue %tz.array {descriptor}, i64 {length}, 1"
            ));
            if mutable {
                let slot = emitter.spill(inner, &descriptor);
                values.push(format!("ptr {slot}"));
                copy_backs.push(CallbackCopyBack::RecordBuffer {
                    slot,
                    dest_ptr: pointer,
                    orig_len: length,
                    elem_ty: elem_ty.clone(),
                    c_size,
                    array_ty: arr_ty,
                });
            } else {
                values.push(format!("{} {descriptor}", emitter.ty(ty)));
                copy_backs.push(CallbackCopyBack::DropSharedArray {
                    descriptor,
                    array_ty: arr_ty,
                });
            }
            continue;
        }
        // W26 Phase 3: mutable scalar/Complex array buffers (`ref mut [T]`) in callbacks.
        if is_callback
            && let Type::Reference(inner, true) = ty
            && let Some(buffer) = Buffer::of_extern_mutable(inner, &types_ctx)
        {
            let pointer = format!("%arg{index}_ptr");
            let length = format!("%arg{index}_len");
            parameters.extend([format!("ptr {pointer}"), format!("i64 {length}")]);
            let width = buffer.width();
            let valid = emitter.value(format!(
                "icmp ule i64 {length}, {}",
                i64::MAX as u64 / width as u64
            ));
            emitter.guard(&valid, TrapKind::AllocationSize);
            let bytes = emitter.value(format!("mul i64 {length}, {width}"));
            emitter.host_pointer(&pointer, &bytes, buffer.align(), true);
            let zero_alloc = emitter.value(format!("icmp eq i64 {bytes}, 0"));
            let alloc_bytes = emitter.value(format!("select i1 {zero_alloc}, i64 1, i64 {bytes}"));
            let tmp_data = emitter.value(format!("call ptr @tz.alloc(i64 {alloc_bytes})"));
            let copy_lbl = emitter.label();
            let after_copy_lbl = emitter.label();
            let nonzero = emitter.value(format!("icmp ne i64 {bytes}, 0"));
            emitter.branch(&nonzero, &copy_lbl, &after_copy_lbl);
            emitter.begin(&copy_lbl);
            emitter.intrinsics.insert(
                "declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)".into(),
            );
            emitter.instruction(format!(
                "call void @llvm.memcpy.p0.p0.i64(ptr {tmp_data}, ptr {pointer}, i64 {bytes}, i1 false)"
            ));
            emitter.jump(&after_copy_lbl);
            emitter.begin(&after_copy_lbl);
            let descriptor = emitter.value(format!(
                "insertvalue %tz.array zeroinitializer, ptr {tmp_data}, 0"
            ));
            let descriptor = emitter.value(format!(
                "insertvalue %tz.array {descriptor}, i64 {length}, 1"
            ));
            let slot = emitter.spill(inner, &descriptor);
            values.push(format!("ptr {slot}"));
            let arr_ty = match inner.as_ref() {
                Type::ArrayView(el) => Type::Array(el.clone()),
                other => other.clone(),
            };
            copy_backs.push(CallbackCopyBack::ScalarBuffer {
                slot,
                dest_ptr: pointer,
                orig_len: length,
                elem_width: width,
                array_ty: arr_ty,
            });
            continue;
        }
        // W26 Phase 2: mutable `@c_layout` record (`ref mut R`) in callbacks.
        if is_callback
            && let Type::Reference(inner, true) = ty
            && crate::abi::c_layout_record(inner, &types_ctx)
        {
            let arg = format!("%arg{index}");
            parameters.push(format!("ptr {arg}"));
            let (size, align) = record_layout(inner, module);
            emitter.host_pointer(&arg, &size.to_string(), align, false);
            let val = emitter.read_host_record(inner, &arg);
            let slot = emitter.spill(inner, &val);
            values.push(format!("ptr {slot}"));
            copy_backs.push(CallbackCopyBack::Record {
                slot,
                dest: arg,
                ty: (**inner).clone(),
            });
            continue;
        }
        // W26 Phase 1: mutable scalar or `copy` handle (`ref mut T`) in callbacks.
        if is_callback
            && let Type::Reference(inner, true) = ty
            && crate::abi::mutable_extern_scalar(inner)
        {
            let arg = format!("%arg{index}");
            parameters.push(format!("ptr {arg}"));
            let (c_ty, size, align, is_bool, is_handle) = match inner.as_ref() {
                Type::Bool => ("i32", 4usize, 4usize, true, false),
                Type::Integer(8, _) => ("i8", 1, 1, false, false),
                Type::Integer(16, _) => ("i16", 2, 2, false, false),
                Type::Integer(32, _) => ("i32", 4, 4, false, false),
                Type::Integer(64, _) => ("i64", 8, 8, false, false),
                Type::Binary(32) => ("float", 4, 4, false, false),
                Type::Binary(64) => ("double", 8, 8, false, false),
                Type::Handle(..) => ("ptr", 8, 8, false, true),
                _ => unreachable!("validated mutable callback scalar: {inner:?}"),
            };
            emitter.host_pointer(&arg, &size.to_string(), align, false);
            let raw = emitter.value(format!("load {c_ty}, ptr {arg}, align {align}"));
            if is_handle {
                let valid = emitter.value(format!("icmp ne ptr {raw}, null"));
                emitter.guard(&valid, TrapKind::NullHandle);
            }
            let val = if is_bool {
                emitter.value(format!("icmp ne i32 {raw}, 0"))
            } else {
                raw
            };
            let slot = emitter.spill(inner, &val);
            values.push(format!("ptr {slot}"));
            copy_backs.push(CallbackCopyBack::Scalar {
                slot,
                dest: arg,
                c_ty,
                align,
                is_bool,
            });
            continue;
        }
        // W26 Phase 3: by-value `@c_layout` record (`R`) in callbacks (W36 whole-signature ABI classification).
        if is_callback && crate::abi::c_layout_record(ty, &types_ctx) {
            let layout = &cb_by_value_layouts[&index];
            let class = &cb_by_value_classes[&index];
            let rec = if *class == byvalue::ByValue::Memory {
                let pname = format!("%arg{index}");
                let mem_ty = &class.argument_types(layout, platform)[0];
                parameters.push(format!("{mem_ty} {pname}"));
                emitter.read_host_record(ty, &pname)
            } else {
                let arg_tys = class.argument_types(layout, platform);
                let mut parts = Vec::new();
                for (pidx, arg_ty) in arg_tys.iter().enumerate() {
                    let pname = if arg_tys.len() == 1 {
                        format!("%arg{index}")
                    } else {
                        format!("%arg{index}_{pidx}")
                    };
                    let plain = arg_ty.split(" alignstack").next().unwrap_or(arg_ty);
                    parameters.push(format!("{arg_ty} {pname}"));
                    parts.push((plain.to_owned(), pname));
                }
                let slot = emitter.by_value_slot(layout, class);
                emitter.by_value_from_abi(class, &parts, &slot);
                emitter.read_host_record(ty, &slot)
            };
            if function.read_by_default.get(index).copied() == Some(true)
                || facts::promoted_param(ty, module).is_some()
            {
                let spilled = emitter.spill(ty, &rec);
                values.push(format!("ptr {spilled}"));
            } else {
                values.push(format!("{} {rec}", emitter.ty(ty)));
            }
            continue;
        }
        let inner = if let Type::Reference(inner, false) = ty {
            inner.as_ref()
        } else {
            ty
        };
        let shared_buffer = if is_callback {
            matches!(inner, Type::Array(_))
                .then(|| Buffer::of_extern(inner, &types_ctx))
                .flatten()
        } else {
            Buffer::of_export_parameter(inner)
        };
        if let Some(buffer) = shared_buffer {
            let pointer = format!("%arg{index}_ptr");
            let length = format!("%arg{index}_len");
            parameters.extend([format!("ptr {pointer}"), format!("i64 {length}")]);
            let valid = emitter.value(format!(
                "icmp ule i64 {length}, {}",
                i64::MAX as u64 / buffer.width() as u64
            ));
            emitter.guard(&valid, TrapKind::AllocationSize);
            if buffer == Buffer::String {
                let valid = emitter.value(format!("icmp ule i64 {length}, 9007199254740991"));
                emitter.guard(&valid, TrapKind::StringConcatOverflow);
            }
            let bytes = emitter.value(format!("mul i64 {length}, {}", buffer.width()));
            emitter.host_pointer(&pointer, &bytes, buffer.align(), true);
            if buffer == Buffer::Utf8String {
                emitter.validate_host_utf8(&pointer, &length);
            }
            let descriptor = emitter.value(format!(
                "insertvalue {} zeroinitializer, ptr {pointer}, 0",
                emitter.ty(inner)
            ));
            let descriptor = emitter.value(format!(
                "insertvalue {} {descriptor}, i64 {length}, 1",
                emitter.ty(inner)
            ));
            let value = if matches!(inner, Type::Array(_) | Type::Utf8String) {
                descriptor
            } else {
                emitter.spill(inner, &descriptor)
            };
            values.push(format!("{} {value}", emitter.ty(ty)));
        } else if matches!(inner, Type::Record(..)) {
            parameters.push(format!("ptr %arg{index}"));
            let (size, align) = record_layout(inner, module);
            emitter.host_pointer(&format!("%arg{index}"), &size.to_string(), align, false);
            let value = emitter.read_host_record(inner, &format!("%arg{index}"));
            if matches!(ty, Type::Reference(..)) || facts::promoted_param(ty, module).is_some() {
                let slot = emitter.spill(inner, &value);
                values.push(format!("ptr {slot}"));
            } else {
                values.push(format!("{} {value}", emitter.ty(ty)));
            }
        } else if crate::abi::nullable(ty, &module.types()).is_some() {
            parameters.push(format!("ptr %arg{index}"));
            let value = emitter.nullable_from_c(ty, &format!("%arg{index}"));
            values.push(format!("{} {value}", emitter.ty(ty)));
        } else if let Type::Reference(handle, false) = ty
            && matches!(handle.as_ref(), Type::Handle(..))
        {
            // The host passes the handle itself; a borrow needs it in a slot.
            parameters.push(format!("ptr %arg{index}"));
            if !emitter.globals.wasm {
                let valid = emitter.value(format!("icmp ne ptr %arg{index}, null"));
                emitter.guard(&valid, TrapKind::NullHandle);
            }
            let slot = emitter.spill(handle, &format!("%arg{index}"));
            values.push(format!("ptr {slot}"));
        } else {
            parameters.push(format!("{} %arg{index}", abi_type(ty)));
            if !emitter.globals.wasm && matches!(ty, Type::Handle(..)) {
                let valid = emitter.value(format!("icmp ne ptr %arg{index}, null"));
                emitter.guard(&valid, TrapKind::NullHandle);
            }
            let value = emitter.decode_host_scalar(ty, &format!("%arg{index}"));
            values.push(format!("{} {value}", emitter.ty(ty)));
        }
    }
    if com_out.is_some() {
        parameters.push("ptr %com_out".into());
    }
    let symbol = format!(
        "@tz.fn.{}",
        emitter.globals.function_name(emitter.function_id)
    );
    let value = emitter.emit_fastcc_call(emitter.function_id, 0, &symbol, &values, None);
    for back in copy_backs {
        match back {
            CallbackCopyBack::Scalar {
                slot,
                dest,
                c_ty,
                align,
                is_bool,
            } => {
                if is_bool {
                    let updated = emitter.value(format!("load i1, ptr {slot}"));
                    let out_word = emitter.value(format!("zext i1 {updated} to {c_ty}"));
                    emitter.instruction(format!(
                        "store {c_ty} {out_word}, ptr {dest}, align {align}"
                    ));
                } else {
                    let updated = emitter.value(format!("load {c_ty}, ptr {slot}"));
                    emitter
                        .instruction(format!("store {c_ty} {updated}, ptr {dest}, align {align}"));
                }
            }
            CallbackCopyBack::Record { slot, dest, ty } => {
                let updated = emitter.value(format!("load {}, ptr {slot}", emitter.ty(&ty)));
                emitter.write_host_record(&ty, &updated, &dest);
            }
            CallbackCopyBack::ScalarBuffer {
                slot,
                dest_ptr,
                orig_len,
                elem_width,
                array_ty,
            } => {
                let after = emitter.value(format!("load %tz.array, ptr {slot}"));
                let after_data = emitter.value(format!("extractvalue %tz.array {after}, 0"));
                let after_len = emitter.value(format!("extractvalue %tz.array {after}, 1"));
                let shorter = emitter.value(format!("icmp slt i64 {after_len}, {orig_len}"));
                let copy_len = emitter.value(format!(
                    "select i1 {shorter}, i64 {after_len}, i64 {orig_len}"
                ));
                let copy_bytes = emitter.value(format!("mul i64 {copy_len}, {elem_width}"));
                let copy_lbl = emitter.label();
                let done_lbl = emitter.label();
                let nonzero = emitter.value(format!("icmp sgt i64 {copy_bytes}, 0"));
                emitter.branch(&nonzero, &copy_lbl, &done_lbl);
                emitter.begin(&copy_lbl);
                emitter.instruction(format!(
                    "call void @llvm.memcpy.p0.p0.i64(ptr {dest_ptr}, ptr {after_data}, i64 {copy_bytes}, i1 false)"
                ));
                emitter.jump(&done_lbl);
                emitter.begin(&done_lbl);
                emitter.drop_value(&array_ty, &after);
            }
            CallbackCopyBack::RecordBuffer {
                slot,
                dest_ptr,
                orig_len,
                elem_ty,
                c_size,
                array_ty,
            } => {
                let after = emitter.value(format!("load %tz.array, ptr {slot}"));
                let after_data = emitter.value(format!("extractvalue %tz.array {after}, 0"));
                let after_len = emitter.value(format!("extractvalue %tz.array {after}, 1"));
                let shorter = emitter.value(format!("icmp slt i64 {after_len}, {orig_len}"));
                let copy_len = emitter.value(format!(
                    "select i1 {shorter}, i64 {after_len}, i64 {orig_len}"
                ));
                let tz_elem_llvm = emitter.ty(&elem_ty);
                let idx_slot = emitter.fresh();
                emitter
                    .allocas
                    .push(format!("{idx_slot} = alloca i64, align 8"));
                emitter.instruction(format!("store i64 0, ptr {idx_slot}, align 8"));
                let cond_lbl = emitter.label();
                let body_lbl = emitter.label();
                let done_lbl = emitter.label();
                emitter.jump(&cond_lbl);
                emitter.begin(&cond_lbl);
                let cur_i = emitter.value(format!("load i64, ptr {idx_slot}, align 8"));
                let more = emitter.value(format!("icmp slt i64 {cur_i}, {copy_len}"));
                emitter.branch(&more, &body_lbl, &done_lbl);
                emitter.begin(&body_lbl);
                let tz_elem_ptr = emitter.value(format!(
                    "getelementptr inbounds {tz_elem_llvm}, ptr {after_data}, i64 {cur_i}"
                ));
                let rec_val = emitter.value(format!("load {tz_elem_llvm}, ptr {tz_elem_ptr}"));
                let c_off = emitter.value(format!("mul i64 {cur_i}, {c_size}"));
                let c_elem_ptr = emitter.value(format!(
                    "getelementptr inbounds i8, ptr {dest_ptr}, i64 {c_off}"
                ));
                emitter.write_host_record(&elem_ty, &rec_val, &c_elem_ptr);
                let next_i = emitter.value(format!("add i64 {cur_i}, 1"));
                emitter.instruction(format!("store i64 {next_i}, ptr {idx_slot}, align 8"));
                emitter.jump(&cond_lbl);
                emitter.begin(&done_lbl);
                emitter.drop_value(&array_ty, &after);
            }
            CallbackCopyBack::DropSharedArray {
                descriptor,
                array_ty,
            } => {
                emitter.drop_value(&array_ty, &descriptor);
            }
        }
    }
    let result_llvm_ret = if let Some((out_kind, _)) = com_out {
        let Type::Union(union_id, union_args) = result else {
            unreachable!("COM out callback returns Result<..., i32>");
        };
        let ok_case = module.unions[*union_id]
            .cases
            .iter()
            .position(|(name, _)| name == "Ok")
            .expect("Result has Ok");
        let ok_ty = &union_args[0];
        let tag = emitter.tag_value(result, &value);
        let is_ok = emitter.value(format!("icmp eq i32 {tag}, {ok_case}"));
        let ok_lbl = emitter.label();
        let err_lbl = emitter.label();
        emitter.branch(&is_ok, &ok_lbl, &err_lbl);
        emitter.begin(&ok_lbl);
        let ok_payload = emitter.payload_value(result, &value, ok_ty);
        let c_ptr = match out_kind {
            crate::com::ComOutKind::Interface => ok_payload,
            crate::com::ComOutKind::NullableInterface => emitter.nullable_to_c(ok_ty, &ok_payload),
            crate::com::ComOutKind::ZString => unreachable!("ZString out not in callbacks"),
        };
        emitter.instruction(format!("store ptr {c_ptr}, ptr %com_out, align 8"));
        emitter.instruction("ret i32 0");
        emitter.begin(&err_lbl);
        let hr = emitter.payload_value(result, &value, &Type::I32);
        emitter.instruction("store ptr null, ptr %com_out, align 8");
        emitter.instruction(format!("ret i32 {hr}"));
        "i32".to_owned()
    } else if let (Some(layout), Some(class)) = (&cb_result_layout, &cb_result_class) {
        if *class == byvalue::ByValue::Memory {
            emitter.write_host_record(result, &value, "%out");
            emitter.instruction("ret void");
            "void".to_owned()
        } else {
            let slot = emitter.by_value_slot(layout, class);
            emitter.write_host_record(result, &value, &slot);
            let [(ret_ty, ret_val)] = emitter
                .by_value_to_abi(class, true, &slot, layout)
                .try_into()
                .expect("non-Memory result produces one ABI return value");
            emitter.instruction(format!("ret {ret_ty} {ret_val}"));
            ret_ty
        }
    } else {
        if Buffer::of(result).is_some() {
            // The host reads UTF-16 units: the buffer of a Latin-1 string is widened, and the host takes it.
            let value = if *result == Type::String && emitter.globals.strings == StringForm::Compact
            {
                emitter.value(format!(
                    "call %tz.string @tz.string.to_utf16(%tz.string {value})"
                ))
            } else {
                value
            };
            let data = emitter.value(format!("extractvalue {} {value}, 0", emitter.ty(result)));
            let length = emitter.value(format!("extractvalue {} {value}, 1", emitter.ty(result)));
            emitter.instruction(format!("store ptr {data}, ptr %out"));
            let pointer =
                emitter.value("getelementptr inbounds %tz.abi.buffer, ptr %out, i32 0, i32 1");
            emitter.instruction(format!("store i64 {length}, ptr {pointer}"));
            emitter.instruction("ret void");
        } else if crate::abi::tensor_owned(result, &module.types()).is_some() {
            let shape_slot = emitter.field_slot(result, 0);
            let data_slot = emitter.field_slot(result, 1);
            let shape_arr = emitter.value(format!(
                "extractvalue {} {value}, {shape_slot}",
                emitter.ty(result)
            ));
            let data_arr = emitter.value(format!(
                "extractvalue {} {value}, {data_slot}",
                emitter.ty(result)
            ));
            let data_ptr = emitter.value(format!("extractvalue %tz.array {data_arr}, 0"));
            let data_len = emitter.value(format!("extractvalue %tz.array {data_arr}, 1"));
            let shape_ptr = emitter.value(format!("extractvalue %tz.array {shape_arr}, 0"));
            let rank = emitter.value(format!("extractvalue %tz.array {shape_arr}, 1"));
            emitter.instruction(format!("store ptr {data_ptr}, ptr %out, align 8"));
            let len_out = emitter
                .value("getelementptr inbounds { ptr, i64, i64, ptr }, ptr %out, i32 0, i32 1");
            emitter.instruction(format!("store i64 {data_len}, ptr {len_out}, align 8"));
            let rank_out = emitter
                .value("getelementptr inbounds { ptr, i64, i64, ptr }, ptr %out, i32 0, i32 2");
            emitter.instruction(format!("store i64 {rank}, ptr {rank_out}, align 8"));
            let shape_out = emitter
                .value("getelementptr inbounds { ptr, i64, i64, ptr }, ptr %out, i32 0, i32 3");
            emitter.instruction(format!("store ptr {shape_ptr}, ptr {shape_out}, align 8"));
            emitter.instruction("ret void");
        } else if matches!(result, Type::Record(..)) {
            emitter.write_host_record(result, &value, "%out");
            emitter.instruction("ret void");
        } else if *result == Type::Unit {
            emitter.instruction("ret void");
        } else if crate::abi::nullable(result, &module.types()).is_some() {
            let c_ptr = emitter.nullable_to_c(result, &value);
            emitter.instruction(format!("ret ptr {c_ptr}"));
        } else {
            let value = emitter.encode_host_scalar(result, &value);
            emitter.instruction(format!("ret {} {value}", abi_type(result)));
        }
        let viewed_result = crate::abi::c_view(result, &module.types());
        if out_result(&viewed_result) {
            "void".to_owned()
        } else {
            abi_type(&viewed_result)
        }
    };
    let name = match kind {
        WrapperKind::Export => format!("tz_{}", function.name),
        WrapperKind::Callback => format!(
            "tz.callback.{}",
            emitter.globals.function_name(emitter.function_id)
        ),
        WrapperKind::ObjcImp { .. } | WrapperKind::ObjcBlock { .. } => {
            unreachable!("handled above")
        }
    };
    let definition = emitter.auxiliary(&format!(
        "{result_llvm_ret} @{name}({})",
        parameters.join(", ")
    ));
    match kind {
        WrapperKind::Export => definition.replacen("define internal ", "define ", 1),
        WrapperKind::Callback => definition,
        WrapperKind::ObjcImp { .. } | WrapperKind::ObjcBlock { .. } => {
            unreachable!("handled above")
        }
    }
}

enum ObjcCallableTarget<'a> {
    Imp {
        class_runtime: &'a str,
        ivar_runtime: &'a str,
        member_name: &'a str,
    },
    Block,
}

/// M03 / M04: lowers the Objective-C / Apple Block ABI body inside `wrapper` after the shared
/// W12 and M09 entry guards (S1: one shared wrapper implementation).
fn objc_callable_body(
    mut emitter: FunctionEmitter<'_, '_>,
    module: &CheckedModule,
    function: &CheckedFunction,
    target: ObjcCallableTarget<'_>,
    explicit_params: &[Type],
    callable_result: &Type,
) -> String {
    let types = module.types();
    let platform = crate::target::current_platform();
    let by_value_result = crate::abi::c_layout_record(callable_result, &types);
    let result_layout = by_value_result.then(|| emitter.by_value_layout(callable_result));
    let result_class = result_layout.as_ref().map(|layout| {
        byvalue::classify(layout, platform, true)
            .expect("byvalue::validate checked exported Objective-C member records")
    });
    let mut parameters = Vec::new();
    if let (Some(layout), Some(byvalue::ByValue::Memory)) = (&result_layout, &result_class) {
        parameters.push(format!("{} %out", byvalue::ByValue::sret_parameter(layout)));
    }
    let (mut values, prefix_len, name) = match target {
        ObjcCallableTarget::Imp {
            class_runtime,
            ivar_runtime,
            member_name,
        } => {
            parameters.push("ptr %self".into());
            parameters.push("ptr %cmd".into());
            let Type::Reference(self_handle, false) = &function.signature.parameters[0] else {
                unreachable!("IMP first parameter is ref Class")
            };
            let self_slot = emitter.spill(self_handle, "%self");
            let offset = emitter.value(format!(
                "load i64, ptr @tz.objc.ivar.{ivar_runtime}, align 8"
            ));
            let ivar_ptr = emitter.value(format!(
                "getelementptr inbounds i8, ptr %self, i64 {offset}"
            ));
            let token = emitter.value(format!(
                "load atomic i64, ptr {ivar_ptr} monotonic, align 8"
            ));
            (
                vec![format!("ptr {self_slot}"), format!("i64 {token}")],
                2usize,
                format!("tz.callback.objc-imp.{class_runtime}.{member_name}"),
            )
        }
        ObjcCallableTarget::Block => {
            parameters.push("ptr %block".into());
            let slot = emitter.value("getelementptr inbounds i8, ptr %block, i64 32");
            let token = emitter.value(format!("load i64, ptr {slot}, align 8"));
            (
                vec![format!("i64 {token}")],
                1usize,
                format!(
                    "tz.callback.objc-block.{}",
                    emitter.globals.function_name(emitter.function_id)
                ),
            )
        }
    };
    let mut copy_backs: Vec<(String, String, &'static str, usize, bool)> = Vec::new();
    let effective_params: &[Type] = if explicit_params.is_empty() {
        &[]
    } else if matches!(explicit_params, [Type::Unit]) {
        // An explicit `unit` parameter (`def f :: i64 -> unit -> R`) adds no C Block/IMP argument,
        // while still passing `i8 0` when the Tsuzuri target declares that trailing `unit` parameter.
        if function.signature.parameters.len() > prefix_len {
            if function.read_by_default.get(prefix_len).copied() == Some(true) {
                let spilled = emitter.spill(&Type::Unit, "0");
                values.push(format!("ptr {spilled}"));
            } else {
                values.push("i8 0".into());
            }
        }
        &[]
    } else {
        explicit_params
    };

    for (index, ty) in effective_params.iter().enumerate() {
        let param_read_borrowed =
            function.read_by_default.get(prefix_len + index).copied() == Some(true);
        if crate::abi::c_layout_record(ty, &types) {
            let layout = emitter.by_value_layout(ty);
            let class = byvalue::classify(&layout, platform, false)
                .expect("byvalue::validate checked exported Objective-C member records");
            let rec = if class == byvalue::ByValue::Memory {
                let pname = format!("%arg{index}");
                parameters.push(format!("ptr {pname}"));
                emitter.read_host_record(ty, &pname)
            } else {
                let arg_tys = class.argument_types(&layout, platform);
                let mut parts = Vec::new();
                for (pidx, arg_ty) in arg_tys.iter().enumerate() {
                    let pname = if arg_tys.len() == 1 {
                        format!("%arg{index}")
                    } else {
                        format!("%arg{index}_{pidx}")
                    };
                    let plain = arg_ty.split(" alignstack").next().unwrap_or(arg_ty);
                    parameters.push(format!("{arg_ty} {pname}"));
                    parts.push((plain.to_owned(), pname));
                }
                let slot = emitter.by_value_slot(&layout, &class);
                emitter.by_value_from_abi(&class, &parts, &slot);
                emitter.read_host_record(ty, &slot)
            };
            if param_read_borrowed || facts::promoted_param(ty, module).is_some() {
                let spilled = emitter.spill(ty, &rec);
                values.push(format!("ptr {spilled}"));
            } else {
                values.push(format!("{} {rec}", emitter.ty(ty)));
            }
            continue;
        }
        let pname = format!("%arg{index}");
        if let Type::Reference(inner, true) = ty {
            parameters.push(format!("ptr {pname}"));
            let (c_ty, size, align, is_bool) = match inner.as_ref() {
                Type::Bool => ("i8", 1usize, 1usize, true),
                Type::Integer(8, _) => ("i8", 1, 1, false),
                Type::Integer(16, _) => ("i16", 2, 2, false),
                Type::Integer(32, _) => ("i32", 4, 4, false),
                Type::Integer(64, _) => ("i64", 8, 8, false),
                Type::Binary(32) => ("float", 4, 4, false),
                Type::Binary(64) => ("double", 8, 8, false),
                _ => unreachable!("validated mutable IMP scalar: {inner:?}"),
            };
            emitter.host_pointer(&pname, &size.to_string(), align, false);
            let raw = emitter.value(format!("load {c_ty}, ptr {pname}, align {align}"));
            let val = if is_bool {
                emitter.value(format!("icmp ne i8 {raw}, 0"))
            } else {
                raw
            };
            let slot = emitter.spill(inner, &val);
            values.push(format!("ptr {slot}"));
            copy_backs.push((slot, pname, c_ty, align, is_bool));
            continue;
        }
        if crate::abi::nullable(ty, &types).is_some() {
            parameters.push(format!("ptr {pname}"));
            let val = emitter.nullable_from_c(ty, &pname);
            if param_read_borrowed {
                let spilled = emitter.spill(ty, &val);
                values.push(format!("ptr {spilled}"));
            } else {
                values.push(format!("{} {val}", emitter.ty(ty)));
            }
            continue;
        }
        if let Type::Reference(handle, false) = ty
            && matches!(handle.as_ref(), Type::Handle(..))
        {
            parameters.push(format!("ptr {pname}"));
            let valid = emitter.value(format!("icmp ne ptr {pname}, null"));
            emitter.guard(&valid, TrapKind::NullHandle);
            let slot = emitter.spill(handle, &pname);
            values.push(format!("ptr {slot}"));
            continue;
        }
        if let Type::Reference(block_ty, false) = ty
            && block_ty.is_objc_block(&types)
        {
            parameters.push(format!("ptr {pname}"));
            let valid = emitter.value(format!("icmp ne ptr {pname}, null"));
            emitter.guard(&valid, TrapKind::NullHandle);
            let word = emitter.value(format!("ptrtoint ptr {pname} to i64"));
            let rec_llvm = emitter.ty(block_ty);
            let rec = emitter.value(format!(
                "insertvalue {rec_llvm} zeroinitializer, i64 {word}, 0"
            ));
            let slot = emitter.spill(block_ty, &rec);
            values.push(format!("ptr {slot}"));
            continue;
        }
        if let Some(ext) = objc::small_scalar_extension(ty) {
            let llvm_ty = emitter.ty(ty);
            parameters.push(format!("{llvm_ty} {ext} {pname}"));
            values.push(format!("{llvm_ty} {pname}"));
            continue;
        }
        let llvm_ty = abi_type(ty);
        parameters.push(format!("{llvm_ty} {pname}"));
        if matches!(ty, Type::Handle(..)) && !ty.is_objc_runtime_handle() {
            let valid = emitter.value(format!("icmp ne ptr {pname}, null"));
            emitter.guard(&valid, TrapKind::NullHandle);
        }
        values.push(format!("{} {pname}", emitter.ty(ty)));
    }

    let symbol = format!(
        "@tz.fn.{}",
        emitter.globals.function_name(emitter.function_id)
    );
    let value = emitter.emit_fastcc_call(emitter.function_id, 0, &symbol, &values, None);

    for (slot, dest, c_ty, align, is_bool) in copy_backs {
        if is_bool {
            let updated = emitter.value(format!("load i1, ptr {slot}"));
            let out_byte = emitter.value(format!("zext i1 {updated} to i8"));
            emitter.instruction(format!("store i8 {out_byte}, ptr {dest}, align 1"));
        } else {
            let updated = emitter.value(format!("load {c_ty}, ptr {slot}"));
            emitter.instruction(format!("store {c_ty} {updated}, ptr {dest}, align {align}"));
        }
    }

    let ret_llvm = if *callable_result == Type::Unit {
        emitter.instruction("ret void");
        String::from("void")
    } else if let (Some(layout), Some(class)) = (&result_layout, &result_class) {
        if *class == byvalue::ByValue::Memory {
            emitter.write_host_record(callable_result, &value, "%out");
            emitter.instruction("ret void");
            String::from("void")
        } else {
            let slot = emitter.by_value_slot(layout, class);
            emitter.write_host_record(callable_result, &value, &slot);
            let [(ret_ty, ret_val)] = emitter
                .by_value_to_abi(class, true, &slot, layout)
                .try_into()
                .expect("non-Memory result produces one ABI return value");
            emitter.instruction(format!("ret {ret_ty} {ret_val}"));
            ret_ty
        }
    } else if crate::abi::objc_object_result(callable_result, &types) {
        let raw = if crate::abi::nullable(callable_result, &types).is_some() {
            emitter.nullable_to_c(callable_result, &value)
        } else {
            value
        };
        emitter
            .globals
            .objc
            .use_runtime("objc_autoreleaseReturnValue");
        let autoreleased =
            emitter.value(format!("call ptr @objc_autoreleaseReturnValue(ptr {raw})"));
        emitter.instruction(format!("ret ptr {autoreleased}"));
        String::from("ptr")
    } else if let Some(ext) = objc::small_scalar_extension(callable_result) {
        let llvm_ty = emitter.ty(callable_result);
        emitter.instruction(format!("ret {llvm_ty} {value}"));
        format!("{ext} {llvm_ty}")
    } else if crate::abi::nullable(callable_result, &types).is_some() {
        let c_ptr = emitter.nullable_to_c(callable_result, &value);
        emitter.instruction(format!("ret ptr {c_ptr}"));
        String::from("ptr")
    } else {
        let llvm_ty = abi_type(callable_result);
        emitter.instruction(format!("ret {llvm_ty} {value}"));
        llvm_ty
    };

    emitter.auxiliary(&format!("{ret_llvm} @{name}({})", parameters.join(", ")))
}

pub(crate) fn record_layout(ty: &Type, module: &CheckedModule) -> (usize, usize) {
    if let Some((_, size, align)) = c_layout_fields(ty, module) {
        return (size, align);
    }
    if let Type::FixedArray(element, _) = ty {
        let (size, alignment) = record_layout(element, module);
        return (size * fixed_length(ty), alignment);
    }
    let Type::Record(id, arguments) = ty else {
        return match ty {
            Type::Integer(64, _) | Type::Binary(64) => (8, 8),
            _ => (4, 4),
        };
    };
    let mut size = 0usize;
    let mut alignment = 1;
    for field in module.types().record_fields(*id, arguments) {
        let (field_size, field_alignment) = record_layout(&field, module);
        size = size.div_ceil(field_alignment) * field_alignment + field_size;
        alignment = alignment.max(field_alignment);
    }
    (size.max(1).div_ceil(alignment) * alignment, alignment)
}

impl FunctionEmitter<'_, '_> {
    pub(super) fn host_pointer(
        &mut self,
        pointer: &str,
        bytes: &str,
        alignment: usize,
        empty_null: bool,
    ) {
        let nonnull = self.value(format!("icmp ne ptr {pointer}, null"));
        let valid = if empty_null {
            let empty = self.value(format!("icmp eq i64 {bytes}, 0"));
            self.value(format!("or i1 {nonnull}, {empty}"))
        } else {
            nonnull
        };
        self.guard(&valid, TrapKind::BoundsCheck);
        let address = self.value(format!("ptrtoint ptr {pointer} to i64"));
        if alignment > 1 {
            let low = self.value(format!("and i64 {address}, {}", alignment - 1));
            let aligned = self.value(format!("icmp eq i64 {low}, 0"));
            self.guard(&aligned, TrapKind::BoundsCheck);
        }
        if self.globals.wasm {
            let pages = if self.globals.memory64 {
                self.value("call i64 @llvm.wasm.memory.size.i64(i32 0)")
            } else {
                let pages = self.value("call i32 @llvm.wasm.memory.size.i32(i32 0)");
                self.value(format!("zext i32 {pages} to i64"))
            };
            let memory = self.value(format!("shl i64 {pages}, 16"));
            let fits = self.value(format!("icmp ule i64 {address}, {memory}"));
            self.guard(&fits, TrapKind::BoundsCheck);
            let available = self.value(format!("sub i64 {memory}, {address}"));
            let fits = self.value(format!("icmp ule i64 {bytes}, {available}"));
            self.guard(&fits, TrapKind::BoundsCheck);
        }
    }

    pub(super) fn validate_host_utf8(&mut self, pointer: &str, length: &str) {
        let valid = self.value(format!(
            "call i1 @tz.string.validate_utf8(ptr {pointer}, i64 {length})"
        ));
        self.guard(&valid, TrapKind::Encoding);
    }

    /// NC14: validates a C `tsuzuri_tensor_view_<t>` descriptor with the exact overflow-safe bounds
    /// check of `Tensor.strided` (NC02) and materializes a borrowed `Tensor.View<T>` stack slot
    /// without copying elements or shape/stride metadata.
    pub(super) fn read_host_tensor_view(
        &mut self,
        view_ty: &Type,
        elem: crate::abi::TensorElement,
        desc_ptr: &str,
    ) -> String {
        const DESC: &str = "{ ptr, i64, i64, i64, ptr, ptr }";
        self.host_pointer(desc_ptr, "48", 8, false);
        let data = self.value(format!("load ptr, ptr {desc_ptr}, align 8"));
        let data_len_ptr = self.value(format!(
            "getelementptr inbounds {DESC}, ptr {desc_ptr}, i32 0, i32 1"
        ));
        let data_len = self.value(format!("load i64, ptr {data_len_ptr}, align 8"));
        let offset_ptr = self.value(format!(
            "getelementptr inbounds {DESC}, ptr {desc_ptr}, i32 0, i32 2"
        ));
        let offset = self.value(format!("load i64, ptr {offset_ptr}, align 8"));
        let rank_ptr = self.value(format!(
            "getelementptr inbounds {DESC}, ptr {desc_ptr}, i32 0, i32 3"
        ));
        let rank = self.value(format!("load i64, ptr {rank_ptr}, align 8"));
        let shape_field = self.value(format!(
            "getelementptr inbounds {DESC}, ptr {desc_ptr}, i32 0, i32 4"
        ));
        let shape_ptr = self.value(format!("load ptr, ptr {shape_field}, align 8"));
        let strides_field = self.value(format!(
            "getelementptr inbounds {DESC}, ptr {desc_ptr}, i32 0, i32 5"
        ));
        let strides_ptr = self.value(format!("load ptr, ptr {strides_field}, align 8"));

        let rank_ok = self.value(format!("icmp ule i64 {rank}, 64"));
        self.guard(&rank_ok, TrapKind::BoundsCheck);
        let max_elems = i64::MAX as u64 / elem.width() as u64;
        let len_ok = self.value(format!("icmp ule i64 {data_len}, {max_elems}"));
        self.guard(&len_ok, TrapKind::BoundsCheck);

        let rank_bytes = self.value(format!("mul i64 {rank}, 8"));
        self.host_pointer(&shape_ptr, &rank_bytes, 8, true);
        self.host_pointer(&strides_ptr, &rank_bytes, 8, true);

        self.intrinsics
            .insert("declare { i64, i1 } @llvm.smul.with.overflow.i64(i64, i64)".into());
        self.intrinsics
            .insert("declare { i64, i1 } @llvm.sadd.with.overflow.i64(i64, i64)".into());

        let i64_ty = Type::Integer(64, true);
        let empty_slot = self.slot(&Type::Bool);
        let count_slot = self.slot(&i64_ty);
        let idx_slot = self.slot(&i64_ty);
        let min_slot = self.slot(&i64_ty);
        let max_slot = self.slot(&i64_ty);
        self.instruction(format!("store i1 0, ptr {empty_slot}"));
        self.instruction(format!("store i64 1, ptr {count_slot}"));
        self.instruction(format!("store i64 0, ptr {idx_slot}"));

        let vol_cond = self.label();
        let vol_body = self.label();
        let vol_zero = self.label();
        let vol_nonzero = self.label();
        let vol_next = self.label();
        let vol_done = self.label();
        self.jump(&vol_cond);
        self.begin(&vol_cond);
        let d = self.value(format!("load i64, ptr {idx_slot}"));
        let more = self.value(format!("icmp slt i64 {d}, {rank}"));
        self.branch(&more, &vol_body, &vol_done);
        self.begin(&vol_body);
        let ext_ptr = self.value(format!(
            "getelementptr inbounds i64, ptr {shape_ptr}, i64 {d}"
        ));
        let ext = self.value(format!("load i64, ptr {ext_ptr}, align 8"));
        let ext_nonneg = self.value(format!("icmp sge i64 {ext}, 0"));
        self.guard(&ext_nonneg, TrapKind::BoundsCheck);
        let ext_is_zero = self.value(format!("icmp eq i64 {ext}, 0"));
        self.branch(&ext_is_zero, &vol_zero, &vol_nonzero);
        self.begin(&vol_zero);
        self.instruction(format!("store i1 1, ptr {empty_slot}"));
        self.jump(&vol_next);
        self.begin(&vol_nonzero);
        let cur_count = self.value(format!("load i64, ptr {count_slot}"));
        let prod_pair = self.value(format!(
            "call {{ i64, i1 }} @llvm.smul.with.overflow.i64(i64 {cur_count}, i64 {ext})"
        ));
        let next_count = self.value(format!("extractvalue {{ i64, i1 }} {prod_pair}, 0"));
        let prod_ovf = self.value(format!("extractvalue {{ i64, i1 }} {prod_pair}, 1"));
        let prod_ok = self.value(format!("xor i1 {prod_ovf}, 1"));
        self.guard(&prod_ok, TrapKind::BoundsCheck);
        self.instruction(format!("store i64 {next_count}, ptr {count_slot}"));
        self.jump(&vol_next);
        self.begin(&vol_next);
        let d_inc = self.value(format!("add i64 {d}, 1"));
        self.instruction(format!("store i64 {d_inc}, ptr {idx_slot}"));
        self.jump(&vol_cond);

        self.begin(&vol_done);
        let is_empty = self.value(format!("load i1, ptr {empty_slot}"));
        let empty_lbl = self.label();
        let nonempty_lbl = self.label();
        let ready_lbl = self.label();
        self.branch(&is_empty, &empty_lbl, &nonempty_lbl);

        self.begin(&empty_lbl);
        let empty_off_ok = self.value(format!("icmp sge i64 {offset}, 0"));
        self.guard(&empty_off_ok, TrapKind::BoundsCheck);
        let empty_bytes = self.value(format!("mul i64 {data_len}, {}", elem.width()));
        self.host_pointer(&data, &empty_bytes, elem.align(), true);
        self.jump(&ready_lbl);

        self.begin(&nonempty_lbl);
        let nonempty_bytes = self.value(format!("mul i64 {data_len}, {}", elem.width()));
        let has_elems = self.value(format!("icmp sgt i64 {data_len}, 0"));
        self.guard(&has_elems, TrapKind::BoundsCheck);
        self.host_pointer(&data, &nonempty_bytes, elem.align(), false);
        let off_in_range = self.value(format!("icmp ult i64 {offset}, {data_len}"));
        self.guard(&off_in_range, TrapKind::BoundsCheck);
        self.instruction(format!("store i64 {offset}, ptr {min_slot}"));
        self.instruction(format!("store i64 {offset}, ptr {max_slot}"));
        self.instruction(format!("store i64 0, ptr {idx_slot}"));

        let bnd_cond = self.label();
        let bnd_body = self.label();
        let bnd_done = self.label();
        self.jump(&bnd_cond);
        self.begin(&bnd_cond);
        let axis = self.value(format!("load i64, ptr {idx_slot}"));
        let bnd_more = self.value(format!("icmp slt i64 {axis}, {rank}"));
        self.branch(&bnd_more, &bnd_body, &bnd_done);
        self.begin(&bnd_body);
        let s_ptr = self.value(format!(
            "getelementptr inbounds i64, ptr {shape_ptr}, i64 {axis}"
        ));
        let s_val = self.value(format!("load i64, ptr {s_ptr}, align 8"));
        let st_ptr = self.value(format!(
            "getelementptr inbounds i64, ptr {strides_ptr}, i64 {axis}"
        ));
        let st_val = self.value(format!("load i64, ptr {st_ptr}, align 8"));
        let span = self.value(format!("sub i64 {s_val}, 1"));
        let delta_pair = self.value(format!(
            "call {{ i64, i1 }} @llvm.smul.with.overflow.i64(i64 {span}, i64 {st_val})"
        ));
        let delta = self.value(format!("extractvalue {{ i64, i1 }} {delta_pair}, 0"));
        let delta_ovf = self.value(format!("extractvalue {{ i64, i1 }} {delta_pair}, 1"));
        let delta_ok = self.value(format!("xor i1 {delta_ovf}, 1"));
        self.guard(&delta_ok, TrapKind::BoundsCheck);
        let cur_min = self.value(format!("load i64, ptr {min_slot}"));
        let cur_max = self.value(format!("load i64, ptr {max_slot}"));
        let is_neg = self.value(format!("icmp slt i64 {delta}, 0"));
        let base_bound = self.value(format!("select i1 {is_neg}, i64 {cur_min}, i64 {cur_max}"));
        let sum_pair = self.value(format!(
            "call {{ i64, i1 }} @llvm.sadd.with.overflow.i64(i64 {base_bound}, i64 {delta})"
        ));
        let sum_val = self.value(format!("extractvalue {{ i64, i1 }} {sum_pair}, 0"));
        let sum_ovf = self.value(format!("extractvalue {{ i64, i1 }} {sum_pair}, 1"));
        let sum_ok = self.value(format!("xor i1 {sum_ovf}, 1"));
        self.guard(&sum_ok, TrapKind::BoundsCheck);
        let next_min = self.value(format!("select i1 {is_neg}, i64 {sum_val}, i64 {cur_min}"));
        let next_max = self.value(format!("select i1 {is_neg}, i64 {cur_max}, i64 {sum_val}"));
        self.instruction(format!("store i64 {next_min}, ptr {min_slot}"));
        self.instruction(format!("store i64 {next_max}, ptr {max_slot}"));
        let axis_next = self.value(format!("add i64 {axis}, 1"));
        self.instruction(format!("store i64 {axis_next}, ptr {idx_slot}"));
        self.jump(&bnd_cond);

        self.begin(&bnd_done);
        let final_min = self.value(format!("load i64, ptr {min_slot}"));
        let final_max = self.value(format!("load i64, ptr {max_slot}"));
        let min_ok = self.value(format!("icmp sge i64 {final_min}, 0"));
        let max_ok = self.value(format!("icmp slt i64 {final_max}, {data_len}"));
        let bounds_ok = self.value(format!("and i1 {min_ok}, {max_ok}"));
        self.guard(&bounds_ok, TrapKind::BoundsCheck);

        if elem == crate::abi::TensorElement::Bool {
            self.instruction(format!("store i64 0, ptr {idx_slot}"));
            let bool_cond = self.label();
            let bool_body = self.label();
            let bool_done = self.label();
            self.jump(&bool_cond);
            self.begin(&bool_cond);
            let bi = self.value(format!("load i64, ptr {idx_slot}"));
            let b_more = self.value(format!("icmp slt i64 {bi}, {data_len}"));
            self.branch(&b_more, &bool_body, &bool_done);
            self.begin(&bool_body);
            let bp = self.value(format!("getelementptr inbounds i8, ptr {data}, i64 {bi}"));
            let bv = self.value(format!("load i8, ptr {bp}, align 1"));
            let b_valid = self.value(format!("icmp ule i8 {bv}, 1"));
            self.guard(&b_valid, TrapKind::BoundsCheck);
            let bi_next = self.value(format!("add i64 {bi}, 1"));
            self.instruction(format!("store i64 {bi_next}, ptr {idx_slot}"));
            self.jump(&bool_cond);
            self.begin(&bool_done);
        }
        self.jump(&ready_lbl);

        self.begin(&ready_lbl);
        let data_arr0 = self.value(format!(
            "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
        ));
        let data_arr = self.value(format!(
            "insertvalue %tz.array {data_arr0}, i64 {data_len}, 1"
        ));
        let shape_arr0 = self.value(format!(
            "insertvalue %tz.array zeroinitializer, ptr {shape_ptr}, 0"
        ));
        let shape_arr = self.value(format!("insertvalue %tz.array {shape_arr0}, i64 {rank}, 1"));
        let strides_arr0 = self.value(format!(
            "insertvalue %tz.array zeroinitializer, ptr {strides_ptr}, 0"
        ));
        let strides_arr = self.value(format!(
            "insertvalue %tz.array {strides_arr0}, i64 {rank}, 1"
        ));
        let vty = self.ty(view_ty);
        let s0 = self.field_slot(view_ty, 0);
        let s1 = self.field_slot(view_ty, 1);
        let s2 = self.field_slot(view_ty, 2);
        let s3 = self.field_slot(view_ty, 3);
        let v0 = self.value(format!(
            "insertvalue {vty} zeroinitializer, %tz.array {data_arr}, {s0}"
        ));
        let v1 = self.value(format!("insertvalue {vty} {v0}, i64 {offset}, {s1}"));
        let v2 = self.value(format!(
            "insertvalue {vty} {v1}, %tz.array {shape_arr}, {s2}"
        ));
        let v3 = self.value(format!(
            "insertvalue {vty} {v2}, %tz.array {strides_arr}, {s3}"
        ));
        self.spill(view_ty, &v3)
    }

    /// W15: lowers a `Maybe<H>` / `Maybe<ref H>` / `Maybe<ref R>` SSA value to a C `ptr` (`None` -> `null`).
    pub(crate) fn nullable_to_c(&mut self, ty: &Type, value: &str) -> String {
        let types = self.module.types();
        match crate::abi::nullable(ty, &types).expect("checked nullable ABI type") {
            crate::abi::Nullable::Handle(_) => {
                if self.union_layout(ty).is_bare_null_pointer_niche() {
                    return value.to_owned();
                }
                let Type::Union(id, _) = ty else {
                    unreachable!()
                };
                let some_case = self.module.unions[*id]
                    .cases
                    .iter()
                    .position(|(name, payload)| name == "Some" && payload.is_some())
                    .expect("std::Maybe has Some");
                let tag = self.tag_value(ty, value);
                let is_some = self.value(format!("icmp eq i32 {tag}, {some_case}"));
                let slot = self.spill(ty, value);
                let payload_ptr = self.payload_pointer(ty, &slot);
                let handle = self.value(format!("load ptr, ptr {payload_ptr}"));
                self.value(format!("select i1 {is_some}, ptr {handle}, ptr null"))
            }
            crate::abi::Nullable::BorrowedHandle(_) => {
                let null_slot = self.fresh();
                self.allocas
                    .push(format!("{null_slot} = alloca ptr, align 8"));
                self.instruction(format!("store ptr null, ptr {null_slot}"));
                let is_null = self.value(format!("icmp eq ptr {value}, null"));
                let safe_slot =
                    self.value(format!("select i1 {is_null}, ptr {null_slot}, ptr {value}"));
                self.value(format!("load ptr, ptr {safe_slot}"))
            }
            crate::abi::Nullable::BorrowedZString(zstr)
            | crate::abi::Nullable::BorrowedZUtf8String(zstr) => {
                let nonnull = self.value(format!("icmp ne ptr {value}, null"));
                let from_none = self.block.clone();
                let some_block = self.label();
                let done_block = self.label();
                self.branch(&nonnull, &some_block, &done_block);
                self.begin(&some_block);
                let rec = self.value(format!("load {}, ptr {value}", self.ty(zstr)));
                let arr = self.value(format!("extractvalue {} {rec}, 0", self.ty(zstr)));
                let data = self.value(format!("extractvalue %tz.array {arr}, 0"));
                let from_some = self.block.clone();
                self.jump(&done_block);
                self.begin(&done_block);
                self.value(format!(
                    "phi ptr [ null, %{from_none} ], [ {data}, %{from_some} ]"
                ))
            }
            crate::abi::Nullable::OwnedZUtf8String(_) | crate::abi::Nullable::OwnedBlock(_) => {
                unreachable!("Maybe<ZUtf8String> and Maybe<ObjC.Block> are only extern results")
            }
            crate::abi::Nullable::BorrowedBlock(block_ty) => {
                let nonnull = self.value(format!("icmp ne ptr {value}, null"));
                let from_none = self.block.clone();
                let some_block = self.label();
                let done_block = self.label();
                self.branch(&nonnull, &some_block, &done_block);
                self.begin(&some_block);
                let rec = self.value(format!("load {}, ptr {value}", self.ty(block_ty)));
                let word = self.value(format!("extractvalue {} {rec}, 0", self.ty(block_ty)));
                let ptr = self.value(format!("inttoptr i64 {word} to ptr"));
                let from_some = self.block.clone();
                self.jump(&done_block);
                self.begin(&done_block);
                self.value(format!(
                    "phi ptr [ null, %{from_none} ], [ {ptr}, %{from_some} ]"
                ))
            }
            crate::abi::Nullable::BorrowedRecord(record) => {
                let slot = self.host_result_slot(record);
                let nonnull = self.value(format!("icmp ne ptr {value}, null"));
                let from_none = self.block.clone();
                let copy_block = self.label();
                let done_block = self.label();
                self.branch(&nonnull, &copy_block, &done_block);
                self.begin(&copy_block);
                let loaded = self.value(format!("load {}, ptr {value}", self.ty(record)));
                self.write_host_record(record, &loaded, &slot);
                let from_some = self.block.clone();
                self.jump(&done_block);
                self.begin(&done_block);
                self.value(format!(
                    "phi ptr [ null, %{from_none} ], [ {slot}, %{from_some} ]"
                ))
            }
        }
    }

    /// W15: decodes a C `ptr` (`null` -> `None`) into a `Maybe<H>` or `Maybe<ref H>` SSA value.
    pub(crate) fn nullable_from_c(&mut self, ty: &Type, pointer: &str) -> String {
        let types = self.module.types();
        match crate::abi::nullable(ty, &types).expect("checked nullable ABI type") {
            crate::abi::Nullable::Handle(_) => {
                if self.union_layout(ty).is_bare_null_pointer_niche() {
                    return pointer.to_owned();
                }
                let Type::Union(id, _) = ty else {
                    unreachable!()
                };
                let some_case = self.module.unions[*id]
                    .cases
                    .iter()
                    .position(|(name, payload)| name == "Some" && payload.is_some())
                    .expect("std::Maybe has Some");
                let is_null = self.value(format!("icmp eq ptr {pointer}, null"));
                let none_val = self.nullary_value(ty, "None");
                let some_val =
                    self.construct_value(ty, some_case, Some((pointer.to_owned(), "ptr".into())));
                let llvm = self.ty(ty);
                self.value(format!(
                    "select i1 {is_null}, {llvm} {none_val}, {llvm} {some_val}"
                ))
            }
            crate::abi::Nullable::BorrowedHandle(handle) => {
                let slot = self.spill(handle, pointer);
                let is_null = self.value(format!("icmp eq ptr {pointer}, null"));
                self.value(format!("select i1 {is_null}, ptr null, ptr {slot}"))
            }
            crate::abi::Nullable::BorrowedBlock(block_ty) => {
                let word = self.value(format!("ptrtoint ptr {pointer} to i64"));
                let rec_llvm = self.ty(block_ty);
                let rec = self.value(format!(
                    "insertvalue {rec_llvm} zeroinitializer, i64 {word}, 0"
                ));
                let slot = self.spill(block_ty, &rec);
                let is_null = self.value(format!("icmp eq ptr {pointer}, null"));
                self.value(format!("select i1 {is_null}, ptr null, ptr {slot}"))
            }
            crate::abi::Nullable::OwnedBlock(block_ty) => {
                let Type::Union(id, _) = ty else {
                    unreachable!()
                };
                let some_case = self.module.unions[*id]
                    .cases
                    .iter()
                    .position(|(name, payload)| name == "Some" && payload.is_some())
                    .expect("std::Maybe has Some");
                let is_nonnull = self.value(format!("icmp ne ptr {pointer}, null"));
                let none_block = self.label();
                let some_block = self.label();
                let done_block = self.label();
                self.branch(&is_nonnull, &some_block, &none_block);

                self.begin(&none_block);
                let none_val = self.nullary_value(ty, "None");
                let from_none = self.block.clone();
                self.jump(&done_block);

                self.begin(&some_block);
                let rec_val = self.objc_block_value(block_ty, pointer);
                let rec_llvm = self.ty(block_ty);
                let some_val = self.construct_value(ty, some_case, Some((rec_val, rec_llvm)));
                let from_some = self.block.clone();
                self.jump(&done_block);

                self.begin(&done_block);
                let llvm = self.ty(ty);
                self.value(format!(
                    "phi {llvm} [ {none_val}, %{from_none} ], [ {some_val}, %{from_some} ]"
                ))
            }
            crate::abi::Nullable::OwnedZUtf8String(zutf8_ty) => {
                let Type::Union(id, _) = ty else {
                    unreachable!()
                };
                let some_case = self.module.unions[*id]
                    .cases
                    .iter()
                    .position(|(name, payload)| name == "Some" && payload.is_some())
                    .expect("std::Maybe has Some");
                let is_nonnull = self.value(format!("icmp ne ptr {pointer}, null"));
                let none_block = self.label();
                let scan_entry = self.label();
                let scan_loop = self.label();
                let scan_step = self.label();
                let copy_block = self.label();
                let done_block = self.label();
                self.branch(&is_nonnull, &scan_entry, &none_block);

                self.begin(&none_block);
                let none_val = self.nullary_value(ty, "None");
                let from_none = self.block.clone();
                self.jump(&done_block);

                self.begin(&scan_entry);
                let entry_pred = self.block.clone();
                self.jump(&scan_loop);

                self.begin(&scan_loop);
                let idx_next = self.fresh();
                let idx = self.value(format!(
                    "phi i64 [ 0, %{entry_pred} ], [ {idx_next}, %{scan_step} ]"
                ));
                let ch_ptr = self.value(format!("getelementptr i8, ptr {pointer}, i64 {idx}"));
                let ch = self.value(format!("load i8, ptr {ch_ptr}, align 1"));
                let not_nul = self.value(format!("icmp ne i8 {ch}, 0"));
                self.branch(&not_nul, &scan_step, &copy_block);

                self.begin(&scan_step);
                self.instruction(format!("{idx_next} = add i64 {idx}, 1"));
                self.jump(&scan_loop);

                self.begin(&copy_block);
                self.validate_host_utf8(pointer, &idx);
                let cap = self.value(format!("add i64 {idx}, 1"));
                let buf = self.value(format!("call ptr @tz.alloc(i64 {cap})"));
                self.intrinsics.insert(
                    "declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)"
                        .into(),
                );
                self.instruction(format!(
                    "call void @llvm.memcpy.p0.p0.i64(ptr {buf}, ptr {pointer}, i64 {cap}, i1 false)"
                ));
                let arr = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {buf}, 0"
                ));
                let arr = self.value(format!("insertvalue %tz.array {arr}, i64 {cap}, 1"));
                let rec_llvm = self.ty(zutf8_ty);
                let rec_val = self.value(format!(
                    "insertvalue {rec_llvm} zeroinitializer, %tz.array {arr}, 0"
                ));
                let some_val = self.construct_value(ty, some_case, Some((rec_val, rec_llvm)));
                let from_some = self.block.clone();
                self.jump(&done_block);

                self.begin(&done_block);
                let llvm = self.ty(ty);
                self.value(format!(
                    "phi {llvm} [ {none_val}, %{from_none} ], [ {some_val}, %{from_some} ]"
                ))
            }
            crate::abi::Nullable::BorrowedRecord(record) => {
                let (size, align) = record_layout(record, self.module);
                let nonnull = self.value(format!("icmp ne ptr {pointer}, null"));
                let from_none = self.block.clone();
                let read_block = self.label();
                let done_block = self.label();
                self.branch(&nonnull, &read_block, &done_block);

                self.begin(&read_block);
                self.host_pointer(pointer, &size.to_string(), align, false);
                let loaded = self.read_host_record(record, pointer);
                let slot = self.spill(record, &loaded);
                let from_some = self.block.clone();
                self.jump(&done_block);

                self.begin(&done_block);
                self.value(format!(
                    "phi ptr [ null, %{from_none} ], [ {slot}, %{from_some} ]"
                ))
            }
            crate::abi::Nullable::BorrowedZString(_)
            | crate::abi::Nullable::BorrowedZUtf8String(_) => {
                unreachable!(
                    "Maybe<ref ZString> and Maybe<ref ZUtf8String> are only extern input parameters"
                )
            }
        }
    }

    fn decode_host_scalar(&mut self, ty: &Type, value: &str) -> String {
        match ty {
            Type::Bool => self.value(format!("icmp ne i32 {value}, 0")),
            Type::Integer(bits @ (8 | 16), _) => {
                self.value(format!("trunc i32 {value} to i{bits}"))
            }
            _ => value.into(),
        }
    }

    fn encode_host_scalar(&mut self, ty: &Type, value: &str) -> String {
        match ty {
            Type::Bool => self.value(format!("zext i1 {value} to i32")),
            Type::Integer(bits @ (8 | 16), signed) => self.value(format!(
                "{} i{bits} {value} to i32",
                if *signed { "sext" } else { "zext" }
            )),
            _ => value.into(),
        }
    }

    pub(super) fn read_host_record(&mut self, ty: &Type, pointer: &str) -> String {
        self.read_host_record_aligned(ty, pointer, None)
    }

    fn read_host_record_aligned(
        &mut self,
        ty: &Type,
        pointer: &str,
        align_cap: Option<usize>,
    ) -> String {
        let Type::Record(id, arguments) = ty else {
            unreachable!()
        };
        if let Some((cfields, _, _)) = c_layout_fields(ty, self.module) {
            let mut record = "zeroinitializer".to_owned();
            let fields = self.module.types().record_fields(*id, arguments);
            let rname = record_name(ty, self.module);
            for (index, (field, cfield)) in fields.iter().zip(&cfields).enumerate() {
                let leaf_align = align_cap.map_or(cfield.align, |cap| cap.min(cfield.align));
                let slot = self.value(format!(
                    "getelementptr inbounds %{rname}, ptr {pointer}, i32 0, i32 {}",
                    cfield.llvm_index
                ));
                let value = if matches!(field, Type::Record(..)) {
                    self.read_host_record_aligned(field, &slot, Some(leaf_align))
                } else if let Type::FixedArray(element, _) = field {
                    let array = self.slot(field);
                    let elem_llvm = c_layout_llvm_field(element, self.module);
                    let host = format!("[{} x {elem_llvm}]", fixed_length(field));
                    self.array_loop(&fixed_length(field).to_string(), |emitter, idx| {
                        let from = emitter.value(format!(
                            "getelementptr inbounds {host}, ptr {slot}, i64 0, i64 {idx}"
                        ));
                        let loaded = emitter
                            .value(format!("load {elem_llvm}, ptr {from}, align {leaf_align}"));
                        let to = emitter.fixed_pointer(field, &array, idx);
                        emitter.instruction(format!("store {elem_llvm} {loaded}, ptr {to}"));
                    });
                    self.value(format!("load {}, ptr {array}", self.ty(field)))
                } else if matches!(field, Type::Handle(..)) {
                    let loaded = self.value(format!("load ptr, ptr {slot}, align {leaf_align}"));
                    if !self.globals.wasm {
                        let valid = self.value(format!("icmp ne ptr {loaded}, null"));
                        self.guard(&valid, TrapKind::NullHandle);
                    }
                    loaded
                } else if crate::abi::nullable(field, &self.module.types()).is_some() {
                    let loaded = self.value(format!("load ptr, ptr {slot}, align {leaf_align}"));
                    self.nullable_from_c(field, &loaded)
                } else {
                    let elem_llvm = c_layout_llvm_field(field, self.module);
                    self.value(format!("load {elem_llvm}, ptr {slot}, align {leaf_align}"))
                };
                let internal = self.field_slot(ty, index);
                record = self.value(format!(
                    "insertvalue {} {record}, {} {value}, {internal}",
                    self.ty(ty),
                    self.ty(field)
                ));
            }
            return record;
        }
        let mut record = "zeroinitializer".to_owned();
        for (index, field) in self
            .module
            .types()
            .record_fields(*id, arguments)
            .iter()
            .enumerate()
        {
            let slot = self.value(format!(
                "getelementptr inbounds %{}, ptr {pointer}, i32 0, i32 {index}",
                record_name(ty, self.module)
            ));
            let value = if matches!(field, Type::Record(..)) {
                self.read_host_record(field, &slot)
            } else if let Type::FixedArray(element, _) = field {
                // Each C array element converts like a scalar field.
                let array = self.slot(field);
                let host = format!("[{} x {}]", fixed_length(field), abi_type(element));
                self.array_loop(&fixed_length(field).to_string(), |emitter, index| {
                    let from = emitter.value(format!(
                        "getelementptr inbounds {host}, ptr {slot}, i64 0, i64 {index}"
                    ));
                    let value = emitter.value(format!("load {}, ptr {from}", abi_type(element)));
                    let value = emitter.decode_host_scalar(element, &value);
                    let to = emitter.fixed_pointer(field, &array, index);
                    emitter.instruction(format!("store {} {value}, ptr {to}", emitter.ty(element)));
                });
                self.value(format!("load {}, ptr {array}", self.ty(field)))
            } else {
                let value = self.value(format!("load {}, ptr {slot}", abi_type(field)));
                self.decode_host_scalar(field, &value)
            };
            // The C struct keeps the declared order; the record may not.
            let internal = self.field_slot(ty, index);
            record = self.value(format!(
                "insertvalue {} {record}, {} {value}, {internal}",
                self.ty(ty),
                self.ty(field)
            ));
        }
        record
    }

    pub(super) fn write_host_record(&mut self, ty: &Type, value: &str, pointer: &str) {
        self.write_host_record_aligned(ty, value, pointer, None);
    }

    fn write_host_record_aligned(
        &mut self,
        ty: &Type,
        value: &str,
        pointer: &str,
        align_cap: Option<usize>,
    ) {
        let Type::Record(id, arguments) = ty else {
            unreachable!()
        };
        if let Some((cfields, _, _)) = c_layout_fields(ty, self.module) {
            let fields = self.module.types().record_fields(*id, arguments);
            let rname = record_name(ty, self.module);
            for (index, (field, cfield)) in fields.iter().zip(&cfields).enumerate() {
                let leaf_align = align_cap.map_or(cfield.align, |cap| cap.min(cfield.align));
                let slot = self.value(format!(
                    "getelementptr inbounds %{rname}, ptr {pointer}, i32 0, i32 {}",
                    cfield.llvm_index
                ));
                let internal = self.field_slot(ty, index);
                let extracted =
                    self.value(format!("extractvalue {} {value}, {internal}", self.ty(ty)));
                if matches!(field, Type::Record(..)) {
                    self.write_host_record_aligned(field, &extracted, &slot, Some(leaf_align));
                } else if let Type::FixedArray(element, _) = field {
                    let array = self.spill(field, &extracted);
                    let elem_llvm = c_layout_llvm_field(element, self.module);
                    let host = format!("[{} x {elem_llvm}]", fixed_length(field));
                    self.array_loop(&fixed_length(field).to_string(), |emitter, idx| {
                        let from = emitter.fixed_pointer(field, &array, idx);
                        let loaded = emitter.value(format!("load {elem_llvm}, ptr {from}"));
                        let to = emitter.value(format!(
                            "getelementptr inbounds {host}, ptr {slot}, i64 0, i64 {idx}"
                        ));
                        emitter.instruction(format!(
                            "store {elem_llvm} {loaded}, ptr {to}, align {leaf_align}"
                        ));
                    });
                } else if matches!(field, Type::Handle(..) | Type::FnPtr(_)) {
                    self.instruction(format!(
                        "store ptr {extracted}, ptr {slot}, align {leaf_align}"
                    ));
                } else if let Type::Reference(inner, false) = field
                    && crate::abi::any_zstring(inner, &self.module.types())
                {
                    let rec = self.value(format!("load {}, ptr {extracted}", self.ty(inner)));
                    let arr = self.value(format!("extractvalue {} {rec}, 0", self.ty(inner)));
                    let data = self.value(format!("extractvalue %tz.array {arr}, 0"));
                    self.instruction(format!("store ptr {data}, ptr {slot}, align {leaf_align}"));
                } else if crate::abi::nullable(field, &self.module.types()).is_some() {
                    let ptr_val = self.nullable_to_c(field, &extracted);
                    self.instruction(format!(
                        "store ptr {ptr_val}, ptr {slot}, align {leaf_align}"
                    ));
                } else {
                    let elem_llvm = c_layout_llvm_field(field, self.module);
                    self.instruction(format!(
                        "store {elem_llvm} {extracted}, ptr {slot}, align {leaf_align}"
                    ));
                }
            }
            return;
        }
        let fields = self.module.types().record_fields(*id, arguments);
        if fields.is_empty() {
            self.instruction(format!("store i8 0, ptr {pointer}"));
        }
        for (index, field) in fields.iter().enumerate() {
            let slot = self.value(format!(
                "getelementptr inbounds %{}, ptr {pointer}, i32 0, i32 {index}",
                record_name(ty, self.module)
            ));
            let internal = self.field_slot(ty, index);
            let extracted = self.value(format!("extractvalue {} {value}, {internal}", self.ty(ty)));
            if matches!(field, Type::Record(..)) {
                self.write_host_record(field, &extracted, &slot);
            } else if let Type::FixedArray(element, _) = field {
                let array = self.spill(field, &extracted);
                let host = format!("[{} x {}]", fixed_length(field), abi_type(element));
                self.array_loop(&fixed_length(field).to_string(), |emitter, index| {
                    let from = emitter.fixed_pointer(field, &array, index);
                    let value = emitter.value(format!("load {}, ptr {from}", emitter.ty(element)));
                    let value = emitter.encode_host_scalar(element, &value);
                    let to = emitter.value(format!(
                        "getelementptr inbounds {host}, ptr {slot}, i64 0, i64 {index}"
                    ));
                    emitter.instruction(format!("store {} {value}, ptr {to}", abi_type(element)));
                });
            } else {
                let converted = self.encode_host_scalar(field, &extracted);
                self.instruction(format!("store {} {converted}, ptr {slot}", abi_type(field)));
            }
        }
    }
}
