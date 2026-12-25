//! Writing the knowledge graph of an analysis (G27 §4–§6, D-60): `plan` decides before the
//! analysis whether anything is written (a fresh graph is left alone, and the analysis then runs
//! without a capture); `finish` builds the files from the analysis and publishes them. A failed
//! analysis writes a minimal graph: the marker, `manifest.json` with `complete: false`, and
//! `diag.jsonl`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::KgModel;
use super::input::{digest, hex, source_hash, stamp};
use super::manifest::{Freshness, Manifest, ModuleEntry, SCHEMA, compiler, inspect};
use super::settings::KgSettings;
use super::store::KgData;
use super::write::{Files, MANIFEST, marker_stamp, not_ours, read_marker};
use crate::check::CheckedModule;
use crate::check::kg_capture::Capture;
use crate::diagnostic::{Diagnostic, DiagnosticKind, DiagnosticSet, Span, json_string};
use crate::driver::{AnalysisKind, Project};

/// Where a graph is written and what it is written for.
#[derive(Clone, Debug)]
pub struct Target {
    pub dir: PathBuf,
    pub hash: String,
    pub stamp: String,
    pub(crate) force: bool,
}

#[derive(Clone, Debug)]
pub enum Plan {
    /// The command does not write a graph.
    Off,
    /// The graph is up to date (complete or for sources with errors): nothing is written.
    Fresh,
    Build(Target),
}

/// The declaration view of a checked analysis: what the checker captured, or the graph that was
/// built of it already (`analyze`).
pub(crate) enum View {
    Capture(Box<Capture>),
    Model(Box<KgModel>),
}

/// The analysis that `finish` writes the graph of.
pub(crate) enum Analysis<'a> {
    Checked {
        module: &'a CheckedModule,
        view: View,
        warnings: &'a DiagnosticSet,
    },
    Failed {
        errors: &'a DiagnosticSet,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Written { files: usize },
    Incomplete { files: usize },
}

/// The one-line notice of a graph that could not be written: `kg not updated: ...`.
pub fn notice(error: &Diagnostic) -> String {
    format!("kg not updated: {}", error.message)
}

/// Resolves `dir` once for ancestor checks (PB38): returns `None` when `dir` does not exist and
/// has at least one non-existent normal component (so no existing source file can reside inside
/// it), or `Some(canonical_dir)` when `dir` exists or collapses onto an existing directory via `..`.
fn resolve_target_dir(dir: &Path) -> Option<PathBuf> {
    if let Ok(real) = crate::cache::real_path(dir) {
        return Some(real);
    }
    let mut tail = Vec::new();
    let mut cursor = dir;
    while std::fs::symlink_metadata(cursor).is_err() {
        let name = cursor.file_name()?;
        tail.push(name.to_os_string());
        match cursor.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => cursor = parent,
            _ => {
                cursor = Path::new(".");
                break;
            }
        }
    }
    let mut resolved = crate::cache::real_path(cursor).ok()?;
    let mut unresolved_normal = 0usize;
    for part in tail.into_iter().rev() {
        if part == "." {
            continue;
        }
        if part == ".." {
            if unresolved_normal > 0 {
                unresolved_normal -= 1;
                resolved.pop();
            } else {
                resolved.pop();
            }
        } else {
            unresolved_normal += 1;
            resolved.push(part);
        }
    }
    (unresolved_normal == 0).then_some(resolved)
}

fn source_under_dir(
    path: &Path,
    canonical_dir: &Path,
    canonical_parents: &mut HashMap<PathBuf, Option<PathBuf>>,
) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return crate::cache::real_path(path).is_ok_and(|real| real.starts_with(canonical_dir));
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let canonical_parent = canonical_parents
        .entry(parent.to_path_buf())
        .or_insert_with(|| crate::cache::real_path(parent).ok());
    let Some(canonical_parent) = canonical_parent.as_deref() else {
        return false;
    };
    if canonical_parent.starts_with(canonical_dir) {
        return true;
    }
    path.file_name()
        .is_some_and(|name| canonical_parent.join(name).starts_with(canonical_dir))
}

