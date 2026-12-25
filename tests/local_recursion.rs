//! B09: local `let rec` functions, with `and` groups.

use tsuzuri::diagnostic::{Diagnostic, Severity};
use tsuzuri::{analyze, analyze_modules, llvm, parser};

/// How many bindings of `program` have each recursion, in the order `rec`, `and`.
fn recursive_bindings(source: &str) -> (usize, usize) {
    let program = parser::parse(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let debug = format!("{program:?}");
    (
        debug.matches("recursion: Rec,").count(),
        debug.matches("recursion: And,").count(),
    )
}

fn parse_error(source: &str) -> Diagnostic {
    parser::parse(source).expect_err(source)
}

/// The library IR of a program that must check, which two emissions must agree on.
fn accepts(source: &str) -> String {
    let module = analyze(source)
        .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    assert!(llvm::duplicate_declarations(&ir).is_empty(), "{source}");
    ir
}

fn rejects(source: &str, code: &str) -> Diagnostic {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error
}

/// The IR of every function that lifting made from a lambda, with its symbol.
fn lifted(ir: &str) -> Vec<(String, String)> {
    ir.split("\ndefine ")
        .skip(1)
        .filter_map(|function| {
            let header = function.lines().next()?;
            let start = header.find("@tz.fn.$lambda.")?;
            let symbol = header[start..].split('(').next()?.to_owned();
            Some((symbol, function.split("\n}").next()?.to_owned()))
        })
        .collect()
}

/// Whether a lifted function jumps back to its start: a parameter's `phi` has an incoming value
/// from a back edge besides the one from the entry.
fn loops(body: &str) -> bool {
    body.lines()
        .any(|line| line.contains("= phi") && line.matches('[').count() >= 2)
}

/// The IR of the function `symbol`, from its `define` line to its closing brace.
fn definition<'a>(ir: &'a str, symbol: &str) -> &'a str {
    let header = format!(" {symbol}(");
    ir.split("\ndefine ")
        .find(|function| {
            function
                .lines()
                .next()
                .is_some_and(|line| line.contains(&header))
        })
        .and_then(|function| function.split("\n}").next())
        .unwrap_or_else(|| panic!("missing {symbol}\n{ir}"))
}

#[test]
fn parses_local_let_rec_bindings() {
    for (source, expected) in [
        // An indented function body.
        (
            "def total :: i64 -> i64 = \\limit ->\n    let rec go = \\n acc -> if n > limit then acc else go (n + 1) (acc + n)\n    go 1 0\n",
            (1, 0),
        ),
        // A braced block of the compatible syntax.
        (
            "def f :: i64 -> i64\nfn f n = { let rec go = \\m -> if m == 0 then 0 else go (m - 1); go n }\n",
            (1, 0),
        ),
        // The statements of `Main.tz`, when no signature has the name.
        (
            "let rec go = \\n -> if n == 0 then 0 else go (n - 1)\ngo 3\n",
            (1, 0),
        ),
        // A body that runs IO binds.
        (
            "def main :: unit -> i32 = \\() ->\n    let rec go = \\n -> if n == 0 then 0 else go (n - 1)\n    do! IO.puts (str (go 3))\n    0\n",
            (1, 0),
        ),
        // An annotation, and a lambda in parentheses.
        (
            "def f :: i64 -> i64 = \\x ->\n    let rec go: i64 -> i64 = (\\n -> if n == 0 then x else go (n - 1))\n    go x\n",
            (1, 0),
        ),
        // A group of two and of three, indented and braced.
        (
            "def f :: i64 -> bool = \\n ->\n    let rec even = \\m -> if m == 0 then true else odd (m - 1)\n    and odd = \\m -> if m == 0 then false else even (m - 1)\n    even n\n",
            (1, 1),
        ),
        (
            "def f :: i64 -> bool\nfn f n = { let rec a = \\m -> b m; and b = \\m -> c m; and c = \\m -> m == 0; a n }\n",
            (1, 2),
        ),
        // Two groups in one block stay two groups: each `let rec` starts one.
        (
            "def f :: i64 -> i64 = \\n ->\n    let rec a = \\m -> if m == 0 then 0 else a (m - 1)\n    let rec b = \\m -> if m == 0 then 1 else b (m - 1)\n    a n + b n\n",
            (2, 0),
        ),
    ] {
        assert_eq!(recursive_bindings(source), expected, "{source}");
    }
}

#[test]
fn a_signed_top_level_let_rec_is_still_the_implementation_of_its_def() {
    // `let rec sum` has a signature: it is the definition, not a statement of the entry code.
    let program = parser::parse(
        "def rec sum :: i64 -> i64 -> i64\nlet rec sum = \\n total -> if n == 0 then total else sum (n - 1) (total + n)\n\nsum 3 0\n",
    )
    .unwrap();
    assert_eq!(program.functions.len(), 1);
    assert_eq!(
        recursive_bindings("def rec sum :: i64 -> i64 -> i64\nlet rec sum = \\n total -> total\n"),
        (0, 0)
    );
}

