use crate::diagnostic::{Diagnostic, DiagnosticKind, MAX_UNIQUE_DIAGNOSTICS, Span};
use crate::syntax::{
    Edition, FormatAlign, FormatKind, FormatSpec, InterpolationPiece, MAX_FORMAT_FIELD,
    MAX_SOURCE_BYTES, StringLiteral, Token, TokenKind,
};

/// Words that an edition after the first starts to reserve, with the first edition that
/// reserves each (G19). A source of an earlier edition reads the word as an identifier. A
/// word that a later change reserves is added to the `match` in `Lexer::identifier` and here.
pub const EDITION_KEYWORDS: &[(&str, Edition)] = &[];

/// Whether `word`, if it is a keyword, is reserved in `edition`: it is unless `gated` lists it
/// with a later edition.
fn reserved_in(word: &str, edition: Edition, gated: &[(&str, Edition)]) -> bool {
    !gated
        .iter()
        .any(|(gated, since)| *gated == word && *since > edition)
}

/// The type suffix of a numeric literal as written (A22): what follows its radix prefix, digits,
/// fraction and exponent, scanned as `Lexer::number` scans them. `0x1Ful` has `ul`; `0xFFf` has
/// none, since `f` is a hexadecimal digit.
pub(crate) fn numeric_suffix(text: &str) -> &str {
    let bytes = text.as_bytes();
    let (radix, mut at) = if text.starts_with("0x") || text.starts_with("0X") {
        (16, 2)
    } else if text.starts_with("0b") || text.starts_with("0B") {
        (2, 2)
    } else {
        (10, 0)
    };
    let digits = |at: &mut usize| {
        while bytes
            .get(*at)
            .is_some_and(|byte| *byte == b'_' || (*byte as char).is_digit(radix))
        {
            *at += 1;
        }
    };
    digits(&mut at);
    if radix == 16
        && at > 3
        && bytes.get(at - 1) == Some(&b'b')
        && bytes.get(at - 2).is_some_and(u8::is_ascii_hexdigit)
        && &text[at..] == "yte"
    {
        at -= 1;
    }
    if radix == 10 {
        if bytes.get(at) == Some(&b'.') && bytes.get(at + 1).is_some_and(u8::is_ascii_digit) {
            at += 1;
            digits(&mut at);
        }
        if matches!(bytes.get(at), Some(b'e' | b'E'))
            && bytes
                .get(at + 1)
                .is_some_and(|byte| byte.is_ascii_digit() || matches!(byte, b'+' | b'-'))
        {
            at += 1;
            if matches!(bytes.get(at), Some(b'+' | b'-')) {
                at += 1;
            }
            digits(&mut at);
        }
    }
    &text[at..]
}

pub fn lex(source: &str, edition: Edition) -> Result<Vec<Token>, Diagnostic> {
    let (tokens, diagnostics) = tokenize(source, false, edition, EDITION_KEYWORDS);
    diagnostics.into_iter().next().map_or(Ok(tokens), Err)
}

pub fn lex_all(source: &str, edition: Edition) -> (Vec<Token>, Vec<Diagnostic>) {
    tokenize(source, true, edition, EDITION_KEYWORDS)
}

/// Lexes only the leading `namespace` path (and, when `include_usings` is true, following
/// `[@cfg(...)] using` lines), stopping at the first token outside the header.
pub(crate) fn lex_header(source: &str, edition: Edition, include_usings: bool) -> Vec<Token> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Start,
        PathIdent { prev_end: usize },
        AfterPathIdent { prev_end: usize },
        AfterSep { prev_end: usize },
        ExpectCfg,
        ExpectCfgOpen,
        InCfg { depth: usize },
        AfterCfg,
    }
    let broken = |from: usize, to: usize| source[from..to].contains(['\n', '\r']);
    let mut lexer = Lexer {
        source,
        position: content_start(source),
        holes: Vec::new(),
        edition,
        gated: EDITION_KEYWORDS,
    };
    let mut tokens = Vec::new();
    let mut state = State::Start;
    while lexer.position < lexer.source.len() {
        let Ok(next) = lexer.token() else {
            break;
        };
        let Some(token) = next else {
            continue;
        };
        match state {
            State::Start => match &token.kind {
                TokenKind::Ident(word) if word == "namespace" => {
                    let prev_end = token.span.end;
                    tokens.push(token);
                    state = State::PathIdent { prev_end };
                }
                TokenKind::Ident(word) if include_usings && word == "using" => {
                    let prev_end = token.span.end;
                    tokens.push(token);
                    state = State::PathIdent { prev_end };
                }
                TokenKind::At if include_usings => {
                    tokens.push(token);
                    state = State::ExpectCfg;
                }
                _ => break,
            },
            State::AfterCfg => match &token.kind {
                TokenKind::Ident(word) if include_usings && word == "using" => {
                    let prev_end = token.span.end;
                    tokens.push(token);
                    state = State::PathIdent { prev_end };
                }
                TokenKind::At if include_usings => {
                    tokens.push(token);
                    state = State::ExpectCfg;
                }
                _ => break,
            },
            State::PathIdent { prev_end } => {
                if matches!(token.kind, TokenKind::Ident(_)) && !broken(prev_end, token.span.start)
                {
                    let prev_end = token.span.end;
                    tokens.push(token);
                    state = State::AfterPathIdent { prev_end };
                } else {
                    break;
                }
            }
            State::AfterPathIdent { prev_end } => {
                if token.kind == TokenKind::DoubleColon && prev_end == token.span.start {
                    let prev_end = token.span.end;
                    tokens.push(token);
                    state = State::AfterSep { prev_end };
                } else if include_usings {
                    match &token.kind {
                        TokenKind::Ident(word) if word == "using" => {
                            let prev_end = token.span.end;
                            tokens.push(token);
                            state = State::PathIdent { prev_end };
                        }
                        TokenKind::At => {
                            tokens.push(token);
                            state = State::ExpectCfg;
                        }
                        _ => break,
                    }
                } else {
                    break;
                }
            }
            State::AfterSep { prev_end } => {
                if matches!(token.kind, TokenKind::Ident(_)) && prev_end == token.span.start {
                    let prev_end = token.span.end;
                    tokens.push(token);
                    state = State::AfterPathIdent { prev_end };
                } else {
                    tokens.pop();
                    break;
                }
            }
            State::ExpectCfg => {
                if matches!(&token.kind, TokenKind::Ident(word) if word == "cfg") {
                    tokens.push(token);
                    state = State::ExpectCfgOpen;
                } else {
                    break;
                }
            }
            State::ExpectCfgOpen => {
                if token.kind == TokenKind::LeftParen {
                    tokens.push(token);
                    state = State::InCfg { depth: 1 };
                } else {
                    break;
                }
            }
            State::InCfg { mut depth } => {
                match token.kind {
                    TokenKind::LeftParen => depth += 1,
                    TokenKind::RightParen => depth -= 1,
                    _ => {}
                }
                tokens.push(token);
                state = if depth == 0 {
                    State::AfterCfg
                } else {
                    State::InCfg { depth }
                };
            }
        }
    }
    if matches!(state, State::AfterSep { .. }) {
        tokens.pop();
    }
    mark_paths(&mut tokens, source);
    tokens
}

/// The length of the interpreter line that starts with `#!` at byte 0, as in
/// `#!/usr/bin/env tsuzuri script`, or 0. The lexer skips it like a line comment
/// and keeps the line break, so every later position stays the same. A `#` can
/// never begin a program, so no other program changes meaning.
pub fn shebang_length(source: &str) -> usize {
    if !source.starts_with("#!") {
        return 0;
    }
    let end = source.find('\n').unwrap_or(source.len());
    if source[..end].ends_with('\r') {
        end - 1
    } else {
        end
    }
}