/// Refuses a directory that is not a graph the compiler wrote, or that holds the project's sources.
pub fn protect(dir: &Path, project: &Project) -> Result<(), Diagnostic> {
    if std::fs::symlink_metadata(dir).is_ok() && !super::write::has_marker(dir) {
        return Err(not_ours(dir));
    }
    let Some(canonical_dir) = resolve_target_dir(dir) else {
        return Ok(());
    };
    let mut canonical_parents: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    // E28: the file of a `.tzlib` package, not the paths of its sources, which need not exist.
    if project
        .input_files(|source| source.origin == crate::check::ModuleOrigin::User)
        .any(|file| source_under_dir(file, &canonical_dir, &mut canonical_parents))
    {
        return Err(Diagnostic::of(
            DiagnosticKind::KgNotOurs,
            format!(
                "'{}' holds the project's sources and cannot be a KG; choose another directory with --kg-dir",
                dir.display()
            ),
            Span::default(),
        ));
    }
    Ok(())
}

/// The stamp of the running compiler, or the error of a compiler that cannot be identified.
pub fn current_stamp() -> Result<String, Diagnostic> {
    stamp().map(|stamp| hex(&stamp)).ok_or_else(|| {
        Diagnostic::of(
            DiagnosticKind::IoFailure,
            "cannot identify the running compiler",
            Span::default(),
        )
    })
}

/// Decides, before the analysis, whether the command writes the graph of `project`. `force`
/// rewrites a fresh graph.
pub fn plan(settings: &KgSettings, project: &Project, force: bool) -> Result<Plan, Diagnostic> {
    if !settings.wants(project) {
        return Ok(Plan::Off);
    }
    target_for(&settings.directory(project), project, force)
}

pub fn target_for(dir: &Path, project: &Project, force: bool) -> Result<Plan, Diagnostic> {
    protect(dir, project)?;
    let hash = hex(&source_hash(project));
    let stamp = current_stamp()?;
    if !force
        && matches!(
            inspect(dir, &hash, &stamp),
            Freshness::Fresh | Freshness::Incomplete(_)
        )
    {
        return Ok(Plan::Fresh);
    }
    Ok(Plan::Build(Target {
        dir: dir.to_owned(),
        hash,
        stamp,
        force,
    }))
}

/// The relative path of a source with `/` separators.
pub fn relative(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// `diag.jsonl`: each diagnostic as `check --json` writes it, with paths relative to the root, and
/// the note of the omitted ones.
pub fn diagnostics_jsonl(set: &DiagnosticSet, project: &Project) -> Vec<u8> {
    let files: Vec<(String, &str)> = project
        .sources
        .iter()
        .chain(&project.manifests)
        .map(|file| {
            (
                crate::package::without_instance_path(&relative(&file.relative_path)).to_owned(),
                file.text.as_str(),
            )
        })
        .collect();
    let lookup = |index: usize| files.get(index).map(|(path, text)| (path.as_str(), *text));
    let mut out = String::new();
    for diagnostic in &set.diagnostics {
        let source = project.source_for(diagnostic);
        out.push_str(&diagnostic.json_with(
            diagnostic.severity.as_str(),
            crate::package::without_instance_path(&relative(&source.relative_path)),
            &source.text,
            &lookup,
        ));
        out.push('\n');
    }
    if let Some(note) = set.omission_note() {
        out.push_str(&format!(
            "{{\"severity\":\"note\",\"message\":{}}}\n",
            json_string(&note)
        ));
    }
    out.into_bytes()
}

/// The name, version and edition of the project for the manifest: the root package's, else those of
/// the directory and the root source.
pub fn project_identity(project: &Project) -> (String, Option<String>, String) {
    // Every package's manifest is a `Tsuzuri.toml`: the root package's is the project's.
    let manifest = project.root_package.as_ref().and_then(|root| {
        project
            .manifests
            .iter()
            .find(|manifest| {
                manifest.relative_path == Path::new("Tsuzuri.toml")
                    && manifest.package.as_ref() == Some(root)
            })
            .and_then(|manifest| crate::package::parse_manifest(&manifest.text, 0).ok())
    });
    let name = match &manifest {
        Some(manifest) => manifest.name.clone(),
        None => project
            .project_directory()
            .and_then(|root| std::fs::canonicalize(root).ok())
            .and_then(|root| {
                root.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "project".to_owned()),
    };
    let edition = crate::syntax::Edition::LATEST.to_string();
    (name, manifest.map(|manifest| manifest.version), edition)
}

fn count_lines(bytes: Option<&[u8]>) -> u64 {
    bytes.map_or(0, |bytes| {
        bytes.iter().filter(|byte| **byte == b'\n').count() as u64
    })
}

fn count_matching(bytes: Option<&[u8]>, needle: &str) -> u64 {
    bytes.map_or(0, |bytes| {
        String::from_utf8_lossy(bytes)
            .lines()
            .filter(|line| line.contains(needle))
            .count() as u64
    })
}

/// The severities of `diag.jsonl`: (errors, warnings).
fn severities(set: &DiagnosticSet) -> (u64, u64) {
    let errors = set
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity.as_str() == "error")
        .count() as u64;
    let warnings = set
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity.as_str() == "warning")
        .count() as u64;
    (errors, warnings)
}

