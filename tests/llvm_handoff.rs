use crate::common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use tsuzuri::{analyze, llvm, trap::TrapSource};

const SOURCE: &str = "\
def used :: i64 -> i64 = \\x -> x + 1

def unused :: i64 -> i64 = \\x -> x * 3

export def exported :: i64 -> i64 = \\x -> x - 1

used 41
";

fn options(entry: llvm::Entry) -> llvm::EmitOptions {
    llvm::EmitOptions {
        entry,
        wasm: false,
        wasm_simd128: false,
        debug_output: false,
        runtime_objects: false,
        allocator: llvm::Allocator::System,
        f16: llvm::F16Path::Soft,
    }
}

fn sources(text: &str) -> Vec<TrapSource<'_>> {
    std::iter::once(TrapSource {
        path: "Main.tz",
        text,
    })
    .chain(
        tsuzuri::stdlib::SOURCES
            .iter()
            .map(|(path, text)| TrapSource { path, text }),
    )
    .collect()
}

/// The names that `ir` defines, such as `@tz.fn.Main.used`.
fn defined(ir: &str) -> BTreeSet<String> {
    ir.lines()
        // Before TZ15 a runtime part could follow the closing brace of the function before it on the same line. The
        // runtime parts end with a newline now; the split stays as a guard for IR that is joined in another way.
        .map(|line| line.strip_prefix('}').unwrap_or(line))
        .filter(|line| line.starts_with("define "))
        .filter_map(|line| {
            let start = line.find('@')? + 1;
            let end = start + line[start..].find('(')?;
            Some(line[start..end].to_owned())
        })
        .collect()
}

/// The lines of `ir` that define a named type, such as `%tz.string = type { ptr, i64 }`.
fn type_definitions(ir: &str) -> BTreeSet<String> {
    ir.lines()
        .filter(|line| line.starts_with('%') && line.contains(" = type "))
        .map(str::to_owned)
        .collect()
}

/// The record, union and node types that `ir` names without defining them, which Clang rejects
/// (`load operand must be a pointer to a first class type`).
fn undefined_types(ir: &str) -> BTreeSet<String> {
    let defined: BTreeSet<String> = type_definitions(ir)
        .iter()
        .filter_map(|line| line.split_once(" = type "))
        .map(|(name, _)| name.to_owned())
        .collect();
    let mut used = BTreeSet::new();
    let mut at = 0;
    while let Some(found) = ir[at..].find('%') {
        let start = at + found;
        let rest = &ir[start + 1..];
        let length = if let Some(quoted) = rest.strip_prefix('"') {
            quoted.find('"').map(|end| end + 2)
        } else {
            Some(
                rest.find(|c: char| !(c.is_ascii_alphanumeric() || "._$-".contains(c)))
                    .unwrap_or(rest.len()),
            )
        };
        let name = &ir[start..start + 1 + length.unwrap_or(0)];
        if name.starts_with("%\"tz.") || name.starts_with("%tz.record.") {
            used.insert(name.to_owned());
        }
        at = start + 1;
    }
    used.difference(&defined).cloned().collect()
}

fn executable(text: &str, trap_info: bool) -> llvm::EmitOutput {
    let module = analyze(text).unwrap();
    llvm::emit_native_build(
        &module,
        options(llvm::Entry::Console),
        &sources(text),
        None,
        trap_info,
    )
    .unwrap()
}

fn unpruned(text: &str, trap_info: bool) -> llvm::EmitOutput {
    let module = analyze(text).unwrap();
    llvm::emit_native_build_for(
        &module,
        options(llvm::Entry::Console),
        &sources(text),
        None,
        trap_info,
        0,
    )
    .unwrap()
}

#[test]
fn native_executables_emit_only_entry_and_export_reachable_functions() {
    let ir = executable(SOURCE, false).ir;
    let names = defined(&ir);
    for name in [
        "tz.fn.Main.used",
        "tz.fn.Main.exported",
        "tz_exported",
        "main",
    ] {
        assert!(names.contains(name), "{name} is defined: {names:?}");
    }
    assert!(!ir.contains("@tz.fn.Main.unused"), "{names:?}");
    assert!(!ir.contains("@tz.apply.Main.unused"));
    // The same input gives the same text.
    assert_eq!(ir, executable(SOURCE, false).ir);
}

