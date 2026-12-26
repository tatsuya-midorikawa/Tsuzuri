use tsuzuri::syntax::Edition;
use tsuzuri::{analyze, analyze_all, analyze_modules, analyze_with_edition, llvm, parser};

fn accepts(source: &str) -> String {
    let module = analyze(source).unwrap_or_else(|error| {
        panic!(
            "{source}\n{}: {} at {:?}",
            error.code, error.message, error.span
        )
    });
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    llvm::emit_target(&module, llvm::Entry::Library, true).unwrap();
    ir
}

fn rejects(source: &str, code: &str) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
}

#[test]
fn break_continue_parse_keywords() {
    for jump in ["break", "continue"] {
        parser::parse(&format!("while true do {jump}")).unwrap();
        parser::parse(&format!(
            "for index = 0 to 3 do {{ if index == 1 then {jump} else () }}"
        ))
        .unwrap();
        let error = parser::parse(&format!("let {jump} = 1\n{jump}")).unwrap_err();
        assert_eq!(error.code, "E0002");
        assert!(parser::parse(&format!("record Record {{ {jump}: i64 }}")).is_err());
    }
}

#[test]
fn break_continue_type_contexts() {
    for jump in ["break", "continue"] {
        for source in [
            format!("while false do {jump}"),
            format!("for index = 0 to 1 do {jump}"),
            format!("for index in [1, 2] do {jump}"),
            format!("Maybe {{ let value = {{ while false do {jump}; 42 }}; return value }}"),
            format!("tzroutine {{ while false do {jump}; () }}\n42"),
            format!("let run = value -> {{ while false do {jump}; value }}\nrun 42"),
        ] {
            analyze(&source)
                .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        }
        for source in [
            jump.to_owned(),
            format!("while true do {{ let run = value -> {jump}; run 0 }}"),
            format!("while true do {{ tzroutine {{ {jump} }}; () }}"),
            format!("while true do {{ let value = Maybe {{ return {jump} }}; () }}"),
            format!("Maybe {{ while true do {jump} }}"),
        ] {
            rejects(&source, "E1023");
        }
        rejects(
            &format!("while true do {{ if true then {jump} else 1; }}"),
            "E1003",
        );
    }
}

#[test]
fn break_continue_in_bodies_that_run_io_directly() {
    let identity = "def Bind :: 'a -> ('a -> 'b) -> 'b\nfn Bind value next = next value\ndef Return :: 'a -> 'a\nfn Return value = value\n";
    let main_repro = "def main :: unit -> i32 = \\() ->\n    let mut n = 0\n    while true do\n        n = n + 1\n        if n == 5 then break\n    do! IO.puts $\"n={n}\"\n    n as i32\n";
    accepts(main_repro);
    let with_builder = analyze_modules(&[("Identity.tc", identity), ("Main.tz", main_repro)])
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    let ir = llvm::emit(&with_builder, llvm::Entry::Console).unwrap();
    assert!(!ir.contains("@tz.fn.Identity.Bind"), "{ir}");

    for source in [
        "def main :: unit -> i32 = \\() ->\n    let mut n = 0\n    let mut sum = 0\n    while n < 10 do\n        n = n + 1\n        if n % 2 == 0 then continue\n        sum = sum + n\n    do! IO.puts $\"sum={sum}\"\n    sum as i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut sum = 0\n    for i in 1 ..= 10 do\n        if i > 4 then break\n        sum = sum + i\n    do! IO.puts $\"sum={sum}\"\n    sum as i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut sum = 0\n    for i in [1, 2, 3, 4, 5] do\n        if i == 2 then continue\n        if i == 5 then break\n        sum = sum + i\n    do! IO.puts $\"sum={sum}\"\n    sum as i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut n = 0\n    while true do\n        n = n + 1\n        do! IO.puts \"tick\"\n        if n == 2 then break\n    n as i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut n = 0\n    while n < 5 do\n        n = n + 1\n        if n == 4 then\n            do! IO.puts \"stop\"\n            break\n        else\n            continue\n    n as i32\n",
        "def main :: unit -> i32 = \\() ->\n    let mut n = 0\n    while true do\n        n = n + 1\n        match n with\n        | 5 -> break\n        | _ -> ()\n    do! IO.puts \"done\"\n    n as i32\n",
        "def main :: unit -> i32 = \\() ->\n    let! limit = IO.pure 7\n    let mut n = 0\n    while true do\n        n = n + 1\n        if n == limit then break\n    n as i32\n",
        "def run :: unit -> unit = \\() ->\n    let mut n = 0\n    while true do\n        n = n + 1\n        if n == 3 then break\n    do! IO.puts \"ok\"\nrun ()\n",
        "def run :: unit -> i64 = \\() ->\n    let mut n = 0\n    while true do\n        n = n + 1\n        do! IO.puts \"step\"\n        if n == 3 then break\n    n\nrun ()\n",
        "tzroutine {\n    let mut n = 0\n    while true do\n        n = n + 1\n        do! IO.puts \"bg\"\n        if n == 2 then break\n}\n0\n",
        "do! IO.puts \"start\"\nlet mut n = 0\nwhile true do\n    n = n + 1\n    if n == 3 then break\nn\n",
        "def main :: unit -> i32 = \\() ->\n    let mut total = 0\n    for i in 1 ..= 3 do\n        do! IO.puts \"outer\"\n        let mut j = 0\n        while true do\n            j = j + 1\n            do! IO.puts \"inner\"\n            if j == i then break\n        total = total + j\n    total as i32\n",
        "def main :: unit -> i32 = \\() ->\n    do! IO {\n        while true do\n            do! IO.puts \"x\"\n            break\n    }\n    0\n",
    ] {
        analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    }

    for source in [
        "def run :: unit -> IO<unit> = \\() ->\n    do! IO.pure ()\n    while true do\n        do! IO.puts \"x\"\n        break\nrun ()\n",
        "def main :: unit -> i32 = \\() ->\n    while true do\n        do! IO {\n            do! IO.puts \"x\"\n            break\n        }\n    0\n",
        "def pick :: unit -> Maybe<i64> = \\() ->\n    let! _seed = Some 0\n    while true do\n        let! _x = Some 1\n        break\n    return 0\npick ()\n",
        "def main :: unit -> i32 = \\() ->\n    while true do\n        tzroutine {\n            do! IO.puts \"x\"\n            break\n        }\n    0\n",
        "def main :: unit -> i32 = \\() ->\n    while true do\n        let f = \\() -> break\n        f ()\n    do! IO.puts \"x\"\n    0\n",
        "def main :: unit -> i32 = \\() ->\n    while true do\n        let _r = try { break; 0 } with | _ -> 1 finally ()\n        ()\n    do! IO.puts \"x\"\n    0\n",
        "def main :: unit -> i32 = \\() ->\n    do! IO.puts \"x\"\n    break\n    0\n",
    ] {
        rejects(source, "E1023");
    }
}

#[test]
fn break_continue_ir_shapes() {
    for source in [
        "while true do break",
        "for index = 0 to 3 do continue",
        "for index = 3 downto 0 do if index == 1 then break else continue",
        "for index in 9223372036854775806il .. 9223372036854775807il do continue",
        "for index in -9223372036854775807il .. -1 .. -9223372036854775808il do continue",
        "for index in 0 .. 3 .. 10 do continue",
        "for index in [1, 2, 3] do if index == 1 then continue else break",
        "for text in [|\"first\", \"second\"|] do if text.length == 5 then continue else break",
        "for code in \"text\" do continue",
        "for outer = 0 to 2 do { while true do break; continue }",
        "for outer = 0 to 2 do match outer with | 0 -> continue | _ -> break",
    ] {
        let ir = accepts(source);
        assert!(ir.contains("br label"));
    }
}

#[test]
fn break_continue_ownership() {
    let consume = "def consume :: string -> unit\nfn consume text = ()\n";
    for body in [
        "let text = \"owned\"\nwhile true do { consume text; break }",
        "let text = \"owned\"\nfor index = 0 to 3 do { consume text; break }",
        "let text = \"owned\"\nwhile true do { if true then { consume text; break } else (); let size = text.length; }",
        "let text = \"owned\"\nwhile true do { match true with | true -> { consume text; break } | false -> (); let size = text.length; }",
        "let text = \"owned\"\nwhile true do { while true do break; consume text; break }",
        "let mut text = \"owned\"\nfor index = 0 to 3 do { consume text; text = \"next\"; continue }",
    ] {
        accepts(&format!("{consume}{body}"));
    }
    for body in [
        "let text = \"owned\"\nwhile true do { consume text; continue }",
        "let mut text = \"owned\"\nwhile true do { consume text; continue; text = \"next\"; }",
        "let mut text = \"owned\"\nwhile true do { consume text; break; text = \"next\"; }\ntext.length",
        "let text = \"owned\"\nwhile true do { consume text; break }\ntext.length",
    ] {
        rejects(&format!("{consume}{body}"), "E1012");
    }
    for jump in ["break", "continue"] {
        rejects(
            &format!(
                "let seed = 0\nlet mut borrowed = ref seed\nwhile true do {{ let local = 1; borrowed = ref local; {jump} }}\nderef borrowed"
            ),
            "E1013",
        );
        rejects(
            &format!(
                "let mut values = [\"first\", \"second\"]\nfor value in values do {{ values = [\"next\"]; {jump} }}"
            ),
            "E1014",
        );
    }
}

#[test]
fn conditional_keywords_and_optional_else() {
    for source in [
        "if true then 1 else 2",
        "if false then 1 elif true then 2 else 3",
        "if true then ()",
        "if true {}",
        "let mut n = 0\nif true then n = 42\nn",
        "def f :: bool -> bool -> i64\nfn f a b = if a then (if b then 1 else 2) else 3",
        "def f :: bool -> bool -> unit\nfn f a b =\n    if a then\n        if b then ()\n    else ()",
    ] {
        accepts(source);
    }
    rejects("if true then 1", "E1003");
    rejects("if 1 then ()", "E1003");
    rejects("if true then 1 else false", "E1003");
    rejects("if true then\nelse ()", "E0002");
    rejects("def f :: unit\nfn f =\n", "E0002");
    rejects("match 1 with | null -> 0", "E1020");
    // A qualified name binds nothing, also where lambdas and loops bind a plain name directly.
    for source in [
        "def f :: i64 -> i64 = \\foo::Bar -> 1",
        "for foo::Bar in [1, 2] do ()",
        "for foo.Bar in [1, 2] do ()",
        "def work :: Maybe<i64>\nfn work =\n    for foo::Bar in [20, 22] do\n        let! value = Some 1\n        ()\n    return 1\nMaybe.get (work())",
    ] {
        rejects(source, "E1020");
    }
}

#[test]
fn typed_loops_and_layout_sequences() {
    for source in [
        "let mut n = 0\nwhile n < 42 do n = n + 1\nn",
        "let mut n = 0\nfor i = 1 to 6 do n = n + i as i64\nn",
        "let mut n = 0\nfor i = 6 downto 1 do n = n + i as i64\nn",
        "let mut n = 0\nfor i in 1 .. 2 .. 9 do n = n + i\nn",
        "let mut n = 0\nfor i in (9 .. -2 .. 1) do n = n + i\nn",
        "let mut n = 0\nfor i in [1, 2, 3] do n = n + i\nn",
        "let mut n = 0\nfor i in [|1, 2, 3|] do n = n + i\nn",
        "let mut n = 0\nfor b in \"abc\" do n = n + b as i64\nn",
        "let mut n = 0\nfor (x, y) in [(1, 2), (3, 4)] do n = n + x + y\nn",
        "let mut n = 0\nfor s in [\"abc\", \"def\"] do n = n + s.length\nn",
        "def f :: i64\nfn f =\n    let mut total = 0\n    for i = 1 to 4 do\n        for j = 1 to i do\n            total = total + j as i64\n    total",
        "def f :: unit\nfn f = { for _ in [1, 2] do (); while false do (); }",
        // The counter takes the type of the ends, in any integer type; `downto` counts an unsigned one down.
        "for i = 1i64 to 2i64 do ()",
        "for i = 3i8u downto 0i8u do ()",
        "for i = 3i128u downto 0 do ()",
        "let xs = [1i64, 2]\nlet mut n = 0\nfor i = 0 to xs.length - 1 do n = n + xs[i]\nn",
        "let xs = [1i64, 2]\nlet mut n = 0\nfor i = 1 downto 0 do n = n + xs[i] + i\nn",
        "def f :: Integer<'n> => 'n -> 'n -> i64\nfn f a b =\n    let mut n = 0\n    for i = a downto b do n = n + 1 + (i - i) as i64\n    n",
    ] {
        accepts(source);
    }
    for source in [
        "for i = 1i8 to 2i16 do ()",
        "for i = 1 to 2i64u do { let x: i32 = i; () }",
        "for i = 1 to 2 do i",
        "for i in [1, 2] do i",
        "while 1 do ()",
        "while true do 1",
    ] {
        rejects(source, "E1003");
    }
    rejects("for i in 2 do ()", "E1005");
    rejects("for i = 1.0 to 2.0 do ()", "E1003");
    rejects("for i = true to false do ()", "E1005");
    rejects("for i in 1..3 do i = 2", "E1014");
    rejects("for i = 1 to 3 do ()\ni", "E1002");
}