fn diff_lines(old_bytes: &[u8], new_bytes: &[u8], mut on_diff: impl FnMut(&str)) -> bool {
    let (Ok(old_text), Ok(new_text)) = (
        std::str::from_utf8(old_bytes),
        std::str::from_utf8(new_bytes),
    ) else {
        return false;
    };
    let old_set: HashSet<&str> = old_text.lines().filter(|l| !l.is_empty()).collect();
    let new_set: HashSet<&str> = new_text.lines().filter(|l| !l.is_empty()).collect();
    for &line in &old_set {
        if !new_set.contains(line) {
            on_diff(line);
        }
    }
    for &line in &new_set {
        if !old_set.contains(line) {
            on_diff(line);
        }
    }
    true
}

fn parallel_digests(
    entries: &[(&String, &Vec<u8>)],
    known: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let workers = crate::parallel::Parallelism::command_line().workers(entries.len(), 32);
    let mut result = BTreeMap::new();
    if workers < 2 {
        for &(path, bytes) in entries {
            let sha = known
                .get(path.as_str())
                .cloned()
                .unwrap_or_else(|| digest(bytes));
            result.insert(path.clone(), sha);
        }
        return result;
    }
    crate::parallel::ordered_for_each(
        entries.len(),
        workers,
        16,
        None,
        |index| {
            let (path, bytes) = entries[index];
            let sha = known
                .get(path.as_str())
                .cloned()
                .unwrap_or_else(|| digest(bytes));
            (path.clone(), sha)
        },
        |_, item| {
            let (path, sha) = item.get();
            result.insert(path, sha);
            std::ops::ControlFlow::Continue(())
        },
    );
    result
}

