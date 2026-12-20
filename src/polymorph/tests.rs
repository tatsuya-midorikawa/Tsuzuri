use super::*;

#[cfg(test)]
mod tests {
    use super::{SpecializationLimits, TEST_LIMITS, specialization_limits};

    /// Limits small enough to reach in a debug test; `tests/e2e.mjs` reaches the real ones.
    const SMALL: SpecializationLimits = SpecializationLimits {
        total: 64,
        depth: 3,
    };

    fn analyze_within(sources: &[(&str, &str)]) -> Result<(), (&'static str, String)> {
        TEST_LIMITS.set(Some(SMALL));
        let result = crate::analyze_modules(sources);
        TEST_LIMITS.set(None);
        result.map(|_| ()).map_err(|error| {
            let data = error.into_data();
            (data.code, data.message)
        })
    }

    /// A program with exactly the limit of specializations, then one more. The std modules,
    /// `HashMap` and `HashSet` among them, are loaded but specialize nothing on their own.
    fn reaches_the_specialization_limit() {
        use std::fmt::Write;
        let mut source = String::from("def id :: 'a -> 'a\nfn id x = x\n");
        for index in 0..SMALL.total {
            writeln!(
                source,
                "record R{index} {{ value: i8 }}\nfn f{index}(x: R{index}) -> R{index} {{ id x }}"
            )
            .unwrap();
        }
        assert_eq!(analyze_within(&[("Main", &source)]), Ok(()));
        source.push_str("fn extra(x: [i8]) -> [i8] { id x }");
        let (code, message) = analyze_within(&[("Main", &source)]).unwrap_err();
        assert_eq!(code, "E1017");
        assert_eq!(
            message,
            "more than 64 specializations of generic functions; call them at fewer distinct types, or use 'dyn' for values of many types"
        );
    }

    /// PB08 O3: `matching_instance` tries the instances of a class in order and drops the error
    /// of each one that does not unify; a successful analysis writes no mismatch message.
    #[test]
    fn instance_trials_write_no_mismatch_message() {
        let texts = || super::MISMATCH_TEXTS.with(std::cell::Cell::get);
        let before = texts();
        crate::analyze(
            "record Box<'a> { value: 'a }\nclass Size<'a> { def size :: ref 'a -> i64 }\n\
            instance Size<'a> => Size<Box<'a>> { fn size value = Size.size (ref value.value) }\n\
            instance Size<string> { fn size value = value.length }\ninstance Size<[i32]> { fn size value = Array.len value }\n\
            record Point { x: i64, label: string } deriving (Eq, Ord, Display)\n\
            let boxed = Box { value: Box { value: \"abc\" } }\nlet items = [1, 2, 3]\n\
            let p = Point { x: 1, label: \"p\" }\nlet q = Point { x: 2, label: \"q\" }\n\
            let order = if p < q then 1 else 0\nlet shown = Display.display (ref p)\n\
            Size.size (ref boxed) + Size.size (ref items) + order + shown.length",
        )
        .unwrap();
        assert_eq!(
            texts(),
            before,
            "a successful analysis wrote mismatch messages"
        );
        // A reported mismatch still has its message.
        let error = crate::analyze("let x: i64 = \"text\"\nx").unwrap_err();
        assert_eq!(error.code, "E1003", "{error:?}");
        assert!(texts() > before);
    }

