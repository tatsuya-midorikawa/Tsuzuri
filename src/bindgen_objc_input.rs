//! The input half of `tsuzuri bindgen --objc` (M07): reads what Clang prints without knowing
//! how a declaration maps to Tsuzuri.
//!
//! - [`Splitter`] cuts the elements of the translation unit's `inner` array out of the JSON AST
//!   while it streams, so a framework's AST (AppKit: about 390 MB) is never one `Value`.
//! - [`FileTracker`] and [`visit`] follow Clang's elided `file` keys in the order Clang printed
//!   them (the C path's `Tracker`, with owned file names because each element is dropped after
//!   it is read).
//! - [`symbol_graph_availability`] reads the macOS availability of each USR from a
//!   `clang -extract-api` symbol graph.
//! - [`swift_attr_at`] reads the argument of a `swift_attr` from its spelling range, and
//!   [`optional_members`] decides a protocol's `@optional` members by a lexical scan (D14).

use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::Value;

/// The most bytes one element of the translation unit may have.
pub const MAX_ELEMENT_BYTES: usize = crate::bindgen::MAX_AST_BYTES;
/// The most bytes bindgen reads from one JSON AST stream (about five times AppKit).
pub const MAX_STREAM_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The most bytes bindgen reads from one header for a spelling range or a protocol scan.
pub const MAX_SOURCE_BYTES: usize = crate::bindgen::MAX_AST_BYTES;

/// Why the JSON AST stream could not be split.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SplitError {
    /// The stream is not the JSON object of a translation unit, or it ends early.
    Malformed(String),
    /// One element exceeds [`MAX_ELEMENT_BYTES`].
    TooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Before the opening `{` of the translation unit.
    Start,
    /// Inside the translation unit object.
    Root,
    /// After its closing `}`: only whitespace may follow.
    Done,
}

/// Splits the `inner` array of a `TranslationUnitDecl` JSON object into its elements while the
/// bytes arrive in chunks of any size. Strings and nesting are tracked byte by byte, so a chunk
/// boundary can fall anywhere, including inside a string or an escape.
pub struct Splitter {
    phase: Phase,
    depth: usize,
    in_string: bool,
    escape: bool,
    /// At depth 1, whether the next string is a key.
    expect_key: bool,
    capturing_key: bool,
    key: Vec<u8>,
    last_key: Vec<u8>,
    /// Inside the root's `inner` array (depth 2).
    inner: bool,
    element: Vec<u8>,
    in_element: bool,
}

impl Default for Splitter {
    fn default() -> Self {
        Self::new()
    }
}

impl Splitter {
    pub fn new() -> Self {
        Self {
            phase: Phase::Start,
            depth: 0,
            in_string: false,
            escape: false,
            expect_key: false,
            capturing_key: false,
            key: Vec::new(),
            last_key: Vec::new(),
            inner: false,
            element: Vec::new(),
            in_element: false,
        }
    }

