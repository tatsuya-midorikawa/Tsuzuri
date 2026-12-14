//! `E1040`: names that the language had and has no longer, with the help and the certain fix that
//! `tsuzuri fix` applies (TZ03: the channel with separate ends is `DataChannel`; TZ12 and TZ13 add
//! their rows to `check::removed_feature`; E17: the functions of `IO` named with `ln` and `err`).
use std::path::Path;
use std::process::Command;

use tsuzuri::{analyze, analyze_all, analyze_modules};

const HELP: &str = "the channel with separate Sender and Receiver ends was renamed to DataChannel; the name Channel is now Go's two-way channel (Channel.make)";

/// The `E1040` of `source`, its message and the text of its one fix.
fn renamed(source: &str) -> (String, String) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, "E1040", "{source}\n{}", error.message);
    assert_eq!(error.kind, Some("renamed_to_data_channel"), "{source}");
    assert_eq!(error.help.as_deref(), Some(HELP), "{source}");
    assert_eq!(error.fixes.len(), 1, "{source}");
    let fix = &error.fixes[0];
    assert_eq!(fix.applicability.as_str(), "certain", "{source}");
    assert_eq!(fix.edits.len(), 1, "{source}");
    let edit = &fix.edits[0];
    // The edit replaces the whole qualified name that the diagnostic points at.
    assert_eq!(edit.span.start, error.span.start, "{source}");
    assert_eq!(edit.span.end, error.span.end, "{source}");
    (error.message.clone(), edit.text.clone())
}

#[test]
fn names_the_data_channel_names() {
    for (source, message, replacement) in [
        (
            "let pair: (DataChannel.Sender<i64> * DataChannel.Receiver<i64>) = Channel.bounded 3\n0\n",
            "'Channel.bounded' is now 'DataChannel.bounded'",
            "DataChannel.bounded",
        ),
        (
            "let pair: (DataChannel.Sender<i64> * DataChannel.Receiver<i64>) = DataChannel.bounded 3\nmatch pair with\n| (sender, _receiver) ->\n    let _other = Channel.clone_sender (ref sender)\n    0\n",
            "'Channel.clone_sender' is now 'DataChannel.clone_sender'",
            "DataChannel.clone_sender",
        ),
        (
            "def f :: ref Channel.Sender<i64> -> i64\nfn f sender = 0\n\n0\n",
            "'Channel.Sender' is now 'DataChannel.Sender'",
            "DataChannel.Sender",
        ),
        (
            "def f :: ref Channel.Receiver<i64> -> i64\nfn f receiver = 0\n\n0\n",
            "'Channel.Receiver' is now 'DataChannel.Receiver'",
            "DataChannel.Receiver",
        ),
        (
            "def f :: ref DataChannel.Sender<i64> -> i64\nfn f sender =\n    match Channel.send sender 1 with\n    | Result.Ok _ -> 1\n    | Result.Error _ -> 0\n\n0\n",
            "'Channel.send' of a DataChannel.Sender is now 'DataChannel.send'",
            "DataChannel.send",
        ),
        (
            "def f :: own DataChannel.Receiver<i64> -> i64\nfn f receiver =\n    match Channel.recv (ref receiver) with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n\n0\n",
            "'Channel.recv' of a DataChannel.Receiver is now 'DataChannel.recv'",
            "DataChannel.recv",
        ),
        // The name with spaces in it, in parentheses, and after `|>`.
        (
            "def f :: own DataChannel.Receiver<i64> -> i64\nfn f receiver =\n    match Channel . recv (ref receiver) with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n\n0\n",
            "'Channel.recv' of a DataChannel.Receiver is now 'DataChannel.recv'",
            "DataChannel . recv",
        ),
        (
            "def f :: ref DataChannel.Sender<i64> -> i64\nfn f sender =\n    match Channel. send sender 1 with\n    | Result.Ok _ -> 1\n    | Result.Error _ -> 0\n\n0\n",
            "'Channel.send' of a DataChannel.Sender is now 'DataChannel.send'",
            "DataChannel. send",
        ),
        (
            "def f :: own DataChannel.Receiver<i64> -> i64\nfn f receiver =\n    match (Channel.recv) (ref receiver) with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n\n0\n",
            "'Channel.recv' of a DataChannel.Receiver is now 'DataChannel.recv'",
            "DataChannel.recv",
        ),
        (
            "def f :: own DataChannel.Receiver<i64> -> i64\nfn f receiver =\n    match (ref receiver) |> Channel.recv with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n\n0\n",
            "'Channel.recv' of a DataChannel.Receiver is now 'DataChannel.recv'",
            "DataChannel.recv",
        ),
        // E18: `std::` before `Channel` stays in the message and the fix.
        (
            "def f :: own DataChannel.Receiver<i64> -> i64\nfn f receiver =\n    match std::Channel.recv (ref receiver) with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n\n0\n",
            "'std::Channel.recv' of a DataChannel.Receiver is now 'std::DataChannel.recv'",
            "std::DataChannel.recv",
        ),
    ] {
        assert_eq!(
            renamed(source),
            (message.to_owned(), replacement.to_owned()),
            "{source}"
        );
    }
}

#[test]
fn reports_every_old_name_in_one_analysis() {
    // An old name is checked as the name that replaced it, so the uses that depend on it are
    // checked too, and each one is reported once.
    let errors = analyze_all(
        "def take :: ref Channel.Receiver<i64> -> i64\nfn take receiver =\n    match Channel.recv receiver with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n\nlet pair: (Channel.Sender<i64> * Channel.Receiver<i64>) = Channel.bounded 2\nmatch pair with\n| (sender, receiver) ->\n    let _sent = Channel.send (ref sender) 1\n    take (ref receiver)\n",
    )
    .expect_err("old names");
    let mut found: Vec<(usize, &str)> = errors
        .diagnostics
        .iter()
        .map(|error| {
            assert_eq!(error.code, "E1040", "{}", error.message);
            (error.span.start, error.message.as_str())
        })
        .collect();
    found.sort();
    let messages: Vec<&str> = found.iter().map(|(_, message)| *message).collect();
    assert_eq!(messages.len(), 6, "{messages:?}");
    for name in ["Receiver", "recv", "Sender", "bounded", "send"] {
        assert!(
            messages
                .iter()
                .any(|message| message.contains(&format!("'Channel.{name}'"))),
            "{name}: {messages:?}"
        );
    }
}

#[test]
fn a_definition_of_the_program_wins() {
    // `Channel.Sender` is a case of the program's own union, and `Sender` its own record.
    analyze("union Channel = Sender | Receiver\n\ndef name :: Channel -> i64\nfn name side =\n    match side with\n    | Channel.Sender -> 1\n    | Channel.Receiver -> 2\n\nname Channel.Sender\n")
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    analyze("record Sender { id: i64 }\n\ndef id :: Sender -> i64\nfn id sender = sender.id\n\nid (Sender { id: 4 })\n")
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}

