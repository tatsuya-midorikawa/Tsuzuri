use std::collections::{BTreeMap, BTreeSet};

use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::syntax::*;

#[derive(Debug)]
pub struct FormatResult {
    pub changed: bool,
    pub formatted: String,
}

/// Formats `source`, which no package owns, with the latest edition. The formatter of a
/// package's file goes through `format_source_with_edition`.
pub fn format_source(
    path: &str,
    source: &str,
    kind: SourceKind,
) -> Result<FormatResult, Diagnostic> {
    format_source_with_edition(path, source, kind, Edition::LATEST)
}

pub fn format_source_with_edition(
    _path: &str,
    source: &str,
    kind: SourceKind,
    edition: Edition,
) -> Result<FormatResult, Diagnostic> {
    let mut before = crate::parser::parse_with_source(source, 0, edition)?;
    before.source_kind = Some(kind);
    let (before, mut hints) = canonicalize(before);
    let formatted = print_tokens(source, &mut hints, edition)?;
    let mut after = crate::parser::parse_with_source(&formatted, 0, edition).map_err(|error| {
        Diagnostic::of(
            DiagnosticKind::FormatterInvalidOutput,
            format!(
                "formatter produced invalid syntax: {}; please report a bug",
                error.message
            ),
            Span::default(),
        )
    })?;
    after.source_kind = Some(kind);
    if before != ast_fingerprint(after) {
        return Err(Diagnostic::of(
            DiagnosticKind::FormatterChangedSemantics,
            "formatter would change program semantics; please report a bug",
            Span::default(),
        ));
    }
    Ok(FormatResult {
        changed: formatted != source,
        formatted,
    })
}

fn print_tokens(source: &str, hints: &mut Hints, edition: Edition) -> Result<String, Diagnostic> {
    use crate::lexer::TriviaKind;
    let tokens = crate::lexer::lex_with_trivia(source, edition)?;
    let generic = generic_tokens(&tokens, hints);
    hints.type_tests = type_test_colons(&tokens, &hints.type_test_patterns);
    let mut layout = Layout::new(&tokens);
    let crlf = source
        .as_bytes()
        .windows(2)
        .filter(|pair| *pair == b"\r\n")
        .count();
    let lf = source.bytes().filter(|byte| *byte == b'\n').count() - crlf;
    let newline = if crlf > lf { "\r\n" } else { "\n" };
    let mut output = if source.starts_with('\u{feff}') {
        "\u{feff}".to_owned()
    } else {
        // The lexer leaves out a `#!` line, so it is copied as it is.
        source[..crate::lexer::shebang_length(source)].to_owned()
    };
    let mut pending = String::new();
    for (index, retained) in tokens.iter().enumerate() {
        let previous = index.checked_sub(1).map(|previous| &tokens[previous].token);
        let indent = layout.before(
            source,
            previous,
            &retained.token,
            tokens.get(index + 1).map(|next| &next.token),
            hints,
        );
        let mut emitted_newline = false;
        let mut comments = false;
        for trivia in &retained.leading {
            match trivia.kind {
                TriviaKind::Whitespace => pending.push_str(&trivia.text),
                TriviaKind::Newline => {
                    pending.truncate(pending.trim_end_matches([' ', '\t', '\x0b', '\x0c']).len());
                    pending.push_str(newline);
                }
                TriviaKind::LineComment | TriviaKind::BlockComment => {
                    comments = true;
                    if let Some(original) = line_indent(source, trivia.span.start) {
                        set_indent(&mut pending, layout.comment_indent(original));
                    }
                    emitted_newline |= pending.contains(['\r', '\n']);
                    output.push_str(&pending);
                    pending.clear();
                    output.push_str(&trivia.text);
                }
            }
        }
        if retained.token.kind != TokenKind::End {
            if let Some(indent) = indent {
                set_indent(&mut pending, indent);
            }
            if index > 0 && !comments && !pending.contains(['\r', '\n']) && indent.is_none() {
                pending = spacing(
                    &tokens[index - 1].token,
                    &retained.token,
                    generic[index - 1],
                    generic[index],
                    hints,
                )
                .to_owned();
            }
            emitted_newline |= pending.contains(['\r', '\n']);
            output.push_str(&pending);
            pending.clear();
            let token_indent = output
                .rsplit(['\r', '\n'])
                .next()
                .unwrap_or("")
                .bytes()
                .take_while(|byte| *byte == b' ')
                .count();
            layout.token(
                source,
                &retained.token,
                tokens.get(index + 1).map(|next| &next.token),
                column(&output, output.len()),
                token_indent,
                hints,
            );
            if emitted_newline {
                layout.previous_indent = token_indent;
            }
            let raw = &source[retained.token.span.start..retained.token.span.end];
            if matches!(
                retained.token.kind,
                TokenKind::Integer(_) | TokenKind::Float(_) | TokenKind::BigInteger(_)
            ) && raw.as_bytes().first().is_some_and(u8::is_ascii_digit)
            {
                let suffix = crate::lexer::numeric_suffix(raw);
                if let Some(short) = crate::numeric::canonical_short_suffix(suffix) {
                    output.push_str(&raw[..raw.len() - suffix.len()]);
                    output.push_str(short);
                } else {
                    output.push_str(raw);
                }
            } else {
                output.push_str(raw);
            }
        }
    }
    output.push_str(newline);
    Ok(output)
}

pub fn ast_fingerprint(program: Program) -> String {
    canonicalize(program).0
}

