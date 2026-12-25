use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::OsString;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::cache::{Sha256, read_regular};
use crate::driver::prune::{
    for_each_symbol_ref, parse_at_symbol, scan_define, scan_top_statement_end,
};

const PREBUILT_ENVIRONMENT: &[&str] = &[
    "SDKROOT",
    "DEVELOPER_DIR",
    "MACOSX_DEPLOYMENT_TARGET",
    "INCLUDE",
    "LIB",
    "LIBPATH",
    "CPATH",
    "C_INCLUDE_PATH",
    "CPLUS_INCLUDE_PATH",
    "LIBRARY_PATH",
    "SOURCE_DATE_EPOCH",
    "TSUZURI_SYSROOT",
    "TSUZURI_ZIG",
    "TSUZURI_LLVM_CLANG",
];

/// The names that the IR text of a build writes after `@` outside comments and string constants, bare or quoted
/// (`@"OBJC_CLASS_$_NSWindow"`, M24): the runtime parts it needs and the libraries and frameworks it links.
/// `llvm::emit_*` builds the set while it emits the text and the driver keeps it up to date through its passes, so
/// that the text of a large program is not read again for it (PB22).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RuntimeSymbols(BTreeSet<String>);

impl RuntimeSymbols {
    pub(crate) fn collect(source: &str) -> Self {
        const PARALLEL_THRESHOLD: usize = 262_144;
        if source.len() >= PARALLEL_THRESHOLD {
            let workers = crate::parallel::active().workers(source.len(), 65_536);
            if workers >= 2 {
                let bytes = source.as_bytes();
                let mut bounds = Vec::with_capacity(workers + 1);
                bounds.push(0usize);
                for i in 1..workers {
                    let mut pos = (source.len() * i) / workers;
                    while pos < bytes.len() && bytes[pos] != b'\n' {
                        pos += 1;
                    }
                    if pos < bytes.len() {
                        pos += 1;
                    }
                    if pos > *bounds.last().unwrap() {
                        bounds.push(pos);
                    }
                }
                if *bounds.last().unwrap() < bytes.len() {
                    bounds.push(bytes.len());
                }
                let slices = bounds.len() - 1;
                if slices >= 2 {
                    let mut merged = Self::default();
                    crate::parallel::ordered_for_each(
                        slices,
                        slices,
                        1,
                        None,
                        |idx| {
                            let mut local = Self::default();
                            local.extend(&source[bounds[idx]..bounds[idx + 1]]);
                            local.0
                        },
                        |_, item| {
                            merged.0.extend(item.get());
                            std::ops::ControlFlow::Continue(())
                        },
                    );
                    return merged;
                }
            }
        }
        let mut symbols = Self::default();
        symbols.extend(source);
        symbols
    }

    pub(crate) fn collect_sections(sections: &[String], tail: &str) -> Self {
        let total_len: usize = sections.iter().map(String::len).sum::<usize>() + tail.len();
        if total_len >= 262_144 && sections.len() >= 8 {
            let workers = crate::parallel::active().workers(sections.len(), 64);
            if workers >= 2 {
                let mut merged = Self::default();
                merged.extend(tail);
                crate::parallel::ordered_for_each(
                    sections.len(),
                    workers,
                    32,
                    None,
                    |idx| {
                        let mut local = Self::default();
                        local.extend(&sections[idx]);
                        local.0
                    },
                    |_, item| {
                        merged.0.extend(item.get());
                        std::ops::ControlFlow::Continue(())
                    },
                );
                return merged;
            }
        }
        let mut symbols = Self::default();
        for section in sections {
            symbols.extend(section);
        }
        symbols.extend(tail);
        symbols
    }

