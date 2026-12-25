use tsuzuri::check::{CheckedModule, Type};
use tsuzuri::syntax::{SourceKind, Visibility};
use tsuzuri::{analyze, formatter, llvm, parser};

fn accepted(source: &str) -> CheckedModule {
    analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"))
}

fn rejected(source: &str, text: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, "E1029", "{source}\n{error:?}");
    assert!(error.message.contains(text), "{source}\n{error:?}");
}

fn ir(source: &str) -> String {
    let module = accepted(source);
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    ir
}

#[test]
fn parses_pure_def_as_a_modifier_and_keeps_pure_as_an_identifier() {
    let program = parser::parse(
        "pure def a :: i64 -> i64 = \\x -> x\n\
         export pure def b :: i64 -> i64 = \\x -> x\n\
         private pure def c :: i64 -> i64 = \\x -> x\n\
         pure def rec even :: i64 -> bool = \\n -> n == 0 || odd (n - 1)\n\
         and odd :: i64 -> bool = \\n -> n != 0 && even (n - 1)\n\
         def pure :: i64 -> i64 = \\pure -> pure + 1\n",
    )
    .unwrap();
    assert!(program.functions[..5].iter().all(|function| function.pure));
    assert!(program.functions[1].exported);
    assert_eq!(program.functions[2].visibility, Visibility::Private);
    assert!(!program.functions[5].pure);
    accepted(
        "record P { pure: i64 }\ndef pure :: i64 -> i64 = \\pure -> { let p = P { pure: pure }; p.pure }\n",
    );
}

#[test]
fn unused_generic_templates_validate_explicit_pure_callback_bodies() {
    for prefix in ["pure def", "def"] {
        rejected(
            &format!(
                "{prefix} unused :: own 'a -> pure (i64 -> i64) = \\_ -> {{ \\n -> {{ Debug.print (ref n); n }} }}\n"
            ),
            "debug",
        );
        rejected(
            &format!(
                "def effectful :: i64 -> i64 = \\n -> {{ Debug.print (ref n); n }}\n\
                 {prefix} unused :: own 'a -> pure (i64 -> i64) = \\_ -> effectful\n"
            ),
            "debug",
        );
        rejected(
            &format!(
                "def effectful :: own 'T -> i64 = \\_ -> {{ let n = 1; Debug.print (ref n); n }}\n\
                 {prefix} unused :: own 'a -> pure (i64 -> i64) = \\_ -> effectful\n"
            ),
            "debug",
        );
        rejected(
            &format!("{prefix} unused :: own 'a -> pure (ref i64 -> unit) = \\_ -> Debug.print\n"),
            "debug",
        );
        rejected(
            &format!(
                "{prefix} unused :: own 'a -> pure (i64 -> pure (i64 -> i64)) = \\_ -> {{ \\x -> {{ \\n -> {{ Debug.print (ref n); n + x }} }} }}\n"
            ),
            "debug",
        );
        accepted(&format!(
            "{prefix} unused :: own 'a -> pure (i64 -> i64) = \\_ -> {{ \\n -> n + 1 }}\n"
        ));
        accepted(&format!(
            "{prefix} unused :: own 'a -> (i64 -> i64) = \\_ -> {{ \\n -> {{ Debug.print (ref n); n }} }}\n"
        ));
    }
    accepted(
        "def factory :: own 'a -> pure (i64 -> i64) = \\_ -> { let n = 1; Debug.print (ref n); \\x -> x + 1 }\n",
    );
}

#[test]
fn unused_generic_pure_callbacks_validate_closed_captures() {
    rejected(
        "def unused :: own 'a -> pure (i64 -> i64) = \\_ -> { let callback = \\n -> { Debug.print (ref n); n }; \\n -> callback n }\n",
        "debug",
    );
    accepted(
        "def unused :: own 'a -> pure (i64 -> i64) = \\_ -> { let callback = \\n -> n + 1; \\n -> callback n }\n",
    );
    let recursive = "def unused :: own 'a -> pure (i64 -> i64) = \\_ -> { let rec callback: pure (i64 -> i64) = \\n -> if n == 0 then 0 else callback (n - 1); callback }\n";
    accepted(recursive);
    let captured_recursive = "def unused :: own 'a -> pure (i64 -> i64) = \\_ -> { let rec callback = \\n -> if n == 0 then 0 else callback (n - 1); \\n -> callback n }\n";
    accepted(captured_recursive);
    let mutual = "def unused :: own 'a -> pure (i64 -> bool) = \\_ -> { let rec even = \\n -> if n == 0 then true else odd (n - 1); and odd = \\n -> if n == 0 then false else even (n - 1); \\n -> even n }\n";
    accepted(mutual);
    rejected(
        &mutual.replace("then false", "then { Debug.print (ref n); false }"),
        "debug",
    );
    rejected(
        "def unused :: own 'a -> (i64 -> i64) -> pure (i64 -> i64) = \\_ callback -> { \\n -> callback n }\n",
        "cannot be proven pure",
    );
    rejected(
        &captured_recursive.replace("then 0", "then { Debug.print (ref n); 0 }"),
        "debug",
    );
    rejected(
        &recursive.replace("then 0", "then { Debug.print (ref n); 0 }"),
        "debug",
    );
    rejected(
        "def rec factory :: own 'a -> pure (i64 -> i64) = \\_ -> { let n = 1; Debug.print (ref n); \\value -> factory value value }\n",
        "debug",
    );
}

#[test]
fn rejects_misplaced_pure() {
    for source in [
        "pure fn f x = x",
        "pure export def f :: i64 -> i64 = \\x -> x",
        "const pure def f :: i64 -> i64 = \\x -> x",
        "pure const def f :: i64 -> i64 = \\x -> x",
    ] {
        assert_eq!(parser::parse(source).unwrap_err().code, "E0002", "{source}");
    }
}

