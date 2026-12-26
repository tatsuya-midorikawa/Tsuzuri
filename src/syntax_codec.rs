//! The binary form of a parsed `Program` that the frontend cache stores (G17).
//!
//! The codec is written by hand so that it needs no crate. Every syntax type that `Program`
//! reaches has a `Wire` impl; the impls destructure every struct and match every enum variant
//! without a wildcard, so a new field or variant fails to compile here until it is encoded.
//! Enum tags are the variants' declaration order as one byte, integers are unsigned LEB128,
//! strings and sequences are a length followed by their contents.
//!
//! `Mode::Full` writes everything except the source index of spans, which `decode` sets to the
//! source being decoded, so a file keeps its entry when files are added or removed. A span of
//! another source cannot be encoded. `Mode::Interface` also leaves out spans, documentation,
//! function bodies, tests, benches, the entry code and the bodies of instance methods: what
//! other modules can observe (D6). It is only encoded, for `frontend_cache::interface_hash`.
//!
//! Changing the encoding changes `pins_encoding_format` and requires bumping
//! `frontend_cache::FRONTEND_FORMAT`.

use crate::diagnostic::Span;
use crate::syntax::*;

/// The deepest nesting of recursive syntax (expressions, patterns, types, computation blocks
/// and kinds) that the codec reads or writes. The parser bounds every chain to `MAX_NESTING`.
pub(crate) const MAX_DEPTH: u32 = 4 * MAX_NESTING as u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Full,
    Interface,
}

/// A corrupt or unsupported encoding. Callers treat it as a cache miss and do not store.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Invalid;

pub(crate) struct Writer {
    bytes: Vec<u8>,
    mode: Mode,
    source: usize,
    depth: u32,
    limit: u32,
    /// The variants written, by enum, so tests can check that a corpus reaches every one.
    #[cfg(test)]
    seen: std::collections::BTreeSet<(&'static str, u8)>,
}

pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    source: usize,
    depth: u32,
}

pub(crate) trait Wire: Sized {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid>;
    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid>;
}

/// Encodes `program`, parsed as source `source`, in `mode`.
pub(crate) fn encode(program: &Program, source: usize, mode: Mode) -> Result<Vec<u8>, Invalid> {
    encode_value(program, source, mode)
}

/// Encodes any syntax value in `mode` for `source`.
pub(crate) fn encode_value<T: Wire>(
    value: &T,
    source: usize,
    mode: Mode,
) -> Result<Vec<u8>, Invalid> {
    let mut out = Writer::new(mode, source, MAX_DEPTH);
    value.put(&mut out)?;
    Ok(out.bytes)
}

#[cfg(test)]
fn encode_within(
    program: &Program,
    source: usize,
    mode: Mode,
    limit: u32,
) -> Result<Vec<u8>, Invalid> {
    let mut out = Writer::new(mode, source, limit);
    program.put(&mut out)?;
    Ok(out.bytes)
}

/// Decodes a `Mode::Full` encoding as the program of source `source`.
pub(crate) fn decode(bytes: &[u8], source: usize) -> Result<Program, Invalid> {
    let mut input = Reader {
        bytes,
        at: 0,
        source,
        depth: 0,
    };
    let program = Program::get(&mut input)?;
    if input.at != bytes.len() {
        return Err(Invalid);
    }
    Ok(program)
}

impl Writer {
    fn new(mode: Mode, source: usize, limit: u32) -> Self {
        Self {
            bytes: Vec::new(),
            mode,
            source,
            depth: 0,
            limit,
            #[cfg(test)]
            seen: std::collections::BTreeSet::new(),
        }
    }

    fn byte(&mut self, value: u8) {
        self.bytes.push(value);
    }

    /// The tag of a variant of the enum `name`.
    fn tag(&mut self, name: &'static str, tag: u8) {
        #[cfg(test)]
        self.seen.insert((name, tag));
        #[cfg(not(test))]
        let _ = name;
        self.bytes.push(tag);
    }

    fn number(&mut self, mut value: u128) {
        loop {
            let low = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                self.bytes.push(low);
                return;
            }
            self.bytes.push(low | 0x80);
        }
    }

    fn full(&self) -> bool {
        self.mode == Mode::Full
    }

    fn enter(&mut self) -> Result<(), Invalid> {
        if self.depth >= self.limit {
            return Err(Invalid);
        }
        self.depth += 1;
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8, Invalid> {
        let byte = *self.bytes.get(self.at).ok_or(Invalid)?;
        self.at += 1;
        Ok(byte)
    }

    /// An unsigned LEB128 number of at most 128 bits in its shortest form.
    fn number(&mut self) -> Result<u128, Invalid> {
        let mut value = 0u128;
        for shift in (0..128).step_by(7) {
            let byte = self.byte()?;
            let bits = u128::from(byte & 0x7f);
            if shift == 126 && bits > 0b11 {
                return Err(Invalid);
            }
            value |= bits << shift;
            if byte & 0x80 == 0 {
                return if byte == 0 && shift != 0 {
                    Err(Invalid)
                } else {
                    Ok(value)
                };
            }
        }
        Err(Invalid)
    }

    /// A length prefix. Every encoded element takes at least one byte, so a length beyond
    /// the remaining bytes is corrupt; checking it first bounds every allocation.
    fn length(&mut self) -> Result<usize, Invalid> {
        let length = usize::try_from(self.number()?).map_err(|_| Invalid)?;
        if length > self.bytes.len() - self.at {
            return Err(Invalid);
        }
        Ok(length)
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], Invalid> {
        let bytes = self.bytes.get(self.at..self.at + length).ok_or(Invalid)?;
        self.at += length;
        Ok(bytes)
    }

    fn enter(&mut self) -> Result<(), Invalid> {
        if self.depth >= MAX_DEPTH {
            return Err(Invalid);
        }
        self.depth += 1;
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }
}

/// Reads one level of recursive syntax, keeping `enter` and `leave` paired on every path.
fn nested<T>(
    input: &mut Reader<'_>,
    read: impl FnOnce(&mut Reader<'_>) -> Result<T, Invalid>,
) -> Result<T, Invalid> {
    input.enter()?;
    let value = read(input);
    input.leave();
    value
}

/// Writes one level of recursive syntax.
fn nest(
    out: &mut Writer,
    write: impl FnOnce(&mut Writer) -> Result<(), Invalid>,
) -> Result<(), Invalid> {
    out.enter()?;
    let result = write(out);
    out.leave();
    result
}

/// Calls `read` in a frame of its own, which keeps the frames of the large enum decoders on
/// the recursion path small in debug builds (their tests run on 2 MiB stacks).
fn variant<T>(
    input: &mut Reader<'_>,
    read: impl FnOnce(&mut Reader<'_>) -> Result<T, Invalid>,
) -> Result<T, Invalid> {
    read(input)
}

macro_rules! integers {
    ($($type:ty),+) => {
        $(
            impl Wire for $type {
                fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
                    out.number(*self as u128);
                    Ok(())
                }

                fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
                    <$type>::try_from(input.number()?).map_err(|_| Invalid)
                }
            }
        )+
    };
}

integers!(u8, u16, u32, u64, usize, u128);

/// A fieldless enum, tagged by its declaration order. The `match` in `put` lists every variant.
macro_rules! unit_enum {
    ($name:ident { $($variant:ident),+ $(,)? }) => {
        impl Wire for $name {
            fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
                let tag = match self {
                    $($name::$variant => $name::$variant as u8,)+
                };
                out.tag(stringify!($name), tag);
                Ok(())
            }

            fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
                let tag = input.byte()?;
                [$($name::$variant),+]
                    .into_iter()
                    .find(|variant| *variant as u8 == tag)
                    .ok_or(Invalid)
            }
        }
    };
}

unit_enum!(SourceKind {
    Code,
    TypeClass,
    Computation
});
unit_enum!(Provenance { User, Generated });
unit_enum!(Visibility { Public, Private });
unit_enum!(HandleKind {
    Owned,
    Copy,
    Local,
    Main,
    ObjcLocal,
    ObjcSync,
    ObjcMain,
    Interface
});
unit_enum!(DataAccess { Read, Address });
unit_enum!(LinkKind { Library, Framework });
unit_enum!(CfgKey { Os, Arch, Family });
unit_enum!(ContractKind {
    Requires,
    Ensures,
    Refines,
    Returns
});
unit_enum!(FixLevel {
    Certain,
    Likely,
    Unavailable
});
unit_enum!(NoncanonicalKind {
    BareRange,
    ShortSuffix,
    SymbolicBorrow,
    SymbolicDeref,
    SymbolicReferenceType,
    LegacyLambda,
    LegacyBareSliceRange,
    BareSliceRangeMeaningChanged
});
unit_enum!(Recursion { None, Rec, And });
unit_enum!(DeriveClass {
    Eq,
    Ord,
    Display,
    Hash,
    Default,
    Encode,
    Decode,
    Arbitrary
});
unit_enum!(UnaryOp {
    Negate,
    Not,
    BitNot,
    Plus
});
unit_enum!(BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    ShiftLeft,
    ShiftRight,
    ShiftRightUnsigned,
    Power,
    Pipe,
});
unit_enum!(MatchOrigin {
    Explicit,
    FunctionGuard,
    LambdaDestructuring,
    ComputationDestructuring,
    ForDestructuring,
    LetDestructuring,
    Internal,
    IfLet,
    MatchLambda,
    WhileLet,
    LetElse,
});
unit_enum!(Notation { Symbol, Keyword });
unit_enum!(FormatAlign {
    Left,
    Right,
    Center
});
unit_enum!(FormatKind {
    LowerHex,
    UpperHex,
    Octal,
    Binary,
    Exponent,
    Fixed,
});

impl Wire for bool {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        out.byte(u8::from(*self));
        Ok(())
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        match input.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            2..=u8::MAX => Err(Invalid),
        }
    }
}

impl Wire for char {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        u32::from(*self).put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        char::from_u32(u32::get(input)?).ok_or(Invalid)
    }
}

impl Wire for String {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        out.number(self.len() as u128);
        out.bytes.extend_from_slice(self.as_bytes());
        Ok(())
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let length = input.length()?;
        String::from_utf8(input.take(length)?.to_vec()).map_err(|_| Invalid)
    }
}

impl Wire for Box<str> {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        out.number(self.len() as u128);
        out.bytes.extend_from_slice(self.as_bytes());
        Ok(())
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        String::get(input).map(String::into_boxed_str)
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        out.number(self.len() as u128);
        self.iter().try_for_each(|value| value.put(out))
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let length = input.length()?;
        let mut values = Vec::new();
        for _ in 0..length {
            values.push(T::get(input)?);
        }
        Ok(values)
    }
}

impl<T: Wire> Wire for Box<[T]> {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        out.number(self.len() as u128);
        self.iter().try_for_each(|value| value.put(out))
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Vec::get(input).map(Vec::into_boxed_slice)
    }
}

impl<T: Wire> Wire for Box<T> {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        (**self).put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        T::get(input).map(Box::new)
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        match self {
            None => {
                out.byte(0);
                Ok(())
            }
            Some(value) => {
                out.byte(1);
                value.put(out)
            }
        }
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        match input.byte()? {
            0 => Ok(None),
            1 => T::get(input).map(Some),
            2..=u8::MAX => Err(Invalid),
        }
    }
}

impl<A: Wire, B: Wire> Wire for (A, B) {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        self.0.put(out)?;
        self.1.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok((A::get(input)?, B::get(input)?))
    }
}

impl<A: Wire, B: Wire, C: Wire> Wire for (A, B, C) {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        self.0.put(out)?;
        self.1.put(out)?;
        self.2.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok((A::get(input)?, B::get(input)?, C::get(input)?))
    }
}

impl Wire for Span {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Span { start, end, source } = *self;
        if !out.full() {
            return Ok(());
        }
        start.put(out)?;
        end.put(out)?;
        match source {
            None => out.byte(0),
            Some(source) if source == out.source => out.byte(1),
            Some(_) => return Err(Invalid),
        }
        Ok(())
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let start = usize::get(input)?;
        let end = usize::get(input)?;
        let source = match input.byte()? {
            0 => None,
            1 => Some(input.source),
            2..=u8::MAX => return Err(Invalid),
        };
        Ok(Span { start, end, source })
    }
}

impl Wire for Documentation {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Documentation { text, span } = self;
        text.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(Documentation {
            text: String::get(input)?,
            span: Span::get(input)?,
        })
    }
}

/// Documentation comments are not part of the interface.
fn put_doc(doc: &Option<Documentation>, out: &mut Writer) -> Result<(), Invalid> {
    if out.full() { doc.put(out) } else { Ok(()) }
}

impl Wire for Ident {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Ident {
            text,
            span,
            provenance,
        } = self;
        text.put(out)?;
        span.put(out)?;
        provenance.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(Ident {
            text: String::get(input)?,
            span: Span::get(input)?,
            provenance: Provenance::get(input)?,
        })
    }
}

impl Wire for Program {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Program {
            source_kind,
            namespace,
            usings,
            type_aliases,
            constants,
            externs,
            extern_types,
            extern_interfaces,
            extern_classes,
            extern_categories,
            extern_protocols,
            records,
            unions,
            functions,
            classes,
            instances,
            active_patterns,
            tests,
            benches,
            entry,
            dyn_types,
            uses_anonymous_unions,
            cpu_attributes,
            codegen_attributes,
            effect_attributes,
            trusted,
            extern_counts,
            c_layouts,
            links,
            weaks,
            last_error,
            returns_retained,
            cfg_attributes,
            noncanonical,
            aliases,
            declaration_starts,
            aligned_statements,
        } = self;
        source_kind.put(out)?;
        namespace.put(out)?;
        usings.put(out)?;
        type_aliases.put(out)?;
        constants.put(out)?;
        externs.put(out)?;
        extern_types.put(out)?;
        extern_interfaces.put(out)?;
        extern_classes.put(out)?;
        extern_categories.put(out)?;
        extern_protocols.put(out)?;
        records.put(out)?;
        unions.put(out)?;
        functions.put(out)?;
        classes.put(out)?;
        instances.put(out)?;
        active_patterns.put(out)?;
        if out.full() {
            tests.put(out)?;
            benches.put(out)?;
            entry.put(out)?;
        }
        dyn_types.put(out)?;
        // In both modes: a body that writes `(A | B)` or `:? T` makes the checker synthesize
        // declarations for the whole program (A24), so the interface hash must see it.
        uses_anonymous_unions.put(out)?;
        cpu_attributes.put(out)?;
        codegen_attributes.put(out)?;
        effect_attributes.put(out)?;
        trusted.put(out)?;
        extern_counts.put(out)?;
        c_layouts.put(out)?;
        links.put(out)?;
        weaks.put(out)?;
        last_error.put(out)?;
        returns_retained.put(out)?;
        // In both modes: which declarations a target sees is part of what other modules observe.
        cfg_attributes.put(out)?;
        aliases.put(out)?;
        // Positions, like spans: only in `Mode::Full` (the REPL splits inputs with them, G13).
        if out.full() {
            declaration_starts.put(out)?;
            aligned_statements.put(out)?;
            noncanonical.put(out)?;
        }
        Ok(())
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(Program {
            source_kind: Option::get(input)?,
            namespace: Option::get(input)?,
            usings: Vec::get(input)?,
            type_aliases: Vec::get(input)?,
            constants: Vec::get(input)?,
            externs: Vec::get(input)?,
            extern_types: Vec::get(input)?,
            extern_interfaces: Vec::get(input)?,
            extern_classes: Vec::get(input)?,
            extern_categories: Vec::get(input)?,
            extern_protocols: Vec::get(input)?,
            records: Vec::get(input)?,
            unions: Vec::get(input)?,
            functions: Vec::get(input)?,
            classes: Vec::get(input)?,
            instances: Vec::get(input)?,
            active_patterns: Vec::get(input)?,
            tests: Vec::get(input)?,
            benches: Vec::get(input)?,
            entry: Option::get(input)?,
            dyn_types: Vec::get(input)?,
            uses_anonymous_unions: bool::get(input)?,
            cpu_attributes: Vec::get(input)?,
            codegen_attributes: Vec::get(input)?,
            effect_attributes: Vec::get(input)?,
            trusted: Vec::get(input)?,
            extern_counts: Vec::get(input)?,
            c_layouts: Vec::get(input)?,
            links: Vec::get(input)?,
            weaks: Vec::get(input)?,
            last_error: Vec::get(input)?,
            returns_retained: Vec::get(input)?,
            cfg_attributes: Vec::get(input)?,
            aliases: Vec::get(input)?,
            declaration_starts: Vec::get(input)?,
            aligned_statements: Vec::get(input)?,
            noncanonical: Vec::get(input)?,
        })
    }
}