    /// Adds the names of `source`, text that the IR gains.
    pub(crate) fn extend(&mut self, source: &str) {
        let bytes = source.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            match bytes[index] {
                b';' => {
                    while index < bytes.len() && bytes[index] != b'\n' {
                        index += 1;
                    }
                }
                b'"' => {
                    index += 1;
                    while index < bytes.len() {
                        if bytes[index] == b'\\' {
                            index += 1;
                        } else if bytes[index] == b'"' {
                            index += 1;
                            break;
                        }
                        index += 1;
                    }
                }
                b'@' if bytes.get(index + 1) == Some(&b'"') => {
                    // A quoted name has no `"` inside: LLVM writes that byte as `\22`.
                    let start = index + 2;
                    let end = source[start..]
                        .find('"')
                        .map_or(bytes.len(), |at| start + at);
                    let name = &source[start..end];
                    if !name.is_empty() && !self.0.contains(name) {
                        self.0.insert(name.to_owned());
                    }
                    index = end + 1;
                }
                b'@' => {
                    index += 1;
                    let start = index;
                    while index < bytes.len()
                        && (bytes[index].is_ascii_alphanumeric()
                            || matches!(bytes[index], b'_' | b'.' | b'$' | b'-'))
                    {
                        index += 1;
                    }
                    if index > start {
                        let name = &source[start..index];
                        if !self.0.contains(name) {
                            self.0.insert(name.to_owned());
                        }
                    }
                }
                _ => index += 1,
            }
        }
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.0.contains(name)
    }

    pub(crate) fn remove(&mut self, name: &str) {
        self.0.remove(name);
    }

    pub(crate) fn prefix(&self, prefix: &str) -> bool {
        self.0
            .range(prefix.to_owned()..)
            .next()
            .is_some_and(|name| name.starts_with(prefix))
    }

    pub(crate) fn append(&mut self, output: &mut String, source: &str) {
        self.extend(source);
        output.push_str(source);
    }
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(bytes);
    hash.hex()
}

fn symbol(header: &str) -> Option<&str> {
    header
        .split_once('@')?
        .1
        .split_once('(')
        .map(|(name, _)| name)
}

fn inline_math(name: &str) -> bool {
    matches!(
        name,
        "tsuzuri_math_sqrt_f32"
            | "tsuzuri_math_sqrt_f64"
            | "tsuzuri_math_fabs_f32"
            | "tsuzuri_math_fabs_f64"
    )
}

fn external_math(name: &str) -> bool {
    name.starts_with("tsuzuri_math_")
        && (name.ends_with("_f32") || name.ends_with("_f64"))
        && !inline_math(name)
}

fn declaration(header: &str, prefix: &str) -> String {
    let signature = header
        .strip_prefix(prefix)
        .expect("runtime definition prefix");
    let end = signature.rfind(')').expect("runtime function parameters");
    let (result, arguments) = signature[..end].split_once('(').expect("runtime signature");
    let arguments = arguments
        .split(", ")
        .map(|argument| argument.rsplit_once(" %").map_or(argument, |(ty, _)| ty))
        .collect::<Vec<_>>()
        .join(", ");
    format!("declare hidden {result}({arguments})\n")
}

pub(crate) fn numeric_declarations() -> &'static str {
    static DECLARATIONS: OnceLock<String> = OnceLock::new();
    DECLARATIONS.get_or_init(|| {
        include_str!("runtime/numeric.ll")
            .lines()
            .filter(|line| line.starts_with("define weak hidden "))
            .map(|line| declaration(line, "define weak hidden "))
            .collect()
    })
}

/// Deterministic 6-family partition of `src/runtime/numeric.ll` `weak hidden` entry points (PB48).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub(crate) enum NumericFamily {
    SoftFormat = 0,
    SoftArith = 1,
    Bid32 = 2,
    Bid64 = 3,
    Fix = 4,
    Rat = 5,
}

impl NumericFamily {
    pub(crate) const ALL: [Self; 6] = [
        Self::SoftFormat,
        Self::SoftArith,
        Self::Bid32,
        Self::Bid64,
        Self::Fix,
        Self::Rat,
    ];

    pub(crate) const fn bit(self) -> u8 {
        1u8 << (self as u8)
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::SoftFormat => "soft-format",
            Self::SoftArith => "soft-arith",
            Self::Bid32 => "bid32",
            Self::Bid64 => "bid64",
            Self::Fix => "fix",
            Self::Rat => "rat",
        }
    }

    /// Classifies a `weak hidden` entry point name in `numeric.ll` into its unique family (D3).
    pub(crate) fn classify(name: &str) -> Option<Self> {
        if name.starts_with("tsuzuri_soft_") {
            if name.contains("format") || name.contains("parse") {
                Some(Self::SoftFormat)
            } else {
                Some(Self::SoftArith)
            }
        } else if name.starts_with("tsuzuri_bid32_") {
            Some(Self::Bid32)
        } else if name.starts_with("tsuzuri_bid64_") {
            Some(Self::Bid64)
        } else if name.starts_with("tsuzuri_fix") {
            Some(Self::Fix)
        } else if name.starts_with("tsuzuri_rat") {
            Some(Self::Rat)
        } else {
            None
        }
    }
}

/// Deterministic bitset of [`NumericFamily`] values (6 bits, 27 closed non-empty subsets).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct NumericFamilySet(u8);