    /// PB08 O3: a quiet inference decides every unification as one that writes its messages: the
    /// same result, the same code, kind and span of an error, the same solutions. Only the message
    /// of an `E1003` is left empty.
    #[test]
    fn quiet_inference_unifies_like_the_loud_one() {
        use super::Inference;
        use crate::check::Type;
        use crate::diagnostic::Span;
        let module = crate::analyze(
            "record Pair<'a> { first: 'a }\nunion Choice<'a> = Picked of 'a | Neither\n\
            let p = Pair { first: 1 }\nlet c: Choice<i64> = Neither\np.first",
        )
        .unwrap();
        let types = module.types();
        let pair = module
            .records
            .iter()
            .position(|record| record.name == "Main.Pair")
            .unwrap();
        let choice = module
            .unions
            .iter()
            .position(|union| union.name == "Main.Choice")
            .unwrap();
        let infer = Type::Infer;
        let array = |ty| Type::Array(Box::new(ty));
        let record = |arguments: Vec<Type>| Type::Record(pair, arguments.into());
        let union = |arguments: Vec<Type>| Type::Union(choice, arguments.into());
        let fixed = |ty, length| Type::FixedArray(Box::new(ty), Box::new(Type::Length(length)));
        let tuple = Type::Tuple;
        let cases = [
            (Type::I64, Type::I64),
            (Type::I64, Type::Bool),
            (infer(0), array(Type::I64)),
            (array(infer(0)), array(Type::String)),
            (array(Type::I64), Type::List(Box::new(Type::I64))),
            (
                tuple(vec![Type::I64, infer(1)]),
                tuple(vec![Type::I64, Type::Bool]),
            ),
            (
                tuple(vec![Type::I64, Type::I64]),
                tuple(vec![Type::I64, Type::Bool]),
            ),
            (record(vec![Type::I64]), record(vec![Type::Bool])),
            (record(vec![infer(0)]), record(vec![Type::Bool])),
            (
                record(vec![tuple(vec![infer(0), Type::I64])]),
                record(vec![tuple(vec![Type::Bool, Type::Bool])]),
            ),
            (
                union(vec![array(Type::I64)]),
                union(vec![array(Type::Bool)]),
            ),
            (union(vec![infer(1)]), record(vec![infer(1)])),
            (fixed(Type::I64, 3), fixed(Type::I64, 4)),
            (fixed(infer(0), 2), fixed(Type::Bool, 2)),
            (fixed(Type::I64, 2), fixed(Type::Bool, 2)),
            (infer(0), array(infer(0))),
            (
                Type::function(vec![Type::I64], Type::Bool),
                Type::function(vec![Type::I64], Type::I64),
            ),
            (
                Type::function(vec![infer(0)], infer(1)),
                Type::function(vec![Type::String], Type::Unit),
            ),
            (
                Type::Reference(Box::new(Type::I64), false),
                Type::Reference(Box::new(Type::I64), true),
            ),
        ];
        let (mut unified, mut failed) = (0, 0);
        for (actual, expected) in &cases {
            let run = |mut inference: Inference| {
                let variables = [inference.fresh(), inference.fresh()];
                let result = inference.unify(actual, expected, &types, Span::default());
                (
                    result,
                    variables.map(|variable| inference.resolve(&variable)),
                )
            };
            let (loud, loud_solutions) = run(Inference::default());
            let (quiet, quiet_solutions) = run(Inference::quiet());
            let case = format!("{actual:?} and {expected:?}");
            assert_eq!(quiet_solutions, loud_solutions, "{case}");
            match (loud, quiet) {
                (Ok(()), Ok(())) => unified += 1,
                (Err(loud), Err(quiet)) => {
                    failed += 1;
                    assert_eq!(
                        (quiet.code, quiet.kind, quiet.span),
                        (loud.code, loud.kind, loud.span),
                        "{case}"
                    );
                    if loud.code == "E1003" {
                        assert!(!loud.message.is_empty(), "{case}");
                        assert!(quiet.message.is_empty(), "{case}: {}", quiet.message);
                    } else {
                        assert_eq!(quiet.message, loud.message, "{case}");
                    }
                }
                (loud, quiet) => panic!("{case}: {loud:?} but quietly {quiet:?}"),
            }
        }
        assert!(unified >= 5 && failed >= 10, "{unified} {failed}");
    }

    #[test]
    fn literal_site_follows_the_bound_variables() {
        use super::Inference;
        use crate::check::Type;
        use crate::diagnostic::Span;
        let module = crate::analyze("0").unwrap();
        let types = module.types();
        let (first, second, third) = (Span::new(10, 11), Span::new(20, 21), Span::new(30, 31));
        // The literal's variable is bound to another variable, which takes a type afterwards.
        let mut inference = Inference::default();
        let (literal, other) = (inference.fresh(), inference.fresh());
        inference.integer_literal_default(&literal);
        assert_eq!(inference.literal_site(&literal), None);
        inference.unify(&literal, &other, &types, first).unwrap();
        assert_eq!(inference.literal_site(&literal), None);
        inference
            .unify(&other, &Type::Unit, &types, second)
            .unwrap();
        assert_eq!(inference.literal_site(&literal), Some(second));
        // So is the other way round: another variable is bound to the literal's.
        let mut inference = Inference::default();
        let (other, literal) = (inference.fresh(), inference.fresh());
        inference.integer_literal_default(&literal);
        inference.unify(&other, &literal, &types, first).unwrap();
        inference
            .unify(&other, &Type::String, &types, third)
            .unwrap();
        assert_eq!(inference.literal_site(&literal), Some(third));
        // The literal's type is an expected type that was already bound to an open variable.
        let mut inference = Inference::default();
        let (expected, root) = (inference.fresh(), inference.fresh());
        inference.unify(&expected, &root, &types, first).unwrap();
        inference.integer_literal_default(&expected);
        inference.unify(&root, &Type::Bool, &types, second).unwrap();
        assert_eq!(inference.literal_site(&expected), Some(second));
        // A variable that is no integer literal keeps no site, and neither does a float literal.
        let mut inference = Inference::default();
        let (plain, float) = (inference.fresh(), inference.fresh());
        inference.default_numeric(&float, Type::F64);
        inference.unify(&plain, &Type::Unit, &types, first).unwrap();
        inference
            .unify(&float, &Type::Unit, &types, second)
            .unwrap();
        assert_eq!(inference.literal_site(&plain), None);
        assert_eq!(inference.literal_site(&float), None);
        // A literal that no expression decides takes its default, which is no site.
        let mut inference = Inference::default();
        let literal = inference.fresh();
        inference.integer_literal_default(&literal);
        inference.apply_defaults();
        assert_eq!(inference.resolve(&literal), Type::I32);
        assert_eq!(inference.literal_site(&literal), None);
        // A trial that `unifies` undoes leaves no site, and the later use is the one recorded.
        let mut inference = Inference::default();
        let literal = inference.fresh();
        inference.integer_literal_default(&literal);
        assert!(inference.unifies(&literal, &Type::Unit, &types, |_| true));
        assert_eq!(inference.literal_site(&literal), None);
        inference
            .unify(&literal, &Type::Unit, &types, third)
            .unwrap();
        assert_eq!(inference.literal_site(&literal), Some(third));
        // A watermark that is rolled back forgets the site with the solution; a committed one
        // keeps it.
        let mut inference = Inference::default();
        let literal = inference.fresh();
        inference.integer_literal_default(&literal);
        let mark = inference.begin_watermark();
        inference
            .unify(&literal, &Type::Unit, &types, first)
            .unwrap();
        inference.rollback_watermark(mark);
        assert_eq!(inference.literal_site(&literal), None);
        let mark = inference.begin_watermark();
        inference
            .unify(&literal, &Type::Bool, &types, second)
            .unwrap();
        inference.commit_watermark(mark);
        assert_eq!(inference.literal_site(&literal), Some(second));
        // A variable made inside a rolled-back watermark leaves nothing for the variable that takes
        // its number next.
        let mut inference = Inference::default();
        let mark = inference.begin_watermark();
        let literal = inference.fresh();
        inference.integer_literal_default(&literal);
        inference
            .unify(&literal, &Type::Unit, &types, first)
            .unwrap();
        inference.rollback_watermark(mark);
        let plain = inference.fresh();
        assert_eq!(plain, literal);
        inference
            .unify(&plain, &Type::Unit, &types, second)
            .unwrap();
        assert_eq!(inference.literal_site(&plain), None);
    }

