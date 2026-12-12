//! What a process that runs many commands keeps between them (PB06): `tsuzuri watch` and
//! `tsuzuri serve`.
//!
//! Loading a project opens every source file, and on some machines an `open` costs 0.3 to 0.7 ms
//! (an on-access scan), which is half of the `check` of a thousand modules. A [`ResidentState`]
//! remembers the text of each source file with the [`FileStamp`] taken before it was read, and
//! gives the text back while the stamp is the same: a `stat` instead of an `open`. It remembers
//! the SHA-256 of a file the same way (every build key hashes the compiler's own binary, 9 MB).
//! It also pins the compiler that started the process (its identity, and the SHA-256 of its file
//! that a build key holds), so that the cache files of the frontend and of a build are never
//! written under the identity of a binary that replaced it.
//!
//! The state is installed on the thread that runs a command by a [`Scope`], as a platform is
//! (`PlatformScope`): the code that reads a file asks here, and does what it always did when no
//! scope is active, so a command line that runs once is unchanged. Where a stamp cannot show every
//! write (not Unix), nothing is remembered.
//!
//! A text is remembered only after a successful read, so an error is always the error of a real
//! read. A stamp that was made less than [`RACY`] before the read could be the stamp of a later
//! write too, and such an entry is not used (see [`FileStamp::is_racy`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The longest timestamp granularity that is taken into account (a FAT file system's 2 s). A write
/// less than this long after the stamp's time can leave the stamp as it was.
pub const RACY: Duration = Duration::from_secs(2);
/// Whether every write to a file changes its stamp, so that a file whose stamp is the same need
/// not be read: on Unix the status-change time (`ctime`) says so, and a program cannot set it back.
/// On Windows, `ResidentState` still pins the compiler binary digest and powers `ResidentSnapshot`
/// (PB11 content-verified incremental re-analysis), while `STAMP_SHOWS_WRITES` remains `false`
/// because `creation_time` and `last_write_time` can be restored by writers.
pub(crate) const STAMP_SHOWS_WRITES: bool = cfg!(unix);
/// The most that a state holds before it drops everything (the sources, the digests).
pub const MAX_RESIDENT_BYTES: u64 = 1 << 30;

/// What `lstat` says about a file: enough to tell, without reading it, that it was written. On Unix
/// that is the device, the inode, the size, the modification time and the status-change time, which
/// the kernel sets on every write, rename, `utimes` and `chmod`. Elsewhere it is the size and the
/// modification time, which a program can set back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileStamp {
    /// A regular file, not a symbolic link or a directory.
    pub(crate) regular: bool,
    pub(crate) len: u64,
    pub(crate) modified: Option<SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64),
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(windows)]
    created: u64,
    #[cfg(windows)]
    written: u64,
}

impl FileStamp {
    /// The stamp of the file at `path` itself (a symbolic link is not followed), or `None` when
    /// there is none.
    pub(crate) fn of(path: &Path) -> Option<Self> {
        fs::symlink_metadata(path)
            .ok()
            .map(|metadata| Self::from_metadata(&metadata))
    }

    pub(crate) fn from_metadata(metadata: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        #[cfg(windows)]
        use std::os::windows::fs::MetadataExt;
        Self {
            regular: metadata.is_file(),
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            identity: (metadata.dev(), metadata.ino()),
            #[cfg(unix)]
            changed: (metadata.ctime(), metadata.ctime_nsec()),
            #[cfg(windows)]
            created: metadata.creation_time(),
            #[cfg(windows)]
            written: metadata.last_write_time(),
        }
    }

    /// The time of the newest change that the stamp records.
    #[cfg(unix)]
    pub(crate) fn time(&self) -> SystemTime {
        let (seconds, nanoseconds) = self.changed;
        match (u64::try_from(seconds), u32::try_from(nanoseconds)) {
            (Ok(seconds), Ok(nanoseconds)) => UNIX_EPOCH + Duration::new(seconds, nanoseconds),
            _ => UNIX_EPOCH,
        }
    }

    #[cfg(not(unix))]
    pub(crate) fn time(&self) -> SystemTime {
        self.modified.unwrap_or(UNIX_EPOCH)
    }

    /// Whether a write after `read_at` could leave this stamp as it is. The time of a stamp has a
    /// granularity, so a read that is not at least [`RACY`] later than the stamp's time cannot rule
    /// out another write in the same tick (git calls such an entry racily clean).
    pub(crate) fn is_racy(&self, read_at: SystemTime) -> bool {
        read_at < self.time() + RACY
    }

    /// When a file that was read at `read_at` has to be read once more, if it has to be.
    pub(crate) fn verify_after(stamp: Option<Self>, read_at: SystemTime) -> Option<SystemTime> {
        stamp
            .filter(|stamp| stamp.is_racy(read_at))
            .map(|stamp| stamp.time() + RACY)
    }
}

/// A value that was computed from a file whose stamp was `stamp`, by a read that began at `read_at`.
struct Remembered<T> {
    stamp: FileStamp,
    read_at: SystemTime,
    value: T,
}

impl<T> Remembered<T> {
    /// Whether the value is still the file's: the stamp is the same, and the read was late enough
    /// for the stamp to show a later write.
    fn holds(&self, stamp: &FileStamp) -> bool {
        self.stamp == *stamp && !self.stamp.is_racy(self.read_at)
    }
}

/// The most analysis snapshots kept per resident state (LRU).
const MAX_ANALYSIS_SNAPSHOTS: usize = 2;
pub(crate) type ParsedProgramMap = BTreeMap<(usize, u16), ([u8; 32], std::sync::Arc<[u8]>)>;