#[test]
fn matches_patterns_and_guards() {
    for source in [
        "match 2 with | 0 | 1 -> 10 | n when n > 0 -> n | otherwise -> -1",
        "match true with | true -> 1 | false -> 0",
        "match () with | () -> 42",
        "match -2i8 with | -2i8 -> 42 | _ -> 0",
        "match -0.0 with | 0.0 -> 42 | _ -> 0",
        "match \"abc\" with | \"xyz\" -> 0 | s when s.length == 3 -> s.length | _ -> 1",
        "match (1, 2) with | (x, y) & (_, 2) -> x + y | _ -> 0",
        "match (1, 2) with | ((x, _) | (_, x)) when x > 0 -> x | _ -> 0",
        "match (1, 2) with | (x, y) as pair -> x + y",
        "match [1, 2] with | [x; y] -> x + y | [] -> 0 | _ -> 1",
        "match [|1, 2, 3|] with | x :: y :: tail -> x + y + tail.length | _ -> 0",
        "record R { x: i64, y: string }\nmatch R { x: 1, y: \"text\" } with | { x = 1; y = s } -> s | _ -> \"none\"",
        "def first :: ('a * 'b) -> 'a\nfn first pair = match pair with | (x, _) -> x\nfirst (\"owned\", 2)",
        "def classify :: i64 -> i64\nfn classify n\n    | 0 -> 0\n    | x when x > 10 -> 2\n    | otherwise -> 1\nclassify 42",
        "def classify :: i64 -> i64\nfn classify n\n    | n < 0 -> -1\n    | n > 0 -> 1\n    | otherwise -> 0\nclassify 42",
        "def max :: i64 -> i64 -> i64\nfn max x y\n    | x > y -> x\n    | otherwise -> y\nmax 20 22",
        "def sum :: i64 -> i64 -> i64\nfn sum x y\n    | (a, b) when a > b -> a\n    | (a, b) -> b\nsum 20 22",
        "def f :: i64 -> i64\nfn f n =\n    match n with\n    | 0 ->\n        let x = 40\n        x + 2\n    | n -> n",
    ] {
        accepts(source);
    }
    rejects("match 1 with | true -> 0 | _ -> 1", "E1003");
    rejects("match 1 with | n when n -> 0 | _ -> 1", "E1003");
    rejects("match 1 with | 0 -> 1 | _ -> false", "E1003");
    rejects("match (1, 2) with | (x, x) -> x", "E1001");
    rejects("match (1, 2) with | (x, _) | (_, y) -> 0", "E1020");
    rejects("match (1, true) with | (x, _) | (_, x) -> x", "E1003");
    rejects("match 2 with | 1 -> 0", "E1021");
    rejects("match true with | true -> 1", "E1021");
    rejects(
        "def f :: bool -> i64\nfn f x\n    | true -> 1\nf true",
        "E1021",
    );
}

#[test]
fn lambda_guards_with_where_bindings() {
    for source in [
        r#"def judge_score :: i32 -> i32 -> string = \left -> \right ->
    | diff > 10 -> "win"
    | diff > 5 -> "close"
    | otherwise -> "even"
    where
        diff = Int.abs (left - right)

judge_score 30 10"#,
        "def choose :: i64 -> i64 -> i64 = \\left right -> | left > right -> left | otherwise -> right\nchoose 20 42",
        "def choose :: i64 -> i64\nfn choose value\n    | diff > 10 -> diff\n    | otherwise -> 0\n    where\n        diff = Int.abs value\nchoose 42",
        "let offset = 2\nlet choose = \\value ->\n    | next > 40 -> next\n    | otherwise -> offset\n    where\n        base: i64 = value + 1\n        next = base + 1\nchoose 40",
        "let choose = \\(first, second) ->\n    | total > 0 -> total\n    | otherwise -> 0\n    where\n        total = first + second\nchoose (20, 22)",
        "def choose :: bool -> i64 = \\flag ->\n    | true -> answer\n    | false -> 0\n    where\n        answer = 42\nchoose true",
        "let where = 40\nlet choose = \\increment -> | otherwise -> where + increment\nchoose 2",
        r#"def choose :: i64 -> i64 = \value ->
    | value > 0 ->
        let nested = \input ->
            | delta > 0 -> delta
            | otherwise -> 0
            where
                delta = input + 1
        nested value
    | otherwise -> fallback
    where
        fallback = 42
choose 41"#,
    ] {
        accepts(source);
    }
}

#[test]
fn lambda_guards_preserve_diagnostics_and_scope() {
    for (source, code) in [
        (
            "def choose :: i64 -> i64 = \\value ->\n    | value > 0 -> value",
            "E1021",
        ),
        (
            "def choose :: i64 -> i64 = \\value -> | value > 0 -> true | otherwise -> 0",
            "E1003",
        ),
        (
            "def choose :: i64 -> i64 = \\value ->\n    | otherwise -> value\n    where",
            "E0002",
        ),
        (
            "def choose :: i64 -> i64 = \\value ->\n    | otherwise -> answer\n    where\n    answer = value",
            "E0002",
        ),
        (
            "def choose :: i64 -> i64 = \\value ->\n    | otherwise -> answer\n    where\n        answer 42",
            "E0002",
        ),
        (
            "def choose :: i64 -> i64 = \\value ->\n    | otherwise -> second\n    where\n        first = value\n            second = first",
            "E0002",
        ),
        (
            "def choose :: i64 -> i64 = \\value ->\n    | otherwise -> first\n    where\n        first = second\n        second = value",
            "E1002",
        ),
        (
            "def choose :: i64 -> i64 = \\value ->\n    | named -> answer\n    where\n        answer = named",
            "E1002",
        ),
        (
            "def choose :: i64 -> i64 = \\value ->\n    | otherwise -> answer\n    where\n        answer = value\nlet result = choose 42\nanswer",
            "E1002",
        ),
        (
            "def choose :: i64 -> i64 = \\value ->\n    | otherwise -> { answer = 42; answer }\n    where\n        answer = value",
            "E1014",
        ),
        (
            "def choose :: bool -> ref string = \\flag ->\n    | true -> view\n    | false -> view\n    where\n        text = \"owned\"\n        view = ref text",
            "E1013",
        ),
    ] {
        rejects(source, code);
    }
}

#[test]
fn lambda_guards_lower_to_existing_blocks_and_matches() {
    let guarded = accepts(
        "def choose :: i64 -> i64 = \\value ->\n    | diff > 10 -> diff\n    | otherwise -> 0\n    where\n        diff = Int.abs value",
    );
    let explicit = accepts(
        "def choose :: i64 -> i64 = \\value ->\n    let diff = Int.abs value\n    match () with\n    | _ when diff > 10 -> diff\n    | _ -> 0",
    );
    assert_eq!(guarded, explicit);
}

#[test]
fn active_patterns_accept_lambda_guards_and_where() {
    for source in [
        r#"def (|Even|Odd|) :: i64 -> 'T = \value ->
    | value % 2 == 0 -> Even
    | otherwise -> Odd
match 42 with | Even -> 42 | Odd -> 0 | _ -> -1"#,
        r#"def (|Even|Odd|) :: i64 -> 'T = \value ->
    | remainder == 0 -> Even value
    | otherwise -> Odd value
    where
        remainder = value % 2
match 42 with | Even number -> number | Odd _ -> 0 | _ -> -1"#,
        r#"def (|Positive|_|) :: i64 -> Maybe<i64> = \value ->
    | value > 0 -> Some value
    | otherwise -> None
match 42 with | Positive number -> number | _ -> 0"#,
    ] {
        accepts(source);
    }
    rejects(
        "def (|Even|Odd|) :: i64 -> 'T = \\value -> | value % 2 == 0 -> Even | value % 2 != 0 -> Odd",
        "E1021",
    );
}

/// The codes and start offsets of the errors of `source`.
fn error_sites(source: &str) -> Vec<(&'static str, usize)> {
    analyze_all(source)
        .expect_err(source)
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.starts_with('E'))
        .map(|error| (error.code, error.span.start))
        .collect()
}

#[test]
fn a_poisoned_recognizer_still_binds_its_payload_names() {
    // G45: an arm of a recognizer whose signature is poisoned binds the names of its payload
    // pattern as values of the error type, so only the declaration's error is reported; a name
    // that the arm does not bind is still unknown.
    let body_error = "    let bad = 1 + \"x\"\n";
    for (declaration, arms) in [
        (
            "def (|Small|Large|) :: i64 -> 'T = \\value ->\n{body}    if value < 10 then Small value else Large value\n",
            "| Small value -> value | Large value -> value + 1 | _ -> 0",
        ),
        (
            "def (|Found|Missing|) :: i64 -> 'T = \\value ->\n{body}    if value < 10 then Found (Maybe.Some value) else Missing value\n",
            "| Found (Maybe.Some q) -> q | Missing d -> d | _ -> 0",
        ),
        (
            "record Point { x: i64, y: i64 }\n\ndef (|Near|Far|) :: i64 -> 'T = \\value ->\n{body}    if value < 10 then Near (Point { x: value, y: value }) else Far value\n",
            "| Near (Point { x = a; y = b }) -> a + b | Far d -> d | _ -> 0",
        ),
        (
            "def (|Small|Large|) :: i64 -> 'T = \\value ->\n{body}    if value < 10 then Small (value, 1) else Large (2, value)\n",
            "| Small ((a, 1) | (a, 2)) -> a | Large (_, b) -> b | _ -> 0",
        ),
        (
            "def (|Many|Few|) :: i64 -> 'T = \\value ->\n{body}    if value < 10 then Many [value] else Few value\n",
            "| Many (h :: t) -> h + List.len t | Few n -> n | _ -> 0",
        ),
        (
            "def (|Inner|Outer|) :: i64 -> 'T = \\value ->\n{body}    if value < 10 then Inner (Maybe.Some (value, value)) else Outer value\n",
            "| Inner (Maybe.Some (x, y)) -> x + y | Inner Maybe.None -> 0 | Outer o -> o | _ -> 0",
        ),
        (
            "def (|Num|Rest|) :: i64 -> 'T = \\value ->\n{body}    let u: (i64 | string) = value\n    if value < 10 then Num u else Rest value\n",
            "| Num (:? i64 as n) -> n | Num _ -> 0 | Rest o -> o | _ -> 0",
        ),
        (
            "def (|Even|_|) :: i64 -> bool = \\value -> value % 2 == 0\n\ndef (|Small|Large|) :: i64 -> 'T = \\value ->\n{body}    if value < 10 then Small value else Large value\n",
            "| Small (Even) -> 1 | Small (n & Even) -> n | Large (whole as copy) -> whole + copy | _ -> 0",
        ),
        (
            "def (|Small|Large|) :: i64 -> 'T = \\value ->\n{body}    if value < 10 then Small [|value|] else Large value\n",
            "| Small [|first|] -> first | Large (n: i64) -> n | _ -> 0",
        ),
    ] {
        let source = format!(
            "{}\nmatch 42 with {arms}\n",
            declaration.replace("{body}", body_error)
        );
        let at = source.find("1 + \"x\"").unwrap();
        assert_eq!(error_sites(&source), [("E1003", at)], "{source}");
        // A name that the arm does not bind is still unknown.
        let unknown = source.replacen("| _ -> 0", "| _ -> missing", 1);
        let missing = unknown.find("missing").unwrap();
        assert_eq!(
            error_sites(&unknown),
            [("E1003", at), ("E1002", missing)],
            "{unknown}"
        );
    }
    // A recognizer poisoned by its signature (an unknown type).
    let source = "def (|Parsed|_|) :: ref Missing -> Maybe<Maybe<i64>> = \\text -> Maybe.None\n\nmatch \"42\" with | Parsed (Maybe.Some v) -> v | _ -> 0\n";
    assert_eq!(
        error_sites(source),
        [("E1004", source.find("Missing").unwrap())],
        "{source}"
    );
    // A union case comes before a recognizer of the same name in another module, as in the
    // patterns of a recognizer that is not poisoned: `Even q` binds `q`.
    let main = "union Parity = Even of i64 | Odd\n\ndef (|Small|Large|) :: i64 -> 'T = \\value ->\n    let bad = 1 + \"x\"\n    if value < 10 then Small (Even value) else Large Odd\n\nmatch 4 with | Small (Even q) -> q | Large _ -> 0 | _ -> 0\n";
    let error = analyze_modules(&[
        ("Main.tz", main),
        (
            "Other.tz",
            "def (|Even|_|) :: i64 -> bool = \\value -> value % 2 == 0\n",
        ),
    ])
    .unwrap_err();
    assert_eq!(
        (error.code, error.span.start),
        ("E1003", main.find("1 + \"x\"").unwrap()),
        "{}",
        error.message
    );
    let all = tsuzuri::analyze_modules_all(&[
        ("Main.tz", main),
        (
            "Other.tz",
            "def (|Even|_|) :: i64 -> bool = \\value -> value % 2 == 0\n",
        ),
    ])
    .unwrap_err();
    assert_eq!(
        all.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code.starts_with('E'))
            .count(),
        1,
        "{:?}",
        all.diagnostics
            .iter()
            .map(|diagnostic| &diagnostic.message)
            .collect::<Vec<_>>()
    );
    // A total single-case recognizer whose declared result is `bool` has a payload: its name is
    // bound (only the declaration's error).
    let source = "def (|IsBig|) :: ref Missing -> bool = \\value -> true\n\nmatch \"a\" with | IsBig b -> if b then 1 else 0\n";
    assert_eq!(
        error_sites(source),
        [("E1004", source.find("Missing").unwrap())],
        "{source}"
    );
    // A partial recognizer declared `bool` (also through an alias) has no payload: `Even x` binds
    // nothing, so `x` is still the unknown value it is on main.
    for declaration in [
        "def (|Even|_|) :: Missing -> bool = \\value -> true\n",
        "type Flag = bool\n\ndef (|Even|_|) :: Missing -> Flag = \\value -> true\n",
    ] {
        let source = format!("{declaration}\nmatch 1 with | Even x -> x | _ -> 0\n");
        assert_eq!(
            error_sites(&source),
            [
                ("E1004", source.find("Missing").unwrap()),
                ("E1002", source.rfind("-> x").unwrap() + 3),
            ],
            "{source}"
        );
    }
    // A value argument before the payload binds nothing: the outer `k` keeps its meaning, here a
    // correct use, and the payload `q` is bound.
    let source = "def (|Div|_|) :: i64 -> Missing -> Maybe<i64> = \\divisor value -> Maybe.None\n\ndef f :: i64 -> i64 -> i64\nfn f n k = match n with | Div k q -> q + k | Div k -> k | _ -> n\n\nf 12 3\n";
    assert_eq!(
        error_sites(source),
        [("E1004", source.find("Missing").unwrap())],
        "{source}"
    );
    // The outer `x` (a string) also stays the outer value for a `bool` partial recognizer, so
    // returning it where `i64` is expected is still an error.
    let source = "def (|Even|_|) :: Missing -> bool = \\value -> true\n\ndef f :: i64 -> string -> i64\nfn f n x = match n with | Even x -> x | _ -> n\n\nf 12 \"a\"\n";
    let sites = error_sites(source);
    assert_eq!(sites.len(), 2, "{source}: {sites:?}");
    assert_eq!(
        sites[0],
        ("E1004", source.find("Missing").unwrap()),
        "{source}"
    );
    assert_eq!(sites[1].0, "E1003", "{source}: {sites:?}");
}

