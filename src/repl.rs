//! `tsuzuri repl` (G13): a read-eval-print loop that recompiles. The session is the source
//! text of the accepted declarations and top-level statements. Each input is checked and run
//! as part of a generated `Main.tz` through the pipeline of `tsuzuri run`, so nothing but that
//! source carries over between inputs.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::check::CheckedModule;
use crate::check::semantic::SemanticIndex;
use crate::diagnostic::{Diagnostic, DiagnosticKind, DiagnosticSet, Severity, Span};
use crate::driver::{self, BuildOptions, OptLevel, Project};
use crate::syntax::{
    Expr, ExprKind, Ident, MAX_SOURCE_BYTES, Program, Provenance, Recursion, Token, TokenKind,
};

/// The REPL's command-line settings.
#[derive(Clone, Copy, Debug)]
pub struct ReplOptions {
    /// Native executable options. The REPL's default optimization level is 0.
    pub build: BuildOptions,
    /// How long one evaluation may run; `None` is unlimited.
    pub timeout: Option<Duration>,
}

impl Default for ReplOptions {
    fn default() -> Self {
        Self {
            build: BuildOptions {
                optimization: OptLevel::O0,
                trap_info: true,
                ..BuildOptions::default()
            },
            timeout: Some(Duration::from_secs(10)),
        }
    }
}

const COMMANDS: &str = "commands are :type, :load, :list, :reset, and :quit";
const NO_ARGUMENTS: &str = ":list, :reset, and :quit take no arguments";
const NAMESPACES: &str =
    "namespace and using declarations are not supported in the REPL; it has no other modules";
const EXTERNS: &str =
    "extern declarations are not supported in the REPL; use a project with 'tsuzuri run'";
const TESTS: &str = "test declarations are not supported in the REPL; use 'tsuzuri test'";
const BENCHES: &str = "bench declarations are not supported in the REPL; use 'tsuzuri bench'";
const MAIN: &str = "'main' cannot be defined in the REPL; enter its body as an input instead";

/// Runs the loop until `:quit` or the end of `input`. Results go to `output` and diagnostics
/// to `errors`; an evaluated program's own stderr goes to the process's stderr. When
/// `interactive`, it writes a banner and prompts to `output`.
pub fn run(
    options: ReplOptions,
    input: impl BufRead,
    mut output: impl Write,
    mut errors: impl Write,
    interactive: bool,
) -> io::Result<()> {
    let mut repl = Repl {
        options,
        session: Session::default(),
        messages: BTreeSet::new(),
    };
    // Every input builds a program, and a build key hashes the compiler's own file: the digest of a
    // file whose `stat` is the same is remembered (PB06).
    let mut resident = crate::resident::ResidentState::new();
    let _resident = crate::resident::Scope::enter(&mut resident);
    let mut reader = Reader { input };
    if interactive {
        writeln!(
            output,
            "Tsuzuri {} REPL; enter :quit to exit",
            env!("CARGO_PKG_VERSION")
        )?;
    }
    loop {
        if interactive {
            write!(output, "> ")?;
            output.flush()?;
        }
        let prompt = if interactive {
            Some(&mut output as &mut dyn Write)
        } else {
            None
        };
        let Some(entered) = reader.read(prompt)? else {
            break;
        };
        let quit = match entered {
            Entered::Command(line) => repl.command(&line, &mut output, &mut errors)?,
            Entered::Source(text) => {
                repl.source("input", text, &mut output, &mut errors)?;
                false
            }
            Entered::Rejected(diagnostic) => {
                render(&mut errors, [(&diagnostic, "input", "")])?;
                false
            }
        };
        output.flush()?;
        if quit {
            break;
        }
    }
    output.flush()
}

/// What the reader collected for one input.
#[derive(Debug, PartialEq)]
enum Entered {
    /// A line that starts with `:`.
    Command(String),
    /// Source lines joined with `\n`.
    Source(String),
    /// An input that was too large or not UTF-8, already discarded.
    Rejected(Diagnostic),
}

enum Line {
    Text(String),
    TooLong,
    Invalid,
}

struct Reader<R> {
    input: R,
}

impl<R: BufRead> Reader<R> {
    /// The next line without its `\n` and a `\r` before it, or `None` at the end of the input.
    /// A line longer than the source limit is discarded whole.
    fn line(&mut self) -> io::Result<Option<Line>> {
        let mut bytes = Vec::new();
        (&mut self.input)
            .take(MAX_SOURCE_BYTES as u64 + 1)
            .read_until(b'\n', &mut bytes)?;
        if bytes.is_empty() {
            return Ok(None);
        }
        if bytes.last() == Some(&b'\n') {
            bytes.pop();
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
        } else if bytes.len() > MAX_SOURCE_BYTES {
            loop {
                let mut rest = Vec::new();
                let count = (&mut self.input)
                    .take(1 << 16)
                    .read_until(b'\n', &mut rest)?;
                if count == 0 || rest.last() == Some(&b'\n') {
                    break;
                }
            }
            return Ok(Some(Line::TooLong));
        }
        Ok(Some(
            String::from_utf8(bytes).map_or(Line::Invalid, Line::Text),
        ))
    }

    /// Reads one input: a command line, or source lines. Source whose first line fails to
    /// parse at its end continues up to an empty line or the end of the input (D7).
    fn read(&mut self, mut prompt: Option<&mut dyn Write>) -> io::Result<Option<Entered>> {
        let first = loop {
            match self.line()? {
                None => return Ok(None),
                Some(Line::Text(line)) if line.trim().is_empty() => {
                    if let Some(prompt) = prompt.as_deref_mut() {
                        write!(prompt, "> ")?;
                        prompt.flush()?;
                    }
                }
                Some(Line::Text(line)) => break line,
                Some(Line::TooLong) => return Ok(Some(too_large())),
                Some(Line::Invalid) => return Ok(Some(invalid_utf8())),
            }
        };
        if first.trim_start().starts_with(':') {
            return Ok(Some(Entered::Command(first)));
        }
        let mut text = first;
        let incomplete = crate::parser::parse(&text)
            .is_err_and(|error| error.span.start >= text.trim_end().len());
        if incomplete {
            loop {
                if let Some(prompt) = prompt.as_deref_mut() {
                    write!(prompt, ". ")?;
                    prompt.flush()?;
                }
                match self.line()? {
                    None => break,
                    Some(Line::Text(line)) if line.is_empty() => break,
                    Some(Line::Text(line)) => {
                        text.push('\n');
                        text.push_str(&line);
                        if text.len() > MAX_SOURCE_BYTES {
                            self.skip_block()?;
                            return Ok(Some(too_large()));
                        }
                    }
                    Some(Line::TooLong) => {
                        self.skip_block()?;
                        return Ok(Some(too_large()));
                    }
                    Some(Line::Invalid) => {
                        self.skip_block()?;
                        return Ok(Some(invalid_utf8()));
                    }
                }
            }
        }
        Ok(Some(Entered::Source(text)))
    }

    /// Discards lines up to an empty line or the end of the input.
    fn skip_block(&mut self) -> io::Result<()> {
        while let Some(line) = self.line()? {
            if matches!(line, Line::Text(text) if text.is_empty()) {
                break;
            }
        }
        Ok(())
    }
}

fn too_large() -> Entered {
    Entered::Rejected(Diagnostic::of(
        DiagnosticKind::SourceTooLarge,
        format!("source exceeds the {MAX_SOURCE_BYTES}-byte limit; split the program"),
        Span::default(),
    ))
}

fn invalid_utf8() -> Entered {
    Entered::Rejected(Diagnostic::of(
        DiagnosticKind::InputNotUtf8,
        "cannot read the input: it is not valid UTF-8",
        Span::default(),
    ))
}

/// Reports a command's own error at `input:1:1`.
fn command_error(
    errors: &mut impl Write,
    line: &str,
    kind: DiagnosticKind,
    message: &str,
) -> io::Result<()> {
    render(
        errors,
        [(
            &Diagnostic::of(kind, message, Span::default()),
            "input",
            line,
        )],
    )
}

/// Writes rendered errors, separated by empty lines like the other commands' diagnostics.
fn render<'a>(
    errors: &mut impl Write,
    diagnostics: impl IntoIterator<Item = (&'a Diagnostic, &'a str, &'a str)>,
) -> io::Result<()> {
    for (index, (diagnostic, path, text)) in diagnostics.into_iter().enumerate() {
        if index != 0 {
            writeln!(errors)?;
        }
        writeln!(
            errors,
            "{}",
            diagnostic.render_with_severity("error", path, text)
        )?;
    }
    Ok(())
}

/// What an item defines; an input item replaces the session's items with the same key (D4).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    /// A function, constant, or active pattern case.
    Value(String),
    /// A record, union, type alias, or type class.
    Type(String),
    /// An instance: its class and its type without spaces.
    Instance(String, String),
    /// A top-level `let`.
    Binding(String),
}

/// A declaration, or a top-level statement, as the session keeps it.
#[derive(Clone, Debug)]
struct Item {
    /// The names it defines. A statement such as `c = c + 1;` has none and stays until `:reset`.
    keys: Vec<Key>,
    /// GC83: variable bound names in a statement (including uppercase `let LIMIT = ...`, `as`
    /// binders, and `TypeTest` binders; resolved nullary union cases and active-pattern
    /// recognizers are dropped via `fixed_names`).
    names: Vec<String>,
    /// GC83: guaranteed variable binders (`let name = ...`, `let mut name = ...`, `as` binders,
    /// `TypeTest` binders, and array-rest binders) that are never filtered as union cases.
    fixed_names: BTreeSet<String>,
    /// GC83: true when the statement is a `let rec ... and ...` group (replaced as a whole).
    is_rec_group: bool,
    /// GC83 (D1): canonical path of the `:load` file that introduced this item, if any.
    loaded_from: Option<std::path::PathBuf>,
    text: String,
    /// `(offset in text, offset in the input)` at the start of each run copied from the input.
    pieces: Vec<(usize, usize)>,
    /// The names of the `let`s in `text`, each with the offset of its name in `text`: one for a
    /// `let`, one for every function of a `let rec ... and` group, in order.
    bindings: Vec<(String, usize)>,
}

/// Maps an offset in an item's text to the input through the item's pieces.
fn input_offset(pieces: &[(usize, usize)], offset: usize) -> usize {
    let (at, from) = pieces
        .iter()
        .rev()
        .find(|(at, _)| *at <= offset)
        .copied()
        .unwrap_or_default();
    from + (offset - at)
}

/// The accepted declarations and top-level statements, in the order `:list` shows them.
#[derive(Clone, Debug, Default)]
struct Session {
    declarations: Vec<Item>,
    bindings: Vec<Item>,
    /// GC83: nullary union case names from `std` seen in accepted checks.
    std_non_binders: BTreeSet<String>,
}

impl Session {
    fn items(&self) -> impl Iterator<Item = &Item> {
        self.declarations.iter().chain(&self.bindings)
    }

    /// The source that `:list` shows; `session:<line>` positions count its lines.
    fn listing(&self) -> String {
        self.items()
            .map(|item| format!("{}\n", item.text))
            .collect()
    }

    /// The offset of each item in [`Session::listing`].
    fn offsets(&self) -> Vec<usize> {
        let mut offset = 0;
        self.items()
            .map(|item| {
                let start = offset;
                offset += item.text.len() + 1;
                start
            })
            .collect()
    }

    fn merged(&self, input: &Input) -> Self {
        let decl_values = input.declaration_value_names();
        let loaded_from = input.loaded_from.as_deref();
        let declarations = merge_declarations(&self.declarations, &input.declarations, loaded_from)
            .into_iter()
            .map(|placed| match placed {
                Placed::Session(index) => self.declarations[index].clone(),
                Placed::Input(index) => {
                    let mut item = input.declarations[index].clone();
                    item.loaded_from = input.loaded_from.clone();
                    item
                }
            })
            .collect();
        let active_patterns =
            merged_active_patterns(&self.declarations, &input.declarations, loaded_from);
        let refined_input = refine_binding_items(&input.bindings, &active_patterns);
        let bindings = merge_statements(
            &self.bindings,
            &refined_input,
            &decl_values,
            loaded_from,
            &active_patterns,
        )
        .into_iter()
        .map(|placed| match placed {
            Placed::Session(index) => self.bindings[index].clone(),
            Placed::Input(index) => {
                let mut item = refined_input[index].clone();
                item.loaded_from = input.loaded_from.clone();
                item
            }
        })
        .collect();
        Self {
            declarations,
            bindings,
            std_non_binders: self.std_non_binders.clone(),
        }
    }
}

/// Where an item of the merged program comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Placed {
    Session(usize),
    Input(usize),
}

fn same_loaded_file(item: &Item, loaded_from: Option<&Path>) -> bool {
    loaded_from.is_some() && item.loaded_from.as_deref() == loaded_from
}

/// Merges declarations (order does not matter), removing items from the same reloaded `:load`
/// file (GC83 D1) in addition to items sharing a key.
fn merge_declarations(session: &[Item], input: &[Item], loaded_from: Option<&Path>) -> Vec<Placed> {
    let mut placed: Vec<_> = (0..session.len()).map(Placed::Session).collect();
    for (index, item) in input.iter().enumerate() {
        let mut first = None;
        let mut position = 0;
        while position < placed.len() {
            let shares = matches!(placed[position], Placed::Session(old)
                if session[old].keys.iter().any(|key| item.keys.contains(key)));
            if shares && first.is_some() {
                placed.remove(position);
                continue;
            }
            if shares {
                first = Some(position);
            }
            position += 1;
        }
        match first {
            Some(position) => placed[position] = Placed::Input(index),
            None => placed.push(Placed::Input(index)),
        }
    }
    if loaded_from.is_some() {
        placed.retain(|entry| match entry {
            Placed::Session(old) => !same_loaded_file(&session[*old], loaded_from),
            Placed::Input(_) => true,
        });
    }
    placed
}

