//! The I/O half of `tsuzuri bindgen` (E11): reads the header, runs Clang, and writes
//! the module that `crate::bindgen::generate` produces.

use super::*;
use crate::bindgen::{Arguments, Extras, Failure, HeaderInfo, MARKER, MAX_AST_BYTES};
use crate::cache::Sha256;
use std::collections::BTreeMap;

const CLANG_HINT: &str = "install LLVM/Clang 17+ or set TSUZURI_CLANG to its executable";
const HEADER_HINT: &str =
    "fix the header, or pass the directories that it includes with --include-dir";

/// Generates `arguments.output` from `arguments.header`. Returns the header text, for
/// showing the `W2002` warnings at their declarations, and the warnings. Nothing is
/// written when this fails.
pub fn bindgen(arguments: &Arguments) -> Result<(String, Vec<Diagnostic>), SourceError> {
    let header = &arguments.header;
    let at_header = |diagnostic| SourceError::new(header, diagnostic);
    let metadata = fs::metadata(header)
        .map_err(|error| at_header(io_error("inspect header", header, error)))?;
    if !metadata.is_file() {
        return Err(at_header(driver_error_of(
            DiagnosticKind::InputNotRegularFile,
            "the header must be a regular file",
        )));
    }
    let mut bytes = Vec::new();
    fs::File::open(header)
        .and_then(|file| file.take(MAX_AST_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|error| at_header(io_error("read header", header, error)))?;
    if bytes.len() > MAX_AST_BYTES {
        return Err(at_header(driver_error_of(
            DiagnosticKind::InputTooLarge,
            format!("the header exceeds {MAX_AST_BYTES} bytes"),
        )));
    }
    let path = crate::cache::real_path(header)
        .map_err(|error| at_header(io_error("resolve header", header, error)))?;
    let path_text = path.to_str().ok_or_else(|| {
        at_header(driver_error_of(
            DiagnosticKind::InputPathNotUtf8,
            "the header path must be valid UTF-8",
        ))
    })?;
    let mut hash = Sha256::new();
    hash.update(&bytes);
    let sha256 = hash.hex();

    let clang = tool("TSUZURI_CLANG", "clang");
    let version = run_tool(Command::new(&clang).arg("--version"), CLANG_HINT).map_err(at_header)?;
    let clang_version = version.lines().next().unwrap_or("").trim().to_owned();
    let target = run_tool(Command::new(&clang).arg("-dumpmachine"), CLANG_HINT)
        .map_err(at_header)?
        .trim()
        .to_owned();
    if !crate::bindgen::lp64_target(&target) {
        return Err(at_header(driver_error_of(
            DiagnosticKind::BindgenUnsupportedTarget,
            format!(
                "bindgen supports only 64-bit LP64 targets (Linux x64/ARM64 and macOS ARM64); '{target}' is not supported"
            ),
        )));
    }
    let mut command = Command::new(&clang);
    command.args([
        "-x",
        "c",
        "-std=gnu17",
        "-fsyntax-only",
        "-Xclang",
        "-ast-dump=json",
    ]);
    for directory in &arguments.include_dirs {
        command.arg("-I").arg(directory);
    }
    command.arg(&path);
    let ast = capture(&mut command, "clang AST output", HEADER_HINT).map_err(at_header)?;
    // `-dD` keeps each `#define` with line markers that place it in its file; `-dM`
    // prints the macros as they end, after `#pragma pop_macro` too.
    let mut macros = Vec::new();
    for listing in ["-dD", "-dM"] {
        let mut command = Command::new(&clang);
        command.args(["-x", "c", "-std=gnu17", "-E", listing]);
        for directory in &arguments.include_dirs {
            command.arg("-I").arg(directory);
        }
        command.arg(&path);
        let output =
            capture(&mut command, "clang preprocessor output", HEADER_HINT).map_err(at_header)?;
        macros.push(String::from_utf8_lossy(&output).into_owned());
    }
    let unreadable = |error: &dyn std::fmt::Display| {
        at_header(driver_error_of(
            DiagnosticKind::BindgenUnreadableAst,
            format!(
                "clang produced an unreadable AST ({error}); use LLVM/Clang 17+ or bind a simpler header"
            ),
        ))
    };
    let ast: serde_json::Value =
        serde_json::from_slice(&ast).map_err(|error| unreadable(&error))?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let generated = crate::bindgen::generate_with(
        &ast,
        &HeaderInfo {
            path: path_text,
            file_name: &file_name,
            sha256: &sha256,
            clang_version: &clang_version,
            target: &target,
        },
        &Extras {
            preprocessed: Some(&macros[0]),
            final_macros: Some(&macros[1]),
            header_text: &bytes,
            buffers: &arguments.buffers,
            consumes: &arguments.consumes,
            nonnulls: &arguments.nonnulls,
        },
    )
    .map_err(|failure| match failure {
        Failure::Ast(error) => unreadable(&error),
        Failure::Annotation(message) => SourceError::new(
            Path::new("<command line>"),
            driver_error_of(DiagnosticKind::BindgenAnnotationError, message),
        ),
    })?;
    publish(&path, &arguments.output, &generated.text)
        .map_err(|error| SourceError::new(&arguments.output, error))?;
    let warnings = generated
        .skipped
        .iter()
        .map(|skipped| {
            let advice = if skipped.reason.contains("packed on the stack") {
                "wrap it in a C function with a supported signature"
            } else {
                "declare it by hand or wrap it in a C function with a supported signature"
            };
            Diagnostic::of(
                DiagnosticKind::BindgenSkippedDeclaration,
                format!(
                    "skipped C declaration '{}': {}; {advice}",
                    skipped.name, skipped.reason
                ),
                Span::new(skipped.offset, skipped.offset + skipped.length),
            )
        })
        .collect();
    Ok((String::from_utf8_lossy(&bytes).into_owned(), warnings))
}

/// Runs a tool whose stdout is data. Stdout stops at `MAX_AST_BYTES`; stderr, which
/// holds Clang's warnings, is read on another thread so a full pipe cannot block it.
fn capture(command: &mut Command, what: &str, failure_hint: &str) -> Result<Vec<u8>, Diagnostic> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            driver_error_of(
                DiagnosticKind::ExternalToolNotRunnable,
                format!("cannot execute '{name}': {error}; {CLANG_HINT}"),
            )
        })?;
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let errors = std::thread::spawn(move || {
        let mut errors = Vec::new();
        let _ = stderr.read_to_end(&mut errors);
        errors
    });
    let mut output = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("stdout is piped")
        .take(MAX_AST_BYTES as u64 + 1)
        .read_to_end(&mut output);
    if output.len() > MAX_AST_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        let _ = errors.join();
        return Err(driver_error_of(
            DiagnosticKind::ExternalToolOutputTooLarge,
            format!(
                "{what} exceeds {MAX_AST_BYTES} bytes; bind a smaller header that includes only the declarations you need"
            ),
        ));
    }
    let status = child.wait().map_err(|error| {
        driver_error_of(
            DiagnosticKind::ExternalToolWaitFailed,
            format!("cannot wait for '{name}': {error}"),
        )
    })?;
    let errors = errors.join().unwrap_or_default();
    read.map_err(|error| {
        driver_error_of(
            DiagnosticKind::ExternalToolReadFailed,
            format!("cannot read from '{name}': {error}"),
        )
    })?;
    if !status.success() {
        return Err(driver_error_of(
            DiagnosticKind::ExternalToolFailed,
            format!(
                "'{name}' failed ({status}):\n{}\n{failure_hint}",
                String::from_utf8_lossy(&errors).trim()
            ),
        ));
    }
    Ok(output)
}