/// Where the first token can start: after a byte order mark or a `#!` line.
fn content_start(source: &str) -> usize {
    if source.starts_with('\u{feff}') {
        3
    } else {
        shebang_length(source)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriviaKind {
    Whitespace,
    Newline,
    LineComment,
    BlockComment,
}

#[derive(Clone, Debug)]
pub struct Trivia {
    pub kind: TriviaKind,
    pub text: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TokenWithTrivia {
    pub token: Token,
    pub leading: Vec<Trivia>,
}

pub fn lex_with_trivia(source: &str, edition: Edition) -> Result<Vec<TokenWithTrivia>, Diagnostic> {
    let tokens = lex(source, edition)?;
    let mut scanner = Lexer {
        source,
        position: content_start(source),
        holes: Vec::new(),
        edition,
        gated: EDITION_KEYWORDS,
    };
    let mut result = Vec::with_capacity(tokens.len());
    for token in tokens {
        let mut leading = Vec::new();
        while scanner.position < token.span.start {
            let start = scanner.position;
            let kind = if scanner.rest().starts_with("/*") {
                scanner.comment()?;
                TriviaKind::BlockComment
            } else if scanner.rest().starts_with("//") {
                scanner.position = source[start..]
                    .find('\n')
                    .map_or(source.len(), |offset| start + offset);
                if scanner.position < source.len()
                    && source.as_bytes()[scanner.position - 1] == b'\r'
                {
                    scanner.position -= 1;
                }
                TriviaKind::LineComment
            } else if scanner.rest().starts_with("\r\n") {
                scanner.position += 2;
                TriviaKind::Newline
            } else if scanner.rest().starts_with(['\r', '\n']) {
                scanner.position += 1;
                TriviaKind::Newline
            } else {
                while scanner.position < token.span.start
                    && source.as_bytes()[scanner.position].is_ascii_whitespace()
                    && !matches!(source.as_bytes()[scanner.position], b'\r' | b'\n')
                {
                    scanner.position += 1;
                }
                TriviaKind::Whitespace
            };
            leading.push(Trivia {
                kind,
                text: source[start..scanner.position].to_owned(),
                span: Span::new(start, scanner.position),
            });
        }
        scanner.position = token.span.end;
        result.push(TokenWithTrivia { token, leading });
    }
    Ok(result)
}

fn tokenize(
    source: &str,
    recovering: bool,
    edition: Edition,
    gated: &'static [(&'static str, Edition)],
) -> (Vec<Token>, Vec<Diagnostic>) {
    if source.len() > MAX_SOURCE_BYTES {
        return (
            Vec::new(),
            vec![Diagnostic::of(
                DiagnosticKind::SourceTooLarge,
                format!("source exceeds the {MAX_SOURCE_BYTES}-byte limit; split the program"),
                Span::default(),
            )],
        );
    }
    Lexer {
        source,
        position: content_start(source),
        holes: Vec::new(),
        edition,
        gated,
    }
    .tokens(recovering)
}

/// Turns the `::` of namespace paths such as `Sample::Shape.area` into
/// `PathSep`: a `::` without spaces between two identifiers, in a chain that
/// ends with a capitalized module name or follows `namespace` or `using` at
/// the start of a line. The `::` after a declaration's name still annotates
/// its type, and `head::tail` stays a list pattern.
fn mark_paths(tokens: &mut [Token], source: &str) {
    let segment = |token: &Token| matches!(&token.kind, TokenKind::Ident(name) if name != "_");
    let joins = |tokens: &[Token], at: usize| {
        tokens[at].kind == TokenKind::DoubleColon
            && segment(&tokens[at - 1])
            && tokens.get(at + 1).is_some_and(segment)
            && tokens[at - 1].span.end == tokens[at].span.start
            && tokens[at].span.end == tokens[at + 1].span.start
    };
    let mut at = 1;
    while at + 1 < tokens.len() {
        let declared = at >= 2
            && matches!(
                tokens[at - 2].kind,
                TokenKind::Def | TokenKind::Rec | TokenKind::And
            );
        if declared || !joins(tokens, at) {
            at += 1;
            continue;
        }
        let mut last = at;
        while last + 2 < tokens.len() && joins(tokens, last + 2) {
            last += 2;
        }
        let header = at >= 2
            && matches!(&tokens[at - 2].kind, TokenKind::Ident(word) if word == "namespace" || word == "using")
            && (at == 2
                || source
                    .get(tokens[at - 3].span.end..tokens[at - 2].span.start)
                    .is_some_and(|gap| gap.contains(['\n', '\r'])));
        let module = matches!(&tokens[last + 1].kind, TokenKind::Ident(name) if name.starts_with(|first: char| first.is_ascii_uppercase()));
        if header || module {
            for separator in (at..=last).step_by(2) {
                tokens[separator].kind = TokenKind::PathSep;
            }
        }
        at = last + 2;
    }
}

struct Lexer<'a> {
    source: &'a str,
    position: usize,
    /// Interpolation holes that are open, innermost last.
    holes: Vec<OpenHole>,
    /// The edition whose reserved words the source is read with.
    edition: Edition,
    /// The words that a later edition reserves: `EDITION_KEYWORDS`, or a test's own table.
    gated: &'static [(&'static str, Edition)],
}

/// An open `{` of an interpolated string whose `}` has not been read.
struct OpenHole {
    utf8: bool,
    /// Open brackets inside the hole; the hole closes at a `}` or `:` with none.
    depth: u32,
    /// Where the hole's `{` is.
    start: usize,
}

/// What ended a text segment of an interpolated string.
enum TextEnd {
    Quote,
    Hole,
}

