//! `tsuzuri fetch` and `tsuzuri publish`, the only commands that run `git` or `curl` or
//! use the network.
//!
//! A git dependency names one commit; a registry dependency names a version that
//! the registry index maps to a commit. The fetcher downloads each commit into a
//! temporary bare repository, lists it with `ls-tree`, reads the package files with
//! `cat-file --batch`, and writes them itself into the package store as
//! `<cache root>/packages/git/<content sha256>/`, so git never checks out a
//! working tree (no hooks, filters, symbolic links, or submodules). The other
//! commands read only `Tsuzuri.lock` and the store.
//!
//! A `.tzlib` url dependency and a registry version that is published as a `.tzlib` name one
//! file (E29). The fetcher reads a `file:///` url itself and downloads an `https://` url with
//! curl, verifies the file as every `.tzlib` (`tzlib::Archive`), compares its content hash with
//! the one that the manifest or the index states, and only then unpacks it into the package
//! store as `<cache root>/packages/tzlib/<content sha256>/`.
//!
//! Registry versions are chosen by minimal version selection: every requirement
//! reachable from the graph, including those of versions that end up unselected,
//! takes part, and each compatibility series of a package gets the newest of its required
//! minimum versions. Requirements of different series of one name are different packages of
//! the build (E30): each is selected, downloaded, and locked on its own.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::driver::{PackageRequest, Resolution, SourceError, TemporaryDirectory};
use crate::package::{DependencySource, IndexEntry, IndexEntrySource, LockEntry, LockKey, Version};
use crate::syntax::MAX_SOURCE_BYTES;

/// The most bytes that `git ls-tree` may print for one package or index.
const MAX_TREE_LISTING: u64 = 64 << 20;
/// The most packages and package versions that registry resolution visits.
const MAX_REGISTRY_PACKAGES: usize = 1024;
const MAX_REGISTRY_VERSIONS: usize = 16384;

/// Whether a package fetched from `parent_url` (`None` for the root package and
/// path dependencies) may depend on `url`: a package fetched over https cannot
/// make the build read the local repositories that a `file:///` url names.
pub fn url_allowed(parent_url: Option<&str>, url: &str) -> bool {
    !(parent_url.is_some_and(|parent| parent.starts_with("https://"))
        && url.starts_with("file:///"))
}

/// Checks that a standalone `.tzlib` input to `tsuzuri fetch` is safe to write a `Tsuzuri.lock`
/// beside (GA40 D1): rejects directories that hold a `Tsuzuri.toml`, and directories with another
/// `.tzlib` when any `.tzlib` there requires a lockfile (registry version or `.tzlib` url deps).
fn check_standalone_tzlib(input: &Path) -> Result<(), SourceError> {
    if !fs::symlink_metadata(input).is_ok_and(|metadata| metadata.is_file()) {
        return Ok(());
    }
    let archive = crate::tzlib::Archive::read(input, Span::default())
        .map_err(|error| SourceError::new(input, error))?;
    let parent = input
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if fs::symlink_metadata(parent.join("Tsuzuri.toml")).is_ok() {
        return Err(SourceError::new(
            input,
            Diagnostic::of(
                DiagnosticKind::UsageError,
                "a Tsuzuri.toml exists in the same directory; run tsuzuri fetch on the directory instead",
                Span::default(),
            ),
        ));
    }
    let canonical_input = fs::canonicalize(input).unwrap_or_else(|_| input.to_path_buf());
    let mut input_needs_lock = archive_needs_lock(input, &archive, &mut BTreeSet::new())?;
    let entries = fs::read_dir(parent).map_err(|error| {
        SourceError::new(
            parent,
            Diagnostic::of(
                DiagnosticKind::PackageFilesUnreadable,
                format!("cannot read directory '{}': {error}", parent.display()),
                Span::default(),
            ),
        )
    })?;
    let mut other_tzlib = false;
    for entry in entries {
        let entry = entry.map_err(|error| {
            SourceError::new(
                parent,
                Diagnostic::of(
                    DiagnosticKind::PackageFilesUnreadable,
                    format!("cannot read directory '{}': {error}", parent.display()),
                    Span::default(),
                ),
            )
        })?;
        let path = entry.path();
        if !crate::tzlib::is_archive(&path)
            || !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file())
        {
            continue;
        }
        if fs::canonicalize(&path).unwrap_or_else(|_| path.clone()) == canonical_input {
            continue;
        }
        other_tzlib = true;
        if !input_needs_lock {
            let other = crate::tzlib::Archive::read(&path, Span::default())
                .map_err(|error| SourceError::new(&path, error))?;
            if archive_needs_lock(&path, &other, &mut BTreeSet::new())? {
                input_needs_lock = true;
            }
        }
    }
    if other_tzlib && input_needs_lock {
        return Err(SourceError::new(
            input,
            Diagnostic::of(
                DiagnosticKind::UsageError,
                "another .tzlib exists in the same directory and requires a Tsuzuri.lock; place each .tzlib that needs a lockfile in its own directory",
                Span::default(),
            ),
        ));
    }
    Ok(())
}