/// Computes which dependency modules and nodes have identical rows, facts, and incident edges
/// compared to a previous complete KG at `target`, so `add_cards_reusing` skips regenerating
/// their L1 and L2 brief cards (PB29 Phase 1).
fn compute_reusable_briefs<'a>(
    target: &'a Target,
    prev_manifest: &'a Manifest,
    data: &KgData,
    model_modules: &[super::ModuleInfo],
    fact_keys: &[String],
    files: &Files,
    known_digests: &mut BTreeMap<String, String>,
) -> Option<super::brief::ReusableBriefs<'a>> {
    if !model_modules
        .iter()
        .any(|module| module.origin.starts_with("dependency:"))
    {
        return None;
    }
    let marker_before = read_marker(&target.dir)?;
    let prev_nodes_sha = prev_manifest.files.get("nodes.jsonl")?;
    let prev_edges_sha = prev_manifest.files.get("edges.jsonl")?;
    let prev_nodes =
        super::store::read_verified_file(&target.dir, "nodes.jsonl", prev_nodes_sha).ok()?;
    let prev_edges =
        super::store::read_verified_file(&target.dir, "edges.jsonl", prev_edges_sha).ok()?;
    if read_marker(&target.dir).as_ref() != Some(&marker_before) {
        return None;
    }
    let mut dirty_modules: BTreeSet<String> = BTreeSet::new();
    let mut dirty_nodes: BTreeSet<String> = BTreeSet::new();
    let mut node_to_module: HashMap<String, String> = data
        .nodes
        .iter()
        .map(|node| (node.id.clone(), node.module.clone()))
        .collect();
    if !diff_lines(
        &prev_nodes,
        files.get("nodes.jsonl").unwrap_or_default(),
        |line| {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(line) {
                let id = val
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let module = val
                    .get("module")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if !id.is_empty() && !module.is_empty() {
                    node_to_module
                        .entry(id.to_owned())
                        .or_insert_with(|| module.to_owned());
                    dirty_nodes.insert(id.to_owned());
                    dirty_modules.insert(module.to_owned());
                }
            }
        },
    ) {
        return None;
    }
    // Check `facts/` digests per module key.
    let fact_entries: Vec<(&String, &Vec<u8>)> = files
        .0
        .iter()
        .filter(|(path, _)| path.starts_with("facts/"))
        .collect();
    for (path, sha) in parallel_digests(&fact_entries, known_digests) {
        known_digests.insert(path, sha);
    }
    let fact_names = super::write::unique_names(fact_keys);
    let prev_fact_keys: Vec<String> = prev_manifest
        .modules
        .iter()
        .map(|m| super::write::module_file_key(&m.key, &m.name))
        .collect();
    let prev_fact_names = super::write::unique_names(&prev_fact_keys);
    for module in model_modules {
        if !module.origin.starts_with("dependency:") {
            continue;
        }
        let file_key = super::write::module_file_key(&module.key, &module.id);
        let new_path = fact_names
            .get(&file_key)
            .map(|name| format!("facts/{name}.jsonl"));
        let prev_path = prev_fact_names
            .get(&file_key)
            .map(|name| format!("facts/{name}.jsonl"));
        let new_sha = new_path
            .as_deref()
            .and_then(|path| known_digests.get(path))
            .map(String::as_str);
        let prev_sha = prev_path
            .as_deref()
            .and_then(|path| prev_manifest.files.get(path))
            .map(String::as_str);
        if new_sha != prev_sha {
            dirty_modules.insert(module.id.clone());
        }
    }
    if !diff_lines(
        &prev_edges,
        files.get("edges.jsonl").unwrap_or_default(),
        |line| {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(line) {
                for field in ["from", "to"] {
                    if let Some(endpoint) = val.get(field).and_then(serde_json::Value::as_str) {
                        dirty_nodes.insert(endpoint.to_owned());
                        if let Some(owner) = node_to_module.get(endpoint) {
                            dirty_modules.insert(owner.clone());
                        }
                    }
                }
            }
        },
    ) {
        return None;
    }
    let clean_modules: BTreeSet<String> = model_modules
        .iter()
        .filter(|module| {
            module.origin.starts_with("dependency:") && !dirty_modules.contains(&module.id)
        })
        .map(|module| module.id.clone())
        .collect();
    let clean_nodes: BTreeSet<String> = data
        .nodes
        .iter()
        .filter(|node| {
            node.origin.starts_with("dependency:")
                && clean_modules.contains(&node.module)
                && !dirty_nodes.contains(&node.id)
        })
        .map(|node| node.id.clone())
        .collect();
    Some(super::brief::ReusableBriefs {
        dir: &target.dir,
        files: &prev_manifest.files,
        clean_modules,
        clean_nodes,
    })
}

/// The files and the counts of the graph of a checked analysis, without the manifest: the model's
/// files, `diag.jsonl`, the brief cards and the views.
pub fn checked_files(
    project: &Project,
    model: &KgModel,
    warnings: &DiagnosticSet,
) -> Result<(Files, Vec<(String, u64)>), Diagnostic> {
    let (files, model_modules, fact_keys) = emit_model_files(project, model, warnings)?;
    let (files, counts, _, _) =
        checked_files_from_emitted(project, files, &model_modules, &fact_keys, warnings, None)?;
    Ok((files, counts))
}

type CheckedGraphFiles = (
    Files,
    Vec<(String, u64)>,
    BTreeMap<String, String>,
    Option<super::brief::DeferredBriefs>,
);

