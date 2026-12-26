//! A20 Phase 5: `@terminates`, a structural sufficient condition: no `while`, no recursion, no
//! built-in function that waits for an outside event, and no call that the analysis cannot follow.

use tsuzuri::analyze;

const MAIN: &str = "def main :: unit -> i32 = \\() -> 0\n";

fn verdict(prelude: &str, function: &str) -> Result<(), (String, Option<&'static str>)> {
    let source = format!("{prelude}@terminates\n{function}\n{MAIN}");
    match analyze(&source) {
        Ok(_) => Ok(()),
        Err(error) => {
            assert_eq!(error.code, "E1031", "{source}\n{}", error.message);
            Err((error.message.clone(), error.kind))
        }
    }
}

#[test]
fn terminates_accepts_for_loops_and_acyclic_calls() {
    let prelude = "def square :: i64 -> i64 = \\x -> x * x\n";
    verdict(prelude, "def f :: ref [i64] -> i64 = \\xs ->\n    let mut sum = 0\n    for x in xs do\n        sum = sum + square x\n    for i in 0 .. 10 do\n        sum = sum + i\n    sum").unwrap();
    verdict(
        "",
        "def f :: ref [i64] -> i64 = \\xs -> Array.sum xs + Array.fold (\\a x -> a + x) 0 xs",
    )
    .unwrap();
}

#[test]
fn terminates_rejects_while() {
    let (message, kind) = verdict(
        "",
        "def f :: i64 -> i64 = \\n ->\n    let mut i = n\n    while i > 0 do\n        i = i - 1\n    i",
    )
    .unwrap_err();
    assert_eq!(kind, Some("effect_diverge_in_terminates"));
    assert!(
        message.contains("contains a 'while' loop, which may not terminate"),
        "{message}"
    );
}

#[test]
fn terminates_rejects_self_tail_recursion_and_mutual_recursion() {
    let (message, _) = verdict(
        "",
        "def rec count :: i64 -> i64 = \\n -> if n <= 0 then 0 else count (n - 1)",
    )
    .unwrap_err();
    assert!(
        message.contains("this expression is recursive (through 'Main.count' -> 'Main.count')"),
        "{message}"
    );
    let prelude = "def rec ping :: i64 -> i64 = \\n -> if n <= 0 then 0 else pong (n - 1)\nand pong :: i64 -> i64 = \\n -> ping n\n";
    let (message, _) = verdict(prelude, "def f :: i64 -> i64 = \\n -> ping n").unwrap_err();
    assert!(
        message.contains(
            "this call reaches 'Main.ping', which is recursive (through 'Main.ping' -> 'Main.pong')"
        ),
        "{message}"
    );
}

#[test]
fn terminates_rejects_blocking_builtins() {
    let (message, kind) = verdict(
        "",
        "def f :: unit -> IO<Result<string, Os.Error>> = \\() -> File.reads \"a.txt\"",
    )
    .unwrap_err();
    assert_eq!(kind, Some("effect_diverge_in_terminates"), "{message}");
    assert!(
        message.contains("waits for an event outside the program"),
        "{message}"
    );
}

#[test]
fn terminates_rejects_unknown_callees() {
    let prelude = "record Box { run: i64 -> i64 }\n";
    let (message, kind) =
        verdict(prelude, "def f :: ref Box -> i64 -> i64 = \\b x -> b.run x").unwrap_err();
    assert_eq!(kind, Some("effect_unknown_callee"));
    assert!(
        message.contains("runs a function value that its caller can choose"),
        "{message}"
    );
}

#[test]
fn terminates_rejects_extern_calls() {
    let prelude = "extern \"abs\" def c_abs :: i32 -> i32\n";
    let (message, kind) = verdict(prelude, "def f :: i32 -> i32 = \\n -> c_abs n").unwrap_err();
    assert_eq!(kind, Some("effect_extern_in_attribute"));
    assert!(message.contains("reaches the extern function"), "{message}");
}

