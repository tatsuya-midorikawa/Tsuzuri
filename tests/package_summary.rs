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
        self.run_with(arguments, cached, None)
    }

    /// `run`, writing the knowledge graph of the project to the directory `graph` of this
    /// scratch directory when one is given.
    fn run_with(
        &self,
        arguments: &[&str],
        cached: bool,
        graph: Option<&str>,
    ) -> (Outcome, Vec<String>) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        command
            .args(arguments)
            .current_dir(self.path("app"))
            .env("TSUZURI_TIME_PASSES", "1");
        match graph {
            Some(graph) => command
                .env("TSUZURI_KG", "1")
                .env("TSUZURI_KG_DIR", self.path(graph)),
            None => command.env("TSUZURI_KG", "0"),
        };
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

    /// The files of the knowledge graph in `directory`, by their path, without the marker (which
    /// holds a token of the publication).
    fn graph(&self, directory: &str) -> Vec<(String, Vec<u8>)> {
        let root = self.path(directory);
        let mut files = Vec::new();
        let mut pending = vec![root.clone()];
        while let Some(at) = pending.pop() {
            for entry in fs::read_dir(&at).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.file_name().is_some_and(|name| name != ".tsuzuri-kg") {
                    let relative = path.strip_prefix(&root).unwrap();
                    files.push((
                        relative.to_string_lossy().replace('\\', "/"),
                        fs::read(&path).unwrap(),
                    ));
                }
            }
        }
        files.sort();
        files
    }

    /// `check .` writing the knowledge graph, without the cache and with it: the same result and
    /// the same files of the graph. Returns the status and the analysis of the cached command.
    #[track_caller]
    fn graphs(&self) -> (Option<i32>, Ran) {
        let (reference, _) = self.run_with(&["check", "."], false, Some("kg-plain"));
        let (cached, phases) = self.run_with(&["check", "."], true, Some("kg-cached"));
        assert_eq!(cached, reference);
        let (plain, kept) = (self.graph("kg-plain"), self.graph("kg-cached"));
        assert!(!plain.is_empty());
        let names = |files: &[(String, Vec<u8>)]| -> Vec<String> {
            files.iter().map(|(name, _)| name.clone()).collect()
        };
        assert_eq!(names(&kept), names(&plain));
        for ((name, kept), (_, plain)) in kept.iter().zip(&plain) {
            assert!(
                kept == plain,
                "{name}:\n{}\n---\n{}",
                String::from_utf8_lossy(kept),
                String::from_utf8_lossy(plain)
            );
        }
        let has = |name: &str| phases.iter().any(|phase| phase == name);
        let ran = match (has("summary-plan"), has("parse")) {
            (true, false) => Ran::Reduced,
            (true, true) => Ran::FullAfterSummary,
            (false, _) => Ran::Full,
        };
        (reference.status, ran)
    }

    /// The files of the rows that the graph of a full analysis recorded for the dependencies.
    fn recorded_graphs(&self) -> usize {
        fs::read_dir(self.path("cache/frontend")).map_or(0, |entries| {
            entries
                .filter(|entry| {
                    entry
                        .as_ref()
                        .unwrap()
                        .path()
                        .extension()
                        .is_some_and(|extension| extension == "tzg")
                })
                .count()
        })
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
    // An error of an unresolved name is the one of the full analysis: its candidates are
    // functions of the whole program. So is an error of the syntax.
    scratch.write("app/Main.tz", &MAIN.replace("Shapes.twice", "Shapes.twise"));
    assert_eq!(scratch.fails("E1002"), Ran::FullAfterSummary);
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

/// A text of the dependency that spells a name of the root package could mean it: a function
/// that does stays with the functions that can name it, and a declaration outside the functions
/// that does leaves nothing out (PB27 Phase 3).
#[test]
fn a_dependency_that_spells_a_name_of_the_root_keeps_what_could_reach_it() {
    let scratch = project("names");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // A type of the root with the name of one that the dependency declares.
    scratch.write(
        "app/Main.tz",
        &format!("{MAIN}\nrecord Pair {{ one: i64 }}\n"),
    );
    assert_eq!(
        scratch.checks(),
        (Ran::FullAfterSummary, Ran::FullAfterSummary)
    );
    // A module of the root with the name of one of the dependency: only the body of
    // `Extra.reach` spells it, and nothing names `reach`.
    scratch.write("app/Main.tz", MAIN);
    scratch.write("app/Shapes.tz", "def helper :: i64 -> i64 = \\x -> x\n");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // A body of the root decides what the function that spells the name means: an edit of it
    // is still analyzed without the other functions.
    scratch.write("app/Shapes.tz", "def helper :: i64 -> i64 = \\x -> x + 1\n");
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    fs::remove_file(scratch.path("app/Shapes.tz")).unwrap();
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // A type of the root that the bodies of two functions of the dependency spell, in a string
    // and in a comment: they stay, with `chain`, which can name one of them.
    scratch.write(
        "sdk/Words.tz",
        "def label :: i64 -> string = \\x ->\n    let name = \"Marker\"\n    name + to_string x\n\ndef chain :: i64 -> string = \\x -> label x\n\ndef noted :: i64 -> i64 = \\x ->\n    // Marker\n    x\n\ndef apart :: i64 -> i64 = \\x -> x\n",
    );
    scratch.write(
        "app/Main.tz",
        &format!("{MAIN}\nrecord Marker {{ value: i64 }}\n"),
    );
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // A constant of the dependency that can name such a function is read by functions that do
    // not name the function: nothing is left out.
    scratch.write(
        "sdk/Words.tz",
        "def label :: i64 -> string = \\x ->\n    let name = \"Marker\"\n    name + to_string x\n\nconst Width: i64 = 3\n\ninstance Display<Wrapped> {\n    fn display wrapped = label wrapped.value\n}\n\nrecord Wrapped { value: i64 }\n",
    );
    assert_eq!(scratch.checks(), (Ran::Full, Ran::FullAfterSummary));
}

/// PB27 Phase 4: an error in a source of the root package is reported from the analysis without
/// the functions that the summary leaves out, unless its candidates come from the functions of
/// the whole program.
#[test]
fn errors_of_the_root_are_those_of_the_full_analysis() {
    let scratch = project("errors");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // A type error in a body of the root, as text and as JSON.
    scratch.write("app/Main.tz", &MAIN.replace("left: 1", "left: \"one\""));
    assert_eq!(scratch.fails("E1003"), Ran::Reduced);
    let (json, ran) = scratch.same(&["check", ".", "--json"]);
    assert_eq!((json.status, ran), (Some(1), Ran::Reduced));
    // Several errors at once, one of them of the ownership check.
    scratch.write(
        "app/Main.tz",
        &main_with("let first = Sdk::Held.open 1\n    let second = first\n    let third = first\n    let wrong: string = 1"),
    );
    let (several, ran) = scratch.same(&["check", "."]);
    assert_eq!((several.status, ran), (Some(1), Ran::Reduced));
    // The summary is still the one of the dependency: the corrected root is analyzed with it.
    scratch.write("app/Main.tz", MAIN);
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    // An unresolved value, an unresolved member of a module and a typed hole name candidates
    // among the functions of the whole program, whether the reduced analysis finds one or not.
    for (line, code) in [
        ("lonly 1 |> ignore", "E1002"),
        ("Sdk::Extra.lonly 1 |> ignore", "E1002"),
        ("let hole: i64 = ?", "E1030"),
    ] {
        scratch.write("app/Main.tz", &main_with(line));
        assert_eq!(scratch.fails(code), Ran::FullAfterSummary, "{line}");
    }
    // An error with one of them is reported whole by the full analysis.
    scratch.write(
        "app/Main.tz",
        &main_with("let wrong: string = 1\n    lonly 1 |> ignore"),
    );
    assert_eq!(scratch.fails("E1003"), Ran::FullAfterSummary);
}

/// PB27 Phase 4: a body that names `ObjC.Object` makes the passes after specialization summarize
/// the effects of every function (`pinned_rules`). A function of the dependency that nothing
/// names does here, so only the full analysis has those summaries: an error that lets the
/// analysis come to those passes is reported by the full analysis, and an error that stops it
/// before them by the reduced one.
#[test]
fn an_error_that_comes_to_the_summaries_of_every_function_is_the_full_analysis() {
    let scratch = Scratch::new("effect-summaries");
    let main = |work: &str, line: &str| {
        format!(
            "def main :: unit -> i32 = \\() ->\n    let handle = Sdk::Held.open 1\n    let done = Domain.run (\\() -> {work})\n{line}    do! IO.writeln (to_string handle.id)\n    0\n"
        )
    };
    scratch.files(&[
        ("app/Tsuzuri.toml", APP),
        ("app/Main.tz", &main("1", "")),
        ("sdk/Tsuzuri.toml", SDK),
        ("sdk/Held.tz", HELD),
        (
            "sdk/Bound.tz",
            "def lone :: Maybe<ObjC.Object> -> i64 = \\_value -> 0\n",
        ),
    ]);
    // A reduced analysis that passed never has the summaries of the full one.
    assert_eq!(scratch.checks(), (Ran::Full, Ran::FullAfterSummary));
    // A type error stops both analyses before those passes.
    scratch.write("app/Main.tz", &main("1", "    let wrong: string = 1\n"));
    assert_eq!(scratch.fails("E1003"), Ran::Reduced);
    // The rules of `Domain.run` report their error before those passes, and do not stop the
    // analysis.
    scratch.write("app/Main.tz", &main("{ Debug.print \"x\"; 1 }", ""));
    assert_eq!(scratch.fails("E1038"), Ran::FullAfterSummary);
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

/// `MAIN` without the call of the generic function `Shapes.twice`.
const PLAIN: &str = "\
def main :: unit -> i32 = \\() ->
    let pair = Sdk::Shapes.swap (Sdk::Shapes.Pair { left: 1, right: 2 })
    let handle = Sdk::Held.open (Sdk::Extra.old 1)
    do! IO.writeln (to_string (pair.left + handle.id))
    do! IO.writeln (Display.display pair)
    0
";

/// PB27 Phase 1: a `check` that writes the knowledge graph analyzes the program without the
/// functions that the summary leaves out, and its graph has the rows that the graph of the full
/// analysis recorded for the sources of the dependencies: the same files as without the cache.
#[test]
fn the_graph_of_a_reduced_check_is_the_graph_of_the_full_analysis() {
    let scratch = project("graph");
    scratch.write("app/Main.tz", PLAIN);
    scratch.write(
        "sdk/Checks.tz",
        "def triple :: i64 -> i64 = \\x -> x * 3\n\ntest \"triple\" =\n    assert (triple 2 == 6)\n",
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(
        (scratch.summaries().len(), scratch.recorded_graphs()),
        (1, 1)
    );
    // A body of the root: a literal, a call of a function of the dependency that nothing named
    // before (whose effects the facts of the root follow), a function and a type of the root.
    let plain_with = |line: &str| PLAIN.replace("    0\n", &format!("    {line}\n    0\n"));
    scratch.write("app/Main.tz", &PLAIN.replace("left: 1", "left: 5"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    scratch.write("app/Main.tz", &plain_with("Sdk::Extra.reach 1 |> ignore"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    scratch.write(
        "app/Main.tz",
        &plain_with("do! IO.writeln (to_string (Sdk::Extra.inside (Sdk::Held.held 2)))"),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    // A test of the root comes before the test of the dependency, whose index it moves.
    scratch.write(
        "app/Main.tz",
        &format!("{PLAIN}\ntest \"root first\" =\n    assert (1 == 1)\n"),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    // The graph of sources with an error has only the diagnostics.
    scratch.write("app/Main.tz", &PLAIN.replace("left: 1", "left: \"one\""));
    assert_eq!(scratch.graphs(), (Some(1), Ran::Reduced));
    scratch.write("app/Main.tz", PLAIN);
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    // A new interface of the root is a full analysis, which records the rows again.
    scratch.write(
        "app/Main.tz",
        &format!(
            "{PLAIN}\nrecord Mine {{ value: i64 }}\n\ninstance Display<Mine> {{\n    fn display mine = $\"{{mine.value}}\"\n}}\n\ndef shown :: i64 -> string = \\value ->\n    let mine = Mine {{ value: value }}\n    Display.display mine\n"
        ),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    let edited = fs::read_to_string(scratch.path("app/Main.tz")).unwrap();
    scratch.write("app/Main.tz", &edited.replace("left: 1", "left: 3"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    // A check without the graph records the summary of other root interfaces, and the rows of
    // the dependencies are recorded with the interfaces of the graph that had them: the next
    // graph is the one of a full analysis.
    scratch.write("app/Main.tz", &PLAIN.replace("left: 1", "left: 7"));
    assert_eq!(scratch.checks(), (Ran::FullAfterSummary, Ran::Reduced));
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    scratch.write("app/Main.tz", &PLAIN.replace("left: 1", "left: 8"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    assert_eq!(
        (scratch.summaries().len(), scratch.recorded_graphs()),
        (1, 1)
    );
}

/// The rows of a generic declaration of a dependency collect the instances that the bodies of
/// the root ask for, so a root that can name one, and a dependency with a generic type or
/// instance, are analyzed whole when the graph is written.
#[test]
fn a_graph_that_follows_the_bodies_of_the_root_is_built_from_the_full_analysis() {
    let scratch = project("graph-generics");
    // `MAIN` calls the generic function `Shapes.twice` of the dependency, here also with an
    // instance that nothing else asks for: the graph of this analysis records no rows.
    let instance = main_with("do! IO.writeln (to_string (Sdk::Shapes.twice 1.5))");
    scratch.write("app/Main.tz", &instance);
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 0);
    scratch.write("app/Main.tz", &MAIN.replace("left: 1", "left: 5"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    // The diagnostics alone do not follow the instances: the summary still serves them.
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    // Without the call, a full analysis records the rows, and the next graph takes them.
    scratch.write("app/Main.tz", PLAIN);
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    assert_eq!(scratch.recorded_graphs(), 1);
    scratch.write("app/Main.tz", &PLAIN.replace("left: 1", "left: 5"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    // An instance of the generic function changes the row of the dependency.
    scratch.write("app/Main.tz", &instance);
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    scratch.write("app/Main.tz", PLAIN);
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    // A generic type of a dependency: its layouts follow the types that the root builds.
    scratch.write("sdk/Boxed.tz", "record Crate<'a> { value: 'a }\n");
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    scratch.write(
        "app/Main.tz",
        &PLAIN.replace(
            "    0\n",
            "    let boxed = Sdk::Boxed.Crate { value: \"text\" }\n    do! IO.writeln (to_string (String.length boxed.value))\n    0\n",
        ),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    let edited = fs::read_to_string(scratch.path("app/Main.tz")).unwrap();
    scratch.write("app/Main.tz", &edited.replace("\"text\"", "\"texts\""));
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    // A graph that is up to date is not written: the check then only prints diagnostics.
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
}

/// The operations of a computation builder are generic functions that a block calls without
/// spelling their names (`Sdk::Identity { return 1 }` calls `Identity.Return`), and so is an
/// active recognizer for a pattern: a dependency with a generic one records no rows, and the
/// graph is built from the full analysis.
#[test]
fn a_dependency_with_a_generic_builder_or_recognizer_records_no_rows_of_the_graph() {
    let scratch = project("graph-builder");
    scratch.write(
        "sdk/Identity.tc",
        "def Return :: 'a -> 'a\nfn Return value = value\n\ndef Bind :: 'a -> ('a -> 'b) -> 'b\nfn Bind value next = next value\n",
    );
    let block = |value: &str| {
        PLAIN.replace(
            "    0\n",
            &format!(
                "    let built = Sdk::Identity {{ return {value} }}\n    do! IO.writeln (to_string built)\n    0\n"
            ),
        )
    };
    scratch.write("app/Main.tz", &block("1"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 0);
    // Another instance of `Return`, whose name no text of the root spells.
    scratch.write("app/Main.tz", &block("1.5"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    // The diagnostics alone do not follow the instances: the summary still serves them.
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    // A generic active recognizer is a generated function that a pattern calls by its case.
    fs::remove_file(scratch.path("sdk/Identity.tc")).unwrap();
    scratch.write(
        "sdk/Present.tz",
        "def (|Present|_|) :: 'a -> Maybe<'a> = \\value -> Some value\n",
    );
    let matched = |extra: &str| {
        PLAIN.replace(
            "    0\n",
            &format!(
                "    let shown = match 1 with\n        | Sdk::Present.Present value -> value\n        | _ -> 0\n{extra}    do! IO.writeln (to_string shown)\n    0\n"
            ),
        )
    };
    scratch.write("app/Main.tz", &matched(""));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 0);
    scratch.write(
        "app/Main.tz",
        &matched("    let flag = match true with\n        | Sdk::Present.Present value -> value\n        | _ -> false\n"),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
}

/// A function of the dependency that spells a name of the root stays in the reduced analysis
/// (Phase 3), and its facts follow what it reaches in the root: the graph is built from the full
/// analysis, while the diagnostics alone still leave the other functions out.
#[test]
fn a_graph_with_a_dependency_that_reaches_the_root_is_built_from_the_full_analysis() {
    let scratch = project("graph-reaching");
    scratch.write(
        "sdk/Near.tz",
        "def near :: i64 -> i64 = \\x -> x + Tools.helper ()\n",
    );
    scratch.write("app/Tools.tz", "def helper :: unit -> i64 = \\() -> 1\n");
    scratch.write(
        "app/Main.tz",
        &PLAIN.replace(
            "    0\n",
            "    do! IO.writeln (to_string (Sdk::Near.near 1))\n    0\n",
        ),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    // The body of the root that `near` calls adds an effect and an allocation to its facts.
    scratch.write(
        "app/Tools.tz",
        "def helper :: unit -> i64 = \\() ->\n    let values = [1, 2, 3]\n    Debug.print \"helper\"\n    values[0]\n",
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
}

/// PB28 Phase 2: `build` (native executable and standalone WASM), `run`, and `test` reuse the
/// dependency summary after root body edits, while library/object/LLVM/trap-return/coverage
/// commands remain full analyses.
#[test]
fn build_run_and_test_reuse_the_dependency_summary() {
    let scratch = project("pb28-build");
    fs::remove_file(scratch.path("sdk/Counter.tz")).unwrap();
    scratch.write(
        "sdk/Extra.tz",
        "\
record Boxed<'a> { item: 'a }

instance Display<Boxed<i64>> {
    fn display box = to_string box.item
}

const Values: [i64] = [10, 20, 30]

def pick :: 'a -> 'a -> 'a = \\a _ -> a

def used :: i64 -> i64 = \\x ->
    let f = \\y -> y + Values[0]
    pick (f x) x

def unused_generic :: i64 -> i64 = \\x ->
    let g = \\y -> y * 2
    let b = Boxed { item: g x }
    let s = Display.display b
    String.length s + pick x 0
",
    );
    let main_with_seed = |seed: i64| {
        format!(
            "\
def main :: unit -> i32 = \\() ->
    let pair = Sdk::Shapes.swap (Sdk::Shapes.Pair {{ left: {seed}, right: 2 }})
    let handle = Sdk::Held.open (Sdk::Extra.used pair.right)
    do! IO.writeln (to_string (pair.left + handle.id))
    0

test \"uses sdk\" =
    assert (Sdk::Extra.used {seed} == {expected})
",
            expected = seed + 10
        )
    };
    scratch.write("app/Main.tz", &main_with_seed(1));
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };

    // 1. Cold `build -O0` (no KG) records the summary; body edit reuses it with identical result.
    let run_build = |args: &[&str], cached: bool| -> (Outcome, Ran) {
        let (mut outcome, phases) = scratch.run(args, cached);
        outcome.stderr = outcome.stderr.replace(
            "build cache disabled: no cache directory is configured\n",
            "",
        );
        let has = |name: &str| phases.iter().any(|phase| phase == name);
        let ran = match (has("summary-plan"), has("parse")) {
            (true, false) => Ran::Reduced,
            (true, true) => Ran::FullAfterSummary,
            (false, _) => Ran::Full,
        };
        (outcome, ran)
    };
    let out_a = scratch.path(&format!("app-o0-a{exe_suffix}"));
    let out_b = scratch.path(&format!("app-o0-b{exe_suffix}"));
    let (cold, ran) = run_build(&["build", ".", "-O0", "-o", out_a.to_str().unwrap()], true);
    assert_eq!(cold.status, Some(0), "{}", cold.stderr);
    assert_eq!(ran, Ran::Full);

    scratch.write("app/Main.tz", &main_with_seed(5));
    let (uncached, _) = run_build(&["build", ".", "-O0", "-o", out_a.to_str().unwrap()], false);
    let (reduced, ran) = run_build(&["build", ".", "-O0", "-o", out_b.to_str().unwrap()], true);
    assert_eq!(reduced, uncached);
    assert_eq!(reduced.status, Some(0), "{}", reduced.stderr);
    assert_eq!(ran, Ran::Reduced);
    let exec_a = Command::new(&out_a).output().unwrap();
    let exec_b = Command::new(&out_b).output().unwrap();
    assert_eq!(exec_a.status, exec_b.status);
    assert_eq!(exec_a.stdout, exec_b.stdout);
    assert_eq!(String::from_utf8(exec_b.stdout).unwrap().trim(), "17");

    // 2. `build -O3`, `build --trap-info`, and `run` reuse the summary with identical output.
    scratch.write("app/Main.tz", &main_with_seed(7));
    let out_o3_a = scratch.path(&format!("app-o3-a{exe_suffix}"));
    let out_o3_b = scratch.path(&format!("app-o3-b{exe_suffix}"));
    let (uncached, _) = run_build(
        &[
            "build",
            ".",
            "-O3",
            "--trap-info",
            "-o",
            out_o3_a.to_str().unwrap(),
        ],
        false,
    );
    let (reduced, ran) = run_build(
        &[
            "build",
            ".",
            "-O3",
            "--trap-info",
            "-o",
            out_o3_b.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(reduced, uncached);
    assert_eq!(ran, Ran::Reduced);
    assert_eq!(
        fs::read(format!("{}.trap.json", out_o3_a.display())).unwrap(),
        fs::read(format!("{}.trap.json", out_o3_b.display())).unwrap()
    );
    let (run_ref, _) = run_build(&["run", ".", "-O0"], false);
    let (run_out, run_ran) = run_build(&["run", ".", "-O0"], true);
    assert_eq!(run_out, run_ref);
    assert_eq!(run_out.status, Some(0), "{}", run_out.stderr);
    assert_eq!(run_out.stdout.trim(), "19");
    assert_eq!(run_ran, Ran::Reduced);

    // 3. `test` builds its own `tests` summary and reuses it on root body edits.
    let (test_cold_ref, _) = run_build(&["test", ".", "-O0"], false);
    let (test_cold, test_cold_ran) = run_build(&["test", ".", "-O0"], true);
    assert_eq!(test_cold, test_cold_ref);
    assert_eq!(test_cold.status, Some(0), "{}", test_cold.stderr);
    assert_eq!(test_cold_ran, Ran::Full);
    scratch.write("app/Main.tz", &main_with_seed(9));
    let (test_warm_ref, _) = run_build(&["test", ".", "-O0"], false);
    let (test_warm, test_warm_ran) = run_build(&["test", ".", "-O0"], true);
    assert_eq!(test_warm, test_warm_ref);
    assert_eq!(test_warm.status, Some(0), "{}", test_warm.stderr);
    assert_eq!(test_warm_ran, Ran::Reduced);

    // 4. `build` with knowledge graph enabled reuses both the summary and the recorded graph rows
    // when no dependency generic is referenced by the root.
    let kg_scratch = project("pb28-build-kg");
    fs::remove_file(kg_scratch.path("sdk/Counter.tz")).unwrap();
    kg_scratch.write("app/Main.tz", PLAIN);
    let kg_exe = kg_scratch.path(&format!("app-kg{exe_suffix}"));
    let (kg_cold, kg_phases) = kg_scratch.run_with(
        &["build", ".", "-O0", "-o", kg_exe.to_str().unwrap()],
        true,
        Some("kg-build"),
    );
    assert_eq!(kg_cold.status, Some(0), "{}", kg_cold.stderr);
    assert!(kg_phases.iter().any(|p| p == "parse"), "{kg_phases:?}");
    kg_scratch.write("app/Main.tz", &PLAIN.replace("left: 1", "left: 4"));
    let (kg_warm, kg_phases) = kg_scratch.run_with(
        &["build", ".", "-O0", "-o", kg_exe.to_str().unwrap()],
        true,
        Some("kg-build"),
    );
    assert_eq!(kg_warm.status, Some(0), "{}", kg_warm.stderr);
    assert!(
        kg_phases.iter().any(|p| p == "summary-plan") && !kg_phases.iter().any(|p| p == "parse"),
        "{kg_phases:?}"
    );

    // 5. Library/LLVM/object emissions stay full analyses (they emit every public user function).
    let ll = scratch.path("lib.ll");
    let (ll_out, ll_ran) = run_build(
        &[
            "build",
            ".",
            "--emit",
            "llvm",
            "-O0",
            "-o",
            ll.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(ll_out.status, Some(0), "{}", ll_out.stderr);
    assert_eq!(ll_ran, Ran::Full);
    // Standalone WASM uses the summary; library object without IO runtime stays full.
    scratch.write(
        "app/Main.tz",
        "export def calc :: i64 -> i64 = \\n -> Sdk::Extra.used n\n",
    );
    let wasm_cold = scratch.path("app-cold.wasm");
    let (wc_out, _) = run_build(
        &[
            "build",
            ".",
            "--target",
            "wasm32",
            "-O0",
            "-o",
            wasm_cold.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(wc_out.status, Some(0), "{}", wc_out.stderr);
    scratch.write(
        "app/Main.tz",
        "export def calc :: i64 -> i64 = \\n -> Sdk::Extra.used (n + 1)\n",
    );
    let wasm_ref = scratch.path("app-ref.wasm");
    let wasm_red = scratch.path("app-red.wasm");
    let (wref_out, _) = run_build(
        &[
            "build",
            ".",
            "--target",
            "wasm32",
            "-O0",
            "-o",
            wasm_ref.to_str().unwrap(),
        ],
        false,
    );
    let (wred_out, wred_ran) = run_build(
        &[
            "build",
            ".",
            "--target",
            "wasm32",
            "-O0",
            "-o",
            wasm_red.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(wred_out, wref_out);
    assert_eq!(wred_out.status, Some(0), "{}", wred_out.stderr);
    assert_eq!(wred_ran, Ran::Reduced);
    assert_eq!(fs::read(&wasm_ref).unwrap(), fs::read(&wasm_red).unwrap());
    let obj = scratch.path("lib.o");
    let (obj_out, obj_ran) = run_build(
        &[
            "build",
            ".",
            "--emit",
            "object",
            "-O0",
            "-o",
            obj.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(obj_out.status, Some(0), "{}", obj_out.stderr);
    assert_eq!(obj_ran, Ran::Full);
}

/// PB28 Phase 2: when an unreached dependency function sets a whole-program build trait (such as
/// spawning a tzroutine), `check` still uses the reduced analysis, while `build` detects the flag
/// mismatch and falls back to the full analysis so the emitted IR matches the uncached build.
#[test]
fn build_falls_back_when_unreached_dependency_sets_program_build_flag() {
    let scratch = project("pb28-flags");
    fs::remove_file(scratch.path("sdk/Counter.tz")).unwrap();
    scratch.write(
        "sdk/Background.tz",
        "def spawner :: unit -> unit = \\() ->\n    tzroutine { () }\n    ()\n",
    );
    scratch.write("app/Main.tz", PLAIN);
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    let out_a = scratch.path(&format!("flags-a{exe_suffix}"));
    let out_b = scratch.path(&format!("flags-b{exe_suffix}"));
    let (mut uncached, _) =
        scratch.run(&["build", ".", "-O0", "-o", out_a.to_str().unwrap()], false);
    uncached.stderr = uncached.stderr.replace(
        "build cache disabled: no cache directory is configured\n",
        "",
    );
    let (cached, phases) = scratch.run(&["build", ".", "-O0", "-o", out_b.to_str().unwrap()], true);
    assert_eq!(cached, uncached);
    assert_eq!(cached.status, Some(0), "{}", cached.stderr);
    // `spawner` sets `spawns` in the full analysis but is elided in the reduced attempt, so the
    // build rejects the reduced result and falls back to the full analysis.
    assert!(
        phases.iter().any(|p| p == "summary-plan") && phases.iter().any(|p| p == "parse"),
        "{phases:?}"
    );
}

/// PB28 review regression: the recorded dependency knowledge-graph rows (`g-<project>.tzg`) must
/// include the contract mode so a `build` (`ContractMode::Off`) after `check` (`ContractMode::Check`)
/// never splices `Check`-mode contract trap facts into an `Off`-mode graph.
#[test]
fn build_graph_cache_distinguishes_contract_modes() {
    let scratch = project("pb28-kg-contracts");
    fs::remove_file(scratch.path("sdk/Counter.tz")).unwrap();
    scratch.write(
        "sdk/Checked.tz",
        "\
def guarded :: i64 -> i64 = \\x ->
    @requires 10 / x > 0
    x + 1

def unused :: i64 -> i64 = \\x -> x * 2
",
    );
    let make_main = |seed: i64| {
        format!(
            "\
def main :: unit -> i32 = \\() ->
    do! IO.writeln (to_string (Sdk::Checked.guarded {seed}))
    0
"
        )
    };
    scratch.write("app/Main.tz", &make_main(2));
    // 1. `check` (ContractMode::Check) records both the summary and Check-mode dependency graph.
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 1);
    // 2. Edit a root body and run default `build` (ContractMode::Off) with KG enabled.
    scratch.write("app/Main.tz", &make_main(5));
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    let out_plain = scratch.path(&format!("plain{exe_suffix}"));
    let out_cached = scratch.path(&format!("cached{exe_suffix}"));
    let (plain_out, _) = scratch.run_with(
        &["build", ".", "-O0", "-o", out_plain.to_str().unwrap()],
        false,
        Some("kg-off-plain"),
    );
    assert_eq!(plain_out.status, Some(0), "{}", plain_out.stderr);
    let (cached_out, phases) = scratch.run_with(
        &["build", ".", "-O0", "-o", out_cached.to_str().unwrap()],
        true,
        Some("kg-off-cached"),
    );
    assert_eq!(cached_out.status, Some(0), "{}", cached_out.stderr);
    // Must fall back to full analysis to record Off-mode graph rows instead of reusing Check rows.
    assert!(phases.iter().any(|p| p == "parse"), "{phases:?}");
    let plain_graph = scratch.graph("kg-off-plain");
    let cached_graph = scratch.graph("kg-off-cached");
    assert_eq!(cached_graph, plain_graph);
    // 3. A subsequent root body edit reuses the now-Off dependency graph rows in reduced mode.
    scratch.write("app/Main.tz", &make_main(7));
    let (plain2, _) = scratch.run_with(
        &["build", ".", "-O0", "-o", out_plain.to_str().unwrap()],
        false,
        Some("kg-off-plain-2"),
    );
    assert_eq!(plain2.status, Some(0), "{}", plain2.stderr);
    let (cached2, phases2) = scratch.run_with(
        &["build", ".", "-O0", "-o", out_cached.to_str().unwrap()],
        true,
        Some("kg-off-cached-2"),
    );
    assert_eq!(cached2.status, Some(0), "{}", cached2.stderr);
    assert!(
        phases2.iter().any(|p| p == "summary-plan") && !phases2.iter().any(|p| p == "parse"),
        "{phases2:?}"
    );
    assert_eq!(
        scratch.graph("kg-off-cached-2"),
        scratch.graph("kg-off-plain-2")
    );
}