fn canonicalize(mut program: Program) -> (String, Hints) {
    let mut canonical = Canonical::default();
    if let Some(namespace) = &mut program.namespace {
        canonical.ident(&mut namespace.path);
        namespace.span = Span::default();
    }
    for using in &mut program.usings {
        canonical.ident(&mut using.path);
        using.span = Span::default();
    }
    for external in &mut program.externs {
        Canonical::doc(&mut external.doc);
        canonical.ident(&mut external.name);
        for parameter in &mut external.parameters {
            canonical.ty(parameter);
        }
        canonical.ty(&mut external.result);
        canonical.constraints(&mut external.constraints);
        if let Some(link) = &mut external.link {
            link.span = Span::default();
            if let Some((_, span)) = &mut link.module {
                *span = Span::default();
            }
        }
    }
    for handle in &mut program.extern_types {
        Canonical::doc(&mut handle.doc);
        handle.kind_span = None;
        canonical.ident(&mut handle.name);
    }
    let objc_members = |canonical: &mut Canonical, members: &mut [ObjcMember]| {
        for member in members {
            Canonical::doc(&mut member.doc);
            if let Some((_, span)) = &mut member.returns {
                *span = Span::default();
            }
            if let Some(span) = &mut member.override_span {
                *span = Span::default();
            }
            if let Some(span) = &mut member.optional_span {
                *span = Span::default();
            }
            if let Some(span) = &mut member.class_method {
                *span = Span::default();
            }
            if let Some((_, span)) = &mut member.selector {
                *span = Span::default();
            }
            canonical.ident(&mut member.name);
            for parameter in &mut member.parameters {
                canonical.ty(parameter);
            }
            canonical.ty(&mut member.result);
            if let Some(imp) = &mut member.implementation {
                canonical.ident(imp);
            }
        }
    };
    for class in &mut program.extern_classes {
        Canonical::doc(&mut class.doc);
        if let Some((_, span)) = &mut class.runtime_name {
            *span = Span::default();
        }
        for span in [
            &mut class.export,
            &mut class.sync,
            &mut class.main,
            &mut class.trusted,
            &mut class.weak,
        ]
        .into_iter()
        .flatten()
        {
            *span = Span::default();
        }
        canonical.hints.objc_headers.insert(class.name.span.end);
        canonical.ident(&mut class.name);
        canonical.ty(&mut class.base);
        for protocol in &mut class.protocols {
            canonical.ty(protocol);
        }
        objc_members(&mut canonical, &mut class.members);
    }
    for category in &mut program.extern_categories {
        Canonical::doc(&mut category.doc);
        if let Some(span) = &mut category.trusted {
            *span = Span::default();
        }
        canonical.hints.objc_headers.insert(category.name.span.end);
        canonical.ident(&mut category.name);
        canonical.ty(&mut category.class);
        objc_members(&mut canonical, &mut category.members);
    }
    for protocol in &mut program.extern_protocols {
        Canonical::doc(&mut protocol.doc);
        if let Some((_, span)) = &mut protocol.runtime_name {
            *span = Span::default();
        }
        if let Some(span) = &mut protocol.trusted {
            *span = Span::default();
        }
        canonical.hints.objc_headers.insert(protocol.name.span.end);
        canonical.ident(&mut protocol.name);
        for base in &mut protocol.bases {
            canonical.ty(base);
        }
        objc_members(&mut canonical, &mut protocol.members);
    }
    for iface in &mut program.extern_interfaces {
        Canonical::doc(&mut iface.doc);
        if let Some(span) = &mut iface.trusted {
            *span = Span::default();
        }
        iface.iid.1 = Span::default();
        canonical.hints.objc_headers.insert(iface.name.span.end);
        canonical.ident(&mut iface.name);
        canonical.ty(&mut iface.base);
        for method in &mut iface.methods {
            Canonical::doc(&mut method.doc);
            for (_, _, span) in &mut method.counts {
                *span = Span::default();
            }
            canonical.ident(&mut method.name);
            for parameter in &mut method.parameters {
                canonical.ty(parameter);
            }
            canonical.ty(&mut method.result);
        }
    }
    for constant in &mut program.constants {
        Canonical::doc(&mut constant.doc);
        canonical.ident(&mut constant.name);
        canonical.ty(&mut constant.ty);
        canonical.expression(&mut constant.value);
    }
    for alias in &mut program.type_aliases {
        Canonical::doc(&mut alias.doc);
        if let Some(span) = &mut alias.newtype {
            *span = Span::default();
        }
        for (_, span) in &mut alias.derives {
            *span = Span::default();
        }
        canonical.hints.type_headers.insert(alias.name.span.end);
        canonical.ident(&mut alias.name);
        for parameter in &mut alias.parameters {
            canonical.ident(parameter);
        }
        canonical.ty(&mut alias.target);
    }
    for record in &mut program.records {
        Canonical::doc(&mut record.doc);
        if let Some((_, span)) = &mut record.packed {
            *span = Span::default();
        }
        if let Some(span) = &mut record.soa {
            *span = Span::default();
        }
        for region in &mut record.regions {
            canonical.ident(region);
        }
        for (_, span) in &mut record.derives {
            *span = Span::default();
        }
        canonical.hints.type_headers.insert(record.name.span.end);
        canonical.ident(&mut record.name);
        for parameter in &mut record.parameters {
            canonical.ident(parameter);
        }
        for field in &mut record.fields {
            canonical.parameter(field);
        }
    }
    for union in &mut program.unions {
        Canonical::doc(&mut union.doc);
        for region in &mut union.regions {
            canonical.ident(region);
        }
        for (_, span) in &mut union.derives {
            *span = Span::default();
        }
        canonical.hints.type_headers.insert(union.name.span.end);
        canonical.ident(&mut union.name);
        for parameter in &mut union.parameters {
            canonical.ident(parameter);
        }
        for case in &mut union.cases {
            canonical.ident(&mut case.name);
            if let Some(json) = &mut case.json {
                json.span = Span::default();
            }
            if let Some(payload) = &mut case.payload {
                canonical.ty(payload);
            }
        }
    }
    for function in &mut program.functions {
        Canonical::doc(&mut function.doc);
        if let Some(first) = function.type_parameters.first() {
            canonical.hints.first_type_params.insert(first.span.start);
        }
        for parameter in &mut function.type_parameters {
            canonical.ident(parameter);
        }
        for region in &mut function.regions {
            canonical.ident(region);
        }
        canonical.hints.postfix_opens.insert(function.name.span.end);
        canonical.ident(&mut function.name);
        for parameter in &mut function.parameters {
            canonical.parameter(parameter);
        }
        canonical.ty(&mut function.result);
        canonical.constraints(&mut function.constraints);
        canonical.expression(&mut function.body);
        for clause in &mut function.contracts {
            clause.span = Span::default();
            clause.text.clear();
            if let Some(binder) = &mut clause.binder {
                canonical.ident(binder);
            }
            canonical.expression(&mut clause.condition);
        }
    }
    for class in &mut program.classes {
        Canonical::doc(&mut class.doc);
        canonical.hints.type_headers.insert(class.name.span.end);
        canonical.ident(&mut class.name);
        canonical.ident(&mut class.variable);
        canonical.constraints(&mut class.superclasses);
        for method in &mut class.methods {
            Canonical::doc(&mut method.doc);
            canonical.hints.postfix_opens.insert(method.name.span.end);
            canonical.ident(&mut method.name);
            for parameter in &mut method.parameters {
                canonical.ty(parameter);
            }
            canonical.ty(&mut method.result);
            canonical.constraints(&mut method.constraints);
        }
        for method in &mut class.defaults {
            canonical.hints.postfix_opens.insert(method.name.span.end);
            canonical.ident(&mut method.name);
            for (parameter, _) in &mut method.parameters {
                canonical.ident(parameter);
            }
            canonical.expression(&mut method.body);
        }
    }
    for instance in &mut program.instances {
        canonical.hints.type_headers.insert(instance.class.span.end);
        canonical.ident(&mut instance.class);
        canonical.ty(&mut instance.ty);
        for arg in &mut instance.extra_args {
            canonical.ty(arg);
        }
        canonical.constraints(&mut instance.constraints);
        for method in &mut instance.methods {
            canonical.hints.postfix_opens.insert(method.name.span.end);
            canonical.ident(&mut method.name);
            for (parameter, _) in &mut method.parameters {
                canonical.ident(parameter);
            }
            canonical.expression(&mut method.body);
        }
    }
    for pattern in &mut program.active_patterns {
        for case in &mut pattern.cases {
            canonical.ident(case);
        }
        if let Some(name) = canonical.generated.get(&pattern.function) {
            pattern.function = name.clone();
        }
    }
    for test in &mut program.tests {
        test.span = Span::default();
        test.name_span = Span::default();
        canonical.expression(&mut test.body);
    }
    for bench in &mut program.benches {
        bench.span = Span::default();
        bench.name_span = Span::default();
        canonical.expression(&mut bench.body);
    }
    if let Some(entry) = &mut program.entry {
        canonical.expression(entry);
    }
    // The `dyn` types repeat types already in the tree (A14); declaration starts are positions.
    program.dyn_types.clear();
    program.declaration_starts.clear();
    canonical.hints.aligned_firsts = program
        .aligned_statements
        .iter()
        .map(|&(_, first)| first)
        .collect();
    canonical.hints.aligned_statements = program.aligned_statements.iter().copied().collect();
    program.aligned_statements.clear();
    program.noncanonical.clear();
    for attribute in &mut program.cpu_attributes {
        canonical.ident(&mut attribute.function);
    }
    for attribute in &mut program.codegen_attributes {
        canonical.ident(&mut attribute.function);
        attribute.span = Span::default();
    }
    for attribute in &mut program.effect_attributes {
        canonical.ident(&mut attribute.function);
        attribute.span = Span::default();
    }
    for attribute in &mut program.trusted {
        canonical.ident(&mut attribute.target);
        attribute.span = Span::default();
    }
    for attribute in &mut program.extern_counts {
        canonical.ident(&mut attribute.target);
        attribute.span = Span::default();
    }
    for attribute in &mut program.returns_retained {
        canonical.ident(&mut attribute.target);
        attribute.span = Span::default();
    }
    for attribute in &mut program.c_layouts {
        canonical.ident(&mut attribute.target);
        attribute.span = Span::default();
    }
    for attribute in &mut program.links {
        canonical.ident(&mut attribute.target);
        attribute.span = Span::default();
        attribute.name_span = Span::default();
    }
    for attribute in &mut program.weaks {
        canonical.ident(&mut attribute.target);
        attribute.span = Span::default();
    }
    for attribute in &mut program.last_error {
        canonical.ident(&mut attribute.target);
        attribute.span = Span::default();
    }
    for attribute in &mut program.cfg_attributes {
        attribute.span = Span::default();
    }
    for alias in &mut program.aliases {
        canonical.ident(alias);
    }
    (format!("{program:?}"), canonical.hints)
}

