//! D-43: `@alias name` in a `.tc` builder file names the builder in `name { ... }`.

use tsuzuri::diagnostic::Diagnostic;
use tsuzuri::{analyze_modules, analyze_modules_with_semantics, llvm};

/// A builder that passes values through, declaring `header` before its operations.
fn builder(header: &str) -> String {
    format!(
        "{header}\n\ndef Return :: 'a -> 'a\nfn Return value = value\n\ndef ReturnFrom :: 'a -> 'a\nfn ReturnFrom value = value\n\ndef Bind :: 'a -> ('a -> 'b) -> 'b\nfn Bind value next = next value\n\ndef Zero :: unit\nfn Zero = ()\n"
    )
}

fn ir(sources: &[(&str, &str)]) -> String {
    let module = analyze_modules(sources)
        .unwrap_or_else(|error| panic!("{sources:?}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    ir
}

fn rejected(sources: &[(&str, &str)], code: &str) -> Diagnostic {
    let error = analyze_modules(sources).expect_err(&format!("{sources:?}"));
    assert_eq!(error.code, code, "{sources:?}\n{}", error.message);
    error
}

#[test]
fn a_user_builder_declares_aliases() {
    let identity = builder("@alias identity\n@alias same");
    let program = |name: &str| {
        format!("export def one :: i64 -> i64\nfn one n = {name} {{ let! a = n; return a + 1 }}")
    };
    let canonical = ir(&[
        ("Main.tz", &program("Identity")),
        ("Identity.tc", &identity),
    ]);
    for alias in ["identity", "same"] {
        assert_eq!(
            ir(&[("Main.tz", &program(alias)), ("Identity.tc", &identity)]),
            canonical,
            "{alias}"
        );
    }
    // The empty body, `Zero` of the builder.
    ir(&[
        (
            "Main.tz",
            "export def nothing :: i64 -> i64\nfn nothing n =\n    let _unit = identity {}\n    n",
        ),
        ("Identity.tc", &identity),
    ]);
}

#[test]
fn aliases_follow_the_namespaces_that_their_builders_are_in_sight_in() {
    let parser = builder("namespace Acme::Tools\n\n@alias parse");
    let other = builder("namespace Acme::Other\n\n@alias parse");
    let main = |header: &str| {
        format!("{header}export def one :: i64 -> i64\nfn one n = parse {{ return n }}")
    };
    // Out of sight without `using`: only the builder's own name reaches it.
    let error = rejected(&[("Main.tz", &main("")), ("Parser.tc", &parser)], "E1018");
    assert_eq!(
        error.message,
        "unknown computation builder 'parse'; declare '@alias parse' in the .tc file of its builder, or write the builder's name"
    );
    ir(&[
        (
            "Main.tz",
            "export def one :: i64 -> i64\nfn one n = Acme::Tools::Parser { return n }",
        ),
        ("Parser.tc", &parser),
    ]);
    ir(&[
        ("Main.tz", &main("using Acme::Tools\n\n")),
        ("Parser.tc", &parser),
    ]);
    // Inside its namespace, with no `using`.
    ir(&[
        (
            "Tools.tz",
            "namespace Acme::Tools\n\nexport def one :: i64 -> i64\nfn one n = parse { return n }",
        ),
        ("Parser.tc", &parser),
    ]);
    // Two builders in sight with one alias: neither wins, and a builder's name chooses.
    let both = main("using Acme::Tools\nusing Acme::Other\n\n");
    let error = rejected(
        &[
            ("Main.tz", &both),
            ("Parser.tc", &parser),
            ("Other.tc", &other),
        ],
        "E1004",
    );
    assert!(
        error
            .message
            .starts_with("builder alias 'parse' is ambiguous: the builders '")
            && error.message.contains("'Acme::Tools::Parser'")
            && error.message.contains("'Acme::Other::Other'")
            && error.message.ends_with(
                "declare it; write the name of the builder you mean, or rename an alias"
            ),
        "{}",
        error.message
    );
    ir(&[
        (
            "Main.tz",
            "using Acme::Tools\nusing Acme::Other\n\nexport def one :: i64 -> i64\nfn one n = Acme::Other::Other { return n }",
        ),
        ("Parser.tc", &parser),
        ("Other.tc", &other),
    ]);
    // Builders of one namespace that share an alias cannot both be chosen by it.
    let twin = builder("@alias identity");
    let identity = builder("@alias identity");
    rejected(
        &[
            (
                "Main.tz",
                "export def one :: i64 -> i64\nfn one n = identity { return n }",
            ),
            ("Identity.tc", &identity),
            ("Twin.tc", &twin),
        ],
        "E1004",
    );
}

/// TZ13 removed std's `Async` and its alias `async`: a user builder may take the alias, and a user builder `Async.tc` the
/// name.
#[test]
fn a_user_builder_may_be_called_async() {
    let mine = builder("@alias async");
    let program =
        |name: &str| format!("export def one :: i64 -> i64\nfn one n = {name} {{ return n + 1 }}");
    assert_eq!(
        ir(&[("Main.tz", &program("async")), ("Mine.tc", &mine)]),
        ir(&[("Main.tz", &program("Mine")), ("Mine.tc", &mine)])
    );
    let named = ir(&[("Main.tz", &program("Async")), ("Async.tc", &builder(""))]);
    assert!(
        named.contains("define internal fastcc noundef i64 @tz.fn.Async.Return"),
        "{named}"
    );
}

/// TZ12 removed `task { }`: `task` is an ordinary word, so a user builder may take it as its alias.
#[test]
fn a_user_builder_may_be_called_task() {
    let mine = builder("@alias task");
    let program =
        |name: &str| format!("export def one :: i64 -> i64\nfn one n = {name} {{ return n + 1 }}");
    assert_eq!(
        ir(&[("Main.tz", &program("task")), ("Mine.tc", &mine)]),
        ir(&[("Main.tz", &program("Mine")), ("Mine.tc", &mine)])
    );
}

#[test]
fn malformed_alias_declarations_are_rejected() {
    for (header, message) in [
        (
            "@alias Upper",
            "a builder alias starts with a lowercase letter, as in '@alias query'; 'Upper' would collide with module and type names",
        ),
        (
            "@alias _private",
            "a builder alias starts with a lowercase letter, as in '@alias query'",
        ),
        (
            "@alias match",
            "'@alias' takes a builder alias such as 'query': an identifier that is not a reserved word",
        ),
        (
            "@alias 5",
            "'@alias' takes a builder alias such as 'query': an identifier that is not a reserved word",
        ),
        (
            "@alias try",
            "'try' is a contextual keyword and cannot be a builder alias",
        ),
        (
            "@alias",
            "write the alias name on the same line as '@alias', as in '@alias query'",
        ),
        (
            "@alias\nmine",
            "write the alias name on the same line as '@alias', as in '@alias query'",
        ),
        (
            "@alias mine extra",
            "expected a line break after the builder alias",
        ),
        (
            "@alias mine\n@alias mine",
            "builder alias 'mine' is declared twice in this file",
        ),
        (
            "/// A doc comment\n@alias mine",
            "doc comments attach to API declarations such as 'def', not to a builder alias",
        ),
    ] {
        let source = builder(header);
        let error = rejected(&[("Main.tz", "0"), ("Mine.tc", &source)], "E0002");
        assert_eq!(error.message, message, "{header}");
    }
    // Only a builder file names a builder.
    let error = rejected(
        &[("Main.tz", "@alias mine\n\ndef one :: i64\nfn one = 1")],
        "E1018",
    );
    assert_eq!(
        error.message,
        "'@alias mine' names a computation builder, so it belongs in a .tc file; move it to the builder's .tc file or remove it"
    );
}

#[test]
fn an_unknown_lowercase_builder_points_to_aliases() {
    let error = rejected(
        &[(
            "Main.tz",
            "export def one :: i64 -> i64\nfn one n = nosuch { return n }",
        )],
        "E1018",
    );
    assert_eq!(
        error.message,
        "unknown computation builder 'nosuch'; declare '@alias nosuch' in the .tc file of its builder, or write the builder's name"
    );
    // A capitalized unknown builder keeps its message.
    let error = rejected(
        &[(
            "Main.tz",
            "export def one :: i64 -> i64\nfn one n = Nosuch { return n }",
        )],
        "E1018",
    );
    assert_eq!(
        error.message,
        "unknown computation builder 'Nosuch'; define its operations in Nosuch.tc"
    );
}

#[test]
fn an_empty_lowercase_block_is_an_alias_unless_a_record_has_the_name() {
    let program = |declarations: &str| {
        format!(
            "{declarations}export def one :: i64 -> i64\nfn one n =\n    let _empty = widget {{}}\n    n"
        )
    };
    // No alias and no record: the same guidance as for a block with statements.
    let error = rejected(&[("Main.tz", &program(""))], "E1018");
    assert_eq!(
        error.message,
        "unknown computation builder 'widget'; declare '@alias widget' in the .tc file of its builder, or write the builder's name"
    );
    // A lowercase record keeps its empty literal.
    ir(&[("Main.tz", &program("record widget {}\n\n"))]);
    // An alias takes `widget {}` over the empty record, as `Name.tc` does over `record Name {}`.
    let widget = builder("@alias widget");
    let both = ir(&[
        ("Main.tz", &program("record widget {}\n\n")),
        ("Widget.tc", &widget),
    ]);
    assert!(
        both.contains("call fastcc i8 @tz.fn.Widget.Zero()"),
        "{both}"
    );
}

#[test]
fn builders_of_one_name_in_two_namespaces_are_told_apart_by_their_aliases() {
    let alias = builder("@alias parse");
    let plain = builder("");
    let main =
        "using Left\nusing Right\n\nexport def one :: i64 -> i64\nfn one n = parse { return n }";
    // Both declare it: the alias is ambiguous, not unknown, though `Parser` itself is too.
    let error = rejected(
        &[
            ("Main.tz", main),
            ("Left/Parser.tc", &alias),
            ("Right/Parser.tc", &alias),
        ],
        "E1004",
    );
    assert!(
        error
            .message
            .starts_with("builder alias 'parse' is ambiguous: the builders '")
            && error.message.contains("'Left::Parser'")
            && error.message.contains("'Right::Parser'"),
        "{}",
        error.message
    );
    // The namespace chooses between them.
    let qualified = |namespace: &str| {
        format!(
            "using Left\nusing Right\n\nexport def one :: i64 -> i64\nfn one n = {namespace}::Parser {{ return n }}"
        )
    };
    ir(&[
        ("Main.tz", &qualified("Left")),
        ("Left/Parser.tc", &alias),
        ("Right/Parser.tc", &alias),
    ]);
    // Only one of them declares it: the alias names that builder.
    assert_eq!(
        ir(&[
            ("Main.tz", main),
            ("Left/Parser.tc", &alias),
            ("Right/Parser.tc", &plain)
        ]),
        ir(&[
            ("Main.tz", &qualified("Left")),
            ("Left/Parser.tc", &alias),
            ("Right/Parser.tc", &plain)
        ])
    );
}

#[test]
fn an_analysis_with_every_std_module_resolves_aliases_to_the_user_builder() {
    // `analyze_modules_with_semantics` loads every std module, opt-in ones included, as the public
    // `Project::load_with_overlays` does (the language server loads only the named ones since PB08 O6); no std
    // builder declares an alias since TZ13, so an alias is the user's builder, whichever modules sit beside it.
    let mine = builder("@alias mine");
    let (module, _index) = analyze_modules_with_semantics(&[
        (
            "Main.tz",
            "export def one :: i64 -> i64\nfn one n = mine { let! a = n; return a + 1 }",
        ),
        ("Mine.tc", &mine),
    ])
    .unwrap_or_else(|error| panic!("{error:?}"));
    llvm::emit(&module, llvm::Entry::Library).unwrap();
}

#[test]
fn an_alias_does_not_name_a_module() {
    // `mine.Return` would be a module path; the alias is only a builder name.
    let mine = builder("@alias mine");
    let error = analyze_modules(&[
        (
            "Main.tz",
            "export def one :: i64 -> i64\nfn one n = mine.Return (Mine { return n })",
        ),
        ("Mine.tc", &mine),
    ])
    .expect_err("an alias is not a module");
    assert_eq!(error.code, "E1002");
    assert_eq!(error.message, "unknown value 'mine'");
    // Nor a value: a local may carry the alias's name, and only the name before `{` is the builder.
    let source = |body: &str| format!("export def make :: i64 -> i64\nfn make n =\n{body}");
    assert_eq!(
        ir(&[
            ("Main.tz", &source("    let mine = n\n    mine + 1")),
            ("Mine.tc", &mine)
        ]),
        ir(&[
            ("Main.tz", &source("    let other = n\n    other + 1")),
            ("Mine.tc", &mine)
        ])
    );
}

#[test]
fn an_alias_after_a_bodyless_builder_signature() {
    let tc_after_sig = "\
def Return :: own 'a -> 'a
@alias ident
fn Return value = value

def Bind :: own 'a -> ('a -> 'b) -> 'b
fn Bind value next = next value
";
    let tc_after_fn = "\
def Return :: own 'a -> 'a
fn Return value = value
@alias ident

def Bind :: own 'a -> ('a -> 'b) -> 'b
fn Bind value next = next value
";
    let main = "export def one :: i64 -> i64\nfn one n = ident { let! x = n; return x - 3 }\n";
    let from_after_sig = ir(&[("Main.tz", main), ("Ident.tc", tc_after_sig)]);
    let from_after_fn = ir(&[("Main.tz", main), ("Ident.tc", tc_after_fn)]);
    assert_eq!(from_after_sig, from_after_fn);
}
