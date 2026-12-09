//! E15 Phase 3: `tsuzuri audit`. The expected reports are appendix D of the ticket, whose
//! positions were counted in the files; Phase 4 added the `effects` key to the package rows.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("tsuzuri-audit-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn audit(arguments: &[&str], directory: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("audit")
        .args(arguments)
        .current_dir(directory)
        .env("TSUZURI_CACHE_DIR", "")
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

/// A relative path as a diagnostic spells it on this platform.
fn native(path: &str) -> String {
    path.replace('/', std::path::MAIN_SEPARATOR_STR)
}

/// Appendix D.4: a root package with a policy and a dependency that reads the clock.
fn d4(root: &Path) -> PathBuf {
    write(
        root,
        "app/Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nfscache = { path = \"../fscache\", capabilities = [\"fs\"] }\n\n[capabilities]\nallow = [\"fs\", \"stdio\"]\n",
    );
    write(
        root,
        "app/Main.tz",
        "def main :: unit -> i32 = \\() ->\n    let! _text = Fscache::Cache.load \"notes.txt\"\n    do! IO.writeln \"loaded\"\n    0\n",
    );
    write(
        root,
        "fscache/Tsuzuri.toml",
        "[package]\nname = \"fscache\"\nversion = \"0.2.0\"\n",
    );
    write(
        root,
        "fscache/Cache.tz",
        "def load :: own string -> IO<Result<string, Os.Error>> = \\path -> File.read_text path\n\ndef stamp :: unit -> IO<Result<i64, Os.Error>> = \\() -> Time.monotonic_ns ()\n",
    );
    root.join("app")
}

/// Appendix D.5: an extern function without a manifest.
fn d5(root: &Path, mark: &str) -> PathBuf {
    write(
        root,
        "ffi/Main.tz",
        &format!(
            "{mark}extern \"abs\" def c_abs :: i32 -> i32\n\ndef main :: unit -> i32 = \\() -> c_abs (0 - 5)\n"
        ),
    );
    root.join("ffi")
}

const NO_EFFECTS: &str = "\"effects\":{\"declared\":1,\"asserted\":{\"pure\":0,\"no_alloc\":0,\"no_copy\":0,\"no_trap\":0,\"terminates\":0}}";