/// Returns whether `archive` at `path` directly or transitively (through path `.tzlib`
/// dependencies) declares a registry version or `.tzlib` url dependency that requires a lockfile.
fn archive_needs_lock(
    path: &Path,
    archive: &crate::tzlib::Archive,
    visited: &mut BTreeSet<PathBuf>,
) -> Result<bool, SourceError> {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical) {
        return Ok(false);
    }
    let Some(manifest) = archive
        .files
        .get("Tsuzuri.toml")
        .and_then(|text| crate::package::parse_manifest(text, 0).ok())
    else {
        return Ok(false);
    };
    if manifest.dependencies.values().any(|dependency| {
        matches!(
            dependency.source,
            DependencySource::Registry(_) | DependencySource::Tzlib { .. }
        )
    }) {
        return Ok(true);
    }
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    for dependency in manifest.dependencies.values() {
        let DependencySource::Path(relative) = &dependency.source else {
            continue;
        };
        if !crate::tzlib::has_extension(relative) {
            continue;
        }
        let dep_path = parent.join(relative);
        if !crate::tzlib::is_archive(&dep_path)
            || !fs::symlink_metadata(&dep_path).is_ok_and(|metadata| metadata.is_file())
        {
            continue;
        }
        let dep_archive = crate::tzlib::Archive::read(&dep_path, Span::default())
            .map_err(|error| SourceError::new(&dep_path, error))?;
        if archive_needs_lock(&dep_path, &dep_archive, visited)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Downloads the git, registry, and `.tzlib` url dependencies of the package graph in
/// `directory` (or standalone `.tzlib` file, GA40) into the package store and writes
/// `Tsuzuri.lock` once the whole graph resolves.
pub fn fetch(directory: &Path) -> Result<(), SourceError> {
    if crate::tzlib::is_archive(directory) {
        check_standalone_tzlib(directory)?;
    }
    let lock = crate::driver::read_lockfile(directory)?;
    let mut fetcher = Fetcher::new(
        lock.as_ref()
            .map(|lock| lock.entries.clone())
            .unwrap_or_default(),
        crate::driver::lockfile_path(directory),
    );
    // The first walk downloads git packages and collects version requirements; once
    // the versions are selected and downloaded, the second walk checks the whole graph.
    let packages =
        crate::driver::load_packages(directory, &mut |request| fetcher.resolve(request))?;
    if !fetcher.requirements.is_empty() {
        let root = fs::canonicalize(directory).unwrap_or_default();
        let root = packages
            .iter()
            .find(|package| package.id.root == root)
            .expect("the walk loads the root package first");
        // E29: a `.tzlib` that the root package names stands for the version requirements of
        // its name, so the registry is not asked about that name.
        let provided: BTreeSet<&str> = root
            .dependency_roots
            .iter()
            .filter_map(|(_, dependency)| {
                packages
                    .iter()
                    .find(|package| package.tzlib && package.id.root == *dependency)
            })
            .map(|package| package.manifest.name.as_str())
            .collect();
        fetcher.select(
            &root.id.root.join("Tsuzuri.toml"),
            &root.manifest,
            &provided,
        )?;
        crate::driver::load_packages(directory, &mut |request| fetcher.resolve(request))?;
    }
    write_lock(
        &fetcher.lock_path,
        &fetcher.new,
        lock.as_ref().map(|lock| lock.text.as_str()),
    )
}

/// Validates the package in `directory` for publication and returns the entry of
/// `index/<name>.json` that names its commit `rev` of `url`. The commit's package
/// files must equal the directory's. It changes no registry.
pub fn publish(directory: &Path, url: &str, rev: &str) -> Result<String, SourceError> {
    let manifest_path = directory.join("Tsuzuri.toml");
    let (name, version, dependencies) = publication(&manifest_path)?;
    let location = Location {
        manifest: manifest_path.clone(),
        span: Span::default(),
    };
    let local = package_sha256(directory).ok_or_else(|| {
        location.error(
            DiagnosticKind::PackageFilesUnreadable,
            format!("cannot read the package files of {}", directory.display()),
        )
    })?;
    let mut fetcher = Fetcher::new(BTreeMap::new(), directory.join("Tsuzuri.lock"));
    let store = fetcher.store(&location)?;
    fetcher.check_git(&location)?;
    let download = download(&store, &name, url, rev, &location)?;
    let sha256 = download.sha256.clone();
    download.commit(&store)?;
    if sha256 != local {
        return Err(location.error(DiagnosticKind::PublishedPackageMismatch,
            format!(
                "the package in {} does not match {url} at {rev} (sha256 {local} here, {sha256} in the commit); commit and push the package, then publish that commit",
                directory.display()
            ),
        ));
    }
    Ok(crate::package::render_index_entry(
        version,
        &IndexEntry {
            source: IndexEntrySource::Git {
                git: url.to_owned(),
                rev: rev.to_owned(),
            },
            sha256,
            dependencies,
        },
    ))
}

/// Validates the package of `project` for publication as a `.tzlib` and returns the entry of
/// `index/<name>.json` that names the file at `url` (E29). `input` is the package directory
/// or its `.tzlib`, which `project` was loaded from and the caller has analyzed, with the
/// sources for other targets parsed (E31, `Project::parse_inactive_sources`). The content
/// hash is that of the `.tzlib` that `tsuzuri build --emit tzlib` writes for the package, and
/// the file `built`, when given, must have it. It changes no registry and downloads nothing.
pub fn publish_tzlib(
    input: &Path,
    project: &crate::driver::Project,
    built: Option<&Path>,
    url: &str,
) -> Result<String, SourceError> {
    let manifest_path = input.join("Tsuzuri.toml");
    let (_, version, dependencies) = publication(&manifest_path)?;
    let at_manifest = |error| SourceError::new(&manifest_path, error);
    let bytes = crate::tzlib::package(project).map_err(at_manifest)?;
    let sha256 = crate::tzlib::Archive::decode(&bytes, Span::default())
        .map_err(at_manifest)?
        .content_sha256;
    if let Some(built) = built {
        let found = crate::tzlib::Archive::read(built, Span::default())
            .map_err(|error| SourceError::new(built, error))?
            .content_sha256;
        if found != sha256 {
            return Err(SourceError::new(
                built,
                Diagnostic::of(
                    DiagnosticKind::PublishedPackageMismatch,
                    format!(
                        "the package in {} does not match {} (sha256 {sha256} here, {found} in the file); build the file again with tsuzuri build --emit tzlib, then publish it",
                        input.display(),
                        built.display()
                    ),
                    Span::default(),
                ),
            ));
        }
    }
    Ok(crate::package::render_index_entry(
        version,
        &IndexEntry {
            source: IndexEntrySource::Tzlib {
                url: url.to_owned(),
            },
            sha256,
            dependencies,
        },
    ))
}

/// What `tsuzuri publish` requires of the manifest at `path`, whatever the index entry names:
/// a version in `MAJOR.MINOR.PATCH` form, version requirements as the only dependencies, and
/// no `[native]`. Returns the package name, the version, and the requirements of the entry.
type Publication = (String, Version, BTreeMap<String, Vec<Version>>);

fn publication(path: &Path) -> Result<Publication, SourceError> {
    // The manifest of a `.tzlib` is a file inside it.
    let text = crate::driver::read_source_text(path)
        .or_else(|error| crate::tzlib::member_text(path).ok_or(error))
        .map_err(|error| SourceError::new(path, error))?;
    let manifest =
        crate::package::parse_manifest(&text, 0).map_err(|error| SourceError::new(path, error))?;
    let version = Version::parse(&manifest.version).ok_or_else(|| {
        SourceError::new(
            path,
            Diagnostic::of(DiagnosticKind::InvalidPublishVersion,
                "a published package needs [package] version in MAJOR.MINOR.PATCH form without leading zeros, such as \"1.2.3\"",
                manifest.spans.version,
            ),
        )
    })?;
    let mut dependencies: BTreeMap<String, Vec<Version>> = BTreeMap::new();
    // E30 / E34: the index names the package of each entry, not its key, with one version per
    // compatibility series of each package.
    let mut keys = BTreeMap::<(&str, (u64, u64)), &str>::new();
    for (name, dependency) in &manifest.dependencies {
        let DependencySource::Registry(requirement) = dependency.source else {
            return Err(SourceError::new(
                path,
                Diagnostic::of(
                    DiagnosticKind::PublishNonRegistryDependency,
                    format!(
                        "a published package can depend only on registry packages; '{name}' is {} dependency",
                        other_kind(&dependency.source)
                    ),
                    dependency.span,
                ),
            ));
        };
        if let Some(first) = keys.insert(
            (dependency.package.as_str(), requirement.series()),
            name.as_str(),
        ) {
            return Err(SourceError::new(
                path,
                Diagnostic::of(
                    DiagnosticKind::IncompatibleDependencyVersions,
                    format!(
                        "a published package can require one version of each series of a package; '{first}' and '{name}' both require the same series of '{}'",
                        dependency.package
                    ),
                    dependency.span,
                ),
            ));
        }
        dependencies
            .entry(dependency.package.clone())
            .or_default()
            .push(requirement);
    }
    for versions in dependencies.values_mut() {
        versions.sort();
    }
    if let Some((_, span)) = &manifest.native {
        return Err(SourceError::new(
            path,
            Diagnostic::of(
                DiagnosticKind::NativeLinkSettingNotAllowed,
                "a published package cannot declare [native] link settings",
                *span,
            ),
        ));
    }
    Ok((manifest.name, version, dependencies))
}

/// How a message names a dependency that is not a version requirement.
fn other_kind(source: &DependencySource) -> &'static str {
    match source {
        DependencySource::Tzlib { .. } => "a .tzlib url",
        _ => "a path or git",
    }
}

/// Where a diagnostic about a fetched package points: a manifest and a line in it.
#[derive(Clone)]
struct Location {
    manifest: PathBuf,
    span: Span,
}

impl Location {
    fn of(request: &PackageRequest<'_>) -> Self {
        Self {
            manifest: request.manifest.to_owned(),
            span: request.span,
        }
    }

    fn error(&self, kind: DiagnosticKind, message: String) -> SourceError {
        SourceError::new(&self.manifest, Diagnostic::of(kind, message, self.span))
    }
}

/// A version requirement of the registry graph and the package that states it.
#[derive(Clone)]
struct Requirement {
    name: String,
    version: Version,
    /// `app` for a manifest in the graph, or `name version` for an index entry.
    by: String,
    /// The manifest line that starts this chain of requirements.
    location: Location,
}

struct Fetcher {
    /// The entries of the existing `Tsuzuri.lock`.
    old: BTreeMap<LockKey, LockEntry>,
    /// The git, registry, and `.tzlib` url packages of the graph, recorded as they resolve.
    new: BTreeMap<LockKey, LockEntry>,
    lock_path: PathBuf,
    store: Option<PathBuf>,
    git_checked: bool,
    /// The version requirements of the graph's manifests, from the first walk.
    requirements: Vec<Requirement>,
    /// Whether [`Fetcher::select`] ran: `new` then has the selected registry versions.
    selected: bool,
}

impl Fetcher {
    fn new(old: BTreeMap<LockKey, LockEntry>, lock_path: PathBuf) -> Self {
        Self {
            old,
            new: BTreeMap::new(),
            lock_path,
            store: None,
            git_checked: false,
            requirements: Vec::new(),
            selected: false,
        }
    }

    fn resolve(&mut self, request: &PackageRequest<'_>) -> Result<Option<Resolution>, SourceError> {
        match request.source {
            DependencySource::Git { url, rev } => self.resolve_git(request, url, rev).map(Some),
            DependencySource::Tzlib { url, sha256 } => {
                self.resolve_tzlib(request, url, sha256).map(Some)
            }
            DependencySource::Registry(requirement) => {
                if !self.selected {
                    self.requirements.push(Requirement {
                        name: request.name.to_owned(),
                        version: *requirement,
                        by: request.parent.to_owned(),
                        location: Location::of(request),
                    });
                    return Ok(None);
                }
                // E30: the version that was selected for the requirement's series of the name.
                let entry = self
                    .new
                    .get(&(request.name.to_owned(), Some(requirement.series())))
                    .filter(|entry| {
                        entry
                            .version
                            .is_some_and(|version| version.satisfies(*requirement))
                    })
                    .ok_or_else(|| {
                        Location::of(request).error(
                            DiagnosticKind::RegistryDependencyNotSelected,
                            format!(
                                "registry dependency '{}' was not selected; run tsuzuri fetch again",
                                request.name
                            ),
                        )
                    })?;
                Ok(Some(Resolution {
                    root: self.store_path(entry),
                    sha256: entry.sha256.clone(),
                    version: entry.version,
                }))
            }
            DependencySource::Path(_) => unreachable!("the walk resolves path dependencies itself"),
        }
    }