impl Lexer<'_> {
    fn tokens(mut self, recovering: bool) -> (Vec<Token>, Vec<Diagnostic>) {
        let mut tokens = Vec::new();
        let mut diagnostics = Vec::new();
        while self.position < self.source.len() {
            let start = self.position;
            let in_hole = !self.holes.is_empty();
            match self.token() {
                Ok(Some(token)) => tokens.push(token),
                Ok(None) => {}
                Err(error) => {
                    self.holes.clear();
                    diagnostics.push(error);
                    if !recovering || diagnostics.len() == MAX_UNIQUE_DIAGNOSTICS {
                        self.position = self.source.len();
                        break;
                    }
                    self.recover(start, in_hole);
                }
            }
        }
        if let Some(hole) = self.holes.last() {
            diagnostics.push(Diagnostic::of(
                DiagnosticKind::UnterminatedInterpolationHole,
                "unterminated interpolation hole; close it with '}'",
                Span::new(hole.start, self.position),
            ));
        }
        tokens.push(Token {
            kind: TokenKind::End,
            span: Span::new(self.position, self.position),
        });
        mark_paths(&mut tokens, self.source);
        (tokens, diagnostics)
    }

    fn recover(&mut self, start: usize, in_hole: bool) {
        let first = self.source[start..].chars().next().unwrap();
        self.position = self.position.max(start + first.len_utf8());
        if first == '"'
            || in_hole
            || ["u8\"", "$\"", "u8$\""]
                .iter()
                .any(|prefix| self.source[start..].starts_with(prefix))
        {
            if !matches!(
                self.source.as_bytes().get(self.position - 1),
                Some(b'\n' | b'\r')
            ) {
                while self.position < self.source.len() && !self.rest().starts_with(['\n', '\r']) {
                    self.position += self.rest().chars().next().unwrap().len_utf8();
                }
            }
        } else if first.is_ascii_digit() {
            while self
                .source
                .as_bytes()
                .get(self.position)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                self.position += 1;
            }
        }
    }

    fn token(&mut self) -> Result<Option<Token>, Diagnostic> {
        let start = self.position;
        let byte = self.source.as_bytes()[start];
        if byte.is_ascii_whitespace() {
            if let Some(hole) = self.holes.last()
                && matches!(byte, b'\n' | b'\r')
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::InterpolationHoleSpansLines,
                    "an interpolation hole must stay on one line; bind the value with 'let' first",
                    Span::new(hole.start, start + 1),
                ));
            }
            self.position += 1;
            return Ok(None);
        }
        if !self.holes.is_empty()
            && (self.rest().starts_with("//") || self.rest().starts_with("/*"))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::CommentInInterpolationHole,
                "comments are not allowed inside an interpolation hole",
                Span::new(start, start + 2),
            ));
        }
        if self.rest().starts_with("///") {
            self.position += 3;
            if self.rest().starts_with(' ') {
                self.position += 1;
            }
            let text_start = self.position;
            while self.position < self.source.len()
                && !matches!(self.source.as_bytes()[self.position], b'\r' | b'\n')
            {
                self.position += 1;
            }
            return Ok(Some(Token {
                kind: TokenKind::DocComment(self.source[text_start..self.position].into()),
                span: Span::new(start, self.position),
            }));
        }
        if self.rest().starts_with("//") {
            while self.position < self.source.len()
                && self.source.as_bytes()[self.position] != b'\n'
            {
                self.position += 1;
            }
            return Ok(None);
        }
        if self.rest().starts_with("/*") {
            self.comment()?;
            return Ok(None);
        }
        if let Some(hole) = self.holes.last()
            && hole.depth == 0
            && (byte == b'}'
                || (byte == b':' && self.source.as_bytes().get(start + 1) != Some(&b':')))
        {
            let kind = self.hole_end(start)?;
            let kind = if matches!(kind, TokenKind::InterpolationEnd(_)) {
                self.no_byte_suffix(kind, start)?
            } else {
                kind
            };
            return Ok(Some(Token {
                kind,
                span: Span::new(start, self.position),
            }));
        }
        let kind = if byte == b'\'' {
            let kind = self.char_or_type_variable()?;
            self.byte_suffix(kind, start)?
        } else if self.rest().starts_with("u8'") {
            self.position += 2;
            let kind = self.character(true)?;
            self.byte_suffix(kind, start)?
        } else if self.rest().starts_with("u8\"") {
            self.position += 2;
            let kind = self.string(true)?;
            self.byte_suffix(kind, start)?
        } else if self.rest().starts_with("u8$\"") {
            self.position += 3;
            let kind = self.interpolated(true, start)?;
            self.no_byte_suffix(kind, start)?
        } else if self.rest().starts_with("$\"") {
            self.position += 1;
            let kind = self.interpolated(false, start)?;
            self.no_byte_suffix(kind, start)?
        } else if byte.is_ascii_alphabetic() || byte == b'_' {
            self.identifier()
        } else if byte.is_ascii_digit() {
            self.number()?
        } else if byte == b'"' {
            self.string_or_byte_string(start)?
        } else {
            self.symbol()?
        };
        if let Some(hole) = self.holes.last_mut() {
            match kind {
                TokenKind::LeftParen
                | TokenKind::LeftBracket
                | TokenKind::LeftBrace
                | TokenKind::LeftList => hole.depth += 1,
                TokenKind::RightParen
                | TokenKind::RightBracket
                | TokenKind::RightBrace
                | TokenKind::RightList => hole.depth = hole.depth.saturating_sub(1),
                _ => {}
            }
        }
        Ok(Some(Token {
            kind,
            span: Span::new(start, self.position),
        }))
    }

    fn rest(&self) -> &str {
        &self.source[self.position..]
    }

    /// Whether a `B` suffix directly follows the literal that ends at the position.
    fn at_byte_suffix(&self) -> bool {
        let bytes = self.source.as_bytes();
        bytes.get(self.position) == Some(&b'B')
            && !bytes
                .get(self.position + 1)
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    }

    /// Reads the `B` of `'a'B` (a byte), `"ascii"B` (bytes), and `u8"text"B` (scalars).
    fn byte_suffix(&mut self, kind: TokenKind, start: usize) -> Result<TokenKind, Diagnostic> {
        if !self.at_byte_suffix() {
            return Ok(kind);
        }
        self.position += 1;
        let error = |kind: DiagnosticKind, message: &str| {
            Diagnostic::of(kind, message.to_owned(), Span::new(start, self.position))
        };
        let ascii = "a 'B' literal holds only ASCII characters (U+0000 to U+007F)";
        match kind {
            TokenKind::Char(unit) if unit < 0x80 => Ok(TokenKind::Integer(format!("{unit}i8u"))),
            TokenKind::String(StringLiteral::Utf16(units)) => {
                if units.iter().all(|unit| *unit < 0x80) {
                    Ok(TokenKind::ByteString(
                        units.iter().map(|unit| *unit as u8).collect(),
                    ))
                } else {
                    Err(error(DiagnosticKind::ByteLiteralNotAscii, ascii))
                }
            }
            TokenKind::String(StringLiteral::Utf8(text)) => Ok(TokenKind::ScalarString(
                text.chars().map(u32::from).collect(),
            )),
            TokenKind::Char(_) => Err(error(DiagnosticKind::ByteLiteralNotAscii, ascii)),
            _ => Err(error(
                DiagnosticKind::ByteSuffixOnUnsupportedLiteral,
                "only 'c'B, \"text\"B, and u8\"text\"B take the 'B' suffix",
            )),
        }
    }

    fn no_byte_suffix(&mut self, kind: TokenKind, start: usize) -> Result<TokenKind, Diagnostic> {
        if self.at_byte_suffix() {
            self.position += 1;
            return Err(Diagnostic::of(
                DiagnosticKind::ByteSuffixOnInterpolatedString,
                "an interpolated string does not take the 'B' suffix",
                Span::new(start, self.position),
            ));
        }
        Ok(kind)
    }

    fn char_or_type_variable(&mut self) -> Result<TokenKind, Diagnostic> {
        let start = self.position;
        if self.source.as_bytes().get(start + 1) == Some(&b'_')
            && self.source.as_bytes().get(start + 2) != Some(&b'\'')
        {
            self.position += 1;
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidTypeVariableStart,
                "a type variable starts with an apostrophe and an ASCII letter",
                Span::new(start, self.position),
            ));
        }
        if self
            .source
            .as_bytes()
            .get(start + 1)
            .is_some_and(u8::is_ascii_alphabetic)
        {
            self.position += 1;
            self.identifier();
            if !self.rest().starts_with('\'') {
                return Ok(TokenKind::TypeVariable(
                    self.source[start + 1..self.position].to_owned(),
                ));
            }
            if self.position - start != 2 {
                self.position += 1;
                return Err(Diagnostic::of(
                    DiagnosticKind::CharLiteralNotOneUnit,
                    "a char literal contains exactly one UTF-16 code unit",
                    Span::new(start, self.position),
                ));
            }
            self.position = start;
        }
        self.character(false)
    }

    fn character(&mut self, utf8: bool) -> Result<TokenKind, Diagnostic> {
        let start = self.position;
        self.position += 1;
        let error = |end| {
            Diagnostic::of(
                DiagnosticKind::Utf8charNotOneScalar,
                if utf8 {
                    "a utf8char literal contains exactly one Unicode scalar"
                } else {
                    "a char literal contains exactly one UTF-16 code unit"
                },
                Span::new(start, end),
            )
        };
        let Some(character) = self.rest().chars().next() else {
            return Err(error(self.position));
        };
        self.position += character.len_utf8();
        let value = match character {
            '\'' | '\n' | '\r' => return Err(error(self.position)),
            '\\' => {
                let Some(escape) = self.rest().chars().next() else {
                    return Err(error(self.position));
                };
                self.position += escape.len_utf8();
                match escape {
                    '\'' => u32::from('\''),
                    '\\' => u32::from('\\'),
                    'n' => 10,
                    'r' => 13,
                    't' => 9,
                    '0' => 0,
                    'x' if !utf8 => {
                        let hex = self.rest().as_bytes();
                        if hex.len() < 2
                            || !hex[0].is_ascii_hexdigit()
                            || !hex[1].is_ascii_hexdigit()
                        {
                            return Err(error(self.position));
                        }
                        let byte =
                            u8::from_str_radix(&self.rest()[..2], 16).expect("two hex digits");
                        self.position += 2;
                        if !self.rest().starts_with('\'') {
                            return Err(error(self.position));
                        }
                        self.position += 1;
                        if !self.at_byte_suffix() {
                            return Err(error(self.position));
                        }
                        self.position += 1;
                        return Ok(TokenKind::Integer(format!("{byte}i8u")));
                    }
                    'u' if !utf8 || self.rest().starts_with('{') => {
                        let before = self.position;
                        let value = self.unicode_escape(utf8)?;
                        if self.position - before > 8 {
                            return Err(error(self.position));
                        }
                        value
                    }
                    _ => return Err(error(self.position)),
                }
            }
            _ => u32::from(character),
        };
        if !self.rest().starts_with('\'')
            || (!utf8 && value > 0xffff)
            || (utf8 && char::from_u32(value).is_none())
        {
            return Err(error(self.position));
        }
        self.position += 1;
        Ok(if utf8 {
            TokenKind::Utf8Char(value)
        } else {
            TokenKind::Char(value as u16)
        })
    }

    fn comment(&mut self) -> Result<(), Diagnostic> {
        let start = self.position;
        self.position += 2;
        let mut depth = 1;
        while self.position < self.source.len() {
            if self.rest().starts_with("/*") {
                depth += 1;
                self.position += 2;
            } else if self.rest().starts_with("*/") {
                depth -= 1;
                self.position += 2;
                if depth == 0 {
                    return Ok(());
                }
            } else {
                self.position += self.rest().chars().next().unwrap().len_utf8();
            }
        }
        Err(Diagnostic::of(
            DiagnosticKind::UnterminatedBlockComment,
            "unterminated block comment",
            Span::new(start, self.position),
        ))
    }

    fn identifier(&mut self) -> TokenKind {
        let start = self.position;
        while self.position < self.source.len() {
            let byte = self.source.as_bytes()[self.position];
            if !byte.is_ascii_alphanumeric() && byte != b'_' {
                break;
            }
            self.position += 1;
        }
        let word = &self.source[start..self.position];
        if !reserved_in(word, self.edition, self.gated) {
            return TokenKind::Ident(word.to_owned());
        }
        match word {
            "fn" => TokenKind::Fn,
            "def" => TokenKind::Def,
            "rec" => TokenKind::Rec,
            "and" => TokenKind::And,
            "export" => TokenKind::Export,
            "extern" => TokenKind::Extern,
            "private" => TokenKind::Private,
            "record" => TokenKind::Record,
            "union" => TokenKind::Union,
            "type" => TokenKind::Type,
            "const" => TokenKind::Const,
            "test" => TokenKind::Test,
            "bench" => TokenKind::Bench,
            "class" => TokenKind::Class,
            "instance" => TokenKind::Instance,
            "deriving" => TokenKind::Deriving,
            "dyn" => TokenKind::Dyn,
            "let" => TokenKind::Let,
            "do" => TokenKind::Do,
            "return" => TokenKind::Return,
            "yield" => TokenKind::Yield,
            "for" => TokenKind::For,
            "in" => TokenKind::In,
            "to" => TokenKind::To,
            "downto" => TokenKind::Downto,
            "while" => TokenKind::While,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "mut" => TokenKind::Mut,
            "ref" => TokenKind::Ref,
            "deref" => TokenKind::Deref,
            "new" => TokenKind::New,
            "as" => TokenKind::As,
            "if" => TokenKind::If,
            "then" => TokenKind::Then,
            "elif" => TokenKind::Elif,
            "else" => TokenKind::Else,
            "match" => TokenKind::Match,
            "with" => TokenKind::With,
            "when" => TokenKind::When,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            name => TokenKind::Ident(name.to_owned()),
        }
    }

    fn digits(&mut self, radix: u32) -> Result<(), Diagnostic> {
        let start = self.position;
        let mut previous_digit = false;
        while self.position < self.source.len() {
            let byte = self.source.as_bytes()[self.position];
            if (byte as char).is_digit(radix) {
                previous_digit = true;
                self.position += 1;
            } else if byte == b'_' {
                let next_digit = self
                    .source
                    .as_bytes()
                    .get(self.position + 1)
                    .is_some_and(|next| (*next as char).is_digit(radix));
                if !previous_digit || !next_digit {
                    return Err(Diagnostic::of(
                        DiagnosticKind::NumericSeparatorMisplaced,
                        "numeric separators must occur between digits",
                        Span::new(self.position, self.position + 1),
                    ));
                }
                previous_digit = false;
                self.position += 1;
            } else {
                break;
            }
        }
        if self.position == start {
            return Err(Diagnostic::of(
                DiagnosticKind::ExpectedDigit,
                "expected a digit",
                Span::new(start, start),
            ));
        }
        Ok(())
    }

    fn number(&mut self) -> Result<TokenKind, Diagnostic> {
        let start = self.position;
        let radix = if self.rest().starts_with("0x") {
            16
        } else if self.rest().starts_with("0b") {
            2
        } else {
            10
        };
        let mut float = false;
        if radix != 10 {
            self.position += 2;
            self.digits(radix)?;
        } else {
            self.digits(10)?;
            if self.source.as_bytes().get(self.position) == Some(&b'.')
                && self
                    .source
                    .as_bytes()
                    .get(self.position + 1)
                    .is_some_and(u8::is_ascii_digit)
            {
                float = true;
                self.position += 1;
                self.digits(10)?;
            }
            if matches!(self.source.as_bytes().get(self.position), Some(b'e' | b'E')) {
                float = true;
                self.position += 1;
                if matches!(self.source.as_bytes().get(self.position), Some(b'+' | b'-')) {
                    self.position += 1;
                }
                self.digits(10)?;
            }
        }
        let mut suffix_start = self.position;
        while self
            .source
            .as_bytes()
            .get(self.position)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            self.position += 1;
        }
        if radix == 16
            && suffix_start - start > 3
            && self.source.as_bytes().get(suffix_start - 1) == Some(&b'b')
            && self
                .source
                .as_bytes()
                .get(suffix_start - 2)
                .is_some_and(u8::is_ascii_hexdigit)
            && &self.source[suffix_start..self.position] == "yte"
        {
            suffix_start -= 1;
        }
        let suffix = &self.source[suffix_start..self.position];
        let digits = self.source[start..suffix_start].replace('_', "");
        if suffix == "n" || suffix == "I" {
            if float {
                return Err(Diagnostic::of(
                    DiagnosticKind::BigintSuffixWithFraction,
                    format!(
                        "the '{suffix}' suffix makes a bigint, which has no fraction or exponent"
                    ),
                    Span::new(start, self.position),
                ));
            }
            return Ok(TokenKind::BigInteger(digits));
        }
        if radix == 16
            && digits.len() > 3
            && digits.ends_with(['f', 'F'])
            && suffix
                .strip_prefix('x')
                .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::FloatSuffixOnHexOrBinaryLiteral,
                "a hexadecimal or binary literal takes an integer suffix, not a floating-point one",
                Span::new(start, self.position),
            ));
        }
        if let Some((bits, scale_digits)) = suffix
            .strip_prefix("fx")
            .map(|rest| (64u16, rest))
            .or_else(|| suffix.strip_prefix("qfx").map(|rest| (128u16, rest)))
            .filter(|(_, rest)| rest.bytes().all(|b| b.is_ascii_digit()))
        {
            if radix != 10 {
                return Err(Diagnostic::of(
                    DiagnosticKind::FloatSuffixOnHexOrBinaryLiteral,
                    "a hexadecimal or binary literal takes an integer suffix, not a floating-point one",
                    Span::new(start, self.position),
                ));
            }
            let max_scale = crate::numeric::fixed_point_max_scale(bits);
            let scale_out_of_range = || {
                Diagnostic::of(
                    DiagnosticKind::FixedPointScaleOutOfRange,
                    format!(
                        "fixed-point literal scale is outside 0..={max_scale} for fix{bits}<S>"
                    ),
                    Span::new(start, self.position),
                )
            };
            let scale = if !scale_digits.is_empty() {
                let explicit = scale_digits
                    .parse::<u64>()
                    .map_err(|_| scale_out_of_range())?;
                if explicit > max_scale {
                    return Err(scale_out_of_range());
                }
                explicit
            } else {
                let (mantissa, exp_str) = digits
                    .split_once(['e', 'E'])
                    .unwrap_or((digits.as_str(), "0"));
                let frac_len = mantissa
                    .split_once('.')
                    .map_or(0i64, |(_, f)| f.len() as i64);
                let implied = match exp_str.parse::<i64>() {
                    Ok(exp) => frac_len
                        .checked_sub(exp)
                        .ok_or_else(scale_out_of_range)?
                        .max(0) as u64,
                    Err(_) if exp_str.starts_with('-') => return Err(scale_out_of_range()),
                    Err(_) => 0,
                };
                if implied > max_scale {
                    return Err(scale_out_of_range());
                }
                implied
            };
            return Ok(TokenKind::Float(format!("{digits}fix{bits}_{scale}")));
        }
        let legacy_help = match suffix {
            "l" => Some("use 'il' (or 'i64') for a 64-bit signed integer literal"),
            "L" => Some("use 'q' (or 'i128') for a 128-bit signed integer literal"),
            "UL" => Some("use 'uq' (or 'i128u') for a 128-bit unsigned integer literal"),
            "F" => Some(
                "use 'qf' (or 'f128') for a 128-bit binary float, or 'f' (or 'f32') for a 32-bit float",
            ),
            "M" => Some(
                "use 'qm' (or 'd128') for a 128-bit decimal float, or 'm' (or 'd64') for a 64-bit decimal",
            ),
            _ => None,
        };
        if let Some(help) = legacy_help {
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidNumericLiteral,
                format!("numeric suffix '{suffix}' is not supported"),
                Span::new(start, self.position),
            )
            .with_help(help));
        }
        let name = if suffix.is_empty() {
            ""
        } else {
            crate::numeric::suffix_type(suffix).ok_or_else(|| {
                Diagnostic::of(
                    DiagnosticKind::InvalidNumericLiteral,
                    "invalid numeric literal or type suffix",
                    Span::new(start, self.position),
                )
            })?
        };
        let float_suffix = name.starts_with(['f', 'd', 'r']);
        if radix != 10 && float_suffix {
            return Err(Diagnostic::of(
                DiagnosticKind::FloatSuffixOnHexOrBinaryLiteral,
                "a hexadecimal or binary literal takes an integer suffix, not a floating-point one",
                Span::new(start, self.position),
            ));
        }
        float |= float_suffix;
        // Short suffixes become the type name, so `86uy` and `86i8u` are the same token.
        let text = format!("{digits}{name}");
        Ok(if float {
            TokenKind::Float(text)
        } else {
            TokenKind::Integer(text)
        })
    }

    fn string_or_byte_string(&mut self, start: usize) -> Result<TokenKind, Diagnostic> {
        self.position += 1;
        let mut text = StringLiteral::Utf16(Vec::new());
        let mut bytes = Vec::new();
        let mut all_byte_valid = true;
        let mut first_hex_escape: Option<Span> = None;
        while self.position < self.source.len() {
            let ch = self.rest().chars().next().unwrap();
            self.position += ch.len_utf8();
            if ch == '"' {
                if self.at_byte_suffix() {
                    self.position += 1;
                    if all_byte_valid {
                        return Ok(TokenKind::ByteString(bytes.into_boxed_slice()));
                    }
                    return Err(Diagnostic::of(
                        DiagnosticKind::ByteLiteralNotAscii,
                        "a 'B' literal holds only ASCII characters (U+0000 to U+007F)",
                        Span::new(start, self.position),
                    ));
                }
                if let Some(span) = first_hex_escape {
                    return Err(Diagnostic::of(
                        DiagnosticKind::InvalidStringEscape,
                        "invalid string escape",
                        span,
                    ));
                }
                return Ok(TokenKind::String(text));
            }
            if ch == '\\' && self.rest().starts_with('x') {
                let esc_start = self.position - 1;
                self.position += 1;
                let rest = self.rest().as_bytes();
                if rest.len() < 2 || !rest[0].is_ascii_hexdigit() || !rest[1].is_ascii_hexdigit() {
                    let take = rest
                        .iter()
                        .take(2)
                        .take_while(|b| b.is_ascii_hexdigit())
                        .count();
                    return Err(Diagnostic::of(
                        DiagnosticKind::InvalidStringEscape,
                        "invalid string escape",
                        Span::new(esc_start, self.position + take),
                    ));
                }
                let byte = u8::from_str_radix(&self.rest()[..2], 16).expect("two hex digits");
                self.position += 2;
                first_hex_escape.get_or_insert(Span::new(esc_start, self.position));
                bytes.push(byte);
                Self::push_codepoint(&mut text, u32::from(byte));
                continue;
            }
            let Some(codepoint) = self.string_char(ch, false, start)? else {
                break;
            };
            if codepoint < 0x80 {
                bytes.push(codepoint as u8);
            } else {
                all_byte_valid = false;
            }
            Self::push_codepoint(&mut text, codepoint);
        }
        Err(Diagnostic::of(
            DiagnosticKind::UnterminatedStringLiteral,
            "unterminated string literal",
            Span::new(start, self.position),
        ))
    }

    fn string(&mut self, utf8: bool) -> Result<TokenKind, Diagnostic> {
        let start = self.position;
        self.position += 1;
        let mut text = Self::empty_literal(utf8);
        while self.position < self.source.len() {
            let ch = self.rest().chars().next().unwrap();
            self.position += ch.len_utf8();
            if ch == '"' {
                return Ok(TokenKind::String(text));
            }
            let Some(codepoint) = self.string_char(ch, utf8, start)? else {
                break;
            };
            Self::push_codepoint(&mut text, codepoint);
        }
        Err(Diagnostic::of(
            DiagnosticKind::UnterminatedStringLiteral,
            "unterminated string literal",
            Span::new(start, self.position),
        ))
    }

    fn empty_literal(utf8: bool) -> StringLiteral {
        if utf8 {
            StringLiteral::Utf8(String::new())
        } else {
            StringLiteral::Utf16(Vec::new())
        }
    }

    fn push_codepoint(text: &mut StringLiteral, codepoint: u32) {
        match text {
            StringLiteral::Utf16(units) if codepoint <= 0xffff => {
                units.push(codepoint as u16);
            }
            StringLiteral::Utf16(units) => {
                let value = codepoint - 0x10000;
                units.push(0xd800 | (value >> 10) as u16);
                units.push(0xdc00 | (value & 0x3ff) as u16);
            }
            StringLiteral::Utf8(text) => {
                text.push(char::from_u32(codepoint).expect("validated Unicode scalar"));
            }
        }
    }

    /// Reads the character `ch` (already consumed) or the escape that starts
    /// with it; `None` when a backslash ends the source.
    fn string_char(
        &mut self,
        ch: char,
        utf8: bool,
        start: usize,
    ) -> Result<Option<u32>, Diagnostic> {
        match ch {
            '\\' => {
                let Some(escape) = self.rest().chars().next() else {
                    return Ok(None);
                };
                self.position += escape.len_utf8();
                Ok(Some(match escape {
                    '"' => u32::from('"'),
                    '\\' => u32::from('\\'),
                    'n' => u32::from('\n'),
                    'r' => u32::from('\r'),
                    't' => u32::from('\t'),
                    '0' => 0,
                    'u' if !utf8 || self.rest().starts_with('{') => self.unicode_escape(utf8)?,
                    _ => {
                        return Err(Diagnostic::of(
                            DiagnosticKind::InvalidStringEscape,
                            "invalid string escape",
                            Span::new(self.position - escape.len_utf8() - 1, self.position),
                        ));
                    }
                }))
            }
            '\n' | '\r' => Err(Diagnostic::of(
                DiagnosticKind::RawNewlineInString,
                "use '\\n' for a newline inside a string",
                Span::new(start, self.position),
            )),
            _ => Ok(Some(u32::from(ch))),
        }
    }

    /// Reads the rest of `$"..."` after the opening quote's `$` (the position is
    /// at the quote). A literal without holes is an ordinary string token.
    fn interpolated(&mut self, utf8: bool, start: usize) -> Result<TokenKind, Diagnostic> {
        self.position += 1;
        let (text, end) = self.interpolated_text(utf8, start)?;
        Ok(match end {
            TextEnd::Quote => TokenKind::String(text),
            TextEnd::Hole => {
                self.holes.push(OpenHole {
                    utf8,
                    depth: 0,
                    start: self.position - 1,
                });
                TokenKind::InterpolationStart(Box::new(InterpolationPiece { text, spec: None }))
            }
        })
    }

    /// Reads literal text up to the closing quote or the `{` that opens a hole.
    /// `{{` and `}}` are single braces.
    fn interpolated_text(
        &mut self,
        utf8: bool,
        start: usize,
    ) -> Result<(StringLiteral, TextEnd), Diagnostic> {
        let mut text = Self::empty_literal(utf8);
        while self.position < self.source.len() {
            let ch = self.rest().chars().next().unwrap();
            self.position += ch.len_utf8();
            let codepoint = match ch {
                '"' => return Ok((text, TextEnd::Quote)),
                '{' if self.rest().starts_with('{') => {
                    self.position += 1;
                    u32::from('{')
                }
                '{' => return Ok((text, TextEnd::Hole)),
                '}' if self.rest().starts_with('}') => {
                    self.position += 1;
                    u32::from('}')
                }
                '}' => {
                    return Err(Diagnostic::of(
                        DiagnosticKind::SingleClosingBraceInInterpolation,
                        "a single '}' in an interpolated string must be written '}}'",
                        Span::new(self.position - 1, self.position),
                    ));
                }
                _ => match self.string_char(ch, utf8, start)? {
                    Some(codepoint) => codepoint,
                    None => break,
                },
            };
            Self::push_codepoint(&mut text, codepoint);
        }
        Err(Diagnostic::of(
            DiagnosticKind::UnterminatedStringLiteral,
            "unterminated string literal",
            Span::new(start, self.position),
        ))
    }

    /// Reads the `}` or `:spec}` that closes the innermost hole (the position is
    /// at it) and the literal text after it.
    fn hole_end(&mut self, start: usize) -> Result<TokenKind, Diagnostic> {
        let hole = self.holes.last().expect("a hole is open");
        let (utf8, opened) = (hole.utf8, hole.start);
        let spec = if self.rest().starts_with(':') {
            self.format_spec(opened)?
        } else {
            self.position += 1;
            None
        };
        let (text, end) = self.interpolated_text(utf8, start)?;
        let piece = Box::new(InterpolationPiece { text, spec });
        Ok(match end {
            TextEnd::Quote => {
                self.holes.pop();
                TokenKind::InterpolationEnd(piece)
            }
            TextEnd::Hole => {
                *self.holes.last_mut().expect("a hole is open") = OpenHole {
                    utf8,
                    depth: 0,
                    start: self.position - 1,
                };
                TokenKind::InterpolationMiddle(piece)
            }
        })
    }

    /// Reads `:spec}` (the position is at the colon) and leaves the position
    /// after the `}`.
    fn format_spec(&mut self, opened: usize) -> Result<Option<FormatSpec>, Diagnostic> {
        let text_start = self.position + 1;
        let tail = &self.source[text_start..];
        let Some(length) = tail
            .find(['}', '\n', '\r', '"'])
            .filter(|index| tail.as_bytes()[*index] == b'}')
        else {
            return Err(Diagnostic::of(
                DiagnosticKind::UnterminatedInterpolationHole,
                "unterminated interpolation hole; close it with '}'",
                Span::new(opened, self.position + 1),
            ));
        };
        let span = Span::new(text_start, text_start + length);
        let spec = parse_format_spec(&tail[..length], span)?;
        self.position = text_start + length + 1;
        Ok(spec)
    }

    fn unicode_escape(&mut self, utf8: bool) -> Result<u32, Diagnostic> {
        let braced = self.rest().starts_with('{');
        if braced {
            self.position += 1;
        }
        let digits = self.position;
        while self
            .source
            .as_bytes()
            .get(self.position)
            .is_some_and(u8::is_ascii_hexdigit)
            && (braced || self.position - digits < 4)
        {
            self.position += 1;
        }
        let text = &self.source[digits..self.position];
        let value = u32::from_str_radix(text, 16)
            .ok()
            .filter(|value| *value <= 0x10ffff && (!utf8 || char::from_u32(*value).is_some()));
        let valid_length = if braced {
            !text.is_empty() && (!utf8 || text.len() <= 6)
        } else {
            text.len() == 4
        };
        if !valid_length || (braced && !self.rest().starts_with('}')) || value.is_none() {
            return Err(Diagnostic::of(
                DiagnosticKind::InvalidUnicodeScalarEscape,
                if utf8 {
                    "invalid Unicode scalar escape"
                } else {
                    "invalid Unicode escape"
                },
                Span::new(digits, self.position),
            ));
        }
        if braced {
            self.position += 1;
        }
        Ok(value.unwrap())
    }

    fn symbol(&mut self) -> Result<TokenKind, Diagnostic> {
        use TokenKind::*;
        // Keep a generic close followed by a constraint arrow separate from '>=' / '>>>='.
        if self.rest().starts_with(">=>") {
            self.position += 1;
            return Ok(Greater);
        }
        if self.rest().starts_with(">>>=>") {
            self.position += 3;
            return Ok(TripleGreater);
        }
        for (text, kind) in [
            ("[|", LeftList),
            ("<<<=", TripleLessEqual),
            (">>>=", TripleGreaterEqual),
            ("&&&=", TripleAmpersandEqual),
            ("|||=", TriplePipeEqual),
            ("^^^=", TripleCaretEqual),
            ("<<<", TripleLess),
            (">>>", TripleGreater),
            ("&&&", TripleAmpersand),
            ("|||", TriplePipe),
            ("^^^", TripleCaret),
            ("~~~", TripleTilde),
            ("|]", RightList),
            ("->", Arrow),
            ("=>", FatArrow),
            ("::", DoubleColon),
            ("..=", DotDotEqual),
            ("..<", DotDotLess),
            ("..", DotDot),
            ("<..<", LessDotDotLess),
            ("<..", LessDotDot),
            ("**", DoubleStar),
            ("+=", PlusEqual),
            ("-=", MinusEqual),
            ("*=", StarEqual),
            ("/=", SlashEqual),
            ("%=", PercentEqual),
            ("&=", AmpersandEqual),
            ("|=", PipeEqual),
            ("^=", CaretEqual),
            ("==", EqualEqual),
            ("!=", BangEqual),
            ("<=", LessEqual),
            (">=", GreaterEqual),
            ("&&", AndAnd),
            ("||", OrOr),
            ("<<", DoubleLess),
            (">>", DoubleGreater),
            ("|?>", PipeQuestion),
            ("|>", PipeForward),
        ] {
            if self.rest().starts_with(text) {
                self.position += text.len();
                return Ok(kind);
            }
        }
        let character = self.rest().chars().next().unwrap();
        let kind = match character {
            '(' => LeftParen,
            ')' => RightParen,
            '{' => LeftBrace,
            '}' => RightBrace,
            '[' => LeftBracket,
            ']' => RightBracket,
            ':' => Colon,
            ';' => Semicolon,
            ',' => Comma,
            '.' => Dot,
            '@' => At,
            '$' => Dollar,
            '#' => Hash,
            '?' => Question,
            '=' => Equal,
            '+' => Plus,
            '-' => Minus,
            '*' => Star,
            '/' => Slash,
            '\\' => Backslash,
            '%' => Percent,
            '!' => Bang,
            '~' => Tilde,
            '<' => Less,
            '>' => Greater,
            '&' => Ampersand,
            '|' => Pipe,
            '^' => Caret,
            _ => {
                return Err(Diagnostic::of(
                    DiagnosticKind::UnexpectedCharacter,
                    format!("unexpected character {character:?}; identifiers use ASCII"),
                    Span::new(self.position, self.position + character.len_utf8()),
                ));
            }
        };
        self.position += character.len_utf8();
        Ok(kind)
    }
}

