//! The paths of the tools (G29 "パスの閉じ込め"): relative to the project root, never through a
//! symbolic link or out of the root, and never shown with the root's absolute path.

use std::path::{Path, PathBuf};

use super::backend::ToolError;

const MAX_PATH_CHARS: usize = 4096;

/// What a path must name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// A directory or a `.tz`, `.tt` or `.tc` file.
    Source,
    Directory,
}

/// The path that `arg` names under `root` (already canonical), not canonicalized.
pub fn resolve_path(root: &Path, arg: &str, wanted: Wanted) -> Result<PathBuf, ToolError> {
    let fail = |message: String| Err(ToolError(message));
    if arg.chars().count() > MAX_PATH_CHARS {
        return fail("path is too long".into());
    }
    let bytes = arg.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if arg.contains('\0') || arg.contains('\\') || arg.starts_with('/') || drive {
        return fail(format!(
            "path must be relative to the project root: '{arg}'"
        ));
    }
    let parts: Vec<&str> = arg
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if parts.contains(&"..") {
        return fail(format!("path must not contain '..': '{arg}'"));
    }
    let mut path = root.to_path_buf();
    for part in &parts {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Err(_) => return fail(format!("no such file or directory: '{arg}'")),
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return fail(format!("path goes through a symbolic link: '{arg}'"));
            }
            Ok(_) => {}
        }
    }
    let real = crate::cache::real_path(&path)
        .map_err(|_| ToolError(format!("no such file or directory: '{arg}'")))?;
    if !real.starts_with(root) {
        return fail(format!("path escapes the project root: '{arg}'"));
    }
    let source = path
        .extension()
        .is_some_and(|extension| matches!(extension.to_str(), Some("tz" | "tt" | "tc")))
        && path.is_file();
    match wanted {
        Wanted::Source if path.is_dir() || source => Ok(path),
        Wanted::Source => fail(format!(
            "path is neither a directory nor a .tz, .tt or .tc file: '{arg}'"
        )),
        Wanted::Directory if path.is_dir() => Ok(path),
        Wanted::Directory => fail(format!("path is not a directory: '{arg}'")),
    }
}

fn join_parts(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// `path` relative to `root` with `/` between the parts. A path under the build cache's package
/// store keeps `packages/...` so a user's home directory never appears; any other path outside
/// `root` uses `..` from their common parent (or just its last component if they share none).
pub fn relative_text(root: &Path, path: &Path) -> String {
    let real = crate::cache::real_path(path).unwrap_or_else(|_| path.to_path_buf());
    match real.strip_prefix(root).or_else(|_| path.strip_prefix(root)) {
        Ok(relative) if relative.as_os_str().is_empty() => ".".into(),
        Ok(relative) => join_parts(relative),
        Err(_) => {
            if let Some(store) = crate::cache::package_store() {
                let store_real = crate::cache::real_path(&store).unwrap_or_else(|_| store.clone());
                if let Ok(relative) = real
                    .strip_prefix(&store_real)
                    .or_else(|_| real.strip_prefix(&store))
                    .or_else(|_| path.strip_prefix(&store_real))
                    .or_else(|_| path.strip_prefix(&store))
                {
                    let tail = join_parts(relative);
                    return if tail.is_empty() {
                        "packages".into()
                    } else {
                        format!("packages/{tail}")
                    };
                }
            }
            let base: Vec<_> = root.components().collect();
            let target: Vec<_> = real.components().collect();
            let common = base
                .iter()
                .zip(&target)
                .take_while(|(left, right)| left == right)
                .count();
            if common == 0 {
                return target
                    .last()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .unwrap_or_else(|| ".".into());
            }
            let mut parts: Vec<String> = vec!["..".into(); base.len() - common];
            parts.extend(
                target[common..]
                    .iter()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned()),
            );
            parts.join("/")
        }
    }
}

fn is_start_boundary(prev: Option<char>) -> bool {
    prev.is_none_or(|ch| ch.is_whitespace() || matches!(ch, '(' | '\'' | '"' | '`'))
}

fn is_end_boundary(prev: Option<char>, next: Option<char>) -> bool {
    match next {
        None | Some('/') | Some('\\') | Some('\'') => true,
        Some(_) if prev == Some('\'') => false,
        Some(ch) => {
            ch.is_whitespace()
                || matches!(
                    ch,
                    '"' | '`' | ')' | ']' | '}' | ',' | ':' | ';' | '>' | '?'
                )
        }
    }
}

fn scrub_inner(message: &str, root: &Path, parents: bool) -> String {
    let mut candidates: Vec<(String, usize, bool)> = Vec::new();
    let root_text = root.to_string_lossy();
    if root_text.is_empty() {
        return message.to_owned();
    }
    candidates.push((root_text.into_owned(), 0, root.parent().is_none()));
    if parents {
        let mut depth = 0;
        let mut current = root.parent();
        while let Some(dir) = current {
            depth += 1;
            let text = dir.to_string_lossy();
            if !text.is_empty() {
                candidates.push((text.into_owned(), depth, dir.parent().is_none()));
            }
            current = dir.parent();
        }
    }
    let mut out = String::with_capacity(message.len());
    let mut index = 0;
    let mut prev = None;
    while index < message.len() {
        let rest = &message[index..];
        let mut matched = None;
        if is_start_boundary(prev) {
            for (dir, depth, is_fs_root) in &candidates {
                let Some(after) = rest.strip_prefix(dir.as_str()) else {
                    continue;
                };
                let next = after.chars().next();
                if *is_fs_root {
                    // Rewrite a filesystem root only for a quoted path like `'/geometry'`, never
                    // for prose such as `with '/' between its parts`.
                    if prev == Some('\'')
                        && next.is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '.')
                    {
                        matched = Some((dir.len(), *depth, true));
                        break;
                    }
                } else if is_end_boundary(prev, next) {
                    matched = Some((dir.len(), *depth, false));
                    break;
                }
            }
        }
        if let Some((len, depth, is_fs_root)) = matched {
            let after = &rest[len..];
            let next = after.chars().next();
            let consumed = if depth == 0 {
                if let Some(sep @ ('/' | '\\')) = next {
                    len + sep.len_utf8()
                } else {
                    out.push('.');
                    len
                }
            } else {
                for step in 0..depth {
                    if step > 0 {
                        out.push('/');
                    }
                    out.push_str("..");
                }
                if is_fs_root {
                    out.push('/');
                }
                len
            };
            prev = message[..index + consumed].chars().next_back();
            index += consumed;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            prev = Some(ch);
            index += ch.len_utf8();
        }
    }
    out
}