    /// Feeds `bytes` and calls `sink` with each complete element, in order.
    pub fn push(
        &mut self,
        bytes: &[u8],
        sink: &mut dyn FnMut(&[u8]) -> Result<(), SplitError>,
    ) -> Result<(), SplitError> {
        for &byte in bytes {
            match self.phase {
                Phase::Start => {
                    if byte.is_ascii_whitespace() {
                        continue;
                    }
                    if byte != b'{' {
                        return Err(SplitError::Malformed(
                            "the AST does not start with a JSON object".into(),
                        ));
                    }
                    self.phase = Phase::Root;
                    self.depth = 1;
                    self.expect_key = true;
                }
                Phase::Done => {
                    if !byte.is_ascii_whitespace() {
                        return Err(SplitError::Malformed(
                            "the AST has data after the translation unit".into(),
                        ));
                    }
                }
                Phase::Root => {
                    if self.in_element {
                        if self.element.len() >= MAX_ELEMENT_BYTES {
                            return Err(SplitError::TooLarge);
                        }
                        self.element.push(byte);
                    }
                    if self.in_string {
                        if self.escape {
                            self.escape = false;
                            if self.capturing_key {
                                self.key.push(byte);
                            }
                        } else if byte == b'\\' {
                            self.escape = true;
                            if self.capturing_key {
                                self.key.push(byte);
                            }
                        } else if byte == b'"' {
                            self.in_string = false;
                            if self.capturing_key {
                                self.capturing_key = false;
                                self.last_key = std::mem::take(&mut self.key);
                            }
                        } else if self.capturing_key {
                            self.key.push(byte);
                        }
                        continue;
                    }
                    match byte {
                        b'"' => {
                            if self.depth == 2 && self.inner {
                                return Err(SplitError::Malformed(
                                    "an element of the translation unit is not an object".into(),
                                ));
                            }
                            self.in_string = true;
                            if self.depth == 1 && self.expect_key {
                                self.capturing_key = true;
                                self.expect_key = false;
                                self.key.clear();
                            }
                        }
                        b'{' | b'[' => {
                            if self.depth == 1 {
                                if self.expect_key {
                                    return Err(SplitError::Malformed(
                                        "the translation unit object has a value where a key belongs"
                                            .into(),
                                    ));
                                }
                                self.inner = byte == b'[' && self.last_key == b"inner";
                            } else if self.depth == 2 && self.inner {
                                if byte != b'{' {
                                    return Err(SplitError::Malformed(
                                        "an element of the translation unit is not an object"
                                            .into(),
                                    ));
                                }
                                self.in_element = true;
                                self.element.clear();
                                self.element.push(byte);
                            }
                            self.depth += 1;
                        }
                        b'}' | b']' => {
                            if self.depth == 0 {
                                return Err(SplitError::Malformed("unbalanced JSON".into()));
                            }
                            self.depth -= 1;
                            if self.depth == 2 && self.in_element {
                                self.in_element = false;
                                sink(&self.element)?;
                                self.element.clear();
                            } else if self.depth == 1 {
                                self.inner = false;
                            } else if self.depth == 0 {
                                if byte != b'}' {
                                    return Err(SplitError::Malformed("unbalanced JSON".into()));
                                }
                                self.phase = Phase::Done;
                            }
                        }
                        b',' if self.depth == 1 => self.expect_key = true,
                        b',' => {}
                        _ if self.depth == 2 && self.inner && !byte.is_ascii_whitespace() => {
                            return Err(SplitError::Malformed(
                                "an element of the translation unit is not an object".into(),
                            ));
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    /// Checks that the stream ended after the translation unit.
    pub fn finish(&self) -> Result<(), SplitError> {
        if self.phase == Phase::Done {
            Ok(())
        } else {
            Err(SplitError::Malformed(
                "the AST ends before the translation unit is complete".into(),
            ))
        }
    }
}

/// The file of the location Clang printed last. Clang writes `file` only when it differs from the
/// previously written location, so every location is visited in Clang's order: `loc` (spelling,
/// then expansion), `range` (begin, then end), then the children (`array_filler`, `inner`).
#[derive(Clone, Debug, Default)]
pub struct FileTracker {
    pub current: Option<Rc<str>>,
}

impl FileTracker {
    fn bare(&mut self, location: &Value) {
        // `includedFrom` also has a `file`, but Clang does not count it as written.
        if let Some(file) = location.get("file").and_then(Value::as_str)
            && self.current.as_deref() != Some(file)
        {
            self.current = Some(Rc::from(file));
        }
    }

    fn location(&mut self, location: Option<&Value>) {
        let Some(location) = location else {
            return;
        };
        let spelling = location.get("spellingLoc");
        let expansion = location.get("expansionLoc");
        if spelling.is_none() && expansion.is_none() {
            self.bare(location);
        }
        for part in [spelling, expansion].into_iter().flatten() {
            self.bare(part);
        }
    }
}

/// Where a node's locations are, as known only while walking in Clang's order.
#[derive(Clone, Debug, Default)]
pub struct NodeFiles {
    /// The file of the node's `loc`: the expansion's file for a macro expansion.
    pub loc: Option<Rc<str>>,
    /// The file of the spelling of `loc` (the same as `loc` when there is no expansion).
    pub loc_spelling: Option<Rc<str>>,
    /// Whether `loc` is a macro expansion (it has `spellingLoc` and `expansionLoc`).
    pub loc_in_macro: bool,
    /// The files of `range.begin.spellingLoc` and `range.end.spellingLoc`.
    pub begin_spelling: Option<Rc<str>>,
    pub end_spelling: Option<Rc<str>>,
}

/// Walks `node` and its children in Clang's order, keeping `tracker` current, and calls `visit`
/// with each node, its depth (0 for `node`), and its files. Nesting is bounded by `serde_json`'s
/// limit of 128, which bounds the recursion.
pub fn visit<'v>(
    node: &'v Value,
    tracker: &mut FileTracker,
    depth: usize,
    visit_node: &mut dyn FnMut(&'v Value, usize, &NodeFiles),
) {
    let mut files = NodeFiles::default();
    if let Some(location) = node.get("loc") {
        let spelling = location.get("spellingLoc");
        let expansion = location.get("expansionLoc");
        if spelling.is_none() && expansion.is_none() {
            tracker.bare(location);
            files.loc_spelling = tracker.current.clone();
        } else {
            if let Some(spelling) = spelling {
                tracker.bare(spelling);
                files.loc_spelling = tracker.current.clone();
            }
            if let Some(expansion) = expansion {
                tracker.bare(expansion);
            }
            files.loc_in_macro = spelling.is_some() && expansion.is_some();
        }
        files.loc = tracker.current.clone();
    }
    if let Some(range) = node.get("range") {
        for (key, slot) in [("begin", 0), ("end", 1)] {
            let Some(bound) = range.get(key) else {
                continue;
            };
            let spelling = bound.get("spellingLoc");
            let expansion = bound.get("expansionLoc");
            if spelling.is_none() && expansion.is_none() {
                tracker.bare(bound);
            } else if let Some(spelling) = spelling {
                tracker.bare(spelling);
            }
            let spelled = tracker.current.clone();
            if let Some(expansion) = expansion {
                tracker.bare(expansion);
            }
            if slot == 0 {
                files.begin_spelling = spelled;
            } else {
                files.end_spelling = spelled;
            }
        }
    }
    visit_node(node, depth, &files);
    for key in ["array_filler", "inner"] {
        for child in node
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            visit(child, tracker, depth + 1, visit_node);
        }
    }
}

/// Only advances `tracker` over `node`, as [`visit`] would.
pub fn skip(node: &Value, tracker: &mut FileTracker) {
    tracker.location(node.get("loc"));
    if let Some(range) = node.get("range") {
        tracker.location(range.get("begin"));
        tracker.location(range.get("end"));
    }
    for key in ["array_filler", "inner"] {
        for child in node
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            skip(child, tracker);
        }
    }
}

/// A `major.minor.patch` version as the symbol graph writes it.
pub type Version = (u64, u64, u64);

/// The macOS availability of one symbol.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Availability {
    pub introduced: Option<Version>,
    pub deprecated: Option<Version>,
    pub obsoleted: Option<Version>,
    pub unavailable: bool,
}

fn version(value: Option<&Value>) -> Result<Option<Version>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let part = |key| -> Result<u64, String> {
        match value.get(key) {
            None => Ok(0),
            Some(part) => part.as_u64().ok_or_else(|| {
                format!("the symbol graph has a version part '{key}' that is not a number")
            }),
        }
    };
    Ok(Some((part("major")?, part("minor")?, part("patch")?)))
}

/// Reads `symbols[].identifier.precise` and the `availability` entries whose `domain` is `macos`.
/// Symbols without such an entry are left out.
pub fn symbol_graph_availability(bytes: &[u8]) -> Result<BTreeMap<String, Availability>, String> {
    let graph: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("the symbol graph is not JSON ({error})"))?;
    let symbols = graph
        .get("symbols")
        .and_then(Value::as_array)
        .ok_or("the symbol graph has no 'symbols' array")?;
    let mut table = BTreeMap::new();
    for symbol in symbols {
        let precise = symbol
            .get("identifier")
            .and_then(|identifier| identifier.get("precise"))
            .and_then(Value::as_str)
            .ok_or("a symbol of the symbol graph has no 'identifier.precise'")?;
        let Some(entries) = symbol.get("availability") else {
            continue;
        };
        let entries = entries
            .as_array()
            .ok_or("a symbol's 'availability' is not an array")?;
        for entry in entries {
            if entry.get("domain").and_then(Value::as_str) != Some("macos") {
                continue;
            }
            let availability = Availability {
                introduced: version(entry.get("introduced"))?,
                deprecated: version(entry.get("deprecated"))?,
                obsoleted: version(entry.get("obsoleted"))?,
                unavailable: entry
                    .get("isUnconditionallyUnavailable")
                    .and_then(Value::as_bool)
                    == Some(true),
            };
            table.insert(precise.to_owned(), availability);
        }
    }
    Ok(table)
}

/// The Swift annotation that bindgen reads from a class's `swift_attr`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwiftAttr {
    MainActor,
    Sendable,
}

