use tsuzuri::diagnostic::Diagnostic;
use tsuzuri::syntax::Visibility;
use tsuzuri::{analyze_modules, llvm};

const SECRET: &str = "private record Token { value: i64 }

private def hidden :: i64 -> i64
fn hidden x = x + 1

private def token :: i64 -> Token
fn token value = Token { value: value }

private def (|Even|_|) :: i64 -> bool
fn (|Even|_|) n = n % 2 == 0

private def unwrap :: Token -> i64
fn unwrap token = match token with | Token { value = v } -> v

def reveal :: i64 -> i64
fn reveal x = match unwrap (token (hidden x)) with | Even -> 42 | _ -> 0
";

fn accepts(sources: &[(&str, &str)]) -> tsuzuri::check::CheckedModule {
    analyze_modules(sources)
        .unwrap_or_else(|error| panic!("{sources:?}\n{}: {}", error.code, error.message))
}

fn rejects(sources: &[(&str, &str)], code: &str) -> Diagnostic {
    let error = analyze_modules(sources).expect_err("source should be rejected");
    assert_eq!(error.code, code, "{sources:?}\n{}", error.message);
    error
}

fn span_of(source: &str, text: &str) -> (usize, usize) {
    let start = source
        .find(text)
        .unwrap_or_else(|| panic!("missing {text}"));
    (start, start + text.len())
}

fn assert_span(error: &Diagnostic, source: &str, text: &str, index: usize) {
    assert_eq!((error.span.start, error.span.end), span_of(source, text));
    assert_eq!(error.span.source, Some(index), "{}", error.message);
}

#[test]
fn private_declarations_are_usable_inside_their_module() {
    let module = accepts(&[
        ("Secret", SECRET),
        ("Main", "fn answer() -> i64 { Secret.reveal 40 }\nanswer()"),
    ]);
    let visibility = |name: &str| {
        module
            .functions
            .iter()
            .find(|function| function.module == "Secret" && function.name == name)
            .unwrap()
            .visibility
    };
    assert_eq!(visibility("hidden"), Visibility::Private);
    assert_eq!(visibility("token"), Visibility::Private);
    assert_eq!(visibility("reveal"), Visibility::Public);
    let record = module
        .records
        .iter()
        .find(|record| record.name == "Secret.Token")
        .unwrap();
    assert_eq!(record.visibility, Visibility::Private);
    let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
    assert!(ir.contains("@tz.fn.Secret.hidden"));
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Console).unwrap());
}

#[test]
fn let_implementations_and_recursive_groups_inherit_def_visibility() {
    let module = accepts(&[(
        "Main",
        "private def add :: i64 -> i64 -> i64
         let add = x -> y -> x + y
         def rec even :: i64 -> bool
         private def and odd :: i64 -> bool
         fn rec even n = if n == 0 then true else odd (n - 1)
         and odd n = if n == 0 then false else even (n - 1)
         def answer :: i64
         fn answer = if even 10 then add 40 2 else 0",
    )]);
    for (name, visibility) in [
        ("add", Visibility::Private),
        ("even", Visibility::Public),
        ("odd", Visibility::Private),
        ("answer", Visibility::Public),
    ] {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .unwrap();
        assert_eq!(function.visibility, visibility, "{name}");
    }
}

#[test]
fn exports_only_public_abi_even_when_they_use_private_helpers() {
    let module = accepts(&[(
        "Main",
        "private record Pair { left: i64, right: i64 }
         private def helper :: i64 -> i64
         fn helper x = { let pair = Pair { left: x, right: 2 }; pair.left + pair.right }
         export def api :: i64
         fn api = helper 40",
    )]);
    let header = llvm::header(&module);
    assert!(header.contains("tz_api"));
    assert!(!header.contains("helper"));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert!(ir.contains("define i64 @tz_api"));
    assert!(!ir.contains("@tz_helper"));
    assert!(ir.contains("@tz.fn.Main.helper"));
}

