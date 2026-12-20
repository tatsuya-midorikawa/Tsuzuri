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
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("s-") && name.ends_with(".tzs"))
            })
            .collect()
    }

    fn std_summaries(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(self.path("cache/frontend")) else {
            return Vec::new();
        };
        entries
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("std-") && name.ends_with(".tzs"))
            })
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
    fn recorded_graph_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<_> = fs::read_dir(self.path("cache/frontend")).map_or_else(
            |_| Vec::new(),
            |entries| {
                entries
                    .map(|entry| entry.unwrap().path())
                    .filter(|path| path.extension().is_some_and(|extension| extension == "tzg"))
                    .collect()
            },
        );
        files.sort();
        files
    }

    fn recorded_graphs(&self) -> usize {
        self.recorded_graph_files().len()
    }

    /// Runs `arguments` writing the knowledge graph, without the cache and with it: requires
    /// identical status, stdout, stderr (ignoring the uncached notice) and graph files, and
    /// returns the cached outcome and which analysis ran.
    #[track_caller]
    fn graphs_for(&self, arguments: &[&str], tag: &str) -> (Outcome, Ran) {
        let plain_dir = format!("kg-{tag}-plain");
        let cached_dir = format!("kg-{tag}-cached");
        let (mut reference, _) = self.run_with(arguments, false, Some(&plain_dir));
        reference.stderr = reference.stderr.replace(
            "build cache disabled: no cache directory is configured\n",
            "",
        );
        let (cached, phases) = self.run_with(arguments, true, Some(&cached_dir));
        assert_eq!(cached, reference, "{arguments:?}");
        let (plain, kept) = (self.graph(&plain_dir), self.graph(&cached_dir));
        assert!(!plain.is_empty());
        let names = |files: &[(String, Vec<u8>)]| -> Vec<String> {
            files.iter().map(|(name, _)| name.clone()).collect()
        };
        assert_eq!(names(&kept), names(&plain), "{arguments:?}");
        for ((name, kept), (_, plain)) in kept.iter().zip(&plain) {
            assert!(
                kept == plain,
                "{arguments:?} {name}:\n{}\n---\n{}",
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
        (cached, ran)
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

def twice :: Add<'a> => own 'a -> 'a = \\value -> value + value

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
    do! IO.puts (str (Sdk::Shapes.twice pair.left + handle.id))
    do! IO.puts (Display.display pair)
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

/// Under E30 package scoping, a dependency cannot resolve root names by spelling (PB52), so
/// colliding names in function bodies or declarations outside functions still use reduced analysis.
#[test]
fn a_dependency_that_spells_a_name_of_the_root_keeps_what_could_reach_it() {
    let scratch = project("names");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // A type of the root with the name of one that the dependency declares.
    scratch.write(
        "app/Main.tz",
        &format!("{MAIN}\nrecord Pair {{ one: i64 }}\n"),
    );
    assert_eq!(scratch.checks(), (Ran::FullAfterSummary, Ran::Reduced));
    // A module of the root with the name of one of the dependency.
    scratch.write("app/Main.tz", MAIN);
    scratch.write("app/Shapes.tz", "def helper :: i64 -> i64 = \\x -> x\n");
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    scratch.write("app/Shapes.tz", "def helper :: i64 -> i64 = \\x -> x + 1\n");
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    fs::remove_file(scratch.path("app/Shapes.tz")).unwrap();
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // A type of the root whose name appears in dependency function bodies (strings/comments).
    scratch.write(
        "sdk/Words.tz",
        "def label :: i64 -> string = \\x ->\n    let name = \"Marker\"\n    name + str x\n\ndef chain :: i64 -> string = \\x -> label x\n\ndef noted :: i64 -> i64 = \\x ->\n    // Marker\n    x\n\ndef apart :: i64 -> i64 = \\x -> x\n",
    );
    scratch.write(
        "app/Main.tz",
        &format!("{MAIN}\nrecord Marker {{ value: i64 }}\n"),
    );
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
    // Even when a constant and an instance method sit outside removable functions and reference
    // the function spelling `Marker`, PB52 keeps using reduced analysis.
    scratch.write(
        "sdk/Words.tz",
        "def label :: i64 -> string = \\x ->\n    let name = \"Marker\"\n    name + str x\n\nconst Width: i64 = 3\n\ninstance Display<Wrapped> {\n    fn display wrapped = label wrapped.value\n}\n\nrecord Wrapped { value: i64 }\n",
    );
    assert_eq!(scratch.checks(), (Ran::Full, Ran::Reduced));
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
            "def main :: unit -> i32 = \\() ->\n    let handle = Sdk::Held.open 1\n    let done = Domain.run (\\() -> {work})\n{line}    do! IO.puts (str handle.id)\n    0\n"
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
        "def load :: own string -> IO<Result<string, Os.Error>> = \\path -> File.reads path\n",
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
    do! IO.puts (str (pair.left + handle.id))
    do! IO.puts (Display.display pair)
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
        &plain_with("do! IO.puts (str (Sdk::Extra.inside (Sdk::Held.held 2)))"),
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

/// PB29 Phase 2: generic functions and generic types in a dependency package still use reduced
/// analysis when writing the knowledge graph, merging saved `S_dep` specialization facts and
/// layouts with those requested by the root package.
#[test]
fn a_graph_that_follows_the_bodies_of_the_root_uses_reduced_analysis() {
    let scratch = project("graph-generics");
    let instance = main_with("do! IO.puts (str (Sdk::Shapes.twice 1.5))");
    scratch.write("app/Main.tz", &instance);
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 1);
    // Dropping the `1.5` instantiation in `Main.tz` runs reduced analysis and drops the stale
    // specialization count from `Sdk::Shapes.twice` identically to a cold full analysis.
    scratch.write("app/Main.tz", &MAIN.replace("left: 1", "left: 5"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    scratch.write("app/Main.tz", PLAIN);
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    scratch.write("app/Main.tz", &PLAIN.replace("left: 1", "left: 5"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    // Re-adding `twice 1.5` updates the specialization facts in reduced mode.
    scratch.write("app/Main.tz", &instance);
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    scratch.write("app/Main.tz", PLAIN);
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    // A generic type of a dependency: its layouts merge `S_dep` with root instantiations.
    scratch.write("sdk/Boxed.tz", "record Crate<'a> { value: 'a }\n");
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 1);
    scratch.write(
        "app/Main.tz",
        &PLAIN.replace(
            "    0\n",
            "    let boxed = Sdk::Boxed.Crate { value: \"text\" }\n    do! IO.puts (str (String.len boxed.value))\n    0\n",
        ),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    let edited = fs::read_to_string(scratch.path("app/Main.tz")).unwrap();
    scratch.write("app/Main.tz", &edited.replace("\"text\"", "\"texts\""));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    // Switching `Crate<string>` to `Crate<bool>` drops the stale `Crate<string>` layout row.
    scratch.write(
        "app/Main.tz",
        &PLAIN.replace(
            "    0\n",
            "    let boxed = Sdk::Boxed.Crate { value: true }\n    do! IO.puts (if boxed.value then \"y\" else \"n\")\n    0\n",
        ),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
}

/// PB29 Phase 2: computation builders (`Identity.Return`, `Identity.Bind`) and generic active
/// recognizers (`(|Present|_|)`) in dependency packages record `.tzg` and use reduced analysis.
#[test]
fn a_dependency_with_a_generic_builder_or_recognizer_uses_reduced_analysis() {
    let scratch = project("graph-builder");
    scratch.write(
        "sdk/Identity.tc",
        "def Return :: 'a -> 'a\nfn Return value = value\n\ndef Bind :: 'a -> ('a -> 'b) -> 'b\nfn Bind value next = next value\n",
    );
    let block = |value: &str| {
        PLAIN.replace(
            "    0\n",
            &format!(
                "    let built = Sdk::Identity {{ return {value} }}\n    do! IO.puts (str built)\n    0\n"
            ),
        )
    };
    scratch.write("app/Main.tz", &block("1"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 1);
    // Another instance of `Return`, whose name no text of the root spells.
    scratch.write("app/Main.tz", &block("1.5"));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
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
                "    let shown = match 1 with\n        | Sdk::Present.Present value -> value\n        | _ -> 0\n{extra}    do! IO.puts (str shown)\n    0\n"
            ),
        )
    };
    scratch.write("app/Main.tz", &matched(""));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 1);
    scratch.write(
        "app/Main.tz",
        &matched("    let flag = match true with\n        | Sdk::Present.Present value -> value\n        | _ -> false\n"),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
}

/// PB29 Phase 2 / PB52: a dependency function reached through a class instance implemented in the
/// root package stays in reduced analysis because `Main.tz` calls `Sdk::Near.near` directly (not
/// because `near` spells the colliding module name `Tools`), and its facts still follow edits to
/// the root instance body identically to a full analysis.
#[test]
fn a_graph_with_a_dependency_that_reaches_the_root_uses_reduced_analysis() {
    let scratch = project("graph-reaching");
    scratch.write(
        "sdk/Tools.tt",
        "class Helper<'a> {\n    def helper :: ref 'a -> i64\n}\n",
    );
    scratch.write(
        "sdk/Near.tz",
        "def near :: Tools.Helper<'a> => ref 'a -> i64 = \\value -> 1 + Tools.Helper.helper value\n",
    );
    let tools = |body: &str| {
        format!(
            "record Tool {{ id: i64 }}\n\ninstance Sdk::Tools.Helper<Tool> {{\n    fn helper tool ={body}\n}}\n"
        )
    };
    scratch.write("app/Tools.tz", &tools(" tool.id"));
    scratch.write(
        "app/Main.tz",
        &PLAIN.replace(
            "    0\n",
            "    do! IO.puts (str (Sdk::Near.near (ref (Tools.Tool { id: 1 }))))\n    0\n",
        ),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 1);
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
    let facts = |scratch: &Scratch| {
        let files = scratch.graph("kg-cached");
        let (_, facts) = files
            .iter()
            .find(|(name, _)| name == "facts/Sdk.Near.jsonl")
            .expect("the facts of the module of `near`");
        String::from_utf8(facts.clone()).unwrap()
    };
    assert!(!facts(&scratch).contains("Debug.print"));
    // The body of the root that `near` calls adds an effect and an allocation to its facts.
    scratch.write(
        "app/Tools.tz",
        &tools(
            "\n        let values = [1, 2, 3]\n        Debug.print \"helper\"\n        values[0] + tool.id",
        ),
    );
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    assert!(
        facts(&scratch).contains("Debug.print"),
        "{}",
        facts(&scratch)
    );
    assert_eq!(scratch.checks(), (Ran::Reduced, Ran::Reduced));
}

/// PB52 Phase 1: verifies that a dependency package cannot resolve declarations of the root
/// package through any E30 name path, and locks down the 5 cross-package leaks fixed in PB52:
/// `extern category` direct path lookup, implicit computation builder resolution, `is_namespace`
/// prefix scan, `empty_block_is_computation` lowercase record check, and scoped-pipe builder check.
#[test]
fn dependency_cannot_resolve_root_names_across_package_scope() {
    let base_app = [
        ("app/Tsuzuri.toml", APP),
        ("app/Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
        (
            "app/AppMod.tz",
            "namespace AppNs\n\
record RootRec { x: i64 }\n\
union RootUnion = RootCase of i64\n\
type RootAlias = i64\n\
extern type RootHandle\n\
def (|RootPat|_|) :: i64 -> bool = \\v -> v > 0\n\
def root_fn :: i64 -> i64 = \\x -> x\n",
        ),
        (
            "app/AppClass.tt",
            "class RootClass<'a> {\n    def root_m :: 'a -> i64\n}\n",
        ),
        (
            "app/AppBuilder.tc",
            "@alias rootb\ndef Return :: 'a -> 'a = \\x -> x\ndef Bind :: 'a -> ('a -> 'b) -> 'b = \\x f -> f x\n",
        ),
        ("sdk/Tsuzuri.toml", SDK),
    ];
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "mod_path",
            "def f :: i64 -> i64 = \\x -> AppNs::AppMod.root_fn x\n",
            "E1002",
            "unknown value 'AppNs::AppMod'",
        ),
        (
            "using_ns",
            "using AppNs\ndef f :: i64 -> i64 = \\x -> x\n",
            "E1011",
            "using 'AppNs' names no namespace with modules",
        ),
        (
            "bare_record",
            "def f :: RootRec -> i64 = \\_ -> 1\n",
            "E1004",
            "unknown record, union, or type alias 'RootRec'",
        ),
        (
            "bare_union",
            "def f :: RootUnion -> i64 = \\_ -> 1\n",
            "E1004",
            "unknown record, union, or type alias 'RootUnion'",
        ),
        (
            "bare_alias",
            "def f :: RootAlias -> i64 = \\r -> r\n",
            "E1004",
            "unknown record, union, or type alias 'RootAlias'",
        ),
        (
            "bare_extern",
            "def f :: ref RootHandle -> i64 = \\_ -> 1\n",
            "E1004",
            "unknown record, union, or type alias 'RootHandle'",
        ),
        (
            "bare_case",
            "def f :: i64 -> i64 = \\x -> match RootCase x with | RootCase v -> v\n",
            "E1002",
            "unknown value 'RootCase'",
        ),
        (
            "bare_class",
            "def f :: RootClass<'a> => 'a -> i64 = \\x -> RootClass.root_m x\n",
            "E1016",
            "unknown type class 'RootClass'",
        ),
        (
            "builder_alias",
            "def f :: i64 -> i64 = \\x -> rootb { return x }\n",
            "E1018",
            "unknown computation builder 'rootb'",
        ),
        (
            "builder_name",
            "def f :: i64 -> i64 = \\x -> AppBuilder { return x }\n",
            "E1018",
            "unknown computation builder 'AppBuilder'",
        ),
        (
            "builder_op",
            "def f :: i64 -> i64 = \\x -> AppBuilder.Return x\n",
            "E1002",
            "unknown value 'AppBuilder'",
        ),
        (
            "alias_expand",
            "type Local = RootAlias\ndef f :: Local -> i64 = \\x -> x\n",
            "E1004",
            "unknown record, union, or type alias 'RootAlias'",
        ),
        // Leak #3: `is_namespace` must not classify root's namespace as a module in `sdk`.
        (
            "is_namespace",
            "def f :: i64 -> i64 = \\_ -> AppNs.bar\n",
            "E1002",
            "unknown value 'AppNs'",
        ),
    ];
    for &(name, source, code, expected) in cases {
        let scratch = Scratch::new(&format!("pb52-p1-{name}"));
        scratch.files(&base_app);
        scratch.write("sdk/Use.tz", source);
        let (outcome, _) = scratch.run(&["check", "."], false);
        assert_eq!(outcome.status, Some(1), "{name}: {}", outcome.stderr);
        assert!(
            outcome.stderr.contains(&format!("error[{code}]")) && outcome.stderr.contains(expected),
            "{name}: expected {code} / {expected}, got:\n{}",
            outcome.stderr
        );
    }

    // Active pattern in root must not match in dependency (binds as a plain local pattern).
    let pat = Scratch::new("pb52-p1-active-pat");
    pat.files(&base_app);
    pat.write(
        "sdk/Use.tz",
        "def f :: i64 -> i64 = \\x -> match x with | RootPat -> 1 | _ -> 0\n",
    );
    let (pat_out, _) = pat.run(&["check", "."], false);
    assert_eq!(pat_out.status, Some(0), "{}", pat_out.stderr);
    assert!(
        pat_out
            .stderr
            .contains("warning[W1001]: unused local 'RootPat'"),
        "{}",
        pat_out.stderr
    );

    // Leak #1: public `extern category` declared by root (plain and namespaced) is unreachable.
    for (label, ns, path) in [
        ("plain", "", "AppCat.RootCat.ping"),
        (
            "namespaced",
            "namespace AppNs\n",
            "AppNs.AppCat.RootCat.ping",
        ),
    ] {
        let scratch = Scratch::new(&format!("pb52-p1-objc-cat-{label}"));
        scratch.files(&[
            ("app/Tsuzuri.toml", APP),
            ("app/Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
            (
                "app/AppCat.tz",
                &format!(
                    "{ns}extern category RootCat : Sdk::Use.NSObject {{\n    \"description\" ping :: unit -> i64\n}}\n"
                ),
            ),
            ("sdk/Tsuzuri.toml", SDK),
            (
                "sdk/Use.tz",
                &format!(
                    "@trusted\nextern class NSObject : ObjC.Object {{\n    class \"new\" new_ :: unit -> Self\n}}\ndef call_root :: ref NSObject -> i64\nfn call_root o = {path} o\n"
                ),
            ),
        ]);
        let (outcome, _) = scratch.run(&["check", "."], false);
        assert_eq!(outcome.status, Some(1), "{label}: {}", outcome.stderr);
        assert!(
            outcome.stderr.contains("error[E1002]"),
            "{label}: {}",
            outcome.stderr
        );
    }

    // Leak #2: implicit `let!` in dependency must not resolve a computation builder of root.
    let implicit = Scratch::new("pb52-p1-implicit-builder");
    implicit.files(&[
        ("app/Tsuzuri.toml", APP),
        (
            "app/Main.tz",
            "def main :: unit -> i32 = \\() ->\n    do! IO.puts (str (Sdk::Use.run 41))\n    0\n",
        ),
        (
            "app/Custom.tc",
            "def Bind :: i64 -> (i64 -> i64) -> i64\nfn Bind value next = next (value + 100)\n\ndef Return :: i64 -> i64\nfn Return value = value\n",
        ),
        ("sdk/Tsuzuri.toml", SDK),
        (
            "sdk/Use.tz",
            "def run :: i64 -> i64\nfn run x =\n    let! y = x\n    return y + 1\n",
        ),
    ]);
    let (imp_out, _) = implicit.run(&["check", "."], false);
    assert_eq!(imp_out.status, Some(1), "{}", imp_out.stderr);
    assert!(
        imp_out.stderr.contains("error[E1003]") && imp_out.stderr.contains("expected IO<"),
        "{}",
        imp_out.stderr
    );

    // Leak #4: `empty_block_is_computation` must not observe a lowercase record of root.
    let empty_rec = Scratch::new("pb52-p1-empty-block");
    empty_rec.files(&[
        ("app/Tsuzuri.toml", APP),
        (
            "app/Main.tz",
            "record rname { }\ndef main :: unit -> i32 = \\() -> 0\n",
        ),
        ("sdk/Tsuzuri.toml", SDK),
        ("sdk/Use.tz", "def f :: unit -> i64 = \\() -> rname {}\n"),
    ]);
    let (rec_out, _) = empty_rec.run(&["check", "."], false);
    assert_eq!(rec_out.status, Some(1), "{}", rec_out.stderr);
    assert!(
        rec_out.stderr.contains("error[E1018]"),
        "{}",
        rec_out.stderr
    );

    // `#name` member constraint continues to work via generic dispatch (tracked by `globals`).
    let member = Scratch::new("pb52-p1-member-constraint");
    member.files(&[
        ("app/Tsuzuri.toml", APP),
        (
            "app/Main.tz",
            "record RootItem { v: i64 }\ndef score :: RootItem -> i64 = \\r -> r.v + 40\ndef main :: unit -> i32 = \\() ->\n    do! IO.puts (str (Sdk::Use.call_score (RootItem { v: 2 })))\n    0\n",
        ),
        ("sdk/Tsuzuri.toml", SDK),
        (
            "sdk/Use.tz",
            "def call_score :: 'T -> i64\n    @'T : #score\nfn call_score item = 'T.score item\n",
        ),
    ]);
    let (mem_out, _) = member.run(&["check", "."], false);
    assert_eq!(mem_out.status, Some(0), "{}", mem_out.stderr);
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
    fn display box = str box.item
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
    String.len s + pick x 0
",
    );
    let main_with_seed = |seed: i64| {
        format!(
            "\
def main :: unit -> i32 = \\() ->
    let pair = Sdk::Shapes.swap (Sdk::Shapes.Pair {{ left: {seed}, right: 2 }})
    let handle = Sdk::Held.open (Sdk::Extra.used pair.right)
    do! IO.puts (str (pair.left + handle.id))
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

/// PB28 / PB34: the recorded dependency knowledge-graph rows (`g-<project>-<mode>.tzg`) are kept
/// per contract mode so a `build` (`ContractMode::Off`) after `check` (`ContractMode::Check`)
/// never splices `Check`-mode contract trap facts into an `Off`-mode graph, and alternating
/// `check` and `build` with contract-bearing dependencies stays in reduced mode after each mode's
/// first recording.
#[test]
fn build_graph_cache_distinguishes_contract_modes() {
    let scratch = project("pb28-kg-contracts");
    fs::remove_file(scratch.path("sdk/Counter.tz")).unwrap();
    scratch.write(
        "sdk/Checked.tz",
        "\
def guarded :: i64 -> i64 = \\x ->
    @requires 10 / x > 0
    @ensures \\r -> r > x
    x + 1

def unused :: i64 -> i64 = \\x -> x * 2
",
    );
    let make_main = |seed: i64| {
        format!(
            "\
def main :: unit -> i32 = \\() ->
    do! IO.puts (str (Sdk::Checked.guarded {seed}))
    0
"
        )
    };
    scratch.write("app/Main.tz", &make_main(2));
    // 1. `check` (ContractMode::Check) records both the summary and Check-mode dependency graph.
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 1);
    let check_graph_1 = scratch.graph("kg-cached");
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
    assert_eq!(scratch.recorded_graphs(), 2);
    let plain_graph = scratch.graph("kg-off-plain");
    let cached_graph = scratch.graph("kg-off-cached");
    assert_eq!(cached_graph, plain_graph);
    assert_ne!(
        cached_graph, check_graph_1,
        "Off and Check dependency graphs must differ when a dependency has contracts"
    );
    // 3. A subsequent root body edit reuses the Off dependency graph rows in reduced mode.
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
    // 4. Switching back to `check` reuses the preserved Check-mode record in reduced mode.
    scratch.write("app/Main.tz", &make_main(9));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    assert_eq!(scratch.recorded_graphs(), 2);
    // 5. Overwriting the Check-mode file with Off-mode bytes is rejected by decode's mode check
    // and never leaks Off rows into a Check graph.
    let files = scratch.recorded_graph_files();
    let check_file = files
        .iter()
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with("-check.tzg")
        })
        .unwrap();
    let off_file = files
        .iter()
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with("-off.tzg")
        })
        .unwrap();
    fs::write(check_file, fs::read(off_file).unwrap()).unwrap();
    scratch.write("app/Main.tz", &make_main(11));
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    scratch.write("app/Main.tz", &make_main(13));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
}

/// PB34: alternating `check`, `run` (`ContractMode::Check`) and `build` (`ContractMode::Off`)
/// with the knowledge graph enabled keeps each mode's dependency graph record separately, so
/// every invocation after the first per mode runs reduced analysis with byte-identical KG output.
#[test]
fn alternating_check_run_and_build_reuse_per_mode_dependency_graphs() {
    let scratch = project("pb34-alternating");
    fs::remove_file(scratch.path("sdk/Counter.tz")).unwrap();
    let make_main = |seed: i64| {
        format!(
            "\
def main :: unit -> i32 = \\() ->
    let pair = Sdk::Shapes.swap (Sdk::Shapes.Pair {{ left: {seed}, right: 2 }})
    let handle = Sdk::Held.open (Sdk::Extra.old 1)
    do! IO.puts (str (Sdk::Shapes.twice pair.left + handle.id))
    do! IO.puts (Display.display pair)
    0
"
        )
    };
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    let build_out = scratch.path(&format!("out-app{exe_suffix}"));
    let build_args = ["build", ".", "-O0", "-o", build_out.to_str().unwrap()];
    let build_check_args = [
        "build",
        ".",
        "-O0",
        "--contracts",
        "check",
        "-o",
        build_out.to_str().unwrap(),
    ];

    // 1. Cold `check`: records summary and Check-mode `.tzg`.
    scratch.write("app/Main.tz", &make_main(1));
    let (out, ran) = scratch.graphs_for(&["check", "."], "step1-check");
    assert_eq!(out.status, Some(0), "{}", out.stderr);
    assert_eq!(ran, Ran::Full);
    assert_eq!(scratch.recorded_graphs(), 1);

    // 2. `run` shares ContractMode::Check with `check`, so it is immediately reduced.
    scratch.write("app/Main.tz", &make_main(2));
    let (out, ran) = scratch.graphs_for(&["run", ".", "-O0"], "step2-run");
    assert_eq!(out.status, Some(0), "{}", out.stderr);
    assert_eq!(out.stdout, "6\n2,2\n");
    assert_eq!(ran, Ran::Reduced);
    assert_eq!(scratch.recorded_graphs(), 1);

    // 3. First `build -O0` (ContractMode::Off): records Off-mode `.tzg` alongside Check-mode `.tzg`.
    scratch.write("app/Main.tz", &make_main(3));
    let (out, ran) = scratch.graphs_for(&build_args, "step3-build");
    assert_eq!(out.status, Some(0), "{}", out.stderr);
    assert_eq!(ran, Ran::FullAfterSummary);
    assert_eq!(scratch.recorded_graphs(), 2);

    // 4-8. Every subsequent alternating `check`, `build`, `run`, `build --contracts check`, `build`
    // after a root body edit hits reduced analysis and produces byte-identical KG output.
    scratch.write("app/Main.tz", &make_main(4));
    let (out, ran) = scratch.graphs_for(&["check", "."], "step4-check");
    assert_eq!(out.status, Some(0), "{}", out.stderr);
    assert_eq!(ran, Ran::Reduced);

    scratch.write("app/Main.tz", &make_main(5));
    let (out, ran) = scratch.graphs_for(&build_args, "step5-build");
    assert_eq!(out.status, Some(0), "{}", out.stderr);
    assert_eq!(ran, Ran::Reduced);
    let exec = Command::new(&build_out).output().unwrap();
    assert_eq!(exec.status.code(), Some(0));
    assert_eq!(String::from_utf8(exec.stdout).unwrap(), "6\n2,5\n");

    scratch.write("app/Main.tz", &make_main(6));
    let (out, ran) = scratch.graphs_for(&["run", ".", "-O0"], "step6-run");
    assert_eq!(out.status, Some(0), "{}", out.stderr);
    assert_eq!(out.stdout, "6\n2,6\n");
    assert_eq!(ran, Ran::Reduced);

    scratch.write("app/Main.tz", &make_main(7));
    let (out, ran) = scratch.graphs_for(&build_check_args, "step7-build-check");
    assert_eq!(out.status, Some(0), "{}", out.stderr);
    assert_eq!(ran, Ran::Reduced);

    scratch.write("app/Main.tz", &make_main(8));
    let (out, ran) = scratch.graphs_for(&build_args, "step8-build");
    assert_eq!(out.status, Some(0), "{}", out.stderr);
    assert_eq!(ran, Ran::Reduced);
    assert_eq!(scratch.recorded_graphs(), 2);
}

/// PB29 Phase 2: generic classes with default methods, generic unions, generic instances, generic
/// operators, and competing effect-site specializations in a dependency package merge
/// deterministically, independent of root function declaration order.
#[test]
fn generic_dependency_graph_merges_independently_of_root_function_order() {
    let scratch = project("pb29-generic-order");
    fs::remove_file(scratch.path("sdk/Counter.tz")).unwrap();
    scratch.write(
        "sdk/Traits.tt",
        "\
class Emit<'a> {
    def emit_tag :: ref 'a -> string = \\_ ->
        Debug.print \"default-tag\"
        \"tag\"
}
",
    );
    scratch.write(
        "sdk/Poly.tz",
        "\
record Boxed<'a> { v: 'a }

instance Add<'a> => Add<Boxed<'a>, 'a, Boxed<'a>> {
    fn add l r = Boxed { v: l.v + deref r }
}

union Choice<'a> = Empty | One of 'a

instance Display<'a> => Display<Choice<'a>> {
    fn display c =
        match c with
        | Empty -> \"empty\"
        | One v -> Display.display v
}

record DepZ { n: i64 }

instance Traits.Emit<DepZ> {
    fn emit_tag v =
        Debug.print \"z\"
        str v.n
}

def trace_item :: Traits.Emit<'a> => ref 'a -> string = \\item -> Traits.Emit.emit_tag item

def unused_dep :: i64 -> string = \\n ->
    let b = (Boxed { v: n }) + 1
    let z = DepZ { n: b.v }
    let c = One n
    Display.display c + trace_item (ref z)
",
    );
    let main_order = |swapped: bool, lit: i64| {
        let fn_alpha = format!(
            "private def call_alpha :: i64 -> string = \\n ->\n\
                 let a = Alpha {{ v: n + {lit} }}\n\
                 Sdk::Poly.trace_item (ref a)\n"
        );
        let fn_beta = format!(
            "private def call_beta :: i64 -> string = \\n ->\n\
                 let b = Beta {{ v: n + {lit} }}\n\
                 let ch = Sdk::Poly.One b.v\n\
                 Display.display ch + Sdk::Poly.trace_item (ref b)\n"
        );
        let (first, second) = if swapped {
            (fn_beta, fn_alpha)
        } else {
            (fn_alpha, fn_beta)
        };
        format!(
            "\
record Alpha {{ v: i64 }}
record Beta {{ v: i64 }}

instance Sdk::Traits.Emit<Alpha> {{
    fn emit_tag x =
        Debug.print \"alpha\"
        str x.v
}}

instance Sdk::Traits.Emit<Beta> {{}}

{first}
{second}
def main :: unit -> i32 = \\() ->
    let pair = Sdk::Shapes.swap (Sdk::Shapes.Pair {{ left: {lit}, right: 2 }})
    let boxed = (Sdk::Poly.Boxed {{ v: pair.left as f64 }}) + 1.5
    let combined = pair.left + (boxed.v as i64)
    do! IO.puts (call_alpha combined + call_beta combined)
    0
"
        )
    };
    scratch.write("app/Main.tz", &main_order(false, 1));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));
    assert_eq!(scratch.recorded_graphs(), 1);

    scratch.write("app/Main.tz", &main_order(false, 9));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    let poly_facts_ab = fs::read_to_string(scratch.path("kg-cached/facts/Sdk.Poly.jsonl")).unwrap();

    // Reordering `call_beta` before `call_alpha` changes root interfaces (so re-records once),
    // then reduced body edit produces the exact same `Sdk.Poly.jsonl` facts row regardless of
    // declaration / specialization numbering!
    scratch.write("app/Main.tz", &main_order(true, 1));
    assert_eq!(scratch.graphs(), (Some(0), Ran::FullAfterSummary));
    scratch.write("app/Main.tz", &main_order(true, 9));
    assert_eq!(scratch.graphs(), (Some(0), Ran::Reduced));
    let poly_facts_ba = fs::read_to_string(scratch.path("kg-cached/facts/Sdk.Poly.jsonl")).unwrap();
    assert_eq!(poly_facts_ab, poly_facts_ba);
}