impl Wire for CfgAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let CfgAttribute {
            declaration,
            predicates,
            span,
        } = self;
        declaration.put(out)?;
        predicates.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(CfgAttribute {
            declaration: CfgDeclaration::get(input)?,
            predicates: Vec::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for CfgDeclaration {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let (tag, index) = match *self {
            CfgDeclaration::Using(index) => (0, index),
            CfgDeclaration::TypeAlias(index) => (1, index),
            CfgDeclaration::Constant(index) => (2, index),
            CfgDeclaration::Extern(index) => (3, index),
            CfgDeclaration::ExternType(index) => (4, index),
            CfgDeclaration::ExternInterface(index) => (5, index),
            CfgDeclaration::ExternClass(index) => (6, index),
            CfgDeclaration::ExternCategory(index) => (7, index),
            CfgDeclaration::ExternProtocol(index) => (8, index),
            CfgDeclaration::Record(index) => (9, index),
            CfgDeclaration::Union(index) => (10, index),
            CfgDeclaration::Function(index) => (11, index),
            CfgDeclaration::Class(index) => (12, index),
            CfgDeclaration::Instance(index) => (13, index),
            CfgDeclaration::Test(index) => (14, index),
            CfgDeclaration::Bench(index) => (15, index),
        };
        out.tag("CfgDeclaration", tag);
        index.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let tag = input.byte()?;
        let index = usize::get(input)?;
        Ok(match tag {
            0 => CfgDeclaration::Using(index),
            1 => CfgDeclaration::TypeAlias(index),
            2 => CfgDeclaration::Constant(index),
            3 => CfgDeclaration::Extern(index),
            4 => CfgDeclaration::ExternType(index),
            5 => CfgDeclaration::ExternInterface(index),
            6 => CfgDeclaration::ExternClass(index),
            7 => CfgDeclaration::ExternCategory(index),
            8 => CfgDeclaration::ExternProtocol(index),
            9 => CfgDeclaration::Record(index),
            10 => CfgDeclaration::Union(index),
            11 => CfgDeclaration::Function(index),
            12 => CfgDeclaration::Class(index),
            13 => CfgDeclaration::Instance(index),
            14 => CfgDeclaration::Test(index),
            15 => CfgDeclaration::Bench(index),
            _ => return Err(Invalid),
        })
    }
}

impl Wire for CfgPredicate {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        match self {
            CfgPredicate::Equals(key, value) => {
                out.tag("CfgPredicate", 0);
                key.put(out)?;
                let index = key.values().iter().position(|known| known == value);
                index.ok_or(Invalid)?.put(out)
            }
            CfgPredicate::All(predicates) => {
                out.tag("CfgPredicate", 1);
                predicates.put(out)
            }
            CfgPredicate::Any(predicates) => {
                out.tag("CfgPredicate", 2);
                predicates.put(out)
            }
            CfgPredicate::Not(predicate) => {
                out.tag("CfgPredicate", 3);
                predicate.put(out)
            }
        }
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        cfg_predicate(input, 1)
    }
}

/// A `@cfg` predicate at nesting `depth`. Like the parser, the decoder reads at most
/// `MAX_CFG_DEPTH` levels, so that a corrupt entry cannot nest deeper than a source (E32).
fn cfg_predicate(input: &mut Reader<'_>, depth: usize) -> Result<CfgPredicate, Invalid> {
    if depth > MAX_CFG_DEPTH {
        return Err(Invalid);
    }
    Ok(match input.byte()? {
        0 => {
            let key = CfgKey::get(input)?;
            let value = *key.values().get(usize::get(input)?).ok_or(Invalid)?;
            CfgPredicate::Equals(key, value)
        }
        tag @ (1 | 2) => {
            let length = input.length()?;
            let mut predicates = Vec::new();
            for _ in 0..length {
                predicates.push(cfg_predicate(input, depth + 1)?);
            }
            if tag == 1 {
                CfgPredicate::All(predicates)
            } else {
                CfgPredicate::Any(predicates)
            }
        }
        3 => CfgPredicate::Not(Box::new(cfg_predicate(input, depth + 1)?)),
        _ => return Err(Invalid),
    })
}

impl Wire for TextEdit {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let TextEdit { span, text } = self;
        span.put(out)?;
        text.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(TextEdit {
            span: Span::get(input)?,
            text: String::get(input)?,
        })
    }
}

impl Wire for Noncanonical {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Noncanonical {
            kind,
            span,
            spelling,
            canonical,
            level,
            edits,
        } = self;
        kind.put(out)?;
        span.put(out)?;
        spelling.put(out)?;
        canonical.put(out)?;
        level.put(out)?;
        edits.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(Noncanonical {
            kind: NoncanonicalKind::get(input)?,
            span: Span::get(input)?,
            spelling: String::get(input)?,
            canonical: String::get(input)?,
            level: FixLevel::get(input)?,
            edits: Vec::get(input)?,
        })
    }
}

impl Wire for TrustedAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let TrustedAttribute {
            target,
            properties,
            span,
        } = self;
        target.put(out)?;
        out.byte(*properties);
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let target = Ident::get(input)?;
        let properties = input.byte()?;
        if properties >> TRUSTED_PROPERTIES.len() != 0 {
            return Err(Invalid);
        }
        Ok(TrustedAttribute {
            target,
            properties,
            span: Span::get(input)?,
        })
    }
}

impl Wire for CountLength {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        out.byte(match self {
            CountLength::I32 => 0,
            CountLength::I32U => 1,
            CountLength::I64 => 2,
            CountLength::I64U => 3,
            CountLength::None => 4,
        });
        Ok(())
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        match input.byte()? {
            0 => Ok(CountLength::I32),
            1 => Ok(CountLength::I32U),
            2 => Ok(CountLength::I64),
            3 => Ok(CountLength::I64U),
            4 => Ok(CountLength::None),
            _ => Err(Invalid),
        }
    }
}

impl Wire for CountAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let CountAttribute {
            target,
            position,
            length,
            span,
        } = self;
        target.put(out)?;
        u64::from(*position).put(out)?;
        length.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let target = Ident::get(input)?;
        let raw = u64::get(input)?;
        let position = u32::try_from(raw).map_err(|_| Invalid)?;
        let length = CountLength::get(input)?;
        Ok(CountAttribute {
            target,
            position,
            length,
            span: Span::get(input)?,
        })
    }
}

impl Wire for CLayoutAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let CLayoutAttribute { target, pack, span } = self;
        target.put(out)?;
        pack.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let target = Ident::get(input)?;
        let pack = Option::<u8>::get(input)?;
        Ok(CLayoutAttribute {
            target,
            pack,
            span: Span::get(input)?,
        })
    }
}

impl Wire for LinkAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let LinkAttribute {
            target,
            kind,
            library,
            span,
            name_span,
        } = self;
        target.put(out)?;
        kind.put(out)?;
        library.put(out)?;
        span.put(out)?;
        name_span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let target = Ident::get(input)?;
        let kind = LinkKind::get(input)?;
        let library = String::get(input)?;
        let span = Span::get(input)?;
        let name_span = Span::get(input)?;
        Ok(LinkAttribute {
            target,
            kind,
            library,
            span,
            name_span,
        })
    }
}

impl Wire for WeakAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let WeakAttribute { target, span } = self;
        target.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(WeakAttribute {
            target: Ident::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for LastErrorAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let LastErrorAttribute { target, span } = self;
        target.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(LastErrorAttribute {
            target: Ident::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for CodegenAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let CodegenAttribute {
            function,
            kind,
            span,
        } = self;
        function.put(out)?;
        let tag = match kind {
            CodegenHintKind::Inline(InlineHint::Hint) => 0,
            CodegenHintKind::Inline(InlineHint::Always) => 1,
            CodegenHintKind::Inline(InlineHint::Never) => 2,
            CodegenHintKind::Cold => 3,
        };
        out.byte(tag);
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let function = Ident::get(input)?;
        let kind = match input.byte()? {
            0 => CodegenHintKind::Inline(InlineHint::Hint),
            1 => CodegenHintKind::Inline(InlineHint::Always),
            2 => CodegenHintKind::Inline(InlineHint::Never),
            3 => CodegenHintKind::Cold,
            4..=u8::MAX => return Err(Invalid),
        };
        Ok(CodegenAttribute {
            function,
            kind,
            span: Span::get(input)?,
        })
    }
}

impl Wire for EffectAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let EffectAttribute {
            function,
            kind,
            span,
        } = self;
        function.put(out)?;
        out.byte(*kind as u8);
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let function = Ident::get(input)?;
        let kind = match input.byte()? {
            0 => EffectKind::NoAlloc,
            1 => EffectKind::NoCopy,
            2 => EffectKind::NoTrap,
            3 => EffectKind::Terminates,
            4..=u8::MAX => return Err(Invalid),
        };
        Ok(EffectAttribute {
            function,
            kind,
            span: Span::get(input)?,
        })
    }
}

impl Wire for CpuAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let CpuAttribute { function, levels } = self;
        function.put(out)?;
        levels.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(CpuAttribute {
            function: Ident::get(input)?,
            levels: u8::get(input)?,
        })
    }
}

impl Wire for NamespaceDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let NamespaceDecl { path, span } = self;
        path.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(NamespaceDecl {
            path: Ident::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for TestDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let TestDecl {
            name,
            name_span,
            body,
            span,
        } = self;
        name.put(out)?;
        name_span.put(out)?;
        body.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(TestDecl {
            name: String::get(input)?,
            name_span: Span::get(input)?,
            body: Expr::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for BenchDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let BenchDecl {
            name,
            name_span,
            body,
            span,
        } = self;
        name.put(out)?;
        name_span.put(out)?;
        body.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(BenchDecl {
            name: String::get(input)?,
            name_span: Span::get(input)?,
            body: Expr::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for ActivePattern {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ActivePattern {
            cases,
            function,
            partial,
        } = self;
        cases.put(out)?;
        function.put(out)?;
        partial.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ActivePattern {
            cases: Vec::get(input)?,
            function: String::get(input)?,
            partial: bool::get(input)?,
        })
    }
}

impl Wire for TypeAliasDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let TypeAliasDecl {
            doc,
            visibility,
            newtype,
            name,
            parameters,
            target,
            derives,
        } = self;
        put_doc(doc, out)?;
        visibility.put(out)?;
        newtype.put(out)?;
        name.put(out)?;
        parameters.put(out)?;
        target.put(out)?;
        derives.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(TypeAliasDecl {
            doc: Option::get(input)?,
            visibility: Visibility::get(input)?,
            newtype: Option::get(input)?,
            name: Ident::get(input)?,
            parameters: Vec::get(input)?,
            target: TypeExpr::get(input)?,
            derives: Vec::get(input)?,
        })
    }
}

impl Wire for ConstDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ConstDecl {
            doc,
            visibility,
            name,
            ty,
            value,
        } = self;
        put_doc(doc, out)?;
        visibility.put(out)?;
        name.put(out)?;
        ty.put(out)?;
        value.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ConstDecl {
            doc: Option::get(input)?,
            visibility: Visibility::get(input)?,
            name: Ident::get(input)?,
            ty: TypeExpr::get(input)?,
            value: Expr::get(input)?,
        })
    }
}

impl Wire for PackedWidth {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let tag = match self {
            PackedWidth::I8U => 0,
            PackedWidth::I16U => 1,
            PackedWidth::I32U => 2,
            PackedWidth::I64U => 3,
            PackedWidth::I128U => 4,
        };
        out.tag("PackedWidth", tag);
        Ok(())
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        match input.byte()? {
            0 => Ok(PackedWidth::I8U),
            1 => Ok(PackedWidth::I16U),
            2 => Ok(PackedWidth::I32U),
            3 => Ok(PackedWidth::I64U),
            4 => Ok(PackedWidth::I128U),
            5..=u8::MAX => Err(Invalid),
        }
    }
}

impl Wire for RecordDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let RecordDecl {
            doc,
            visibility,
            packed,
            soa,
            name,
            parameters,
            regions,
            fields,
            derives,
        } = self;
        put_doc(doc, out)?;
        visibility.put(out)?;
        packed.put(out)?;
        soa.put(out)?;
        name.put(out)?;
        parameters.put(out)?;
        regions.put(out)?;
        fields.put(out)?;
        derives.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(RecordDecl {
            doc: Option::get(input)?,
            visibility: Visibility::get(input)?,
            packed: Option::get(input)?,
            soa: Option::get(input)?,
            name: Ident::get(input)?,
            parameters: Vec::get(input)?,
            regions: Vec::get(input)?,
            fields: Vec::get(input)?,
            derives: Vec::get(input)?,
        })
    }
}

impl Wire for UnionDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let UnionDecl {
            doc,
            visibility,
            name,
            parameters,
            regions,
            cases,
            derives,
        } = self;
        put_doc(doc, out)?;
        visibility.put(out)?;
        name.put(out)?;
        parameters.put(out)?;
        regions.put(out)?;
        cases.put(out)?;
        derives.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(UnionDecl {
            doc: Option::get(input)?,
            visibility: Visibility::get(input)?,
            name: Ident::get(input)?,
            parameters: Vec::get(input)?,
            regions: Vec::get(input)?,
            cases: Vec::get(input)?,
            derives: Vec::get(input)?,
        })
    }
}

impl Wire for UnionCaseDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let UnionCaseDecl {
            name,
            payload,
            json,
        } = self;
        name.put(out)?;
        payload.put(out)?;
        json.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(UnionCaseDecl {
            name: Ident::get(input)?,
            payload: Option::get(input)?,
            json: Option::get(input)?,
        })
    }
}

