use tsuzuri::{analyze, check::Type, llvm};

#[test]
fn integer_builtin_signatures_and_constraints() {
    for (source, expected) in [
        ("Int.count_ones 255i8u", Type::I64),
        ("Int.leading_zeros 0i128", Type::I64),
        ("Int.rotate_left 1i32 33", Type::Integer(32, true)),
        ("Int.unsigned_abs (-128i8)", Type::Integer(8, false)),
        ("Int.abs_diff (-128i8) 127i8", Type::Integer(8, false)),
        ("Int.widening_mul 2i64 3i64", Type::Integer(128, true)),
        ("Int.saturating_mul 100i8 100i8", Type::Integer(8, true)),
    ] {
        let module = analyze(source).unwrap();
        assert_eq!(
            module.functions[module.entry.unwrap()].signature.result,
            expected
        );
    }
    analyze("def count :: Integer<'a> => 'a -> i64\nfn count value = Int.count_ones value")
        .unwrap();
    for (source, code) in [
        ("Int.is_power_of_two 1i64", "E1005"),
        ("Int.unsigned_abs 1i64u", "E1005"),
        ("Int.widening_mul 1i128 2i128", "E1005"),
        ("Int.count_ones 1.0", "E1005"),
        ("instance UnsignedInteger<i64> {}", "E1016"),
        (
            "def absolute :: SignedInteger<'a> => 'a -> 'b\nfn absolute value = Int.unsigned_abs value",
            "E1015",
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, code, "{source}\n{}", error.message);
    }
}

/// The bit and selection builtins, written over `left` and `right`.
const SELECTION_EXPRESSIONS: [&str; 11] = [
    "Int.min left right",
    "Int.max left right",
    "Int.clamp left right right",
    "Int.count_ones left",
    "Int.leading_zeros left",
    "Int.trailing_zeros left",
    "Int.rotate_left left (-1)",
    "Int.rotate_right left 65",
    "Int.swap_bytes left",
    "Int.reverse_bits left",
    "Int.abs_diff left right",
];

#[test]
fn integer_bit_and_selection_intrinsics_are_typed_and_deterministic() {
    for bits in [8, 16, 32, 64, 128] {
        for suffix in ["", "u"] {
            let ty = format!("i{bits}{suffix}");
            for expression in SELECTION_EXPRESSIONS {
                let module = analyze(&format!(
                    "def run :: {ty} -> {ty} -> i64\nfn run left right = ({expression}) as i64"
                ))
                .unwrap();
                for wasm in [false, true] {
                    let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
                    assert_eq!(
                        ir,
                        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
                    );
                    if expression.contains("zeros") {
                        assert!(ir.contains("i1 false)"));
                    }
                }
            }
        }
    }
}

/// Number formatting links `numeric.ll`, which declares `llvm.smin.i32`, `llvm.smax.i32`, and
/// `llvm.ctlz.i32` itself. The generated code declares the same intrinsics for `i32` and `i32u`;
/// LLVM rejects the second `declare` even when only its attribute group differs (D12).
#[test]
fn integer_intrinsics_beside_number_formatting_declare_each_symbol_once() {
    for bits in [8, 16, 32, 64, 128] {
        for suffix in ["", "u"] {
            let ty = format!("i{bits}{suffix}");
            // One module per type holds every expression: its declarations are the union of the
            // expressions' and meet the runtime's once, and the type checker runs once.
            let library: String = SELECTION_EXPRESSIONS
                .iter()
                .enumerate()
                .map(|(index, expression)| {
                    format!(
                        "def run{index} :: {ty} -> {ty} -> string\nfn run{index} left right = to_string (({expression}) as i64)\n"
                    )
                })
                .collect();
            // A float is shown by the numeric runtime, which declares the same intrinsics as the
            // integer expressions; integers alone are shown by the integer formatter (D2).
            let library =
                format!("{library}def shown :: f64 -> string\nfn shown x = to_string x\n");
            // The top-level result is shown through `@tz_soft_format` in the console entry.
            let total = SELECTION_EXPRESSIONS
                .iter()
                .map(|expression| format!("(({expression}) as i64)"))
                .collect::<Vec<_>>()
                .join(" + ");
            let console = format!("let left: {ty} = 5\nlet right: {ty} = 9\n({total}) as f64\n");
            let programs = [
                (llvm::Entry::Library, analyze(&library).unwrap()),
                (llvm::Entry::Console, analyze(&console).unwrap()),
            ];
            for (entry, module) in &programs {
                for wasm in [false, true] {
                    let ir = llvm::emit_target(module, *entry, wasm).unwrap();
                    assert_eq!(ir, llvm::emit_target(module, *entry, wasm).unwrap());
                    assert!(
                        ir.contains("define weak hidden i32 @tz_soft_format("),
                        "{ty}: {entry:?}: numeric.ll is linked"
                    );
                    assert_eq!(
                        llvm::duplicate_declarations(&ir),
                        Vec::<String>::new(),
                        "{ty}: {entry:?} wasm={wasm}"
                    );
                }
            }
        }
    }
}