/// Reads `swift_attr("@MainActor")` or `swift_attr("@Sendable")` (also spelled `__swift_attr__`)
/// from `text[begin..end]`. `"@UIActor"`, the spelling of `NS_SWIFT_UI_ACTOR` up to the macOS 15
/// SDK, is `@MainActor`, as in Swift's Clang importer. Any other string, a range outside the text,
/// and a range that does not hold exactly that spelling are "no annotation".
pub fn swift_attr_at(text: &[u8], begin: usize, end: usize) -> Option<SwiftAttr> {
    let spelled = std::str::from_utf8(text.get(begin..end)?).ok()?;
    let rest = spelled
        .strip_prefix("__swift_attr__")
        .or_else(|| spelled.strip_prefix("swift_attr"))?
        .trim_start();
    let argument = rest.strip_prefix('(')?.strip_suffix(')')?.trim();
    match argument {
        "\"@MainActor\"" | "\"@UIActor\"" => Some(SwiftAttr::MainActor),
        "\"@Sendable\"" => Some(SwiftAttr::Sendable),
        _ => None,
    }
}

/// The position of the newline that ends the line at `from` (or `limit`), past backslash-newline
/// continuations (LF or CRLF).
fn line_end(text: &[u8], mut from: usize, limit: usize) -> usize {
    while from < limit {
        match text[from] {
            b'\\' if text.get(from + 1) == Some(&b'\n') => from += 2,
            b'\\' if text.get(from + 1) == Some(&b'\r') && text.get(from + 2) == Some(&b'\n') => {
                from += 3
            }
            b'\n' => break,
            _ => from += 1,
        }
    }
    from
}

