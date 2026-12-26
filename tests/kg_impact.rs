//! G28 Phase 3 and 4 (D-60): `tsuzuri kg impact` and `tsuzuri test --affected`. The expected
//! output of the main scenario comes from the reference implementation of G28 appendix D.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

fn repository() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn fresh(label: &str) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-kg-impact-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// Copies the fixture's sources into `directory`.
fn copy(fixture: &str, directory: &Path) {
    std::fs::create_dir_all(directory).unwrap();
    for entry in std::fs::read_dir(repository().join("tests/fixtures").join(fixture)).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, directory.join(path.file_name().unwrap())).unwrap();
        }
    }
}

fn tsuzuri(cwd: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .current_dir(cwd)
        .args(arguments)
        .env_remove("TSUZURI_KG")
        .env_remove("TSUZURI_KG_DIR")
        .output()
        .unwrap()
}

/// Removes the files of the graph at `dir` whose paths start with `prefix`, with their entries in
/// `manifest.json`: a graph without that table, not a broken one.
fn without(dir: &Path, prefix: &str) {
    let path = dir.join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let files = manifest["files"].as_object_mut().unwrap();
    let removed: Vec<String> = files
        .keys()
        .filter(|file| file.starts_with(prefix))
        .cloned()
        .collect();
    assert!(!removed.is_empty(), "{prefix}");
    for file in &removed {
        files.remove(file);
        std::fs::remove_file(dir.join(file)).unwrap();
    }
    std::fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A root with `base` (kg_shop) and `head` (kg_shop_head), both with their graphs.
fn scene(label: &str) -> PathBuf {
    let root = fresh(label);
    copy("kg_shop", &root.join("base"));
    copy("kg_shop_head", &root.join("head"));
    for project in ["base", "head"] {
        assert!(tsuzuri(&root, &["kg", "build", project]).status.success());
    }
    root
}

#[test]
fn impact_between_two_projects_matches_the_reference() {
    let root = scene("reference");
    let output = tsuzuri(&root, &["kg", "impact", "--from", "base", "--path", "head"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        std::fs::read_to_string(repository().join("tests/golden/kg/queries/impact.txt")).unwrap()
    );
    let output = tsuzuri(
        &root,
        &["kg", "impact", "--from", "base", "--to", "head", "--json"],
    );
    let rows: Vec<serde_json::Value> = stdout(&output)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        rows[0],
        serde_json::json!({"type":"impact","base":"base","head":"head"})
    );
    assert_eq!(
        rows[1],
        serde_json::json!({"type":"change","severity":"breaking","action":"added","kind":"field","name":"Acme::Shop::Cart.Line.tax","old":null,"new":"tax: i64","note":"constructions of the record without it stop compiling"})
    );
    let tests = &rows[rows.len() - 2];
    assert_eq!(tests["mode"], "all");
    assert_eq!(tests["total"], 3);
    assert_eq!(tests["reason"], "a constant or a type changed");
    assert_eq!(
        rows.last().unwrap(),
        &serde_json::json!({"type":"summary","breaking":4,"non_breaking":1,"info":1,"omitted":0})
    );
    // Witness `paths` still populate for a body-only edit (no constant or type change).
    let body_only = root.join("body-only");
    copy("kg_shop", &body_only);
    let cart = std::fs::read_to_string(body_only.join("Cart.tz")).unwrap();
    std::fs::write(
        body_only.join("Cart.tz"),
        cart.replace(
            "line.quantity * line.unit_price",
            "line.unit_price * line.quantity",
        ),
    )
    .unwrap();
    let output = tsuzuri(
        &root,
        &[
            "kg",
            "impact",
            "--from",
            "base",
            "--path",
            "body-only",
            "--json",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let rows: Vec<serde_json::Value> = stdout(&output)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let body_tests = &rows[rows.len() - 2];
    assert_eq!(body_tests["mode"], "some");
    assert_eq!(body_tests["total"], 3);
    assert_eq!(body_tests["paths"].as_array().unwrap().len(), 3);
}

#[test]
fn public_changes_equal_api_diff() {
    let root = scene("api-diff");
    let impact = stdout(&tsuzuri(
        &root,
        &["kg", "impact", "--from", "base", "--to", "head"],
    ));
    let diff = stdout(&tsuzuri(&root, &["api-diff", "base", "head"]));
    let api: Vec<&str> = diff
        .lines()
        .filter(|line| line.starts_with("breaking: ") || line.starts_with("non-breaking: "))
        .collect();
    assert_eq!(api.len(), 3, "{diff}");
    for line in &api {
        assert!(
            impact.lines().any(|other| other == *line),
            "{line}\n{impact}"
        );
    }
    // What only impact reports is a fact, a private change or a warning.
    for line in impact
        .lines()
        .filter(|line| line.starts_with("breaking: ") || line.starts_with("non-breaking: "))
    {
        assert!(api.contains(&line) || line.contains(" effect "), "{line}");
    }
}

fn touched(label: &str, file: &str) -> (PathBuf, String) {
    let root = scene(label);
    let path = root.join("work");
    copy("kg_shop", &path);
    let mut text = std::fs::read_to_string(path.join(file)).unwrap();
    text.push_str("\n// touched\n");
    std::fs::write(path.join(file), text).unwrap();
    let output = tsuzuri(&root, &["kg", "impact", "--from", "base", "--path", "work"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    (root, stdout(&output))
}

#[test]
fn affected_tests_follow_the_changed_module() {
    let (_, text) = touched("main", "Main.tz");
    assert_eq!(
        text,
        "impact: base -> working tree\ntests: 1 of 3 affected\n  test:Acme::Shop::Main.main runs\nsummary: 0 breaking, 0 non-breaking, 0 info\n"
    );
    let (_, text) = touched("cart", "Cart.tz");
    assert!(text.contains("tests: 3 of 3 affected\n"), "{text}");
    let (_, text) = touched("report", "Report.tz");
    assert_eq!(
        text,
        "impact: base -> working tree\ntests: 0 of 3 affected\nsummary: 0 breaking, 0 non-breaking, 0 info\n"
    );
}

#[test]
fn another_compiler_or_no_edges_runs_every_test() {
    let root = scene("compiler");
    let other = root.join("other");
    copy_tree(&root.join("head/target/tz/kg"), &other);
    let manifest = std::fs::read_to_string(other.join("manifest.json")).unwrap();
    std::fs::write(
        other.join("manifest.json"),
        manifest.replace(
            &format!("\"tsuzuri {}\"", env!("CARGO_PKG_VERSION")),
            "\"tsuzuri 0.2.0\"",
        ),
    )
    .unwrap();
    let output = tsuzuri(
        &root,
        &[
            "kg",
            "impact",
            "--from",
            "base/target/tz/kg",
            "--to",
            "other",
        ],
    );
    let text = stdout(&output);
    assert!(
        text.contains("info: skipped facts (the two KGs were built by different compilers or one has no facts)\n"),
        "{text}"
    );
    assert!(
        text.contains("tests: all 3 (the compiler changed)\n"),
        "{text}"
    );
    let bare = root.join("bare");
    copy_tree(&root.join("head/target/tz/kg"), &bare);
    without(&bare, "edges.jsonl");
    let output = tsuzuri(
        &root,
        &[
            "kg",
            "impact",
            "--from",
            "base/target/tz/kg",
            "--to",
            "bare",
        ],
    );
    assert!(
        stdout(&output).contains("tests: all 3 (the KG has no graph)\n"),
        "{}",
        stdout(&output)
    );
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

#[test]
fn many_changes_are_cut_at_the_listing_limit() {
    let root = scene("many");
    let mut cart = std::fs::read_to_string(root.join("head/Cart.tz")).unwrap();
    for index in 0..1003 {
        cart.push_str(&format!(
            "\ndef extra{index:04} :: i64 -> i64 = \\n -> n + {index}\n"
        ));
    }
    std::fs::write(root.join("head/Cart.tz"), cart).unwrap();
    let output = tsuzuri(&root, &["kg", "impact", "--from", "base", "--path", "head"]);
    let text = stdout(&output);
    assert!(
        text.contains("\nnote: 9 more changes not shown\n"),
        "{}",
        &text[text.len().saturating_sub(600)..]
    );
    let output = tsuzuri(
        &root,
        &["kg", "impact", "--from", "base", "--path", "head", "--json"],
    );
    let last: serde_json::Value =
        serde_json::from_str(stdout(&output).lines().last().unwrap()).unwrap();
    assert_eq!(last["omitted"], 9);
}

fn git(cwd: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(arguments)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        stderr(&output)
    );
}

#[test]
fn impact_against_a_git_revision() {
    let root = fresh("git");
    let project = root.join("repo/shop");
    copy("kg_shop", &project);
    git(&root.join("repo"), &["init", "-q"]);
    git(&root.join("repo"), &["add", "."]);
    git(&root.join("repo"), &["commit", "-q", "-m", "base"]);
    copy("kg_shop_head", &project);
    let output = tsuzuri(&project, &["kg", "impact", "--git", "HEAD"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    let first = text.lines().next().unwrap();
    assert!(
        first.starts_with("impact: git ") && first.ends_with(" -> working tree"),
        "{first}"
    );
    assert!(
        text.contains("breaking: added field Acme::Shop::Cart.Line.tax"),
        "{text}"
    );
    let worktrees = Command::new("git")
        .current_dir(&project)
        .args(["worktree", "list"])
        .output()
        .unwrap();
    assert_eq!(
        stdout(&worktrees).lines().count(),
        1,
        "{}",
        stdout(&worktrees)
    );
    for (revision, code, message) in [
        ("-x", 2, "invalid git revision '-x'"),
        ("no-such-branch", 1, "unknown git revision 'no-such-branch'"),
    ] {
        let output = tsuzuri(&project, &["kg", "impact", "--git", revision]);
        assert_eq!(output.status.code(), Some(code), "{revision}");
        assert!(stderr(&output).contains(message), "{}", stderr(&output));
    }
}

/// A project without a manifest at the top of its repository takes its namespace from the
/// repository's directory name, in the checkout of the base too.
#[test]
fn impact_against_a_git_revision_of_a_project_without_a_manifest() {
    let root = fresh("folder-namespace");
    let repo = root.join("shop");
    std::fs::create_dir_all(&repo).unwrap();
    for file in ["Cart.tz", "Main.tz", "Report.tz"] {
        let text = std::fs::read_to_string(repository().join("tests/fixtures/kg_shop").join(file))
            .unwrap();
        // Without a manifest the sources are read with the latest edition, which spells a
        // lambda with a backslash (A22); the fixture is a 2026 package.
        let text: String = text
            .lines()
            .filter(|line| !line.starts_with("namespace "))
            .map(|line| {
                format!(
                    "{}\n",
                    line.replace("using Acme::Shop", "using Shop")
                        .replace("(0, i -> ", "(0, \\i -> ")
                )
            })
            .collect();
        std::fs::write(repo.join(file), text).unwrap();
    }
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    let output = tsuzuri(&repo, &["kg", "impact", "--git", "HEAD"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.ends_with("tests: 0 of 3 affected\nsummary: 0 breaking, 0 non-breaking, 0 info\n"),
        "{text}"
    );
}

/// The head's graph may be where the base's is: the base is read in full before the head's graph
/// replaces it (`--from` the project's own graph, and `--git` or `test --affected` with
/// `TSUZURI_KG_DIR`, which names only the working tree's graph).
#[test]
fn impact_against_the_graph_that_the_head_replaces() {
    let root = fresh("same-dir");
    let project = root.join("repo/shop");
    copy("kg_shop", &project);
    assert!(tsuzuri(&project, &["kg", "build"]).status.success());
    git(&root.join("repo"), &["init", "-q"]);
    std::fs::write(root.join("repo/.gitignore"), "target/\n").unwrap();
    git(&root.join("repo"), &["add", "."]);
    git(&root.join("repo"), &["commit", "-q", "-m", "base"]);
    copy("kg_shop_head", &project);
    let effect = "breaking: added effect io on Acme::Shop::Cart.line_total (reached by 4 functions and 3 tests)\n";
    let shared = root.join("shared");
    let with_shared = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .current_dir(&project)
            .args(arguments)
            .env_remove("TSUZURI_KG")
            .env("TSUZURI_KG_DIR", &shared)
            .output()
            .unwrap()
    };
    let output = with_shared(&["kg", "impact", "--git", "HEAD"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains(effect), "{}", stdout(&output));
    let output = with_shared(&["test", ".", "--affected", "HEAD"]);
    assert!(
        stdout(&output).contains("affected: all 3 tests (a constant or a type changed)"),
        "{}{}",
        stdout(&output),
        stderr(&output)
    );
    // The graph that the head refreshes is the base.
    let output = tsuzuri(&project, &["kg", "impact", "--from", "target/tz/kg"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.starts_with("impact: target/tz/kg -> working tree\n"),
        "{text}"
    );
    assert!(text.contains(effect), "{text}");
}

/// `test --affected` with the project's own graph as BASE: the base is read whole before the
/// command writes the project's new graph in its place.
#[test]
fn test_affected_against_the_projects_own_graph() {
    let root = fresh("own-graph");
    let project = root.join("shop");
    copy("kg_shop", &project);
    assert!(tsuzuri(&project, &["kg", "build"]).status.success());
    copy("kg_shop_head", &project);
    let output = tsuzuri(&project, &["test", ".", "--affected", "target/tz/kg"]);
    assert!(
        stdout(&output).contains("affected: all 3 tests (a constant or a type changed)\n"),
        "{}{}",
        stdout(&output),
        stderr(&output)
    );
    // The command wrote the head's graph there: nothing changed since.
    let output = tsuzuri(&project, &["test", ".", "--affected", "target/tz/kg"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("affected: 0 of 3 tests (target/tz/kg)\n"),
        "{}",
        stdout(&output)
    );
}

/// An affected test that the head's graph does not number (no `tests.jsonl`) is not dropped:
/// every test runs.
#[test]
fn affected_tests_that_the_graph_does_not_number_run_all() {
    let root = fresh("unnumbered");
    let project = root.join("shop");
    copy("kg_shop", &project);
    assert!(tsuzuri(&project, &["kg", "build"]).status.success());
    copy_tree(&project.join("target/tz/kg"), &root.join("base"));
    let main = project.join("Main.tz");
    let text = std::fs::read_to_string(&main).unwrap();
    std::fs::write(&main, format!("{text}\n// touched\n")).unwrap();
    assert!(tsuzuri(&project, &["kg", "build"]).status.success());
    without(&project.join("target/tz/kg"), "tests.jsonl");
    let base = root.join("base");
    let output = tsuzuri(
        &project,
        &["test", ".", "--affected", base.to_str().unwrap()],
    );
    let text = stdout(&output);
    assert!(
        text.contains("tests (the KG does not number every affected test)\n"),
        "{text}{}",
        stderr(&output)
    );
    assert_eq!(output.status.code(), Some(0), "{text}{}", stderr(&output));
    assert!(text.contains("3 passed"), "{text}");
}

#[test]
fn test_affected_runs_only_the_reached_tests() {
    let root = scene("affected");
    let edited = root.join("edited");
    copy("kg_shop", &edited);
    let main = std::fs::read_to_string(edited.join("Main.tz")).unwrap();
    std::fs::write(edited.join("Main.tz"), main.replace("== 250)", "== 251)")).unwrap();
    let output = tsuzuri(&root, &["test", "edited", "--affected", "base"]);
    assert_eq!(output.status.code(), Some(1));
    let text = stdout(&output);
    assert!(
        text.starts_with("affected: 1 of 3 tests (base)\n"),
        "{text}"
    );
    assert!(text.contains("not ok 3 - Main main runs"), "{text}");
    let output = tsuzuri(&root, &["test", "edited", "--affected", "base", "--json"]);
    assert_eq!(
        stdout(&output).lines().next().unwrap(),
        "{\"type\":\"affected\",\"mode\":\"some\",\"affected\":1,\"total\":3,\"base\":\"base\",\"reason\":null}"
    );
    let report = root.join("report");
    copy("kg_shop", &report);
    let text = std::fs::read_to_string(report.join("Report.tz")).unwrap();
    std::fs::write(
        report.join("Report.tz"),
        text.replace("Cart.total lines)", "Cart.total lines + 0)"),
    )
    .unwrap();
    let output = tsuzuri(&root, &["test", "report", "--affected", "base"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "affected: 0 of 3 tests (base)\n");
    for (arguments, message) in [
        (
            vec!["check", "edited", "--affected", "base"],
            "--affected is only valid with test",
        ),
        (
            vec!["test", "edited", "--affected", "base", "--index", "0"],
            "--affected cannot be combined with --filter or --index",
        ),
        (
            vec!["test", "edited", "--affected", "base", "--no-kg"],
            "--affected needs the KG; remove --no-kg or TSUZURI_KG=0",
        ),
    ] {
        let output = tsuzuri(&root, &arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(stderr(&output).contains(message), "{}", stderr(&output));
    }
}

/// A repository at `root/repo` whose first commit holds `kg_shop` in `shop/`.
fn repository_with_shop(label: &str) -> (PathBuf, PathBuf) {
    let root = fresh(label);
    let repo = root.join("repo");
    copy("kg_shop", &repo.join("shop"));
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    (root, repo)
}

fn git_output(cwd: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(arguments)
        .output()
        .unwrap();
    stdout(&output)
}

/// `kg impact --git` with TMPDIR (TEMP on Windows) in `temporary`.
fn impact_git(cwd: &Path, temporary: &Path, arguments: &[&str]) -> Output {
    std::fs::create_dir_all(temporary).unwrap();
    Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .current_dir(cwd)
        .args(arguments)
        .env_remove("TSUZURI_KG")
        .env_remove("TSUZURI_KG_DIR")
        .env("TMPDIR", temporary)
        .env("TEMP", temporary)
        .env("TMP", temporary)
        .output()
        .unwrap()
}

fn leftovers(temporary: &Path) -> Vec<String> {
    std::fs::read_dir(temporary)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".tsuzuri-"))
        .collect()
}

#[test]
fn worktree_is_removed_on_success_and_on_failure() {
    let (root, repo) = repository_with_shop("worktree");
    let project = repo.join("shop");
    let temporary = root.join("tmp");
    copy("kg_shop_head", &project);
    let output = impact_git(&project, &temporary, &["kg", "impact", "--git", "HEAD"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(git_output(&repo, &["worktree", "list"]).lines().count(), 1);
    assert!(
        leftovers(&temporary).is_empty(),
        "{:?}",
        leftovers(&temporary)
    );
    // A head that does not type-check fails after the checkout, which is removed all the same.
    let mut cart = std::fs::read_to_string(project.join("Cart.tz")).unwrap();
    cart.push_str("\ndef broken :: i64 = \"text\"\n");
    std::fs::write(project.join("Cart.tz"), cart).unwrap();
    let output = impact_git(&project, &temporary, &["kg", "impact", "--git", "HEAD"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(git_output(&repo, &["worktree", "list"]).lines().count(), 1);
    assert!(
        leftovers(&temporary).is_empty(),
        "{:?}",
        leftovers(&temporary)
    );
}

#[test]
fn git_status_is_unchanged() {
    let (root, repo) = repository_with_shop("status");
    let project = repo.join("shop");
    std::fs::write(project.join("notes.txt"), "untracked\n").unwrap();
    let main = std::fs::read_to_string(project.join("Main.tz")).unwrap();
    std::fs::write(project.join("Main.tz"), main.replace("== 250)", "== 251)")).unwrap();
    git(&repo, &["branch", "side"]);
    let state = || {
        [
            vec!["status", "--porcelain=v1", "-uall"],
            vec!["stash", "list"],
            vec!["branch", "--list"],
            vec!["rev-parse", "HEAD"],
            vec!["for-each-ref"],
            vec!["worktree", "list", "--porcelain"],
        ]
        .iter()
        .map(|arguments| git_output(&repo, arguments))
        .collect::<Vec<_>>()
    };
    // impact writes the head's graph into the project (untracked files): build it before the
    // snapshot, so that the comparison sees only what impact itself does.
    assert!(tsuzuri(&project, &["kg", "build"]).status.success());
    let before = state();
    let output = impact_git(
        &project,
        &root.join("tmp"),
        &["kg", "impact", "--git", "HEAD"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(state(), before);
}

#[cfg(unix)]
#[test]
fn hooks_do_not_run() {
    use std::os::unix::fs::PermissionsExt;
    let (root, repo) = repository_with_shop("hooks");
    let marker = root.join("marker");
    let hook = repo.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        format!("#!/bin/sh\necho ran > '{}'\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let output = impact_git(
        &repo.join("shop"),
        &root.join("tmp"),
        &["kg", "impact", "--git", "HEAD"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(!marker.exists());
}

#[test]
fn unknown_revision_and_not_a_repository() {
    let (root, repo) = repository_with_shop("unknown");
    let output = impact_git(
        &repo.join("shop"),
        &root.join("tmp"),
        &["kg", "impact", "--git", "nope"],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("error[E2000]: unknown git revision 'nope'"),
        "{}",
        stderr(&output)
    );
    let outside = fresh("outside");
    copy("kg_shop", &outside.join("shop"));
    let output = impact_git(
        &outside.join("shop"),
        &outside.join("tmp"),
        &["kg", "impact", "--git", "HEAD"],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("error[E2001]"),
        "{}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("is not inside a git repository"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn project_directory_missing_at_revision() {
    let root = fresh("missing");
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("README"), "x\n").unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    copy("kg_shop", &repo.join("app"));
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "app"]);
    let sha = git_output(&repo, &["rev-parse", "HEAD~1"]);
    let output = impact_git(
        &repo,
        &root.join("tmp"),
        &["kg", "impact", "--git", "HEAD~1", "--path", "app"],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains(&format!(
            "the project directory 'app' does not exist at git revision 'HEAD~1' ({})",
            &sha[..12]
        )),
        "{}",
        stderr(&output)
    );
    assert_eq!(git_output(&repo, &["worktree", "list"]).lines().count(), 1);
}

/// The test numbers in the output of `tsuzuri test` (failed) or `--list` (listed).
fn numbers(text: &str, failed: bool) -> std::collections::BTreeSet<usize> {
    text.lines()
        .filter_map(|line| {
            if failed {
                let rest = line.strip_prefix("not ok ")?;
                rest.split(' ').next()?.parse::<usize>().ok().map(|n| n - 1)
            } else {
                line.split(' ').next()?.parse::<usize>().ok()
            }
        })
        .collect()
}

#[test]
fn affected_tests_cover_every_failing_test() {
    let root = fresh("differential");
    copy("kg_shop", &root.join("shop"));
    // G28 appendix C-3 and F-6: one edit each, and the number of tests it selects.
    let edits = [
        (
            "E1",
            "Cart.tz",
            "line.quantity * line.unit_price",
            "line.quantity + line.unit_price",
            3,
        ),
        ("E2", "Main.tz", "== 250", "== 251", 1),
        ("E3", "Cart.tz", "let mut sum = 0", "let mut sum = 1", 3),
        (
            "E4",
            "Report.tz",
            "(Cart.total lines)",
            "(Cart.total lines + 0)",
            0,
        ),
        ("E5", "Main.tz", "    0", "    1", 1),
    ];
    for (name, file, from, to, size) in edits {
        let copy_dir = root.join(name);
        copy("kg_shop", &copy_dir);
        let text = std::fs::read_to_string(copy_dir.join(file)).unwrap();
        assert!(text.contains(from), "{name}");
        std::fs::write(copy_dir.join(file), text.replacen(from, to, 1)).unwrap();
        // The reference is a run of all three tests: one that stops before it runs them (a
        // compile error) would fail none and prove nothing.
        let run = stdout(&tsuzuri(&root, &["test", name]));
        let results = run
            .lines()
            .filter(|line| line.starts_with("ok ") || line.starts_with("not ok "))
            .count();
        assert_eq!(results, 3, "{name}: {run}");
        let failed = numbers(&run, true);
        let listed = tsuzuri(&root, &["test", name, "--affected", "shop", "--list"]);
        assert_eq!(listed.status.code(), Some(0), "{name}: {}", stderr(&listed));
        let selected = numbers(&stdout(&listed), false);
        assert!(
            failed.is_subset(&selected),
            "{name}: {failed:?} {selected:?}"
        );
        assert_eq!(selected.len(), size, "{name}: {}", stdout(&listed));
        assert!(
            stdout(&listed).starts_with(&format!("affected: {size} of 3 tests (shop)\n")),
            "{name}"
        );
    }
}

#[test]
fn affected_with_no_changes_runs_nothing() {
    let root = fresh("unchanged");
    copy("kg_shop", &root.join("shop"));
    let output = tsuzuri(&root, &["test", "shop", "--affected", "shop"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "affected: 0 of 3 tests (shop)\n");
}

#[test]
fn affected_all_when_the_manifest_changes() {
    let root = fresh("manifest");
    copy("kg_shop", &root.join("shop"));
    copy("kg_shop", &root.join("bumped"));
    let manifest = std::fs::read_to_string(root.join("bumped/Tsuzuri.toml")).unwrap();
    std::fs::write(
        root.join("bumped/Tsuzuri.toml"),
        manifest.replace("version = \"0.1.0\"", "version = \"0.2.0\""),
    )
    .unwrap();
    let output = tsuzuri(&root, &["test", "bumped", "--affected", "shop", "--list"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "affected: all 3 tests (the manifest or a dependency changed)\n0 Cart.line total\n1 Cart.empty cart\n2 Main.main runs\n"
    );
    // Changing the manifest together with an unrelated source comment must still run all tests.
    let report = std::fs::read_to_string(root.join("bumped/Report.tz")).unwrap();
    std::fs::write(root.join("bumped/Report.tz"), format!("{report}// note\n")).unwrap();
    let output = tsuzuri(&root, &["test", "bumped", "--affected", "shop", "--list"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "affected: all 3 tests (the manifest or a dependency changed)\n0 Cart.line total\n1 Cart.empty cart\n2 Main.main runs\n"
    );
}

#[test]
fn gc82_affected_tests_cover_consts_types_deletions_and_other_forms() {
    let root = fresh("gc82");
    let write_files = |dir: &Path, files: &[(&str, &str)]| {
        std::fs::create_dir_all(dir).unwrap();
        for (rel, text) in files {
            let path = dir.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    };
    let base_files: &[(&str, &str)] = &[
        (
            "Tsuzuri.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
        ),
        ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
        ("Limits.tz", "const MAX: i64 = 10\n"),
        (
            "Ver.tz",
            "record Ver { major: i64, minor: i64 } deriving (Eq, Ord)\n",
        ),
        ("Id.tz", "type Id = i32\n"),
        (
            "Shape.tt",
            "class Shape<'a> {\n    def area :: ref 'a -> i64\n    def twice :: ref 'a -> i64 = \\s -> 2 * Shape.area s\n}\n",
        ),
        (
            "Sq.tz",
            "record Sq { side: i64 }\ninstance Shape<Sq> {\n    fn area s = s.side * s.side\n    fn twice _ = 100\n}\n",
        ),
        ("Rate.tz", "def tax :: unit -> i64 = \\() -> 1\n"),
        ("Eu/Rate.tz", "def tax :: unit -> i64 = \\() -> 2\n"),
        (
            "Eu/Bill.tz",
            "def total :: i64 -> i64 = \\n -> n + Rate.tax ()\n",
        ),
        (
            "Eu/T.tz",
            "test \"hidden\" = assert (Bill.total 10 == 12)\n",
        ),
        (
            "T.tz",
            "test \"const\" = assert (Limits.MAX == 10)\n\
             test \"order\" = assert (Ver { major: 1, minor: 9 } < Ver { major: 2, minor: 0 })\n\
             test \"alias\" =\n    let x: Id = 2147483647\n    assert (Int.wrapping_add x 1 < 0)\n\
             test \"override\" = assert (Shape.twice (ref Sq { side: 3 }) == 100)\n",
        ),
    ];
    write_files(&root.join("base"), base_files);
    assert!(tsuzuri(&root, &["test", "base"]).status.success());

    // A & B: const value, record field reorder, type alias target -> all tests with reason.
    for (name, file, old, new) in [
        ("a-const", "Limits.tz", "10", "5"),
        (
            "b-order",
            "Ver.tz",
            "major: i64, minor: i64",
            "minor: i64, major: i64",
        ),
        ("b-alias", "Id.tz", "i32", "i64"),
    ] {
        let dir = root.join(name);
        copy_tree(&root.join("base"), &dir);
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        std::fs::write(dir.join(file), text.replace(old, new)).unwrap();
        let output = tsuzuri(&root, &["test", name, "--affected", "base"]);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{name}: {}{}",
            stdout(&output),
            stderr(&output)
        );
        assert!(
            stdout(&output).contains("affected: all 5 tests (a constant or a type changed)\n"),
            "{name}: {}",
            stdout(&output)
        );
    }

    // C: removing an instance override and removing a shadowing module -> 1 of 5 tests, exit 1.
    let c_override = root.join("c-override");
    copy_tree(&root.join("base"), &c_override);
    let sq = std::fs::read_to_string(c_override.join("Sq.tz")).unwrap();
    std::fs::write(
        c_override.join("Sq.tz"),
        sq.replace("    fn twice _ = 100\n", ""),
    )
    .unwrap();
    let output = tsuzuri(&root, &["test", "c-override", "--affected", "base"]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}{}",
        stdout(&output),
        stderr(&output)
    );
    assert!(
        stdout(&output).contains("affected: 1 of 5 tests (base)\n"),
        "{}",
        stdout(&output)
    );

    let c_hidden = root.join("c-hidden");
    copy_tree(&root.join("base"), &c_hidden);
    std::fs::remove_file(c_hidden.join("Eu/Rate.tz")).unwrap();
    let output = tsuzuri(&root, &["test", "c-hidden", "--affected", "base"]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}{}",
        stdout(&output),
        stderr(&output)
    );
    assert!(
        stdout(&output).contains("affected: 1 of 5 tests (base)\n"),
        "{}",
        stdout(&output)
    );

    // Non-declaration edits leave `declarations` unchanged -> 0 of 5 tests.
    let c_base = root.join("const-def-base");
    write_files(
        &c_base,
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
            ),
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
            (
                "Limits.tz",
                "const MAX: i64 = 10\n\
                 const def pick :: i64 -> i64 = \\n ->\n\
                     match n with\n\
                     | 0 -> 1\n\
                     | _ -> 2\n",
            ),
            ("T.tz", "test \"const\" = assert (Limits.MAX == 10)\n"),
        ],
    );
    for (name, edit) in [
        (
            "add-fn",
            "const MAX: i64 = 10\ndef other :: unit -> i64 = \\() -> 1\n",
        ),
        ("comment-above-const", "\n// comment\nconst MAX: i64 = 10\n"),
    ] {
        let dir = root.join(name);
        copy_tree(&c_base, &dir);
        let text = std::fs::read_to_string(dir.join("Limits.tz")).unwrap();
        std::fs::write(
            dir.join("Limits.tz"),
            text.replace("const MAX: i64 = 10\n", edit),
        )
        .unwrap();
        let output = tsuzuri(&root, &["test", name, "--affected", "const-def-base"]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{name}: {}{}",
            stdout(&output),
            stderr(&output)
        );
        assert!(
            stdout(&output).contains("affected: 0 of 1 tests (const-def-base)\n"),
            "{name}: {}",
            stdout(&output)
        );
    }

    // All 13 other-form cases: every failing test appears in `--affected --list`.
    let other_base = root.join("other-base");
    write_files(
        &other_base,
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
            ),
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
            (
                "Lib.tz",
                "const N: i64 = 3\n\
                 const XS: [i64] = [10, 20, 30]\n\
                 const def twice :: i64 -> i64 = \\x -> x * 2\n\
                 const def swap :: (i64 * i64) -> i64 = \\(a, b) -> a - b\n",
            ),
            (
                "Kind.tz",
                "union Level = Low | High deriving (Eq, Ord)\n\
                 type Id = i32\n\
                 record Pair { a: i64, b: i64 } deriving (Display)\n\
                 record Cell { v: i32 }\n\
                 record J { @json \"alpha\" v: i32 } deriving (Encode)\n\
                 @packed(i32u)\n\
                 record B { x: i8 @bits(3), y: i8u @bits(5) }\n",
            ),
            (
                "Use.tz",
                "const DOUBLED: i64 = Lib.N + 0\n\n\
                 const MADE: i64 = Lib.twice 4\n\n\
                 const S: i64 = Lib.swap (5, 3)\n\n\
                 def below :: i64 -> bool = \\n -> n < Lib.N\n\n\
                 def limited :: i64 -> i64 = \\n ->\n\
                     @requires n < Lib.N\n\
                     n\n\n\
                 record Buf { data: [i64; Lib.N] }\n\n\
                 def size :: unit -> i64 = \\() ->\n\
                     let b = Buf { data: [1, 2, 3] }\n\
                     b.data.length\n\n\
                 def urgent :: Kind.Level -> bool = \\l -> l > Kind.Low\n\n\
                 def next :: Kind.Id -> Kind.Id = \\x -> Int.wrapping_add x 1\n",
            ),
            (
                "T.tz",
                "test \"below\" = assert (Use.below 2)\n\
                 test \"doubled\" = assert (Use.DOUBLED == 3)\n\
                 test \"limited\" = assert (Use.limited 2 == 2)\n\
                 test \"size\" = assert (Use.size () == 3)\n\
                 test \"xs\" = assert (Lib.XS[1] == 20)\n\
                 test \"made\" = assert (Use.MADE == 8)\n\
                 test \"urgent\" = assert (Use.urgent Kind.High && Kind.Low < Kind.High)\n\
                 test \"next\" = assert (Use.next 2147483647 < 0)\n\
                 test \"display\" = assert (str (Kind.Pair { a: 1, b: 2 }) == \"Pair { a: 1, b: 2 }\")\n\
                 test \"cell\" = assert (Int.wrapping_add (Kind.Cell { v: 2147483647 }).v 1 < 0)\n\
                 test \"swap\" = assert (Use.S == 2)\n\
                 test \"json\" = assert (Utf8String.contains u8\"alpha\" (ref (Result.get (Json.serialize (ref Kind.J { v: 1 })))))\n\
                 test \"bits\" = assert ((Kind.B { x: 1i8, y: 7i8u }).y == 7i8u)\n",
            ),
        ],
    );
    let base_test_run = tsuzuri(&root, &["test", "other-base"]);
    assert!(
        base_test_run.status.success(),
        "{}{}",
        stdout(&base_test_run),
        stderr(&base_test_run)
    );
    let numbers = |text: &str, only_failed: bool| -> std::collections::BTreeSet<usize> {
        text.lines()
            .filter_map(|line| {
                let rest = if only_failed {
                    line.strip_prefix("not ok ")?
                } else {
                    line
                };
                rest.split_whitespace().next()?.parse::<usize>().ok()
            })
            .collect()
    };
    for (idx, (file, old, new)) in [
        ("Lib.tz", "const N: i64 = 3", "const N: i64 = 2"),
        ("Lib.tz", "[10, 20, 30]", "[10, 99, 30]"),
        ("Lib.tz", "\\x -> x * 2", "\\x -> x * 3"),
        ("Lib.tz", "\\(a, b) -> a - b", "\\(b, a) -> a - b"),
        ("Kind.tz", "Low | High", "High | Low"),
        ("Kind.tz", "type Id = i32", "type Id = i64"),
        ("Kind.tz", "a: i64, b: i64", "b: i64, a: i64"),
        (
            "Kind.tz",
            "record Cell { v: i32 }",
            "record Cell { v: i64 }",
        ),
        ("Kind.tz", "@json \"alpha\"", "@json \"beta\""),
        ("Kind.tz", "y: i8u @bits(5)", "y: i8u @bits(2)"),
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("other-{idx}");
        let dir = root.join(&name);
        copy_tree(&other_base, &dir);
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        std::fs::write(dir.join(file), text.replace(old, new)).unwrap();
        if idx == 0 {
            let use_text = std::fs::read_to_string(dir.join("Use.tz")).unwrap();
            std::fs::write(
                dir.join("Use.tz"),
                use_text.replace("data: [1, 2, 3]", "data: [1, 2]"),
            )
            .unwrap();
        }
        let listed = tsuzuri(
            &root,
            &["test", &name, "--affected", "other-base", "--list"],
        );
        assert_eq!(listed.status.code(), Some(0), "{name}: {}", stderr(&listed));
        assert!(
            stdout(&listed).contains("a constant or a type changed"),
            "{name}: {}",
            stdout(&listed)
        );
        let selected: std::collections::BTreeSet<usize> = stdout(&listed)
            .lines()
            .filter_map(|line| line.split_whitespace().next()?.parse::<usize>().ok())
            .collect();
        let run = stdout(&tsuzuri(&root, &["test", &name]));
        let failed: std::collections::BTreeSet<usize> = numbers(&run, true)
            .into_iter()
            .map(|n| n.saturating_sub(1))
            .collect();
        assert!(!failed.is_empty(), "{name}: {run}");
        assert!(
            failed.is_subset(&selected),
            "{name}: failed={failed:?} selected={selected:?}\n{run}"
        );
    }
}

#[test]
fn affected_value_is_a_directory_a_kg_or_a_revision() {
    let (_, repo) = repository_with_shop("values");
    // The base commit, then a commit that leaves the project as it is.
    std::fs::write(repo.join("README"), "x\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "readme"]);
    git(&repo, &["branch", "base", "HEAD~1"]);
    copy("kg_shop", &repo.join("base"));
    assert!(tsuzuri(&repo, &["kg", "build", "base"]).status.success());
    let main = std::fs::read_to_string(repo.join("shop/Main.tz")).unwrap();
    std::fs::write(
        repo.join("shop/Main.tz"),
        main.replace("== 250)", "== 251)"),
    )
    .unwrap();
    for value in [
        "base/target/tz/kg",
        "base",
        "./base",
        "HEAD~1",
        "refs/heads/base",
    ] {
        let output = tsuzuri(&repo, &["test", "shop", "--affected", value, "--list"]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{value}: {}",
            stderr(&output)
        );
        assert_eq!(
            stdout(&output),
            format!("affected: 1 of 3 tests ({value})\n2 Main.main runs\n"),
            "{value}"
        );
    }
}

#[test]
fn gc88_affected_tests_cover_std_instances_defaults_and_type_functions() {
    let root = fresh("gc88-affected");
    let base = root.join("base");
    std::fs::create_dir_all(&base).unwrap();
    let files: &[(&str, &str)] = &[
        (
            "Tsuzuri.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
        ),
        ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
        (
            "Calc.tz",
            "\
def plus :: i64 -> i64 -> i64 = \\a b -> a + b

def same :: i64 -> i64 -> bool = \\a b -> a == b

def bye :: i64 -> unit = \\n -> assert (n == 1)

def double :: i64 -> i64 = \\n -> n * 2
",
        ),
        ("Side.tz", "def sides :: i64 -> i64 = \\n -> n * 4\n"),
        (
            "Money.tz",
            "\
record Money { n: i64 }

instance Add<Money> { fn add a b = Money { n: Calc.plus a.n b.n } }

instance Eq<Money> {
    fn eq a b = Calc.same a.n b.n
    fn ne a b = not (Calc.same a.n b.n)
}

instance Drop<Money> { fn drop _m = Calc.bye 1 }
",
        ),
        (
            "Shape.tt",
            "\
class Shape<'a> {
    def edge :: ref 'a -> i64
    def twice :: ref 'a -> i64 = \\s -> Calc.double (Shape.edge s)
}
",
        ),
        (
            "Sq.tz",
            "\
record Sq { side: i64 }

instance Shape<Sq> { fn edge s = Side.sides s.side }

def make :: unit -> dyn Shape = \\() -> Dyn.of (Sq { side: 3 })
",
        ),
        (
            "Point.tz",
            "record Point { x: i64 }\n\ndef size :: Point -> i64 = \\p -> p.x\n",
        ),
        (
            "Next.tz",
            "def next :: 'T -> i64\n    @'T : #size = \\v -> 'T.size v + 1\n",
        ),
        (
            "T.tz",
            "\
test \"operator\" =
    let m = Money { n: 1 } + Money { n: 2 }
    assert (m.n == 3)

test \"tuple\" = assert ((Money { n: 1 }, 5) == (Money { n: 1 }, 5))

test \"maybe\" = assert (Some (Money { n: 1 }) == Some (Money { n: 1 }))

test \"default\" = assert (Shape.twice (ref Sq { side: 3 }) == 24)

test \"member\" = assert (Next.next (Point { x: 3 }) == 4)

test \"dyn\" =
    let d = Sq.make ()
    assert (Shape.edge d == 12)
",
        ),
    ];
    for (name, body) in files {
        std::fs::write(base.join(name), body).unwrap();
    }
    let build = tsuzuri(&root, &["kg", "build", "base"]);
    assert!(build.status.success(), "{}", stderr(&build));

    let cases = [
        (
            "plus",
            "Calc.tz",
            "a + b",
            "a - b",
            "affected: all 6 tests (an instance of a std class reaches the change)",
        ),
        (
            "same",
            "Calc.tz",
            "a == b",
            "a != b",
            "affected: all 6 tests (an instance of a std class reaches the change)",
        ),
        (
            "bye",
            "Calc.tz",
            "n == 1",
            "n == 2",
            "affected: all 6 tests (an instance of a std class reaches the change)",
        ),
        (
            "double",
            "Calc.tz",
            "n * 2",
            "n * 3",
            "affected: all 6 tests (an instance of a std class reaches the change)",
        ),
        (
            "sides",
            "Side.tz",
            "n * 4",
            "n * 5",
            "affected: 2 of 6 tests (base)",
        ),
        (
            "size",
            "Point.tz",
            "p.x",
            "p.x * 2",
            "affected: 1 of 6 tests (base)",
        ),
    ];
    for (label, file, from, to, header) in cases {
        let head = root.join(format!("head-{label}"));
        std::fs::create_dir_all(&head).unwrap();
        for (name, body) in files {
            let content = if *name == file {
                body.replace(from, to)
            } else {
                (*body).to_owned()
            };
            std::fs::write(head.join(name), content).unwrap();
        }
        let name = format!("head-{label}");
        let listed = tsuzuri(&root, &["test", &name, "--affected", "base", "--list"]);
        assert_eq!(
            listed.status.code(),
            Some(0),
            "{label}: {}",
            stderr(&listed)
        );
        let out = stdout(&listed);
        assert!(
            out.lines().next() == Some(header),
            "{label}: expected '{header}', got:\n{out}"
        );
        let selected = numbers(&out, false);
        let run = stdout(&tsuzuri(&root, &["test", &name]));
        let failed = numbers(&run, true);
        assert!(!failed.is_empty(), "{label}: {run}");
        assert!(
            failed.is_subset(&selected),
            "{label}: failed={failed:?} selected={selected:?}\n{run}"
        );
    }
}