impl Wire for FunctionDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let FunctionDecl {
            doc,
            name,
            type_parameters,
            regions,
            recursion,
            visibility,
            exported,
            constant,
            pure,
            parameters,
            result,
            constraints,
            body,
            contracts,
        } = self;
        put_doc(doc, out)?;
        name.put(out)?;
        type_parameters.put(out)?;
        regions.put(out)?;
        recursion.put(out)?;
        visibility.put(out)?;
        exported.put(out)?;
        constant.put(out)?;
        pure.put(out)?;
        if out.full() {
            parameters.put(out)?;
        } else {
            // The name of a pattern parameter holds the position of its pattern (`$lambda149`
            // for `\() -> ..`, `parse_control`). Like a span, the position is not part of the
            // interface: an edit of a body above the function does not change it.
            let named: Vec<Parameter> = parameters
                .iter()
                .map(|parameter| {
                    let mut parameter = parameter.clone();
                    if parameter.name.provenance == Provenance::Generated {
                        let name = &mut parameter.name.text;
                        name.truncate(name.trim_end_matches(|c: char| c.is_ascii_digit()).len());
                    }
                    parameter
                })
                .collect();
            named.put(out)?;
        }
        result.put(out)?;
        constraints.put(out)?;
        if out.full() {
            body.put(out)?;
            contracts.put(out)?;
        } else {
            let static_contracts: Vec<ContractClause> = contracts
                .iter()
                .filter(|clause| clause.kind.is_static())
                .cloned()
                .collect();
            static_contracts.put(out)?;
        }
        Ok(())
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(FunctionDecl {
            doc: Option::get(input)?,
            name: Ident::get(input)?,
            type_parameters: Vec::get(input)?,
            regions: Vec::get(input)?,
            recursion: Option::get(input)?,
            visibility: Visibility::get(input)?,
            exported: bool::get(input)?,
            constant: bool::get(input)?,
            pure: bool::get(input)?,
            parameters: Vec::get(input)?,
            result: TypeExpr::get(input)?,
            constraints: Vec::get(input)?,
            body: Expr::get(input)?,
            contracts: Vec::get(input)?,
        })
    }
}

impl Wire for ContractClause {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ContractClause {
            kind,
            binder,
            condition,
            text,
            span,
        } = self;
        kind.put(out)?;
        binder.put(out)?;
        condition.put(out)?;
        text.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ContractClause {
            kind: ContractKind::get(input)?,
            binder: Option::get(input)?,
            condition: Expr::get(input)?,
            text: String::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for SignatureDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let SignatureDecl {
            doc,
            name,
            regions,
            recursion,
            visibility,
            exported,
            constant,
            pure,
            parameters,
            result,
            constraints,
            link,
            view,
            data,
        } = self;
        put_doc(doc, out)?;
        name.put(out)?;
        regions.put(out)?;
        recursion.put(out)?;
        visibility.put(out)?;
        exported.put(out)?;
        constant.put(out)?;
        pure.put(out)?;
        parameters.put(out)?;
        result.put(out)?;
        constraints.put(out)?;
        link.put(out)?;
        view.put(out)?;
        data.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(SignatureDecl {
            doc: Option::get(input)?,
            name: Ident::get(input)?,
            regions: Vec::get(input)?,
            recursion: Option::get(input)?,
            visibility: Visibility::get(input)?,
            exported: bool::get(input)?,
            constant: bool::get(input)?,
            pure: bool::get(input)?,
            parameters: Vec::get(input)?,
            result: TypeExpr::get(input)?,
            constraints: Vec::get(input)?,
            link: Option::get(input)?,
            view: bool::get(input)?,
            data: Option::get(input)?,
        })
    }
}

impl Wire for LinkName {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let LinkName {
            module,
            symbol,
            span,
        } = self;
        module.put(out)?;
        symbol.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(LinkName {
            module: Option::get(input)?,
            symbol: String::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for ExternTypeDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ExternTypeDecl {
            doc,
            visibility,
            kind,
            kind_span,
            name,
        } = self;
        put_doc(doc, out)?;
        visibility.put(out)?;
        kind.put(out)?;
        kind_span.put(out)?;
        name.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ExternTypeDecl {
            doc: Option::get(input)?,
            visibility: Visibility::get(input)?,
            kind: HandleKind::get(input)?,
            kind_span: Option::get(input)?,
            name: Ident::get(input)?,
        })
    }
}

impl Wire for ExternInterfaceDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ExternInterfaceDecl {
            doc,
            visibility,
            name,
            base,
            iid,
            methods,
            trusted,
        } = self;
        put_doc(doc, out)?;
        visibility.put(out)?;
        name.put(out)?;
        base.put(out)?;
        for byte in &iid.0 {
            byte.put(out)?;
        }
        iid.1.put(out)?;
        methods.put(out)?;
        trusted.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let doc = Option::get(input)?;
        let visibility = Visibility::get(input)?;
        let name = Ident::get(input)?;
        let base = TypeExpr::get(input)?;
        let mut iid_bytes = [0u8; 16];
        for slot in &mut iid_bytes {
            *slot = u8::get(input)?;
        }
        let iid_span = Span::get(input)?;
        Ok(ExternInterfaceDecl {
            doc,
            visibility,
            name,
            base,
            iid: (iid_bytes, iid_span),
            methods: Vec::get(input)?,
            trusted: Option::get(input)?,
        })
    }
}

impl Wire for InterfaceMethod {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let InterfaceMethod {
            doc,
            counts,
            name,
            parameters,
            result,
        } = self;
        put_doc(doc, out)?;
        counts.len().put(out)?;
        for (pos, len, span) in counts {
            pos.put(out)?;
            (match len {
                CountLength::I32 => 0u8,
                CountLength::I32U => 1u8,
                CountLength::I64 => 2u8,
                CountLength::I64U => 3u8,
                CountLength::None => 4u8,
            })
            .put(out)?;
            span.put(out)?;
        }
        name.put(out)?;
        parameters.put(out)?;
        result.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        let doc = Option::get(input)?;
        let n = usize::get(input)?;
        let mut counts = Vec::with_capacity(n.min(64));
        for _ in 0..n {
            let pos = u32::get(input)?;
            let len = match u8::get(input)? {
                0 => CountLength::I32,
                1 => CountLength::I32U,
                2 => CountLength::I64,
                3 => CountLength::I64U,
                4 => CountLength::None,
                5..=u8::MAX => return Err(Invalid),
            };
            let span = Span::get(input)?;
            counts.push((pos, len, span));
        }
        Ok(InterfaceMethod {
            doc,
            counts,
            name: Ident::get(input)?,
            parameters: Vec::get(input)?,
            result: TypeExpr::get(input)?,
        })
    }
}

impl Wire for ExternClassDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ExternClassDecl {
            doc,
            visibility,
            runtime_name,
            export,
            sync,
            main,
            name,
            base,
            protocols,
            body,
            members,
            trusted,
            weak,
        } = self;
        put_doc(doc, out)?;
        visibility.put(out)?;
        runtime_name.put(out)?;
        export.put(out)?;
        sync.put(out)?;
        main.put(out)?;
        name.put(out)?;
        base.put(out)?;
        protocols.put(out)?;
        body.put(out)?;
        members.put(out)?;
        trusted.put(out)?;
        weak.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ExternClassDecl {
            doc: Option::get(input)?,
            visibility: Visibility::get(input)?,
            runtime_name: Option::get(input)?,
            export: Option::get(input)?,
            sync: Option::get(input)?,
            main: Option::get(input)?,
            name: Ident::get(input)?,
            base: TypeExpr::get(input)?,
            protocols: Vec::get(input)?,
            body: bool::get(input)?,
            members: Vec::get(input)?,
            trusted: Option::get(input)?,
            weak: Option::get(input)?,
        })
    }
}

impl Wire for ExternProtocolDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ExternProtocolDecl {
            doc,
            visibility,
            runtime_name,
            name,
            bases,
            body,
            members,
            trusted,
        } = self;
        put_doc(doc, out)?;
        visibility.put(out)?;
        runtime_name.put(out)?;
        name.put(out)?;
        bases.put(out)?;
        body.put(out)?;
        members.put(out)?;
        trusted.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ExternProtocolDecl {
            doc: Option::get(input)?,
            visibility: Visibility::get(input)?,
            runtime_name: Option::get(input)?,
            name: Ident::get(input)?,
            bases: Vec::get(input)?,
            body: bool::get(input)?,
            members: Vec::get(input)?,
            trusted: Option::get(input)?,
        })
    }
}

impl Wire for ExternCategoryDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ExternCategoryDecl {
            doc,
            visibility,
            name,
            class,
            members,
            trusted,
        } = self;
        put_doc(doc, out)?;
        visibility.put(out)?;
        name.put(out)?;
        class.put(out)?;
        members.put(out)?;
        trusted.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ExternCategoryDecl {
            doc: Option::get(input)?,
            visibility: Visibility::get(input)?,
            name: Ident::get(input)?,
            class: TypeExpr::get(input)?,
            members: Vec::get(input)?,
            trusted: Option::get(input)?,
        })
    }
}

impl Wire for ObjcMember {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ObjcMember {
            doc,
            returns,
            override_span,
            optional_span,
            class_method,
            selector,
            name,
            parameters,
            result,
            implementation,
        } = self;
        put_doc(doc, out)?;
        returns.put(out)?;
        override_span.put(out)?;
        optional_span.put(out)?;
        class_method.put(out)?;
        selector.put(out)?;
        name.put(out)?;
        parameters.put(out)?;
        result.put(out)?;
        implementation.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ObjcMember {
            doc: Option::get(input)?,
            returns: Option::get(input)?,
            override_span: Option::get(input)?,
            optional_span: Option::get(input)?,
            class_method: Option::get(input)?,
            selector: Option::get(input)?,
            name: Ident::get(input)?,
            parameters: Vec::get(input)?,
            result: TypeExpr::get(input)?,
            implementation: Option::get(input)?,
        })
    }
}

impl Wire for OwnershipAttribute {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let OwnershipAttribute {
            target,
            retained,
            span,
        } = self;
        target.put(out)?;
        retained.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(OwnershipAttribute {
            target: Ident::get(input)?,
            retained: bool::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for Definition {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Definition {
            name,
            pure,
            recursion,
            parameters,
            body,
        } = self;
        name.put(out)?;
        pure.put(out)?;
        recursion.put(out)?;
        parameters.put(out)?;
        body.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(Definition {
            name: Ident::get(input)?,
            pure: bool::get(input)?,
            recursion: Option::get(input)?,
            parameters: Vec::get(input)?,
            body: Expr::get(input)?,
        })
    }
}

impl Wire for ConstraintExpr {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ConstraintExpr {
            name,
            ty,
            extra_args,
        } = self;
        name.put(out)?;
        ty.put(out)?;
        extra_args.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ConstraintExpr {
            name: ConstraintName::get(input)?,
            ty: TypeExpr::get(input)?,
            extra_args: Vec::get(input)?,
        })
    }
}

impl Wire for ConstraintName {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        match self {
            ConstraintName::Class(name) => {
                out.tag("ConstraintName", 0);
                name.put(out)
            }
            ConstraintName::Function(name, ty) => {
                out.tag("ConstraintName", 1);
                name.put(out)?;
                ty.put(out)
            }
        }
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        match input.byte()? {
            0 => Ok(ConstraintName::Class(Ident::get(input)?)),
            1 => Ok(ConstraintName::Function(
                Ident::get(input)?,
                Option::get(input)?,
            )),
            2..=u8::MAX => Err(Invalid),
        }
    }
}

impl Wire for ClassDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ClassDecl {
            doc,
            name,
            variable,
            kind,
            superclasses,
            methods,
            defaults,
        } = self;
        put_doc(doc, out)?;
        name.put(out)?;
        variable.put(out)?;
        kind.put(out)?;
        superclasses.put(out)?;
        methods.put(out)?;
        // The bodies of default methods are part of the interface (D6).
        defaults.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ClassDecl {
            doc: Option::get(input)?,
            name: Ident::get(input)?,
            variable: Ident::get(input)?,
            kind: Kind::get(input)?,
            superclasses: Vec::get(input)?,
            methods: Vec::get(input)?,
            defaults: Vec::get(input)?,
        })
    }
}

impl Wire for Kind {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        nest(out, |out| match self {
            Kind::Type => {
                out.tag("Kind", 0);
                Ok(())
            }
            Kind::Arrow(argument, result) => {
                out.tag("Kind", 1);
                argument.put(out)?;
                result.put(out)
            }
        })
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        nested(input, |input| match input.byte()? {
            0 => Ok(Kind::Type),
            1 => Ok(Kind::Arrow(Box::get(input)?, Box::get(input)?)),
            2..=u8::MAX => Err(Invalid),
        })
    }
}

impl Wire for InstanceDecl {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let InstanceDecl {
            class,
            ty,
            extra_args,
            constraints,
            methods,
        } = self;
        class.put(out)?;
        ty.put(out)?;
        extra_args.put(out)?;
        constraints.put(out)?;
        if out.full() {
            return methods.put(out);
        }
        // The interface keeps which methods an instance defines, but not their bodies.
        out.number(methods.len() as u128);
        for method in methods {
            let Definition {
                name,
                pure,
                recursion,
                parameters,
                body: _,
            } = method;
            name.put(out)?;
            pure.put(out)?;
            recursion.put(out)?;
            parameters.put(out)?;
        }
        Ok(())
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(InstanceDecl {
            class: Ident::get(input)?,
            ty: TypeExpr::get(input)?,
            extra_args: Vec::get(input)?,
            constraints: Vec::get(input)?,
            methods: Vec::get(input)?,
        })
    }
}

impl Wire for Parameter {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Parameter {
            name,
            ty,
            mutable,
            json,
            bits,
        } = self;
        name.put(out)?;
        ty.put(out)?;
        mutable.put(out)?;
        json.put(out)?;
        bits.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(Parameter {
            name: Ident::get(input)?,
            ty: TypeExpr::get(input)?,
            mutable: bool::get(input)?,
            json: Option::get(input)?,
            bits: Option::get(input)?,
        })
    }
}

