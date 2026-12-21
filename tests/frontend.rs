use crate::common;

use tsuzuri::{analyze, analyze_modules, llvm};

#[test]
fn all_semantics_fixture_functions_lower_deterministically() {
    let source = include_str!("fixtures/Semantics.tz");
    let module = analyze(source).unwrap();
    let first = llvm::emit(&module, llvm::Entry::Library).unwrap();
    let second = llvm::emit(&module, llvm::Entry::Library).unwrap();
    assert_eq!(first, second);
    assert!(first.contains("call fastcc %tz.closure @tz.fn.Main.select_function"));
    assert!(first.contains("@llvm.fptosi.sat.i64.f64"));
}

common::slices!(deterministic_source_mutations_do_not_panic, 3:
    1 => deterministic_source_mutations_do_not_panic_1_of_3,
    2 => deterministic_source_mutations_do_not_panic_2_of_3,
    3 => deterministic_source_mutations_do_not_panic_3_of_3,
);

/// Slice `slice` of `slices` of the mutated sources: every slice generates all of them, in order, and analyzes its own.
fn deterministic_source_mutations_do_not_panic(slice: usize, slices: usize) {
    let originals = [
        "fn rec f(n: i64) -> i64 { if n == 0 { 1 } else { f(n - 1) } }",
        "record R { x: i64 } export fn f() -> i64 { let r = R { x: 1 }; r.x }",
        "fn f(x: [i64]) -> i64 { let a = [true, false]; if a[0] { x[1] } else { 0 } }",
        "fn id(x: i64) -> i64 { x } fn f() -> i64 { let g: fn(i64) -> i64 = id; 42 |> g }",
        "def add :: 'a -> 'a -> 'a\nfn add x y = x + y\ndef answer :: i32\nfn answer = add 20 22",
        "class C<'a> { def f :: 'a -> i64 }\ninstance C<bool> { fn f x = 1 }\nC.f true",
        "def add :: Add<'a> -> 'a -> 'a\nlet add = x -> y -> x + y\ndef answer :: i32\nfn answer = { let f = add 20; f 22 }",
        "def answer :: string\nfn answer = { let prefix = \"x\"; let f: string -> string = y -> prefix + y; f \"z\" }",
        "def f :: i64 -> [i32]\nfn f n = new [i32](n, i -> i as i32)",
        "def rec total :: i64 -> i64 -> i64\nfn rec total n sum = match n with | 0 -> sum | n when n > 0 -> total (n - 1) (sum + n) | _ -> sum",
        "let mut sum = 0\nfor i = 1 to 3 do { sum = sum + i as i64; }\nwhile sum < 8 do sum = sum + 1\nsum",
        "let f = \\(x, y) -> match x with | 0 | 1 -> y | _ -> x + y\nf (1, 2)",
        "def (|Even|_|) :: i64 -> bool\nfn (|Even|_|) n = n % 2 == 0\nmatch 2 with | Even as n when n > 0 -> n | _ -> 0",
        "union Maybe<'a> = None | Some of 'a\nmatch Some (true, [|1|]) with | Some (true, [||]) -> 0 | Some (_, x :: _) -> x | Some (false, _) -> 1 | None -> 2",
        "def bump :: ref mut i64 -> i64 -> unit\nfn bump r n = deref r = deref r + n\nlet mut x = 1\nbump (ref mut x) 2\nbump &mut x 3\nlet t = ref x\nlet u: &&i64 = &t\nderef t + *t",
    ];
    let mut seed = 0x1357_2468_u32;
    let mut sources = Vec::new();
    for original in originals {
        for _ in 0..500 {
            let mut bytes = original.as_bytes().to_vec();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let position = seed as usize % bytes.len();
                match seed % 3 {
                    0 => {
                        bytes.remove(position);
                    }
                    1 => {
                        bytes.insert(position, (32 + seed % 95) as u8);
                    }
                    _ => {
                        bytes[position] = (32 + seed % 95) as u8;
                    }
                }
            }
            sources.push(String::from_utf8(bytes).unwrap());
        }
    }
    // The inputs are generated in order above, so the set is the same on every run; only the analysis is spread over
    // the slices and their threads.
    let sources: Vec<&String> = common::slice(&sources, slice, slices).collect();
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8);
    std::thread::scope(|scope| {
        for worker in 0..workers {
            let sources = &sources;
            scope.spawn(move || {
                for source in sources.iter().skip(worker).step_by(workers) {
                    if let Ok(module) = analyze(source) {
                        llvm::emit(&module, llvm::Entry::Library).unwrap();
                    }
                }
            });
        }
    });
}