#[test]
fn pure_function_values_keep_effects_and_call_stage_boundaries() {
    accepted(
        "pure def apply :: pure (i64 -> i64) -> i64 -> i64 = \\f value -> f value\n\
         pure def increment :: i64 -> i64 = \\value -> value + 1\n\
         def ordinary :: i64 -> i64 = \\value -> value + 2\n\
         export def answer :: i64 = apply increment 20 + apply ordinary 19 + apply (\\value -> value + 3) 18\n",
    );
    accepted(
        "pure def plus :: i64 -> i64 -> i64 = \\left right -> left + right\n\
         pure def apply :: pure (i64 -> i64) -> i64 -> i64 = \\callback value -> callback value\n\
         export def answer :: i64 = { let increment = plus 1; apply increment 41 }\n",
    );
    rejected(
        "pure def apply :: pure (i64 -> i64) -> i64 -> i64 = \\f value -> f value\n\
         def bad :: i64 = apply (\\value -> { Debug.print (ref value); value }) 1\n",
        "debug output",
    );
    rejected(
        "pure def apply :: pure (i64 -> i64) -> i64 -> i64 = \\f value -> f value\n\
         def bad :: (i64 -> i64) -> i64 = \\f -> apply f 1\n",
        "unknown ordinary callback",
    );
    accepted(
        "pure def apply :: pure (i64 -> i64) -> i64 -> i64 = \\f value -> f value\n\
         def weaken :: ref (i64 -> i64) -> i64 = \\f -> (*f) 20\n\
         pure def increment :: i64 -> i64 = \\value -> value + 1\n\
         export def answer :: i64 = { let f = increment; weaken (ref f) }\n",
    );
    assert!(
        analyze(
            "type F = i64 -> i64\n\
         def factory :: unit -> F = \\() -> \\value -> { Debug.print (ref value); value }\n\
         pure def apply :: pure (unit -> i64 -> i64) -> i64 = \\f -> f () 1\n\
         def bad :: i64 = apply factory\n",
        )
        .is_err()
    );
    accepted(
        "type F = i64 -> i64\n\
         pure def factory :: unit -> F = \\() -> \\value -> { Debug.print (ref value); value }\n",
    );
    rejected(
        "type F = i64 -> i64\n\
         pure def factory :: unit -> F = \\() -> \\value -> { Debug.print (ref value); value }\n\
         pure def bad :: unit -> i64 = \\() -> factory () 1\n",
        "pure",
    );
    rejected(
        "type F = i64 -> i64\n\
         def invoke :: ref (unit -> i64 -> i64) -> i64 = \\f -> (*f) () 1\n\
         pure def bad :: pure (unit -> F) -> i64 = \\factory -> invoke factory\n",
        "pure",
    );
    rejected(
        "type F = i64 -> i64\n\
         pure def invoke :: pure (unit -> F) -> i64 = \\f -> f () 1\n",
        "pure",
    );
    rejected(
        "type F = i64 -> i64\n\
         pure def factory :: unit -> F = \\() -> \\value -> { Debug.print (ref value); value }\n\
         def invoke :: (unit -> i64 -> i64) -> i64 = \\f -> f () 1\n\
         pure def bad :: unit -> i64 = \\() -> invoke factory\n",
        "pure",
    );
}

#[test]
fn weakening_a_pure_factory_keeps_the_closure_representation() {
    let emitted = ir("type F = i64 -> i64\n\
         pure def factory :: i64 -> F = \\offset -> { \\value -> offset + value }\n\
         def invoke :: own (i64 -> i64 -> i64) -> i64 -> i64 = \\f value -> f value (value + 1)\n\
         def borrowed :: ref (i64 -> i64 -> i64) -> i64 -> i64 = \\f value -> (*f) value (value + 1)\n\
         export def answer :: i64 = invoke factory 20 + borrowed factory 20\n");
    assert!(!emitted.contains("call void @tsuzuri_soft_cast"));
}

#[test]
fn class_and_instance_purity_are_contracts_even_when_unused() {
    accepted(
        "record R { value: i64 }\n\
         class Measure<'a> { pure def size :: 'a -> i64 }\n\
         instance Measure<R> { fn size item = item.value }\n\
         pure def answer :: R -> i64 = \\item -> Measure.size item\n",
    );
    rejected(
        "record R { value: i64 }\n\
         class Measure<'a> { pure def size :: 'a -> i64 }\n\
         instance Measure<R> { fn size item = { Debug.print (ref item.value); item.value } }\n",
        "debug output",
    );
    accepted(
        "record R { value: i64 }\n\
         instance Add<R> { pure fn add left right = R { value: left.value + right.value } }\n\
         pure def answer :: i64 = ((R { value: 20 }) + (R { value: 22 })).value\n",
    );
    rejected(
        "record R { value: i64 }\n\
         instance Add<R> { pure fn add left right = { Debug.print (ref left.value); deref left } }\n",
        "debug output",
    );
}

#[test]
fn declared_pure_stages_include_lambdas_returned_by_prefix_implementations() {
    rejected(
        "pure def f :: i64 -> i64 -> i64 = \\x -> { \\y -> { Debug.print (ref y); x + y } }",
        "declared call stage",
    );
    rejected(
        "pure def f :: i64 -> i64 -> i64 = \\x -> { let offset = x + 1; \\y -> offset + y }",
        "declared call stage",
    );
    for implementation in [
        "instance Combine<i64> { fn combine left = { \\right -> { Debug.print (ref right); right } } }",
        "",
    ] {
        let default = if implementation.is_empty() {
            "fn combine left = { \\right -> { Debug.print (ref right); right } }"
        } else {
            ""
        };
        rejected(
            &format!(
                "class Combine<'a> {{ pure def combine :: own 'a -> i64 -> i64 {default} }}\n{implementation}"
            ),
            "declared call stage",
        );
    }
    for declaration in [
        "def f :: i64 -> i64 -> i64",
        "pure def f :: i64 -> pure (i64 -> i64)",
    ] {
        let module = accepted(&format!(
            "{declaration} = \\x -> {{ let offset = x + 1; \\y -> offset + y }}\n\
             export def answer :: i64 = f 20 21"
        ));
        assert_eq!(module.functions[0].signature.parameters.len(), 1);
        llvm::emit(&module, llvm::Entry::Library).unwrap();
    }
    accepted("pure def f :: i64 -> i64 -> i64 = \\x -> \\y -> x + y");
}