/// Writes the output through a staged file and a rename, checking the protection rules
/// before staging and again just before the rename.
fn publish(header: &Path, output: &Path, text: &str) -> Result<(), Diagnostic> {
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    protect_bindgen_output(header, output)?;
    fs::create_dir_all(parent).map_err(|error| io_error("create output parent", parent, error))?;
    let temporary = TemporaryDirectory::new(parent)?;
    let staged = temporary.path.join("generated.tz");
    fs::write(&staged, text).map_err(|error| io_error("write bindgen output", &staged, error))?;
    protect_bindgen_output(header, output)?;
    fs::rename(&staged, output).map_err(|error| io_error("write bindgen output", output, error))?;
    temporary.close()
}

/// bindgen writes only a `.tz` file that is not the header and is either new or a
/// regular file whose first line is [`MARKER`], so it never replaces hand-written code.
fn protect_bindgen_output(header: &Path, output: &Path) -> Result<(), Diagnostic> {
    if output.extension() != Some(OsStr::new("tz")) {
        return Err(driver_error_of(
            DiagnosticKind::OutputExtensionInvalid,
            "bindgen output must have the .tz extension",
        ));
    }
    let metadata = match fs::symlink_metadata(output) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error("inspect output", output, error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(driver_error_of(
            DiagnosticKind::OutputNotRegularFile,
            "the output must not be a symlink, directory, or special file",
        ));
    }
    let header_path =
        fs::canonicalize(header).map_err(|error| io_error("resolve header", header, error))?;
    let destination =
        fs::canonicalize(output).map_err(|error| io_error("resolve output", output, error))?;
    if header_path == destination || same_file(header, output, &metadata)? {
        return Err(driver_error_of(
            DiagnosticKind::OutputOverwritesInput,
            "bindgen output must not overwrite the header",
        ));
    }
    let mut first = Vec::new();
    fs::File::open(output)
        .and_then(|file| file.take(MARKER.len() as u64 + 2).read_to_end(&mut first))
        .map_err(|error| io_error("read output", output, error))?;
    let marked = first.strip_prefix(MARKER.as_bytes()).is_some_and(|rest| {
        rest.is_empty() || rest.starts_with(b"\n") || rest.starts_with(b"\r\n")
    });
    if !marked {
        return Err(driver_error_of(
            DiagnosticKind::BindgenOutputNotGenerated,
            format!(
                "refusing to overwrite '{}': it does not start with the tsuzuri bindgen marker; delete it or choose another output",
                output.display()
            ),
        ));
    }
    Ok(())
}

