use tsuzuri::driver::{BuildOptions, Emit};

#[test]
fn debug_options_are_opt_in_and_reject_header_output() {
    assert!(!BuildOptions::default().debug_info);
    let options = BuildOptions {
        debug_info: true,
        emit: Emit::Llvm,
        ..BuildOptions::default()
    };
    options.validate().unwrap();
    assert_eq!(
        BuildOptions {
            emit: Emit::Header,
            ..options
        }
        .validate()
        .unwrap_err()
        .code,
        "E2000"
    );
}

#[test]
fn debug_metadata_is_deterministic_and_keeps_source_types() {
    use tsuzuri::{analyze, llvm, trap::TrapSource};
    let source = "record Point { x: i64, label: string }\nexport def answer :: i64 -> i64\nfn answer input = { let point = Point { x: input + 2, label: \"value\" }; point.x }";
    let module = analyze(source).unwrap();
    let sources = [TrapSource {
        path: "sources/Main.tz",
        text: source,
    }];
    for wasm in [false, true] {
        let options = llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        };
        let plain = llvm::emit_with_options(&module, options).unwrap();
        assert!(!plain.contains("!DICompileUnit"));
        for traps in [false, true] {
            let first =
                llvm::emit_with_debug_info(&module, options, &sources, false, traps).unwrap();
            let second =
                llvm::emit_with_debug_info(&module, options, &sources, false, traps).unwrap();
            assert_eq!(first.ir, second.ir);
            for expected in [
                "!DICompileUnit",
                "!DISubprogram",
                "!DILocation(line: 3",
                "!DILocalVariable(name: \"input\"",
                "!DILocalVariable(name: \"point\"",
                "DW_TAG_member, name: \"label\"",
                "@llvm.dbg.declare",
            ] {
                assert!(first.ir.contains(expected), "{expected}");
            }
            assert_eq!(
                first
                    .ir
                    .matches("!DICompositeType(tag: DW_TAG_structure_type, name: \"Main.Point\"")
                    .count(),
                1
            );
        }
    }
}

/// The `-g` IR of `source` as `Main.tz`, emitted twice to check that it is deterministic.
fn debug_ir(source: &str, entry: tsuzuri::llvm::Entry, wasm: bool) -> String {
    use tsuzuri::{analyze, llvm, trap::TrapSource};
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let sources = [TrapSource {
        path: "sources/Main.tz",
        text: source,
    }];
    let options = llvm::EmitOptions {
        entry,
        wasm,
        debug_output: false,
        runtime_objects: false,
        wasm_simd128: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    };
    let first = llvm::emit_with_debug_info(&module, options, &sources, false, false)
        .unwrap()
        .ir;
    let second = llvm::emit_with_debug_info(&module, options, &sources, false, false)
        .unwrap()
        .ir;
    assert_eq!(first, second);
    first
}

#[test]
fn debug_subprogram_names_are_readable() {
    let source = "def twice :: Add<'a> -> 'a = \\v -> v + v\nexport def answer :: i64 -> i64\nfn answer input =\n    let add = \\offset -> input + offset\n    let small = twice 2.0\n    tzroutine { let _started = input }\n    let next = Owned.function (\\value -> value)\n    let waited = Owned.call (ref next) input\n    add (twice waited) + (small as i64)\n\nanswer 40\n";
    for wasm in [false, true] {
        for entry in [tsuzuri::llvm::Entry::Library, tsuzuri::llvm::Entry::Console] {
            let ir = debug_ir(source, entry, wasm);
            assert!(!ir.contains("linkageName:"), "{ir}");
            assert_eq!(
                ir.matches("!DISubprogram(name: \"Main.answer\",").count(),
                1
            );
            // Both instances of the generic function take its source name.
            assert_eq!(ir.matches("!DISubprogram(name: \"Main.twice\",").count(), 2);
            assert!(
                !ir.lines()
                    .any(|line| line.contains("!DISubprogram(") && line.contains("$mono")),
                "{ir}"
            );
            assert!(ir.contains("!DISubprogram(name: \"Main.answer.lambda@4:15\","));
            assert!(ir.contains("!DISubprogram(name: \"Main.answer.tzroutine@6:5\","));
            // Glue such as the builtin wrapper of `Owned.call` has no source, so no subprogram.
            assert!(ir.contains("define internal fastcc i64 @tz.fn.$builtin.Owned.call."));
            assert!(!ir.contains("!DISubprogram(name: \"$builtin."), "{ir}");
            // The export and entry wrappers take their symbol names and are artificial.
            let mut wrappers = vec!["tz_answer"];
            if entry == tsuzuri::llvm::Entry::Console {
                wrappers.push("main");
            }
            for wrapper in &wrappers {
                let prefix = format!("!DISubprogram(name: \"{wrapper}\",");
                let line = ir
                    .lines()
                    .find(|line| line.contains(&prefix))
                    .unwrap_or_else(|| panic!("{prefix}\n{ir}"));
                assert!(line.contains("flags: DIFlagArtificial, spFlags:"), "{line}");
            }
            assert_eq!(ir.matches("DIFlagArtificial").count(), wrappers.len());
        }
    }
}