#[test]
fn terminates_rejects_recursion_through_function_values() {
    let reject = |label: &str, source: &str| {
        let error = tsuzuri::analyze_current(&format!("{source}\n{MAIN}"))
            .expect_err(&format!("{label}: expected E1031\n{source}"));
        assert_eq!(error.code, "E1031", "{label}: {}", error.message);
        assert_eq!(
            error.kind,
            Some("effect_diverge_in_terminates"),
            "{label}: {}",
            error.message
        );
    };

    for (label, source) in [
        (
            "record self-calling field",
            "record Loop { step: ref Loop -> i64 -> i64 }\n\
             @terminates\n\
             def spin :: i64 -> i64 = \\n ->\n\
                 let knot = Loop { step: \\self k -> self.step self (k + 1) }\n\
                 knot.step knot n\n",
        ),
        (
            "union self-calling payload",
            "union State = | Idle of (State -> i64 -> i64) | Busy of (State -> i64 -> i64)\n\
             @terminates\n\
             def spin :: i64 -> i64 = \\n ->\n\
                 let s = Idle (\\st k -> match st with | Idle f -> f st (k + 1) | Busy f -> f st (k + 1))\n\
                 match s with | Idle f -> f s n | Busy f -> f s n\n",
        ),
        (
            "Maybe/Vec/Array containers",
            "record Loop { f: Maybe<ref Loop -> i64> }\n\
             @terminates\n\
             def spin :: unit -> i64 = \\() ->\n\
                 let knot = Loop { f: Some (\\self -> match self.f with | Some g -> g self | None -> 0) }\n\
                 match knot.f with | Some g -> g (ref knot) | None -> 0\n",
        ),
        (
            "generic union",
            "union Rec<'a> = | Fold of (Rec<'a> -> 'a)\n\
             @terminates\n\
             def spin :: unit -> i64 = \\() ->\n\
                 let r = Fold (\\self -> match self with | Fold f -> f self)\n\
                 match r with | Fold f -> f r\n",
        ),
        (
            "pure self-calling field",
            "record Loop { step: pure (ref Loop -> i64 -> i64) }\n\
             @terminates\n\
             def spin :: i64 -> i64 = \\n ->\n\
                 let knot = Loop { step: \\self k -> self.step self (k + 1) }\n\
                 knot.step knot n\n",
        ),
        (
            "Owned.Function self-calling field",
            "record Loop { step: Owned.Function<(Arc<Loop> * i64), i64> }\n\
             @terminates\n\
             def spin :: i64 -> i64 = \\n ->\n\
                 let knot = Arc.new (Loop { step: Owned.function (\\(self, k) -> Owned.call (ref (Arc.get (ref self)).step) (Arc.share (ref self), k + 1)) })\n\
                 Owned.call (ref (Arc.get (ref knot)).step) (Arc.share (ref knot), n)\n",
        ),
        (
            "mutual return-then-param cycle (Ping/Pong)",
            "record Ping { make: i64 -> Pong }\n\
             record Pong { run: ref Ping -> i64 -> i64 }\n\
             @terminates\n\
             def spin :: i64 -> i64 = \\n ->\n\
                 let p = Ping { make: \\_ -> Pong { run: \\self k -> (self.make k).run self (k + 1) } }\n\
                 (p.make 0).run (ref p) n\n",
        ),
        (
            "Arc.new_cyclic holding a function",
            "record Node { run: i64 -> i64 }\n\
             @terminates\n\
             def spin :: i64 -> i64 = \\n ->\n\
                 let node: Arc<Node> = Arc.new_cyclic (\\weak -> Node { run: \\k -> match Arc.upgrade weak with | Some node -> node.run (k + 1) | None -> 0 })\n\
                 node.run n\n",
        ),
        (
            "partial application",
            "record Loop { step: ref Loop -> i64 -> i64 }\n\
             @terminates\n\
             def spin :: i64 -> i64 = \\n ->\n\
                 let knot = Loop { step: \\self k ->\n\
                     let g = self.step self\n\
                     g (k + 1) }\n\
                 knot.step knot n\n",
        ),
        (
            "pipe into partial application",
            "record Loop { step: ref Loop -> i64 -> i64 }\n\
             @terminates\n\
             def spin :: i64 -> i64 = \\n ->\n\
                 let knot = Loop { step: \\self k -> (k + 1) |> self.step self }\n\
                 knot.step knot n\n",
        ),
        (
            "composition with self-calling field",
            "record Loop { run: ref Loop -> i64 }\n\
             def inc :: i64 -> i64 = \\x -> x + 1\n\
             @terminates\n\
             def spin :: unit -> i64 = \\() ->\n\
                 let knot = Loop { run: \\self -> (self.run >> inc) self }\n\
                 knot.run knot\n",
        ),
        (
            "Maybe.map over self-calling callback",
            "record Loop { run: ref Loop -> i64 }\n\
             @terminates\n\
             def spin :: unit -> i64 = \\() ->\n\
                 let knot = Loop { run: \\self -> Maybe.or 0 (Maybe.map (\\f -> f self) (Some self.run)) }\n\
                 knot.run knot\n",
        ),
        (
            "Array.fold over self-calling callback",
            "record Loop { run: ref Loop -> i64 }\n\
             @terminates\n\
             def spin :: unit -> i64 = \\() ->\n\
                 let knot = Loop { run: \\self -> Array.fold (\\acc f -> acc + f self) 0 [self.run] }\n\
                 knot.run knot\n",
        ),
        (
            "Array.init over self-calling callback",
            "record Loop { run: ref Loop -> i64 }\n\
             @terminates\n\
             def spin :: unit -> i64 = \\() ->\n\
                 let knot = Loop { run: \\self -> (Array.init 1 (\\_ -> self.run self))[0] }\n\
                 knot.run knot\n",
        ),
        // Note (GC36): bare `Arc<Channel<(i64 -> i64)>>` previously failed only due to the
        // false self-recursion in `Channel.Drop` (fixed by GC36); GC35 checks hidden drops
        // and calls of functions received from channels.
    ] {
        reject(label, source);
    }

    // Non-self-calling function values stay accepted under `@terminates`.
    tsuzuri::analyze_current(
        r#"record Ops { run: i64 -> i64 }
union Gen = | Done | More of (i64 -> Gen)
record Node { value: i64, me: Arc.Weak<Node> }
record Parser { run: ref string -> i64 -> Maybe<(i64 * i64)> }
record Cont { run: (ref Cont -> i64) -> i64 }

def square :: i64 -> i64 = \n -> n * n

@terminates
def stored :: i64 -> i64 = \n ->
    let ops = Ops { run: \k -> {
        let inner = Ops { run: \j -> j * 2 };
        inner.run k + 1
    } }
    ops.run n

@terminates
def table :: i64 -> i64 = \n ->
    let fs = [square, \k -> k + 1]
    let mut sum = fs[0] n
    for f in fs do
        sum = sum + f n
    Array.fold (\total f -> total + f n) sum fs

@terminates
def pipes :: i64 -> i64 = \n -> n |> (square >> square)

@terminates
def nested :: ref [[i64]] -> i64 = \rows ->
    let doubled = Array.map (\row -> Array.map (\x -> x * 2) row) rows
    doubled.length

@terminates
def generate :: i64 -> i64 = \n ->
    let gen = More (\k -> if k > 2 then Done else More (\_ -> Done))
    match gen with
    | Done -> 0
    | More next -> match next n with | Done -> 1 | More _ -> 2

@terminates
def linked :: i64 -> i64 = \n ->
    let node = Arc.new_cyclic (\weak -> Node { value: n, me: weak })
    node.value

@terminates
def parse_once :: ref string -> i64 = \s ->
    let p = Parser { run: \_ pos -> Some (pos, 1) }
    match p.run s 0 with | Some (_, v) -> v | None -> 0

@terminates
def even_cont :: unit -> i64 = \() ->
    let c = Cont { run: \k -> k (ref (Cont { run: \_ -> 0 })) }
    c.run (\_ -> 1)

def main :: unit -> i32 = \() ->
    do! IO.puts $"{stored 3} {table 3} {pipes 3} {nested (ref [[1], [2, 3]])} {generate 3} {linked 3}"
    0
"#,
    )
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}

/// GC36: non-recursive `Drop` implementations that read their argument are not self-recursive;
/// a `Drop` containing `while` still fails `@terminates`.
#[test]
fn terminates_checks_real_drop_effects_without_false_recursion() {
    tsuzuri::analyze_current(
        r#"record Guard { level: i64 }
instance Drop<Guard> {
    fn drop g = assert (g.level >= 0)
}

@terminates
def discard :: own Guard -> i64 = \_g -> 0

@terminates
def drop_channel :: own Channel<i64> -> i64 = \_ch -> 0

def main :: unit -> i32 = \() -> 0
"#,
    )
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));

    let err = tsuzuri::analyze_current(
        r#"record Spin { n: i64 }
instance Drop<Spin> {
    fn drop s =
        let mut i = s.n
        while i > 0 do
            i = i - 1
}

@terminates
def discard :: own Spin -> i64 = \_s -> 0

def main :: unit -> i32 = \() -> 0
"#,
    )
    .unwrap_err();
    assert_eq!(err.code, "E1031", "{}", err.message);
    assert_eq!(err.kind, Some("effect_diverge_in_terminates"));
}
