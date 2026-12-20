//! File watching for `tsuzuri watch` (PB06): polling with `stat`, no new crate.
//!
//! A [`Watcher`] remembers what the last run could have read: the user sources and the manifests
//! that `Project::load` found, each with the text that was read and the [`FileStamp`] taken just
//! before the read. [`Watcher::wait_for_change`] polls every [`POLL`]:
//!
//! - A file whose stamp changed is read again, and it counts only when its content differs, so a
//!   `touch` or a save without a change does not start a run.
//! - Every [`DISCOVER_EVERY`] polls the directories are scanned again (no file but the manifests
//!   is opened) for added and removed sources and manifests. Where a stamp cannot show every write (not Unix),
//!   every file is read again then.
//! - A file that was written in the last [`RACY`](crate::resident::RACY) before it was read could
//!   be written again with the same stamp, because timestamps have a granularity. It is read
//!   again once, after the window has passed.
//! - A compiler file that was replaced (rebuilt) ends the wait at once, without a change in the
//!   project: the process runs an image that is no longer on disk, and a run now would show the
//!   result of the old compiler to somebody who waits for the new one's.
//! - A file whose stamp changed while a run went on ([`Watcher::after_run`]) is compared with the
//!   text that the run consumed (the resident state remembers the last text read of each file),
//!   not with the snapshot: a save that truncates the file and writes the snapshot's text again
//!   may have let the run read the empty file, and another run follows; a rewrite of the bytes
//!   that the run read (a test that writes a source again) starts none.
//!
//! Opening a file is the expensive part of loading a project on some machines (an on-access scan
//! makes it 0.3 to 0.7 ms), and a stamp is a `stat`, so a project of a thousand modules costs a
//! few milliseconds per poll instead of a second of reading.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::check::ModuleOrigin;
use crate::driver::{self, Project, SourceError, TargetProfile};
use crate::package::SourcesSettings;
use crate::resident::{FileStamp, STAMP_SHOWS_WRITES};

/// How often the stamps of the watched files are compared.
pub const POLL: Duration = Duration::from_millis(100);
/// Every this many polls (1 s) the directories are scanned for added and removed files.
pub const DISCOVER_EVERY: u32 = 10;
/// Every this many polls (5 s) `.tzlib` archives are re-hashed when stamps cannot show every write.
const ARCHIVE_VERIFY_EVERY: u32 = DISCOVER_EVERY * 5;

/// What a watched entry is compared against.
#[derive(Debug)]
enum EntryContent {
    Text(String),
    /// A `.tzlib` package archive (input or path dependency), hashed rather than kept in memory.
    Archive {
        len: u64,
        sha256: [u8; 32],
    },
}

/// A watched file as the last run could have read it.
#[derive(Debug)]
struct Entry {
    stamp: Option<FileStamp>,
    content: EntryContent,
    /// Until this time the stamp does not prove that the file is as it was read: the file is read
    /// again then.
    verify_after: Option<SystemTime>,
}

/// Reads a regular `.tzlib` file up to `MAX_ARCHIVE_BYTES` and returns its length and SHA-256.
fn archive_digest(path: &Path) -> Option<(u64, [u8; 32])> {
    if !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = crate::cache::Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut total = 0_u64;
    let limit = crate::tzlib::MAX_ARCHIVE_BYTES as u64;
    loop {
        let count = file.read(&mut buffer).ok()?;
        if count == 0 {
            break;
        }
        total = total.checked_add(count as u64)?;
        if total > limit {
            return None;
        }
        hasher.update(&buffer[..count]);
    }
    Some((total, hasher.finalize()))
}

/// The files that one run reads, and the directories that decide which files that is.
#[derive(Debug)]
struct Observation {
    files: BTreeMap<PathBuf, Entry>,
    /// The package roots, scanned for added and removed files.
    roots: Vec<PathBuf>,
    /// The root of the project itself, whose `Tsuzuri.lock` counts.
    project_root: PathBuf,
    /// Cached `[sources]` per package root from the loaded manifests, so scans skip opening
    /// `Tsuzuri.toml` after a successful load (GA39).
    sources: BTreeMap<PathBuf, SourcesSettings>,
    /// What the scan found before the project was read, or why it could not scan.
    discovered: Result<BTreeSet<PathBuf>, String>,
    /// Why the project cannot be loaded, when it cannot (the text of its first error).
    failure: Option<String>,
}

/// Why [`Watcher::wait_for_change`] returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// A file that a run reads changed, and the snapshot for the next run is taken.
    Changed,
    /// The compiler file that the active state pinned was replaced.
    CompilerReplaced,
}

/// Watches the project at `input` (the path that `check`, `build` or `test` takes).
pub struct Watcher {
    input: PathBuf,
    /// Whether the project is read for `tsuzuri test`, which also reads the tests' sources.
    tests: bool,
    /// The target of the runs, whose sources the `[sources]` of the packages select (E31).
    target: TargetProfile,
    observation: Observation,
    polls: u32,
    /// A file changed while the last run went on: the next wait returns at once.
    pending: bool,
    /// The files whose unknown consumed text made the last wait return at once (see
    /// [`Watcher::after_run`]); empty when a poll ended it.
    forced: BTreeSet<PathBuf>,
    /// The files whose unknown consumed text [`Watcher::after_run`] found this time.
    unsure: BTreeSet<PathBuf>,
}

impl Watcher {
    /// Takes the first snapshot of the project. Take it before the first run: a save during the
    /// run then shows as a difference and starts another run.
    pub fn new(input: &Path, tests: bool) -> Self {
        Self::for_target(input, tests, TargetProfile::host())
    }

    /// [`Watcher::new`] for runs with `--target`: the files that a run for `target` reads.
    pub fn for_target(input: &Path, tests: bool, target: TargetProfile) -> Self {
        Self {
            input: input.to_owned(),
            tests,
            target,
            observation: observe(input, tests, target, None),
            polls: 0,
            pending: false,
            forced: BTreeSet::new(),
            unsure: BTreeSet::new(),
        }
    }

