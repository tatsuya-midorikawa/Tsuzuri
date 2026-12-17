//! `.tzlib`: one package as one file (E28, D-73).
//!
//! A `.tzlib` holds the package's own `Tsuzuri.toml` and its `.tz`, `.tt`, and `.tc` sources with
//! LF line endings, and nothing of its dependencies, which stay entries of `[dependencies]`. The
//! same files give the same bytes on every host. All integers are little-endian, without padding:
//!
//! ```text
//! offset  size  field
//! 0       8     magic b"TZLIB\0\0\x01"
//! 8       4     format version, u32 (1)
//! 12      32    content SHA-256: `package::content_digest` of the files
//! 44      4     entry count, u32 (2 to 4097: the manifest and 1 to 4096 sources)
//! 48      ...   table of contents, one entry per file, paths strictly ascending in byte order:
//!                 path length u32 (1 to 1024), path, payload offset u64, length u64
//! ...     ...   payload: the files in the order of the table, without gaps
//! end-32  32    archive SHA-256 of every byte before it
//! ```
//!
//! [`Archive::decode`] checks every field before it returns a file, so a `.tzlib` that it accepts
//! is the one that [`Archive::encode`] writes for those files.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::cache::Sha256;
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::driver::{TemporaryDirectory, io_error};
use crate::package::MAX_PACKAGE_FILE_BYTES;
use crate::syntax::MAX_SOURCE_BYTES;

/// The file extension, compared without case.
pub const EXTENSION: &str = "tzlib";
/// The largest `.tzlib` that is read or written.
pub const MAX_ARCHIVE_BYTES: usize = 64 << 20;
/// The limits of module discovery (`driver::collect_sources`), which a package directory has too.
const MAX_SOURCES: usize = 4096;
const MAX_PATH_SEGMENTS: usize = 16;
const MAX_DIRECTORIES: usize = 1024;
const MAX_PATH_BYTES: usize = 1024;
const MAGIC: &[u8; 8] = b"TZLIB\0\0\x01";
const FORMAT_VERSION: u32 = 1;
const HEADER_BYTES: usize = 8 + 4 + 32 + 4;
const CHECKSUM_BYTES: usize = 32;
const MANIFEST: &str = "Tsuzuri.toml";

/// Whether `path` has the `.tzlib` extension.
pub fn has_extension(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION))
}

