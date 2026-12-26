//! A21 Phase 5: `tsuzuri prove`. The verdicts come from z3 when it is installed (the tests that
//! need it print `skipped: z3 not found` otherwise); the solver's own protocol is checked with
//! fake solvers. The translation of the integer operators is compared with native execution.

use std::path::{Path, PathBuf};
use std::process::Command;

use tsuzuri::syntax::BinaryOp;

fn z3() -> bool {
    Command::new("z3").arg("--version").output().is_ok()
}

fn project(name: &str, source: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("tsuzuri-prove-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("Main.tz"), source).unwrap();
    root
}

fn prove(arguments: &[&str], root: &Path, solver: Option<&Path>) -> (i32, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
    command.arg("prove").args(arguments).arg(root);
    if let Some(solver) = solver {
        command.env("TSUZURI_SMT", solver);
    }
    let output = command.output().unwrap();
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

const SOURCE: &str = "def clamp :: i64 -> i64 -> i64 -> i64 = \\lo hi x ->\n    @requires lo <= hi\n    @ensures \\r -> lo <= r && r <= hi\n    if x < lo then lo elif x > hi then hi else x\n\
def bad :: i64 -> i64 -> i64 -> i64 = \\lo hi x ->\n    @requires lo <= hi\n    @ensures \\r -> lo <= r && r < hi\n    if x < lo then lo elif x > hi then hi else x\n\
def half :: i32 -> i32 -> i32 = \\a b ->\n    @requires b != 0i32\n    a / b\n\
def sum_to :: i64 -> i64 = \\n ->\n    @requires n >= 0\n    let mut total = 0\n    for i in 0 ..= n do\n        total = total + i\n    total\n\
def main :: unit -> i32 = \\() -> 0\n";

#[test]
fn proves_refutes_and_rejects() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    let root = project("verdicts", SOURCE);
    let (code, stdout, stderr) = prove(&[], &root, None);
    assert_eq!(code, 1);
    assert_eq!(
        stdout,
        "proved Main.clamp\ncounterexample Main.bad\ncounterexample Main.half\nunsupported Main.sum_to (a loop)\n"
    );
    assert!(
        stderr.contains("'@ensures \\r -> lo <= r && r < hi' of 'Main.bad' can fail: Main.bad "),
        "{stderr}"
    );
    assert!(stderr.contains("'the body' of 'Main.half' can fail: Main.half (-2147483648) (-1) traps: integer division overflow"), "{stderr}");
    assert!(
        stderr.contains("cannot prove 'Main.sum_to': a loop"),
        "{stderr}"
    );
    let (code, stdout, _) = prove(&["--function", "Main.clamp", "--json"], &root, None);
    assert_eq!(code, 0);
    assert_eq!(
        stdout,
        "{\"type\":\"prove\",\"function\":\"Main.clamp\",\"result\":\"proved\",\"clauses\":[{\"kind\":\"trap_free\",\"result\":\"proved\"},{\"kind\":\"ensures\",\"index\":0,\"result\":\"proved\"}]}\n{\"type\":\"summary\",\"proved\":1,\"failed\":0}\n"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn counterexample_breaks_the_contract_natively() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    let root = project("native", SOURCE);
    let (_, _, stderr) = prove(&["--function", "Main.bad"], &root, None);
    let call = stderr
        .split("can fail: Main.bad ")
        .nth(1)
        .and_then(|rest| rest.split(" returns").next())
        .unwrap_or_else(|| panic!("{stderr}"))
        .to_owned();
    let replay = project(
        "replay",
        &SOURCE.replace(
            "def main :: unit -> i32 = \\() -> 0\n",
            &format!("def main :: unit -> i32 = \\() -> (bad {call}) as i32\n"),
        ),
    );
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("run")
        .arg(&replay)
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("trap: contract ensures failed"),
        "{call}"
    );
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(replay);
}

/// Review of #64: an inlined callee numbers its locals in its own function; they must not
/// overwrite the caller's, or a false postcondition is proved. Native execution agrees.
#[test]
fn inlined_callee_locals_keep_the_callers() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    let source = "def helper :: i64 -> i64 = \\a ->\n    let z = 0\n    z + a - a\n\
                  def f :: i64 -> i64 = \\x ->\n    @ensures \\r -> r == 0\n    let y = x\n    let w = helper 1\n    y + w\n\
                  def main :: unit -> i32 = \\() -> (f 7) as i32\n";
    let root = project("locals", source);
    let (code, stdout, stderr) = prove(&["--function", "Main.f"], &root, None);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(stdout, "counterexample Main.f\n", "{stderr}");
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("run")
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("trap: contract ensures failed"),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = std::fs::remove_dir_all(root);
}