/// GC83: merges top-level statements while preserving input order, keeping partially rebound
/// pattern `let`s, removing `let rec` groups on any rebound name, removing `let`s shadowed by
/// declaration `Key::Value` names, and removing items from the same reloaded `:load` file (D1).
fn merge_statements(
    session: &[Item],
    input: &[Item],
    decl_values: &[String],
    loaded_from: Option<&Path>,
    active_patterns: &ActivePatterns,
) -> Vec<Placed> {
    let rebound: std::collections::BTreeSet<&str> = input
        .iter()
        .flat_map(|item| item.names.iter().map(String::as_str))
        .chain(decl_values.iter().map(String::as_str))
        .collect();
    let removed: Vec<bool> = session
        .iter()
        .map(|old| {
            same_loaded_file(old, loaded_from)
                || (old.is_rec_group
                    && old.names.iter().any(|name| rebound.contains(name.as_str())))
                || (!old.names.is_empty()
                    && old.names.iter().all(|name| rebound.contains(name.as_str())))
        })
        .collect();
    let shares_name = |a: &Item, b: &Item| a.names.iter().any(|name| b.names.contains(name));
    let input_idents: Vec<_> = input
        .iter()
        .map(|item| free_value_refs(&item.text, active_patterns))
        .collect();
    let session_idents: Vec<_> = session
        .iter()
        .map(|item| free_value_refs(&item.text, active_patterns))
        .collect();
    let after: Vec<usize> = input
        .iter()
        .map(|item| {
            session
                .iter()
                .enumerate()
                .filter(|(idx, old)| !removed[*idx] && shares_name(old, item))
                .map(|(idx, _)| idx + 1)
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut low = vec![0usize; input.len()];
    for (i, idents) in input_idents.iter().enumerate() {
        let mut need = session
            .iter()
            .enumerate()
            .filter(|(idx, old)| {
                !removed[*idx] && old.names.iter().any(|name| idents.contains(name))
            })
            .map(|(idx, _)| idx + 1)
            .max()
            .unwrap_or(0)
            .max(after[i]);
        for (prev_i, prev_item) in input.iter().enumerate().take(i) {
            if prev_item.names.iter().any(|name| idents.contains(name)) {
                need = need.max(low[prev_i]);
            }
        }
        low[i] = need;
    }
    let mut upper = vec![session.len(); input.len()];
    for (i, item) in input.iter().enumerate() {
        if let Some(pos) = session.iter().enumerate().position(|(idx, old)| {
            removed[idx] && (same_loaded_file(old, loaded_from) || shares_name(old, item))
        }) {
            upper[i] = pos;
        }
    }
    let mut limits = vec![session.len(); input.len()];
    let mut running = session.len();
    for i in (0..input.len()).rev() {
        running = running.min(upper[i]);
        limits[i] = running;
    }
    let name_deadline = |name: &str| {
        let mut saw_removed = false;
        for (slot, old) in session.iter().enumerate() {
            if !removed[slot] && saw_removed && session_idents[slot].contains(name) {
                return slot;
            }
            if old.names.iter().any(|bound| bound == name) {
                saw_removed = removed[slot];
            }
        }
        session.len()
    };
    let mut deadline: Vec<usize> = input
        .iter()
        .map(|item| {
            item.names
                .iter()
                .map(|name| name_deadline(name))
                .min()
                .unwrap_or(session.len())
        })
        .collect();
    for k in (0..input.len()).rev() {
        for (j, earlier) in input.iter().enumerate().take(k) {
            if earlier
                .names
                .iter()
                .any(|name| input_idents[k].contains(name))
            {
                deadline[j] = deadline[j].min(deadline[k]);
            }
        }
    }
    let mut positions = vec![0usize; input.len()];
    let mut prev = 0usize;
    let mut conflict_prev = 0usize;
    for i in 0..input.len() {
        let want = limits[i].max(low[i]);
        // Only pull an input item before `prev` when a surviving session item after a removed
        // slot reads a name this input item rebinds (or feeds), and `low[i]` permits it.
        let pos = if prev > deadline[i] && low[i] <= deadline[i] {
            let p = if conflict_prev <= deadline[i] {
                want.max(conflict_prev)
            } else {
                want
            };
            conflict_prev = conflict_prev.max(p);
            p
        } else {
            let p = want.max(prev);
            prev = p;
            p
        };
        positions[i] = pos;
    }
    let mut placed = Vec::with_capacity(session.len() + input.len());
    for (slot, is_removed) in removed.iter().copied().enumerate() {
        for (i, &pos) in positions.iter().enumerate() {
            if pos == slot {
                placed.push(Placed::Input(i));
            }
        }
        if !is_removed {
            placed.push(Placed::Session(slot));
        }
    }
    for (i, &pos) in positions.iter().enumerate() {
        if pos >= session.len() {
            placed.push(Placed::Input(i));
        }
    }
    placed
}

/// GC83 (C): rejects an input declaration whose `Key::Value` would remain shadowed by a surviving
/// partial pattern `let` binding in `session`.
fn partial_shadow_error(session: &[Item], input: &Input) -> Option<Diagnostic> {
    let decl_values = input.declaration_value_names();
    if decl_values.is_empty() {
        return None;
    }
    let rebound: std::collections::BTreeSet<&str> = input
        .bindings
        .iter()
        .flat_map(|item| item.names.iter().map(String::as_str))
        .chain(decl_values.iter().map(String::as_str))
        .collect();
    let loaded_from = input.loaded_from.as_deref();
    for old in session {
        let is_removed = same_loaded_file(old, loaded_from)
            || (old.is_rec_group && old.names.iter().any(|name| rebound.contains(name.as_str())))
            || (!old.names.is_empty()
                && old.names.iter().all(|name| rebound.contains(name.as_str())));
        if is_removed {
            continue;
        }
        if let Some(name) = decl_values.iter().find(|name| old.names.contains(name)) {
            let at = input.anchor();
            return Some(Diagnostic::of(
                DiagnosticKind::ReplDeclarationNotAllowed,
                format!(
                    "declaration '{name}' partially shadows an existing pattern binding; rebind all names of that 'let' in one input or run :reset"
                ),
                Span::new(at, at),
            ));
        }
    }
    None
}

/// The part of an input that is evaluated once and not kept.
#[derive(Clone, Debug, PartialEq)]
enum Body {
    None,
    /// An expression and its offset in the input.
    Expression(String, usize),
    /// Top-level `let!`, `do!`, or `match!` code, moved left, and its pieces in the input.
    Action(String, Vec<(usize, usize)>),
}

#[derive(Debug)]
struct Input {
    /// `input`, or the path of `:load`.
    path: String,
    /// GC83 (D1): canonical path of the `:load` file, if this input came from `:load`.
    loaded_from: Option<std::path::PathBuf>,
    text: String,
    declarations: Vec<Item>,
    bindings: Vec<Item>,
    body: Body,
}

impl Input {
    fn is_empty(&self) -> bool {
        self.declarations.is_empty() && self.bindings.is_empty() && self.body == Body::None
    }

    fn declaration_value_names(&self) -> Vec<String> {
        self.declarations
            .iter()
            .flat_map(|item| item.keys.iter())
            .filter_map(|key| match key {
                Key::Value(name) => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    /// Where generated code and diagnostics without a position point: the start of the body,
    /// else of the first binding or declaration.
    fn anchor(&self) -> usize {
        match &self.body {
            Body::Expression(_, offset) => *offset,
            Body::Action(text, pieces) => {
                input_offset(pieces, text.len() - text.trim_start().len())
            }
            Body::None => self
                .bindings
                .first()
                .or(self.declarations.first())
                .map_or(0, |item| item.pieces[0].1),
        }
    }
}

fn line_start(text: &str, offset: usize) -> usize {
    text[..offset].rfind('\n').map_or(0, |index| index + 1)
}

/// `from` moved past whitespace and `;` (including `;` preceded by comments), but not past `to`.
fn skip_separators(text: &str, tokens: &[Token], mut from: usize, to: usize) -> usize {
    loop {
        let rest = &text[from..to];
        from += rest.len()
            - rest
                .trim_start_matches(|c: char| c.is_whitespace() || c == ';')
                .len();
        let next = tokens.get(tokens.partition_point(|token| token.span.start < from));
        if let Some(token) = next
            && token.kind == TokenKind::Semicolon
            && token.span.end <= to
        {
            from = token.span.end;
            continue;
        }
        return from;
    }
}

/// Splits a parsed input into declarations, top-level statements, and its body (D2).
fn classify(path: &str, text: String, program: &Program) -> Result<Input, Diagnostic> {
    let user = |name: &Ident| name.provenance == Provenance::User;
    let mut rejected: Vec<(Span, &str)> = Vec::new();
    if let Some(namespace) = &program.namespace {
        rejected.push((namespace.path.span, NAMESPACES));
    }
    rejected.extend(
        program
            .usings
            .iter()
            .map(|using| (using.path.span, NAMESPACES)),
    );
    rejected.extend(
        program
            .externs
            .iter()
            .map(|external| (external.name.span, EXTERNS)),
    );
    rejected.extend(
        program
            .extern_types
            .iter()
            .map(|handle| (handle.name.span, EXTERNS)),
    );
    rejected.extend(
        program
            .extern_classes
            .iter()
            .map(|class| (class.name.span, EXTERNS)),
    );
    rejected.extend(
        program
            .extern_categories
            .iter()
            .map(|category| (category.name.span, EXTERNS)),
    );
    rejected.extend(
        program
            .extern_protocols
            .iter()
            .map(|protocol| (protocol.name.span, EXTERNS)),
    );
    rejected.extend(
        program
            .extern_interfaces
            .iter()
            .map(|iface| (iface.name.span, EXTERNS)),
    );
    rejected.extend(program.tests.iter().map(|test| (test.name_span, TESTS)));
    rejected.extend(
        program
            .benches
            .iter()
            .map(|bench| (bench.name_span, BENCHES)),
    );
    rejected.extend(
        program
            .functions
            .iter()
            .filter(|function| user(&function.name) && function.name.text == "main")
            .map(|function| (function.name.span, MAIN)),
    );
    if let Some((span, message)) = rejected.into_iter().min_by_key(|(span, _)| span.start) {
        return Err(Diagnostic::of(
            DiagnosticKind::ReplDeclarationNotAllowed,
            message,
            span,
        ));
    }
    let end = program
        .entry
        .as_ref()
        .map_or(text.len(), |entry| entry.span.start);
    let tokens = crate::lexer::lex(&text, crate::syntax::Edition::LATEST).unwrap_or_default();
    let declarations = declarations(&text, &tokens, end, program);
    let (bindings, body) = match &program.entry {
        Some(entry) => statements(&text, &tokens, entry),
        None => (Vec::new(), Body::None),
    };
    Ok(Input {
        path: path.to_owned(),
        loaded_from: None,
        text,
        declarations,
        bindings,
        body,
    })
}

/// The declarations before `end`, one item per group of declarations that share a name. Each
/// top-level declaration runs from where the parser started it (`Program::declaration_starts`,
/// at any column, its doc comment and attributes included; from its line's start when only
/// spaces and comments come before it there) to where the next one starts, so no declaration
/// is left out. A signature and its separate `fn` or `let` definition, and the
/// members of a recursive `and` group, become one item.
fn declarations(text: &str, tokens: &[Token], end: usize, program: &Program) -> Vec<Item> {
    let starts: Vec<usize> = program
        .declaration_starts
        .iter()
        .copied()
        .filter(|start| *start < end)
        .map(|start| {
            // Spaces and comments before a declaration on its line stay with it.
            let line = line_start(text, start);
            let first = tokens.partition_point(|token| token.span.start < line);
            if tokens
                .get(first)
                .is_some_and(|token| token.span.start == start)
            {
                line
            } else {
                start
            }
        })
        .collect();
    let user = |name: &Ident| name.provenance == Provenance::User;
    let mut anchors: Vec<(usize, Key)> = Vec::new();
    let value = |name: &Ident| (name.span.start, Key::Value(name.text.clone()));
    let named_type = |name: &Ident| (name.span.start, Key::Type(name.text.clone()));
    anchors.extend(
        program
            .functions
            .iter()
            .map(|f| &f.name)
            .filter(|name| user(name))
            .map(value),
    );
    // A recursive group is named after its first function, which every member shares.
    anchors.extend(
        program
            .functions
            .iter()
            .filter(|f| user(&f.name))
            .filter_map(|f| Some((f.name.span.start, Key::Value(f.recursion.clone()?)))),
    );
    anchors.extend(
        program
            .constants
            .iter()
            .map(|constant| value(&constant.name)),
    );
    anchors.extend(
        program
            .active_patterns
            .iter()
            .flat_map(|pattern| &pattern.cases)
            .filter(|case| user(case))
            .map(value),
    );
    anchors.extend(
        program
            .records
            .iter()
            .map(|r| &r.name)
            .filter(|name| user(name))
            .map(named_type),
    );
    anchors.extend(
        program
            .unions
            .iter()
            .map(|u| &u.name)
            .filter(|name| user(name))
            .map(named_type),
    );
    anchors.extend(
        program
            .type_aliases
            .iter()
            .map(|alias| named_type(&alias.name)),
    );
    anchors.extend(program.classes.iter().map(|class| named_type(&class.name)));
    anchors.extend(program.instances.iter().map(|instance| {
        let strip_ws = |span: Span| -> String {
            text[span.start..span.end]
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect()
        };
        let mut all_args = Vec::with_capacity(1 + instance.extra_args.len());
        all_args.push(&instance.ty);
        all_args.extend(instance.extra_args.iter());
        let positions =
            crate::check::polymorph_dispatch_positions(&instance.class.text, all_args.len());
        let key_ty = if all_args.len() == 1
            && matches!(
                instance.class.text.as_str(),
                "Add" | "Sub" | "Mul" | "Div" | "Rem" | "Pow"
            ) {
            let first = strip_ws(instance.ty.span);
            format!("{first},{first}")
        } else if positions.is_empty() {
            strip_ws(instance.ty.span)
        } else {
            positions
                .iter()
                .filter_map(|&pos| all_args.get(pos).map(|ty| strip_ws(ty.span)))
                .collect::<Vec<_>>()
                .join(",")
        };
        (
            instance.class.span.start,
            Key::Instance(instance.class.text.clone(), key_ty),
        )
    }));
    let chunks: Vec<(usize, usize)> = starts
        .iter()
        .enumerate()
        .map(|(index, start)| (*start, starts.get(index + 1).copied().unwrap_or(end)))
        .collect();
    // Items as chunk lists with their keys; a chunk joins every item that shares a key.
    let mut groups: Vec<(Vec<usize>, Vec<Key>)> = Vec::new();
    for (index, &(start, end)) in chunks.iter().enumerate() {
        let mut keys: Vec<Key> = anchors
            .iter()
            .filter(|(at, _)| (start..end).contains(at))
            .map(|(_, key)| key.clone())
            .collect();
        keys.extend(signature_names(tokens, start, end));
        let mut target: Option<usize> = None;
        let mut group = 0;
        while group < groups.len() {
            if !groups[group].1.iter().any(|key| keys.contains(key)) {
                group += 1;
            } else if let Some(first) = target {
                let (members, more) = groups.remove(group);
                groups[first].0.extend(members);
                groups[first].1.extend(more);
            } else {
                target = Some(group);
                group += 1;
            }
        }
        match target {
            Some(first) => {
                groups[first].0.push(index);
                groups[first].1.extend(keys);
            }
            None => groups.push((vec![index], keys)),
        }
    }
    groups
        .into_iter()
        .map(|(mut members, mut keys)| {
            members.sort_unstable();
            keys.sort();
            keys.dedup();
            let mut item = Item {
                keys,
                names: Vec::new(),
                fixed_names: BTreeSet::new(),
                is_rec_group: false,
                loaded_from: None,
                text: String::new(),
                pieces: Vec::new(),
                bindings: Vec::new(),
            };
            for member in members {
                let (start, end) = chunks[member];
                if !item.text.is_empty() {
                    item.text.push('\n');
                }
                item.pieces.push((item.text.len(), start));
                item.text.push_str(text[start..end].trim_end());
            }
            item
        })
        .collect()
}

/// GC83 (D): only the first top-level `def`, `and`, `fn`, or `let` outside brackets starts the
/// declaration header; local `and` inside a function body does not name the declaration.
fn signature_names(tokens: &[Token], start: usize, end: usize) -> Vec<Key> {
    let mut depth = 0usize;
    let chunk: Vec<_> = tokens
        .iter()
        .filter(|token| (start..end).contains(&token.span.start))
        .collect();
    for (index, token) in chunk.iter().enumerate() {
        match token.kind {
            TokenKind::LeftParen
            | TokenKind::LeftBracket
            | TokenKind::LeftBrace
            | TokenKind::LeftList => depth += 1,
            TokenKind::RightParen
            | TokenKind::RightBracket
            | TokenKind::RightBrace
            | TokenKind::RightList => depth = depth.saturating_sub(1),
            TokenKind::Def | TokenKind::And if depth == 0 => {
                let mut next = index + 1;
                if chunk
                    .get(next)
                    .is_some_and(|token| token.kind == TokenKind::Rec)
                {
                    next += 1;
                }
                if let Some(TokenKind::Ident(name)) = chunk.get(next).map(|token| &token.kind) {
                    return vec![Key::Value(name.clone())];
                }
                return Vec::new();
            }
            TokenKind::Fn | TokenKind::Let if depth == 0 => return Vec::new(),
            _ => {}
        }
    }
    Vec::new()
}

fn active_pattern_payload<'p>(
    name: &Ident,
    patterns: &'p [crate::syntax::Pattern],
    active_patterns: &ActivePatterns,
) -> Option<Option<&'p crate::syntax::Pattern>> {
    let &(arity, bool_partial) = active_patterns.get(&name.text)?;
    let payload = (arity > 0 && !bool_partial && patterns.len() == arity)
        .then(|| patterns.last())
        .flatten();
    Some(payload)
}

/// GC83 (B): collects guaranteed variable binders into `fixed` (including `as` and `TypeTest`
/// binders and array-rest binders) and unqualified `PatternKind::Binding` names into `candidates`
/// so resolved nullary union cases and active-pattern recognizers can be dropped after checking.
fn pattern_all_names(
    pattern: &crate::syntax::Pattern,
    active_patterns: &ActivePatterns,
    fixed: &mut Vec<String>,
    candidates: &mut Vec<String>,
) {
    use crate::syntax::PatternKind::*;
    match &pattern.kind {
        Wildcard | Argument(_, None) | Literal(_) => {}
        Argument(_, Some(alternative)) => {
            pattern_all_names(alternative, active_patterns, fixed, candidates);
        }
        TypeTest(_, binder, _) => {
            if let Some(name) = binder
                && name.text != "_"
                && !name.text.contains(['.', ':'])
            {
                fixed.push(name.text.clone());
            }
        }
        Binding(name) => {
            if !name.text.contains(['.', ':']) {
                candidates.push(name.text.clone());
            }
        }
        Apply(name, patterns) => {
            if let Some(payload) = active_pattern_payload(name, patterns, active_patterns) {
                if let Some(payload) = payload {
                    pattern_all_names(payload, active_patterns, fixed, candidates);
                }
            } else {
                for item in patterns {
                    pattern_all_names(item, active_patterns, fixed, candidates);
                }
            }
        }
        Tuple(patterns) | Array(patterns) | List(patterns) => {
            for item in patterns {
                pattern_all_names(item, active_patterns, fixed, candidates);
            }
        }
        ArrayRest(rest_pat) => {
            for item in &rest_pat.prefix {
                pattern_all_names(item, active_patterns, fixed, candidates);
            }
            if let Some(rest) = &rest_pat.rest
                && rest.text != "_"
                && !rest.text.contains(['.', ':'])
            {
                fixed.push(rest.text.clone());
            }
            for item in &rest_pat.suffix {
                pattern_all_names(item, active_patterns, fixed, candidates);
            }
        }
        Record(_, fields) => {
            for field in fields {
                pattern_all_names(&field.pattern, active_patterns, fixed, candidates);
            }
        }
        Cons(left, right) | And(left, right) => {
            pattern_all_names(left, active_patterns, fixed, candidates);
            pattern_all_names(right, active_patterns, fixed, candidates);
        }
        Or(left, _) => pattern_all_names(left, active_patterns, fixed, candidates),
        As(inner, name) => {
            pattern_all_names(inner, active_patterns, fixed, candidates);
            if !name.text.contains(['.', ':']) {
                fixed.push(name.text.clone());
            }
        }
        Annotated(inner, _) => pattern_all_names(inner, active_patterns, fixed, candidates),
    }
}

fn pattern_bound_idents(
    pattern: &crate::syntax::Pattern,
    active_patterns: &ActivePatterns,
    out: &mut Vec<Ident>,
) {
    use crate::syntax::PatternKind::*;
    match &pattern.kind {
        Wildcard | Argument(_, None) | Literal(_) => {}
        Argument(_, Some(alternative)) => {
            pattern_bound_idents(alternative, active_patterns, out);
        }
        Binding(name) => {
            if !name.text.as_bytes()[0].is_ascii_uppercase() && !name.text.contains(['.', ':']) {
                out.push(name.clone());
            }
        }
        Apply(name, patterns) => {
            if let Some(payload) = active_pattern_payload(name, patterns, active_patterns) {
                if let Some(payload) = payload {
                    pattern_bound_idents(payload, active_patterns, out);
                }
            } else {
                for item in patterns {
                    pattern_bound_idents(item, active_patterns, out);
                }
            }
        }
        Tuple(patterns) | Array(patterns) | List(patterns) => {
            for item in patterns {
                pattern_bound_idents(item, active_patterns, out);
            }
        }
        ArrayRest(rest_pat) => {
            for item in &rest_pat.prefix {
                pattern_bound_idents(item, active_patterns, out);
            }
            if let Some(rest) = &rest_pat.rest
                && rest.text != "_"
                && !rest.text.contains(['.', ':'])
            {
                out.push(rest.clone());
            }
            for item in &rest_pat.suffix {
                pattern_bound_idents(item, active_patterns, out);
            }
        }
        Record(_, fields) => {
            for field in fields {
                pattern_bound_idents(&field.pattern, active_patterns, out);
            }
        }
        Cons(left, right) | And(left, right) => {
            pattern_bound_idents(left, active_patterns, out);
            pattern_bound_idents(right, active_patterns, out);
        }
        Or(left, _) => pattern_bound_idents(left, active_patterns, out),
        As(inner, name) => {
            pattern_bound_idents(inner, active_patterns, out);
            if !name.text.contains(['.', ':']) {
                out.push(name.clone());
            }
        }
        Annotated(inner, _) => pattern_bound_idents(inner, active_patterns, out),
        TypeTest(_, binder, _) => {
            if let Some(name) = binder
                && name.text != "_"
                && !name.text.contains(['.', ':'])
            {
                out.push(name.clone());
            }
        }
    }
}

fn binding_all_names(
    binding: &crate::syntax::Binding,
    active_patterns: &ActivePatterns,
) -> (Vec<String>, Vec<String>) {
    let mut fixed = Vec::new();
    let mut candidates = Vec::new();
    if let Some((pattern, _)) = binding.pattern.as_deref() {
        pattern_all_names(pattern, active_patterns, &mut fixed, &mut candidates);
    } else if binding.name.provenance == Provenance::User && binding.name.text != "_" {
        fixed.push(binding.name.text.clone());
    }
    (fixed, candidates)
}

fn refine_binding_items(items: &[Item], active_patterns: &ActivePatterns) -> Vec<Item> {
    if active_patterns.is_empty() {
        return items.to_vec();
    }
    items
        .iter()
        .map(|item| {
            if item.is_rec_group {
                return item.clone();
            }
            let Ok(parsed) = crate::parser::parse(&item.text) else {
                return item.clone();
            };
            let Some(Expr {
                kind: ExprKind::Block { bindings, .. },
                ..
            }) = &parsed.entry
            else {
                return item.clone();
            };
            let [binding] = bindings.as_slice() else {
                return item.clone();
            };
            let Some((pattern, _)) = binding.pattern.as_deref() else {
                return item.clone();
            };
            let mut bound = Vec::new();
            pattern_bound_idents(pattern, active_patterns, &mut bound);
            let (fixed_names, candidates) = binding_all_names(binding, active_patterns);
            let mut all_names = fixed_names.clone();
            for name in candidates {
                if !all_names.contains(&name) {
                    all_names.push(name);
                }
            }
            let mut refined = item.clone();
            refined.keys = bound
                .iter()
                .map(|ident| Key::Binding(ident.text.clone()))
                .collect();
            refined.names = all_names;
            refined.fixed_names = fixed_names.into_iter().collect();
            refined.bindings = bound
                .into_iter()
                .map(|ident| (ident.text, ident.span.start))
                .collect();
            refined
        })
        .collect()
}

/// The entry code's top-level statements (named `let`s and `;`-ended statements, kept in the
/// session) and its body, which is evaluated once.
fn statements(text: &str, tokens: &[Token], entry: &Expr) -> (Vec<Item>, Body) {
    let ExprKind::Block { bindings, result } = &entry.kind else {
        return match entry.kind {
            ExprKind::Computation(..) | ExprKind::ComputationBoundary(_) => {
                (Vec::new(), action(text, entry.span.start))
            }
            _ => (
                Vec::new(),
                Body::Expression(
                    text[entry.span.start..].trim_end().to_owned(),
                    entry.span.start,
                ),
            ),
        };
    };
    let mut items: Vec<Item> = Vec::new();
    let mut boundary = entry.span.start;
    for binding in bindings {
        let mut end = binding
            .else_branch
            .as_ref()
            .map_or(binding.value.span.end, |let_else| let_else.body.span.end);
        // A statement that ended with `;` keeps it: without it, a statement that another one
        // follows must be `unit` (the parser's layout rule), so `1 + 1;` would no longer check.
        if binding.name.provenance == Provenance::Generated
            && binding.pattern.is_none()
            && binding.annotation.is_none()
            && let Some(next) = tokens.get(tokens.partition_point(|token| token.span.start < end))
            && next.kind == TokenKind::Semicolon
        {
            end = next.span.end;
        }
        let start = skip_separators(text, tokens, boundary, end);
        let mut bound = Vec::new();
        binding.bound_names(&mut bound);
        let empty_active = ActivePatterns::new();
        let (fixed_names, candidates) = binding_all_names(binding, &empty_active);
        let mut all_names = fixed_names.clone();
        for name in candidates {
            if !all_names.contains(&name) {
                all_names.push(name);
            }
        }
        let fixed_set: BTreeSet<String> = fixed_names.into_iter().collect();
        // An `and` member is part of the item of its `let rec`: the functions of a group are
        // defined, and replaced, together (B09). Every member keeps its own name and offset, so
        // that each one shows its type.
        if binding.recursion == Recursion::And
            && let Some(group) = items.last_mut()
        {
            let group_start = group.pieces[0].1;
            group.text = text[group_start..end].to_owned();
            group.is_rec_group = true;
            for name in all_names {
                if !group.names.contains(&name) {
                    group.names.push(name);
                }
            }
            group.fixed_names.extend(fixed_set);
            for ident in bound {
                group.keys.push(Key::Binding(ident.text.clone()));
                group
                    .bindings
                    .push((ident.text, ident.span.start - group_start));
            }
            boundary = end;
            continue;
        }
        items.push(Item {
            keys: bound
                .iter()
                .map(|ident| Key::Binding(ident.text.clone()))
                .collect(),
            names: all_names,
            fixed_names: fixed_set,
            is_rec_group: binding.recursion != Recursion::None,
            loaded_from: None,
            text: text[start..end].to_owned(),
            pieces: vec![(0, start)],
            bindings: bound
                .into_iter()
                .map(|ident| (ident.text, ident.span.start - start))
                .collect(),
        });
        boundary = end;
    }
    let start = skip_separators(text, tokens, boundary, text.len());
    let body = match result.kind {
        ExprKind::Unit if result.span.start == result.span.end => Body::None,
        ExprKind::Computation(..) | ExprKind::ComputationBoundary(_) => action(text, start),
        _ => Body::Expression(text[start..].trim_end().to_owned(), start),
    };
    (items, body)
}

/// The action from `start` to the end of the input. Its lines move left together until the
/// least indented starts at column 0 (the first line counts from `start`): after the
/// session's statements, a top-level `let!` or `do!` must start at column 0 to begin the
/// computation, as the first statement of the input could start anywhere.
fn action(text: &str, start: usize) -> Body {
    let indent = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let mut lines = Vec::new();
    let mut offset = start;
    for line in text[start..].trim_end().split('\n') {
        lines.push((offset, line));
        offset += line.len() + 1;
    }
    let column = start - line_start(text, start);
    let common = lines
        .iter()
        .skip(1)
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(_, line)| indent(line))
        .fold(column, usize::min);
    let mut action = " ".repeat(column - common);
    let mut pieces = vec![(0, start - action.len())];
    action.push_str(lines[0].1);
    for &(offset, line) in &lines[1..] {
        action.push('\n');
        let removed = indent(line).min(common);
        pieces.push((action.len(), offset + removed));
        action.push_str(&line[removed..]);
    }
    Body::Action(action, pieces)
}

/// What a part of a generated `Main.tz` maps back to.
#[derive(Clone, Debug, PartialEq)]
enum Origin {
    /// A session item at this offset of `:list`.
    Session(usize),
    /// An input item, through its pieces.
    Input(Vec<(usize, usize)>),
    /// Input text copied whole from this offset: the expression or the action.
    Body(usize),
    /// Generated text, shown at the input's anchor.
    Wrapper,
    /// The `Display.display (ref it)` line of the shown value.
    Display,
}

#[derive(Clone, Debug)]
struct Segment {
    start: usize,
    end: usize,
    origin: Origin,
}

/// How a generated `Main.tz` ends.
#[derive(Clone, Copy)]
enum Tail<'a> {
    None,
    /// `let it = (E)`, which types the expression.
    Check(&'a str, usize),
    /// `let it = (E)` and `Display.display (ref it)`, which also prints its value (D3).
    Show(&'a str, usize),
    Action(&'a str, &'a [(usize, usize)]),
}

/// A generated `Main.tz`: the merged declarations, then the merged statements, then the tail.
#[derive(Debug, Default)]
struct Generated {
    text: String,
    segments: Vec<Segment>,
    /// The offset of `it` in `let it = (`.
    it: Option<usize>,
    /// The input's named `let`s with the offsets of their names, in the input's order.
    bindings: Vec<(String, usize)>,
    /// See [`Input::anchor`].
    anchor: usize,
}

impl Generated {
    fn push(&mut self, origin: Origin, text: &str) {
        let start = self.text.len();
        self.text.push_str(text);
        self.segments.push(Segment {
            start,
            end: self.text.len(),
            origin,
        });
    }

    /// The path, text, and offset where a diagnostic at `span` is shown (D9).
    fn locate<'a>(
        &self,
        span: Span,
        project: &'a Project,
        input: &'a Input,
        listing: &'a str,
    ) -> (&'a str, &'a str, usize) {
        let at_input = |offset| (input.path.as_str(), input.text.as_str(), offset);
        let Some(source) = span.source else {
            return at_input(self.anchor);
        };
        if source != project.root {
            let file = &project.sources[source];
            return (
                file.relative_path.to_str().unwrap_or_default(),
                &file.text,
                span.start,
            );
        }
        let Some(segment) = self
            .segments
            .iter()
            .find(|segment| span.start < segment.end)
            .or(self.segments.last())
        else {
            return at_input(self.anchor);
        };
        let inside = span.start.saturating_sub(segment.start);
        match &segment.origin {
            Origin::Session(offset) => ("session", listing, offset + inside),
            Origin::Input(pieces) => at_input(input_offset(pieces, inside)),
            Origin::Body(offset) => at_input(offset + inside),
            Origin::Wrapper | Origin::Display => at_input(self.anchor),
        }
    }

    fn in_display(&self, span: Span, project: &Project) -> bool {
        span.source == Some(project.root)
            && self.segments.iter().any(|segment| {
                segment.origin == Origin::Display
                    && (segment.start..segment.end).contains(&span.start)
            })
    }
}

/// The program for `input` after the session's items, with D4's merge, ending with `tail`.
fn generate(session: &Session, input: &Input, tail: Tail<'_>) -> Generated {
    let offsets = session.offsets();
    let (declaration_offsets, binding_offsets) = offsets.split_at(session.declarations.len());
    let mut generated = Generated {
        anchor: input.anchor(),
        ..Generated::default()
    };
    let mut names = Vec::new();
    let decl_values = input.declaration_value_names();
    let loaded_from = input.loaded_from.as_deref();
    let decl_placed = merge_declarations(&session.declarations, &input.declarations, loaded_from);
    let active_patterns =
        merged_active_patterns(&session.declarations, &input.declarations, loaded_from);
    let refined_input = refine_binding_items(&input.bindings, &active_patterns);
    let bind_placed = merge_statements(
        &session.bindings,
        &refined_input,
        &decl_values,
        loaded_from,
        &active_patterns,
    );
    for (items, offsets, inputs, merged) in [
        (
            &session.declarations,
            declaration_offsets,
            &input.declarations,
            decl_placed,
        ),
        (
            &session.bindings,
            binding_offsets,
            &refined_input,
            bind_placed,
        ),
    ] {
        for placed in merged {
            let (text, origin) = match placed {
                Placed::Session(index) => (&items[index].text, Origin::Session(offsets[index])),
                Placed::Input(index) => {
                    let item = &inputs[index];
                    for (name, at) in &item.bindings {
                        names.push((index, name.clone(), generated.text.len() + at));
                    }
                    (&item.text, Origin::Input(item.pieces.clone()))
                }
            };
            generated.push(origin, &format!("{text}\n"));
        }
    }
    names.sort_by_key(|(index, ..)| *index);
    generated.bindings = names
        .into_iter()
        .map(|(_, name, offset)| (name, offset))
        .collect();
    match tail {
        Tail::None => {}
        Tail::Check(expression, offset) | Tail::Show(expression, offset) => {
            generated.it = Some(generated.text.len() + "let ".len());
            generated.push(Origin::Wrapper, "let it = (\n");
            generated.push(Origin::Body(offset), expression);
            generated.push(Origin::Wrapper, "\n)\n");
            if let Tail::Show(..) = tail {
                generated.push(Origin::Display, "Display.display (ref it)\n");
            }
        }
        Tail::Action(action, pieces) => {
            generated.push(Origin::Input(pieces.to_vec()), action);
            generated.push(Origin::Wrapper, "\n");
        }
    }
    generated
}

/// The path of the generated `Main.tz`. It names no file: the program reads no other source,
/// and a trap that the program reports itself names this path.
fn main_path() -> PathBuf {
    Path::new("<repl>").join("Main.tz")
}

/// Checks `text` as the whole program, with the semantic index when `index`.
fn analyze(
    text: &str,
    index: bool,
) -> (
    Project,
    Result<(CheckedModule, Option<SemanticIndex>), DiagnosticSet>,
) {
    let project = Project::single_main(main_path(), text.to_owned());
    let mut semantic = index.then(SemanticIndex::default);
    let result = {
        let inputs: Vec<_> = project
            .sources
            .iter()
            .map(|source| crate::SourceInput {
                path: source
                    .relative_path
                    .to_str()
                    .expect("REPL and std paths are UTF-8"),
                text: &source.text,
                origin: source.origin,
                namespace: &source.namespace,
                edition: source.edition,
                package: source.package.as_ref(),
                scope: None,
                target: project.target,
                orphan_as_dependency: false,
            })
            .collect();
        crate::analyze_inputs_indexed_all(&inputs, semantic.as_mut())
    };
    (project, result.map(|module| (module, semantic)))
}

/// The type in the semantic entry `name: T` of the name at `offset` of the generated program.
fn type_at(index: &SemanticIndex, offset: usize, name: &str) -> Option<String> {
    let prefix = format!("{name}: ");
    index
        .entries
        .iter()
        .find(|entry| {
            entry.span.source == Some(0)
                && entry.span.start == offset
                && entry.detail.starts_with(&prefix)
        })
        .map(|entry| entry.detail[prefix.len()..].to_owned())
}

struct Repl {
    options: ReplOptions,
    session: Session,
    /// Build messages already shown, such as a disabled cache, so that each shows once.
    messages: BTreeSet<String>,
}

type Checked = (Project, CheckedModule, Option<SemanticIndex>);

impl Repl {
    /// Runs a command line; returns whether it was `:quit`.
    fn command(
        &mut self,
        line: &str,
        output: &mut impl Write,
        errors: &mut impl Write,
    ) -> io::Result<bool> {
        let start = line.len() - line.trim_start().len();
        let name_end = line[start..]
            .find(char::is_whitespace)
            .map_or(line.len(), |end| start + end);
        let name = &line[start + 1..name_end];
        let rest = &line[name_end..];
        let offset = name_end + (rest.len() - rest.trim_start().len());
        let argument = rest.trim();
        match name {
            "quit" | "list" | "reset" if !argument.is_empty() => {
                command_error(errors, line, DiagnosticKind::ReplCommandUsage, NO_ARGUMENTS)?
            }
            "quit" => return Ok(true),
            "list" => output.write_all(self.session.listing().as_bytes())?,
            "reset" => self.session = Session::default(),
            "type" if argument.is_empty() => command_error(
                errors,
                line,
                DiagnosticKind::ReplCommandUsage,
                ":type requires an expression",
            )?,
            "type" => self.type_of(line, offset, output, errors)?,
            "load"
                if Path::new(argument)
                    .extension()
                    .is_none_or(|extension| extension != "tz") =>
            {
                command_error(
                    errors,
                    line,
                    DiagnosticKind::ReplCommandUsage,
                    ":load requires one .tz file path",
                )?
            }
            "load" => {
                let target = Path::new(argument);
                match driver::read_source(target) {
                    Ok(text) => {
                        let canonical = std::fs::canonicalize(target).ok();
                        self.source_with_origin(
                            argument,
                            text.replace("\r\n", "\n"),
                            canonical,
                            output,
                            errors,
                        )?;
                    }
                    Err(error) => render(errors, [(&error, "input", line)])?,
                }
            }
            _ => command_error(
                errors,
                line,
                DiagnosticKind::ReplUnknownCommand,
                &format!("unknown command ':{name}'; {COMMANDS}"),
            )?,
        }
        Ok(false)
    }

    /// `:type E`: prints the type of the expression at `offset` of `line` without running it.
    fn type_of(
        &mut self,
        line: &str,
        offset: usize,
        output: &mut impl Write,
        errors: &mut impl Write,
    ) -> io::Result<()> {
        let expression = line[offset..].trim_end();
        let parsed = crate::parser::parse(expression).and_then(|program| {
            classify("input", expression.to_owned(), &program)
                .ok()
                .filter(|input| {
                    input.declarations.is_empty()
                        && input.bindings.is_empty()
                        && matches!(input.body, Body::Expression(..))
                })
                .ok_or_else(|| {
                    Diagnostic::of(
                        DiagnosticKind::ReplCommandUsage,
                        ":type requires an expression",
                        Span::default(),
                    )
                })
        });
        if let Err(mut error) = parsed {
            error.span = Span::new(error.span.start + offset, error.span.end + offset);
            if error.code == "E2000" {
                error.span = Span::default();
            }
            return render(errors, [(&error, "input", line)]);
        }
        let input = Input {
            path: "input".to_owned(),
            loaded_from: None,
            text: line.to_owned(),
            declarations: Vec::new(),
            bindings: Vec::new(),
            body: Body::Expression(expression.to_owned(), offset),
        };
        let check = generate(&self.session, &input, Tail::Check(expression, offset));
        let Some((_, _, Some(index))) = self.check(&check, &input, errors, true)? else {
            return Ok(());
        };
        writeln!(output, "{}", it_type(&index, &check))
    }

    /// Evaluates one source input (D2–D5). A failure reports its diagnostics and leaves the
    /// session as it was.
    fn source(
        &mut self,
        path: &str,
        text: String,
        output: &mut impl Write,
        errors: &mut impl Write,
    ) -> io::Result<()> {
        self.source_with_origin(path, text, None, output, errors)
    }

    fn source_with_origin(
        &mut self,
        path: &str,
        text: String,
        loaded_from: Option<std::path::PathBuf>,
        output: &mut impl Write,
        errors: &mut impl Write,
    ) -> io::Result<()> {
        // The session's text is joined from pieces, so a byte order mark cannot stay in it.
        let text = match text.strip_prefix('\u{feff}') {
            Some(rest) => rest.to_owned(),
            None => text,
        };
        let program = match crate::parser::parse(&text) {
            Ok(program) => program,
            Err(error) => return render(errors, [(&error, path, text.as_str())]),
        };
        let mut input = match classify(path, text.clone(), &program) {
            Ok(input) => input,
            Err(error) => return render(errors, [(&error, path, text.as_str())]),
        };
        input.loaded_from = loaded_from;
        if input.is_empty() && input.loaded_from.is_none() {
            return Ok(());
        }
        let merged_decls: Vec<Item> = merge_declarations(
            &self.session.declarations,
            &input.declarations,
            input.loaded_from.as_deref(),
        )
        .into_iter()
        .map(|placed| match placed {
            Placed::Session(index) => self.session.declarations[index].clone(),
            Placed::Input(index) => input.declarations[index].clone(),
        })
        .collect();
        let mut pre_non_binders = self.session.std_non_binders.clone();
        declared_non_binders(&merged_decls, &mut pre_non_binders);
        let original_names: Vec<Vec<String>> = input
            .bindings
            .iter()
            .map(|item| item.names.clone())
            .collect();
        for item in &mut input.bindings {
            item.names
                .retain(|name| item.fixed_names.contains(name) || !pre_non_binders.contains(name));
        }
        if let Some(error) = partial_shadow_error(&self.session.bindings, &input) {
            return render(errors, [(&error, path, text.as_str())]);
        }
        let mut non_binders = BTreeSet::new();
        let mut std_non_binders = BTreeSet::new();
        let accepted = match input.body.clone() {
            Body::None => self.statements(
                &input,
                &merged_decls,
                output,
                errors,
                &mut non_binders,
                &mut std_non_binders,
            )?,
            Body::Expression(expression, offset) => self.expression(
                &input,
                &merged_decls,
                &expression,
                offset,
                output,
                errors,
                &mut non_binders,
                &mut std_non_binders,
            )?,
            Body::Action(action, pieces) => {
                let generated = generate(&self.session, &input, Tail::Action(&action, &pieces));
                match self.check(&generated, &input, errors, false)? {
                    Some(checked) => {
                        collect_non_binders(
                            &checked.1,
                            &merged_decls,
                            &mut non_binders,
                            &mut std_non_binders,
                        );
                        match self.evaluate(&checked, &generated, &input, errors)? {
                            Some(stdout) => {
                                output.write_all(&stdout)?;
                                true
                            }
                            None => false,
                        }
                    }
                    None => false,
                }
            }
        };
        if accepted {
            for (item, orig) in input.bindings.iter_mut().zip(original_names) {
                item.names = orig;
                item.names
                    .retain(|name| item.fixed_names.contains(name) || !non_binders.contains(name));
            }
            self.session.std_non_binders = std_non_binders;
            self.session = self.session.merged(&input);
        }
        Ok(())
    }

    /// Declarations and statements without an expression: statements run once now, so that a
    /// trap rejects them, and each new `let` shows its type.
    fn statements(
        &mut self,
        input: &Input,
        merged_decls: &[Item],
        output: &mut impl Write,
        errors: &mut impl Write,
        non_binders: &mut BTreeSet<String>,
        std_non_binders: &mut BTreeSet<String>,
    ) -> io::Result<bool> {
        let generated = generate(&self.session, input, Tail::None);
        let index = !generated.bindings.is_empty();
        let Some(checked) = self.check(&generated, input, errors, index)? else {
            return Ok(false);
        };
        if !input.bindings.is_empty()
            && self
                .evaluate(&checked, &generated, input, errors)?
                .is_none()
        {
            return Ok(false);
        }
        collect_non_binders(&checked.1, merged_decls, non_binders, std_non_binders);
        if let Some(index) = &checked.2 {
            for (name, offset) in &generated.bindings {
                let ty = type_at(index, *offset, name).unwrap_or_else(|| "?".to_owned());
                writeln!(output, "{name}: {ty}")?;
            }
        }
        Ok(true)
    }

    /// An expression: `it: T = value`, `it: T` without a `Display` instance, or nothing for
    /// `unit` (D3). The program that also shows the value is checked first: for most
    /// expressions it is the only analysis, and the plain `let it = (E)` is checked only when
    /// it fails (Phase 3). The outcome is the same as checking the plain program first.
    #[allow(clippy::too_many_arguments)]
    fn expression(
        &mut self,
        input: &Input,
        merged_decls: &[Item],
        expression: &str,
        offset: usize,
        output: &mut impl Write,
        errors: &mut impl Write,
        non_binders: &mut BTreeSet<String>,
        std_non_binders: &mut BTreeSet<String>,
    ) -> io::Result<bool> {
        let show = generate(&self.session, input, Tail::Show(expression, offset));
        if show.text.len() > MAX_SOURCE_BYTES {
            // Reports the limit like any other program.
            self.check(&show, input, errors, false)?;
            return Ok(false);
        }
        let (project, shown) = analyze(&show.text, true);
        let failed = match shown {
            Ok((module, index)) => {
                let ty = it_type(index.as_ref().expect("checked with an index"), &show);
                let Some(stdout) =
                    self.evaluate(&(project, module.clone(), None), &show, input, errors)?
                else {
                    return Ok(false);
                };
                collect_non_binders(&module, merged_decls, non_binders, std_non_binders);
                if ty != "unit" {
                    let value = String::from_utf8_lossy(&stdout);
                    let value = value.strip_suffix('\n').unwrap_or(&value);
                    writeln!(output, "it: {ty} = {value}")?;
                }
                return Ok(true);
            }
            Err(set) => set,
        };
        let check = generate(&self.session, input, Tail::Check(expression, offset));
        let Some(checked) = self.check(&check, input, errors, true)? else {
            return Ok(false);
        };
        let ty = it_type(checked.2.as_ref().expect("checked with an index"), &check);
        let hidden = failed
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
            .all(|diagnostic| {
                diagnostic.code == "E1005" && show.in_display(diagnostic.span, &project)
            });
        if ty != "unit" && !hidden {
            self.report(errors, &failed, &show, &project, input)?;
            return Ok(false);
        }
        if self.evaluate(&checked, &check, input, errors)?.is_none() {
            return Ok(false);
        }
        collect_non_binders(&checked.1, merged_decls, non_binders, std_non_binders);
        if ty != "unit" {
            writeln!(output, "it: {ty}")?;
        }
        Ok(true)
    }

    /// Checks a generated program; on failure reports the errors at the input or the session.
    fn check(
        &self,
        generated: &Generated,
        input: &Input,
        errors: &mut impl Write,
        index: bool,
    ) -> io::Result<Option<Checked>> {
        if generated.text.len() > MAX_SOURCE_BYTES {
            let error = Diagnostic::of(
                DiagnosticKind::SourceTooLarge,
                format!(
                    "source exceeds the {MAX_SOURCE_BYTES}-byte limit; split the program or use :reset"
                ),
                Span::new(generated.anchor, generated.anchor),
            );
            render(errors, [(&error, input.path.as_str(), input.text.as_str())])?;
            return Ok(None);
        }
        let (project, result) = analyze(&generated.text, index);
        match result {
            Ok((module, index)) => Ok(Some((project, module, index))),
            Err(set) => {
                self.report(errors, &set, generated, &project, input)?;
                Ok(None)
            }
        }
    }

    /// Builds and runs a checked program like `tsuzuri run`; returns its stdout, or `None`
    /// after reporting a failure.
    fn evaluate(
        &mut self,
        (project, module, _): &Checked,
        generated: &Generated,
        input: &Input,
        errors: &mut impl Write,
    ) -> io::Result<Option<Vec<u8>>> {
        match driver::run_captured(module, project, self.options.build, self.options.timeout) {
            Ok((messages, stdout)) => {
                for message in messages {
                    let message = message.trim().to_owned();
                    if self.messages.insert(message.clone()) {
                        writeln!(errors, "{message}")?;
                    }
                }
                Ok(Some(stdout))
            }
            Err(error) => {
                let set = DiagnosticSet::from_diagnostics([error], 0);
                self.report(errors, &set, generated, project, input)?;
                Ok(None)
            }
        }
    }

    fn report(
        &self,
        errors: &mut impl Write,
        set: &DiagnosticSet,
        generated: &Generated,
        project: &Project,
        input: &Input,
    ) -> io::Result<()> {
        let listing = self.session.listing();
        let located: Vec<_> = set
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
            .map(|diagnostic| {
                let (path, text, offset) =
                    generated.locate(diagnostic.span, project, input, &listing);
                let mut located = diagnostic.clone();
                located.span = Span::new(offset, offset);
                // The other locations are in the generated program, not in the input (G22 D8).
                located.related.clear();
                located.fixes.clear();
                // B10: the frames name the session's functions; their lines are the generated program's.
                if let Some(trap) = &mut located.trap {
                    for frame in &mut trap.frames {
                        frame.path = None;
                        frame.line = None;
                        frame.column = None;
                    }
                }
                (located, path, text)
            })
            .collect();
        render(
            errors,
            located
                .iter()
                .map(|(diagnostic, path, text)| (diagnostic, *path, *text)),
        )?;
        if let Some(note) = set.omission_note() {
            writeln!(errors, "\nerror: {note}")?;
        }
        Ok(())
    }
}

/// The type of `it` in a checked `let it = (E)` program.
fn it_type(index: &SemanticIndex, generated: &Generated) -> String {
    generated
        .it
        .and_then(|offset| type_at(index, offset, "it"))
        .unwrap_or_else(|| "?".to_owned())
}

fn declared_non_binders(decls: &[Item], out: &mut BTreeSet<String>) {
    for decl in decls {
        if let Ok(parsed) = crate::parser::parse(&decl.text) {
            for union in &parsed.unions {
                for case in &union.cases {
                    if case.payload.is_none() {
                        out.insert(case.name.text.clone());
                    }
                }
            }
            for pattern in &parsed.active_patterns {
                for case in &pattern.cases {
                    out.insert(case.text.clone());
                }
            }
        }
    }
}

fn collect_non_binders(
    module: &CheckedModule,
    merged_decls: &[Item],
    out: &mut BTreeSet<String>,
    std_out: &mut BTreeSet<String>,
) {
    out.clear();
    std_out.clear();
    for union in &module.unions {
        for (case_name, payload) in &union.cases {
            if payload.is_none() {
                out.insert(case_name.clone());
                if union.origin == crate::check::ModuleOrigin::Std {
                    std_out.insert(case_name.clone());
                }
            }
        }
    }
    declared_non_binders(merged_decls, out);
}

type ActivePatterns = BTreeMap<String, (usize, bool)>;

fn is_bool_type(
    ty: &crate::syntax::TypeExpr,
    aliases: &BTreeMap<String, crate::syntax::TypeExpr>,
) -> bool {
    let mut current = ty;
    for _ in 0..16 {
        let crate::syntax::TypeExprKind::Named(name) = &current.kind else {
            return false;
        };
        if name == "bool" {
            return true;
        }
        let Some(next) = aliases.get(name) else {
            return false;
        };
        current = next;
    }
    false
}

fn declared_active_patterns(decls: &[Item]) -> ActivePatterns {
    let mut aliases = BTreeMap::new();
    let mut parsed_decls = Vec::with_capacity(decls.len());
    for decl in decls {
        if let Ok(parsed) = crate::parser::parse(&decl.text) {
            for alias in &parsed.type_aliases {
                aliases.insert(alias.name.text.clone(), alias.target.clone());
            }
            parsed_decls.push(parsed);
        }
    }
    let mut out = ActivePatterns::new();
    for parsed in &parsed_decls {
        for union in &parsed.unions {
            for case in &union.cases {
                out.remove(&case.name.text);
            }
        }
        for pattern in &parsed.active_patterns {
            if let Some(function) = parsed
                .functions
                .iter()
                .find(|function| function.name.text == pattern.function)
            {
                let arity = function.parameters.len();
                let bool_partial = pattern.partial && is_bool_type(&function.result, &aliases);
                for case in &pattern.cases {
                    out.insert(case.text.clone(), (arity, bool_partial));
                }
            }
        }
    }
    out
}

fn merged_active_patterns(
    session: &[Item],
    input: &[Item],
    loaded_from: Option<&Path>,
) -> ActivePatterns {
    let merged: Vec<Item> = merge_declarations(session, input, loaded_from)
        .into_iter()
        .map(|placed| match placed {
            Placed::Session(index) => session[index].clone(),
            Placed::Input(index) => input[index].clone(),
        })
        .collect();
    declared_active_patterns(&merged)
}

fn free_value_refs(text: &str, active_patterns: &ActivePatterns) -> BTreeSet<String> {
    fn add_pattern_names(
        pattern: &crate::syntax::Pattern,
        active_patterns: &ActivePatterns,
        bound: &mut BTreeSet<String>,
    ) {
        let mut fixed = Vec::new();
        let mut candidates = Vec::new();
        pattern_all_names(pattern, active_patterns, &mut fixed, &mut candidates);
        for name in fixed.into_iter().chain(candidates) {
            if name != "_" {
                bound.insert(name);
            }
        }
    }
    fn add_binding_names(
        binding: &crate::syntax::Binding,
        active_patterns: &ActivePatterns,
        bound: &mut BTreeSet<String>,
    ) {
        let (fixed, candidates) = binding_all_names(binding, active_patterns);
        for name in fixed.into_iter().chain(candidates) {
            if name != "_" {
                bound.insert(name);
            }
        }
    }
    fn collect_pattern_exprs(
        pattern: &crate::syntax::Pattern,
        active_patterns: &ActivePatterns,
        bound: &BTreeSet<String>,
        out: &mut BTreeSet<String>,
    ) {
        use crate::syntax::PatternKind::*;
        match &pattern.kind {
            Literal(expr) | Argument(expr, _) => collect_expr(expr, active_patterns, bound, out),
            Apply(name, patterns) => {
                if let Some(payload) = active_pattern_payload(name, patterns, active_patterns) {
                    let expr_count = if payload.is_some() {
                        patterns.len() - 1
                    } else {
                        patterns.len()
                    };
                    for arg in &patterns[..expr_count] {
                        match &arg.kind {
                            Argument(expr, _) | Literal(expr) => {
                                collect_expr(expr, active_patterns, bound, out);
                            }
                            Binding(ident) => {
                                if !ident.text.contains(['.', ':']) && !bound.contains(&ident.text)
                                {
                                    out.insert(ident.text.clone());
                                }
                            }
                            _ => collect_pattern_exprs(arg, active_patterns, bound, out),
                        }
                    }
                    if let Some(payload) = payload {
                        collect_pattern_exprs(payload, active_patterns, bound, out);
                    }
                } else {
                    for item in patterns {
                        collect_pattern_exprs(item, active_patterns, bound, out);
                    }
                }
            }
            Tuple(patterns) | Array(patterns) | List(patterns) => {
                for item in patterns {
                    collect_pattern_exprs(item, active_patterns, bound, out);
                }
            }
            ArrayRest(rest_pat) => {
                for item in &rest_pat.prefix {
                    collect_pattern_exprs(item, active_patterns, bound, out);
                }
                for item in &rest_pat.suffix {
                    collect_pattern_exprs(item, active_patterns, bound, out);
                }
            }
            Record(_, fields) => {
                for field in fields {
                    collect_pattern_exprs(&field.pattern, active_patterns, bound, out);
                }
            }
            Cons(left, right) | And(left, right) | Or(left, right) => {
                collect_pattern_exprs(left, active_patterns, bound, out);
                collect_pattern_exprs(right, active_patterns, bound, out);
            }
            As(inner, _) | Annotated(inner, _) => {
                collect_pattern_exprs(inner, active_patterns, bound, out);
            }
            Wildcard | Binding(_) | TypeTest(..) => {}
        }
    }
    fn collect_range(
        range: &crate::syntax::RangeKey,
        active_patterns: &ActivePatterns,
        bound: &BTreeSet<String>,
        out: &mut BTreeSet<String>,
    ) {
        for expr in [
            range.start.as_deref(),
            range.end.as_deref(),
            range.step.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            collect_expr(expr, active_patterns, bound, out);
        }
    }
    fn collect_block(
        block: &crate::syntax::ComputationBlock,
        active_patterns: &ActivePatterns,
        bound: &BTreeSet<String>,
        out: &mut BTreeSet<String>,
    ) {
        use crate::syntax::ComputationStatementKind::*;
        let mut inner = bound.clone();
        for stmt in &block.statements {
            match &stmt.kind {
                Let(binding, _) => {
                    collect_expr(&binding.value, active_patterns, &inner, out);
                    if let Some((pattern, _)) = binding.pattern.as_deref() {
                        collect_pattern_exprs(pattern, active_patterns, &inner, out);
                    }
                    if let Some(let_else) = &binding.else_branch {
                        collect_expr(&let_else.body, active_patterns, &inner, out);
                    }
                    add_binding_names(binding, active_patterns, &mut inner);
                }
                LetAnd(bindings) => {
                    for binding in bindings {
                        collect_expr(&binding.value, active_patterns, &inner, out);
                        if let Some((pattern, _)) = binding.pattern.as_deref() {
                            collect_pattern_exprs(pattern, active_patterns, &inner, out);
                        }
                        if let Some(let_else) = &binding.else_branch {
                            collect_expr(&let_else.body, active_patterns, &inner, out);
                        }
                    }
                    for binding in bindings {
                        add_binding_names(binding, active_patterns, &mut inner);
                    }
                }
                Match(value, arms) => {
                    collect_expr(value, active_patterns, &inner, out);
                    for arm in arms {
                        collect_pattern_exprs(&arm.pattern, active_patterns, &inner, out);
                        let mut arm_bound = inner.clone();
                        add_pattern_names(&arm.pattern, active_patterns, &mut arm_bound);
                        if let Some(guard) = &arm.guard {
                            collect_expr(guard, active_patterns, &arm_bound, out);
                        }
                        collect_block(&arm.body, active_patterns, &arm_bound, out);
                    }
                }
                Do(expr) | Operation(_, expr) | Expression(expr) => {
                    collect_expr(expr, active_patterns, &inner, out);
                }
                If(cond, then_b, else_b) => {
                    collect_expr(cond, active_patterns, &inner, out);
                    collect_block(then_b, active_patterns, &inner, out);
                    if let Some(else_b) = else_b {
                        collect_block(else_b, active_patterns, &inner, out);
                    }
                }
                IfLet(il) => {
                    collect_expr(&il.value, active_patterns, &inner, out);
                    collect_pattern_exprs(&il.pattern, active_patterns, &inner, out);
                    let mut then_bound = inner.clone();
                    add_pattern_names(&il.pattern, active_patterns, &mut then_bound);
                    if let Some(guard) = &il.guard {
                        collect_expr(guard, active_patterns, &then_bound, out);
                    }
                    collect_block(&il.then_branch, active_patterns, &then_bound, out);
                    if let Some(else_b) = &il.else_branch {
                        collect_block(else_b, active_patterns, &inner, out);
                    }
                }
                For(pat, source, body) => {
                    collect_expr(source, active_patterns, &inner, out);
                    collect_pattern_exprs(pat, active_patterns, &inner, out);
                    let mut body_bound = inner.clone();
                    add_pattern_names(pat, active_patterns, &mut body_bound);
                    collect_block(body, active_patterns, &body_bound, out);
                }
                While(cond, body) => {
                    collect_expr(cond, active_patterns, &inner, out);
                    collect_block(body, active_patterns, &inner, out);
                }
                WhileLet(wl) => {
                    collect_expr(&wl.value, active_patterns, &inner, out);
                    collect_pattern_exprs(&wl.pattern, active_patterns, &inner, out);
                    let mut body_bound = inner.clone();
                    add_pattern_names(&wl.pattern, active_patterns, &mut body_bound);
                    if let Some(guard) = &wl.guard {
                        collect_expr(guard, active_patterns, &body_bound, out);
                    }
                    collect_block(&wl.body, active_patterns, &body_bound, out);
                }
            }
        }
    }
    fn collect_expr(
        expr: &Expr,
        active_patterns: &ActivePatterns,
        bound: &BTreeSet<String>,
        out: &mut BTreeSet<String>,
    ) {
        use ExprKind::*;
        match &expr.kind {
            Integer(..)
            | WideInteger(_)
            | BigInt(_)
            | Float(..)
            | String(_)
            | ByteString(_)
            | Char(_)
            | Utf8Char(_)
            | Bool(_)
            | Unit
            | Break
            | Continue
            | Hole(_)
            | TypeFunction(..)
            | DynDispatch { .. } => {}
            Return(value) => {
                if let Some(value) = value {
                    collect_expr(value, active_patterns, bound, out);
                }
            }
            Name(ident) | QualifiedFunction(ident) => {
                if !ident.text.contains(['.', ':']) && !bound.contains(&ident.text) {
                    out.insert(ident.text.clone());
                }
            }
            TypeApply(inner, _)
            | Unary(_, inner)
            | Routine(inner)
            | ComputationBoundary(inner)
            | Checked(inner)
            | NewLiteral(inner)
            | Field(inner, _)
            | OptionalField(inner, _)
            | FromEnd(inner)
            | Borrow(inner, _, _)
            | Dereference(inner, _)
            | Cast(inner, _) => collect_expr(inner, active_patterns, bound, out),
            Binary(_, lhs, rhs)
            | Index(lhs, rhs)
            | OptionalIndex(lhs, rhs)
            | PostfixAt(lhs, rhs)
            | OptionalPostfixAt(lhs, rhs)
            | Assign(lhs, rhs)
            | CompoundAssign {
                target: lhs,
                value: rhs,
                ..
            }
            | NewArray(_, lhs, rhs)
            | NewList(_, lhs, rhs) => {
                collect_expr(lhs, active_patterns, bound, out);
                collect_expr(rhs, active_patterns, bound, out);
            }
            Call(callee, args) => {
                collect_expr(callee, active_patterns, bound, out);
                for arg in args {
                    collect_expr(arg, active_patterns, bound, out);
                }
            }
            Lambda(params, body) => {
                let mut inner = bound.clone();
                for (name, _) in params {
                    if name.text != "_" {
                        inner.insert(name.text.clone());
                    }
                }
                collect_expr(body, active_patterns, &inner, out);
            }
            Select(arms) => {
                for arm in arms {
                    let mut arm_bound = bound.clone();
                    match &arm.head {
                        crate::syntax::SelectHead::Recv { name, channel } => {
                            collect_expr(channel, active_patterns, bound, out);
                            if name.text != "_" {
                                arm_bound.insert(name.text.clone());
                            }
                        }
                        crate::syntax::SelectHead::Send { value, channel } => {
                            collect_expr(value, active_patterns, bound, out);
                            collect_expr(channel, active_patterns, bound, out);
                        }
                        _ => {}
                    }
                    if let Some(guard) = &arm.guard {
                        collect_expr(guard, active_patterns, &arm_bound, out);
                    }
                    collect_expr(&arm.body, active_patterns, &arm_bound, out);
                }
            }
            Computation(_, block) => collect_block(block, active_patterns, bound, out),
            If {
                condition,
                then_branch,
                else_branch,
            } => {
                collect_expr(condition, active_patterns, bound, out);
                collect_expr(then_branch, active_patterns, bound, out);
                collect_expr(else_branch, active_patterns, bound, out);
            }
            IfLet(il) => {
                collect_expr(&il.value, active_patterns, bound, out);
                collect_pattern_exprs(&il.pattern, active_patterns, bound, out);
                let mut then_bound = bound.clone();
                add_pattern_names(&il.pattern, active_patterns, &mut then_bound);
                if let Some(guard) = &il.guard {
                    collect_expr(guard, active_patterns, &then_bound, out);
                }
                collect_expr(&il.then_branch, active_patterns, &then_bound, out);
                collect_expr(&il.else_branch, active_patterns, bound, out);
            }
            While { condition, body } => {
                collect_expr(condition, active_patterns, bound, out);
                collect_expr(body, active_patterns, bound, out);
            }
            WhileLet(wl) => {
                collect_expr(&wl.value, active_patterns, bound, out);
                collect_pattern_exprs(&wl.pattern, active_patterns, bound, out);
                let mut body_bound = bound.clone();
                add_pattern_names(&wl.pattern, active_patterns, &mut body_bound);
                if let Some(guard) = &wl.guard {
                    collect_expr(guard, active_patterns, &body_bound, out);
                }
                collect_expr(&wl.body, active_patterns, &body_bound, out);
            }
            For {
                pattern,
                source,
                body,
            } => {
                collect_expr(source, active_patterns, bound, out);
                collect_pattern_exprs(pattern, active_patterns, bound, out);
                let mut body_bound = bound.clone();
                add_pattern_names(pattern, active_patterns, &mut body_bound);
                collect_expr(body, active_patterns, &body_bound, out);
            }
            Range {
                start,
                step,
                finish,
                ..
            } => {
                collect_expr(start, active_patterns, bound, out);
                if let Some(step) = step {
                    collect_expr(step, active_patterns, bound, out);
                }
                collect_expr(finish, active_patterns, bound, out);
            }
            Match { value, arms, .. } => {
                collect_expr(value, active_patterns, bound, out);
                for arm in arms {
                    collect_pattern_exprs(&arm.pattern, active_patterns, bound, out);
                    let mut arm_bound = bound.clone();
                    add_pattern_names(&arm.pattern, active_patterns, &mut arm_bound);
                    if let Some(guard) = &arm.guard {
                        collect_expr(guard, active_patterns, &arm_bound, out);
                    }
                    collect_expr(&arm.body, active_patterns, &arm_bound, out);
                }
            }
            Try(t) => {
                collect_expr(&t.body, active_patterns, bound, out);
                for arm in &t.arms {
                    collect_pattern_exprs(&arm.pattern, active_patterns, bound, out);
                    let mut arm_bound = bound.clone();
                    add_pattern_names(&arm.pattern, active_patterns, &mut arm_bound);
                    if let Some(guard) = &arm.guard {
                        collect_expr(guard, active_patterns, &arm_bound, out);
                    }
                    collect_expr(&arm.body, active_patterns, &arm_bound, out);
                }
                if let Some(finally) = &t.finally {
                    collect_expr(finally, active_patterns, bound, out);
                }
            }
            Block { bindings, result } => {
                let mut inner = bound.clone();
                let mut i = 0;
                while i < bindings.len() {
                    if bindings[i].recursion == Recursion::Rec {
                        let start = i;
                        i += 1;
                        while i < bindings.len() && bindings[i].recursion == Recursion::And {
                            i += 1;
                        }
                        for binding in &bindings[start..i] {
                            add_binding_names(binding, active_patterns, &mut inner);
                        }
                        for binding in &bindings[start..i] {
                            collect_expr(&binding.value, active_patterns, &inner, out);
                            if let Some((pattern, _)) = binding.pattern.as_deref() {
                                collect_pattern_exprs(pattern, active_patterns, &inner, out);
                            }
                            if let Some(let_else) = &binding.else_branch {
                                collect_expr(&let_else.body, active_patterns, &inner, out);
                            }
                        }
                    } else {
                        let binding = &bindings[i];
                        collect_expr(&binding.value, active_patterns, &inner, out);
                        if let Some((pattern, _)) = binding.pattern.as_deref() {
                            collect_pattern_exprs(pattern, active_patterns, &inner, out);
                        }
                        if let Some(let_else) = &binding.else_branch {
                            collect_expr(&let_else.body, active_patterns, &inner, out);
                        }
                        add_binding_names(binding, active_patterns, &mut inner);
                        i += 1;
                    }
                }
                collect_expr(result, active_patterns, &inner, out);
            }
            Record { fields, .. } => {
                for field in fields {
                    collect_expr(&field.value, active_patterns, bound, out);
                }
            }
            RecordUpdate { base, fields } => {
                collect_expr(base, active_patterns, bound, out);
                for field in fields {
                    collect_expr(&field.value, active_patterns, bound, out);
                }
            }
            Array(items) | List(items) | Tuple(items) => {
                for item in items {
                    collect_expr(item, active_patterns, bound, out);
                }
            }
            OptionalPipe(lhs, rhs) => {
                collect_expr(lhs, active_patterns, bound, out);
                let mut rhs_bound = bound.clone();
                rhs_bound.insert("$".to_owned());
                collect_expr(rhs, active_patterns, &rhs_bound, out);
            }
            ArenaCyclic(ac) => {
                collect_expr(&ac.arena, active_patterns, bound, out);
                let mut inner = bound.clone();
                for (name, _, value) in &ac.bindings {
                    collect_expr(value, active_patterns, &inner, out);
                    if name.text != "_" {
                        inner.insert(name.text.clone());
                    }
                }
                if let Some(result) = &ac.result {
                    collect_expr(result, active_patterns, &inner, out);
                }
            }
            Slice { value, range, .. } => {
                collect_expr(value, active_patterns, bound, out);
                collect_range(range, active_patterns, bound, out);
            }
            MultiIndex { value, keys, .. } => {
                collect_expr(value, active_patterns, bound, out);
                for key in keys.iter() {
                    match key {
                        crate::syntax::IndexComponent::Expr(e) => {
                            collect_expr(e, active_patterns, bound, out);
                        }
                        crate::syntax::IndexComponent::Range(r) => {
                            collect_range(r, active_patterns, bound, out);
                        }
                        crate::syntax::IndexComponent::Whole(_) => {}
                    }
                }
            }
            Interpolated(interp) => {
                for hole in &interp.holes {
                    collect_expr(&hole.value, active_patterns, bound, out);
                }
            }
        }
    }
    let mut out = BTreeSet::new();
    if let Ok(program) = crate::parser::parse(text)
        && let Some(entry) = &program.entry
    {
        collect_expr(entry, active_patterns, &BTreeSet::new(), &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn classify_text(text: &str) -> Input {
        let program = crate::parser::parse(text).expect("the input parses");
        classify("input", text.to_owned(), &program).expect("the input is accepted")
    }

    fn texts(items: &[Item]) -> Vec<&str> {
        items.iter().map(|item| item.text.as_str()).collect()
    }

    /// Runs the loop over `input`; these inputs never reach Clang.
    fn session(input: &str) -> (String, String) {
        let (mut output, mut errors) = (Vec::new(), Vec::new());
        run(
            ReplOptions::default(),
            Cursor::new(input),
            &mut output,
            &mut errors,
            false,
        )
        .unwrap();
        (
            String::from_utf8(output).unwrap(),
            String::from_utf8(errors).unwrap(),
        )
    }

    #[test]
    fn continues_incomplete_input() {
        let mut reader = Reader {
            input: Cursor::new(
                "let word = (\n    match 3 with\n    | 3 -> \"three\"\r\n    | _ -> \"other\"\n)\n\n\n  \nsquare base\n:list\nlet x = (\n:quit\n",
            ),
        };
        assert_eq!(
            reader.read(None).unwrap(),
            Some(Entered::Source(
                "let word = (\n    match 3 with\n    | 3 -> \"three\"\n    | _ -> \"other\"\n)"
                    .into()
            ))
        );
        assert_eq!(
            reader.read(None).unwrap(),
            Some(Entered::Source("square base".into()))
        );
        assert_eq!(
            reader.read(None).unwrap(),
            Some(Entered::Command(":list".into()))
        );
        // A continued input takes a line that starts with ':' as source.
        assert_eq!(
            reader.read(None).unwrap(),
            Some(Entered::Source("let x = (\n:quit".into()))
        );
        assert_eq!(reader.read(None).unwrap(), None);
    }

    #[test]
    fn reports_errors_before_the_end() {
        let mut reader = Reader {
            input: Cursor::new("let = 3\n1 + 1\n"),
        };
        assert_eq!(
            reader.read(None).unwrap(),
            Some(Entered::Source("let = 3".into()))
        );
        let (output, errors) = session("let = 3\n");
        assert_eq!(output, "");
        assert!(
            errors.starts_with("input:1:5: error[E0002]: expected an identifier"),
            "{errors}"
        );
        let mut long = Reader {
            input: Cursor::new(format!("\"{}\"\n1\n", "a".repeat(MAX_SOURCE_BYTES))),
        };
        assert!(
            matches!(long.read(None).unwrap(), Some(Entered::Rejected(error)) if error.code == "E0003")
        );
        assert_eq!(long.read(None).unwrap(), Some(Entered::Source("1".into())));
    }

    #[test]
    fn splits_declarations_bindings_and_expression() {
        let input =
            classify_text("def square :: i64 -> i64 = \\x -> x * x\nlet base = 6\nsquare base");
        assert_eq!(
            texts(&input.declarations),
            ["def square :: i64 -> i64 = \\x -> x * x"]
        );
        assert_eq!(input.declarations[0].keys, [Key::Value("square".into())]);
        assert_eq!(texts(&input.bindings), ["let base = 6"]);
        assert_eq!(input.bindings[0].keys, [Key::Binding("base".into())]);
        assert_eq!(input.bindings[0].bindings, [("base".to_owned(), 4)]);
        assert_eq!(input.body, Body::Expression("square base".into(), 52));
    }

    #[test]
    fn keeps_bindings_without_expression() {
        // A `;`-ended statement keeps its `;` (see `keeps_the_semicolon_of_statements`).
        let input = classify_text("let a = 1; let b = a;  c = c + 1;");
        assert_eq!(
            texts(&input.bindings),
            ["let a = 1", "let b = a", "c = c + 1;"]
        );
        assert_eq!(input.bindings[2].keys, []);
        assert!(input.bindings[2].bindings.is_empty());
        assert_eq!(input.body, Body::None);
        let commented = classify_text("let x = 1 // note\n");
        assert_eq!(texts(&commented.bindings), ["let x = 1"]);
        assert_eq!(commented.body, Body::None);
        assert!(classify_text("// only a comment").is_empty());
    }

    #[test]
    fn classifies_bang_statements_as_actions() {
        let action = classify_text("do! IO.puts \"hello\"");
        assert_eq!(
            action.body,
            Body::Action("do! IO.puts \"hello\"".into(), vec![(0, 0)])
        );
        // `let` and `do!` together are one computation that the session does not keep.
        let mixed = classify_text("let base = 6\ndo! IO.puts (str base)");
        assert!(mixed.bindings.is_empty());
        assert!(matches!(mixed.body, Body::Action(..)));
        let value = classify_text("IO.puts \"y\"");
        assert_eq!(value.body, Body::Expression("IO.puts \"y\"".into(), 0));
    }

    #[test]
    fn keys_instances_by_class_and_type() {
        let input = classify_text(
            "record Point { x: i64, y: i64 }\ninstance Display<Point> {\n    fn display p = \"p\"\n}\ninstance Display< Maybe<Point> > {\n    fn display p = \"m\"\n}\n",
        );
        let keys: Vec<_> = input
            .declarations
            .iter()
            .map(|item| item.keys.clone())
            .collect();
        assert_eq!(
            keys,
            [
                vec![Key::Type("Point".into())],
                vec![Key::Instance("Display".into(), "Point".into())],
                vec![Key::Instance("Display".into(), "Maybe<Point>".into())],
            ]
        );
    }

    #[test]
    fn rejects_extern_test_main_and_namespaces() {
        for (text, message) in [
            ("extern def drop_log :: i64 -> unit", EXTERNS),
            ("extern type Handle", EXTERNS),
            ("extern type copy Handle", EXTERNS),
            ("test \"adds numbers\" = assert (1 + 2 == 3)", TESTS),
            ("def main :: unit -> i32 = \\() -> 1", MAIN),
            ("namespace Sample::Shapes\nlet x = 1", NAMESPACES),
            ("using Sample::Shapes\nlet x = 1", NAMESPACES),
        ] {
            let program = crate::parser::parse(text).expect(text);
            let error = classify("input", text.to_owned(), &program).expect_err(text);
            assert_eq!(
                (error.code, error.message.as_str()),
                ("E2000", message),
                "{text}"
            );
        }
        let (output, errors) = session("def main :: unit -> i32 = \\() -> 1\n");
        assert_eq!(output, "");
        assert!(
            errors.starts_with(&format!("input:1:5: error[E2000]: {MAIN}")),
            "{errors}"
        );
    }

    #[test]
    fn groups_signatures_recursive_groups_and_doc_comments() {
        let input = classify_text(
            "/// Doubles.\n@cpu [\"avx2\"]\ndef double :: i64 -> i64 = \\x -> x + x\ndef f :: i64 -> i64\ndef rec even :: i64 -> bool = \\n -> if n == 0 then true else odd (n - 1)\nand odd :: i64 -> bool = \\n -> if n == 0 then false else even (n - 1)\nfn f x = double x\ndef a :: i64 = 1; def b :: i64 = 2\n",
        );
        assert_eq!(
            texts(&input.declarations),
            [
                "/// Doubles.\n@cpu [\"avx2\"]\ndef double :: i64 -> i64 = \\x -> x + x",
                "def f :: i64 -> i64\nfn f x = double x",
                "def rec even :: i64 -> bool = \\n -> if n == 0 then true else odd (n - 1)\nand odd :: i64 -> bool = \\n -> if n == 0 then false else even (n - 1)",
                "def a :: i64 = 1;",
                "def b :: i64 = 2",
            ]
        );
        let keys: Vec<_> = input
            .declarations
            .iter()
            .map(|item| item.keys.clone())
            .collect();
        assert_eq!(keys[1], [Key::Value("f".into())]);
        assert_eq!(
            keys[2],
            [Key::Value("even".into()), Key::Value("odd".into())]
        );
        assert_eq!(keys[3], [Key::Value("a".into())]);
        assert_eq!(keys[4], [Key::Value("b".into())]);
        // A file's `#!` line is not part of its first declaration.
        let script = classify_text("#!/usr/bin/env tsuzuri script\ndef one :: i32 = 1\n");
        assert_eq!(texts(&script.declarations), ["def one :: i32 = 1"]);
        // The definition of `f` maps back to its own line.
        assert_eq!(
            input_offset(&input.declarations[1].pieces, 20),
            input.text.find("fn f").unwrap()
        );
    }

    #[test]
    fn keeps_a_let_rec_group_of_statements_as_one_item() {
        // The `and` members belong to the item of the `let rec`: they are defined, and replaced,
        // together, as the members of a `def rec` group are.
        let group = classify_text(
            "let rec even = \\n -> if n == 0 then true else odd (n - 1)\nand odd = \\n -> if n == 0 then false else even (n - 1)\n",
        );
        assert_eq!(
            texts(&group.bindings),
            [
                "let rec even = \\n -> if n == 0 then true else odd (n - 1)\nand odd = \\n -> if n == 0 then false else even (n - 1)"
            ]
        );
        assert_eq!(
            group.bindings[0].keys,
            [Key::Binding("even".into()), Key::Binding("odd".into())]
        );
        // Each function keeps its own name and offset, so each one shows its type.
        let text = &group.bindings[0].text;
        assert_eq!(
            group.bindings[0].bindings,
            [
                ("even".to_owned(), text.find("even").unwrap()),
                ("odd".to_owned(), text.find("odd =").unwrap()),
            ]
        );
        let current = Session::default().merged(&group);
        let next = classify_text("even 4");
        let show = generate(&current, &next, Tail::Show("even 4", 0));
        assert!(analyze(&show.text, false).1.is_ok(), "{}", show.text);
        let declared = generate(&Session::default(), &group, Tail::None);
        assert_eq!(
            declared
                .bindings
                .iter()
                .map(|(name, offset)| (
                    name.as_str(),
                    &declared.text[*offset..*offset + name.len()]
                ))
                .collect::<Vec<_>>(),
            [("even", "even"), ("odd", "odd")]
        );
        // Redefining one name replaces the group, so the other name is gone with it.
        let again = classify_text("let rec odd = \\n -> n == 1\n");
        let replaced = current.merged(&again);
        assert_eq!(replaced.listing(), "let rec odd = \\n -> n == 1\n");
        // A local group inside a function is part of that function, not of the session.
        let function = classify_text(
            "def parity :: i64 -> bool = \\n ->\n    let rec even = \\m -> if m == 0 then true else odd (m - 1)\n    and odd = \\m -> if m == 0 then false else even (m - 1)\n    even n\n",
        );
        assert_eq!(function.declarations.len(), 1);
        assert!(function.bindings.is_empty());
    }

    #[test]
    fn keeps_the_semicolon_of_statements() {
        // Without its `;`, a statement that another follows must be `unit`, so the session
        // `1 + 1` would reject every later input with E1003 (`tsuzuri run` of `1 + 1\n2 + 3` does).
        let alone = classify_text("1 + 1;");
        assert_eq!(texts(&alone.bindings), ["1 + 1;"]);
        assert_eq!(alone.body, Body::None);
        let current = Session::default().merged(&alone);
        assert_eq!(current.listing(), "1 + 1;\n");
        let next = classify_text("2 + 3");
        let show = generate(&current, &next, Tail::Show("2 + 3", 0));
        assert!(analyze(&show.text, false).1.is_ok(), "{}", show.text);
        let mixed = classify_text("1 + 1 ; let z = 2");
        assert_eq!(texts(&mixed.bindings), ["1 + 1 ;", "let z = 2"]);
        let generated = generate(&current, &mixed, Tail::None);
        assert!(
            analyze(&generated.text, false).1.is_ok(),
            "{}",
            generated.text
        );
        // A statement on its own line, which must be `unit`, stays as it was written.
        let lines = classify_text("let mut c = 1\nc = c + 1\nlet d = c");
        assert_eq!(
            texts(&lines.bindings),
            ["let mut c = 1", "c = c + 1", "let d = c"]
        );
        // `let _` discards its value like a statement, so it replaces nothing.
        assert_eq!(classify_text("let _ = 1").bindings[0].keys, []);
    }

    #[test]
    fn splits_declarations_where_the_parser_starts_them() {
        for (text, expected) in [
            (
                "  def f :: i32 -> i32 = \\x -> x + 1",
                &["  def f :: i32 -> i32 = \\x -> x + 1"][..],
            ),
            (
                "/* c */ def g :: i32 -> i32 = \\x -> x\n/* d */ def h :: i32 = 1",
                &[
                    "/* c */ def g :: i32 -> i32 = \\x -> x",
                    "/* d */ def h :: i32 = 1",
                ],
            ),
            (
                "@literal def A :: i32 = 5\ndef f :: i32 -> i32 = \\x -> x + A",
                &[
                    "@literal def A :: i32 = 5",
                    "def f :: i32 -> i32 = \\x -> x + A",
                ],
            ),
            (
                "@cpu [\"avx2\"] def h :: i64 -> i64 = \\x -> x\ndef k :: i64 = 1",
                &[
                    "@cpu [\"avx2\"] def h :: i64 -> i64 = \\x -> x",
                    "def k :: i64 = 1",
                ],
            ),
            (
                "  def f :: i32 -> i32 = \\x ->\n      let y = x + 1\n      y\n  def g :: i32 = 2",
                &[
                    "  def f :: i32 -> i32 = \\x ->\n      let y = x + 1\n      y",
                    "  def g :: i32 = 2",
                ],
            ),
        ] {
            assert_eq!(texts(&classify_text(text).declarations), expected, "{text}");
        }
        // Redefining `f` leaves the constant that came before it on its own line.
        let current = Session::default()
            .merged(&classify_text(
                "@literal def A :: i32 = 5\ndef f :: i32 -> i32 = \\x -> x + A",
            ))
            .merged(&classify_text("def f :: i32 -> i32 = \\x -> x + A + 1"));
        assert_eq!(
            texts(&current.declarations),
            [
                "@literal def A :: i32 = 5",
                "def f :: i32 -> i32 = \\x -> x + A + 1"
            ]
        );
        let show = generate(&current, &classify_text("f 1"), Tail::Show("f 1", 0));
        assert!(analyze(&show.text, false).1.is_ok(), "{}", show.text);
        // An indented declaration is kept, not dropped: it checks and `:list` shows it.
        let (output, errors) = session("  def f :: i32 -> i32 = \\x -> x + 1\n:list\n:type f 1\n");
        assert_eq!(
            output, "  def f :: i32 -> i32 = \\x -> x + 1\ni32\n",
            "{errors}"
        );
    }

    #[test]
    fn moves_indented_actions_to_column_zero() {
        let single = classify_text("   do! IO.puts \"a\"");
        assert_eq!(
            single.body,
            Body::Action("do! IO.puts \"a\"".into(), vec![(0, 3)])
        );
        let text = "  do! IO.puts \"a\"\n  do! IO.puts \"b\"";
        let lines = classify_text(text);
        assert_eq!(
            lines.body,
            Body::Action(
                "do! IO.puts \"a\"\ndo! IO.puts \"b\"".into(),
                vec![(0, 2), (16, 20)]
            )
        );
        // After the session's statements, the moved action still begins the computation.
        let current = Session::default().merged(&classify_text("let base = 6"));
        let input = classify_text("   do! IO.puts (str base)");
        let Body::Action(action, pieces) = &input.body else {
            panic!("{:?}", input.body)
        };
        let generated = generate(&current, &input, Tail::Action(action, pieces));
        assert!(
            analyze(&generated.text, false).1.is_ok(),
            "{}",
            generated.text
        );
        // Positions in the moved lines map back to the input.
        let wrong = classify_text("   do! IO.puts missing_name");
        let Body::Action(action, pieces) = &wrong.body else {
            panic!("{:?}", wrong.body)
        };
        let generated = generate(&current, &wrong, Tail::Action(action, pieces));
        let (project, result) = analyze(&generated.text, false);
        let errors = result.expect_err("the name is unknown").diagnostics;
        let (path, text, offset) = generated.locate(errors[0].span, &project, &wrong, "");
        let in_program = generated.text[errors[0].span.start..].lines().next();
        assert_eq!((path, Some(&text[offset..])), ("input", in_program));
        assert_eq!(offset, "   do! ".len());
    }

    #[test]
    fn replaces_in_place_and_keeps_input_shadowing() {
        let mut current = Session::default();
        for text in [
            "let a = 2\nlet b = a * 10",
            "let a = 5",
            "let c = 1; let c = c + 1",
        ] {
            current = current.merged(&classify_text(text));
        }
        assert_eq!(
            texts(&current.bindings),
            ["let a = 5", "let b = a * 10", "let c = 1", "let c = c + 1"]
        );
        // An input item replaces the first item that shares a key and removes the others.
        current = current.merged(&classify_text("let c = 7"));
        assert_eq!(
            texts(&current.bindings),
            ["let a = 5", "let b = a * 10", "let c = 7"]
        );
        let mut groups = Session::default();
        for text in [
            "def rec even :: i64 -> bool = \\n -> if n == 0 then true else odd (n - 1)\nand odd :: i64 -> bool = \\n -> if n == 0 then false else even (n - 1)",
            "def odd :: i64 -> bool = \\n -> n % 2 == 1",
        ] {
            groups = groups.merged(&classify_text(text));
        }
        assert_eq!(
            texts(&groups.declarations),
            ["def odd :: i64 -> bool = \\n -> n % 2 == 1"]
        );
    }

    #[test]
    fn generates_declarations_before_bindings() {
        let current = Session::default().merged(&classify_text("let base = 6"));
        let input = classify_text("def square :: i64 -> i64 = \\x -> x * x");
        let generated = generate(&current, &input, Tail::None);
        assert_eq!(
            generated.text,
            "def square :: i64 -> i64 = \\x -> x * x\nlet base = 6\n"
        );
        let show = generate(&current, &classify_text("base"), Tail::Show("base", 0));
        assert_eq!(
            show.text,
            "let base = 6\nlet it = (\nbase\n)\nDisplay.display (ref it)\n"
        );
        assert_eq!(&show.text[show.it.unwrap()..][..2], "it");
        // The generated program checks; `tsuzuri run` would see the same Main.tz.
        assert!(analyze(&show.text, false).1.is_ok());
    }

    #[test]
    fn maps_spans_to_input_and_session() {
        let current = Session::default()
            .merged(&classify_text("def square :: i64 -> i64 = \\x -> x * x"))
            .merged(&classify_text(
                "def quad :: i64 -> i64 = \\x -> square (square x)",
            ));
        let listing = current.listing();
        let input = classify_text("def square :: bool -> bool = \\x -> x");
        let generated = generate(&current, &input, Tail::None);
        let (project, result) = analyze(&generated.text, false);
        let errors = result.expect_err("quad no longer checks").diagnostics;
        let (path, text, offset) = generated.locate(errors[0].span, &project, &input, &listing);
        assert_eq!(path, "session");
        assert_eq!(crate::diagnostic::location(text, offset).0, 2);
        let (output, errors) = session(
            "def square :: i64 -> i64 = \\x -> x * x\ndef quad :: i64 -> i64 = \\x -> square (square x)\ndef square :: bool -> bool = \\x -> x\n:list\n  1 + true\n",
        );
        assert_eq!(
            output,
            "def square :: i64 -> i64 = \\x -> x * x\ndef quad :: i64 -> i64 = \\x -> square (square x)\n"
        );
        assert!(errors.starts_with("session:2:"), "{errors}");
        assert!(errors.contains("\ninput:1:"), "{errors}");
        // Generated text points at the start of the expression.
        let input = classify_text("1 + 1");
        let show = generate(&Session::default(), &input, Tail::Show("1 + 1", 0));
        let display = Span::new(show.text.find("Display").unwrap(), 0).in_source(0);
        let project = Project::single_main(main_path(), show.text.clone());
        assert_eq!(
            show.locate(display, &project, &input, ""),
            ("input", "1 + 1", 0)
        );
        assert!(show.in_display(display, &project));
    }

    #[test]
    fn single_main_project_reads_no_other_source() {
        let project = Project::single_main(main_path(), "let x = Json.Null\n0".into());
        assert_eq!(project.input(), main_path());
        assert_eq!(project.root, 0);
        let user: Vec<_> = project
            .sources
            .iter()
            .filter(|source| source.origin == crate::check::ModuleOrigin::User)
            .map(|source| source.name.as_str())
            .collect();
        assert_eq!(user, ["Main"]);
        // The opt-in std modules come only when the program names them, as for `tsuzuri run`.
        assert!(project.sources.iter().any(|source| source.name == "Json"));
        let plain = Project::single_main(main_path(), "0".into());
        assert!(!plain.sources.iter().any(|source| source.name == "Json"));
    }

    #[test]
    fn reads_types_from_the_semantic_index() {
        let declaration = "def square :: i64 -> i64 = \\x -> x * x";
        let current =
            Session::default().merged(&classify_text(&format!("{declaration}\nlet base = 6")));
        for (expression, expected) in [
            ("square base", "i64"),
            ("square", "i64 -> i64"),
            ("\"hi\"", "string"),
            ("IO.puts \"y\"", "IO<unit>"),
            ("1 + 1", "i32"),
            (
                "(\n    match base with\n    | 6 -> \"six\"\n    | _ -> \"other\"\n)",
                "string",
            ),
        ] {
            let input = classify_text(expression);
            let check = generate(&current, &input, Tail::Check(expression, 0));
            let (_, result) = analyze(&check.text, true);
            let (_, index) = result.unwrap_or_else(|errors| panic!("{expression}: {errors:?}"));
            assert_eq!(it_type(&index.unwrap(), &check), expected, "{expression}");
        }
        let (output, errors) = session(&format!(
            "{declaration}\n:type square 2\n:type 1 + true\n:type let y = 1\n"
        ));
        assert_eq!(output, "i64\n");
        assert!(errors.starts_with("input:1:"), "{errors}");
        assert!(
            errors.contains("error[E2000]: :type requires an expression"),
            "{errors}"
        );
        // The shown program alone types a displayable expression; without a Display instance it
        // fails only at its display line, which sends the REPL to the plain program.
        let show = generate(
            &current,
            &classify_text("square base"),
            Tail::Show("square base", 0),
        );
        let (_, result) = analyze(&show.text, true);
        assert_eq!(it_type(&result.unwrap().1.unwrap(), &show), "i64");
        let show = generate(&current, &classify_text("square"), Tail::Show("square", 0));
        let (project, result) = analyze(&show.text, true);
        let errors = result.unwrap_err().diagnostics;
        assert!(errors.iter().any(|error| error.severity == Severity::Error));
        assert!(
            errors
                .iter()
                .filter(|error| error.severity == Severity::Error)
                .all(|error| error.code == "E1005" && show.in_display(error.span, &project)),
            "{errors:?}"
        );
    }

    #[test]
    fn prompts_only_when_interactive() {
        let mut output = Vec::new();
        let input = Cursor::new("def one :: i32 = 1\n\n");
        run(ReplOptions::default(), input, &mut output, Vec::new(), true).unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            format!(
                "Tsuzuri {} REPL; enter :quit to exit\n> > > ",
                env!("CARGO_PKG_VERSION")
            )
        );
        let mut reader = Reader {
            input: Cursor::new("let word = (\n1\n)\n\n:quit\n"),
        };
        let mut prompts = Vec::new();
        assert_eq!(
            reader.read(Some(&mut prompts)).unwrap(),
            Some(Entered::Source("let word = (\n1\n)".into()))
        );
        assert_eq!(String::from_utf8(prompts).unwrap(), ". . . ");
        assert_eq!(
            session("def one :: i32 = 1\n:list\n").0,
            "def one :: i32 = 1\n"
        );
    }

    #[test]
    fn commands_report_their_arguments() {
        let (output, errors) = session(
            ":foo\n:type\n:load notes.txt\n:load missing-g13.tz\n:list extra\n:reset now\ndef one :: i32 = 1\n:list\n:reset\n:list\n:quit\n:list\n",
        );
        assert_eq!(output, "def one :: i32 = 1\n");
        let codes: Vec<_> = errors
            .lines()
            .filter(|line| line.starts_with("input:1:1: error["))
            .map(|line| &line[17..22])
            .collect();
        assert_eq!(
            codes,
            ["E2000", "E2000", "E2000", "E2001", "E2000", "E2000"],
            "{errors}"
        );
        assert!(errors.contains(&format!("unknown command ':foo'; {COMMANDS}")));
        assert!(errors.contains(":load requires one .tz file path"));
        assert!(errors.contains(NO_ARGUMENTS));
    }

    #[test]
    fn gc83_preserves_order_partial_patterns_declarations_and_overload_keys() {
        // A: order preserved inside a single input and on :load reload (D1).
        let mut s = Session::default();
        s = s.merged(&classify_text("let c = 0\nlet d = c * 2"));
        s = s.merged(&classify_text("let c = 1; let c = c + 1"));
        assert_eq!(
            texts(&s.bindings),
            ["let c = 1", "let c = c + 1", "let d = c * 2"]
        );
        let mut s2 = Session::default();
        s2 = s2.merged(&classify_text("let b = 3"));
        s2 = s2.merged(&classify_text("let a = 5; let b = a + 1"));
        assert_eq!(texts(&s2.bindings), ["let a = 5", "let b = a + 1"]);
        let mut s3 = Session::default();
        s3 = s3.merged(&classify_text("let low = 1\nlet high = 9"));
        s3 = s3.merged(&classify_text("let high = 9\nlet low = high - 8"));
        assert_eq!(texts(&s3.bindings), ["let high = 9", "let low = high - 8"]);

        // D1: reloading the same canonical file removes unnamed statements too.
        let file = std::path::PathBuf::from("/tmp/gc83-loop.tz");
        let mut loaded = classify_text(
            "let mut sum = 0\nfor i in 1 ..= 3 do sum = sum + i\nlet twice = sum * 2",
        );
        loaded.loaded_from = Some(file.clone());
        let mut s4 = Session::default().merged(&loaded);
        assert_eq!(s4.bindings.len(), 3);
        s4 = s4.merged(&loaded);
        assert_eq!(s4.bindings.len(), 3);
        let mut emptied = classify_text("");
        emptied.loaded_from = Some(file);
        s4 = s4.merged(&emptied);
        assert!(s4.bindings.is_empty());

        // B: partial pattern redefinition keeps the remaining binding; uppercase names are tracked.
        let mut s5 =
            Session::default().merged(&classify_text("let (quotient, rest) = (17 / 5, 17 % 5)"));
        s5 = s5.merged(&classify_text("let quotient = 10"));
        assert_eq!(
            texts(&s5.bindings),
            [
                "let (quotient, rest) = (17 / 5, 17 % 5)",
                "let quotient = 10"
            ]
        );
        s5 = s5.merged(&classify_text("let quotient = 10; let rest = 7"));
        assert_eq!(texts(&s5.bindings), ["let quotient = 10", "let rest = 7"]);
        let mut s6 = Session::default().merged(&classify_text("let LIMIT = 5\nlet d = LIMIT * 2"));
        s6 = s6.merged(&classify_text("let LIMIT = 6"));
        assert_eq!(texts(&s6.bindings), ["let LIMIT = 6", "let d = LIMIT * 2"]);

        // C: `def` removes a matching `let`, and rejects partially shadowing a pattern `let`.
        let mut s7 = Session::default().merged(&classify_text("let twice = \\x -> x + 2"));
        s7 = s7.merged(&classify_text("def twice :: i32 -> i32 = \\x -> x * 2"));
        assert!(s7.bindings.is_empty());
        assert_eq!(s7.declarations.len(), 1);
        let s8 = Session::default().merged(&classify_text("let (twice, k) = (1, 2)"));
        let err = partial_shadow_error(
            &s8.bindings,
            &classify_text("def twice :: i32 -> i32 = \\x -> x * 2"),
        )
        .expect("partial shadow must fail");
        assert_eq!(err.code, "E2000");

        // D: local `and` inside a function body does not leak into declaration keys.
        let parity = classify_text(
            "def parity :: i64 -> bool = \\n ->\n    let rec even = \\m -> if m == 0 then true else odd (m - 1)\n    and odd = \\m -> if m == 0 then false else even (m - 1)\n    even n\n",
        );
        assert_eq!(parity.declarations[0].keys, [Key::Value("parity".into())]);

        // E: multi-parameter arithmetic instance keys use dispatch positions (not result type).
        let insts = classify_text(
            "record V { x: i64 }\ninstance Mul<V, i64, V> { fn mul v k = V { x: v.x * k } }\ninstance Mul<V, V, i64> { fn mul v w = v.x * w.x }\ninstance Mul<V, i64, i64> { fn mul v k = v.x * k }\n",
        );
        assert_eq!(
            insts.declarations[1].keys,
            [Key::Instance("Mul".into(), "V,i64".into())]
        );
        assert_eq!(
            insts.declarations[2].keys,
            [Key::Instance("Mul".into(), "V,V".into())]
        );
        let mut s9 = Session::default().merged(&classify_text(
            "record V { x: i64 }\ninstance Mul<V, i64, V> { fn mul v k = V { x: v.x * k } }\ninstance Mul<V, V, i64> { fn mul v w = v.x * w.x }\n",
        ));
        s9 = s9.merged(&classify_text(
            "instance Mul<V, i64, i64> { fn mul v k = v.x * k }",
        ));
        assert_eq!(s9.declarations.len(), 3);
        assert_eq!(
            s9.declarations[1].text,
            "instance Mul<V, i64, i64> { fn mul v k = v.x * k }"
        );
        assert_eq!(
            s9.declarations[2].text,
            "instance Mul<V, V, i64> { fn mul v w = v.x * w.x }"
        );
        let mono_mul = classify_text("instance Mul<V> { fn mul v w = v }");
        assert_eq!(
            mono_mul.declarations[0].keys,
            [Key::Instance("Mul".into(), "V,V".into())]
        );

        // PR #378 review: surviving session dependency must not be moved past the input that uses it.
        let mut s10 = Session::default().merged(&classify_text("let a = 1\nlet b = a + 1"));
        s10 = s10.merged(&classify_text("let c = b * 2\nlet a = 2"));
        assert_eq!(
            texts(&s10.bindings),
            ["let a = 2", "let b = a + 1", "let c = b * 2"]
        );

        // PR #378 review: TypeTest binder is collected in Item.names; nullary union case is excluded.
        let tt = classify_text("let :? i64 as x = u");
        assert_eq!(tt.bindings[0].names, ["x"]);
        assert!(
            partial_shadow_error(
                &Session::default().merged(&tt).bindings,
                &classify_text("def x :: i64 = 2"),
            )
            .is_none()
        );
        assert!(
            Session::default()
                .merged(&tt)
                .merged(&classify_text("def x :: i64 = 2"))
                .bindings
                .is_empty()
        );
        let (out_u, err_u) = session(
            "union Flag = Off | On\nlet ((Off, x) | (On, x)) = (Off, 1i64)\ndef x :: i64 -> i64 = \\n -> n + 1\nx 1\n",
        );
        assert_eq!(err_u, "");
        assert!(out_u.contains("it: i64 = 2"), "got stdout={out_u:?}");
        let (out_s, err_s) = session(
            "union UnitFlag = Single\nlet (Single, y) = (Single, 3i64)\ndef y :: i64 -> i64 = \\n -> n + 1\ny 3\n",
        );
        assert_eq!(err_s, "");
        assert!(out_s.contains("it: i64 = 4"), "got stdout={out_s:?}");

        // PR #378 Round 2: genuine mutable / `as` variables matching a union case name stay
        // replaceable, and a pattern matching that case does not evict the genuine variable.
        let (out_mut, err_mut) = session(
            "union Flag = Off | On\nlet mut Off = 1i64\nlet d = Off * 2\nlet mut Off = 2i64\nd\n",
        );
        assert_eq!(err_mut, "");
        assert!(out_mut.contains("it: i64 = 4"), "got stdout={out_mut:?}");
        let (out_as, err_as) = session(
            "union Flag = Off | On\nlet _ as Off = 1i64\nlet d = Off * 2\nlet _ as Off = 3i64\nd\n",
        );
        assert_eq!(err_as, "");
        assert!(out_as.contains("it: i64 = 6"), "got stdout={out_as:?}");
        let (out_case, err_case) = session(
            "union Flag = Off | On\nlet mut Off = 1i64\nlet ((Off, x) | (On, x)) = (Flag.Off, 10i64)\nOff + x\n",
        );
        assert_eq!(err_case, "");
        assert!(out_case.contains("it: i64 = 11"), "got stdout={out_case:?}");

        // PR #378 Round 2: surviving partial pattern bindings must not reverse input side-effect order.
        let mut s11 =
            Session::default().merged(&classify_text("let (a, b) = (1, 2)\nlet (x, y) = (3, 4)"));
        s11 = s11.merged(&classify_text(
            "let x = { Debug.print \"first\"; 5 }\nlet a = { Debug.print \"second\"; b }",
        ));
        assert_eq!(
            texts(&s11.bindings),
            [
                "let (a, b) = (1, 2)",
                "let (x, y) = (3, 4)",
                "let x = { Debug.print \"first\"; 5 }",
                "let a = { Debug.print \"second\"; b }",
            ]
        );
        let (out_ord, err_ord) = session(
            "let mut log = \"\"\nlet (a, b) = (1, 2)\nlet (x, y) = (3, 4)\nlet x = { log = log + \"first,\"; 5 }\nlet a = { log = log + \"second\"; b }\nlog\n:list\n",
        );
        assert_eq!(err_ord, "");
        assert!(
            out_ord.contains("it: string = first,second"),
            "got stdout={out_ord:?}"
        );
        let first_pos = out_ord.find("let x = ").expect("missing let x");
        let second_pos = out_ord.find("let a = ").expect("missing let a");
        assert!(first_pos < second_pos, "got stdout={out_ord:?}");

        // Without a surviving reader of removed `u`, input items keep their order after the
        // surviving partial pattern binding instead of reversing.
        let mut s12 = Session::default().merged(&classify_text(
            "let u = 0\nlet (a, b) = (1, 2)\nlet (x, y) = (3, 4)",
        ));
        s12 = s12.merged(&classify_text(
            "let x = { Debug.print \"first\"; 5 }\nlet u = { Debug.print \"second\"; 9 }",
        ));
        assert_eq!(
            texts(&s12.bindings),
            [
                "let (a, b) = (1, 2)",
                "let (x, y) = (3, 4)",
                "let x = { Debug.print \"first\"; 5 }",
                "let u = { Debug.print \"second\"; 9 }",
            ]
        );

        // PR #378 Round 3: lambda-local and nested-let names matching a surviving binding are not
        // free session dependencies.
        let mut s13 = Session::default().merged(&classify_text("let a = 1\nlet b = a + 1"));
        s13 = s13.merged(&classify_text("let a = (\\b -> b) 2"));
        assert_eq!(
            texts(&s13.bindings),
            ["let a = (\\b -> b) 2", "let b = a + 1"]
        );
        let (out_lam, err_lam) = session("let a = 1\nlet b = a + 1\nlet a = (\\b -> b) 2\nb\n");
        assert_eq!(err_lam, "");
        assert!(out_lam.contains("it: i32 = 3"), "got stdout={out_lam:?}");
        let (out_let, err_let) = session("let a = 1\nlet b = a + 1\nlet a = { let b = 5; b }\nb\n");
        assert_eq!(err_let, "");
        assert!(out_let.contains("it: i32 = 6"), "got stdout={out_let:?}");

        // PR #378 Round 3: replacing a union drops obsolete case names from non-binder tracking.
        let (out_rep, err_rep) = session(
            "union Flag = Off | On\nunion Flag = New\nlet (Off, x) = (1i64, 2i64)\nlet x = 3i64\nOff\n",
        );
        assert_eq!(err_rep, "");
        assert!(out_rep.contains("it: i64 = 1"), "got stdout={out_rep:?}");
        let (_, err_shadow) = session(
            "union Flag = Off | On\nunion Flag = New\nlet (Off, x) = (1i64, 2i64)\ndef Off :: i64 = 9\n",
        );
        assert!(
            err_shadow.contains("E2000"),
            "expected partial-shadow rejection, got stderr={err_shadow:?}"
        );
    }

    #[test]
    fn ga80_repl_preserves_session_bindings_used_in_recognizer_arguments() {
        let mut s = Session::default().merged(&classify_text(
            "def (|Offset|) :: ref [i64] -> i64 -> i64 = \\a n -> a[0] + a[1] + n\nlet bias = 10",
        ));
        s = s.merged(&classify_text("let Offset ([-1, bias]) x = 1"));
        assert_eq!(
            texts(&s.bindings),
            ["let bias = 10", "let Offset ([-1, bias]) x = 1"]
        );
        let (out, err) = session(
            "def (|Offset|) :: ref [i64] -> i64 -> i64 = \\a n -> a[0] + a[1] + n\nlet bias = 10\nlet Offset ([-1, bias]) x = 1\nx\nbias\n",
        );
        assert_eq!(err, "");
        assert!(out.contains("it: i64 = 10"), "got stdout={out:?}");
        assert_eq!(out.matches("it: i64 = 10").count(), 2, "got stdout={out:?}");

        let (out_add, err_add) = session(
            "def (|Add|) :: i64 -> i64 -> i64 = \\k n -> k + n\nlet k = 7\nlet Add k y = 5\ny\nk\n",
        );
        assert_eq!(err_add, "");
        assert!(out_add.contains("it: i64 = 12"), "got stdout={out_add:?}");
        assert!(out_add.contains("it: i64 = 7"), "got stdout={out_add:?}");

        let mut sb = Session::default().merged(&classify_text(
            "def (|Has|_|) :: ref [i64] -> i64 -> bool = \\a n -> a[0] + a[1] == n\nlet bias = 10",
        ));
        sb = sb.merged(&classify_text("let Has ([bias, -20]) = -10"));
        assert_eq!(
            texts(&sb.bindings),
            ["let bias = 10", "let Has ([bias, -20]) = -10"]
        );
        assert_eq!(sb.bindings[1].names, Vec::<String>::new());
        assert_eq!(sb.bindings[1].keys, Vec::<Key>::new());
        let (out_bool, err_bool) = session(
            "def (|Has|_|) :: ref [i64] -> i64 -> bool = \\a n -> a[0] + a[1] == n\nlet bias = 10\nmatch (-10) with | Has ([bias, -20]) -> 1 | _ -> 0\nbias\n",
        );
        assert_eq!(err_bool, "");
        assert!(out_bool.contains("it: i32 = 1"), "got stdout={out_bool:?}");
        assert!(out_bool.contains("it: i32 = 10"), "got stdout={out_bool:?}");
    }

    #[test]
    fn gc89_statement_boundaries_with_layout_semicolons_and_comments() {
        let loop_let = classify_text(
            "let mut total = 0\nfor i in 1 ..= 3 do\n    total += i;\nlet offset = 100\ntotal + offset\n",
        );
        assert_eq!(
            texts(&loop_let.bindings),
            [
                "let mut total = 0",
                "for i in 1 ..= 3 do\n    total += i;",
                "let offset = 100",
            ]
        );
        assert!(matches!(loop_let.body, Body::Expression(ref s, _) if s == "total + offset"));

        let if_let =
            classify_text("let mut n = 0\nif true then\n    n = 1;\nlet after = 2\nn + after\n");
        assert_eq!(
            texts(&if_let.bindings),
            ["let mut n = 0", "if true then\n    n = 1;", "let after = 2"]
        );

        let lam_let = classify_text("let f = \\() ->\n    let _a = 1;\nlet b = 2\nb\n");
        assert_eq!(
            texts(&lam_let.bindings),
            ["let f = \\() ->\n    let _a = 1;", "let b = 2"]
        );

        let comment_semi = classify_text("let width = 3 /* cm */; width * 2\n");
        assert_eq!(texts(&comment_semi.bindings), ["let width = 3"]);
        assert!(matches!(comment_semi.body, Body::Expression(ref s, _) if s == "width * 2"));

        let line_comment_semi = classify_text("let width = 3\n// cm\n; width * 2\n");
        assert_eq!(texts(&line_comment_semi.bindings), ["let width = 3"]);
        assert!(matches!(line_comment_semi.body, Body::Expression(ref s, _) if s == "width * 2"));

        let kept_comment = classify_text(
            "let mut total = 0\nfor i in 1 ..= 3 do\n    total += i;\n// note\nlet offset = 100\ntotal + offset\n",
        );
        assert_eq!(
            texts(&kept_comment.bindings),
            [
                "let mut total = 0",
                "for i in 1 ..= 3 do\n    total += i;",
                "// note\nlet offset = 100",
            ]
        );
    }
}