    /// W44, spec 3: the literal stays the place of its broken constraint when the deciding
    /// expression is unknown, empty, in another source, or the literal itself.
    #[test]
    fn deciding_site_falls_back_to_the_literal() {
        use super::deciding_site;
        use crate::diagnostic::Span;
        let literal = Span::new(10, 11);
        let later = Span::new(20, 21);
        assert_eq!(deciding_site(Some(later), literal), Some(later));
        assert_eq!(deciding_site(None, literal), None);
        assert_eq!(deciding_site(Some(Span::new(20, 20)), literal), None);
        assert_eq!(deciding_site(Some(Span::default()), literal), None);
        assert_eq!(deciding_site(Some(later.in_source(1)), literal), None);
        assert_eq!(deciding_site(Some(literal), literal), None);
        // Both in the same other source: the later expression is the place.
        assert_eq!(
            deciding_site(Some(later.in_source(1)), literal.in_source(1)),
            Some(later.in_source(1))
        );
    }

    /// Analyzes each of `programs` on `threads` threads (`Parallelism::eager`: every stage with two
    /// items or more runs on workers) while `matching_instance` compares its trials, and returns how
    /// many trials it compared and how many of them the index narrowed. Every program must check.
    fn compared_instance_trials(programs: &[&[(&str, &str)]], threads: usize) -> (usize, usize) {
        use crate::check::ModuleOrigin;
        use crate::parallel::COMPARE_INSTANCE_TRIALS;
        use std::sync::atomic::Ordering::Relaxed;
        /// The tests that compare take turns, so that the counts are theirs alone.
        static COMPARING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        /// Turns the switch off again, also when an analysis panics.
        struct Off;
        impl Drop for Off {
            fn drop(&mut self) {
                COMPARE_INSTANCE_TRIALS.set(false);
            }
        }
        let _turn = COMPARING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = super::COMPARED_INSTANCE_TRIALS.load(Relaxed);
        let indexed_before = super::INDEXED_INSTANCE_TRIALS.load(Relaxed);
        COMPARE_INSTANCE_TRIALS.set(true);
        let off = Off;
        let results: Vec<_> = programs
            .iter()
            .map(|sources| {
                let std = crate::stdlib::sources_for(sources.iter().map(|(_, text)| *text));
                let inputs: Vec<_> = sources
                    .iter()
                    .map(|(path, text)| (*path, *text, ModuleOrigin::User))
                    .chain(
                        std.iter()
                            .map(|(path, text)| (*path, *text, ModuleOrigin::Std)),
                    )
                    .map(|(path, text, origin)| crate::SourceInput {
                        path,
                        text,
                        origin,
                        namespace: "",
                        edition: crate::syntax::Edition::LATEST,
                        package: None,
                        scope: None,
                        target: crate::target::TargetProfile::host(),
                        orphan_as_dependency: false,
                    })
                    .collect();
                crate::analyze_inputs_with(
                    &inputs,
                    None,
                    None,
                    crate::parallel::Parallelism::eager(threads),
                )
            })
            .collect();
        drop(off);
        for (sources, result) in programs.iter().zip(results) {
            if let Err(errors) = result {
                panic!("{}: {errors:?}", sources[0].1.lines().next().unwrap_or(""));
            }
        }
        (
            super::COMPARED_INSTANCE_TRIALS.load(Relaxed) - before,
            super::INDEXED_INSTANCE_TRIALS.load(Relaxed) - indexed_before,
        )
    }