#[test]
fn active_pattern_bodies_report_every_error() {
    // G44: the body of a multi-case active pattern whose result is inferred is checked with
    // recovery, like any function body, so one analysis reports each of its type errors once.
    let source = "def (|Small|Large|) :: i64 -> 'T = \\value ->\n    let a = 1 + \"x\"\n    let b = 2 + \"y\"\n    if value < 10 then Small value else Large value\n\nmatch 42 with | Small _ -> 1 | Large _ -> 2 | _ -> 0\n";
    let errors = analyze_all(source).expect_err(source).diagnostics;
    let found: Vec<(&str, usize)> = errors
        .iter()
        .map(|error| (error.code, error.span.start))
        .collect();
    let first = source.find("1 + \"x\"").unwrap();
    let second = source.find("2 + \"y\"").unwrap();
    assert_eq!(found, [("E1003", first), ("E1003", second)], "{source}");
    // The old names of `IO` (E17) in such a body are each reported, with the one in the program.
    let errors = analyze_all(OLD_IO_NAMES_IN_ACTIVE_BODY)
        .expect_err("old names")
        .diagnostics;
    let mut messages: Vec<&str> = errors
        .iter()
        .map(|error| {
            assert_eq!(error.code, "E1040", "{}", error.message);
            error.message.as_str()
        })
        .collect();
    messages.sort();
    assert_eq!(
        messages,
        [
            "'IO.read_line' is now 'IO.gets'",
            "'IO.write_error' is now 'IO.eprint'",
            "'IO.write_line' is now 'IO.puts'",
        ]
    );
    // A body without errors still gives the inferred result.
    accepts(
        "def (|Small|Large|) :: i64 -> 'T = \\value ->\n    if value < 10 then Small value else Large (value * 2)\n\nmatch 42 with | Small value -> value | Large value -> value + 1 | _ -> 0\n",
    );
}

/// Old names of `IO` (E17, KS06) in a multi-case active pattern's body and in the program.
const OLD_IO_NAMES_IN_ACTIVE_BODY: &str = "def (|Small|Large|) :: i64 -> 'T = \\value ->\n    let _a = IO.write_line \"a\"\n    let _b = IO.write_error \"b\"\n    if value < 10 then Small value else Large value\n\nlet _c = IO.read_line ()\nmatch 42 with | Small _ -> 1 | Large _ -> 2 | _ -> 0\n";