/// `tsuzuri bindgen --winmd FILE --api LIST -o DIR` (W27): reads the `.winmd` file and API list,
/// writes generated modules under `arguments.output`, deletes stale generated `.tz` files that are
/// no longer in the allowlist closure, and returns `W2002` warnings for skipped declarations.
pub fn bindgen_winmd(
    arguments: &crate::bindgen_winmd::WinmdArguments,
) -> Result<(String, Vec<Diagnostic>), SourceError> {
    use crate::bindgen_winmd::{WinmdGenError, WinmdHeaderInfo};
    use crate::winmd::{MAX_WINMD_BYTES, Metadata};

    let at_winmd = |diagnostic| SourceError::new(&arguments.winmd, diagnostic);
    let at_api = |diagnostic| SourceError::new(&arguments.api, diagnostic);
    let at_out = |diagnostic| SourceError::new(&arguments.output, diagnostic);

    let winmd_meta = fs::metadata(&arguments.winmd)
        .map_err(|error| at_winmd(io_error("inspect winmd", &arguments.winmd, error)))?;
    if !winmd_meta.is_file() {
        return Err(at_winmd(driver_error_of(
            DiagnosticKind::InputNotRegularFile,
            "the winmd input must be a regular file",
        )));
    }
    let mut winmd_bytes = Vec::new();
    fs::File::open(&arguments.winmd)
        .and_then(|file| {
            file.take(MAX_WINMD_BYTES as u64 + 1)
                .read_to_end(&mut winmd_bytes)
        })
        .map_err(|error| at_winmd(io_error("read winmd", &arguments.winmd, error)))?;
    if winmd_bytes.len() > MAX_WINMD_BYTES {
        return Err(at_winmd(driver_error_of(
            DiagnosticKind::InputTooLarge,
            format!("the winmd file exceeds {MAX_WINMD_BYTES} bytes"),
        )));
    }

    let api_meta = fs::metadata(&arguments.api)
        .map_err(|error| at_api(io_error("inspect api list", &arguments.api, error)))?;
    if !api_meta.is_file() {
        return Err(at_api(driver_error_of(
            DiagnosticKind::InputNotRegularFile,
            "the API list must be a regular file",
        )));
    }
    let mut api_bytes = Vec::new();
    fs::File::open(&arguments.api)
        .and_then(|file| {
            file.take(MAX_AST_BYTES as u64 + 1)
                .read_to_end(&mut api_bytes)
        })
        .map_err(|error| at_api(io_error("read api list", &arguments.api, error)))?;
    if api_bytes.len() > MAX_AST_BYTES {
        return Err(at_api(driver_error_of(
            DiagnosticKind::InputTooLarge,
            format!("the API list exceeds {MAX_AST_BYTES} bytes"),
        )));
    }
    let api_text = String::from_utf8(api_bytes).map_err(|_| {
        at_api(driver_error_of(
            DiagnosticKind::InputNotUtf8,
            "the API list must be valid UTF-8",
        ))
    })?;

    let mut winmd_hash = Sha256::new();
    winmd_hash.update(&winmd_bytes);
    let winmd_sha256 = winmd_hash.hex();

    let mut api_hash = Sha256::new();
    api_hash.update(api_text.as_bytes());
    let api_sha256 = api_hash.hex();

    let metadata = Metadata::read(&winmd_bytes).map_err(|error| {
        at_winmd(driver_error_of(
            DiagnosticKind::WinmdUnreadable,
            format!("unreadable winmd metadata: {error}"),
        ))
    })?;

    let winmd_name = arguments
        .winmd
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let api_name = arguments
        .api
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let generated = crate::bindgen_winmd::generate_winmd(
        &metadata,
        &api_text,
        &WinmdHeaderInfo {
            winmd_name: &winmd_name,
            winmd_sha256: &winmd_sha256,
            api_name: &api_name,
            api_sha256: &api_sha256,
        },
    )
    .map_err(|error| match error {
        WinmdGenError::UnknownApi { message, .. } => {
            at_api(driver_error_of(DiagnosticKind::BindgenUnknownApi, message))
        }
        WinmdGenError::ApiLimit(message) => {
            at_api(driver_error_of(DiagnosticKind::BindgenApiLimit, message))
        }
        WinmdGenError::AmbiguousModule(message) => at_winmd(driver_error_of(
            DiagnosticKind::BindgenAmbiguousModule,
            message,
        )),
        WinmdGenError::Unreadable(message) => at_winmd(driver_error_of(
            DiagnosticKind::WinmdUnreadable,
            format!("unreadable winmd metadata: {message}"),
        )),
    })?;

    publish_winmd_directory(&arguments.output, &generated.files).map_err(at_out)?;

    let warnings = generated
        .skipped
        .iter()
        .map(|skipped| {
            Diagnostic::of(
                DiagnosticKind::BindgenSkippedDeclaration,
                format!(
                    "skipped Win32 declaration '{}': {}; declare it by hand if needed",
                    skipped.name, skipped.reason
                ),
                Span::default(),
            )
        })
        .collect();
    Ok((api_text, warnings))
}