#[derive(Default)]
struct Hints {
    prefixes: BTreeSet<usize>,
    type_headers: BTreeSet<usize>,
    first_type_params: BTreeSet<usize>,
    turbofish: BTreeSet<usize>,
    optional_chains: BTreeSet<usize>,
    /// A56: the start of the `@` of `key@[container]` and `key?@[container]`.
    postfix_ats: BTreeSet<usize>,
    /// GD93: positions immediately after call callees, indexed/sliced targets, and function or
    /// method declaration names where `(` or `[` attaches with no space.
    postfix_opens: BTreeSet<usize>,
    /// GD93: spans `(start, end)` of `let!` / `and!` computation groups.
    and_groups: BTreeMap<usize, usize>,
    types: Vec<Span>,
    const_exprs: Vec<Span>,
    ends: BTreeMap<usize, usize>,
    heads: BTreeMap<usize, usize>,
    else_owners: BTreeMap<usize, (usize, usize)>,
    arm_owners: BTreeMap<usize, usize>,
    /// GC38: maps each arm key (`|` start for `match`/`try`/`match!`, head start for `select`)
    /// to `(first_arm_key, owner_end)`.
    arm_first: BTreeMap<usize, (usize, usize)>,
    /// GC38: maps `later_stmt_start -> first_stmt_start` for statements aligned with an earlier
    /// block sibling.
    aligned_statements: BTreeMap<usize, usize>,
    aligned_firsts: BTreeSet<usize>,
    body_owners: BTreeMap<usize, usize>,
    /// The names that follow the `and` of a local `let rec` group (B09): that `and` is a statement
    /// of its block, not a top-level declaration.
    group_names: BTreeSet<usize>,
    /// The type test patterns `:? T` (A24): the start of each test's own extent (its `:`, which
    /// `PatternKind::TypeTest` keeps apart from the parentheses around the test) and the start of
    /// its type. Before its type a type test holds only its `:?`, which is how `print_tokens`
    /// finds that `:`.
    type_test_patterns: BTreeMap<usize, usize>,
    /// The `:` of each type test, from `type_test_patterns`. A `:` elsewhere sits against what
    /// precedes it and a `?` keeps the space written after it (`?a` and `? a` differ), so only these
    /// get `| :? i64`.
    type_tests: BTreeSet<usize>,
    /// Where the name of each `extern class` and `extern category` ends (M01, M02): the `:`
    /// after it stands between two names, as in `extern class NSWindow : NSResponder`.
    objc_headers: BTreeSet<usize>,
}

fn column(source: &str, offset: usize) -> usize {
    offset
        - source[..offset]
            .rfind(['\r', '\n'])
            .map_or(0, |index| index + 1)
}

fn line_indent(source: &str, offset: usize) -> Option<usize> {
    let start = offset - column(source, offset);
    let prefix = source[start..offset]
        .strip_prefix('\u{feff}')
        .unwrap_or(&source[start..offset]);
    prefix
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\x0b' | b'\x0c'))
        .then_some(prefix.len())
}

fn set_indent(pending: &mut String, indent: usize) {
    pending.truncate(pending.rfind(['\r', '\n']).map_or(0, |index| index + 1));
    pending.extend(std::iter::repeat_n(' ', indent));
}

struct Indent {
    original: usize,
    formatted: usize,
    end: usize,
}

struct Delimiter {
    indent: usize,
    levels: usize,
    end: usize,
}

struct Layout {
    levels: Vec<Indent>,
    delimiters: Vec<Delimiter>,
    closing: BTreeMap<usize, usize>,
    anchors: BTreeMap<usize, (usize, usize)>,
    inline_arm_columns: BTreeMap<usize, (usize, usize)>,
    aligned_first_columns: BTreeMap<usize, usize>,
    and_group_indents: BTreeMap<usize, usize>,
    previous_indent: usize,
    type_index: usize,
    type_end: usize,
}

impl Layout {
    fn new(tokens: &[crate::lexer::TokenWithTrivia]) -> Self {
        let mut opening = Vec::new();
        let mut closing = BTreeMap::new();
        for retained in tokens {
            match retained.token.kind {
                TokenKind::LeftParen
                | TokenKind::LeftBracket
                | TokenKind::LeftList
                | TokenKind::LeftBrace => opening.push(retained.token.span.start),
                TokenKind::RightParen
                | TokenKind::RightBracket
                | TokenKind::RightList
                | TokenKind::RightBrace => {
                    if let Some(start) = opening.pop() {
                        closing.insert(start, retained.token.span.end);
                    }
                }
                _ => {}
            }
        }
        Self {
            levels: vec![Indent {
                original: 0,
                formatted: 0,
                end: usize::MAX,
            }],
            delimiters: Vec::new(),
            closing,
            anchors: BTreeMap::new(),
            inline_arm_columns: BTreeMap::new(),
            aligned_first_columns: BTreeMap::new(),
            and_group_indents: BTreeMap::new(),
            previous_indent: 0,
            type_index: 0,
            type_end: 0,
        }
    }

