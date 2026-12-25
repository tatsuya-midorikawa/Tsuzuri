use super::*;

struct Source {
    text: String,
    starts: Vec<usize>,
    file: usize,
}

pub(super) struct DebugContext {
    sources: Vec<Source>,
    unit: usize,
    empty: usize,
    optimized: bool,
    wasm: bool,
    types: BTreeMap<Type, usize>,
    /// The base types under the scalar typedefs, which enumerations also use (G16 D4).
    bases: BTreeMap<Type, usize>,
    /// The unnamed untyped pointer.
    opaque: Option<usize>,
    /// The pointer to a function type that a function value's `code` member has.
    code: Option<usize>,
    /// The pointer to the descriptor that a function value's `descriptor` member has.
    descriptor: Option<usize>,
    /// The pointer to the vtable header that a `dyn` value's `vtable` member has (PM19).
    vtable: Option<usize>,
    locations: BTreeMap<(usize, usize, usize), usize>,
}

/// A member of a structure: its name, type, and size and alignment in bytes.
struct Member {
    name: String,
    ty: usize,
    size: usize,
    alignment: usize,
}

/// The DWARF encoding of a scalar type.
fn encoding(ty: &Type, module: &CheckedModule) -> Option<&'static str> {
    Some(match ty {
        Type::Integer(_, true) | Type::FixedPoint(..) => "DW_ATE_signed",
        Type::Integer(_, false) | Type::Decimal(_) | Type::Unit => "DW_ATE_unsigned",
        Type::Record(id, _) if module.records[*id].packed.is_some() => "DW_ATE_unsigned",
        Type::Char | Type::Utf8Char => "DW_ATE_UTF",
        Type::Binary(_) => "DW_ATE_float",
        Type::Bool => "DW_ATE_boolean",
        _ => return None,
    })
}

fn metadata(next: &mut usize, definitions: &mut Vec<String>, text: String) -> usize {
    let id = *next;
    *next += 1;
    definitions.push(format!("!{id} = {text}"));
    id
}

fn quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for byte in text.bytes() {
        if (0x20..0x7f).contains(&byte) && !matches!(byte, b'"' | b'\\') {
            quoted.push(char::from(byte));
        } else {
            let _ = write!(quoted, "\\{byte:02X}");
        }
    }
    quoted.push('"');
    quoted
}

/// `ir` with a compile unit that is also emitted as CodeView. Clang adds the `CodeView` module flag
/// only when it compiles C, so the driver adds it to the IR of a `-g` build that the MSVC linker
/// links: for a Windows target LLVM then writes the `.debug$S` and `.debug$T` sections that become
/// the PDB, beside the DWARF (G16 Phase 3). IR without debug information is returned unchanged.
pub fn with_codeview(ir: String) -> String {
    const FLAGS: &str = "\n!llvm.module.flags = !{";
    if !ir.contains("\n!llvm.dbg.cu = ") || ir.contains("!\"CodeView\"") {
        return ir;
    }
    let Some(start) = ir.find(FLAGS) else {
        return ir;
    };
    let id = ir
        .lines()
        .filter_map(|line| {
            line.strip_prefix('!')?
                .split_once(" = ")?
                .0
                .parse::<usize>()
                .ok()
        })
        .max()
        .map_or(0, |id| id + 1);
    let end = start + ir[start..].find("}\n").unwrap_or(ir.len() - start);
    format!(
        "{}\n!{id} = !{{i32 2, !\"CodeView\", i32 1}}{}, !{id}{}",
        &ir[..start],
        &ir[start..end],
        &ir[end..]
    )
}

/// W30 Phase 2: `ir` with the Windows Control Flow Guard module flag (`!{i32 2, !"cfguard", i32 1}`
/// for address-taken tables only, or `i32 2` to emit indirect-call checks as well). Merges into an
/// existing `!llvm.module.flags` list (such as `-g` and `CodeView`) so the module never defines two
/// `!llvm.module.flags` records.
pub fn with_cfguard(ir: String, checks: bool) -> String {
    const FLAGS: &str = "\n!llvm.module.flags = !{";
    if ir.contains("!\"cfguard\"") {
        return ir;
    }
    let level = if checks { 2 } else { 1 };
    let id = ir
        .lines()
        .filter_map(|line| {
            line.strip_prefix('!')?
                .split_once(" = ")?
                .0
                .parse::<usize>()
                .ok()
        })
        .max()
        .map_or(0, |id| id + 1);
    let node = format!("!{id} = !{{i32 2, !\"cfguard\", i32 {level}}}");
    if let Some(start) = ir.find(FLAGS) {
        let end = start + ir[start..].find("}\n").unwrap_or(ir.len() - start);
        return format!(
            "{}\n{node}{}, !{id}{}",
            &ir[..start],
            &ir[start..end],
            &ir[end..]
        );
    }
    let sep = if ir.ends_with('\n') { "" } else { "\n" };
    format!("{ir}{sep}!llvm.module.flags = !{{!{id}}}\n{node}\n")
}

pub(super) fn wrapper(
    ir: String,
    module: &CheckedModule,
    function: &CheckedFunction,
    function_id: usize,
    symbol: &str,
    globals: &mut Globals,
) -> String {
    let Some(scope) = globals.debug_subprogram(module, function, function_id, symbol, true) else {
        return ir;
    };
    let Some(location) = globals.debug_location(scope, function.span) else {
        return ir;
    };
    let mut output = String::with_capacity(ir.len());
    let mut inside = false;
    for line in ir.lines() {
        if line.starts_with("define ") && line.contains(&format!("{symbol}(")) {
            inside = true;
            let _ = writeln!(
                output,
                "{} !dbg !{scope} {{",
                line.trim_end_matches('{').trim_end()
            );
        } else {
            let instruction = line.trim_start();
            if inside
                && !line.contains("!dbg")
                && (instruction.starts_with("call ")
                    || instruction.contains(" = call ")
                    || instruction.starts_with("ret "))
            {
                let _ = writeln!(output, "{line}, !dbg !{location}");
            } else {
                let _ = writeln!(output, "{line}");
            }
            if instruction == "}" {
                inside = false;
            }
        }
    }
    output
}