/// D14: whether each member at `members` (byte offsets of the members' `loc`, in the protocol's
/// file) is `@optional`, by scanning `text` from `start` (the protocol's name) to each member and
/// taking the last `@optional` or `@required`, skipping comments, string and character literals,
/// and `#pragma` lines. `None` when a preprocessor line other than `#pragma` comes before a member,
/// or when an offset is out of order or outside the text: the protocol's members are then not
/// known.
pub fn optional_members(text: &[u8], start: usize, members: &[usize]) -> Option<Vec<bool>> {
    let mut order: Vec<(usize, usize)> = members
        .iter()
        .copied()
        .enumerate()
        .map(|(i, o)| (o, i))
        .collect();
    order.sort();
    let mut flags = vec![false; members.len()];
    let mut optional = false;
    let mut position = start;
    let mut line_start = position == 0 || text.get(position.wrapping_sub(1)) == Some(&b'\n');
    for (offset, index) in order {
        if offset < position || offset > text.len() {
            return None;
        }
        while position < offset {
            let byte = text[position];
            match byte {
                b'\n' => {
                    line_start = true;
                    position += 1;
                    continue;
                }
                b' ' | b'\t' | b'\r' | b'\x0c' => {
                    position += 1;
                    continue;
                }
                b'#' if line_start => {
                    let mut cursor = position + 1;
                    while cursor < offset && matches!(text[cursor], b' ' | b'\t') {
                        cursor += 1;
                    }
                    let word_end = text[cursor..offset]
                        .iter()
                        .position(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_')
                        .map_or(offset, |length| cursor + length);
                    if &text[cursor..word_end] != b"pragma" {
                        return None;
                    }
                    // The directive ends at a newline that no backslash continues.
                    position = line_end(text, word_end, offset);
                    continue;
                }
                b'/' if text.get(position + 1) == Some(&b'/') => {
                    // So does a `//` comment.
                    position = line_end(text, position + 2, offset);
                    continue;
                }
                b'/' if text.get(position + 1) == Some(&b'*') => {
                    let close = text[position + 2..]
                        .windows(2)
                        .position(|pair| pair == b"*/")?;
                    // A block comment is whitespace to the preprocessor: a directive may follow
                    // it on its line, and one with a newline starts a new line.
                    if text[position + 2..position + 2 + close].contains(&b'\n') {
                        line_start = true;
                    }
                    position += 2 + close + 2;
                    continue;
                }
                b'"' | b'\'' => {
                    let mut cursor = position + 1;
                    loop {
                        match text.get(cursor)? {
                            b'\\' => cursor += 2,
                            b'\n' => return None,
                            quote if *quote == byte => break,
                            _ => cursor += 1,
                        }
                    }
                    position = cursor + 1;
                    line_start = false;
                    continue;
                }
                b'@' => {
                    let word_end = text[position + 1..]
                        .iter()
                        .position(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_')
                        .map_or(text.len(), |length| position + 1 + length);
                    match &text[position + 1..word_end] {
                        b"optional" => optional = true,
                        b"required" => optional = false,
                        _ => {}
                    }
                    position = word_end;
                }
                _ => position += 1,
            }
            line_start = false;
        }
        flags[index] = optional;
    }
    Some(flags)
}