    fn before(
        &mut self,
        source: &str,
        previous: Option<&Token>,
        token: &Token,
        next: Option<&Token>,
        hints: &Hints,
    ) -> Option<usize> {
        let original = line_indent(source, token.span.start)?;
        while self.levels.len() > 1 && self.levels.last().unwrap().end <= token.span.start {
            self.levels.pop();
        }
        if matches!(
            token.kind,
            TokenKind::RightParen
                | TokenKind::RightBracket
                | TokenKind::RightList
                | TokenKind::RightBrace
        ) {
            if let Some(delimiter) = self.delimiters.last() {
                self.levels.truncate(delimiter.levels);
                return Some(delimiter.indent);
            }
        }
        while let Some(span) = hints
            .types
            .get(self.type_index)
            .filter(|span| span.start <= token.span.start)
        {
            self.type_end = self.type_end.max(span.end);
            self.type_index += 1;
        }
        let in_type = token.span.start < self.type_end;
        let group_member = token.kind == TokenKind::And
            && next.is_some_and(|next| hints.group_names.contains(&next.span.start));
        let and_bang =
            token.kind == TokenKind::And && next.is_some_and(|next| next.kind == TokenKind::Bang);
        if self.delimiters.is_empty()
            && !in_type
            && !group_member
            && !and_bang
            && matches!(
                token.kind,
                TokenKind::Def
                    | TokenKind::Fn
                    | TokenKind::Record
                    | TokenKind::Union
                    | TokenKind::Type
                    | TokenKind::Const
                    | TokenKind::Test
                    | TokenKind::Bench
                    | TokenKind::Extern
                    | TokenKind::Class
                    | TokenKind::Instance
                    | TokenKind::Private
                    | TokenKind::Export
                    | TokenKind::And
            )
        {
            self.levels.truncate(1);
            return Some(0);
        }
        if and_bang
            && let Some(indent) =
                hints
                    .and_groups
                    .range(..=token.span.start)
                    .rev()
                    .find_map(|(start, end)| {
                        (token.span.start <= *end)
                            .then(|| self.and_group_indents.get(start).copied())
                            .flatten()
                    })
        {
            return Some(indent);
        }
        let inline_arm = if token.kind == TokenKind::Pipe {
            hints
                .arm_first
                .get(&token.span.start)
                .or_else(|| next.and_then(|next| hints.arm_first.get(&next.span.start)))
                .and_then(|(first, _)| self.inline_arm_columns.get(first).copied())
        } else {
            None
        };
        let owner = if matches!(token.kind, TokenKind::Else | TokenKind::Elif) {
            hints
                .else_owners
                .range(..=token.span.start)
                .rev()
                .find_map(|(_, (end, owner))| (token.span.start <= *end).then_some(*owner))
        } else if token.kind == TokenKind::Pipe && inline_arm.is_none() {
            next.and_then(|next| hints.arm_owners.get(&next.span.start).copied())
                .filter(|owner| {
                    self.anchors.get(owner).is_some_and(|(_, original_column)| {
                        *original_column == column(source, token.span.start)
                    })
                })
        } else {
            None
        };
        let forced = inline_arm
            .or_else(|| {
                owner.and_then(|owner| {
                    self.anchors
                        .get(&owner)
                        .map(|(indent, _)| (*indent, hints.ends[&owner]))
                })
            })
            .or_else(|| {
                hints
                    .body_owners
                    .get(&token.span.start)
                    .and_then(|owner| self.anchors.get(owner))
                    .map(|(indent, _)| (*indent + 4, hints.ends[&token.span.start]))
            })
            .or_else(|| {
                previous
                    .filter(|previous| {
                        matches!(
                            previous.kind,
                            TokenKind::Equal
                                | TokenKind::PlusEqual
                                | TokenKind::MinusEqual
                                | TokenKind::StarEqual
                                | TokenKind::SlashEqual
                                | TokenKind::PercentEqual
                                | TokenKind::AmpersandEqual
                                | TokenKind::PipeEqual
                                | TokenKind::CaretEqual
                                | TokenKind::TripleAmpersandEqual
                                | TokenKind::TriplePipeEqual
                                | TokenKind::TripleCaretEqual
                                | TokenKind::TripleLessEqual
                                | TokenKind::TripleGreaterEqual
                                | TokenKind::Then
                                | TokenKind::Do
                                | TokenKind::Arrow
                                | TokenKind::Else
                                | TokenKind::LeftBrace
                                | TokenKind::LeftParen
                                | TokenKind::LeftBracket
                                | TokenKind::LeftList
                        )
                    })
                    .map(|_| {
                        (
                            self.previous_indent + 4,
                            hints
                                .ends
                                .get(&token.span.start)
                                .copied()
                                .or_else(|| self.delimiters.last().map(|delimiter| delimiter.end))
                                .unwrap_or(usize::MAX),
                        )
                    })
            });
        while self.levels.len() > 1 && self.levels.last().unwrap().original > original {
            self.levels.pop();
        }
        let forced = forced.or_else(|| {
            hints
                .aligned_statements
                .get(&token.span.start)
                .and_then(|first| self.aligned_first_columns.get(first).copied())
                .map(|col| (col, self.levels.last().unwrap().end))
        });
        if let Some((formatted, end)) = forced {
            self.levels.push(Indent {
                original,
                formatted,
                end,
            });
            return Some(formatted);
        }
        let previous = self.levels.last().unwrap();
        if original > previous.original {
            self.levels.push(Indent {
                original,
                formatted: previous.formatted + 4,
                end: previous.end,
            });
        }
        Some(self.levels.last().unwrap().formatted)
    }

    fn comment_indent(&self, original: usize) -> usize {
        let base = self
            .levels
            .iter()
            .rev()
            .find(|level| level.original <= original)
            .unwrap();
        base.formatted + if original > base.original { 4 } else { 0 }
    }

    fn token(
        &mut self,
        source: &str,
        token: &Token,
        next: Option<&Token>,
        formatted_column: usize,
        indent: usize,
        hints: &Hints,
    ) {
        if matches!(
            token.kind,
            TokenKind::If
                | TokenKind::Elif
                | TokenKind::Match
                | TokenKind::Backslash
                | TokenKind::Let
        ) {
            if let Some((start, end)) = hints.heads.range(..=token.span.start).next_back() {
                if (token.kind != TokenKind::Let || *start == token.span.start)
                    && token.span.start < *end
                {
                    self.anchors
                        .insert(*start, (formatted_column, column(source, token.span.start)));
                }
            }
        }
        if token.kind == TokenKind::Pipe && formatted_column != indent {
            let entry = hints
                .arm_first
                .get(&token.span.start)
                .map(|&value| (token.span.start, value))
                .or_else(|| {
                    next.and_then(|next| {
                        hints
                            .arm_first
                            .get(&next.span.start)
                            .map(|&value| (next.span.start, value))
                    })
                });
            if let Some((key, (first, end))) = entry
                && key == first
            {
                self.inline_arm_columns
                    .insert(first, (formatted_column, end));
            }
        }
        if hints.aligned_firsts.contains(&token.span.start) {
            self.aligned_first_columns
                .insert(token.span.start, formatted_column);
        }
        if token.kind == TokenKind::Let && hints.and_groups.contains_key(&token.span.start) {
            let start_of_line = source[..token.span.start]
                .rfind(['\n', '\r'])
                .map_or(0, |index| index + 1);
            let before = source[start_of_line..token.span.start].trim_start();
            if before.is_empty()
                || before
                    .strip_prefix("@checked")
                    .is_some_and(|rest| rest.trim_start().is_empty())
            {
                self.and_group_indents.insert(token.span.start, indent);
            }
        }
        match token.kind {
            TokenKind::LeftParen
            | TokenKind::LeftBracket
            | TokenKind::LeftList
            | TokenKind::LeftBrace => self.delimiters.push(Delimiter {
                indent,
                levels: self.levels.len(),
                end: self.closing[&token.span.start],
            }),
            TokenKind::RightParen
            | TokenKind::RightBracket
            | TokenKind::RightList
            | TokenKind::RightBrace => {
                if let Some(delimiter) = self.delimiters.pop() {
                    self.levels.truncate(delimiter.levels);
                }
            }
            _ => {}
        }
    }
}