    fn store_path(&self, entry: &LockEntry) -> PathBuf {
        self.store
            .as_ref()
            .expect("the store opens before any package resolves")
            .join(entry.source.store_directory())
            .join(&entry.sha256)
    }

    fn resolve_git(
        &mut self,
        request: &PackageRequest<'_>,
        url: &str,
        rev: &str,
    ) -> Result<Resolution, SourceError> {
        let location = Location::of(request);
        if !url_allowed(request.parent_url, url) {
            return Err(location.error(
                DiagnosticKind::FileUrlAfterHttps,
                format!(
                    "package '{}' was fetched over https and cannot use the file:// url of '{}'",
                    request.parent, request.name
                ),
            ));
        }
        let store = self.store(&location)?;
        let key = (request.name.to_owned(), None);
        // The graph walk guarantees one url and rev per name.
        if let Some(entry) = self.new.get(&key) {
            return Ok(Resolution {
                root: store.join("git").join(&entry.sha256),
                sha256: entry.sha256.clone(),
                version: None,
            });
        }
        let old = self
            .old
            .get(&key)
            .filter(|entry| {
                matches!(&entry.source, IndexEntrySource::Git { git, rev: locked } if git == url && locked == rev)
                    && entry.version.is_none()
            })
            .cloned();
        if let Some(old) = &old {
            let root = store.join("git").join(&old.sha256);
            if store_sha256(&root).as_deref() == Some(old.sha256.as_str()) {
                self.new.insert(key, old.clone());
                return Ok(Resolution {
                    root,
                    sha256: old.sha256.clone(),
                    version: None,
                });
            }
        }
        self.check_git(&location)?;
        let download = download(&store, request.name, url, rev, &location)?;
        if let Some(old) = &old
            && old.sha256 != download.sha256
        {
            return Err(SourceError::new(
                &self.lock_path,
                Diagnostic::of(
                    DiagnosticKind::LockfileChecksumMismatch,
                    format!(
                        "git dependency '{}' at rev {rev} has sha256 {} but Tsuzuri.lock records {}; remove its entry only if you trust the new content",
                        request.name, download.sha256, old.sha256
                    ),
                    Span::default(),
                ),
            ));
        }
        let sha256 = download.sha256.clone();
        let root = download.commit(&store)?;
        self.new.insert(
            key,
            LockEntry {
                source: IndexEntrySource::Git {
                    git: url.to_owned(),
                    rev: rev.to_owned(),
                },
                sha256: sha256.clone(),
                version: None,
            },
        );
        Ok(Resolution {
            root,
            sha256,
            version: None,
        })
    }

    /// The `.tzlib` that a dependency names by url and content hash (E29): downloaded unless
    /// the package store already holds that content.
    fn resolve_tzlib(
        &mut self,
        request: &PackageRequest<'_>,
        url: &str,
        sha256: &str,
    ) -> Result<Resolution, SourceError> {
        let location = Location::of(request);
        if !url_allowed(request.parent_url, url) {
            return Err(location.error(
                DiagnosticKind::FileUrlAfterHttps,
                format!(
                    "package '{}' was fetched over https and cannot use the file:// url of '{}'",
                    request.parent, request.name
                ),
            ));
        }
        let store = open_store(crate::tzlib::EXTENSION, &location)?;
        let root = store.join(crate::tzlib::EXTENSION).join(sha256);
        // The graph walk guarantees one url and content hash per name.
        if let std::collections::btree_map::Entry::Vacant(entry) =
            self.new.entry((request.name.to_owned(), None))
        {
            if store_sha256(&root).as_deref() != Some(sha256) {
                let archive = download_tzlib(&store, url, &location)?;
                if archive.content_sha256 != sha256 {
                    return Err(location.error(
                        DiagnosticKind::TzlibChecksumMismatch,
                        format!(
                            "the .tzlib at {url} has the content sha256 {} but the dependency '{}' states {sha256}; change the sha256 only if you trust the new content",
                            archive.content_sha256, request.name
                        ),
                    ));
                }
                archive
                    .materialize_in_store(&store)
                    .map_err(|error| SourceError::new(&store, error))?;
            }
            entry.insert(LockEntry {
                source: IndexEntrySource::Tzlib {
                    url: url.to_owned(),
                },
                sha256: sha256.to_owned(),
                version: None,
            });
        }
        Ok(Resolution {
            root,
            sha256: sha256.to_owned(),
            version: None,
        })
    }

    /// Selects a version of each registry package with the root's `[registry]`,
    /// downloads it, and checks it against its index entry. The names in `provided` are
    /// packages that the root package gives as a `.tzlib` (E29): the index is not asked about
    /// them, whichever version states the requirement.
    fn select(
        &mut self,
        manifest: &Path,
        root: &crate::package::Manifest,
        provided: &BTreeSet<&str>,
    ) -> Result<(), SourceError> {
        let first = self.requirements[0].clone();
        let registry = root.registry.as_ref().ok_or_else(|| {
            first.location.error(DiagnosticKind::RegistryIndexMissing,
                format!(
                    "registry dependency '{}' needs a [registry] index in the root package's Tsuzuri.toml",
                    first.name
                ),
            )
        })?;
        let at_registry = Location {
            manifest: manifest.to_owned(),
            span: registry.span,
        };
        let store = self.store(&at_registry)?;
        self.check_git(&at_registry)?;
        let mut index = Index::open(&store, registry, at_registry)?;
        let mut required = BTreeMap::<String, Vec<Requirement>>::new();
        let mut visited = BTreeSet::new();
        let mut queue = self.requirements.clone();
        while !queue.is_empty() {
            index.load(queue.iter().map(|requirement| requirement.name.as_str()))?;
            for requirement in std::mem::take(&mut queue) {
                let name = requirement.name.clone();
                let version = requirement.version;
                let Some(versions) = index.entries.get(&name) else {
                    return Err(requirement.location.error(
                        DiagnosticKind::RegistryPackageMissing,
                        format!("the registry index has no package '{name}'"),
                    ));
                };
                let Some(entry) = versions.get(&version) else {
                    return Err(requirement.location.error(DiagnosticKind::RegistryVersionMissing,
                        format!(
                            "the registry index has no version {version} of '{name}' (required by {})",
                            requirement.by
                        ),
                    ));
                };
                if visited.insert((name.clone(), version)) {
                    queue.extend(
                        entry
                            .dependencies
                            .iter()
                            .filter(|(dependency, _)| !provided.contains(dependency.as_str()))
                            .flat_map(|(dependency, minimums)| {
                                let by = format!("{name} {version}");
                                let location = requirement.location.clone();
                                minimums.iter().map(move |minimum| Requirement {
                                    name: dependency.clone(),
                                    version: *minimum,
                                    by: by.clone(),
                                    location: location.clone(),
                                })
                            }),
                    );
                }
                required.entry(name).or_default().push(requirement);
                if required.len() > MAX_REGISTRY_PACKAGES || visited.len() > MAX_REGISTRY_VERSIONS {
                    return Err(self.requirements[0].location.error(DiagnosticKind::RegistryResolutionLimit,
                        format!(
                            "registry resolution exceeds {MAX_REGISTRY_PACKAGES} packages or {MAX_REGISTRY_VERSIONS} package versions"
                        ),
                    ));
                }
            }
        }
        // Each package series (a name and a compatibility range) gets the newest of its
        // required minimum versions, counting the requirements of every visited version
        // as minimal version selection does. Only the edges of the selected versions
        // decide which series the build needs, and each of them is a package of its own
        // (E30), so requirements of different series never conflict.
        let mut newest = BTreeMap::<(&str, (u64, u64)), Version>::new();
        for (name, requirements) in &required {
            for requirement in requirements {
                let slot = newest
                    .entry((name.as_str(), requirement.version.series()))
                    .or_insert(requirement.version);
                if requirement.version > *slot {
                    *slot = requirement.version;
                }
            }
        }
        let mut reached = BTreeMap::<(String, (u64, u64)), Requirement>::new();
        let mut pending: Vec<Requirement> = self.requirements.iter().rev().cloned().collect();
        while let Some(requirement) = pending.pop() {
            let series = requirement.version.series();
            let version = newest[&(requirement.name.as_str(), series)];
            if reached.contains_key(&(requirement.name.clone(), series)) {
                continue;
            }
            let entry = &index.entries[&requirement.name][&version];
            pending.extend(
                entry
                    .dependencies
                    .iter()
                    .rev()
                    .filter(|(dependency, _)| !provided.contains(dependency.as_str()))
                    .flat_map(|(dependency, minimums)| {
                        let by = format!("{} {version}", requirement.name);
                        let location = requirement.location.clone();
                        minimums.iter().rev().map(move |minimum| Requirement {
                            name: dependency.clone(),
                            version: *minimum,
                            by: by.clone(),
                            location: location.clone(),
                        })
                    }),
            );
            reached.insert((requirement.name.clone(), series), requirement);
        }
        for ((name, series), first) in &reached {
            let version = newest[&(name.as_str(), *series)];
            let entry = &index.entries[name][&version];
            self.fetch_registry_package(&store, &index.url, name, version, entry, &first.location)?;
        }
        self.selected = true;
        Ok(())
    }