/// Whether `path` is a `.tzlib`: a regular file with the extension. A directory of that name is a
/// package directory, and a symbolic link is neither.
pub fn is_archive(path: &Path) -> bool {
    has_extension(path) && fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

thread_local! {
    static IN_MEMORY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives and `enabled` is set, the `.tzlib` dependencies that this thread loads stay in
/// memory and the package store is neither read nor written: `--no-cache`.
pub struct InMemoryScope(bool);

impl InMemoryScope {
    pub fn enter(enabled: bool) -> Self {
        Self(IN_MEMORY.with(|cell| cell.replace(enabled)))
    }
}

impl Drop for InMemoryScope {
    fn drop(&mut self) {
        IN_MEMORY.with(|cell| cell.set(self.0));
    }
}

/// The package store that unpacked `.tzlib` files go to, with its `tzlib` directory made: `None`
/// inside an [`InMemoryScope`], without a cache root (`TSUZURI_CACHE_DIR=`), and for a root that
/// cannot hold packages.
pub fn store() -> Option<PathBuf> {
    if IN_MEMORY.with(std::cell::Cell::get) {
        return None;
    }
    crate::cache::open_package_store(&crate::cache::default_root()?, EXTENSION).ok()
}

/// The messages of `E1011` for a `.tzlib` package whose manifest names a package directory,
/// which is not where the `.tzlib` goes, or a git commit: its dependencies are version
/// requirements and other `.tzlib` files, by path or by url (E29).
pub const DIRECTORY_DEPENDENCY: &str =
    "a .tzlib package cannot declare directory path dependencies";
pub const GIT_DEPENDENCY: &str = "a .tzlib package cannot declare git dependencies; use a version requirement or the path of a .tzlib";
/// The message of `E1011` for a `.tzlib` that a url names and whose manifest names a path or a
/// git commit (E29): no directory holds the file, so a path has nothing to be relative to.
pub const URL_DEPENDENCIES: &str =
    "a .tzlib that a url names can declare only version requirements and tzlib url dependencies";
/// The message of `E2000` for a `.tzlib` package with `[native]`, whose paths are those of one
/// machine.
pub const NATIVE_SETTINGS: &str =
    "a .tzlib package cannot declare [native] link settings; move them to the application manifest";

/// The `.tzlib` of the root package of `project`, which the caller has analyzed (`--emit
/// tzlib`): its manifest and its own sources as the project read them, and nothing of its
/// dependencies. The sources are those of every target (E31): the ones that `[sources]` selects
/// for other targets than the project's were not analyzed, and must parse.
pub fn package(project: &crate::driver::Project) -> Result<Vec<u8>, Diagnostic> {
    use crate::package::DependencySource;
    let manifest = project.root_package.as_ref().and_then(|package| {
        let index = project.manifests.iter().position(|file| {
            file.relative_path == Path::new(MANIFEST) && file.package.as_ref() == Some(package)
        })?;
        Some((package, index))
    });
    let Some((package, index)) = manifest else {
        return Err(Diagnostic::of(
            DiagnosticKind::ProjectManifestMissing,
            "--emit tzlib requires a Tsuzuri.toml in the package directory",
            Span::default(),
        ));
    };
    let text = &project.manifests[index].text;
    // The spans are those of `Project::source_for`, which numbers the manifests after the sources.
    let manifest = crate::package::parse_manifest(text, project.sources.len() + index)?;
    if let Some((_, span)) = &manifest.native {
        return Err(Diagnostic::of(
            DiagnosticKind::NativeLinkSettingNotAllowed,
            NATIVE_SETTINGS,
            *span,
        ));
    }
    for dependency in manifest.dependencies.values() {
        let refused = match &dependency.source {
            DependencySource::Path(path) if !is_archive(&package.root.join(path)) => {
                DIRECTORY_DEPENDENCY
            }
            DependencySource::Git { .. } => GIT_DEPENDENCY,
            DependencySource::Path(_)
            | DependencySource::Registry(_)
            | DependencySource::Tzlib { .. } => continue,
        };
        return Err(Diagnostic::of(
            DiagnosticKind::DependencyKindNotAllowed,
            refused,
            dependency.span,
        ));
    }
    let mut files = BTreeMap::from([(MANIFEST.to_owned(), text.clone())]);
    project.parse_inactive_sources()?;
    for source in project.sources.iter().chain(&project.inactive) {
        if source.origin == crate::check::ModuleOrigin::User
            && source.package.as_ref() == Some(package)
        {
            let path = source
                .relative_path
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            files.insert(path, source.text.clone());
        }
    }
    Archive::encode(&files)
}

/// The text of the file at `path` when the path is that of a `.tzlib` followed by a path inside
/// it, as the files of a `.tzlib` that is not unpacked are named: a diagnostic about such a
/// file shows its line.
pub fn member_text(path: &Path) -> Option<String> {
    let archive = path.ancestors().skip(1).find(|file| is_archive(file))?;
    let inner = path
        .strip_prefix(archive)
        .ok()?
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    Archive::read(archive, Span::default())
        .ok()?
        .files
        .remove(&inner)
}

/// A verified `.tzlib`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Archive {
    /// [`crate::package::content_sha256`] of `files`.
    pub content_sha256: String,
    /// `Tsuzuri.toml` and the sources by `/`-separated path, with LF line endings.
    pub files: BTreeMap<String, String>,
}

/// Why files cannot be a `.tzlib`: the kind is `TzlibTooLarge` for a limit and `TzlibInvalid`
/// otherwise.
type Refusal = (DiagnosticKind, String);

fn invalid(detail: impl Into<String>) -> Refusal {
    (DiagnosticKind::TzlibInvalid, detail.into())
}

fn too_large(detail: impl Into<String>) -> Refusal {
    (DiagnosticKind::TzlibTooLarge, detail.into())
}

/// Whether `name` is one segment of a module path as the checker reads module names: one
/// identifier, not `_` or a keyword.
fn module_segment(name: &str) -> bool {
    use crate::syntax::{Token, TokenKind};
    crate::lexer::lex(name, crate::syntax::Edition::LATEST).is_ok_and(|tokens| {
        matches!(
            tokens.as_slice(),
            [Token { kind: TokenKind::Ident(text), .. }, Token { kind: TokenKind::End, .. }]
                if text == name && name != "_"
        )
    })
}

/// The rules that the files of a `.tzlib` follow, for [`Archive::encode`] and [`Archive::decode`]
/// alike: the manifest and 1 to 4096 sources at the paths of modules, which no file system
/// merges, within the size limits of a package directory, with LF line endings, and a manifest
/// that every host reads alike, whose `[sources]` leaves none of the sources out (E31).
fn check_files(files: &BTreeMap<String, String>) -> Result<(), Refusal> {
    let Some(manifest) = files.get(MANIFEST).filter(|_| files.len() >= 2) else {
        return Err(invalid(
            "a .tzlib holds Tsuzuri.toml and at least one .tz, .tt, or .tc source",
        ));
    };
    if files.len() > MAX_SOURCES + 1 {
        return Err(too_large(format!(
            "a .tzlib holds at most {MAX_SOURCES} sources"
        )));
    }
    if manifest.len() > MAX_PACKAGE_FILE_BYTES {
        return Err(too_large(format!(
            "Tsuzuri.toml exceeds the {MAX_PACKAGE_FILE_BYTES}-byte limit"
        )));
    }
    // Every file and directory by its ASCII-lowercase form: a case-insensitive file system
    // merges those that differ only in case.
    let mut folded = BTreeMap::<String, String>::new();
    let mut directories = 0;
    for (path, text) in files {
        if path.len() > MAX_PATH_BYTES {
            return Err(too_large(format!(
                "a path is longer than {MAX_PATH_BYTES} bytes"
            )));
        }
        let segments: Vec<&str> = path.split('/').collect();
        // Directories that are identifiers and a file whose name is one that starts with an
        // uppercase letter: no other path is a module, and none of these leaves the package.
        let module = crate::driver::source_kind(Path::new(path)).is_some()
            && segments.iter().enumerate().all(|(index, segment)| {
                let file = index + 1 == segments.len();
                let name = match segment.rsplit_once('.') {
                    Some((stem, _)) if file => stem,
                    _ => segment,
                };
                segment.len() <= 255
                    && module_segment(name)
                    && (!file || name.starts_with(|first: char| first.is_ascii_uppercase()))
            });
        if path != MANIFEST && !module {
            return Err(invalid(format!(
                "'{}' is not the path of a .tz, .tt, or .tc module",
                path.escape_default()
            )));
        }
        if segments.len() > MAX_PATH_SEGMENTS {
            return Err(too_large(format!(
                "'{path}' has more than {MAX_PATH_SEGMENTS} path segments"
            )));
        }
        if path != MANIFEST && text.len() > MAX_SOURCE_BYTES {
            return Err(too_large(format!(
                "'{path}' exceeds the {MAX_SOURCE_BYTES}-byte source limit"
            )));
        }
        if text.contains('\r') {
            return Err(invalid(format!(
                "'{path}' has a carriage return, which a .tzlib does not store (only a CRLF line ending becomes LF)"
            )));
        }
        for depth in 1..=segments.len() {
            let prefix = segments[..depth].join("/");
            match folded.get(&prefix.to_ascii_lowercase()) {
                Some(other) if *other != prefix => {
                    return Err(invalid(format!(
                        "'{other}' and '{prefix}' differ only in case"
                    )));
                }
                Some(_) => {}
                None => {
                    directories += usize::from(depth < segments.len());
                    folded.insert(prefix.to_ascii_lowercase(), prefix);
                }
            }
        }
        if directories >= MAX_DIRECTORIES {
            return Err(too_large(format!(
                "a .tzlib holds fewer than {MAX_DIRECTORIES} directories"
            )));
        }
    }
    let manifest = crate::package::parse_manifest(manifest, 0).map_err(|error| {
        invalid(format!(
            "Tsuzuri.toml is not a valid manifest: {}",
            error.message
        ))
    })?;
    // `\` separates and `:` names a drive on Windows only: with neither, a path is the same
    // path on every host.
    for (name, dependency) in &manifest.dependencies {
        if let crate::package::DependencySource::Path(path) = &dependency.source
            && path.to_string_lossy().contains(['\\', ':'])
        {
            return Err(invalid(format!(
                "the path of dependency '{name}' in Tsuzuri.toml has '\\' or ':'; separate its parts with '/'"
            )));
        }
    }
    // E31: the sources are those that `[sources]` selects for some target, in directories that
    // are spelled as it lists them.
    if let Some(path) = files
        .keys()
        .find(|path| *path != MANIFEST && !manifest.sources.includes_all_targets_path(path))
    {
        return Err(invalid(format!(
            "'{path}' is in a directory that [sources] of Tsuzuri.toml leaves out of the package"
        )));
    }
    // Each part of an entry, as the store checks the package that `fetch` writes out
    // (`validate_sources_directories`): spelled as the paths are, and a directory.
    for (key, entry) in manifest.sources.entries() {
        let parts: Vec<&str> = entry.split('/').collect();
        for depth in 1..=parts.len() {
            let prefix = parts[..depth].join("/");
            let Some(found) = folded.get(&prefix.to_ascii_lowercase()) else {
                break;
            };
            if *found != prefix {
                return Err(invalid(format!(
                    "[sources] {key} of Tsuzuri.toml lists '{entry}', but the directory is '{found}'"
                )));
            }
            if files.contains_key(found) {
                return Err(invalid(format!(
                    "[sources] {key} of Tsuzuri.toml lists '{entry}', but '{found}' is a file; [sources] lists directories"
                )));
            }
        }
    }
    Ok(())
}

fn hex(digest: &[u8; 32]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The bytes of a `.tzlib` from `position` on, read without ever indexing past the end.
struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(count)?;
        let bytes = self.bytes.get(self.position..end)?;
        self.position = end;
        Some(bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

impl Archive {
    /// The `.tzlib` of `files`, which are `Tsuzuri.toml` and the sources by `/`-separated path.
    /// CRLF line endings become LF first, so the bytes do not depend on the host that wrote the
    /// files.
    pub fn encode(files: &BTreeMap<String, String>) -> Result<Vec<u8>, Diagnostic> {
        let files: BTreeMap<String, String> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.replace("\r\n", "\n")))
            .collect();
        let refuse = |(kind, detail): Refusal| {
            Diagnostic::of(
                kind,
                format!("the package cannot be a .tzlib: {detail}"),
                Span::default(),
            )
        };
        check_files(&files).map_err(refuse)?;
        let size = HEADER_BYTES
            + files
                .iter()
                .map(|(path, text)| 4 + path.len() + 16 + text.len())
                .sum::<usize>()
            + CHECKSUM_BYTES;
        if size > MAX_ARCHIVE_BYTES {
            return Err(refuse(too_large(format!(
                "a .tzlib has at most {MAX_ARCHIVE_BYTES} bytes"
            ))));
        }
        let mut bytes = Vec::with_capacity(size);
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        bytes.extend_from_slice(&crate::package::content_digest(&files));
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
            bytes.extend_from_slice(text.as_bytes());
        }
        let mut hash = Sha256::new();
        hash.update(&bytes);
        bytes.extend_from_slice(&hash.finalize());
        Ok(bytes)
    }

    /// The files of the `.tzlib` `bytes`, after checking in this order: the length, the magic and
    /// the format version, the archive SHA-256, the table of contents and the payload it
    /// describes, the rules of the files (`check_files`), and the content SHA-256. A failure is
    /// `E2007` (`tzlib_invalid` or `tzlib_checksum_mismatch`), or `E1017` (`tzlib_too_large`)
    /// for a limit, at `span`.
    pub fn decode(bytes: &[u8], span: Span) -> Result<Self, Diagnostic> {
        let refuse = |(kind, detail): Refusal| {
            let message = if kind == DiagnosticKind::TzlibTooLarge {
                format!("the .tzlib exceeds a limit of this compiler: {detail}")
            } else {
                format!(
                    "the .tzlib is not valid: {detail}; build it again with tsuzuri build --emit tzlib"
                )
            };
            Diagnostic::of(kind, message, span)
        };
        let mismatch = |what: &str| {
            Diagnostic::of(
                DiagnosticKind::TzlibChecksumMismatch,
                format!(
                    "the .tzlib does not match its {what} SHA-256: the file is damaged or was changed; get it again"
                ),
                span,
            )
        };
        if bytes.len() > MAX_ARCHIVE_BYTES {
            return Err(refuse(too_large(format!(
                "a .tzlib has at most {MAX_ARCHIVE_BYTES} bytes"
            ))));
        }
        if bytes.len() < HEADER_BYTES + CHECKSUM_BYTES {
            return Err(refuse(invalid("the file is shorter than its header")));
        }
        if &bytes[..MAGIC.len()] != MAGIC {
            return Err(refuse(invalid(
                "the file does not start with the .tzlib magic",
            )));
        }
        let (body, checksum) = bytes.split_at(bytes.len() - CHECKSUM_BYTES);
        let mut reader = Reader {
            bytes: body,
            position: MAGIC.len(),
        };
        let truncated = || refuse(invalid("the table of contents is truncated"));
        let version = reader.u32().ok_or_else(truncated)?;
        if version != FORMAT_VERSION {
            return Err(refuse(invalid(format!(
                "format version {version} is not supported; this compiler reads version {FORMAT_VERSION}"
            ))));
        }
        let mut hash = Sha256::new();
        hash.update(body);
        if hash.finalize() != checksum {
            return Err(mismatch("archive"));
        }
        let content = reader.take(32).ok_or_else(truncated)?;
        let count = reader.u32().ok_or_else(truncated)? as usize;
        if count > MAX_SOURCES + 1 {
            return Err(refuse(too_large(format!(
                "a .tzlib holds at most {MAX_SOURCES} sources"
            ))));
        }
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let length = reader.u32().ok_or_else(truncated)? as usize;
            if length > MAX_PATH_BYTES {
                return Err(refuse(too_large(format!(
                    "a path is longer than {MAX_PATH_BYTES} bytes"
                ))));
            }
            let path = std::str::from_utf8(reader.take(length).ok_or_else(truncated)?)
                .map_err(|_| refuse(invalid("a path is not UTF-8")))?;
            let offset = reader.u64().ok_or_else(truncated)?;
            let length = reader.u64().ok_or_else(truncated)?;
            entries.push((path, offset, length));
        }
        let payload = &body[reader.position..];
        let mut files = BTreeMap::<String, String>::new();
        let mut end = 0u64;
        for (path, offset, length) in entries {
            if let Some((last, _)) = files.last_key_value()
                && path <= last.as_str()
            {
                return Err(refuse(invalid(format!(
                    "'{}' does not follow '{}' in byte order",
                    path.escape_default(),
                    last.escape_default()
                ))));
            }
            // The files follow one another without gaps, so each starts where the last ended.
            let next = offset
                .checked_add(length)
                .filter(|next| offset == end && *next <= payload.len() as u64)
                .ok_or_else(|| {
                    refuse(invalid(format!(
                        "the payload of '{}' is not where the table of contents says",
                        path.escape_default()
                    )))
                })?;
            let text =
                std::str::from_utf8(&payload[end as usize..next as usize]).map_err(|_| {
                    refuse(invalid(format!("'{}' is not UTF-8", path.escape_default())))
                })?;
            files.insert(path.to_owned(), text.to_owned());
            end = next;
        }
        if end != payload.len() as u64 {
            return Err(refuse(invalid("bytes follow the last file")));
        }
        check_files(&files).map_err(refuse)?;
        let digest = crate::package::content_digest(&files);
        if digest != content {
            return Err(mismatch("content"));
        }
        Ok(Self {
            content_sha256: hex(&digest),
            files,
        })
    }

    /// Reads and verifies the `.tzlib` at `path`; a failure is reported at `span`.
    pub fn read(path: &Path, span: Span) -> Result<Self, Diagnostic> {
        let mut bytes = Vec::new();
        fs::File::open(path)
            .and_then(|file| {
                file.take(MAX_ARCHIVE_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
            })
            .map_err(|error| {
                let mut diagnostic = io_error("read .tzlib", path, error);
                diagnostic.span = span;
                diagnostic
            })?;
        Self::decode(&bytes, span)
    }

    /// The manifest of the package, which [`Archive::decode`] has checked to parse.
    pub fn manifest(&self) -> Result<crate::package::Manifest, Diagnostic> {
        crate::package::parse_manifest(self.files.get(MANIFEST).map_or("", String::as_str), 0)
    }

    /// The directory `<store>/tzlib/<content sha256>/` with the files, for the tools that need
    /// real paths (the language server, debug information). `store` is the package store
    /// ([`store`]). An entry that is there is used when its files still have the content hash and
    /// replaced when they do not; a new entry is written to a temporary directory of the store
    /// and renamed, so processes that unpack the same `.tzlib` at once agree.
    pub fn materialize_in_store(&self, store: &Path) -> Result<PathBuf, Diagnostic> {
        let target = store.join(EXTENSION).join(&self.content_sha256);
        let intact =
            || crate::fetch::store_sha256(&target).as_deref() == Some(self.content_sha256.as_str());
        if intact() {
            return Ok(target);
        }
        let temporary = TemporaryDirectory::new(store)?;
        let package = temporary.path.join("package");
        for (path, text) in &self.files {
            let path = path
                .split('/')
                .fold(package.clone(), |path, segment| path.join(segment));
            let parent = path.parent().expect("package files are below the package");
            fs::create_dir_all(parent)
                .map_err(|error| io_error("create package directory", parent, error))?;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .and_then(|mut file| file.write_all(text.as_bytes()))
                .map_err(|error| io_error("write package file", &path, error))?;
        }
        // A file system may refuse a name or keep it otherwise (a device name on Windows): an
        // entry that would not verify is not installed.
        if crate::fetch::store_sha256(&package).as_deref() != Some(self.content_sha256.as_str()) {
            return Err(io_error(
                "store package",
                &target,
                io::Error::other(
                    "this file system does not keep the files of the .tzlib as they are",
                ),
            ));
        }
        for attempt in 0..3 {
            match fs::symlink_metadata(&target) {
                Ok(_) => {
                    if intact() {
                        return Ok(target);
                    }
                    // The damaged entry goes away with the temporary directory.
                    let stale = temporary.path.join(format!("stale-{attempt}"));
                    match fs::rename(&target, &stale) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                        Err(error) => {
                            return Err(io_error("replace damaged package", &target, error));
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(io_error("inspect package", &target, error)),
            }
            match fs::rename(&package, &target) {
                Ok(()) => return Ok(target),
                // Another process stored the package first; check it again.
                Err(_) if fs::symlink_metadata(&target).is_ok() => {}
                Err(error) => return Err(io_error("store package", &target, error)),
            }
        }
        Err(io_error(
            "store package",
            &target,
            io::Error::other("the entry kept changing"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GEOMETRY: &str = "[package]\nname = \"geometry-core\"\nversion = \"0.1.0\"\n";
    const POINT: &str = "def value :: i64\nfn value = 42\n";

    fn files(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
            .collect()
    }

    /// A `.tzlib` written field by field from the layout, without `Archive::encode`, so that a
    /// test can set any field to a value that `encode` never writes. The archive SHA-256 is
    /// always that of the bytes: the checks behind it are the ones under test.
    struct Raw {
        count: u32,
        content: [u8; 32],
        /// Path, payload offset, and length.
        entries: Vec<(Vec<u8>, u64, u64)>,
        payload: Vec<u8>,
    }

    impl Raw {
        /// The entries in the given order, one after another in the payload.
        fn of(entries: &[(&str, &str)]) -> Self {
            let mut payload = Vec::new();
            let table = entries
                .iter()
                .map(|(path, text)| {
                    let offset = payload.len() as u64;
                    payload.extend_from_slice(text.as_bytes());
                    (path.as_bytes().to_vec(), offset, text.len() as u64)
                })
                .collect();
            Self {
                count: entries.len() as u32,
                content: crate::package::content_digest(&files(entries)),
                entries: table,
                payload,
            }
        }

        fn bytes(&self) -> Vec<u8> {
            let mut bytes = MAGIC.to_vec();
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(&self.content);
            bytes.extend_from_slice(&self.count.to_le_bytes());
            for (path, offset, length) in &self.entries {
                bytes.extend_from_slice(&(path.len() as u32).to_le_bytes());
                bytes.extend_from_slice(path);
                bytes.extend_from_slice(&offset.to_le_bytes());
                bytes.extend_from_slice(&length.to_le_bytes());
            }
            bytes.extend_from_slice(&self.payload);
            let mut hash = Sha256::new();
            hash.update(&bytes);
            bytes.extend_from_slice(&hash.finalize());
            bytes
        }
    }

    #[track_caller]
    fn rejected(bytes: &[u8], kind: DiagnosticKind) -> String {
        let error = Archive::decode(bytes, Span::new(3, 7)).expect_err("the .tzlib is refused");
        assert_eq!(error.kind_of(), Some(kind), "{}", error.message);
        assert_eq!(error.span, Span::new(3, 7));
        error.message.clone()
    }

    #[track_caller]
    fn refuses(entries: &[(&str, &str)], kind: DiagnosticKind, detail: &str) {
        // The same files are refused when they are read and when they are written.
        let mut sorted = entries.to_vec();
        sorted.sort_unstable();
        let message = rejected(&Raw::of(&sorted).bytes(), kind);
        assert!(message.contains(detail), "{message}");
        let error = Archive::encode(&files(entries)).expect_err("the files are refused");
        assert_eq!(error.kind_of(), Some(kind), "{}", error.message);
        assert!(error.message.contains(detail), "{}", error.message);
    }

    #[test]
    fn encode_writes_the_layout_of_an_independent_reference() {
        let bytes =
            Archive::encode(&files(&[("Tsuzuri.toml", GEOMETRY), ("Point.tz", POINT)])).unwrap();
        // Python's hashlib and struct over the layout in the module documentation: 48 bytes of
        // header, the entries of `Point.tz` and `Tsuzuri.toml` in byte order, both texts, and
        // the SHA-256 of all of that.
        assert_eq!(bytes.len(), 222);
        assert_eq!(&bytes[..8], b"TZLIB\0\0\x01");
        assert_eq!(bytes[8..12], [1, 0, 0, 0]);
        assert_eq!(
            hex(bytes[12..44].try_into().unwrap()),
            "7948540d0d22602ebe527bbb228b364d248048395ffb2f5559224265d85ea6ab"
        );
        assert_eq!(bytes[44..48], [2, 0, 0, 0]);
        assert_eq!(
            hex(bytes[190..].try_into().unwrap()),
            "dc0a44714d309cce39ad92b4e830b8139b0b34ec6eb2f9cb716d949f087a64ef"
        );
        let mut hash = Sha256::new();
        hash.update(&bytes);
        assert_eq!(
            hash.hex(),
            "b01b3421b834cfcaa988e382d8ef8a0f46aa038379d663e77ffbd24f69ab56cb"
        );
        assert_eq!(
            bytes,
            Raw::of(&[("Point.tz", POINT), ("Tsuzuri.toml", GEOMETRY)]).bytes()
        );
        let archive = Archive::decode(&bytes, Span::default()).unwrap();
        assert_eq!(
            archive.content_sha256,
            "7948540d0d22602ebe527bbb228b364d248048395ffb2f5559224265d85ea6ab"
        );
        assert_eq!(
            archive.files,
            files(&[("Tsuzuri.toml", GEOMETRY), ("Point.tz", POINT)])
        );
        assert_eq!(archive.manifest().unwrap().name, "geometry-core");
        assert_eq!(Archive::encode(&archive.files).unwrap(), bytes);
    }

    #[test]
    fn crlf_and_lf_files_give_the_same_bytes() {
        let lf = files(&[
            ("Tsuzuri.toml", GEOMETRY),
            ("Point.tz", POINT),
            ("Shapes/Area.tt", "class Area 'a =\n    area :: 'a -> i64\n"),
        ]);
        let crlf: BTreeMap<String, String> = lf
            .iter()
            .map(|(path, text)| (path.clone(), text.replace('\n', "\r\n")))
            .collect();
        assert_ne!(lf, crlf);
        let bytes = Archive::encode(&lf).unwrap();
        assert_eq!(Archive::encode(&crlf).unwrap(), bytes);
        assert_eq!(Archive::decode(&bytes, Span::default()).unwrap().files, lf);
        // A carriage return that no line feed follows has no LF form.
        let error = Archive::encode(&files(&[
            ("Tsuzuri.toml", GEOMETRY),
            ("Point.tz", "1\r2\n"),
        ]))
        .unwrap_err();
        assert_eq!(error.kind_of(), Some(DiagnosticKind::TzlibInvalid));
        assert!(
            error.message.contains("carriage return"),
            "{}",
            error.message
        );
        rejected(
            &Raw::of(&[("Point.tz", "1\r\n"), ("Tsuzuri.toml", GEOMETRY)]).bytes(),
            DiagnosticKind::TzlibInvalid,
        );
    }

    #[test]
    fn every_flipped_bit_and_every_truncation_is_refused() {
        let bytes =
            Archive::encode(&files(&[("Tsuzuri.toml", GEOMETRY), ("Point.tz", POINT)])).unwrap();
        for index in 0..bytes.len() {
            for bit in 0..8 {
                let mut damaged = bytes.clone();
                damaged[index] ^= 1 << bit;
                let error = Archive::decode(&damaged, Span::default()).unwrap_err();
                // The magic and the version are read first; every other byte is under the
                // archive SHA-256, and the last 32 bytes are that hash.
                let expected = if index < 12 {
                    DiagnosticKind::TzlibInvalid
                } else {
                    DiagnosticKind::TzlibChecksumMismatch
                };
                assert_eq!(error.kind_of(), Some(expected), "byte {index} bit {bit}");
                assert_eq!(error.code, "E2007");
            }
        }
        for length in 0..bytes.len() {
            let error = Archive::decode(&bytes[..length], Span::default()).unwrap_err();
            assert_eq!(error.code, "E2007", "length {length}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        rejected(&longer, DiagnosticKind::TzlibChecksumMismatch);
    }

    #[test]
    fn decode_checks_the_table_and_the_payload_behind_a_valid_checksum() {
        let valid = || Raw::of(&[("Point.tz", POINT), ("Tsuzuri.toml", GEOMETRY)]);
        Archive::decode(&valid().bytes(), Span::default()).unwrap();

        // The content hash in the header is not that of the files.
        let mut raw = valid();
        raw.content[0] ^= 1;
        let message = rejected(&raw.bytes(), DiagnosticKind::TzlibChecksumMismatch);
        assert!(message.contains("content SHA-256"), "{message}");

        // Paths ascend strictly in byte order.
        let raw = Raw::of(&[("Tsuzuri.toml", GEOMETRY), ("Point.tz", POINT)]);
        let message = rejected(&raw.bytes(), DiagnosticKind::TzlibInvalid);
        assert!(message.contains("byte order"), "{message}");
        let raw = Raw::of(&[
            ("Point.tz", POINT),
            ("Point.tz", POINT),
            ("Tsuzuri.toml", GEOMETRY),
        ]);
        rejected(&raw.bytes(), DiagnosticKind::TzlibInvalid);

        // The entry count and the table agree. A count that is too high reads the payload as
        // an entry, whose fields are then whatever the text holds.
        for count in [0, 1] {
            let mut raw = valid();
            raw.count = count;
            rejected(&raw.bytes(), DiagnosticKind::TzlibInvalid);
        }
        let mut raw = valid();
        raw.count = 3;
        let error = Archive::decode(&raw.bytes(), Span::default()).unwrap_err();
        assert!(matches!(error.code, "E2007" | "E1017"), "{}", error.code);
        let mut raw = valid();
        raw.count = MAX_SOURCES as u32 + 2;
        rejected(&raw.bytes(), DiagnosticKind::TzlibTooLarge);
        let mut raw = valid();
        raw.count = u32::MAX;
        rejected(&raw.bytes(), DiagnosticKind::TzlibTooLarge);

        // Every file starts where the last one ended and stays inside the payload; the sums
        // are checked, so no offset or length wraps or indexes past the end.
        let end = (POINT.len() + GEOMETRY.len()) as u64;
        for (index, offset, length) in [
            (0, 1, POINT.len() as u64),
            (1, 0, GEOMETRY.len() as u64),
            (1, POINT.len() as u64 + 1, GEOMETRY.len() as u64 - 1),
            (1, POINT.len() as u64, GEOMETRY.len() as u64 + 1),
            (1, POINT.len() as u64, GEOMETRY.len() as u64 - 1),
            (0, 0, end + 1),
            (0, 0, u64::MAX),
            (0, u64::MAX, 1),
            (1, POINT.len() as u64, u64::MAX),
            (1, u64::MAX, u64::MAX),
        ] {
            let mut raw = valid();
            raw.entries[index].1 = offset;
            raw.entries[index].2 = length;
            rejected(&raw.bytes(), DiagnosticKind::TzlibInvalid);
        }
        let mut raw = valid();
        raw.payload.push(b'\n');
        let message = rejected(&raw.bytes(), DiagnosticKind::TzlibInvalid);
        assert!(message.contains("bytes follow the last file"), "{message}");

        // Paths and files are UTF-8, and a path has 1 to 1024 bytes.
        let mut raw = valid();
        raw.entries[0].0 = b"Poi\xffnt.tz".to_vec();
        rejected(&raw.bytes(), DiagnosticKind::TzlibInvalid);
        let mut raw = valid();
        raw.payload[0] = 0xff;
        let message = rejected(&raw.bytes(), DiagnosticKind::TzlibInvalid);
        assert!(message.contains("'Point.tz' is not UTF-8"), "{message}");
        let mut raw = valid();
        raw.entries[0].0 = Vec::new();
        rejected(&raw.bytes(), DiagnosticKind::TzlibInvalid);
        let mut raw = valid();
        raw.entries[0].0 = vec![b'A'; MAX_PATH_BYTES + 1];
        rejected(&raw.bytes(), DiagnosticKind::TzlibTooLarge);
    }

    #[test]
    fn paths_that_are_no_module_and_merging_names_are_refused_both_ways() {
        let invalid = DiagnosticKind::TzlibInvalid;
        for path in [
            // Paths that leave the package or are no source.
            "../Point.tz",
            "Shapes/../Point.tz",
            "/Point.tz",
            "Shapes//Point.tz",
            "Shapes/",
            "Shapes\\Point.tz",
            "C:Point.tz",
            ".hidden/Point.tz",
            "Shapes/.Point.tz",
            "./Point.tz",
            "Point.md",
            "Point",
            "Point.TZ",
            "Tsuzuri.lock",
            "Shapes/Tsuzuri.toml",
            "Point\n.tz",
            // Sources that the loader would refuse: a module path is made of identifiers, and
            // the name of the file starts with an uppercase ASCII letter.
            "A*B.tz",
            "A B.tz",
            "A.B.tz",
            "Dir./Two.tz",
            "Dir /Two.tz",
            "~/Two.tz",
            "$HOME/Two.tz",
            "-o/Two.tz",
            "match/Two.tz",
            "_/Two.tz",
            "_.tz",
            "1.tz",
            "two.tz",
            "\u{c9}.tz",
        ] {
            refuses(
                &[(path, POINT), ("Tsuzuri.toml", GEOMETRY)],
                invalid,
                "is not the path of a .tz, .tt, or .tc module",
            );
        }
        // Lowercase directories and underscores are module names.
        Archive::encode(&files(&[
            ("Tsuzuri.toml", GEOMETRY),
            ("shapes/flat_2d/Point_2.tz", POINT),
            (
                "_private/P.tt",
                "class Sized<'a> {\n    def size :: ref 'a -> i64\n}\n",
            ),
        ]))
        .unwrap();
        refuses(
            &[("Tsuzuri.toml", GEOMETRY)],
            invalid,
            "at least one .tz, .tt, or .tc source",
        );
        refuses(
            &[("Point.tz", POINT)],
            invalid,
            "holds Tsuzuri.toml and at least one",
        );
        refuses(
            &[("Point.tz", POINT), ("TSUZURI.TOML", GEOMETRY)],
            invalid,
            "holds Tsuzuri.toml and at least one",
        );
        // Names that a case-insensitive file system merges, as files or as directories.
        refuses(
            &[
                ("POINT.tz", POINT),
                ("Point.tz", POINT),
                ("Tsuzuri.toml", GEOMETRY),
            ],
            invalid,
            "'POINT.tz' and 'Point.tz' differ only in case",
        );
        refuses(
            &[
                ("Shapes/Area.tz", POINT),
                ("Tsuzuri.toml", GEOMETRY),
                ("shapes/Point.tz", POINT),
            ],
            invalid,
            "'Shapes' and 'shapes' differ only in case",
        );
        refuses(
            &[
                ("Point.tz", POINT),
                ("Tsuzuri.toml", "[package]\nname = 1\n"),
            ],
            invalid,
            "Tsuzuri.toml is not a valid manifest",
        );
        // A dependency path that Windows and the other hosts would read differently.
        for path in ["vendor\\\\b.tzlib", "\\\\b.tzlib", "C:b.tzlib"] {
            let manifest = format!("{GEOMETRY}\n[dependencies]\nb = {{ path = \"{path}\" }}\n");
            let entries = [("Point.tz", POINT), ("Tsuzuri.toml", manifest.as_str())];
            // The manifest parser of this host may refuse the path first (Windows).
            let message = rejected(&Raw::of(&entries).bytes(), invalid);
            assert!(
                message.contains("the path of dependency 'b' in Tsuzuri.toml has '\\' or ':'")
                    || message.contains("Tsuzuri.toml is not a valid manifest"),
                "{message}"
            );
            assert_eq!(
                Archive::encode(&files(&entries)).unwrap_err().kind_of(),
                Some(invalid)
            );
        }
        let manifest =
            format!("{GEOMETRY}\n[dependencies]\nb = {{ path = \"vendor/b-1.0.0.tzlib\" }}\n");
        Archive::encode(&files(&[("Point.tz", POINT), ("Tsuzuri.toml", &manifest)])).unwrap();
    }

    /// E31: each part of a `[sources]` entry is spelled as the archive's paths are and names a
    /// directory, as the store requires of the package that `fetch` writes out
    /// (`validate_sources_directories`), so no `.tzlib` loads that the store then refuses.
    #[test]
    fn sources_entries_are_checked_part_by_part() {
        let invalid = DiagnosticKind::TzlibInvalid;
        let manifest = |entry: &str| format!("{GEOMETRY}\n[sources]\nmacos = [\"{entry}\"]\n");
        refuses(
            &[
                ("Tsuzuri.toml", &manifest("Mac/OS")),
                ("mac/Other.tz", POINT),
            ],
            invalid,
            "[sources] macos of Tsuzuri.toml lists 'Mac/OS', but the directory is 'mac'",
        );
        refuses(
            &[("Mac.tz", POINT), ("Tsuzuri.toml", &manifest("Mac.tz"))],
            invalid,
            "[sources] macos of Tsuzuri.toml lists 'Mac.tz', but 'Mac.tz' is a file",
        );
        // Parts spelled as the paths are, and a directory that the archive does not hold.
        let mac = manifest("Mac/OS");
        Archive::encode(&files(&[
            ("Mac/OS/Window.tz", POINT),
            ("Tsuzuri.toml", &mac),
        ]))
        .unwrap();
        Archive::encode(&files(&[("Point.tz", POINT), ("Tsuzuri.toml", &mac)])).unwrap();
    }

    #[test]
    fn limits_are_e1017() {
        let too_large = DiagnosticKind::TzlibTooLarge;
        assert_eq!(too_large.code(), "E1017");
        let limit = |entries: &BTreeMap<String, String>, detail: &str| {
            let error = Archive::encode(entries).expect_err(detail);
            assert_eq!(error.kind_of(), Some(too_large), "{}", error.message);
            assert!(error.message.contains(detail), "{}", error.message);
        };
        let with = |path: &str, text: String| {
            BTreeMap::from([
                ("Tsuzuri.toml".to_owned(), GEOMETRY.to_owned()),
                (path.to_owned(), text),
            ])
        };
        // A source and a manifest at their limits are accepted, and one byte more is not.
        Archive::encode(&with("Point.tz", " ".repeat(MAX_SOURCE_BYTES))).unwrap();
        limit(
            &with("Point.tz", " ".repeat(MAX_SOURCE_BYTES + 1)),
            "source limit",
        );
        let manifest = |length: usize| {
            BTreeMap::from([
                (
                    "Tsuzuri.toml".to_owned(),
                    format!("{GEOMETRY}{}", "\n".repeat(length - GEOMETRY.len())),
                ),
                ("Point.tz".to_owned(), POINT.to_owned()),
            ])
        };
        Archive::encode(&manifest(MAX_PACKAGE_FILE_BYTES)).unwrap();
        limit(
            &manifest(MAX_PACKAGE_FILE_BYTES + 1),
            "Tsuzuri.toml exceeds",
        );
        let sources = |count: usize| {
            let mut entries = with("Point.tz", POINT.to_owned());
            for index in 1..count {
                entries.insert(format!("M{index}.tz"), String::new());
            }
            entries
        };
        Archive::encode(&sources(MAX_SOURCES)).unwrap();
        limit(&sources(MAX_SOURCES + 1), "at most 4096 sources");
        // 16 path segments as module discovery allows, and paths of at most 1024 bytes.
        let nested = |segments: usize| format!("{}Point.tz", "D/".repeat(segments - 1));
        Archive::encode(&with(&nested(MAX_PATH_SEGMENTS), POINT.to_owned())).unwrap();
        limit(
            &with(&nested(MAX_PATH_SEGMENTS + 1), POINT.to_owned()),
            "more than 16 path segments",
        );
        let long = |bytes: usize| format!("{}/P.tz", "L".repeat(bytes - 5));
        limit(
            &with(
                &format!("{}/{}", "L".repeat(250), long(MAX_PATH_BYTES - 250)),
                POINT.to_owned(),
            ),
            "longer than 1024 bytes",
        );
        // 64 MiB in all: sixteen sources of 4 MiB and the table do not fit.
        let mut heavy = with("Point.tz", POINT.to_owned());
        for index in 0..MAX_ARCHIVE_BYTES / MAX_SOURCE_BYTES {
            heavy.insert(format!("H{index}.tz"), " ".repeat(MAX_SOURCE_BYTES));
        }
        limit(&heavy, "at most 67108864 bytes");
        let error = Archive::decode(&vec![0; MAX_ARCHIVE_BYTES + 1], Span::default()).unwrap_err();
        assert_eq!(error.kind_of(), Some(too_large));
        assert!(
            error.message.contains("at most 67108864 bytes"),
            "{}",
            error.message
        );
    }

    #[test]
    fn extension_is_compared_without_case() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        assert!(has_extension(Path::new("vendor/geometry-core-0.1.0.tzlib")));
        assert!(has_extension(Path::new("Geometry.TZLIB")));
        assert!(!has_extension(Path::new("geometry.tzlib.bak")));
        assert!(!has_extension(Path::new("tzlib")));
        let file = temporary.path.join("geometry.TzLib");
        fs::write(&file, b"").unwrap();
        assert!(is_archive(&file));
        let directory = temporary.path.join("directory.tzlib");
        fs::create_dir(&directory).unwrap();
        assert!(!is_archive(&directory));
        assert!(!is_archive(&temporary.path.join("missing.tzlib")));
    }

    #[test]
    fn the_store_entry_is_written_once_reused_and_repaired() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let store =
            crate::cache::open_package_store(&temporary.path.join("cache"), EXTENSION).unwrap();
        let archive = Archive::decode(
            &Archive::encode(&files(&[
                ("Tsuzuri.toml", GEOMETRY),
                ("Point.tz", POINT),
                ("Shapes/Area.tz", POINT),
            ]))
            .unwrap(),
            Span::default(),
        )
        .unwrap();
        // Processes that unpack the same `.tzlib` at once get the same intact entry.
        let roots: Vec<PathBuf> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| archive.materialize_in_store(&store).unwrap()))
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect()
        });
        let root = store.join("tzlib").join(&archive.content_sha256);
        assert!(roots.iter().all(|found| *found == root));
        assert_eq!(
            fs::read_to_string(root.join("Tsuzuri.toml")).unwrap(),
            GEOMETRY
        );
        assert_eq!(
            fs::read_to_string(root.join("Shapes/Area.tz")).unwrap(),
            POINT
        );
        let entries = |directory: &Path| fs::read_dir(directory).unwrap().count();
        assert_eq!(entries(&store.join("tzlib")), 1);
        // Nothing of the staging directories stays in the store.
        assert_eq!(entries(&store), 1);

        // An intact entry is not written again.
        let before = fs::metadata(root.join("Point.tz"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(archive.materialize_in_store(&store).unwrap(), root);
        assert_eq!(
            fs::metadata(root.join("Point.tz"))
                .unwrap()
                .modified()
                .unwrap(),
            before
        );

        // A changed, extended, or emptied entry is replaced by the verified files.
        fs::write(root.join("Point.tz"), "def value :: i64\nfn value = 7\n").unwrap();
        assert_eq!(archive.materialize_in_store(&store).unwrap(), root);
        assert_eq!(fs::read_to_string(root.join("Point.tz")).unwrap(), POINT);
        fs::write(root.join("Extra.tz"), POINT).unwrap();
        assert_eq!(archive.materialize_in_store(&store).unwrap(), root);
        assert!(!root.join("Extra.tz").exists());
        fs::remove_file(root.join("Tsuzuri.toml")).unwrap();
        assert_eq!(archive.materialize_in_store(&store).unwrap(), root);
        assert_eq!(
            fs::read_to_string(root.join("Tsuzuri.toml")).unwrap(),
            GEOMETRY
        );
        assert_eq!(entries(&store), 1);

        // Files that do not have the content hash once they are written (a file system that
        // does not keep a name as it is) are not installed.
        let other = Archive {
            content_sha256: "0".repeat(64),
            files: archive.files.clone(),
        };
        other.materialize_in_store(&store).unwrap_err();
        assert!(!store.join("tzlib").join(&other.content_sha256).exists());
        assert_eq!(entries(&store.join("tzlib")), 1);
        assert_eq!(entries(&store), 1);
    }
}