/// The state of a process that stays.
#[derive(Default)]
pub struct ResidentState {
    sources: BTreeMap<PathBuf, Remembered<String>>,
    source_bytes: u64,
    digests: BTreeMap<PathBuf, Remembered<[u8; 32]>>,
    /// Parsed `Program` memoization for resident callers without disk `FrontendCache` (`lsp`, `mcp`),
    /// keyed by `(source_index, edition_year) -> (text_sha256, encoded_full_program_bytes)`.
    parsed_programs: ParsedProgramMap,
    parsed_program_bytes: u64,
    /// In-memory incremental frontend snapshots (`PB11` Phase 2): `(options_key, approx_bytes, snapshot)`.
    analysis_snapshots: Vec<([u8; 32], u64, Box<dyn std::any::Any>)>,
    analysis_bytes: u64,
    /// The identity of the compiler file that started the process (see `frontend_cache`).
    compiler: Option<[u8; 32]>,
    /// The SHA-256 of that file, which the key of a build holds. It is taken the first time that
    /// a key asks, while the file is still the one that started the process, and kept: the path
    /// holds another file once the compiler is rebuilt.
    compiler_digest: Option<[u8; 32]>,
    /// The texts that were given back without opening the file, and the files that were read.
    pub source_hits: u64,
    pub source_reads: u64,
    /// The digests that were given back without opening the file, and the files that were hashed.
    pub digest_hits: u64,
    pub digest_reads: u64,
}

impl ResidentState {
    /// The state of a process that stays: it pins the identity of the compiler that is running.
    pub fn new() -> Self {
        Self {
            compiler: crate::frontend_cache::running_compiler(),
            ..Self::default()
        }
    }

    /// A state that pinned `identity` as the compiler that it started from.
    #[cfg(test)]
    pub(crate) fn pinned_to(identity: [u8; 32]) -> Self {
        Self {
            compiler: Some(identity),
            ..Self::default()
        }
    }

    /// The same state, with the SHA-256 of the compiler that it pinned already taken.
    #[cfg(test)]
    pub(crate) fn with_compiler_digest(mut self, digest: [u8; 32]) -> Self {
        self.compiler_digest = Some(digest);
        self
    }

    /// What the state holds, in bytes (the texts, the digests, and the resident frontend snapshots).
    pub fn bytes(&self) -> u64 {
        self.source_bytes
            + 32 * self.digests.len() as u64
            + self.parsed_program_bytes
            + self.analysis_bytes
    }

    /// Forgets what the process read (the texts, the digests, the counters), and keeps what the
    /// process is: the compiler that it started from. A state that is made again would pin
    /// whatever file is at the compiler's path now.
    pub fn reset(&mut self) {
        *self = Self {
            compiler: self.compiler,
            compiler_digest: self.compiler_digest,
            ..Self::default()
        };
    }

    /// Drops everything when the state holds more than `MAX_RESIDENT_BYTES`; the pinned compiler
    /// stays. Returns whether it did.
    pub fn trim(&mut self) -> bool {
        if self.bytes() <= MAX_RESIDENT_BYTES {
            return false;
        }
        self.sources.clear();
        self.source_bytes = 0;
        self.digests.clear();
        self.parsed_programs.clear();
        self.parsed_program_bytes = 0;
        self.analysis_snapshots.clear();
        self.analysis_bytes = 0;
        true
    }

    /// The last text that was read of the file at `path` (by a run or a snapshot of a watch), if
    /// the state still holds it.
    pub(crate) fn remembered_source(&self, path: &Path) -> Option<&str> {
        self.sources.get(path).map(|entry| entry.value.as_str())
    }

    /// Whether the compiler file is no longer the one that this process started from: it was
    /// replaced, rebuilt, or removed. A process that went on would write its caches and keys for
    /// a binary that it is not.
    pub fn compiler_changed(&self) -> bool {
        replaced(self.compiler)
    }

    /// The identity of the compiler that started the process, hex-encoded.
    pub fn compiler_identity(&self) -> Option<String> {
        self.compiler.map(|identity| {
            identity
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        })
    }
}

/// Whether the compiler file is not the one that `pinned` is the identity of (nothing pinned:
/// nothing to compare with).
fn replaced(pinned: Option<[u8; 32]>) -> bool {
    pinned.is_some_and(|pinned| crate::frontend_cache::running_compiler() != Some(pinned))
}

thread_local! {
    /// The state of the command that this thread is running, if there is one.
    static ACTIVE: RefCell<Option<ResidentState>> = const { RefCell::new(None) };
}

/// Makes `state` the state of the commands that this thread runs until the guard is dropped, and
/// gives it back, with what it remembered, then.
#[must_use = "the state applies only while the scope is alive"]
pub struct Scope<'a> {
    state: &'a mut ResidentState,
    outer: Option<ResidentState>,
}

impl<'a> Scope<'a> {
    pub fn enter(state: &'a mut ResidentState) -> Self {
        let inner = std::mem::take(state);
        let outer = ACTIVE.with(|active| active.borrow_mut().replace(inner));
        Self { state, outer }
    }
}

impl Drop for Scope<'_> {
    fn drop(&mut self) {
        let inner =
            ACTIVE.with(|active| std::mem::replace(&mut *active.borrow_mut(), self.outer.take()));
        *self.state = inner.unwrap_or_default();
    }
}

fn with<T>(operation: impl FnOnce(&mut ResidentState) -> T) -> Option<T> {
    ACTIVE.with(|active| active.borrow_mut().as_mut().map(operation))
}