impl Wire for JsonName {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let JsonName { units, span } = self;
        units.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(JsonName {
            units: Vec::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for TypeExpr {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let TypeExpr { kind, span } = self;
        nest(out, |out| kind.put(out))?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(TypeExpr {
            kind: nested(input, TypeExprKind::get)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for TypeExprKind {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        use TypeExprKind::*;
        match self {
            Named(name) => {
                out.tag("TypeExprKind", 0);
                name.put(out)
            }
            Variable(name) => {
                out.tag("TypeExprKind", 1);
                name.put(out)
            }
            Apply(head, arguments) => {
                out.tag("TypeExprKind", 2);
                head.put(out)?;
                arguments.put(out)
            }
            Regions(ty, regions) => {
                out.tag("TypeExprKind", 3);
                ty.put(out)?;
                regions.put(out)
            }
            Quantified(regions, ty) => {
                out.tag("TypeExprKind", 4);
                regions.put(out)?;
                ty.put(out)
            }
            Array(element) => {
                out.tag("TypeExprKind", 5);
                element.put(out)
            }
            ArrayView(element) => {
                out.tag("TypeExprKind", 6);
                element.put(out)
            }
            FixedArray(element, length) => {
                out.tag("TypeExprKind", 7);
                element.put(out)?;
                length.put(out)
            }
            Length(length) => {
                out.tag("TypeExprKind", 8);
                length.put(out)
            }
            List(element) => {
                out.tag("TypeExprKind", 9);
                element.put(out)
            }
            Tuple(elements) => {
                out.tag("TypeExprKind", 10);
                elements.put(out)
            }
            Function(parameters, result) => {
                out.tag("TypeExprKind", 12);
                parameters.put(out)?;
                result.put(out)
            }
            Reference(target, mutable) => {
                out.tag("TypeExprKind", 13);
                target.put(out)?;
                mutable.put(out)
            }
            Dyn(dyn_type) => {
                out.tag("TypeExprKind", 14);
                dyn_type.put(out)
            }
            Own(ty) => {
                out.tag("TypeExprKind", 15);
                ty.put(out)
            }
            Mut(ty) => {
                out.tag("TypeExprKind", 16);
                ty.put(out)
            }
            Pure(ty) => {
                out.tag("TypeExprKind", 17);
                ty.put(out)
            }
            AnonymousUnion(members) => {
                out.tag("TypeExprKind", 18);
                members.put(out)
            }
            ConstExpr(expr) => {
                out.tag("TypeExprKind", 19);
                expr.put(out)
            }
            Refined(refined) => {
                out.tag("TypeExprKind", 20);
                refined.put(out)
            }
        }
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        use TypeExprKind::*;
        match input.byte()? {
            0 => variant(input, |input| Ok(Named(String::get(input)?))),
            1 => variant(input, |input| Ok(Variable(String::get(input)?))),
            2 => variant(input, |input| {
                Ok(Apply(Box::get(input)?, Box::<[TypeExpr]>::get(input)?))
            }),
            3 => variant(input, |input| {
                Ok(Regions(Box::get(input)?, Box::<[Ident]>::get(input)?))
            }),
            4 => variant(input, |input| {
                Ok(Quantified(Box::<[Ident]>::get(input)?, Box::get(input)?))
            }),
            5 => variant(input, |input| Ok(Array(Box::get(input)?))),
            6 => variant(input, |input| Ok(ArrayView(Box::get(input)?))),
            7 => variant(input, |input| {
                Ok(FixedArray(Box::get(input)?, Box::get(input)?))
            }),
            8 => variant(input, |input| Ok(Length(u64::get(input)?))),
            9 => variant(input, |input| Ok(List(Box::get(input)?))),
            10 => variant(input, |input| Ok(Tuple(Vec::get(input)?))),
            // 11 was `Task<T>` (TZ12): the number is not used again.
            11 => Err(Invalid),
            12 => variant(input, |input| {
                Ok(Function(Vec::get(input)?, Box::get(input)?))
            }),
            13 => variant(input, |input| {
                Ok(Reference(Box::get(input)?, bool::get(input)?))
            }),
            14 => variant(input, |input| Ok(Dyn(Box::get(input)?))),
            15 => variant(input, |input| Ok(Own(Box::get(input)?))),
            16 => variant(input, |input| Ok(Mut(Box::get(input)?))),
            17 => variant(input, |input| Ok(Pure(Box::get(input)?))),
            18 => variant(input, |input| {
                Ok(AnonymousUnion(Box::<[TypeExpr]>::get(input)?))
            }),
            19 => variant(input, |input| Ok(ConstExpr(Box::get(input)?))),
            20 => variant(input, |input| Ok(Refined(Box::get(input)?))),
            21..=u8::MAX => Err(Invalid),
        }
    }
}

impl Wire for RefinedTypeExpr {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let RefinedTypeExpr {
            binder,
            base,
            predicate,
        } = self;
        binder.put(out)?;
        base.put(out)?;
        predicate.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(RefinedTypeExpr {
            binder: Ident::get(input)?,
            base: TypeExpr::get(input)?,
            predicate: Expr::get(input)?,
        })
    }
}

impl Wire for DynTypeExpr {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let DynTypeExpr { classes, borrowed } = self;
        classes.put(out)?;
        borrowed.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(DynTypeExpr {
            classes: Vec::get(input)?,
            borrowed: bool::get(input)?,
        })
    }
}

impl Wire for StringLiteral {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        match self {
            StringLiteral::Utf16(units) => {
                out.tag("StringLiteral", 0);
                units.put(out)
            }
            StringLiteral::Utf8(text) => {
                out.tag("StringLiteral", 1);
                text.put(out)
            }
        }
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        match input.byte()? {
            0 => Ok(StringLiteral::Utf16(Vec::get(input)?)),
            1 => Ok(StringLiteral::Utf8(String::get(input)?)),
            2..=u8::MAX => Err(Invalid),
        }
    }
}

impl Wire for Expr {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Expr { kind, span, depth } = self;
        nest(out, |out| kind.put(out))?;
        span.put(out)?;
        depth.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(Expr {
            kind: nested(input, ExprKind::get)?,
            span: Span::get(input)?,
            depth: usize::get(input)?,
        })
    }
}

impl Wire for ExprKind {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        use ExprKind::*;
        match self {
            Integer(value, suffix) => {
                out.tag("ExprKind", 0);
                value.put(out)?;
                suffix.put(out)
            }
            BigInt(digits) => {
                out.tag("ExprKind", 1);
                digits.put(out)
            }
            WideInteger(digits) => {
                out.tag("ExprKind", 63);
                digits.put(out)
            }
            Float(text, suffix) => {
                out.tag("ExprKind", 2);
                text.put(out)?;
                suffix.put(out)
            }
            String(literal) => {
                out.tag("ExprKind", 3);
                literal.put(out)
            }
            Char(unit) => {
                out.tag("ExprKind", 4);
                unit.put(out)
            }
            Utf8Char(scalar) => {
                out.tag("ExprKind", 5);
                scalar.put(out)
            }
            Bool(value) => {
                out.tag("ExprKind", 6);
                value.put(out)
            }
            Unit => {
                out.tag("ExprKind", 7);
                Ok(())
            }
            Break => {
                out.tag("ExprKind", 8);
                Ok(())
            }
            Continue => {
                out.tag("ExprKind", 9);
                Ok(())
            }
            Name(name) => {
                out.tag("ExprKind", 10);
                name.put(out)
            }
            QualifiedFunction(name) => {
                out.tag("ExprKind", 11);
                name.put(out)
            }
            TypeFunction(ty, function) => {
                out.tag("ExprKind", 12);
                ty.put(out)?;
                function.put(out)
            }
            Unary(op, value) => {
                out.tag("ExprKind", 13);
                op.put(out)?;
                value.put(out)
            }
            Binary(op, left, right) => {
                out.tag("ExprKind", 14);
                op.put(out)?;
                left.put(out)?;
                right.put(out)
            }
            Call(callee, arguments) => {
                out.tag("ExprKind", 15);
                callee.put(out)?;
                arguments.put(out)
            }
            Lambda(parameters, body) => {
                out.tag("ExprKind", 16);
                parameters.put(out)?;
                body.put(out)
            }
            Computation(builder, block) => {
                out.tag("ExprKind", 19);
                builder.put(out)?;
                block.put(out)
            }
            ComputationBoundary(value) => {
                out.tag("ExprKind", 20);
                value.put(out)
            }
            If {
                condition,
                then_branch,
                else_branch,
            } => {
                out.tag("ExprKind", 21);
                condition.put(out)?;
                then_branch.put(out)?;
                else_branch.put(out)
            }
            While { condition, body } => {
                out.tag("ExprKind", 22);
                condition.put(out)?;
                body.put(out)
            }
            For {
                pattern,
                source,
                body,
            } => {
                out.tag("ExprKind", 23);
                pattern.put(out)?;
                source.put(out)?;
                body.put(out)
            }
            Range {
                start,
                step,
                finish,
                counted,
                descending,
                ends,
            } => {
                out.tag("ExprKind", 24);
                start.put(out)?;
                step.put(out)?;
                finish.put(out)?;
                counted.put(out)?;
                descending.put(out)?;
                ends.put(out)
            }
            Match {
                value,
                arms,
                origin,
            } => {
                out.tag("ExprKind", 25);
                value.put(out)?;
                arms.put(out)?;
                origin.put(out)
            }
            Try(handled) => {
                out.tag("ExprKind", 26);
                handled.put(out)
            }
            Checked(value) => {
                out.tag("ExprKind", 27);
                value.put(out)
            }
            Block { bindings, result } => {
                out.tag("ExprKind", 28);
                bindings.put(out)?;
                result.put(out)
            }
            Record { name, fields } => {
                out.tag("ExprKind", 29);
                name.put(out)?;
                fields.put(out)
            }
            RecordUpdate { base, fields } => {
                out.tag("ExprKind", 30);
                base.put(out)?;
                fields.put(out)
            }
            Array(values) => {
                out.tag("ExprKind", 31);
                values.put(out)
            }
            List(values) => {
                out.tag("ExprKind", 32);
                values.put(out)
            }
            Tuple(values) => {
                out.tag("ExprKind", 33);
                values.put(out)
            }
            NewArray(ty, length, initializer) => {
                out.tag("ExprKind", 34);
                ty.put(out)?;
                length.put(out)?;
                initializer.put(out)
            }
            NewList(ty, length, initializer) => {
                out.tag("ExprKind", 35);
                ty.put(out)?;
                length.put(out)?;
                initializer.put(out)
            }
            NewLiteral(value) => {
                out.tag("ExprKind", 36);
                value.put(out)
            }
            Field(value, field) => {
                out.tag("ExprKind", 37);
                value.put(out)?;
                field.put(out)
            }
            Index(value, index) => {
                out.tag("ExprKind", 38);
                value.put(out)?;
                index.put(out)
            }
            Slice {
                value,
                range,
                mutable,
            } => {
                out.tag("ExprKind", 39);
                value.put(out)?;
                range.put(out)?;
                mutable.put(out)
            }
            Borrow(value, mutable, notation) => {
                out.tag("ExprKind", 40);
                value.put(out)?;
                mutable.put(out)?;
                notation.put(out)
            }
            Dereference(value, notation) => {
                out.tag("ExprKind", 41);
                value.put(out)?;
                notation.put(out)
            }
            Assign(target, value) => {
                out.tag("ExprKind", 42);
                target.put(out)?;
                value.put(out)
            }
            Cast(value, ty) => {
                out.tag("ExprKind", 43);
                value.put(out)?;
                ty.put(out)
            }
            Interpolated(interpolation) => {
                out.tag("ExprKind", 44);
                interpolation.put(out)
            }
            DynDispatch { slot, slots } => {
                out.tag("ExprKind", 45);
                slot.put(out)?;
                slots.put(out)
            }
            Hole(name) => {
                out.tag("ExprKind", 46);
                name.put(out)
            }
            Routine(body) => {
                out.tag("ExprKind", 47);
                body.put(out)
            }
            Select(arms) => {
                out.tag("ExprKind", 48);
                arms.put(out)
            }
            FromEnd(offset) => {
                out.tag("ExprKind", 49);
                offset.put(out)
            }
            MultiIndex {
                value,
                keys,
                borrow,
            } => {
                out.tag("ExprKind", 50);
                value.put(out)?;
                keys.put(out)?;
                borrow.put(out)
            }
            IfLet(if_let) => {
                out.tag("ExprKind", 51);
                let IfLetExpr {
                    pattern,
                    value,
                    guard,
                    then_branch,
                    else_branch,
                    has_else,
                } = if_let.as_ref();
                pattern.put(out)?;
                value.put(out)?;
                guard.put(out)?;
                then_branch.put(out)?;
                else_branch.put(out)?;
                has_else.put(out)
            }
            CompoundAssign {
                op,
                op_span,
                target,
                value,
            } => {
                out.tag("ExprKind", 52);
                op.put(out)?;
                op_span.put(out)?;
                target.put(out)?;
                value.put(out)
            }
            WhileLet(while_let) => {
                out.tag("ExprKind", 53);
                let WhileLetExpr {
                    pattern,
                    value,
                    guard,
                    body,
                } = while_let.as_ref();
                pattern.put(out)?;
                value.put(out)?;
                guard.put(out)?;
                body.put(out)
            }
            ByteString(bytes) => {
                out.tag("ExprKind", 54);
                bytes.put(out)
            }
            Return(value) => {
                out.tag("ExprKind", 55);
                value.put(out)
            }
            TypeApply(callee, arguments) => {
                out.tag("ExprKind", 56);
                callee.put(out)?;
                arguments.put(out)
            }
            OptionalField(value, field) => {
                out.tag("ExprKind", 57);
                value.put(out)?;
                field.put(out)
            }
            OptionalIndex(value, key) => {
                out.tag("ExprKind", 58);
                value.put(out)?;
                key.put(out)
            }
            PostfixAt(key, container) => {
                out.tag("ExprKind", 60);
                key.put(out)?;
                container.put(out)
            }
            OptionalPostfixAt(key, container) => {
                out.tag("ExprKind", 61);
                key.put(out)?;
                container.put(out)
            }
            OptionalPipe(value, body) => {
                out.tag("ExprKind", 62);
                value.put(out)?;
                body.put(out)
            }
            ArenaCyclic(cyclic) => {
                out.tag("ExprKind", 59);
                let ArenaCyclicExpr {
                    arena,
                    bindings,
                    result,
                } = cyclic.as_ref();
                arena.put(out)?;
                bindings.put(out)?;
                result.put(out)
            }
        }
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        use ExprKind::*;
        match input.byte()? {
            0 => variant(input, |input| {
                Ok(Integer(u128::get(input)?, Option::get(input)?))
            }),
            1 => variant(input, |input| Ok(BigInt(Box::<str>::get(input)?))),
            2 => variant(input, |input| {
                Ok(Float(std::string::String::get(input)?, Option::get(input)?))
            }),
            3 => variant(input, |input| Ok(String(StringLiteral::get(input)?))),
            4 => variant(input, |input| Ok(Char(u16::get(input)?))),
            5 => variant(input, |input| Ok(Utf8Char(u32::get(input)?))),
            6 => variant(input, |input| Ok(Bool(bool::get(input)?))),
            7 => Ok(Unit),
            8 => Ok(Break),
            9 => Ok(Continue),
            10 => variant(input, |input| Ok(Name(Ident::get(input)?))),
            11 => variant(input, |input| Ok(QualifiedFunction(Ident::get(input)?))),
            12 => variant(input, |input| {
                Ok(TypeFunction(Box::get(input)?, Box::get(input)?))
            }),
            13 => variant(input, |input| {
                Ok(Unary(UnaryOp::get(input)?, Box::get(input)?))
            }),
            14 => variant(input, |input| {
                Ok(Binary(
                    BinaryOp::get(input)?,
                    Box::get(input)?,
                    Box::get(input)?,
                ))
            }),
            15 => variant(input, |input| Ok(Call(Box::get(input)?, Vec::get(input)?))),
            16 => variant(input, |input| {
                Ok(Lambda(Vec::get(input)?, Box::get(input)?))
            }),
            // 17 and 18 were `task { }` and its binds (TZ12): the numbers are not used again.
            17 | 18 => Err(Invalid),
            19 => variant(input, |input| {
                Ok(Computation(Ident::get(input)?, Box::get(input)?))
            }),
            20 => variant(input, |input| Ok(ComputationBoundary(Box::get(input)?))),
            21 => variant(input, |input| {
                Ok(If {
                    condition: Box::get(input)?,
                    then_branch: Box::get(input)?,
                    else_branch: Box::get(input)?,
                })
            }),
            22 => variant(input, |input| {
                Ok(While {
                    condition: Box::get(input)?,
                    body: Box::get(input)?,
                })
            }),
            23 => variant(input, |input| {
                Ok(For {
                    pattern: Box::get(input)?,
                    source: Box::get(input)?,
                    body: Box::get(input)?,
                })
            }),
            24 => variant(input, |input| {
                Ok(Range {
                    start: Box::get(input)?,
                    step: Option::get(input)?,
                    finish: Box::get(input)?,
                    counted: bool::get(input)?,
                    descending: bool::get(input)?,
                    ends: RangeEnds::get(input)?,
                })
            }),
            25 => variant(input, |input| {
                Ok(Match {
                    value: Box::get(input)?,
                    arms: Vec::get(input)?,
                    origin: MatchOrigin::get(input)?,
                })
            }),
            26 => variant(input, |input| Ok(Try(Box::get(input)?))),
            27 => variant(input, |input| Ok(Checked(Box::get(input)?))),
            28 => variant(input, |input| {
                Ok(Block {
                    bindings: Vec::get(input)?,
                    result: Box::get(input)?,
                })
            }),
            29 => variant(input, |input| {
                Ok(Record {
                    name: Box::get(input)?,
                    fields: Vec::get(input)?,
                })
            }),
            30 => variant(input, |input| {
                Ok(RecordUpdate {
                    base: Box::get(input)?,
                    fields: Vec::get(input)?,
                })
            }),
            31 => variant(input, |input| Ok(Array(Vec::get(input)?))),
            32 => variant(input, |input| Ok(List(Vec::get(input)?))),
            33 => variant(input, |input| Ok(Tuple(Vec::get(input)?))),
            34 => variant(input, |input| {
                Ok(NewArray(
                    Box::get(input)?,
                    Box::get(input)?,
                    Box::get(input)?,
                ))
            }),
            35 => variant(input, |input| {
                Ok(NewList(
                    Box::get(input)?,
                    Box::get(input)?,
                    Box::get(input)?,
                ))
            }),
            36 => variant(input, |input| Ok(NewLiteral(Box::get(input)?))),
            37 => variant(input, |input| {
                Ok(Field(Box::get(input)?, Ident::get(input)?))
            }),
            38 => variant(input, |input| Ok(Index(Box::get(input)?, Box::get(input)?))),
            39 => variant(input, |input| {
                Ok(Slice {
                    value: Box::get(input)?,
                    range: Box::get(input)?,
                    mutable: Option::<bool>::get(input)?,
                })
            }),
            40 => variant(input, |input| {
                Ok(Borrow(
                    Box::get(input)?,
                    bool::get(input)?,
                    Notation::get(input)?,
                ))
            }),
            41 => variant(input, |input| {
                Ok(Dereference(Box::get(input)?, Notation::get(input)?))
            }),
            42 => variant(input, |input| {
                Ok(Assign(Box::get(input)?, Box::get(input)?))
            }),
            43 => variant(input, |input| {
                Ok(Cast(Box::get(input)?, TypeExpr::get(input)?))
            }),
            44 => variant(input, |input| Ok(Interpolated(Box::get(input)?))),
            45 => variant(input, |input| {
                Ok(DynDispatch {
                    slot: u32::get(input)?,
                    slots: u32::get(input)?,
                })
            }),
            46 => variant(input, |input| Ok(Hole(Option::<Ident>::get(input)?))),
            47 => variant(input, |input| Ok(Routine(Box::get(input)?))),
            48 => variant(input, |input| Ok(Select(Vec::get(input)?))),
            49 => variant(input, |input| Ok(FromEnd(Box::get(input)?))),
            50 => variant(input, |input| {
                Ok(MultiIndex {
                    value: Box::get(input)?,
                    keys: Box::<[IndexComponent]>::get(input)?,
                    borrow: Option::<bool>::get(input)?,
                })
            }),
            51 => variant(input, |input| {
                Ok(IfLet(Box::new(IfLetExpr {
                    pattern: Pattern::get(input)?,
                    value: Expr::get(input)?,
                    guard: Option::get(input)?,
                    then_branch: Expr::get(input)?,
                    else_branch: Expr::get(input)?,
                    has_else: bool::get(input)?,
                })))
            }),
            52 => variant(input, |input| {
                Ok(CompoundAssign {
                    op: BinaryOp::get(input)?,
                    op_span: Span::get(input)?,
                    target: Box::get(input)?,
                    value: Box::get(input)?,
                })
            }),
            53 => variant(input, |input| {
                Ok(WhileLet(Box::new(WhileLetExpr {
                    pattern: Pattern::get(input)?,
                    value: Expr::get(input)?,
                    guard: Option::get(input)?,
                    body: Expr::get(input)?,
                })))
            }),
            54 => variant(input, |input| Ok(ByteString(Box::<[u8]>::get(input)?))),
            55 => variant(input, |input| Ok(Return(Option::get(input)?))),
            56 => variant(input, |input| {
                Ok(TypeApply(Box::get(input)?, Box::<[TypeExpr]>::get(input)?))
            }),
            57 => variant(input, |input| {
                Ok(OptionalField(Box::get(input)?, Ident::get(input)?))
            }),
            58 => variant(input, |input| {
                Ok(OptionalIndex(Box::get(input)?, Box::get(input)?))
            }),
            59 => variant(input, |input| {
                Ok(ArenaCyclic(Box::new(ArenaCyclicExpr {
                    arena: Expr::get(input)?,
                    bindings: Vec::get(input)?,
                    result: Option::get(input)?,
                })))
            }),
            60 => variant(input, |input| {
                Ok(PostfixAt(Box::get(input)?, Box::get(input)?))
            }),
            61 => variant(input, |input| {
                Ok(OptionalPostfixAt(Box::get(input)?, Box::get(input)?))
            }),
            62 => variant(input, |input| {
                Ok(OptionalPipe(Box::get(input)?, Box::get(input)?))
            }),
            63 => variant(input, |input| Ok(WideInteger(Box::<str>::get(input)?))),
            64..=u8::MAX => Err(Invalid),
        }
    }
}