#[test]
fn tsuzuri_fix_writes_the_data_channel_names() {
    // The DataChannel fixture written with the old names becomes the fixture again.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixture = root.join("tests/fixtures/data_channel");
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-removed-features-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&fixture).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let name = path.file_name().unwrap().to_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::write(
                directory.join(&name),
                text.replace("DataChannel.", "Channel."),
            )
            .unwrap();
            files.push((name, text));
        }
    }
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("fix")
        .arg(&directory)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    for (name, expected) in files {
        let fixed = std::fs::read_to_string(directory.join(&name)).unwrap();
        assert_eq!(fixed, expected, "{}", name.to_string_lossy());
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn a_function_of_the_program_keeps_its_mismatch() {
    // A function `recv` of the program's own module `Channel` given an end of a DataChannel is a
    // plain mismatch: only the arguments of the builtin become E1040.
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-removed-own-{}", std::process::id()));
    std::fs::create_dir_all(directory.join("App")).unwrap();
    std::fs::write(
        directory.join("App/Channel.tz"),
        "namespace App\n\ndef recv :: ref std::Channel<i64> -> i64\nfn recv ch = std::Channel.len ch\n",
    )
    .unwrap();
    std::fs::write(
        directory.join("Main.tz"),
        "namespace App\n\ndef f :: own DataChannel.Receiver<i64> -> i64\nfn f receiver = Channel.recv (ref receiver)\n\n0\n",
    )
    .unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("check")
        .arg(&directory)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(!check.status.success());
    assert!(stderr.contains("error[E1003]"), "{stderr}");
    assert!(!stderr.contains("E1040"), "{stderr}");
    std::fs::remove_dir_all(&directory).unwrap();
}

/// The `E1040` of a form that TZ12 removed: its kind, message, help, and the text of its certain fix,
/// if it has one.
fn removed_task(source: &str) -> (&'static str, String, String, Option<String>) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, "E1040", "{source}\n{}", error.message);
    let fix = match error.fixes.as_slice() {
        [] => None,
        [fix] => {
            assert_eq!(fix.applicability.as_str(), "certain", "{source}");
            assert_eq!(fix.edits.len(), 1, "{source}");
            let edit = &fix.edits[0];
            assert_eq!(edit.span.start, error.span.start, "{source}");
            assert_eq!(edit.span.end, error.span.end, "{source}");
            Some(edit.text.clone())
        }
        fixes => panic!("{source}: {} fixes", fixes.len()),
    };
    (
        error.kind.expect(source),
        error.message.clone(),
        error.help.clone().expect(source),
        fix,
    )
}

#[test]
fn names_the_removed_task_forms() {
    for (source, kind, message, help, fix) in [
        (
            "let job = task { return 1 }\n0\n",
            "removed_task_expression",
            "'task { }' was removed",
            "run the work directly, or spawn it with 'tzroutine { ... }' and wait with WaitGroup or a Channel",
            None,
        ),
        (
            "def f :: ref Task<i64> -> i64\nfn f job = 0\n\n0\n",
            "removed_task_type",
            "the type 'Task' was removed",
            "return the value directly; to run work concurrently, use 'tzroutine { ... }'",
            None,
        ),
        (
            "let value = Task.run (\\() -> 1)\n0\n",
            "removed_task_api",
            "'Task.run' was removed",
            "call the work directly",
            None,
        ),
        (
            "let values = Task.parallel [1, 2]\n0\n",
            "removed_task_api",
            "'Task.parallel' was removed",
            "use Parallel.init or Parallel.map for data parallelism, or tzroutines with a WaitGroup",
            None,
        ),
        (
            "let values = Task.parallel_results [1, 2]\n0\n",
            "removed_task_api",
            "'Task.parallel_results' was removed",
            "use ErrGroup: ErrGroup.go for each job and ErrGroup.wait for the first error",
            None,
        ),
        (
            "let base = 10i64\nlet values = Task.scope (ref base) 4 (\\shared index -> deref shared + index)\nArray.sum (ref values)\n",
            "removed_task_api",
            "'Task.scope' was removed",
            "use Routine.scope, which takes the same arguments",
            Some("Routine.scope"),
        ),
    ] {
        assert_eq!(
            removed_task(source),
            (
                kind,
                message.to_owned(),
                help.to_owned(),
                fix.map(str::to_owned)
            ),
            "{source}"
        );
    }
}

#[test]
fn a_task_of_the_program_is_its_own() {
    // `task` is an identifier, and the program may define `Task` as a type or a module.
    for source in [
        "let task = 5\ntask + 1\n",
        "record Task { id: i64 }\n\ndef id :: ref Task -> i64\nfn id job = job.id\n\nlet job = Task { id: 4 }\nid (ref job)\n",
    ] {
        analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
    }
    analyze_modules(&[
        ("Main.tz", "Task.run 4\n"),
        ("Task.tz", "def run :: i64 -> i64\nfn run n = n + 1\n"),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    // A builder `@alias task` of the program names `task { }`.
    analyze_modules(&[
        (
            "Main.tz",
            "def one :: i64 -> i64\nfn one n = task { let! a = n; return a + 1 }\n\none 1\n",
        ),
        (
            "Steps.tc",
            "@alias task\n\ndef Return :: 'a -> 'a\nfn Return value = value\n\ndef Bind :: 'a -> ('a -> 'b) -> 'b\nfn Bind value next = next value\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}

#[test]
fn tsuzuri_fix_writes_routine_scope() {
    // Only `Task.scope` has a fix: `Routine.scope` takes the same arguments and means the same.
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-removed-task-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let program = "let base = 10i64\nlet values = Task.scope (ref base) 4 (\\shared index -> deref shared + index)\nArray.sum (ref values)\n";
    std::fs::write(directory.join("Main.tz"), program).unwrap();
    let tsuzuri = |arguments: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(arguments)
            .arg(&directory)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{arguments:?}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    tsuzuri(&["fix"]);
    assert_eq!(
        std::fs::read_to_string(directory.join("Main.tz")).unwrap(),
        program.replace("Task.scope", "Routine.scope")
    );
    // 10 + 11 + 12 + 13.
    assert_eq!(tsuzuri(&["run"]), "46\n");
    std::fs::remove_dir_all(&directory).unwrap();
}

/// The `E1040` of a form that TZ13 removed: its kind, message, and help. None has a fix, since no
/// replacement means the same.
fn removed_async(source: &str) -> (&'static str, String, String) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, "E1040", "{source}\n{}", error.message);
    assert!(error.fixes.is_empty(), "{source}");
    (
        error.kind.expect(source),
        error.message.clone(),
        error.help.clone().expect(source),
    )
}

#[test]
fn names_the_removed_async_forms() {
    const EXPRESSION: &str =
        "run the work directly; to wait for I/O while other work runs, spawn tzroutines";
    const TYPE: &str = "return the value directly, or use a Channel to deliver it later";
    const RUN: &str =
        "call the work directly (in a tzroutine, I/O waits without stopping other tzroutines)";
    const ALL: &str =
        "spawn a tzroutine per job and wait with WaitGroup, or with ErrGroup for the first error";
    const CLOCK: &str = "use Time.sleep, Time.mono, or Routine.yield";
    const HOST: &str = "the host-driven executor was removed; call exports from host threads (native) or await the export's Promise (WebAssembly with --wasm-feature jspi)";
    for (source, message, help) in [
        (
            "let job = async { return 1 }\n0\n",
            "'async { }' was removed",
            EXPRESSION,
        ),
        (
            "let job = Async { return 1 }\n0\n",
            "'Async { }' was removed",
            EXPRESSION,
        ),
        (
            "def f :: ref Async<i64> -> i64\nfn f job = 0\n\n0\n",
            "the type 'Async' was removed",
            TYPE,
        ),
        (
            "def f :: ref Async.Async<i64> -> i64\nfn f job = 0\n\n0\n",
            "the type 'Async.Async' was removed",
            TYPE,
        ),
        (
            "def f :: ref Async.Operation -> i64\nfn f operation = 0\n\n0\n",
            "the type 'Async.Operation' was removed",
            TYPE,
        ),
        (
            "let operation = Async.Operation { start: \\id -> (), cancel: \\id -> () }\n0\n",
            "the type 'Async.Operation' was removed",
            TYPE,
        ),
        (
            "let value = Async.run 1\n0\n",
            "'Async.run' was removed",
            RUN,
        ),
        (
            "let value = Async.block_on 1\n0\n",
            "'Async.block_on' was removed",
            RUN,
        ),
        (
            "let values = Async.all [1, 2]\n0\n",
            "'Async.all' was removed",
            ALL,
        ),
        (
            "let values = Async.all_results [1, 2]\n0\n",
            "'Async.all_results' was removed",
            ALL,
        ),
        (
            "let done = Async.sleep 10\n0\n",
            "'Async.sleep' was removed",
            CLOCK,
        ),
        (
            "let now = Async.now ()\n0\n",
            "'Async.now' was removed",
            CLOCK,
        ),
        // `yield` after a dot is a member name, as in `Routine.yield`.
        (
            "let next = Async.yield ()\n0\n",
            "'Async.yield' was removed",
            CLOCK,
        ),
        (
            "let started = Async.start 1\n0\n",
            "'Async.start' was removed",
            HOST,
        ),
        (
            "let id = Async.host 1\n0\n",
            "'Async.host' was removed",
            HOST,
        ),
        // The operations of the builder, which a program could call by name.
        (
            "let job = Async.Return 1\n0\n",
            "'Async.Return' was removed",
            EXPRESSION,
        ),
    ] {
        assert_eq!(
            removed_async(source),
            ("removed_async", message.to_owned(), help.to_owned()),
            "{source}"
        );
    }
}

#[test]
fn names_the_removed_net_async_operations() {
    const HELP: &str = "call Net.connect (and the others without '_async') in a tzroutine; it waits without stopping other tzroutines";
    let address = "let address = Maybe.get (Net.parse_address \"127.0.0.1:0\")\n";
    for (name, arguments) in [
        ("connect_async", "address (Maybe.Some 1000)"),
        ("accept_async", "1 Maybe.None"),
        ("read_async", "1 4096 Maybe.None"),
        ("write_async", "1 [1ubyte] Maybe.None"),
        ("recv_from_async", "1 1500 Maybe.None"),
        ("send_to_async", "1 [1ubyte] address"),
        ("bind_async", "address"),
        ("bind_udp_async", "address"),
        ("close_async", "1"),
        ("close_listener_async", "1"),
        ("close_udp_async", "1"),
        ("shutdown_async", "1 Net.Write"),
    ] {
        let source = format!("{address}let result = Net.{name} {arguments}\n0\n");
        assert_eq!(
            removed_async(&source),
            (
                "removed_net_async",
                format!("'Net.{name}' was removed"),
                HELP.to_owned()
            ),
            "{source}"
        );
        // The diagnostic covers the qualified name.
        let error = analyze(&source).unwrap_err();
        let start = source.find(&format!("Net.{name}")).unwrap();
        assert_eq!(
            (error.span.start, error.span.end),
            (start, start + "Net.".len() + name.len()),
            "{source}"
        );
    }
}

#[test]
fn an_async_of_the_program_is_its_own() {
    // `async` is an identifier, and the program may define `Async` as a type or a module.
    for source in [
        "let async = 5\nasync + 1\n",
        "def async :: i64 -> i64\nfn async n = n + 1\n\nasync 4\n",
        "record Async { id: i64 }\n\ndef id :: ref Async -> i64\nfn id job = job.id\n\nlet job = Async { id: 4 }\nid (ref job)\n",
    ] {
        analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
    }
    // A module `Async` of the program: its functions and types are found first.
    analyze_modules(&[
        (
            "Main.tz",
            "let operation = Async.Operation { id: 2 }\nAsync.run (Async.start operation)\n",
        ),
        (
            "Async.tz",
            "record Operation { id: i64 }\n\ndef start :: Operation -> i64\nfn start operation = operation.id\n\ndef run :: i64 -> i64\nfn run n = n + 1\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    let builder = "def Return :: 'a -> 'a\nfn Return value = value\n\ndef Bind :: 'a -> ('a -> 'b) -> 'b\nfn Bind value next = next value\n";
    // A builder `@alias async` of the program names `async { }`.
    analyze_modules(&[
        (
            "Main.tz",
            "def one :: i64 -> i64\nfn one n = async { let! a = n; return a + 1 }\n\none 1\n",
        ),
        ("Steps.tc", &format!("@alias async\n\n{builder}")),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    // A builder `Async.tc` of the program names `Async { }`.
    analyze_modules(&[
        (
            "Main.tz",
            "def one :: i64 -> i64\nfn one n = Async { let! a = n; return a + 1 }\n\none 1\n",
        ),
        ("Async.tc", builder),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    // A module `Async` of the program that is no builder is not the removed one: `Async { }` is
    // the error of any other module.
    let error = analyze_modules(&[
        ("Main.tz", "let job = Async { return 1 }\n0\n"),
        ("Async.tz", "def run :: i64 -> i64\nfn run n = n + 1\n"),
    ])
    .unwrap_err();
    assert_eq!(
        error.kind,
        Some("unknown_computation_builder"),
        "{}",
        error.message
    );
    // A module `Async` that the expression's module does not see changes nothing: `Async { }` is
    // still the removed one.
    let error = analyze_modules(&[
        (
            "Main.tz",
            "let job = Async { return 1 }
0
",
        ),
        (
            "Other/Async.tz",
            "namespace Other

def run :: i64 -> i64
fn run n = n + 1
",
        ),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1040", "{}", error.message);
    assert_eq!(error.kind, Some("removed_async"), "{}", error.message);
}

/// E17 & KS06: all 18 legacy names of `IO` (10 E17 names + 8 pre-E17 names) and their C-style replacements.
const RENAMED_IO: [(&str, &str); 18] = [
    ("write", "print"),
    ("writeln", "puts"),
    ("write_line", "puts"),
    ("write_err", "eprint"),
    ("write_error", "eprint"),
    ("write_errln", "eputs"),
    ("write_error_line", "eputs"),
    ("readln", "gets"),
    ("read_line", "gets"),
    ("try_write", "try_print"),
    ("try_writeln", "try_puts"),
    ("try_write_line", "try_puts"),
    ("try_write_err", "try_eprint"),
    ("try_write_error", "try_eprint"),
    ("try_write_errln", "try_eputs"),
    ("try_write_error_line", "try_eputs"),
    ("try_readln", "try_gets"),
    ("try_read_line", "try_gets"),
];

const IO_HELP: &str = "the input and output functions of IO are IO.gets, IO.print, IO.puts, IO.eprint, IO.eputs, and their 'try_' forms; run 'tsuzuri fix' to update calls";

/// The argument of a call of the `IO` function `name`.
fn io_argument(name: &str) -> &'static str {
    if name.contains("read") { "()" } else { "\"x\"" }
}

/// The `E1040` of the renamed `IO` function in `source`, written as `written` (`IO.write_line`,
/// `std::IO.write_line`, `IO . write_line`): its message, the title of its one certain fix, and
/// `source` with the fix applied. The diagnostic covers the whole qualified name, and the edit
/// the function's name alone.
fn renamed_io(source: &str, written: &str) -> (String, String, String) {
    let error = analyze(source).expect_err(source);
    assert_eq!(error.code, "E1040", "{source}\n{}", error.message);
    assert_eq!(error.kind, Some("renamed_io_function"), "{source}");
    assert_eq!(error.help.as_deref(), Some(IO_HELP), "{source}");
    let start = source.find(written).expect("the old name");
    assert_eq!(
        (error.span.start, error.span.end),
        (start, start + written.len()),
        "{source}"
    );
    assert_eq!(error.fixes.len(), 1, "{source}");
    let fix = &error.fixes[0];
    assert_eq!(fix.applicability.as_str(), "certain", "{source}");
    assert_eq!(fix.edits.len(), 1, "{source}");
    let edit = &fix.edits[0];
    let old = written.rsplit(['.', ' ']).next().unwrap();
    assert_eq!(
        (edit.span.start, edit.span.end),
        (start + written.len() - old.len(), start + written.len()),
        "{source}"
    );
    let fixed = format!(
        "{}{}{}",
        &source[..edit.span.start],
        edit.text,
        &source[edit.span.end..]
    );
    (error.message.clone(), fix.title.clone(), fixed)
}

#[test]
fn names_the_renamed_io_functions() {
    for (old, new) in RENAMED_IO {
        let argument = io_argument(old);
        let source = format!("let action = IO.{old} {argument}\n0\n");
        let (message, title, fixed) = renamed_io(&source, &format!("IO.{old}"));
        assert_eq!(message, format!("'IO.{old}' is now 'IO.{new}'"), "{source}");
        assert_eq!(title, format!("write 'IO.{new}'"), "{source}");
        assert_eq!(fixed, format!("let action = IO.{new} {argument}\n0\n"));
        // The fixed source is a program of the new names.
        analyze(&fixed).unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    }
}

#[test]
fn the_io_fix_keeps_the_module_as_written() {
    // `std::IO`, spaces around the dot, parentheses, and a pipeline: the fix rewrites the
    // function's name alone.
    for (source, written, message, title, expected) in [
        (
            "let action = std::IO.write_line \"x\"\n0\n",
            "std::IO.write_line",
            "'std::IO.write_line' is now 'std::IO.puts'",
            "write 'std::IO.puts'",
            "let action = std::IO.puts \"x\"\n0\n",
        ),
        (
            "let action = std::IO.writeln \"x\"\n0\n",
            "std::IO.writeln",
            "'std::IO.writeln' is now 'std::IO.puts'",
            "write 'std::IO.puts'",
            "let action = std::IO.puts \"x\"\n0\n",
        ),
        (
            "let action = IO . write_line \"x\"\n0\n",
            "IO . write_line",
            "'IO.write_line' is now 'IO.puts'",
            "write 'IO.puts'",
            "let action = IO . puts \"x\"\n0\n",
        ),
        (
            "let action = (IO.write_error_line) \"x\"\n0\n",
            "IO.write_error_line",
            "'IO.write_error_line' is now 'IO.eputs'",
            "write 'IO.eputs'",
            "let action = (IO.eputs) \"x\"\n0\n",
        ),
        (
            "let action = \"x\" |> IO.try_write_error\n0\n",
            "IO.try_write_error",
            "'IO.try_write_error' is now 'IO.try_eprint'",
            "write 'IO.try_eprint'",
            "let action = \"x\" |> IO.try_eprint\n0\n",
        ),
        (
            "let action = std::IO . read_line ()\n0\n",
            "std::IO . read_line",
            "'std::IO.read_line' is now 'std::IO.gets'",
            "write 'std::IO.gets'",
            "let action = std::IO . gets ()\n0\n",
        ),
    ] {
        let (found, fix_title, fixed) = renamed_io(source, written);
        assert_eq!(found, message, "{source}");
        assert_eq!(fix_title, title, "{source}");
        assert_eq!(fixed, expected, "{source}");
        analyze(&fixed).unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    }
}

/// A `main` that uses every renamed function of `IO` under the names that `name` gives.
fn io_program(name: impl Fn(&str) -> String) -> String {
    format!(
        "def main :: unit -> i32 = \\() ->\n    let! line = {} ()\n    let! tried = {} ()\n    do! {} (Maybe.or \"\" line)\n    do! {} (Result.is_ok tried)\n    do! {} \"a\"\n    do! {} \"b\"\n    let! one = {} \"c\"\n    let! two = {} \"d\"\n    let! three = {} \"e\"\n    do! IO.puts (Result.is_ok one && Result.is_ok two && Result.is_ok three)\n    0\n",
        name("read_line"),
        name("try_read_line"),
        name("write_line"),
        name("write_line"),
        name("write_error"),
        name("write_error_line"),
        name("try_write_line"),
        name("try_write_error"),
        name("try_write_error_line"),
    )
}

fn new_io_name(old: &str) -> &'static str {
    RENAMED_IO
        .iter()
        .find(|(from, _)| *from == old)
        .map(|(_, to)| *to)
        .expect("a renamed IO function")
}

#[test]
fn reports_every_old_io_name_in_one_analysis() {
    // Recovery checks each old name as the new one, so one analysis reports all nine uses, and
    // nothing else: the values they give are checked with the new functions' types.
    let source = io_program(|old| {
        if old == "write_error" {
            format!("std::IO.{old}")
        } else {
            format!("IO.{old}")
        }
    });
    let errors = analyze_all(&source).expect_err("old names");
    let mut found: Vec<(usize, String)> = errors
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.starts_with('E'))
        .map(|error| {
            assert_eq!(error.code, "E1040", "{}", error.message);
            assert_eq!(error.kind, Some("renamed_io_function"), "{}", error.message);
            (error.span.start, error.message.clone())
        })
        .collect();
    found.sort();
    let messages: Vec<String> = found.into_iter().map(|(_, message)| message).collect();
    let expected: Vec<String> = [
        "read_line",
        "try_read_line",
        "write_line",
        "write_line",
        "write_error",
        "write_error_line",
        "try_write_line",
        "try_write_error",
        "try_write_error_line",
    ]
    .iter()
    .map(|old| {
        let module = if *old == "write_error" {
            "std::IO"
        } else {
            "IO"
        };
        format!("'{module}.{old}' is now '{module}.{}'", new_io_name(old))
    })
    .collect();
    assert_eq!(messages, expected, "{source}");
    // The program of the new names is accepted.
    let renamed = io_program(|old| format!("IO.{}", new_io_name(old)));
    analyze(&renamed).unwrap_or_else(|e| panic!("{renamed}\n{}: {}", e.code, e.message));
}

#[test]
fn tsuzuri_fix_writes_the_new_io_names() {
    // One round of `tsuzuri fix` moves a project to the new names, with the module and the spaces
    // as written, and the project then checks.
    let directory = std::env::temp_dir().join(format!("tsuzuri-removed-io-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let old = io_program(|old| match old {
        "write_error" => format!("std::IO.{old}"),
        "write_error_line" => format!("IO . {old}"),
        _ => format!("IO.{old}"),
    });
    let new = io_program(|old| match old {
        "write_error" => format!("std::IO.{}", new_io_name(old)),
        "write_error_line" => format!("IO . {}", new_io_name(old)),
        _ => format!("IO.{}", new_io_name(old)),
    });
    std::fs::write(directory.join("Main.tz"), &old).unwrap();
    std::fs::write(
        directory.join("Other.tz"),
        "def greet :: unit -> IO<unit>\nfn greet _unit = \"hi\" |> IO.write_line\n",
    )
    .unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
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
    // Every fix is applied in the first round, and the second analysis finds nothing to fix.
    let events: Vec<serde_json::Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect(line))
        .collect();
    let fixes: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["event"] == "fix")
        .collect();
    assert_eq!(fixes.len(), 10, "{stdout}");
    for fix in fixes {
        assert_eq!(fix["status"], "applied", "{stdout}");
        assert_eq!(fix["round"], 1, "{stdout}");
        assert_eq!(fix["code"], "E1040", "{stdout}");
        assert_eq!(fix["kind"], "renamed_io_function", "{stdout}");
    }
    let summary = events.last().expect("a summary");
    assert_eq!(summary["event"], "summary", "{stdout}");
    assert_eq!(summary["rounds"], 1, "{stdout}");
    assert_eq!(summary["stop"], "fixed_point", "{stdout}");
    assert_eq!(summary["applied"], 10, "{stdout}");
    assert_eq!(summary["files"], 2, "{stdout}");
    assert_eq!(
        std::fs::read_to_string(directory.join("Main.tz")).unwrap(),
        new
    );
    assert_eq!(
        std::fs::read_to_string(directory.join("Other.tz")).unwrap(),
        "def greet :: unit -> IO<unit>\nfn greet _unit = \"hi\" |> IO.puts\n"
    );
    let check = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("check")
        .arg(&directory)
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn a_module_io_of_the_program_keeps_its_unknown_member() {
    // A module `IO` of the program's namespace is not the std one: a function it lacks is the
    // E1002 of any module, written bare or with the namespace. `std::IO` still names the std one.
    let own = (
        "App/IO.tz",
        "namespace App\n\ndef hello :: unit -> i64\nfn hello _unit = 1\n",
    );
    for (call, module) in [
        ("IO.write_line \"x\"", "IO"),
        ("App::IO.read_line ()", "App::IO"),
        ("IO.try_write_error_line \"x\"", "IO"),
    ] {
        let main = format!("namespace App\n\nlet action = {call}\n0\n");
        let error = analyze_modules(&[("Main.tz", &main), own]).unwrap_err();
        assert_eq!(error.code, "E1002", "{main}\n{}", error.message);
        assert_eq!(error.kind, Some("unknown_module_member"), "{main}");
        assert!(
            error
                .message
                .starts_with(&format!("module '{module}' has no function")),
            "{main}\n{}",
            error.message
        );
    }
    let main = "namespace App\n\nlet action = std::IO.write_line \"x\"\n0\n";
    let error = analyze_modules(&[("Main.tz", main), own]).unwrap_err();
    assert_eq!(error.kind, Some("renamed_io_function"), "{}", error.message);
    // A module `IO` of the program that defines the old name has it.
    analyze_modules(&[
        ("Main.tz", "namespace App\n\nIO.write_line 4\n"),
        (
            "App/IO.tz",
            "namespace App\n\ndef write_line :: i64 -> i64\nfn write_line n = n + 1\n",
        ),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
}

#[test]
fn old_names_with_std_report_e1040_as_written() {
    // E18: `std::` before the module of an old name gives the E1040 of the bare name, and the
    // message and the fix keep `std::`.
    for (source, written, kind, message, replacement) in [
        (
            "let pair: (DataChannel.Sender<i64> * DataChannel.Receiver<i64>) = std::Channel.bounded 3\n0\n",
            "std::Channel.bounded",
            "renamed_to_data_channel",
            "'std::Channel.bounded' is now 'std::DataChannel.bounded'",
            Some("std::DataChannel.bounded"),
        ),
        (
            "def f :: ref std::Channel.Sender<i64> -> i64\nfn f _sender = 0\n\n0\n",
            "std::Channel.Sender",
            "renamed_to_data_channel",
            "'std::Channel.Sender' is now 'std::DataChannel.Sender'",
            Some("std::DataChannel.Sender"),
        ),
        (
            "let connect = std::Net.connect_async\n0\n",
            "std::Net.connect_async",
            "removed_net_async",
            "'std::Net.connect_async' was removed",
            None,
        ),
        (
            "let run = std::Task.run\n0\n",
            "std::Task.run",
            "removed_task_api",
            "'std::Task.run' was removed",
            None,
        ),
        (
            "let base = 10i64\nlet values = std::Task.scope (ref base) 4 (\\shared index -> deref shared + index)\nArray.sum (ref values)\n",
            "std::Task.scope",
            "removed_task_api",
            "'std::Task.scope' was removed",
            Some("std::Routine.scope"),
        ),
        (
            "let run = std::Async.run\n0\n",
            "std::Async.run",
            "removed_async",
            "'std::Async.run' was removed",
            None,
        ),
        (
            "def f :: ref std::Async.Operation -> i64\nfn f _operation = 0\n\n0\n",
            "std::Async.Operation",
            "removed_async",
            "the type 'std::Async.Operation' was removed",
            None,
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, "E1040", "{source}\n{}", error.message);
        assert_eq!(error.kind, Some(kind), "{source}");
        assert_eq!(error.message, message, "{source}");
        // The help of the name written without `std::`.
        let bare = analyze(&source.replacen("std::", "", 1)).expect_err(source);
        assert_eq!(bare.code, "E1040", "{source}");
        assert!(error.help.is_some(), "{source}");
        assert_eq!(error.help, bare.help, "{source}");
        let start = source.find(written).expect("the old name");
        assert_eq!(
            (error.span.start, error.span.end),
            (start, start + written.len()),
            "{source}"
        );
        match replacement {
            Some(text) => {
                assert_eq!(error.fixes.len(), 1, "{source}");
                let fix = &error.fixes[0];
                assert_eq!(fix.applicability.as_str(), "certain", "{source}");
                assert_eq!(fix.title, format!("write '{text}'"), "{source}");
                assert_eq!(fix.edits.len(), 1, "{source}");
                assert_eq!(fix.edits[0].text, text, "{source}");
                assert_eq!(
                    (fix.edits[0].span.start, fix.edits[0].span.end),
                    (error.span.start, error.span.end),
                    "{source}"
                );
            }
            None => assert!(error.fixes.is_empty(), "{source}"),
        }
    }
    // The same names without `std::` keep their messages.
    let error = analyze("let run = Task.run\n0\n").unwrap_err();
    assert_eq!(error.message, "'Task.run' was removed");
}

#[test]
fn a_module_of_the_program_with_an_old_module_name_is_its_own() {
    // E18: a module `Channel`, `Net`, `Task` or `Async` of the program's namespace is not the std
    // one (or the removed one): a name that it lacks is the E1002 or E1004 of any module, without
    // a fix, and a name that it defines is used. `std::Channel` still names the std module.
    let own = |module: &str| {
        (
            format!("App/{module}.tz"),
            "namespace App\n\nrecord Thing { id: i64 }\n\ndef bounded :: i64 -> i64\nfn bounded n = n + 1\n\ndef hello :: unit -> i64\nfn hello _unit = 1\n"
                .to_owned(),
        )
    };
    for (module, body, code, kind) in [
        (
            "Channel",
            "let a = Channel.clone_sender 3\n0\n",
            "E1002",
            "unknown_module_member",
        ),
        (
            "Net",
            "let a = Net.connect_async 3\n0\n",
            "E1002",
            "unknown_module_member",
        ),
        (
            "Task",
            "let a = Task.run 3\n0\n",
            "E1002",
            "unknown_module_member",
        ),
        (
            "Async",
            "let a = Async.run 3\n0\n",
            "E1002",
            "unknown_module_member",
        ),
        (
            "Channel",
            "def f :: ref Channel.Sender<i64> -> i64\nfn f _sender = 0\n\n0\n",
            "E1004",
            "unknown_type_name",
        ),
        (
            "Async",
            "def f :: ref Async.Operation -> i64\nfn f _operation = 0\n\n0\n",
            "E1004",
            "unknown_type_name",
        ),
    ] {
        let (path, text) = own(module);
        let main = format!("namespace App\n\n{body}");
        let error = analyze_modules(&[("Main.tz", &main), (&path, &text)]).unwrap_err();
        assert_eq!(error.code, code, "{main}\n{}", error.message);
        assert_eq!(error.kind, Some(kind), "{main}\n{}", error.message);
        assert!(error.fixes.is_empty(), "{main}");
        let prefix = if code == "E1002" {
            format!("module '{module}' has no function or union case")
        } else {
            "unknown ".to_owned()
        };
        assert!(
            error.message.starts_with(&prefix),
            "{main}\n{}",
            error.message
        );
        // E1002 points at the member, E1004 at the qualified type name.
        let at = main.find(&format!("{module}.")).unwrap();
        let member: String = main[at + module.len() + 1..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let end = at + module.len() + 1 + member.len();
        let start = if code == "E1002" {
            at + module.len() + 1
        } else {
            at
        };
        assert_eq!((error.span.start, error.span.end), (start, end), "{main}");
    }
    // A type that the module defines is used, also one that the std module had.
    analyze_modules(&[
        (
            "Main.tz",
            "namespace App\n\ndef f :: Channel.Sender<i64> -> i64\nfn f sender = sender.id\n\nf (Channel.Sender { id: 3 })\n",
        ),
        ("App/Channel.tz", "namespace App\n\nrecord Sender<'a> { id: 'a }\n"),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    analyze_modules(&[
        (
            "Main.tz",
            "namespace App\n\ndef f :: Async.Operation -> i64\nfn f operation = operation.id\n\nf (Async.Operation { id: 3 })\n",
        ),
        ("App/Async.tz", "namespace App\n\nrecord Operation { id: i64 }\n"),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    // A name that the module defines is used, also one that the std module had.
    let (path, text) = own("Channel");
    analyze_modules(&[
        ("Main.tz", "namespace App\n\nChannel.bounded 3\n"),
        (&path, &text),
    ])
    .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    // `std::Channel` is the std module beside the program's own `Channel`.
    let main = "namespace App\n\nlet pair: (DataChannel.Sender<i64> * DataChannel.Receiver<i64>) = std::Channel.bounded 3\n0\n";
    let error = analyze_modules(&[("Main.tz", main), (&path, &text)]).unwrap_err();
    assert_eq!(error.code, "E1040", "{}", error.message);
    assert_eq!(error.kind, Some("renamed_to_data_channel"));
    assert_eq!(error.fixes[0].edits[0].text, "std::DataChannel.bounded");
}

#[test]
fn tsuzuri_fix_writes_the_data_channel_names_with_std() {
    // E18: one round of `tsuzuri fix` moves the old names written with `std::` and keeps it.
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-removed-std-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let old = "let pair: (std::Channel.Sender<i64> * std::Channel.Receiver<i64>) = std::Channel.bounded 3\nmatch pair with\n| (sender, _receiver) ->\n    let _other = std::Channel.clone_sender (ref sender)\n    0\n";
    std::fs::write(directory.join("Main.tz"), old).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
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
    let summary: serde_json::Value =
        serde_json::from_str(stdout.lines().last().expect("a summary")).unwrap();
    assert_eq!(summary["rounds"], 1, "{stdout}");
    assert_eq!(summary["applied"], 4, "{stdout}");
    assert_eq!(summary["remaining_errors"], 0, "{stdout}");
    assert_eq!(
        std::fs::read_to_string(directory.join("Main.tz")).unwrap(),
        old.replace("std::Channel.", "std::DataChannel.")
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn a_rename_shows_the_other_errors_of_the_function() {
    // E18 D1: the name that replaced an old one is checked as a whole expression, so the function
    // is not poisoned: the errors that the fixed program has (here E1015 of the unannotated
    // channel) come with the E1040, and `tsuzuri fix` applies the rename instead of refusing an
    // error that it would only reveal.
    let errors = analyze_all("let a = Channel.bounded 3\n0\n").expect_err("errors");
    let mut codes: Vec<&str> = errors.diagnostics.iter().map(|error| error.code).collect();
    codes.sort();
    assert_eq!(codes, ["E1015", "E1040"]);
    let fixed = analyze_all("let a = DataChannel.bounded 3\n0\n").expect_err("errors");
    assert_eq!(
        fixed
            .diagnostics
            .iter()
            .map(|error| error.code)
            .collect::<Vec<_>>(),
        ["E1015"]
    );
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-removed-reveal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("Main.tz"),
        "let a = IO.write_line 3\nlet b = Channel.bounded 3\n0\n",
    )
    .unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("fix")
        .arg(&directory)
        .arg("--json")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    let summary: serde_json::Value = serde_json::from_str(
        stdout
            .lines()
            .find(|line| line.contains("\"event\":\"summary\""))
            .expect("a summary"),
    )
    .unwrap();
    assert_eq!(summary["applied"], 2, "{stdout}");
    assert_eq!(summary["remaining_errors"], 1, "{stdout}");
    assert_eq!(
        std::fs::read_to_string(directory.join("Main.tz")).unwrap(),
        "let a = IO.puts 3\nlet b = DataChannel.bounded 3\n0\n"
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn the_replacement_says_std_where_the_program_has_the_module() {
    // E18: where the bare replacement module would name a module of the program (its own
    // `DataChannel` or `Routine`), the message, the recovery and the certain fix say `std::`, so
    // the fixed program calls the std function as the old name did.
    let modules = [
        (
            "App/DataChannel.tz",
            "namespace App\n\nrecord Sender<'a> { value: 'a }\n\ndef bounded :: i64 -> i64\nfn bounded n = n + 1\n",
        ),
        (
            "App/Routine.tz",
            "namespace App\n\ndef scope :: ref i64 -> i64 -> (ref i64 -> i64 -> i64) -> i64\nfn scope _base n _f = n\n",
        ),
    ];
    for (body, message, replacement) in [
        (
            "let pair: (std::DataChannel.Sender<i64> * std::DataChannel.Receiver<i64>) = Channel.bounded 3\n0\n",
            "'Channel.bounded' is now 'std::DataChannel.bounded'",
            "std::DataChannel.bounded",
        ),
        (
            "let base = 10i64\nlet values = Task.scope (ref base) 4 (\\shared index -> deref shared + index)\nArray.sum (ref values)\n",
            "'Task.scope' was removed",
            "std::Routine.scope",
        ),
        (
            "def f :: ref Channel.Sender<i64> -> i64\nfn f _sender = 0\n\n0\n",
            "'Channel.Sender' is now 'std::DataChannel.Sender'",
            "std::DataChannel.Sender",
        ),
    ] {
        let main = format!("namespace App\n\n{body}");
        let mut sources = vec![("Main.tz", main.as_str())];
        sources.extend(modules);
        let error = analyze_modules(&sources).unwrap_err();
        assert_eq!(error.code, "E1040", "{main}\n{}", error.message);
        assert_eq!(error.message, message, "{main}");
        assert_eq!(error.fixes[0].edits[0].text, replacement, "{main}");
        assert_eq!(error.fixes[0].title, format!("write '{replacement}'"));
        // The fixed program is the std one: it checks, beside the program's modules.
        let fixed = format!(
            "{}{}{}",
            &main[..error.fixes[0].edits[0].span.start],
            replacement,
            &main[error.fixes[0].edits[0].span.end..]
        );
        let mut sources = vec![("Main.tz", fixed.as_str())];
        sources.extend(modules);
        analyze_modules(&sources).unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    }
    // Without such a module, the replacement stays bare.
    let error = analyze("let base = 10i64\nlet values = Task.scope (ref base) 4 (\\shared index -> deref shared + index)\nArray.sum (ref values)\n").unwrap_err();
    assert_eq!(error.fixes[0].edits[0].text, "Routine.scope");
    // Two `using` namespaces that each hold a module `DataChannel` make the bare name ambiguous:
    // the fix says `std::` too.
    let main = "namespace App\nusing Lib1\nusing Lib2\n\ndef f :: ref Channel.Sender<i64> -> i64\nfn f _sender = 0\n\n0\n";
    let libraries = [
        (
            "Lib1/DataChannel.tz",
            "namespace Lib1\n\ndef one :: i64 -> i64\nfn one n = n\n",
        ),
        (
            "Lib2/DataChannel.tz",
            "namespace Lib2\n\ndef two :: i64 -> i64\nfn two n = n\n",
        ),
    ];
    let mut sources = vec![("Main.tz", main)];
    sources.extend(libraries);
    let error = analyze_modules(&sources).unwrap_err();
    assert_eq!(error.code, "E1040", "{}", error.message);
    assert_eq!(error.fixes[0].edits[0].text, "std::DataChannel.Sender");
    let fixed = main.replace("Channel.Sender", "std::DataChannel.Sender");
    let mut sources = vec![("Main.tz", fixed.as_str())];
    sources.extend(libraries);
    analyze_modules(&sources).unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    // A namespace `std` of the program with a module `DataChannel` takes `std::DataChannel` from
    // `App`, and the program's own `DataChannel` takes the bare name: no spelling names the std
    // module, so the E1040 has no fix.
    let main = "namespace App\n\nlet pair = Channel.bounded 3\n0\n";
    let error = analyze_modules(&[
        ("Main.tz", main),
        (
            "App/DataChannel.tz",
            "namespace App\n\ndef bounded :: i64 -> i64\nfn bounded n = n\n",
        ),
        (
            "App/std/DataChannel.tz",
            "namespace App::std\n\ndef bounded :: i64 -> i64\nfn bounded n = n\n",
        ),
    ])
    .unwrap_err();
    assert_eq!(error.code, "E1040", "{}", error.message);
    assert_eq!(error.kind, Some("renamed_to_data_channel"));
    assert!(error.fixes.is_empty(), "{:?}", error.fixes);
    // A local binding named like the replacement module takes the bare name in a value
    // position: the fix says `std::`, and the fixed program calls the std function.
    let source = "record Box { bounded: i64 -> i64, scope: i64 -> i64 }\n\ndef f :: unit -> i64\nfn f _unit = {\n    let DataChannel = Box { bounded: \\n -> n + 1, scope: \\n -> n };\n    let pair: (std::DataChannel.Sender<i64> * std::DataChannel.Receiver<i64>) = Channel.bounded 3;\n    0\n}\n\n0\n";
    let error = analyze(source).unwrap_err();
    assert_eq!(error.code, "E1040", "{}", error.message);
    assert_eq!(
        error.message,
        "'Channel.bounded' is now 'std::DataChannel.bounded'"
    );
    assert_eq!(error.fixes[0].edits[0].text, "std::DataChannel.bounded");
    let source = "record Box { scope: i64 -> i64 }\n\ndef f :: unit -> i64\nfn f _unit = {\n    let Routine = Box { scope: \\n -> n };\n    let base = 10i64;\n    let values = Task.scope (ref base) 4 (\\shared index -> deref shared + index);\n    Array.sum (ref values)\n}\n\n0\n";
    let error = analyze(source).unwrap_err();
    assert_eq!(error.code, "E1040", "{}", error.message);
    assert_eq!(error.fixes[0].edits[0].text, "std::Routine.scope");
}

#[test]
fn the_channel_call_rewrite_writes_a_data_channel_that_keeps_its_meaning() {
    // E19: `Channel.recv` given an end of a DataChannel becomes `DataChannel.recv`, written so
    // that the name is the std module where the call is: bare as before, `std::` where a module or
    // a local binding of the program takes the bare name, and no fix where neither spelling names
    // the std module.
    let body = "def f :: own std::DataChannel.Receiver<i64> -> i64\nfn f receiver =\n    match Channel.recv (ref receiver) with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n\n0\n";
    let check = |sources: &[(&str, &str)]| {
        let error = analyze_modules(sources).unwrap_err();
        assert_eq!(error.code, "E1040", "{}", error.message);
        assert_eq!(
            error.kind,
            Some("renamed_to_data_channel"),
            "{}",
            error.message
        );
        error
    };
    // A module `DataChannel` of the program's namespace takes the bare name.
    let main = format!("namespace App\n\n{body}");
    let own = (
        "App/DataChannel.tz",
        "namespace App\n\ndef recv :: ref i64 -> i64\nfn recv value = deref value\n",
    );
    let error = check(&[("Main.tz", &main), own]);
    assert_eq!(
        error.message,
        "'Channel.recv' of a DataChannel.Receiver is now 'std::DataChannel.recv'"
    );
    assert_eq!(error.fixes[0].title, "write 'std::DataChannel.recv'");
    let edit = &error.fixes[0].edits[0];
    assert_eq!(edit.text, "std::DataChannel.recv");
    let fixed = format!(
        "{}{}{}",
        &main[..edit.span.start],
        edit.text,
        &main[edit.span.end..]
    );
    analyze_modules(&[("Main.tz", &fixed), own])
        .unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    // A local binding named `DataChannel` takes the bare name too.
    let local = "record Box { recv: i64 }\n\ndef f :: own std::DataChannel.Receiver<i64> -> i64\nfn f receiver = {\n    let DataChannel = Box { recv: 1 };\n    match Channel.recv (ref receiver) with\n    | Maybe.Some v -> v + DataChannel.recv\n    | Maybe.None -> 0\n}\n\n0\n";
    let error = check(&[("Main.tz", local)]);
    assert_eq!(error.fixes[0].edits[0].text, "std::DataChannel.recv");
    // A namespace `std` of the program with a module `DataChannel`, beside the program's own
    // `DataChannel`: no spelling names the std module from `App`, so there is no fix. The
    // receiver comes from another namespace, so `Main` does not name `DataChannel` itself.
    let nested = (
        "App/std/DataChannel.tz",
        "namespace App::std\n\ndef recv :: ref i64 -> i64\nfn recv value = deref value\n",
    );
    let make = (
        "Lib/Make.tz",
        "namespace Lib\n\ndef pair :: unit -> (DataChannel.Sender<i64> * DataChannel.Receiver<i64>)\nfn pair _unit = DataChannel.bounded 3\n",
    );
    let main = "namespace App\n\nlet p = Lib::Make.pair ()\nmatch p with\n| (_sender, receiver) ->\n    match Channel.recv (ref receiver) with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n";
    let error = check(&[("Main.tz", main), own, nested, make]);
    assert_eq!(
        error.message,
        "'Channel.recv' of a DataChannel.Receiver is now 'DataChannel.recv'"
    );
    assert!(error.fixes.is_empty(), "{:?}", error.fixes);
    // With only the program's `DataChannel`, the same call gets `std::`.
    let error = check(&[("Main.tz", main), own, make]);
    assert_eq!(error.fixes[0].edits[0].text, "std::DataChannel.recv");
    // A written `std::` that the program's namespace `std` takes: no fix either.
    let written = main.replace("match Channel.recv", "match std::Channel.recv");
    let error = analyze_modules(&[("Main.tz", &written), nested, make]).unwrap_err();
    assert_eq!(error.code, "E1040", "{}", error.message);
    assert!(error.fixes.is_empty(), "{:?}", error.fixes);
    // `std::Channel.recv` keeps `std::` where `std::DataChannel` is the std module, and has no
    // fix where the program's namespace `std` takes it.
    let written = body.replace("match Channel.recv", "match std::Channel.recv");
    let error = check(&[("Main.tz", &written)]);
    assert_eq!(error.fixes[0].edits[0].text, "std::DataChannel.recv");
    // Without such modules or bindings, the bare name stays.
    let error = check(&[("Main.tz", body)]);
    assert_eq!(error.fixes[0].edits[0].text, "DataChannel.recv");
    // The pipeline form and `Channel.send` choose the same way, with a module and with a local
    // binding of the program.
    let piped = body.replace(
        "match Channel.recv (ref receiver)",
        "match (ref receiver) |> Channel.recv",
    );
    let main = format!("namespace App\n\n{piped}");
    let error = check(&[("Main.tz", &main), own]);
    assert_eq!(error.fixes[0].edits[0].text, "std::DataChannel.recv");
    let local_piped = local.replace(
        "match Channel.recv (ref receiver)",
        "match (ref receiver) |> Channel.recv",
    );
    let error = check(&[("Main.tz", &local_piped)]);
    assert_eq!(error.fixes[0].edits[0].text, "std::DataChannel.recv");
    let send = "def f :: ref std::DataChannel.Sender<i64> -> i64\nfn f sender =\n    match Channel.send sender 1 with\n    | Result.Ok _ -> 1\n    | Result.Error _ -> 0\n\n0\n";
    let main = format!("namespace App\n\n{send}");
    let error = check(&[("Main.tz", &main), own]);
    assert_eq!(
        error.message,
        "'Channel.send' of a DataChannel.Sender is now 'std::DataChannel.send'"
    );
    assert_eq!(error.fixes[0].edits[0].text, "std::DataChannel.send");
    let error = check(&[("Main.tz", send)]);
    assert_eq!(error.fixes[0].edits[0].text, "DataChannel.send");
}

#[test]
fn the_counts_follow_every_channel_call_rewrite_past_the_display_limit() {
    // E19: the counts of the codes, which the language server compares to offer a quick fix,
    // count every old `Channel.recv` given an end of a DataChannel as the E1040 it becomes, also
    // the ones past the 50 shown diagnostics, so fixing one lowers the count of E1040.
    let mut source = String::new();
    for index in 0..51 {
        source.push_str(&format!(
            "def f{index} :: own DataChannel.Receiver<i64> -> i64\nfn f{index} receiver =\n    match Channel.recv (ref receiver) with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n\n"
        ));
    }
    source.push_str("0\n");
    let errors = analyze_all(&source).expect_err("old names");
    assert_eq!(errors.diagnostics.len(), 50);
    assert_eq!(errors.omitted, 1);
    assert!(
        errors
            .diagnostics
            .iter()
            .all(|error| error.kind == Some("renamed_to_data_channel")),
        "{:?}",
        errors
            .diagnostics
            .iter()
            .map(|error| &error.message)
            .collect::<Vec<_>>()
    );
    use tsuzuri::diagnostic::Severity;
    assert_eq!(errors.counts.get(&(Severity::Error, "E1040")), Some(&51));
    assert_eq!(errors.counts.get(&(Severity::Error, "E1003")), None);
    // After one fix, one fewer.
    let fixed = source.replacen("match Channel.recv", "match DataChannel.recv", 1);
    let errors = analyze_all(&fixed).expect_err("old names");
    assert_eq!(errors.counts.get(&(Severity::Error, "E1040")), Some(&50));
}

#[test]
fn the_counts_follow_only_the_calls_that_the_rewrite_turns_into_e1040() {
    // E19: a call whose types make it a candidate but whose callee is not written as the old name
    // (`(+Channel.recv)`) stays an E1003, also past the 50 shown diagnostics, so the counts move
    // only the calls that become E1040s, and fixing one of them lowers E1040 and leaves E1003.
    let function = |index: usize, call: &str| {
        format!(
            "def f{index} :: own DataChannel.Receiver<i64> -> i64\nfn f{index} receiver =\n    match {call} (ref receiver) with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n\n"
        )
    };
    let mut source: String = (0..50)
        .map(|index| function(index, "Channel.recv"))
        .collect();
    source.push_str(&function(50, "(+Channel.recv)"));
    source.push_str("0\n");
    use tsuzuri::diagnostic::Severity;
    let errors = analyze_all(&source).expect_err("old names");
    assert_eq!(errors.omitted, 1);
    assert_eq!(errors.counts.get(&(Severity::Error, "E1040")), Some(&50));
    assert_eq!(errors.counts.get(&(Severity::Error, "E1003")), Some(&1));
    let fixed = source.replacen("match Channel.recv", "match DataChannel.recv", 1);
    let errors = analyze_all(&fixed).expect_err("old names");
    assert_eq!(errors.counts.get(&(Severity::Error, "E1040")), Some(&49));
    assert_eq!(errors.counts.get(&(Severity::Error, "E1003")), Some(&1));
    // The shown `(+Channel.recv)` stays the E1003 that it is.
    assert!(
        errors.diagnostics.iter().any(|error| error.code == "E1003"),
        "{:?}",
        errors
            .diagnostics
            .iter()
            .map(|error| &error.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_union_named_like_the_replacement_module_makes_the_fix_say_std() {
    // E20: the module's own `union DataChannel` takes a bare `DataChannel.bounded` (its cases come
    // first), so the certain fixes of `Channel.bounded` and of an old `Channel.recv` write
    // `std::DataChannel`, which names the std module, and the fixed programs check.
    for (source, replacement) in [
        (
            "union DataChannel = Open | Closed\n\nlet pair: (std::DataChannel.Sender<i64> * std::DataChannel.Receiver<i64>) = Channel.bounded 3\n0\n",
            "std::DataChannel.bounded",
        ),
        (
            "union DataChannel = Open | Closed\n\ndef f :: own std::DataChannel.Receiver<i64> -> i64\nfn f receiver =\n    match Channel.recv (ref receiver) with\n    | Maybe.Some v -> v\n    | Maybe.None -> 0\n\n0\n",
            "std::DataChannel.recv",
        ),
        (
            "union Routine = Idle | Busy\n\nlet base = 10i64\nlet values = Task.scope (ref base) 4 (\\shared index -> deref shared + index)\nArray.sum (ref values)\n",
            "std::Routine.scope",
        ),
        // `std::Channel` beside the module's own `union Channel` is the std module, so its old
        // names are the E1040 of the std ones.
        (
            "union Channel = Open | Closed\n\nlet pair: (std::DataChannel.Sender<i64> * std::DataChannel.Receiver<i64>) = std::Channel.bounded 3\n0\n",
            "std::DataChannel.bounded",
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, "E1040", "{source}\n{}", error.message);
        let edit = &error.fixes[0].edits[0];
        assert_eq!(edit.text, replacement, "{source}");
        let fixed = format!(
            "{}{}{}",
            &source[..edit.span.start],
            edit.text,
            &source[edit.span.end..]
        );
        analyze(&fixed).unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    }
}

/// KS03: all 32 renamed std functions across 7 modules (`Dir`, `File`, `Path`, `Env`, `Time`,
/// `Char`, `Utf8Char`), with sample call arguments that type-check against the new name.
const RENAMED_KS03: [(&str, &str, &str, &str); 32] = [
    ("Dir", "create", "make", "\"d\""),
    ("Dir", "remove", "rm", "\"d\""),
    ("Dir", "list", "ls", "\".\""),
    ("File", "metadata", "stat", "\"f\""),
    ("File", "link_metadata", "lstat", "\"f\""),
    ("File", "remove", "rm", "\"f\""),
    ("File", "read_bytes", "read_all", "\"f\""),
    ("File", "read_text", "reads", "\"f\""),
    ("File", "write_bytes", "write_all", "\"f\" [1ubyte]"),
    ("File", "write_text", "writes", "\"f\" \"x\""),
    ("File", "append_text", "append", "\"f\" \"x\""),
    ("Path", "file_name", "base", "\"a/b.txt\""),
    ("Path", "parent", "up", "\"a/b.txt\""),
    ("Path", "extension", "ext", "\"a/b.txt\""),
    ("Env", "current_dir", "cwd", "()"),
    ("Env", "executable_path", "exe", "()"),
    ("Env", "os_version", "os", "()"),
    ("Time", "monotonic_ns", "mono", "()"),
    ("Time", "unix_ns", "unix", "()"),
    ("Time", "sleep_ms", "msleep", "1"),
    ("Char", "is_ascii_alphabetic", "is_alpha", "'a'"),
    ("Char", "is_ascii_digit", "is_digit", "'5'"),
    ("Char", "is_ascii_lower", "is_lower", "'a'"),
    ("Char", "is_ascii_upper", "is_upper", "'A'"),
    ("Char", "to_ascii_lower", "lower", "'A'"),
    ("Char", "to_ascii_upper", "upper", "'a'"),
    ("Utf8Char", "is_ascii_alphabetic", "is_alpha", "u8'a'"),
    ("Utf8Char", "is_ascii_digit", "is_digit", "u8'5'"),
    ("Utf8Char", "is_ascii_lower", "is_lower", "u8'a'"),
    ("Utf8Char", "is_ascii_upper", "is_upper", "u8'A'"),
    ("Utf8Char", "to_ascii_lower", "lower", "u8'A'"),
    ("Utf8Char", "to_ascii_upper", "upper", "u8'a'"),
];

#[test]
fn ks03_all_32_old_std_names_report_e1040_and_fix_cleanly() {
    for (module, old, new, args) in RENAMED_KS03 {
        let source = format!("let _v = {module}.{old} {args}\n0\n");
        let error = analyze(&source).expect_err(&source);
        assert_eq!(error.code, "E1040", "{source}\n{}", error.message);
        assert_eq!(error.kind, Some("renamed_std_function"), "{source}");
        assert_eq!(
            error.message,
            format!("'{module}.{old}' is now '{module}.{new}'"),
            "{source}"
        );
        let written = format!("{module}.{old}");
        let start = source.find(&written).unwrap();
        assert_eq!(
            (error.span.start, error.span.end),
            (start, start + written.len()),
            "{source}"
        );
        assert_eq!(error.fixes.len(), 1, "{source}");
        let fix = &error.fixes[0];
        assert_eq!(fix.applicability.as_str(), "certain", "{source}");
        assert_eq!(fix.title, format!("write '{module}.{new}'"), "{source}");
        assert_eq!(fix.edits.len(), 1, "{source}");
        let edit = &fix.edits[0];
        assert_eq!(edit.text, new, "{source}");
        assert_eq!(
            (edit.span.start, edit.span.end),
            (start + module.len() + 1, start + written.len()),
            "{source}"
        );
        let fixed = format!(
            "{}{}{}",
            &source[..edit.span.start],
            edit.text,
            &source[edit.span.end..]
        );
        analyze(&fixed).unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    }
}

#[test]
fn ks03_std_prefix_spaces_pipes_and_type_apply_report_e1040() {
    for (source, written, message, title, expected) in [
        (
            "let _v = std::Dir.create \"d\"\n0\n",
            "std::Dir.create",
            "'std::Dir.create' is now 'std::Dir.make'",
            "write 'std::Dir.make'",
            "let _v = std::Dir.make \"d\"\n0\n",
        ),
        (
            "let _v = Path . file_name \"a/b.txt\"\n0\n",
            "Path . file_name",
            "'Path.file_name' is now 'Path.base'",
            "write 'Path.base'",
            "let _v = Path . base \"a/b.txt\"\n0\n",
        ),
        (
            "let _v = \"a/b.txt\" |> Path.extension\n0\n",
            "Path.extension",
            "'Path.extension' is now 'Path.ext'",
            "write 'Path.ext'",
            "let _v = \"a/b.txt\" |> Path.ext\n0\n",
        ),
        (
            "let _v = 'A' |> std::Char.to_ascii_lower\n0\n",
            "std::Char.to_ascii_lower",
            "'std::Char.to_ascii_lower' is now 'std::Char.lower'",
            "write 'std::Char.lower'",
            "let _v = 'A' |> std::Char.lower\n0\n",
        ),
        (
            "let _v = (Env.current_dir) ()\n0\n",
            "Env.current_dir",
            "'Env.current_dir' is now 'Env.cwd'",
            "write 'Env.cwd'",
            "let _v = (Env.cwd) ()\n0\n",
        ),
    ] {
        let error = analyze(source).expect_err(source);
        assert_eq!(error.code, "E1040", "{source}\n{}", error.message);
        assert_eq!(error.kind, Some("renamed_std_function"), "{source}");
        assert_eq!(error.message, message, "{source}");
        let start = source.find(written).unwrap();
        assert_eq!(
            (error.span.start, error.span.end),
            (start, start + written.len()),
            "{source}"
        );
        let fix = &error.fixes[0];
        assert_eq!(fix.title, title, "{source}");
        let edit = &fix.edits[0];
        let fixed = format!(
            "{}{}{}",
            &source[..edit.span.start],
            edit.text,
            &source[edit.span.end..]
        );
        assert_eq!(fixed, expected, "{source}");
        analyze(&fixed).unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    }
    // `TypeApply` (`Module.old::<...>`) also reports `E1040` rather than `E1002`.
    let ta = "let _f = Dir.create::<i64>\n0\n";
    let error = analyze(ta).expect_err(ta);
    assert_eq!(error.code, "E1040", "{ta}\n{}", error.message);
    assert_eq!(error.kind, Some("renamed_std_function"), "{ta}");
}

#[test]
fn ks03_tsuzuri_fix_migrates_all_32_names_in_one_round() {
    let directory =
        std::env::temp_dir().join(format!("tsuzuri-ks03-fix-all-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let mut old_lines = String::from("def main :: unit -> i32 = \\() ->\n");
    let mut new_lines = String::from("def main :: unit -> i32 = \\() ->\n");
    for (idx, (module, old, new, args)) in RENAMED_KS03.iter().enumerate() {
        let (old_expr, new_expr) = match idx % 4 {
            0 => (
                format!("std::{module}.{old} {args}"),
                format!("std::{module}.{new} {args}"),
            ),
            1 => (
                format!("{module} . {old} {args}"),
                format!("{module} . {new} {args}"),
            ),
            2 if !args.contains(' ') && *args != "()" => (
                format!("{args} |> {module}.{old}"),
                format!("{args} |> {module}.{new}"),
            ),
            _ => (
                format!("{module}.{old} {args}"),
                format!("{module}.{new} {args}"),
            ),
        };
        old_lines.push_str(&format!("    let _v{idx} = {old_expr}\n"));
        new_lines.push_str(&format!("    let _v{idx} = {new_expr}\n"));
    }
    old_lines.push_str("    0\n");
    new_lines.push_str("    0\n");
    std::fs::write(directory.join("Main.tz"), &old_lines).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["fix", directory.to_str().unwrap(), "--json"])
        .env("TSUZURI_CACHE_DIR", "")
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
    let fixes: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["event"] == "fix")
        .collect();
    assert_eq!(fixes.len(), 32, "{stdout}");
    for fix in fixes {
        assert_eq!(fix["status"], "applied", "{stdout}");
        assert_eq!(fix["round"], 1, "{stdout}");
        assert_eq!(fix["code"], "E1040", "{stdout}");
        assert_eq!(fix["kind"], "renamed_std_function", "{stdout}");
    }
    let summary = events.last().expect("summary");
    assert_eq!(summary["rounds"], 1, "{stdout}");
    assert_eq!(summary["stop"], "fixed_point", "{stdout}");
    assert_eq!(summary["applied"], 32, "{stdout}");
    assert_eq!(summary["remaining_errors"], 0, "{stdout}");
    assert_eq!(
        std::fs::read_to_string(directory.join("Main.tz")).unwrap(),
        new_lines
    );
    let check = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["check", directory.to_str().unwrap()])
        .env("TSUZURI_CACHE_DIR", "")
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn ks03_user_defined_same_name_modules_keep_e1002_and_time_sleep_stays_distinct() {
    // S1: a user-defined module in its own namespace (`Tools/Dir.tz`, `Tools/Time.tz`) must keep
    // `E1002` (`unknown_module_member`), while `std::Dir` still emits `E1040`.
    let user_dir = (
        "Tools/Dir.tz",
        "namespace Tools\n\ndef custom :: unit -> i64 = \\() -> 1\n",
    );
    let user_time = (
        "Tools/Time.tz",
        "namespace Tools\n\ndef custom :: unit -> i64 = \\() -> 2\n",
    );
    for (call, own) in [
        ("Dir.create \"d\"", user_dir),
        ("Tools::Dir.list \".\"", user_dir),
        ("Time.monotonic_ns ()", user_time),
        ("Tools::Time.sleep_ms 1", user_time),
    ] {
        let main = format!("namespace Tools\n\nlet _x = {call}\n0\n");
        let error = analyze_modules(&[("Main.tz", &main), own]).unwrap_err();
        assert_eq!(error.code, "E1002", "{main}\n{}", error.message);
        assert_eq!(error.kind, Some("unknown_module_member"), "{main}");
        assert!(error.fixes.is_empty(), "{main}");
    }
    let std_main = "namespace Tools\n\nlet _x = std::Dir.create \"d\"\n0\n";
    let error = analyze_modules(&[("Main.tz", std_main), user_dir]).unwrap_err();
    assert_eq!(error.code, "E1040", "{}", error.message);
    assert_eq!(error.kind, Some("renamed_std_function"));
    assert_eq!(error.fixes[0].edits[0].text, "make");

    // S2: builtin `Time.sleep :: i64 -> unit` stays distinct from `Time.msleep :: i64 -> IO<Result<unit, Os.Error>>`.
    let distinct = "\
def main :: unit -> i32 = \\() ->
    let _u: unit = Time.sleep 1000
    let _io: IO<Result<unit, Os.Error>> = Time.msleep 1
    0
";
    analyze(distinct).unwrap_or_else(|e| panic!("{distinct}\n{}: {}", e.code, e.message));
}

#[test]
fn ks03_char_and_utf8char_new_names_evaluate_in_const_and_pure() {
    let source = "\
const C_ALPHA: bool = Utf8Char.is_alpha u8'g'
const C_DIGIT: bool = Utf8Char.is_digit u8'7'
const C_LOWER: bool = Utf8Char.is_lower u8'a'
const C_UPPER: bool = Utf8Char.is_upper u8'Z'
const C_TO_LOWER: utf8char = Utf8Char.lower u8'Q'
const C_TO_UPPER: utf8char = Utf8Char.upper u8'q'

pure def check_char :: own char -> bool = \\c ->
    Char.is_alpha c || Char.is_digit c || Char.is_lower (Char.lower c) || Char.is_upper (Char.upper c)

def main :: unit -> i32 = \\() ->
    if C_ALPHA && C_DIGIT && C_LOWER && C_UPPER && C_TO_LOWER == u8'q' && C_TO_UPPER == u8'Q' && check_char 'A' then 0 else 1
";
    analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
}

const KS04_SETUP: &str = "\
let _m_some: Maybe<i64> = Maybe.Some 5
let _r_ok: Result<i64, string> = Result.Ok 5
let _r_err: Result<i64, string> = Result.Error \"e\"
let _zs = Result.get (ZString.of \"hi\")
let _zu = Result.get (ZUtf8String.of u8\"hi\")
let mut _bbuf: [ubyte] = [49ubyte, 50ubyte, 0ubyte, 0ubyte, 0ubyte, 0ubyte, 0ubyte, 0ubyte]
let _bslice: [ubyte] = [49ubyte, 50ubyte]
let _sb = SmallBytes.empty()
let mut _bw_vec: Vec<ubyte> = Vec.empty()
let mut _sw_arr: [ubyte] = [0ubyte, 0ubyte, 0ubyte, 0ubyte, 0ubyte, 0ubyte, 0ubyte, 0ubyte]
let mut _sw = ByteWriter.buf (ref mut _sw_arr)
let mut _cur = BufIo.cursor [65ubyte, 66ubyte]
let mut _br = BufIo.reader (BufIo.cursor [65ubyte, 66ubyte])
let _bw_sink: Vec<ubyte> = Vec.empty()
let _bw_sink2: Vec<ubyte> = Vec.empty()
let _bw_sink3: Vec<ubyte> = Vec.empty()
let mut _bw = BufIo.writer _bw_sink
let _jv = Result.get (Json.parse u8\"1\")
";

/// KS04: all 112 renamed std function names across 11 modules (`Maybe`, `Result`, `String`,
/// `Utf8String`, `ZString`, `ZUtf8String`, `Bytes`, `SmallBytes`, `ByteWriter`, `BufIo`, `Json`),
/// including the 8 renamed builtins and `String.char_count` -> `String.len`.
const RENAMED_KS04: [(&str, &str, &str, &str); 112] = [
    ("Maybe", "default_value", "or", "0 _m_some"),
    ("Maybe", "default_with", "or_fn", "(\\() -> 0) _m_some"),
    ("Result", "default_value", "or", "0 _r_ok"),
    ("Result", "default_with", "or_fn", "(\\() -> 0) _r_ok"),
    ("Result", "is_error", "is_err", "(ref _r_err)"),
    ("Result", "get_error", "err", "_r_err"),
    ("Result", "map_error", "map_err", "(\\e -> e) _r_ok"),
    ("String", "length", "len", "\"abc\""),
    ("String", "char_count", "len", "\"abc\""),
    ("String", "starts_with", "has_pfx", "\"a\" \"abc\""),
    ("String", "ends_with", "has_sfx", "\"c\" \"abc\""),
    ("String", "to_ascii_lower", "lower", "\"ABC\""),
    ("String", "to_ascii_upper", "upper", "\"abc\""),
    ("String", "from_code_units", "of_u16", "[65i16u]"),
    ("String", "to_code_units", "to_u16", "\"A\""),
    ("Utf8String", "length", "len", "u8\"abc\""),
    ("Utf8String", "char_count", "count_chars", "u8\"abc\""),
    ("Utf8String", "starts_with", "has_pfx", "u8\"a\" u8\"abc\""),
    ("Utf8String", "ends_with", "has_sfx", "u8\"c\" u8\"abc\""),
    ("Utf8String", "to_ascii_lower", "lower", "u8\"ABC\""),
    ("Utf8String", "to_ascii_upper", "upper", "u8\"abc\""),
    ("Utf8String", "from_string", "of_str", "\"abc\""),
    ("Utf8String", "empty_decoder", "decoder", "()"),
    (
        "Utf8String",
        "decoder_has_pending",
        "has_pending",
        "(Utf8String.decoder ())",
    ),
    ("ZString", "to_string", "str", "(ref _zs)"),
    ("ZUtf8String", "to_utf8string", "utf8", "(ref _zu)"),
    ("Bytes", "find_byte", "find", "49ubyte (ref _bslice)"),
    (
        "Bytes",
        "find_byte_from",
        "find_from",
        "0 49ubyte (ref _bslice)",
    ),
    ("Bytes", "rfind_byte", "rfind", "49ubyte (ref _bslice)"),
    (
        "Bytes",
        "find_slice",
        "find_sub",
        "(ref _bslice) (ref _bslice)",
    ),
    (
        "Bytes",
        "rfind_slice",
        "rfind_sub",
        "(ref _bslice) (ref _bslice)",
    ),
    (
        "Bytes",
        "split_once_byte",
        "split_byte",
        "49ubyte (ref _bslice)",
    ),
    (
        "Bytes",
        "rsplit_once_byte",
        "rsplit_byte",
        "49ubyte (ref _bslice)",
    ),
    (
        "Bytes",
        "starts_with",
        "has_pfx",
        "(ref _bslice) (ref _bslice)",
    ),
    (
        "Bytes",
        "ends_with",
        "has_sfx",
        "(ref _bslice) (ref _bslice)",
    ),
    (
        "Bytes",
        "eq_ignore_ascii_case",
        "eq_fold",
        "(ref _bslice) (ref _bslice)",
    ),
    (
        "Bytes",
        "starts_with_ignore_ascii_case",
        "has_pfx_fold",
        "(ref _bslice) (ref _bslice)",
    ),
    ("Bytes", "trim_ascii", "trim", "(ref _bslice)"),
    ("Bytes", "trim_ascii_start", "trim_start", "(ref _bslice)"),
    ("Bytes", "trim_ascii_end", "trim_end", "(ref _bslice)"),
    ("Bytes", "parse_i64_ascii", "parse_i64", "(ref _bslice)"),
    ("Bytes", "parse_u64_ascii", "parse_u64", "(ref _bslice)"),
    ("Bytes", "parse_u64_hex_ascii", "parse_hex", "(ref _bslice)"),
    ("Bytes", "read_i64_ascii", "read_i64", "0 (ref _bslice)"),
    ("Bytes", "read_u64_ascii", "read_u64", "0 (ref _bslice)"),
    ("Bytes", "read_u64_hex_ascii", "read_hex", "0 (ref _bslice)"),
    ("Bytes", "write_i64_ascii", "put_i64", "0 1 (ref mut _bbuf)"),
    (
        "Bytes",
        "write_u64_ascii",
        "put_u64",
        "0 1i64u (ref mut _bbuf)",
    ),
    (
        "Bytes",
        "write_u64_hex_lower_ascii",
        "put_hex",
        "0 1i64u (ref mut _bbuf)",
    ),
    (
        "Bytes",
        "write_u64_hex_upper_ascii",
        "put_hex_up",
        "0 1i64u (ref mut _bbuf)",
    ),
    ("Bytes", "ascii_digits_i64", "digits_i64", "1"),
    ("Bytes", "ascii_digits_u64", "digits_u64", "1i64u"),
    ("Bytes", "ascii_hex_digits_u64", "hex_digits", "1i64u"),
    ("SmallBytes", "of_bytes", "of", "[1ubyte]"),
    ("SmallBytes", "to_bytes", "to_array", "(SmallBytes.empty())"),
    ("SmallBytes", "inline_capacity", "inline_cap", "()"),
    ("SmallBytes", "length", "len", "(ref _sb)"),
    ("SmallBytes", "capacity", "cap", "(ref _sb)"),
    (
        "ByteWriter",
        "write_byte",
        "u8",
        "65ubyte (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_bytes",
        "put",
        "(ref _bslice) (ref mut _bw_vec)",
    ),
    ("ByteWriter", "write_i64", "i64", "1 (ref mut _bw_vec)"),
    ("ByteWriter", "write_u64", "u64", "1i64u (ref mut _bw_vec)"),
    ("ByteWriter", "write_f64", "f64", "1.5 (ref mut _bw_vec)"),
    (
        "ByteWriter",
        "write_f64_fixed",
        "f64_fixed",
        "2 1.5 (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_string",
        "str",
        "\"a\" (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_utf8",
        "utf8",
        "u8\"a\" (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_hex_lower",
        "hex",
        "15i64u (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_hex_upper",
        "hex_up",
        "15i64u (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_json_escaped_bytes",
        "json_esc",
        "(ref _bslice) (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_json_escaped_string",
        "json_esc_str",
        "\"a\" (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_json_escaped_utf8",
        "json_esc_utf8",
        "u8\"a\" (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_html_escaped_bytes",
        "html_esc",
        "(ref _bslice) (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_html_escaped_string",
        "html_esc_str",
        "\"a\" (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_html_escaped_utf8",
        "html_esc_utf8",
        "u8\"a\" (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "write_url_encoded",
        "url_enc",
        "(ref _bslice) (ref mut _bw_vec)",
    ),
    (
        "ByteWriter",
        "decode_url_into",
        "url_dec_into",
        "false (ref _bslice) (ref mut _bw_vec)",
    ),
    ("ByteWriter", "slice_writer", "buf", "(ref mut _bbuf)"),
    ("ByteWriter", "slice_as_bytes", "buf_bytes", "(ref _sw)"),
    ("ByteWriter", "slice_written", "buf_len", "(ref _sw)"),
    ("ByteWriter", "slice_remaining", "buf_rem", "(ref _sw)"),
    (
        "ByteWriter",
        "slice_write_byte",
        "buf_u8",
        "65ubyte (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_bytes",
        "buf_put",
        "(ref _bslice) (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_i64",
        "buf_i64",
        "1 (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_u64",
        "buf_u64",
        "1i64u (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_f64",
        "buf_f64",
        "1.5 (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_f64_fixed",
        "buf_f64_fixed",
        "2 1.5 (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_string",
        "buf_str",
        "\"a\" (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_utf8",
        "buf_utf8",
        "u8\"a\" (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_hex_lower",
        "buf_hex",
        "15i64u (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_hex_upper",
        "buf_hex_up",
        "15i64u (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_json_escaped_bytes",
        "buf_json_esc",
        "(ref _bslice) (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_html_escaped_bytes",
        "buf_html_esc",
        "(ref _bslice) (ref mut _sw)",
    ),
    (
        "ByteWriter",
        "slice_write_url_encoded",
        "buf_url_enc",
        "(ref _bslice) (ref mut _sw)",
    ),
    ("BufIo", "fill_buf", "fill", "(ref mut _br)"),
    ("BufIo", "reader_capacity", "rcap", "(ref _br)"),
    ("BufIo", "reader_inner", "rinner", "(ref _br)"),
    ("BufIo", "reader_inner_mut", "rinner_mut", "(ref mut _br)"),
    ("BufIo", "reader_into_inner", "into_rinner", "_br"),
    (
        "BufIo",
        "reader_with_capacity",
        "reader_cap",
        "16 (BufIo.cursor [])",
    ),
    ("BufIo", "writer_capacity", "wcap", "(ref _bw)"),
    ("BufIo", "writer_buffered", "wlen", "(ref _bw)"),
    ("BufIo", "writer_inner", "winner", "(ref _bw)"),
    ("BufIo", "writer_inner_mut", "winner_mut", "(ref mut _bw)"),
    ("BufIo", "writer_into_inner", "into_winner", "_bw"),
    (
        "BufIo",
        "writer_into_parts",
        "into_wparts",
        "(BufIo.writer _bw_sink2)",
    ),
    (
        "BufIo",
        "writer_with_capacity",
        "writer_cap",
        "16 _bw_sink3",
    ),
    ("BufIo", "cursor_position", "pos", "(ref _cur)"),
    ("BufIo", "cursor_remaining", "rem", "(ref _cur)"),
    (
        "Json",
        "write_json",
        "put_raw",
        "(ref _jv) (Json.writer ())",
    ),
    ("Json", "to_utf8string", "to_utf8", "(ref _jv)"),
    (
        "Json",
        "to_utf8string_pretty",
        "to_utf8_pretty",
        "2 (ref _jv)",
    ),
    (
        "Json",
        "serialize_pretty",
        "encode_pretty",
        "2 (ref [1, 2])",
    ),
];

#[test]
fn ks04_all_112_old_std_names_report_e1040_and_fix_cleanly() {
    for chunk in RENAMED_KS04.chunks(40) {
        let mut source = String::new();
        for (idx, (module, old, _, args)) in chunk.iter().enumerate() {
            source.push_str(&format!("def case_{idx} :: unit -> i64 = \\() ->\n"));
            for line in KS04_SETUP.lines() {
                source.push_str(&format!("    {line}\n"));
            }
            if *args == "()" && *module == "SmallBytes" {
                source.push_str(&format!("    let _v = {module}.{old}()\n    0\n\n"));
            } else {
                source.push_str(&format!("    let _v = {module}.{old} {args}\n    0\n\n"));
            }
        }
        source.push_str("case_0 ()\n");
        let set = analyze_all(&source).expect_err(&source);
        assert_eq!(set.diagnostics.len(), chunk.len(), "{:#?}", set.diagnostics);
        let mut edits = Vec::new();
        for (error, (module, old, new, _)) in set.diagnostics.iter().zip(chunk.iter()) {
            assert_eq!(error.code, "E1040", "{}", error.message);
            assert_eq!(error.kind, Some("renamed_std_function"));
            assert_eq!(
                error.message,
                format!("'{module}.{old}' is now '{module}.{new}'")
            );
            assert_eq!(error.fixes.len(), 1);
            let fix = &error.fixes[0];
            assert_eq!(fix.applicability.as_str(), "certain");
            assert_eq!(fix.title, format!("write '{module}.{new}'"));
            assert_eq!(fix.edits.len(), 1);
            let edit = &fix.edits[0];
            assert_eq!(edit.text, *new);
            assert_eq!(&source[edit.span.start..edit.span.end], *old);
            edits.push(edit);
        }
        let fixed = tsuzuri::diagnostic::apply_edits(&source, &edits).unwrap();
        analyze(&fixed).unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    }
}

#[test]
fn ks04_tsuzuri_fix_migrates_all_112_names_and_const_in_one_round() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "target/scratch/ks04-fix-all-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);

    for (batch_idx, chunk) in RENAMED_KS04.chunks(40).enumerate() {
        let directory = base.join(format!("batch-{batch_idx}"));
        std::fs::create_dir_all(&directory).unwrap();

        let mut old_src = String::new();
        let mut new_src = String::new();
        let extra_consts = if batch_idx == 0 {
            old_src.push_str(
                "const C_LEN: i64 = String.length \"abc\"\n\
                 const C_CNT: i64 = String.char_count \"abc\"\n\
                 const C_U8: i64 = Utf8String.char_count u8\"hé\"\n\n",
            );
            new_src.push_str(
                "const C_LEN: i64 = String.len \"abc\"\n\
                 const C_CNT: i64 = String.len \"abc\"\n\
                 const C_U8: i64 = Utf8String.count_chars u8\"hé\"\n\n",
            );
            3usize
        } else {
            0usize
        };

        for (idx, (module, old, new, args)) in chunk.iter().enumerate() {
            old_src.push_str(&format!("def case_{idx} :: unit -> i64 = \\() ->\n"));
            new_src.push_str(&format!("def case_{idx} :: unit -> i64 = \\() ->\n"));
            for line in KS04_SETUP.lines() {
                old_src.push_str(&format!("    {line}\n"));
                new_src.push_str(&format!("    {line}\n"));
            }
            let (old_call, new_call) = if *args == "()" && *module == "SmallBytes" {
                (
                    format!("std::{module}.{old}()"),
                    format!("std::{module}.{new}()"),
                )
            } else if idx % 3 == 0 {
                (
                    format!("std::{module}.{old} {args}"),
                    format!("std::{module}.{new} {args}"),
                )
            } else if idx % 3 == 1 {
                (
                    format!("{module} . {old} {args}"),
                    format!("{module} . {new} {args}"),
                )
            } else {
                (
                    format!("{module}.{old} {args}"),
                    format!("{module}.{new} {args}"),
                )
            };
            old_src.push_str(&format!("    let _v = {old_call}\n    0\n\n"));
            new_src.push_str(&format!("    let _v = {new_call}\n    0\n\n"));
        }
        let tail = if batch_idx == 0 {
            "def main :: unit -> i32 = \\() -> (case_0 () + C_LEN + C_CNT + C_U8 - 8) as i32\n"
        } else {
            "def main :: unit -> i32 = \\() -> case_0 () as i32\n"
        };
        old_src.push_str(tail);
        new_src.push_str(tail);
        std::fs::write(directory.join("Main.tz"), &old_src).unwrap();

        let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["fix", directory.to_str().unwrap(), "--json"])
            .env("TSUZURI_CACHE_DIR", "")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success(),
            "batch {batch_idx}: {stdout}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let events: Vec<serde_json::Value> = stdout
            .lines()
            .map(|line| serde_json::from_str(line).expect(line))
            .collect();
        let summary = events.last().expect("summary");
        assert_eq!(summary["rounds"], 1, "batch {batch_idx}: {stdout}");
        assert_eq!(
            summary["stop"], "fixed_point",
            "batch {batch_idx}: {stdout}"
        );
        assert_eq!(
            summary["applied"],
            chunk.len() + extra_consts,
            "batch {batch_idx}: {stdout}"
        );
        assert_eq!(
            summary["remaining_errors"], 0,
            "batch {batch_idx}: {stdout}"
        );
        assert_eq!(
            std::fs::read_to_string(directory.join("Main.tz")).unwrap(),
            new_src
        );
        let check = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["check", directory.to_str().unwrap()])
            .env("TSUZURI_CACHE_DIR", "")
            .output()
            .unwrap();
        assert!(
            check.status.success(),
            "batch {batch_idx}: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn ks04_user_modules_keep_e1002_and_const_deriving_hooks_use_new_names() {
    let user_str = (
        "Tools/String.tz",
        "namespace Tools\n\ndef custom :: unit -> i64 = \\() -> 1\n",
    );
    let user_bytes = (
        "Tools/Bytes.tz",
        "namespace Tools\n\ndef custom :: unit -> i64 = \\() -> 2\n",
    );
    for (call, own) in [
        ("String.length \"a\"", user_str),
        ("Tools::String.from_code_units [65i16u]", user_str),
        ("Bytes.find_byte 0ubyte [0ubyte]", user_bytes),
        ("Tools::Bytes.trim_ascii [0ubyte]", user_bytes),
    ] {
        let main = format!("namespace Tools\n\nlet _x = {call}\n0\n");
        let error = analyze_modules(&[("Main.tz", &main), own]).unwrap_err();
        assert_eq!(error.code, "E1002", "{main}\n{}", error.message);
        assert_eq!(error.kind, Some("unknown_module_member"), "{main}");
        assert!(error.fixes.is_empty(), "{main}");
    }

    // Const evaluation & deriving (Encode, Decode) work cleanly with KS04 names.
    let source = "\
record Entry { name: string, count: i64 } deriving (Eq, Encode, Decode)
union Tag = Empty | Named of string deriving (Eq, Encode, Decode)

const U16_LEN: i64 = String.len (String.of_u16 (String.to_u16 \"Tsuzuri\"))
const UTF8_BYTES: i64 = Utf8String.len (Utf8String.of_str \"hé\")
const UTF8_SCALARS: i64 = Utf8String.count_chars u8\"hé\"

def main :: unit -> i32 = \\() ->
    let e = Entry { name: \"ok\", count: U16_LEN + UTF8_BYTES + UTF8_SCALARS }
    let encoded = Json.encode_pretty 2 (ref e) |> Result.or u8\"\"
    let decoded: Result<Entry, Json.Error> = Json.deserialize (ref encoded)
    let t: Result<Tag, Json.Error> = Json.deserialize u8\"{\\\"Named\\\":\\\"x\\\"}\"
    if !(Result.is_err (ref decoded)) && !(Result.is_err (ref t)) && Result.get decoded == e then 0 else 1
";
    analyze(source).unwrap_or_else(|e| panic!("{source}\n{}: {}", e.code, e.message));
}

const KS05_HEADER: &str = "\
@trusted
extern class NSObject : ObjC.Object {}
";

const KS05_SETUP: &str = "\
let mut _arr = [3, 1, 2]
let _v: Vec<i64> = Vec.of_array [1, 2, 3]
let mut _vm: Vec<i64> = Vec.of_array [1, 2, 3]
let _lst = [|3, 1, 2|]
let _sv: SmallVec<i64, 4> = SmallVec.of_array [1, 2]
let _mp: Map<i64, i64> = Map.singleton 1 10
let _st: Set<i64> = Set.singleton 1
let _hm: HashMap<i64, i64> = HashMap.insert 1 10 (HashMap.empty())
let _hs: HashSet<i64> = HashSet.insert 1 (HashSet.empty())
let _pq: PriorityQueue<i64, i64> = PriorityQueue.push 10 1 (PriorityQueue.empty())
let mut _pqm: PriorityQueue<i64, i64> = PriorityQueue.push 10 1 (PriorityQueue.empty())
let _ar: Arena<i64> = Arena.empty()
let _ba = BumpArena.empty()
let _ch: Channel<i64> = Channel.make 1
let _so: SendOnly<i64> = Channel.send_only (ref _ch)
let _ro: ReceiveOnly<i64> = Channel.receive_only (ref _ch)
let _sm: SyncMap<i64, i64> = SyncMap.create ()
let _c1 = Complex.of 1.0 0.0
let _ct1 = Tensor.of_array [4] [_c1, _c1, _c1, _c1]
let _ct2 = Tensor.of_array [2, 2] [_c1, _c1, _c1, _c1]
let _rt1 = Tensor.of_array [4] [1.0, 2.0, 3.0, 4.0]
let _rt2 = Tensor.of_array [2, 2] [1.0, 2.0, 3.0, 4.0]
let _fopt = Fft.options()
let _ndopt = Fft.nd_options()
let _plan: Fft.Plan<f64> = Result.get (Fft.plan 4 Fft.Direct)
let _csrc = [_c1, _c1, _c1, _c1]
let mut _cdst = [_c1, _c1, _c1, _c1]
let mut _cwrk = [_c1, _c1, _c1, _c1]
let _mat = Matrix.of_array 2 2 [1.0, 2.0, 3.0, 4.0]
let mut _marr = [1.0, 2.0, 3.0, 4.0]
let mut _mvm = MatrixView.of_array_mut 2 2 (ref mut _marr)
let mut _tarr = [1.0, 2.0, 3.0, 4.0]
let mut _tm = Tensor.borrow_mut [4] (ref mut _tarr)
let _tv = Tensor.view (ref _rt1)
let _raw = TensorCodec.to_raw (ref _tv)
let _st_bytes: [ubyte] = [0ubyte]
let _csv_opts = TensorCodec.csv ()
let _csv_text: utf8string = u8\"1,2\\n\"
";

/// KS05 + GA20: all 156 1-to-1 renamed std function names across 22 modules.
const RENAMED_KS05: [(&str, &str, &str, &str); 156] = [
    ("Array", "length", "len", "(ref _arr)"),
    ("Array", "binary_search", "bsearch", "(ref 2) (ref _arr)"),
    ("Array", "sort_descending", "rsort", "(ref _arr)"),
    (
        "Array",
        "sort_by_descending",
        "rsort_by",
        "(\\x -> x) (ref _arr)",
    ),
    ("Array", "sort_in_place", "sort_mut", "(ref mut _arr)"),
    (
        "Array",
        "sort_in_place_by",
        "sort_by_mut",
        "(\\x -> x) (ref mut _arr)",
    ),
    (
        "Array",
        "sort_in_place_with",
        "sort_with_mut",
        "(\\a b -> a - b) (ref mut _arr)",
    ),
    (
        "Array",
        "random_shuffle_in_place",
        "random_shuffle_mut",
        "[1, 2]",
    ),
    (
        "Array",
        "random_shuffle_in_place_by",
        "random_shuffle_by_mut",
        "(\\() -> 0.5) (ref mut _arr)",
    ),
    (
        "Array",
        "random_shuffle_in_place_with",
        "random_shuffle_with_mut",
        "(Random.pcg 1i64u 2i64u) (ref mut _arr)",
    ),
    ("Vec", "length", "len", "(ref _v)"),
    ("Vec", "capacity", "cap", "(ref _v)"),
    ("Vec", "with_capacity", "with_cap", "4 => Vec<i64>"),
    ("Vec", "set_capacity", "set_cap", "4 (Vec.of_array [1, 2])"),
    ("Vec", "ensure_capacity", "grow", "8 (Vec.of_array [1, 2])"),
    ("Vec", "ensure_capacity_mut", "grow_mut", "8 (ref mut _vm)"),
    ("Vec", "trim_excess", "shrink", "(Vec.of_array [1, 2])"),
    ("Vec", "true_for_all", "all", "(\\x -> x > 0) (ref _v)"),
    (
        "Vec",
        "true_for_allr",
        "allr",
        "(\\x -> deref x > 0) (ref _v)",
    ),
    ("Vec", "for_each", "each", "(\\_x -> ()) (ref _v)"),
    ("Vec", "for_eachr", "eachr", "(\\_x -> ()) (ref _v)"),
    ("Vec", "binary_search", "bsearch", "2 (ref _v)"),
    ("Vec", "binary_searchr", "bsearchr", "(ref 2) (ref _v)"),
    (
        "Vec",
        "binary_search_with",
        "bsearch_with",
        "2 (\\a b -> a - b) (ref _v)",
    ),
    (
        "Vec",
        "binary_search_withr",
        "bsearch_withr",
        "(ref 2) (\\a b -> deref a - deref b) (ref _v)",
    ),
    (
        "Vec",
        "binary_search_range",
        "bsearch_range",
        "0 2 2 (\\a b -> a - b) (ref _v)",
    ),
    ("List", "length", "len", "(ref _lst)"),
    ("List", "sort_descending", "rsort", "(ref _lst)"),
    (
        "List",
        "sort_by_descending",
        "rsort_by",
        "(\\x -> x) (ref _lst)",
    ),
    ("SmallVec", "length", "len", "(ref _sv)"),
    ("SmallVec", "capacity", "cap", "(ref _sv)"),
    ("SmallVec", "inline_capacity", "inline_cap", "(ref _sv)"),
    ("Map", "length", "len", "(ref _mp)"),
    ("Map", "contains_key", "has", "1 (ref _mp)"),
    ("Set", "length", "len", "(ref _st)"),
    ("HashMap", "length", "len", "(ref _hm)"),
    (
        "HashMap",
        "with_capacity",
        "with_cap",
        "4 => HashMap<i64, i64>",
    ),
    (
        "HashMap",
        "with_capacity_and_seed",
        "with_cap_seed",
        "4 1i64u => HashMap<i64, i64>",
    ),
    ("HashMap", "contains_key", "has", "1 (ref _hm)"),
    (
        "HashMap",
        "contains_key_ref",
        "has_ref",
        "(ref 1) (ref _hm)",
    ),
    ("HashSet", "length", "len", "(ref _hs)"),
    ("HashSet", "with_capacity", "with_cap", "4 => HashSet<i64>"),
    (
        "HashSet",
        "with_capacity_and_seed",
        "with_cap_seed",
        "4 1i64u => HashSet<i64>",
    ),
    (
        "PriorityQueue",
        "with_capacity",
        "with_cap",
        "4 => PriorityQueue<i64, i64>",
    ),
    ("PriorityQueue", "length", "len", "(ref _pq)"),
    ("PriorityQueue", "capacity", "cap", "(ref _pq)"),
    ("PriorityQueue", "ensure_capacity", "grow", "8 _pq"),
    (
        "PriorityQueue",
        "ensure_capacity_mut",
        "grow_mut",
        "8 (ref mut _pqm)",
    ),
    ("PriorityQueue", "trim_excess", "shrink", "_pq"),
    (
        "PriorityQueue",
        "enqueue",
        "push",
        "10 1 (PriorityQueue.empty())",
    ),
    (
        "PriorityQueue",
        "enqueue_mut",
        "push_mut",
        "10 1 (ref mut _pqm)",
    ),
    ("PriorityQueue", "dequeue", "pop", "_pq"),
    ("PriorityQueue", "dequeue_mut", "pop_mut", "(ref mut _pqm)"),
    (
        "PriorityQueue",
        "enqueue_dequeue",
        "push_pop",
        "10 1 (PriorityQueue.empty())",
    ),
    (
        "PriorityQueue",
        "enqueue_dequeue_mut",
        "push_pop_mut",
        "10 1 (ref mut _pqm)",
    ),
    (
        "PriorityQueue",
        "dequeue_enqueue",
        "pop_push",
        "10 1 (PriorityQueue.empty())",
    ),
    (
        "PriorityQueue",
        "dequeue_enqueue_mut",
        "pop_push_mut",
        "10 1 (ref mut _pqm)",
    ),
    ("Iter", "for_each", "each", "(\\_x -> ()) (Iter.range 0 2)"),
    ("Arena", "with_capacity", "with_cap", "4 => Arena<i64>"),
    ("Arena", "length", "len", "(ref _ar)"),
    ("BumpArena", "with_capacity", "with_cap", "64"),
    ("BumpArena", "allocated_bytes", "used", "(ref _ba)"),
    ("BumpArena", "capacity", "cap", "(ref _ba)"),
    ("Channel", "length", "len", "(ref _ch)"),
    ("Channel", "capacity", "cap", "(ref _ch)"),
    ("ReceiveOnly", "length", "len", "(ref _ro)"),
    ("ReceiveOnly", "capacity", "cap", "(ref _ro)"),
    ("SendOnly", "length", "len", "(ref _so)"),
    ("SendOnly", "capacity", "cap", "(ref _so)"),
    ("SyncMap", "length", "len", "(ref _sm)"),
    ("SyncMap", "for_each", "each", "(ref _sm) (\\_k _val -> ())"),
    ("Fft", "fft", "fwd", "(Tensor.view _ct1)"),
    ("Fft", "fft_with", "fwd_with", "_fopt (Tensor.view _ct1)"),
    ("Fft", "fft_axis", "fwd_axis", "0 (Tensor.view _ct1)"),
    ("Fft", "fft_parallel", "fwd_parallel", "(Tensor.view _ct1)"),
    ("Fft", "ifft", "inv", "(Tensor.view _ct1)"),
    ("Fft", "ifft_with", "inv_with", "_fopt (Tensor.view _ct1)"),
    ("Fft", "ifft_axis", "inv_axis", "0 (Tensor.view _ct1)"),
    ("Fft", "ifft_parallel", "inv_parallel", "(Tensor.view _ct1)"),
    ("Fft", "fft2", "fwd2", "(Tensor.view _ct2)"),
    (
        "Fft",
        "fft2_parallel",
        "fwd2_parallel",
        "(Tensor.view _ct2)",
    ),
    ("Fft", "ifft2", "inv2", "(Tensor.view _ct2)"),
    (
        "Fft",
        "ifft2_parallel",
        "inv2_parallel",
        "(Tensor.view _ct2)",
    ),
    ("Fft", "fftn", "fwdn", "(Tensor.view _ct2)"),
    ("Fft", "fftn_with", "fwdn_with", "_ndopt (Tensor.view _ct2)"),
    ("Fft", "ifftn", "invn", "(Tensor.view _ct2)"),
    (
        "Fft",
        "ifftn_with",
        "invn_with",
        "_ndopt (Tensor.view _ct2)",
    ),
    ("Fft", "rfft", "r2c", "(Tensor.view _rt1)"),
    ("Fft", "rfft_with", "r2c_with", "_fopt (Tensor.view _rt1)"),
    ("Fft", "rfft_axis", "r2c_axis", "0 (Tensor.view _rt1)"),
    ("Fft", "rfft2", "r2c2", "(Tensor.view _rt2)"),
    ("Fft", "rfftn", "r2cn", "(Tensor.view _rt2)"),
    (
        "Fft",
        "rfftn_with",
        "r2cn_with",
        "_ndopt (Tensor.view _rt2)",
    ),
    ("Fft", "irfft", "c2r", "(Tensor.view _ct1)"),
    ("Fft", "irfft_len", "c2r_len", "4 (Tensor.view _ct1)"),
    ("Fft", "irfft_with", "c2r_with", "_fopt (Tensor.view _ct1)"),
    ("Fft", "irfft2", "c2r2", "(Tensor.view _ct2)"),
    ("Fft", "irfftn", "c2rn", "(Tensor.view _ct2)"),
    (
        "Fft",
        "irfftn_with",
        "c2rn_with",
        "_ndopt (Tensor.view _ct2)",
    ),
    ("Fft", "hfft", "h2r", "(Tensor.view _ct1)"),
    ("Fft", "hfft_len", "h2r_len", "4 (Tensor.view _ct1)"),
    ("Fft", "hfft_with", "h2r_with", "_fopt (Tensor.view _ct1)"),
    ("Fft", "ihfft", "r2h", "(Tensor.view _rt1)"),
    ("Fft", "ihfft_with", "r2h_with", "_fopt (Tensor.view _rt1)"),
    ("Fft", "fftshift", "shift", "(Tensor.view _rt1)"),
    (
        "Fft",
        "fftshift_axes",
        "shift_axes",
        "[0] (Tensor.view _rt1)",
    ),
    ("Fft", "ifftshift", "ishift", "(Tensor.view _rt1)"),
    (
        "Fft",
        "ifftshift_axes",
        "ishift_axes",
        "[0] (Tensor.view _rt1)",
    ),
    ("Fft", "fftfreq", "freq", "1.0 4"),
    ("Fft", "rfftfreq", "rfreq", "1.0 4"),
    ("Fft", "execute", "exec", "(ref _plan) (Tensor.view _ct1)"),
    (
        "Fft",
        "execute_into",
        "exec_into",
        "(ref _plan) (ref _csrc) (ref mut _cwrk) (ref mut _cdst)",
    ),
    (
        "Fft",
        "execute_in_place",
        "exec_mut",
        "(ref _plan) (ref mut _cwrk) (ref mut _cdst)",
    ),
    ("Fft", "plan_length", "plan_len", "(ref _plan)"),
    ("Fft", "plan_work_length", "plan_work_len", "(ref _plan)"),
    ("MatrixView", "of_matrix", "of", "(ref _mat)"),
    (
        "MatrixView",
        "to_matrix",
        "own",
        "(MatrixView.of (ref _mat))",
    ),
    (
        "MatrixView",
        "map_in_place",
        "map_mut",
        "(\\x -> x) (ref mut _mvm)",
    ),
    ("Tensor", "to_tensor", "own", "(Tensor.view _rt1)"),
    (
        "Tensor",
        "map_in_place",
        "map_mut",
        "(\\x -> x) (ref mut _tm)",
    ),
    (
        "Tensor",
        "map2_in_place",
        "map2_mut",
        "(\\x y -> x + y) (Tensor.view _rt1) (ref mut _tm)",
    ),
    ("TensorCodec", "encode_npy", "encode", "(ref _tv)"),
    ("TensorCodec", "encode_npy_raw", "encode_raw", "(ref _raw)"),
    (
        "TensorCodec",
        "decode_npy",
        "decode",
        "(ref _st_bytes) => Result<Tensor<f64>, TensorCodec.Error>",
    ),
    (
        "TensorCodec",
        "decode_npy_raw",
        "decode_raw",
        "(ref _st_bytes)",
    ),
    ("TensorCodec", "inspect_npy", "inspect", "(ref _st_bytes)"),
    ("TensorCodec", "decode_npz", "decode_archive", "[0ubyte]"),
    ("TensorCodec", "decode_st", "decode_archive", "[0ubyte]"),
    (
        "TensorCodec",
        "decode_safetensors",
        "decode_archive",
        "[0ubyte]",
    ),
    (
        "TensorCodec",
        "inspect_st",
        "inspect_entry",
        "\"x\" (ref _st_bytes)",
    ),
    (
        "TensorCodec",
        "inspect_safetensors",
        "inspect_entry",
        "\"x\" (ref _st_bytes)",
    ),
    (
        "TensorCodec",
        "encode_csv",
        "encode_text",
        "_csv_opts (ref _tv)",
    ),
    (
        "TensorCodec",
        "decode_csv",
        "decode_text",
        "_csv_opts (ref _csv_text) => Result<Tensor<f64>, TensorCodec.Error>",
    ),
    ("TensorIO", "save_npy", "save", "\"f.npy\" (ref _tv)"),
    (
        "TensorIO",
        "load_npy",
        "load",
        "\"f.npy\" => IO<Result<Tensor<f64>, TensorIO.Error>>",
    ),
    (
        "TensorIO",
        "save_npy_raw",
        "save_raw",
        "\"f.npy\" (ref _raw)",
    ),
    ("TensorIO", "load_npy_raw", "load_raw", "\"f.npy\""),
    ("TensorIO", "load_npz", "load_archive", "\"f.npz\""),
    ("TensorIO", "load_st", "load_archive", "\"f.safetensors\""),
    (
        "TensorIO",
        "load_safetensors",
        "load_archive",
        "\"f.safetensors\"",
    ),
    (
        "TensorIO",
        "save_csv",
        "save_text",
        "_csv_opts \"f.csv\" (ref _tv)",
    ),
    (
        "TensorIO",
        "load_csv",
        "load_text",
        "_csv_opts \"f.csv\" => IO<Result<Tensor<f64>, TensorIO.Error>>",
    ),
    ("TensorIO", "open_mmap_npy", "mmap", "\"f.npy\""),
    ("TensorIO", "mmap_npy", "mmap", "\"f.npy\""),
    (
        "TensorIO",
        "open_mmap_npy_as",
        "mmap_as",
        "TensorCodec.F64 \"f.npy\"",
    ),
    (
        "TensorIO",
        "mmap_npy_as",
        "mmap_as",
        "TensorCodec.F64 \"f.npy\"",
    ),
    (
        "TensorIO",
        "open_mmap_safetensors",
        "mmap_entry",
        "\"x\" \"f.safetensors\"",
    ),
    (
        "TensorIO",
        "mmap_st",
        "mmap_entry",
        "\"x\" \"f.safetensors\"",
    ),
    (
        "TensorIO",
        "with_mmap_npy",
        "with_mmap",
        "\"f.npy\" (\\_m -> 0)",
    ),
    ("ObjC", "exception_name", "exc_name", "_exc"),
    ("ObjC", "exception_reason", "exc_reason", "_exc"),
    ("ObjC", "with_autorelease_pool", "pool", "(\\() -> 1)"),
    ("ObjC", "call_block", "call", "_blk 1"),
    ("ObjC", "copy_block", "dup_block", "_blk"),
    ("ObjC", "load_weak", "load", "_wk"),
    ("ObjC", "copy_weak", "dup_weak", "_wk"),
];

fn ks05_case_fn(idx: usize, module: &str, func: &str, args: &str) -> String {
    if module == "ObjC" {
        return format!(
            "def case_{idx} :: ref ObjC.Exception -> ref ObjC.Block<(i64 -> i64)> -> ref ObjC.Weak<NSObject> -> i64 = \\_exc _blk _wk ->\n    let _v = {module}.{func} {args}\n    0\n\n"
        );
    }
    let mut out = format!("def case_{idx} :: unit -> i64 = \\() ->\n");
    for line in KS05_SETUP.lines() {
        out.push_str(&format!("    {line}\n"));
    }
    if let Some((call_args, ty)) = args.split_once(" => ") {
        out.push_str(&format!(
            "    let _v: {ty} = {module}.{func} {call_args}\n    0\n\n"
        ));
    } else {
        out.push_str(&format!("    let _v = {module}.{func} {args}\n    0\n\n"));
    }
    out
}

#[test]
fn ks05_all_138_old_std_names_report_e1040_and_fix_cleanly() {
    for chunk in RENAMED_KS05.chunks(35) {
        let mut source = String::from(KS05_HEADER);
        for (idx, (module, old, _, args)) in chunk.iter().enumerate() {
            source.push_str(&ks05_case_fn(idx, module, old, args));
        }
        source.push_str("0\n");
        let set = analyze_all(&source).expect_err(&source);
        assert_eq!(set.diagnostics.len(), chunk.len(), "{:#?}", set.diagnostics);
        let mut edits = Vec::new();
        for (error, (module, old, new, _)) in set.diagnostics.iter().zip(chunk.iter()) {
            assert_eq!(error.code, "E1040", "{}", error.message);
            assert_eq!(error.kind, Some("renamed_std_function"));
            assert_eq!(
                error.message,
                format!("'{module}.{old}' is now '{module}.{new}'")
            );
            assert_eq!(error.fixes.len(), 1);
            let fix = &error.fixes[0];
            assert_eq!(fix.applicability.as_str(), "certain");
            assert_eq!(fix.title, format!("write '{module}.{new}'"));
            let edit = &fix.edits[0];
            assert_eq!(edit.text, *new);
            assert_eq!(&source[edit.span.start..edit.span.end], *old);
            edits.push(edit);
        }
        let fixed = tsuzuri::diagnostic::apply_edits(&source, &edits).unwrap();
        analyze(&fixed).unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    }
}

#[test]
fn ks05_tsuzuri_fix_migrates_names_in_one_round_and_soa_works() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "target/scratch/ks05-fix-all-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();

    let old_src = "\
@soa
record Particle { x: f64, y: f64 }

def main :: unit -> i32 = \\() ->
    let mut xs = [3, 1, 2]
    Array.sort_in_place (ref mut xs)
    let v: Vec<i64> = std::Vec.with_capacity 4
    let pq = PriorityQueue.enqueue 10 1 (PriorityQueue.empty())
    let (_, top) = PriorityQueue . dequeue pq
    let m = HashMap.insert \"k\" 5 (HashMap.with_capacity 2)
    let ok = HashMap.contains_key \"k\" (ref m)
    let soa = ParticleSoa.with_capacity 4
    let wg = WaitGroup.create ()
    WaitGroup.wait (ref wg)
    if Array.length (ref xs) == 3 && Vec.capacity (ref v) >= 4 && Maybe.or (0, 0) top == (10, 1) && ok && ParticleSoa.capacity (ref soa) == 4 then 0 else 1
";
    let new_src = "\
@soa
record Particle { x: f64, y: f64 }

def main :: unit -> i32 = \\() ->
    let mut xs = [3, 1, 2]
    Array.sort_mut (ref mut xs)
    let v: Vec<i64> = std::Vec.with_cap 4
    let pq = PriorityQueue.push 10 1 (PriorityQueue.empty())
    let (_, top) = PriorityQueue . pop pq
    let m = HashMap.insert \"k\" 5 (HashMap.with_cap 2)
    let ok = HashMap.has \"k\" (ref m)
    let soa = ParticleSoa.with_capacity 4
    let wg = WaitGroup.create ()
    WaitGroup.wait (ref wg)
    if Array.len (ref xs) == 3 && Vec.cap (ref v) >= 4 && Maybe.or (0, 0) top == (10, 1) && ok && ParticleSoa.capacity (ref soa) == 4 then 0 else 1
";
    std::fs::write(directory.join("Main.tz"), old_src).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["fix", directory.to_str().unwrap(), "--json"])
        .env("TSUZURI_CACHE_DIR", "")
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
    let summary = events.last().expect("summary");
    assert_eq!(summary["rounds"], 1, "{stdout}");
    assert_eq!(summary["applied"], 8, "{stdout}");
    assert_eq!(summary["remaining_errors"], 0, "{stdout}");
    assert_eq!(
        std::fs::read_to_string(directory.join("Main.tz")).unwrap(),
        new_src
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn ks06_all_18_io_and_4_builtin_names_migrate_in_one_round() {
    let builtin_help = "built-in conversion and copy functions use concise C-style names (strdup, str, int, flt); run 'tsuzuri fix' to update calls";
    for (old, new, arg) in [
        ("clone_string", "strdup", "\"hi\""),
        ("to_string", "str", "42"),
        ("to_int", "int", "3.5"),
        ("to_float", "flt", "7i64"),
    ] {
        let source = format!("let v = {old} {arg}\n0\n");
        let error = analyze(&source).expect_err(&source);
        assert_eq!(error.code, "E1040", "{}", error.message);
        assert_eq!(error.kind, Some("renamed_builtin"));
        assert_eq!(error.message, format!("'{old}' is now '{new}'"));
        assert_eq!(error.help.as_deref(), Some(builtin_help));
        assert_eq!(error.fixes.len(), 1);
        let fix = &error.fixes[0];
        assert_eq!(fix.applicability.as_str(), "certain");
        assert_eq!(fix.title, format!("write '{new}'"));
        let edit = &fix.edits[0];
        assert_eq!(&source[edit.span.start..edit.span.end], old);
        assert_eq!(edit.text, new);
        let fixed = tsuzuri::diagnostic::apply_edits(&source, &[edit]).unwrap();
        analyze(&fixed).unwrap_or_else(|e| panic!("{fixed}\n{}: {}", e.code, e.message));
    }

    // Explicit `::<...>` on an old builtin name reports E1040 (`renamed_builtin`) first.
    let err = analyze("let v = to_string::<i64> 42\n0\n").unwrap_err();
    assert_eq!(err.code, "E1040");
    assert_eq!(err.kind, Some("renamed_builtin"));

    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "target/scratch/ks06-fix-all-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();

    let mut old_lines = vec![
        String::from("const COPIED: string = clone_string (ref \"ok\")"),
        String::from("def main :: unit -> i32 = \\() ->"),
        String::from("    let s1 = clone_string (ref COPIED)"),
        String::from("    let s2 = 42 |> to_string"),
        String::from("    let n = to_int (to_float 9i64)"),
    ];
    let mut new_lines = vec![
        String::from("const COPIED: string = strdup (ref \"ok\")"),
        String::from("def main :: unit -> i32 = \\() ->"),
        String::from("    let s1 = strdup (ref COPIED)"),
        String::from("    let s2 = 42 |> str"),
        String::from("    let n = int (flt 9i64)"),
    ];
    for (idx, (old, new)) in RENAMED_IO.iter().enumerate() {
        let arg = io_argument(old);
        let prefix = if idx % 3 == 0 { "std::IO" } else { "IO" };
        old_lines.push(format!("    let _a{idx} = {prefix}.{old} {arg}"));
        new_lines.push(format!("    let _a{idx} = {prefix}.{new} {arg}"));
    }
    old_lines.push(String::from(
        "    if s1.length + s2.length + n == 13 then 0 else 1\n",
    ));
    new_lines.push(String::from(
        "    if s1.length + s2.length + n == 13 then 0 else 1\n",
    ));
    let old_src = old_lines.join("\n");
    let new_src = new_lines.join("\n");

    std::fs::write(directory.join("Main.tz"), &old_src).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["fix", directory.to_str().unwrap(), "--json"])
        .env("TSUZURI_CACHE_DIR", "")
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
    let summary = events.last().expect("summary");
    assert_eq!(summary["rounds"], 1, "{stdout}");
    assert_eq!(summary["applied"], 5 + RENAMED_IO.len(), "{stdout}");
    assert_eq!(summary["remaining_errors"], 0, "{stdout}");
    assert_eq!(
        std::fs::read_to_string(directory.join("Main.tz")).unwrap(),
        new_src
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn ks06_local_and_module_shadowing_is_preserved() {
    // Stop Condition S2: local bindings and module-local functions named like the old OR new
    // builtins shadow cleanly without triggering E1040 or being hijacked by builtins.
    let shadowed_locals = "\
def run :: string -> i64 = \\str ->
    let int = 10
    let flt = 2.5
    let strdup = \\(s: ref string) -> s.length
    let to_string = \\(n: i64) -> n + 1
    let clone_string = \\(n: i64) -> n * 2
    let to_int = \\(n: i64) -> n + 3
    let to_float = \\(n: i64) -> n + 4
    strdup (ref str) + int + (flt as i64) + to_string 1 + clone_string 2 + to_int 3 + to_float 4

run \"abc\"
";
    analyze(shadowed_locals)
        .unwrap_or_else(|e| panic!("{shadowed_locals}\n{}: {}", e.code, e.message));

    let shadowed_module_defs = "\
def to_string :: i64 -> string = \\n -> $\"custom:{n}\"
def clone_string :: ref string -> string = \\s -> strdup s
def to_int :: i64 -> i64 = \\n -> n + 1
def to_float :: f64 -> f64 = \\x -> x + 1.0

let s = clone_string (ref (to_string (to_int 5)))
s.length + int (to_float 1.0)
";
    analyze(shadowed_module_defs)
        .unwrap_or_else(|e| panic!("{shadowed_module_defs}\n{}: {}", e.code, e.message));

    // User module `App::IO` keeps E1002 for post-E17 names (`writeln`, `readln`) too.
    let own = (
        "App/IO.tz",
        "namespace App\n\ndef hello :: unit -> i64 = \\() -> 1\n",
    );
    for call in [
        "IO.writeln \"x\"",
        "App::IO.readln ()",
        "IO.try_write \"x\"",
    ] {
        let main = format!("namespace App\n\nlet _a = {call}\n0\n");
        let error = analyze_modules(&[("Main.tz", &main), own]).unwrap_err();
        assert_eq!(error.code, "E1002", "{main}\n{}", error.message);
        assert_eq!(error.kind, Some("unknown_module_member"), "{main}");
    }
}