/// `message` without the root's absolute path at path boundaries: `{root}/` and `{root}\` go,
/// and the root alone becomes `.`.
pub fn scrub(message: &str, root: &Path) -> String {
    scrub_inner(message, root, false)
}

/// `scrub` for project-loading errors, also rewriting parent directories of `root` to `..` paths.
pub fn scrub_load(message: &str, root: &Path) -> String {
    scrub_inner(message, root, true)
}

/// Formats a `Project::load` or `fix::run` error for MCP tools, prefixing a root-relative
/// `path:line:column: ` when the diagnostic carries a source span.
pub(crate) fn load_error(root: &Path, error: &crate::driver::SourceError) -> ToolError {
    let message = scrub_load(&error.diagnostic.message, root);
    if error.diagnostic.span.end == 0 {
        return ToolError(message);
    }
    let shown = relative_text(root, &error.path);
    let (line, column) =
        crate::diagnostic::location(&error.located_text(), error.diagnostic.span.start);
    ToolError(format!("{shown}:{line}:{column}: {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "tsuzuri-mcp-path-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("Main.tz"), "0\n").unwrap();
        std::fs::write(root.join("notes.txt"), "x\n").unwrap();
        crate::cache::real_path(&root).unwrap()
    }

    #[test]
    fn resolve_path_table() {
        let root = root();
        let error = |arg: &str| resolve_path(&root, arg, Wanted::Source).unwrap_err().0;
        assert_eq!(resolve_path(&root, "", Wanted::Source).unwrap(), root);
        assert_eq!(resolve_path(&root, ".", Wanted::Source).unwrap(), root);
        assert_eq!(
            resolve_path(&root, "./src//", Wanted::Source).unwrap(),
            root.join("src")
        );
        assert_eq!(
            resolve_path(&root, "Main.tz", Wanted::Source).unwrap(),
            root.join("Main.tz")
        );
        assert_eq!(error(&"a".repeat(4097)), "path is too long");
        for arg in ["/x", "C:x", "a\\b", "a\0b"] {
            assert_eq!(
                error(arg),
                format!("path must be relative to the project root: '{arg}'"),
                "{arg:?}"
            );
        }
        for arg in ["../x", "a/../b", ".."] {
            assert_eq!(error(arg), format!("path must not contain '..': '{arg}'"));
        }
        assert_eq!(error("missing"), "no such file or directory: 'missing'");
        assert_eq!(
            error("notes.txt"),
            "path is neither a directory nor a .tz, .tt or .tc file: 'notes.txt'"
        );
        assert_eq!(
            resolve_path(&root, "Main.tz", Wanted::Directory)
                .unwrap_err()
                .0,
            "path is not a directory: 'Main.tz'"
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("src"), root.join("link")).unwrap();
            assert_eq!(
                error("link/x.tz"),
                "path goes through a symbolic link: 'link/x.tz'"
            );
            std::os::unix::fs::symlink(std::env::temp_dir(), root.join("out")).unwrap();
            assert_eq!(error("out"), "path goes through a symbolic link: 'out'");
        }
    }

    #[test]
    fn scrub_removes_the_root() {
        let root = Path::new("/r");
        assert_eq!(
            scrub("cannot inspect source '/r/Main.tz': no", root),
            "cannot inspect source 'Main.tz': no"
        );
        assert_eq!(scrub("in /r", root), "in .");
        assert_eq!(
            scrub("C:\\r\\x and /r\\y", Path::new("/r")),
            "C:\\r\\x and y"
        );
        assert_eq!(relative_text(root, Path::new("/r/a/b.tz")), "a/b.tz");
        assert_eq!(relative_text(root, Path::new("/r")), ".");
        assert_eq!(relative_text(root, Path::new("/elsewhere")), "../elsewhere");
        assert_eq!(scrub("'/r-lib'", root), "'/r-lib'");
        assert_eq!(scrub_load("'/r-lib'", root), "'../r-lib'");
        assert_eq!(scrub("x/r/Main.tz", root), "x/r/Main.tz");
        assert_eq!(scrub("https://h/r/doc", root), "https://h/r/doc");
        assert_eq!(scrub("'/r lib'", root), "'/r lib'");
        let app = Path::new("/work/app");
        assert_eq!(
            scrub_load(
                "cannot inspect dependency directory '/work/app-lib': no",
                app
            ),
            "cannot inspect dependency directory '../app-lib': no"
        );
        assert_eq!(
            scrub_load("with '/' between its parts", Path::new("/app")),
            "with '/' between its parts"
        );
        assert_eq!(
            scrub_load("cannot inspect '/geometry'", Path::new("/app")),
            "cannot inspect '../geometry'"
        );
        assert_eq!(
            relative_text(app, Path::new("/work/geometry/Tsuzuri.toml")),
            "../geometry/Tsuzuri.toml"
        );
        assert_eq!(scrub_load("'/work/app lib'", app), "'../app lib'");
    }
}