#[test]
fn rejects_invalid_let_rec_syntax() {
    for (source, message) in [
        (
            "def f :: i64 -> i64 = \\n ->\n    let rec x = n + 1\n    x\n",
            "a 'let rec' binding needs a lambda such as '\\n -> ...'; bind other values with 'let'",
        ),
        (
            "def f :: i64 -> i64 = \\n ->\n    let rec go = Int.abs\n    go n\n",
            "a 'let rec' binding needs a lambda such as '\\n -> ...'; bind other values with 'let'",
        ),
        (
            "def f :: i64 -> i64 = \\n ->\n    let rec mut go = \\m -> m\n    go n\n",
            "a 'let rec' function cannot be mutable; rebind the function or use 'let mut' for data",
        ),
        (
            "def f :: i64 -> i64 = \\n ->\n    @checked let rec go = \\m -> m\n    go n\n",
            "@checked cannot apply to a 'let rec' binding; put it on the statements inside the function",
        ),
        (
            "def f :: i64 -> i64\nfn f n = { @checked let rec go = \\m -> m; go n }\n",
            "@checked cannot apply to a 'let rec' binding; put it on the statements inside the function",
        ),
        (
            "def f :: i64 -> i64\nfn f n = { let rec a = \\m -> m; @checked and b = \\m -> m; a n }\n",
            "@checked cannot apply to a 'let rec' binding; put it on the statements inside the function",
        ),
        // In a computation block, an `and` continues a group only after a `let rec` binding; the
        // diagnostic is the same with `@checked` before it as without.
        (
            "def f :: unit -> Maybe<i64> = \\() ->\n    let rec a = \\x -> x\n    @checked and g = \\x -> x\n    return 1\n",
            "@checked cannot apply to a 'let rec' binding; put it on the statements inside the function",
        ),
        (
            "def f :: unit -> Maybe<i64> = \\() ->\n    let a = 1\n    and g = \\x -> x\n    return a\n",
            "'and' continues a 'let rec' group; start it with 'let rec' before the 'and'",
        ),
        (
            "def f :: unit -> Maybe<i64> = \\() ->\n    let a = 1\n    @checked and g = \\x -> x\n    return a\n",
            "'and' continues a 'let rec' group; start it with 'let rec' before the 'and'",
        ),
        (
            "def choose :: i64 -> i64\nfn choose value\n    | go value > 10 -> 1\n    | otherwise -> 0\n    where\n        rec go = \\m -> m\n",
            "'where' bindings cannot be recursive; define the function with 'let rec' in the body",
        ),
        (
            "def f :: i64 -> i64 = \\n ->\n    let! rec go = \\m -> m\n    go n\n",
            "a 'let!' binding cannot be recursive; define the function with 'let rec' and bind its result with 'let!'",
        ),
        (
            "def f :: i64 -> i64 = \\n ->\n    let! a = Maybe.Some 1\n    and! rec b = \\m -> m\n    a\n",
            "a 'let!' binding cannot be recursive; define the function with 'let rec' and bind its result with 'let!'",
        ),
        // `use` takes no `rec`: the keyword is not an expression.
        (
            "def f :: i64 -> i64 = \\n ->\n    use rec go = \\m -> m\n    go n\n",
            "expected an expression",
        ),
    ] {
        let error = parse_error(source);
        assert_eq!(error.code, "E0002", "{source}\n{}", error.message);
        assert!(
            error.message.contains(message),
            "{source}\nexpected {message:?}, found {:?}",
            error.message
        );
    }
    // An `and` after a plain `let` stays what it was: a top-level `and` without a recursive
    // declaration before it.
    let error = parse_error(
        "def f :: i64 -> i64 = \\n ->\n    let go = \\m -> m\n    and other = \\m -> m\n    go n\n",
    );
    assert_eq!(error.code, "E1019");
    assert_eq!(
        error.message,
        "'and' requires a preceding recursive declaration or definition"
    );
}

#[test]
fn checks_local_let_rec_types_and_captures() {
    // A capture that copies without allocating is passed by value; any other capture is
    // borrowed, so a `let rec` function can read a string, an array, or a function value.
    for source in [
        "def f :: i64 -> bool -> i64 = \\n flag ->\n    let rec go = \\k -> if k == 0 then (if flag then n else 0) else go (k - 1)\n    go 3\n",
        "def f :: i64 -> i64 = \\n ->\n    let c = 'a'\n    let rec go = \\k -> if k == 0 then (if c == 'a' then 1 else 0) else go (k - 1)\n    go n\n",
        "def f :: [i64] -> i64 = \\values ->\n    let data = ref values\n    let rec go = \\i -> if i == data.length then 0 else data[i] + go (i + 1)\n    go 0\n",
        "def f :: string -> i64 = \\text ->\n    let view = ref text\n    let rec go = \\i -> if i == 0 then String.len view else go (i - 1)\n    go 2\n",
        "record P { x: i64, y: i64 }\ndef f :: i64 -> i64 = \\n ->\n    let p = P { x: 1, y: 2 }\n    let pair = (3, 4)\n    let rec go = \\k -> if k == 0 then p.x + p.y else go (k - 1)\n    go n\n",
        "def f :: [i64; 3] -> i64 = \\fixed ->\n    let rec go = \\i -> if i == 3 then 0 else fixed[i] + go (i + 1)\n    go 0\n",
        "def f :: i64 -> i64 = \\n ->\n    let scale = 2\n    let rec go = \\k -> if k == 0 then scale else go (k - 1)\n    go n\n",
        "def f :: string -> i64 -> i64 = \\text n ->\n    let rec go = \\k -> if k == 0 then String.len (ref text) else go (k - 1)\n    go n\n",
        "def f :: [i64] -> i64 = \\values ->\n    let rec go = \\i -> if i == values.length then 0 else values[i] + go (i + 1)\n    go 0\n",
        "def f :: [|i64|] -> i64 = \\values ->\n    let rec go = \\k -> if k == 0 then List.len (ref values) else go (k - 1)\n    go 2\n",
        "def f :: i64 -> i64 = \\n ->\n    let values = Vec.push 7 (Vec.empty())\n    let rec go = \\k -> if k == 0 then Vec.len (ref values) else go (k - 1)\n    go n\n",
        "record Named { name: string, size: i64 }\ndef f :: Named -> i64 = \\item ->\n    let rec go = \\k -> if k == 0 then item.size else go (k - 1)\n    go 2\n",
        "def f :: i64 -> i64 = \\n ->\n    let double = \\x -> x * 2\n    let rec go = \\k -> if k == 0 then 0 else double k + go (k - 1)\n    go n\n",
    ] {
        accepts(source);
    }
    // What a closure cannot capture, a `let rec` function cannot either.
    let error = rejects(
        "record Resource { id: i64 }\ninstance Drop<Resource> { fn drop value = () }\ndef f :: Resource -> i64 = \\resource ->\n    let rec go = \\k -> if k == 0 then resource.id else go (k - 1)\n    go 2\n",
        "E1005",
    );
    assert!(
        error
            .message
            .starts_with("cannot capture Main.Resource in a reusable function"),
        "{}",
        error.message
    );
    // A `const def` takes no function values, so it takes no `let rec` either.
    rejects(
        "const def triangle :: i64 -> i64 = \\n ->\n    let rec go = \\k acc -> if k > n then acc else go (k + 1) (acc + k)\n    go 1 0\nconst T: i64 = triangle 10\n",
        "E1026",
    );
    // A type variable decides nothing: the captures' types are known after specialization, but the
    // function is checked against the signature first.
    let error = rejects(
        "def keep :: Copy<'a> => 'a -> i64 -> 'a = \\x n ->\n    let rec go = \\k -> if k == 0 then x else go (k - 1)\n    go n\n",
        "E1005",
    );
    assert!(
        error.message.contains("a 'let rec' function cannot capture 'x', whose type 'a has a type variable; pass it as an argument"),
        "{}",
        error.message
    );
    // A generic function whose `let rec` captures nothing generic is fine at every instance.
    accepts(
        "def f :: [Add<'a>] -> i64 = \\values ->\n    let rec go = \\k -> if k == 0 then 0 else 1 + go (k - 1)\n    go 3\nlet a = f [1, 2]\nf [\"x\"]\n",
    );
    // The name has one monomorphic type, fixed by its uses.
    let error = rejects(
        "def f :: i64 -> i64 = \\n ->\n    let rec go = \\k -> if k == 0 then 0 else go \"x\"\n    go n\n",
        "E1003",
    );
    assert_eq!(error.message, "expected string, found i64");
    // Without `rec` the name is not in scope in its own value.
    let error = rejects(
        "def f :: i64 -> i64 = \\n ->\n    let go = \\k -> if k == 0 then 0 else go (k - 1)\n    go n\n",
        "E1002",
    );
    assert_eq!(error.message, "unknown value 'go'");
    // A group names each function once.
    rejects(
        "def f :: i64 -> i64 = \\n ->\n    let rec go = \\k -> k\n    and go = \\k -> k\n    go n\n",
        "E1001",
    );
    // The body borrows what it captures: it cannot move it out, also into a nested closure.
    for source in [
        "def f :: string -> i64 -> string = \\text n ->\n    let rec go = \\k -> if k == 0 then text else go (k - 1)\n    go n\n",
        "def f :: string -> i64 -> i64 = \\text n ->\n    let rec go = \\k ->\n        let g = \\j -> String.len (ref text) + j\n        if k == 0 then g 1 else go (k - 1)\n    go n\n",
    ] {
        let error = rejects(source, "E1012");
        assert_eq!(
            error.message,
            "cannot move 'text' out of a 'let rec' function, which borrows it; borrow it with 'ref' instead"
        );
    }
    // The closure holds the borrow, so it cannot leave the function that owns the string.
    rejects(
        "def make :: string -> (i64 -> i64) = \\text ->\n    let rec go = \\k -> if k == 0 then String.len (ref text) else go (k - 1)\n    go\n",
        "E1013",
    );
}