/// Whether this thread runs its commands for a process that stays (`watch`, `serve`): such a
/// process never asks a build server to run a command.
pub fn is_active() -> bool {
    ACTIVE.with(|active| active.borrow().is_some())
}

thread_local! {
    static CHECK_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub struct CheckOnlyScope(bool);

impl CheckOnlyScope {
    pub fn enter(enabled: bool) -> Self {
        let prev = CHECK_ONLY.with(|cell| cell.replace(enabled));
        Self(prev)
    }
}

impl Drop for CheckOnlyScope {
    fn drop(&mut self) {
        CHECK_ONLY.with(|cell| cell.set(self.0));
    }
}

pub(crate) fn is_check_only() -> bool {
    CHECK_ONLY.with(std::cell::Cell::get)
}

thread_local! {
    static REDUCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, the analyses of this thread are analyses without the functions that a
/// dependency summary leaves out (PB27): they are apart from the analysis that the process keeps
/// of the whole program (`is_reduced`).
pub(crate) struct ReducedScope(bool);

impl ReducedScope {
    pub(crate) fn enter() -> Self {
        Self(REDUCED.with(|cell| cell.replace(true)))
    }
}

impl Drop for ReducedScope {
    fn drop(&mut self) {
        REDUCED.with(|cell| cell.set(self.0));
    }
}

pub(crate) fn is_reduced() -> bool {
    REDUCED.with(std::cell::Cell::get)
}

thread_local! {
    /// Pure in-memory AST/IR structures parked by a single-shot CLI process right before exit so
    /// the OS reclaims their pages in bulk instead of running millions of recursive `free()` calls
    /// (PB21 Phase 1). `None` in every library call, test, debug build (unless `TSUZURI_FAST_EXIT=1`),
    /// sanitizer run, and resident mode (`watch`, `serve`, `lsp`, `mcp`, `repl`).
    static FAST_EXIT_SINK: RefCell<Option<Vec<Box<dyn std::any::Any>>>> =
        const { RefCell::new(None) };
}

fn fast_exit_allowed() -> bool {
    if is_active() {
        return false;
    }
    if std::env::var_os("TSUZURI_DROP_AT_EXIT").is_some_and(|v| v == "1")
        || std::env::var_os("TSUZURI_ASAN").is_some_and(|v| v == "1")
        || std::env::var_os("TSUZURI_TSAN").is_some_and(|v| v == "1")
    {
        return false;
    }
    if std::env::var_os("TSUZURI_FAST_EXIT").is_some_and(|v| v == "1") {
        return true;
    }
    !cfg!(debug_assertions)
}

/// Scope entered only at the top-level exit of `main()` for one-shot commands. If dropped without
/// calling [`FastExitScope::finish_and_forget`] (for example on panic unwind), all parked values
/// are dropped normally.
pub struct FastExitScope {
    active: bool,
}

impl FastExitScope {
    pub fn enter() -> Self {
        Self::enter_with(fast_exit_allowed())
    }

    fn enter_with(enabled: bool) -> Self {
        if !enabled {
            return Self { active: false };
        }
        let installed = FAST_EXIT_SINK.with(|sink| {
            let mut slot = sink.borrow_mut();
            if slot.is_none() {
                *slot = Some(Vec::new());
                true
            } else {
                false
            }
        });
        Self { active: installed }
    }

    pub fn finish_and_forget(mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let parked = FAST_EXIT_SINK.with(|sink| sink.borrow_mut().take());
        if !is_active()
            && let Some(items) = parked
            && !items.is_empty()
        {
            std::mem::forget(items);
        }
    }
}

impl Drop for FastExitScope {
    fn drop(&mut self) {
        if self.active {
            let _ = FAST_EXIT_SINK.with(|sink| sink.borrow_mut().take());
        }
    }
}

/// Parks a pure in-memory value (`Project`, `CheckedModule`, `Program`, `CheckedFunction` list,
/// etc.) into the active [`FastExitScope`], or drops it immediately when no fast-exit scope is
/// active, when a resident process is active, or while unwinding.
pub fn park_for_fast_exit<T: 'static>(value: T) {
    if is_active() || std::thread::panicking() {
        return;
    }
    FAST_EXIT_SINK.with(|sink| {
        if let Some(items) = sink.borrow_mut().as_mut() {
            items.push(Box::new(value));
        }
    });
}

/// How many values the fast-exit scope holds now, for [`drop_parked_after`].
pub(crate) fn parked() -> usize {
    FAST_EXIT_SINK.with(|sink| sink.borrow().as_ref().map_or(0, Vec::len))
}

/// Drops the values that were parked after the scope held `count` of them: an analysis whose
/// result is not used must not keep its state alive while the analysis runs again (PB20).
pub(crate) fn drop_parked_after(count: usize) {
    let dropped = FAST_EXIT_SINK.with(|sink| {
        sink.borrow_mut()
            .as_mut()
            .map(|items| items.split_off(count.min(items.len())))
    });
    drop(dropped);
}

/// Wrapper that dereferences transparently to `T` and hands `T` to [`park_for_fast_exit`] on drop.
pub struct DeferDrop<T: 'static>(Option<T>);

impl<T: 'static> DeferDrop<T> {
    pub fn new(value: T) -> Self {
        Self(Some(value))
    }
}

impl<T: 'static> std::ops::Deref for DeferDrop<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.0.as_ref().expect("value is live until drop")
    }
}

impl<T: 'static> std::ops::DerefMut for DeferDrop<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0.as_mut().expect("value is live until drop")
    }
}

impl<T: 'static> Drop for DeferDrop<T> {
    fn drop(&mut self) {
        if let Some(value) = self.0.take() {
            park_for_fast_exit(value);
        }
    }
}