#[test]
fn pure_class_factory_implementations_keep_unbraced_returned_lambdas() {
    for source in [
        "class Factory<'a> { pure def make :: own 'a -> (i64 -> i64) }\n\
         instance Factory<i64> { fn make offset = \\value -> offset + value }\n\
         export def answer :: i64 = Factory.make 20i64 22",
        "class Factory<'a> { pure def make :: own 'a -> (i64 -> i64)\n\
         fn make offset = \\value -> { Debug.print (ref value); value } }\n\
         instance Factory<i64> {}\n\
         export def answer :: i64 = Factory.make 20i64 42",
    ] {
        let module = accepted(source);
        llvm::emit(&module, llvm::Entry::Library).unwrap();
        let formatted = formatter::format_source("Main.tz", source, SourceKind::Code)
            .unwrap()
            .formatted;
        accepted(&formatted);
        assert_eq!(
            formatter::ast_fingerprint(parser::parse(source).unwrap()),
            formatter::ast_fingerprint(parser::parse(&formatted).unwrap())
        );
    }
}

#[test]
fn pure_class_factories_prove_construction_not_returned_callback_execution() {
    let source = "class Factory<'a> { pure def make :: own 'a -> (i64 -> i64) }\n\
         instance Factory<i64> { fn make offset = { \\value -> { Debug.print (ref value); offset + value } } }\n\
         pure def factory :: i64 -> (i64 -> i64) = \\offset -> { Factory.make offset }\n";
    accepted(source);
    rejected(
        &format!(
            "{source}pure def bad :: i64 -> i64 = \\offset -> {{ let callback = Factory.make offset; callback 1 }}\n"
        ),
        "cannot be proven pure",
    );
}

#[test]
fn borrowed_drop_data_is_readable_without_claiming_its_destructor_is_pure() {
    accepted(
        "record Ticket { id: i64 }\n\
         instance Drop<Ticket> { fn drop value = Debug.print (ref value.id) }\n\
         pure def read :: Ticket -> i64 = \\ticket -> ticket.id\n\
         pure def count :: [Ticket] -> i64 = \\tickets -> tickets.length\n",
    );
    rejected(
        "record Ticket { id: i64 }\n\
         instance Drop<Ticket> { fn drop value = Debug.print (ref value.id) }\n\
         pure def bad :: unit -> i64 = \\() -> (Ticket { id: 1 }).id\n",
        "user Drop",
    );
}

#[test]
fn io_construction_is_deferred_but_execution_and_eager_captures_are_not() {
    accepted(
        "pure def action :: unit -> IO<unit> = \\() -> IO.puts \"deferred\"\n\
         pure def read :: unit -> IO<Maybe<string>> = \\() -> IO.gets ()\n\
         pure def composed :: unit -> IO<unit> = \\() -> IO.map (\\value -> { Debug.print (ref value); () }) (IO.pure 1)\n",
    );
    rejected(
        "pure def bad :: unit -> IO<unit> = \\() -> { Debug.print (ref 1); IO.pure () }\n",
        "debug output",
    );
    assert!(analyze(
        "pure def bad :: unit -> unit = \\() -> { let action = IO.puts \"not deferred\"; do! action; () }\n",
    ).is_err());
    rejected(
        "pure def bad :: unit -> i64 = \\() -> { let callback = \\n -> { Debug.print (ref n); n }; let action = IO.map callback (IO.pure 1); callback 2 }\n",
        "debug output",
    );
}

#[test]
fn cpu_specialized_pure_functions_keep_the_effect_contract() {
    accepted("@cpu [\"avx2\"] pure def increment :: i64 -> i64 = \\value -> value + 1\n");
    rejected(
        "@cpu [\"avx2\"] pure def bad :: i64 -> i64 = \\value -> { Debug.print (ref value); value }\n",
        "debug output",
    );
}

#[test]
fn formats_pure_and_own_and_round_trips_documentation() {
    let source = "/// length\npure def f::own string->i64=\\s->s.length\n";
    let formatted = formatter::format_source("Main.tz", source, SourceKind::Code)
        .unwrap()
        .formatted;
    assert!(formatted.contains("pure def f :: own string -> i64"));
    assert_eq!(
        formatted,
        formatter::format_source("Main.tz", &formatted, SourceKind::Code)
            .unwrap()
            .formatted
    );
    assert_eq!(
        formatter::ast_fingerprint(parser::parse(source).unwrap()),
        formatter::ast_fingerprint(parser::parse(&formatted).unwrap())
    );
}

#[test]
fn pure_class_contracts_survive_formatting_documentation_and_semantic_indexing() {
    let source = "class Factory<'a>{\n/// Construct.\npure def make::'a->(i64->i64)\n}\n";
    let formatted = formatter::format_source("Classes.tt", source, SourceKind::TypeClass)
        .unwrap()
        .formatted;
    assert!(formatted.contains("pure def make :: 'a -> (i64 -> i64)"));
    let program = parser::parse(source).unwrap();
    assert_eq!(
        formatter::ast_fingerprint(parser::parse(source).unwrap()),
        formatter::ast_fingerprint(parser::parse(&formatted).unwrap())
    );
    let rendered = tsuzuri::docgen::render_module("Classes", &program);
    assert_eq!(
        rendered
            .matches("pure def make :: 'a -> (i64 -> i64)")
            .count(),
        2,
        "{rendered}"
    );
    let (_, index) = tsuzuri::analyze_modules_with_semantics(&[("Classes.tt", source)]).unwrap();
    assert!(index.definitions.iter().any(|definition| {
        definition.name == "make" && definition.detail.starts_with("pure def ")
    }));
}

