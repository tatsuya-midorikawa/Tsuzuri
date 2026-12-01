use super::*;

#[cfg(test)]
mod tests {
    use super::{Builtin, ModuleOrigin, Type};
    use crate::analyze;

    #[test]
    fn interior_mutability_reaches_atomics_and_mutexes_at_any_depth() {
        let module = analyze(
            "record Plain { count: i64, names: [string] }\n\
             record Counter { hits: Atomic<i64> }\n\
             record Nested { inner: Counter, name: string }\n\
             record Locked { value: Mutex<[i64]> }\n\
             record Behind { counter: Arc<Atomic<i64>> }\n\
             record Linked { value: i64, next: Maybe<Arc<Mutex<Linked>>> }\n\
             0",
        )
        .unwrap();
        let types = module.types();
        let record = |name: &str| {
            let id = module
                .records
                .iter()
                .position(|record| {
                    record.origin == ModuleOrigin::User
                        && record.name.rsplit('.').next() == Some(name)
                })
                .unwrap();
            Type::Record(id, Box::default())
        };
        for (ty, expected) in [
            (Type::I64, false),
            (Type::String, false),
            (record("Plain"), false),
            (Type::Array(Box::new(record("Plain"))), false),
            (Type::Reference(Box::new(record("Plain")), false), false),
            (record("Counter"), true),
            (Type::Reference(Box::new(record("Counter")), false), true),
            (Type::Array(Box::new(record("Counter"))), true),
            (record("Nested"), true),
            (record("Locked"), true),
            (record("Behind"), true),
            (record("Linked"), true),
        ] {
            assert_eq!(ty.has_interior_mutability(&types), expected, "{ty:?}");
        }
    }

    #[test]
    fn string_comparison_borrows_do_not_make_pipelines_nonconsuming() {
        for literal in [r#""owned""#, r#"u8"owned""#] {
            let prefix = format!("let text = {literal}\nlet result = text |> to_string\n");
            let error = analyze(&format!("{prefix}text.length")).unwrap_err();
            assert_eq!(error.code, "E1012", "{}", error.message);
            let module = analyze(&format!("{prefix}result.length")).unwrap();
            for wasm in [false, true] {
                crate::llvm::emit_target(&module, crate::llvm::Entry::Library, wasm).unwrap();
            }
        }
    }

    #[test]
    fn rejects_std_definitions_of_qualified_builtins() {
        let error = crate::analyze_modules_with_std(
            &[("Main", "0")],
            &[(
                "std/Int.tz",
                "def test_add :: i64 -> i64 -> i64\nfn test_add x y = x",
            )],
        )
        .unwrap_err();
        assert_eq!(error.code, "E1001", "{}", error.message);
        assert_eq!(error.span.source, Some(1));
    }

    #[test]
    fn describes_every_builtin_with_a_parameterized_scheme() {
        let mut names = std::collections::BTreeSet::new();
        for builtin in Builtin::ALL {
            let scheme = builtin.scheme();
            assert!(
                names.insert(builtin.name()),
                "{} is listed twice",
                builtin.name()
            );
            if *builtin == Builtin::VecEmpty {
                assert!(scheme.parameters.is_empty());
                assert_eq!(scheme.variables, ["a"]);
            }
            let mut variables = Vec::new();
            for constraint in &scheme.constraints {
                constraint.ty.variables(&mut variables);
            }
            assert!(
                variables.iter().all(|name| scheme.variables.contains(name)),
                "{} constrains an unused variable",
                builtin.name()
            );
        }
    }

    #[test]
    fn checks_value_types_higher_order_and_forward_recursion() {
        let source = "
            record Vec2 { x: f64, y: f64 }
            fn rec even(n: i64) -> bool { if n == 0 { true } else { odd(n - 1) } }
            fn rec odd(n: i64) -> bool { if n == 0 { false } else { even(n - 1) } }
            fn apply(f: fn(i64) -> i64, n: i64) -> i64 { f(n) }
            fn square(n: i64) -> i64 { n * n }
            export fn answer() -> i64 {
                let points = [Vec2 { y: 4.0, x: 3.0 }, Vec2 { x: 0.0, y: 1.0 }];
                let first = points[0];
                let distance = sqrt(first.x * first.x + first.y * first.y);
                let x = apply(square, 6);
                let x = x + to_int(distance);
                if even(10) { x + 1 } else { points.length }
            }";
        assert!(analyze(source).is_ok());
    }

