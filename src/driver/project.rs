use super::*;

#[derive(Clone, Debug)]
pub struct Project {
    pub sources: Vec<SourceFile>,
    pub manifests: Vec<SourceFile>,
    pub root: usize,
    /// The package whose manifest is in the root directory, `None` for a project without one.
    pub root_package: Option<crate::package::PackageId>,
    /// The root package's `[wasm]` section.
    pub wasm: crate::package::WasmSettings,
    /// The `[native]` link inputs of the root package and of the dependencies it marks `native = true`,
    /// each resolved against its package root.
    pub native: LinkInputs,
    /// The capabilities that the manifests allow each package (E15); `None` without a root manifest.
    pub capabilities: Option<crate::capabilities::Policy>,
    /// The root package's `[windows]` section (W09).
    pub windows: crate::package::WindowsSettings,
    /// The root package's `[macos]` section (M17).
    pub macos: crate::package::MacosSettings,
    /// Every `.tzlib` file of the packages that were read from one (E28), the files of one
    /// content that the graph names in several places included: `archives` holds one of them for
    /// each package, and no output may replace any of them.
    pub archive_files: Vec<PathBuf>,
    /// The `.tzlib` file of each package that was read from one (E28), by package root. The
    /// sources and the manifest of such a package are the verified content of that file; their
    /// paths are below the root, which is a directory of the package store with the same files
    /// or, when nothing is unpacked, the file itself.
    pub archives: std::collections::BTreeMap<PathBuf, PathBuf>,
    /// What the code of each package may name (E30), by package root: empty without a root
    /// manifest. `SourceInput::scope` of a source is the entry of its package.
    pub packages: std::collections::BTreeMap<PathBuf, crate::package::PackageScope>,
    /// The target that `sources` was selected for (E31): of the directories that the
    /// `[sources]` of each package lists, `sources` has those of this target.
    pub target: TargetProfile,
    /// `target` when it decides what the project's analysis sees, and `None` when the analysis
    /// is the same for every target: the caches of the analysis are kept for each target in the
    /// first case and shared by the targets in the second. The target decides it when the
    /// `[sources]` of some package lists a directory for a target, or when a source may have a
    /// declaration under `@cfg` (E32).
    pub cache_target: Option<TargetProfile>,
    /// The sources that the `[sources]` of their packages select for other targets only (E31),
    /// by relative path. No analysis sees them: `audit` reads their extern declarations, and a
    /// `.tzlib` and the content hash of a package hold them. Their spans count on from the
    /// manifests (`Project::inactive_index`).
    pub inactive: Vec<SourceFile>,
    /// E35: whether `validate_orphan_instance` treats the root package as a dependency package.
    pub orphan_as_dependency: bool,
}

#[derive(Debug)]
pub struct SourceError {
    pub path: PathBuf,
    pub diagnostic: Diagnostic,
}

impl SourceError {
    pub(crate) fn new(path: &Path, diagnostic: Diagnostic) -> Self {
        Self {
            path: path.to_owned(),
            diagnostic,
        }
    }

    /// The text that the diagnostic's span is in, for its line and column: the file at `path`,
    /// read again, when the span covers anything (a manifest, a lockfile, or a source), and
    /// empty for a diagnostic without a position or a file that cannot be read. The file may be
    /// one of a `.tzlib` that is not unpacked (E28).
    pub fn located_text(&self) -> String {
        if self.diagnostic.span.end == 0 {
            return String::new();
        }
        read_source_text(&self.path)
            .ok()
            .or_else(|| crate::tzlib::member_text(&self.path))
            .unwrap_or_default()
    }
}

/// Minimum uncached source files in one package root before spawning I/O workers (PB19 D1).
const MIN_PARALLEL_SOURCE_FILES: usize = 16;
/// Maximum concurrent file-reading workers during `Project::load` (PB19 D1).
const MAX_SOURCE_LOAD_WORKERS: usize = 8;

impl SourceFile {
    pub(in crate::driver) fn read_uncached(
        path: &Path,
        edition: Edition,
        remember: bool,
    ) -> Result<(Self, Option<(fs::Metadata, std::time::SystemTime)>), SourceError> {
        if source_kind(path).is_none() {
            return Err(SourceError::new(
                path,
                driver_error_of(
                    DiagnosticKind::InputExtensionInvalid,
                    "input files must use '.tz' (code), '.tt' (type classes), or '.tc' (computation builder); rename old '.tzr' code files to '.tz'",
                ),
            ));
        }
        let (text, stamped) =
            read_source_uncached(path, remember).map_err(|error| SourceError::new(path, error))?;
        let source = Self::from_loaded_text(path, edition, text)?;
        Ok((source, stamped))
    }

    fn from_loaded_text(path: &Path, edition: Edition, text: String) -> Result<Self, SourceError> {
        let name = path.file_stem().and_then(OsStr::to_str).ok_or_else(|| {
            SourceError::new(
                path,
                driver_error_of(
                    DiagnosticKind::InvalidModuleFilename,
                    "the module filename must be an ASCII identifier",
                ),
            )
        })?;
        Ok(Self {
            path: path.to_owned(),
            relative_path: path.file_name().map(PathBuf::from).unwrap_or_default(),
            name: name.to_owned(),
            text,
            origin: ModuleOrigin::User,
            package: None,
            namespace: String::new(),
            edition,
        })
    }
}

/// The sources of the package at `root` for every target: the files below it that are in no
/// other package of `package_roots`, and that `sources`, the `[sources]` of its manifest (E31),
/// does not leave out. Nothing is read of a directory that the walk does not enter, so a
/// symbolic link and the limits count only where the package's sources are.
pub(crate) fn collect_sources(
    root: &Path,
    package_roots: &[PathBuf],
    sources: &crate::package::SourcesSettings,
) -> Result<Vec<PathBuf>, SourceError> {
    // Each directory with its depth and its `/`-separated path from `root`.
    let mut pending = vec![(root.to_owned(), 0, String::new())];
    let mut directories = 0;
    let mut paths = Vec::new();
    while let Some((directory, depth, relative)) = pending.pop() {
        // A directory on the way to a listed one holds no sources itself.
        let holds = relative.is_empty() || sources.holds(&relative);
        directories += 1;
        if directories > 1024 || depth >= 16 {
            return Err(SourceError::new(
                &directory,
                driver_error_of(
                    DiagnosticKind::ModuleDiscoveryLimit,
                    "module discovery exceeds 1024 directories or 16 path segments",
                ),
            ));
        }
        for entry in fs::read_dir(&directory).map_err(|error| {
            SourceError::new(
                &directory,
                io_error("list module directory", &directory, error),
            )
        })? {
            let entry = entry.map_err(|error| {
                SourceError::new(
                    &directory,
                    io_error("list module directory", &directory, error),
                )
            })?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let kind = entry.file_type().map_err(|error| {
                SourceError::new(&path, io_error("inspect module path", &path, error))
            })?;
            let source = holds && source_kind(&path).is_some();
            // The path of the entry as a directory.
            let below = || match relative.as_str() {
                "" => name.to_string(),
                relative => format!("{relative}/{name}"),
            };
            if kind.is_symlink() {
                // A link where the walk would not go is not followed and not looked at, also one
                // that `excludes` lists with the name of a source.
                if sources.excluded(&below()) || (!source && !sources.enters(&below())) {
                    continue;
                }
                let target = fs::metadata(&path);
                if source_kind(&path).is_some()
                    || target.as_ref().is_ok_and(|metadata| metadata.is_dir())
                    || target.is_err()
                {
                    return Err(SourceError::new(
                        &path,
                        driver_error_of(
                            DiagnosticKind::SymlinkNotFollowed,
                            "module discovery does not follow source or directory symbolic links",
                        ),
                    ));
                }
            } else if kind.is_dir() {
                let below = below();
                if !sources.enters(&below) {
                    continue;
                }
                // A knowledge graph's directory (G27) is generated output, never sources.
                let graph = fs::symlink_metadata(path.join(crate::kg::write::MARKER))
                    .is_ok_and(|metadata| metadata.is_file());
                if !package_roots.contains(&path) && !graph {
                    pending.push((path, depth + 1, below));
                }
            } else if source {
                if !kind.is_file() {
                    return Err(SourceError::new(
                        &path,
                        driver_error_of(
                            DiagnosticKind::ModuleSourceNotRegularFile,
                            "module sources must be regular files",
                        ),
                    ));
                }
                paths.push(path);
                if paths.len() > 4096 {
                    return Err(SourceError::new(
                        root,
                        driver_error_of(
                            DiagnosticKind::ModuleDiscoveryLimit,
                            "module discovery exceeds 4096 source files",
                        ),
                    ));
                }
            }
        }
    }
    paths.sort_by_cached_key(|path| path.to_string_lossy().replace('\\', "/"));
    Ok(paths)
}

#[cfg(test)]
thread_local! {
    /// The directories that `validate_sources_directories` listed, which a unit test counts.
    static SOURCES_LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Checks the directories that `sources`, the `[sources]` of the manifest at `root`, lists
/// (E31), whatever the target: each part is spelled as its directory entry is, including case,
/// and names a real directory. A directory of `common` or of a target key must be there. One
/// of `excludes` may be missing, and a symbolic link at its place is left alone: nothing below
/// it is read. `stored` tells a package of the package store, which holds only the sources, so
/// a listed directory without sources is missing there too.
pub(crate) fn validate_sources_directories(
    root: &Path,
    sources: &crate::package::SourcesSettings,
    stored: bool,
) -> Result<(), SourceError> {
    let manifest = root.join("Tsuzuri.toml");
    let error =
        |kind, message: String| Err(SourceError::new(&manifest, driver_error_of(kind, message)));
    // Each directory that the entries pass through is listed once: its names, and the last of
    // them in the listing's order for each ASCII-lowercase form, as a walk over the listing for
    // each part finds them.
    type Listing = (
        BTreeSet<OsString>,
        std::collections::BTreeMap<String, String>,
    );
    let mut listings = std::collections::BTreeMap::<PathBuf, Listing>::new();
    'entries: for (key, entry) in sources.entries() {
        let excluded = key == "excludes";
        let mut directory = root.to_owned();
        for part in entry.split('/') {
            // The names as the directory has them: a file system that ignores case finds
            // `MacOS` under the name `macOS` too.
            if !listings.contains_key(&directory) {
                #[cfg(test)]
                SOURCES_LISTINGS.with(|count| count.set(count.get() + 1));
                let failed = |error| {
                    SourceError::new(
                        &directory,
                        io_error("list sources directory", &directory, error),
                    )
                };
                let (mut names, mut folded) = (BTreeSet::new(), std::collections::BTreeMap::new());
                for name in fs::read_dir(&directory).map_err(failed)? {
                    let name = name.map_err(failed)?.file_name();
                    let lossy = name.to_string_lossy().into_owned();
                    folded.insert(lossy.to_ascii_lowercase(), lossy);
                    names.insert(name);
                }
                listings.insert(directory.clone(), (names, folded));
            }
            let (names, folded) = &listings[&directory];
            let spelled = if names.contains(OsStr::new(part)) {
                Some(None)
            } else {
                folded
                    .get(&part.to_ascii_lowercase())
                    .map(|found| Some(found.clone()))
            };
            match spelled {
                Some(None) => {}
                Some(Some(found)) => {
                    return error(
                        DiagnosticKind::SourceFilenameCaseMismatch,
                        format!(
                            "[sources] {key} lists '{entry}', but the directory entry is '{found}'; write it exactly as it is, including case"
                        ),
                    );
                }
                None if excluded || stored => continue 'entries,
                None => {
                    return error(
                        DiagnosticKind::InvalidSourcePath,
                        format!(
                            "[sources] {key} lists '{entry}', which does not exist; create the directory or remove the entry"
                        ),
                    );
                }
            }
            directory.push(part);
            let metadata = fs::symlink_metadata(&directory).map_err(|error| {
                SourceError::new(
                    &directory,
                    io_error("inspect sources directory", &directory, error),
                )
            })?;
            if metadata.is_symlink() {
                if excluded {
                    continue 'entries;
                }
                return error(
                    DiagnosticKind::SymlinkNotFollowed,
                    format!(
                        "[sources] {key} lists '{entry}', which is or passes through a symbolic link; module discovery does not follow symbolic links"
                    ),
                );
            }
            if !metadata.is_dir() {
                return error(
                    DiagnosticKind::InvalidSourcePath,
                    format!(
                        "[sources] {key} lists '{entry}', which is not a directory; [sources] lists directories"
                    ),
                );
            }
        }
    }
    Ok(())
}

pub(crate) struct LoadedPackage {
    pub(crate) id: crate::package::PackageId,
    pub(crate) manifest: crate::package::Manifest,
    pub(crate) text: String,
    /// The content hash that `Tsuzuri.lock` records for a git, registry, or `.tzlib` url package.
    pub(crate) sha256: Option<String>,
    /// The selected version of a registry package.
    pub(crate) version: Option<crate::package::Version>,
    /// The packages that the manifest's dependencies resolved to: each entry's name and the
    /// dependency's root (E15). An entry that resolved to nothing is not here.
    pub(crate) dependency_roots: Vec<(String, PathBuf)>,
    /// Every `.tzlib` file with the content of `archive` that the graph names (E28). The files
    /// of one content are one package, which the walk reads from one of them; an output may
    /// replace none of them.
    pub(crate) archive_files: Vec<PathBuf>,
    /// The `.tzlib` that the package was read from (E28): the file, and its verified content,
    /// which holds the manifest and the sources whatever the root is.
    pub(crate) archive: Option<(PathBuf, crate::tzlib::Archive)>,
    /// Whether the package is a `.tzlib` that a dependency names by path or by url. The root
    /// package's entry for one stands for the version requirements of its name (E29).
    pub(crate) tzlib: bool,
    /// The first segment of the package's module keys when another loaded package has its
    /// namespace (E30, `package::instance_segment`), and empty otherwise.
    pub(crate) instance: String,
}

impl LoadedPackage {
    /// How diagnostics name a fetched package.
    pub(in crate::driver) fn kind(&self) -> &'static str {
        if self.version.is_some() {
            "registry dependency"
        } else if self.tzlib {
            ".tzlib dependency"
        } else {
            "git dependency"
        }
    }
}

/// A git, registry, or `.tzlib` url dependency of the package graph. `tsuzuri fetch` downloads
/// it; every other command finds it through `Tsuzuri.lock` in the package store.
pub(crate) struct PackageRequest<'a> {
    pub(crate) name: &'a str,
    /// A `Git`, `Registry`, or `Tzlib` source.
    pub(crate) source: &'a crate::package::DependencySource,
    /// The name of the declaring package, and the url that it was fetched from when it is a git
    /// package or a `.tzlib` that a url names.
    pub(crate) parent: &'a str,
    pub(crate) parent_url: Option<&'a str>,
    /// The declaring manifest and the dependency's line in it.
    pub(crate) manifest: &'a Path,
    pub(crate) span: Span,
}

/// Where a git, registry, or `.tzlib` url dependency is: its package root, content hash, and
/// for a registry package the selected version.
pub(crate) struct Resolution {
    pub(crate) root: PathBuf,
    pub(crate) sha256: String,
    pub(crate) version: Option<crate::package::Version>,
}