#[test]
fn checked_saturating_and_power_lowering_preserves_maybe_layout() {
    for bits in [8, 16, 32, 64, 128] {
        for suffix in ["", "u"] {
            let ty = format!("i{bits}{suffix}");
            for operation in [
                "checked_add",
                "checked_sub",
                "checked_mul",
                "checked_div",
                "checked_rem",
                "checked_pow",
                "saturating_add",
                "saturating_sub",
                "saturating_mul",
                "wrapping_pow",
            ] {
                let right = if operation.ends_with("pow") {
                    "3"
                } else {
                    "right"
                };
                let expression = format!("Int.{operation} left {right}");
                let body = if operation.starts_with("checked_") {
                    format!("match {expression} with | Some value -> value as i64 | None -> 0")
                } else {
                    format!("({expression}) as i64")
                };
                let module = analyze(&format!(
                    "def run :: {ty} -> {ty} -> i64\nfn run left right = {body}"
                ))
                .unwrap();
                for wasm in [false, true] {
                    let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
                    assert_eq!(
                        ir,
                        llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
                    );
                    assert!(!ir.contains("mul.with.overflow.i128"));
                }
            }
        }
    }
}

/// D20: `Bytes` ASCII integer writers and parsers coexist cleanly with float number formatting
/// (`numeric.ll`) and `Int.leading_zeros` without duplicate declarations, deterministically on
/// both native and WebAssembly targets.
#[test]
fn ascii_writers_beside_number_formatting_declare_each_symbol_once() {
    let source = r#"
def format_mix :: own i64 -> own i64u -> own f64 -> string
fn format_mix signed_val unsigned_val float_val =
    let mut buf = new [ubyte](64, \_ -> 0ubyte)
    let p1 = Bytes.write_i64_ascii 0 signed_val (ref mut buf)
    let p2 = Bytes.write_u64_ascii p1 unsigned_val (ref mut buf)
    let p3 = Bytes.write_u64_hex_lower_ascii p2 unsigned_val (ref mut buf)
    let p4 = Bytes.write_u64_hex_upper_ascii p3 unsigned_val (ref mut buf)
    let lz = Int.leading_zeros unsigned_val
    $"{p4}:{lz}:{float_val}"
"#;
    let module = analyze(source).unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        assert!(ir.contains("define weak hidden i32 @tz_soft_format("));
        assert!(ir.contains("@tz.integer.digits_u64("));
        assert!(ir.contains("@tz.integer.pairs"));
        assert_eq!(
            llvm::duplicate_declarations(&ir),
            Vec::<String>::new(),
            "wasm={wasm}"
        );
    }
}

