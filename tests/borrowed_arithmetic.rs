use tsuzuri::{analyze, llvm};

fn rejects(source: &str, code: &str) -> String {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, code, "{source}\n{}", error.message);
    error.into_data().message
}

fn emits(source: &str) -> [String; 2] {
    let module = analyze(source).unwrap_or_else(|error| {
        panic!("{source}\n{}: {}", error.code, error.message);
    });
    [false, true].map(|wasm| {
        let ir = llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap();
        assert_eq!(
            ir,
            llvm::emit_target(&module, llvm::Entry::Library, wasm).unwrap(),
            "{source}: IR is deterministic"
        );
        assert!(
            llvm::duplicate_declarations(&ir).is_empty(),
            "{source}: declarations"
        );
        ir
    })
}

const VEC_BUF: &str = "\
record Vec2Buf { items: [i64] }
instance Add<Vec2Buf> {
    fn add left right = Vec2Buf { items: [left.items[0] + right.items[0], left.items[1] + right.items[1]] }
}
instance Sub<Vec2Buf> {
    fn sub left right = Vec2Buf { items: [left.items[0] - right.items[0], left.items[1] - right.items[1]] }
}
instance Mul<Vec2Buf> {
    fn mul left right = Vec2Buf { items: [left.items[0] * right.items[0], left.items[1] * right.items[1]] }
}
instance Div<Vec2Buf> {
    fn div left right = Vec2Buf { items: [left.items[0] / right.items[0], left.items[1] / right.items[1]] }
}
instance Rem<Vec2Buf> {
    fn rem left right = Vec2Buf { items: [left.items[0] % right.items[0], left.items[1] % right.items[1]] }
}
instance Pow<Vec2Buf> {
    fn pow left right = Vec2Buf { items: [left.items[0] ** right.items[0], left.items[1] ** right.items[1]] }
}
instance Neg<Vec2Buf> {
    fn neg value = Vec2Buf { items: [-value.items[0], -value.items[1]] }
}
";

#[test]
fn noncopy_operators_borrow_without_moving() {
    // BigInt operands stay live across repeated expressions.
    emits(
        "let a = 100000000000000000000I\n\
         let b = 200000000000000000000I\n\
         let c = a + b\n\
         let d = (a - b) * c\n\
         let e = d / b + (c % a) + (-a) + (2I ** 3I)\n\
         BigInt.compare (ref a) (ref b) + BigInt.compare (ref c) (ref e)",
    );

    // Non-Copy user record: repeated use, self-operation `a + a`, nested temporaries, direct `Add.add`.
    emits(&format!(
        "{VEC_BUF}\
         let a = Vec2Buf {{ items: [10, 20] }}\n\
         let b = Vec2Buf {{ items: [3, 4] }}\n\
         let c = a + b\n\
         let same = a + a\n\
         let nested = (a + b) * (a - b) + (c / b) + (c % b) + (-a) + (a ** b)\n\
         let direct = Add.add a b\n\
         let neg_direct = Neg.neg a\n\
         a.items[0] + b.items[0] + c.items[0] + same.items[0] + nested.items[0] + direct.items[0] + neg_direct.items[0]"
    ));

    // First-class method value and partial application still work on non-Copy types via adapter.
    emits(&format!(
        "{VEC_BUF}\
         let f: Vec2Buf -> Vec2Buf -> Vec2Buf = Add.add\n\
         let r = f (Vec2Buf {{ items: [1, 2] }}) (Vec2Buf {{ items: [3, 4] }})\n\
         let add_one = Add.add (Vec2Buf {{ items: [5, 6] }})\n\
         let r2 = add_one (Vec2Buf {{ items: [7, 8] }})\n\
         r.items[0] + r2.items[1]"
    ));
}

#[test]
fn generic_arithmetic_monomorphizes_for_scalars_and_noncopy_types() {
    emits(&format!(
        "{VEC_BUF}\
         def double_plus :: Add<'a> => own 'a -> own 'a -> 'a\n\
         fn double_plus x y = (x + y) + x\n\
         let v = double_plus (Vec2Buf {{ items: [1, 2] }}) (Vec2Buf {{ items: [3, 4] }})\n\
         let n = double_plus 10 20\n\
         let b = double_plus 100I 200I\n\
         v.items[0] + n + BigInt.compare (ref b) (ref 400I)"
    ));
}