/// The starts of the `:` of the type tests `:? T` (A24): a `:` directly followed by `?` inside a
/// type test pattern, before its type.
fn type_test_colons(
    tokens: &[crate::lexer::TokenWithTrivia],
    patterns: &BTreeMap<usize, usize>,
) -> BTreeSet<usize> {
    if patterns.is_empty() {
        return BTreeSet::new();
    }
    tokens
        .windows(2)
        .filter(|pair| {
            let (colon, question) = (&pair[0].token, &pair[1].token);
            colon.kind == TokenKind::Colon
                && question.kind == TokenKind::Question
                && colon.span.end == question.span.start
                && patterns
                    .range(..=colon.span.start)
                    .next_back()
                    .is_some_and(|(_, ty)| colon.span.start < *ty)
        })
        .map(|pair| pair[0].token.span.start)
        .collect()
}

fn generic_tokens(tokens: &[crate::lexer::TokenWithTrivia], hints: &mut Hints) -> Vec<bool> {
    hints.types.sort_by_key(|span| span.start);
    hints.const_exprs.sort_by_key(|span| span.start);
    let mut types = hints.types.iter().peekable();
    let mut const_exprs = hints.const_exprs.iter().peekable();
    let mut type_end = 0;
    let mut const_end = 0;
    let mut depth = 0usize;
    tokens
        .iter()
        .enumerate()
        .map(|(index, retained)| {
            let token = &retained.token;
            while types
                .peek()
                .is_some_and(|span| span.start <= token.span.start)
            {
                type_end = type_end.max(types.next().unwrap().end);
            }
            while const_exprs
                .peek()
                .is_some_and(|span| span.start <= token.span.start)
            {
                const_end = const_end.max(const_exprs.next().unwrap().end);
            }
            if token.span.start < const_end {
                return false;
            }
            if token.kind == TokenKind::DotDot && token.span.start < type_end {
                // `[T..]` keeps its range marker next to the element type.
                true
            } else if token.kind == TokenKind::Less
                && (token.span.start < type_end
                    || index > 0
                        && (hints
                            .type_headers
                            .contains(&tokens[index - 1].token.span.end)
                            || tokens[index - 1].token.kind == TokenKind::DoubleColon
                                && hints
                                    .turbofish
                                    .contains(&tokens[index - 1].token.span.start))
                    || tokens
                        .get(index + 1)
                        .is_some_and(|t| hints.first_type_params.contains(&t.token.span.start))
                    || (tokens
                        .get(index + 1)
                        .is_some_and(|t| t.token.kind == TokenKind::Const)
                        && tokens.get(index + 2).is_some_and(|t| {
                            hints.first_type_params.contains(&t.token.span.start)
                        })))
            {
                depth += 1;
                true
            } else if depth > 0 {
                let closing = match token.kind {
                    TokenKind::Greater | TokenKind::GreaterEqual => 1,
                    TokenKind::DoubleGreater => 2,
                    TokenKind::TripleGreater | TokenKind::TripleGreaterEqual => 3,
                    _ => 0,
                };
                depth = depth.saturating_sub(closing);
                closing != 0
            } else {
                false
            }
        })
        .collect()
}

fn spacing(
    previous: &Token,
    current: &Token,
    previous_generic: bool,
    current_generic: bool,
    hints: &Hints,
) -> &'static str {
    use TokenKind::*;
    let separated = if previous.span.end < current.span.start {
        " "
    } else {
        ""
    };
    if matches!(current.kind, Dot) || matches!(previous.kind, Dot) {
        return separated;
    }
    if matches!(current.kind, PathSep) || matches!(previous.kind, PathSep) {
        return "";
    }
    if current.kind == DoubleColon && hints.turbofish.contains(&current.span.start) {
        return "";
    }
    if (current.kind == Question && hints.optional_chains.contains(&current.span.start))
        || (previous.kind == Question && hints.optional_chains.contains(&previous.span.start))
        || (current.kind == At && hints.postfix_ats.contains(&current.span.start))
        || (previous.kind == At && hints.postfix_ats.contains(&previous.span.start))
    {
        return "";
    }
    // A type test `:? T` (A24): one space before its `:` except after an opening bracket or a
    // lambda's `\`, none between `:` and `?`, and one after the `?`.
    if current.kind == Colon && hints.type_tests.contains(&current.span.start) {
        return if matches!(
            previous.kind,
            LeftParen | LeftBracket | LeftList | Backslash
        ) {
            ""
        } else {
            " "
        };
    }
    if previous.kind == Colon && hints.type_tests.contains(&previous.span.start) {
        return "";
    }
    // M01: the `:` before the base of an `extern class`, with a space on both sides.
    if current.kind == Colon && hints.objc_headers.contains(&previous.span.end) {
        return " ";
    }
    if previous.kind == Question
        && previous
            .span
            .start
            .checked_sub(1)
            .is_some_and(|colon| hints.type_tests.contains(&colon))
    {
        return " ";
    }
    // A hole's expression sits directly between the braces of `$"a{x}b"`, except when it begins
    // with `{`, which needs a space so it is not read as an escaped `{{` (GC38).
    if matches!(current.kind, InterpolationMiddle(_) | InterpolationEnd(_))
        || matches!(
            previous.kind,
            InterpolationStart(_) | InterpolationMiddle(_)
        )
    {
        return if matches!(
            previous.kind,
            InterpolationStart(_) | InterpolationMiddle(_)
        ) && current.kind == LeftBrace
        {
            " "
        } else {
            ""
        };
    }
    if matches!(
        current.kind,
        Comma | Semicolon | Colon | RightParen | RightBracket | RightList
    ) || matches!(
        previous.kind,
        LeftParen | LeftBracket | LeftList | Backslash
    ) {
        return "";
    }
    if current.kind == RightBrace {
        return if previous.kind == LeftBrace { "" } else { " " };
    }
    if matches!(current.kind, LeftParen | LeftBracket)
        && hints.postfix_opens.contains(&current.span.start)
    {
        return "";
    }
    if matches!(current.kind, LeftParen | LeftBracket | LeftList)
        && ((previous_generic && previous.kind == Greater)
            || matches!(
                previous.kind,
                Ident(_)
                    | To
                    | Downto
                    | Integer(_)
                    | Float(_)
                    | String(_)
                    | ByteString(_)
                    | InterpolationEnd(_)
                    | Char(_)
                    | Utf8Char(_)
                    | True
                    | False
                    | Dollar
                    | RightParen
                    | RightBracket
                    | RightList
                    | RightBrace
            ))
    {
        return separated;
    }
    if current.kind == Bang
        && !hints.prefixes.contains(&current.span.start)
        && (matches!(previous.kind, Let | And | Do | Return | Yield | Match)
            || matches!(&previous.kind, Ident(name) if name == "use"))
    {
        return "";
    }
    if previous.kind == DotDot && hints.prefixes.contains(&previous.span.start) {
        return "";
    }
    if hints.prefixes.contains(&previous.span.start)
        && matches!(
            previous.kind,
            Minus | Plus | Ampersand | Star | DoubleStar | Bang | Tilde | TripleTilde | Caret
        )
    {
        return if matches!(previous.kind, Minus | Plus)
            || (previous.kind == Tilde && current.kind == Tilde)
        {
            separated
        } else if current.kind == Mut {
            " "
        } else {
            ""
        };
    }
    if current_generic || previous_generic && previous.kind == Less {
        return "";
    }
    if matches!(previous.kind, At | Hash | Question) {
        return separated;
    }
    " "
}