    /// PB08 O3 and O3(b): the indexed quiet trials of `matching_instance` choose the same instance
    /// and the same types as trying every instance in order, quietly and with messages, in programs
    /// with many instances and in std (a program that names every opt-in module loads all of it).
    /// The comparison reaches the workers of the parallel stages: it compares as many trials on 8
    /// threads as on 1.
    #[test]
    fn quiet_instance_trials_choose_like_loud_ones() {
        let every_std = format!(
            "// {}\n0\n",
            crate::stdlib::OPT_IN
                .iter()
                .map(|module| module.module)
                .collect::<Vec<_>>()
                .join(" ")
        );
        let programs: [&[(&str, &str)]; 15] = [
            &[(
                "Main.tz",
                include_str!("../../tests/fixtures/in_place_writes/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../../tests/fixtures/user_drop/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../../tests/fixtures/string_interpolation/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../../tests/fixtures/generic_records/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../../tests/fixtures/text_user_instance/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../../tests/fixtures/monoid/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../../tests/fixtures/display_parse/Main.tz"),
            )],
            &[(
                "Main.tz",
                include_str!("../../tests/fixtures/hash_map/Main.tz"),
            )],
            &[("Main.tz", include_str!("../../tests/fixtures/json/Main.tz"))],
            &[
                (
                    "Main.tz",
                    include_str!("../../tests/fixtures/typeclasses/Main.tz"),
                ),
                (
                    "Traits.tt",
                    include_str!("../../tests/fixtures/typeclasses/Traits.tt"),
                ),
            ],
            &[
                (
                    "Main.tz",
                    include_str!("../../tests/fixtures/dyn_dispatch/Main.tz"),
                ),
                (
                    "Shapes.tt",
                    include_str!("../../tests/fixtures/dyn_dispatch/Shapes.tt"),
                ),
            ],
            &[
                (
                    "Main.tz",
                    include_str!("../../tests/fixtures/polymorphism/Main.tz"),
                ),
                (
                    "Classes.tt",
                    include_str!("../../tests/fixtures/polymorphism/Classes.tt"),
                ),
                (
                    "Geometry.tz",
                    include_str!("../../tests/fixtures/polymorphism/Geometry.tz"),
                ),
            ],
            &[("Main.tz", every_std.as_str())],
            // Applications of type constructors and anonymous unions, which try every instance.
            &[
                (
                    "Main.tz",
                    include_str!("../../tests/fixtures/higher_kinds/Main.tz"),
                ),
                (
                    "Instances.tz",
                    include_str!("../../tests/fixtures/higher_kinds/Instances.tz"),
                ),
                (
                    "Traits.tt",
                    include_str!("../../tests/fixtures/higher_kinds/Traits.tt"),
                ),
            ],
            &[(
                "Main.tz",
                include_str!("../../tests/fixtures/anonymous_unions/Main.tz"),
            )],
        ];
        let (compared, indexed) = compared_instance_trials(&programs, 1);
        eprintln!("compared {compared} instance trials, {indexed} of them indexed");
        assert!(compared > 1000, "{compared}");
        // Nearly every trial is indexed, and the rest try every instance.
        assert!(
            compared / 10 * 9 < indexed && indexed < compared,
            "{indexed} of {compared}"
        );
        assert_eq!(
            compared_instance_trials(&programs, 8),
            (compared, indexed),
            "on 8 threads"
        );
    }

    /// PB08 O3(b): heads of every kind of outermost constructor, a function head, a variable head
    /// that unifies with every type, and a generic body whose type is a variable: the indexed trials
    /// choose what trying every instance in order chooses.
    #[test]
    fn instance_index_tries_every_head_that_may_unify() {
        let classes = r#"class Tag<'a> { def tag :: ref 'a -> i64 }
class Any<'a> { def any :: ref 'a -> i64 }
"#;
        let main = r#"record Point { x: i64 }
instance Classes.Tag<i64> { fn tag _ = 1 }
instance Classes.Tag<(i64 * i64)> { fn tag _ = 2 }
instance Classes.Tag<(i64 * i64 * i64)> { fn tag _ = 3 }
instance Classes.Tag<'a> => Classes.Tag<['a]> { fn tag _ = 4 }
instance Classes.Tag<string> { fn tag _ = 5 }
instance Classes.Tag<(i64 -> i64)> { fn tag _ = 6 }
instance Classes.Tag<'a> => Classes.Tag<Maybe<'a>> { fn tag _ = 7 }
instance Classes.Tag<Point> { fn tag _ = 8 }
instance Classes.Tag<bool> { fn tag _ = 9 }

instance Classes.Any<'a> { fn any _ = 10 }

def generic :: Classes.Tag<'b> => own 'b -> i64
fn generic value = Classes.Tag.tag (ref value) + Classes.Any.any (ref value)