#[test]
fn warning_rendering_uses_source_path() {
    let helpers =
        "def pick :: bool -> i64\nfn pick b =\n    match b with\n    | _ -> 0\n    | true -> 1\n";
    let module =
        analyze_modules(&[("Helpers.tz", helpers), ("Main.tz", "Helpers.pick true")]).unwrap();
    let [warning] = module.warnings.as_slice() else {
        panic!("{:?}", module.warnings);
    };
    assert_eq!(warning.span.source, Some(0));
    assert_eq!(&helpers[warning.span.start..warning.span.end], "true");
    assert_eq!(
        warning.render_with_severity("warning", "Helpers.tz", helpers),
        "Helpers.tz:5:7: warning[W1003]: unreachable match arm; previous patterns already cover this arm\n  5 |     | true -> 1\n    |       ^"
    );
    assert!(
        warning
            .json_with_severity("warning", "Helpers.tz", helpers)
            .starts_with("{\"severity\":\"warning\",\"code\":\"W1003\",")
    );
}

#[test]
fn bench_became_a_reserved_word() {
    // G18 reserves `bench` for benchmark declarations; it was an identifier before.
    for source in [
        "let bench = 1\nbench + 1",
        "def bench :: i64 -> i64\nfn bench x = x",
        "def f :: i64 -> i64\nfn f bench = bench",
        "record R { bench: i64 }\n0",
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, "E0002", "{source}: {}", error.message);
    }
    assert_eq!(
        analyze_modules(&[("Bench.tz", "def f :: i64\nfn f = 1")])
            .unwrap_err()
            .code,
        "E1011"
    );
    analyze("let benchmark = 1\nlet benches = benchmark + 1\nbenches").unwrap();
}

#[test]
fn g69_leading_bitwise_and_shift_continuation_operators() {
    // Leading `|||`, `&&&`, `^^^`, `<<<`, `>>>` continue the preceding expression across newlines
    // without outer parentheses, in `let` bindings, indent blocks, `if` conditions, and `match` arms.
    let accepted = [
        "let word =\n    (1i32u)\n    ||| (2i32u <<< 8)\n    ||| (3i32u <<< 16)\nword\n",
        "let bits =\n    0xffi64\n    &&& 0x3fi64\n    ^^^ 0x0fi64\n    <<< 4\n    >>> 2\nbits\n",
        "def check :: i64 -> i64 -> i64\nfn check a b =\n    if (a\n        &&& b\n        ||| 1) != 0 then\n        a\n        ^^^ b\n    else\n        a\n        >>> 1\ncheck 12 10\n",
        // Critical boundary: leading `|||` inside a `match` arm continues the arm body, while a
        // following single `| Pattern ->` cleanly starts the next match arm.
        "union Tag = A | B\ndef pick :: Tag -> i64 -> i64 -> i64\nfn pick tag a b =\n    match tag with\n    | A -> a\n        ||| b\n        &&& 0xff\n    | B -> a\n        <<< 2\n        >>> 1\npick Tag.A 1 2\n",
        // Multiline indented arm body with leading `|||` followed by `| B ->`.
        "union Tag = A | B\ndef pick :: Tag -> i64 -> i64 -> i64\nfn pick tag a b =\n    match tag with\n    | A ->\n        a\n        ||| b\n    | B ->\n        a\n        ^^^ b\npick Tag.B 3 5\n",
    ];
    for source in accepted {
        let module =
            analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
        let ir = tsuzuri::llvm::emit(&module, tsuzuri::llvm::Entry::Console).unwrap();
        assert_eq!(
            ir,
            tsuzuri::llvm::emit(&module, tsuzuri::llvm::Entry::Console).unwrap()
        );
    }

    // Precedence across newlines matches single-line precedence: `a ||| b &&& c` == `a ||| (b &&& c)`.
    let multi = tsuzuri::parser::parse("let x =\n    1\n    ||| 2\n    &&& 3\nx\n").unwrap();
    let single = tsuzuri::parser::parse("let x = 1 ||| (2 &&& 3)\nx\n").unwrap();
    assert_eq!(
        tsuzuri::formatter::ast_fingerprint(multi),
        tsuzuri::formatter::ast_fingerprint(single)
    );

    // Single `|` at line start must remain rejected as a continuation so it never collides with `match`/`union`.
    let err = analyze("let x =\n    1\n    | 2\nx\n").expect_err("single leading pipe");
    assert_eq!(err.code, "E0002", "{}", err.message);
}