impl NumericFamilySet {
    pub(crate) const EMPTY: Self = Self(0);
    pub(crate) const ALL_MASK: u8 = (1 << 6) - 1;
    pub(crate) const ALL: Self = Self(Self::ALL_MASK);

    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub(crate) const fn is_all(self) -> bool {
        self.0 == Self::ALL_MASK
    }

    pub(crate) const fn bits(self) -> u8 {
        self.0
    }

    pub(crate) fn insert(&mut self, family: NumericFamily) {
        self.0 |= family.bit();
    }

    pub(crate) const fn contains(self, family: NumericFamily) -> bool {
        (self.0 & family.bit()) != 0
    }

    /// Deterministic cache-safe runtime unit name: `"numeric"` when all families are present,
    /// otherwise `"numeric-<fam1>+<fam2>..."` in canonical [`NumericFamily::ALL`] order.
    pub(crate) fn unit_name(self) -> String {
        if self.is_all() || self.is_empty() {
            return "numeric".to_owned();
        }
        let mut out = String::from("numeric-");
        let mut first = true;
        for family in NumericFamily::ALL {
            if self.contains(family) {
                if !first {
                    out.push('+');
                }
                out.push_str(family.name());
                first = false;
            }
        }
        out
    }
}

enum NumericItemKind {
    AlwaysKeep,
    WeakEntry { family: NumericFamily },
    InternalDef,
}

struct NumericItem {
    span: Range<usize>,
    kind: NumericItemKind,
}

/// Parsed top-level partition table of `src/runtime/numeric.ll`, built once deterministically (PB48).
pub(crate) struct NumericFamilies {
    entries: BTreeMap<String, NumericFamily>,
    unclassified_weak: Vec<String>,
    family_deps: [NumericFamilySet; 6],
    items: Vec<NumericItem>,
    edges: Vec<Vec<usize>>,
}

impl NumericFamilies {
    fn build(source: &str) -> Self {
        let bytes = source.as_bytes();
        let mut items: Vec<NumericItem> = Vec::new();
        let mut def_index: HashMap<String, usize> = HashMap::new();
        let mut entries: BTreeMap<String, NumericFamily> = BTreeMap::new();
        let mut unclassified_weak: Vec<String> = Vec::new();
        let mut pos = 0usize;

        while pos < bytes.len() {
            let line_start = pos;
            if source[pos..].starts_with("define ")
                && let Some((end, name, is_local)) = scan_define(source, pos, false)
            {
                let header = &source[pos..end];
                let kind = if header.starts_with("define weak hidden ") {
                    match NumericFamily::classify(&name) {
                        Some(family) => {
                            entries.insert(name.clone(), family);
                            NumericItemKind::WeakEntry { family }
                        }
                        None => {
                            unclassified_weak.push(name.clone());
                            NumericItemKind::AlwaysKeep
                        }
                    }
                } else if is_local {
                    NumericItemKind::InternalDef
                } else {
                    NumericItemKind::AlwaysKeep
                };
                let idx = items.len();
                if !matches!(kind, NumericItemKind::AlwaysKeep) {
                    def_index.insert(name, idx);
                }
                items.push(NumericItem {
                    span: line_start..end,
                    kind,
                });
                pos = end;
                continue;
            }
            let end = scan_top_statement_end(source, pos);
            let stmt = &source[line_start..end];
            let kind = if stmt.starts_with('@')
                && let Some((name, after_sym)) = parse_at_symbol(stmt, 0)
                && let Some(eq_rel) = stmt[after_sym..].find('=')
            {
                let rhs = stmt[after_sym + eq_rel + 1..].trim_start();
                let mut is_local = false;
                for token in rhs.split_whitespace() {
                    match token {
                        "internal" | "private" => is_local = true,
                        "global" | "constant" | "alias" | "ifunc" => break,
                        _ => {}
                    }
                }
                if is_local && !name.starts_with("llvm.") {
                    let idx = items.len();
                    def_index.insert(name.to_owned(), idx);
                    NumericItemKind::InternalDef
                } else {
                    NumericItemKind::AlwaysKeep
                }
            } else {
                NumericItemKind::AlwaysKeep
            };
            items.push(NumericItem {
                span: line_start..end,
                kind,
            });
            pos = end;
        }

        let mut edges: Vec<Vec<usize>> = vec![Vec::new(); items.len()];
        for (idx, item) in items.iter().enumerate() {
            if matches!(item.kind, NumericItemKind::AlwaysKeep) {
                continue;
            }
            let mut targets = Vec::new();
            for_each_symbol_ref(&source[item.span.clone()], |sym| {
                if let Some(&target) = def_index.get(sym)
                    && target != idx
                {
                    targets.push(target);
                }
            });
            targets.sort_unstable();
            targets.dedup();
            edges[idx] = targets;
        }

        // Compute direct cross-family calls from each family's entries through internal helpers.
        let mut family_deps = [NumericFamilySet::EMPTY; 6];
        for family in NumericFamily::ALL {
            let mut visited = vec![false; items.len()];
            let mut queue = VecDeque::new();
            for (idx, item) in items.iter().enumerate() {
                if matches!(item.kind, NumericItemKind::WeakEntry { family: f } if f == family) {
                    visited[idx] = true;
                    queue.push_back(idx);
                }
            }
            while let Some(cur) = queue.pop_front() {
                for &next in &edges[cur] {
                    match items[next].kind {
                        NumericItemKind::WeakEntry { family: other } if other != family => {
                            family_deps[family as usize].insert(other);
                        }
                        NumericItemKind::WeakEntry { .. } | NumericItemKind::InternalDef => {
                            if !visited[next] {
                                visited[next] = true;
                                queue.push_back(next);
                            }
                        }
                        NumericItemKind::AlwaysKeep => {}
                    }
                }
            }
        }
        // Transitive closure over the 6-bit dependency matrix.
        for _ in 0..NumericFamily::ALL.len() {
            for family in NumericFamily::ALL {
                let mut cur = family_deps[family as usize].0;
                for dep in NumericFamily::ALL {
                    if (cur & dep.bit()) != 0 {
                        cur |= family_deps[dep as usize].0;
                    }
                }
                family_deps[family as usize] = NumericFamilySet(cur);
            }
        }

        Self {
            entries,
            unclassified_weak,
            family_deps,
            items,
            edges,
        }
    }

