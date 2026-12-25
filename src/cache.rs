use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::driver::TemporaryDirectory;
use serde_json::{Value, json};

const FORMAT: u64 = 1;
const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const MARKER: &[u8] = b"tsuzuri whole-build cache v1\n";
const RUNTIME_FORMAT: u64 = 2;
const UNIT_FORMAT: u64 = 1;
const TOOL_MEMO_FORMAT: u64 = 1;
const TOOL_MEMO_MAX_ENTRIES: usize = 256;
const TOOL_MEMO_MAX_BYTES: u64 = 16 * 1024 * 1024;
const INPUT_MEMO_FORMAT: u64 = 2;
const INPUT_MEMO_MAX_ENTRIES: usize = 512;
const INPUT_MEMO_MAX_BYTES: u64 = 32 * 1024 * 1024;
/// How long a unit object counts as used after a load (see `BuildCache::for_units`).
const UNIT_TOUCH_MS: u64 = 10 * 60 * 1000;
/// The shortest time between two cleanups of a build cache (PB51).
pub const EVICT_INTERVAL_MS: u64 = 10 * 60 * 1000;
/// The shortest time between two cleanups of the unit cache.
pub(crate) const UNIT_EVICT_INTERVAL_MS: u64 = EVICT_INTERVAL_MS;
/// A `.lock-<key>` regular file older than this is treated as left behind by an interrupted store (GA18).
const STALE_LOCK_MS: u64 = 10 * 60 * 1000;
/// The file whose time is that of the last cleanup of a cache (`BuildCache::evict_if_due`), and
/// whose body holds the next 2-hex-digit bucket cursor (PB51).
const EVICTED: &str = ".evicted";

pub(crate) const KEY_ENVIRONMENT: &[&str] = &[
    "TSUZURI_CLANG",
    "TSUZURI_LLD",
    "TSUZURI_WASM_LD",
    "TSUZURI_LLVM_LINK",
    "TSUZURI_DSYMUTIL",
    crate::driver::SYSROOT_VARIABLE,
    "PATH",
    "PATHEXT",
    "SDKROOT",
    "MACOSX_DEPLOYMENT_TARGET",
    "INCLUDE",
    "LIB",
    "LIBPATH",
    "CPATH",
    "C_INCLUDE_PATH",
    "CPLUS_INCLUDE_PATH",
    "LIBRARY_PATH",
    "SOURCE_DATE_EPOCH",
    "DEVELOPER_DIR",
    "TSUZURI_ZIG",
    "TSUZURI_LLVM_CLANG",
    crate::llvm::RANGE_FLAGS_VARIABLE,
    crate::llvm::DROP_PLAN_VARIABLE,
    crate::llvm::TAG_FACTS_VARIABLE,
    crate::llvm::SIMPLIFY_VARIABLE,
];

pub(crate) struct ToolIdentity {
    fields: Vec<(&'static str, Vec<u8>)>,
    bundle_root: Option<PathBuf>,
    bundled_resource_fingerprint: std::sync::OnceLock<Option<String>>,
}

/// The fingerprint of every resource of the distribution at `root`, read in full; `tool_identity` finds it
/// through `bundle_identity::resolve` instead, which remembers it between builds.
fn bundled_resource_fingerprint(root: &Path) -> Option<String> {
    let compiler = format!("bin/tsuzuri{}", std::env::consts::EXE_SUFFIX);
    Some(crate::bundle_identity::inventory(root, &compiler, &file_digest)?.fingerprint())
}

impl ToolIdentity {
    fn new(fields: Vec<(&'static str, Vec<u8>)>, bundle_root: Option<PathBuf>) -> Self {
        Self {
            fields,
            bundle_root,
            bundled_resource_fingerprint: std::sync::OnceLock::new(),
        }
    }

    /// An identity whose bundled-resource fingerprint is already known: `None` when a resource is unreadable
    /// or a symbolic link, which leaves the identity without a cache key.
    fn with_fingerprint(
        fields: Vec<(&'static str, Vec<u8>)>,
        bundle_root: PathBuf,
        fingerprint: Option<String>,
    ) -> Self {
        let identity = Self::new(fields, Some(bundle_root));
        let _ = identity.bundled_resource_fingerprint.set(fingerprint);
        identity
    }

    fn hash_into(&self, hash: &mut Sha256) -> bool {
        for (name, bytes) in &self.fields {
            if *name == "bundled-resources" {
                let Some(root) = self.bundle_root.as_deref() else {
                    return false;
                };
                let fingerprint = self
                    .bundled_resource_fingerprint
                    .get_or_init(|| bundled_resource_fingerprint(root));
                let Some(fingerprint) = fingerprint else {
                    return false;
                };
                hash.field(name, fingerprint.as_bytes());
            } else {
                hash.field(name, bytes);
            }
        }
        true
    }

    pub(crate) fn is_bundled_launcher(&self) -> bool {
        self.bundle_root.is_some()
    }

    pub(crate) fn matches_bundled_tool(&self, name: &str, expected: &str) -> bool {
        let suffix = std::env::consts::EXE_SUFFIX;
        let field = if name == format!("bin/tsuzuri-clang{suffix}") {
            "tool-binary"
        } else if name == format!("bin/clang{suffix}") {
            "bundled-clang-binary"
        } else if name == format!("zig/zig{suffix}") {
            "bundled-zig-binary"
        } else {
            return false;
        };
        self.fields.iter().any(|(key, bytes)| {
            *key == field
                && bytes
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
                    == expected
        })
    }

    pub(crate) fn matches_bundled_resources(&self, expected: &str) -> bool {
        let Some(root) = self.bundle_root.as_deref() else {
            return false;
        };
        if !self
            .fields
            .iter()
            .any(|(name, _)| *name == "bundled-resources")
        {
            return false;
        }
        self.bundled_resource_fingerprint
            .get_or_init(|| bundled_resource_fingerprint(root))
            .as_deref()
            == Some(expected)
    }
}

/// Whether `path` starts with a compiled native binary magic header (ELF, Mach-O, or PE/COFF).
/// Wrapper scripts (`#!`, `.cmd`, `.bat`, `.ps1`) return `false` and are never memoized, because
/// their output may depend on external files or environment state invisible to `stat` (PB18 D2).
fn is_native_binary_file(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() < 4 {
        return false;
    }
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    if file.read_exact(&mut magic).is_err() {
        return false;
    }
    &magic == b"\x7fELF"
        || &magic[..2] == b"MZ"
        || matches!(
            u32::from_be_bytes(magic),
            0xfeed_face | 0xfeed_facf | 0xcefa_edfe | 0xcffa_edfe | 0xcafe_babe | 0xbeba_feca
        )
}

fn metadata_newest_ns(metadata: &fs::Metadata) -> Option<u128> {
    let modified = metadata
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ctime_ns = u128::try_from(metadata.ctime())
            .ok()
            .and_then(|secs| {
                Some(
                    secs.saturating_mul(1_000_000_000)
                        .saturating_add(u128::try_from(metadata.ctime_nsec()).ok()?),
                )
            })
            .unwrap_or(0);
        Some(modified.max(ctime_ns))
    }
    #[cfg(not(unix))]
    {
        Some(modified)
    }
}

fn hash_file_metadata(
    hash: &mut Sha256,
    tag: &str,
    path: &Path,
    metadata: &fs::Metadata,
) -> Option<()> {
    let modified = metadata
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    hash.field(tag, path.as_os_str().as_encoded_bytes());
    hash.field("len", &metadata.len().to_le_bytes());
    hash.field("modified", &modified.to_le_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        hash.field("dev", &metadata.dev().to_le_bytes());
        hash.field("ino", &metadata.ino().to_le_bytes());
        hash.field("ctime", &metadata.ctime().to_le_bytes());
        hash.field("ctime-ns", &metadata.ctime_nsec().to_le_bytes());
    }
    #[cfg(not(unix))]
    {
        let created = metadata
            .created()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        hash.field("created", &created.to_le_bytes());
    }
    Some(())
}

/// Apple's xcrun shims live directly under `/usr/bin` on macOS (e.g. `/usr/bin/clang`,
/// `/usr/bin/dsymutil`). They are native Mach-O binaries that dispatch to the active developer
/// directory / toolchain, so their `stat` alone does not identify the underlying tool (GA17).
fn is_xcrun_shim_path(path: &Path) -> bool {
    path.parent() == Some(Path::new("/usr/bin")) && path.file_name().is_some()
}

fn is_xcrun_shim(path: &Path) -> bool {
    cfg!(target_os = "macos") && is_xcrun_shim_path(path)
}

/// Inputs that choose which tool an Apple xcrun shim dispatches to (GA17).
struct XcrunSelection {
    xcode_select_link: Option<PathBuf>,
    developer_dir: Option<std::ffi::OsString>,
    toolchains: Option<std::ffi::OsString>,
    sdkroot: Option<std::ffi::OsString>,
    toolchain_dirs: Vec<PathBuf>,
}

impl XcrunSelection {
    fn current() -> Self {
        let toolchains = std::env::var_os("TOOLCHAINS");
        let mut toolchain_dirs = Vec::new();
        if toolchains.is_some() {
            toolchain_dirs.push(PathBuf::from("/Library/Developer/Toolchains"));
            if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
                toolchain_dirs.push(PathBuf::from(home).join("Library/Developer/Toolchains"));
            }
        }
        Self {
            xcode_select_link: fs::read_link("/var/db/xcode_select_link").ok(),
            developer_dir: std::env::var_os("DEVELOPER_DIR"),
            toolchains,
            sdkroot: std::env::var_os("SDKROOT"),
            toolchain_dirs,
        }
    }
}

fn trim_trailing_newlines(mut bytes: &[u8]) -> &[u8] {
    while let Some(&last) = bytes.last() {
        if last == b'\n' || last == b'\r' {
            bytes = &bytes[..bytes.len() - 1];
        } else {
            break;
        }
    }
    bytes
}

fn path_from_bytes(bytes: &[u8]) -> Option<PathBuf> {
    if bytes.is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(bytes).ok().map(PathBuf::from)
    }
}

fn xcrun_find(shim_real: &Path, invoked: &Path) -> Option<PathBuf> {
    let tool_name = invoked.file_name().or_else(|| shim_real.file_name())?;
    let xcrun = shim_real
        .parent()
        .map(|dir| dir.join("xcrun"))
        .unwrap_or_else(|| PathBuf::from("/usr/bin/xcrun"));
    let output = std::process::Command::new(&xcrun)
        .arg("--find")
        .arg(tool_name)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let target = path_from_bytes(trim_trailing_newlines(&output.stdout))?;
    if real_path(&target).ok().as_deref() == Some(shim_real) {
        return None;
    }
    Some(target)
}

/// Stat signature of the real tool that an xcrun shim resolves to (both symlink and resolved target
/// when symlinked), and whether any stat'd path is within `RACY_NS`.
fn xcrun_target_signature(target: &Path) -> Option<(String, bool)> {
    let link_meta = fs::symlink_metadata(target).ok()?;
    let is_symlink = link_meta.file_type().is_symlink();
    if !is_symlink && !link_meta.is_file() {
        return None;
    }
    let now_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let mut newest = metadata_newest_ns(&link_meta)?;
    let mut hash = Sha256::new();
    hash.field("xcrun-target-symlink", &[u8::from(is_symlink)]);
    hash_file_metadata(&mut hash, "xcrun-target", target, &link_meta)?;
    if is_symlink {
        let real = real_path(target).ok()?;
        let real_meta = fs::metadata(&real).ok()?;
        if !real_meta.is_file() {
            return None;
        }
        hash_file_metadata(&mut hash, "xcrun-target-real", &real, &real_meta)?;
        newest = newest.max(metadata_newest_ns(&real_meta)?);
    }
    let racy = now_ns < newest.saturating_add(crate::bundle_identity::RACY_NS);
    Some((hash.hex(), racy))
}

/// Stat-based identity signature of `(invoked, real)` and whether any stat'd path is within `RACY_NS`.
fn tool_memo_signature(
    kind: &str,
    invoked: &Path,
    real: &Path,
    cpu_native: bool,
) -> Option<(String, bool)> {
    let xcrun = (kind == "tool" && is_xcrun_shim(real)).then(XcrunSelection::current);
    tool_memo_signature_with_xcrun(kind, invoked, real, cpu_native, xcrun.as_ref())
}

fn tool_memo_signature_with_xcrun(
    kind: &str,
    invoked: &Path,
    real: &Path,
    cpu_native: bool,
    xcrun: Option<&XcrunSelection>,
) -> Option<(String, bool)> {
    let inv_meta = fs::symlink_metadata(invoked).ok()?;
    let real_meta = fs::metadata(real).ok()?;
    let now_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let mut newest = metadata_newest_ns(&inv_meta)?.max(metadata_newest_ns(&real_meta)?);
    let mut hash = Sha256::new();
    hash.field("format", &TOOL_MEMO_FORMAT.to_le_bytes());
    hash.field("kind", kind.as_bytes());
    hash.field("cpu-native", &[u8::from(cpu_native)]);
    hash_file_metadata(&mut hash, "invoked", invoked, &inv_meta)?;
    hash_file_metadata(&mut hash, "real", real, &real_meta)?;
    if let Some(selection) = xcrun {
        match &selection.xcode_select_link {
            Some(target) => {
                hash.field("xcrun-select-link", &[1]);
                hash.field("xcrun-select-target", target.as_os_str().as_encoded_bytes());
            }
            None => hash.field("xcrun-select-link", &[0]),
        }
        for (name, value) in [
            ("DEVELOPER_DIR", selection.developer_dir.as_deref()),
            ("TOOLCHAINS", selection.toolchains.as_deref()),
            ("SDKROOT", selection.sdkroot.as_deref()),
        ] {
            match value {
                Some(bytes) => {
                    hash.field("xcrun-env-set", name.as_bytes());
                    hash.field(name, bytes.as_encoded_bytes());
                }
                None => hash.field("xcrun-env-unset", name.as_bytes()),
            }
        }
        if selection.toolchains.is_some() {
            for dir in &selection.toolchain_dirs {
                if let Ok(link_meta) = fs::symlink_metadata(dir) {
                    hash.field("xcrun-toolchain-dir-present", &[1]);
                    hash_file_metadata(&mut hash, "xcrun-toolchain-dir-link", dir, &link_meta)?;
                    newest = newest.max(metadata_newest_ns(&link_meta)?);
                    if link_meta.file_type().is_symlink() {
                        if let Ok(real_dir) = real_path(dir)
                            && let Ok(real_dir_meta) = fs::metadata(&real_dir)
                        {
                            hash.field("xcrun-toolchain-dir-real-present", &[1]);
                            hash_file_metadata(
                                &mut hash,
                                "xcrun-toolchain-dir-real",
                                &real_dir,
                                &real_dir_meta,
                            )?;
                            newest = newest.max(metadata_newest_ns(&real_dir_meta)?);
                        } else {
                            hash.field("xcrun-toolchain-dir-real-present", &[0]);
                            hash.field(
                                "xcrun-toolchain-dir-missing-target",
                                dir.as_os_str().as_encoded_bytes(),
                            );
                        }
                    }
                } else {
                    hash.field("xcrun-toolchain-dir-present", &[0]);
                    hash.field(
                        "xcrun-toolchain-dir-absent",
                        dir.as_os_str().as_encoded_bytes(),
                    );
                }
            }
        }
    }
    let racy = now_ns < newest.saturating_add(crate::bundle_identity::RACY_NS);
    Some((hash.hex(), racy))
}

fn open_cache_subdir(sub: &str) -> Option<PathBuf> {
    let root = default_root()?;
    BuildCache::open(&root).ok()?;
    let dir = root.join(sub);
    fs::create_dir_all(&dir).ok()?;
    if fs::symlink_metadata(&dir).ok()?.is_symlink() {
        return None;
    }
    Some(dir)
}

fn evict_memo_dir(dir: &Path, max_entries: usize, max_bytes: u64) {
    let marker = dir.join(EVICTED);
    let due = fs::metadata(&marker)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_none_or(|age| age.as_millis() >= u128::from(UNIT_EVICT_INTERVAL_MS));
    if !due {
        return;
    }
    let _ = fs::write(&marker, b"");
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64);
        total_bytes = total_bytes.saturating_add(meta.len());
        files.push((modified, path, meta.len()));
    }
    if files.len() <= max_entries && total_bytes <= max_bytes {
        return;
    }
    files.sort_by_key(|(modified, _, _)| *modified);
    let mut remaining = files.len();
    for (_, path, len) in files {
        if remaining <= max_entries && total_bytes <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            remaining = remaining.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(len);
        }
    }
}

fn write_memo_atomic(dir: &Path, name: &str, bytes: &[u8]) {
    let Ok(temp) = stage(dir) else {
        return;
    };
    let staged = temp.path.join("memo.json");
    if fs::write(&staged, bytes).is_ok() {
        let _ = fs::rename(&staged, dir.join(name));
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let hi = (bytes[index] as char).to_digit(16)?;
        let lo = (bytes[index + 1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
        index += 2;
    }
    Some(out)
}

pub(crate) fn tool_identity(
    variable: &str,
    fallback: &str,
    cpu: crate::driver::Cpu,
) -> io::Result<ToolIdentity> {
    let tool = crate::driver::resolve_tool(variable, fallback).1;
    let cpu_native = variable == "TSUZURI_CLANG" && cpu == crate::driver::Cpu::Native;
    tool_identity_with_path(&tool, cpu_native)
}

pub(crate) fn tool_identity_of(tool: &std::ffi::OsStr) -> io::Result<ToolIdentity> {
    tool_identity_with_path(tool, false)
}

fn tool_identity_with_path(tool: &std::ffi::OsStr, cpu_native: bool) -> io::Result<ToolIdentity> {
    let invoked = invoked_path(tool)?;
    let path = real_path(&invoked)?;
    let launcher = path
        .file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("tsuzuri-clang"));
    // An override points the launcher at tools outside the distribution, which a remembered identity cannot see.
    let overridden = std::env::var_os("TSUZURI_LLVM_CLANG").is_some()
        || std::env::var_os("TSUZURI_ZIG").is_some();
    if !launcher
        && is_native_binary_file(&invoked)
        && is_native_binary_file(&path)
        && let Some(tools_dir) = open_cache_subdir("tools")
        && let Some((sig, racy)) = tool_memo_signature("tool", &invoked, &path, cpu_native)
    {
        let xcrun_shim = is_xcrun_shim(&path);
        let memo_name = format!("t-{sig}.json");
        if let Ok(raw) = read_regular(&tools_dir.join(&memo_name), 4 * 1024 * 1024)
            && let Ok(parsed) = serde_json::from_slice::<Value>(&raw)
            && parsed["format"].as_u64() == Some(TOOL_MEMO_FORMAT)
            && let (Some(p_hex), Some(b_hex), Some(out_hex), Some(err_hex), Some(sum)) = (
                parsed["tool_path"].as_str(),
                parsed["tool_binary"].as_str(),
                parsed["version_stdout"].as_str(),
                parsed["version_stderr"].as_str(),
                parsed["checksum"].as_str(),
            )
        {
            let features_hex = parsed["cpu_features"].as_str().unwrap_or("");
            let diag_hex = parsed["cpu_diagnostics"].as_str().unwrap_or("");
            let xcrun_fields = if xcrun_shim {
                match (
                    parsed["xcrun_target_path"]
                        .as_str()
                        .filter(|value| !value.is_empty()),
                    parsed["xcrun_target_sig"]
                        .as_str()
                        .filter(|value| !value.is_empty()),
                ) {
                    (Some(target_path), Some(target_sig)) => Some((target_path, target_sig)),
                    _ => None,
                }
            } else {
                Some(("", ""))
            };
            if let Some((xtp_hex, xts_hex)) = xcrun_fields {
                let mut verify = Sha256::new();
                verify.field("p", p_hex.as_bytes());
                verify.field("b", b_hex.as_bytes());
                verify.field("o", out_hex.as_bytes());
                verify.field("e", err_hex.as_bytes());
                verify.field("cf", features_hex.as_bytes());
                verify.field("cd", diag_hex.as_bytes());
                if xcrun_shim {
                    verify.field("xtp", xtp_hex.as_bytes());
                    verify.field("xts", xts_hex.as_bytes());
                }
                if verify.hex() == sum
                    && (!xcrun_shim
                        || hex_decode(xtp_hex)
                            .and_then(|bytes| path_from_bytes(&bytes))
                            .and_then(|target| xcrun_target_signature(&target))
                            .is_some_and(|(current_sig, _)| current_sig == xts_hex))
                    && let (Some(p), Some(b), Some(o), Some(e)) = (
                        hex_decode(p_hex),
                        hex_decode(b_hex),
                        hex_decode(out_hex),
                        hex_decode(err_hex),
                    )
                {
                    let mut fields = vec![
                        ("tool-path", p),
                        ("tool-binary", b),
                        ("tool-version-stdout", o),
                        ("tool-version-stderr", e),
                    ];
                    let valid = if cpu_native {
                        if let (Some(cf), Some(cd)) =
                            (hex_decode(features_hex), hex_decode(diag_hex))
                        {
                            fields.push(("native-cpu-features", cf));
                            fields.push(("native-cpu-diagnostics", cd));
                            true
                        } else {
                            false
                        }
                    } else {
                        true
                    };
                    if valid {
                        return Ok(ToolIdentity::new(fields, None));
                    }
                }
            }
        }
        let mut identity = read_identity(&invoked, &path, false)?;
        if cpu_native {
            query_native_cpu(&invoked, &mut identity)?;
        }
        let xcrun_resolved = if xcrun_shim && !racy {
            xcrun_find(&path, &invoked)
                .filter(|target| is_native_binary_file(target))
                .and_then(|target| {
                    let (target_sig, target_racy) = xcrun_target_signature(&target)?;
                    (!target_racy).then_some((
                        hex_encode(target.as_os_str().as_encoded_bytes()),
                        target_sig,
                    ))
                })
        } else {
            None
        };
        if !racy && (!xcrun_shim || xcrun_resolved.is_some()) {
            let get = |key: &str| {
                identity
                    .fields
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map_or_else(String::new, |(_, v)| hex_encode(v))
            };
            let (p_hex, b_hex, out_hex, err_hex, cf_hex, cd_hex) = (
                get("tool-path"),
                get("tool-binary"),
                get("tool-version-stdout"),
                get("tool-version-stderr"),
                get("native-cpu-features"),
                get("native-cpu-diagnostics"),
            );
            let mut sum = Sha256::new();
            sum.field("p", p_hex.as_bytes());
            sum.field("b", b_hex.as_bytes());
            sum.field("o", out_hex.as_bytes());
            sum.field("e", err_hex.as_bytes());
            sum.field("cf", cf_hex.as_bytes());
            sum.field("cd", cd_hex.as_bytes());
            let record = if let Some((xtp_hex, xts_hex)) = xcrun_resolved {
                sum.field("xtp", xtp_hex.as_bytes());
                sum.field("xts", xts_hex.as_bytes());
                json!({
                    "format": TOOL_MEMO_FORMAT,
                    "tool_path": p_hex,
                    "tool_binary": b_hex,
                    "version_stdout": out_hex,
                    "version_stderr": err_hex,
                    "cpu_features": cf_hex,
                    "cpu_diagnostics": cd_hex,
                    "xcrun_target_path": xtp_hex,
                    "xcrun_target_sig": xts_hex,
                    "checksum": sum.hex(),
                })
            } else {
                json!({
                    "format": TOOL_MEMO_FORMAT,
                    "tool_path": p_hex,
                    "tool_binary": b_hex,
                    "version_stdout": out_hex,
                    "version_stderr": err_hex,
                    "cpu_features": cf_hex,
                    "cpu_diagnostics": cd_hex,
                    "checksum": sum.hex(),
                })
            };
            if let Ok(bytes) = serde_json::to_vec(&record) {
                write_memo_atomic(&tools_dir, &memo_name, &bytes);
                evict_tools_dir(&tools_dir);
            }
        }
        return Ok(identity);
    }
    let mut identity = if launcher && !overridden {
        bundled_identity(&path)?
    } else {
        read_identity(&invoked, &path, launcher)?
    };
    if cpu_native {
        query_native_cpu(&invoked, &mut identity)?;
    }
    Ok(identity)
}

fn evict_tools_dir(dir: &Path) {
    evict_memo_dir(dir, TOOL_MEMO_MAX_ENTRIES, TOOL_MEMO_MAX_BYTES);
}

fn query_native_cpu(invoked: &Path, identity: &mut ToolIdentity) -> io::Result<()> {
    let output = std::process::Command::new(invoked)
        .args(["-dM", "-E", "-x", "c", "-"])
        .arg(if matches!(std::env::consts::ARCH, "arm" | "aarch64") {
            "-mcpu=native"
        } else {
            "-march=native"
        })
        .stdin(std::process::Stdio::null())
        .output()?;
    if !output.status.success() {
        return Err(invalid("native CPU feature query failed"));
    }
    identity.fields.push(("native-cpu-features", output.stdout));
    identity
        .fields
        .push(("native-cpu-diagnostics", output.stderr));
    Ok(())
}

/// What `--version` of the tool printed: standard output, then standard error.
fn version_of(path: &Path) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let output = std::process::Command::new(path).arg("--version").output()?;
    if output.status.success() {
        return Ok((output.stdout, output.stderr));
    }
    if path
        .file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("lld"))
    {
        let fallback = std::process::Command::new(path)
            .args(["-flavor", "darwin", "--version"])
            .output()?;
        if fallback.status.success() {
            return Ok((fallback.stdout, fallback.stderr));
        }
    }
    Err(invalid("tool version query failed"))
}