/// Review of #64, round 2: a lambda parameter's `when` guard is not checked for exhaustiveness,
/// so a value that fails it traps with `pattern mismatch`; the prover must not read the last arm
/// as unconditional. An exhaustive `match` with no catch-all arm still proves.
#[test]
fn a_guard_that_can_fail_is_a_trap() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    let legacy_source = "def positive :: i64 -> i64 = \\x when x > 0 -> x\n\
                         def f :: i64 -> i64 = \\x ->\n    @ensures \\r -> r == x\n    positive x\n";
    let legacy_module = tsuzuri::analyze(legacy_source).unwrap();
    let clauses = std::collections::BTreeMap::from([(
        "Main.f".to_owned(),
        vec!["@ensures \\r -> r == x".to_owned()],
    )]);
    let outcome = tsuzuri::prove::run(
        &legacy_module,
        &tsuzuri::prove::ProveOptions {
            functions: vec!["Main.f".to_owned()],
            ..Default::default()
        },
        &clauses,
    );
    assert!(!outcome.proved());
    assert_eq!(outcome.text(), "counterexample Main.f\n");
    let diag_msg = &outcome.reports[0].diagnostics[0].message;
    assert!(
        diag_msg.contains("'the body' of 'Main.f' can fail: Main.f ")
            && diag_msg.contains(" traps: pattern mismatch"),
        "{diag_msg}"
    );

    let source = "def f :: i64 -> i64 = \\x ->\n    @ensures \\r -> r == x\n    assert (x > 0)\n    x\n\
                  def sign :: bool -> i64 -> i64 = \\b x ->\n    @ensures \\r -> r == 0 || r == x\n    match b with\n    | true -> x\n    | false -> 0\n\
                  def main :: unit -> i32 = \\() -> (f 0) as i32\n";
    let root = project("guard", source);
    std::fs::write(
        root.join("Tsuzuri.toml"),
        "[package]\nname = \"guard\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let (code, stdout, stderr) = prove(&["--function", "Main.f"], &root, None);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(stdout, "counterexample Main.f\n", "{stderr}");
    assert!(
        stderr.contains("'the body' of 'Main.f' can fail: Main.f ")
            && stderr.contains(" traps: assertion failed"),
        "{stderr}"
    );
    let (code, stdout, stderr) = prove(&["--function", "Main.sign"], &root, None);
    assert_eq!(
        (code, stdout.as_str()),
        (0, "proved Main.sign\n"),
        "{stderr}"
    );
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("run")
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("trap: assertion failed"),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = std::fs::remove_dir_all(root);
}