/// Resolves a git, registry, or `.tzlib` url dependency. `None` leaves the dependency out of the
/// walk; `tsuzuri fetch` does that for registry dependencies until it has selected
/// their versions.
pub(crate) type PackageResolver<'a> =
    dyn FnMut(&PackageRequest<'_>) -> Result<Option<Resolution>, SourceError> + 'a;

/// The default namespace of a root folder without a manifest: a kebab-case
/// folder name in PascalCase as for package names, another valid namespace
/// as written, and otherwise the global namespace. A project without a manifest
/// is read with the latest edition.
pub(in crate::driver) fn folder_namespace(directory: &Path) -> String {
    let name = fs::canonicalize(directory)
        .ok()
        .and_then(|path| path.file_name().and_then(OsStr::to_str).map(str::to_owned))
        .unwrap_or_default();
    let valid = |namespace: &str| crate::package::valid_namespace(namespace);
    crate::package::namespace(&name, Span::default())
        .ok()
        .filter(|namespace| valid(namespace))
        .or_else(|| valid(&name).then(|| name.replace("::", ".")))
        .unwrap_or_default()
}

/// How the graph walk reached a package.
#[derive(Clone)]
pub(in crate::driver) enum Origin {
    /// The root package or a path dependency.
    Local,
    Git {
        url: String,
        sha256: String,
    },
    Registry {
        version: crate::package::Version,
        sha256: String,
    },
    /// A `.tzlib` (E28): a path dependency, or the root package of a command that takes the file
    /// as its input. The package's own `.tzlib` path dependencies are relative to the directory
    /// of `file`. The manifest and the sources are those of `archive`. The root is the
    /// directory of the package store that holds the same files, for the tools that open them,
    /// or `file` when nothing is unpacked.
    Tzlib {
        file: PathBuf,
        archive: crate::tzlib::Archive,
    },
    /// A `.tzlib` that a dependency names by url (E29): its files are in the package store.
    TzlibUrl {
        url: String,
        sha256: String,
    },
}

/// Reads and parses the `Tsuzuri.toml` at `path`, which must be a regular file and not a
/// symbolic link. Returns its text and the manifest.
pub(crate) fn read_manifest(
    path: &Path,
) -> Result<(String, crate::package::Manifest), SourceError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        SourceError::new(path, io_error("inspect package manifest", path, error))
    })?;
    if !metadata.is_file() || metadata.is_symlink() {
        return Err(SourceError::new(
            path,
            driver_error_of(
                DiagnosticKind::ManifestNotRegularFile,
                "package manifests must be regular files, not symbolic links",
            ),
        ));
    }
    let text = read_source_text(path).map_err(|error| SourceError::new(path, error))?;
    let manifest =
        crate::package::parse_manifest(&text, 0).map_err(|error| SourceError::new(path, error))?;
    Ok((text, manifest))
}

/// Walks the package graph of the manifest in `directory`. `resolve` turns each
/// git, registry, or `.tzlib` url dependency into a package root: `tsuzuri fetch` downloads
/// it, and the other commands look it up offline, so both share these rules.
pub(crate) fn load_packages(
    directory: &Path,
    resolve: &mut PackageResolver<'_>,
) -> Result<Vec<LoadedPackage>, SourceError> {
    use crate::package::DependencySource;
    use std::collections::{BTreeMap, BTreeSet};
    // E28: `directory` may be a `.tzlib`, which is then the root package and holds its manifest.
    let archive = crate::tzlib::is_archive(directory);
    let manifest_path = directory.join("Tsuzuri.toml");
    if !archive {
        match fs::symlink_metadata(&manifest_path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(SourceError::new(
                    &manifest_path,
                    io_error("inspect manifest", &manifest_path, error),
                ));
            }
            Ok(_) => {}
        }
    }
    let root = fs::canonicalize(directory).map_err(|error| {
        SourceError::new(
            directory,
            io_error("resolve package root", directory, error),
        )
    })?;
    // E28: the `.tzlib` files of one content are one package, with the root that the walk gave
    // the first of them, whichever file names it and wherever its files are.
    let mut archive_roots = BTreeMap::<String, PathBuf>::new();
    // The first file of each content, whose path dependencies a copy elsewhere must agree with.
    let mut archive_firsts = BTreeMap::<String, PathBuf>::new();
    // The files that the comparison of copies read, by content, for the package of that content
    // that the walk has not loaded yet (`LoadedPackage::archive_files`).
    let mut archive_reads = BTreeMap::<String, Vec<PathBuf>>::new();
    let origin = if archive {
        // A command that only inspects a `.tzlib` unpacks nothing: the file is the root.
        let archive = crate::tzlib::Archive::read(&root, Span::default())
            .map_err(|error| SourceError::new(directory, error))?;
        archive_roots.insert(archive.content_sha256.clone(), root.clone());
        archive_firsts.insert(archive.content_sha256.clone(), root.clone());
        Origin::Tzlib {
            file: root.clone(),
            archive,
        }
    } else {
        Origin::Local
    };
    let root_manifest = root.join("Tsuzuri.toml");
    // Each entry: the package root, the dependency that names it, whether the walk
    // leaves it, and how the walk reached it.
    let mut pending = vec![(root, None::<(String, PathBuf, Span)>, false, origin)];
    let mut active = BTreeSet::new();
    let mut loaded = BTreeMap::<PathBuf, LoadedPackage>::new();
    // E30: the packages of each namespace, by name and version. Two packages of one namespace
    // are told apart by their names and the compatibility series of their versions.
    let mut namespaces = BTreeMap::<String, Vec<(String, Option<crate::package::Version>)>>::new();
    // A package name has one source: paths (several roots may share a name if their
    // namespaces differ), one git url and rev, one `.tzlib` url and content hash, or the
    // registry (one selected version of each compatibility series).
    #[derive(PartialEq)]
    enum Source {
        Path,
        Git(String, String),
        Registry,
        Tzlib(String, String),
    }
    let mut sources = BTreeMap::<String, Source>::new();
    // E29: the `.tzlib` packages that the root package names by path or by url, by name: the
    // package root, its `[package] version`, and the root package's entry. They stand for the
    // version requirements of their name in the graph, each for those of the compatibility
    // series of its version (E30), so a vendored `.tzlib` needs no registry. `required` lists
    // each requirement with the package that states it, and the version and the entry of the
    // `.tzlib` that stands for it.
    let mut provided = BTreeMap::<String, Vec<(PathBuf, String, Span)>>::new();
    let mut required = Vec::<(String, crate::package::Version, String, String, Span)>::new();
    while let Some((root, expected, leaving, origin)) = pending.pop() {
        if leaving {
            active.remove(&root);
            continue;
        }
        let path = root.join("Tsuzuri.toml");
        if active.contains(&root) {
            return Err(SourceError::new(
                &path,
                driver_error_of(
                    DiagnosticKind::CyclicPackageDependency,
                    "cyclic package dependency",
                ),
            ));
        }
        // E28: a `.tzlib` with the content of a package that the walk read from another file is
        // that package; its file is one of the package's files all the same.
        let archive_file = match &origin {
            Origin::Tzlib { file, archive } => Some((file.clone(), archive.content_sha256.clone())),
            _ => None,
        };
        if !loaded.contains_key(&root) {
            if loaded.len() >= 1024 || active.len() >= 128 {
                return Err(SourceError::new(
                    &path,
                    driver_error_of(
                        DiagnosticKind::PackageGraphLimit,
                        "package graph exceeds 1024 packages or depth 128",
                    ),
                ));
            }
            let (text, manifest) = match &origin {
                Origin::Tzlib { archive, .. } => (
                    archive.files["Tsuzuri.toml"].clone(),
                    archive
                        .manifest()
                        .map_err(|error| SourceError::new(&path, error))?,
                ),
                _ => read_manifest(&path)?,
            };
            // Nobody edits the manifest inside a `.tzlib`: what it may not declare is reported
            // where the project names the file, or at the file that is the root package.
            let archive_error = |kind: DiagnosticKind, message: &str| match &expected {
                Some((_, manifest, span)) => {
                    SourceError::new(manifest, Diagnostic::of(kind, message, *span))
                }
                None => SourceError::new(directory, driver_error_of(kind, message)),
            };
            if matches!(origin, Origin::Tzlib { .. } | Origin::TzlibUrl { .. })
                && manifest.native.is_some()
            {
                return Err(archive_error(
                    DiagnosticKind::NativeLinkSettingNotAllowed,
                    crate::tzlib::NATIVE_SETTINGS,
                ));
            }
            if manifest.namespace.split('.').next().is_some_and(|first| {
                first == crate::stdlib::NAMESPACE || crate::stdlib::is_reserved_module(first)
            }) {
                return Err(SourceError::new(
                    &path,
                    Diagnostic::of(
                        DiagnosticKind::ReservedPackageNamespace,
                        "package namespace is reserved by the standard library",
                        manifest.spans.namespace,
                    ),
                ));
            }
            // E30: packages of one namespace are separate packages of the build when their
            // names or the compatibility series of their versions differ.
            let version = crate::package::Version::parse(&manifest.version);
            let sharing = namespaces.entry(manifest.namespace.clone()).or_default();
            if sharing.iter().any(|(name, other)| {
                let series = |version: &Option<crate::package::Version>| {
                    version.map(crate::package::Version::series)
                };
                version.is_none()
                    || other.is_none()
                    || (*name == manifest.name && series(other) == series(&version))
            }) {
                return Err(SourceError::new(
                    &path,
                    Diagnostic::of(
                        DiagnosticKind::AmbiguousPackageRoot,
                        "package name or namespace resolves to multiple roots",
                        manifest.spans.namespace,
                    ),
                ));
            }
            sharing.push((manifest.name.clone(), version));
            if let Origin::Registry { version, .. } = &origin
                && manifest.version != version.to_string()
            {
                return Err(SourceError::new(
                    &path,
                    Diagnostic::of(
                        DiagnosticKind::LockfileVersionMismatch,
                        format!(
                            "registry package '{}' declares version {} but Tsuzuri.lock records {version}; run tsuzuri fetch",
                            manifest.name, manifest.version
                        ),
                        manifest.spans.version,
                    ),
                ));
            }
            // The root package's name is taken by a path, so no fetched package may reuse it.
            if loaded.is_empty() {
                sources.insert(manifest.name.clone(), Source::Path);
            }
            active.insert(root.clone());
            pending.push((root.clone(), None, true, Origin::Local));
            let mut dependencies = Vec::new();
            let mut dependency_roots = Vec::new();
            // E30: a version requirement of the root package for a package that another of its
            // entries gives as a `.tzlib` is read after the other entries, so that the `.tzlib`
            // stands for it whatever the keys of the two entries are.
            let gives = |entry: &crate::package::Dependency, package: &str| {
                entry.package == package
                    && match &entry.source {
                        DependencySource::Path(path) => crate::tzlib::has_extension(path),
                        DependencySource::Tzlib { .. } => true,
                        _ => false,
                    }
            };
            let root_entries = loaded.is_empty();
            let (later, first): (Vec<_>, Vec<_>) =
                manifest.dependencies.iter().partition(|(_, dependency)| {
                    root_entries
                        && matches!(dependency.source, DependencySource::Registry(_))
                        && manifest
                            .dependencies
                            .values()
                            .any(|entry| gives(entry, &dependency.package))
                });
            for (name, dependency) in first.into_iter().chain(later) {
                let source = match &dependency.source {
                    DependencySource::Path(_) => Source::Path,
                    DependencySource::Git { url, rev } => Source::Git(url.clone(), rev.clone()),
                    DependencySource::Registry(_) => Source::Registry,
                    DependencySource::Tzlib { url, sha256 } => {
                        Source::Tzlib(url.clone(), sha256.clone())
                    }
                };
                let error = |kind: DiagnosticKind, message: String| {
                    SourceError::new(&path, Diagnostic::of(kind, message, dependency.span))
                };
                // E30: `package` names the package when the key does not.
                let package = &dependency.package;
                // E29: a version requirement of a name that the root package gives as a `.tzlib`
                // means that package, and what is wrong with it is reported at the root's entry.
                if let DependencySource::Registry(requirement) = &dependency.source
                    && let Some(providers) = provided.get(package)
                {
                    // E30: the `.tzlib` of the requirement's compatibility series stands for it.
                    let Some((provider, version, span)) =
                        providers.iter().find(|(_, version, _)| {
                            crate::package::Version::parse(version)
                                .is_some_and(|version| version.compatible(*requirement))
                        })
                    else {
                        let versions: Vec<&str> = providers
                            .iter()
                            .map(|(_, version, _)| version.as_str())
                            .collect();
                        let provided_text = match versions.as_slice() {
                            [only] => (*only).to_owned(),
                            [first, second] => format!("{first} and {second}"),
                            many => format!(
                                "{}, and {}",
                                many[..many.len() - 1].join(", "),
                                many[many.len() - 1]
                            ),
                        };
                        required.push((
                            package.clone(),
                            *requirement,
                            manifest.name.clone(),
                            provided_text,
                            providers[0].2,
                        ));
                        continue;
                    };
                    required.push((
                        package.clone(),
                        *requirement,
                        manifest.name.clone(),
                        version.clone(),
                        *span,
                    ));
                    // The walk loads the package here when it has not reached the root package's
                    // own entry for it, which is then pending and tells how to read it.
                    let origin = pending
                        .iter()
                        .find(|(root, _, leaving, _)| {
                            root == provider && !leaving && !loaded.contains_key(root)
                        })
                        .map_or(Origin::Local, |(_, _, _, origin)| origin.clone());
                    dependency_roots.push((name.clone(), provider.clone()));
                    dependencies.push((
                        provider.clone(),
                        Some((package.clone(), root_manifest.clone(), *span)),
                        false,
                        origin,
                    ));
                    continue;
                }
                if sources
                    .get(package)
                    .is_some_and(|existing| *existing != source)
                {
                    return Err(error(
                        DiagnosticKind::ConflictingDependencySource,
                        format!(
                            "package '{package}' is required from different sources; a package name has one source: paths, one git url and rev, one .tzlib url and sha256, or registry versions"
                        ),
                    ));
                }
                sources.insert(package.clone(), source);
                let (dependency_root, dependency_origin) = match (&dependency.source, &origin) {
                    (
                        DependencySource::Path(_)
                        | DependencySource::Git { .. }
                        | DependencySource::Tzlib { .. },
                        Origin::Registry { .. },
                    ) => {
                        return Err(error(
                            DiagnosticKind::DependencyKindNotAllowed,
                            "registry packages can depend only on registry packages; use a version requirement".to_owned(),
                        ));
                    }
                    (DependencySource::Path(_), Origin::Git { .. }) => {
                        return Err(error(
                            DiagnosticKind::DependencyKindNotAllowed,
                            "git packages cannot have path dependencies; use a git dependency"
                                .to_owned(),
                        ));
                    }
                    (DependencySource::Path(relative), Origin::Local) => {
                        dependency_directory(&root, relative, &path, dependency.span)?
                    }
                    (DependencySource::Path(relative), Origin::Tzlib { file, .. }) => {
                        // The directory is not where the `.tzlib` goes: a path that does not
                        // name a `.tzlib` is refused before anything is looked up.
                        let directory = file.parent().unwrap_or(file);
                        match crate::tzlib::has_extension(relative)
                            .then(|| {
                                dependency_directory(directory, relative, &path, dependency.span)
                            })
                            .transpose()?
                        {
                            Some(package @ (_, Origin::Tzlib { .. })) => package,
                            _ => {
                                return Err(archive_error(
                                    DiagnosticKind::DependencyKindNotAllowed,
                                    crate::tzlib::DIRECTORY_DEPENDENCY,
                                ));
                            }
                        }
                    }
                    (DependencySource::Git { .. }, Origin::Tzlib { .. }) => {
                        return Err(archive_error(
                            DiagnosticKind::DependencyKindNotAllowed,
                            crate::tzlib::GIT_DEPENDENCY,
                        ));
                    }
                    // E29: no directory holds a `.tzlib` that a url names.
                    (
                        DependencySource::Path(_) | DependencySource::Git { .. },
                        Origin::TzlibUrl { .. },
                    ) => {
                        return Err(archive_error(
                            DiagnosticKind::DependencyKindNotAllowed,
                            crate::tzlib::URL_DEPENDENCIES,
                        ));
                    }
                    (
                        DependencySource::Git { .. }
                        | DependencySource::Registry(_)
                        | DependencySource::Tzlib { .. },
                        _,
                    ) => {
                        let Some(resolution) = resolve(&PackageRequest {
                            name: package,
                            source: &dependency.source,
                            parent: &manifest.name,
                            parent_url: match &origin {
                                Origin::Git { url, .. } | Origin::TzlibUrl { url, .. } => {
                                    Some(url.as_str())
                                }
                                _ => None,
                            },
                            manifest: &path,
                            span: dependency.span,
                        })?
                        else {
                            continue;
                        };
                        let package_root = fs::canonicalize(&resolution.root).map_err(|error| {
                            SourceError::new(
                                &path,
                                io_error("resolve fetched package root", &resolution.root, error),
                            )
                        })?;
                        let dependency_origin = match (&dependency.source, resolution.version) {
                            (DependencySource::Git { url, .. }, _) => Origin::Git {
                                url: url.clone(),
                                sha256: resolution.sha256,
                            },
                            (DependencySource::Tzlib { url, .. }, _) => Origin::TzlibUrl {
                                url: url.clone(),
                                sha256: resolution.sha256,
                            },
                            (_, version) => Origin::Registry {
                                version: version.expect("registry resolutions have a version"),
                                sha256: resolution.sha256,
                            },
                        };
                        (package_root, dependency_origin)
                    }
                };
                let dependency_root = match &dependency_origin {
                    Origin::Tzlib { archive, file } => {
                        // A copy of a content that the walk met elsewhere is the same package
                        // only when its path dependencies name the same packages from there.
                        let first = archive_firsts
                            .entry(archive.content_sha256.clone())
                            .or_insert_with(|| file.clone());
                        let mut read = Vec::new();
                        let named = (path.clone(), dependency.span);
                        let pair = (first.as_path(), file.as_path());
                        let compared =
                            copies_disagree(pair, archive, named, &mut BTreeSet::new(), &mut read)?;
                        if let Some((one, other, key)) = compared {
                            return Err(error(
                                DiagnosticKind::ConflictingDependencySource,
                                format!(
                                    "'{}' and '{}' are copies of one .tzlib whose dependency '{key}' resolves to different packages from their two directories; use one copy, or give both copies the same '{key}'",
                                    one.display(),
                                    other.display()
                                ),
                            ));
                        }
                        // The files that the comparison read are files of their packages, as
                        // the files that the walk reads are.
                        for (read, content) in read {
                            match archive_roots
                                .get(&content)
                                .and_then(|root| loaded.get_mut(root))
                            {
                                Some(package) if !package.archive_files.contains(&read) => {
                                    package.archive_files.push(read);
                                }
                                Some(_) => {}
                                None => archive_reads.entry(content).or_default().push(read),
                            }
                        }
                        archive_roots
                            .entry(archive.content_sha256.clone())
                            .or_insert(dependency_root)
                            .clone()
                    }
                    _ => dependency_root,
                };
                if loaded.is_empty() {
                    // The version of the `.tzlib` tells which requirements it stands for; a
                    // manifest that cannot be read is reported when the walk loads it.
                    let version = match &dependency_origin {
                        Origin::Tzlib { archive, .. } => archive.manifest().ok(),
                        Origin::TzlibUrl { .. } => {
                            read_manifest(&dependency_root.join("Tsuzuri.toml"))
                                .ok()
                                .map(|(_, manifest)| manifest)
                        }
                        _ => None,
                    };
                    if let Some(manifest) = version {
                        provided.entry(package.clone()).or_default().push((
                            dependency_root.clone(),
                            manifest.version,
                            dependency.span,
                        ));
                    }
                }
                dependency_roots.push((name.clone(), dependency_root.clone()));
                dependencies.push((
                    dependency_root,
                    Some((package.clone(), path.clone(), dependency.span)),
                    false,
                    dependency_origin,
                ));
            }
            pending.extend(dependencies.into_iter().rev());
            let (sha256, version, archive, tzlib) = match origin {
                Origin::Local => (None, None, None, false),
                Origin::Git { sha256, .. } => (Some(sha256), None, None, false),
                Origin::Registry { version, sha256 } => (Some(sha256), Some(version), None, false),
                Origin::Tzlib { file, archive } => (None, None, Some((file, archive)), true),
                Origin::TzlibUrl { sha256, .. } => (Some(sha256), None, None, true),
            };
            loaded.insert(
                root.clone(),
                LoadedPackage {
                    id: crate::package::PackageId {
                        name: manifest.name.clone(),
                        root: root.clone(),
                    },
                    manifest,
                    text,
                    sha256,
                    version,
                    dependency_roots,
                    archive_files: Vec::new(),
                    archive,
                    tzlib,
                    instance: String::new(),
                },
            );
        }
        if let Some((file, content)) = archive_file {
            let files = &mut loaded
                .get_mut(&root)
                .expect("the walk loaded the package")
                .archive_files;
            let read = archive_reads.remove(&content).unwrap_or_default();
            for file in std::iter::once(file).chain(read) {
                if !files.contains(&file) {
                    files.push(file);
                }
            }
        }
        if let Some((name, path, span)) = expected
            && loaded[&root].manifest.name != name
        {
            // E30: the entry names the package by `package` when it has one that is not its key.
            let entry = path
                .parent()
                .and_then(|declaring| loaded.get(declaring))
                .and_then(|declaring| {
                    let mut entries = declaring.manifest.dependencies.iter();
                    entries.find(|(key, entry)| entry.span == span && **key != entry.package)
                });
            let message = match entry {
                Some(_) => format!(
                    "package = \"{name}\" must match the dependency package name '{}'",
                    loaded[&root].manifest.name
                ),
                None => "dependency key must match the dependency package name".to_owned(),
            };
            return Err(SourceError::new(
                &path,
                Diagnostic::of(DiagnosticKind::DependencyNameMismatch, message, span),
            ));
        }
    }
    for (name, requirement, by, version, span) in required {
        if !crate::package::Version::parse(&version)
            .is_some_and(|version| version.satisfies(requirement))
        {
            let word = if version.contains(" and ") {
                "versions"
            } else {
                "version"
            };
            return Err(SourceError::new(
                &root_manifest,
                Diagnostic::of(
                    DiagnosticKind::IncompatibleDependencyVersions,
                    format!(
                        "package '{name}' is required at version {requirement} (by {by}) but the root package provides {word} {version}; provide {name} {requirement} or a later compatible version"
                    ),
                    span,
                ),
            ));
        }
    }
    let mut packages: Vec<_> = loaded.into_values().collect();
    // E30: the packages of one namespace follow each other by name and version, which the walk
    // made unique, so the order does not depend on where the packages are.
    let order = |package: &LoadedPackage| {
        (
            package.manifest.namespace.clone(),
            package.manifest.name.clone(),
            crate::package::Version::parse(&package.manifest.version),
        )
    };
    packages.sort_by_cached_key(order);
    // A package that shares its namespace gets the segment that keeps its module keys apart.
    // The root package never does: its keys leave its namespace out, so they are its own.
    for index in 0..packages.len() {
        let namespace = &packages[index].manifest.namespace;
        let shared = (index > 0 && packages[index - 1].manifest.namespace == *namespace)
            || packages
                .get(index + 1)
                .is_some_and(|next| next.manifest.namespace == *namespace);
        if shared && packages[index].id.root.join("Tsuzuri.toml") != root_manifest {
            let version = crate::package::Version::parse(&packages[index].manifest.version)
                .expect("packages of one namespace have versions");
            packages[index].instance =
                crate::package::instance_segment(&packages[index].manifest.name, version);
        }
    }
    // E30: the namespaces under which a package writes its direct dependencies are distinct,
    // and none is the package's own.
    for package in &packages {
        let mut written = BTreeMap::from([(package.manifest.namespace.as_str(), None)]);
        for (name, root) in &package.dependency_roots {
            let entry = &package.manifest.dependencies[name];
            let namespace = entry.namespace.as_deref().unwrap_or_else(|| {
                let dependency = packages
                    .iter()
                    .find(|dependency| dependency.id.root == *root)
                    .expect("the walk loaded every dependency");
                dependency.manifest.namespace.as_str()
            });
            let Some(first) = written.insert(namespace, Some(name.as_str())) else {
                continue;
            };
            let shown = namespace.replace('.', "::");
            let message = match first {
                Some(first) => format!(
                    "direct dependencies '{first}' and '{name}' both use namespace '{shown}'; add namespace = \"...\" to one entry"
                ),
                None => format!(
                    "direct dependency '{name}' uses namespace '{shown}' of the package itself; add namespace = \"...\" to its entry"
                ),
            };
            return Err(SourceError::new(
                &package.id.root.join("Tsuzuri.toml"),
                Diagnostic::of(
                    DiagnosticKind::DuplicateDependencyNamespace,
                    message,
                    entry.span,
                ),
            ));
        }
    }
    Ok(packages)
}