/// The identity of a tool that is read in full on every call, with the Clang and Zig that a bundled
/// launcher names (the overrides included) when `bundled` is set. `invoked` runs it, `path` is the file behind it.
fn read_identity(invoked: &Path, path: &Path, bundled: bool) -> io::Result<ToolIdentity> {
    let (stdout, stderr) = version_of(invoked)?;
    let mut fields = vec![
        ("tool-path", path.as_os_str().as_encoded_bytes().to_vec()),
        ("tool-binary", file_digest(path)?.to_vec()),
        ("tool-version-stdout", stdout),
        ("tool-version-stderr", stderr),
    ];
    let mut bundle_root = None;
    // The launcher alone does not identify the Clang or C SDK bundled beside it.
    if bundled {
        let root = path
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| invalid("invalid bundled compiler path"))?;
        bundle_root = Some(root.to_path_buf());
        fields.push(("bundled-resources", Vec::new()));
        let clang = std::env::var_os("TSUZURI_LLVM_CLANG").unwrap_or_else(|| {
            root.join("bin")
                .join(format!("clang{}", std::env::consts::EXE_SUFFIX))
                .into()
        });
        fields.push((
            "bundled-clang-binary",
            file_digest(&executable_path(&clang)?)?.to_vec(),
        ));
        let zig_override = std::env::var_os("TSUZURI_ZIG");
        let zig = zig_override.clone().map(PathBuf::from).unwrap_or_else(|| {
            root.join("zig")
                .join(format!("zig{}", std::env::consts::EXE_SUFFIX))
        });
        if zig_override.is_some() || zig.is_file() {
            fields.push((
                "bundled-zig-binary",
                file_digest(&executable_path(zig.as_os_str())?)?.to_vec(),
            ));
        }
    }
    Ok(ToolIdentity::new(fields, bundle_root))
}

/// The identity of the launcher `<root>/bin/tsuzuri-clang` with the Clang and Zig of its distribution, with the
/// same fields as `read_identity`. The fingerprint of the distribution's files, the tool digests and the
/// launcher's `--version` come from `bundle_identity::resolve`, which hashes the distribution once and
/// remembers the result in the cache directory, so that a build does not read 760 MB again.
fn bundled_identity(path: &Path) -> io::Result<ToolIdentity> {
    let root = path
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| invalid("invalid bundled compiler path"))?;
    let suffix = std::env::consts::EXE_SUFFIX;
    let clang = root.join("bin").join(format!("clang{suffix}"));
    let zig = root.join("zig").join(format!("zig{suffix}"));
    let compiler = format!("bin/tsuzuri{suffix}");
    let request = crate::bundle_identity::Request {
        root,
        launcher: path,
        clang: &clang,
        zig: zig.is_file().then_some(zig.as_path()),
        compiler: &compiler,
    };
    // Opening the root first marks it as a cache: a nonempty directory without the marker is refused later.
    let memo = default_root()
        .filter(|root| BuildCache::open(root).is_ok())
        .map(|root| root.join("bundle"));
    let resolved = crate::bundle_identity::resolve(
        &request,
        memo.as_deref(),
        &crate::bundle_identity::Clock::system(),
        &file_digest,
        &|| version_of(path),
    )?;
    let mut fields = vec![
        ("tool-path", path.as_os_str().as_encoded_bytes().to_vec()),
        ("tool-binary", resolved.launcher.to_vec()),
        ("tool-version-stdout", resolved.version.0),
        ("tool-version-stderr", resolved.version.1),
        ("bundled-resources", Vec::new()),
        ("bundled-clang-binary", resolved.clang.to_vec()),
    ];
    if let Some(zig) = resolved.zig {
        fields.push(("bundled-zig-binary", zig.to_vec()));
    }
    Ok(ToolIdentity::with_fingerprint(
        fields,
        root.to_path_buf(),
        resolved.fingerprint,
    ))
}

/// The external LLD binary that `tsuzuri-clang` selects when `TSUZURI_LLD` or `TSUZURI_WASM_LD`
/// overrides the distribution's bundled `bin/wasm-ld` (GA16, PB13).
fn bundled_lld_override_with(
    mut read_env: impl FnMut(&str) -> Option<std::ffi::OsString>,
) -> Option<std::ffi::OsString> {
    read_env("TSUZURI_LLD")
        .filter(|value| !value.is_empty())
        .or_else(|| read_env("TSUZURI_WASM_LD").filter(|value| !value.is_empty()))
}

fn read_key_env(variable: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(variable)
}

fn hash_key_environment_with(
    hash: &mut Sha256,
    mut read_env: impl FnMut(&str) -> Option<std::ffi::OsString>,
) {
    for &variable in KEY_ENVIRONMENT {
        let value = read_env(variable);
        hash.field(
            variable,
            value.as_ref().map_or(&[], |value| value.as_encoded_bytes()),
        );
    }
    // `TOOLCHAINS` chooses the Xcode toolchain behind macOS xcrun shims (GA17 D1). Unset and empty
    // add nothing so existing cache keys on every OS stay identical.
    if let Some(toolchains) = read_env("TOOLCHAINS").filter(|value| !value.is_empty()) {
        hash.field("TOOLCHAINS", toolchains.as_encoded_bytes());
    }
}

pub(crate) fn runtime_key(
    unit: &str,
    source: &[u8],
    args: &[std::ffi::OsString],
    clang: &ToolIdentity,
) -> Option<String> {
    runtime_key_with_env(unit, source, args, clang, read_key_env)
}

fn runtime_key_with_env(
    unit: &str,
    source: &[u8],
    args: &[std::ffi::OsString],
    clang: &ToolIdentity,
    var_os: impl FnMut(&str) -> Option<std::ffi::OsString>,
) -> Option<String> {
    let mut hash = Sha256::new();
    hash.field("format", &RUNTIME_FORMAT.to_le_bytes());
    hash.field("kind", b"runtime-object");
    hash.field("unit", unit.as_bytes());
    hash.field("host-os", std::env::consts::OS.as_bytes());
    hash.field("host-arch", std::env::consts::ARCH.as_bytes());
    hash.field("source", source);
    for arg in args {
        hash.field("arg", arg.as_encoded_bytes());
    }
    hash_key_environment_with(&mut hash, var_os);
    if !clang.hash_into(&mut hash) {
        return None;
    }
    Some(hash.hex())
}

/// What the object of every codegen unit of a build has in common (PB07): the Clang that compiles the units, the
/// arguments of that compile, and the environment that Clang reads. The compiler itself is not part of it: an
/// object is what that Clang makes of the text of the unit with those arguments.
///
/// When `profile` is `Some((tag, bytes))` (PR19 `--lto thin` + PGO), any volatile `-fprofile-use=<staged>`
/// temporary path argument is replaced in the hash by `(tag, bytes)` (the indexed profile's SHA-256) so
/// distinct builds using the same profile share cached bitcode units while different profiles stay isolated.
pub(crate) fn unit_key_prefix(
    args: &[std::ffi::OsString],
    clang: &ToolIdentity,
    profile: Option<(&str, &[u8])>,
) -> Option<[u8; 32]> {
    unit_key_prefix_with_env(args, clang, profile, read_key_env)
}

fn unit_key_prefix_with_env(
    args: &[std::ffi::OsString],
    clang: &ToolIdentity,
    profile: Option<(&str, &[u8])>,
    var_os: impl FnMut(&str) -> Option<std::ffi::OsString>,
) -> Option<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.field("format", &UNIT_FORMAT.to_le_bytes());
    hash.field("kind", b"codegen-unit");
    hash.field("host-os", std::env::consts::OS.as_bytes());
    hash.field("host-arch", std::env::consts::ARCH.as_bytes());
    for arg in args {
        if profile.is_some() && arg.as_encoded_bytes().starts_with(b"-fprofile-use=") {
            continue;
        }
        hash.field("arg", arg.as_encoded_bytes());
    }
    if let Some((tag, bytes)) = profile {
        hash.field(tag, bytes);
    }
    hash_key_environment_with(&mut hash, var_os);
    if !clang.hash_into(&mut hash) {
        return None;
    }
    Some(hash.finalize())
}

/// Prefix for in-process `--backend fast` codegen unit objects (PB09): keyed by the compiler binary
/// itself and target settings rather than Clang, in a key space disjoint from `unit_key_prefix`.
pub(crate) fn fast_unit_key_prefix(
    platform: crate::target::Platform,
    wasm_multivalue: Option<bool>,
) -> Option<[u8; 32]> {
    let digest = compiler_digest().ok()?;
    let mut hash = Sha256::new();
    hash.field("format", &UNIT_FORMAT.to_le_bytes());
    hash.field("kind", b"codegen-unit-fast");
    hash.field("compiler-version", env!("CARGO_PKG_VERSION").as_bytes());
    hash.field("compiler-binary", &digest);
    hash.field("host-os", std::env::consts::OS.as_bytes());
    hash.field("host-arch", std::env::consts::ARCH.as_bytes());
    hash.field("platform", format!("{platform:?}").as_bytes());
    match wasm_multivalue {
        None => hash.field("mode", b"native"),
        Some(mv) => hash.field("mode", if mv { b"wasm32-mv" } else { b"wasm32-ptr" }),
    }
    for variable in [
        crate::llvm::RANGE_FLAGS_VARIABLE,
        crate::llvm::DROP_PLAN_VARIABLE,
        crate::llvm::TAG_FACTS_VARIABLE,
        crate::llvm::SIMPLIFY_VARIABLE,
    ] {
        let value = std::env::var_os(variable);
        hash.field(
            variable,
            value.as_ref().map_or(&[], |value| value.as_encoded_bytes()),
        );
    }
    Some(hash.finalize())
}

/// Whole-build cache key for `tsuzuri test` / `tsuzuri bench` runner executables and `.wasm` modules (PB12 Phase 2a).
#[allow(clippy::too_many_arguments)]
pub(crate) fn runner_build_key(
    action: &str,
    ir: &str,
    options_summary: &str,
    links: &crate::driver::LinkInputs,
    clang: &ToolIdentity,
    wasm_ld: Option<&ToolIdentity>,
) -> Option<String> {
    runner_build_key_with_env(
        action,
        ir,
        options_summary,
        links,
        clang,
        wasm_ld,
        read_key_env,
    )
}

#[allow(clippy::too_many_arguments)]
fn runner_build_key_with_env(
    action: &str,
    ir: &str,
    options_summary: &str,
    links: &crate::driver::LinkInputs,
    clang: &ToolIdentity,
    wasm_ld: Option<&ToolIdentity>,
    mut var_os: impl FnMut(&str) -> Option<std::ffi::OsString>,
) -> Option<String> {
    let digest = compiler_digest().ok()?;
    let mut hash = Sha256::new();
    hash.field("format", &FORMAT.to_le_bytes());
    hash.field("kind", b"test-bench-runner");
    hash.field("compiler-version", env!("CARGO_PKG_VERSION").as_bytes());
    hash.field("compiler-binary", &digest);
    hash.field("host-os", std::env::consts::OS.as_bytes());
    hash.field("host-arch", std::env::consts::ARCH.as_bytes());
    hash.field("action", action.as_bytes());
    hash.field("options", options_summary.as_bytes());
    hash.field("ir", ir.as_bytes());
    for link_path in &links.paths {
        hash.field("link-path", link_path.as_os_str().as_encoded_bytes());
        hash.field("link-digest", &file_digest(link_path).ok()?);
    }
    hash_key_environment_with(&mut hash, &mut var_os);
    if let Some(linker) = std::env::var_os(crate::driver::LINKER_VARIABLE)
        .filter(|value| !value.is_empty() && value != "default")
    {
        hash.field("linker", linker.as_encoded_bytes());
    }
    if let Some(units) = std::env::var_os(crate::driver::CODEGEN_UNITS_VARIABLE)
        .filter(|value| !value.is_empty() && value != "single")
    {
        hash.field("codegen-units", units.as_encoded_bytes());
    }
    if !clang.hash_into(&mut hash) {
        return None;
    }
    if let Some(wld) = wasm_ld {
        if !wld.hash_into(&mut hash) {
            return None;
        }
    } else if clang.is_bundled_launcher()
        && let Some(lld) = bundled_lld_override_with(&mut var_os)
    {
        let lld_identity = tool_identity_of(&lld).ok()?;
        if !lld_identity.hash_into(&mut hash) {
            return None;
        }
    }
    Some(hash.hex())
}
pub(crate) fn unit_key(prefix: &[u8; 32], text: &str, reachability: &[(String, u8)]) -> String {
    let mut hash = Sha256::new();
    hash.update(prefix);
    hash.update(text.as_bytes());
    if !reachability.is_empty() {
        hash.field("pr36-reachability", &[]);
        for (symbol, flags) in reachability {
            hash.field(symbol, &[*flags]);
        }
    }
    hash.hex()
}

pub(crate) struct CachedFile {
    pub bytes: Vec<u8>,
    pub mode: u32,
}

pub(crate) struct CachedArtifact {
    pub files: BTreeMap<String, CachedFile>,
    pub messages: Vec<String>,
}

pub(crate) struct BuildCache {
    root: PathBuf,
    max_bytes: u64,
    max_age_ms: u64,
    /// Target number of entries a cleanup stats per turn, and the maximum number it removes.
    scan_entries: usize,
    remove_entries: usize,
    /// A load writes the last use of an entry again only when the one that is written is older than this.
    touch_ms: u64,
    /// Entry files whose stat sizes contribute to the cache byte total during cleanup (PB51 D2).
    size_files: &'static [&'static str],
    /// Whether due cleanups also prune `<root>/thinlto/` (PB51 Phase 1 §7).
    prune_thinlto: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EvictSummary {
    #[cfg_attr(not(test), allow(dead_code))]
    stat_entries: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    removed: usize,
    next_start: u8,
}

struct CacheLock(PathBuf);

impl Drop for CacheLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn stage(root: &Path) -> io::Result<TemporaryDirectory> {
    TemporaryDirectory::new(root).map_err(|error| io::Error::other(error.into_data().message))
}

fn key_name(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn read_regular(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.is_symlink() || metadata.len() > limit {
        return Err(invalid("invalid cache file type or size"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("cache file exceeds its size limit"));
    }
    Ok(bytes)
}

/// The files that [`BuildCache::store_files`] writes, read from `paths` (name to source file).
pub(crate) fn read_files(
    paths: &BTreeMap<String, PathBuf>,
) -> io::Result<BTreeMap<String, CachedFile>> {
    let mut remaining = MAX_ENTRY_BYTES;
    let mut files = BTreeMap::new();
    for (name, source) in paths {
        let bytes = read_regular(source, remaining)?;
        remaining -= bytes.len() as u64;
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(source)?.permissions().mode() & 0o777
        };
        #[cfg(not(unix))]
        let mode = 0;
        files.insert(name.clone(), CachedFile { bytes, mode });
    }
    Ok(files)
}

pub(crate) fn default_root() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("TSUZURI_CACHE_DIR") {
        return (!root.is_empty()).then(|| PathBuf::from(root));
    }
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(|root| PathBuf::from(root).join("Tsuzuri/Cache/build-cache"))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|root| PathBuf::from(root).join("Library/Caches/tsuzuri/build-cache"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|root| PathBuf::from(root).join(".cache")))
            .map(|root| root.join("tsuzuri/build-cache"))
    }
}

/// The package store under the cache root, where `tsuzuri fetch` keeps each
/// downloaded git package as `git/<content sha256>/`. Eviction never touches it.
pub(crate) fn package_store() -> Option<PathBuf> {
    default_root().map(|root| root.join("packages"))
}