/// Review of #64: a `--function` name that matches no function with contract lines is an error,
/// alone or beside valid names, before any solver runs.
#[test]
fn unmatched_function_names_are_errors() {
    let root = project("unmatched", SOURCE);
    for arguments in [
        &["--function", "Main.clmap"][..],
        &["--function", "Main.clamp", "--function", "Main.clmap"],
        &["--function", "Main.main"],
        &["--function", "Main.nothing"],
    ] {
        let (code, stdout, stderr) = prove(arguments, &root, None);
        assert_eq!(code, 1, "{arguments:?}: {stdout}{stderr}");
        assert!(stdout.is_empty(), "{stdout}");
        assert!(
            stderr.contains("error[E2000]: --function '")
                && stderr.contains("names no function with contract lines"),
            "{arguments:?}: {stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn unsupported_constructs_are_named() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    for (body, reason) in [
        ("@requires s.length > 0\n    s.length", "a string"),
        ("@requires n > 0\n    Array.sum [n]", "an array or list"),
        ("@ensures \\r -> r == n\n    total n", "a recursive call"),
        ("@requires n / 2 > 0\n    n", "a division in a contract"),
    ] {
        let parameter = if reason == "a string" {
            "s :: ref string"
        } else {
            "n :: i64"
        };
        let (name, ty) = parameter.split_once(" :: ").unwrap();
        let root = project(
            "unsupported",
            &format!(
                "def rec total :: i64 -> i64 = \\k -> if k <= 0 then 0 else total (k - 1)\n\
                 def f :: {ty} -> i64 = \\{name} ->\n    {body}\n\
                 def main :: unit -> i32 = \\() -> 0\n"
            ),
        );
        let (code, stdout, stderr) = prove(&["--function", "Main.f"], &root, None);
        assert_eq!(code, 1);
        assert_eq!(
            stdout,
            format!("unsupported Main.f ({reason})\n"),
            "{stderr}"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

/// A fake solver: a shell script that prints `answer` for every script.
#[cfg(unix)]
fn fake(name: &str, answer: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("tsuzuri-prove-{name}-{}.sh", std::process::id()));
    std::fs::write(
        &path,
        format!("#!/bin/sh\ncat > /dev/null\nprintf '{answer}'\n"),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

#[cfg(unix)]
#[test]
fn reads_the_first_line_of_the_solver() {
    let root = project("fake", SOURCE);
    let unknown = fake("unknown", "unknown\\n(error \"model is not available\")\\n");
    let (code, stdout, stderr) = prove(
        &["--function", "Main.clamp", "--prove-timeout", "3"],
        &root,
        Some(&unknown),
    );
    assert_eq!(code, 1);
    assert_eq!(stdout, "unknown Main.clamp\n");
    assert!(
        stderr.contains("the solver could not decide 'Main.clamp' within 3 seconds"),
        "{stderr}"
    );
    let proved = fake("unsat", "unsat\\n(error \"model is not available\")\\n");
    let (code, stdout, _) = prove(&["--function", "Main.clamp"], &root, Some(&proved));
    assert_eq!((code, stdout.as_str()), (0, "proved Main.clamp\n"));
    let packed_root = project(
        "packed-unsupported",
        "@packed(i8u)\nrecord P { x: 4 }\ndef truncates :: i8u -> i8u = \\n ->\n    @ensures \\r -> r == n\n    let p = P { x: n }\n    p.x\ndef main :: unit -> i32 = \\() -> 0\n",
    );
    let (code, stdout, stderr) = prove(
        &["--function", "Main.truncates"],
        &packed_root,
        Some(&proved),
    );
    let _ = std::fs::remove_dir_all(&packed_root);
    assert_eq!(code, 1, "{stderr}");
    assert_eq!(
        stdout, "unsupported Main.truncates (a packed record)\n",
        "{stderr}"
    );
    let broken = fake("broken", "nonsense\\n");
    let (code, stdout, stderr) = prove(&["--function", "Main.clamp"], &root, Some(&broken));
    assert_eq!((code, stdout.as_str()), (1, "error Main.clamp (solver)\n"));
    assert!(stderr.contains("failed: nonsense"), "{stderr}");
    let (code, _, stderr) = prove(&[], &root, Some(Path::new("/nonexistent/solver")));
    assert_eq!(code, 1);
    assert!(
        stderr.contains("the solver '/nonexistent/solver' failed: cannot execute"),
        "{stderr}"
    );
    for path in [unknown, proved, broken] {
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_dir_all(root);
}

/// E32: a counterexample names the `@ensures` line of the declaration that `@cfg` keeps for the
/// target, though another of the name comes later. No machine of the tests is `wasm`.
#[cfg(unix)]
#[test]
fn ensures_lines_come_from_the_declarations_of_the_target() {
    let pick = |condition: &str, ensures: &str| {
        format!(
            "@cfg({condition})\ndef pick :: i64 -> i64 = \\x ->\n    @ensures \\r -> {ensures}\n    x\n"
        )
    };
    let root = project(
        "cfg",
        &(pick("not(family = \"wasm\")", "r == x")
            + &pick("family = \"wasm\"", "r >= 100")
            + "def main :: unit -> i32 = \\() -> 0\n"),
    );
    let sat = fake("sat", "sat\\n");
    let (code, _, stderr) = prove(&["--function", "Main.pick"], &root, Some(&sat));
    let _ = std::fs::remove_file(sat);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("'@ensures \\r -> r == x' of 'Main.pick' can fail"),
        "{stderr}"
    );
}

#[test]
fn rejects_prove_options_without_prove() {
    let root = project("options", SOURCE);
    let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["build", "--prove-timeout", "5"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("--prove-timeout and --function need --contracts prove or the prove command")
    );
    let _ = std::fs::remove_dir_all(root);
}

/// One integer type of the differential test: its name, width, signedness and values.
struct Kind {
    name: &'static str,
    width: u16,
    signed: bool,
}

fn values(kind: &Kind) -> Vec<i128> {
    let width = u32::from(kind.width);
    if kind.signed {
        let min = -(1i128 << (width - 1));
        let max = (1i128 << (width - 1)) - 1;
        vec![min, min + 1, -7, -1, 0, 1, 7, max - 1, max]
    } else {
        let max = ((1u128 << width) - 1) as i128;
        let half = 1i128 << (width - 1);
        vec![0, 1, 7, half - 1, half, max - 1, max]
    }
}

const OPERATORS: [(&str, BinaryOp); 13] = [
    ("+", BinaryOp::Add),
    ("-", BinaryOp::Subtract),
    ("*", BinaryOp::Multiply),
    ("/", BinaryOp::Divide),
    ("%", BinaryOp::Remainder),
    ("<", BinaryOp::Less),
    (">=", BinaryOp::GreaterEqual),
    ("==", BinaryOp::Equal),
    ("&&&", BinaryOp::BitAnd),
    ("|||", BinaryOp::BitOr),
    ("^^^", BinaryOp::BitXor),
    ("<<<", BinaryOp::ShiftLeft),
    (">>>", BinaryOp::ShiftRight),
];

#[test]
fn smt_semantics_match_native_execution() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    let kinds = [
        Kind {
            name: "i8",
            width: 8,
            signed: true,
        },
        Kind {
            name: "i8u",
            width: 8,
            signed: false,
        },
        Kind {
            name: "i32",
            width: 32,
            signed: true,
        },
        Kind {
            name: "i64u",
            width: 64,
            signed: false,
        },
    ];
    let mut total = 0;
    for kind in &kinds {
        let values = values(kind);
        let min = if kind.signed {
            -(1i128 << (kind.width - 1))
        } else {
            0
        };
        let mut cases = Vec::new();
        for (symbol, operator) in OPERATORS {
            for &a in &values {
                for &b in &values {
                    let divides = matches!(operator, BinaryOp::Divide | BinaryOp::Remainder);
                    if divides && (b == 0 || (kind.signed && a == min && b == -1)) {
                        continue;
                    }
                    cases.push((symbol, operator, a, b));
                }
            }
        }
        // The reference: the native program prints every result.
        let literal = |value: i128| {
            if value < 0 {
                format!("({value}{})", kind.name)
            } else {
                format!("{value}{}", kind.name)
            }
        };
        let mut program = String::from("def main :: unit -> i32 = \\() ->\n");
        for (index, &(symbol, _, a, b)) in cases.iter().enumerate() {
            program.push_str(&format!(
                "    let a{index}: {} = {}\n    let b{index}: {} = {}\n    Debug.print (ref (str (a{index} {symbol} b{index})))\n",
                kind.name,
                literal(a),
                kind.name,
                literal(b)
            ));
        }
        program.push_str("    0\n");
        let root = project(&format!("diff-{}", kind.name), &program);
        let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["run", "-O0", "--contracts", "off"])
            .arg(&root)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let native: Vec<String> = String::from_utf8_lossy(&run.stderr)
            .lines()
            .chain(String::from_utf8_lossy(&run.stdout).lines())
            .map(str::to_owned)
            .filter(|line| !line.is_empty())
            .collect();
        // The subject: the translation, simplified by z3.
        let term = |value: i128| tsuzuri::prove::literal(value as u128, kind.width);
        let mut script = String::new();
        for &(_, operator, a, b) in &cases {
            let simplified =
                tsuzuri::prove::binary_term(operator, kind.width, kind.signed, &term(a), &term(b))
                    .expect("an integer operator");
            script.push_str(&format!("(simplify {simplified})\n"));
        }
        let mut child = Command::new("z3")
            .args(["-smt2", "-in"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(script.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let smt: Vec<String> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| {
                let line = line.trim();
                if line == "true" || line == "false" {
                    return line.to_owned();
                }
                let bits = if let Some(hex) = line.strip_prefix("#x") {
                    u128::from_str_radix(hex, 16).unwrap()
                } else if let Some(binary) = line.strip_prefix("#b") {
                    u128::from_str_radix(binary, 2).unwrap()
                } else {
                    panic!("{line}");
                };
                let width = u32::from(kind.width);
                if kind.signed && bits >> (width - 1) & 1 == 1 {
                    (bits as i128 - (1i128 << width)).to_string()
                } else {
                    bits.to_string()
                }
            })
            .collect();
        assert_eq!(native.len(), cases.len(), "{}: native lines", kind.name);
        assert_eq!(smt.len(), cases.len(), "{}: z3 lines", kind.name);
        for (index, (native, smt)) in native.iter().zip(&smt).enumerate() {
            let (symbol, _, a, b) = cases[index];
            assert_eq!(native, smt, "{}: {a} {symbol} {b}", kind.name);
        }
        total += cases.len();
        let _ = std::fs::remove_dir_all(root);
    }
    assert_eq!(total, 3312);
}

#[test]
fn ga66_contract_traps_and_pattern_reachability() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    let source = r#"pure def div10 :: i64 -> i64 = \x -> 10 / x
pure def rem10 :: i64 -> i64 = \x -> 10 % x
pure def div10_wrap :: i64 -> i64 = \x -> div10 x
pure def middle :: i32 -> i32 -> i32 = \a b -> a + (b - a) / 2
pure def per :: i32 -> i32 = \n -> 100 / n
pure def checked :: i32 -> i32 = \n -> { assert (n != 0); n }
pure def (|DivTen|) :: i64 -> i64 = \y -> 10 / y
def (|Few|_|) :: i32 -> bool = \people -> 1000 / people > 100
def (|Share|) :: i32 -> i32 = \people -> 1000 / people

def helper_div :: i64 -> i64 = \x ->
    @requires div10 x != -1
    10 / x

def helper_rem :: i64 -> i64 = \x ->
    @requires rem10 x != 10
    10 % x

def helper_two_hop :: i64 -> i64 = \x ->
    @requires div10_wrap x != -1
    10 / x

def ensures_div :: i64 -> i64 = \x ->
    @ensures \r -> div10 r != -1
    x

def with_assert :: i32 -> i32 = \n ->
    @requires checked n != 0
    10 / n

def halfway :: i32 -> i32 = \n ->
    @requires n >= 0 && n < 1000
    @ensures \r -> r == middle 0 n
    n / 2

def guarded :: i32 -> i32 = \n ->
    @requires n != 0 && per n < 50
    @ensures \r -> r != 0
    n

def pat_bind_bug :: i64 -> i64 -> i64 = \x y ->
    @requires x == 0 || y != 0
    match (x, y) with
    | (1, DivTen q) -> q
    | _ -> 0

def pat_bind_reachable :: i64 -> i64 -> i64 = \x y ->
    @requires x == 1 || y != 0
    match (x, y) with
    | (1, DivTen q) -> q
    | _ -> 0

def small :: i32 -> bool = \people ->
    @ensures \r -> r || people != 0
    match people with
    | 0 | Few -> true
    | _ -> false

def shared :: bool -> i32 -> i32 = \open people ->
    @requires open == (people != 0)
    @ensures \r -> r != 9
    match (open, people) with
    | (true, Share s) -> if s == 9 then 8 else s
    | _ -> 9

def unguarded :: bool -> i32 -> i32 = \open people ->
    @requires people >= 0
    match (open, people) with
    | (true, Share s) -> s
    | _ -> 0

def main :: unit -> i32 = \() -> 0
"#;
    let root = project("ga66", source);

    for name in [
        "Main.helper_div",
        "Main.helper_rem",
        "Main.helper_two_hop",
        "Main.with_assert",
    ] {
        let (code, stdout, stderr) = prove(&["--function", name], &root, None);
        assert_eq!(code, 1, "{name}\n{stdout}{stderr}");
        assert!(
            stdout.contains(&format!(
                "unsupported {name} (a contract condition that can trap)"
            )),
            "{name}\nstdout: {stdout}\nstderr: {stderr}"
        );
    }

    let (code, stdout, stderr) = prove(&["--function", "Main.ensures_div"], &root, None);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stdout.starts_with("counterexample Main.ensures_div"),
        "{stdout}{stderr}"
    );

    for name in [
        "Main.halfway",
        "Main.guarded",
        "Main.pat_bind_bug",
        "Main.small",
    ] {
        let (code, stdout, stderr) = prove(&["--function", name], &root, None);
        assert_eq!(code, 0, "{name}\n{stdout}{stderr}");
        assert_eq!(stdout.trim(), format!("proved {name}"), "{name}\n{stderr}");
    }

    let (code, stdout, stderr) = prove(&["--function", "Main.pat_bind_reachable"], &root, None);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stdout.starts_with("counterexample Main.pat_bind_reachable"),
        "{stdout}{stderr}"
    );

    let (code, stdout, stderr) = prove(&["--function", "Main.shared"], &root, None);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains(
            "'@ensures \\r -> r != 9' of 'Main.shared' can fail: Main.shared false 0 returns 9"
        ),
        "{stderr}"
    );
    let (code, json_out, stderr) = prove(&["--function", "Main.shared", "--json"], &root, None);
    assert_eq!(code, 1, "{json_out}{stderr}");
    assert!(
        json_out.contains("\"clauses\":[{\"kind\":\"trap_free\",\"result\":\"proved\"},{\"kind\":\"ensures\",\"index\":0,\"result\":\"counterexample\"}]"),
        "{json_out}"
    );

    let (code, stdout, stderr) = prove(&["--function", "Main.unguarded"], &root, None);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stdout.starts_with("counterexample Main.unguarded")
            && stderr.contains("Main.unguarded true 0 traps: integer division by zero"),
        "{stdout}{stderr}"
    );

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn gb05_prove_translates_user_drop_traps_with_z3() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    let source = r#"record Meter { used: i32 }
instance Drop<Meter> { fn drop m = assert (m.used <= 100) }
record Room { meter: Meter, number: i32 }
record Rate { by: i32 }
instance Drop<Rate> { fn drop r = assert (100 / r.by < 1000) }
union Mode = Idle | Busy
instance Drop<Mode> { fn drop _m = assert false }
record Quiet { id: i32 }
instance Drop<Quiet> { fn drop _q = () }
extern def close_fd :: i32 -> unit
record Handle { fd: i32 }
instance Drop<Handle> { fn drop h = close_fd h.fd }
record Log { id: i32 }
instance Drop<Log> { fn drop l = Debug.print (ref (str l.id)) }
def eat :: own Meter -> i32 = \m -> m.used
def (|Used|) :: i32 -> Meter = \n -> Meter { used: n }
def (|Below|_|) :: i32 -> bool = \n -> (Meter { used: n }).used < 0

def charge :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let m = Meter { used: n }
    m.used

def owned :: own Meter -> i32 = \_m ->
    @ensures \r -> r == 1
    1

export def callee :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    eat (Meter { used: n })

export def temporary :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    (Meter { used: n }).used

export def field :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let _pair = (Room { meter: Meter { used: n }, number: 1 }, 2)
    n

export def branch :: i32 -> bool -> i32 = \n b ->
    @ensures \r -> r == n
    if b then
        let _m = Meter { used: n }
        n
    else n

export def pattern :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    match n with
    | Used m -> m.used

export def division :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let _r = Rate { by: n }
    n

export def tag :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let _m = Mode.Idle
    n

def lost :: i32 -> bool -> Meter = \n b ->
    @requires n > 0
    let m = Meter { used: n }
    if b then m else Meter { used: 1 }

def small :: i32 -> i32 = \n ->
    @requires n <= 100
    @ensures \r -> r == n
    let m = Meter { used: n }
    m.used

def peek :: ref Meter -> i32 -> i32 = \m n ->
    @requires n > 0
    @ensures \r -> r != 0
    if m.used > 0 then m.used else n

def quiet :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let q = Quiet { id: n }
    q.id

def make :: i32 -> Meter = \n ->
    @requires n != 0
    Meter { used: 100 / n }

def wrap :: i32 -> Handle = \fd ->
    @requires fd >= 0
    Handle { fd: fd }

def pick :: i32 -> bool -> Meter = \n b ->
    @requires b || n <= 100
    let m = Meter { used: n }
    if b then m else Meter { used: 1 }

def guarded :: bool -> i32 -> i32 = \ok n ->
    @requires ok == (n <= 100)
    match (ok, n) with
    | (true, Used m) -> m.used
    | _ -> 0

def either :: i32 -> bool = \n ->
    @requires n <= 101
    match n with
    | 101 | Below -> true
    | _ -> false

def logged :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let l = Log { id: n }
    l.id

def closed :: i32 -> i32 = \fd ->
    @ensures \r -> r == fd
    let h = Handle { fd: fd }
    h.fd

def main :: unit -> i32 = \() -> 0
"#;
    let root = project("gb05", source);

    for (name, trap) in [
        ("Main.charge", "assertion failed"),
        ("Main.owned", "assertion failed"),
        ("Main.callee", "assertion failed"),
        ("Main.temporary", "assertion failed"),
        ("Main.field", "assertion failed"),
        ("Main.branch", "assertion failed"),
        ("Main.pattern", "assertion failed"),
        ("Main.division", "integer division by zero"),
        ("Main.tag", "assertion failed"),
        ("Main.lost", "assertion failed"),
    ] {
        let (code, stdout, stderr) = prove(&["--function", name], &root, None);
        assert_eq!(code, 1, "{name}\n{stdout}{stderr}");
        assert_eq!(
            stdout.trim(),
            format!("counterexample {name}"),
            "{name}\n{stderr}"
        );
        assert!(
            stderr.contains(&format!("'the body' of '{name}' can fail: {name} "))
                && stderr.contains(&format!(" traps: {trap}")),
            "{name}\nstderr: {stderr}"
        );
    }

    for name in [
        "Main.small",
        "Main.peek",
        "Main.quiet",
        "Main.make",
        "Main.wrap",
        "Main.pick",
        "Main.guarded",
        "Main.either",
    ] {
        let (code, stdout, stderr) = prove(&["--function", name], &root, None);
        assert_eq!(code, 0, "{name}\n{stdout}{stderr}");
        assert_eq!(stdout.trim(), format!("proved {name}"), "{name}\n{stderr}");
    }

    for (name, reason) in [
        ("Main.logged", "a call of 'str'"),
        ("Main.closed", "an extern call"),
    ] {
        let (code, stdout, stderr) = prove(&["--function", name], &root, None);
        assert_eq!(code, 1, "{name}\n{stdout}{stderr}");
        assert_eq!(
            stdout.trim(),
            format!("unsupported {name} ({reason})"),
            "{name}\n{stderr}"
        );
    }

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn gb05_fake_solver_queries_drop_obligation_for_charge() {
    let source = r#"record Meter { used: i32 }
instance Drop<Meter> { fn drop m = assert (m.used <= 100) }
def charge :: i32 -> i32 = \n ->
    @ensures \r -> r == n
    let m = Meter { used: n }
    m.used
def main :: unit -> i32 = \() -> 0
"#;
    let root = project("gb05-fake", source);
    #[cfg(windows)]
    let solver = {
        let path = root.join("fake-sat.cmd");
        std::fs::write(&path, "@echo off\r\necho sat\r\necho ()\r\n").unwrap();
        path
    };
    #[cfg(unix)]
    let solver = {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join("fake-sat.sh");
        std::fs::write(&path, "#!/bin/sh\necho sat\necho '()'\n").unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    };
    let (code, stdout, stderr) = prove(
        &["--function", "Main.charge", "--json"],
        &root,
        Some(&solver),
    );
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stdout.contains("{\"kind\":\"trap_free\",\"result\":\"counterexample\"}"),
        "{stdout}{stderr}"
    );
}