#[test]
fn d23_flexible_shift_rhs_all_widths_inference_and_edge_cases() {
    // Every (LHS integer width, RHS integer width) pair compiles deterministically for native & WASM.
    let widths = [
        "i8", "i16", "i32", "i64", "i128", "i8u", "i16u", "i32u", "i64u", "i128u",
    ];
    let mut source = String::new();
    for (li, lhs) in widths.iter().enumerate() {
        for (ri, rhs) in widths.iter().enumerate() {
            source.push_str(&format!(
                "def s_{li}_{ri} :: {lhs} -> {rhs} -> {lhs}\nfn s_{li}_{ri} x n = (x <<< n) ^ (x >>> n)\n"
            ));
        }
    }
    source.push_str("s_0_3 1i8 2i64 as i64\n");
    let module = analyze(&source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
        );
        assert!(llvm::duplicate_declarations(&ir).is_empty());
    }

    // Type inference preservation & flexible literal / DEFLATE / A40 / SIMD / generic / const patterns.
    for (src, expected) in [
        ("1 <<< 8", Type::Integer(32, true)),
        ("let x: i32u = 1 <<< 8\nx", Type::Integer(32, false)),
        ("let n = 4i64\n1 <<< n", Type::I64),
        (
            "let n = 4i64\nlet x: i16u = 1 <<< n\nx",
            Type::Integer(16, false),
        ),
        (
            "let bitbuf: i64u = 0x1234i64u\nlet entry: i32u = 0x104i32u\nbitbuf >>> (entry & 255)",
            Type::Integer(64, false),
        ),
        (
            "let mut bitbuf: i64u = 0i64u\nlet len: i64 = 5\nbitbuf |= 1 <<< len\nbitbuf",
            Type::Integer(64, false),
        ),
        (
            "let x = 1i16u\nlet n = 3i64\n((ref x) <<< n) ^ (x >>> (ref n)) ^ ((ref x) <<< (ref n))",
            Type::Integer(16, false),
        ),
        (
            "let v: i32x4 = Simd.splat 1i32\nlet n: i64 = 3\nSimd.sum_lanes ((v <<< n) ^ (v >>> 1))",
            Type::Integer(32, true),
        ),
        (
            "def sh :: Integer<'a> => 'a -> i64 -> 'a\nfn sh x n = x <<< n\nsh 1i16u 4",
            Type::Integer(16, false),
        ),
        (
            "const C: i16u = (1i16u <<< 5i64) ^ (256i16u >>> (-12i8))\nC",
            Type::Integer(16, false),
        ),
        ("let x: i8u = 1i8u\nx <<< 300", Type::Integer(8, false)),
        ("let x: i8u = 1i8u\nx <<< (-1)", Type::Integer(8, false)),
    ] {
        let module = analyze(src).unwrap_or_else(|e| panic!("{src}\n{}: {}", e.code, e.message));
        assert_eq!(
            module.functions[module.entry.unwrap()].signature.result,
            expected,
            "{src}"
        );
        for wasm in [false, true] {
            let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
            assert_eq!(
                ir,
                llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap()
            );
        }
    }

    // Rejections: non-integer LHS/RHS and calling a Bits<'a> shift helper with a non-integer Bits type.
    for (bad, code) in [
        ("1i64 <<< \"a\"", "E1003"),
        ("1i64 <<< 2.0", "E1003"),
        ("1i64 <<< true", "E1003"),
        ("1.0 <<< 2", "E1005"),
        ("true <<< 1", "E1003"),
        ("let f: f32x4 = Simd.splat 1.0f32\nf <<< 2i64", "E1003"),
        (
            "record Flags { raw: i64 }\ninstance Bits<Flags> {\n    fn bit_and a b = Flags { raw: a.raw & b.raw }\n    fn bit_or a b = Flags { raw: a.raw | b.raw }\n    fn bit_xor a b = Flags { raw: a.raw ^ b.raw }\n    fn bit_not a = Flags { raw: ~a.raw }\n    fn shl a b = Flags { raw: a.raw <<< b.raw }\n    fn shr a b = Flags { raw: a.raw >>> b.raw }\n    fn ushr a b = Flags { raw: Bits.ushr a.raw b.raw }\n}\ndef bad :: Bits<'a> => 'a -> i64 -> 'a\nfn bad x n = x <<< n\nbad (Flags { raw: 1 }) 2\n",
            "E1005",
        ),
    ] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, code, "{bad}\n{}", err.message);
    }
}