    #[test]
    fn accepts_minimum_integer_and_annotated_empty_values() {
        assert!(
            analyze(
                "record Empty {}
                 fn f() -> i64 { let a: [i64] = []; let _ = Empty {}; -9223372036854775808 + a.length }
                 export fn empty() -> unit {}"
            )
            .is_ok()
        );
    }

    #[test]
    fn rejects_invalid_programs_with_stable_codes() {
        for (source, code) in [
            ("fn f() -> i64 { true }", "E1003"),
            ("fn f(x: i64, x: i64) -> i64 { x }", "E1001"),
            ("fn sqrt() -> i64 { 1 }", "E1001"),
            ("fn f() -> i64 { missing }", "E1002"),
            ("fn f() -> Missing { 1 }", "E1004"),
            ("fn f() -> i64 { 1 + 1.0 }", "E1003"),
            ("fn f() -> i64 { 1(true) }", "E1005"),
            ("fn f() -> i64 { f(1) }", "E1006"),
            ("fn f() -> i64 { 1 |> f }", "E1006"),
            ("fn f() -> i64 { 9223372036854775808 }", "E1009"),
            ("fn f() -> i64 { -9223372036854775809 }", "E1009"),
            ("fn f() -> i64 { let xs = []; 0 }", "E1004"),
            ("fn f() -> i64 { let xs = [1, true]; 0 }", "E1003"),
            (
                "record R { x: i64 } fn f() -> bool { [R { x: 1 }] == [R { x: 1 }] }",
                "E1005",
            ),
            ("record R { x: i64 } fn f() -> R { R {} }", "E1007"),
            ("record R { x: i64 } fn f() -> R { R { z: 1 } }", "E1007"),
            (
                "record R { x: i64 } fn f() -> i64 { R { x: 1 }.z }",
                "E1007",
            ),
            (
                "record R { x: string } export fn f(r: R) -> i64 { r.x.length }",
                "E1008",
            ),
            ("export fn f(x: unit) -> i64 { 1 }", "E1008"),
            ("record A { b: B } record B { a: A }", "E1010"),
            ("record A { a: [A] }", "E1010"),
            ("fn f(a: [i64; -1]) -> i64 { 0 }", "E0002"),
        ] {
            let error = analyze(source).expect_err(source);
            assert_eq!(error.code, code, "{source}: {}", error.message);
        }
    }

    #[test]
    fn checks_all_branches_and_respects_lexical_scope() {
        assert!(analyze("fn f() -> i64 { if true { 1 } else { false } }").is_err());
        assert!(analyze("fn f() -> i64 { let x = { let y = 1; y }; y }").is_err());
        assert!(analyze("fn f() -> i64 { let x = 1; { let x = x + 1; x } }").is_ok());
    }

    #[test]
    fn type_stays_four_words() {
        // Fixed-length arrays (A16) must not grow every type and typed expression.
        assert!(std::mem::size_of::<super::Type>() <= 32);
    }

    #[test]
    fn accepts_exact_value_limits_and_rejects_the_next_scalar() {
        assert!(analyze("fn f(x: [i64]) -> i64 { x.length }").is_ok());
        assert!(analyze("record Nested { values: [[i64]] }").is_ok());
        let fields = (0..4096)
            .map(|index| format!("f{index}: i64"))
            .collect::<Vec<_>>()
            .join(", ");
        assert!(analyze(&format!("record Full {{ {fields} }}")).is_ok());
        assert_eq!(
            analyze(&format!("record TooLarge {{ {fields}, extra: i64 }}"))
                .unwrap_err()
                .code,
            "E1010"
        );
    }