/// Minimal LSP JSON-RPC client for black-box parity verification (PB29 Phase 3).
struct LspPeer {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    stdout: std::io::BufReader<std::process::ChildStdout>,
    next_id: i64,
    inbox: Vec<serde_json::Value>,
}

impl LspPeer {
    fn spawn(root: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .arg("lsp")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut peer = Self {
            child,
            stdin,
            stdout,
            next_id: 1,
            inbox: Vec::new(),
        };
        let uri = tsuzuri::lsp::file_uri(root).unwrap();
        let init = peer.request(
            "initialize",
            serde_json::json!({
                "processId": std::process::id(),
                "rootUri": uri,
                "workspaceFolders": [{"uri": uri, "name": "app"}],
                "capabilities": {}
            }),
        );
        assert!(init.get("error").is_none(), "{init}");
        peer.notify("initialized", serde_json::json!({}));
        peer
    }

    fn send(&mut self, msg: &serde_json::Value) {
        tsuzuri::lsp::write_message(&mut self.stdin, msg).unwrap();
        use std::io::Write;
        self.stdin.flush().unwrap();
    }

    fn read_one(&mut self) -> serde_json::Value {
        tsuzuri::lsp::read_message(&mut self.stdout)
            .unwrap()
            .expect("unexpected EOF from lsp")
            .expect("invalid JSON-RPC message from lsp")
    }