/// Parses the text after the `:` of a hole; an empty spec means no spec.
fn parse_format_spec(text: &str, span: Span) -> Result<Option<FormatSpec>, Diagnostic> {
    if text.is_empty() {
        return Ok(None);
    }
    let invalid = |kind: DiagnosticKind, message: String| Diagnostic::of(kind, message, span);
    let malformed = || {
        invalid(
            DiagnosticKind::InvalidFormatSpec,
            format!(
                "invalid format spec '{text}'; expected [[fill]align][+][width][.precision][type]"
            ),
        )
    };
    let out_of_range = || {
        invalid(
            DiagnosticKind::FormatFieldOutOfRange,
            format!(
                "format width and precision are at most {MAX_FORMAT_FIELD} and have no leading zeros; write '0>' to pad with zeros"
            ),
        )
    };
    let chars: Vec<char> = text.chars().collect();
    let align_of = |ch: char| match ch {
        '<' => Some(FormatAlign::Left),
        '>' => Some(FormatAlign::Right),
        '^' => Some(FormatAlign::Center),
        _ => None,
    };
    let (mut fill, mut align, mut index) = (' ', None, 0);
    if let Some(found) = chars.get(1).copied().and_then(align_of) {
        if matches!(chars[0], '{' | '}' | '"' | '\\' | '\r' | '\n') {
            return Err(malformed());
        }
        (fill, align, index) = (chars[0], Some(found), 2);
    } else if let Some(found) = align_of(chars[0]) {
        (align, index) = (Some(found), 1);
    }
    let plus = chars.get(index) == Some(&'+');
    index += usize::from(plus);
    let number = |index: &mut usize, zero_allowed: bool| -> Result<Option<u16>, Diagnostic> {
        let begin = *index;
        while chars.get(*index).is_some_and(char::is_ascii_digit) {
            *index += 1;
        }
        if begin == *index {
            return Ok(None);
        }
        let digits: String = chars[begin..*index].iter().collect();
        let leading_zero = digits.starts_with('0') && (!zero_allowed || digits.len() > 1);
        if leading_zero || digits.len() > 4 {
            return Err(out_of_range());
        }
        let value: u16 = digits.parse().map_err(|_| out_of_range())?;
        if value > MAX_FORMAT_FIELD {
            return Err(out_of_range());
        }
        Ok(Some(value))
    };
    let width = number(&mut index, false)?.unwrap_or(0);
    let mut precision = None;
    if chars.get(index) == Some(&'.') {
        index += 1;
        precision = Some(number(&mut index, true)?.ok_or_else(malformed)?);
    }
    let mut kind = None;
    let mut type_char = ' ';
    if let Some(&ch) = chars.get(index) {
        kind = Some(match ch {
            'x' => FormatKind::LowerHex,
            'X' => FormatKind::UpperHex,
            'o' => FormatKind::Octal,
            'b' => FormatKind::Binary,
            'e' => FormatKind::Exponent,
            'f' => FormatKind::Fixed,
            _ => return Err(malformed()),
        });
        type_char = ch;
        index += 1;
    }
    if index != chars.len() {
        return Err(malformed());
    }
    match (kind, precision) {
        (
            Some(
                FormatKind::LowerHex
                | FormatKind::UpperHex
                | FormatKind::Octal
                | FormatKind::Binary,
            ),
            Some(precision),
        ) => {
            return Err(invalid(
                DiagnosticKind::FormatPrecisionOnInteger,
                format!(
                    "precision does not apply to integer format '{type_char}'; remove '.{precision}'"
                ),
            ));
        }
        (Some(FormatKind::Exponent | FormatKind::Fixed), None) => {
            return Err(invalid(
                DiagnosticKind::FormatTypeNeedsPrecision,
                format!("format type '{type_char}' needs a precision such as '.2{type_char}'"),
            ));
        }
        _ => {}
    }
    Ok(Some(FormatSpec {
        fill,
        align,
        plus,
        width,
        precision,
        kind,
        span,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The unit tests read manifest-less sources, so they use the latest edition.
    fn lex(source: &str) -> Result<Vec<Token>, Diagnostic> {
        super::lex(source, Edition::LATEST)
    }

    fn lex_all(source: &str) -> (Vec<Token>, Vec<Diagnostic>) {
        super::lex_all(source, Edition::LATEST)
    }

    fn lex_with_trivia(source: &str) -> Result<Vec<TokenWithTrivia>, Diagnostic> {
        super::lex_with_trivia(source, Edition::LATEST)
    }

    #[test]
    fn question_mark_is_a_token() {
        let kinds: Vec<TokenKind> = lex("?x ?")
            .unwrap()
            .into_iter()
            .map(|token| token.kind)
            .collect();
        assert_eq!(
            kinds,
            [
                TokenKind::Question,
                TokenKind::Ident("x".to_owned()),
                TokenKind::Question,
                TokenKind::End
            ]
        );
    }

    #[test]
    fn editions_parse_and_gate_keywords() {
        assert_eq!(Edition::parse("2026"), Some(Edition::E2026));
        for text in ["2030", " 2026", "2026 ", "", "02026", "+2026", "E2026"] {
            assert_eq!(Edition::parse(text), None, "{text:?}");
        }
        assert_eq!(Edition::E2026.to_string(), "2026");
        assert_eq!(Edition::supported_names(), "2026, 2027, 2028");
        assert!(Edition::SUPPORTED.contains(&Edition::LATEST));
        assert!(Edition::SUPPORTED.contains(&Edition::MANIFEST_DEFAULT));
        let (older, newer, newest) = (Edition(2026), Edition(2027), Edition(2028));
        let gated = [("then", newer)];
        assert!(!reserved_in("then", older, &gated));
        assert!(reserved_in("then", newer, &gated));
        assert!(reserved_in("then", newest, &gated));
        assert!(reserved_in("fn", older, &gated));
        assert!(reserved_in("then", older, &[]));
        // Every gated word is a keyword, and the edition that reserves it exists.
        for (word, since) in EDITION_KEYWORDS {
            assert!(Edition::SUPPORTED.contains(since), "{word}");
            let tokens = super::lex(word, *since).unwrap();
            assert!(!matches!(tokens[0].kind, TokenKind::Ident(_)), "{word}");
        }
    }

    #[test]
    fn an_older_edition_reads_a_later_keyword_as_an_identifier() {
        let table: &'static [(&'static str, Edition)] =
            &[("then", Edition(2027)), ("class", Edition(2028))];
        let kinds = |edition: Edition| {
            let (tokens, errors) = tokenize("then fn class", false, edition, table);
            assert!(errors.is_empty());
            tokens
                .into_iter()
                .map(|token| token.kind)
                .collect::<Vec<_>>()
        };
        let ident = |name: &str| TokenKind::Ident(name.to_owned());
        assert_eq!(
            kinds(Edition(2026)),
            [ident("then"), TokenKind::Fn, ident("class"), TokenKind::End]
        );
        assert_eq!(
            kinds(Edition(2027)),
            [
                TokenKind::Then,
                TokenKind::Fn,
                ident("class"),
                TokenKind::End
            ]
        );
        assert_eq!(
            kinds(Edition(2028)),
            [
                TokenKind::Then,
                TokenKind::Fn,
                TokenKind::Class,
                TokenKind::End
            ]
        );
    }

    #[test]
    fn skips_a_shebang_line_only_at_byte_zero() {
        let source = "#!/usr/bin/env tsuzuri script\nlet x = 1\nx";
        assert_eq!(shebang_length(source), 29);
        let tokens = lex(source).unwrap();
        assert_eq!(tokens[0].kind, TokenKind::Let);
        // Positions stay those of the whole file, so diagnostics keep their lines and columns.
        assert_eq!(tokens[0].span, Span::new(30, 33));
        assert_eq!(
            crate::diagnostic::location(source, tokens[1].span.start),
            (2, 5)
        );
        // The line break stays a separate trivia, with a CRLF line's `\r`.
        assert_eq!(shebang_length("#!x\r\nlet y = 2"), 3);
        assert_eq!(lex("#!x\r\nlet y = 2").unwrap()[0].span.start, 5);
        assert_eq!(shebang_length("#!only"), 6);
        assert_eq!(lex("#!only").unwrap()[0].kind, TokenKind::End);
        let trivia = lex_with_trivia("#!x\n// note\nlet y = 2").unwrap();
        let kinds: Vec<_> = trivia[0].leading.iter().map(|trivia| trivia.kind).collect();
        assert_eq!(
            kinds,
            [
                TriviaKind::Newline,
                TriviaKind::LineComment,
                TriviaKind::Newline
            ]
        );
        // Anywhere else, `#!` lexes as before and no program can start with it.
        for other in [" #!x\n1", "\n#!x\n1", "\u{feff}#!x\n1", "1\n#!x"] {
            assert_eq!(shebang_length(other), 0, "{other:?}");
            assert!(crate::parser::parse(other).is_err(), "{other:?}");
        }
        assert!(crate::parser::parse(source).is_ok());
    }

    #[test]
    fn marks_namespace_paths_apart_from_annotations_and_cons() {
        use TokenKind::{DoubleColon, PathSep};
        for (source, expected) in [
            ("Sample::Features::Shape.area", vec![PathSep, PathSep]),
            ("a::b::Shape", vec![PathSep, PathSep]),
            ("namespace sample::tools", vec![PathSep]),
            ("using Sample::Features", vec![PathSep]),
            ("x\nusing a::b", vec![PathSep]),
            ("x\rusing a::b", vec![PathSep]),
            ("f using a::b", vec![DoubleColon]),
            ("def area::Sample::Shape", vec![DoubleColon, PathSep]),
            ("rec go::i64", vec![DoubleColon]),
            ("x::xs", vec![DoubleColon]),
            ("Sample :: Shape", vec![DoubleColon]),
            ("Sample::\nShape", vec![DoubleColon]),
            ("_::Shape", vec![DoubleColon]),
        ] {
            let separators: Vec<_> = lex(source)
                .unwrap()
                .into_iter()
                .map(|token| token.kind)
                .filter(|kind| matches!(kind, PathSep | DoubleColon))
                .collect();
            assert_eq!(separators, expected, "{source}");
        }
    }

    #[test]
    fn lexes_backslash_lambdas_without_changing_literal_escapes() {
        let tokens = lex(r#"\value -> "\\" '\\'"#).unwrap();
        assert_eq!(tokens[0].kind, TokenKind::Backslash);
        assert_eq!(tokens[0].span, Span::new(0, 1));
        assert_eq!(tokens[1].kind, TokenKind::Ident("value".into()));
        assert_eq!(tokens[2].kind, TokenKind::Arrow);
        assert_eq!(
            tokens[3].kind,
            TokenKind::String(StringLiteral::Utf16(vec![u16::from(b'\\')]))
        );
        assert_eq!(tokens[4].kind, TokenKind::Char(u16::from(b'\\')));
        assert_eq!(lex("fx").unwrap()[0].kind, TokenKind::Ident("fx".into()));
    }

    #[test]
    fn preserves_documentation_comments_and_line_endings() {
        let source = "/// hello\r\n///  indented\n//// slash\r\n// ignored\n/** ignored */\ndef";
        let tokens = lex(source).unwrap();
        assert_eq!(tokens[0].kind, TokenKind::DocComment("hello".into()));
        assert_eq!(tokens[1].kind, TokenKind::DocComment(" indented".into()));
        assert_eq!(tokens[2].kind, TokenKind::DocComment("/ slash".into()));
        assert_eq!(tokens[3].kind, TokenKind::Def);
        let preserved = lex_with_trivia(source).unwrap();
        assert_eq!(preserved[0].token.kind, tokens[0].kind);
        assert_eq!(preserved[1].leading[0].text, "\r\n");
    }

    #[test]
    fn lexes_comments_numbers_and_longest_operators() {
        let tokens = lex(
            "\u{feff}/* 外 /* nested */ */ 0xff 0b10 1_024 1.5e-2 >>> >> |> <<< << ** &&& ||| ^^^ ~~~",
        )
        .unwrap();
        assert_eq!(tokens[0].kind, TokenKind::Integer("0xff".into()));
        assert_eq!(tokens[1].kind, TokenKind::Integer("0b10".into()));
        assert_eq!(tokens[2].kind, TokenKind::Integer("1024".into()));
        assert_eq!(tokens[3].kind, TokenKind::Float("1.5e-2".into()));
        assert_eq!(tokens[4].kind, TokenKind::TripleGreater);
        assert_eq!(tokens[5].kind, TokenKind::DoubleGreater);
        assert_eq!(tokens[6].kind, TokenKind::PipeForward);
        assert_eq!(tokens[7].kind, TokenKind::TripleLess);
        assert_eq!(tokens[8].kind, TokenKind::DoubleLess);
        assert_eq!(tokens[9].kind, TokenKind::DoubleStar);
        assert_eq!(tokens[10].kind, TokenKind::TripleAmpersand);
        assert_eq!(tokens[11].kind, TokenKind::TriplePipe);
        assert_eq!(tokens[12].kind, TokenKind::TripleCaret);
        assert_eq!(tokens[13].kind, TokenKind::TripleTilde);
    }

    #[test]
    fn lexes_bitwise_and_shift_compound_assign_operators() {
        let tokens = lex("&= |= ^= &&&= |||= ^^^= <<<= >>>= >>>=>").unwrap();
        let kinds: Vec<_> = tokens.into_iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::AmpersandEqual,
                TokenKind::PipeEqual,
                TokenKind::CaretEqual,
                TokenKind::TripleAmpersandEqual,
                TokenKind::TriplePipeEqual,
                TokenKind::TripleCaretEqual,
                TokenKind::TripleLessEqual,
                TokenKind::TripleGreaterEqual,
                TokenKind::TripleGreater,
                TokenKind::FatArrow,
                TokenKind::End,
            ]
        );
    }

    #[test]
    fn lexes_short_suffixes_and_byte_literals() {
        let tokens = lex("86y 86uy 86s 86us 86i 86u 86il 86ul 86q 86iq 86uq 99n 99I \
             4.14hf 4.14f 4.14lf 4.14qf 0.5hm 0.5m 0.5qm 3r 3qr \
             12.50fx 1200fx2 1.2e-3fx 12.50qfx 1qfx38 \
             'a'B \"ab\"B u8\"é\"B")
        .unwrap();
        let ints: Vec<_> = tokens[0..11].iter().map(|t| t.kind.clone()).collect();
        assert_eq!(
            ints,
            [
                "86i8", "86i8u", "86i16", "86i16u", "86i32", "86i32u", "86i64", "86i64u", "86i128",
                "86i128", "86i128u",
            ]
            .map(|text| TokenKind::Integer(text.into()))
        );
        assert_eq!(tokens[11].kind, TokenKind::BigInteger("99".into()));
        assert_eq!(tokens[12].kind, TokenKind::BigInteger("99".into()));
        let floats: Vec<_> = tokens[13..27].iter().map(|t| t.kind.clone()).collect();
        assert_eq!(
            floats,
            [
                "4.14f16",
                "4.14f32",
                "4.14f64",
                "4.14f128",
                "0.5d32",
                "0.5d64",
                "0.5d128",
                "3r64",
                "3r128",
                "12.50fix64_2",
                "1200fix64_2",
                "1.2e-3fix64_4",
                "12.50fix128_2",
                "1fix128_38",
            ]
            .map(|text| TokenKind::Float(text.into()))
        );
        assert_eq!(tokens[27].kind, TokenKind::Integer("97i8u".into()));
        assert_eq!(tokens[28].kind, TokenKind::ByteString(Box::from(*b"ab")));
        assert_eq!(tokens[29].kind, TokenKind::ScalarString(Box::from([0xE9])));
        assert_eq!(
            lex(r#"'\xff'B "\r\n\x00\xff"B"#).unwrap()[0..2]
                .iter()
                .map(|t| t.kind.clone())
                .collect::<Vec<_>>(),
            vec![
                TokenKind::Integer("255i8u".into()),
                TokenKind::ByteString(Box::from([13, 10, 0, 255])),
            ]
        );
        for (legacy, hint) in [
            ("86l", "'il'"),
            ("86L", "'q'"),
            ("86UL", "'uq'"),
            ("4.14F", "'qf'"),
            ("0.5M", "'qm'"),
        ] {
            let err = lex(legacy).unwrap_err();
            assert_eq!(err.code, "E0001", "{legacy}");
            assert!(
                err.into_data().help.as_deref().unwrap_or("").contains(hint),
                "{legacy}"
            );
        }
        assert_eq!(lex("12fx19").unwrap_err().code, "E1003");
        assert_eq!(lex("12qfx39").unwrap_err().code, "E1003");
        assert_eq!(
            lex("0xFFbyte 0xFFubyte 0x7Fsbyte 0xFFb").unwrap()[0..4]
                .iter()
                .map(|t| t.kind.clone())
                .collect::<Vec<_>>(),
            vec![
                TokenKind::Integer("0xFFi8u".into()),
                TokenKind::Integer("0xFFi8u".into()),
                TokenKind::Integer("0x7Fi8".into()),
                TokenKind::Integer("0xFFb".into()),
            ]
        );
        assert_eq!(numeric_suffix("0xFFbyte"), "byte");
        assert_eq!(numeric_suffix("0xFFubyte"), "ubyte");
        assert_eq!(numeric_suffix("0x7Fsbyte"), "sbyte");
        assert_eq!(numeric_suffix("0xFFb"), "");
        for source in [
            "0x10hf",
            "0b1hm",
            "0x10fx",
            "0b10fx",
            "0x10qfx",
            "0xbyte",
            "0xFF_byte",
            "0xFFByte",
            "1.5n",
            "1.5I",
            "'é'B",
            "\"é\"B",
            "$\"x\"B",
            "'ab'B",
            "\"\\xff\"",
            "'\\xff'",
            "\"\\x1\"B",
            "\"\\xzz\"B",
        ] {
            assert_eq!(lex(source).unwrap_err().code, "E0001", "{source}");
        }
    }

    #[test]
    fn rejects_malformed_tokens() {
        for source in [
            "/*", "1__2", "1_", "0x", "0b2", "1e+", "1abc", "日本", "\"x",
        ] {
            assert!(lex(source).is_err(), "{source}");
        }
    }

    #[test]
    fn preserves_utf16_units_and_utf8_scalars_in_separate_literals() {
        let tokens = lex(r#""😀\uD83D\uDE00\uD800\u{dc00}\0" u8"😀\u{1f600}\0""#).unwrap();
        assert_eq!(
            tokens[0].kind,
            TokenKind::String(StringLiteral::Utf16(vec![
                0xd83d, 0xde00, 0xd83d, 0xde00, 0xd800, 0xdc00, 0,
            ]))
        );
        assert_eq!(
            tokens[1].kind,
            TokenKind::String(StringLiteral::Utf8("😀😀\0".into()))
        );
        assert_eq!(
            lex(r#""\u{00000001f600}""#).unwrap()[0].kind,
            TokenKind::String(StringLiteral::Utf16(vec![0xd83d, 0xde00]))
        );
    }

    #[test]
    fn rejects_invalid_unicode_without_replacing_surrogates() {
        for source in [
            r#""\u""#,
            r#""\u123""#,
            r#""\u12xz""#,
            r#""\u{}""#,
            r#""\u{110000}""#,
            r#""\u{ffffffffffffffff}""#,
            r#""\u{12""#,
            r#"u8"\u{d800}""#,
            r#"u8"\u{dfff}""#,
            r#"u8"\uD800""#,
            r#"u8"\u{0000000}""#,
        ] {
            assert_eq!(lex(source).unwrap_err().code, "E0001", "{source}");
        }
        let (tokens, errors) = lex_all("u8\"\\u{d800}\" junk\n42");
        assert_eq!(errors.len(), 1);
        assert_eq!(tokens[0].kind, TokenKind::Integer("42".into()));
    }

    #[test]
    fn accepts_the_source_limit_and_rejects_one_extra_byte() {
        let mut source = " ".repeat(MAX_SOURCE_BYTES);
        assert!(lex(&source).is_ok());
        source.push(' ');
        assert_eq!(lex(&source).unwrap_err().code, "E0003");
    }
}