#[test]
fn pure_def_parameters_are_shared_references_but_scalars_remain_values() {
    let module = accepted(
        "record Point { x: i64, y: i64 }\n\
         record Named { text: string }\n\
         pure def text :: string -> i64 = \\s -> s.length\n\
         pure def array :: [i64] -> i64 = \\xs -> xs.length\n\
         pure def maybe :: Maybe<[i64]> -> i64 = \\x -> 0\n\
         pure def named :: Named -> i64 = \\x -> x.text.length\n\
         pure def point :: Point -> i64 = \\x -> x.x\n\
         pure def scalar :: i64 -> f64 -> bool -> unit -> i64 = \\n f b () -> n\n\
         pure def explicit :: ref string -> i64 = \\s -> s.length\n",
    );
    for name in ["text", "array", "maybe", "named", "explicit"] {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .unwrap();
        assert!(
            matches!(function.signature.parameters[0], Type::Reference(_, false)),
            "{name}"
        );
    }
    for name in ["point", "scalar"] {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .unwrap();
        assert!(
            function
                .signature
                .parameters
                .iter()
                .all(|ty| !matches!(ty, Type::Reference(..)))
        );
    }
}

#[test]
fn pure_def_own_parameters_are_values_and_require_plain_data() {
    accepted(
        "record Point { x: i64 }\n\
         pure def f :: own string -> own [string] -> own Vec<i64> -> own Maybe<[i64]> -> own Point -> i64 = \\s a v m p -> s.length + a.length + p.x\n",
    );
    for (ty, declaration, text) in [
        ("ref string", "", "a reference"),
        ("Rc<string>", "", "an 'Rc' or 'Arc'"),
        ("Arc<string>", "", "an 'Rc' or 'Arc'"),
        ("Maybe<Rc<string>>", "", "an 'Rc' or 'Arc'"),
        (
            "Box",
            "record Box { item: Rc<string> }\n",
            "an 'Rc' or 'Arc'",
        ),
        (
            "Ticket",
            "record Ticket { id: i64 }\ninstance Drop<Ticket> { fn drop value = () }\n",
            "a value with a user Drop",
        ),
        (
            "Counter",
            "record Counter {r} { value: ref mut {r} i64 }\n",
            "a reference",
        ),
        (
            "View",
            "record View {r} { value: ref {r} string }\n",
            "a reference",
        ),
    ] {
        rejected(
            &format!("{declaration}pure def f :: own {ty} -> i64 = \\x -> 0\n"),
            text,
        );
    }
    accepted("pure def f :: ref Rc<string> -> i64 = \\x -> 0\n");
    let module = accepted(
        "pure def f :: own string -> own [i64] -> string -> i64 = \\s xs text -> s.length + xs.length + text.length\n",
    );
    let function = module
        .functions
        .iter()
        .find(|function| function.name == "f")
        .unwrap();
    assert!(matches!(function.signature.parameters[0], Type::String));
    assert!(matches!(function.signature.parameters[1], Type::Array(_)));
    assert!(matches!(
        function.signature.parameters[2],
        Type::Reference(..)
    ));
}

#[test]
fn shared_views_freeze_nested_exclusive_references_without_hiding_callable_inputs() {
    let declaration = "record Counter {r} { value: ref mut {r} i64, step: i64 }\n";
    for parameter in ["Counter", "ref Counter"] {
        accepted(&format!(
            "{declaration}pure def read :: {parameter} -> i64 = \\counter -> deref counter.value + counter.step\n"
        ));
        let error = analyze(&format!(
            "{declaration}pure def write :: {parameter} -> i64 = \\counter -> {{ deref counter.value = 2; counter.step }}\n"
        ))
        .unwrap_err();
        assert_eq!(error.code, "E1014", "{error:?}");
    }
    accepted(&format!(
        "{declaration}pure def apply :: pure (ref Counter -> i64) -> ref Counter -> i64 = \\f counter -> f counter\n"
    ));
    rejected(
        "record Hidden {r} { value: ref mut {r} i64, callback: i64 -> i64 }\n\
         pure def read :: ref Hidden -> i64 = \\hidden -> 0\n",
        "holds a function",
    );
}

#[test]
fn qualified_pure_functions_weaken_through_the_common_expression_conversion() {
    let module = tsuzuri::analyze_modules(&[
        (
            "Helpers.tz",
            "pure def add :: i64 -> i64 -> i64 = \\a b -> a + b\n\
             pure def factory :: i64 -> (i64 -> i64) = \\a -> { \\b -> a + b }\n",
        ),
        (
            "Main.tz",
            "def f :: i64 -> i64 = \\x -> {\n\
             let add: i64 -> i64 -> i64 = Helpers.add;\n\
             let factory: i64 -> i64 -> i64 = Helpers.factory;\n\
             add x 1 + factory x 2 }\n",
        ),
    ])
    .unwrap();
    assert!(llvm::emit(&module, llvm::Entry::Library).is_ok());
}

#[test]
fn explicit_standard_library_pure_contracts_are_checked_without_narrowing_callbacks() {
    let module = accepted(
        "pure def sample :: own char -> own i64u -> i32u = \\character seed -> {\n\
         let digit = Char.is_digit character;\n\
         let lower = Char.is_lower character;\n\
         let upper = Char.is_upper character;\n\
         let alphabetic = Char.is_alpha character;\n\
         let lowered = Char.lower character;\n\
         let raised = Char.upper character;\n\
         let wide = Random.pcg_next_u64 (Random.pcg seed 54i64u);\n\
         match Random.pcg_next_u32 (Random.pcg seed 54i64u) with | (word, _) -> word\n}\n",
    );
    for (name, functions) in [
        (
            "Char",
            &[
                "is_digit", "is_lower", "is_upper", "is_alpha", "lower", "upper",
            ][..],
        ),
        (
            "Random",
            &["advance", "pcg", "pcg_next_u32", "pcg_next_u64"][..],
        ),
    ] {
        for function in functions {
            assert!(
                module.functions.iter().any(|item| {
                    item.module == name && item.name == *function && item.origin.pure
                }),
                "{name}.{function}"
            );
        }
    }
    let random = parser::parse(include_str!("../std/Random.tz")).unwrap();
    for name in ["bytes", "next_u64", "gather"] {
        assert!(
            !random
                .functions
                .iter()
                .find(|function| function.name.text == name)
                .unwrap()
                .pure
        );
    }
    accepted(
        "def external :: [i64] = Array.map (\\value -> { Debug.print (ref value); value }) [1, 2]\n",
    );
}