#[test]
fn builder_helpers_may_be_private_but_operations_may_not() {
    let helper = "private def wrap :: 'a -> 'a
fn wrap value = value

def Return :: 'a -> 'a
fn Return value = wrap value
";
    accepts(&[("Wrapped.tc", helper), ("Main", "Wrapped { return 42 }")]);
    let error = rejects(
        &[("Wrapped.tc", helper), ("Main", "Wrapped.wrap 42")],
        "E1022",
    );
    assert_span(&error, "Wrapped.wrap 42", "wrap", 1);
    let private_bind = "private def Bind :: 'a -> ('a -> 'b) -> 'b
fn Bind value next = next value

def Return :: 'a -> 'a
fn Return value = value
";
    let error = rejects(
        &[
            ("Wrapped.tc", private_bind),
            ("Main", "Wrapped { return 1 }"),
        ],
        "E1022",
    );
    assert!(
        error
            .message
            .contains("builder operation 'Bind' cannot be private")
    );
    let start = private_bind.find("Bind value").unwrap();
    assert_eq!(
        (error.span.start, error.span.end),
        (start, start + "Bind".len())
    );
}

#[test]
fn private_is_a_keyword_and_only_precedes_def_or_record() {
    rejects(&[("Main", "let private = 1\nprivate")], "E0002");
    rejects(&[("private", "fn value() -> i64 { 1 }")], "E1011");
    for (name, source) in [
        ("Main", "private fn f() -> i64 { 1 }"),
        ("Main", "def f :: i64\nprivate fn f = 1"),
        ("Main", "def f :: i64 -> i64\nprivate let f = x -> x"),
        ("Main", "private 42"),
        (
            "Classes.tt",
            "private class Show<'a> { def show :: 'a -> i64 }",
        ),
        (
            "Main",
            "record T { x: i64 }\nprivate instance Add<T> { fn add a b = a }",
        ),
    ] {
        let error = rejects(&[(name, source)], "E1022");
        assert_span(&error, source, "private", 0);
    }
    for (source, text) in [
        ("private export def f :: i64\nfn f = 1", "private export"),
        ("export private def f :: i64\nfn f = 1", "export private"),
    ] {
        let error = rejects(&[("Main", source)], "E1022");
        assert!(error.message.contains("'private export' is not allowed"));
        assert_span(&error, source, text, 0);
    }
}

#[test]
fn rejects_private_names_from_other_modules() {
    for (main, name) in [
        ("fn answer() -> i64 { Secret.hidden 1 }", "hidden"),
        (
            "fn answer() -> i64 { let f = Secret.hidden; f 1 }",
            "hidden",
        ),
        (
            "fn answer() -> i64 { let token = Secret.Token { value: 1 }; token.value }",
            "Secret.Token",
        ),
        (
            "fn answer() -> i64 { let token: Secret.Token = Secret.reveal 1; 0 }",
            "Secret.Token",
        ),
        (
            "def f :: [Secret.Token] -> i64\nfn f tokens = tokens.length",
            "Secret.Token",
        ),
        ("fn f(token: Token) -> i64 { 0 }", "Token"),
        (
            "fn f(n: i64) -> i64 { match n with | Secret.Even -> 1 | _ -> 0 }",
            "Secret.Even",
        ),
        (
            "fn f(n: i64) -> i64 { match n with | Secret.Token { value = v } -> v }",
            "Secret.Token",
        ),
    ] {
        let error = rejects(&[("Secret", SECRET), ("Main", main)], "E1022");
        assert!(
            error
                .message
                .contains("only visible inside module 'Secret'"),
            "{}",
            error.message
        );
        assert_span(&error, main, name, 1);
    }
}