fn file_starts_with_marker(path: &Path) -> Result<bool, Diagnostic> {
    let mut first = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MARKER.len() as u64 + 2).read_to_end(&mut first))
        .map_err(|error| io_error("read output", path, error))?;
    Ok(first.strip_prefix(MARKER.as_bytes()).is_some_and(|rest| {
        rest.is_empty() || rest.starts_with(b"\n") || rest.starts_with(b"\r\n")
    }))
}

fn check_existing_generated_file(path: &Path) -> Result<(), Diagnostic> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error("inspect output", path, error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(driver_error_of(
            DiagnosticKind::OutputNotRegularFile,
            format!(
                "refusing to overwrite '{}': output target is not a regular file",
                path.display()
            ),
        ));
    }
    if !file_starts_with_marker(path)? {
        return Err(driver_error_of(
            DiagnosticKind::BindgenOutputNotGenerated,
            format!(
                "refusing to overwrite '{}': it does not start with the tsuzuri bindgen marker; delete it or choose another output",
                path.display()
            ),
        ));
    }
    Ok(())
}

fn publish_winmd_directory(
    output_dir: &Path,
    files: &std::collections::BTreeMap<String, String>,
) -> Result<(), Diagnostic> {
    match fs::symlink_metadata(output_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(driver_error_of(
                    DiagnosticKind::OutputNotRegularFile,
                    format!(
                        "bindgen --winmd output '{}' must be a directory",
                        output_dir.display()
                    ),
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(io_error("inspect output directory", output_dir, error)),
    }

    // Verify every relative target path (strictly normal components, no drive/root/traversal),
    // every intermediate directory, and every existing target file before writing or removing anything.
    for rel in files.keys() {
        let rel_path = Path::new(rel);
        if rel.is_empty()
            || rel.contains('\\')
            || rel.contains(':')
            || rel_path.has_root()
            || !rel_path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Err(driver_error_of(
                DiagnosticKind::WinmdUnreadable,
                format!("refusing to write invalid relative module path '{rel}'"),
            ));
        }
        let mut prefix = output_dir.to_path_buf();
        let parts: Vec<&str> = rel.split('/').collect();
        for dir_part in &parts[..parts.len().saturating_sub(1)] {
            prefix.push(dir_part);
            match fs::symlink_metadata(&prefix) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(driver_error_of(
                            DiagnosticKind::OutputNotRegularFile,
                            format!(
                                "refusing to write through '{}': intermediate path is not a regular directory",
                                prefix.display()
                            ),
                        ));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(io_error("inspect output directory", &prefix, error)),
            }
        }
        let target = output_dir.join(rel);
        check_existing_generated_file(&target)?;
    }

    fs::create_dir_all(output_dir)
        .map_err(|error| io_error("create output directory", output_dir, error))?;

    let mut kept_canonical = std::collections::BTreeSet::new();
    for (rel, text) in files {
        let target = output_dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| io_error("create output directory", parent, error))?;
        }
        check_existing_generated_file(&target)?;
        fs::write(&target, text)
            .map_err(|error| io_error("write bindgen output", &target, error))?;
        if let Ok(canon) = fs::canonicalize(&target) {
            kept_canonical.insert(canon);
        }
    }

    // Remove stale `.tz` files under `output_dir` that start with `MARKER` and are no longer generated.
    // Match retained files by canonical filesystem identity as well so case-insensitive filesystems
    // never delete a file updated through a differently cased alias.
    prune_stale_generated(output_dir, output_dir, files, &kept_canonical)?;
    Ok(())
}