#[test]
fn tsuzuri_fix_renames_the_old_names_of_an_active_pattern_body_in_one_round() {
    // G44: one analysis reports every old name of the body, so the first round of `tsuzuri fix`
    // applies all three fixes and the project then checks.
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-control-active-fix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("Main.tz"), OLD_IO_NAMES_IN_ACTIVE_BODY).unwrap();
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("fix")
        .arg(&directory)
        .arg("--json")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let events: Vec<serde_json::Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect(line))
        .collect();
    let rounds: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["event"] == "fix")
        .map(|event| &event["round"])
        .collect();
    assert_eq!(rounds, [1, 1, 1], "{stdout}");
    let summary = events.last().expect("a summary");
    assert_eq!(summary["rounds"], 1, "{stdout}");
    assert_eq!(summary["remaining_errors"], 0, "{stdout}");
    assert_eq!(
        std::fs::read_to_string(directory.join("Main.tz")).unwrap(),
        OLD_IO_NAMES_IN_ACTIVE_BODY
            .replace("IO.write_line", "IO.puts")
            .replace("IO.write_error", "IO.eprint")
            .replace("IO.read_line", "IO.gets")
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn generic_active_patterns_read_their_parameters_in_edition_2027() {
    // A36: the result inference of a multi-case active pattern binds its parameters as the body
    // does, so a generic input that edition 2027 passes as `ref 'number` is read where the body
    // uses its value, also into a payload.
    let payload = r#"def (|Even|Odd|) :: 'number -> 'T
    @'number : Integer, Copy = \value ->
    | remainder == 0 -> Even value
    | otherwise -> Odd value
    where
        remainder = value % 2
match 42i64 with | Even number -> number | Odd _ -> 0 | _ -> -1"#;
    for edition in [Edition::E2026, Edition::E2027] {
        analyze_with_edition(payload, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
    }
    // A payload computed from the input, and a recognizer used with two input types.
    let computed = r#"def (|Small|Large|) :: 'number -> 'T
    @'number : Integer, Copy = \value ->
    | value < 10 -> Small (value + value)
    | otherwise -> Large value
let a = match 4i32 with | Small doubled -> doubled | Large _ -> 0i32 | _ -> -1i32
let b = match 40i64 with | Small _ -> 0i64 | Large same -> same | _ -> -1i64
if a == 8i32 then b else 0i64"#;
    for edition in [Edition::E2026, Edition::E2027] {
        analyze_with_edition(computed, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
    }
    // The body is still checked: a payload that does not fit the case keeps its error.
    let wrong = r#"def (|Small|Large|) :: 'number -> 'T
    @'number : Integer, Copy = \value ->
    | value < 10 -> Small (value + "x")
    | otherwise -> Large value
match 4i32 with | Small _ -> 1 | Large _ -> 2 | _ -> 0"#;
    for edition in [Edition::E2026, Edition::E2027] {
        let error = analyze_with_edition(wrong, edition).expect_err("a type error");
        assert_eq!(error.code, "E1003", "{edition:?}: {}", error.message);
        // The payload's own error, not a reference that the input was not read through.
        assert_eq!(
            error.message, "expected 'number, found string",
            "{edition:?}"
        );
    }
    // `pure def` reads its parameters in every edition.
    let pure = payload.replacen("def (|Even|Odd|)", "pure def (|Even|Odd|)", 1);
    for edition in [Edition::E2026, Edition::E2027] {
        analyze_with_edition(&pure, edition)
            .unwrap_or_else(|e| panic!("{edition:?} pure: {}: {}", e.code, e.message));
    }
    // A non-Copy input put into a payload is the value read through the reference, as in a
    // function's body: it needs `Copy` in edition 2027 (main inferred a `ref 'a` payload). A
    // recognizer that keeps the borrow says `ref 'a`.
    let non_copy = "def (|First|Second|) :: 'a -> 'T = \\value -> if true then First value else Second value\nlet number = match \"abc\" with | First s -> s.length | _ -> 0\nnumber\n";
    let error = analyze_with_edition(non_copy, Edition::E2027).expect_err(non_copy);
    assert_eq!(error.code, "E1005", "{}", error.message);
    assert!(error.message.contains("Copy<string>"), "{}", error.message);
    let borrowed = non_copy.replacen(":: 'a -> 'T", ":: ref 'a -> 'T", 1);
    for edition in [Edition::E2026, Edition::E2027] {
        analyze_with_edition(&borrowed, edition)
            .unwrap_or_else(|e| panic!("{edition:?} ref: {}: {}", e.code, e.message));
    }
}

#[test]
fn generic_active_patterns_run_the_same_in_editions_2026_and_2027() {
    // A36: the program that edition 2027 rejected runs, and prints what edition 2026 prints.
    let program = "def (|Even|Odd|) :: 'number -> 'T\n    @'number : Integer, Copy = \\value ->\n    | remainder == 0 -> Even value\n    | otherwise -> Odd value\n    where\n        remainder = value % 2\nmatch 42i64 with | Even number -> number | Odd _ -> 0 | _ -> -1\n";
    let root = std::env::temp_dir().join(format!("tsuzuri-control-a36-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (name, manifest) in [
        (
            "with-manifest",
            Some("[package]\nname = \"e2026\"\nversion = \"0.1.0\"\n"),
        ),
        ("without-manifest", None),
    ] {
        let directory = root.join(name);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("Main.tz"), program).unwrap();
        if let Some(manifest) = manifest {
            std::fs::write(directory.join("Tsuzuri.toml"), manifest).unwrap();
        }
        for optimization in ["-O0", "-O3"] {
            let run = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .arg("run")
                .arg(&directory)
                .arg(optimization)
                .output()
                .unwrap();
            assert!(
                run.status.success(),
                "{name} {optimization}: {}",
                String::from_utf8_lossy(&run.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&run.stdout),
                "42\n",
                "{name} {optimization}"
            );
        }
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lambda_guards_accept_at_constraints() {
    let ordinary = r#"def increment :: 'number -> 'number
    @'number : Add, Integer = \value ->
    | next > value -> next
    | otherwise -> value
    where
        next = value + 1
"#;
    accepts(&format!("{ordinary}\nincrement 41i32"));
    rejects(&format!("{ordinary}\nincrement 41.0"), "E1005");

    let active = r#"def (|Even|Odd|) :: 'number -> 'T
    @'number : Integer = \value ->
    | value % 2 == 0 -> Even
    | otherwise -> Odd
"#;
    accepts(&format!(
        "{active}\nmatch 42i32 with | Even -> 42 | Odd -> 0 | _ -> -1"
    ));
    rejects(
        &format!("{active}\nmatch 42.0 with | Even -> 42 | Odd -> 0 | _ -> -1"),
        "E1005",
    );

    let payload = r#"def (|Even|Odd|) :: 'number -> 'T
    @'number : Integer, Copy = \value ->
    | remainder == 0 -> Even value
    | otherwise -> Odd value
    where
        remainder = value % 2
"#;
    accepts(&format!(
        "{payload}\nmatch 42i64 with | Even number -> number | Odd _ -> 0 | _ -> -1"
    ));
    rejects(
        &format!("{payload}\nmatch 42.0 with | Even number -> number | Odd _ -> 0.0 | _ -> -1.0"),
        "E1005",
    );
}

#[test]
fn lambda_guards_respect_nesting_limits() {
    let source = format!("{}0", "\\value -> | otherwise -> ".repeat(150));
    assert!(parser::parse(&source).is_err());
}

#[test]
fn match_origin_destructuring() {
    // Edition 2026 warns with W1012 and keeps the runtime trap; edition 2027 rejects with E1021 (NS04).
    for source in [
        "for [_x] in [[1], [2, 3]] do ()",
        "(\\[x] -> x) [1, 2]",
        "union Maybe<'a> = None | Some of 'a\nlet f = \\(Some n) -> n\nf (Some 1)",
        "def (|Even|_|) :: i64 -> bool\nfn (|Even|_|) n = n % 2 == 0\nfor Even in [2, 3] do ()",
        "def (|Even|_|) :: i64 -> bool\nfn (|Even|_|) n = n % 2 == 0\n(\\Even -> 42) 3",
    ] {
        let ir = accepts(source);
        assert!(ir.contains("@llvm.trap"), "{source}");
        let warnings = analyze(source).unwrap().warnings;
        assert!(
            warnings.iter().all(|w| w.code == "W1012"),
            "{source}: {warnings:?}"
        );
        assert!(!warnings.is_empty(), "{source}");
        assert_eq!(
            analyze_with_edition(source, Edition::E2027)
                .unwrap_err()
                .code,
            "E1021",
            "{source}"
        );
    }
    let module = analyze_modules(&[
        (
            "Arrays.tc",
            "def For :: [[i64]] -> ([i64] -> i64) -> i64\nfn For values f = f values[0]\ndef Yield :: i64 -> i64\nfn Yield n = n",
        ),
        ("Main.tz", "Arrays { for [x] in [[42]] do { yield x } }"),
    ])
    .unwrap();
    assert_eq!(module.warnings.len(), 1);
    assert_eq!(module.warnings[0].code, "W1012");
    // A written match is checked even when it only destructures.
    rejects("match [1] with | [x] -> x", "E1021");
}

#[test]
fn active_maybe_payloads_use_fresh_types_and_existing_ownership() {
    for source in [
        "def (|Parsed|_|) :: ref string -> Maybe<i64>\nfn (|Parsed|_|) text = Parse.parse text\nmatch \"42\" with | Parsed number -> number | _ -> 0",
        "def (|Parts|_|) :: i64 -> Maybe<i64 * i64>\nfn (|Parts|_|) number = if number > 0 then Some (number, number + 1) else None\nmatch 20 with | Parts (left, right) -> left + right | _ -> 0",
        "def (|Divisible|_|) :: i64 -> i64 -> Maybe<unit>\nfn (|Divisible|_|) divisor number = if number % divisor == 0 then Some () else None\nmatch 42 with | Divisible (1 + 2) -> 1 | _ -> 0",
        "def (|Present|_|) :: 'a -> Maybe<'a>\nfn (|Present|_|) value = Some value\nlet first = match 1 with | Present number -> number | _ -> 0\nlet second = match true with | Present flag -> flag | _ -> false\nif second then first else 0",
    ] {
        accepts(source);
    }
    rejects(
        "def (|Parsed|_|) :: i64 -> Maybe<i64>\nfn (|Parsed|_|) value = Some value\nmatch 1 with | Parsed -> 1 | _ -> 0",
        "E1006",
    );
    rejects(
        "def (|Owned|_|) :: string -> Maybe<string>\nfn (|Owned|_|) value = Some value\nmatch \"text\" with | Owned value -> value.length | _ -> 0",
        "E1014",
    );
}

#[test]
fn multi_case_active_patterns_generate_implicit_unions() {
    let source = "def (|Even|Odd|) :: i64 -> 'T =\n  \\value -> if value % 2 == 0 then Even else Odd\nmatch 42 with | Even -> 42 | Odd -> 0 | _ -> -1";
    accepts(source);
    let program = parser::parse(source).unwrap();
    assert_eq!(program.unions.len(), 1);
    assert_eq!(program.unions[0].cases.len(), 2);
    assert_eq!(program.functions[0].parameters.len(), 1);
    accepts(
        "def (|Small|Large|) :: i64 -> 'T = \\value -> if value < 10 then Small (\"sm\" + \"all\") else Large (\"lar\" + \"ge\")\nmatch 42 with | Small text -> text.length | Large text -> text.length | _ -> 0",
    );
    accepts(
        "def (|First|Second|) :: 'a -> 'T = \\value -> if true then First value else Second value\nlet number = match 42 with | First value -> value | Second value -> value | _ -> 0\nlet flag = match true with | First value -> value | Second value -> value | _ -> false\nif flag then number else 0",
    );
    accepts(
        "def (|Missing|Present|) :: i64 -> 'T = \\value -> if value == 0 then Missing else Present value\nmatch 42 with | Present value -> value | Missing -> 0 | _ -> -1",
    );
    accepts(
        "def (|Absent|Present|) :: bool -> 'T = \\flag -> { let _first = Absent; if flag then Present \"owned\" else Absent }\nmatch false with | Absent -> 42 | Present text -> text.length | _ -> 0",
    );
    rejects(
        "def (|First|Second|) :: i64 -> 'T = \\value -> if value == 0 then First 42i64 else First true",
        "E1003",
    );
    for source in [
        "union Parity = EvenValue | OddValue\ndef (|Even|Odd|) :: i64 -> Parity\nfn (|Even|Odd|) value = EvenValue",
        "union Parity = EvenValue | OddValue\ndef (|Even|Odd|) :: i64 -> Parity = \\value -> EvenValue",
    ] {
        assert!(parser::parse(source).is_err(), "{source}");
    }
}

#[test]
fn active_multiple_cases_validate_implicit_results_and_payloads() {
    rejects(
        "record A { value: i64 }\ndef (|A|B|) :: i64 -> 'T = \\value -> A\nmatch 1 with | A -> 1 | _ -> 0",
        "E1001",
    );
    accepts(
        "def (|Even|Odd|) :: i64 -> 'T = \\number -> if number % 2 == 0 then Even else Odd\nmatch 41 with | Even -> 0 | Odd -> 1 | _ -> -1",
    );
    accepts(
        "def (|Small|Large|) :: 'a -> 'T = \\value -> if true then Small value else Large value\nlet first = match 2 with | Small number -> number | Large number -> number | _ -> 0\nlet second = match true with | Small flag -> flag | Large flag -> flag | _ -> false\nif second then first else 0",
    );
    for (source, code) in [
        ("def (|A|B|_|) :: i64 -> bool = \\value -> true", "E1020"),
        ("def (|a|B|) :: i64 -> 'T = \\value -> true", "E1020"),
        ("def (|A|A|) :: i64 -> 'T = \\value -> A", "E1020"),
        ("def (|A|B|) :: i64 -> bool = \\value -> true", "E1020"),
        (
            "union View = Only\ndef (|A|B|) :: i64 -> View = \\value -> Only",
            "E1020",
        ),
        ("def (|A|B|) :: 'T -> 'T = \\value -> A", "E1020"),
        (
            "union View = A | B\ndef (|A|B|) :: i64 -> 'T = \\value -> A",
            "E1001",
        ),
    ] {
        rejects(source, code);
    }
    rejects(
        "def (|A|B|) :: i64 -> 'T = \\value -> A\nmatch 1 with | A -> 1 | B -> 2",
        "E1021",
    );
}

#[test]
fn active_aliases_follow_module_origin_and_report_ambiguity() {
    let recognizer = "def (|Identity|) :: i64 -> i64\nfn (|Identity|) value = value";
    let source = "match 42 with | Identity value -> value";
    analyze_modules(&[("Main.tz", source), ("First.tz", recognizer)]).unwrap();
    let error = analyze_modules(&[
        ("Main.tz", source),
        ("First.tz", recognizer),
        ("Second.tz", recognizer),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1004");
    analyze_modules(&[
        ("Main.tz", "match 42 with | First.Identity value -> value"),
        ("First.tz", recognizer),
        ("Second.tz", recognizer),
    ])
    .unwrap();
    tsuzuri::analyze_modules_with_std(
        &[("Main.tz", source), ("First.tz", recognizer)],
        &[("std/Maybe.tz", recognizer)],
    )
    .unwrap();
    let error = tsuzuri::analyze_modules_with_std(
        &[("Main.tz", "0"), ("First.tz", recognizer)],
        &[(
            "std/Maybe.tz",
            "def invoke :: i64\nfn invoke = match 42 with | Identity value -> value",
        )],
    )
    .unwrap_err();
    assert_eq!(error.code, "E1020");
}

#[test]
fn private_union_case_does_not_hide_active_pattern() {
    let std_files = [
        (
            "std/HashMap.tz",
            "private union Slots = Empty | B1 of i64 | B2 of i64 | B4 of i64 | B8 of i64",
        ),
        ("std/Maybe.tz", "union Maybe<'T> = None | Some of 'T"),
    ];
    let repro = "def (|Empty|Word|) :: ref string -> 'T = \\text ->\n    if text.length == 0 then Empty else Word text.length\n\ndef show :: ref string -> string = \\text ->\n    match text with\n    | Empty -> \"empty\"\n    | Word n -> $\"{n} characters\"\n    | _ -> \"?\"";
    let b1 = repro.replace("Empty", "B1");
    let partial_b1 = "def (|B1|_|) :: ref string -> Maybe<i64> = \\text ->\n    if text.length == 0 then Some 0 else None\n\ndef f :: ref string -> i64 = \\text ->\n    match text with\n    | B1 n -> n\n    | _ -> 1";
    let single_b1_lambda =
        "def (|B1|) :: i64 -> i64 = \\x -> x\ndef f :: i64 -> i64 = \\(B1 x) -> x";
    let single_b1_let =
        "def (|B1|) :: i64 -> i64 = \\x -> x\ndef f :: i64 = { let (B1 y) = 4i64; y }";
    let words = "def (|Empty|Word|) :: ref string -> 'T = \\text ->\n    if text.length == 0 then Empty else Word text.length";
    let uses_words = "def show :: ref string -> string = \\text ->\n    match text with\n    | Empty -> \"empty\"\n    | Word n -> $\"{n} characters\"\n    | _ -> \"?\"";
    let shapes = "private union Kind = Hollow | Solid of i64";
    let hollow = repro.replace("Empty", "Hollow");

    for modules in [
        vec![("Main.tz", repro)],
        vec![("Main.tz", b1.as_str())],
        vec![("Main.tz", partial_b1)],
        vec![("Main.tz", single_b1_lambda)],
        vec![("Main.tz", single_b1_let)],
        vec![("Words.tz", words), ("Main.tz", uses_words)],
        vec![("Shapes.tz", shapes), ("Main.tz", hollow.as_str())],
    ] {
        tsuzuri::analyze_modules_with_std(&modules, &std_files).unwrap_or_else(|error| {
            panic!("{}: {} at {:?}", error.code, error.message, error.span);
        });
    }

    let qualified = tsuzuri::analyze_modules_with_std(
        &[("Main.tz", "match 0 with | HashMap.Empty -> 1 | _ -> 0")],
        &std_files,
    )
    .unwrap_err();
    assert_eq!(qualified.code, "E1022", "{}", qualified.message);

    let no_active = tsuzuri::analyze_modules_with_std(
        &[(
            "Main.tz",
            "def f :: i64 -> i64 = \\n -> match n with | Empty -> 1 | _ -> 0",
        )],
        &std_files,
    )
    .unwrap_err();
    assert_eq!(no_active.code, "E1022", "{}", no_active.message);

    let public_collision = tsuzuri::analyze_modules_with_std(
        &[("Main.tz", repro.replace("Empty", "None").as_str())],
        &std_files,
    )
    .unwrap_err();
    assert_eq!(
        public_collision.code, "E1004",
        "{}",
        public_collision.message
    );
    assert!(
        public_collision
            .message
            .contains("qualify the case as 'Maybe.None'"),
        "{}",
        public_collision.message
    );

    let ambiguous = tsuzuri::analyze_modules_with_std(
        &[
            ("First.tz", "def (|Empty|) :: i64 -> i64 = \\x -> x"),
            ("Second.tz", "def (|Empty|) :: i64 -> i64 = \\x -> x"),
            ("Main.tz", "def f :: i64 -> i64 = \\(Empty x) -> x"),
        ],
        &std_files,
    )
    .unwrap_err();
    assert_eq!(ambiguous.code, "E1004", "{}", ambiguous.message);
}

#[test]
fn active_recognizers_are_typed_calls_with_ordered_patterns() {
    for source in [
        "def (|Even|_|) :: i64 -> bool\nfn (|Even|_|) n = n % 2 == 0\nmatch 42 with | Even -> 1 | _ -> 0",
        "def (|Divisible|_|) :: i64 -> i64 -> bool\nfn (|Divisible|_|) d n = n % d == 0\nmatch 42 with | Divisible (1 + 2) -> 1 | _ -> 0",
        "def (|Parts|) :: i64 -> (i64 * i64)\nfn (|Parts|) n = (n, n + 1)\nmatch 20 with | Parts (a, b) when a < b -> a + b | _ -> 0",
        "def (|Length|) :: &string -> i64\nfn (|Length|) s = s.length\nmatch \"abc\" with | Length 3 -> 42 | _ -> 0",
        "def (|Copy|) :: &string -> string\nfn (|Copy|) s = strdup s\nmatch \"abc\" with | Copy s when s.length == 9 -> s | Copy s -> s",
        "def (|Length|) :: &string -> i64\nfn (|Length|) s = s.length\nlet f = \\(Length n) -> n\nf \"abc\"",
        "def (|Even|_|) :: i64 -> bool\nfn (|Even|_|) n = n % 2 == 0\nlet f = \\Even -> 42\nf 2",
        "def (|Even|_|) :: i64 -> bool\nfn (|Even|_|) n = n % 2 == 0\nfor Even in [2, 4] do ()",
        "def (|Length|) :: &string -> i64\nfn (|Length|) s = s.length\nlet mut n = 0\nfor Length size in [\"a\", \"bc\"] do n = n + size\nn",
        "def positive :: i64 -> bool\nfn positive n = n > 0\ndef f :: i64 -> i64\nfn f n\n    | positive n -> 42\n    | otherwise -> 0\nf 1",
    ] {
        accepts(source);
    }
    rejects("def (|Even|_|) :: i64 -> i64\nfn (|Even|_|) n = n", "E1003");
    rejects(
        "def (|Bad|_|) :: &mut i64 -> bool\nfn (|Bad|_|) p = true\nlet mut n = 0\nmatch n with | Bad -> 1 | _ -> 0",
        "E1014",
    );
    rejects(
        "def (|Bad|_|) :: string -> bool\nfn (|Bad|_|) s = true\nmatch \"s\" with | Bad -> 1 | _ -> 0",
        "E1014",
    );
    rejects("match 1 with | Missing n -> n", "E1020");
    rejects(
        "def (|Copy|) :: &string -> string\nfn (|Copy|) s = strdup s\nmatch \"x\" with | Copy s -> &s",
        "E1013",
    );
    analyze_modules(&[
        (
            "Checks.tz",
            "def (|Even|_|) :: i64 -> bool\nfn (|Even|_|) n = n % 2 == 0",
        ),
        ("Main.tz", "match 42 with | Checks.Even -> 42 | _ -> 0"),
    ])
    .unwrap();
}

#[test]
fn builder_control_keywords_and_patterns_use_normal_checks() {
    analyze_modules(&[
        ("Flow.tc", include_str!("fixtures/computations/Flow.tc")),
        (
            "Main.tz",
            "Flow { for (x, y) in [(20, 22)] do { yield x + y } }",
        ),
    ])
    .unwrap_err();
    analyze_modules(&[
        ("Tuple.tc", "def For :: [i64 * i64] -> ((i64 * i64) -> i64) -> i64\nfn For values f = f values[0]\ndef Yield :: i64 -> i64\nfn Yield n = n"),
        ("Main.tz", "Tuple { for (x, y) in [(20, 22)] do { yield x + y } }"),
    ]).unwrap();
    for source in [
        "Flow { for x in [20, 22] do yield x }",
        "Flow {\n    for x in [20, 22] do\n        if x > 0 then\n            yield x\n        else yield 0\n}",
        "Flow { if true then yield 42 else yield 0 }",
        "Flow { if false then yield 0 elif true then yield 42 else yield 0 }",
        "Flow { while false do yield 42 }",
    ] {
        analyze_modules(&[
            ("Flow.tc", include_str!("fixtures/computations/Flow.tc")),
            ("Main.tz", source),
        ])
        .unwrap_or_else(|error| panic!("{source}: {}", error.message));
    }
}

#[test]
fn backslash_lambdas_preserve_currying_patterns_and_capture_rules() {
    for source in [
        "let increment = \\value -> value + 1\nincrement 41",
        "let f = \\x -> \\y -> \\z -> x + y + z\nf 2 3 4",
        "let f = \\x y -> x + y\nf 20 22",
        "let n = 20\nlet f = \\x -> x + n\nf 22",
        "let f = \\(x: i32) y -> x + y\nf 20 22",
        "let f = \\(g: i64 -> i64) x -> g x\nf (\\n -> n + 1) 41",
        "let text = \"owned\"\nlet f: &string -> i64 = \\(r: &string) -> r.length\nf (&text)",
        "let text = \"owned\"\nlet f: &string -> &string = \\R -> R\n(f (&text)).length",
        "let f = \\(x, y) -> x + y\nf (20, 22)",
        "let f = \\() -> 42\nf ()",
        "let f = \\[x; y] -> x + y\nf [20, 22]",
        "def apply :: ('a -> 'b) -> 'a -> 'b\nfn apply f x = f x\napply (\\x -> x + 1) 41",
        "let increment = \\value ->\n    let step = 1\n    value + step\nincrement 41",
        "let increment = \\mut value -> { value = value + 1; value }\nincrement 41",
        "def apply :: (i64 -> i64) -> i64\nfn apply transform = transform 41\napply \\value -> value + 1",
    ] {
        accepts(source);
    }
    rejects("let f = \\x x -> x\nf 1 2", "E1001");
    rejects("let mut x = 0\nlet f = \\_ -> x = 1\nf ()", "E1014");
}

#[test]
fn rejects_malformed_backslash_lambdas() {
    for source in [
        "\\",
        "\\ -> 42",
        "\\value",
        "\\value ->",
        "\\value -> \\ -> value",
    ] {
        assert_eq!(parser::parse(source).unwrap_err().code, "E0002", "{source}");
    }
}

#[test]
fn fx_is_an_identifier_not_a_lambda_keyword() {
    accepts("let fx = \\value -> value + 1\nfx 41");
    assert!(tsuzuri::analyze("let increment = fx value -> value + 1\nincrement 41").is_err());
}

#[test]
fn inline_definitions_share_types_currying_and_recursion() {
    for (split, inline) in [
        (
            "def add :: i64 -> i64 -> i64\nfn add left right = left + right\nadd 20 22",
            "def add :: i64 -> i64 -> i64 = \\left -> \\right -> left + right\nadd 20 22",
        ),
        (
            "def rec sum :: i64 -> i64 -> i64\nfn rec sum remaining total = if remaining == 0 then total else sum (remaining - 1) (total + remaining)\nsum 100 0",
            "def rec sum :: i64 -> i64 -> i64 = \\remaining total -> if remaining == 0 then total else sum (remaining - 1) (total + remaining)\nsum 100 0",
        ),
    ] {
        assert_eq!(accepts(split), accepts(inline));
    }
    for source in [
        "def add :: i64 -> i64 -> i64 = \\left -> \\right -> left + right\nadd 20 22",
        "def add :: i64 -> i64 -> i64 =\n  \\left -> \\right -> left + right\nlet add_twenty = add 20\nadd_twenty 22",
        "private def identity :: 'a -> 'a = \\value -> value\nexport def answer :: i64 = identity 42",
        "def rec even :: i64 -> bool = \\value -> if value == 0 then true else odd (value - 1)\nand odd :: i64 -> bool = \\value -> if value == 0 then false else even (value - 1)\nif even 42 then 42 else 0",
        "def (|Even|_|) :: i64 -> bool =\n  \\value -> value % 2 == 0\nmatch 42 with | Even -> 42 | _ -> 0",
        "def (|Parsed|_|) :: ref string -> Maybe<i64> = \\text -> Parse.parse text\nmatch \"42\" with | Parsed value -> value | _ -> 0",
        "def (|Length|) :: ref string -> i64 = \\text -> text.length\nmatch \"answer\" with | Length value -> value",
        "def (|Divisible|_|) :: i64 -> i64 -> bool = \\divisor -> \\value -> value % divisor == 0\nmatch 42 with | Divisible 3 -> 42 | _ -> 0",
        "def answer :: Maybe<i64> =\n    let! first = Some 20\n    let! second = Some 22\n    return first + second\nMaybe.get (answer())",
        "def first {r s} :: ref {r} string -> ref {s} string -> ref {r} string = \\left _right -> left\nlet left = \"kept\"\nlet right = \"other\"\n(first (ref left) (ref right)).length",
    ] {
        accepts(source);
    }
    for (source, code) in [
        ("def duplicate :: i64 = 1\nfn duplicate = 2", "E1001"),
        (
            "def duplicate :: i64 = 1\ndef duplicate :: i64 = 2",
            "E1001",
        ),
        ("def wrong :: i64 -> bool = \\value -> value", "E1003"),
        ("and orphan :: i64 -> i64 = \\value -> value", "E1019"),
        (
            "def repeated :: i64 -> i64 = \\value -> repeated value",
            "E1019",
        ),
        (
            "def rec even :: i64 -> bool = \\even -> \\value -> true",
            "E1006",
        ),
        (
            "def rec first :: i64 -> i64 = \\value -> value\nand second :: i64 -> i64",
            "E0002",
        ),
    ] {
        rejects(source, code);
    }
}

#[test]
fn recursion_is_explicit_including_mutual_and_function_values() {
    for source in [
        "def rec sum :: i64 -> i64 -> i64\nfn rec sum n acc = if n == 0 then acc else sum (n - 1) (acc + n)",
        "def rec even :: i64 -> bool\ndef and odd :: i64 -> bool\nfn rec even n = if n == 0 then true else odd (n - 1)\nand odd n = if n == 0 then false else even (n - 1)",
        "fn rec f(n: i64) -> i64 { if n == 0 { 0 } else { f(n - 1) } }",
        "def rec f :: i64 -> i64\nlet rec f = \\n -> if n == 0 then 0 else f (n - 1)",
        "def f :: i64 -> i64\nfn f x = g x\ndef g :: i64 -> i64\nfn g x = x",
    ] {
        accepts(source);
    }
    for source in [
        "def f :: i64 -> i64\nfn f x = f x",
        "fn f(x: i64) -> i64 { f(x) }",
        "def f :: i64 -> i64\nfn f x = { let self = f; self x }",
        "def f :: i64 -> i64\ndef g :: i64 -> i64\nfn f x = g x\nfn g x = f x",
        "def rec f :: i64 -> i64\nfn f x = x",
        "def f :: i64 -> i64\nfn rec f x = x",
        "def and f :: i64 -> i64\nand f x = x",
    ] {
        rejects(source, "E1019");
    }
    analyze_modules(&[
        (
            "A.tz",
            "def rec f :: i64 -> i64\nfn rec f n = if n == 0 then 0 else B.g (n - 1)",
        ),
        ("B.tz", "def rec g :: i64 -> i64\nfn rec g n = A.f n"),
    ])
    .unwrap();
}

#[test]
fn loops_and_guards_preserve_moves_loans_and_lifetimes() {
    accepts(
        "def consume :: string -> unit\nfn consume s = ()\nlet mut n = 0\nlet mut s = \"old\"\nwhile n < 3 do { consume s; s = \"new\"; n = n + 1; }\ns",
    );
    accepts("let mut n = 0\nwhile n < 3 do { let r = &n; let v = *r; n = v + 1; }\nn");
    accepts("let s = \"abc\"\nmatch s with | t when t.length == 3 -> t | _ -> \"none\"");
    rejects(
        "def consume :: string -> unit\nfn consume s = ()\nlet s = \"owned\"\nwhile true do consume s",
        "E1012",
    );
    rejects("let mut xs = [1, 2]\nfor x in xs do xs = [x]", "E1014");
    rejects(
        "def consume :: string -> bool\nfn consume s = true\nmatch \"owned\" with | s when consume s -> 1 | _ -> 0",
        "E1014",
    );
    rejects(
        "let mut n = 0il\nlet mut r = &n\nfor i = 1i32 to 3 do r = &i\n*r",
        "E1003",
    );
    rejects(
        "let mut n = 0i32\nlet mut r = &n\nfor i = 1 to 3 do r = &i\n*r",
        "E1013",
    );
    rejects("let r = match (1, 2) with | (x, _) -> &x\n*r", "E1013");
    rejects(
        "let xs = [\"a\"]\nmatch xs with | [x] -> x | _ -> \"b\"",
        "E1012",
    );
}

#[test]
fn control_lowering_is_direct_and_tail_calls_stay_loops() {
    let ir =
        accepts("def rec f :: i64 -> i64\nfn rec f n = match n with | 0 -> 42 | _ -> f (n - 1)");
    assert!(ir.contains("switch i64"));
    let body = ir
        .split("define internal fastcc i64 @tz.fn.Main.f(")
        .nth(1)
        .unwrap()
        .split("\n}")
        .next()
        .unwrap();
    assert!(!body.contains("call fastcc i64 @tz.fn.Main.f("));
    let ir =
        accepts("def f :: i64 -> i64\nfn f n = { let mut x = 0; while x < n do x = x + 1; x }");
    assert!(!ir.contains("@tz.alloc"));
    assert!(!ir.contains("call i64 %"));
    let ir = accepts(
        "def f :: &[|i64|] -> i64\nfn f xs = { let mut x = 0; for n in xs do x = x + n; x }",
    );
    assert!(!ir.contains("@tz.alloc"));
    assert!(ir.contains("phi ptr"));
}

#[test]
fn i128_match_avoids_switch_and_keeps_wide_lookup_table() {
    fn pick_body(ir: &str) -> &str {
        ir.split("\ndefine ")
            .find(|function| {
                function
                    .lines()
                    .next()
                    .is_some_and(|line| line.contains(" @tz.fn.Main.pick("))
            })
            .unwrap_or_else(|| panic!("missing @tz.fn.Main.pick in:\n{ir}"))
            .split("\n}")
            .next()
            .unwrap()
    }
    let unsigned_ir = accepts(
        "def pick :: i128u -> i64 -> i64 = \\value offset ->\n    match value with\n    | 0i128u -> offset + 1\n    | 1i128u -> offset + 2\n    | 2i128u -> offset + 3\n    | 3i128u -> offset + 4\n    | 4i128u -> offset + 5\n    | 5i128u -> offset + 6\n    | 6i128u -> offset + 7\n    | 7i128u -> offset + 8\n    | 100i128u -> offset + 9\n    | 101i128u -> offset + 10\n    | 102i128u -> offset + 11\n    | 103i128u -> offset + 12\n    | 104i128u -> offset + 13\n    | 105i128u -> offset + 14\n    | 106i128u -> offset + 15\n    | 107i128u -> offset + 16\n    | _ -> offset\n",
    );
    let unsigned_body = pick_body(&unsigned_ir);
    assert!(!unsigned_body.contains("switch i128"), "{unsigned_body}");
    assert!(unsigned_body.contains("icmp eq i128"), "{unsigned_body}");

    let signed_ir = accepts(
        "def pick :: i128 -> i64 -> i64 = \\value offset ->\n    match value with\n    | -8i128 -> offset + 1\n    | -7i128 -> offset + 2\n    | -6i128 -> offset + 3\n    | -5i128 -> offset + 4\n    | -4i128 -> offset + 5\n    | -3i128 -> offset + 6\n    | -2i128 -> offset + 7\n    | -1i128 -> offset + 8\n    | 100i128 -> offset + 9\n    | 101i128 -> offset + 10\n    | 102i128 -> offset + 11\n    | 103i128 -> offset + 12\n    | 104i128 -> offset + 13\n    | 105i128 -> offset + 14\n    | 106i128 -> offset + 15\n    | 107i128 -> offset + 16\n    | _ -> offset\n",
    );
    let signed_body = pick_body(&signed_ir);
    assert!(!signed_body.contains("switch i128"), "{signed_body}");
    assert!(signed_body.contains("icmp eq i128"), "{signed_body}");

    let i64_ir = accepts(
        "def pick :: i64 -> i64 -> i64 = \\value offset ->\n    match value with\n    | 0 -> offset + 1\n    | 1 -> offset + 2\n    | 2 -> offset + 3\n    | 3 -> offset + 4\n    | 4 -> offset + 5\n    | 5 -> offset + 6\n    | 6 -> offset + 7\n    | 7 -> offset + 8\n    | 100 -> offset + 9\n    | 101 -> offset + 10\n    | 102 -> offset + 11\n    | 103 -> offset + 12\n    | 104 -> offset + 13\n    | 105 -> offset + 14\n    | 106 -> offset + 15\n    | 107 -> offset + 16\n    | _ -> offset\n",
    );
    assert!(pick_body(&i64_ir).contains("switch i64"), "{i64_ir}");

    let table_ir = accepts(
        "def pick :: i128u -> i64 = \\value ->\n    match value with\n    | 0i128u -> 1\n    | 1i128u -> 2\n    | 2i128u -> 3\n    | 3i128u -> 4\n    | 4i128u -> 5\n    | 5i128u -> 6\n    | 6i128u -> 7\n    | 7i128u -> 8\n    | 8i128u -> 9\n    | 9i128u -> 10\n    | 10i128u -> 11\n    | 11i128u -> 12\n    | _ -> 0\n",
    );
    assert!(table_ir.contains("@tz.match.table."), "{table_ir}");
    assert!(!pick_body(&table_ir).contains("switch i128"), "{table_ir}");
}

#[test]
fn unroll_hint_goes_only_to_a_table_lookup_reduction_that_llvm_can_unroll() {
    // F16: LLVM reports a hint that it cannot honor (`loop not unrolled`), and it unrolls a hinted
    // loop before it tries to vectorize it.
    const HINT: &str = "llvm.loop.unroll.enable";
    const WEIGHT: &str = "def weight :: own i64 -> i64\nfn weight n = match n with | 0 -> 17 | 1 -> 3 | 2 -> 29 | 3 -> 7 | _ -> 13\n";
    let hinted = |body: &str| {
        accepts(&format!(
            "{WEIGHT}def f :: own i64 -> own i64 -> i64\nfn f n seed = {body}"
        ))
        .contains(HINT)
    };
    // A unit step over i64, a body of one basic block, one integer reduction, a `match` on an
    // integer behind the call or in the body.
    for body in [
        "{ let mut total = seed; for i in 0 ..< n do total = total + weight ((seed + i) & 3) * (i + 1); total }",
        "{ let mut total = seed; for i in 0 ..= n - 1 do total = Add.add total (weight (i & 3)); total }",
        "{ let mut total = seed; for i in n .. -1 ..= 0 do total = total ^ weight (i & 3); total }",
        "{ let mut total = seed; for i in 0 ..< n do total = total + (match i & 3 with | 0 -> 17 | 1 -> 3 | 2 -> 29 | _ -> 7); total }",
    ] {
        assert!(hinted(body), "{body}");
    }
    for (reason, body) in [
        // LLVM cannot unroll these: the trip count depends on the data, or the loop has a second exit.
        (
            "while",
            "{ let mut x = n; while x % 7 != 0 do x = x + weight (x & 3); x }",
        ),
        (
            "step",
            "{ let mut total = seed; for i in 0 .. 3 ..< n do total = total + weight (i & 3); total }",
        ),
        (
            "variable step",
            "{ let mut total = seed; for i in 0 .. seed ..< n do total = total + weight (i & 3); total }",
        ),
        (
            "trap in the body",
            "{ let mut total = seed; for i in 0 ..< n do total = total + weight (i & 3) / seed; total }",
        ),
        (
            "break",
            "{ let mut total = seed; for i in 0 ..< n do { if i == seed then break; total = total + weight (i & 3) }; total }",
        ),
        (
            "inner loop",
            "{ let mut total = seed; for i in 0 ..< n do for j in 0 .. 2 ..< 8 do total = total + weight ((i + j) & 3); total }",
        ),
        // A callee that can trap, or that is not known, can add an exit once LLVM inlines it.
        (
            "trap in the callee",
            "{ let mut total = seed; for i in 0 ..< n do total = total + weight (i & 3) + rem i seed; total }",
        ),
        (
            "builtin",
            "{ let mut total = seed; for i in 0 ..< n do total = total + weight (Int.min i 3); total }",
        ),
        // A pattern can call too: the recognizer divides.
        (
            "active recognizer",
            "{ let mut total = seed; for i in 0 ..< n do total = total + (match i with | Divisible seed -> 1 | _ -> 0); total }",
        ),
        // The vectorizer takes these, and does better than the unroller.
        (
            "arithmetic",
            "{ let mut total = 0; for i in 0 ..< n do total = total + ((i ^ seed) * 31 & 255); total }",
        ),
        (
            "arithmetic callee",
            "{ let mut total = 0; for i in 0 ..< n do total = total + mix i seed; total }",
        ),
        (
            "product",
            "{ let mut total = 1; for i in 0 ..< n do total = total * (seed + i); total }",
        ),
        // Not one integer reduction.
        (
            "mixer",
            "{ let mut i = 0; let mut state = 1; while i < n do { state = (state ^ (Bits.ushr state 13)) * 17; i = i + 1; }; state + seed }",
        ),
        (
            "two assignments",
            "{ let mut total = seed; let mut other = 0; for i in 0 ..< n do { total = total + weight (i & 3); other = other + 1 }; total + other }",
        ),
    ] {
        let source = format!(
            "{WEIGHT}def (|Divisible|_|) :: own i64 -> own i64 -> Maybe<unit>\nfn (|Divisible|_|) d n = if n % d == 0 then Some () else None\ndef rem :: own i64 -> own i64 -> i64\nfn rem x y = x % y\ndef mix :: own i64 -> own i64 -> i64\nfn mix x seed = (x ^ seed) * 31 & 255\ndef f :: own i64 -> own i64 -> i64\nfn f n seed = {body}"
        );
        assert!(!accepts(&source).contains(HINT), "{reason}");
    }
    // The driver withholds the hint where a report could not be silenced (`--lto thin`, bitcode, a profile).
    {
        let _scope = tsuzuri::llvm::NoUnrollHints::enter();
        assert!(!hinted(
            "{ let mut total = seed; for i in 0 ..< n do total = total + weight (i & 3); total }"
        ));
    }
    assert!(hinted(
        "{ let mut total = seed; for i in 0 ..< n do total = total + weight (i & 3); total }"
    ));
    // A narrow counter is lowered through an i64 counter and `llvm.assume`; LLVM does not always unroll it.
    assert!(!accepts(&format!(
        "{WEIGHT}def f :: own i32 -> i64\nfn f n = {{ let mut total = 0; for i in 0i32 ..< n do total = total + weight ((i as i64) & 3); total }}"
    ))
    .contains(HINT));
    // A self tail call is a loop without a trip count.
    assert!(!accepts(&format!(
        "{WEIGHT}def rec f :: own i64 -> own i64 -> i64\nfn rec f n acc = {{ let mut total = acc; total = total + weight (n & 3); if n % 7 == 0 then total else f (n + 3) total }}"
    ))
    .contains(HINT));
}

#[test]
fn control_syntax_has_bounded_depth() {
    for (prefix, suffix) in [
        ("while true do (", ")"),
        ("for x in 1..2 do (", ")"),
        ("if true then (", ") else ()"),
        ("\\x -> (", ")"),
        ("match 1 with | _ -> (", ")"),
    ] {
        assert!(parser::parse(&format!("{}(){}", prefix.repeat(200), suffix.repeat(200))).is_err());
    }

    assert!(
        parser::parse(&format!(
            "match 1 with | {}x{} -> 0",
            "(".repeat(200),
            ")".repeat(200)
        ))
        .is_err()
    );
}

#[test]
fn match_place_evaluation_is_not_duplicated_by_ownership() {
    accepts("let xs = [42]\nlet text = \"owned\"\nmatch xs[{ let moved = text; 0 }] with | n -> n");
    accepts("let text = \"a\"\nmatch text[0] with | 97i16u -> 42 | _ -> 0");
    accepts("let text = u8\"a\"\nmatch text[0] with | 97ubyte -> 42 | _ -> 0");
    accepts("let text = \"owned\"\nlet r = match &text with | r -> r\nr.length");
    accepts(
        "def f :: string -> i64 -> string\nfn f text n\n    | n > 0 -> text\n    | otherwise -> text\nf \"owned\" 1",
    );
    accepts("def id :: i64 -> i64\nfn id x = x\nmatch 1 with | _ -> id(1 | 2)");
    accepts("match 1 with | _ -> { let xs = [1 | 2]; xs[0 | 0] }");
    accepts(
        "def apply :: (i64 -> bool) -> bool\nfn apply f = f 1\nmatch 1 with | _ when apply(x -> x > 0) -> 42 | _ -> 0",
    );
}

#[test]
fn recursion_checks_include_class_methods_and_operators() {
    rejects(
        "class C<'a> { def f :: 'a -> i64 }\ninstance C<i64> { fn f n = C.f n }",
        "E1019",
    );
    rejects(
        "record R { x: i64 }\ninstance Add<R> { fn add x y = deref x + deref y }",
        "E1019",
    );
    accepts(
        "class C<'a> { def f :: 'a -> i64 }\ninstance C<i64> { fn rec f n = if n == 0 then 0 else C.f (n - 1) }\nC.f 4il",
    );
}

#[test]
fn b11_early_return_semantics_inference_boundaries_warnings_and_effects() {
    // 1. Nested loops, diverging bottom type unification, lambda inference, bare `return`, `const def`, and effects.
    let valid = r#"@no_alloc
@no_copy
@no_trap
@terminates
pure def scan_positive :: ref [i64] -> i64 = \xs ->
    for x in xs do
        if x > 10 then
            return x
    -1

def unit_early :: bool -> ref mut i64 -> unit = \skip out ->
    if skip then return
    deref out = 99

const def const_find :: [i64] -> i64 = \xs ->
    let mut i = 0
    while i < xs.length do
        if xs[i] == 42 then
            return i
        i += 1
    -1

const FOUND_AT: i64 = const_find [10, 42, 99]

def diverging_and_closures :: bool -> Maybe<string> -> i64 = \stop opt ->
    let inner = \n ->
        if n < 0 then return 100
        n * 2
    let text: string = if stop then return inner (-1) else "hello"
    let unpacked: string = match opt with
        | Maybe.Some s -> s
        | Maybe.None -> return text.length
    let fixed = Maybe.Some 7
    while let Maybe.Some v = fixed do
        return v + unpacked.length + FOUND_AT
    0

def rec tail_preserved :: i64 -> i64 -> i64 = \n acc ->
    if n < 0 then return -1
    if n == 0 then acc else tail_preserved (n - 1) (acc + n)

let mut sink = 0
unit_early true (ref mut sink)
tzroutine {
    if true then return
    ()
}
scan_positive [1, 20, 3] + diverging_and_closures false (Maybe.Some "ab") + tail_preserved 10 0 + sink
"#;
    let module = analyze(valid).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(module.warnings.is_empty(), "{:?}", module.warnings);
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    let tail_fn = ir
        .split("\n}\n")
        .find(|text| text.contains("@tz.fn.Main.tail_preserved("))
        .expect("tail_preserved emitted");
    assert!(tail_fn.contains("br label %loop"), "{tail_fn}");

    // 2. `@ensures` contract weaving routes early `return` through `$ensures`.
    let contracted_src = "def bounded :: i64 -> i64 = \\x ->\n    @ensures \\r -> r >= 0\n    if x < 0 then return -x\n    x\ndef main :: unit -> i32 = \\() -> bounded (-5) as i32\n";
    let checked_mod = tsuzuri::analyze_modules_with_contracts(
        &[("Main.tz", contracted_src)],
        tsuzuri::check::contracts::ContractMode::Check,
    )
    .unwrap();
    let checked_ir = llvm::emit(&checked_mod, llvm::Entry::Console).unwrap();
    let bounded_ir = checked_ir
        .split("\n}\n")
        .find(|text| text.contains("@tz.fn.Main.bounded("))
        .expect("bounded emitted");
    // Only 1 `ret i64` after `$ensures` check, because early `return -x` branches to the ensures join!
    assert_eq!(bounded_ir.matches("ret i64 ").count(), 1, "{bounded_ir}");
    assert!(bounded_ir.contains("builtin.$ensures"), "{bounded_ir}");

    // 3. Invalid `return` diagnostics (`E1023` outside function / across boundary, `E0002` for `return!`, `E1003` mismatch, `@no_alloc` on escaped literal).
    for (bad, code) in [
        ("return 1\n", "E1023"),
        ("let _x = return 1\n0\n", "E1023"),
        ("const C: i64 = return 1\n0\n", "E1026"),
        (
            "def f :: i64 -> Maybe<i64> = \\x -> Maybe { let y = (if x < 0 then return Maybe.None else 1); return y }\n0\n",
            "E1023",
        ),
        (
            "def f :: i64 -> i64 = \\x -> { let _r = try { if x < 0 then return 0; 1 } with | _ -> 2 finally (); 3 }\n0\n",
            "E1023",
        ),
        (
            "def f :: i64 -> i64 = \\x ->\n    @requires (return true)\n    x\n0\n",
            "E1023",
        ),
        (
            "def f :: i64 -> i64 = \\x ->\n    @ensures \\r -> (return r > 0)\n    x\n0\n",
            "E1023",
        ),
        ("def f :: i64 -> i64 = \\x -> (return! x)\n0\n", "E0002"),
        ("def f :: i64 -> i64 = \\_x -> return\n0\n", "E1003"),
        (
            "let f = \\x -> { if x < 0 then return \"bad\"; x + 1 }\nf 1\n",
            "E1003",
        ),
        (
            "@no_alloc\ndef leak_lit :: bool -> string = \\c ->\n    let _n = String.len (if c then return \"allocated\" else \"borrowed\")\n    \"\"\nleak_lit true\n",
            "E1031",
        ),
    ] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, code, "{bad}\n{}", err.message);
    }

    // 4. Unreachable statement warning (`W1003`) after `return`, and no false warning on `{ return; }`.
    let ok_semi = analyze("def f :: unit -> unit = \\() -> { return; }\nf ()\n").unwrap();
    assert!(ok_semi.warnings.is_empty(), "{:?}", ok_semi.warnings);
    for warn_src in [
        "def f :: i64 -> i64 = \\x ->\n    return x\n    x + 1\nf 1\n",
        "def f :: bool -> i64 = \\c ->\n    if c then return 1 else return 2\n    let dead = 3\n    dead\nf true\n",
    ] {
        let m = analyze(warn_src).unwrap();
        assert_eq!(m.warnings.len(), 1, "{warn_src}\n{:?}", m.warnings);
        assert_eq!(m.warnings[0].code, "W1003");
    }

    // GD39: bare `return` in `do!`/`Builder { ... }` bodies accepts all terminator positions,
    // keeps deeper-indented next-line operands, and rejects same-column next-line operands.
    let gd39_ok = r#"
def after_let :: i32 -> unit = \n ->
    if n < 10 then return
    let _k = n
    do! IO.pure ()
def after_do_bang :: i32 -> unit = \n ->
    if n < 10 then return
    do! IO.pure ()
def end_of_body :: unit -> unit = \() ->
    do! IO.pure ()
    return
def end_after_plain :: unit -> unit = \() ->
    Debug.print "x"
    return
def braced_semi :: i32 -> unit = \n -> { if n < 10 then return; do! IO.pure () }
def braced_block :: i32 -> unit = \n -> { if n < 10 then { return }; do! IO.pure () }
def match_bang_arm :: Maybe<i64> -> Maybe<unit> = \m ->
    match! m with
    | 0 -> return
    | _ -> ()
def io_builder_end :: unit -> IO<unit> = \() ->
    IO {
        do! IO.pure ()
        return
    }
def maybe_builder_end :: Maybe<unit> -> Maybe<unit> = \m ->
    let! _x = m
    return
def next :: i32 -> i32 = \n ->
    do! IO.pure ()
    return
        n + 1
"#;
    let gd39_mod = analyze(gd39_ok).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let next_report = tsuzuri::driver::run_tests(
        &analyze(&format!(
            "{gd39_ok}\ntest \"next\" = assert (next 1 == 2)\n"
        ))
        .unwrap(),
        &tsuzuri::driver::TestOptions::default(),
    )
    .unwrap();
    assert!(next_report.results[0].failure.is_none());
    let _ = gd39_mod;

    // GD39: same-column operand after newline is treated as bare `return` (`E0002` or `E1003`).
    let same_col =
        analyze("def f :: i32 -> i32 = \\n ->\n    do! IO.pure ()\n    return\n    n + 1\n")
            .expect_err("same-column next-line operand after bare return must fail");
    assert_eq!(same_col.code, "E0002", "{}", same_col.message);

    // GD39: `B` at the start of an interpolation hole works, and formatting `{ B}` produces valid `{B}`.
    let interp_ok = "const B: i64 = 7\ndef main :: unit -> i32 = \\() ->\n    do! IO.puts $\"offset {B} {B:>4} {B + 1}\"\n    let _u = u8$\"offset {B}\"\n    0\n";
    analyze(interp_ok).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let formatted = tsuzuri::formatter::format_source(
        "Main.tz",
        "const B: i64 = 7\nlet s = $\"offset { B}\"\ns\n",
        tsuzuri::syntax::SourceKind::Code,
    )
    .unwrap();
    assert!(
        formatted.formatted.contains("{B}"),
        "{}",
        formatted.formatted
    );
    analyze(&formatted.formatted).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}

#[test]
fn gd49_brace_first_indented_bodies_and_deeper_inline_continuations() {
    use tsuzuri::driver::{TestOptions, run_tests};

    let main_src = r#"
def double :: i64 -> i64 = \n -> n * 2
def looped :: unit -> i64 = \() ->
    let mut x = 0
    for _i in 0 ..< 3 do
        { x = x + 1 }
        x = x + 10
    x
def branch :: bool -> i64 = \c ->
    let mut x = 0
    if c then
        { x = x + 1 }
        x = x + 10
    x
def branch_else :: bool -> i64 = \c ->
    let mut x = 0
    if c then
        { x = x + 1 }
        x = x + 10
    else
        { x = x + 2 }
        x = x + 20
    x
def let_else_case :: Maybe<i64> -> i64 = \m ->
    let Some v = m else
        { Debug.print "miss" }
        return 9
    v
def try_case :: unit -> i64 = \() ->
    let r = try
        { () }
        2
    with
    | e -> e
    match r with
    | Result.Ok v -> v
    | Result.Error _ -> 3
def lam_case :: i64 -> i64 = \n ->
    let f = \k ->
        { let _ = k; () }
        k + 1
    f n
def pick :: Maybe<i64> -> i64 = \m ->
    match m with
    | None -> 100
    | Some n ->
        { n + 1 } |> double
def do_loop :: unit -> IO<i64> = \() ->
    let mut sum = 0i64
    for i in 1 ..= 3 do
        { sum = sum + i }
        do! IO.pure ()
    return sum
def do_then :: bool -> IO<i64> = \c ->
    if c then
        { () }
        return 7
    else
        return 0
def braced_c_style :: unit -> i64 = \() ->
    let mut x = 0
    for _i in 0 ..< 3 do
    {
        x = x + 1
    }
    x = x + 10
    x
def piped_if :: bool -> i64 = \c ->
    if c then
        { 1 }
    else
        { 2 }
    |> double
def semicolons :: Maybe<i64> -> i64 = \m -> {
    let y = match m with
        | None -> 0
        | Some n ->
            { n + 1 };
    y
}
def semi_loop :: unit -> i64 = \() -> {
    let mut x = 0;
    for _i in 0 ..< 3 do
        { x = x + 1 };
    x
}
def rec_group :: i64 -> i64 = \n ->
    let rec f = \x -> if x <= 0 then 0 else g (x - 1)
        and g = \x -> if x <= 0 then 1 else f (x - 1)
    f n
test "gd49" =
    assert (looped () == 33)
    assert (branch false == 0)
    assert (branch_else true == 11 && branch_else false == 22)
    assert (let_else_case None == 9 && let_else_case (Some 4) == 4)
    assert (try_case () == 2)
    assert (lam_case 5 == 6)
    assert (pick None == 100 && pick (Some 4) == 10)
    let! s = do_loop ()
    let! t = do_then true
    assert (s == 6 && t == 7)
    assert (braced_c_style () == 13 && piped_if true == 2 && piped_if false == 4)
    assert (semicolons (Some 3) == 4 && semi_loop () == 3 && rec_group 3 == 1)
"#;
    let module = analyze(main_src).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let report = run_tests(&module, &TestOptions::default()).unwrap();
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0].failure
    );

    for bad in [
        "def looped :: unit -> i64 = \\() ->\n    let mut x = 0\n    for _i in 0 ..< 3 do x = x + 1\n                         x = x + 10\n    x\n",
        "def branch :: bool -> i64 = \\c ->\n    let mut x = 0\n    if c then x = x + 1\n              x = x + 10\n    x\n",
        "def branch_fmt :: bool -> i64 = \\c ->\n    let mut x = 0\n    if c then x = x + 1\n        x = x + 10\n    x\n",
    ] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, "E0002", "{bad}\n{}", err.message);
    }
}

#[test]
fn gd51_multiline_application_and_let_block_layouts() {
    use tsuzuri::driver::{TestOptions, run_tests};
    let main_src = r#"
def volume :: i64 -> i64 -> i64 -> i64 = \w h d -> w * h * d
def call_a :: unit -> i64 = \() ->
    (volume
        2
        3
        4)
def call_a_partial :: unit -> i64 = \() ->
    (volume 2
        3
        4)
def call_a_paren_arg :: unit -> i64 = \() ->
    (volume
        2
        (3)
        4)
def scaled :: i64 -> i64 = \n ->
    let y =
        let z = n + 1
        z * 10
    y + 2
def scaled_mut :: i64 -> i64 = \n ->
    let mut y =
        let z = n + 1
        z * 10
    y =
        let z = y + 1
        z + 1
    y +=
        let z = 2
        z * 3
    y
def scaled_bang :: i64 -> Maybe<i64> = \n ->
    Maybe {
        let! y =
            let z = n + 1
            Some (z * 10)
        return y + 2
    }
def scaled_else :: Maybe<i64> -> i64 = \m ->
    let Some y =
        let z = m
        z
    else
        return 0
    y + 2
def scaled_where :: i64 -> i64 = \n ->
    | otherwise -> y + 2
    where
        y =
            let z = n + 1
            z * 10
def scaled_braced :: i64 -> i64 = \n -> {
    let y =
        let z = n + 1
        z * 10;
    y + 2
}
def lambda_rhs :: i64 -> i64 = \n ->
    let rec down =
        \k -> if k <= 0 then 0 else down (k - 1)
    let id =
        \x -> x
    down n + id 4
def same_column :: i64 -> i64 = \n ->
    let y =
    n * 10
    y + 2
def piped :: i64 -> i64 = \n ->
    let y =
        { let z = n; z * 10 }
      |> Int.max 3
    y + 2
def star_amp_semi :: unit -> (i64 * i64 * i64) = \() ->
    let a = 6i64
    let b = 3i64
    let v = (a
        *b)
    let w = (a
        &b)
    let z =
        a * 10;
    (v, w, z)
def braced_two :: unit -> i64 = \() -> {
    volume 2
    3
    4
}
test "gd51" =
    assert (call_a () == 24 && call_a_partial () == 24 && call_a_paren_arg () == 24)
    assert (scaled 4 == 52 && scaled_mut 4 == 58)
    assert (scaled_bang 4 == Some 52 && scaled_else (Some 50) == 52 && scaled_else None == 0)
    assert (scaled_where 4 == 52 && scaled_braced 4 == 52)
    assert (lambda_rhs 3 == 4 && same_column 4 == 42 && piped 4 == 42)
    assert (star_amp_semi () == (18, 2, 60) && braced_two () == 4)
"#;
    let module = analyze(main_src).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let report = run_tests(&module, &TestOptions::default()).unwrap();
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0].failure
    );

    // Top-level `let y =` indented block.
    let top_level = "let y =\n    let z = 4 + 1\n    z * 10\ny + 2\n";
    analyze(top_level).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));

    // Lambda bodies inside parentheses keep newline statement boundaries.
    let lambda_two = "def note :: i64 -> unit = \\_ -> ()\nlet f = (\\x ->\n    note x\n    note (x + 1))\nf 1\n";
    analyze(lambda_two).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));

    // Rejections specified by GD51 (D1 and post-body boundary and ref operand).
    for (bad, col_text) in [
        ("let f = (\\x -> x + 1\n    5)\n", "5"),
        ("let xs = [1\n    2]\n", "2"),
        (
            "def total :: ref [i64] -> i64 -> i64 = \\xs n -> xs.length + n\nlet xs = [1]\n(total\n    ref xs\n    2)\n",
            "2",
        ),
    ] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, "E0002", "{bad}\n{}", err.message);
        let snippet = &bad[err.span.start..err.span.end];
        assert_eq!(snippet, col_text, "{bad}\n{snippet:?}\n{}", err.message);
    }
}