    fn notify(&mut self, method: &str, params: serde_json::Value) {
        self.send(&serde_json::json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn request(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(
            &serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        loop {
            let msg = self.read_one();
            if msg.get("id") == Some(&serde_json::json!(id)) && msg.get("method").is_none() {
                return msg;
            }
            self.inbox.push(msg);
        }
    }

    fn wait_diagnostics(&mut self, uri: &str) -> serde_json::Value {
        if let Some(pos) = self.inbox.iter().rposition(|msg| {
            msg.get("method") == Some(&serde_json::json!("textDocument/publishDiagnostics"))
                && msg["params"]["uri"] == uri
        }) {
            let found = self.inbox.remove(pos);
            self.inbox.retain(|msg| {
                !(msg.get("method") == Some(&serde_json::json!("textDocument/publishDiagnostics"))
                    && msg["params"]["uri"] == uri)
            });
            return found["params"]["diagnostics"].clone();
        }
        loop {
            let msg = self.read_one();
            if msg.get("method") == Some(&serde_json::json!("textDocument/publishDiagnostics"))
                && msg["params"]["uri"] == uri
            {
                return msg["params"]["diagnostics"].clone();
            }
            self.inbox.push(msg);
        }
    }

    fn shutdown(mut self) {
        let _ = self.request("shutdown", serde_json::Value::Null);
        self.notify("exit", serde_json::Value::Null);
        assert!(self.child.wait().unwrap().success());
    }
}

/// PB29 Phase 3: when no dependency-package file is open, `tsuzuri lsp` uses reduced dependency
/// analysis and merges the cached dependency `SemanticIndex` slice so diagnostics, completion,
/// workspace symbols, references (including inside skipped bodies), rename, and semantic tokens
/// match a full cold LSP session 100%, and opening a dependency file falls back to full analysis.
#[test]
fn language_server_reuses_dependency_summary_with_identical_responses() {
    let scratch = project("pb29-lsp");
    fs::remove_file(scratch.path("sdk/Counter.tz")).unwrap();
    let app_dir = scratch.path("app").canonicalize().unwrap();
    let sdk_dir = scratch.path("sdk").canonicalize().unwrap();
    let main_path = app_dir.join("Main.tz");
    let extra_path = sdk_dir.join("Extra.tz");
    let main_uri = tsuzuri::lsp::file_uri(&main_path).unwrap();
    let extra_uri = tsuzuri::lsp::file_uri(&extra_path).unwrap();

    // Warm server opens `Main.tz` (v1: full analysis populates `dep_cache`), then `didChange` v2
    // edits `Main.tz` so `refresh` runs reduced analysis + `DependencySemantic` merge!
    let mut warm = LspPeer::spawn(&app_dir);
    warm.notify(
        "textDocument/didOpen",
        serde_json::json!({
            "textDocument": {"uri": main_uri, "languageId": "tsuzuri", "version": 1, "text": MAIN}
        }),
    );
    let _ = warm.wait_diagnostics(&main_uri);

    let edited_main = "\
def main :: unit -> i32 = \\() ->
    let pair = Sdk::Shapes.swap (Sdk::Shapes.Pair { left: 9, right: 2 })
    let handle = Sdk::Held.open (Sdk::Extra.old 3)
    let _ = Sdk::Extra.next 4
    do! IO.puts (str (Sdk::Shapes.twice pair.left + handle.id))
    do! IO.puts (Display.display pair)
    0
";
    fs::write(&main_path, edited_main).unwrap();
    warm.notify(
        "textDocument/didChange",
        serde_json::json!({
            "textDocument": {"uri": main_uri, "version": 2},
            "contentChanges": [{"text": edited_main}]
        }),
    );
    let warm_diags = warm.wait_diagnostics(&main_uri);

    // Cold reference server starts fresh on `edited_main` (v1 = full analysis).
    let mut cold = LspPeer::spawn(&app_dir);
    cold.notify(
        "textDocument/didOpen",
        serde_json::json!({
            "textDocument": {"uri": main_uri, "languageId": "tsuzuri", "version": 1, "text": edited_main}
        }),
    );
    let cold_diags = cold.wait_diagnostics(&main_uri);
    assert_eq!(warm_diags, cold_diags);
    assert!(
        warm_diags
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "W1005"),
        "expected W1005 deprecation diagnostic on Sdk::Extra.old: {warm_diags}"
    );

    // 1. Semantic tokens on `Main.tz`.
    let req_tokens = serde_json::json!({"textDocument": {"uri": main_uri}});
    assert_eq!(
        warm.request("textDocument/semanticTokens/full", req_tokens.clone())["result"],
        cold.request("textDocument/semanticTokens/full", req_tokens)["result"]
    );

    // 2. Workspace symbols (`""` and `"lonely"`, which is an unreferenced dependency function!).
    for query in ["", "lonely", "unused", "Pair"] {
        let params = serde_json::json!({"query": query});
        let w = warm.request("workspace/symbol", params.clone())["result"].clone();
        let c = cold.request("workspace/symbol", params)["result"].clone();
        assert_eq!(w, c, "workspace/symbol mismatch for query {query:?}");
        if query == "lonely" {
            assert_eq!(w.as_array().unwrap().len(), 1);
        }
    }

    // 3. Completion after `Sdk::Extra.` (must include elided `lonely`, `inside`, `reach` as well as `old`, `next`).
    let pos_after_extra_dot = {
        let mapper =
            tsuzuri::lsp::PositionMapper::new(edited_main, tsuzuri::lsp::PositionEncoding::Utf16);
        let offset = edited_main.find("Sdk::Extra.next").unwrap() + "Sdk::Extra.".len();
        mapper.position(edited_main, offset).unwrap()
    };
    let comp_params = serde_json::json!({
        "textDocument": {"uri": main_uri},
        "position": pos_after_extra_dot
    });
    let warm_comp = warm.request("textDocument/completion", comp_params.clone())["result"].clone();
    let cold_comp = cold.request("textDocument/completion", comp_params)["result"].clone();
    assert_eq!(warm_comp, cold_comp);
    let labels: Vec<&str> = warm_comp["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    for expected in ["old", "next", "inside", "reach", "lonely"] {
        assert!(
            labels.contains(&expected),
            "missing {expected} in {labels:?}"
        );
    }

    // 4. Find-references and rename on `Sdk::Extra.old` (referenced in `Main.tz` AND inside the
    // elided dependency function `Sdk::Extra.inside`!).
    let pos_on_old = {
        let mapper =
            tsuzuri::lsp::PositionMapper::new(edited_main, tsuzuri::lsp::PositionEncoding::Utf16);
        let offset = edited_main.find("Sdk::Extra.old").unwrap() + "Sdk::Extra.".len() + 1;
        mapper.position(edited_main, offset).unwrap()
    };
    let ref_params = serde_json::json!({
        "textDocument": {"uri": main_uri},
        "position": pos_on_old,
        "context": {"includeDeclaration": true}
    });
    let warm_refs = warm.request("textDocument/references", ref_params.clone())["result"].clone();
    let cold_refs = cold.request("textDocument/references", ref_params)["result"].clone();
    assert_eq!(warm_refs, cold_refs);
    // Declaration + `def` head in `Extra.tz`, call inside elided `Extra.inside`, call in `Main.tz` => 3 locations.
    assert_eq!(warm_refs.as_array().unwrap().len(), 3, "{warm_refs}");

    let rename_params = serde_json::json!({
        "textDocument": {"uri": main_uri},
        "position": pos_on_old,
        "newName": "legacy_old"
    });
    assert_eq!(
        warm.request("textDocument/rename", rename_params.clone())["result"],
        cold.request("textDocument/rename", rename_params)["result"]
    );

    // 5. Opening a dependency buffer (`sdk/Extra.tz`) with an in-memory edit falls back to full
    // analysis immediately, catching errors inside unreferenced `lonely`.
    let broken_extra = EXTRA.replace("let spare = 3", "let spare: string = 3");
    warm.notify(
        "textDocument/didOpen",
        serde_json::json!({
            "textDocument": {"uri": extra_uri, "languageId": "tsuzuri", "version": 1, "text": broken_extra}
        }),
    );
    // Trigger analysis via request on `Main.tz` and verify rename refuses while project has error.
    let err_rename = warm.request(
        "textDocument/prepareRename",
        serde_json::json!({
            "textDocument": {"uri": main_uri},
            "position": pos_on_old
        }),
    );
    assert!(
        err_rename["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("cannot rename while the project has errors"),
        "{err_rename}"
    );
    warm.notify(
        "textDocument/didClose",
        serde_json::json!({"textDocument": {"uri": extra_uri}}),
    );
    let ok_rename = warm.request(
        "textDocument/prepareRename",
        serde_json::json!({
            "textDocument": {"uri": main_uri},
            "position": pos_on_old
        }),
    );
    assert_eq!(ok_rename["result"]["placeholder"], "old");

    warm.shutdown();
    cold.shutdown();
}

/// PB29 Phase 4: `tsuzuri serve` retains a `ResidentSnapshot` for reduced dependency analyses
/// (`resident_bytes > 0` even when starting from a warm summary) and produces identical outputs
/// and KG files across monomorphic body edits and plan-switching edits.
#[test]
fn resident_server_keeps_snapshot_of_reduced_analysis() {
    let scratch = project("pb29-serve-snapshot");
    fs::remove_file(scratch.path("sdk/Counter.tz")).unwrap();
    // PB11 snapshots apply to projects without `@deprecated` attributes.
    scratch.write(
        "sdk/Extra.tz",
        &EXTRA.replace("/// @deprecated use next\n", ""),
    );
    scratch.write("app/Main.tz", PLAIN);
    // Record the summary and `.tzg` before starting `serve`.
    assert_eq!(scratch.graphs(), (Some(0), Ran::Full));

    // Keep socket directory short (`< 104` bytes on macOS `/private/tmp`, `< 108` on Linux).
    static SERVE_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    #[cfg(unix)]
    let server_base = PathBuf::from("/tmp");
    #[cfg(not(unix))]
    let server_base = std::env::temp_dir();
    let server_dir = server_base.join(format!(
        "tz29-{}-{}",
        std::process::id(),
        SERVE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&server_dir);
    fs::create_dir_all(&server_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&server_dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let app_dir = scratch.path("app");
    let cache_dir = scratch.path("cache");
    let run_cli = |args: &[&str], use_cache: bool, kg_dir: Option<&str>| -> Outcome {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        cmd.args(args)
            .current_dir(&app_dir)
            .env_remove("TSUZURI_KG")
            .env_remove("TSUZURI_KG_DIR");
        match kg_dir {
            Some(dir) => {
                cmd.arg("--kg").arg("--kg-dir").arg(scratch.path(dir));
            }
            None => {
                if args.first() == Some(&"check") {
                    cmd.arg("--no-kg");
                }
            }
        }
        if use_cache {
            cmd.env("TSUZURI_SERVER_DIR", &server_dir)
                .env("TSUZURI_CACHE_DIR", &cache_dir);
        } else {
            cmd.env("TSUZURI_SERVER_DIR", "")
                .env("TSUZURI_CACHE_DIR", "");
        }
        let out = cmd.output().unwrap();
        Outcome {
            status: out.status.code(),
            stdout: String::from_utf8(out.stdout).unwrap(),
            stderr: String::from_utf8(out.stderr).unwrap(),
        }
    };

    struct ServerGuard {
        child: std::process::Child,
        app_dir: PathBuf,
        server_dir: PathBuf,
        cache_dir: PathBuf,
    }
    impl Drop for ServerGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
                .args(["serve", "--stop", "."])
                .current_dir(&self.app_dir)
                .env("TSUZURI_SERVER_DIR", &self.server_dir)
                .env("TSUZURI_CACHE_DIR", &self.cache_dir)
                .output();
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = fs::remove_dir_all(&self.server_dir);
        }
    }

    let log_file = fs::File::create(scratch.path("server.log")).unwrap();
    let _daemon = ServerGuard {
        child: Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["serve", "."])
            .current_dir(&app_dir)
            .env("TSUZURI_SERVER_DIR", &server_dir)
            .env("TSUZURI_CACHE_DIR", &cache_dir)
            .env_remove("TSUZURI_KG")
            .env_remove("TSUZURI_KG_DIR")
            .stderr(std::process::Stdio::from(log_file))
            .spawn()
            .unwrap(),
        app_dir: app_dir.clone(),
        server_dir: server_dir.clone(),
        cache_dir: cache_dir.clone(),
    };
    let mut ready = false;
    for _ in 0..200 {
        if run_cli(&["serve", "--status", "."], true, None).status == Some(0) {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        ready,
        "serve did not become ready:\n{}",
        fs::read_to_string(scratch.path("server.log")).unwrap_or_default()
    );

    // 1. First `check` inside `serve` runs reduced analysis and stores a reduced `ResidentSnapshot`.
    scratch.write("app/Main.tz", &PLAIN.replace("left: 1", "left: 11"));
    assert_eq!(
        run_cli(&["check", "."], true, None),
        run_cli(&["check", "."], false, None)
    );
    let status_1: serde_json::Value =
        serde_json::from_str(&run_cli(&["serve", "--status", "."], true, None).stdout).unwrap();
    assert_eq!(status_1["served"], 1, "{status_1}");
    assert!(
        status_1["resident_bytes"].as_u64().unwrap() > 0,
        "reduced analysis in serve must retain a ResidentSnapshot: {status_1}"
    );

    // 2. Consecutive monomorphic body edits (including length-changing edits and KG checks) hit
    // the reduced `ResidentSnapshot` with identical output and KG files.
    for (step, lit) in ["12", "12345", "7"].into_iter().enumerate() {
        scratch.write(
            "app/Main.tz",
            &PLAIN.replace("left: 1", &format!("left: {lit}")),
        );
        let plain_kg = format!("srv-plain-{step}");
        let cached_kg = format!("srv-cached-{step}");
        let expected = run_cli(&["check", "."], false, Some(&plain_kg));
        let actual = run_cli(&["check", "."], true, Some(&cached_kg));
        assert_eq!(actual, expected);
        assert_eq!(scratch.graph(&cached_kg), scratch.graph(&plain_kg));
    }

    // 3. Plan-changing edit (calling `Sdk::Extra.reach`) switches `PlanScope` key cleanly.
    scratch.write(
        "app/Main.tz",
        &PLAIN.replace("    0\n", "    Sdk::Extra.reach 2 |> ignore\n    0\n"),
    );
    assert_eq!(
        run_cli(&["check", "."], true, None),
        run_cli(&["check", "."], false, None)
    );
    scratch.write(
        "app/Main.tz",
        &PLAIN.replace("    0\n", "    Sdk::Extra.reach 99 |> ignore\n    0\n"),
    );
    assert_eq!(
        run_cli(&["check", "."], true, None),
        run_cli(&["check", "."], false, None)
    );

    let status_end: serde_json::Value =
        serde_json::from_str(&run_cli(&["serve", "--status", "."], true, None).stdout).unwrap();
    assert!(status_end["served"].as_u64().unwrap() >= 6, "{status_end}");
    assert_eq!(status_end["refused"], 0, "{status_end}");
    drop(_daemon);
}

/// PB36: compiler-shared embedded `std` summary (`<cache>/frontend/std-*.tzs`) skips unreachable
/// `std` bodies across `examples/` and `tests/fixtures/` while preserving byte-identical
/// diagnostics, warnings, and knowledge graphs vs uncached full analysis (S1).
#[test]
fn std_summary_matches_full_check_and_kg_across_examples_and_fixtures() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let scratch = Scratch::new("pb36-examples");
    let projects = [
        "examples/hello",
        "examples/computations",
        "examples/control",
        "examples/currying",
        "examples/functional",
        "examples/io",
        "examples/point",
        "examples/polymorphism",
        "examples/tzroutines",
        "tests/fixtures/gpu_surface",
        "tests/fixtures/gpu_device_forms",
        "tests/fixtures/string_interpolation",
        "tests/fixtures/anonymous_unions",
        "tests/fixtures/array_fsharp",
        "tests/fixtures/hash_map",
        "tests/fixtures/json",
        "tests/fixtures/cbor",
    ];
    let run_project = |dir: &Path, cached: bool, kg_dir: &str| -> (Outcome, Vec<String>) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        command
            .args(["check", "--no-server", "--json"])
            .arg(dir)
            .env("TSUZURI_TIME_PASSES", "1")
            .env("TSUZURI_KG", "1")
            .env("TSUZURI_KG_DIR", scratch.path(kg_dir));
        if cached {
            command.env("TSUZURI_CACHE_DIR", scratch.path("cache"));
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
        (
            Outcome {
                status: output.status.code(),
                stdout: String::from_utf8(output.stdout).unwrap(),
                stderr: rest.concat(),
            },
            phases,
        )
    };
    for relative in projects {
        let dir = repo.join(relative);
        let tag = relative.replace('/', "_");
        let plain_kg = format!("kg-{tag}-plain");
        let cold_kg = format!("kg-{tag}-cold");
        let warm_kg = format!("kg-{tag}-warm");
        let (plain, _) = run_project(&dir, false, &plain_kg);
        assert_eq!(plain.status, Some(0), "{relative}: {}", plain.stderr);
        let (cold, _) = run_project(&dir, true, &cold_kg);
        assert_eq!(cold, plain, "{relative} cold");
        let (warm, warm_phases) = run_project(&dir, true, &warm_kg);
        assert_eq!(warm, plain, "{relative} warm");
        assert!(
            warm_phases.iter().any(|p| p == "std-summary-plan"),
            "{relative}: expected std-summary-plan, got {warm_phases:?}"
        );
        assert_eq!(
            scratch.graph(&warm_kg),
            scratch.graph(&plain_kg),
            "{relative}: KG mismatch between std summary and uncached full check"
        );
    }
    assert!(
        !scratch.std_summaries().is_empty(),
        "expected cached std-*.tzs files"
    );
}

/// PB36 S3 & S1: a corrupted, truncated, empty, or symlinked `std-*.tzs` is a silent miss that
/// falls back cleanly to full analysis and regenerates a valid summary; an error that searches
/// whole-program functions for hints (`Array.len`) also falls back so hints remain identical.
#[test]
fn std_summary_corrupted_or_hint_error_falls_back_silently() {
    let scratch = Scratch::new("pb36-corrupt");
    scratch.write(
        "app/Main.tz",
        "def main :: own unit -> i32 = \\() ->\n    do! IO.puts \"ok\"\n    0\n",
    );
    let (cold, cold_phases) = scratch.run(&["check", ".", "--no-server"], true);
    assert_eq!(cold.status, Some(0), "{}", cold.stderr);
    assert!(
        cold_phases.iter().any(|p| p == "std-summary-record"),
        "{cold_phases:?}"
    );
    let [std_file] = scratch.std_summaries().try_into().unwrap();
    let recorded = fs::read(&std_file).unwrap();
    let mut flipped = recorded.clone();
    let mid = flipped.len() / 2;
    flipped[mid] ^= 0xFF;
    for bytes in [&flipped[..], &recorded[..recorded.len() - 1], &[][..]] {
        fs::write(&std_file, bytes).unwrap();
        let (outcome, phases) = scratch.run(&["check", ".", "--no-server"], true);
        assert_eq!(outcome, cold);
        assert!(
            !phases.iter().any(|p| p == "std-summary-plan"),
            "corrupted std summary must not plan: {phases:?}"
        );
        assert_eq!(fs::read(&std_file).unwrap(), recorded);
    }
    #[cfg(unix)]
    {
        let elsewhere = scratch.path("elsewhere.tzs");
        fs::write(&elsewhere, &recorded).unwrap();
        fs::remove_file(&std_file).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &std_file).unwrap();
        let (outcome, phases) = scratch.run(&["check", ".", "--no-server"], true);
        assert_eq!(outcome, cold);
        assert!(!phases.iter().any(|p| p == "std-summary-plan"));
        assert!(
            fs::symlink_metadata(&std_file)
                .unwrap()
                .file_type()
                .is_file()
        );
    }
    // Hint-searching error (`Array.revv`) falls back to full analysis so the candidate
    // suggestion for elided `Array.rev` matches uncached byte-for-byte.
    scratch.write(
        "app/Main.tz",
        "def main :: own unit -> i32 = \\() ->\n    let _ = Array.revv [1, 2]\n    0\n",
    );
    let (plain_err, _) = scratch.run(&["check", ".", "--no-server", "--json"], false);
    let (cached_err, err_phases) = scratch.run(&["check", ".", "--no-server", "--json"], true);
    assert_eq!(plain_err.status, Some(1));
    assert_eq!(cached_err, plain_err);
    assert!(
        plain_err.stderr.contains("did you mean 'rev'?"),
        "{}",
        plain_err.stderr
    );
    assert!(
        err_phases.iter().any(|p| p == "std-summary-plan"),
        "expected std summary attempt before fallback: {err_phases:?}"
    );
}

/// PB36 S2: directly documenting `std/` or running `test --doc` bypasses the `std` summary and
/// runs full analysis so no `std` declaration or doc-test is skipped.
#[test]
fn std_summary_is_bypassed_for_direct_std_and_doc_tests() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let scratch = Scratch::new("pb36-bypass");
    // Prime the std summary cache first.
    let mut prime = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
    prime
        .args(["check", "--no-server", "--no-kg"])
        .arg(repo.join("examples/hello"))
        .env("TSUZURI_CACHE_DIR", scratch.path("cache"));
    assert!(prime.output().unwrap().status.success());
    assert!(!scratch.std_summaries().is_empty());