#[test]
fn local_values_still_shadow_modules_with_private_functions() {
    accepts(&[
        ("Secret", "private def value :: i64\nfn value = 1"),
        (
            "Main",
            "record Box { value: i64 }
             fn answer() -> i64 { let Secret = Box { value: 42 }; Secret.value }",
        ),
    ]);
}

#[test]
fn rejects_private_types_leaking_from_public_declarations() {
    for (source, owner, text) in [
        (
            "private record Token { value: i64 }\ndef make :: Token\nfn make = Token { value: 1 }",
            "public function 'Secret.make'",
            "Token\nfn",
        ),
        (
            "private record Token { value: i64 }\ndef count :: [Token] -> i64\nfn count tokens = tokens.length",
            "public function 'Secret.count'",
            "Token]",
        ),
        (
            "private record Token { value: i64 }\nrecord Box { token: Token }",
            "public record 'Secret.Box'",
            "Token }",
        ),
        (
            "private record Token { value: i64 }\ndef (|Valid|_|) :: Token -> bool\nfn (|Valid|_|) token = token.value > 0",
            "public function 'Secret.(|Valid|_|)'",
            "Token ->",
        ),
    ] {
        let error = rejects(&[("Secret", source)], "E1022");
        assert!(
            error
                .message
                .contains("private type 'Secret.Token' leaks from")
        );
        assert!(error.message.contains(owner), "{}", error.message);
        let start = source.find(text).unwrap();
        assert_eq!(
            (error.span.start, error.span.end),
            (start, start + "Token".len())
        );
    }
    accepts(&[(
        "Secret",
        "private record Token { value: i64 }
         private record Box { token: Token }
         private def make :: Token
         fn make = Token { value: 1 }
         instance Add<Token> { fn add left right = Token { value: left.value + right.value } }",
    )]);
}

#[test]
fn private_records_do_not_make_unqualified_names_ambiguous() {
    let module = accepts(&[
        ("Left", "private record Value { x: i64 }"),
        ("Right", "record Value { x: i64 }"),
        ("Main", "fn f(value: Value) -> i64 { value.x }"),
    ]);
    let function = module
        .functions
        .iter()
        .find(|function| function.name == "f")
        .unwrap();
    let tsuzuri::check::Type::Record(id, _) = function.signature.parameters[0] else {
        panic!("expected a record parameter")
    };
    assert_eq!(module.records[id].name, "Right.Value");
    let error = rejects(
        &[
            ("Left", "record Value { x: i64 }"),
            ("Right", "record Value { x: i64 }"),
            ("Hidden", "private record Value { x: i64 }"),
            ("Main", "fn f(value: Value) -> i64 { value.x }"),
        ],
        "E1004",
    );
    assert!(error.message.contains("Left.Value or Right.Value"));
    assert!(!error.message.contains("Hidden.Value"));
}

#[test]
fn orphan_rule_is_program_wide() {
    accepts(&[
        ("Types", "record Money { cents: i64 }"),
        (
            "Ops",
            "instance Add<Types.Money> {\n\
                 fn add a b = Types.Money { cents: a.cents + b.cents }\n\
             }",
        ),
        (
            "Main",
            "let x = Types.Money { cents: 10 }\n\
             let y = Types.Money { cents: 32 }\n\
             (x + y).cents",
        ),
    ]);
}