fn emit_model_files(
    project: &Project,
    model: &KgModel,
    warnings: &DiagnosticSet,
) -> Result<(Files, Vec<super::ModuleInfo>, Vec<String>), Diagnostic> {
    let rendering = |error: std::io::Error| {
        Diagnostic::of(
            DiagnosticKind::IoFailure,
            format!("cannot render the KG: {error}"),
            Span::default(),
        )
    };
    let write_time = crate::timings::Phase::start("kg-write");
    let mut files = super::emit::emit_rows(model).map_err(rendering)?;
    files.put("diag.jsonl", diagnostics_jsonl(warnings, project));
    drop(write_time);
    let facts_time = crate::timings::Phase::start("kg-facts");
    files
        .0
        .extend(super::emit::emit_facts(model).map_err(rendering)?.0);
    drop(facts_time);
    let model_modules = model.modules().to_vec();
    let fact_keys = model
        .fact_modules()
        .into_iter()
        .map(str::to_owned)
        .collect();
    Ok((files, model_modules, fact_keys))
}

fn checked_files_from_emitted(
    project: &Project,
    mut files: Files,
    model_modules: &[super::ModuleInfo],
    fact_keys: &[String],
    warnings: &DiagnosticSet,
    target: Option<&Target>,
) -> Result<CheckedGraphFiles, Diagnostic> {
    let (errors, warning_count) = severities(warnings);
    let nodes = files.get("nodes.jsonl");
    let public_nodes = nodes.map_or(0, |bytes| {
        String::from_utf8_lossy(bytes)
            .lines()
            .filter(|line| {
                line.contains("\"public\":true") && !line.contains("\"kind\":\"module\"")
            })
            .count() as u64
    });
    let mut counts = vec![
        ("modules".to_owned(), model_modules.len() as u64),
        ("nodes".to_owned(), count_lines(nodes)),
        ("public_nodes".to_owned(), public_nodes),
        ("edges".to_owned(), count_lines(files.get("edges.jsonl"))),
        (
            "tests".to_owned(),
            count_matching(files.get("tests.jsonl"), "\"kind\":\"test\""),
        ),
        (
            "benches".to_owned(),
            count_matching(files.get("tests.jsonl"), "\"kind\":\"bench\""),
        ),
        ("errors".to_owned(), errors),
        ("warnings".to_owned(), warning_count),
    ];
    let mut known_digests = BTreeMap::new();
    let prev_manifest = target
        .filter(|target| !target.force)
        .filter(|target| marker_stamp(&target.dir).as_deref() == Some(target.stamp.as_str()))
        .and_then(|target| super::manifest::read(&target.dir).ok())
        .filter(|manifest| manifest.complete && manifest.schema == SCHEMA);
    let brief_time = crate::timings::Phase::start("kg-brief");
    let data = interim_data(project, model_modules, &files, warning_count)?;
    let reusable = match (target, &prev_manifest) {
        (Some(target), Some(prev)) => compute_reusable_briefs(
            target,
            prev,
            &data,
            model_modules,
            fact_keys,
            &files,
            &mut known_digests,
        ),
        _ => None,
    };
    if reusable.is_none()
        && let Some(facts) = &data.facts
    {
        facts.preload();
    }
    let modules: Vec<(String, String)> = model_modules
        .iter()
        .map(|module| (module.id.clone(), module.key.clone()))
        .collect();
    let mut deferred_cards = BTreeMap::new();
    let (l2_cards, l2_omitted) = super::brief::add_cards_reusing(
        &data,
        &modules,
        reusable.as_ref(),
        &mut files,
        &mut known_digests,
        &mut deferred_cards,
    );
    drop(brief_time);
    // The diagrams that need no ID (G30); one that cannot be drawn is left out.
    let views_time = crate::timings::Phase::start("kg-views");
    if let Ok(input) = crate::diagram::Input::from_kg_views(&data) {
        for (path, text) in crate::diagram::views(&input) {
            files.put(path, text.into_bytes());
        }
    }
    drop(views_time);
    counts.push(("l2_cards".to_owned(), l2_cards));
    counts.push(("l2_omitted".to_owned(), l2_omitted));
    let deferred = super::brief::DeferredBriefs::new(data, deferred_cards);
    Ok((files, counts, known_digests, deferred))
}