    // `tsuzuri doc std` checks all std sources with no user sources -> bypasses std summary.
    let doc_out = scratch.path("std-doc");
    let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["doc"])
        .arg(repo.join("std"))
        .arg("-o")
        .arg(&doc_out)
        .env("TSUZURI_CACHE_DIR", scratch.path("cache"))
        .env("TSUZURI_TIME_PASSES", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("\"name\":\"std-summary-plan\""),
        "doc std must bypass std summary: {stderr}"
    );

    // `tsuzuri test --doc` runs full analysis (`AnalysisReduction::None`) -> bypasses std summary.
    scratch.write(
        "app/DocMod.tz",
        "/// Adds one.\n///\n/// ```tsuzuri run=2\n/// DocMod.inc 1\n/// ```\ndef inc :: i64 -> i64 = \\x -> x + 1\n",
    );
    let (doc_test, doc_phases) = scratch.run(&["test", "--doc", "."], true);
    assert_eq!(doc_test.status, Some(0), "{}", doc_test.stderr);
    assert!(
        !doc_phases.iter().any(|p| p == "std-summary-plan"),
        "test --doc must bypass std summary: {doc_phases:?}"
    );
}

#[test]
fn pb36_std_summary_preserves_list_postfix_optional_index() {
    let scratch = Scratch::new("pb36-postfix-opt-index");
    scratch.write(
        "app/Main.tz",
        concat!(
            "export def opt_index :: i32 -> i32\n",
            "fn opt_index k =\n",
            "    let xs = [|10, 20|]\n",
            "    let a = match 0?@[xs] with\n",
            "        | Maybe.Some v -> v as i32\n",
            "        | Maybe.None -> 0i32\n",
            "    let mut m: HashMap<i64, i64> = HashMap.empty()\n",
            "    let _ = HashMap.insert_mut 1 32 (ref mut m)\n",
            "    let b = match m?[1] with\n",
            "        | Maybe.Some v -> (deref v) as i32\n",
            "        | Maybe.None -> 0i32\n",
            "    a + b + k\n",
            "\n",
            "def main :: unit -> i32\n",
            "fn main _unit =\n",
            "    do! IO.puts (str (opt_index 0))\n",
            "    0\n",
        ),
    );
    // Cold run builds the shared std summary; warm run exercises std-summary-reduced and must keep
    // both `List.try_item` (for `0?@[xs]`) and `HashMap.__try_at` (for `m?[1]`) with byte-identical
    // wasm32 and native build artifacts (PR49).
    let (cold, _) = scratch.run(&["check", "--no-server", "."], true);
    assert_eq!(cold.status, Some(0), "cold check failed: {}", cold.stderr);
    let (warm, warm_phases) = scratch.run(&["check", "--no-server", "."], true);
    assert_eq!(warm.status, Some(0), "warm check failed: {}", warm.stderr);
    assert!(
        warm_phases.iter().any(|p| p == "std-summary-reduced"),
        "expected warm check to use std-summary-reduced: {warm_phases:?}"
    );
    let app_dir = scratch.path("app");
    assert_std_summary_build_equivalence(
        "pb36-postfix-opt-index-wasm",
        &app_dir,
        &["--target", "wasm32", "-O0"],
        "opt_index.wasm",
        false,
        |_| {},
    );
    let exe_name = if cfg!(windows) {
        "opt_index.exe"
    } else {
        "opt_index"
    };
    assert_std_summary_build_equivalence(
        "pb36-postfix-opt-index-native",
        &app_dir,
        &["-O0"],
        exe_name,
        true,
        |_| {},
    );
}

