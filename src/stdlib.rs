//! Standard library sources embedded in the compiler (GUIDE D-07).

use crate::syntax::TokenKind;
pub use tsuzuri_stdlib::{
    NAMESPACE, RESERVED_MODULES, SOURCES, embedded_index, is_embedded_source, is_reserved_module,
    module_name, opaque_record,
};

pub(crate) struct CachedStdProgram {
    pub(crate) full: Box<[u8]>,
    pub(crate) source_kind: Option<crate::syntax::SourceKind>,
}

/// Decodes the pre-parsed embedded `std` source at `index` with spans bound to `source_id`.
pub(crate) fn cached_program(index: usize, source_id: usize) -> Option<crate::syntax::Program> {
    use std::sync::OnceLock;
    static PARSED: OnceLock<Box<[OnceLock<Option<CachedStdProgram>>]>> = OnceLock::new();
    let slots = PARSED.get_or_init(|| (0..SOURCES.len()).map(|_| OnceLock::new()).collect());
    let cached = slots.get(index)?.get_or_init(|| {
        let (path, text) = SOURCES[index];
        let program =
            crate::parser::parse_with_source_all(text, 0, crate::syntax::Edition::LATEST).ok()?;
        let full = crate::syntax_codec::encode(&program, 0, crate::syntax_codec::Mode::Full)
            .ok()?
            .into_boxed_slice();
        let source_kind = path
            .rsplit_once('.')
            .and_then(|(_, ext)| crate::syntax::SourceKind::from_extension(ext));
        Some(CachedStdProgram { full, source_kind })
    });
    let cached = cached.as_ref()?;
    let mut program = crate::syntax_codec::decode(&cached.full, source_id).ok()?;
    program.source_kind = cached.source_kind;
    Some(program)
}

/// A std module that only a program naming it can reach (D-40). Commands that
/// build or check a program load it only when a user source contains one of
/// `names`, so programs that do not use it neither type-check nor emit it.
/// User code names its declarations only qualified (`Json.Value`, `Arena.Handle`).
pub(crate) struct OptIn {
    pub module: &'static str,
    /// The identifiers that can refer to the module from user code: its name and
    /// the builtin classes it gives instances for types it does not declare.
    /// `opt_in_modules_are_reached_only_through_their_names` keeps the list complete.
    pub names: &'static [&'static str],
    /// The `@alias` names of its computation builder: lowercase identifiers that stand for the
    /// module in `alias { ... }`. The test above keeps this list complete too.
    pub aliases: &'static [&'static str],
    /// The opt-in modules that its own source refers to.
    pub uses: &'static [&'static str],
}