impl Wire for RangeEnds {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        self.start_open.put(out)?;
        self.end_closed.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(RangeEnds {
            start_open: bool::get(input)?,
            end_closed: bool::get(input)?,
        })
    }
}

impl Wire for RangeKey {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let RangeKey {
            start,
            end,
            step,
            ends,
        } = self;
        start.put(out)?;
        end.put(out)?;
        step.put(out)?;
        ends.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(RangeKey {
            start: Option::get(input)?,
            end: Option::get(input)?,
            step: Option::get(input)?,
            ends: RangeEnds::get(input)?,
        })
    }
}

impl Wire for IndexComponent {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        match self {
            IndexComponent::Expr(expr) => {
                out.tag("IndexComponent", 0);
                expr.put(out)
            }
            IndexComponent::Range(range) => {
                out.tag("IndexComponent", 1);
                range.put(out)
            }
            IndexComponent::Whole(span) => {
                out.tag("IndexComponent", 2);
                span.put(out)
            }
        }
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        match input.byte()? {
            0 => variant(input, |input| Ok(IndexComponent::Expr(Expr::get(input)?))),
            1 => variant(input, |input| Ok(IndexComponent::Range(Box::get(input)?))),
            2 => variant(input, |input| Ok(IndexComponent::Whole(Span::get(input)?))),
            3..=u8::MAX => Err(Invalid),
        }
    }
}

impl Wire for Interpolation {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Interpolation { texts, holes } = self;
        texts.put(out)?;
        holes.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(Interpolation {
            texts: Vec::get(input)?,
            holes: Vec::get(input)?,
        })
    }
}

impl Wire for InterpolationHole {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let InterpolationHole { value, spec } = self;
        value.put(out)?;
        spec.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(InterpolationHole {
            value: Expr::get(input)?,
            spec: Option::get(input)?,
        })
    }
}

impl Wire for FormatSpec {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let FormatSpec {
            fill,
            align,
            plus,
            width,
            precision,
            kind,
            span,
        } = self;
        fill.put(out)?;
        align.put(out)?;
        plus.put(out)?;
        width.put(out)?;
        precision.put(out)?;
        kind.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(FormatSpec {
            fill: char::get(input)?,
            align: Option::get(input)?,
            plus: bool::get(input)?,
            width: u16::get(input)?,
            precision: Option::get(input)?,
            kind: Option::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for TryExpr {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let TryExpr {
            body,
            arms,
            finally,
        } = self;
        body.put(out)?;
        arms.put(out)?;
        finally.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(TryExpr {
            body: Expr::get(input)?,
            arms: Vec::get(input)?,
            finally: Option::get(input)?,
        })
    }
}

impl Wire for MatchArm {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let MatchArm {
            pattern,
            guard,
            body,
            span,
        } = self;
        pattern.put(out)?;
        guard.put(out)?;
        body.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(MatchArm {
            pattern: Pattern::get(input)?,
            guard: Option::get(input)?,
            body: Expr::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for SelectArm {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let SelectArm {
            head,
            guard,
            body,
            span,
        } = self;
        head.put(out)?;
        guard.put(out)?;
        body.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(SelectArm {
            head: SelectHead::get(input)?,
            guard: Option::get(input)?,
            body: Expr::get(input)?,
            span: Span::get(input)?,
        })
    }
}

impl Wire for SelectHead {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        match self {
            SelectHead::Recv { name, channel } => {
                out.tag("SelectHead", 0);
                name.put(out)?;
                channel.put(out)
            }
            SelectHead::Send { value, channel } => {
                out.tag("SelectHead", 1);
                value.put(out)?;
                channel.put(out)
            }
            SelectHead::Default => {
                out.tag("SelectHead", 2);
                Ok(())
            }
        }
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        match input.byte()? {
            0 => Ok(SelectHead::Recv {
                name: Ident::get(input)?,
                channel: Box::get(input)?,
            }),
            1 => Ok(SelectHead::Send {
                value: Box::get(input)?,
                channel: Box::get(input)?,
            }),
            2 => Ok(SelectHead::Default),
            _ => Err(Invalid),
        }
    }
}

impl Wire for LetElse {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let LetElse { let_span, body } = self;
        let_span.put(out)?;
        body.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(LetElse {
            let_span: Span::get(input)?,
            body: Expr::get(input)?,
        })
    }
}

impl Wire for Binding {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Binding {
            name,
            pattern,
            mutable,
            using,
            recursion,
            annotation,
            value,
            else_branch,
        } = self;
        name.put(out)?;
        pattern.put(out)?;
        mutable.put(out)?;
        using.put(out)?;
        recursion.put(out)?;
        annotation.put(out)?;
        value.put(out)?;
        else_branch.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(Binding {
            name: Ident::get(input)?,
            pattern: Option::get(input)?,
            mutable: bool::get(input)?,
            using: bool::get(input)?,
            recursion: Recursion::get(input)?,
            annotation: Option::get(input)?,
            value: Expr::get(input)?,
            else_branch: Option::get(input)?,
        })
    }
}

impl Wire for Pattern {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let Pattern { kind, span, depth } = self;
        nest(out, |out| kind.put(out))?;
        span.put(out)?;
        depth.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(Pattern {
            kind: nested(input, PatternKind::get)?,
            span: Span::get(input)?,
            depth: usize::get(input)?,
        })
    }
}

impl Wire for RecordField {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let RecordField {
            name,
            value,
            shorthand,
        } = self;
        name.put(out)?;
        value.put(out)?;
        shorthand.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(RecordField {
            name: Ident::get(input)?,
            value: Expr::get(input)?,
            shorthand: bool::get(input)?,
        })
    }
}

impl Wire for RecordPatternField {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let RecordPatternField {
            name,
            pattern,
            shorthand,
        } = self;
        name.put(out)?;
        pattern.put(out)?;
        shorthand.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(RecordPatternField {
            name: Ident::get(input)?,
            pattern: Pattern::get(input)?,
            shorthand: bool::get(input)?,
        })
    }
}

impl Wire for PatternKind {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        use PatternKind::*;
        match self {
            Wildcard => {
                out.tag("PatternKind", 0);
                Ok(())
            }
            Binding(name) => {
                out.tag("PatternKind", 1);
                name.put(out)
            }
            Apply(name, arguments) => {
                out.tag("PatternKind", 2);
                name.put(out)?;
                arguments.put(out)
            }
            Argument(value, alternative) => {
                out.tag("PatternKind", 3);
                value.put(out)?;
                alternative.put(out)
            }
            Literal(value) => {
                out.tag("PatternKind", 4);
                value.put(out)
            }
            Tuple(elements) => {
                out.tag("PatternKind", 5);
                elements.put(out)
            }
            Record(name, fields) => {
                out.tag("PatternKind", 6);
                name.put(out)?;
                fields.put(out)
            }
            Array(elements) => {
                out.tag("PatternKind", 7);
                elements.put(out)
            }
            List(elements) => {
                out.tag("PatternKind", 8);
                elements.put(out)
            }
            Cons(head, tail) => {
                out.tag("PatternKind", 9);
                head.put(out)?;
                tail.put(out)
            }
            Or(left, right) => {
                out.tag("PatternKind", 10);
                left.put(out)?;
                right.put(out)
            }
            And(left, right) => {
                out.tag("PatternKind", 11);
                left.put(out)?;
                right.put(out)
            }
            As(pattern, name) => {
                out.tag("PatternKind", 12);
                pattern.put(out)?;
                name.put(out)
            }
            Annotated(pattern, ty) => {
                out.tag("PatternKind", 13);
                pattern.put(out)?;
                ty.put(out)
            }
            TypeTest(ty, binder, span) => {
                out.tag("PatternKind", 14);
                ty.put(out)?;
                binder.put(out)?;
                span.put(out)
            }
            ArrayRest(rest_pat) => {
                out.tag("PatternKind", 15);
                let ArrayRestPattern {
                    prefix,
                    rest,
                    dotdot_span,
                    suffix,
                } = rest_pat.as_ref();
                prefix.put(out)?;
                rest.put(out)?;
                dotdot_span.put(out)?;
                suffix.put(out)
            }
        }
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        use PatternKind::*;
        match input.byte()? {
            0 => Ok(Wildcard),
            1 => variant(input, |input| Ok(Binding(Ident::get(input)?))),
            2 => variant(input, |input| {
                Ok(Apply(Ident::get(input)?, Vec::get(input)?))
            }),
            3 => variant(input, |input| {
                Ok(Argument(Box::get(input)?, Option::get(input)?))
            }),
            4 => variant(input, |input| Ok(Literal(Box::get(input)?))),
            5 => variant(input, |input| Ok(Tuple(Vec::get(input)?))),
            6 => variant(input, |input| {
                Ok(Record(Option::get(input)?, Vec::get(input)?))
            }),
            7 => variant(input, |input| Ok(Array(Vec::get(input)?))),
            8 => variant(input, |input| Ok(List(Vec::get(input)?))),
            9 => variant(input, |input| Ok(Cons(Box::get(input)?, Box::get(input)?))),
            10 => variant(input, |input| Ok(Or(Box::get(input)?, Box::get(input)?))),
            11 => variant(input, |input| Ok(And(Box::get(input)?, Box::get(input)?))),
            12 => variant(input, |input| Ok(As(Box::get(input)?, Ident::get(input)?))),
            13 => variant(input, |input| {
                Ok(Annotated(Box::get(input)?, TypeExpr::get(input)?))
            }),
            14 => variant(input, |input| {
                Ok(TypeTest(
                    Box::get(input)?,
                    Option::get(input)?,
                    Span::get(input)?,
                ))
            }),
            15 => variant(input, |input| {
                Ok(ArrayRest(Box::new(ArrayRestPattern {
                    prefix: Vec::get(input)?,
                    rest: Option::get(input)?,
                    dotdot_span: Span::get(input)?,
                    suffix: Vec::get(input)?,
                })))
            }),
            16..=u8::MAX => Err(Invalid),
        }
    }
}