    /// The recursive-layout error names an anonymous union by its members (A24). The cycle check
    /// (`recursive.rs`) makes every cycle through a union a heap node first, so no source reaches
    /// this message today; the message itself is what the test pins.
    #[test]
    fn recursive_layout_error_displays_members() {
        let module = analyze(
            "union Shape = Dot | Text of string\ndef f :: (i64 | string) -> i64 = \\v -> 0\n0",
        )
        .unwrap();
        let types = module.types();
        let id = |name: &str| {
            module
                .unions
                .iter()
                .position(|union| union.name == name)
                .unwrap()
        };
        let anonymous = Type::Union(
            id("$anonymous.Union$2"),
            vec![Type::I64, Type::String].into(),
        );
        assert_eq!(
            super::recursive_union_layout(&anonymous, &types),
            "recursive union layout for '(i64 | string)'; recursive heap types are not supported in 0.1"
        );
        let named = Type::Union(id("Main.Shape"), Box::default());
        assert_eq!(
            super::recursive_union_layout(&named, &types),
            "recursive union layout for 'Main.Shape'; recursive heap types are not supported in 0.1"
        );
    }

    /// The synthesized declarations of anonymous unions are registered only in the tables by id
    /// (A24): no table by name holds them or their cases, so no lookup, suggestion or listing
    /// finds them, whatever a later filter does.
    #[test]
    fn synthetic_names_are_not_registered() {
        use super::{Diagnostics, Names, UnionDecl, anonymous_union, collect_unions};
        use std::collections::BTreeMap;
        let program = crate::parser::parse("union Shape = Dot | Line of i64\n").unwrap();
        let synthesized = anonymous_union::declarations();
        let declarations: Vec<(&str, &UnionDecl)> = program
            .unions
            .iter()
            .map(|union| ("Main", union))
            .chain(
                synthesized
                    .iter()
                    .map(|union| (anonymous_union::MODULE, union)),
            )
            .collect();
        let mut names = Names::default();
        let mut diagnostics = Diagnostics::new(0);
        collect_unions(&declarations, &mut names, &mut diagnostics).unwrap();
        // The tables by id hold every declaration, in order.
        assert_eq!(names.union_names.len(), 32);
        assert_eq!(names.union_arities.len(), 32);
        assert_eq!(names.union_lengths.len(), 32);
        assert_eq!(names.union_names[0], "Main.Shape");
        assert_eq!(names.union_names[1], "$anonymous.Union$2");
        assert_eq!(names.union_names[31], "$anonymous.Union$32");
        assert_eq!(names.union_arities[31], 32);
        // The tables by name hold the user's union and its cases, and nothing else.
        let synthetic = |text: &str| text.contains('$');
        assert_eq!(names.unions.keys().collect::<Vec<_>>(), ["Main.Shape"]);
        assert_eq!(
            names.union_aliases,
            BTreeMap::from([("Shape".to_owned(), vec!["Main.Shape".to_owned()])])
        );
        assert_eq!(
            names.cases.keys().collect::<Vec<_>>(),
            ["Main.Dot", "Main.Line"]
        );
        assert_eq!(
            names.case_aliases.keys().collect::<Vec<_>>(),
            ["Dot", "Line"]
        );
        for name in names
            .unions
            .values()
            .map(|info| &info.name)
            .chain(names.union_aliases.values().flatten())
            .chain(names.cases.values().map(|case| &case.info.name))
            .chain(names.case_aliases.values().flatten())
        {
            assert!(!synthetic(name), "{name}");
        }
        assert!(names.records.keys().all(|name| !synthetic(name)));
        assert!(names.functions.keys().all(|name| !synthetic(name)));
    }
}

#[cfg(test)]
mod allocation_tests {
    use super::*;

    fn child_signature(expression: &TypedExpr) -> (Span, String) {
        (expression.span, format!("{:?}", expression.kind))
    }