fn prune_stale_generated(
    root: &Path,
    dir: &Path,
    kept: &std::collections::BTreeMap<String, String>,
    kept_canonical: &std::collections::BTreeSet<PathBuf>,
) -> Result<bool, Diagnostic> {
    let entries =
        fs::read_dir(dir).map_err(|error| io_error("read output directory", dir, error))?;
    let mut has_remaining = false;
    for entry in entries {
        let entry = entry.map_err(|error| io_error("read output directory", dir, error))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|error| io_error("inspect output", &path, error))?;
        if meta.file_type().is_symlink() {
            has_remaining = true;
            continue;
        }
        if meta.is_dir() {
            let child_has = prune_stale_generated(root, &path, kept, kept_canonical)?;
            if !child_has {
                let _ = fs::remove_dir(&path);
            } else {
                has_remaining = true;
            }
            continue;
        }
        if meta.is_file() && path.extension() == Some(OsStr::new("tz")) {
            let rel = path
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            let is_kept = kept.contains_key(&rel)
                || fs::canonicalize(&path).is_ok_and(|canon| kept_canonical.contains(&canon));
            if !is_kept && file_starts_with_marker(&path)? {
                fs::remove_file(&path)
                    .map_err(|error| io_error("remove stale bindgen output", &path, error))?;
                continue;
            }
        }
        has_remaining = true;
    }
    Ok(has_remaining)
}

/// One `W2002` of `bindgen --objc`, at its header.
pub struct HeaderWarning {
    pub path: PathBuf,
    pub source: std::rc::Rc<str>,
    pub diagnostic: Diagnostic,
}

/// The headers that `bindgen --objc` reads for spelling ranges, protocol scans, and warnings.
#[derive(Default)]
struct HeaderFiles {
    files: BTreeMap<String, Option<std::rc::Rc<[u8]>>>,
}

impl crate::bindgen_objc::SourceFiles for HeaderFiles {
    fn read(&mut self, path: &str) -> Option<std::rc::Rc<[u8]>> {
        self.files
            .entry(path.to_owned())
            .or_insert_with(|| {
                let mut bytes = Vec::new();
                let limit = crate::bindgen_objc_input::MAX_SOURCE_BYTES;
                fs::File::open(path)
                    .and_then(|file| file.take(limit as u64 + 1).read_to_end(&mut bytes))
                    .ok()
                    .filter(|_| bytes.len() <= limit)
                    .map(|_| std::rc::Rc::from(bytes))
            })
            .clone()
    }
}

const SDK_HINT: &str =
    "tsuzuri bindgen --objc needs the macOS SDK; install the Command Line Tools or Xcode";

fn apple_sdk_missing(detail: &str) -> Diagnostic {
    driver_error_of(
        DiagnosticKind::BindgenAppleSdkMissing,
        format!("{SDK_HINT}{detail}"),
    )
}