#[test]
fn library_and_plain_emission_keep_public_functions() {
    let module = analyze(SOURCE).unwrap();
    let kept = |ir: &str| defined(ir).contains("tz.fn.Main.unused");
    for entry in [llvm::Entry::Library, llvm::Entry::Console] {
        let build =
            llvm::emit_native_build_for(&module, options(entry), &sources(SOURCE), None, false, 0)
                .unwrap();
        assert!(
            kept(&build.ir),
            "emit_native_build_for keeps every public function"
        );
        assert!(kept(&llvm::emit(&module, entry).unwrap()));
        assert!(kept(
            &llvm::emit_with_options(&module, options(entry)).unwrap()
        ));
    }
    let library = llvm::emit_native_build(
        &module,
        options(llvm::Entry::Library),
        &sources(SOURCE),
        None,
        false,
    )
    .unwrap();
    assert!(kept(&library.ir), "a library is not an executable");
}

#[test]
fn pruning_only_removes_unreachable_definitions() {
    let pruned = defined(&executable(SOURCE, false).ir);
    let full = defined(&unpruned(SOURCE, false).ir);
    let removed: Vec<_> = full.difference(&pruned).cloned().collect();
    // Only the unreachable function itself is removed; unused closure adapters are no longer emitted (PB33).
    assert_eq!(removed, ["tz.fn.Main.unused"]);
    assert!(pruned.is_subset(&full));
}

#[test]
fn a_program_that_uses_every_public_function_is_unchanged() {
    let source = "def double :: i64 -> i64 = \\x -> x + x\n\nexport def twice :: i64 -> i64 = \\x -> double x\n\ndouble 21\n";
    assert_eq!(executable(source, false).ir, unpruned(source, false).ir);
    assert_eq!(executable(source, true).ir, unpruned(source, true).ir);
}

#[test]
fn callees_of_the_entry_and_of_exports_survive_through_closures_and_helpers() {
    let source = "\
def inner :: i64 -> i64 = \\x -> x + 7

def outer :: i64 -> i64 = \\x -> inner x

export def exported :: i64 -> i64 = \\x -> outer x

def via_closure :: i64 -> i64 = \\x -> (\\y -> helper y) x

def helper :: i64 -> i64 = \\x -> x * 2

def orphan :: i64 -> i64 = \\x -> x + 100

via_closure 1
";
    let pruned = defined(&executable(source, false).ir);
    let names: Vec<_> = pruned
        .iter()
        .filter(|name| name.starts_with("tz.fn.Main."))
        .collect();
    for needed in ["inner", "outer", "exported", "via_closure", "helper"] {
        assert!(
            names
                .iter()
                .any(|name| name.as_str() == format!("tz.fn.Main.{needed}")),
            "{needed} is reachable: {names:?}"
        );
    }
    assert!(!pruned.contains("tz.fn.Main.orphan"), "{names:?}");
}

#[test]
fn trap_sites_of_removed_functions_are_gone_and_the_rest_are_kept() {
    let source = "\
def divide :: i64 -> i64 -> i64 = \\a b -> a / b

def never_called :: i64 -> i64 -> i64 = \\a b -> a / b

export def exported :: i64 -> i64 -> i64 = \\a b -> divide a b

divide 84 2
";
    let pruned = executable(source, true);
    let full = unpruned(source, true);
    assert!(!pruned.trap_sites.is_empty());
    assert!(
        pruned.trap_sites.len() < full.trap_sites.len(),
        "{} sites of {}",
        pruned.trap_sites.len(),
        full.trap_sites.len()
    );
    assert!(!pruned.ir.contains("@tz.fn.Main.never_called"));
    assert!(full.ir.contains("@tz.fn.Main.never_called"));
}

#[test]
fn unused_public_functions_are_still_checked() {
    let source = SOURCE.replace("x * 3", "true");
    let error = analyze(&source).unwrap_err();
    assert_eq!(error.code, "E1003", "{error:?}");
    assert!(
        error.message.contains("expected i64, found bool"),
        "{error:?}"
    );
    let start = source.find("true").unwrap();
    assert!(
        error.span.start <= start && start < error.span.end,
        "{:?} should cover offset {start}",
        error.span
    );
}