#[test]
fn generic_pure_specializations_preserve_contracts_and_plain_data_obligations() {
    let module = accepted(
        "pure def length :: ['a] -> i64 = \\xs -> xs.length\n\
         pure def identity :: own 'a -> 'a = \\value -> value\n\
         pure def plus :: Add<'a> => own 'a -> own 'a -> 'a = \\left right -> left + right\n\
         export def answer :: i64 = length [\"a\", \"bc\"] + (identity \"hello\").length + plus 20 15\n",
    );
    assert!(module.functions.iter().any(|function| {
        function.origin.pure
            && function.name.starts_with("identity.$mono.")
            && function.signature.parameters == [Type::String]
    }));
    rejected(
        "pure def inspect :: own 'a -> i64 = \\value -> 0\n\
         def bad :: unit -> i64 = \\() -> inspect (Rc.new 1)\n",
        "plain data",
    );
    rejected(
        "pure def unused :: 'a -> i64 = \\value -> { let n = 1; Debug.print (ref n); n }\n",
        "debug output",
    );
    rejected(
        "record R { value: i64 }\n\
         instance Add<R> { fn add left right = { Debug.print (ref left.value); deref left } }\n\
         pure def plus :: Add<'a> => own 'a -> own 'a -> 'a = \\left right -> left + right\n\
         def bad :: unit -> R = \\() -> plus (R { value: 1 }) (R { value: 2 })\n",
        "debug output",
    );
}

#[test]
fn pure_def_own_keeps_existing_ownership_rules() {
    let error = analyze(
        "pure def eat :: own string -> i64 = \\s -> s.length\n\
         def bad :: unit -> i64 = \\() -> { let s = \"x\"; eat s + s.length }\n",
    )
    .unwrap_err();
    assert_eq!(error.code, "E1012");
    accepted(
        "pure def bump :: own [i64] -> [i64] = \\xs -> Array.update_at 0 99 xs\n\
         export def run :: i64 = { let xs = [1, 2]; let ys = bump xs; xs[0] * 100 + ys[0] }\n",
    );
}

#[test]
fn inferred_pure_reads_have_ownership_guidance_but_explicit_refs_do_not() {
    for source in [
        "pure def f :: string -> string = \\text -> text\n",
        "record Named { text: string }\npure def f :: Named -> string = \\named -> named.text\n",
    ] {
        let error = analyze(source).unwrap_err();
        assert!(
            error.message.contains("read-only by default (pure def)"),
            "{error:?}"
        );
        assert!(error.message.contains("write 'own "));
        let explicit = source
            .replace(":: string", ":: ref string")
            .replace(":: Named", ":: ref Named");
        assert!(
            !analyze(&explicit)
                .unwrap_err()
                .message
                .contains("read-only by default")
        );
    }
}

#[test]
fn pure_def_signature_rules_are_enforced_even_when_unused() {
    for (source, text) in [
        ("pure def f :: (i64 -> i64) -> i64 = \\f -> 0", "function"),
        (
            "record Callback { f: i64 -> i64 }\npure def f :: Callback -> i64 = \\x -> 0",
            "function",
        ),
        (
            "pure def f :: ref mut i64 -> i64 = \\x -> deref x",
            "only shared",
        ),
        ("pure def f :: i64 -> i64 = \\mut x -> x", "mut"),
        ("pure def f :: own i64 -> i64 = \\mut x -> x", "mut"),
    ] {
        rejected(source, text);
    }
}

#[test]
fn pure_def_ir_matches_the_explicit_ref_version_without_new_attributes() {
    let source = "pure def f :: string -> [i64] -> i64 = \\s xs -> s.length + Array.sum xs\n\
                  export def run :: i64 -> i64 = \\n -> f (String.repeat n \"x\") [1, 2, 3]\n";
    let pure = ir(source);
    let normal = ir(&source.replace(
        "pure def f :: string -> [i64]",
        "def f :: ref string -> ref [i64]",
    ));
    assert_eq!(pure, normal);
    assert_eq!(
        ir("pure def f :: own string -> i64 = \\s -> s.length\nexport def run :: i64 = f \"x\"\n"),
        ir("def f :: string -> i64 = \\s -> s.length\nexport def run :: i64 = f \"x\"\n")
    );
}

#[test]
fn rejects_external_io_debug_extern_and_shared_state() {
    for (body, text) in [
        ("do! IO.puts \"hi\"\nn", "outside world"),
        ("Debug.print (ref n)\nn", "debug output"),
        ("host_tick n", "extern function"),
        (
            "let a = Atomic.create 0\nAtomic.store (ref a) n\nAtomic.load (ref a)",
            "shared mutable state",
        ),
        (
            "let r = Rc.new \"abc\"\n(Rc.get (ref r)).length + n",
            "shared mutable state",
        ),
    ] {
        let body = body
            .lines()
            .map(|line| format!("    {line}\n"))
            .collect::<String>();
        rejected(
            &format!(
                "extern def host_tick :: i64 -> i64\npure def f :: i64 -> i64 = \\n ->\n{body}"
            ),
            text,
        );
    }
}

#[test]
fn permits_closed_deferred_bodies_and_parallelism_but_checks_every_callback() {
    accepted(
        "pure def parallel :: [i64] -> [i64] = \\xs -> Parallel.map (\\x -> x + 1) xs\n\
         pure def run :: i64 -> i64 = \\n -> { let t = Owned.function (\\() -> n + 1); Owned.call (ref t) () }\n",
    );
    for source in [
        "pure def f :: i64 -> i64 = \\n -> { let t = Owned.function (\\() -> { Debug.print (ref n); n }); Owned.call (ref t) () }",
        "pure def f :: [i64] -> [i64] = \\xs -> Parallel.map (\\x -> { Debug.print (ref x); x }) xs",
    ] {
        rejected(source, "debug output");
    }
}

#[test]
fn rejects_user_drop_even_inside_owned_aggregates() {
    let prefix = "record Ticket { id: i64 }\ninstance Drop<Ticket> { fn drop value = do! IO.puts \"drop\" }\n";
    for body in [
        "let t = Ticket { id: n }\nt.id",
        "let xs = [Ticket { id: n }]\nxs.length",
        "let m: Maybe<Ticket> = Maybe.Some (Ticket { id: n })\nn",
    ] {
        let body = body
            .lines()
            .map(|line| format!("    {line}\n"))
            .collect::<String>();
        rejected(
            &format!("{prefix}pure def f :: i64 -> i64 = \\n ->\n{body}"),
            "user Drop",
        );
    }
}