let f: i64 -> i64 = \x -> x + 1
let five: i64 = 5
let pair: (i64 * i64) = (1, 2)
let triple: (i64 * i64 * i64) = (1, 2, 3)
let items: [i64] = [1]
let maybe: Maybe<i64> = Some 1
let total = Classes.Tag.tag (ref five) + Classes.Tag.tag (ref pair) + Classes.Tag.tag (ref triple) + Classes.Tag.tag (ref items) + Classes.Tag.tag (ref "s") + Classes.Tag.tag (ref f) + Classes.Tag.tag (ref maybe) + Classes.Tag.tag (ref (Point { x: 1 })) + Classes.Tag.tag (ref true) + Classes.Any.any (ref five) + Classes.Any.any (ref "x") + generic five + generic [true]
total
"#;
        let program: &[(&str, &str)] = &[("Main.tz", main), ("Classes.tt", classes)];
        let (compared, _) = compared_instance_trials(&[program], 1);
        assert!(compared > 20, "{compared}");
        assert_eq!(
            compared_instance_trials(&[program], 8).0,
            compared,
            "on 8 threads"
        );
    }

    #[test]
    fn honors_the_exact_specialization_limit() {
        assert_eq!(
            specialization_limits(),
            SpecializationLimits {
                total: 65_536,
                depth: 32,
            }
        );
        reaches_the_specialization_limit();
    }

    #[test]
    fn hash_containers_leave_the_specialization_budget_to_users() {
        reaches_the_specialization_limit();
    }

    /// D14: `Text.length "abc"` specializes the instance method of `string` and the `String.len` that it calls,
    /// one more than the direct call; the `Text` class that every program loads costs nothing unused.
    #[test]
    fn a_text_method_costs_one_more_specialization_than_the_direct_call() {
        use std::fmt::Write;
        let program = |records: usize, call: &str| {
            let mut source = String::from("def id :: 'a -> 'a\nfn id x = x\n");
            for index in 0..records {
                writeln!(
                    source,
                    "record R{index} {{ value: i8 }}\nfn f{index}(x: R{index}) -> R{index} {{ id x }}"
                )
                .unwrap();
            }
            writeln!(source, "let a = {call}\na").unwrap();
            source
        };
        let total = SMALL.total;
        let direct = program(total - 1, "String.len \"abc\"");
        assert_eq!(analyze_within(&[("Main", &direct)]), Ok(()));
        let one_too_many_direct = program(total, "String.len \"abc\"");
        assert_eq!(
            analyze_within(&[("Main", &one_too_many_direct)])
                .unwrap_err()
                .0,
            "E1017"
        );
        let through_text = program(total - 2, "Text.length \"abc\"");
        assert_eq!(analyze_within(&[("Main", &through_text)]), Ok(()));
        let one_too_many = program(total - 1, "Text.length \"abc\"");
        let (code, _) = analyze_within(&[("Main", &one_too_many)]).unwrap_err();
        assert_eq!(code, "E1017");
    }

    #[test]
    fn stops_type_growing_recursion_before_the_global_limit() {
        let growth = |source: &str| {
            let (code, message) = analyze_within(&[("Main", source)]).unwrap_err();
            assert_eq!(code, "E1017", "{source}");
            message
        };
        // A function that calls itself at types wrapping its type parameter, linearly or not,
        // is rejected when it is first specialized.
        for recursion in ["f [x]", "{ f (ref x, 1); f (ref x, true) }"] {
            let message = growth(&format!(
                "def rec f :: 'a -> unit\nfn rec f x = {recursion}\nf 1"
            ));
            assert_eq!(
                message,
                "polymorphic recursion grows the types of 'Main.f' without bound; make the recursive call use the same types"
            );
        }
        // Growth through another function meets the growth depth along the chain.
        let message =
            growth("def rec f :: 'a -> unit = \\x -> g [x]\nand g :: 'a -> unit = \\x -> f x\nf 1");
        assert!(
            message.starts_with("polymorphic recursion grows the types of 'Main."),
            "{message}"
        );
        // Branching growth through another function meets the global limit first, which names
        // the growing function.
        let message = growth(
            "def rec f :: 'a -> unit = \\x ->\n    g (ref x, 1)\n    g (ref x, true)\n    g (ref x, 1.5)\n    g (ref x, \"s\")\nand g :: 'a -> unit = \\x -> f x\nf 1",
        );
        assert!(
            message.starts_with("more than 64 specializations of generic functions; 'Main."),
            "{message}"
        );
        assert!(
            message.ends_with(
                "' keeps being specialized at larger types through its own calls, so make the recursive call use the same types"
            ),
            "{message}"
        );
        // A call that reaches a fixed point is not growth.
        assert_eq!(
            analyze_within(&[(
                "Main",
                "def rec f :: 'a -> 'b -> unit\nfn rec f x y = f x [x]\nf 1 true"
            )]),
            Ok(())
        );
        // Growth that the instances end needs only finitely many specializations.
        let steps = "class Step<'a> {\n    def step :: 'a -> i64\n}\n";
        let main = "instance Steps.Step<i64> {\n    fn rec step value = f [value]\n}\n\ninstance Steps.Step<[i64]> {\n    fn step values = values.length\n}\n\ndef rec f :: Steps.Step<'a> -> i64 = \\value -> Steps.Step.step value\n\nf 5i64\n";
        assert_eq!(
            analyze_within(&[("Main.tz", main), ("Steps.tt", steps)]),
            Ok(())
        );
    }

    #[test]
    fn parallel_specialization_matches_sequential_ir_and_exact_limit() {
        use crate::check::ModuleOrigin;
        use crate::parallel::Parallelism;
        use std::fmt::Write;

        let run_with_threads = |sources: &[(&str, &str)],
                                threads: usize,
                                small_limit: bool|
         -> Result<String, crate::diagnostic::DiagnosticSet> {
            let std = crate::stdlib::sources_for(sources.iter().map(|(_, text)| *text));
            let inputs: Vec<_> = sources
                .iter()
                .map(|(path, text)| (*path, *text, ModuleOrigin::User))
                .chain(
                    std.iter()
                        .map(|(path, text)| (*path, *text, ModuleOrigin::Std)),
                )
                .map(|(path, text, origin)| crate::SourceInput {
                    path,
                    text,
                    origin,
                    namespace: "",
                    edition: crate::syntax::Edition::LATEST,
                    package: None,
                    scope: None,
                    target: crate::target::TargetProfile::host(),
                    orphan_as_dependency: false,
                })
                .collect();
            if small_limit {
                TEST_LIMITS.set(Some(SMALL));
            }
            let analyzed = crate::analyze_inputs_with(
                &inputs,
                None,
                None,
                if threads == 1 {
                    Parallelism::SEQUENTIAL
                } else {
                    Parallelism::eager(threads)
                },
            );
            if small_limit {
                TEST_LIMITS.set(None);
            }
            analyzed.map(|module| crate::llvm::emit(&module, crate::llvm::Entry::Library).unwrap())
        };

        // 1. Exact specialization limit (64) and 65th overflow (E1017) across 1, 2, 3, and 8 threads.
        let mut exact = String::from(
            "def wrap :: 'a -> ('a * i8) = \\x -> (x, 1i8)\ndef leaf :: ('a * i8) -> i8 = \\p -> match p with | (_, b) -> b\n",
        );
        for index in 0..(SMALL.total / 2) {
            writeln!(
                exact,
                "record R{index} {{ v: i8 }}\ndef f{index} :: R{index} -> i8 = \\r -> leaf (wrap r)"
            )
            .unwrap();
        }
        exact.push_str("def main :: unit -> i32 = \\() -> 0i32\n");
        let seq_exact_ir = run_with_threads(&[("Main.tz", &exact)], 1, true).unwrap();
        for threads in [2, 3, 8] {
            let par_ir = run_with_threads(&[("Main.tz", &exact)], threads, true).unwrap();
            assert_eq!(
                par_ir, seq_exact_ir,
                "limit boundary IR diverged at {threads} threads"
            );
        }

        let mut overflow = exact.clone();
        overflow.push_str(
            "record Extra { v: i8 }\ndef f_extra :: Extra -> i8 = \\r -> leaf (wrap r)\n",
        );
        let seq_err = run_with_threads(&[("Main.tz", &overflow)], 1, true).unwrap_err();
        assert_eq!(seq_err.diagnostics[0].code, "E1017");
        for threads in [2, 3, 8] {
            let par_err = run_with_threads(&[("Main.tz", &overflow)], threads, true).unwrap_err();
            assert_eq!(
                par_err, seq_err,
                "E1017 diagnostic diverged at {threads} threads"
            );
        }

        // 2. Dynamic discovery paths: borrowed arithmetic adapters, tuple intrinsics, str,
        // anonymous unions, Dyn.of + upcast, and user Drop glue waves.
        let traits = "class Base<'a> {\n    def base :: ref 'a -> i64\n}\nclass Base<'a> => Derived<'a> {\n    def derived :: ref 'a -> i64\n}\n";
        let dynamic = r#"record Meter { n: i64 }
instance Add<Meter> { fn add a b = Meter { n: a.n + b.n } }
instance Display<Meter> { fn display a = str a.n }
instance Traits.Base<Meter> { fn base a = a.n }
instance Traits.Derived<Meter> { fn derived a = a.n + 1 }

record Guard { tag: i64 }
instance Drop<Guard> { fn drop _self = () }

def apply_bin :: ('a -> 'a -> 'a) -> 'a -> 'a -> 'a = \op a b -> op a b
def pair_eq :: Eq<'a> => ('a * i64) -> ('a * i64) -> bool = \a b ->
    let eq_fn = Eq.eq
    eq_fn (ref a) (ref b)
def show_val :: Display<'a> => 'a -> string = \v -> str v
def hold_guard :: 'a -> i64 = \_x ->
    let _g = Guard { tag: 7 }
    1

def step_one :: i64 -> i64 = \n ->
    let m = apply_bin Add.add (Meter { n: n }) (Meter { n: 2 })
    let s = show_val (Meter { n: m.n })
    let u: (i64 | string) = n
    let u_arr: [(i64 | string)] = [u, "ok"]
    let d_sub: dyn Traits.Derived = Dyn.of (Meter { n: n })
    let d_base: dyn Traits.Base = Dyn.of d_sub
    let eq_ok = if pair_eq (n, 1) (n, 1) then 1 else 0
    Traits.Base.base (ref d_base) + String.len (ref s) + String.len (ref (Display.display (ref u_arr))) + hold_guard n + eq_ok

def step_two :: i64 -> i64 = \n ->
    let m = apply_bin Add.add (Meter { n: n + 3 }) (Meter { n: 4 })
    let u: (i64 | string) = "hi"
    let u_arr: [(i64 | string)] = [u]
    let d_sub: dyn Traits.Derived = Dyn.of (Meter { n: m.n })
    let d_base: dyn Traits.Base = Dyn.of d_sub
    Traits.Base.base (ref d_base) + String.len (ref (Display.display (ref u_arr))) + hold_guard (n, true)

def main :: unit -> i32 = \() ->
    ((step_one 10 + step_two 20) % 100) as i32
"#;
        let prog: &[(&str, &str)] = &[("Main.tz", dynamic), ("Traits.tt", traits)];
        let seq_dyn_ir = run_with_threads(prog, 1, false).unwrap();
        for threads in [2, 3, 8] {
            let par_dyn_ir = run_with_threads(prog, threads, false).unwrap();
            assert_eq!(
                par_dyn_ir, seq_dyn_ir,
                "dynamic specialization IR diverged at {threads} threads"
            );
        }

        // 3. Metadata-only / reference-only generic Drop: `Callback<Handle<i64>>` and
        // `Maybe<ref Handle<i64>>` put `Handle<i64>` in pre-lowering `GenericFunction` / `Method`
        // metadata without owning `Handle<i64>` in any post-lowering expression; `Drop.drop` must
        // not be specialized or consume specialization budget.
        let ref_traits = "class Inspect<'a> {\n    def inspect :: ref 'a -> i64\n}\n";
        let mut ref_only = String::from(
            "record Handle<'a> { value: 'a }\n\
             instance Drop<Handle<'a>> { fn drop _self = () }\n\
             record Callback<'a> { run: ref 'a -> i64 }\n\
             instance RefTraits.Inspect<Callback<'a>> { fn inspect _c = 1 }\n\
             def read_callback :: Callback<'a> -> i64 = \\_c -> 2\n\
             def ignore_ref_maybe :: Maybe<ref 'a> -> i64 = \\_m -> 0\n\
             def metadata_only :: i64 -> i64 = \\n ->\n\
                 let c: Callback<Handle<i64>> = Callback { run: \\_h -> n }\n\
                 let m: Maybe<ref Handle<i64>> = None\n\
                 RefTraits.Inspect.inspect (ref c) + read_callback c + ignore_ref_maybe m\n\
             def id :: 'a -> 'a = \\x -> x\n",
        );
        // `read_callback<Handle<i64>>`, `Inspect.inspect<Handle<i64>>`, and `ignore_ref_maybe<Handle<i64>>`
        // take 3 specializations, leaving `SMALL.total - 3` for `id<RefFill_i>`.
        for index in 0..(SMALL.total - 3) {
            writeln!(
                ref_only,
                "record RefFill{index} {{ v: i8 }}\ndef fill{index} :: RefFill{index} -> RefFill{index} = \\x -> id x"
            )
            .unwrap();
        }
        ref_only.push_str("def main :: unit -> i32 = \\() -> (metadata_only 0) as i32\n");
        let ref_prog: &[(&str, &str)] = &[("Main.tz", &ref_only), ("RefTraits.tt", ref_traits)];
        let has_user_drop_fn = |ir: &str| {
            ir.lines()
                .any(|line| line.contains("@tz.fn.Main.$instance.") && line.contains(".drop"))
        };
        let seq_ref_ir = run_with_threads(ref_prog, 1, true).unwrap();
        assert!(
            !has_user_drop_fn(&seq_ref_ir),
            "metadata-only Handle<i64> specialized its destructor:\n{seq_ref_ir}"
        );
        for threads in [2, 3, 8] {
            let par_ref_ir = run_with_threads(ref_prog, threads, true).unwrap();
            assert_eq!(
                par_ref_ir, seq_ref_ir,
                "metadata-only Drop IR diverged at {threads} threads"
            );
        }

        // 4. Wide frontier whose very first body overflows `SMALL.total`: consumer stops early and
        // reports the exact first E1017 diagnostic across all thread counts.
        let mut wide_overflow = String::from("def id :: 'a -> 'a = \\x -> x\n");
        for index in 0..=SMALL.total {
            writeln!(wide_overflow, "record W{index} {{ v: i8 }}").unwrap();
        }
        writeln!(
            wide_overflow,
            "def first_caller :: i8 -> i8 = \\v ->\n{}",
            (0..=SMALL.total)
                .map(|index| format!("    let _ = id (W{index} {{ v: v }})"))
                .collect::<Vec<_>>()
                .join("\n")
                + "\n    v"
        )
        .unwrap();
        for extra in 0..80 {
            writeln!(
                wide_overflow,
                "def trailing{extra} :: i8 -> i8 = \\v -> id v"
            )
            .unwrap();
        }
        let seq_wide_err = run_with_threads(&[("Main.tz", &wide_overflow)], 1, true).unwrap_err();
        assert_eq!(seq_wide_err.diagnostics[0].code, "E1017");
        for threads in [2, 3, 8] {
            let par_wide_err =
                run_with_threads(&[("Main.tz", &wide_overflow)], threads, true).unwrap_err();
            assert_eq!(
                par_wide_err, seq_wide_err,
                "wide frontier E1017 diagnostic diverged at {threads} threads"
            );
        }

        // 5. Mutually recursive types and shared nonempty-Drop payload wrappers: descendant Drop
        // components are memoized without duplicating entries across wrappers, and cycles preserve
        // all reachable destructors.
        let cyclic = r#"record LeafGuard { id: i64 }
instance Drop<LeafGuard> { fn drop _g = () }
record GuardA { id: i64 }
instance Drop<GuardA> { fn drop _g = () }
record GuardB { id: i64 }
instance Drop<GuardB> { fn drop _g = () }
record GuardC { id: i64 }
instance Drop<GuardC> { fn drop _g = () }

record SharedInner { a: i64, b: i64 }
record SharedBundle { inner: SharedInner, ga: GuardA, gb: GuardB, gc: GuardC }
record WrapOne { tag: i64, payload: SharedBundle }
record WrapTwo { tag: i64, payload: SharedBundle }
record WrapThree { left: SharedBundle, right: SharedBundle }

union NodeA =
    | EndA
    | NextB of [NodeB]
union NodeB =
    | EndB of LeafGuard
    | NextA of [NodeA]

def touch_wrappers :: WrapOne -> WrapTwo -> WrapThree -> i64 = \w1 w2 w3 ->
    w1.payload.inner.a + w2.payload.inner.b + w3.left.inner.a + w3.right.inner.b
def make_bundle :: i64 -> SharedBundle = \n ->
    SharedBundle {
        inner: SharedInner { a: n, b: n + 1 },
        ga: GuardA { id: n },
        gb: GuardB { id: n + 1 },
        gc: GuardC { id: n + 2 },
    }
def make_cycle :: unit -> NodeA = \() -> EndA
def main :: unit -> i32 = \() ->
    let _c = make_cycle ()
    let w1 = WrapOne { tag: 1, payload: make_bundle 1 }
    let w2 = WrapTwo { tag: 2, payload: make_bundle 3 }
    let w3 = WrapThree { left: make_bundle 5, right: make_bundle 7 }
    (touch_wrappers w1 w2 w3 - 18) as i32
"#;
        let count_user_drop_defs = |ir: &str| {
            ir.lines()
                .filter(|line| {
                    line.starts_with("define ")
                        && line.contains("@tz.fn.Main.$instance.")
                        && line.contains(".drop(")
                })
                .count()
        };
        let seq_cyclic_ir = run_with_threads(&[("Main.tz", cyclic)], 1, false).unwrap();
        assert_eq!(
            count_user_drop_defs(&seq_cyclic_ir),
            4,
            "LeafGuard + GuardA + GuardB + GuardC destructors must all be specialized:\n{seq_cyclic_ir}"
        );
        for threads in [2, 3, 8] {
            let par_cyclic_ir = run_with_threads(&[("Main.tz", cyclic)], threads, false).unwrap();
            assert_eq!(
                par_cyclic_ir, seq_cyclic_ir,
                "cyclic Drop IR diverged at {threads} threads"
            );
        }
    }

    #[test]
    fn shared_wrappers_reuse_cached_drop_arc_without_duplicating_entries() {
        use super::specializer::{DropCache, resolve_cached_drop_node};
        use std::sync::Arc;

        let source = r#"record GuardA { id: i64 }
instance Drop<GuardA> { fn drop _g = () }
record GuardB { id: i64 }
instance Drop<GuardB> { fn drop _g = () }
record GuardC { id: i64 }
instance Drop<GuardC> { fn drop _g = () }
record GuardD { id: i64 }
instance Drop<GuardD> { fn drop _g = () }

record PlainPayload { x: i64, y: i64 }
record SharedBundle { ga: GuardA, gb: GuardB, gc: GuardC, plain: PlainPayload }
record OtherBundle { gd: GuardD }
record WrapOne { tag: i64, bundle: SharedBundle }
record WrapTwo { tag: i64, bundle: SharedBundle }
record WrapThree { left: SharedBundle, right: SharedBundle }
record DualWrap { first: SharedBundle, second: OtherBundle }

def main :: unit -> i32 = \() -> 0
"#;
        let module = crate::analyze_modules(&[("Main", source)]).unwrap();
        let record_ty = |short_name: &str| -> super::Type {
            let suffix = format!(".{short_name}");
            let id = module
                .records
                .iter()
                .position(|rec| rec.name == short_name || rec.name.ends_with(&suffix))
                .unwrap_or_else(|| panic!("missing record {short_name}"));
            super::Type::Record(id, Box::new([]))
        };
        let types = super::TypeContext {
            records: &module.records,
            unions: &module.unions,
        };
        let cache: DropCache = std::sync::RwLock::new(std::collections::BTreeMap::new());

        // Query WrapOne first when the cache is completely empty, then subsequent wrappers.
        let wrap1_node = resolve_cached_drop_node(&record_ty("WrapOne"), &types, &cache)
            .expect("WrapOne reaches GuardA/B/C");
        let wrap2_node = resolve_cached_drop_node(&record_ty("WrapTwo"), &types, &cache)
            .expect("WrapTwo reaches GuardA/B/C");
        let wrap3_node = resolve_cached_drop_node(&record_ty("WrapThree"), &types, &cache)
            .expect("WrapThree reaches GuardA/B/C");
        let bundle_node = resolve_cached_drop_node(&record_ty("SharedBundle"), &types, &cache)
            .expect("SharedBundle reaches GuardA/B/C");
        assert!(
            resolve_cached_drop_node(&record_ty("PlainPayload"), &types, &cache).is_none(),
            "PlainPayload has no Drop components and must cache None"
        );
        assert!(
            Arc::ptr_eq(&wrap1_node, &bundle_node),
            "WrapOne must reuse SharedBundle's Arc<DropNode>"
        );
        assert!(
            Arc::ptr_eq(&wrap2_node, &bundle_node),
            "WrapTwo must reuse SharedBundle's Arc<DropNode>"
        );
        assert!(
            Arc::ptr_eq(&wrap3_node, &bundle_node),
            "WrapThree with duplicate SharedBundle fields must reuse SharedBundle's Arc<DropNode>"
        );
        assert!(bundle_node.own.is_empty());
        assert_eq!(bundle_node.children.len(), 3);

        let dual_node = resolve_cached_drop_node(&record_ty("DualWrap"), &types, &cache)
            .expect("DualWrap reaches SharedBundle and OtherBundle");
        assert!(dual_node.own.is_empty());
        assert_eq!(dual_node.children.len(), 2);
        assert!(
            dual_node
                .children
                .iter()
                .any(|child| Arc::ptr_eq(child, &bundle_node)),
            "DualWrap must reference SharedBundle's existing Arc<DropNode> without copying Types"
        );
    }
}