#[test]
fn user_drop_glue_stays_a_root_of_every_executable() {
    let drop = |names: &BTreeSet<String>| {
        names
            .iter()
            .filter(|name| name.starts_with("tz.fn.Main.$instance.") && name.ends_with(".drop"))
            .count()
    };
    let reached = "\
record Resource { id: i64 }

instance Drop<Resource> {
    fn drop _value = ()
}

def use_resource :: i64 -> i64 = \\x ->
    let resource = Resource { id: x }
    resource.id + 1

use_resource 41
";
    let reached_ir = executable(reached, false).ir;
    assert_eq!(drop(&defined(&reached_ir)), 1);
    assert_eq!(
        without_cpu_versions(defined(&reached_ir)),
        without_cpu_versions(defined(&unpruned(reached, false).ir))
    );
    // PB28 Phase 1: user drops are pulled in only for types reached by emitted functions, so an
    // unreached dependency function that instantiates a Drop type does not perturb the executable.
    let unreached = reached.replace("use_resource 41", "0");
    assert_eq!(drop(&defined(&executable(&unreached, false).ir)), 0);
}

/// A public function that nothing reaches names the element type of a channel. The drops of the
/// channel ends are still roots, and their builtins load that type.
const CHANNEL: &str = "\
def helper :: i64
fn helper =
    let pair: (DataChannel.Sender<Maybe<i64>> * DataChannel.Receiver<Maybe<i64>>) = DataChannel.bounded 2
    match pair with
    | (sender, receiver) ->
        let _sent = DataChannel.send (ref sender) (Maybe.Some 41i64)
        match DataChannel.recv (ref receiver) with
        | Maybe.Some (Maybe.Some v) -> v + 1
        | _ -> 0

\"ok\"
";

/// The same with a user generic record as the element.
const CASED: &str = "\
record Cased<'a> { value: 'a }

def helper :: i64
fn helper =
    let pair: (DataChannel.Sender<Cased<i64>> * DataChannel.Receiver<Cased<i64>>) = DataChannel.bounded 2
    match pair with
    | (sender, receiver) ->
        let _sent = DataChannel.send (ref sender) (Cased { value: 41i64 })
        match DataChannel.recv (ref receiver) with
        | Maybe.Some held -> held.value + 1
        | Maybe.None -> 0

\"ok\"
";

#[test]
fn the_types_that_a_rooted_drop_loads_stay_defined_when_only_a_removed_function_names_them() {
    for (name, source) in [("std element", CHANNEL), ("user generic element", CASED)] {
        for trap_info in [false, true] {
            let pruned = executable(source, trap_info).ir;
            assert!(
                !defined(&pruned).contains("tz.fn.Main.helper"),
                "{name}: the unused function is pruned"
            );
            assert_eq!(
                undefined_types(&pruned),
                BTreeSet::new(),
                "{name} (trap info {trap_info}): every named type has a definition"
            );
            assert_eq!(
                undefined_types(&unpruned(source, trap_info).ir),
                BTreeSet::new(),
                "{name}: the check accepts the unpruned program"
            );
        }
    }
}