/// Opens the package store under the cache `root` for the packages of `kind` (`git` for fetched
/// commits, `tzlib` for unpacked `.tzlib` files): the canonical `<root>/packages`, with its
/// `<kind>` directory made. The error says why the root cannot hold packages.
pub(crate) fn open_package_store(root: &Path, kind: &str) -> Result<PathBuf, String> {
    // Opening the build cache first writes its marker, so builds keep using the root.
    BuildCache::open(root).map_err(|error| error.to_string())?;
    let store = root.join("packages");
    for directory in [store.clone(), store.join(kind)] {
        match fs::create_dir(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
        if !fs::symlink_metadata(&directory)
            .is_ok_and(|metadata| metadata.is_dir() && !metadata.is_symlink())
        {
            return Err(format!("{} is not a directory", directory.display()));
        }
    }
    fs::canonicalize(&store).map_err(|error| error.to_string())
}

/// The parts of the output path that the artifact records. Other artifacts are reused for any path.
fn hash_output_path(
    hash: &mut Sha256,
    options: crate::driver::BuildOptions,
    output: &Path,
) -> io::Result<()> {
    use crate::driver::Emit;
    // The DWARF of a macOS debug executable or library depends on its path.
    if options.platform().mach_o()
        && options.debug_info
        && matches!(options.emit, Emit::Executable | Emit::Shared)
    {
        let absolute = std::path::absolute(output)?;
        hash.field("debug-output-path", absolute.as_os_str().as_encoded_bytes());
    }
    // A shared library records its file name as its install name (macOS) or soname (Linux).
    if options.emit == Emit::Shared {
        let name = output.file_name().unwrap_or_default();
        hash.field("shared-library-name", name.as_encoded_bytes());
    }
    // A Windows debug executable or shared library names its PDB, `<output>.pdb`, without a directory (G16, W05).
    if options.platform().windows()
        && options.debug_info
        && matches!(options.emit, Emit::Executable | Emit::Shared)
    {
        let pdb = crate::driver::pdb_path(output);
        let name = pdb.file_name().unwrap_or_default();
        hash.field("pdb-name", name.as_encoded_bytes());
    }
    Ok(())
}

/// The SHA-256 of the compiler binary that is running; a process that stays keeps the digest of the
/// file that it started from, which the path may no longer hold (see `resident::compiler_digest`).
pub(crate) fn compiler_digest() -> io::Result<[u8; 32]> {
    let executable = std::env::current_exe()?;
    crate::resident::compiler_digest(|| compiler_digest_memoized(&executable))
}

fn compiler_digest_memoized(executable: &Path) -> io::Result<[u8; 32]> {
    if is_native_binary_file(executable)
        && let Ok(real) = real_path(executable)
        && let Some(tools_dir) = open_cache_subdir("tools")
        && let Some((sig, racy)) = tool_memo_signature("compiler", executable, &real, false)
    {
        let memo_name = format!("c-{sig}.json");
        if let Ok(raw) = read_regular(&tools_dir.join(&memo_name), 4096)
            && let Ok(parsed) = serde_json::from_slice::<Value>(&raw)
            && parsed["format"].as_u64() == Some(TOOL_MEMO_FORMAT)
            && let (Some(d_hex), Some(sum)) =
                (parsed["digest"].as_str(), parsed["checksum"].as_str())
        {
            let mut verify = Sha256::new();
            verify.field("digest", d_hex.as_bytes());
            if verify.hex() == sum
                && let Some(bytes) = hex_decode(d_hex)
                && let Ok(array) = <[u8; 32]>::try_from(bytes.as_slice())
            {
                return Ok(array);
            }
        }
        let digest = file_digest(&real)?;
        if !racy {
            let d_hex = hex_encode(&digest);
            let mut sum = Sha256::new();
            sum.field("digest", d_hex.as_bytes());
            let record = json!({
                "format": TOOL_MEMO_FORMAT,
                "digest": d_hex,
                "checksum": sum.hex(),
            });
            if let Ok(bytes) = serde_json::to_vec(&record) {
                write_memo_atomic(&tools_dir, &memo_name, &bytes);
                evict_tools_dir(&tools_dir);
            }
        }
        return Ok(digest);
    }
    file_digest(executable)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_key(
    project: &crate::driver::Project,
    options: crate::driver::BuildOptions,
    action: &str,
    ir: &str,
    output: &Path,
    links: &crate::driver::LinkInputs,
    clang: Option<&ToolIdentity>,
    profile: Option<(&str, &[u8])>,
    bolt: Option<(&str, &[u8], &std::ffi::OsStr)>,
    windows_resources: Option<&[u8]>,
) -> io::Result<String> {
    build_key_chunks(
        project,
        options,
        action,
        &[ir],
        output,
        links,
        clang,
        profile,
        bolt,
        windows_resources,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_key_chunks(
    project: &crate::driver::Project,
    options: crate::driver::BuildOptions,
    action: &str,
    ir_chunks: &[&str],
    output: &Path,
    links: &crate::driver::LinkInputs,
    clang: Option<&ToolIdentity>,
    profile: Option<(&str, &[u8])>,
    bolt: Option<(&str, &[u8], &std::ffi::OsStr)>,
    windows_resources: Option<&[u8]>,
) -> io::Result<String> {
    build_key_chunks_with_env(
        project,
        options,
        action,
        ir_chunks,
        output,
        links,
        clang,
        profile,
        bolt,
        windows_resources,
        read_key_env,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_key_chunks_with_env(
    project: &crate::driver::Project,
    options: crate::driver::BuildOptions,
    action: &str,
    ir_chunks: &[&str],
    output: &Path,
    links: &crate::driver::LinkInputs,
    clang: Option<&ToolIdentity>,
    profile: Option<(&str, &[u8])>,
    bolt: Option<(&str, &[u8], &std::ffi::OsStr)>,
    windows_resources: Option<&[u8]>,
    mut var_os: impl FnMut(&str) -> Option<std::ffi::OsString>,
) -> io::Result<String> {
    use crate::driver::{Emit, Target};
    let mut hash = Sha256::new();
    hash.field("format", &FORMAT.to_le_bytes());
    hash.field("compiler-version", env!("CARGO_PKG_VERSION").as_bytes());
    hash.field("compiler-binary", &compiler_digest()?);
    hash.field("host-os", std::env::consts::OS.as_bytes());
    hash.field("host-arch", std::env::consts::ARCH.as_bytes());
    hash.field("options", format!("{options:?}").as_bytes());
    hash.field("action", action.as_bytes());
    hash_output_path(&mut hash, options, output)?;
    hash.field_chunks("ir-and-embedded-runtime", ir_chunks);
    // The profile that Clang reads, or the directory that an instrumented program writes to (PR07). A
    // build without one adds nothing, so its key is the one that there was before.
    if let Some((tag, bytes)) = profile {
        hash.field(tag, bytes);
    }
    // The BOLT fdata profile that `llvm-bolt` reads (PR19 Phase 2). Omitted when unset so existing keys
    // stay identical.
    if let Some((tag, bytes, _)) = bolt {
        hash.field(tag, bytes);
    }
    if let Some(bytes) = windows_resources {
        hash.field("windows-resources", bytes);
    }
    // PB17 Phase 2: explicit regular-file link inputs (`--link foo.o` / `foo.a`) are hashed by path
    // and content digest; when `links` is empty nothing is added so existing keys stay identical.
    if !links.is_empty() {
        for link_path in &links.paths {
            hash.field("link-path", link_path.as_os_str().as_encoded_bytes());
            hash.field("link-digest", &file_digest(link_path)?);
        }
    }
    for source in project.sources.iter().chain(&project.manifests) {
        hash.field("path", source.path.as_os_str().as_encoded_bytes());
        hash.field(
            "relative-path",
            source.relative_path.as_os_str().as_encoded_bytes(),
        );
        hash.field("source", source.text.as_bytes());
        hash.field(
            "origin",
            format!("{:?}:{:?}", source.origin, source.package).as_bytes(),
        );
    }
    hash_key_environment_with(&mut hash, &mut var_os);
    // The linker that `TSUZURI_LINKER` asks for changes a native executable or shared library. Unset and `default`
    // add nothing, so their keys are the ones that were made before the variable existed.
    if options.target == Target::Native
        && matches!(options.emit, Emit::Executable | Emit::Shared)
        && let Some(linker) = std::env::var_os(crate::driver::LINKER_VARIABLE)
            .filter(|value| !value.is_empty() && value != "default")
    {
        hash.field("linker", linker.as_encoded_bytes());
    }
    // A native executable or object and a wasm32 module may be built from codegen units (PB07), which changes their
    // bytes. Unset, empty and `single` add nothing, so their keys are the ones that were made before the variable
    // existed; `auto` and `split` keep apart what they make. A build that cannot split has the same bytes whatever the
    // variable says, but the key has no need to know which those are.
    if matches!(
        (options.target, options.emit),
        (Target::Native, Emit::Executable | Emit::Object) | (Target::Wasm32, Emit::Wasm)
    ) && let Some(units) = std::env::var_os(crate::driver::CODEGEN_UNITS_VARIABLE)
        .filter(|value| !value.is_empty() && value != "single")
    {
        hash.field("codegen-units", units.as_encoded_bytes());
    }
    let mut tools = Vec::new();
    if !(matches!(options.emit, Emit::Llvm | Emit::Header) || options.emit.is_kernel()) {
        tools.push(("TSUZURI_CLANG", "clang"));
        if options.emit == Emit::Wasm || options.wasm_threads || options.wasm_host.is_some() {
            tools.push(("TSUZURI_WASM_LD", "wasm-ld"));
        }
        // `--wasm-opt` rewrites the module with the tool that is installed, so its identity is the key's.
        if options.wasm_opt && options.emit == Emit::Wasm {
            tools.push((crate::driver::WASM_OPT_VARIABLE, "wasm-opt"));
        }
        if options.platform().mach_o() && options.debug_info && options.target == Target::Native {
            if matches!(options.emit, Emit::Executable | Emit::Shared) {
                tools.push(("TSUZURI_DSYMUTIL", "dsymutil"));
            }
            // The fast backend never gets here: it refuses a macOS debug object that needs the C runtime.
            if options.emit == Emit::Object
                && options.backend == crate::driver::Backend::Llvm
                && ir_chunks.iter().any(|chunk| {
                    chunk.contains("@tsuzuri_tz_")
                        || chunk.contains("@tsuzuri_channel_")
                        || chunk.contains("@tsuzuri_mainthread_")
                })
            {
                tools.push(("TSUZURI_LLVM_LINK", "llvm-link"));
            }
        }
    }
    let mut clang_is_bundled = false;
    for (variable, fallback) in tools {
        if variable == "TSUZURI_CLANG" {
            if let Some(identity) = clang {
                clang_is_bundled = identity.is_bundled_launcher();
                identity.hash_into(&mut hash);
            } else {
                let identity = tool_identity(variable, fallback, options.cpu)?;
                clang_is_bundled = identity.is_bundled_launcher();
                identity.hash_into(&mut hash);
            }
        } else {
            tool_identity(variable, fallback, options.cpu)?.hash_into(&mut hash);
        }
    }
    if clang_is_bundled
        && options.target == Target::Native
        && matches!(options.emit, Emit::Executable | Emit::Shared)
        && let Some(lld) = bundled_lld_override_with(&mut var_os)
    {
        tool_identity_of(&lld)?.hash_into(&mut hash);
    }
    if let Some((_, _, bolt_tool)) = bolt {
        tool_identity_of(bolt_tool)?.hash_into(&mut hash);
    }
    Ok(hash.hex())
}

/// Frontend and CLI settings that affect compilation success or emitted warnings before IR generation (PB17).
#[derive(Clone, Copy, Debug)]
pub struct InputFrontendSettings {
    pub contract_mode: crate::check::contracts::ContractMode,
    pub warn_implicit_copy: bool,
    pub warn_untrusted_extern: bool,
    pub warn_unwrap: bool,
    pub is_script: bool,
}

/// Stat fingerprint of one published output or sidecar file (PB38).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PublishedFileMemo {
    pub path: String,
    pub size: u64,
    pub mtime_sec: i64,
    pub mtime_nsec: u32,
    #[cfg(unix)]
    pub ctime_sec: i64,
    #[cfg(unix)]
    pub ctime_nsec: u32,
    #[cfg(unix)]
    pub dev: u64,
    #[cfg(unix)]
    pub ino: u64,
    #[cfg(unix)]
    pub mode: u32,
    #[cfg(windows)]
    pub creation_time: u64,
    #[cfg(windows)]
    pub last_write_time: u64,
    #[cfg(windows)]
    pub readonly: bool,
    pub sha256: String,
}

fn system_time_parts(time: SystemTime) -> Option<(i64, u32)> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => Some((i64::try_from(d.as_secs()).ok()?, d.subsec_nanos())),
        Err(err) => {
            let d = err.duration();
            let secs = i64::try_from(d.as_secs()).ok()?;
            let nsec = d.subsec_nanos();
            if nsec == 0 {
                Some((-secs, 0))
            } else {
                Some((-secs - 1, 1_000_000_000 - nsec))
            }
        }
    }
}

fn same_file_snapshot(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    if a.file_type().is_symlink()
        || !a.is_file()
        || b.file_type().is_symlink()
        || !b.is_file()
        || a.len() != b.len()
    {
        return false;
    }
    let (Ok(am), Ok(bm)) = (a.modified(), b.modified()) else {
        return false;
    };
    if system_time_parts(am) != system_time_parts(bm) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        a.dev() == b.dev()
            && a.ino() == b.ino()
            && a.mode() == b.mode()
            && a.ctime() == b.ctime()
            && a.ctime_nsec() == b.ctime_nsec()
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        a.creation_time() == b.creation_time()
            && a.last_write_time() == b.last_write_time()
            && a.permissions().readonly() == b.permissions().readonly()
    }
    #[cfg(not(any(unix, windows)))]
    {
        true
    }
}

pub(crate) fn file_sha256_hex(path: &Path) -> Option<String> {
    Some(hex_encode(&file_digest(path).ok()?))
}

impl PublishedFileMemo {
    pub(crate) fn capture(path: &Path) -> Option<Self> {
        let meta = fs::symlink_metadata(path).ok()?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return None;
        }
        let normalized = real_path(path).ok()?.to_str()?.to_owned();
        let (mtime_sec, mtime_nsec) = system_time_parts(meta.modified().ok()?)?;
        let digest = hex_encode(&file_digest(path).ok()?);
        let meta_after = fs::symlink_metadata(path).ok()?;
        if !same_file_snapshot(&meta, &meta_after) {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(Self {
                path: normalized,
                size: meta.len(),
                mtime_sec,
                mtime_nsec,
                ctime_sec: meta.ctime(),
                ctime_nsec: u32::try_from(meta.ctime_nsec()).ok()?,
                dev: meta.dev(),
                ino: meta.ino(),
                mode: meta.mode(),
                sha256: digest,
            })
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            Some(Self {
                path: normalized,
                size: meta.len(),
                mtime_sec,
                mtime_nsec,
                creation_time: meta.creation_time(),
                last_write_time: meta.last_write_time(),
                readonly: meta.permissions().readonly(),
                sha256: digest,
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            Some(Self {
                path: normalized,
                size: meta.len(),
                mtime_sec,
                mtime_nsec,
                sha256: digest,
            })
        }
    }

    pub(crate) fn capture_expected(path: &Path, expected_sha256: &str) -> Option<Self> {
        let memo = Self::capture(path)?;
        (memo.sha256 == expected_sha256).then_some(memo)
    }

    pub(crate) fn matches(&self, path: &Path) -> bool {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            return false;
        }
        if meta.len() != self.size {
            return false;
        }
        let Ok(modified) = meta.modified() else {
            return false;
        };
        let Some((mtime_sec, mtime_nsec)) = system_time_parts(modified) else {
            return false;
        };
        if mtime_sec != self.mtime_sec || mtime_nsec != self.mtime_nsec {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.dev() != self.dev
                || meta.ino() != self.ino
                || meta.mode() != self.mode
                || meta.ctime() != self.ctime_sec
                || u32::try_from(meta.ctime_nsec()).ok() != Some(self.ctime_nsec)
            {
                return false;
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.creation_time() != self.creation_time
                || meta.last_write_time() != self.last_write_time
                || meta.permissions().readonly() != self.readonly
            {
                return false;
            }
        }
        let Ok(real) = real_path(path) else {
            return false;
        };
        if real.to_str() != Some(self.path.as_str()) {
            return false;
        }
        // Always verify SHA-256 after the cheap stat check: coarse filesystem timestamp ticks
        // (such as 15.625 ms on Windows NTFS) can leave identical mtime/last_write_time after
        // a same-tick in-place modification, while hashing avoids BuildCache::load, staging
        // writes, rename, and evict() and preserves inode/mtime on unchanged warm builds.
        file_digest(path)
            .ok()
            .map(|digest| hex_encode(&digest))
            .as_deref()
            == Some(self.sha256.as_str())
    }

    fn hash_into(&self, hash: &mut Sha256) {
        hash.field("p", self.path.as_bytes());
        hash.field("sz", &self.size.to_le_bytes());
        hash.field("ms", &self.mtime_sec.to_le_bytes());
        hash.field("mn", &self.mtime_nsec.to_le_bytes());
        #[cfg(unix)]
        {
            hash.field("cs", &self.ctime_sec.to_le_bytes());
            hash.field("cn", &self.ctime_nsec.to_le_bytes());
            hash.field("dev", &self.dev.to_le_bytes());
            hash.field("ino", &self.ino.to_le_bytes());
            hash.field("mode", &self.mode.to_le_bytes());
        }
        #[cfg(windows)]
        {
            hash.field("ct", &self.creation_time.to_le_bytes());
            hash.field("wt", &self.last_write_time.to_le_bytes());
            hash.field("ro", &[u8::from(self.readonly)]);
        }
        hash.field("sha", self.sha256.as_bytes());
    }

    fn to_json(&self) -> Value {
        #[cfg(unix)]
        {
            json!({
                "path": self.path,
                "size": self.size,
                "mtime_sec": self.mtime_sec,
                "mtime_nsec": self.mtime_nsec,
                "ctime_sec": self.ctime_sec,
                "ctime_nsec": self.ctime_nsec,
                "dev": self.dev,
                "ino": self.ino,
                "mode": self.mode,
                "sha256": self.sha256,
            })
        }
        #[cfg(windows)]
        {
            json!({
                "path": self.path,
                "size": self.size,
                "mtime_sec": self.mtime_sec,
                "mtime_nsec": self.mtime_nsec,
                "creation_time": self.creation_time,
                "last_write_time": self.last_write_time,
                "readonly": self.readonly,
                "sha256": self.sha256,
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            json!({
                "path": self.path,
                "size": self.size,
                "mtime_sec": self.mtime_sec,
                "mtime_nsec": self.mtime_nsec,
                "sha256": self.sha256,
            })
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let path = value["path"].as_str()?.to_owned();
        let size = value["size"].as_u64()?;
        let mtime_sec = value["mtime_sec"].as_i64()?;
        let mtime_nsec = u32::try_from(value["mtime_nsec"].as_u64()?).ok()?;
        let sha256 = value["sha256"].as_str()?.to_owned();
        if !key_name(&sha256) {
            return None;
        }
        #[cfg(unix)]
        {
            Some(Self {
                path,
                size,
                mtime_sec,
                mtime_nsec,
                ctime_sec: value["ctime_sec"].as_i64()?,
                ctime_nsec: u32::try_from(value["ctime_nsec"].as_u64()?).ok()?,
                dev: value["dev"].as_u64()?,
                ino: value["ino"].as_u64()?,
                mode: u32::try_from(value["mode"].as_u64()?).ok()?,
                sha256,
            })
        }
        #[cfg(windows)]
        {
            Some(Self {
                path,
                size,
                mtime_sec,
                mtime_nsec,
                creation_time: value["creation_time"].as_u64()?,
                last_write_time: value["last_write_time"].as_u64()?,
                readonly: value["readonly"].as_bool()?,
                sha256,
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            Some(Self {
                path,
                size,
                mtime_sec,
                mtime_nsec,
                sha256,
            })
        }
    }
}

/// Recorded set of published output + sidecar stat fingerprints for one build (PB38).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PublishedOutputsMemo {
    pub messages: Vec<String>,
    pub files: Vec<PublishedFileMemo>,
}

impl PublishedOutputsMemo {
    pub(crate) fn capture_expected(
        paths: &[PathBuf],
        expected: &BTreeMap<PathBuf, String>,
        messages: &[String],
    ) -> Option<Self> {
        let mut files = Vec::with_capacity(paths.len());
        for path in paths {
            let expected_sha256 = expected.get(path)?;
            files.push(PublishedFileMemo::capture_expected(path, expected_sha256)?);
        }
        Some(Self {
            messages: messages.to_vec(),
            files,
        })
    }

    pub(crate) fn matches(&self, paths: &[PathBuf]) -> bool {
        self.files.len() == paths.len()
            && self
                .files
                .iter()
                .zip(paths)
                .all(|(recorded, path)| recorded.matches(path))
    }

    fn hash_into(&self, hash: &mut Sha256) {
        hash.field("msg-count", &(self.messages.len() as u64).to_le_bytes());
        for msg in &self.messages {
            hash.field("msg", msg.as_bytes());
        }
        hash.field("file-count", &(self.files.len() as u64).to_le_bytes());
        for file in &self.files {
            file.hash_into(hash);
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "messages": self.messages,
            "files": self.files.iter().map(PublishedFileMemo::to_json).collect::<Vec<_>>(),
        })
    }

    fn from_json(value: &Value) -> Option<Self> {
        let messages = value["messages"]
            .as_array()?
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        let files = value["files"]
            .as_array()?
            .iter()
            .map(PublishedFileMemo::from_json)
            .collect::<Option<Vec<_>>>()?;
        Some(Self { messages, files })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct InputMemoRecord {
    pub artifact_key: String,
    pub warnings_text: String,
    pub warnings_json: String,
    pub has_warnings: bool,
    pub published: Option<PublishedOutputsMemo>,
    /// Stat fingerprints of `[<kg_dir>/.tsuzuri-kg, <kg_dir>/manifest.json]` when the KG was
    /// known complete and fresh for this exact `input_key` (PB38).
    pub kg_fresh: Option<Vec<PublishedFileMemo>>,
}

fn source_digests_parallel(sources: &[crate::driver::SourceFile]) -> Vec<[u8; 32]> {
    let hash_one = |source: &crate::driver::SourceFile| {
        let mut h = Sha256::new();
        h.update(source.text.as_bytes());
        h.finalize()
    };
    let threads = crate::parallel::thread_setting(
        std::env::var_os(crate::parallel::THREADS_VARIABLE).as_deref(),
    )
    .ok()
    .flatten()
    .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from))
    .min(sources.len() / 8)
    .max(1);
    if threads <= 1 || sources.len() < 16 {
        return sources.iter().map(hash_one).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut out = vec![[0u8; 32]; sources.len()];
    let results: Vec<Vec<(usize, [u8; 32])>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                let next = &next;
                scope.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if idx >= sources.len() {
                            break;
                        }
                        local.push((idx, hash_one(&sources[idx])));
                    }
                    local
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().expect("digest worker"))
            .collect()
    });
    for batch in results {
        for (idx, digest) in batch {
            out[idx] = digest;
        }
    }
    out
}

/// Directory under `<cache>/thinlto/` scoped to `profile` when PGO is active (PR19).
/// Without a profile, returns `<cache>/thinlto` unchanged. With `--profile-use`, namespaces under
/// `<cache>/thinlto/pgo-use-<sha256>` so the indexed profile SHA-256 is part of the ThinLTO cache key
/// across all linkers (`lld-link`, `ld.lld`, `ld64`, `wasm-ld`). With `--profile-generate`, namespaces
/// under `<cache>/thinlto/pgo-gen-<sha256(dir)>`.
pub(crate) fn thinlto_cache_dir_for(profile: Option<(&str, &[u8])>) -> Option<PathBuf> {
    let root = default_root()?;
    BuildCache::open(&root).ok()?;
    let dir = thinlto_subdir(&root, profile);
    fs::create_dir_all(&dir).ok()?;
    real_path(&dir).ok()
}

/// Separate ThinLTO cache namespace for WebAssembly `simd128` builds (GD84 D-77) so only units
/// verified free of affected narrow-lane shifts live in this directory.
pub(crate) fn thinlto_simd128_cache_dir_for(profile: Option<(&str, &[u8])>) -> Option<PathBuf> {
    let root = default_root()?;
    BuildCache::open(&root).ok()?;
    let dir = thinlto_subdir(&root, profile).join("simd128");
    fs::create_dir_all(&dir).ok()?;
    real_path(&dir).ok()
}

fn thinlto_subdir(root: &Path, profile: Option<(&str, &[u8])>) -> PathBuf {
    match profile {
        None => root.join("thinlto"),
        Some(("profile-use-sha256", digest)) => {
            let hex = hex_encode(&digest[..digest.len().min(16)]);
            root.join("thinlto").join(format!("pgo-use-{hex}"))
        }
        Some((tag, bytes)) => {
            let mut hash = Sha256::new();
            hash.field(tag, bytes);
            let digest = hash.finalize();
            let hex = hex_encode(&digest[..16]);
            root.join("thinlto").join(format!("pgo-gen-{hex}"))
        }
    }
}

pub(crate) const DIST_THINLTO_MAX_BYTES: u64 = 1024 * 1024 * 1024;
const DIST_THINLTO_STALE_TMP_MS: u64 = 60 * 60 * 1000;

/// Bounds `dt-*.o` objects written by Distributed ThinLTO under `<cache>/thinlto/` to `max_bytes`
/// and `max_age_ms`, tolerating concurrent readers and writers.
pub(crate) fn prune_distributed_thinlto(dir: &Path, max_bytes: u64, max_age_ms: u64) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let now = now_ms();
    let mut objects: Vec<(u64, PathBuf, u64)> = Vec::new();
    let mut total = 0u64;
    for entry in read_dir.flatten() {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis().min(u128::from(u64::MAX)) as u64);
        if name.starts_with("dt-") && name.contains(".tmp.") {
            if now.saturating_sub(modified) > DIST_THINLTO_STALE_TMP_MS {
                let _ = fs::remove_file(&path);
            }
            continue;
        }
        if name.starts_with("dt-") && name.ends_with(".o") {
            let size = meta.len();
            total = total.saturating_add(size);
            objects.push((modified, path, size));
        }
    }
    if total <= max_bytes
        && objects
            .iter()
            .all(|(used, _, _)| now.saturating_sub(*used) <= max_age_ms)
    {
        return;
    }
    objects.sort_by_key(|a| a.0);
    for (used, path, size) in objects {
        if total <= max_bytes && now.saturating_sub(used) <= max_age_ms {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

/// Memoizes [`crate::driver::lto::probe_target_attributes`] in `<cache>/tools/ta-<hash>.json` keyed
/// by `(ToolIdentity, flags)` so `--lto thin` and `--emit bitcode` probe Clang at most once per
/// compiler/target/CPU flag combination (PB13).
pub(crate) fn memoized_target_attributes(
    identity: Option<&ToolIdentity>,
    flags: &[std::ffi::OsString],
    compute: impl FnOnce()
        -> Result<crate::driver::lto::TargetAttributes, crate::diagnostic::Diagnostic>,
) -> Result<crate::driver::lto::TargetAttributes, crate::diagnostic::Diagnostic> {
    if let Some(id) = identity
        && let Some(tools_dir) = open_cache_subdir("tools")
    {
        let mut key_hash = Sha256::new();
        key_hash.field("format", &TOOL_MEMO_FORMAT.to_le_bytes());
        if !id.hash_into(&mut key_hash) {
            return compute();
        }
        for flag in flags {
            key_hash.field("flag", flag.as_encoded_bytes());
        }
        let memo_name = format!("ta-{}.json", key_hash.hex());
        if let Ok(raw) = read_regular(&tools_dir.join(&memo_name), 16384)
            && let Ok(parsed) = serde_json::from_slice::<Value>(&raw)
            && parsed["format"].as_u64() == Some(TOOL_MEMO_FORMAT)
            && let (Some(cpu), Some(sum)) = (parsed["cpu"].as_str(), parsed["checksum"].as_str())
        {
            let tune = parsed["tune"].as_str();
            let features = parsed["features"].as_str();
            let mut verify = Sha256::new();
            verify.field("cpu", cpu.as_bytes());
            verify.field("tune", tune.unwrap_or("").as_bytes());
            verify.field("features", features.unwrap_or("").as_bytes());
            if verify.hex() == sum {
                return Ok(crate::driver::lto::TargetAttributes::new(
                    cpu, tune, features,
                ));
            }
        }
        let attrs = compute()?;
        let mut sum = Sha256::new();
        sum.field("cpu", attrs.cpu().as_bytes());
        sum.field("tune", attrs.tune().unwrap_or("").as_bytes());
        sum.field("features", attrs.features().unwrap_or("").as_bytes());
        let record = json!({
            "format": TOOL_MEMO_FORMAT,
            "cpu": attrs.cpu(),
            "tune": attrs.tune(),
            "features": attrs.features(),
            "checksum": sum.hex(),
        });
        if let Ok(bytes) = serde_json::to_vec(&record) {
            write_memo_atomic(&tools_dir, &memo_name, &bytes);
            evict_tools_dir(&tools_dir);
        }
        return Ok(attrs);
    }
    compute()
}

/// First-stage whole-build cache key computed strictly from inputs before `analyze` and `emit` (PB17).
#[allow(clippy::too_many_arguments)]
pub(crate) fn input_build_key(
    project: &crate::driver::Project,
    options: crate::driver::BuildOptions,
    frontend: InputFrontendSettings,
    action: &str,
    output: &Path,
    links: &crate::driver::LinkInputs,
    clang: Option<&ToolIdentity>,
    windows_resources: Option<&[u8]>,
) -> io::Result<String> {
    input_build_key_with_env(
        project,
        options,
        frontend,
        action,
        output,
        links,
        clang,
        windows_resources,
        read_key_env,
    )
}

#[allow(clippy::too_many_arguments)]
fn input_build_key_with_env(
    project: &crate::driver::Project,
    options: crate::driver::BuildOptions,
    frontend: InputFrontendSettings,
    action: &str,
    output: &Path,
    links: &crate::driver::LinkInputs,
    clang: Option<&ToolIdentity>,
    windows_resources: Option<&[u8]>,
    mut var_os: impl FnMut(&str) -> Option<std::ffi::OsString>,
) -> io::Result<String> {
    use crate::driver::{Emit, Target};
    let mut hash = Sha256::new();
    hash.field("input-format", &INPUT_MEMO_FORMAT.to_le_bytes());
    hash.field("compiler-version", env!("CARGO_PKG_VERSION").as_bytes());
    hash.field("compiler-binary", &compiler_digest()?);
    hash.field("host-os", std::env::consts::OS.as_bytes());
    hash.field("host-arch", std::env::consts::ARCH.as_bytes());
    hash.field("options", format!("{options:?}").as_bytes());
    hash.field("frontend", format!("{frontend:?}").as_bytes());
    hash.field(
        "capabilities",
        format!("{:?}", project.capabilities).as_bytes(),
    );
    hash.field("action", action.as_bytes());
    hash.field("root-index", &(project.root as u64).to_le_bytes());
    if let Some(root_source) = project.sources.get(project.root) {
        hash.field(
            "root-relative",
            root_source.relative_path.as_os_str().as_encoded_bytes(),
        );
    }
    hash_output_path(&mut hash, options, output)?;
    if let Some(bytes) = windows_resources {
        hash.field("windows-resources", bytes);
    }
    if !links.is_empty() {
        for link_path in &links.paths {
            hash.field("link-path", link_path.as_os_str().as_encoded_bytes());
            hash.field("link-digest", &file_digest(link_path)?);
        }
    }
    let source_digests = source_digests_parallel(&project.sources);
    let manifest_digests = source_digests_parallel(&project.manifests);
    for (source, digest) in project
        .sources
        .iter()
        .zip(&source_digests)
        .chain(project.manifests.iter().zip(&manifest_digests))
    {
        hash.field("path", source.path.as_os_str().as_encoded_bytes());
        hash.field(
            "relative-path",
            source.relative_path.as_os_str().as_encoded_bytes(),
        );
        hash.field("source-sha256", digest);
        hash.field(
            "origin",
            format!(
                "{:?}:{:?}:{}:{:?}",
                source.origin, source.package, source.namespace, source.edition
            )
            .as_bytes(),
        );
    }
    hash_key_environment_with(&mut hash, &mut var_os);
    if options.target == Target::Native
        && matches!(options.emit, Emit::Executable | Emit::Shared)
        && let Some(linker) = std::env::var_os(crate::driver::LINKER_VARIABLE)
            .filter(|value| !value.is_empty() && value != "default")
    {
        hash.field("linker", linker.as_encoded_bytes());
    }
    if matches!(
        (options.target, options.emit),
        (Target::Native, Emit::Executable | Emit::Object) | (Target::Wasm32, Emit::Wasm)
    ) && let Some(units) = std::env::var_os(crate::driver::CODEGEN_UNITS_VARIABLE)
        .filter(|value| !value.is_empty() && value != "single")
    {
        hash.field("codegen-units", units.as_encoded_bytes());
    }
    let mut tools = Vec::new();
    if !(matches!(options.emit, Emit::Llvm | Emit::Header) || options.emit.is_kernel()) {
        tools.push(("TSUZURI_CLANG", "clang"));
        if options.emit == Emit::Wasm || options.wasm_threads || options.wasm_host.is_some() {
            tools.push(("TSUZURI_WASM_LD", "wasm-ld"));
        }
        if options.wasm_opt && options.emit == Emit::Wasm {
            tools.push((crate::driver::WASM_OPT_VARIABLE, "wasm-opt"));
        }
        if options.platform().mach_o()
            && options.debug_info
            && options.target == Target::Native
            && matches!(options.emit, Emit::Executable | Emit::Shared)
        {
            tools.push(("TSUZURI_DSYMUTIL", "dsymutil"));
        }
    }
    let mut clang_is_bundled = false;
    for (variable, fallback) in tools {
        if variable == "TSUZURI_CLANG" {
            if let Some(identity) = clang {
                clang_is_bundled = identity.is_bundled_launcher();
                identity.hash_into(&mut hash);
            } else {
                let identity = tool_identity(variable, fallback, options.cpu)?;
                clang_is_bundled = identity.is_bundled_launcher();
                identity.hash_into(&mut hash);
            }
        } else {
            tool_identity(variable, fallback, options.cpu)?.hash_into(&mut hash);
        }
    }
    if clang_is_bundled
        && options.target == Target::Native
        && matches!(options.emit, Emit::Executable | Emit::Shared)
        && let Some(lld) = bundled_lld_override_with(&mut var_os)
    {
        tool_identity_of(&lld)?.hash_into(&mut hash);
    }
    Ok(hash.hex())
}

pub(crate) fn load_input_memo(key: &str) -> Option<InputMemoRecord> {
    if !key_name(key) {
        return None;
    }
    let dir = open_cache_subdir("inputs")?;
    let raw = read_regular(&dir.join(format!("{key}.json")), 4 * 1024 * 1024).ok()?;
    let parsed: Value = serde_json::from_slice(&raw).ok()?;
    if parsed["format"].as_u64() != Some(INPUT_MEMO_FORMAT) {
        return None;
    }
    let artifact_key = parsed["artifact_key"].as_str()?;
    if !key_name(artifact_key) {
        return None;
    }
    let warnings_text = parsed["warnings_text"].as_str()?;
    let warnings_json = parsed["warnings_json"].as_str()?;
    let has_warnings = parsed["has_warnings"].as_bool()?;
    let published = match parsed.get("published") {
        None | Some(Value::Null) => None,
        Some(value) => Some(PublishedOutputsMemo::from_json(value)?),
    };
    let kg_fresh = match parsed.get("kg_fresh") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_array()?
                .iter()
                .map(PublishedFileMemo::from_json)
                .collect::<Option<Vec<_>>>()?,
        ),
    };
    let checksum = parsed["checksum"].as_str()?;
    let mut verify = Sha256::new();
    verify.field("artifact", artifact_key.as_bytes());
    verify.field("wt", warnings_text.as_bytes());
    verify.field("wj", warnings_json.as_bytes());
    verify.field("hw", &[u8::from(has_warnings)]);
    if let Some(published) = &published {
        verify.field("pub", &[1]);
        published.hash_into(&mut verify);
    } else {
        verify.field("pub", &[0]);
    }
    if let Some(kg) = &kg_fresh {
        verify.field("kg", &[1]);
        verify.field("kg-count", &(kg.len() as u64).to_le_bytes());
        for file in kg {
            file.hash_into(&mut verify);
        }
    } else {
        verify.field("kg", &[0]);
    }
    if verify.hex() != checksum {
        return None;
    }
    Some(InputMemoRecord {
        artifact_key: artifact_key.to_owned(),
        warnings_text: warnings_text.to_owned(),
        warnings_json: warnings_json.to_owned(),
        has_warnings,
        published,
        kg_fresh,
    })
}

pub(crate) fn store_input_memo(key: &str, record: &InputMemoRecord) {
    if !key_name(key) || !key_name(&record.artifact_key) {
        return;
    }
    let Some(dir) = open_cache_subdir("inputs") else {
        return;
    };
    let mut sum = Sha256::new();
    sum.field("artifact", record.artifact_key.as_bytes());
    sum.field("wt", record.warnings_text.as_bytes());
    sum.field("wj", record.warnings_json.as_bytes());
    sum.field("hw", &[u8::from(record.has_warnings)]);
    let published_json = if let Some(published) = &record.published {
        sum.field("pub", &[1]);
        published.hash_into(&mut sum);
        published.to_json()
    } else {
        sum.field("pub", &[0]);
        Value::Null
    };
    let kg_fresh_json = if let Some(kg) = &record.kg_fresh {
        sum.field("kg", &[1]);
        sum.field("kg-count", &(kg.len() as u64).to_le_bytes());
        for file in kg {
            file.hash_into(&mut sum);
        }
        Value::Array(kg.iter().map(PublishedFileMemo::to_json).collect())
    } else {
        sum.field("kg", &[0]);
        Value::Null
    };
    let value = json!({
        "format": INPUT_MEMO_FORMAT,
        "artifact_key": record.artifact_key,
        "warnings_text": record.warnings_text,
        "warnings_json": record.warnings_json,
        "has_warnings": record.has_warnings,
        "published": published_json,
        "kg_fresh": kg_fresh_json,
        "checksum": sum.hex(),
    });
    if let Ok(bytes) = serde_json::to_vec(&value)
        && bytes.len() <= 2 * 1024 * 1024
    {
        write_memo_atomic(&dir, &format!("{key}.json"), &bytes);
        evict_memo_dir(&dir, INPUT_MEMO_MAX_ENTRIES, INPUT_MEMO_MAX_BYTES);
    }
}

/// `fs::canonicalize` without the Windows verbatim prefix (`\\?\`) when the plain path
/// names the same file, so users and child tools see `C:\...`.
pub(crate) fn real_path(path: &Path) -> io::Result<PathBuf> {
    let real = fs::canonicalize(path)?;
    let plain = real
        .to_str()
        .and_then(plain_path)
        .filter(|plain| fs::canonicalize(plain).is_ok_and(|again| again == real))
        .map(PathBuf::from);
    Ok(plain.unwrap_or(real))
}

/// Removes a Windows verbatim prefix (`\\?\` or `\\?\UNC\`) from `path` without requiring the path to
/// exist on disk, so child tools such as Clang and `llvm-profdata` never receive verbatim paths.
pub(crate) fn strip_verbatim_path(path: &Path) -> PathBuf {
    path.to_str()
        .and_then(plain_path)
        .map_or_else(|| path.to_path_buf(), PathBuf::from)
}

/// The path that a verbatim path stands for: `\\?\C:\dir` is `C:\dir`, and `\\?\UNC\server\share\dir`
/// is `\\server\share\dir`. Any other path has no verbatim prefix to remove.
fn plain_path(verbatim: &str) -> Option<String> {
    let rest = verbatim.strip_prefix(r"\\?\")?;
    Some(match rest.strip_prefix(r"UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => rest.to_owned(),
    })
}

pub fn executable_path(tool: &std::ffi::OsStr) -> io::Result<PathBuf> {
    real_path(&invoked_path(tool)?)
}

/// The path that runs `tool`: the tool itself, or its first match on `PATH`, absolute but not resolved through
/// links. A multi-call binary chooses its behavior by the name it is called by, and Homebrew's `wasm-ld` is a
/// link to `lld`, which answers neither `--version` nor a link under its own name.
pub(crate) fn invoked_path(tool: &std::ffi::OsStr) -> io::Result<PathBuf> {
    invoked_path_in(tool, &std::env::var_os("PATH").unwrap_or_default())
}

fn invoked_path_in(tool: &std::ffi::OsStr, search: &std::ffi::OsStr) -> io::Result<PathBuf> {
    let path = Path::new(tool);
    if path.components().count() > 1 || path.is_absolute() {
        return std::path::absolute(path);
    }
    for root in std::env::split_paths(search) {
        let candidate = root.join(tool);
        if candidate.is_file() {
            return std::path::absolute(candidate);
        }
        if cfg!(windows) && candidate.extension().is_none() {
            let candidate = candidate.with_extension("exe");
            if candidate.is_file() {
                return std::path::absolute(candidate);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "compiler tool was not found on PATH",
    ))
}

fn is_stale_lock(path: &Path, now: SystemTime) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return false;
    }
    meta.modified()
        .ok()
        .and_then(|modified| now.duration_since(modified).ok())
        .is_some_and(|age| age.as_millis() >= u128::from(STALE_LOCK_MS))
}

fn is_lock_contended(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        error.kind() == io::ErrorKind::AlreadyExists
            || error.kind() == io::ErrorKind::PermissionDenied
            || matches!(error.raw_os_error(), Some(5 | 32 | 33 | 183))
    }
    #[cfg(not(windows))]
    {
        error.kind() == io::ErrorKind::AlreadyExists
    }
}

/// Whether an error on an individual cache entry indicates contention or an in-use /
/// delete-pending path (Windows `ERROR_ACCESS_DENIED` (5), `ERROR_SHARING_VIOLATION` (32),
/// `ERROR_LOCK_VIOLATION` (33), or `PermissionDenied`) that eviction should skip per-entry rather
/// than aborting the cleanup turn (PB51).
fn is_path_contended(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        error.kind() == io::ErrorKind::PermissionDenied
            || matches!(error.raw_os_error(), Some(5 | 32 | 33))
    }
    #[cfg(not(windows))]
    {
        error.kind() == io::ErrorKind::PermissionDenied
    }
}