    /// Returns `set` closed under inter-family entry-point calls.
    pub(crate) fn close(&self, mut set: NumericFamilySet) -> NumericFamilySet {
        let orig = set;
        for family in NumericFamily::ALL {
            if orig.contains(family) {
                set.0 |= self.family_deps[family as usize].0;
            }
        }
        set
    }

    fn render(&self, source: &str, closed: NumericFamilySet) -> String {
        if closed.is_all() || !self.unclassified_weak.is_empty() {
            return source.to_owned();
        }
        let mut keep = vec![false; self.items.len()];
        let mut queue = VecDeque::new();
        for (idx, item) in self.items.iter().enumerate() {
            match item.kind {
                NumericItemKind::AlwaysKeep => keep[idx] = true,
                NumericItemKind::WeakEntry { family } if closed.contains(family) => {
                    keep[idx] = true;
                    queue.push_back(idx);
                }
                NumericItemKind::WeakEntry { .. } | NumericItemKind::InternalDef => {}
            }
        }
        while let Some(cur) = queue.pop_front() {
            for &next in &self.edges[cur] {
                if !keep[next] {
                    match self.items[next].kind {
                        NumericItemKind::InternalDef => {
                            keep[next] = true;
                            queue.push_back(next);
                        }
                        NumericItemKind::WeakEntry { family } if closed.contains(family) => {
                            keep[next] = true;
                            queue.push_back(next);
                        }
                        NumericItemKind::WeakEntry { .. } | NumericItemKind::AlwaysKeep => {}
                    }
                }
            }
        }
        let capacity: usize = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| keep[idx].then_some(item.span.len()))
            .sum();
        let mut out = String::with_capacity(capacity);
        for (idx, item) in self.items.iter().enumerate() {
            if keep[idx] {
                out.push_str(&source[item.span.clone()]);
            }
        }
        out
    }
}

pub(crate) fn numeric_families() -> &'static NumericFamilies {
    static FAMILIES: OnceLock<NumericFamilies> = OnceLock::new();
    FAMILIES.get_or_init(|| NumericFamilies::build(include_str!("runtime/numeric.ll")))
}

/// Returns the dependency-closed set of [`NumericFamily`] values referenced by `symbols`.
pub(crate) fn numeric_families_for(symbols: &RuntimeSymbols) -> NumericFamilySet {
    const PREFIXES: [&str; 4] = ["tsuzuri_soft_", "tsuzuri_bid", "tsuzuri_fix", "tsuzuri_rat"];
    if !PREFIXES.iter().any(|prefix| symbols.prefix(prefix)) {
        return NumericFamilySet::EMPTY;
    }
    let table = numeric_families();
    let mut set = NumericFamilySet::EMPTY;
    for prefix in PREFIXES {
        for sym in symbols.0.range(prefix.to_owned()..) {
            if !sym.starts_with(prefix) {
                break;
            }
            if let Some(&family) = table.entries.get(sym) {
                set.insert(family);
            }
        }
    }
    if set.is_empty() {
        return NumericFamilySet::EMPTY;
    }
    if !table.unclassified_weak.is_empty() {
        return NumericFamilySet::ALL;
    }
    table.close(set)
}

