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