    fn fetch_registry_package(
        &mut self,
        store: &Path,
        index: &str,
        name: &str,
        version: Version,
        entry: &IndexEntry,
        location: &Location,
    ) -> Result<(), SourceError> {
        if !url_allowed(Some(index), entry.source.url()) {
            return Err(location.error(DiagnosticKind::FileUrlAfterHttps,
                format!(
                    "the registry index was fetched over https and cannot use the file:// url of '{name}'"
                ),
            ));
        }
        let key = (name.to_owned(), Some(version.series()));
        if let Some(old) = self
            .old
            .get(&key)
            .filter(|old| old.version == Some(version))
            && old.sha256 != entry.sha256
        {
            return Err(SourceError::new(
                &self.lock_path,
                Diagnostic::of(
                    DiagnosticKind::LockfileChecksumMismatch,
                    format!(
                        "registry package '{name}' {version} has sha256 {} in the registry index but Tsuzuri.lock records {}; remove its entry only if you trust the new content",
                        entry.sha256, old.sha256
                    ),
                    Span::default(),
                ),
            ));
        }
        let mut root = store
            .join(entry.source.store_directory())
            .join(&entry.sha256);
        if store_sha256(&root).as_deref() != Some(entry.sha256.as_str()) {
            let mismatch = |at: &str, found: &str| {
                location.error(DiagnosticKind::RegistryChecksumMismatch,
                    format!(
                        "registry package '{name}' {version} at {at} has sha256 {found} but the registry index records {}",
                        entry.sha256
                    ),
                )
            };
            root = match &entry.source {
                IndexEntrySource::Git { git, rev } => {
                    self.check_git(location)?;
                    let download = download(store, name, git, rev, location)?;
                    if download.sha256 != entry.sha256 {
                        return Err(mismatch(rev, &download.sha256));
                    }
                    download.commit(store)?
                }
                IndexEntrySource::Tzlib { url } => {
                    let store = open_store(crate::tzlib::EXTENSION, location)?;
                    let archive = download_tzlib(&store, url, location)?;
                    if archive.content_sha256 != entry.sha256 {
                        return Err(mismatch(url, &archive.content_sha256));
                    }
                    archive
                        .materialize_in_store(&store)
                        .map_err(|error| SourceError::new(&store, error))?
                }
            };
        }
        // The index lists the package's own requirements; the commit must agree.
        let mismatch = |detail: String| {
            location.error(DiagnosticKind::RegistryEntryMismatch,
                format!(
                    "registry package '{name}' {version} does not match its registry index entry ({detail})"
                ),
            )
        };
        let manifest = crate::driver::read_source_text(&root.join("Tsuzuri.toml"))
            .ok()
            .and_then(|text| crate::package::parse_manifest(&text, 0).ok())
            .ok_or_else(|| mismatch("its Tsuzuri.toml is not valid".to_owned()))?;
        if manifest.name != name {
            return Err(mismatch(format!("its package name is '{}'", manifest.name)));
        }
        if manifest.version != version.to_string() {
            return Err(mismatch(format!("its version is \"{}\"", manifest.version)));
        }
        // E30 / E34: by the package that each entry names, as the index lists them, grouped by
        // compatibility series in ascending version order.
        let mut dependencies: BTreeMap<String, Vec<Version>> = BTreeMap::new();
        let mut series_seen = BTreeSet::new();
        for (dependency, declared) in &manifest.dependencies {
            let DependencySource::Registry(requirement) = declared.source else {
                return Err(mismatch(format!(
                    "'{dependency}' is {} dependency",
                    other_kind(&declared.source)
                )));
            };
            if !series_seen.insert((declared.package.as_str(), requirement.series())) {
                return Err(mismatch(
                    "it requires two versions of one package series".to_owned(),
                ));
            }
            dependencies
                .entry(declared.package.clone())
                .or_default()
                .push(requirement);
        }
        for versions in dependencies.values_mut() {
            versions.sort();
        }
        if dependencies != entry.dependencies {
            return Err(mismatch("its dependencies differ".to_owned()));
        }
        self.new.insert(
            key,
            LockEntry {
                source: entry.source.clone(),
                sha256: entry.sha256.clone(),
                version: Some(version),
            },
        );
        Ok(())
    }

    /// The package store with its directory of git packages, opened on first use.
    fn store(&mut self, location: &Location) -> Result<PathBuf, SourceError> {
        if let Some(store) = &self.store {
            return Ok(store.clone());
        }
        let store = open_store("git", location)?;
        self.store = Some(store.clone());
        Ok(store)
    }

    fn check_git(&mut self, location: &Location) -> Result<(), SourceError> {
        if self.git_checked {
            return Ok(());
        }
        let found = git_command()
            .arg("--version")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .split_whitespace()
                    .nth(2)
                    .map(str::to_owned)
            });
        let supported = found.as_deref().is_some_and(|version| {
            let mut parts = version.split('.').map(str::parse::<u64>);
            matches!((parts.next(), parts.next()), (Some(Ok(major)), Some(Ok(minor))) if (major, minor) >= (2, 32))
        });
        if !supported {
            return Err(location.error(
                DiagnosticKind::GitVersionUnsupported,
                format!(
                    "git 2.32 or later is required to fetch git dependencies (found: {})",
                    found.as_deref().unwrap_or("none")
                ),
            ));
        }
        self.git_checked = true;
        Ok(())
    }
}

/// A registry index: one commit of a git repository whose `index/<name>.json`
/// files list the published versions of each package.
struct Index {
    url: String,
    repository: Repository,
    location: Location,
    /// The index files by package name.
    files: BTreeMap<String, TreeEntry>,
    entries: BTreeMap<String, BTreeMap<Version, IndexEntry>>,
    _temporary: TemporaryDirectory,
}

impl Index {
    fn open(
        store: &Path,
        registry: &crate::package::Registry,
        location: Location,
    ) -> Result<Self, SourceError> {
        let rev = registry.rev.as_deref().unwrap_or("HEAD");
        let failed = |command: &str, detail: String| {
            location.error(DiagnosticKind::GitCommandFailed,
                format!(
                    "git {command} of the registry index {} at {rev} failed: {detail}; check the url, the commit id, and network access",
                    registry.index
                ),
            )
        };
        let temporary =
            TemporaryDirectory::new(store).map_err(|error| SourceError::new(store, error))?;
        let repository = Repository::create(&temporary, &registry.index)?;
        repository.init().map_err(|detail| failed("init", detail))?;
        repository
            .run(&[
                "fetch",
                "--quiet",
                "--depth=1",
                "--no-tags",
                "--no-recurse-submodules",
                &registry.index,
                rev,
            ])
            .map_err(|detail| failed("fetch", detail))?;
        let listing = repository
            .output(
                &["ls-tree", "-z", "-l", "--full-tree", "FETCH_HEAD", "index/"],
                MAX_TREE_LISTING,
            )
            .map_err(|failure| match failure {
                Failure::Git(detail) => failed("ls-tree", detail),
                Failure::TooLarge => location.error(
                    DiagnosticKind::RegistryIndexTooLarge,
                    "the registry index has a listing larger than 64 MiB".to_owned(),
                ),
            })?;
        let mut files = BTreeMap::new();
        for record in listing
            .split(|byte| *byte == 0)
            .filter(|record| !record.is_empty())
        {
            let text = String::from_utf8_lossy(record);
            let Some((fields, path)) = text.split_once('\t') else {
                continue;
            };
            let fields: Vec<&str> = fields
                .split(' ')
                .filter(|field| !field.is_empty())
                .collect();
            let name = path
                .strip_prefix("index/")
                .and_then(|file| file.strip_suffix(".json"))
                .filter(|name| crate::package::namespace(name, Span::default()).is_ok());
            let (Some(name), ["100644" | "100755", "blob", oid, size]) = (name, &fields[..]) else {
                continue;
            };
            let Ok(size) = size.parse() else {
                continue;
            };
            files.insert(
                name.to_owned(),
                TreeEntry {
                    path: path.to_owned(),
                    oid: (*oid).to_owned(),
                    size,
                },
            );
        }
        Ok(Self {
            url: registry.index.clone(),
            repository,
            location,
            files,
            entries: BTreeMap::new(),
            _temporary: temporary,
        })
    }

