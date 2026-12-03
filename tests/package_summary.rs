//! PB20: the summary of a project's dependency packages (`<cache>/frontend/s-<project>.tzs`).
//!
//! `tsuzuri check` with the summary analyzes the program without the functions of the dependency
//! packages that nothing it keeps can name. Every case compares the command with the cache and
//! without it (`TSUZURI_CACHE_DIR=`): the exit status, standard output and standard error are the
//! same bytes. The phases of `TSUZURI_TIME_PASSES=1` tell which analysis ran: the full one has a
//! `parse` phase, and the reduced one only `summary-plan`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// A scratch directory below Cargo's target directory, removed when the test passes.
struct Scratch(PathBuf);

#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    status: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Which analysis a cached command ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ran {
    /// The whole program, without a summary for the dependency sources before it.
    Full,
    /// The whole program, after a summary that could not stand for it.
    FullAfterSummary,
    Reduced,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "package-summary-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn files(&self, files: &[(&str, &str)]) {
        for (relative, text) in files {
            self.write(relative, text);
        }
    }

    fn summaries(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(self.path("cache/frontend")) else {
            return Vec::new();
        };
        entries
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "tzs"))
            .collect()
    }

    /// Runs the compiler in `app/`, with this directory's cache or without any, and returns what
    /// it printed without the line of the phases, and the names of the phases.
    fn run(&self, arguments: &[&str], cached: bool) -> (Outcome, Vec<String>) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        command
            .args(arguments)
            .current_dir(self.path("app"))
            .env("TSUZURI_TIME_PASSES", "1")
            .env("TSUZURI_KG", "0");
        if cached {
            command.env("TSUZURI_CACHE_DIR", self.path("cache"));
        } else {
            command.env("TSUZURI_CACHE_DIR", "");
        }
        let output = command.output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        let (report, rest): (Vec<&str>, Vec<&str>) = stderr
            .split_inclusive('\n')
            .partition(|line| line.starts_with("{\"time_passes\""));
        let phases = report
            .concat()
            .split("\"name\":\"")
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap().to_owned())
            .collect();
        let outcome = Outcome {
            status: output.status.code(),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: rest.concat(),
        };
        (outcome, phases)
    }

    /// Runs the command without the cache and with it, requires the same result, and returns it
    /// with the analysis that the cached command ran.
    #[track_caller]
    fn same(&self, arguments: &[&str]) -> (Outcome, Ran) {
        let (reference, _) = self.run(arguments, false);
        let (cached, phases) = self.run(arguments, true);
        assert_eq!(cached, reference, "{arguments:?}");
        let has = |name: &str| phases.iter().any(|phase| phase == name);
        let ran = match (has("summary-plan"), has("parse")) {
            (true, false) => Ran::Reduced,
            (true, true) => Ran::FullAfterSummary,
            (false, _) => Ran::Full,
        };
        (reference, ran)
    }

    /// `same` for `check .`, which must pass, twice: the analysis of each command.
    #[track_caller]
    fn checks(&self) -> (Ran, Ran) {
        let (first, ran) = self.same(&["check", "."]);
        assert_eq!(first.status, Some(0), "{}", first.stderr);
        let (second, again) = self.same(&["check", "."]);
        assert_eq!(second, first);
        (ran, again)
    }

    /// `same` for `check .`, which must fail with `code`.
    #[track_caller]
    fn fails(&self, code: &str) -> Ran {
        let (outcome, ran) = self.same(&["check", "."]);
        assert_eq!(outcome.status, Some(1), "{}", outcome.stderr);
        assert!(
            outcome.stderr.contains(&format!("error[{code}]")),
            "{code}: {}",
            outcome.stderr
        );
        ran
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

const APP: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nsdk = { path = \"../sdk\" }\n";
const SDK: &str = "[package]\nname = \"sdk\"\nversion = \"0.1.0\"\n";

const SHAPES: &str = "\
record Pair { left: i64, right: i64 }

union Tone = Low | High of i64

def swap :: Pair -> Pair = \\pair -> Pair { left: pair.right, right: pair.left }

def twice :: Add<'a> -> 'a = \\value -> value + value

def level :: Tone -> i64 = \\tone ->
    match tone with
    | Low -> 0
    | High value -> value

def unused :: i64 -> i64 = \\x -> twice (twice x)

instance Display<Pair> {
    fn display pair = $\"{pair.left},{pair.right}\"
}
";

/// `lonely` is a function that nothing names, with a warning of its own.
const EXTRA: &str = "\
/// @deprecated use next
def old :: i64 -> i64 = \\x -> x + 1

def next :: i64 -> i64 = \\x -> x + 1

def inside :: i64 -> i64 = \\x -> old x

private def hidden :: i64 -> i64 = \\x -> x * 2

def reach :: i64 -> i64 = \\x -> hidden (Shapes.twice x)

def lonely :: i64 -> i64 = \\x ->
    let spare = 3
    x
";

/// A type with a `Drop` instance, which the program reaches without naming it.
const HELD: &str = "\
record Handle { id: i64 }

instance Drop<Handle> { fn drop _value = () }

def open :: i64 -> Handle = \\id -> Handle { id: id }

def held :: i64 -> i64 = \\count ->
    let handle = open count
    handle.id
";

/// An Objective-C class that the dependency defines: the runtime calls `on_count_by`.
const COUNTER: &str = "\
@trusted
extern class NSObject : ObjC.Object {
    class \"new\" new_ :: unit -> Self
}

@trusted
extern \"TzCounter\" class export TzCounter : NSObject {
    \"countBy:\" count_by :: i64 -> i64 = on_count_by
}

def on_count_by :: ref TzCounter -> i64 -> i64 -> i64 = \\_self _tok delta -> delta

def spare :: i64 -> i64 = \\x -> x
";

const MAIN: &str = "\
def main :: unit -> i32 = \\() ->
    let pair = Sdk::Shapes.swap (Sdk::Shapes.Pair { left: 1, right: 2 })
    let handle = Sdk::Held.open (Sdk::Extra.old 1)
    do! IO.writeln (to_string (Sdk::Shapes.twice pair.left + handle.id))
    do! IO.writeln (Display.display pair)
    0
";

fn project(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.files(&[
        ("app/Tsuzuri.toml", APP),
        ("app/Main.tz", MAIN),
        ("sdk/Tsuzuri.toml", SDK),
        ("sdk/Shapes.tz", SHAPES),
        ("sdk/Extra.tz", EXTRA),
        ("sdk/Held.tz", HELD),
        ("sdk/Counter.tz", COUNTER),
    ]);
    scratch
}

/// `MAIN` with `line` before the result of `main`.
fn main_with(line: &str) -> String {
    MAIN.replace("    0\n", &format!("    {line}\n    0\n"))
}

#[test]
fn a_check_after_an_edit_of_the_root_reuses_the_summary() {
    let scratch = project("root-edits");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    assert_eq!(scratch.summaries().len(), 1);
    // The warnings are those of the whole program: `W1005` in the root, and `W1001` in a function
    // of the dependency that nothing names.
    let (outcome, _) = scratch.same(&["check", "."]);
    for expected in [
        "warning[W1005]: 'Sdk::Extra.old' is deprecated",
        "warning[W1001]: unused local 'spare'",
    ] {
        assert!(outcome.stderr.contains(expected), "{}", outcome.stderr);
    }
    let (denied, ran) = scratch.same(&["check", ".", "--deny-warnings"]);
    assert_eq!((denied.status, ran), (Some(1), Ran::Reduced));
    let (json, ran) = scratch.same(&["check", ".", "--json"]);
    assert_eq!((json.status, ran), (Some(0), Ran::Reduced));
    // A body of the root, and a function of the dependency that no text named before.
    scratch.write("app/Main.tz", &MAIN.replace("left: 1", "left: 5"));
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    scratch.write("app/Main.tz", &main_with("Sdk::Extra.reach 1 |> ignore"));
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    // An error is the one of the full analysis: its hints name candidates of the whole program.
    scratch.write("app/Main.tz", &MAIN.replace("Shapes.twice", "Shapes.twise"));
    assert_eq!(scratch.fails("E1002"), Ran::FullAfterSummary);
    scratch.write("app/Main.tz", &MAIN.replace("left: 1", "left: \"one\""));
    assert_eq!(scratch.fails("E1003"), Ran::FullAfterSummary);
    scratch.write("app/Main.tz", &MAIN.replace("    0\n", "    0 +\n"));
    let (syntax, ran) = scratch.same(&["check", "."]);
    assert_eq!((syntax.status, ran), (Some(1), Ran::FullAfterSummary));
    // A new interface of the root is a full analysis, which records it.
    scratch.write(
        "app/Main.tz",
        &format!("record Local {{ value: i64 }}\n\ndef more :: i64 -> i64 = \\x -> x\n\n{MAIN}"),
    );
    assert_eq!(scratch.checks(), (Ran::FullAfterSummary, Ran::Reduced));
    // So is another source of the root.
    scratch.write("app/Tools.tz", "def helper :: i64 -> i64 = \\x -> x\n");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    assert_eq!(scratch.summaries().len(), 1);
}

/// S3: the key holds the text, the path, the edition and the package of every dependency source.
#[test]
fn an_edit_of_a_path_dependency_is_analyzed_whole() {
    let scratch = project("dependency-edits");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // An error in a function that nothing names.
    scratch.write(
        "sdk/Shapes.tz",
        &SHAPES.replace("twice (twice x)", "twice (twice \"x\")"),
    );
    assert_eq!(scratch.fails("E1003"), Ran::Full);
    assert_eq!(scratch.fails("E1003"), Ran::Full);
    scratch.write(
        "sdk/Shapes.tz",
        &SHAPES.replace("twice (twice x)", "twice x"),
    );
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // A public type.
    scratch.write(
        "sdk/Shapes.tz",
        &SHAPES.replace("right: i64 }", "right: i64, extra: i64 }"),
    );
    assert_eq!(scratch.fails("E1007"), Ran::Full);
    scratch.write("sdk/Shapes.tz", SHAPES);
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // The manifest: the edition of the dependency decides what its sources mean, and the
    // edition of the root is part of the key (a dependency of 2026 under a root of 2027).
    scratch.write("sdk/Tsuzuri.toml", &format!("{SDK}edition = \"2027\"\n"));
    assert_eq!(scratch.fails("E1003"), Ran::Full);
    scratch.write("sdk/Tsuzuri.toml", SDK);
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    scratch.write(
        "app/Tsuzuri.toml",
        &APP.replace(
            "version = \"0.1.0\"\n\n",
            "version = \"0.1.0\"\nedition = \"2027\"\n\n",
        ),
    );
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // Another name for the package is another namespace.
    scratch.write("sdk/Tsuzuri.toml", &SDK.replace("\"sdk\"", "\"kit\""));
    scratch.write("app/Tsuzuri.toml", &APP.replace("sdk =", "kit ="));
    assert_eq!(scratch.fails("E1002"), Ran::Full);
    // A new source and a removed one.
    scratch.write("sdk/Tsuzuri.toml", SDK);
    scratch.write("app/Tsuzuri.toml", APP);
    scratch.write("sdk/More.tz", "def more :: i64 -> i64 = \\x -> x\n");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    fs::remove_file(scratch.path("sdk/More.tz")).unwrap();
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
}

/// S2: the instances of every package stay in the reduced analysis.
#[test]
fn instances_of_the_root_and_the_dependency_are_checked_together() {
    let scratch = project("instances");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    scratch.write(
        "app/Main.tz",
        &format!(
            "{MAIN}\ninstance Display<Sdk::Shapes.Pair> {{\n    fn display pair = \"p\"\n}}\n"
        ),
    );
    assert_eq!(scratch.fails("E1016"), Ran::FullAfterSummary);
    // An instance of the root for a type of its own leaves the dependency apart from the root.
    scratch.write(
        "app/Main.tz",
        &format!("{MAIN}\nrecord Mine {{ value: i64 }}\n\ninstance Display<Mine> {{\n    fn display mine = $\"{{mine.value}}\"\n}}\n"),
    );
    assert_eq!(scratch.checks(), (Ran::FullAfterSummary, Ran::Reduced));
    // One for a type and a class of other packages may be what a function of the dependency
    // calls, so nothing is left out.
    scratch.write(
        "app/Main.tz",
        &format!(
            "{MAIN}\ninstance Format<Sdk::Shapes.Tone> {{\n    fn format tone spec = \"t\"\n}}\n"
        ),
    );
    assert_eq!(
        scratch.checks(),
        (Ran::FullAfterSummary, Ran::FullAfterSummary)
    );
}

/// What the bodies of the whole program decide together is what the full analysis decides.
#[test]
fn warnings_and_decisions_of_the_whole_program_are_those_of_the_full_analysis() {
    let scratch = project("whole-program");
    // An effect attribute of a generic function is checked for each instantiation, and `W1008`
    // says that there is none: a body of the root decides a warning in the dependency.
    scratch.write(
        "sdk/Lean.tz",
        "@no_alloc\ndef keep :: Add<'a> -> 'a = \\value -> value + value\n",
    );
    scratch.write("app/Main.tz", &main_with("Sdk::Lean.keep 1 |> ignore"));
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    scratch.write("app/Main.tz", MAIN);
    let (outcome, ran) = scratch.same(&["check", "."]);
    assert!(
        outcome.stderr.contains("warning[W1008]"),
        "{}",
        outcome.stderr
    );
    assert_eq!(ran, Ran::FullAfterSummary);
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    scratch.write("app/Main.tz", &main_with("Sdk::Lean.keep 1 |> ignore"));
    let (outcome, ran) = scratch.same(&["check", "."]);
    assert!(
        !outcome.stderr.contains("warning[W1008]"),
        "{}",
        outcome.stderr
    );
    assert_eq!(ran, Ran::FullAfterSummary);
    // A body that builds a device backend retargets every device call of the program, so a
    // dependency that has one is analyzed whole.
    scratch.write(
        "sdk/Device.tz",
        "def device :: unit -> Gpu.Backend = \\() -> Gpu.WebGpu\n",
    );
    assert_eq!(scratch.checks(), (Ran::Full, Ran::FullAfterSummary));
    scratch.write(
        "app/Main.tz",
        &format!(
            "pure def ask :: unit -> i64 = \\() ->\n    let _device = Gpu.request Gpu.CpuReference\n    0\n\n{MAIN}"
        ),
    );
    assert_eq!(scratch.fails("E1029"), Ran::FullAfterSummary);
}

/// A text of the dependency that spells a name of the root package could mean it.
#[test]
fn a_dependency_that_spells_a_name_of_the_root_is_analyzed_whole() {
    let scratch = project("names");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // A type of the root with the name of one of the dependency.
    scratch.write(
        "app/Main.tz",
        &format!("{MAIN}\nrecord Pair {{ one: i64 }}\n"),
    );
    assert_eq!(
        scratch.checks(),
        (Ran::FullAfterSummary, Ran::FullAfterSummary)
    );
    // A module of the root with the name of one of the dependency.
    scratch.write("app/Main.tz", MAIN);
    scratch.write("app/Shapes.tz", "def helper :: i64 -> i64 = \\x -> x\n");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::FullAfterSummary));
    fs::remove_file(scratch.path("app/Shapes.tz")).unwrap();
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
}