#[test]
fn local_let_rec_calls_itself_directly_and_loops_in_tail_position() {
    // The captures are numbers, so the lifted function takes them first and the tail call is a loop.
    let ir = accepts(
        "def triangle :: i64 -> i64 = \\limit ->\n    let rec go = \\n acc -> if n > limit then acc else go (n + 1) (acc + n)\n    go 1 0\n",
    );
    let functions = lifted(&ir);
    assert_eq!(functions.len(), 1, "{ir}");
    let (symbol, body) = &functions[0];
    assert!(loops(body), "{body}");
    assert!(!body.contains(&format!("call i64 {symbol}(")), "{body}");
    assert!(!body.contains("%tz.closure"), "{body}");
    // `x |> go` is a direct call as well, and a loop when it ends the body.
    let ir = accepts(
        "def countdown :: i64 -> i64 = \\n ->\n    let rec go = \\k -> if k <= 0 then 10 else (k - 1) |> go\n    n |> go\n",
    );
    let functions = lifted(&ir);
    assert_eq!(functions.len(), 1, "{ir}");
    assert!(loops(&functions[0].1), "{}", functions[0].1);
    // A borrowed capture is a reference parameter that the function passes on unchanged, which
    // points outside of its frame: the tail call is still a loop, and nothing allocates.
    let ir = accepts(
        "def total :: [i64] -> i64 = \\values ->\n    let rec go = \\i acc -> if i == values.length then acc else go (i + 1) (acc + values[i])\n    go 0 0\n",
    );
    let functions = lifted(&ir);
    assert_eq!(functions.len(), 1, "{ir}");
    let (symbol, body) = &functions[0];
    assert!(
        loops(body) && body.contains("phi %tz.array [ %arg0, %entry ], [ "),
        "{body}"
    );
    assert!(!body.contains(&format!("call i64 {symbol}(")), "{body}");
    assert!(!body.contains("%tz.closure"), "{body}");
    // A string is passed on as a pointer, the same way.
    let ir = accepts(
        "def total :: string -> i64 = \\text ->\n    let rec go = \\i acc -> if i == String.len (ref text) then acc else go (i + 1) (acc + 1)\n    go 0 0\n",
    );
    let (symbol, body) = &lifted(&ir)[0];
    assert!(
        loops(body) && body.contains("phi ptr [ %arg0, %entry ], [ "),
        "{body}"
    );
    assert!(
        !body.contains(&format!("call fastcc i64 {symbol}(")),
        "{body}"
    );
    // An immutable shared-reference parameter forwarded unchanged points outside the frame too,
    // so the tail call becomes a loop; passing a borrow of a local inside the body stays a call.
    let ir = accepts(
        "def length :: string -> i64 = \\text ->\n    let rec go = \\view i -> if i == 0 then String.len view else go view (i - 1)\n    go (ref text) 3\n",
    );
    let (symbol, body) = &lifted(&ir)[0];
    assert!(
        loops(body) && !body.contains(&format!("call fastcc i64 {symbol}(")),
        "{body}"
    );
    let ir = accepts(
        "def length :: string -> i64 = \\text ->\n    let rec go = \\view i -> if i == 0 then String.len view else { let local = \"x\"; go (ref local) (i - 1) }\n    go (ref text) 3\n",
    );
    let (symbol, body) = &lifted(&ir)[0];
    assert!(
        body.contains(&format!("call fastcc i64 {symbol}(")),
        "{body}"
    );
    assert!(!loops(body), "{body}");
    // Non-tail recursion is a direct call too.
    let ir = accepts(
        "def fib :: i64 -> i64 = \\n ->\n    let rec go = \\k -> if k < 2 then k else go (k - 1) + go (k - 2)\n    go n\n",
    );
    let functions = lifted(&ir);
    let (symbol, body) = &functions[0];
    assert_eq!(
        body.matches(&format!("call fastcc i64 {symbol}(")).count(),
        2,
        "{body}"
    );
}

#[test]
fn local_let_rec_values_escape_as_closures() {
    for source in [
        // Returned from the block, and from the function that made it.
        "def make :: i64 -> (i64 -> i64) = \\step ->\n    let rec go = \\n -> if n <= 0 then 0 else step + go (n - 1)\n    go\n",
        // Passed to a function.
        "def f :: [i64] -> [i64] = \\values ->\n    let rec sum = \\n -> if n <= 0 then 0 else n + sum (n - 1)\n    Array.map sum values\n",
        // Applied to one argument.
        "def partial :: i64 -> (i64 -> i64) = \\step ->\n    let rec add = \\x y -> if x == 0 then y else add (x - 1) (y + step)\n    add 3\n",
        // Passed to a function from its own body, which builds a new closure.
        "def f :: i64 -> [i64] = \\n ->\n    let rec spread = \\k -> if k <= 0 then [0] else Array.map spread [k - 1] |> Array.len |> (\\count -> [count as i64])\n    spread n\n",
        // The functions of a group, returned together.
        "def pair :: i64 -> (i64 -> bool) * (i64 -> bool) = \\base ->\n    let rec even = \\m -> if m == base then true else odd (m - 1)\n    and odd = \\m -> if m == base then false else even (m - 1)\n    (even, odd)\n",
        // A closure inside the body that mentions the function.
        "def f :: i64 -> i64 = \\n ->\n    let rec count = \\k -> if k <= 0 then 0 else (\\x -> x + 1) (count (k - 1))\n    count n\n",
    ] {
        accepts(source);
    }
}

