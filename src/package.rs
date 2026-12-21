use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

use crate::capabilities::{Capability, CapabilitySet};
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::syntax::Edition;

/// The largest `Tsuzuri.toml`, `Tsuzuri.lock` and registry index file. Sources have their own
/// limit, `syntax::MAX_SOURCE_BYTES`.
pub const MAX_PACKAGE_FILE_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PackageId {
    pub name: String,
    pub root: PathBuf,
}

/// A package of the loaded graph as name resolution sees it (E30). The code of a package names
/// its own modules, the modules of the packages that its manifest lists in `[dependencies]`,
/// and std; a dependency of a dependency is out of its sight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageScope {
    /// The position of the package in `Project::packages`, which tells packages apart.
    pub index: usize,
    /// The package's default namespace, dotted.
    pub namespace: String,
    /// The first segment of the package's module keys and source paths ([`instance_segment`])
    /// when another loaded package has the same default namespace, and empty otherwise.
    pub instance: String,
    /// The packages that the manifest's `[dependencies]` name: the index of each, and the
    /// namespace that the entry gives it in place of its default one.
    pub dependencies: Vec<(usize, Option<String>)>,
    /// The compatibility range of the package's version ([`Version::series`]), `None` for a
    /// version that is not `MAJOR.MINOR.PATCH`. `api-diff --effective` tells the types of the
    /// versions of a package apart by it. Name resolution does not read it, so `hash` leaves it
    /// out.
    pub series: Option<(u64, u64)>,
}

impl PackageScope {
    /// The full name under which a package writes the module `stem` in `namespace` of this
    /// package: with `renamed`, the namespace that its manifest gives this package, in place of
    /// this package's default namespace.
    pub fn written(&self, namespace: &str, stem: &str, renamed: Option<&str>) -> String {
        let below = renamed.and_then(|renamed| {
            let rest = namespace.strip_prefix(self.namespace.as_str())?;
            (rest.is_empty() || rest.starts_with('.')).then(|| format!("{renamed}{rest}.{stem}"))
        });
        below.unwrap_or_else(|| format!("{namespace}.{stem}"))
    }

    /// Adds what name resolution reads of the scope to `hash`: the key of an analysis that is
    /// kept names the scopes of its sources.
    pub(crate) fn hash(&self, hash: &mut crate::cache::Sha256) {
        hash.field("scope", &(self.index as u64).to_le_bytes());
        hash.field("scope-namespace", self.namespace.as_bytes());
        hash.field("scope-instance", self.instance.as_bytes());
        hash.field(
            "scope-dependencies",
            &(self.dependencies.len() as u64).to_le_bytes(),
        );
        for (dependency, namespace) in &self.dependencies {
            hash.field("scope-dependency", &(*dependency as u64).to_le_bytes());
            hash.field(
                "scope-as",
                namespace.as_deref().unwrap_or_default().as_bytes(),
            );
        }
    }
}

/// The segment that starts the module keys of version `version` of the package `name` when
/// another loaded package has its default namespace (E30): `1_2_0_common` for `common 1.2.0`,
/// so that the declarations of both get their own keys, types, and symbols. It has only
/// characters of identifiers, and no name of a source starts with a digit, so a key tells it
/// from a namespace ([`without_instance`]).
pub fn instance_segment(name: &str, version: Version) -> String {
    format!(
        "{}_{}_{}_{}",
        version.major,
        version.minor,
        version.patch,
        name.replace('-', "_")
    )
}

/// The dotted module key or declaration name `dotted` without its [`instance_segment`]: what
/// the sources of its package call it.
pub fn without_instance(dotted: &str) -> &str {
    if !dotted.starts_with(|first: char| first.is_ascii_digit()) {
        return dotted;
    }
    dotted.split_once('.').map_or(dotted, |(_, rest)| rest)
}

/// `name version` of the package whose [`instance_segment`] starts `dotted`, as `common 1.2.0`.
pub fn instance_label(dotted: &str) -> Option<String> {
    if !dotted.starts_with(|first: char| first.is_ascii_digit()) {
        return None;
    }
    let (first, _) = dotted.split_once('.')?;
    let mut parts = first.splitn(4, '_');
    let (major, minor, patch, name) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    Some(format!(
        "{} {major}.{minor}.{patch}",
        name.replace('_', "-")
    ))
}

/// `name-version` of the package whose [`instance_segment`] starts `dotted`, as `common-1.2.0`
/// (GA42).
pub fn instance_tag(dotted: &str) -> Option<String> {
    let label = instance_label(dotted)?;
    let (name, version) = label.split_once(' ')?;
    Some(format!("{name}-{version}"))
}

/// The `/`-separated source path `path` without a leading [`instance_segment`] directory
/// (`1_2_0_common/Common/Value.tz` becomes `Common/Value.tz`, GA42).
pub fn without_instance_path(path: &str) -> &str {
    if !path.starts_with(|first: char| first.is_ascii_digit()) {
        return path;
    }
    let Some((first, rest)) = path.split_once('/') else {
        return path;
    };
    let mut parts = first.splitn(4, '_');
    if let (Some(major), Some(minor), Some(patch), Some(name)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
        && [major, minor, patch]
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        && !name.is_empty()
    {
        rest
    } else {
        path
    }
}

/// ` (package <name> <version>)` for a name that starts with an [`instance_segment`], and
/// nothing otherwise: what a diagnostic writes after such a name, which it shows
/// [`without_instance`], so that the reader knows which of the packages that share the namespace
/// it is of.
pub fn package_note(dotted: &str) -> String {
    instance_label(dotted).map_or_else(String::new, |package| format!(" (package {package})"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub namespace: String,
    pub dependencies: BTreeMap<String, Dependency>,
    pub wasm: WasmSettings,
    /// The `[native]` link inputs, with paths still relative to the package root, and the span of its header.
    pub native: Option<(crate::driver::LinkInputs, Span)>,
    /// The `[registry]` index. `tsuzuri fetch` reads only the root package's section.
    pub registry: Option<Registry>,
    /// The `allow` of `[capabilities]` and the span of its header (E15). Only the root
    /// package's section counts.
    pub capabilities: Option<(CapabilitySet, Span)>,
    /// The `[windows]` section (W09). Only the root package's section counts.
    pub windows: WindowsSettings,
    /// The `[macos]` section (M17). Only the root package's section counts.
    pub macos: MacosSettings,
    /// The `[sources]` section (E31), which every package of the graph has for itself.
    pub sources: SourcesSettings,
    /// Where the `[package]` values are, for the diagnostics about them.
    pub spans: PackageSpans,
}

/// The spans of the quoted `[package]` values, quotes included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackageSpans {
    pub name: Span,
    pub version: Span,
    /// The `namespace` value, or the `name` value when the namespace is derived from the name.
    pub namespace: Span,
}

/// A registry: a git repository whose `index/<name>.json` files list the
/// published versions of each package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registry {
    pub index: String,
    /// The index commit to resolve against; the repository's `HEAD` when absent.
    pub rev: Option<String>,
    /// The `[registry]` header.
    pub span: Span,
}

/// A package version `MAJOR.MINOR.PATCH`. As a requirement it accepts itself and
/// every later compatible version: the same `MAJOR` from 1.0.0 on, and the same
/// `0.MINOR` before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

pub const VERSION_RULE: &str = "versions are written as MAJOR.MINOR.PATCH in decimal without leading zeros, such as \"1.2.3\"; ranges, operators, and pre-release tags are not supported";
pub const VERSION_FORM: &str = "registry dependencies are written as { version = \"1.2.3\" }";

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            (!part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part == "0" || !part.starts_with('0')))
            .then(|| part.parse::<u64>().ok())
            .flatten()
        });
        let version = Self {
            major: parts.next()??,
            minor: parts.next()??,
            patch: parts.next()??,
        };
        parts.next().is_none().then_some(version)
    }

    /// Whether `other` is in this version's compatibility range.
    pub fn compatible(self, other: Self) -> bool {
        self.series() == other.series()
    }

    /// The compatibility range of this version: its major version from 1.0.0 on,
    /// and `0.minor` before that. Compatible versions have the same series.
    pub fn series(self) -> (u64, u64) {
        (self.major, if self.major == 0 { self.minor } else { 0 })
    }

    /// Whether this version satisfies `requirement`: compatible and not older.
    pub fn satisfies(self, requirement: Self) -> bool {
        requirement.compatible(self) && self >= requirement
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// `[wasm]` sizes in bytes. Builds read only the root package's section, and
/// command-line options take precedence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WasmSettings {
    pub max_memory: Option<u64>,
    pub stack_size: Option<u64>,
}

/// The keys of `[sources]` that name a target (E31): `TargetProfile::matches_source_key` tells
/// which of them a target has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceTargetKey {
    Macos,
    Windows,
    Linux,
    Unix,
    Wasm,
}

impl SourceTargetKey {
    pub const ALL: [Self; 5] = [
        Self::Macos,
        Self::Windows,
        Self::Linux,
        Self::Unix,
        Self::Wasm,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Macos => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Unix => "unix",
            Self::Wasm => "wasm",
        }
    }
}

/// The `common` key of `[sources]` (E31).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CommonSources {
    /// No key, or `["*"]`: every directory that no other key lists.
    #[default]
    All,
    /// The listed directories and no other.
    Explicit(Vec<String>),
}

/// The `[sources]` section of a manifest (E31): the directories of the package that hold its
/// sources, and the targets that each is for. A directory is a `/`-separated path from the
/// package root. The files of the root itself are sources for every target. No listed
/// directory is inside another, ASCII case aside, and only target keys share a directory.
///
/// A build, a test and a check take the sources of one target (`selects`). The content hash, a
/// `.tzlib`, a fetched package, `fmt` and `audit` take those of every target
/// (`includes_all_targets_path`), so that they do not depend on the machine or on `--target`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourcesSettings {
    pub common: CommonSources,
    /// The directories that are no part of the package: nothing below them is read.
    pub excludes: Vec<String>,
    /// The directories of each target key that lists any.
    pub targets: BTreeMap<SourceTargetKey, Vec<String>>,
}

/// Whether `directory` is `entry` or a directory below it.
fn at_or_below(directory: &str, entry: &str) -> bool {
    directory
        .strip_prefix(entry)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
thread_local! {
    /// The earlier `[sources]` entries that the checks of each entry compared it with, which a
    /// unit test counts.
    static SOURCES_COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl SourcesSettings {
    /// Every listed directory with the name of its key.
    pub fn entries(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let common = match &self.common {
            CommonSources::All => [].iter(),
            CommonSources::Explicit(common) => common.iter(),
        };
        let targets = self
            .targets
            .iter()
            .flat_map(|(key, entries)| entries.iter().map(|entry| (key.name(), entry)));
        common
            .map(|entry| ("common", entry))
            .chain(self.excludes.iter().map(|entry| ("excludes", entry)))
            .chain(targets)
            .map(|(key, entry)| (key, entry.as_str()))
    }

    /// Whether the files of `directory` are sources of the package for some target: it is not
    /// excluded and, with an explicit `common`, it is at or below a directory that `common` or
    /// a target key lists.
    pub fn holds(&self, directory: &str) -> bool {
        let listed = |entries: &[String]| {
            entries
                .iter()
                .any(|entry| at_or_below(directory, entry.as_str()))
        };
        if listed(&self.excludes) {
            return false;
        }
        match &self.common {
            CommonSources::All => true,
            CommonSources::Explicit(common) => {
                listed(common) || self.targets.values().any(|entries| listed(entries))
            }
        }
    }

    /// Whether `path`, a `/`-separated path from the package root, is at or below a directory
    /// that `excludes` lists: also a link or a file at the listed path, whatever its name.
    pub fn excluded(&self, path: &str) -> bool {
        self.excludes
            .iter()
            .any(|entry| at_or_below(path, entry.as_str()))
    }

    /// Whether the walk of the package's sources enters `directory`: it holds sources, or with
    /// an explicit `common` a listed directory is below it.
    pub fn enters(&self, directory: &str) -> bool {
        self.holds(directory)
            || (self.common != CommonSources::All
                && self
                    .entries()
                    .any(|(key, entry)| key != "excludes" && at_or_below(entry, directory)))
    }

    /// Whether the file at `relative`, a `/`-separated path from the package root, is a source
    /// of the package for some target (`AllTargets`).
    pub fn includes_all_targets_path(&self, relative: &str) -> bool {
        relative
            .rsplit_once('/')
            .is_none_or(|(directory, _)| self.holds(directory))
    }

    /// Whether the file at `relative`, which `includes_all_targets_path` holds for, is a
    /// source for `profile` (`Selected(profile)`): it is not below a directory that only the
    /// keys of other targets list.
    pub fn selects(&self, relative: &str, profile: crate::target::TargetProfile) -> bool {
        let Some((directory, _)) = relative.rsplit_once('/') else {
            return true;
        };
        let mut other_target = false;
        for (key, entries) in &self.targets {
            if entries
                .iter()
                .any(|entry| at_or_below(directory, entry.as_str()))
            {
                if profile.matches_source_key(key.name()) {
                    return true;
                }
                other_target = true;
            }
        }
        !other_target
    }
}

/// The `[sources]` of the manifest `text`, and none for a manifest that does not parse: the
/// load of the package reports that one.
pub fn sources_of(text: &str) -> SourcesSettings {
    parse_manifest(text, 0)
        .map(|manifest| manifest.sources)
        .unwrap_or_default()
}

/// Whether `path` is a directory as `[sources]` lists one: parts joined by `/`, none of them
/// empty or hidden, and no character that is a separator, a drive or a pattern on some host.
fn valid_sources_directory(path: &str) -> bool {
    path.split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.'))
        && !path.chars().any(|character| {
            character.is_control() || matches!(character, '\\' | ':' | '*' | '?' | '[')
        })
}

/// The `[windows]` section of the root manifest (W09, W10).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowsSettings {
    pub subsystem: Option<crate::driver::Subsystem>,
    pub manifest: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    pub version: Option<(String, [u16; 4])>,
    pub resources: Vec<PathBuf>,
}

impl WindowsSettings {
    pub fn has_resources(&self) -> bool {
        self.manifest.is_some()
            || self.icon.is_some()
            || self.version.is_some()
            || !self.resources.is_empty()
    }
}

/// The `[windows]` keys, in the order that the error for an unknown key lists them.
const WINDOWS_KEYS: &str = "subsystem, manifest, icon, version, or resources";

/// Parses a `[windows] version` (`MAJOR.MINOR.PATCH` or `MAJOR.MINOR.PATCH.BUILD`, each 0..=65535
/// without leading zeros). An omitted fourth part defaults to 0.
fn parse_windows_version(text: &str) -> Option<[u16; 4]> {
    let mut parts = [0u16; 4];
    let mut count = 0usize;
    for part in text.split('.') {
        if count == 4
            || part.is_empty()
            || (part.len() > 1 && part.starts_with('0'))
            || !part.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        parts[count] = part.parse::<u16>().ok()?;
        count += 1;
    }
    matches!(count, 3 | 4).then_some(parts)
}

/// The `[macos]` section of the root manifest (M17; M15/M16 add bundle and signing keys).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MacosSettings {
    pub min_version: Option<(crate::target::MacosVersion, Span)>,
    /// `bundle_id` (M15): the `CFBundleIdentifier` of `--emit app`, which that output requires.
    pub bundle_id: Option<String>,
    /// `name`: `CFBundleName`.
    pub name: Option<String>,
    /// `version`: `CFBundleShortVersionString`.
    pub version: Option<String>,
    /// `build`: `CFBundleVersion`.
    pub build: Option<String>,
    /// `icon`: an `.icns` file, copied to `Contents/Resources` and named by `CFBundleIconFile`.
    pub icon: Option<PathBuf>,
    /// `resources`: files and directories copied to `Contents/Resources` under their own names.
    pub resources: Vec<PathBuf>,
    /// `embed`: Mach-O files and `.framework` directories copied to `Contents/Frameworks`.
    pub embed: Vec<PathBuf>,
    /// `info_plist`: a property list whose keys are added to the generated `Info.plist`.
    pub info_plist: Option<PathBuf>,
    /// `category`: `LSApplicationCategoryType`.
    pub category: Option<String>,
    /// `ui_element`: `LSUIElement`.
    pub ui_element: Option<bool>,
    /// `sign_identity` (M16): the `codesign --sign` identity of `--emit app`; `-` (and no key) signs ad hoc.
    pub sign_identity: Option<String>,
    /// `entitlements`: a property list that `codesign --entitlements` gives the bundle's executable.
    pub entitlements: Option<PathBuf>,
    /// `hardened_runtime`: `codesign --options runtime` (no key is `false`).
    pub hardened_runtime: Option<bool>,
    /// `timestamp`: `codesign --timestamp`, a secure timestamp from Apple's server (no key is `false`).
    pub timestamp: Option<bool>,
}

/// The `[macos]` keys, in the order that the error for an unknown key lists them.
const MACOS_KEYS: &str = "min_version, bundle_id, name, version, build, icon, resources, embed, info_plist, category, ui_element, sign_identity, entitlements, hardened_runtime, or timestamp";

/// The error of `timestamp = true` without a Developer ID identity (M16): an ad-hoc signature has no timestamp.
pub const MACOS_TIMESTAMP_NEEDS_IDENTITY: &str =
    "timestamp needs a sign_identity other than \"-\"; ad-hoc signatures carry no timestamp";

/// A bundle identifier: letters, digits, `-` and `.`, without an empty component.
fn valid_bundle_id(text: &str) -> bool {
    text.split('.').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

/// A bundle version: one to three integers of 0 to 2147483647, separated by `.`.
fn valid_bundle_version(text: &str) -> bool {
    let mut parts = 0;
    text.split('.').all(|part| {
        parts += 1;
        !part.is_empty()
            && part.len() <= 10
            && part.bytes().all(|byte| byte.is_ascii_digit())
            && part
                .parse::<u32>()
                .is_ok_and(|value| value <= i32::MAX as u32)
    }) && parts <= 3
}

/// An application category: `public.app-category.` and then lower-case letters and `-`.
fn valid_category(text: &str) -> bool {
    text.strip_prefix("public.app-category.")
        .is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
        })
}

/// A `[macos]` path: relative, and with a last component, which names the copy in the bundle.
fn macos_path(path: String) -> Option<PathBuf> {
    relative_path(path).filter(|path| path.file_name().is_some())
}