/// Returns `declare hidden ...` lines only for the `weak hidden` entries in `set` (closed under
/// family dependencies) so standalone builds without link inputs do not pollute `RuntimeSymbols`
/// with unused numeric families when IR symbols are recollected after PB15/PB43 passes (PB48).
pub(crate) fn numeric_declarations_for(set: NumericFamilySet) -> &'static str {
    if set.is_empty() {
        return "";
    }
    let table = numeric_families();
    let closed = table.close(set);
    if closed.is_all() || !table.unclassified_weak.is_empty() {
        return numeric_declarations();
    }
    static DECLS: [OnceLock<String>; 64] = [const { OnceLock::new() }; 64];
    DECLS[usize::from(closed.bits())]
        .get_or_init(|| {
            include_str!("runtime/numeric.ll")
                .lines()
                .filter(|line| {
                    line.starts_with("define weak hidden ")
                        && symbol(line)
                            .and_then(|name| table.entries.get(name))
                            .is_some_and(|&family| closed.contains(family))
                })
                .map(|line| declaration(line, "define weak hidden "))
                .collect()
        })
        .as_str()
}

/// Returns the deterministic LLVM IR slice of `numeric.ll` containing only the entries in `set`
/// (closed under family dependencies) and their reachable internal functions/constants, preserving
/// all type definitions, declarations, attribute groups, and metadata numbering (PB48).
pub(crate) fn numeric_source_for(set: NumericFamilySet) -> &'static str {
    if set.is_empty() {
        return "";
    }
    let table = numeric_families();
    let closed = table.close(set);
    if closed.is_all() || !table.unclassified_weak.is_empty() {
        return include_str!("runtime/numeric.ll");
    }
    static SOURCES: [OnceLock<String>; 64] = [const { OnceLock::new() }; 64];
    SOURCES[usize::from(closed.bits())]
        .get_or_init(|| table.render(include_str!("runtime/numeric.ll"), closed))
        .as_str()
}

/// Whether this build configuration has a prebuilt full `numeric` runtime object in the bundled
/// toolchain manifest (`scripts/toolchain/runtime.mjs:65-73`, PB48 D6). Strictly configuration-based
/// (never checks environment variables or manifest corruption) so output artifacts do not vary
/// with shell environment or fallback status.
pub(crate) fn prebuilt_numeric_config(
    tool_source: crate::driver::ToolSource,
    target: crate::driver::Target,
    cross: bool,
    optimization: crate::driver::OptLevel,
    cpu: crate::driver::Cpu,
) -> bool {
    tool_source == crate::driver::ToolSource::Bundled
        && cpu == crate::driver::Cpu::Generic
        && matches!(
            optimization,
            crate::driver::OptLevel::O0
                | crate::driver::OptLevel::O1
                | crate::driver::OptLevel::O2
                | crate::driver::OptLevel::O3
        )
        && ((target == crate::driver::Target::Native && !cross)
            || target == crate::driver::Target::Wasm32)
}

pub(crate) fn math_source() -> &'static str {
    static SOURCE: OnceLock<String> = OnceLock::new();
    SOURCE.get_or_init(|| {
        include_str!("runtime/math.ll")
            .split_inclusive('\n')
            .map(|line| {
                if line.starts_with("define internal ") && symbol(line).is_some_and(external_math) {
                    // Hidden, non-interposable definitions still inline within this module.
                    line.replacen("define internal ", "define hidden ", 1)
                } else {
                    line.to_owned()
                }
            })
            .collect()
    })
}

pub(crate) fn math_declarations() -> &'static str {
    static DECLARATIONS: OnceLock<String> = OnceLock::new();
    DECLARATIONS.get_or_init(|| {
        let mut output = String::new();
        let mut lines = include_str!("runtime/math.ll").lines();
        while let Some(line) = lines.next() {
            if !line.starts_with("define internal ") {
                continue;
            }
            let Some(name) = symbol(line) else { continue };
            if external_math(name) {
                output.push_str(&declaration(line, "define internal "));
            } else if inline_math(name) {
                // Keep these intrinsic wrappers in the caller, without generated attribute IDs.
                let end = line.rfind(')').expect("math parameters");
                output.push_str(&line[..=end]);
                output.push_str(" {\n");
                for body in lines.by_ref() {
                    output.push_str(body);
                    output.push('\n');
                    if body == "}" {
                        break;
                    }
                }
            }
        }
        for (name, ty) in [
            ("sqrt.f32", "float"),
            ("sqrt.f64", "double"),
            ("fabs.f32", "float"),
            ("fabs.f64", "double"),
        ] {
            output.push_str(&format!("declare {ty} @llvm.{name}({ty})\n"));
        }
        output
    })
}