/// A group that cannot call an earlier `let rec` function directly holds it as a function value,
/// which is borrowed like every function value that a `let rec` function captures. The closure of the
/// group then cannot leave the function that owns the earlier one, even if the earlier function
/// captures only numbers; the ownership pass after lowering rejects it (`E1013`).
#[test]
fn local_let_rec_cannot_return_a_closure_that_borrows_an_earlier_function() {
    for source in [
        // A number that the earlier function captures is assigned, so the group captures it as a value.
        "def make :: i64 -> (i64 -> i64) = \\n ->\n    let mut x = 1\n    let rec early = \\k -> k + x\n    x = n\n    let rec later = \\k -> early k\n    later\n",
        // GC62: an exclusive slice may mutate a captured fixed-length array.
        "def make :: i64 -> (i64 -> i64) = \\n ->\n    let mut w: [i64; 3] = [n, 3, 4]\n    let rec first = \\k -> k + w[0]\n    Array.sort_mut (ref mut w)\n    let rec again = \\k -> first k\n    again\n",
        // The group is in a lambda, which has no captures of the earlier function.
        "def make :: i64 -> (i64 -> i64) = \\n ->\n    let rec early = \\k -> k + n\n    let wrap = \\x ->\n        let rec inner = \\j -> early (x + j)\n        inner\n    wrap 1\n",
        // The group follows a `let!`, which starts a continuation.
        "def make :: i64 -> Maybe<(i64 -> i64)> = \\n ->\n    let rec early = \\k -> k + n\n    let! start = Maybe.Some n\n    let rec later = \\k -> early (k + start)\n    return later\n",
    ] {
        rejects(source, "E1013");
    }
    // Calling the earlier function directly borrows nothing, so the group can be returned.
    accepts(
        "def make :: i64 -> (i64 -> i64) = \\n ->\n    let rec early = \\k -> k + n\n    let rec later = \\k -> early k * 2\n    later\n",
    );
    accepts(
        "def make :: i64 -> (i64 -> i64) = \\n ->\n    let mut w: [i64; 3] = [n, 3, 4]\n    let rec first = \\k -> k + w[0]\n    let _ = w[1]\n    let rec again = \\k -> first k\n    again\n",
    );
}

#[test]
fn local_let_rec_groups_share_captures_and_call_each_other_directly() {
    let ir = accepts(
        "def parity :: i64 -> i64 -> bool = \\base n ->\n    let rec even = \\m -> if m == base then true else odd (m - 1)\n    and odd = \\m -> if m == base then false else even (m - 1)\n    even n\n",
    );
    let functions = lifted(&ir);
    assert_eq!(functions.len(), 2, "{ir}");
    // Each member takes the captures of the group and calls the other one directly.
    for (index, (symbol, body)) in functions.iter().enumerate() {
        let other = &functions[1 - index].0;
        assert!(
            body.contains(&format!("call fastcc i1 {other}(")),
            "{symbol}\n{body}"
        );
        assert!(!body.contains("%tz.closure"), "{symbol}\n{body}");
    }
    // The members capture different values: the group takes the union, borrowed or not.
    accepts(
        "def f :: string -> [i64] -> i64 = \\text values ->\n    let rec a = \\k -> if k == 0 then String.len (ref text) else b (k - 1)\n    and b = \\k -> if k == 0 then values.length else a (k - 1)\n    a 3\n",
    );
    // Three functions, the last one used only through the others.
    accepts(
        "def f :: i64 -> i64 = \\n ->\n    let rec a = \\k -> if k == 0 then 0 else b (k - 1)\n    and b = \\k -> c k\n    and c = \\k -> a (k - 1) + 1\n    a n\n",
    );
}

#[test]
fn local_let_rec_functions_call_earlier_and_enclosing_ones_directly() {
    // A later `let rec` calls an earlier one without capturing it as a function value.
    let ir = accepts(
        "def f :: i64 -> i64 = \\n ->\n    let rec a = \\m -> if m == 0 then 0 else 1 + a (m - 1)\n    let rec b = \\m -> a m + 2\n    b n\n",
    );
    let functions = lifted(&ir);
    assert_eq!(functions.len(), 2, "{ir}");
    assert!(
        functions[1]
            .1
            .contains(&format!("call fastcc i64 {}(", functions[0].0)),
        "{}",
        functions[1].1
    );
    // A `let rec` in the body of another one calls it, passing its captures on.
    let ir = accepts(
        "def g :: i64 -> i64 -> i64 = \\base n ->\n    let rec outer = \\k ->\n        let rec inner = \\j -> if j == 0 then outer (k - 1) else inner (j - 1)\n        if k == 0 then base else 1 + inner 1\n    outer n\n",
    );
    assert_eq!(lifted(&ir).len(), 2, "{ir}");
    // The earlier function's borrowed captures are borrowed again by the later one.
    accepts(
        "def h :: string -> i64 -> i64 = \\text n ->\n    let rec a = \\m -> if m == 0 then String.len (ref text) else a (m - 1)\n    let rec b = \\m -> a m + String.len (ref text)\n    b n\n",
    );
}