/// The package that a path dependency names and how the walk reads it: a directory, checked
/// component by component so that it never passes through a symbolic link, or a `.tzlib` in
/// such a directory (E28).
pub(in crate::driver) fn dependency_directory(
    root: &Path,
    relative: &Path,
    manifest: &Path,
    span: Span,
) -> Result<(PathBuf, Origin), SourceError> {
    let mut directory = root.to_owned();
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        match component {
            std::path::Component::CurDir => continue,
            std::path::Component::ParentDir => {
                directory.pop();
            }
            std::path::Component::Normal(part) => directory.push(part),
            _ => {
                return Err(SourceError::new(
                    manifest,
                    Diagnostic::of(
                        DiagnosticKind::DependencyPathNotRelative,
                        "dependency paths must be relative",
                        span,
                    ),
                ));
            }
        }
        let metadata = fs::symlink_metadata(&directory).map_err(|error| {
            let mut diagnostic = io_error("inspect dependency directory", &directory, error);
            diagnostic.span = span;
            SourceError::new(manifest, diagnostic)
        })?;
        if components.peek().is_none()
            && metadata.is_file()
            && crate::tzlib::has_extension(&directory)
        {
            return dependency_archive(directory, manifest, span);
        }
        if !metadata.is_dir() || metadata.is_symlink() {
            return Err(SourceError::new(
                manifest,
                Diagnostic::of(
                    DiagnosticKind::SymlinkNotFollowed,
                    "dependency paths must traverse real directories, not symbolic links",
                    span,
                ),
            ));
        }
    }
    Ok((directory, Origin::Local))
}

/// The package of the verified `.tzlib` at `file` (E28). Its root is the directory of the
/// package store that holds its files, for the tools that open them, or without a usable store
/// (and under `--no-cache`) the file itself. The walk and the loader take the manifest and the
/// sources from the verified content either way, so a process that replaces the store entry
/// meanwhile changes nothing that is read.
fn dependency_archive(
    file: PathBuf,
    manifest: &Path,
    span: Span,
) -> Result<(PathBuf, Origin), SourceError> {
    let archive = crate::tzlib::Archive::read(&file, span)
        .map_err(|error| SourceError::new(manifest, error))?;
    let root = crate::tzlib::store()
        .and_then(|store| archive.materialize_in_store(&store).ok())
        .unwrap_or_else(|| file.clone());
    Ok((root, Origin::Tzlib { file, archive }))
}