/// The graph of `files` as a reader will see it, before the manifest exists: what the cards and
/// the views read.
fn interim_data(
    project: &Project,
    model_modules: &[super::ModuleInfo],
    files: &Files,
    warnings: u64,
) -> Result<KgData, Diagnostic> {
    let (project_name, version, edition) = project_identity(project);
    let manifest = Manifest {
        schema: SCHEMA.to_owned(),
        compiler: String::new(),
        edition,
        project: project_name,
        version,
        complete: true,
        source_hash: String::new(),
        manifests: None,
        target: None,
        counts: vec![("warnings".to_owned(), warnings)],
        modules: model_modules
            .iter()
            .map(|module| ModuleEntry {
                name: module.id.clone(),
                key: module.key.clone(),
                origin: module.origin.clone(),
                path: String::new(),
                source: String::new(),
                declarations: Some(module.declarations.clone()),
            })
            .collect(),
        files: files
            .0
            .keys()
            .map(|path| (path.clone(), String::new()))
            .collect(),
    };
    KgData::from_parts_lean(&manifest, files).map_err(|reason| {
        Diagnostic::of(
            DiagnosticKind::IoFailure,
            format!("cannot read the KG that was built: {reason}"),
            Span::default(),
        )
    })
}

/// The manifest of `files` for `project`.
pub fn manifest_for(
    project: &Project,
    target_hash: &str,
    model: Option<&KgModel>,
    files: &Files,
    counts: Vec<(String, u64)>,
    complete: bool,
) -> Manifest {
    manifest_for_modules(
        project,
        target_hash,
        model.map(KgModel::modules),
        files,
        counts,
        complete,
        &BTreeMap::new(),
    )
}

fn manifest_for_modules(
    project: &Project,
    target_hash: &str,
    model_modules: Option<&[super::ModuleInfo]>,
    files: &Files,
    counts: Vec<(String, u64)>,
    complete: bool,
    known_digests: &BTreeMap<String, String>,
) -> Manifest {
    let (name, version, edition) = project_identity(project);
    let inputs = project.inputs();
    let mut modules: Vec<ModuleEntry> = match model_modules {
        Some(list) => {
            let workers = crate::parallel::Parallelism::command_line().workers(list.len(), 32);
            if workers < 2 {
                list.iter()
                    .map(|module| ModuleEntry {
                        name: module.id.clone(),
                        key: module.key.clone(),
                        origin: module.origin.clone(),
                        path: inputs.get(module.source).map_or_else(String::new, |input| {
                            crate::package::without_instance_path(&input.path.replace('\\', "/"))
                                .to_owned()
                        }),
                        source: inputs
                            .get(module.source)
                            .map_or_else(String::new, |input| digest(input.text.as_bytes())),
                        declarations: Some(module.declarations.clone()),
                    })
                    .collect()
            } else {
                let mut built = Vec::with_capacity(list.len());
                crate::parallel::ordered_for_each(
                    list.len(),
                    workers,
                    16,
                    None,
                    |index| {
                        let module = &list[index];
                        ModuleEntry {
                            name: module.id.clone(),
                            key: module.key.clone(),
                            origin: module.origin.clone(),
                            path: inputs.get(module.source).map_or_else(String::new, |input| {
                                crate::package::without_instance_path(
                                    &input.path.replace('\\', "/"),
                                )
                                .to_owned()
                            }),
                            source: inputs
                                .get(module.source)
                                .map_or_else(String::new, |input| digest(input.text.as_bytes())),
                            declarations: Some(module.declarations.clone()),
                        }
                    },
                    |_, item| {
                        built.push(item.get());
                        std::ops::ControlFlow::Continue(())
                    },
                );
                built
            }
        }
        None => Vec::new(),
    };
    modules.sort_by(|a, b| a.name.cmp(&b.name));
    let entries: Vec<(&String, &Vec<u8>)> = files.0.iter().collect();
    Manifest {
        schema: SCHEMA.to_owned(),
        compiler: compiler(),
        edition,
        project: name,
        version,
        complete,
        source_hash: target_hash.to_owned(),
        manifests: Some(super::input::hex(&super::input::manifests_hash(project))),
        target: project
            .cache_target
            .map(|target| target.cache_key().to_owned()),
        counts,
        modules,
        files: parallel_digests(&entries, known_digests),
    }
}