#[test]
fn audit_text_matches_the_examples() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"));
    let io = audit(&["examples/io"], repository);
    assert_eq!(
        stdout(&io),
        "audit: io\npolicy: none\npackages: 1\n\npackage io (root)\n  allowed: all\n  used: stdio\n    stdio: 3 sites\n      Main.tz:2:9  IO.write\n      Main.tz:3:17  IO.readln\n      Main.tz:5:9  IO.writeln\n  denied: none\n  externs: none\n\nsummary: used=stdio denied=0 untrusted_externs=0\n"
    );
    let hello = audit(&["examples/hello"], repository);
    assert_eq!(
        stdout(&hello),
        "audit: hello\npolicy: none\npackages: 1\n\npackage hello (root)\n  allowed: all\n  used: stdio\n    stdio: 1 site\n      Main.tz:11:9  IO.writeln\n  denied: none\n  externs: none\n\nsummary: used=stdio denied=0 untrusted_externs=0\n"
    );
    let tasks = audit(&["examples/tzroutines"], repository);
    assert_eq!(
        stdout(&tasks),
        // Review of #65: the printed result of the top-level code writes to the standard output, at
        // the first statement of the top-level code.
        "audit: tzroutines\npolicy: none\npackages: 1\n\npackage tzroutines (root)\n  allowed: all\n  used: stdio\n    stdio: 1 site\n      Main.tz:7:1  the printed result of the top-level code\n  denied: none\n  externs: none\n\nsummary: used=stdio denied=0 untrusted_externs=0\n"
    );
    let root = scratch("text");
    d4(&root);
    let app = audit(&["app"], &root);
    assert_eq!(
        stdout(&app),
        "audit: app 0.1.0\npolicy: enforced\npackages: 2\n\n\
         package app 0.1.0 (root)\n  allowed: fs stdio\n  used: stdio\n    stdio: 1 site\n      Main.tz:3:9  IO.writeln\n  denied: none\n  unused: fs\n  externs: none\n\n\
         package fscache 0.2.0 (dependency)\n  allowed: fs\n  granted: app: fs\n  used: fs time\n    fs: 1 site\n      Cache.tz:1:67  File.read_text\n    time: 1 site\n      Cache.tz:3:57  Time.monotonic_ns\n  denied: time\n  unused: none\n  externs: none\n\n\
         summary: used=fs,stdio,time denied=1 untrusted_externs=0\n"
    );
    let stderr = String::from_utf8_lossy(&app.stderr);
    assert!(
        stderr.contains(&format!("{}:3:57: error[E1036]: package 'fscache' may not use capability 'time' ('Time.monotonic_ns'); the root [capabilities] allow does not list \"time\"", native("fscache/Cache.tz"))),
        "{stderr}"
    );
    d5(&root, "");
    let ffi = audit(&["ffi"], &root);
    assert_eq!(
        stdout(&ffi),
        "audit: ffi\npolicy: none\npackages: 1\n\npackage ffi (root)\n  allowed: all\n  used: ffi\n    ffi: 1 site\n      Main.tz:3:34  c_abs\n  denied: none\n  externs: 1 (0 trusted)\n    c_abs -> \"abs\"  Main.tz:1:18  untrusted\n\nsummary: used=ffi denied=0 untrusted_externs=1\n"
    );
    let stderr = String::from_utf8_lossy(&ffi.stderr);
    assert!(
        stderr.starts_with(&format!(
            "{}:1:18: warning[W1010]: extern function 'c_abs' is used but not marked '@trusted'",
            native("ffi/Main.tz")
        )),
        "{stderr}"
    );
    d5(&root, "@trusted pure\n");
    let trusted = audit(&["ffi"], &root);
    assert!(
        stdout(&trusted).contains("    c_abs -> \"abs\"  Main.tz:2:18  trusted pure\n"),
        "{}",
        stdout(&trusted)
    );
    assert!(stdout(&trusted).ends_with("untrusted_externs=0\n"));
    assert!(
        trusted.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&trusted.stderr)
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn audit_json_matches_the_examples() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"));
    let io = audit(&["examples/io", "--json"], repository);
    assert_eq!(
        stdout(&io),
        format!(
            "{{\"type\":\"audit\",\"schema\":\"tz-audit/1\",\"root\":\"io\",\"policy\":\"none\",\"packages\":1}}\n\
             {{\"type\":\"package\",\"name\":\"io\",\"version\":null,\"root\":true,\"allowed\":[\"env\",\"ffi\",\"fs\",\"gpu\",\"net\",\"process\",\"random\",\"stdio\",\"time\"],\"granted\":[],\"used\":[{{\"capability\":\"stdio\",\"count\":3,\"sites\":[{{\"path\":\"Main.tz\",\"line\":2,\"column\":9,\"callee\":\"IO.write\",\"function\":\"Main.main\",\"scope\":\"program\"}},{{\"path\":\"Main.tz\",\"line\":3,\"column\":17,\"callee\":\"IO.readln\",\"function\":\"Main.main\",\"scope\":\"program\"}},{{\"path\":\"Main.tz\",\"line\":5,\"column\":9,\"callee\":\"IO.writeln\",\"function\":\"Main.main\",\"scope\":\"program\"}}]}}],\"denied\":[],\"unused\":[],{NO_EFFECTS}}}\n\
             {{\"type\":\"summary\",\"packages\":1,\"used\":[\"stdio\"],\"denied\":0,\"untrusted_externs\":0,\"exit\":0}}\n"
        )
    );
    let tasks = audit(&["examples/tzroutines", "--json"], repository);
    let lines: Vec<&str> = std::str::from_utf8(&tasks.stdout)
        .unwrap()
        .lines()
        .collect();
    assert_eq!(lines.len(), 3);
    assert!(
        lines[1].contains("\"used\":[{\"capability\":\"stdio\",\"count\":1,\"sites\":[{\"path\":\"Main.tz\",\"line\":7,\"column\":1,\"callee\":\"the printed result of the top-level code\",\"function\":\"Main\",\"scope\":\"program\"}]}],\"denied\":[],\"unused\":[]"),
        "{}",
        lines[1]
    );
    let root = scratch("json");
    d4(&root);
    let app = audit(&["app", "--json"], &root);
    let text = stdout(&app);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "{\"type\":\"audit\",\"schema\":\"tz-audit/1\",\"root\":\"app\",\"policy\":\"enforced\",\"packages\":2}"
    );
    assert_eq!(
        lines[1],
        format!(
            "{{\"type\":\"package\",\"name\":\"app\",\"version\":\"0.1.0\",\"root\":true,\"allowed\":[\"fs\",\"stdio\"],\"granted\":[],\"used\":[{{\"capability\":\"stdio\",\"count\":1,\"sites\":[{{\"path\":\"Main.tz\",\"line\":3,\"column\":9,\"callee\":\"IO.writeln\",\"function\":\"Main.main\",\"scope\":\"program\"}}]}}],\"denied\":[],\"unused\":[\"fs\"],{NO_EFFECTS}}}"
        )
    );
    assert_eq!(
        lines[2],
        "{\"type\":\"package\",\"name\":\"fscache\",\"version\":\"0.2.0\",\"root\":false,\"allowed\":[\"fs\"],\"granted\":[{\"by\":\"app\",\"capabilities\":[\"fs\"]}],\"used\":[{\"capability\":\"fs\",\"count\":1,\"sites\":[{\"path\":\"Cache.tz\",\"line\":1,\"column\":67,\"callee\":\"File.read_text\",\"function\":\"Fscache.Cache.load\",\"scope\":\"program\"}]},{\"capability\":\"time\",\"count\":1,\"sites\":[{\"path\":\"Cache.tz\",\"line\":3,\"column\":57,\"callee\":\"Time.monotonic_ns\",\"function\":\"Fscache.Cache.stamp\",\"scope\":\"program\"}]}],\"denied\":[\"time\"],\"unused\":[],\"effects\":{\"declared\":2,\"asserted\":{\"pure\":0,\"no_alloc\":0,\"no_copy\":0,\"no_trap\":0,\"terminates\":0}}}"
    );
    assert_eq!(
        lines[3],
        "{\"type\":\"summary\",\"packages\":2,\"used\":[\"fs\",\"stdio\",\"time\"],\"denied\":1,\"untrusted_externs\":0,\"exit\":1}"
    );
    assert_eq!(lines.len(), 4);
    // The diagnostics are JSON on standard error.
    let stderr = String::from_utf8_lossy(&app.stderr);
    assert!(
        stderr.contains("\"code\":\"E1036\"") && stderr.contains("\"kind\":\"capability_denied\""),
        "{stderr}"
    );
    d5(&root, "");
    let ffi = audit(&["ffi", "--json"], &root);
    let text = stdout(&ffi);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[2],
        "{\"type\":\"extern\",\"package\":\"ffi\",\"name\":\"c_abs\",\"symbol\":\"abs\",\"path\":\"Main.tz\",\"line\":1,\"column\":18,\"trusted\":false,\"properties\":[],\"used\":1}"
    );
    assert_eq!(
        lines[3],
        "{\"type\":\"summary\",\"packages\":1,\"used\":[\"ffi\"],\"denied\":0,\"untrusted_externs\":1,\"exit\":0}"
    );
    d5(&root, "@trusted pure\n");
    let trusted = stdout(&audit(&["ffi", "--json"], &root));
    assert!(
        trusted.contains(
            "\"line\":2,\"column\":18,\"trusted\":true,\"properties\":[\"pure\"],\"used\":1}"
        ),
        "{trusted}"
    );
    // Phase 4: the package rows count the effect promises.
    write(
        &root,
        "promises/Main.tz",
        "pure def twice :: i64 -> i64 = \\x -> x * 2\n@no_alloc\n@terminates\ndef inc :: i64 -> i64 = \\x -> x + 1\ndef main :: unit -> i32 = \\() -> (twice (inc 1)) as i32\n",
    );
    let promises = stdout(&audit(&["promises", "--json"], &root));
    assert!(
        promises.contains("\"effects\":{\"declared\":3,\"asserted\":{\"pure\":1,\"no_alloc\":1,\"no_copy\":0,\"no_trap\":0,\"terminates\":1}}"),
        "{promises}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn audit_counts_each_generic_declaration_once() {
    let root = scratch("generics");
    write(
        &root,
        "generics/Main.tz",
        "pure def same :: 'a -> 'a = \\x -> x\n@no_alloc\ndef first :: 'a -> 'a = \\x -> x\n@terminates\ndef unused :: 'a -> 'a = \\x -> x\ndef main :: unit -> i32 = \\() -> if same true then first 1 + same 2 else 0\n",
    );
    // `same` has two instances, `first` one and `unused` none: each declaration counts once.
    let report = stdout(&audit(&["generics", "--json"], &root));
    assert!(
        report.contains("\"effects\":{\"declared\":4,\"asserted\":{\"pure\":1,\"no_alloc\":1,\"no_copy\":0,\"no_trap\":0,\"terminates\":1}}"),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn audit_exit_codes() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = scratch("exit");
    d4(&root);
    d5(&root, "");
    write(
        &root,
        "broken/Main.tz",
        "def main :: unit -> i32 = \\() -> true\n",
    );
    let code = |arguments: &[&str], directory: &Path| audit(arguments, directory).status.code();
    assert_eq!(code(&["app"], &root), Some(1));
    assert_eq!(code(&["examples/io"], repository), Some(0));
    assert_eq!(code(&["ffi"], &root), Some(0));
    assert_eq!(code(&["ffi", "--deny-warnings"], &root), Some(1));
    let json = stdout(&audit(&["ffi", "--deny-warnings", "--json"], &root));
    assert!(
        json.ends_with("\"untrusted_externs\":1,\"exit\":1}\n"),
        "{json}"
    );
    let broken = audit(&["broken"], &root);
    assert_eq!(broken.status.code(), Some(1));
    assert!(broken.stdout.is_empty());
    for arguments in [
        vec!["--frobnicate"],
        vec!["a", "b"],
        vec!["--json", "--json"],
        vec!["--deny-warnings", "--deny-warnings"],
    ] {
        let output = audit(&arguments, &root);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("usage: tsuzuri audit [PATH] [--json] [--deny-warnings]"),
            "{arguments:?}"
        );
    }
    // Without PATH, the current directory.
    assert_eq!(code(&[], &root.join("ffi")), Some(0));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn audit_is_deterministic_and_path_free() {
    let first = scratch("place-a");
    let second = scratch("place-b");
    d4(&first);
    d4(&second);
    let reports: Vec<String> = [
        audit(&["app"], &first),
        audit(&["app"], &first),
        audit(&["app"], &second),
    ]
    .iter()
    .map(stdout)
    .collect();
    assert_eq!(reports[0], reports[1]);
    assert_eq!(reports[0], reports[2]);
    for root in [&first, &second] {
        assert!(!reports[0].contains(&*root.to_string_lossy()));
    }
    let json = stdout(&audit(&["app", "--json"], &first));
    assert!(!json.contains(&*first.to_string_lossy()));
    assert_eq!(json, stdout(&audit(&["app", "--json"], &second)));
    let _ = std::fs::remove_dir_all(first);
    let _ = std::fs::remove_dir_all(second);
}

/// Review 3 of #65: two path packages may share a name when their namespaces differ; each lists
/// only the extern functions that it declares.
#[test]
fn audit_lists_externs_by_package_not_by_name() {
    let root = scratch("same-name");
    write(
        &root,
        "app/Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nfirst = { path = \"../first\" }\nsecond = { path = \"../second\" }\n",
    );
    write(
        &root,
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> First::Lib.run () + Second::Lib.run ()\n",
    );
    for (user, util, namespace) in [("first", "util-a", "UtilA"), ("second", "util-b", "UtilB")] {
        write(
            &root,
            &format!("{user}/Tsuzuri.toml"),
            &format!(
                "[package]\nname = \"{user}\"\nversion = \"1.0.0\"\n\n[dependencies]\nutil = {{ path = \"../{util}\" }}\n"
            ),
        );
        write(
            &root,
            &format!("{user}/Lib.tz"),
            &format!("def run :: unit -> i32 = \\() -> {namespace}::Abs.of (0 - 5)\n"),
        );
        write(
            &root,
            &format!("{util}/Tsuzuri.toml"),
            &format!(
                "[package]\nname = \"util\"\nversion = \"1.0.0\"\nnamespace = \"{namespace}\"\n"
            ),
        );
    }
    write(
        &root,
        "util-a/Abs.tz",
        "extern \"abs\" def c_abs :: i32 -> i32\n\ndef of :: i32 -> i32 = \\x -> c_abs x\n",
    );
    write(
        &root,
        "util-b/Abs.tz",
        "@trusted pure\nextern \"abs\" def c_abs :: i32 -> i32\n\ndef of :: i32 -> i32 = \\x -> c_abs x\n",
    );
    let output = audit(&["app"], &root);
    let text = stdout(&output);
    let utils: Vec<&str> = text
        .split("\n\n")
        .filter(|block| block.starts_with("package util 1.0.0 (dependency)"))
        .collect();
    assert_eq!(utils.len(), 2, "{text}");
    let mut externs: Vec<&str> = utils
        .iter()
        .map(|block| {
            let start = block.find("  externs: ").unwrap();
            &block[start..]
        })
        .collect();
    externs.sort_unstable();
    assert_eq!(
        externs,
        [
            "  externs: 1 (0 trusted)\n    c_abs -> \"abs\"  Abs.tz:1:18  untrusted",
            "  externs: 1 (1 trusted)\n    c_abs -> \"abs\"  Abs.tz:2:18  trusted pure",
        ],
        "{text}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn audit_reports_untrusted_externs_of_dependencies() {
    let root = scratch("dependency");
    write(
        &root,
        "app/Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nabsval = { path = \"../absval\" }\n",
    );
    write(
        &root,
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> Absval::Abs.of (0 - 5)\n",
    );
    write(
        &root,
        "absval/Tsuzuri.toml",
        "[package]\nname = \"absval\"\nversion = \"1.0.0\"\n",
    );
    write(
        &root,
        "absval/Abs.tz",
        "extern \"abs\" def c_abs :: i32 -> i32\n\ndef of :: i32 -> i32 = \\x -> c_abs x\n",
    );
    let output = audit(&["app"], &root);
    let text = stdout(&output);
    assert!(
        text.contains("package absval 1.0.0 (dependency)\n  allowed: all\n  used: ffi\n    ffi: 1 site\n      Abs.tz:3:30  c_abs\n"),
        "{text}"
    );
    assert!(
        text.contains("  externs: 1 (0 trusted)\n    c_abs -> \"abs\"  Abs.tz:1:18  untrusted\n"),
        "{text}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!("{}:1:18: warning[W1010]", native("absval/Abs.tz"))),
        "{stderr}"
    );
    assert_eq!(output.status.code(), Some(0));
    let json = stdout(&audit(&["app", "--json"], &root));
    assert!(
        json.contains("{\"type\":\"extern\",\"package\":\"absval\",\"name\":\"c_abs\""),
        "{json}"
    );
    // `--warn untrusted-extern` reports only the root package's own declarations.
    let check = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["check", "app", "--warn", "untrusted-extern"])
        .current_dir(&root)
        .env("TSUZURI_CACHE_DIR", "")
        .output()
        .unwrap();
    assert!(
        check.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn audit_classifies_file_standard_streams_as_stdio_and_allows_stdio_only_filter() {
    let root = scratch("e27-stdio");
    // A CLI filter using File.stdin / stdout / stderr + File.read_into / write_slice needs only `stdio`.
    write(
        &root,
        "filter/Tsuzuri.toml",
        "[package]\nname = \"filter\"\nversion = \"0.1.0\"\n\n[capabilities]\nallow = [\"stdio\"]\n",
    );
    write(
        &root,
        "filter/Main.tz",
        "def main :: unit -> i32 = \\() ->\n\
         \x20   let input = File.stdin ()\n\
         \x20   let output = File.stdout ()\n\
         \x20   let err = File.stderr ()\n\
         \x20   let mut buf = [0ubyte, 0ubyte, 0ubyte, 0ubyte]\n\
         \x20   match File.read_into input (ref mut buf) with\n\
         \x20   | Result.Ok n ->\n\
         \x20       let _w1 = File.write_slice output (ref buf[0 ..< n])\n\
         \x20       let _w2 = File.write_slice err (ref buf[0 ..< 0])\n\
         \x20       0\n\
         \x20   | Result.Error _ -> 1\n",
    );
    let ok = audit(&["filter"], &root);
    assert_eq!(
        ok.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let text = stdout(&ok);
    assert!(text.contains("  used: stdio\n"), "{text}");
    assert!(text.contains("File.stdin\n"), "{text}");
    assert!(text.contains("File.stdout\n"), "{text}");
    assert!(text.contains("File.stderr\n"), "{text}");
    assert!(text.contains("  denied: none\n"), "{text}");
    assert!(text.contains("summary: used=stdio denied=0"), "{text}");

    // A package with only `fs` is denied `File.stdin` (stdio).
    write(
        &root,
        "fs-only/Tsuzuri.toml",
        "[package]\nname = \"fs-only\"\nversion = \"0.1.0\"\n\n[capabilities]\nallow = [\"fs\"]\n",
    );
    write(
        &root,
        "fs-only/Main.tz",
        "def main :: unit -> i32 = \\() ->\n\
         \x20   let _h = File.stdin ()\n\
         \x20   0\n",
    );
    let denied_stdio = audit(&["fs-only"], &root);
    assert_eq!(denied_stdio.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&denied_stdio.stderr);
    assert!(
        stderr.contains("error[E1036]") && stderr.contains("capability 'stdio' ('File.stdin')"),
        "{stderr}"
    );

    // A package with only `fs` can use File.open + File.read_into + File.write_slice without `stdio`.
    write(
        &root,
        "fs-buf/Tsuzuri.toml",
        "[package]\nname = \"fs-buf\"\nversion = \"0.1.0\"\n\n[capabilities]\nallow = [\"fs\"]\n",
    );
    write(
        &root,
        "fs-buf/Main.tz",
        "def main :: unit -> i32 = \\() ->\n\
         \x20   let! opened = File.open \"data.bin\" File.Read\n\
         \x20   match opened with\n\
         \x20   | Result.Ok h ->\n\
         \x20       let mut buf = [0ubyte, 0ubyte]\n\
         \x20       let _n = File.read_into h (ref mut buf)\n\
         \x20       let _w = File.write_slice h (ref buf)\n\
         \x20       let! _c = File.close h\n\
         \x20       0\n\
         \x20   | Result.Error _ -> 1\n",
    );
    let fs_ok = audit(&["fs-buf"], &root);
    assert_eq!(
        fs_ok.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&fs_ok.stderr)
    );
    let fs_text = stdout(&fs_ok);
    assert!(fs_text.contains("  used: fs\n"), "{fs_text}");
    assert!(fs_text.contains("  denied: none\n"), "{fs_text}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn e23_vectored_write_and_unix_sockets_require_net_capability() {
    let root = scratch("e23-net-audit");
    // A package granted only `fs` cannot use `Net.bind_unix`, `Net.connect_unix`, or `Net.write_vectored`.
    write(
        &root,
        "denied-unix/Tsuzuri.toml",
        "[package]\nname = \"denied-unix\"\nversion = \"0.1.0\"\n\n[capabilities]\nallow = [\"fs\"]\n",
    );
    write(
        &root,
        "denied-unix/Main.tz",
        "def main :: unit -> i32 = \\() ->\n\
         \x20   let! _ = Net.bind_unix \"app.sock\"\n\
         \x20   let! _ = Net.connect_unix \"app.sock\" (Maybe.Some 100)\n\
         \x20   0\n",
    );
    let denied = audit(&["denied-unix"], &root);
    assert_eq!(denied.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&denied.stderr);
    assert!(
        stderr.contains("error[E1036]") && stderr.contains("capability 'net'"),
        "{stderr}"
    );

    // A package granted `net` can use `Net.write_vectored` and Unix domain sockets without `fs`.
    write(
        &root,
        "allowed-unix/Tsuzuri.toml",
        "[package]\nname = \"allowed-unix\"\nversion = \"0.1.0\"\n\n[capabilities]\nallow = [\"net\"]\n",
    );
    write(
        &root,
        "allowed-unix/Main.tz",
        "def send_vec :: Net.TcpStream -> Result<unit, Os.Error>\n\
         fn send_vec s =\n\
         \x20   let a = [1ubyte]\n\
         \x20   let parts = [ref a]\n\
         \x20   Net.write_vectored s (ref parts) (Maybe.Some 100)\n\
         def main :: unit -> i32 = \\() ->\n\
         \x20   let! _ = Net.with_unix_listener \"app.sock\" (\\l ->\n\
         \x20       Net.with_unix_accepted l (Maybe.Some 10) (\\s -> Net.close_unix s))\n\
         \x20   0\n",
    );
    let allowed = audit(&["allowed-unix"], &root);
    assert_eq!(
        allowed.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let text = stdout(&allowed);
    assert!(text.contains("  used: net\n"), "{text}");
    assert!(text.contains("  denied: none\n"), "{text}");
    let _ = std::fs::remove_dir_all(root);
}

/// E26: `Net.send_file` needs `net`; the `fs` of the file belongs to the `File.open` that made the handle.
#[test]
fn e26_send_file_requires_net_and_the_open_requires_fs() {
    let root = scratch("e26-net-audit");
    let send = "def send :: Net.TcpStream -> File.Handle -> Result<i64, Os.Error>\n\
                fn send stream file = Net.send_file stream file 0 4096 (Maybe.Some 100)\n";
    let manifest = |name: &str, allow: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n\n[capabilities]\nallow = [{allow}]\n"
        )
    };
    // `fs` alone does not cover the send.
    write(
        &root,
        "fs-only/Tsuzuri.toml",
        &manifest("fs-only", "\"fs\""),
    );
    write(
        &root,
        "fs-only/Main.tz",
        &format!("{send}def main :: unit -> i32 = \\() -> 0\n"),
    );
    let denied = audit(&["fs-only"], &root);
    assert_eq!(denied.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&denied.stderr);
    assert!(
        stderr.contains("error[E1036]") && stderr.contains("capability 'net'"),
        "{stderr}"
    );
    // `net` alone covers a send of a handle that somebody else opened, and not the open.
    write(
        &root,
        "net-only/Tsuzuri.toml",
        &manifest("net-only", "\"net\""),
    );
    write(
        &root,
        "net-only/Main.tz",
        &format!("{send}def main :: unit -> i32 = \\() -> 0\n"),
    );
    let allowed = audit(&["net-only"], &root);
    assert_eq!(
        allowed.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    write(
        &root,
        "net-open/Tsuzuri.toml",
        &manifest("net-open", "\"net\""),
    );
    write(
        &root,
        "net-open/Main.tz",
        &format!(
            "{send}def main :: unit -> i32 = \\() ->\n\
             \x20   let! opened = File.open \"index.html\" File.Read\n\
             \x20   0\n"
        ),
    );
    let open_denied = audit(&["net-open"], &root);
    assert_eq!(open_denied.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&open_denied.stderr);
    assert!(
        stderr.contains("error[E1036]") && stderr.contains("capability 'fs'"),
        "{stderr}"
    );
    let _ = std::fs::remove_dir_all(root);
}