/// Runs Clang's JSON AST dump and feeds each element of the translation unit to `builder` while
/// the output streams, so the AST is never held whole (spec 2).
fn stream_ast(
    command: &mut Command,
    builder: &mut crate::bindgen_objc::ModelBuilder,
    files: &mut HeaderFiles,
) -> Result<(), Diagnostic> {
    use crate::bindgen_objc_input::{MAX_STREAM_BYTES, SplitError, Splitter};
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            driver_error_of(
                DiagnosticKind::ExternalToolNotRunnable,
                format!("cannot execute '{name}': {error}; {CLANG_HINT}"),
            )
        })?;
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let errors = std::thread::spawn(move || {
        let mut errors = Vec::new();
        let _ = stderr.read_to_end(&mut errors);
        errors
    });
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let mut splitter = Splitter::new();
    let mut total: u64 = 0;
    let mut buffer = vec![0u8; 1 << 20];
    let mut failure: Option<Diagnostic> = None;
    let unreadable = |message: String| {
        driver_error_of(
            DiagnosticKind::BindgenUnreadableAst,
            format!("clang produced an unreadable AST ({message}); use LLVM/Clang 17+"),
        )
    };
    let too_large = |what: String| {
        driver_error_of(
            DiagnosticKind::ExternalToolOutputTooLarge,
            format!("{what}; list fewer frameworks"),
        )
    };
    loop {
        let read = match stdout.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                failure = Some(driver_error_of(
                    DiagnosticKind::ExternalToolReadFailed,
                    format!("cannot read from '{name}': {error}"),
                ));
                break;
            }
        };
        total += read as u64;
        if total > MAX_STREAM_BYTES {
            failure = Some(too_large(format!(
                "clang AST output exceeds {MAX_STREAM_BYTES} bytes"
            )));
            break;
        }
        let mut element_error: Option<Diagnostic> = None;
        let pushed = splitter.push(
            &buffer[..read],
            &mut |element| match serde_json::from_slice::<serde_json::Value>(element) {
                Ok(value) => {
                    if let Err(message) = builder.add(&value, files) {
                        element_error = Some(unreadable(message));
                        return Err(SplitError::Malformed(String::new()));
                    }
                    Ok(())
                }
                Err(error) => Err(SplitError::Malformed(error.to_string())),
            },
        );
        if let Err(error) = pushed {
            failure = Some(element_error.unwrap_or_else(|| match error {
                SplitError::TooLarge => too_large(format!(
                    "one declaration of the clang AST exceeds {} bytes",
                    crate::bindgen_objc_input::MAX_ELEMENT_BYTES
                )),
                SplitError::Malformed(message) => unreadable(message),
            }));
            break;
        }
    }
    if failure.is_some() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|error| {
        driver_error_of(
            DiagnosticKind::ExternalToolWaitFailed,
            format!("cannot wait for '{name}': {error}"),
        )
    })?;
    let errors = errors.join().unwrap_or_default();
    if let Some(failure) = failure {
        return Err(failure);
    }
    if !status.success() {
        return Err(driver_error_of(
            DiagnosticKind::ExternalToolFailed,
            format!(
                "'{name}' failed ({status}):\n{}\ncheck the --framework names and -F directories",
                String::from_utf8_lossy(&errors).trim()
            ),
        ));
    }
    splitter.finish().map_err(|error| match error {
        SplitError::Malformed(message) => unreadable(message),
        SplitError::TooLarge => too_large("clang AST output is too large".into()),
    })
}