impl BuildCache {
    pub(crate) fn open(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let metadata = fs::symlink_metadata(root)?;
        if !metadata.is_dir() || metadata.is_symlink() {
            return Err(invalid("cache root must be a real directory"));
        }
        let marker = root.join(".tsuzuri-cache");
        if !marker.exists() {
            if fs::read_dir(root)?.next().is_some() {
                return Err(invalid(
                    "existing nonempty directory is not a Tsuzuri cache",
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
            }
            use std::io::Write;
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker)
            {
                Ok(mut file) => file.write_all(MARKER)?,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        if read_regular(&marker, 64)? != MARKER {
            return Err(invalid("cache ownership marker is invalid"));
        }
        Ok(Self {
            root: fs::canonicalize(root)?,
            max_bytes: 2 * 1024 * 1024 * 1024,
            max_age_ms: 30 * 24 * 60 * 60 * 1000,
            scan_entries: 4096,
            remove_entries: 256,
            touch_ms: 0,
            size_files: &["artifact", "dwarf", "pdb"],
            prune_thinlto: true,
        })
    }

    /// The same cache for the objects of codegen units (PB07), of which a build reads and writes thousands: the
    /// last use of an entry is kept to ten minutes, a cleanup looks at ~32,768 entries via stat (`artifact` only),
    /// removes up to 1,024 entries per turn, and `evict_if_due` runs it at most once in ten minutes.
    pub(crate) fn for_units(self) -> Self {
        Self {
            scan_entries: 32768,
            remove_entries: 1024,
            touch_ms: UNIT_TOUCH_MS,
            size_files: &["artifact"],
            prune_thinlto: false,
            ..self
        }
    }

    fn metadata(&self, key: &str) -> io::Result<Value> {
        if !key_name(key) {
            return Err(invalid("invalid build cache key"));
        }
        let directory = self.root.join(key);
        let metadata = fs::symlink_metadata(&directory)?;
        if !metadata.is_dir() || metadata.is_symlink() {
            return Err(invalid("invalid cache entry directory"));
        }
        let bytes = read_regular(&directory.join("metadata.json"), 1024 * 1024)?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| invalid("invalid cache metadata"))?;
        if value["format"].as_u64() != Some(FORMAT) || value["key"].as_str() != Some(key) {
            return Err(invalid("incompatible cache metadata"));
        }
        Ok(value)
    }

    pub(crate) fn has_entry_metadata(&self, key: &str) -> bool {
        key_name(key)
            && fs::symlink_metadata(self.root.join(key).join("metadata.json"))
                .is_ok_and(|meta| meta.is_file() && !meta.file_type().is_symlink())
    }

    pub(crate) fn load(&self, key: &str) -> io::Result<Option<CachedArtifact>> {
        let Some((artifact, due)) = self.read(key)? else {
            return Ok(None);
        };
        if let Some(metadata) = due {
            self.touch(key, metadata)?;
        }
        Ok(Some(artifact))
    }

    /// [`load`](Self::load) without writing the time of use: the metadata comes back instead when that is due, for
    /// [`touch`](Self::touch). A caller that reads thousands of entries reads them all in one pass and writes in the
    /// next, because on macOS the opens of a process are an order of magnitude slower while its other threads create
    /// files (measured with the unit cache, PB07).
    pub(crate) fn read(&self, key: &str) -> io::Result<Option<(CachedArtifact, Option<Value>)>> {
        let metadata = match self.metadata(key) {
            Ok(value) => value,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let load = || -> io::Result<CachedArtifact> {
            let files = metadata["files"]
                .as_object()
                .ok_or_else(|| invalid("missing cache files"))?;
            // A WebAssembly module may come with its trap and overflow tables and a profile writer.
            if !files.contains_key("artifact") || files.len() > 4 {
                return Err(invalid("invalid cache artifact set"));
            }
            let mut remaining = MAX_ENTRY_BYTES;
            let mut result = BTreeMap::new();
            for (name, fields) in files {
                if !matches!(
                    name.as_str(),
                    "artifact"
                        | "traps"
                        | "overflow"
                        | "dwarf"
                        | "objects"
                        | "pdb"
                        | "profile"
                        | "import"
                ) {
                    return Err(invalid("invalid cache artifact name"));
                }
                let size = fields["size"]
                    .as_u64()
                    .ok_or_else(|| invalid("missing cache size"))?;
                if size > remaining {
                    return Err(invalid("cache artifact is too large"));
                }
                remaining -= size;
                let bytes = read_regular(&self.root.join(key).join(name), size)?;
                let mut hash = Sha256::new();
                hash.update(&bytes);
                if bytes.len() as u64 != size
                    || fields["sha256"].as_str() != Some(hash.hex().as_str())
                {
                    return Err(invalid("cache artifact checksum mismatch"));
                }
                let mode = fields["mode"]
                    .as_u64()
                    .filter(|mode| *mode <= 0o777)
                    .ok_or_else(|| invalid("invalid cache file permissions"))?
                    as u32;
                result.insert(name.clone(), CachedFile { bytes, mode });
            }
            let messages = metadata["messages"]
                .as_array()
                .ok_or_else(|| invalid("missing cached diagnostics"))?
                .iter()
                .map(|message| {
                    message
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| invalid("invalid cached diagnostic"))
                })
                .collect::<io::Result<_>>()?;
            Ok(CachedArtifact {
                files: result,
                messages,
            })
        };
        let artifact = match load() {
            Ok(value) => value,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let used = metadata["last_used_unix_ms"].as_u64().unwrap_or(0);
        let due = (self.touch_ms == 0 || now_ms().saturating_sub(used) >= self.touch_ms)
            .then_some(metadata);
        Ok(Some((artifact, due)))
    }

    /// Where the cache keeps the `artifact` of the entry `key`. The file is written once, when the entry is stored,
    /// and its modification time never changes after that ([`touch`](Self::touch) replaces the metadata alone), which
    /// a debug map that names the file depends on (PB23).
    pub(crate) fn artifact_path(&self, key: &str) -> PathBuf {
        self.root.join(key).join("artifact")
    }

    /// Takes the entry `key` out of the cache, so that the next [`store`](Self::store) of the key writes it again.
    pub(crate) fn remove(&self, key: &str) -> io::Result<()> {
        if !key_name(key) {
            return Err(invalid("invalid build cache key"));
        }
        let temporary = stage(&self.root)?;
        match fs::rename(self.root.join(key), temporary.path.join("removed")) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// Writes the time of use into the metadata that [`read`](Self::read) returned.
    pub(crate) fn touch(&self, key: &str, mut metadata: Value) -> io::Result<()> {
        metadata["last_used_unix_ms"] = json!(now_ms());
        let temporary = stage(&self.root)?;
        let staged = temporary.path.join("metadata.json");
        fs::write(&staged, serde_json::to_vec(&metadata)?)?;
        fs::rename(staged, self.root.join(key).join("metadata.json"))
    }

    pub(crate) fn store(
        &self,
        key: &str,
        paths: &BTreeMap<String, PathBuf>,
        messages: &[String],
    ) -> io::Result<()> {
        if self.store_entry(key, paths, messages)? {
            let _ = self.evict_if_due(EVICT_INTERVAL_MS);
        }
        Ok(())
    }

    /// [`store`](Self::store) without the cleanup, which a caller that stores many entries runs once at the end.
    /// `false` when another process holds the entry or it is there already.
    pub(crate) fn store_entry(
        &self,
        key: &str,
        paths: &BTreeMap<String, PathBuf>,
        messages: &[String],
    ) -> io::Result<bool> {
        if !key_name(key) {
            return Err(invalid("invalid build cache key"));
        }
        self.store_files(key, &read_files(paths)?, messages)
    }

    /// [`store_entry`](Self::store_entry) for files that [`read_files`] has read already.
    pub(crate) fn store_files(
        &self,
        key: &str,
        files: &BTreeMap<String, CachedFile>,
        messages: &[String],
    ) -> io::Result<bool> {
        if !key_name(key) {
            return Err(invalid("invalid build cache key"));
        }
        let lock = self.root.join(format!(".lock-{key}"));
        let open_lock = || {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock)
        };
        match open_lock() {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if !is_stale_lock(&lock, SystemTime::now()) {
                    return Ok(false);
                }
                match fs::remove_file(&lock) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => return Ok(false),
                }
                match open_lock() {
                    Ok(_) => {}
                    Err(error) if is_lock_contended(&error) => return Ok(false),
                    Err(error) => return Err(error),
                }
            }
            Err(error) if is_lock_contended(&error) => return Ok(false),
            Err(error) => return Err(error),
        }
        let _lock = CacheLock(lock);
        if self.read(key)?.is_some() {
            return Ok(false);
        }
        let temporary = stage(&self.root)?;
        let entry = temporary.path.join("entry");
        fs::create_dir(&entry)?;
        let mut described = serde_json::Map::new();
        for (name, file) in files {
            if !matches!(
                name.as_str(),
                "artifact"
                    | "traps"
                    | "overflow"
                    | "dwarf"
                    | "objects"
                    | "pdb"
                    | "profile"
                    | "import"
            ) {
                return Err(invalid("invalid cache artifact name"));
            }
            let mut hash = Sha256::new();
            hash.update(&file.bytes);
            described.insert(
                name.clone(),
                json!({ "size": file.bytes.len(), "sha256": hash.hex(), "mode": file.mode }),
            );
            fs::write(entry.join(name), &file.bytes)?;
        }
        let metadata = json!({ "format": FORMAT, "key": key, "files": described, "messages": messages, "created_unix_ms": now_ms(), "last_used_unix_ms": now_ms() });
        let bytes = serde_json::to_vec(&metadata)?;
        if bytes.len() > 1024 * 1024 {
            return Err(invalid("cache metadata exceeds 1 MiB"));
        }
        fs::write(entry.join("metadata.json"), bytes)?;
        let destination = self.root.join(key);
        if destination.exists() && self.read(key)?.is_none() {
            match fs::rename(&destination, temporary.path.join("previous")) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) if self.read(key)?.is_some() => return Ok(false),
                Err(error) if is_lock_contended(&error) => return Ok(false),
                Err(error) => return Err(error),
            }
        }
        match fs::rename(entry, &destination) {
            Ok(()) => {}
            Err(_) if self.read(key)?.is_some() => {}
            Err(error) if is_lock_contended(&error) => return Ok(false),
            Err(error) => return Err(error),
        }
        Ok(true)
    }

    /// [`evict`](Self::evict), unless a cleanup of this cache ran less than `interval_ms` ago.
    pub(crate) fn evict_if_due(&self, interval_ms: u64) -> io::Result<()> {
        let marker = self.root.join(EVICTED);
        let due = fs::metadata(&marker)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_none_or(|age| age.as_millis() >= u128::from(interval_ms));
        if !due {
            return Ok(());
        }
        let start = read_evict_cursor(&marker);
        // Refresh `.evicted`'s mtime to claim this cleanup turn while preserving the bucket cursor.
        write_evict_cursor(&marker, start)?;
        let summary = self.evict_at(now_ms(), start)?;
        write_evict_cursor(&marker, summary.next_start)?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn evict(&self) -> io::Result<()> {
        let marker = self.root.join(EVICTED);
        let start = read_evict_cursor(&marker);
        let summary = self.evict_at(now_ms(), start)?;
        write_evict_cursor(&marker, summary.next_start)?;
        Ok(())
    }

    /// Runs one windowed cleanup turn at synthetic time `now_ms`, starting from key prefix bucket
    /// `start` (0x00..=0xff), without reading `metadata.json` (PB51).
    fn evict_at(&self, now_ms: u64, start: u8) -> io::Result<EvictSummary> {
        let mut keys = Vec::new();
        let mut locks = Vec::new();
        let mut staging = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(key) = name.to_str() else {
                continue;
            };
            if key_name(key) {
                let bucket = u8::from_str_radix(&key[..2], 16).unwrap_or(0);
                keys.push((bucket, entry, key.to_owned()));
            } else if key.strip_prefix(".lock-").is_some_and(key_name) {
                locks.push(key.to_owned());
            } else if key.starts_with(".tsuzuri-") && key != ".tsuzuri-cache" {
                staging.push(key.to_owned());
            }
        }

        let n = keys.len();
        let (window_start, window_end, next_start) = if n <= self.scan_entries {
            (0u16, 256u16, 0u8)
        } else {
            let k = (256u128 * (self.scan_entries as u128))
                .div_ceil(n as u128)
                .clamp(1, 256) as u16;
            let s = u16::from(start);
            let end = (s + k).min(256);
            let next = if end >= 256 { 0 } else { end as u8 };
            (s, end, next)
        };
        let window_buckets = window_end - window_start;
        let window_budget =
            ((u128::from(self.max_bytes) * u128::from(window_buckets)) / 256) as u64;

        let mut stat_entries = 0usize;
        let mut window_entries = Vec::new();
        let mut window_total = 0u64;
        for (bucket, entry, key) in keys {
            let bucket_u16 = u16::from(bucket);
            if bucket_u16 < window_start || bucket_u16 >= window_end {
                continue;
            }
            stat_entries += 1;
            let file_type = match entry.file_type() {
                Ok(ft) => ft,
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound || is_path_contended(&error) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            let path = entry.path();
            let (size, used) = if file_type.is_dir() && !file_type.is_symlink() {
                let used = match fs::symlink_metadata(path.join("metadata.json")) {
                    Ok(meta) => modified_unix_ms(&meta)?,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        match fs::symlink_metadata(&path) {
                            Ok(meta) => modified_unix_ms(&meta)?,
                            Err(error)
                                if error.kind() == io::ErrorKind::NotFound
                                    || is_path_contended(&error) =>
                            {
                                continue;
                            }
                            Err(error) => return Err(error),
                        }
                    }
                    Err(error) if is_path_contended(&error) => continue,
                    Err(error) => return Err(error),
                };
                let mut size = 0u64;
                for &file_name in self.size_files {
                    if let Ok(meta) = fs::symlink_metadata(path.join(file_name))
                        && meta.is_file()
                        && !meta.file_type().is_symlink()
                    {
                        size = size.saturating_add(meta.len());
                    }
                }
                (size, used)
            } else {
                let meta = match fs::symlink_metadata(&path) {
                    Ok(meta) => meta,
                    Err(error)
                        if error.kind() == io::ErrorKind::NotFound || is_path_contended(&error) =>
                    {
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                (0, modified_unix_ms(&meta)?)
            };
            window_total = window_total.saturating_add(size);
            window_entries.push((used, key, size));
        }

        let mut removed = 0usize;
        locks.sort();
        for name in locks {
            if removed >= self.remove_entries {
                break;
            }
            let path = self.root.join(&name);
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound || is_path_contended(&error) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            let modified = modified_unix_ms(&meta).unwrap_or(now_ms);
            if meta.is_file() && !meta.file_type().is_symlink() {
                // GA18: reclaim regular `.lock-<key>` files older than `STALE_LOCK_MS` on every cleanup turn.
                if now_ms.saturating_sub(modified) >= STALE_LOCK_MS {
                    match fs::remove_file(&path) {
                        Ok(()) => removed += 1,
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        Err(_) => {}
                    }
                }
            } else if now_ms.saturating_sub(modified) > self.max_age_ms {
                let temporary = stage(&self.root)?;
                match fs::rename(&path, temporary.path.join("expired")) {
                    Ok(()) => removed += 1,
                    Err(error)
                        if error.kind() == io::ErrorKind::NotFound || is_path_contended(&error) => {
                    }
                    Err(error) => return Err(error),
                }
            }
        }

        staging.sort();
        for name in staging {
            if removed >= self.remove_entries {
                break;
            }
            let path = self.root.join(&name);
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound || is_path_contended(&error) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            let modified = modified_unix_ms(&meta).unwrap_or(now_ms);
            if now_ms.saturating_sub(modified) > self.max_age_ms {
                let temporary = stage(&self.root)?;
                match fs::rename(&path, temporary.path.join("expired")) {
                    Ok(()) => removed += 1,
                    Err(error)
                        if error.kind() == io::ErrorKind::NotFound || is_path_contended(&error) => {
                    }
                    Err(error) => return Err(error),
                }
            }
        }

        window_entries.sort();
        for (used, key, size) in window_entries {
            if removed >= self.remove_entries {
                break;
            }
            if window_total <= window_budget && now_ms.saturating_sub(used) <= self.max_age_ms {
                break;
            }
            let temporary = stage(&self.root)?;
            match fs::rename(self.root.join(key), temporary.path.join("expired")) {
                Ok(()) => {
                    window_total = window_total.saturating_sub(size);
                    removed += 1;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    window_total = window_total.saturating_sub(size);
                }
                Err(error) if is_path_contended(&error) => {}
                Err(error) => return Err(error),
            }
        }
        if self.prune_thinlto {
            prune_distributed_thinlto(
                &self.root.join("thinlto"),
                DIST_THINLTO_MAX_BYTES,
                self.max_age_ms,
            );
        }
        Ok(EvictSummary {
            stat_entries,
            removed,
            next_start,
        })
    }
}

fn modified_unix_ms(metadata: &fs::Metadata) -> io::Result<u64> {
    Ok(metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64)
}

fn parse_evict_cursor(text: &str) -> u8 {
    let trimmed = text.trim();
    if trimmed.len() == 2 {
        u8::from_str_radix(trimmed, 16).unwrap_or(0)
    } else {
        0
    }
}

fn read_evict_cursor(marker: &Path) -> u8 {
    fs::read_to_string(marker)
        .ok()
        .map_or(0, |text| parse_evict_cursor(&text))
}

fn write_evict_cursor(marker: &Path, start: u8) -> io::Result<()> {
    fs::write(marker, format!("{start:02x}"))
}

const ROUND: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buffered: usize,
    length: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: [0; 64],
            buffered: 0,
            length: 0,
        }
    }

    pub fn update(&mut self, mut bytes: &[u8]) {
        self.length = self.length.wrapping_add(bytes.len() as u64);
        if self.buffered != 0 {
            let count = bytes.len().min(64 - self.buffered);
            self.buffer[self.buffered..self.buffered + count].copy_from_slice(&bytes[..count]);
            self.buffered += count;
            bytes = &bytes[count..];
            if self.buffered != 64 {
                return;
            }
            let block = self.buffer;
            self.compress(&block);
            self.buffered = 0;
        }
        while bytes.len() >= 64 {
            self.compress(bytes[..64].try_into().unwrap());
            bytes = &bytes[64..];
        }
        self.buffer[..bytes.len()].copy_from_slice(bytes);
        self.buffered = bytes.len();
    }

    pub fn field(&mut self, tag: &str, bytes: &[u8]) {
        self.update(&(tag.len() as u64).to_le_bytes());
        self.update(tag.as_bytes());
        self.update(&(bytes.len() as u64).to_le_bytes());
        self.update(bytes);
    }

    pub fn field_chunks(&mut self, tag: &str, chunks: &[&str]) {
        self.update(&(tag.len() as u64).to_le_bytes());
        self.update(tag.as_bytes());
        let total: u64 = chunks.iter().map(|chunk| chunk.len() as u64).sum();
        self.update(&total.to_le_bytes());
        for chunk in chunks {
            self.update(chunk.as_bytes());
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut words = [0u32; 64];
        let mut i = 0;
        while i < 16 {
            let base = i * 4;
            words[i] = u32::from_be_bytes([
                block[base],
                block[base + 1],
                block[base + 2],
                block[base + 3],
            ]);
            i += 1;
        }
        for index in 16..64 {
            let low = words[index - 15].rotate_right(7)
                ^ words[index - 15].rotate_right(18)
                ^ (words[index - 15] >> 3);
            let high = words[index - 2].rotate_right(17)
                ^ words[index - 2].rotate_right(19)
                ^ (words[index - 2] >> 10);
            words[index] = words[index - 16]
                .wrapping_add(low)
                .wrapping_add(words[index - 7])
                .wrapping_add(high);
        }
        // The eight working variables stay in registers instead of an array rotated each round.
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (word, round) in words.into_iter().zip(ROUND) {
            let sigma = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ (!e & g);
            let first = h
                .wrapping_add(sigma)
                .wrapping_add(choose)
                .wrapping_add(round)
                .wrapping_add(word);
            let sigma = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let second = sigma.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(first);
            d = c;
            c = b;
            b = a;
            a = first.wrapping_add(second);
        }
        for (state, value) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *state = state.wrapping_add(value);
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let bits = self.length.wrapping_mul(8);
        self.update(&[0x80]);
        let padding = if self.buffered <= 56 {
            56 - self.buffered
        } else {
            120 - self.buffered
        };
        self.update(&[0; 64][..padding]);
        self.update(&bits.to_be_bytes());
        let mut output = [0; 32];
        for (word, bytes) in self.state.iter().zip(output.chunks_exact_mut(4)) {
            bytes.copy_from_slice(&word.to_be_bytes());
        }
        output
    }

    pub fn hex(self) -> String {
        self.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

pub fn file_digest(path: &Path) -> io::Result<[u8; 32]> {
    // A resident process remembers a digest while the stamp of its file is the same, and then does not open the file.
    let started = crate::resident::clock();
    let stamp = started
        .and_then(|_| std::fs::metadata(path).ok())
        .map(|metadata| crate::resident::FileStamp::from_metadata(&metadata));
    if let Some(stamp) = &stamp
        && let Some(digest) = crate::resident::cached_digest(path, stamp)
    {
        return Ok(digest);
    }
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    let digest = loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break hash.finalize();
        }
        hash.update(&buffer[..count]);
    };
    if let (Some(started), Some(stamp)) = (started, stamp) {
        crate::resident::remember_digest(path, stamp, started, digest);
    }
    Ok(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_that_stays_keys_its_builds_by_the_compiler_that_it_started_from() {
        use crate::resident::{ResidentState, Scope};
        // The digest that was taken before the file was replaced is the one that goes into a key.
        let mut state = ResidentState::pinned_to([9; 32]).with_compiler_digest([7; 32]);
        {
            let _scope = Scope::enter(&mut state);
            assert_eq!(compiler_digest().unwrap(), [7; 32]);
        }
        // A process whose file was replaced before the first key has no digest of its image, and
        // the file at the path is not hashed in its place.
        let mut state = ResidentState::pinned_to([9; 32]);
        let _scope = Scope::enter(&mut state);
        let error = compiler_digest().unwrap_err();
        assert!(error.to_string().contains("was replaced"), "{error}");
    }

    #[test]
    fn plain_path_removes_the_verbatim_prefix_of_drive_and_share_paths() {
        assert_eq!(
            plain_path(r"\\?\C:\work\tmp").as_deref(),
            Some(r"C:\work\tmp")
        );
        assert_eq!(
            plain_path(r"\\?\UNC\server\share\tmp").as_deref(),
            Some(r"\\server\share\tmp")
        );
        assert_eq!(plain_path(r"C:\work\tmp"), None);
        assert_eq!(plain_path(r"\\server\share\tmp"), None);
        assert_eq!(plain_path("/work/tmp"), None);
    }

    /// The administrative share of the system drive is a UNC path that every Windows machine can reach;
    /// a machine that does not offer it skips the check.
    #[cfg(windows)]
    #[test]
    fn real_path_names_a_share_without_the_verbatim_prefix() {
        let Some(system) = std::env::var_os("SystemRoot") else {
            return;
        };
        let system = system.to_string_lossy().into_owned();
        let Some((drive, rest)) = system.split_once(":\\") else {
            return;
        };
        let share = format!(r"\\localhost\{drive}$\{rest}");
        let Ok(canonical) = fs::canonicalize(&share) else {
            return;
        };
        assert!(
            canonical.to_string_lossy().starts_with(r"\\?\UNC\"),
            "{canonical:?}"
        );
        assert_eq!(
            real_path(Path::new(&share)).unwrap().to_string_lossy(),
            share
        );
    }

    #[test]
    fn cache_checks_content_partial_entries_races_and_eviction() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("cache");
        let cache = BuildCache::open(&root).unwrap();
        let source = temporary.path.join("source");
        fs::write(&source, b"artifact").unwrap();
        let mut hash = Sha256::new();
        hash.field("input", b"first");
        let key = hash.hex();
        let paths = BTreeMap::from([("artifact".into(), source)]);
        cache.store(&key, &paths, &["message".into()]).unwrap();
        let loaded = cache.load(&key).unwrap().unwrap();
        assert_eq!(loaded.files["artifact"].bytes, b"artifact");
        assert_eq!(loaded.messages, ["message"]);
        fs::write(root.join(&key).join("artifact"), b"corrupt!").unwrap();
        assert!(cache.load(&key).unwrap().is_none());
        fs::remove_file(root.join(&key).join("metadata.json")).unwrap();
        assert!(cache.load(&key).unwrap().is_none());
        std::thread::scope(|scope| {
            let mut threads = Vec::new();
            for _ in 0..8 {
                threads.push(scope.spawn(|| cache.store(&key, &paths, &[])));
            }
            for thread in threads {
                thread.join().unwrap().unwrap();
            }
        });
        assert_eq!(
            cache.load(&key).unwrap().unwrap().files["artifact"].bytes,
            b"artifact"
        );
        let tiny = BuildCache {
            max_bytes: 0,
            ..cache
        };
        tiny.evict().unwrap();
        assert!(tiny.load(&key).unwrap().is_none());
        fs::write(root.join("do-not-delete"), b"user file").unwrap();
        tiny.evict().unwrap();
        assert!(root.join("do-not-delete").exists());

        // PB51 / G34: entries vanishing concurrently during `evict` must be skipped without error.
        let mut race_keys = Vec::new();
        for index in 0..32u32 {
            let mut h = Sha256::new();
            h.field("evict-remove-race", &index.to_le_bytes());
            let k = h.hex();
            tiny.store_entry(&k, &paths, &[]).unwrap();
            race_keys.push(k);
        }
        std::thread::scope(|scope| {
            let remover = scope.spawn(|| {
                for k in &race_keys {
                    // On Windows NTFS, `rename` in `remove` can report contention when `evict`
                    // concurrently accesses or renames the same entry.
                    match tiny.remove(k) {
                        Ok(()) => {}
                        Err(error) if is_path_contended(&error) => {}
                        Err(error) => panic!("unexpected remove error: {error}"),
                    }
                }
            });
            for _ in 0..4 {
                tiny.evict().unwrap();
            }
            remover.join().unwrap();
        });
    }

    #[test]
    fn sidecars_round_trip_and_unknown_names_are_refused() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let cache = BuildCache::open(&temporary.path.join("cache")).unwrap();
        let file = |name: &str| {
            let path = temporary.path.join(name);
            fs::write(&path, name).unwrap();
            path
        };
        // A Windows `-g` build caches its PDB beside the executable (G16), as macOS caches DWARF, an
        // instrumented WebAssembly module caches its profile writer (PR07), and a WebAssembly module
        // with the overflow report its side table (A23).
        for sidecars in [
            &["traps", "dwarf"][..],
            &["traps", "pdb"],
            &["traps", "import", "pdb"],
            &["traps", "profile"],
            &["traps", "overflow", "profile"],
            // PB23: a macOS `--debug-map` executable caches the record of its objects in the place of the DWARF.
            &["traps", "objects"],
        ] {
            let mut hash = Sha256::new();
            hash.field("sidecars", sidecars.join(",").as_bytes());
            let key = hash.hex();
            let mut paths = BTreeMap::from([("artifact".to_owned(), file("artifact"))]);
            for &name in sidecars {
                paths.insert(name.to_owned(), file(name));
            }
            cache.store(&key, &paths, &[]).unwrap();
            let loaded = cache.load(&key).unwrap().unwrap();
            assert!(loaded.files.keys().eq(paths.keys()));
            for &name in sidecars {
                assert_eq!(loaded.files[name].bytes, name.as_bytes());
            }
            // The artifact of an entry stays the file that it was stored as, and a removed entry is stored again.
            let artifact = cache.artifact_path(&key);
            assert_eq!(fs::read(&artifact).unwrap(), b"artifact");
            let stored = fs::metadata(&artifact).unwrap().modified().unwrap();
            assert!(!cache.store_entry(&key, &paths, &[]).unwrap());
            cache.load(&key).unwrap().unwrap();
            assert_eq!(fs::metadata(&artifact).unwrap().modified().unwrap(), stored);
            cache.remove(&key).unwrap();
            assert!(cache.load(&key).unwrap().is_none());
            cache.remove(&key).unwrap();
            assert!(cache.store_entry(&key, &paths, &[]).unwrap());
        }
        assert!(cache.remove("other").is_err());
        let paths = BTreeMap::from([
            ("artifact".to_owned(), file("artifact")),
            ("other".to_owned(), file("other")),
        ]);
        let error = cache.store(&"0".repeat(64), &paths, &[]).unwrap_err();
        assert_eq!(error.to_string(), "invalid cache artifact name");
    }

    #[test]
    fn eviction_keeps_the_marker_and_the_package_store() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("cache");
        let cache = BuildCache::open(&root).unwrap();
        fs::create_dir_all(root.join("packages/git/package")).unwrap();
        fs::create_dir_all(root.join("thinlto")).unwrap();
        fs::write(root.join("thinlto/dt-sample.o"), b"cached").unwrap();
        // The marker is written once, so it is older than the age limit after a month.
        fs::OpenOptions::new()
            .write(true)
            .open(root.join(".tsuzuri-cache"))
            .unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(31 * 24 * 60 * 60))
            .unwrap();
        cache.evict().unwrap();
        assert!(root.join(".tsuzuri-cache").is_file());
        assert!(root.join("packages/git/package").is_dir());
        assert!(root.join("thinlto/dt-sample.o").is_file());
        BuildCache::open(&root).unwrap();
    }

    #[test]
    fn lto_mode_separates_thin_keys_without_changing_default_full_debug_format() {
        use crate::driver::{BuildOptions, LtoMode};
        let default_opts = BuildOptions::default();
        assert!(!format!("{default_opts:?}").contains("lto:"));
        let thin_opts = BuildOptions {
            lto: LtoMode::Thin,
            ..default_opts
        };
        assert!(format!("{thin_opts:?}").contains("lto: Thin"));
    }

    #[test]
    fn distributed_thinlto_pruning_enforces_size_and_age_limits_and_incomplete_identity_bypasses_memo()
     {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let thinlto = temporary.path.join("thinlto");
        fs::create_dir_all(&thinlto).unwrap();
        let old = thinlto.join("dt-old.o");
        let newer = thinlto.join("dt-new.o");
        let stale_tmp = thinlto.join("dt-abc.o.tmp.123.0");
        fs::write(&old, vec![0u8; 600]).unwrap();
        fs::write(&newer, vec![0u8; 600]).unwrap();
        fs::write(&stale_tmp, b"partial").unwrap();
        let two_hours_ago = SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
        fs::OpenOptions::new()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(two_hours_ago)
            .unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&stale_tmp)
            .unwrap()
            .set_modified(two_hours_ago)
            .unwrap();
        prune_distributed_thinlto(&thinlto, 800, 7 * 24 * 3600 * 1000);
        assert!(!old.exists(), "oldest dt-*.o should be evicted over cap");
        assert!(newer.is_file(), "newest dt-*.o within cap must remain");
        assert!(
            !stale_tmp.exists(),
            "stale .tmp staging file must be cleaned"
        );

        // `field_chunks` hashes identically to `field` on the concatenated text.
        let mut h1 = Sha256::new();
        h1.field("ir", b"hello world!");
        let mut h2 = Sha256::new();
        h2.field_chunks("ir", &["hello ", "", "world!"]);
        assert_eq!(h1.hex(), h2.hex());

        // An incomplete bundled `ToolIdentity` (`hash_into() == false`) must bypass memoization.
        let incomplete = ToolIdentity::with_fingerprint(
            vec![("bundled-resources", Vec::new())],
            temporary.path.clone(),
            None,
        );
        let mut calls = 0usize;
        for cpu in ["cpu-a", "cpu-b"] {
            let got = memoized_target_attributes(Some(&incomplete), &[], || {
                calls += 1;
                Ok(crate::driver::lto::TargetAttributes::new(cpu, None, None))
            })
            .unwrap();
            assert_eq!(got.cpu(), cpu);
        }
        assert_eq!(calls, 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_runs_under_the_name_it_is_found_by_not_the_file_behind_a_link() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let bin = fs::canonicalize(&temporary.path).unwrap();
        fs::write(bin.join("lld"), b"multi-call").unwrap();
        std::os::unix::fs::symlink("lld", bin.join("wasm-ld")).unwrap();
        let search = std::env::join_paths([bin.join("missing"), bin.clone()]).unwrap();
        let invoked = invoked_path_in("wasm-ld".as_ref(), &search).unwrap();
        assert_eq!(invoked, bin.join("wasm-ld"));
        assert_eq!(real_path(&invoked).unwrap(), bin.join("lld"));
        // A path is kept as it is, and a missing tool is an error.
        assert_eq!(
            invoked_path_in(bin.join("wasm-ld").as_os_str(), "".as_ref()).unwrap(),
            bin.join("wasm-ld")
        );
        assert!(invoked_path_in("nothing-here".as_ref(), &search).is_err());
    }

    #[test]
    fn shared_library_keys_follow_the_file_name() {
        use crate::driver::{BuildOptions, Emit};
        let key = |emit, output: &str| {
            let mut hash = Sha256::new();
            let options = BuildOptions {
                emit,
                ..BuildOptions::default()
            };
            hash_output_path(&mut hash, options, Path::new(output)).unwrap();
            hash.hex()
        };
        // The install name and the soname are the file name, so another name needs another build.
        assert_ne!(
            key(Emit::Shared, "one/libfoo.dylib"),
            key(Emit::Shared, "one/libbar.dylib")
        );
        assert_eq!(
            key(Emit::Shared, "one/libfoo.dylib"),
            key(Emit::Shared, "two/libfoo.dylib")
        );
        assert_eq!(
            key(Emit::Object, "one/foo.o"),
            key(Emit::Object, "two/bar.o")
        );
        assert_eq!(
            key(Emit::Executable, "one/foo"),
            key(Emit::Executable, "two/bar")
        );
    }

    #[test]
    fn sha256_nist_vectors_and_streaming_boundaries() {
        for (source, expected) in [
            (
                "".to_owned(),
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                "abc".to_owned(),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq".to_owned(),
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            ),
            (
                "a".repeat(1000000),
                "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
            ),
        ] {
            for chunk in [1, 55, 56, 63, 64, 65, 4096] {
                let mut hash = Sha256::new();
                for part in source.as_bytes().chunks(chunk) {
                    hash.update(part);
                }
                assert_eq!(hash.hex(), expected, "chunk {chunk}");
            }
        }
        let mut first = Sha256::new();
        first.field("source", b"ab");
        first.field("source", b"c");
        let mut second = Sha256::new();
        second.field("source", b"a");
        second.field("source", b"bc");
        assert_ne!(first.finalize(), second.finalize());
    }
    #[test]
    fn runtime_keys_follow_contents_flags_and_tool_identity() {
        let identity = ToolIdentity::new(
            vec![
                ("tool-binary", vec![1]),
                ("native-cpu-features", b"cpu-a".to_vec()),
            ],
            None,
        );
        let args = vec!["-O0".into(), "-fPIC".into()];
        let key = runtime_key("numeric", b"source", &args, &identity).unwrap();
        assert_eq!(
            key,
            runtime_key("numeric", b"source", &args, &identity).unwrap()
        );
        assert_ne!(
            key,
            runtime_key("math", b"source", &args, &identity).unwrap()
        );
        assert_ne!(
            key,
            runtime_key("numeric", b"changed", &args, &identity).unwrap()
        );
        for changed in [
            vec!["-O3".into(), "-fPIC".into()],
            vec!["-O0".into(), "--target=wasm32-unknown-unknown".into()],
            vec!["-O0".into(), "-msimd128".into()],
            vec!["-fPIC".into(), "-O0".into()],
            vec!["-O0".into(), "--sysroot=other".into()],
        ] {
            assert_ne!(
                key,
                runtime_key("numeric", b"source", &changed, &identity).unwrap()
            );
        }
        for identity in [
            ToolIdentity::new(
                vec![
                    ("tool-binary", vec![2]),
                    ("native-cpu-features", b"cpu-a".to_vec()),
                ],
                None,
            ),
            ToolIdentity::new(
                vec![
                    ("tool-binary", vec![1]),
                    ("native-cpu-features", b"cpu-b".to_vec()),
                ],
                None,
            ),
        ] {
            assert_ne!(
                key,
                runtime_key("numeric", b"source", &args, &identity).unwrap()
            );
        }
    }

    #[test]
    fn bundled_resource_identity_hashes_unlisted_files_and_excludes_generated_files() {
        let root = std::env::temp_dir().join(format!(
            "tsuzuri-resource-fingerprint-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let sdk_file = root.join("include/stdint.h");
        let compiler = root
            .join("bin")
            .join(format!("tsuzuri{}", std::env::consts::EXE_SUFFIX));
        let runtime_manifest = root.join("share/runtime/manifest.json");
        fs::create_dir_all(sdk_file.parent().unwrap()).unwrap();
        fs::create_dir_all(compiler.parent().unwrap()).unwrap();
        fs::create_dir_all(runtime_manifest.parent().unwrap()).unwrap();
        fs::write(&sdk_file, b"old sdk").unwrap();
        fs::write(&compiler, b"old compiler").unwrap();
        fs::write(&runtime_manifest, b"old runtime").unwrap();
        fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&json!({
                "files": [
                    {"path": format!("bin/tsuzuri{}", std::env::consts::EXE_SUFFIX)},
                    {"path": "include/stdint.h"},
                    {"path": "share/runtime/manifest.json"}
                ]
            }))
            .unwrap(),
        )
        .unwrap();
        let identity = || {
            ToolIdentity::new(
                vec![("tool-binary", vec![1]), ("bundled-resources", Vec::new())],
                Some(root.clone()),
            )
        };
        let fingerprint = bundled_resource_fingerprint(&root).unwrap();
        let initial = identity();
        assert!(initial.matches_bundled_resources(&fingerprint));
        let args = ["-O0".into()];
        let key = runtime_key("native-c", b"source", &args, &initial).unwrap();

        fs::write(&compiler, b"new compiler").unwrap();
        fs::write(&runtime_manifest, b"new runtime").unwrap();
        assert!(identity().matches_bundled_resources(&fingerprint));

        let unlisted_file = root.join("include/extra.h");
        fs::write(&unlisted_file, b"new sdk input").unwrap();
        let added_resource = identity();
        assert!(!added_resource.matches_bundled_resources(&fingerprint));
        assert_ne!(
            key,
            runtime_key("native-c", b"source", &args, &added_resource).unwrap()
        );
        fs::remove_file(unlisted_file).unwrap();

        fs::write(&sdk_file, b"new sdk").unwrap();
        let changed_resource = identity();
        assert!(!changed_resource.matches_bundled_resources(&fingerprint));
        assert_ne!(
            key,
            runtime_key("native-c", b"source", &args, &changed_resource).unwrap()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn build_key_tracks_windows_resource_bytes_without_changing_builds_without_them() {
        use crate::check::ModuleOrigin;
        use crate::driver::{BuildOptions, Project, SourceFile};
        let project = Project {
            sources: vec![SourceFile {
                path: PathBuf::from("Main.tz"),
                relative_path: PathBuf::from("Main.tz"),
                name: "Main".into(),
                text: "42\n".into(),
                origin: ModuleOrigin::User,
                package: None,
                namespace: String::new(),
                edition: crate::syntax::Edition::LATEST,
            }],
            manifests: Vec::new(),
            root: 0,
            root_package: None,
            wasm: Default::default(),
            native: Default::default(),
            capabilities: None,
            windows: Default::default(),
            macos: Default::default(),
            archive_files: Default::default(),
            archives: Default::default(),
            packages: Default::default(),
            target: crate::target::TargetProfile::host(),
            cache_target: None,
            inactive: Vec::new(),
            orphan_as_dependency: false,
        };
        let options = BuildOptions::default();
        let links = crate::driver::LinkInputs::default();
        let out = Path::new("app.exe");
        let without = build_key(
            &project, options, "build", "; ir", out, &links, None, None, None, None,
        )
        .unwrap();
        let res_a = build_key(
            &project,
            options,
            "build",
            "; ir",
            out,
            &links,
            None,
            None,
            None,
            Some(&[1, 2, 3]),
        )
        .unwrap();
        let res_b = build_key(
            &project,
            options,
            "build",
            "; ir",
            out,
            &links,
            None,
            None,
            None,
            Some(&[1, 2, 4]),
        )
        .unwrap();
        assert_ne!(without, res_a);
        assert_ne!(res_a, res_b);
        assert_eq!(
            res_a,
            build_key(
                &project,
                options,
                "build",
                "; ir",
                out,
                &links,
                None,
                None,
                None,
                Some(&[1, 2, 3]),
            )
            .unwrap()
        );
    }

    #[test]
    fn strip_verbatim_path_removes_windows_prefixes_without_requiring_existence() {
        assert_eq!(
            strip_verbatim_path(Path::new(r"\\?\C:\nonexistent\prof")),
            PathBuf::from(r"C:\nonexistent\prof")
        );
        assert_eq!(
            strip_verbatim_path(Path::new(r"\\?\UNC\server\share\prof")),
            PathBuf::from(r"\\server\share\prof")
        );
        assert_eq!(
            strip_verbatim_path(Path::new("/tmp/plain/prof")),
            PathBuf::from("/tmp/plain/prof")
        );
    }

    #[test]
    fn unit_key_prefix_and_thinlto_subdir_follow_profile_digest() {
        let clang = ToolIdentity::new(vec![("tool-path", b"/usr/bin/clang".to_vec())], None);
        let args_a = [
            std::ffi::OsString::from("-O3"),
            std::ffi::OsString::from("-flto=thin"),
            std::ffi::OsString::from("-fprofile-use=/tmp/run-1/profile.profdata"),
        ];
        let args_b = [
            std::ffi::OsString::from("-O3"),
            std::ffi::OsString::from("-flto=thin"),
            std::ffi::OsString::from("-fprofile-use=/tmp/run-2/profile.profdata"),
        ];
        let digest_a = [0xAAu8; 32];
        let digest_b = [0xBBu8; 32];
        // Volatile temp paths with the same profile digest yield the same unit key prefix.
        assert_eq!(
            unit_key_prefix(&args_a, &clang, Some(("profile-use-sha256", &digest_a))),
            unit_key_prefix(&args_b, &clang, Some(("profile-use-sha256", &digest_a))),
        );
        // Different profile digests yield different unit key prefixes.
        assert_ne!(
            unit_key_prefix(&args_a, &clang, Some(("profile-use-sha256", &digest_a))),
            unit_key_prefix(&args_a, &clang, Some(("profile-use-sha256", &digest_b))),
        );
        // ThinLTO cache subdirectories isolate PGO profiles by SHA-256 and leave non-PGO unchanged.
        let root = Path::new("/cache");
        assert_eq!(thinlto_subdir(root, None), root.join("thinlto"));
        let use_a = thinlto_subdir(root, Some(("profile-use-sha256", &digest_a)));
        let use_b = thinlto_subdir(root, Some(("profile-use-sha256", &digest_b)));
        assert_eq!(
            use_a,
            root.join("thinlto")
                .join(format!("pgo-use-{}", "aa".repeat(16)))
        );
        assert_ne!(use_a, use_b);
        let gen_a = thinlto_subdir(root, Some(("profile-generate-dir", b"/prof-a")));
        let gen_b = thinlto_subdir(root, Some(("profile-generate-dir", b"/prof-b")));
        assert!(
            gen_a
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("pgo-gen-")
        );
        assert_ne!(gen_a, gen_b);
        assert_ne!(gen_a, use_a);
    }

    #[test]
    fn xcrun_shim_memo_signature_tracks_selection_and_leaves_non_shims_unchanged() {
        assert!(is_xcrun_shim_path(Path::new("/usr/bin/clang")));
        assert!(is_xcrun_shim_path(Path::new("/usr/bin/dsymutil")));
        assert!(!is_xcrun_shim_path(Path::new("/usr/local/bin/clang")));
        assert!(!is_xcrun_shim_path(Path::new("/opt/homebrew/bin/clang")));
        assert!(!is_xcrun_shim_path(Path::new("/usr/bin/sub/clang")));
        assert_eq!(
            is_xcrun_shim(Path::new("/usr/bin/clang")),
            cfg!(target_os = "macos")
        );

        let root = std::env::temp_dir().join(format!(
            "tsuzuri-ga17-sig-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let binary = root.join("clang");
        fs::write(&binary, b"\xcf\xfa\xed\xfehello").unwrap();

        // Non-shim signature is identical to the pre-GA17 layout (no xcrun fields added).
        let (non_shim_sig, _) =
            tool_memo_signature_with_xcrun("tool", &binary, &binary, false, None).unwrap();
        let inv_meta = fs::symlink_metadata(&binary).unwrap();
        let real_meta = fs::metadata(&binary).unwrap();
        let mut expected = Sha256::new();
        expected.field("format", &TOOL_MEMO_FORMAT.to_le_bytes());
        expected.field("kind", b"tool");
        expected.field("cpu-native", &[0]);
        hash_file_metadata(&mut expected, "invoked", &binary, &inv_meta).unwrap();
        hash_file_metadata(&mut expected, "real", &binary, &real_meta).unwrap();
        assert_eq!(non_shim_sig, expected.hex());
        // Direct call on a non-`/usr/bin/*` path matches `xcrun: None` on every OS.
        let (direct_sig, _) = tool_memo_signature("tool", &binary, &binary, false).unwrap();
        assert_eq!(direct_sig, non_shim_sig);

        let base = XcrunSelection {
            xcode_select_link: Some(PathBuf::from("/Library/Developer/CommandLineTools")),
            developer_dir: None,
            toolchains: None,
            sdkroot: None,
            toolchain_dirs: Vec::new(),
        };
        let sig_of = |sel: &XcrunSelection| {
            tool_memo_signature_with_xcrun("tool", &binary, &binary, false, Some(sel))
                .unwrap()
                .0
        };
        let base_sig = sig_of(&base);
        assert_ne!(base_sig, non_shim_sig);

        // Changing `/var/db/xcode_select_link` target (or removing it) changes the signature.
        let no_link = XcrunSelection {
            xcode_select_link: None,
            ..XcrunSelection {
                xcode_select_link: base.xcode_select_link.clone(),
                developer_dir: None,
                toolchains: None,
                sdkroot: None,
                toolchain_dirs: Vec::new(),
            }
        };
        let xcode_link = XcrunSelection {
            xcode_select_link: Some(PathBuf::from("/Applications/Xcode.app/Contents/Developer")),
            developer_dir: None,
            toolchains: None,
            sdkroot: None,
            toolchain_dirs: Vec::new(),
        };
        assert_ne!(base_sig, sig_of(&no_link));
        assert_ne!(base_sig, sig_of(&xcode_link));
        assert_ne!(sig_of(&no_link), sig_of(&xcode_link));

        // Unset vs empty vs distinct non-empty values for DEVELOPER_DIR, TOOLCHAINS, SDKROOT.
        let dev_empty = XcrunSelection {
            xcode_select_link: base.xcode_select_link.clone(),
            developer_dir: Some(std::ffi::OsString::new()),
            toolchains: None,
            sdkroot: None,
            toolchain_dirs: Vec::new(),
        };
        let dev_a = XcrunSelection {
            xcode_select_link: base.xcode_select_link.clone(),
            developer_dir: Some("/dev/a".into()),
            toolchains: None,
            sdkroot: None,
            toolchain_dirs: Vec::new(),
        };
        let dev_b = XcrunSelection {
            xcode_select_link: base.xcode_select_link.clone(),
            developer_dir: Some("/dev/b".into()),
            toolchains: None,
            sdkroot: None,
            toolchain_dirs: Vec::new(),
        };
        assert_ne!(base_sig, sig_of(&dev_empty));
        assert_ne!(sig_of(&dev_empty), sig_of(&dev_a));
        assert_ne!(sig_of(&dev_a), sig_of(&dev_b));

        let sdk_empty = XcrunSelection {
            xcode_select_link: base.xcode_select_link.clone(),
            developer_dir: None,
            toolchains: None,
            sdkroot: Some(std::ffi::OsString::new()),
            toolchain_dirs: Vec::new(),
        };
        let sdk_a = XcrunSelection {
            xcode_select_link: base.xcode_select_link.clone(),
            developer_dir: None,
            toolchains: None,
            sdkroot: Some("/sdk/a".into()),
            toolchain_dirs: Vec::new(),
        };
        assert_ne!(base_sig, sig_of(&sdk_empty));
        assert_ne!(sig_of(&sdk_empty), sig_of(&sdk_a));

        let tc_dir = root.join("Toolchains");
        let tc_empty = XcrunSelection {
            xcode_select_link: base.xcode_select_link.clone(),
            developer_dir: None,
            toolchains: Some(std::ffi::OsString::new()),
            sdkroot: None,
            toolchain_dirs: vec![tc_dir.clone()],
        };
        let tc_absent = XcrunSelection {
            xcode_select_link: base.xcode_select_link.clone(),
            developer_dir: None,
            toolchains: Some("com.example.tc".into()),
            sdkroot: None,
            toolchain_dirs: vec![tc_dir.clone()],
        };
        let sig_tc_absent = sig_of(&tc_absent);
        assert_ne!(base_sig, sig_of(&tc_empty));
        assert_ne!(sig_of(&tc_empty), sig_tc_absent);
        // Creating the toolchain directory changes the signature when TOOLCHAINS is set.
        fs::create_dir_all(&tc_dir).unwrap();
        let sig_tc_created = sig_of(&tc_absent);
        assert_ne!(sig_tc_absent, sig_tc_created);

        // `xcrun_target_signature` detects target replacement and symlink retargeting.
        let target_a = root.join("real-clang-a");
        let target_b = root.join("real-clang-b");
        fs::write(&target_a, b"\xcf\xfa\xed\xfe-a").unwrap();
        fs::write(&target_b, b"\xcf\xfa\xed\xfe-bb").unwrap();
        let (target_sig_a, _) = xcrun_target_signature(&target_a).unwrap();
        let (target_sig_b, _) = xcrun_target_signature(&target_b).unwrap();
        assert_ne!(target_sig_a, target_sig_b);
        assert!(xcrun_target_signature(&root.join("missing")).is_none());
        #[cfg(unix)]
        {
            let link = root.join("clang-link");
            std::os::unix::fs::symlink(&target_a, &link).unwrap();
            let (link_sig_a, _) = xcrun_target_signature(&link).unwrap();
            fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(&target_b, &link).unwrap();
            let (link_sig_b, _) = xcrun_target_signature(&link).unwrap();
            assert_ne!(link_sig_a, link_sig_b);
        }

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn toolchains_env_changes_all_five_cache_keys_only_when_non_empty() {
        use crate::check::ModuleOrigin;
        use crate::driver::{BuildOptions, Emit, Project, SourceFile};
        use std::ffi::OsString;

        // Verify unset and empty TOOLCHAINS produce the exact same hash as KEY_ENVIRONMENT alone.
        let mut legacy = Sha256::new();
        for &variable in KEY_ENVIRONMENT {
            legacy.field(variable, &[]);
        }
        let legacy_hex = legacy.hex();
        let mut unset_env = Sha256::new();
        hash_key_environment_with(&mut unset_env, |_| None);
        let mut empty_env = Sha256::new();
        hash_key_environment_with(&mut empty_env, |name| {
            (name == "TOOLCHAINS").then(OsString::new)
        });
        assert_eq!(unset_env.hex(), legacy_hex);
        assert_eq!(empty_env.hex(), legacy_hex);

        let clang = ToolIdentity::new(vec![("tool-path", b"/usr/bin/clang".to_vec())], None);
        let args = [OsString::from("-O2")];
        let links = crate::driver::LinkInputs::default();
        let project = Project {
            sources: vec![SourceFile {
                path: PathBuf::from("Main.tz"),
                relative_path: PathBuf::from("Main.tz"),
                name: "Main".into(),
                text: "42\n".into(),
                origin: ModuleOrigin::User,
                package: None,
                namespace: String::new(),
                edition: crate::syntax::Edition::LATEST,
            }],
            manifests: Vec::new(),
            root: 0,
            root_package: None,
            wasm: Default::default(),
            native: Default::default(),
            capabilities: None,
            windows: Default::default(),
            macos: Default::default(),
            archive_files: Default::default(),
            archives: Default::default(),
            packages: Default::default(),
            target: crate::target::TargetProfile::host(),
            cache_target: None,
            inactive: Vec::new(),
            orphan_as_dependency: false,
        };
        let options = BuildOptions {
            emit: Emit::Object,
            ..BuildOptions::default()
        };
        let frontend = InputFrontendSettings {
            contract_mode: crate::check::contracts::ContractMode::Check,
            warn_implicit_copy: false,
            warn_untrusted_extern: false,
            warn_unwrap: false,
            is_script: false,
        };
        let out = Path::new("app.o");

        let env_unset = |_: &str| None;
        let env_empty = |name: &str| (name == "TOOLCHAINS").then(OsString::new);
        let env_a = |name: &str| (name == "TOOLCHAINS").then(|| OsString::from("com.example.a"));
        let env_b = |name: &str| (name == "TOOLCHAINS").then(|| OsString::from("com.example.b"));

        // 1. runtime_key
        let rt_unset = runtime_key_with_env("numeric", b"src", &args, &clang, env_unset).unwrap();
        let rt_empty = runtime_key_with_env("numeric", b"src", &args, &clang, env_empty).unwrap();
        let rt_a = runtime_key_with_env("numeric", b"src", &args, &clang, env_a).unwrap();
        let rt_b = runtime_key_with_env("numeric", b"src", &args, &clang, env_b).unwrap();
        assert_eq!(rt_unset, rt_empty);
        assert_ne!(rt_unset, rt_a);
        assert_ne!(rt_a, rt_b);

        // 2. unit_key_prefix
        let unit_unset = unit_key_prefix_with_env(&args, &clang, None, env_unset).unwrap();
        let unit_empty = unit_key_prefix_with_env(&args, &clang, None, env_empty).unwrap();
        let unit_a = unit_key_prefix_with_env(&args, &clang, None, env_a).unwrap();
        let unit_b = unit_key_prefix_with_env(&args, &clang, None, env_b).unwrap();
        assert_eq!(unit_unset, unit_empty);
        assert_ne!(unit_unset, unit_a);
        assert_ne!(unit_a, unit_b);

        // 3. runner_build_key
        let run_unset =
            runner_build_key_with_env("test", "; ir", "opts", &links, &clang, None, env_unset)
                .unwrap();
        let run_empty =
            runner_build_key_with_env("test", "; ir", "opts", &links, &clang, None, env_empty)
                .unwrap();
        let run_a =
            runner_build_key_with_env("test", "; ir", "opts", &links, &clang, None, env_a).unwrap();
        let run_b =
            runner_build_key_with_env("test", "; ir", "opts", &links, &clang, None, env_b).unwrap();
        assert_eq!(run_unset, run_empty);
        assert_ne!(run_unset, run_a);
        assert_ne!(run_a, run_b);

        // 4. build_key_chunks
        let bld_unset = build_key_chunks_with_env(
            &project,
            options,
            "build",
            &["; ir"],
            out,
            &links,
            Some(&clang),
            None,
            None,
            None,
            env_unset,
        )
        .unwrap();
        let bld_empty = build_key_chunks_with_env(
            &project,
            options,
            "build",
            &["; ir"],
            out,
            &links,
            Some(&clang),
            None,
            None,
            None,
            env_empty,
        )
        .unwrap();
        let bld_a = build_key_chunks_with_env(
            &project,
            options,
            "build",
            &["; ir"],
            out,
            &links,
            Some(&clang),
            None,
            None,
            None,
            env_a,
        )
        .unwrap();
        let bld_b = build_key_chunks_with_env(
            &project,
            options,
            "build",
            &["; ir"],
            out,
            &links,
            Some(&clang),
            None,
            None,
            None,
            env_b,
        )
        .unwrap();
        assert_eq!(bld_unset, bld_empty);
        assert_ne!(bld_unset, bld_a);
        assert_ne!(bld_a, bld_b);

        // 5. input_build_key
        let inp_unset = input_build_key_with_env(
            &project,
            options,
            frontend,
            "build",
            out,
            &links,
            Some(&clang),
            None,
            env_unset,
        )
        .unwrap();
        let inp_empty = input_build_key_with_env(
            &project,
            options,
            frontend,
            "build",
            out,
            &links,
            Some(&clang),
            None,
            env_empty,
        )
        .unwrap();
        let inp_a = input_build_key_with_env(
            &project,
            options,
            frontend,
            "build",
            out,
            &links,
            Some(&clang),
            None,
            env_a,
        )
        .unwrap();
        let inp_b = input_build_key_with_env(
            &project,
            options,
            frontend,
            "build",
            out,
            &links,
            Some(&clang),
            None,
            env_b,
        )
        .unwrap();
        assert_eq!(inp_unset, inp_empty);
        assert_ne!(inp_unset, inp_a);
        assert_ne!(inp_a, inp_b);
    }

    #[test]
    fn stale_lock_is_reclaimed_by_store_and_evict_while_fresh_lock_blocks() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("cache");
        let cache = BuildCache::open(&root).unwrap();
        let source = temporary.path.join("artifact");
        fs::write(&source, b"payload").unwrap();
        let paths = BTreeMap::from([("artifact".to_owned(), source)]);

        let key = |label: &[u8]| {
            let mut hash = Sha256::new();
            hash.field("ga18", label);
            hash.hex()
        };

        // 1. Stale lock (> 10 minutes old) with no entry: store_entry reclaims lock, writes entry, removes lock.
        let stale_key = key(b"stale");
        let stale_lock = root.join(format!(".lock-{stale_key}"));
        let stale_time = SystemTime::now() - std::time::Duration::from_secs(11 * 60);
        fs::File::create(&stale_lock)
            .unwrap()
            .set_modified(stale_time)
            .unwrap();
        assert!(cache.store_entry(&stale_key, &paths, &[]).unwrap());
        assert_eq!(
            cache.load(&stale_key).unwrap().unwrap().files["artifact"].bytes,
            b"payload"
        );
        assert!(!stale_lock.exists());

        // 2. Fresh lock (< 10 minutes old): store_entry skips and does not create entry.
        let fresh_key = key(b"fresh");
        let fresh_lock = root.join(format!(".lock-{fresh_key}"));
        fs::File::create(&fresh_lock).unwrap();
        assert!(!cache.store_entry(&fresh_key, &paths, &[]).unwrap());
        assert!(cache.load(&fresh_key).unwrap().is_none());
        assert!(fresh_lock.exists());

        // 3. Future-dated lock: treated as not stale (store_entry skips).
        let future_key = key(b"future");
        let future_lock = root.join(format!(".lock-{future_key}"));
        let future_time = SystemTime::now() + std::time::Duration::from_secs(10 * 60);
        fs::File::create(&future_lock)
            .unwrap()
            .set_modified(future_time)
            .unwrap();
        assert!(!cache.store_entry(&future_key, &paths, &[]).unwrap());
        assert!(cache.load(&future_key).unwrap().is_none());
        assert!(future_lock.exists());

        // 4. Symlink lock: never removed as a stale regular lock file.
        #[cfg(unix)]
        {
            let sym_key = key(b"symlink");
            let sym_target = temporary.path.join("sym-target");
            fs::File::create(&sym_target)
                .unwrap()
                .set_modified(stale_time)
                .unwrap();
            let sym_lock = root.join(format!(".lock-{sym_key}"));
            std::os::unix::fs::symlink(&sym_target, &sym_lock).unwrap();
            assert!(!cache.store_entry(&sym_key, &paths, &[]).unwrap());
            assert!(cache.load(&sym_key).unwrap().is_none());
            assert!(fs::symlink_metadata(&sym_lock).is_ok());
            fs::remove_file(&sym_lock).unwrap();
        }

        // 5. `evict` removes a lock older than 10 minutes (and newer than 30 days) even while total
        // bytes are under budget and existing entries are fresh, while keeping fresh/future locks.
        let orphan_key = key(b"orphan");
        let orphan_lock = root.join(format!(".lock-{orphan_key}"));
        let fifteen_min_ago = SystemTime::now() - std::time::Duration::from_secs(15 * 60);
        fs::File::create(&orphan_lock)
            .unwrap()
            .set_modified(fifteen_min_ago)
            .unwrap();
        cache.evict().unwrap();
        assert!(
            !orphan_lock.exists(),
            "evict must remove 15-minute-old lock"
        );
        assert!(fresh_lock.exists(), "evict must preserve fresh lock");
        assert!(future_lock.exists(), "evict must preserve future lock");
        assert!(
            cache.load(&stale_key).unwrap().is_some(),
            "evict must preserve fresh cached entry"
        );
    }

    #[test]
    fn concurrent_stores_past_stale_lock_publish_valid_entry() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("cache");
        let cache = BuildCache::open(&root).unwrap();
        let source = temporary.path.join("artifact");
        fs::write(&source, b"concurrent-payload").unwrap();
        let paths = BTreeMap::from([("artifact".to_owned(), source)]);
        let stale_time = SystemTime::now() - std::time::Duration::from_secs(15 * 60);

        for round in 0..4u32 {
            let mut hash = Sha256::new();
            hash.field("ga18-race", &round.to_le_bytes());
            let key = hash.hex();
            // On odd rounds, seed a corrupted pre-existing entry so concurrent writers also race
            // through replacing `destination -> previous` alongside stale-lock reclamation.
            if round % 2 == 1 {
                let dir = root.join(&key);
                fs::create_dir_all(&dir).unwrap();
                fs::write(dir.join("artifact"), b"corrupt").unwrap();
                fs::write(dir.join("metadata.json"), b"{corrupt").unwrap();
            }
            let lock = root.join(format!(".lock-{key}"));
            fs::File::create(&lock)
                .unwrap()
                .set_modified(stale_time)
                .unwrap();

            let barrier = std::sync::Barrier::new(8);
            let stored = std::thread::scope(|scope| {
                let mut handles = Vec::new();
                for _ in 0..8 {
                    handles.push(scope.spawn(|| {
                        barrier.wait();
                        cache.store_entry(&key, &paths, &["ok".into()])
                    }));
                }
                let mut any_true = false;
                for handle in handles {
                    if handle.join().unwrap().unwrap() {
                        any_true = true;
                    }
                }
                any_true
            });
            assert!(stored, "round {round}: at least one thread must store");
            let loaded = cache.load(&key).unwrap().unwrap();
            assert_eq!(loaded.files["artifact"].bytes, b"concurrent-payload");
            assert_eq!(loaded.messages, ["ok"]);
            assert!(!lock.exists(), "round {round}: lock must not remain");
        }
    }

    #[test]
    fn evict_interval_skips_when_fresh_and_runs_when_due() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("cache");
        let cache = BuildCache::open(&root).unwrap();
        let source = temporary.path.join("artifact");
        fs::write(&source, b"payload").unwrap();
        let paths = BTreeMap::from([("artifact".to_owned(), source)]);

        let key = |label: &[u8]| {
            let mut hash = Sha256::new();
            hash.field("pb51-interval", label);
            hash.hex()
        };

        let old_key = key(b"old");
        assert!(cache.store_entry(&old_key, &paths, &[]).unwrap());
        let thirty_one_days_ago =
            SystemTime::now() - std::time::Duration::from_secs(31 * 24 * 60 * 60);
        fs::OpenOptions::new()
            .write(true)
            .open(root.join(&old_key).join("metadata.json"))
            .unwrap()
            .set_modified(thirty_one_days_ago)
            .unwrap();

        // Fresh `.evicted` marker: `store` does not run cleanup, so the 31-day-old entry stays.
        let marker = root.join(EVICTED);
        fs::write(&marker, "00").unwrap();
        let second_key = key(b"second");
        cache.store(&second_key, &paths, &[]).unwrap();
        assert!(
            root.join(&old_key).exists(),
            "fresh .evicted must skip cleanup on store"
        );

        // Age `.evicted` past `EVICT_INTERVAL_MS` (11 min): next `store` runs cleanup and evicts old_key.
        let eleven_min_ago = SystemTime::now() - std::time::Duration::from_secs(11 * 60);
        fs::OpenOptions::new()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_modified(eleven_min_ago)
            .unwrap();
        let third_key = key(b"third");
        cache.store(&third_key, &paths, &[]).unwrap();
        assert!(
            !root.join(&old_key).exists(),
            "due .evicted must run cleanup and remove 31-day-old entry"
        );
        assert!(root.join(&second_key).exists());
        assert!(root.join(&third_key).exists());
    }

    #[test]
    fn evict_uses_stat_for_mtime_and_configured_size_files() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("cache");
        let cache = BuildCache::open(&root).unwrap();
        let write_bytes = |name: &str, len: usize| {
            let p = temporary.path.join(name);
            fs::write(&p, vec![b'x'; len]).unwrap();
            p
        };

        let key = |label: &[u8]| {
            let mut hash = Sha256::new();
            hash.field("pb51-stats", label);
            hash.hex()
        };

        // 1. Corrupt `metadata.json` does not fail `evict_at`; stat size & mtime still work.
        let corrupt_key = key(b"corrupt");
        let paths_small = BTreeMap::from([("artifact".to_owned(), write_bytes("a1", 500))]);
        assert!(cache.store_entry(&corrupt_key, &paths_small, &[]).unwrap());
        let corrupt_meta = root.join(&corrupt_key).join("metadata.json");
        fs::write(&corrupt_meta, b"{not valid json").unwrap();
        let summary = cache.evict_at(now_ms(), 0).unwrap();
        assert_eq!(summary.stat_entries, 1);
        assert_eq!(summary.removed, 0);
        assert!(root.join(&corrupt_key).exists());

        // 2. `load` (`touch`) updates `metadata.json` mtime (also verified on Windows NTFS in W3).
        let touch_key = key(b"touch");
        assert!(cache.store_entry(&touch_key, &paths_small, &[]).unwrap());
        let touch_meta = root.join(&touch_key).join("metadata.json");
        let two_hours_ago = SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
        fs::OpenOptions::new()
            .write(true)
            .open(&touch_meta)
            .unwrap()
            .set_modified(two_hours_ago)
            .unwrap();
        let before_mtime = fs::symlink_metadata(&touch_meta)
            .unwrap()
            .modified()
            .unwrap();
        assert!(cache.load(&touch_key).unwrap().is_some());
        let after_mtime = fs::symlink_metadata(&touch_meta)
            .unwrap()
            .modified()
            .unwrap();
        assert!(
            after_mtime > before_mtime,
            "load/touch must advance metadata.json mtime"
        );

        // 3. `open` counts `artifact` + `dwarf` + `pdb` and ignores `traps`; `for_units` counts only `artifact`.
        let root_size = temporary.path.join("cache-size");
        let base_cache = BuildCache::open(&root_size).unwrap();
        let whole_budget = BuildCache {
            max_bytes: 1000,
            ..BuildCache::open(&root_size).unwrap()
        };
        let unit_budget = BuildCache {
            max_bytes: 1000,
            ..BuildCache::open(&root_size).unwrap().for_units()
        };
        let k_traps = key(b"traps-ignored");
        let traps_paths = BTreeMap::from([
            ("artifact".to_owned(), write_bytes("art-400", 400)),
            ("traps".to_owned(), write_bytes("traps-2000", 2000)),
        ]);
        assert!(base_cache.store_entry(&k_traps, &traps_paths, &[]).unwrap());
        // 400 B artifact + 2000 B traps -> counted as 400 B <= 1000 B, so NOT evicted.
        assert_eq!(whole_budget.evict_at(now_ms(), 0).unwrap().removed, 0);
        assert!(root_size.join(&k_traps).exists());

        // Adding a 700 B `dwarf` file makes artifact + dwarf = 1100 B > 1000 B for whole-build,
        // while `for_units` still sees only 400 B <= 1000 B.
        let k_dwarf = key(b"dwarf-counted");
        let dwarf_paths = BTreeMap::from([
            ("artifact".to_owned(), write_bytes("art-400b", 400)),
            ("dwarf".to_owned(), write_bytes("dwarf-700", 700)),
        ]);
        base_cache.remove(&k_traps).unwrap();
        assert!(base_cache.store_entry(&k_dwarf, &dwarf_paths, &[]).unwrap());
        assert_eq!(
            unit_budget.evict_at(now_ms(), 0).unwrap().removed,
            0,
            "for_units must count only artifact"
        );
        assert!(root_size.join(&k_dwarf).exists());
        assert_eq!(
            whole_budget.evict_at(now_ms(), 0).unwrap().removed,
            1,
            "whole-build must count artifact + dwarf + pdb"
        );
        assert!(!root_size.join(&k_dwarf).exists());

        // Same check for `pdb` (650 B + 400 B = 1050 B > 1000 B).
        let k_pdb = key(b"pdb-counted");
        let pdb_paths = BTreeMap::from([
            ("artifact".to_owned(), write_bytes("art-400c", 400)),
            ("pdb".to_owned(), write_bytes("pdb-650", 650)),
        ]);
        assert!(base_cache.store_entry(&k_pdb, &pdb_paths, &[]).unwrap());
        assert_eq!(unit_budget.evict_at(now_ms(), 0).unwrap().removed, 0);
        assert_eq!(whole_budget.evict_at(now_ms(), 0).unwrap().removed, 1);
        assert!(!root_size.join(&k_pdb).exists());
    }

    #[test]
    fn evict_window_proration_and_cursor_sweep() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let root = temporary.path.join("cache");
        let cache = BuildCache {
            max_bytes: 32_000,
            scan_entries: 8,
            ..BuildCache::open(&root).unwrap()
        };
        let source = temporary.path.join("art-1000");
        fs::write(&source, vec![b'a'; 1000]).unwrap();
        let paths = BTreeMap::from([("artifact".to_owned(), source)]);

        // Create 64 entries whose first 2 hex digits are 00, 04, 08, ..., fc (total 64,000 B = 2x max_bytes).
        for index in 0..64u8 {
            let key = format!("{:02x}{}", index * 4, "0".repeat(62));
            assert!(cache.store_entry(&key, &paths, &[]).unwrap());
        }

        // Also place a stale lock in bucket `ff` (outside the first window [00, 20)) to verify
        // GA18 stale-lock reclamation runs on every cleanup turn regardless of bucket window.
        let far_lock = root.join(format!(".lock-ff{}", "1".repeat(62)));
        let fifteen_min_ago = SystemTime::now() - std::time::Duration::from_secs(15 * 60);
        fs::File::create(&far_lock)
            .unwrap()
            .set_modified(fifteen_min_ago)
            .unwrap();

        // First `evict_at` stats only the first window (~8 entries, far below 64), removes the far stale lock,
        // and advances `next_start` to 32 (0x20).
        let first = cache.evict_at(now_ms(), 0).unwrap();
        assert_eq!(first.stat_entries, 8);
        assert_eq!(first.next_start, 32);
        assert!(
            !far_lock.exists(),
            "stale lock outside bucket window must still be reclaimed on first turn"
        );
        write_evict_cursor(&root.join(EVICTED), first.next_start).unwrap();

        // Continue calling `evict_if_due` (aging `.evicted` past 10 min before each call) until cursor returns to 00.
        // This verifies both full-sweep budget convergence and that claiming a turn does NOT reset `.evicted` to 00.
        let marker = root.join(EVICTED);
        let eleven_min_ago = SystemTime::now() - std::time::Duration::from_secs(11 * 60);
        let mut turns = 1usize;
        let mut cursors = vec![first.next_start];
        while read_evict_cursor(&marker) != 0 && turns < 64 {
            fs::OpenOptions::new()
                .write(true)
                .open(&marker)
                .unwrap()
                .set_modified(eleven_min_ago)
                .unwrap();
            cache.evict_if_due(EVICT_INTERVAL_MS).unwrap();
            cursors.push(read_evict_cursor(&marker));
            turns += 1;
        }
        assert_eq!(
            read_evict_cursor(&marker),
            0,
            "cursor must complete a full sweep back to 00: {cursors:?}"
        );
        assert!(
            (2..=16).contains(&turns),
            "expected multi-turn sweep, got {turns} turns ({cursors:?})"
        );
        // Verify cursors advanced monotonically before wrapping to 0.
        for pair in cursors[..cursors.len() - 1].windows(2) {
            assert!(
                pair[1] > pair[0],
                "evict_if_due must advance cursor monotonically without resetting to 0: {cursors:?}"
            );
        }

        let remaining_entries = || -> Vec<String> {
            fs::read_dir(&root)
                .unwrap()
                .filter_map(|e| {
                    let name = e.ok()?.file_name().into_string().ok()?;
                    key_name(&name).then_some(name)
                })
                .collect()
        };
        let after_sweep = remaining_entries();
        let remaining_bytes: u64 = after_sweep
            .iter()
            .map(|k| fs::metadata(root.join(k).join("artifact")).unwrap().len())
            .sum();
        assert!(
            remaining_bytes <= cache.max_bytes,
            "one full sweep must bring total ({remaining_bytes} B) within max_bytes ({})",
            cache.max_bytes
        );
        assert!(
            !after_sweep.is_empty(),
            "sweep must keep entries within budget"
        );

        // Age-expired (> 30 days) entries are removed within one full sweep even while under max_bytes.
        let future_now = now_ms().saturating_add(31 * 24 * 60 * 60 * 1000);
        let mut start = 0u8;
        for _ in 0..64 {
            let summary = cache.evict_at(future_now, start).unwrap();
            start = summary.next_start;
            if start == 0 {
                break;
            }
        }
        assert_eq!(start, 0);
        assert!(
            remaining_entries().is_empty(),
            "31-day-old entries must all be removed within one full sweep even under max_bytes"
        );
    }

    #[test]
    fn evict_skips_contended_entry_and_advances_cursor() {
        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();

        // On Unix running as root, chmod 0o555 does not block cross-parent `rename`; probe first.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let probe_dir = temporary.path.join("probe-ro");
            let probe_stage = temporary.path.join("probe-stage");
            fs::create_dir_all(&probe_dir).unwrap();
            fs::create_dir_all(&probe_stage).unwrap();
            fs::set_permissions(&probe_dir, fs::Permissions::from_mode(0o555)).unwrap();
            let denied = fs::rename(&probe_dir, probe_stage.join("moved"))
                .is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied);
            let _ = fs::set_permissions(&probe_dir, fs::Permissions::from_mode(0o755));
            let _ =
                fs::set_permissions(probe_stage.join("moved"), fs::Permissions::from_mode(0o755));
            if !denied {
                return;
            }
        }

        let root = temporary.path.join("cache");
        // 4 entries across buckets 00, 01, 80, 81 with scan_entries=2 => window [0x00, 0x80),
        // next_start = 0x80, window_budget = 2000 * 128 / 256 = 1000 B.
        // Window 0 holds 2 entries of 1000 B each (window_total = 2000 B). If the contended oldest
        // entry erroneously subtracted its size from window_total, window_total would drop to 1000
        // (<= window_budget) and the second entry would NOT be evicted.
        let cache = BuildCache {
            max_bytes: 2000,
            scan_entries: 2,
            ..BuildCache::open(&root).unwrap()
        };
        let source = temporary.path.join("art-1000");
        fs::write(&source, vec![b'z'; 1000]).unwrap();
        let paths = BTreeMap::from([("artifact".to_owned(), source)]);

        let k_locked = format!("00{}", "a".repeat(62));
        let k_evictable = format!("01{}", "b".repeat(62));
        let k_other1 = format!("80{}", "c".repeat(62));
        let k_other2 = format!("81{}", "d".repeat(62));
        for key in [&k_locked, &k_evictable, &k_other1, &k_other2] {
            assert!(cache.store_entry(key, &paths, &[]).unwrap());
        }
        // Make `k_locked` strictly older than `k_evictable` so eviction tries `k_locked` first.
        let two_hours_ago = SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
        let one_hour_ago = SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::OpenOptions::new()
            .write(true)
            .open(root.join(&k_locked).join("metadata.json"))
            .unwrap()
            .set_modified(two_hours_ago)
            .unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(root.join(&k_evictable).join("metadata.json"))
            .unwrap()
            .set_modified(one_hour_ago)
            .unwrap();

        // Seed an expired distributed ThinLTO artifact to verify pruning still runs after skipping.
        let thinlto = root.join("thinlto");
        fs::create_dir_all(&thinlto).unwrap();
        let expired_lto = thinlto.join("dt-expired.o");
        fs::write(&expired_lto, b"old-lto").unwrap();
        let thirty_one_days_ago =
            SystemTime::now() - std::time::Duration::from_secs(31 * 24 * 60 * 60);
        fs::OpenOptions::new()
            .write(true)
            .open(&expired_lto)
            .unwrap()
            .set_modified(thirty_one_days_ago)
            .unwrap();

        // Prepare `.evicted` at cursor 00 and aged past `EVICT_INTERVAL_MS`.
        let marker = root.join(EVICTED);
        write_evict_cursor(&marker, 0).unwrap();
        let eleven_min_ago = SystemTime::now() - std::time::Duration::from_secs(11 * 60);
        fs::OpenOptions::new()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_modified(eleven_min_ago)
            .unwrap();

        #[cfg(unix)]
        struct RestoreMode(PathBuf);
        #[cfg(unix)]
        impl Drop for RestoreMode {
            fn drop(&mut self) {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
        }

        let locked_dir = root.join(&k_locked);
        #[cfg(unix)]
        let _guard = {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o555)).unwrap();
            RestoreMode(locked_dir.clone())
        };
        #[cfg(windows)]
        let _open_handle = fs::File::open(locked_dir.join("artifact")).unwrap();

        // Cleanup must succeed, skip `k_locked` without subtracting its size, evict `k_evictable`,
        // prune expired `thinlto/`, and advance `.evicted` to 0x80.
        cache.evict_if_due(EVICT_INTERVAL_MS).unwrap();
        assert!(
            locked_dir.exists(),
            "contended entry must remain untouched on disk"
        );
        assert!(
            !root.join(&k_evictable).exists(),
            "subsequent entry must still be evicted because contended entry's size stays in window_total"
        );
        assert!(
            !expired_lto.exists(),
            "prune_distributed_thinlto must still run after skipping a contended entry"
        );
        assert_eq!(
            read_evict_cursor(&marker),
            0x80,
            ".evicted cursor must advance to next_start after skipping a contended entry"
        );
        assert!(root.join(&k_other1).exists());
        assert!(root.join(&k_other2).exists());
    }

    #[test]
    fn bundled_lld_override_keys_native_executable_shared_and_runner_only_when_set() {
        use crate::check::ModuleOrigin;
        use crate::driver::{BuildOptions, Emit, Project, SourceFile};
        use std::ffi::OsString;

        assert!(KEY_ENVIRONMENT.contains(&"TSUZURI_LLD"));
        assert_eq!(bundled_lld_override_with(|_| None), None);
        assert_eq!(
            bundled_lld_override_with(
                |name| (name == "TSUZURI_LLD" || name == "TSUZURI_WASM_LD").then(OsString::new)
            ),
            None
        );
        assert_eq!(
            bundled_lld_override_with(|name| match name {
                "TSUZURI_WASM_LD" => Some(OsString::from("/w")),
                _ => None,
            }),
            Some(OsString::from("/w"))
        );
        assert_eq!(
            bundled_lld_override_with(|name| match name {
                "TSUZURI_LLD" => Some(OsString::from("/l")),
                "TSUZURI_WASM_LD" => Some(OsString::from("/w")),
                _ => None,
            }),
            Some(OsString::from("/l"))
        );

        let temporary = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let bundled = ToolIdentity::with_fingerprint(
            vec![
                ("tool-path", b"/dist/bin/tsuzuri-clang".to_vec()),
                ("bundled-resources", Vec::new()),
            ],
            temporary.path.clone(),
            Some("0".repeat(64)),
        );
        let plain = ToolIdentity::new(vec![("tool-path", b"/usr/bin/clang".to_vec())], None);
        assert!(bundled.is_bundled_launcher());
        assert!(!plain.is_bundled_launcher());

        let project = Project {
            sources: vec![SourceFile {
                path: PathBuf::from("Main.tz"),
                relative_path: PathBuf::from("Main.tz"),
                name: "Main".into(),
                text: "42\n".into(),
                origin: ModuleOrigin::User,
                package: None,
                namespace: String::new(),
                edition: crate::syntax::Edition::LATEST,
            }],
            manifests: Vec::new(),
            root: 0,
            root_package: None,
            wasm: Default::default(),
            native: Default::default(),
            capabilities: None,
            windows: Default::default(),
            macos: Default::default(),
            archive_files: Default::default(),
            archives: Default::default(),
            packages: Default::default(),
            target: crate::target::TargetProfile::host(),
            cache_target: None,
            inactive: Vec::new(),
            orphan_as_dependency: false,
        };
        let links = crate::driver::LinkInputs::default();
        let frontend = InputFrontendSettings {
            contract_mode: crate::check::contracts::ContractMode::Check,
            warn_implicit_copy: false,
            warn_untrusted_extern: false,
            warn_unwrap: false,
            is_script: false,
        };
        let exe_opts = BuildOptions {
            emit: Emit::Executable,
            ..BuildOptions::default()
        };
        let shared_opts = BuildOptions {
            emit: Emit::Shared,
            ..BuildOptions::default()
        };
        let obj_opts = BuildOptions {
            emit: Emit::Object,
            ..BuildOptions::default()
        };
        let out = Path::new("app");
        let missing = temporary.path.join("no-such-lld");

        let env_unset = |_: &str| None;
        let env_empty =
            |name: &str| (name == "TSUZURI_LLD" || name == "TSUZURI_WASM_LD").then(OsString::new);
        let env_missing_wld =
            |name: &str| (name == "TSUZURI_WASM_LD").then(|| missing.clone().into_os_string());

        // Unset and empty TSUZURI_LLD/TSUZURI_WASM_LD hash identically and perform no LLD lookup.
        for opts in [exe_opts, shared_opts] {
            assert_eq!(
                build_key_chunks_with_env(
                    &project,
                    opts,
                    "build",
                    &["; ir"],
                    out,
                    &links,
                    Some(&bundled),
                    None,
                    None,
                    None,
                    env_unset,
                )
                .unwrap(),
                build_key_chunks_with_env(
                    &project,
                    opts,
                    "build",
                    &["; ir"],
                    out,
                    &links,
                    Some(&bundled),
                    None,
                    None,
                    None,
                    env_empty,
                )
                .unwrap()
            );
            assert_eq!(
                input_build_key_with_env(
                    &project,
                    opts,
                    frontend,
                    "build",
                    out,
                    &links,
                    Some(&bundled),
                    None,
                    env_unset,
                )
                .unwrap(),
                input_build_key_with_env(
                    &project,
                    opts,
                    frontend,
                    "build",
                    out,
                    &links,
                    Some(&bundled),
                    None,
                    env_empty,
                )
                .unwrap()
            );
        }
        assert_eq!(
            runner_build_key_with_env("test", "; ir", "opts", &links, &bundled, None, env_unset)
                .unwrap(),
            runner_build_key_with_env("test", "; ir", "opts", &links, &bundled, None, env_empty)
                .unwrap()
        );

        // Non-bundled Clang and relocatable `--emit object` do not look up LLD for native builds.
        assert!(
            build_key_chunks_with_env(
                &project,
                exe_opts,
                "build",
                &["; ir"],
                out,
                &links,
                Some(&plain),
                None,
                None,
                None,
                env_missing_wld,
            )
            .is_ok()
        );
        assert!(
            build_key_chunks_with_env(
                &project,
                obj_opts,
                "build",
                &["; ir"],
                Path::new("app.o"),
                &links,
                Some(&bundled),
                None,
                None,
                None,
                env_missing_wld,
            )
            .is_ok()
        );
        assert!(
            runner_build_key_with_env(
                "test",
                "; ir",
                "opts",
                &links,
                &plain,
                None,
                env_missing_wld,
            )
            .is_some()
        );
        // Bundled native executable/shared/runner reject an unreadable override rather than reusing stale cache.
        assert!(
            build_key_chunks_with_env(
                &project,
                exe_opts,
                "build",
                &["; ir"],
                out,
                &links,
                Some(&bundled),
                None,
                None,
                None,
                env_missing_wld,
            )
            .is_err()
        );
        assert!(
            input_build_key_with_env(
                &project,
                shared_opts,
                frontend,
                "build",
                out,
                &links,
                Some(&bundled),
                None,
                env_missing_wld,
            )
            .is_err()
        );
        assert!(
            runner_build_key_with_env(
                "test",
                "; ir",
                "opts",
                &links,
                &bundled,
                None,
                env_missing_wld,
            )
            .is_none()
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let write_lld = |path: &Path, version: &str| {
                fs::write(path, format!("#!/bin/sh\necho \"{version}\"\n")).unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
            };
            let lld_a = temporary.path.join("fake-lld-a");
            let lld_b = temporary.path.join("fake-lld-b");
            write_lld(&lld_a, "LLD 21.1.8");
            write_lld(&lld_b, "LLD 23.1.1");

            let keys_for = |env_fn: &dyn Fn(&str) -> Option<OsString>| {
                let b_exe = build_key_chunks_with_env(
                    &project,
                    exe_opts,
                    "build",
                    &["; ir"],
                    out,
                    &links,
                    Some(&bundled),
                    None,
                    None,
                    None,
                    env_fn,
                )
                .unwrap();
                let b_sh = build_key_chunks_with_env(
                    &project,
                    shared_opts,
                    "build",
                    &["; ir"],
                    Path::new("libapp.dylib"),
                    &links,
                    Some(&bundled),
                    None,
                    None,
                    None,
                    env_fn,
                )
                .unwrap();
                let i_exe = input_build_key_with_env(
                    &project,
                    exe_opts,
                    frontend,
                    "build",
                    out,
                    &links,
                    Some(&bundled),
                    None,
                    env_fn,
                )
                .unwrap();
                let i_sh = input_build_key_with_env(
                    &project,
                    shared_opts,
                    frontend,
                    "build",
                    Path::new("libapp.dylib"),
                    &links,
                    Some(&bundled),
                    None,
                    env_fn,
                )
                .unwrap();
                let run = runner_build_key_with_env(
                    "test", "; ir", "opts", &links, &bundled, None, env_fn,
                )
                .unwrap();
                (b_exe, b_sh, i_exe, i_sh, run)
            };

            let wld_env =
                |name: &str| (name == "TSUZURI_WASM_LD").then(|| lld_a.clone().into_os_string());
            let k_wld_v1 = keys_for(&wld_env);
            // Replacing the LLD binary at the exact same path must change all five native keys.
            write_lld(&lld_a, "LLD 22.0.0");
            let k_wld_v2 = keys_for(&wld_env);
            assert_ne!(k_wld_v1.0, k_wld_v2.0);
            assert_ne!(k_wld_v1.1, k_wld_v2.1);
            assert_ne!(k_wld_v1.2, k_wld_v2.2);
            assert_ne!(k_wld_v1.3, k_wld_v2.3);
            assert_ne!(k_wld_v1.4, k_wld_v2.4);

            // When both TSUZURI_LLD and TSUZURI_WASM_LD are set, TSUZURI_LLD wins.
            let both_env = |name: &str| match name {
                "TSUZURI_LLD" => Some(lld_b.clone().into_os_string()),
                "TSUZURI_WASM_LD" => Some(lld_a.clone().into_os_string()),
                _ => None,
            };
            let k_both_1 = keys_for(&both_env);
            write_lld(&lld_a, "LLD 99.0.0");
            assert_eq!(k_both_1, keys_for(&both_env));
            write_lld(&lld_b, "LLD 24.0.0");
            let k_both_2 = keys_for(&both_env);
            assert_ne!(k_both_1.0, k_both_2.0);
            assert_ne!(k_both_1.1, k_both_2.1);
            assert_ne!(k_both_1.2, k_both_2.2);
            assert_ne!(k_both_1.3, k_both_2.3);
            assert_ne!(k_both_1.4, k_both_2.4);
        }
    }
}
