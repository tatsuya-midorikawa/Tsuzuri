use tsuzuri::{analyze, analyze_modules, llvm};

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn alias_names_share_the_type_namespace() {
    for source in [
        "type i64 = i32",
        "type Vec = i64",
        "type _ = i64",
        "type Add = i64",
        "type Name = i64\ntype Name = i32",
        "record Name {}\ntype Name = i64",
        "type Name = i64\nunion Name = Empty",
        "type Name = i64\nunion Kind = Name",
        "type Name = i64\nclass Name<'a> { def name :: 'a -> i64 }",
    ] {
        rejects(source, "E1001");
    }
    rejects("type lower = i64", "E1024");
    // `Task` names nothing since TZ12, so a program may define it.
    analyze("type Task = i64\nlet x: Task = 1\nx").unwrap();
}

#[test]
fn aliases_follow_source_kind_rules() {
    let error = analyze_modules(&[("Types.tt", "type Meters = f64")]).unwrap_err();
    assert_eq!(error.code, "E1018");
    analyze_modules(&[(
        "Identity.tc",
        "type Meters = f64\ndef Return :: i64 -> i64\nfn Return value = value",
    )])
    .unwrap();
}

#[test]
fn non_generic_aliases_are_transparent() {
    let alias = analyze(
        "type Distance = Meters\ntype Meters = f64\n\
         def distance :: Distance -> Meters\nfn distance value = value + 1.0",
    )
    .unwrap();
    let direct = analyze("def distance :: f64 -> f64\nfn distance value = value + 1.0").unwrap();
    for wasm in [false, true] {
        assert_eq!(
            llvm::emit_target(&alias, llvm::Entry::Library, wasm).unwrap(),
            llvm::emit_target(&direct, llvm::Entry::Library, wasm).unwrap(),
        );
    }
    rejects("type First = Second\ntype Second = First", "E1024");
    rejects("type Recursive = [Recursive]", "E1024");
    rejects("type Missing = Unknown", "E1004");
}

#[test]
fn aliases_resolve_in_the_declaring_module_and_preserve_privacy() {
    analyze_modules(&[
        ("Units.tz", "type Value = i64\ntype Distance = Value"),
        (
            "Main.tz",
            "type Value = string\ndef distance :: Units.Distance -> i64\nfn distance value = value",
        ),
    ])
    .unwrap();
    for name in ["Secret.Hidden", "Hidden"] {
        let source = format!("def use_value :: {name} -> i64\nfn use_value value = value");
        let error = analyze_modules(&[
            ("Secret.tz", "private type Hidden = i64"),
            ("Main.tz", &source),
        ])
        .unwrap_err();
        assert_eq!(error.code, "E1022");
        assert_eq!(error.span.source, Some(1));
    }
    rejects("private record Hidden {}\ntype Leaked = Hidden", "E1022");
    rejects(
        "private type Hidden = i64\ndef leak :: Hidden\nfn leak = 1",
        "E1022",
    );
}