/// Clears volatile linker-stamped fields (Mach-O `LC_UUID` / `LC_CODE_SIGNATURE`, PE COFF
/// `TimeDateStamp` and export/debug directory timestamps) from a native executable copy,
/// mirroring `benchmarks/metrics.mjs::artifactFingerprint`.
fn normalize_native_artifact(raw: &[u8]) -> Vec<u8> {
    let read_u16 = |buf: &[u8], off: usize| -> u16 {
        u16::from_le_bytes(buf[off..off + 2].try_into().unwrap())
    };
    let read_u32 = |buf: &[u8], off: usize| -> u32 {
        u32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
    };
    let mut bytes = raw.to_vec();
    if bytes.len() >= 32 && read_u32(&bytes, 0) == 0xfeed_facf && read_u32(&bytes, 12) == 2 {
        let commands = read_u32(&bytes, 16) as usize;
        let end = 32usize
            .checked_add(read_u32(&bytes, 20) as usize)
            .expect("Mach-O load commands end overflow");
        assert!(
            commands <= 4096 && end <= bytes.len(),
            "invalid Mach-O load commands"
        );
        let mut offset = 32usize;
        for _ in 0..commands {
            assert!(offset + 8 <= end, "truncated Mach-O load command");
            let command = read_u32(&bytes, offset);
            let size = read_u32(&bytes, offset + 4) as usize;
            assert!(
                size >= 8 && offset.checked_add(size).is_some_and(|e| e <= end),
                "invalid Mach-O load command size"
            );
            if command == 0x1b {
                assert_eq!(size, 24, "invalid LC_UUID");
                bytes[offset + 8..offset + size].fill(0);
            } else if command == 0x1d {
                assert_eq!(size, 16, "invalid LC_CODE_SIGNATURE");
                let start = read_u32(&bytes, offset + 8) as usize;
                let length = read_u32(&bytes, offset + 12) as usize;
                assert!(
                    start >= end && start.checked_add(length).is_some_and(|e| e <= bytes.len()),
                    "invalid Mach-O code signature"
                );
                bytes[start..start + length].fill(0);
            }
            offset += size;
        }
        assert_eq!(offset, end, "inconsistent Mach-O load commands");
    } else if bytes.len() >= 64 && read_u16(&bytes, 0) == 0x5a4d {
        let pe = read_u32(&bytes, 0x3c) as usize;
        if pe >= 64
            && pe.checked_add(24).is_some_and(|e| e <= bytes.len())
            && read_u32(&bytes, pe) == 0x0000_4550
        {
            let sections = read_u16(&bytes, pe + 6) as usize;
            let opt_size = read_u16(&bytes, pe + 20) as usize;
            let opt_offset = pe + 24;
            let sec_offset = opt_offset + opt_size;
            assert!(
                sections > 0
                    && sec_offset
                        .checked_add(sections * 40)
                        .is_some_and(|e| e <= bytes.len()),
                "invalid PE section headers"
            );
            // Zero PE COFF TimeDateStamp.
            bytes[pe + 8..pe + 12].fill(0);
            let rva_to_offset = |buf: &[u8], rva: u32, size: u32| -> Option<usize> {
                for i in 0..sections {
                    let sh = sec_offset + i * 40;
                    let vsize = read_u32(buf, sh + 8);
                    let vaddr = read_u32(buf, sh + 12);
                    let raw_size = read_u32(buf, sh + 16);
                    let raw_ptr = read_u32(buf, sh + 20);
                    let span = if vsize > 0 {
                        vsize.min(raw_size)
                    } else {
                        raw_size
                    };
                    if rva >= vaddr
                        && rva
                            .checked_add(size)
                            .is_some_and(|end| end <= vaddr.saturating_add(span))
                    {
                        let off = (raw_ptr as usize).checked_add((rva - vaddr) as usize)?;
                        if off.checked_add(size as usize)? <= buf.len() {
                            return Some(off);
                        }
                    }
                }
                None
            };
            let magic = if opt_size >= 2 {
                read_u16(&bytes, opt_offset)
            } else {
                0
            };
            let dd_base = match magic {
                0x20b => 112usize,
                0x10b => 96usize,
                _ => 0usize,
            };
            if dd_base > 0 && opt_size >= dd_base {
                let num_rva = read_u32(&bytes, opt_offset + dd_base - 4) as usize;
                assert!(
                    dd_base
                        .checked_add(num_rva * 8)
                        .is_some_and(|e| e <= opt_size),
                    "invalid PE data directories"
                );
                if num_rva > 0 {
                    let exp_rva = read_u32(&bytes, opt_offset + dd_base);
                    let exp_size = read_u32(&bytes, opt_offset + dd_base + 4);
                    if exp_rva > 0
                        && exp_size >= 40
                        && let Some(exp_off) = rva_to_offset(&bytes, exp_rva, 40)
                    {
                        bytes[exp_off + 4..exp_off + 8].fill(0);
                    }
                }
                if num_rva > 6 {
                    let dbg_rva = read_u32(&bytes, opt_offset + dd_base + 48);
                    let dbg_size = read_u32(&bytes, opt_offset + dd_base + 52);
                    if dbg_rva > 0 && dbg_size > 0 {
                        assert_eq!(dbg_size % 28, 0, "invalid PE debug directory size");
                        let dbg_off = rva_to_offset(&bytes, dbg_rva, dbg_size)
                            .expect("invalid PE debug directory RVA");
                        for off in (0..dbg_size as usize).step_by(28) {
                            bytes[dbg_off + off + 4..dbg_off + off + 8].fill(0);
                        }
                    }
                }
            }
        }
    }
    bytes
}