impl DebugContext {
    pub(super) fn new(
        sources: &[TrapSource<'_>],
        optimized: bool,
        wasm: bool,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> Self {
        let sources: Vec<_> =
            sources
                .iter()
                .map(|source| {
                    let path = std::path::Path::new(source.path);
                    let filename = path.file_name().map_or(source.path.to_owned(), |name| {
                        name.to_string_lossy().into_owned()
                    });
                    let directory = path
                        .parent()
                        .map_or_else(String::new, |parent| parent.to_string_lossy().into_owned());
                    let file = metadata(
                        next,
                        definitions,
                        format!(
                            "!DIFile(filename: {}, directory: {})",
                            quote(&filename),
                            quote(&directory)
                        ),
                    );
                    Source {
                        text: source.text.to_owned(),
                        starts: std::iter::once(0)
                            .chain(
                                source.text.bytes().enumerate().filter_map(|(index, byte)| {
                                    (byte == b'\n').then_some(index + 1)
                                }),
                            )
                            .collect(),
                        file,
                    }
                })
                .collect();
        let empty = metadata(next, definitions, "!{}".into());
        let unit = metadata(
            next,
            definitions,
            format!(
                "distinct !DICompileUnit(language: DW_LANG_C, file: !{}, producer: {}, isOptimized: {optimized}, runtimeVersion: 0, emissionKind: FullDebug, enums: !{empty})",
                sources[0].file,
                quote(concat!("Tsuzuri ", env!("CARGO_PKG_VERSION")))
            ),
        );
        let dwarf = metadata(
            next,
            definitions,
            "!{i32 2, !\"Dwarf Version\", i32 4}".into(),
        );
        let version = metadata(
            next,
            definitions,
            "!{i32 2, !\"Debug Info Version\", i32 3}".into(),
        );
        definitions.push(format!(
            "!llvm.dbg.cu = !{{!{unit}}}\n!llvm.module.flags = !{{!{dwarf}, !{version}}}"
        ));
        Self {
            sources,
            unit,
            empty,
            optimized,
            wasm,
            types: BTreeMap::new(),
            bases: BTreeMap::new(),
            opaque: None,
            code: None,
            descriptor: None,
            vtable: None,
            locations: BTreeMap::new(),
        }
    }

    fn source(&self, span: Span) -> Option<(usize, usize, usize)> {
        let source = self.sources.get(span.source.unwrap_or(0))?;
        if span.start > source.text.len() || !source.text.is_char_boundary(span.start) {
            return None;
        }
        let line = source.starts.partition_point(|start| *start <= span.start) - 1;
        Some((
            source.file,
            line + 1,
            source.text[source.starts[line]..span.start].chars().count() + 1,
        ))
    }

    fn location(
        &mut self,
        scope: usize,
        span: Span,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> Option<usize> {
        let (_, line, column) = self.source(span)?;
        let key = (scope, line, column);
        Some(*self.locations.entry(key).or_insert_with(|| {
            metadata(
                next,
                definitions,
                format!("!DILocation(line: {line}, column: {column}, scope: !{scope})"),
            )
        }))
    }

    /// The name that debuggers show for `function` (G16 D3). A monomorphized instance drops its
    /// `.$mono.N`, so a breakpoint by name reaches every instance. A test is `<module>.test@`, a
    /// lambda or tzroutine body `<enclosing function>.lambda@` or `.tzroutine@`, followed by the `line:column`
    /// of the function's span.
    fn subprogram_name(
        &self,
        module: &CheckedModule,
        function: &CheckedFunction,
        function_id: usize,
        function_names: &[String],
    ) -> String {
        let position = |function: &CheckedFunction| {
            self.source(function.span)
                .map(|(_, line, column)| format!("{line}:{column}"))
        };
        let plain = |id: usize, function: &CheckedFunction| {
            if function.name.starts_with("$test.")
                && let Some(position) = position(function)
            {
                return format!("{}.test@{position}", function.module);
            }
            let emitted = function_names
                .get(id)
                .filter(|name| !name.is_empty())
                .cloned()
                .unwrap_or_else(|| function.qualified_name());
            emitted
                .split(".$mono.")
                .next()
                .unwrap_or(&emitted)
                .to_owned()
        };
        let kind = if function.is_once {
            "tzroutine"
        } else if function.module == "$lambda" {
            "lambda"
        } else {
            return plain(function_id, function);
        };
        match (
            function
                .origin
                .parent
                .and_then(|id| module.functions.get(id).map(|parent| (id, parent))),
            position(function),
        ) {
            (Some((parent_id, parent)), Some(position)) => {
                format!("{}.{kind}@{position}", plain(parent_id, parent))
            }
            _ => function_names
                .get(function_id)
                .filter(|name| !name.is_empty())
                .cloned()
                .unwrap_or_else(|| function.qualified_name()),
        }
    }

    /// The subprogram of `function`'s definition `symbol`. An artificial one, for a wrapper that
    /// the compiler generates around the function, takes the symbol's name (G16 D3). The glue
    /// functions that the compiler generates for builtins, intrinsic methods, case constructors,
    /// and export bridges have none: like the runtime and the `tz.apply.*` adapters, they have no
    /// source of their own, so stepping does not stop in them (G16 D7).
    #[allow(clippy::too_many_arguments)]
    fn subprogram(
        &mut self,
        module: &CheckedModule,
        function: &CheckedFunction,
        function_id: usize,
        function_names: &[String],
        symbol: &str,
        artificial: bool,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> Option<usize> {
        if !artificial
            && matches!(
                function.module.as_str(),
                "$builtin" | "$intrinsic" | "$case" | "$export"
            )
        {
            return None;
        }
        let (file, line, _) = self.source(function.span)?;
        let mut signature = vec![self.ty(&function.signature.result, module, next, definitions)];
        signature.extend(
            function
                .parameters
                .iter()
                .map(|parameter| self.ty(&parameter.ty, module, next, definitions)),
        );
        let elements = metadata(
            next,
            definitions,
            format!(
                "!{{{}}}",
                signature
                    .iter()
                    .map(|id| format!("!{id}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
        let signature = metadata(
            next,
            definitions,
            format!("!DISubroutineType(types: !{elements})"),
        );
        let name = if artificial {
            symbol.trim_start_matches('@').to_owned()
        } else {
            let raw = self.subprogram_name(module, function, function_id, function_names);
            // GA42 D3: replace the leading E30 instance segment with `@<pkg>-<version>`.
            match crate::package::instance_tag(&raw) {
                Some(tag) => format!("{}@{tag}", crate::package::without_instance(&raw)),
                None => raw,
            }
        };
        // No `scopeLine`: the prologue, which includes the parameters' stores in the `loop`
        // block, is at line 0, which debuggers skip, so a breakpoint on the function and a step
        // into it stop at the body's first line with the parameters bound (G16 D7).
        Some(metadata(
            next,
            definitions,
            format!(
                "distinct !DISubprogram(name: {}, scope: !{file}, file: !{file}, line: {line}, type: !{signature}, {}spFlags: DISPFlagDefinition | DISPFlagLocalToUnit{}, unit: !{}, retainedNodes: !{})",
                quote(&name),
                if artificial {
                    "flags: DIFlagArtificial, "
                } else {
                    ""
                },
                if self.optimized {
                    " | DISPFlagOptimized"
                } else {
                    ""
                },
                self.unit,
                self.empty
            ),
        ))
    }

    fn ty(
        &mut self,
        ty: &Type,
        module: &CheckedModule,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> usize {
        // The convention variants of a type are one debug type (A29); the keys are identities.
        if let Some(id) = self.types.get(ty) {
            return *id;
        }
        let ty = &codegen_identity(ty);
        if let Some(id) = self.types.get(ty) {
            return *id;
        }
        let id = *next;
        *next += 1;
        self.types.insert(ty.clone(), id);
        let display = ty.display(&module.types());
        let name = quote(&display);
        let (size, alignment) = layout(ty, module, self.wasm);
        let pointer = self.pointer();
        let definition = if let Some(encoding) = encoding(ty, module) {
            let base = format!(
                "!DIBasicType(name: {name}, size: {}, encoding: {encoding})",
                size * 8
            );
            if *ty == Type::Bool {
                base
            } else {
                // G16 D4: debuggers show a typedef's name, but choose a C name for a base type.
                let base = metadata(next, definitions, base);
                self.bases.insert(ty.clone(), base);
                format!("!DIDerivedType(tag: DW_TAG_typedef, name: {name}, baseType: !{base})")
            }
        } else if let Type::Reference(inner, _) = ty
            && !ty.is_descriptor_ref()
        {
            let base = self.ty(inner, module, next, definitions);
            let target = self.pointer_to(base, next, definitions);
            // Debuggers ignore the name of a pointer type, but show a typedef's.
            format!("!DIDerivedType(tag: DW_TAG_typedef, name: {name}, baseType: !{target})")
        } else if matches!(ty, Type::Handle(..) | Type::FnPtr(_) | Type::Shared(..)) {
            let target = self.opaque_pointer(next, definitions);
            format!("!DIDerivedType(tag: DW_TAG_typedef, name: {name}, baseType: !{target})")
        } else if let Type::Union(union, arguments) = ty {
            self.union_type((*union, arguments), ty, &display, module, next, definitions)
        } else if let Type::FixedArray(element, _) = ty
            && fixed_length(ty) > 1024
        {
            let value = self.ty(element, module, next, definitions);
            let range = metadata(
                next,
                definitions,
                format!("!DISubrange(count: {})", fixed_length(ty)),
            );
            let ranges = list(&[range], next, definitions);
            format!(
                "distinct !DICompositeType(tag: DW_TAG_array_type, name: {name}, baseType: !{value}, size: {}, align: {}, elements: !{ranges})",
                size * 8,
                alignment * 8
            )
        } else {
            let members = match ty {
                Type::List(element) => {
                    let chunk = self.list_chunk(&display, element, module, next, definitions);
                    let length = self.ty(&Type::I64, module, next, definitions);
                    vec![
                        Member::new("head", chunk, pointer, pointer),
                        Member::new("length", length, 8, 8),
                    ]
                }
                Type::Function(..) | Type::Once(_) => {
                    let descriptor = self.descriptor_pointer(next, definitions);
                    let opaque = self.opaque_pointer(next, definitions);
                    vec![
                        Member::new("descriptor", descriptor, pointer, pointer),
                        Member::new("environment", opaque, pointer, pointer),
                    ]
                }
                // A14 / PM19: the inline or heap data word and the typed vtable header of a dyn value.
                Type::Dyn(_) => {
                    let opaque = self.opaque_pointer(next, definitions);
                    let vtable = self.vtable_pointer(module, next, definitions);
                    vec![
                        Member::new("data", opaque, pointer, pointer),
                        Member::new("vtable", vtable, pointer, pointer),
                    ]
                }
                _ => fields(ty, module)
                    .into_iter()
                    .map(|(field, field_type)| {
                        let (size, alignment) = layout(&field_type, module, self.wasm);
                        let member = self.ty(&field_type, module, next, definitions);
                        Member::new(&field, member, size, alignment)
                    })
                    .collect(),
            };
            // The members stay in declared order; a record may place them elsewhere in memory.
            let order: Vec<usize> = match ty {
                Type::Record(..) => super::layout::physical_fields(ty, module)
                    .into_iter()
                    .map(|(index, _)| index)
                    .collect(),
                _ => (0..members.len()).collect(),
            };
            let mut offsets = vec![0; members.len()];
            let mut offset: usize = 0;
            for index in order {
                offset = offset.next_multiple_of(members[index].alignment);
                offsets[index] = offset;
                offset += members[index].size;
            }
            let placed = members.into_iter().zip(offsets).collect();
            composite(
                "DW_TAG_structure_type",
                id,
                &name,
                (size, alignment),
                placed,
                next,
                definitions,
            )
        };
        definitions.push(format!("!{id} = {definition}"));
        id
    }

    fn pointer(&self) -> usize {
        if self.wasm { 4 } else { 8 }
    }

    /// An unnamed pointer to type `base`.
    fn pointer_to(
        &mut self,
        base: usize,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> usize {
        metadata(
            next,
            definitions,
            format!(
                "!DIDerivedType(tag: DW_TAG_pointer_type, baseType: !{base}, size: {})",
                self.pointer() * 8
            ),
        )
    }

    /// The unnamed pointer with no pointee type, which debuggers show as `void *`.
    fn opaque_pointer(&mut self, next: &mut usize, definitions: &mut Vec<String>) -> usize {
        if let Some(id) = self.opaque {
            return id;
        }
        let id = metadata(
            next,
            definitions,
            format!(
                "!DIDerivedType(tag: DW_TAG_pointer_type, baseType: null, size: {})",
                self.pointer() * 8
            ),
        );
        self.opaque = Some(id);
        id
    }

    /// The pointer to a function, so debuggers show the function that a function value calls.
    fn code_pointer(&mut self, next: &mut usize, definitions: &mut Vec<String>) -> usize {
        if let Some(id) = self.code {
            return id;
        }
        let function = metadata(
            next,
            definitions,
            "!DISubroutineType(types: !{null})".into(),
        );
        let id = metadata(
            next,
            definitions,
            format!(
                "!DIDerivedType(tag: DW_TAG_pointer_type, baseType: !{function}, size: {})",
                self.pointer() * 8
            ),
        );
        self.code = Some(id);
        id
    }

    /// The pointer to the static descriptor that a function value starts with: the `code` that it
    /// calls, and how to `clone` and `drop` its environment (null where there is nothing to do).
    fn descriptor_pointer(&mut self, next: &mut usize, definitions: &mut Vec<String>) -> usize {
        if let Some(id) = self.descriptor {
            return id;
        }
        let pointer = self.pointer();
        let code = self.code_pointer(next, definitions);
        let opaque = self.opaque_pointer(next, definitions);
        let descriptor = *next;
        *next += 1;
        let members = vec![
            (Member::new("code", code, pointer, pointer), 0),
            (Member::new("clone", opaque, pointer, pointer), pointer),
            (Member::new("drop", opaque, pointer, pointer), 2 * pointer),
        ];
        let definition = composite(
            "DW_TAG_structure_type",
            descriptor,
            &quote("closure.descriptor"),
            (3 * pointer, pointer),
            members,
            next,
            definitions,
        );
        definitions.push(format!("!{descriptor} = {definition}"));
        let id = self.pointer_to(descriptor, next, definitions);
        self.descriptor = Some(id);
        id
    }

    /// The pointer to the static vtable header `{ ptr drop, ptr clone, i64 size, i64 align }`
    /// that a `dyn` value holds (`drop == null` identifies an inline SBO payload, PM19).
    fn vtable_pointer(
        &mut self,
        module: &CheckedModule,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> usize {
        if let Some(id) = self.vtable {
            return id;
        }
        let pointer = self.pointer();
        let opaque = self.opaque_pointer(next, definitions);
        let word = self.ty(&Type::I64, module, next, definitions);
        let size_offset = (2 * pointer).next_multiple_of(8);
        let vtable = *next;
        *next += 1;
        let members = vec![
            (Member::new("drop", opaque, pointer, pointer), 0),
            (Member::new("clone", opaque, pointer, pointer), pointer),
            (Member::new("size", word, 8, 8), size_offset),
            (Member::new("align", word, 8, 8), size_offset + 8),
        ];
        let definition = composite(
            "DW_TAG_structure_type",
            vtable,
            &quote("dyn.vtable"),
            (size_offset + 16, 8),
            members,
            next,
            definitions,
        );
        definitions.push(format!("!{vtable} = {definition}"));
        let id = self.pointer_to(vtable, next, definitions);
        self.vtable = Some(id);
        id
    }

    /// The pointer to the chunk `{ ptr next, i64 rest, i64 capacity, [0 x T] slots }` of the list
    /// `[|T|]` named `name`, as `src/llvm_list.rs` lays it out: a header of 24 bytes on every
    /// target, then the slots aligned like `T`.
    fn list_chunk(
        &mut self,
        name: &str,
        element: &Type,
        module: &CheckedModule,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> usize {
        let chunk = *next;
        let link = chunk + 1;
        *next += 2;
        let pointer = self.pointer();
        definitions.push(format!(
            "!{link} = !DIDerivedType(tag: DW_TAG_pointer_type, baseType: !{chunk}, size: {})",
            pointer * 8
        ));
        let (_, value_alignment) = layout(element, module, self.wasm);
        let value = self.ty(element, module, next, definitions);
        let count = self.ty(&Type::I64, module, next, definitions);
        let range = metadata(next, definitions, "!DISubrange(count: 0)".into());
        let ranges = list(&[range], next, definitions);
        let slots = metadata(
            next,
            definitions,
            format!(
                "!DICompositeType(tag: DW_TAG_array_type, baseType: !{value}, size: 0, elements: !{ranges})"
            ),
        );
        let offset = 24usize.next_multiple_of(value_alignment);
        let alignment = 8.max(value_alignment);
        let members = vec![
            (Member::new("next", link, pointer, pointer), 0),
            (Member::new("rest", count, 8, 8), 8),
            (Member::new("capacity", count, 8, 8), 16),
            (Member::new("slots", slots, 0, value_alignment), offset),
        ];
        let definition = composite(
            "DW_TAG_structure_type",
            chunk,
            &quote(&format!("{name}.chunk")),
            (offset.next_multiple_of(alignment), alignment),
            members,
            next,
            definitions,
        );
        definitions.push(format!("!{chunk} = {definition}"));
        link
    }

    /// The definition of union `ty` named `display` (G16 D5). A union whose cases are all
    /// nullary is an enumeration of its tag. Another is a structure of the tag `$tag` and
    /// the payload `$payload`, a C union with a member for each case with a payload, at the
    /// offsets of `union_layout`. A recursive union is a typedef of a pointer to its node, which
    /// adds the `next`, `drop`, and `clone` pointers of `recursive_header` before them; a null
    /// pointer is its first nullary case.
    fn union_type(
        &mut self,
        (union, arguments): (usize, &[Type]),
        ty: &Type,
        display: &str,
        module: &CheckedModule,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> String {
        let pointer = self.pointer();
        let shape = union_layout(union, arguments, module);
        let recursive = module.types().recursive(ty);
        if matches!(shape, UnionLayout::Enum) && !recursive {
            return self.tag_type((union, arguments), ty, display, module, next, definitions);
        }
        if let UnionLayout::Niche {
            niche,
            some,
            nullary,
            ..
        } = shape
        {
            return self.niche_union_type(
                (union, arguments),
                (ty, display),
                (&niche, some, &nullary),
                module,
                next,
                definitions,
            );
        }
        if let UnionLayout::TagInPadding { tag_offset, .. } = shape {
            let (size, alignment) = layout(ty, module, self.wasm);
            let payload = self.payload_union(
                (union, arguments),
                display,
                (size, alignment),
                module,
                next,
                definitions,
            );
            let tag = self.tag_type(
                (union, arguments),
                ty,
                &format!("{display}.$tag"),
                module,
                next,
                definitions,
            );
            let tag = metadata(next, definitions, tag);
            let tag_bytes = tag_width(ty, module);
            let mut members = Vec::new();
            if let Some(payload) = payload {
                members.push((Member::new("$payload", payload, size, alignment), 0));
            }
            members.push((Member::new("$tag", tag, tag_bytes, tag_bytes), tag_offset));
            return composite(
                "DW_TAG_structure_type",
                *self.types.get(ty).unwrap(),
                &quote(display),
                (size, alignment),
                members,
                next,
                definitions,
            );
        }
        let rec_layout = recursive.then(|| super::recursive::node_layout(ty, module));
        let (storage_size, storage_alignment) = match &shape {
            UnionLayout::Enum => (1, 1),
            UnionLayout::Common(payload) => layout(payload, module, self.wasm),
            UnionLayout::General { unit, units } => (unit * units, *unit),
            UnionLayout::Niche { .. } | UnionLayout::TagInPadding { .. } => {
                unreachable!("handled above")
            }
        };
        let payload = self.payload_union(
            (union, arguments),
            display,
            (storage_size, storage_alignment),
            module,
            next,
            definitions,
        );
        if matches!(
            rec_layout,
            Some(super::recursive::NodeLayout::HeaderlessTagless { .. })
        ) {
            // PM18: a 2-case headerless tagless node holds only `$payload` at offset 0. An overlaid
            // `$empty` enumeration names the null-pointer case so debuggers format both cases.
            let empty_idx = super::recursive::empty_case(ty, module)
                .expect("tagless recursive node has an empty case");
            let byte = Type::Integer(8, false);
            self.ty(&byte, module, next, definitions);
            let base = self.bases[&byte];
            let enumerator = metadata(
                next,
                definitions,
                format!(
                    "!DIEnumerator(name: {}, value: 0)",
                    quote(&case_names(union, arguments, module)[empty_idx])
                ),
            );
            let elements = list(&[enumerator], next, definitions);
            let empty_field = metadata(
                next,
                definitions,
                format!(
                    "distinct !DICompositeType(tag: DW_TAG_enumeration_type, name: {}, size: 8, align: 8, baseType: !{base}, elements: !{elements})",
                    quote(&format!("{display}.$empty"))
                ),
            );
            let mut members = Vec::new();
            if let Some(payload) = payload {
                members.push((
                    Member::new("$payload", payload, storage_size, storage_alignment),
                    0,
                ));
            }
            members.push((Member::new("$empty", empty_field, 1, 1), 0));
            let node = *next;
            *next += 1;
            let definition = composite(
                "DW_TAG_structure_type",
                node,
                &quote(&format!("{display}.node")),
                (storage_size, storage_alignment),
                members,
                next,
                definitions,
            );
            definitions.push(format!("!{node} = {definition}"));
            let pointer = self.pointer_to(node, next, definitions);
            return format!(
                "!DIDerivedType(tag: DW_TAG_typedef, name: {}, baseType: !{pointer})",
                quote(display)
            );
        }
        let tag = self.tag_type(
            (union, arguments),
            ty,
            &format!("{display}.$tag"),
            module,
            next,
            definitions,
        );
        let tag = metadata(next, definitions, tag);
        let tag_bytes = tag_width(ty, module);
        let has_header = matches!(rec_layout, Some(super::recursive::NodeLayout::Generic));
        let header = if has_header { 3 * pointer } else { 0 };
        let mut members = Vec::new();
        if has_header {
            let opaque = self.opaque_pointer(next, definitions);
            for (index, field) in ["next", "drop", "clone"].into_iter().enumerate() {
                members.push((
                    Member::new(field, opaque, pointer, pointer),
                    index * pointer,
                ));
            }
        }
        members.push((Member::new("$tag", tag, tag_bytes, tag_bytes), header));
        let payload_offset = (header + tag_bytes).next_multiple_of(storage_alignment);
        if let Some(payload) = payload {
            members.push((
                Member::new("$payload", payload, storage_size, storage_alignment),
                payload_offset,
            ));
        }
        if !recursive {
            let (size, alignment) = layout(ty, module, self.wasm);
            return composite(
                "DW_TAG_structure_type",
                *self.types.get(ty).unwrap(),
                &quote(display),
                (size, alignment),
                members,
                next,
                definitions,
            );
        }
        // The node `{ ptr, ptr, ptr, i32, payload }` (generic) or `{ i32, payload }` (headerless
        // tagged) of `emit_program`'s type definitions.
        let node = *next;
        *next += 1;
        let alignment = if has_header {
            pointer.max(storage_alignment)
        } else {
            tag_bytes.max(storage_alignment)
        };
        let definition = composite(
            "DW_TAG_structure_type",
            node,
            &quote(&format!("{display}.node")),
            (
                (payload_offset + storage_size).next_multiple_of(alignment),
                alignment,
            ),
            members,
            next,
            definitions,
        );
        definitions.push(format!("!{node} = {definition}"));
        let pointer = self.pointer_to(node, next, definitions);
        format!(
            "!DIDerivedType(tag: DW_TAG_typedef, name: {}, baseType: !{pointer})",
            quote(display)
        )
    }

    /// The `$payload` C union of the union `union`, which has a member for each case with a
    /// payload, in `storage` bytes `(size, alignment)`; none for a union without payloads. The
    /// members of an anonymous union (A24) are named by their types, as `case_names` says.
    fn payload_union(
        &mut self,
        (union, arguments): (usize, &[Type]),
        display: &str,
        storage: (usize, usize),
        module: &CheckedModule,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> Option<usize> {
        let payloads: Vec<_> = case_names(union, arguments, module)
            .into_iter()
            .zip(module.types().union_payloads(union, arguments))
            .filter_map(|(case, payload)| Some((case, payload?)))
            .collect();
        if payloads.is_empty() {
            return None;
        }
        let id = *next;
        *next += 1;
        let members = payloads
            .iter()
            .map(|(case, payload)| {
                let (size, alignment) = layout(payload, module, self.wasm);
                let member = self.ty(payload, module, next, definitions);
                (Member::new(case, member, size, alignment), 0)
            })
            .collect();
        let definition = composite(
            "DW_TAG_union_type",
            id,
            &quote(&format!("{display}.$payload")),
            storage,
            members,
            next,
            definitions,
        );
        definitions.push(format!("!{id} = {definition}"));
        Some(id)
    }

    /// The structure of a union with a niche (PM01): `$payload`, the C union of its one payload at
    /// offset 0, and `$niche`, the field that tells the cases apart, overlaid on it. `$niche` is an
    /// enumeration over the integer that holds the niche, with one enumerator, the nullary case,
    /// at the value that stands for it: a payload is every other value. The formatter of
    /// `scripts/lldb` and `tsuzuri.natvis` read the case from it.
    fn niche_union_type(
        &mut self,
        (union, arguments): (usize, &[Type]),
        (ty, display): (&Type, &str),
        (niche, some, nullary): (&NicheInfo, usize, &[(usize, bool)]),
        module: &CheckedModule,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> String {
        let (size, alignment) = layout(ty, module, self.wasm);
        // Only emit the single non-trivial payload case inside `$payload` so LLDB's `niche_case`
        // sees `GetNumChildren() == 1` even when a `unit`-payload case shares the niche.
        let payload = {
            let names = case_names(union, arguments, module);
            let payloads = module.types().union_payloads(union, arguments);
            payloads[some].as_ref().map(|payload_ty| {
                let id = *next;
                *next += 1;
                let (psize, palign) = layout(payload_ty, module, self.wasm);
                let member = self.ty(payload_ty, module, next, definitions);
                let definition = composite(
                    "DW_TAG_union_type",
                    id,
                    &quote(&format!("{display}.$payload")),
                    (size, alignment),
                    vec![(Member::new(&names[some], member, psize, palign), 0)],
                    next,
                    definitions,
                );
                definitions.push(format!("!{id} = {definition}"));
                id
            })
        };
        let integer = match niche.kind {
            NicheKind::NegativeLength { .. } => Type::Integer(64, true),
            NicheKind::NullPointer => Type::Integer(64, false),
            NicheKind::NullDescriptor => Type::Integer(8 * self.pointer() as u16, false),
            NicheKind::ByteRange { .. } => Type::Integer(8, false),
            NicheKind::IntRange(int_niche) => Type::Integer(int_niche.bits, int_niche.signed),
        };
        let Type::Integer(bits, _) = integer else {
            unreachable!("a niche is an integer")
        };
        let bits = usize::from(bits);
        self.ty(&integer, module, next, definitions);
        let base = self.bases[&integer];
        let names = case_names(union, arguments, module);
        let enumerators: Vec<usize> = nullary
            .iter()
            .enumerate()
            .map(|(slot, &(case_id, _))| {
                let val: i128 = match niche.kind {
                    NicheKind::NegativeLength { base } => i128::from(base - slot as i64),
                    NicheKind::NullPointer | NicheKind::NullDescriptor => 0,
                    NicheKind::ByteRange { unused_start, .. } => {
                        i128::from(unused_start) + slot as i128
                    }
                    NicheKind::IntRange(int_niche) => int_niche.sentinel_value(slot),
                };
                metadata(
                    next,
                    definitions,
                    format!(
                        "!DIEnumerator(name: {}, value: {val})",
                        quote(&names[case_id])
                    ),
                )
            })
            .collect();
        let elements = list(&enumerators, next, definitions);
        let field = metadata(
            next,
            definitions,
            format!(
                "distinct !DICompositeType(tag: DW_TAG_enumeration_type, name: {}, size: {bits}, align: {bits}, baseType: !{base}, elements: !{elements})",
                quote(&format!("{display}.$niche"))
            ),
        );
        let mut members = Vec::new();
        if let Some(payload) = payload {
            members.push((Member::new("$payload", payload, size, alignment), 0));
        }
        members.push((
            Member::new("$niche", field, bits / 8, bits / 8),
            niche.byte_offset,
        ));
        composite(
            "DW_TAG_structure_type",
            *self.types.get(ty).unwrap(),
            &quote(display),
            (size, alignment),
            members,
            next,
            definitions,
        )
    }

    /// The definition of the enumeration named `name` of the tag of the union `ty`, with an
    /// enumerator per case.
    fn tag_type(
        &mut self,
        (union, arguments): (usize, &[Type]),
        ty: &Type,
        name: &str,
        module: &CheckedModule,
        next: &mut usize,
        definitions: &mut Vec<String>,
    ) -> String {
        let bits = 8 * tag_width(ty, module);
        let integer = Type::Integer(bits as u16, bits == 32);
        self.ty(&integer, module, next, definitions);
        let base = self.bases[&integer];
        let enumerators: Vec<_> = case_names(union, arguments, module)
            .iter()
            .enumerate()
            .map(|(value, case)| {
                metadata(
                    next,
                    definitions,
                    format!("!DIEnumerator(name: {}, value: {value})", quote(case)),
                )
            })
            .collect();
        let elements = list(&enumerators, next, definitions);
        format!(
            "distinct !DICompositeType(tag: DW_TAG_enumeration_type, name: {}, size: {bits}, align: {bits}, baseType: !{base}, elements: !{elements})",
            quote(name)
        )
    }
}

/// The names of the cases of the union `union` with `arguments`, in tag order: the declared names,
/// or for an anonymous union (A24) its members as `Type::display` writes them (`i64`, `string`),
/// never the synthesized cases. The members are distinct types with distinct displays, so the
/// names are distinct; the enumerators of `$tag` and the members of `$payload` share them, which
/// the formatter of `scripts/lldb` relies on to find the payload of the active case.
fn case_names(union: usize, arguments: &[Type], module: &CheckedModule) -> Vec<String> {
    let declaration = &module.unions[union];
    if declaration.is_anonymous() && arguments.len() == declaration.cases.len() {
        let types = module.types();
        return arguments
            .iter()
            .map(|member| member.display(&types))
            .collect();
    }
    declaration
        .cases
        .iter()
        .map(|(case, _)| case.clone())
        .collect()
}

impl Member {
    fn new(name: &str, ty: usize, size: usize, alignment: usize) -> Self {
        Self {
            name: name.to_owned(),
            ty,
            size,
            alignment,
        }
    }
}

/// The definition of composite type `id` named `name` (quoted), of `(size, alignment)` in
/// bytes, whose members are at the given byte offsets.
fn composite(
    tag: &str,
    id: usize,
    name: &str,
    (size, alignment): (usize, usize),
    members: Vec<(Member, usize)>,
    next: &mut usize,
    definitions: &mut Vec<String>,
) -> String {
    let members: Vec<_> = members
        .into_iter()
        .map(|(member, offset)| {
            metadata(next, definitions, format!(
                "!DIDerivedType(tag: DW_TAG_member, name: {}, scope: !{id}, baseType: !{}, size: {}, align: {}, offset: {})",
                quote(&member.name),
                member.ty,
                member.size * 8,
                member.alignment * 8,
                offset * 8
            ))
        })
        .collect();
    let elements = list(&members, next, definitions);
    format!(
        "distinct !DICompositeType(tag: {tag}, name: {name}, size: {}, align: {}, elements: !{elements})",
        size * 8,
        alignment * 8
    )
}

/// The metadata tuple of `ids`.
fn list(ids: &[usize], next: &mut usize, definitions: &mut Vec<String>) -> usize {
    metadata(
        next,
        definitions,
        format!(
            "!{{{}}}",
            ids.iter()
                .map(|id| format!("!{id}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )
}

/// The members of a structure that `DebugContext::ty` builds from Tsuzuri types.
fn fields(ty: &Type, module: &CheckedModule) -> Vec<(String, Type)> {
    let sequence = |element: Type| {
        vec![
            ("data".into(), Type::Reference(Box::new(element), false)),
            ("length".into(), Type::I64),
        ]
    };
    match ty {
        Type::Record(id, arguments) => module.records[*id]
            .fields
            .iter()
            .map(|(name, _)| name.clone())
            .zip(module.types().record_fields(*id, arguments))
            .collect(),
        Type::Tuple(elements) => elements
            .iter()
            .enumerate()
            .map(|(index, ty)| (index.to_string(), ty.clone()))
            .collect(),
        Type::Rational(bits) => vec![
            ("num".into(), Type::Integer(*bits, true)),
            ("den".into(), Type::Integer(*bits, true)),
        ],
        // A16 D11: a structure with members `0` to `N-1`, as a tuple.
        Type::FixedArray(element, _) => (0..fixed_length(ty))
            .map(|index| (index.to_string(), (**element).clone()))
            .collect(),
        Type::String => sequence(Type::Integer(16, false)),
        Type::Utf8String => sequence(Type::Integer(8, false)),
        Type::Array(element) => sequence((**element).clone()),
        Type::Reference(..) if ty.slice_element().is_some() => {
            sequence(ty.slice_element().unwrap().clone())
        }
        Type::Reference(inner, false) if **inner == Type::Utf8String => {
            sequence(Type::Integer(8, false))
        }
        Type::Vec(element) => {
            let mut result = sequence((**element).clone());
            result.push(("capacity".into(), Type::I64));
            result
        }
        _ => Vec::new(),
    }
}

fn aggregate(
    types: impl IntoIterator<Item = Type>,
    module: &CheckedModule,
    wasm: bool,
) -> (usize, usize) {
    let mut size: usize = 0;
    let mut alignment = 1;
    for ty in types {
        let (field_size, field_alignment) = layout(&ty, module, wasm);
        size = size.next_multiple_of(field_alignment) + field_size;
        alignment = alignment.max(field_alignment);
    }
    (size.next_multiple_of(alignment), alignment)
}

fn layout(ty: &Type, module: &CheckedModule, wasm: bool) -> (usize, usize) {
    let pointer = if wasm { 4 } else { 8 };
    match ty {
        Type::Simd(vector) => (vector.bytes(), vector.bytes()),
        Type::Integer(bits, _)
        | Type::Binary(bits)
        | Type::Decimal(bits)
        | Type::FixedPoint(bits, _) => (usize::from(*bits) / 8, usize::from(*bits) / 8),
        Type::Rational(bits) => {
            let comp = usize::from(*bits) / 8;
            (comp * 2, comp)
        }
        Type::Bool | Type::Unit => (1, 1),
        Type::Char => (2, 2),
        Type::Utf8Char => (4, 4),
        Type::Array(_) | Type::List(_) | Type::String | Type::Utf8String => (16, 8),
        Type::Vec(_) => (24, 8),
        Type::Reference(..) if ty.is_descriptor_ref() => (16, 8),
        Type::Reference(..) | Type::Handle(..) | Type::FnPtr(_) | Type::Shared(..) => {
            (pointer, pointer)
        }
        Type::Function(..) | Type::Once(_) => (2 * pointer, pointer),
        Type::Dyn(_) => (2 * pointer, pointer),
        Type::Record(id, _) if module.records[*id].packed.is_some() => {
            let bytes = module.records[*id].packed.as_ref().unwrap().backing.bytes();
            (bytes, bytes)
        }
        Type::Record(..) => aggregate(
            super::layout::physical_fields(ty, module)
                .into_iter()
                .map(|(_, field)| field)
                .chain(drop_flag(ty, module).map(|_| Type::Integer(8, false))),
            module,
            wasm,
        ),
        Type::Tuple(elements) => aggregate(elements.iter().cloned(), module, wasm),
        Type::FixedArray(element, _) => {
            let (size, alignment) = layout(element, module, wasm);
            (
                size.next_multiple_of(alignment) * fixed_length(ty),
                alignment,
            )
        }
        Type::Union(..) if module.types().recursive(ty) => (pointer, pointer),
        Type::Union(id, arguments) => {
            let tag = tag_width(ty, module);
            match union_layout(*id, arguments, module) {
                UnionLayout::Enum => (tag, tag),
                UnionLayout::Common(payload) => aggregate(
                    [Type::Integer(8 * tag as u16, false), payload]
                        .into_iter()
                        .chain(drop_flag(ty, module).map(|_| Type::Integer(8, false))),
                    module,
                    wasm,
                ),
                UnionLayout::General { unit, units } => {
                    let flag = usize::from(drop_flag(ty, module).is_some());
                    let alignment = tag.max(unit);
                    (
                        (tag.next_multiple_of(unit) + unit * units + flag)
                            .next_multiple_of(alignment),
                        alignment,
                    )
                }
                UnionLayout::Niche { payload, .. } => layout(&payload, module, wasm),
                UnionLayout::TagInPadding {
                    unit,
                    units,
                    flat_payload,
                    ..
                } => match flat_payload {
                    Some((payload, tag_field)) => {
                        let fields = layout::flat_payload_field_types(&payload, module);
                        let mut parts = Vec::with_capacity(fields.len() + 1);
                        for (index, field) in fields.into_iter().enumerate() {
                            if index == tag_field {
                                parts.push(Type::Integer(8 * tag as u16, false));
                            }
                            parts.push(field);
                        }
                        if tag_field == parts.len() {
                            parts.push(Type::Integer(8 * tag as u16, false));
                        }
                        aggregate(parts, module, wasm)
                    }
                    None => (unit * units, unit),
                },
            }
        }
        _ => (0, 1),
    }
}

impl Globals {
    /// Whether the program carries debug information and is not optimized.
    pub(super) fn debug_unoptimized(&self) -> bool {
        self.debug.as_ref().is_some_and(|debug| !debug.optimized)
    }

    pub(super) fn debug_subprogram(
        &mut self,
        module: &CheckedModule,
        function: &CheckedFunction,
        function_id: usize,
        symbol: &str,
        artificial: bool,
    ) -> Option<usize> {
        self.debug.as_mut()?.subprogram(
            module,
            function,
            function_id,
            &self.function_names,
            symbol,
            artificial,
            &mut self.next_metadata,
            &mut self.definitions,
        )
    }

    pub(super) fn debug_location(&mut self, scope: usize, span: Span) -> Option<usize> {
        self.debug
            .as_mut()?
            .location(scope, span, &mut self.next_metadata, &mut self.definitions)
    }

    pub(super) fn debug_variable(
        &mut self,
        module: &CheckedModule,
        scope: usize,
        local: &Local,
        parameter: Option<usize>,
    ) -> Option<(usize, usize)> {
        let context = self.debug.as_mut()?;
        let (file, line, _) = context.source(local.span)?;
        let ty = context.ty(
            &local.ty,
            module,
            &mut self.next_metadata,
            &mut self.definitions,
        );
        let arg = parameter.map_or_else(String::new, |index| format!(", arg: {index}"));
        let variable = metadata(
            &mut self.next_metadata,
            &mut self.definitions,
            format!(
                "!DILocalVariable(name: {}{arg}, scope: !{scope}, file: !{file}, line: {line}, type: !{ty})",
                quote(&local.name)
            ),
        );
        let location = context.location(
            scope,
            local.span,
            &mut self.next_metadata,
            &mut self.definitions,
        )?;
        Some((variable, location))
    }
}