    /// Reads and checks the index files of `names` that are not read yet.
    fn load<'a>(&mut self, names: impl Iterator<Item = &'a str>) -> Result<(), SourceError> {
        let names: BTreeSet<&str> = names
            .filter(|name| !self.entries.contains_key(*name))
            .filter(|name| self.files.contains_key(*name))
            .collect();
        let mut wanted = Vec::new();
        for name in &names {
            let file = &self.files[*name];
            if file.size > crate::package::MAX_PACKAGE_FILE_BYTES as u64 {
                return Err(self.location.error(
                    DiagnosticKind::RegistryIndexTooLarge,
                    format!("the registry index file for '{name}' exceeds 1 MiB"),
                ));
            }
            wanted.push(TreeEntry {
                path: file.path.clone(),
                oid: file.oid.clone(),
                size: file.size,
            });
        }
        let blobs = self.repository.read_blobs(&wanted).map_err(|detail| {
            self.location.error(
                DiagnosticKind::GitCommandFailed,
                format!(
                    "git cat-file of the registry index {} failed: {detail}",
                    self.url
                ),
            )
        })?;
        for (name, bytes) in names.into_iter().zip(blobs) {
            let versions = String::from_utf8(bytes)
                .map_err(|_| "not UTF-8".to_owned())
                .and_then(|text| crate::package::parse_index(name, &text))
                .map_err(|detail| {
                    self.location.error(DiagnosticKind::RegistryIndexInvalid,
                        format!(
                            "the registry index file for '{name}' is invalid ({detail}); fix index/{name}.json in the registry index"
                        ),
                    )
                })?;
            self.entries.insert(name.to_owned(), versions);
        }
        Ok(())
    }
}

/// The package store, created after the build cache marks its root, with its directory for the
/// packages of `kind`: `git`, or `tzlib` for unpacked `.tzlib` files.
fn open_store(kind: &str, location: &Location) -> Result<PathBuf, SourceError> {
    let root = crate::cache::default_root().ok_or_else(|| {
        location.error(
            DiagnosticKind::PackageStoreUnavailable,
            "no package store is available; set TSUZURI_CACHE_DIR and run tsuzuri fetch".to_owned(),
        )
    })?;
    let unusable = |detail: String| {
        SourceError::new(
            Path::new("<command line>"),
            Diagnostic::of(
                DiagnosticKind::PackageStoreUnusable,
                format!(
                    "cannot use the cache directory {} for packages ({detail}); set TSUZURI_CACHE_DIR to an empty or Tsuzuri cache directory",
                    root.display()
                ),
                Span::default(),
            ),
        )
    };
    crate::cache::open_package_store(&root, kind).map_err(unusable)
}

fn io_error(action: &str, path: &Path, error: io::Error) -> SourceError {
    SourceError::new(
        path,
        Diagnostic::of(
            DiagnosticKind::IoFailure,
            format!("cannot {action} '{}': {error}", path.display()),
            Span::default(),
        ),
    )
}

/// A `git` command that ignores the user's and the system's configuration and
/// every `GIT_*` variable, and never prompts for credentials.
pub(crate) fn git_command() -> Command {
    let mut command = Command::new("git");
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("GIT_") || name == "SSH_ASKPASS" {
            command.env_remove(&key);
        }
    }
    command
        .args(["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=60"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    command
}

/// The first `fatal:` or `error:` line of git's standard error, or its last line.
pub(crate) fn failure_line(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines
        .iter()
        .find(|line| line.starts_with("fatal:") || line.starts_with("error:"))
        .or(lines.last())
        .map_or_else(
            || "git exited without a message".to_owned(),
            |line| (*line).to_owned(),
        )
}

/// A temporary bare repository, with an empty hooks directory and global config.
struct Repository {
    hooks: PathBuf,
    config: PathBuf,
    git_dir: PathBuf,
    file_protocol: bool,
}

enum Failure {
    Git(String),
    TooLarge,
}

impl Repository {
    /// The paths of a repository for `url` in a temporary directory, with its empty
    /// hooks directory and global configuration.
    fn create(temporary: &TemporaryDirectory, url: &str) -> Result<Self, SourceError> {
        // Git for Windows cannot read a configuration file that a verbatim path (`\\?\`) names.
        let root = if cfg!(windows) {
            crate::cache::real_path(&temporary.path).unwrap_or_else(|_| temporary.path.clone())
        } else {
            temporary.path.clone()
        };
        let repository = Self {
            hooks: root.join("hooks"),
            config: root.join("gitconfig"),
            git_dir: root.join("repo.git"),
            file_protocol: url.starts_with("file:///"),
        };
        fs::create_dir(&repository.hooks)
            .map_err(|error| io_error("create hooks directory", &repository.hooks, error))?;
        fs::File::create_new(&repository.config)
            .map_err(|error| io_error("create git config", &repository.config, error))?;
        Ok(repository)
    }

    fn init(&self) -> Result<(), String> {
        let mut template = OsString::from("--template=");
        template.push(&self.hooks);
        let output = git_command()
            .env("GIT_CONFIG_GLOBAL", &self.config)
            .args(["init", "--bare", "--quiet"])
            .arg(template)
            .arg(&self.git_dir)
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(failure_line(&output.stderr))
        }
    }

    fn command(&self) -> Command {
        let mut command = git_command();
        command.env("GIT_CONFIG_GLOBAL", &self.config);
        for setting in [
            "protocol.allow=never",
            "protocol.https.allow=always",
            "transfer.fsckObjects=true",
            "http.followRedirects=false",
            "credential.helper=",
            "fetch.recurseSubmodules=false",
            "gc.auto=0",
            "maintenance.auto=false",
        ] {
            command.arg("-c").arg(setting);
        }
        if self.file_protocol {
            command.args(["-c", "protocol.file.allow=always"]);
        }
        let mut hooks = OsString::from("core.hooksPath=");
        hooks.push(&self.hooks);
        let mut git_dir = OsString::from("--git-dir=");
        git_dir.push(&self.git_dir);
        command.arg("-c").arg(hooks).arg(git_dir);
        command
    }

    fn run(&self, arguments: &[&str]) -> Result<(), String> {
        let output = self
            .command()
            .args(arguments)
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(failure_line(&output.stderr))
        }
    }

    /// The standard output of a git command, which must not exceed `limit` bytes.
    fn output(&self, arguments: &[&str], limit: u64) -> Result<Vec<u8>, Failure> {
        let mut child = self
            .command()
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| Failure::Git(error.to_string()))?;
        let mut stdout = child.stdout.take().expect("piped standard output");
        let mut stderr = child.stderr.take().expect("piped standard error");
        let (read, errors) = std::thread::scope(|scope| {
            let errors = scope.spawn(move || {
                let mut text = Vec::new();
                let _ = stderr.read_to_end(&mut text);
                text
            });
            let mut bytes = Vec::new();
            let read = (&mut stdout)
                .take(limit + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            if !read.as_ref().is_ok_and(|bytes| bytes.len() as u64 <= limit) {
                let _ = child.kill();
            }
            drop(stdout);
            (read, errors.join().unwrap_or_default())
        });
        let status = child
            .wait()
            .map_err(|error| Failure::Git(error.to_string()))?;
        let bytes = read.map_err(|error| Failure::Git(error.to_string()))?;
        if bytes.len() as u64 > limit {
            return Err(Failure::TooLarge);
        }
        if !status.success() {
            return Err(Failure::Git(failure_line(&errors)));
        }
        Ok(bytes)
    }

    /// The bytes of each entry's blob, read through one `git cat-file --batch`.
    fn read_blobs(&self, entries: &[TreeEntry]) -> Result<Vec<Vec<u8>>, String> {
        let mut child = self
            .command()
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| error.to_string())?;
        let mut stdin = child.stdin.take().expect("piped standard input");
        let stdout = child.stdout.take().expect("piped standard output");
        let mut stderr = child.stderr.take().expect("piped standard error");
        let (blobs, errors) = std::thread::scope(|scope| {
            // Writing requests and reading answers on one thread deadlocks once both pipes fill.
            scope.spawn(move || {
                for entry in entries {
                    if writeln!(stdin, "{}", entry.oid).is_err() {
                        break;
                    }
                }
            });
            let errors = scope.spawn(move || {
                let mut text = Vec::new();
                let _ = stderr.read_to_end(&mut text);
                text
            });
            let blobs = read_batch(BufReader::new(stdout), entries);
            if blobs.is_err() {
                let _ = child.kill();
            }
            (blobs, errors.join().unwrap_or_default())
        });
        let status = child.wait().map_err(|error| error.to_string())?;
        match blobs {
            Ok(blobs) if status.success() => Ok(blobs),
            Ok(_) => Err(failure_line(&errors)),
            Err(detail) if errors.is_empty() => Err(detail),
            Err(detail) => Err(format!("{detail} ({})", failure_line(&errors))),
        }
    }
}