/// The captures of a `let rec` function are locals where its group is bound and parameters in the
/// bodies of the group, so a call that passes them on is right only there. The programs below
/// were found by a review: each one printed a wrong value, crashed, or made the compiler panic.
#[test]
fn local_let_rec_functions_are_called_directly_only_where_their_captures_exist() {
    // A group nested in the body of another one: the body calls it through its closure. Its
    // capture `s` is a parameter of the lifted outer function, not a borrowed capture of it, so
    // passing `s` on as a reference parameter passed the string where a reference was expected.
    // The same holds for a record, and for a function that is a local of the outer body.
    for source in [
        "def f :: i64 -> i64 = \\n ->\n    let rec outer = \\s ->\n        let rec inner = \\j -> if j == 0 then String.len (ref s) else inner (j - 1)\n        inner 3\n    outer (str n)\nlet five = f 12345\n",
        "record Labeled { value: i64, label: string }\ndef f :: i64 -> i64 = \\n ->\n    let rec outer = \\(item: Labeled) ->\n        let rec inner = \\j -> if j == 0 then item.value + String.len (ref item.label) else inner (j - 1)\n        inner 3\n    outer (Labeled { value: n, label: str n })\nlet shown = f 5\n",
        "def f :: i64 -> i64 = \\n ->\n    let rec outer = \\k ->\n        let held = \\x -> x + n\n        let rec inner = \\j -> held j\n        inner k\n    outer 1\nlet shown = f 5\n",
    ] {
        let ir = accepts(source);
        let functions = lifted(&ir);
        let (outer, inner) = (&functions[0], functions.last().unwrap());
        assert!(
            !outer.1.contains(&format!("call fastcc i64 {}(", inner.0)),
            "the outer function calls the inner one through its closure:\n{}",
            outer.1
        );
    }
    let ir = accepts(
        "def f :: i64 -> i64 = \\n ->\n    let rec outer = \\s ->\n        let rec inner = \\j -> if j == 0 then String.len (ref s) else inner (j - 1)\n        inner 3\n    outer (str n)\nlet five = f 12345\n",
    );
    let functions = lifted(&ir);
    assert_eq!(functions.len(), 2, "{ir}");
    assert!(loops(&functions[1].1), "{}", functions[1].1);
    // A group in a closure or a continuation that mentions an earlier `let rec` function with
    // captures holds it as a function value: the lifted function has no such captures. The emitter
    // used to panic at a capture that its function does not have.
    for source in [
        "def f :: i64 -> i64 = \\n ->\n    let base = n * 2\n    let rec early = \\k -> k + base\n    let g = \\x ->\n        let rec inner = \\j -> if j == 0 then early x else inner (j - 1)\n        inner 2\n    g 3\nlet shown = f 12345\n",
        "def compute :: i64 -> Maybe<i64> = \\n ->\n    let scale = n * 2\n    let rec f1 = \\k -> if k == 0 then scale else f1 (k - 1)\n    let! start = Maybe.Some n\n    let rec f2 = \\k -> f1 k + 1\n    return f2 start\nlet shown = compute 45\nshown\n",
    ] {
        let functions = lifted(&accepts(source));
        assert!(
            !functions[1]
                .1
                .contains(&format!("call fastcc i64 {}(", functions[0].0)),
            "the later function calls the earlier one through its closure:\n{}",
            functions[1].1
        );
    }
    // The body of a loop is part of the function body, so a group there calls the earlier one directly.
    let ir = accepts(
        "def f :: i64 -> i64 = \\n ->\n    let text = str n\n    let rec early = \\k -> k + String.len (ref text)\n    let mut total = 0i64\n    for i in 0i64 .. 2i64 do\n        let rec later = \\k -> early k + i\n        total = total + later 1\n    total\nlet shown = f 12345\n",
    );
    let functions = lifted(&ir);
    assert_eq!(functions.len(), 2, "{ir}");
    assert!(
        functions[1]
            .1
            .contains(&format!("call fastcc i64 {}(", functions[0].0)),
        "{}",
        functions[1].1
    );
    // A closure holds the value that a local had when the function was made. A later function
    // that took over the captures of an earlier one would pass the value that the local has now.
    let ir = accepts(
        "def f :: i64 -> i64 = \\n ->\n    let mut x = 1\n    let rec early = \\k -> k + x\n    x = 100\n    let rec later = \\k -> early k\n    later n\nlet shown = f 0\n",
    );
    let functions = lifted(&ir);
    assert_eq!(functions.len(), 2, "{ir}");
    assert!(
        !functions[1]
            .1
            .contains(&format!("call fastcc i64 {}(", functions[0].0)),
        "{}",
        functions[1].1
    );
    // Without the assignment it is a direct call.
    let ir = accepts(
        "def f :: i64 -> i64 = \\n ->\n    let x = 1\n    let rec early = \\k -> k + x\n    let rec later = \\k -> early k\n    later n\nlet shown = f 0\n",
    );
    let functions = lifted(&ir);
    assert!(
        functions[1]
            .1
            .contains(&format!("call fastcc i64 {}(", functions[0].0)),
        "{}",
        functions[1].1
    );
    // GC62: exclusive slices can mutate a captured fixed-length array, blocking direct calls;
    // a shared slice only reads it and keeps the direct call.
    for source in [
        "def f :: i64 -> i64 = \\n ->\n    let mut xs: [i64; 3] = [n, 3, 4]\n    let rec early = \\k -> k + xs[0]\n    Array.sort_mut (ref mut xs)\n    let rec later = \\k -> early k\n    later 1\nlet shown = f 5\n",
        "def f :: i64 -> i64 = \\n ->\n    let mut xs: [i64; 3] = [n, 3, 4]\n    let rec early = \\k -> k + xs[0]\n    let v = ref mut xs[0..]\n    Array.write 0 9 v\n    let rec later = \\k -> early k\n    later 1\nlet shown = f 5\n",
    ] {
        let functions = lifted(&accepts(source));
        assert_eq!(functions.len(), 2, "{source}");
        assert!(
            !functions[1]
                .1
                .contains(&format!("call fastcc i64 {}(", functions[0].0)),
            "{source}\n{}",
            functions[1].1
        );
    }
    let functions = lifted(&accepts(
        "def f :: i64 -> i64 = \\n ->\n    let mut xs: [i64; 3] = [n, 3, 4]\n    let rec early = \\k -> k + xs[0]\n    let _ = Array.sum (ref xs[0..])\n    let rec later = \\k -> early k\n    later 1\nlet shown = f 5\n",
    ));
    assert_eq!(functions.len(), 2);
    assert!(
        functions[1]
            .1
            .contains(&format!("call fastcc i64 {}(", functions[0].0)),
        "{}",
        functions[1].1
    );
    // The name of an earlier `let rec` function is a function value, which says nothing about a
    // type variable: only a capture whose type has one decides by-value or by-reference.
    accepts(
        "def pick_after :: 'a -> 'a -> i64 -> 'a = \\x y n ->\n    let rec pick = \\(a: 'a) (b: 'a) (k: i64) -> if k == 0 then a else pick b a (k - 1)\n    let rec twice = \\(a: 'a) (b: 'a) -> pick a b 2\n    twice x y\nlet shown = pick_after 1 2 3\n",
    );
}