pub(crate) fn snapshot_parsed_programs() -> Option<ParsedProgramMap> {
    with(|state| state.parsed_programs.clone())
}

pub(crate) fn commit_parsed_program(
    source_id: usize,
    edition: crate::syntax::Edition,
    text_hash: [u8; 32],
    encoded: std::sync::Arc<[u8]>,
) {
    let new_len = encoded.len() as u64;
    with(|state| {
        if let Some((_, prev)) = state
            .parsed_programs
            .insert((source_id, edition.0), (text_hash, encoded))
        {
            state.parsed_program_bytes =
                state.parsed_program_bytes.saturating_sub(prev.len() as u64);
        }
        state.parsed_program_bytes += new_len;
    });
}

/// Whether the process keeps an analysis that can answer a later one of the same sources
/// (PB11). False in a process that does not stay.
pub(crate) fn holds_analysis_snapshot() -> bool {
    with(|state| !state.analysis_snapshots.is_empty()).unwrap_or(false)
}

pub(crate) fn take_analysis_snapshot<T: 'static>(key: &[u8; 32]) -> Option<Box<T>> {
    with(|state| {
        let pos = state
            .analysis_snapshots
            .iter()
            .position(|(k, _, _)| k == key)?;
        let (_, bytes, boxed) = state.analysis_snapshots.remove(pos);
        state.analysis_bytes = state.analysis_bytes.saturating_sub(bytes);
        boxed.downcast::<T>().ok()
    })?
}

pub(crate) fn take_analysis_snapshot_matching<T: 'static>(
    matches: impl Fn(&T) -> bool,
) -> Option<([u8; 32], Box<T>)> {
    with(|state| {
        let pos = state
            .analysis_snapshots
            .iter()
            .position(|(_, _, boxed)| boxed.downcast_ref::<T>().is_some_and(&matches))?;
        let (key, bytes, boxed) = state.analysis_snapshots.remove(pos);
        state.analysis_bytes = state.analysis_bytes.saturating_sub(bytes);
        boxed.downcast::<T>().ok().map(|snap| (key, snap))
    })?
}

pub(crate) fn put_analysis_snapshot<T: 'static>(key: [u8; 32], approx_bytes: u64, value: Box<T>) {
    with(|state| {
        if let Some(pos) = state
            .analysis_snapshots
            .iter()
            .position(|(k, _, _)| *k == key)
        {
            let (_, old_bytes, _) = state.analysis_snapshots.remove(pos);
            state.analysis_bytes = state.analysis_bytes.saturating_sub(old_bytes);
        }
        while state.analysis_snapshots.len() >= MAX_ANALYSIS_SNAPSHOTS {
            let (_, old_bytes, _) = state.analysis_snapshots.remove(0);
            state.analysis_bytes = state.analysis_bytes.saturating_sub(old_bytes);
        }
        state.analysis_bytes += approx_bytes;
        state.analysis_snapshots.push((key, approx_bytes, value));
    });
}