#[test]
fn debug_binding_stores_use_declaration_lines() {
    let source = "export def answer :: i64 -> i64\nfn answer input =\n    let first = input + 1\n    let second = first * 2\n    second + first\n";
    for wasm in [false, true] {
        let ir = debug_ir(source, tsuzuri::llvm::Entry::Library, wasm);
        let body = ir
            .split("@tz.fn.Main.answer(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        // The ids of the locations at each `line:column`.
        let locations = |line: usize, column: usize| -> Vec<String> {
            let prefix = format!(" = !DILocation(line: {line}, column: {column}, ");
            ir.lines()
                .filter(|text| text.contains(&prefix))
                .map(|text| text.split(' ').next().unwrap().to_owned())
                .collect()
        };
        for (line, column) in [(3, 9), (4, 9)] {
            let ids = locations(line, column);
            assert!(
                body.lines()
                    .any(|text| text.trim_start().starts_with("store i64 ")
                        && ids.iter().any(|id| text.ends_with(&format!(", !dbg {id}")))),
                "no binding store at {line}:{column}\n{body}"
            );
        }
        // The parameter's store belongs to the prologue, like Clang's.
        let parameter = body
            .lines()
            .find(|text| text.trim_start().starts_with("store i64 %p0, "))
            .unwrap();
        assert!(!parameter.contains("!dbg"), "{parameter}");
    }
}

#[test]
fn debug_scalars_and_pointers_use_tsuzuri_shapes() {
    let source = "export def answer :: i64 -> i64\nfn answer input =\n    let letter = 'A'\n    let wide = u8'\\u{e9}'\n    let chain = [|input, 2|]\n    let add = \\offset -> input + offset\n    let nothing = ()\n    let marks = (if letter == 'A' then 1 else 0) + (if wide == u8'\\u{e9}' then 1 else 0)\n    add chain.length + marks\n";
    for wasm in [false, true] {
        let ir = debug_ir(source, tsuzuri::llvm::Entry::Library, wasm);
        for expected in [
            "DW_TAG_typedef, name: \"i64\"",
            "DW_TAG_typedef, name: \"char\"",
            "DW_TAG_typedef, name: \"utf8char\"",
            "DW_TAG_typedef, name: \"unit\"",
            "!DIBasicType(name: \"char\", size: 16, encoding: DW_ATE_UTF)",
            "!DIBasicType(name: \"utf8char\", size: 32, encoding: DW_ATE_UTF)",
            "!DISubroutineType(types: !{null})",
            "DW_TAG_member, name: \"code\"",
        ] {
            assert!(ir.contains(expected), "{expected}\n{ir}");
        }
        assert!(!ir.contains("name: \"ref unit\""), "{ir}");
        // bool keeps its base type, which debuggers already show as `bool`.
        assert!(!ir.contains("DW_TAG_typedef, name: \"bool\""));
    }
}

/// A function value is a pointer to its static descriptor and its environment (PM02), and the
/// descriptor holds the code that it calls and the entries that clone and drop its environment.
#[test]
fn debug_function_values_show_their_descriptor_and_environment() {
    let source = "export def answer :: i64 -> i64\nfn answer input =\n    let add = \\offset -> input + offset\n    add 2\n";
    for wasm in [false, true] {
        let ir = debug_ir(source, tsuzuri::llvm::Entry::Library, wasm);
        let pointer = if wasm { 32 } else { 64 };
        let owner = "i64 -> i64";
        assert!(
            ir.contains(&format!(
                "DW_TAG_structure_type, name: \"{owner}\", size: {}, align: {pointer},",
                2 * pointer
            )),
            "{ir}"
        );
        assert_eq!(member_names(&ir, owner), ["descriptor", "environment"]);
        assert_eq!(member_offset(&ir, owner, "descriptor"), 0);
        assert_eq!(member_offset(&ir, owner, "environment"), pointer);
        let entries = "closure.descriptor";
        assert_eq!(member_names(&ir, entries), ["code", "clone", "drop"]);
        for (index, member) in ["code", "clone", "drop"].into_iter().enumerate() {
            assert_eq!(member_offset(&ir, entries, member), index * pointer);
        }
        // The `descriptor` member points to that structure, and `code` to a function type.
        let marker = format!("!DICompositeType(tag: DW_TAG_structure_type, name: \"{entries}\",");
        let id = ir
            .lines()
            .find(|line| line.contains(&marker))
            .and_then(|line| line.split(' ').next())
            .unwrap();
        assert!(
            ir.contains(&format!(
                "!DIDerivedType(tag: DW_TAG_pointer_type, baseType: {id}, size: {pointer})"
            )),
            "{ir}"
        );
        assert_eq!(ir.matches(&marker).count(), 1, "one descriptor type: {ir}");
    }
}

/// Native code inlines a lambda's worker into the calls of a known closure when the build is optimized
/// (PM02), but a debugger still steps into the worker of an unoptimized build; the adapters, which
/// carry no debug information, inline in both. WebAssembly inlines none of them by attribute.
#[test]
fn debug_builds_without_optimization_keep_lambda_workers_out_of_line() {
    use tsuzuri::{analyze, llvm, trap::TrapSource};
    let source = "export def answer :: i64 -> i64\nfn answer input =\n    let add = \\offset -> input + offset\n    add 2\n";
    let module = analyze(source).unwrap();
    let sources = [TrapSource {
        path: "sources/Main.tz",
        text: source,
    }];
    for wasm in [false, true] {
        let options = llvm::EmitOptions {
            entry: llvm::Entry::Library,
            wasm,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        };
        for optimized in [false, true] {
            let ir = llvm::emit_with_debug_info(&module, options, &sources, optimized, false)
                .unwrap()
                .ir;
            let defined = |marker: &str| {
                ir.lines()
                    .filter(|line| line.starts_with("define internal ") && line.contains(marker))
                    .collect::<Vec<_>>()
            };
            let workers = defined("@tz.fn.$lambda.");
            assert_eq!(workers.len(), 1, "{ir}");
            assert_eq!(
                workers[0].contains(" alwaysinline"),
                optimized && !wasm,
                "{ir}"
            );
            let adapters = defined("@tz.apply.");
            assert!(!adapters.is_empty());
            for line in adapters {
                assert_eq!(line.contains(" nounwind alwaysinline "), !wasm, "{line}");
            }
        }
    }
}

/// The `offset:` in bits of member `member` of the composite type named `owner`.
fn member_offset(ir: &str, owner: &str, member: &str) -> usize {
    member_field(ir, owner, member, "offset: ")
}

/// The `size:` in bits of member `member` of the composite type named `owner`.
fn member_size(ir: &str, owner: &str, member: &str) -> usize {
    member_field(ir, owner, member, "size: ")
}

fn member_field(ir: &str, owner: &str, member: &str, field: &str) -> usize {
    let marker = format!("!DICompositeType(tag: DW_TAG_structure_type, name: \"{owner}\",");
    let owner = ir
        .lines()
        .find(|line| line.contains(&marker))
        .unwrap_or_else(|| panic!("{marker}\n{ir}"));
    let id = owner.split(' ').next().unwrap();
    let scope = format!("name: \"{member}\", scope: {id},");
    let line = ir
        .lines()
        .find(|line| line.contains("DW_TAG_member") && line.contains(&scope))
        .unwrap_or_else(|| panic!("{scope}\n{ir}"));
    line.split(field)
        .nth(1)
        .unwrap()
        .split([',', ')'])
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

const UNIONS: &str = "union Shape = Empty | Circle of f64 | Rect of f64 * f64\nunion Color = Red | Green\nunion Tree = Leaf | Node of Tree * i64 * Tree\nunion Expr = Lit of i64 | Add of Expr * Expr | Neg of Expr\nunion Even = EZero | ESucc of Odd\nunion Odd = OSucc of Even\n\nexport def answer :: i64 -> i64\nfn answer input =\n    let color = Green\n    let shape = Rect (1.5, 2.0)\n    let tree = Node (Leaf, input, Leaf)\n    let expr = Add (Lit input, Neg (Lit 1))\n    let even = ESucc (OSucc EZero)\n    let maybe = Maybe.Some input\n    let chain = [|input, 2|]\n    let size = match shape with | Rect (w, _) -> w as i64 | _ -> 0\n    let leaf = match tree with | Node (_, value, _) -> value | Leaf -> 0\n    let e_val = match expr with | Lit value -> value | _ -> 1\n    let m_val = match even with | EZero -> 0 | ESucc _ -> 1\n    let first = match color with | Green -> 1 | Red -> 0\n    size + leaf + e_val + m_val + first + Maybe.or 0 maybe + chain.length\n";

/// The names of the members of the structure named `owner`, in the order the debug info lists them.
fn member_names(ir: &str, owner: &str) -> Vec<String> {
    let marker = format!("!DICompositeType(tag: DW_TAG_structure_type, name: \"{owner}\",");
    let line = ir
        .lines()
        .find(|line| line.contains(&marker))
        .unwrap_or_else(|| panic!("{marker}\n{ir}"));
    let elements = line
        .split("elements: ")
        .nth(1)
        .unwrap()
        .trim_end_matches(')');
    let list = ir
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{elements} = !{{")))
        .unwrap_or_else(|| panic!("{elements}\n{ir}"));
    list.trim_end_matches('}')
        .split(", ")
        .map(|id| {
            let line = ir
                .lines()
                .find(|line| line.starts_with(&format!("{id} = ")))
                .unwrap();
            line.split("name: \"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect()
}

#[test]
fn debug_record_members_stay_declared_and_take_the_stored_offsets() {
    let source = "record Mixed { flag: bool, count: i64, tag: i8, ratio: f64 }\nrecord Pair { small: i8, wide: i64 }\nexport def answer :: i64 -> i64\nfn answer n =\n    let mixed = Mixed { flag: n > 0, count: n, tag: 3, ratio: 1.5 }\n    let pair = Pair { small: 1, wide: 2 }\n    mixed.count + mixed.tag as i64 + pair.wide\n";
    for wasm in [false, true] {
        let ir = debug_ir(source, tsuzuri::llvm::Entry::Library, wasm);
        // The record is stored as { count, ratio, flag, tag }: 8 + 8 + 1 + 1 bytes, 24 with padding.
        let owner = "Main.Mixed";
        assert!(
            ir.contains(&format!(
                "DW_TAG_structure_type, name: \"{owner}\", size: 192, align: 64,"
            )),
            "{ir}"
        );
        assert_eq!(member_offset(&ir, owner, "count"), 0);
        assert_eq!(member_offset(&ir, owner, "ratio"), 64);
        assert_eq!(member_offset(&ir, owner, "flag"), 128);
        assert_eq!(member_offset(&ir, owner, "tag"), 136);
        // A debugger still lists the fields in the order they were declared.
        assert_eq!(member_names(&ir, owner), ["flag", "count", "tag", "ratio"]);
        // A record that needs no reordering has the offsets of its declared order.
        assert_eq!(member_offset(&ir, "Main.Pair", "small"), 0);
        assert_eq!(member_offset(&ir, "Main.Pair", "wide"), 64);
    }
}

#[test]
fn debug_unions_expose_cases_and_payloads() {
    for wasm in [false, true] {
        let ir = debug_ir(UNIONS, tsuzuri::llvm::Entry::Library, wasm);
        for expected in [
            "DW_TAG_enumeration_type, name: \"Main.Color\"",
            "!DIEnumerator(name: \"Green\", value: 1)",
            "DW_TAG_enumeration_type, name: \"Main.Shape.$tag\"",
            "DW_TAG_member, name: \"$tag\"",
            "DW_TAG_union_type, name: \"Main.Shape.$payload\"",
            "DW_TAG_member, name: \"Rect\"",
            "DW_TAG_member, name: \"Circle\"",
            "DW_TAG_structure_type, name: \"Main.Tree.node\"",
            "DW_TAG_enumeration_type, name: \"Main.Tree.$empty\"",
            "DW_TAG_typedef, name: \"Main.Tree\"",
            "DW_TAG_structure_type, name: \"Main.Expr.node\"",
            "DW_TAG_structure_type, name: \"Main.Even.node\"",
            "DW_TAG_union_type, name: \"Maybe<i64>.$payload\"",
            "DW_TAG_structure_type, name: \"[|i64|].chunk\"",
        ] {
            assert!(ir.contains(expected), "{expected}\n{ir}");
        }
        // A nullary case has no payload member.
        assert!(!ir.contains("DW_TAG_member, name: \"Empty\""));
        assert!(!ir.contains("DW_TAG_member, name: \"Leaf\""));
    }
}

#[test]
fn debug_union_offsets_match_storage() {
    // Offsets in bits from `union_layout` and recursive node layouts:
    // - `Tree` (HeaderlessTagless): `{ payload }` (`$payload` and `$empty` overlaid at offset 0).
    // - `Expr` (HeaderlessTagged): `{ i32, payload }` (`$tag` at 0, `$payload` at 64).
    // - `Even` (Generic, mutually recursive): `{ ptr, ptr, ptr, i32, payload }`.
    for (wasm, generic_tag, generic_payload) in [(false, 192, 256), (true, 96, 128)] {
        let ir = debug_ir(UNIONS, tsuzuri::llvm::Entry::Library, wasm);
        // `General`: payloads of different LLVM types share `[2 x i64]` after the one-byte tag,
        // aligned to the largest payload alignment (8): 64 bits in, and 24 bytes in all.
        assert_eq!(member_offset(&ir, "Main.Shape", "$tag"), 0);
        assert_eq!(member_offset(&ir, "Main.Shape", "$payload"), 64);
        assert!(
            ir.contains("DW_TAG_structure_type, name: \"Main.Shape\", size: 192, align: 64,"),
            "{ir}"
        );
        // `Common`: `{ i8, i64 }`.
        assert_eq!(member_offset(&ir, "Maybe<i64>", "$payload"), 64);
        // Headerless tagless recursive union (`Tree`).
        assert_eq!(member_names(&ir, "Main.Tree.node"), ["$payload", "$empty"]);
        assert_eq!(member_offset(&ir, "Main.Tree.node", "$payload"), 0);
        assert_eq!(member_offset(&ir, "Main.Tree.node", "$empty"), 0);
        // Headerless tagged recursive union (`Expr`).
        assert_eq!(member_names(&ir, "Main.Expr.node"), ["$tag", "$payload"]);
        assert_eq!(member_offset(&ir, "Main.Expr.node", "$tag"), 0);
        assert_eq!(member_offset(&ir, "Main.Expr.node", "$payload"), 64);
        // Mutually recursive generic-header union (`Even`).
        assert_eq!(member_offset(&ir, "Main.Even.node", "next"), 0);
        assert_eq!(member_offset(&ir, "Main.Even.node", "$tag"), generic_tag);
        assert_eq!(
            member_offset(&ir, "Main.Even.node", "$payload"),
            generic_payload
        );
        // The list chunk `{ ptr, i64, i64, [0 x i64] }`: a header of 24 bytes on both targets.
        for (member, offset) in [("next", 0), ("rest", 64), ("capacity", 128), ("slots", 192)] {
            assert_eq!(member_offset(&ir, "[|i64|].chunk", member), offset);
        }
    }
}

#[test]
fn debug_union_tags_have_their_stored_width() {
    for wasm in [false, true] {
        let ir = debug_ir(UNIONS, tsuzuri::llvm::Entry::Library, wasm);
        // A union of at most 256 cases stores its tag in one byte, both bare (an enumeration of
        // `Color`) and in front of a payload (`$tag` of `Shape` and `Maybe<i64>`).
        assert!(
            ir.contains("DW_TAG_enumeration_type, name: \"Main.Color\", size: 8, align: 8,"),
            "{ir}"
        );
        assert!(
            ir.contains("DW_TAG_enumeration_type, name: \"Main.Shape.$tag\", size: 8, align: 8,"),
            "{ir}"
        );
        assert_eq!(member_size(&ir, "Main.Shape", "$tag"), 8);
        assert_eq!(member_size(&ir, "Maybe<i64>", "$tag"), 8);
        // A 2-case tagless recursive union (`Tree`) stores no tag and overlays `$empty`.
        assert!(
            !ir.contains("DW_TAG_enumeration_type, name: \"Main.Tree.$tag\""),
            "{ir}"
        );
        assert!(
            ir.contains("DW_TAG_enumeration_type, name: \"Main.Tree.$empty\", size: 8, align: 8,"),
            "{ir}"
        );
        // Tagged headerless (`Expr`) and generic-header (`Even`) recursive unions keep an `i32` tag.
        for owner in ["Main.Expr", "Main.Even"] {
            assert!(
                ir.contains(&format!(
                    "DW_TAG_enumeration_type, name: \"{owner}.$tag\", size: 32, align: 32,"
                )),
                "{owner}\n{ir}"
            );
            assert_eq!(member_size(&ir, &format!("{owner}.node"), "$tag"), 32);
        }
    }
}

#[test]
fn debug_niche_unions_overlay_the_niche_on_the_payload() {
    let source = "union Alias = NoAlias | Spelled of string\nexport def answer :: i64 -> i64\nfn answer n =\n    let alias = Spelled \"abc\"\n    let missing: Maybe<string> = None\n    n + (match alias with | Spelled text -> text.length | NoAlias -> 0) + (match missing with | Some _ -> 1 | None -> 0)\n";
    for wasm in [false, true] {
        let ir = debug_ir(source, tsuzuri::llvm::Entry::Library, wasm);
        // The union is its payload `{ ptr, i64 }` of 16 bytes: `$payload`, a C union of the payload
        // case, at offset 0, and `$niche` over the length at offset 8. No tag is stored.
        for owner in ["Main.Alias", "Maybe<string>"] {
            assert!(
                ir.contains(&format!(
                    "DW_TAG_structure_type, name: \"{owner}\", size: 128, align: 64,"
                )),
                "{owner}\n{ir}"
            );
            assert_eq!(member_offset(&ir, owner, "$payload"), 0, "{owner}");
            assert_eq!(member_offset(&ir, owner, "$niche"), 64, "{owner}");
            assert_eq!(member_size(&ir, owner, "$niche"), 64, "{owner}");
            assert!(
                ir.contains(&format!(
                    "DW_TAG_enumeration_type, name: \"{owner}.$niche\", size: 64, align: 64,"
                )),
                "{owner}\n{ir}"
            );
            assert!(!ir.contains(&format!("name: \"{owner}.$tag\"")), "{owner}");
        }
        // The nullary case is the enumerator at the value of the niche, the length -1.
        assert!(ir.contains("!DIEnumerator(name: \"NoAlias\", value: -1)"));
        assert!(ir.contains("!DIEnumerator(name: \"None\", value: -1)"));
        assert!(ir.contains("DW_TAG_member, name: \"Spelled\""));
    }
}

#[test]
fn debug_pointer_niches_overlay_the_null_pointer_on_native_targets_only() {
    let source = "export def answer :: i64 -> i64\nfn answer n =\n    let values = [1, 2, 3]\n    let found = Array.try_findr (\\x -> deref x == n) (ref values)\n    match found with\n    | Some value -> deref value\n    | None -> -1\n";
    let native = debug_ir(source, tsuzuri::llvm::Entry::Library, false);
    let owner = "Maybe<ref i64>";
    // The union is the 8-byte pointer: `$payload` at offset 0 and `$niche` over the same bytes.
    assert!(
        native.contains(&format!(
            "DW_TAG_structure_type, name: \"{owner}\", size: 64, align: 64,"
        )),
        "{native}"
    );
    assert_eq!(member_offset(&native, owner, "$payload"), 0);
    assert_eq!(member_offset(&native, owner, "$niche"), 0);
    assert_eq!(member_size(&native, owner, "$niche"), 64);
    // The nullary case is the enumerator at the value of the niche, the null pointer.
    assert!(native.contains("!DIEnumerator(name: \"None\", value: 0)"));
    assert!(!native.contains(&format!("name: \"{owner}.$tag\"")));
    // WebAssembly keeps the tag in front of the pointer.
    let wasm = debug_ir(source, tsuzuri::llvm::Entry::Library, true);
    assert_eq!(member_offset(&wasm, owner, "$tag"), 0);
    assert!(wasm.contains(&format!("name: \"{owner}.$tag\"")));
    assert!(!wasm.contains(&format!("name: \"{owner}.$niche\"")));
}

/// An option of a function value stores no tag (PM02): `$niche` is the descriptor pointer, which is
/// null for `None`, on every target; the pointer is 4 bytes on wasm32.
#[test]
fn debug_function_value_niches_overlay_the_null_descriptor_on_every_target() {
    let source = "export def answer :: i64 -> i64\nfn answer n =\n    let callback: Maybe<i64 -> i64> = if n > 0 then Maybe.Some (\\x -> x + n) else Maybe.None\n    match callback with\n    | Some f -> f 1\n    | None -> -1\n";
    let owner = "Maybe<i64 -> i64>";
    for (wasm, bits) in [(false, 64), (true, 32)] {
        let ir = debug_ir(source, tsuzuri::llvm::Entry::Library, wasm);
        // The union is the function value itself: two pointers.
        assert!(
            ir.contains(&format!(
                "DW_TAG_structure_type, name: \"{owner}\", size: {}, align: {bits},",
                2 * bits
            )),
            "{ir}"
        );
        assert_eq!(member_offset(&ir, owner, "$payload"), 0);
        assert_eq!(member_offset(&ir, owner, "$niche"), 0);
        assert_eq!(member_size(&ir, owner, "$niche"), bits);
        assert!(
            ir.contains("!DIEnumerator(name: \"None\", value: 0)"),
            "{ir}"
        );
        assert!(
            ir.contains(&format!(
                "DW_TAG_enumeration_type, name: \"{owner}.$niche\", size: {bits}, align: {bits},"
            )),
            "{ir}"
        );
        assert!(!ir.contains(&format!("name: \"{owner}.$tag\"")), "{ir}");
    }
}

#[test]
fn debug_codeview_flag_joins_the_module_flags_for_windows_objects() {
    let source = "export def answer :: i64 -> i64\nfn answer input =\n    let shape: Maybe<i64> = Maybe.Some input\n    Maybe.or 0 shape + 2\n";
    let ir = debug_ir(source, tsuzuri::llvm::Entry::Library, false);
    let windows = tsuzuri::llvm::with_codeview(ir.clone());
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
        .unwrap()
        + 1;
    let flag = format!("\n!{id} = !{{i32 2, !\"CodeView\", i32 1}}\n");
    assert!(windows.contains(&flag), "{windows}");
    let flags = windows
        .lines()
        .find(|line| line.starts_with("!llvm.module.flags = "))
        .unwrap();
    assert!(flags.ends_with(&format!(", !{id}}}")), "{flags}");
    // Only the flag is added, once.
    assert_eq!(
        windows
            .replacen(&flag, "\n", 1)
            .replace(&format!(", !{id}}}"), "}"),
        ir
    );
    assert_eq!(tsuzuri::llvm::with_codeview(windows.clone()), windows);
    let module = tsuzuri::analyze(source).unwrap();
    let plain = tsuzuri::llvm::emit(&module, tsuzuri::llvm::Entry::Library).unwrap();
    assert_eq!(tsuzuri::llvm::with_codeview(plain.clone()), plain);
    // For an MSVC target LLVM writes CodeView, which becomes the PDB, beside the DWARF.
    let directory = std::env::temp_dir().join(format!("tsuzuri-codeview-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("module.ll");
    std::fs::write(&path, &windows).unwrap();
    let clang = std::env::var_os("TSUZURI_CLANG").unwrap_or_else(|| "clang".into());
    for target in ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"] {
        let object = directory.join(format!("{target}.obj"));
        let output = std::process::Command::new(&clang)
            .args(["-x", "ir", "-Wno-override-module", "-O0", "-g", "-c"])
            .arg(format!("--target={target}"))
            .arg(&path)
            .arg("-o")
            .arg(&object)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let bytes = std::fs::read(&object).unwrap();
        for section in [
            &b".debug$S"[..],
            b".debug$T",
            b".debug_info",
            b"Main.answer",
        ] {
            assert!(
                bytes.windows(section.len()).any(|window| window == section),
                "{target}: {}",
                String::from_utf8_lossy(section)
            );
        }
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn debug_test_runner_dispatch_is_an_artificial_subprogram() {
    use tsuzuri::{analyze, llvm, trap::TrapSource};
    let source = "test \"same\" = assert true\ntest \"body\" =\n    let total = 40 + 2\n    assert (total == 42)\n";
    let module =
        analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let sources = [TrapSource {
        path: "sources/Main.tz",
        text: source,
    }];
    for wasm in [false, true] {
        let plain = llvm::TestRunnerOptions {
            wasm,
            ..llvm::TestRunnerOptions::default()
        };
        let ir = llvm::emit_test_runner_with(&module, &[1], plain).unwrap();
        assert!(
            ir.contains("define i32 @tsuzuri_test_run(i32 %index) {\n"),
            "{ir}"
        );
        assert!(!ir.contains("!dbg"), "{ir}");
        for optimized in [false, true] {
            let options = llvm::TestRunnerOptions {
                debug: Some((&sources, optimized)),
                ..plain
            };
            let ir = llvm::emit_test_runner_with(&module, &[1], options).unwrap();
            assert_eq!(
                ir,
                llvm::emit_test_runner_with(&module, &[1], options).unwrap()
            );
            // From -O1 the dispatch inlines the test; the inlined body keeps its lines only
            // when the dispatch has a subprogram and the call has a location.
            let define = ir
                .lines()
                .find(|line| line.starts_with("define i32 @tsuzuri_test_run(i32 %index)"))
                .unwrap();
            let scope = define
                .strip_suffix(" {")
                .and_then(|line| line.rsplit_once(" !dbg "))
                .unwrap_or_else(|| panic!("{define}"))
                .1;
            let subprogram = ir
                .lines()
                .find(|line| line.starts_with(&format!("{scope} = distinct !DISubprogram(")))
                .unwrap_or_else(|| panic!("{scope}\n{ir}"));
            for part in [
                "name: \"tsuzuri_test_run\",",
                "line: 2,",
                "DIFlagArtificial",
            ] {
                assert!(subprogram.contains(part), "{part}\n{subprogram}");
            }
            let call = ir
                .lines()
                .find(|line| line.starts_with("  %result0 = call fastcc i8 @tz.fn.Main.$test.1()"))
                .unwrap_or_else(|| panic!("{ir}"));
            assert!(call.contains(", !dbg !"), "{call}");
        }
    }
}

/// A24: an anonymous union is named as it is written in its canonical order, and its cases and
/// payload members by its members' types, never by the synthesized declaration behind it.
#[test]
fn debug_anonymous_unions_name_cases_by_member_types() {
    let source = "export def answer :: i64 -> i64\nfn answer input =\n    let value: (string | i64) = input\n    let pair: ((i64 * string) | bool) = (input, \"p\")\n    let maybe: Maybe<(i64 | string)> = Some input\n    let a = match value with | :? i64 as n -> n | :? string -> 0\n    let b = match pair with | :? (i64 * string) as p -> 1 | :? bool -> 0\n    let c = match maybe with | Some (:? i64 as n) -> n | _ -> 0\n    a + b + c\n";
    for wasm in [false, true] {
        let ir = debug_ir(source, tsuzuri::llvm::Entry::Library, wasm);
        for expected in [
            "DW_TAG_structure_type, name: \"(i64 | string)\"",
            "DW_TAG_enumeration_type, name: \"(i64 | string).$tag\"",
            "!DIEnumerator(name: \"i64\", value: 0)",
            "!DIEnumerator(name: \"string\", value: 1)",
            "DW_TAG_union_type, name: \"(i64 | string).$payload\"",
            "DW_TAG_member, name: \"i64\"",
            "DW_TAG_member, name: \"string\"",
            "DW_TAG_structure_type, name: \"(bool | (i64 * string))\"",
            "!DIEnumerator(name: \"bool\", value: 0)",
            "!DIEnumerator(name: \"(i64 * string)\", value: 1)",
            "DW_TAG_member, name: \"(i64 * string)\"",
            "DW_TAG_union_type, name: \"Maybe<(i64 | string)>.$payload\"",
        ] {
            assert!(ir.contains(expected), "{expected}\n{ir}");
        }
        assert!(!ir.contains("name: \"Union$"), "{ir}");
        assert!(!ir.contains("name: \"$anonymous"), "{ir}");
        // The payload member of each case is the member type, at the offset of the storage.
        assert_eq!(member_offset(&ir, "(i64 | string)", "$tag"), 0);
        assert_eq!(member_offset(&ir, "(i64 | string)", "$payload"), 64);
    }
}

#[test]
fn debug_pm28_recursive_niches_and_tag_in_padding_emit_accurate_dwarf() {
    let source = r#"
record Flagged { flag: bool, x: i32 }
union MultiNullary = | A | B | C | D of Flagged
union OnePassTrans = | OpDead | OpStep of i64 * i32u

export def answer :: i64 -> i64
fn answer input =
    let mb: Maybe<bool> = Maybe.Some (input > 0)
    let mmb: Maybe<Maybe<bool>> = Maybe.Some mb
    let mf: Maybe<Flagged> = Maybe.Some (Flagged { flag: input > 0, x: input as i32 })
    let mmf: Maybe<Maybe<Flagged>> = Maybe.Some mf
    let rbu: Result<bool, unit> = Result.Ok (input > 0)
    let rfu: Result<Flagged, unit> = Result.Ok (Flagged { flag: input > 0, x: input as i32 })
    let mn: MultiNullary = MultiNullary.D (Flagged { flag: true, x: input as i32 })
    let op: OnePassTrans = OnePassTrans.OpStep (input, 7i32u)
    let a = match mmb with | Maybe.Some (Maybe.Some true) -> 1 | _ -> 0
    let af = match mmf with | Maybe.Some (Maybe.Some f) -> f.x as i64 | _ -> 0
    let r = match rbu with | Result.Ok true -> 1 | _ -> 0
    let rf = match rfu with | Result.Ok f -> f.x as i64 | _ -> 0
    let b = match mn with | MultiNullary.D f -> f.x as i64 | _ -> 0
    let c = match op with | OnePassTrans.OpStep (s, _) -> s | _ -> 0
    a + af + r + rf + b + c
"#;
    for wasm in [false, true] {
        let ir = debug_ir(source, tsuzuri::llvm::Entry::Library, wasm);
        // Maybe<bool>: 1-byte ByteRange niche at offset 0 with None = 2.
        assert!(
            ir.contains("DW_TAG_structure_type, name: \"Maybe<bool>\", size: 8, align: 8,"),
            "{ir}"
        );
        assert_eq!(member_offset(&ir, "Maybe<bool>", "$niche"), 0);
        assert_eq!(member_size(&ir, "Maybe<bool>", "$niche"), 8);
        assert!(ir.contains("!DIEnumerator(name: \"None\", value: 2)"));
        // Maybe<Maybe<bool>>: 1-byte nested niche with None = 3.
        assert!(
            ir.contains("DW_TAG_structure_type, name: \"Maybe<Maybe<bool>>\", size: 8, align: 8,"),
            "{ir}"
        );
        assert_eq!(member_offset(&ir, "Maybe<Maybe<bool>>", "$niche"), 0);
        assert!(ir.contains("!DIEnumerator(name: \"None\", value: 3)"));
        // Result<bool, unit>: 1-byte ByteRange niche with Error = 2.
        assert!(
            ir.contains("DW_TAG_structure_type, name: \"Result<bool, unit>\", size: 8, align: 8,"),
            "{ir}"
        );
        assert_eq!(member_offset(&ir, "Result<bool, unit>", "$niche"), 0);
        assert!(ir.contains("!DIEnumerator(name: \"Error\", value: 2)"));
        // MultiNullary: 8-byte ByteRange niche at offset 0 (Flagged keeps declared order { i1, i32 } -> { i8, i32 }) with A=2, B=3, C=4.
        assert!(
            ir.contains("DW_TAG_structure_type, name: \"Main.MultiNullary\", size: 64, align: 32,"),
            "{ir}"
        );
        assert_eq!(member_offset(&ir, "Main.MultiNullary", "$niche"), 0);
        assert_eq!(member_size(&ir, "Main.MultiNullary", "$niche"), 8);
        assert!(ir.contains("!DIEnumerator(name: \"A\", value: 2)"));
        assert!(ir.contains("!DIEnumerator(name: \"B\", value: 3)"));
        assert!(ir.contains("!DIEnumerator(name: \"C\", value: 4)"));
        // Aggregate-payload niche unions (`Maybe<Flagged>`, `Maybe<Maybe<Flagged>>`, `Result<Flagged, unit>`).
        assert_eq!(member_offset(&ir, "Maybe<Main.Flagged>", "$niche"), 0);
        assert_eq!(
            member_offset(&ir, "Maybe<Maybe<Main.Flagged>>", "$niche"),
            0
        );
        assert_eq!(
            member_offset(&ir, "Result<Main.Flagged, unit>", "$niche"),
            0
        );
        // OnePassTrans: 16-byte TagInPadding with $payload at offset 0 and $tag at 12 bytes (96 bits).
        assert!(
            ir.contains(
                "DW_TAG_structure_type, name: \"Main.OnePassTrans\", size: 128, align: 64,"
            ),
            "{ir}"
        );
        assert_eq!(member_offset(&ir, "Main.OnePassTrans", "$payload"), 0);
        assert_eq!(member_offset(&ir, "Main.OnePassTrans", "$tag"), 96);
        assert_eq!(member_size(&ir, "Main.OnePassTrans", "$tag"), 8);
    }
    let natvis = include_str!("../src/runtime/tsuzuri.natvis");
    for expected in [
        "Name=\"Maybe&lt;Maybe&lt;bool&gt;&gt;\"",
        "Name=\"Result&lt;bool,unit&gt;\"",
        "Name=\"Result&lt;unit,bool&gt;\"",
        "Name=\"Result&lt;string,unit&gt;\"",
        "{$niche} ({$payload.Some})",
        "{$niche} ({$payload.Ok})",
    ] {
        assert!(natvis.contains(expected), "missing natvis entry {expected}");
    }
    // Wildcard visualizers must not hardcode numeric sentinels that misclassify aggregate payloads.
    assert!(
        !natvis.contains("Condition=\"$niche == 0 || $niche == -1\""),
        "wildcard Result must not hardcode numeric niche sentinels"
    );
    assert!(
        !natvis.contains("Name=\"Maybe&lt;Maybe&lt;*&gt;&gt;\""),
        "nested wildcard Maybe must not hardcode sentinel 2"
    );
}

#[test]
fn gd44_tuple_assign_debug_locations_do_not_point_to_line_one() {
    use tsuzuri::{analyze_with_edition, llvm, syntax::Edition, trap::TrapSource};
    let source = "\
def main :: unit -> i32 = \\() ->
    let mut a = [1i64, 2i64]
    let mut b = [3i64, 4i64]
    (a, b) = (b, a)
    do! IO.puts $\"{a[0]} {b[0]}\"
    0
";
    let module = analyze_with_edition(source, Edition::E2028).unwrap();
    let sources = [TrapSource {
        path: "Main.tz",
        text: source,
    }];
    for wasm in [false, true] {
        let options = llvm::EmitOptions {
            entry: llvm::Entry::Console,
            wasm,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: llvm::Allocator::System,
            f16: llvm::F16Path::Soft,
        };
        let emitted = llvm::emit_with_debug_info(&module, options, &sources, false, false).unwrap();
        assert!(
            !emitted.ir.contains("!DILocation(line: 1, column: 1,"),
            "wasm={wasm}: unexpected line 1 col 1 DILocation in:\n{}",
            emitted.ir
        );
    }
}