/// The files of the graph of `analysis`, the manifest included, and whether it is complete.
pub(crate) fn files_of(
    target_hash: &str,
    project: &Project,
    analysis: Analysis<'_>,
) -> Result<(Files, bool), Diagnostic> {
    let (files, complete, _) = files_of_target(target_hash, None, project, analysis)?;
    Ok((files, complete))
}

type BuiltGraphFiles = (Files, bool, Option<super::brief::DeferredBriefs>);

fn files_of_target(
    target_hash: &str,
    target: Option<&Target>,
    project: &Project,
    analysis: Analysis<'_>,
) -> Result<BuiltGraphFiles, Diagnostic> {
    match analysis {
        Analysis::Checked {
            module,
            view,
            warnings,
        } => {
            let (emitted, model_modules, fact_keys) = {
                let model = match view {
                    View::Capture(mut capture) => {
                        let record = capture.record.take();
                        let model_time = crate::timings::Phase::start("kg-model");
                        let (model, dep_graph) = KgModel::build_with_ticket(
                            &project.inputs(),
                            module,
                            *capture,
                            record.as_deref(),
                        );
                        drop(model_time);
                        if let (Some(ticket), Some(dep_graph)) = (record, dep_graph) {
                            record_dependencies(dep_graph, *ticket);
                        }
                        model
                    }
                    View::Model(model) => *model,
                };
                // Drop `KgModel` immediately after emitting JSONL files so it never overlaps with
                // `interim_data`, brief card rendering, views, or manifest digests (PB35 Phase 2).
                emit_model_files(project, &model, warnings)?
            };
            let (mut files, counts, known_digests, deferred) = checked_files_from_emitted(
                project,
                emitted,
                &model_modules,
                &fact_keys,
                warnings,
                target,
            )?;
            let manifest = manifest_for_modules(
                project,
                target_hash,
                Some(&model_modules),
                &files,
                counts,
                true,
                &known_digests,
            );
            files.put(MANIFEST, manifest.render().into_bytes());
            Ok((files, true, deferred))
        }
        Analysis::Failed { errors } => {
            let mut files = Files::default();
            files.put("diag.jsonl", diagnostics_jsonl(errors, project));
            let (error_count, warning_count) = severities(errors);
            let counts = vec![
                ("errors".to_owned(), error_count),
                ("warnings".to_owned(), warning_count),
            ];
            let manifest = manifest_for(project, target_hash, None, &files, counts, false);
            files.put(MANIFEST, manifest.render().into_bytes());
            Ok((files, false, None))
        }
    }
}

/// Records the rows and `S_dep` specialization facts of a full analysis (PB27, PB29 Phase 2).
/// A graph whose traversals ran out of their budget is not recorded.
fn record_dependencies(
    graph: super::dependency::DependencyGraph,
    ticket: super::dependency::Ticket,
) {
    let _record_time = crate::timings::Phase::start("summary-record");
    let limit = crate::check::kg_capture::VIEW_NODES as u64;
    if graph.visited.iter().all(|visited| *visited < limit) {
        crate::frontend_cache::write_graph(
            &ticket.path,
            &graph.encode(
                &ticket.identity,
                &ticket.key,
                &ticket.root_world,
                ticket.contracts,
            ),
        );
    }
}

/// Why `memory` built no graph.
#[derive(Debug)]
pub enum Unbuilt {
    /// The project does not type-check.
    Errors(DiagnosticSet),
    Failure(Diagnostic),
}

/// The graph of `project` built in memory and written nowhere, without the frontend cache: for the
/// readers that must not write (`tsuzuri mcp`, G29 D6).
pub fn memory(project: &Project) -> Result<KgData, Unbuilt> {
    let hash = hex(&super::input::source_hash(project));
    let mut capture = Capture::default();
    let module = project
        .analyze_cached_captured(
            false,
            AnalysisKind::Tests,
            &mut capture,
            crate::check::contracts::ContractMode::Check,
        )
        .map_err(Unbuilt::Errors)?;
    let warnings = DiagnosticSet::from_diagnostics(module.warnings.iter().cloned(), 0);
    let (files, _) = files_of(
        &hash,
        project,
        Analysis::Checked {
            module: &module,
            view: View::Capture(Box::new(capture)),
            warnings: &warnings,
        },
    )
    .map_err(Unbuilt::Failure)?;
    let manifest = files
        .get(MANIFEST)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(|text| Manifest::parse(text).ok())
        .ok_or_else(|| {
            Unbuilt::Failure(Diagnostic::of(
                DiagnosticKind::IoFailure,
                "cannot read the KG that was built in memory",
                Span::default(),
            ))
        })?;
    KgData::from_parts(&manifest, &files).map_err(|reason| {
        Unbuilt::Failure(Diagnostic::of(
            DiagnosticKind::IoFailure,
            format!("cannot read the KG that was built in memory: {reason}"),
            Span::default(),
        ))
    })
}