impl Wire for ComputationBlock {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ComputationBlock {
            statements,
            span,
            depth,
        } = self;
        nest(out, |out| statements.put(out))?;
        span.put(out)?;
        depth.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ComputationBlock {
            statements: nested(input, Vec::get)?,
            span: Span::get(input)?,
            depth: usize::get(input)?,
        })
    }
}

impl Wire for ComputationStatement {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ComputationStatement {
            kind,
            span,
            do_keyword,
        } = self;
        kind.put(out)?;
        span.put(out)?;
        do_keyword.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ComputationStatement {
            kind: ComputationStatementKind::get(input)?,
            span: Span::get(input)?,
            do_keyword: bool::get(input)?,
        })
    }
}

/// The builder operations that a `ComputationStatementKind::Operation` can name, by position.
const OPERATIONS: [&str; 15] = [
    "Bind",
    "Return",
    "ReturnFrom",
    "Yield",
    "YieldFrom",
    "Zero",
    "Combine",
    "Delay",
    "Run",
    "For",
    "While",
    "MergeSources",
    "BindReturn",
    "Bind2",
    "Using",
];

impl Wire for ComputationStatementKind {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        use ComputationStatementKind::*;
        match self {
            Let(binding, bang) => {
                out.tag("ComputationStatementKind", 0);
                binding.put(out)?;
                bang.put(out)
            }
            LetAnd(bindings) => {
                out.tag("ComputationStatementKind", 1);
                bindings.put(out)
            }
            Match(value, arms) => {
                out.tag("ComputationStatementKind", 2);
                value.put(out)?;
                arms.put(out)
            }
            Do(value) => {
                out.tag("ComputationStatementKind", 3);
                value.put(out)
            }
            Operation(operation, value) => {
                out.tag("ComputationStatementKind", 4);
                let index = OPERATIONS
                    .iter()
                    .position(|known| known == operation)
                    .ok_or(Invalid)?;
                index.put(out)?;
                value.put(out)
            }
            If(condition, then_block, else_block) => {
                out.tag("ComputationStatementKind", 5);
                condition.put(out)?;
                then_block.put(out)?;
                else_block.put(out)
            }
            For(pattern, source, body) => {
                out.tag("ComputationStatementKind", 6);
                pattern.put(out)?;
                source.put(out)?;
                body.put(out)
            }
            While(condition, body) => {
                out.tag("ComputationStatementKind", 7);
                condition.put(out)?;
                body.put(out)
            }
            Expression(value) => {
                out.tag("ComputationStatementKind", 8);
                value.put(out)
            }
            IfLet(if_let) => {
                out.tag("ComputationStatementKind", 9);
                let ComputationIfLet {
                    pattern,
                    value,
                    guard,
                    then_branch,
                    else_branch,
                } = if_let.as_ref();
                pattern.put(out)?;
                value.put(out)?;
                guard.put(out)?;
                then_branch.put(out)?;
                else_branch.put(out)
            }
            WhileLet(while_let) => {
                out.tag("ComputationStatementKind", 10);
                let ComputationWhileLet {
                    pattern,
                    value,
                    guard,
                    body,
                } = while_let.as_ref();
                pattern.put(out)?;
                value.put(out)?;
                guard.put(out)?;
                body.put(out)
            }
        }
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        use ComputationStatementKind::*;
        match input.byte()? {
            0 => variant(input, |input| {
                Ok(Let(Binding::get(input)?, bool::get(input)?))
            }),
            1 => variant(input, |input| Ok(LetAnd(Vec::get(input)?))),
            2 => variant(input, |input| Ok(Match(Box::get(input)?, Vec::get(input)?))),
            3 => variant(input, |input| Ok(Do(Expr::get(input)?))),
            4 => variant(input, |input| {
                let operation = *OPERATIONS.get(usize::get(input)?).ok_or(Invalid)?;
                Ok(Operation(operation, Expr::get(input)?))
            }),
            5 => variant(input, |input| {
                Ok(If(
                    Expr::get(input)?,
                    ComputationBlock::get(input)?,
                    Option::get(input)?,
                ))
            }),
            6 => variant(input, |input| {
                Ok(For(
                    Box::get(input)?,
                    Expr::get(input)?,
                    ComputationBlock::get(input)?,
                ))
            }),
            7 => variant(input, |input| {
                Ok(While(Expr::get(input)?, ComputationBlock::get(input)?))
            }),
            8 => variant(input, |input| Ok(Expression(Expr::get(input)?))),
            9 => variant(input, |input| {
                Ok(IfLet(Box::new(ComputationIfLet {
                    pattern: Box::get(input)?,
                    value: Expr::get(input)?,
                    guard: Option::get(input)?,
                    then_branch: ComputationBlock::get(input)?,
                    else_branch: Option::get(input)?,
                })))
            }),
            10 => variant(input, |input| {
                Ok(WhileLet(Box::new(ComputationWhileLet {
                    pattern: Box::get(input)?,
                    value: Expr::get(input)?,
                    guard: Option::get(input)?,
                    body: ComputationBlock::get(input)?,
                })))
            }),
            11..=u8::MAX => Err(Invalid),
        }
    }
}

impl Wire for ComputationMatchArm {
    fn put(&self, out: &mut Writer) -> Result<(), Invalid> {
        let ComputationMatchArm {
            pattern,
            guard,
            body,
            span,
        } = self;
        pattern.put(out)?;
        guard.put(out)?;
        body.put(out)?;
        span.put(out)
    }

    fn get(input: &mut Reader<'_>) -> Result<Self, Invalid> {
        Ok(ComputationMatchArm {
            pattern: Pattern::get(input)?,
            guard: Option::get(input)?,
            body: ComputationBlock::get(input)?,
            span: Span::get(input)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostic::Diagnostic;
    use crate::syntax::Edition;
    use std::path::Path;

    // The round-trip tests parse manifest-less text, so they use the latest edition.
    fn parse_with_source_all(text: &str, source: usize) -> Result<Program, Vec<Diagnostic>> {
        crate::parser::parse_with_source_all(text, source, Edition::LATEST)
    }

    fn round_trip<T: Wire>(value: &T, source: usize, into: usize) -> Result<T, Invalid> {
        let mut out = Writer::new(Mode::Full, source, MAX_DEPTH);
        value.put(&mut out)?;
        let mut input = Reader {
            bytes: &out.bytes,
            at: 0,
            source: into,
            depth: 0,
        };
        let value = T::get(&mut input)?;
        assert_eq!(input.at, out.bytes.len());
        Ok(value)
    }

    fn read<T: Wire>(bytes: &[u8]) -> Result<T, Invalid> {
        let mut input = Reader {
            bytes,
            at: 0,
            source: 0,
            depth: 0,
        };
        T::get(&mut input)
    }

    /// Encodes the program that `text` parses to and checks that it decodes to the same tree.
    /// Returns the variants written, or `None` when `text` does not parse.
    fn round_trips(
        text: &str,
        source: usize,
    ) -> Option<std::collections::BTreeSet<(&'static str, u8)>> {
        let program = parse_with_source_all(text, source).ok()?;
        let mut out = Writer::new(Mode::Full, source, MAX_DEPTH);
        program.put(&mut out).expect("a parsed program encodes");
        let decoded = decode(&out.bytes, source).expect("an encoded program decodes");
        assert_eq!(
            format!("{decoded:?}"),
            format!("{program:?}"),
            "round trip changed the tree of:\n{text}"
        );
        Some(out.seen)
    }

    #[test]
    fn round_trips_primitives() {
        for (value, length) in [(0u64, 1), (127, 1), (128, 2), (u64::MAX, 10)] {
            let mut out = Writer::new(Mode::Full, 0, MAX_DEPTH);
            value.put(&mut out).unwrap();
            assert_eq!(out.bytes.len(), length, "{value}");
            assert_eq!(round_trip(&value, 0, 0), Ok(value));
        }
        assert_eq!(round_trip(&u128::MAX, 0, 0), Ok(u128::MAX));
        for text in ["", "ascii", "日本語 ✓ 🎉"] {
            assert_eq!(round_trip(&text.to_owned(), 0, 0), Ok(text.to_owned()));
        }
        for value in [None, Some(false), Some(true)] {
            assert_eq!(round_trip(&value, 0, 0), Ok(value));
        }
        assert_eq!(round_trip(&'✓', 0, 0), Ok('✓'));
        assert_eq!(read::<bool>(&[2]), Err(Invalid));
        // A length beyond the remaining bytes is corrupt before anything is allocated.
        assert_eq!(read::<Vec<bool>>(&[5, 1]), Err(Invalid));
        assert_eq!(
            read::<String>(&[0xff, 0xff, 0xff, 0xff, 0x0f]),
            Err(Invalid)
        );
        assert_eq!(read::<String>(&[2, 0xc3, 0x28]), Err(Invalid));
        // Truncated, overlong and oversized numbers.
        assert_eq!(read::<u64>(&[0x80]), Err(Invalid));
        assert_eq!(read::<u64>(&[0x80, 0x00]), Err(Invalid));
        assert_eq!(read::<u8>(&[0x80, 0x02]), Err(Invalid));
        assert_eq!(read::<u64>(&[0xff; 11]), Err(Invalid));
        assert_eq!(read::<char>(&[0x80, 0xb0, 0x03]), Err(Invalid));
    }

    #[test]
    fn round_trips_spans_into_another_source() {
        let own = Span {
            start: 1,
            end: 4,
            source: Some(3),
        };
        let none = Span::new(0, 0);
        assert_eq!(round_trip(&own, 3, 3), Ok(own));
        assert_eq!(round_trip(&own, 3, 5), Ok(own.in_source(5)));
        assert_eq!(round_trip(&none, 3, 5), Ok(none));
    }

    #[test]
    fn round_trips_every_std_source() {
        for (path, text) in crate::stdlib::SOURCES {
            assert!(round_trips(text, 7).is_some(), "{path} does not parse");
        }
    }

    fn sources(directory: &Path, found: &mut Vec<std::path::PathBuf>) {
        let mut entries: Vec<_> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                sources(&path, found);
            } else if path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| SourceKind::from_extension(extension).is_some())
            {
                found.push(path);
            }
        }
    }

