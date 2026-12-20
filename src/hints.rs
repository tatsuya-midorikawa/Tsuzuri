//! The hint database (G23 Phase 3): `help` (and a `likely` or `maybe` fix) for the diagnostics of
//! common mistakes, such as a tuple read as `pair.0` or a match arm written with `=>`. A hint
//! names the kind of the diagnostic it explains, fragments of its message, and the tokens around
//! the start of its span. Hints are attached once, to the diagnostics of a failed analysis of
//! user sources; the same table is the source of the guide's list of common mistakes (G21).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use crate::SourceInput;
use crate::check::ModuleOrigin;
use crate::diagnostic::{
    Applicability, Diagnostic, DiagnosticSet, Diagnostics, Edit, Fix, MAX_FIXES, RelatedRole, Span,
};
use crate::diagnostic_kinds::DiagnosticKind;
use crate::lexer;
use crate::syntax::{Token, TokenKind};

/// One common mistake: the diagnostic it explains and how to write the program instead.
#[derive(Debug)]
pub struct Hint {
    /// Unique in the table: lower case and hyphens, as in `tuple-dot-index`.
    pub id: &'static str,
    /// The heading of the mistake in the guide.
    pub title: &'static str,
    /// The id of the registered kind of the diagnostic.
    pub kind: &'static str,
    /// Fragments that the diagnostic's message contains, all of them.
    pub message_has: &'static [&'static str],
    /// Alternative token patterns, one of which must match; empty for no token condition. Each
    /// element matches one token: its source text, or `<int>`, `<ident>`, `<upper>` (an
    /// identifier that starts with an ASCII capital), `<string>`, or `<any>`. The element with
    /// the prefix `@` is the main token, the token at which the diagnostic's span starts.
    pub patterns: &'static [&'static [&'static str]],
    /// An imperative sentence: lower case, without a final period.
    pub help: &'static str,
    /// The smallest program that reports the diagnostic.
    pub bad: &'static str,
    /// The program written the right way; it checks without errors.
    pub good: &'static str,
    pub fix: Option<HintFix>,
}

/// Replaces the main token with `replace`. Never `Certain`: a hint is a heuristic, so
/// `tsuzuri fix` does not apply it by default.
#[derive(Debug)]
pub struct HintFix {
    pub applicability: Applicability,
    pub replace: &'static str,
}

type Index = BTreeMap<&'static str, Vec<&'static Hint>>;

fn index(table: &'static [Hint]) -> Index {
    let mut index = Index::new();
    for hint in table {
        index.entry(hint.kind).or_default().push(hint);
    }
    index
}

static BY_KIND: LazyLock<Index> = LazyLock::new(|| index(TABLE));