/// Whether this invocation could consume a prebuilt runtime object from a bundled distribution
/// (the identity-independent checks of [`prebuilt`], PB51 D8).
pub(crate) fn prebuilt_possible() -> bool {
    prebuilt_distribution_root().is_some()
}

fn prebuilt_distribution_root() -> Option<PathBuf> {
    if ["TSUZURI_ZIG", "TSUZURI_LLVM_CLANG"]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
    {
        return None;
    }
    if crate::driver::resolve_tool("TSUZURI_CLANG", "clang").0 != crate::driver::ToolSource::Bundled
    {
        return None;
    }
    crate::driver::distribution_root()
}

/// Distribution objects are relocatable but only valid with the exact bundled toolchain.
pub(crate) fn prebuilt(
    unit: &str,
    source: &str,
    args: &[OsString],
    identity: Option<&crate::cache::ToolIdentity>,
) -> io::Result<Option<Vec<u8>>> {
    let Some(root) = prebuilt_distribution_root() else {
        return Ok(None);
    };
    let Some(identity) = identity else {
        return Ok(None);
    };
    load_prebuilt(&root, unit, source, args, identity)
}

fn load_prebuilt(
    root: &Path,
    unit: &str,
    source: &str,
    args: &[OsString],
    identity: &crate::cache::ToolIdentity,
) -> io::Result<Option<Vec<u8>>> {
    let directory = root.join("share/runtime");
    let manifest = match read_regular(&directory.join("manifest.json"), 4 * 1024 * 1024) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let value: serde_json::Value = serde_json::from_slice(&manifest)?;
    if value["format"] != 2
        || value["os"] != std::env::consts::OS
        || value["arch"] != std::env::consts::ARCH
    {
        return Ok(None);
    }
    let Some(resource_fingerprint) = value["resource_fingerprint"].as_str() else {
        return Ok(None);
    };
    if !identity.matches_bundled_resources(resource_fingerprint) {
        return Ok(None);
    }
    let Some(environment) = value["environment"].as_object() else {
        return Ok(None);
    };
    if environment.len() != PREBUILT_ENVIRONMENT.len()
        || PREBUILT_ENVIRONMENT
            .iter()
            .any(|name| !environment.contains_key(*name))
    {
        return Ok(None);
    }
    for (name, expected) in environment {
        let current = std::env::var_os(name);
        let actual = match current.as_ref().map(|value| value.to_str()) {
            Some(None) => return Ok(None),
            Some(Some(value)) => Some(value),
            None => None,
        };
        if !(expected.is_null() || expected.is_string()) || actual != expected.as_str() {
            return Ok(None);
        }
    }
    let Some(tools) = value["tools"].as_object() else {
        return Ok(None);
    };
    let suffix = std::env::consts::EXE_SUFFIX;
    if !tools.contains_key(&format!("bin/tsuzuri-clang{suffix}"))
        || !tools.contains_key(&format!("bin/clang{suffix}"))
        || (unit == "native-c"
            && !(cfg!(windows) && std::env::consts::ARCH == "aarch64")
            && !tools.contains_key(&format!("zig/zig{suffix}")))
    {
        return Ok(None);
    }
    for (name, expected) in tools {
        if !safe_relative(name) {
            return Ok(None);
        }
        if !expected
            .as_str()
            .is_some_and(|expected| identity.matches_bundled_tool(name, expected))
        {
            return Ok(None);
        }
    }
    let args: Option<Vec<_>> = args.iter().map(|arg| arg.to_str()).collect();
    let Some(args) = args else { return Ok(None) };
    let Some(entries) = value["objects"].as_array() else {
        return Ok(None);
    };
    let hash = digest(source.as_bytes());
    for entry in entries {
        if entry["unit"] != unit
            || entry["source"] != hash
            || entry["args"] != serde_json::json!(args)
        {
            continue;
        }
        let Some(name) = entry["file"].as_str() else {
            return Ok(None);
        };
        if !safe_relative(name) || Path::new(name).components().count() != 1 {
            return Ok(None);
        }
        let bytes = read_regular(&directory.join(name), 256 * 1024 * 1024)?;
        if entry["size"].as_u64() != Some(bytes.len() as u64) || entry["sha256"] != digest(&bytes) {
            return Ok(None);
        }
        return Ok(Some(bytes));
    }
    Ok(None)
}