fn read_batch(mut reader: impl BufRead, entries: &[TreeEntry]) -> Result<Vec<Vec<u8>>, String> {
    let mut blobs = Vec::with_capacity(entries.len());
    for entry in entries {
        let mut header = Vec::new();
        reader
            .by_ref()
            .take(256)
            .read_until(b'\n', &mut header)
            .map_err(|error| error.to_string())?;
        let header = String::from_utf8_lossy(&header);
        let header = header.trim_end();
        match header.split(' ').collect::<Vec<_>>()[..] {
            [oid, "blob", size] if oid == entry.oid && size.parse() == Ok(entry.size) => {}
            [oid, "missing"] => return Err(format!("object {oid} is missing")),
            _ => return Err(format!("unexpected cat-file output '{header}'")),
        }
        let mut bytes = vec![0; entry.size as usize];
        let mut newline = [0];
        reader
            .read_exact(&mut bytes)
            .and_then(|()| reader.read_exact(&mut newline))
            .map_err(|error| error.to_string())?;
        if newline != *b"\n" {
            return Err("unexpected cat-file output".to_owned());
        }
        blobs.push(bytes);
    }
    Ok(blobs)
}

/// A file of the package: the root `Tsuzuri.toml` or a source.
struct TreeEntry {
    path: String,
    oid: String,
    size: u64,
}

/// Whether a tree path belongs to the package, as `collect_sources` would choose it:
/// no segment starts with `.`, and it is the root manifest or a source file.
fn selected(path: &[u8]) -> bool {
    !path
        .split(|byte| *byte == b'/')
        .any(|segment| segment.first() == Some(&b'.'))
        && (path == b"Tsuzuri.toml"
            || crate::driver::source_kind(Path::new(&*String::from_utf8_lossy(path))).is_some())
}

/// The package files of a `git ls-tree -r -z -l --full-tree` listing, checked
/// against the store's path rules and the limits of module discovery. `wanted` tells the
/// files that the package's `[sources]` do not leave out (E31): the others are skipped before
/// any check, as module discovery never enters their directories.
fn parse_tree(
    name: &str,
    rev: &str,
    listing: &[u8],
    wanted: impl Fn(&str) -> bool,
) -> Result<Vec<TreeEntry>, (DiagnosticKind, String)> {
    let unreadable = || {
        (
            DiagnosticKind::GitTreeUnreadable,
            format!("git dependency '{name}' has an unreadable tree listing"),
        )
    };
    let limits = || {
        (
            DiagnosticKind::ModuleDiscoveryLimit,
            "module discovery exceeds 1024 directories or 16 path segments".to_owned(),
        )
    };
    let mut entries = Vec::new();
    let mut manifest = false;
    let mut directories = BTreeSet::new();
    // Every file and directory by its lowercase form: case-insensitive file systems merge them.
    let mut folded = BTreeMap::<String, String>::new();
    for record in listing
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let tab = record
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or_else(unreadable)?;
        let (fields, path) = (&record[..tab], &record[tab + 1..]);
        if !selected(path) || !wanted(&String::from_utf8_lossy(path)) {
            continue;
        }
        let path = std::str::from_utf8(path).map_err(|_| {
            (
                DiagnosticKind::GitUnsafePath,
                format!(
                    "git dependency '{name}' has an unsafe path '{}'",
                    String::from_utf8_lossy(path)
                ),
            )
        })?;
        let fields = std::str::from_utf8(fields).map_err(|_| unreadable())?;
        let [mode, kind, oid, size] = fields
            .split(' ')
            .filter(|field| !field.is_empty())
            .collect::<Vec<_>>()[..]
        else {
            return Err(unreadable());
        };
        let segments: Vec<&str> = path.split('/').collect();
        if segments.iter().any(|segment| {
            segment.is_empty()
                || matches!(*segment, "." | "..")
                || segment.len() > 255
                || segment.eq_ignore_ascii_case(".git")
                || segment
                    .chars()
                    .any(|character| character.is_control() || matches!(character, '\\' | ':'))
        }) {
            return Err((
                DiagnosticKind::GitUnsafePath,
                format!("git dependency '{name}' has an unsafe path '{path}'"),
            ));
        }
        if !matches!((mode, kind), ("100644" | "100755", "blob")) {
            return Err((
                DiagnosticKind::GitNonRegularEntry,
                format!(
                    "git dependency '{name}' has a symbolic link or submodule at '{path}'; packages may contain only regular source files"
                ),
            ));
        }
        let size: u64 = size.parse().map_err(|_| unreadable())?;
        if size > MAX_SOURCE_BYTES as u64 {
            return Err((
                DiagnosticKind::SourceTooLarge,
                format!("source exceeds the {MAX_SOURCE_BYTES}-byte limit"),
            ));
        }
        if path == "Tsuzuri.toml" {
            manifest = true;
        } else if entries.len() - usize::from(manifest) >= 4096 {
            return Err((
                DiagnosticKind::ModuleDiscoveryLimit,
                "module discovery exceeds 4096 source files".to_owned(),
            ));
        }
        if segments.len() > 16 {
            return Err(limits());
        }
        for depth in 1..segments.len() {
            directories.insert(segments[..depth].join("/"));
        }
        if directories.len() >= 1024 {
            return Err(limits());
        }
        for depth in 1..=segments.len() {
            let prefix = segments[..depth].join("/");
            match folded.get(&prefix.to_lowercase()) {
                Some(other) if *other != prefix => {
                    return Err((
                        DiagnosticKind::GitCaseCollision,
                        format!(
                            "git dependency '{name}' has paths that differ only in case: '{other}' and '{prefix}'"
                        ),
                    ));
                }
                Some(_) => {}
                None => {
                    folded.insert(prefix.to_lowercase(), prefix);
                }
            }
        }
        entries.push(TreeEntry {
            path: path.to_owned(),
            oid: oid.to_owned(),
            size,
        });
    }
    if !manifest {
        return Err((
            DiagnosticKind::GitMissingManifest,
            format!(
                "git dependency '{name}' has no Tsuzuri.toml at the repository root of rev {rev}"
            ),
        ));
    }
    Ok(entries)
}

#[cfg(test)]
thread_local! {
    /// The names of a commit that the case-insensitive lookups of `sources_directory_error`
    /// read, which a unit test counts.
    static SOURCES_FOLDED_NAMES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What is wrong with a directory that `sources` lists, in the commit of `listing` (E31): the
/// kind and the message of the first error, part by part, as `validate_sources_directories`
/// checks a listed directory against the entries of a package directory. A part that the commit
/// has only in another ASCII case, a part that is a file, and a part that is a symbolic link
/// (except in `excludes`) are errors; a directory that the commit does not have is none.
fn sources_directory_error(
    name: &str,
    listing: &[u8],
    sources: &crate::package::SourcesSettings,
) -> Option<(DiagnosticKind, String)> {
    let mut directories = BTreeSet::new();
    // The files of the commit, and whether each is a symbolic link. A submodule is neither: the
    // store has nothing of it.
    let mut files = BTreeMap::new();
    for record in listing.split(|byte| *byte == 0) {
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        let path = String::from_utf8_lossy(&record[tab + 1..]).into_owned();
        for (end, _) in path.match_indices('/') {
            directories.insert(path[..end].to_owned());
        }
        let fields: Vec<&[u8]> = record[..tab]
            .split(|byte| *byte == b' ')
            .filter(|field| !field.is_empty())
            .collect();
        if let [mode, b"blob", ..] = fields[..] {
            files.insert(path, mode == b"120000");
        }
    }
    // The directories and the files by their ASCII-lowercase form, each the first in sorted
    // order, made once when an entry first needs them.
    let mut folded = None;
    'entries: for (key, entry) in sources.entries() {
        let mut end = 0;
        for part in entry.split('/') {
            end += part.len();
            let path = &entry[..end];
            end += 1;
            if directories.contains(path) {
                continue;
            }
            match files.get(path) {
                Some(true) if key == "excludes" => continue 'entries,
                Some(true) => {
                    return Some((
                        DiagnosticKind::SymlinkNotFollowed,
                        format!(
                            "[sources] {key} of git dependency '{name}' lists '{entry}', which is or passes through a symbolic link; module discovery does not follow symbolic links"
                        ),
                    ));
                }
                Some(false) => {
                    return Some((
                        DiagnosticKind::InvalidSourcePath,
                        format!(
                            "[sources] {key} of git dependency '{name}' lists '{entry}', which is not a directory; [sources] lists directories"
                        ),
                    ));
                }
                None => {}
            }
            let (folded_directories, folded_files) = folded.get_or_insert_with(|| {
                let index = |names: &mut dyn Iterator<Item = &String>| {
                    let mut index = BTreeMap::new();
                    for name in names {
                        #[cfg(test)]
                        SOURCES_FOLDED_NAMES.with(|count| count.set(count.get() + 1));
                        index
                            .entry(name.to_ascii_lowercase())
                            .or_insert(name.clone());
                    }
                    index
                };
                (index(&mut directories.iter()), index(&mut files.keys()))
            });
            let lower = path.to_ascii_lowercase();
            if let Some(found) = folded_directories.get(&lower) {
                return Some((
                    DiagnosticKind::SourceFilenameCaseMismatch,
                    format!(
                        "[sources] {key} of git dependency '{name}' lists '{entry}', but the directory in its commit is '{found}'; the package must write it exactly as it is, including case"
                    ),
                ));
            }
            if let Some(found) = folded_files.get(&lower) {
                return Some((
                    DiagnosticKind::SourceFilenameCaseMismatch,
                    format!(
                        "[sources] {key} of git dependency '{name}' lists '{entry}', but the entry in its commit is '{found}'; the package must write it exactly as it is, including case"
                    ),
                ));
            }
            break;
        }
    }
    None
}