    /// Called when a run has finished, before its result is reported. A file whose stamp is no
    /// longer the snapshot's was written after the snapshot, and the run read it again (a run
    /// reads a file whose stamp changed), so what the run consumed is the text that `resident`
    /// remembers for it, not the snapshot's. When the file holds another text now, the next wait
    /// returns at once, even when that text is the snapshot's again (a truncate-and-restore
    /// during the run). When it holds the consumed text, that text and the stamp taken before
    /// reading it become the snapshot's, so neither this wait nor a later one runs again for it.
    /// `resident` remembers only the sources that a run reads where a stamp shows every write
    /// (Unix), and no manifest, and it may have been trimmed. For any other file what the run
    /// consumed is not known: when it holds the snapshot's text again, one more run follows, to
    /// be sure, unless the last run was such a run for this very file (a run that rewrites the
    /// file with the same bytes every time then costs one run, not a loop; another file still gets
    /// its own run, so a forced run of one file never hides another's). A file is read only when its length
    /// is that of the text that it is compared with (a file that grew without bound is not read),
    /// and only when it is a regular file (a FIFO would block); otherwise it counts as changed.
    pub fn after_run(&mut self, resident: &crate::resident::ResidentState) {
        let now = SystemTime::now();
        let mut pending = false;
        self.unsure.clear();
        for (path, entry) in &mut self.observation.files {
            let stamp = FileStamp::of(path);
            if stamp == entry.stamp {
                continue;
            }
            let remembered = match &entry.content {
                EntryContent::Text(_) => resident.remembered_source(path),
                EntryContent::Archive { .. } => None,
            };
            let same = match &entry.content {
                EntryContent::Text(text) => {
                    let compared = remembered.unwrap_or(text);
                    stamp.is_some_and(|stamp| {
                        stamp.regular
                            && stamp.len == compared.len() as u64
                            && fs::read(path).is_ok_and(|bytes| bytes == compared.as_bytes())
                    })
                }
                EntryContent::Archive { len, sha256 } => stamp.is_some_and(|stamp| {
                    stamp.regular
                        && stamp.len == *len
                        && archive_digest(path) == Some((*len, *sha256))
                }),
            };
            if !same {
                pending = true;
                continue;
            }
            if remembered.is_none() {
                self.unsure.insert(path.clone());
            }
            if let Some(compared) = remembered {
                entry.content = EntryContent::Text(compared.to_owned());
            }
            entry.stamp = stamp;
            entry.verify_after = FileStamp::verify_after(stamp, now);
        }
        self.pending = pending || !self.unsure.is_subset(&self.forced);
    }

    /// Returns when something that a run reads has changed since the last snapshot, and takes the
    /// snapshot for the next run; or when the compiler file that the active state pinned was
    /// replaced, which is looked at first at every poll.
    pub fn wait_for_change(&mut self) -> Wait {
        if std::mem::take(&mut self.pending) {
            if crate::resident::pinned_compiler_replaced() {
                return Wait::CompilerReplaced;
            }
            self.observation = observe(
                &self.input,
                self.tests,
                self.target,
                Some(&self.observation),
            );
            self.polls = 0;
            self.forced = std::mem::take(&mut self.unsure);
            return Wait::Changed;
        }
        loop {
            std::thread::sleep(POLL);
            if crate::resident::pinned_compiler_replaced() {
                return Wait::CompilerReplaced;
            }
            if self.poll(SystemTime::now()) {
                self.observation = observe(
                    &self.input,
                    self.tests,
                    self.target,
                    Some(&self.observation),
                );
                self.polls = 0;
                self.forced.clear();
                return Wait::Changed;
            }
        }
    }

    /// One poll at `now`: whether the project differs from the snapshot.
    fn poll(&mut self, now: SystemTime) -> bool {
        self.poll_with(now, !STAMP_SHOWS_WRITES)
    }

    /// `poll`, reading every file at the scan when `read_all` (where a stamp does not show every
    /// write).
    fn poll_with(&mut self, now: SystemTime, read_all: bool) -> bool {
        self.polls = self.polls.wrapping_add(1);
        let scan = self.polls % DISCOVER_EVERY == 0;
        if let Some(failure) = &self.observation.failure {
            // Nothing is watched but the answer to loading: it is looked up again at each scan.
            if !scan {
                return false;
            }
            let again = observe(
                &self.input,
                self.tests,
                self.target,
                Some(&self.observation),
            );
            return again.failure.as_ref() != Some(failure);
        }
        let mut changed = Vec::new();
        for (path, entry) in &self.observation.files {
            let stamp = FileStamp::of(path);
            // Avoid unconditional every-1s full re-reads of `.tzlib` archives on hosts without
            // Unix ctime (Windows), to avoid constant up-to-64 MiB/s disk I/O; re-hash every
            // `ARCHIVE_VERIFY_EVERY` polls (5 s) when `read_all` is set, and also on stamp
            // changes, non-regular files, and `verify_after`.
            let read_this = match entry.content {
                EntryContent::Text(_) => read_all && scan,
                EntryContent::Archive { .. } => read_all && self.polls % ARCHIVE_VERIFY_EVERY == 0,
            };
            if stamp != entry.stamp
                || stamp.is_some_and(|stamp| !stamp.regular)
                || entry.verify_after.is_some_and(|time| now >= time)
                || read_this
            {
                changed.push(path.clone());
            }
        }
        if scan
            && discover(
                &self.observation.roots,
                &self.observation.project_root,
                Some(&self.observation.sources),
            ) != self.observation.discovered
        {
            return true;
        }
        let mut absorbed = Vec::new();
        for path in changed {
            let entry = &self.observation.files[&path];
            let unchanged = match &entry.content {
                EntryContent::Text(text) => {
                    fs::read(&path).is_ok_and(|bytes| bytes == text.as_bytes())
                }
                EntryContent::Archive { len, sha256 } => {
                    archive_digest(&path) == Some((*len, *sha256))
                }
            };
            if unchanged {
                let stamp = FileStamp::of(&path);
                // The stamp is that of a regular file, or the file was replaced by a link.
                if stamp.is_some_and(|stamp| !stamp.regular) {
                    return true;
                }
                absorbed.push((path, stamp));
            } else {
                return true;
            }
        }
        for (path, stamp) in absorbed {
            if let Some(entry) = self.observation.files.get_mut(&path) {
                entry.stamp = stamp;
                entry.verify_after = FileStamp::verify_after(stamp, now);
            }
        }
        false
    }
}