/// A `match` reads the place that it matches; only a binding that takes a non-Copy value out of it
/// moves it. A move out of a captured value is `E1012`, and the error is at the closure that moves.
#[test]
fn local_let_rec_borrows_what_a_match_only_reads() {
    for source in [
        "def f :: i64 -> i64 = \\n ->\n    let text = str n\n    let rec go = \\k ->\n        if k == 0 then\n            match text with\n            | \"12345\" -> 1\n            | _ -> 2\n        else go (k - 1)\n    go 3\nlet shown = f 12345\n",
        "def f :: i64 -> i64 = \\n ->\n    let found: Maybe<string> = Maybe.Some (str n)\n    let rec go = \\k ->\n        if k == 0 then\n            match found with\n            | Maybe.Some _ -> 1\n            | Maybe.None -> 2\n        else go (k - 1)\n    go 2\nlet shown = f 5\n",
        "def f :: i64 -> i64 = \\n ->\n    let found: Maybe<string> = Maybe.Some (str n)\n    let rec go = \\k ->\n        if k == 0 then\n            match ref found with\n            | Maybe.Some s -> String.len s\n            | Maybe.None -> 0\n        else go (k - 1)\n    go 2\nlet shown = f 5\n",
    ] {
        accepts(source);
    }
    let error = rejects(
        "def f :: i64 -> i64 = \\n ->\n    let found: Maybe<string> = Maybe.Some (str n)\n    let rec go = \\k ->\n        if k == 0 then\n            match found with\n            | Maybe.Some s -> String.len (ref s)\n            | Maybe.None -> 0\n        else go (k - 1)\n    go 2\nlet shown = f 5\n",
        "E1012",
    );
    assert_eq!(
        error.message,
        "cannot move 'found' out of a 'let rec' function, which borrows it; borrow it with 'ref' instead"
    );
    // A nested closure that moves a borrowed value is reported where the closure is written, not
    // at the declaration of the value.
    let source = "def f :: i64 -> i64 = \\n ->\n    let text = str n\n    let rec go = \\k ->\n        let g = \\x -> x + String.len (ref text)\n        if k == 0 then g 1 else go (k - 1)\n    go 3\nlet shown = f 12345\n";
    let error = rejects(source, "E1012");
    assert_eq!(error.span.start, source.find("\\x ->").unwrap());
}

#[test]
fn local_let_rec_in_computation_expressions() {
    for source in [
        // An explicit block, before and after a `let!`.
        "let sum = Maybe {\n    let rec total = \\k -> if k == 0 then 0 else k + total (k - 1)\n    let! base = Maybe.Some 6\n    return total base\n}\nsum\n",
        "let both = Maybe {\n    let! seed = Maybe.Some 9\n    let rec even = \\k -> if k == 0 then 0 else k + odd (k - 1)\n    and odd = \\k -> if k == 0 then 0 else k + even (k - 1)\n    return even seed\n}\nboth\n",
        // The builder is the expected result type.
        "def compute :: i64 -> Maybe<i64> = \\n ->\n    let rec fib = \\k -> if k < 2 then k else fib (k - 1) + fib (k - 2)\n    let! start = Maybe.Some n\n    return fib start\nlet shown = compute 6\nshown\n",
        // The builder is the first `let!` source, after the `let rec` that precedes it.
        "def main :: unit -> i32 = \\() ->\n    let rec sum = \\k -> if k == 0 then 0 else k + sum (k - 1)\n    let! _line = IO.gets ()\n    do! IO.puts (str (sum 10))\n    0\n",
        "let compute = \\n ->\n    let rec fib = \\k -> if k < 2 then k else fib (k - 1) + fib (k - 2)\n    let! start = Maybe.Some n\n    return fib start\ncompute 6\n",
        // A group in the body of a computation whose builder is the expected result type: the
        // members are bound together, before and after a `let!`, and in the middle of the statements.
        "def job :: i64 -> Maybe<bool> = \\n ->\n    let rec even = \\k -> if k == 0 then true else odd (k - 1)\n    and odd = \\k -> if k == 0 then false else even (k - 1)\n    return even n\n",
        "def job :: Maybe<i64> -> Maybe<bool> = \\source ->\n    let! m = source\n    let rec even = \\k -> if k == 0 then true else odd (k - 1)\n    and odd = \\k -> if k == 0 then false else even (k - 1)\n    return even m\n",
        "def job :: i64 -> Maybe<i64> = \\n ->\n    let base = n + 1\n    let rec a = \\k -> if k == 0 then base else b (k - 1)\n    and b = \\k -> if k == 0 then base else a (k - 1)\n    let rec c = \\k -> a k + 1\n    return c n\n",
        "let job = Maybe {\n    let rec even = \\k -> if k == 0 then true else odd (k - 1)\n    and odd = \\k -> if k == 0 then false else even (k - 1)\n    return even 6\n}\nMaybe.get job\n",
        // The other lowerings bind consecutive statements together: IO run directly, and a builder
        // with groups before and after a `let!` (a builder without `Run` is below).
        "def main :: unit -> i32 = \\() ->\n    let rec even = \\k -> if k == 0 then true else odd (k - 1)\n    and odd = \\k -> if k == 0 then false else even (k - 1)\n    do! IO.puts (str (even 10))\n    0\n",
        "def main :: unit -> i32 = \\() ->\n    do! IO.puts \"start\"\n    let rec even = \\k -> if k == 0 then true else odd (k - 1)\n    and odd = \\k -> if k == 0 then false else even (k - 1)\n    do! IO.puts (str (odd 7))\n    0\n",
        "def compute :: i64 -> Maybe<bool> = \\n ->\n    let! a = Maybe.Some n\n    let rec even = \\k -> if k == 0 then true else odd (k - 1)\n    and odd = \\k -> if k == 0 then false else even (k - 1)\n    let! b = Maybe.Some (a + 1)\n    let rec up = \\k -> if k == 0 then 0 else down (k - 1) + 1\n    and down = \\k -> if k == 0 then 0 else up (k - 1) + 1\n    return even b && up a == a\nlet shown = compute 6\nshown\n",
    ] {
        let module = analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message));
        let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
        assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    }
    // A builder whose `Delay` gives the computation itself and that has no `Run` (the shape of
    // `IO`, which a body of IO does not use: it runs directly).
    let later = "record Later<'a> { value: 'a }\n\n\
        def Return :: own 'a -> Later<'a>\nfn Return value = Later { value: value }\n\n\
        def ReturnFrom :: own Later<'a> -> Later<'a>\nfn ReturnFrom later = later\n\n\
        def Bind :: own Later<'a> -> own ('a -> Later<'b>) -> Later<'b>\nfn Bind later next = next later.value\n\n\
        def Delay :: own (unit -> Later<'a>) -> Later<'a>\nfn Delay body = body ()\n\n\
        def Zero :: Later<unit>\nfn Zero = Later { value: () }\n\n\
        def Combine :: own Later<unit> -> own Later<'a> -> Later<'a>\nfn Combine _first second = second\n\n\
        def now :: own unit -> Later<i64>\nfn now _unit = Later { value: 1 }\n";
    let job = "def job :: i64 -> Later<bool> = \\n ->\n    let rec even = \\k -> if k == 0 then true else odd (k - 1)\n    and odd = \\k -> if k == 0 then false else even (k - 1)\n    let! t = Later.now ()\n    return even (n + t)\n";
    let module = analyze_modules(&[("Main.tz", job), ("Later.tc", later)])
        .unwrap_or_else(|error| panic!("{job}\n{}: {}", error.code, error.message));
    let ir = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(ir, llvm::emit(&module, llvm::Entry::Library).unwrap());
    // `let! rec` stays a syntax error in a computation.
    let error = parse_error("let r = Maybe {\n    let! rec go = \\m -> m\n    return 1\n}\nr\n");
    assert_eq!(error.code, "E0002");
}