/// A downloaded package, staged in a temporary directory of the store.
struct Download {
    temporary: TemporaryDirectory,
    package: PathBuf,
    sha256: String,
}

fn download(
    store: &Path,
    name: &str,
    url: &str,
    rev: &str,
    location: &Location,
) -> Result<Download, SourceError> {
    let failed = |command: &str, detail: String| {
        location.error(DiagnosticKind::GitCommandFailed,
            format!(
                "git {command} of {url} at {rev} failed: {detail}; check the url, the commit id, and network access"
            ),
        )
    };
    let temporary =
        TemporaryDirectory::new(store).map_err(|error| SourceError::new(store, error))?;
    let repository = Repository::create(&temporary, url)?;
    repository.init().map_err(|detail| failed("init", detail))?;
    repository
        .run(&[
            "fetch",
            "--quiet",
            "--depth=1",
            "--no-tags",
            "--no-recurse-submodules",
            url,
            rev,
        ])
        .map_err(|detail| failed("fetch", detail))?;
    let listing = repository
        .output(
            &["ls-tree", "-r", "-z", "-l", "--full-tree", rev],
            MAX_TREE_LISTING,
        )
        .map_err(|failure| match failure {
            Failure::Git(detail) => failed("ls-tree", detail),
            Failure::TooLarge => location.error(
                DiagnosticKind::GitDependencyTooLarge,
                format!("git dependency '{name}' has a tree listing larger than 64 MiB"),
            ),
        })?;
    // E31: the manifest says which directories hold the package's sources, so it is read
    // first. A manifest that does not parse leaves nothing out, and the load reports it.
    let tree = |wanted: &dyn Fn(&str) -> bool| {
        parse_tree(name, rev, &listing, wanted)
            .map_err(|(kind, message)| location.error(kind, message))
    };
    let manifest = repository
        .read_blobs(&tree(&|path| path == "Tsuzuri.toml")?)
        .map_err(|detail| failed("cat-file", detail))?
        .pop()
        .expect("the tree has the manifest");
    let sources = crate::package::sources_of(&String::from_utf8_lossy(&manifest));
    // A listed directory that the commit spells otherwise, or has as a file or a symbolic link,
    // would be left out of the store without a word, where the store allows a listed directory
    // to be missing. The package directory is refused for each.
    if let Some((kind, message)) = sources_directory_error(name, &listing, &sources) {
        return Err(location.error(kind, message));
    }
    // A path that `excludes` lists is left out with what is below it, also a symbolic link
    // there with the name of a source.
    let entries = tree(&|path| sources.includes_all_targets_path(path) && !sources.excluded(path))?;
    let blobs = repository
        .read_blobs(&entries)
        .map_err(|detail| failed("cat-file", detail))?;
    let package = temporary.path.join("package");
    let mut files = BTreeMap::new();
    for (entry, bytes) in entries.iter().zip(blobs) {
        let text = String::from_utf8(bytes).map_err(|_| {
            location.error(
                DiagnosticKind::GitSourceNotUtf8,
                format!(
                    "git dependency '{name}' has a source that is not UTF-8: '{}'",
                    entry.path
                ),
            )
        })?;
        let path = entry
            .path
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
        files.insert(entry.path.clone(), text);
    }
    Ok(Download {
        sha256: crate::package::content_sha256(&files),
        temporary,
        package,
    })
}