/// Whether two `.tzlib` files of one content, `first` and `second`, need different packages
/// (E28). The files of one content are one package, which the walk reads from one of them, so
/// each path dependency of the content must name the same package from the directory of either
/// file: the same file, or files of one content whose own path dependencies agree in turn. Each
/// path is resolved as the walk resolves it (`dependency_directory`), so the dependency of the
/// second file, which the walk does not read, meets the checks that the walk would make, and its
/// error is the walk's: at its entry in the second file's manifest, or, for one that names no
/// `.tzlib`, where `named` (the entry that names the second file) is. What is wrong with the
/// dependency of the first file is left to the walk of that file. Every `.tzlib` that this reads
/// goes into `read` with its content hash. Returns the two files and the key of the first
/// dependency that names different packages.
fn copies_disagree(
    (first, second): (&Path, &Path),
    archive: &crate::tzlib::Archive,
    named: (PathBuf, Span),
    seen: &mut std::collections::BTreeSet<(PathBuf, PathBuf)>,
    read: &mut Vec<(PathBuf, String)>,
) -> Result<Option<(PathBuf, PathBuf, String)>, SourceError> {
    if first == second || !seen.insert((first.to_owned(), second.to_owned())) {
        return Ok(None);
    }
    // A manifest that cannot be read is reported where the walk reads the first file.
    let Ok(manifest) = archive.manifest() else {
        return Ok(None);
    };
    for (key, dependency) in &manifest.dependencies {
        let crate::package::DependencySource::Path(relative) = &dependency.source else {
            continue;
        };
        // The walk of the first file refuses a path that names no `.tzlib`.
        if !crate::tzlib::has_extension(relative) {
            continue;
        }
        let resolve = |file: &Path| {
            let directory = file.parent().unwrap_or(file);
            let manifest = file.join("Tsuzuri.toml");
            dependency_directory(directory, relative, &manifest, dependency.span)
        };
        let Ok((
            _,
            Origin::Tzlib {
                file: left,
                archive: one,
            },
        )) = resolve(first)
        else {
            continue;
        };
        let Origin::Tzlib {
            file: right,
            archive: other,
        } = resolve(second)?.1
        else {
            let (manifest, span) = named;
            return Err(SourceError::new(
                &manifest,
                Diagnostic::of(
                    DiagnosticKind::DependencyKindNotAllowed,
                    crate::tzlib::DIRECTORY_DEPENDENCY,
                    span,
                ),
            ));
        };
        read.push((left.clone(), one.content_sha256.clone()));
        read.push((right.clone(), other.content_sha256.clone()));
        if one.content_sha256 != other.content_sha256 {
            return Ok(Some((first.to_owned(), second.to_owned(), key.clone())));
        }
        let named = (second.join("Tsuzuri.toml"), dependency.span);
        if let Some(found) = copies_disagree((&left, &right), &one, named, seen, read)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// The root package's `Tsuzuri.lock`.
pub(crate) struct Lockfile {
    pub(crate) path: PathBuf,
    pub(crate) text: String,
    pub(crate) entries:
        std::collections::BTreeMap<crate::package::LockKey, crate::package::LockEntry>,
}

/// Whether `text` has the word `cfg`: `cfg` with no ASCII letter, digit or `_` just before or after
/// it. Every `@cfg` attribute has it (E32), `@/* a comment */cfg(...)` too; `load_cfg` has not.
fn has_cfg_word(text: &str) -> bool {
    let word = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    let bytes = text.as_bytes();
    text.match_indices("cfg").any(|(start, _)| {
        !(start > 0 && word(&bytes[start - 1])) && !bytes.get(start + 3).is_some_and(word)
    })
}

/// Where the `Tsuzuri.lock` of the project in `directory` is: next to its manifest. The
/// manifest of a `.tzlib` that is the input is inside it, so its lockfile is the one in the
/// directory of the file (E29): that of the package when `--emit tzlib` wrote the file there.
pub(crate) fn lockfile_path(directory: &Path) -> PathBuf {
    if crate::tzlib::is_archive(directory) {
        directory.with_file_name("Tsuzuri.lock")
    } else {
        directory.join("Tsuzuri.lock")
    }
}

/// Reads and validates the `Tsuzuri.lock` of the project in `directory`, if it has a manifest
/// and a lockfile.
pub(crate) fn read_lockfile(directory: &Path) -> Result<Option<Lockfile>, SourceError> {
    if !crate::tzlib::is_archive(directory)
        && fs::symlink_metadata(directory.join("Tsuzuri.toml")).is_err()
    {
        return Ok(None);
    }
    let path = lockfile_path(directory);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(SourceError::new(
                &path,
                io_error("inspect lockfile", &path, error),
            ));
        }
    };
    if !metadata.is_file() || metadata.is_symlink() {
        return Err(SourceError::new(
            &path,
            driver_error_of(
                DiagnosticKind::LockfileNotRegularFile,
                "Tsuzuri.lock must be a regular file, not a symbolic link or directory",
            ),
        ));
    }
    if metadata.len() > crate::package::MAX_PACKAGE_FILE_BYTES as u64 {
        return Err(SourceError::new(
            &path,
            driver_error_of(
                DiagnosticKind::LockfileTooLarge,
                "Tsuzuri.lock exceeds 1 MiB",
            ),
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .and_then(|file| {
            file.take(crate::package::MAX_PACKAGE_FILE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|error| SourceError::new(&path, io_error("read lockfile", &path, error)))?;
    let text = String::from_utf8(bytes).map_err(|_| {
        SourceError::new(
            &path,
            driver_error_of(DiagnosticKind::InvalidLockfile,
                "Tsuzuri.lock is not a valid lockfile (it is not UTF-8); restore it from version control or delete it and run tsuzuri fetch",
            ),
        )
    })?;
    let entries =
        crate::package::parse_lock(&text, 0).map_err(|error| SourceError::new(&path, error))?;
    Ok(Some(Lockfile {
        path,
        text,
        entries,
    }))
}

fn lockfile_missing_message(input: &Path, request: &PackageRequest<'_>) -> String {
    use crate::package::DependencySource;
    let mut has_git = false;
    let mut has_registry = false;
    let mut has_tzlib = false;
    let mut note = |source: &DependencySource| match source {
        DependencySource::Git { .. } => has_git = true,
        DependencySource::Registry(_) => has_registry = true,
        DependencySource::Tzlib { .. } => has_tzlib = true,
        DependencySource::Path(_) => {}
    };
    note(request.source);
    let text = read_source_text(request.manifest)
        .or_else(|error| crate::tzlib::member_text(request.manifest).ok_or(error));
    if let Ok(text) = text
        && let Ok(manifest) = crate::package::parse_manifest(&text, 0)
    {
        for dependency in manifest.dependencies.values() {
            note(&dependency.source);
        }
    }
    let archive_input = crate::tzlib::is_archive(input);
    if !archive_input && has_git && !has_registry && !has_tzlib {
        return "Tsuzuri.lock is missing; run tsuzuri fetch to download git dependencies and record them".to_owned();
    }
    let mut kinds = Vec::new();
    if has_git {
        kinds.push("git");
    }
    if has_registry {
        kinds.push("registry");
    }
    if has_tzlib {
        kinds.push(".tzlib url");
    }
    let joined = match kinds.as_slice() {
        [] => "git".to_owned(),
        [only] => (*only).to_owned(),
        [first, second] => format!("{first} and {second}"),
        [first, second, third] => format!("{first}, {second}, and {third}"),
        _ => kinds.join(", "),
    };
    if archive_input {
        format!(
            "Tsuzuri.lock is missing; run tsuzuri fetch {} to download the {joined} dependencies and record them",
            input.display()
        )
    } else {
        format!(
            "Tsuzuri.lock is missing; run tsuzuri fetch to download the {joined} dependencies and record them"
        )
    }
}

/// Finds a git, registry, or `.tzlib` url dependency in `Tsuzuri.lock` and the package
/// store without running a program or touching the network.
pub(in crate::driver) fn offline_package(
    input: &Path,
    lock: Option<&Lockfile>,
    request: &PackageRequest<'_>,
) -> Result<Option<Resolution>, SourceError> {
    use crate::package::{DependencySource, IndexEntrySource};
    let error = |kind: DiagnosticKind, message: String| {
        SourceError::new(
            request.manifest,
            Diagnostic::of(kind, message, request.span),
        )
    };
    let lock = lock.ok_or_else(|| {
        error(
            DiagnosticKind::LockfileMissing,
            lockfile_missing_message(input, request),
        )
    })?;
    // E30: a registry package is locked once for each compatibility series of its versions.
    let key = |series| (request.name.to_owned(), series);
    let (entry, kind) = match request.source {
        DependencySource::Git { url, rev } => (
            lock.entries
                .get(&key(None))
                .filter(|entry| {
                    matches!(&entry.source, IndexEntrySource::Git { git, rev: locked } if git == url && locked == rev)
                        && entry.version.is_none()
                })
                .ok_or_else(|| {
                    error(DiagnosticKind::LockfileEntryMissing, format!(
                        "Tsuzuri.lock does not record git dependency '{}' at this url and rev; run tsuzuri fetch",
                        request.name
                    ))
                })?,
            "git dependency",
        ),
        DependencySource::Tzlib { url, sha256 } => (
            lock.entries
                .get(&key(None))
                .filter(|entry| {
                    matches!(&entry.source, IndexEntrySource::Tzlib { url: locked } if locked == url)
                        && entry.sha256 == *sha256
                        && entry.version.is_none()
                })
                .ok_or_else(|| {
                    error(DiagnosticKind::LockfileEntryMissing, format!(
                        "Tsuzuri.lock does not record .tzlib dependency '{}' at this url and sha256; run tsuzuri fetch",
                        request.name
                    ))
                })?,
            ".tzlib dependency",
        ),
        DependencySource::Registry(requirement) => (
            lock.entries
                .get(&key(Some(requirement.series())))
                .filter(|entry| {
                    entry
                        .version
                        .is_some_and(|version| version.satisfies(*requirement))
                })
                .ok_or_else(|| {
                    error(DiagnosticKind::LockfileEntryMissing, format!(
                        "Tsuzuri.lock does not record a version of '{}' that satisfies {requirement}; run tsuzuri fetch",
                        request.name
                    ))
                })?,
            "registry dependency",
        ),
        DependencySource::Path(_) => unreachable!("the walk resolves path dependencies itself"),
    };
    let store = crate::cache::package_store().ok_or_else(|| {
        error(
            DiagnosticKind::PackageStoreUnavailable,
            "no package store is available; set TSUZURI_CACHE_DIR and run tsuzuri fetch".to_owned(),
        )
    })?;
    // Check for a symbolic link before the walk canonicalizes the root.
    let root = store
        .join(entry.source.store_directory())
        .join(&entry.sha256);
    if !fs::symlink_metadata(&root)
        .is_ok_and(|metadata| metadata.is_dir() && !metadata.is_symlink())
    {
        return Err(error(
            DiagnosticKind::PackageNotDownloaded,
            format!(
                "{kind} '{}' is not downloaded; run tsuzuri fetch",
                request.name
            ),
        ));
    }
    Ok(Some(Resolution {
        root,
        sha256: entry.sha256.clone(),
        version: entry.version,
    }))
}

/// `check --report parallel` reads the sources and shows their paths as the diagnostics do (F15).
impl crate::parallel_report::Sources for Project {
    fn text(&self, span: Span) -> &str {
        &self.source_for_span(span).text
    }

    fn path(&self, span: Span) -> String {
        self.source_for_span(span)
            .path
            .to_string_lossy()
            .into_owned()
    }

    fn user_module(&self, name: &str) -> bool {
        self.sources.iter().any(|source| {
            source.origin == ModuleOrigin::User
                && source
                    .relative_path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    == Some(name)
        })
    }
}

impl Project {
    /// The package at `input` with the open buffers `overlays` in place of their files. Every std
    /// module is loaded, the opt-in ones too (D-40): a caller that has no index of the opt-in
    /// modules still finds them all in `sources`.
    pub fn load_with_overlays(
        input: &Path,
        overlays: &std::collections::BTreeMap<PathBuf, String>,
    ) -> Result<Self, SourceError> {
        Self::load_overlaid_with(
            input,
            overlays,
            true,
            crate::parallel::Parallelism::library(),
        )
    }

    /// `load_with_overlays` for the language server (PB08 O6): only the opt-in std modules that the
    /// sources, the open buffers included, name are loaded (`stdlib::sources_for`), as for `check`.
    /// The language server answers for the others from its index of every std module.
    pub(crate) fn load_for_editor(
        input: &Path,
        overlays: &std::collections::BTreeMap<PathBuf, String>,
    ) -> Result<Self, SourceError> {
        Self::load_overlaid_with(
            input,
            overlays,
            false,
            crate::parallel::Parallelism::command_line(),
        )
    }

    pub(in crate::driver) fn load_overlaid_with(
        input: &Path,
        overlays: &std::collections::BTreeMap<PathBuf, String>,
        all_std: bool,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        let directory = if input.is_dir() {
            input
        } else {
            input
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        let directory = fs::canonicalize(directory).map_err(|error| {
            SourceError::new(
                directory,
                io_error("resolve module directory", directory, error),
            )
        })?;
        let mut normalized = std::collections::BTreeMap::new();
        for (path, text) in overlays {
            if source_kind(path).is_some()
                && let Some(parent) = path
                    .parent()
                    .and_then(|parent| fs::canonicalize(parent).ok())
            {
                if text.len() > MAX_SOURCE_BYTES {
                    return Err(SourceError::new(
                        path,
                        driver_error_of(
                            DiagnosticKind::SourceTooLarge,
                            format!("source exceeds the {MAX_SOURCE_BYTES}-byte limit"),
                        ),
                    ));
                }
                let path = parent.join(path.file_name().ok_or_else(|| {
                    SourceError::new(
                        path,
                        driver_error_of(
                            DiagnosticKind::SourceWithoutFilename,
                            "a source file needs a filename",
                        ),
                    )
                })?);
                if path.strip_prefix(&directory).is_ok_and(|relative| {
                    relative
                        .components()
                        .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
                }) {
                    continue;
                }
                normalized.insert(path, text.clone());
            }
        }
        Self::load_from_root_with(
            &directory,
            None,
            &normalized,
            all_std,
            true,
            parallelism,
            TargetProfile::host(),
        )
    }

    /// The package at `input` with its `Main.tz` replaced by `text`, or added when it has none
    /// (G34): a doc example runs as the entry of its package. Only the opt-in std modules that the
    /// sources name are loaded, as for `run`. `target` is the target of the project that the
    /// example is of (E31).
    pub fn for_doc_example(
        input: &Path,
        text: &str,
        target: TargetProfile,
    ) -> Result<Self, SourceError> {
        let directory = if input.is_dir() {
            input
        } else {
            input
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        let directory = fs::canonicalize(directory).map_err(|error| {
            SourceError::new(
                directory,
                io_error("resolve module directory", directory, error),
            )
        })?;
        let overlays =
            std::collections::BTreeMap::from([(directory.join("Main.tz"), text.to_owned())]);
        Self::load_from_root(&directory, None, &overlays, false, true, target)
    }

    /// Loads the package graph at `directory`. With `all_std` false, it loads only the
    /// opt-in std modules that the user sources name (`stdlib::sources_for`). With
    /// `dependencies` false, git and registry dependencies and `Tsuzuri.lock` are not read, so
    /// the graph lacks those packages: `tsuzuri api-diff` needs only the package's own sources.
    pub(in crate::driver) fn load_from_root(
        directory: &Path,
        selected: Option<&Path>,
        overlays: &std::collections::BTreeMap<PathBuf, String>,
        all_std: bool,
        dependencies: bool,
        target: TargetProfile,
    ) -> Result<Self, SourceError> {
        Self::load_from_root_with(
            directory,
            selected,
            overlays,
            all_std,
            dependencies,
            crate::parallel::Parallelism::library(),
            target,
        )
    }

    /// `target` is the target whose sources the `[sources]` of each package select (E31).
    pub(in crate::driver) fn load_from_root_with(
        directory: &Path,
        selected: Option<&Path>,
        overlays: &std::collections::BTreeMap<PathBuf, String>,
        all_std: bool,
        dependencies: bool,
        parallelism: crate::parallel::Parallelism,
        target: TargetProfile,
    ) -> Result<Self, SourceError> {
        let lock = if dependencies {
            read_lockfile(directory)?
        } else {
            None
        };
        let mut packages = load_packages(directory, &mut |request| {
            if dependencies {
                offline_package(directory, lock.as_ref(), request)
            } else {
                Ok(None)
            }
        })?;
        let canonical;
        let directory = if packages.is_empty() {
            directory
        } else {
            canonical = fs::canonicalize(directory).map_err(|error| {
                SourceError::new(
                    directory,
                    io_error("resolve project root", directory, error),
                )
            })?;
            &canonical
        };
        let mut roots: Vec<_> = packages
            .iter()
            .map(|package| package.id.root.clone())
            .collect();
        if roots.is_empty() {
            roots.push(directory.to_owned());
        }
        let root_namespace = packages
            .iter()
            .find(|package| package.id.root == directory)
            .map_or_else(
                || folder_namespace(directory),
                |package| package.manifest.namespace.clone(),
            );
        // E30: the namespaces under which the root package's manifest names its dependencies.
        let renamed: Vec<&str> = packages
            .iter()
            .find(|package| package.id.root == directory)
            .into_iter()
            .flat_map(|root| root.manifest.dependencies.values())
            .filter_map(|dependency| dependency.namespace.as_deref())
            .collect();
        let mut sources = Vec::new();
        // E31: the sources that `[sources]` selects for other targets only.
        let mut inactive = Vec::new();
        // The sources of each git package by `/`-separated path, for its content hash: whether
        // the source is one of `sources`, and its place there or in `inactive`.
        let mut fetched = std::collections::BTreeMap::<
            &Path,
            std::collections::BTreeMap<String, (bool, usize)>,
        >::new();
        struct PendingSource {
            package_index: Option<usize>,
            is_root: bool,
            relative: PathBuf,
            source: SourceFile,
            hash_key: Option<(usize, String)>,
            active: bool,
        }
        let mut pending_sources: Vec<PendingSource> = Vec::new();
        let remember = crate::resident::caching_enabled();
        let no_sources_section = crate::package::SourcesSettings::default();
        for (root_index, root) in roots.iter().enumerate() {
            let package_index = (!packages.is_empty()).then_some(root_index);
            let package = package_index.map(|index| &packages[index]);
            let listed = package.map_or(&no_sources_section, |package| &package.manifest.sources);
            let edition = Edition::LATEST;
            let mut paths: std::collections::BTreeMap<_, _> =
                match package.and_then(|package| package.archive.as_ref()) {
                    // E28: the sources of a `.tzlib` are its verified content, at paths below the root.
                    Some((_, archive)) => archive
                        .files
                        .iter()
                        .filter(|(path, _)| source_kind(Path::new(path)).is_some())
                        .map(|(path, text)| {
                            let path = path
                                .split('/')
                                .fold(root.clone(), |path, segment| path.join(segment));
                            (path, Some(text))
                        })
                        .collect(),
                    None => {
                        if let Some(package) = package {
                            validate_sources_directories(root, listed, package.sha256.is_some())?;
                        }
                        collect_sources(root, &roots, listed)?
                            .into_iter()
                            .map(|path| (path, None))
                            .collect()
                    }
                };
            for (path, text) in overlays {
                if path.starts_with(root)
                    && !roots.iter().any(|other| {
                        other != root && other.starts_with(root) && path.starts_with(other)
                    })
                {
                    paths.insert(path.clone(), Some(text));
                }
            }
            struct UnreadSource {
                path: PathBuf,
                relative: PathBuf,
                edition: Edition,
                package_index: Option<usize>,
                is_root: bool,
                hash_key: Option<(usize, String)>,
                active: bool,
            }
            enum LoadStep {
                /// The source, its key in the content hash of a fetched package, and whether
                /// `[sources]` selects it for the target.
                Ready(PendingSource),
                Unread(UnreadSource),
                Fail(SourceError),
                LimitExceeded,
            }
            let mut steps = Vec::with_capacity(paths.len());
            let mut unread_positions = Vec::new();
            let mut file_count = 0usize;
            for (path, overlay) in paths {
                let relative = match path.strip_prefix(root) {
                    Ok(relative) => relative,
                    Err(_) => {
                        steps.push(LoadStep::Fail(SourceError::new(
                            &path,
                            driver_error_of(
                                DiagnosticKind::SourceOutsidePackageRoot,
                                "source is outside its package root",
                            ),
                        )));
                        break;
                    }
                };
                if relative
                    .components()
                    .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
                {
                    continue;
                }
                let key = relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                // E31: an open buffer may be a file that `[sources]` leaves out of the package.
                if !listed.includes_all_targets_path(&key) {
                    continue;
                }
                let active = listed.selects(&key, target);
                let hash_key = package_index
                    .filter(|&index| packages[index].sha256.is_some())
                    .map(|index| (index, key));
                let is_root = root == directory;
                if is_root {
                    let module = crate::module_name_from_relative(relative).unwrap_or_default();
                    let below = |namespace: &str| {
                        module
                            .strip_prefix(namespace)
                            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
                    };
                    // E30: the namespace that the root's manifest gives a dependency is one that
                    // the root's code writes for it, as the dependency's own is.
                    if packages.iter().any(|package| {
                        package.id.root != directory && below(&package.manifest.namespace)
                    }) || renamed.iter().any(|namespace| below(namespace))
                    {
                        steps.push(LoadStep::Fail(SourceError::new(
                            &path,
                            driver_error_of(
                                DiagnosticKind::ModuleNamespaceCollision,
                                "root module collides with a dependency namespace",
                            ),
                        )));
                        break;
                    }
                }
                let relative = relative.to_owned();
                if let Some(text) = overlay {
                    steps.push(LoadStep::Ready(PendingSource {
                        package_index,
                        is_root,
                        relative,
                        source: SourceFile {
                            path,
                            relative_path: PathBuf::new(),
                            name: String::new(),
                            text: text.clone(),
                            origin: ModuleOrigin::User,
                            package: None,
                            namespace: String::new(),
                            edition,
                        },
                        hash_key,
                        active,
                    }));
                } else if remember
                    && source_kind(&path).is_some()
                    && let Ok(metadata) = fs::metadata(&path)
                    && metadata.is_file()
                    && let Some(text) = crate::resident::cached_source(&path, &metadata)
                    && let Ok(source) = SourceFile::from_loaded_text(&path, edition, text)
                {
                    steps.push(LoadStep::Ready(PendingSource {
                        package_index,
                        is_root,
                        relative,
                        source,
                        hash_key,
                        active,
                    }));
                } else {
                    unread_positions.push(steps.len());
                    steps.push(LoadStep::Unread(UnreadSource {
                        path,
                        relative,
                        edition,
                        package_index,
                        is_root,
                        hash_key,
                        active,
                    }));
                }
                file_count += 1;
                if pending_sources.len() + file_count > 4096 {
                    steps.push(LoadStep::LimitExceeded);
                    break;
                }
            }
            if !unread_positions.is_empty() {
                let workers = if unread_positions.len() < MIN_PARALLEL_SOURCE_FILES {
                    1
                } else {
                    parallelism
                        .workers(unread_positions.len(), 4)
                        .min(MAX_SOURCE_LOAD_WORKERS)
                };
                let unread_paths: Vec<(&Path, Edition)> = unread_positions
                    .iter()
                    .map(|&pos| match &steps[pos] {
                        LoadStep::Unread(item) => (item.path.as_path(), item.edition),
                        _ => unreachable!("unread_positions indexes LoadStep::Unread"),
                    })
                    .collect();
                let mut loaded_results: Vec<Option<SourceFile>> =
                    (0..unread_positions.len()).map(|_| None).collect();
                let mut first_error = None;
                crate::parallel::ordered_for_each(
                    unread_positions.len(),
                    workers,
                    4,
                    None,
                    |index| {
                        let (path, edition) = unread_paths[index];
                        SourceFile::read_uncached(path, edition, remember)
                    },
                    |index, item| match item.get() {
                        Ok((source, stamped)) => {
                            if let Some((metadata, started)) = &stamped {
                                crate::resident::remember_source(
                                    &source.path,
                                    metadata,
                                    *started,
                                    &source.text,
                                );
                            }
                            loaded_results[index] = Some(source);
                            std::ops::ControlFlow::Continue(())
                        }
                        Err(error) => {
                            first_error = Some(error);
                            std::ops::ControlFlow::Break(())
                        }
                    },
                );
                if let Some(error) = first_error {
                    return Err(error);
                }
                for (index, pos) in unread_positions.into_iter().enumerate() {
                    let source = loaded_results[index]
                        .take()
                        .expect("every unread source succeeded");
                    let LoadStep::Unread(unread) =
                        std::mem::replace(&mut steps[pos], LoadStep::LimitExceeded)
                    else {
                        unreachable!("unread_positions indexes LoadStep::Unread");
                    };
                    steps[pos] = LoadStep::Ready(PendingSource {
                        package_index: unread.package_index,
                        is_root: unread.is_root,
                        relative: unread.relative,
                        source,
                        hash_key: unread.hash_key,
                        active: unread.active,
                    });
                }
            }
            for step in steps {
                match step {
                    LoadStep::Ready(item) => pending_sources.push(item),
                    LoadStep::Fail(error) => return Err(error),
                    LoadStep::LimitExceeded => {
                        return Err(SourceError::new(
                            directory,
                            driver_error_of(
                                DiagnosticKind::PackageGraphLimit,
                                "package graph exceeds 4096 source files",
                            ),
                        ));
                    }
                    LoadStep::Unread(_) => unreachable!("all Unread steps resolved above"),
                }
            }
        }
        // E33: in a multi-package graph, inspect every source's leading `namespace` header
        // (including targets left inactive by `[sources]`) before finalizing keys and scopes so
        // packages whose source `namespace` declarations create the same module full path are
        // separated by `instance_segment` just like manifest-namespace collisions (E30).
        if packages.len() > 1 {
            let mut owners: std::collections::BTreeMap<(bool, String), Vec<usize>> =
                std::collections::BTreeMap::new();
            for item in &pending_sources {
                let Some(package_index) = item.package_index else {
                    continue;
                };
                let unsegmented = if item.is_root {
                    item.relative.clone()
                } else {
                    packages[package_index]
                        .manifest
                        .namespace
                        .split('.')
                        .collect::<PathBuf>()
                        .join(&item.relative)
                };
                let rel_str = unsegmented.to_string_lossy();
                let declared = crate::declared_namespace(&item.source.text, item.source.edition);
                let namespace = if item.is_root {
                    root_namespace.as_str()
                } else {
                    ""
                };
                let Ok((key, resolved_ns)) =
                    crate::module_identity(&rel_str, declared.as_ref(), namespace, "")
                else {
                    continue;
                };
                let stem = key.rsplit_once('.').map_or(key.as_str(), |(_, stem)| stem);
                let full = if resolved_ns.is_empty() {
                    key.clone()
                } else {
                    format!("{resolved_ns}.{stem}")
                };
                for entry in [(false, key), (true, full)] {
                    let list = owners.entry(entry).or_default();
                    if !list.contains(&package_index) {
                        list.push(package_index);
                    }
                }
            }
            for list in owners.values() {
                if list.len() < 2 {
                    continue;
                }
                for (left_pos, &left) in list.iter().enumerate() {
                    let left_version =
                        crate::package::Version::parse(&packages[left].manifest.version);
                    for &right in &list[left_pos + 1..] {
                        let right_version =
                            crate::package::Version::parse(&packages[right].manifest.version);
                        let same_series = packages[left].manifest.name
                            == packages[right].manifest.name
                            && left_version.map(crate::package::Version::series)
                                == right_version.map(crate::package::Version::series);
                        if left_version.is_none() || right_version.is_none() || same_series {
                            let reported = if packages[right].id.root != directory {
                                &packages[right]
                            } else {
                                &packages[left]
                            };
                            return Err(SourceError::new(
                                &reported.id.root.join("Tsuzuri.toml"),
                                Diagnostic::of(
                                    DiagnosticKind::AmbiguousPackageRoot,
                                    "package name or namespace resolves to multiple roots",
                                    reported.manifest.spans.namespace,
                                ),
                            ));
                        }
                    }
                }
                for &package_index in list {
                    if packages[package_index].id.root != directory
                        && packages[package_index].instance.is_empty()
                    {
                        let version = crate::package::Version::parse(
                            &packages[package_index].manifest.version,
                        )
                        .expect("packages colliding on a module key have versions");
                        packages[package_index].instance = crate::package::instance_segment(
                            &packages[package_index].manifest.name,
                            version,
                        );
                    }
                }
            }
        }
        for mut item in pending_sources {
            let relative_path = if item.is_root {
                item.relative
            } else {
                // E30 / E33: packages whose namespaces or module keys collide keep their sources
                // apart by the instance segment that starts their module keys.
                let package = &packages[item.package_index.unwrap()];
                Some(package.instance.as_str())
                    .filter(|instance| !instance.is_empty())
                    .into_iter()
                    .chain(package.manifest.namespace.split('.'))
                    .collect::<PathBuf>()
                    .join(item.relative)
            };
            let name = match crate::module_name_from_relative(&relative_path) {
                Ok(name) => name,
                Err(error) => return Err(SourceError::new(&item.source.path, error)),
            };
            item.source.relative_path = relative_path;
            item.source.name = name;
            item.source.package = item.package_index.map(|index| packages[index].id.clone());
            item.source.namespace = if item.is_root {
                root_namespace.clone()
            } else {
                String::new()
            };
            let loaded = if item.active {
                &mut sources
            } else {
                &mut inactive
            };
            if let Some((package_index, key)) = item.hash_key {
                fetched
                    .entry(packages[package_index].id.root.as_path())
                    .or_default()
                    .insert(key, (item.active, loaded.len()));
            }
            loaded.push(item.source);
        }
        // A git package must still have the content that `Tsuzuri.lock` records.
        for package in &packages {
            let Some(sha256) = &package.sha256 else {
                continue;
            };
            let mut files: std::collections::BTreeMap<String, &[u8]> = fetched
                .get(package.id.root.as_path())
                .into_iter()
                .flatten()
                .map(|(path, (active, index))| {
                    let loaded = if *active { &sources } else { &inactive };
                    (path.clone(), loaded[*index].text.as_bytes())
                })
                .collect();
            files.insert("Tsuzuri.toml".to_owned(), package.text.as_bytes());
            if crate::package::content_sha256(&files) != *sha256 {
                let lock = lock
                    .as_ref()
                    .map_or_else(|| directory.join("Tsuzuri.lock"), |lock| lock.path.clone());
                return Err(SourceError::new(
                    &lock,
                    driver_error_of(
                        DiagnosticKind::LockfileChecksumMismatch,
                        format!(
                            "{} '{}' does not match its sha256 in Tsuzuri.lock; run tsuzuri fetch to restore it",
                            package.kind(),
                            package.manifest.name
                        ),
                    ),
                ));
            }
        }
        for loaded in [&mut sources, &mut inactive] {
            loaded.sort_by_cached_key(|source| {
                source.relative_path.to_string_lossy().replace('\\', "/")
            });
        }
        let root = if let Some(selected) = selected {
            sources.iter().position(|source| source.relative_path == selected).ok_or_else(|| SourceError::new(&directory.join(selected), driver_error_of(DiagnosticKind::SourceFilenameCaseMismatch, "source filename must match its directory entry exactly, including case")))?
        } else {
            sources
                .iter()
                .position(|source| source.name == "Main")
                .unwrap_or(0)
        };
        let std_sources = if all_std {
            crate::stdlib::SOURCES.to_vec()
        } else {
            crate::stdlib::sources_for(sources.iter().map(|source| source.text.as_str()))
        };
        sources.extend(std_sources.iter().map(|(path, text)| {
            SourceFile {
                path: PathBuf::from(path),
                relative_path: PathBuf::from(path),
                name: crate::stdlib::module_name(path)
                    .expect("embedded std paths are flat")
                    .to_owned(),
                text: (*text).to_owned(),
                origin: ModuleOrigin::Std,
                package: None,
                namespace: String::new(),
                edition: Edition::LATEST,
            }
        }));
        let wasm = packages
            .iter()
            .find(|package| package.id.root == directory)
            .map_or_else(Default::default, |package| package.manifest.wasm);
        // A dependency links host code only where the root package names it with `native = true`.
        let trusted: BTreeSet<PathBuf> = packages
            .iter()
            .find(|package| package.id.root == directory)
            .into_iter()
            .flat_map(|root| root.manifest.dependencies.values())
            .filter(|dependency| dependency.native)
            .filter_map(|dependency| match &dependency.source {
                crate::package::DependencySource::Path(path) => {
                    fs::canonicalize(directory.join(path)).ok()
                }
                crate::package::DependencySource::Git { .. }
                | crate::package::DependencySource::Registry(_)
                | crate::package::DependencySource::Tzlib { .. } => None,
            })
            .collect();
        let mut native = LinkInputs::default();
        // The root's inputs come first, then each trusted dependency's in package order.
        let mut ordered: Vec<_> = packages.iter().collect();
        ordered.sort_by_key(|package| package.id.root != directory);
        for package in &ordered {
            if package.id.root != directory {
                for dependency in package.manifest.dependencies.values() {
                    if dependency.trusted {
                        return Err(SourceError::new(
                            &package.id.root.join("Tsuzuri.toml"),
                            Diagnostic::of(
                                DiagnosticKind::DependencyTrustedNotRoot,
                                "only the root package may mark a dependency with trusted = true",
                                dependency.span,
                            ),
                        ));
                    }
                }
            }
        }
        for package in ordered {
            let Some((inputs, span)) = &package.manifest.native else {
                continue;
            };
            if package.sha256.is_some() {
                return Err(SourceError::new(
                    &package.id.root.join("Tsuzuri.toml"),
                    Diagnostic::of(
                        DiagnosticKind::NativeLinkSettingNotAllowed,
                        "git and registry packages cannot declare [native] link settings; move them to the application manifest",
                        *span,
                    ),
                ));
            }
            if package.id.root != directory && !trusted.contains(&package.id.root) {
                return Err(SourceError::new(
                    &package.id.root.join("Tsuzuri.toml"),
                    Diagnostic::of(
                        DiagnosticKind::NativeLinkSettingNotAllowed,
                        "only the root package and dependencies it marks with native = true may declare [native] link settings; move them to the application manifest or mark the dependency",
                        *span,
                    ),
                ));
            }
            // The canonical root is verbatim (`\\?\`) on Windows; the linker should see `C:\...`.
            let base = crate::cache::real_path(&package.id.root)
                .unwrap_or_else(|_| package.id.root.clone());
            let resolve = |paths: &[PathBuf]| -> Vec<PathBuf> {
                paths.iter().map(|path| base.join(path)).collect()
            };
            native = native.followed_by(&LinkInputs {
                paths: resolve(&inputs.paths),
                libraries: inputs.libraries.clone(),
                search: resolve(&inputs.search),
                frameworks: inputs.frameworks.clone(),
                framework_search: resolve(&inputs.framework_search),
                rpaths: inputs.rpaths.clone(),
            });
        }
        let capabilities = crate::capabilities::Policy::build(directory, &packages);
        // E32: a source that may hold `@cfg` (`has_cfg_word`) has declarations that only some
        // targets analyze.
        let cache_target = (packages
            .iter()
            .any(|package| !package.manifest.sources.targets.is_empty())
            || sources
                .iter()
                .any(|source| source.origin == ModuleOrigin::User && has_cfg_word(&source.text)))
        .then_some(target);
        let root_package = packages.iter().find(|package| package.id.root == directory);
        let root_id = root_package.map(|package| package.id.clone());
        let windows = root_package
            .map(|package| package.manifest.windows.clone())
            .unwrap_or_default();
        let macos = root_package
            .map(|package| package.manifest.macos.clone())
            .unwrap_or_default();
        let archive_files = packages
            .iter()
            .flat_map(|package| package.archive_files.iter().cloned())
            .collect();
        let archives = packages
            .iter()
            .filter_map(|package| {
                let (file, _) = package.archive.as_ref()?;
                Some((package.id.root.clone(), file.clone()))
            })
            .collect();
        let scopes = packages
            .iter()
            .enumerate()
            .map(|(index, package)| {
                let dependencies = package
                    .dependency_roots
                    .iter()
                    .filter_map(|(name, root)| {
                        let dependency = packages
                            .iter()
                            .position(|dependency| dependency.id.root == *root)?;
                        let namespace = package.manifest.dependencies[name].namespace.clone();
                        Some((dependency, namespace))
                    })
                    .collect();
                let scope = crate::package::PackageScope {
                    index,
                    namespace: package.manifest.namespace.clone(),
                    instance: package.instance.clone(),
                    dependencies,
                    series: crate::package::Version::parse(&package.manifest.version)
                        .map(crate::package::Version::series),
                };
                (package.id.root.clone(), scope)
            })
            .collect();
        let mut manifests: Vec<_> = packages
            .into_iter()
            .map(|package| SourceFile {
                path: package.id.root.join("Tsuzuri.toml"),
                relative_path: PathBuf::from("Tsuzuri.toml"),
                name: package.manifest.namespace,
                text: package.text,
                origin: ModuleOrigin::User,
                package: Some(package.id),
                namespace: String::new(),
                edition: Edition::LATEST,
            })
            .collect();
        // The lockfile, too, is protected from outputs and keys the build cache.
        if let Some(lock) = lock {
            manifests.push(SourceFile {
                path: lockfile_path(directory),
                relative_path: PathBuf::from("Tsuzuri.lock"),
                name: "Tsuzuri.lock".to_owned(),
                text: lock.text,
                origin: ModuleOrigin::User,
                package: root_id.clone(),
                namespace: String::new(),
                edition: Edition::LATEST,
            });
        }
        Ok(Self {
            sources,
            manifests,
            root,
            root_package: root_id,
            wasm,
            native,
            capabilities,
            windows,
            macos,
            archive_files,
            archives,
            packages: scopes,
            target,
            cache_target,
            inactive,
            orphan_as_dependency: false,
        })
    }

    pub fn load_for_tests(input: &Path) -> Result<Self, SourceError> {
        Self::load_for_tests_with_parallelism(input, crate::parallel::Parallelism::library())
    }

    pub fn load_for_tests_with_parallelism(
        input: &Path,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        Self::load_for_target(
            input,
            AnalysisKind::Tests,
            TargetProfile::host(),
            parallelism,
        )
    }

    /// Chooses the loading mode for `check`, `audit`, `fix`, `watch check`, and `--emit tzlib`
    /// (E28, GA37): `.tzlib` inputs, `--emit tzlib`, and directories that have `Tsuzuri.toml`
    /// without `Main.tz` are loaded without an entry (`AnalysisKind::Tests`).
    pub fn analysis_kind_for_check(input: &Path, emit_tzlib: bool) -> AnalysisKind {
        if crate::tzlib::is_archive(input)
            || emit_tzlib
            || (input.is_dir()
                && fs::symlink_metadata(input.join("Tsuzuri.toml")).is_ok()
                && matches!(
                    fs::symlink_metadata(input.join("Main.tz")),
                    Err(error) if error.kind() == io::ErrorKind::NotFound
                ))
        {
            AnalysisKind::Tests
        } else {
            AnalysisKind::Program
        }
    }

    /// Loads `input` as `load_with_parallelism` (`Program`), `load_for_tests_with_parallelism`
    /// (`Tests`) or `load_for_docs_with_parallelism` (`Docs`) does, with the sources that the
    /// `[sources]` of each package select for `target` (E31) in place of those of the machine
    /// the compiler runs on: what `--target` names.
    pub fn load_for_target(
        input: &Path,
        kind: AnalysisKind,
        target: TargetProfile,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        match kind {
            AnalysisKind::Program => Self::load_with_options(input, true, parallelism, target),
            AnalysisKind::Tests => Self::load_without_entry_with(input, true, parallelism, target),
            AnalysisKind::Docs => Self::load_for_docs_of(input, parallelism, target),
        }
    }

    pub fn load_for_docs(input: &Path) -> Result<Self, SourceError> {
        Self::load_for_docs_with_parallelism(input, crate::parallel::Parallelism::library())
    }

    pub fn load_for_docs_with_parallelism(
        input: &Path,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        Self::load_for_docs_for_target(input, TargetProfile::host(), parallelism)
    }

    pub fn load_for_docs_for_target(
        input: &Path,
        target: TargetProfile,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        Self::load_for_target(input, AnalysisKind::Docs, target, parallelism)
    }

    fn load_for_docs_of(
        input: &Path,
        parallelism: crate::parallel::Parallelism,
        target: TargetProfile,
    ) -> Result<Self, SourceError> {
        let mut project = Self::load_without_entry_with(input, true, parallelism, target)?;
        let directory = if input.is_dir() {
            input
        } else {
            input.parent().unwrap_or(Path::new("."))
        };
        let user_sources: Vec<_> = project
            .sources
            .iter()
            .filter(|source| source.origin == ModuleOrigin::User)
            .collect();
        let standard_library = directory.file_name() == Some(OsStr::new("std"))
            && user_sources.len() == crate::stdlib::SOURCES.len()
            && user_sources.iter().all(|source| {
                crate::stdlib::SOURCES.iter().any(|(path, _)| {
                    Path::new(path)
                        .strip_prefix("std")
                        .is_ok_and(|path| path == source.relative_path)
                })
            });
        if standard_library {
            project
                .sources
                .retain(|source| source.origin == ModuleOrigin::User);
            for source in &mut project.sources {
                source.origin = ModuleOrigin::Std;
                // Std analysis inputs use virtual slash-separated paths on every host.
                source.relative_path =
                    PathBuf::from(format!("std/{}", source.relative_path.display()));
                source.namespace.clear();
            }
        }
        Ok(project)
    }

    pub(in crate::driver) fn load_without_entry_with(
        input: &Path,
        dependencies: bool,
        parallelism: crate::parallel::Parallelism,
        target: TargetProfile,
    ) -> Result<Self, SourceError> {
        let metadata = fs::symlink_metadata(input)
            .map_err(|error| SourceError::new(input, io_error("inspect input", input, error)))?;
        // E28: a `.tzlib` is a package as a directory is, and `load_from_root_with` reads it.
        let archive = metadata.is_file() && crate::tzlib::has_extension(input);
        if !metadata.is_dir() && !archive {
            return Self::load_with_options(input, dependencies, parallelism, target);
        }
        let project = Self::load_from_root_with(
            input,
            None,
            &std::collections::BTreeMap::new(),
            false,
            dependencies,
            parallelism,
            target,
        )?;
        // E31: the sources of other targets count, so that a package whose sources are all for
        // other targets is a package on every machine (invariant 2).
        if !project
            .sources
            .iter()
            .chain(&project.inactive)
            .any(|source| source.origin == ModuleOrigin::User)
        {
            return Err(SourceError::new(
                input,
                driver_error_of(
                    DiagnosticKind::NoSourcesFound,
                    "input directory has no .tz, .tt, or .tc sources",
                ),
            ));
        }
        Ok(project)
    }

    /// Loads `input` for `tsuzuri api-diff`: its sources as for documentation, but without
    /// reading git and registry dependencies or `Tsuzuri.lock`, which a package's own API does
    /// not depend on (G19). The root package is `Project::root_package`.
    pub fn load_for_api(input: &Path) -> Result<Self, SourceError> {
        Self::load_for_api_with_parallelism(input, crate::parallel::Parallelism::library())
    }

    pub fn load_for_api_with_parallelism(
        input: &Path,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        Self::load_for_api_for_target(input, TargetProfile::host(), parallelism)
    }

    pub fn load_for_api_for_target(
        input: &Path,
        target: TargetProfile,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        Self::load_without_entry_with(input, false, parallelism, target)
    }

    pub fn load(input: &Path) -> Result<Self, SourceError> {
        Self::load_with_parallelism(input, crate::parallel::Parallelism::library())
    }

    pub fn load_with_parallelism(
        input: &Path,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        Self::load_for_target(
            input,
            AnalysisKind::Program,
            TargetProfile::host(),
            parallelism,
        )
    }

    pub(in crate::driver) fn load_with_options(
        input: &Path,
        dependencies: bool,
        parallelism: crate::parallel::Parallelism,
        target: TargetProfile,
    ) -> Result<Self, SourceError> {
        let metadata = fs::symlink_metadata(input)
            .map_err(|error| SourceError::new(input, io_error("inspect source", input, error)))?;
        if metadata.is_symlink() {
            return Err(SourceError::new(
                input,
                driver_error_of(
                    DiagnosticKind::SymlinkNotFollowed,
                    "source inputs must not be symbolic links",
                ),
            ));
        }
        let input = if metadata.is_dir() {
            input.join("Main.tz")
        } else {
            input.to_owned()
        };
        read_source(&input).map_err(|error| SourceError::new(&input, error))?;
        let parent = input
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Self::load_from_root_with(
            parent,
            input.file_name().map(Path::new),
            &std::collections::BTreeMap::new(),
            false,
            dependencies,
            parallelism,
            target,
        )
    }

    /// The project of `tsuzuri script`: the file at `path`, whatever its name, as the
    /// application's `Main.tz` and nothing else (see [`Project::single_main`]). A symbolic
    /// link is followed, since a script on PATH often is one.
    pub fn load_script(path: &Path) -> Result<Self, SourceError> {
        if matches!(
            source_kind(path),
            Some(SourceKind::TypeClass | SourceKind::Computation)
        ) {
            return Err(SourceError::new(
                path,
                driver_error_of(
                    DiagnosticKind::ScriptWrongFileKind,
                    "a script is a .tz program; .tt and .tc files are type class and builder modules",
                ),
            ));
        }
        let text = read_source_text(path).map_err(|error| SourceError::new(path, error))?;
        Ok(Self::single_main(path.to_owned(), text))
    }

    /// A project whose only user source is `text`, the application's `Main.tz`, shown at
    /// `path`. It reads no file, manifest, or lockfile, so the program sees no other module
    /// and no dependency; like [`Project::load`], it adds only the std modules that `text`
    /// names (D-40). The REPL passes a generated program and `tsuzuri script` a file.
    pub fn single_main(path: PathBuf, text: String) -> Self {
        let std_sources = crate::stdlib::sources_for([text.as_str()]);
        let mut sources = vec![SourceFile {
            path,
            relative_path: PathBuf::from("Main.tz"),
            name: "Main".to_owned(),
            text,
            origin: ModuleOrigin::User,
            package: None,
            namespace: String::new(),
            edition: Edition::LATEST,
        }];
        sources.extend(std_sources.iter().map(|(path, text)| {
            SourceFile {
                path: PathBuf::from(path),
                relative_path: PathBuf::from(path),
                name: crate::stdlib::module_name(path)
                    .expect("embedded std paths are flat")
                    .to_owned(),
                text: (*text).to_owned(),
                origin: ModuleOrigin::Std,
                package: None,
                namespace: String::new(),
                edition: Edition::LATEST,
            }
        }));
        Self {
            sources,
            manifests: Vec::new(),
            root: 0,
            root_package: None,
            wasm: Default::default(),
            native: LinkInputs::default(),
            capabilities: None,
            windows: Default::default(),
            macos: Default::default(),
            archive_files: Default::default(),
            archives: Default::default(),
            packages: Default::default(),
            target: TargetProfile::host(),
            cache_target: None,
            inactive: Vec::new(),
            orphan_as_dependency: false,
        }
    }

    pub fn input(&self) -> &Path {
        &self.sources[self.root].path
    }

    /// The file that holds `source`: its path, or the `.tzlib` of its package (E28), whose
    /// sources are at paths that need not exist.
    pub(crate) fn file_of<'a>(&'a self, source: &'a SourceFile) -> &'a Path {
        source
            .package
            .as_ref()
            .and_then(|package| self.archives.get(&package.root))
            .map_or(&source.path, PathBuf::as_path)
    }

    /// The files that an output must leave alone (E28): the file of each source, manifest and
    /// source of another target (E31) that `include` keeps (`file_of`), and every `.tzlib` file
    /// that the graph names, the copies of one content included. No output replaces one of them,
    /// and no directory that a command replaces or removes may hold one.
    pub(crate) fn input_files<'a>(
        &'a self,
        include: impl Fn(&SourceFile) -> bool + 'a,
    ) -> impl Iterator<Item = &'a Path> + 'a {
        self.sources
            .iter()
            .chain(&self.manifests)
            .chain(&self.inactive)
            .filter(move |source| include(source))
            .map(|source| self.file_of(source))
            .chain(self.archive_files.iter().map(PathBuf::as_path))
    }

    pub(in crate::driver) fn with_trap_sources<Output>(
        &self,
        operation: impl FnOnce(&[crate::trap::TrapSource<'_>]) -> Output,
    ) -> Output {
        let paths: Vec<_> = self
            .sources
            .iter()
            .map(|source| source.path.to_string_lossy())
            .collect();
        let sources: Vec<_> = paths
            .iter()
            .zip(&self.sources)
            .map(|(path, source)| crate::trap::TrapSource {
                path,
                text: &source.text,
            })
            .collect();
        operation(&sources)
    }

    pub fn source_for(&self, error: &Diagnostic) -> &SourceFile {
        self.source_for_span(error.span)
    }

    /// The file that `span` points into: the root source for a span without a source. The
    /// manifests count on from the sources, and the inactive sources (E31) from the manifests.
    pub fn source_for_span(&self, span: Span) -> &SourceFile {
        let index = span.source.unwrap_or(self.root);
        self.sources.get(index).unwrap_or_else(|| {
            let index = index - self.sources.len();
            self.manifests
                .get(index)
                .unwrap_or_else(|| &self.inactive[index - self.manifests.len()])
        })
    }

    /// The index that the spans of `inactive[position]` have (E31).
    pub(crate) fn inactive_index(&self, position: usize) -> usize {
        self.sources.len() + self.manifests.len() + position
    }

    /// Parses the sources of the root package that `[sources]` selects for other targets only
    /// (E31): no analysis sees them, and the package that `--emit tzlib` writes and `publish`
    /// names holds them, so they must parse. The error is at its source (`source_for`).
    pub fn parse_inactive_sources(&self) -> Result<(), Diagnostic> {
        let Some(root) = &self.root_package else {
            return Ok(());
        };
        for (position, source) in self.inactive.iter().enumerate() {
            if source.package.as_ref() == Some(root) {
                crate::parser::parse_with_source(
                    &source.text,
                    self.inactive_index(position),
                    source.edition,
                )?;
            }
        }
        Ok(())
    }

    pub fn analyze(&self) -> Result<CheckedModule, Diagnostic> {
        self.analyze_all().map_err(crate::first_error)
    }

    /// Adds the std modules that analysis in `contracts` mode uses whether the sources name them
    /// or not: the property tests of `test` mode generate their inputs with `Gen` (A21). They join
    /// the project's sources, so the spans of the module, the diagnostics and the trap sources
    /// index them as they index any other source. The analyses in a contract mode call it.
    pub fn prepare_contracts(&mut self, contracts: ContractMode) {
        if contracts == ContractMode::Test {
            self.require_std("Gen");
        }
    }

    /// Adds the opt-in std module `module` (and the modules it uses) when the sources did not
    /// name it.
    pub(in crate::driver) fn require_std(&mut self, module: &str) {
        self.add_std(crate::stdlib::sources_for([module]));
    }

    /// Adds the opt-in std modules that the user sources name now but did not when the project
    /// was loaded: a fix that writes `DataChannel.bounded` names `DataChannel` (TZ03).
    pub fn require_named_std(&mut self) {
        let named = crate::stdlib::sources_for(
            self.sources
                .iter()
                .filter(|source| source.origin != ModuleOrigin::Std)
                .map(|source| source.text.as_str()),
        );
        self.add_std(named);
    }

    /// Synchronizes embedded std sources with the opt-in modules named by user sources (PB40),
    /// matching `Project::load_for_editor`. No-op when the set of loaded std paths is unchanged.
    pub(crate) fn sync_named_std(&mut self) {
        let wanted = crate::stdlib::sources_for(
            self.sources
                .iter()
                .filter(|source| source.origin != ModuleOrigin::Std)
                .map(|source| source.text.as_str()),
        );
        let mut current = self
            .sources
            .iter()
            .filter(|source| source.origin == ModuleOrigin::Std);
        let unchanged = wanted
            .iter()
            .all(|(path, _)| current.next().is_some_and(|s| s.path == Path::new(path)))
            && current.next().is_none();
        if unchanged {
            return;
        }
        self.sources
            .retain(|source| source.origin != ModuleOrigin::Std);
        self.add_std(wanted);
    }

    /// Adds the std sources of `wanted` that the project does not have.
    pub(in crate::driver) fn add_std(&mut self, wanted: Vec<(&'static str, &'static str)>) {
        let present: std::collections::BTreeSet<PathBuf> = self
            .sources
            .iter()
            .filter(|source| source.origin == ModuleOrigin::Std)
            .map(|source| source.path.clone())
            .collect();
        let added: Vec<SourceFile> = wanted
            .into_iter()
            .filter(|(path, _)| !present.contains(Path::new(path)))
            .map(|(path, text)| SourceFile {
                path: PathBuf::from(path),
                relative_path: PathBuf::from(path),
                name: crate::stdlib::module_name(path)
                    .expect("embedded std paths are flat")
                    .to_owned(),
                text: text.to_owned(),
                origin: ModuleOrigin::Std,
                package: None,
                namespace: String::new(),
                edition: crate::syntax::Edition::LATEST,
            })
            .collect();
        // Manifests follow the sources in the indices of spans, so they keep their place after.
        self.sources.extend(added);
    }

    pub fn analyze_all(&self) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        crate::analyze_inputs_all(&self.inputs())
    }

    /// Analyzes the project like `analyze_all`, reusing parsed sources from the frontend cache
    /// under `cache::default_root()` when `cache` is set and the cache opens (G17). The result
    /// and the diagnostics do not depend on the cache.
    pub fn analyze_cached(
        &self,
        cache: bool,
        kind: AnalysisKind,
    ) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        self.analyze_cached_core(
            cache,
            kind,
            None,
            ContractMode::Check,
            crate::AnalysisReduction::None,
        )
    }

    /// `analyze_cached` in a command's contract mode (A21), after `prepare_contracts`.
    pub fn analyze_cached_with_contracts(
        &mut self,
        cache: bool,
        kind: AnalysisKind,
        contracts: ContractMode,
    ) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        self.analyze_cached_with_contracts_reduced(
            cache,
            kind,
            contracts,
            crate::AnalysisReduction::None,
        )
    }

    /// `analyze_cached_with_contracts` with an explicit dependency-summary reduction mode (PB28).
    pub(crate) fn analyze_cached_with_contracts_reduced(
        &mut self,
        cache: bool,
        kind: AnalysisKind,
        contracts: ContractMode,
        reduction: crate::AnalysisReduction,
    ) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        self.prepare_contracts(contracts);
        self.analyze_cached_core(cache, kind, None, contracts, reduction)
    }

    /// `analyze_cached` that also fills `capture`, the declaration view of the knowledge graph
    /// (G26, G27). The result and the diagnostics are those of `analyze_cached`. A caller in
    /// `test` mode calls `prepare_contracts` first (`kg::build::analyze`).
    pub(crate) fn analyze_cached_captured(
        &self,
        cache: bool,
        kind: AnalysisKind,
        capture: &mut crate::check::kg_capture::Capture,
        contracts: ContractMode,
    ) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        let reduction = capture.reduction;
        self.analyze_cached_core(cache, kind, Some(&mut *capture), contracts, reduction)
    }

    pub(in crate::driver) fn analyze_cached_core(
        &self,
        cache: bool,
        kind: AnalysisKind,
        capture: Option<&mut crate::check::kg_capture::Capture>,
        contracts: ContractMode,
        reduction: crate::AnalysisReduction,
    ) -> Result<CheckedModule, crate::diagnostic::DiagnosticSet> {
        let inputs = self.inputs();
        let cache_time = crate::timings::Phase::start("cache");
        let frontend = cache
            .then(|| {
                let project = crate::frontend_cache::ProjectKey::new(
                    &self.root_directory()?,
                    kind.name(),
                    self.cache_target,
                )?;
                crate::frontend_cache::FrontendCache::open(&crate::cache::default_root()?, project)
            })
            .flatten();
        drop(cache_time);
        // The commands of the command line use the available cores unless `TSUZURI_THREADS` says otherwise.
        let parallelism = crate::parallel::Parallelism::command_line();
        match frontend {
            Some(mut cache) => {
                // E31: the parses of the sources of other targets stay in the pack.
                for source in &self.inactive {
                    cache.retain(&source.text, source.edition);
                }
                crate::analyze_inputs_core_reduced(
                    &inputs,
                    None,
                    Some(&mut cache),
                    parallelism,
                    capture,
                    contracts,
                    reduction,
                )
            }
            None => crate::analyze_inputs_core_reduced(
                &inputs,
                None,
                None,
                parallelism,
                capture,
                contracts,
                reduction,
            ),
        }
    }

    pub(crate) fn inputs(&self) -> Vec<crate::SourceInput<'_>> {
        self.sources
            .iter()
            .map(|source| crate::SourceInput {
                path: source.relative_path.to_str().unwrap(),
                text: &source.text,
                origin: source.origin,
                namespace: &source.namespace,
                edition: source.edition,
                package: self.dependency_package(source),
                scope: self.scope(source),
                target: self.target,
                orphan_as_dependency: self.orphan_as_dependency,
            })
            .collect()
    }

    /// What the code of `source` may name (E30): the scope of its package, `None` for a source
    /// that no manifest governs.
    pub fn scope<'a>(&'a self, source: &SourceFile) -> Option<&'a crate::package::PackageScope> {
        self.packages.get(&source.package.as_ref()?.root)
    }

    /// Each source as the capability analysis sees it (E15), in the order of `Span::source`.
    /// The sources of the overflow report (A23), by the index that spans use: the path as the
    /// build received it, and whether the file is one of the root package's own sources.
    pub fn overflow_sources(&self) -> Vec<crate::overflow::Source> {
        self.sources
            .iter()
            .map(|source| crate::overflow::Source {
                path: source.path.to_string_lossy().into_owned(),
                text: source.text.clone(),
                reported: source.origin == ModuleOrigin::User
                    && self.dependency_package(source).is_none(),
            })
            .collect()
    }

    pub fn source_infos(&self) -> Vec<crate::capabilities::SourceInfo> {
        self.sources
            .iter()
            .map(|source| self.source_info(source))
            .collect()
    }

    fn source_info(&self, source: &SourceFile) -> crate::capabilities::SourceInfo {
        let within = source
            .package
            .as_ref()
            .and_then(|package| source.path.strip_prefix(&package.root).ok())
            .unwrap_or(&source.relative_path);
        crate::capabilities::SourceInfo {
            name: source
                .name
                .rsplit('.')
                .next()
                .unwrap_or_default()
                .to_owned(),
            std: source.origin == ModuleOrigin::Std,
            package: self.dependency_package(source).cloned(),
            path: within
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
        }
    }

    /// `E1036` for each use that the project's `[capabilities]` policy does not allow (E15).
    /// Whether an enforced `[capabilities]` policy applies to this project.
    pub fn has_enforced_capabilities(&self) -> bool {
        self.capabilities
            .as_ref()
            .is_some_and(|policy| policy.enforced)
    }

    /// Without an enforced policy nothing is analyzed.
    pub fn check_capabilities(
        &self,
        module: &CheckedModule,
    ) -> Result<Vec<Diagnostic>, Diagnostic> {
        let Some(policy) = self.capabilities.as_ref().filter(|policy| policy.enforced) else {
            return Ok(Vec::new());
        };
        let analysis = crate::capabilities::analyze(module, &self.source_infos())?;
        Ok(crate::capabilities::denied(&analysis, policy))
    }

    /// The `tsuzuri audit` report of the analyzed project (E15) and its diagnostics: `E1036`
    /// under an enforced policy and `W1010` for every package. `name` names a root package
    /// without a manifest. The extern declarations of the inactive sources (E31) and those that
    /// `@cfg` leaves out (E32) are part of it: `module` does not have them, so they are read from
    /// their syntax, which must parse.
    pub fn audit(
        &self,
        module: &CheckedModule,
        name: &str,
    ) -> Result<(crate::capabilities::Report, Vec<Diagnostic>), Diagnostic> {
        let mut sources = self.source_infos();
        let mut analysis = crate::capabilities::analyze(module, &sources)?;
        let mut texts: Vec<&str> = self
            .sources
            .iter()
            .map(|source| source.text.as_str())
            .collect();
        // E32: the extern declarations that `@cfg` leaves out of the analysis of the target take
        // the way of those of the inactive sources. Only a source with the word holds `@cfg`
        // (`has_cfg_word`).
        struct ClassCandidate {
            runtime_name: String,
            source_index: Option<usize>,
            predicates: Option<Vec<crate::syntax::CfgPredicate>>,
        }
        let mut left_out = Vec::new();
        let mut classes: std::collections::BTreeMap<String, Vec<ClassCandidate>> =
            std::collections::BTreeMap::new();
        let mut cfg_parsed_sources = std::collections::BTreeSet::new();
        let declaration_cfgs = |program: &crate::syntax::Program| {
            let mut cat_cfgs = std::collections::BTreeMap::new();
            let mut class_cfgs = std::collections::BTreeMap::new();
            for attr in &program.cfg_attributes {
                match attr.declaration {
                    crate::syntax::CfgDeclaration::ExternCategory(cat_idx) => {
                        if let Some(cat) = program.extern_categories.get(cat_idx) {
                            cat_cfgs.insert(cat.name.span.start, attr.predicates.clone());
                        }
                    }
                    crate::syntax::CfgDeclaration::ExternClass(class_idx) => {
                        if let Some(class) = program.extern_classes.get(class_idx) {
                            class_cfgs.insert(class.name.span.start, attr.predicates.clone());
                        }
                    }
                    _ => {}
                }
            }
            (cat_cfgs, class_cfgs)
        };
        let record_classes = |classes: &mut std::collections::BTreeMap<
            String,
            Vec<ClassCandidate>,
        >,
                              program: &crate::syntax::Program,
                              key: &str,
                              source_index: usize,
                              class_cfgs: &std::collections::BTreeMap<
            usize,
            Vec<crate::syntax::CfgPredicate>,
        >| {
            for class in &program.extern_classes {
                classes
                    .entry(format!("{key}.{}", class.name.text))
                    .or_default()
                    .push(ClassCandidate {
                        runtime_name: class.runtime_name().to_owned(),
                        source_index: Some(source_index),
                        predicates: class_cfgs.get(&class.name.span.start).cloned(),
                    });
            }
        };
        for (index, source) in self.sources.iter().enumerate() {
            if source.origin != ModuleOrigin::User || !has_cfg_word(&source.text) {
                continue;
            }
            let mut program =
                crate::parser::parse_with_source(&source.text, index, source.edition)?;
            let (cat_cfgs, class_cfgs) = declaration_cfgs(&program);
            let removed = program.filter_cfg(self.target);
            let (key, _) = crate::module_identity(
                &source.relative_path.to_string_lossy(),
                program.namespace.as_ref().map(|namespace| &namespace.path),
                &source.namespace,
                self.scope(source)
                    .map_or("", |scope| scope.instance.as_str()),
            )?;
            cfg_parsed_sources.insert(index);
            record_classes(&mut classes, &removed, &key, index, &class_cfgs);
            record_classes(&mut classes, &program, &key, index, &class_cfgs);
            left_out.push((
                removed,
                key,
                index,
                crate::capabilities::Inactive::Cfg,
                cat_cfgs,
            ));
        }
        if !self.inactive.is_empty() {
            // The report finds a source by the index of its spans (`inactive_index`).
            for source in self.manifests.iter().chain(&self.inactive) {
                sources.push(self.source_info(source));
                texts.push(&source.text);
            }
            for (position, source) in self.inactive.iter().enumerate() {
                let program = crate::parser::parse_with_source(
                    &source.text,
                    self.inactive_index(position),
                    source.edition,
                )?;
                let (cat_cfgs, class_cfgs) = declaration_cfgs(&program);
                let (key, _) = crate::module_identity(
                    &source.relative_path.to_string_lossy(),
                    program.namespace.as_ref().map(|namespace| &namespace.path),
                    &source.namespace,
                    self.scope(source)
                        .map_or("", |scope| scope.instance.as_str()),
                )?;
                let source_index = self.sources.len() + position;
                record_classes(&mut classes, &program, &key, source_index, &class_cfgs);
                left_out.push((
                    program,
                    key,
                    source_index,
                    crate::capabilities::Inactive::Source,
                    cat_cfgs,
                ));
            }
        }
        // E32 / E37 Item 6: the runtime name of each extern class of the project by its qualified
        // name, filtered by each candidate profile's `[sources]` selection and `@cfg` conditions.
        // Excluded categories evaluate `using` headers lazily against the `TargetProfile::ALL`
        // profiles where `[sources]` selects the file and the category's `@cfg` holds, picking
        // the first profile that resolves the class (fallback: the first matching profile).
        for (qualified, class) in &module.objc.classes {
            if !class
                .span
                .source
                .is_some_and(|i| cfg_parsed_sources.contains(&i))
            {
                classes
                    .entry(qualified.clone())
                    .or_default()
                    .push(ClassCandidate {
                        runtime_name: class.runtime_name.clone(),
                        source_index: class.span.source,
                        predicates: None,
                    });
            }
        }
        let every: Vec<&SourceFile> = self.sources.iter().chain(&self.inactive).collect();
        let has_excluded_categories = left_out
            .iter()
            .any(|(program, ..)| !program.extern_categories.is_empty());
        let sources_settings: std::collections::BTreeMap<PathBuf, crate::package::SourcesSettings> =
            if has_excluded_categories {
                self.manifests
                    .iter()
                    .filter_map(|manifest| {
                        let pkg = manifest.package.as_ref()?;
                        let parsed = crate::package::parse_manifest(&manifest.text, 0).ok()?;
                        Some((pkg.root.clone(), parsed.sources))
                    })
                    .collect()
            } else {
                std::collections::BTreeMap::new()
            };
        let source_selected = |source_index: usize, profile: TargetProfile| -> bool {
            let Some(file) = every.get(source_index) else {
                return true;
            };
            file.package.as_ref().is_none_or(|pkg| {
                let Ok(rel) = file.path.strip_prefix(&pkg.root) else {
                    return true;
                };
                let rel = rel.to_string_lossy().replace('\\', "/");
                sources_settings
                    .get(&pkg.root)
                    .is_none_or(|settings| settings.selects(&rel, profile))
            })
        };
        let selected_for = |profile: TargetProfile| -> Vec<bool> {
            (0..every.len())
                .map(|idx| source_selected(idx, profile))
                .collect()
        };
        let names = crate::lsp::ModuleNames::of_sources_for_target(
            self,
            &every,
            self.target,
            Some(&selected_for(self.target)),
        );
        let names_by_profile: std::cell::RefCell<
            std::collections::BTreeMap<&'static str, crate::lsp::ModuleNames>,
        > = std::cell::RefCell::new(std::collections::BTreeMap::new());
        let resolve_with = |table: &crate::lsp::ModuleNames,
                            index: usize,
                            written: &str,
                            profile: TargetProfile|
         -> Option<String> {
            let (path, name) = match written.rsplit_once('.') {
                Some((path, name)) => (Some(path), name),
                None => (None, written),
            };
            let module = match path {
                Some(path) => table.resolve(index, path),
                None => table.key(index),
            };
            let candidates = module.and_then(|module| classes.get(&format!("{module}.{name}")))?;
            candidates
                .iter()
                .find(|entry| {
                    entry
                        .source_index
                        .is_none_or(|idx| source_selected(idx, profile))
                        && entry
                            .predicates
                            .as_ref()
                            .is_none_or(|preds| preds.iter().all(|pred| pred.eval(profile)))
                })
                .map(|entry| entry.runtime_name.clone())
        };
        for (program, key, index, reason, cat_cfgs) in &left_out {
            let cat_cursor = std::cell::Cell::new(0usize);
            let class_of = |written: &str| {
                let cat_pos = cat_cursor.get();
                cat_cursor.set(cat_pos + 1);
                let fallback_name = written
                    .rsplit_once('.')
                    .map_or(written, |(_, name)| name)
                    .to_owned();
                let preds = program
                    .extern_categories
                    .get(cat_pos)
                    .and_then(|cat| cat_cfgs.get(&cat.name.span.start));
                let mut first_match: Option<String> = None;
                for profile in TargetProfile::ALL {
                    if !source_selected(*index, profile) {
                        continue;
                    }
                    if let Some(preds) = preds
                        && !preds.iter().all(|pred| pred.eval(profile))
                    {
                        continue;
                    }
                    let mut cache = names_by_profile.borrow_mut();
                    let table = if profile == self.target {
                        &names
                    } else {
                        cache.entry(profile.cache_key()).or_insert_with(|| {
                            crate::lsp::ModuleNames::of_sources_for_target(
                                self,
                                &every,
                                profile,
                                Some(&selected_for(profile)),
                            )
                        })
                    };
                    if let Some(resolved) = resolve_with(table, *index, written, profile) {
                        return resolved;
                    }
                    if first_match.is_none() {
                        first_match = Some(fallback_name.clone());
                    }
                }
                first_match
                    .or_else(|| resolve_with(&names, *index, written, self.target))
                    .unwrap_or(fallback_name)
            };
            analysis.add_inactive_externs(
                program,
                &class_of,
                key,
                self.dependency_package(every[*index]).cloned(),
                *reason,
            );
        }
        let report = crate::capabilities::Report::new(
            self.capabilities.as_ref(),
            name,
            &analysis,
            &sources,
            &texts,
        );
        let mut diagnostics = match &self.capabilities {
            Some(policy) if policy.enforced => crate::capabilities::denied(&analysis, policy),
            _ => Vec::new(),
        };
        diagnostics.extend(crate::capabilities::untrusted_externs_with_policy(
            &analysis,
            self.capabilities.as_ref(),
            false,
        ));
        Ok((report, diagnostics))
    }

    /// `W1010` for the extern functions that the root package declares and uses without
    /// `@trusted` (E15, `--warn untrusted-extern`).
    pub fn untrusted_extern_warnings(
        &self,
        module: &CheckedModule,
    ) -> Result<Vec<Diagnostic>, Diagnostic> {
        let analysis = crate::capabilities::analyze(module, &self.source_infos())?;
        Ok(crate::capabilities::untrusted_externs(&analysis, true))
    }

    /// The dependency package that owns `source`: `None` for a source of the root package,
    /// which nothing depends on, and for one that no manifest governs.
    pub fn dependency_package<'a>(
        &self,
        source: &'a SourceFile,
    ) -> Option<&'a crate::package::PackageId> {
        source
            .package
            .as_ref()
            .filter(|package| self.root_package.as_ref() != Some(*package))
    }

    /// The directory of the project itself: its root package's when it has a manifest (the root
    /// source of a library without `Main.tz` may be a dependency's), else that of the root source.
    pub fn project_directory(&self) -> Option<PathBuf> {
        match &self.root_package {
            Some(package) => Some(package.root.clone()),
            None => self.root_directory(),
        }
    }

    /// The directory that the root source's relative path starts from.
    pub fn root_directory(&self) -> Option<PathBuf> {
        let source = self.sources.get(self.root)?;
        let directory = source
            .path
            .ancestors()
            .nth(source.relative_path.components().count())?;
        Some(if directory.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            directory.to_owned()
        })
    }
}