/// The commands that read more than the diagnostics analyze the whole program, with the same
/// output as without the cache (S1).
#[test]
fn other_commands_and_policies_analyze_the_whole_program() {
    let scratch = project("commands");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    let (audit, ran) = scratch.same(&["audit", "--json", "."]);
    assert_eq!((audit.status, ran), (Some(0), Ran::Full));
    assert!(
        audit.stdout.contains("\"name\":\"sdk\""),
        "{}",
        audit.stdout
    );
    let (untrusted, ran) = scratch.same(&["check", ".", "--warn", "untrusted-extern"]);
    assert_eq!((untrusted.status, ran), (Some(0), Ran::Full));
    // The LLVM IR of a build, without the Objective-C class: only an Apple target emits one.
    // The project has a summary that `check` uses, and the build does not read it.
    fs::remove_file(scratch.path("sdk/Counter.tz")).unwrap();
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    let emit = |cached: bool, output: &str| {
        let output = scratch.path(output);
        let (outcome, phases) = scratch.run(
            &[
                "build",
                ".",
                "--emit",
                "llvm",
                "-O0",
                "-o",
                output.to_str().unwrap(),
            ],
            cached,
        );
        assert_eq!(outcome.status, Some(0), "{}", outcome.stderr);
        assert!(
            phases.iter().all(|phase| !phase.starts_with("summary")),
            "{phases:?}"
        );
        fs::read(output).unwrap()
    };
    assert!(emit(false, "reference.ll") == emit(true, "cached.ll"));
    // An enforced policy reads the capabilities of every function (`E1036`).
    let policy = |grants: &str| {
        format!(
            "{}\n[capabilities]\nallow = [\"stdio\", \"fs\"]\n",
            APP.replace(
                "\"../sdk\" }",
                &format!("\"../sdk\", capabilities = [{grants}] }}")
            )
        )
    };
    scratch.write(
        "sdk/Files.tz",
        "def load :: string -> IO<Result<string, Os.Error>> = \\path -> File.read_text path\n",
    );
    scratch.write("app/Tsuzuri.toml", &policy("\"fs\""));
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Full));
    scratch.write("app/Tsuzuri.toml", &policy(""));
    assert_eq!(scratch.fails("E1036"), Ran::Full);
    assert_eq!(scratch.fails("E1036"), Ran::Full);
}

#[test]
fn a_summary_that_is_not_the_recorded_one_is_not_read() {
    let scratch = project("files");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    let [summary] = scratch.summaries().try_into().unwrap();
    let recorded = fs::read(&summary).unwrap();
    let mut flipped = recorded.clone();
    let middle = flipped.len() / 2;
    flipped[middle] ^= 1;
    for bytes in [&flipped[..], &recorded[..recorded.len() - 1], &[][..]] {
        fs::write(&summary, bytes).unwrap();
        assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
        assert!(fs::read(&summary).unwrap() == recorded);
    }
    // Without a manifest there is no dependency, and nothing is recorded.
    let alone = Scratch::new("alone");
    alone.write("app/Main.tz", "def main :: unit -> i32 = \\() -> 0\n");
    assert_eq!(alone.checks(), (Ran::Full, Ran::Full));
    assert!(alone.summaries().is_empty());
}