#[test]
fn gd83_dotted_type_lookup_does_not_reach_nested_module_declarations() {
    let private_vault = "private record Secret { code: i64 }\n";
    let public_vault = "record Secret { code: i64 }\n";
    let shop_expr =
        "def forge :: i64 -> i64 = \\n ->\n    let s = Vault.Secret { code: n }\n    s.code * 2\n";
    let main = "Shop.forge 21\n";

    // Repro 1: Shop.tz cannot reach Shop/Vault.tz's private Secret via `Vault.Secret`.
    let err = rejects(
        &[
            ("Shop/Vault.tz", private_vault),
            ("Shop.tz", shop_expr),
            ("Main.tz", main),
        ],
        "E1004",
    );
    assert_span(&err, shop_expr, "Vault.Secret", 1);

    // V1: Same via explicit `namespace Shop` in root Vault.tz (no subdirectory).
    let v1_vault = "namespace Shop\nprivate record Secret { code: i64 }\n";
    let err = rejects(
        &[
            ("Vault.tz", v1_vault),
            ("Shop.tz", shop_expr),
            ("Main.tz", main),
        ],
        "E1004",
    );
    assert_span(&err, shop_expr, "Vault.Secret", 1);

    // V2: Nested requester Shop/Vault.tz cannot reach Shop/Vault/Core.tz via `Core.Secret`.
    let v2_caller =
        "def forge :: i64 -> i64 = \\n ->\n    let s = Core.Secret { code: n }\n    s.code\n";
    let err = rejects(
        &[
            ("Shop/Vault/Core.tz", private_vault),
            ("Shop/Vault.tz", v2_caller),
            ("Main.tz", "Shop::Vault.forge 1\n"),
        ],
        "E1004",
    );
    assert_span(&err, v2_caller, "Core.Secret", 1);

    // V3: Main.tz cannot reach Main/Vault.tz via `Vault.Secret`.
    let v3_main = "let s = Vault.Secret { code: 1 }\ns.code\n";
    let err = rejects(
        &[("Main/Vault.tz", private_vault), ("Main.tz", v3_main)],
        "E1004",
    );
    assert_span(&err, v3_main, "Vault.Secret", 1);

    // V4: With `using Shop`, `Vault.Secret` resolves through canonical+visibility and reports E1022.
    let v4_shop = format!("using Shop\n\n{shop_expr}");
    let err = rejects(
        &[
            ("Shop/Vault.tz", private_vault),
            ("Shop.tz", &v4_shop),
            ("Main.tz", main),
        ],
        "E1022",
    );
    assert!(
        err.message.contains(
            "private type 'Shop::Vault.Secret' is only visible inside module 'Shop::Vault'"
        ),
        "{}",
        err.message
    );
    assert_span(&err, &v4_shop, "Vault.Secret", 1);

    // V5: Even public `Secret` in Shop/Vault.tz is not reachable as bare `Vault.Secret` from Shop.tz.
    let err = rejects(
        &[
            ("Shop/Vault.tz", public_vault),
            ("Shop.tz", shop_expr),
            ("Main.tz", main),
        ],
        "E1004",
    );
    assert_span(&err, shop_expr, "Vault.Secret", 1);

    // V6: Type annotations, record patterns, and private def parameter types also reject `Vault.Secret`.
    for v6_shop in [
        "def f :: Vault.Secret -> i64 = \\s -> 0\n",
        "private def f :: Vault.Secret -> i64 = \\s -> 0\n",
        "def f :: i64 -> i64 = \\n ->\n    let s: Vault.Secret = n\n    0\n",
        "def f :: i64 -> i64 = \\n ->\n    match n with\n    | Vault.Secret { code = c } -> c\n",
    ] {
        let err = rejects(
            &[
                ("Shop/Vault.tz", private_vault),
                ("Shop.tz", v6_shop),
                ("Main.tz", "0\n"),
            ],
            "E1004",
        );
        assert!(err.message.contains("Vault.Secret"), "{}", err.message);
    }

    // V7: Private type alias and private extern type in private def parameter types reject `Vault.*`.
    for (vault, shop) in [
        (
            "private type Pair = i64 * i64\n",
            "private def f :: Vault.Pair -> i64 = \\_ -> 0\n",
        ),
        (
            "private extern type Handle\n",
            "private def f :: ref Vault.Handle -> i64 = \\_ -> 0\n",
        ),
    ] {
        rejects(
            &[
                ("Shop/Vault.tz", vault),
                ("Shop.tz", shop),
                ("Main.tz", "0\n"),
            ],
            "E1004",
        );
    }
}
