use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use tsuzuri::driver::Project;
use tsuzuri::lexer::{self, EDITION_KEYWORDS};
use tsuzuri::syntax::{Edition, TokenKind};

/// A fresh root with the given files, each at a path below it.
fn root(label: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-editions-{label}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    root
}

fn tsuzuri(arguments: &[&std::ffi::OsStr]) -> (Option<i32>, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(arguments)
        .output()
        .unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

const APP: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\nhelper = { path = \"../helper\" }\n";
const HELPER: &str = "[package]\nname = \"helper\"\nversion = \"0.1.0\"\n";

#[test]
fn calver_version_and_repl_banner_match_crate_version() {
    let version = env!("CARGO_PKG_VERSION");
    let (date, build) = version
        .split_once("+stable.")
        .expect("compiler version must carry +stable.N metadata");
    let parts: Vec<&str> = date.split('.').collect();
    assert!(
        parts.len() == 3
            && parts.iter().all(|part| !part.is_empty()
                && !part.starts_with('0')
                && part.bytes().all(|b| b.is_ascii_digit()))
            && !build.is_empty()
            && !build.starts_with('0')
            && build.bytes().all(|b| b.is_ascii_digit()),
        "{version}"
    );
    let (status, stdout, stderr) = tsuzuri(&["--version".as_ref()]);
    assert_eq!((status, stderr.as_str()), (Some(0), ""));
    assert_eq!(stdout, format!("tsuzuri {version}\n"));

    let mut repl_out = Vec::new();
    let mut repl_err = Vec::new();
    tsuzuri::repl::run(
        tsuzuri::repl::ReplOptions::default(),
        std::io::Cursor::new(&b":quit\n"[..]),
        &mut repl_out,
        &mut repl_err,
        true,
    )
    .unwrap();
    assert!(
        repl_err.is_empty(),
        "{}",
        String::from_utf8_lossy(&repl_err)
    );
    let banner = String::from_utf8(repl_out).unwrap();
    assert!(
        banner.starts_with(&format!("Tsuzuri {version} REPL; enter :quit to exit")),
        "{banner}"
    );
}

#[test]
fn analyze_current_helpers_use_unified_specification() {
    let source = "def size :: string -> i64 = \\text -> text.length\n\
        let xs = [10, 20, 30, 40]\n\
        let text = \"abc\"\n\
        size text + text.length + (ref xs[1..3]).length + xs[^0]\n";
    tsuzuri::analyze_current(source).unwrap();
    tsuzuri::analyze_modules_current(&[
        ("Lib.tz", "def measure :: string -> i64 = \\s -> s.length\n"),
        ("Main.tz", "let s = \"hi\"\nLib.measure s + s.length\n"),
    ])
    .unwrap();
    tsuzuri::analyze_current("let x = 86uy\nx\n").unwrap();
    let legacy = tsuzuri::analyze_current("let x = 86l\nx\n").unwrap_err();
    assert_eq!(legacy.code, "E0001");
    let err = tsuzuri::analyze_current("let x = 1\nlet r = &x\nderef r\n").unwrap_err();
    assert_eq!(err.code, "E0004");
    assert_eq!(err.message, "'&' is not allowed; write 'ref'");
}

#[test]
fn all_projects_use_unified_specification_with_or_without_manifest() {
    let root = root(
        "unified",
        &[
            ("app/Tsuzuri.toml", APP),
            (
                "app/Main.tz",
                "def read_len :: string -> i64 = \\text -> text.length\n\
                 def main :: unit -> i32 = \\() ->\n\
                     let s = \"abc\"\n\
                     let xs = [10, 20, 30, 40]\n\
                     (read_len s + s.length + (ref xs[1..3]).length + Helper::Util.answer ()) as i32\n",
            ),
            ("helper/Tsuzuri.toml", HELPER),
            (
                "helper/Util.tz",
                "def answer :: unit -> i64 = \\() ->\n    let xs = [1, 2, 3]\n    (ref xs[0..1]).length\n",
            ),
        ],
    );
    for project in [
        Project::load(&root.join("app")).unwrap(),
        Project::load_for_tests(&root.join("app")).unwrap(),
        Project::load_for_docs(&root.join("app")).unwrap(),
    ] {
        assert!(
            project
                .sources
                .iter()
                .all(|source| source.edition == Edition::LATEST)
        );
        assert!(
            project
                .manifests
                .iter()
                .all(|manifest| manifest.edition == Edition::LATEST)
        );
        project.analyze_all().unwrap();
    }
    let loose = self::root("loose", &[("Main.tz", "let xs = [1, 2, 3]\nxs[^0]\n")]);
    for project in [
        Project::load(&loose).unwrap(),
        Project::load(&loose.join("Main.tz")).unwrap(),
    ] {
        assert!(project.manifests.is_empty());
        assert!(
            project
                .sources
                .iter()
                .all(|source| source.edition == Edition::LATEST)
        );
        project.analyze_all().unwrap();
    }
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(loose).unwrap();
}

#[test]
fn rejects_edition_and_unknown_manifest_keys_with_e0002() {
    let main = "42\n";
    let expected = "unknown package key; expected name, version, or namespace";
    for keys in [
        "edition = \"2026\"\n",
        "edition = \"2027\"\n",
        "edition = \"2028\"\n",
        "edition = 2028\n",
        "license = \"MIT\"\n",
    ] {
        let manifest = format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\n{keys}");
        let root = root("reject", &[("Tsuzuri.toml", &manifest), ("Main.tz", main)]);
        let error = Project::load(&root).unwrap_err();
        assert_eq!(error.diagnostic.code, "E0002", "{keys}");
        assert_eq!(
            error.diagnostic.kind,
            Some("unknown_manifest_key"),
            "{keys}"
        );
        assert_eq!(error.diagnostic.message, expected, "{keys}");
        assert!(error.path.ends_with("Tsuzuri.toml"), "{keys}");
        let (status, _, stderr) = tsuzuri(&["check".as_ref(), root.as_os_str()]);
        assert_eq!(status, Some(1), "{keys}");
        assert!(stderr.contains("error[E0002]"), "{stderr}");
        assert!(stderr.contains(expected), "{stderr}");
        std::fs::remove_dir_all(root).unwrap();
    }
    // A dependency's manifest is validated with the same rule.
    let root = root(
        "dependency",
        &[
            ("app/Tsuzuri.toml", APP),
            ("app/Main.tz", main),
            (
                "helper/Tsuzuri.toml",
                "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2028\"\n",
            ),
            ("helper/Util.tz", "def answer :: i64 = 1\n"),
        ],
    );
    let error = Project::load(&root.join("app")).unwrap_err();
    assert_eq!(error.diagnostic.code, "E0002");
    assert_eq!(error.diagnostic.message, expected);
    assert!(
        error.path.ends_with("helper/Tsuzuri.toml"),
        "{}",
        error.path.display()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn edition_keywords_are_consistent_with_the_supported_editions() {
    for &(word, since) in EDITION_KEYWORDS {
        assert!(Edition::SUPPORTED.contains(&since), "{word}");
        let kind = |edition| lexer::lex(word, edition).unwrap().remove(0).kind;
        assert!(!matches!(kind(since), TokenKind::Ident(_)), "{word}");
        for &older in Edition::SUPPORTED.iter().filter(|older| **older < since) {
            assert!(
                matches!(kind(older), TokenKind::Ident(_)),
                "{word} in {older}"
            );
        }
    }
    for word in ["dyn", "bench", "def", "union", "test"] {
        for &edition in Edition::SUPPORTED {
            let tokens = lexer::lex(word, edition).unwrap();
            assert!(!matches!(tokens[0].kind, TokenKind::Ident(_)), "{word}");
        }
    }
}

#[test]
fn fmt_formats_sources_independently_of_manifests() {
    let messy = "def  answer::i64=\\()->42\n";
    let tidy =
        tsuzuri::formatter::format_source("Main.tz", messy, tsuzuri::syntax::SourceKind::Code)
            .unwrap()
            .formatted;
    assert_ne!(tidy, messy);
    let root = root(
        "fmt",
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
            ),
            ("Main.tz", messy),
        ],
    );
    for input in [root.clone(), root.join("Main.tz")] {
        std::fs::write(root.join("Main.tz"), messy).unwrap();
        let (status, _, stderr) = tsuzuri(&["fmt".as_ref(), "--check".as_ref(), input.as_os_str()]);
        assert_eq!(status, Some(1), "{stderr}");
        assert!(stderr.contains("not formatted"), "{stderr}");
        let (status, _, stderr) = tsuzuri(&["fmt".as_ref(), input.as_os_str()]);
        assert_eq!(status, Some(0), "{stderr}");
        assert_eq!(std::fs::read_to_string(root.join("Main.tz")).unwrap(), tidy);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn new_projects_omit_edition_key_and_check_cleanly() {
    let root = root("new", &[]);
    let project = root.join("hello-world");
    let (status, _, stderr) = tsuzuri(&["new".as_ref(), project.as_os_str()]);
    assert_eq!(status, Some(0), "{stderr}");
    let manifest = std::fs::read_to_string(project.join("Tsuzuri.toml")).unwrap();
    assert!(!manifest.contains("edition"), "{manifest}");
    let (status, _, stderr) = tsuzuri(&["check".as_ref(), project.as_os_str()]);
    assert_eq!(status, Some(0), "{stderr}");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn removed_cli_edition_and_canonical_flags_exit_2_with_e2000() {
    let root = root("cli-flags", &[("Main.tz", "42\n")]);
    let main = root.join("Main.tz");
    for arguments in [
        vec![
            "check".as_ref(),
            main.as_os_str(),
            "--edition".as_ref(),
            "2028".as_ref(),
        ],
        vec![
            "build".as_ref(),
            main.as_os_str(),
            "--edition".as_ref(),
            "2028".as_ref(),
        ],
        vec![
            "run".as_ref(),
            main.as_os_str(),
            "--edition".as_ref(),
            "2028".as_ref(),
        ],
        vec![
            "test".as_ref(),
            main.as_os_str(),
            "--edition".as_ref(),
            "2028".as_ref(),
        ],
        vec![
            "script".as_ref(),
            "--edition".as_ref(),
            "2028".as_ref(),
            main.as_os_str(),
        ],
        vec![
            "new".as_ref(),
            root.join("created").as_os_str(),
            "--edition".as_ref(),
            "2028".as_ref(),
        ],
        vec!["guide".as_ref(), "--edition".as_ref(), "2028".as_ref()],
        vec![
            "fix".as_ref(),
            main.as_os_str(),
            "--edition".as_ref(),
            "2028".as_ref(),
        ],
        vec![
            "fix".as_ref(),
            main.as_os_str(),
            "--from".as_ref(),
            "2026".as_ref(),
        ],
        vec![
            "check".as_ref(),
            main.as_os_str(),
            "--warn".as_ref(),
            "canonical".as_ref(),
        ],
    ] {
        let (status, _, stderr) = tsuzuri(&arguments);
        assert_eq!(status, Some(2), "{arguments:?}: {stderr}");
        assert!(stderr.contains("error[E2000]"), "{arguments:?}: {stderr}");
    }
    assert!(!root.join("created").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn multi_axis_bracket_indexing_follows_the_edition_matrix() {
    use tsuzuri::syntax::Edition;

    // Expression-only multi-axis keys (`t[i, j]`, `ref t[Slice.rest(), 0]`) work in every edition.
    for ed in [Edition::E2026, Edition::E2027, Edition::E2028] {
        tsuzuri::analyze_with_edition(
            "let t = Tensor.zeros [3, 4]\n\
             let x: f64 = t[1, 2]\n\
             let w = ref t[Slice.rest(), 0]\n\
             x + w[0]\n",
            ed,
        )
        .unwrap_or_else(|e| panic!("{ed:?}: {e:?}"));

        // Built-in array `ref xs[1..<3]` stays accepted in every edition.
        tsuzuri::analyze_with_edition(
            "let xs = [10, 20, 30, 40]\n\
             (ref xs[1..<3]).length\n",
            ed,
        )
        .unwrap_or_else(|e| panic!("{ed:?} array slice: {e:?}"));
    }

    // Range, `..`, and `^k` components in multi-axis keys require edition 2028 (`E0002` in 2026/2027).
    for src in [
        "let t: Tensor<i64> = Tensor.zeros [3, 4]\nlet w = ref t[1..<3, 0]\nw[0]\n",
        "let t: Tensor<i64> = Tensor.zeros [3, 4]\nlet w = ref t[.., 0]\nw[0]\n",
        "let t: Tensor<i64> = Tensor.zeros [3, 4]\nlet w = ref t[^0, ..]\nw[0]\n",
    ] {
        for ed in [Edition::E2026, Edition::E2027] {
            let err = tsuzuri::analyze_with_edition(src, ed).unwrap_err();
            assert_eq!(err.code, "E0002", "{ed:?}: {src} -> {err:?}");
            assert_eq!(
                err.kind,
                Some("range_form_needs_edition_2028"),
                "{ed:?}: {err:?}"
            );
        }
        tsuzuri::analyze_with_edition(src, Edition::E2028)
            .unwrap_or_else(|e| panic!("2028: {src} -> {e:?}"));
    }

    // One-component non-array range window `ref t[1..<3]` requires edition 2028 (`E1005` in 2026/2027).
    let one_comp = "let t: Tensor<i64> = Tensor.zeros [5]\nlet w = ref t[1..<3]\nw[0]\n";
    for ed in [Edition::E2026, Edition::E2027] {
        let err = tsuzuri::analyze_with_edition(one_comp, ed).unwrap_err();
        assert_eq!(err.code, "E1005", "{ed:?}: {err:?}");
        assert_eq!(err.kind, Some("slice_non_array"), "{ed:?}: {err:?}");
        assert!(
            err.into_data()
                .help
                .as_deref()
                .unwrap_or("")
                .contains("in edition 2028"),
            "{ed:?} help missing"
        );
    }
    tsuzuri::analyze_with_edition(one_comp, Edition::E2028).unwrap();
}