#[test]
fn follows_indirect_callbacks_recursive_cycles_and_unused_pure_roots() {
    for source in [
        "def effect :: i64 -> i64 = \\n -> { Debug.print (ref n); n }\npure def f :: [i64] -> [i64] = \\xs -> Array.map effect xs",
        "def effect :: i64 -> i64 = \\n -> { Debug.print (ref n); n }\npure def f :: i64 -> i64 = \\n -> { let g = effect; g n }",
        "def rec a :: i64 -> i64 = \\n -> if n == 0 then b n else a (n - 1)\nand b :: i64 -> i64 = \\n -> { Debug.print (ref n); a n }\npure def f :: i64 -> i64 = \\n -> a n",
        "pure def f :: i64 -> i64 = \\n -> { let g = \\x -> { Debug.print (ref x); x }; g n }",
    ] {
        rejected(source, "debug output");
    }
    accepted(
        "pure def rec a :: i64 -> bool = \\n -> n == 0 || b (n - 1)\nand b :: i64 -> bool = \\n -> n != 0 && a (n - 1)\n",
    );
}

#[test]
fn permits_local_mutation_allocation_std_closures_and_seeded_randomness() {
    accepted(
        "record Point { x: i64, y: i64 } deriving (Eq, Ord)\n\
         pure def sort :: [Point] -> i64 = \\xs -> (Array.sort xs).length\n\
         pure def squares :: i64 -> [i64] = \\n -> Array.init n (\\i -> i * i)\n\
         pure def local :: [i64] -> i64 = \\xs -> { let mut ys = Array.copy xs; ys = Array.update_at 0 9 ys; ys[0] }\n\
         pure def random :: i64 -> i64 = \\seed -> { let generator = Random.pcg (seed as i64u) 54i64u; match Random.pcg_next_u32 generator with | (value, _) -> value as i64 }\n",
    );
}

#[test]
fn pure_calls_with_traps_are_not_discarded_and_results_are_not_shared() {
    let source = "pure def f :: [i64] -> i64 -> i64 = \\xs i -> xs[i]\n\
                  export def run :: i64 -> i64 = \\i -> { let unused = f [1, 2] i; 0 }\n";
    let normal = source.replace("pure def f :: [i64]", "def f :: ref [i64]");
    assert_eq!(ir(source), ir(&normal));
    assert!(ir(source).contains("@llvm.trap"), "bounds trap must remain");
    let source = "pure def f :: i64 -> [i64] = \\n -> Array.init n (\\i -> i)\n\
                  export def run :: i64 -> i64 = \\n -> { let xs = f n; let ys = f n; let zs = Array.update_at 0 99 xs; ys[0] + zs[0] }\n";
    assert_eq!(ir(source), ir(&source.replace("pure def", "def")));
}

#[test]
fn pure_defs_reach_no_effectful_runtime_symbol() {
    use std::collections::{BTreeMap, BTreeSet};
    let module = tsuzuri::analyze_modules(&[
        (
            "Classes",
            include_str!("fixtures/pure_functions/Classes.tt"),
        ),
        ("Main", include_str!("fixtures/pure_functions/Main.tz")),
        (
            "Members",
            include_str!("fixtures/pure_functions/Members.tz"),
        ),
    ])
    .unwrap();
    for wasm in [false, true] {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        let functions = ir
            .split("\n\n")
            .filter(|block| block.starts_with("define "))
            .map(|block| {
                let name = block
                    .lines()
                    .next()
                    .unwrap()
                    .split('@')
                    .nth(1)
                    .unwrap()
                    .split('(')
                    .next()
                    .unwrap();
                (name, block)
            })
            .collect::<BTreeMap<_, _>>();
        let mut pending = module
            .functions
            .iter()
            .filter(|function| function.origin.pure)
            .map(|function| format!("tz.fn.{}", function.qualified_name()))
            .collect::<Vec<_>>();
        let mut visited = BTreeSet::new();
        while let Some(name) = pending.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            let body = functions
                .get(name.as_str())
                .unwrap_or_else(|| panic!("missing {name}"));
            for forbidden in [
                "@tsuzuri_io_",
                "@tsuzuri_os_",
                "@tsuzuri_net_",
                "@tsuzuri_host_",
                "@tsuzuri_debug_",
                "@tsuzuri_bench_",
                "@tsuzuri_gpu_",
                "@tz.gpu",
                "@tz.mutex",
                "@tz.debug",
                "@tz.tzroutine",
                "atomicrmw",
                "cmpxchg",
                "fence ",
            ] {
                assert!(
                    !body.contains(forbidden),
                    "{name} reaches {forbidden}\n{body}"
                );
            }
            pending.extend(body.split('@').skip(1).filter_map(|reference| {
                let name = reference
                    .chars()
                    .take_while(|character| {
                        character.is_ascii_alphanumeric() || ".$_".contains(*character)
                    })
                    .collect::<String>();
                name.starts_with("tz.fn.").then_some(name)
            }));
        }
    }
}

#[test]
fn allocation_counters_are_debug_effects_without_changing_print_diagnostics() {
    rejected(
        "pure def snapshot :: unit -> i64 = \\() -> (Alloc.snapshot ()).allocs\n",
        "reads allocation counters",
    );
    rejected(
        "pure def print :: i64 -> unit = \\value -> Debug.print (ref value)\n",
        "prints debug output",
    );
    let error = analyze("Alloc.__counter 0").unwrap_err();
    assert!(
        error
            .message
            .contains("private to the standard Alloc module")
    );
}