#[test]
fn ga80_dual_pattern_and_expression_arguments() {
    let repro_1a = r#"
def g :: ((i64 * i64) * bool) -> i64 = \value ->
    match value with
    | ((_, -1), _) -> 1
    | _ -> 0
"#;
    let repro_1b = r#"
union Wrap = Empty | Full of i64
def payload_tuple :: (Maybe<(i64 * i64)> * bool) -> i64 = \value -> match value with | (Maybe.Some (1, -1), true) -> 1 | _ -> 0
def nested_first :: ((i64 * i64) * bool) -> i64 = \value -> match value with | ((-1, _), _) -> 1 | _ -> 0
def nested_float :: ((i64 * f64) * bool) -> i64 = \value -> match value with | ((_, -1.5), _) -> 1 | _ -> 0
def nested_suffix :: ((i64 * i8) * bool) -> i64 = \value -> match value with | ((_, -1i8), _) -> 1 | _ -> 0
def case_in_tuple :: (Wrap * bool) -> i64 = \value -> match value with | (Full -1, _) -> 1 | _ -> 0
def case_paren_in_tuple :: (Wrap * bool) -> i64 = \value -> match value with | (Full (-1), _) -> 1 | _ -> 0
def nested_or :: (i64 * bool) -> i64 = \value -> match value with | ((1 | -1), _) -> 1 | _ -> 0
def nested_as :: ((i64 * i64) * bool) -> i64 = \value -> match value with | ((_, -1) as _pair, _) -> 1 | _ -> 0
def nested_second :: (bool * ((i64 * i64) * bool)) -> i64 = \value -> match value with | (_, ((_, -1), _)) -> 1 | _ -> 0
def in_array :: [((i64 * i64) * bool)] -> i64 = \values -> match values with | [((_, -1), _)] -> 1 | _ -> 0
def in_payload :: Maybe<((i64 * i64) * bool)> -> i64 = \value -> match value with | Maybe.Some ((_, -1), true) -> 1 | _ -> 0
def function_guard :: ((i64 * i64) * bool) -> i64 = \value ->
    | ((_, -1), _) -> 1
    | _ -> 0
def match_lambda :: ((i64 * i64) * bool) -> i64 = \match
    | ((_, -1), _) -> 1
    | _ -> 0
def if_let :: ((i64 * i64) * bool) -> i64 = \value -> if let ((_, -1), _) = value then 1 else 0
def let_else :: ((i64 * i64) * bool) -> i64 = \value ->
    let ((n, -1), _) = value else return 0
    n - 6
def while_let :: ((i64 * i64) * bool) -> i64 = \value ->
    let mut count = 0
    while let ((_, -1), _) = value when count < 1 do
        count = count + 1
    count
"#;
    let repro_2a = r#"
def g :: i64 -> i64 = \value ->
    match value with
    | (1 | -1) -> 1
    | _ -> 0
"#;
    let repro_2b = r#"
union Wrap = Empty | Full of i64
def (|Wrapped|_|) :: i64 -> Maybe<Wrap> = \n -> if n == 0 then Maybe.None else Maybe.Some (Full n)
def (|Halved|_|) :: i64 -> Maybe<(i64 * i64)> = \n -> if n % 2 == 0 then Maybe.Some (n / 2, -1) else Maybe.None
def group_case :: Wrap -> i64 = \value -> match value with | (Full -1) -> 1 | _ -> 0
def group_case_paren :: Wrap -> i64 = \value -> match value with | (Full (-1)) -> 1 | _ -> 0
def group_payload :: Maybe<(i64 * i64)> -> i64 = \value -> match value with | (Maybe.Some (1, -1)) -> 1 | _ -> 0
def group_or_both :: i64 -> i64 = \value -> match value with | (-2 | -1) -> 1 | _ -> 0
def group_and :: i64 -> i64 = \value -> match value with | (n & -1) -> n + 2 | _ -> 0
def payload_case :: Maybe<Wrap> -> i64 = \value -> match value with | Maybe.Some (Full -1) -> 1 | _ -> 0
def payload_case_paren :: Maybe<Wrap> -> i64 = \value -> match value with | Maybe.Some (Full (-1)) -> 1 | _ -> 0
def payload_or :: Maybe<i64> -> i64 = \value -> match value with | Maybe.Some (1 | -1) -> 1 | _ -> 0
def recognizer_result_case :: i64 -> i64 = \value -> match value with | Wrapped (Full -1) -> 1 | _ -> 0
def recognizer_result_tuple :: i64 -> i64 = \value -> match value with | Halved ((_, -1)) -> 1 | _ -> 0
def function_guard :: i64 -> i64 = \value ->
    | (1 | -1) -> 1
    | _ -> 0
"#;
    let annotated = r#"
def generic :: (Maybe<i64> * bool) -> i64 = \value -> match value with | ((_x: Maybe<i64>), _) -> 1
def product :: ((i64 * i64) * bool) -> i64 = \value -> match value with | ((_x: (i64 * i64)), _) -> 1
"#;
    let preserved = r#"
const MAX: i64 = 4
def (|Divisible|_|) :: i64 -> i64 -> bool = \divisor n -> n % divisor == 0
def (|Between|_|) :: i64 -> i64 -> i64 -> bool = \lo hi n -> lo <= n && n <= hi
def (|Within|_|) :: (i64 * i64) -> i64 -> bool = \bounds n ->
    match bounds with
    | (lo, hi) -> lo <= n && n <= hi
def (|Sums|_|) :: Maybe<(i64 * i64)> -> i64 -> bool = \key n ->
    match key with
    | Maybe.Some (a, b) -> a + b == n
    | Maybe.None -> false
def plus :: i64 -> i64 -> i64 = \divisor value -> match value with | Divisible (divisor + 1) -> 1 | _ -> 0
def minus :: i64 -> i64 -> i64 = \divisor value -> match value with | Divisible (divisor - 1) -> 1 | _ -> 0
def negative :: i64 -> i64 = \value -> match value with | Divisible (-1) -> 1 | _ -> 0
def negative_plus :: i64 -> i64 -> i64 = \n value -> match value with | Divisible (-1 + n) -> 1 | _ -> 0
def two_arguments :: i64 -> i64 -> i64 -> i64 = \lo hi value -> match value with | Between (lo - 1) (hi + 1) -> 1 | _ -> 0
def constant :: i64 -> i64 = \value -> match value with | Divisible (MAX - 1) -> 1 | _ -> 0
def constant_tight :: i64 -> i64 = \value -> match value with | Divisible (MAX -1) -> 1 | _ -> 0
def bit_or :: i64 -> i64 = \value -> match value with | Divisible (1 | -1) -> 1 | _ -> 0
def constructor :: i64 -> i64 = \value -> match value with | Sums (Maybe.Some (1, -1)) -> 1 | _ -> 0
def tuple_element :: i64 -> i64 -> i64 = \lo value -> match value with | Within (lo, (MAX - 1)) -> 1 | _ -> 0
def nested_tuple :: i64 -> i64 -> i64 = \lo value -> match value with | Within ((lo, -1)) -> 1 | _ -> 0
"#;
    let extra_forms = r#"
record P { dx: i64 }
record Cfg { divisor: i64 }
def twice :: i64 -> i64 = \x -> x * 2
def (|Divisible|_|) :: i64 -> i64 -> bool = \d n -> n % d == 0
def (|Quot|_|) :: i64 -> i64 -> Maybe<i64> = \d n -> if n % d == 0 then Some (n / d) else None
def (|Two|_|) :: (i64 * i64) -> i64 -> bool = \bounds n ->
    match bounds with
    | (a, b) -> a + b == n
def (|Near|_|) :: Maybe<i64> -> i64 -> bool = \m n ->
    match m with
    | Some k -> n == k
    | None -> false
def (|InSet|_|) :: ref [i64] -> i64 -> bool = \set value -> Array.contains value set
def (|By|_|) :: ref Cfg -> i64 -> bool = \cfg value -> value % cfg.divisor == 0
def check_all :: i64 -> ref [i64] -> i64 -> i64 = \k xs value ->
    match value with
    | Divisible (twice 2) -> 1
    | Divisible (xs[0]) -> 2
    | Divisible (k ** 2) -> 3
    | Divisible (k <<< 1) -> 4
    | Divisible (k |> twice) -> 5
    | Divisible (match k with | 2 -> 4 | _ -> 3) -> 6
    | Two (k + 1, 2) -> 7
    | Two (twice k, 9) -> 8
    | Divisible (k | 3) -> 9
    | Divisible (k as i64) -> 10
    | Near (Some k) -> 11
    | Near (Some 3) -> 12
    | Divisible (Int.max 2 3) -> 13
    | Divisible (24 >>> k) -> 14
    | Divisible (k ^^^ 1) -> 15
    | Divisible (k ||| 1) -> 16
    | Divisible (k &&& 6) -> 17
    | Divisible (~~~k) -> 18
    | InSet [1, 2] | InSet [3, 4] -> 19
    | InSet [5, 6] & n when n > 5 -> 20
    | By Cfg { divisor: 7 } as _whole -> 21
    | _ -> 0
def check_shorthand :: i64 -> i64 -> i64 = \divisor n ->
    match n with
    | By Cfg { divisor } -> 1
    | _ -> 0
def check_if_let :: i64 -> i64 = \n -> if let InSet [12, 13] = n then 1 else 0
def check_guard :: i64 -> i64 = \n ->
    | InSet [12, 13] -> 1
    | _ -> 0
def check_pat_forms :: i64 -> (i64 * i64) -> Maybe<P> -> i64 = \k pair mp ->
    match (pair, mp) with
    | ((Divisible (k + 1), 0), _) -> 1
    | ((Quot k q, _), _) -> q
    | (_, Some (P { dx = -1 })) -> 2
    | _ -> 0
"#;
    for source in [repro_1a, repro_1b, repro_2a, repro_2b, annotated] {
        accepts(source);
    }
    let extra_module = analyze_with_edition(extra_forms, Edition::LATEST).unwrap_or_else(|error| {
        panic!(
            "{extra_forms}\n{}: {} at {:?}",
            error.code, error.message, error.span
        )
    });
    let ir = llvm::emit(&extra_module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&extra_module, llvm::Entry::Library).unwrap());
    llvm::emit_target(&extra_module, llvm::Entry::Library, true).unwrap();
    let module = analyze(preserved).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(
        module.warnings.is_empty(),
        "unexpected warnings: {:?}",
        module.warnings
    );

    // 60-deep nested `((((_, -1), _), _), _)` must parse linearly without exponential blowup.
    let mut pat = String::from("(_, -1)");
    for _ in 0..59 {
        pat = format!("({pat}, _)");
    }
    let mut ty = String::from("(i64 * i64)");
    for _ in 0..59 {
        ty = format!("({ty} * i64)");
    }
    let deep = format!(
        "def deep :: {ty} -> i64 = \\value ->\n    match value with\n    | {pat} -> 1\n    | _ -> 0\n"
    );
    accepts(&deep);

    rejects(
        "def g :: i64 -> i64 = \\value ->\n    match value with\n    | (value + 1) -> 1\n    | _ -> 0\n",
        "E1020",
    );
    rejects(
        "def g :: Maybe<i64> -> i64 = \\m ->\n    match m with\n    | Some (1 + 2) -> 1\n    | _ -> 0\n",
        "E1020",
    );
    for bad in [
        "def (|InSet|_|) :: ref [i64] -> i64 -> bool = \\s v -> Array.contains v s\ndef f :: i64 -> i64 = \\n -> match n with | InSet [1, _] -> 1 | _ -> 0",
        "def (|InSet|_|) :: ref [i64] -> i64 -> bool = \\s v -> Array.contains v s\ndef f :: i64 -> i64 = \\n -> match n with | InSet [1, ..rest] -> 1 | _ -> 0",
        "def (|InSet|_|) :: ref [i64] -> i64 -> bool = \\s v -> Array.contains v s\ndef f :: i64 -> i64 = \\n -> match n with | InSet [12; 13] -> 1 | _ -> 0",
        "record Cfg { divisor: i64 }\ndef (|By|_|) :: ref Cfg -> i64 -> bool = \\c v -> v % c.divisor == 0\ndef f :: i64 -> i64 = \\n -> match n with | By Cfg { divisor = 4 } -> 1 | _ -> 0",
        "def f :: Maybe<[i64]> -> i64 -> i64 = \\m k -> match m with | Some [k + 1] -> 1 | _ -> 0",
    ] {
        assert!(analyze(bad).is_err(), "expected error for:\n{bad}");
    }
}