/// The first path whose file name an earlier one of `paths` already has, with that name. Names that
/// differ only in ASCII case count as the same: the default macOS volume keeps one file for both.
fn repeated_file_name(paths: &[(PathBuf, Span)]) -> Option<(String, Span)> {
    let mut seen = BTreeSet::new();
    paths.iter().find_map(|(path, span)| {
        let name = path.file_name()?.to_string_lossy().into_owned();
        (!seen.insert(name.to_ascii_lowercase())).then_some((name, *span))
    })
}

/// Parses a byte count with an optional binary `KiB`, `MiB`, or `GiB` suffix.
pub fn parse_size(text: &str) -> Option<u64> {
    let (digits, suffix) = text.split_at(
        text.find(|character: char| !character.is_ascii_digit())
            .unwrap_or(text.len()),
    );
    let scale: u64 = match suffix {
        "" => 1,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        _ => return None,
    };
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_mul(scale)
}

/// Where a dependency comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DependencySource {
    /// A directory or a `.tzlib` file (E28) relative to the declaring package's root.
    Path(PathBuf),
    /// One commit of a git repository. `tsuzuri fetch` downloads it into the
    /// package store and records it in `Tsuzuri.lock`.
    Git { url: String, rev: String },
    /// A version requirement that `tsuzuri fetch` resolves in the registry index.
    Registry(Version),
    /// A `.tzlib` at a url and the content hash that it must have (E29). `tsuzuri fetch`
    /// downloads it into the package store and records it in `Tsuzuri.lock`.
    Tzlib { url: String, sha256: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    /// The name of the package (E30): `package = "..."` when the entry has it, else the entry's
    /// key. One manifest names two versions of a package under two keys.
    pub package: String,
    /// `namespace = "..."` (E30): the namespace, dotted, under which the declaring package
    /// writes the dependency's modules in place of the dependency's default namespace.
    pub namespace: Option<String>,
    pub source: DependencySource,
    /// The entry, from its key through its closing `}`.
    pub span: Span,
    /// `native = true`: the root package lets this dependency's `[native]` link inputs into the build.
    pub native: bool,
    /// `trusted = true` (W27 Phase 3): the root package trusts this direct dependency's `extern`
    /// declarations in `tsuzuri audit` (suppressing `W1010` for it).
    pub trusted: bool,
    /// `capabilities = [...]`: what the declaring package lets this dependency use (E15).
    pub capabilities: Option<CapabilitySet>,
}

pub const GIT_FORM: &str =
    "git dependencies are written as { git = \"https://...\", rev = \"<40 lowercase hex>\" }";
pub const GIT_URL_RULE: &str = "git urls must start with https:// or file:/// and must not contain credentials, spaces, '?', or '#'";
pub const GIT_REV_RULE: &str =
    "rev must be a full 40-character lowercase hex commit id; branches and tags are not supported";

/// A git url that a manifest or `Tsuzuri.lock` may name: `https://host/...` or
/// `file:///...`, at most 2048 printable ASCII bytes without `@` (credentials),
/// `?`, `#`, or `\`.
pub fn valid_git_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .filter(|rest| !rest.starts_with('/'))
        .or_else(|| url.strip_prefix("file:///"));
    rest.is_some_and(|rest| !rest.is_empty())
        && url.len() <= 2048
        && url.bytes().all(|byte| {
            (0x21..=0x7e).contains(&byte) && !matches!(byte, b'@' | b'?' | b'#' | b'\\')
        })
}

/// A full SHA-1 commit id in lowercase hex.
pub fn valid_rev(rev: &str) -> bool {
    lowercase_hex(rev, 40)
}

pub const TZLIB_FORM: &str = "tzlib dependencies are written as { tzlib = \"https://.../name.tzlib\", sha256 = \"<64 lowercase hex>\" }";
pub const TZLIB_URL_RULE: &str = "tzlib urls must start with https:// or file:///, end with .tzlib, and must not contain credentials, spaces, '?', or '#'";
pub const TZLIB_SHA256_RULE: &str = "sha256 must be the 64-character lowercase hex content hash of the .tzlib, as tsuzuri publish prints it";

/// A `.tzlib` url that a manifest, a registry index, or `Tsuzuri.lock` may name (E29): a
/// [`valid_git_url`] whose path ends with a file name that ends with `.tzlib`, in any case.
/// The path of an `https://` url starts after its host, which is no file name.
pub fn valid_tzlib_url(url: &str) -> bool {
    const SUFFIX: &str = ".tzlib";
    let path = match url.strip_prefix("https://") {
        Some(rest) => rest.split_once('/').map(|(_, path)| path),
        None => url.strip_prefix("file:///"),
    };
    valid_git_url(url)
        && path
            .and_then(|path| path.rsplit('/').next())
            .is_some_and(|file| {
                file.len() > SUFFIX.len()
                    && file[file.len() - SUFFIX.len()..].eq_ignore_ascii_case(SUFFIX)
            })
}

fn lowercase_hex(text: &str, length: usize) -> bool {
    text.len() == length
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Where `tsuzuri fetch` gets the files of a package (E29): one commit of a git repository, or
/// a `.tzlib` at a url. A registry index entry names it, and `Tsuzuri.lock` records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexEntrySource {
    Git { git: String, rev: String },
    Tzlib { url: String },
}

impl IndexEntrySource {
    /// The url that `tsuzuri fetch` reads.
    pub fn url(&self) -> &str {
        match self {
            Self::Git { git, .. } => git,
            Self::Tzlib { url } => url,
        }
    }

    /// The directory of the package store that holds the packages of this kind, each under its
    /// content hash.
    pub fn store_directory(&self) -> &'static str {
        match self {
            Self::Git { .. } => "git",
            Self::Tzlib { .. } => crate::tzlib::EXTENSION,
        }
    }
}

/// What names a package in `Tsuzuri.lock` (E30): its name and, for a registry package, the
/// compatibility series of its version (`Version::series`). A build has one version of each
/// series of a name, and a git or `.tzlib` url package has no version.
pub type LockKey = (String, Option<(u64, u64)>);

/// A git, registry, or `.tzlib` url package recorded in `Tsuzuri.lock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockEntry {
    pub source: IndexEntrySource,
    /// The [`content_sha256`] of the package.
    pub sha256: String,
    /// The version that `tsuzuri fetch` selected for a registry package.
    pub version: Option<Version>,
}

/// Reads `Tsuzuri.lock`: a JSON object `{"format": 1, 2, or 3, "packages": [...]}`
/// whose entries have exactly the keys `name`, `git`, `rev`, and `sha256`, from
/// format 2 on optionally `version`, and in format 3 `tzlib` in place of `git` and
/// `rev` (E29). Key order and whitespace are free; unknown or duplicate keys and
/// names are errors, except that format 3 has one entry for each compatibility series of a
/// registry package (E30).
pub fn parse_lock(
    text: &str,
    source_id: usize,
) -> Result<BTreeMap<LockKey, LockEntry>, Diagnostic> {
    use JsonStep::{Item, Key, Member};
    use serde_json::Value;
    if text.len() > MAX_PACKAGE_FILE_BYTES {
        return Err(Diagnostic::of(
            DiagnosticKind::LockfileTooLarge,
            "Tsuzuri.lock exceeds 1 MiB",
            Span::new(0, 0).in_source(source_id),
        ));
    }
    // Each error points at the key or value that it is about: the one at `path`, or the
    // innermost value around it when it is missing.
    let at = |path: &[JsonStep<'_>]| {
        (0..=path.len())
            .rev()
            .find_map(|length| json_span(text, &path[..length]))
            .unwrap_or_default()
    };
    let invalid = |detail: String, span: (usize, usize)| {
        Diagnostic::of(
            DiagnosticKind::InvalidLockfile,
            format!(
                "Tsuzuri.lock is not a valid lockfile ({detail}); restore it from version control or delete it and run tsuzuri fetch"
            ),
            Span::new(span.0, span.1).in_source(source_id),
        )
    };
    let value: Value = serde_json::from_str(text).map_err(|error| {
        let start = json_error_offset(text, &error);
        let end = text[start..]
            .chars()
            .next()
            .map_or(start, |character| start + character.len_utf8());
        invalid(error.to_string(), (start, end))
    })?;
    if let Some((key, span)) = duplicate_json_key(text) {
        return Err(invalid(format!("duplicate key '{key}'"), span));
    }
    let object = value
        .as_object()
        .ok_or_else(|| invalid("expected an object".into(), at(&[])))?;
    if let Some(key) = object
        .keys()
        .find(|key| !matches!(key.as_str(), "format" | "packages"))
    {
        return Err(invalid(format!("unknown key '{key}'"), at(&[Key(key)])));
    }
    let format = object.get("format").and_then(Value::as_u64);
    if !matches!(format, Some(1..=3)) {
        return Err(invalid(
            "format must be 1, 2, or 3".into(),
            at(&[Member("format")]),
        ));
    }
    let packages = object
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            invalid(
                "packages must be an array".into(),
                at(&[Member("packages")]),
            )
        })?;
    let mut entries = BTreeMap::new();
    for (index, package) in packages.iter().enumerate() {
        let item = [Member("packages"), Item(index)];
        let fields = package
            .as_object()
            .ok_or_else(|| invalid("each package must be an object".into(), at(&item)))?;
        let member = |key: &str| at(&[item[0], item[1], Member(key)]);
        if let Some(key) = fields.keys().find(|key| match key.as_str() {
            "name" | "git" | "rev" | "sha256" => false,
            "version" => format == Some(1),
            "tzlib" => format != Some(3),
            _ => true,
        }) {
            return Err(invalid(
                format!("unknown package key '{key}'"),
                at(&[item[0], item[1], Key(key)]),
            ));
        }
        let field = |key: &str| {
            fields
                .get(key)
                .and_then(Value::as_str)
                .ok_or_else(|| invalid(format!("each package needs a string {key}"), member(key)))
        };
        let name = field("name")?;
        if namespace(name, Span::default()).is_err() {
            return Err(invalid(
                format!("invalid package name '{name}'"),
                member("name"),
            ));
        }
        let version = match fields.get("version") {
            None => None,
            Some(version) => Some(version.as_str().and_then(Version::parse).ok_or_else(|| {
                invalid(format!("invalid version of '{name}'"), member("version"))
            })?),
        };
        let source = if fields.contains_key("tzlib") {
            if let Some(key) = ["git", "rev"]
                .into_iter()
                .find(|key| fields.contains_key(*key))
            {
                return Err(invalid(
                    format!("'{name}' has both tzlib and {key}"),
                    at(&[item[0], item[1], Key(key)]),
                ));
            }
            IndexEntrySource::Tzlib {
                url: field("tzlib")?.to_owned(),
            }
        } else {
            IndexEntrySource::Git {
                git: field("git")?.to_owned(),
                rev: field("rev")?.to_owned(),
            }
        };
        let entry = LockEntry {
            source,
            sha256: field("sha256")?.to_owned(),
            version,
        };
        match &entry.source {
            IndexEntrySource::Git { git, rev } => {
                if !valid_git_url(git) {
                    return Err(invalid(
                        format!("invalid git url of '{name}'"),
                        member("git"),
                    ));
                }
                if !valid_rev(rev) {
                    return Err(invalid(format!("invalid rev of '{name}'"), member("rev")));
                }
            }
            IndexEntrySource::Tzlib { url } => {
                if !valid_tzlib_url(url) {
                    return Err(invalid(
                        format!("invalid tzlib url of '{name}'"),
                        member("tzlib"),
                    ));
                }
            }
        }
        if !lowercase_hex(&entry.sha256, 64) {
            return Err(invalid(
                format!("invalid sha256 of '{name}'"),
                member("sha256"),
            ));
        }
        // E30: the versions of one name are of different series, and only format 3 has several.
        let series = entry.version.map(Version::series);
        let repeated = entries
            .range((name.to_owned(), None)..)
            .take_while(|((other, _), _)| other == name)
            .any(|((_, other), _)| {
                format != Some(3) || series.is_none() || other.is_none() || *other == series
            });
        if repeated {
            return Err(invalid(
                format!("duplicate package '{name}'"),
                member("name"),
            ));
        }
        entries.insert((name.to_owned(), series), entry);
    }
    Ok(entries)
}

/// The byte offset in `text` of the place that a `serde_json` syntax error names by line and
/// column (columns count bytes, and the place is the last byte read).
fn json_error_offset(text: &str, error: &serde_json::Error) -> usize {
    let line_start = text
        .split_inclusive('\n')
        .take(error.line().saturating_sub(1))
        .map(str::len)
        .sum::<usize>();
    let mut offset = (line_start + error.column().saturating_sub(1)).min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// The canonical `Tsuzuri.lock`: two-space indentation, LF line ends, one final
/// newline, and packages in name and version order with the keys `name`, `version` (registry
/// packages only), `git` and `rev` or `tzlib`, `sha256`. It is format 1 without
/// registry packages, so lockfiles of git dependencies keep their bytes, 2 with
/// them, and 3 only when a package is a `.tzlib` at a url (E29) or a name has several
/// versions (E30).
pub fn render_lock(entries: &BTreeMap<LockKey, LockEntry>) -> String {
    use crate::diagnostic::json_string;
    let several = entries
        .keys()
        .zip(entries.keys().skip(1))
        .any(|((name, _), (next, _))| name == next);
    let format = if several
        || entries
            .values()
            .any(|entry| matches!(entry.source, IndexEntrySource::Tzlib { .. }))
    {
        3
    } else if entries.values().any(|entry| entry.version.is_some()) {
        2
    } else {
        1
    };
    let mut text = format!("{{\n  \"format\": {format},\n  \"packages\": [");
    for (index, ((name, _), entry)) in entries.iter().enumerate() {
        text += if index == 0 { "\n" } else { ",\n" };
        text += &format!("    {{\n      \"name\": {},\n", json_string(name));
        if let Some(version) = entry.version {
            text += &format!("      \"version\": \"{version}\",\n");
        }
        text += &match &entry.source {
            IndexEntrySource::Git { git, rev } => format!(
                "      \"git\": {},\n      \"rev\": {},\n",
                json_string(git),
                json_string(rev)
            ),
            IndexEntrySource::Tzlib { url } => {
                format!("      \"tzlib\": {},\n", json_string(url))
            }
        };
        text += &format!("      \"sha256\": {}\n    }}", json_string(&entry.sha256));
    }
    text += if entries.is_empty() {
        "]\n}\n"
    } else {
        "\n  ]\n}\n"
    };
    text
}

/// One published version in a registry index file `index/<name>.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub source: IndexEntrySource,
    /// The [`content_sha256`] of the package.
    pub sha256: String,
    /// The version requirements of the package's `[dependencies]`. A package with several
    /// distinct compatibility series is stored as an ascending list of two or more versions (E34).
    pub dependencies: BTreeMap<String, Vec<Version>>,
}

/// Reads the registry index file of package `name`:
/// `{"name": "<name>", "versions": [{"version", "git", "rev", "sha256", "dependencies"}, ...]}`,
/// where a version that is published as a `.tzlib` has `tzlib` in place of `git` and `rev`
/// (E29). A dependency value is a single version string, or an ascending array of two or more
/// versions with distinct compatibility series (E34). Every key is required, unknown and duplicate
/// keys are errors, and each version occurs once. An error is the detail for the diagnostic.
pub fn parse_index(name: &str, text: &str) -> Result<BTreeMap<Version, IndexEntry>, String> {
    use serde_json::Value;
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    if let Some((key, _)) = duplicate_json_key(text) {
        return Err(format!("duplicate key '{key}'"));
    }
    let object = value.as_object().ok_or("expected an object")?;
    if let Some(key) = object
        .keys()
        .find(|key| !matches!(key.as_str(), "name" | "versions"))
    {
        return Err(format!("unknown key '{key}'"));
    }
    if object.get("name").and_then(Value::as_str) != Some(name) {
        return Err(format!("name must be \"{name}\""));
    }
    let mut versions = BTreeMap::new();
    for version in object
        .get("versions")
        .and_then(Value::as_array)
        .ok_or("versions must be an array")?
    {
        let fields = version
            .as_object()
            .ok_or("each version must be an object")?;
        if let Some(key) = fields.keys().find(|key| {
            !matches!(
                key.as_str(),
                "version" | "git" | "rev" | "tzlib" | "sha256" | "dependencies"
            )
        }) {
            return Err(format!("unknown version key '{key}'"));
        }
        let field = |key: &str| {
            fields
                .get(key)
                .and_then(Value::as_str)
                .ok_or_else(|| format!("each version needs a string {key}"))
        };
        let number = Version::parse(field("version")?)
            .ok_or_else(|| format!("invalid version '{}'", field("version").unwrap_or_default()))?;
        let git = fields.contains_key("git") || fields.contains_key("rev");
        let source = match (fields.contains_key("tzlib"), git) {
            (true, true) => {
                return Err(format!("version {number} has both tzlib and git or rev"));
            }
            (true, false) => IndexEntrySource::Tzlib {
                url: field("tzlib")?.to_owned(),
            },
            (false, true) => IndexEntrySource::Git {
                git: field("git")?.to_owned(),
                rev: field("rev")?.to_owned(),
            },
            (false, false) => {
                return Err(format!("version {number} needs git and rev, or tzlib"));
            }
        };
        let entry = IndexEntry {
            source,
            sha256: field("sha256")?.to_owned(),
            dependencies: fields
                .get("dependencies")
                .and_then(Value::as_object)
                .ok_or_else(|| format!("version {number} needs a dependencies object"))?
                .iter()
                .map(|(dependency, requirement)| {
                    if namespace(dependency, Span::default()).is_err() {
                        return Err(format!(
                            "invalid dependency '{dependency}' of version {number}"
                        ));
                    }
                    let invalid = |detail: &str| {
                        format!("invalid dependency '{dependency}' of version {number}: {detail}")
                    };
                    let versions = match requirement {
                        Value::String(text) => {
                            let version = Version::parse(text).ok_or_else(|| {
                                format!("invalid dependency '{dependency}' of version {number}")
                            })?;
                            vec![version]
                        }
                        Value::Array(items) => {
                            if items.len() < 2 {
                                return Err(invalid("a version array needs at least two versions"));
                            }
                            let mut parsed = Vec::with_capacity(items.len());
                            let mut series_seen = BTreeSet::new();
                            for item in items {
                                let version = item
                                    .as_str()
                                    .and_then(Version::parse)
                                    .ok_or_else(|| invalid("expected a version string in array"))?;
                                if let Some(&prev) = parsed.last()
                                    && version <= prev
                                {
                                    return Err(invalid("versions must be in ascending order"));
                                }
                                if !series_seen.insert(version.series()) {
                                    return Err(invalid("duplicate version series"));
                                }
                                parsed.push(version);
                            }
                            parsed
                        }
                        _ => {
                            return Err(format!(
                                "invalid dependency '{dependency}' of version {number}"
                            ));
                        }
                    };
                    Ok((dependency.clone(), versions))
                })
                .collect::<Result<_, _>>()?,
        };
        match &entry.source {
            IndexEntrySource::Git { git, rev } => {
                if !valid_git_url(git) {
                    return Err(format!("invalid git url of version {number}"));
                }
                if !valid_rev(rev) {
                    return Err(format!("invalid rev of version {number}"));
                }
            }
            IndexEntrySource::Tzlib { url } => {
                if !valid_tzlib_url(url) {
                    return Err(format!("invalid tzlib url of version {number}"));
                }
            }
        }
        if !lowercase_hex(&entry.sha256, 64) {
            return Err(format!("invalid sha256 of version {number}"));
        }
        let dependency_count: usize = entry.dependencies.values().map(Vec::len).sum();
        if dependency_count > 1024 {
            return Err(format!("version {number} has more than 1024 dependencies"));
        }
        if versions.insert(number, entry).is_some() {
            return Err(format!("duplicate version {number}"));
        }
    }
    Ok(versions)
}