#[test]
fn pipe_and_comprehension_enforce_purity_without_rejecting_valid_pipelines() {
    let header = r#"def impure_fn :: i64 -> i64
fn impure_fn x = { Debug.print $"IMPURE({x})"; x + 1 }

def note :: i64 -> i64
fn note x = { Debug.print $"NOTE({x})"; x }

def apply :: (i64 -> i64) -> i64
fn apply f = f 1

record FnBox { f: i64 -> i64 }

class Act<'a> {
    def act :: 'a -> i64
}
instance Act<i64> {
    fn act x = note x
}
"#;
    for (body, needle) in [
        (
            "pure def bypass_pipe_fn :: i64 -> i64 = \\x -> x |> impure_fn\n",
            "debug",
        ),
        (
            "pure def bypass_pipe_lam :: i64 -> i64 = \\x -> x |> (\\y -> impure_fn y)\n",
            "debug",
        ),
        (
            "pure def bypass_pipe_box :: i64 -> i64 = \\x -> { let box = FnBox { f: impure_fn }; x |> box.f }\n",
            "cannot be proven pure",
        ),
        (
            "pure def bypass_new_array :: i64 -> [i64] = \\n -> new [i64](n, \\i -> impure_fn i)\n",
            "debug",
        ),
        (
            "pure def bypass_new_list :: i64 -> [|i64|] = \\n -> new [|i64|](n, impure_fn)\n",
            "debug",
        ),
        (
            "pure def bypass_pure_val :: unit -> pure (i64 -> i64) = \\_ -> \\x -> x |> impure_fn\n",
            "debug",
        ),
        (
            "pure def bypass_pure_parallel :: ref [i64] -> [i64] = \\xs -> Parallel.map (\\x -> x |> impure_fn) xs\n",
            "debug",
        ),
        (
            "pure def bypass_pipe_builtin :: unit -> unit = \\() -> \"text\" |> Debug.print\n",
            "debug",
        ),
        (
            "pure def bypass_optional_pipe :: Maybe<i64> -> Maybe<i64> = \\m -> m |?> note\n",
            "debug",
        ),
        (
            "pure def bypass_pipe_method :: i64 -> i64 = \\n -> n |> Act.act\n",
            "debug",
        ),
        (
            "pure def bypass_pipe_higher_order :: unit -> i64 = \\() -> note |> apply\n",
            "debug",
        ),
    ] {
        rejected(&format!("{header}{body}"), needle);
    }

    // Deferred IO construction over pipe stays accepted.
    accepted(
        "pure def build_io :: unit -> IO<unit> = \\() -> IO.pure 1 |> IO.map (\\value -> { Debug.print (ref value); () })\n",
    );

    // Valid pure pipelines and comprehensions stay accepted and produce expected values.
    let valid_pipelines = r#"def square :: i64 -> i64 = \x -> x * x
def half :: i64 -> i64 = \x -> x / 2
def scale :: i64 -> i64 -> i64 = \k x -> k * x

pure def partial :: i64 -> i64 = \n -> n |> scale 2
pure def mapped :: ref [i64] -> [i64] = \xs -> xs |> Array.map square
pure def composed :: i64 -> i64 = \n -> n |> (square >> half)
pure def filled :: i64 -> [i64] = \n -> new [i64] (n, scale 2)
pure def filled_list :: i64 -> [|i64|] = \n -> new [|i64|] (n, square)
pure def chosen :: i64 -> i64 = \n -> n |> (match n with | 0 -> square | _ -> half)

def main :: unit -> i32 = \() ->
    let xs = [|1, 2, 3|] |> List.to_array
    do! IO.puts $"{partial 5} {mapped (ref xs)} {composed 6} {filled 3} {chosen 9}"
    0
"#;
    accepted(valid_pipelines);

    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch")
        .join(format!("ga64-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(&main_tz, valid_pipelines).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["run", "--no-cache", "-O0"])
        .arg(&main_tz)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "10 [1, 4, 9] 18 [0, 2, 4] 4"
    );

    // Record field callable is rejected unless typed `pure (i64 -> i64)` with a `pure def`.
    rejected(
        "record Ops { run: i64 -> i64 }\ndef square :: i64 -> i64 = \\x -> x * x\npure def field :: i64 -> i64 = \\n -> { let ops = Ops { run: square }; n |> ops.run }\n",
        "cannot be proven pure",
    );
    accepted(
        "record Ops { run: pure (i64 -> i64) }\npure def square :: i64 -> i64 = \\x -> x * x\npure def field :: i64 -> i64 = \\n -> { let ops = Ops { run: square }; n |> ops.run }\n",
    );
}