/// PR49: builds `project_dir` under three cache states — uncached (`TSUZURI_CACHE_DIR=""`), cold
/// (empty cache recording `std-*.tzs`), and warm (cache populated only by `tsuzuri check`, so the
/// build misses the artifact cache and runs `std-summary-reduced`) — and asserts byte-identical
/// artifacts (raw bytes for `.wasm`; normalized native executables with volatile linker timestamps
/// and Mach-O UUID/signature cleared), plus `check_artifact` on the produced bytes and matching
/// execution output when running a native executable.
fn assert_std_summary_build_equivalence(
    scratch_name: &str,
    project_dir: &Path,
    extra_build_args: &[&str],
    output_filename: &str,
    run_native: bool,
    check_artifact: impl Fn(&[u8]),
) {
    let scratch = Scratch::new(scratch_name);
    let run_cli = |args: &[&str], cache_dir: Option<&Path>| -> (Outcome, Vec<String>) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        command
            .args(args)
            .env("TSUZURI_TIME_PASSES", "1")
            .env("TSUZURI_CODEGEN_UNITS", "single")
            .env("TSUZURI_KG", "0");
        match cache_dir {
            Some(dir) => {
                command.env("TSUZURI_CACHE_DIR", dir);
            }
            None => {
                command.env("TSUZURI_CACHE_DIR", "");
            }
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
        (
            Outcome {
                status: output.status.code(),
                stdout: String::from_utf8(output.stdout).unwrap(),
                stderr: rest.concat(),
            },
            phases,
        )
    };

    let dir_uncached = scratch.path("out-uncached");
    let dir_cold = scratch.path("out-cold");
    let dir_warm = scratch.path("out-warm");
    for d in [&dir_uncached, &dir_cold, &dir_warm] {
        fs::create_dir_all(d).unwrap();
    }
    let out_uncached = dir_uncached.join(output_filename);
    let out_cold = dir_cold.join(output_filename);
    let out_warm = dir_warm.join(output_filename);
    let cache_cold = scratch.path("cache-cold");
    let cache_warm = scratch.path("cache-warm");

    let build_with = |out: &Path, cache_dir: Option<&Path>| -> (Outcome, Vec<String>) {
        let mut args = vec!["build", "--no-server"];
        args.push(project_dir.to_str().unwrap());
        args.extend_from_slice(extra_build_args);
        args.push("-o");
        args.push(out.to_str().unwrap());
        run_cli(&args, cache_dir)
    };

    // (a) Uncached full build.
    let (uncached_res, _) = build_with(&out_uncached, None);
    assert_eq!(
        uncached_res.status,
        Some(0),
        "uncached build failed: {}",
        uncached_res.stderr
    );

    // (b) Cold cache build: full analysis records std-*.tzs.
    let (cold_res, cold_phases) = build_with(&out_cold, Some(&cache_cold));
    assert_eq!(
        cold_res.status,
        Some(0),
        "cold build failed: {}",
        cold_res.stderr
    );
    assert!(
        cold_phases.iter().any(|p| p == "std-summary-record"),
        "cold build must record std summary, got phases: {cold_phases:?}"
    );

    // (c) Warm std-summary build: `check` writes only `std-*.tzs` (no artifact entry), so the
    // first build on `cache_warm` runs reduced analysis and accepts it (`std-summary-reduced`).
    let (prime_res, prime_phases) = run_cli(
        &["check", "--no-server", project_dir.to_str().unwrap()],
        Some(&cache_warm),
    );
    assert_eq!(
        prime_res.status,
        Some(0),
        "warm check priming failed: {}",
        prime_res.stderr
    );
    assert!(
        prime_phases.iter().any(|p| p == "std-summary-record"),
        "priming check must record std summary, got phases: {prime_phases:?}"
    );
    let (warm_res, warm_phases) = build_with(&out_warm, Some(&cache_warm));
    assert_eq!(
        warm_res.status,
        Some(0),
        "warm build failed: {}",
        warm_res.stderr
    );
    assert!(
        warm_phases.iter().any(|p| p == "std-summary-plan"),
        "warm build must plan std summary, got phases: {warm_phases:?}"
    );
    assert!(
        warm_phases.iter().any(|p| p == "std-summary-reduced"),
        "warm build must accept reduced std analysis, got phases: {warm_phases:?}"
    );
    assert!(
        !warm_phases.iter().any(|p| p == "std-summary-record"),
        "warm build must not fall back to recording std summary, got phases: {warm_phases:?}"
    );

    let bytes_uncached = fs::read(&out_uncached).unwrap();
    let bytes_cold = fs::read(&out_cold).unwrap();
    let bytes_warm = fs::read(&out_warm).unwrap();
    check_artifact(&bytes_uncached);
    check_artifact(&bytes_cold);
    check_artifact(&bytes_warm);
    let (cmp_uncached, cmp_cold, cmp_warm) = if run_native {
        (
            normalize_native_artifact(&bytes_uncached),
            normalize_native_artifact(&bytes_cold),
            normalize_native_artifact(&bytes_warm),
        )
    } else {
        (bytes_uncached, bytes_cold, bytes_warm)
    };
    assert_eq!(
        cmp_cold,
        cmp_uncached,
        "cold artifact differs from uncached artifact ({} vs {} bytes)",
        cmp_cold.len(),
        cmp_uncached.len()
    );
    assert_eq!(
        cmp_warm,
        cmp_uncached,
        "warm std-summary artifact differs from uncached artifact ({} vs {} bytes)",
        cmp_warm.len(),
        cmp_uncached.len()
    );

    if run_native {
        let exec = |path: &Path| {
            let out = Command::new(path).output().unwrap();
            (
                out.status.code(),
                String::from_utf8(out.stdout).unwrap(),
                String::from_utf8(out.stderr).unwrap(),
            )
        };
        let r_uncached = exec(&out_uncached);
        let r_cold = exec(&out_cold);
        let r_warm = exec(&out_warm);
        assert_eq!(r_uncached.0, Some(0), "uncached run failed: {r_uncached:?}");
        assert_eq!(r_cold, r_uncached, "cold run differs from uncached");
        assert_eq!(r_warm, r_uncached, "warm run differs from uncached");
    }
}

#[test]
fn pr49_std_summary_build_equivalence_preserves_gpu_device_forms() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixture = repo.join("tests/fixtures/gpu_device_forms");
    let has_run_matmul = |bytes: &[u8]| {
        assert!(
            bytes
                .windows(b"run_matmul".len())
                .any(|w| w == b"run_matmul"),
            "expected tsuzuri_gpu.run_matmul import in wasm artifact ({} bytes)",
            bytes.len()
        );
    };
    assert_std_summary_build_equivalence(
        "pr49-gpu-wasm-o0",
        &fixture,
        &["--target", "wasm32", "--wasm-feature", "webgpu", "-O0"],
        "gpu.wasm",
        false,
        has_run_matmul,
    );
    assert_std_summary_build_equivalence(
        "pr49-gpu-wasm-o3",
        &fixture,
        &["--target", "wasm32", "--wasm-feature", "webgpu", "-O3"],
        "gpu.wasm",
        false,
        has_run_matmul,
    );
    let exe_name = if cfg!(windows) { "gpu.exe" } else { "gpu" };
    assert_std_summary_build_equivalence(
        "pr49-gpu-native-o0",
        &fixture,
        &["-O0"],
        exe_name,
        true,
        |_| {},
    );
}