/// D24: `Int.select` type-checks for all 10 integer types, lowers to a single branchless `select`
/// instruction with zero basic-block splits, works in `const def` / partial / higher-order positions,
/// and preserves strict left-to-right eager evaluation across native and WebAssembly at `-O0` and `-O3`.
#[test]
fn d24_int_select_branchless_ir_types_and_eager_runtime() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let types = [
        ("i8", "i8"),
        ("i16", "i16"),
        ("i32", "i32"),
        ("i64", "i64"),
        ("i128", "i128"),
        ("i8u", "i8"),
        ("i16u", "i16"),
        ("i32u", "i32"),
        ("i64u", "i64"),
        ("i128u", "i128"),
    ];
    let mut ir_source = String::from(
        "@no_alloc @no_copy @no_trap @terminates\n\
         pure def poly_pick :: Integer<'a> => own bool -> own 'a -> own 'a -> 'a\n\
         fn poly_pick c a b = Int.select c a b\n\
         export def higher :: i64 -> i64 = \\x ->\n\
             let f = Int.select true 10i64\n\
             let g = Int.select\n\
             (f x) + (g false x 20i64)\n",
    );
    for (tz_ty, _) in types {
        ir_source.push_str(&format!(
            "def pick_{tz_ty} :: bool -> {tz_ty} -> {tz_ty} -> {tz_ty} = \\c a b -> Int.select c a b\n"
        ));
    }
    ir_source.push_str("export def run_picks :: bool -> i64 = \\c ->\n");
    let mut sum_exprs = Vec::new();
    for (tz_ty, _) in types {
        sum_exprs.push(format!(
            "((pick_{tz_ty} c (1 as {tz_ty}) (2 as {tz_ty})) as i64)"
        ));
    }
    ir_source.push_str(&format!("    {}\n", sum_exprs.join(" + ")));
    let ir_mod = analyze(&ir_source).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for wasm in [false, true] {
        let ir = llvm::emit_target(&ir_mod, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&ir_mod, llvm::Entry::Library, wasm).unwrap()
        );
        assert!(llvm::duplicate_declarations(&ir).is_empty(), "{ir}");
        assert!(!ir.contains("@tz.builtin.Int.select"), "{ir}");
        for (tz_ty, llvm_ty) in types {
            let needle = format!("@tz.fn.Main.pick_{tz_ty}(");
            let start = ir
                .find(&needle)
                .unwrap_or_else(|| panic!("missing {needle}\n{ir}"));
            let end = start + ir[start..].find("\n}\n").unwrap();
            let body = &ir[start..end];
            assert!(
                body.contains(&format!("select i1 %p0, {llvm_ty} %p1, {llvm_ty} %p2")),
                "expected single select in {tz_ty}:\n{body}"
            );
            assert!(
                !body.contains("br i1 "),
                "pick_{tz_ty} must have zero conditional branches:\n{body}"
            );
        }
        let wrap_body = ir
            .split("\n}\n")
            .find(|chunk| {
                chunk
                    .lines()
                    .any(|l| l.starts_with("define ") && l.contains("@tz.fn.$builtin.Int.select."))
            })
            .unwrap_or_else(|| panic!("missing wrapper\n{ir}"));
        assert!(wrap_body.contains("select i1 "), "{wrap_body}");
        assert!(!wrap_body.contains("br i1 "), "{wrap_body}");
    }

    // Rejections: non-bool condition, mismatched integer types, floats/strings, wrong arity.
    for (bad, code) in [
        ("Int.select 1 2 3", "E1003"),
        ("Int.select true 1i32 2i64", "E1003"),
        ("Int.select true 1i64 2i64u", "E1003"),
        ("Int.select true 1.0 2.0", "E1005"),
        ("Int.select true \"a\" \"b\"", "E1005"),
        ("Int.select true 1 2 3", "E1003"),
    ] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, code, "{bad}\n{}", err.message);
    }

    let run_src = r#"
const C_TRUE: i64 = Int.select true 123456789i64 (-987654321i64)
const C_FALSE: i128u = Int.select false 1i128u 340282366920938463463374607431768211455i128u
const def const_max :: i32 -> i32 -> i32 = \a b -> Int.select (a >= b) a b