/// `tsuzuri bindgen --objc --framework NAME... --api LIST -o DIR` (M07): reads the frameworks'
/// headers with Clang, writes one module per framework of the list's closure under
/// `arguments.output`, deletes stale generated `.tz` files there, and returns the `W2002` warnings
/// at their headers.
pub fn bindgen_objc(
    arguments: &crate::bindgen_objc::ObjcArguments,
) -> Result<Vec<HeaderWarning>, SourceError> {
    use crate::bindgen_objc::{ObjcGenError, ObjcHeaderInfo};
    let command_line = Path::new("<command line>");
    let at_command = |diagnostic| SourceError::new(command_line, diagnostic);
    let at_api = |diagnostic| SourceError::new(&arguments.api, diagnostic);
    if !cfg!(target_os = "macos") {
        return Err(at_command(apple_sdk_missing(" on a macOS host")));
    }
    // The output is a directory.
    if let Ok(metadata) = fs::symlink_metadata(&arguments.output)
        && !metadata.is_dir()
    {
        return Err(at_command(driver_error_of(
            DiagnosticKind::BindgenArgumentError,
            format!(
                "-o must name a directory for bindgen --objc; '{}' is a file",
                arguments.output.display()
            ),
        )));
    }
    let api_metadata = fs::metadata(&arguments.api)
        .map_err(|error| at_api(io_error("inspect api list", &arguments.api, error)))?;
    if !api_metadata.is_file() {
        return Err(at_api(driver_error_of(
            DiagnosticKind::InputNotRegularFile,
            "the API list must be a regular file",
        )));
    }
    let mut api_bytes = Vec::new();
    fs::File::open(&arguments.api)
        .and_then(|file| {
            file.take(MAX_AST_BYTES as u64 + 1)
                .read_to_end(&mut api_bytes)
        })
        .map_err(|error| at_api(io_error("read api list", &arguments.api, error)))?;
    if api_bytes.len() > MAX_AST_BYTES {
        return Err(at_api(driver_error_of(
            DiagnosticKind::InputTooLarge,
            format!("the API list exceeds {MAX_AST_BYTES} bytes"),
        )));
    }
    let api_text = String::from_utf8(api_bytes).map_err(|_| {
        at_api(driver_error_of(
            DiagnosticKind::InputNotUtf8,
            "the API list must be valid UTF-8",
        ))
    })?;
    let mut api_hash = Sha256::new();
    api_hash.update(api_text.as_bytes());
    let api_sha256 = api_hash.hex();
    let api_name = arguments
        .api
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();

    // The SDK, through xcrun (which reads SDKROOT itself).
    let sdk = query_xcrun_sdk(OsStr::new("xcrun"))
        .ok_or_else(|| at_command(apple_sdk_missing("; 'xcrun --show-sdk-path' found no SDK")))?;
    let sdk_build = run_tool(
        Command::new("xcrun").arg("--show-sdk-build-version"),
        SDK_HINT,
    )
    .map(|text| text.trim().to_owned())
    .unwrap_or_default();
    let canonical = fs::read(sdk.join("SDKSettings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|settings| {
            settings
                .get("CanonicalName")
                .and_then(|name| name.as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "macosx".to_owned());
    let sdk_text = if sdk_build.is_empty() {
        canonical
    } else {
        format!("{canonical} ({sdk_build})")
    };

    let min_version = match arguments.min_version {
        Some(version) => version,
        None => match env::var("MACOSX_DEPLOYMENT_TARGET") {
            Ok(text) if !text.is_empty() => crate::target::MacosVersion::parse(&text).ok_or_else(|| {
                at_command(driver_error_of(
                    DiagnosticKind::BindgenArgumentError,
                    format!("MACOSX_DEPLOYMENT_TARGET='{text}' must be a macOS version 12.0 or later; pass --min-version instead"),
                ))
            })?,
            _ => crate::target::MacosVersion::DEFAULT,
        },
    };
    let target = format!("arm64-apple-macosx{min_version}");

    let system_frameworks = sdk.join("System/Library/Frameworks");
    for name in &arguments.frameworks {
        let bundle = format!("{name}.framework");
        let found = std::iter::once(&system_frameworks)
            .chain(arguments.framework_dirs.iter())
            .any(|directory| directory.join(&bundle).join("Headers").is_dir());
        if !found {
            return Err(at_command(driver_error_of(
                DiagnosticKind::BindgenUnknownFramework,
                format!(
                    "framework '{name}' is not in the SDK's System/Library/Frameworks or a -F directory; check the name or add -F DIR"
                ),
            )));
        }
    }

    // The bundled launcher cannot use a sysroot, so without TSUZURI_CLANG the Clang of the SDK's
    // tools (Command Line Tools or Xcode) reads the headers.
    let clang = match env::var_os("TSUZURI_CLANG").filter(|value| !value.is_empty()) {
        Some(clang) => clang,
        None => run_tool(Command::new("xcrun").args(["--find", "clang"]), SDK_HINT)
            .map(|path| OsString::from(path.trim()))
            .map_err(|_| at_command(apple_sdk_missing("; 'xcrun --find clang' found no Clang")))?,
    };
    let version =
        run_tool(Command::new(&clang).arg("--version"), CLANG_HINT).map_err(at_command)?;
    let clang_version = version.lines().next().unwrap_or("").trim().to_owned();

    let scratch = env::temp_dir();
    let temporary = TemporaryDirectory::new(&scratch).map_err(at_command)?;
    let umbrella = temporary.path.join("bindgen.m");
    let imports: String = arguments
        .frameworks
        .iter()
        .map(|name| format!("#import <{name}/{name}.h>\n"))
        .collect();
    fs::write(&umbrella, imports)
        .map_err(|error| at_command(io_error("write umbrella", &umbrella, error)))?;
    let common = |command: &mut Command| {
        command
            .args(["-fobjc-arc", "-target", &target])
            .arg("-isysroot")
            .arg(&sdk);
        for directory in &arguments.framework_dirs {
            command.arg("-F").arg(directory);
        }
        command.arg("-D__SWIFT_ATTR_SUPPORTS_SENDABLE_DECLS=1");
    };
    let mut ast = Command::new(&clang);
    ast.args(["-x", "objective-c", "-fsyntax-only"]);
    common(&mut ast);
    ast.args(["-Xclang", "-ast-dump=json"]).arg(&umbrella);
    let mut builder = crate::bindgen_objc::ModelBuilder::new();
    let mut files = HeaderFiles::default();
    stream_ast(&mut ast, &mut builder, &mut files).map_err(at_command)?;
    let model = builder.finish();

    let plan = crate::bindgen_objc::plan(&model, &api_text).map_err(|error| match error {
        ObjcGenError::UnknownApi(message) => {
            at_api(driver_error_of(DiagnosticKind::BindgenUnknownApi, message))
        }
        ObjcGenError::ApiLimit(message) => {
            at_api(driver_error_of(DiagnosticKind::BindgenApiLimit, message))
        }
    })?;

    // Availability from one symbol graph per header directory of the closure (spec 2.2).
    let mut availability = BTreeMap::new();
    let mut seen_directories = BTreeSet::new();
    for (index, (directory, product)) in plan.directories(&model).into_iter().enumerate() {
        let real = crate::cache::real_path(Path::new(&directory))
            .unwrap_or_else(|_| PathBuf::from(&directory));
        if !seen_directories.insert(real.clone()) {
            continue;
        }
        let mut headers: Vec<PathBuf> = fs::read_dir(&real)
            .map_err(|error| at_command(io_error("read header directory", &real, error)))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension() == Some(OsStr::new("h")) && path.is_file())
            .collect();
        headers.sort_by(|a, b| {
            a.as_os_str()
                .as_encoded_bytes()
                .cmp(b.as_os_str().as_encoded_bytes())
        });
        if headers.is_empty() {
            continue;
        }
        let graph = temporary.path.join(format!("symbols-{index}.json"));
        let mut extract = Command::new(&clang);
        extract
            .arg("-extract-api")
            .arg(format!("--product-name={product}"))
            .args(["-x", "objective-c-header"]);
        common(&mut extract);
        extract.args(&headers).arg("-o").arg(&graph);
        run_tool(&mut extract, CLANG_HINT).map_err(at_command)?;
        let mut bytes = Vec::new();
        fs::File::open(&graph)
            .and_then(|file| file.take(MAX_AST_BYTES as u64 + 1).read_to_end(&mut bytes))
            .map_err(|error| at_command(io_error("read symbol graph", &graph, error)))?;
        if bytes.len() > MAX_AST_BYTES {
            return Err(at_command(driver_error_of(
                DiagnosticKind::ExternalToolOutputTooLarge,
                format!(
                    "the symbol graph of '{}' exceeds {MAX_AST_BYTES} bytes",
                    real.display()
                ),
            )));
        }
        let table =
            crate::bindgen_objc_input::symbol_graph_availability(&bytes).map_err(|message| {
                at_command(driver_error_of(
                    DiagnosticKind::BindgenUnreadableAst,
                    format!(
                        "clang produced an unreadable symbol graph ({message}); use LLVM/Clang 17+"
                    ),
                ))
            })?;
        availability.extend(table);
    }
    temporary.close().map_err(at_command)?;

    let generated = crate::bindgen_objc::render(
        &model,
        &plan,
        &availability,
        &ObjcHeaderInfo {
            sdk: &sdk_text,
            clang_version: &clang_version,
            target: &target,
            api_name: &api_name,
            api_sha256: &api_sha256,
            min_version: (
                u64::from(min_version.major),
                u64::from(min_version.minor),
                u64::from(min_version.patch),
            ),
        },
    );
    publish_winmd_directory(&arguments.output, &generated.files)
        .map_err(|diagnostic| SourceError::new(&arguments.output, diagnostic))?;

    let mut warnings = Vec::new();
    let mut texts: BTreeMap<String, std::rc::Rc<str>> = BTreeMap::new();
    use crate::bindgen_objc::SourceFiles;
    for skipped in generated.skipped {
        let path = skipped.position.file.to_string();
        let source = texts
            .entry(path.clone())
            .or_insert_with(|| {
                files
                    .read(&path)
                    .map(|bytes| std::rc::Rc::from(String::from_utf8_lossy(&bytes).as_ref()))
                    .unwrap_or_else(|| std::rc::Rc::from(""))
            })
            .clone();
        let span = if source.is_empty() {
            Span::default()
        } else {
            Span::new(
                skipped.position.offset,
                skipped.position.offset + skipped.position.length,
            )
        };
        let advice = if skipped.reason.contains("packed on the stack") {
            "wrap it in a C function with a supported signature"
        } else {
            "declare it by hand if you need it"
        };
        warnings.push(HeaderWarning {
            path: PathBuf::from(path),
            source,
            diagnostic: Diagnostic::of(
                DiagnosticKind::BindgenSkippedDeclaration,
                format!(
                    "skipped Objective-C declaration '{}': {}; {advice}",
                    skipped.name, skipped.reason
                ),
                span,
            ),
        });
    }
    Ok(warnings)
}