#[test]
fn pruning_emits_only_types_needed_by_reached_functions_and_kept_declarations() {
    // PB28 Phase 1: named types depend only on reached functions and kept declarations (not on
    // pruned functions), while every type referenced by the pruned IR stays defined.
    let pair = "\
record Pair<'a, 'b> { left: 'a, right: 'b }

union Shape =
    | Dot of i64
    | Span of Pair<i64, string>

def only_here :: i64 -> Pair<i64, string> = \\x -> Pair { left: x, right: \"x\" }

def shapes :: i64 -> Maybe<Shape> = \\x -> Maybe.Some (Shape.Span (only_here x))

\"ok\"
";
    let dyn_carrier = "\
record Carrier<'a> { marker: 'a, shown: dyn Display }

record Holder { carrier: Carrier<i64> }

\"ok\"
";
    let dyn_union = "\
union DynBox<'a> =
    | Hold of ('a * dyn Display)

record Wrap { boxed: DynBox<i64> }

\"ok\"
";
    for source in [SOURCE, CHANNEL, CASED, pair, dyn_carrier, dyn_union] {
        for trap_info in [false, true] {
            let pruned = executable(source, trap_info).ir;
            let full = unpruned(source, trap_info).ir;
            assert!(
                program_types(&pruned).is_subset(&program_types(&full)),
                "{source}"
            );
            assert_eq!(undefined_types(&pruned), BTreeSet::new(), "{source}");
        }
    }
    assert!(
        executable(dyn_carrier, false)
            .ir
            .contains("%tz.dyn = type { ptr, ptr }")
    );
    assert!(
        executable(dyn_union, false)
            .ir
            .contains("%tz.dyn = type { ptr, ptr }")
    );
    // `Shape` (a kept non-generic declaration) keeps `Pair<i64, string>`, whereas `Maybe<Shape>`
    // appears only in the pruned function `shapes` and is omitted from the executable.
    let pair_pruned = executable(pair, false).ir;
    assert!(pair_pruned.contains("%\"tz.union.Main.Shape\" = type "));
    assert!(pair_pruned.contains("%\"tz.record.Main.Pair[i64,string]\" = type "));
    assert!(!pair_pruned.contains("Maybe[Main.Shape]"));
}

/// The functions of `ir` that use `%tz.context`, the trap-site parameter of the functions that the instrumentation
/// manages, without taking it: Clang rejects them (`use of undefined value '%tz.context'`).
fn context_without_parameter(ir: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut open: Option<(String, bool)> = None;
    for raw in ir.lines() {
        // Before TZ15 a runtime part could follow the closing brace of the function before it on the same line. The
        // runtime parts end with a newline now; the split stays as a guard for IR that is joined in another way.
        let line = match raw.strip_prefix('}') {
            Some(rest) if !rest.is_empty() => {
                open = None;
                rest
            }
            _ => raw,
        };
        if line.starts_with("define ") {
            let start = line.find('@').unwrap() + 1;
            let name = line[start..start + line[start..].find('(').unwrap()].to_owned();
            open = Some((name, line.contains("%tz.context")));
        } else if line == "}" {
            open = None;
        } else if let Some((name, false)) = &open
            && line.contains("%tz.context")
        {
            found.insert(name.clone());
        }
    }
    found
}

/// A recursive union and a displayed list make the runtime parts `recursive.ll` and `display.ll`, and the emitter
/// appends a part right behind the previous one. Before TZ15 `recursive.ll` ended without a line break, so
/// `display.ll` started in the line of its last brace (`}define ...`) unless something else was appended between
/// them. The runtime parts end with a newline now (`src/llvm_traps.rs` checks the split of such a line on its own).
const TREE: &str = "\
union Tree =
    | Leaf
    | Node of Tree * i64 * Tree

def rec size :: Tree -> i64 = \\tree ->
    match tree with
    | Tree.Leaf -> 0
    | Tree.Node (left, _, right) -> size left + 1 + size right

let values = [1, 2, 3]
$\"{values} {size (Tree.Node (Tree.Leaf, 1, Tree.Leaf))}\"
";

/// The same program with an unused public function that sends on a `DataChannel`, whose runtime declarations stand between
/// the two runtime parts until the function is pruned.
const TREE_WITH_CHANNEL: &str = "\
union Tree =
    | Leaf
    | Node of Tree * i64 * Tree

def rec size :: Tree -> i64 = \\tree ->
    match tree with
    | Tree.Leaf -> 0
    | Tree.Node (left, _, right) -> size left + 1 + size right

def bump :: i64 -> i64 = \\n ->
    match DataChannel.bounded 1 with
    | (sender, receiver) ->
        let _sent = DataChannel.send (ref sender) n
        Owned.drop sender
        match DataChannel.recv (ref receiver) with
        | Some value -> value
        | None -> 0

let values = [1, 2, 3]
$\"{values} {size (Tree.Node (Tree.Leaf, 1, Tree.Leaf))}\"
";

#[test]
fn the_trap_instrumentation_reads_runtime_parts_that_share_a_line() {
    // Before TZ15 `display.ll` followed `recursive.ll` in the line of its last brace, which the compiler before
    // PB03 instrumented wrongly: the function took no `%tz.context` and its body used it.
    for ir in [unpruned(TREE, true).ir, executable(TREE, true).ir] {
        assert_eq!(context_without_parameter(&ir), BTreeSet::new());
    }
}

#[test]
fn an_unused_function_does_not_decide_whether_a_trap_info_build_still_works() {
    // The channel stands between the two runtime parts, so before TZ15 the unpruned program (which `tsuzuri run`
    // built before pruning) had the line break that the pruned one lost with the function.
    let whole = unpruned(TREE_WITH_CHANNEL, true).ir;
    assert!(whole.contains("declare i32 @tsuzuri_channel_send(ptr, ptr)"));
    assert_eq!(context_without_parameter(&whole), BTreeSet::new());
    let pruned = executable(TREE_WITH_CHANNEL, true).ir;
    assert!(!defined(&pruned).contains("tz.fn.Main.bump"));
    assert!(!pruned.contains("call i32 @tsuzuri_channel_send("));
    assert_eq!(context_without_parameter(&pruned), BTreeSet::new());
}

fn is_source(name: &str) -> bool {
    [".tz", ".tt", ".tc"]
        .iter()
        .any(|extension| name.ends_with(extension))
}

/// The entries of a directory of the repository's sources, without the names that start with `.` and without
/// `target`. A command that another test runs on a project in place writes the project's knowledge graph to
/// `target/tz/kg` through a staging directory `.tsuzuri-<pid>-<n>` next to it, and both go away while this test walks
/// (G53). Module discovery reads neither: it skips the names that start with `.` and a directory that holds the
/// marker of a graph (`collect_sources` in src/driver/project.rs).
fn sorted_entries(directory: &Path) -> Vec<std::fs::DirEntry> {
    let mut entries: Vec<_> = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(Result::unwrap)
        .filter(|entry| {
            let name = entry.file_name();
            name != "target" && !name.to_string_lossy().starts_with('.')
        })
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    entries
}

/// The directories below `examples`, `tests/fixtures` and `benchmarks` that hold sources directly, at most two
/// levels down (the projects of benchmarks/check-handoff-equivalence.mjs).
fn project_directories() -> Vec<PathBuf> {
    fn visit(directory: PathBuf, depth: usize, found: &mut Vec<PathBuf>) {
        let entries = sorted_entries(&directory);
        if entries
            .iter()
            .any(|entry| entry.path().is_file() && is_source(&entry.file_name().to_string_lossy()))
        {
            found.push(directory);
        } else if depth > 0 {
            for entry in entries.iter().filter(|entry| entry.path().is_dir()) {
                visit(entry.path(), depth - 1, found);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    for parent in ["examples", "tests/fixtures", "benchmarks"] {
        for entry in sorted_entries(&root.join(parent))
            .iter()
            .filter(|entry| entry.path().is_dir())
        {
            visit(entry.path(), 1, &mut found);
        }
    }
    found
}

/// The sources of a project as `("Geometry/Point.tz", text)`.
fn project_sources(directory: &Path) -> Vec<(String, String)> {
    fn visit(directory: &Path, prefix: &str, found: &mut Vec<(String, String)>) {
        for entry in sorted_entries(directory) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_dir() {
                visit(&entry.path(), &format!("{prefix}{name}/"), found);
            } else if is_source(&name) {
                let text = std::fs::read_to_string(entry.path()).unwrap();
                found.push((format!("{prefix}{name}"), text));
            }
        }
    }
    let mut found = Vec::new();
    visit(directory, "", &mut found);
    found
}

#[test]
fn the_sources_of_a_project_leave_out_generated_directories() {
    let root = std::env::temp_dir().join(format!("tsuzuri-handoff-sources-{}", std::process::id()));
    for file in [
        "Main.tz",
        "Geometry/Point.tz",
        "target/tz/kg/Stale.tz",
        "target/tz/.tsuzuri-1-0/next/Stale.tz",
        ".tsuzuri-1-1/Stale.tz",
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "1\n").unwrap();
    }
    let names: Vec<String> = project_sources(&root)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(names, ["Geometry/Point.tz", "Main.tz"]);
}

/// `export def` as a plain public function, which only an entry can reach in an executable.
fn without_exports(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|line| match line.strip_prefix("export def ") {
            Some(rest) => format!("def {rest}"),
            None => line.to_owned(),
        })
        .collect()
}

/// A program of `files` with a constant entry: top-level code at the end of `Main.tz`.
fn with_entry(mut files: Vec<(String, String)>) -> Vec<(String, String)> {
    match files.iter_mut().find(|(path, _)| path == "Main.tz") {
        Some((_, text)) => text.push_str("\n\n\"ok\"\n"),
        None => files.push(("Main.tz".to_owned(), "\"ok\"\n".to_owned())),
    }
    files
}

/// The functions that a build keeps of every `@cpu` function depend on the CPU of the machine that emits.
/// Strip generated serial components (`$lambda.N`, `.$mono.N`, `$instance.N`) when comparing the
/// pruned symbol set against the unpruned one: PB28 numbers generated functions per reached set.
fn without_cpu_versions(names: BTreeSet<String>) -> BTreeSet<String> {
    names
        .into_iter()
        .filter(|name| !name.contains(".cpu."))
        .map(|name| {
            name.trim_matches('"')
                .split('.')
                .filter(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
                .collect::<Vec<_>>()
                .join(".")
        })
        .collect()
}

/// The definitions of the record and union types of a program (the types of the runtime parts, which a program defines
/// only when it uses the part, are not its own).
fn program_types(ir: &str) -> BTreeSet<String> {
    type_definitions(ir)
        .into_iter()
        .filter(|line| {
            ["%\"tz.record.", "%tz.record.", "%\"tz.union.", "%tz.union."]
                .iter()
                .any(|prefix| line.starts_with(prefix))
        })
        .collect()
}

/// What a native executable of `program` must keep of the unpruned program, for the builds that the driver makes: `build` with the
/// cache on (the numeric runtime is an object of its own), `build` without it, and `run` (traps are instrumented).
fn pruning_problems(
    label: &str,
    program: &[(String, String)],
    problems: &mut Vec<String>,
) -> usize {
    let user: Vec<(&str, &str)> = program
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let Ok(module) = tsuzuri::analyze_modules(&user) else {
        return 0;
    };
    if module.entry.is_none() {
        return 0;
    }
    let sources: Vec<TrapSource<'_>> = user
        .iter()
        .copied()
        .chain(tsuzuri::stdlib::sources_for(
            user.iter().map(|(_, text)| *text),
        ))
        .map(|(path, text)| TrapSource { path, text })
        .collect();
    let mut emitted = 0;
    for (trap_info, runtime_objects) in [(false, true), (false, false), (true, false)] {
        let options = llvm::EmitOptions {
            runtime_objects,
            ..options(llvm::Entry::Console)
        };
        let unpruned = llvm::emit_native_build_for(&module, options, &sources, None, trap_info, 0);
        let pruned = llvm::emit_native_build(&module, options, &sources, None, trap_info);
        let case = format!("{label} (trap info {trap_info}, runtime objects {runtime_objects})");
        let (unpruned, pruned) = match (unpruned, pruned) {
            (Ok(unpruned), Ok(pruned)) => (unpruned.ir, pruned.ir),
            // What the unpruned program does not emit, the executable may emit (dead code that failed).
            (Err(_), _) => continue,
            (Ok(_), Err(error)) => {
                problems.push(format!("{case}: the executable does not emit: {error:?}"));
                continue;
            }
        };
        emitted += 1;
        let (kept, had) = (
            without_cpu_versions(defined(&pruned)),
            without_cpu_versions(defined(&unpruned)),
        );
        let gained: Vec<_> = kept.difference(&had).collect();
        if !gained.is_empty() {
            problems.push(format!("{case}: the executable defines {gained:?} only"));
        }
        if !program_types(&pruned).is_subset(&program_types(&unpruned)) {
            problems.push(format!("{case}: the executable defines extra types"));
        }
        if undefined_types(&unpruned).is_empty() && !undefined_types(&pruned).is_empty() {
            problems.push(format!(
                "{case}: the executable names {:?} without defining them",
                undefined_types(&pruned)
            ));
        }
        for (name, ir) in [("unpruned", &unpruned), ("pruned", &pruned)] {
            let lost = context_without_parameter(ir);
            if !lost.is_empty() {
                problems.push(format!(
                    "{case}: {name} {lost:?} use %tz.context without taking it"
                ));
            }
        }
    }
    emitted
}

/// Nearly every example, fixture and benchmark is a library, and the executables are the only builds that prune, so each
/// project is made an executable: as it is if it has an entry, else with a constant entry (and with its exports as plain
/// public functions, so that nothing is reachable but the drops of std types). The IR of the pruned executable is checked
/// without Clang (benchmarks/check-handoff-equivalence.mjs builds and runs them against a baseline compiler). Slice
/// `slice` of `slices` checks the projects whose index in `project_directories` is `slice` modulo `slices`.
fn pruning_keeps_the_ir_of_every_project_valid(slice: usize, slices: usize) {
    let directories = project_directories();
    let directories: Vec<&PathBuf> = common::slice(&directories, slice, slices).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let totals = std::sync::Mutex::new((0usize, 0usize, Vec::<String>::new()));
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(8);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn_scoped(scope, || {
                    loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(directory) = directories.get(index) else {
                            break;
                        };
                        let name = directory
                            .strip_prefix(env!("CARGO_MANIFEST_DIR"))
                            .unwrap()
                            .display()
                            .to_string();
                        let files = project_sources(directory);
                        let user: Vec<(&str, &str)> = files
                            .iter()
                            .map(|(path, text)| (path.as_str(), text.as_str()))
                            .collect();
                        let Ok(original) = tsuzuri::analyze_modules(&user) else {
                            continue;
                        };
                        let exports = files.iter().any(|(_, text)| {
                            text.lines().any(|line| line.starts_with("export def "))
                        });
                        let plain: Vec<_> = files
                            .iter()
                            .map(|(path, text)| (path.clone(), without_exports(text)))
                            .collect();
                        let mut programs = Vec::new();
                        if original.entry.is_some() {
                            programs.push(("as it is", files.clone()));
                            if exports {
                                programs.push(("unexport", plain));
                            }
                        } else {
                            if exports {
                                programs.push(("keep", with_entry(files.clone())));
                            }
                            programs.push(("none", with_entry(plain)));
                        }
                        let mut problems = Vec::new();
                        let (mut built, mut emitted) = (0, 0);
                        for (variant, program) in &programs {
                            let count = pruning_problems(
                                &format!("{name} {variant}"),
                                program,
                                &mut problems,
                            );
                            built += usize::from(count > 0);
                            emitted += count;
                        }
                        let mut totals = totals.lock().unwrap();
                        totals.0 += built;
                        totals.1 += emitted;
                        totals.2.extend(problems);
                    }
                })
                .unwrap();
        }
    });
    let (programs, emissions, problems) = totals.into_inner().unwrap();
    println!(
        "pruning, slice {} of {slices}: {programs} programs, {emissions} builds checked",
        slice + 1
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // The corpus is checked, not skipped: 130 projects make about 300 programs that analyze and emit, so the whole
    // corpus must reach at least 200 programs and 600 builds. Each slice checks its share (1/N) of these floors:
    // together the slices imply them, and a slice below its share either lost projects or was dealt fewer of the
    // projects that make programs.
    assert!(
        programs * slices >= 200,
        "slice {} of {slices}: only {programs} programs were checked, below the slice's share of the corpus floor of 200 programs (200 / {slices} = {:.1})",
        slice + 1,
        200.0 / slices as f64
    );
    assert!(
        emissions * slices >= 600,
        "slice {} of {slices}: only {emissions} builds were checked, below the slice's share of the corpus floor of 600 builds (600 / {slices} = {:.1})",
        slice + 1,
        600.0 / slices as f64
    );
}

common::slices!(pruning_keeps_the_ir_of_every_project_valid, 3:
    1 => pruning_keeps_the_ir_of_every_project_valid_1_of_3,
    2 => pruning_keeps_the_ir_of_every_project_valid_2_of_3,
    3 => pruning_keeps_the_ir_of_every_project_valid_3_of_3,
);