/// What a command analyzes a project for; each has its own frontend cache manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisKind {
    /// `Project::load`: check, build and run.
    Program,
    /// `Project::load_for_tests`: test.
    Tests,
    /// `Project::load_for_docs`: doc.
    Docs,
}

impl AnalysisKind {
    pub(in crate::driver) fn name(self) -> &'static str {
        match self {
            Self::Program => "program",
            Self::Tests => "tests",
            Self::Docs => "docs",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parallel::{PARALLEL_STAGES, Parallelism};
    use std::collections::BTreeMap;

    /// Copilot review of PR #339 (round 2): the validation of `[sources]` lists each directory
    /// that its entries pass through once, not once for each part of each entry, and the
    /// messages are those of a listing for each part.
    #[test]
    fn sources_directories_are_listed_once_each() {
        let temp = TemporaryDirectory::new(&std::env::temp_dir()).expect("temporary directory");
        let root = temp.path.join("kit");
        fs::create_dir_all(root.join("MacOS").join("Metal")).unwrap();
        fs::create_dir_all(root.join("Windows")).unwrap();
        for index in 0..64 {
            fs::write(root.join(format!("M{index}.tz")), "").unwrap();
        }
        let sources = |section: &str| {
            let manifest =
                format!("[package]\nname = \"kit\"\nversion = \"0.1.0\"\n\n[sources]\n{section}");
            crate::package::parse_manifest(&manifest, 0)
                .unwrap_or_else(|error| panic!("{section}: {}", error.message))
                .sources
        };
        let absent: Vec<String> = (0..2_000)
            .map(|index| format!("\"Absent{index}\""))
            .collect();
        let listed = sources(&format!(
            "excludes = [{}]\nmacos = [\"MacOS/Metal\"]\nwindows = [\"Windows\"]\n",
            absent.join(", ")
        ));
        SOURCES_LISTINGS.with(|count| count.set(0));
        validate_sources_directories(&root, &listed, false).unwrap();
        // The root and `MacOS`.
        assert_eq!(SOURCES_LISTINGS.with(std::cell::Cell::get), 2);
        for (section, message) in [
            (
                "macos = [\"macos/Metal\"]\n",
                "[sources] macos lists 'macos/Metal', but the directory entry is 'MacOS'; write it exactly as it is, including case",
            ),
            (
                "macos = [\"MacOS/Vulkan\"]\n",
                "[sources] macos lists 'MacOS/Vulkan', which does not exist; create the directory or remove the entry",
            ),
            (
                "linux = [\"M7.tz\"]\n",
                "[sources] linux lists 'M7.tz', which is not a directory; [sources] lists directories",
            ),
        ] {
            let error = validate_sources_directories(&root, &sources(section), false).unwrap_err();
            assert_eq!(error.diagnostic.message, message, "{section}");
        }
    }

    #[test]
    fn parallel_source_loading_matches_sequential_order_and_threshold() {
        let temp = TemporaryDirectory::new(&std::env::temp_dir()).expect("temporary directory");
        let small = temp.path.join("small");
        fs::create_dir_all(&small).unwrap();
        for index in 0..10 {
            fs::write(
                small.join(format!("Mod{index:02}.tz")),
                format!("def value :: i64 = {index}\n"),
            )
            .unwrap();
        }
        fs::write(small.join("Main.tz"), "Mod00.value + Mod09.value\n").unwrap();
        let before_small = PARALLEL_STAGES.get();
        let loaded_small = Project::load_from_root_with(
            &small,
            None,
            &BTreeMap::new(),
            false,
            false,
            Parallelism::fixed(8),
            TargetProfile::host(),
        )
        .unwrap();
        assert_eq!(
            PARALLEL_STAGES.get() - before_small,
            0,
            "fewer than 16 files stay on the calling thread"
        );
        assert!(loaded_small.sources.len() > 10);

        let large = temp.path.join("large");
        fs::create_dir_all(&large).unwrap();
        for index in 0..32 {
            fs::write(
                large.join(format!("Mod{index:02}.tz")),
                format!("def value :: i64 = {index}\n"),
            )
            .unwrap();
        }
        fs::write(large.join("Main.tz"), "Mod00.value + Mod31.value\n").unwrap();
        let seq = Project::load_from_root_with(
            &large,
            None,
            &BTreeMap::new(),
            false,
            false,
            Parallelism::SEQUENTIAL,
            TargetProfile::host(),
        )
        .unwrap();
        let before_par = PARALLEL_STAGES.get();
        let par = Project::load_from_root_with(
            &large,
            None,
            &BTreeMap::new(),
            false,
            false,
            Parallelism::fixed(8),
            TargetProfile::host(),
        )
        .unwrap();
        assert_eq!(PARALLEL_STAGES.get() - before_par, 1);
        assert_eq!(seq.root, par.root);
        assert_eq!(seq.sources.len(), par.sources.len());
        for (left, right) in seq.sources.iter().zip(&par.sources) {
            assert_eq!(left.path, right.path);
            assert_eq!(left.relative_path, right.relative_path);
            assert_eq!(left.name, right.name);
            assert_eq!(left.text, right.text);
            assert_eq!(left.origin, right.origin);
            assert_eq!(left.namespace, right.namespace);
            assert_eq!(left.edition, right.edition);
        }
    }

    #[test]
    fn parallel_source_loading_reports_the_first_broken_file_in_sorted_order() {
        let temp = TemporaryDirectory::new(&std::env::temp_dir()).expect("temporary directory");
        for swap in [false, true] {
            let root = temp.path.join(if swap { "swap" } else { "normal" });
            fs::create_dir_all(&root).unwrap();
            for index in 0..24 {
                let path = root.join(format!("Mod{index:02}.tz"));
                if index == 5 {
                    if swap {
                        fs::write(&path, [0xff, 0xfe, b'\n']).unwrap();
                    } else {
                        fs::write(&path, vec![b' '; MAX_SOURCE_BYTES + 1]).unwrap();
                    }
                } else if index == 17 {
                    if swap {
                        fs::write(&path, vec![b' '; MAX_SOURCE_BYTES + 1]).unwrap();
                    } else {
                        fs::write(&path, [0xff, 0xfe, b'\n']).unwrap();
                    }
                } else {
                    fs::write(&path, format!("def value :: i64 = {index}\n")).unwrap();
                }
            }
            let expected = Project::load_from_root_with(
                &root,
                None,
                &BTreeMap::new(),
                false,
                false,
                Parallelism::SEQUENTIAL,
                TargetProfile::host(),
            )
            .unwrap_err();
            assert_eq!(expected.path, root.join("Mod05.tz"));
            for parallelism in [
                Parallelism::fixed(2),
                Parallelism::fixed(8),
                Parallelism::eager(8),
            ] {
                let found = Project::load_from_root_with(
                    &root,
                    None,
                    &BTreeMap::new(),
                    false,
                    false,
                    parallelism,
                    TargetProfile::host(),
                )
                .unwrap_err();
                assert_eq!(found.path, expected.path);
                assert_eq!(found.diagnostic.code, expected.diagnostic.code);
                assert_eq!(found.diagnostic.message, expected.diagnostic.message);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn parallel_source_loading_populates_and_hits_resident_state_on_calling_thread() {
        let temp = TemporaryDirectory::new(&std::env::temp_dir()).expect("temporary directory");
        let root = temp.path.join("resident-load");
        fs::create_dir_all(&root).unwrap();
        for index in 0..24 {
            fs::write(
                root.join(format!("Mod{index:02}.tz")),
                format!("def value :: i64 = {index}\n"),
            )
            .unwrap();
        }
        fs::write(root.join("Main.tz"), "Mod00.value + Mod23.value\n").unwrap();
        // Wait past RACY (2 s) so stamps are clean and eligible for ResidentState hits.
        std::thread::sleep(crate::resident::RACY + std::time::Duration::from_millis(100));

        let mut state = crate::resident::ResidentState::new();
        {
            let _scope = crate::resident::Scope::enter(&mut state);
            let before = PARALLEL_STAGES.get();
            let first = Project::load_from_root_with(
                &root,
                None,
                &BTreeMap::new(),
                false,
                false,
                Parallelism::fixed(8),
                TargetProfile::host(),
            )
            .unwrap();
            assert_eq!(PARALLEL_STAGES.get() - before, 1);
            assert!(first.sources.len() >= 25);
        }
        assert_eq!(state.source_reads, 25);
        assert_eq!(state.source_hits, 0);

        {
            let _scope = crate::resident::Scope::enter(&mut state);
            let before = PARALLEL_STAGES.get();
            let second = Project::load_from_root_with(
                &root,
                None,
                &BTreeMap::new(),
                false,
                false,
                Parallelism::fixed(8),
                TargetProfile::host(),
            )
            .unwrap();
            assert_eq!(
                PARALLEL_STAGES.get() - before,
                0,
                "resident hits resolve on the calling thread without spawning workers"
            );
            assert!(second.sources.len() >= 25);
        }
        assert_eq!(state.source_reads, 25);
        assert_eq!(state.source_hits, 25);
    }
}