/// One version's entry for `index/<name>.json`, as `tsuzuri publish` prints it.
pub fn render_index_entry(version: Version, entry: &IndexEntry) -> String {
    use crate::diagnostic::json_string;
    let dependencies: Vec<_> = entry
        .dependencies
        .iter()
        .map(|(name, requirements)| {
            let rendered = match requirements.as_slice() {
                [single] => format!("\"{single}\""),
                many => {
                    let items: Vec<_> = many
                        .iter()
                        .map(|version| format!("\"{version}\""))
                        .collect();
                    format!("[{}]", items.join(", "))
                }
            };
            format!("    {}: {rendered}", json_string(name))
        })
        .collect();
    let source = match &entry.source {
        IndexEntrySource::Git { git, rev } => format!(
            "  \"git\": {},\n  \"rev\": {},\n",
            json_string(git),
            json_string(rev)
        ),
        IndexEntrySource::Tzlib { url } => format!("  \"tzlib\": {},\n", json_string(url)),
    };
    format!(
        "{{\n  \"version\": \"{version}\",\n{source}  \"sha256\": {},\n  \"dependencies\": {}\n}}\n",
        json_string(&entry.sha256),
        if dependencies.is_empty() {
            "{}".to_owned()
        } else {
            format!("{{\n{}\n  }}", dependencies.join(",\n"))
        }
    )
}

/// The SHA-256 of a package's files, keyed by `/`-separated paths relative to the
/// package root: its `Tsuzuri.toml` and every `.tz`, `.tt`, and `.tc` source.
pub fn content_sha256<Bytes: AsRef<[u8]>>(files: &BTreeMap<String, Bytes>) -> String {
    content_hash(files).hex()
}

/// [`content_sha256`] as the 32 bytes that the header of a `.tzlib` holds (E28).
pub fn content_digest<Bytes: AsRef<[u8]>>(files: &BTreeMap<String, Bytes>) -> [u8; 32] {
    content_hash(files).finalize()
}

fn content_hash<Bytes: AsRef<[u8]>>(files: &BTreeMap<String, Bytes>) -> crate::cache::Sha256 {
    let mut hash = crate::cache::Sha256::new();
    hash.field("tsuzuri-package", b"1");
    for (path, bytes) in files {
        hash.field("path", path.as_bytes());
        hash.field("bytes", bytes.as_ref());
    }
    hash
}