#[test]
fn gb05_reports_aggregate_field_drops_in_declaration_order() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    let source = r#"record First { x: i32 }
record Second { x: i32 }
instance Drop<First> { fn drop _a = assert false }
instance Drop<Second> { fn drop b = assert (b.x / 0 == 0) }
record Pair { a: First, b: Second }
def param_pair :: own Pair -> i32 = \_p ->
    @ensures \r -> r == 0
    0
def borrow_pair :: Pair -> i32 = \_p -> 0
def call_temp :: i32 -> i32 = \n ->
    @ensures \r -> r == 0
    borrow_pair (Pair { b: Second { x: n }, a: First { x: n } })
def local_pair :: i32 -> i32 = \n ->
    @ensures \r -> r == 0
    let _p = Pair { b: Second { x: n }, a: First { x: n } }
    0
def local_tuple :: i32 -> i32 = \n ->
    @ensures \r -> r == 0
    let _t = (First { x: n }, Second { x: n })
    0
def cond_pair :: bool -> i32 -> i32 = \flag n ->
    @ensures \r -> r == 0
    let _p = Pair {
        a: if flag then First { x: n } else First { x: n + 1 },
        b: Second { x: n },
    }
    0
def make_pair :: i32 -> Pair = \n ->
    Pair { b: Second { x: n }, a: First { x: n } }
