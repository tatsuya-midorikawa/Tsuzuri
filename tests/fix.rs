use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use tsuzuri::check::ModuleOrigin;
use tsuzuri::diagnostic::{
    Applicability, Diagnostic, DiagnosticKind, DiagnosticSet, Edit, Fix, Span,
};
use tsuzuri::driver::{FileUpdate, Project, ReplaceFailure, replace_files};
use tsuzuri::fix::{self, Analysis};

/// A fresh root with the given files, each at a path below it.
fn root(label: &str, files: &[(&str, &str)]) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-fix-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    root
}

/// `(status, stdout, stderr)` of the compiler with `arguments`.
fn tsuzuri(arguments: &[&str], cwd: Option<&Path>) -> (i32, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
    command.args(arguments);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = command.output().unwrap();
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn replace_files_replaces_every_file() {
    let root = root("replace", &[("A.tz", "a"), ("B.tz", "b")]);
    let update = |name: &str, original: &str, replacement: &str| FileUpdate {
        path: root.join(name),
        original: original.to_owned(),
        replacement: replacement.to_owned(),
    };
    replace_files(&[update("A.tz", "a", "A"), update("B.tz", "b", "B")]).unwrap();
    assert_eq!(read(&root.join("A.tz")), "A");
    assert_eq!(read(&root.join("B.tz")), "B");
}

#[test]
fn replace_files_restores_earlier_files_when_a_later_one_changed() {
    let root = root("restore", &[("A.tz", "a"), ("B.tz", "changed")]);
    let updates = [
        FileUpdate {
            path: root.join("A.tz"),
            original: "a".to_owned(),
            replacement: "A".to_owned(),
        },
        FileUpdate {
            path: root.join("B.tz"),
            original: "b".to_owned(),
            replacement: "B".to_owned(),
        },
    ];
    let error = replace_files(&updates).unwrap_err();
    assert_eq!(
        error.failure,
        ReplaceFailure::Changed {
            path: root.join("B.tz")
        }
    );
    assert_eq!(error.restored, 1);
    assert!(error.unrestored.is_empty());
    assert_eq!(read(&root.join("A.tz")), "a");
    assert_eq!(read(&root.join("B.tz")), "changed");
}

#[cfg(unix)]
#[test]
fn replace_files_refuses_symlinks() {
    let root = root("symlink", &[("A.tz", "a"), ("Real.tz", "b")]);
    std::os::unix::fs::symlink(root.join("Real.tz"), root.join("Link.tz")).unwrap();
    let updates = [
        FileUpdate {
            path: root.join("A.tz"),
            original: "a".to_owned(),
            replacement: "A".to_owned(),
        },
        FileUpdate {
            path: root.join("Link.tz"),
            original: "b".to_owned(),
            replacement: "B".to_owned(),
        },
    ];
    let error = replace_files(&updates).unwrap_err();
    assert!(matches!(error.failure, ReplaceFailure::Failed { .. }));
    assert_eq!(read(&root.join("A.tz")), "a");
    assert_eq!(read(&root.join("Real.tz")), "b");
}

#[cfg(unix)]
#[test]
fn replace_files_keeps_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let root = root("mode", &[("A.tz", "a")]);
    let path = root.join("A.tz");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    replace_files(&[FileUpdate {
        path: path.clone(),
        original: "a".to_owned(),
        replacement: "A".to_owned(),
    }])
    .unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn usage_errors_exit_2() {
    for arguments in [
        &["fix"][..],
        &["fix", "a", "b"],
        &["fix", "a", "--x"],
        &["fix", "a", "--applicability", "maybe"],
    ] {
        let (status, stdout, stderr) = tsuzuri(arguments, None);
        assert_eq!(status, 2, "{arguments:?}");
        assert!(stdout.is_empty());
        assert!(stderr.contains("error[E2000]"), "{arguments:?}: {stderr}");
        let mut json = arguments.to_vec();
        json.push("--json");
        let (status, _, stderr) = tsuzuri(&json, None);
        assert_eq!(status, 2, "{json:?}");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        let line: serde_json::Value = serde_json::from_str(&stderr).unwrap();
        assert_eq!(line["code"], "E2000");
    }
}

/// A program whose only diagnostic, an unreachable arm (`W1003`), has no fix.
const UNREACHABLE: &str =
    "def f :: i64 -> i64 = \\n ->\n    match n with\n    | _ -> 1\n    | 0 -> 2\n\nf 1\n";

#[test]
fn no_fixes_prints_a_note_and_changes_nothing() {
    let root = root("none", &[("Main.tz", UNREACHABLE)]);
    let (status, stdout, stderr) = tsuzuri(&["fix", "."], Some(&root));
    assert_eq!((status, stdout.as_str()), (0, "no fixes to apply\n"));
    assert!(stderr.contains("warning[W1003]"), "{stderr}");
    assert_eq!(read(&root.join("Main.tz")), UNREACHABLE);
}

#[test]
fn no_fixes_json_omits_duplicate_stderr_diagnostics() {
    let root = root("none-json", &[("Main.tz", UNREACHABLE)]);
    let (status, stdout, stderr) = tsuzuri(&["fix", ".", "--json"], Some(&root));
    assert_eq!(status, 0);
    assert_eq!(
        stderr, "",
        "no-op --json fix should not duplicate diagnostics"
    );
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 1, "{stdout}");
    let summary: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(summary["event"], "summary");
    assert_eq!(summary["applied"], 0);
    assert_eq!(summary["rounds"], 0);
    assert_eq!(summary["files"], 0);
    assert_eq!(summary["remaining_warnings"], 1);
    assert_eq!(read(&root.join("Main.tz")), UNREACHABLE);
}

