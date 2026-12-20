//! The tag range facts that union exhaustiveness allows (PR67), and the audit that checks them.
//!
//! A union value written by compiled code always carries a tag in `0..N`, where `N` is the number
//! of cases declared on the union. In `Off` mode the emitter keeps the trapping default arm on
//! exhaustive union `switch` instructions and emits no tag facts; in `Proven` mode it marks an
//! exhaustive union `switch` default block as `unreachable` and tells LLVM `icmp ult i32 %tag, N`
//! via `llvm.assume` at pattern-matching reads of integer-stored tags; in `Audit` mode it keeps
//! the trapping default arm and checks `icmp ult i32 %tag, N` with `TrapKind::PatternMismatch`
//! instead of assuming it.

use super::*;

/// The environment variable that chooses the mode of the compiler's commands and test suites.
pub const ENVIRONMENT_VARIABLE: &str = "TSUZURI_TAG_FACTS";

/// What the emitter writes for the invariant that an integer-stored union tag is `< N`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagFacts {
    /// Trapping default arms and no tag facts.
    Off,
    /// `unreachable` default arms on full-case union `switch` instructions and `llvm.assume` on
    /// pattern-matching reads of integer-stored tags.
    Proven,
    /// Trapping default arms and runtime `TrapKind::PatternMismatch` checks in place of
    /// `llvm.assume` at pattern-matching reads of integer-stored tags.
    Audit,
}

impl TagFacts {
    /// The mode when nothing chooses one (PR67 Phase 2: `Proven` enabled by default).
    pub const DEFAULT: Self = Self::Proven;

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Proven => "proven",
            Self::Audit => "audit",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Off, Self::Proven, Self::Audit]
            .into_iter()
            .find(|mode| mode.name() == text)
    }

    /// The mode that `TSUZURI_TAG_FACTS` names; the default when it is unset or empty. Any other
    /// value is an error: a mode that was asked for and does not exist must not fall back silently.
    pub fn from_environment() -> Result<Self, Diagnostic> {
        let invalid = |value: &str| {
            Diagnostic::of(
                DiagnosticKind::InvalidTagFactSetting,
                format!("{ENVIRONMENT_VARIABLE} must be off, proven or audit, not '{value}'"),
                Span::default(),
            )
        };
        match std::env::var(ENVIRONMENT_VARIABLE) {
            Ok(value) if value.is_empty() => Ok(Self::DEFAULT),
            Ok(value) => Self::parse(&value).ok_or_else(|| invalid(&value)),
            Err(std::env::VarError::NotPresent) => Ok(Self::DEFAULT),
            Err(std::env::VarError::NotUnicode(value)) => Err(invalid(&value.to_string_lossy())),
        }
    }
}

impl Default for TagFacts {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl FunctionEmitter<'_, '_> {
    /// Records (`Proven`) or checks (`Audit`) that `tag` is in `0..N` for a pattern-matching read
    /// of an integer-stored union tag.
    pub(super) fn note_tag(&mut self, ty: &Type, tag: &str) {
        let mode = self.globals.tag_facts;
        if mode == TagFacts::Off {
            return;
        }
        let Type::Union(id, _) = ty else {
            return;
        };
        let width = layout::tag_width(ty, self.module);
        if width == 0 {
            return;
        }
        if !self.module.types().recursive(ty)
            && matches!(self.union_layout(ty), layout::UnionLayout::Niche { .. })
        {
            return;
        }
        let cases = self.module.unions[*id].cases.len();
        let limit = 1u64 << (width * 8);
        if cases == 0 || (cases as u64) >= limit {
            return;
        }
        let valid = self.value(format!("icmp ult i32 {tag}, {cases}"));
        match mode {
            TagFacts::Off => unreachable!(),
            TagFacts::Proven => {
                self.intrinsics
                    .insert("declare void @llvm.assume(i1)".into());
                self.instruction(format!("call void @llvm.assume(i1 {valid})"));
            }
            TagFacts::Audit => {
                self.guard(&valid, TrapKind::PatternMismatch);
            }
        }
    }
}