/// The directory that `Project::load` takes the sources of `input` from.
fn project_directory(input: &Path) -> PathBuf {
    let entry = if fs::symlink_metadata(input).is_ok_and(|metadata| metadata.is_dir()) {
        input.join("Main.tz")
    } else {
        input.to_owned()
    };
    entry
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn failure_text(error: &SourceError) -> String {
    format!(
        "{}: {}: {}",
        error.path.display(),
        error.diagnostic.code,
        error.diagnostic.message
    )
}

/// The sources and manifests that exist under `roots`, found by the walk that `Project::load`
/// makes (hidden entries and the limits are the same). When `cached_sources` is `None` (the
/// initial scan or after a load failure), each root's `Tsuzuri.toml` is opened for its
/// `[sources]` (E31); otherwise the cached settings from the loaded manifests are reused (GA39).
fn discover(
    roots: &[PathBuf],
    project_root: &Path,
    cached_sources: Option<&BTreeMap<PathBuf, SourcesSettings>>,
) -> Result<BTreeSet<PathBuf>, String> {
    let mut found = BTreeSet::new();
    for root in roots {
        let manifest = root.join("Tsuzuri.toml");
        let listed = match cached_sources {
            Some(cached) => cached.get(root).cloned().unwrap_or_default(),
            None => fs::read_to_string(&manifest)
                .map(|text| crate::package::sources_of(&text))
                .unwrap_or_default(),
        };
        let sources =
            driver::collect_sources(root, roots, &listed).map_err(|error| failure_text(&error))?;
        found.extend(sources);
        if fs::symlink_metadata(&manifest).is_ok() {
            found.insert(manifest);
            // A lockfile belongs to the root manifest, which is there whenever the lockfile is.
            let lock = root.join("Tsuzuri.lock");
            if root == project_root && fs::symlink_metadata(&lock).is_ok() {
                found.insert(lock);
            }
        }
    }
    Ok(found)
}

/// Reads the project at `input` and stamps what it read. `previous` tells where to look for the
/// files before the project is read.
fn observe(
    input: &Path,
    tests: bool,
    target: TargetProfile,
    previous: Option<&Observation>,
) -> Observation {
    let started = SystemTime::now();
    let directory = project_directory(input);
    // Match `load_from_root_with`, which canonicalizes the root of a project with a manifest
    // (including Windows `\\?\`), so the first scan and the post-load scan agree (GA36).
    let directory = if fs::symlink_metadata(directory.join("Tsuzuri.toml")).is_ok() {
        fs::canonicalize(&directory).unwrap_or(directory)
    } else {
        directory
    };
    let (prev_roots, prev_project_root) = previous.map_or_else(
        || (vec![directory.clone()], directory.clone()),
        |previous| (previous.roots.clone(), previous.project_root.clone()),
    );
    let cached_sources = previous
        .filter(|previous| previous.failure.is_none())
        .map(|previous| &previous.sources);
    // The stamps come before the read: a write between them shows as a different stamp.
    let discovered = discover(&prev_roots, &prev_project_root, cached_sources);
    let mut stamps: BTreeMap<PathBuf, Option<FileStamp>> = BTreeMap::new();
    let known = discovered.iter().flatten();
    let before = previous
        .into_iter()
        .flat_map(|previous| previous.files.keys());
    let archive_input = crate::tzlib::is_archive(input)
        .then(|| fs::canonicalize(input).unwrap_or_else(|_| input.to_path_buf()));
    for path in known.chain(before).chain(archive_input.iter()) {
        stamps
            .entry(path.clone())
            .or_insert_with(|| FileStamp::of(path));
    }
    let cli_par = crate::parallel::Parallelism::command_line();
    let kind = if tests {
        driver::AnalysisKind::Tests
    } else {
        Project::analysis_kind_for_check(input, false)
    };
    let loaded = Project::load_for_target(input, kind, target, cli_par);
    let project = match loaded {
        Ok(project) => project,
        Err(error) => {
            return Observation {
                files: BTreeMap::new(),
                roots: vec![directory.clone()],
                project_root: directory,
                sources: BTreeMap::new(),
                discovered,
                failure: Some(failure_text(&error)),
            };
        }
    };
    // E31: every load reads the sources of other targets too, and `--emit tzlib` packs them.
    let sources = project
        .sources
        .iter()
        .chain(&project.inactive)
        .filter(|source| source.origin == ModuleOrigin::User);
    let mut files = BTreeMap::new();
    // E28: the virtual member files of a `.tzlib` package are not stamped, and its root is not
    // scanned; the `.tzlib` files themselves are stamped and hashed below (GA39).
    for source in sources
        .chain(&project.manifests)
        .filter(|source| project.file_of(source) == source.path)
    {
        let (stamp, verify_after) = match stamps.get(&source.path) {
            Some(stamp) => (*stamp, FileStamp::verify_after(*stamp, started)),
            // Not found before the read, so the stamp may be newer than the text: read it again.
            None => (FileStamp::of(&source.path), Some(started)),
        };
        files.insert(
            source.path.clone(),
            Entry {
                stamp,
                content: EntryContent::Text(source.text.clone()),
                verify_after,
            },
        );
    }
    for archive in &project.archive_files {
        let (stamp, verify_after) = match stamps.get(archive) {
            Some(stamp) => (*stamp, FileStamp::verify_after(*stamp, started)),
            None => (FileStamp::of(archive), Some(started)),
        };
        let content = match archive_digest(archive) {
            Some((len, sha256)) => EntryContent::Archive { len, sha256 },
            None => EntryContent::Archive {
                len: u64::MAX,
                sha256: [0; 32],
            },
        };
        files.insert(
            archive.clone(),
            Entry {
                stamp,
                content,
                verify_after,
            },
        );
    }
    let mut cached = BTreeMap::new();
    let mut roots: BTreeSet<PathBuf> = BTreeSet::new();
    for manifest in project
        .manifests
        .iter()
        .filter(|manifest| manifest.relative_path == Path::new("Tsuzuri.toml"))
    {
        if let Some(root) = manifest.path.parent()
            && !project.archives.contains_key(root)
        {
            let root = root.to_path_buf();
            cached.insert(root.clone(), crate::package::sources_of(&manifest.text));
            roots.insert(root);
        }
    }
    if roots.is_empty() {
        roots.insert(directory.clone());
    }
    let project_root = project
        .root_package
        .as_ref()
        .map_or(directory, |package| package.root.clone());
    let roots: Vec<PathBuf> = roots.into_iter().collect();
    // Reconcile pre-load `discovered` with newly loaded `[sources]`, keeping only paths already
    // discovered or read by `Project::load` so concurrent additions during load are not swallowed.
    let discovered = if cached_sources != Some(&cached)
        || roots != prev_roots
        || project_root != prev_project_root
    {
        let post = discover(&roots, &project_root, Some(&cached));
        match (discovered, post) {
            (Ok(pre_set), Ok(post_set)) => Ok(post_set
                .into_iter()
                .filter(|path| pre_set.contains(path) || files.contains_key(path))
                .collect()),
            (Ok(_), Err(error)) => Err(error),
            (Err(_), post) => post,
        }
    } else {
        discovered
    };
    Observation {
        files,
        roots,
        project_root,
        sources: cached,
        discovered,
        failure: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::TemporaryDirectory;
    use crate::resident::RACY;
    use std::fs::File;

    fn project() -> (TemporaryDirectory, PathBuf) {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("app");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Main.tz"), "42\n").unwrap();
        (temporary, root)
    }

    /// A poll as the clock `now` shows it, `count` times.
    fn polls(watcher: &mut Watcher, now: SystemTime, count: u32) -> bool {
        (0..count).any(|_| watcher.poll(now))
    }

    fn set_modified(path: &Path, time: SystemTime) {
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    /// E28: the files of a `.tzlib` that is read in memory are no files, so none of them is
    /// stamped, the `.tzlib` is not scanned as a directory, and a poll finds nothing changed.
    #[test]
    fn a_tzlib_that_is_read_in_memory_is_not_watched() {
        let (_temporary, root) = project();
        let numbers = BTreeMap::from([
            (
                "Tsuzuri.toml".to_owned(),
                "[package]\nname = \"numbers\"\nversion = \"0.1.0\"\n".to_owned(),
            ),
            (
                "One.tz".to_owned(),
                "def one :: i64\nfn one = 1\n".to_owned(),
            ),
        ]);
        fs::write(
            root.join("numbers.tzlib"),
            crate::tzlib::Archive::encode(&numbers).unwrap(),
        )
        .unwrap();
        fs::write(
            root.join("Tsuzuri.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nnumbers = { path = \"numbers.tzlib\" }\n",
        )
        .unwrap();
        fs::write(root.join("Main.tz"), "Numbers::One.one() + 41\n").unwrap();
        let _in_memory = crate::tzlib::InMemoryScope::enter(true);
        let mut watcher = Watcher::new(&root, false);
        let root = fs::canonicalize(&root).unwrap();
        assert_eq!(watcher.observation.failure, None);
        assert_eq!(
            watcher.observation.files.keys().collect::<Vec<_>>(),
            [
                &root.join("Main.tz"),
                &root.join("Tsuzuri.toml"),
                &root.join("numbers.tzlib"),
            ]
        );
        assert_eq!(watcher.observation.roots, std::slice::from_ref(&root));
        assert!(watcher.observation.discovered.is_ok());
        let later = SystemTime::now() + RACY * 2;
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY * 2));
        // Rewriting the `.tzlib` with identical bytes does not trigger a change.
        let bytes = fs::read(root.join("numbers.tzlib")).unwrap();
        set_modified(&root.join("numbers.tzlib"), later);
        assert!(!watcher.poll(later));
        // Replacing the `.tzlib` with different bytes triggers a change.
        let changed_numbers = BTreeMap::from([
            (
                "Tsuzuri.toml".to_owned(),
                "[package]\nname = \"numbers\"\nversion = \"0.1.0\"\n".to_owned(),
            ),
            (
                "One.tz".to_owned(),
                "def one :: i64\nfn one = 2\n".to_owned(),
            ),
        ]);
        fs::write(
            root.join("numbers.tzlib"),
            crate::tzlib::Archive::encode(&changed_numbers).unwrap(),
        )
        .unwrap();
        assert!(watcher.poll(later));
        // Restore identical bytes and confirm added sources in the app are still discovered.
        fs::write(root.join("numbers.tzlib"), &bytes).unwrap();
        let mut watcher = Watcher::new(&root, false);
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY));
        fs::write(root.join("Extra.tz"), "let x = 1\n").unwrap();
        assert!(polls(&mut watcher, later, DISCOVER_EVERY));
    }

    #[test]
    fn the_snapshot_holds_the_user_sources_and_manifests_but_not_std() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("app");
        fs::create_dir(&root).unwrap();
        crate::package::create_project(&root, Some("App"), false).unwrap();
        fs::write(root.join("Extra.tz"), "let x = 1\n").unwrap();
        fs::write(root.join("notes.txt"), "not a source").unwrap();
        let watcher = Watcher::new(&root, false);
        assert_eq!(watcher.observation.failure, None);
        let names: Vec<_> = watcher
            .observation
            .files
            .keys()
            .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["Extra.tz", "Main.tz", "Tsuzuri.toml"]);
        assert_eq!(watcher.observation.roots.len(), 1);
        assert_eq!(
            watcher.observation.project_root,
            watcher.observation.roots[0]
        );
        let (_temporary, root) = project();
        let watcher = Watcher::new(&root, false);
        assert!(matches!(
            &watcher.observation.files[&root.join("Main.tz")].content,
            EntryContent::Text(text) if text == "42\n"
        ));
        assert_eq!(watcher.observation.roots, std::slice::from_ref(&root));
    }

    #[test]
    fn a_file_written_during_a_run_is_compared_with_what_the_run_consumed() {
        use crate::resident::{ResidentState, Scope, remember_source};
        let (_temporary, root) = project();
        let path = root.join("Main.tz");
        // What a run consumed of the file: the resident state remembers the last text read.
        let consumed = |text: &str| {
            let mut state = ResidentState::new();
            {
                let _scope = Scope::enter(&mut state);
                remember_source(
                    &path,
                    &fs::metadata(&path).unwrap(),
                    SystemTime::now(),
                    text,
                );
            }
            state
        };
        let mut watcher = Watcher::new(&root, false);
        // Nothing changed during the run: the wait polls as usual.
        watcher.after_run(&consumed("42\n"));
        assert!(!watcher.pending);
        // During the run the file was truncated, the run read it so, and the snapshot's text was
        // written back: the stamp is not the snapshot's, and the text is not what the run read.
        fs::write(&path, "42\n").unwrap();
        set_modified(&path, SystemTime::now() + Duration::from_secs(5));
        watcher.after_run(&consumed(""));
        assert!(watcher.pending);
        assert_eq!(watcher.wait_for_change(), Wait::Changed);
        assert!(!watcher.pending);
        // A poll alone would have absorbed that write: the text is the snapshot's.
        let mut absorbing = Watcher::new(&root, false);
        fs::write(&path, "42\n").unwrap();
        set_modified(&path, SystemTime::now() + Duration::from_secs(10));
        assert!(!absorbing.poll(SystemTime::now()));
        // A run (a test) that writes the bytes that it read starts no run, now or at a poll.
        let mut rewriting = Watcher::new(&root, false);
        fs::write(&path, "42\n").unwrap();
        set_modified(&path, SystemTime::now() + Duration::from_secs(15));
        rewriting.after_run(&consumed("42\n"));
        assert!(!rewriting.pending);
        assert!(!rewriting.poll(SystemTime::now() + Duration::from_secs(60)));
        // A file that the state does not remember (a manifest, a source outside Unix, a trimmed
        // state): what the run read is not known. Back to the snapshot's bytes, it gets one more
        // run, to be sure; after that run the same rewrite gets none (a run that writes the file
        // every time costs one run, not a loop); other bytes always get one.
        let mut forgotten = Watcher::new(&root, false);
        fs::write(&path, "42\n").unwrap();
        set_modified(&path, SystemTime::now() + Duration::from_secs(20));
        forgotten.after_run(&ResidentState::new());
        assert!(forgotten.pending);
        assert_eq!(forgotten.wait_for_change(), Wait::Changed);
        fs::write(&path, "42\n").unwrap();
        set_modified(&path, SystemTime::now() + Duration::from_secs(25));
        forgotten.after_run(&ResidentState::new());
        assert!(!forgotten.pending);
        assert!(!forgotten.poll(SystemTime::now() + Duration::from_secs(60)));
        fs::write(&path, "43\n").unwrap();
        forgotten.after_run(&ResidentState::new());
        assert!(forgotten.pending);
        // Two files that the state does not remember: a run forced by one of them does not use up
        // the other's run (a manifest or lockfile restored during a run that a source forced).
        let package = root.join("pkg");
        crate::package::create_project(&package, Some("Pkg"), false).unwrap();
        let source = package.join("Main.tz");
        let manifest = package.join("Tsuzuri.toml");
        let mut two = Watcher::new(&package, false);
        let text = fs::read_to_string(&source).unwrap();
        fs::write(&source, &text).unwrap();
        set_modified(&source, SystemTime::now() + Duration::from_secs(30));
        two.after_run(&ResidentState::new());
        assert!(two.pending);
        assert_eq!(two.wait_for_change(), Wait::Changed);
        let text = fs::read_to_string(&manifest).unwrap();
        fs::write(&manifest, &text).unwrap();
        set_modified(&manifest, SystemTime::now() + Duration::from_secs(35));
        two.after_run(&ResidentState::new());
        assert!(two.pending, "the other file gets its own run");
        // A file of another length is not read.
        let mut grown = Watcher::new(&root, false);
        fs::write(&path, "4242\n").unwrap();
        grown.after_run(&ResidentState::new());
        assert!(grown.pending);
    }

    /// A file replaced by a FIFO during a run counts as changed and is not opened: a read of a
    /// FIFO without a writer would block the watch.
    #[cfg(unix)]
    #[test]
    fn a_file_replaced_by_a_fifo_during_a_run_is_not_read() {
        let (_temporary, root) = project();
        let path = root.join("Main.tz");
        let mut watcher = Watcher::new(&root, false);
        fs::remove_file(&path).unwrap();
        let status = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        watcher.after_run(&crate::resident::ResidentState::new());
        assert!(watcher.pending);
    }

    #[test]
    fn a_rewrite_with_the_same_length_and_time_changes_the_stamp_on_unix() {
        let (_temporary, root) = project();
        let path = root.join("Main.tz");
        let before = FileStamp::of(&path).unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, "43\n").unwrap();
        set_modified(&path, modified);
        let after = FileStamp::of(&path).unwrap();
        assert_eq!(after.len, before.len);
        assert_eq!(after.modified, before.modified);
        // Where the status-change time is in the stamp, the write shows without reading.
        assert_eq!(after != before, STAMP_SHOWS_WRITES);
        assert!(FileStamp::of(&root.join("missing")).is_none());
    }

    #[test]
    fn racy_means_a_read_less_than_the_granularity_after_the_stamp() {
        let (_temporary, root) = project();
        let stamp = FileStamp::of(&root.join("Main.tz")).unwrap();
        let time = stamp.time();
        assert!(stamp.is_racy(time));
        assert!(stamp.is_racy(time + RACY - Duration::from_millis(1)));
        assert!(!stamp.is_racy(time + RACY));
        assert_eq!(
            FileStamp::verify_after(Some(stamp), time),
            Some(time + RACY)
        );
        assert_eq!(FileStamp::verify_after(Some(stamp), time + RACY), None);
        assert_eq!(FileStamp::verify_after(None, time), None);
    }

    #[test]
    fn a_touch_is_absorbed_and_an_edit_is_found_on_the_next_poll() {
        let (_temporary, root) = project();
        let path = root.join("Main.tz");
        // Old enough that the file is not racy.
        let old = SystemTime::now() - Duration::from_secs(3600);
        set_modified(&path, old);
        let mut watcher = Watcher::new(&root, false);
        let later = SystemTime::now() + RACY * 2;
        assert!(!polls(&mut watcher, later, 3));
        // A touch changes the stamp but not the text: it is not a change, and the new stamp is kept.
        set_modified(&path, old + Duration::from_secs(60));
        assert!(!watcher.poll(later));
        assert_eq!(watcher.observation.files[&path].stamp, FileStamp::of(&path));
        assert!(!polls(&mut watcher, later, 3));
        // The same length, and the time of before: a change that only the status-change time shows.
        fs::write(&path, "43\n").unwrap();
        set_modified(&path, old + Duration::from_secs(60));
        assert_eq!(watcher.poll(later), STAMP_SHOWS_WRITES);
    }

    #[test]
    fn reading_every_file_at_the_scan_finds_a_write_that_the_stamp_hides() {
        let (_temporary, root) = project();
        let path = root.join("Main.tz");
        let mut watcher = Watcher::new(&root, false);
        let later = SystemTime::now() + RACY * 2;
        // The first poll reads the file once more, which it was written a moment before the snapshot.
        assert!(!watcher.poll(later));
        // The text of the snapshot is not the file's, and the stamp is: as on a file system whose
        // stamp a program can set back.
        watcher.observation.files.get_mut(&path).unwrap().content =
            EntryContent::Text("41\n".into());
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY - 2));
        assert!(watcher.poll_with(later, true));
        let mut watcher = Watcher::new(&root, false);
        assert!(!watcher.poll(later));
        watcher.observation.files.get_mut(&path).unwrap().content =
            EntryContent::Text("41\n".into());
        // `poll` reads every file at the scan only where a stamp cannot show every write.
        assert_eq!(
            polls(&mut watcher, later, 3 * DISCOVER_EVERY),
            !STAMP_SHOWS_WRITES
        );
    }

    #[test]
    fn a_racy_file_is_read_once_after_its_window() {
        let (_temporary, root) = project();
        let path = root.join("Main.tz");
        let mut watcher = Watcher::new(&root, false);
        let entry = watcher.observation.files.get_mut(&path).unwrap();
        let time = entry.stamp.unwrap().time();
        // A file written a moment before it was read is read again after the window ...
        entry.verify_after = Some(time + RACY);
        // ... and what it holds then is compared: a different text is a change.
        entry.content = EntryContent::Text("41\n".into());
        assert!(!watcher.poll(time + RACY - Duration::from_millis(1)));
        assert!(watcher.poll(time + RACY));
        // The same text clears the mark.
        let mut watcher = Watcher::new(&root, false);
        watcher
            .observation
            .files
            .get_mut(&path)
            .unwrap()
            .verify_after = Some(time + RACY);
        assert!(!watcher.poll(time + RACY));
        assert_eq!(watcher.observation.files[&path].verify_after, None);
    }

    #[test]
    fn additions_and_removals_are_found_at_the_scan() {
        let (_temporary, root) = project();
        let mut watcher = Watcher::new(&root, false);
        let later = SystemTime::now() + RACY * 2;
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY));
        let extra = root.join("Extra.tz");
        fs::write(&extra, "let x = 1\n").unwrap();
        // Not before the scan, which is every DISCOVER_EVERY polls.
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY - 1));
        assert!(watcher.poll(later));
        watcher.observation = observe(
            &root,
            false,
            TargetProfile::host(),
            Some(&watcher.observation),
        );
        watcher.polls = 0;
        assert!(watcher.observation.files.contains_key(&extra));
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY));
        // A file removed is found at once: its stamp is gone.
        fs::remove_file(&extra).unwrap();
        assert!(watcher.poll(later));
        watcher.observation = observe(
            &root,
            false,
            TargetProfile::host(),
            Some(&watcher.observation),
        );
        watcher.polls = 0;
        // A hidden file, a file of another kind and a new directory of sources are as `load` sees them.
        fs::write(root.join(".Hidden.tz"), "let x = 1\n").unwrap();
        fs::write(root.join("notes.txt"), "text").unwrap();
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY));
        fs::create_dir(root.join("Deep")).unwrap();
        fs::write(root.join("Deep").join("Inner.tz"), "let x = 1\n").unwrap();
        assert!(polls(&mut watcher, later, DISCOVER_EVERY));
    }

    #[test]
    fn a_project_that_cannot_be_loaded_is_watched_for_the_fix() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("late");
        let mut watcher = Watcher::new(&root, false);
        let failure = watcher.observation.failure.clone().unwrap();
        assert!(failure.contains("E2001"), "{failure}");
        let later = SystemTime::now() + RACY * 2;
        // The same failure is no change, however long it lasts ...
        assert!(!polls(&mut watcher, later, 3 * DISCOVER_EVERY));
        // ... and the directory that appears is, at the next scan.
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Main.tz"), "42\n").unwrap();
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY - 1));
        assert!(watcher.poll(later));
        let next = observe(
            &root,
            false,
            TargetProfile::host(),
            Some(&watcher.observation),
        );
        assert_eq!(next.failure, None);
        assert!(next.files.contains_key(&root.join("Main.tz")));
    }

    #[cfg(unix)]
    #[test]
    fn a_source_replaced_by_a_link_is_a_change_even_when_the_text_is_the_same() {
        let (_temporary, root) = project();
        let path = root.join("Main.tz");
        let mut watcher = Watcher::new(&root, false);
        let later = SystemTime::now() + RACY * 2;
        let copy = root.parent().unwrap().join("Elsewhere.tz");
        fs::write(&copy, "42\n").unwrap();
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&copy, &path).unwrap();
        assert!(watcher.poll(later));
    }

    #[test]
    fn tests_read_the_project_without_an_entry() {
        let (_temporary, root) = project();
        fs::write(
            root.join("Specs.tz"),
            "test \"one\" = Test.is_true (1 == 1)\n",
        )
        .unwrap();
        fs::remove_file(root.join("Main.tz")).unwrap();
        // Without Main.tz a program has no entry, and the tests of a project need none.
        assert!(Watcher::new(&root, false).observation.failure.is_some());
        let watcher = Watcher::new(&root, true);
        assert_eq!(watcher.observation.failure, None);
        assert!(
            watcher
                .observation
                .files
                .contains_key(&root.join("Specs.tz"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn manifest_project_under_symlinked_parent_does_not_rerun_on_scan() {
        let (temporary, root) = project();
        fs::write(
            root.join("Tsuzuri.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        set_modified(
            &root.join("Main.tz"),
            SystemTime::now() - Duration::from_secs(3600),
        );
        set_modified(
            &root.join("Tsuzuri.toml"),
            SystemTime::now() - Duration::from_secs(3600),
        );
        let real_parent = temporary.path.join("real");
        fs::create_dir(&real_parent).unwrap();
        let nested = real_parent.join("app");
        fs::rename(&root, &nested).unwrap();
        let link = temporary.path.join("link");
        std::os::unix::fs::symlink(&real_parent, &link).unwrap();
        let via_link = link.join("app");
        let mut watcher = Watcher::new(&via_link, false);
        assert_eq!(watcher.observation.failure, None);
        let later = SystemTime::now() + RACY * 2;
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY));
    }

    #[test]
    fn library_directory_without_main_is_watched_without_tests_flag() {
        let (_temporary, root) = project();
        fs::remove_file(root.join("Main.tz")).unwrap();
        fs::write(
            root.join("Tsuzuri.toml"),
            "[package]\nname = \"geometry\"\nversion = \"1.0.0\"\n",
        )
        .unwrap();
        let path = root.join("Shapes.tz");
        fs::write(&path, "def area :: i64 -> i64 = \\w -> w\n").unwrap();
        set_modified(&path, SystemTime::now() - Duration::from_secs(3600));
        let mut watcher = Watcher::new(&root, false);
        assert_eq!(watcher.observation.failure, None);
        let watched = fs::canonicalize(&path).unwrap_or(path.clone());
        assert!(
            watcher.observation.files.contains_key(&watched),
            "{:?}",
            watcher.observation.files.keys().collect::<Vec<_>>()
        );
        fs::write(&path, "def area :: i64 -> i64 = \\w -> w + 1\n").unwrap();
        assert!(watcher.poll(SystemTime::now() + Duration::from_secs(2)));
    }

    /// E31: every load reads the sources that `[sources]` gives another target, and `--emit
    /// tzlib` packs them, so they are watched as the sources of the target are. No machine of the
    /// tests is `wasm`.
    #[test]
    fn a_source_of_another_target_is_watched() {
        let (_temporary, root) = project();
        fs::write(
            root.join("Tsuzuri.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[sources]\nwasm = [\"Web\"]\n",
        )
        .unwrap();
        fs::create_dir(root.join("Web")).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        let path = root.join("Web").join("Api.tz");
        fs::write(&path, "def api :: i64 = 1\n").unwrap();
        set_modified(&path, SystemTime::now() - Duration::from_secs(3600));
        let mut watcher = Watcher::new(&root, false);
        assert_eq!(watcher.observation.failure, None);
        assert!(watcher.observation.files.contains_key(&path));
        let later = SystemTime::now() + RACY * 2;
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY));
        fs::write(&path, "def api :: i64 = 22\n").unwrap();
        assert!(polls(&mut watcher, later, DISCOVER_EVERY));
    }

    #[test]
    fn a_replaced_compiler_ends_the_wait_without_a_change_in_the_project() {
        use crate::resident::{ResidentState, Scope};
        let (_temporary, root) = project();
        let mut watcher = Watcher::new(&root, false);
        // The state started from a compiler that is not the file on disk.
        let mut state = ResidentState::pinned_to([9; 32]);
        let started = std::time::Instant::now();
        let waited = {
            let _scope = Scope::enter(&mut state);
            watcher.wait_for_change()
        };
        assert_eq!(waited, Wait::CompilerReplaced);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_change_of_the_project_ends_the_wait_while_the_compiler_is_the_one_that_runs() {
        use crate::resident::{ResidentState, Scope};
        let (_temporary, root) = project();
        let mut watcher = Watcher::new(&root, false);
        // Another length: the stamp shows it whatever the granularity of the file system.
        fs::write(root.join("Main.tz"), "4242\n").unwrap();
        let mut state = ResidentState::new();
        let waited = {
            let _scope = Scope::enter(&mut state);
            watcher.wait_for_change()
        };
        assert_eq!(waited, Wait::Changed);
        assert!(
            matches!(
                &watcher.observation.files[&root.join("Main.tz")].content,
                EntryContent::Text(text) if text == "4242\n"
            ),
            "the snapshot for the next run is taken"
        );
    }

    #[test]
    fn replacing_an_input_tzlib_triggers_a_change_but_identical_rewrite_does_not() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let archive_path = temporary.path.join("lib.tzlib");
        let make = |body: &str| {
            let files = BTreeMap::from([
                (
                    "Tsuzuri.toml".to_owned(),
                    "[package]\nname = \"lib\"\nversion = \"0.1.0\"\n".to_owned(),
                ),
                ("One.tz".to_owned(), format!("def one :: i64 = {body}\n")),
            ]);
            crate::tzlib::Archive::encode(&files).unwrap()
        };
        let bytes = make("1");
        fs::write(&archive_path, &bytes).unwrap();
        let past = SystemTime::now() - Duration::from_secs(3600);
        set_modified(&archive_path, past);
        let mut watcher = Watcher::new(&archive_path, false);
        assert_eq!(watcher.observation.failure, None);
        let canonical_archive = fs::canonicalize(&archive_path).unwrap();
        assert!(watcher.observation.files.contains_key(&canonical_archive));
        let later = SystemTime::now() + RACY * 2;
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY));
        // Touch/rewrite identical bytes.
        fs::write(&archive_path, &bytes).unwrap();
        set_modified(&archive_path, past + Duration::from_secs(60));
        assert!(!watcher.poll(later));
        // Replace with new archive content.
        fs::write(&archive_path, make("2")).unwrap();
        set_modified(&archive_path, past + Duration::from_secs(120));
        assert!(watcher.poll(later));
    }

    #[test]
    fn read_all_rehashes_tzlib_periodically_even_when_stamp_does_not_change() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let archive_path = temporary.path.join("lib.tzlib");
        let make = |body: &str| {
            let files = BTreeMap::from([
                (
                    "Tsuzuri.toml".to_owned(),
                    "[package]\nname = \"lib\"\nversion = \"0.1.0\"\n".to_owned(),
                ),
                ("One.tz".to_owned(), format!("def one :: i64 = {body}\n")),
            ]);
            crate::tzlib::Archive::encode(&files).unwrap()
        };
        let original = make("1");
        let replaced = make("2");
        assert_eq!(original.len(), replaced.len());
        fs::write(&archive_path, &original).unwrap();
        let past = SystemTime::now() - Duration::from_secs(3600);
        set_modified(&archive_path, past);
        let mut watcher = Watcher::new(&archive_path, false);
        assert_eq!(watcher.observation.failure, None);
        // Rewrite with identical length and restored mtime, then keep the recorded stamp to model
        // a host where stamps do not expose every rewrite (Windows).
        fs::write(&archive_path, &replaced).unwrap();
        set_modified(&archive_path, past);
        let canonical_archive = fs::canonicalize(&archive_path).unwrap();
        watcher
            .observation
            .files
            .get_mut(&canonical_archive)
            .unwrap()
            .stamp = FileStamp::of(&canonical_archive);
        let later = SystemTime::now() + RACY * 2;
        let mut detected = false;
        for _ in 0..ARCHIVE_VERIFY_EVERY {
            if watcher.poll_with(later, true) {
                detected = true;
                break;
            }
        }
        assert!(detected, "expected periodic archive re-hash to detect edit");
    }

    #[cfg(unix)]
    #[test]
    fn discover_after_successful_load_does_not_open_manifest_and_observe_refreshes_sources() {
        use std::os::unix::fs::PermissionsExt;
        let (_temporary, root) = project();
        let manifest = root.join("Tsuzuri.toml");
        fs::write(
            &manifest,
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[sources]\ncommon = [\"*\"]\nexcludes = [\"Scratch\"]\n",
        )
        .unwrap();
        fs::create_dir(root.join("Scratch")).unwrap();
        fs::write(root.join("Scratch/Extra.tz"), "def extra :: i64 = 1\n").unwrap();
        let past = SystemTime::now() - Duration::from_secs(3600);
        set_modified(&manifest, past);
        set_modified(&root.join("Main.tz"), past);
        set_modified(&root.join("Scratch/Extra.tz"), past);
        let mut watcher = Watcher::new(&root, false);
        assert_eq!(watcher.observation.failure, None);
        // Make `Tsuzuri.toml` unreadable and confirm cached `discover` succeeds without opening it.
        fs::set_permissions(&manifest, fs::Permissions::from_mode(0o000)).unwrap();
        let scanned = discover(
            &watcher.observation.roots,
            &watcher.observation.project_root,
            Some(&watcher.observation.sources),
        );
        fs::set_permissions(&manifest, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(scanned, watcher.observation.discovered);
        // Removing `excludes` reveals the existing `Scratch/Extra.tz`: one poll detects the
        // manifest edit, `observe` reconciles `discovered` with loaded `[sources]`, and no
        // spurious rerun follows.
        fs::write(
            &manifest,
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        set_modified(&manifest, past);
        let later = SystemTime::now() + RACY * 2;
        assert!(watcher.poll(later));
        watcher.observation = observe(
            &root,
            false,
            TargetProfile::host(),
            Some(&watcher.observation),
        );
        assert_eq!(watcher.observation.failure, None);
        assert!(
            watcher
                .observation
                .discovered
                .as_ref()
                .unwrap()
                .iter()
                .any(|path| path.ends_with("Extra.tz"))
        );
        assert!(!polls(&mut watcher, later, DISCOVER_EVERY));
    }
}