#[test]
fn a_directory_without_main_fails_like_check() {
    let root = root("lib", &[("Util.tz", "def one :: i64 = 1\n")]);
    let (status, stdout, stderr) = tsuzuri(&["fix", "."], Some(&root));
    assert_eq!(status, 1);
    assert!(stdout.is_empty());
    assert!(stderr.contains("error[E2001]"), "{stderr}");
}

const HELPER_MANIFEST: &str = "[package]\nname = \"helper\"\nversion = \"0.1.0\"\n";
const APP_MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\nhelper = { path = \"../helper\" }\n";
const LEGACY: &str = "/// @deprecated use Helper::Legacy.next instead\ndef old :: i64 -> i64 = \\n -> n + 1\n\ndef next :: i64 -> i64 = \\n -> n + 1\n";
const APP: &str = "using Helper\n\nlet a = Legacy.old 1\na\n";

fn deprecation_root(legacy: &str) -> PathBuf {
    deprecation_root_with(legacy, APP)
}

fn deprecation_root_with(legacy: &str, app: &str) -> PathBuf {
    root(
        "deprecated",
        &[
            ("helper/Tsuzuri.toml", HELPER_MANIFEST),
            ("helper/Legacy.tz", legacy),
            ("app/Tsuzuri.toml", APP_MANIFEST),
            ("app/Main.tz", app),
        ],
    )
}

fn arguments(input: &Path, extra: &[&str]) -> fix::Arguments {
    let mut words = vec![OsString::from(input)];
    words.extend(extra.iter().map(OsString::from));
    fix::parse_arguments(&words).unwrap()
}

/// A fake analysis: a `W1001` with a fix at the start of each source of `project` that `pick`
/// selects, which replaces the first byte with `#`.
fn fake(project: &Project, pick: &dyn Fn(usize, &tsuzuri::driver::SourceFile) -> bool) -> Analysis {
    let mut warnings = Vec::new();
    for (index, source) in project.sources.iter().enumerate() {
        if !pick(index, source) || source.text.starts_with('#') || source.text.is_empty() {
            continue;
        }
        let span = Span::new(0, 1).in_source(index);
        let mut diagnostic = Diagnostic::of(DiagnosticKind::UnusedLocal, "m", span);
        diagnostic.fixes.push(Fix {
            title: "Replace with '#'".to_owned(),
            applicability: Applicability::Certain,
            edits: vec![Edit {
                span,
                text: "#".to_owned(),
            }],
        });
        warnings.push(diagnostic);
    }
    Analysis {
        errors: DiagnosticSet::from_diagnostics([], 0),
        warnings,
    }
}

#[test]
fn dependencies_and_std_are_never_candidates() {
    let root = deprecation_root(LEGACY);
    let mut project = Project::load(&root.join("app")).unwrap();
    let main = project.root;
    let execution = fix::execute_with(
        &mut project,
        &arguments(&root.join("app"), &["--json"]),
        &mut |project| {
            fake(project, &|index, source| {
                index != main && (source.origin == ModuleOrigin::Std || source.package.is_some())
            })
        },
    )
    .unwrap();
    let rows: Vec<serde_json::Value> = execution
        .stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let skipped: Vec<_> = rows
        .iter()
        .filter(|row| row["event"] == "fix")
        .map(|row| (row["status"].clone(), row["reason"].clone()))
        .collect();
    assert!(!skipped.is_empty());
    assert!(
        skipped
            .iter()
            .all(|row| row.0 == "skipped" && row.1 == "outside_project"),
        "{skipped:?}"
    );
    assert_eq!(read(&root.join("helper/Legacy.tz")), LEGACY);
    assert_eq!(read(&root.join("app/Main.tz")), APP);
}

#[test]
fn run_with_a_fake_analyzer_writes_and_reports_on_a_real_project() {
    let root = root("fake", &[("Main.tz", "let x = 40\nx + 2\n")]);
    let mut project = Project::load(&root).unwrap();
    let main = project.root;
    let execution = fix::execute_with(&mut project, &arguments(&root, &[]), &mut |project| {
        fake(project, &|index, _| index == main)
    })
    .unwrap();
    assert_eq!(
        execution.stdout,
        "fixed Main.tz: 1 fix\napplied 1 fix in 1 file\n"
    );
    assert_eq!(execution.exit, 0);
    assert_eq!(read(&root.join("Main.tz")), "#et x = 40\nx + 2\n");
}

/// The program of appendix C1 of G24: an unused parameter `b` and an unused local `unused`.
const F1: &str =
    "def pair :: i64 -> i64 -> i64 = \\a b -> a\n\nlet unused = 5\nlet x = 40\npair x 2\n";
const F1_FIXED: &str =
    "def pair :: i64 -> i64 -> i64 = \\a _b -> a\n\nlet _unused = 5\nlet x = 40\npair x 2\n";

#[test]
fn w1001_carries_a_certain_prefix_fix() {
    let module = tsuzuri::analyze_modules_all(&[("Main", F1)]).unwrap();
    let fixes: Vec<_> = module
        .warnings
        .iter()
        .map(|warning| {
            assert_eq!(warning.code, "W1001");
            assert_eq!(warning.fixes.len(), 1);
            let fix = &warning.fixes[0];
            assert_eq!(fix.applicability, Applicability::Certain);
            assert_eq!(fix.edits.len(), 1);
            assert_eq!(fix.edits[0].span, warning.span);
            (fix.title.clone(), fix.edits[0].text.clone())
        })
        .collect();
    assert_eq!(
        fixes,
        [
            ("Prefix 'b' with '_'".to_owned(), "_b".to_owned()),
            ("Prefix 'unused' with '_'".to_owned(), "_unused".to_owned()),
        ]
    );
}

#[test]
fn w1001_has_no_fix_when_the_prefixed_name_is_taken() {
    for source in [
        "def f :: i64 -> i64 = \\n ->\n    let _unused = 1\n    let unused = 5\n    n + _unused\n\nf 1\n",
        "def _unused :: i64 = 1\n\nlet unused = 5\n_unused\n",
    ] {
        let module = tsuzuri::analyze_modules_all(&[("Main", source)]).unwrap();
        let warnings: Vec<_> = module
            .warnings
            .iter()
            .filter(|warning| warning.code == "W1001")
            .collect();
        assert_eq!(warnings.len(), 1, "{source}\n{:#?}", module.warnings);
        assert!(warnings[0].fixes.is_empty(), "{source}");
    }
}

#[test]
fn w1001_has_no_fix_when_one_rename_cannot_reach_every_occurrence() {
    // The binders of an or-pattern, and a `let rec` function that only its own body mentions.
    let source = "union U = A of i64 | B of i64\n\ndef f :: U -> i64 = \\u ->\n    match u with\n    | A n | B n -> 1\n\ndef g :: i64 -> i64 = \\x ->\n    let rec loop = \\n -> if n == 0 then 0 else loop (n - 1)\n    x\n\nf (A 1) + g 2\n";
    let module = tsuzuri::analyze_modules_all(&[("Main", source)]).unwrap();
    let names: Vec<_> = module
        .warnings
        .iter()
        .map(|warning| (warning.message.clone(), warning.fixes.len()))
        .collect();
    assert_eq!(
        names,
        [
            (
                "unused local 'n'; prefix it with '_' to silence this warning".to_owned(),
                0
            ),
            (
                "unused local 'loop'; prefix it with '_' to silence this warning".to_owned(),
                0
            ),
        ]
    );
}

/// The `W1005` warnings of the app of `deprecation_root(legacy)`.
fn deprecations(legacy: &str) -> Vec<Diagnostic> {
    deprecations_with(legacy, APP)
}

fn deprecations_with(legacy: &str, app: &str) -> Vec<Diagnostic> {
    let root = deprecation_root_with(legacy, app);
    let project = Project::load(&root.join("app")).unwrap();
    project
        .analyze()
        .unwrap()
        .warnings
        .into_iter()
        .filter(|warning| warning.code == "W1005")
        .collect()
}

#[test]
fn fix_replaces_deprecated_functions_in_parentheses() {
    let app = "using Helper\n\ndef apply :: (i64 -> i64) -> i64 = \\f -> f 1\n\ninstance Size<i64> {\n    fn size value = (Legacy.old) value\n}\n\nlet n: i64 = 2\nlet a = apply (Legacy.old)\nlet b = ( (Legacy.old) ) 2\na + b + Legacy.old 3 + Size.doubled (ref n)\n";
    let sizes = "using Helper\n\nclass Size<'a> {\n    def size :: ref 'a -> i64\n    def doubled :: ref 'a -> i64\n    fn doubled value = (Legacy.old) (Size.size value)\n}\n";
    let root = root(
        "deprecated-parentheses",
        &[
            ("helper/Tsuzuri.toml", HELPER_MANIFEST),
            ("helper/Legacy.tz", LEGACY),
            ("app/Tsuzuri.toml", APP_MANIFEST),
            ("app/Main.tz", app),
            ("app/Sizes.tt", sizes),
        ],
    );
    let (status, stdout, stderr) = tsuzuri(
        &[
            "fix",
            "--applicability",
            "likely",
            root.join("app").to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("applied 5 fixes in 2 files"), "{stdout}");
    for (file, text) in [("app/Main.tz", app), ("app/Sizes.tt", sizes)] {
        assert_eq!(
            read(&root.join(file)),
            text.replace("Legacy.old", "Legacy.next"),
            "{file}"
        );
    }
}

#[test]
fn w1005_carries_a_likely_replacement_for_a_same_signature_function() {
    let warnings = deprecations(LEGACY);
    assert_eq!(warnings.len(), 1, "{warnings:#?}");
    let fix = &warnings[0].fixes[0];
    assert_eq!(fix.applicability, Applicability::Likely);
    assert_eq!(fix.title, "Replace 'old' with 'next'");
    assert_eq!((fix.edits[0].span.start, fix.edits[0].span.end), (29, 32));
    assert_eq!(&APP[29..32], "old");
    assert_eq!(fix.edits[0].text, "next");
}

/// `LEGACY` with generic functions.
const GENERIC: &str = "/// @deprecated use Helper::Legacy.next instead\ndef old :: 'a -> 'a = \\n -> n\n\ndef next :: 'a -> 'a = \\n -> n\n";

/// `LEGACY` with functions that return a borrow of their first argument.
const REGIONS: &str = "/// @deprecated use Helper::Legacy.next instead\ndef old {r} :: ref {r} string -> ref string -> ref {r} string = \\a b -> a\n\ndef next {r} :: ref {r} string -> ref string -> ref {r} string = \\a b -> a\n";

#[test]
fn w1005_has_no_fix_when_the_signature_differs_or_the_note_is_free_text() {
    for legacy in [
        LEGACY.replace(
            "def next :: i64 -> i64 = \\n -> n + 1",
            "def next :: i64 -> i32 = \\n -> 1",
        ),
        LEGACY.replace("def old ::", "pure def old ::"),
        // Type parameters carry requirements that the signature does not show.
        GENERIC.to_owned(),
        LEGACY.replace("use Helper::Legacy.next instead", "use next"),
        LEGACY.replace(
            "use Helper::Legacy.next instead",
            "use Helper::Legacy.next instead (faster)",
        ),
    ] {
        let warnings = deprecations(&legacy);
        assert_eq!(warnings.len(), 1, "{legacy}");
        assert!(warnings[0].fixes.is_empty(), "{legacy}");
    }
}

#[test]
fn w1005_has_no_fix_for_functions_with_named_regions() {
    let app = "using Helper\n\nlet a = \"a\"\nlet b = \"b\"\nlet c = Legacy.old (ref a) (ref b)\nc.length\n";
    let warnings = deprecations_with(REGIONS, app);
    assert_eq!(warnings.len(), 1, "{warnings:#?}");
    assert!(warnings[0].fixes.is_empty());
    // The same functions without named regions get a replacement.
    let plain = REGIONS
        .replace(" {r}", "")
        .replace("ref string -> ref string", "ref string -> string");
    let warnings = deprecations_with(&plain, &app.replace("(ref b)", "b"));
    assert_eq!(warnings.len(), 1, "{plain}");
    assert_eq!(warnings[0].fixes.len(), 1, "{plain}");
}

#[test]
fn fix_prefixes_unused_locals_and_a_second_run_changes_nothing() {
    let root = root("f1", &[("Main.tz", F1)]);
    let (_, before, _) = tsuzuri(&["run", "."], Some(&root));
    let (status, stdout, stderr) = tsuzuri(&["fix", "."], Some(&root));
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(
        stdout,
        "fixed Main.tz: 2 fixes\napplied 2 fixes in 1 file\n"
    );
    assert_eq!(stderr, "");
    assert_eq!(read(&root.join("Main.tz")), F1_FIXED);
    let (status, stdout, _) = tsuzuri(&["fix", "."], Some(&root));
    assert_eq!((status, stdout.as_str()), (0, "no fixes to apply\n"));
    assert_eq!(read(&root.join("Main.tz")), F1_FIXED);
    let (_, after, _) = tsuzuri(&["run", "."], Some(&root));
    assert_eq!(before, after);
}

#[test]
fn fix_dry_run_prints_the_diff_and_writes_nothing() {
    let root = root("dry", &[("Main.tz", F1)]);
    let (status, stdout, stderr) = tsuzuri(&["fix", ".", "--dry-run"], Some(&root));
    assert_eq!(status, 0);
    assert_eq!(
        stdout,
        "--- a/Main.tz\n+++ b/Main.tz\n@@ -1,5 +1,5 @@\n-def pair :: i64 -> i64 -> i64 = \\a b -> a\n+def pair :: i64 -> i64 -> i64 = \\a _b -> a\n \n-let unused = 5\n+let _unused = 5\n let x = 40\n pair x 2\nwould apply 2 fixes in 1 file\n"
    );
    assert_eq!(stderr, "");
    assert_eq!(read(&root.join("Main.tz")), F1);
}

#[test]
fn fix_json_events_are_one_object_per_line() {
    let root = root("json", &[("Main.tz", F1)]);
    let (status, stdout, _) = tsuzuri(&["fix", ".", "--json"], Some(&root));
    assert_eq!(status, 0);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{stdout}");
    assert!(lines[0].starts_with(
        "{\"event\":\"fix\",\"status\":\"applied\",\"round\":1,\"code\":\"W1001\",\"kind\":\"unused_local\",\"applicability\":\"certain\",\"title\":"
    ));
    assert_eq!(
        lines[2],
        "{\"event\":\"file\",\"path\":\"Main.tz\",\"fixes\":2}"
    );
    let summary: serde_json::Value = serde_json::from_str(lines[3]).unwrap();
    assert_eq!(summary["event"], "summary");
    assert_eq!(summary["applied"], 2);
    assert_eq!(summary["files"], 1);
    assert_eq!(summary["remaining_warnings"], 0);
    assert!(lines[3].starts_with(
        "{\"event\":\"summary\",\"dry_run\":false,\"applicability\":\"certain\",\"rounds\":1,\"stop\":\"fixed_point\","
    ));
}

#[test]
fn fix_applies_deprecation_replacements_only_with_likely() {
    let root = deprecation_root(LEGACY);
    let app = root.join("app");
    let (status, stdout, _) = tsuzuri(&["fix", "."], Some(&app));
    assert_eq!(status, 0);
    assert_eq!(
        stdout,
        "no fixes to apply\nskipped 1 fix (use --json for the list)\nnote: rerun with --applicability likely to apply 1 more fix\n"
    );
    assert_eq!(read(&app.join("Main.tz")), APP);
    let (status, stdout, stderr) = tsuzuri(&["fix", ".", "--applicability", "likely"], Some(&app));
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(stdout, "fixed Main.tz: 1 fix\napplied 1 fix in 1 file\n");
    assert_eq!(
        read(&app.join("Main.tz")),
        APP.replace("Legacy.old 1", "Legacy.next 1")
    );
}

#[test]
fn fix_never_writes_dependencies() {
    let legacy =
        format!("{LEGACY}\ndef helper_value :: i64 -> i64 = \\n ->\n    let spare = 1\n    n\n");
    let root = deprecation_root(&legacy);
    let app = root.join("app");
    let (status, stdout, _) = tsuzuri(&["fix", ".", "--json"], Some(&app));
    assert_eq!(status, 0);
    assert_eq!(read(&root.join("helper/Legacy.tz")), legacy);
    assert!(!stdout.contains("\"status\":\"applied\""), "{stdout}");
}

#[test]
fn fix_with_a_file_input_writes_only_that_file() {
    let other = "def other :: i64 -> i64 = \\n ->\n    let spare = 1\n    n\n";
    let root = root(
        "file",
        &[
            ("Main.tz", "let unused = 5\nOther.other 1\n"),
            ("Other.tz", other),
        ],
    );
    let (status, stdout, stderr) = tsuzuri(&["fix", "Main.tz", "--json"], Some(&root));
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(
        read(&root.join("Main.tz")),
        "let _unused = 5\nOther.other 1\n"
    );
    assert_eq!(read(&root.join("Other.tz")), other);
    assert!(
        stdout.contains("\"status\":\"skipped\",\"reason\":\"outside_input\""),
        "{stdout}"
    );
}

#[test]
fn fix_then_check_with_a_warm_cache_sees_the_new_text() {
    let root = root("cache", &[("Main.tz", F1)]);
    let cache = root.join("cache");
    let run = |arguments: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args(arguments)
            .arg(root.join("Main.tz"))
            .env("TSUZURI_CACHE_DIR", &cache)
            .output()
            .unwrap();
        String::from_utf8(output.stderr).unwrap()
    };
    assert!(run(&["check"]).contains("W1001"));
    run(&["fix"]);
    assert_eq!(run(&["check"]), "");
}

#[test]
fn removed_edition_and_from_options_are_rejected() {
    for flag in [
        &["fix", ".", "--edition", "2028"][..],
        &["fix", ".", "--from", "2026"],
    ] {
        let (status, _, stderr) = tsuzuri(flag, None);
        assert_eq!(status, 2, "{flag:?}");
        assert!(stderr.contains("error[E2000]"), "{stderr}");
        assert!(stderr.contains("unknown option"), "{stderr}");
    }
}

#[test]
fn gc39_shorthand_field_and_shadowed_renamed_builtin_fixes() {
    // A: shorthand record pattern field rewrites to `y: _y`, while explicit `y: b` stays `y: _b`.
    let repro = "\
record Point { x: i64, y: i64 }

def first :: Point -> i64 = \\p ->
    let { x, y } = p
    x

def main :: unit -> i32 = \\() ->
    let unrelated = 1
    do! IO.puts $\"{first (Point { x: 4, y: 2 })}\"
    0
";
    let dir = root("gc39-a", &[("Main.tz", repro)]);
    let (status, _, stderr) = tsuzuri(&["fix", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    let updated = read(&dir.join("Main.tz"));
    assert!(updated.contains("let { x, y: _y } = p"), "{updated}");
    assert!(updated.contains("let _unrelated = 1"), "{updated}");
    let (status, _, stderr) = tsuzuri(&["check", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");

    let forms = "\
record Point { x: i64, y: i64 }

def arg_p :: Point -> i64 = \\{ x, y } -> x

def match_p :: Point -> i64 = \\p ->
    match p with
    | Point { x, y } -> x

def for_p :: [Point] -> i64 = \\points ->
    let mut sum = 0
    for { x, y } in points do
        sum = sum + x
    sum

def explicit_p :: Point -> i64 = \\p ->
    let { x, y: b } = p
    x

def main :: unit -> i32 = \\() -> 0i32
";
    let dir = root("gc39-a-forms", &[("Main.tz", forms)]);
    let (status, _, stderr) = tsuzuri(&["fix", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    let updated = read(&dir.join("Main.tz"));
    assert!(updated.contains("\\{ x, y: _y } -> x"), "{updated}");
    assert!(updated.contains("| Point { x, y: _y } -> x"), "{updated}");
    assert!(
        updated.contains("for { x, y: _y } in points do"),
        "{updated}"
    );
    assert!(updated.contains("let { x, y: _b } = p"), "{updated}");
    let (status, _, stderr) = tsuzuri(&["check", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");

    // B: shadowed renamed builtin omits the fix and never triggers E2008.
    let shadowed_cases = [
        "\
def label :: i64 -> string = \\n ->
    let str = \\(x: i64) -> $\"item {x}\"
    str n + \" / \" + to_string n
def main :: unit -> i32 = \\() -> 0i32
",
        "\
def label :: i64 -> string = \\n ->
    let str = \\(x: i64) -> $\"item {x}\"
    let g = \\(k: i64) -> to_string k
    str n + \" / \" + g n
def main :: unit -> i32 = \\() -> 0i32
",
        "\
def label :: (i64 -> string) -> i64 -> string = \\str n ->
    str n + \" / \" + to_string n
def main :: unit -> i32 = \\() -> 0i32
",
        "\
def a :: i64 -> i64 = \\n ->
    let int = \\(x: i64) -> x
    int n + to_int 1.0
def b :: i64 -> f64 = \\n ->
    let flt = \\(x: i64) -> 1.0
    flt n + to_float n
def c :: ref string -> string = \\s ->
    let strdup = \\(t: ref string) -> \"x\"
    strdup s + clone_string s
def main :: unit -> i32 = \\() -> 0i32
",
        "\
def f<const str: i64> :: i64 -> string = \\n -> to_string n
def main :: unit -> i32 = \\() -> 0i32
",
    ];
    for (idx, source) in shadowed_cases.iter().enumerate() {
        let dir = root(&format!("gc39-b-{idx}"), &[("Main.tz", source)]);
        let (status, _, stderr) = tsuzuri(&["fix", "."], Some(&dir));
        assert!(!stderr.contains("E2008"), "{idx}: {status}: {stderr}");
        assert_eq!(read(&dir.join("Main.tz")), *source, "{idx}: {stderr}");
    }

    // B: `let str = to_string n` fixes the RHS and other functions, leaving only shadowed use.
    let self_shadow = "\
def show_n :: i64 -> string = \\n ->
    let str = to_string n
    str + \",\" + to_string (n * 2)

def other :: i64 -> string = \\n -> to_string n

def main :: unit -> i32 = \\() -> 0i32
";
    let dir = root("gc39-b-self", &[("Main.tz", self_shadow)]);
    let (status, _, stderr) = tsuzuri(&["fix", "."], Some(&dir));
    assert!(!stderr.contains("E2008"), "{status}: {stderr}");
    let updated = read(&dir.join("Main.tz"));
    assert!(updated.contains("let str = str n"), "{updated}");
    assert!(updated.contains("to_string (n * 2)"), "{updated}");
    assert!(
        updated.contains("def other :: i64 -> string = \\n -> str n"),
        "{updated}"
    );

    // B: unshadowed uses (including before a later `let str = 1`) still get fixed.
    let before_shadow = "\
def f :: unit -> string = \\() ->
    let text = to_string 5
    let str = 1
    let _k = to_int 2.0 + str
    let _x = to_float 3
    let _c = clone_string (ref text)
    text
def main :: unit -> i32 = \\() -> 0i32
";
    let dir = root("gc39-b-before", &[("Main.tz", before_shadow)]);
    let (status, _, stderr) = tsuzuri(&["fix", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    let updated = read(&dir.join("Main.tz"));
    assert!(updated.contains("let text = str 5"), "{updated}");
    assert!(updated.contains("let _k = int 2.0 + str"), "{updated}");
    assert!(updated.contains("let _x = flt 3"), "{updated}");
    assert!(updated.contains("let _c = strdup (ref text)"), "{updated}");

    // B addendum (2026-12-24): shorthand record construction/update fields rewrite to
    // `old: new`, omit fix when shadowed by `str`, and leave local `to_string` untouched.
    let shorthand_record = "\
record Printer { to_string: i64 -> string }

def main :: unit -> i32 = \\() ->
    let unrelated = 1
    let format = Printer { to_string }
    let show = format.to_string
    do! IO.puts (show 5)
    0
";
    let dir = root("gc39-b-rec", &[("Main.tz", shorthand_record)]);
    let (status, _, stderr) = tsuzuri(&["fix", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    let updated = read(&dir.join("Main.tz"));
    assert!(updated.contains("let _unrelated = 1"), "{updated}");
    assert!(updated.contains("Printer { to_string: str }"), "{updated}");
    let (status, _, stderr) = tsuzuri(&["check", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");

    let shorthand_update = "\
record Printer { to_string: i64 -> string }
def update :: Printer -> Printer = \\base -> { base with to_string }
def main :: unit -> i32 = \\() -> 0i32
";
    let dir = root("gc39-b-upd", &[("Main.tz", shorthand_update)]);
    let (status, _, stderr) = tsuzuri(&["fix", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    assert!(
        read(&dir.join("Main.tz")).contains("{ base with to_string: str }"),
        "{}",
        read(&dir.join("Main.tz"))
    );

    let shorthand_convert = "\
record Convert { to_int: f64 -> i64, to_float: i64 -> f64, clone_string: ref string -> string }
def make :: unit -> Convert = \\() -> Convert { to_int, to_float, clone_string }
def main :: unit -> i32 = \\() -> 0i32
";
    let dir = root("gc39-b-conv", &[("Main.tz", shorthand_convert)]);
    let (status, _, stderr) = tsuzuri(&["fix", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    assert!(
        read(&dir.join("Main.tz"))
            .contains("Convert { to_int: int, to_float: flt, clone_string: strdup }"),
        "{}",
        read(&dir.join("Main.tz"))
    );

    let shorthand_shadowed = "\
record Printer { to_string: i64 -> string }
def make :: (i64 -> string) -> Printer = \\str -> Printer { to_string }
def main :: unit -> i32 = \\() -> 0i32
";
    let dir = root("gc39-b-rec-shadow", &[("Main.tz", shorthand_shadowed)]);
    let (status, _, stderr) = tsuzuri(&["fix", "."], Some(&dir));
    assert!(!stderr.contains("E2008"), "{status}: {stderr}");
    assert_eq!(read(&dir.join("Main.tz")), shorthand_shadowed);

    let shorthand_local = "\
record Printer { to_string: i64 -> string }
def make :: unit -> Printer = \\() ->
    let to_string = \\(n: i64) -> $\"<{n}>\"
    let base = Printer { to_string }
    { base with to_string }
def main :: unit -> i32 = \\() -> 0i32
";
    let dir = root("gc39-b-rec-local", &[("Main.tz", shorthand_local)]);
    let (status, _, stderr) = tsuzuri(&["check", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");

    let mod_fn_shadowed = "\
def str :: i64 -> string = \\n -> \"custom\"
def label :: i64 -> string = \\n -> to_string n
def main :: unit -> i32 = \\() -> if label 42 == \"42\" then 0i32 else 1i32
";
    let dir = root("gc39-b-mod-fn", &[("Main.tz", mod_fn_shadowed)]);
    let (status, _, stderr) = tsuzuri(&["fix", "."], Some(&dir));
    assert_eq!(status, 0, "{stderr}");
    assert_eq!(read(&dir.join("Main.tz")), mod_fn_shadowed);
}