#[test]
fn borrowed_arithmetic_enforces_borrow_conflicts() {
    // Mutating the left operand inside the right operand conflicts with its shared borrow.
    rejects(
        &format!(
            "{VEC_BUF}\
             let mut a = Vec2Buf {{ items: [1, 2] }}\n\
             let b = Vec2Buf {{ items: [3, 4] }}\n\
             let c = a + {{ a = b; a }}\n\
             c.items[0]"
        ),
        "E1014",
    );

    // Reading via `+` while an exclusive borrow is live is E1014.
    rejects(
        &format!(
            "{VEC_BUF}\
             let mut a = Vec2Buf {{ items: [1, 2] }}\n\
             let b = Vec2Buf {{ items: [3, 4] }}\n\
             let r = ref mut a\n\
             let c = a + b\n\
             r.items.length + c.items[0]"
        ),
        "E1014",
    );

    // GD64: left operand carrying function values must stay borrowed while evaluating RHS of `+`.
    let gd64_plus = "\
record Rule { name: string, accepts: i64 -> bool }
instance Add<Rule> {
    fn add a b = Rule { name: $\"{a.name}{b.name}\", accepts: a.accepts }
}
def make :: i64 -> Rule = \\n ->
    Rule { name: $\"a rule name that is longer than the inline buffer {n}\", accepts: \\x -> x > 3 }
def rename :: own Rule -> Rule = \\rule ->
    Rule { name: strdup (String.trim (ref rule.name)), accepts: rule.accepts }
export def plus :: i64 -> i64 = \\n ->
    let rule = make n
    let both = rule + rename rule
    if both.name == $\"{(make n).name}{(make n).name}\" then 1 else 0
";
    let err = tsuzuri::analyze_with_edition(gd64_plus, tsuzuri::syntax::Edition::E2028)
        .expect_err("gd64 plus");
    assert_eq!(err.code, "E1014", "{err:?}");
}

#[test]
fn string_concat_keeps_consuming_contract_and_scalars_keep_direct_ir() {
    // `string + string` still consumes its operands (no UAF with @tz.string.append).
    rejects(
        "let s = \"hello\"\nlet t = s + \" world\"\ns.length + t.length",
        "E1012",
    );

    // Scalar `Add.add` still compiles with value type and PR02 D10 direct lowering.
    let [native_ir, _] = emits(
        "def scalar_op :: i64 -> i64 -> i64\n\
         fn scalar_op a b = Add.add a b\n\
         scalar_op 20 22",
    );
    let body = native_ir
        .split("define ")
        .find(|block| block.contains("@tz.fn.Main.scalar_op("))
        .expect("scalar_op emitted");
    assert!(
        !body.contains("@tz.fn.$intrinsic.Add.add"),
        "PR02 D10 direct lowering must remain active for scalar Add.add:\n{body}"
    );
}

#[test]
fn drop_type_arithmetic_drops_locals_at_scope_end_and_temporaries_at_expression_end() {
    // Observable Drop log: nested temporaries `(a + b)` (3) and `(b + c)` (6) are dropped once
    // after the expression while `a`, `b`, `c`, `d` remain usable until scope exit (LIFO).
    let source = "\
record Guard { id: i64, log: Arc<Mutex<Vec<i64>>> }
instance Drop<Guard> {
    fn drop g =
        let id = g.id
        Mutex.with_lock (Arc.get (ref g.log)) (\\v -> Vec.push_mut id v)
}
instance Add<Guard> {
    fn add a b = Guard { id: a.id + b.id, log: Arc.share (ref a.log) }
}
def run_inner :: ref Arc<Mutex<Vec<i64>>> -> i64
fn run_inner log =
    let a = Guard { id: 1, log: Arc.share log }
    let b = Guard { id: 2, log: Arc.share log }
    let c = Guard { id: 4, log: Arc.share log }
    let d = (a + b) + (b + c)
    // Temporaries (a+b)=3 and (b+c)=6 were dropped; a, b, c, d are still live.
    let mid_len = Mutex.with_lock (Arc.get log) (\\v -> Vec.len (ref v))
    assert (mid_len == 2)
    a.id + b.id + c.id + d.id
export def verify_drops :: i64
fn verify_drops =
    let log = Arc.new (Mutex.create (Vec.empty()))
    let sum = run_inner (ref log)
    assert (sum == 16)
    let drops = Mutex.with_lock (Arc.get (ref log)) (\\v ->
        let n = Vec.len (ref v)
        assert (n == 6)
        [v[0], v[1], v[2], v[3], v[4], v[5]])
    assert (drops.length == 6)
    // Temporaries dropped first (6, 3 or 3, 6), then d(9), c(4), b(2), a(1) in LIFO.
    assert ((drops[0] == 6 && drops[1] == 3) || (drops[0] == 3 && drops[1] == 6))
    assert (drops[2] == 9 && drops[3] == 4 && drops[4] == 2 && drops[5] == 1)
    sum
def main :: unit -> i32 = \\() ->
    assert (verify_drops() == 16)
    0
";
    emits(source);

    let dir = std::env::temp_dir().join(format!("tsuzuri-nc03-drops-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let main_tz = dir.join("Main.tz");
    std::fs::write(&main_tz, source).unwrap();
    let bin = env!("CARGO_BIN_EXE_tsuzuri");
    for opt in ["-O0", "-O3"] {
        let native = std::process::Command::new(bin)
            .args(["run", "--no-cache", opt])
            .arg(&main_tz)
            .output()
            .unwrap();
        assert!(
            native.status.success(),
            "native {opt}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&native.stdout),
            String::from_utf8_lossy(&native.stderr)
        );
        let wasm = dir.join(format!("drops{opt}.wasm"));
        let build = std::process::Command::new(bin)
            .args(["build", "--target", "wasm32", "--no-cache", opt, "-o"])
            .arg(&wasm)
            .arg(&main_tz)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm build {opt}\nstderr:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = std::process::Command::new("node")
            .args([
                "-e",
                "const fs=require('node:fs'); const m=new WebAssembly.Module(fs.readFileSync(process.argv[1])); if(WebAssembly.Module.imports(m).length!==0) process.exit(2); const r=new WebAssembly.Instance(m).exports.tz_verify_drops(); if(r!==16n) process.exit(3);",
            ])
            .arg(&wasm)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "wasm run {opt}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gc34_operator_results_keep_operand_borrows_and_prove_contents() {
    let reject_e2028 =
        |name: &str, source: &str, codes: &[&str]| -> tsuzuri::diagnostic::DiagnosticData {
            let error = tsuzuri::analyze_with_edition(source, tsuzuri::syntax::Edition::E2028)
                .err()
                .unwrap_or_else(|| panic!("{name} accepted:\n{source}"))
                .into_data();
            assert!(
                codes.contains(&error.code),
                "{name}\n{source}\ngot {}: {} (expected {codes:?})",
                error.code,
                error.message
            );
            error
        };
    let step_prelude = "\
record Step { run: (i64 -> i64) }
instance Add<Step> {
    fn add a b = Step { run: \\x -> { let first = a.run; let second = b.run; second (first x) } }
}
instance Neg<Step> {
    fn neg a = Step { run: \\x -> { let first = a.run; -(first x) } }
}
def step :: i64 -> Step = \\k -> Step { run: \\x -> x + k }
";
    let step_reassigned = format!(
        "{step_prelude}export def reassigned :: i64 -> i64 = \\n ->\n    let mut a = step 1\n    let b = step 10\n    let c = a + b\n    a = step 1000\n    let go = c.run\n    go n\n"
    );
    reject_e2028("reassigned", &step_reassigned, &["E1014"]);

    let step_temporary = format!(
        "{step_prelude}export def temporary :: i64 -> i64 = \\n ->\n    let c = step 1 + step 10\n    let go = c.run\n    go n\n"
    );
    let temp_err = reject_e2028("temporary", &step_temporary, &["E1013"]);
    assert!(
        temp_err
            .help
            .as_deref()
            .is_some_and(|help| help.contains("own")),
        "{temp_err:?}"
    );

    for (name, body, codes) in [
        (
            "chain_temp",
            "export def f :: i64 -> i64 = \\n ->\n    let a = step 1\n    let b = step 10\n    let c = step 100\n    let r = a + b + c\n    let go = r.run\n    go n\n",
            &["E1013"][..],
        ),
        (
            "loop_accum",
            "export def f :: i64 -> i64 = \\n ->\n    let mut all = step 0\n    for k in 1..=3 do all = all + step k\n    let go = all.run\n    go n\n",
            &["E1013", "E1014"][..],
        ),
        (
            "neg_temp",
            "export def f :: i64 -> i64 = \\n ->\n    let c = -(step 1)\n    let go = c.run\n    go n\n",
            &["E1013"][..],
        ),
        (
            "method_temp",
            "export def f :: i64 -> i64 = \\n ->\n    let c = Add.add (step 1) (step 10)\n    let go = c.run\n    go n\n",
            &["E1013"][..],
        ),
        (
            "return_local",
            "def sum :: i64 -> Step = \\n ->\n    let a = step 1\n    let b = step n\n    a + b\n",
            &["E1013"][..],
        ),
        (
            "fold_method",
            "export def f :: i64 -> i64 = \\n ->\n    let steps = [step 1, step 10]\n    let r = Array.fold Add.add (step 0) steps\n    let go = r.run\n    go n\n",
            &["E1013"][..],
        ),
        (
            "fn_val_add",
            "export def f :: i64 -> i64 = \\n ->\n    let join: Step -> Step -> Step = Add.add\n    let a = step 1\n    let b = step 10\n    let go = (join a b).run\n    go n\n",
            &["E1013"][..],
        ),
        (
            "partial_add",
            "export def f :: i64 -> i64 = \\n ->\n    let a = step 1\n    let b = step 10\n    let join = Add.add a\n    let go = (join b).run\n    go n\n",
            &["E1013"][..],
        ),
        (
            "array_elem_reassign",
            "export def f :: i64 -> i64 = \\n ->\n    let mut xs = [step 1, step 10]\n    let c = xs[0] + xs[1]\n    xs = [step 100, step 200]\n    let go = c.run\n    go n\n",
            &["E1014"][..],
        ),
        (
            "record_field_reassign",
            "record Pair { a: Step, b: Step }\nexport def f :: i64 -> i64 = \\n ->\n    let mut p = Pair { a: step 1, b: step 10 }\n    let c = p.a + p.b\n    p = Pair { a: step 100, b: step 200 }\n    let go = c.run\n    go n\n",
            &["E1014"][..],
        ),
        (
            "pipe_placeholder",
            "export def f :: i64 -> i64 = \\n ->\n    let c = step 1 |> $ + step 10\n    let go = c.run\n    go n\n",
            &["E1013"][..],
        ),
        (
            "pipe_method",
            "export def f :: i64 -> i64 = \\n ->\n    let c = step 1 |> Add.add (step 10)\n    let go = c.run\n    go n\n",
            &["E1013"][..],
        ),
        (
            "generic_combine",
            "def combine :: Add<'a> => own 'a -> own 'a -> 'a = \\x y -> x + y\nexport def f :: i64 -> i64 = \\n ->\n    let c = combine (step 1) (step 10)\n    let go = c.run\n    go n\n",
            &["E1013"][..],
        ),
        (
            "fold_lambda",
            "export def f :: i64 -> i64 = \\n ->\n    let steps = [step 1, step 10]\n    let r = Array.fold (\\x y -> x + y) (step 0) steps\n    let go = r.run\n    go n\n",
            &["E1013"][..],
        ),
        (
            "block_result",
            "export def f :: i64 -> i64 = \\n ->\n    let c = { let a = step 1; let b = step 10; a + b }\n    let go = c.run\n    go n\n",
            &["E1013"][..],
        ),
    ] {
        reject_e2028(name, &format!("{step_prelude}{body}"), codes);
    }

    let wrapper = "\
record Step { run: (i64 -> i64) }
def plus :: ref Step -> ref Step -> Step = \\a b -> Step { run: \\x -> { let first = a.run; let second = b.run; second (first x) } }
instance Add<Step> {
    fn add a b = plus a b
}
def step :: i64 -> Step = \\k -> Step { run: \\x -> x + k }
export def f :: i64 -> i64 = \\n ->
    let c = step 1 + step 10
    let go = c.run
    go n
";
    reject_e2028("wrapper", wrapper, &["E1013"]);

    let linked = "\
record Node { next: Maybe<ref Node>, value: i64 }
instance Mul<Node> {
    fn mul a b = Node { next: Some b, value: a.value }
}
def follow :: ref Node -> i64 = \\node ->
    match node.next with
    | Some next -> next.value
    | None -> 0
export def linked :: i64 -> i64 = \\n ->
    let a = Node { next: None, value: 1 }
    let mut b = Node { next: None, value: n }
    let c = a * b
    b = Node { next: None, value: 7 }
    follow (ref c)
";
    reject_e2028("linked", linked, &["E1014"]);

    // Partial-copy `Parser`: `first` copied, `b` still captured -> E1013 on `times 10`.
    let partial_parser = "\
record Parser { run: (ref string -> i64) }
instance Add<Parser> {
    fn add a b =
        let first = a.run
        Parser { run: \\text -> first text + b.run text }
}
def times :: i64 -> Parser = \\k -> Parser { run: \\text -> text.length * k }
export def f :: string -> i64 = \\s ->
    let p = times 2 + times 10
    let go = p.run
    go (ref s)
";
    let pp_err = reject_e2028("partial_parser", partial_parser, &["E1013"]);
    assert!(
        pp_err
            .help
            .as_deref()
            .is_some_and(|help| help.contains("own")),
        "{pp_err:?}"
    );
    assert_eq!(
        &partial_parser[pp_err.span.start..pp_err.span.end],
        "times 10",
        "{pp_err:?}"
    );

    // D1 `copied` helper rejected on temporaries, accepted when operands are `let`-bound.
    let copied_temp = "\
record Step { run: (i64 -> i64) }
def copied :: ref Step -> ref Step -> Step = \\a b ->
    let first = a.run
    let second = b.run
    Step { run: \\x -> second (first x) }
instance Sub<Step> {
    fn sub a b = copied a b
}
def step :: i64 -> Step = \\k -> Step { run: \\x -> x + k }
export def f :: i64 -> i64 = \\n ->
    let c = step 1 - step 10
    let go = c.run
    go n
";
    let copied_err = reject_e2028("copied_temp", copied_temp, &["E1013"]);
    assert!(
        copied_err
            .help
            .as_deref()
            .is_some_and(|help| help.contains("own")),
        "{copied_err:?}"
    );
    let copied_named = copied_temp.replace(
        "    let c = step 1 - step 10",
        "    let a = step 1\n    let b = step 10\n    let c = a - b",
    );
    tsuzuri::analyze_with_edition(&copied_named, tsuzuri::syntax::Edition::E2028)
        .unwrap_or_else(|e| panic!("copied_named rejected: {e:?}"));

    let run_4_modes = |name: &str, source: &str, expected: &str| {
        let dir = std::env::temp_dir().join(format!(
            "tsuzuri_gc34_{name}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Tsuzuri.toml"),
            "[package]\nname = \"gc34\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("Main.tz"), source).unwrap();
        for args in [
            &["run"][..],
            &["run", "-O0"][..],
            &["run", "-O3"][..],
            &["run", "-O0", "--backend", "fast"][..],
        ] {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(args)
                .arg(&dir)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{name} {args:?}\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8(output.stdout).unwrap().trim(),
                expected,
                "{name} {args:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    };

    // Accepted program: `211 106 111 111 111 6`.
    let accepted = "\
record Step { run: (i64 -> i64) }
record View { text: ref string }
instance Add<Step> {
    fn add a b = { let first = a.run; let second = b.run; Step { run: \\x -> second (first x) } }
}
instance Mul<Step> {
    fn mul a b = Step { run: \\x -> { let first = a.run; let second = b.run; second (first x) } }
}
instance Add<View> {
    fn add a b = View { text: if a.text.length < b.text.length then b.text else a.text }
}
def step :: i64 -> Step = \\k -> Step { run: \\x -> x + k }
def view :: ref string -> View = \\text -> View { text: text }
def length_of :: ref View -> i64 = \\v -> v.text.length
def main :: Array<string> -> i32 = \\args ->
    let n = 1 + args.length
    let chain = (step n + step 10 + step 100).run
    let mut all = step 0
    for k in 1..=3 do all = all + step (k * n)
    let total = all.run
    let mut a = step n
    let sum = a + step 10
    a = step 1000
    let kept = sum.run
    let steps = [step n, step 10]
    let folded = (Array.fold Add.add (step 0) steps).run
    let b = step n
    let c = step 10
    let product = b * c
    let named = product.run
    let long = String.repeat 3 (ref \"ab\")
    let short = String.repeat 2 (ref \"ab\")
    let longest = view (ref long) + view (ref short)
    do! IO.puts $\"{chain 100} {total 100} {kept 100} {folded 100} {named 100} {length_of (ref longest)}\"
    0
";
    run_4_modes("accepted", accepted, "211 106 111 111 111 6");

    // B: pre-specialization static borrow for `View` `+`, `(ref a) + (ref b)`, and `-a`.
    let view_b = "\
record View { text: ref string }
instance Add<View> {
    fn add a b = View { text: if a.text.length < b.text.length then b.text else a.text }
}
instance Neg<View> {
    fn neg a = View { text: a.text }
}
def main :: Array<string> -> i32 = \\args ->
    let s = String.repeat (3 + args.length) (ref \"ab\")
    let t = String.repeat (2 + args.length) (ref \"ab\")
    let a = View { text: ref s }
    let b = View { text: ref t }
    let c = a + b
    do! IO.puts (str c.text.length)
    0
";
    run_4_modes("view_add", view_b, "6");
    run_4_modes(
        "view_ref_add",
        &view_b.replace("let c = a + b", "let c = (ref a) + (ref b)"),
        "6",
    );
    run_4_modes(
        "view_neg",
        &view_b.replace("let c = a + b", "let c = -a"),
        "6",
    );

    // D1 `Parser` and D2 `sum_of`: all 4 usages across 4 modes.
    let parser_d1 = "\
record Parser { run: (ref string -> i64) }
instance Add<Parser> {
    fn add a b =
        let first = a.run
        let second = b.run
        Parser { run: \\text -> first text + second text }
}
def times :: i64 -> Parser = \\k -> Parser { run: \\text -> text.length * k }
def combine_parsers :: i64 -> i64 -> Parser = \\a b -> times a + times b
def main :: Array<string> -> i32 = \\args ->
    let s = String.repeat (3 + args.length) (ref \"ab\")
    let p1 = (times 2 + times 10).run
    let mut all = times 0
    for k in 1..=3 do all = all + times k
    let p2 = all.run
    let p3 = (combine_parsers 2 10).run
    let ps = [times 2, times 10]
    let p4 = (Array.fold Add.add (times 0) ps).run
    do! IO.puts $\"{p1 (ref s)} {p2 (ref s)} {p3 (ref s)} {p4 (ref s)}\"
    0
";
    run_4_modes("parser_d1", parser_d1, "72 36 72 72");
    let parser_d2 = parser_d1.replace(
        "instance Add<Parser> {\n    fn add a b =\n        let first = a.run\n        let second = b.run\n        Parser { run: \\text -> first text + second text }\n}",
        "def sum_of :: own (ref string -> i64) -> own (ref string -> i64) -> (ref string -> i64) = \\f g -> \\text -> f text + g text\ninstance Add<Parser> {\n    fn add a b = Parser { run: sum_of a.run b.run }\n}",
    );
    run_4_modes("parser_d2", &parser_d2, "72 36 72 72");
}

#[test]
fn gc34_curried_arithmetic_instance_borrows_rhs_operand() {
    let curried = "\
record Step { run: i64 -> i64 }
instance Add<Step> {
    fn add _a =
        let k = 0
        \\b -> Step { run: \\x -> b.run (x + k) }
}
";
    let temp_rhs = format!(
        "{curried}\
let left = Step {{ run: \\x -> x + 1 }}
let combined = left + Step {{ run: \\x -> x + 2 }}
combined.run 10
"
    );
    rejects(&temp_rhs, "E1013");

    let replaced_rhs = format!(
        "{curried}\
let left = Step {{ run: \\x -> x + 1 }}
let mut right = Step {{ run: \\x -> x + 2 }}
let combined = left + right
right = Step {{ run: \\x -> x + 3 }}
combined.run 10
"
    );
    rejects(&replaced_rhs, "E1014");
}