#[test]
fn g72_contextual_to_and_downto_in_fields_members_and_declarations() {
    // Record fields (including `to` as first field), record literal, update, named & anonymous
    // patterns, field projection, array element projection, deriving, and `downto`.
    let record_src = "\
record Edge { to: i32, from: i32, dist: i32, downto: i32 } deriving (Eq, Display)

let e = Edge { to: 2i32, from: 1i32, dist: 10i32, downto: 0i32 }
let e2 = { e with to = 3i32, downto: 1i32 }
let edges = [e, e2]
let d = match edges[1] with
    | Edge { to = dst, downto = dn, from = _, dist = _ } -> dst + dn
let { to = first_to, from = _, dist = _, downto = _ } = edges[0]
first_to + d + edges[0].to + edges[1].downto
";
    for edition in [
        tsuzuri::syntax::Edition::E2026,
        tsuzuri::syntax::Edition::E2027,
    ] {
        let module = tsuzuri::analyze_with_edition(record_src, edition)
            .unwrap_or_else(|e| panic!("{edition:?}\n{}: {}", e.code, e.message));
        for wasm in [false, true] {
            let ir =
                tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Console, wasm).unwrap();
            assert_eq!(
                ir,
                tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Console, wasm).unwrap()
            );
        }
    }

    // Edition 2027 mutable record field write (`e.to = ...`) and `ref mut e.to`.
    let mut_field = "\
record Edge { to: i32, dist: i32 }
let mut e = Edge { to: 1i32, dist: 5i32 }
e.to = 4i32
let r = ref mut e.to
deref r = 7i32
e.to
";
    tsuzuri::analyze_with_edition(mut_field, tsuzuri::syntax::Edition::E2027)
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));

    // Module `def`/`fn` and `class`/`instance` method named `to` / `downto`, accessed via `.to` / `.downto`.
    let step_class = "\
class Step<'a> {
    def to :: 'a -> i64
}
";
    let range_mod = "\
def to :: i64 -> i64
fn to n = n + 1
def downto :: i64 -> i64 = \\n -> n - 1
instance Step.Step<i64> {
    fn to n = n * 2
}
";
    let main_mod = "RangeMod.to 4 + RangeMod.downto 10 + Step.Step.to 3i64\n";
    let module = analyze_modules(&[
        ("Step.tt", step_class),
        ("RangeMod.tz", range_mod),
        ("Main.tz", main_mod),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(tsuzuri::llvm::emit(&module, tsuzuri::llvm::Entry::Console).is_ok());

    // Critical non-interference: `select` with `| send edge.to to ch -> ...` stays LL(1) unambiguous.
    let select_src = "\
record Edge { to: i64, dist: i64 }
let edge = Edge { to: 42i64, dist: 5i64 }
let ch: Channel<i64> = Channel.make 1
select
| send edge.to to ch -> 1
| default -> 0
";
    let module = analyze(select_src).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    assert!(tsuzuri::llvm::emit(&module, tsuzuri::llvm::Entry::Console).is_ok());

    // Critical non-interference: `for i = a to b` / `downto` still work (including `.to` bounds!)
    // across editions, and edition 2027 bare `..` (`E0004`) is unaffected.
    let counted_for = "\
record Span { from: i64, to: i64 }
let s = Span { from: 0, to: 5 }
let mut acc = 0
for i = s.from to s.to do
    acc = acc + i
for j = s.to downto s.from do
    acc = acc + j
acc
";
    for edition in [
        tsuzuri::syntax::Edition::E2026,
        tsuzuri::syntax::Edition::E2027,
    ] {
        tsuzuri::analyze_with_edition(counted_for, edition)
            .unwrap_or_else(|e| panic!("{edition:?}: {}: {}", e.code, e.message));
    }

    let bare_range_ed27 = "\
record Span { from: i64, to: i64 }
let s = Span { from: 0, to: 5 }
let mut acc = 0
for i in s.from .. s.to do
    acc = acc + i
acc
";
    let err = tsuzuri::analyze_with_edition(bare_range_ed27, tsuzuri::syntax::Edition::E2027)
        .expect_err(bare_range_ed27);
    assert_eq!(err.code, "E0004", "{}", err.message);

    // Bare expression/local variable `to` and `downto` remain reserved (`E0002`).
    for bad in ["let to = 1\nto\n", "let downto = 1\ndownto\n"] {
        let err = analyze(bad).expect_err(bad);
        assert_eq!(err.code, "E0002", "{bad}: {}", err.message);
    }
}

/// A57: the tokens `|?>` and `$`, the scope of `$`, and the forms they must not disturb.
#[test]
fn a57_optional_pipe_and_pipe_topic_syntax_and_diagnostics() {
    let code = |source: &str| {
        let error = analyze(source).expect_err(source).into_data();
        (error.code, error.kind, error.message)
    };

    // `$` outside the right-hand side of a pipeline is `pipe_topic_outside_pipeline` (`E1005`):
    // at the top level, in a `let`, and on the left of a stage.
    for source in [
        "$\n",
        "let x = $ + 1\nx\n",
        "def f :: i64 -> i64 = \\x -> x + $\nf 1\n",
        "def id :: i64 -> i64 = \\x -> x\n$ |> id\n",
    ] {
        let (code, kind, message) = code(source);
        assert_eq!(code, "E1005", "{source}\n{message}");
        assert_eq!(kind, Some("pipe_topic_outside_pipeline"), "{source}");
        assert_eq!(
            message, "'$' can only be used on the right-hand side of '|>' or '|?>'",
            "{source}"
        );
    }
    // The `$` of an inner right-hand side belongs to the inner stage: the outer stage here binds
    // none and applies its right side, which is no function (`call_non_function`).
    let (_, inner_only, _) = code("def id :: i64 -> i64 = \\x -> x\n1 |> (2 |> id $)\n");
    assert_eq!(inner_only, Some("call_non_function"));

    // A numbered placeholder is not a form of `$`.
    let (numbered_code, _, numbered) = code("def id :: i64 -> i64 = \\x -> x\n1 |> id $0\n");
    assert_eq!(numbered_code, "E0002", "{numbered}");
    assert_eq!(
        numbered,
        "'$0' is not a numbered placeholder; write '$' for the current pipeline value"
    );

    // `|?>` needs a `Maybe` on its left (`E1003`).
    for source in [
        "def id :: i64 -> i64 = \\x -> x\nlet n: i64 = 1\nn |?> id\n",
        "def id :: i64 -> i64 = \\x -> x\n1 |?> id\n",
    ] {
        let (not_maybe_code, _, not_maybe) = code(source);
        assert_eq!(not_maybe_code, "E1003", "{not_maybe}");
        assert!(
            not_maybe.contains("expected Maybe<'a> before '|?>', found"),
            "{not_maybe}"
        );
    }

    // String interpolation keeps its tokens, next to a topic and inside a stage.
    let accepted = [
        "let x = 3\nlet text = $\"v={x}\"\nlet bytes = u8$\"v={x}\"\ntext.length + bytes.length\n",
        "def show :: i64 -> string = \\n -> $\"n={n}\"\n(7 |> show $).length + (7 |> $\"{$}{$}\").length\n",
        // `|?>` and `|>` have one precedence and associate to the left, across leading lines.
        "def inc :: i64 -> i64 = \\x -> x + 1\ndef half :: i64 -> Maybe<i64> = \\x -> if x % 2 == 0 then Maybe.Some (x / 2) else Maybe.None\nlet r = 3\n    |> inc\n    |> half\n    |?> inc\n    |?> half $\n    |> Maybe.or 0\nr\n",
        // A match arm that follows a stage keeps its parse.
        "def pick :: Maybe<i64> -> i64 = \\m ->\n    match m |?> $ + 1 with\n    | Maybe.Some n -> n\n    | Maybe.None -> 0\npick (Maybe.Some 1)\n",
    ];
    for source in accepted {
        let module =
            analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
        let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
        assert_eq!(ir, llvm::emit(&module, llvm::Entry::Console).unwrap());
    }

    // `|` followed by a hole is still `|` and a hole: only the three characters `|?>` in a row
    // are the new token.
    let (hole_code, _, hole) = code("let y = 1 |?z\ny\n");
    assert_eq!(hole_code, "E1030", "{hole}");
    let (spaced_code, _, spaced) = code("def id :: i64 -> i64 = \\x -> x\nMaybe.Some 1 |? > id\n");
    assert_ne!(spaced_code, "E1003", "{spaced}");

    // A stage without `$` is the pipe it always was: the same tree as before A57.
    let plain =
        tsuzuri::parser::parse("def f :: i64 -> i64 = \\x -> x\nlet y = 1 |> f\ny\n").unwrap();
    let debug = format!("{plain:?}");
    assert!(debug.contains("Binary(Pipe"), "{debug}");
    assert!(!debug.contains("OptionalPipe"), "{debug}");
    // `a |> b |?> c |> d` is `((a |> b) |?> c) |> d`.
    let mixed = tsuzuri::parser::parse(
        "def f :: i64 -> Maybe<i64> = \\x -> Maybe.Some x\ndef g :: i64 -> i64 = \\x -> x\nlet y = 1 |> f |?> g |> Maybe.or 0\ny\n",
    )
    .unwrap();
    let grouped = tsuzuri::parser::parse(
        "def f :: i64 -> Maybe<i64> = \\x -> Maybe.Some x\ndef g :: i64 -> i64 = \\x -> x\nlet y = ((1 |> f) |?> g) |> Maybe.or 0\ny\n",
    )
    .unwrap();
    assert_eq!(
        tsuzuri::formatter::ast_fingerprint(mixed),
        tsuzuri::formatter::ast_fingerprint(grouped)
    );
}

/// A59: the checker decides that a stage with `$` takes its left side as a place. The syntax
/// tree, the scope of `$` and its diagnostics are those of A57.
#[test]
fn a59_place_stage_keeps_the_syntax_and_the_scope_of_the_topic() {
    const LEN: &str = "def len :: ref string -> i64 = \\s -> s.length\n";
    // The parser writes the same block for an immutable and for a `let mut` left side.
    for binding in ["let", "let mut"] {
        let source = format!("{LEN}{binding} s = \"ab\"\nlet n = s |> len $\nn\n");
        let debug = format!("{:?}", tsuzuri::parser::parse(&source).unwrap());
        let block = debug.rfind("Block {").expect("the stage is a block");
        assert!(
            debug[block..].starts_with("Block { bindings: [Binding { name: Ident { text: \"$\""),
            "{debug}"
        );
        assert!(!debug.contains("Binary(Pipe"), "{debug}");
    }

    // Outside the right side of a stage `$` is unbound, also after a place stage and on its left.
    for source in [
        "let s = \"ab\"\nlet n = s |> len $\nn + len $\n",
        "let s = \"ab\"\n$ |> len $\n",
    ] {
        let error = analyze(&format!("{LEN}{source}"))
            .expect_err(source)
            .into_data();
        assert_eq!(error.code, "E1005", "{source}\n{}", error.message);
        assert_eq!(error.kind, Some("pipe_topic_outside_pipeline"), "{source}");
    }
    let numbered = analyze(&format!("{LEN}let s = \"ab\"\ns |> len $0\n"))
        .expect_err("a numbered placeholder")
        .into_data();
    assert_eq!(numbered.code, "E0002", "{}", numbered.message);

    // Place stages, a nested one, a stage on a value and a capture lower deterministically.
    for source in [
        "let s = \"ab\"\n(s |> len $) + (s |> ($ |> len $)) + (\"abc\" |> len $) + s.length\n",
        "let s = \"ab\"\nlet f = s |> (\\extra -> len $ + extra)\nf 1\n",
    ] {
        let source = format!("{LEN}{source}");
        let module =
            analyze(&source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
        let ir = llvm::emit(&module, llvm::Entry::Console).unwrap();
        assert_eq!(ir, llvm::emit(&module, llvm::Entry::Console).unwrap());
    }

    // A58: `$::<...>` is rejected as `call_non_function` (`E1005`) both when `$` is a bound local
    // and when `$` resolves to an immutable place.
    for source in [
        "1 |> $::<i64>\n",
        "let s = \"ab\"\ns |> $::<i64>\n",
        "let m = Maybe.Some \"ab\"\nm |?> $::<i64>\n",
    ] {
        let error = analyze(source).expect_err(source).into_data();
        assert_eq!(error.code, "E1005", "{source}\n{}", error.message);
        assert_eq!(error.kind, Some("call_non_function"), "{source}");
    }
}

/// G99: passing a generic call result directly to a borrowed parameter (`Debug.print`, user
/// `ref 'a` / `ref T` functions) resolves the call's type variable as a value and borrows the
/// temporary, matching a `let`-bound call result.
#[test]
fn g99_generic_call_result_as_borrowed_argument_borrows_temporary() {
    use std::{fs, path::Path, path::PathBuf, process::Command};
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/scratch/g99");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let _guard = Scratch(root.clone());

    let main_tz = root.join("Main.tz");
    let program = "\
def mono_inc :: i64 -> i64 = \\n -> n + 1
def id_val :: own 'a -> 'a = \\x -> x
def borrow_i64 :: ref i64 -> i64 = \\p -> (deref p) * 10
def borrow_poly :: ref 'a -> i64 = \\_ -> 1
def pick_ref :: bool -> ref 'a -> ref 'a -> ref 'a = \\cond a b -> if cond then a else b

def main :: unit -> i32 = \\() ->
    let m = Maybe.Some 5
    Debug.print (Maybe.or 0 m)
    let shown = Maybe.or 0 m
    Debug.print shown
    Debug.print (shown + 1)
    Debug.print (mono_inc 6)
    let ms = Maybe.Some (\"he\" + \"llo\")
    let s_len = String.len (Maybe.or \"\" ms)
    let b1 = borrow_i64 (Maybe.or 0i64 (Maybe.Some 7i64))
    let b2 = borrow_poly (Maybe.or 0 m)
    let b3 = borrow_poly (id_val (\"a\" + \"b\"))
    let x = 9i64
    let y = 4i64
    let chosen = borrow_i64 (pick_ref true (ref x) (ref y))
    do! IO.puts ($\"{s_len} {b1} {b2} {b3} {chosen}\")
    0
";
    fs::write(&main_tz, program).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["run", "--no-cache", "-O0"])
        .arg(&main_tz)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
        "5\n5\n6\n7\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        "5 70 1 1 90\n"
    );
}

/// GA34: a lambda passed to the function on the right of `|>` is checked after the left operand
/// has decided the types that the function's `Iterator` constraint gives, as in the direct call:
/// the items of `Iter.slice (ref xs)` are `ref i64`, so `deref v` is accepted. A bound iterator
/// passed directly (`Iter.fold f 0 it`) gives them too. Each form prints what its direct call does.
#[test]
fn ga34_pipeline_lambdas_take_the_item_type_of_the_left_operand() {
    use std::{fs, path::Path, path::PathBuf, process::Command};
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/scratch/ga34-run");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let _guard = Scratch(root.clone());

    let main_tz = root.join("Main.tz");
    let program = "\
record P { x: i64 }

def main :: unit -> i32 = \\() ->
    let xs = [1, 2, 3, 4]
    let direct = Iter.fold (\\acc v -> acc + deref v) 0 (Iter.slice (ref xs))
    let piped = Iter.slice (ref xs) |> Iter.fold (\\acc v -> acc + deref v) 0
    let it = Iter.slice (ref xs)
    let bound = it |> Iter.fold (\\acc v -> acc + deref v) 0
    let it_direct = Iter.slice (ref xs)
    let bound_direct = Iter.fold (\\acc v -> acc + deref v) 0 it_direct
    Iter.each (\\v -> Debug.print (deref v)) (Iter.slice (ref xs))
    Iter.slice (ref xs) |> Iter.each (\\v -> Debug.print (deref v))
    let any_direct = Iter.any (\\v -> deref (deref v) == 3) (Iter.slice (ref xs))
    let any_piped = Iter.slice (ref xs) |> Iter.any (\\v -> deref (deref v) == 3)
    let map_direct = Iter.fold (\\acc v -> acc + v) 0 (Iter.map (\\v -> deref v * 2) (Iter.slice (ref xs)))
    let map_piped = Iter.slice (ref xs) |> Iter.map (\\v -> deref v * 2) |> Iter.fold (\\acc v -> acc + v) 0
    let annotated = Iter.slice (ref xs) |> Iter.fold (\\acc (v: ref i64) -> acc + deref v) 0
    let filtered = Iter.range 0 4 |> Iter.filter (\\v -> deref v > 1) |> Iter.fold (\\acc v -> acc + v) 0
    let ps = [P { x: 1 }, P { x: 2 }, P { x: 3 }, P { x: 4 }]
    let fields = ps |> Array.foldr (\\acc p -> acc + p.x) 0
    do! IO.puts ($\"{direct} {piped} {bound} {bound_direct} {any_direct} {any_piped} {map_direct} {map_piped} {annotated} {filtered} {fields}\")
    0
";
    fs::write(&main_tz, program).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["run", "--no-cache", "-O0"])
        .arg(&main_tz)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    // 1 + 2 + 3 + 4 = 10, `3` is among the items, 2 + 4 + 6 + 8 = 20, and `Iter.range 0 4` keeps
    // 2 + 3 = 5 past the filter.
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        "10 10 10 10 true true 20 20 10 5 10\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
        "1\n2\n3\n4\n1\n2\n3\n4\n"
    );
}

/// GA33: an iterator adapter written directly as the argument of another function with an
/// `Iterator` constraint (`Iter.count (Iter.zip (Iter.range 0 4) (Iter.range 0 3))`) gives what the
/// same adapter bound by `let` first gives. Before, the call at the end of the adapter's first
/// argument solved the outer function's item type while the adapter's last argument was still
/// unknown, and reported `E1005 no Iterator instance for Iter.Zip<Iter.RangeIter, an undetermined
/// type>`. A value that has no `Iterator` instance still fails with `E1005`.
#[test]
fn ga33_adapters_written_as_arguments_count_like_their_let_forms() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let declarations = r#"record T {
    value: i64
}

record TI {
    remaining: i64,
    tag: i64
}

instance Iterator<TI, T> {
    fn next self =
        if self.remaining <= 0 then Maybe.None
        else
            let v = self.remaining
            deref self = TI { remaining: v - 1, tag: self.tag }
            Maybe.Some (T { value: v })
}

def tag :: unit -> i64 = \() -> 1

def pairs_with :: Iterator<'it, 'b> => own 'it -> i64 = \it -> Iter.count (Iter.zip (Iter.range 0 3) it)
"#;
    let tests = r#"
test "the two forms of the ticket that failed with E1005 count the shorter iterator" =
    let xs = [10, 20, 30]
    let direct_range = Iter.count (Iter.zip (Iter.range 0 4) (Iter.range 0 3))
    let direct_slice = Iter.count (Iter.zip (Iter.slice (ref xs)) (Iter.slice (ref xs)))
    Test.is_true (direct_range == 3 && direct_slice == 3)

test "a call first and a local or a constrained parameter last, as an argument" =
    let b = Iter.range 0 3
    Test.is_true (Iter.count (Iter.zip (Iter.range 0 4) b) == 3 && pairs_with (Iter.range 0 2) == 2)

test "the forms that passed give the same counts" =
    let z = Iter.zip (Iter.range 0 4) (Iter.range 0 3)
    let bound = Iter.count z
    let a = Iter.range 0 4
    let local_first = Iter.count (Iter.zip a (Iter.range 0 3))
    let pa = Iter.range 0 4
    let pb = Iter.range 0 3
    let piped = pa |> Iter.zip pb |> Iter.count
    let mut looped = 0
    for (_, _) in Iter.zip (Iter.range 0 4) (Iter.range 0 3) do looped += 1
    let chained = Iter.count (Iter.chain (Iter.range 0 4) (Iter.range 0 3))
    Test.is_true (bound == 3 && local_first == 3 && piped == 3 && looped == 3 && chained == 7)

test "the pairs and a callback over them" =
    let pairs = Iter.to_array (Iter.zip (Iter.range 1 5) (Iter.range 10 12))
    let folded = Iter.fold (\acc (x, y) -> acc + x * 10 + y) 0 (Iter.zip (Iter.range 0 4) (Iter.range 0 3))
    Test.is_true (pairs == [(1, 10), (2, 11)] && folded == 0 + 11 + 22)

test "Iter.filter over a record literal with a call in a field" =
    let with_call = Iter.count (Iter.filter (\(t: ref T) -> t.value % 2 == 0) (TI { remaining: 6, tag: tag () }))
    let with_literal = Iter.count (Iter.filter (\(t: ref T) -> t.value % 2 == 0) (TI { remaining: 6, tag: 1 }))
    Test.is_true (with_call == 3 && with_literal == 3)
"#;
    let source = format!("{declarations}{tests}");
    analyze(&source).unwrap_or_else(|error| panic!("2026\n{error:?}"));
    let module = tsuzuri::analyze_with_edition(&source, tsuzuri::syntax::Edition::LATEST)
        .unwrap_or_else(|error| panic!("{error:?}"));
    let report = run_tests(
        &module,
        &TestOptions {
            target: Target::Native,
            ..Default::default()
        },
    )
    .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    assert_eq!(report.results.len(), 5);
    for result in &report.results {
        assert!(
            result.failure.is_none(),
            "'{}': {:?}\n{}",
            result.case.name,
            result.failure,
            result.output
        );
    }

    for body in [
        "Iter.count (Iter.zip (Iter.range 0 4) true)",
        "Iter.count (Iter.zip true (Iter.range 0 4))",
        "Iter.count (Iter.zip (Iter.range 0 4) \"text\")",
        "Iter.zip 5 (Iter.range 0 3)",
        "Iter.count (Iter.filter (\\(t: ref T) -> t.value % 2 == 0) (T { value: tag () }))",
        // A type parameter without an `Iterator` constraint
        "def unbounded :: own 'it -> i64 = \\it -> Iter.count (Iter.zip (Iter.range 0 3) it)\n0",
    ] {
        let source = format!("{declarations}\n{body}\n");
        let error = analyze(&source).expect_err(body);
        assert_eq!(error.code, "E1005", "{body}\n{}", error.message);
    }
}

/// GA50: piping an explicit `ref mut` borrow of an iterator with an open literal element type
/// (`Iter.slice (ref xs)` over untyped `[1, 2, 3, 4]`) into `Iter.next` or `Iterator.next` must
/// reborrow instead of matching the reference directly against `?it` in `literal_match`.
#[test]
fn piped_explicit_borrow_of_iterator_reborrows_like_direct_call() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let source = r#"
def first :: own Maybe<ref i32> -> i32
fn first m =
    match m with
    | Maybe.Some v -> deref v
    | Maybe.None -> 0

def first_val :: own Maybe<i32> -> i32
fn first_val m =
    match m with
    | Maybe.Some v -> v
    | Maybe.None -> 0

test "piped ref mut slice iterator via Iter.next" =
    let xs = [1, 2, 3, 4]
    let mut it = Iter.slice (ref xs)
    let a = ref mut it |> Iter.next
    Test.is_true (first a == 1)

test "bound ref mut slice iterator piped via Iter.next" =
    let xs = [1, 2, 3, 4]
    let mut it = Iter.slice (ref xs)
    let r = ref mut it
    let a = r |> Iter.next
    Test.is_true (first a == 1)

test "direct call Iter.next on ref mut slice iterator" =
    let xs = [1, 2, 3, 4]
    let mut it = Iter.slice (ref xs)
    let a = Iter.next (ref mut it)
    Test.is_true (first a == 1)

test "piped ref mut repeat_n iterator via Iter.next" =
    let x = 5
    let mut it = Iter.repeat_n 3 x
    let a = ref mut it |> Iter.next
    Test.is_true (first_val a == 5)

test "piped ref mut slice iterator via Iterator.next" =
    let xs = [1, 2, 3, 4]
    let mut it = Iter.slice (ref xs)
    let a = ref mut it |> Iterator.next
    Test.is_true (first a == 1)
"#;
    for edition in [
        tsuzuri::syntax::Edition::E2027,
        tsuzuri::syntax::Edition::LATEST,
    ] {
        let module = tsuzuri::analyze_with_edition(source, edition)
            .unwrap_or_else(|error| panic!("{edition:?}\n{error:?}"));
        let report = run_tests(
            &module,
            &TestOptions {
                target: Target::Native,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{edition:?}: {}: {}", error.code, error.message));
        assert_eq!(report.results.len(), 5);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "{edition:?} '{}': {:?}\n{}",
                result.case.name,
                result.failure,
                result.output
            );
        }
    }
}