#[test]
fn unused_local_let_rec_warns() {
    fn unused(source: &str) -> Vec<String> {
        analyze(source)
            .unwrap()
            .warnings
            .iter()
            .filter(|warning| warning.code == "W1001")
            .map(|warning| source[warning.span.start..warning.span.end].to_owned())
            .collect()
    }
    // A function that only its own body mentions is unused, however often it calls itself.
    let warnings = analyze("def f :: i64 -> i64 = \\n ->\n    let rec helper = \\k -> if k == 0 then 0 else helper (k - 1)\n    n\n")
        .unwrap()
        .warnings;
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].severity, Severity::Warning);
    assert_eq!(
        warnings[0].message,
        "unused local 'helper'; prefix it with '_' to silence this warning"
    );
    // Using it once, anywhere after the binding, is enough; so is the `_` prefix.
    assert!(unused("def f :: i64 -> i64 = \\n ->\n    let rec helper = \\k -> if k == 0 then 0 else helper (k - 1)\n    helper n\n").is_empty());
    assert!(unused("def f :: i64 -> i64 = \\n ->\n    let rec _helper = \\k -> if k == 0 then 0 else _helper (k - 1)\n    n\n").is_empty());
    // The functions of a group are used when a used one calls them; a group that nothing outside
    // mentions is unused as a whole.
    assert!(unused("def f :: i64 -> bool = \\n ->\n    let rec even = \\m -> if m == 0 then true else odd (m - 1)\n    and odd = \\m -> if m == 0 then false else even (m - 1)\n    even n\n").is_empty());
    assert_eq!(
        unused(
            "def f :: i64 -> i64 = \\n ->\n    let rec even = \\m -> if m == 0 then true else odd (m - 1)\n    and odd = \\m -> if m == 0 then false else even (m - 1)\n    n\n"
        ),
        ["even", "odd"]
    );
    assert_eq!(
        unused(
            "def f :: i64 -> bool = \\n ->\n    let rec live = \\m -> if m == 0 then true else live (m - 1)\n    and dead = \\m -> if m == 0 then false else dead (m - 1)\n    live n\n"
        ),
        ["dead"]
    );
}

/// A depth of 1,000,000 would overflow the stack of a native program at `-O0` if the tail call of
/// the lifted function were a call, whether the function captures numbers or a borrowed array.
#[test]
fn deep_local_tail_recursion_does_not_grow_the_stack() {
    let source = "record StepLog { id: i64 }\ninstance Drop<StepLog> {\n    fn drop self = do! IO.puts $\"drop {self.id}\"\n}\n\ndef rec sum_ref :: ref [i64] -> own i64 -> own i64 -> i64\nfn rec sum_ref values i acc = if i >= values.length then acc else sum_ref values (i + 1) (acc + values[i])\n\ndef rec trace_drop :: ref [i64] -> own i64 -> i64\nfn rec trace_drop values n =\n    let item = StepLog { id: values[n] }\n    if n == 0 then item.id else trace_drop values (n - 1)\n\ndef triangle :: i64 -> i64 = \\limit ->\n    let rec go = \\n acc -> if n > limit then acc else go (n + 1) (acc + n)\n    go 1 0\n\ndef walk :: i64 -> i64 = \\count ->\n    let values = Array.init count (\\i -> i)\n    let rec go = \\i acc -> if i == values.length then acc else go (i + 1) (acc + values[i])\n    go 0 0 + sum_ref (ref values) 0 0\n\ndef main :: unit -> i32 = \\() ->\n    let small = [10, 20, 30]\n    do! IO.puts (str (trace_drop (ref small) 2))\n    do! IO.puts (str (triangle 1000000))\n    do! IO.puts (str (walk 1000000))\n    0\n";
    let ir = accepts(source);
    let functions = lifted(&ir);
    assert!(
        functions.len() >= 2 && functions.iter().filter(|(_, body)| loops(body)).count() >= 2,
        "{ir}"
    );
    let root = std::env::temp_dir().join(format!("tsuzuri-deep-let-rec-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("Main.tz"), source).unwrap();
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("run")
        .arg(&root)
        .arg("-O0")
        .arg("--no-cache")
        .output()
        .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8(run.stdout).unwrap(),
        "drop 30\ndrop 20\ndrop 10\n10\n500000500000\n999999000000\n"
    );
}

/// A local function's tail call to itself jumps to the next round from the first round on, so the
/// locals of each round are dropped before the next round starts, as in a `def rec` (GA30). The
/// body that defines a function with captures calls it through the worker that borrows them,
/// whose first round used to be an ordinary call that dropped its locals last (`2, 1, 0, 3`); so
/// did a known closure of a `def rec` that is given its first argument: a shared reference that
/// the tail call passes on as a reborrow (`partial`), or a number or a large `Copy` record, passed
/// by pointer, that it changes (`partial_change`, `partial_big`). A worker still calls where its
/// function does: the tail call of `two`
/// swaps its borrowed references (`swapped`). The orders follow from those rules and the results
/// are worked out by hand.
#[test]
fn local_tail_recursion_drops_each_round_before_the_next() {
    /// The worker that the function `name` calls.
    fn worker<'a>(ir: &'a str, name: &str) -> &'a str {
        let caller = definition(ir, &format!("@tz.fn.Main.{name}"));
        let start = caller
            .find("@tz.specialized.")
            .unwrap_or_else(|| panic!("{caller}"));
        definition(ir, caller[start..].split('(').next().unwrap())
    }
    let source = r#"record StepLog { id: i64 }
instance Drop<StepLog> {
    fn drop self = do! IO.puts $"drop {self.id}"
}

def rec plain :: own i64 -> own i64 -> i64
fn rec plain n acc =
    let item = StepLog { id: n }
    if n == 0 then acc else plain (n - 1) (acc + item.id)