#[test]
fn interpolation_and_structural_operations_check_element_instances() {
    let ticket_header = r#"def take :: ref Atomic<i64> -> i64 = \counter -> Atomic.fetch_add counter 1i64
record Ticket {r} { counter: ref {r} Atomic<i64> }
instance Display<Ticket> {
    fn display ticket = str (take ticket.counter)
}
instance Hash<Ticket> {
    fn hash ticket = Hash.hash (ref (take ticket.counter))
}
"#;
    rejected(
        &format!(
            "{ticket_header}pure def text :: ref Ticket -> string = \\ticket -> $\"{{ticket}}\"\n"
        ),
        "uses shared mutable state ('Atomic.fetch_add') (through",
    );
    rejected(
        &format!(
            "{ticket_header}pure def digest :: ref (Ticket * i64) -> i64u = \\pair -> Hash.hash pair\n"
        ),
        "uses shared mutable state ('Atomic.fetch_add') (through",
    );

    let probe_header = r#"def bump :: i64 -> i64 = \n ->
    let c = Atomic.create n
    Atomic.fetch_add (ref c) 1i64

record Probe { id: i64 }
instance Eq<Probe> {
    fn eq a b = bump a.id == b.id
    fn ne a b = bump a.id != b.id
}
instance Ord<Probe> {
    fn lt a b = bump a.id < b.id
    fn le a b = bump a.id <= b.id
    fn gt a b = bump a.id > b.id
    fn ge a b = bump a.id >= b.id
}
instance Hash<Probe> {
    fn hash a = Hash.hash (ref (bump a.id))
}
instance Display<Probe> {
    fn display a = str (bump a.id)
}
instance Format<Probe> {
    fn format a _spec = str (bump a.id)
}
record Wrap { items: [Probe], pair: (Probe * i64) } deriving (Eq, Hash, Display)
class ShowIt<'a> {
    pure def show_it :: ref 'a -> string
}
"#;
    for (snippet, needle) in [
        (
            "pure def f :: ref Probe -> string = \\x -> $\"{x}\"\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref Probe -> utf8string = \\x -> u8$\"{x}\"\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref Probe -> string = \\x -> $\"{x:>5}\"\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref (Probe * i64) -> string = \\x -> $\"{x}\"\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [Probe] -> string = \\x -> $\"{x}\"\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [|Probe|] -> string = \\x -> $\"{x}\"\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref Maybe<Probe> -> string = \\x -> $\"{x}\"\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref (Probe | i64) -> string = \\x -> $\"{x}\"\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref (Probe * i64) -> ref (Probe * i64) -> bool = \\a b -> a == b\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref (Probe * i64) -> ref (Probe * i64) -> bool = \\a b -> a != b\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref (Probe * i64) -> ref (Probe * i64) -> bool = \\a b -> a < b\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref (Probe * i64) -> ref (Probe * i64) -> bool = \\a b -> a >= b\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [Probe] -> ref [Probe] -> bool = \\a b -> Eq.eq a b\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [|Probe|] -> ref [|Probe|] -> bool = \\a b -> a == b\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [(Probe * i64)] -> ref [(Probe * i64)] -> bool = \\a b -> a < b\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref (Probe * i64) -> i64u = \\x -> Hash.hash x\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [Probe] -> i64u = \\x -> Hash.hash x\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [|Probe|] -> i64u = \\x -> Hash.hash x\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref (Probe * i64) -> string = \\x -> Display.display x\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [Probe] -> string = \\x -> Display.display x\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [|Probe|] -> string = \\x -> Display.display x\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref Wrap -> ref Wrap -> bool = \\a b -> a == b\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref Wrap -> string = \\x -> Display.display x\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref Wrap -> i64u = \\x -> Hash.hash x\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [Probe] -> ref [Probe] -> bool = \\a b -> Array.equal a b\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref (Probe * i64) -> ref [(Probe * i64)] -> bool = \\k xs -> Array.containsr k xs\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [(Probe * i64)] -> [(Probe * i64)] = \\xs -> Array.sort (deref xs)\n",
            "Atomic.create",
        ),
        (
            "pure def f :: own (Probe * i64) -> own Map<(Probe * i64), i64> -> Map<(Probe * i64), i64> = \\k m -> Map.insert k 1 m\n",
            "Atomic.create",
        ),
        (
            "pure def f :: own (Probe * i64) -> own HashMap<(Probe * i64), i64> -> HashMap<(Probe * i64), i64> = \\k m -> HashMap.insert k 1 m\n",
            "Atomic.create",
        ),
        (
            "pure def show :: Display<'a> => ref 'a -> string = \\x -> $\"{x}\"\npure def f :: ref Probe -> string = \\x -> show x\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref Probe -> string = \\x -> { let g = \\y -> $\"{y}\"; g x }\n",
            "Atomic.create",
        ),
        (
            "def make :: unit -> pure (ref Probe -> string) = \\() -> \\x -> $\"{x}\"\n",
            "Atomic.create",
        ),
        (
            "instance ShowIt<Probe> { fn show_it x = $\"{x}\" }\n",
            "Atomic.create",
        ),
        (
            "pure def f :: ref [Probe] -> [string] = \\xs -> Parallel.map_ref (\\x -> $\"{deref x}\") xs\n",
            "Atomic.create",
        ),
    ] {
        rejected(&format!("{probe_header}{snippet}"), needle);
    }

    // Pure instances and built-in types remain accepted.
    accepted(
        r#"record PureProbe { id: i64 }
instance Eq<PureProbe> {
    fn eq a b = a.id == b.id
    fn ne a b = a.id != b.id
}
instance Ord<PureProbe> {
    fn lt a b = a.id < b.id
    fn le a b = a.id <= b.id
    fn gt a b = a.id > b.id
    fn ge a b = a.id >= b.id
}
instance Hash<PureProbe> { fn hash a = Hash.hash (ref a.id) }
instance Display<PureProbe> { fn display a = str a.id }
instance Format<PureProbe> { fn format a _spec = str a.id }
record PureWrap { items: [PureProbe], pair: (PureProbe * i64) } deriving (Eq, Hash, Display)
pure def show_all :: ref PureProbe -> ref PureWrap -> ref [(PureProbe * i64)] -> string = \p w xs ->
    let v = deref p
    let _u8 = u8$"{v}"
    let _ = $"{v}" + $"{v:>5}" + $"{(v, 1)}" + $"{[v]}" + $"{[|v|]}" + $"{Maybe.Some v}"
    let ok: Result<i64, string> = Result.Ok 1i64
    let au: (i64 | string) = 1i64
    let _ = (v, 1) == (v, 2) && (v, 1) < (v, 2) && [v] == [v] && [|v|] == [|v|] && w == w
    let _ = Hash.hash (ref (v, 1)) + Hash.hash (ref [v]) + Hash.hash (ref [|v|]) + Hash.hash w
    let _ = Display.display (ref (v, 1)) + Display.display (ref [v]) + Display.display (ref [|v|]) + Display.display w
    let _ = Array.equal xs xs
    let big = BigInt.of_i64 3
    let dec: d128 = 4.0d128
    $"{(1i64, 2.5, "s", u8"u", big, dec, [1i64], Maybe.Some 1i64, ok, au)} {(1i64 == 2i64)} {(1i64 < 2i64)} {Hash.hash (ref (1i64, "s"))}"
pure def build_io :: unit -> IO<unit> = \() -> IO.map (\value -> { Debug.print (ref value); () }) (IO.pure 1)
pure def build_io_bound :: unit -> IO<unit> = \() ->
    let mapper = IO.map (\value -> { Debug.print (ref value); () })
    IO.pure 1 |> mapper
def square :: i64 -> i64 = \x -> x * x
pure def repeated_alias_arms :: i64 -> i64 = \n ->
    let f = square
    n |> (match n with | 0 -> f | _ -> f)
"#,
    );
}