#[test]
fn gd82_alias_lengths_scales_and_dyn_classes_resolve_in_declaring_module() {
    let lib_repro = "const LEN: i64 = 3\ntype Row = [i64; LEN]\ndef make :: Row\nfn make = [1, 2, 3]\ndef total :: Row -> i64\nfn total r = r[0] + r[1] + r[2]\n";
    let lib_lit = "const LEN: i64 = 3\ntype Row = [i64; 3]\ndef make :: Row\nfn make = [1, 2, 3]\ndef total :: Row -> i64\nfn total r = r[0] + r[1] + r[2]\n";
    let assert_same_ir = |alias_mods: &[(&str, &str)], lit_mods: &[(&str, &str)]| {
        let a = analyze_modules(alias_mods)
            .unwrap_or_else(|e| panic!("alias {}: {}", e.code, e.message));
        let b =
            analyze_modules(lit_mods).unwrap_or_else(|e| panic!("lit {}: {}", e.code, e.message));
        for wasm in [false, true] {
            assert_eq!(
                llvm::emit_target(&a, llvm::Entry::Console, wasm).unwrap(),
                llvm::emit_target(&b, llvm::Entry::Console, wasm).unwrap(),
            );
        }
    };
    // Repro 1, V2, V3, V8, V11, V12.
    assert_same_ir(
        &[
            ("Lib.tz", lib_repro),
            (
                "Main.tz",
                "const LEN: i64 = 5\nlet r: Lib.Row = FixedArray.init (\\i -> i + 1)\nr.length\n",
            ),
        ],
        &[
            ("Lib.tz", lib_lit),
            (
                "Main.tz",
                "const LEN: i64 = 5\nlet r: Lib.Row = FixedArray.init (\\i -> i + 1)\nr.length\n",
            ),
        ],
    );
    for main_src in [
        "let r: Lib.Row = Lib.make()\nLib.total r\n",
        "const LEN: i64 = 5\nlet r: Lib.Row = Lib.make()\nLib.total r\n",
        "record Holder { row: Lib.Row }\nlet h = Holder { row: Lib.make() }\nh.row.length\n",
        "record LEN { x: i64 }\nlet r: Lib.Row = Lib.make()\nLib.total r\n",
        "const LEN: f64 = 1.0\nlet r: Lib.Row = Lib.make()\nLib.total r\n",
    ] {
        assert_same_ir(
            &[("Lib.tz", lib_repro), ("Main.tz", main_src)],
            &[("Lib.tz", lib_lit), ("Main.tz", main_src)],
        );
    }
    // V4: private const LEN.
    assert_same_ir(
        &[
            (
                "Lib.tz",
                "private const LEN: i64 = 3\ntype Row = [i64; LEN]\ndef make :: Row\nfn make = [1, 2, 3]\n",
            ),
            ("Main.tz", "let r: Lib.Row = Lib.make()\nr.length\n"),
        ],
        &[
            (
                "Lib.tz",
                "private const LEN: i64 = 3\ntype Row = [i64; 3]\ndef make :: Row\nfn make = [1, 2, 3]\n",
            ),
            ("Main.tz", "let r: Lib.Row = Lib.make()\nr.length\n"),
        ],
    );
    // V5: parenthesized ConstExpr containing LEN.
    assert_same_ir(
        &[
            (
                "Lib.tz",
                "const LEN: i64 = 3\ntype Padded<const N: i64> = [i64; (N + LEN)]\n",
            ),
            (
                "Main.tz",
                "const LEN: i64 = 5\nlet r: Lib.Padded<1> = FixedArray.init (\\i -> i)\nr.length\n",
            ),
        ],
        &[
            (
                "Lib.tz",
                "const LEN: i64 = 3\ntype Padded<const N: i64> = [i64; (N + 3)]\n",
            ),
            (
                "Main.tz",
                "const LEN: i64 = 5\nlet r: Lib.Padded<1> = FixedArray.init (\\i -> i)\nr.length\n",
            ),
        ],
    );
    // Qualified `Cfg.LEN` with and without a shadowing root `Cfg.tz`.
    for shadow in [false, true] {
        let mut a = vec![
            (
                "Features/Cfg.tz",
                "namespace Features\nconst LEN: i64 = 3\n",
            ),
            (
                "Features/Lib.tz",
                "namespace Features\ntype Row = [i64; Cfg.LEN]\n",
            ),
            (
                "Main.tz",
                "let r: Features::Lib.Row = FixedArray.init (\\i -> i)\nr.length\n",
            ),
        ];
        let mut b = vec![
            (
                "Features/Cfg.tz",
                "namespace Features\nconst LEN: i64 = 3\n",
            ),
            (
                "Features/Lib.tz",
                "namespace Features\ntype Row = [i64; 3]\n",
            ),
            (
                "Main.tz",
                "let r: Features::Lib.Row = FixedArray.init (\\i -> i)\nr.length\n",
            ),
        ];
        if shadow {
            a.insert(0, ("Cfg.tz", "const LEN: i64 = 5\n"));
            b.insert(0, ("Cfg.tz", "const LEN: i64 = 5\n"));
        }
        assert_same_ir(&a, &b);
    }

    // Rejections: V1, V6, V7, V9, V10.
    for (lib, main, expected) in [
        (
            lib_repro,
            "def count :: Lib.Row -> i64\nfn count r = r.length\nlet a: [i64; 7] = [1, 2, 3, 4, 5, 6, 7]\ncount a\n",
            "expected [i64; 3], found [i64; 7]",
        ),
        (
            "const SCALE: i64 = 2\ntype Price = fix64<SCALE>\n",
            "const SCALE: i64 = 4\nlet p: Lib.Price = 1.2345\np\n",
            "fix64<2>",
        ),
        (
            "const LEN: i64 = 2\nrecord Grid<const N: i64> { cells: [i64; N] }\ntype Board = Grid<LEN>\n",
            "const LEN: i64 = 4\nlet b: Lib.Board = Lib.Grid { cells: [1, 2, 3, 4] }\nb.cells.length\n",
            "expected 2 elements for '[i64; 2]', found 4",
        ),
        (
            lib_repro,
            "def count<const LEN: i64> :: Lib.Row -> i64\nfn count r = r.length * 100 + LEN\ncount::<7> [1, 2, 3, 4, 5, 6, 7]\n",
            "expected 3 elements for '[i64; 3]', found 7",
        ),
        (
            lib_repro,
            "type Pair<const LEN: i64> = Lib.Row * [i64; LEN]\nlet p: Pair<2> = ([1, 2], [4, 5])\nlet (a, b) = p\na.length * 10 + b.length\n",
            "expected 3 elements for '[i64; 3]', found 2",
        ),
    ] {
        let err = analyze_modules(&[("Lib.tz", lib), ("Main.tz", main)]).expect_err(main);
        assert_eq!(err.code, "E1003", "{main}: {}", err.message);
        assert!(err.message.contains(expected), "{main}: {}", err.message);
    }

    // Defect 2: `dyn Shapes.Shape` in `Features::Lib` resolves to `Features::Shapes.Shape`, even with a root `Shapes.tt`.
    let dyn_shapes = "namespace Features\nclass Shape<'a> { def area :: ref 'a -> i64 }\n";
    let dyn_lib = "namespace Features\ntype Any = dyn Shapes.Shape\nrecord Square { side: i64 }\ninstance Shapes.Shape<Square> { fn area s = s.side * s.side }\ndef make :: i64 -> Any\nfn make n = Dyn.of (Square { side: n })\ndef size :: ref Any -> i64\nfn size s = Shape.area s\n";
    let dyn_main = "let s: Features::Lib.Any = Features::Lib.make 3\nFeatures::Lib.size (ref s)\n";
    analyze_modules(&[
        ("Features/Shapes.tt", dyn_shapes),
        (
            "Features/Lib.tz",
            &dyn_lib.replace("fn size s = Shape.area s", "fn size _s = 3"),
        ),
        ("Main.tz", dyn_main),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    analyze_modules(&[
        (
            "Shapes.tt",
            "class Shape<'a> { def corners :: ref 'a -> i64 }\n",
        ),
        ("Features/Shapes.tt", dyn_shapes),
        (
            "Features/Lib.tz",
            &dyn_lib.replace("fn size s = Shape.area s", "fn size _s = 3"),
        ),
        ("Main.tz", dyn_main),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));

    // Acceptance A-D: caller arguments still resolve in caller module, and NEG keeps its diagnostic.
    let lib_buf = "const LEN: i64 = 3\ntype Buf<const M: i64> = [i64; M]\ntype Padded<const M: i64> = [i64; (M + 1)]\n";
    let a_mod = analyze_modules(&[
        ("Lib.tz", lib_buf),
        (
            "Main.tz",
            "const LEN: i64 = 5\ntest \"a\" =\n    let x: Lib.Buf<LEN> = FixedArray.init (\\i -> i)\n    let y: Lib.Padded<LEN> = FixedArray.init (\\i -> i)\n    let z: Lib.Buf<(LEN + 2)> = FixedArray.init (\\i -> i)\n    assert (x.length == 5 && y.length == 6 && z.length == 7)\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let b_mod = analyze_modules(&[
        ("Lib.tz", lib_buf),
        (
            "Main.tz",
            "def implicit :: Lib.Buf<LEN> -> i64\nfn implicit r = r.length\ndef declared<const LEN: i64> :: Lib.Buf<LEN> -> i64\nfn declared r = r.length + LEN\ntest \"b\" =\n    assert (implicit [1, 2, 3, 4, 5, 6, 7] == 7 && declared::<7> [1, 2, 3, 4, 5, 6, 7] == 14)\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let c_mod = analyze_modules(&[(
        "Main.tz",
        "const LEN: i64 = 3\ntype Row = [i64; LEN]\ndef scale<const LEN: i64> :: Row -> i64\nfn scale r = r.length * LEN\ntest \"c\" = assert (scale::<7> [1, 2, 3] == 21)\n",
    )])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let d_mod = analyze_modules(&[
        ("Features/Shapes.tt", dyn_shapes),
        ("Features/Lib.tz", &dyn_lib.replace("dyn Shapes.Shape", "dyn Shape")),
        ("Main.tz", "test \"d\" =\n    let s: Features::Lib.Any = Features::Lib.make 3\n    assert (Features::Lib.size (ref s) == 9)\n"),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for m in [a_mod, b_mod, c_mod, d_mod] {
        let report =
            tsuzuri::driver::run_tests(&m, &tsuzuri::driver::TestOptions::default()).unwrap();
        assert!(report.results[0].failure.is_none());
    }
    let neg =
        analyze("const NEG: i64 = 0 - 2\ntype Buf<const N: i64> = [i64; N]\ntype Bad = Buf<NEG>\n")
            .expect_err("NEG must fail");
    assert_eq!(neg.code, "E1005", "{}", neg.message);
    assert!(
        neg.message
            .contains("constant 'NEG' evaluates to -2, which is negative"),
        "{}",
        neg.message
    );
}

#[test]
fn generic_aliases_substitute_types_without_capturing_names() {
    let alias = analyze(
        "record Pair<'a, 'b> { left: 'a, right: 'b }\n\
         type Pair2<'a> = Pair<'a, 'a>\n\
         type Identity<'a> = 'a\n\
         def sum :: Pair2<Identity<Identity<i64>>> -> i64\n\
         fn sum pair = pair.left + pair.right",
    )
    .unwrap();
    let direct = analyze(
        "record Pair<'a, 'b> { left: 'a, right: 'b }\n\
         def sum :: Pair<i64, i64> -> i64\nfn sum pair = pair.left + pair.right",
    )
    .unwrap();
    assert_eq!(
        llvm::emit(&alias, llvm::Entry::Library).unwrap(),
        llvm::emit(&direct, llvm::Entry::Library).unwrap(),
    );
    analyze_modules(&[
        ("Aliases.tz", "type Identity<'a> = 'a\ntype Nested<'a> = Identity<Maybe<'a>>"),
        ("Main.tz", "private record Local { value: i64 }\nprivate def own :: Aliases.Identity<Local> -> i64\nfn own value = value.value"),
    ])
    .unwrap();
    analyze("type Flip<'a, 'b> = 'b * 'a\ntype Swapped<'a, 'b> = Flip<'b, 'a>\ndef first :: Swapped<i64, string> -> i64\nfn first pair = match pair with | (value, _) -> value").unwrap();
}

#[test]
fn gd85_parenthesized_alias_length_substitutes_const_params_and_products() {
    use tsuzuri::{analyze_current, analyze_modules_current};
    let assert_same_ir = |alias_src: &str, direct_src: &str| {
        let a = analyze_current(alias_src)
            .unwrap_or_else(|e| panic!("alias {}: {}\n{alias_src}", e.code, e.message));
        let b = analyze_current(direct_src)
            .unwrap_or_else(|e| panic!("direct {}: {}\n{direct_src}", e.code, e.message));
        for wasm in [false, true] {
            assert_eq!(
                llvm::emit_target(&a, llvm::Entry::Console, wasm).unwrap(),
                llvm::emit_target(&b, llvm::Entry::Console, wasm).unwrap(),
                "wasm={wasm}\n{alias_src}"
            );
        }
    };
    let assert_same_mod_ir = |alias_mods: &[(&str, &str)], direct_mods: &[(&str, &str)]| {
        let a = analyze_modules_current(alias_mods)
            .unwrap_or_else(|e| panic!("alias {}: {}", e.code, e.message));
        let b = analyze_modules_current(direct_mods)
            .unwrap_or_else(|e| panic!("direct {}: {}", e.code, e.message));
        for wasm in [false, true] {
            assert_eq!(
                llvm::emit_target(&a, llvm::Entry::Console, wasm).unwrap(),
                llvm::emit_target(&b, llvm::Entry::Console, wasm).unwrap(),
                "wasm={wasm}"
            );
        }
    };
    let assert_err = |src: &str, code: &str, needle: &str| {
        let err = analyze_current(src).expect_err(src);
        assert_eq!(err.code, code, "{src}\n{}", err.message);
        assert!(err.message.contains(needle), "{src}\n{}", err.message);
    };
    let padded = "type Padded<const N: i64> = [ubyte; (N + 4)]\n";

    // Repro 1.
    assert_same_ir(
        &format!(
            "{padded}def f<const M: i64> :: Padded<M> -> i64\nfn f x = x.length\nlet a12: [ubyte; 12] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<8> a12)\n"
        ),
        &format!(
            "{padded}def f<const M: i64> :: [ubyte; (M + 4)] -> i64\nfn f x = x.length\nlet a12: [ubyte; 12] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<8> a12)\n"
        ),
    );
    // Repro 2.
    assert_same_ir(
        &format!(
            "{padded}type Square<const N: i64> = Padded<(N * N)>\nlet x: Square<3> = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
        ),
        &format!(
            "{padded}type Square<const N: i64> = [ubyte; (N * N + 4)]\nlet x: Square<3> = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
        ),
    );
    // V2, V3, V6, V7, V8, V9, V10, V11, V12, V13.
    for (alias_body, direct_body) in [
        // V2
        (
            format!(
                "{padded}def f<const M: i64, const N: i64> :: Padded<M> -> i64\nfn f x = x.length\nlet a12: [ubyte; 12] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<8, 1> a12)\n"
            ),
            format!(
                "{padded}def f<const M: i64, const N: i64> :: [ubyte; (M + 4)] -> i64\nfn f x = x.length\nlet a12: [ubyte; 12] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<8, 1> a12)\n"
            ),
        ),
        // V3
        (
            format!(
                "{padded}type Cells<const R: i64, const C: i64> = [ubyte; (R * 10 + C)]\ndef f<const R: i64, const C: i64> :: Cells<C, R> -> i64\nfn f x = x.length\nDebug.print (f::<1, 2> (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
            format!(
                "{padded}type Cells<const R: i64, const C: i64> = [ubyte; (R * 10 + C)]\ndef f<const R: i64, const C: i64> :: [ubyte; (C * 10 + R)] -> i64\nfn f x = x.length\nDebug.print (f::<1, 2> (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
        ),
        // V6
        (
            format!(
                "{padded}def f<const M: i64> :: unit -> i64\nfn f _ = {{ let x: Padded<M> = FixedArray.init (\\i -> i as ubyte); x.length }}\nDebug.print (f::<8> ())\n"
            ),
            format!(
                "{padded}def f<const M: i64> :: unit -> i64\nfn f _ = {{ let x: [ubyte; (M + 4)] = FixedArray.init (\\i -> i as ubyte); x.length }}\nDebug.print (f::<8> ())\n"
            ),
        ),
        // V7
        (
            format!(
                "{padded}type Outer<const K: i64> = Padded<K>\ndef f<const M: i64> :: unit -> Outer<M>\nfn f _ = FixedArray.init (\\i -> i as ubyte)\nlet x: [ubyte; 12] = f::<8> ()\nDebug.print x.length\n"
            ),
            format!(
                "{padded}type Outer<const K: i64> = [ubyte; (K + 4)]\ndef f<const M: i64> :: unit -> Outer<M>\nfn f _ = FixedArray.init (\\i -> i as ubyte)\nlet x: [ubyte; 12] = f::<8> ()\nDebug.print x.length\n"
            ),
        ),
        // V8
        (
            format!(
                "{padded}type Money<const S: i64> = fix64<(S + 2)>\ndef f<const M: i64> :: Money<M> -> Money<M>\nfn f x = x\nlet price: fix64<4> = 1.25\nDebug.print (f::<2> price)\n"
            ),
            format!(
                "{padded}type Money<const S: i64> = fix64<(S + 2)>\ndef f<const M: i64> :: fix64<(M + 2)> -> fix64<(M + 2)>\nfn f x = x\nlet price: fix64<4> = 1.25\nDebug.print (f::<2> price)\n"
            ),
        ),
        // V9
        (
            format!(
                "{padded}const A: i64 = 2\nconst B: i64 = 3\nlet x: Padded<(A * B)> = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
            ),
            format!(
                "{padded}const A: i64 = 2\nconst B: i64 = 3\nlet x: [ubyte; (A * B + 4)] = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
            ),
        ),
        // V10
        (
            format!(
                "{padded}def f :: [ubyte; N] -> [ubyte; K] -> Padded<(N * K)> -> i64\nfn f _ _ x = x.length\nlet a2: [ubyte; 2] = [0, 0]\nlet a4: [ubyte; 4] = [0, 0, 0, 0]\nDebug.print (f a2 a4 (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
            format!(
                "{padded}def f :: [ubyte; N] -> [ubyte; K] -> [ubyte; (N * K + 4)] -> i64\nfn f _ _ x = x.length\nlet a2: [ubyte; 2] = [0, 0]\nlet a4: [ubyte; 4] = [0, 0, 0, 0]\nDebug.print (f a2 a4 (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
        ),
        // V11
        (
            format!(
                "{padded}def f<const M: i64, const K: i64> :: Padded<(M * K)> -> i64\nfn f x = x.length\nlet a12: [ubyte; 12] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<2, 4> a12)\n"
            ),
            format!(
                "{padded}def f<const M: i64, const K: i64> :: [ubyte; (M * K + 4)] -> i64\nfn f x = x.length\nlet a12: [ubyte; 12] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<2, 4> a12)\n"
            ),
        ),
        // V12
        (
            format!(
                "{padded}type Area<const W: i64, const H: i64> = Padded<(W * H)>\nlet x: Area<2, 4> = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
            ),
            format!(
                "{padded}type Area<const W: i64, const H: i64> = [ubyte; (W * H + 4)]\nlet x: Area<2, 4> = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
            ),
        ),
        // V13
        (
            format!(
                "{padded}record Page<const W: i64, const H: i64> {{ cells: Padded<(W * H)> }}\nlet x: Page<2, 4> = Page {{ cells: FixedArray.init (\\i -> i as ubyte) }}\nDebug.print x.cells.length\n"
            ),
            format!(
                "{padded}record Page<const W: i64, const H: i64> {{ cells: [ubyte; (W * H + 4)] }}\nlet x: Page<2, 4> = Page {{ cells: FixedArray.init (\\i -> i as ubyte) }}\nDebug.print x.cells.length\n"
            ),
        ),
        // C1, C2, C4, C5, C6, C7, C8
        (
            format!(
                "{padded}type Plain<const N: i64> = [ubyte; N]\ndef f<const M: i64> :: Plain<M> -> i64\nfn f x = x.length\nDebug.print (f::<12> (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
            format!(
                "{padded}type Plain<const N: i64> = [ubyte; N]\ndef f<const M: i64> :: [ubyte; M] -> i64\nfn f x = x.length\nDebug.print (f::<12> (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
        ),
        (
            format!(
                "{padded}def f<const M: i64> :: Padded<(M + 0)> -> i64\nfn f x = x.length\nDebug.print (f::<8> (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
            format!(
                "{padded}def f<const M: i64> :: [ubyte; (M + 0 + 4)] -> i64\nfn f x = x.length\nDebug.print (f::<8> (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
        ),
        (
            format!(
                "{padded}def f<const N: i64> :: Padded<(N * 2)> -> i64\nfn f x = x.length\nDebug.print (f::<4> (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
            format!(
                "{padded}def f<const N: i64> :: [ubyte; (N * 2 + 4)] -> i64\nfn f x = x.length\nDebug.print (f::<4> (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
        ),
        (
            format!(
                "{padded}type Cells<const R: i64, const C: i64> = [ubyte; (R * 10 + C)]\ndef f :: [ubyte; R] -> [ubyte; C] -> Cells<C, R> -> i64\nfn f _ _ x = x.length\nlet a1: [ubyte; 1] = [0]\nlet a2: [ubyte; 2] = [0, 0]\nDebug.print (f a1 a2 (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
            format!(
                "{padded}type Cells<const R: i64, const C: i64> = [ubyte; (R * 10 + C)]\ndef f :: [ubyte; R] -> [ubyte; C] -> [ubyte; (C * 10 + R)] -> i64\nfn f _ _ x = x.length\nlet a1: [ubyte; 1] = [0]\nlet a2: [ubyte; 2] = [0, 0]\nDebug.print (f a1 a2 (FixedArray.init (\\i -> i as ubyte)))\n"
            ),
        ),
        (
            format!(
                "{padded}const A: i64 = 2\nconst B: i64 = 3\nlet x: Padded<(A * (B + 1))> = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
            ),
            format!(
                "{padded}const A: i64 = 2\nconst B: i64 = 3\nlet x: [ubyte; (A * (B + 1) + 4)] = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
            ),
        ),
        (
            format!(
                "{padded}const A: i64 = 2\nconst B: i64 = 3\ntype Plain<const N: i64> = [ubyte; N]\nlet x: Plain<(A * (B * A))> = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
            ),
            format!(
                "{padded}const A: i64 = 2\nconst B: i64 = 3\ntype Plain<const N: i64> = [ubyte; N]\nlet x: [ubyte; (A * (B * A))] = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
            ),
        ),
        (
            format!(
                "{padded}const NEG2: i64 = 0 - 2\nconst NEG3: i64 = 0 - 3\nlet x: Padded<(NEG2 * NEG3 + 0)> = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
            ),
            format!(
                "{padded}const NEG2: i64 = 0 - 2\nconst NEG3: i64 = 0 - 3\nlet x: [ubyte; (NEG2 * NEG3 + 0 + 4)] = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n"
            ),
        ),
    ] {
        assert_same_ir(&alias_body, &direct_body);
    }
    // V5.
    assert_same_mod_ir(
        &[
            ("Lib.tz", padded),
            (
                "Main.tz",
                "const N: i64 = 1\ndef f<const M: i64> :: Lib.Padded<M> -> i64\nfn f x = x.length\nDebug.print (f::<8> (FixedArray.init (\\i -> i as ubyte)))\n",
            ),
        ],
        &[
            ("Lib.tz", padded),
            (
                "Main.tz",
                "const N: i64 = 1\ndef f<const M: i64> :: [ubyte; (M + 4)] -> i64\nfn f x = x.length\nDebug.print (f::<8> (FixedArray.init (\\i -> i as ubyte)))\n",
            ),
        ],
    );
    // C3.
    analyze_current(&format!(
        "{padded}record Wrap<const N: i64> {{ cells: [ubyte; (N + 4)] }}\ndef f<const M: i64> :: Wrap<M> -> i64\nfn f w = w.cells.length\nDebug.print (f::<8> (Wrap {{ cells: FixedArray.init (\\i -> i as ubyte) }}))\n"
    ))
    .unwrap();
    // V1, V4, V14, V15.
    assert_err(
        &format!(
            "{padded}def f<const M: i64, const N: i64> :: Padded<M> -> i64\nfn f x = x.length\nlet a5: [ubyte; 5] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<8, 1> a5)\n"
        ),
        "E1003",
        "expected [i8u; 12], found [i8u; 5]",
    );
    assert_err(
        &format!(
            "{padded}type Same<const N: i64> = [ubyte; (N)]\ndef f<const M: i64> :: Same<M> -> i64\nfn f x = x.length\nlet a5: [ubyte; 5] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<8> a5)\n"
        ),
        "E1003",
        "expected [i8u; 8], found [i8u; 5]",
    );
    assert_err(
        &format!(
            "{padded}def f<const N: i64> :: Padded<[i64]> -> i64\nfn f x = x.length\nDebug.print (f::<8> (FixedArray.init (\\i -> i as ubyte)))\n"
        ),
        "E1004",
        "expected a length, such as '3'",
    );
    assert_err(
        &format!(
            "{padded}def f<const B: bool> :: Padded<B> -> i64\nfn f x = x.length\nlet a12: [ubyte; 12] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<true> a12)\n"
        ),
        "E1005",
        "const parameter 'B' has type 'bool', expected 'i64'",
    );
    // Reject old wrong lengths for V3, V5, V10.
    assert_err(
        &format!(
            "{padded}type Cells<const R: i64, const C: i64> = [ubyte; (R * 10 + C)]\ndef f<const R: i64, const C: i64> :: Cells<C, R> -> i64\nfn f x = x.length\nlet a12: [ubyte; 12] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<1, 2> a12)\n"
        ),
        "E1003",
        "expected [i8u; 21], found [i8u; 12]",
    );
    let v5_err = analyze_modules_current(&[
        ("Lib.tz", padded),
        (
            "Main.tz",
            "const N: i64 = 1\ndef f<const M: i64> :: Lib.Padded<M> -> i64\nfn f x = x.length\nlet a5: [ubyte; 5] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f::<8> a5)\n",
        ),
    ])
    .expect_err("V5 wrong length must fail");
    assert_eq!(v5_err.code, "E1003", "{}", v5_err.message);
    assert!(
        v5_err
            .message
            .contains("expected [i8u; 12], found [i8u; 5]"),
        "{}",
        v5_err.message
    );
    assert_err(
        &format!(
            "{padded}def f :: [ubyte; N] -> [ubyte; K] -> Padded<(N * K)> -> i64\nfn f _ _ x = x.length\nlet a2: [ubyte; 2] = [0, 0]\nlet a4: [ubyte; 4] = [0, 0, 0, 0]\nlet a6: [ubyte; 6] = FixedArray.init (\\i -> i as ubyte)\nDebug.print (f a2 a4 a6)\n"
        ),
        "E1003",
        "expected [i8u; 12], found [i8u; 6]",
    );
    // Product node counting prevents exponential expansion.
    let mut growth = format!("{padded}type A1<const N: i64> = Padded<(N * N)>\n");
    for i in 2..=16 {
        growth.push_str(&format!("type A{i}<const N: i64> = A{}<(N * N)>\n", i - 1));
    }
    growth.push_str("let x: A16<2> = FixedArray.init (\\i -> i as ubyte)\nDebug.print x.length\n");
    assert_err(
        &growth,
        "E1017",
        "type alias expansion exceeds the compiler limit",
    );
}

#[test]
fn rejects_invalid_alias_parameters_and_bounds_expansion() {
    for source in [
        "type Bad = 'a",
        "type Unused<'a> = i64",
        "type Duplicate<'a, 'a> = 'a",
        "type Identity<'a> = 'a\ntype Bad = Identity",
        "type Identity<'a> = 'a\ntype Bad = Identity<i64, string>",
        "type Recursive<'a> = Recursive<['a]>",
        "type First<'a> = Second<'a>\ntype Second<'a> = First<'a>",
    ] {
        rejects(source, "E1024");
    }
    let mut source = String::from("type End = i64\n");
    for index in 0..140 {
        source.push_str(&format!("type Alias{index} = Alias{}\n", index + 1));
    }
    source.push_str("type Alias140 = End");
    rejects(&source, "E1017");
    let mut growing = String::from("type Twice<'a> = 'a * 'a\ntype Huge = ");
    growing.push_str(&"Twice<".repeat(16));
    growing.push_str("i64");
    growing.push_str(&">".repeat(16));
    rejects(&growing, "E1017");
}

#[test]
fn aliases_preserve_constraints_and_instance_coherence() {
    let source = "type Addable<'a> = Add<'a>\n\
                  def twice :: Addable<'a> -> 'a\nfn twice value = value + value\n";
    analyze(&format!("{source}twice 21")).unwrap();
    rejects(&format!("{source}twice true"), "E1005");
    rejects(
        "type Meters = f64\ninstance Add<Meters> { fn add left right = left }",
        "E1016",
    );
    rejects(
        "type Addable<'a> = Add<'a>\nrecord Bad<'a> { value: Addable<'a> }",
        "E1016",
    );
    rejects(
        "class Number<'a> { def number :: 'a -> i64 }\n\
         type Meters = i64\n\
         instance Number<Meters> { fn number value = value }\n\
         instance Number<i64> { fn number value = value }",
        "E1016",
    );
}

#[test]
fn aliases_preserve_ownership_and_borrow_rules() {
    rejects(
        "type Text = string\nfn moved(value: Text) -> Text { let other = value; value }",
        "E1012",
    );
    rejects(
        "type Borrowed = &i64\nfn dangling() -> Borrowed { let value = 1; &value }",
        "E1013",
    );
    rejects(
        "type Borrowed<'a> = &mut 'a\nrecord Bad { value: Borrowed<i64> }",
        "E1013",
    );
    analyze("type Borrowed<'a> = &'a\nrecord View { value: Borrowed<i64> }\nlet value = 42\nlet view = View { value: &value }\nderef view.value").unwrap();
    analyze("type Borrowed = ref i64\nfn read(value: Borrowed) -> i64 { deref value }").unwrap();
}

#[test]
fn gb48_function_type_alias_results_accept_named_parameters() {
    use tsuzuri::analyze_current;
    use tsuzuri::driver::{Backend, Target, TestOptions, run_tests};

    let assert_same_ir = |alias_src: &str, direct_src: &str| {
        let a = analyze_current(alias_src)
            .unwrap_or_else(|e| panic!("alias {}: {}\n{alias_src}", e.code, e.message));
        let b = analyze_current(direct_src)
            .unwrap_or_else(|e| panic!("direct {}: {}\n{direct_src}", e.code, e.message));
        for wasm in [false, true] {
            assert_eq!(
                llvm::emit_target(&a, llvm::Entry::Library, wasm).unwrap(),
                llvm::emit_target(&b, llvm::Entry::Library, wasm).unwrap(),
                "wasm={wasm}\n{alias_src}"
            );
        }
    };

    // Repro and non-pure alias variants match expanded LLVM IR.
    for (alias_src, direct_src) in [
        (
            "type Step = i64 -> i64\ndef twice :: Step = \\x -> x * 2\ndef times :: i64 -> Step = \\k x -> x * k\n",
            "type Step = i64 -> i64\ndef twice :: i64 -> i64 = \\x -> x * 2\ndef times :: i64 -> i64 -> i64 = \\k x -> x * k\n",
        ),
        (
            "type Step = i64 -> i64\ndef times :: i64 -> Step\nfn times k x = x * k\n",
            "type Step = i64 -> i64\ndef times :: i64 -> i64 -> i64\nfn times k x = x * k\n",
        ),
        (
            "type Fun<'a, 'b> = 'a -> 'b\ndef times :: i64 -> Fun<i64, i64> = \\k x -> x * k\n",
            "type Fun<'a, 'b> = 'a -> 'b\ndef times :: i64 -> i64 -> i64 = \\k x -> x * k\n",
        ),
        (
            "type Pred<'a> = ref 'a -> bool\ndef long :: i64 -> Pred<string> = \\n text -> text.length > n\n",
            "type Pred<'a> = ref 'a -> bool\ndef long :: i64 -> ref string -> bool = \\n text -> text.length > n\n",
        ),
        (
            "type Step = i64 -> i64\ntype More = i64 -> Step\ndef f :: More = \\a b -> a - b\n",
            "type Step = i64 -> i64\ntype More = i64 -> Step\ndef f :: i64 -> i64 -> i64 = \\a b -> a - b\n",
        ),
        (
            "type Thunk = unit -> i64\ndef run :: i64 -> Thunk = \\k () -> k\n",
            "type Thunk = unit -> i64\ndef run :: i64 -> unit -> i64 = \\k () -> k\n",
        ),
    ] {
        assert_same_ir(alias_src, direct_src);
    }

    // Pure alias result keeps the inner lambda as a returned value, and existing forms keep working.
    let kept = "\
type Step = i64 -> i64
type Thunk = unit -> i64
type P = pure (i64 -> i64)
def add :: i64 -> i64 -> i64 = \\a b -> a + b
def adder :: i64 -> P = \\k -> \\a -> a + k
def inc :: Step = add 1
def nine :: unit -> i64 = \\() -> 9
def seven :: Thunk = \\() -> { \\() -> 7 }
def seven_fn :: Thunk = \\() -> nine
def twice :: Step = \\x -> x * 2
def times :: i64 -> Step = \\k x -> x * k
test \"gb48\" =
    assert (twice 7 == 14 && times 3 7 == 21)
    assert ((adder 3) 4 == 7)
    assert (inc() 7 == 8)
    assert (seven() () == 7 && seven_fn() () == 9)
";
    let module = analyze_current(kept).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    for (target, optimization, backend) in [
        (Target::Native, 0, Backend::Llvm),
        (Target::Native, 3, Backend::Llvm),
        (Target::Native, 0, Backend::Fast),
        (Target::Wasm32, 0, Backend::Llvm),
    ] {
        let report = run_tests(
            &module,
            &TestOptions {
                target,
                optimization,
                backend,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("{target:?} -O{optimization} {backend:?}: {}", e.message));
        assert!(
            report.results[0].failure.is_none(),
            "{target:?} -O{optimization} {backend:?}: {:?}",
            report.results[0]
        );
    }

    // Non-function alias still reports E1006 with exact parameter counts.
    let err = analyze_current("type Id = i64\ndef times :: i64 -> Id = \\k x -> x * k\n")
        .expect_err("Id must fail");
    assert_eq!(err.code, "E1006", "{}", err.message);
    assert_eq!(
        err.message, "signature expects 1 parameters, definition has 2",
        "{}",
        err.message
    );
}

#[test]
fn gd58_bigint_type_name_matches_bigint_with_aliases_and_public_decls() {
    use tsuzuri::analyze_current;
    let assert_same_ir = |lower_src: &str, upper_src: &str| {
        let a = analyze_current(lower_src)
            .unwrap_or_else(|e| panic!("lower {}: {}\n{lower_src}", e.code, e.message));
        let b = analyze_current(upper_src)
            .unwrap_or_else(|e| panic!("upper {}: {}\n{upper_src}", e.code, e.message));
        for wasm in [false, true] {
            assert_eq!(
                llvm::emit_target(&a, llvm::Entry::Library, wasm).unwrap(),
                llvm::emit_target(&b, llvm::Entry::Library, wasm).unwrap(),
                "wasm={wasm}\n{lower_src}"
            );
        }
    };
    let lower = "\
type Meters = i64
type Big = bigint
record Boxed { value: bigint }
union Wrap = Num of bigint | Empty
def next :: bigint -> bigint = \\x -> x + 1n
def opt :: Maybe<bigint> -> i64 = \\m -> match m with | Some b -> (match b with | 2n -> 1 | _ -> 0) | None -> 0
def arr :: [bigint] -> i64 = \\xs -> xs.length
def id<'a> :: 'a -> 'a = \\x -> x
def use_all :: unit -> i64 = \\() ->
    let b: bigint = 2
    let c: Big = id::<bigint> b
    let w = Wrap.Num c
    let bx = Boxed { value: next c }
    match w with
    | Wrap.Num n -> (if n == 2n && bx.value == 3n then opt (Some b) + arr [b] else 0)
    | Wrap.Empty -> 0
";
    let upper = lower.replace("bigint", "BigInt");
    assert_same_ir(lower, &upper);
    // Without aliases, public decls with `bigint` also succeed.
    analyze_current(
        "record Boxed { value: bigint }\nunion Wrap = Num of bigint\ndef next :: bigint -> bigint = \\x -> x + 1n\n",
    )
    .unwrap();
    // Unknown names and private leaks keep their diagnostics.
    rejects("type Missing = Unknown", "E1004");
    rejects(
        "private record Secret { x: i64 }\ndef leak :: Secret -> i64 = \\s -> s.x",
        "E1022",
    );
}

#[test]
fn gd58_oversized_radix_literal_rejects_linearly_and_bigint_accepts_hex() {
    use tsuzuri::analyze_current;
    let huge = format!("let _x = 0x{}\n0\n", "f".repeat(100_000));
    let err = analyze_current(&huge).expect_err("oversized hex literal must fail");
    assert_eq!(err.code, "E1009", "{}", err.message);
    analyze_current("let _b: BigInt = 0x100000000000000000000000000000000\n0\n")
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}

#[test]
fn gb48_deferred_pure_alias_rejects_misplaced_inner_contract() {
    use tsuzuri::analyze_current;
    let bad = "type P = pure (i64 -> i64)\ndef make :: i64 -> P = \\a -> \\b ->\n    @requires a > 0\n    b\n0\n";
    let err = analyze_current(bad).expect_err("inner lambda contract must fail");
    assert_eq!(err.code, "E1033", "{}", err.message);
    assert_eq!(err.kind, Some("contract_misplaced"), "{err:?}");

    let ok = "type P = pure (i64 -> i64)\ndef make :: i64 -> P = \\a ->\n    @requires a > 0\n    \\b -> b\n0\n";
    analyze_current(ok).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}