#[derive(Default)]
struct Canonical {
    generated: BTreeMap<String, String>,
    hints: Hints,
}

impl Canonical {
    fn doc(doc: &mut Option<Documentation>) {
        if let Some(doc) = doc {
            doc.span = Span::default();
        }
    }

    fn ident(&mut self, name: &mut Ident) {
        name.span = Span::default();
        if name.provenance == Provenance::Generated {
            let next = self.generated.len();
            name.text = self
                .generated
                .entry(name.text.clone())
                .or_insert_with(|| format!("$generated{next}"))
                .clone();
        }
    }

    fn parameter(&mut self, parameter: &mut Parameter) {
        self.ident(&mut parameter.name);
        self.ty(&mut parameter.ty);
        if let Some(json) = &mut parameter.json {
            json.span = Span::default();
        }
        if let Some((_, span)) = &mut parameter.bits {
            *span = Span::default();
        }
    }

    fn constraints(&mut self, constraints: &mut [ConstraintExpr]) {
        for constraint in constraints {
            match &mut constraint.name {
                ConstraintName::Class(name) | ConstraintName::Function(name, None) => {
                    self.hints.type_headers.insert(name.span.end);
                    self.ident(name);
                }
                ConstraintName::Function(name, Some(ty)) => {
                    self.ident(name);
                    self.ty(ty);
                }
            }
            self.ty(&mut constraint.ty);
            for arg in &mut constraint.extra_args {
                self.ty(arg);
            }
        }
    }

    fn ty(&mut self, ty: &mut TypeExpr) {
        if let TypeExprKind::ConstExpr(expr) = &mut ty.kind {
            self.hints.const_exprs.push(ty.span);
            ty.span = Span::default();
            self.expression(expr);
            return;
        }
        self.hints.types.push(ty.span);
        if matches!(
            ty.kind,
            TypeExprKind::Reference(..)
                | TypeExprKind::Own(..)
                | TypeExprKind::Mut(..)
                | TypeExprKind::Pure(..)
        ) {
            self.hints.prefixes.insert(ty.span.start);
        }
        ty.span = Span::default();
        match &mut ty.kind {
            TypeExprKind::Regions(inner, regions) => {
                self.ty(inner);
                for region in regions {
                    self.ident(region);
                }
            }
            TypeExprKind::Quantified(regions, inner) => {
                for region in regions {
                    self.ident(region);
                }
                self.ty(inner);
            }
            TypeExprKind::Apply(name, arguments) => {
                self.ident(name);
                for argument in arguments {
                    self.ty(argument);
                }
            }
            TypeExprKind::Array(inner)
            | TypeExprKind::ArrayView(inner)
            | TypeExprKind::List(inner)
            | TypeExprKind::Own(inner)
            | TypeExprKind::Mut(inner)
            | TypeExprKind::Pure(inner)
            | TypeExprKind::Reference(inner, _) => self.ty(inner),
            TypeExprKind::Tuple(elements) => {
                for element in elements {
                    self.ty(element);
                }
            }
            TypeExprKind::AnonymousUnion(members) => {
                for member in members {
                    self.ty(member);
                }
            }
            TypeExprKind::FixedArray(element, length) => {
                self.ty(element);
                self.ty(length);
            }
            TypeExprKind::Function(parameters, result) => {
                for parameter in parameters {
                    self.ty(parameter);
                }
                self.ty(result);
            }
            TypeExprKind::Dyn(dyn_type) => {
                for class in &mut dyn_type.classes {
                    self.ident(class);
                }
            }
            TypeExprKind::Refined(refined) => {
                self.ident(&mut refined.binder);
                self.ty(&mut refined.base);
                self.hints.const_exprs.push(refined.predicate.span);
                self.expression(&mut refined.predicate);
            }
            TypeExprKind::Named(_)
            | TypeExprKind::Variable(_)
            | TypeExprKind::Length(_)
            | TypeExprKind::ConstExpr(_) => {}
        }
    }

