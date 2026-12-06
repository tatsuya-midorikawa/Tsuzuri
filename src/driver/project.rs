use super::*;

#[derive(Debug)]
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
    /// empty for a diagnostic without a position or a file that cannot be read.
    pub fn located_text(&self) -> String {
        if self.diagnostic.span.end == 0 {
            return String::new();
        }
        read_source_text(&self.path).unwrap_or_default()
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

pub(crate) fn collect_sources(
    root: &Path,
    package_roots: &[PathBuf],
) -> Result<Vec<PathBuf>, SourceError> {
    let mut pending = vec![(root.to_owned(), 0)];
    let mut directories = 0;
    let mut paths = Vec::new();
    while let Some((directory, depth)) = pending.pop() {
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
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            let kind = entry.file_type().map_err(|error| {
                SourceError::new(&path, io_error("inspect module path", &path, error))
            })?;
            if kind.is_symlink() {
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
                // A knowledge graph's directory (G27) is generated output, never sources.
                let graph = fs::symlink_metadata(path.join(crate::kg::write::MARKER))
                    .is_ok_and(|metadata| metadata.is_file());
                if !package_roots.contains(&path) && !graph {
                    pending.push((path, depth + 1));
                }
            } else if source_kind(&path).is_some() {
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

pub(crate) struct LoadedPackage {
    pub(crate) id: crate::package::PackageId,
    pub(crate) manifest: crate::package::Manifest,
    pub(crate) text: String,
    /// The content hash that `Tsuzuri.lock` records for a git or registry package.
    pub(crate) sha256: Option<String>,
    /// The selected version of a registry package.
    pub(crate) version: Option<crate::package::Version>,
    /// The packages that the manifest's dependencies resolved to: each entry's name and the
    /// dependency's root (E15). An entry that resolved to nothing is not here.
    pub(crate) dependency_roots: Vec<(String, PathBuf)>,
}

impl LoadedPackage {
    /// How diagnostics name a fetched package.
    pub(in crate::driver) fn kind(&self) -> &'static str {
        if self.version.is_some() {
            "registry dependency"
        } else {
            "git dependency"
        }
    }
}

/// A git or registry dependency of the package graph. `tsuzuri fetch` downloads
/// it; every other command finds it through `Tsuzuri.lock` in the package store.
pub(crate) struct PackageRequest<'a> {
    pub(crate) name: &'a str,
    /// A `Git` or `Registry` source.
    pub(crate) source: &'a crate::package::DependencySource,
    /// The name of the declaring package, and its url when it is a git package.
    pub(crate) parent: &'a str,
    pub(crate) parent_url: Option<&'a str>,
    /// The declaring manifest and the dependency's line in it.
    pub(crate) manifest: &'a Path,
    pub(crate) span: Span,
}

/// Where a git or registry dependency is: its package root, content hash, and
/// for a registry package the selected version.
pub(crate) struct Resolution {
    pub(crate) root: PathBuf,
    pub(crate) sha256: String,
    pub(crate) version: Option<crate::package::Version>,
}

/// Resolves a git or registry dependency. `None` leaves the dependency out of the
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
    let valid = |namespace: &str| crate::package::valid_namespace(namespace, Edition::LATEST);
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
/// git or registry dependency into a package root: `tsuzuri fetch` downloads it,
/// and the other commands look it up offline, so both share these rules.
pub(crate) fn load_packages(
    directory: &Path,
    resolve: &mut PackageResolver<'_>,
) -> Result<Vec<LoadedPackage>, SourceError> {
    use crate::package::DependencySource;
    use std::collections::{BTreeMap, BTreeSet};
    let manifest_path = directory.join("Tsuzuri.toml");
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
    let root = fs::canonicalize(directory).map_err(|error| {
        SourceError::new(
            directory,
            io_error("resolve package root", directory, error),
        )
    })?;
    // Each entry: the package root, the dependency that names it, whether the walk
    // leaves it, and how the walk reached it.
    let mut pending = vec![(root, None::<(String, PathBuf, Span)>, false, Origin::Local)];
    let mut active = BTreeSet::new();
    let mut loaded = BTreeMap::<PathBuf, LoadedPackage>::new();
    let mut namespaces = BTreeMap::new();
    // A package name has one source: paths (several roots may share a name if their
    // namespaces differ), one git url and rev, or the registry (one selected version).
    #[derive(PartialEq)]
    enum Source {
        Path,
        Git(String, String),
        Registry,
    }
    let mut sources = BTreeMap::<String, Source>::new();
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
            let (text, manifest) = read_manifest(&path)?;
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
            if namespaces
                .insert(manifest.namespace.clone(), root.clone())
                .is_some()
            {
                return Err(SourceError::new(
                    &path,
                    Diagnostic::of(
                        DiagnosticKind::AmbiguousPackageRoot,
                        "package name or namespace resolves to multiple roots",
                        manifest.spans.namespace,
                    ),
                ));
            }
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
            for (name, dependency) in &manifest.dependencies {
                let source = match &dependency.source {
                    DependencySource::Path(_) => Source::Path,
                    DependencySource::Git { url, rev } => Source::Git(url.clone(), rev.clone()),
                    DependencySource::Registry(_) => Source::Registry,
                };
                let error = |kind: DiagnosticKind, message: String| {
                    SourceError::new(&path, Diagnostic::of(kind, message, dependency.span))
                };
                if sources
                    .get(name)
                    .is_some_and(|existing| *existing != source)
                {
                    return Err(error(
                        DiagnosticKind::ConflictingDependencySource,
                        format!(
                            "package '{name}' is required from different sources; a package name has one source: paths, one git url and rev, or registry versions"
                        ),
                    ));
                }
                sources.insert(name.clone(), source);
                let (dependency_root, dependency_origin) = match (&dependency.source, &origin) {
                    (
                        DependencySource::Path(_) | DependencySource::Git { .. },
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
                    (DependencySource::Path(relative), Origin::Local) => (
                        dependency_directory(&root, relative, &path, dependency.span)?,
                        Origin::Local,
                    ),
                    (DependencySource::Git { .. } | DependencySource::Registry(_), _) => {
                        let Some(resolution) = resolve(&PackageRequest {
                            name,
                            source: &dependency.source,
                            parent: &manifest.name,
                            parent_url: match &origin {
                                Origin::Git { url, .. } => Some(url.as_str()),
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
                            (_, version) => Origin::Registry {
                                version: version.expect("registry resolutions have a version"),
                                sha256: resolution.sha256,
                            },
                        };
                        (package_root, dependency_origin)
                    }
                };
                dependency_roots.push((name.clone(), dependency_root.clone()));
                dependencies.push((
                    dependency_root,
                    Some((name.clone(), path.clone(), dependency.span)),
                    false,
                    dependency_origin,
                ));
            }
            pending.extend(dependencies.into_iter().rev());
            let (sha256, version) = match origin {
                Origin::Local => (None, None),
                Origin::Git { sha256, .. } => (Some(sha256), None),
                Origin::Registry { version, sha256 } => (Some(sha256), Some(version)),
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
                },
            );
        }
        if let Some((name, path, span)) = expected
            && loaded[&root].manifest.name != name
        {
            return Err(SourceError::new(
                &path,
                Diagnostic::of(
                    DiagnosticKind::DependencyNameMismatch,
                    "dependency key must match the dependency package name",
                    span,
                ),
            ));
        }
    }
    let mut packages: Vec<_> = loaded.into_values().collect();
    packages.sort_by(|left, right| left.manifest.namespace.cmp(&right.manifest.namespace));
    Ok(packages)
}

/// The directory that a path dependency names, checked component by component so
/// that it never passes through a symbolic link.
pub(in crate::driver) fn dependency_directory(
    root: &Path,
    relative: &Path,
    manifest: &Path,
    span: Span,
) -> Result<PathBuf, SourceError> {
    let mut directory = root.to_owned();
    for component in relative.components() {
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
    Ok(directory)
}

/// The root package's `Tsuzuri.lock`.
pub(crate) struct Lockfile {
    pub(crate) path: PathBuf,
    pub(crate) text: String,
    pub(crate) entries: std::collections::BTreeMap<String, crate::package::LockEntry>,
}

/// Reads and validates `Tsuzuri.lock` next to the manifest in `directory`, if both exist.
pub(crate) fn read_lockfile(directory: &Path) -> Result<Option<Lockfile>, SourceError> {
    if fs::symlink_metadata(directory.join("Tsuzuri.toml")).is_err() {
        return Ok(None);
    }
    let path = directory.join("Tsuzuri.lock");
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

/// Finds a git or registry dependency in `Tsuzuri.lock` and the package store
/// without running git or touching the network.
pub(in crate::driver) fn offline_package(
    lock: Option<&Lockfile>,
    request: &PackageRequest<'_>,
) -> Result<Option<Resolution>, SourceError> {
    use crate::package::DependencySource;
    let error = |kind: DiagnosticKind, message: String| {
        SourceError::new(
            request.manifest,
            Diagnostic::of(kind, message, request.span),
        )
    };
    let lock = lock.ok_or_else(|| {
        error(DiagnosticKind::LockfileMissing, "Tsuzuri.lock is missing; run tsuzuri fetch to download git dependencies and record them".to_owned())
    })?;
    let (entry, kind) = match request.source {
        DependencySource::Git { url, rev } => (
            lock.entries
                .get(request.name)
                .filter(|entry| entry.git == *url && entry.rev == *rev && entry.version.is_none())
                .ok_or_else(|| {
                    error(DiagnosticKind::LockfileEntryMissing, format!(
                        "Tsuzuri.lock does not record git dependency '{}' at this url and rev; run tsuzuri fetch",
                        request.name
                    ))
                })?,
            "git dependency",
        ),
        DependencySource::Registry(requirement) => (
            lock.entries
                .get(request.name)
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
    let root = store.join("git").join(&entry.sha256);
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
        Self::load_from_root_with(&directory, None, &normalized, all_std, true, parallelism)
    }

    /// The package at `input` with its `Main.tz` replaced by `text`, or added when it has none
    /// (G34): a doc example runs as the entry of its package. Only the opt-in std modules that the
    /// sources name are loaded, as for `run`.
    pub fn for_doc_example(input: &Path, text: &str) -> Result<Self, SourceError> {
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
        Self::load_from_root(&directory, None, &overlays, false, true)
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
    ) -> Result<Self, SourceError> {
        Self::load_from_root_with(
            directory,
            selected,
            overlays,
            all_std,
            dependencies,
            crate::parallel::Parallelism::library(),
        )
    }

    pub(in crate::driver) fn load_from_root_with(
        directory: &Path,
        selected: Option<&Path>,
        overlays: &std::collections::BTreeMap<PathBuf, String>,
        all_std: bool,
        dependencies: bool,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        let lock = if dependencies {
            read_lockfile(directory)?
        } else {
            None
        };
        let packages = load_packages(directory, &mut |request| {
            if dependencies {
                offline_package(lock.as_ref(), request)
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
        let mut sources = Vec::new();
        // The sources of each git package by `/`-separated path, for its content hash.
        let mut fetched =
            std::collections::BTreeMap::<&Path, std::collections::BTreeMap<String, usize>>::new();
        let remember = crate::resident::caching_enabled();
        for root in &roots {
            let package = packages.iter().find(|package| package.id.root == *root);
            // A source is read with its own package's edition; without a manifest, the latest.
            let edition = package.map_or(Edition::LATEST, |package| package.manifest.edition);
            let mut paths: std::collections::BTreeMap<_, _> = collect_sources(root, &roots)?
                .into_iter()
                .map(|path| (path, None))
                .collect();
            for (path, text) in overlays {
                if path.starts_with(root)
                    && !roots.iter().any(|other| {
                        other != root && other.starts_with(root) && path.starts_with(other)
                    })
                {
                    paths.insert(path.clone(), Some(text));
                }
            }
            struct UnreadSource<'p> {
                path: PathBuf,
                relative_path: PathBuf,
                name: String,
                edition: Edition,
                package: Option<crate::package::PackageId>,
                namespace: String,
                hash_key: Option<(&'p LoadedPackage, String)>,
            }
            enum LoadStep<'p> {
                Ready(SourceFile, Option<(&'p LoadedPackage, String)>),
                Unread(UnreadSource<'p>),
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
                let hash_key = package
                    .filter(|package| package.sha256.is_some())
                    .map(|package| {
                        let key = relative
                            .components()
                            .map(|part| part.as_os_str().to_string_lossy())
                            .collect::<Vec<_>>()
                            .join("/");
                        (package, key)
                    });
                let relative_path = if root != directory {
                    package
                        .unwrap()
                        .manifest
                        .namespace
                        .split('.')
                        .collect::<PathBuf>()
                        .join(relative)
                } else {
                    let module = crate::module_name_from_relative(relative).unwrap_or_default();
                    if packages.iter().any(|package| {
                        let namespace = &package.manifest.namespace;
                        package.id.root != directory
                            && module
                                .strip_prefix(namespace.as_str())
                                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
                    }) {
                        steps.push(LoadStep::Fail(SourceError::new(
                            &path,
                            driver_error_of(
                                DiagnosticKind::ModuleNamespaceCollision,
                                "root module collides with a dependency namespace",
                            ),
                        )));
                        break;
                    }
                    relative.to_owned()
                };
                let name = match crate::module_name_from_relative(&relative_path) {
                    Ok(name) => name,
                    Err(error) => {
                        steps.push(LoadStep::Fail(SourceError::new(&path, error)));
                        break;
                    }
                };
                let package_id = package.map(|package| package.id.clone());
                let namespace = if root == directory {
                    root_namespace.clone()
                } else {
                    String::new()
                };
                if let Some(text) = overlay {
                    steps.push(LoadStep::Ready(
                        SourceFile {
                            path,
                            relative_path,
                            name,
                            text: text.clone(),
                            origin: ModuleOrigin::User,
                            package: package_id,
                            namespace,
                            edition,
                        },
                        hash_key,
                    ));
                } else if remember
                    && source_kind(&path).is_some()
                    && let Ok(metadata) = fs::metadata(&path)
                    && metadata.is_file()
                    && let Some(text) = crate::resident::cached_source(&path, &metadata)
                    && let Ok(mut source) = SourceFile::from_loaded_text(&path, edition, text)
                {
                    source.relative_path = relative_path;
                    source.name = name;
                    source.package = package_id;
                    source.namespace = namespace;
                    steps.push(LoadStep::Ready(source, hash_key));
                } else {
                    unread_positions.push(steps.len());
                    steps.push(LoadStep::Unread(UnreadSource {
                        path,
                        relative_path,
                        name,
                        edition,
                        package: package_id,
                        namespace,
                        hash_key,
                    }));
                }
                file_count += 1;
                if sources.len() + file_count > 4096 {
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
                    let mut source = loaded_results[index]
                        .take()
                        .expect("every unread source succeeded");
                    let LoadStep::Unread(unread) =
                        std::mem::replace(&mut steps[pos], LoadStep::LimitExceeded)
                    else {
                        unreachable!("unread_positions indexes LoadStep::Unread");
                    };
                    source.relative_path = unread.relative_path;
                    source.name = unread.name;
                    source.package = unread.package;
                    source.namespace = unread.namespace;
                    steps[pos] = LoadStep::Ready(source, unread.hash_key);
                }
            }
            for step in steps {
                match step {
                    LoadStep::Ready(source, hash_key) => {
                        if let Some((package, key)) = hash_key {
                            fetched
                                .entry(&package.id.root)
                                .or_default()
                                .insert(key, sources.len());
                        }
                        sources.push(source);
                    }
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
        // A git package must still have the content that `Tsuzuri.lock` records.
        for package in &packages {
            let Some(sha256) = &package.sha256 else {
                continue;
            };
            let mut files: std::collections::BTreeMap<String, &[u8]> = fetched
                .get(package.id.root.as_path())
                .into_iter()
                .flatten()
                .map(|(path, index)| (path.clone(), sources[*index].text.as_bytes()))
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
        sources
            .sort_by_cached_key(|source| source.relative_path.to_string_lossy().replace('\\', "/"));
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
                | crate::package::DependencySource::Registry(_) => None,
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
        let root_package = packages.iter().find(|package| package.id.root == directory);
        let root_id = root_package.map(|package| package.id.clone());
        let windows = root_package
            .map(|package| package.manifest.windows.clone())
            .unwrap_or_default();
        let macos = root_package
            .map(|package| package.manifest.macos.clone())
            .unwrap_or_default();
        // A lockfile belongs to the root manifest, which is there whenever the lockfile is.
        let root_edition = root_package.map_or(Edition::MANIFEST_DEFAULT, |package| {
            package.manifest.edition
        });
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
                edition: package.manifest.edition,
            })
            .collect();
        // The lockfile, too, is protected from outputs and keys the build cache.
        if let Some(lock) = lock {
            manifests.push(SourceFile {
                path: directory.join("Tsuzuri.lock"),
                relative_path: PathBuf::from("Tsuzuri.lock"),
                name: "Tsuzuri.lock".to_owned(),
                text: lock.text,
                origin: ModuleOrigin::User,
                package: root_id.clone(),
                namespace: String::new(),
                edition: root_edition,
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
        })
    }

    pub fn load_for_tests(input: &Path) -> Result<Self, SourceError> {
        Self::load_for_tests_with_parallelism(input, crate::parallel::Parallelism::library())
    }

    pub fn load_for_tests_with_parallelism(
        input: &Path,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        Self::load_without_entry_with(input, true, parallelism)
    }

    pub fn load_for_docs(input: &Path) -> Result<Self, SourceError> {
        Self::load_for_docs_with_parallelism(input, crate::parallel::Parallelism::library())
    }

    pub fn load_for_docs_with_parallelism(
        input: &Path,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        let mut project = Self::load_without_entry_with(input, true, parallelism)?;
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
    ) -> Result<Self, SourceError> {
        let metadata = fs::symlink_metadata(input)
            .map_err(|error| SourceError::new(input, io_error("inspect input", input, error)))?;
        if !metadata.is_dir() {
            return Self::load_with_options(input, dependencies, parallelism);
        }
        let project = Self::load_from_root_with(
            input,
            None,
            &std::collections::BTreeMap::new(),
            false,
            dependencies,
            parallelism,
        )?;
        if !project
            .sources
            .iter()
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
        Self::load_without_entry_with(input, false, parallelism)
    }

    pub fn load(input: &Path) -> Result<Self, SourceError> {
        Self::load_with_parallelism(input, crate::parallel::Parallelism::library())
    }

    pub fn load_with_parallelism(
        input: &Path,
        parallelism: crate::parallel::Parallelism,
    ) -> Result<Self, SourceError> {
        Self::load_with_options(input, true, parallelism)
    }

    pub(in crate::driver) fn load_with_options(
        input: &Path,
        dependencies: bool,
        parallelism: crate::parallel::Parallelism,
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
        }
    }

    pub fn input(&self) -> &Path {
        &self.sources[self.root].path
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

    /// The file that `span` points into: the root source for a span without a source.
    pub fn source_for_span(&self, span: Span) -> &SourceFile {
        let index = span.source.unwrap_or(self.root);
        self.sources
            .get(index)
            .unwrap_or_else(|| &self.manifests[index - self.sources.len()])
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
        let result =
            self.analyze_cached_core(cache, kind, Some(&mut *capture), contracts, reduction);
        let inputs = self.inputs();
        let texts: Vec<_> = inputs.iter().map(|input| input.text).collect();
        if let Some(index) = capture.semantic.as_mut() {
            index.retain_spelled(&texts);
        }
        result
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
                let project =
                    crate::frontend_cache::ProjectKey::new(&self.root_directory()?, kind.name())?;
                crate::frontend_cache::FrontendCache::open(&crate::cache::default_root()?, project)
            })
            .flatten();
        drop(cache_time);
        // The commands of the command line use the available cores unless `TSUZURI_THREADS` says otherwise.
        let parallelism = crate::parallel::Parallelism::command_line();
        match frontend {
            Some(mut cache) => crate::analyze_inputs_core_reduced(
                &inputs,
                None,
                Some(&mut cache),
                parallelism,
                capture,
                contracts,
                reduction,
            ),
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
            })
            .collect()
    }

    /// The project with its own sources read with `edition` (A22 `--edition`). A project with a
    /// manifest names its edition there, so `--edition` is an error for it.
    pub fn with_edition(mut self, edition: crate::syntax::Edition) -> Result<Self, SourceError> {
        if let Some(package) = &self.root_package {
            return Err(SourceError::new(
                &package.root.join("Tsuzuri.toml"),
                driver_error_of(
                    DiagnosticKind::EditionOptionWithManifest,
                    "--edition cannot be used in a project that has a Tsuzuri.toml; set 'edition' there",
                ),
            ));
        }
        for source in &mut self.sources {
            if source.origin == ModuleOrigin::User {
                source.edition = edition;
            }
        }
        Ok(self)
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
            .map(|source| {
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
            })
            .collect()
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
    /// without a manifest.
    pub fn audit(
        &self,
        module: &CheckedModule,
        name: &str,
    ) -> Result<(crate::capabilities::Report, Vec<Diagnostic>), Diagnostic> {
        let sources = self.source_infos();
        let analysis = crate::capabilities::analyze(module, &sources)?;
        let texts: Vec<&str> = self
            .sources
            .iter()
            .map(|source| source.text.as_str())
            .collect();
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