/// The first key that occurs twice in one object of `text`, which must be JSON
/// that `serde_json` accepted (`serde_json` keeps only the last duplicate), and the byte range
/// of its second occurrence, quotes included.
fn duplicate_json_key(text: &str) -> Option<(String, (usize, usize))> {
    let mut objects: Vec<Option<BTreeSet<String>>> = Vec::new();
    let mut expect_key = false;
    let mut characters = text.char_indices();
    while let Some((start, character)) = characters.next() {
        match character {
            '{' => {
                objects.push(Some(BTreeSet::new()));
                expect_key = true;
            }
            '[' => {
                objects.push(None);
                expect_key = false;
            }
            '}' | ']' => {
                objects.pop();
                expect_key = false;
            }
            ',' => expect_key = matches!(objects.last(), Some(Some(_))),
            '"' => {
                let mut escaped = false;
                let mut end = start;
                for (index, character) in characters.by_ref() {
                    if escaped {
                        escaped = false;
                    } else if character == '\\' {
                        escaped = true;
                    } else if character == '"' {
                        end = index;
                        break;
                    }
                }
                if std::mem::take(&mut expect_key) {
                    let key: String = serde_json::from_str(&text[start..=end]).ok()?;
                    if let Some(Some(keys)) = objects.last_mut()
                        && !keys.insert(key.clone())
                    {
                        return Some((key, (start, end + 1)));
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// A step into a JSON value: the value of an object's member, the key of the member (the last
/// step only), or an array's item.
#[derive(Clone, Copy)]
enum JsonStep<'a> {
    Member(&'a str),
    Key(&'a str),
    Item(usize),
}

/// The byte range in `text`, JSON that `serde_json` accepted without duplicate keys, of the
/// value at `path` or of the key that a last `Key` step names. `None` when there is none.
fn json_span(text: &str, path: &[JsonStep<'_>]) -> Option<(usize, usize)> {
    let mut scan = JsonScan {
        bytes: text.as_bytes(),
        at: 0,
    };
    for (index, step) in path.iter().enumerate() {
        scan.space();
        match *step {
            JsonStep::Item(wanted) => {
                scan.eat(b'[')?;
                for _ in 0..wanted {
                    scan.value()?;
                    scan.space();
                    scan.eat(b',')?;
                }
            }
            JsonStep::Member(name) | JsonStep::Key(name) => {
                scan.eat(b'{')?;
                loop {
                    scan.space();
                    let start = scan.at;
                    scan.string()?;
                    let key = (start, scan.at);
                    scan.space();
                    scan.eat(b':')?;
                    if serde_json::from_str::<String>(&text[key.0..key.1]).ok()? == name {
                        if matches!(step, JsonStep::Key(_)) {
                            return (index + 1 == path.len()).then_some(key);
                        }
                        break;
                    }
                    scan.value()?;
                    scan.space();
                    scan.eat(b',')?;
                }
            }
        }
    }
    scan.value()
}

/// A cursor over valid JSON for [`json_span`].
struct JsonScan<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl JsonScan<'_> {
    fn space(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> Option<()> {
        (self.bytes.get(self.at) == Some(&byte)).then(|| self.at += 1)
    }

    /// Passes a string at the cursor.
    fn string(&mut self) -> Option<()> {
        self.eat(b'"')?;
        loop {
            match *self.bytes.get(self.at)? {
                b'\\' => self.at += 2,
                b'"' => {
                    self.at += 1;
                    return Some(());
                }
                _ => self.at += 1,
            }
        }
    }

    /// Passes the value after the cursor and returns its range.
    fn value(&mut self) -> Option<(usize, usize)> {
        self.space();
        let start = self.at;
        match *self.bytes.get(self.at)? {
            b'"' => self.string()?,
            b'{' | b'[' => {
                let mut depth = 0usize;
                loop {
                    match *self.bytes.get(self.at)? {
                        b'"' => {
                            self.string()?;
                            continue;
                        }
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                self.at += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    self.at += 1;
                }
            }
            b'}' | b']' | b',' | b':' => return None,
            _ => {
                while self.bytes.get(self.at).is_some_and(|byte| {
                    !matches!(byte, b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')
                }) {
                    self.at += 1;
                }
            }
        }
        Some((start, self.at))
    }
}

pub fn namespace(name: &str, span: Span) -> Result<String, Diagnostic> {
    if name.len() > 255
        || !name.split('-').all(|part| {
            part.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
    {
        return Err(Diagnostic::of(
            DiagnosticKind::InvalidPackageName,
            "package names must be lowercase ASCII kebab-case (at most 255 bytes)",
            span,
        ));
    }
    Ok(name
        .split('-')
        .map(|part| {
            let mut segment = part.to_owned();
            segment[..1].make_ascii_uppercase();
            segment
        })
        .collect())
}

/// Whether `text` can be a package's default namespace: identifiers joined by
/// `::`, at most 16 segments and 255 bytes, whose first segment is neither
/// the std namespace nor a standard library module name.
pub fn valid_namespace(text: &str) -> bool {
    use crate::syntax::{Token, TokenKind};
    text.len() <= 255
        && text.split("::").count() <= 16
        && text.split("::").next().is_some_and(|first| {
            first != crate::stdlib::NAMESPACE && !crate::stdlib::is_reserved_module(first)
        })
        && text.split("::").all(|segment| {
            segment != "_" && crate::lexer::lex(segment, Edition::LATEST).is_ok_and(|tokens| {
                matches!(
                    tokens.as_slice(),
                    [Token { kind: TokenKind::Ident(name), .. }, Token { kind: TokenKind::End, .. }]
                        if name == segment
                )
            })
        })
}

/// Creates a project in an empty or missing `directory`: `Tsuzuri.toml`, `Main.tz`, and
/// `.gitignore`, and with `agent_files`, `AGENTS.md` and `llms.txt` for AI agents (G21).
pub fn create_project(
    directory: &Path,
    namespace: Option<&str>,
    agent_files: bool,
) -> Result<Vec<PathBuf>, Diagnostic> {
    let error =
        |kind: DiagnosticKind, message: String| Diagnostic::of(kind, message, Span::default());
    let resolved = std::fs::canonicalize(directory).unwrap_or_else(|_| directory.to_owned());
    let folder = resolved
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let name = package_name(folder);
    let namespace = match namespace {
        Some(namespace) if valid_namespace(namespace) => namespace.to_owned(),
        Some(namespace) => {
            return Err(error(DiagnosticKind::InvalidNamespaceArgument, format!(
                "invalid namespace '{namespace}'; use identifiers joined by '::' such as Acme::Tools, at most 16 segments and 255 bytes, that do not start with 'std' or a standard library module name"
            )));
        }
        None => self::namespace(&name, Span::default())
            .ok()
            .filter(|namespace| valid_namespace(namespace))
            .ok_or_else(|| {
                error(DiagnosticKind::CannotDeriveNamespace, format!(
                    "cannot derive a namespace from the folder name '{folder}'; pass --namespace"
                ))
            })?,
    };
    let io = |action: &str, path: &Path, cause: std::io::Error| {
        error(
            DiagnosticKind::NewProjectIoFailure,
            format!("cannot {action} '{}': {cause}", path.display()),
        )
    };
    match std::fs::read_dir(directory) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(error(
                    DiagnosticKind::NewProjectFolderNotEmpty,
                    format!(
                        "'{}' is not empty; choose a new or empty folder so that no file is overwritten",
                        directory.display()
                    ),
                ));
            }
        }
        Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(directory).map_err(|cause| io("create", directory, cause))?;
        }
        Err(cause) => return Err(io("read", directory, cause)),
    }
    let files = [
        (
            "Tsuzuri.toml",
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nnamespace = \"{namespace}\"\n"
            ),
        ),
        (
            "Main.tz",
            format!(
                "namespace {namespace}\n\ndef main :: unit -> i32 = \\() ->\n    do! IO.puts \"Hello, Tsuzuri!\"\n    0\n\ntest \"adds numbers\" = assert (1 + 2 == 3)\n"
            ),
        ),
        (".gitignore", ".tsuzuri/\ntarget/\n".to_owned()),
    ];
    let values = crate::guide::Values {
        name: &name,
        namespace: &namespace,
        version: env!("CARGO_PKG_VERSION"),
    };
    let agents = [
        ("AGENTS.md", crate::guide::agents_md(&values)),
        ("llms.txt", crate::guide::llms_txt(&values)),
    ];
    let files = files
        .into_iter()
        .chain(agents.into_iter().filter(|_| agent_files));
    let mut created = Vec::new();
    for (file, text) in files {
        let path = directory.join(file);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut handle| std::io::Write::write_all(&mut handle, text.as_bytes()))
            .map_err(|cause| io("create", &path, cause))?;
        created.push(path);
    }
    Ok(created)
}

/// A kebab-case package name for a folder name such as `MyApp` or
/// `hello_world`, or `app` when the folder name has no usable letters.
fn package_name(folder: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut previous = ' ';
    for character in folder.chars() {
        if !character.is_ascii_alphanumeric() {
            previous = ' ';
            continue;
        }
        if previous == ' ' || character.is_ascii_uppercase() && previous.is_ascii_lowercase() {
            words.push(String::new());
        }
        if let Some(word) = words.last_mut() {
            word.push(character.to_ascii_lowercase());
        }
        previous = character;
    }
    let name = words
        .into_iter()
        .filter(|word| word.starts_with(|first: char| first.is_ascii_lowercase()))
        .collect::<Vec<_>>()
        .join("-");
    if namespace(&name, Span::default()).is_ok() {
        name
    } else {
        "app".to_owned()
    }
}

pub fn parse_manifest(source: &str, source_id: usize) -> Result<Manifest, Diagnostic> {
    let whole = Span::new(0, source.len()).in_source(source_id);
    if source.len() > MAX_PACKAGE_FILE_BYTES {
        return Err(Diagnostic::of(
            DiagnosticKind::ManifestTooLarge,
            "package manifest exceeds 1 MiB",
            whole,
        ));
    }
    // Each diagnostic points at the body of the problem (a key, a value, or a section header),
    // or, when a token is missing, where it should be.
    let mut section = "";
    let mut sections = BTreeSet::new();
    let mut package: Option<Span> = None;
    let mut fields = BTreeMap::new();
    let mut dependencies = BTreeMap::new();
    let mut wasm = WasmSettings::default();
    let mut windows = WindowsSettings::default();
    let mut windows_keys = BTreeSet::new();
    let mut macos = MacosSettings::default();
    let mut native: Option<(crate::driver::LinkInputs, Span)> = None;
    let mut native_keys = BTreeSet::new();
    let mut macos_keys = BTreeSet::new();
    // The names that `icon` and `resources` take in `Contents/Resources`, and `embed` in `Contents/Frameworks`.
    let mut macos_resource_names: Vec<(PathBuf, Span)> = Vec::new();
    let mut macos_embed_names: Vec<(PathBuf, Span)> = Vec::new();
    // The value of `[macos] timestamp`, checked against `sign_identity` once the section is read (M16).
    let mut macos_timestamp_at: Option<Span> = None;
    let mut registry: Option<(Option<String>, Option<String>, Span)> = None;
    let mut capabilities: Option<(Option<CapabilitySet>, Span)> = None;
    // E31: the keys of `[sources]` that were read, and their directories in the order written.
    let mut sources_keys = BTreeSet::new();
    let mut sources_entries: Vec<(String, String)> = Vec::new();
    // The entries by their ASCII-lowercase path, as indices into `sources_entries`.
    let mut sources_folded: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut explicit_common = false;
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let mut cursor = Line::new(line, offset, source_id);
        offset += line.len();
        cursor.space();
        if cursor.rest.is_empty() || cursor.rest.starts_with('#') {
            continue;
        }
        if cursor.rest.starts_with('[') {
            let header = cursor.header();
            let next = if section.is_empty() {
                cursor.take("[package]").then_some("package")
            } else if cursor.take("[dependencies]") {
                Some("dependencies")
            } else if cursor.take("[sources]") {
                Some("sources")
            } else if cursor.take("[wasm]") {
                Some("wasm")
            } else if cursor.take("[registry]") {
                Some("registry")
            } else if cursor.take("[capabilities]") {
                Some("capabilities")
            } else if cursor.take("[windows]") {
                Some("windows")
            } else if cursor.take("[macos]") {
                Some("macos")
            } else {
                cursor.take("[native]").then_some("native")
            };
            match next {
                Some(next) if sections.insert(next) => section = next,
                _ => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ManifestSectionOrder,
                        "expected [package] followed by optional [dependencies], [sources], [wasm], [native], [registry], [capabilities], [windows] and [macos], each once",
                        header,
                    ));
                }
            }
            match section {
                "package" => package = Some(header),
                "native" => native = Some((crate::driver::LinkInputs::default(), header)),
                "registry" => registry = Some((None, None, header)),
                "capabilities" => capabilities = Some((None, header)),
                _ => {}
            }
            cursor.finish()?;
            continue;
        }
        let (key, key_span) = cursor.key()?;
        cursor.expect("=")?;
        let at_key = |kind: DiagnosticKind, message: &str| Diagnostic::of(kind, message, key_span);
        match section {
            "package" => {
                if !matches!(key.as_str(), "name" | "version" | "namespace") {
                    return Err(at_key(
                        DiagnosticKind::UnknownManifestKey,
                        "unknown package key; expected name, version, or namespace",
                    ));
                }
                const FIELD: &str = "package fields must be nonempty and occur exactly once";
                let (value, value_span) = cursor.string()?;
                if value.is_empty() {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InvalidPackageField,
                        FIELD,
                        value_span,
                    ));
                }
                if fields.insert(key, (value, value_span)).is_some() {
                    return Err(at_key(DiagnosticKind::InvalidPackageField, FIELD));
                }
            }
            "dependencies" => {
                namespace(&key, key_span)?;
                cursor.expect("{")?;
                let (mut form, mut form_span) = cursor.key()?;
                // E30: `package = "<name>"` comes before the form, so that two keys can name
                // two versions of one package.
                let mut package = None;
                if form == "package" {
                    cursor.expect("=")?;
                    let (name, name_span) = cursor.string()?;
                    namespace(&name, name_span)?;
                    cursor.expect(",")?;
                    package = Some(name);
                    (form, form_span) = cursor.key()?;
                }
                let (source, native, options) = match form.as_str() {
                    "path" => cursor.path_dependency()?,
                    "git" => {
                        let (source, options) = cursor.git_dependency()?;
                        (source, false, options)
                    }
                    "version" => {
                        let (source, options) = cursor.registry_dependency()?;
                        (source, false, options)
                    }
                    "tzlib" => {
                        let (source, options) = cursor.tzlib_dependency()?;
                        (source, false, options)
                    }
                    "rev" | "branch" | "tag" => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::InvalidGitDependency,
                            GIT_FORM,
                            form_span,
                        ));
                    }
                    "sha256" => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::InvalidTzlibDependency,
                            TZLIB_FORM,
                            form_span,
                        ));
                    }
                    _ => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::InvalidDependencyForm,
                            "expected a path, git, version, or tzlib dependency",
                            form_span,
                        ));
                    }
                };
                if dependencies
                    .insert(
                        key.clone(),
                        Dependency {
                            package: package.unwrap_or(key),
                            namespace: options.namespace,
                            source,
                            span: cursor.since(key_span.start),
                            native,
                            trusted: options.trusted,
                            capabilities: options.capabilities,
                        },
                    )
                    .is_some()
                {
                    return Err(at_key(
                        DiagnosticKind::DuplicateDependency,
                        "duplicate package dependency",
                    ));
                }
                if dependencies.len() > 1024 {
                    return Err(at_key(
                        DiagnosticKind::TooManyDependencies,
                        "a package may have at most 1024 dependencies",
                    ));
                }
            }
            "sources" => {
                if key != "common"
                    && key != "excludes"
                    && !SourceTargetKey::ALL
                        .iter()
                        .any(|target| target.name() == key)
                {
                    return Err(at_key(
                        DiagnosticKind::UnknownManifestKey,
                        "unknown sources key; expected common, excludes, macos, windows, linux, unix, or wasm",
                    ));
                }
                if !sources_keys.insert(key.clone()) {
                    return Err(at_key(
                        DiagnosticKind::DuplicateManifestKey,
                        "sources keys must occur at most once",
                    ));
                }
                let invalid = |message: &str, span: Span| {
                    Diagnostic::of(DiagnosticKind::InvalidSourcesEntry, message, span)
                };
                let values = cursor.string_array_of(
                    DiagnosticKind::InvalidSourcesEntry,
                    "sources keys take an array of directories on one line, such as [\"MacOS\", \"backends/metal\"]",
                )?;
                // `common = ["*"]` is `common` left out: every directory that no other key lists.
                let all = key == "common" && values.len() == 1 && values[0].0 == "*";
                explicit_common |= key == "common" && !all;
                for (value, span) in values.into_iter().filter(|_| !all) {
                    if value == "*" {
                        return Err(invalid(
                            "\"*\" is written alone and only as common = [\"*\"]; list directories in the other keys",
                            span,
                        ));
                    }
                    if !valid_sources_directory(&value) {
                        return Err(invalid(
                            "a sources entry is a directory below the package root with '/' between its parts, such as \"backends/metal\"; '.', '..', hidden directories, '\\\\', ':', and the pattern characters '*', '?', and '[' are not accepted",
                            span,
                        ));
                    }
                    // What the entry is to each entry before it, ASCII case aside: the same
                    // directory, or one of the two inside the other. Only the entries at its
                    // case-folded path, at a directory that contains it and inside it can be
                    // either, and the first of them in the order written decides, as it would
                    // among all the entries before it. Of those inside it, the first is enough:
                    // each of them is an error, and none of them comes with an entry at the path
                    // or above it, which it would have met.
                    let folded = value.to_ascii_lowercase();
                    let target = |key: &str| key != "common" && key != "excludes";
                    let mut related: Vec<usize> = folded
                        .match_indices('/')
                        .map(|(end, _)| &folded[..end])
                        .chain([folded.as_str()])
                        .filter_map(|path| sources_folded.get(path))
                        .flatten()
                        .copied()
                        .collect();
                    related.extend(
                        sources_folded
                            .range(format!("{folded}/")..format!("{folded}0"))
                            .flat_map(|(_, entries)| entries.iter().copied())
                            .min(),
                    );
                    related.sort_unstable();
                    #[cfg(test)]
                    SOURCES_COMPARED.with(|count| count.set(count.get() + related.len()));
                    for (other_key, other) in related.iter().map(|&index| &sources_entries[index]) {
                        let other_folded = other.to_ascii_lowercase();
                        let (kind, message) = if value == *other && *other_key == key {
                            (
                                DiagnosticKind::DuplicateSourcesEntry,
                                format!("directory '{value}' is listed twice in {key}"),
                            )
                        } else if value == *other && target(other_key) && target(&key) {
                            continue;
                        } else if value == *other {
                            (
                                DiagnosticKind::DuplicateSourcesEntry,
                                format!(
                                    "directory '{value}' is listed in {other_key} and in {key}; only the target keys macos, windows, linux, unix, and wasm share a directory"
                                ),
                            )
                        } else if folded == other_folded {
                            (
                                DiagnosticKind::DuplicateSourcesEntry,
                                format!(
                                    "directories '{other}' and '{value}' differ only in case; write a directory the same way everywhere"
                                ),
                            )
                        } else if at_or_below(&folded, &other_folded) {
                            (
                                DiagnosticKind::NestedSourcesDirectory,
                                format!(
                                    "directory '{value}' is inside '{other}', which {other_key} lists; a listed directory cannot contain another"
                                ),
                            )
                        } else if at_or_below(&other_folded, &folded) {
                            (
                                DiagnosticKind::NestedSourcesDirectory,
                                format!(
                                    "directory '{value}' contains '{other}', which {other_key} lists; a listed directory cannot contain another"
                                ),
                            )
                        } else {
                            continue;
                        };
                        return Err(Diagnostic::of(kind, message, span));
                    }
                    sources_folded
                        .entry(folded)
                        .or_default()
                        .push(sources_entries.len());
                    sources_entries.push((key.clone(), value));
                }
            }
            "wasm" => {
                let slot = match key.as_str() {
                    "max-memory" => &mut wasm.max_memory,
                    "stack-size" => &mut wasm.stack_size,
                    _ => {
                        return Err(at_key(
                            DiagnosticKind::UnknownManifestKey,
                            "unknown wasm key; expected max-memory or stack-size",
                        ));
                    }
                };
                let (text, value_span) = cursor.string()?;
                let size = parse_size(&text).ok_or_else(|| {
                    Diagnostic::of(DiagnosticKind::InvalidWasmSize, "WASM sizes must be a quoted byte count or a number followed by KiB, MiB, or GiB, such as \"64MiB\"", value_span)
                })?;
                if slot.replace(size).is_some() {
                    return Err(at_key(
                        DiagnosticKind::DuplicateManifestKey,
                        "wasm keys must occur at most once",
                    ));
                }
            }
            "registry" => {
                let (index, rev, _) = registry
                    .as_mut()
                    .expect("the [registry] header precedes its keys");
                let (value, value_span) = cursor.string()?;
                let (slot, valid, rule) = match key.as_str() {
                    "index" => (index, valid_git_url(&value), GIT_URL_RULE),
                    "rev" => (rev, valid_rev(&value), GIT_REV_RULE),
                    _ => {
                        return Err(at_key(
                            DiagnosticKind::UnknownManifestKey,
                            "unknown registry key; expected index or rev",
                        ));
                    }
                };
                if !valid {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InvalidRegistrySetting,
                        rule,
                        value_span,
                    ));
                }
                if slot.replace(value).is_some() {
                    return Err(at_key(
                        DiagnosticKind::DuplicateManifestKey,
                        "registry keys must occur at most once",
                    ));
                }
            }
            "capabilities" => {
                let (allow, _) = capabilities
                    .as_mut()
                    .expect("the [capabilities] header precedes its keys");
                if key != "allow" {
                    return Err(at_key(
                        DiagnosticKind::UnknownManifestKey,
                        "unknown capabilities key; expected allow",
                    ));
                }
                let names = cursor.capability_names("allow")?;
                if allow.replace(names).is_some() {
                    return Err(at_key(
                        DiagnosticKind::DuplicateManifestKey,
                        "capabilities keys must occur at most once",
                    ));
                }
            }
            "native" => {
                const FORM: &str = "expected [native] keys link, libraries, search, frameworks, framework_search or rpath, each an array of strings on one line";
                if !matches!(
                    key.as_str(),
                    "link" | "libraries" | "search" | "frameworks" | "framework_search" | "rpath"
                ) || !native_keys.insert(key.clone())
                {
                    return Err(at_key(DiagnosticKind::InvalidNativeSection, FORM));
                }
                let values = cursor.string_array(FORM)?;
                let inputs = &mut native
                    .as_mut()
                    .expect("the [native] header precedes its keys")
                    .0;
                match key.as_str() {
                    "libraries" => {
                        if let Some((message, span)) = values.iter().find_map(|(name, span)| {
                            crate::driver::library_name_error(name).map(|message| (message, *span))
                        }) {
                            return Err(Diagnostic::of(
                                DiagnosticKind::InvalidNativeLibraryName,
                                message,
                                span,
                            ));
                        }
                        inputs.libraries = values.into_iter().map(|(name, _)| name).collect();
                    }
                    "frameworks" => {
                        if let Some((message, span)) = values.iter().find_map(|(name, span)| {
                            crate::driver::framework_name_error(name).map(|message| {
                                (
                                    message
                                        .replace("--framework AppKit", "frameworks = [\"AppKit\"]"),
                                    *span,
                                )
                            })
                        }) {
                            return Err(Diagnostic::of(
                                DiagnosticKind::InvalidNativeFrameworkName,
                                message,
                                span,
                            ));
                        }
                        inputs.frameworks = values.into_iter().map(|(name, _)| name).collect();
                    }
                    "rpath" => {
                        if let Some((message, span)) = values.iter().find_map(|(value, span)| {
                            crate::driver::rpath_error(value).map(|message| (message, *span))
                        }) {
                            return Err(Diagnostic::of(
                                DiagnosticKind::InvalidNativeRpath,
                                message,
                                span,
                            ));
                        }
                        inputs.rpaths = values.into_iter().map(|(value, _)| value).collect();
                    }
                    _ => {
                        let paths = values
                            .into_iter()
                            .map(|(value, span)| {
                                relative_path(value).ok_or_else(|| {
                                    Diagnostic::of(
                                        DiagnosticKind::InvalidNativePath,
                                        if key == "framework_search" {
                                            "link, search and framework_search paths must be nonempty relative paths"
                                        } else {
                                            "link and search paths must be nonempty relative paths"
                                        },
                                        span,
                                    )
                                })
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        match key.as_str() {
                            "link" => inputs.paths = paths,
                            "search" => inputs.search = paths,
                            "framework_search" => inputs.framework_search = paths,
                            _ => unreachable!(),
                        }
                    }
                }
            }
            "windows" => {
                if !matches!(
                    key.as_str(),
                    "subsystem" | "manifest" | "icon" | "version" | "resources"
                ) {
                    return Err(at_key(
                        DiagnosticKind::UnknownManifestKey,
                        &format!("unknown windows key; expected {WINDOWS_KEYS}"),
                    ));
                }
                if !windows_keys.insert(key.clone()) {
                    return Err(at_key(
                        DiagnosticKind::DuplicateManifestKey,
                        "windows keys must occur at most once",
                    ));
                }
                let invalid = |message: &str, span: Span| {
                    Diagnostic::of(DiagnosticKind::InvalidWindowsSetting, message, span)
                };
                const PATHS: &str = "windows paths must be nonempty relative paths";
                match key.as_str() {
                    "subsystem" => {
                        let (text, value_span) = cursor.string()?;
                        let value = match text.as_str() {
                            "console" => crate::driver::Subsystem::Console,
                            "windows" => crate::driver::Subsystem::Windows,
                            _ => {
                                return Err(invalid(
                                    "subsystem must be \"console\" or \"windows\"",
                                    value_span,
                                ));
                            }
                        };
                        windows.subsystem = Some(value);
                    }
                    "manifest" | "icon" => {
                        let (text, value_span) = cursor.string()?;
                        let path = relative_path(text).ok_or_else(|| invalid(PATHS, value_span))?;
                        if key == "manifest" {
                            windows.manifest = Some(path);
                        } else {
                            windows.icon = Some(path);
                        }
                    }
                    "version" => {
                        let (text, value_span) = cursor.string()?;
                        let Some(parts) = parse_windows_version(&text) else {
                            return Err(invalid(
                                "version must be MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH.BUILD with each part from 0 to 65535",
                                value_span,
                            ));
                        };
                        windows.version = Some((text, parts));
                    }
                    "resources" => {
                        const FORM: &str = "resources must be an array of relative paths on one line, such as [\"dialogs.rc\"]";
                        let values =
                            cursor.string_array_of(DiagnosticKind::InvalidWindowsSetting, FORM)?;
                        let mut paths = Vec::with_capacity(values.len());
                        for (value, span) in values {
                            let path = relative_path(value).ok_or_else(|| invalid(PATHS, span))?;
                            let valid_ext = path.extension().is_some_and(|ext| {
                                ext.eq_ignore_ascii_case("rc") || ext.eq_ignore_ascii_case("res")
                            });
                            if !valid_ext {
                                return Err(invalid(
                                    "windows resources must be .rc or .res files",
                                    span,
                                ));
                            }
                            paths.push(path);
                        }
                        windows.resources = paths;
                    }
                    _ => unreachable!(),
                }
            }
            "macos" => {
                if !matches!(
                    key.as_str(),
                    "min_version"
                        | "bundle_id"
                        | "name"
                        | "version"
                        | "build"
                        | "icon"
                        | "resources"
                        | "embed"
                        | "info_plist"
                        | "category"
                        | "ui_element"
                        | "sign_identity"
                        | "entitlements"
                        | "hardened_runtime"
                        | "timestamp"
                ) {
                    return Err(at_key(
                        DiagnosticKind::UnknownManifestKey,
                        &format!("unknown macos key; expected {MACOS_KEYS}"),
                    ));
                }
                let invalid = |message: &str, span: Span| {
                    Diagnostic::of(DiagnosticKind::InvalidMacosSetting, message, span)
                };
                const PATHS: &str = "macos paths must be nonempty relative paths";
                match key.as_str() {
                    "ui_element" | "hardened_runtime" | "timestamp" => {
                        cursor.space();
                        let at = cursor.here();
                        let value = if cursor.take("true") {
                            true
                        } else if cursor.take("false") {
                            false
                        } else {
                            return Err(invalid(&format!("{key} must be true or false"), at));
                        };
                        match key.as_str() {
                            "ui_element" => macos.ui_element = Some(value),
                            "hardened_runtime" => macos.hardened_runtime = Some(value),
                            _ => {
                                macos.timestamp = Some(value);
                                macos_timestamp_at = Some(cursor.since(at.start));
                            }
                        }
                    }
                    "resources" | "embed" => {
                        const FORM: &str = "resources and embed must be arrays of relative paths on one line, such as [\"assets/help\"]";
                        let values =
                            cursor.string_array_of(DiagnosticKind::InvalidMacosSetting, FORM)?;
                        let names = if key == "embed" {
                            &mut macos_embed_names
                        } else {
                            &mut macos_resource_names
                        };
                        let mut paths = Vec::new();
                        for (value, span) in values {
                            let path = macos_path(value).ok_or_else(|| invalid(PATHS, span))?;
                            names.push((path.clone(), span));
                            paths.push(path);
                        }
                        if key == "embed" {
                            macos.embed = paths;
                        } else {
                            macos.resources = paths;
                        }
                    }
                    _ => {
                        let (text, value_span) = cursor.string()?;
                        match key.as_str() {
                            "min_version" => {
                                let Some(value) = crate::target::MacosVersion::parse(&text) else {
                                    return Err(invalid(
                                        "min_version must be a macOS version 12.0 or later, such as \"13.0\"",
                                        value_span,
                                    ));
                                };
                                macos.min_version = Some((value, value_span));
                            }
                            "bundle_id" => {
                                if !valid_bundle_id(&text) {
                                    return Err(invalid(
                                        "bundle_id must be a reverse-DNS name of letters, digits, '-' and '.', such as \"dev.example.app\"",
                                        value_span,
                                    ));
                                }
                                macos.bundle_id = Some(text);
                            }
                            "name" => {
                                if text.is_empty()
                                    || text.contains('/')
                                    || text.chars().any(char::is_control)
                                {
                                    return Err(invalid(
                                        "name must be nonempty and must not contain '/' or control characters",
                                        value_span,
                                    ));
                                }
                                macos.name = Some(text);
                            }
                            "version" | "build" => {
                                if !valid_bundle_version(&text) {
                                    return Err(invalid(
                                        &format!(
                                            "{key} must be one to three integers separated by '.', such as \"1.2.3\""
                                        ),
                                        value_span,
                                    ));
                                }
                                if key == "version" {
                                    macos.version = Some(text);
                                } else {
                                    macos.build = Some(text);
                                }
                            }
                            "icon" => {
                                let path = macos_path(text).filter(|path| {
                                    path.extension().is_some_and(|extension| {
                                        extension.eq_ignore_ascii_case("icns")
                                    })
                                });
                                let Some(path) = path else {
                                    return Err(invalid(
                                        "icon must be a relative path to an .icns file",
                                        value_span,
                                    ));
                                };
                                macos_resource_names.push((path.clone(), value_span));
                                macos.icon = Some(path);
                            }
                            "info_plist" => {
                                macos.info_plist = Some(
                                    macos_path(text).ok_or_else(|| invalid(PATHS, value_span))?,
                                );
                            }
                            "entitlements" => {
                                macos.entitlements = Some(
                                    macos_path(text).ok_or_else(|| invalid(PATHS, value_span))?,
                                );
                            }
                            "sign_identity" => {
                                // Passed to codesign as one argument, never through a shell (M16 D1).
                                if text.is_empty() || text.chars().any(char::is_control) {
                                    return Err(invalid(
                                        "sign_identity must be nonempty and must not contain control characters",
                                        value_span,
                                    ));
                                }
                                macos.sign_identity = Some(text);
                            }
                            "category" => {
                                if !valid_category(&text) {
                                    return Err(invalid(
                                        "category must start with \"public.app-category.\", such as \"public.app-category.developer-tools\"",
                                        value_span,
                                    ));
                                }
                                macos.category = Some(text);
                            }
                            _ => unreachable!("the key was checked above"),
                        }
                    }
                }
                // After the value, as before: a repeated key with a malformed value reports the value.
                if !macos_keys.insert(key.clone()) {
                    return Err(at_key(
                        DiagnosticKind::DuplicateManifestKey,
                        "macos keys must occur at most once",
                    ));
                }
                if let Some((name, span)) = repeated_file_name(&macos_resource_names) {
                    return Err(invalid(
                        &format!("resources and icon must not repeat the file name '{name}'"),
                        span,
                    ));
                }
                if let Some((name, span)) = repeated_file_name(&macos_embed_names) {
                    return Err(invalid(
                        &format!("embed must not repeat the file name '{name}'"),
                        span,
                    ));
                }
            }
            _ => {
                return Err(at_key(
                    DiagnosticKind::ManifestSectionOrder,
                    "expected [package] before fields",
                ));
            }
        }
        cursor.finish()?;
    }
    // M16: a timestamp is a property of a Developer ID signature; an ad-hoc one silently carries none.
    if macos.timestamp == Some(true)
        && macos
            .sign_identity
            .as_deref()
            .is_none_or(|identity| identity == "-")
    {
        return Err(Diagnostic::of(
            DiagnosticKind::InvalidMacosSetting,
            MACOS_TIMESTAMP_NEEDS_IDENTITY,
            macos_timestamp_at.expect("a timestamp value has a span"),
        ));
    }
    let missing = || {
        Diagnostic::of(
            DiagnosticKind::MissingPackageField,
            "[package] requires name and version",
            package.unwrap_or(whole),
        )
    };
    let registry = match registry {
        None => None,
        Some((Some(index), rev, span)) => Some(Registry { index, rev, span }),
        Some((None, _, span)) => {
            return Err(Diagnostic::of(
                DiagnosticKind::MissingRegistryIndex,
                "[registry] requires index = \"https://...\"",
                span,
            ));
        }
    };
    let capabilities = match capabilities {
        None => None,
        Some((Some(allow), span)) => Some((allow, span)),
        Some((None, span)) => {
            return Err(Diagnostic::of(
                DiagnosticKind::MissingCapabilitiesAllow,
                "[capabilities] requires allow = [\"fs\", ...]",
                span,
            ));
        }
    };
    let (name, name_span) = fields.remove("name").ok_or_else(missing)?;
    let (version, version_span) = fields.remove("version").ok_or_else(missing)?;
    let derived = namespace(&name, name_span)?;
    let (namespace, namespace_span) = match fields.remove("namespace") {
        Some((namespace, span)) if !valid_namespace(&namespace) => {
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidPackageNamespace,
                "package namespace must be identifiers joined by '::' such as \"Acme::Tools\", at most 16 segments and 255 bytes, that do not start with 'std' or a standard library module name",
                span,
            ));
        }
        // Namespaces are dotted inside the compiler, as module keys are.
        Some((namespace, span)) => (namespace.replace("::", "."), span),
        None => (derived, name_span),
    };
    let listed = |key: &str| -> Vec<String> {
        sources_entries
            .iter()
            .filter(|(listed, _)| listed == key)
            .map(|(_, directory)| directory.clone())
            .collect()
    };
    let sources = SourcesSettings {
        // `common = []` lists no directory, which is not `common` left out.
        common: if explicit_common {
            CommonSources::Explicit(listed("common"))
        } else {
            CommonSources::All
        },
        excludes: listed("excludes"),
        targets: SourceTargetKey::ALL
            .into_iter()
            .map(|target| (target, listed(target.name())))
            .filter(|(_, directories)| !directories.is_empty())
            .collect(),
    };
    Ok(Manifest {
        namespace,
        name,
        version,
        dependencies,
        wasm,
        native,
        registry,
        capabilities,
        windows,
        macos,
        sources,
        spans: PackageSpans {
            name: name_span,
            version: version_span,
            namespace: namespace_span,
        },
    })
}