#[test]
fn ga80_recognizer_expression_args_do_not_collide_with_and_bang_bindings() {
    use tsuzuri::driver::{TestOptions, run_tests};
    let ok = r#"
def (|Offset|) :: ref [i64] -> i64 -> i64 = \a n -> a[0] + a[1] + n
def (|Has|_|) :: ref [i64] -> i64 -> bool = \a n -> a[0] + a[1] == n
def (|Only|_|) :: ref [i64] -> i64 -> Maybe<unit> = \a n ->
    if a[0] + a[1] == n then Some () else None
def run_ok :: unit -> Maybe<i64> = \() ->
    let bias = 10
    let! Offset [bias, 20] x = Some 1
    and! bias = Some 2
    return x + bias
def run_bool_partial :: unit -> Maybe<i64> = \() ->
    let bias = 10
    let! Has ([bias, -20]) = Some (-18)
    and! bias = Some 2
    return bias
def run_unit_partial :: unit -> Maybe<i64> = \() ->
    let bias = 10
    let! Only ([bias, -20]) = Some (-18)
    and! bias = Some 2
    return bias
test "ga80_and_bang" =
    assert (run_ok () == Some 25)
    assert (run_bool_partial () == Some 2)
    assert (run_unit_partial () == Some 2)
"#;
    let module = analyze(ok).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let report = run_tests(&module, &TestOptions::default()).unwrap();
    assert!(
        report.results[0].failure.is_none(),
        "{:?}\n{}",
        report.results[0].failure,
        report.results[0].output
    );
    let dup = "\
def (|Offset|) :: ref [i64] -> i64 -> i64 = \\a n -> a[0] + a[1] + n
def run_bad :: unit -> Maybe<i64> = \\() ->
    let bias = 10
    let! Offset [bias, 20] x = Some 1
    and! x = Some 2
    return x
";
    let err = analyze(dup).expect_err("duplicate payload binding must fail");
    assert_eq!(err.code, "E1001", "{}", err.message);
    assert!(
        err.message.contains("duplicate and! binding name"),
        "{}",
        err.message
    );
    let dup_simple = "\
def run_bad :: unit -> Maybe<i64> = \\() ->
    let! x = Some 1
    and! x = Some 2
    return x
";
    let err = analyze(dup_simple).expect_err("duplicate simple and! binding must fail");
    assert_eq!(err.code, "E1001", "{}", err.message);
    assert!(
        err.message.contains("duplicate and! binding name"),
        "{}",
        err.message
    );
}