    fn expression(&mut self, expression: &mut Expr) {
        self.hints
            .ends
            .entry(expression.span.start)
            .and_modify(|end| *end = (*end).max(expression.span.end))
            .or_insert(expression.span.end);
        if let ExprKind::Call(callee, _) = &expression.kind {
            self.hints.postfix_opens.insert(callee.span.end);
        }
        if let ExprKind::Index(value, _)
        | ExprKind::Slice { value, .. }
        | ExprKind::MultiIndex { value, .. } = &expression.kind
        {
            self.hints.postfix_opens.insert(value.span.end);
        }
        if let ExprKind::If {
            condition,
            then_branch,
            else_branch,
        } = &expression.kind
        {
            self.hints
                .heads
                .insert(expression.span.start, condition.span.start);
            self.hints
                .body_owners
                .insert(then_branch.span.start, expression.span.start);
            // An else-less `if` synthesizes a `unit` else branch with `then_branch.span`; it owns
            // no `else` or `elif` token and must not overwrite an enclosing `if`'s `else_owners`.
            if else_branch.span.start > then_branch.span.start {
                self.hints.else_owners.insert(
                    then_branch.span.start,
                    (else_branch.span.start, expression.span.start),
                );
                self.hints
                    .body_owners
                    .insert(else_branch.span.start, expression.span.start);
            }
        }
        if let ExprKind::IfLet(if_let) = &expression.kind {
            self.hints
                .heads
                .insert(expression.span.start, if_let.pattern.span.start);
            self.hints
                .body_owners
                .insert(if_let.then_branch.span.start, expression.span.start);
            if if_let.has_else {
                self.hints.else_owners.insert(
                    if_let.then_branch.span.start,
                    (if_let.else_branch.span.start, expression.span.start),
                );
                self.hints
                    .body_owners
                    .insert(if_let.else_branch.span.start, expression.span.start);
            }
        }
        if let ExprKind::Match { value, arms, .. } = &expression.kind {
            self.hints
                .heads
                .insert(expression.span.start, value.span.start);
            if let Some(first) = arms.first() {
                for arm in arms {
                    self.hints
                        .arm_owners
                        .insert(arm.pattern.span.start, expression.span.start);
                    self.hints
                        .arm_first
                        .insert(arm.span.start, (first.span.start, expression.span.end));
                }
            }
        }
        if let ExprKind::Try(handled) = &expression.kind
            && let Some(first) = handled.arms.first()
        {
            for arm in &handled.arms {
                self.hints
                    .arm_first
                    .insert(arm.span.start, (first.span.start, expression.span.end));
            }
        }
        // A select's arms line up like a match's (TZ04); an arm starts at its head word.
        if let ExprKind::Select(arms) = &expression.kind {
            if let Some(first) = arms.first() {
                for arm in arms {
                    self.hints
                        .arm_owners
                        .insert(arm.span.start, expression.span.start);
                    self.hints
                        .arm_first
                        .insert(arm.span.start, (first.span.start, expression.span.end));
                }
            }
        }
        if matches!(
            expression.kind,
            ExprKind::Unary(..)
                | ExprKind::Borrow(..)
                | ExprKind::Dereference(..)
                | ExprKind::FromEnd(_)
                | ExprKind::Slice {
                    mutable: Some(_),
                    ..
                }
                | ExprKind::MultiIndex {
                    borrow: Some(_),
                    ..
                }
        ) {
            self.hints.prefixes.insert(expression.span.start);
        }
        expression.span = Span::default();
        expression.depth = 0;
        use ExprKind::*;
        match &mut expression.kind {
            Name(name) | QualifiedFunction(name) => self.ident(name),
            TypeFunction(receiver, member) => {
                self.ident(receiver);
                self.ident(member);
            }
            TypeApply(callee, arguments) => {
                self.hints.turbofish.insert(callee.span.end);
                self.expression(callee);
                for argument in arguments.iter_mut() {
                    self.ty(argument);
                }
            }
            Block { bindings, result } => {
                for binding in bindings {
                    self.binding(binding);
                }
                self.expression(result);
            }
            NewArray(ty, length, initialize) | NewList(ty, length, initialize) => {
                self.ty(ty);
                self.expression(length);
                self.expression(initialize);
            }
            Cast(value, ty) => {
                self.ty(ty);
                self.expression(value);
            }
            For {
                pattern,
                source,
                body,
            } => {
                self.pattern(pattern);
                self.expression(source);
                self.expression(body);
            }
            Match { value, arms, .. } => {
                self.expression(value);
                for arm in arms {
                    arm.span = Span::default();
                    self.pattern(&mut arm.pattern);
                    if let Some(guard) = &mut arm.guard {
                        self.expression(guard);
                    }
                    self.expression(&mut arm.body);
                }
            }
            Select(arms) => {
                for arm in arms {
                    arm.span = Span::default();
                    if let SelectHead::Recv { name, .. } = &mut arm.head {
                        self.ident(name);
                    }
                    for expression in arm.expressions_mut() {
                        self.expression(expression);
                    }
                }
            }
            Try(handled) => {
                self.expression(&mut handled.body);
                for arm in &mut handled.arms {
                    arm.span = Span::default();
                    self.pattern(&mut arm.pattern);
                    if let Some(guard) = &mut arm.guard {
                        self.expression(guard);
                    }
                    self.expression(&mut arm.body);
                }
                if let Some(finally) = &mut handled.finally {
                    self.expression(finally);
                }
            }
            Record { name, fields } => {
                self.ident(name);
                for field in fields {
                    self.ident(&mut field.name);
                    self.expression(&mut field.value);
                }
            }
            RecordUpdate { base, fields } => {
                self.expression(base);
                for field in fields {
                    self.ident(&mut field.name);
                    self.expression(&mut field.value);
                }
            }
            Computation(name, body) => {
                self.ident(name);
                self.computation(body);
            }
            Lambda(parameters, body) => {
                for (name, _) in parameters {
                    self.ident(name);
                }
                self.expression(body);
            }
            Field(value, name) => {
                self.expression(value);
                self.ident(name);
            }
            OptionalField(value, name) => {
                self.hints.optional_chains.insert(value.span.end);
                self.expression(value);
                self.ident(name);
            }
            OptionalIndex(value, key) => {
                self.hints.optional_chains.insert(value.span.end);
                self.expression(value);
                self.expression(key);
            }
            PostfixAt(key, container) => {
                self.hints.postfix_ats.insert(key.span.end);
                self.expression(key);
                self.expression(container);
            }
            OptionalPostfixAt(key, container) => {
                self.hints.optional_chains.insert(key.span.end);
                self.hints.postfix_ats.insert(key.span.end + 1);
                self.expression(key);
                self.expression(container);
            }
            OptionalPipe(value, body) => {
                self.expression(value);
                self.expression(body);
            }
            ArenaCyclic(cyclic) => {
                self.expression(&mut cyclic.arena);
                for (name, ann, value) in &mut cyclic.bindings {
                    self.ident(name);
                    if let Some(ty) = ann {
                        self.ty(ty);
                    }
                    self.expression(value);
                }
                if let Some(result) = &mut cyclic.result {
                    self.expression(result);
                }
            }
            Unary(_, value)
            | Routine(value)
            | ComputationBoundary(value)
            | Checked(value)
            | NewLiteral(value)
            | Borrow(value, ..)
            | Dereference(value, _)
            | FromEnd(value) => self.expression(value),
            Return(value) => {
                if let Some(value) = value {
                    self.expression(value);
                }
            }
            Binary(_, left, right)
            | Index(left, right)
            | Assign(left, right)
            | While {
                condition: left,
                body: right,
            } => {
                self.expression(left);
                self.expression(right);
            }
            CompoundAssign {
                op_span,
                target,
                value,
                ..
            } => {
                *op_span = Span::default();
                self.expression(target);
                self.expression(value);
            }
            Call(callee, arguments) => {
                self.expression(callee);
                for argument in arguments {
                    self.expression(argument);
                }
            }
            If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expression(condition);
                self.expression(then_branch);
                self.expression(else_branch);
            }
            IfLet(if_let) => {
                self.pattern(&mut if_let.pattern);
                self.expression(&mut if_let.value);
                if let Some(guard) = &mut if_let.guard {
                    self.expression(guard);
                }
                self.expression(&mut if_let.then_branch);
                self.expression(&mut if_let.else_branch);
            }
            WhileLet(while_let) => {
                self.pattern(&mut while_let.pattern);
                self.expression(&mut while_let.value);
                if let Some(guard) = &mut while_let.guard {
                    self.expression(guard);
                }
                self.expression(&mut while_let.body);
            }
            Range {
                start,
                step,
                finish,
                ..
            } => {
                self.expression(start);
                if let Some(step) = step {
                    self.expression(step);
                }
                self.expression(finish);
            }
            Slice { value, range, .. } => {
                self.expression(value);
                for bound in range
                    .start
                    .iter_mut()
                    .chain(range.end.iter_mut())
                    .chain(range.step.iter_mut())
                {
                    self.expression(bound);
                }
            }
            MultiIndex { value, keys, .. } => {
                self.expression(value);
                for key in keys {
                    match key {
                        IndexComponent::Expr(expr) => self.expression(expr),
                        IndexComponent::Range(range) => {
                            for bound in range
                                .start
                                .iter_mut()
                                .chain(range.end.iter_mut())
                                .chain(range.step.iter_mut())
                            {
                                self.expression(bound);
                            }
                        }
                        IndexComponent::Whole(span) => *span = Span::default(),
                    }
                }
            }
            Array(values) | List(values) | Tuple(values) => {
                for value in values {
                    self.expression(value);
                }
            }
            Interpolated(interpolation) => {
                for hole in &mut interpolation.holes {
                    if let Some(spec) = &mut hole.spec {
                        spec.span = Span::default();
                    }
                    self.expression(&mut hole.value);
                }
            }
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
            | DynDispatch { .. } => {}
            Hole(name) => {
                if let Some(name) = name {
                    self.ident(name);
                }
            }
        }
    }

    fn pattern(&mut self, pattern: &mut Pattern) {
        if let PatternKind::TypeTest(ty, _, span) = &pattern.kind {
            self.hints
                .type_test_patterns
                .insert(span.start, ty.span.start);
        }
        pattern.span = Span::default();
        pattern.depth = 0;
        use PatternKind::*;
        match &mut pattern.kind {
            Binding(name) => self.ident(name),
            Annotated(pattern, ty) => {
                self.ty(ty);
                self.pattern(pattern);
            }
            Record(name, fields) => {
                if let Some(name) = name {
                    self.ident(name);
                }
                for field in fields {
                    self.ident(&mut field.name);
                    self.pattern(&mut field.pattern);
                }
            }
            Apply(name, patterns) => {
                self.ident(name);
                for pattern in patterns {
                    self.pattern(pattern);
                }
            }
            Tuple(patterns) | Array(patterns) | List(patterns) => {
                for pattern in patterns {
                    self.pattern(pattern);
                }
            }
            ArrayRest(rest_pat) => {
                self.hints.prefixes.insert(rest_pat.dotdot_span.start);
                rest_pat.dotdot_span = Span::default();
                for pattern in &mut rest_pat.prefix {
                    self.pattern(pattern);
                }
                if let Some(rest) = &mut rest_pat.rest {
                    self.ident(rest);
                }
                for pattern in &mut rest_pat.suffix {
                    self.pattern(pattern);
                }
            }
            Cons(left, right) | Or(left, right) | And(left, right) => {
                self.pattern(left);
                self.pattern(right);
            }
            As(pattern, name) => {
                self.pattern(pattern);
                self.ident(name);
            }
            Argument(value, alternative) => {
                self.expression(value);
                if let Some(alternative) = alternative {
                    self.pattern(alternative);
                }
            }
            Literal(value) => self.expression(value),
            TypeTest(ty, binder, span) => {
                *span = Span::default();
                self.ty(ty);
                if let Some(binder) = binder {
                    self.ident(binder);
                }
            }
            Wildcard => {}
        }
    }

    fn binding(&mut self, binding: &mut Binding) {
        if binding.recursion == Recursion::And {
            self.hints.group_names.insert(binding.name.span.start);
        }
        if let Some(let_else) = &binding.else_branch {
            let pattern_start = binding
                .pattern
                .as_deref()
                .map_or(binding.name.span.start, |(pattern, _)| pattern.span.start);
            let end = let_else.body.span.end;
            self.hints
                .ends
                .entry(let_else.let_span.start)
                .and_modify(|existing| *existing = (*existing).max(end))
                .or_insert(end);
            self.hints
                .heads
                .insert(let_else.let_span.start, pattern_start);
            self.hints.else_owners.insert(
                binding.value.span.end,
                (let_else.body.span.start, let_else.let_span.start),
            );
            self.hints
                .body_owners
                .insert(let_else.body.span.start, let_else.let_span.start);
        }
        if let Some((pattern, _)) = binding.pattern.as_deref_mut() {
            binding.name.span = Span::default();
            binding.name.text.clear();
            self.pattern(pattern);
        } else {
            self.ident(&mut binding.name);
        }
        if let Some(ty) = &mut binding.annotation {
            // A statement's implicit `unit` annotation spans the statement, which is no type text.
            let statement = matches!(&ty.kind, TypeExprKind::Named(name) if name == "unit")
                && ty.span == binding.value.span;
            let types = self.hints.types.len();
            self.ty(ty);
            if statement {
                self.hints.types.truncate(types);
            }
        }
        self.expression(&mut binding.value);
        if let Some(let_else) = &mut binding.else_branch {
            let_else.let_span = Span::default();
            self.expression(&mut let_else.body);
        }
    }

    fn computation(&mut self, block: &mut ComputationBlock) {
        if let Some(first) = block.statements.first() {
            self.hints.ends.insert(first.span.start, block.span.end);
        }
        for statement in &block.statements {
            if let ComputationStatementKind::Match(_, arms) = &statement.kind
                && let Some(first) = arms.first()
            {
                for arm in arms {
                    self.hints
                        .arm_first
                        .insert(arm.span.start, (first.span.start, statement.span.end));
                }
            }
            if let ComputationStatementKind::If(condition, yes, Some(no)) = &statement.kind {
                self.hints
                    .heads
                    .insert(statement.span.start, condition.span.start);
                self.hints
                    .ends
                    .insert(statement.span.start, statement.span.end);
                self.hints
                    .else_owners
                    .insert(yes.span.end, (no.span.start, statement.span.start));
            }
            if let ComputationStatementKind::IfLet(if_let) = &statement.kind
                && let Some(no) = &if_let.else_branch
            {
                self.hints
                    .heads
                    .insert(statement.span.start, if_let.pattern.span.start);
                self.hints
                    .ends
                    .insert(statement.span.start, statement.span.end);
                self.hints.else_owners.insert(
                    if_let.then_branch.span.end,
                    (no.span.start, statement.span.start),
                );
            }
        }
        block.span = Span::default();
        block.depth = 0;
        use ComputationStatementKind::*;
        for statement in &mut block.statements {
            if matches!(statement.kind, ComputationStatementKind::LetAnd(_)) {
                self.hints
                    .and_groups
                    .insert(statement.span.start, statement.span.end);
            }
            statement.span = Span::default();
            match &mut statement.kind {
                Match(value, arms) => {
                    self.expression(value);
                    for arm in arms {
                        self.pattern(&mut arm.pattern);
                        if let Some(guard) = &mut arm.guard {
                            self.expression(guard);
                        }
                        self.computation(&mut arm.body);
                        arm.span = Span::default();
                    }
                }
                Let(binding, _) => self.binding(binding),
                LetAnd(bindings) => {
                    for binding in bindings {
                        self.binding(binding);
                    }
                }
                Do(value) | Operation(_, value) | Expression(value) => self.expression(value),
                If(condition, yes, no) => {
                    self.expression(condition);
                    self.computation(yes);
                    if let Some(no) = no {
                        self.computation(no);
                    }
                }
                IfLet(if_let) => {
                    self.pattern(&mut if_let.pattern);
                    self.expression(&mut if_let.value);
                    if let Some(guard) = &mut if_let.guard {
                        self.expression(guard);
                    }
                    self.computation(&mut if_let.then_branch);
                    if let Some(no) = &mut if_let.else_branch {
                        self.computation(no);
                    }
                }
                For(pattern, source, body) => {
                    self.pattern(pattern);
                    self.expression(source);
                    self.computation(body);
                }
                While(condition, body) => {
                    self.expression(condition);
                    self.computation(body);
                }
                WhileLet(while_let) => {
                    self.pattern(&mut while_let.pattern);
                    self.expression(&mut while_let.value);
                    if let Some(guard) = &mut while_let.guard {
                        self.expression(guard);
                    }
                    self.computation(&mut while_let.body);
                }
            }
        }
    }
}