/// A nonempty path that stays under the package root: `[dependencies]` and `[native]` paths.
fn relative_path(path: String) -> Option<PathBuf> {
    // Windows treats `/dir` and `C:dir` as non-absolute, but both escape the package root.
    let rooted = Path::new(&path).has_root()
        || matches!(
            Path::new(&path).components().next(),
            Some(Component::Prefix(_))
        );
    (!path.is_empty() && !path.contains('\0') && !rooted).then(|| path.into())
}

/// The keys of a dependency entry after its form that every form takes.
struct DependencyOptions {
    trusted: bool,
    namespace: Option<String>,
    capabilities: Option<CapabilitySet>,
}

/// One line of a manifest, read from left to right.
struct Line<'a> {
    /// What is left of the line, without its line end.
    rest: &'a str,
    /// The offset in the manifest just past the line's text, before its line end.
    end: usize,
    /// The offset just past the line's last character that is not a space or a tab.
    content_end: usize,
    source: usize,
}

impl<'a> Line<'a> {
    /// `line` starts at `start` in the manifest and may end with its line end.
    fn new(line: &'a str, start: usize, source: usize) -> Self {
        let text = line.trim_end_matches(['\r', '\n']);
        Self {
            rest: text,
            end: start + text.len(),
            content_end: start + text.trim_end_matches([' ', '\t']).len(),
            source,
        }
    }

    /// The offset of the start of `rest`.
    fn offset(&self) -> usize {
        self.end - self.rest.len()
    }

    /// From `start` to the start of `rest`.
    fn since(&self, start: usize) -> Span {
        Span::new(start, self.offset()).in_source(self.source)
    }

    /// The next character after spaces and tabs, or the empty span just past the line's last
    /// character: what stands where a token is expected.
    fn here(&self) -> Span {
        let rest = self.rest.trim_start_matches([' ', '\t']);
        let start = (self.end - rest.len()).min(self.content_end);
        let width = rest.chars().next().map_or(0, char::len_utf8);
        Span::new(start, start + width).in_source(self.source)
    }

    /// The section header at the start of `rest`: through its first `]`, or to the end of the
    /// line without one.
    fn header(&self) -> Span {
        let start = self.offset();
        let end = self
            .rest
            .find(']')
            .map_or(self.content_end, |at| start + at + 1);
        Span::new(start, end).in_source(self.source)
    }

    fn error(&self, kind: DiagnosticKind, message: &str) -> Diagnostic {
        Diagnostic::of(kind, message, self.here())
    }

    fn space(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', '\t']);
    }