/// Attaches the first matching hint of `TABLE` to each diagnostic of a user source.
pub(crate) fn annotate(set: &mut DiagnosticSet, inputs: &[SourceInput<'_>]) {
    renamed_channel_calls(set, inputs);
    annotate_with(set, inputs, &BY_KIND);
}

const MULTILINE_CALL_HELP: &str = "juxtaposition function calls do not cross newlines; wrap the multi-line call in parentheses '(f\n    arg1\n    ...)' or keep arguments on the same line";

/// AST-exact sibling statement spans captured when a non-final block expression statement fails
/// with `expected unit, found '<fn>'` (G69).
#[derive(Clone, Debug)]
pub(crate) struct MultilineCallCandidate {
    pub(crate) callee: Span,
    pub(crate) siblings: Vec<Span>,
    pub(crate) tail: Option<Span>,
}

/// Whether `diag` is an unannotated non-final statement `expected unit, found '<fn>'` error
/// eligible for the G69 multiline-call help.
pub(crate) fn is_multiline_callee_candidate(diag: &Diagnostic) -> bool {
    diag.kind == Some(DiagnosticKind::TypeMismatch.id())
        && diag.detail.expected.as_deref() == Some("unit")
        && diag
            .detail
            .found
            .as_deref()
            .is_some_and(is_function_type_display)
        && !diag
            .related
            .iter()
            .any(|related| related.role == RelatedRole::ExpectedBecause)
        && diag
            .help
            .as_deref()
            .is_none_or(|help| help.starts_with("a call with too few arguments"))
}

/// Whether a displayed type string is a top-level function type (`... -> ...` at bracket depth 0).
fn is_function_type_display(ty: &str) -> bool {
    let bytes = ty.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b" -> ") {
            if depth == 0 {
                return true;
            }
            i += 4;
            continue;
        }
        match bytes[i] {
            b'(' | b'[' | b'<' | b'{' => depth += 1,
            b')' | b']' | b'>' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    false
}

fn column_at(source: &str, offset: usize) -> usize {
    offset
        - source[..offset]
            .rfind(['\r', '\n'])
            .map_or(0, |index| index + 1)
}

/// G69: attaches `MULTILINE_CALL_HELP` to non-final function-valued block statements followed by
/// more deeply indented sibling statements on subsequent lines, and suppresses ONLY the cascaded
/// outer-statement `expected unit` errors on those sibling statements BEFORE `Diagnostics::finish`
/// truncates to `MAX_REPORTED_ERRORS`. Errors nested inside an indented argument (e.g., inside a
/// `while` body, block, or lambda) have different spans and are never suppressed.
pub(crate) fn apply_multiline_call_hints(
    diagnostics: &mut Diagnostics,
    candidates: &[MultilineCallCandidate],
    inputs: &[SourceInput<'_>],
) {
    if candidates.is_empty() {
        return;
    }
    let valid_span = |text: &str, span: Span| {
        span.start < span.end
            && span.end <= text.len()
            && text.is_char_boundary(span.start)
            && text.is_char_boundary(span.end)
    };
    type SpanKey = (usize, usize, usize);
    let span_key = |span: Span| -> SpanKey { (span.source.unwrap_or(0), span.start, span.end) };
    let mut resolved: BTreeMap<SpanKey, Vec<SpanKey>> = BTreeMap::new();
    for candidate in candidates {
        let callee = candidate.callee;
        let source = callee.source.unwrap_or(0);
        let Some(input) = inputs
            .get(source)
            .filter(|input| input.origin == ModuleOrigin::User)
        else {
            continue;
        };
        if !valid_span(input.text, callee) {
            continue;
        }
        let Some(first) = candidate.siblings.first().copied().or(candidate.tail) else {
            continue;
        };
        if first.source.unwrap_or(0) != source
            || !valid_span(input.text, first)
            || first.start < callee.end
            || !input.text[callee.end..first.start].contains(['\n', '\r'])
        {
            continue;
        }
        let callee_col = column_at(input.text, callee.start);
        if column_at(input.text, first.start) <= callee_col {
            continue;
        }
        let mut prev_end = callee.end;
        let mut indented_siblings = Vec::new();
        for &sib in &candidate.siblings {
            if sib.source.unwrap_or(0) != source
                || !valid_span(input.text, sib)
                || sib.start < prev_end
                || !input.text[prev_end..sib.start].contains(['\n', '\r'])
                || column_at(input.text, sib.start) <= callee_col
            {
                break;
            }
            indented_siblings.push(span_key(sib));
            prev_end = sib.end;
        }
        resolved
            .entry(span_key(callee))
            .or_insert(indented_siblings);
    }
    if resolved.is_empty() {
        return;
    }
    diagnostics.filter_in_place(|all| {
        let mut suppress: BTreeSet<SpanKey> = BTreeSet::new();
        for diag in all.iter_mut() {
            let key = span_key(diag.span);
            if suppress.contains(&key) || !is_multiline_callee_candidate(diag) {
                continue;
            }
            if let Some(indented_siblings) = resolved.get(&key) {
                diag.help = Some(MULTILINE_CALL_HELP.to_owned());
                suppress.extend(indented_siblings.iter().copied());
            }
        }
        if !suppress.is_empty() {
            all.retain(|diag| {
                !(suppress.contains(&span_key(diag.span))
                    && diag.kind == Some(DiagnosticKind::TypeMismatch.id())
                    && diag.detail.expected.as_deref() == Some("unit")
                    && !diag
                        .related
                        .iter()
                        .any(|related| related.role == RelatedRole::ExpectedBecause))
            });
        }
    });
}

/// `Channel.send` or `Channel.recv` given an end of a `DataChannel` (TZ03): the program was
/// written for the channel that is `DataChannel` now, which the end's type proves, so the `E1003`
/// of the argument becomes the `E1040` of the name before it, with the fix that writes
/// `DataChannel.send` or `DataChannel.recv`. Unlike a hint, the fix is certain: the types decide
/// it, and `tsuzuri fix` then moves an old program round by round through `E1040` alone. Only a
/// mismatch of the builtin's own argument counts (the checker names it): a function `recv` of a
/// module `Channel` of the program keeps its `E1003`.
/// Whether `diagnostic` is the `E1003` of `Channel.send` or `Channel.recv` given an end of a
/// `DataChannel` that `renamed_channel_calls` turns into an `E1040`, from the types alone, with the
/// function (`send` or `recv`) and the span of the callee. `Diagnostics::finish` counts these among
/// all the collected diagnostics, the ones past the display limit included, so that the counts
/// of the codes can follow the rewrite (E19).
pub(crate) use tsuzuri_diagnostics::diagnostic::renames_to_data_channel;

/// The tokens of the old name `[path::]Channel.<function>` that the callee at `callee` is written
/// as, whatever their spacing and the parentheses around it (its span holds those): the path
/// before `Channel` (identifiers and `::`), `Channel`, and the function's name.
fn old_channel_name<'t>(
    tokens: &'t [Token],
    callee: Span,
    function: &str,
) -> Option<(Vec<&'t Token>, &'t Token, &'t Token)> {
    let inside: Vec<&Token> = tokens
        .iter()
        .filter(|token| token.span.start >= callee.start && token.span.end <= callee.end)
        .filter(|token| !matches!(token.kind, TokenKind::LeftParen | TokenKind::RightParen))
        .collect();
    let [path @ .., module, dot, name] = inside.as_slice() else {
        return None;
    };
    let is =
        |token: &Token, text: &str| matches!(&token.kind, TokenKind::Ident(word) if word == text);
    let qualified = path.len() % 2 == 0
        && path.chunks(2).all(|pair| {
            matches!(pair[0].kind, TokenKind::Ident(_))
                && matches!(pair[1].kind, TokenKind::PathSep)
        });
    (qualified && is(module, "Channel") && matches!(dot.kind, TokenKind::Dot) && is(name, function))
        .then(|| (path.to_vec(), *module, *name))
}

fn renamed_channel_calls(set: &mut DiagnosticSet, inputs: &[SourceInput<'_>]) {
    let mut lexed: BTreeMap<usize, Vec<Token>> = BTreeMap::new();
    let user = |source: usize| {
        inputs
            .get(source)
            .filter(|input| input.origin == ModuleOrigin::User)
    };
    // Every candidate whose callee is the old name in a source of the program becomes an `E1040`,
    // shown or past the display limit: the counts of the codes follow, so that the language
    // server, which offers a quick fix only when it lowers the count of its code, offers this one.
    let candidates = std::mem::take(&mut set.data_channel_candidates);
    let mut renamed = 0;
    for (callee, function) in &candidates {
        let source = callee.source.unwrap_or(0);
        let Some(input) = user(source) else {
            continue;
        };
        let tokens = lexed
            .entry(source)
            .or_insert_with(|| lexer::lex_all(input.text, input.edition).0);
        if old_channel_name(tokens, *callee, function).is_some() {
            renamed += 1;
        }
    }
    for diagnostic in &mut set.diagnostics {
        let Some((function, callee)) = renames_to_data_channel(diagnostic) else {
            continue;
        };
        let source = callee.source.or(diagnostic.span.source).unwrap_or(0);
        let Some(input) = user(source) else {
            continue;
        };
        let tokens = lexed
            .entry(source)
            .or_insert_with(|| lexer::lex_all(input.text, input.edition).0);
        let Some((path, module, name)) = old_channel_name(tokens, callee, function) else {
            continue;
        };
        let mut span = path.first().copied().unwrap_or(module).span;
        span.end = name.span.end;
        span.source = Some(source);
        // The name as written, with `DataChannel` for `Channel`.
        let written = format!(
            "{}DataChannel{}",
            &input.text[span.start..module.span.start],
            &input.text[module.span.end..span.end]
        );
        let end = if function == "send" {
            "Sender"
        } else {
            "Receiver"
        };
        // The namespace written before `Channel` (`std::`), in the message and the title too (E18).
        let prefix: String = path
            .chunks(2)
            .map(|pair| format!("{}::", &input.text[pair[0].span.start..pair[0].span.end]))
            .collect();
        // E19: the replacement must name the std `DataChannel` where the call is (the checker
        // tells which spellings do): the name as written when it does, `std::` before a bare
        // name that a module or a local binding of the program takes, and no fix when neither
        // spelling names it (a namespace `std` of the program that holds `DataChannel`).
        let (bare, qualified) = diagnostic.detail.data_channel.unwrap_or((true, true));
        let replacement = if prefix.is_empty() {
            if bare {
                Some((String::new(), written))
            } else if qualified {
                Some(("std::".to_owned(), format!("std::{written}")))
            } else {
                None
            }
        } else if prefix == "std::" && qualified {
            Some((prefix.clone(), written))
        } else {
            None
        };
        let shown = replacement
            .as_ref()
            .map_or(prefix.as_str(), |(chosen, _)| chosen.as_str());
        let renamed = Diagnostic::of(
            crate::diagnostic_kinds::DiagnosticKind::RenamedToDataChannel,
            format!("'{prefix}Channel.{function}' of a DataChannel.{end} is now '{shown}DataChannel.{function}'"),
            span,
        )
        .with_help("the channel with separate Sender and Receiver ends was renamed to DataChannel; the name Channel is now Go's two-way channel (Channel.make)");
        *diagnostic = match replacement {
            Some((chosen, text)) => renamed.fix(
                format!("write '{chosen}DataChannel.{function}'"),
                Applicability::Certain,
                vec![Edit { span, text }],
            ),
            None => renamed,
        };
    }
    // The candidates are taken: a second pass over the same set moves nothing.
    if renamed > 0 {
        let mismatches = (crate::diagnostic::Severity::Error, "E1003");
        if let Some(count) = set.counts.get_mut(&mismatches) {
            *count = count.saturating_sub(renamed);
            if *count == 0 {
                set.counts.remove(&mismatches);
            }
        }
        *set.counts
            .entry((crate::diagnostic::Severity::Error, "E1040"))
            .or_default() += renamed;
    }
}

/// A hint with token patterns replaces the help of the emission site, which does not look at
/// the tokens around the diagnostic; a hint without patterns only fills an empty help.
fn annotate_with(set: &mut DiagnosticSet, inputs: &[SourceInput<'_>], index: &Index) {
    let mut lexed: BTreeMap<usize, Vec<Token>> = BTreeMap::new();
    for diagnostic in &mut set.diagnostics {
        let Some(candidates) = diagnostic.kind.and_then(|kind| index.get(kind)) else {
            continue;
        };
        let source = diagnostic.span.source.unwrap_or(0);
        let Some(input) = inputs
            .get(source)
            .filter(|input| input.origin == ModuleOrigin::User)
        else {
            continue;
        };
        let tokens = lexed
            .entry(source)
            .or_insert_with(|| lexer::lex_all(input.text, input.edition).0);
        let chosen = candidates.iter().find(|hint| {
            hint.message_has
                .iter()
                .all(|fragment| diagnostic.message.contains(fragment))
                && if hint.patterns.is_empty() {
                    diagnostic.help.is_none()
                } else {
                    hint.patterns
                        .iter()
                        .any(|pattern| matches(pattern, tokens, input.text, diagnostic))
                }
        });
        if let Some(hint) = chosen {
            apply(hint, tokens, diagnostic);
        }
    }
}

/// The index of the main token: the token that starts where the span starts.
fn main_token(tokens: &[Token], diagnostic: &Diagnostic) -> Option<usize> {
    let index = tokens.partition_point(|token| token.span.start < diagnostic.span.start);
    tokens
        .get(index)
        .is_some_and(|token| token.span.start == diagnostic.span.start)
        .then_some(index)
}

fn element_matches(element: &str, kind: Option<&TokenKind>, text: &str) -> bool {
    match element {
        "<any>" => true,
        "<int>" => matches!(kind, Some(TokenKind::Integer(_))),
        "<ident>" => matches!(kind, Some(TokenKind::Ident(_))),
        "<upper>" => {
            matches!(kind, Some(TokenKind::Ident(name)) if name.starts_with(|c: char| c.is_ascii_uppercase()))
        }
        "<string>" => matches!(kind, Some(TokenKind::String(_))),
        literal => literal == text,
    }
}

/// Whether `pattern` matches the tokens around the main token. Without a main token (a character
/// that is no token), the text of the span stands for it, and only a one-element pattern can match.
fn matches(pattern: &[&str], tokens: &[Token], text: &str, diagnostic: &Diagnostic) -> bool {
    let Some(anchor) = pattern.iter().position(|element| element.starts_with('@')) else {
        return false;
    };
    let element = |offset: usize| pattern[offset].trim_start_matches('@');
    let Some(main) = main_token(tokens, diagnostic) else {
        let span = diagnostic.span;
        return pattern.len() == 1
            && text
                .get(span.start..span.end.max(span.start))
                .is_some_and(|spelled| element_matches(element(0), None, spelled));
    };
    (0..pattern.len()).all(|offset| {
        (main + offset)
            .checked_sub(anchor)
            .and_then(|index| tokens.get(index))
            .is_some_and(|token| {
                let spelled = text.get(token.span.start..token.span.end).unwrap_or("");
                element_matches(element(offset), Some(&token.kind), spelled)
            })
    })
}

fn apply(hint: &Hint, tokens: &[Token], diagnostic: &mut Diagnostic) {
    diagnostic.help = Some(hint.help.to_string());
    let Some(fix) = &hint.fix else {
        return;
    };
    let Some(main) = main_token(tokens, diagnostic) else {
        return;
    };
    if diagnostic.fixes.len() < MAX_FIXES {
        let mut span = tokens[main].span;
        span.source = diagnostic.span.source;
        diagnostic.fixes.push(Fix {
            title: format!("replace with '{}'", fix.replace),
            applicability: fix.applicability,
            edits: vec![Edit {
                span,
                text: fix.replace.to_string(),
            }],
        });
    }
}

pub static TABLE: &[Hint] = &[
    Hint {
        id: "tuple-dot-index",
        title: "Tuple elements are read by pattern matching",
        kind: "expected_identifier",
        message_has: &[],
        patterns: &[&[".", "@<int>"]],
        help: "read a tuple element by pattern matching, as in 'match pair with | (first, _) -> first'",
        bad: r#"def first :: (i64 * i64) -> i64 = \pair -> pair.0
"#,
        good: r#"def first :: (i64 * i64) -> i64 = \pair ->
    match pair with
    | (left, _) -> left
"#,
        fix: None,
    },
    Hint {
        id: "type-ascription",
        title: "A value is annotated on its binding",
        kind: "expected_token",
        message_has: &["closing delimiter"],
        patterns: &[&["(", "<any>", "@:"]],
        help: "annotate the binding instead, as in 'let x: i64 = 5'",
        bad: r#"let x = (5: i64)
"#,
        good: r#"let x: i64 = 5
"#,
        fix: None,
    },
    Hint {
        id: "display-to-string",
        title: "str and Display.display",
        kind: "class_has_no_method",
        message_has: &["no method 'to_string'"],
        patterns: &[&["Display", ".", "@to_string"]],
        help: "use 'str value' to consume a value or 'Display.display value' to borrow it",
        bad: r#"let s = Display.to_string 5
"#,
        good: r#"let s = str 5
"#,
        fix: None,
    },
    Hint {
        id: "new-is-reserved",
        title: "'new' is a reserved word",
        kind: "expected_identifier",
        message_has: &[],
        patterns: &[&["let", "@new"]],
        help: "'new' is a reserved word; choose another name such as 'create'",
        bad: r#"let new = 1
"#,
        good: r#"let create = 1
"#,
        fix: None,
    },
    Hint {
        id: "abs-on-integer",
        title: "'abs' is for f64; integers use Int.abs",
        kind: "type_mismatch",
        message_has: &["found f64"],
        patterns: &[&["@abs", "<ident>"]],
        help: "'abs' takes an f64; use 'Int.abs' for a signed integer",
        bad: r#"def f :: i64 -> i64 = \n -> abs n
"#,
        good: r#"def f :: i64 -> i64 = \n -> Int.abs n
"#,
        fix: None,
    },
    Hint {
        id: "return-after-then",
        title: "A choice in a computation expression uses braces",
        // `if c then return 1` without `else` must be `unit`: the value of `return` is the mismatch.
        kind: "type_mismatch",
        message_has: &["expected unit"],
        patterns: &[&["then", "return", "@<any>"]],
        help: "write a choice in a computation expression as 'if c { return a } else { return b }'",
        bad: r#"def f :: bool -> Maybe<i64> = \c ->
    Maybe {
        if c then return 1
        return 2
    }
"#,
        good: r#"def f :: bool -> Maybe<i64> = \c ->
    Maybe {
        if c { return 1 } else { return 2 }
    }
"#,
        fix: None,
    },
    Hint {
        id: "fn-unit-parameter",
        title: "An implementation takes '_unit', not '()'",
        kind: "expected_token",
        message_has: &["explicit return type"],
        patterns: &[&["(", ")", "@="]],
        help: "write the implementation as 'fn name _unit = ...'; '()' is not a parameter pattern there",
        bad: r#"def f :: unit -> i64
fn f () = 1
"#,
        good: r#"def f :: unit -> i64
fn f _unit = 1
"#,
        fix: None,
    },
    Hint {
        id: "union-braces",
        title: "A union is written with = and |",
        kind: "expected_token",
        message_has: &["after the union name"],
        patterns: &[&["<upper>", "@{"]],
        help: "declare a union with '=' and '|', as in 'union Reading = Missing | Value of i64'",
        bad: r#"union Reading { Missing, Value(i64) }
"#,
        good: r#"union Reading = Missing | Value of i64
"#,
        fix: None,
    },
    Hint {
        id: "for-braces",
        title: "A for loop uses 'do' and an indented body",
        kind: "expected_token",
        message_has: &["after the enumerable expression"],
        patterns: &[&["@{"]],
        help: "write 'for i in a .. b do' and indent the body; the range includes both ends",
        bad: r#"def f :: i64 -> i64 = \n ->
    let mut t = 0
    for i in 0 .. n { t = t + i }
    t
"#,
        good: r#"def f :: i64 -> i64 = \n ->
    let mut t = 0
    for i in 0 .. n do
        t = t + i
    t
"#,
        fix: None,
    },
    Hint {
        id: "while-braces",
        title: "A while loop uses 'do' and an indented body",
        kind: "expected_token",
        message_has: &["after the while condition"],
        patterns: &[&["@{"]],
        help: "write 'while condition do' and indent the body",
        bad: r#"def f :: i64 -> i64 = \n ->
    let mut i = 0
    while i < n {
        i = i + 1
    }
    i
"#,
        good: r#"def f :: i64 -> i64 = \n ->
    let mut i = 0
    while i < n do
        i = i + 1
    i
"#,
        fix: None,
    },
    Hint {
        id: "print-macro",
        title: "Printing is IO.puts",
        kind: "unknown_value",
        message_has: &[],
        patterns: &[&["@println", "!"]],
        help: "write a line with 'IO.puts' in an IO block, or use 'Debug.print' while debugging",
        bad: r#"def f :: unit -> unit = \_ -> println!("x")
"#,
        good: r#"IO.puts "x"
"#,
        fix: None,
    },
    Hint {
        id: "compound-assignment",
        title: "Unsupported compound assignment operator",
        kind: "expected_expression",
        message_has: &[],
        patterns: &[
            &["**", "@="],
            &["&&&", "@="],
            &["|||", "@="],
            &["^^^", "@="],
            &["<<<", "@="],
            &[">>>", "@="],
        ],
        help: "only + - * / % have an '=' form; write 'x = x op y'",
        bad: r#"def f :: i64 -> i64 = \n ->
    let mut x = n
    x **= 2
    x
"#,
        good: r#"def f :: i64 -> i64 = \n ->
    let mut x = n
    x = x ** 2
    x
"#,
        fix: None,
    },
    Hint {
        id: "module-path-call",
        title: "A module member is reached with '.'",
        kind: "expected_binding_end",
        message_has: &[],
        patterns: &[&["<upper>", "@::", "<ident>"]],
        help: "reach a module member with '.', as in 'String.len s'; '::' only joins namespace parts",
        bad: r#"def f :: unit -> i64 = \_ ->
    let n = String::len "abc"
    n
"#,
        good: r#"def f :: unit -> i64 = \_ ->
    let n = String.len "abc"
    n
"#,
        fix: None,
    },
    Hint {
        id: "method-call",
        title: "No methods; call the module function",
        kind: "field_access_non_record",
        message_has: &[],
        patterns: &[&[".", "@<ident>", "("]],
        help: "there are no methods; call the module function, as in 'Array.len xs' or 'Array.map f xs'",
        bad: r#"def f :: [i64] -> [i64] = \xs -> xs.map(\x -> x + 1)
"#,
        good: r#"def f :: [i64] -> [i64] = \xs -> Array.map (\x -> x + 1) xs
"#,
        fix: None,
    },
    Hint {
        id: "struct-keyword",
        title: "A struct is a record",
        kind: "unknown_value",
        message_has: &[],
        patterns: &[&["@struct"]],
        help: "declare a record with 'record Point { x: i64, y: i64 }'",
        bad: r#"struct Point { x: i64 }
"#,
        good: r#"record Point { x: i64 }
"#,
        fix: None,
    },
    Hint {
        id: "null-value",
        title: "No null; use Maybe",
        kind: "unknown_value",
        message_has: &[],
        patterns: &[&["@null"]],
        help: "there is no null; use 'Maybe<T>' with 'Maybe.None' and 'Maybe.Some value'",
        bad: r#"def f :: unit -> i64 = \_ -> null
"#,
        good: r#"def f :: unit -> Maybe<i64> = \_ -> Maybe.None
"#,
        fix: None,
    },
    Hint {
        id: "question-mark",
        title: "'?' is not an operator",
        kind: "expected_expression",
        message_has: &["expected an expression"],
        patterns: &[&["?", "<any>", "@:"]],
        help: "'?' is not an operator but a typed hole; write 'if c then a else b', or 'match' on a Result or Maybe",
        bad: r#"def f :: bool -> i64 = \c -> c ? 1 : 2
"#,
        good: r#"def f :: bool -> i64 = \c -> if c then 1 else 2
"#,
        fix: None,
    },
    Hint {
        id: "let-in",
        title: "No 'let ... in'",
        kind: "expected_expression",
        message_has: &[],
        patterns: &[&["->", "@let"]],
        help: "start an indented body for the bindings: 'let x = 1' on its own line, then the result below",
        bad: r#"def f :: unit -> i64 = \_ -> let x = 1 in x
"#,
        good: r#"def f :: unit -> i64 = \_ ->
    let x = 1
    x
"#,
        fix: None,
    },
    Hint {
        id: "and-as-boolean",
        title: "Boolean and is '&&'",
        kind: "and_without_recursive_group",
        message_has: &[],
        patterns: &[&["<ident>", "and", "@<ident>"]],
        help: "'and' continues recursive groups; write '&&' for boolean and, '||' for or",
        bad: r#"def f :: bool -> bool -> bool = \a b -> a and b
"#,
        good: r#"def f :: bool -> bool -> bool = \a b -> a && b
"#,
        fix: None,
    },
    Hint {
        id: "pub-keyword",
        title: "No 'pub'; declarations are public by default",
        kind: "expected_token",
        message_has: &["end of the file"],
        patterns: &[&["pub", "@def"]],
        help: "declarations are public by default; write 'private def' to hide one and 'export def' for a C export",
        bad: r#"pub def f :: i64 -> i64 = \x -> x
"#,
        good: r#"def f :: i64 -> i64 = \x -> x
"#,
        fix: None,
    },
    Hint {
        id: "use-import",
        title: "Imports are 'using Namespace'",
        kind: "expected_token",
        message_has: &["end of the file"],
        patterns: &[&["use", "<ident>", "@::"]],
        help: "import a namespace with 'using Namespace' at the top of the file",
        bad: r#"use std::io;
"#,
        good: r#"using std
"#,
        fix: None,
    },
    Hint {
        id: "generic-angle-def",
        title: "Generics are type variables like 'a",
        kind: "expected_token",
        message_has: &["after the declaration name"],
        patterns: &[&["def", "<ident>", "@<"]],
        help: "write generics as type variables in the signature, as in \"def id :: 'a -> 'a = \\\\x -> x\"",
        bad: r#"def id<T> :: T -> T = \x -> x
"#,
        good: r#"def id :: 'a -> 'a = \x -> x
"#,
        fix: None,
    },
    Hint {
        id: "def-parameter-list",
        title: "A def has a signature and a lambda",
        kind: "expected_token",
        message_has: &["after the declaration name"],
        patterns: &[&["def", "<ident>", "@("]],
        help: "declare a function as 'def name :: ParamType -> ResultType = \\arg -> body'",
        bad: r#"def f(x: i64): i64 = x
"#,
        good: r#"def f :: i64 -> i64 = \x -> x
"#,
        fix: None,
    },
    Hint {
        id: "record-call",
        title: "A record is built with field names",
        kind: "unknown_value",
        message_has: &[],
        patterns: &[&["@<upper>", "("]],
        help: "build a record with field names, as in 'Point { x: 1, y: 2 }'",
        bad: r#"record Point { x: i64, y: i64 }
let p = Point(1, 2)
"#,
        good: r#"record Point { x: i64, y: i64 }
let p = Point { x: 1, y: 2 }
"#,
        fix: None,
    },
    Hint {
        id: "module-len",
        title: "Length is .length or Array.len",
        kind: "unknown_module_member",
        message_has: &[],
        patterns: &[&["<upper>", ".", "@size"]],
        help: "the length of an array, list, or string is 'xs.length', 'Array.len xs', or 'String.len s'",
        bad: r#"def f :: [i64] -> i64 = \xs -> Array.size xs
"#,
        good: r#"def f :: [i64] -> i64 = \xs -> Array.len xs
"#,
        fix: None,
    },
    Hint {
        id: "len-function",
        title: "Length is .length or Array.len",
        kind: "unknown_value",
        message_has: &[],
        patterns: &[&["@len", "<ident>"]],
        help: "the length of an array, list, or string is 'xs.length' or 'Array.len xs'",
        bad: r#"def f :: [i64] -> i64 = \xs -> len xs
"#,
        good: r#"def f :: [i64] -> i64 = \xs -> Array.len xs
"#,
        fix: None,
    },
    Hint {
        id: "option-type",
        title: "Option is Maybe",
        kind: "unknown_type_name",
        message_has: &[],
        patterns: &[&["@Option", "<"]],
        help: "the optional type is 'Maybe<T>', with the cases 'Maybe.None' and 'Maybe.Some'",
        bad: r#"def f :: Option<i64> -> i64 = \o -> 0
"#,
        good: r#"def f :: Maybe<i64> -> i64 = \o -> 0
"#,
        fix: Some(HintFix {
            applicability: Applicability::Likely,
            replace: "Maybe",
        }),
    },
    Hint {
        id: "integer-type-name",
        title: "Integer types are sized",
        kind: "unknown_type_name",
        message_has: &[],
        patterns: &[&["@Int"], &["@int"], &["@integer"]],
        help: "write a sized integer type such as 'i32' or 'i64'",
        bad: r#"def f :: int -> int = \x -> x
"#,
        good: r#"def f :: i32 -> i32 = \x -> x
"#,
        fix: None,
    },
    Hint {
        id: "float-type-name",
        title: "Float types are f32 and f64",
        kind: "unknown_type_name",
        message_has: &[],
        patterns: &[&["@float"], &["@Float"], &["@double"]],
        help: "write a sized floating-point type: 'f64' or 'f32'",
        bad: r#"def f :: float -> float = \x -> x
"#,
        good: r#"def f :: f64 -> f64 = \x -> x
"#,
        fix: Some(HintFix {
            applicability: Applicability::Maybe,
            replace: "f64",
        }),
    },
    Hint {
        id: "string-type-name",
        title: "The string type is 'string'",
        kind: "unknown_type_name",
        message_has: &[],
        patterns: &[&["@str"], &["@Str"]],
        help: "the string type is written 'string'",
        bad: r#"def f :: str -> str = \x -> x
"#,
        good: r#"def f :: string -> string = \x -> x
"#,
        fix: Some(HintFix {
            applicability: Applicability::Likely,
            replace: "string",
        }),
    },
    Hint {
        id: "match-without-with",
        title: "A match needs 'with'",
        kind: "expected_token",
        message_has: &["after the matched expression"],
        patterns: &[],
        help: "write 'match value with' and then one '| pattern -> result' arm per line",
        bad: r#"def f :: i64 -> i64 = \x -> match x | 1 -> 2 | _ -> 3
"#,
        good: r#"def f :: i64 -> i64 = \x -> match x with | 1 -> 2 | _ -> 3
"#,
        fix: None,
    },
    Hint {
        id: "match-fat-arrow",
        title: "A match arm uses '->'",
        kind: "expected_token",
        message_has: &["after the pattern"],
        patterns: &[&["@=>"]],
        help: "separate a match pattern from its result with '->', not '=>'",
        bad: r#"def f :: i64 -> i64 = \x -> match x with | 1 => 2 | _ => 3
"#,
        good: r#"def f :: i64 -> i64 = \x -> match x with | 1 -> 2 | _ -> 3
"#,
        fix: Some(HintFix {
            applicability: Applicability::Likely,
            replace: "->",
        }),
    },
    Hint {
        id: "match-arm-bar",
        title: "Every match arm starts with '|'",
        kind: "match_without_arms",
        message_has: &[],
        patterns: &[],
        help: "start every arm with '|', as in 'match x with | 1 -> a | _ -> b'",
        bad: r#"def f :: i64 -> i64 = \x ->
    match x with
    1 -> 2
    _ -> 3
"#,
        good: r#"def f :: i64 -> i64 = \x ->
    match x with
    | 1 -> 2
    | _ -> 3
"#,
        fix: None,
    },
    Hint {
        id: "true-false-case",
        title: "Booleans are 'true' and 'false'",
        kind: "unknown_value",
        message_has: &[],
        patterns: &[&["@True"]],
        help: "the boolean literals are 'true' and 'false'",
        bad: r#"def f :: unit -> bool = \_ -> True
"#,
        good: r#"def f :: unit -> bool = \_ -> true
"#,
        fix: Some(HintFix {
            applicability: Applicability::Likely,
            replace: "true",
        }),
    },
    Hint {
        id: "false-case",
        title: "Booleans are 'true' and 'false'",
        kind: "unknown_value",
        message_has: &[],
        patterns: &[&["@False"]],
        help: "the boolean literals are 'true' and 'false'",
        bad: r#"def f :: unit -> bool = \_ -> False
"#,
        good: r#"def f :: unit -> bool = \_ -> false
"#,
        fix: Some(HintFix {
            applicability: Applicability::Likely,
            replace: "false",
        }),
    },
    Hint {
        id: "void-value",
        title: "The unit value is '()'",
        kind: "unknown_value",
        message_has: &[],
        patterns: &[&["@void"]],
        help: "the unit value is written '()'",
        bad: r#"def f :: unit -> unit = \_ -> void
"#,
        good: r#"def f :: unit -> unit = \_ -> ()
"#,
        fix: Some(HintFix {
            applicability: Applicability::Maybe,
            replace: "()",
        }),
    },
    Hint {
        id: "char-double-quotes",
        title: "A char uses single quotes",
        kind: "type_mismatch",
        message_has: &["expected char, found string"],
        patterns: &[&["@<string>"]],
        help: "a char literal uses single quotes, as in 'a'",
        bad: r#"def f :: unit -> char = \_ -> "a"
"#,
        good: r#"def f :: unit -> char = \_ -> 'a'
"#,
        fix: None,
    },
    Hint {
        id: "string-single-quotes",
        title: "A string uses double quotes",
        kind: "char_literal_not_one_unit",
        message_has: &["char literal"],
        patterns: &[&["@<any>"]],
        help: "a string literal uses double quotes, as in \"abc\"",
        bad: r#"def f :: unit -> string = \_ -> 'abc'
"#,
        good: r#"def f :: unit -> string = \_ -> "abc"
"#,
        fix: None,
    },
    Hint {
        id: "lambda-pipes",
        title: "A lambda is '\\x -> body'",
        kind: "expected_expression",
        message_has: &[],
        patterns: &[&["(", "@|"]],
        help: "write a lambda as '\\\\x -> x + 1'",
        bad: r#"def f :: [i64] -> [i64] = \xs -> Array.map (|x| x + 1) xs
"#,
        good: r#"def f :: [i64] -> [i64] = \xs -> Array.map (\x -> x + 1) xs
"#,
        fix: None,
    },
    Hint {
        id: "lambda-fat-arrow",
        title: "A lambda is '\\x -> body'",
        kind: "expected_token",
        message_has: &["closing delimiter"],
        patterns: &[&["<ident>", "@=>"]],
        help: "write a lambda as '\\\\x -> x + 1'",
        bad: r#"def f :: [i64] -> [i64] = \xs -> Array.map (x => x + 1) xs
"#,
        good: r#"def f :: [i64] -> [i64] = \xs -> Array.map (\x -> x + 1) xs
"#,
        fix: None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostic::{DiagnosticKind, Span};
    use crate::syntax::Edition;

    fn hint(
        id: &'static str,
        message_has: &'static [&'static str],
        patterns: &'static [&'static [&'static str]],
    ) -> Hint {
        Hint {
            id,
            title: id,
            kind: "unknown_value",
            message_has,
            patterns,
            help: id,
            bad: "",
            good: "",
            fix: None,
        }
    }

    fn input(text: &str, origin: ModuleOrigin) -> SourceInput<'_> {
        SourceInput {
            path: "Main.tz",
            text,
            origin,
            namespace: "",
            edition: Edition::E2026,
            package: None,
            scope: None,
            target: crate::target::TargetProfile::host(),
            orphan_as_dependency: false,
        }
    }

    /// The help that `table` attaches to an `unknown_value` diagnostic at `start..end` of `text`.
    fn help_with(
        table: &'static [Hint],
        text: &str,
        start: usize,
        end: usize,
        origin: ModuleOrigin,
        help: Option<&str>,
    ) -> Option<String> {
        let mut diagnostic = Diagnostic::of(
            DiagnosticKind::UnknownValue,
            "unknown value 'x'",
            Span::new(start, end),
        );
        diagnostic.help = help.map(str::to_string);
        let mut set = DiagnosticSet::from(diagnostic);
        annotate_with(&mut set, &[input(text, origin)], &index(table));
        set.diagnostics[0].help.clone()
    }

    fn help(table: &'static [Hint], text: &str, start: usize, end: usize) -> Option<String> {
        help_with(table, text, start, end, ModuleOrigin::User, None)
    }

    #[test]
    fn matches_a_pattern_around_the_main_token() {
        static TABLE: LazyLock<[Hint; 1]> =
            LazyLock::new(|| [hint("dot-int", &[], &[&[".", "@<int>"]])]);
        let table: &'static [Hint] = &*TABLE;
        assert_eq!(help(table, "pair.0", 5, 6).as_deref(), Some("dot-int"));
        assert_eq!(help(table, "pair.x", 5, 6), None);
        // The span must start at a token: inside `pair` there is none, and the pattern has 2 elements.
        assert_eq!(help(table, "pair.0", 1, 2), None);
    }

    #[test]
    fn a_pseudo_token_needs_a_single_element_pattern() {
        static ONE: LazyLock<[Hint; 1]> = LazyLock::new(|| [hint("one", &[], &[&["@`"]])]);
        static TWO: LazyLock<[Hint; 1]> =
            LazyLock::new(|| [hint("two", &[], &[&["<ident>", "@`"]])]);
        assert_eq!(help(&*ONE, "a ` b", 2, 3).as_deref(), Some("one"));
        assert_eq!(help(&*TWO, "a ` b", 2, 3), None);
    }

    #[test]
    fn every_message_fragment_must_be_present() {
        static BOTH: LazyLock<[Hint; 1]> =
            LazyLock::new(|| [hint("both", &["unknown", "'x'"], &[])]);
        static MISSING: LazyLock<[Hint; 1]> =
            LazyLock::new(|| [hint("missing", &["unknown", "'y'"], &[])]);
        assert_eq!(help(&*BOTH, "x", 0, 1).as_deref(), Some("both"));
        assert_eq!(help(&*MISSING, "x", 0, 1), None);
    }

    #[test]
    fn an_existing_help_is_kept() {
        static PLAIN: LazyLock<[Hint; 1]> = LazyLock::new(|| [hint("plain", &[], &[])]);
        static TOKENS: LazyLock<[Hint; 1]> = LazyLock::new(|| [hint("tokens", &[], &[&["@x"]])]);
        let user = ModuleOrigin::User;
        assert_eq!(
            help_with(&*PLAIN, "x", 0, 1, user, Some("site")).as_deref(),
            Some("site")
        );
        // A hint that matched the tokens is more specific than the help of the emission site.
        assert_eq!(
            help_with(&*TOKENS, "x", 0, 1, user, Some("site")).as_deref(),
            Some("tokens")
        );
    }

    #[test]
    fn std_sources_get_no_hints() {
        static TABLE: LazyLock<[Hint; 1]> = LazyLock::new(|| [hint("any", &[], &[])]);
        assert_eq!(help_with(&*TABLE, "x", 0, 1, ModuleOrigin::Std, None), None);
    }

    #[test]
    fn the_first_matching_hint_wins() {
        static TABLE: LazyLock<[Hint; 3]> = LazyLock::new(|| {
            [
                hint("first", &["no such text"], &[]),
                hint("second", &[], &[&["@x"]]),
                hint("third", &[], &[]),
            ]
        });
        assert_eq!(help(&*TABLE, "x", 0, 1).as_deref(), Some("second"));
    }
}