#[test]
fn pr49_std_summary_retargets_gpu_ops_without_spelling_request() {
    // Regression: when user code constructs a non-CPU backend (e.g. `Gpu.WebGpu`) and calls
    // `Gpu.matmul` through a helper taking `Maybe<Gpu.Device>` without spelling `Gpu.request`,
    // warm `std-summary-reduced` elides `Gpu.request`; `retarget_calls` must still retarget
    // `Gpu.matmul` -> `Gpu.matmul_on` so warm output stays byte-identical to uncached output.
    let scratch = Scratch::new("pr49-gpu-no-request");
    scratch.write(
        "app/Main.tz",
        concat!(
            "def tag_backend :: Gpu.Backend -> i32\n",
            "fn tag_backend b =\n",
            "    match b with\n",
            "    | Gpu.WebGpu -> 1\n",
            "    | _ -> 0\n",
            "\n",
            "def run_with_device :: ref Gpu.Device -> i32\n",
            "fn run_with_device dev =\n",
            "    let a = Gpu.from_array dev (ref [1, 2, 3, 4])\n",
            "    let b = Gpu.from_array dev (ref [5, 6, 7, 8])\n",
            "    let p = Gpu.to_array (Gpu.matmul dev 2 2 2 (ref a) (ref b))\n",
            "    p[0] + p[3]\n",
            "\n",
            "def maybe_run :: Maybe<Gpu.Device> -> i32\n",
            "fn maybe_run opt =\n",
            "    match opt with\n",
            "    | Maybe.Some dev -> run_with_device (ref dev)\n",
            "    | Maybe.None -> 0\n",
            "\n",
            "export def entry :: i32 -> i32\n",
            "fn entry z =\n",
            "    let none: Maybe<Gpu.Device> = Maybe.None\n",
            "    tag_backend Gpu.WebGpu + maybe_run none + z\n",
        ),
    );
    let app_dir = scratch.path("app");
    assert_std_summary_build_equivalence(
        "pr49-gpu-no-request-wasm-o0",
        &app_dir,
        &["--target", "wasm32", "--wasm-feature", "webgpu", "-O0"],
        "gpu_no_request.wasm",
        false,
        |bytes| {
            assert!(
                bytes
                    .windows(b"run_matmul".len())
                    .any(|w| w == b"run_matmul"),
                "expected tsuzuri_gpu.run_matmul import even without Gpu.request ({} bytes)",
                bytes.len()
            );
        },
    );
}

#[test]
fn pb36_std_summary_preserves_edition_2027_borrowing_api_redirects() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let scratch = Scratch::new("pb36-borrowing-apis");
    for fixture in ["tests/fixtures/conventions", "tests/fixtures/parallel"] {
        let dir = repo.join(fixture);
        // Cold run populates `std-*.tzs`, warm run exercises `std-summary-plan`; both must agree
        // and keep `Array.mapr`/`List.mapr`/`Array.foldr`/`List.foldr_back`/`Array.iterr`/etc.
        let cold = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["check", "--no-server"])
            .arg(&dir)
            .env("TSUZURI_CACHE_DIR", scratch.path("cache"))
            .output()
            .unwrap();
        assert!(
            cold.status.success(),
            "cold {fixture}: {}",
            String::from_utf8_lossy(&cold.stderr)
        );
        let warm = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(["check", "--no-server"])
            .arg(&dir)
            .env("TSUZURI_CACHE_DIR", scratch.path("cache"))
            .env("TSUZURI_TIME_PASSES", "1")
            .output()
            .unwrap();
        let warm_stderr = String::from_utf8_lossy(&warm.stderr);
        assert!(warm.status.success(), "warm {fixture}: {warm_stderr}");
        assert!(
            warm_stderr.contains("\"name\":\"std-summary-plan\""),
            "expected std-summary-plan on warm {fixture}: {warm_stderr}"
        );
    }
}

/// The name of the caches of a `--target` value (`TargetProfile::cache_key`); `None` is the
/// machine that runs the test.
fn target_key(target: Option<&str>) -> &'static str {
    use tsuzuri::target::{TargetProfile, parse_target};
    match target {
        None => TargetProfile::host().cache_key(),
        Some(name) => {
            let (target, triple) = parse_target(name).unwrap();
            TargetProfile::from_target(target, triple).cache_key()
        }
    }
}

/// The files of the frontend cache whose names start with `prefix`.
fn frontend_files(scratch: &Scratch, prefix: &str) -> usize {
    fs::read_dir(scratch.path("cache/frontend"))
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(prefix)
        })
        .count()
}

/// `check . --target <target>` without the cache and with it: the same result, and the
/// analysis that the cached command ran.
#[track_caller]
fn check_for(scratch: &Scratch, target: Option<&str>) -> (Outcome, Ran) {
    match target {
        None => scratch.same(&["check", "."]),
        Some(target) => scratch.same(&["check", ".", "--target", target]),
    }
}

const SOURCES: &str = "\n[sources]\nmacos = [\"Mac\"]\nwindows = [\"Win\"]\n";
const MAC: &str = "aarch64-apple-darwin";
const WINDOWS: &str = "x86_64-pc-windows-msvc";

/// The module `Platform::Os` of a package for one operating system: `name` is an `i64` or a
/// `string`, so its uses check for the target that has the directory and for no other.
fn os_module(namespace: &str, text: bool) -> String {
    let (ty, value) = if text {
        ("string", "\"text\"")
    } else {
        ("i64", "1")
    };
    format!(
        "namespace {namespace}::Platform\n\ndef name :: {ty}\nfn name = {value}\n\ndef spare :: i64 -> i64 = \\x -> x\n"
    )
}

/// A use of `<namespace>::Platform::Os.name` as an `i64` or as a `string`.
fn os_use(namespace: &str, text: bool) -> String {
    let ty = if text { "string" } else { "i64" };
    format!("def id :: {ty}\nfn id = {namespace}::Platform::Os.name()\n")
}

/// E31: a project whose packages list no directory for a target has the same sources for every
/// target, and its targets share one summary and one manifest, as before.
#[test]
fn targets_share_the_summary_of_a_project_without_target_directories() {
    let scratch = project("targets-shared");
    // `excludes` leaves the same directory out for every target.
    scratch.files(&[
        (
            "sdk/Tsuzuri.toml",
            &format!("{SDK}\n[sources]\nexcludes = [\"docs\"]\n"),
        ),
        ("sdk/docs/Broken.tz", "not a source (((\n"),
    ]);
    for (target, expected) in [
        (None, Ran::Full),
        (None, Ran::Reduced),
        (Some(MAC), Ran::Reduced),
        (Some("wasm32"), Ran::Reduced),
        (Some(WINDOWS), Ran::Reduced),
        (Some("native"), Ran::Reduced),
    ] {
        let (outcome, ran) = check_for(&scratch, target);
        assert_eq!(outcome.status, Some(0), "{target:?}: {}", outcome.stderr);
        assert_eq!(ran, expected, "{target:?}");
    }
    assert_eq!(scratch.summaries().len(), 1);
    assert_eq!(frontend_files(&scratch, "m-"), 1);
    assert_eq!(frontend_files(&scratch, "p-"), 1);
}

/// E31: where a package lists a directory for a target, the summary and the manifest of the
/// project are kept for each target that it is checked for, and the parses of its sources once.
/// A target finds what it recorded itself, whatever the targets that were checked in between,
/// and nothing of another target.
#[test]
fn each_target_keeps_its_summary_and_the_targets_share_the_parses() {
    let scratch = project("targets");
    let os = "\n[sources]\nmacos = [\"MacOS\"]\nwindows = [\"Windows\"]\n";
    scratch.files(&[
        ("app/Tsuzuri.toml", &format!("{APP}{SOURCES}")),
        ("app/Mac/Use.tz", &os_use("Sdk", false)),
        ("app/Win/Use.tz", &os_use("Sdk", true)),
        ("sdk/Tsuzuri.toml", &format!("{SDK}{os}")),
        ("sdk/MacOS/Os.tz", &os_module("Sdk", false)),
        ("sdk/Windows/Os.tz", &os_module("Sdk", true)),
    ]);
    let mut recorded = std::collections::BTreeSet::new();
    for target in [
        None,
        None,
        Some(MAC),
        Some(WINDOWS),
        Some(MAC),
        Some("native"),
        Some(WINDOWS),
        Some("x86_64-unknown-linux-gnu"),
        Some("aarch64-unknown-linux-musl"),
        Some("wasm32"),
        None,
        Some("wasm32"),
        Some("x86_64-unknown-linux-musl"),
    ] {
        let (outcome, ran) = check_for(&scratch, target);
        assert_eq!(outcome.status, Some(0), "{target:?}: {}", outcome.stderr);
        // The first check of a target records, and every later one finds the record: also
        // the one without `--target`, which is the target of this machine.
        let expected = if recorded.insert(target_key(target)) {
            Ran::Full
        } else {
            Ran::Reduced
        };
        assert_eq!(ran, expected, "{target:?}");
    }
    // One summary and one manifest for each target, and one pack of parses for all.
    assert_eq!(scratch.summaries().len(), recorded.len());
    assert_eq!(frontend_files(&scratch, "m-"), recorded.len());
    assert_eq!(frontend_files(&scratch, "p-"), 1);
    // A change in the directory of one operating system is seen by its target, and the record
    // of the other target still stands.
    scratch.write("sdk/Windows/Os.tz", &os_module("Sdk", false));
    let (outcome, _) = check_for(&scratch, Some(WINDOWS));
    assert_eq!(outcome.status, Some(1), "{}", outcome.stderr);
    assert!(
        outcome.stderr.contains("error[E1003]")
            && outcome
                .stderr
                .contains(&format!("Win{}Use.tz", std::path::MAIN_SEPARATOR)),
        "{}",
        outcome.stderr
    );
    let (outcome, ran) = check_for(&scratch, Some(MAC));
    assert_eq!((outcome.status, ran), (Some(0), Ran::Reduced));
    scratch.write("sdk/Windows/Os.tz", &os_module("Sdk", true));
    let (outcome, _) = check_for(&scratch, Some(WINDOWS));
    assert_eq!(outcome.status, Some(0), "{}", outcome.stderr);
}