impl Download {
    /// Moves the package to `<store>/git/<sha256>`, replacing a damaged entry.
    fn commit(self, store: &Path) -> Result<PathBuf, SourceError> {
        let target = store.join("git").join(&self.sha256);
        for attempt in 0..3 {
            match fs::symlink_metadata(&target) {
                Ok(metadata) => {
                    if metadata.is_dir()
                        && !metadata.is_symlink()
                        && store_sha256(&target).as_deref() == Some(self.sha256.as_str())
                    {
                        return Ok(target);
                    }
                    // The damaged entry goes away with the temporary directory.
                    let stale = self.temporary.path.join(format!("stale-{attempt}"));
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
            match fs::rename(&self.package, &target) {
                Ok(()) => return Ok(target),
                // Another fetch stored the package first; check it again.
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

/// The program that downloads an `https://` url: `TSUZURI_CURL`, else `curl`. On Windows the
/// `curl.exe` of the system directory comes before `PATH`, where the curl of another tool set
/// may be first.
fn curl_program() -> OsString {
    if let Some(program) = std::env::var_os("TSUZURI_CURL") {
        return program;
    }
    if cfg!(windows)
        && let Some(root) = std::env::var_os("SystemRoot")
    {
        let curl = PathBuf::from(root).join("System32").join("curl.exe");
        if curl.is_file() {
            return curl.into_os_string();
        }
    }
    "curl".into()
}

/// The file that a `file:///` url names, with its `%XX` escapes decoded: `None` for another
/// url, and the reason for a url that names no file of this machine. On Windows (`windows`)
/// the path is the text after `file:///` and starts with a drive, so `file:///C:/dir` is
/// `C:/dir`: without a drive it would be relative to the working directory or to the current
/// drive, and `//host/share` (also as `%5C%5Chost`) would open a network share.
fn file_url_path(url: &str, windows: bool) -> Option<Result<PathBuf, &'static str>> {
    let path = url.strip_prefix(if windows { "file:///" } else { "file://" })?;
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let [first, tail @ ..] = rest {
        let escaped = match (first, tail) {
            (b'%', [high, low, ..]) => (*high as char)
                .to_digit(16)
                .zip((*low as char).to_digit(16))
                .map(|(high, low)| (high * 16 + low) as u8),
            _ => None,
        };
        match escaped {
            Some(byte) => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            None => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    if windows
        && !matches!(bytes[..], [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
    {
        return Some(Err(
            "a file:/// url names a drive on Windows, as file:///C:/dist/name.tzlib does",
        ));
    }
    Some(Ok(String::from_utf8_lossy(&bytes).into_owned().into()))
}

/// Gets and verifies the `.tzlib` at `url` (E29). A `file:///` url names a regular file that is
/// read where it is. An `https://` url is downloaded by curl to standard output and copied into
/// a temporary directory of the store that goes away with the file. curl takes the url as it is
/// written (`--globoff`: `[`, `]`, `{`, and `}` are no patterns), follows at most five redirects
/// to other `https://` urls, and stops on connect or stall timeouts. The compiler itself reads at
/// most `MAX_ARCHIVE_BYTES + 1` bytes from curl's standard output regardless of curl's version
/// or `Content-Length`, killing curl and reporting `E1017` (`tzlib_too_large`) if more arrive.
/// Nothing is unpacked here: the caller compares the content hash with the one it expects first.
fn download_tzlib(
    store: &Path,
    url: &str,
    location: &Location,
) -> Result<crate::tzlib::Archive, SourceError> {
    let failed = |detail: String| {
        location.error(
            DiagnosticKind::TzlibDownloadFailed,
            format!("cannot get the .tzlib at {url}: {detail}; check the url and network access"),
        )
    };
    let limit = crate::tzlib::MAX_ARCHIVE_BYTES as u64;
    let temporary;
    let path = match file_url_path(url, cfg!(windows)) {
        Some(path) => path.map_err(|reason| failed(reason.to_owned()))?,
        None => {
            temporary =
                TemporaryDirectory::new(store).map_err(|error| SourceError::new(store, error))?;
            let path = temporary.path.join("download.tzlib");
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|error| failed(error.to_string()))?;
            let mut child = Command::new(curl_program())
                .args([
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
                ])
                .arg(limit.to_string())
                .args(["-o", "-"])
                .arg(url)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| {
                    failed(format!(
                        "curl did not start ({error}); install curl or set TSUZURI_CURL to it"
                    ))
                })?;
            let mut stdout = child.stdout.take().expect("piped standard output");
            let stderr = child.stderr.take().expect("piped standard error");
            let (copied, last_error) = std::thread::scope(|scope| {
                let errors = scope.spawn(move || {
                    let mut last = Vec::new();
                    let mut line = Vec::new();
                    let mut reader = BufReader::new(stderr);
                    while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                        if line.iter().any(|byte| !byte.is_ascii_whitespace()) {
                            last.clear();
                            last.extend_from_slice(&line);
                        }
                        line.clear();
                    }
                    last
                });
                let copied = io::copy(&mut (&mut stdout).take(limit + 1), &mut file);
                if !copied.as_ref().is_ok_and(|written| *written <= limit) {
                    let _ = child.kill();
                }
                drop(stdout);
                (copied, errors.join().unwrap_or_default())
            });
            let status = child.wait();
            drop(file);
            let written = match copied {
                Ok(written) => written,
                Err(error) => {
                    drop(temporary);
                    return Err(failed(error.to_string()));
                }
            };
            let too_large = || {
                location.error(
                    DiagnosticKind::TzlibTooLarge,
                    format!(
                        "the .tzlib exceeds a limit of this compiler: a .tzlib has at most {} bytes",
                        crate::tzlib::MAX_ARCHIVE_BYTES
                    ),
                )
            };
            if written > limit {
                drop(temporary);
                return Err(too_large());
            }
            let status = status.map_err(|error| failed(error.to_string()))?;
            if !status.success() {
                if status.code() == Some(63) {
                    drop(temporary);
                    return Err(too_large());
                }
                let detail = String::from_utf8_lossy(&last_error).trim().to_owned();
                let detail = if detail.is_empty() {
                    format!("curl failed ({status})")
                } else {
                    detail
                };
                return Err(failed(detail));
            }
            path
        }
    };
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err(failed("it is not a regular file".to_owned())),
        Err(error) => return Err(failed(error.to_string())),
    }
    // One byte more than a `.tzlib` may have, so that `Archive::decode` reports a larger file.
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|error| failed(error.to_string()))?;
    crate::tzlib::Archive::decode(&bytes, location.span)
        .map_err(|error| SourceError::new(&location.manifest, error))
}

/// The content hash of a stored package, or `None` when it is missing or damaged.
pub(crate) fn store_sha256(root: &Path) -> Option<String> {
    if !fs::symlink_metadata(root).is_ok_and(|metadata| metadata.is_dir() && !metadata.is_symlink())
    {
        return None;
    }
    package_sha256(root)
}

/// The content hash of the package files below `root`, as module discovery finds them: the
/// manifest and the sources that its `[sources]` selects for every target (E31).
///
/// Invariant (GA38): callers (`store_sha256` and `publish`) only hash packages that cannot
/// contain nested path-dependency package roots (store packages reject path deps except `.tzlib`
/// archives outside the store, and `publish` allows only registry deps). If a package format
/// ever allows nested path-dependency roots (such as git workspaces), collect those roots here
/// and pass them as `package_roots` to `collect_sources` and mirror the rule in `download`.
fn package_sha256(root: &Path) -> Option<String> {
    let manifest = root.join("Tsuzuri.toml");
    if !fs::symlink_metadata(&manifest).is_ok_and(|metadata| metadata.is_file()) {
        return None;
    }
    let manifest = crate::driver::read_source_text(&manifest).ok()?;
    let sources = crate::package::sources_of(&manifest);
    let mut files = BTreeMap::new();
    files.insert("Tsuzuri.toml".to_owned(), manifest);
    for path in crate::driver::collect_sources(root, &[], &sources).ok()? {
        let relative = path.strip_prefix(root).ok()?;
        let key = relative
            .components()
            .map(|part| part.as_os_str().to_str())
            .collect::<Option<Vec<_>>>()?
            .join("/");
        files.insert(key, crate::driver::read_source_text(&path).ok()?);
    }
    Some(crate::package::content_sha256(&files))
}

/// Writes the canonical lockfile through a temporary file and a rename. It writes
/// nothing when the text is unchanged, or when there is neither a git package nor
/// an existing lockfile.
fn write_lock(
    path: &Path,
    entries: &BTreeMap<LockKey, LockEntry>,
    existing: Option<&str>,
) -> Result<(), SourceError> {
    if entries.is_empty() && existing.is_none() {
        return Ok(());
    }
    let text = crate::package::render_lock(entries);
    if existing == Some(text.as_str()) {
        return Ok(());
    }
    let temporary = path.with_file_name(format!(".Tsuzuri.lock.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&temporary);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, path));
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(io_error("write lockfile", path, error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Copilot review of PR #339 (round 3): the case-insensitive lookups of the `[sources]`
    /// check of a commit read the names of the tree once, not once for each part of each entry
    /// that the commit does not have. A message names the first match in sorted order.
    #[test]
    fn sources_check_of_a_commit_reads_the_names_once() {
        let record = |path: &str| {
            format!("100644 blob 0000000000000000000000000000000000000000       1\t{path}\0")
        };
        let mut listing = record("Tsuzuri.toml");
        for index in 0..3_000 {
            listing.push_str(&record(&format!("docs/Page{index}.md")));
        }
        listing.push_str(&record("macOS/Os.tz"));
        listing.push_str(&record("MACOS/Os.tz"));
        let manifest = |section: &str| {
            crate::package::sources_of(&format!(
                "[package]\nname = \"kit\"\nversion = \"0.1.0\"\n\n[sources]\n{section}"
            ))
        };
        let absent: Vec<String> = (0..2_000)
            .map(|index| format!("\"Absent{index}\""))
            .collect();
        let sources = manifest(&format!("excludes = [{}]\n", absent.join(", ")));
        SOURCES_FOLDED_NAMES.with(|count| count.set(0));
        assert_eq!(
            sources_directory_error("kit", listing.as_bytes(), &sources),
            None
        );
        // The 3,003 files and 3 directories of the tree, each once.
        let read = SOURCES_FOLDED_NAMES.with(std::cell::Cell::get);
        assert!(read <= 3_006, "{read}");
        let (kind, message) = sources_directory_error(
            "kit",
            listing.as_bytes(),
            &manifest("macos = [\"MacOS\"]\n"),
        )
        .unwrap();
        assert_eq!(kind, DiagnosticKind::SourceFilenameCaseMismatch);
        assert!(
            message.contains("lists 'MacOS', but the directory in its commit is 'MACOS'"),
            "{message}"
        );
    }

    #[test]
    fn git_command_sets_low_speed_timeout() {
        let command = git_command();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.windows(4).any(
                |window| window == ["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=60"]
            ),
            "{args:?}"
        );
    }

    #[test]
    fn file_urls_name_a_path_with_its_escapes_decoded() {
        // Both readings are text only, so each host checks the rule of the other too.
        let path = |url: &str, windows: bool| {
            file_url_path(url, windows)
                .map(|path| path.map(|path| path.to_string_lossy().into_owned()))
        };
        let file = |text: &str| Some(Ok(text.to_owned()));
        assert_eq!(
            path("file:///srv/dist/a%20b.tzlib", false),
            file("/srv/dist/a b.tzlib")
        );
        // `%E3%81%82` is one character in UTF-8, and a `%` that starts no escape stays.
        assert_eq!(
            path("file:///srv/%E3%81%82/100%/a%2Gb%4a.tzlib", false),
            file("/srv/あ/100%/a%2GbJ.tzlib")
        );
        assert_eq!(
            path("file:///C:/dist/a%20b.tzlib", true),
            file("C:/dist/a b.tzlib")
        );
        assert_eq!(
            path("file:///d%3A%5Cdist%5Ca.tzlib", true),
            file("d:\\dist\\a.tzlib")
        );
        // On Windows a path without a drive is relative, and one with a host is a share.
        for url in [
            "file:///srv/dist/a.tzlib",
            "file:///C:a.tzlib",
            "file:///C:",
            "file:////host/share/a.tzlib",
            "file://///host/share/a.tzlib",
            "file:///%5C%5Chost%5Cshare%5Ca.tzlib",
            "file:///%5C%5C%3F%5CC:%5Cdist%5Ca.tzlib",
            "file:///1:/a.tzlib",
        ] {
            assert!(
                matches!(path(url, true), Some(Err(reason)) if reason.contains("names a drive")),
                "{url}"
            );
        }
        for windows in [false, true] {
            assert_eq!(path("https://example.org/dist/a%20b.tzlib", windows), None);
        }
    }
}
