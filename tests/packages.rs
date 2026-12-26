//! Git dependencies, `Tsuzuri.lock`, `tsuzuri fetch`, and offline builds (E10), and `.tzlib`
//! files: `--emit tzlib`, `.tzlib` path dependencies, and `.tzlib` inputs (E28), `.tzlib` url
//! dependencies and registry versions, and `publish --tzlib-url` (E29).
//!
//! Every repository is a local bare repository under the test's own scratch
//! directory, reached with a `file:///` url, and so is every `.tzlib` that a url names; an
//! `https://` url goes to a stand-in for curl: no test uses the network. Fixture
//! commits are written with `hash-object`, `mktree`, and `commit-tree`, so trees
//! may hold paths that a working tree on this file system could not.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use tsuzuri::package::{
    DependencySource, GIT_FORM, GIT_REV_RULE, GIT_URL_RULE, IndexEntrySource, LockEntry, LockKey,
    content_sha256, parse_lock, parse_manifest, render_lock,
};

const REV: &str = "0123456789abcdef0123456789abcdef01234567";
const GEOMETRY: &str = "[package]\nname = \"geometry-core\"\nversion = \"0.1.0\"\n";
const POINT: &str = "def value :: i64\nfn value = 42\n";

/// A scratch directory below Cargo's target directory, removed when the test passes.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "packages-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("gitconfig"), "").unwrap();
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

    fn cache(&self) -> PathBuf {
        self.path("cache")
    }

    fn store(&self, sha256: &str) -> PathBuf {
        self.cache().join("packages/git").join(sha256)
    }

    /// Runs the compiler with this scratch directory's cache.
    fn tsuzuri(&self, arguments: &[&str]) -> Output {
        self.tsuzuri_with(arguments, &[])
    }

    fn tsuzuri_with(&self, arguments: &[&str], environment: &[(&str, &Path)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        command
            .args(arguments)
            .env("TSUZURI_CACHE_DIR", self.cache());
        for (key, value) in environment {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    /// Runs the compiler in this scratch directory, whose files the arguments then name.
    fn here(&self, arguments: &[&str]) -> Output {
        self.here_with(arguments, &[])
    }

    fn here_with(&self, arguments: &[&str], environment: &[(&str, &Path)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        command
            .args(arguments)
            .current_dir(&self.0)
            .env("TSUZURI_CACHE_DIR", self.cache());
        for (key, value) in environment {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    /// A bare repository `repos/<name>.git`.
    fn repository(&self, name: &str) -> Repository {
        let repository = Repository {
            directory: self.path(&format!("repos/{name}.git")),
            config: self.path("gitconfig"),
        };
        fs::create_dir_all(&repository.directory).unwrap();
        repository.git(&["init", "--bare", "--quiet"], b"");
        repository
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// A fixture repository. Its git commands never read the user's configuration and
/// always name the repository, so they cannot reach the repository of this checkout.
struct Repository {
    directory: PathBuf,
    config: PathBuf,
}

/// One tree entry: path, mode, object type, and object id.
type Entry = (String, &'static str, &'static str, String);

impl Repository {
    fn git(&self, arguments: &[&str], input: &[u8]) -> String {
        let mut command = Command::new("git");
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                command.env_remove(key);
            }
        }
        let mut child = command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.config)
            .env("GIT_AUTHOR_NAME", "Tsuzuri Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.org")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_NAME", "Tsuzuri Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.org")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
            .arg("-c")
            .arg("init.defaultBranch=main")
            .arg(format!("--git-dir={}", self.directory.display()))
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let input = input.to_vec();
        let writer = std::thread::spawn(move || std::io::Write::write_all(&mut stdin, &input));
        let output = child.wait_with_output().unwrap();
        writer.join().unwrap().unwrap();
        assert!(
            output.status.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn url(&self) -> String {
        let path = self.directory.to_string_lossy().replace('\\', "/");
        if path.starts_with('/') {
            format!("file://{path}")
        } else {
            format!("file:///{path}")
        }
    }

    fn blob(&self, bytes: &[u8]) -> String {
        self.git(&["hash-object", "-w", "--stdin"], bytes)
    }

    /// Writes nested trees for `entries` with `mktree`, which checks no path rules.
    fn tree(&self, entries: &[Entry]) -> String {
        let mut here = Vec::new();
        let mut directories = BTreeMap::<String, Vec<Entry>>::new();
        for (path, mode, kind, id) in entries {
            match path.split_once('/') {
                Some((directory, rest)) => directories
                    .entry(directory.to_owned())
                    .or_default()
                    .push((rest.to_owned(), mode, kind, id.clone())),
                None => here.push((path.clone(), *mode, *kind, id.clone())),
            }
        }
        for (directory, entries) in directories {
            let id = self.tree(&entries);
            here.push((directory, "040000", "tree", id));
        }
        let input: Vec<u8> = here
            .iter()
            .flat_map(|(name, mode, kind, id)| {
                let mut line = format!("{mode} {kind} {id}\t").into_bytes();
                line.extend(name.as_bytes());
                line.push(0);
                line
            })
            .collect();
        self.git(&["mktree", "-z"], &input)
    }

    /// Commits the entries on top of `main` and returns the commit id.
    fn commit_entries(&self, entries: &[Entry]) -> String {
        let tree = self.tree(entries);
        let parent = Command::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.config)
            .arg(format!("--git-dir={}", self.directory.display()))
            .args(["rev-parse", "--verify", "--quiet", "refs/heads/main"])
            .output()
            .unwrap();
        let parent = String::from_utf8(parent.stdout).unwrap().trim().to_owned();
        let mut arguments = vec!["commit-tree", tree.as_str(), "-m", "fixture"];
        if !parent.is_empty() {
            arguments.extend(["-p", parent.as_str()]);
        }
        let commit = self.git(&arguments, b"");
        self.git(&["update-ref", "refs/heads/main", &commit], b"");
        commit
    }

    /// Commits regular files.
    fn commit(&self, files: &[(&str, &[u8])]) -> String {
        let entries: Vec<Entry> = files
            .iter()
            .map(|(path, bytes)| ((*path).to_owned(), "100644", "blob", self.blob(bytes)))
            .collect();
        self.commit_entries(&entries)
    }
}

/// The content hash of files given as text, for expected lockfiles.
fn sha256_of(files: &[(&str, &str)]) -> String {
    content_sha256(
        &files
            .iter()
            .map(|(path, text)| ((*path).to_owned(), text.as_bytes()))
            .collect::<BTreeMap<_, _>>(),
    )
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A relative path as a diagnostic spells it on this platform.
fn native(path: &str) -> String {
    path.replace('/', std::path::MAIN_SEPARATOR_STR)
}

#[track_caller]
fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        stderr(output)
    );
}

#[track_caller]
fn assert_error(output: &Output, code: &str, message: &str) {
    let text = stderr(output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(text.contains(&format!("error[{code}]")), "{code}: {text}");
    assert!(text.contains(message), "{message}: {text}");
}

fn app_manifest(dependencies: &str) -> String {
    format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\n{dependencies}")
}

fn git_dependency(name: &str, url: &str, rev: &str) -> String {
    format!("{name} = {{ git = \"{url}\", rev = \"{rev}\" }}\n")
}

/// The key of a package in a lockfile (E30): its name and, for a registry package, the
/// compatibility series of its version.
fn lock_key(name: &str, version: Option<&str>) -> LockKey {
    (
        name.to_owned(),
        version.map(|version| self::version(version).series()),
    )
}

/// The entries of a lockfile by key, from the entries by name.
fn locked(entries: impl IntoIterator<Item = (String, LockEntry)>) -> BTreeMap<LockKey, LockEntry> {
    entries
        .into_iter()
        .map(|(name, entry)| ((name, entry.version.map(|version| version.series())), entry))
        .collect()
}

/// The source of a lock entry that names a commit.
fn git_source(git: &str, rev: &str) -> IndexEntrySource {
    IndexEntrySource::Git {
        git: git.to_owned(),
        rev: rev.to_owned(),
    }
}

#[test]
fn manifest_accepts_git_dependencies() {
    let manifest = parse_manifest(
        &format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\ngeometry-core = {{ git = \"https://example.org/geometry-core.git\", rev = \"{REV}\" }}\nlocal-util = {{ path = \"../local-util\" }}\ntight = {{git=\"file:///srv/git/tight.git\",rev=\"{REV}\"}}\n\ttabbed\t=\t{{\tgit\t=\t\"https://example.org/a/b/c.git\"\t,\trev\t=\t\"{}\"\t}}\t# pinned\n",
            "f".repeat(40)
        ),
        0,
    )
    .unwrap();
    let git = |url: &str, rev: &str| DependencySource::Git {
        url: url.to_owned(),
        rev: rev.to_owned(),
    };
    assert_eq!(
        manifest.dependencies["geometry-core"].source,
        git("https://example.org/geometry-core.git", REV)
    );
    assert_eq!(
        manifest.dependencies["local-util"].source,
        DependencySource::Path(PathBuf::from("../local-util"))
    );
    assert_eq!(
        manifest.dependencies["tight"].source,
        git("file:///srv/git/tight.git", REV)
    );
    assert_eq!(
        manifest.dependencies["tabbed"].source,
        git("https://example.org/a/b/c.git", &"f".repeat(40))
    );
    assert!(!manifest.dependencies["geometry-core"].native);
    // The longest accepted url has 2048 bytes.
    let long = format!("https://example.org/{}", "a".repeat(2048 - 20));
    assert_eq!(long.len(), 2048);
    let manifest = parse_manifest(&app_manifest(&git_dependency("long", &long, REV)), 0).unwrap();
    assert_eq!(manifest.dependencies["long"].source, git(&long, REV));
}

#[test]
fn manifest_rejects_invalid_git_dependencies() {
    let url = "https://example.org/r.git";
    let too_long = format!("https://example.org/{}", "a".repeat(2049 - 20));
    let upper = REV.to_ascii_uppercase();
    let wide = "a".repeat(64);
    // Each case: the dependency with the error's span between '«' and '»', and the message.
    let cases = [
        (format!("{{ git = \"{url}\" «}}»"), GIT_FORM),
        (
            format!("{{ «rev» = \"{REV}\", git = \"{url}\" }}"),
            GIT_FORM,
        ),
        (
            format!("{{ git = \"{url}\", «branch» = \"main\" }}"),
            GIT_FORM,
        ),
        (format!("{{ git = \"{url}\", «tag» = \"v1\" }}"), GIT_FORM),
        (format!("{{ git «\"»{url}\", rev = \"{REV}\" }}"), GIT_FORM),
        (
            format!("{{ git = \"{url}\", rev = \"{REV}\", «native» = true }}"),
            GIT_FORM,
        ),
        (format!("{{ git = \"{url}\", rev = \"{REV}\"«»"), GIT_FORM),
        ("{ «branch» = \"main\" }".to_owned(), GIT_FORM),
        (
            format!("{{ git = \"{url}\", rev = «\"0123456\"» }}"),
            GIT_REV_RULE,
        ),
        (
            format!("{{ git = \"{url}\", rev = «\"{upper}\"» }}"),
            GIT_REV_RULE,
        ),
        (
            format!("{{ git = \"{url}\", rev = «\"{wide}\"» }}"),
            GIT_REV_RULE,
        ),
        (
            format!("{{ git = \"{url}\", rev = «\"main\"» }}"),
            GIT_REV_RULE,
        ),
        (
            format!("{{ git = «\"http://example.org/r.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"ssh://example.org/r.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"git://example.org/r.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"git@example.org:r.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"https://user@example.org/r.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"https://user:token@example.org/r.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"https://example.org/r.git?ref=main\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"https://example.org/r.git#main\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"https://example.org/my repo.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"https://example.org\\\\r.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"https:///r.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"file://host/r.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"HTTPS://example.org/r.git\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ git = «\"{too_long}\"», rev = \"{REV}\" }}"),
            GIT_URL_RULE,
        ),
        (
            format!("{{ «url» = \"{url}\" }}"),
            "expected a path, git, version, or tzlib dependency",
        ),
    ];
    for (value, message) in cases {
        let (source, span) = marked(&app_manifest(&format!("dependency = {value}\n")));
        let error = parse_manifest(&source, 4).unwrap_err();
        assert_eq!(error.code, "E0002", "{value}: {}", error.message);
        assert_eq!(error.message, message, "{value}");
        assert_eq!(error.span.source, Some(4), "{value}");
        assert_eq!((error.span.start, error.span.end), span, "{value}");
    }
}

/// `text` without the markers '«' and '»', and the byte range between them.
fn marked(text: &str) -> (String, (usize, usize)) {
    let start = text.find('«').expect("the case marks its span");
    let end = text.find('»').expect("the case marks its span") - '«'.len_utf8();
    (text.replace(['«', '»'], ""), (start, end))
}

/// Manifest and lockfile diagnostics name the line and column of their cause, in text and in
/// `--json`, in every command that loads a project, and in a dependency's manifest too.
#[test]
fn manifest_and_lock_errors_name_their_line_and_column() {
    let scratch = Scratch::new("positions");
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    scratch.write("app/Main.tz", "def main :: i64\nfn main = 0\n");
    let package = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n";
    let output = scratch.path("app.out");
    let output = output.to_str().unwrap();
    // Each case: the root manifest, the file that the error is in, its code, line, and column.
    let cases = [
        (
            format!("{package}foo = 1\n"),
            "app/Tsuzuri.toml",
            "E0002",
            4,
            1,
        ),
        (
            format!("{package}\n[windows]\nsubsystem = \"bogus\"\n"),
            "app/Tsuzuri.toml",
            "E0002",
            6,
            13,
        ),
        (
            format!("{package}\n[native]\nlink = [\"a\"]\nbogus = [\"x\"]\n"),
            "app/Tsuzuri.toml",
            "E0002",
            7,
            1,
        ),
        (
            format!("{package}\n[native]\nlink = \"m\"\n"),
            "app/Tsuzuri.toml",
            "E0002",
            6,
            8,
        ),
        (
            format!("{package}edition = \"2028\"\n"),
            "app/Tsuzuri.toml",
            "E0002",
            4,
            1,
        ),
        (
            "# app\n[wasm]\n".to_owned(),
            "app/Tsuzuri.toml",
            "E0002",
            2,
            1,
        ),
        (
            "[package]\nname = \"maybe\"\nversion = \"0.1.0\"\n".to_owned(),
            "app/Tsuzuri.toml",
            "E1011",
            2,
            8,
        ),
        (
            format!("{package}[dependencies]\n  bad_name = {{ path = \"x\" }}\n"),
            "app/Tsuzuri.toml",
            "E1011",
            5,
            3,
        ),
        (
            format!("{package}[dependencies]\nhelper = {{ path = \"../missing\" }}\n"),
            "app/Tsuzuri.toml",
            "E2001",
            5,
            1,
        ),
        (
            format!("{package}[dependencies]\nother = {{ path = \"../helper\" }}\n"),
            "app/Tsuzuri.toml",
            "E1011",
            5,
            1,
        ),
    ];
    let helper = "[package]\nname = \"helper\"\nversion = \"1.0.0\"\n";
    scratch.write("helper/Tsuzuri.toml", helper);
    let check = |file: &str, code: &str, line: usize, column: usize| {
        let place = format!("{}:{line}:{column}: error[{code}]", native(file));
        for arguments in [
            &["check", app][..],
            &["build", app, "-o", output],
            &["run", app],
            &["test", app],
        ] {
            let result = scratch.tsuzuri(arguments);
            assert!(!result.status.success(), "{arguments:?}");
            assert!(
                stderr(&result).contains(&place),
                "{arguments:?} {place}: {}",
                stderr(&result)
            );
        }
        let result = scratch.tsuzuri(&["check", app, "--json"]);
        let diagnostic: serde_json::Value = serde_json::from_str(stderr(&result).trim()).unwrap();
        assert_eq!(diagnostic["code"], code, "{place}");
        assert!(
            diagnostic["path"]
                .as_str()
                .unwrap()
                .ends_with(&native(file)),
            "{diagnostic}"
        );
        assert_eq!(diagnostic["span"]["line"], line, "{place}");
        assert_eq!(diagnostic["span"]["column"], column, "{place}");
    };
    for (manifest, file, code, line, column) in cases {
        scratch.write("app/Tsuzuri.toml", &manifest);
        check(file, code, line, column);
    }
    // An error in a dependency's manifest is at its line in that manifest.
    scratch.write(
        "app/Tsuzuri.toml",
        &format!("{package}[dependencies]\nhelper = {{ path = \"../helper\" }}\n"),
    );
    scratch.write(
        "helper/Tsuzuri.toml",
        &format!("{helper}[wasm]\nmax-memory = \"64MB\"\n"),
    );
    check("helper/Tsuzuri.toml", "E0002", 5, 14);
    // A lockfile error points at the key or value it is about.
    scratch.write("app/Tsuzuri.toml", package);
    scratch.write(
        "app/Tsuzuri.lock",
        "{\n  \"format\": 1,\n  \"packages\": [],\n  \"extra\": 0\n}\n",
    );
    let result = scratch.tsuzuri(&["check", app]);
    assert!(
        stderr(&result).contains(&format!("{}:4:3: error[E2007]", native("app/Tsuzuri.lock"))),
        "{}",
        stderr(&result)
    );
    let result = scratch.tsuzuri(&["check", app, "--json"]);
    let diagnostic: serde_json::Value = serde_json::from_str(stderr(&result).trim()).unwrap();
    assert_eq!(
        (&diagnostic["span"]["line"], &diagnostic["span"]["column"]),
        (&4.into(), &3.into())
    );
}

#[test]
fn lock_renders_canonical_json_and_round_trips() {
    let entry = |git: &str, rev: char, sha: char| LockEntry {
        source: git_source(git, &rev.to_string().repeat(40)),
        sha256: sha.to_string().repeat(64),
        version: None,
    };
    let entries = locked([
        (
            "other".to_owned(),
            entry("file:///srv/git/other.git", 'b', 'd'),
        ),
        (
            "geometry-core".to_owned(),
            entry("https://example.org/geometry-core.git", 'a', 'c'),
        ),
    ]);
    let canonical = format!(
        "{{\n  \"format\": 1,\n  \"packages\": [\n    {{\n      \"name\": \"geometry-core\",\n      \"git\": \"https://example.org/geometry-core.git\",\n      \"rev\": \"{}\",\n      \"sha256\": \"{}\"\n    }},\n    {{\n      \"name\": \"other\",\n      \"git\": \"file:///srv/git/other.git\",\n      \"rev\": \"{}\",\n      \"sha256\": \"{}\"\n    }}\n  ]\n}}\n",
        "a".repeat(40),
        "c".repeat(64),
        "b".repeat(40),
        "d".repeat(64)
    );
    assert_eq!(render_lock(&entries), canonical);
    assert_eq!(parse_lock(&canonical, 0).unwrap(), entries);
    // Key order, package order, and whitespace do not matter when reading.
    let shuffled = format!(
        "{{\"packages\":[{{\"sha256\":\"{}\",\"rev\":\"{}\",\"git\":\"file:///srv/git/other.git\",\"name\":\"other\"}},\r\n\t{{ \"rev\" : \"{}\" , \"name\" : \"geometry-core\" , \"sha256\" : \"{}\" , \"git\" : \"https://example.org/geometry-core.git\" }}],\"format\":1}}",
        "d".repeat(64),
        "b".repeat(40),
        "a".repeat(40),
        "c".repeat(64)
    );
    let parsed = parse_lock(&shuffled, 0).unwrap();
    assert_eq!(parsed, entries);
    assert_eq!(render_lock(&parsed), canonical);
    assert_eq!(
        render_lock(&parse_lock(&render_lock(&parsed), 0).unwrap()),
        canonical
    );
    let empty = "{\n  \"format\": 1,\n  \"packages\": []\n}\n";
    assert_eq!(render_lock(&BTreeMap::new()), empty);
    assert!(parse_lock(empty, 0).unwrap().is_empty());
    assert!(
        parse_lock("{\"format\":1,\"packages\":[]}", 0)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn lock_rejects_invalid_files() {
    let sha = "c".repeat(64);
    let package = |fields: &str| format!("{{\"format\": 1, \"packages\": [{fields}]}}");
    let valid = format!(
        "{{\"name\": \"geometry-core\", \"git\": \"https://example.org/g.git\", \"rev\": \"{REV}\", \"sha256\": \"{sha}\"}}"
    );
    let unsigned = format!(
        "{{\"name\": \"geometry-core\", \"git\": \"https://example.org/g.git\", \"rev\": \"{REV}\"}}"
    );
    let quoted = |text: &str| format!("\"{text}\"");
    // Each case: the lockfile, a part of the message, and the text that the error's span covers
    // (its first occurrence, or its last with `true`); `None` covers the whole lockfile.
    let cases = [
        (
            "not json".to_owned(),
            "expected",
            Some(("o".to_owned(), false)),
        ),
        ("[]".to_owned(), "expected an object", None),
        (
            format!("{{\"format\": 4, \"packages\": [{valid}]}}"),
            "format must be 1, 2, or 3",
            Some(("4".to_owned(), false)),
        ),
        (
            package(&valid.replace("\"rev\":", "\"version\": \"1.0.0\", \"rev\":")),
            "unknown package key 'version'",
            Some((quoted("version"), false)),
        ),
        (
            format!(
                "{{\"format\": 2, \"packages\": [{}]}}",
                valid.replace("\"rev\":", "\"version\": \"1.0\", \"rev\":")
            ),
            "invalid version of 'geometry-core'",
            Some((quoted("1.0"), false)),
        ),
        (
            format!("{{\"format\": \"1\", \"packages\": [{valid}]}}"),
            "format must be 1",
            Some((quoted("1"), false)),
        ),
        (
            format!("{{\"format\": 1.0, \"packages\": [{valid}]}}"),
            "format must be 1",
            Some(("1.0".to_owned(), false)),
        ),
        (
            format!("{{\"packages\": [{valid}]}}"),
            "format must be 1",
            None,
        ),
        (
            "{\"format\": 1}".to_owned(),
            "packages must be an array",
            None,
        ),
        (
            format!("{{\"format\": 1, \"packages\": [{valid}], \"extra\": 0}}"),
            "unknown key 'extra'",
            Some((quoted("extra"), false)),
        ),
        (
            package(&valid.replace("\"sha256\"", "\"hash\"")),
            "unknown package key 'hash'",
            Some((quoted("hash"), false)),
        ),
        (
            package(&valid.replace(", \"sha256\": \"", ", \"sha\": \"")),
            "unknown package key 'sha'",
            Some((quoted("sha"), false)),
        ),
        (
            package(&format!("{valid}, {valid}")),
            "duplicate package 'geometry-core'",
            Some((quoted("geometry-core"), true)),
        ),
        (
            package(&valid.replace(&sha, &sha[..63])),
            "invalid sha256 of 'geometry-core'",
            Some((quoted(&sha[..63]), false)),
        ),
        (
            package(&valid.replace(&sha, &sha.to_ascii_uppercase())),
            "invalid sha256 of 'geometry-core'",
            Some((quoted(&sha.to_ascii_uppercase()), false)),
        ),
        (
            package(&valid.replace(REV, &REV[..39])),
            "invalid rev of 'geometry-core'",
            Some((quoted(&REV[..39]), false)),
        ),
        (
            package(&valid.replace("https://", "http://")),
            "invalid git url of 'geometry-core'",
            Some((quoted("http://example.org/g.git"), false)),
        ),
        (
            package(&valid.replace("geometry-core", "Geometry")),
            "invalid package name 'Geometry'",
            Some((quoted("Geometry"), false)),
        ),
        (
            package(&valid.replace(&format!("\"{sha}\""), "7")),
            "each package needs a string sha256",
            Some(("7".to_owned(), true)),
        ),
        (
            package(&unsigned),
            "each package needs a string sha256",
            Some((unsigned.clone(), false)),
        ),
        (
            package("7"),
            "each package must be an object",
            Some(("7".to_owned(), false)),
        ),
        (
            package(&valid.replace(
                "\"rev\":",
                &format!("\"sha256\": \"{}\", \"rev\":", "d".repeat(64)),
            )),
            "duplicate key 'sha256'",
            Some((quoted("sha256"), true)),
        ),
        (
            format!("{{\"format\": 1, \"format\": 1, \"packages\": [{valid}]}}"),
            "duplicate key 'format'",
            Some((quoted("format"), true)),
        ),
    ];
    for (text, detail, covered) in cases {
        let error = parse_lock(&text, 2).unwrap_err();
        assert_eq!(error.code, "E2007", "{text}: {}", error.message);
        assert!(
            error
                .message
                .starts_with("Tsuzuri.lock is not a valid lockfile ("),
            "{}",
            error.message
        );
        assert!(
            error.message.contains(detail),
            "{detail}: {}",
            error.message
        );
        assert!(
            error
                .message
                .ends_with("; restore it from version control or delete it and run tsuzuri fetch"),
            "{}",
            error.message
        );
        assert_eq!(error.span.source, Some(2));
        let (needle, last) = covered.unwrap_or_else(|| (text.clone(), false));
        let start = if last {
            text.rfind(&needle)
        } else {
            text.find(&needle)
        }
        .unwrap();
        assert_eq!(
            (error.span.start, error.span.end),
            (start, start + needle.len()),
            "{text}: {}",
            error.message
        );
    }
    // A key that only looks like a duplicate inside a string value is fine.
    assert!(parse_lock(&package(&valid.replace("g.git", "g-sha256-rev.git")), 0).is_ok());
    let large = format!("{}{}", " ".repeat(1 << 20), package(&valid));
    let error = parse_lock(&large, 0).unwrap_err();
    assert_eq!(
        (error.code, error.message.as_str()),
        ("E1017", "Tsuzuri.lock exceeds 1 MiB")
    );
}

#[test]
fn content_sha256_matches_independent_reference() {
    // Computed with Python's hashlib from the definition: u64 little-endian
    // length-prefixed tags and values, paths in byte order.
    assert_eq!(
        sha256_of(&[("Tsuzuri.toml", GEOMETRY), ("Point.tz", POINT)]),
        "7948540d0d22602ebe527bbb228b364d248048395ffb2f5559224265d85ea6ab"
    );
    assert_eq!(
        sha256_of(&[]),
        "80e3f8d1648e11ec4df38758c1ec937c3a006bee1c4544137fe769758a0a14d3"
    );
    // Order of insertion does not matter, while every byte and path does.
    assert_eq!(
        sha256_of(&[("Point.tz", POINT), ("Tsuzuri.toml", GEOMETRY)]),
        sha256_of(&[("Tsuzuri.toml", GEOMETRY), ("Point.tz", POINT)])
    );
    assert_ne!(
        sha256_of(&[("Tsuzuri.toml", GEOMETRY), ("Points.tz", POINT)]),
        sha256_of(&[("Tsuzuri.toml", GEOMETRY), ("Point.tz", POINT)])
    );
}

/// An app that depends on a hand-made store entry of `geometry-core`.
fn offline_project(scratch: &Scratch, url: &str, files: &[(&str, &str)]) -> String {
    let sha256 = sha256_of(files);
    for (path, text) in files {
        scratch.write(&format!("cache/packages/git/{sha256}/{path}"), text);
    }
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(&git_dependency("geometry-core", url, REV)),
    );
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> GeometryCore::Point.value() as i32\n",
    );
    sha256
}

fn lock_text(entries: &[(&str, &str, &str, &str)]) -> String {
    render_lock(&locked(
        entries
            .iter()
            .map(|(name, git, rev, sha256)| {
                (
                    (*name).to_owned(),
                    LockEntry {
                        source: git_source(git, rev),
                        sha256: (*sha256).to_owned(),
                        version: None,
                    },
                )
            })
            .collect::<Vec<_>>(),
    ))
}

#[test]
fn offline_build_reads_store_and_detects_tampering() {
    let scratch = Scratch::new("offline");
    let url = "https://example.org/geometry-core.git";
    let sha256 = offline_project(
        &scratch,
        url,
        &[("Tsuzuri.toml", GEOMETRY), ("Point.tz", POINT)],
    );
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    let lock = scratch.path("app/Tsuzuri.lock");
    let missing = scratch.tsuzuri(&["check", app]);
    assert_error(
        &missing,
        "E2007",
        "Tsuzuri.lock is missing; run tsuzuri fetch to download git dependencies and record them",
    );
    assert!(
        stderr(&missing).contains(&native("app/Tsuzuri.toml")),
        "{}",
        stderr(&missing)
    );
    fs::write(&lock, lock_text(&[("geometry-core", url, REV, &sha256)])).unwrap();
    assert_success(&scratch.tsuzuri(&["check", app]));
    // The lockfile is protected from outputs like the manifests.
    let before = fs::read(&lock).unwrap();
    let output = scratch.tsuzuri(&["build", app, "--emit", "llvm", "-o", lock.to_str().unwrap()]);
    assert!(stderr(&output).contains("E2003"), "{}", stderr(&output));
    assert_eq!(fs::read(&lock).unwrap(), before);
    // A changed source, an added source, and a changed manifest in the store.
    for (path, text) in [
        ("Point.tz", "def value :: i64\nfn value = 41\n"),
        ("Extra.tz", "def extra :: i64\nfn extra = 1\n"),
        ("Tsuzuri.toml", &format!("{GEOMETRY}# edited\n")),
    ] {
        let target = scratch.store(&sha256).join(path);
        let original = fs::read(&target).ok();
        fs::write(&target, text).unwrap();
        assert_error(
            &scratch.tsuzuri(&["check", app]),
            "E2007",
            "git dependency 'geometry-core' does not match its sha256 in Tsuzuri.lock; run tsuzuri fetch to restore it",
        );
        match original {
            Some(bytes) => fs::write(&target, bytes).unwrap(),
            None => fs::remove_file(&target).unwrap(),
        }
    }
    assert_success(&scratch.tsuzuri(&["check", app]));
    // Files that module discovery skips do not change the content.
    scratch.write(
        &format!("cache/packages/git/{sha256}/.hidden/Skip.tz"),
        "broken",
    );
    scratch.write(&format!("cache/packages/git/{sha256}/README.md"), "notes");
    assert_success(&scratch.tsuzuri(&["check", app]));
    let not_recorded = "Tsuzuri.lock does not record git dependency 'geometry-core' at this url and rev; run tsuzuri fetch";
    for entries in [
        vec![("other", url, REV, sha256.as_str())],
        vec![("geometry-core", url, &"1".repeat(40), sha256.as_str())],
        vec![(
            "geometry-core",
            "https://example.org/fork.git",
            REV,
            sha256.as_str(),
        )],
    ] {
        fs::write(&lock, lock_text(&entries)).unwrap();
        assert_error(&scratch.tsuzuri(&["check", app]), "E2007", not_recorded);
    }
    fs::write(
        &lock,
        lock_text(&[("geometry-core", url, REV, &"e".repeat(64))]),
    )
    .unwrap();
    assert_error(
        &scratch.tsuzuri(&["check", app]),
        "E2007",
        "git dependency 'geometry-core' is not downloaded; run tsuzuri fetch",
    );
    fs::write(&lock, lock_text(&[("geometry-core", url, REV, &sha256)])).unwrap();
    let empty = scratch.path("empty-cache");
    fs::create_dir(&empty).unwrap();
    assert_error(
        &scratch.tsuzuri_with(&["check", app], &[("TSUZURI_CACHE_DIR", &empty)]),
        "E2007",
        "git dependency 'geometry-core' is not downloaded; run tsuzuri fetch",
    );
    assert_error(
        &scratch.tsuzuri_with(&["check", app], &[("TSUZURI_CACHE_DIR", Path::new(""))]),
        "E2007",
        "no package store is available; set TSUZURI_CACHE_DIR and run tsuzuri fetch",
    );
    fs::write(&lock, "{\"format\": 1}").unwrap();
    let output = scratch.tsuzuri(&["check", app, "--json"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("\"code\":\"E2007\""),
        "{}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("Tsuzuri.lock"),
        "{}",
        stderr(&output)
    );
    // A lockfile is read even when no dependency needs it.
    scratch.write("app/Tsuzuri.toml", &app_manifest(""));
    scratch.write("app/Main.tz", "42\n");
    assert_error(
        &scratch.tsuzuri(&["check", app]),
        "E2007",
        "Tsuzuri.lock is not a valid lockfile",
    );
    fs::write(&lock, lock_text(&[])).unwrap();
    assert_success(&scratch.tsuzuri(&["check", app]));
    #[cfg(unix)]
    {
        fs::write(&lock, lock_text(&[("geometry-core", url, REV, &sha256)])).unwrap();
        scratch.write(
            "app/Tsuzuri.toml",
            &app_manifest(&git_dependency("geometry-core", url, REV)),
        );
        scratch.write(
            "app/Main.tz",
            "def main :: unit -> i32 = \\() -> GeometryCore::Point.value() as i32\n",
        );
        let real = scratch.path("moved");
        fs::rename(scratch.store(&sha256), &real).unwrap();
        std::os::unix::fs::symlink(&real, scratch.store(&sha256)).unwrap();
        assert_error(
            &scratch.tsuzuri(&["check", app]),
            "E2007",
            "git dependency 'geometry-core' is not downloaded; run tsuzuri fetch",
        );
        fs::remove_file(scratch.store(&sha256)).unwrap();
        fs::rename(&real, scratch.store(&sha256)).unwrap();
        assert_success(&scratch.tsuzuri(&["check", app]));
        let target = scratch.path("lock-target");
        fs::rename(&lock, &target).unwrap();
        std::os::unix::fs::symlink(&target, &lock).unwrap();
        assert_error(
            &scratch.tsuzuri(&["check", app]),
            "E2007",
            "Tsuzuri.lock must be a regular file",
        );
    }
}

#[test]
fn git_packages_reject_path_dependencies() {
    let scratch = Scratch::new("git-path");
    let url = "https://example.org/geometry-core.git";
    let manifest = format!("{GEOMETRY}[dependencies]\nhelper = {{ path = \"../helper\" }}\n");
    let sha256 = offline_project(
        &scratch,
        url,
        &[("Tsuzuri.toml", &manifest), ("Point.tz", POINT)],
    );
    scratch.write(
        "app/Tsuzuri.lock",
        &lock_text(&[("geometry-core", url, REV, &sha256)]),
    );
    let output = scratch.tsuzuri(&["check", scratch.path("app").to_str().unwrap()]);
    assert_error(
        &output,
        "E1011",
        "git packages cannot have path dependencies; use a git dependency",
    );
    assert!(
        stderr(&output).contains(&native(&format!("{sha256}/Tsuzuri.toml"))),
        "{}",
        stderr(&output)
    );
    // A git package cannot declare [native] link settings either.
    let manifest = format!("{GEOMETRY}[native]\nlibraries = [\"m\"]\n");
    let sha256 = offline_project(
        &scratch,
        url,
        &[("Tsuzuri.toml", &manifest), ("Point.tz", POINT)],
    );
    scratch.write(
        "app/Tsuzuri.lock",
        &lock_text(&[("geometry-core", url, REV, &sha256)]),
    );
    assert_error(
        &scratch.tsuzuri(&["check", scratch.path("app").to_str().unwrap()]),
        "E2000",
        "git and registry packages cannot declare [native] link settings; move them to the application manifest",
    );

    // A git package cannot declare [native] frameworks either.
    let manifest = format!("{GEOMETRY}[native]\nframeworks = [\"AppKit\"]\n");
    let sha256 = offline_project(
        &scratch,
        url,
        &[("Tsuzuri.toml", &manifest), ("Point.tz", POINT)],
    );
    scratch.write(
        "app/Tsuzuri.lock",
        &lock_text(&[("geometry-core", url, REV, &sha256)]),
    );
    assert_error(
        &scratch.tsuzuri(&["check", scratch.path("app").to_str().unwrap()]),
        "E2000",
        "git and registry packages cannot declare [native] link settings; move them to the application manifest",
    );

    // W17 / M20: a git package MAY declare `@link("m")` and `@link(framework = "AppKit")` on explicit externs.
    let point_with_link = format!(
        "{POINT}\n@trusted @link(\"m\")\nextern \"cos\" def c_cos :: f64 -> f64\n@trusted @link(framework = \"AppKit\")\nextern \"NSApplicationLoad\" def app_load :: unit -> unit\n"
    );
    let sha256 = offline_project(
        &scratch,
        url,
        &[("Tsuzuri.toml", GEOMETRY), ("Point.tz", &point_with_link)],
    );
    scratch.write(
        "app/Tsuzuri.lock",
        &lock_text(&[("geometry-core", url, REV, &sha256)]),
    );
    let ok = scratch.tsuzuri(&["check", scratch.path("app").to_str().unwrap()]);
    assert!(ok.status.success(), "{}", stderr(&ok));
}

/// `geometry-core` and `other` repositories as in `tests/modules.rs`, and an app
/// that depends on both by git. Returns the repositories and their commits.
fn fetch_project(scratch: &Scratch) -> (Repository, String, Repository, String) {
    let geometry = scratch.repository("geometry-core");
    let geometry_rev = geometry.commit(&[
        ("Tsuzuri.toml", GEOMETRY.as_bytes()),
        ("Point.tz", POINT.as_bytes()),
        ("Main.tz", b"def main :: i64\nfn main = 99\n"),
        ("README.md", b"# geometry-core\n"),
    ]);
    let other = scratch.repository("other");
    let other_manifest = format!(
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\n[dependencies]\n{}",
        git_dependency("geometry-core", &geometry.url(), &geometry_rev)
    );
    let other_rev = other.commit(&[
        ("Tsuzuri.toml", other_manifest.as_bytes()),
        (
            "Library.tz",
            b"def value :: i64\nfn value = GeometryCore::Main.main() - 99\n",
        ),
    ]);
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(&format!(
            "{}{}",
            git_dependency("geometry-core", &geometry.url(), &geometry_rev),
            git_dependency("other", &other.url(), &other_rev)
        )),
    );
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (GeometryCore::Point.value() + Other::Library.value()) as i32\n",
    );
    (geometry, geometry_rev, other, other_rev)
}

fn expected_lock(
    geometry: &Repository,
    geometry_rev: &str,
    other: &Repository,
    other_rev: &str,
) -> String {
    let other_manifest = format!(
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\n[dependencies]\n{}",
        git_dependency("geometry-core", &geometry.url(), geometry_rev)
    );
    lock_text(&[
        (
            "geometry-core",
            &geometry.url(),
            geometry_rev,
            &sha256_of(&[
                ("Tsuzuri.toml", GEOMETRY),
                ("Point.tz", POINT),
                ("Main.tz", "def main :: i64\nfn main = 99\n"),
            ]),
        ),
        (
            "other",
            &other.url(),
            other_rev,
            &sha256_of(&[
                ("Tsuzuri.toml", &other_manifest),
                (
                    "Library.tz",
                    "def value :: i64\nfn value = GeometryCore::Main.main() - 99\n",
                ),
            ]),
        ),
    ])
}

#[test]
fn fetch_downloads_file_repositories_and_writes_lock() {
    let scratch = Scratch::new("fetch");
    let (geometry, geometry_rev, other, other_rev) = fetch_project(&scratch);
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    let lock = scratch.path("app/Tsuzuri.lock");
    let output = scratch.tsuzuri(&["fetch", app]);
    assert_success(&output);
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    let expected = expected_lock(&geometry, &geometry_rev, &other, &other_rev);
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    // The store holds only the package files, and the cache root stays a build cache.
    let sha256 = parse_lock(&expected, 0).unwrap()[&lock_key("geometry-core", None)]
        .sha256
        .clone();
    let mut stored: Vec<_> = fs::read_dir(scratch.store(&sha256))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    stored.sort();
    assert_eq!(stored, ["Main.tz", "Point.tz", "Tsuzuri.toml"]);
    assert!(scratch.cache().join(".tsuzuri-cache").is_file());
    let mut packages: Vec<_> = fs::read_dir(scratch.cache().join("packages"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    packages.sort();
    assert_eq!(packages, ["git"], "no staging directory is left behind");
    assert_success(&scratch.tsuzuri(&["check", app]));
    // A second fetch neither rewrites the lockfile nor needs git.
    let modified = fs::metadata(&lock).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let output = scratch.tsuzuri_with(&["fetch", app], &[("PATH", Path::new(""))]);
    assert_success(&output);
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    assert_eq!(fs::metadata(&lock).unwrap().modified().unwrap(), modified);
    // Entries that the graph no longer needs leave the lockfile.
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(&git_dependency(
            "geometry-core",
            &geometry.url(),
            &geometry_rev,
        )),
    );
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> GeometryCore::Point.value() as i32\n",
    );
    assert_success(&scratch.tsuzuri(&["fetch", app, "--json"]));
    let remaining = parse_lock(&fs::read_to_string(&lock).unwrap(), 0).unwrap();
    assert_eq!(
        remaining.keys().collect::<Vec<_>>(),
        [&lock_key("geometry-core", None)]
    );
    // Without git dependencies an existing lockfile becomes empty, and none is created.
    scratch.write("app/Tsuzuri.toml", &app_manifest(""));
    scratch.write("app/Main.tz", "42\n");
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    assert_eq!(fs::read_to_string(&lock).unwrap(), lock_text(&[]));
    fs::remove_file(&lock).unwrap();
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    assert!(!lock.exists());
}

#[test]
fn fetch_cli_rejects_bad_arguments() {
    let scratch = Scratch::new("fetch-cli");
    scratch.write("app/Tsuzuri.toml", &app_manifest(""));
    scratch.write("app/Main.tz", "42\n");
    scratch.write("plain/Main.tz", "42\n");
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    let main = scratch.path("app/Main.tz");
    let plain = scratch.path("plain");
    let usage = "fetch takes one project directory and optionally --json";
    let manifest = "fetch requires a Tsuzuri.toml in the project directory";
    for (arguments, message) in [
        (vec!["fetch"], usage),
        (vec!["fetch", app, app], usage),
        (vec!["fetch", app, "-O3"], usage),
        (vec!["fetch", "--json", app, "--json"], usage),
        (vec!["fetch", "--target", "wasm32"], usage),
        (vec!["fetch", main.to_str().unwrap()], manifest),
        (vec!["fetch", plain.to_str().unwrap()], manifest),
        (
            vec!["fetch", scratch.path("missing").to_str().unwrap()],
            manifest,
        ),
    ] {
        let output = scratch.tsuzuri(&arguments);
        let text = stderr(&output);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}: {text}");
        assert!(
            text.contains(&format!("error[E2000]: {message}"))
                || text.contains("\"code\":\"E2000\"") && text.contains(message),
            "{arguments:?}: {text}"
        );
    }
    let output = scratch.tsuzuri(&["fetch", "--json", plain.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("\"code\":\"E2000\""),
        "{}",
        stderr(&output)
    );
    assert_success(&scratch.tsuzuri(&["fetch", "--json", app]));
}

#[test]
fn fetch_rejects_unsafe_trees() {
    let scratch = Scratch::new("unsafe");
    let repository = scratch.repository("bad");
    let manifest = repository.blob(GEOMETRY.as_bytes());
    let point = repository.blob(POINT.as_bytes());
    let file = |path: &str, id: &str| (path.to_owned(), "100644", "blob", id.to_owned());
    let base = |extra: Vec<Entry>| {
        let mut entries = vec![file("Tsuzuri.toml", &manifest), file("Point.tz", &point)];
        entries.extend(extra);
        entries
    };
    let symlink = repository.blob(b"Point.tz");
    let large = repository.blob(&vec![b'1'; 4 * 1024 * 1024 + 1]);
    let latin1 = repository.blob(b"def caf\xe9 :: i64\n");
    let many: Vec<Entry> = (0..4097)
        .map(|index| file(&format!("M{index}.tz"), &point))
        .collect();
    let deep = format!("{}Deep.tz", "D/".repeat(16));
    let cases: Vec<(Vec<Entry>, &str, String)> = vec![
        (
            base(vec![("L.tz".to_owned(), "120000", "blob", symlink.clone())]),
            "E2007",
            "git dependency 'geometry-core' has a symbolic link or submodule at 'L.tz'; packages may contain only regular source files".to_owned(),
        ),
        (
            base(vec![("Sub.tz".to_owned(), "160000", "commit", REV.to_owned())]),
            "E2007",
            "has a symbolic link or submodule at 'Sub.tz'".to_owned(),
        ),
        (
            base(vec![file("a.tz", &point), file("A.tz", &point)]),
            "E2007",
            "git dependency 'geometry-core' has paths that differ only in case: ".to_owned(),
        ),
        (
            base(vec![file("shapes/X.tz", &point), file("Shapes/Y.tz", &point)]),
            "E2007",
            "has paths that differ only in case".to_owned(),
        ),
        (
            vec![file("sub/Tsuzuri.toml", &manifest), file("Point.tz", &point)],
            "E2007",
            "git dependency 'geometry-core' has no Tsuzuri.toml at the repository root of rev ".to_owned(),
        ),
        (
            base(vec![file("Latin.tz", &latin1)]),
            "E2007",
            "git dependency 'geometry-core' has a source that is not UTF-8: 'Latin.tz'".to_owned(),
        ),
        (
            base(vec![file("Large.tz", &large)]),
            "E0003",
            "source exceeds the 4194304-byte limit".to_owned(),
        ),
        (
            base(many),
            "E1017",
            "module discovery exceeds 4096 source files".to_owned(),
        ),
        (
            base(vec![file(&deep, &point)]),
            "E1017",
            "module discovery exceeds 1024 directories or 16 path segments".to_owned(),
        ),
        (
            base(vec![file("a:b.tz", &point)]),
            "E2007",
            "git dependency 'geometry-core' has an unsafe path 'a:b.tz'".to_owned(),
        ),
        (
            base(vec![file("a\\b.tz", &point)]),
            "E2007",
            "has an unsafe path 'a\\b.tz'".to_owned(),
        ),
        (
            base(vec![file("x\u{1}y.tz", &point)]),
            "E2007",
            "has an unsafe path".to_owned(),
        ),
        (
            base(vec![file(&format!("{}.tz", "N".repeat(253)), &point)]),
            "E2007",
            "has an unsafe path".to_owned(),
        ),
    ];
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    scratch.write("app/Main.tz", "42\n");
    for (entries, code, message) in cases {
        let rev = repository.commit_entries(&entries);
        scratch.write(
            "app/Tsuzuri.toml",
            &app_manifest(&git_dependency("geometry-core", &repository.url(), &rev)),
        );
        let output = scratch.tsuzuri(&["fetch", app]);
        assert_error(&output, code, &message);
        assert!(
            stderr(&output).contains(&native("app/Tsuzuri.toml")),
            "{}",
            stderr(&output)
        );
        assert!(!scratch.path("app/Tsuzuri.lock").exists(), "{message}");
    }
    // A 252-byte stem plus `.tz` is the longest accepted name, so the check above
    // rejects 256 bytes. Files outside the package selection are ignored.
    let accepted = format!("{}.tz", "N".repeat(252));
    let rev = repository.commit_entries(&base(vec![
        file("README.md", &point),
        file(".hidden/X.tz", &latin1),
        file("sub/Tsuzuri.toml", &manifest),
        file("Tsuzuri.lock", &point),
        ("vendor".to_owned(), "160000", "commit", REV.to_owned()),
        ("docs/link.md".to_owned(), "120000", "blob", symlink),
        file("notes/a:b.txt", &point),
        file("Large.bin", &large),
        file(&accepted, &point),
        file("Nested/Deeper/Value.tz", &point),
    ]));
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(&git_dependency("geometry-core", &repository.url(), &rev)),
    );
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    let sha256 = parse_lock(
        &fs::read_to_string(scratch.path("app/Tsuzuri.lock")).unwrap(),
        0,
    )
    .unwrap()[&lock_key("geometry-core", None)]
        .sha256
        .clone();
    assert_eq!(
        sha256,
        sha256_of(&[
            ("Tsuzuri.toml", GEOMETRY),
            ("Point.tz", POINT),
            (&accepted, POINT),
            ("Nested/Deeper/Value.tz", POINT),
        ])
    );
    let store = scratch.store(&sha256);
    for ignored in [
        "README.md",
        ".hidden",
        "sub",
        "Tsuzuri.lock",
        "vendor",
        "docs",
        "notes",
        "Large.bin",
    ] {
        assert!(!store.join(ignored).exists(), "{ignored}");
    }
    assert!(store.join("Nested/Deeper/Value.tz").is_file());
}

#[test]
fn url_allowed_rejects_file_urls_under_https_packages() {
    use tsuzuri::fetch::url_allowed;
    assert!(!url_allowed(Some("https://a/b.git"), "file:///x"));
    assert!(url_allowed(Some("https://a/b.git"), "https://c/d.git"));
    assert!(url_allowed(None, "file:///x"));
    assert!(url_allowed(None, "https://c/d.git"));
    assert!(url_allowed(Some("file:///y"), "file:///x"));
    assert!(url_allowed(Some("file:///y"), "https://c/d.git"));
}

#[test]
fn fetch_detects_lock_mismatch_and_repairs_store() {
    let scratch = Scratch::new("mismatch");
    let (geometry, geometry_rev, other, other_rev) = fetch_project(&scratch);
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    let lock = scratch.path("app/Tsuzuri.lock");
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    let expected = expected_lock(&geometry, &geometry_rev, &other, &other_rev);
    let sha256 = parse_lock(&expected, 0).unwrap()[&lock_key("geometry-core", None)]
        .sha256
        .clone();
    // A lockfile that records other content for the same url and rev stops the fetch.
    let forged = expected.replace(&sha256, &"0".repeat(64));
    fs::write(&lock, &forged).unwrap();
    let output = scratch.tsuzuri(&["fetch", app]);
    assert_error(
        &output,
        "E2007",
        &format!(
            "git dependency 'geometry-core' at rev {geometry_rev} has sha256 {sha256} but Tsuzuri.lock records {}; remove its entry only if you trust the new content",
            "0".repeat(64)
        ),
    );
    assert!(stderr(&output).contains("Tsuzuri.lock"));
    assert_eq!(fs::read_to_string(&lock).unwrap(), forged);
    fs::write(&lock, &expected).unwrap();
    // A damaged store entry fails the build until fetch replaces it.
    let point = scratch.store(&sha256).join("Point.tz");
    fs::write(&point, "def value :: i64\nfn value = 0\n").unwrap();
    assert_error(
        &scratch.tsuzuri(&["check", app]),
        "E2007",
        "git dependency 'geometry-core' does not match its sha256 in Tsuzuri.lock; run tsuzuri fetch to restore it",
    );
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    assert_eq!(fs::read_to_string(&point).unwrap(), POINT);
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    assert_success(&scratch.tsuzuri(&["check", app]));
    // A missing store entry is downloaded again.
    fs::remove_dir_all(scratch.store(&sha256)).unwrap();
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    assert_success(&scratch.tsuzuri(&["check", app]));
    // One package name cannot name two revs in one graph.
    let second = geometry.commit(&[
        ("Tsuzuri.toml", GEOMETRY.as_bytes()),
        ("Point.tz", b"def value :: i64\nfn value = 43\n"),
    ]);
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(&format!(
            "{}{}",
            git_dependency("geometry-core", &geometry.url(), &second),
            git_dependency("other", &other.url(), &other_rev)
        )),
    );
    let conflict = "package 'geometry-core' is required from different sources";
    let output = scratch.tsuzuri(&["fetch", app]);
    assert_error(&output, "E1011", conflict);
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    // Offline, the root's new rev is not in the lockfile yet.
    assert_error(
        &scratch.tsuzuri(&["check", app]),
        "E2007",
        "Tsuzuri.lock does not record git dependency 'geometry-core' at this url and rev",
    );
    // A git package cannot share its name with a path package.
    scratch.write("local/Tsuzuri.toml", GEOMETRY);
    scratch.write("local/Point.tz", POINT);
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(&format!(
            "geometry-core = {{ path = \"../local\" }}\n{}",
            git_dependency("other", &other.url(), &other_rev)
        )),
    );
    assert_error(&scratch.tsuzuri(&["fetch", app]), "E1011", conflict);
    // A missing commit reports git's reason.
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(&git_dependency(
            "geometry-core",
            &geometry.url(),
            &"9".repeat(40),
        )),
    );
    let output = scratch.tsuzuri(&["fetch", app]);
    assert_error(
        &output,
        "E2007",
        &format!(
            "git fetch of {} at {} failed: ",
            geometry.url(),
            "9".repeat(40)
        ),
    );
    assert!(
        stderr(&output).contains("check the url, the commit id, and network access"),
        "{}",
        stderr(&output)
    );
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
}

#[cfg(unix)]
#[test]
fn builds_never_run_git() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("no-git");
    fetch_project(&scratch);
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    let marker = scratch.path("git-was-run");
    let bin = scratch.path("bin");
    fs::create_dir(&bin).unwrap();
    let git = bin.join("git");
    fs::write(
        &git,
        format!("#!/bin/sh\necho \"$@\" > '{}'\nexit 1\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let docs = scratch.path("docs");
    let ir = scratch.path("app.ll");
    for arguments in [
        vec!["check", app],
        vec!["doc", app, "-o", docs.to_str().unwrap()],
        vec!["build", app, "--emit", "llvm", "-o", ir.to_str().unwrap()],
        vec!["test", app, "--list"],
    ] {
        let output = scratch.tsuzuri_with(&arguments, &[("PATH", &bin)]);
        assert_success(&output);
        assert!(!marker.exists(), "{arguments:?} ran git");
    }
    // The fake git does run when fetch needs to download.
    fs::remove_dir_all(scratch.cache().join("packages/git")).unwrap();
    let output = scratch.tsuzuri_with(&["fetch", app], &[("PATH", &bin)]);
    assert_error(
        &output,
        "E2007",
        "git 2.32 or later is required to fetch git dependencies (found: none)",
    );
    assert!(marker.exists());
}

// Phase 2: registry dependencies, minimal version selection, and `tsuzuri publish`.

use tsuzuri::package::{VERSION_FORM, VERSION_RULE, Version, parse_index, render_index_entry};

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

#[test]
fn versions_parse_and_compare_compatibility_ranges() {
    assert_eq!(
        version("1.2.3"),
        Version {
            major: 1,
            minor: 2,
            patch: 3
        }
    );
    assert_eq!(version("0.0.0").to_string(), "0.0.0");
    assert_eq!(
        version("18446744073709551615.0.10").to_string(),
        "18446744073709551615.0.10"
    );
    for text in [
        "",
        "1",
        "1.2",
        "1.2.3.4",
        "01.2.3",
        "1.02.3",
        "1.2.03",
        "v1.2.3",
        "1.2.3-beta",
        "1.2.3+build",
        "^1.2.3",
        ">=1.2.3",
        "~1.2.3",
        "1.2.x",
        "1.2.*",
        " 1.2.3",
        "1.2.3 ",
        "1..3",
        "-1.2.3",
        "+1.2.3",
        "18446744073709551616.0.0",
        "１.2.3",
    ] {
        assert_eq!(Version::parse(text), None, "{text}");
    }
    assert!(version("1.0.0") < version("1.0.1") && version("1.9.9") < version("1.10.0"));
    // Same major from 1.0.0, same 0.minor before it.
    for (requirement, candidate, satisfied) in [
        ("1.2.3", "1.2.3", true),
        ("1.2.3", "1.2.4", true),
        ("1.2.3", "1.9.0", true),
        ("1.2.3", "1.2.2", false),
        ("1.2.3", "2.0.0", false),
        ("1.2.3", "0.9.0", false),
        ("0.2.3", "0.2.9", true),
        ("0.2.3", "0.3.0", false),
        ("0.2.3", "1.0.0", false),
        ("0.0.1", "0.0.2", true),
        ("0.0.1", "0.1.0", false),
    ] {
        assert_eq!(
            version(candidate).satisfies(version(requirement)),
            satisfied,
            "{candidate} for {requirement}"
        );
        assert_eq!(
            version(requirement).compatible(version(candidate)),
            satisfied
                || version(candidate) < version(requirement)
                    && version(candidate).major == version(requirement).major
                    && (version(requirement).major != 0
                        || version(candidate).minor == version(requirement).minor),
            "{candidate} and {requirement}"
        );
    }
}

#[test]
fn manifest_accepts_registry_dependencies_and_index() {
    let manifest = parse_manifest(
        &format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[registry]\nindex = \"https://example.org/index.git\" # pinned below\nrev = \"{REV}\"\n\n[dependencies]\ngeometry-core = {{ version = \"1.2.3\" }}\ntight = {{version=\"0.1.0\"}}\nlocal = {{ path = \"../local\" }}\n"
        ),
        0,
    )
    .unwrap();
    assert_eq!(
        manifest.dependencies["geometry-core"].source,
        DependencySource::Registry(version("1.2.3"))
    );
    assert_eq!(
        manifest.dependencies["tight"].source,
        DependencySource::Registry(version("0.1.0"))
    );
    let registry = manifest.registry.unwrap();
    assert_eq!(registry.index, "https://example.org/index.git");
    assert_eq!(registry.rev.as_deref(), Some(REV));
    let manifest = parse_manifest(
        &format!("{GEOMETRY}[registry]\nindex = \"file:///srv/index.git\"\n"),
        0,
    )
    .unwrap();
    assert_eq!(manifest.registry.unwrap().rev, None);
    assert_eq!(parse_manifest(GEOMETRY, 0).unwrap().registry, None);
    for (text, message) in [
        ("[dependencies]\na = { version = \"1.2\" }", VERSION_RULE),
        ("[dependencies]\na = { version = \"^1.2.3\" }", VERSION_RULE),
        (
            "[dependencies]\na = { version = \"1.2.3-beta\" }",
            VERSION_RULE,
        ),
        ("[dependencies]\na = { version = \"01.2.3\" }", VERSION_RULE),
        ("[dependencies]\na = { version \"1.2.3\" }", VERSION_FORM),
        (
            "[dependencies]\na = { version = \"1.2.3\", git = \"https://e.org/a.git\" }",
            VERSION_FORM,
        ),
        (
            "[dependencies]\na = { version = \"1.2.3\", native = true }",
            VERSION_FORM,
        ),
        ("[dependencies]\na = { tag = \"v1\" }", GIT_FORM),
        (
            "[registry]\nrev = \"0123456789abcdef0123456789abcdef01234567\"",
            "[registry] requires index = \"https://...\"",
        ),
        ("[registry]", "[registry] requires index = \"https://...\""),
        (
            "[registry]\nindex = \"http://e.org/index.git\"",
            GIT_URL_RULE,
        ),
        (
            "[registry]\nindex = \"https://e.org/index.git\"\nrev = \"main\"",
            GIT_REV_RULE,
        ),
        (
            "[registry]\nindex = \"https://e.org/a.git\"\nindex = \"https://e.org/b.git\"",
            "registry keys must occur at most once",
        ),
        (
            "[registry]\nurl = \"https://e.org/a.git\"",
            "unknown registry key; expected index or rev",
        ),
        (
            "[registry]\nindex = [\"https://e.org/a.git\"]",
            "expected '\"'",
        ),
        (
            "[registry]\nindex = \"https://e.org/a.git\"\n[registry]",
            "expected [package] followed by optional [dependencies], [sources], [wasm], [native], [registry], [capabilities], [windows] and [macos], each once",
        ),
        (
            "[windows]\nunknown = \"x\"",
            "unknown windows key; expected subsystem, manifest, icon, version, or resources",
        ),
        (
            "[windows]\nmanifest = \"/abs.manifest\"",
            "windows paths must be nonempty relative paths",
        ),
        (
            "[windows]\nversion = \"1.2.3.4.5\"",
            "version must be MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH.BUILD with each part from 0 to 65535",
        ),
        (
            "[windows]\nresources = [\"dialog.rc\", \"bad.ico\"]",
            "windows resources must be .rc or .res files",
        ),
    ] {
        let error = parse_manifest(&format!("{GEOMETRY}{text}\n"), 3).unwrap_err();
        assert_eq!(error.code, "E0002", "{text}: {}", error.message);
        assert_eq!(error.message, message, "{text}");
        assert_eq!(error.span.source, Some(3), "{text}");
    }

    let win = parse_manifest(
        &format!(
            "{GEOMETRY}\n[windows]\nsubsystem = \"windows\"\nmanifest = \"app.manifest\"\nicon = \"assets/app.ico\"\nversion = \"1.2.3\"\nresources = [\"dialogs.rc\", \"extra.RES\"]\n"
        ),
        0,
    )
    .unwrap()
    .windows;
    assert_eq!(win.subsystem, Some(tsuzuri::driver::Subsystem::Windows));
    assert_eq!(
        win.manifest.as_deref(),
        Some(std::path::Path::new("app.manifest"))
    );
    assert_eq!(
        win.icon.as_deref(),
        Some(std::path::Path::new("assets/app.ico"))
    );
    assert_eq!(win.version, Some(("1.2.3".to_owned(), [1, 2, 3, 0])));
    assert_eq!(
        win.resources,
        vec![
            std::path::PathBuf::from("dialogs.rc"),
            std::path::PathBuf::from("extra.RES"),
        ]
    );
}

#[test]
fn lock_format_2_records_registry_versions_and_reads_format_1() {
    let entry = |git: &str, rev: char, sha: char, version: Option<&str>| LockEntry {
        source: git_source(git, &rev.to_string().repeat(40)),
        sha256: sha.to_string().repeat(64),
        version: version.map(self::version),
    };
    let entries = locked([
        (
            "gamma".to_owned(),
            entry("https://example.org/gamma.git", 'a', 'c', Some("1.3.0")),
        ),
        (
            "fork".to_owned(),
            entry("file:///srv/fork.git", 'b', 'd', None),
        ),
    ]);
    let canonical = format!(
        "{{\n  \"format\": 2,\n  \"packages\": [\n    {{\n      \"name\": \"fork\",\n      \"git\": \"file:///srv/fork.git\",\n      \"rev\": \"{}\",\n      \"sha256\": \"{}\"\n    }},\n    {{\n      \"name\": \"gamma\",\n      \"version\": \"1.3.0\",\n      \"git\": \"https://example.org/gamma.git\",\n      \"rev\": \"{}\",\n      \"sha256\": \"{}\"\n    }}\n  ]\n}}\n",
        "b".repeat(40),
        "d".repeat(64),
        "a".repeat(40),
        "c".repeat(64)
    );
    assert_eq!(render_lock(&entries), canonical);
    assert_eq!(parse_lock(&canonical, 0).unwrap(), entries);
    let shuffled = format!(
        "{{\"packages\": [{{\"sha256\": \"{}\", \"git\": \"https://example.org/gamma.git\", \"version\": \"1.3.0\", \"rev\": \"{}\", \"name\": \"gamma\"}}, {{\"name\": \"fork\", \"rev\": \"{}\", \"git\": \"file:///srv/fork.git\", \"sha256\": \"{}\"}}], \"format\": 2}}",
        "c".repeat(64),
        "a".repeat(40),
        "b".repeat(40),
        "d".repeat(64)
    );
    assert_eq!(render_lock(&parse_lock(&shuffled, 0).unwrap()), canonical);
    // Without registry packages the lockfile stays format 1, which format 2 readers accept.
    let git_only = locked([(
        "fork".to_owned(),
        entry("file:///srv/fork.git", 'b', 'd', None),
    )]);
    assert!(render_lock(&git_only).starts_with("{\n  \"format\": 1,\n"));
    assert_eq!(parse_lock(&render_lock(&git_only), 0).unwrap(), git_only);
}

#[test]
fn index_files_parse_strictly_and_entries_render_canonically() {
    let sha = "c".repeat(64);
    let version_entry = |version: &str, dependencies: &str| {
        format!(
            "{{\"version\": \"{version}\", \"git\": \"https://example.org/gamma.git\", \"rev\": \"{REV}\", \"sha256\": \"{sha}\", \"dependencies\": {{{dependencies}}}}}"
        )
    };
    let file = |versions: &[String]| {
        format!(
            "{{\"name\": \"gamma\", \"versions\": [{}]}}",
            versions.join(", ")
        )
    };
    let parsed = parse_index(
        "gamma",
        &file(&[
            version_entry("1.1.0", ""),
            version_entry("1.0.0", "\"delta\": \"0.2.0\", \"alpha\": \"1.0.0\""),
        ]),
    )
    .unwrap();
    assert_eq!(
        parsed.keys().map(Version::to_string).collect::<Vec<_>>(),
        ["1.0.0", "1.1.0"]
    );
    let first = &parsed[&version("1.0.0")];
    assert_eq!(first.source.url(), "https://example.org/gamma.git");
    assert_eq!(
        first.dependencies,
        BTreeMap::from([
            ("alpha".to_owned(), vec![version("1.0.0")]),
            ("delta".to_owned(), vec![version("0.2.0")])
        ])
    );
    assert_eq!(
        render_index_entry(version("1.0.0"), first),
        format!(
            "{{\n  \"version\": \"1.0.0\",\n  \"git\": \"https://example.org/gamma.git\",\n  \"rev\": \"{REV}\",\n  \"sha256\": \"{sha}\",\n  \"dependencies\": {{\n    \"alpha\": \"1.0.0\",\n    \"delta\": \"0.2.0\"\n  }}\n}}\n"
        )
    );
    assert_eq!(
        render_index_entry(version("1.1.0"), &parsed[&version("1.1.0")]),
        format!(
            "{{\n  \"version\": \"1.1.0\",\n  \"git\": \"https://example.org/gamma.git\",\n  \"rev\": \"{REV}\",\n  \"sha256\": \"{sha}\",\n  \"dependencies\": {{}}\n}}\n"
        )
    );
    assert!(
        parse_index("gamma", "{\"name\": \"gamma\", \"versions\": []}")
            .unwrap()
            .is_empty()
    );
    for (text, detail) in [
        ("[]".to_owned(), "expected an object"),
        (
            file(&[]).replace("\"gamma\"", "\"delta\""),
            "name must be \"gamma\"",
        ),
        (
            file(&[]).replace("versions", "releases"),
            "unknown key 'releases'",
        ),
        (
            file(&[version_entry("1.1.0", ""), version_entry("1.1.0", "")]),
            "duplicate version 1.1.0",
        ),
        (file(&[version_entry("1.1", "")]), "invalid version '1.1'"),
        (
            file(&[version_entry("1.1.0", "\"Delta\": \"1.0.0\"")]),
            "invalid dependency 'Delta' of version 1.1.0",
        ),
        (
            file(&[version_entry("1.1.0", "\"delta\": \">=1.0.0\"")]),
            "invalid dependency 'delta' of version 1.1.0",
        ),
        (
            file(&[version_entry("1.1.0", "").replace("https://", "http://")]),
            "invalid git url of version 1.1.0",
        ),
        (
            file(&[version_entry("1.1.0", "").replace(REV, "main")]),
            "invalid rev of version 1.1.0",
        ),
        (
            file(&[version_entry("1.1.0", "").replace(&sha, "c")]),
            "invalid sha256 of version 1.1.0",
        ),
        (
            file(&[version_entry("1.1.0", "").replace("\"dependencies\": {}", "\"yanked\": true")]),
            "unknown version key 'yanked'",
        ),
        (
            file(&[version_entry("1.1.0", "").replace(", \"dependencies\": {}", "")]),
            "version 1.1.0 needs a dependencies object",
        ),
        (
            file(&[
                version_entry("1.1.0", "").replace("\"git\"", "\"version\": \"1.2.0\", \"git\"")
            ]),
            "duplicate key 'version'",
        ),
        // E34: array-form dependency validation.
        (
            file(&[version_entry("1.1.0", "\"common\": []")]),
            "a version array needs at least two versions",
        ),
        (
            file(&[version_entry("1.1.0", "\"common\": [\"1.0.0\"]")]),
            "a version array needs at least two versions",
        ),
        (
            file(&[version_entry("1.1.0", "\"common\": [\"2.0.0\", \"1.0.0\"]")]),
            "versions must be in ascending order",
        ),
        (
            file(&[version_entry("1.1.0", "\"common\": [\"1.0.0\", \"1.2.0\"]")]),
            "duplicate version series",
        ),
        (
            file(&[version_entry("1.1.0", "\"common\": [\"1.0.0\", \"2.0\"]")]),
            "expected a version string in array",
        ),
        (
            file(&[version_entry("1.1.0", "\"common\": [\"1.0.0\", 2]")]),
            "expected a version string in array",
        ),
    ] {
        let error = parse_index("gamma", &text).unwrap_err();
        assert!(error.contains(detail), "{detail}: {error}");
    }
    // E34: round-trip for a multi-series dependency array.
    let multi = parse_index(
        "gamma",
        &file(&[version_entry("1.2.0", "\"common\": [\"1.0.0\", \"2.0.0\"]")]),
    )
    .unwrap();
    let multi_entry = &multi[&version("1.2.0")];
    assert_eq!(
        multi_entry.dependencies,
        BTreeMap::from([(
            "common".to_owned(),
            vec![version("1.0.0"), version("2.0.0")]
        )])
    );
    assert_eq!(
        render_index_entry(version("1.2.0"), multi_entry),
        format!(
            "{{\n  \"version\": \"1.2.0\",\n  \"git\": \"https://example.org/gamma.git\",\n  \"rev\": \"{REV}\",\n  \"sha256\": \"{sha}\",\n  \"dependencies\": {{\n    \"common\": [\"1.0.0\", \"2.0.0\"]\n  }}\n}}\n"
        )
    );
}

/// A registry: one repository per package with a commit per version, and an index
/// repository whose `index/<name>.json` lists them. Expected hashes come from the
/// committed files.
struct RegistryFixture<'a> {
    scratch: &'a Scratch,
    repositories: BTreeMap<String, Repository>,
    versions: BTreeMap<String, Vec<String>>,
    index: Repository,
}

impl<'a> RegistryFixture<'a> {
    fn new(scratch: &'a Scratch) -> Self {
        Self {
            scratch,
            repositories: BTreeMap::new(),
            versions: BTreeMap::new(),
            index: scratch.repository("index"),
        }
    }

    fn repository(&mut self, name: &str) -> &Repository {
        if !self.repositories.contains_key(name) {
            let repository = self.scratch.repository(name);
            self.repositories.insert(name.to_owned(), repository);
        }
        &self.repositories[name]
    }

    fn manifest(name: &str, version: &str, dependencies: &[(&str, &str)]) -> String {
        let mut manifest =
            format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\n[dependencies]\n");
        for (dependency, requirement) in dependencies {
            manifest += &format!("{dependency} = {{ version = \"{requirement}\" }}\n");
        }
        manifest
    }

    /// Commits `name` `version` with a `Value.tz` and adds its index entry with
    /// `entry_dependencies`; returns the commit and its content hash.
    fn publish_with(
        &mut self,
        name: &str,
        version: &str,
        dependencies: &[(&str, &str)],
        entry_dependencies: &[(&str, &str)],
        source: &str,
    ) -> (String, String) {
        let manifest = Self::manifest(name, version, dependencies);
        let repository = self.repository(name);
        let rev = repository.commit(&[
            ("Tsuzuri.toml", manifest.as_bytes()),
            ("Value.tz", source.as_bytes()),
        ]);
        let url = repository.url();
        let sha256 = sha256_of(&[("Tsuzuri.toml", &manifest), ("Value.tz", source)]);
        self.add_entry(name, version, &url, &rev, &sha256, entry_dependencies);
        (rev, sha256)
    }

    fn publish(
        &mut self,
        name: &str,
        version: &str,
        dependencies: &[(&str, &str)],
        source: &str,
    ) -> (String, String) {
        self.publish_with(name, version, dependencies, dependencies, source)
    }

    fn add_entry(
        &mut self,
        name: &str,
        version: &str,
        url: &str,
        rev: &str,
        sha256: &str,
        dependencies: &[(&str, &str)],
    ) {
        let dependencies = dependencies
            .iter()
            .map(|(dependency, requirement)| format!("\"{dependency}\": \"{requirement}\""))
            .collect::<Vec<_>>()
            .join(", ");
        self.versions.entry(name.to_owned()).or_default().push(format!(
            "{{\"version\": \"{version}\", \"git\": \"{url}\", \"rev\": \"{rev}\", \"sha256\": \"{sha256}\", \"dependencies\": {{{dependencies}}}}}"
        ));
    }

    /// Adds the index entry of a version that is published as the `.tzlib` at `url` (E29).
    fn add_tzlib_entry(
        &mut self,
        name: &str,
        version: &str,
        url: &str,
        sha256: &str,
        dependencies: &[(&str, &str)],
    ) {
        let dependencies = dependencies
            .iter()
            .map(|(dependency, requirement)| format!("\"{dependency}\": \"{requirement}\""))
            .collect::<Vec<_>>()
            .join(", ");
        self.versions.entry(name.to_owned()).or_default().push(format!(
            "{{\"version\": \"{version}\", \"tzlib\": \"{url}\", \"sha256\": \"{sha256}\", \"dependencies\": {{{dependencies}}}}}"
        ));
    }

    /// Commits the index files and returns the commit.
    fn commit_index(&self) -> String {
        let files: Vec<(String, String)> = self
            .versions
            .iter()
            .map(|(name, versions)| {
                (
                    format!("index/{name}.json"),
                    format!(
                        "{{\n  \"name\": \"{name}\",\n  \"versions\": [\n    {}\n  ]\n}}\n",
                        versions.join(",\n    ")
                    ),
                )
            })
            .collect();
        let files: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_bytes()))
            .collect();
        self.index.commit(&files)
    }
}

fn value(number: i64) -> String {
    format!("def value :: i64\nfn value = {number}\n")
}

fn registry_app(scratch: &Scratch, index: &str, rev: Option<&str>, dependencies: &[(&str, &str)]) {
    let mut manifest = app_manifest("");
    for (name, requirement) in dependencies {
        manifest += &format!("{name} = {{ version = \"{requirement}\" }}\n");
    }
    manifest += &format!("\n[registry]\nindex = \"{index}\"\n");
    if let Some(rev) = rev {
        manifest += &format!("rev = \"{rev}\"\n");
    }
    scratch.write("app/Tsuzuri.toml", &manifest);
    scratch.write("app/Main.tz", "42\n");
}

fn registry_lock(entries: &[(&str, &str, &str, &str, &str)]) -> String {
    render_lock(&locked(
        entries
            .iter()
            .map(|(name, version, git, rev, sha256)| {
                (
                    (*name).to_owned(),
                    LockEntry {
                        source: git_source(git, rev),
                        sha256: (*sha256).to_owned(),
                        version: Some(self::version(version)),
                    },
                )
            })
            .collect::<Vec<_>>(),
    ))
}

#[test]
fn registry_resolution_selects_minimal_versions() {
    let scratch = Scratch::new("registry");
    let mut registry = RegistryFixture::new(&scratch);
    let mut gamma = BTreeMap::new();
    for (version, number) in [
        ("1.1.0", 11),
        ("1.2.0", 12),
        ("1.3.0", 13),
        ("1.4.0", 14),
        ("2.0.0", 20),
    ] {
        gamma.insert(
            version,
            registry.publish("gamma", version, &[], &value(number)),
        );
    }
    registry.publish("delta", "1.0.0", &[], &value(1));
    registry.publish(
        "alpha",
        "1.0.0",
        &[("gamma", "1.3.0"), ("delta", "1.0.0")],
        &value(100),
    );
    let alpha_source = "def value :: i64\nfn value = 110 + Gamma::Value.value()\n";
    let alpha = registry.publish("alpha", "1.1.0", &[("gamma", "1.2.0")], alpha_source);
    registry.publish("alpha", "1.2.0", &[], &value(120));
    let beta_source = "def value :: i64\nfn value = Alpha::Value.value() + Gamma::Value.value()\n";
    let beta = registry.publish(
        "beta",
        "1.0.0",
        &[("alpha", "1.0.0"), ("gamma", "1.1.0")],
        beta_source,
    );
    let index_rev = registry.commit_index();
    let index = registry.index.url();
    // app needs alpha 1.1.0 and beta 1.0.0; beta needs alpha 1.0.0 (a diamond) and gamma 1.1.0;
    // alpha 1.1.0 needs gamma 1.2.0, and the unselected alpha 1.0.0 still raises gamma to 1.3.0.
    // delta is needed only by alpha 1.0.0, so the build has no delta.
    registry_app(
        &scratch,
        &index,
        Some(&index_rev),
        &[("alpha", "1.1.0"), ("beta", "1.0.0")],
    );
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (Alpha::Value.value() + Beta::Value.value()) as i32\n",
    );
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    let output = scratch.tsuzuri(&["fetch", app]);
    assert_success(&output);
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    let alpha_manifest = RegistryFixture::manifest("alpha", "1.1.0", &[("gamma", "1.2.0")]);
    let beta_manifest =
        RegistryFixture::manifest("beta", "1.0.0", &[("alpha", "1.0.0"), ("gamma", "1.1.0")]);
    let gamma_manifest = RegistryFixture::manifest("gamma", "1.3.0", &[]);
    let url = |name: &str| registry.repositories[name].url();
    let expected = registry_lock(&[
        (
            "alpha",
            "1.1.0",
            &url("alpha"),
            &alpha.0,
            &sha256_of(&[
                ("Tsuzuri.toml", &alpha_manifest),
                ("Value.tz", alpha_source),
            ]),
        ),
        (
            "beta",
            "1.0.0",
            &url("beta"),
            &beta.0,
            &sha256_of(&[("Tsuzuri.toml", &beta_manifest), ("Value.tz", beta_source)]),
        ),
        (
            "gamma",
            "1.3.0",
            &url("gamma"),
            &gamma["1.3.0"].0,
            &sha256_of(&[("Tsuzuri.toml", &gamma_manifest), ("Value.tz", &value(13))]),
        ),
    ]);
    let lock = scratch.path("app/Tsuzuri.lock");
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    assert!(expected.starts_with("{\n  \"format\": 2,\n"));
    assert_success(&scratch.tsuzuri(&["check", app]));
    // The selection does not depend on the lockfile, the pinned index commit, or a rerun.
    let modified = fs::metadata(&lock).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    assert_eq!(fs::metadata(&lock).unwrap().modified().unwrap(), modified);
    fs::remove_file(&lock).unwrap();
    registry_app(
        &scratch,
        &index,
        None,
        &[("alpha", "1.1.0"), ("beta", "1.0.0")],
    );
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (Alpha::Value.value() + Beta::Value.value()) as i32\n",
    );
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    // Builds stay offline: they need neither the index nor its [registry] section.
    let manifest = fs::read_to_string(scratch.path("app/Tsuzuri.toml")).unwrap();
    let without_registry = &manifest[..manifest.find("\n[registry]").unwrap() + 1];
    fs::write(scratch.path("app/Tsuzuri.toml"), without_registry).unwrap();
    assert_success(&scratch.tsuzuri(&["check", app]));
    assert_error(
        &scratch.tsuzuri(&["fetch", app]),
        "E2007",
        "registry dependency 'alpha' needs a [registry] index in the root package's Tsuzuri.toml",
    );
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    // A requirement that the locked version satisfies needs no fetch; a newer one does.
    fs::write(
        scratch.path("app/Tsuzuri.toml"),
        without_registry.replace(
            "alpha = { version = \"1.1.0\" }",
            "alpha = { version = \"1.0.5\" }",
        ),
    )
    .unwrap();
    assert_success(&scratch.tsuzuri(&["check", app]));
    for requirement in ["1.2.0", "2.0.0", "0.1.0"] {
        fs::write(
            scratch.path("app/Tsuzuri.toml"),
            without_registry.replace(
                "alpha = { version = \"1.1.0\" }",
                &format!("alpha = {{ version = \"{requirement}\" }}"),
            ),
        )
        .unwrap();
        assert_error(
            &scratch.tsuzuri(&["check", app]),
            "E2007",
            &format!(
                "Tsuzuri.lock does not record a version of 'alpha' that satisfies {requirement}; run tsuzuri fetch"
            ),
        );
    }
    // A lockfile whose version was edited no longer matches the package.
    fs::write(scratch.path("app/Tsuzuri.toml"), without_registry).unwrap();
    fs::write(
        &lock,
        expected.replace("\"version\": \"1.3.0\"", "\"version\": \"1.3.1\""),
    )
    .unwrap();
    assert_error(
        &scratch.tsuzuri(&["check", app]),
        "E2007",
        "registry package 'gamma' declares version 1.3.0 but Tsuzuri.lock records 1.3.1; run tsuzuri fetch",
    );
    fs::write(&lock, &expected).unwrap();
    let gamma_root =
        scratch.store(&parse_lock(&expected, 0).unwrap()[&lock_key("gamma", Some("1.3.0"))].sha256);
    fs::write(gamma_root.join("Value.tz"), value(99)).unwrap();
    assert_error(
        &scratch.tsuzuri(&["check", app]),
        "E2007",
        "registry dependency 'gamma' does not match its sha256 in Tsuzuri.lock; run tsuzuri fetch to restore it",
    );
}

#[test]
fn registry_rejects_incompatible_and_missing_versions() {
    let scratch = Scratch::new("registry-errors");
    let mut registry = RegistryFixture::new(&scratch);
    let (gamma_rev, gamma_one) = registry.publish("gamma", "1.1.0", &[], &value(11));
    let gamma_two = registry.publish("gamma", "2.0.0", &[], &value(20));
    let zeta_one = registry.publish("zeta", "0.1.0", &[], &value(1));
    let zeta_two = registry.publish("zeta", "0.2.0", &[], &value(2));
    let beta = registry.publish("beta", "1.0.0", &[("gamma", "2.0.0")], &above("Gamma", 3));
    let eta = registry.publish("eta", "1.0.0", &[("zeta", "0.2.0")], &above("Zeta", 4));
    let index_rev = registry.commit_index();
    let index = registry.index.url();
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    let lock = scratch.path("app/Tsuzuri.lock");
    // E30: requirements of incompatible versions of one name are two packages of the build. The
    // application names the version that it requires itself, and each library the one that it
    // requires: 11 + (20 + 3) for gamma, and 1 + (2 + 4) for zeta, whose versions before 1.0.0
    // are incompatible from one minor version to the next.
    let url = |name: &str| registry.repositories[name].url();
    for (direct, library, name, exit, entries) in [
        (
            ("gamma", "1.1.0"),
            ("beta", "1.0.0"),
            "Gamma",
            34,
            [
                ("beta", "1.0.0", &beta),
                ("gamma", "1.1.0", &(gamma_rev.clone(), gamma_one.clone())),
                ("gamma", "2.0.0", &gamma_two),
            ],
        ),
        (
            ("zeta", "0.1.0"),
            ("eta", "1.0.0"),
            "Zeta",
            7,
            [
                ("eta", "1.0.0", &eta),
                ("zeta", "0.1.0", &zeta_one),
                ("zeta", "0.2.0", &zeta_two),
            ],
        ),
    ] {
        registry_app(&scratch, &index, Some(&index_rev), &[direct, library]);
        let library_namespace = if library.0 == "beta" { "Beta" } else { "Eta" };
        scratch.write(
            "app/Main.tz",
            &format!(
                "def main :: unit -> i32 = \\() -> ({name}::Value.value() + {library_namespace}::Value.value()) as i32\n"
            ),
        );
        let output = scratch.tsuzuri(&["fetch", app]);
        assert_success(&output);
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
        // Format 3: one entry for each version of the name, in version order.
        let entries: Vec<_> = entries
            .iter()
            .map(|(name, version, (rev, sha256))| (*name, Some(*version), url(name), rev, sha256))
            .collect();
        assert_eq!(
            fs::read_to_string(&lock).unwrap(),
            lock_json(
                3,
                &entries
                    .iter()
                    .map(|(name, version, url, rev, sha256)| {
                        (*name, *version, url.as_str(), rev.as_str(), sha256.as_str())
                    })
                    .collect::<Vec<_>>()
            )
        );
        assert_success(&scratch.tsuzuri(&["check", app]));
        assert_error(
            &scratch.tsuzuri(&["run", app]),
            "E2005",
            &format!("program exited with code {exit}"),
        );
        fs::remove_file(&lock).unwrap();
    }
    // One manifest that requires two versions of a name itself writes them under two keys, and
    // names one of them by another namespace.
    let two_versions = |namespace: &str| {
        let mut manifest = app_manifest(&format!(
            "gamma = {{ version = \"1.1.0\" }}\ngamma-two = {{ package = \"gamma\", version = \"2.0.0\"{namespace} }}\n"
        ));
        manifest += &format!("\n[registry]\nindex = \"{index}\"\nrev = \"{index_rev}\"\n");
        scratch.write("app/Tsuzuri.toml", &manifest);
    };
    two_versions("");
    let output = scratch.tsuzuri(&["fetch", app]);
    assert_error(
        &output,
        "E1011",
        "direct dependencies 'gamma' and 'gamma-two' both use namespace 'Gamma'; add namespace = \"...\" to one entry",
    );
    assert!(
        stderr(&output).contains(&format!("{}:7:1: error[E1011]", native("app/Tsuzuri.toml"))),
        "{}",
        stderr(&output)
    );
    assert_eq!(
        kinds(&scratch.tsuzuri(&["fetch", app, "--json"])),
        ["duplicate_dependency_namespace"]
    );
    assert!(!lock.exists());
    two_versions(", namespace = \"Gamma::Two\"");
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (Gamma::Value.value() + Gamma::Two::Value.value()) as i32\n",
    );
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    assert_error(
        &scratch.tsuzuri(&["run", app]),
        "E2005",
        "program exited with code 31",
    );
    fs::remove_file(&lock).unwrap();
    for (dependencies, code, message) in [
        (
            vec![("gamma", "1.5.0")],
            "E2007",
            "the registry index has no version 1.5.0 of 'gamma' (required by app)",
        ),
        (
            vec![("omega", "1.0.0")],
            "E2007",
            "the registry index has no package 'omega'",
        ),
    ] {
        registry_app(&scratch, &index, Some(&index_rev), &dependencies);
        let output = scratch.tsuzuri(&["fetch", app]);
        assert_error(&output, code, message);
        assert!(
            stderr(&output).contains(&native("app/Tsuzuri.toml")),
            "{}",
            stderr(&output)
        );
        assert!(!lock.exists(), "{message}");
    }
    // A missing index commit is a git failure.
    registry_app(
        &scratch,
        &index,
        Some(&"7".repeat(40)),
        &[("gamma", "1.1.0")],
    );
    assert_error(
        &scratch.tsuzuri(&["fetch", app]),
        "E2007",
        &format!(
            "git fetch of the registry index {index} at {} failed: ",
            "7".repeat(40)
        ),
    );
    // A registry package name cannot also name a git or path package.
    registry_app(&scratch, &index, Some(&index_rev), &[("gamma", "1.1.0")]);
    let manifest = fs::read_to_string(scratch.path("app/Tsuzuri.toml")).unwrap();
    scratch.write(
        "local/Tsuzuri.toml",
        &format!(
            "[package]\nname = \"local\"\nversion = \"0.1.0\"\n[dependencies]\n{}",
            git_dependency("gamma", &registry.repositories["gamma"].url(), &gamma_rev)
        ),
    );
    scratch.write("local/Value.tz", &value(5));
    fs::write(
        scratch.path("app/Tsuzuri.toml"),
        manifest.replace(
            "[dependencies]\n",
            "[dependencies]\nlocal = { path = \"../local\" }\n",
        ),
    )
    .unwrap();
    assert_error(
        &scratch.tsuzuri(&["fetch", app]),
        "E1011",
        "package 'gamma' is required from different sources",
    );
    assert!(!lock.exists());
    // Registry packages depend only on registry packages.
    let (rev, sha256) = registry.publish("theta", "1.0.0", &[], &value(6));
    let manifest = format!(
        "{}local = {{ path = \"../local\" }}\n",
        RegistryFixture::manifest("theta", "1.0.0", &[])
    );
    let root = scratch.store(&sha256_of(&[
        ("Tsuzuri.toml", &manifest),
        ("Value.tz", &value(6)),
    ]));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("Tsuzuri.toml"), &manifest).unwrap();
    fs::write(root.join("Value.tz"), value(6)).unwrap();
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest("theta = { version = \"1.0.0\" }\n"),
    );
    let sha256_with_path = sha256_of(&[("Tsuzuri.toml", &manifest), ("Value.tz", &value(6))]);
    assert_ne!(sha256_with_path, sha256);
    fs::write(
        &lock,
        registry_lock(&[(
            "theta",
            "1.0.0",
            &registry.repositories["theta"].url(),
            &rev,
            &sha256_with_path,
        )]),
    )
    .unwrap();
    assert_error(
        &scratch.tsuzuri(&["check", app]),
        "E1011",
        "registry packages can depend only on registry packages; use a version requirement",
    );
}

#[test]
fn registry_ignores_requirements_of_unselected_versions() {
    let scratch = Scratch::new("registry-unselected");
    let mut registry = RegistryFixture::new(&scratch);
    registry.publish("aaa", "1.0.0", &[], &value(1));
    registry.publish("aaa", "2.0.0", &[], &value(2));
    registry.publish("aaa", "3.0.0", &[], &value(3));
    // beta 1.0.0 is visited (delta requires it) but not selected: app needs beta 1.1.0.
    registry.publish("beta", "1.0.0", &[("aaa", "1.0.0")], &value(10));
    registry.publish("beta", "1.1.0", &[("aaa", "2.0.0")], &value(11));
    registry.publish("delta", "1.0.0", &[("beta", "1.0.0")], &value(20));
    // The same with an unselected version that needs a newer incompatible series.
    registry.publish("gamma", "1.0.0", &[("aaa", "3.0.0")], &value(30));
    registry.publish("gamma", "1.1.0", &[("aaa", "2.0.0")], &value(31));
    registry.publish("epsilon", "1.0.0", &[("gamma", "1.0.0")], &value(40));
    let index_rev = registry.commit_index();
    let index = registry.index.url();
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    let lock = scratch.path("app/Tsuzuri.lock");
    for (dependencies, selected) in [
        (
            vec![("beta", "1.1.0"), ("delta", "1.0.0")],
            vec![("aaa", "2.0.0"), ("beta", "1.1.0"), ("delta", "1.0.0")],
        ),
        (
            vec![("gamma", "1.1.0"), ("epsilon", "1.0.0")],
            vec![("aaa", "2.0.0"), ("epsilon", "1.0.0"), ("gamma", "1.1.0")],
        ),
    ] {
        let _ = fs::remove_file(&lock);
        registry_app(&scratch, &index, Some(&index_rev), &dependencies);
        assert_success(&scratch.tsuzuri(&["fetch", app]));
        let entries = parse_lock(&fs::read_to_string(&lock).unwrap(), 0).unwrap();
        let versions: Vec<(&str, String)> = entries
            .iter()
            .map(|((name, _), entry)| (name.as_str(), entry.version.unwrap().to_string()))
            .collect();
        let expected: Vec<(&str, String)> = selected
            .iter()
            .map(|(name, version)| (*name, (*version).to_owned()))
            .collect();
        assert_eq!(versions, expected);
        assert_success(&scratch.tsuzuri(&["check", app]));
    }
}

#[test]
fn registry_detects_tampered_index_entries() {
    let scratch = Scratch::new("registry-tamper");
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    let lock = scratch.path("app/Tsuzuri.lock");
    type Setup = Box<dyn Fn(&mut RegistryFixture)>;
    let cases: Vec<(&str, Setup, String)> = vec![
        (
            "a wrong sha256",
            Box::new(|registry: &mut RegistryFixture| {
                let manifest = RegistryFixture::manifest("gamma", "1.1.0", &[]);
                let repository = registry.repository("gamma");
                let rev = repository.commit(&[("Tsuzuri.toml", manifest.as_bytes()), ("Value.tz", value(11).as_bytes())]);
                let url = repository.url();
                registry.add_entry("gamma", "1.1.0", &url, &rev, &"0".repeat(64), &[]);
            }),
            format!("but the registry index records {}", "0".repeat(64)),
        ),
        (
            "other dependencies",
            Box::new(|registry: &mut RegistryFixture| {
                registry.publish("delta", "1.0.0", &[], &value(1));
                registry.publish_with("gamma", "1.1.0", &[], &[("delta", "1.0.0")], &value(11));
            }),
            "registry package 'gamma' 1.1.0 does not match its registry index entry (its dependencies differ)".to_owned(),
        ),
        (
            "another version",
            Box::new(|registry: &mut RegistryFixture| {
                let manifest = RegistryFixture::manifest("gamma", "1.0.0", &[]);
                let repository = registry.repository("gamma");
                let rev = repository.commit(&[("Tsuzuri.toml", manifest.as_bytes()), ("Value.tz", value(11).as_bytes())]);
                let url = repository.url();
                let sha256 = sha256_of(&[("Tsuzuri.toml", &manifest), ("Value.tz", &value(11))]);
                registry.add_entry("gamma", "1.1.0", &url, &rev, &sha256, &[]);
            }),
            "registry package 'gamma' 1.1.0 does not match its registry index entry (its version is \"1.0.0\")".to_owned(),
        ),
        (
            "another package",
            Box::new(|registry: &mut RegistryFixture| {
                let manifest = RegistryFixture::manifest("delta", "1.1.0", &[]);
                let repository = registry.repository("delta");
                let rev = repository.commit(&[("Tsuzuri.toml", manifest.as_bytes()), ("Value.tz", value(11).as_bytes())]);
                let url = repository.url();
                let sha256 = sha256_of(&[("Tsuzuri.toml", &manifest), ("Value.tz", &value(11))]);
                registry.add_entry("gamma", "1.1.0", &url, &rev, &sha256, &[]);
            }),
            "registry package 'gamma' 1.1.0 does not match its registry index entry (its package name is 'delta')".to_owned(),
        ),
        (
            "a duplicate version",
            Box::new(|registry: &mut RegistryFixture| {
                registry.publish("gamma", "1.1.0", &[], &value(11));
                registry.publish("gamma", "1.1.0", &[], &value(12));
            }),
            "the registry index file for 'gamma' is invalid (duplicate version 1.1.0); fix index/gamma.json in the registry index".to_owned(),
        ),
    ];
    for (index, (case, setup, message)) in cases.into_iter().enumerate() {
        let scratch = Scratch::new(&format!("registry-tamper-{index}"));
        let mut registry = RegistryFixture::new(&scratch);
        setup(&mut registry);
        let index_rev = registry.commit_index();
        registry_app(
            &scratch,
            &registry.index.url(),
            Some(&index_rev),
            &[("gamma", "1.1.0")],
        );
        let app = scratch.path("app");
        let output = scratch.tsuzuri(&["fetch", app.to_str().unwrap()]);
        assert_error(&output, "E2007", &message);
        assert!(!scratch.path("app/Tsuzuri.lock").exists(), "{case}");
    }
    // An index entry that changes after Tsuzuri.lock recorded it stops the fetch.
    let mut registry = RegistryFixture::new(&scratch);
    let (_, sha256) = registry.publish("gamma", "1.1.0", &[], &value(11));
    let index_rev = registry.commit_index();
    registry_app(
        &scratch,
        &registry.index.url(),
        Some(&index_rev),
        &[("gamma", "1.1.0")],
    );
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    let recorded = fs::read_to_string(&lock).unwrap();
    registry.versions.clear();
    let (_, changed) = registry.publish("gamma", "1.1.0", &[], &value(12));
    let index_rev = registry.commit_index();
    registry_app(
        &scratch,
        &registry.index.url(),
        Some(&index_rev),
        &[("gamma", "1.1.0")],
    );
    assert_error(
        &scratch.tsuzuri(&["fetch", app]),
        "E2007",
        &format!(
            "registry package 'gamma' 1.1.0 has sha256 {changed} in the registry index but Tsuzuri.lock records {sha256}; remove its entry only if you trust the new content"
        ),
    );
    assert_eq!(fs::read_to_string(&lock).unwrap(), recorded);
}

#[test]
fn publish_prints_index_entries() {
    let scratch = Scratch::new("publish");
    let mut registry = RegistryFixture::new(&scratch);
    registry.publish("delta", "1.0.0", &[], &value(1));
    let index_rev = registry.commit_index();
    let index = registry.index.url();
    // The package's working copy and the commit it publishes.
    let manifest = format!(
        "[package]\nname = \"gamma\"\nversion = \"1.2.0\"\n\n[dependencies]\ndelta = {{ version = \"1.0.0\" }}\n\n[registry]\nindex = \"{index}\"\nrev = \"{index_rev}\"\n"
    );
    let source = "def value :: i64\nfn value = Delta::Value.value() + 1\n";
    let deep = "def deep :: i64\nfn deep = 2\n";
    scratch.write("gamma/Tsuzuri.toml", &manifest);
    scratch.write("gamma/Value.tz", source);
    scratch.write("gamma/Sub/Deep.tz", deep);
    scratch.write("gamma/README.md", "not part of the package\n");
    let repository = scratch.repository("gamma");
    let rev = repository.commit(&[
        ("Tsuzuri.toml", manifest.as_bytes()),
        ("Value.tz", source.as_bytes()),
        ("Sub/Deep.tz", deep.as_bytes()),
    ]);
    let url = repository.url();
    let package = scratch.path("gamma");
    let package = package.to_str().unwrap();
    assert_success(&scratch.tsuzuri(&["fetch", package]));
    let output = scratch.tsuzuri(&["publish", package, "--git", &url, "--rev", &rev]);
    assert_success(&output);
    let sha256 = sha256_of(&[
        ("Tsuzuri.toml", &manifest),
        ("Value.tz", source),
        ("Sub/Deep.tz", deep),
    ]);
    let entry = format!(
        "{{\n  \"version\": \"1.2.0\",\n  \"git\": \"{url}\",\n  \"rev\": \"{rev}\",\n  \"sha256\": \"{sha256}\",\n  \"dependencies\": {{\n    \"delta\": \"1.0.0\"\n  }}\n}}\n"
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), entry);
    assert!(
        output.stderr.is_empty(),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // The printed entry is what the index lists, so an app can resolve it.
    registry
        .versions
        .insert("gamma".to_owned(), vec![entry.trim_end().to_owned()]);
    let index_rev = registry.commit_index();
    registry_app(&scratch, &index, Some(&index_rev), &[("gamma", "1.2.0")]);
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (Gamma::Value.value() + Gamma::Sub::Deep.deep()) as i32\n",
    );
    let app = scratch.path("app");
    assert_success(&scratch.tsuzuri(&["fetch", app.to_str().unwrap()]));
    assert_success(&scratch.tsuzuri(&["check", app.to_str().unwrap()]));
    // A working copy that differs from the commit is not published.
    scratch.write(
        "gamma/Value.tz",
        "def value :: i64\nfn value = Delta::Value.value() + 2\n",
    );
    assert_error(
        &scratch.tsuzuri(&["publish", package, "--git", &url, "--rev", &rev]),
        "E2007",
        &format!("does not match {url} at {rev}"),
    );
    scratch.write("gamma/Value.tz", source);
    // A package that does not check is not published.
    scratch.write("gamma/Broken.tz", "def broken :: i64\nfn broken = false\n");
    let output = scratch.tsuzuri(&["publish", package, "--git", &url, "--rev", &rev]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("error[E1003]"),
        "{}",
        stderr(&output)
    );
    fs::remove_file(scratch.path("gamma/Broken.tz")).unwrap();
    for (replacement, code, message) in [
        (
            manifest.replace("version = \"1.2.0\"", "version = \"1.2\""),
            "E1011",
            "a published package needs [package] version in MAJOR.MINOR.PATCH form",
        ),
        (
            manifest.replace(
                "[dependencies]\n",
                "[dependencies]\nlocal = { path = \"../local\" }\n",
            ),
            "E1011",
            "a published package can depend only on registry packages; 'local' is a path or git dependency",
        ),
        (
            format!("{manifest}\n[native]\nlibraries = [\"m\"]\n"),
            "E2000",
            "a published package cannot declare [native] link settings",
        ),
    ] {
        scratch.write(
            "local/Tsuzuri.toml",
            "[package]\nname = \"local\"\nversion = \"0.1.0\"\n",
        );
        scratch.write("local/Value.tz", &value(3));
        scratch.write("gamma/Tsuzuri.toml", &replacement);
        assert_error(
            &scratch.tsuzuri(&["publish", package, "--git", &url, "--rev", &rev]),
            code,
            message,
        );
    }
    scratch.write("gamma/Tsuzuri.toml", &manifest);
    let usage =
        "publish takes one package directory, --git URL, --rev COMMIT, and optionally --json";
    let plain = scratch.path("plain");
    fs::create_dir_all(&plain).unwrap();
    for (arguments, message) in [
        (vec!["publish", package, "--git", &url], usage),
        (vec!["publish", package, "--rev", &rev], usage),
        (vec!["publish", "--git", &url, "--rev", &rev], usage),
        (
            vec!["publish", package, package, "--git", &url, "--rev", &rev],
            usage,
        ),
        (
            vec!["publish", package, "--git", &url, "--rev", &rev, "-O3"],
            usage,
        ),
        (
            vec![
                "publish", package, "--git", &url, "--git", &url, "--rev", &rev,
            ],
            usage,
        ),
        (
            vec![
                "publish",
                package,
                "--git",
                "http://example.org/g.git",
                "--rev",
                &rev,
            ],
            GIT_URL_RULE,
        ),
        (
            vec!["publish", package, "--git", &url, "--rev", "main"],
            GIT_REV_RULE,
        ),
        (
            vec![
                "publish",
                plain.to_str().unwrap(),
                "--git",
                &url,
                "--rev",
                &rev,
            ],
            "publish requires a Tsuzuri.toml in the package directory",
        ),
    ] {
        let output = scratch.tsuzuri(&arguments);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{arguments:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains(&format!("error[E2000]: {message}")),
            "{arguments:?}: {}",
            stderr(&output)
        );
    }
}

/// M15: the bundle keys of `[macos]`. Their form is checked whenever the manifest is read, whatever the
/// output; only `--emit app` uses the values.
#[test]
fn manifest_macos_bundle_keys_parse() {
    let all = "[macos]\nmin_version = \"13.0\"\nbundle_id = \"dev.example.probe-2\"\nname = \"Probe App\"\nversion = \"1.2.3\"\nbuild = \"42\"\nicon = \"assets/Probe.icns\"\nresources = [\"assets/help\", \"assets/en.lproj\"]\nembed = [\"vendor/libfoo.dylib\", \"vendor/Bar.framework\"]\ninfo_plist = \"Extra.plist\"\ncategory = \"public.app-category.developer-tools\"\nui_element = true\n";
    let manifest = parse_manifest(&format!("{GEOMETRY}{all}"), 0).unwrap();
    let macos = manifest.macos;
    assert!(macos.min_version.is_some());
    assert_eq!(macos.bundle_id.as_deref(), Some("dev.example.probe-2"));
    assert_eq!(macos.name.as_deref(), Some("Probe App"));
    assert_eq!(macos.version.as_deref(), Some("1.2.3"));
    assert_eq!(macos.build.as_deref(), Some("42"));
    assert_eq!(macos.icon.as_deref(), Some(Path::new("assets/Probe.icns")));
    assert_eq!(
        macos.resources,
        [Path::new("assets/help"), Path::new("assets/en.lproj")]
    );
    assert_eq!(
        macos.embed,
        [
            Path::new("vendor/libfoo.dylib"),
            Path::new("vendor/Bar.framework")
        ]
    );
    assert_eq!(macos.info_plist.as_deref(), Some(Path::new("Extra.plist")));
    assert_eq!(
        macos.category.as_deref(),
        Some("public.app-category.developer-tools")
    );
    assert_eq!(macos.ui_element, Some(true));
    // A key that is left out stays unset: nothing comes from `[package]`.
    let only = parse_manifest(
        &format!("{GEOMETRY}[macos]\nui_element = false\nresources = []\n"),
        0,
    )
    .unwrap()
    .macos;
    assert_eq!(only.ui_element, Some(false));
    assert_eq!(
        (only.name, only.version, only.bundle_id),
        (None, None, None)
    );
    assert!(only.resources.is_empty());
    for good in [
        "bundle_id = \"a\"",
        "bundle_id = \"A-1.b-2.C3\"",
        "version = \"7\"",
        "version = \"1.0\"",
        "build = \"0.0.2147483647\"",
        "icon = \"Probe.ICNS\"",
        "category = \"public.app-category.role-playing-games\"",
    ] {
        parse_manifest(&format!("{GEOMETRY}[macos]\n{good}\n"), 0)
            .unwrap_or_else(|error| panic!("{good}: {}", error.message));
    }

    const BUNDLE_ID: &str = "bundle_id must be a reverse-DNS name of letters, digits, '-' and '.', such as \"dev.example.app\"";
    const NAME: &str = "name must be nonempty and must not contain '/' or control characters";
    const VERSION: &str =
        "version must be one to three integers separated by '.', such as \"1.2.3\"";
    const BUILD: &str = "build must be one to three integers separated by '.', such as \"1.2.3\"";
    const ICON: &str = "icon must be a relative path to an .icns file";
    const PATHS: &str = "macos paths must be nonempty relative paths";
    const CATEGORY: &str = "category must start with \"public.app-category.\", such as \"public.app-category.developer-tools\"";
    const ARRAY: &str = "resources and embed must be arrays of relative paths on one line, such as [\"assets/help\"]";
    for (text, message) in [
        ("bundle_id = \"\"", BUNDLE_ID),
        ("bundle_id = \".dev.example\"", BUNDLE_ID),
        ("bundle_id = \"dev.example.\"", BUNDLE_ID),
        ("bundle_id = \"dev..example\"", BUNDLE_ID),
        ("bundle_id = \"dev.example_app\"", BUNDLE_ID),
        ("bundle_id = \"dev.exämple\"", BUNDLE_ID),
        ("name = \"\"", NAME),
        ("name = \"a/b\"", NAME),
        ("name = \"a\\tb\"", NAME),
        ("version = \"\"", VERSION),
        ("version = \"1.2.3.4\"", VERSION),
        ("version = \"1..2\"", VERSION),
        ("version = \"1.2b\"", VERSION),
        ("version = \"-1\"", VERSION),
        ("version = \"2147483648\"", VERSION),
        ("build = \"v1\"", BUILD),
        ("icon = \"assets/Probe.png\"", ICON),
        ("icon = \"/abs/Probe.icns\"", ICON),
        ("icon = \"\"", ICON),
        ("resources = [\"\"]", PATHS),
        ("resources = [\"/etc\"]", PATHS),
        ("resources = [\"assets/..\"]", PATHS),
        ("embed = [\"/usr/lib/libz.dylib\"]", PATHS),
        ("info_plist = \"\"", PATHS),
        ("info_plist = \"/Extra.plist\"", PATHS),
        ("resources = \"assets\"", ARRAY),
        ("embed = [\"a\" \"b\"]", ARRAY),
        ("category = \"developer-tools\"", CATEGORY),
        ("category = \"public.app-category.\"", CATEGORY),
        ("category = \"public.app-category.Games\"", CATEGORY),
        ("ui_element = \"true\"", "ui_element must be true or false"),
        ("ui_element = 1", "ui_element must be true or false"),
        (
            "icon = \"a/Probe.icns\"\nresources = [\"b/Probe.icns\"]",
            "resources and icon must not repeat the file name 'Probe.icns'",
        ),
        (
            "resources = [\"a/help\", \"b/HELP\"]",
            "resources and icon must not repeat the file name 'HELP'",
        ),
        (
            "embed = [\"a/libx.dylib\", \"b/libx.dylib\"]",
            "embed must not repeat the file name 'libx.dylib'",
        ),
    ] {
        let error = parse_manifest(&format!("{GEOMETRY}[macos]\n{text}\n"), 3).unwrap_err();
        assert_eq!(error.code, "E0002", "{text}: {}", error.message);
        assert_eq!(error.kind, Some("invalid_macos_setting"), "{text}");
        assert_eq!(error.message, message, "{text}");
        assert_eq!(error.span.source, Some(3), "{text}");
    }
    // The same name may be a resource and an embedded library: they go to different directories.
    parse_manifest(
        &format!("{GEOMETRY}[macos]\nresources = [\"a/x\"]\nembed = [\"b/x\"]\n"),
        0,
    )
    .unwrap();
    for (text, kind, message) in [
        (
            "identifier = \"dev.example\"",
            "unknown_manifest_key",
            "unknown macos key; expected min_version, bundle_id, name, version, build, icon, resources, embed, info_plist, category, ui_element, sign_identity, entitlements, hardened_runtime, or timestamp",
        ),
        (
            "name = \"A\"\nname = \"B\"",
            "duplicate_manifest_key",
            "macos keys must occur at most once",
        ),
        (
            "embed = []\nembed = []",
            "duplicate_manifest_key",
            "macos keys must occur at most once",
        ),
        (
            "ui_element = true\nui_element = true",
            "duplicate_manifest_key",
            "macos keys must occur at most once",
        ),
    ] {
        let error = parse_manifest(&format!("{GEOMETRY}[macos]\n{text}\n"), 0).unwrap_err();
        assert_eq!(error.code, "E0002", "{text}: {}", error.message);
        assert_eq!(error.kind, Some(kind), "{text}");
        assert_eq!(error.message, message, "{text}");
    }

    // Only the root package's section is read.
    let scratch = Scratch::new("macos-bundle-keys");
    scratch.write(
        "app/Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\ndep = { path = \"../dep\" }\n[macos]\nbundle_id = \"dev.example.app\"\n",
    );
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> Dep::Lib.val ()\n",
    );
    scratch.write(
        "dep/Tsuzuri.toml",
        "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n[macos]\nbundle_id = \"dev.example.dep\"\nname = \"Dep\"\n",
    );
    scratch.write("dep/Lib.tz", "def val :: unit -> i32 = \\() -> 0i32\n");
    let project = tsuzuri::driver::Project::load(&scratch.path("app")).expect("project loads");
    assert_eq!(project.macos.bundle_id.as_deref(), Some("dev.example.app"));
    assert_eq!(project.macos.name, None);
}

// ---- E28: `.tzlib`, a package as one file -------------------------------------------------------

/// A library with a record, a union, a generic function, a type class (`.tt`) and its instance,
/// a builder (`.tc`), a `const def`, a deprecated function, and a use of `IO` (capability
/// `stdio`).
const TZLIB_LIBRARY: &[(&str, &str)] = &[
    (
        "Tsuzuri.toml",
        "[package]\nname = \"geometry-core\"\nversion = \"0.2.0\"\n",
    ),
    (
        "Traits.tt",
        "class Sized<'a> {\n    def size :: ref 'a -> i64\n}\n",
    ),
    (
        "Choice.tc",
        "record Result { valid: bool, value: i64 }\n\ndef Return :: own i64 -> Result\nfn Return value = Result { valid: true, value: value }\n\ndef Bind :: own Result -> own (i64 -> Result) -> Result\nfn Bind result next =\n    if result.valid { next result.value } else { result }\n",
    ),
    (
        "Shapes/Area.tz",
        "/// A point on the plane.\nrecord Point { x: i64, y: i64 }\n\n/// A shape.\nunion Shape =\n    | Square of i64\n    | Empty\n\ninstance Traits.Sized<Point> {\n    fn size point = point.x + point.y\n}\n\ndef twice :: own 'a -> 'a\nfn twice value = value + value\n\ndef area :: ref Shape -> i64\nfn area shape =\n    match shape with\n    | Square side -> side * side\n    | Empty -> 0\n\nconst def scale :: i64 -> i64\nfn scale value = value * 3\n\nconst Scaled: i64 = scale(7)\n\n/// The old area.\n/// @deprecated use area\ndef old_area :: i64 -> i64\nfn old_area side = side * side\n\ndef half :: own i64 -> Choice.Result\nfn half value = Choice {\n    let! checked = Choice.Result { valid: value % 2 == 0, value: value }\n    return checked / 2\n}\n\ndef say :: own string -> IO<unit> = \\text -> IO.puts text\n",
    ),
];

/// Uses every declaration of [`TZLIB_LIBRARY`]: 3 + 4 (the instance), 5 * 5 (the union), 10 + 10
/// (the generic function), 7 * 3 (the constant), 8 / 2 (the builder), and 2 * 2 (the deprecated
/// function, at line 10 and column 38).
const TZLIB_APP: &str = "export def answer :: i64\nfn answer = {\n    let point = GeometryCore::Shapes::Area.Point { x: 3, y: 4 };\n    let shape = GeometryCore::Shapes::Area.Square 5;\n    GeometryCore::Traits.Sized.size (ref point)\n        + GeometryCore::Shapes::Area.area (ref shape)\n        + GeometryCore::Shapes::Area.twice 10\n        + GeometryCore::Shapes::Area.Scaled\n        + (GeometryCore::Shapes::Area.half 8).value\n        + GeometryCore::Shapes::Area.old_area 2\n}\n\nanswer()\n";
const TZLIB_ANSWER: &str = "81\n";

fn write_files(scratch: &Scratch, directory: &str, files: &[(&str, &str)]) {
    for (path, text) in files {
        scratch.write(&format!("{directory}/{path}"), text);
    }
}

/// The `.tzlib` of `files` by the layout of `docs/language.md`, written here from the layout
/// alone: the header, the table of contents in byte order of the paths, the files, and the
/// SHA-256 of all of that. `content` replaces the content hash of the header.
fn reference_tzlib(files: &[(&str, &str)], content: Option<[u8; 32]>) -> Vec<u8> {
    let files: BTreeMap<String, &[u8]> = files
        .iter()
        .map(|(path, text)| ((*path).to_owned(), text.as_bytes()))
        .collect();
    let mut bytes = b"TZLIB\0\0\x01".to_vec();
    bytes.extend_from_slice(&1u32.to_le_bytes());
    let hex = content_sha256(&files);
    let digest: Vec<u8> = (0..32)
        .map(|index| u8::from_str_radix(&hex[2 * index..2 * index + 2], 16).unwrap())
        .collect();
    bytes.extend_from_slice(content.as_ref().map_or(&digest[..], |content| &content[..]));
    bytes.extend_from_slice(&(files.len() as u32).to_le_bytes());
    let mut offset = 0u64;
    for (path, text) in &files {
        bytes.extend_from_slice(&(path.len() as u32).to_le_bytes());
        bytes.extend_from_slice(path.as_bytes());
        bytes.extend_from_slice(&offset.to_le_bytes());
        bytes.extend_from_slice(&(text.len() as u64).to_le_bytes());
        offset += text.len() as u64;
    }
    for text in files.values() {
        bytes.extend_from_slice(text);
    }
    let mut hash = tsuzuri::cache::Sha256::new();
    hash.update(&bytes);
    bytes.extend_from_slice(&hash.finalize());
    bytes
}

/// The diagnostic kinds of `--json` output, in order.
fn kinds(output: &Output) -> Vec<String> {
    stderr(output)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|value| value["kind"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn tzlib_emit_writes_the_same_bytes_for_lf_and_crlf_sources() {
    let scratch = Scratch::new("tzlib-emit");
    // The fixture of `content_sha256_matches_independent_reference`; Python's hashlib and struct
    // over the layout give a file of 222 bytes with this SHA-256.
    write_files(
        &scratch,
        "reference",
        &[("Tsuzuri.toml", GEOMETRY), ("Point.tz", POINT)],
    );
    assert_success(&scratch.here(&["build", "reference", "--emit", "tzlib"]));
    // Without -o the file is named after the package and stays in its directory.
    let reference = fs::read(scratch.path("reference/geometry-core.tzlib")).unwrap();
    assert_eq!(reference.len(), 222);
    let mut hash = tsuzuri::cache::Sha256::new();
    hash.update(&reference);
    assert_eq!(
        hash.hex(),
        "b01b3421b834cfcaa988e382d8ef8a0f46aa038379d663e77ffbd24f69ab56cb"
    );

    // A library without Main.tz, with files that are no part of the package.
    write_files(&scratch, "lf", TZLIB_LIBRARY);
    let crlf: Vec<(&str, String)> = TZLIB_LIBRARY
        .iter()
        .map(|(path, text)| (*path, text.replace('\n', "\r\n")))
        .collect();
    for (path, text) in &crlf {
        scratch.write(&format!("crlf/{path}"), text);
    }
    for (path, text) in [
        ("README.md", "# Geometry\n"),
        ("Tsuzuri.lock", "{\"format\": 1, \"packages\": []}\n"),
        (".hidden/Secret.tz", "def secret :: i64\nfn secret = 1\n"),
        ("Shapes/.Draft.tz", "def draft :: i64\nfn draft = 1\n"),
        ("notes/todo.txt", "later\n"),
    ] {
        scratch.write(&format!("lf/{path}"), text);
    }
    let lf = scratch.path("lf.tzlib");
    let crlf = scratch.path("crlf.tzlib");
    assert_success(&scratch.here(&["build", "lf", "--emit", "tzlib", "-o", lf.to_str().unwrap()]));
    assert_success(&scratch.here(&[
        "build",
        "crlf",
        "--emit",
        "tzlib",
        "-o",
        crlf.to_str().unwrap(),
    ]));
    let bytes = fs::read(&lf).unwrap();
    assert_eq!(bytes, reference_tzlib(TZLIB_LIBRARY, None));
    assert_eq!(fs::read(&crlf).unwrap(), bytes);
    let archive = tsuzuri::tzlib::Archive::decode(&bytes, Default::default()).unwrap();
    assert_eq!(archive.content_sha256, sha256_of(TZLIB_LIBRARY));
    assert_eq!(
        archive.files.keys().map(String::as_str).collect::<Vec<_>>(),
        ["Choice.tc", "Shapes/Area.tz", "Traits.tt", "Tsuzuri.toml"]
    );
    // A file names the package of its directory, and a `.tzlib` in the directory is no part of
    // the next one.
    assert_success(&scratch.here(&["build", "lf/Traits.tt", "--emit", "tzlib"]));
    assert_eq!(
        fs::read(scratch.path("lf/geometry-core.tzlib")).unwrap(),
        bytes
    );
    assert_success(&scratch.here(&["build", "lf", "--emit", "tzlib"]));
    assert_eq!(
        fs::read(scratch.path("lf/geometry-core.tzlib")).unwrap(),
        bytes
    );
}

#[test]
fn tzlib_emit_refuses_packages_that_do_not_check_or_do_not_travel() {
    let scratch = Scratch::new("tzlib-refuse");
    let package = |name: &str, manifest: &str, source: &str| {
        scratch.write(
            &format!("{name}/Tsuzuri.toml"),
            &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n{manifest}"),
        );
        scratch.write(&format!("{name}/One.tz"), source);
    };
    let one = "def one :: i64\nfn one = 1\n";
    let written = |name: &str| scratch.path(&format!("{name}/{name}.tzlib")).exists();

    package("wrong", "", "def one :: i64\nfn one = \"one\"\n");
    assert_error(
        &scratch.here(&["build", "wrong", "--emit", "tzlib"]),
        "E1003",
        "expected i64, found string",
    );
    assert!(!written("wrong"));

    package("native", "\n[native]\nlibraries = [\"m\"]\n", one);
    let output = scratch.here(&["build", "native", "--emit", "tzlib", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(kinds(&output), ["native_link_setting_not_allowed"]);
    let output = scratch.here(&["build", "native", "--emit", "tzlib"]);
    assert_error(
        &output,
        "E2000",
        "a .tzlib package cannot declare [native] link settings; move them to the application manifest",
    );
    assert!(
        stderr(&output).contains(&format!(
            "{}:5:1: error[E2000]",
            native("native/Tsuzuri.toml")
        )),
        "{}",
        stderr(&output)
    );
    assert!(!written("native"));

    // A package directory is not where the `.tzlib` goes; a `.tzlib` next to the manifest is.
    package("inner", "", one);
    package(
        "directory",
        "\n[dependencies]\ninner = { path = \"../inner\" }\n",
        "def one :: i64\nfn one = Inner::One.one()\n",
    );
    let output = scratch.here(&["build", "directory", "--emit", "tzlib", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(kinds(&output), ["dependency_kind_not_allowed"]);
    let output = scratch.here(&["build", "directory", "--emit", "tzlib"]);
    assert_error(
        &output,
        "E1011",
        "a .tzlib package cannot declare directory path dependencies",
    );
    assert!(
        stderr(&output).contains(&format!(
            "{}:6:1: error[E1011]",
            native("directory/Tsuzuri.toml")
        )),
        "{}",
        stderr(&output)
    );
    assert!(!written("directory"));
    // Nor is a git commit, also when it is fetched and locked.
    let url = "https://example.org/geometry-core.git";
    let sha256 = offline_project(
        &scratch,
        url,
        &[("Tsuzuri.toml", GEOMETRY), ("Point.tz", POINT)],
    );
    scratch.write(
        "app/Tsuzuri.lock",
        &lock_text(&[("geometry-core", url, REV, &sha256)]),
    );
    assert_success(&scratch.here(&["check", "app"]));
    assert_error(
        &scratch.here(&["build", "app", "--emit", "tzlib"]),
        "E1011",
        "a .tzlib package cannot declare git dependencies; use a version requirement or the path of a .tzlib",
    );
    assert!(!written("app"));
    assert_success(&scratch.here(&["build", "inner", "--emit", "tzlib"]));
    package(
        "outer",
        "\n[dependencies]\ninner = { path = \"inner.tzlib\" }\n",
        "def one :: i64\nfn one = Inner::One.one()\n",
    );
    fs::copy(
        scratch.path("inner/inner.tzlib"),
        scratch.path("outer/inner.tzlib"),
    )
    .unwrap();
    assert_success(&scratch.here(&["build", "outer", "--emit", "tzlib"]));
    // Only the package's own files: the dependency stays an entry of its manifest.
    let archive = tsuzuri::tzlib::Archive::decode(
        &fs::read(scratch.path("outer/outer.tzlib")).unwrap(),
        Default::default(),
    )
    .unwrap();
    assert_eq!(
        archive.files.keys().map(String::as_str).collect::<Vec<_>>(),
        ["One.tz", "Tsuzuri.toml"]
    );
    assert!(archive.files["Tsuzuri.toml"].contains("inner = { path = \"inner.tzlib\" }"));

    // Without a manifest there is no package.
    scratch.write("loose/One.tz", one);
    for input in ["loose", "loose/One.tz"] {
        let output = scratch.here(&["build", input, "--emit", "tzlib", "--json"]);
        assert_eq!(output.status.code(), Some(1), "{input}");
        assert_eq!(kinds(&output), ["project_manifest_missing"], "{input}");
    }

    // A warning stops it under --deny-warnings only.
    package(
        "unused",
        "",
        "def two :: i64\nfn two = {\n    let unused = 1;\n    2\n}\n",
    );
    let output = scratch.here(&["build", "unused", "--emit", "tzlib", "--deny-warnings"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("warning[W1001]"),
        "{}",
        stderr(&output)
    );
    assert!(!written("unused"));
    let output = scratch.here(&["build", "unused", "--emit", "tzlib"]);
    assert_success(&output);
    assert!(
        stderr(&output).contains("warning[W1001]"),
        "{}",
        stderr(&output)
    );
    assert!(written("unused"));

    // The output is a `.tzlib`, and never replaces a directory.
    package("plain", "", one);
    let output = scratch.here(&[
        "build",
        "plain",
        "--emit",
        "tzlib",
        "-o",
        "plain.zip",
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(kinds(&output), ["output_extension_invalid"]);
    fs::create_dir(scratch.path("taken.tzlib")).unwrap();
    let taken = scratch.path("taken.tzlib");
    assert_error(
        &scratch.here(&[
            "build",
            "plain",
            "--emit",
            "tzlib",
            "-o",
            taken.to_str().unwrap(),
        ]),
        "E2003",
        "the output must not be a symlink, directory, or special file",
    );
    assert!(taken.is_dir());
}

#[test]
fn tzlib_dependency_builds_as_the_package_directory_does() {
    let scratch = Scratch::new("tzlib-dependency");
    write_files(&scratch, "geometry", TZLIB_LIBRARY);
    let archive = scratch.path("tzlib/app/vendor/geometry-core-0.2.0.tzlib");
    fs::create_dir_all(archive.parent().unwrap()).unwrap();
    assert_success(&scratch.here(&[
        "build",
        "geometry",
        "--emit",
        "tzlib",
        "-o",
        archive.to_str().unwrap(),
    ]));
    let manifest = |dependency: &str| {
        format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\ngeometry-core = {dependency}\n"
        )
    };
    scratch.write(
        "directory/app/Tsuzuri.toml",
        &manifest("{ path = \"../../geometry\" }"),
    );
    scratch.write(
        "tzlib/app/Tsuzuri.toml",
        &manifest("{ path = \"vendor/geometry-core-0.2.0.tzlib\" }"),
    );
    for kind in ["directory", "tzlib"] {
        scratch.write(&format!("{kind}/app/Main.tz"), TZLIB_APP);
    }
    // What a command prints, with `APP` for the directory of the application.
    let shown = |kind: &str, output: &Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            stderr(output)
        )
        .replace(&native(&format!("{kind}/app")), "APP")
    };
    let ir = |kind: &str, options: &[&str], environment: &[(&str, &Path)]| {
        let output = scratch.path(&format!("{kind}.ll"));
        let app = format!("{kind}/app");
        let mut arguments = vec!["build", app.as_str(), "--emit", "llvm"];
        arguments.extend_from_slice(options);
        arguments.extend_from_slice(&["-o", output.to_str().unwrap()]);
        assert_success(&scratch.here_with(&arguments, environment));
        fs::read(output).unwrap()
    };

    // The same warning at the same place, and the same IR, for every target and level.
    let directory = scratch.here(&["check", "directory/app"]);
    let tzlib = scratch.here(&["check", "tzlib/app"]);
    assert_success(&tzlib);
    assert!(
        shown("tzlib", &tzlib).contains(&format!(
            "{}:10:38: warning[W1005]: 'GeometryCore::Shapes::Area.old_area' is deprecated: use area",
            native("APP/Main.tz")
        )),
        "{}",
        shown("tzlib", &tzlib)
    );
    assert_eq!(shown("tzlib", &tzlib), shown("directory", &directory));
    for options in [
        &["-O0"][..],
        &["-O3"],
        &["--target", "wasm32", "-O0"],
        &["--target", "wasm32", "-O3"],
    ] {
        assert_eq!(
            ir("tzlib", options, &[]),
            ir("directory", options, &[]),
            "{options:?}"
        );
    }
    let run = scratch.here(&["run", "tzlib/app"]);
    assert_success(&run);
    assert_eq!(String::from_utf8_lossy(&run.stdout), TZLIB_ANSWER);

    // The verified files are in the package store under their content hash, for the tools that
    // open them. A changed entry is replaced by the files of the `.tzlib`.
    let stored = scratch
        .cache()
        .join("packages/tzlib")
        .join(sha256_of(TZLIB_LIBRARY));
    for (path, text) in TZLIB_LIBRARY {
        assert_eq!(fs::read_to_string(stored.join(path)).unwrap(), *text);
    }
    let expected = ir("directory", &["-O0"], &[]);
    fs::write(
        stored.join("Shapes/Area.tz"),
        "def twice :: own 'a -> 'a\nfn twice value = value\n",
    )
    .unwrap();
    assert_eq!(ir("tzlib", &["-O0"], &[]), expected);
    assert_eq!(
        fs::read_to_string(stored.join("Shapes/Area.tz")).unwrap(),
        TZLIB_LIBRARY[3].1
    );

    // Without a cache root the `.tzlib` is read in memory: check, build (also over its own
    // output) and run work, and the IR is the same.
    let none: &[(&str, &Path)] = &[("TSUZURI_CACHE_DIR", Path::new(""))];
    assert_success(&scratch.here_with(&["check", "tzlib/app"], none));
    assert_eq!(ir("tzlib", &["-O0"], none), expected);
    assert_eq!(ir("tzlib", &["-O0"], none), expected);
    let run = scratch.here_with(&["run", "tzlib/app"], none);
    assert_success(&run);
    assert_eq!(String::from_utf8_lossy(&run.stdout), TZLIB_ANSWER);
    // --no-cache writes nothing below a cache root, the package store included.
    let fresh = scratch.path("fresh-cache");
    let fresh: &[(&str, &Path)] = &[("TSUZURI_CACHE_DIR", &fresh)];
    assert_eq!(ir("tzlib", &["-O0", "--no-cache"], fresh), expected);
    assert!(!scratch.path("fresh-cache").exists());
    // `watch` loads the project for its snapshots under the same rule.
    let mut watch = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args([
            "watch",
            "build",
            "tzlib/app",
            "--emit",
            "llvm",
            "-O0",
            "--no-cache",
            "-o",
        ])
        .arg(scratch.path("watched.ll"))
        .current_dir(&scratch.0)
        .env("TSUZURI_CACHE_DIR", scratch.path("fresh-cache"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let status = std::io::BufRead::lines(std::io::BufReader::new(watch.stderr.take().unwrap()))
        .map_while(Result::ok)
        .find(|line| line.starts_with("watch: run 1 finished"));
    watch.kill().unwrap();
    watch.wait().unwrap();
    assert_eq!(
        status.as_deref(),
        Some("watch: run 1 finished with exit code 0")
    );
    assert_eq!(fs::read(scratch.path("watched.ll")).unwrap(), expected);
    assert!(!scratch.path("fresh-cache").exists());

    // E15: the entry of the dependency grants its capabilities, whatever the form of the path.
    let policy = |grant: &str| {
        for (kind, path) in [
            ("directory", "../../geometry"),
            ("tzlib", "vendor/geometry-core-0.2.0.tzlib"),
        ] {
            scratch.write(
                &format!("{kind}/app/Tsuzuri.toml"),
                &format!(
                    "{}\n[capabilities]\nallow = [\"stdio\"]\n",
                    manifest(&format!("{{ path = \"{path}\"{grant} }}"))
                ),
            );
        }
    };
    policy("");
    let denied = "package 'geometry-core' may not use capability 'stdio' ('IO.puts'); grant it with capabilities = [\"stdio\"] in the entry of 'geometry-core' in 'app'";
    for kind in ["directory", "tzlib"] {
        let app = format!("{kind}/app");
        assert_error(&scratch.here(&["check", &app]), "E1036", denied);
        assert_error(&scratch.here_with(&["check", &app], none), "E1036", denied);
    }
    policy(", capabilities = [\"stdio\"]");
    let directory = scratch.here(&["audit", "directory/app"]);
    let tzlib = scratch.here(&["audit", "tzlib/app"]);
    assert_success(&tzlib);
    assert!(
        shown("tzlib", &tzlib).contains("package geometry-core 0.2.0 (dependency)"),
        "{}",
        shown("tzlib", &tzlib)
    );
    assert_eq!(shown("tzlib", &tzlib), shown("directory", &directory));
}

#[test]
fn tzlib_dependencies_are_verified_and_follow_the_package_rules() {
    let scratch = Scratch::new("tzlib-verify");
    let one = ("One.tz", "def one :: i64\nfn one = 1\n");
    let manifest = |name: &str, rest: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n{rest}")
    };
    scratch.write(
        "app/Tsuzuri.toml",
        &manifest(
            "app",
            "\n[dependencies]\nnumbers = { path = \"vendor/numbers.tzlib\" }\n",
        ),
    );
    scratch.write(
        "app/Main.tz",
        "export def answer :: i64\nfn answer = Numbers::One.one() + 41\n\nanswer()\n",
    );
    let archive = scratch.path("app/vendor/numbers.tzlib");
    fs::create_dir_all(archive.parent().unwrap()).unwrap();
    let numbers = manifest("numbers", "");
    let good = reference_tzlib(&[("Tsuzuri.toml", &numbers), one], None);
    // Every failure is reported at the entry that names the file, in both ways of reading it.
    let refuses = |code: &str, kind: &str, message: &str| {
        for environment in [&[][..], &[("TSUZURI_CACHE_DIR", Path::new(""))]] {
            let output = scratch.here_with(&["check", "app"], environment);
            assert_error(&output, code, message);
            assert!(
                stderr(&output).contains(&format!(
                    "{}:6:1: error[{code}]",
                    native("app/Tsuzuri.toml")
                )),
                "{}",
                stderr(&output)
            );
            let output = scratch.here_with(&["check", "app", "--json"], environment);
            assert_eq!(kinds(&output), [kind], "{message}");
        }
    };
    let refused = |bytes: &[u8], code: &str, kind: &str, message: &str| {
        fs::write(&archive, bytes).unwrap();
        refuses(code, kind, message);
    };
    fs::write(&archive, &good).unwrap();
    let run = scratch.here(&["run", "app"]);
    assert_success(&run);
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42\n");

    // A changed byte in the magic, the version, the table, the payload, and the hash.
    let flipped = |index: usize| {
        let mut bytes = good.clone();
        bytes[index] ^= 0x40;
        bytes
    };
    refused(
        &flipped(0),
        "E2007",
        "tzlib_invalid",
        "does not start with the .tzlib magic",
    );
    refused(
        &flipped(8),
        "E2007",
        "tzlib_invalid",
        "format version 65 is not supported",
    );
    for index in [12, 44, 52, good.len() - 40, good.len() - 1] {
        refused(
            &flipped(index),
            "E2007",
            "tzlib_checksum_mismatch",
            "does not match its archive SHA-256",
        );
    }
    refused(
        &good[..40],
        "E2007",
        "tzlib_invalid",
        "shorter than its header",
    );
    refused(b"", "E2007", "tzlib_invalid", "shorter than its header");
    // Behind a valid archive hash: the content hash, a path that leaves the package, a file that
    // is no source, and a manifest that does not parse.
    refused(
        &reference_tzlib(&[("Tsuzuri.toml", &numbers), one], Some([7; 32])),
        "E2007",
        "tzlib_checksum_mismatch",
        "does not match its content SHA-256",
    );
    refused(
        &reference_tzlib(&[("Tsuzuri.toml", &numbers), ("../One.tz", one.1)], None),
        "E2007",
        "tzlib_invalid",
        "'../One.tz' is not the path of a .tz, .tt, or .tc module",
    );
    refused(
        &reference_tzlib(
            &[("Tsuzuri.toml", &numbers), one, ("run.sh", "exit 1\n")],
            None,
        ),
        "E2007",
        "tzlib_invalid",
        "'run.sh' is not the path of a .tz, .tt, or .tc module",
    );
    refused(
        &reference_tzlib(&[("Tsuzuri.toml", "[package]\n"), one], None),
        "E2007",
        "tzlib_invalid",
        "Tsuzuri.toml is not a valid manifest",
    );
    // A source at a path that no module has is refused here, before anything is unpacked.
    let lowercase = [("Tsuzuri.toml", numbers.as_str()), one, ("two.tz", one.1)];
    refused(
        &reference_tzlib(&lowercase, None),
        "E2007",
        "tzlib_invalid",
        "'two.tz' is not the path of a .tz, .tt, or .tc module",
    );
    assert!(
        !scratch
            .cache()
            .join("packages/tzlib")
            .join(sha256_of(&lowercase))
            .exists()
    );
    // A dependency path that Windows would read as two parts and the other hosts as one name.
    refused(
        &reference_tzlib(
            &[
                (
                    "Tsuzuri.toml",
                    &manifest(
                        "numbers",
                        "\n[dependencies]\nplain = { path = \"sub\\\\plain.tzlib\" }\n",
                    ),
                ),
                one,
            ],
            None,
        ),
        "E2007",
        "tzlib_invalid",
        "the path of dependency 'plain' in Tsuzuri.toml has '\\' or ':'",
    );
    // More than 64 MiB is not read.
    fs::write(&archive, &good).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&archive)
        .unwrap()
        .set_len((64 << 20) + 1)
        .unwrap();
    refuses("E1017", "tzlib_too_large", "at most 67108864 bytes");

    // What the manifest of a `.tzlib` may not declare, and the name it must have.
    refused(
        &reference_tzlib(
            &[
                (
                    "Tsuzuri.toml",
                    &manifest("numbers", "\n[native]\nlibraries = [\"m\"]\n"),
                ),
                one,
            ],
            None,
        ),
        "E2000",
        "native_link_setting_not_allowed",
        "a .tzlib package cannot declare [native] link settings",
    );
    // A package directory, whether it is there or not (nothing outside the project is looked
    // up for a path that names no `.tzlib`), and a directory with the name of a `.tzlib`.
    scratch.write("plain/Tsuzuri.toml", &manifest("plain", ""));
    scratch.write("plain/One.tz", one.1);
    scratch.write(
        "app/vendor/plain.tzlib/Tsuzuri.toml",
        &manifest("plain", ""),
    );
    scratch.write("app/vendor/plain.tzlib/One.tz", one.1);
    for path in [
        "../../plain",
        "../../missing",
        "../../../../../../../../etc",
        "plain.tzlib",
    ] {
        refused(
            &reference_tzlib(
                &[
                    (
                        "Tsuzuri.toml",
                        &manifest(
                            "numbers",
                            &format!("\n[dependencies]\nplain = {{ path = \"{path}\" }}\n"),
                        ),
                    ),
                    one,
                ],
                None,
            ),
            "E1011",
            "dependency_kind_not_allowed",
            "a .tzlib package cannot declare directory path dependencies",
        );
    }
    fs::remove_dir_all(scratch.path("app/vendor/plain.tzlib")).unwrap();
    refused(
        &reference_tzlib(
            &[
                (
                    "Tsuzuri.toml",
                    &manifest(
                        "numbers",
                        &format!(
                            "\n[dependencies]\n{}",
                            git_dependency("plain", "https://example.org/plain.git", REV)
                        ),
                    ),
                ),
                one,
            ],
            None,
        ),
        "E1011",
        "dependency_kind_not_allowed",
        "a .tzlib package cannot declare git dependencies; use a version requirement or the path of a .tzlib",
    );
    refused(
        &reference_tzlib(&[("Tsuzuri.toml", &manifest("digits", "")), one], None),
        "E1011",
        "dependency_name_mismatch",
        "dependency key must match the dependency package name",
    );

    // A `.tzlib` names another `.tzlib` relative to the directory that holds it.
    let plain = reference_tzlib(&[("Tsuzuri.toml", &manifest("plain", "")), one], None);
    let nested = reference_tzlib(
        &[
            (
                "Tsuzuri.toml",
                &manifest(
                    "numbers",
                    "\n[dependencies]\nplain = { path = \"plain-0.1.0.tzlib\" }\n",
                ),
            ),
            ("One.tz", "def one :: i64\nfn one = Plain::One.one()\n"),
        ],
        None,
    );
    fs::write(&archive, &nested).unwrap();
    fs::write(scratch.path("app/vendor/plain-0.1.0.tzlib"), &plain).unwrap();
    for environment in [&[][..], &[("TSUZURI_CACHE_DIR", Path::new(""))]] {
        assert_success(&scratch.here_with(&["check", "app"], environment));
    }
    let run = scratch.here(&["run", "app"]);
    assert_success(&run);
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42\n");
    // An error in the manifest of a `.tzlib` that is read in memory still shows its line.
    fs::remove_file(scratch.path("app/vendor/plain-0.1.0.tzlib")).unwrap();
    let output = scratch.here_with(&["check", "app"], &[("TSUZURI_CACHE_DIR", Path::new(""))]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains(&format!(
            "{}:6:1: error[E2001]",
            native("app/vendor/numbers.tzlib/Tsuzuri.toml")
        )) && stderr(&output).contains("6 | plain = { path = \"plain-0.1.0.tzlib\" }"),
        "{}",
        stderr(&output)
    );

    // A symbolic link is not followed.
    #[cfg(unix)]
    {
        fs::write(scratch.path("numbers.tzlib"), &good).unwrap();
        fs::remove_file(&archive).unwrap();
        std::os::unix::fs::symlink(scratch.path("numbers.tzlib"), &archive).unwrap();
        assert_error(
            &scratch.here(&["check", "app"]),
            "E1011",
            "dependency paths must traverse real directories, not symbolic links",
        );
    }
}

#[test]
fn check_doc_audit_and_api_diff_take_a_tzlib() {
    let scratch = Scratch::new("tzlib-input");
    write_files(&scratch, "v1", TZLIB_LIBRARY);
    // The next version drops the deprecated function.
    let (dropped, kept): (Vec<_>, Vec<_>) = TZLIB_LIBRARY[3]
        .1
        .split_inclusive("\n\n")
        .partition(|declaration| declaration.contains("old_area"));
    assert_eq!(dropped.len(), 1);
    for (path, text) in TZLIB_LIBRARY {
        let text = match *path {
            "Tsuzuri.toml" => text.replace("0.2.0", "0.3.0"),
            "Shapes/Area.tz" => kept.concat(),
            _ => (*text).to_owned(),
        };
        scratch.write(&format!("v2/{path}"), &text);
    }
    let v1 = scratch.path("v1.tzlib");
    let v2 = scratch.path("v2.tzlib");
    for (directory, archive) in [("v1", &v1), ("v2", &v2)] {
        assert_success(&scratch.here(&[
            "build",
            directory,
            "--emit",
            "tzlib",
            "-o",
            archive.to_str().unwrap(),
        ]));
    }
    let (v1, v2) = (v1.to_str().unwrap(), v2.to_str().unwrap());
    let none: &[(&str, &Path)] = &[("TSUZURI_CACHE_DIR", Path::new(""))];

    // check: nothing is written, neither next to the file nor in the package store.
    for environment in [&[][..], none] {
        let output = scratch.here_with(&["check", v1], environment);
        assert_success(&output);
        assert_eq!(stderr(&output), "");
        assert_success(
            &scratch.here_with(&["check", v1, "--json", "--deny-warnings"], environment),
        );
    }
    assert!(!scratch.cache().join("packages").exists());
    let entries: Vec<_> = fs::read_dir(&scratch.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !matches!(name.as_str(), "cache" | "gitconfig" | "v1" | "v2"))
        .collect();
    assert_eq!(entries.len(), 2, "{entries:?}");

    // api-diff: a `.tzlib` has the API of the directory it was made from.
    for effective in [&[][..], &["--effective"]] {
        let same = scratch.here(&[&["api-diff", "v1", v1], effective].concat());
        assert_success(&same);
        assert_eq!(
            String::from_utf8_lossy(&same.stdout),
            "summary: 0 breaking, 0 non-breaking\n"
        );
        let removed = scratch.here(&[&["api-diff", v1, v2], effective].concat());
        assert_eq!(removed.status.code(), Some(1), "{}", stderr(&removed));
        let text = String::from_utf8_lossy(&removed.stdout).into_owned();
        assert!(text.contains("old_area"), "{text}");
        assert!(
            text.ends_with("summary: 1 breaking, 0 non-breaking\n"),
            "{text}"
        );
        let directories = scratch.here(&[&["api-diff", "v1", "v2"], effective].concat());
        assert_eq!(text, String::from_utf8_lossy(&directories.stdout));
    }

    // doc: the pages of the directory.
    let pages = |input: &str, output: &str| {
        let output = scratch.path(output);
        assert_success(&scratch.here(&["doc", input, "-o", output.to_str().unwrap()]));
        let mut pages = BTreeMap::new();
        for entry in fs::read_dir(&output).unwrap() {
            let path = entry.unwrap().path();
            pages.insert(
                path.file_name().unwrap().to_str().unwrap().to_owned(),
                fs::read_to_string(&path).unwrap(),
            );
        }
        pages
    };
    let from_archive = pages(v1, "docs-tzlib");
    assert!(from_archive["Shapes.Area.md"].contains("The old area."));
    assert_eq!(from_archive, pages("v1", "docs-directory"));
    // A documentation directory that holds the `.tzlib` it documents is not replaced, which
    // would delete the file.
    let inside = scratch.path("docs-tzlib/library.tzlib");
    fs::copy(v1, &inside).unwrap();
    let directory = scratch.path("docs-tzlib");
    assert_error(
        &scratch.here(&[
            "doc",
            inside.to_str().unwrap(),
            "-o",
            directory.to_str().unwrap(),
        ]),
        "E2003",
        "documentation output must not contain project sources",
    );
    assert_eq!(fs::read(&inside).unwrap(), fs::read(v1).unwrap());

    // audit: the package itself is the root, in both ways of reading it, with one report. A site
    // is its `/`-separated path from the package root on every host (`SourceInfo::path`), as in
    // the report of a directory.
    let mut reports = Vec::new();
    for environment in [&[][..], none] {
        let output = scratch.here_with(&["audit", v1], environment);
        assert_success(&output);
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            text.starts_with("audit: geometry-core 0.2.0\n")
                && text.contains("package geometry-core 0.2.0 (root)")
                && text.contains("\n      Shapes/Area.tz:38:46  IO.puts\n"),
            "{text}"
        );
        reports.push(text);
        let output = scratch.here_with(&["audit", v1, "--json"], environment);
        assert_success(&output);
    }
    assert_eq!(reports[0], reports[1]);

    // A damaged file is refused by each of them, and the commands that make a program take none.
    let mut damaged = fs::read(v1).unwrap();
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    let bad = scratch.path("bad.tzlib");
    fs::write(&bad, &damaged).unwrap();
    let bad = bad.to_str().unwrap();
    let docs = scratch.path("docs-bad");
    for arguments in [
        &["check", bad][..],
        &["audit", bad],
        &["doc", bad, "-o", docs.to_str().unwrap()],
        &["api-diff", bad, v1],
        &["api-diff", v1, bad, "--effective"],
    ] {
        assert_error(
            &scratch.here(arguments),
            "E2007",
            "the .tzlib does not match its archive SHA-256",
        );
    }
    assert!(!docs.exists());
    for command in ["build", "run", "test", "bench"] {
        let output = scratch.here(&[command, v1]);
        assert_error(
            &output,
            "E2000",
            "a .tzlib is an input of check, doc, api-diff, audit, and publish only",
        );
    }
    #[cfg(unix)]
    {
        let link = scratch.path("link.tzlib");
        std::os::unix::fs::symlink(v1, &link).unwrap();
        assert_error(
            &scratch.here(&["check", link.to_str().unwrap()]),
            "E1011",
            "source inputs must not be symbolic links",
        );
    }
}

/// A `.tzlib` states version requirements as a package directory does: `fetch` of the
/// application resolves them with its own, and builds read the selected version.
#[test]
fn tzlib_dependency_states_registry_requirements() {
    let scratch = Scratch::new("tzlib-registry");
    let mut registry = RegistryFixture::new(&scratch);
    for (version, number) in [("1.1.0", 11), ("1.2.0", 12), ("1.3.0", 13)] {
        registry.publish("gamma", version, &[], &value(number));
    }
    let index_rev = registry.commit_index();
    let index = registry.index.url();
    // The application needs gamma 1.1.0 and the `.tzlib` 1.2.0: minimal version selection
    // takes 1.2.0, not the newest 1.3.0.
    scratch.write(
        "app/Tsuzuri.toml",
        &format!(
            "{}tiles = {{ path = \"vendor/tiles-0.1.0.tzlib\" }}\n\n[registry]\nindex = \"{index}\"\nrev = \"{index_rev}\"\n",
            app_manifest("gamma = { version = \"1.1.0\" }\n")
        ),
    );
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (Tiles::Value.value() + Gamma::Value.value()) as i32\n",
    );
    let tiles = RegistryFixture::manifest("tiles", "0.1.0", &[("gamma", "1.2.0")]);
    fs::create_dir(scratch.path("app/vendor")).unwrap();
    fs::write(
        scratch.path("app/vendor/tiles-0.1.0.tzlib"),
        reference_tzlib(
            &[
                ("Tsuzuri.toml", &tiles),
                (
                    "Value.tz",
                    "def value :: i64\nfn value = Gamma::Value.value() * 2\n",
                ),
            ],
            None,
        ),
    )
    .unwrap();
    // Before `fetch` the requirement of the `.tzlib` has no version.
    assert_error(
        &scratch.here(&["check", "app"]),
        "E2007",
        "Tsuzuri.lock is missing; run tsuzuri fetch",
    );
    assert_success(&scratch.here(&["fetch", "app"]));
    let lock = fs::read_to_string(scratch.path("app/Tsuzuri.lock")).unwrap();
    let entries = parse_lock(&lock, 0).unwrap();
    assert_eq!(
        entries.keys().collect::<Vec<_>>(),
        [&lock_key("gamma", Some("1.2.0"))]
    );
    assert_eq!(
        entries[&lock_key("gamma", Some("1.2.0"))].version,
        Some(version("1.2.0"))
    );
    for environment in [&[][..], &[("TSUZURI_CACHE_DIR", Path::new(""))]] {
        // Without a cache root there is no package store for gamma either.
        let output = scratch.here_with(&["run", "app"], environment);
        if environment.is_empty() {
            // `run` reports the exit code of `main`: 12 * 2 from the `.tzlib` and 12.
            assert_error(&output, "E2005", "program exited with code 36");
        } else {
            assert_error(&output, "E2007", "no package store is available");
        }
    }
}

/// A `.tzlib` dependency is an input of the build: no output replaces it, whether its files are
/// in the package store or not.
#[test]
fn tzlib_dependency_is_not_replaced_by_an_output() {
    let scratch = Scratch::new("tzlib-output");
    let numbers = reference_tzlib(
        &[
            (
                "Tsuzuri.toml",
                "[package]\nname = \"numbers\"\nversion = \"0.1.0\"\n",
            ),
            ("One.tz", "def one :: i64\nfn one = 1\n"),
        ],
        None,
    );
    let dependency = "\n[dependencies]\nnumbers = { path = \"vendor/numbers.tzlib\" }\n";
    scratch.write(
        "app/Tsuzuri.toml",
        &format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\n{dependency}"),
    );
    scratch.write("app/Main.tz", "Numbers::One.one() + 41\n");
    scratch.write(
        "doubles/Tsuzuri.toml",
        &format!("[package]\nname = \"doubles\"\nversion = \"0.1.0\"\n{dependency}"),
    );
    scratch.write(
        "doubles/Two.tz",
        "def two :: i64\nfn two = Numbers::One.one() + 1\n",
    );
    for package in ["app", "doubles"] {
        let archive = scratch.path(&format!("{package}/vendor/numbers.tzlib"));
        fs::create_dir_all(archive.parent().unwrap()).unwrap();
        fs::write(archive, &numbers).unwrap();
    }
    for environment in [&[][..], &[("TSUZURI_CACHE_DIR", Path::new(""))]] {
        for arguments in [
            &["build", "app", "-o", "app/vendor/numbers.tzlib"][..],
            &[
                "build",
                "app",
                "--emit",
                "llvm",
                "-o",
                "app/vendor/numbers.tzlib",
            ],
            &[
                "build",
                "doubles",
                "--emit",
                "tzlib",
                "-o",
                "doubles/vendor/numbers.tzlib",
            ],
        ] {
            assert_error(
                &scratch.here_with(arguments, environment),
                "E2003",
                "refusing to overwrite the input source",
            );
        }
        for package in ["app", "doubles"] {
            assert_eq!(
                fs::read(scratch.path(&format!("{package}/vendor/numbers.tzlib"))).unwrap(),
                numbers
            );
        }
    }
    // Nor does a command replace or remove a directory that holds the file: a knowledge graph
    // whose directory holds the `.tzlib` of a dependency is neither rebuilt nor cleaned.
    assert_success(&scratch.here(&["kg", "build", "app", "--kg-dir", "app/graph"]));
    fs::write(scratch.path("app/graph/numbers.tzlib"), &numbers).unwrap();
    scratch.write(
        "app/Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nnumbers = { path = \"graph/numbers.tzlib\" }\n",
    );
    for environment in [&[][..], &[("TSUZURI_CACHE_DIR", Path::new(""))]] {
        for arguments in [
            &["kg", "build", "app", "--kg-dir", "app/graph", "--force"][..],
            &["kg", "clean", "app", "--kg-dir", "app/graph"],
        ] {
            assert_error(
                &scratch.here_with(arguments, environment),
                "E2009",
                "holds the project's sources and cannot be a KG",
            );
            assert_eq!(
                fs::read(scratch.path("app/graph/numbers.tzlib")).unwrap(),
                numbers
            );
        }
    }
    // Another name next to it is an output like any other.
    assert_success(&scratch.here(&[
        "build",
        "doubles",
        "--emit",
        "tzlib",
        "-o",
        "doubles/vendor/doubles.tzlib",
    ]));
}

/// The `.tzlib` files of one content are one package wherever the graph names them, with the
/// package store and without, so a project loads in one mode exactly when it loads in the other.
#[test]
fn tzlib_files_of_one_content_are_one_package() {
    let scratch = Scratch::new("tzlib-identity");
    let manifest = |name: &str, rest: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n{rest}")
    };
    let one = ("One.tz", "def one :: i64\nfn one = 1\n");
    let none: &[(&str, &Path)] = &[("TSUZURI_CACHE_DIR", Path::new(""))];
    let put = |path: &str, bytes: &[u8]| {
        let path = scratch.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    };

    // The application names one copy of `numbers`, and `doubles` names the copy beside itself.
    let numbers = reference_tzlib(&[("Tsuzuri.toml", &manifest("numbers", "")), one], None);
    let doubles = reference_tzlib(
        &[
            (
                "Tsuzuri.toml",
                &manifest(
                    "doubles",
                    "\n[dependencies]\nnumbers = { path = \"numbers.tzlib\" }\n",
                ),
            ),
            (
                "Two.tz",
                "def two :: i64\nfn two = Numbers::One.one() + 1\n",
            ),
        ],
        None,
    );
    put("app/vendor/a/numbers.tzlib", &numbers);
    put("app/vendor/b/numbers.tzlib", &numbers);
    put("app/vendor/b/doubles.tzlib", &doubles);
    scratch.write(
        "app/Tsuzuri.toml",
        &manifest(
            "app",
            "\n[dependencies]\nnumbers = { path = \"vendor/a/numbers.tzlib\" }\ndoubles = { path = \"vendor/b/doubles.tzlib\" }\n",
        ),
    );
    scratch.write("app/Main.tz", "Numbers::One.one() + Doubles::Two.two()\n");
    for environment in [&[][..], none] {
        let run = scratch.here_with(&["run", "app"], environment);
        assert_success(&run);
        assert_eq!(String::from_utf8_lossy(&run.stdout), "3\n");
    }
    // Each copy is a file of the build, whichever of them the walk read the package from: no
    // output replaces either, with the package store and without it.
    for copy in ["app/vendor/a/numbers.tzlib", "app/vendor/b/numbers.tzlib"] {
        let path = scratch.path(copy);
        for cache in [&[][..], &["--no-cache"]] {
            let build = [
                "build",
                "app",
                "--emit",
                "llvm",
                "-o",
                path.to_str().unwrap(),
            ];
            assert_error(
                &scratch.here(&[&build[..], cache].concat()),
                "E2003",
                "refusing to overwrite the input source",
            );
            assert_eq!(fs::read(&path).unwrap(), numbers);
        }
    }

    // Two `.tzlib` files that name each other are a cycle, as the input and as a dependency.
    let alpha = reference_tzlib(
        &[
            (
                "Tsuzuri.toml",
                &manifest(
                    "alpha",
                    "\n[dependencies]\nbeta = { path = \"beta.tzlib\" }\n",
                ),
            ),
            one,
        ],
        None,
    );
    let beta = reference_tzlib(
        &[
            (
                "Tsuzuri.toml",
                &manifest(
                    "beta",
                    "\n[dependencies]\nalpha = { path = \"alpha.tzlib\" }\n",
                ),
            ),
            one,
        ],
        None,
    );
    put("cycle/vendor/alpha.tzlib", &alpha);
    put("cycle/vendor/beta.tzlib", &beta);
    scratch.write(
        "cycle/Tsuzuri.toml",
        &manifest(
            "cycle",
            "\n[dependencies]\nalpha = { path = \"vendor/alpha.tzlib\" }\n",
        ),
    );
    scratch.write("cycle/Main.tz", "Alpha::One.one()\n");
    for environment in [&[][..], none] {
        for input in ["cycle/vendor/alpha.tzlib", "cycle"] {
            let output = scratch.here_with(&["check", input], environment);
            assert_error(&output, "E1011", "cyclic package dependency");
            let output = scratch.here_with(&["check", input, "--json"], environment);
            assert_eq!(kinds(&output), ["cyclic_package_dependency"], "{input}");
        }
    }
}

/// Two copies of one `.tzlib` are one package only when each path dependency of the content
/// names the same package from the directory of either copy: the same file, or files of one
/// content. The walk reads the package from one copy, so the other would use its dependencies.
#[test]
fn tzlib_copies_are_one_package_only_with_the_same_dependencies() {
    let scratch = Scratch::new("tzlib-copies");
    let manifest = |name: &str, rest: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n{rest}")
    };
    let put = |path: &str, bytes: &[u8]| {
        let path = scratch.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    };
    let leaf = |value: i64| {
        reference_tzlib(
            &[
                ("Tsuzuri.toml", &manifest("leaf", "")),
                (
                    "Value.tz",
                    &format!("def value :: i64\nfn value = {value}\n"),
                ),
            ],
            None,
        )
    };
    let library = |name: &str, dependency: &str, body: &str| {
        reference_tzlib(
            &[
                (
                    "Tsuzuri.toml",
                    &manifest(
                        name,
                        &format!(
                            "\n[dependencies]\n{dependency} = {{ path = \"{dependency}.tzlib\" }}\n"
                        ),
                    ),
                ),
                ("Api.tz", &format!("def value :: i64\nfn value = {body}\n")),
            ],
            None,
        )
    };
    // The application names `bridge` in `vendor/a`, and `other` names the copy in `vendor/b`.
    let bridge = library("bridge", "leaf", "Leaf::Value.value() + 10");
    put("app/vendor/a/bridge.tzlib", &bridge);
    put("app/vendor/a/leaf.tzlib", &leaf(1));
    put("app/vendor/b/bridge.tzlib", &bridge);
    put(
        "app/vendor/b/other.tzlib",
        &library("other", "bridge", "Bridge::Api.value() + 100"),
    );
    scratch.write(
        "app/Tsuzuri.toml",
        &manifest(
            "app",
            "\n[dependencies]\nbridge = { path = \"vendor/a/bridge.tzlib\" }\nother = { path = \"vendor/b/other.tzlib\" }\n",
        ),
    );
    scratch.write("app/Main.tz", "Bridge::Api.value() + Other::Api.value()\n");
    let none: &[(&str, &Path)] = &[("TSUZURI_CACHE_DIR", Path::new(""))];
    // Each copy names its own `leaf.tzlib`, and the two differ: refused, with the store and
    // without it.
    put("app/vendor/b/leaf.tzlib", &leaf(2));
    for environment in [&[][..], none] {
        let output = scratch.here_with(&["check", "app"], environment);
        assert_error(
            &output,
            "E1011",
            "are copies of one .tzlib whose dependency 'leaf' resolves to different packages from their two directories; use one copy, or give both copies the same 'leaf'",
        );
        for copy in ["app/vendor/a/bridge.tzlib", "app/vendor/b/bridge.tzlib"] {
            assert!(
                stderr(&output).contains(&native(copy)),
                "{copy}: {}",
                stderr(&output)
            );
        }
        let output = scratch.here_with(&["check", "app", "--json"], environment);
        assert_eq!(kinds(&output), ["conflicting_dependency_source"]);
    }
    // The same `leaf` at both places: one package of each content, 11 + 111.
    put("app/vendor/b/leaf.tzlib", &leaf(1));
    for environment in [&[][..], none] {
        let run = scratch.here_with(&["run", "app"], environment);
        assert_success(&run);
        assert_eq!(String::from_utf8_lossy(&run.stdout), "122\n");
    }
    // Every file that the build reads is an input, the `leaf.tzlib` beside the copy that the walk
    // does not read included: no output replaces one, with the store and without it.
    for file in [
        "app/vendor/a/bridge.tzlib",
        "app/vendor/b/bridge.tzlib",
        "app/vendor/a/leaf.tzlib",
        "app/vendor/b/leaf.tzlib",
    ] {
        let before = fs::read(scratch.path(file)).unwrap();
        for environment in [&[][..], none] {
            let output = scratch.path(file);
            let build = [
                "build",
                "app",
                "--emit",
                "llvm",
                "-o",
                output.to_str().unwrap(),
            ];
            assert_error(
                &scratch.here_with(&build, environment),
                "E2003",
                "refusing to overwrite the input source",
            );
            assert_eq!(fs::read(scratch.path(file)).unwrap(), before, "{file}");
        }
    }
    // The dependency of the copy meets the checks of the walk: a symbolic link is not followed,
    // even to the file that the other copy names.
    #[cfg(unix)]
    {
        fs::remove_file(scratch.path("app/vendor/b/leaf.tzlib")).unwrap();
        std::os::unix::fs::symlink(
            scratch.path("app/vendor/a/leaf.tzlib"),
            scratch.path("app/vendor/b/leaf.tzlib"),
        )
        .unwrap();
        for environment in [&[][..], none] {
            let output = scratch.here_with(&["check", "app"], environment);
            assert_error(
                &output,
                "E1011",
                "dependency paths must traverse real directories, not symbolic links",
            );
            assert!(
                stderr(&output).contains(&native("app/vendor/b/bridge.tzlib/Tsuzuri.toml")),
                "{}",
                stderr(&output)
            );
            let output = scratch.here_with(&["check", "app", "--json"], environment);
            assert_eq!(kinds(&output), ["symlink_not_followed"]);
        }
    }
}

/// Processes that find a changed store entry replace it while others load the project: the
/// sources are the content of the `.tzlib`, so none of them fails, and the entry ends intact.
#[test]
fn tzlib_store_entry_is_replaced_while_other_processes_load() {
    let scratch = Scratch::new("tzlib-repair");
    let mut files = vec![(
        "Tsuzuri.toml".to_owned(),
        "[package]\nname = \"values\"\nversion = \"0.1.0\"\n".to_owned(),
    )];
    for index in 0..301 {
        files.push((
            format!("M{index:03}.tz"),
            format!("def value :: i64\nfn value = {index}\n"),
        ));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let archive = scratch.path("app/vendor/values.tzlib");
    fs::create_dir_all(archive.parent().unwrap()).unwrap();
    fs::write(&archive, reference_tzlib(&files, None)).unwrap();
    scratch.write(
        "app/Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nvalues = { path = \"vendor/values.tzlib\" }\n",
    );
    scratch.write(
        "app/Main.tz",
        "Values::M000.value() + Values::M300.value()\n",
    );
    assert_success(&scratch.here(&["check", "app"]));
    let entry = scratch
        .cache()
        .join("packages/tzlib")
        .join(sha256_of(&files));
    assert!(entry.is_dir());
    for round in 0..4 {
        // A changed file, and then a file where the directory was.
        if round % 2 == 0 {
            fs::write(entry.join("M150.tz"), "def value :: i64\nfn value = -1\n").unwrap();
        } else {
            fs::remove_dir_all(&entry).unwrap();
            fs::write(&entry, "not a directory\n").unwrap();
        }
        let outputs: Vec<Output> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| scratch.here(&["check", "app"])))
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect()
        });
        for output in &outputs {
            assert_success(output);
        }
        for (path, text) in &files {
            assert_eq!(
                fs::read_to_string(entry.join(path)).unwrap(),
                *text,
                "{path}"
            );
        }
    }
}

/// `trusted = true` in the root's entry trusts the `extern` declarations of a `.tzlib` as it
/// trusts those of the package directory (W27, E15).
#[test]
fn tzlib_dependency_is_trusted_as_its_directory_is() {
    let scratch = Scratch::new("tzlib-trusted");
    let library: &[(&str, &str)] = &[
        (
            "Tsuzuri.toml",
            "[package]\nname = \"trusted-dep\"\nversion = \"0.1.0\"\n",
        ),
        (
            "Api.tz",
            "extern \"dep_fn\" def dep_fn :: i32 -> i32\ndef call_dep :: i32 -> i32 = \\x -> dep_fn x\n",
        ),
    ];
    write_files(&scratch, "trusted-dep", library);
    let archive = scratch.path("tzlib/app/vendor/trusted-dep.tzlib");
    fs::create_dir_all(archive.parent().unwrap()).unwrap();
    fs::write(&archive, reference_tzlib(library, None)).unwrap();
    let audit = |kind: &str, path: &str, trusted: &str| {
        scratch.write(
            &format!("{kind}/app/Tsuzuri.toml"),
            &format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\ntrusted-dep = {{ path = \"{path}\"{trusted} }}\n"
            ),
        );
        scratch.write(
            &format!("{kind}/app/Main.tz"),
            "def main :: unit -> i32 = \\() -> TrustedDep::Api.call_dep 1i32\n",
        );
        let output = scratch.here(&["audit", &format!("{kind}/app")]);
        assert_success(&output);
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            stderr(&output)
        )
        .replace(&native(&format!("{kind}/app")), "APP")
    };
    for (trusted, row, warned) in [
        (", trusted = true", "trusted (dependency)", false),
        ("", "untrusted", true),
    ] {
        let directory = audit("directory", "../../trusted-dep", trusted);
        let tzlib = audit("tzlib", "vendor/trusted-dep.tzlib", trusted);
        assert!(tzlib.contains("dep_fn") && tzlib.contains(row), "{tzlib}");
        assert_eq!(
            tzlib.contains("warning[W1010]") && tzlib.contains("extern function 'dep_fn'"),
            warned,
            "{tzlib}"
        );
        // The warning of the dependency names its source, which is in another place.
        let lines = |text: &str| -> Vec<String> {
            text.lines()
                .filter(|line| !line.contains("Api.tz"))
                .map(str::to_owned)
                .collect()
        };
        assert_eq!(lines(&tzlib), lines(&directory));
    }
}

// E29: `.tzlib` url dependencies, registry versions that are published as `.tzlib` files,
// `Tsuzuri.lock` format 3, `tsuzuri publish --tzlib-url`, and one version of a package for the
// `.tzlib` files that require compatible versions of it.

use tsuzuri::package::{TZLIB_FORM, TZLIB_SHA256_RULE, TZLIB_URL_RULE};

/// The `file:///` url of a file, as `Repository::url` writes the url of a repository: a Windows
/// path starts with its drive.
fn file_url(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    }
}

/// Writes the `.tzlib` of a package with one module `Value.tz` to `dist/<name>-<version>.tzlib`
/// from the layout alone, and returns the url of the file and its content hash.
fn dist(
    scratch: &Scratch,
    name: &str,
    version: &str,
    dependencies: &[(&str, &str)],
    source: &str,
) -> (String, String) {
    let manifest = RegistryFixture::manifest(name, version, dependencies);
    let files = [("Tsuzuri.toml", manifest.as_str()), ("Value.tz", source)];
    let path = scratch.path(&format!("dist/{name}-{version}.tzlib"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, reference_tzlib(&files, None)).unwrap();
    (file_url(&path), sha256_of(&files))
}

/// A module `Value.tz` whose value is that of `<namespace>::Value` plus `number`.
fn above(namespace: &str, number: i64) -> String {
    format!("def value :: i64\nfn value = {namespace}::Value.value() + {number}\n")
}

/// The canonical `Tsuzuri.lock` of git and registry packages, written out: each entry is a
/// name, the version of a registry package, a git url, a rev, and a content hash.
fn lock_json(format: u8, entries: &[(&str, Option<&str>, &str, &str, &str)]) -> String {
    let packages: Vec<String> = entries
        .iter()
        .map(|(name, version, git, rev, sha256)| {
            let version = version.map_or(String::new(), |version| {
                format!("      \"version\": \"{version}\",\n")
            });
            format!(
                "    {{\n      \"name\": \"{name}\",\n{version}      \"git\": \"{git}\",\n      \"rev\": \"{rev}\",\n      \"sha256\": \"{sha256}\"\n    }}"
            )
        })
        .collect();
    format!(
        "{{\n  \"format\": {format},\n  \"packages\": [\n{}\n  ]\n}}\n",
        packages.join(",\n")
    )
}

/// A module `Value.tz` whose value is that of `Common::Value` plus `number`.
fn above_common(number: i64) -> String {
    format!("def value :: i64\nfn value = Common::Value.value() + {number}\n")
}

/// The names in the package store: nothing but the directories of the package kinds stays there,
/// so a download that failed left no temporary directory behind.
fn store_entries(scratch: &Scratch) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(scratch.cache().join("packages"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn tzlib_store(scratch: &Scratch, sha256: &str) -> PathBuf {
    scratch.cache().join("packages/tzlib").join(sha256)
}

#[test]
fn manifest_lock_and_index_name_tzlib_urls() {
    let sha = "c".repeat(64);
    let url = "https://example.org/releases/geometry-core-1.2.0.tzlib";
    let manifest = parse_manifest(
        &app_manifest(&format!(
            "geometry-core = {{ tzlib = \"{url}\", sha256 = \"{sha}\", capabilities = [] }}\ntight = {{tzlib=\"file:///srv/dist/Tight.TZLIB\",sha256=\"{sha}\"}}\nreviewed = {{ tzlib = \"{url}\", sha256 = \"{sha}\", trusted = true }}\n"
        )),
        0,
    )
    .unwrap();
    let tzlib = |url: &str| DependencySource::Tzlib {
        url: url.to_owned(),
        sha256: sha.clone(),
    };
    assert_eq!(manifest.dependencies["geometry-core"].source, tzlib(url));
    assert!(
        manifest.dependencies["geometry-core"]
            .capabilities
            .is_some_and(|granted| granted.iter().next().is_none())
    );
    assert_eq!(
        manifest.dependencies["tight"].source,
        tzlib("file:///srv/dist/Tight.TZLIB")
    );
    assert!(manifest.dependencies["tight"].capabilities.is_none());
    assert!(manifest.dependencies["reviewed"].trusted && !manifest.dependencies["tight"].trusted);
    let upper = sha.to_ascii_uppercase();
    // Each case: the dependency with the error's span between '«' and '»', and the message.
    let cases = [
        (format!("{{ tzlib = \"{url}\" «}}»"), TZLIB_FORM),
        (
            format!("{{ «sha256» = \"{sha}\", tzlib = \"{url}\" }}"),
            TZLIB_FORM,
        ),
        (
            format!("{{ tzlib = \"{url}\", «rev» = \"{REV}\" }}"),
            TZLIB_FORM,
        ),
        (
            format!("{{ tzlib «\"»{url}\", sha256 = \"{sha}\" }}"),
            TZLIB_FORM,
        ),
        (
            format!("{{ tzlib = \"{url}\", sha256 = \"{sha}\", «native» = true }}"),
            TZLIB_FORM,
        ),
        (
            format!("{{ tzlib = \"{url}\", sha256 = \"{sha}\"«»"),
            TZLIB_FORM,
        ),
        (
            format!("{{ tzlib = «\"http://example.org/a.tzlib\"», sha256 = \"{sha}\" }}"),
            TZLIB_URL_RULE,
        ),
        (
            format!("{{ tzlib = «\"https://example.org/a.zip\"», sha256 = \"{sha}\" }}"),
            TZLIB_URL_RULE,
        ),
        (
            format!("{{ tzlib = «\"https://example.org/a.tzlib/\"», sha256 = \"{sha}\" }}"),
            TZLIB_URL_RULE,
        ),
        (
            format!("{{ tzlib = «\"https://example.org/.tzlib\"», sha256 = \"{sha}\" }}"),
            TZLIB_URL_RULE,
        ),
        (
            format!("{{ tzlib = «\"https://example.tzlib\"», sha256 = \"{sha}\" }}"),
            TZLIB_URL_RULE,
        ),
        (
            format!("{{ tzlib = «\"https://user@example.org/a.tzlib\"», sha256 = \"{sha}\" }}"),
            TZLIB_URL_RULE,
        ),
        (
            format!(
                "{{ tzlib = «\"https://example.org/a.tzlib?download=1\"», sha256 = \"{sha}\" }}"
            ),
            TZLIB_URL_RULE,
        ),
        (
            format!("{{ tzlib = «\"file://host/a.tzlib\"», sha256 = \"{sha}\" }}"),
            TZLIB_URL_RULE,
        ),
        (
            format!("{{ tzlib = \"{url}\", sha256 = «\"{upper}\"» }}"),
            TZLIB_SHA256_RULE,
        ),
        (
            format!("{{ tzlib = \"{url}\", sha256 = «\"{}\"» }}", &sha[..63]),
            TZLIB_SHA256_RULE,
        ),
        (
            format!("{{ tzlib = \"{url}\", sha256 = «\"{REV}\"» }}"),
            TZLIB_SHA256_RULE,
        ),
    ];
    for (value, message) in cases {
        let (source, span) = marked(&app_manifest(&format!("dependency = {value}\n")));
        let error = parse_manifest(&source, 4).unwrap_err();
        assert_eq!(error.code, "E0002", "{value}: {}", error.message);
        assert_eq!(error.kind, Some("invalid_tzlib_dependency"), "{value}");
        assert_eq!(error.message, message, "{value}");
        assert_eq!(error.span.source, Some(4), "{value}");
        assert_eq!((error.span.start, error.span.end), span, "{value}");
    }

    // The lockfile is format 3 only with a `.tzlib` entry, which has `tzlib` where a git entry
    // has `git` and `rev`.
    let entries = locked([
        (
            "fork".to_owned(),
            LockEntry {
                source: git_source("file:///srv/fork.git", &"b".repeat(40)),
                sha256: "d".repeat(64),
                version: None,
            },
        ),
        (
            "gamma".to_owned(),
            LockEntry {
                source: IndexEntrySource::Tzlib {
                    url: "https://example.org/gamma-1.3.0.tzlib".to_owned(),
                },
                sha256: sha.clone(),
                version: Some(version("1.3.0")),
            },
        ),
        (
            "pinned".to_owned(),
            LockEntry {
                source: IndexEntrySource::Tzlib {
                    url: "file:///srv/dist/pinned.tzlib".to_owned(),
                },
                sha256: "e".repeat(64),
                version: None,
            },
        ),
    ]);
    let canonical = format!(
        "{{\n  \"format\": 3,\n  \"packages\": [\n    {{\n      \"name\": \"fork\",\n      \"git\": \"file:///srv/fork.git\",\n      \"rev\": \"{}\",\n      \"sha256\": \"{}\"\n    }},\n    {{\n      \"name\": \"gamma\",\n      \"version\": \"1.3.0\",\n      \"tzlib\": \"https://example.org/gamma-1.3.0.tzlib\",\n      \"sha256\": \"{sha}\"\n    }},\n    {{\n      \"name\": \"pinned\",\n      \"tzlib\": \"file:///srv/dist/pinned.tzlib\",\n      \"sha256\": \"{}\"\n    }}\n  ]\n}}\n",
        "b".repeat(40),
        "d".repeat(64),
        "e".repeat(64)
    );
    assert_eq!(render_lock(&entries), canonical);
    assert_eq!(parse_lock(&canonical, 0).unwrap(), entries);
    let shuffled = format!(
        "{{\"packages\": [{{\"sha256\": \"{}\", \"tzlib\": \"file:///srv/dist/pinned.tzlib\", \"name\": \"pinned\"}}, {{\"tzlib\": \"https://example.org/gamma-1.3.0.tzlib\", \"sha256\": \"{sha}\", \"name\": \"gamma\", \"version\": \"1.3.0\"}}, {{\"name\": \"fork\", \"rev\": \"{}\", \"git\": \"file:///srv/fork.git\", \"sha256\": \"{}\"}}], \"format\": 3}}",
        "e".repeat(64),
        "b".repeat(40),
        "d".repeat(64)
    );
    assert_eq!(render_lock(&parse_lock(&shuffled, 0).unwrap()), canonical);
    // Without the `.tzlib` entries the same packages are written as format 1 again.
    let mut git_only = entries.clone();
    git_only.retain(|(name, _), _| name == "fork");
    let format_3 = render_lock(&git_only).replace("\"format\": 1", "\"format\": 3");
    assert_eq!(parse_lock(&format_3, 0).unwrap(), git_only);
    assert!(render_lock(&git_only).starts_with("{\n  \"format\": 1,\n"));
    let pinned = format!(
        "{{\"name\": \"pinned\", \"tzlib\": \"file:///srv/dist/pinned.tzlib\", \"sha256\": \"{sha}\"}}"
    );
    let lock =
        |format: u8, package: &str| format!("{{\"format\": {format}, \"packages\": [{package}]}}");
    for (text, detail) in [
        (lock(1, &pinned), "unknown package key 'tzlib'"),
        (lock(2, &pinned), "unknown package key 'tzlib'"),
        (
            lock(
                3,
                &pinned.replace("\"sha256\"", &format!("\"rev\": \"{REV}\", \"sha256\"")),
            ),
            "'pinned' has both tzlib and rev",
        ),
        (
            lock(
                3,
                &pinned.replace(
                    "\"sha256\"",
                    "\"git\": \"file:///srv/fork.git\", \"sha256\"",
                ),
            ),
            "'pinned' has both tzlib and git",
        ),
        (
            lock(3, &pinned.replace("pinned.tzlib", "pinned.zip")),
            "invalid tzlib url of 'pinned'",
        ),
        (
            lock(3, &pinned.replace("file:///", "http://")),
            "invalid tzlib url of 'pinned'",
        ),
        (
            lock(3, &pinned.replace("\"tzlib\"", "\"url\"")),
            "unknown package key 'url'",
        ),
        (
            lock(3, &pinned.replace(&sha, "c")),
            "invalid sha256 of 'pinned'",
        ),
        (
            lock(3, "{\"name\": \"pinned\", \"sha256\": \"c\"}"),
            "each package needs a string git",
        ),
    ] {
        let error = parse_lock(&text, 0).unwrap_err();
        assert_eq!(error.code, "E2007", "{text}");
        assert!(
            error.message.contains(detail),
            "{detail}: {}",
            error.message
        );
    }

    // An index entry names a commit or a `.tzlib`, never both.
    let entry = |source: &str| {
        format!(
            "{{\"name\": \"gamma\", \"versions\": [{{\"version\": \"1.2.0\", {source}, \"sha256\": \"{sha}\", \"dependencies\": {{\"common\": \"1.1.0\"}}}}]}}"
        )
    };
    let parsed = parse_index("gamma", &entry(&format!("\"tzlib\": \"{url}\""))).unwrap();
    let published = &parsed[&version("1.2.0")];
    assert_eq!(
        published.source,
        IndexEntrySource::Tzlib {
            url: url.to_owned()
        }
    );
    assert_eq!(
        published.dependencies,
        BTreeMap::from([("common".to_owned(), vec![version("1.1.0")])])
    );
    assert_eq!(
        render_index_entry(version("1.2.0"), published),
        format!(
            "{{\n  \"version\": \"1.2.0\",\n  \"tzlib\": \"{url}\",\n  \"sha256\": \"{sha}\",\n  \"dependencies\": {{\n    \"common\": \"1.1.0\"\n  }}\n}}\n"
        )
    );
    for (source, detail) in [
        (
            format!(
                "\"tzlib\": \"{url}\", \"git\": \"https://example.org/gamma.git\", \"rev\": \"{REV}\""
            ),
            "version 1.2.0 has both tzlib and git or rev",
        ),
        (
            format!("\"tzlib\": \"{url}\", \"rev\": \"{REV}\""),
            "version 1.2.0 has both tzlib and git or rev",
        ),
        (
            "\"yanked\": false".to_owned(),
            "unknown version key 'yanked'",
        ),
        (
            "\"tzlib\": \"https://example.org/gamma.tar\"".to_owned(),
            "invalid tzlib url of version 1.2.0",
        ),
        (
            "\"tzlib\": 7".to_owned(),
            "each version needs a string tzlib",
        ),
        (
            "\"git\": \"https://example.org/gamma.git\"".to_owned(),
            "each version needs a string rev",
        ),
    ] {
        let error = parse_index("gamma", &entry(&source)).unwrap_err();
        assert!(error.contains(detail), "{detail}: {error}");
    }
    let neither = entry("\"x\": 0").replace("\"x\": 0, ", "");
    assert_eq!(
        parse_index("gamma", &neither).unwrap_err(),
        "version 1.2.0 needs git and rev, or tzlib"
    );
}

/// The registry diamond: two libraries that are published as `.tzlib` files require `common`
/// 1.1.0 and 1.3.0, and minimal version selection takes the one `common` 1.3.0 for both.
#[test]
fn registry_selects_one_tzlib_for_compatible_requirements() {
    let scratch = Scratch::new("tzlib-diamond");
    let mut registry = RegistryFixture::new(&scratch);
    let mut published = BTreeMap::new();
    // Each package: its name, version, requirements, and `Value.tz`.
    type Requirements = &'static [(&'static str, &'static str)];
    let packages: [(&str, &str, Requirements, String); 5] = [
        ("common", "1.1.0", &[], value(11)),
        ("common", "1.3.0", &[], value(13)),
        ("common", "1.4.0", &[], value(14)),
        ("lib-a", "1.0.0", &[("common", "1.1.0")], above_common(20)),
        ("lib-b", "1.0.0", &[("common", "1.3.0")], above_common(30)),
    ];
    for (name, version, dependencies, source) in &packages {
        let (url, sha256) = dist(&scratch, name, version, dependencies, source);
        registry.add_tzlib_entry(name, version, &url, &sha256, dependencies);
        published.insert((*name, *version), (url, sha256));
    }
    let index_rev = registry.commit_index();
    let index = registry.index.url();
    registry_app(
        &scratch,
        &index,
        Some(&index_rev),
        &[("lib-a", "1.0.0"), ("lib-b", "1.0.0")],
    );
    // 13 + 20 from lib-a and 13 + 30 from lib-b: both read common 1.3.0.
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (LibA::Value.value() + LibB::Value.value()) as i32\n",
    );
    let output = scratch.here(&["fetch", "app"]);
    assert_success(&output);
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    let entry = |name: &str, version: &str| {
        let (url, sha256) = &published[&(name, version)];
        format!(
            "    {{\n      \"name\": \"{name}\",\n      \"version\": \"{version}\",\n      \"tzlib\": \"{url}\",\n      \"sha256\": \"{sha256}\"\n    }}"
        )
    };
    let expected = format!(
        "{{\n  \"format\": 3,\n  \"packages\": [\n{},\n{},\n{}\n  ]\n}}\n",
        entry("common", "1.3.0"),
        entry("lib-a", "1.0.0"),
        entry("lib-b", "1.0.0")
    );
    let lock = scratch.path("app/Tsuzuri.lock");
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    // Only the selected versions are unpacked, each under its content hash.
    for (key, (_, sha256)) in &published {
        let selected = !matches!(key, ("common", "1.1.0" | "1.4.0"));
        assert_eq!(
            tzlib_store(&scratch, sha256).join("Value.tz").is_file(),
            selected,
            "{key:?}"
        );
    }
    assert_eq!(store_entries(&scratch), ["git", "tzlib"]);
    // The same selection again changes nothing.
    assert_success(&scratch.here(&["fetch", "app"]));
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    // Builds read the lockfile and the store: the files are gone, and so is [registry].
    fs::remove_dir_all(scratch.path("dist")).unwrap();
    let manifest = fs::read_to_string(scratch.path("app/Tsuzuri.toml")).unwrap();
    scratch.write(
        "app/Tsuzuri.toml",
        &manifest[..manifest.find("\n[registry]").unwrap() + 1],
    );
    assert_success(&scratch.here(&["check", "app"]));
    let ir = scratch.path("app.ll");
    assert_success(&scratch.here(&["build", "app", "--emit", "llvm", "-o", ir.to_str().unwrap()]));
    assert_error(
        &scratch.here(&["run", "app"]),
        "E2005",
        "program exited with code 76",
    );
    // A package in the store that no longer has the locked content is refused.
    let common = tzlib_store(&scratch, &published[&("common", "1.3.0")].1);
    fs::write(common.join("Value.tz"), value(99)).unwrap();
    assert_error(
        &scratch.here(&["check", "app"]),
        "E2007",
        "registry dependency 'common' does not match its sha256 in Tsuzuri.lock; run tsuzuri fetch to restore it",
    );
}

#[test]
fn registry_tzlib_entries_are_checked_against_the_file() {
    let scratch = Scratch::new("tzlib-registry-tamper");
    let (url, sha256) = dist(&scratch, "common", "1.3.0", &[], &value(13));
    let app = |registry: &RegistryFixture| {
        let index_rev = registry.commit_index();
        registry_app(
            &scratch,
            &registry.index.url(),
            Some(&index_rev),
            &[("common", "1.3.0")],
        );
    };
    let lock = scratch.path("app/Tsuzuri.lock");
    // The index states another content hash than the file has.
    let mut registry = RegistryFixture::new(&scratch);
    let other = "0".repeat(64);
    registry.add_tzlib_entry("common", "1.3.0", &url, &other, &[]);
    app(&registry);
    let output = scratch.here(&["fetch", "app", "--json"]);
    assert_error(
        &scratch.here(&["fetch", "app"]),
        "E2007",
        &format!(
            "registry package 'common' 1.3.0 at {url} has sha256 {sha256} but the registry index records {other}"
        ),
    );
    assert_eq!(kinds(&output), ["registry_checksum_mismatch"]);
    // The file was read and is a valid `.tzlib`, and its content is not unpacked.
    assert!(!tzlib_store(&scratch, &sha256).exists());
    // The index states other requirements than the manifest in the file.
    registry.versions.clear();
    registry.add_tzlib_entry("common", "1.3.0", &url, &sha256, &[("delta", "1.0.0")]);
    registry.add_tzlib_entry("delta", "1.0.0", &url, &sha256, &[]);
    app(&registry);
    assert_error(
        &scratch.here(&["fetch", "app"]),
        "E2007",
        "registry package 'common' 1.3.0 does not match its registry index entry (its dependencies differ)",
    );
    // A file that is not a `.tzlib`, and one that is not there.
    registry.versions.clear();
    registry.add_tzlib_entry("common", "1.3.0", &url, &other, &[]);
    app(&registry);
    fs::write(scratch.path("dist/common-1.3.0.tzlib"), "not a .tzlib\n").unwrap();
    assert_error(
        &scratch.here(&["fetch", "app"]),
        "E2007",
        "the .tzlib is not valid: the file is shorter than its header",
    );
    fs::remove_file(scratch.path("dist/common-1.3.0.tzlib")).unwrap();
    let output = scratch.here(&["fetch", "app", "--json"]);
    assert_eq!(kinds(&output), ["tzlib_download_failed"]);
    assert!(
        stderr(&output).contains(&format!("cannot get the .tzlib at {url}: ")),
        "{}",
        stderr(&output)
    );
    // Nothing of a refused file stays in the store, and no lockfile is written.
    assert!(!tzlib_store(&scratch, &other).exists());
    assert_eq!(store_entries(&scratch), ["git", "tzlib"]);
    assert!(!lock.exists());
}

/// A `.tzlib` that the application names stands for the requirements of registry packages
/// too, and the index is not asked about its name.
#[test]
fn registry_is_not_asked_about_a_tzlib_that_the_application_names() {
    let scratch = Scratch::new("tzlib-vendor-registry");
    let mut registry = RegistryFixture::new(&scratch);
    // The index lists lib-a, which requires common 1.1.0, and no common.
    let requirement = [("common", "1.1.0")];
    let (url, sha256) = dist(&scratch, "lib-a", "1.0.0", &requirement, &above_common(20));
    registry.add_tzlib_entry("lib-a", "1.0.0", &url, &sha256, &requirement);
    let index_rev = registry.commit_index();
    registry_app(
        &scratch,
        &registry.index.url(),
        Some(&index_rev),
        &[("lib-a", "1.0.0")],
    );
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> LibA::Value.value() as i32\n",
    );
    assert_error(
        &scratch.here(&["fetch", "app"]),
        "E2007",
        "the registry index has no package 'common'",
    );
    let manifest = fs::read_to_string(scratch.path("app/Tsuzuri.toml")).unwrap();
    let vendor = |version: &str, number: i64| {
        let package = RegistryFixture::manifest("common", version, &[]);
        let file = scratch.path(&format!("app/vendor/common-{version}.tzlib"));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            file,
            reference_tzlib(
                &[("Tsuzuri.toml", &package), ("Value.tz", &value(number))],
                None,
            ),
        )
        .unwrap();
        scratch.write(
            "app/Tsuzuri.toml",
            &manifest.replace(
                "[dependencies]\n",
                &format!(
                    "[dependencies]\ncommon = {{ path = \"vendor/common-{version}.tzlib\" }}\n"
                ),
            ),
        );
    };
    vendor("1.3.0", 13);
    assert_success(&scratch.here(&["fetch", "app"]));
    let lock = fs::read_to_string(scratch.path("app/Tsuzuri.lock")).unwrap();
    assert_eq!(
        lock,
        format!(
            "{{\n  \"format\": 3,\n  \"packages\": [\n    {{\n      \"name\": \"lib-a\",\n      \"version\": \"1.0.0\",\n      \"tzlib\": \"{url}\",\n      \"sha256\": \"{sha256}\"\n    }}\n  ]\n}}\n"
        )
    );
    // 13 from the vendored common and 20 from lib-a.
    assert_error(
        &scratch.here(&["run", "app"]),
        "E2005",
        "program exited with code 33",
    );
    vendor("1.0.0", 10);
    for command in ["fetch", "check"] {
        assert_error(
            &scratch.here(&[command, "app"]),
            "E1011",
            "package 'common' is required at version 1.1.0 (by lib-a) but the root package provides version 1.0.0",
        );
    }
}

/// The vendored diamond: without a registry, the `.tzlib` that the application names for
/// `common` stands for the version requirements of the other `.tzlib` files.
#[test]
fn vendored_tzlib_stands_for_the_version_requirements_of_its_name() {
    let scratch = Scratch::new("tzlib-vendor");
    let vendor =
        |file: &str, name: &str, version: &str, requirement: Option<&str>, source: &str| {
            let dependencies: Vec<(&str, &str)> =
                requirement.map(|it| ("common", it)).into_iter().collect();
            let manifest = RegistryFixture::manifest(name, version, &dependencies);
            let path = scratch.path(&format!("app/vendor/{file}"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(
                path,
                reference_tzlib(&[("Tsuzuri.toml", &manifest), ("Value.tz", source)], None),
            )
            .unwrap();
        };
    vendor(
        "lib-a.tzlib",
        "lib-a",
        "1.0.0",
        Some("1.1.0"),
        &above_common(20),
    );
    vendor(
        "lib-b.tzlib",
        "lib-b",
        "1.0.0",
        Some("1.3.0"),
        &above_common(30),
    );
    vendor(
        "lib-c.tzlib",
        "lib-c",
        "1.0.0",
        Some("1.4.0"),
        &above_common(40),
    );
    vendor(
        "lib-d.tzlib",
        "lib-d",
        "1.0.0",
        Some("2.0.0"),
        &above_common(50),
    );
    // The walk takes the dependencies in name order: alpha comes before common, so common is
    // loaded through alpha's requirement, and lib-a and lib-b find it loaded.
    vendor(
        "alpha.tzlib",
        "alpha",
        "1.0.0",
        Some("1.2.0"),
        &above_common(5),
    );
    vendor("common-1.3.0.tzlib", "common", "1.3.0", None, &value(13));
    vendor("common-1.0.0.tzlib", "common", "1.0.0", None, &value(10));
    let manifest = |common: &str, libraries: &[&str]| {
        let mut text = app_manifest(common);
        for library in libraries {
            text += &format!("{library} = {{ path = \"vendor/{library}.tzlib\" }}\n");
        }
        scratch.write("app/Tsuzuri.toml", &text);
    };
    let none: &[(&str, &Path)] = &[("TSUZURI_CACHE_DIR", Path::new(""))];
    // 13 + 5 from alpha, 13 + 20 from lib-a, 13 + 30 from lib-b, and 13 from common itself.
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (Alpha::Value.value() + LibA::Value.value() + LibB::Value.value() + Common::Value.value()) as i32\n",
    );
    manifest(
        "common = { path = \"vendor/common-1.3.0.tzlib\" }\n",
        &["alpha", "lib-a", "lib-b"],
    );
    let mut ir = Vec::new();
    for (index, environment) in [&[][..], none].into_iter().enumerate() {
        assert_success(&scratch.here_with(&["check", "app"], environment));
        assert_error(
            &scratch.here_with(&["run", "app"], environment),
            "E2005",
            "program exited with code 107",
        );
        let output = scratch.path(&format!("app-{index}.ll"));
        assert_success(&scratch.here_with(
            &[
                "build",
                "app",
                "--emit",
                "llvm",
                "-o",
                output.to_str().unwrap(),
            ],
            environment,
        ));
        ir.push(fs::read(&output).unwrap());
    }
    assert_eq!(ir[0], ir[1], "the IR with and without the package store");
    // Nothing is fetched and nothing is locked: the files are all there is.
    let output = scratch.here(&["fetch", "app"]);
    assert_success(&output);
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    assert!(!scratch.path("app/Tsuzuri.lock").exists());

    // A file that does not satisfy a requirement is refused at the application's entry for it.
    let refuses = |message: &str| {
        for environment in [&[][..], none] {
            let output = scratch.here_with(&["check", "app"], environment);
            assert_error(&output, "E1011", message);
            assert!(
                stderr(&output)
                    .contains(&format!("{}:6:1: error[E1011]", native("app/Tsuzuri.toml"))),
                "{}",
                stderr(&output)
            );
            let output = scratch.here_with(&["check", "app", "--json"], environment);
            assert_eq!(kinds(&output), ["incompatible_dependency_versions"]);
        }
    };
    manifest(
        "common = { path = \"vendor/common-1.0.0.tzlib\" }\n",
        &["lib-a", "lib-b"],
    );
    refuses(
        "package 'common' is required at version 1.1.0 (by lib-a) but the root package provides version 1.0.0; provide common 1.1.0 or a later compatible version",
    );
    manifest(
        "common = { path = \"vendor/common-1.3.0.tzlib\" }\n",
        &["lib-b", "lib-c"],
    );
    refuses(
        "package 'common' is required at version 1.4.0 (by lib-c) but the root package provides version 1.3.0",
    );
    manifest(
        "common = { path = \"vendor/common-1.3.0.tzlib\" }\n",
        &["lib-d"],
    );
    refuses(
        "package 'common' is required at version 2.0.0 (by lib-d) but the root package provides version 1.3.0",
    );
    // Without the application's entry the requirements are the registry's, as before.
    manifest("", &["lib-a", "lib-b"]);
    assert_error(
        &scratch.here(&["check", "app"]),
        "E2007",
        "Tsuzuri.lock is missing; run tsuzuri fetch",
    );
    assert_error(
        &scratch.here(&["fetch", "app"]),
        "E2007",
        "registry dependency 'common' needs a [registry] index in the root package's Tsuzuri.toml",
    );

    // The application may name the file by url: it is fetched once, and it is the only entry of
    // the lockfile, which is format 3.
    let url = file_url(&scratch.path("app/vendor/common-1.3.0.tzlib"));
    let sha256 = sha256_of(&[
        (
            "Tsuzuri.toml",
            &RegistryFixture::manifest("common", "1.3.0", &[]),
        ),
        ("Value.tz", &value(13)),
    ]);
    manifest(
        &format!("common = {{ tzlib = \"{url}\", sha256 = \"{sha256}\" }}\n"),
        &["alpha", "lib-a", "lib-b"],
    );
    assert_success(&scratch.here(&["fetch", "app"]));
    assert_eq!(
        fs::read_to_string(scratch.path("app/Tsuzuri.lock")).unwrap(),
        format!(
            "{{\n  \"format\": 3,\n  \"packages\": [\n    {{\n      \"name\": \"common\",\n      \"tzlib\": \"{url}\",\n      \"sha256\": \"{sha256}\"\n    }}\n  ]\n}}\n"
        )
    );
    assert_error(
        &scratch.here(&["run", "app"]),
        "E2005",
        "program exited with code 107",
    );
}

#[test]
fn tzlib_url_dependencies_are_fetched_verified_and_locked() {
    let scratch = Scratch::new("tzlib-url");
    write_files(&scratch, "geometry", TZLIB_LIBRARY);
    let file = scratch.path("dist/geometry-core-0.2.0.tzlib");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    assert_success(&scratch.here(&[
        "build",
        "geometry",
        "--emit",
        "tzlib",
        "-o",
        file.to_str().unwrap(),
    ]));
    let good = fs::read(&file).unwrap();
    let url = file_url(&file);
    let sha256 = sha256_of(TZLIB_LIBRARY);
    let entry = |name: &str, url: &str, sha256: &str| {
        scratch.write(
            "app/Tsuzuri.toml",
            &app_manifest(&format!(
                "{name} = {{ tzlib = \"{url}\", sha256 = \"{sha256}\" }}\n"
            )),
        );
    };
    entry("geometry-core", &url, &sha256);
    scratch.write("app/Main.tz", TZLIB_APP);
    scratch.write(
        "by-path/Tsuzuri.toml",
        &app_manifest("geometry-core = { path = \"../geometry\" }\n"),
    );
    scratch.write("by-path/Main.tz", TZLIB_APP);
    // Before `fetch` the file is neither read nor known.
    assert_error(
        &scratch.here(&["check", "app"]),
        "E2007",
        "Tsuzuri.lock is missing; run tsuzuri fetch",
    );
    assert!(!scratch.cache().join("packages").exists());
    let output = scratch.here(&["fetch", "app"]);
    assert_success(&output);
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    let lock = scratch.path("app/Tsuzuri.lock");
    let expected = format!(
        "{{\n  \"format\": 3,\n  \"packages\": [\n    {{\n      \"name\": \"geometry-core\",\n      \"tzlib\": \"{url}\",\n      \"sha256\": \"{sha256}\"\n    }}\n  ]\n}}\n"
    );
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    let stored = tzlib_store(&scratch, &sha256);
    for (path, text) in TZLIB_LIBRARY {
        assert_eq!(fs::read_to_string(stored.join(path)).unwrap(), *text);
    }
    assert_eq!(store_entries(&scratch), ["tzlib"]);
    // The application builds as with the package directory, and without the file.
    fs::remove_file(&file).unwrap();
    let run = scratch.here(&["run", "app"]);
    assert_success(&run);
    assert_eq!(String::from_utf8_lossy(&run.stdout), TZLIB_ANSWER);
    let ir = |project: &str| {
        let output = scratch.path(&format!("{project}.ll"));
        assert_success(&scratch.here(&[
            "build",
            project,
            "--emit",
            "llvm",
            "-o",
            output.to_str().unwrap(),
        ]));
        fs::read(output).unwrap()
    };
    assert_eq!(ir("app"), ir("by-path"));
    assert_success(&scratch.here(&["fetch", "app"]));
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);

    // The store must keep the locked content; `fetch` restores it from the file.
    fs::write(stored.join("Traits.tt"), "class Other<'a> {}\n").unwrap();
    assert_error(
        &scratch.here(&["check", "app"]),
        "E2007",
        ".tzlib dependency 'geometry-core' does not match its sha256 in Tsuzuri.lock; run tsuzuri fetch to restore it",
    );
    fs::write(&file, &good).unwrap();
    assert_success(&scratch.here(&["fetch", "app"]));
    assert_success(&scratch.here(&["check", "app"]));

    // The manifest states another content hash: the lockfile no longer records the entry, and
    // `fetch` refuses the file, whose content is not put under the stated hash.
    let other = "a".repeat(64);
    entry("geometry-core", &url, &other);
    assert_error(
        &scratch.here(&["check", "app"]),
        "E2007",
        "Tsuzuri.lock does not record .tzlib dependency 'geometry-core' at this url and sha256; run tsuzuri fetch",
    );
    let output = scratch.here(&["fetch", "app", "--json"]);
    assert_eq!(kinds(&output), ["tzlib_checksum_mismatch"]);
    assert_error(
        &scratch.here(&["fetch", "app"]),
        "E2007",
        &format!(
            "the .tzlib at {url} has the content sha256 {sha256} but the dependency 'geometry-core' states {other}"
        ),
    );
    assert!(!tzlib_store(&scratch, &other).exists());
    assert_eq!(fs::read_to_string(&lock).unwrap(), expected);
    // The same for a valid `.tzlib` that the store does not hold yet: it is read and compared,
    // and its content is not unpacked under its own hash either.
    let (fresh_url, fresh_sha256) = dist(&scratch, "fresh", "1.0.0", &[], &value(7));
    entry("fresh", &fresh_url, &other);
    assert_error(
        &scratch.here(&["fetch", "app"]),
        "E2007",
        &format!(
            "the .tzlib at {fresh_url} has the content sha256 {fresh_sha256} but the dependency 'fresh' states {other}"
        ),
    );
    assert!(!tzlib_store(&scratch, &fresh_sha256).exists());
    assert!(!tzlib_store(&scratch, &other).exists());
    entry("geometry-core", &url, &other);

    // Files that `fetch` refuses. The store has no entry of the stated hash, so each is read.
    let refused = |code: &str, kind: &str, message: &str| {
        let output = scratch.here(&["fetch", "app"]);
        assert_error(&output, code, message);
        assert!(
            stderr(&output).contains(&format!(
                "{}:6:1: error[{code}]",
                native("app/Tsuzuri.toml")
            )),
            "{}",
            stderr(&output)
        );
        assert_eq!(kinds(&scratch.here(&["fetch", "app", "--json"])), [kind]);
        assert!(!tzlib_store(&scratch, &other).exists(), "{message}");
        assert_eq!(store_entries(&scratch), ["tzlib"], "{message}");
        assert_eq!(fs::read_to_string(&lock).unwrap(), expected, "{message}");
    };
    let mut damaged = good.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    fs::write(&file, &damaged).unwrap();
    refused(
        "E2007",
        "tzlib_checksum_mismatch",
        "the .tzlib does not match its archive SHA-256",
    );
    fs::write(&file, "not a .tzlib\n").unwrap();
    refused(
        "E2007",
        "tzlib_invalid",
        "the .tzlib is not valid: the file is shorter than its header",
    );
    fs::File::create(&file)
        .unwrap()
        .set_len((64 << 20) + 1)
        .unwrap();
    refused("E1017", "tzlib_too_large", "at most 67108864 bytes");
    fs::remove_file(&file).unwrap();
    refused(
        "E2007",
        "tzlib_download_failed",
        &format!("cannot get the .tzlib at {url}: "),
    );
    fs::create_dir(&file).unwrap();
    refused(
        "E2007",
        "tzlib_download_failed",
        &format!("cannot get the .tzlib at {url}: it is not a regular file"),
    );
    fs::remove_dir(&file).unwrap();
    #[cfg(unix)]
    {
        let real = scratch.path("dist/real.tzlib");
        fs::write(&real, &good).unwrap();
        std::os::unix::fs::symlink(&real, &file).unwrap();
        refused("E2007", "tzlib_download_failed", "it is not a regular file");
        fs::remove_file(&file).unwrap();
        // A file that this user may not read (the administrator may read any file).
        use std::os::unix::fs::PermissionsExt;
        fs::write(&file, &good).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&file).is_err() {
            refused(
                "E2007",
                "tzlib_download_failed",
                &format!("cannot get the .tzlib at {url}: Permission denied"),
            );
        }
        fs::remove_file(&file).unwrap();
    }

    // The package rules of a dependency hold: the key is the name of the package in the file.
    fs::write(&file, &good).unwrap();
    entry("geometry", &url, &sha256);
    assert_error(
        &scratch.here(&["fetch", "app"]),
        "E1011",
        "dependency key must match the dependency package name",
    );
    // A `.tzlib` that a url names has no directory, so its manifest names no path.
    let (inner_url, inner_sha256) = dist(&scratch, "inner", "1.0.0", &[], &value(1));
    let outer_manifest = |dependency: &str| {
        format!("[package]\nname = \"outer\"\nversion = \"1.0.0\"\n[dependencies]\n{dependency}\n")
    };
    let outer = |dependency: &str| {
        let manifest = outer_manifest(dependency);
        let files = [("Tsuzuri.toml", manifest.as_str()), ("Value.tz", POINT)];
        let path = scratch.path("dist/outer-1.0.0.tzlib");
        fs::write(&path, reference_tzlib(&files, None)).unwrap();
        entry("outer", &file_url(&path), &sha256_of(&files));
    };
    outer("inner = { path = \"inner-1.0.0.tzlib\" }");
    let output = scratch.here(&["fetch", "app"]);
    assert_error(
        &output,
        "E1011",
        "a .tzlib that a url names can declare only version requirements and tzlib url dependencies",
    );
    assert!(
        stderr(&output).contains(&format!("{}:6:1: error[E1011]", native("app/Tsuzuri.toml"))),
        "{}",
        stderr(&output)
    );
    // It may name another `.tzlib` by url, which is locked with it.
    outer(&format!(
        "inner = {{ tzlib = \"{inner_url}\", sha256 = \"{inner_sha256}\" }}"
    ));
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> Outer::Value.value() as i32\n",
    );
    assert_success(&scratch.here(&["fetch", "app"]));
    let entries = parse_lock(&fs::read_to_string(&lock).unwrap(), 0).unwrap();
    assert_eq!(
        entries.keys().collect::<Vec<_>>(),
        [&lock_key("inner", None), &lock_key("outer", None)]
    );
    // A package with such a dependency can itself be written as a `.tzlib`.
    assert_success(&scratch.here(&["build", "app", "--emit", "tzlib"]));
    assert!(scratch.path("app/app.tzlib").is_file());
    assert_eq!(
        entries[&lock_key("inner", None)].source,
        IndexEntrySource::Tzlib { url: inner_url }
    );
    assert_error(
        &scratch.here(&["run", "app"]),
        "E2005",
        "program exited with code 42",
    );
}

/// `https://` urls go to curl, and only `fetch` runs it.
// The stand-in for curl is a shell script, so this test is for Unix hosts.
#[cfg(unix)]
#[test]
fn https_tzlib_urls_are_downloaded_by_curl_and_only_by_fetch() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("tzlib-curl");
    // The stand-in writes its arguments to `curl.log`, one per line and `==` after each run,
    // and serves the files of `served` by the last segment of the url, as a server at any
    // host would.
    let log = scratch.path("curl.log");
    let served = scratch.path("served");
    fs::create_dir_all(&served).unwrap();
    let curl = scratch.path("bin/curl");
    scratch.write(
        "bin/curl",
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" '==' >> '{}'\nfor url; do :; done\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"-o\" ]; then output=\"$2\"; fi\n  shift\ndone\nfile='{}'/\"${{url##*/}}\"\nif [ -f \"$file\" ]; then\n  if [ \"$output\" = \"-\" ]; then cat \"$file\"; else cp \"$file\" \"$output\"; fi\nelse\n  echo 'curl: (22) The requested URL returned error: 404' >&2\n  exit 22\nfi\n",
            log.display(),
            served.display()
        ),
    );
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let environment: &[(&str, &Path)] = &[("TSUZURI_CURL", &curl)];
    let serve = |name: &str, version: &str, dependency: &str| {
        let manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"{version}\"\n[dependencies]\n{dependency}"
        );
        let files = [("Tsuzuri.toml", manifest.as_str()), ("Point.tz", POINT)];
        let file = format!("{name}-{version}.tzlib");
        fs::write(served.join(&file), reference_tzlib(&files, None)).unwrap();
        (
            format!("https://example.org/dist/{file}"),
            sha256_of(&files),
        )
    };
    let entry = |name: &str, url: &str, sha256: &str| {
        scratch.write(
            "app/Tsuzuri.toml",
            &app_manifest(&format!(
                "{name} = {{ tzlib = \"{url}\", sha256 = \"{sha256}\" }}\n"
            )),
        );
    };
    let runs = || {
        fs::read_to_string(&log)
            .unwrap_or_default()
            .split("==\n")
            .filter(|run| !run.is_empty())
            .map(|run| run.lines().map(str::to_owned).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    let (url, sha256) = serve("geometry-core", "0.1.0", "");
    entry("geometry-core", &url, &sha256);
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> GeometryCore::Point.value() as i32\n",
    );
    assert_success(&scratch.here_with(&["fetch", "app"], environment));
    // One run, with exactly these arguments: the url as it is written, https only, also after
    // at most five redirects, a failure for an HTTP error, the size limit of a `.tzlib`, and a
    // file in a temporary directory of the package store, which is gone afterwards.
    let arguments = runs();
    assert_eq!(arguments.len(), 1, "{arguments:?}");
    let arguments = &arguments[0];
    assert_eq!(
        arguments[..],
        [
            "--globoff",
            "--proto",
            "=https",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--max-redirs",
            "5",
            "--connect-timeout",
            "30",
            "--speed-limit",
            "1",
            "--speed-time",
            "60",
            "--max-filesize",
            "67108864",
            "-o",
            "-",
            &url,
        ]
    );
    assert_eq!(store_entries(&scratch), ["tzlib"]);
    assert_eq!(
        fs::read_to_string(scratch.path("app/Tsuzuri.lock")).unwrap(),
        format!(
            "{{\n  \"format\": 3,\n  \"packages\": [\n    {{\n      \"name\": \"geometry-core\",\n      \"tzlib\": \"{url}\",\n      \"sha256\": \"{sha256}\"\n    }}\n  ]\n}}\n"
        )
    );
    // No other command runs curl, and neither does a `fetch` that finds the content in the store.
    let docs = scratch.path("docs");
    let ir = scratch.path("app.ll");
    for arguments in [
        vec!["check", "app"],
        vec!["doc", "app", "-o", docs.to_str().unwrap()],
        vec!["build", "app", "--emit", "llvm", "-o", ir.to_str().unwrap()],
        vec!["test", "app", "--list"],
        vec!["fetch", "app"],
    ] {
        assert_success(&scratch.here_with(&arguments, environment));
        assert_eq!(runs().len(), 1, "{arguments:?} ran curl");
    }
    assert_error(
        &scratch.here_with(&["run", "app"], environment),
        "E2005",
        "program exited with code 42",
    );
    assert_eq!(runs().len(), 1);

    // `[1-3]` in a url is a part of the name and one download, not curl's pattern for three:
    // the first argument turns the patterns off, and the url arrives as it is written.
    let ranges = [
        (
            "Tsuzuri.toml",
            "[package]\nname = \"ranges\"\nversion = \"1.0.0\"\n",
        ),
        ("Point.tz", POINT),
    ];
    fs::write(served.join("n[1-3].tzlib"), reference_tzlib(&ranges, None)).unwrap();
    let pattern = "https://example.org/dist/n[1-3].tzlib";
    entry("ranges", pattern, &sha256_of(&ranges));
    assert_success(&scratch.here_with(&["fetch", "app"], environment));
    let arguments = runs();
    assert_eq!(arguments.len(), 2, "{arguments:?}");
    assert_eq!(arguments[1].first().map(String::as_str), Some("--globoff"));
    assert_eq!(arguments[1].last().map(String::as_str), Some(pattern));

    // What curl reports is the reason of the failure, and nothing stays in the store.
    let missing = "https://example.org/dist/missing-1.0.0.tzlib";
    entry("missing", missing, &sha256);
    fs::remove_dir_all(tzlib_store(&scratch, &sha256)).unwrap();
    let output = scratch.here_with(&["fetch", "app"], environment);
    assert_error(
        &output,
        "E2007",
        &format!(
            "cannot get the .tzlib at {missing}: curl: (22) The requested URL returned error: 404; check the url and network access"
        ),
    );
    assert_eq!(
        kinds(&scratch.here_with(&["fetch", "app", "--json"], environment)),
        ["tzlib_download_failed"]
    );
    let absent = scratch.path("bin/absent");
    let output = scratch.here_with(&["fetch", "app"], &[("TSUZURI_CURL", &absent)]);
    assert_error(
        &output,
        "E2007",
        &format!("cannot get the .tzlib at {missing}: curl did not start ("),
    );
    assert!(
        stderr(&output).contains("install curl or set TSUZURI_CURL to it"),
        "{}",
        stderr(&output)
    );
    // A file with another content than the stated one is a valid `.tzlib`, and still not stored.
    let (other_url, other_sha256) = serve("other", "1.0.0", "");
    entry("other", &other_url, &sha256);
    assert_error(
        &scratch.here_with(&["fetch", "app"], environment),
        "E2007",
        &format!(
            "the .tzlib at {other_url} has the content sha256 {other_sha256} but the dependency 'other' states {sha256}"
        ),
    );
    assert!(!tzlib_store(&scratch, &other_sha256).exists());
    assert!(!tzlib_store(&scratch, &sha256).exists());
    assert_eq!(store_entries(&scratch), ["tzlib"]);

    // A `.tzlib` that came over https cannot make the build read a local file.
    let (inner_url, inner_sha256) = dist(&scratch, "inner", "1.0.0", &[], &value(1));
    let (outer_url, outer_sha256) = serve(
        "outer",
        "1.0.0",
        &format!("inner = {{ tzlib = \"{inner_url}\", sha256 = \"{inner_sha256}\" }}\n"),
    );
    entry("outer", &outer_url, &outer_sha256);
    let output = scratch.here_with(&["fetch", "app", "--json"], environment);
    assert_eq!(kinds(&output), ["file_url_after_https"]);
    assert_error(
        &scratch.here_with(&["fetch", "app"], environment),
        "E2007",
        "package 'outer' was fetched over https and cannot use the file:// url of 'inner'",
    );
    assert!(!tzlib_store(&scratch, &inner_sha256).exists());
}

#[cfg(unix)]
#[test]
fn https_tzlib_download_stops_unbounded_stream_and_reports_timeout() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("tzlib-curl-limits");
    let pid_file = scratch.path("curl.pid");
    let endless = scratch.path("bin/curl-endless");
    // Ignores `--max-filesize` and writes indefinitely to stdout, replacing the shell with `cat`.
    scratch.write(
        "bin/curl-endless",
        &format!(
            "#!/bin/sh\necho $$ > '{}'\nexec cat /dev/zero\n",
            pid_file.display()
        ),
    );
    fs::set_permissions(&endless, fs::Permissions::from_mode(0o755)).unwrap();
    let sha256 = "0".repeat(64);
    let url = "https://example.org/dist/endless.tzlib";
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(&format!(
            "endless = {{ tzlib = \"{url}\", sha256 = \"{sha256}\" }}\n"
        )),
    );
    scratch.write("app/Main.tz", "def main :: unit -> i32 = \\() -> 0\n");

    let output = scratch.here_with(&["fetch", "app"], &[("TSUZURI_CURL", &endless)]);
    assert_error(
        &output,
        "E1017",
        "the .tzlib exceeds a limit of this compiler: a .tzlib has at most 67108864 bytes",
    );
    assert_eq!(
        kinds(&scratch.here_with(&["fetch", "app", "--json"], &[("TSUZURI_CURL", &endless)])),
        ["tzlib_too_large"]
    );
    // No temporary directory or file stays in the package store.
    assert_eq!(store_entries(&scratch), ["tzlib"]);
    assert!(!tzlib_store(&scratch, &sha256).exists());
    // Wait() reaped the stand-in after killing it.
    let pid = fs::read_to_string(&pid_file).unwrap().trim().to_owned();
    assert!(
        !std::process::Command::new("kill")
            .args(["-0", &pid])
            .status()
            .unwrap()
            .success(),
        "stand-in pid {pid} is still alive"
    );

    let stalled = scratch.path("bin/curl-stalled");
    scratch.write(
        "bin/curl-stalled",
        "#!/bin/sh\necho 'curl: (28) Operation too slow. Less than 1 bytes/sec transferred the last 60 seconds' >&2\nexit 28\n",
    );
    fs::set_permissions(&stalled, fs::Permissions::from_mode(0o755)).unwrap();
    let output = scratch.here_with(&["fetch", "app"], &[("TSUZURI_CURL", &stalled)]);
    assert_error(
        &output,
        "E2007",
        &format!(
            "cannot get the .tzlib at {url}: curl: (28) Operation too slow. Less than 1 bytes/sec transferred the last 60 seconds; check the url and network access"
        ),
    );
    assert_eq!(
        kinds(&scratch.here_with(&["fetch", "app", "--json"], &[("TSUZURI_CURL", &stalled)])),
        ["tzlib_download_failed"]
    );

    let too_big = scratch.path("bin/curl-max-filesize");
    scratch.write("bin/curl-max-filesize", "#!/bin/sh\nexit 63\n");
    fs::set_permissions(&too_big, fs::Permissions::from_mode(0o755)).unwrap();
    let output = scratch.here_with(&["fetch", "app"], &[("TSUZURI_CURL", &too_big)]);
    assert_error(
        &output,
        "E1017",
        "the .tzlib exceeds a limit of this compiler: a .tzlib has at most 67108864 bytes",
    );
    assert_eq!(
        kinds(&scratch.here_with(&["fetch", "app", "--json"], &[("TSUZURI_CURL", &too_big)])),
        ["tzlib_too_large"]
    );
}

#[test]
fn publish_prints_tzlib_index_entries() {
    let scratch = Scratch::new("publish-tzlib");
    let mut registry = RegistryFixture::new(&scratch);
    registry.publish("delta", "1.0.0", &[], &value(1));
    let index_rev = registry.commit_index();
    let index = registry.index.url();
    let manifest = format!(
        "[package]\nname = \"gamma\"\nversion = \"1.2.0\"\n\n[dependencies]\ndelta = {{ version = \"1.0.0\" }}\n\n[registry]\nindex = \"{index}\"\nrev = \"{index_rev}\"\n"
    );
    let source = "def value :: i64\nfn value = Delta::Value.value() + 1\n";
    let deep = "def deep :: i64\nfn deep = 2\n";
    scratch.write("gamma/Tsuzuri.toml", &manifest);
    scratch.write("gamma/Value.tz", source);
    scratch.write("gamma/Sub/Deep.tz", deep);
    scratch.write("gamma/README.md", "not part of the package\n");
    assert_success(&scratch.here(&["fetch", "gamma"]));
    let url = "https://example.org/releases/gamma-1.2.0.tzlib";
    let sha256 = sha256_of(&[
        ("Tsuzuri.toml", &manifest),
        ("Value.tz", source),
        ("Sub/Deep.tz", deep),
    ]);
    let entry = format!(
        "{{\n  \"version\": \"1.2.0\",\n  \"tzlib\": \"{url}\",\n  \"sha256\": \"{sha256}\",\n  \"dependencies\": {{\n    \"delta\": \"1.0.0\"\n  }}\n}}\n"
    );
    // The entry of the package directory, of the directory with the file that was built from
    // it, and of that file where the lockfile of the package is: the same in all three.
    assert_success(&scratch.here(&["build", "gamma", "--emit", "tzlib"]));
    let built = native("gamma/gamma.tzlib");
    for arguments in [
        vec!["publish", "gamma", "--tzlib-url", url],
        vec!["publish", "gamma", "--tzlib-url", url, "--tzlib", &built],
        vec![
            "publish",
            "--tzlib",
            &built,
            "--tzlib-url",
            url,
            "gamma",
            "--json",
        ],
        vec!["publish", &built, "--tzlib-url", url],
    ] {
        let output = scratch.here(&arguments);
        assert_success(&output);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            entry,
            "{arguments:?}"
        );
        assert!(
            output.stderr.is_empty(),
            "{arguments:?}: {}",
            stderr(&output)
        );
    }
    // It downloads nothing and unpacks nothing: the store has what `fetch` put there for delta.
    assert_eq!(store_entries(&scratch), ["git"]);
    // The printed entry is what the index lists, so an application can resolve it.
    let file = scratch.path("dist/gamma-1.2.0.tzlib");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::copy(scratch.path("gamma/gamma.tzlib"), &file).unwrap();
    let local = file_url(&file);
    let output = scratch.here(&["publish", "gamma", "--tzlib-url", &local]);
    assert_success(&output);
    registry.versions.insert(
        "gamma".to_owned(),
        vec![
            String::from_utf8(output.stdout)
                .unwrap()
                .trim_end()
                .to_owned(),
        ],
    );
    let index_rev = registry.commit_index();
    registry_app(&scratch, &index, Some(&index_rev), &[("gamma", "1.2.0")]);
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (Gamma::Value.value() + Gamma::Sub::Deep.deep()) as i32\n",
    );
    assert_success(&scratch.here(&["fetch", "app"]));
    assert_error(
        &scratch.here(&["run", "app"]),
        "E2005",
        "program exited with code 4",
    );
    // A `.tzlib` with version requirements needs the lockfile of its directory.
    let output = scratch.here(&["publish", file.to_str().unwrap(), "--tzlib-url", url]);
    assert_error(
        &output,
        "E2007",
        "Tsuzuri.lock is missing; run tsuzuri fetch",
    );
    // A file that was not built from the directory as it is now is not published.
    scratch.write(
        "gamma/Value.tz",
        "def value :: i64\nfn value = Delta::Value.value() + 2\n",
    );
    let output = scratch.here(&[
        "publish",
        "gamma",
        "--tzlib-url",
        url,
        "--tzlib",
        &built,
        "--json",
    ]);
    assert_eq!(kinds(&output), ["published_package_mismatch"]);
    assert_error(
        &scratch.here(&["publish", "gamma", "--tzlib-url", url, "--tzlib", &built]),
        "E2007",
        &format!("does not match {built} (sha256 "),
    );
    scratch.write("gamma/Value.tz", source);
    // A package that does not check, and one that a registry cannot list.
    scratch.write("gamma/Broken.tz", "def broken :: i64\nfn broken = false\n");
    let output = scratch.here(&["publish", "gamma", "--tzlib-url", url]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("error[E1003]"),
        "{}",
        stderr(&output)
    );
    fs::remove_file(scratch.path("gamma/Broken.tz")).unwrap();
    scratch.write(
        "local/Tsuzuri.toml",
        "[package]\nname = \"local\"\nversion = \"0.1.0\"\n",
    );
    scratch.write("local/Value.tz", &value(3));
    for (replacement, code, message) in [
        (
            manifest.replace("version = \"1.2.0\"", "version = \"1.2\""),
            "E1011",
            "a published package needs [package] version in MAJOR.MINOR.PATCH form",
        ),
        (
            manifest.replace(
                "[dependencies]\n",
                "[dependencies]\nlocal = { path = \"../local\" }\n",
            ),
            "E1011",
            "a published package can depend only on registry packages; 'local' is a path or git dependency",
        ),
        (
            format!("{manifest}\n[native]\nlibraries = [\"m\"]\n"),
            "E2000",
            "a published package cannot declare [native] link settings",
        ),
    ] {
        scratch.write("gamma/Tsuzuri.toml", &replacement);
        assert_error(
            &scratch.here(&["publish", "gamma", "--tzlib-url", url]),
            code,
            message,
        );
    }
    scratch.write("gamma/Tsuzuri.toml", &manifest);
    let usage = "publish takes one package directory, --git URL, --rev COMMIT, and optionally --json, or one package directory or .tzlib, --tzlib-url URL, and optionally --tzlib FILE and --json";
    let plain = scratch.path("plain");
    fs::create_dir_all(&plain).unwrap();
    for (arguments, message) in [
        (vec!["publish", "gamma", "--tzlib", &built], usage),
        (vec!["publish", "--tzlib-url", url], usage),
        (
            vec!["publish", "gamma", "--tzlib-url", url, "--tzlib-url", url],
            usage,
        ),
        (vec!["publish", "gamma", "--tzlib-url"], usage),
        (
            vec![
                "publish",
                "gamma",
                "--tzlib-url",
                url,
                "--tzlib",
                &built,
                "extra",
            ],
            usage,
        ),
        (
            vec![
                "publish",
                "gamma",
                "--tzlib-url",
                url,
                "--git",
                "https://example.org/g.git",
                "--rev",
                REV,
            ],
            "--tzlib-url cannot be combined with --git and --rev: an index entry names a commit or a .tzlib",
        ),
        (
            vec!["publish", "gamma", "--tzlib-url", url, "--rev", REV],
            "--tzlib-url cannot be combined with --git and --rev: an index entry names a commit or a .tzlib",
        ),
        (
            vec![
                "publish",
                "gamma",
                "--tzlib-url",
                "http://example.org/gamma-1.2.0.tzlib",
            ],
            TZLIB_URL_RULE,
        ),
        (
            vec![
                "publish",
                "gamma",
                "--tzlib-url",
                "https://example.org/gamma-1.2.0.zip",
            ],
            TZLIB_URL_RULE,
        ),
        (
            vec!["publish", plain.to_str().unwrap(), "--tzlib-url", url],
            "publish requires a Tsuzuri.toml in the package directory",
        ),
        (
            vec![
                "publish",
                &built,
                "--git",
                "https://example.org/g.git",
                "--rev",
                REV,
            ],
            "publish requires a Tsuzuri.toml in the package directory",
        ),
    ] {
        let output = scratch.here(&arguments);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{arguments:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains(&format!("error[E2000]: {message}")),
            "{arguments:?}: {}",
            stderr(&output)
        );
    }
}

/// E30: the module `Value.tz` of an incompatible pair of versions of `common`. Both declare a
/// record `Token`, its `Display` instance, an exported function `helper`, and a constructor,
/// with different fields and results: `helper` adds `increment`.
fn common_one(increment: i64) -> String {
    format!(
        "record Token {{ v1: i64 }}\n\ninstance Display<Token> {{\n    fn display token = $\"v1:{{token.v1}}\"\n}}\n\nexport def helper :: i64 -> i64\nfn helper value = value + {increment}\n\ndef make :: i64 -> Token\nfn make value = Token {{ v1: value }}\n"
    )
}

const COMMON_TWO: &str = "record Token { v2: string }\n\ninstance Display<Token> {\n    fn display token = $\"v2:{token.v2}\"\n}\n\nexport def helper :: i64 -> i64\nfn helper value = value + 2\n\ndef make :: own string -> Token\nfn make value = Token { v2: value }\n";

/// A library above `common` 1.x: a token whose field is `helper 10`, and how it is shown.
const ABOVE_ONE: &str = "def token :: unit -> Common::Value.Token\nfn token _unit = Common::Value.make (Common::Value.helper 10)\n\ndef show :: ref Common::Value.Token -> string\nfn show token = Display.display token\n";

/// A library above `common` 2.x, which writes the same names as [`ABOVE_ONE`] for other types.
const ABOVE_TWO: &str = "def token :: unit -> Common::Value.Token\nfn token _unit = Common::Value.make \"two\"\n\ndef show :: ref Common::Value.Token -> string\nfn show token = Display.display token\n\ndef bump :: i64 -> i64\nfn bump value = Common::Value.helper value\n";

/// An application above both libraries: 42 when each library shows its own token with the
/// instance of its own `common` (`first` is what `lib-a` shows) and `helper` is the one of 2.x.
fn diamond_main(first: &str, extra: &str, condition: &str) -> String {
    format!(
        "def main :: unit -> i32 = \\() -> {{\n    let a = LibA::Value.token ();\n    let b = LibB::Value.token ();\n    let first = LibA::Value.show (ref a);\n    let second = LibB::Value.show (ref b);\n{extra}    if first == \"{first}\" && second == \"v2:two\"{condition} {{ (LibB::Value.bump 40) as i32 }} else {{ 1 }}\n}}\n"
    )
}

/// The IR of the project in `directory` of `scratch`.
fn llvm_ir(scratch: &Scratch, directory: &str, environment: &[(&str, &Path)]) -> String {
    let output = scratch.path(&format!("{directory}.ll"));
    assert_success(&scratch.here_with(
        &[
            "build",
            directory,
            "--emit",
            "llvm",
            "-o",
            output.to_str().unwrap(),
        ],
        environment,
    ));
    fs::read_to_string(&output).unwrap()
}

/// E30: libraries that require incompatible versions of one package build together. Each
/// compatibility series is a package of its own, with its own types, instances and symbols, and
/// the requirements of one series still share one version.
#[test]
fn incompatible_versions_of_a_package_coexist_through_the_registry() {
    let scratch = Scratch::new("series-registry");
    let mut registry = RegistryFixture::new(&scratch);
    let one = registry.publish("common", "1.2.0", &[], &common_one(1));
    let later = registry.publish("common", "1.3.0", &[], &common_one(3));
    let two = registry.publish("common", "2.0.0", &[], COMMON_TWO);
    let lib_a = registry.publish("lib-a", "1.0.0", &[("common", "1.2.0")], ABOVE_ONE);
    let lib_b = registry.publish("lib-b", "1.0.0", &[("common", "2.0.0")], ABOVE_TWO);
    let lib_c = registry.publish(
        "lib-c",
        "1.0.0",
        &[("common", "1.3.0")],
        "def token :: unit -> Common::Value.Token\nfn token _unit = Common::Value.make 7\n",
    );
    let index_rev = registry.commit_index();
    let index = registry.index.url();
    let url = |name: &str| registry.repositories[name].url();
    let lock = scratch.path("app/Tsuzuri.lock");
    let entry = |name: &'static str, version: &'static str, package: &(String, String)| {
        (
            name,
            version,
            url(name),
            package.0.clone(),
            package.1.clone(),
        )
    };
    let expect_lock = |entries: &[(&str, &str, String, String, String)]| {
        let entries: Vec<_> = entries
            .iter()
            .map(|(name, version, url, rev, sha256)| {
                (
                    *name,
                    Some(*version),
                    url.as_str(),
                    rev.as_str(),
                    sha256.as_str(),
                )
            })
            .collect();
        assert_eq!(fs::read_to_string(&lock).unwrap(), lock_json(3, &entries));
    };

    // lib-a requires common 1.2.0 and lib-b common 2.0.0: both are fetched and locked.
    registry_app(
        &scratch,
        &index,
        Some(&index_rev),
        &[("lib-a", "1.0.0"), ("lib-b", "1.0.0")],
    );
    scratch.write("app/Main.tz", &diamond_main("v1:11", "", ""));
    assert_success(&scratch.here(&["fetch", "app"]));
    expect_lock(&[
        entry("common", "1.2.0", &one),
        entry("common", "2.0.0", &two),
        entry("lib-a", "1.0.0", &lib_a),
        entry("lib-b", "1.0.0", &lib_b),
    ]);
    assert_success(&scratch.here(&["check", "app"]));
    assert_error(
        &scratch.here(&["run", "app"]),
        "E2005",
        "program exited with code 42",
    );
    // The declarations of each version have their own symbols, and no dependency exports its
    // `export def` to the host.
    let ir = llvm_ir(&scratch, "app", &[]);
    for expected in [
        "%tz.record.1_2_0_common.Common.Value.Token = type { i64 }",
        "%tz.record.2_0_0_common.Common.Value.Token = type {",
        "@tz.fn.1_2_0_common.Common.Value.helper(",
        "@tz.fn.2_0_0_common.Common.Value.helper(",
        "@tz.fn.LibA.Value.token(",
    ] {
        assert!(ir.contains(expected), "{expected}: {ir}");
    }
    assert!(!ir.contains("tz_helper"), "{ir}");
    assert_eq!(ir, llvm_ir(&scratch, "app", &[]), "the IR is deterministic");

    // lib-c requires common 1.3.0: the 1.x series has one version, which lib-a uses too, so a
    // token of lib-c is a token of lib-a. `helper` of 1.3.0 adds 3.
    registry_app(
        &scratch,
        &index,
        Some(&index_rev),
        &[("lib-a", "1.0.0"), ("lib-b", "1.0.0"), ("lib-c", "1.0.0")],
    );
    scratch.write(
        "app/Main.tz",
        &diamond_main(
            "v1:13",
            "    let c = LibC::Value.token ();\n    let third = LibA::Value.show (ref c);\n",
            " && third == \"v1:7\"",
        ),
    );
    assert_success(&scratch.here(&["fetch", "app"]));
    expect_lock(&[
        entry("common", "1.3.0", &later),
        entry("common", "2.0.0", &two),
        entry("lib-a", "1.0.0", &lib_a),
        entry("lib-b", "1.0.0", &lib_b),
        entry("lib-c", "1.0.0", &lib_c),
    ]);
    assert_error(
        &scratch.here(&["run", "app"]),
        "E2005",
        "program exited with code 42",
    );
    let ir = llvm_ir(&scratch, "app", &[]);
    assert!(ir.contains("%tz.record.1_3_0_common.Common.Value.Token = type { i64 }"));
    assert!(!ir.contains("1_2_0_common"), "{ir}");

    // The types of the two series are different types, and the message names their packages.
    let main = fs::read_to_string(scratch.path("app/Main.tz")).unwrap();
    scratch.write(
        "app/Main.tz",
        &main.replace("LibB::Value.show (ref b)", "LibB::Value.show (ref a)"),
    );
    let output = scratch.here(&["check", "app"]);
    assert_error(
        &output,
        "E1003",
        "expected Common::Value.Token (package common 2.0.0), found Common::Value.Token (package common 1.3.0)",
    );
    assert!(!stderr(&output).contains("_common"), "{}", stderr(&output));

    // The application did not write `common` in its [dependencies], so it cannot name it: not
    // by a namespace path, by `using`, or by a bare type name.
    for (line, code, message) in [
        (
            "def named :: ref Common::Value.Token -> i64 = \\_ -> 1\n",
            "E1004",
            "unknown record, union, or type alias 'Common::Value.Token'",
        ),
        (
            "def bare :: ref Token -> i64 = \\_ -> 1\n",
            "E1004",
            "unknown record, union, or type alias 'Token'",
        ),
        (
            "def called :: unit -> i64 = \\_ -> Common::Value.helper 1\n",
            "E1002",
            "unknown value 'Common::Value'",
        ),
    ] {
        scratch.write("app/Main.tz", &format!("{line}{main}"));
        assert_error(&scratch.here(&["check", "app"]), code, message);
    }
    scratch.write("app/Main.tz", &format!("using Common\n\n{main}"));
    assert_error(
        &scratch.here(&["check", "app"]),
        "E1011",
        "using 'Common' names no namespace with modules",
    );

    // With both versions in its own [dependencies], under two keys and two namespaces, the
    // application names both: 5 + 1 from `helper` of 1.3.0... and the tokens go to the libraries.
    let manifest = fs::read_to_string(scratch.path("app/Tsuzuri.toml")).unwrap();
    scratch.write(
        "app/Tsuzuri.toml",
        &manifest.replace(
            "[dependencies]\n",
            "[dependencies]\ncommon-one = { package = \"common\", version = \"1.2.0\", namespace = \"CommonOne\" }\ncommon-two = { package = \"common\", version = \"2.0.0\", namespace = \"Acme::CommonTwo\", capabilities = [] }\n",
        ),
    );
    scratch.write(
        "app/Main.tz",
        "using Acme::CommonTwo\n\ndef main :: unit -> i32 = \\() -> {\n    let one: CommonOne::Value.Token = CommonOne::Value.make (CommonOne::Value.helper 5);\n    let two: Value.Token = Value.make \"x\";\n    let first = LibA::Value.show (ref one);\n    let second = LibB::Value.show (ref two);\n    if first == \"v1:8\" && second == \"v2:x\" { (Value.helper 40) as i32 } else { 1 }\n}\n",
    );
    assert_success(&scratch.here(&["fetch", "app"]));
    expect_lock(&[
        entry("common", "1.3.0", &later),
        entry("common", "2.0.0", &two),
        entry("lib-a", "1.0.0", &lib_a),
        entry("lib-b", "1.0.0", &lib_b),
        entry("lib-c", "1.0.0", &lib_c),
    ]);
    assert_error(
        &scratch.here(&["run", "app"]),
        "E2005",
        "program exited with code 42",
    );

    // The tools tell the two packages apart, and none shows the segment that separates their
    // module keys inside the compiler.
    let audit = scratch.here(&["audit", "app"]);
    assert_success(&audit);
    let audit = String::from_utf8_lossy(&audit.stdout).into_owned();
    let (first, second) = (
        audit.find("package common 1.3.0 (dependency)").unwrap(),
        audit.find("package common 2.0.0 (dependency)").unwrap(),
    );
    assert!(first < second, "{audit}");
    // The entry of `common-two` has `capabilities`, so the policy is enforced, and each version
    // has the edges of the packages that depend on it.
    assert!(
        audit.starts_with("audit: app 0.1.0\npolicy: enforced\npackages: 6\n"),
        "{audit}"
    );
    for edges in [
        "package common 1.3.0 (dependency)\n  allowed: none\n  granted: app: none; lib-a: none; lib-c: none\n",
        "package common 2.0.0 (dependency)\n  allowed: none\n  granted: app: none; lib-b: none\n",
    ] {
        assert!(audit.contains(edges), "{audit}");
    }
    let graph = scratch.path("graph");
    let graph = graph.to_str().unwrap();
    assert_success(&scratch.here(&["kg", "build", "app", "--kg-dir", graph]));
    assert_success(&scratch.here(&["kg", "verify", "app", "--kg-dir", graph]));
    let nodes = scratch.here(&["kg", "export", "app", "--kg-dir", graph, "--nodes"]);
    assert_success(&nodes);
    let nodes = String::from_utf8_lossy(&nodes.stdout).into_owned();
    // The modules of both versions are there, each with its own id.
    let modules: Vec<&str> = nodes
        .lines()
        .filter(|line| line.contains("\"kind\":\"module\"") && line.contains("Common::Value"))
        .collect();
    assert_eq!(modules.len(), 2, "{nodes}");
    assert!(modules[0].contains("\"id\":\"Common::Value\""), "{nodes}");
    assert!(modules[1].contains("\"id\":\"Common::Value#2\""), "{nodes}");
    let pages = scratch.path("pages");
    assert_success(&scratch.here(&["doc", "app", "-o", pages.to_str().unwrap()]));
    let index_page = fs::read_to_string(pages.join("index.md")).unwrap();
    for title in [
        "- [Common::Value (package common 1.3.0)](Common.Value@common-1.3.0.md)\n",
        "- [Common::Value (package common 2.0.0)](Common.Value@common-2.0.0.md)\n",
    ] {
        assert!(index_page.contains(title), "{index_page}");
    }
    assert!(
        fs::read_to_string(pages.join("Common.Value@common-2.0.0.md"))
            .unwrap()
            .starts_with("# Common::Value (package common 2.0.0)\n"),
    );
    // A later check has no summary of the dependencies to rely on: it analyzes the whole program
    // again and says the same.
    for _ in 0..2 {
        let output = scratch.here(&["check", "app"]);
        assert_success(&output);
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
    }
    scratch.write(
        "app/Main.tz",
        &fs::read_to_string(scratch.path("app/Main.tz"))
            .unwrap()
            .replace("LibB::Value.show (ref two)", "LibB::Value.show (ref one)"),
    );
    assert_error(
        &scratch.here(&["check", "app"]),
        "E1003",
        "expected Common::Value.Token (package common 2.0.0), found Common::Value.Token (package common 1.3.0)",
    );
}

/// E30: the same diamond from `.tzlib` files alone. Each library names the `.tzlib` of its own
/// version of `common` by path; the application names the libraries, and no registry, lockfile
/// or package store is needed.
#[test]
fn incompatible_versions_of_a_package_coexist_as_vendored_tzlib_files() {
    let scratch = Scratch::new("series-vendor");
    let vendor = |file: &str, manifest: &str, source: &str| {
        let path = scratch.path(&format!("app/vendor/{file}"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            reference_tzlib(&[("Tsuzuri.toml", manifest), ("Value.tz", source)], None),
        )
        .unwrap();
    };
    let package = |name: &str, version: &str, dependencies: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"{version}\"\n[dependencies]\n{dependencies}"
        )
    };
    vendor(
        "common-1.2.0.tzlib",
        &package("common", "1.2.0", ""),
        &common_one(1),
    );
    vendor(
        "common-1.3.0.tzlib",
        &package("common", "1.3.0", ""),
        &common_one(3),
    );
    vendor(
        "common-2.0.0.tzlib",
        &package("common", "2.0.0", ""),
        COMMON_TWO,
    );
    vendor(
        "lib-a.tzlib",
        &package(
            "lib-a",
            "1.0.0",
            "common = { path = \"common-1.2.0.tzlib\" }\n",
        ),
        ABOVE_ONE,
    );
    vendor(
        "lib-b.tzlib",
        &package(
            "lib-b",
            "1.0.0",
            "common = { path = \"common-2.0.0.tzlib\" }\n",
        ),
        ABOVE_TWO,
    );
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(
            "lib-a = { path = \"vendor/lib-a.tzlib\" }\nlib-b = { path = \"vendor/lib-b.tzlib\" }\n",
        ),
    );
    scratch.write("app/Main.tz", &diamond_main("v1:11", "", ""));
    let none: &[(&str, &Path)] = &[("TSUZURI_CACHE_DIR", Path::new(""))];
    let mut ir = Vec::new();
    for environment in [&[][..], none] {
        assert_success(&scratch.here_with(&["check", "app"], environment));
        assert_error(
            &scratch.here_with(&["run", "app"], environment),
            "E2005",
            "program exited with code 42",
        );
        ir.push(llvm_ir(&scratch, "app", environment));
    }
    assert_eq!(ir[0], ir[1], "the IR with and without the package store");
    assert!(ir[0].contains("%tz.record.1_2_0_common.Common.Value.Token = type { i64 }"));
    assert!(ir[0].contains("@tz.fn.2_0_0_common.Common.Value.helper("));
    assert!(!scratch.path("app/Tsuzuri.lock").exists());

    // Libraries that state version requirements instead: the application names one `.tzlib`
    // for each series, the second one under a key and a namespace of its own, and uses both
    // itself. 1.3.0 stands for the requirement of 1.2.0, so `helper` adds 3.
    vendor(
        "lib-a.tzlib",
        &package("lib-a", "1.0.0", "common = { version = \"1.2.0\" }\n"),
        ABOVE_ONE,
    );
    vendor(
        "lib-b.tzlib",
        &package("lib-b", "1.0.0", "common = { version = \"2.0.0\" }\n"),
        ABOVE_TWO,
    );
    let provided = |second: &str| {
        scratch.write(
            "app/Tsuzuri.toml",
            &app_manifest(&format!(
                "common = {{ path = \"vendor/common-1.3.0.tzlib\" }}\n{second}lib-a = {{ path = \"vendor/lib-a.tzlib\" }}\nlib-b = {{ path = \"vendor/lib-b.tzlib\" }}\n"
            )),
        );
    };
    provided(
        "common-two = { package = \"common\", path = \"vendor/common-2.0.0.tzlib\", namespace = \"CommonTwo\" }\n",
    );
    scratch.write(
        "app/Main.tz",
        &diamond_main(
            "v1:13",
            "    let own = Common::Value.make 1;\n    let other = CommonTwo::Value.make \"y\";\n    let third = LibA::Value.show (ref own);\n    let fourth = LibB::Value.show (ref other);\n",
            " && third == \"v1:1\" && fourth == \"v2:y\"",
        ),
    );
    for environment in [&[][..], none] {
        assert_error(
            &scratch.here_with(&["run", "app"], environment),
            "E2005",
            "program exited with code 42",
        );
    }
    assert!(!scratch.path("app/Tsuzuri.lock").exists());
    // Two entries with one namespace are refused where the second one is written.
    provided("common-two = { package = \"common\", path = \"vendor/common-2.0.0.tzlib\" }\n");
    let output = scratch.here(&["check", "app"]);
    assert_error(
        &output,
        "E1011",
        "direct dependencies 'common' and 'common-two' both use namespace 'Common'; add namespace = \"...\" to one entry",
    );
    assert!(
        stderr(&output).contains(&format!("{}:7:1: error[E1011]", native("app/Tsuzuri.toml"))),
        "{}",
        stderr(&output)
    );
    // Without a `.tzlib` for the series of a requirement, the requirement is refused as before.
    provided("");
    assert_error(
        &scratch.here(&["check", "app"]),
        "E1011",
        "package 'common' is required at version 2.0.0 (by lib-b) but the root package provides version 1.3.0; provide common 2.0.0 or a later compatible version",
    );
    // A requirement of the application itself for a package that another of its entries names
    // as a `.tzlib` is that `.tzlib`, whatever the keys of the two entries are: 1 + 3 and 2 + 3
    // from `helper` of 1.3.0, under both namespaces.
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (Held::Value.helper 1 + Asked::Value.helper 2) as i32\n",
    );
    for (file, requirement) in [("a-common", "z-common"), ("z-common", "a-common")] {
        scratch.write(
            "app/Tsuzuri.toml",
            &app_manifest(&format!(
                "{file} = {{ package = \"common\", path = \"vendor/common-1.3.0.tzlib\", namespace = \"Held\" }}\n{requirement} = {{ package = \"common\", version = \"1.2.0\", namespace = \"Asked\" }}\n"
            )),
        );
        for environment in [&[][..], none] {
            assert_error(
                &scratch.here_with(&["run", "app"], environment),
                "E2005",
                "program exited with code 9",
            );
        }
    }
    assert!(!scratch.path("app/Tsuzuri.lock").exists());
    // Two files of one series of a name are one package too many: nothing tells them apart.
    provided(
        "common-old = { package = \"common\", path = \"vendor/common-1.2.0.tzlib\", namespace = \"CommonOld\" }\n",
    );
    assert_error(
        &scratch.here(&["check", "app"]),
        "E1011",
        "package name or namespace resolves to multiple roots",
    );
}

#[test]
fn coexisting_series_outputs_hide_instance_segments_and_mark_dependency_exports_false() {
    let scratch = Scratch::new("ga42-series-outputs");
    let make_common = |version: &str, base: i64| {
        let manifest = format!("[package]\nname = \"common\"\nversion = \"{version}\"\n");
        let printable = "class Printable<'a> {\n    def show :: 'a -> i64\n}\n";
        let value = format!(
            "record Token {{ n: i64 }}\nrecord Box<'a> {{ item: 'a }}\ninstance Common::Printable.Printable<Token> {{\n    fn show t = t.n\n}}\nexport def make :: i64 -> i64 = \\x -> x + {base}\ndef token :: i64 -> Token = \\x -> Token {{ n: x + {base} }}\ndef box_tok :: i64 -> Box<Token> = \\x -> Box {{ item: Token {{ n: x + {base} }} }}\n"
        );
        let dir = format!("build-common-{version}");
        scratch.write(&format!("{dir}/Tsuzuri.toml"), &manifest);
        scratch.write(&format!("{dir}/Printable.tt"), printable);
        scratch.write(&format!("{dir}/Value.tz"), &value);
        let out = format!("app/vendor/common-{version}.tzlib");
        assert_success(&scratch.here(&["build", &dir, "--emit", "tzlib", "-o", &out]));
    };
    make_common("1.2.0", 1);
    make_common("2.0.0", 3);
    make_common("0.9.0", 0);

    for (name, version, body) in [
        (
            "liba",
            "1.2.0",
            "def get :: unit -> i64 = \\() -> Common::Value.make 0\n",
        ),
        (
            "libb",
            "2.0.0",
            "def id_tok :: Common::Value.Token -> Common::Value.Token = \\t -> t\ndef get :: unit -> i64 = \\() -> (Common::Value.box_tok 0).item.n + Common::Printable.Printable.show (id_tok (Common::Value.token 0))\n",
        ),
    ] {
        let dir = format!("build-{name}");
        scratch.write(
            &format!("{dir}/Tsuzuri.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"1.0.0\"\n\n[dependencies]\ncommon = {{ path = \"common-{version}.tzlib\" }}\n"
            ),
        );
        fs::copy(
            scratch.path(&format!("app/vendor/common-{version}.tzlib")),
            scratch.path(&format!("{dir}/common-{version}.tzlib")),
        )
        .unwrap();
        scratch.write(&format!("{dir}/Api.tz"), body);
        assert_success(&scratch.here(&[
            "build",
            &dir,
            "--emit",
            "tzlib",
            "-o",
            &format!("app/vendor/{name}.tzlib"),
        ]));
    }
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(
            "liba = { path = \"vendor/liba.tzlib\" }\nlibb = { path = \"vendor/libb.tzlib\" }\n",
        ),
    );
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> (Liba::Api.get () + Libb::Api.get ()) as i32\n",
    );

    let kg_dir = scratch.path("kg-two");
    assert_success(&scratch.here_with(&["check", "app", "--kg"], &[("TSUZURI_KG_DIR", &kg_dir)]));
    assert_success(&scratch.here_with(&["kg", "verify", "app"], &[("TSUZURI_KG_DIR", &kg_dir)]));

    let nodes = fs::read_to_string(kg_dir.join("nodes.jsonl")).unwrap();
    let edges = fs::read_to_string(kg_dir.join("edges.jsonl")).unwrap();
    assert!(!nodes.contains("_common"), "{nodes}");
    assert!(!edges.contains("_common"), "{edges}");
    assert!(
        nodes.contains("\"origin\":\"dependency:common@1.2.0\""),
        "{nodes}"
    );
    assert!(
        nodes.contains("\"origin\":\"dependency:common@2.0.0\""),
        "{nodes}"
    );
    assert!(
        nodes.contains("\"id\":\"Common::Value.make\"")
            && nodes.contains("\"export\":false")
            && nodes.contains("\"signature\":\"export def make"),
        "{nodes}"
    );
    assert!(
        nodes.contains("\"id\":\"Common::Value#2.make#2\""),
        "{nodes}"
    );
    let node_ids: std::collections::BTreeSet<String> = nodes
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let parsed_edges: Vec<serde_json::Value> = edges
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        parsed_edges.iter().any(|edge| {
            edge["rel"] == "implements"
                && edge["from"] == "Common::Value#2.Token#2"
                && edge["to"] == "Common::Printable#2.Printable#2"
        }),
        "{edges}"
    );
    assert!(
        parsed_edges
            .iter()
            .any(|edge| { edge["rel"] == "uses_type" && edge["to"] == "Common::Value#2.Token#2" }),
        "{edges}"
    );
    for edge in &parsed_edges {
        let rel = edge["rel"].as_str().unwrap();
        let to = edge["to"].as_str().unwrap();
        if rel != "imports" && to.contains("::") && !to.starts_with("Std::") {
            assert!(node_ids.contains(to), "dangling edge target {to} in {edge}");
        }
    }
    let layout_second = fs::read_to_string(kg_dir.join("layout/Common.Value%232.jsonl")).unwrap();
    assert!(
        layout_second.contains("\"id\":\"Common::Value#2.Token#2\""),
        "{layout_second}"
    );
    assert!(
        layout_second.contains("\"id\":\"Common::Value#2.Box#2<Common::Value#2.Token#2>\""),
        "{layout_second}"
    );

    // Every KG filename avoids `_common`, and L1/facts/layout separate both series.
    let mut all_files = Vec::new();
    let mut stack = vec![kg_dir.clone()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                all_files.push(
                    path.strip_prefix(&kg_dir)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    assert!(
        all_files.iter().all(|path| !path.contains("_common")),
        "{all_files:?}"
    );
    assert!(
        all_files
            .iter()
            .any(|path| path == "brief/L1/Common.Value.md"),
        "{all_files:?}"
    );
    assert!(
        all_files
            .iter()
            .any(|path| path == "brief/L1/Common.Value%232.md"),
        "{all_files:?}"
    );
    assert!(
        all_files
            .iter()
            .any(|path| path == "facts/Common.Value.jsonl"),
        "{all_files:?}"
    );
    assert!(
        all_files
            .iter()
            .any(|path| path == "facts/Common.Value%232.jsonl"),
        "{all_files:?}"
    );
    assert!(
        all_files
            .iter()
            .any(|path| path == "layout/Common.Value.jsonl"),
        "{all_files:?}"
    );
    assert!(
        all_files
            .iter()
            .any(|path| path == "layout/Common.Value%232.jsonl"),
        "{all_files:?}"
    );

    let l0 = fs::read_to_string(kg_dir.join("brief/L0.md")).unwrap();
    assert!(!l0.contains("_common"), "{l0}");
    let l1_first = fs::read_to_string(kg_dir.join("brief/L1/Common.Value.md")).unwrap();
    let l1_second = fs::read_to_string(kg_dir.join("brief/L1/Common.Value%232.md")).unwrap();
    assert_eq!(l1_first.matches("record Token").count(), 1, "{l1_first}");
    assert_eq!(l1_second.matches("record Token").count(), 1, "{l1_second}");
    assert!(l1_second.starts_with("# Common::Value#2 "), "{l1_second}");

    // `tsuzuri doc` uses `Common.Value@common-<version>.md` for segmented packages.
    let docs_dir = scratch.path("docs-two");
    assert_success(&scratch.here(&["doc", "app", "-o", docs_dir.to_str().unwrap()]));
    let doc_names: Vec<String> = fs::read_dir(&docs_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        doc_names.iter().all(|name| !name.contains("_common")),
        "{doc_names:?}"
    );
    assert!(
        doc_names
            .iter()
            .any(|name| name == "Common.Value@common-1.2.0.md"),
        "{doc_names:?}"
    );
    assert!(
        doc_names
            .iter()
            .any(|name| name == "Common.Value@common-2.0.0.md"),
        "{doc_names:?}"
    );
    let index_md = fs::read_to_string(docs_dir.join("index.md")).unwrap();
    assert!(
        index_md.contains("Common.Value@common-1.2.0.md"),
        "{index_md}"
    );
    assert!(
        index_md.contains("Common.Value@common-2.0.0.md"),
        "{index_md}"
    );

    // `-g -O0 --emit llvm` replaces instance segments with `@common-<version>` in DISubprogram names.
    let ir_path = scratch.path("two.ll");
    assert_success(&scratch.here(&[
        "build",
        "app",
        "-g",
        "-O0",
        "--emit",
        "llvm",
        "-o",
        ir_path.to_str().unwrap(),
    ]));
    let ir = fs::read_to_string(&ir_path).unwrap();
    let subprograms: Vec<&str> = ir
        .lines()
        .filter(|line| line.contains("!DISubprogram(name:"))
        .collect();
    assert!(
        subprograms.iter().all(|line| !line.contains("_common")),
        "{subprograms:?}"
    );
    assert!(
        subprograms
            .iter()
            .any(|line| line.contains("name: \"Common.Value.make@common-1.2.0\"")),
        "{subprograms:?}"
    );
    assert!(
        subprograms
            .iter()
            .any(|line| line.contains("name: \"Common.Value.make@common-2.0.0\"")),
        "{subprograms:?}"
    );

    // Pluralized `incompatible_dependency_versions` for 2 and 3 versions.
    let libc_files = [
        (
            "Tsuzuri.toml",
            "[package]\nname = \"libc\"\nversion = \"1.0.0\"\n\n[dependencies]\ncommon = { version = \"3.0.0\" }\n",
        ),
        ("Api.tz", "def f :: i64 = 0\n"),
    ];
    fs::write(
        scratch.path("app/vendor/libc.tzlib"),
        reference_tzlib(&libc_files, None),
    )
    .unwrap();
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(
            "common-a = { package = \"common\", path = \"vendor/common-1.2.0.tzlib\", namespace = \"CA\" }\ncommon-b = { package = \"common\", path = \"vendor/common-2.0.0.tzlib\", namespace = \"CB\" }\nlibc = { path = \"vendor/libc.tzlib\" }\n",
        ),
    );
    assert_error(
        &scratch.here(&["check", "app"]),
        "E1011",
        "provides versions 1.2.0 and 2.0.0;",
    );
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest(
            "common-z = { package = \"common\", path = \"vendor/common-0.9.0.tzlib\", namespace = \"CZ\" }\ncommon-a = { package = \"common\", path = \"vendor/common-1.2.0.tzlib\", namespace = \"CA\" }\ncommon-b = { package = \"common\", path = \"vendor/common-2.0.0.tzlib\", namespace = \"CB\" }\nlibc = { path = \"vendor/libc.tzlib\" }\n",
        ),
    );
    let output = scratch.here(&["check", "app"]);
    assert_error(
        &output,
        "E1011",
        "provides versions 1.2.0, 2.0.0, and 0.9.0;",
    );

    // Single-series graph keeps unsegmented origin, doc filenames, and debug names, with `export: false`.
    scratch.write(
        "single/Tsuzuri.toml",
        &app_manifest("common = { path = \"../app/vendor/common-1.2.0.tzlib\" }\n"),
    );
    scratch.write(
        "single/Main.tz",
        "def main :: unit -> i32 = \\() -> Common::Value.make 0 as i32\n",
    );
    let kg_one = scratch.path("kg-one");
    assert_success(
        &scratch.here_with(&["check", "single", "--kg"], &[("TSUZURI_KG_DIR", &kg_one)]),
    );
    let nodes_one = fs::read_to_string(kg_one.join("nodes.jsonl")).unwrap();
    assert!(
        nodes_one.contains("\"origin\":\"dependency:common\""),
        "{nodes_one}"
    );
    assert!(!nodes_one.contains("dependency:common@"), "{nodes_one}");
    assert!(
        nodes_one.contains("\"id\":\"Common::Value.make\"")
            && nodes_one.contains("\"export\":false"),
        "{nodes_one}"
    );
    let docs_one = scratch.path("docs-one");
    assert_success(&scratch.here(&["doc", "single", "-o", docs_one.to_str().unwrap()]));
    assert!(docs_one.join("Common.Value.md").is_file());
    let ir_one = scratch.path("one.ll");
    assert_success(&scratch.here(&[
        "build",
        "single",
        "-g",
        "-O0",
        "--emit",
        "llvm",
        "-o",
        ir_one.to_str().unwrap(),
    ]));
    let ir_one_text = fs::read_to_string(&ir_one).unwrap();
    assert!(
        ir_one_text.contains("name: \"Common.Value.make\""),
        "{ir_one_text}"
    );
    assert!(
        !ir_one_text.contains("Common.Value.make@common-"),
        "{ir_one_text}"
    );
}

/// E30: what a package may name and declare. A dependency of a dependency is out of sight, a
/// dependency declares only the instances that its own classes or types call for, and only the
/// root package exports functions to the host. A project without two packages of one namespace
/// keeps the keys and symbols that it had.
#[test]
fn packages_name_their_direct_dependencies_and_own_their_instances() {
    let scratch = Scratch::new("scope");
    let manifest = |name: &str, dependencies: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\n[dependencies]\n{dependencies}")
    };
    scratch.write("common/Tsuzuri.toml", &manifest("common", ""));
    scratch.write(
        "common/Value.tz",
        "record Token { v1: i64 }\n\nunion Kind = Plain | Fancy\n\nexport def helper :: i64 -> i64\nfn helper value = value + 1\n\ndef make :: i64 -> Token\nfn make value = Token { v1: value }\n",
    );
    scratch.write("shapes/Tsuzuri.toml", &manifest("shapes", ""));
    scratch.write(
        "shapes/Shape.tt",
        "class Shape<'a> {\n    def area :: ref 'a -> i64\n}\n",
    );
    scratch.write(
        "middle/Tsuzuri.toml",
        &manifest(
            "middle",
            "common = { path = \"../common\" }\nshapes = { path = \"../shapes\" }\n",
        ),
    );
    let middle = "using Common\n\nrecord Mine { n: i64 }\n\ndef token :: unit -> Value.Token\nfn token _unit = Value.make (Value.helper 10)\n\ndef read :: ref Token -> i64\nfn read token = token.v1\n";
    scratch.write("middle/Api.tz", middle);
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest("middle = { path = \"../middle\" }\n"),
    );
    let main = "export def answer :: i64\nfn answer = {\n    let token = Middle::Api.token ();\n    Middle::Api.read (ref token) + token.v1\n}\n\nanswer()\n";
    scratch.write("app/Main.tz", main);
    // A value of a package that the application does not name still goes through it: 11 + 11.
    let output = scratch.here(&["run", "app"]);
    assert_success(&output);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "22\n");
    // No package shares a namespace, so the keys are the names that the sources write.
    let ir = llvm_ir(&scratch, "app", &[]);
    for expected in [
        "%tz.record.Common.Value.Token = type { i64 }",
        "@tz.fn.Common.Value.make(",
        "@tz.fn.Middle.Api.token(",
        "@tz_answer(",
    ] {
        assert!(ir.contains(expected), "{expected}: {ir}");
    }
    // Only the root package exports to the host: `helper` of `common` is a function of its
    // package, which `middle` calls, and no C symbol.
    assert!(ir.contains("@tz.fn.Common.Value.helper("), "{ir}");
    assert!(!ir.contains("tz_helper"), "{ir}");
    let header = scratch.path("app.h");
    assert_success(&scratch.here(&[
        "build",
        "app",
        "--emit",
        "header",
        "-o",
        header.to_str().unwrap(),
    ]));
    let header = fs::read_to_string(header).unwrap();
    assert!(
        header.contains("tz_answer") && !header.contains("tz_helper"),
        "{header}"
    );

    // The application names `middle` and nothing below it.
    for (line, code, message) in [
        (
            "def named :: ref Common::Value.Token -> i64 = \\_ -> 1\n",
            "E1004",
            "unknown record, union, or type alias 'Common::Value.Token'",
        ),
        (
            "def bare :: ref Token -> i64 = \\_ -> 1\n",
            "E1004",
            "unknown record, union, or type alias 'Token'",
        ),
        (
            "def case :: unit -> i64 = \\_ -> match Fancy with | Fancy -> 1 | Plain -> 2\n",
            "E1002",
            "'Fancy'",
        ),
        (
            "instance Shapes::Shape.Shape<i64> {\n    fn area value = deref value\n}\n",
            "E1016",
            "'Shapes::Shape.Shape'",
        ),
    ] {
        scratch.write("app/Main.tz", &format!("{line}{main}"));
        assert_error(&scratch.here(&["check", "app"]), code, message);
    }
    // With `common` in its own [dependencies] it names it, and the type is the same type.
    scratch.write(
        "app/Tsuzuri.toml",
        &app_manifest("middle = { path = \"../middle\" }\ncommon = { path = \"../common\" }\n"),
    );
    scratch.write(
        "app/Main.tz",
        &format!(
            "def named :: ref Common::Value.Token -> i64 = \\token -> Middle::Api.read token\n\ninstance Display<Common::Value.Token> {{\n    fn display token = $\"{{token.v1}}\"\n}}\n{main}"
        ),
    );
    assert_success(&scratch.here(&["check", "app"]));

    // A dependency declares an instance only for a class or a type of its own.
    let refused = |instance: &str, header: &str| {
        scratch.write("middle/Api.tz", &format!("{middle}\n{instance}"));
        let output = scratch.here(&["check", "app"]);
        assert_error(
            &output,
            "E1016",
            &format!(
                "{header} needs a class or a type declared in this package; an instance belongs to the package of its class or of its type"
            ),
        );
        assert!(
            stderr(&output).contains(&native("middle/Api.tz")),
            "{}",
            stderr(&output)
        );
        assert_eq!(
            kinds(&scratch.here(&["check", "app", "--json"])),
            ["orphan_instance"]
        );
    };
    // A class of std for a type of another package, a class of a third package for it, and a
    // class of std for a type of the language.
    refused(
        "instance Format<Value.Token> {\n    fn format token spec = \"t\"\n}\n",
        "Format<Common::Value.Token>",
    );
    refused(
        "instance Shapes::Shape.Shape<Value.Token> {\n    fn area token = token.v1\n}\n",
        "Shapes::Shape<Common::Value.Token>",
    );
    refused(
        "instance Monoid<i64> {\n    fn empty = 0\n    fn combine a b = a + b\n}\n",
        "Monoid<i64>",
    );
    // A class of another package for a `dyn` type, which is a type of the language.
    refused(
        "instance Shapes::Shape.Shape<dyn Display> {\n    fn area value = 1\n}\n",
        "Shapes::Shape<dyn Display>",
    );
    // Its own type with the class of another package or of std, and its own class with any type.
    scratch.write(
        "middle/Local.tt",
        "class Local<'a> {\n    def local :: ref 'a -> i64\n}\n",
    );
    scratch.write(
        "middle/Api.tz",
        &format!(
            "{middle}\ninstance Shapes::Shape.Shape<Mine> {{\n    fn area mine = mine.n\n}}\n\ninstance Display<Mine> {{\n    fn display mine = $\"{{mine.n}}\"\n}}\n\ninstance Local.Local<Value.Token> {{\n    fn local token = token.v1\n}}\n\ninstance Local.Local<i64> {{\n    fn local value = deref value\n}}\n"
        ),
    );
    assert_success(&scratch.here(&["check", "app"]));

    // A dependency that writes `dyn Display` gets the instance `Display<dyn Display>` that the
    // compiler generates for the first module that writes the type. It is no declaration of the
    // dependency, so the rule above leaves it alone: the first item is shown as "1".
    scratch.write(
        "middle/Shown.tz",
        "def first :: ref [dyn Display] -> string\nfn first items = Display.display items[0]\n\ndef items :: unit -> [dyn Display]\nfn items _unit = [Dyn.of 1, Dyn.of \"two\"]\n",
    );
    scratch.write(
        "app/Main.tz",
        "def main :: own unit -> i32 = \\() ->\n    let items = Middle::Shown.items ()\n    do! IO.puts (Middle::Shown.first (ref items))\n    0\n",
    );
    let output = scratch.here(&["run", "app"]);
    assert_success(&output);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "1\n");

    // A package below `middle` may have the namespace of the application itself. The keys of the
    // application leave its namespace out and stay as they are; the other package gets the
    // segment that keeps its keys apart: 7 + 11 + 11.
    scratch.write(
        "inner/Tsuzuri.toml",
        "[package]\nname = \"inner\"\nversion = \"2.1.0\"\nnamespace = \"App\"\n",
    );
    scratch.write(
        "inner/Deep.tz",
        "def seven :: unit -> i64\nfn seven _unit = 7\n",
    );
    scratch.write(
        "middle/Tsuzuri.toml",
        &manifest(
            "middle",
            "common = { path = \"../common\" }\nshapes = { path = \"../shapes\" }\ninner = { path = \"../inner\" }\n",
        ),
    );
    scratch.write(
        "middle/Api.tz",
        &format!("{middle}\ndef deep :: unit -> i64\nfn deep _unit = App::Deep.seven ()\n"),
    );
    scratch.write(
        "app/Main.tz",
        &main.replace(
            "Middle::Api.read (ref token)",
            "Middle::Api.deep () + Middle::Api.read (ref token)",
        ),
    );
    let output = scratch.here(&["run", "app"]);
    assert_success(&output);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "29\n");
    let ir = llvm_ir(&scratch, "app", &[]);
    for expected in [
        "@tz.fn.2_1_0_inner.App.Deep.seven(",
        "@tz.fn.Middle.Api.deep(",
        "@tz.fn.Common.Value.make(",
        "@tz_answer(",
    ] {
        assert!(ir.contains(expected), "{expected}: {ir}");
    }
}

/// E30: what the diagnostics show when the application names two versions of one package, each
/// under a namespace of its own: the names that the sources write, the package and the version
/// where a name alone does not tell, never the segment that separates the versions inside the
/// compiler, and for an ambiguous name the spellings that the application can write.
#[test]
fn diagnostics_of_two_versions_show_the_names_that_sources_write() {
    let scratch = Scratch::new("series-diagnostics");
    let shape = "class Shape<'a> {\n    def area :: ref 'a -> i64\n}\n";
    let flow = "@alias flow\n\ndef Return :: own i64 -> i64\nfn Return value = value + 1\n\ndef Bind :: own 'a -> own ('a -> i64) -> i64\nfn Bind value next = next value\n";
    for (directory, version, field, ty, payload) in [
        ("one", "1.2.0", "v1", "i64", "i64"),
        ("two", "2.0.0", "v2", "string", "string"),
    ] {
        scratch.write(
            &format!("{directory}/Tsuzuri.toml"),
            &format!("[package]\nname = \"common\"\nversion = \"{version}\"\n"),
        );
        scratch.write(
            &format!("{directory}/Value.tz"),
            &format!(
                "record Token {{ {field}: {ty} }}\n\nunion Kind = Plain | Fancy of {payload}\n\ndef make :: own {ty} -> Token\nfn make value = Token {{ {field}: value }}\n\ndef total :: Shape.Shape<'a> => ref 'a -> i64\nfn total item = Shape.area item\n\ndef (|Even|Odd|) :: i64 -> 'T = \\n -> if n == 0 then Even else Odd\n\ninstance Shape.Shape<i64> {{\n    fn area value = deref value\n}}\n"
            ),
        );
        scratch.write(&format!("{directory}/Shape.tt"), shape);
        scratch.write(&format!("{directory}/Flow.tc"), flow);
    }
    let entries = |one: &str, two: &str| {
        scratch.write(
            "app/Tsuzuri.toml",
            &app_manifest(&format!(
                "c1 = {{ package = \"{one}\", path = \"../one\", namespace = \"C1\" }}\nc2 = {{ package = \"common\", path = \"../two\", namespace = \"{two}\" }}\n"
            )),
        );
    };
    entries("common", "C2");
    let main = "def main :: own unit -> i32 = \\() ->\n    0\n";
    let mine = "record Mine { n: i64 }\n\n";
    for (source, code, message) in [
        (
            format!("{mine}instance C1::Shape.Shape<Mine> {{\n    fn areaa mine = 1\n}}\n\n{main}"),
            "E1016",
            "unknown method 'areaa' for Common.Shape.Shape (package common 1.2.0)",
        ),
        (
            format!("{mine}instance C1::Shape.Shape<Mine> {{\n}}\n\n{main}"),
            "E1016",
            "missing method 'Common.Shape.Shape.area' (package common 1.2.0)",
        ),
        (
            "def main :: own unit -> i32 = \\() ->\n    let n: i32 = 1\n    do! IO.puts $\"{C1::Value.total (ref n)}\"\n    0\n".to_owned(),
            "E1005",
            "no instance for Common.Shape.Shape<i32> (package common 1.2.0); define an instance or use a supported type",
        ),
        (
            "def main :: own unit -> i32 = \\() ->\n    let other = C2::Value.Token { v1: 1 }\n    0\n".to_owned(),
            "E1007",
            "record 'Common.Value.Token' (package common 2.0.0) has no field 'v1'",
        ),
        (
            "def main :: own unit -> i32 = \\() ->\n    let other = C2::Value.make \"x\"\n    let changed = { other with v1 = 1 }\n    0\n".to_owned(),
            "E1007",
            "record 'Common.Value.Token' (package common 2.0.0) has no field 'v1'",
        ),
        (
            "def main :: own unit -> i32 = \\() ->\n    let other = C2::Value.Token { zzzzzz: 1 }\n    0\n".to_owned(),
            "E1007",
            "help: the fields of 'Common.Value.Token' (package common 2.0.0) are: v2",
        ),
        (
            format!("instance C1::Shape.Shape<i64> {{\n    fn area value = deref value\n}}\n\n{main}"),
            "E1016",
            "overlapping instance for Common.Shape.Shape<i64> (package common 1.2.0)",
        ),
        (
            "def main :: own unit -> i32 = \\() ->\n    let first = C1::Value.make 1\n    let second: C2::Value.Token = first\n    0\n".to_owned(),
            "E1003",
            "expected Common::Value.Token (package common 2.0.0), found Common::Value.Token (package common 1.2.0)",
        ),
        // A bare name that both versions declare: the message offers what the application writes.
        (
            "def main :: own unit -> i32 = \\() ->\n    let kind = Fancy 1\n    0\n".to_owned(),
            "E1004",
            "ambiguous union case 'Fancy'; qualify it as C1::Value.Fancy or C2::Value.Fancy",
        ),
        (
            format!("{mine}instance Shape<Mine> {{\n    fn area mine = 1\n}}\n\n{main}"),
            "E1004",
            "ambiguous type class 'Shape'; qualify it as C1::Shape.Shape or C2::Shape.Shape",
        ),
        (
            format!("def keep :: ref Token -> i64 = \\_ -> 1\n\n{main}"),
            "E1004",
            "ambiguous record type 'Token'; qualify it as C1::Value.Token or C2::Value.Token",
        ),
        (
            "using C1\nusing C2\n\ndef main :: own unit -> i32 = \\() ->\n    let value = flow { return 1 }\n    0\n".to_owned(),
            "E1004",
            "builder alias 'flow' is ambiguous: the builders 'C1::Flow', 'C2::Flow' declare it",
        ),
        (
            "def main :: own unit -> i32 = \\() ->\n    let value = match 1 with | Even -> 1 | Odd -> 2\n    0\n".to_owned(),
            "E1004",
            "ambiguous active pattern 'Even'; qualify one of C1::Value.Even, C2::Value.Even",
        ),
    ] {
        scratch.write("app/Main.tz", &source);
        let output = scratch.here(&["check", "app"]);
        assert_error(&output, code, message);
        assert!(!stderr(&output).contains("_common"), "{}", stderr(&output));
    }
    scratch.write("app/Main.tz", main);
    assert_success(&scratch.here(&["check", "app"]));

    // The rules of module names read the name that the sources write: the namespace `std` is
    // reserved for a module of a package with the segment, with both versions loaded, as it is
    // with one version, which has no segment.
    scratch.write(
        "one/Extra.tz",
        "namespace std::Tools\n\ndef extra :: i64\nfn extra = 1\n",
    );
    let only = "c1 = { package = \"common\", path = \"../one\", namespace = \"C1\" }\n";
    for both in [true, false] {
        if both {
            entries("common", "C2");
        } else {
            scratch.write("app/Tsuzuri.toml", &app_manifest(only));
        }
        assert_error(
            &scratch.here(&["check", "app"]),
            "E1011",
            "module 'std::Tools::Extra' is in the namespace 'std', which is reserved for the standard library",
        );
    }
    fs::remove_file(scratch.path("one/Extra.tz")).unwrap();
    entries("common", "C2");

    // A directory of the application with the name that its manifest gives a dependency would
    // take the place of the dependency in the application's code: it is refused as one with the
    // dependency's own namespace is, for a namespace of one segment and of two. A directory
    // beside such a namespace is not.
    let limit = "def limit :: unit -> i64\nfn limit _unit = 5\n";
    for (two, file, directory) in [
        ("C2", "app/C1/Value.tz", "app/C1"),
        (
            "Acme::CommonV2",
            "app/Acme/CommonV2/Value.tz",
            "app/Acme/CommonV2",
        ),
    ] {
        entries("common", two);
        scratch.write(file, limit);
        let output = scratch.here(&["check", "app"]);
        assert_error(
            &output,
            "E1011",
            "root module collides with a dependency namespace",
        );
        assert!(
            stderr(&output).contains(&native(file)),
            "{}",
            stderr(&output)
        );
        fs::remove_dir_all(scratch.path(directory)).unwrap();
    }
    scratch.write("app/Acme/Other.tz", limit);
    assert_success(&scratch.here(&["check", "app"]));
    fs::remove_dir_all(scratch.path("app/Acme")).unwrap();
    // The value of `package` is what must be the dependency's name, and the message says so.
    entries("comon", "C2");
    assert_error(
        &scratch.here(&["check", "app"]),
        "E1011",
        "package = \"comon\" must match the dependency package name 'common'",
    );
    // The namespace of a dependency is not the application's own either.
    entries("common", "App");
    let output = scratch.here(&["check", "app"]);
    assert_error(
        &output,
        "E1011",
        "direct dependency 'c2' uses namespace 'App' of the package itself; add namespace = \"...\" to its entry",
    );
    assert_eq!(
        kinds(&scratch.here(&["check", "app", "--json"])),
        ["duplicate_dependency_namespace"]
    );
}

/// E30: the manifest keys `package` and `namespace` of a dependency, and a lockfile with two
/// versions of a name.
#[test]
fn manifest_and_lock_name_two_versions_of_a_package() {
    let manifest = parse_manifest(
        &format!(
            "{GEOMETRY}[dependencies]\ncommon-v1 = {{ package = \"common\", version = \"1.2.0\", namespace = \"Acme::CommonV1\", capabilities = [] }}\ncommon = {{ version = \"2.0.0\" }}\nlocal = {{ package = \"other-name\", path = \"../local\", namespace = \"Local\", native = true }}\npinned = {{ package = \"pinned-lib\", git = \"https://example.org/p.git\", rev = \"{REV}\", trusted = true, namespace = \"P\" }}\nfile = {{ tzlib = \"https://example.org/f.tzlib\", sha256 = \"{}\", namespace = \"F::G\" }}\n",
            "a".repeat(64)
        ),
        0,
    )
    .unwrap();
    let entry = |key: &str| {
        let dependency = &manifest.dependencies[key];
        (dependency.package.as_str(), dependency.namespace.as_deref())
    };
    assert_eq!(entry("common-v1"), ("common", Some("Acme.CommonV1")));
    assert_eq!(
        manifest.dependencies["common-v1"].source,
        DependencySource::Registry(version("1.2.0"))
    );
    assert_eq!(entry("common"), ("common", None));
    assert_eq!(entry("local"), ("other-name", Some("Local")));
    assert!(manifest.dependencies["local"].native);
    assert_eq!(entry("pinned"), ("pinned-lib", Some("P")));
    assert!(manifest.dependencies["pinned"].trusted);
    assert_eq!(entry("file"), ("file", Some("F.G")));
    for (text, code, message) in [
        (
            "a = { package = \"Common\", version = \"1.0.0\" }",
            "E1011",
            "package names must be lowercase ASCII kebab-case (at most 255 bytes)",
        ),
        (
            "a = { version = \"1.0.0\", package = \"common\" }",
            "E0002",
            VERSION_FORM,
        ),
        ("a = { package = \"common\" }", "E0002", "expected ','"),
        (
            "a = { version = \"1.0.0\", namespace = \"Acme.Common\" }",
            "E1011",
            "dependency namespace must be identifiers joined by '::' such as \"Acme::Tools\", at most 16 segments and 255 bytes, that do not start with 'std' or a standard library module name",
        ),
        (
            "a = { path = \"a\", namespace = \"std::Tools\" }",
            "E1011",
            "dependency namespace must be identifiers joined by '::'",
        ),
        (
            "a = { path = \"a\", namespace = \"A\", namespace = \"B\" }",
            "E0002",
            "duplicate key 'namespace' in a dependency",
        ),
        (
            "a = { version = \"1.0.0\", namespace = \"A\", namespace = \"B\" }",
            "E0002",
            "duplicate key 'namespace' in a dependency",
        ),
        (
            "a = { path = \"a\", capabilities = [], namespace = \"A\" }",
            "E0002",
            "expected '}'",
        ),
    ] {
        let error = parse_manifest(&format!("{GEOMETRY}[dependencies]\n{text}\n"), 0).unwrap_err();
        assert_eq!(error.code, code, "{text}: {}", error.message);
        assert!(error.message.contains(message), "{text}: {}", error.message);
    }

    // A lockfile with two versions of one name is format 3, in name and version order.
    let entry = |rev: char, sha: char, version: &str| LockEntry {
        source: git_source("https://example.org/gamma.git", &rev.to_string().repeat(40)),
        sha256: sha.to_string().repeat(64),
        version: Some(self::version(version)),
    };
    let entries = locked([
        ("gamma".to_owned(), entry('b', 'd', "2.0.0")),
        ("gamma".to_owned(), entry('a', 'c', "1.3.0")),
        ("gamma".to_owned(), entry('e', 'f', "0.2.1")),
    ]);
    let (a, b, c, d, e, f) = (
        "a".repeat(40),
        "b".repeat(40),
        "c".repeat(64),
        "d".repeat(64),
        "e".repeat(40),
        "f".repeat(64),
    );
    let git = "https://example.org/gamma.git";
    let canonical = lock_json(
        3,
        &[
            ("gamma", Some("0.2.1"), git, &e, &f),
            ("gamma", Some("1.3.0"), git, &a, &c),
            ("gamma", Some("2.0.0"), git, &b, &d),
        ],
    );
    assert_eq!(render_lock(&entries), canonical);
    assert_eq!(parse_lock(&canonical, 0).unwrap(), entries);
    // One version of a name stays format 2.
    let single = lock_json(2, &[("gamma", Some("1.3.0"), git, &a, &c)]);
    assert_eq!(render_lock(&parse_lock(&single, 0).unwrap()), single);
    for (text, detail) in [
        // Format 2 has one entry for a name.
        (
            canonical.replace("\"format\": 3", "\"format\": 2"),
            "duplicate package 'gamma'",
        ),
        // Two versions of one compatibility series.
        (
            canonical.replace("\"version\": \"2.0.0\"", "\"version\": \"1.4.0\""),
            "duplicate package 'gamma'",
        ),
        (
            canonical.replace("\"version\": \"1.3.0\"", "\"version\": \"0.2.5\""),
            "duplicate package 'gamma'",
        ),
        // A package without a version beside one with a version.
        (
            canonical.replace("      \"version\": \"2.0.0\",\n", ""),
            "duplicate package 'gamma'",
        ),
    ] {
        let error = parse_lock(&text, 0).unwrap_err();
        assert_eq!(error.code, "E2007", "{text}");
        assert!(error.message.contains(detail), "{}", error.message);
    }
}

/// E30: the index entry that `publish` prints names the package of each dependency, not the key
/// of its entry, so a library with an aliased dependency is published, fetched and built. A
/// library that requires two versions of one package has no index entry, and is refused.
#[test]
fn published_entries_name_the_packages_of_aliased_dependencies() {
    let scratch = Scratch::new("publish-aliases");
    let mut registry = RegistryFixture::new(&scratch);
    registry.publish("common", "1.2.0", &[], &value(1));
    registry.publish("common", "2.0.0", &[], &value(20));
    let index_rev = registry.commit_index();
    let index = registry.index.url();
    // Commits the library `name` and fetches its dependencies: its url, commit and manifest.
    let library = |name: &str, dependencies: &str, source: &str| {
        let manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"1.0.0\"\n\n[dependencies]\n{dependencies}\n[registry]\nindex = \"{index}\"\nrev = \"{index_rev}\"\n"
        );
        scratch.write(&format!("{name}/Tsuzuri.toml"), &manifest);
        scratch.write(&format!("{name}/Value.tz"), source);
        let repository = scratch.repository(name);
        let rev = repository.commit(&[
            ("Tsuzuri.toml", manifest.as_bytes()),
            ("Value.tz", source.as_bytes()),
        ]);
        let directory = scratch.path(name);
        assert_success(&scratch.tsuzuri(&["fetch", directory.to_str().unwrap()]));
        (repository.url(), rev, manifest)
    };
    let source = "def value :: i64\nfn value = CommonV1::Value.value() + 1\n";
    let (url, rev, manifest) = library(
        "lib",
        "common-v1 = { package = \"common\", version = \"1.2.0\", namespace = \"CommonV1\" }\n",
        source,
    );
    let lib = scratch.path("lib");
    let output = scratch.tsuzuri(&[
        "publish",
        lib.to_str().unwrap(),
        "--git",
        &url,
        "--rev",
        &rev,
    ]);
    assert_success(&output);
    let sha256 = sha256_of(&[("Tsuzuri.toml", &manifest), ("Value.tz", source)]);
    let entry = format!(
        "{{\n  \"version\": \"1.0.0\",\n  \"git\": \"{url}\",\n  \"rev\": \"{rev}\",\n  \"sha256\": \"{sha256}\",\n  \"dependencies\": {{\n    \"common\": \"1.2.0\"\n  }}\n}}\n"
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), entry);
    // The entry is what the index lists: an application fetches the library and `common` 1.2.0,
    // whose `value` the library reads under its own namespace: 1 + 1.
    registry
        .versions
        .insert("lib".to_owned(), vec![entry.trim_end().to_owned()]);
    let index_rev = registry.commit_index();
    registry_app(&scratch, &index, Some(&index_rev), &[("lib", "1.0.0")]);
    scratch.write(
        "app/Main.tz",
        "def main :: unit -> i32 = \\() -> Lib::Value.value() as i32\n",
    );
    let app = scratch.path("app");
    let app = app.to_str().unwrap();
    assert_success(&scratch.tsuzuri(&["fetch", app]));
    assert_error(
        &scratch.tsuzuri(&["run", app]),
        "E2005",
        "program exited with code 2",
    );

    // E34: two distinct series of one package are published with an array dependency entry by
    // both `publish --git` and `publish --tzlib-url`, and fetched into `Tsuzuri.lock` (format 3
    // when published as `.tzlib`).
    let pair_source =
        "def value :: i64\nfn value = CommonV1::Value.value() + CommonV2::Value.value()\n";
    let (url, rev, pair_manifest) = library(
        "pair",
        "common-v1 = { package = \"common\", version = \"1.2.0\", namespace = \"CommonV1\" }\ncommon-v2 = { package = \"common\", version = \"2.0.0\", namespace = \"CommonV2\" }\n",
        pair_source,
    );
    let pair = scratch.path("pair");
    let pair_str = pair.to_str().unwrap();
    let git_out = scratch.tsuzuri(&["publish", pair_str, "--git", &url, "--rev", &rev]);
    assert_success(&git_out);
    let pair_sha = sha256_of(&[("Tsuzuri.toml", &pair_manifest), ("Value.tz", pair_source)]);
    let expected_git = format!(
        "{{\n  \"version\": \"1.0.0\",\n  \"git\": \"{url}\",\n  \"rev\": \"{rev}\",\n  \"sha256\": \"{pair_sha}\",\n  \"dependencies\": {{\n    \"common\": [\"1.2.0\", \"2.0.0\"]\n  }}\n}}\n"
    );
    assert_eq!(String::from_utf8(git_out.stdout).unwrap(), expected_git);

    let pair_tzlib = scratch.path("dist/pair-1.0.0.tzlib");
    fs::create_dir_all(pair_tzlib.parent().unwrap()).unwrap();
    assert_success(&scratch.tsuzuri(&[
        "build",
        pair_str,
        "--emit",
        "tzlib",
        "-o",
        pair_tzlib.to_str().unwrap(),
    ]));
    let tzlib_url = file_url(&pair_tzlib);
    let tzlib_out = scratch.tsuzuri(&[
        "publish",
        pair_str,
        "--tzlib-url",
        &tzlib_url,
        "--tzlib",
        pair_tzlib.to_str().unwrap(),
    ]);
    assert_success(&tzlib_out);
    let tzlib_entry = String::from_utf8(tzlib_out.stdout).unwrap();
    assert!(
        tzlib_entry.contains("\"dependencies\": {\n    \"common\": [\"1.2.0\", \"2.0.0\"]\n  }"),
        "{tzlib_entry}"
    );
    registry
        .versions
        .insert("pair".to_owned(), vec![tzlib_entry.trim_end().to_owned()]);
    let index_rev = registry.commit_index();
    scratch.write(
        "pair-app/Tsuzuri.toml",
        &format!(
            "[package]\nname = \"pair-app\"\nversion = \"0.1.0\"\n[dependencies]\npair = {{ version = \"1.0.0\" }}\n[registry]\nindex = \"{index}\"\nrev = \"{index_rev}\"\n"
        ),
    );
    scratch.write(
        "pair-app/Main.tz",
        "def main :: unit -> i32 = \\() -> Pair::Value.value() as i32\n",
    );
    let pair_app = scratch.path("pair-app");
    let pair_app_str = pair_app.to_str().unwrap();
    assert_success(&scratch.tsuzuri(&["fetch", pair_app_str]));
    let lock_text = fs::read_to_string(pair_app.join("Tsuzuri.lock")).unwrap();
    let lock: serde_json::Value = serde_json::from_str(&lock_text).unwrap();
    assert_eq!(lock["format"], 3, "{lock_text}");
    let locked: Vec<_> = lock["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["name"].as_str().unwrap(),
                entry["version"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        locked,
        [("common", "1.2.0"), ("common", "2.0.0"), ("pair", "1.0.0"),],
        "{lock_text}"
    );
    assert_error(
        &scratch.tsuzuri(&["run", pair_app_str]),
        "E2005",
        "program exited with code 21",
    );

    // Two entries requiring the same series of one package are still rejected by both forms.
    registry.publish("common", "1.3.0", &[], &value(2));
    let same_rev = registry.commit_index();
    let same_manifest = format!(
        "[package]\nname = \"same\"\nversion = \"1.0.0\"\n\n[dependencies]\ncommon-a = {{ package = \"common\", version = \"1.2.0\", namespace = \"CommonA\" }}\ncommon-b = {{ package = \"common\", version = \"1.3.0\", namespace = \"CommonB\" }}\n\n[registry]\nindex = \"{index}\"\nrev = \"{same_rev}\"\n"
    );
    let same_source =
        "def value :: i64\nfn value = CommonA::Value.value() + CommonB::Value.value()\n";
    scratch.write("same/Tsuzuri.toml", &same_manifest);
    scratch.write("same/Value.tz", same_source);
    let same_repo = scratch.repository("same");
    let same_commit = same_repo.commit(&[
        ("Tsuzuri.toml", same_manifest.as_bytes()),
        ("Value.tz", same_source.as_bytes()),
    ]);
    let same_url = same_repo.url();
    let same = scratch.path("same");
    let same_str = same.to_str().unwrap();
    assert_success(&scratch.tsuzuri(&["fetch", same_str]));
    let git_same = scratch.tsuzuri(&[
        "publish",
        same_str,
        "--git",
        &same_url,
        "--rev",
        &same_commit,
    ]);
    assert_error(
        &git_same,
        "E1011",
        "a published package can require one version of each series of a package; 'common-a' and 'common-b' both require the same series of 'common'",
    );
    assert!(git_same.stdout.is_empty());
    let tzlib_same = scratch.tsuzuri(&[
        "publish",
        same_str,
        "--tzlib-url",
        "https://example.com/same-1.0.0.tzlib",
    ]);
    assert_error(
        &tzlib_same,
        "E1011",
        "a published package can require one version of each series of a package; 'common-a' and 'common-b' both require the same series of 'common'",
    );
    assert!(tzlib_same.stdout.is_empty());
    assert_eq!(
        kinds(&scratch.tsuzuri(&[
            "publish",
            same_str,
            "--tzlib-url",
            "https://example.com/same-1.0.0.tzlib",
            "--json"
        ])),
        ["incompatible_dependency_versions"]
    );
}

/// E30: `api-diff --effective` tells the versions of one package apart. A type of a dependency
/// package is the package's type with the compatibility range of its version, whatever names the
/// graph gives the modules: `Common::Value.Token` of `common` 1.2.0 and of 2.0.0 are two types,
/// one version of a range is the type of the other, and a second version that the library does
/// not use changes none of its types. The report quotes the declarations as written.
#[test]
fn effective_api_diff_tells_the_versions_of_a_package_apart() {
    let scratch = Scratch::new("api-diff-versions");
    for (directory, version, records) in [
        (
            "one",
            "1.2.0",
            "record Token { v1: i64 }\n\nrecord Other { o1: i64 }\n",
        ),
        ("three", "1.3.0", "record Token { v1: i64 }\n"),
        ("two", "2.0.0", "record Token { v2: i64 }\n"),
    ] {
        scratch.write(
            &format!("{directory}/Tsuzuri.toml"),
            &format!("[package]\nname = \"common\"\nversion = \"{version}\"\n"),
        );
        scratch.write(&format!("{directory}/Value.tz"), records);
    }
    let entry = |alias: &str, directory: &str| {
        format!(
            "{alias} = {{ package = \"common\", path = \"../{directory}\", namespace = \"{}\" }}\n",
            alias.to_uppercase()
        )
    };
    let one = entry("c1", "one");
    let both = format!("{one}{}", entry("c2", "two"));
    let library = |directory: &str, dependencies: &str, parameter: &str| {
        scratch.write(
            &format!("{directory}/Tsuzuri.toml"),
            &format!(
                "[package]\nname = \"lib\"\nversion = \"1.0.0\"\n\n[dependencies]\n{dependencies}"
            ),
        );
        scratch.write(
            &format!("{directory}/Api.tz"),
            &format!("def keep :: ref {parameter} -> i64 = \\_ -> 1\n"),
        );
    };
    let note = "note: version 1.0.0 is compatible with 1.0.0, so registry dependents that accept 1.0.0 would take it; raise the major version (the minor version before 1.0.0) for a breaking change\n";
    let changed = |old: &str, new: &str| {
        format!(
            "breaking: changed def Lib::Api.keep: `def keep :: ref {old} -> i64` => `def keep :: ref {new} -> i64`\nsummary: 1 breaking, 0 non-breaking\n{note}"
        )
    };
    let unchanged = "summary: 0 breaking, 0 non-breaking\n";
    let token = "C1::Value.Token";
    for (old, new, (written_old, written_new), report) in [
        // Another type of the same version, and the type of another version.
        (
            (one.as_str(), token),
            (one.as_str(), "C1::Value.Other"),
            (token, "C1::Value.Other"),
            true,
        ),
        (
            (both.as_str(), token),
            (both.as_str(), "C2::Value.Token"),
            (token, "C2::Value.Token"),
            true,
        ),
        // `C1` of another compatibility range is another type, though its name is the same.
        (
            (one.as_str(), token),
            (entry("c1", "two").as_str(), token),
            (
                "Common::Value.Token (package common 1.0)",
                "Common::Value.Token (package common 2.0)",
            ),
            true,
        ),
        // The same type: in both, beside a second version that the library does not use, and
        // in a newer version of the same range.
        (
            (one.as_str(), token),
            (one.as_str(), token),
            (token, token),
            false,
        ),
        (
            (both.as_str(), token),
            (both.as_str(), token),
            (token, token),
            false,
        ),
        (
            (one.as_str(), token),
            (both.as_str(), token),
            (token, token),
            false,
        ),
        (
            (one.as_str(), token),
            (entry("c1", "three").as_str(), token),
            (token, token),
            false,
        ),
    ] {
        library("old", old.0, old.1);
        library("new", new.0, new.1);
        let output = scratch.here(&["api-diff", "old", "new", "--effective"]);
        if report {
            assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                changed(written_old, written_new)
            );
        } else {
            assert_success(&output);
            assert_eq!(String::from_utf8_lossy(&output.stdout), unchanged);
        }
    }
}

// E31: the `[sources]` section of a manifest and `--target` of `check` and `audit`: the
// directories of a package that hold its sources, the targets that each is for, and the
// directories that are no part of it.

use tsuzuri::driver::{AnalysisKind, Project, SourceError};
use tsuzuri::target::TargetProfile;

/// Every kind of target that `--target` names, with the operating system of its `[sources]`
/// key, if it has one, and whether it is of the `unix` family.
const TARGETS: [(&str, Option<&str>, bool); 8] = [
    ("aarch64-apple-darwin", Some("macos"), true),
    ("x86_64-unknown-linux-gnu", Some("linux"), true),
    ("aarch64-unknown-linux-musl", Some("linux"), true),
    ("x86_64-pc-windows-msvc", Some("windows"), false),
    ("aarch64-pc-windows-gnu", Some("windows"), false),
    ("wasm32", None, false),
    ("wasm64", None, false),
    // The machine that runs the test, which the checks below tell from `cfg!`.
    (
        "native",
        if cfg!(target_os = "macos") {
            Some("macos")
        } else if cfg!(target_os = "linux") {
            Some("linux")
        } else if cfg!(windows) {
            Some("windows")
        } else {
            None
        },
        cfg!(unix),
    ),
];

fn profile(target: &str) -> TargetProfile {
    let (target, triple) = tsuzuri::target::parse_target(target).unwrap();
    TargetProfile::from_target(target, triple)
}

fn load_for(directory: &Path, target: &str) -> Result<Project, SourceError> {
    Project::load_for_target(
        directory,
        AnalysisKind::Tests,
        profile(target),
        tsuzuri::parallel::Parallelism::library(),
    )
}

/// The sources of the package in `directory` that a load for `target` selects, and the ones
/// that it keeps for other targets, by `/`-separated path from the package root.
#[track_caller]
fn selection(directory: &Path, target: &str) -> (Vec<String>, Vec<String>) {
    let project = load_for(directory, target)
        .unwrap_or_else(|error| panic!("{target}: {}", error.diagnostic.message));
    assert_eq!(project.target, profile(target));
    let paths = |sources: &[tsuzuri::driver::SourceFile]| -> Vec<String> {
        sources
            .iter()
            .filter(|source| source.origin == tsuzuri::check::ModuleOrigin::User)
            .map(|source| {
                source
                    .relative_path
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect()
    };
    (paths(&project.sources), paths(&project.inactive))
}

/// The code, the kind and the message of the error of a load for `target`.
#[track_caller]
fn load_error(directory: &Path, target: &str) -> (&'static str, Option<&'static str>, String) {
    let error = match load_for(directory, target) {
        Ok(_) => panic!("{target}: the package loads"),
        Err(error) => error.diagnostic,
    };
    (error.code, error.kind, error.message.clone())
}

const UNIT: &str = "def one :: i64\nfn one = 1\n";

fn sources_manifest(section: &str) -> String {
    format!("[package]\nname = \"kit\"\nversion = \"0.1.0\"\n\n[sources]\n{section}")
}

fn owned(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|path| (*path).to_owned()).collect()
}

/// Each target takes the root, the common directories and the directories of its own keys;
/// the directories of the other keys stay out of the program, and `excludes` out of the package.
#[test]
fn sources_select_the_directories_of_each_target() {
    let scratch = Scratch::new("sources-select");
    let files = [
        "Top.tz",
        "Core/Shared.tz",
        "Core/Deep/Inner.tz",
        "MacOS/Backend.tz",
        "Windows/Backend.tz",
        "Linux/Backend.tz",
        "Unix/Signals.tz",
        "Posix/Threads.tz",
        "backends/Shared.tz",
        "backends/web/Canvas.tz",
        "docs/Sample.tz",
        "examples/demo/Main.tz",
        "Tools/Generate.tz",
    ];
    for file in files {
        scratch.write(&format!("kit/{file}"), UNIT);
    }
    // An empty directory of a key is a directory of that key.
    fs::create_dir_all(scratch.path("kit/Empty")).unwrap();
    let kit = scratch.path("kit");
    // The expected sources are spelled out from the rule: the files of `always`, and those of
    // each key that names the target.
    let expect = |section: &str, always: &[&str], by_key: &[(&str, &[&str])], outside: &[&str]| {
        scratch.write("kit/Tsuzuri.toml", &sources_manifest(section));
        for (target, os, unix) in TARGETS {
            let matches = |key: &str| match key {
                "unix" => unix,
                "wasm" => target.starts_with("wasm"),
                key => os == Some(key),
            };
            let mut selected = owned(always);
            let mut inactive = Vec::new();
            for (path, keys) in by_key {
                if keys.iter().any(|key| matches(key)) {
                    selected.push((*path).to_owned());
                } else {
                    inactive.push((*path).to_owned());
                }
            }
            selected.sort();
            inactive.sort();
            let found = selection(&kit, target);
            assert_eq!(found.0, selected, "{section}: selected for {target}");
            assert_eq!(found.1, inactive, "{section}: inactive for {target}");
            for path in outside {
                assert!(
                    !found.0.iter().chain(&found.1).any(|found| found == path),
                    "{section}: {path} for {target}"
                );
            }
        }
    };
    let keys = "excludes = [\"docs\", \"examples/demo\"]\nmacos = [\"MacOS\", \"Unix\"]\nwindows = [\"Windows\", \"Empty\"]\nlinux = [\"Linux\", \"Unix\"]\nunix = [\"Posix\"]\nwasm = [\"backends/web\"]\n";
    let common = [
        "Top.tz",
        "Core/Shared.tz",
        "Core/Deep/Inner.tz",
        "backends/Shared.tz",
        "Tools/Generate.tz",
    ];
    let by_key: [(&str, &[&str]); 6] = [
        ("MacOS/Backend.tz", &["macos"]),
        ("Windows/Backend.tz", &["windows"]),
        ("Linux/Backend.tz", &["linux"]),
        // `Unix` is a directory of two keys, and still one directory.
        ("Unix/Signals.tz", &["macos", "linux"]),
        ("Posix/Threads.tz", &["unix"]),
        ("backends/web/Canvas.tz", &["wasm"]),
    ];
    let excluded = ["docs/Sample.tz", "examples/demo/Main.tz"];
    // `common` left out and `common = ["*"]` are the same.
    expect(keys, &common, &by_key, &excluded);
    expect(
        &format!("common = [\"*\"]\n{keys}"),
        &common,
        &by_key,
        &excluded,
    );
    // An explicit `common` leaves out every directory that no key lists; the root stays.
    expect(
        "common = [\"Core\"]\nexcludes = [\"docs\"]\nmacos = [\"MacOS\"]\nwindows = [\"Windows\", \"Empty\"]\nwasm = [\"backends/web\"]\n",
        &["Top.tz", "Core/Shared.tz", "Core/Deep/Inner.tz"],
        &[
            ("MacOS/Backend.tz", &["macos"]),
            ("Windows/Backend.tz", &["windows"]),
            ("backends/web/Canvas.tz", &["wasm"]),
        ],
        &[
            "docs/Sample.tz",
            "examples/demo/Main.tz",
            "Tools/Generate.tz",
            "Linux/Backend.tz",
            "backends/Shared.tz",
            "Unix/Signals.tz",
            "Posix/Threads.tz",
        ],
    );
    expect(
        "common = []\nlinux = [\"Linux\"]\n",
        &["Top.tz"],
        &[("Linux/Backend.tz", &["linux"])],
        &["Core/Shared.tz", "MacOS/Backend.tz", "docs/Sample.tz"],
    );
    // Without a section, and with an empty one, every file is a source for every target.
    let mut every = owned(&files);
    every.sort();
    for manifest in [
        "[package]\nname = \"kit\"\nversion = \"0.1.0\"\n".to_owned(),
        sources_manifest(""),
    ] {
        scratch.write("kit/Tsuzuri.toml", &manifest);
        for (target, ..) in TARGETS {
            assert_eq!(
                selection(&kit, target),
                (every.clone(), Vec::new()),
                "{target}"
            );
        }
        // The loads that name no target take the sources of this machine.
        let plain = Project::load_for_tests(&kit).unwrap();
        assert_eq!(plain.target, TargetProfile::host());
        assert!(plain.inactive.is_empty());
    }
}

/// A directory of `excludes` is not read at all: it may be missing, hold what module discovery
/// refuses, or be a symbolic link. Its name is still checked against the directory entry.
#[test]
fn sources_excludes_are_not_walked() {
    let scratch = Scratch::new("sources-excludes");
    let kit = scratch.path("kit");
    scratch.write("kit/Top.tz", UNIT);
    let manifest = |section: &str| scratch.write("kit/Tsuzuri.toml", &sources_manifest(section));
    let top = (owned(&["Top.tz"]), Vec::new());
    // A directory that is not there, as in a fetched package or an unpacked `.tzlib`.
    manifest("excludes = [\"docs\", \"examples/demo\", \"bench/data/raw\"]\n");
    for (target, ..) in TARGETS {
        assert_eq!(selection(&kit, target), top, "{target}");
    }
    // 17 directories below the package are one more than module discovery walks.
    let deep = format!("docs/{}", ["d"; 17].join("/"));
    scratch.write(&format!("kit/{deep}/Deep.tz"), UNIT);
    scratch.write("kit/docs/Broken.tz", "not a source (((\n");
    scratch.write(
        "kit/examples/demo/Main.tz",
        "def main :: unit -> i32 = \\() -> missing\n",
    );
    scratch.write("kit/examples/Shown.tz", UNIT);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(scratch.path("kit/Top.tz"), scratch.path("kit/docs/Link.tz"))
            .unwrap();
        std::os::unix::fs::symlink(scratch.path("kit/examples"), scratch.path("kit/docs/loop"))
            .unwrap();
    }
    for (target, ..) in TARGETS {
        assert_eq!(
            selection(&kit, target),
            (owned(&["Top.tz", "examples/Shown.tz"]), Vec::new()),
            "{target}"
        );
    }
    // Without the entry the walk goes there, and refuses what it finds.
    manifest("excludes = [\"examples/demo\"]\n");
    let (code, kind, _) = load_error(&kit, "native");
    if cfg!(unix) {
        assert_eq!((code, kind), ("E1011", Some("symlink_not_followed")));
    } else {
        assert_eq!((code, kind), ("E1017", Some("module_discovery_limit")));
    }
    // The directory itself may be a symbolic link, which is not followed.
    #[cfg(unix)]
    {
        scratch.write("elsewhere/Other.tz", UNIT);
        std::os::unix::fs::symlink(scratch.path("elsewhere"), scratch.path("kit/linked")).unwrap();
        manifest("excludes = [\"docs\", \"examples/demo\", \"linked\"]\n");
        for (target, ..) in TARGETS {
            assert_eq!(
                selection(&kit, target),
                (owned(&["Top.tz", "examples/Shown.tz"]), Vec::new()),
                "{target}"
            );
        }
        manifest("excludes = [\"docs\", \"examples/demo\"]\n");
        let (code, kind, _) = load_error(&kit, "native");
        assert_eq!((code, kind), ("E1011", Some("symlink_not_followed")));
        fs::remove_file(scratch.path("kit/linked")).unwrap();
    }
    // The entry is spelled as the directory entry is, on every file system: `docs` here.
    manifest("excludes = [\"Docs\", \"examples/demo\"]\n");
    for (target, ..) in TARGETS {
        assert_eq!(
            load_error(&kit, target),
            (
                "E1011",
                Some("source_filename_case_mismatch"),
                "[sources] excludes lists 'Docs', but the directory entry is 'docs'; write it exactly as it is, including case".to_owned()
            ),
            "{target}"
        );
    }
    manifest("excludes = [\"docs\", \"examples/Demo\"]\n");
    assert_eq!(
        load_error(&kit, "native"),
        (
            "E1011",
            Some("source_filename_case_mismatch"),
            "[sources] excludes lists 'examples/Demo', but the directory entry is 'demo'; write it exactly as it is, including case".to_owned()
        )
    );
    // `excludes` lists directories: a file is refused, also on the way to one.
    scratch.write("kit/notes", "text\n");
    for (entry, target) in [("notes", "native"), ("notes/old", "wasm32")] {
        manifest(&format!(
            "excludes = [\"docs\", \"examples/demo\", \"{entry}\"]\n"
        ));
        assert_eq!(
            load_error(&kit, target),
            (
                "E1011",
                Some("invalid_source_path"),
                format!(
                    "[sources] excludes lists '{entry}', which is not a directory; [sources] lists directories"
                )
            )
        );
    }
}

/// The directories of `common` and of the target keys are checked whatever the target: each is
/// a real directory, spelled as its directory entry is.
#[test]
fn sources_directories_are_checked_for_every_target() {
    let scratch = Scratch::new("sources-directories");
    let kit = scratch.path("kit");
    scratch.write("kit/Top.tz", UNIT);
    scratch.write("kit/MacOS/Backend.tz", UNIT);
    scratch.write("kit/backends/d3d/Device.tz", UNIT);
    scratch.write("kit/Plain", "a file\n");
    fs::create_dir_all(scratch.path("kit/Windows")).unwrap();
    let manifest = |section: &str| scratch.write("kit/Tsuzuri.toml", &sources_manifest(section));
    // Every target reports the same directory, also the targets that do not use it.
    let refused = |section: &str, kind: &str, message: &str| {
        manifest(section);
        for (target, ..) in TARGETS {
            assert_eq!(
                load_error(&kit, target),
                ("E1011", Some(kind), message.to_owned()),
                "{section} for {target}"
            );
        }
    };
    const MISSING: &str = "which does not exist; create the directory or remove the entry";
    refused(
        "macos = [\"MacOS\"]\nlinux = [\"Linux\"]\n",
        "invalid_source_path",
        &format!("[sources] linux lists 'Linux', {MISSING}"),
    );
    refused(
        "common = [\"Core\"]\n",
        "invalid_source_path",
        &format!("[sources] common lists 'Core', {MISSING}"),
    );
    refused(
        "windows = [\"backends/vulkan\"]\n",
        "invalid_source_path",
        &format!("[sources] windows lists 'backends/vulkan', {MISSING}"),
    );
    refused(
        "wasm = [\"web/canvas\"]\n",
        "invalid_source_path",
        &format!("[sources] wasm lists 'web/canvas', {MISSING}"),
    );
    refused(
        "unix = [\"Plain\"]\n",
        "invalid_source_path",
        "[sources] unix lists 'Plain', which is not a directory; [sources] lists directories",
    );
    refused(
        "unix = [\"Plain/Below\"]\n",
        "invalid_source_path",
        "[sources] unix lists 'Plain/Below', which is not a directory; [sources] lists directories",
    );
    // `MacOS` is there; a file system that ignores case would find it as `macOS` too.
    refused(
        "macos = [\"macOS\"]\n",
        "source_filename_case_mismatch",
        "[sources] macos lists 'macOS', but the directory entry is 'MacOS'; write it exactly as it is, including case",
    );
    refused(
        "windows = [\"Backends/d3d\"]\n",
        "source_filename_case_mismatch",
        "[sources] windows lists 'Backends/d3d', but the directory entry is 'backends'; write it exactly as it is, including case",
    );
    refused(
        "common = [\"backends/D3D\"]\n",
        "source_filename_case_mismatch",
        "[sources] common lists 'backends/D3D', but the directory entry is 'd3d'; write it exactly as it is, including case",
    );
    #[cfg(unix)]
    {
        scratch.write("elsewhere/Other.tz", UNIT);
        std::os::unix::fs::symlink(scratch.path("elsewhere"), scratch.path("kit/Linked")).unwrap();
        std::os::unix::fs::symlink(scratch.path("elsewhere"), scratch.path("kit/backends/far"))
            .unwrap();
        for entry in ["Linked", "backends/far"] {
            refused(
                &format!("common = [\"MacOS\"]\nlinux = [\"{entry}\"]\n"),
                "symlink_not_followed",
                &format!(
                    "[sources] linux lists '{entry}', which is or passes through a symbolic link; module discovery does not follow symbolic links"
                ),
            );
        }
        fs::remove_file(scratch.path("kit/Linked")).unwrap();
        fs::remove_file(scratch.path("kit/backends/far")).unwrap();
    }
    // Directories that are there, one of them empty.
    manifest("macos = [\"MacOS\"]\nwindows = [\"Windows\", \"backends/d3d\"]\n");
    for (target, os, _) in TARGETS {
        let (selected, inactive) = selection(&kit, target);
        let mut all = selected.clone();
        all.extend(inactive);
        all.sort();
        assert_eq!(
            all,
            owned(&["MacOS/Backend.tz", "Top.tz", "backends/d3d/Device.tz"]),
            "{target}"
        );
        assert_eq!(
            selected.contains(&"MacOS/Backend.tz".to_owned()),
            os == Some("macos"),
            "{target}"
        );
        assert_eq!(
            selected.contains(&"backends/d3d/Device.tz".to_owned()),
            os == Some("windows"),
            "{target}"
        );
    }
}

/// With an explicit `common`, a directory that no key lists is no part of the package for any
/// target: the content hash of the directory and of a commit, the package store, the `.tzlib`,
/// `fmt` and `audit` leave it out, as the load does.
#[test]
fn sources_with_an_explicit_common_leave_unlisted_directories_out() {
    let scratch = Scratch::new("sources-explicit");
    let manifest = sources_manifest(
        "common = [\"Core\"]\nexcludes = [\"docs\"]\nmacos = [\"MacOS\"]\nwindows = [\"Windows\"]\n",
    );
    let files = [
        ("Tsuzuri.toml", manifest.as_str()),
        ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
        ("Core/Shared.tz", UNIT),
        ("MacOS/Backend.tz", UNIT),
        ("Windows/Backend.tz", UNIT),
    ];
    // Neither parses: a command that read one of them would fail.
    let left_out = [
        ("Tools/Generate.tz", "def  broken ::: (((\n"),
        ("docs/Sample.tz", "def  broken ::: (((\n"),
    ];
    write_files(&scratch, "kit", &files);
    write_files(&scratch, "kit", &left_out);
    let expected = sha256_of(&files);
    // The directory and the commit, which has the files that are left out too.
    let repository = scratch.repository("kit");
    let committed: Vec<(&str, &[u8])> = files
        .iter()
        .chain(&left_out)
        .map(|(path, text)| (*path, text.as_bytes()))
        .collect();
    let rev = repository.commit(&committed);
    let url = repository.url();
    let output = scratch.here(&["publish", "kit", "--git", &url, "--rev", &rev]);
    assert_success(&output);
    let entry = String::from_utf8(output.stdout).unwrap();
    assert!(
        entry.contains(&format!("\"sha256\": \"{expected}\"")),
        "{entry}"
    );
    for directory in ["Tools", "docs"] {
        assert!(
            !scratch.store(&expected).join(directory).exists(),
            "{directory}"
        );
    }
    // The `.tzlib` holds the files of every target and nothing else.
    fs::create_dir_all(scratch.path("dist")).unwrap();
    let built = native("dist/kit.tzlib");
    assert_success(&scratch.here(&["build", "kit", "--emit", "tzlib", "-o", &built]));
    assert!(
        fs::read(scratch.path("dist/kit.tzlib")).unwrap() == reference_tzlib(&files, None),
        "the .tzlib is the one of the layout"
    );
    // The commands that read the sources of every target do not read them either.
    for arguments in [
        &["fmt", "--check", "kit"][..],
        &["audit", "kit", "--deny-warnings"],
        &["audit", "kit", "--target", "x86_64-pc-windows-msvc"],
        &["check", "kit", "--target", "wasm32"],
    ] {
        assert_success(&scratch.here(arguments));
    }
}

/// A git dependency whose commit spells a directory of its `[sources]` in another case is
/// refused, as such a package directory and such a `.tzlib` are. The package store may lack a
/// listed directory, so leaving the directory out would lose its sources without a word.
#[test]
fn sources_of_a_git_dependency_are_spelled_as_its_commit_has_them() {
    let scratch = Scratch::new("sources-git-case");
    for (index, (section, files, key, entry, found)) in [
        (
            "common = [\"Core\"]\n",
            ["Value.tz", "core/Helper.tz"],
            "common",
            "Core",
            "core",
        ),
        (
            "common = [\"Core\"]\nmacos = [\"MacOS\"]\n",
            ["Core/Helper.tz", "macOS/Os.tz"],
            "macos",
            "MacOS",
            "macOS",
        ),
        (
            "excludes = [\"Docs\"]\n",
            ["Value.tz", "docs/Sample.tz"],
            "excludes",
            "Docs",
            "docs",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let manifest = sources_manifest(section);
        let mut committed = vec![("Tsuzuri.toml", manifest.as_bytes())];
        committed.extend(files.map(|file| (file, UNIT.as_bytes())));
        let repository = scratch.repository(&format!("kit{index}"));
        let rev = repository.commit(&committed);
        let app = format!("app{index}");
        scratch.write(
            &format!("{app}/Tsuzuri.toml"),
            &app_manifest(&git_dependency("kit", &repository.url(), &rev)),
        );
        scratch.write(
            &format!("{app}/Main.tz"),
            "def main :: unit -> i32 = \\() -> 0\n",
        );
        assert_error(
            &scratch.here(&["fetch", &app]),
            "E1011",
            &format!(
                "[sources] {key} of git dependency 'kit' lists '{entry}', but the directory in its commit is '{found}'"
            ),
        );
    }
}

/// Copilot review of PR #339: a git dependency whose commit has a file or a symbolic link where
/// its `[sources]` lists a directory is refused, as such a package directory is. A symbolic link
/// that `excludes` lists, and a directory that the commit does not have, are no error.
#[test]
fn sources_of_a_git_dependency_are_directories_of_its_commit() {
    let scratch = Scratch::new("sources-git-kinds");
    for (index, (section, mode, path, message)) in [
        (
            "windows = [\"Windows\"]\n",
            "100644",
            "Windows",
            Some((
                "E1011",
                "[sources] windows of git dependency 'kit' lists 'Windows', which is not a directory; [sources] lists directories",
            )),
        ),
        (
            "windows = [\"Windows\"]\n",
            "120000",
            "Windows",
            Some((
                "E1011",
                "[sources] windows of git dependency 'kit' lists 'Windows', which is or passes through a symbolic link; module discovery does not follow symbolic links",
            )),
        ),
        (
            "macos = [\"Apple/MacOS\"]\n",
            "120000",
            "Apple",
            Some((
                "E1011",
                "[sources] macos of git dependency 'kit' lists 'Apple/MacOS', which is or passes through a symbolic link; module discovery does not follow symbolic links",
            )),
        ),
        ("excludes = [\"Docs\"]\n", "120000", "Docs", None),
        ("excludes = [\"Docs.tz\"]\n", "120000", "Docs.tz", None),
        ("windows = [\"Windows\"]\n", "100644", "Other", None),
    ]
    .into_iter()
    .enumerate()
    {
        let manifest = sources_manifest(section);
        let repository = scratch.repository(&format!("kit{index}"));
        let entries: Vec<Entry> = vec![
            (
                "Tsuzuri.toml".to_owned(),
                "100644",
                "blob",
                repository.blob(manifest.as_bytes()),
            ),
            (
                "Top.tz".to_owned(),
                "100644",
                "blob",
                repository.blob(UNIT.as_bytes()),
            ),
            (path.to_owned(), mode, "blob", repository.blob(b"Top.tz")),
        ];
        let rev = repository.commit_entries(&entries);
        let app = format!("app{index}");
        scratch.write(
            &format!("{app}/Tsuzuri.toml"),
            &app_manifest(&git_dependency("kit", &repository.url(), &rev)),
        );
        scratch.write(
            &format!("{app}/Main.tz"),
            "def main :: unit -> i32 = \\() -> 0\n",
        );
        let output = scratch.here(&["fetch", &app]);
        match message {
            Some((code, message)) => assert_error(&output, code, message),
            None => assert_success(&output),
        }
    }
}

/// A check for another target than this machine's keeps the knowledge graph of this machine's
/// target where `[sources]` selects sources by target, and writes it where it selects none.
#[test]
fn checks_for_another_target_keep_the_knowledge_graph_of_this_machine() {
    let scratch = Scratch::new("sources-kg");
    let other = if cfg!(windows) { MAC } else { WINDOWS };
    let graph = scratch.path("kg");
    let check = |target: &str| {
        assert_success(&scratch.here_with(
            &["check", "kit", "--target", target],
            &[("TSUZURI_KG", Path::new("")), ("TSUZURI_KG_DIR", &graph)],
        ));
    };
    let manifest = sources_manifest("macos = [\"MacOS\"]\nwindows = [\"Windows\"]\n");
    write_files(
        &scratch,
        "kit",
        &[
            ("Tsuzuri.toml", manifest.as_str()),
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
            ("MacOS/Os.tz", UNIT),
            ("Windows/Os.tz", UNIT),
        ],
    );
    check(other);
    assert!(!graph.exists());
    check("native");
    let written = fs::read(graph.join("manifest.json")).unwrap();
    check(other);
    assert_eq!(fs::read(graph.join("manifest.json")).unwrap(), written);
    // `--kg` asks for the graph of the other target.
    assert_success(&scratch.here_with(
        &["check", "kit", "--target", other, "--kg"],
        &[("TSUZURI_KG_DIR", &graph)],
    ));
    assert_ne!(fs::read(graph.join("manifest.json")).unwrap(), written);
    // Without a target key every target has the same sources, and the graph is theirs.
    fs::remove_dir_all(&graph).unwrap();
    scratch.write(
        "kit/Tsuzuri.toml",
        &sources_manifest("excludes = [\"docs\"]\n"),
    );
    check(other);
    assert!(graph.join("manifest.json").is_file());
    let plain_manifest = fs::read_to_string(graph.join("manifest.json")).unwrap();
    assert!(!plain_manifest.contains("\"target\""), "{plain_manifest}");
    // Target-independent `build --target wasm32 -O0` still writes the KG without `"target"`.
    fs::remove_dir_all(&graph).unwrap();
    assert_success(&scratch.here_with(
        &[
            "build",
            "kit",
            "--target",
            "wasm32",
            "-O0",
            "--emit",
            "llvm",
            "-o",
            scratch.path("plain.ll").to_str().unwrap(),
        ],
        &[("TSUZURI_KG_DIR", &graph)],
    ));
    let plain_wasm_manifest = fs::read_to_string(graph.join("manifest.json")).unwrap();
    assert_eq!(plain_wasm_manifest, plain_manifest);

    // GA43: target-dependent `[sources]` project keeps host KG across `build -O0` and `test` for
    // `wasm32`, records `"target"`, reports target mismatch on `--no-refresh`, refreshes by
    // default, and rejects cross-target `test --affected` / `kg impact --from` with `E2000`.
    let host_key = tsuzuri::target::TargetProfile::host().cache_key();
    let host_dir = scratch.path("ga43-host-kg");
    let wasm_dir = scratch.path("ga43-wasm-kg");
    let src_manifest = sources_manifest(
        "macos = [\"Mac\"]\nlinux = [\"Linux\"]\nwindows = [\"Windows\"]\nwasm = [\"Wasm\"]\n",
    );
    write_files(
        &scratch,
        "ga43",
        &[
            ("Tsuzuri.toml", src_manifest.as_str()),
            (
                "Main.tz",
                "def main :: unit -> i32 = \\() -> Kit::Plat.name ()\ntest \"ok\" = Test.is_true (Kit::Plat.name () == 0)\n",
            ),
            (
                "Mac/Plat.tz",
                "namespace Kit\ndef name :: unit -> i32 = \\() -> 0\n",
            ),
            (
                "Linux/Plat.tz",
                "namespace Kit\ndef name :: unit -> i32 = \\() -> 0\n",
            ),
            (
                "Windows/Plat.tz",
                "namespace Kit\ndef name :: unit -> i32 = \\() -> 0\n",
            ),
            (
                "Wasm/Plat.tz",
                "namespace Kit\ndef name :: unit -> i32 = \\() -> 0\n",
            ),
        ],
    );
    assert_success(&scratch.here_with(&["check", "ga43"], &[("TSUZURI_KG_DIR", &host_dir)]));
    let host_manifest = fs::read_to_string(host_dir.join("manifest.json")).unwrap();
    assert!(
        host_manifest.contains(&format!("\"target\": \"{host_key}\"")),
        "{host_manifest}"
    );
    assert_success(&scratch.here_with(
        &[
            "build",
            "ga43",
            "--target",
            "wasm32",
            "-O0",
            "--emit",
            "llvm",
            "-o",
            scratch.path("ga43.ll").to_str().unwrap(),
        ],
        &[("TSUZURI_KG_DIR", &host_dir)],
    ));
    assert_eq!(
        fs::read_to_string(host_dir.join("manifest.json")).unwrap(),
        host_manifest
    );
    assert_success(&scratch.here_with(
        &["test", "ga43", "--target", "wasm32", "--list"],
        &[("TSUZURI_KG_DIR", &host_dir)],
    ));
    assert_eq!(
        fs::read_to_string(host_dir.join("manifest.json")).unwrap(),
        host_manifest
    );
    // `--kg` writes the wasm32 graph with `"target": "wasm32"`.
    assert_success(&scratch.here_with(
        &["check", "ga43", "--target", "wasm32", "--kg"],
        &[("TSUZURI_KG_DIR", &wasm_dir)],
    ));
    let wasm_manifest = fs::read_to_string(wasm_dir.join("manifest.json")).unwrap();
    assert!(
        wasm_manifest.contains("\"target\": \"wasm32\""),
        "{wasm_manifest}"
    );
    // `--no-refresh` names the target mismatch instead of `"sources changed"`.
    assert_error(
        &scratch.here_with(
            &["kg", "brief", "--project", "--path", "ga43", "--no-refresh"],
            &[("TSUZURI_KG_DIR", &wasm_dir)],
        ),
        "E2009",
        &format!("written for target wasm32, not {host_key}"),
    );
    // `test --affected` and `kg impact --from` reject cross-target base graphs with `E2000`.
    for args in [
        vec!["test", "ga43", "--affected", wasm_dir.to_str().unwrap()],
        vec![
            "kg",
            "impact",
            "--from",
            wasm_dir.to_str().unwrap(),
            "--path",
            "ga43",
        ],
    ] {
        let output = scratch.here_with(&args, &[("TSUZURI_KG_DIR", &host_dir)]);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains("error[E2000]")
                && stderr(&output).contains("wasm32")
                && stderr(&output).contains(host_key),
            "{args:?}: {}",
            stderr(&output)
        );
    }
    // Non-host `test --affected` checks target compatibility before opening head and never
    // overwrites `ga43/target/tz/kg`, for both mismatching and matching base graphs.
    let host_plat = if cfg!(target_os = "macos") {
        "Mac/Plat.tz"
    } else if cfg!(windows) {
        "Windows/Plat.tz"
    } else {
        "Linux/Plat.tz"
    };
    assert_success(&scratch.here(&["check", "ga43"]));
    let default_nodes = scratch.path("ga43/target/tz/kg/nodes.jsonl");
    let before = fs::read_to_string(&default_nodes).unwrap();
    assert!(before.contains(host_plat), "{before}");
    assert!(!before.contains("Wasm/Plat.tz"), "{before}");
    let mismatch = scratch.here(&[
        "test",
        "ga43",
        "--target",
        "wasm32",
        "--affected",
        host_dir.to_str().unwrap(),
        "--list",
    ]);
    assert_eq!(mismatch.status.code(), Some(2), "{}", stderr(&mismatch));
    assert!(
        stderr(&mismatch).contains("error[E2000]")
            && stderr(&mismatch).contains("wasm32")
            && stderr(&mismatch).contains(host_key),
        "{}",
        stderr(&mismatch)
    );
    assert_eq!(fs::read_to_string(&default_nodes).unwrap(), before);
    assert_success(&scratch.here(&[
        "test",
        "ga43",
        "--target",
        "wasm32",
        "--affected",
        wasm_dir.to_str().unwrap(),
        "--list",
    ]));
    assert_eq!(fs::read_to_string(&default_nodes).unwrap(), before);
    // Default `kg` command refreshes the graph to the host target.
    assert_success(&scratch.here_with(
        &["kg", "brief", "--project", "--path", "ga43"],
        &[("TSUZURI_KG_DIR", &wasm_dir)],
    ));
    assert!(
        fs::read_to_string(wasm_dir.join("manifest.json"))
            .unwrap()
            .contains(&format!("\"target\": \"{host_key}\""))
    );

    // Same cross-target rejection for `@cfg` projects; comparing a target-independent graph
    // (`target: None`) with a target-specific graph (`target: Some(host)`) is allowed.
    let cfg_plain = scratch.path("ga43-cfg-plain");
    let cfg_host = scratch.path("ga43-cfg-host");
    let cfg_wasm = scratch.path("ga43-cfg-wasm");
    write_files(
        &scratch,
        "ga43cfg",
        &[
            ("Tsuzuri.toml", &app_manifest("")),
            (
                "Main.tz",
                "def val :: unit -> i32 = \\() -> 0\ndef main :: unit -> i32 = \\() -> val ()\ntest \"ok\" = Test.is_true (val () == 0)\n",
            ),
        ],
    );
    assert_success(&scratch.here_with(
        &["check", "ga43cfg", "--kg"],
        &[("TSUZURI_KG_DIR", &cfg_plain)],
    ));
    assert!(
        !fs::read_to_string(cfg_plain.join("manifest.json"))
            .unwrap()
            .contains("\"target\"")
    );
    write_files(
        &scratch,
        "ga43cfg",
        &[
            ("Tsuzuri.toml", &app_manifest("")),
            (
                "Main.tz",
                "@cfg(family = \"wasm\")\ndef val :: unit -> i32 = \\() -> 0\n@cfg(not(family = \"wasm\"))\ndef val :: unit -> i32 = \\() -> 0\ndef main :: unit -> i32 = \\() -> val ()\ntest \"ok\" = Test.is_true (val () == 0)\n",
            ),
        ],
    );
    assert_success(&scratch.here_with(
        &["check", "ga43cfg", "--kg"],
        &[("TSUZURI_KG_DIR", &cfg_host)],
    ));
    assert!(
        fs::read_to_string(cfg_host.join("manifest.json"))
            .unwrap()
            .contains(&format!("\"target\": \"{host_key}\""))
    );
    assert_success(&scratch.here_with(
        &[
            "kg",
            "impact",
            "--from",
            cfg_plain.to_str().unwrap(),
            "--path",
            "ga43cfg",
        ],
        &[("TSUZURI_KG_DIR", &cfg_host)],
    ));
    assert_success(&scratch.here_with(
        &["check", "ga43cfg", "--target", "wasm32", "--kg"],
        &[("TSUZURI_KG_DIR", &cfg_wasm)],
    ));
    for args in [
        vec!["test", "ga43cfg", "--affected", cfg_wasm.to_str().unwrap()],
        vec![
            "kg",
            "impact",
            "--from",
            cfg_wasm.to_str().unwrap(),
            "--path",
            "ga43cfg",
        ],
    ] {
        let output = scratch.here_with(&args, &[("TSUZURI_KG_DIR", &cfg_host)]);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains("error[E2000]")
                && stderr(&output).contains("wasm32")
                && stderr(&output).contains(host_key),
            "{args:?}: {}",
            stderr(&output)
        );
    }
}

/// E31 with E28, found when the train was integrated: the sources of other targets are inputs of
/// the project too. No output replaces one, and `doc` replaces no directory that holds one. The
/// directory of `wasm` is for another target on every machine that runs the tests.
#[test]
fn outputs_leave_the_sources_of_other_targets_alone() {
    let scratch = Scratch::new("sources-outputs");
    let manifest = |more: &str| sources_manifest(&format!("wasm = [\"Wasm\"{more}]\n"));
    write_files(
        &scratch,
        "kit",
        &[
            ("Tsuzuri.toml", manifest("").as_str()),
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
            ("Wasm/Os.tz", UNIT),
        ],
    );
    // The file of a source of another target under another name.
    if cfg!(unix) {
        fs::hard_link(scratch.path("kit/Wasm/Os.tz"), scratch.path("kit/linked")).unwrap();
        assert_error(
            &scratch.here(&["build", "kit", "-o", "kit/linked"]),
            "E2003",
            "refusing to overwrite the input source",
        );
    }
    // A directory of documentation that comes to hold a source of another target.
    assert_success(&scratch.here(&["doc", "kit", "-o", "kit/docs"]));
    scratch.write("kit/docs/Extra.tz", UNIT);
    scratch.write("kit/Tsuzuri.toml", &manifest(", \"docs\""));
    assert_error(
        &scratch.here(&["doc", "kit", "-o", "kit/docs"]),
        "E2003",
        "documentation output must not contain project sources",
    );
    for source in ["kit/Wasm/Os.tz", "kit/docs/Extra.tz"] {
        assert_eq!(
            fs::read_to_string(scratch.path(source)).unwrap(),
            UNIT,
            "{source}"
        );
    }
}

/// The commands for every target do not depend on the machine (invariant 2, D4): a package
/// whose sources are all for another target is packed, published and read from its `.tzlib` as
/// one with sources for this machine is. No machine of the tests is `wasm`.
#[test]
fn a_package_with_sources_for_other_targets_only_is_packed_on_every_machine() {
    let scratch = Scratch::new("sources-other-only");
    let manifest = sources_manifest("wasm = [\"Web\"]\n");
    let files = [("Tsuzuri.toml", manifest.as_str()), ("Web/Api.tz", UNIT)];
    write_files(&scratch, "kit", &files);
    let archive = scratch.path("kit.tzlib");
    let archive = archive.to_str().unwrap();
    assert_success(&scratch.here(&["build", "kit", "--emit", "tzlib", "-o", archive]));
    assert_eq!(fs::read(archive).unwrap(), reference_tzlib(&files, None));
    let output = scratch.here(&[
        "publish",
        "kit",
        "--tzlib-url",
        "https://example.com/kit-0.1.0.tzlib",
    ]);
    assert_success(&output);
    let sha256 = format!("\"sha256\": \"{}\"", sha256_of(&files));
    assert!(
        String::from_utf8_lossy(&output.stdout).contains(&sha256),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    for command in ["check", "audit"] {
        assert_success(&scratch.here(&[command, archive]));
    }
    // `doc` writes the index of a package without modules for this machine, not the std pages.
    assert_success(&scratch.here(&["doc", archive, "-o", "docs"]));
    let pages: Vec<_> = fs::read_dir(scratch.path("docs"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".md"))
        .collect();
    assert_eq!(pages, ["index.md"]);
}

/// Copilot review of PR #339 (round 2): a package whose sources are all for another target is a
/// package, not std, for `test --doc` too: it has no doc examples for this machine.
#[test]
fn a_package_with_sources_for_other_targets_only_has_no_doc_examples_here() {
    let scratch = Scratch::new("sources-other-doc");
    let manifest = sources_manifest("wasm = [\"Web\"]\n");
    write_files(
        &scratch,
        "kit",
        &[
            ("Tsuzuri.toml", manifest.as_str()),
            (
                "Web/Api.tz",
                "/// ```tsuzuri\n/// let _x = 1\n/// ```\ndef one :: i64 = 1\n",
            ),
        ],
    );
    let output = scratch.here(&["test", "kit", "--doc", "--list"]);
    assert_success(&output);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
}

/// Copilot review of PR #339 (round 3): a symbolic link that `excludes` lists is left out
/// whatever its name, also one with the name of a source (`Docs.tz`) that links a directory.
#[cfg(unix)]
#[test]
fn an_excluded_link_with_the_name_of_a_source_is_left_out() {
    let scratch = Scratch::new("sources-excluded-link");
    let manifest = sources_manifest("excludes = [\"Docs.tz\"]\n");
    write_files(
        &scratch,
        "kit",
        &[
            ("Tsuzuri.toml", manifest.as_str()),
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
        ],
    );
    fs::create_dir_all(scratch.path("outside")).unwrap();
    std::os::unix::fs::symlink(scratch.path("outside"), scratch.path("kit/Docs.tz")).unwrap();
    for arguments in [&["check", "kit"][..], &["fmt", "--check", "kit"]] {
        assert_success(&scratch.here(arguments));
    }
}

/// Copilot review of PR #339: a path dependency inside the package is a package of its own also
/// when its path has a `..` part (`vendor/../vendor/dep`). `fmt` resolves the path part by part,
/// as the walk of the dependencies does, and leaves the files of the dependency alone, also those
/// that its own `[sources]` leaves out.
#[test]
fn fmt_leaves_a_path_dependency_with_a_parent_part_alone() {
    let scratch = Scratch::new("sources-fmt-dependency");
    let raw = "def  raw ::   i64\nfn raw   =  1\n";
    let manifest = format!(
        "{}\n[dependencies]\ndep = {{ path = \"vendor/../vendor/dep\" }}\n",
        sources_manifest("wasm = [\"Web\"]\n")
    );
    write_files(
        &scratch,
        "kit",
        &[
            ("Tsuzuri.toml", manifest.as_str()),
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
            ("Web/Api.tz", UNIT),
            (
                "vendor/dep/Tsuzuri.toml",
                "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n\n[sources]\nexcludes = [\"docs\"]\n",
            ),
            ("vendor/dep/Raw.tz", raw),
            ("vendor/dep/docs/Broken.tz", "this is no source (((\n"),
        ],
    );
    assert_success(&scratch.here(&["fmt", "--check", "kit"]));
    assert_success(&scratch.here(&["fmt", "kit"]));
    assert_eq!(
        fs::read_to_string(scratch.path("kit/vendor/dep/Raw.tz")).unwrap(),
        raw
    );
}

#[test]
fn fmt_excludes_directory_dependency_named_tzlib_even_when_cwd_has_matching_file() {
    let scratch = Scratch::new("ga38-fmt-tzlib-named-dir");
    let raw = "def  raw ::   i64\nfn raw   =  1\n";
    let manifest = format!(
        "{}\n[dependencies]\ndep = {{ path = \"vendor/dep.tzlib\" }}\n",
        sources_manifest("wasm = [\"Web\"]\n")
    );
    // Regular file at cwd-relative `vendor/dep.tzlib`, while `app/vendor/dep.tzlib` is a directory
    // dependency holding its own manifest and a transitive path dependency.
    scratch.write("vendor/dep.tzlib", "not a package\n");
    write_files(
        &scratch,
        "app",
        &[
            ("Tsuzuri.toml", manifest.as_str()),
            ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
            ("Web/Api.tz", UNIT),
            (
                "vendor/dep.tzlib/Tsuzuri.toml",
                "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n\n[dependencies]\ninner = { path = \"inner\" }\n",
            ),
            ("vendor/dep.tzlib/Raw.tz", raw),
            (
                "vendor/dep.tzlib/inner/Tsuzuri.toml",
                "[package]\nname = \"inner\"\nversion = \"0.1.0\"\n",
            ),
            ("vendor/dep.tzlib/inner/Deep.tz", raw),
        ],
    );
    assert_success(&scratch.here(&["fmt", "--check", "app"]));
    assert_success(&scratch.here(&["fmt", "app"]));
    assert_eq!(
        fs::read_to_string(scratch.path("app/vendor/dep.tzlib/Raw.tz")).unwrap(),
        raw
    );
    assert_eq!(
        fs::read_to_string(scratch.path("app/vendor/dep.tzlib/inner/Deep.tz")).unwrap(),
        raw
    );
}

const BACKEND_MANIFEST: &str = "[package]\nname = \"backend\"\nversion = \"1.0.0\"\n\n[sources]\nexcludes = [\"docs\", \"examples/demo\"]\nmacos = [\"MacOS\"]\nwindows = [\"Windows\"]\n";
/// The module `Backend::Platform::Os` of each operating system: one name with another type,
/// so that code that uses it checks for one of the two targets only.
const BACKEND_MAC: &str = "namespace Backend::Platform\n\ndef name :: i64\nfn name = 1\n";
const BACKEND_WINDOWS: &str =
    "namespace Backend::Platform\n\ndef name :: string\nfn name = \"windows\"\n";
const USE_MAC: &str = "def id :: i64\nfn id = Backend::Platform::Os.name()\n";
const USE_WINDOWS: &str = "def id :: string\nfn id = Backend::Platform::Os.name()\n";
const MAC: &str = "aarch64-apple-darwin";
const WINDOWS: &str = "x86_64-pc-windows-msvc";

/// The files of the package `backend` for every target: what its content hash, its commit in
/// the package store and its `.tzlib` hold. `docs` and `examples/demo` are no part of it.
fn backend_files() -> [(&'static str, &'static str); 4] {
    [
        ("Tsuzuri.toml", BACKEND_MANIFEST),
        ("Value.tz", "def value :: i64\nfn value = 7\n"),
        ("MacOS/Os.tz", BACKEND_MAC),
        ("Windows/Os.tz", BACKEND_WINDOWS),
    ]
}

/// E31 with E28 and E29: a package with `excludes` and directories of two operating systems has
/// one content hash as a directory, as a commit and as a `.tzlib`, and a package that depends on
/// it in any of those forms checks the directory of the target that `--target` names.
#[test]
fn sources_follow_the_target_in_dependencies_of_every_kind() {
    let scratch = Scratch::new("sources-kinds");
    let files = backend_files();
    write_files(&scratch, "backend", &files);
    // What `excludes` leaves out is not read: none of this parses or checks.
    let excluded = [
        ("docs/Sample.tz", "not a source (((\n"),
        (
            "examples/demo/Main.tz",
            "def main :: unit -> i32 = \\() -> missing\n",
        ),
    ];
    write_files(&scratch, "backend", &excluded);
    let expected = sha256_of(&files);
    let sha_line = format!("\"sha256\": \"{expected}\"");

    // The commit has the excluded files too, and a symbolic link among them, which a
    // package may not have.
    let repository = scratch.repository("backend");
    let mut entries: Vec<Entry> = files
        .iter()
        .chain(&excluded)
        .map(|(path, text)| {
            let blob = repository.blob(text.as_bytes());
            ((*path).to_owned(), "100644", "blob", blob)
        })
        .collect();
    entries.push((
        "docs/Link.tz".to_owned(),
        "120000",
        "blob",
        repository.blob(b"../Value.tz"),
    ));
    let rev = repository.commit_entries(&entries);
    let url = repository.url();

    // The directory and the commit: `publish` compares the two hashes.
    let output = scratch.here(&["publish", "backend", "--git", &url, "--rev", &rev]);
    assert_success(&output);
    let entry = String::from_utf8(output.stdout).unwrap();
    assert!(entry.contains(&sha_line), "{entry}");
    assert!(!scratch.store(&expected).join("docs").exists());
    assert!(!scratch.store(&expected).join("examples").exists());
    for file in ["Value.tz", "MacOS/Os.tz", "Windows/Os.tz"] {
        assert!(scratch.store(&expected).join(file).is_file(), "{file}");
    }

    // The `.tzlib`: the bytes that the layout gives for the files of every target, whatever
    // the machine that writes it.
    fs::create_dir_all(scratch.path("dist")).unwrap();
    let built = native("dist/backend.tzlib");
    assert_success(&scratch.here(&["build", "backend", "--emit", "tzlib", "-o", &built]));
    let archive = fs::read(scratch.path("dist/backend.tzlib")).unwrap();
    assert!(
        archive == reference_tzlib(&files, None),
        "the .tzlib is the one of the layout"
    );
    let tzlib_url = "https://example.org/backend-1.0.0.tzlib";
    for arguments in [
        vec!["publish", "backend", "--tzlib-url", tzlib_url],
        vec![
            "publish",
            "backend",
            "--tzlib-url",
            tzlib_url,
            "--tzlib",
            &built,
        ],
    ] {
        let output = scratch.here(&arguments);
        assert_success(&output);
        let entry = String::from_utf8(output.stdout).unwrap();
        assert!(entry.contains(&sha_line), "{arguments:?}: {entry}");
    }
    // A `.tzlib` with a file of an excluded directory, or with a directory that is spelled
    // otherwise than `[sources]` lists it, is not one that `--emit tzlib` writes.
    let mut smuggled = files.to_vec();
    smuggled.push(("docs/Sample.tz", "def one :: i64\nfn one = 1\n"));
    let mut respelled = files.to_vec();
    respelled[2].0 = "Macos/Os.tz";
    for (files, detail) in [
        (
            &smuggled,
            "'docs/Sample.tz' is in a directory that [sources] of Tsuzuri.toml leaves out of the package",
        ),
        (
            &respelled,
            "[sources] macos of Tsuzuri.toml lists 'MacOS', but the directory is 'Macos'",
        ),
    ] {
        let error =
            tsuzuri::tzlib::Archive::decode(&reference_tzlib(files, None), Default::default())
                .unwrap_err();
        assert_eq!((error.code, error.kind), ("E2007", Some("tzlib_invalid")));
        assert!(error.message.contains(detail), "{}", error.message);
    }

    // A source for another target is not checked, and still has to parse to be packed and to
    // be published in either form; the error is at the file.
    for broken in ["MacOS/Os.tz", "Windows/Os.tz"] {
        let original = fs::read_to_string(scratch.path(&format!("backend/{broken}"))).unwrap();
        scratch.write(&format!("backend/{broken}"), "def name :: (((\n");
        for arguments in [
            vec!["build", "backend", "--emit", "tzlib", "-o", &built],
            vec!["publish", "backend", "--git", &url, "--rev", &rev],
            vec!["publish", "backend", "--tzlib-url", tzlib_url],
            vec![
                "publish",
                "backend",
                "--tzlib-url",
                tzlib_url,
                "--tzlib",
                &built,
            ],
        ] {
            let output = scratch.here(&arguments);
            assert_error(&output, "E0002", "");
            assert!(
                stderr(&output).contains(&native(&format!("backend/{broken}"))),
                "{arguments:?}: {}",
                stderr(&output)
            );
        }
        scratch.write(&format!("backend/{broken}"), &original);
    }
    assert_eq!(
        fs::read(scratch.path("dist/backend.tzlib")).unwrap(),
        archive
    );

    // The same package as a dependency of each kind: a registry entry of the commit, and one of
    // the `.tzlib` (E29) in an index of its own.
    let mut registry = RegistryFixture::new(&scratch);
    registry.add_entry("backend", "1.0.0", &url, &rev, &expected, &[]);
    let index_rev = registry.commit_index();
    let file = file_url(&scratch.path("dist/backend.tzlib"));
    let mut tzlib_registry = RegistryFixture {
        scratch: &scratch,
        repositories: BTreeMap::new(),
        versions: BTreeMap::new(),
        index: scratch.repository("tzlib-index"),
    };
    tzlib_registry.add_tzlib_entry("backend", "1.0.0", &file, &expected, &[]);
    let tzlib_index_rev = tzlib_registry.commit_index();
    let kinds: [(&str, String, bool); 6] = [
        (
            "directory",
            "backend = { path = \"../../backend\" }\n".to_owned(),
            false,
        ),
        (
            "tzlib-path",
            "backend = { path = \"../../dist/backend.tzlib\" }\n".to_owned(),
            false,
        ),
        (
            "tzlib-url",
            format!("backend = {{ tzlib = \"{file}\", sha256 = \"{expected}\" }}\n"),
            true,
        ),
        ("git", git_dependency("backend", &url, &rev), true),
        (
            "registry",
            format!(
                "backend = {{ version = \"1.0.0\" }}\n\n[registry]\nindex = \"{}\"\nrev = \"{index_rev}\"\n",
                registry.index.url()
            ),
            true,
        ),
        (
            "registry-tzlib",
            format!(
                "backend = {{ version = \"1.0.0\" }}\n\n[registry]\nindex = \"{}\"\nrev = \"{tzlib_index_rev}\"\n",
                tzlib_registry.index.url()
            ),
            true,
        ),
    ];
    for (kind, dependency, fetched) in &kinds {
        let app = format!("apps/{kind}");
        let write = |file: &str, text: &str| scratch.write(&format!("{app}/{file}"), text);
        write(
            "Tsuzuri.toml",
            &format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[sources]\nmacos = [\"Mac\"]\nwindows = [\"Win\"]\n\n[dependencies]\n{dependency}"
            ),
        );
        write(
            "Main.tz",
            "def main :: unit -> i32 = \\() -> (Backend::Value.value()) as i32\n",
        );
        write("Mac/Use.tz", USE_MAC);
        write("Win/Use.tz", USE_WINDOWS);
        if *fetched {
            assert_success(&scratch.here(&["fetch", &app]));
            let lock = fs::read_to_string(scratch.path(&format!("{app}/Tsuzuri.lock"))).unwrap();
            assert!(lock.contains(&sha_line), "{kind}: {lock}");
        }
        // Each target checks its own directory of the application against its own directory
        // of the dependency; the targets without one check neither.
        for target in [
            MAC,
            WINDOWS,
            "aarch64-pc-windows-gnu",
            "x86_64-unknown-linux-gnu",
            "wasm32",
            "native",
        ] {
            let output = scratch.here(&["check", &app, "--target", target]);
            assert!(
                output.status.success(),
                "{kind} for {target}: {}",
                stderr(&output)
            );
        }
        assert_success(&scratch.here(&["check", &app]));
        // The use of the other operating system does not check, and only where it is selected.
        for (file, wrong, fails, passes) in [
            ("Mac/Use.tz", USE_WINDOWS, MAC, WINDOWS),
            ("Win/Use.tz", USE_MAC, WINDOWS, MAC),
        ] {
            let right = fs::read_to_string(scratch.path(&format!("{app}/{file}"))).unwrap();
            write(file, wrong);
            let output = scratch.here(&["check", &app, "--target", fails]);
            assert_error(&output, "E1003", "");
            assert!(
                stderr(&output).contains(&native(&format!("{app}/{file}"))),
                "{kind} for {fails}: {}",
                stderr(&output)
            );
            let output = scratch.here(&["check", &app, "--target", passes]);
            assert!(
                output.status.success(),
                "{kind} for {passes}: {}",
                stderr(&output)
            );
            write(file, &right);
        }
    }
    // The program of this machine builds and runs with the package in both local forms.
    for kind in ["directory", "tzlib-path"] {
        assert_error(
            &scratch.here(&["run", &format!("apps/{kind}")]),
            "E2005",
            "program exited with code 7",
        );
    }
    // The fetched packages have the files of every target, and nothing of `excludes`: the
    // commit, which the git and the registry dependency share, and the unpacked `.tzlib`.
    for directory in [scratch.store(&expected), tzlib_store(&scratch, &expected)] {
        assert!(directory.join("MacOS/Os.tz").is_file(), "{directory:?}");
        assert!(directory.join("Windows/Os.tz").is_file(), "{directory:?}");
        assert!(!directory.join("docs").exists(), "{directory:?}");
        assert!(!directory.join("examples").exists(), "{directory:?}");
    }
}

#[test]
fn check_audit_and_fix_accept_a_library_directory_without_main() {
    let scratch = Scratch::new("library-dir-check");
    scratch.write(
        "dep/Tsuzuri.toml",
        "[package]\nname = \"dep\"\nversion = \"1.0.0\"\n",
    );
    let dep_source = "def answer :: i64 = 42\n";
    scratch.write("dep/Dep.tz", dep_source);
    scratch.write(
        "lib/Tsuzuri.toml",
        "[package]\nname = \"geometry\"\nversion = \"1.0.0\"\n\n[dependencies]\ndep = { path = \"../dep\" }\n",
    );
    scratch.write(
        "lib/Shapes.tz",
        "def area :: i64 -> i64 -> i64 = \\w h -> w * h + Dep::Dep.answer()\n",
    );
    for args in [
        &["check", "lib"][..],
        &["check", "lib", "--no-kg"][..],
        &["check", "lib", "--target", "wasm32"][..],
        &["audit", "lib"][..],
        &["audit", "lib", "--json"][..],
        &["fix", "lib"][..],
    ] {
        let output = scratch.here(args);
        assert_success(&output);
    }
    assert_eq!(
        fs::read_to_string(scratch.path("dep/Dep.tz")).unwrap(),
        dep_source
    );
    // `check` on a manifest directory without `Main.tz` writes the default knowledge graph.
    assert!(scratch.path("lib/target/tz/kg/manifest.json").is_file());

    // A type error is reported at the library source file itself.
    scratch.write("lib/Shapes.tz", "def broken :: i64 = \"oops\"\n");
    let output = scratch.here(&["check", "lib", "--no-kg"]);
    assert_error(&output, "E1003", "Shapes.tz");

    // `build`, `run`, and a manifest-less directory without `Main.tz` still report `E2001`.
    scratch.write("lib/Shapes.tz", "def area :: i64 -> i64 = \\w -> w\n");
    for args in [&["build", "lib"][..], &["run", "lib"][..]] {
        assert_error(&scratch.here(args), "E2001", "Main.tz");
    }
    scratch.write("plain/Shapes.tz", "def area :: i64 -> i64 = \\w -> w\n");
    assert_error(&scratch.here(&["check", "plain"]), "E2001", "Main.tz");
}

#[test]
fn standalone_tzlib_fetch_and_lockfile_missing_messages() {
    let scratch = Scratch::new("standalone-tzlib-fetch");
    let mut registry = RegistryFixture::new(&scratch);
    let (common_rev, common_sha256) = registry.publish("common", "1.0.0", &[], &value(42));
    let index_rev = registry.commit_index();
    let index = registry.index.url();
    let common_url = registry.repositories["common"].url();

    let geometry_manifest = format!(
        "[package]\nname = \"geometry\"\nversion = \"1.0.0\"\n\n[dependencies]\ncommon = {{ version = \"1.0.0\" }}\n\n[registry]\nindex = \"{index}\"\nrev = \"{index_rev}\"\n"
    );
    scratch.write("geometry/Tsuzuri.toml", &geometry_manifest);
    scratch.write(
        "geometry/Shapes.tz",
        "def value :: unit -> i64 = \\() -> Common::Value.value()\n",
    );
    assert_success(&scratch.here(&["fetch", "geometry"]));
    assert_success(&scratch.here(&[
        "build",
        "geometry",
        "--emit",
        "tzlib",
        "-o",
        "standalone/geometry.tzlib",
    ]));

    // Before `fetch`, standalone `.tzlib` reports D2 naming `tsuzuri fetch <file>` and `registry`.
    assert_error(
        &scratch.here(&["check", "standalone/geometry.tzlib"]),
        "E2007",
        "Tsuzuri.lock is missing; run tsuzuri fetch standalone/geometry.tzlib to download the registry dependencies and record them",
    );

    // `fetch standalone/geometry.tzlib` writes the canonical lockfile next to it and unlocks tools.
    assert_success(&scratch.here(&["fetch", "standalone/geometry.tzlib"]));
    let expected_lock = format!(
        "{{\n  \"format\": 2,\n  \"packages\": [\n    {{\n      \"name\": \"common\",\n      \"version\": \"1.0.0\",\n      \"git\": \"{common_url}\",\n      \"rev\": \"{common_rev}\",\n      \"sha256\": \"{common_sha256}\"\n    }}\n  ]\n}}\n"
    );
    assert_eq!(
        fs::read_to_string(scratch.path("standalone/Tsuzuri.lock")).unwrap(),
        expected_lock
    );
    assert_success(&scratch.here(&["check", "standalone/geometry.tzlib"]));
    assert_success(&scratch.here(&["audit", "standalone/geometry.tzlib"]));
    assert_success(&scratch.here(&[
        "doc",
        "standalone/geometry.tzlib",
        "-o",
        scratch.path("docs").to_str().unwrap(),
    ]));

    // D1: reject when `Tsuzuri.toml` sits in the same directory, writing nothing.
    scratch.write("with-manifest/Tsuzuri.toml", &app_manifest(""));
    fs::copy(
        scratch.path("standalone/geometry.tzlib"),
        scratch.path("with-manifest/geometry.tzlib"),
    )
    .unwrap();
    let output = scratch.here(&["fetch", "with-manifest/geometry.tzlib"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("error[E2000]")
            && stderr(&output).contains("Tsuzuri.toml exists in the same directory"),
        "{}",
        stderr(&output)
    );
    assert!(!scratch.path("with-manifest/Tsuzuri.lock").exists());

    // D1: reject when another `.tzlib` sits in the same directory and any needs a lockfile.
    fs::create_dir_all(scratch.path("shared")).unwrap();
    fs::copy(
        scratch.path("standalone/geometry.tzlib"),
        scratch.path("shared/geometry.tzlib"),
    )
    .unwrap();
    let plain_files = [
        (
            "Tsuzuri.toml",
            "[package]\nname = \"plain\"\nversion = \"1.0.0\"\n",
        ),
        ("One.tz", "def one :: i64 = 1\n"),
    ];
    fs::write(
        scratch.path("shared/plain.tzlib"),
        reference_tzlib(&plain_files, None),
    )
    .unwrap();
    for name in ["shared/geometry.tzlib", "shared/plain.tzlib"] {
        let output = scratch.here(&["fetch", name]);
        assert_eq!(output.status.code(), Some(2), "{name}");
        assert!(
            stderr(&output).contains("error[E2000]")
                && stderr(&output).contains(
                    "another .tzlib exists in the same directory and requires a Tsuzuri.lock"
                ),
            "{}",
            stderr(&output)
        );
        assert!(!scratch.path("shared/Tsuzuri.lock").exists());
    }

    // D1: transitive path-archive dependencies requiring a lockfile also reject siblings.
    fs::create_dir_all(scratch.path("transitive/deps")).unwrap();
    fs::copy(
        scratch.path("standalone/geometry.tzlib"),
        scratch.path("transitive/deps/common.tzlib"),
    )
    .unwrap();
    let wrapper_files = [
        (
            "Tsuzuri.toml",
            "[package]\nname = \"wrapper\"\nversion = \"1.0.0\"\n\n[dependencies]\ncommon = { path = \"deps/common.tzlib\" }\n",
        ),
        ("One.tz", "def one :: i64 = 1\n"),
    ];
    fs::write(
        scratch.path("transitive/a.tzlib"),
        reference_tzlib(&wrapper_files, None),
    )
    .unwrap();
    fs::write(
        scratch.path("transitive/b.tzlib"),
        reference_tzlib(&plain_files, None),
    )
    .unwrap();
    let output = scratch.here(&["fetch", "transitive/b.tzlib"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("error[E2000]")
            && stderr(&output).contains(
                "another .tzlib exists in the same directory and requires a Tsuzuri.lock"
            ),
        "{}",
        stderr(&output)
    );
    assert!(!scratch.path("transitive/Tsuzuri.lock").exists());

    // An unreadable sibling `.tzlib` must fail `fetch` rather than silently writing `Tsuzuri.lock`.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(scratch.path("unreadable")).unwrap();
        let sibling = scratch.path("unreadable/a.tzlib");
        fs::copy(scratch.path("standalone/geometry.tzlib"), &sibling).unwrap();
        fs::write(
            scratch.path("unreadable/b.tzlib"),
            reference_tzlib(&plain_files, None),
        )
        .unwrap();
        fs::set_permissions(&sibling, fs::Permissions::from_mode(0o000)).unwrap();
        let output = scratch.here(&["fetch", "unreadable/b.tzlib"]);
        fs::set_permissions(&sibling, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!output.status.success(), "{}", stderr(&output));
        assert!(!scratch.path("unreadable/Tsuzuri.lock").exists());

        // A non-listable parent directory (`chmod 0o311`) must fail `fetch` rather than skip checking siblings.
        let unlisted = scratch.path("unlisted");
        fs::create_dir_all(&unlisted).unwrap();
        fs::copy(
            scratch.path("standalone/geometry.tzlib"),
            unlisted.join("a.tzlib"),
        )
        .unwrap();
        fs::write(
            unlisted.join("b.tzlib"),
            reference_tzlib(&plain_files, None),
        )
        .unwrap();
        fs::set_permissions(&unlisted, fs::Permissions::from_mode(0o311)).unwrap();
        let blocked = fs::read_dir(&unlisted).is_err();
        let output = scratch.here(&["fetch", "unlisted/b.tzlib"]);
        fs::set_permissions(&unlisted, fs::Permissions::from_mode(0o755)).unwrap();
        if blocked {
            assert!(!output.status.success(), "{}", stderr(&output));
            assert!(!unlisted.join("Tsuzuri.lock").exists());
        }
    }

    // D2: directory projects list the actual source kinds in order (`git`, `registry`, `.tzlib url`).
    scratch.write(
        "reg-app/Tsuzuri.toml",
        &format!(
            "[package]\nname = \"reg-app\"\nversion = \"0.1.0\"\n\n[dependencies]\ncommon = {{ version = \"1.0.0\" }}\n\n[registry]\nindex = \"{index}\"\nrev = \"{index_rev}\"\n"
        ),
    );
    scratch.write("reg-app/Main.tz", "0\n");
    assert_error(
        &scratch.here(&["check", "reg-app"]),
        "E2007",
        "Tsuzuri.lock is missing; run tsuzuri fetch to download the registry dependencies and record them",
    );

    let (tz_url, tz_sha256) = dist(&scratch, "extra", "1.0.0", &[], &value(1));
    scratch.write(
        "mixed-app/Tsuzuri.toml",
        &format!(
            "[package]\nname = \"mixed-app\"\nversion = \"0.1.0\"\n\n[dependencies]\ncommon = {{ version = \"1.0.0\" }}\nextra = {{ tzlib = \"{tz_url}\", sha256 = \"{tz_sha256}\" }}\n\n[registry]\nindex = \"{index}\"\nrev = \"{index_rev}\"\n"
        ),
    );
    scratch.write("mixed-app/Main.tz", "0\n");
    assert_error(
        &scratch.here(&["check", "mixed-app"]),
        "E2007",
        "Tsuzuri.lock is missing; run tsuzuri fetch to download the registry and .tzlib url dependencies and record them",
    );
}

/// E35: packaging commands (`build --emit tzlib`, `publish --tzlib-url`, `publish --git`, and
/// `.tzlib` inputs of `check` and `audit`) enforce the dependency orphan-instance rule (`E1016`)
/// on the root package, while root directory `check`/`build` keep allowing it.
#[test]
fn packaging_commands_enforce_dependency_orphan_instance_rule() {
    let scratch = Scratch::new("e35-orphan-packaging");
    let mono_manifest = "[package]\nname = \"mono\"\nversion = \"1.0.0\"\n";
    let mono_sum = "\
instance Monoid<i64> {
    let empty = \\() -> 0
    fn combine a b = a + b
}

def twice :: i64 -> i64 = \\x -> x * 2
";
    scratch.write("mono/Tsuzuri.toml", mono_manifest);
    scratch.write("mono/Sum.tz", mono_sum);
    let mono_repo = scratch.repository("mono");
    let mono_rev = mono_repo.commit(&[
        ("Tsuzuri.toml", mono_manifest.as_bytes()),
        ("Sum.tz", mono_sum.as_bytes()),
    ]);
    let mono_git = mono_repo.url();
    let mono_dir = scratch.path("mono");
    let mono_dir_s = mono_dir.to_str().unwrap();
    let mono_tzlib = scratch.path("mono.tzlib");
    let mono_tzlib_s = mono_tzlib.to_str().unwrap();
    let mono_url = file_url(&mono_tzlib);

    // `build --emit tzlib` rejects with `E1016` at `Sum.tz` and writes no output file.
    let emit_out = scratch.tsuzuri(&["build", mono_dir_s, "--emit", "tzlib", "-o", mono_tzlib_s]);
    assert_error(
        &emit_out,
        "E1016",
        "needs a class or a type declared in this package",
    );
    assert!(
        stderr(&emit_out).contains("Sum.tz"),
        "{}",
        stderr(&emit_out)
    );
    assert!(!mono_tzlib.exists(), "must not write .tzlib on E1016");

    // Both `publish --tzlib-url` and `publish --git` reject with `E1016` at `Sum.tz`.
    let pub_url = scratch.tsuzuri(&["publish", mono_dir_s, "--tzlib-url", &mono_url]);
    assert_error(
        &pub_url,
        "E1016",
        "needs a class or a type declared in this package",
    );
    assert!(stderr(&pub_url).contains("Sum.tz"), "{}", stderr(&pub_url));

    let pub_git = scratch.tsuzuri(&[
        "publish", mono_dir_s, "--git", &mono_git, "--rev", &mono_rev,
    ]);
    assert_error(
        &pub_git,
        "E1016",
        "needs a class or a type declared in this package",
    );
    assert!(stderr(&pub_git).contains("Sum.tz"), "{}", stderr(&pub_git));

    // Build a `.tzlib` archive directly to simulate an archive produced before E35, and verify
    // `check mono.tzlib` and `audit mono.tzlib` both reject it with `E1016` at `Sum.tz`.
    let loaded = tsuzuri::driver::Project::load_for_tests(&mono_dir).unwrap();
    let bytes = tsuzuri::tzlib::package(&loaded).unwrap();
    fs::write(&mono_tzlib, bytes).unwrap();
    for args in [vec!["check", mono_tzlib_s], vec!["audit", mono_tzlib_s]] {
        let out = scratch.tsuzuri(&args);
        assert_error(
            &out,
            "E1016",
            "needs a class or a type declared in this package",
        );
        assert!(
            stderr(&out).contains("Sum.tz"),
            "{args:?}: {}",
            stderr(&out)
        );
    }

    // A library defining its own type and instance passes all 5 commands.
    let good_manifest = "[package]\nname = \"good\"\nversion = \"1.0.0\"\n";
    let good_sum = "\
record Num { value: i64 }

instance Monoid<Num> {
    let empty = \\() -> Num { value: 0 }
    fn combine a b = Num { value: a.value + b.value }
}

def make :: i64 -> Num = \\x -> Num { value: x }
";
    scratch.write("good/Tsuzuri.toml", good_manifest);
    scratch.write("good/Sum.tz", good_sum);
    let good_repo = scratch.repository("good");
    let good_rev = good_repo.commit(&[
        ("Tsuzuri.toml", good_manifest.as_bytes()),
        ("Sum.tz", good_sum.as_bytes()),
    ]);
    let good_git = good_repo.url();
    let good_dir = scratch.path("good");
    let good_dir_s = good_dir.to_str().unwrap();
    let good_tzlib = scratch.path("good.tzlib");
    let good_tzlib_s = good_tzlib.to_str().unwrap();
    let good_url = file_url(&good_tzlib);
    assert_success(&scratch.tsuzuri(&["build", good_dir_s, "--emit", "tzlib", "-o", good_tzlib_s]));
    assert!(good_tzlib.is_file());
    assert_success(&scratch.tsuzuri(&["publish", good_dir_s, "--tzlib-url", &good_url]));
    assert_success(&scratch.tsuzuri(&[
        "publish", good_dir_s, "--git", &good_git, "--rev", &good_rev,
    ]));
    assert_success(&scratch.tsuzuri(&["check", good_tzlib_s]));
    assert_success(&scratch.tsuzuri(&["audit", good_tzlib_s]));

    // A root application directory with `instance Monoid<i64>` still passes `check` and `build`.
    scratch.write(
        "app/Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"1.0.0\"\n",
    );
    scratch.write(
        "app/Main.tz",
        &format!("{mono_sum}\ndef main :: unit -> i32 = \\() -> 0\n"),
    );
    let app_dir = scratch.path("app");
    let app_dir_s = app_dir.to_str().unwrap();
    let app_out = scratch.path("app.out");
    assert_success(&scratch.tsuzuri(&["check", app_dir_s]));
    assert_success(&scratch.tsuzuri(&["build", app_dir_s, "-O0", "-o", app_out.to_str().unwrap()]));
}

/// E36: names from packages outside `[dependencies]` never appear in `E1002`/`E1004` suggestions
/// or fixes; writing the out-of-scope name directly explains which package to add to
/// `[dependencies]`; single-package diagnostics are unchanged.
#[test]
fn out_of_scope_diagnostics_hide_candidates_and_explain_dependencies() {
    let scratch = Scratch::new("e36-scope-diagnostics");
    scratch.write(
        "common/Tsuzuri.toml",
        "[package]\nname = \"common\"\nversion = \"1.2.0\"\n",
    );
    scratch.write(
        "common/Value.tz",
        "record Token { v: i64 }\ndef make :: i64 -> i64 = \\x -> x\ndef token :: i64 -> i64 = \\x -> x\n",
    );
    scratch.write(
        "liba/Tsuzuri.toml",
        "[package]\nname = \"liba\"\nversion = \"1.0.0\"\n[dependencies]\ncommon = { path = \"../common\" }\n",
    );
    scratch.write(
        "liba/Api.tz",
        "def run :: i64 -> i64 = \\x -> Common::Value.make x\n",
    );
    scratch.write(
        "app/Tsuzuri.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\nliba = { path = \"../liba\" }\n",
    );
    let app_dir = scratch.path("app");
    let app_dir_s = app_dir.to_str().unwrap();
    let check_expr = |expr: &str| {
        scratch.write(
            "app/Main.tz",
            &format!("def main :: unit -> i32 = \\() ->\n    let _v: i64 = {expr}\n    0\n"),
        );
        scratch.tsuzuri(&["check", app_dir_s, "--no-kg"])
    };
    let check_ty = |ty: &str| {
        scratch.write(
            "app/Main.tz",
            &format!("def f :: {ty} -> i64 = \\_ -> 0\ndef main :: unit -> i32 = \\() -> 0\n"),
        );
        scratch.tsuzuri(&["check", app_dir_s, "--no-kg"])
    };

    // Row 1: `Value.make 1` — no `Common::Value` candidate or fix.
    let out = check_expr("Value.make 1");
    assert_error(&out, "E1002", "unknown value 'Value'");
    assert!(!stderr(&out).contains("Common::Value"), "{}", stderr(&out));
    assert!(!stderr(&out).contains("fix "), "{}", stderr(&out));

    // Row 2: `Common::Value.make 1` — help names package `common` and `[dependencies]`.
    let out = check_expr("Common::Value.make 1");
    assert_error(&out, "E1002", "unknown value 'Common::Value'");
    assert!(
        stderr(&out).contains(
            "'Common::Value' is in package 'common', which this package does not name in [dependencies]; add it to Tsuzuri.toml to use it"
        ),
        "{}",
        stderr(&out)
    );

    // Row 3: `make 1` — `Common::Value.make` must not appear in candidates.
    let out = check_expr("make 1");
    assert_error(&out, "E1002", "unknown value 'make'");
    assert!(
        !stderr(&out).contains("Common::Value.make"),
        "{}",
        stderr(&out)
    );

    // Row 4: `token 1` — no `Common::Value.token` candidate or fix.
    let out = check_expr("token 1");
    assert_error(&out, "E1002", "unknown value 'token'");
    assert!(
        !stderr(&out).contains("Common::Value.token"),
        "{}",
        stderr(&out)
    );
    assert!(!stderr(&out).contains("fix "), "{}", stderr(&out));

    // Row 5: `Common::Value.mak 1` — help names package `common` and `[dependencies]`.
    let out = check_expr("Common::Value.mak 1");
    assert_error(&out, "E1002", "unknown value 'Common::Value'");
    assert!(
        stderr(&out).contains(
            "'Common::Value' is in package 'common', which this package does not name in [dependencies]; add it to Tsuzuri.toml to use it"
        ),
        "{}",
        stderr(&out)
    );

    // Row 6: type annotation `Token` gets `[dependencies]` help; typo `Tokn` gets none.
    let out = check_ty("Token");
    assert_error(
        &out,
        "E1004",
        "unknown record, union, or type alias 'Token'",
    );
    assert!(
        stderr(&out).contains(
            "'Common::Value.Token' is in package 'common', which this package does not name in [dependencies]; add it to Tsuzuri.toml to use it"
        ),
        "{}",
        stderr(&out)
    );
    let out = check_ty("Tokn");
    assert_error(&out, "E1004", "unknown record, union, or type alias 'Tokn'");
    assert!(!stderr(&out).contains("[dependencies]"), "{}", stderr(&out));
    assert!(!stderr(&out).contains("Token"), "{}", stderr(&out));

    // Single-package project keeps identical diagnostics (no `[dependencies]` help, suggestions kept).
    scratch.write(
        "single/Tsuzuri.toml",
        "[package]\nname = \"single\"\nversion = \"0.1.0\"\n",
    );
    scratch.write(
        "single/Value.tz",
        "namespace Common\nrecord Token { v: i64 }\ndef token :: i64 -> i64 = \\x -> x\n",
    );
    scratch.write(
        "single/Main.tz",
        "def main :: unit -> i32 = \\() ->\n    let _v: i64 = token 1\n    0\n",
    );
    let single_out =
        scratch.tsuzuri(&["check", scratch.path("single").to_str().unwrap(), "--no-kg"]);
    assert_error(&single_out, "E1002", "did you mean 'Common::Value.token'?");
    assert!(
        !stderr(&single_out).contains("[dependencies]"),
        "{}",
        stderr(&single_out)
    );
}

/// E33: in a multi-package graph, packages whose source `namespace` declarations create the same
/// module full path are separated by `instance_segment` even when their manifest namespaces differ.
#[test]
fn packages_whose_source_namespaces_collide_are_isolated() {
    let scratch = Scratch::new("source_ns_collision");
    let manifest = |name: &str, version: &str, namespace: &str, dependencies: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"{version}\"\nnamespace = \"{namespace}\"\n[dependencies]\n{dependencies}"
        )
    };

    // 1. Two series of `common` with distinct manifest namespaces both declaring `Acme::Common`.
    scratch.write(
        "c1/Tsuzuri.toml",
        &manifest("common", "1.2.0", "CommonV1", ""),
    );
    scratch.write(
        "c1/Value.tz",
        "namespace Acme::Common\n\nrecord Token { v: i64 }\n\ndef value :: unit -> i64\nfn value _u = 10\n",
    );
    scratch.write(
        "c2/Tsuzuri.toml",
        &manifest("common", "2.0.0", "CommonV2", ""),
    );
    scratch.write(
        "c2/Value.tz",
        "namespace Acme::Common\n\nrecord Token { v: i64 }\n\ndef value :: unit -> i64\nfn value _u = 32\n",
    );
    scratch.write(
        "liba/Tsuzuri.toml",
        &manifest("liba", "1.0.0", "LibA", "common = { path = \"../c1\" }\n"),
    );
    scratch.write(
        "liba/Api.tz",
        "def get :: unit -> i64\nfn get _u = Acme::Common::Value.value ()\n",
    );
    scratch.write(
        "libb/Tsuzuri.toml",
        &manifest("libb", "1.0.0", "LibB", "common = { path = \"../c2\" }\n"),
    );
    scratch.write(
        "libb/Api.tz",
        "def get :: unit -> i64\nfn get _u = Acme::Common::Value.value ()\n",
    );
    scratch.write(
        "app/Tsuzuri.toml",
        &manifest(
            "app",
            "0.1.0",
            "App",
            "liba = { path = \"../liba\" }\nlibb = { path = \"../libb\" }\n",
        ),
    );
    scratch.write(
        "app/Main.tz",
        "export def answer :: i64\nfn answer = LibA::Api.get () + LibB::Api.get ()\n\nanswer()\n",
    );
    let out = scratch.here(&["run", "app"]);
    assert_success(&out);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n");
    let ir = llvm_ir(&scratch, "app", &[]);
    assert!(
        ir.contains("@tz.fn.1_2_0_common.Acme.Common.Value.value(")
            && ir.contains("@tz.fn.2_0_0_common.Acme.Common.Value.value("),
        "expected both segmented symbols in IR"
    );
    // Cross-lane check (E33 + GA42): source-namespace-colliding packages also hide segments in
    // KG outputs, `tsuzuri doc` filenames, and `-g` `DISubprogram` names.
    assert_success(&scratch.here(&["check", "app"]));
    let kg_dir = scratch.path("app/target/tz/kg");
    assert_success(&scratch.here(&["kg", "verify", "app", "--kg-dir", kg_dir.to_str().unwrap()]));
    let nodes = fs::read_to_string(kg_dir.join("nodes.jsonl")).unwrap();
    let edges = fs::read_to_string(kg_dir.join("edges.jsonl")).unwrap();
    assert!(
        !nodes.contains("1_2_0_common")
            && !nodes.contains("2_0_0_common")
            && !edges.contains("1_2_0_common")
            && !edges.contains("2_0_0_common"),
        "expected no instance segment in KG nodes/edges"
    );
    assert!(
        nodes.contains("\"origin\":\"dependency:common@1.2.0\"")
            && nodes.contains("\"origin\":\"dependency:common@2.0.0\""),
        "expected versioned dependency origins in KG nodes: {nodes}"
    );
    let doc_dir = scratch.path("e33_doc");
    assert_success(&scratch.here(&["doc", "app", "-o", doc_dir.to_str().unwrap()]));
    let doc_names: std::collections::BTreeSet<String> = fs::read_dir(&doc_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        doc_names.contains("Acme.Common.Value@common-1.2.0.md")
            && doc_names.contains("Acme.Common.Value@common-2.0.0.md")
            && doc_names.iter().all(|name| !name.contains("_common")),
        "unexpected doc filenames: {doc_names:?}"
    );
    let dbg_ir_path = scratch.path("e33_dbg.ll");
    assert_success(&scratch.here(&[
        "build",
        "app",
        "-g",
        "-O0",
        "--emit",
        "llvm",
        "-o",
        dbg_ir_path.to_str().unwrap(),
    ]));
    let dbg_ir = fs::read_to_string(&dbg_ir_path).unwrap();
    let subprograms: Vec<&str> = dbg_ir
        .lines()
        .filter(|line| line.contains("!DISubprogram(name:"))
        .collect();
    assert!(
        subprograms.iter().all(|line| !line.contains("_common"))
            && subprograms
                .iter()
                .any(|line| line.contains("name: \"Acme.Common.Value.value@common-1.2.0\""))
            && subprograms
                .iter()
                .any(|line| line.contains("name: \"Acme.Common.Value.value@common-2.0.0\"")),
        "expected versioned DISubprogram names without instance segments: {subprograms:?}"
    );

    // 2. Two distinct package names declaring the same source namespace.
    scratch.write(
        "alpha/Tsuzuri.toml",
        &manifest("alpha", "1.0.0", "Alpha", ""),
    );
    scratch.write(
        "alpha/Util.tz",
        "namespace Shared::Tools\n\ndef num :: unit -> i64\nfn num _u = 15\n",
    );
    scratch.write("beta/Tsuzuri.toml", &manifest("beta", "1.0.0", "Beta", ""));
    scratch.write(
        "beta/Util.tz",
        "namespace Shared::Tools\n\ndef num :: unit -> i64\nfn num _u = 27\n",
    );
    scratch.write(
        "wrap_a/Tsuzuri.toml",
        &manifest(
            "wrap-a",
            "1.0.0",
            "WrapA",
            "alpha = { path = \"../alpha\" }\n",
        ),
    );
    scratch.write(
        "wrap_a/Api.tz",
        "def get :: unit -> i64\nfn get _u = Shared::Tools::Util.num ()\n",
    );
    scratch.write(
        "wrap_b/Tsuzuri.toml",
        &manifest(
            "wrap-b",
            "1.0.0",
            "WrapB",
            "beta = { path = \"../beta\" }\n",
        ),
    );
    scratch.write(
        "wrap_b/Api.tz",
        "def get :: unit -> i64\nfn get _u = Shared::Tools::Util.num ()\n",
    );
    scratch.write(
        "distinct_app/Tsuzuri.toml",
        &manifest(
            "distinct-app",
            "0.1.0",
            "App",
            "wrap-a = { path = \"../wrap_a\" }\nwrap-b = { path = \"../wrap_b\" }\n",
        ),
    );
    scratch.write(
        "distinct_app/Main.tz",
        "WrapA::Api.get () + WrapB::Api.get ()\n",
    );
    let out = scratch.here(&["run", "distinct_app"]);
    assert_success(&out);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n");

    // 3. Nested namespace path collision (`A` + `Sub/Util.tz` vs `A::Sub` + `Util.tz`).
    scratch.write(
        "nest_a/Tsuzuri.toml",
        &manifest("nest-a", "1.0.0", "Nest", ""),
    );
    scratch.write(
        "nest_a/Sub/Util.tz",
        "def num :: unit -> i64\nfn num _u = 20\n",
    );
    scratch.write(
        "nest_b/Tsuzuri.toml",
        &manifest("nest-b", "1.0.0", "Nest::Sub", ""),
    );
    scratch.write("nest_b/Util.tz", "def num :: unit -> i64\nfn num _u = 22\n");
    scratch.write(
        "nest_wa/Tsuzuri.toml",
        &manifest(
            "nest-wa",
            "1.0.0",
            "NestWA",
            "nest-a = { path = \"../nest_a\" }\n",
        ),
    );
    scratch.write(
        "nest_wa/Api.tz",
        "def get :: unit -> i64\nfn get _u = Nest::Sub::Util.num ()\n",
    );
    scratch.write(
        "nest_wb/Tsuzuri.toml",
        &manifest(
            "nest-wb",
            "1.0.0",
            "NestWB",
            "nest-b = { path = \"../nest_b\" }\n",
        ),
    );
    scratch.write(
        "nest_wb/Api.tz",
        "def get :: unit -> i64\nfn get _u = Nest::Sub::Util.num ()\n",
    );
    scratch.write(
        "nest_app/Tsuzuri.toml",
        &manifest(
            "nest-app",
            "0.1.0",
            "App",
            "nest-wa = { path = \"../nest_wa\" }\nnest-wb = { path = \"../nest_wb\" }\n",
        ),
    );
    scratch.write(
        "nest_app/Main.tz",
        "NestWA::Api.get () + NestWB::Api.get ()\n",
    );
    let out = scratch.here(&["run", "nest_app"]);
    assert_success(&out);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n");

    // 4. Root-vs-dependency source namespace collision segments only the dependency.
    scratch.write("rdep/Tsuzuri.toml", &manifest("rdep", "1.0.0", "RDep", ""));
    scratch.write(
        "rdep/Value.tz",
        "namespace Shared::Rooted\n\ndef dep_val :: unit -> i64\nfn dep_val _u = 30\n",
    );
    scratch.write(
        "rwrap/Tsuzuri.toml",
        &manifest("rwrap", "1.0.0", "RWrap", "rdep = { path = \"../rdep\" }\n"),
    );
    scratch.write(
        "rwrap/Api.tz",
        "def get :: unit -> i64\nfn get _u = Shared::Rooted::Value.dep_val ()\n",
    );
    scratch.write(
        "rapp/Tsuzuri.toml",
        &manifest("rapp", "0.1.0", "App", "rwrap = { path = \"../rwrap\" }\n"),
    );
    scratch.write(
        "rapp/Value.tz",
        "namespace Shared::Rooted\n\ndef root_val :: unit -> i64\nfn root_val _u = 12\n",
    );
    scratch.write(
        "rapp/Main.tz",
        "Shared::Rooted::Value.root_val () + RWrap::Api.get ()\n",
    );
    let out = scratch.here(&["run", "rapp"]);
    assert_success(&out);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n");
    let root_ir = llvm_ir(&scratch, "rapp", &[]);
    assert!(
        root_ir.contains("@tz.fn.Shared.Rooted.Value.root_val(") && !root_ir.contains("0_1_0_rapp"),
        "root package must not receive an instance segment"
    );
    assert!(
        root_ir.contains("@tz.fn.1_0_0_rdep.Shared.Rooted.Value.dep_val("),
        "dependency colliding with root must receive an instance segment"
    );

    // 5. Same package name and `Version::series` still fails with `ambiguous_package_root`.
    scratch.write(
        "c1b/Tsuzuri.toml",
        &manifest("common", "1.3.0", "CommonV1B", ""),
    );
    scratch.write(
        "c1b/Value.tz",
        "namespace Acme::Common\n\ndef value :: unit -> i64\nfn value _u = 1\n",
    );
    scratch.write(
        "amb_b/Tsuzuri.toml",
        &manifest("amb-b", "1.0.0", "AmbB", "common = { path = \"../c1b\" }\n"),
    );
    scratch.write(
        "amb_b/Api.tz",
        "def get :: unit -> i64\nfn get _u = Acme::Common::Value.value ()\n",
    );
    scratch.write(
        "amb_app/Tsuzuri.toml",
        &manifest(
            "amb-app",
            "0.1.0",
            "App",
            "liba = { path = \"../liba\" }\namb-b = { path = \"../amb_b\" }\n",
        ),
    );
    scratch.write("amb_app/Main.tz", "LibA::Api.get () + AmbB::Api.get ()\n");
    assert_error(
        &scratch.here(&["check", "amb_app"]),
        "E1011",
        "package name or namespace resolves to multiple roots",
    );

    // 6. Unnamespaced root `Value.tz` (`full = "App.Value"`, `key = "Value"`) vs transitive
    // dependency whose manifest namespace is `RDep` and `Value.tz` declares `namespace App`.
    scratch.write("fdep/Tsuzuri.toml", &manifest("fdep", "1.0.0", "RDep", ""));
    scratch.write(
        "fdep/Value.tz",
        "namespace App\n\ndef dep_val :: unit -> i64\nfn dep_val _u = 30\n",
    );
    scratch.write(
        "fwrap/Tsuzuri.toml",
        &manifest("fwrap", "1.0.0", "FWrap", "fdep = { path = \"../fdep\" }\n"),
    );
    scratch.write(
        "fwrap/Api.tz",
        "def get :: unit -> i64\nfn get _u = App::Value.dep_val ()\n",
    );
    scratch.write(
        "fapp/Tsuzuri.toml",
        &manifest("fapp", "0.1.0", "App", "fwrap = { path = \"../fwrap\" }\n"),
    );
    scratch.write(
        "fapp/Value.tz",
        "def root_val :: unit -> i64\nfn root_val _u = 12\n",
    );
    scratch.write("fapp/Main.tz", "Value.root_val () + FWrap::Api.get ()\n");
    let out = scratch.here(&["run", "fapp"]);
    assert_success(&out);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n");
}