@no_alloc @no_copy @no_trap @terminates
pure def poly_abs_max :: SignedInteger<'a> => own 'a -> own 'a -> 'a
fn poly_abs_max a b =
    let aa = Int.select (a < (0 as 'a)) (Int.wrapping_neg a) a
    let bb = Int.select (b < (0 as 'a)) (Int.wrapping_neg b) b
    Int.select (aa >= bb) aa bb

test "Int.select all 10 integer widths, const eval, pipe, and higher-order" =
    let ok_s =
        Int.select true (-128i8) 127i8 == -128i8
        && Int.select false (-128i8) 127i8 == 127i8
        && Int.select true (-32768i16) 32767i16 == -32768i16
        && Int.select false (-32768i16) 32767i16 == 32767i16
        && Int.select true (-2147483648i32) 2147483647i32 == -2147483648i32
        && Int.select false (-2147483648i32) 2147483647i32 == 2147483647i32
        && Int.select true (-9223372036854775808i64) 9223372036854775807i64 == -9223372036854775808i64
        && Int.select false (-9223372036854775808i64) 9223372036854775807i64 == 9223372036854775807i64
        && Int.select true (-170141183460469231731687303715884105728i128) 170141183460469231731687303715884105727i128 == -170141183460469231731687303715884105728i128
        && Int.select false (-170141183460469231731687303715884105728i128) 170141183460469231731687303715884105727i128 == 170141183460469231731687303715884105727i128
    let ok_u =
        Int.select true 255i8u 0i8u == 255i8u
        && Int.select false 255i8u 0i8u == 0i8u
        && Int.select true 65535i16u 1i16u == 65535i16u
        && Int.select false 65535i16u 1i16u == 1i16u
        && Int.select true 4294967295i32u 2i32u == 4294967295i32u
        && Int.select false 4294967295i32u 2i32u == 2i32u
        && Int.select true 18446744073709551615i64u 3i64u == 18446744073709551615i64u
        && Int.select false 18446744073709551615i64u 3i64u == 3i64u
        && Int.select true 340282366920938463463374607431768211455i128u 4i128u == 340282366920938463463374607431768211455i128u
        && Int.select false 340282366920938463463374607431768211455i128u 4i128u == 4i128u
    let piped_t = 99i64 |> Int.select true 77i64
    let piped_f = 99i64 |> Int.select false 77i64
    let fn_val = Int.select
    let part = Int.select false 10i32
    let ok_misc =
        C_TRUE == 123456789i64
        && C_FALSE == 340282366920938463463374607431768211455i128u
        && const_max (-5i32) 12i32 == 12i32
        && poly_abs_max (-50i16) 30i16 == 50i16
        && piped_t == 77i64 && piped_f == 99i64
        && fn_val true 5i64 6i64 == 5i64
        && part 42i32 == 42i32
    Test.is_true (ok_s && ok_u && ok_misc)

test "Int.select evaluates all 3 arguments eagerly left-to-right" =
    let mut trace1 = 0
    let v1 = Int.select ({ trace1 = trace1 * 10 + 1; true }) ({ trace1 = trace1 * 10 + 2; 10 }) ({ trace1 = trace1 * 10 + 3; 20 })
    let mut trace2 = 0
    let v2 = Int.select ({ trace2 = trace2 * 10 + 1; false }) ({ trace2 = trace2 * 10 + 2; 10 }) ({ trace2 = trace2 * 10 + 3; 20 })
    Test.is_true (
        v1 == 10 && trace1 == 123
        && v2 == 20 && trace2 == 123
    )
"#;
    let run_mod = analyze(run_src).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for target in [Target::Native, Target::Wasm32] {
        for optimization in [0, 3] {
            let report = run_tests(
                &run_mod,
                &TestOptions {
                    target,
                    optimization,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
            assert_eq!(report.results.len(), 2);
            for result in &report.results {
                assert!(
                    result.failure.is_none(),
                    "{target:?} -O{optimization} {}: {:?}\n{}",
                    result.case.name,
                    result.failure,
                    result.output
                );
            }
        }
    }
    #[cfg(all(feature = "fast-backend", unix))]
    {
        let report = run_tests(
            &run_mod,
            &TestOptions {
                target: Target::Native,
                optimization: 0,
                backend: tsuzuri::driver::Backend::Fast,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("fast-backend Native: {}: {}", e.code, e.message));
        assert_eq!(report.results.len(), 2);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "fast-backend Native {}: {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }

    // Eager evaluation also triggers traps in the unselected arm, and in strict left-to-right order.
    let trap_src = r#"
test "unselected when_false still traps when cond is true" =
    let zero = 0
    ignore (Int.select true 10 (1 / zero))

test "unselected when_true still traps when cond is false" =
    let zero = 0
    ignore (Int.select false (1 / zero) 20)

test "when_true traps before when_false even when cond is false" =
    let zero = 0
    ignore (Int.select false ({ assert false; 1 }) (1 / zero))
"#;
    let trap_mod = analyze(trap_src).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let native_traps = run_tests(
        &trap_mod,
        &TestOptions {
            target: Target::Native,
            optimization: 3,
            trap_sources: vec![("Main".into(), trap_src.into())],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(native_traps.results.len(), 3);
    for (idx, expected) in [
        (0, "integer division by zero"),
        (1, "integer division by zero"),
        (2, "assertion failed"),
    ] {
        let res = &native_traps.results[idx];
        assert!(res.failure.is_some(), "{} did not trap", res.case.name);
        let combined = format!(
            "{} {}",
            res.failure.as_deref().unwrap_or_default(),
            res.output
        );
        assert!(
            combined.contains(expected),
            "{}: expected {expected:?} in {combined:?}",
            res.case.name
        );
    }
    let wasm_traps = run_tests(
        &trap_mod,
        &TestOptions {
            target: Target::Wasm32,
            optimization: 3,
            ..Default::default()
        },
    )
    .unwrap();
    for result in &wasm_traps.results {
        assert!(
            result.failure.is_some(),
            "{} did not trap",
            result.case.name
        );
    }
}