/// E31 with E30: two versions of one package, each with a `[sources]` of its own, under two
/// libraries with theirs. Every instance takes the directories of the target of the check: the
/// types of `Platform::Os.name` are crossed between the versions and between the operating
/// systems, so a directory of another instance or of another target does not check. Such a graph
/// has no reduced analysis, and the checks of two targets do not answer for each other.
#[test]
fn package_instances_select_their_own_sources_for_each_target() {
    let scratch = Scratch::new("target-instances");
    let os = "\n[sources]\nmacos = [\"MacOS\"]\nwindows = [\"Windows\"]\n";
    let package = |name: &str, version: &str, dependencies: &str, sources: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"{version}\"\n{sources}\n[dependencies]\n{dependencies}"
        )
    };
    let unit = "def one :: i64\nfn one = 1\n";
    let common_one = package("common", "1.2.0", "", os);
    let common_two = package("common", "2.0.0", "", os);
    let lib_a = package(
        "lib-a",
        "1.0.0",
        "common = { path = \"../common1\" }\n",
        SOURCES,
    );
    let lib_b = package(
        "lib-b",
        "1.0.0",
        "common = { path = \"../common2\" }\n",
        SOURCES,
    );
    let app = package(
        "app",
        "0.1.0",
        "lib-a = { path = \"../liba\" }\nlib-b = { path = \"../libb\" }\n",
        "",
    );
    scratch.files(&[
        ("common1/Tsuzuri.toml", &common_one),
        ("common1/Value.tz", unit),
        // 1.x: an `i64` on macOS and a `string` on Windows.
        ("common1/MacOS/Os.tz", &os_module("Common", false)),
        ("common1/Windows/Os.tz", &os_module("Common", true)),
        ("common2/Tsuzuri.toml", &common_two),
        ("common2/Value.tz", unit),
        // 2.x: the other way round.
        ("common2/MacOS/Os.tz", &os_module("Common", true)),
        ("common2/Windows/Os.tz", &os_module("Common", false)),
        ("liba/Tsuzuri.toml", &lib_a),
        ("liba/Value.tz", unit),
        ("liba/Mac/Use.tz", &os_use("Common", false)),
        ("liba/Win/Use.tz", &os_use("Common", true)),
        ("libb/Tsuzuri.toml", &lib_b),
        ("libb/Value.tz", unit),
        ("libb/Mac/Use.tz", &os_use("Common", true)),
        ("libb/Win/Use.tz", &os_use("Common", false)),
        ("app/Tsuzuri.toml", &app),
        (
            "app/Main.tz",
            "def main :: unit -> i32 = \\() -> (LibA::Value.one() + LibB::Value.one()) as i32\n",
        ),
    ]);
    let passes = |target: Option<&str>| {
        let (outcome, ran) = check_for(&scratch, target);
        assert_eq!(outcome.status, Some(0), "{target:?}: {}", outcome.stderr);
        assert_eq!(ran, Ran::Full, "{target:?}");
    };
    for target in [
        Some(MAC),
        Some(WINDOWS),
        Some(MAC),
        Some(WINDOWS),
        Some("x86_64-unknown-linux-gnu"),
        Some("wasm32"),
        None,
    ] {
        passes(target);
    }
    assert!(scratch.summaries().is_empty());
    // The Windows directory of 2.x alone: the check for Windows sees the change, in the library
    // above 2.x, and the check for macOS does not.
    scratch.write("common2/Windows/Os.tz", &os_module("Common", true));
    let (outcome, _) = check_for(&scratch, Some(WINDOWS));
    assert_eq!(outcome.status, Some(1), "{}", outcome.stderr);
    let used = format!("libb{0}Win{0}Use.tz", std::path::MAIN_SEPARATOR);
    assert!(
        outcome.stderr.contains("error[E1003]") && outcome.stderr.contains(&used),
        "{}",
        outcome.stderr
    );
    assert!(!outcome.stderr.contains("liba"), "{}", outcome.stderr);
    passes(Some(MAC));
    scratch.write("common2/Windows/Os.tz", &os_module("Common", false));
    passes(Some(WINDOWS));
    // The macOS directory of 1.x alone.
    scratch.write("common1/MacOS/Os.tz", &os_module("Common", true));
    let (outcome, _) = check_for(&scratch, Some(MAC));
    assert_eq!(outcome.status, Some(1), "{}", outcome.stderr);
    let used = format!("liba{0}Mac{0}Use.tz", std::path::MAIN_SEPARATOR);
    assert!(
        outcome.stderr.contains("error[E1003]") && outcome.stderr.contains(&used),
        "{}",
        outcome.stderr
    );
    passes(Some(WINDOWS));
}

/// A module whose `name` is an `i64` on macOS and a `string` on Windows (or the other way round
/// with `text_on_mac`), by `@cfg` (E32).
fn cfg_module(text_on_mac: bool) -> String {
    let (mac, windows) = if text_on_mac {
        ("string = \"text\"", "i64 = 1")
    } else {
        ("i64 = 1", "string = \"text\"")
    };
    format!(
        "@cfg(os = \"macos\")\ndef name :: {mac}\n@cfg(os = \"windows\")\ndef name :: {windows}\n\ndef spare :: i64 -> i64 = \\x -> x\n"
    )
}

/// A use of `<module>.name` that checks where `cfg_module(text_on_mac)` is the module.
fn cfg_use(module: &str, text_on_mac: bool) -> String {
    let (mac, windows) = if text_on_mac {
        ("string", "i64")
    } else {
        ("i64", "string")
    };
    format!(
        "@cfg(os = \"macos\")\ndef id :: {mac} = {module}.name()\n@cfg(os = \"windows\")\ndef id :: {windows} = {module}.name()\n"
    )
}

/// E32: where a source has a declaration under `@cfg`, the summary and the manifest of the
/// project are kept for each target, as for a directory of a target (E31), and the parses of its
/// sources once: the declarations that a target analyzes are its own.
#[test]
fn each_target_keeps_its_summary_where_a_package_uses_cfg() {
    let scratch = project("targets-cfg");
    scratch.files(&[
        ("sdk/Os.tz", &cfg_module(false)),
        ("app/Use.tz", &cfg_use("Sdk::Os", false)),
    ]);
    let mut recorded = std::collections::BTreeSet::new();
    for target in [
        None,
        Some(MAC),
        Some(WINDOWS),
        Some(MAC),
        Some(WINDOWS),
        Some("x86_64-unknown-linux-gnu"),
        None,
    ] {
        let (outcome, ran) = check_for(&scratch, target);
        assert_eq!(outcome.status, Some(0), "{target:?}: {}", outcome.stderr);
        let expected = if recorded.insert(target_key(target)) {
            Ran::Full
        } else {
            Ran::Reduced
        };
        assert_eq!(ran, expected, "{target:?}");
    }
    assert_eq!(scratch.summaries().len(), recorded.len());
    assert_eq!(frontend_files(&scratch, "m-"), recorded.len());
    assert_eq!(frontend_files(&scratch, "p-"), 1);
    // The declaration of Windows alone changes: the check for Windows sees it, and the check for
    // macOS still passes.
    scratch.write(
        "sdk/Os.tz",
        &cfg_module(false).replace("string = \"text\"", "i64 = 2"),
    );
    let (outcome, _) = check_for(&scratch, Some(WINDOWS));
    assert_eq!(outcome.status, Some(1), "{}", outcome.stderr);
    assert!(
        outcome.stderr.contains("error[E1003]") && outcome.stderr.contains("Use.tz"),
        "{}",
        outcome.stderr
    );
    let (outcome, _) = check_for(&scratch, Some(MAC));
    assert_eq!(outcome.status, Some(0), "{}", outcome.stderr);
}

/// E32 with E30 and E31 (PW05): two versions of one package, each with a `[sources]` and a
/// declaration under `@cfg` of its own, under two libraries with theirs. The types are crossed
/// between the versions and between the operating systems, so the declarations of another
/// version or another target do not check. The checks of two targets keep their manifests apart
/// and do not answer for each other.
#[test]
fn package_instances_filter_their_cfg_declarations_for_each_target() {
    let scratch = Scratch::new("target-instances-cfg");
    let os = "\n[sources]\nmacos = [\"MacOS\"]\nwindows = [\"Windows\"]\n";
    let package = |name: &str, version: &str, dependencies: &str, sources: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"{version}\"\n{sources}\n[dependencies]\n{dependencies}"
        )
    };
    let unit = "def one :: i64\nfn one = 1\n";
    let common_one = package("common", "1.2.0", "", os);
    let common_two = package("common", "2.0.0", "", os);
    let lib_a = package(
        "lib-a",
        "1.0.0",
        "common = { path = \"../common1\" }\n",
        SOURCES,
    );
    let lib_b = package(
        "lib-b",
        "1.0.0",
        "common = { path = \"../common2\" }\n",
        SOURCES,
    );
    let app = package(
        "app",
        "0.1.0",
        "lib-a = { path = \"../liba\" }\nlib-b = { path = \"../libb\" }\n",
        "",
    );
    scratch.files(&[
        ("common1/Tsuzuri.toml", &common_one),
        ("common1/Value.tz", unit),
        // 1.x: an `i64` on macOS and a `string` on Windows, in a directory of each operating
        // system and under `@cfg`.
        ("common1/MacOS/Os.tz", &os_module("Common", false)),
        ("common1/Windows/Os.tz", &os_module("Common", true)),
        ("common1/Width.tz", &cfg_module(false)),
        ("common2/Tsuzuri.toml", &common_two),
        ("common2/Value.tz", unit),
        // 2.x: the other way round.
        ("common2/MacOS/Os.tz", &os_module("Common", true)),
        ("common2/Windows/Os.tz", &os_module("Common", false)),
        ("common2/Width.tz", &cfg_module(true)),
        ("liba/Tsuzuri.toml", &lib_a),
        ("liba/Value.tz", unit),
        ("liba/Mac/Use.tz", &os_use("Common", false)),
        ("liba/Win/Use.tz", &os_use("Common", true)),
        ("liba/Wide.tz", &cfg_use("Common::Width", false)),
        ("libb/Tsuzuri.toml", &lib_b),
        ("libb/Value.tz", unit),
        ("libb/Mac/Use.tz", &os_use("Common", true)),
        ("libb/Win/Use.tz", &os_use("Common", false)),
        ("libb/Wide.tz", &cfg_use("Common::Width", true)),
        ("app/Tsuzuri.toml", &app),
        (
            "app/Main.tz",
            "def main :: unit -> i32 = \\() -> (LibA::Value.one() + LibB::Value.one()) as i32\n",
        ),
    ]);
    let passes = |target: Option<&str>| {
        let (outcome, ran) = check_for(&scratch, target);
        assert_eq!(outcome.status, Some(0), "{target:?}: {}", outcome.stderr);
        assert_eq!(ran, Ran::Full, "{target:?}");
    };
    for target in [
        Some(MAC),
        Some(WINDOWS),
        Some(MAC),
        Some(WINDOWS),
        Some("x86_64-unknown-linux-gnu"),
        Some("wasm32"),
    ] {
        passes(target);
    }
    // A manifest for each target, and one pack of parses for all.
    assert!(scratch.summaries().is_empty());
    assert_eq!(frontend_files(&scratch, "m-"), 4);
    assert_eq!(frontend_files(&scratch, "p-"), 1);
    // The declaration of Windows in 2.x alone: the check for Windows sees the change, in the
    // library above 2.x, and the check for macOS does not.
    scratch.write(
        "common2/Width.tz",
        &cfg_module(true).replace("i64 = 1", "string = \"wide\""),
    );
    let (outcome, _) = check_for(&scratch, Some(WINDOWS));
    assert_eq!(outcome.status, Some(1), "{}", outcome.stderr);
    let used = format!("libb{}Wide.tz", std::path::MAIN_SEPARATOR);
    assert!(
        outcome.stderr.contains("error[E1003]") && outcome.stderr.contains(&used),
        "{}",
        outcome.stderr
    );
    assert!(!outcome.stderr.contains("liba"), "{}", outcome.stderr);
    passes(Some(MAC));
    scratch.write("common2/Width.tz", &cfg_module(true));
    passes(Some(WINDOWS));
    // The declaration of macOS in 1.x alone.
    scratch.write(
        "common1/Width.tz",
        &cfg_module(false).replace("i64 = 1", "string = \"wide\""),
    );
    let (outcome, _) = check_for(&scratch, Some(MAC));
    assert_eq!(outcome.status, Some(1), "{}", outcome.stderr);
    let used = format!("liba{}Wide.tz", std::path::MAIN_SEPARATOR);
    assert!(
        outcome.stderr.contains("error[E1003]") && outcome.stderr.contains(&used),
        "{}",
        outcome.stderr
    );
    passes(Some(WINDOWS));
}