#[test]
fn gc27_function_guard_conditions_and_patterns() {
    use tsuzuri::driver::{TestOptions, run_tests};

    let source = r#"
record State { ready: bool, busy: bool }
record Outer { inner: State }

def is_big :: i64 -> bool = \n -> n > 10
def Big :: bool -> bool = \b -> b
def yes :: unit -> bool = \() -> true
def (|Flag|_|) :: bool -> i64 -> bool = \flag _ -> flag
def (|Above|_|) :: ref i64 -> i64 -> bool = \limit n -> n > deref limit
def (|Divisible|_|) :: i64 -> i64 -> bool = \d n -> n % d == 0

def kind_guard :: string -> string = \word ->
    | String.has_pfx "--" word -> "option"
    | otherwise -> "word"
def kind_when :: string -> string = \word ->
    | _ when String.has_pfx "--" word -> "option"
    | otherwise -> "word"

def mod_call_guard :: i64 -> i64 = \n ->
    | Main.is_big n -> 1
    | otherwise -> 0
def mod_call_when :: i64 -> i64 = \n ->
    | _ when Main.is_big n -> 1
    | otherwise -> 0

def char_guard :: char -> i64 = \c ->
    | Char.is_digit c -> 1
    | otherwise -> 0
def char_when :: char -> i64 = \c ->
    | _ when Char.is_digit c -> 1
    | otherwise -> 0

def contains_guard :: ref [i64] -> i64 = \xs ->
    | Array.contains 3 xs -> 1
    | otherwise -> 0
def contains_when :: ref [i64] -> i64 = \xs ->
    | _ when Array.contains 3 xs -> 1
    | otherwise -> 0

def maybe_guard :: Maybe<i64> -> i64 = \m ->
    | Maybe.is_some m -> 1
    | otherwise -> 0
def maybe_when :: Maybe<i64> -> i64 = \m ->
    | _ when Maybe.is_some m -> 1
    | otherwise -> 0

def index_guard :: ref [bool] -> i64 = \bs ->
    | bs[0] -> 1
    | otherwise -> 0
def index_when :: ref [bool] -> i64 = \bs ->
    | _ when bs[0] -> 1
    | otherwise -> 0

def pipe_guard :: i64 -> i64 = \n ->
    | n |> is_big -> 1
    | otherwise -> 0
def pipe_when :: i64 -> i64 = \n ->
    | _ when n |> is_big -> 1
    | otherwise -> 0

def field_guard :: State -> i64 = \s ->
    | s.ready -> 1
    | otherwise -> 0
def field_when :: State -> i64 = \s ->
    | _ when s.ready -> 1
    | otherwise -> 0

def paren_field_guard :: State -> i64 = \s ->
    | (s.ready) -> 1
    | otherwise -> 0
def paren_field_when :: State -> i64 = \s ->
    | _ when (s.ready) -> 1
    | otherwise -> 0

def nested_field_guard :: Outer -> i64 = \o ->
    | o.inner.ready -> 1
    | otherwise -> 0
def nested_field_when :: Outer -> i64 = \o ->
    | _ when o.inner.ready -> 1
    | otherwise -> 0

def field_and_when :: State -> i64 -> i64 = \s n ->
    | s.ready when n > 3 -> 1
    | otherwise -> 0

def paren_call_guard :: i64 -> i64 = \n ->
    | (is_big n) -> 1
    | otherwise -> 0
def paren_call_when :: i64 -> i64 = \n ->
    | _ when (is_big n) -> 1
    | otherwise -> 0

def paren_mod_guard :: i64 -> i64 = \n ->
    | (Main.is_big n) -> 1
    | otherwise -> 0
def paren_mod_when :: i64 -> i64 = \n ->
    | _ when (Main.is_big n) -> 1
    | otherwise -> 0

def if_guard :: State -> i64 = \s ->
    | if s.ready then true else false -> 1
    | otherwise -> 0
def if_when :: State -> i64 = \s ->
    | _ when if s.ready then true else false -> 1
    | otherwise -> 0

def match_guard :: i64 -> i64 = \n ->
    | (match n with | 0 -> true | _ -> false) -> 1
    | otherwise -> 0
def match_when :: i64 -> i64 = \n ->
    | _ when (match n with | 0 -> true | _ -> false) -> 1
    | otherwise -> 0

def active_gt :: i64 -> i64 -> i64 = \k -> \n ->
    | Flag (k > 3) -> 1
    | otherwise -> 0

def active_ref :: i64 -> i64 -> i64 = \limit -> \n ->
    | Above (ref limit) -> 1
    | otherwise -> 0

def annotated_pat :: Maybe<i64> -> i64 = \m ->
    | (x: Maybe<i64>) -> Maybe.or 0 x

def kept_conditions :: i64 -> State -> Maybe<i64> -> ref [i64] -> bool -> i64 = \n s m xs b ->
    | is_big n -> 1
    | n > 3 when b -> 2
    | (n > 3) -> 3
    | s.ready && s.busy -> 4
    | s.ready == true -> 5
    | not s.ready -> 6
    | !s.ready -> 7
    | yes () -> 8
    | Some 1 == m -> 9
    | xs.length == 0 -> 10
    | (n & 1) == 0 -> 11
    | otherwise -> 0

def kept_patterns :: i64 -> i64 -> i64 = \k -> \n ->
    | 0 -> 0
    | Divisible (k + 1) -> 1
    | value when value < 0 -> -1
    | otherwise -> 2

def kept_union :: (i64 | bool) -> i64 = \v ->
    | :? i64 as n -> n
    | otherwise -> 0

def big_when :: i64 -> i64 = \n ->
    | _ when Big (n > 3) -> 1
    | otherwise -> 0

test "gc27 guard conditions match when" =
    assert (kind_guard "--help" == "option" && kind_guard "--help" == kind_when "--help")
    assert (kind_guard "abc" == "word" && kind_guard "abc" == kind_when "abc")
    assert (mod_call_guard 20 == mod_call_when 20 && mod_call_guard 5 == mod_call_when 5)
    assert (char_guard '9' == char_when '9' && char_guard 'a' == char_when 'a')
    let xs = [1, 3, 5]
    let ys = [1, 2, 5]
    assert (contains_guard (ref xs) == contains_when (ref xs) && contains_guard (ref ys) == contains_when (ref ys))
    assert (maybe_guard (Some 1) == maybe_when (Some 1) && maybe_guard None == maybe_when None)
    let bt = [true]
    let bf = [false]
    assert (index_guard (ref bt) == index_when (ref bt) && index_guard (ref bf) == index_when (ref bf))
    assert (pipe_guard 20 == pipe_when 20 && pipe_guard 5 == pipe_when 5)
    let sr = State { ready: true, busy: false }
    let sn = State { ready: false, busy: false }
    assert (field_guard sr == field_when sr && field_guard sn == field_when sn)
    assert (paren_field_guard sr == paren_field_when sr && paren_field_guard sn == paren_field_when sn)
    let ot = Outer { inner: sr }
    let of_ = Outer { inner: sn }
    assert (nested_field_guard ot == nested_field_when ot && nested_field_guard of_ == nested_field_when of_)
    assert (field_and_when sr 5 == 1 && field_and_when sr 1 == 0 && field_and_when sn 5 == 0)
    assert (paren_call_guard 20 == paren_call_when 20 && paren_call_guard 5 == paren_call_when 5)
    assert (paren_mod_guard 20 == paren_mod_when 20 && paren_mod_guard 5 == paren_mod_when 5)
    assert (if_guard sr == if_when sr && if_guard sn == if_when sn)
    assert (match_guard 0 == match_when 0 && match_guard 1 == match_when 1)
    assert (active_gt 5 0 == 1 && active_gt 1 0 == 0)
    assert (active_ref 5 10 == 1 && active_ref 5 2 == 0)
    assert (annotated_pat (Some 7) == 7 && annotated_pat None == 0)
    assert (kept_conditions 20 sr None (ref xs) true == 1)
    assert (kept_conditions 5 sr None (ref xs) true == 2)
    assert (kept_patterns 2 0 == 0 && kept_patterns 2 9 == 1 && kept_patterns 2 (-4) == -1 && kept_patterns 2 5 == 2)
    assert (kept_union 42 == 42 && kept_union false == 0)
    assert (big_when 1 == 0)
"#;
    let module = analyze_with_edition(source, Edition::LATEST)
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let report = run_tests(&module, &TestOptions::default()).unwrap();
    assert!(
        report.results[0].failure.is_none(),
        "{:?}",
        report.results[0].failure
    );

    // D1: uppercase-named call with expression argument in a function guard reads as a pattern.
    let err = analyze(
        "def Big :: bool -> bool = \\b -> b\ndef f :: i64 -> i64 = \\n ->\n    | Big (n > 3) -> 1\n    | otherwise -> 0\n",
    )
    .expect_err("Big (n > 3) must be E1020");
    assert_eq!(err.code, "E1020", "{}", err.message);

    // Bare lowercase identifier stays a binding pattern with W1001 and W1003.
    let warned =
        analyze("def f :: bool -> i64 = \\flag ->\n    | ready -> 1\n    | otherwise -> 0\n")
            .unwrap();
    let codes: Vec<&str> = warned.warnings.iter().map(|w| w.code).collect();
    assert!(codes.contains(&"W1001"), "missing W1001: {codes:?}");
    assert!(codes.contains(&"W1003"), "missing W1003: {codes:?}");
}