pub(crate) const OPT_IN: &[OptIn] = &[
    OptIn {
        module: "Alloc",
        names: &["Alloc"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Arena",
        names: &["Arena"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "PriorityQueue",
        names: &["PriorityQueue"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "SmallBytes",
        names: &["SmallBytes"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "SmallVec",
        names: &["SmallVec"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "BumpArena",
        names: &["BumpArena"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Iter",
        names: &["Iter"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Regex",
        names: &["Regex", "RegexText"],
        aliases: &[],
        uses: &["Unicode", "RegexText"],
    },
    OptIn {
        module: "Unicode",
        names: &["Unicode"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Json",
        names: &["Json", "Encode", "Decode"],
        aliases: &[],
        uses: &["Map", "Set"],
    },
    OptIn {
        module: "Cbor",
        names: &["Cbor"],
        aliases: &[],
        uses: &["BigInt", "Json"],
    },
    OptIn {
        module: "Bench",
        names: &["Bench"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Bytes",
        names: &["Bytes"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "ByteWriter",
        names: &["ByteWriter"],
        aliases: &[],
        uses: &["Bytes"],
    },
    // E24: `BufIo` holds the standard instances of `ByteStream.ByteRead` and `ByteStream.ByteWrite`
    // (`File.Handle`, `Net.TcpStream`, `Vec<ubyte>`...), so naming `ByteStream`, `ByteRead` or
    // `ByteWrite` loads `BufIo` (which in turn loads `ByteStream` and `Net`).
    OptIn {
        module: "BufIo",
        names: &["BufIo", "ByteStream", "ByteRead", "ByteWrite"],
        aliases: &[],
        uses: &["ByteStream", "Net"],
    },
    OptIn {
        module: "ByteStream",
        names: &["ByteStream"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Checksum",
        names: &["Checksum"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Gen",
        names: &["Gen", "Arbitrary"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Slice",
        names: &["Slice"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Matrix",
        names: &["Matrix"],
        aliases: &[],
        uses: &["Parallel"],
    },
    OptIn {
        module: "Net",
        names: &["Net"],
        aliases: &[],
        uses: &["Context"],
    },
    OptIn {
        module: "Atomic",
        names: &["Atomic"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Mutex",
        names: &["Mutex"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "MatrixView",
        names: &["MatrixView"],
        aliases: &[],
        uses: &["Matrix", "Slice"],
    },
    OptIn {
        module: "Tensor",
        names: &["Tensor"],
        aliases: &[],
        uses: &["Complex", "Matrix", "MatrixView", "Parallel", "Slice"],
    },
    // The old names of DataChannel are `Channel.bounded` and the like (TZ03): they resolve as their
    // replacements while they are reported (E1040), so a program that names Channel loads it too.
    OptIn {
        module: "DataChannel",
        names: &["DataChannel", "Channel"],
        aliases: &[],
        uses: &[],
    },
    // A direction handle's try operations return the unions of Channel, and `Channel.send_only`
    // returns a SendOnly: the three modules load together (TZ03 Phase 2).
    OptIn {
        module: "Channel",
        names: &["Channel", "SendOnly", "ReceiveOnly"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "SendOnly",
        names: &["SendOnly", "Channel"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "ReceiveOnly",
        names: &["ReceiveOnly", "Channel"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Timer",
        names: &["Timer"],
        aliases: &[],
        uses: &["Channel"],
    },
    OptIn {
        module: "Ticker",
        names: &["Ticker"],
        aliases: &[],
        uses: &["Channel"],
    },
    OptIn {
        module: "WaitGroup",
        names: &["WaitGroup"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Once",
        names: &["Once"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "OnceValue",
        names: &["OnceValue"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "RwMutex",
        names: &["RwMutex"],
        aliases: &[],
        uses: &[],
    },
    // `Cond.wait_with` takes a Mutex: a program that waits with one names Mutex too.
    OptIn {
        module: "Cond",
        names: &["Cond"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Semaphore",
        names: &["Semaphore"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "SyncMap",
        names: &["SyncMap"],
        aliases: &[],
        uses: &["RwMutex", "Mutex"],
    },
    OptIn {
        module: "Context",
        names: &["Context"],
        aliases: &[],
        uses: &["Channel"],
    },
    OptIn {
        module: "ErrGroup",
        names: &["ErrGroup"],
        aliases: &[],
        uses: &["WaitGroup", "Mutex", "Cond", "Channel", "Context"],
    },
    OptIn {
        module: "Job",
        names: &["Job"],
        aliases: &[],
        uses: &["Channel", "SendOnly", "ReceiveOnly"],
    },
    OptIn {
        module: "Fixed",
        names: &["Fixed", "fix64", "fix128"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Rational",
        names: &["Rational", "r64", "r128"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "RegexText",
        names: &["RegexText"],
        aliases: &[],
        uses: &["Regex"],
    },
    OptIn {
        module: "Domain",
        names: &["Domain"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Monoids",
        names: &["Monoids"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Anchor",
        names: &["Anchor"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "ZString",
        names: &["ZString"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "ZUtf8String",
        names: &["ZUtf8String"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "ExternAddr",
        names: &["ExternAddr"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Complex",
        names: &["Complex"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Linalg",
        names: &["Linalg"],
        aliases: &[],
        uses: &["Complex", "Parallel", "Tensor"],
    },
    OptIn {
        module: "RandomTensor",
        names: &["RandomTensor"],
        aliases: &[],
        uses: &["Tensor", "Linalg"],
    },
    // NC11: the instances of `TensorElement` are in `TensorCodec`, so naming the class loads both.
    OptIn {
        module: "TensorCodec",
        names: &["TensorCodec", "TensorElement"],
        aliases: &[],
        uses: &["Complex", "Json", "Set", "Tensor", "TensorElement"],
    },
    OptIn {
        module: "TensorElement",
        names: &["TensorElement"],
        aliases: &[],
        uses: &["TensorCodec"],
    },
    OptIn {
        module: "TensorIO",
        names: &["TensorIO"],
        aliases: &[],
        uses: &["Tensor", "TensorCodec", "TensorElement"],
    },
    OptIn {
        module: "Fft",
        names: &["Fft"],
        aliases: &[],
        uses: &["Complex", "Parallel", "Tensor"],
    },
    OptIn {
        module: "Polynomial",
        names: &["Polynomial"],
        aliases: &[],
        uses: &["Complex", "Tensor", "Linalg"],
    },
    OptIn {
        module: "Blas",
        names: &["Blas"],
        aliases: &[],
        uses: &["Complex", "Tensor"],
    },
    OptIn {
        module: "Lapack",
        names: &["Lapack"],
        aliases: &[],
        uses: &["Tensor"],
    },
    // M23: the records of the built-in module `ObjC` that carry a type argument (M04 D10).
    OptIn {
        module: "ObjC",
        names: &["ObjC"],
        aliases: &[],
        uses: &[],
    },
    // W25 Phase 2: `Com.Iid<'i>` carries a type argument for `REFIID` parameters.
    OptIn {
        module: "Com",
        names: &["Com"],
        aliases: &[],
        uses: &[],
    },
    // M12 Phase 2: the drop of `Gpu.Surface`. The type's name loads it, qualified or not (an
    // unqualified `Surface` resolves to `Gpu.Surface`), and MEMBER_TRIGGERS loads it for the functions.
    OptIn {
        module: "GpuSurface",
        names: &["GpuSurface", "Surface"],
        aliases: &[],
        uses: &[],
    },
    // PB36 Phase 1: self-contained std modules that define no external-type instances and are
    // reached only through their module name (or `n`/`I` suffix or `bigint` type for BigInt).
    OptIn {
        module: "BigInt",
        names: &["BigInt", "I", "bigint"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Set",
        names: &["Set"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Map",
        names: &["Map"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Dir",
        names: &["Dir"],
        aliases: &[],
        uses: &["Path"],
    },
    OptIn {
        module: "Env",
        names: &["Env"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Path",
        names: &["Path"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Process",
        names: &["Process"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Test",
        names: &["Test"],
        aliases: &[],
        uses: &[],
    },
    OptIn {
        module: "Parallel",
        names: &["Parallel"],
        aliases: &[],
        uses: &[],
    },
];

/// Builtins whose types or drops name an opt-in module (TZ05, W26, M12): a program that refers
/// to one, as `Time.after` (with or without spaces around the dot), loads that module as if it
/// named it.
const MEMBER_TRIGGERS: &[(&str, &str, &str)] = &[
    ("Time", "after", "Channel"),
    ("Time", "tick", "Channel"),
    ("Time", "after_func", "Timer"),
    ("Com", "anchor_error", "Anchor"),
    // M12 Phase 2: the drop of `Gpu.Surface` is in `GpuSurface`. A surface comes only from
    // `Gpu.surface`, and code that holds one names its type (the OptIn names) or the functions that
    // take it: each of them loads the drop, so whether a surface is Copy never depends on which of
    // them a program names.
    ("Gpu", "surface", "GpuSurface"),
    ("Gpu", "resize", "GpuSurface"),
    ("Gpu", "present", "GpuSurface"),
];

/// Opt-in modules loaded only when a pair of other opt-in modules are both named (NC04):
/// `Matrix` alone does not pull in `MatrixView`, while `Matrix` + `Slice` loads `MatrixView`
/// for `instance Index<Matrix<'a>, (Slice.Axis * Slice.Axis), MatrixView<'a>>`.
const PAIR_TRIGGERS: &[(&str, &str, &str)] = &[("Matrix", "Slice", "MatrixView")];

/// The opt-in modules of `MEMBER_TRIGGERS` that `text` refers to: a word of the table, a dot and the
/// member, as the lexer reads them. So they may stand apart (spaces, newlines and comments between
/// them), they count in the holes of an interpolated string, and they never count in a string or a
/// character literal. The lexer recovers from an error, so a text that does not lex still finds them.
fn member_triggers(text: &str, triggered: &mut Vec<&'static str>) {
    // Most programs name no member of the table, and need no tokens.
    if !MEMBER_TRIGGERS
        .iter()
        .any(|(_, member, _)| text.contains(member))
    {
        return;
    }
    let (tokens, _) = crate::lexer::lex_all(text, crate::syntax::Edition::LATEST);
    for window in tokens.windows(3) {
        let [owner, dot, member] = window else {
            continue;
        };
        let (TokenKind::Ident(owner), TokenKind::Dot, TokenKind::Ident(member)) =
            (&owner.kind, &dot.kind, &member.kind)
        else {
            continue;
        };
        for (module, name, opt_in) in MEMBER_TRIGGERS {
            if owner == module && member == name && !triggered.contains(opt_in) {
                triggered.push(opt_in);
            }
        }
    }
}

/// NC18 D11: whether `text` contains an index bracket (`[` right after an identifier, `)` or `]`)
/// whose top-level components contain a range operator or a prefix `^` (`^k`). Checked only when
/// `Matrix` is already needed so non-`Matrix` programs never change their loaded modules.
fn has_bracket_selector(text: &str) -> bool {
    if !text.contains('[') || (!text.contains("..") && !text.contains('^')) {
        return false;
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Group {
        IndexBracket,
        Other,
    }
    let (tokens, _) = crate::lexer::lex_all(text, crate::syntax::Edition::LATEST);
    let mut stack: Vec<Group> = Vec::new();
    let mut prev: Option<&TokenKind> = None;
    for token in &tokens {
        match &token.kind {
            TokenKind::LeftBracket => {
                let is_index = matches!(
                    prev,
                    Some(TokenKind::Ident(_) | TokenKind::RightParen | TokenKind::RightBracket)
                );
                stack.push(if is_index {
                    Group::IndexBracket
                } else {
                    Group::Other
                });
            }
            TokenKind::LeftParen | TokenKind::LeftBrace | TokenKind::LeftList => {
                stack.push(Group::Other);
            }
            TokenKind::RightBracket
            | TokenKind::RightParen
            | TokenKind::RightBrace
            | TokenKind::RightList => {
                stack.pop();
            }
            TokenKind::DotDot
            | TokenKind::DotDotLess
            | TokenKind::DotDotEqual
            | TokenKind::LessDotDot
            | TokenKind::LessDotDotLess
                if stack.last() == Some(&Group::IndexBracket) =>
            {
                return true;
            }
            TokenKind::Caret
                if stack.last() == Some(&Group::IndexBracket)
                    && matches!(prev, Some(TokenKind::LeftBracket | TokenKind::Comma)) =>
            {
                return true;
            }
            _ => {}
        }
        prev = Some(&token.kind);
    }
    false
}

/// Whether `module` is an opt-in std module, whose declarations user code names
/// only qualified (D-40).
pub(crate) fn is_opt_in(module: &str) -> bool {
    OPT_IN.iter().any(|opt_in| opt_in.module == module)
}

/// GD25: builder `while let` expands through `std::Arc` and `std::Atomic`, so load `Atomic`
/// when `while` is followed by `let`.
fn has_while_let(text: &str) -> bool {
    if !text.contains("while") || !text.contains("let") {
        return false;
    }
    let (tokens, _) = crate::lexer::lex_all(text, crate::syntax::Edition::LATEST);
    tokens
        .windows(2)
        .any(|pair| pair[0].kind == TokenKind::While && pair[1].kind == TokenKind::Let)
}

/// Whether editing one source from `before` to `after` leaves the project's opt-in std module
/// set unchanged (PB40).
pub(crate) fn same_opt_in_triggers(before: &str, after: &str) -> bool {
    let left = sources_for([before]);
    let right = sources_for([after]);
    left.len() == right.len()
        && left.iter().zip(&right).all(|((a, _), (b, _))| a == b)
        && has_bracket_selector(before) == has_bracket_selector(after)
        && has_while_let(before) == has_while_let(after)
}

/// The embedded std sources that a program made of `texts` (its user sources)
/// can reach, in load order: every module that is not opt-in, and the opt-in
/// modules that the texts name directly or through another opt-in module.
pub fn sources_for<'a>(
    texts: impl IntoIterator<Item = &'a str>,
) -> Vec<(&'static str, &'static str)> {
    let texts: Vec<&'a str> = texts.into_iter().collect();
    let aliases: Vec<&str> = OPT_IN
        .iter()
        .flat_map(|module| {
            module.aliases.iter().copied().chain(
                module
                    .names
                    .iter()
                    .copied()
                    .filter(|name| !name.as_bytes()[0].is_ascii_uppercase()),
            )
        })
        .collect();
    let mut words = std::collections::BTreeSet::new();
    let mut triggered = Vec::new();
    for &text in &texts {
        member_triggers(text, &mut triggered);
        let bytes = text.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            // Every identifier token is a maximal run of these bytes, or the part of a
            // run after leading digits; scanning both over-approximates the tokens.
            if bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_' {
                let digits_start = index;
                if bytes[index].is_ascii_digit() {
                    while index < bytes.len()
                        && (bytes[index].is_ascii_digit() || bytes[index] == b'_')
                    {
                        index += 1;
                    }
                }
                let start = index;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                // Module names are capitalized; the lowercase words that matter are builder aliases
                // and exact numeric type names/suffixes (`fix64`, `r64`, `1_000r64`, `1E1_0r64`),
                // plus hex/binary bigint literals (`0xFFI`, `0b101I`).
                if start < index {
                    let word = &text[start..index];
                    if bytes[start].is_ascii_uppercase() || aliases.contains(&word) {
                        words.insert(word);
                    }
                    let check_short_opt_in =
                        |s: &str, words: &mut std::collections::BTreeSet<&str>| {
                            if matches!(s, "n" | "I") {
                                words.insert("I");
                            } else if matches!(s, "r" | "qr") {
                                words.insert("r64");
                            } else if s
                                .strip_prefix("fx")
                                .or_else(|| s.strip_prefix("qfx"))
                                .is_some_and(|d| d.bytes().all(|b| b.is_ascii_digit()))
                            {
                                words.insert("fix64");
                            }
                        };
                    if digits_start < start {
                        check_short_opt_in(word, &mut words);
                        if word.ends_with('I') {
                            words.insert("I");
                        } else if let Some(hex) = word.strip_prefix(['x', 'X']) {
                            let tail =
                                hex.trim_start_matches(|c: char| c.is_ascii_hexdigit() || c == '_');
                            if tail == "n" {
                                words.insert("I");
                            }
                        } else if let Some(bin) = word.strip_prefix(['b', 'B']) {
                            let tail = bin.trim_start_matches(['0', '1', '_']);
                            if tail == "n" {
                                words.insert("I");
                            }
                        }
                        if let Some(rest) = word.strip_prefix(['e', 'E']) {
                            let tail =
                                rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == '_');
                            if aliases.contains(&tail) {
                                words.insert(tail);
                            }
                            check_short_opt_in(tail, &mut words);
                        }
                    }
                }
            } else {
                index += 1;
            }
        }
    }
    let mut needed: Vec<&str> = OPT_IN
        .iter()
        .filter(|module| {
            module
                .names
                .iter()
                .chain(module.aliases)
                .any(|name| words.contains(name))
        })
        .map(|module| module.module)
        .collect();
    for module in triggered {
        if !needed.contains(&module) {
            needed.push(module);
        }
    }
    if !needed.contains(&"Atomic") && texts.iter().copied().any(has_while_let) {
        needed.push("Atomic");
    }
    if needed.contains(&"Matrix")
        && !needed.contains(&"Slice")
        && texts.iter().copied().any(has_bracket_selector)
    {
        needed.push("Slice");
    }
    for &(first, second, target) in PAIR_TRIGGERS {
        if needed.contains(&first) && needed.contains(&second) && !needed.contains(&target) {
            needed.push(target);
        }
    }
    let mut next = 0;
    while next < needed.len() {
        let module = OPT_IN
            .iter()
            .find(|module| module.module == needed[next])
            .expect("opt-in modules use opt-in modules");
        for used in module.uses {
            if !needed.contains(used) {
                needed.push(used);
            }
        }
        next += 1;
    }
    SOURCES
        .iter()
        .filter(|(path, _)| {
            module_name(path).is_none_or(|name| {
                !OPT_IN.iter().any(|module| module.module == name) || needed.contains(&name)
            })
        })
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::Builtin;

    #[test]
    fn names_flat_std_paths_only() {
        assert_eq!(module_name("std/Math.tz"), Some("Math"));
        assert_eq!(module_name("std/Maybe.tc"), Some("Maybe"));
        assert_eq!(module_name("std/Classes.tt"), Some("Classes"));
        for path in [
            "std/Nested/Bad.tz",
            "Math.tz",
            "std/Math",
            "std/Math.rs",
            "std/.tz",
            "std/A.B.tz",
            "lib/std/Math.tz",
        ] {
            assert_eq!(module_name(path), None, "{path}");
        }
    }

    /// The public names of `source` by namespace: types, union cases, classes,
    /// and active-pattern cases, the names an unqualified use can resolve to.
    fn public_names(source: &str) -> Vec<(&'static str, String)> {
        use crate::syntax::Visibility;
        let program = crate::parser::parse(source).expect("std sources parse");
        let mut names = Vec::new();
        for record in &program.records {
            if record.visibility == Visibility::Public {
                names.push(("type", record.name.text.clone()));
            }
        }
        for union in &program.unions {
            if union.visibility == Visibility::Public {
                names.push(("type", union.name.text.clone()));
                for case in &union.cases {
                    names.push(("case", case.name.text.clone()));
                }
            }
        }
        for alias in &program.type_aliases {
            if alias.visibility == Visibility::Public {
                names.push(("type", alias.name.text.clone()));
            }
        }
        for handle in &program.extern_types {
            if handle.visibility == Visibility::Public {
                names.push(("type", handle.name.text.clone()));
            }
        }
        for class in &program.extern_classes {
            if class.visibility == Visibility::Public {
                names.push(("type", class.name.text.clone()));
            }
        }
        for protocol in &program.extern_protocols {
            if protocol.visibility == Visibility::Public {
                names.push(("type", protocol.name.text.clone()));
            }
        }
        for iface in &program.extern_interfaces {
            if iface.visibility == Visibility::Public {
                names.push(("type", iface.name.text.clone()));
            }
        }
        for class in &program.classes {
            names.push(("class", class.name.text.clone()));
        }
        for pattern in &program.active_patterns {
            for case in &pattern.cases {
                names.push(("pattern", case.text.clone()));
            }
        }
        names
    }

    /// Whether `source` has the identifier token `word` (comments and strings do not
    /// count), anywhere or only where it is not a member after `.` or `::`.
    fn mentions_as(source: &str, word: &str, unqualified: bool) -> bool {
        use crate::syntax::TokenKind;
        let tokens =
            crate::lexer::lex(source, crate::syntax::Edition::LATEST).expect("std sources lex");
        tokens.iter().enumerate().any(|(index, token)| {
            matches!(&token.kind, TokenKind::Ident(name) if name == word)
                && !(unqualified
                    && index > 0
                    && matches!(
                        tokens[index - 1].kind,
                        TokenKind::Dot | TokenKind::DoubleColon
                    ))
        })
    }

    /// As `mentions_as`, but `ObjC.Object`, a type of the compiler's built-in module `ObjC` that every program has without
    /// std/ObjC.tz, needs no opt-in module (M12: `Gpu.surface` takes one).
    fn mentions_needing(source: &str, word: &str) -> bool {
        use crate::syntax::TokenKind;
        let tokens =
            crate::lexer::lex(source, crate::syntax::Edition::LATEST).expect("std sources lex");
        tokens.iter().enumerate().any(|(index, token)| {
            matches!(&token.kind, TokenKind::Ident(name) if name == word)
                && !(word == "Iter"
                    && source.contains("record Iter")
                    && !matches!(
                        tokens.get(index + 1).map(|next| &next.kind),
                        Some(TokenKind::Dot)
                    ))
                && !(word == "ObjC"
                    && matches!(
                        tokens.get(index + 1).map(|next| &next.kind),
                        Some(TokenKind::Dot)
                    )
                    && matches!(
                        tokens.get(index + 2).map(|next| &next.kind),
                        Some(TokenKind::Ident(member)) if member == "Object"
                    ))
                && !(word == "Bytes"
                    && matches!(
                        tokens.get(index + 1).map(|next| &next.kind),
                        Some(TokenKind::Dot)
                    )
                    && matches!(
                        tokens.get(index + 2).map(|next| &next.kind),
                        Some(TokenKind::Ident(member))
                            if member.starts_with("load_u")
                                || member.starts_with("store_u")
                                || member.starts_with("push_u")
                                || matches!(
                                    member.as_str(),
                                    "find"
                                        | "find_from"
                                        | "find_byte2"
                                        | "find_byte3"
                                        | "rfind"
                                        | "find_sub"
                                        | "rfind_sub"
                                )
                    ))
        })
    }

    #[test]
    fn opt_in_modules_are_reached_only_through_their_names() {
        for (path, source) in SOURCES {
            let name = module_name(path).unwrap();
            if !is_opt_in(name) {
                // An always-loaded module must not need an opt-in module.
                for module in OPT_IN {
                    assert!(
                        !mentions_needing(source, module.module),
                        "{path} names {}",
                        module.module
                    );
                }
            }
        }
        for module in OPT_IN {
            let (path, source) = SOURCES
                .iter()
                .find(|(path, _)| module_name(path) == Some(module.module))
                .unwrap();
            assert!(module.names.contains(&module.module), "{path}");
            // Instances for types declared elsewhere are reached through their class.
            let program = crate::parser::parse(source).unwrap();
            // A builder's `@alias` names reach the module only through `OptIn::aliases`.
            let declared: Vec<&str> = program
                .aliases
                .iter()
                .map(|alias| alias.text.as_str())
                .collect();
            assert_eq!(
                declared, module.aliases,
                "{path}: OptIn aliases must list the '@alias' declarations of the module"
            );
            for instance in &program.instances {
                let mut all_args = vec![&instance.ty];
                all_args.extend(instance.extra_args.iter());
                let positions = crate::check::polymorph_dispatch_positions(
                    &instance.class.text,
                    all_args.len(),
                );
                let check_args: Vec<&crate::syntax::TypeExpr> = if positions.is_empty() {
                    vec![&instance.ty]
                } else {
                    positions.iter().map(|&i| all_args[i]).collect()
                };
                fn head_of(ty_expr: &crate::syntax::TypeExpr) -> Option<&str> {
                    match &ty_expr.kind {
                        crate::syntax::TypeExprKind::Named(name) => Some(name.as_str()),
                        crate::syntax::TypeExprKind::Apply(name, _) => Some(name.text.as_str()),
                        _ => None,
                    }
                }
                let own = check_args.iter().any(|ty_expr| {
                    head_of(ty_expr).is_some_and(|head| {
                        let head = head
                            .strip_prefix(&format!("{}.", module.module))
                            .unwrap_or(head);
                        (module.module == "Fixed" && matches!(head, "fix64" | "fix128"))
                            || (module.module == "Rational" && matches!(head, "r64" | "r128"))
                            || program
                                .records
                                .iter()
                                .any(|record| record.name.text == head)
                            || program.unions.iter().any(|union| union.name.text == head)
                            || program
                                .type_aliases
                                .iter()
                                .any(|alias| alias.name.text == head)
                    })
                });
                let pair_triggered = head_of(&instance.ty).is_some_and(|head| {
                    PAIR_TRIGGERS.iter().any(|&(first, second, target)| {
                        target == module.module
                            && head == first
                            && instance
                                .extra_args
                                .iter()
                                .any(|arg| format!("{arg:?}").contains(second))
                    })
                });
                // M12: a module that a member of another module loads holds the drop of that module's type.
                let member_triggered = head_of(&instance.ty).is_some_and(|head| {
                    MEMBER_TRIGGERS.iter().any(|&(owner, _, target)| {
                        target == module.module && head.starts_with(&format!("{owner}."))
                    })
                });
                assert!(
                    own || pair_triggered
                        || member_triggered
                        || module.names.contains(&instance.class.text.as_str()),
                    "{path}: instance {} is for a type it does not declare; add '{}' to its OptIn names",
                    instance.class.text,
                    instance.class.text
                );
            }
            // The modules it refers to, by name or through a bare std name that only
            // the other module declares, are exactly its `uses`.
            let declared = public_names(source);
            for other in OPT_IN {
                if other.module != module.module {
                    let (_, other_source) = SOURCES
                        .iter()
                        .find(|(path, _)| module_name(path) == Some(other.module))
                        .unwrap();
                    let named = mentions_needing(source, other.module)
                        || public_names(other_source).iter().any(|(_, name)| {
                            !crate::check::is_builtin_class(name)
                                && mentions_as(source, name, true)
                                && !declared.iter().any(|(_, declared)| declared == name)
                                && !(other.module == "Slice"
                                    && name == "Step"
                                    && source.contains("private union Step"))
                        });
                    assert_eq!(
                        named,
                        module.uses.contains(&other.module),
                        "{path} and {}",
                        other.module
                    );
                }
            }
        }
    }

    #[test]
    fn every_std_module_type_checks_when_named() {
        // A comment that names every opt-in module loads all of them.
        let names: Vec<&str> = OPT_IN.iter().map(|module| module.module).collect();
        let source = format!("// {}\n0\n", names.join(" "));
        assert_eq!(sources_for([source.as_str()]), SOURCES.to_vec());
        crate::analyze_modules(&[("Main.tz", &source)])
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    }

    #[test]
    fn user_code_names_opt_in_declarations_only_qualified() {
        let check = |source: &str| crate::analyze_modules(&[("Main.tz", source)]);
        // Qualified names work.
        check("export def f :: i64\nfn f =\n    match Json.Null with\n    | Json.Null -> 1\n    | _ -> 0\n")
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        // A bare case or type of an opt-in module does not resolve, even when it is loaded.
        let error = check("export def f :: i64\nfn f =\n    let value: Json.Value = Null\n    match value with\n    | Json.Null -> 1\n    | _ -> 0\n")
            .unwrap_err();
        assert!(
            matches!(error.code, "E1002" | "E1004"),
            "{}: {}",
            error.code,
            error.message
        );
        let error = check("def f :: Category -> i64\nfn f _ = 1\n// Unicode\n0\n").unwrap_err();
        assert_eq!(error.code, "E1004", "{}", error.message);
        // So loading them never makes a bare always-loaded name ambiguous.
        check("def kind :: ErrorKind -> i64\nfn kind _ = 1\nlet uses = \"Json Regex\"\n0\n")
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
        check("def size :: ref Handle -> i64\nfn size _ = 1\n// Arena\n0\n")
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    }

    #[test]
    fn sources_for_loads_named_opt_in_modules_and_their_uses() {
        let loaded = |text: &str| -> Vec<&str> {
            sources_for([text])
                .iter()
                .filter_map(|(path, _)| module_name(path))
                .filter(|name| OPT_IN.iter().any(|module| module.module == *name))
                .collect()
        };
        let always = SOURCES.len() - OPT_IN.len();
        assert_eq!(sources_for(["42\n"]).len(), always);
        assert_eq!(loaded("42\n"), Vec::<&str>::new());
        // A word inside a longer identifier is not a mention.
        assert_eq!(
            loaded("let JsonText = 1\nlet regex_count = Arenas"),
            Vec::<&str>::new()
        );
        assert_eq!(
            loaded("Regex.compile (ref text)"),
            ["Regex", "Unicode", "RegexText"]
        );
        // D14 Phase 2: the class that `Regex.*_text` uses comes with `Regex`, and reaches it.
        assert_eq!(
            loaded("RegexText.RegexText.find_all"),
            ["Regex", "Unicode", "RegexText"]
        );
        assert_eq!(
            loaded("x |> Cbor.encode"),
            ["BigInt", "Cbor", "Json", "Map", "Set"]
        );
        assert_eq!(
            loaded("record P { x: i64 } deriving (Encode)"),
            ["Json", "Map", "Set"]
        );
        assert_eq!(loaded("let a: Arena<i64> = Arena.empty()"), ["Arena"]);
        assert_eq!(loaded("let b = 99I"), ["BigInt"]);
        assert_eq!(loaded("let b = 99n"), ["BigInt"]);
        assert_eq!(loaded("let b = 0xFFI"), ["BigInt"]);
        assert_eq!(loaded("let b = 0xFFn"), ["BigInt"]);
        assert_eq!(loaded("let b = 0b101I"), ["BigInt"]);
        assert_eq!(loaded("let b = 0b101n"), ["BigInt"]);
        assert_eq!(loaded("let b: bigint = 2"), ["BigInt"]);
        assert_eq!(loaded("while let Some x = opt do ()"), ["Atomic"]);
        assert_eq!(loaded("let q = 0.5r"), ["Rational"]);
        assert_eq!(loaded("let q = 1e2qr"), ["Rational"]);
        assert_eq!(loaded("let p = 12.50fx"), ["Fixed"]);
        assert_eq!(loaded("let p = 1200fx2"), ["Fixed"]);
        assert_eq!(loaded("let p = 1e2qfx"), ["Fixed"]);
        assert_eq!(
            loaded("let n = 1\nlet r = 2\nlet qr = 3\nlet fx = 4\nlet qfx = 5"),
            Vec::<&str>::new()
        );
        assert_eq!(
            loaded(
                "let _n = 1\nlet _I = 2\nlet _r = 3\nlet _qr = 4\nlet _fx = 5\nlet _qfx = 6\nlet _fx2 = 7\n_n + _I + _r + _qr + _fx + _qfx + _fx2"
            ),
            Vec::<&str>::new()
        );
        assert_eq!(loaded("Dir.ls \".\""), ["Dir", "Path"]);
        assert_eq!(loaded("Env.var \"HOME\""), ["Env"]);
        assert_eq!(loaded("Process.run \"ls\" [] []"), ["Process"]);
        assert_eq!(loaded("Time.after 10"), ["Channel"]);
        // F10: each shared-state type loads only its own module; `Routine.scope` needs none.
        assert_eq!(loaded("let c = Atomic.create 0i64"), ["Atomic"]);
        assert_eq!(loaded("record Hits { count: Atomic<i64> }"), ["Atomic"]);
        assert_eq!(loaded("let m = Mutex.create 0i64"), ["Mutex"]);
        assert_eq!(
            loaded("let (s, r) = DataChannel.bounded 4"),
            ["DataChannel"]
        );
        assert_eq!(loaded("let r = Domain.run (\\() -> 1)"), ["Domain"]);
        assert_eq!(
            loaded("let s: DataChannel.Sender<i64> = x"),
            ["DataChannel"]
        );
        assert_eq!(
            loaded("Routine.scope (ref 1) 2 (s -> i -> i)"),
            Vec::<&str>::new()
        );
        // Bare names of opt-in declarations never resolve to them, so they load nothing.
        assert_eq!(
            loaded("match c with | Lu -> 1 | Null -> 0 | _ -> 2"),
            Vec::<&str>::new()
        );
        assert_eq!(loaded("let x = 1Regex"), ["Regex", "Unicode", "RegexText"]);
        assert_eq!(loaded("42"), Vec::<&str>::new());
        // TZ13: no std builder has an alias any more, so `async { }` loads nothing (it is E1040).
        assert_eq!(
            loaded("let _ = async { return 1 }\nlet x = Net.bind"),
            ["Channel", "Net", "Context"]
        );
        // The load order is the embedded order.
        let all = sources_for(OPT_IN.iter().map(|module| module.module));
        assert_eq!(all, SOURCES.to_vec());
    }

    #[test]
    fn reserves_the_d07_table() {
        let unique: std::collections::BTreeSet<&str> = RESERVED_MODULES.iter().copied().collect();
        assert_eq!(
            unique.len(),
            RESERVED_MODULES.len(),
            "duplicate entry in RESERVED_MODULES"
        );
        assert!(RESERVED_MODULES.len() >= SOURCES.len());
        assert!(RESERVED_MODULES.iter().all(|name| is_reserved_module(name)));
        assert!(is_reserved_module("Matrix"));
        assert!(is_reserved_module("MatrixView"));
        assert!(is_reserved_module("Tensor"));
        let names_of = |texts: &[&str]| -> Vec<&str> {
            sources_for(texts.iter().copied())
                .into_iter()
                .filter_map(|(path, _)| module_name(path))
                .collect()
        };
        assert!(!names_of(&["Matrix.rows (ref m)"]).contains(&"MatrixView"));
        assert!(!names_of(&["Slice.all()"]).contains(&"MatrixView"));
        assert!(names_of(&["Matrix.of_array 1 1 [1]", "Slice.all()"]).contains(&"MatrixView"));
        // NC11: naming TensorIO or the class TensorElement loads TensorCodec, which holds the instances; a
        // program that names only Tensor loads none of the three.
        for name in ["TensorCodec", "TensorElement", "TensorIO"] {
            assert!(is_reserved_module(name));
        }
        let with_files = names_of(&["TensorIO.load_archive path"]);
        assert!(
            ["Tensor", "Json", "TensorCodec", "TensorElement", "TensorIO"]
                .iter()
                .all(|name| with_files.contains(name))
        );
        assert!(
            names_of(&["def f :: TensorElement.TensorElement<'a> => 'a -> 'a"])
                .contains(&"TensorCodec")
        );
        assert!(!names_of(&["TensorCodec.crc32 bytes"]).contains(&"TensorIO"));
        assert!(!names_of(&["Tensor.zeros [1]"]).contains(&"TensorCodec"));
        assert!(is_reserved_module("Text"));
        assert!(is_reserved_module("RegexText"));
        assert!(!is_reserved_module("Task"));
        assert!(!is_reserved_module("Async"));
        assert!(!is_reserved_module("Main"));
        assert!(!is_reserved_module("math"));
    }

    #[test]
    fn std_instances_with_open_dispatch_positions_are_listed() {
        use crate::syntax::TypeExprKind;
        let mut open = Vec::new();
        for &(path, source) in SOURCES {
            let program = crate::parser::parse(source).unwrap();
            for instance in &program.instances {
                let mut all_args = vec![&instance.ty];
                all_args.extend(instance.extra_args.iter());
                let positions = crate::check::polymorph_dispatch_positions(
                    &instance.class.text,
                    all_args.len(),
                );
                if positions
                    .iter()
                    .any(|&i| matches!(all_args[i].kind, TypeExprKind::Variable(_)))
                {
                    let args: Vec<String> = all_args
                        .iter()
                        .map(|t| crate::docgen::type_text(t))
                        .collect();
                    open.push(format!(
                        "{path}: {}<{}>",
                        instance.class.text,
                        args.join(", ")
                    ));
                }
            }
        }
        assert_eq!(
            open,
            [
                "std/HashMap.tz: Index<HashMap<'key, 'value>, 'key, 'value>",
                "std/Map.tz: Index<Map<'key, 'value>, 'key, 'value>",
                "std/Tensor.tz: Add<'a, Tensor<'a>, Tensor<'a>>",
                "std/Tensor.tz: Add<Tensor<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Add<'a, View<'a>, Tensor<'a>>",
                "std/Tensor.tz: Add<View<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Sub<'a, Tensor<'a>, Tensor<'a>>",
                "std/Tensor.tz: Sub<Tensor<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Sub<'a, View<'a>, Tensor<'a>>",
                "std/Tensor.tz: Sub<View<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Mul<'a, Tensor<'a>, Tensor<'a>>",
                "std/Tensor.tz: Mul<Tensor<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Mul<'a, View<'a>, Tensor<'a>>",
                "std/Tensor.tz: Mul<View<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Div<'a, Tensor<'a>, Tensor<'a>>",
                "std/Tensor.tz: Div<Tensor<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Div<'a, View<'a>, Tensor<'a>>",
                "std/Tensor.tz: Div<View<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Rem<'a, Tensor<'a>, Tensor<'a>>",
                "std/Tensor.tz: Rem<Tensor<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Rem<'a, View<'a>, Tensor<'a>>",
                "std/Tensor.tz: Rem<View<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Pow<'a, Tensor<'a>, Tensor<'a>>",
                "std/Tensor.tz: Pow<Tensor<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: Pow<'a, View<'a>, Tensor<'a>>",
                "std/Tensor.tz: Pow<View<'a>, 'a, Tensor<'a>>",
                "std/Tensor.tz: AddAssign<Tensor<'a>, 'a>",
                "std/Tensor.tz: AddAssign<Mut<'a>, 'a>",
                "std/Tensor.tz: SubAssign<Tensor<'a>, 'a>",
                "std/Tensor.tz: SubAssign<Mut<'a>, 'a>",
                "std/Tensor.tz: MulAssign<Tensor<'a>, 'a>",
                "std/Tensor.tz: MulAssign<Mut<'a>, 'a>",
                "std/Tensor.tz: DivAssign<Tensor<'a>, 'a>",
                "std/Tensor.tz: DivAssign<Mut<'a>, 'a>",
                "std/Tensor.tz: RemAssign<Tensor<'a>, 'a>",
                "std/Tensor.tz: RemAssign<Mut<'a>, 'a>",
                "std/Complex.tz: Add<Complex<'a>, 'a, Complex<'a>>",
                "std/Complex.tz: Add<'a, Complex<'a>, Complex<'a>>",
                "std/Complex.tz: Sub<Complex<'a>, 'a, Complex<'a>>",
                "std/Complex.tz: Sub<'a, Complex<'a>, Complex<'a>>",
                "std/Complex.tz: Mul<Complex<'a>, 'a, Complex<'a>>",
                "std/Complex.tz: Mul<'a, Complex<'a>, Complex<'a>>",
                "std/Complex.tz: Div<Complex<'a>, 'a, Complex<'a>>",
                "std/Complex.tz: Div<'a, Complex<'a>, Complex<'a>>",
            ]
        );
    }

    #[test]
    fn embedded_sources_use_reserved_flat_modules() {
        for (path, _) in SOURCES {
            let name = module_name(path).unwrap_or_else(|| panic!("invalid std path {path}"));
            assert!(is_reserved_module(name), "{path} must be a reserved module");
        }
    }

    #[test]
    fn io_actions_are_opaque_and_composable() {
        let module = crate::analyze(
            "let action = IO { let! value = IO.pure 40; do! IO.pure (); return value + 2 }\n()",
        )
        .unwrap_or_else(|error| panic!("{}", error.message));
        crate::llvm::emit(&module, crate::llvm::Entry::Console).unwrap();
        let error = crate::analyze("let action = IO.pure 42\naction.work ()").unwrap_err();
        assert!(error.message.contains("opaque"), "{}", error.message);
        for source in [
            "IO.__read_line ()",
            "let call = IO.__write\n()",
            "IO { work: \\() -> 42 }",
        ] {
            assert_eq!(
                crate::analyze(source).unwrap_err().code,
                "E1022",
                "{source}"
            );
        }
        for source in [
            "IO { let! line = IO.gets (); do! IO.puts (Maybe.or \"\" line) }",
            "IO { for number in [1, 2] do do! IO.puts number }",
            "IO { while false do do! IO.puts 1 }",
            "IO {\n    let! left = IO.pure 20\n    and! right = IO.pure 22\n    return left + right\n}",
        ] {
            let module =
                crate::analyze(source).unwrap_or_else(|error| panic!("{source}\n{error:?}"));
            for wasm in [false, true] {
                let ir =
                    crate::llvm::emit_target(&module, crate::llvm::Entry::Library, wasm).unwrap();
                if crate::llvm::io_entry(&module) {
                    assert!(ir.contains("define i32 @tsuzuri_main()"));
                    assert!(!ir.contains("define i32 @main()"));
                    assert!(!ir.contains("@tz.console.write"));
                }
            }
        }
    }

    #[test]
    fn std_definitions_never_shadow_builtin_functions() {
        for (id, (path, text)) in SOURCES.iter().enumerate() {
            let module = module_name(path).unwrap();
            let program =
                crate::parser::parse_with_source(text, id, crate::syntax::Edition::LATEST)
                    .unwrap_or_else(|error| panic!("{path}: {}", error.message));
            for function in &program.functions {
                let qualified = format!("{module}.{}", function.name.text);
                assert!(
                    Builtin::ALL
                        .iter()
                        .all(|builtin| builtin.name() != qualified),
                    "{path} defines builtin '{qualified}'"
                );
            }
        }
    }
}