    fn verify_children(expression: &mut TypedExpr) -> Result<(), Diagnostic> {
        let expected: Vec<_> = expression
            .children()
            .into_iter()
            .map(child_signature)
            .collect();
        let mut shared = Vec::new();
        expression.try_for_each_child(&mut |child| {
            shared.push(child_signature(child));
            Ok(())
        })?;
        assert_eq!(shared, expected);
        let mut mutable = Vec::new();
        expression.try_for_each_child_mut(&mut |child| {
            mutable.push(child_signature(child));
            Ok(())
        })?;
        assert_eq!(mutable, expected);
        if !expected.is_empty() {
            let mut visited = 0;
            let failure = expression.try_for_each_child_mut(&mut |child| {
                visited += 1;
                Err(Diagnostic::of(
                    DiagnosticKind::PolymorphicTypeExpansionLimit,
                    "visitor stopped",
                    child.span,
                ))
            });
            assert_eq!(visited, 1);
            assert_eq!(failure.unwrap_err().span, expected[0].0);
        }
        expression.try_for_each_child_mut(&mut verify_children)
    }

    #[test]
    fn allocation_free_visitors_preserve_child_order_and_short_circuit() {
        for fixture in [
            "control",
            "computations",
            "exceptions",
            "string_interpolation",
            "local_recursion",
            "const_functions",
            "dyn_dispatch",
            "fixed_arrays",
        ] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(fixture);
            let mut module = crate::driver::Project::load(&path)
                .unwrap()
                .analyze_all()
                .unwrap();
            for function in &mut module.functions {
                verify_children(&mut function.body).unwrap();
            }
        }
    }

    #[test]
    fn frozen_types_reject_nested_mutability_and_hidden_opaque_state() {
        let module = crate::analyze(
            "record Plain { values: [i64] }\n\
             record Nested { cells: [Atomic<i64>] }\n\
             def plain :: ref Plain -> unit = \\_value -> ()\n\
             def atomic :: ref Atomic<i64> -> unit = \\_value -> ()\n\
             def nested :: ref Nested -> unit = \\_value -> ()\n\
             def mutex :: ref Mutex<i64> -> unit = \\_value -> ()\n\
             def sender :: ref DataChannel.Sender<i64> -> unit = \\_value -> ()\n\
             def receiver :: ref DataChannel.Receiver<i64> -> unit = \\_value -> ()",
        )
        .unwrap();
        for function in &module.functions {
            let frozen = function.parameters[0].ty.is_frozen(&module.types());
            assert_eq!(frozen, function.name == "plain", "{}", function.name);
        }
        for ty in [
            Type::Error,
            Type::Variable("a".into()),
            Type::Infer(0),
            Type::Reference(Box::new(Type::Integer(64, true)), true),
            Type::Shared(Box::new(Type::Integer(64, true)), SharedKind::Arc),
            Type::function(vec![], Type::Unit),
        ] {
            assert!(!ty.is_frozen(&module.types()), "{ty:?}");
        }
    }
}

/// The frontend shares these types between threads (PB04). Putting an `Rc`, a `Cell` or a
/// `RefCell` into one of them stops this test from compiling.
#[cfg(test)]
mod thread_safety {
    use super::*;

    fn send<T: Send>() {}
    fn sync<T: Sync>() {}

    #[test]
    fn frontend_data_crosses_threads() {
        send::<Result<Program, Vec<Diagnostic>>>();
        sync::<Program>();
        sync::<crate::SourceInput<'static>>();
        sync::<ModuleInput<'static>>();
        send::<crate::frontend_cache::Parsed>();
        sync::<crate::frontend_cache::FrontendCache>();
        send::<CheckedModule>();
        sync::<CheckedModule>();
        sync::<CheckedRecord>();
        sync::<CheckedUnion>();
        send::<CheckedFunction>();
        sync::<CheckedFunction>();
        send::<TypedExpr>();
        send::<TypeContext<'static>>();
        sync::<TypeContext<'static>>();
        sync::<Names>();
        sync::<polymorph::Classes>();
        sync::<polymorph::Scheme>();
        send::<polymorph::Inference>();
        send::<Checker<'static>>();
    }
}