thread_local! {
    /// What the command that this thread runs wrote to its standard error, while a server collects it.
    static CAPTURE: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// The standard error of a command that a server runs: every write goes to the buffer of
/// [`capture`], where [`warn`] writes too, so that the text keeps the order of a command's own.
pub struct Captured;

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        CAPTURE.with(|capture| {
            capture
                .borrow_mut()
                .get_or_insert_with(Vec::new)
                .extend_from_slice(bytes);
        });
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runs `command`, which writes its standard error to the `Captured` that it is given, and
/// returns its result and what was written to it, or warned, meanwhile.
pub fn capture<T>(command: impl FnOnce(&mut Captured) -> T) -> (T, Vec<u8>) {
    /// Puts the buffer of the capture that was running back, also when the command panics.
    struct Outer(Option<Vec<u8>>);
    impl Drop for Outer {
        fn drop(&mut self) {
            CAPTURE.with(|capture| *capture.borrow_mut() = self.0.take());
        }
    }
    let outer = Outer(CAPTURE.with(|capture| capture.borrow_mut().replace(Vec::new())));
    let result = command(&mut Captured);
    let written = CAPTURE.with(|capture| capture.borrow_mut().take());
    drop(outer);
    (result, written.unwrap_or_default())
}

/// A warning of code that has no writer to its hand (a drop), as a line of the standard error: of
/// the command that a server is running, or of the process.
pub(crate) fn warn(message: &str) {
    let captured = CAPTURE.with(|capture| {
        capture.borrow_mut().as_mut().map(|buffer| {
            buffer.extend_from_slice(message.as_bytes());
            buffer.push(b'\n');
        })
    });
    if captured.is_none() {
        eprintln!("{message}");
    }
}

/// Whether the active state looks up and remembers files by stamp.
pub(crate) fn caching_enabled() -> bool {
    STAMP_SHOWS_WRITES && is_active()
}

/// The time a read begins, when a state is active and a stamp can show every write: `None`
/// otherwise, and then nothing is looked up or remembered.
pub(crate) fn clock() -> Option<SystemTime> {
    caching_enabled().then(SystemTime::now)
}

/// The identity of the compiler that the active state pinned, if it pinned one.
pub(crate) fn pinned_compiler() -> Option<[u8; 32]> {
    with(|state| state.compiler).flatten()
}

/// Whether the compiler file is no longer the one that the active state pinned: what
/// `ResidentState::compiler_changed` says, for code that runs inside the scope, where the state
/// is not at hand.
pub(crate) fn pinned_compiler_replaced() -> bool {
    replaced(pinned_compiler())
}

/// The SHA-256 of the compiler binary, for the key of a build (`hash` reads the file at the path
/// of the running binary). A process that stays gives the digest of the file that it started
/// from: the key then names the image that makes the artifact, also when the file was rebuilt
/// since. Hashing happens once, while the file is still that one (it is checked before and after
/// the read); a process that finds the file replaced before the first key has no digest of its
/// image, and its build goes without a cache.
pub(crate) fn compiler_digest(hash: impl FnOnce() -> io::Result<[u8; 32]>) -> io::Result<[u8; 32]> {
    let Some((Some(identity), known)) = with(|state| (state.compiler, state.compiler_digest))
    else {
        return hash();
    };
    if let Some(digest) = known {
        return Ok(digest);
    }
    let gone =
        || io::Error::other("the compiler binary was replaced while this process was running");
    let unchanged = || crate::frontend_cache::running_compiler() == Some(identity);
    if !unchanged() {
        return Err(gone());
    }
    let digest = hash()?;
    if !unchanged() {
        return Err(gone());
    }
    with(|state| state.compiler_digest = Some(digest));
    Ok(digest)
}

/// The text that the active state remembers for the file at `path` whose `stat` is `metadata`,
/// if the file has not changed since it was read.
pub(crate) fn cached_source(path: &Path, metadata: &fs::Metadata) -> Option<String> {
    let stamp = FileStamp::from_metadata(metadata);
    with(|state| {
        let text = state
            .sources
            .get(path)
            .filter(|entry| entry.holds(&stamp))
            .map(|entry| entry.value.clone());
        if text.is_some() {
            state.source_hits += 1;
        }
        text
    })
    .flatten()
}

/// Remembers `text`, which was read from the file at `path` by a read that began at `read_at`
/// after `metadata` was taken.
pub(crate) fn remember_source(
    path: &Path,
    metadata: &fs::Metadata,
    read_at: SystemTime,
    text: &str,
) {
    let stamp = FileStamp::from_metadata(metadata);
    with(|state| {
        state.source_reads += 1;
        if state.bytes() + text.len() as u64 > MAX_RESIDENT_BYTES {
            state.sources.clear();
            state.source_bytes = 0;
        }
        let entry = Remembered {
            stamp,
            read_at,
            value: text.to_owned(),
        };
        state.source_bytes += text.len() as u64;
        if let Some(old) = state.sources.insert(path.to_owned(), entry) {
            state.source_bytes -= old.value.len() as u64;
        }
    });
}

/// The digest that the active state remembers for the file at `path`, whose stamp is `stamp`.
pub(crate) fn cached_digest(path: &Path, stamp: &FileStamp) -> Option<[u8; 32]> {
    with(|state| {
        let digest = state
            .digests
            .get(path)
            .filter(|entry| entry.holds(stamp))
            .map(|entry| entry.value);
        if digest.is_some() {
            state.digest_hits += 1;
        }
        digest
    })
    .flatten()
}

pub(crate) fn remember_digest(
    path: &Path,
    stamp: FileStamp,
    read_at: SystemTime,
    digest: [u8; 32],
) {
    with(|state| {
        state.digest_reads += 1;
        state.digests.insert(
            path.to_owned(),
            Remembered {
                stamp,
                read_at,
                value: digest,
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::TemporaryDirectory;
    #[cfg(unix)]
    use crate::{
        cache::{Sha256, file_digest},
        driver::read_source_text,
    };
    use std::io::Write;

    #[test]
    fn a_capture_holds_the_writes_and_the_warnings_of_a_command_in_order() {
        let ((), written) = capture(|err| {
            writeln!(err, "first").unwrap();
            warn("warning: second");
            writeln!(err, "third").unwrap();
        });
        assert_eq!(written, b"first\nwarning: second\nthird\n");
        // A capture inside a capture keeps its own text, and the outer one goes on.
        let (inner, outer) = capture(|err| {
            writeln!(err, "outer 1").unwrap();
            let ((), inner) = capture(|err| writeln!(err, "inner").unwrap());
            writeln!(err, "outer 2").unwrap();
            inner
        });
        assert_eq!(inner, b"inner\n");
        assert_eq!(outer, b"outer 1\nouter 2\n");
        // Nothing is collected after the capture: a warning goes to the standard error.
        CAPTURE.with(|capture| assert!(capture.borrow().is_none()));
    }

    #[test]
    fn a_capture_ends_with_a_command_that_panics() {
        let panicked = std::panic::catch_unwind(|| capture(|_| panic!("a command that fails")));
        assert!(panicked.is_err());
        CAPTURE.with(|capture| assert!(capture.borrow().is_none()));
    }

    #[cfg(unix)]
    #[test]
    fn a_temporary_directory_that_cannot_be_removed_warns_in_the_capture() {
        use std::os::unix::fs::PermissionsExt;
        let holder = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let inner = TemporaryDirectory::new(&holder.path).unwrap();
        let path = inner.path.clone();
        fs::set_permissions(&holder.path, fs::Permissions::from_mode(0o500)).unwrap();
        let ((), written) = capture(|_| drop(inner));
        fs::set_permissions(&holder.path, fs::Permissions::from_mode(0o700)).unwrap();
        // A user who can remove anything (root) has nothing to be warned about.
        if path.exists() {
            let written = String::from_utf8(written).unwrap();
            assert!(
                written.starts_with(&format!("warning: cannot remove '{}'", path.display())),
                "{written}"
            );
            assert!(written.ends_with('\n'));
        }
    }

    fn file(text: &str) -> (TemporaryDirectory, PathBuf) {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let path = temporary.path.join("Main.tz");
        fs::write(&path, text).unwrap();
        (temporary, path)
    }

    #[cfg(unix)]
    fn digest_of(bytes: &[u8]) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(bytes);
        hash.finalize()
    }

    #[test]
    fn nothing_is_active_outside_a_scope_or_on_another_thread() {
        assert!(clock().is_none());
        assert!(pinned_compiler().is_none());
        let mut state = ResidentState::new();
        let _scope = Scope::enter(&mut state);
        assert_eq!(clock().is_some(), STAMP_SHOWS_WRITES);
        assert!(pinned_compiler().is_some());
        std::thread::spawn(|| {
            assert!(clock().is_none());
            assert!(pinned_compiler().is_none());
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_scope_takes_the_state_and_gives_it_back_also_when_the_command_panics() {
        let (_temporary, path) = file("text\n");
        let stamp = FileStamp::of(&path).unwrap();
        let mut state = ResidentState::new();
        {
            let _scope = Scope::enter(&mut state);
            remember_digest(&path, stamp, SystemTime::now(), [7; 32]);
        }
        assert_eq!(state.digest_reads, 1);
        assert!(state.compiler.is_some(), "the pinned compiler stays");
        assert!(clock().is_none());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _scope = Scope::enter(&mut state);
            remember_digest(&path, stamp, SystemTime::now(), [8; 32]);
            panic!("a command panics");
        }));
        assert!(result.is_err());
        assert_eq!(state.digest_reads, 2);
        assert!(clock().is_none());
        // A scope inside a scope hides the outer state and restores it.
        let mut outer = ResidentState::new();
        let mut inner = ResidentState::new();
        let outer_scope = Scope::enter(&mut outer);
        {
            let _inner_scope = Scope::enter(&mut inner);
            remember_digest(&path, stamp, SystemTime::now(), [9; 32]);
        }
        remember_digest(&path, stamp, SystemTime::now(), [9; 32]);
        drop(outer_scope);
        assert_eq!((inner.digest_reads, outer.digest_reads), (1, 1));
    }

    #[cfg(unix)]
    #[test]
    fn a_text_comes_back_only_while_the_stamp_is_clean() {
        let (_temporary, path) = file("real\n");
        let metadata = fs::metadata(&path).unwrap();
        let stamp = FileStamp::from_metadata(&metadata);
        let mut state = ResidentState::new();
        let _scope = Scope::enter(&mut state);
        // Read within the granularity of the stamp: a later write could have the same stamp.
        remember_source(&path, &metadata, stamp.time(), "racy\n");
        assert_eq!(cached_source(&path, &metadata), None);
        remember_source(&path, &metadata, stamp.time() + RACY, "clean\n");
        assert_eq!(cached_source(&path, &metadata).as_deref(), Some("clean\n"));
        // Another file with the same name is another stamp.
        fs::remove_file(&path).unwrap();
        fs::write(&path, "real\n").unwrap();
        let other = fs::metadata(&path).unwrap();
        assert_eq!(cached_source(&path, &other), None);
    }

    #[cfg(unix)]
    #[test]
    fn read_source_text_does_not_open_a_file_whose_stamp_is_clean() {
        let (_temporary, path) = file("real\n");
        let metadata = fs::metadata(&path).unwrap();
        let stamp = FileStamp::from_metadata(&metadata);
        let mut state = ResidentState::new();
        {
            let _scope = Scope::enter(&mut state);
            // The first read is from the file, and a text that was read at once is racy.
            assert_eq!(read_source_text(&path).unwrap(), "real\n");
            assert_eq!(read_source_text(&path).unwrap(), "real\n");
            // A clean entry that is not what the file holds shows that the file is not opened.
            remember_source(&path, &metadata, stamp.time() + RACY, "planted\n");
            assert_eq!(read_source_text(&path).unwrap(), "planted\n");
            // A write changes the stamp, even with the same length and modification time.
            let modified = fs::metadata(&path).unwrap().modified().unwrap();
            fs::write(&path, "rewrit\n").unwrap();
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            assert_eq!(read_source_text(&path).unwrap(), "rewrit\n");
            // Errors are those of a real read, every time.
            let missing = path.with_file_name("Missing.tz");
            let first = read_source_text(&missing).unwrap_err().into_data().message;
            assert_eq!(read_source_text(&missing).unwrap_err().message, first);
            let invalid = path.with_file_name("Invalid.tz");
            fs::write(&invalid, [0xff, 0xfe, b'\n']).unwrap();
            let first = read_source_text(&invalid).unwrap_err().into_data().message;
            assert!(first.contains("UTF-8"), "{first}");
            assert_eq!(read_source_text(&invalid).unwrap_err().message, first);
        }
        assert_eq!(state.source_hits, 1);
        // Without a state the file is read as it always was.
        assert_eq!(read_source_text(&path).unwrap(), "rewrit\n");
    }

    #[cfg(unix)]
    #[test]
    fn file_digest_does_not_open_a_file_whose_stamp_is_clean() {
        let (_temporary, path) = file("hashed\n");
        let stamp = FileStamp::from_metadata(&fs::metadata(&path).unwrap());
        let mut state = ResidentState::new();
        {
            let _scope = Scope::enter(&mut state);
            assert_eq!(file_digest(&path).unwrap(), digest_of(b"hashed\n"));
            remember_digest(&path, stamp, stamp.time() + RACY, [5; 32]);
            assert_eq!(file_digest(&path).unwrap(), [5; 32]);
            fs::write(&path, "hashes\n").unwrap();
            assert_eq!(file_digest(&path).unwrap(), digest_of(b"hashes\n"));
            assert!(file_digest(&path.with_file_name("Missing.tz")).is_err());
        }
        assert_eq!(state.digest_hits, 1);
        assert_eq!(file_digest(&path).unwrap(), digest_of(b"hashes\n"));
    }

    #[test]
    fn the_state_is_trimmed_over_the_limit_and_the_compiler_stays_pinned() {
        let (_temporary, path) = file("text\n");
        let metadata = fs::metadata(&path).unwrap();
        let mut state = ResidentState::new();
        assert!(!state.compiler_changed());
        assert!(state.compiler_identity().is_some_and(|hex| hex.len() == 64));
        let _scope = Scope::enter(&mut state);
        remember_source(&path, &metadata, SystemTime::now(), "text\n");
        drop(_scope);
        assert_eq!(state.bytes(), 5);
        assert!(!state.trim());
        state.source_bytes = MAX_RESIDENT_BYTES + 1;
        assert!(state.trim());
        assert_eq!(state.bytes(), 0);
        assert!(state.compiler.is_some());
        // A state that was not made for a process that stays has no compiler to compare with.
        assert!(!ResidentState::default().compiler_changed());
    }

    #[test]
    fn the_frontend_cache_uses_the_pinned_identity_inside_a_scope() {
        let mut state = ResidentState::new();
        state.compiler = Some([3; 32]);
        assert_ne!(crate::frontend_cache::compiler_identity(), Some([3; 32]));
        {
            let _scope = Scope::enter(&mut state);
            assert_eq!(crate::frontend_cache::compiler_identity(), Some([3; 32]));
        }
        assert_ne!(crate::frontend_cache::compiler_identity(), Some([3; 32]));
        // The pinned identity is not the running one, so the compiler counts as changed.
        assert!(state.compiler_changed());
    }

    #[test]
    fn a_reset_forgets_what_was_read_and_keeps_the_compiler_that_started_the_process() {
        let (_temporary, path) = file("text\n");
        let metadata = fs::metadata(&path).unwrap();
        // An identity that no file on disk has: the state started from another compiler.
        let mut state = ResidentState::pinned_to([9; 32]);
        state.compiler_digest = Some([4; 32]);
        {
            let _scope = Scope::enter(&mut state);
            remember_source(&path, &metadata, SystemTime::now(), "text\n");
            let stamp = FileStamp::from_metadata(&metadata);
            remember_digest(&path, stamp, SystemTime::now(), [1; 32]);
        }
        assert!(state.bytes() > 0);
        assert_eq!((state.source_reads, state.digest_reads), (1, 1));
        state.reset();
        assert_eq!(state.bytes(), 0);
        assert_eq!((state.source_reads, state.digest_reads), (0, 0));
        assert_eq!(state.compiler, Some([9; 32]));
        assert_eq!(state.compiler_digest, Some([4; 32]));
        assert!(
            state.compiler_changed(),
            "the file on disk is still not the one that started the process"
        );
    }

    #[test]
    fn a_pinned_compiler_that_is_not_on_disk_counts_as_replaced_inside_the_scope() {
        assert!(
            !pinned_compiler_replaced(),
            "nothing is pinned outside a scope"
        );
        let mut running = ResidentState::new();
        {
            let _scope = Scope::enter(&mut running);
            assert!(!pinned_compiler_replaced());
        }
        let mut replaced = ResidentState::pinned_to([9; 32]);
        let _scope = Scope::enter(&mut replaced);
        assert!(pinned_compiler_replaced());
    }

    #[test]
    fn the_digest_of_the_compiler_is_taken_once_from_the_file_that_started_the_process() {
        let calls = std::cell::Cell::new(0);
        let hashing = |digest: [u8; 32]| {
            let calls = &calls;
            move || {
                calls.set(calls.get() + 1);
                Ok(digest)
            }
        };
        // Outside a scope nothing is kept.
        assert_eq!(compiler_digest(hashing([1; 32])).unwrap(), [1; 32]);
        assert_eq!(compiler_digest(hashing([2; 32])).unwrap(), [2; 32]);
        assert_eq!(calls.get(), 2);

        // A state that pinned the file that is running: hashed once, then kept.
        let mut state = ResidentState::new();
        {
            let _scope = Scope::enter(&mut state);
            assert_eq!(compiler_digest(hashing([3; 32])).unwrap(), [3; 32]);
            assert_eq!(compiler_digest(hashing([4; 32])).unwrap(), [3; 32]);
        }
        assert_eq!(calls.get(), 3);
        assert_eq!(state.compiler_digest, Some([3; 32]));

        // A failure of the read is the caller's, and nothing is kept.
        let mut failing = ResidentState::new();
        {
            let _scope = Scope::enter(&mut failing);
            let error = compiler_digest(|| Err(io::Error::other("unreadable"))).unwrap_err();
            assert_eq!(error.to_string(), "unreadable");
            assert_eq!(compiler_digest(hashing([5; 32])).unwrap(), [5; 32]);
        }

        // A state that started from a file that is not on disk any more has no digest to give
        // when none was taken: the file at the path is another binary, and is not read.
        let mut replaced = ResidentState::pinned_to([9; 32]);
        {
            let _scope = Scope::enter(&mut replaced);
            let error = compiler_digest(hashing([6; 32])).unwrap_err();
            assert!(error.to_string().contains("was replaced"), "{error}");
        }
        assert_eq!(calls.get(), 4, "the replaced file was not hashed");
        // One that took it before the file was replaced gives it also then.
        replaced.compiler_digest = Some([7; 32]);
        let _scope = Scope::enter(&mut replaced);
        assert_eq!(compiler_digest(hashing([8; 32])).unwrap(), [7; 32]);
        assert_eq!(calls.get(), 4);
    }

    struct CountedDrop<'a>(&'a std::sync::atomic::AtomicUsize);

    impl Drop for CountedDrop<'_> {
        fn drop(&mut self) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[test]
    fn subprocess_fast_exit_probe() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        if std::env::var_os("TSUZURI_TEST_FAST_EXIT_PROBE").is_none_or(|v| v != "1") {
            return;
        }
        static DROPS: AtomicUsize = AtomicUsize::new(0);
        let scope = FastExitScope::enter();
        {
            let _deferred = DeferDrop::new(CountedDrop(&DROPS));
            park_for_fast_exit(CountedDrop(&DROPS));
        }
        scope.finish_and_forget();
        std::process::exit(DROPS.load(Ordering::SeqCst) as i32);
    }

    #[test]
    fn fast_exit_destroys_or_skips_parked_values_across_lifecycle_and_modes() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        // 1. `finish_and_forget` skips destruction and clears `FAST_EXIT_SINK`.
        static FORGOTTEN: AtomicUsize = AtomicUsize::new(0);
        FORGOTTEN.store(0, Ordering::SeqCst);
        {
            let scope = FastExitScope::enter_with(true);
            {
                let _deferred = DeferDrop::new(CountedDrop(&FORGOTTEN));
                park_for_fast_exit(CountedDrop(&FORGOTTEN));
            }
            assert_eq!(FORGOTTEN.load(Ordering::SeqCst), 0);
            scope.finish_and_forget();
        }
        assert_eq!(FORGOTTEN.load(Ordering::SeqCst), 0);
        FAST_EXIT_SINK.with(|sink| assert!(sink.borrow().is_none()));

        // 2. Ordinary scope drop without `finish_and_forget` destroys parked values and clears sink.
        static DROPPED: AtomicUsize = AtomicUsize::new(0);
        DROPPED.store(0, Ordering::SeqCst);
        {
            let _scope = FastExitScope::enter_with(true);
            let _deferred = DeferDrop::new(CountedDrop(&DROPPED));
            park_for_fast_exit(CountedDrop(&DROPPED));
        }
        assert_eq!(DROPPED.load(Ordering::SeqCst), 2);
        FAST_EXIT_SINK.with(|sink| assert!(sink.borrow().is_none()));

        // 3. Panic unwinding destroys both already-parked values and in-flight `DeferDrop` values.
        static UNWOUND: AtomicUsize = AtomicUsize::new(0);
        UNWOUND.store(0, Ordering::SeqCst);
        let panicked = std::panic::catch_unwind(|| {
            let _scope = FastExitScope::enter_with(true);
            park_for_fast_exit(CountedDrop(&UNWOUND));
            let _deferred = DeferDrop::new(CountedDrop(&UNWOUND));
            panic!("unwind fast exit scope");
        });
        assert!(panicked.is_err());
        assert_eq!(UNWOUND.load(Ordering::SeqCst), 2);
        FAST_EXIT_SINK.with(|sink| assert!(sink.borrow().is_none()));

        // 4. Active resident `Scope` never parks values and never forgets even if a scope existed.
        static RESIDENT: AtomicUsize = AtomicUsize::new(0);
        RESIDENT.store(0, Ordering::SeqCst);
        let mut state = ResidentState::new();
        {
            let outer_fast = FastExitScope::enter_with(true);
            park_for_fast_exit(CountedDrop(&RESIDENT));
            let _resident = Scope::enter(&mut state);
            {
                let _deferred = DeferDrop::new(CountedDrop(&RESIDENT));
                park_for_fast_exit(CountedDrop(&RESIDENT));
            }
            // The two resident-mode items dropped immediately on scope exit.
            assert_eq!(RESIDENT.load(Ordering::SeqCst), 2);
            // `finish_and_forget` while `is_active()` is true drops the earlier item too.
            outer_fast.finish_and_forget();
            assert_eq!(RESIDENT.load(Ordering::SeqCst), 3);
        }
        FAST_EXIT_SINK.with(|sink| assert!(sink.borrow().is_none()));

        // 5. Subprocess environment matrix: default profile, forced fast-exit, explicit opt-out,
        // and sanitizer modes (`TSUZURI_ASAN=1`, `TSUZURI_TSAN=1`).
        let exe = std::env::current_exe().unwrap();
        let default_expected_drops = if cfg!(debug_assertions) { 2 } else { 0 };
        for (extra_env, expected_drops) in [
            (&[][..], default_expected_drops),
            (&[("TSUZURI_FAST_EXIT", "1")][..], 0),
            (
                &[("TSUZURI_FAST_EXIT", "1"), ("TSUZURI_DROP_AT_EXIT", "1")][..],
                2,
            ),
            (&[("TSUZURI_FAST_EXIT", "1"), ("TSUZURI_ASAN", "1")][..], 2),
            (&[("TSUZURI_FAST_EXIT", "1"), ("TSUZURI_TSAN", "1")][..], 2),
        ] {
            let mut cmd = std::process::Command::new(&exe);
            cmd.args([
                "--exact",
                "resident::tests::subprocess_fast_exit_probe",
                "--nocapture",
            ]);
            cmd.env("TSUZURI_TEST_FAST_EXIT_PROBE", "1");
            for key in [
                "TSUZURI_FAST_EXIT",
                "TSUZURI_DROP_AT_EXIT",
                "TSUZURI_ASAN",
                "TSUZURI_TSAN",
            ] {
                cmd.env_remove(key);
            }
            for &(k, v) in extra_env {
                cmd.env(k, v);
            }
            let status = cmd.status().unwrap();
            assert_eq!(status.code(), Some(expected_drops), "env={extra_env:?}");
        }
    }
}