    fn take(&mut self, token: &str) -> bool {
        self.space();
        if let Some(rest) = self.rest.strip_prefix(token) {
            self.rest = rest;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, token: &str) -> Result<(), Diagnostic> {
        if self.take(token) {
            Ok(())
        } else {
            Err(self.error(
                DiagnosticKind::ManifestSyntaxError,
                &format!("expected '{token}'"),
            ))
        }
    }

    /// A bare key and its span.
    fn key(&mut self) -> Result<(String, Span), Diagnostic> {
        self.space();
        let end = self
            .rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            .count();
        if end == 0 {
            return Err(self.error(DiagnosticKind::ManifestSyntaxError, "expected a bare key"));
        }
        let start = self.offset();
        let key = self.rest[..end].to_owned();
        self.rest = &self.rest[end..];
        Ok((key, self.since(start)))
    }

    /// A quoted string and its span, quotes included.
    fn string(&mut self) -> Result<(String, Span), Diagnostic> {
        self.expect("\"")?;
        let start = self.offset() - 1;
        let mut value = String::new();
        while let Some(character) = self.rest.chars().next() {
            let at = self.offset();
            self.rest = &self.rest[character.len_utf8()..];
            match character {
                '"' => return Ok((value, self.since(start))),
                '\\' => {
                    let Some(escaped) = self.rest.chars().next() else {
                        return Err(Diagnostic::of(
                            DiagnosticKind::ManifestSyntaxError,
                            "unterminated string escape",
                            self.since(at),
                        ));
                    };
                    self.rest = &self.rest[escaped.len_utf8()..];
                    value.push(match escaped {
                        '"' | '\\' => escaped,
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        _ => {
                            return Err(Diagnostic::of(
                                DiagnosticKind::ManifestSyntaxError,
                                "unsupported string escape; use \\\" \\\\ \\n \\r or \\t",
                                self.since(at),
                            ));
                        }
                    });
                }
                character if character.is_control() => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ManifestSyntaxError,
                        "unescaped control character in string",
                        self.since(at),
                    ));
                }
                character => value.push(character),
            }
        }
        Err(Diagnostic::of(
            DiagnosticKind::ManifestSyntaxError,
            "unterminated quoted string",
            self.since(start),
        ))
    }

    /// A one-line array of strings and their spans; `form` is the error for anything else.
    fn string_array(&mut self, form: &str) -> Result<Vec<(String, Span)>, Diagnostic> {
        self.string_array_of(DiagnosticKind::InvalidNativeSection, form)
    }

    /// [`Self::string_array`] for another section: `kind` is the kind of the error `form`.
    fn string_array_of(
        &mut self,
        kind: DiagnosticKind,
        form: &str,
    ) -> Result<Vec<(String, Span)>, Diagnostic> {
        if !self.take("[") {
            return Err(self.error(kind, form));
        }
        let mut values = Vec::new();
        while !self.take("]") {
            values.push(self.string()?);
            if !self.take(",") && !self.rest.trim_start().starts_with(']') {
                return Err(self.error(kind, form));
            }
        }
        Ok(values)
    }

    /// A one-line array of capability names after `key =` (E15): `allow` or `capabilities`.
    fn capability_names(&mut self, key: &str) -> Result<CapabilitySet, Diagnostic> {
        let form = format!(
            "{key} must be an array of capability names on one line, such as [\"fs\", \"time\"]"
        );
        if !self.take("[") {
            return Err(self.error(DiagnosticKind::InvalidCapabilities, &form));
        }
        let mut names = CapabilitySet::EMPTY;
        while !self.take("]") {
            self.space();
            if !self.rest.starts_with('"') {
                return Err(self.error(DiagnosticKind::InvalidCapabilities, &form));
            }
            let (name, span) = self.string()?;
            let Some(capability) = Capability::from_name(&name) else {
                return Err(Diagnostic::of(
                    DiagnosticKind::UnknownCapability,
                    format!(
                        "unknown capability '{name}'; expected one of {}",
                        Capability::NAMES
                    ),
                    span,
                ));
            };
            if names.contains(capability) {
                return Err(Diagnostic::of(
                    DiagnosticKind::DuplicateCapability,
                    format!("capability '{name}' is listed twice"),
                    span,
                ));
            }
            names.insert(capability);
            if !self.take(",") && !self.rest.trim_start().starts_with(']') {
                return Err(self.error(DiagnosticKind::InvalidCapabilities, &form));
            }
        }
        Ok(names)
    }

    /// `, capabilities = [...]` after the source keys of a dependency, if present (E15).
    fn dependency_capabilities(&mut self) -> Result<Option<CapabilitySet>, Diagnostic> {
        self.expect("=")?;
        self.capability_names("capabilities").map(Some)
    }

    fn finish(&mut self) -> Result<(), Diagnostic> {
        self.space();
        if self.rest.is_empty() || self.rest.starts_with('#') {
            Ok(())
        } else {
            Err(Diagnostic::of(
                DiagnosticKind::ManifestSyntaxError,
                "unexpected content after manifest field",
                Span::new(self.offset(), self.content_end).in_source(self.source),
            ))
        }
    }

    fn dependency_bool(&mut self, kind: DiagnosticKind, message: &str) -> Result<bool, Diagnostic> {
        self.expect("=")?;
        if self.take("true") {
            Ok(true)
        } else if self.take("false") {
            Ok(false)
        } else {
            Err(self.error(kind, message))
        }
    }

    /// The value of `namespace = "A::B"` in a dependency (E30), dotted as a package's namespace is.
    fn dependency_namespace(&mut self) -> Result<String, Diagnostic> {
        self.expect("=")?;
        let (text, span) = self.string()?;
        if !valid_namespace(&text) {
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidPackageNamespace,
                "dependency namespace must be identifiers joined by '::' such as \"Acme::Tools\", at most 16 segments and 255 bytes, that do not start with 'std' or a standard library module name",
                span,
            ));
        }
        Ok(text.replace("::", "."))
    }

    /// The rest of `{ path = "...", native = true, trusted = true, namespace = "...", capabilities = [...] }` after `path`, through `}`.
    fn path_dependency(
        &mut self,
    ) -> Result<(DependencySource, bool, DependencyOptions), Diagnostic> {
        const KEYS: &str = "only the path, native, trusted, namespace, and capabilities keys are supported in a dependency";
        self.expect("=")?;
        let (path, path_span) = self.string()?;
        // Windows treats `/dir` and `C:dir` as non-absolute, but both escape the package root.
        let rooted = Path::new(&path).has_root()
            || matches!(
                Path::new(&path).components().next(),
                Some(Component::Prefix(_))
            );
        if path.is_empty() || path.contains('\0') || rooted {
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidDependencyPath,
                "dependency path must be a nonempty relative path",
                path_span,
            ));
        }
        let mut native: Option<bool> = None;
        let mut trusted: Option<bool> = None;
        let mut namespace: Option<String> = None;
        let mut capabilities: Option<CapabilitySet> = None;
        while capabilities.is_none() && self.take(",") {
            let (key, key_span) = self.key()?;
            match key.as_str() {
                "namespace" => {
                    if namespace.is_some() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::DuplicateManifestKey,
                            "duplicate key 'namespace' in a dependency",
                            key_span,
                        ));
                    }
                    namespace = Some(self.dependency_namespace()?);
                }
                "native" => {
                    if native.is_some() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::DuplicateManifestKey,
                            "duplicate key 'native' in a dependency",
                            key_span,
                        ));
                    }
                    native = Some(self.dependency_bool(
                        DiagnosticKind::InvalidDependencyNativeFlag,
                        "native must be true or false",
                    )?);
                }
                "trusted" => {
                    if trusted.is_some() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::DuplicateManifestKey,
                            "duplicate key 'trusted' in a dependency",
                            key_span,
                        ));
                    }
                    trusted = Some(self.dependency_bool(
                        DiagnosticKind::InvalidDependencyTrustedFlag,
                        "trusted must be true or false",
                    )?);
                }
                "capabilities" => {
                    if capabilities.is_some() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::DuplicateManifestKey,
                            "duplicate key 'capabilities' in a dependency",
                            key_span,
                        ));
                    }
                    capabilities = self.dependency_capabilities()?;
                }
                _ => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::UnknownManifestKey,
                        KEYS,
                        key_span,
                    ));
                }
            }
        }
        self.expect("}")?;
        Ok((
            DependencySource::Path(path.into()),
            native.unwrap_or(false),
            DependencyOptions {
                trusted: trusted.unwrap_or(false),
                namespace,
                capabilities,
            },
        ))
    }

    /// The rest of `{ version = "1.2.3", trusted = true, capabilities = [...] }` after `version`, through `}`.
    fn registry_dependency(&mut self) -> Result<(DependencySource, DependencyOptions), Diagnostic> {
        if !self.take("=") {
            return Err(self.error(DiagnosticKind::InvalidRegistryDependency, VERSION_FORM));
        }
        let (text, span) = self.string()?;
        let version = Version::parse(&text).ok_or_else(|| {
            Diagnostic::of(
                DiagnosticKind::InvalidRegistryDependency,
                VERSION_RULE,
                span,
            )
        })?;
        let options =
            self.trailing_remote_options(DiagnosticKind::InvalidRegistryDependency, VERSION_FORM)?;
        if !self.take("}") {
            return Err(self.error(DiagnosticKind::InvalidRegistryDependency, VERSION_FORM));
        }
        Ok((DependencySource::Registry(version), options))
    }

    /// Optional `, capabilities = [...]`, `, trusted = true|false` and `, namespace = "..."`
    /// (E30) on a git, registry, or `.tzlib` url dependency; any other key is the dependency
    /// form's error.
    fn trailing_remote_options(
        &mut self,
        kind: DiagnosticKind,
        form: &str,
    ) -> Result<DependencyOptions, Diagnostic> {
        let mut trusted: Option<bool> = None;
        let mut namespace: Option<String> = None;
        let mut capabilities: Option<CapabilitySet> = None;
        while capabilities.is_none() && self.take(",") {
            let (key, key_span) = match self.key() {
                Ok(pair) => pair,
                Err(_) => return Err(self.error(kind, form)),
            };
            match key.as_str() {
                "namespace" => {
                    if namespace.is_some() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::DuplicateManifestKey,
                            "duplicate key 'namespace' in a dependency",
                            key_span,
                        ));
                    }
                    namespace = Some(self.dependency_namespace()?);
                }
                "capabilities" => {
                    if capabilities.is_some() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::DuplicateManifestKey,
                            "duplicate key 'capabilities' in a dependency",
                            key_span,
                        ));
                    }
                    capabilities = self.dependency_capabilities()?;
                }
                "trusted" => {
                    if trusted.is_some() {
                        return Err(Diagnostic::of(
                            DiagnosticKind::DuplicateManifestKey,
                            "duplicate key 'trusted' in a dependency",
                            key_span,
                        ));
                    }
                    trusted = Some(self.dependency_bool(
                        DiagnosticKind::InvalidDependencyTrustedFlag,
                        "trusted must be true or false",
                    )?);
                }
                _ => return Err(Diagnostic::of(kind, form, key_span)),
            }
        }
        Ok(DependencyOptions {
            trusted: trusted.unwrap_or(false),
            namespace,
            capabilities,
        })
    }

    /// The rest of `{ git = "<url>", rev = "<commit>", trusted = true, capabilities = [...] }` after `git`, through `}`.
    fn git_dependency(&mut self) -> Result<(DependencySource, DependencyOptions), Diagnostic> {
        let kind = DiagnosticKind::InvalidGitDependency;
        if !self.take("=") {
            return Err(self.error(kind, GIT_FORM));
        }
        let (url, url_span) = self.string()?;
        if !valid_git_url(&url) {
            return Err(Diagnostic::of(kind, GIT_URL_RULE, url_span));
        }
        if !self.take(",") {
            return Err(self.error(kind, GIT_FORM));
        }
        match self.key() {
            Ok((key, _)) if key == "rev" => {}
            Ok((_, span)) => return Err(Diagnostic::of(kind, GIT_FORM, span)),
            Err(_) => return Err(self.error(kind, GIT_FORM)),
        }
        if !self.take("=") {
            return Err(self.error(kind, GIT_FORM));
        }
        let (rev, rev_span) = self.string()?;
        if !valid_rev(&rev) {
            return Err(Diagnostic::of(kind, GIT_REV_RULE, rev_span));
        }
        let options = self.trailing_remote_options(kind, GIT_FORM)?;
        if !self.take("}") {
            return Err(self.error(kind, GIT_FORM));
        }
        Ok((DependencySource::Git { url, rev }, options))
    }

    /// The rest of `{ tzlib = "<url>", sha256 = "<content hash>", trusted = true, capabilities = [...] }` after `tzlib`, through `}`.
    fn tzlib_dependency(&mut self) -> Result<(DependencySource, DependencyOptions), Diagnostic> {
        let kind = DiagnosticKind::InvalidTzlibDependency;
        if !self.take("=") {
            return Err(self.error(kind, TZLIB_FORM));
        }
        let (url, url_span) = self.string()?;
        if !valid_tzlib_url(&url) {
            return Err(Diagnostic::of(kind, TZLIB_URL_RULE, url_span));
        }
        if !self.take(",") {
            return Err(self.error(kind, TZLIB_FORM));
        }
        match self.key() {
            Ok((key, _)) if key == "sha256" => {}
            Ok((_, span)) => return Err(Diagnostic::of(kind, TZLIB_FORM, span)),
            Err(_) => return Err(self.error(kind, TZLIB_FORM)),
        }
        if !self.take("=") {
            return Err(self.error(kind, TZLIB_FORM));
        }
        let (sha256, sha256_span) = self.string()?;
        if !lowercase_hex(&sha256, 64) {
            return Err(Diagnostic::of(kind, TZLIB_SHA256_RULE, sha256_span));
        }
        let options = self.trailing_remote_options(kind, TZLIB_FORM)?;
        if !self.take("}") {
            return Err(self.error(kind, TZLIB_FORM));
        }
        Ok((DependencySource::Tzlib { url, sha256 }, options))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKAGE: &str = "[package]\nname = \"sample-app\"\nversion = \"0.1.0\"\n";

    /// `text` without the markers '«' and '»', and the byte range between them.
    fn marked(text: &str) -> (String, (usize, usize)) {
        let start = text.find('«').expect("the case marks its span");
        let end = text.find('»').expect("the case marks its span") - '«'.len_utf8();
        (text.replace(['«', '»'], ""), (start, end))
    }

    /// Each diagnostic of a manifest points at the body of the problem: the key, the value, or
    /// the section header, or where a missing token belongs; never at the start of the file.
    #[test]
    fn manifest_errors_point_at_their_cause() {
        let git = "https://example.org/a.git";
        let rev = "0123456789abcdef0123456789abcdef01234567";
        // Each case: the text after PACKAGE with the span between '«' and '»', the kind, and the
        // 1-based line and column of the span's start.
        let cases = [
            // Unknown sections and the order of sections.
            ("\n  «[other]» # x\n", "manifest_section_order", 5, 3),
            ("[wasm]\n«[wasm]»\n", "manifest_section_order", 5, 1),
            ("[native]\n«[package]»\n", "manifest_section_order", 5, 1),
            ("«[dependencies»\n", "manifest_section_order", 4, 1),
            // Unknown keys.
            ("  «foo» = 1\n", "unknown_manifest_key", 4, 3),
            (
                "[wasm]\n«memory» = \"64MiB\"\n",
                "unknown_manifest_key",
                5,
                1,
            ),
            ("[registry]\n«url» = \"x\"\n", "unknown_manifest_key", 5, 1),
            (
                "[capabilities]\n«deny» = []\n",
                "unknown_manifest_key",
                5,
                1,
            ),
            ("[windows]\n«foo» = \"bar\"\n", "unknown_manifest_key", 5, 1),
            (
                "[native]\nlink = [\"a\"]\n«bogus» = [\"x\"]\n",
                "invalid_native_section",
                6,
                1,
            ),
            (
                "[native]\nlink = []\n«link» = []\n",
                "invalid_native_section",
                6,
                1,
            ),
            // The shape and the rules of values.
            ("[native]\nlink = «\"»m\"\n", "invalid_native_section", 5, 8),
            (
                "[native]\nlink = [\"a\" «\"»b\"]\n",
                "invalid_native_section",
                5,
                13,
            ),
            (
                "[native]\nlink = [\"a\"«»\n",
                "invalid_native_section",
                5,
                12,
            ),
            (
                "[native]\nlibraries = [\"m\", «\"libm\"»]\n",
                "invalid_native_library_name",
                5,
                19,
            ),
            (
                "[native]\nsearch = [«\"/abs\"»]\n",
                "invalid_native_path",
                5,
                11,
            ),
            (
                "[windows]\nsubsystem = «\"bogus\"»\n",
                "invalid_windows_setting",
                5,
                13,
            ),
            (
                "[wasm]\nmax-memory = «\"64MB\"»\n",
                "invalid_wasm_size",
                5,
                14,
            ),
            (
                "[wasm]\nmax-memory = «6»7108864\n",
                "manifest_syntax_error",
                5,
                14,
            ),
            ("«edition» = \"2028\"\n", "unknown_manifest_key", 4, 1),
            (
                "namespace = «\"acme-tools\"»\n",
                "invalid_package_namespace",
                4,
                13,
            ),
            (
                "[registry]\nindex = «\"http://e.org/i.git\"»\n",
                "invalid_registry_setting",
                5,
                9,
            ),
            (
                "[capabilities]\nallow = «\"»fs\"\n",
                "invalid_capabilities",
                5,
                9,
            ),
            (
                "[capabilities]\nallow = [«1»]\n",
                "invalid_capabilities",
                5,
                10,
            ),
            (
                "[capabilities]\nallow = [\"fs\", «\"files\"»]\n",
                "unknown_capability",
                5,
                16,
            ),
            (
                "[capabilities]\nallow = [\"fs\", «\"fs\"»]\n",
                "duplicate_capability",
                5,
                16,
            ),
            // Keys that occur twice.
            ("«version» = \"2\"\n", "invalid_package_field", 4, 1),
            (
                "[wasm]\nstack-size = \"1MiB\"\n«stack-size» = \"2MiB\"\n",
                "duplicate_manifest_key",
                6,
                1,
            ),
            (
                "[windows]\nsubsystem = \"console\"\n «subsystem» = \"windows\"\n",
                "duplicate_manifest_key",
                6,
                2,
            ),
            (
                "[capabilities]\nallow = []\n«allow» = []\n",
                "duplicate_manifest_key",
                6,
                1,
            ),
            // The syntax of a line.
            (
                "namespace = \"Acme\" «x # y»   \n",
                "manifest_syntax_error",
                4,
                20,
            ),
            (
                "namespace = \"Acme\" «ここ»\n",
                "manifest_syntax_error",
                4,
                20,
            ),
            ("namespace «\"»Acme\"\n", "manifest_syntax_error", 4, 11),
            ("«=» \"Acme\"\n", "manifest_syntax_error", 4, 1),
            (
                "namespace = \"Ac«\\q»me\"\n",
                "manifest_syntax_error",
                4,
                16,
            ),
            ("namespace = «\"Acme»\n", "manifest_syntax_error", 4, 13),
            ("namespace = \"Ac«\\»\n", "manifest_syntax_error", 4, 16),
            // Dependencies.
            (
                "[dependencies]\n«Bad_Name» = { path = \"a\" }\n",
                "invalid_package_name",
                5,
                1,
            ),
            (
                "[dependencies]\na = { path = «\"/abs\"» }\n",
                "invalid_dependency_path",
                5,
                14,
            ),
            (
                "[dependencies]\na = { path = \"a\" }\n«a» = { path = \"b\" }\n",
                "duplicate_dependency",
                6,
                1,
            ),
            (
                "[dependencies]\na = { «url» = \"x\" }\n",
                "invalid_dependency_form",
                5,
                7,
            ),
            (
                "[dependencies]\na = «\"»a\"\n",
                "manifest_syntax_error",
                5,
                5,
            ),
            (
                "[dependencies]\na = { «tag» = \"v1\" }\n",
                "invalid_git_dependency",
                5,
                7,
            ),
            (
                "[dependencies]\na = { path = \"a\", native = «y»es }\n",
                "invalid_dependency_native_flag",
                5,
                28,
            ),
            (
                "[dependencies]\na = { path = \"a\", «link» = true }\n",
                "unknown_manifest_key",
                5,
                19,
            ),
            (
                "[dependencies]\na = { path = \"a\", native = true, «native» = true }\n",
                "duplicate_manifest_key",
                5,
                34,
            ),
            (
                "[dependencies]\na = { path = \"a\"«»  \n",
                "manifest_syntax_error",
                5,
                17,
            ),
            (
                "[dependencies]\na = { version = «\"1.2\"» }\n",
                "invalid_registry_dependency",
                5,
                17,
            ),
            (
                "[dependencies]\na = { version = \"1.2.3\", «native» = true }\n",
                "invalid_registry_dependency",
                5,
                26,
            ),
        ];
        let cases = cases
            .into_iter()
            .map(|(text, kind, line, column)| (text.to_owned(), kind, line, column));
        let git_cases = [
            (
                format!("[dependencies]\na = {{ git = \"{git}\" «}}»\n"),
                5,
                41,
            ),
            (
                format!(
                    "[dependencies]\na = {{ git = «\"http://e.org/a.git\"», rev = \"{rev}\" }}\n"
                ),
                5,
                13,
            ),
            (
                format!("[dependencies]\na = {{ git = \"{git}\", rev = «\"main\"» }}\n"),
                5,
                48,
            ),
            (
                format!("[dependencies]\na = {{ git = \"{git}\", «branch» = \"main\" }}\n"),
                5,
                42,
            ),
        ];
        let git_cases = git_cases
            .into_iter()
            .map(|(text, line, column)| (text, "invalid_git_dependency", line, column));
        for (text, kind, line, column) in cases.chain(git_cases) {
            let (source, span) = marked(&format!("{PACKAGE}{text}"));
            let error = parse_manifest(&source, 5).unwrap_err();
            assert_eq!(error.kind, Some(kind), "{text}: {}", error.message);
            assert_eq!(error.span.source, Some(5), "{text}");
            assert_eq!((error.span.start, error.span.end), span, "{text}");
            assert_eq!(
                crate::diagnostic::location(&source, error.span.start),
                (line, column),
                "{text}"
            );
        }
        // A manifest without name or version: the [package] header, or the whole file without one.
        for (text, span) in [
            ("# about\n«[package]» # the package\nname = \"a\"\n", None),
            ("# only a comment\n", Some((0, 17))),
            ("", Some((0, 0))),
        ] {
            let (source, span) = span.map_or_else(|| marked(text), |span| (text.to_owned(), span));
            let error = parse_manifest(&source, 0).unwrap_err();
            assert_eq!(error.kind, Some("missing_package_field"), "{text}");
            assert_eq!((error.span.start, error.span.end), span, "{text}");
        }
        for (text, kind) in [
            ("«[registry]»\n", "missing_registry_index"),
            ("«[capabilities]»\n", "missing_capabilities_allow"),
        ] {
            let (source, span) = marked(&format!("{PACKAGE}{text}"));
            let error = parse_manifest(&source, 0).unwrap_err();
            assert_eq!(error.kind, Some(kind), "{text}");
            assert_eq!((error.span.start, error.span.end), span, "{text}");
        }
        // CRLF line ends do not move the columns.
        let crlf = "[package]\r\nname = \"a\"\r\nversion = \"1\"\r\n\t«foo» = 1\r\n";
        let (source, span) = marked(crlf);
        let error = parse_manifest(&source, 0).unwrap_err();
        assert_eq!((error.span.start, error.span.end), span);
        assert_eq!(
            crate::diagnostic::location(&source, error.span.start),
            (4, 2)
        );
    }

    /// The spans that later diagnostics use: each dependency's entry and the `[package]` values.
    #[test]
    fn manifest_keeps_the_spans_of_entries_and_package_values() {
        let source = "[package]\nname = \"sample-app\"\nversion = \"0.1.0\"\nnamespace = \"Acme::Tools\"\n[dependencies]\n  geo = { path = \"../geo\" } # local\n";
        let manifest = parse_manifest(source, 2).unwrap();
        let text = |span: Span| {
            assert_eq!(span.source, Some(2));
            &source[span.start..span.end]
        };
        assert_eq!(
            text(manifest.dependencies["geo"].span),
            "geo = { path = \"../geo\" }"
        );
        assert_eq!(text(manifest.spans.name), "\"sample-app\"");
        assert_eq!(text(manifest.spans.version), "\"0.1.0\"");
        assert_eq!(text(manifest.spans.namespace), "\"Acme::Tools\"");
        // A namespace derived from the name is at the name.
        let derived = parse_manifest(PACKAGE, 0).unwrap();
        assert_eq!(derived.spans.namespace, derived.spans.name);
    }

    #[test]
    fn parses_manifest_comments_escapes_and_crlf() {
        let manifest = parse_manifest(&format!("# heading\r\n{PACKAGE}[dependencies]\r\ngeometry-core = {{ path = \"../geo#\\\"\\\\\\t\\n\\r\" }} # end\r\n"), 3).unwrap();
        assert_eq!(manifest.namespace, "SampleApp");
        assert_eq!(
            manifest.dependencies["geometry-core"].source,
            DependencySource::Path(PathBuf::from("../geo#\"\\\t\n\r"))
        );
        assert_eq!(manifest.dependencies["geometry-core"].span.source, Some(3));
    }

    #[test]
    fn parses_wasm_sizes_in_any_section_order() {
        for source in [
            format!(
                "{PACKAGE}[wasm]\nmax-memory = \"256MiB\"\nstack-size = \"65536\" # bytes\n[dependencies]\n"
            ),
            format!(
                "{PACKAGE}[dependencies]\n[wasm]\nstack-size = \"64KiB\"\nmax-memory = \"1GiB\"\n"
            ),
        ] {
            let wasm = parse_manifest(&source, 0).unwrap().wasm;
            assert_eq!(wasm.stack_size, Some(65536));
            assert!(matches!(wasm.max_memory, Some(268435456 | 1073741824)));
        }
        assert_eq!(
            parse_manifest(PACKAGE, 0).unwrap().wasm,
            WasmSettings::default()
        );
        for (text, size) in [
            ("0", Some(0)),
            ("16GiB", Some(1 << 34)),
            ("64MB", None),
            ("MiB", None),
            ("1.5GiB", None),
            (" 64MiB", None),
            ("18446744073709551615", Some(u64::MAX)),
            ("18446744073709551616", None),
            ("17179869184GiB", None),
        ] {
            assert_eq!(parse_size(text), size, "{text}");
        }
    }

    #[test]
    fn rejects_unknown_duplicate_and_malformed_fields() {
        for (suffix, code) in [
            ("name = \"other\"", "E0002"),
            ("command = \"anything\"", "E0002"),
            ("[other]", "E0002"),
            ("[package]", "E0002"),
            (
                "[dependencies]\nfoo = { git = \"https://example.org\" }",
                "E0002",
            ),
            (
                "[dependencies]\nfoo = { path = \"../foo\", version = \"1\" }",
                "E0002",
            ),
            (
                "[dependencies]\nfoo = { path = \"../foo\" }\nfoo = { path = \"../bar\" }",
                "E1011",
            ),
            ("[dependencies]\nBad_Name = { path = \"../foo\" }", "E1011"),
            ("[dependencies]\nfoo = { path = \"/absolute\" }", "E0002"),
            ("[dependencies]\nfoo = { path = \"\\u0041\" }", "E0002"),
            ("[wasm]\n[wasm]", "E0002"),
            ("[wasm]\n[package]", "E0002"),
            ("[wasm]\nmemory = \"64MiB\"", "E0002"),
            ("[wasm]\nmax-memory = 67108864", "E0002"),
            ("[wasm]\nmax-memory = \"64MB\"", "E0002"),
            (
                "[wasm]\nstack-size = \"1MiB\"\nstack-size = \"2MiB\"",
                "E0002",
            ),
        ] {
            let error = parse_manifest(&format!("{PACKAGE}{suffix}"), 5).unwrap_err();
            assert_eq!(error.code, code, "{suffix}: {error:?}");
            assert_eq!(error.span.source, Some(5));
        }
        for source in [
            "",
            "[package]\nname = \"app\"",
            "[package]\nversion = \"1\"",
            "[wasm]\n[package]\nname = \"app\"\nversion = \"1\"",
        ] {
            assert_eq!(parse_manifest(source, 0).unwrap_err().code, "E0002");
        }
        for name in ["", "A", "a_", "-a", "a-", "a--b", "a-1"] {
            assert_eq!(namespace(name, Span::default()).unwrap_err().code, "E1011");
        }
    }

    #[test]
    fn parses_native_link_section() {
        for source in [
            format!(
                "{PACKAGE}[native]\nlink = [\"host.o\", \"vendor/libutil.a\"]\nlibraries = [\"sqlite3\", \"m\"] # system\nsearch = [\"vendor\",]\n"
            ),
            format!(
                "{PACKAGE}[dependencies]\n[wasm]\nmax-memory = \"64MiB\"\n[native]\r\nsearch = [ \"vendor\" ]\r\nlibraries = [\"sqlite3\",\"m\"]\r\nlink = [\"host.o\" , \"vendor/libutil.a\"]\r\n"
            ),
        ] {
            let (inputs, span) = parse_manifest(&source, 4).unwrap().native.unwrap();
            assert_eq!(
                inputs.paths,
                [PathBuf::from("host.o"), PathBuf::from("vendor/libutil.a")]
            );
            assert_eq!(inputs.libraries, ["sqlite3", "m"]);
            assert_eq!(inputs.search, [PathBuf::from("vendor")]);
            assert_eq!(span.source, Some(4));
            assert_eq!(&source[span.start..span.end], "[native]");
        }
        let (inputs, _) = parse_manifest(&format!("{PACKAGE}[native]\nlink = []\n"), 0)
            .unwrap()
            .native
            .unwrap();
        assert!(inputs.is_empty());
        assert_eq!(parse_manifest(PACKAGE, 0).unwrap().native, None);
    }

    #[test]
    fn native_frameworks_and_rpaths_parse_and_validate() {
        let source = format!(
            "{PACKAGE}[native]\nframeworks = [\"AppKit\", \"Metal\"]\nframework_search = [\"vendor/Frameworks\"]\nrpath = [\"@executable_path/../Frameworks\"]\n"
        );
        let (inputs, _) = parse_manifest(&source, 0).unwrap().native.unwrap();
        assert_eq!(inputs.frameworks, ["AppKit", "Metal"]);
        assert_eq!(
            inputs.framework_search,
            [PathBuf::from("vendor/Frameworks")]
        );
        assert_eq!(inputs.rpaths, ["@executable_path/../Frameworks"]);

        let bad_fw = parse_manifest(
            &format!("{PACKAGE}[native]\nframeworks = [\"AppKit.framework\"]\n"),
            0,
        )
        .unwrap_err();
        assert_eq!(
            bad_fw.kind,
            Some(DiagnosticKind::InvalidNativeFrameworkName.id())
        );

        let bad_rpath =
            parse_manifest(&format!("{PACKAGE}[native]\nrpath = [\"./rel\"]\n"), 0).unwrap_err();
        assert_eq!(
            bad_rpath.kind,
            Some(DiagnosticKind::InvalidNativeRpath.id())
        );
    }

    #[test]
    fn rejects_malformed_native_link_section() {
        let form = "expected [native] keys link, libraries, search, frameworks, framework_search or rpath, each an array of strings on one line";
        for (suffix, message) in [
            ("[native]\nlink = \"host.o\"", form),
            ("[native]\nlink = [\"a\"\n", form),
            ("[native]\nlink = [\"a\" \"b\"]", form),
            ("[native]\nflags = [\"-O2\"]", form),
            ("[native]\nlink = [\"a\"]\nlink = [\"b\"]", form),
            (
                "[native]\nlibraries = [\"libm\"]",
                "invalid library name 'libm'; pass the name without the 'lib' prefix or extension, for example -l sqlite3",
            ),
            (
                "[native]\nlink = [\"/abs/host.o\"]",
                "link and search paths must be nonempty relative paths",
            ),
            (
                "[native]\nsearch = [\"\"]",
                "link and search paths must be nonempty relative paths",
            ),
            (
                "[native]\n[native]",
                "expected [package] followed by optional [dependencies], [sources], [wasm], [native], [registry], [capabilities], [windows] and [macos], each once",
            ),
        ] {
            let error = parse_manifest(&format!("{PACKAGE}{suffix}"), 5).unwrap_err();
            assert_eq!(error.code, "E0002", "{suffix}");
            assert_eq!(error.message, message, "{suffix}");
            assert_eq!(error.span.source, Some(5));
        }
        // [native] needs [package] first, like every other section.
        assert_eq!(
            parse_manifest("[native]\nlink = [\"a\"]\n[package]", 0)
                .unwrap_err()
                .code,
            "E0002"
        );
    }

    #[test]
    fn parses_the_native_opt_in_of_a_dependency() {
        let manifest = parse_manifest(
            &format!(
                "{PACKAGE}[dependencies]\nplain = {{ path = \"plain\" }}\nhost-lib = {{ path = \"../host\", native = true }}\nquiet = {{ path = \"quiet\" , native = false }} # no\n"
            ),
            0,
        )
        .unwrap();
        assert!(!manifest.dependencies["plain"].native);
        assert!(manifest.dependencies["host-lib"].native);
        assert!(!manifest.dependencies["quiet"].native);
        assert_eq!(
            manifest.dependencies["host-lib"].source,
            DependencySource::Path(PathBuf::from("../host"))
        );
        for (entry, message) in [
            (
                "a = { path = \"a\", native = yes }",
                "native must be true or false",
            ),
            ("a = { path = \"a\", native }", "expected '='"),
            (
                "a = { path = \"a\", link = true }",
                "only the path, native, trusted, namespace, and capabilities keys are supported in a dependency",
            ),
            ("a = { path = \"a\", native = true", "expected '}'"),
            (
                "a = { path = \"a\", native = true, native = true }",
                "duplicate key 'native' in a dependency",
            ),
            (
                "a = { path = \"a\", native = true, capabilities_extra = [\"ffi\"] }",
                "only the path, native, trusted, namespace, and capabilities keys are supported in a dependency",
            ),
        ] {
            let error =
                parse_manifest(&format!("{PACKAGE}[dependencies]\n{entry}\n"), 0).unwrap_err();
            assert_eq!(error.code, "E0002", "{entry}");
            assert_eq!(error.message, message, "{entry}");
        }
    }

    #[test]
    fn parses_the_capabilities_section() {
        use crate::capabilities::Capability::*;
        let text = format!(
            "{PACKAGE}\n[dependencies]\nfscache = {{ path = \"../fscache\", capabilities = [\"fs\"] }}\nhost-lib = {{ path = \"../host\", native = true, capabilities = [\"ffi\"] }}\nremote = {{ git = \"https://example.org/remote.git\", rev = \"0123456789abcdef0123456789abcdef01234567\", capabilities = [] }}\nregistered = {{ version = \"1.0.0\", capabilities = [\"net\", \"time\"] }}\nplain = {{ path = \"../plain\" }}\n\n[capabilities]\nallow = [\"fs\", \"net\", \"stdio\", \"time\"]\n"
        );
        let manifest = parse_manifest(&text, 0).unwrap();
        let names = |set: CapabilitySet| set.iter().collect::<Vec<_>>();
        let (allow, span) = manifest.capabilities.unwrap();
        assert_eq!(names(allow), [Fs, Net, Stdio, Time]);
        assert_eq!(&text[span.start..span.end], "[capabilities]");
        let granted = |name: &str| manifest.dependencies[name].capabilities.map(names);
        assert_eq!(granted("fscache"), Some(vec![Fs]));
        assert_eq!(granted("host-lib"), Some(vec![Ffi]));
        assert!(manifest.dependencies["host-lib"].native);
        assert_eq!(granted("remote"), Some(vec![]));
        assert_eq!(granted("registered"), Some(vec![Net, Time]));
        assert_eq!(granted("plain"), None);
        assert!(parse_manifest(PACKAGE, 0).unwrap().capabilities.is_none());
        let empty = parse_manifest(&format!("{PACKAGE}[capabilities]\nallow = []\n"), 0).unwrap();
        assert_eq!(empty.capabilities.unwrap().0, CapabilitySet::EMPTY);
    }

    #[test]
    fn rejects_malformed_capabilities() {
        for (text, kind, message) in [
            (
                "[capabilities]\nallow = []\n[capabilities]\nallow = []\n",
                "manifest_section_order",
                "expected [package] followed by optional [dependencies], [sources], [wasm], [native], [registry], [capabilities], [windows] and [macos], each once",
            ),
            (
                "[windows]\nfoo = \"bar\"\n",
                "unknown_manifest_key",
                "unknown windows key; expected subsystem, manifest, icon, version, or resources",
            ),
            (
                "[windows]\nmanifest = \"\"\n",
                "invalid_windows_setting",
                "windows paths must be nonempty relative paths",
            ),
            (
                "[windows]\nicon = \"/abs/app.ico\"\n",
                "invalid_windows_setting",
                "windows paths must be nonempty relative paths",
            ),
            (
                "[windows]\nversion = \"01.2.3\"\n",
                "invalid_windows_setting",
                "version must be MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH.BUILD with each part from 0 to 65535",
            ),
            (
                "[windows]\nversion = \"1.2.65536\"\n",
                "invalid_windows_setting",
                "version must be MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH.BUILD with each part from 0 to 65535",
            ),
            (
                "[windows]\nversion = \"1.2\"\n",
                "invalid_windows_setting",
                "version must be MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH.BUILD with each part from 0 to 65535",
            ),
            (
                "[windows]\nresources = [\"notes.txt\"]\n",
                "invalid_windows_setting",
                "windows resources must be .rc or .res files",
            ),
            (
                "[windows]\nresources = [\"\"]\n",
                "invalid_windows_setting",
                "windows paths must be nonempty relative paths",
            ),
            (
                "[windows]\nversion = \"1.0.0\"\nversion = \"1.0.1\"\n",
                "duplicate_manifest_key",
                "windows keys must occur at most once",
            ),
            (
                "[windows]\nsubsystem = \"efi\"\n",
                "invalid_windows_setting",
                "subsystem must be \"console\" or \"windows\"",
            ),
            (
                "[windows]\nsubsystem = \"windows\"\nsubsystem = \"console\"\n",
                "duplicate_manifest_key",
                "windows keys must occur at most once",
            ),
            (
                "[capabilities]\n",
                "missing_capabilities_allow",
                "[capabilities] requires allow = [\"fs\", ...]",
            ),
            (
                "[capabilities]\ndeny = []\n",
                "unknown_manifest_key",
                "unknown capabilities key; expected allow",
            ),
            (
                "[capabilities]\nallow = []\nallow = [\"fs\"]\n",
                "duplicate_manifest_key",
                "capabilities keys must occur at most once",
            ),
            (
                "[capabilities]\nallow = \"fs\"\n",
                "invalid_capabilities",
                "allow must be an array of capability names on one line, such as [\"fs\", \"time\"]",
            ),
            (
                "[capabilities]\nallow = [1]\n",
                "invalid_capabilities",
                "allow must be an array of capability names on one line, such as [\"fs\", \"time\"]",
            ),
            (
                "[dependencies]\na = { path = \"a\", capabilities = \"fs\" }\n",
                "invalid_capabilities",
                "capabilities must be an array of capability names on one line, such as [\"fs\", \"time\"]",
            ),
            (
                "[capabilities]\nallow = [\"files\"]\n",
                "unknown_capability",
                "unknown capability 'files'; expected one of env, ffi, fs, gpu, net, process, random, stdio, time",
            ),
            (
                "[capabilities]\nallow = [\"fs\", \"fs\"]\n",
                "duplicate_capability",
                "capability 'fs' is listed twice",
            ),
            (
                "[dependencies]\na = { path = \"a\", capabilities = [], native = true }\n",
                "manifest_syntax_error",
                "expected '}'",
            ),
            (
                "[dependencies]\na = { git = \"https://example.org/a.git\", rev = \"0123456789abcdef0123456789abcdef01234567\", native = true }\n",
                "invalid_git_dependency",
                GIT_FORM,
            ),
            (
                "[dependencies]\na = { version = \"1.0.0\", native = true }\n",
                "invalid_registry_dependency",
                VERSION_FORM,
            ),
        ] {
            let error = parse_manifest(&format!("{PACKAGE}{text}"), 5).unwrap_err();
            assert_eq!(error.code, "E0002", "{text}");
            assert_eq!(error.kind, Some(kind), "{text}");
            assert_eq!(error.message, message, "{text}");
            assert_eq!(error.span.source, Some(5), "{text}");
        }
    }

    #[test]
    fn parses_dependency_capabilities_for_every_source_kind() {
        use crate::capabilities::Capability::*;
        for (entry, native, granted) in [
            ("{ path = \"a\", capabilities = [\"fs\"] }", false, vec![Fs]),
            (
                "{ path = \"a\", native = true, capabilities = [\"ffi\", \"fs\"] }",
                true,
                vec![Ffi, Fs],
            ),
            (
                "{ path = \"a\", native = false , capabilities = [ ] }",
                false,
                vec![],
            ),
            (
                "{ git = \"https://example.org/a.git\", rev = \"0123456789abcdef0123456789abcdef01234567\", capabilities = [\"net\"] }",
                false,
                vec![Net],
            ),
            (
                "{ version = \"2.1.0\", capabilities = [\"time\", \"env\"] }",
                false,
                vec![Env, Time],
            ),
            (
                "{ tzlib = \"https://example.org/a-1.0.0.tzlib\", sha256 = \"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\", capabilities = [\"fs\"] }",
                false,
                vec![Fs],
            ),
        ] {
            let manifest =
                parse_manifest(&format!("{PACKAGE}[dependencies]\na = {entry}\n"), 0).unwrap();
            let dependency = &manifest.dependencies["a"];
            assert_eq!(dependency.native, native, "{entry}");
            assert_eq!(
                dependency
                    .capabilities
                    .map(|set| set.iter().collect::<Vec<_>>()),
                Some(granted),
                "{entry}"
            );
        }
    }

    #[test]
    fn parses_an_explicit_namespace() {
        let manifest =
            parse_manifest(&format!("{PACKAGE}namespace = \"Acme::Tools\"\n"), 0).unwrap();
        assert_eq!(manifest.namespace, "Acme.Tools");
        assert_eq!(parse_manifest(PACKAGE, 0).unwrap().namespace, "SampleApp");
        let long = vec!["A"; 17].join("::");
        for value in [
            "acme-tools",
            "Acme.Tools",
            "Acme::::Tools",
            "Acme:Tools",
            "Acme::",
            "IO::Extra",
            "Maybe",
            "std",
            "std::Tools",
            "match",
            "_",
            "1st",
            long.as_str(),
        ] {
            let source = format!("{PACKAGE}namespace = \"{value}\"\n");
            let error = parse_manifest(&source, 0).unwrap_err();
            assert_eq!(error.code, "E1011", "{value}: {}", error.message);
        }
        for suffix in ["namespace = \"\"", "namespace = \"A\"\nnamespace = \"B\""] {
            let error = parse_manifest(&format!("{PACKAGE}{suffix}\n"), 0).unwrap_err();
            assert_eq!(error.code, "E0002", "{suffix}");
        }
        assert!(valid_namespace("lower::case_1"));
        assert!(valid_namespace("Std") && valid_namespace("Acme::std"));
    }

    #[test]
    fn rejects_edition_and_unknown_package_keys() {
        assert_eq!(
            parse_manifest(&format!("{PACKAGE}# edition = \"2028\"\n"), 0)
                .unwrap()
                .name,
            "sample-app"
        );
        for (keys, message) in [
            (
                "«edition» = \"2026\"\n",
                "unknown package key; expected name, version, or namespace",
            ),
            (
                "«edition» = \"2028\"\n",
                "unknown package key; expected name, version, or namespace",
            ),
            (
                "«edition» = 2028\n",
                "unknown package key; expected name, version, or namespace",
            ),
            (
                "«license» = \"MIT\"\n",
                "unknown package key; expected name, version, or namespace",
            ),
        ] {
            let (source, span) = marked(&format!("{PACKAGE}{keys}"));
            let error = parse_manifest(&source, 7).unwrap_err();
            assert_eq!(error.code, "E0002", "{keys}");
            assert_eq!(error.kind, Some("unknown_manifest_key"), "{keys}");
            assert_eq!(error.message, message, "{keys}");
            assert_eq!(error.span.source, Some(7), "{keys}");
            assert_eq!((error.span.start, error.span.end), span, "{keys}");
        }
        let source = format!("{PACKAGE}namespace = \"Acme::Tools\"\n");
        assert_eq!(parse_manifest(&source, 0).unwrap().namespace, "Acme.Tools");
    }

    /// E31: the `[sources]` of a manifest, by its key and the directories it lists.
    fn sources(section: &str) -> SourcesSettings {
        parse_manifest(&format!("{PACKAGE}[sources]\n{section}"), 0)
            .unwrap_or_else(|error| panic!("{section}: {}", error.message))
            .sources
    }

    fn directories(list: &[&str]) -> Vec<String> {
        list.iter().map(|entry| (*entry).to_owned()).collect()
    }

    #[test]
    fn parses_the_sources_section() {
        // No section, an empty one, and `common = ["*"]` say the same: every directory.
        let none = parse_manifest(PACKAGE, 0).unwrap().sources;
        assert_eq!(none, SourcesSettings::default());
        assert_eq!(none.common, CommonSources::All);
        for same in [
            "",
            "common = [\"*\"]\n",
            "common = [ \"*\" , ] # every directory\n",
            "macos = []\nexcludes = []\n",
        ] {
            assert_eq!(sources(same), none, "{same}");
        }
        let all = sources(
            "common = [\"*\"]\nexcludes = [\"docs\", \"examples/demo\"]\nmacos = [\"MacOS\", \"Unix\"]\nwindows = [\"Windows\"]\nlinux = [\"Linux\", \"Unix\"]\nunix = [\"Posix\"]\nwasm = [\"backends/web\"]\n",
        );
        assert_eq!(all.common, CommonSources::All);
        assert_eq!(all.excludes, directories(&["docs", "examples/demo"]));
        assert_eq!(
            all.targets,
            BTreeMap::from([
                (SourceTargetKey::Macos, directories(&["MacOS", "Unix"])),
                (SourceTargetKey::Windows, directories(&["Windows"])),
                (SourceTargetKey::Linux, directories(&["Linux", "Unix"])),
                (SourceTargetKey::Unix, directories(&["Posix"])),
                (SourceTargetKey::Wasm, directories(&["backends/web"])),
            ])
        );
        assert_eq!(
            all.entries().collect::<Vec<_>>(),
            [
                ("excludes", "docs"),
                ("excludes", "examples/demo"),
                ("macos", "MacOS"),
                ("macos", "Unix"),
                ("windows", "Windows"),
                ("linux", "Linux"),
                ("linux", "Unix"),
                ("unix", "Posix"),
                ("wasm", "backends/web"),
            ]
        );
        // An explicit list, which may be empty, is not every directory.
        assert_eq!(
            sources("common = [\"Core\", \"Layout\"]\n").common,
            CommonSources::Explicit(directories(&["Core", "Layout"]))
        );
        assert_eq!(
            sources("common = []\n").common,
            CommonSources::Explicit(Vec::new())
        );
        // The section stands anywhere after [package], once.
        let text = format!(
            "{PACKAGE}[wasm]\nstack-size = \"1MiB\"\n[sources]\nexcludes = [\"docs\"]\n[dependencies]\n"
        );
        let manifest = parse_manifest(&text, 0).unwrap();
        assert_eq!(manifest.sources.excludes, directories(&["docs"]));
        assert_eq!(sources_of(&text), manifest.sources);
        // A manifest that does not parse has no `[sources]` for the walks that only hash.
        assert_eq!(
            sources_of("[sources]\nexcludes = [\"docs\"]\n"),
            SourcesSettings::default()
        );
    }

    #[test]
    fn sources_select_paths_by_target() {
        use crate::target::{Target, TargetProfile, Triple};
        let profile = |triple| TargetProfile::from_target(Target::Native, Some(triple));
        let mac = profile(Triple::Aarch64AppleDarwin);
        let linux = profile(Triple::X86_64LinuxMusl);
        let windows = profile(Triple::Aarch64WindowsMsvc);
        let wasm = TargetProfile::from_target(Target::Wasm64, None);
        let targets = [mac, linux, windows, wasm];
        // For each path: whether some target has it, and which of mac, linux, windows, wasm.
        let table = |settings: &SourcesSettings, rows: &[(&str, bool, [bool; 4])]| {
            for (path, any, selected) in rows {
                assert_eq!(settings.includes_all_targets_path(path), *any, "{path}");
                if !*any {
                    continue;
                }
                let found = targets.map(|target| settings.selects(path, target));
                assert_eq!(found, *selected, "{path}");
                // What every target leaves out is in no package: the union is `AllTargets`.
                assert!(found.contains(&true), "{path}");
            }
        };
        let every = [true; 4];
        let all = sources(
            "excludes = [\"docs\", \"examples/demo\"]\nmacos = [\"MacOS\", \"Unix\"]\nwindows = [\"Windows\"]\nlinux = [\"Linux\", \"Unix\"]\nunix = [\"Posix\"]\nwasm = [\"backends/web\"]\n",
        );
        table(
            &all,
            &[
                ("Main.tz", true, every),
                ("Tsuzuri.toml", true, every),
                ("Core/Shared.tz", true, every),
                ("Core/Deep/Er.tz", true, every),
                ("MacOS/Backend.tz", true, [true, false, false, false]),
                ("MacOS/Metal/Device.tz", true, [true, false, false, false]),
                ("Windows/Backend.tz", true, [false, false, true, false]),
                ("Linux/Backend.tz", true, [false, true, false, false]),
                ("Unix/Signals.tz", true, [true, true, false, false]),
                ("Posix/Threads.tz", true, [true, true, false, false]),
                ("backends/web/Canvas.tz", true, [false, false, false, true]),
                ("backends/Shared.tz", true, every),
                ("docs/Sample.tz", false, every),
                ("docs/deep/er/Sample.tz", false, every),
                ("examples/demo/Main.tz", false, every),
                ("examples/Other.tz", true, every),
                // A name that only starts like a listed directory is another directory.
                ("MacOSX/Backend.tz", true, every),
                ("docs2/Sample.tz", true, every),
                // Case matters here: the load refuses a directory that differs only in case.
                ("macos/Backend.tz", true, every),
            ],
        );
        for (directory, enters) in [
            ("Core", true),
            ("MacOS", true),
            ("backends", true),
            ("backends/web", true),
            ("docs", false),
            ("examples", true),
            ("examples/demo", false),
        ] {
            assert_eq!(all.enters(directory), enters, "{directory}");
        }
        // With an explicit list, a directory that no key lists is no part of the package.
        let listed = sources(
            "common = [\"Core\", \"shared/model\"]\nexcludes = [\"docs\"]\nmacos = [\"MacOS\"]\nwindows = [\"backends/windows\"]\n",
        );
        table(
            &listed,
            &[
                ("Main.tz", true, every),
                ("Core/Shared.tz", true, every),
                ("shared/model/Item.tz", true, every),
                ("shared/Other.tz", false, every),
                ("Tools/Generate.tz", false, every),
                ("MacOS/Backend.tz", true, [true, false, false, false]),
                (
                    "backends/windows/Backend.tz",
                    true,
                    [false, false, true, false],
                ),
                ("backends/Other.tz", false, every),
                ("docs/Sample.tz", false, every),
            ],
        );
        for (directory, holds, enters) in [
            ("Core", true, true),
            ("Core/Deep", true, true),
            ("shared", false, true),
            ("shared/model", true, true),
            ("shared/other", false, false),
            ("backends", false, true),
            ("backends/windows", true, true),
            ("Tools", false, false),
            ("docs", false, false),
        ] {
            assert_eq!(listed.holds(directory), holds, "{directory}");
            assert_eq!(listed.enters(directory), enters, "{directory}");
        }
        let empty = sources("common = []\nlinux = [\"Linux\"]\n");
        table(
            &empty,
            &[
                ("Main.tz", true, every),
                ("Core/Shared.tz", false, every),
                ("Linux/Backend.tz", true, [false, true, false, false]),
            ],
        );
        // Without a section every path is a source for every target.
        table(
            &SourcesSettings::default(),
            &[
                ("Main.tz", true, every),
                ("MacOS/Backend.tz", true, every),
                ("docs/Sample.tz", true, every),
            ],
        );
    }

    #[test]
    fn rejects_malformed_sources() {
        const ENTRY: &str = "a sources entry is a directory below the package root with '/' between its parts, such as \"backends/metal\"; '.', '..', hidden directories, '\\\\', ':', and the pattern characters '*', '?', and '[' are not accepted";
        const STAR: &str = "\"*\" is written alone and only as common = [\"*\"]; list directories in the other keys";
        const FORM: &str = "sources keys take an array of directories on one line, such as [\"MacOS\", \"backends/metal\"]";
        // Each case: the lines of the section with the span between '«' and '»', the kind, and
        // the message.
        let cases: Vec<(&str, &str, String)> = vec![
            (
                "«ios» = [\"IOS\"]\n",
                "unknown_manifest_key",
                "unknown sources key; expected common, excludes, macos, windows, linux, unix, or wasm".to_owned(),
            ),
            (
                "«exclude» = [\"docs\"]\n",
                "unknown_manifest_key",
                "unknown sources key; expected common, excludes, macos, windows, linux, unix, or wasm".to_owned(),
            ),
            (
                "macos = [\"MacOS\"]\n«macos» = [\"Metal\"]\n",
                "duplicate_manifest_key",
                "sources keys must occur at most once".to_owned(),
            ),
            (
                "common = [\"*\"]\n«common» = [\"Core\"]\n",
                "duplicate_manifest_key",
                "sources keys must occur at most once".to_owned(),
            ),
            // The shape of the value.
            ("macos = «\"»MacOS\"\n", "invalid_sources_entry", FORM.to_owned()),
            ("macos = [\"MacOS\" «\"»Metal\"]\n", "invalid_sources_entry", FORM.to_owned()),
            // "*" stands alone, and only in common.
            ("common = [«\"*\"», \"Core\"]\n", "invalid_sources_entry", STAR.to_owned()),
            ("common = [\"Core\", «\"*\"»]\n", "invalid_sources_entry", STAR.to_owned()),
            ("common = [«\"*\"», \"*\"]\n", "invalid_sources_entry", STAR.to_owned()),
            ("excludes = [«\"*\"»]\n", "invalid_sources_entry", STAR.to_owned()),
            ("windows = [«\"*\"»]\n", "invalid_sources_entry", STAR.to_owned()),
            // Patterns and paths that are no directory below the root on every host.
            ("common = [«\"Core*\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\"doc?\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("macos = [«\"Mac[OS]\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\"**/docs\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\"\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\"/docs\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\"docs/\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\"docs//samples\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\".\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\"..\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\"docs/../src\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\"./docs\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\".github\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("excludes = [«\"docs/.cache\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("windows = [«\"backends\\\\windows\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("windows = [«\"C:\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            ("windows = [«\"Win\\tdows\"»]\n", "invalid_sources_entry", ENTRY.to_owned()),
            // One directory twice.
            (
                "common = [\"Core\", «\"Core\"»]\n",
                "duplicate_sources_entry",
                "directory 'Core' is listed twice in common".to_owned(),
            ),
            (
                "excludes = [\"docs\", \"examples\", «\"docs\"»]\n",
                "duplicate_sources_entry",
                "directory 'docs' is listed twice in excludes".to_owned(),
            ),
            (
                "macos = [\"MacOS\", «\"macos\"»]\n",
                "duplicate_sources_entry",
                "directories 'MacOS' and 'macos' differ only in case; write a directory the same way everywhere".to_owned(),
            ),
            (
                "common = [\"Core\", \"Unix\"]\nlinux = [«\"Unix\"»]\n",
                "duplicate_sources_entry",
                "directory 'Unix' is listed in common and in linux; only the target keys macos, windows, linux, unix, and wasm share a directory".to_owned(),
            ),
            (
                "linux = [\"Unix\"]\ncommon = [«\"Unix\"»]\n",
                "duplicate_sources_entry",
                "directory 'Unix' is listed in linux and in common; only the target keys macos, windows, linux, unix, and wasm share a directory".to_owned(),
            ),
            (
                "macos = [\"MacOS\"]\nexcludes = [«\"MacOS\"»]\n",
                "duplicate_sources_entry",
                "directory 'MacOS' is listed in macos and in excludes; only the target keys macos, windows, linux, unix, and wasm share a directory".to_owned(),
            ),
            (
                "excludes = [\"docs\"]\ncommon = [«\"docs\"»]\n",
                "duplicate_sources_entry",
                "directory 'docs' is listed in excludes and in common; only the target keys macos, windows, linux, unix, and wasm share a directory".to_owned(),
            ),
            (
                "macos = [\"Unix\"]\nlinux = [«\"unix\"»]\n",
                "duplicate_sources_entry",
                "directories 'Unix' and 'unix' differ only in case; write a directory the same way everywhere".to_owned(),
            ),
            (
                "excludes = [\"Docs\"]\nwindows = [«\"docs\"»]\n",
                "duplicate_sources_entry",
                "directories 'Docs' and 'docs' differ only in case; write a directory the same way everywhere".to_owned(),
            ),
            // One directory inside another, whatever the keys and the case.
            (
                "windows = [\"Windows\", «\"Windows/Arm64\"»]\n",
                "nested_sources_directory",
                "directory 'Windows/Arm64' is inside 'Windows', which windows lists; a listed directory cannot contain another".to_owned(),
            ),
            (
                "unix = [\"Unix/Compat\"]\nmacos = [«\"Unix\"»]\n",
                "nested_sources_directory",
                "directory 'Unix' contains 'Unix/Compat', which unix lists; a listed directory cannot contain another".to_owned(),
            ),
            (
                "excludes = [\"docs\", «\"docs/samples\"»]\n",
                "nested_sources_directory",
                "directory 'docs/samples' is inside 'docs', which excludes lists; a listed directory cannot contain another".to_owned(),
            ),
            (
                "macos = [\"MacOS\"]\nexcludes = [«\"MacOS/Scratch\"»]\n",
                "nested_sources_directory",
                "directory 'MacOS/Scratch' is inside 'MacOS', which macos lists; a listed directory cannot contain another".to_owned(),
            ),
            (
                "common = [\"Core\"]\nexcludes = [«\"core/generated\"»]\n",
                "nested_sources_directory",
                "directory 'core/generated' is inside 'Core', which common lists; a listed directory cannot contain another".to_owned(),
            ),
            (
                "macos = [\"a/b/c\"]\nlinux = [«\"A/B\"»]\n",
                "nested_sources_directory",
                "directory 'A/B' contains 'a/b/c', which macos lists; a listed directory cannot contain another".to_owned(),
            ),
        ];
        for (section, kind, message) in cases {
            let (source, span) = marked(&format!("{PACKAGE}[sources]\n{section}"));
            let error = parse_manifest(&source, 3).unwrap_err();
            assert_eq!(error.code, "E0002", "{section}");
            assert_eq!(error.kind, Some(kind), "{section}: {}", error.message);
            assert_eq!(error.message, message, "{section}");
            assert_eq!(error.span.source, Some(3), "{section}");
            assert_eq!((error.span.start, error.span.end), span, "{section}");
        }
        // What is not nested: directories that share a parent or the start of a name, and a
        // directory that several target keys list the same way.
        for accepted in [
            "macos = [\"backends/metal\"]\nwindows = [\"backends/d3d\"]\nexcludes = [\"backends/notes\"]\n",
            "common = [\"Core\"]\nexcludes = [\"CoreNotes\", \"Core2\"]\n",
            "macos = [\"MacOS\", \"Unix\"]\nlinux = [\"Linux\", \"Unix\"]\nunix = [\"Unix\"]\n",
        ] {
            sources(accepted);
        }
        // The section comes once, after [package].
        for (text, kind) in [
            (
                format!("{PACKAGE}[sources]\n[sources]\n"),
                "manifest_section_order",
            ),
            (
                "[sources]\nmacos = []\n".to_owned(),
                "manifest_section_order",
            ),
        ] {
            let error = parse_manifest(&text, 0).unwrap_err();
            assert_eq!(error.code, "E0002", "{text}");
            assert_eq!(error.kind, Some(kind), "{text}");
        }
    }

    /// Copilot review of PR #339: an entry of `[sources]` is compared only with the earlier
    /// entries that it can meet (at its case-folded path, at a directory that contains it, or
    /// inside it), not with every entry before it, so a long list is checked in time in
    /// proportion to its length. The first of those entries in the order written is the one that
    /// the message names, as when an entry is compared with every entry before it.
    #[test]
    fn sources_entries_meet_only_related_entries() {
        let names: Vec<String> = (0..20_000)
            .map(|index| format!("\"D{index:05}\""))
            .collect();
        let section = format!(
            "excludes = [{}]\nmacos = [\"Unix\"]\nlinux = [\"Unix\"]\n",
            names.join(", ")
        );
        SOURCES_COMPARED.with(|count| count.set(0));
        assert_eq!(sources(&section).excludes.len(), 20_000);
        // `linux` meets the `Unix` of `macos`, which two target keys may share.
        assert_eq!(SOURCES_COMPARED.with(std::cell::Cell::get), 1);
        for (section, message) in [
            (
                "macos = [\"x/y\"]\nlinux = [\"x/z\"]\nwindows = [\"X\"]\n",
                "directory 'X' contains 'x/y', which macos lists; a listed directory cannot contain another",
            ),
            (
                "macos = [\"Unix\"]\nlinux = [\"Unix\"]\nexcludes = [\"Unix/Old\"]\n",
                "directory 'Unix/Old' is inside 'Unix', which macos lists; a listed directory cannot contain another",
            ),
            (
                "macos = [\"Unix\"]\nlinux = [\"Unix\"]\nunix = [\"unix\"]\n",
                "directories 'Unix' and 'unix' differ only in case; write a directory the same way everywhere",
            ),
        ] {
            let error = parse_manifest(&format!("{PACKAGE}[sources]\n{section}"), 0).unwrap_err();
            assert_eq!(error.message, message, "{section}");
        }
    }

    /// E30: the segment that separates the packages of one namespace is read back from a key,
    /// and a namespace that a manifest gives a dependency replaces its default one.
    #[test]
    fn instance_segments_and_written_names() {
        let version = |text: &str| Version::parse(text).unwrap();
        assert_eq!(instance_segment("common", version("1.2.0")), "1_2_0_common");
        assert_eq!(
            instance_segment("geometry-core", version("0.10.3")),
            "0_10_3_geometry_core"
        );
        for (key, written, label) in [
            (
                "1_2_0_common.Acme.Common.Token",
                "Acme.Common.Token",
                Some("common 1.2.0"),
            ),
            (
                "0_10_3_geometry_core.GeometryCore.Point.Point",
                "GeometryCore.Point.Point",
                Some("geometry-core 0.10.3"),
            ),
            ("Acme.Common.Token", "Acme.Common.Token", None),
            ("Main", "Main", None),
            ("$lambda.12", "$lambda.12", None),
        ] {
            assert_eq!(without_instance(key), written, "{key}");
            assert_eq!(instance_label(key).as_deref(), label, "{key}");
        }
        let scope = PackageScope {
            index: 1,
            namespace: "Acme.Common".to_owned(),
            instance: String::new(),
            dependencies: Vec::new(),
            series: Some((1, 0)),
        };
        for (namespace, renamed, written) in [
            ("Acme.Common", None, "Acme.Common.Token"),
            ("Acme.Common", Some("Acme.V1"), "Acme.V1.Token"),
            ("Acme.Common.Deep", Some("V1"), "V1.Deep.Token"),
            // Another namespace that starts with the same letters, and one outside the default.
            ("Acme.CommonX", Some("V1"), "Acme.CommonX.Token"),
            ("Other", Some("V1"), "Other.Token"),
        ] {
            assert_eq!(scope.written(namespace, "Token", renamed), written);
        }
    }

    #[test]
    fn creates_projects_that_declare_their_namespace() {
        for (folder, name) in [
            ("MyApp", "my-app"),
            ("hello_world", "hello-world"),
            ("ex1", "ex1"),
            ("2024 app", "app"),
            ("\u{65e5}\u{672c}", "app"),
        ] {
            assert_eq!(package_name(folder), name, "{folder}");
        }
        let root = std::env::temp_dir().join(format!(
            "tsuzuri-new-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let created = create_project(&root.join("hello-world"), None, true).unwrap();
        assert_eq!(created.len(), 5);
        assert!(created[3].ends_with("AGENTS.md") && created[4].ends_with("llms.txt"));
        // `target/` holds the build output and the knowledge graph (G27).
        assert_eq!(
            std::fs::read_to_string(&created[2]).unwrap(),
            ".tsuzuri/\ntarget/\n"
        );
        let manifest_text = std::fs::read_to_string(&created[0]).unwrap();
        let manifest = parse_manifest(&manifest_text, 0).unwrap();
        assert_eq!(
            (manifest.name.as_str(), manifest.namespace.as_str()),
            ("hello-world", "HelloWorld")
        );
        assert!(!manifest_text.contains("edition"), "{manifest_text}");
        let main = std::fs::read_to_string(&created[1]).unwrap();
        assert!(main.starts_with("namespace HelloWorld\n\n"), "{main}");
        // The template's `main` is an entry point that the checker accepts.
        let module = crate::driver::Project::load(&root.join("hello-world"))
            .unwrap()
            .analyze()
            .unwrap();
        assert!(crate::llvm::main_entry(&module), "{main}");
        let again = create_project(&root.join("hello-world"), None, true).unwrap_err();
        assert!(again.message.contains("is not empty"), "{}", again.message);
        create_project(&root.join("other"), Some("Acme::Tools"), false).unwrap();
        assert!(
            std::fs::read_to_string(root.join("other/Tsuzuri.toml"))
                .unwrap()
                .contains("namespace = \"Acme::Tools\"")
        );
        assert!(
            std::fs::read_to_string(root.join("other/Main.tz"))
                .unwrap()
                .starts_with("namespace Acme::Tools\n\n")
        );
        for namespace in ["IO", "acme-tools", "A::::B", "Acme.Tools"] {
            assert!(
                create_project(&root.join("bad"), Some(namespace), false).is_err(),
                "{namespace}"
            );
        }
        assert!(!root.join("bad").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