def local_no_capture :: own i64 -> i64 = \count ->
    let rec go = \n acc ->
        let item = StepLog { id: n }
        if n == 0 then acc else go (n - 1) (acc + item.id)
    go count 0

def local_capture :: own i64 -> own i64 -> i64 = \count bias ->
    let rec go = \n acc ->
        let item = StepLog { id: n }
        if n == 0 then acc + bias else go (n - 1) (acc + item.id)
    go count 0

def local_array :: own i64 -> i64 = \count ->
    let values = [0, 10, 20, 30]
    let rec go = \n acc ->
        let item = StepLog { id: n }
        if n == 0 then acc + values[0] else go (n - 1) (acc + values[item.id])
    go count 0

def local_two :: own i64 -> own i64 -> i64 = \count bias ->
    let values = [0, 1, 2, 3]
    let rec go = \n acc ->
        let item = StepLog { id: n }
        if n == 0 then acc + bias else go (n - 1) (acc + values[item.id] * bias)
    go count 0

def deep :: own i64 -> own i64 -> i64 = \count bias ->
    let rec go = \n acc -> if n == 0 then acc + bias else go (n - 1) (acc + 1)
    go count 0

def rec walk :: ref string -> own i64 -> i64
fn rec walk text n =
    let item = StepLog { id: n }
    if n == 0 then String.len text + item.id else walk text (n - 1)

def partial :: string -> i64 = \text ->
    let step = walk (ref text)
    step 3

def rec count_change :: own i64 -> own i64 -> i64
fn rec count_change k n =
    let item = StepLog { id: n }
    if n == 0 then k + item.id else count_change (k + 1) (n - 1)

def partial_change :: own i64 -> i64 = \start ->
    let step = count_change start
    step 3

record Big { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64 }

def rec big_change :: own Big -> own i64 -> i64
fn rec big_change big n =
    let item = StepLog { id: n }
    if n == 0 then big.a + big.h + item.id else big_change ({ big with a = big.a + 1 }) (n - 1)

def partial_big :: own i64 -> i64 = \start ->
    let step = big_change (Big { a: start, b: 0, c: 0, d: 0, e: 0, f: 0, g: 0, h: 100 })
    step 3

def rec two :: ref string -> ref string -> own i64 -> i64
fn rec two a b n = if n == 0 then String.len a * 10 + String.len b else two b a (n - 1)

def swapped :: string -> string -> i64 = \x y ->
    let step = two (ref x) (ref y)
    step 3

def main :: unit -> i32 = \() ->
    do! IO.puts "plain"
    do! IO.puts (str (plain 3 0))
    do! IO.puts "no capture"
    do! IO.puts (str (local_no_capture 3))
    do! IO.puts "number"
    do! IO.puts (str (local_capture 3 100))
    do! IO.puts "array"
    do! IO.puts (str (local_array 3))
    do! IO.puts "two captures"
    do! IO.puts (str (local_two 3 100))
    do! IO.puts "partial"
    do! IO.puts (str (partial "hello"))
    do! IO.puts "change"
    do! IO.puts (str (partial_change 7))
    do! IO.puts "big"
    do! IO.puts (str (partial_big 7))
    do! IO.puts "swapped"
    do! IO.puts (str (swapped "ab" "cde"))
    do! IO.puts (str (deep 1000000 7))
    0
"#;
    // Each of these workers loops by itself instead of calling, after its first round, the
    // function that it specializes.
    let ir = accepts(source);
    for (name, function) in [
        ("local_capture", "@tz.fn.$lambda."),
        ("local_array", "@tz.fn.$lambda."),
        ("local_two", "@tz.fn.$lambda."),
        ("deep", "@tz.fn.$lambda."),
        ("partial", "@tz.fn.Main.walk("),
        ("partial_change", "@tz.fn.Main.count_change("),
        ("partial_big", "@tz.fn.Main.big_change("),
    ] {
        let body = worker(&ir, name);
        assert!(
            body.contains("br label %loop") && loops(body),
            "{name}\n{body}"
        );
        assert!(
            !body
                .lines()
                .any(|line| line.contains("call ") && line.contains(function)),
            "{name}\n{body}"
        );
    }
    // `two` does not loop where it swaps its references, and neither does its worker.
    let body = worker(&ir, "swapped");
    assert!(
        !loops(body) && body.contains("call fastcc i64 @tz.fn.Main.two("),
        "{body}"
    );
    let rounds = "drop 3\ndrop 2\ndrop 1\ndrop 0\n";
    let expected = format!(
        "plain\n{rounds}6\nno capture\n{rounds}6\nnumber\n{rounds}106\narray\n{rounds}60\ntwo captures\n{rounds}700\npartial\n{rounds}5\nchange\n{rounds}10\nbig\n{rounds}110\nswapped\n32\n1000007\n"
    );
    // WebAssembly writes the output through its only import.
    let host = "const fs = require('node:fs');
const mod = new WebAssembly.Module(fs.readFileSync(process.argv[1]));
const chunks = [];
const instance = new WebAssembly.Instance(mod, {
    tsuzuri_io: {
        write(dest, ptr, len) {
            if (dest !== 1) throw new Error('write to ' + dest);
            chunks.push(Buffer.from(new Uint8Array(instance.exports.memory.buffer, ptr, Number(len))));
            return 0;
        },
    },
});
if (instance.exports.tsuzuri_main() !== 0) throw new Error('main failed');
process.stdout.write(Buffer.concat(chunks));
";
    let root = std::env::temp_dir().join(format!("tsuzuri-let-rec-drops-{}", std::process::id()));
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("Main.tz"), source).unwrap();
    let compiler = env!("CARGO_BIN_EXE_tsuzuri");
    let mut runs = Vec::new();
    for optimization in ["-O0", "-O3"] {
        let native = std::process::Command::new(compiler)
            .arg("run")
            .arg(&project)
            .args([optimization, "--no-cache"])
            .output()
            .unwrap();
        runs.push((format!("native {optimization}"), native));
        let wasm = root.join(format!("main{optimization}.wasm"));
        let build = std::process::Command::new(compiler)
            .arg("build")
            .arg(&project)
            .args(["--target", "wasm32", optimization, "--no-cache", "-o"])
            .arg(&wasm)
            .output()
            .unwrap();
        let label = format!("wasm32 {optimization}");
        if build.status.success() {
            let run = std::process::Command::new("node")
                .args(["-e", host])
                .arg(&wasm)
                .output()
                .unwrap();
            runs.push((label, run));
        } else {
            runs.push((format!("{label} build"), build));
        }
    }
    std::fs::remove_dir_all(&root).unwrap();
    for (label, run) in runs {
        assert!(
            run.status.success(),
            "{label}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&run.stdout), expected, "{label}");
    }
}