fn safe_relative(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('\\')
        && PathBuf::from(name)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_symbols_ignore_literals_comments_and_prefix_collisions() {
        let mut symbols = RuntimeSymbols::collect(
            "@data = constant [40 x i8] c\"@tsuzuri_soft_op(\\00@tsuzuri_math_sin_f64(\"\n\
             ; call void @tz.rec.fake()\n\
             call void @tsuzuri_soft_cast(ptr %a, ptr %b, i32 0, i32 0)\n\
             call void @tz.alloc.check(i64 1)\n",
        );
        assert!(symbols.contains("tsuzuri_soft_cast"));
        assert!(!symbols.contains("tsuzuri_soft_op"));
        assert!(!symbols.contains("tz.alloc"));
        assert!(symbols.prefix("tz.alloc"));
        assert!(!symbols.prefix("tsuzuri_math_"));
        assert!(!symbols.prefix("tz.rec."));
        // M24: a quoted name is a name; a string constant is not.
        symbols.extend(
            "@\"OBJC_CLASS_$_NSWindow\" = external global [0 x i8]\n\
             @tz.objc.classref.NSWindow = internal global ptr @\"OBJC_CLASS_$_NSWindow\"\n\
             @s = constant [6 x i8] c\"@\\22x\\22\\00\"\n",
        );
        assert!(symbols.contains("OBJC_CLASS_$_NSWindow"));
        assert!(symbols.contains("tz.objc.classref.NSWindow"));
        assert!(!symbols.contains("x"));
        let mut output = String::new();
        symbols.append(
            &mut output,
            "define void @tz.display.integer() { call void @tsuzuri_soft_format() }\n",
        );
        assert!(symbols.contains("tsuzuri_soft_format"));
    }

    #[test]
    fn runtime_declarations_follow_generated_sources() {
        let source = include_str!("runtime/numeric.ll");
        assert_eq!(
            numeric_declarations().lines().count(),
            source
                .lines()
                .filter(|line| line.starts_with("define weak hidden "))
                .count()
        );
        assert!(!numeric_declarations().contains('%'));
        assert!(!numeric_declarations().contains("@llvm.trap"));
        assert!(math_source().contains("define hidden double @tsuzuri_math_sin_f64"));
        assert!(
            math_declarations().contains("define internal noundef double @tsuzuri_math_sqrt_f64")
        );
        assert!(!math_declarations().contains("define internal double @tsuzuri_math_sin_f64"));
        assert!(math_declarations().contains("declare hidden double @tsuzuri_math_sin_f64"));
    }

    #[test]
    fn prebuilt_paths_cannot_escape_distribution() {
        for name in ["../object", "/object", "a/../object", r"a\object", ""] {
            assert!(!safe_relative(name), "{name}");
        }
        assert!(safe_relative("bin/clang"));
    }

    #[test]
    fn numeric_family_partition_covers_every_entry_and_is_self_contained() {
        let source = include_str!("runtime/numeric.ll");
        let table = numeric_families();
        // S1: every `weak hidden` entry belongs to exactly one family (no hard-coded counts).
        assert!(
            table.unclassified_weak.is_empty(),
            "unclassified weak hidden entries in numeric.ll: {:?}",
            table.unclassified_weak
        );
        let weak_in_source: BTreeSet<String> = source
            .lines()
            .filter(|line| line.starts_with("define weak hidden "))
            .map(|line| symbol(line).expect("weak hidden header symbol").to_owned())
            .collect();
        let entries_in_table: BTreeSet<String> = table.entries.keys().cloned().collect();
        assert_eq!(entries_in_table, weak_in_source);
        // PM25 entries land in soft-format and pull in `tsuzuri_format_limbs_decimal`.
        for entry in [
            "tsuzuri_soft_format",
            "tsuzuri_soft_format_spec",
            "tsuzuri_soft_parse",
            "tsuzuri_soft_format_fixed",
            "tsuzuri_soft_format_exponent",
            "tsuzuri_soft_format_fixed_small",
        ] {
            assert_eq!(
                table.entries.get(entry).copied(),
                Some(NumericFamily::SoftFormat),
                "expected {entry} in soft-format"
            );
        }
        let mut soft_format_only = NumericFamilySet::EMPTY;
        soft_format_only.insert(NumericFamily::SoftFormat);
        let sf_source = numeric_source_for(soft_format_only);
        assert!(sf_source.contains("@tsuzuri_format_limbs_decimal("));
        assert!(!sf_source.contains("define weak hidden i32 @tsuzuri_rat64_op("));
        assert!(!sf_source.contains("define weak hidden i64 @tsuzuri_bid64_add("));

        // Verify metadata and attribute group lines match full `numeric.ll` verbatim.
        let full_meta_and_attrs: Vec<&str> = source
            .lines()
            .filter(|line| line.starts_with('!') || line.starts_with("attributes #"))
            .collect();

        // Collect all unique non-empty dependency-closed subsets and verify every one is
        // deterministic, preserves metadata/attributes, and has no dangling `@symbol` refs.
        let mut closed_sets = BTreeSet::new();
        for bits in 1u8..=NumericFamilySet::ALL_MASK {
            closed_sets.insert(table.close(NumericFamilySet(bits)));
        }
        assert!(
            !closed_sets.is_empty(),
            "expected closed non-empty family subsets"
        );
        // Verify bid32 and bid64 close over soft-format and soft-arith.
        for bid in [NumericFamily::Bid32, NumericFamily::Bid64] {
            let mut s = NumericFamilySet::EMPTY;
            s.insert(bid);
            let closed = table.close(s);
            assert!(closed.contains(NumericFamily::SoftFormat));
            assert!(closed.contains(NumericFamily::SoftArith));
        }

        for closed in closed_sets {
            let text_a = table.render(source, closed);
            let text_b = table.render(source, closed);
            assert_eq!(text_a, text_b, "non-deterministic render for {closed:?}");
            assert_eq!(text_a, numeric_source_for(closed));

            let subset_meta_and_attrs: Vec<&str> = text_a
                .lines()
                .filter(|line| line.starts_with('!') || line.starts_with("attributes #"))
                .collect();
            assert_eq!(
                subset_meta_and_attrs, full_meta_and_attrs,
                "metadata/attribute lines changed for {closed:?}"
            );

            // Collect every defined or declared symbol in `text_a`, then verify every `@ref` resolves.
            let mut defined_or_declared: BTreeSet<String> = BTreeSet::new();
            let mut refs: BTreeSet<String> = BTreeSet::new();
            let mut pos = 0usize;
            while pos < text_a.len() {
                if text_a[pos..].starts_with("define ")
                    && let Some((end, name, _)) = scan_define(&text_a, pos, false)
                {
                    defined_or_declared.insert(name);
                    for_each_symbol_ref(&text_a[pos..end], |sym| {
                        refs.insert(sym.to_owned());
                    });
                    pos = end;
                    continue;
                }
                let end = scan_top_statement_end(&text_a, pos);
                let stmt = &text_a[pos..end];
                if stmt.starts_with("declare ") {
                    for_each_symbol_ref(stmt, |sym| {
                        defined_or_declared.insert(sym.to_owned());
                    });
                } else if stmt.starts_with('@')
                    && let Some((name, after_sym)) = parse_at_symbol(stmt, 0)
                {
                    defined_or_declared.insert(name.to_owned());
                    for_each_symbol_ref(&stmt[after_sym..], |sym| {
                        refs.insert(sym.to_owned());
                    });
                }
                pos = end;
            }
            for sym in &refs {
                assert!(
                    sym.starts_with("llvm.") || defined_or_declared.contains(sym),
                    "dangling symbol @{sym} in numeric subset {}",
                    closed.unit_name()
                );
            }
        }
    }

    #[test]
    fn prebuilt_numeric_config_matches_runtime_bundle_matrix() {
        use crate::driver::{Cpu, OptLevel, Target, ToolSource};

        for source in [ToolSource::Bundled, ToolSource::Path, ToolSource::Env] {
            for target in [Target::Native, Target::Wasm32, Target::Wasm64] {
                for cross in [false, true] {
                    for opt in [
                        OptLevel::O0,
                        OptLevel::O1,
                        OptLevel::O2,
                        OptLevel::O3,
                        OptLevel::Os,
                        OptLevel::Oz,
                    ] {
                        for cpu in [Cpu::Generic, Cpu::Native] {
                            let expected = source == ToolSource::Bundled
                                && cpu == Cpu::Generic
                                && matches!(
                                    opt,
                                    OptLevel::O0 | OptLevel::O1 | OptLevel::O2 | OptLevel::O3
                                )
                                && ((target == Target::Native && !cross)
                                    || target == Target::Wasm32);
                            assert_eq!(
                                prebuilt_numeric_config(source, target, cross, opt, cpu),
                                expected,
                                "mismatch for ({source:?}, {target:?}, cross={cross}, {opt:?}, {cpu:?})"
                            );
                        }
                    }
                }
            }
        }
    }
}