/// Builds the files of the graph of `analysis` and publishes them at `target`.
pub(crate) fn finish(
    target: &Target,
    project: &Project,
    analysis: Analysis<'_>,
) -> Result<Outcome, Diagnostic> {
    let (files, complete, deferred) =
        files_of_target(&target.hash, Some(target), project, analysis)?;
    let _publish = crate::timings::Phase::start("kg-publish");
    let written = super::write::publish_with_deferred(
        &target.dir,
        &files,
        &target.stamp,
        !target.force,
        deferred.as_ref(),
    )?;
    Ok(if complete {
        Outcome::Written { files: written }
    } else {
        Outcome::Incomplete { files: written }
    })
}

/// A graph to write after the analysis: where, and the declaration view that the analysis filled.
pub struct Pending {
    target: Target,
    view: View,
}

/// Runs the analysis of a command (`check`, `build`, `run`, `test`) once: with a capture when
/// `plan` writes the graph, and as `analyze_cached` otherwise. The project first gets the std
/// modules that `contracts` uses (`Project::prepare_contracts`).
///
/// `reduction` selects whether unreferenced functions of dependency packages may be omitted using
/// a verified project summary (PB20 / PB27 / PB28).
pub fn analyze(
    project: &mut Project,
    cache: bool,
    kind: crate::driver::AnalysisKind,
    plan: Plan,
    contracts: crate::check::contracts::ContractMode,
    reduction: crate::AnalysisReduction,
) -> (Result<CheckedModule, DiagnosticSet>, Option<Pending>) {
    project.prepare_contracts(contracts);
    match plan {
        Plan::Build(target) => {
            let mut capture = Capture {
                reduction,
                ..Capture::default()
            };
            let mut result = project.analyze_cached_captured(cache, kind, &mut capture, contracts);
            let view = match &result {
                // The graph of an analysis that left functions out is built now: only the
                // traversals tell whether the recorded rows stand for those of this program.
                Ok(module) if capture.spliced.is_some() => {
                    let model_time = crate::timings::Phase::start("kg-model");
                    let model = KgModel::build(&project.inputs(), module, capture);
                    drop(model_time);
                    if model.overflows() {
                        let mut capture = Capture::default();
                        result =
                            project.analyze_cached_captured(cache, kind, &mut capture, contracts);
                        View::Capture(Box::new(capture))
                    } else {
                        View::Model(Box::new(model))
                    }
                }
                _ => View::Capture(Box::new(capture)),
            };
            (result, Some(Pending { target, view }))
        }
        Plan::Off | Plan::Fresh => (
            project.analyze_cached_with_contracts_reduced(cache, kind, contracts, reduction),
            None,
        ),
    }
}

/// Writes the graph of the analysis that `pending` captured: `Ok` with the module's warnings
/// (without `W1006`, which only a flag adds), or `Err` with its errors. Returns the notice of a
/// graph that could not be written.
pub fn complete(
    pending: Pending,
    project: &Project,
    result: Result<&CheckedModule, &DiagnosticSet>,
) -> Option<String> {
    let outcome = match result {
        Ok(module) => {
            let warnings = DiagnosticSet::from_diagnostics(module.warnings.iter().cloned(), 0);
            finish(
                &pending.target,
                project,
                Analysis::Checked {
                    module,
                    view: pending.view,
                    warnings: &warnings,
                },
            )
        }
        Err(errors) => finish(&pending.target, project, Analysis::Failed { errors }),
    };
    outcome.err().map(|error| notice(&error))
}