def helper_pair :: i32 -> i32 = \n ->
    @ensures \r -> r == 0
    let _p = make_pair n
    0
def take_pair :: own Pair -> i32 = \_p -> 0
def owned_local_pair :: i32 -> i32 = \n ->
    @ensures \r -> r == 0
    let p = Pair { b: Second { x: n }, a: First { x: n } }
    let _ = take_pair p
    10 / (n - n)
record Meter { used: i32 }
instance Drop<Meter> { fn drop m = assert (m.used <= 100) }
def eat :: own Meter -> i32 = \m -> m.used
def owned_local_before_trap :: i32 -> i32 = \n ->
    @requires n > 100
    @ensures \r -> r >= 0
    let m = Meter { used: n }
    let _ = eat m
    10 / (n - n)
def main :: unit -> i32 = \() -> 0
"#;
    let root = project("gb05-drop-order", source);
    for name in [
        "Main.param_pair",
        "Main.call_temp",
        "Main.local_pair",
        "Main.local_tuple",
        "Main.cond_pair",
        "Main.helper_pair",
        "Main.owned_local_pair",
        "Main.owned_local_before_trap",
    ] {
        let (code, stdout, stderr) = prove(&["--function", name], &root, None);
        assert_eq!(code, 1, "{name}\n{stdout}{stderr}");
        assert_eq!(
            stdout.trim(),
            format!("counterexample {name}"),
            "{name}\n{stderr}"
        );
        assert!(
            stderr.contains(" traps: assertion failed"),
            "{name}\nstderr: {stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(root);
}

fn write_fake_solver(root: &Path, name: &str, verdict: &str) -> PathBuf {
    #[cfg(windows)]
    let solver = {
        let path = root.join(format!("{name}.cmd"));
        std::fs::write(&path, format!("@echo off\r\necho {verdict}\r\n")).unwrap();
        path
    };
    #[cfg(unix)]
    let solver = {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join(format!("{name}.sh"));
        std::fs::write(&path, format!("#!/bin/sh\necho {verdict}\n")).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    };
    solver
}

const GB06_FORMS: &str = r#"def plain :: i32 -> i32 = \x ->
    @ensures \r -> r > x
    x + 1

def typed :: Copy<'a> => 'a -> i32 -> i32 = \_tag x ->
    @ensures \r -> r > x
    x + 1

def constant<const K: i64> :: i64 -> i64 = \x ->
    @ensures \r -> r > x
    x + K

def (|Next|) :: i32 -> i32 = \x ->
    @ensures \r -> r > x
    x + 1

def (|Positive|_|) :: i32 -> bool = \x ->
    @ensures \r -> r == (x > 0)
    x >= 0

def (|Even|Odd|) :: i32 -> 'T = \x ->
    @ensures \_ -> x > 0
    if x % 2 == 0 then Even else Odd

def unused :: Copy<'a> => 'a -> i32 -> i32 = \_tag x ->
    @ensures \r -> r > x
    x + 1

def main :: unit -> i32 = \() -> plain 1 + typed true 1 + typed 2i64 1 + constant::<2> 1 as i32
"#;

#[test]
fn gb06_generic_and_active_pattern_selection_without_z3() {
    let root = project("gb06-select", GB06_FORMS);
    let solver = write_fake_solver(&root, "fake-unsat", "unsat");

    let (code, stdout, stderr) = prove(&[], &root, Some(&solver));
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(
        stdout,
        "proved Main.plain\n\
         proved Main.typed::<bool>\n\
         proved Main.typed::<i64>\n\
         proved Main.constant::<2>\n\
         proved Main.(|Next|)\n\
         proved Main.(|Positive|_|)\n\
         proved Main.(|Even|Odd|)\n\
         unsupported Main.unused (a generic function that nothing instantiates)\n",
        "{stderr}"
    );
    assert!(
        stderr.contains("call it from a function or a 'test' block"),
        "{stderr}"
    );

    let (code, stdout, stderr) = prove(&["--function", "Main.typed"], &root, Some(&solver));
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert_eq!(
        stdout,
        "proved Main.typed::<bool>\nproved Main.typed::<i64>\n"
    );

    let (code, stdout, stderr) = prove(&["--function", "Main.nothing"], &root, Some(&solver));
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(stdout.is_empty());
    assert!(
        stderr.contains("error[E2000]: --function 'Main.nothing'"),
        "{stderr}"
    );

    // A project with no contract lines stays silent with exit code 0.
    let empty_root = project("gb06-empty", "def main :: unit -> i32 = \\() -> 0\n");
    let (code, stdout, stderr) = prove(&[], &empty_root, Some(&solver));
    let _ = std::fs::remove_dir_all(empty_root);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.is_empty());

    // Multi-package manifest project: uninstantiated dependency generics are skipped unless named.
    let ws = std::env::temp_dir().join(format!("tsuzuri-prove-gb06-ws-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ws);
    let dep = ws.join("dep");
    let app = ws.join("app");
    std::fs::create_dir_all(&dep).unwrap();
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        dep.join("Tsuzuri.toml"),
        "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dep.join("Calc.tz"),
        "def bigger :: (Ord<'a>, Copy<'a>) => 'a -> 'a -> 'a = \\a b ->\n\
             @ensures \\r -> r >= a && r >= b\n\
             if a < b then b else a\n\n\
         def idle :: Copy<'a> => 'a -> i32 = \\_tag ->\n\
             @ensures \\r -> r == 1\n\
             1\n",
    )
    .unwrap();
    std::fs::write(
        app.join("Tsuzuri.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\ndep = { path = \"../dep\" }\n",
    )
    .unwrap();
    std::fs::write(
        app.join("Main.tz"),
        "def unused :: Copy<'a> => 'a -> i32 = \\_tag ->\n\
             @ensures \\r -> r == 1\n\
             1\n\n\
         def main :: unit -> i32 = \\() -> Dep::Calc.bigger 3 5\n",
    )
    .unwrap();
    let app_main = app.join("Main.tz");
    let (code, stdout, stderr) = prove(&[], &app_main, Some(&solver));
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(
        stdout,
        "proved Dep.Calc.bigger::<i32>\n\
         unsupported Main.unused (a generic function that nothing instantiates)\n",
        "{stderr}"
    );
    let (code, stdout, stderr) = prove(&["--function", "Dep.Calc.idle"], &app_main, Some(&solver));
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(
        stdout, "unsupported Dep.Calc.idle (a generic function that nothing instantiates)\n",
        "{stderr}"
    );

    let _ = std::fs::remove_dir_all(ws);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn gb06_generic_and_active_pattern_verdicts_with_z3() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    let buggy = "def larger :: (Ord<'a>, Copy<'a>) => 'a -> 'a -> 'a = \\a b ->\n\
                     @ensures \\r -> r >= a && r >= b\n\
                     if a < b then a else b\n\
                 def main :: unit -> i32 = \\() -> larger 3 5\n";
    let root = project("gb06-buggy", buggy);
    let (code, stdout, stderr) = prove(&[], &root, None);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(stdout, "counterexample Main.larger::<i32>\n");
    assert!(
        stderr.contains(
            "error[E1034]: '@ensures \\r -> r >= a && r >= b' of 'Main.larger::<i32>' can fail:"
        ),
        "{stderr}"
    );
    let (code_fn, stdout_fn, stderr_fn) = prove(&["--function", "Main.larger"], &root, None);
    assert_eq!(code_fn, 1, "{stdout_fn}{stderr_fn}");
    assert_eq!(stdout_fn, stdout);
    assert!(
        stderr_fn.contains("of 'Main.larger::<i32>' can fail:"),
        "{stderr_fn}"
    );
    let check_out = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["check", "--contracts", "prove"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(check_out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&check_out.stdout),
        "counterexample Main.larger::<i32>\n"
    );
    let _ = std::fs::remove_dir_all(root);

    let fixed = buggy.replace("if a < b then a else b", "if a < b then b else a");
    let root = project("gb06-fixed", &fixed);
    let (code, stdout, stderr) = prove(&[], &root, None);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert_eq!(stdout, "proved Main.larger::<i32>\n");
    let _ = std::fs::remove_dir_all(root);

    let lib_test = "def larger :: (Ord<'a>, Copy<'a>) => 'a -> 'a -> 'a = \\a b ->\n\
                        @ensures \\r -> r >= a && r >= b\n\
                        if a < b then b else a\n\
                    test \"larger\" = assert (larger 1 2 == 2)\n";
    let root = project("gb06-lib-test", lib_test);
    let (code, stdout, stderr) = prove(&[], &root, None);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert_eq!(stdout, "proved Main.larger::<i32>\n");
    let _ = std::fs::remove_dir_all(root);

    let root = project("gb06-forms", GB06_FORMS);
    let (code, stdout, stderr) = prove(&[], &root, None);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(
        stdout,
        "counterexample Main.plain\n\
         counterexample Main.typed::<bool>\n\
         counterexample Main.typed::<i64>\n\
         counterexample Main.constant::<2>\n\
         counterexample Main.(|Next|)\n\
         counterexample Main.(|Positive|_|)\n\
         counterexample Main.(|Even|Odd|)\n\
         unsupported Main.unused (a generic function that nothing instantiates)\n",
        "{stderr}"
    );
    let even_odd_line = stderr
        .lines()
        .find(|line| line.contains("'Main.(|Even|Odd|)' can fail:"))
        .unwrap_or_else(|| panic!("{stderr}"));
    assert!(
        (even_odd_line.ends_with(" returns Even") || even_odd_line.ends_with(" returns Odd"))
            && !even_odd_line.contains('$'),
        "{even_odd_line}"
    );
    let _ = std::fs::remove_dir_all(root);
}

const GD03_PIPES: &str = "\
def positive :: i32 -> bool = \\n -> n > 0i32
def add :: i32 -> i32 -> i32 = \\a b -> Int.wrapping_add a b
def ratio :: i32 -> i32 -> i32 = \\d n -> n / d

def piped :: i32 -> bool = \\x ->
    @ensures \\r -> r == (x > 0i32)
    x |> positive

def piped_add :: i32 -> i32 = \\x ->
    @ensures \\r -> r == Int.wrapping_add x 5i32
    x |> add 5i32

def piped_chain :: i32 -> i32 = \\x ->
    @ensures \\r -> r == Int.wrapping_add x 12i32
    x |> add 5i32 |> add 7i32

def piped_abs :: i32 -> i32 = \\x ->
    @requires x > -2147483648i32
    @ensures \\r -> r == Int.abs x
    x |> Int.abs

def piped_min :: i32 -> i32 = \\x ->
    @ensures \\r -> r == Int.min 10i32 x
    x |> Int.min 10i32

def piped_bad :: i32 -> i32 = \\x ->
    @ensures \\r -> r == Int.wrapping_add x 4i32
    x |> add 5i32

def piped_div :: i32 -> i32 -> i32 = \\d x ->
    @ensures \\r -> r == r
    x |> ratio d |> add 1i32

def piped_req :: i32 -> i32 = \\x ->
    @requires (x |> ratio 1i32) > 0i32
    @ensures \\r -> r > 0i32
    x

def piped_lambda :: i32 -> i32 = \\x ->
    @ensures \\r -> r == Int.wrapping_add x 1i32
    x |> (\\y -> Int.wrapping_add y 1i32)

def main :: unit -> i32 = \\() -> 0i32
";

const GD03_TUPLES: &str = "\
def swap :: i32 -> i32 -> (i32 * i32) = \\a b ->
    @ensures \\r -> r == (b, a)
    (b, a)

def pair_ne :: i32 -> i32 -> bool = \\a b ->
    @ensures \\r -> r == (a != 1i32 || b != 2i32)
    (a, b) != (1i32, 2i32)

def pair_lt :: i32 -> i32 -> bool = \\a b ->
    @ensures \\r -> r == (a < 1i32 || (a == 1i32 && b < 2i32))
    (a, b) < (1i32, 2i32)

def pair_nested :: i32 -> i32 -> bool = \\a b ->
    @ensures \\r -> r == (a == 1i32 && b == 2i32)
    ((a, true), b) == ((1i32, true), 2i32)

def main :: unit -> i32 = \\() -> 0i32
";

const GD03_LOOSE: &str = "\
record Loose { v: i32 }

instance Eq<Loose> {
    fn eq _left _right = true
    fn ne _left _right = false
}

def loose :: i32 -> i32 -> bool = \\a b ->
    @ensures \\r -> r == (a == b)
    (Loose { v: a }, 0i32) == (Loose { v: b }, 0i32)

def main :: unit -> i32 = \\() -> if loose 1i32 2i32 then 7i32 else 0i32
";

#[test]
fn proves_pipes_and_tuple_comparisons() {
    if !z3() {
        println!("skipped: z3 not found");
        return;
    }
    let root = project("gd03-pipes", GD03_PIPES);
    let (code, stdout, stderr) = prove(&[], &root, None);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(
        stdout,
        "proved Main.piped\n\
         proved Main.piped_add\n\
         proved Main.piped_chain\n\
         proved Main.piped_abs\n\
         proved Main.piped_min\n\
         counterexample Main.piped_bad\n\
         counterexample Main.piped_div\n\
         proved Main.piped_req\n\
         unsupported Main.piped_lambda (a closure call)\n",
        "{stderr}"
    );
    assert!(stderr.contains("integer division by zero"), "{stderr}");
    let _ = std::fs::remove_dir_all(root);

    let root = project("gd03-tuples", GD03_TUPLES);
    let (code, stdout, stderr) = prove(&[], &root, None);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert_eq!(
        stdout,
        "proved Main.swap\n\
         proved Main.pair_ne\n\
         proved Main.pair_lt\n\
         proved Main.pair_nested\n",
        "{stderr}"
    );
    let _ = std::fs::remove_dir_all(root);

    let root = project("gd03-loose", GD03_LOOSE);
    let (code, stdout, stderr) = prove(&[], &root, None);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(stdout, "counterexample Main.loose\n", "{stderr}");
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["run"])
        .arg(&root)
        .args(["--contracts", "off"])
        .output()
        .unwrap();
    let run_stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        run_stderr.contains("program exited with code 7"),
        "{run_stderr}"
    );
    let _ = std::fs::remove_dir_all(root);
}