    #[test]
    fn round_trips_fixture_and_example_sources() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut paths = Vec::new();
        sources(&root.join("tests/fixtures"), &mut paths);
        sources(&root.join("examples"), &mut paths);
        let mut parsed = 0;
        for path in &paths {
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            parsed += usize::from(round_trips(&text, 1).is_some());
        }
        assert!(
            parsed > 100,
            "only {parsed} of {} sources parse",
            paths.len()
        );
    }

    /// The documentation and guide examples, the std sources, the conformance tests, the fixtures
    /// and the examples write every variant that the parser produces; the rest come from
    /// hand-built programs.
    #[test]
    fn round_trips_every_variant() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut pages = Vec::new();
        let mut pending = vec![
            root.join("docs"),
            root.join("guide"),
            root.join("src/explain"),
        ];
        while let Some(directory) = pending.pop() {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|extension| extension == "md") {
                    pages.push(path);
                }
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut blocks = 0;
        for page in pages {
            let text = std::fs::read_to_string(&page).unwrap();
            let mut lines = text.lines();
            while let Some(line) = lines.next() {
                if !line.starts_with("```tsuzuri") {
                    continue;
                }
                let block: Vec<_> = lines
                    .by_ref()
                    .take_while(|line| !line.starts_with("```"))
                    .collect();
                if let Some(variants) = round_trips(&(block.join("\n") + "\n"), 2) {
                    blocks += 1;
                    seen.extend(variants);
                }
            }
        }
        assert!(blocks > 100, "only {blocks} examples parse");
        for (_, text) in crate::stdlib::SOURCES {
            seen.extend(round_trips(text, 0).unwrap());
        }
        let mut paths = Vec::new();
        sources(&root.join("tests/conformance"), &mut paths);
        sources(&root.join("tests/fixtures"), &mut paths);
        sources(&root.join("examples"), &mut paths);
        for path in paths {
            if let Ok(text) = std::fs::read_to_string(path) {
                seen.extend(round_trips(&text, 0).unwrap_or_default());
            }
        }
        // Array patterns, active pattern arguments, unary plus and local `let rec` groups appear
        // only in the Rust tests.
        let patterns = "def (|Above|_|) :: ref i64 -> i64 -> bool\nfn (|Above|_|) limit n = n > deref limit\n\
            def f :: i64 -> i64\nfn f n = { let limit = 3; match n with | Above (ref limit) -> 1 | _ -> 0 }\n\
            def g :: [i64] -> i64 = \\xs ->\n    match xs with\n    | [x; y] -> +x + y\n    | [h, ..t] -> h + t.length\n    | _ -> 0\n\
            def b :: ref [ubyte] -> [ubyte] = \\bs ->\n    match bs with\n    | \"OK\"B -> \"PONG\"B\n    | _ -> { if bs.length == 0 then return \"\"B; \"\"B }\n\
            def r_unit :: bool -> unit = \\c -> { if c then return; () }\n\
            def h :: i64 -> bool = \\n ->\n    let rec even = \\m -> if m == 0 then true else odd (m - 1)\n    and odd = \\m -> if m == 0 then false else even (m - 1)\n    even n\n";
        seen.extend(round_trips(patterns, 0).expect("the pattern sample parses"));
        // A22: the symbolic notation and the noncanonical records exist only in edition 2026.
        let legacy =
            "let x = 1\nlet r: &i64 = &x\nlet f = v -> *v + 1il\nfor i in 0 .. 2 do ()\nf r\n";
        let program =
            crate::parser::parse_with_source_all(legacy, 0, crate::syntax::Edition::E2026).unwrap();
        assert_eq!(program.noncanonical.len(), 5);
        let mut out = Writer::new(Mode::Full, 0, MAX_DEPTH);
        program.put(&mut out).expect("a parsed program encodes");
        let decoded = decode(&out.bytes, 0).expect("an encoded program decodes");
        assert_eq!(format!("{decoded:?}"), format!("{program:?}"));
        seen.extend(out.seen);
        seen.extend(round_trips("def take :: own string -> i64 = \\s -> s.length\n", 0).unwrap());
        // A21: contract lines and `deriving (Arbitrary)`.
        seen.extend(
            round_trips(
                "record P { x: i64 } deriving (Arbitrary, Display)\n\
                 def f :: i64 -> i64 = \\x ->\n    @requires x > 0\n    @ensures \\r -> r > x\n    x + 1\n",
                0,
            )
            .unwrap(),
        );
        seen.extend(round_trips("def bump :: mut i64 -> unit = \\n -> n = n + 1\n", 0).unwrap());
        seen.extend(round_trips("let hole = f ?a ?\nhole\n", 0).unwrap());
        seen.extend(round_trips("tzroutine {\n    ()\n}\n", 0).unwrap());
        seen.extend(
            round_trips(
                "extern type H\nextern type copy Hc\nextern type local Hl\nextern type main Hm\nextern class main Window : ObjC.Object\n",
                0,
            )
            .unwrap(),
        );
        // M01, M02: Objective-C classes, categories, members and the ownership attributes.
        seen.extend(
            round_trips(
                "@trusted @weak\nextern \"NSThing\" class sync Thing : ObjC.Object {\n    /// Makes one.\n    class \"thingWithValue:\" with_value :: i64 -> Maybe<Self>\n    @returns_retained\n    twin :: unit -> Thing\n}\nextern class Plain : ObjC.Object\n@trusted\nextern category Extras : Thing {\n    @returns_not_retained\n    \"otherThing:\" other :: ref Thing -> Thing\n}\n@returns_retained\nextern \"make\" def make :: unit -> Thing\n",
                0,
            )
            .unwrap(),
        );
        // A24: anonymous union types and type test patterns.
        seen.extend(
            round_trips(
                "def f :: (i64 | (string | bool)) -> i64 = \\v ->\n    match v with\n    | :? i64 as n -> n\n    | :? string | :? bool -> 0\n",
                0,
            )
            .unwrap(),
        );
        seen.extend(
            round_trips(
                "let ch: Channel<i64> = Channel.make 1\nselect\n| recv x from ch when true -> 1\n| send 2 to ch -> 2\n| default -> 3\n",
                0,
            )
            .unwrap(),
        );
        seen.extend(
            round_trips(
                "pure def apply :: pure (i64 -> i64) -> i64 -> i64 = \\f value -> f value\n\
                 class Measure<'a> { pure def size :: 'a -> i64 }\n",
                0,
            )
            .unwrap(),
        );
        seen.extend(
            round_trips(
                "def g :: Maybe<i64> -> Maybe<i64> = \\m ->\n    let a = if let Some n = m when n > 0 then n else 0\n    let mut cur = m\n    while let Some k = cur when k > 0 do cur = None\n    Maybe {\n        while let Some z = cur when z > 0 do return! Some ()\n        if let Some x = m when x > 0 then return a + x\n    }\n",
                0,
            )
            .unwrap(),
        );
        seen.extend(
            round_trips(
                "@last_error\nextern \"CloseHandle\" def close_raw :: i64 -> bool * i32u\n",
                0,
            )
            .unwrap(),
        );
        seen.extend(
            round_trips(
                "def f :: i64 -> i64 = \\n ->\n    let mut x = n\n    x += 1\n    x -= 2\n    x *= 3\n    x /= 2\n    x %= 5\n    x\n",
                0,
            )
            .unwrap(),
        );
        // A45: parenthesized constant expressions in fixed-array lengths and type arguments.
        seen.extend(
            round_trips(
                "const H: i64 = 16\nrecord Grid<const N: i64> { cells: [ubyte; (N + H)] }\ndef f :: Grid<(H * 2)> -> i64 = \\g -> g.cells.length\n",
                0,
            )
            .unwrap(),
        );
        // A49: const-generic function declarations (`i64` and `bool`) and turbofish `::<...>` calls.
        seen.extend(
            round_trips(
                "def kern<const KIND: i64, const STOPS: bool> :: i64 -> i64 = \\x -> if STOPS then x + KIND else x\ndef run :: i64 -> i64 = \\x -> kern::<1, true> x + kern::<-2, false> x\n",
                0,
            )
            .unwrap(),
        );
        // A55: optional chaining (`?.field`, `?[key]`) and `Arena.cyclic` blocks.
        seen.extend(
            round_trips(
                "def step :: Arena.Arena<i64> -> Arena.Handle<i64> -> Maybe<ref i64> = \\g h -> g?[h]\ndef make :: unit -> i64 = \\() ->\n    let mut g = Arena.empty ()\n    let (h1, h2) = Arena.cyclic g {\n        let a: i64 = 10\n        let b = 20\n        (a, b)\n    }\n    (Maybe.Some g)?[h1]?.length + g[h2]\n",
                0,
            )
            .unwrap(),
        );
        seen.extend(
            round_trips(
                "def unwrap :: Maybe<i64> -> i64 = \\m ->\n    let Some x = m else return 0\n    x\n",
                0,
            )
            .unwrap(),
        );
        // A50: `@packed(U)` records across all five unsigned backing integer widths and `@bits(W)`.
        seen.extend(
            round_trips(
                "@packed(i8u) record P8 { a: 4, b: i8 @bits(4) }\n\
                 @packed(i16u) record P16 { state: 12, mut skip_mode: 2, flag: bool }\n\
                 @packed(i32u) record P32 { lo: i16u, hi: 16 }\n\
                 @packed(i64u) record P64 { x: i64u @bits(40), y: 24 }\n\
                 @packed(i128u) record P128 { lo: i64u, hi: i64 }\n",
                0,
            )
            .unwrap(),
        );
        // A60: `@newtype`, structural `{ v: T | P }`, and static `@refines` / `@returns`.
        seen.extend(
            round_trips(
                "@newtype\ntype Port = { v: i32 | v >= 1 && v <= 65535 } deriving (Eq, Ord)\n\
                 type PosI32 = { v: i32 | v > 0 }\n\
                 def at :: i64 -> ref [i32] -> i32 = \\i xs ->\n\
                     @refines i >= 0 && i < xs.length\n\
                     @returns \\r -> r == r\n\
                     xs[i]\n",
                0,
            )
            .unwrap(),
        );
        // E32: `@cfg` before every kind of top-level declaration, with every form of predicate.
        seen.extend(
            round_trips(
                "@cfg(os = \"macos\")\nusing Gfx::Cocoa\n\
                 @cfg(arch = \"x86_64\")\ntype Alias = i64\n\
                 @cfg(family = \"unix\")\nconst Limit: i64 = 1\n\
                 @cfg(all())\nextern \"getpid\" def pid :: unit -> i32\n\
                 @cfg(any(os = \"linux\", os = \"windows\"))\nextern type Handle\n\
                 @cfg(not(os = \"windows\"))\n@cfg(arch = \"aarch64\")\nextern class NSApplication : ObjC.Object\n\
                 @cfg(os = \"windows\")\nextern interface IFoo : Com.IUnknown \"6f1d8a2e-4c1b-4f7e-9d38-2b5a7c90e011\" {}\n\
                 @cfg(os = \"macos\")\nextern category Extras : NSApplication {\n    \"extraValue\" extra :: unit -> i64\n}\n\
                 @cfg(os = \"macos\")\nextern protocol Delegate : ObjC.Object\n\
                 @cfg(os = \"linux\")\nrecord Point { x: i64 }\n\
                 @cfg(os = \"linux\")\nunion Shape = Dot | Circle of i64\n\
                 @cfg(os = \"linux\")\ndef f :: i64 = 1\n\
                 @cfg(os = \"linux\")\nclass Sized<'a> {\n    def size :: ref 'a -> i64\n}\n\
                 @cfg(os = \"linux\")\ninstance Eq<Shape> {\n    fn eq left right = true\n}\n\
                 @cfg(os = \"linux\")\ntest \"f\" = f == 1\n\
                 @cfg(os = \"linux\")\nbench \"f\" = \\iterations -> iterations\n",
                0,
            )
            .unwrap(),
        );
        // Only the checker, the computation expansion and `Bits.ushr` make these variants.
        let mut program = parse_with_source_all("def f :: i64 = 1\n", 0).unwrap();
        let body = program.functions[0].body.clone();
        let name = Ident {
            provenance: Provenance::Generated,
            ..program.functions[0].name.clone()
        };
        let made = |kind| Expr {
            kind,
            ..body.clone()
        };
        program.functions[0].body.kind = ExprKind::Tuple(vec![
            made(ExprKind::DynDispatch { slot: 3, slots: 7 }),
            made(ExprKind::QualifiedFunction(name)),
            made(ExprKind::ComputationBoundary(Box::new(body.clone()))),
            made(ExprKind::Binary(
                BinaryOp::ShiftRightUnsigned,
                Box::new(body.clone()),
                Box::new(body.clone()),
            )),
            made(ExprKind::Match {
                value: Box::new(body.clone()),
                arms: Vec::new(),
                origin: MatchOrigin::ComputationDestructuring,
            }),
            made(ExprKind::Match {
                value: Box::new(body.clone()),
                arms: Vec::new(),
                origin: MatchOrigin::ForDestructuring,
            }),
            made(ExprKind::Match {
                value: Box::new(body.clone()),
                arms: Vec::new(),
                origin: MatchOrigin::LetDestructuring,
            }),
            made(ExprKind::Match {
                value: Box::new(body.clone()),
                arms: Vec::new(),
                origin: MatchOrigin::Internal,
            }),
            made(ExprKind::Match {
                value: Box::new(body.clone()),
                arms: Vec::new(),
                origin: MatchOrigin::IfLet,
            }),
            made(ExprKind::Match {
                value: Box::new(body.clone()),
                arms: Vec::new(),
                origin: MatchOrigin::WhileLet,
            }),
            made(ExprKind::Match {
                value: Box::new(body.clone()),
                arms: Vec::new(),
                origin: MatchOrigin::MatchLambda,
            }),
            made(ExprKind::FromEnd(Box::new(body.clone()))),
            made(ExprKind::MultiIndex {
                value: Box::new(body.clone()),
                keys: vec![
                    IndexComponent::Expr(body.clone()),
                    IndexComponent::Range(Box::new(RangeKey {
                        start: None,
                        end: None,
                        step: None,
                        ends: RangeEnds {
                            start_open: false,
                            end_closed: true,
                        },
                    })),
                    IndexComponent::Whole(Span::default()),
                ]
                .into_boxed_slice(),
                borrow: Some(false),
            }),
            made(ExprKind::TypeApply(
                Box::new(body.clone()),
                Vec::new().into_boxed_slice(),
            )),
            made(ExprKind::OptionalField(
                Box::new(body.clone()),
                Ident {
                    text: "next".into(),
                    span: Span::default(),
                    provenance: Provenance::User,
                },
            )),
            made(ExprKind::OptionalIndex(
                Box::new(body.clone()),
                Box::new(body.clone()),
            )),
            made(ExprKind::PostfixAt(
                Box::new(body.clone()),
                Box::new(body.clone()),
            )),
            made(ExprKind::OptionalPostfixAt(
                Box::new(body.clone()),
                Box::new(body.clone()),
            )),
            made(ExprKind::WideInteger(
                "340282366920938463463374607431768211456".into(),
            )),
            made(ExprKind::OptionalPipe(
                Box::new(body.clone()),
                Box::new(body.clone()),
            )),
            made(ExprKind::ArenaCyclic(Box::new(ArenaCyclicExpr {
                arena: body.clone(),
                bindings: vec![(
                    Ident {
                        text: "h".into(),
                        span: Span::default(),
                        provenance: Provenance::User,
                    },
                    None,
                    body.clone(),
                )],
                result: Some(body.clone()),
            }))),
        ]);
        let mut out = Writer::new(Mode::Full, 0, MAX_DEPTH);
        program.put(&mut out).unwrap();
        assert_eq!(
            format!("{:?}", decode(&out.bytes, 0).unwrap()),
            format!("{program:?}")
        );
        seen.extend(out.seen);
        for (name, count) in [
            ("ConstraintName", 2),
            ("Kind", 2),
            ("TypeExprKind", 21),
            ("StringLiteral", 2),
            ("ExprKind", 64),
            ("IndexComponent", 3),
            ("SelectHead", 3),
            ("PatternKind", 16),
            ("ComputationStatementKind", 11),
            ("SourceKind", 0),
            ("Provenance", 2),
            ("Visibility", 2),
            ("PackedWidth", 5),
            // `ObjcLocal`, `ObjcSync` and `ObjcMain` (tags 4 to 6) are the kinds of the checker's
            // handle types; an `extern class` declaration writes `sync` and `main` as spans, not a
            // `HandleKind` (M01, M09).
            ("HandleKind", 4),
            ("Recursion", 3),
            ("DeriveClass", 8),
            ("ContractKind", 4),
            ("UnaryOp", 4),
            ("BinaryOp", 21),
            ("MatchOrigin", 11),
            ("Notation", 2),
            ("FormatAlign", 3),
            ("FormatKind", 6),
            ("CfgKey", 3),
            ("CfgPredicate", 4),
            ("CfgDeclaration", 16),
        ] {
            // The tags of removed variants stay unused (TZ12: `Task<T>`, `task { }` and its binds).
            let retired = [("TypeExprKind", 11), ("ExprKind", 17), ("ExprKind", 18)];
            let missing: Vec<_> = (0..count)
                .filter(|tag| !seen.contains(&(name, *tag)) && !retired.contains(&(name, *tag)))
                .collect();
            assert!(
                missing.is_empty(),
                "no example writes {name} tags {missing:?}"
            );
        }
    }

    /// The largest `count` up to 200 for which `make(count)` parses.
    fn deepest(make: impl Fn(usize) -> String) -> String {
        (0..=200)
            .rev()
            .map(make)
            .find(|text| parse_with_source_all(text, 0).is_ok())
            .expect("some depth parses")
    }

    #[test]
    fn round_trips_deepest_accepted_nesting() {
        let mut texts = vec![
            deepest(|n| format!("fn f() -> i64 {{ {}1{} }}", "(".repeat(n), ")".repeat(n))),
            deepest(|n| format!("fn f() -> i64 {{ {}1 }}", "1 + ".repeat(n))),
            deepest(|n| {
                format!(
                    "fn f() -> i64 {{ {} {{ 1 }} }}",
                    "if true { 0 } else ".repeat(n)
                )
            }),
            deepest(|n| format!("type T = {}i64{}\n", "[".repeat(n), "]".repeat(n))),
            // A24: anonymous unions nested in their last member.
            deepest(|n| format!("type T = {}i64{}\n", "(i64 | ".repeat(n), ")".repeat(n))),
            deepest(|n| {
                format!(
                    "def f :: i64 -> i64 = \\x ->\n    match x with\n    | {}y{} -> y\n",
                    "(".repeat(n),
                    ")".repeat(n)
                )
            }),
        ];
        for (prefix, suffix) in [
            ("Module.f(", ")"),
            ("values[", "]"),
            ("R { x: ", "}"),
            ("Module.R { x: ", "}"),
            ("[", "]"),
            ("[|", "|]"),
            ("new [i64](1, i -> ", ")"),
            ("new [|i64|](1, i -> ", ")"),
            ("{ value with x = ", " }"),
            ("- ", ""),
        ] {
            texts.push(deepest(|n| {
                format!(
                    "fn f() -> i64 {{ {}0{} }}",
                    prefix.repeat(n),
                    suffix.repeat(n)
                )
            }));
        }
        for text in texts {
            assert!(round_trips(&text, 4).is_some());
        }
    }

    const SMALL: &str = "/// A point.\nrecord P { x: i64 }\n\ndef f :: i64 -> i64 = \\x -> x + 1\n\ntest \"f\" = f 1 == 2\n\nf 2\n";

    #[test]
    fn preserves_pure_contracts_and_own_parameters() {
        let source = "pure def f :: own string -> i64 = \\s -> s.length\npure def g :: i64 -> i64\nfn g n = n + 1\n";
        assert!(round_trips(source, 0).is_some());
        assert_ne!(interface(source), interface(&source.replace("pure ", "")));
    }

    #[test]
    fn rejects_every_truncation() {
        let program = parse_with_source_all(SMALL, 0).unwrap();
        let bytes = encode(&program, 0, Mode::Full).unwrap();
        for length in 0..bytes.len() {
            assert_eq!(decode(&bytes[..length], 0).err(), Some(Invalid), "{length}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(decode(&longer, 0).err(), Some(Invalid));
    }

    #[test]
    fn rejects_flipped_bytes() {
        let program = parse_with_source_all(SMALL, 0).unwrap();
        let bytes = encode(&program, 0, Mode::Full).unwrap();
        for index in 0..bytes.len() {
            for mask in [0x01, 0x80, 0xff] {
                let mut flipped = bytes.clone();
                flipped[index] ^= mask;
                // Any result but a panic or an unbounded allocation is acceptable.
                let _ = decode(&flipped, 0);
            }
        }
    }

    #[test]
    fn rejects_excessive_depth() {
        let mut program = parse_with_source_all("def f :: i64 = 1\n", 0).unwrap();
        let mut ty = TypeExpr {
            kind: TypeExprKind::Named("i64".into()),
            span: Span::default(),
        };
        for _ in 0..600 {
            ty = TypeExpr {
                kind: TypeExprKind::Array(Box::new(ty)),
                span: Span::default(),
            };
        }
        program.dyn_types.push(ty);
        assert_eq!(encode(&program, 0, Mode::Full).err(), Some(Invalid));
        let bytes = encode_within(&program, 0, Mode::Full, u32::MAX).unwrap();
        assert_eq!(decode(&bytes, 0).err(), Some(Invalid));
    }

    /// E32: the decoder reads a `@cfg` predicate as deep as the parser does, and no deeper.
    #[test]
    fn decodes_cfg_predicates_as_deep_as_the_parser_reads() {
        let mut program =
            parse_with_source_all("@cfg(os = \"linux\")\ndef f :: i64 = 1\n", 0).unwrap();
        let wraps: [fn(CfgPredicate) -> CfgPredicate; 2] = [
            |predicate| CfgPredicate::Not(Box::new(predicate)),
            |predicate| CfgPredicate::Any(vec![predicate]),
        ];
        for wrap in wraps {
            for (depth, decodes) in [(MAX_CFG_DEPTH, true), (MAX_CFG_DEPTH + 1, false)] {
                let leaf = CfgPredicate::Equals(CfgKey::Os, "macos");
                let predicate = (1..depth).fold(leaf, |predicate, _| wrap(predicate));
                program.cfg_attributes[0].predicates = vec![predicate];
                let bytes = encode(&program, 0, Mode::Full).unwrap();
                assert_eq!(decode(&bytes, 0).is_ok(), decodes, "{depth}");
            }
        }
    }

    /// E32: which declaration a `@cfg` is on, and its predicate, are part of the interface.
    #[test]
    fn interface_sees_the_declarations_under_cfg() {
        let first = "@cfg(os = \"macos\")\ndef a :: i64 = 1\ndef b :: i64 = 2\n";
        let second = "def a :: i64 = 1\n@cfg(os = \"macos\")\ndef b :: i64 = 2\n";
        assert_ne!(interface(first), interface(second));
        assert_ne!(
            interface(first),
            interface(&first.replace("macos", "linux"))
        );
        assert_ne!(
            interface(first),
            interface("def a :: i64 = 1\ndef b :: i64 = 2\n")
        );
        assert_eq!(interface(first), interface(&format!("\n\n{first}")));
    }

    #[test]
    fn rejects_foreign_source_spans() {
        let program = parse_with_source_all("def f :: i64 = 1\n", 2).unwrap();
        assert!(encode(&program, 2, Mode::Full).is_ok());
        assert_eq!(encode(&program, 1, Mode::Full).err(), Some(Invalid));
    }

    fn interface(text: &str) -> [u8; 32] {
        let program =
            parse_with_source_all(text, 0).unwrap_or_else(|errors| panic!("{text}\n{errors:?}"));
        crate::frontend_cache::interface_hash(&[1; 32], &program, 0).unwrap()
    }

    const BASE: &str = "/// Adds one.
def add_one :: i64 -> i64 = \\x -> x + 1

record Point { x: i64, y: i64 }

record Pair { left: i64, right: i64 }

union Shape = Dot | Circle of i64

const Limit: i64 = 10

class Size<'value> {
    def size :: ref 'value -> i64
    def twice :: ref 'value -> i64 = \\value -> Size.size value * 2
}

instance Size<Point> {
    fn size point = point.x
}

test \"adds\" = add_one 1 == 2

add_one 41
";

    /// Replaces the only occurrence of `from` in `BASE`.
    fn edited(from: &str, to: &str) -> String {
        assert_eq!(BASE.matches(from).count(), 1, "{from}");
        BASE.replacen(from, to, 1)
    }

    /// A pattern parameter is named after the position of its pattern, which an edit of a body
    /// above it moves (PB27: the root interfaces of a dependency summary must not follow it).
    #[test]
    fn interface_ignores_the_position_of_a_pattern_parameter() {
        let text = "def first :: i64 -> i64 = \\x -> x + 1\n\ndef main :: unit -> i32 = \\() -> 0\n\ndef pair :: i64 * i64 -> i64 = \\(left, right) -> left + right\n";
        let base = interface(text);
        for edited in [
            text.replace("x + 1", "x + 1000000"),
            text.replace("\\x -> x + 1", "\\x ->\n    // a comment\n    x + 1"),
        ] {
            assert_ne!(edited, text);
            assert_eq!(interface(&edited), base, "{edited}");
        }
        // Whether a parameter is a pattern, and its type, stay part of the interface.
        assert_ne!(interface(&text.replace("\\() -> 0", "\\_unit -> 0")), base);
        assert_ne!(
            interface(&text.replace("def main :: unit -> i32", "def main :: unit -> i64")),
            base
        );
    }

    #[test]
    fn interface_ignores_bodies_docs_and_positions() {
        let base = interface(BASE);
        for text in [
            edited("\\x -> x + 1", "\\x -> 1 + x"),
            edited("/// Adds one.", "/// Increments."),
            format!("\n\n{BASE}"),
            edited("add_one 1 == 2", "add_one 2 == 3"),
            edited("add_one 41\n", "add_one 1\n"),
            edited("fn size point = point.x", "fn size point = point.y"),
        ] {
            assert_eq!(interface(&text), base, "{text}");
        }
    }

    #[test]
    fn interface_changes_with_headers() {
        let base = interface(BASE);
        for text in [
            edited("def add_one :: i64 -> i64", "def add_one :: i32 -> i64"),
            edited("def add_one :: i64 -> i64", "def add_one :: i64 -> i32"),
            edited("def add_one", "private def add_one"),
            edited("def add_one", "const def add_one"),
            edited(
                "record Point { x: i64, y: i64 }",
                "record Point { x: i64, z: i64 }",
            ),
            edited(
                "record Point { x: i64, y: i64 }",
                "@packed(i128u) record Point { x: i64, y: i64 }",
            ),
            edited(
                "record Point { x: i64, y: i64 }",
                "@packed(i128u) record Point { x: i64 @bits(32), y: i64 }",
            ),
            edited(
                "record Point { x: i64, y: i64 }",
                "@soa record Point { x: i64, y: i64 }",
            ),
            edited("Dot | Circle of i64", "Dot | Circle of i64 | Square of i64"),
            edited("Size.size value * 2", "Size.size value * 3"),
            edited("const Limit: i64 = 10", "const Limit: i64 = 11"),
            // `Program` keeps the order within each kind of declaration.
            edited(
                "record Point { x: i64, y: i64 }\n\nrecord Pair { left: i64, right: i64 }",
                "record Pair { left: i64, right: i64 }\n\nrecord Point { x: i64, y: i64 }",
            ),
        ] {
            assert_ne!(interface(&text), base, "{text}");
        }
    }

    /// A24: an anonymous union or a type test written only in a body or the entry makes the checker
    /// synthesize declarations for the whole program, so the interface changes with it.
    #[test]
    fn interface_sees_body_only_anonymous_unions() {
        let base = interface(BASE);
        for text in [
            edited(
                "\\x -> x + 1",
                "\\x ->\n    let v: (i64 | string) = x\n    x + 1",
            ),
            edited("add_one 41\n", "let v: (i64 | string) = 41\nadd_one 41\n"),
            edited(
                "fn size point = point.x",
                "fn size point = match point.x with\n        | :? i64 -> 1\n        | _ -> 0",
            ),
            edited(
                "fn size point = point.x",
                "fn size point = {\n    while let :? i64 = point.x do break\n    0\n}",
            ),
            edited(
                "fn size point = point.x",
                "fn size point = {\n    let :? i64 = point.x else return 0;\n    0\n}",
            ),
        ] {
            assert_ne!(interface(&text), base, "{text}");
        }
    }

    #[test]
    fn pins_encoding_format() {
        // A failure here means the encoding changed: bump `FRONTEND_FORMAT` and update the golden.
        let program = parse_with_source_all(SMALL, 0).unwrap();
        let hex: String = encode(&program, 0, Mode::Full)
            .unwrap()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(hex, GOLDEN);
    }

    #[test]
    fn round_trips_record_field_punning() {
        let source = "\
record Point { x: i64, y: i64 }
def work :: i64 -> i64 -> Point
fn work x y =
    let p = Point { x, y: y + 1 }
    let q = { p with x, y = 2 }
    match q with
    | Point { x, y = b } -> Point { x, y: b }
";
        assert!(round_trips(source, 0).is_some());
    }

    #[test]
    fn round_trips_union_regions_and_interface_sees_them() {
        let source = "\
union RespView<'a> {r s} =
    | Bulk of ref {r} [ubyte]
    | Tag of ref {s} 'a
    | Integer of i64
    | Null
";
        let single = source
            .replace("{r s}", "{r}")
            .replace("ref {s} 'a", "ref {r} 'a");
        assert!(round_trips(source, 0).is_some());
        assert_ne!(interface(source), interface(&single));
    }

    #[test]
    fn round_trips_iterator_constraints_and_interface_sees_them() {
        let source = "\
def count :: Iterator<'it, 'a> => own 'it -> i64
fn count _it = 0
";
        let changed = source.replace("Iterator<'it, 'a>", "Iterator<'it, i64>");
        assert!(round_trips(source, 0).is_some());
        assert_ne!(interface(source), interface(&changed));
    }

    #[test]
    fn round_trips_tuple_destructuring_assignment() {
        let source = "\
record Pair { x: i64, y: i64 }
def step :: i64 -> i64 -> i64
fn step a0 b0 =
    let mut a = a0
    let mut b = b0
    let mut p = Pair { x: 0, y: 0 }
    let mut xs = [1, 2]
    (a, b) = (b, a)
    (p.x, _, (p.y, xs[0])) = (a, 99, (b, a + b))
    p.x + p.y + xs[0]
";
        assert!(round_trips(source, 0).is_some());
    }

    #[test]
    fn round_trips_packed_records_and_interface_sees_them() {
        let source = "\
@packed(i16u)
record TransEntry {
    state: 12,
    null_kind: i8u @bits(2),
    @json \"skip\" mut skip_mode: 2,
} deriving (Eq, Ord, Hash, Display, Default)
";
        assert!(round_trips(source, 0).is_some());
        assert_ne!(
            interface(source),
            interface(&source.replace("@packed(i16u)", "@packed(i32u)"))
        );
        assert_ne!(
            interface(source),
            interface(&source.replace("state: 12", "state: 11"))
        );
        assert_ne!(
            interface(source),
            interface(&source.replace("@bits(2)", "@bits(1)"))
        );
    }

    #[test]
    fn round_trips_soa_records_and_interface_sees_them() {
        let source = "\
@soa
record Node<'a> {
    tag: i8u,
    payload: 'a,
} deriving (Eq)
";
        assert!(round_trips(source, 0).is_some());
        assert_ne!(interface(source), interface(&source.replace("@soa\n", "")));
    }

    #[test]
    fn round_trips_refinements_and_interface_sees_them() {
        let source = "\
@newtype
type Port = { v: i32 | v >= 1 && v <= 65535 } deriving (Eq, Ord)
def at :: i64 -> ref [i32] -> i32 = \\i xs ->
    @refines i >= 0 && i < xs.length
    @returns \\r -> r >= 0
    xs[i]
";
        assert!(round_trips(source, 0).is_some());
        assert_ne!(
            interface(source),
            interface(&source.replace("v <= 65535", "v <= 8080"))
        );
        assert_ne!(
            interface(source),
            interface(
                &source
                    .replace("@newtype\n", "")
                    .replace(" deriving (Eq, Ord)", "")
            )
        );
        assert_ne!(
            interface(source),
            interface(&source.replace("i < xs.length", "i <= xs.length"))
        );
        assert_ne!(
            interface(source),
            interface(&source.replace("r >= 0", "r > 0"))
        );
    }

    #[test]
    fn round_trips_ambiguous_argument_pattern() {
        let source = "\
const MAX: i64 = 4
union Wrap = Empty | Full of i64
def (|Divisible|_|) :: i64 -> i64 -> bool = \\d n -> n % d == 0
def f :: Wrap -> i64 -> i64 = \\w n ->
    match (w, n) with
    | (Full -1, Divisible (MAX - 1)) -> 1
    | _ -> 0
";
        assert!(round_trips(source, 0).is_some());
    }

    const GOLDEN: &str = concat!(
        "00000000000000000000000101084120706f696e742e000c0100000001501415010000000101781819010000",
        "036936341b1e010000000000010001662627010000000000000000010178393a010000036936342b2e01",
        "0000000003693634323501000e000a01783e3f01003e3f0101000100424301013e4301020000000001",
        "01664a4d010e050f0a01665051010050510101010001005253010150530102000200575801015058",
        "010345580100011c000f0a01665a5b01005a5b0101010002005c5d01015a5d01025a5d0103000000",
        "0000000000000000000000030022450000",
    );
}
