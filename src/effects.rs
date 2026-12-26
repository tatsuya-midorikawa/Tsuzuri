//! The effect summary of each function (A20, W19, M09): a set of the 16 effects of D-53, inferred from
//! the typed IR after specialization and closure lowering, and the checks of the effect attributes
//! `@no_alloc`, `@no_copy`, `@no_trap` and `@terminates`.
//!
//! The analysis only reads the typed IR: it changes no type, ownership or specialization rule and
//! no emitted byte. Each function's own body gives its direct sources (appendix A and B of A20);
//! the references between functions are edges, and a strongly connected component of the call
//! graph shares one summary, the union of its members' sources and of its callees' summaries.
//! A program without effect attributes computes nothing (`needed`).

use std::collections::VecDeque;

use super::*;
use crate::copies::{CopyCost, CopySite};
use crate::syntax::EffectKind;

/// One effect of the D-53 vocabulary. The order is the order of the names.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
#[repr(u8)]
pub enum Effect {
    Alloc,
    Atomic,
    Copy,
    Debug,
    Diverge,
    Extern,
    Gpu,
    Io,
    MainThread,
    Net,
    Os,
    Pinned,
    Rc,
    Task,
    Trap,
    UserDrop,
}

impl Effect {
    pub const ALL: [Effect; 16] = [
        Effect::Alloc,
        Effect::Atomic,
        Effect::Copy,
        Effect::Debug,
        Effect::Diverge,
        Effect::Extern,
        Effect::Gpu,
        Effect::Io,
        Effect::MainThread,
        Effect::Net,
        Effect::Os,
        Effect::Pinned,
        Effect::Rc,
        Effect::Task,
        Effect::Trap,
        Effect::UserDrop,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Effect::Alloc => "alloc",
            Effect::Atomic => "atomic",
            Effect::Copy => "copy",
            Effect::Debug => "debug",
            Effect::Diverge => "diverge",
            Effect::Extern => "extern",
            Effect::Gpu => "gpu",
            Effect::Io => "io",
            Effect::MainThread => "main_thread",
            Effect::Net => "net",
            Effect::Os => "os",
            Effect::Pinned => "pinned",
            Effect::Rc => "rc",
            Effect::Task => "task",
            Effect::Trap => "trap",
            Effect::UserDrop => "user_drop",
        }
    }

    pub fn from_name(name: &str) -> Option<Effect> {
        Effect::ALL.into_iter().find(|effect| effect.name() == name)
    }
}

/// A set of effects, one bit per `Effect` in name order.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct EffectSet(u16);

impl EffectSet {
    pub const EMPTY: EffectSet = EffectSet(0);
    pub const ALL: EffectSet = EffectSet(u16::MAX);
    /// What A19's `pure` forbids: the 10 effects that are not `alloc`, `copy`, `diverge` or `trap`,
    /// nor the two that only say which thread the code may run on (`pinned`, `main_thread`).
    pub const PURE_FORBIDDEN: EffectSet = EffectSet::of(&[
        Effect::Atomic,
        Effect::Debug,
        Effect::Extern,
        Effect::Gpu,
        Effect::Io,
        Effect::Net,
        Effect::Os,
        Effect::Rc,
        Effect::Task,
        Effect::UserDrop,
    ]);

    pub const fn of(effects: &[Effect]) -> EffectSet {
        let mut bits = 0u16;
        let mut index = 0;
        while index < effects.len() {
            bits |= 1 << effects[index] as u8;
            index += 1;
        }
        EffectSet(bits)
    }

    pub fn contains(self, effect: Effect) -> bool {
        self.0 & (1 << effect as u8) != 0
    }

    pub fn insert(&mut self, effect: Effect) {
        self.0 |= 1 << effect as u8;
    }

    pub const fn union(self, other: EffectSet) -> EffectSet {
        EffectSet(self.0 | other.0)
    }

    pub fn intersection(self, other: EffectSet) -> EffectSet {
        EffectSet(self.0 & other.0)
    }

    pub fn intersects(self, other: EffectSet) -> bool {
        self.0 & other.0 != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The effects of the set in name order.
    pub fn iter(self) -> impl Iterator<Item = Effect> {
        Effect::ALL
            .into_iter()
            .filter(move |effect| self.contains(*effect))
    }

    pub fn names(self) -> Vec<&'static str> {
        self.iter().map(Effect::name).collect()
    }
}

/// The effects that this compiler computes. A checked attribute whose effect is not here is
/// rejected (`effect_attribute_unavailable`, A20 D19).
pub const SUPPORTED: EffectSet = EffectSet::ALL;

/// The effects that an attribute forbids in the summary; an unknown call breaks every attribute.
pub fn forbidden(kind: EffectKind) -> EffectSet {
    match kind {
        EffectKind::NoAlloc => EffectSet::of(&[Effect::Alloc, Effect::Extern]),
        EffectKind::NoCopy => EffectSet::of(&[Effect::Copy]),
        EffectKind::NoTrap => EffectSet::of(&[Effect::Trap, Effect::Extern]),
        EffectKind::Terminates => EffectSet::of(&[Effect::Diverge, Effect::Extern]),
    }
}

/// E15: the `@trusted` property that vouches for an extern function under an attribute.
pub fn trusted_property(kind: EffectKind) -> u8 {
    crate::syntax::trusted_property_bit(kind.name()).expect("every effect attribute is a property")
}

/// The effect that an attribute promises to be absent.
pub fn attribute_effect(kind: EffectKind) -> Effect {
    match kind {
        EffectKind::NoAlloc => Effect::Alloc,
        EffectKind::NoCopy => Effect::Copy,
        EffectKind::NoTrap => Effect::Trap,
        EffectKind::Terminates => Effect::Diverge,
    }
}

/// Why a summary cannot say what a function does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unknown {
    /// It reaches a `dyn` dispatch.
    Dyn,
    /// It reaches an expression that specialization did not resolve.
    Unresolved,
    /// It takes a function value and reaches a call of a function or task value that its caller
    /// can choose.
    ValueCall,
    /// It drops a value behind a reference whose type hides values that may have a user `Drop`
    /// (GC35 / D-75).
    HiddenDrop,
}

impl Unknown {
    pub fn name(self) -> &'static str {
        match self {
            Unknown::Dyn => "dyn",
            Unknown::Unresolved => "unresolved",
            Unknown::ValueCall => "value_call",
            Unknown::HiddenDrop => "hidden_drop",
        }
    }
}

/// The reason of a direct source: a name of appendix J.1 and the built-in function, if any.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Why {
    pub code: &'static str,
    pub builtin: Option<Builtin>,
}

/// Where a function gets an effect: its own body, or a call of `callee` at `span`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Witness {
    Direct { span: Span, why: Why },
    Via { callee: usize, span: Span },
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Summary {
    pub effects: EffectSet,
    pub unknown: Option<Unknown>,
    /// The parameters (bit `i` for `parameters[i]`, captures first) that the function calls as
    /// functions; their effects are checked where the function is called (Phase 6).
    pub calls_params: u64,
    /// Whether the function drops an owned parameter whose type hides values that may carry a user
    /// `Drop` (checked directly on this function without propagating to callers; GC35 / D-75).
    pub drops_params: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    /// The functions that an effect attribute's function reaches.
    Reachable,
    All,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub scope: Scope,
    pub computed: EffectSet,
    /// Keep every direct source and exemption of each body (`FunctionEffects::sites`).
    pub sites: bool,
    /// E15: a `@trusted` property bit (`syntax::TRUSTED_PROPERTIES`). An extern function whose
    /// mark states it is not a source of `extern`; others still are.
    pub trusted: Option<u8>,
    /// A call of a value of a `pure` function type adds nothing: `computed` holds only effects
    /// that `pure` forbids, as for A21's contract conditions.
    pub pure_values: bool,
    /// The bodies are generic templates before specialization (A21's check of the contract lines
    /// of generic functions): a generic function stands for its instances and a lambda's body for
    /// its calls.
    pub templates: bool,
    /// Whether `WasmHeapFits` enforces the 16 MiB default WebAssembly heap limit.
    pub wasm_limited_heap: bool,
    /// Whether element strides use `wasm32` (32-bit pointers); `None` uses conservative bounds.
    pub wasm32: Option<bool>,
}

impl Options {
    /// What `check` computes: the effects that the program's attributes forbid.
    pub fn checking(module: &CheckedModule) -> Options {
        let mut computed = EffectSet::EMPTY;
        for function in &module.functions {
            for kind in function.origin.asserts.kinds() {
                computed = computed.union(forbidden(kind));
            }
        }
        Options::new(Scope::Reachable, computed.intersection(SUPPORTED))
    }

    pub fn new(scope: Scope, computed: EffectSet) -> Options {
        Options {
            scope,
            computed: computed.intersection(SUPPORTED),
            sites: false,
            trusted: None,
            pure_values: false,
            templates: false,
            wasm_limited_heap: true,
            wasm32: None,
        }
    }
}

/// A direct source of an effect in a body, or an exemption from one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Site {
    pub effect: Effect,
    pub span: Span,
    pub why: &'static str,
    pub exempt: bool,
}

/// One function's row for the facts (G26): its effects, the first site of each and the exemptions.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct EffectRow {
    pub id: usize,
    pub effects: Vec<&'static str>,
    pub unknown: Option<&'static str>,
    pub sites: Vec<EffectSite>,
    pub exempt_sites: Vec<EffectSite>,
    pub complete: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct EffectSite {
    pub effect: &'static str,
    pub span: Span,
    pub why: &'static str,
    /// The function ids of the chain to the direct source; empty for a direct source.
    pub via: Vec<usize>,
}

/// The summaries of a module, indexed like `module.functions`.
#[derive(Clone, Debug)]
pub struct FunctionEffects {
    pub summaries: Vec<Summary>,
    pub computed: EffectSet,
    reached: Vec<bool>,
    locals: Vec<EffectSet>,
    witnesses: Vec<[Option<Witness>; BITS]>,
    sites: Vec<Vec<Site>>,
    calls: Vec<Vec<CallSite>>,
    /// The references to attributed functions in each function.
    references: Vec<Vec<Reference>>,
    /// The function that the `cycle` source of `diverge` in each function refers to.
    cycle_targets: BTreeMap<usize, usize>,
    /// Earliest owned-parameter span whose type may hide a user `Drop` (GC35).
    drops_param_spans: Vec<Option<Span>>,
    empty: Summary,
}

const BITS: usize = 20;
const DYN: usize = 16;
const UNRESOLVED: usize = 17;
const VALUE_CALL: usize = 18;
const HIDDEN_DROP: usize = 19;

/// What an edge to a function carries to the function that refers to it (W19, M09). The edge of a
/// function value that goes straight to `Routine.with_locked_thread` (or to
/// `ObjC.pool`, which keeps the thread too; M10) does not carry `pinned`: the
/// thread is fixed there, but it is whichever thread the tzroutine runs on, so `main_thread` goes
/// on. The edge of one that goes to a callback `extern`, to `FnPtr.of` or to `MainThread.post`
/// carries neither: the thread is fixed, and it is the main thread or the wrapper checks that it
/// is.
const CARRY_PINNED: u8 = 1;
const CARRY_MAIN_THREAD: u8 = 2;
const CARRY_ALL: u8 = CARRY_PINNED | CARRY_MAIN_THREAD;

/// Where a function value goes, for the two effects that confine code to a thread.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Boundary {
    /// Anywhere else: the function's effects are those of whoever refers to it.
    #[default]
    None,
    /// `Routine.with_locked_thread`, `ObjC.pool`: some one thread.
    Locked,
    /// A callback `extern`, `FnPtr.of`, `MainThread.post` or `MainThread.after`: one thread, and
    /// the main thread where the function needs it.
    Entry,
}

impl Boundary {
    fn carry(self) -> u8 {
        match self {
            Boundary::None => CARRY_ALL,
            Boundary::Locked => CARRY_MAIN_THREAD,
            Boundary::Entry => 0,
        }
    }
}

fn bit(effect: Effect) -> usize {
    effect as usize
}

/// The 16 effects and the three sources of an unknown summary, as one bit set.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Bits(u32);

impl Bits {
    fn contains(self, index: usize) -> bool {
        self.0 & (1 << index) != 0
    }

    fn insert(&mut self, index: usize) {
        self.0 |= 1 << index;
    }

    fn effects(self) -> EffectSet {
        EffectSet((self.0 & 0xFFFF) as u16)
    }
}

/// What a built-in function does (appendix B of A20).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct BuiltinFacts {
    /// Its effect of the A19 vocabulary, `None` for a pure one.
    pub effect: Option<Effect>,
    pub alloc: bool,
    pub trap: bool,
    pub diverge: bool,
    /// It calls a function or task value that it takes.
    pub callbacks: bool,
    /// It dispatches through `dyn`.
    pub dynamic: bool,
    /// Why the traps of its IR are not traps of the program's logic.
    pub exempt_trap: Option<&'static str>,
}

const fn facts(
    effect: Option<Effect>,
    alloc: bool,
    trap: bool,
    diverge: bool,
    callbacks: bool,
    dynamic: bool,
    exempt_trap: Option<&'static str>,
) -> BuiltinFacts {
    BuiltinFacts {
        effect,
        alloc,
        trap,
        diverge,
        callbacks,
        dynamic,
        exempt_trap,
    }
}

/// The classification of every built-in function; a new one does not compile until it is here.
pub(crate) fn builtin_facts(builtin: Builtin) -> BuiltinFacts {
    use Builtin::*;
    match builtin {
        // B1
        Sqrt
        | Floor
        | Ceil
        | Abs
        | MathSqrt
        | MathFloor
        | MathCeil
        | MathTrunc
        | MathRound
        | MathRoundEven
        | MathAbs
        | MathMin
        | MathMax
        | MathClamp
        | MathFma
        | MathCopysign
        | MathIsNan
        | MathIsInfinite
        | MathIsFinite
        | MathPi
        | MathE
        | MathSin
        | MathCos
        | MathTan
        | MathAsin
        | MathAcos
        | MathAtan
        | MathAtan2
        | MathExp
        | MathExp2
        | MathLog
        | MathLog2
        | MathLog10
        | MathPow
        | MathCbrt
        | MathHypot
        | MathSinh
        | MathCosh
        | MathTanh
        | MathAsinh
        | MathAcosh
        | MathAtanh
        | MathExpm1
        | MathLog1p
        | MathLogaddexp
        | MathLogaddexp2
        | MathSinc
        | MathDegrees
        | MathRadians
        | MathFmod
        | MathFloorDiv
        | MathFloorMod
        | MathIeeeRemainder
        | MathModf
        | MathFrexp
        | MathLdexp
        | MathNextafter
        | MathSign
        | MathSignbit
        | ToFloat
        | ToInt
        // F17: a prefetch out of range does nothing, so neither hint traps.
        | ArrayPrefetchRead
        | ArrayPrefetchWrite
        | StringIsWellFormed
        | UnicodeTableLength
        | Default
        | Hash
        | HashMix
        | VecEmpty
        | SimdSplat
        | SimdOfLanes2
        | SimdOfLanes4
        | SimdOfLanes8
        | SimdOfLanes16
        | SimdOfLanes32
        | SimdSum
        | SimdEq
        | SimdNe
        | SimdLt
        | SimdLe
        | SimdGt
        | SimdGe
        | SimdSelect
        | SimdAll
        | SimdAny
        | SimdToBitmask
        | SimdSaturatingAdd
        | SimdSaturatingSub
        | SimdMin
        | SimdMax
        | SimdReduceMin
        | SimdReduceMax
        | SimdSwizzle
        | SimdAlignr
        | SimdSwizzleLanes16
        | VecLength
        | VecCapacity
        | VecIsEmpty
        | VecPop
        | VecPopMut
        | VecClearMut
        | VecOfArray
        | VecToArray
        | VecView
        | VecAsSlice
        | VecPushUnchecked
        // PR71 D4: `Vec.__push_within` checks `len < cap` as an internal invariant (matching
        // `Vec.push_mut`'s `trap: false`) and never allocates.
        | VecPushWithinStd
        | VecAtUnchecked
        | VecSetUnchecked
        | VecPopUnchecked
        | VecSliceWithLen
        | VecMutSliceWithLen
        | ArrayTryAsFixed
        | ArrayTryAsFixedMut
        | ArraySubFixed
        | ArraySubFixedMut
        | ArrayTryAtMut
        // C17: BumpArena reset/drop require exclusive or owned access; shared-reference getters are stateful below.
        | BumpArenaDrop
        | BumpArenaReset
        | TensorIOMmapSlice
        | CharToU16
        | CharOfU16
        | Utf8CharToU32
        | Utf8CharOfU32
        | Utf8StringToBytes
        | Utf8StringFromBytes
        | Utf8StringAsBytes
        | Utf8StringIsValid
        | Utf8StringValidateDetail
        | Utf8StringBorrowValidBytes
        | Utf8StringFromValidBytes
        | StringCompare
        | StringFindFrom
        | StringRfind
        | Utf8StringCompare
        | IntMin
        | IntMax
        | IntAbs
        | IntUnsignedAbs
        | IntAbsDiff
        | IntCountOnes
        | IntLeadingZeros
        | IntTrailingZeros
        | IntRotateLeft
        | IntRotateRight
        | IntSwapBytes
        | IntReverseBits
        | IntIsPowerOfTwo
        | IntCheckedAdd
        | IntCheckedSub
        | IntCheckedMul
        | IntCheckedDiv
        | IntCheckedRem
        | IntCheckedNeg
        | IntSaturatingAdd
        | IntSaturatingSub
        | IntSaturatingMul
        | IntWrappingAdd
        | IntWrappingSub
        | IntWrappingMul
        | IntWrappingNeg
        | IntCheckedPow
        | IntWideningMul
        | IntGcd
        | IntLcm
        | IntCheckedGcd
        | IntCheckedLcm
        | IntSelect
        // D25: a search reads only inside the bytes and returns `None` where nothing matches.
        | BytesFindByte
        | BytesFindByteFrom
        | BytesFindByte2
        | BytesFindByte3
        | BytesRfindByte
        | BytesFindSlice
        | BytesRfindSlice
        | OwnedDrop
        | OwnedFunction
        | Not
        | BoolLikely
        | BoolUnlikely
        | Ignore
        | FixedFromRaw
        | FixedToRaw
        | FixedScale
        | FixedDivExact
        | FixedMulExact
        | FixedRescaleExact
        | FixedRescaleRoundEven
        | FixedRescaleTrunc
        | FixedMulTrunc
        | FixedCheckedAdd
        | FixedCheckedSub
        | FixedCheckedMul
        | FixedCheckedDiv
        | FixedCheckedNeg
        | FixedSaturatingAdd
        | FixedSaturatingSub
        | FixedSaturatingMul
        | FixedWrappingAdd
        | FixedWrappingSub
        | FixedAbs
        | FixedMin
        | FixedMax
        | FixedFloor
        | FixedCeil
        | FixedTrunc
        | FixedRound
        | FixedRoundEven
        | RationalCheckedMake
        | RationalNum
        | RationalDen
        | RationalToPair
        | RationalCheckedReciprocal
        | RationalAbs
        | RationalFloor
        | RationalCeil
        | RationalTrunc
        | RationalRound
        | RationalRoundEven
        | RationalCheckedAdd
        | RationalCheckedSub
        | RationalCheckedMul
        | RationalCheckedDiv
        // D31: stack-only f64 shortest-representation formatter; returns -1 when slice is short.
        | ByteWriterFormatF64
        // D21: hardware-accelerated / portable CRC-32, CRC-32C, and Adler-32 updates: pure, no-alloc, no-trap.
        | ChecksumCrc32Update
        | ChecksumCrc32cUpdate
        | ChecksumAdler32Update => facts(None, false, false, false, false, false, None),
        #[cfg(test)]
        TestAdd | TestUnsigned | TestWiden => facts(None, false, false, false, false, false, None),
        // B2: the index is checked before the bounds guard, which never fails.
        VecClear | VecGet => facts(None, false, false, false, false, false, Some("dead_guard")),
        // B3
        FixedArrayInit | ListFoldRef | SeqNext | OwnedCall => {
            facts(None, false, false, false, true, false, None)
        }
        // B4
        Assert
        | ContractRequires
        | ContractEnsures
        | Unreachable
        | UnicodeTableEntry
        | ArraySet
        | ArraySwap
        | ArrayWrite
        | ArrayBlit
        | ArrayFill
        | ArrayCopyWithin
        | ArraySwapIn
        | ArraySplitAtMut
        | ArrayAtMut
        | ListTail
        | SimdExtract
        | SimdReplace
        | SimdLoad
        | SimdStore
        | VecSet
        | VecSwap
        | VecAt
        | VecAtMut
        | VecTruncate
        | VecTruncateMut
        | VecRemoveAt
        | Utf8CharOfU32Unchecked
        | Utf8StringDecodeAt
        | IntClamp
        | IntWrappingPow
        | IntDivFloor
        | IntRemFloor
        // D18: the position is checked against the length of the bytes.
        | BytesLoadU16Le
        | BytesLoadU16Be
        | BytesLoadU32Le
        | BytesLoadU32Be
        | BytesLoadU64Le
        | BytesLoadU64Be
        | BytesStoreU16Le
        | BytesStoreU16Be
        | BytesStoreU32Le
        | BytesStoreU32Be
        | BytesStoreU64Le
        | BytesStoreU64Be
        | BytesCopyWithinRepeat
        // D20: the position and digit count are checked once against the slice length.
        | BytesWriteI64Ascii
        | BytesWriteU64Ascii
        | BytesWriteU64HexAscii
        // D31: precision outside 0..=4096 traps; formatting itself allocates nothing.
        | ByteWriterFormatF64Fixed
        | FixedDivTrunc
        | FixedClamp
        | FixedScalarDiv
        | RationalMake
        | RationalReciprocal
        | RationalPowi
        | RationalApproximate
        | RationalScalarOp => facts(None, false, true, false, false, false, None),
        // B5
        ArrayUpdate => facts(None, false, true, false, true, false, None),
        // B6. `String.to_u16` and `String.of_u16` widen or narrow the units into a
        // new buffer when the program's strings are compact; the rule does not depend on the form.
        CloneString | CloneUtf8String | StringFromUtf8 | Utf8StringFromString
        | Utf8StringFromSlice | Utf8StringFromSliceLossy | StringFromUtf8Lossy
        | StringTryFromUtf8Slice | StringTryFromUtf8Owned | StringToWellFormed | ToString | Display
        | Parse | DisplayQuoted
        | ListCons | ArrayConcat | ArrayAppend | ArrayToList | ListReverse | ListToArray
        | VecPush | VecPushMut | VecPushMutStd | VecGrowOneMut | VecClone | StringToCodeUnits
        | StringFromCodeUnits | TensorCodecToBytes
        // C16: a word push grows the vector as `Vec.push_mut` does and checks nothing else.
        | BytesPushU16Le | BytesPushU16Be | BytesPushU32Le | BytesPushU32Be | BytesPushU64Le
        | BytesPushU64Be => {
            facts(None, true, false, false, false, false, None)
        }
        // C17 / GB90: negative capacity traps; allocation happens on the slow path or upfront.
        BumpArenaNew | VecWithCapacity | VecReserve | VecReserveMut => {
            facts(None, true, true, false, false, false, None)
        }
        // C17: shared-reference BumpArena operations mutate or observe interior cursor/capacity state.
        BumpArenaAllocatedBytes | BumpArenaCapacity => {
            facts(Some(Effect::Rc), false, false, false, false, false, None)
        }
        BumpArenaCopySlice | BumpArenaAlloc => {
            facts(Some(Effect::Rc), true, false, false, false, false, None)
        }
        BumpArenaAllocBytes | BumpArenaFillSlice => {
            facts(Some(Effect::Rc), true, true, false, false, false, None)
        }
        BumpArenaInitSlice => facts(Some(Effect::Rc), true, true, false, true, false, None),
        // GB89: `WasmHeapFits` traps on negative lengths, byte-size overflow, and WASM heap-limit
        // violations, and does not allocate.
        WasmHeapFits => facts(None, false, true, false, false, false, None),
        // GD14: compiler-only fallible allocation, null test, and deferred failure trap.
        VecTryCapacity => facts(None, true, false, false, false, false, None),
        VecCapMissing => facts(None, false, false, false, false, false, None),
        VecCapFailed => facts(None, true, true, false, false, false, None),
        // NC11: the range of the bytes is checked, and the std module checks it first.
        TensorCodecOfBytes => facts(None, true, true, false, false, false, None),
        // D19: the range of the bytes is checked, and the std module checks it first.
        Utf8StringFromValidSlice => facts(None, true, true, false, false, false, None),
        // B7
        ArraySortBy | ArraySortWith | ListMap | ListMapRef => {
            facts(None, true, false, false, true, false, None)
        }
        // B8
        DynOf => facts(None, true, false, false, false, true, None),
        // B9
        IOWrite => facts(Some(Effect::Io), false, false, false, false, false, None),
        // B13
        IOReadLine => facts(
            Some(Effect::Io),
            true,
            false,
            true,
            false,
            false,
            Some("host_status"),
        ),
        // B14
        BenchNow | GenSeed => facts(Some(Effect::Os), false, false, false, false, false, None),
        // B15
        // TZ06: a sleep may hold the G's lock, so no sleep traps (TZ05's guard is gone).
        OsClock | OsSleep | OsClose | OsUnmap => facts(
            Some(Effect::Os),
            false,
            false,
            false,
            false,
            false,
            Some("host_status"),
        ),
        // B16
        OsArgs | OsVersion | OsExecutablePath | OsRandom => facts(
            Some(Effect::Os),
            true,
            false,
            false,
            false,
            false,
            Some("host_status"),
        ),
        // E27: direct buffer read/write on a handle allocates nothing and may block on pipes/FIFOs.
        OsReadInto | OsWriteSlice => facts(
            Some(Effect::Os),
            false,
            false,
            true,
            false,
            false,
            Some("host_status"),
        ),
        // B17: `Os.__write` and `Os.__open` copy the path into a buffer of the C heap, and opening
        // a FIFO waits for its other end (review of #63).
        OsRead | OsHandle | OsSpawn | OsWrite | OsOpen | OsMap => facts(
            Some(Effect::Os),
            true,
            false,
            true,
            false,
            false,
            Some("host_status"),
        ),
        // B18 / E22
        NetClose | NetClassify | NetOption => facts(
            Some(Effect::Net),
            false,
            false,
            false,
            false,
            false,
            Some("host_status"),
        ),
        // B19 / E22 / E25 / E23 / E26
        NetWrite
        | NetReadInto
        | NetReadIntoCtx
        | NetWriteCtx
        | NetWriteVectored
        | NetWriteVectoredCtx
        | NetOpenUnix
        | NetOpenUnixCtx
        | NetAcceptUnix
        | NetAcceptUnixCtx
        | NetSendFile => facts(
            Some(Effect::Net),
            false,
            false,
            true,
            false,
            false,
            Some("host_status"),
        ),
        // B21 / E25
        NetResolve | NetOpen | NetAccept | NetRead | NetOpenCtx | NetAcceptCtx | NetReadCtx => {
            facts(
                Some(Effect::Net),
                true,
                false,
                true,
                false,
                false,
                Some("host_status"),
            )
        }
        // B23 / F22
        ParallelInit
        | ParallelInitWith
        | ParallelInitWithWorker
        | ParallelMap
        | ParallelMapRef
        | ParallelReduce => {
            facts(Some(Effect::Task), true, false, false, true, false, None)
        }
        // TZ11: the children may wait for each other, and a deadlock among them traps at the call.
        RoutineScope => facts(Some(Effect::Task), true, true, true, true, false, None),
        // B24 / NC15
        ParallelForEachChunk | ParallelForEachChunkWith => {
            facts(Some(Effect::Task), true, true, false, true, false, None)
        }
        // TZ02: `Routine.go` spawns a tzroutine that calls the owned function it takes.
        RoutineGo => facts(Some(Effect::Task), true, false, false, true, false, None),
        // TZ06: a yield inside `Mutex.with_lock` is allowed (the lock is the G's).
        RoutineYield => facts(Some(Effect::Task), false, false, false, false, false, None),
        RoutineCount | RoutineMaxProcs | RoutineCpuCount => {
            facts(Some(Effect::Task), false, false, false, false, false, None)
        }
        // TZ08: the function runs on the calling thread, which is all that changes.
        RoutineWithLockedThread => {
            facts(Some(Effect::Task), false, false, false, true, false, None)
        }
        // M09: `MainThread.post` and `after` box the owned function for the main queue, which
        // calls it later; `is_current` only asks the OS which thread this is.
        MainThreadPost | MainThreadAfter => {
            facts(Some(Effect::Task), true, false, false, true, false, None)
        }
        MainThreadIsCurrent => facts(Some(Effect::Task), false, false, false, false, false, None),
        // W22: `FnPtr.of`, W20: `ZString.literal`, and M06: `ZUtf8String.literal` produce static addresses without side effects or allocation.
        FnPtrOf | ZStringLiteral | ZUtf8StringLiteral => {
            facts(None, false, false, false, false, false, None)
        }
        // M01: `ObjC.retain` and `ObjC.downcast` call the Objective-C runtime; a downcast to a
        // `@weak` class that is missing traps. The casts, `ObjC.sel` and `ObjC.literal` (M02)
        // emit no call.
        ObjcRetain => facts(
            Some(Effect::Extern),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        ObjcDowncast => facts(Some(Effect::Extern), false, true, false, false, false, None),
        ObjcUpcast | ObjcUpcastOwned | ObjcSel | ObjcLiteral => {
            facts(None, false, false, false, false, false, None)
        }
        // M10: the pool is two calls of the Objective-C runtime around the function, which runs
        // on the calling thread.
        ObjcWithAutoreleasePool => {
            facts(Some(Effect::Extern), false, false, false, true, false, None)
        }
        // M05: the readers of a caught exception send messages and copy the text into a new
        // string.
        ObjcExceptionName | ObjcExceptionReason => {
            facts(Some(Effect::Extern), true, false, false, false, false, None)
        }
        // M23: a weak reference is a heap box that libobjc registers; making one allocates it.
        // M04: `ObjC.block` and `ObjC.dup_block` call `_Block_copy` on the heap (`extern` + `alloc`).
        ObjcWeak | ObjcCopyWeak | ObjcBlock | ObjcCopyBlock => {
            facts(Some(Effect::Extern), true, true, false, false, false, None)
        }
        ObjcCallBlock => facts(Some(Effect::Extern), false, true, false, false, false, None),
        ObjcLoadWeak | ObjcSetState => facts(
            Some(Effect::Extern),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        // W25: COM reference counting (`AddRef`), `QueryInterface` (`Com.cast`) and `CoCreateInstance`
        // (`Com.create`) invoke external vtable slots or `ole32`; `Com.cast` and `Com.create` also
        // validate 8-byte alignment on returned pointers (`trap`). `Com.iid` produces a static IID.
        ComClone => facts(
            Some(Effect::Extern),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        ComCast | ComCreate => facts(Some(Effect::Extern), false, true, false, false, false, None),
        ComObject => facts(Some(Effect::Extern), true, true, false, false, false, None),
        ComIid | ComAnchorError => facts(None, false, false, false, false, false, None),
        // W23: `Anchor` stores and borrows values in the runtime's anchor table.
        AnchorCreate | AnchorCreateShared => {
            facts(Some(Effect::Atomic), true, true, false, false, false, None)
        }
        AnchorDetach | AnchorReleaseShared => facts(
            Some(Effect::Atomic),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        AnchorRead | AnchorReadShared | AnchorUpdate => {
            facts(Some(Effect::Atomic), false, false, false, true, false, None)
        }
        AnchorRelease => facts(
            Some(Effect::Atomic),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        // TZ05: the timers read the clock; a period of 0 or less traps; a timer's channel is allocated.
        TimeSleep => facts(Some(Effect::Os), false, false, false, false, false, None),
        TimeNanosecond | TimeMicrosecond | TimeMillisecond | TimeSecond | TimeMinute | TimeHour => {
            facts(None, false, false, false, false, false, None)
        }
        TimeAfter | TimerCreate => facts(Some(Effect::Os), true, false, false, false, false, None),
        TimeTick | TickerCreate => facts(Some(Effect::Os), true, true, false, false, false, None),
        TimerReset => facts(Some(Effect::Os), false, false, false, false, false, None),
        TickerReset => facts(Some(Effect::Os), false, true, false, false, false, None),
        // `Time.after_func` spawns a tzroutine that calls the owned function it takes.
        TimeAfterFunc => facts(Some(Effect::Task), true, false, false, true, false, None),
        // A new handle of the timer's channel, which its drop releases (no allocation).
        TimerChannel | TickerChannel => facts(
            Some(Effect::Atomic),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        TimerStop | TickerStop => facts(
            Some(Effect::Atomic),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        // The drop of an after_func's `Timer` drops the function that has not run.
        TimerFree | TickerFree => {
            facts(Some(Effect::Atomic), false, false, false, true, false, None)
        }
        // TZ06: the handles and cells of the sync types are allocated; a wait may last for ever
        // and traps at a deadlock; a lock taken again, a negative counter and a weight out of range
        // trap.
        WaitGroupCreate | OnceCreate | OnceValueCreate | RwMutexCreate | CondCreate => {
            facts(Some(Effect::Atomic), true, false, false, false, false, None)
        }
        // Another handle of the same block: one more in its count, no allocation.
        WaitGroupShare | OnceShare | CondShare | SemaphoreShare => facts(
            Some(Effect::Atomic),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        SemaphoreCreate => facts(Some(Effect::Atomic), true, true, false, false, false, None),
        WaitGroupWait | OnceBegin | SemaphoreAcquire => {
            facts(Some(Effect::Atomic), false, true, true, false, false, None)
        }
        WaitGroupAdd | SemaphoreTryAcquire | SemaphoreRelease => {
            facts(Some(Effect::Atomic), false, true, false, false, false, None)
        }
        OnceEnd | OnceDone | CondSignal | CondBroadcast | WaitGroupDrop | OnceDrop | CondDrop
        | SemaphoreDrop | OnceValueIntoInner | RwMutexIntoInner => facts(
            Some(Effect::Atomic),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        // A swap of two values in place.
        SyncMapReplace => facts(None, false, false, false, false, false, None),
        // Like `Routine.go`, after the count.
        WaitGroupGo => facts(Some(Effect::Task), true, true, false, true, false, None),
        OnceValueGet | RwMutexWithRead | RwMutexWithWrite | CondWaitWith => {
            facts(Some(Effect::Atomic), false, true, true, true, false, None)
        }
        // TZ07: a context and its done channel are allocated; a deadline reads the clock.
        ContextBackground | ContextWithCancel => {
            facts(Some(Effect::Atomic), true, false, false, false, false, None)
        }
        // Another handle of the context or of its done channel: one more in a count.
        ContextShare | ContextDone => facts(
            Some(Effect::Atomic),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        ContextWithTimeout | ContextWithDeadline => {
            facts(Some(Effect::Os), true, false, false, false, false, None)
        }
        // A cancel walks the tree with a stack (and lists of deadlines and functions) that it
        // allocates.
        ContextCancel => facts(Some(Effect::Atomic), true, false, false, false, false, None),
        ContextErr | ContextDeadline | ContextRelease | ContextStopAfter => facts(
            Some(Effect::Atomic),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        // Like `Time.after_func`, and its drop drops the function that has not run.
        ContextAfterFunc => facts(Some(Effect::Task), true, false, false, true, false, None),
        ContextFreeAfter => facts(Some(Effect::Atomic), false, false, false, true, false, None),
        // B25
        AtomicLoad
        | AtomicStore
        | AtomicSwap
        | AtomicCompareExchange
        | AtomicFetchAdd
        | AtomicFetchSub
        | AtomicFetchAnd
        | AtomicFetchOr
        | AtomicFetchXor
        | AtomicIntoInner
        | MutexIntoInner
        | DataChannelCloneSender
        | DataChannelCloseSender
        | DataChannelCloseReceiver
        | ChannelTrySend
        | ChannelTryRecv
        | ChannelLength
        | ChannelCapacity
        | ChannelRelease
        | SendOnlyTrySend
        | SendOnlyLength
        | SendOnlyCapacity
        | SendOnlyRelease
        | ReceiveOnlyTryRecv
        | ReceiveOnlyLength
        | ReceiveOnlyCapacity
        | ReceiveOnlyRelease => facts(
            Some(Effect::Atomic),
            false,
            false,
            false,
            false,
            false,
            None,
        ),
        // B26
        ArenaNextId => facts(
            Some(Effect::Atomic),
            false,
            false,
            false,
            false,
            false,
            Some("runtime_internal"),
        ),
        // B27
        DataChannelSend | DataChannelRecv | ChannelSend | ChannelRecv | SendOnlySend
        | ReceiveOnlyRecv => facts(Some(Effect::Atomic), false, true, true, false, false, None),
        // A second close traps; nothing waits.
        ChannelClose | SendOnlyClose => {
            facts(Some(Effect::Atomic), false, true, false, false, false, None)
        }
        // A new handle that its drop releases: one more in the channel's count, no allocation.
        ChannelShare | ChannelSendOnly | ChannelReceiveOnly | SendOnlyShare | ReceiveOnlyShare => {
            facts(
                Some(Effect::Atomic),
                false,
                false,
                false,
                false,
                false,
                None,
            )
        }
        // B28
        MutexWith => facts(Some(Effect::Atomic), false, true, true, true, false, None),
        // B29
        AtomicCreate | MutexCreate => {
            facts(Some(Effect::Atomic), true, false, false, false, false, None)
        }
        // B30
        DataChannelBounded | ChannelMake => {
            facts(Some(Effect::Atomic), true, true, false, false, false, None)
        }
        // B31
        RcGet | RcStrongCount | RcWeakCount | RcTryUnwrap | RcPtrEq | ArcGet | ArcStrongCount
        | ArcWeakCount | ArcTryUnwrap | ArcPtrEq => {
            facts(Some(Effect::Rc), false, false, false, false, false, None)
        }
        // B32
        RcShare | RcDowngrade | RcUpgrade | ArcShare | ArcDowngrade | ArcUpgrade => facts(
            Some(Effect::Rc),
            false,
            false,
            false,
            false,
            false,
            Some("refcount_overflow"),
        ),
        // B33
        RcNew | ArcNew => facts(Some(Effect::Rc), true, false, false, false, false, None),
        RcNewCyclic | ArcNewCyclic => {
            facts(Some(Effect::Rc), true, false, false, true, false, None)
        }
        // B34
        BenchConsume | AllocCounter => {
            facts(Some(Effect::Debug), false, false, false, false, false, None)
        }
        // B35
        DebugPrintString => facts(Some(Effect::Debug), true, false, false, false, false, None),
        // B36
        GpuOpen | GpuFeatures | GpuSelect | GpuSelectOp | GpuRunReduce | GpuLast => {
            facts(Some(Effect::Gpu), false, false, false, false, false, None)
        }
        // B37
        GpuRun | GpuRunMap2 | GpuRunMatmul => {
            facts(Some(Effect::Gpu), true, false, false, false, false, None)
        }
        // M12 Phase 2: the runtime allocates (the surface, the swapchain, the commands of a present) on
        // the C heap, as the OS operations do; a lost device and a broken contract trap. The release
        // does neither.
        GpuSurface | GpuResize | GpuPresent => {
            facts(Some(Effect::Gpu), true, true, false, false, false, None)
        }
        GpuSurfaceRelease => facts(Some(Effect::Gpu), false, false, false, false, false, None),
        // B10: the closure's traps stay inside the domain, so the call itself never traps (D-53).
        DomainRun => facts(Some(Effect::Task), true, false, false, true, false, None),
        // PR71 Phase 4: `Seq.__state` allocates one state box for the sequence; `Seq.next` invokes `step`.
        | SeqState
        | DomainMessage => facts(None, true, false, false, false, false, None),
        // B38: the growing `Vec` operations, which check their index or length (C16: the range that
        // `extend_from_within` copies; D31: `ByteWriter` vec formatters).
        VecSetCapacity
        | VecSetCapacityMut
        | VecInsert
        | VecInsertAt
        | VecSplitOff
        | VecAppend
        | VecIntoArray
        | VecSplice
        | StringSplitSingle
        | StringReplaceSingle
        | VecExtendSlice
        | VecInsertSlice
        | VecExtendFromWithin
        | BytesExtendRepeatWithin
        | ByteWriterWriteVecI64
        | ByteWriterWriteVecU64
        | ByteWriterWriteVecHex
        | ByteWriterWriteVecF64
        | ByteWriterWriteVecF64Fixed => {
            facts(None, true, true, false, false, false, None)
        }
    }
}

/// Whether some function of the module carries an effect attribute.
pub fn needed(module: &CheckedModule) -> bool {
    module
        .functions
        .iter()
        .any(|function| !function.origin.asserts.is_empty())
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub functions: usize,
    pub nodes: usize,
}

impl Limits {
    /// The limits of every summary of a compilation.
    pub(crate) const DEFAULT: Limits = Limits {
        functions: 65_536,
        nodes: 16_777_216,
    };
}

impl Default for Limits {
    fn default() -> Self {
        Limits::DEFAULT
    }
}

pub fn summarize(module: &CheckedModule, options: Options) -> Result<FunctionEffects, Diagnostic> {
    summarize_with(module, options, Limits::default())
}

/// The parameters whose calls a summary records, one bit each; a call of a later parameter is a
/// call of a value that the analysis cannot follow.
const PARAMETER_BITS: usize = 64;

/// What an argument of a call gives a parameter that the callee calls (Phase 6).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Arg {
    /// One of these functions, whose bodies are edges of the caller.
    Known(Vec<usize>),
    /// The caller's own parameter.
    Param(usize),
    /// A value that the analysis cannot follow.
    Unknown,
}

/// A direct call of a user function, with what each parameter receives (captures first).
#[derive(Clone, Debug)]
struct CallSite {
    callee: usize,
    span: Span,
    arguments: Vec<Arg>,
}

/// What the scan of one body found.
#[derive(Default)]
struct Local {
    bits: Bits,
    first: [Option<(Span, Why)>; BITS],
    /// `(callee, span, carry)`: `carry` lacks `CARRY_PINNED` only for callbacks that a pinning
    /// boundary (`Routine.with_locked_thread`, `FnPtr.of`, a callback `extern`, `MainThread.post`)
    /// runs on a pinned OS thread (W19), and `CARRY_MAIN_THREAD` for those of them that run on the
    /// main thread or check that they do (M09).
    edges: Vec<(usize, Span, u8)>,
    calls: Vec<CallSite>,
    /// Calls of the function's own parameters: the bit set and the first call of each.
    param_calls: u64,
    /// The references to attributed functions, with what uses them (resolved after the scan).
    references: Vec<(usize, Span, Consumer)>,
    /// Earliest owned parameter span whose type hides values that may carry a user `Drop` (GC35).
    drops_param: Option<Span>,
    /// The uses of each immutable local.
    alias_uses: BTreeMap<usize, Vec<Consumer>>,
    sites: Vec<Site>,
    nodes: usize,
    /// The frame bytes of the literal trees that stay in the frame so far (A7).
    frame: usize,
}

/// Whether a function has a `string` parameter, which a host call may copy for the host.
fn takes_string(function: &CheckedFunction) -> bool {
    function.parameters.iter().any(|parameter| {
        let mut ty = &parameter.ty;
        while let Type::Reference(inner, _) = ty {
            ty = inner;
        }
        *ty == Type::String
    })
}

/// The arguments that every call of a value used as `consumer` supplies: through the uses of
/// the immutable local it is bound to (`usize::MAX` when nothing calls it or passes it on).
/// `known` keeps the answer of each local, which an alias that uses its source twice
/// (`let b = if c then a else a`) would otherwise compute once for each path (review 3 of #63).
fn supplied(
    consumer: Consumer,
    uses: &BTreeMap<usize, Vec<Consumer>>,
    known: &mut BTreeMap<usize, usize>,
    depth: usize,
) -> usize {
    let Some(local) = consumer.alias else {
        return consumer.supplied;
    };
    // Aliases of aliases deeper than this are not followed: the value counts as passed on.
    if depth > 64 {
        return consumer.supplied;
    }
    let rest = match known.get(&local) {
        Some(&rest) => rest,
        None => {
            let rest = uses.get(&local).map_or(usize::MAX, |found| {
                found
                    .iter()
                    .map(|&next| supplied(next, uses, known, depth + 1))
                    .min()
                    .unwrap_or(usize::MAX)
            });
            known.insert(local, rest);
            rest
        }
    };
    consumer.supplied.saturating_add(rest)
}

fn position(span: Span) -> (usize, usize, usize) {
    (span.source.unwrap_or(usize::MAX), span.start, span.end)
}

impl Local {
    fn source(&mut self, index: usize, span: Span, why: Why) {
        self.bits.insert(index);
        if self.first[index].is_none_or(|(first, _)| position(span) < position(first)) {
            self.first[index] = Some((span, why));
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Ctx {
    /// The value stays in place and is only read (A7).
    read: bool,
    /// Inside the steps and bindings of a `match` pattern.
    pattern: bool,
    /// An element of a literal tree whose root already counted the frame bytes.
    nested: bool,
    /// W19, M09: the function value is passed directly to a thread-pinning boundary, so its
    /// `pinned` effect (and at an entry its `main_thread` effect) does not propagate to the caller.
    pinning_arg: Boundary,
    /// What the enclosing expressions do with the value, when it is a function.
    consumer: Consumer,
}

/// How the enclosing expressions use a function value: the arguments that the calls of the value
/// supply (a value used otherwise is called later with none of them), and the immutable local it
/// is bound to, whose uses supply the rest. A reference to an attributed function that calls its
/// parameters must be called with them, or the functions passed to it go unchecked (review of #63).
#[derive(Clone, Copy, Default, Debug)]
struct Consumer {
    supplied: usize,
    alias: Option<usize>,
}

/// A reference to a function with an effect attribute, and the arguments that every call of it
/// supplies (`usize::MAX` for a value that is never called).
#[derive(Clone, Copy, Debug)]
struct Reference {
    function: usize,
    span: Span,
    supplied: usize,
}

enum Item<'a> {
    Node(&'a TypedExpr, Ctx),
    Enter(&'a TypedExpr),
    EnterElse(&'a TypedExpr),
    Leave,
}

/// What a scan shares between the functions of one `summarize`.
struct State<'a> {
    module: &'a CheckedModule,
    options: Options,
    copy_sites: Vec<Vec<&'a CopySite>>,
    drops: BTreeMap<Type, Vec<usize>>,
    hidden_drops: BTreeMap<Type, bool>,
    open: BTreeMap<Type, bool>,
    calls_itself: BTreeMap<Type, bool>,
    nodes: usize,
    limits: Limits,
}

impl State<'_> {
    /// Whether a value of `ty` can carry a function or task value (cached).
    fn is_open(&mut self, ty: &Type) -> bool {
        if let Some(&open) = self.open.get(ty) {
            return open;
        }
        let open = open_type(ty, &self.module.types());
        self.open.insert(ty.clone(), open);
        open
    }

    /// Whether a value of callable type `ty` can reach a call to its own type through an odd
    /// number of parameter positions (GC84, cached).
    fn calls_itself(&mut self, ty: &Type) -> bool {
        if let Some(&self_calling) = self.calls_itself.get(ty) {
            return self_calling;
        }
        let self_calling = calls_itself_type(ty, self.module);
        self.calls_itself.insert(ty.clone(), self_calling);
        self_calling
    }

    fn computes(&self, effect: Effect) -> bool {
        self.options.computed.contains(effect)
    }

    fn drop_functions(&mut self, ty: &Type) -> Vec<usize> {
        if self.module.user_drops.is_empty() {
            return Vec::new();
        }
        if let Some(found) = self.drops.get(ty) {
            return found.clone();
        }
        let types = self.module.types();
        let found = std::cell::RefCell::new(Vec::new());
        let mut pending = vec![ty.clone()];
        let mut seen = BTreeSet::new();
        while let Some(current) = pending.pop() {
            if !seen.insert(current.clone()) {
                continue;
            }
            let hidden = std::cell::RefCell::new(Vec::new());
            types.stored_all_closed(
                &current,
                |part| {
                    hidden
                        .borrow_mut()
                        .extend(hidden_handle_args(part, &types).iter().cloned());
                    if part.has_user_drop(&types) {
                        if let Some(&id) = self.module.user_drops.get(part) {
                            found.borrow_mut().push(id);
                        } else {
                            // A Drop type without a specialized `Drop.drop` still runs user code.
                            found.borrow_mut().push(usize::MAX);
                        }
                    }
                    true
                },
                |part| {
                    matches!(
                        part,
                        Type::Shared(
                            _,
                            crate::check::SharedKind::RcWeak | crate::check::SharedKind::ArcWeak
                        )
                    )
                },
            );
            pending.extend(hidden.into_inner());
        }
        let mut found = found.into_inner();
        found.sort_unstable();
        found.dedup();
        self.drops.insert(ty.clone(), found.clone());
        found
    }

    fn has_hidden_drop(&mut self, ty: &Type) -> bool {
        if self.module.user_drops.is_empty() {
            return false;
        }
        if let Some(&hidden) = self.hidden_drops.get(ty) {
            return hidden;
        }
        let hidden = has_opaque_drop_part(ty, &self.module.types());
        self.hidden_drops.insert(ty.clone(), hidden);
        hidden
    }
}

fn limit_error(limits: Limits, span: Span) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::EffectSummaryLimit,
        format!(
            "the effect analysis reads more than {} functions or {} expression nodes; split the program into packages",
            limits.functions, limits.nodes
        ),
        span,
    )
}

fn builtin_why(builtin: Builtin) -> Why {
    Why {
        code: "builtin",
        builtin: Some(builtin),
    }
}

fn why(code: &'static str) -> Why {
    Why {
        code,
        builtin: None,
    }
}

/// Follows a value that may carry functions back to the functions it may hold: named functions,
/// closures, partial applications, literals and immutable locals bound to them, or a parameter of
/// the scanned function.
fn argument<'a>(
    module: &CheckedModule,
    value: &'a TypedExpr,
    aliases: &BTreeMap<usize, &'a TypedExpr>,
    parameters: &BTreeMap<usize, usize>,
    open: &mut dyn FnMut(&Type) -> bool,
) -> Arg {
    let mut pending = vec![value];
    let mut functions = Vec::new();
    let mut param = None;
    let mut seen = BTreeSet::new();
    let mut steps = 0;
    while let Some(value) = pending.pop() {
        steps += 1;
        if steps > 256 {
            return Arg::Unknown;
        }
        if !open(&value.ty) {
            continue;
        }
        match &value.kind {
            TypedExprKind::Function(FunctionRef::User(id)) => functions.push(*id),
            TypedExprKind::Closure(id, captures) => {
                functions.push(*id);
                pending.extend(captures);
            }
            TypedExprKind::Call(callee, arguments)
                if let Some(idx) = crate::check::pure_rules::identity_parameter_index(
                    module,
                    callee,
                    arguments.len(),
                ) =>
            {
                pending.push(&arguments[idx]);
                for (j, argument) in arguments.iter().enumerate() {
                    if j != idx && open(&argument.ty) {
                        pending.push(argument);
                    }
                }
            }
            TypedExprKind::Call(callee, arguments)
                if matches!(
                    callee.kind,
                    TypedExprKind::Function(FunctionRef::User(_)) | TypedExprKind::Closure(..)
                ) && matches!(&callee.ty, Type::Function(parameters, _) if arguments.len() < parameters.len()) =>
            {
                pending.push(callee);
                pending.extend(arguments);
            }
            TypedExprKind::Local(id) => {
                if let Some(&index) = parameters.get(id) {
                    if param.replace(index).is_some_and(|other| other != index) {
                        return Arg::Unknown;
                    }
                } else if let Some(value) = aliases.get(id) {
                    // An alias reached twice (two branches, two elements) is followed once.
                    if seen.insert(*id) {
                        pending.push(value);
                    }
                } else {
                    return Arg::Unknown;
                }
            }
            TypedExprKind::Cast(inner)
            | TypedExprKind::Borrow(inner, false)
            | TypedExprKind::BorrowOperand(inner)
            | TypedExprKind::Dereference(inner) => pending.push(inner),
            TypedExprKind::Block { result, .. } => pending.push(result),
            TypedExprKind::If {
                then_branch,
                else_branch,
                ..
            } => {
                pending.push(then_branch);
                pending.push(else_branch);
            }
            TypedExprKind::Match(m) => pending.extend(m.arms.iter().map(|arm| &arm.body)),
            TypedExprKind::Array(values)
            | TypedExprKind::List(values)
            | TypedExprKind::Tuple(values) => pending.extend(values),
            TypedExprKind::Record(fields) => pending.extend(fields.iter().map(|(_, value)| value)),
            TypedExprKind::Construct {
                payload: Some(value),
                ..
            } => pending.push(value),
            TypedExprKind::Construct { payload: None, .. } => {}
            _ => return Arg::Unknown,
        }
    }
    match param {
        Some(index) if functions.is_empty() => Arg::Param(index),
        Some(_) => Arg::Unknown,
        None => {
            functions.sort_unstable();
            functions.dedup();
            Arg::Known(functions)
        }
    }
}

/// For std handles that keep values of their type argument in a runtime block or table rather than
/// a record field, returns those payload types so effect checking follows them (GC35 B).
fn hidden_handle_args<'a>(ty: &'a Type, types: &TypeContext<'_>) -> &'a [Type] {
    let Type::Record(id, args) = ty else {
        return &[];
    };
    let record = &types.records[*id];
    if record.origin == ModuleOrigin::Std
        && matches!(
            record.name.as_str(),
            "Channel.Channel"
                | "SendOnly.SendOnly"
                | "ReceiveOnly.ReceiveOnly"
                | "DataChannel.Sender"
                | "DataChannel.Receiver"
                | "Anchor.Shared"
        )
    {
        args
    } else {
        &[]
    }
}

fn is_opaque_drop_part(ty: &Type, types: &TypeContext<'_>) -> bool {
    matches!(ty, Type::Function(..) | Type::Dyn(_) | Type::Once(_))
        || ty.is_owned_function(types)
        || matches!(ty, Type::Record(id, _) if types.records[*id].origin == ModuleOrigin::Std
        && matches!(
            types.records[*id].name.as_str(),
            "Seq.Seq" | "Timer.Timer" | "Context.AfterFunc"
        ))
}

fn has_opaque_drop_part(ty: &Type, types: &TypeContext<'_>) -> bool {
    let mut pending = vec![ty.clone()];
    let mut seen = BTreeSet::new();
    while let Some(current) = pending.pop() {
        if !seen.insert(current.clone()) {
            continue;
        }
        let hidden = std::cell::RefCell::new(Vec::new());
        let hit = !types.stored_all_closed(
            &current,
            |part| {
                hidden
                    .borrow_mut()
                    .extend(hidden_handle_args(part, types).iter().cloned());
                !is_opaque_drop_part(part, types)
            },
            |part| {
                matches!(
                    part,
                    Type::Shared(
                        _,
                        crate::check::SharedKind::RcWeak | crate::check::SharedKind::ArcWeak
                    )
                )
            },
        );
        if hit {
            return true;
        }
        pending.extend(hidden.into_inner());
    }
    false
}

/// Whether dropping a value of `ty` can execute a user `Drop` implementation directly or through
/// an opaque value such as a closure, `dyn`, `Once`, `Owned.Function`, `Seq`, `Timer`,
/// `Context.AfterFunc`, or a runtime handle (`Channel`, `DataChannel`, `Anchor.Shared`) (GC35 D2).
pub(crate) fn has_hidden_or_user_drop(ty: &Type, types: &TypeContext<'_>) -> bool {
    let mut pending = vec![ty.clone()];
    let mut seen = BTreeSet::new();
    while let Some(current) = pending.pop() {
        if !seen.insert(current.clone()) {
            continue;
        }
        let hidden = std::cell::RefCell::new(Vec::new());
        let hit = !types.stored_all_closed(
            &current,
            |part| {
                hidden
                    .borrow_mut()
                    .extend(hidden_handle_args(part, types).iter().cloned());
                !part.has_user_drop(types) && !is_opaque_drop_part(part, types)
            },
            |part| {
                matches!(
                    part,
                    Type::Shared(
                        _,
                        crate::check::SharedKind::RcWeak | crate::check::SharedKind::ArcWeak
                    )
                )
            },
        );
        if hit {
            return true;
        }
        pending.extend(hidden.into_inner());
    }
    false
}

/// Whether a value of this type can carry a function or task value into the function.
fn open_type(ty: &Type, types: &TypeContext<'_>) -> bool {
    let mut pending = vec![ty.clone()];
    let mut seen = BTreeSet::new();
    while let Some(current) = pending.pop() {
        if !seen.insert(current.clone()) {
            continue;
        }
        let hidden = std::cell::RefCell::new(Vec::new());
        let hit = types.reaches_with_views(&current, |part| {
            hidden
                .borrow_mut()
                .extend(hidden_handle_args(part, types).iter().cloned());
            matches!(part, Type::Function(..) | Type::Dyn(_) | Type::Once(_))
                || part.is_owned_function(types)
                || matches!(part, Type::Record(id, _) if types.records[*id].origin == ModuleOrigin::Std
                    && types.records[*id].name == "Seq.Seq")
        });
        if hit {
            return true;
        }
        pending.extend(hidden.into_inner());
    }
    false
}

/// Collects the canonical callable types reachable directly from `root` without stepping inside
/// function parameters or results (GC84).
fn collect_callables(root: &Type, module: &CheckedModule, out: &mut Vec<Type>) {
    let types = module.types();
    let mut seen = BTreeSet::new();
    let mut pending = vec![root.clone()];
    while let Some(current) = pending.pop() {
        if !seen.insert(current.clone()) {
            continue;
        }
        if let Some(callable) = crate::llvm::concurrency::canonical_callable_type(&current, module)
        {
            out.push(callable);
            continue;
        }
        match &current {
            Type::Reference(inner, _)
            | Type::Array(inner)
            | Type::List(inner)
            | Type::Vec(inner)
            | Type::FixedArray(inner, _)
            | Type::ArrayView(inner)
            | Type::Shared(inner, _) => pending.push(inner.as_ref().clone()),
            Type::Tuple(elements) => pending.extend(elements.iter().cloned()),
            Type::Record(id, arguments) if arguments.is_empty() => {
                pending.extend(module.records[*id].fields.iter().map(|(_, ty)| ty.clone()));
            }
            Type::Record(id, arguments) => {
                pending.extend(types.record_fields(*id, arguments));
            }
            Type::Union(id, arguments) if arguments.is_empty() => {
                pending.extend(
                    module.unions[*id]
                        .cases
                        .iter()
                        .filter_map(|(_, ty)| ty.clone()),
                );
            }
            Type::Union(id, arguments) => {
                pending.extend(types.union_payloads(*id, arguments).into_iter().flatten());
            }
            _ => {}
        }
    }
}

/// Whether calling a value of type `ty` can return to a call of the same canonical callable type
/// after traversing an odd number of parameter positions (GC84 / D-75).
fn calls_itself_type(ty: &Type, module: &CheckedModule) -> bool {
    let Some(root) = crate::llvm::concurrency::canonical_callable_type(ty, module) else {
        return false;
    };
    let mut seen: BTreeSet<(Type, bool)> = BTreeSet::new();
    let mut pending: Vec<(Type, bool)> = vec![(root.clone(), false)];
    seen.insert((root.clone(), false));
    let mut nested = Vec::new();
    while let Some((current, odd)) = pending.pop() {
        let (parameters, result) = match &current {
            Type::Function(parameters, result) => (parameters.as_slice(), result.as_ref()),
            Type::Once(result) => (&[][..], result.as_ref()),
            _ => continue,
        };
        for parameter in parameters {
            nested.clear();
            collect_callables(parameter, module, &mut nested);
            let next_odd = !odd;
            for next in nested.drain(..) {
                if next_odd && next == root {
                    return true;
                }
                if seen.insert((next.clone(), next_odd)) {
                    pending.push((next, next_odd));
                }
            }
        }
        nested.clear();
        collect_callables(result, module, &mut nested);
        for next in nested.drain(..) {
            if odd && next == root {
                return true;
            }
            if seen.insert((next.clone(), odd)) {
                pending.push((next, odd));
            }
        }
    }
    false
}

/// Whether `read_host_record` can emit a `TrapKind::NullHandle` guard when loading `ty` (`llvm_abi`).
fn host_record_read_can_trap(ty: &Type, types: &TypeContext<'_>) -> bool {
    match ty {
        Type::Record(id, _) => types.records[*id]
            .fields
            .iter()
            .any(|(_, field)| match field {
                Type::Handle(..) => true,
                Type::Record(..) => host_record_read_can_trap(field, types),
                Type::FixedArray(elem, _) => {
                    matches!(elem.as_ref(), Type::Handle(..))
                        || host_record_read_can_trap(elem, types)
                }
                _ => false,
            }),
        _ => false,
    }
}

fn inline_import_can_trap(
    import: &crate::check::HostImport,
    result_ty: &Type,
    types: &TypeContext<'_>,
) -> bool {
    let Some(data) = &import.data else {
        return true;
    };
    if !import.weak {
        return true;
    }
    match data.access {
        crate::syntax::DataAccess::Address => false,
        crate::syntax::DataAccess::Read => crate::abi::std_maybe_payload(result_ty, types)
            .is_some_and(|payload| host_record_read_can_trap(payload, types)),
    }
}

struct Scan<'s, 'a> {
    state: &'s mut State<'a>,
    function: &'a CheckedFunction,
    local: Local,
    aliases: BTreeMap<usize, &'a TypedExpr>,
    parameters: BTreeMap<usize, usize>,
    facts: Option<crate::ranges::RangeFacts>,
    staying: BTreeSet<usize>,
    /// The copies of function values (`CopyCost::Environment`) that no local of a function
    /// without captures explains yet.
    environment_copies: BTreeSet<(usize, usize, usize)>,
    flag_locals: BTreeSet<usize>,
    ignored_flag_calls: BTreeSet<*const TypedExpr>,
}

impl<'s, 'a> Scan<'s, 'a> {
    fn source(&mut self, effect: Effect, span: Span, code: &'static str) {
        self.source_why(effect, span, why(code));
    }

    fn source_why(&mut self, effect: Effect, span: Span, why: Why) {
        if !self.state.computes(effect) {
            return;
        }
        self.local.source(bit(effect), span, why);
        if self.state.options.sites {
            self.local.sites.push(Site {
                effect,
                span,
                why: why.code,
                exempt: false,
            });
        }
    }

    fn exempt(&mut self, effect: Effect, span: Span, code: &'static str) {
        if self.state.computes(effect) && self.state.options.sites {
            self.local.sites.push(Site {
                effect,
                span,
                why: code,
                exempt: true,
            });
        }
    }

    fn unknown(&mut self, index: usize, span: Span, code: &'static str) {
        self.local.source(index, span, why(code));
    }

    fn builtin(&mut self, builtin: Builtin, span: Span) {
        let facts = builtin_facts(builtin);
        let why = builtin_why(builtin);
        if let Some(effect) = facts.effect {
            self.source_why(effect, span, why);
        }
        if facts.dynamic {
            self.unknown(DYN, span, "dyn");
        }
        if facts.alloc {
            self.source_why(Effect::Alloc, span, why);
        }
        if facts.trap {
            self.source_why(Effect::Trap, span, why);
        } else if let Some(reason) = facts.exempt_trap {
            self.exempt(Effect::Trap, span, reason);
        }
        if facts.diverge {
            self.source(Effect::Diverge, span, "blocking");
        }
    }

    fn classify(&mut self, value: &'a TypedExpr) -> Arg {
        let state = &mut *self.state;
        argument(
            state.module,
            value,
            &self.aliases,
            &self.parameters,
            &mut |ty| state.is_open(ty),
        )
    }

    /// A call of a function value: of a parameter (Phase 6) or of a value the analysis cannot
    /// follow. The arguments that can carry functions may be called too.
    fn value_call(
        &mut self,
        callee: Option<&'a TypedExpr>,
        arguments: &[&'a TypedExpr],
        span: Span,
    ) {
        // A `pure` function value runs no effect that `pure_values` computes, whatever it is
        // given: it cannot call an argument that is not `pure` itself.
        if self.state.options.pure_values
            && callee.is_some_and(|callee| callee.ty.function_purity() == Some(true))
        {
            return;
        }
        // A call of a known function through an immutable alias, a partial application or a
        // branch is a call of that function too, so its callbacks are checked as at a direct
        // call. A value that the classification follows to functions but `targets` does not is
        // a call that cannot be followed.
        if let Some(callee) = callee {
            match self.targets(callee) {
                Some(targets) => {
                    for (target, bound) in targets {
                        let mut supplied = bound;
                        supplied.extend(arguments.iter().copied());
                        self.record_call(target, supplied, span);
                    }
                }
                None => {
                    if matches!(self.classify(callee), Arg::Known(functions) if !functions.is_empty())
                    {
                        self.unknown(VALUE_CALL, span, "value-call");
                    }
                    if self.state.calls_itself(&callee.ty) {
                        self.source(Effect::Diverge, span, "self-calling-value");
                    }
                }
            }
        } else if arguments.iter().any(|arg| self.state.calls_itself(&arg.ty)) {
            self.source(Effect::Diverge, span, "self-calling-value");
        }
        let mut values: Vec<&'a TypedExpr> = callee.into_iter().collect();
        values.extend(arguments.iter().copied());
        for value in values {
            if !self.state.is_open(&value.ty) {
                continue;
            }
            match self.classify(value) {
                Arg::Param(index) if index < PARAMETER_BITS => self.local.param_calls |= 1 << index,
                // A call of a parameter beyond the bit set is a call that cannot be followed.
                Arg::Param(_) | Arg::Unknown => self.unknown(VALUE_CALL, span, "value-call"),
                Arg::Known(_) => {}
            }
        }
    }

    /// The functions that a function value is one of, with the arguments that each already binds
    /// (captures, then the arguments of a partial application): followed through immutable
    /// locals, borrows, casts, blocks and the branches of `if` and `match`, as `argument` follows
    /// them. `None` for a value that cannot be followed to functions.
    fn targets(&self, value: &'a TypedExpr) -> Option<Vec<(usize, Vec<&'a TypedExpr>)>> {
        use TypedExprKind as K;
        let mut pending = vec![value];
        let mut found = Vec::new();
        let mut seen = BTreeSet::new();
        let mut steps = 0;
        while let Some(value) = pending.pop() {
            steps += 1;
            if steps > 256 {
                return None;
            }
            match &value.kind {
                K::Function(FunctionRef::User(id)) => found.push((*id, Vec::new())),
                K::Closure(id, captures) => found.push((*id, captures.iter().collect())),
                K::Call(inner, bound)
                    if let Some(idx) = crate::check::pure_rules::identity_parameter_index(
                        self.state.module,
                        inner,
                        bound.len(),
                    ) =>
                {
                    pending.push(&bound[idx]);
                }
                K::Call(inner, bound) if matches!(&inner.ty, Type::Function(parameters, _) if bound.len() < parameters.len()) => {
                    match &inner.kind {
                        K::Function(FunctionRef::User(id)) => {
                            found.push((*id, bound.iter().collect()))
                        }
                        K::Closure(id, captures) => {
                            found.push((*id, captures.iter().chain(bound.iter()).collect()))
                        }
                        _ => return None,
                    }
                }
                K::Local(id) if !self.parameters.contains_key(id) => {
                    let alias = self.aliases.get(id)?;
                    if seen.insert(*id) {
                        pending.push(alias);
                    }
                }
                K::Borrow(inner, false)
                | K::BorrowOperand(inner)
                | K::Dereference(inner)
                | K::Cast(inner) => pending.push(inner),
                K::Block { result, .. } => pending.push(result),
                K::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    pending.push(then_branch);
                    pending.push(else_branch);
                }
                K::Match(m) => pending.extend(m.arms.iter().map(|arm| &arm.body)),
                _ => return None,
            }
        }
        Some(found)
    }

    /// A host import that takes a callback is lowered at each call (`llvm_imports`), so the
    /// copies of its string arguments are made in the caller.
    fn host_call_here(&mut self, callee: usize, span: Span) {
        let function = &self.state.module.functions[callee];
        if let TypedExprKind::HostCall(import, _) = &function.body.kind {
            if import.reads_host_memory() {
                let types = self.state.module.types();
                if inline_import_can_trap(import, &function.body.ty, &types) {
                    self.source(
                        Effect::Trap,
                        span,
                        if import.data.is_some() {
                            "data-symbol"
                        } else {
                            "extern-view-address"
                        },
                    );
                }
            } else if import.explicit
                && self
                    .state
                    .module
                    .weak_symbols
                    .contains(&import.native_symbol)
            {
                self.source(Effect::Trap, span, "weak-symbol");
            }
            if import.callbacks || (import.lowers_inline() && !import.reads_host_memory()) {
                if takes_string(function) || import.com_out == Some(crate::com::ComOutKind::ZString)
                {
                    self.source(Effect::Alloc, span, "string-marshalling");
                }
                if import
                    .counts
                    .iter()
                    .any(|(_, len)| len.max_length().is_some())
                {
                    self.source(Effect::Trap, span, "count-bounds");
                } else {
                    self.exempt(Effect::Trap, span, "host-call");
                }
            }
        }
    }

    /// M01/M04/M23/W25: a value of type `ty` that owns an Objective-C object, weak reference,
    /// Block, or COM interface is released when dropped (`objc_release`, `objc_destroyWeak`,
    /// `_Block_release`, or COM vtable slot 2 `Release`), which calls external code: a source of
    /// `extern`, not of `user_drop`.
    fn objc_release(&mut self, ty: &Type, span: Span) {
        let types = self.state.module.types();
        if !types.stored_all(ty, |part| {
            !part.is_objc_object()
                && !part.is_com_interface()
                && !part.is_objc_block(&types)
                && part.objc_weak_target(&types).is_none()
        }) {
            self.source(Effect::Extern, span, "foreign-release");
        }
    }

    /// The `Drop` implementations that dropping a value of type `ty` runs: a source of
    /// `user_drop` and an edge to each.
    fn user_drop(&mut self, ty: &Type, span: Span) {
        let drops = self.state.drop_functions(ty);
        if drops.is_empty() {
            return;
        }
        self.source(Effect::UserDrop, span, "user-drop");
        for id in drops {
            if id == usize::MAX {
                self.unknown(UNRESOLVED, span, "user-drop");
            } else {
                self.local.edges.push((id, span, CARRY_ALL));
            }
        }
    }

    fn hidden_drop(&mut self, ty: &Type, span: Span) {
        if !self.state.module.user_drops.is_empty() && self.state.has_hidden_drop(ty) {
            self.unknown(HIDDEN_DROP, span, "hidden-drop");
        }
    }

    fn call_site(
        &mut self,
        callee: usize,
        captures: &'a [TypedExpr],
        arguments: &[&'a TypedExpr],
        span: Span,
    ) {
        let supplied: Vec<&'a TypedExpr> =
            captures.iter().chain(arguments.iter().copied()).collect();
        self.record_call(callee, supplied, span);
    }

    /// Records a call of `callee` with all the values it receives (captures first).
    fn record_call(&mut self, callee: usize, supplied: Vec<&'a TypedExpr>, span: Span) {
        let target = &self.state.module.functions[callee];
        // PR27: inline-lowered higher-order builtins emit their guard traps directly in the caller
        // at this call site, so record the direct trap site on the caller as well.
        if let Some(instance) = crate::llvm::call_specialization::builtin_wrapper(target)
            && crate::llvm::call_specialization::is_inline_higher_order_builtin(instance.builtin)
            && supplied.len() == target.parameters.len()
            && builtin_facts(instance.builtin).trap
        {
            self.source_why(Effect::Trap, span, builtin_why(instance.builtin));
        }
        let open: Vec<bool> = target
            .parameters
            .iter()
            .map(|parameter| parameter.ty.clone())
            .collect::<Vec<_>>()
            .iter()
            .map(|ty| self.state.is_open(ty))
            .collect();
        if !open.contains(&true) {
            return;
        }
        let arguments = supplied
            .iter()
            .enumerate()
            .map(|(index, value)| {
                if open.get(index).copied().unwrap_or(false) {
                    self.classify(value)
                } else {
                    Arg::Known(Vec::new())
                }
            })
            .collect();
        self.local.calls.push(CallSite {
            callee,
            span,
            arguments,
        });
    }

    fn scan(&mut self) -> Result<(), Diagnostic> {
        let function = self.function;
        let user_drops = !self.state.module.user_drops.is_empty();
        let objc = self.state.module.objc.has_objects()
            || self.state.module.com.has_interfaces()
            || self.state.module.records.iter().rev().any(|record| {
                record.origin == ModuleOrigin::Std
                    && matches!(record.name.as_str(), "ObjC.Weak" | "ObjC.Block")
            });
        // The compact form replaces the body of `String.slice` and `String.join` with a runtime
        // call that builds the result; the rule counts it in both forms.
        if crate::llvm::compact_replacement(function).is_some() {
            self.source(Effect::Alloc, function.body.span, "string-build");
        }
        if self.state.module.thread_bound && self.state.computes(Effect::Pinned) {
            let types = self.state.module.types();
            for parameter in &function.parameters {
                if parameter.ty.reaches_local_handle(&types) {
                    let span = if parameter.span == Span::default() {
                        function.body.span
                    } else {
                        parameter.span
                    };
                    self.source(Effect::Pinned, span, "local-handle");
                }
            }
            if function.signature.result.reaches_local_handle(&types) {
                let span = if function.span == Span::default() {
                    function.body.span
                } else {
                    function.span
                };
                self.source(Effect::Pinned, span, "local-handle");
            }
        }
        // M09: a function whose types reach a handle of the main thread runs there.
        if self.state.module.main_bound && self.state.computes(Effect::MainThread) {
            // A message to a `main` class is sent on the main thread, also a class method whose
            // types name no object.
            if let TypedExprKind::HostCall(import, _) = &function.body.kind
                && import.objc.as_ref().is_some_and(|send| send.main_thread)
            {
                self.source(Effect::MainThread, function.body.span, "main-class-send");
            }
            let types = self.state.module.types();
            for parameter in &function.parameters {
                if parameter.ty.reaches_main_handle(&types) {
                    let span = if parameter.span == Span::default() {
                        function.body.span
                    } else {
                        parameter.span
                    };
                    self.source(Effect::MainThread, span, "main-handle");
                }
            }
            if function.signature.result.reaches_main_handle(&types) {
                let span = if function.span == Span::default() {
                    function.body.span
                } else {
                    function.span
                };
                self.source(Effect::MainThread, span, "main-handle");
            }
        }
        if user_drops || objc {
            // The function drops the owned parameters that its body does not move on, so their
            // destructors run here even when no expression names them (review of #63). A
            // parameter read by default is a reference, and the environment of an owned function
            // outlives each call.
            let borrowed = if function.owned_captures {
                function.capture_count
            } else {
                0
            };
            for parameter in &function.parameters[borrowed..] {
                let span = if parameter.span == Span::default() {
                    function.body.span
                } else {
                    parameter.span
                };
                if user_drops {
                    self.user_drop(&parameter.ty, span);
                    if self.state.has_hidden_drop(&parameter.ty)
                        && self
                            .local
                            .drops_param
                            .is_none_or(|first| position(span) < position(first))
                    {
                        self.local.drops_param = Some(span);
                    }
                }
                // M01: an owned Objective-C object is released here unless the body moves it
                // on. A wrapper of `ObjC.upcast_owned` only hands its argument on.
                if objc && wrapper_builtin(function) != Some(Builtin::ObjcUpcastOwned) {
                    self.objc_release(&parameter.ty, span);
                }
            }
        }
        self.scan_root(&function.body)
    }

    fn scan_root(&mut self, root: &'a TypedExpr) -> Result<(), Diagnostic> {
        let module = self.state.module;
        let types = module.types();
        let user_drops = !module.user_drops.is_empty();
        let objc = module.objc.has_objects()
            || module.com.has_interfaces()
            || module.records.iter().rev().any(|record| {
                record.origin == ModuleOrigin::Std
                    && matches!(record.name.as_str(), "ObjC.Weak" | "ObjC.Block")
            });
        let track_pinned = module.thread_bound && self.state.computes(Effect::Pinned);
        let track_main = module.main_bound && self.state.computes(Effect::MainThread);
        let mut entered = Vec::new();
        let mut stack = vec![Item::Node(root, Ctx::default())];
        while let Some(item) = stack.pop() {
            let (expression, ctx) = match item {
                Item::Enter(condition) => {
                    if let Some(facts) = &mut self.facts {
                        entered.push(facts.enter_condition(module, condition));
                    }
                    continue;
                }
                Item::EnterElse(condition) => {
                    if let Some(facts) = &mut self.facts {
                        entered.push(facts.enter_else_condition(module, condition));
                    }
                    continue;
                }
                Item::Leave => {
                    if let (Some(facts), Some(entered)) = (&mut self.facts, entered.pop()) {
                        facts.leave_condition(entered);
                    }
                    continue;
                }
                Item::Node(expression, ctx) => (expression, ctx),
            };
            self.local.nodes += 1;
            self.state.nodes += 1;
            if self.state.nodes > self.state.limits.nodes {
                return Err(limit_error(self.state.limits, expression.span));
            }
            if track_pinned && expression.ty.reaches_local_handle(&types) {
                self.source(Effect::Pinned, expression.span, "local-handle");
            }
            if track_main && expression.ty.reaches_main_handle(&types) {
                self.source(Effect::MainThread, expression.span, "main-handle");
            }
            if user_drops
                && !matches!(expression.kind, TypedExprKind::Return(_))
                && !expression.is_place()
            {
                self.user_drop(&expression.ty, expression.span);
            }
            // M01: the result of a call is a value that this function owns; an Objective-C
            // object in it is released when it is dropped. `ObjC.upcast_owned` makes no value:
            // its result is its argument.
            if objc
                && matches!(
                    expression.kind,
                    TypedExprKind::Call(..) | TypedExprKind::HostCall(..)
                )
                && !matches!(
                    &expression.kind,
                    TypedExprKind::Call(callee, _)
                        if matches!(
                            &callee.kind,
                            TypedExprKind::Function(FunctionRef::User(id))
                                if wrapper_builtin(&module.functions[*id])
                                    == Some(Builtin::ObjcUpcastOwned)
                        )
                )
            {
                self.objc_release(&expression.ty, expression.span);
            }
            let pushed = self.node(expression, ctx, &types, &mut stack);
            if !pushed {
                // A dereference or a cast of a function value is the same function.
                let forward = matches!(
                    expression.kind,
                    TypedExprKind::Dereference(_) | TypedExprKind::Cast(_)
                );
                let consumer = if forward {
                    ctx.consumer
                } else {
                    Consumer::default()
                };
                let child = Ctx {
                    read: false,
                    pattern: ctx.pattern,
                    nested: false,
                    pinning_arg: if forward {
                        ctx.pinning_arg
                    } else {
                        Boundary::None
                    },
                    consumer,
                };
                for value in expression.children().into_iter().rev() {
                    stack.push(Item::Node(value, child));
                }
            }
        }
        Ok(())
    }

    /// The literal rule (A6, A7): a non-empty literal stays in the frame only when it is read in
    /// place and its tree fits the frame; otherwise it is copied to the heap.
    fn literal(&mut self, expression: &'a TypedExpr, ctx: Ctx, moved: &'static str) {
        if !self.state.computes(Effect::Alloc) {
            return;
        }
        if !ctx.read {
            self.source(Effect::Alloc, expression.span, moved);
            return;
        }
        if ctx.nested {
            return;
        }
        let bytes = crate::llvm::frame_bytes(expression, self.state.module);
        self.local.frame = self.local.frame.saturating_add(bytes);
        if bytes > MAX_VALUE_BYTES || self.local.frame > MAX_FRAME_BYTES {
            self.source(Effect::Alloc, expression.span, "literal-too-large");
        }
    }

    /// Counts the frame bytes of a record or tuple that stays in place (A7).
    fn aggregate(&mut self, expression: &'a TypedExpr, ctx: Ctx) {
        if ctx.read && !ctx.nested && self.state.computes(Effect::Alloc) {
            let bytes = crate::llvm::frame_bytes(expression, self.state.module);
            self.local.frame = self.local.frame.saturating_add(bytes);
            if bytes > MAX_VALUE_BYTES || self.local.frame > MAX_FRAME_BYTES {
                self.source(Effect::Alloc, expression.span, "literal-too-large");
            }
        }
    }

    /// Classifies one node (appendix A of A20) and pushes the children whose context it decides.
    /// Returns whether it pushed the children.
    fn node(
        &mut self,
        expression: &'a TypedExpr,
        ctx: Ctx,
        types: &TypeContext<'_>,
        stack: &mut Vec<Item<'a>>,
    ) -> bool {
        use TypedExprKind as K;
        let span = expression.span;
        let read = |inherit: bool| Ctx {
            read: inherit,
            pattern: ctx.pattern,
            nested: false,
            pinning_arg: Boundary::None,
            consumer: Consumer::default(),
        };
        let element = Ctx {
            read: ctx.read,
            pattern: false,
            nested: ctx.read,
            pinning_arg: Boundary::None,
            consumer: Consumer::default(),
        };
        match &expression.kind {
            K::GenericFunction(id, _) if self.state.options.templates => {
                self.local.edges.push((*id, span, CARRY_ALL));
                false
            }
            K::Lambda { .. } if self.state.options.templates => false,
            K::Error
            | K::GenericFunction(..)
            | K::Method(..)
            | K::TypeFunction { .. }
            | K::GenericInteger(..)
            | K::GenericFloat(_)
            | K::Lambda { .. }
            | K::CaseConstructor { .. } => {
                self.unknown(UNRESOLVED, span, "unresolved");
                true
            }
            K::Local(local) => {
                if self.aliases.contains_key(local) {
                    self.local
                        .alias_uses
                        .entry(*local)
                        .or_default()
                        .push(ctx.consumer);
                }
                // Copying a function value without captures copies no environment.
                if !self.environment_copies.is_empty()
                    && matches!(
                        self.aliases.get(local).map(|value| &value.kind),
                        Some(K::Closure(_, captures)) if captures.is_empty()
                    )
                    || matches!(
                        self.aliases.get(local).map(|value| &value.kind),
                        Some(K::Function(FunctionRef::User(_)))
                    )
                {
                    self.environment_copies.remove(&position(span));
                }
                false
            }
            K::Int(_)
            | K::Float(_)
            | K::Rational(_)
            | K::Bool(_)
            | K::ConstParam(_)
            | K::Unit
            | K::Break
            | K::Continue
            | K::Static(_)
            | K::RaisedException => false,
            K::String(literal) => {
                let empty = match literal {
                    StringLiteral::Utf16(units) => units.is_empty(),
                    StringLiteral::Utf8(text) => text.is_empty(),
                };
                if !empty {
                    self.literal(expression, ctx, "string-literal-moved");
                }
                false
            }
            K::ByteString(bytes) => {
                if !bytes.is_empty() {
                    self.literal(expression, ctx, "byte-string-literal-moved");
                }
                false
            }
            K::Function(FunctionRef::User(id)) => {
                self.local.edges.push((*id, span, ctx.pinning_arg.carry()));
                if !self.state.module.functions[*id].origin.asserts.is_empty() {
                    self.local.references.push((*id, span, ctx.consumer));
                }
                false
            }
            K::Function(FunctionRef::Builtin(instance)) => {
                self.builtin(instance.builtin, span);
                if matches!(
                    instance.builtin,
                    Builtin::VecClearMut
                        | Builtin::VecTruncateMut
                        | Builtin::VecSetUnchecked
                        | Builtin::ArrayWrite
                        | Builtin::AnchorRead
                        | Builtin::AnchorReadShared
                ) && let Some(element) = instance.types.first()
                {
                    if !self.state.module.user_drops.is_empty() {
                        self.user_drop(element, span);
                        self.hidden_drop(element, span);
                    }
                    self.objc_release(element, span);
                }
                if instance.builtin == Builtin::AnchorReleaseShared
                    && !self.state.module.user_drops.is_empty()
                {
                    self.source(Effect::UserDrop, span, "user-drop");
                    let mut ids: Vec<usize> =
                        self.state.module.user_drops.values().copied().collect();
                    ids.sort_unstable();
                    ids.dedup();
                    for id in ids {
                        self.local.edges.push((id, span, CARRY_ALL));
                    }
                }
                if matches!(
                    instance.builtin,
                    Builtin::AnchorRead | Builtin::AnchorReadShared | Builtin::AnchorUpdate
                ) && instance
                    .types
                    .first()
                    .is_some_and(|element| self.state.is_open(element))
                {
                    self.unknown(UNRESOLVED, span, "anchor-callback");
                }
                if matches!(instance.builtin, Builtin::VecAtUnchecked | Builtin::VecGet)
                    && let Some(element) = instance.types.first()
                    && element.needs_drop(&self.state.module.types())
                {
                    self.source(Effect::Alloc, span, "vec-clone-element");
                    if self.function.origin.module == ModuleOrigin::User
                        && crate::copies::cost(self.state.module, element)
                            == crate::copies::CopyCost::Length
                    {
                        self.source(Effect::Copy, span, "vec-clone-element");
                    }
                }
                if builtin_facts(instance.builtin).callbacks && !ctx.read {
                    self.unknown(VALUE_CALL, span, "value-call");
                }
                false
            }
            K::Unary(..) => false,
            K::Binary(operator, left, right) => {
                let integer = matches!(expression.ty, Type::Integer(..));
                match operator {
                    BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::Multiply
                    | BinaryOp::Divide
                    | BinaryOp::Remainder
                        if expression.ty.is_rational() =>
                    {
                        self.source(Effect::Trap, span, "rational-arithmetic");
                    }
                    BinaryOp::Add if left.ty.is_string() => {
                        self.source(Effect::Alloc, span, "string-concat");
                    }
                    BinaryOp::Divide | BinaryOp::Remainder
                        if integer || expression.ty.is_fixed_point() =>
                    {
                        let literal_exempt = match (&right.kind, &right.ty) {
                            (K::Int(value), Type::Integer(bits, signed)) => {
                                *value != 0
                                    && (!*signed
                                        || *value != (u128::MAX >> (128 - u32::from(*bits))))
                            }
                            (K::Int(value), Type::FixedPoint(bits, _)) => {
                                *value != 0
                                    && (*operator == BinaryOp::Divide
                                        || *value != (u128::MAX >> (128 - u32::from(*bits))))
                            }
                            _ => false,
                        };
                        if literal_exempt {
                            self.exempt(Effect::Trap, span, "literal-divisor");
                        } else if self.facts.as_mut().is_some_and(|f| {
                            let (nz, no_ovf) =
                                f.division_safe(self.state.module, left, right, &expression.ty);
                            nz && (no_ovf
                                || matches!(
                                    (operator, &expression.ty),
                                    (BinaryOp::Divide, Type::FixedPoint(..))
                                        | (_, Type::Integer(_, false))
                                ))
                        }) {
                            self.exempt(Effect::Trap, span, "proven-divisor");
                        } else {
                            self.source(Effect::Trap, span, "integer-division");
                        }
                    }
                    BinaryOp::Power if integer => {
                        let exempt = match (&right.kind, &expression.ty) {
                            (_, Type::Integer(_, false)) => true,
                            (K::Int(value), Type::Integer(bits, true)) => {
                                *value < (1u128 << (bits - 1))
                            }
                            _ => false,
                        };
                        if exempt {
                            self.exempt(Effect::Trap, span, "unsigned-or-literal-exponent");
                        } else {
                            self.source(Effect::Trap, span, "negative-exponent");
                        }
                    }
                    _ => {}
                }
                if *operator == BinaryOp::Pipe {
                    if crate::kg::sites::called_builtin(self.state.module, right)
                        == Some(Builtin::ArcNewCyclic)
                        && self.state.is_open(&expression.ty)
                    {
                        self.source(Effect::Diverge, span, "self-calling-value");
                    }
                    if crate::ranges::vec_capacity_call(self.state.module, right, 1)
                        == Some(Builtin::VecWithCapacity)
                        && self
                            .facts
                            .as_ref()
                            .is_some_and(|facts| facts.capacity_non_negative(left))
                    {
                        self.source_why(Effect::Alloc, span, builtin_why(Builtin::VecWithCapacity));
                        self.exempt(Effect::Trap, span, "non-negative-length");
                        stack.push(Item::Node(left, read(false)));
                        return true;
                    }
                    match &right.kind {
                        K::Function(FunctionRef::User(id)) | K::Closure(id, _) => {
                            let captures: &'a [TypedExpr] = match &right.kind {
                                K::Closure(_, captures) => captures,
                                _ => &[],
                            };
                            self.host_call_here(*id, span);
                            self.call_site(*id, captures, &[left.as_ref()], span);
                        }
                        K::Call(callee, arguments)
                            if matches!(
                                callee.kind,
                                K::Function(FunctionRef::User(_)) | K::Closure(..)
                            ) =>
                        {
                            let (K::Function(FunctionRef::User(id)) | K::Closure(id, _)) =
                                &callee.kind
                            else {
                                unreachable!()
                            };
                            let captures: &'a [TypedExpr] = match &callee.kind {
                                K::Closure(_, captures) => captures,
                                _ => &[],
                            };
                            let supplied: Vec<&'a TypedExpr> = arguments
                                .iter()
                                .chain(std::iter::once(left.as_ref()))
                                .collect();
                            self.host_call_here(*id, span);
                            self.call_site(*id, captures, &supplied, span);
                        }
                        _ => self.value_call(Some(right), &[left.as_ref()], span),
                    }
                    let left_pinned = if pinning_argument_mask(self.state.module, right, 1) == 1 {
                        boundary_of(self.state.module, right)
                    } else if posted_pipe(self.state.module, right) {
                        Boundary::Entry
                    } else {
                        Boundary::None
                    };
                    stack.push(Item::Node(
                        right,
                        Ctx {
                            consumer: Consumer {
                                supplied: 1,
                                alias: None,
                            },
                            ..read(true)
                        },
                    ));
                    stack.push(Item::Node(
                        left,
                        Ctx {
                            pinning_arg: left_pinned,
                            ..read(false)
                        },
                    ));
                    return true;
                }
                if matches!(
                    operator,
                    BinaryOp::Equal
                        | BinaryOp::NotEqual
                        | BinaryOp::Less
                        | BinaryOp::LessEqual
                        | BinaryOp::Greater
                        | BinaryOp::GreaterEqual
                ) {
                    stack.push(Item::Node(right, read(true)));
                    stack.push(Item::Node(left, read(true)));
                    return true;
                }
                false
            }
            K::Call(callee, arguments) => {
                // GD25: keep the compiler-private `while let` continuation flag pure (without
                // suppressing alloc/trap/diverge or user atomics).
                if (self
                    .ignored_flag_calls
                    .contains(&(expression as *const TypedExpr))
                    || crate::check::pure_rules::is_while_let_flag_call(
                        self.state.module,
                        expression,
                        &self.flag_locals,
                    ))
                    && let Some(builtin) =
                        crate::check::pure_rules::resolved_builtin(self.state.module, callee)
                {
                    let facts = builtin_facts(builtin);
                    let why = builtin_why(builtin);
                    if facts.alloc {
                        self.source_why(Effect::Alloc, span, why);
                    }
                    if facts.trap {
                        self.source_why(Effect::Trap, span, why);
                    } else if let Some(reason) = facts.exempt_trap {
                        self.exempt(Effect::Trap, span, reason);
                    }
                    if facts.diverge {
                        self.source(Effect::Diverge, span, "blocking");
                    }
                    for value in arguments.iter().rev() {
                        stack.push(Item::Node(value, read(false)));
                    }
                    return true;
                }
                // A call borrows the environment of the function value that it calls.
                if !self.environment_copies.is_empty() {
                    let mut target = callee.as_ref();
                    while let K::Dereference(inner)
                    | K::BorrowOperand(inner)
                    | K::Borrow(inner, false) = &target.kind
                    {
                        target = inner;
                    }
                    if matches!(target.kind, K::Local(_)) {
                        self.environment_copies.remove(&position(target.span));
                        self.environment_copies.remove(&position(callee.span));
                    }
                }
                // F19: a `Simd.load`/`Simd.store` that the range facts prove in range cannot trap,
                // as the emitter writes it without its check; the call does nothing else. PR15: nor
                // can a `Bytes` word load or store.
                let module = self.state.module;
                if !module.user_drops.is_empty()
                    && let Some(builtin) = crate::kg::sites::called_builtin(module, callee)
                    && !matches!(
                        builtin,
                        Builtin::VecGet
                            | Builtin::VecClone
                            | Builtin::RcShare
                            | Builtin::ArcShare
                            | Builtin::VecAtUnchecked
                            | Builtin::AnchorRead
                            | Builtin::AnchorReadShared
                            | Builtin::AnchorUpdate
                    )
                    && arguments
                        .iter()
                        .any(|arg| matches!(arg.ty, Type::Reference(..)))
                {
                    self.hidden_drop(&expression.ty, span);
                }
                if crate::kg::sites::called_builtin(module, callee) == Some(Builtin::ArcNewCyclic)
                    && self.state.is_open(&expression.ty)
                {
                    self.source(Effect::Diverge, span, "self-calling-value");
                }
                // GB90: a `Vec.with_cap`, `Vec.reserve`, or `Vec.reserve_mut` call whose capacity
                // argument is proven non-negative cannot trap on a negative capacity; keep `alloc`
                // (and partial-application `alloc` when partially applied).
                if let Some(builtin) =
                    crate::ranges::vec_capacity_call(module, callee, arguments.len())
                    && self
                        .facts
                        .as_ref()
                        .is_some_and(|facts| facts.capacity_non_negative(&arguments[0]))
                {
                    self.source_why(Effect::Alloc, span, builtin_why(builtin));
                    if matches!(&callee.ty, Type::Function(parameters, _) if arguments.len() < parameters.len())
                    {
                        self.source(Effect::Alloc, span, "partial-application");
                    }
                    self.exempt(Effect::Trap, span, "non-negative-length");
                    for value in arguments.iter().rev() {
                        stack.push(Item::Node(value, read(false)));
                    }
                    return true;
                }
                // GB89: a `WasmHeapFits` check on a non-negative count bounded by a non-ZST
                // collection's length (plus a small literal) cannot trap on size overflow.
                if matches!(
                    &callee.kind,
                    K::Function(FunctionRef::Builtin(instance))
                        if instance.builtin == Builtin::WasmHeapFits
                ) && arguments.len() == 1
                {
                    let checked_elem = match &callee.kind {
                        K::Function(FunctionRef::Builtin(instance)) => instance.types.first(),
                        _ => None,
                    };
                    if is_safe_heap_fits_count(
                        module,
                        &arguments[0],
                        checked_elem,
                        self.state.options.wasm_limited_heap,
                        self.state.options.wasm32,
                        &|id| self.aliases.get(&id).copied(),
                        0,
                    ) {
                        stack.push(Item::Node(&arguments[0], read(false)));
                        return true;
                    }
                }
                let proven = if crate::ranges::simd_access(module, callee, arguments.len())
                    .is_some()
                {
                    Some((&arguments[1], "proven-simd-access"))
                } else if crate::ranges::bytes_access(module, callee, arguments.len()).is_some() {
                    Some((&arguments[0], "proven-bytes-access"))
                } else {
                    None
                };
                if let Some((offset, reason)) = proven
                    && self
                        .facts
                        .as_ref()
                        .is_some_and(|facts| facts.access_in_bounds(offset))
                {
                    self.exempt(Effect::Trap, span, reason);
                    for value in arguments.iter().rev() {
                        stack.push(Item::Node(value, read(false)));
                    }
                    return true;
                }
                let values: Vec<&'a TypedExpr> = arguments.iter().collect();
                if let K::Function(FunctionRef::User(id)) = &callee.kind {
                    self.host_call_here(*id, span);
                }
                match &callee.kind {
                    K::Function(FunctionRef::User(id)) => self.call_site(*id, &[], &values, span),
                    K::Closure(id, captures) => self.call_site(*id, captures, &values, span),
                    K::Function(FunctionRef::Builtin(instance)) => {
                        if builtin_facts(instance.builtin).callbacks {
                            self.value_call(None, &values, span);
                        }
                    }
                    _ => self.value_call(Some(callee), &values, span),
                }
                if matches!(&callee.ty, Type::Function(parameters, _) if arguments.len() < parameters.len())
                {
                    self.source(Effect::Alloc, span, "partial-application");
                }
                // M01, M02, W25: the string argument of `ObjC.sel`, `ObjC.literal` and `Com.create`
                // is a compile-time constant read at the call site, so no runtime string is built.
                if matches!(
                    &callee.kind,
                    K::Function(FunctionRef::Builtin(instance))
                        if matches!(instance.builtin, Builtin::ObjcSel | Builtin::ObjcLiteral)
                ) {
                    return true;
                }
                if matches!(
                    &callee.kind,
                    K::Function(FunctionRef::Builtin(instance))
                        if instance.builtin == Builtin::ComCreate
                ) {
                    if let Some(ctx_arg) = arguments.get(1) {
                        stack.push(Item::Node(ctx_arg, Ctx::default()));
                    }
                    return true;
                }
                let mut pinning_mask =
                    pinning_argument_mask(self.state.module, callee, arguments.len());
                // M09: `MainThread.post (Owned.function f)`: the function inside the owned
                // function is what the main thread runs.
                let mut boundary = boundary_of(self.state.module, callee);
                if ctx.pinning_arg != Boundary::None
                    && arguments.len() == 1
                    && owned_function_callee(self.state.module, callee)
                {
                    pinning_mask = 1;
                    boundary = ctx.pinning_arg;
                }
                let active_recognizer = match &callee.kind {
                    K::Function(FunctionRef::User(id)) | K::Closure(id, _) => self
                        .state
                        .module
                        .functions
                        .get(*id)
                        .is_some_and(|function| function.name.starts_with("$active.")),
                    _ => false,
                };
                for (index, value) in arguments.iter().enumerate().rev() {
                    let pattern = if active_recognizer {
                        index + 1 == arguments.len() && ctx.pattern
                    } else {
                        ctx.pattern
                    };
                    stack.push(Item::Node(
                        value,
                        Ctx {
                            pattern,
                            pinning_arg: if index < 64 && (pinning_mask & (1 << index)) != 0 {
                                boundary
                            } else {
                                Boundary::None
                            },
                            ..read(false)
                        },
                    ));
                }
                // The callee receives these arguments; a partial application is used as its
                // result is, with these arguments already supplied.
                let consumer = if matches!(&callee.ty, Type::Function(parameters, _) if arguments.len() < parameters.len())
                {
                    Consumer {
                        supplied: ctx.consumer.supplied.saturating_add(arguments.len()),
                        alias: ctx.consumer.alias,
                    }
                } else {
                    Consumer {
                        supplied: arguments.len(),
                        alias: None,
                    }
                };
                stack.push(Item::Node(
                    callee,
                    Ctx {
                        consumer,
                        ..read(true)
                    },
                ));
                true
            }
            K::HostCall(import, _) => {
                if import.reads_host_memory() {
                    let can_trap = inline_import_can_trap(import, &expression.ty, types);
                    // W24 / M06 / M17: an extern view or data symbol does not allocate, deep-copy,
                    // or diverge; a weak data symbol without non-nullable handle fields in a record
                    // payload also cannot trap.
                    let compiler_vouched = self.state.options.trusted.is_some_and(|bit| {
                        let mut guaranteed = crate::syntax::trusted_property_bit("no_alloc")
                            .unwrap_or(0)
                            | crate::syntax::trusted_property_bit("no_copy").unwrap_or(0)
                            | crate::syntax::trusted_property_bit("terminates").unwrap_or(0);
                        if !can_trap {
                            guaranteed |=
                                crate::syntax::trusted_property_bit("no_trap").unwrap_or(0);
                        }
                        bit & guaranteed != 0
                    });
                    if !compiler_vouched {
                        self.source(
                            Effect::Extern,
                            span,
                            if import.data.is_some() {
                                "data-symbol"
                            } else {
                                "extern-view"
                            },
                        );
                    }
                    if can_trap {
                        self.source(
                            Effect::Trap,
                            span,
                            if import.data.is_some() {
                                "data-symbol"
                            } else {
                                "extern-view-address"
                            },
                        );
                    }
                    return false;
                }
                if import.explicit
                    && self
                        .state
                        .module
                        .weak_symbols
                        .contains(&import.native_symbol)
                {
                    self.source(Effect::Trap, span, "weak-symbol");
                }
                // E15: a person vouched for this property of the extern function.
                let vouched = self.state.options.trusted.is_some_and(|bit| {
                    self.function
                        .origin
                        .trusted
                        .is_some_and(|bits| bits & bit != 0)
                });
                if !vouched {
                    self.source(Effect::Extern, span, "extern-call");
                }
                // The call itself may copy a string argument for the host (into UTF-16, when the
                // program's strings are compact): an allocation of the marshalling, which no
                // property of the C function covers.
                if takes_string(self.function)
                    || import.com_out == Some(crate::com::ComOutKind::ZString)
                {
                    self.source(Effect::Alloc, span, "string-marshalling");
                }
                if import
                    .counts
                    .iter()
                    .any(|(_, len)| len.max_length().is_some())
                {
                    self.source(Effect::Trap, span, "count-bounds");
                } else {
                    self.exempt(Effect::Trap, span, "host-call");
                }
                false
            }
            K::Closure(id, captures) => {
                self.local.edges.push((*id, span, ctx.pinning_arg.carry()));
                if !captures.is_empty() || matches!(expression.ty, Type::Once(_)) {
                    self.source(Effect::Alloc, span, "closure-environment");
                }
                if !captures.is_empty() {
                    self.call_site(*id, captures, &[], span);
                }
                false
            }
            K::RoutineGo(_) => {
                self.source(Effect::Task, span, "tzroutine");
                self.source(Effect::Alloc, span, "tzroutine");
                false
            }
            // The channel operations of a select (TZ04): those of Channel.send and Channel.recv,
            // and the cases of a select of more than 64 arms on the heap.
            K::SelectWait(wait) => {
                self.source(Effect::Atomic, span, "select");
                if wait.allocates() {
                    self.source(Effect::Alloc, span, "select");
                }
                // What `recv _` receives is dropped by the select: its type is in no expression.
                // Any received item whose type hides a user `Drop` may drop behind a reference.
                if !self.state.module.user_drops.is_empty() {
                    for arm in &wait.arms {
                        if arm.send.is_none() {
                            if arm.field.is_none() {
                                self.user_drop(&arm.item, span);
                            }
                            self.hidden_drop(&arm.item, span);
                        }
                    }
                }
                self.source_why(Effect::Trap, span, builtin_why(Builtin::ChannelSend));
                if wait.default.is_none() {
                    self.source(Effect::Diverge, span, "blocking");
                }
                false
            }
            K::Parallel(builtin, arguments) => {
                let facts = builtin_facts(*builtin);
                if let Some(effect) = facts.effect {
                    self.source(effect, span, "parallel");
                }
                self.source(Effect::Alloc, span, "parallel");
                if facts.trap {
                    self.source_why(Effect::Trap, span, builtin_why(*builtin));
                } else if matches!(
                    builtin,
                    Builtin::ParallelInit
                        | Builtin::ParallelInitWith
                        | Builtin::ParallelInitWithWorker
                ) && let Some(count) = arguments.first()
                {
                    let non_negative = matches!(count.kind, K::Length(_) | K::StringLength(_))
                        || matches!(count.kind, K::Int(value) if value < 1 << 63)
                        || self.facts.as_mut().is_some_and(|f| {
                            f.capacity_non_negative(count)
                                || f.non_negative_expr(self.state.module, count)
                        });
                    if non_negative {
                        self.exempt(Effect::Trap, span, "non-negative-length");
                    } else {
                        self.source(Effect::Trap, span, "allocation-size");
                    }
                }
                if facts.diverge {
                    self.source(Effect::Diverge, span, "blocking");
                }
                if facts.callbacks {
                    let values: Vec<&'a TypedExpr> = arguments.iter().collect();
                    self.value_call(None, &values, span);
                }
                false
            }
            K::StructuralCompare(..) | K::StructuralHash(_) => false,
            K::StructuralDisplay(_) => {
                self.source(Effect::Alloc, span, "string-build");
                false
            }
            K::Interpolated(_) => {
                self.source(Effect::Alloc, span, "string-build");
                false
            }
            K::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let branch = Ctx {
                    read: ctx.read,
                    pattern: ctx.pattern,
                    nested: ctx.nested,
                    pinning_arg: ctx.pinning_arg,
                    consumer: ctx.consumer,
                };
                stack.push(Item::Leave);
                stack.push(Item::Node(else_branch, branch));
                stack.push(Item::EnterElse(condition));
                stack.push(Item::Leave);
                stack.push(Item::Node(then_branch, branch));
                stack.push(Item::Enter(condition));
                stack.push(Item::Node(condition, read(false)));
                true
            }
            K::While { .. } => {
                self.source(Effect::Diverge, span, "while");
                false
            }
            K::ForRange(fr) => {
                if matches!(fr.step.kind, K::Int(value) if value != 0) {
                    self.exempt(Effect::Trap, span, "literal-step");
                } else {
                    self.source(Effect::Trap, span, "range-step");
                }
                false
            }
            K::ForEach(fe) => {
                stack.push(Item::Node(&fe.body, read(false)));
                stack.push(Item::Node(&fe.source, read(true)));
                true
            }
            K::Match(m) => {
                let (value, arms) = (&m.value, &m.arms);
                let pattern = Ctx {
                    read: false,
                    pattern: true,
                    nested: false,
                    pinning_arg: Boundary::None,
                    consumer: Consumer::default(),
                };
                let body = Ctx {
                    read: ctx.read,
                    pattern: ctx.pattern,
                    nested: ctx.nested,
                    pinning_arg: ctx.pinning_arg,
                    consumer: ctx.consumer,
                };
                for arm in arms.iter().rev() {
                    if arm.guard.is_some() {
                        stack.push(Item::Leave);
                    }
                    stack.push(Item::Node(&arm.body, body));
                    if let Some(guard) = &arm.guard {
                        stack.push(Item::Enter(guard));
                        stack.push(Item::Node(guard, read(false)));
                    }
                    for alternative in arm.alternatives.iter().rev() {
                        for (_, value) in alternative.bindings.iter().rev() {
                            stack.push(Item::Node(value, pattern));
                        }
                        for step in alternative.steps.iter().rev() {
                            stack.push(Item::Node(step.expression(), pattern));
                        }
                    }
                }
                stack.push(Item::Node(value, read(false)));
                true
            }
            K::Block { bindings, result } => {
                for (local, value) in bindings {
                    if !local.mutable {
                        self.aliases.insert(local.id, value);
                    }
                    crate::check::pure_rules::collect_while_let_flag_init_calls(
                        self.state.module,
                        local,
                        value,
                        &mut self.flag_locals,
                        &mut self.ignored_flag_calls,
                    );
                }
                stack.push(Item::Node(
                    result,
                    Ctx {
                        read: ctx.read,
                        pattern: ctx.pattern,
                        nested: ctx.nested,
                        pinning_arg: ctx.pinning_arg,
                        consumer: ctx.consumer,
                    },
                ));
                for (local, value) in bindings.iter().rev() {
                    let stays = !local.mutable && self.staying.contains(&local.id);
                    // The uses of an immutable local decide how its function value is called.
                    let consumer = Consumer {
                        supplied: 0,
                        alias: (!local.mutable).then_some(local.id),
                    };
                    stack.push(Item::Node(
                        value,
                        Ctx {
                            consumer,
                            ..read(stays)
                        },
                    ));
                }
                true
            }
            K::Record(fields) => {
                self.aggregate(expression, ctx);
                for (_, value) in fields.iter().rev() {
                    stack.push(Item::Node(value, element));
                }
                true
            }
            K::Tuple(values) => {
                self.aggregate(expression, ctx);
                for value in values.iter().rev() {
                    stack.push(Item::Node(value, element));
                }
                true
            }
            K::Array(values) => {
                if matches!(expression.ty, Type::Array(_)) && !values.is_empty() {
                    self.literal(expression, ctx, "array-literal-moved");
                } else {
                    self.aggregate(expression, ctx);
                }
                for value in values.iter().rev() {
                    stack.push(Item::Node(value, element));
                }
                true
            }
            K::List(values) => {
                if !values.is_empty() {
                    self.literal(expression, ctx, "list-literal-moved");
                }
                for value in values.iter().rev() {
                    stack.push(Item::Node(value, element));
                }
                true
            }
            K::RecordUpdate { .. } => false,
            K::ListTail(..) => {
                self.exempt(Effect::Trap, span, "pattern-projection");
                false
            }
            K::NewArray(length, initializer) | K::NewList(length, initializer) => {
                self.source(Effect::Alloc, span, "new-collection");
                // The initializer is called with each index, as the callback of `Array.init` is
                // (review 3 of #63).
                self.value_call(None, &[initializer.as_ref()], span);
                let non_negative = matches!(length.kind, K::Length(_) | K::StringLength(_))
                    || matches!(length.kind, K::Int(value) if value < 1 << 63)
                    || self
                        .facts
                        .as_mut()
                        .is_some_and(|f| f.non_negative_expr(self.state.module, length));
                if non_negative {
                    self.exempt(Effect::Trap, span, "non-negative-length");
                } else {
                    self.source(Effect::Trap, span, "allocation-size");
                }
                false
            }
            K::NewLiteral(_) => {
                self.source(Effect::Alloc, span, "new-literal");
                false
            }
            K::Field(..) => false,
            K::Index(array, index) => {
                let verdict = match &array.ty {
                    Type::FixedArray(_, length) => match (&**length, &index.kind) {
                        (Type::Length(count), K::Int(value)) if *value < u128::from(*count) => {
                            Some("fixed-literal-index")
                        }
                        _ => None,
                    },
                    _ if ctx.pattern => Some("pattern-projection"),
                    _ if self
                        .facts
                        .as_ref()
                        .is_some_and(|facts| facts.index_in_bounds(array, index)) =>
                    {
                        Some("proven-index")
                    }
                    _ => None,
                };
                match verdict {
                    Some(reason) => self.exempt(Effect::Trap, span, reason),
                    None => self.source(Effect::Trap, span, "index"),
                }
                stack.push(Item::Node(index, read(false)));
                stack.push(Item::Node(
                    array,
                    Ctx {
                        read: true,
                        pattern: ctx.pattern,
                        nested: false,
                        pinning_arg: Boundary::None,
                        consumer: Consumer::default(),
                    },
                ));
                true
            }
            K::Slice { value, start, end } => {
                // Without bounds, the slice is the exclusive view of a whole array that `ref mut
                // values` becomes where an exclusive slice is expected (C08): `0..length` is valid.
                if start.is_none() && end.is_none() {
                    self.exempt(Effect::Trap, span, "whole-view");
                } else if ctx.pattern {
                    self.exempt(Effect::Trap, span, "pattern-projection");
                } else if self
                    .facts
                    .as_ref()
                    .is_some_and(|facts| facts.slice_in_bounds(expression))
                {
                    // PR15: the emitter writes a proven slice without its check.
                    self.exempt(Effect::Trap, span, "proven-slice");
                } else {
                    self.source(Effect::Trap, span, "slice");
                }
                for bound in [end, start].into_iter().flatten() {
                    stack.push(Item::Node(bound, read(false)));
                }
                stack.push(Item::Node(value, read(true)));
                true
            }
            K::Length(value) | K::StringLength(value) => {
                stack.push(Item::Node(value, read(true)));
                true
            }
            // A shared borrow of a function value is the same function.
            K::BorrowOperand(value) => {
                stack.push(Item::Node(
                    value,
                    Ctx {
                        pinning_arg: ctx.pinning_arg,
                        consumer: ctx.consumer,
                        ..read(true)
                    },
                ));
                true
            }
            K::Borrow(value, mutable) => {
                let consumer = if *mutable {
                    Consumer::default()
                } else {
                    ctx.consumer
                };
                stack.push(Item::Node(
                    value,
                    Ctx {
                        pinning_arg: if *mutable {
                            Boundary::None
                        } else {
                            ctx.pinning_arg
                        },
                        consumer,
                        ..read(!*mutable)
                    },
                ));
                true
            }
            K::Assign(place, _) => {
                if !matches!(place.kind, K::Local(_)) {
                    self.hidden_drop(&place.ty, span);
                }
                false
            }
            K::Dereference(_)
            | K::ReferenceOperand(_)
            | K::Cast(_)
            | K::SaturatingIndex(_)
            | K::FromEnd { .. }
            | K::UnionTag(_)
            | K::UnionPayload { .. } => false,
            K::Construct { payload, .. } => {
                if payload.is_some() && types.recursive(&expression.ty) {
                    self.source(Effect::Alloc, span, "recursive-node");
                }
                false
            }
            K::Checked(inner) => {
                if self
                    .facts
                    .as_mut()
                    .is_some_and(|f| f.checked_arithmetic_safe(self.state.module, inner))
                {
                    self.exempt(Effect::Trap, span, "proven-checked-arithmetic");
                } else {
                    self.source(Effect::Trap, span, "checked-arithmetic");
                }
                false
            }
            K::Return(_) | K::Try(_) => false,
            K::Reraise => {
                self.source(Effect::Trap, span, "reraise");
                false
            }
            K::DynDispatch { .. } => {
                self.unknown(DYN, span, "dyn");
                false
            }
        }
    }
}

/// W19: bitmask of call argument positions (`< 64`) that run on a pinned OS thread, so their
/// `Effect::Pinned` does not propagate to the caller.
pub(crate) fn pinning_argument_mask(
    module: &CheckedModule,
    mut callee: &TypedExpr,
    arg_count: usize,
) -> u64 {
    while let TypedExprKind::Cast(inner)
    | TypedExprKind::BorrowOperand(inner)
    | TypedExprKind::Borrow(inner, false)
    | TypedExprKind::Dereference(inner) = &callee.kind
    {
        callee = inner;
    }
    match &callee.kind {
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if (arg_count == 1
                && matches!(
                    instance.builtin,
                    Builtin::RoutineWithLockedThread
                        | Builtin::ObjcWithAutoreleasePool
                        | Builtin::FnPtrOf
                ))
                || (arg_count == 2 && instance.builtin == Builtin::ObjcBlock) =>
        {
            1
        }
        TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
            posted_argument_mask(instance.builtin, arg_count)
        }
        TypedExprKind::Function(FunctionRef::User(id)) => {
            let function = &module.functions[*id];
            if function.module == "$builtin"
                && arg_count == 1
                && matches!(
                    wrapper_builtin(function),
                    Some(Builtin::RoutineWithLockedThread | Builtin::ObjcWithAutoreleasePool)
                )
            {
                return 1;
            }
            if function.module == "$builtin"
                && let Some(builtin) = wrapper_builtin(function)
            {
                let mask = posted_argument_mask(builtin, arg_count);
                if mask != 0 {
                    return mask;
                }
            }
            if let TypedExprKind::HostCall(import, _) = &function.body.kind
                && import.callbacks
                && arg_count == function.parameters.len()
            {
                let mut mask = 0u64;
                for (index, parameter) in function.parameters.iter().enumerate().take(64) {
                    if matches!(parameter.ty, Type::Function(..)) {
                        mask |= 1 << index;
                    }
                }
                return mask;
            }
            0
        }
        _ => 0,
    }
}

/// M09: the position of the owned function that `MainThread.post` and `MainThread.after` hand to
/// the process main thread, in a full call. That one fixed thread runs the function, so its
/// `Effect::Pinned` stays there.
fn posted_argument_mask(builtin: Builtin, arg_count: usize) -> u64 {
    match (builtin, arg_count) {
        (Builtin::MainThreadPost, 1) => 1,
        (Builtin::MainThreadAfter, 2) => 2,
        _ => 0,
    }
}

/// W19, M09: which boundary the positions of `pinning_argument_mask` of `callee` are.
/// `Routine.with_locked_thread` and `ObjC.pool` fix the thread without saying
/// which one it is.
fn boundary_of(module: &CheckedModule, mut callee: &TypedExpr) -> Boundary {
    while let TypedExprKind::Cast(inner)
    | TypedExprKind::BorrowOperand(inner)
    | TypedExprKind::Borrow(inner, false)
    | TypedExprKind::Dereference(inner) = &callee.kind
    {
        callee = inner;
    }
    let builtin = match &callee.kind {
        TypedExprKind::Function(FunctionRef::Builtin(instance)) => Some(instance.builtin),
        TypedExprKind::Function(FunctionRef::User(id)) => wrapper_builtin(&module.functions[*id]),
        _ => None,
    };
    if matches!(
        builtin,
        Some(Builtin::RoutineWithLockedThread | Builtin::ObjcWithAutoreleasePool)
    ) {
        Boundary::Locked
    } else {
        Boundary::Entry
    }
}

/// M09: whether `callee` is `Owned.function` (or its generated wrapper).
fn owned_function_callee(module: &CheckedModule, callee: &TypedExpr) -> bool {
    match &callee.kind {
        TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
            instance.builtin == Builtin::OwnedFunction
        }
        TypedExprKind::Function(FunctionRef::User(id)) => {
            wrapper_builtin(&module.functions[*id]) == Some(Builtin::OwnedFunction)
        }
        _ => false,
    }
}

/// M09: whether the left side of `left |> right` is the owned function of `MainThread.post` or of
/// `MainThread.after delay`.
fn posted_pipe(module: &CheckedModule, right: &TypedExpr) -> bool {
    let builtin_of = |callee: &TypedExpr| match &callee.kind {
        TypedExprKind::Function(FunctionRef::Builtin(instance)) => Some(instance.builtin),
        TypedExprKind::Function(FunctionRef::User(id)) => wrapper_builtin(&module.functions[*id]),
        _ => None,
    };
    match &right.kind {
        TypedExprKind::Call(callee, supplied) => {
            builtin_of(callee) == Some(Builtin::MainThreadAfter) && supplied.len() == 1
        }
        _ => builtin_of(right) == Some(Builtin::MainThreadPost),
    }
}

/// W19: the `Builtin` that a generated `$builtin` wrapper calls, if `function` is one.
pub(crate) fn wrapper_builtin(function: &CheckedFunction) -> Option<Builtin> {
    if function.module != "$builtin" {
        return None;
    }
    let mut pending = vec![&function.body];
    while let Some(expression) = pending.pop() {
        if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &expression.kind {
            return Some(instance.builtin);
        }
        pending.extend(expression.children());
    }
    None
}

/// The components of the reached graph, callees before callers (Kosaraju, iterative).
fn components(graph: &BTreeMap<usize, Vec<usize>>) -> Vec<Vec<usize>> {
    let mut reverse: BTreeMap<usize, Vec<usize>> =
        graph.keys().map(|&id| (id, Vec::new())).collect();
    for (&caller, edges) in graph {
        for &callee in edges {
            if let Some(callers) = reverse.get_mut(&callee) {
                callers.push(caller);
            }
        }
    }
    let mut visited = BTreeSet::new();
    let mut order = Vec::new();
    for &root in graph.keys() {
        let mut stack = vec![(root, false)];
        while let Some((node, finishing)) = stack.pop() {
            if finishing {
                order.push(node);
            } else if visited.insert(node) {
                stack.push((node, true));
                stack.extend(
                    graph[&node]
                        .iter()
                        .rev()
                        .filter(|next| graph.contains_key(next))
                        .map(|&next| (next, false)),
                );
            }
        }
    }
    visited.clear();
    let mut components = Vec::new();
    for root in order.into_iter().rev() {
        if !visited.insert(root) {
            continue;
        }
        let mut component = vec![root];
        let mut next = 0;
        while next < component.len() {
            for &caller in &reverse[&component[next]] {
                if visited.insert(caller) {
                    component.push(caller);
                }
            }
            next += 1;
        }
        component.sort_unstable();
        components.push(component);
    }
    // Kosaraju finds the components in topological order of the graph, callers first.
    components.reverse();
    components
}

/// The summaries of `roots` and of every function that they reach.
pub(crate) fn summarize_from(
    module: &CheckedModule,
    options: Options,
    roots: &[usize],
) -> Result<FunctionEffects, Diagnostic> {
    summarize_roots(module, options, Limits::default(), Some(roots))
}

pub(crate) fn summarize_with(
    module: &CheckedModule,
    options: Options,
    limits: Limits,
) -> Result<FunctionEffects, Diagnostic> {
    summarize_roots(module, options, limits, None)
}

fn summarize_roots(
    module: &CheckedModule,
    options: Options,
    limits: Limits,
    given: Option<&[usize]>,
) -> Result<FunctionEffects, Diagnostic> {
    let count = module.functions.len();
    let mut result = FunctionEffects {
        summaries: vec![Summary::default(); count],
        computed: options.computed,
        reached: vec![false; count],
        locals: vec![EffectSet::EMPTY; count],
        witnesses: vec![[None; BITS]; count],
        sites: vec![Vec::new(); count],
        calls: vec![Vec::new(); count],
        references: vec![Vec::new(); count],
        cycle_targets: BTreeMap::new(),
        drops_param_spans: vec![None; count],
        empty: Summary::default(),
    };
    let roots: Vec<usize> = match (given, options.scope) {
        (Some(given), _) => {
            let mut given = given.to_vec();
            given.sort_unstable();
            given.dedup();
            given
        }
        (None, Scope::All) => (0..count).collect(),
        (None, Scope::Reachable) => roots(module),
    };
    if roots.is_empty() {
        return Ok(result);
    }
    let mut copy_sites: Vec<Vec<&CopySite>> = vec![Vec::new(); count];
    let all_sites;
    if options.computed.contains(Effect::Copy) || options.computed.contains(Effect::Alloc) {
        all_sites = crate::copies::sites(module);
        for site in &all_sites {
            copy_sites[site.function].push(site);
        }
    }
    let mut state = State {
        module,
        options,
        copy_sites,
        drops: BTreeMap::new(),
        hidden_drops: BTreeMap::new(),
        open: BTreeMap::new(),
        calls_itself: BTreeMap::new(),
        nodes: 0,
        limits,
    };
    let mut open = vec![false; count];
    let mut locals: BTreeMap<usize, Local> = BTreeMap::new();
    let mut pending: VecDeque<usize> = roots.iter().copied().collect();
    let mut queued: BTreeSet<usize> = roots.iter().copied().collect();
    while let Some(id) = pending.pop_front() {
        if locals.len() >= limits.functions {
            return Err(limit_error(limits, module.functions[id].span));
        }
        let function = &module.functions[id];
        open[id] = function
            .parameters
            .iter()
            .any(|parameter| state.is_open(&parameter.ty));
        let local = scan_function(&mut state, id)?;
        for &(callee, _, _) in &local.edges {
            if queued.insert(callee) {
                pending.push_back(callee);
            }
        }
        locals.insert(id, local);
    }
    // PB20: what the limits above bound. The instances that other functions ask for are roots
    // too, so every summary counts over the bodies of the whole program.
    crate::package_summary::note(
        crate::package_summary::Counter::EffectFunctions,
        locals.len(),
    );
    crate::package_summary::note(crate::package_summary::Counter::EffectNodes, state.nodes);
    if given.is_none() && matches!(options.scope, Scope::All) {
        crate::package_summary::note(crate::package_summary::Counter::WholeEffectSummaries, 1);
    }
    let graph: BTreeMap<usize, Vec<usize>> = locals
        .iter()
        .map(|(&id, local)| {
            let mut edges: Vec<usize> = local.edges.iter().map(|&(callee, _, _)| callee).collect();
            edges.sort_unstable();
            edges.dedup();
            (id, edges)
        })
        .collect();
    // The two effects that confine code to a thread spread over fewer edges than the others
    // (`Boundary`), so each has a pass of its own below.
    let confined: u32 = (1 << bit(Effect::Pinned)) | (1 << bit(Effect::MainThread));
    let mut bits: BTreeMap<usize, Bits> = BTreeMap::new();
    for component in components(&graph) {
        let members: BTreeSet<usize> = component.iter().copied().collect();
        let cyclic = component.len() > 1 || graph[&component[0]].contains(&component[0]);
        if cyclic && options.computed.contains(Effect::Diverge) {
            for &id in &component {
                let local = locals.get_mut(&id).unwrap();
                if let Some(&(target, span, _)) = local
                    .edges
                    .iter()
                    .filter(|(callee, _, _)| members.contains(callee))
                    .min_by_key(|(_, span, _)| position(*span))
                {
                    result.cycle_targets.insert(id, target);
                    local.source(bit(Effect::Diverge), span, why("cycle"));
                    if options.sites {
                        local.sites.push(Site {
                            effect: Effect::Diverge,
                            span,
                            why: "cycle",
                            exempt: false,
                        });
                    }
                }
            }
        }
        // Phase 6: the parameters that a member calls, and the call sites that pass a value the
        // analysis cannot follow, until nothing changes. Each round only adds bits.
        for _ in 0..component.len() * 64 + 1 {
            let mut changed = false;
            for &id in &component {
                let mut calls_params = locals[&id].param_calls;
                let mut unknown_calls = Vec::new();
                for site in &locals[&id].calls {
                    let callee_params = if members.contains(&site.callee) {
                        locals[&site.callee].param_calls
                    } else {
                        result.summaries[site.callee].calls_params
                    };
                    for index in
                        (0..PARAMETER_BITS).filter(|index| callee_params & (1 << index) != 0)
                    {
                        // A parameter that the call does not supply comes from a later call of the
                        // value, whose arguments are classified there.
                        match site.arguments.get(index) {
                            Some(Arg::Known(_)) | None => {}
                            Some(Arg::Param(parameter)) if *parameter < PARAMETER_BITS => {
                                calls_params |= 1 << *parameter
                            }
                            // A parameter beyond the bit set cannot carry the obligation.
                            Some(Arg::Param(_) | Arg::Unknown) => unknown_calls.push(site.span),
                        }
                    }
                }
                let local = locals.get_mut(&id).unwrap();
                if calls_params != local.param_calls {
                    local.param_calls = calls_params;
                    changed = true;
                }
                for span in unknown_calls {
                    if !local.bits.contains(VALUE_CALL)
                        || local.first[VALUE_CALL]
                            .is_some_and(|(first, _)| position(span) < position(first))
                    {
                        local.source(VALUE_CALL, span, why("value-call"));
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut union = Bits::default();
        for &id in &component {
            union.0 |= locals[&id].bits.0 & !confined;
            for &(callee, _, _) in &locals[&id].edges {
                if members.contains(&callee) {
                    continue;
                }
                let mut callee_bits = bits[&callee];
                callee_bits.0 &= !confined;
                if !open[callee] {
                    // A closed callee only calls or drops hidden values created in its own reach.
                    callee_bits.0 &= !((1 << VALUE_CALL) | (1 << HIDDEN_DROP));
                }
                union.0 |= callee_bits.0;
            }
        }
        for &id in &component {
            let mut own = union;
            if !open[id] {
                own.0 &= !((1 << VALUE_CALL) | (1 << HIDDEN_DROP));
            }
            bits.insert(id, union);
            let unknown = if union.contains(DYN) {
                Some(Unknown::Dyn)
            } else if union.contains(UNRESOLVED) {
                Some(Unknown::Unresolved)
            } else if own.contains(VALUE_CALL) {
                Some(Unknown::ValueCall)
            } else if own.contains(HIDDEN_DROP) {
                Some(Unknown::HiddenDrop)
            } else {
                None
            };
            result.summaries[id] = Summary {
                effects: union.effects().intersection(options.computed),
                unknown,
                calls_params: if open[id] { locals[&id].param_calls } else { 0 },
                drops_params: locals[&id].drops_param.is_some(),
            };
            result.drops_param_spans[id] = locals[&id].drops_param;
            result.reached[id] = true;
            result.locals[id] = locals[&id].bits.effects().intersection(options.computed);
        }
        // The witnesses: a direct source, else the smallest call of a callee outside the component
        // that has the bit, else breadth-first from those through the component's callers.
        for index in 0..BITS {
            if confined & (1 << index) != 0 || !union.contains(index) {
                continue;
            }
            let mut queue = VecDeque::new();
            for &id in &component {
                let local = &locals[&id];
                if let Some((span, why)) = local.first[index] {
                    result.witnesses[id][index] = Some(Witness::Direct { span, why });
                    queue.push_back(id);
                    continue;
                }
                if let Some(&(callee, span, _)) = local
                    .edges
                    .iter()
                    .filter(|(callee, _, _)| {
                        !members.contains(callee)
                            && bits[callee].contains(index)
                            && (!matches!(index, VALUE_CALL | HIDDEN_DROP) || open[*callee])
                    })
                    .min_by_key(|(_, span, _)| position(*span))
                {
                    result.witnesses[id][index] = Some(Witness::Via { callee, span });
                    queue.push_back(id);
                }
            }
            while let Some(callee) = queue.pop_front() {
                for &caller in &component {
                    if result.witnesses[caller][index].is_some() {
                        continue;
                    }
                    if let Some(&(_, span, _)) = locals[&caller]
                        .edges
                        .iter()
                        .filter(|(target, _, _)| *target == callee)
                        .min_by_key(|(_, span, _)| position(*span))
                    {
                        result.witnesses[caller][index] = Some(Witness::Via { callee, span });
                        queue.push_back(caller);
                    }
                }
            }
        }
    }
    for (effect, carry, enabled) in [
        (Effect::Pinned, CARRY_PINNED, module.thread_bound),
        (Effect::MainThread, CARRY_MAIN_THREAD, module.main_bound),
    ] {
        if !enabled || !options.computed.contains(effect) {
            continue;
        }
        let confined_bit = bit(effect);
        let pinned_graph: BTreeMap<usize, Vec<usize>> = locals
            .iter()
            .map(|(&id, local)| {
                let mut edges: Vec<usize> = local
                    .edges
                    .iter()
                    .filter(|&&(_, _, carries)| carries & carry != 0)
                    .map(|&(callee, _, _)| callee)
                    .collect();
                edges.sort_unstable();
                edges.dedup();
                (id, edges)
            })
            .collect();
        let mut pinned_has: BTreeMap<usize, bool> = BTreeMap::new();
        for component in components(&pinned_graph) {
            let members: BTreeSet<usize> = component.iter().copied().collect();
            let mut has = false;
            for &id in &component {
                if locals[&id].bits.contains(confined_bit) {
                    has = true;
                }
                for &(callee, _, carries) in &locals[&id].edges {
                    if carries & carry != 0
                        && !members.contains(&callee)
                        && pinned_has.get(&callee).copied().unwrap_or(false)
                    {
                        has = true;
                    }
                }
            }
            for &id in &component {
                pinned_has.insert(id, has);
                if has {
                    result.summaries[id].effects.insert(effect);
                }
            }
            if !has {
                continue;
            }
            let mut queue = VecDeque::new();
            for &id in &component {
                let local = &locals[&id];
                if let Some((span, why)) = local.first[confined_bit] {
                    result.witnesses[id][confined_bit] = Some(Witness::Direct { span, why });
                    queue.push_back(id);
                    continue;
                }
                if let Some(&(callee, span, _)) = local
                    .edges
                    .iter()
                    .filter(|&&(callee, _, carries)| {
                        carries & carry != 0
                            && !members.contains(&callee)
                            && pinned_has.get(&callee).copied().unwrap_or(false)
                    })
                    .min_by_key(|(_, span, _)| position(*span))
                {
                    result.witnesses[id][confined_bit] = Some(Witness::Via { callee, span });
                    queue.push_back(id);
                }
            }
            while let Some(callee) = queue.pop_front() {
                for &caller in &component {
                    if result.witnesses[caller][confined_bit].is_some() {
                        continue;
                    }
                    if let Some(&(_, span, _)) = locals[&caller]
                        .edges
                        .iter()
                        .filter(|&&(target, _, carries)| carries & carry != 0 && target == callee)
                        .min_by_key(|(_, span, _)| position(*span))
                    {
                        result.witnesses[caller][confined_bit] =
                            Some(Witness::Via { callee, span });
                        queue.push_back(caller);
                    }
                }
            }
        }
    }
    for (id, local) in locals {
        let mut sites = local.sites;
        sites.sort_by_key(|site| (position(site.span), site.effect, site.exempt));
        sites.dedup();
        result.sites[id] = sites;
        let mut known = BTreeMap::new();
        result.references[id] = local
            .references
            .iter()
            .map(|&(function, span, consumer)| Reference {
                function,
                span,
                supplied: supplied(consumer, &local.alias_uses, &mut known, 0),
            })
            .collect();
        result.calls[id] = local.calls;
    }
    Ok(result)
}

/// The functions with an effect attribute, and, when one of them calls a parameter, the
/// functions that refer to it: their arguments are checked against its attribute (Phase 6).
fn roots(module: &CheckedModule) -> Vec<usize> {
    let attributed: BTreeSet<usize> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| !function.origin.asserts.is_empty())
        .map(|(id, _)| id)
        .collect();
    let mut roots = attributed.clone();
    let higher_order: BTreeSet<usize> = attributed
        .iter()
        .copied()
        .filter(|&id| {
            module.functions[id]
                .parameters
                .iter()
                .any(|parameter| open_type(&parameter.ty, &module.types()))
        })
        .collect();
    if !higher_order.is_empty() {
        for (id, function) in module.functions.iter().enumerate() {
            let mut pending = vec![&function.body];
            while let Some(expression) = pending.pop() {
                if let TypedExprKind::Function(FunctionRef::User(target))
                | TypedExprKind::Closure(target, _) = expression.kind
                    && higher_order.contains(&target)
                {
                    roots.insert(id);
                    break;
                }
                pending.extend(expression.children());
            }
        }
    }
    if !roots.is_empty() && !module.user_drops.is_empty() {
        roots.extend(module.user_drops.values().copied());
    }
    roots.into_iter().collect()
}

fn scan_function(state: &mut State<'_>, id: usize) -> Result<Local, Diagnostic> {
    let module = state.module;
    let function = &module.functions[id];
    let parameters = function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| (parameter.id, index))
        .collect();
    let static_entry = module.refinement_entries.get(&id);
    let facts = state.options.computed.contains(Effect::Trap).then(|| {
        crate::ranges::analyze_with_static_entry(
            module,
            function,
            static_entry.is_some(),
            None,
            None,
            static_entry,
        )
    });
    let staying = if state.options.computed.contains(Effect::Alloc) {
        crate::llvm::staying_locals(&function.body)
    } else {
        BTreeSet::new()
    };
    let mut scan = Scan {
        state,
        function,
        local: Local::default(),
        aliases: BTreeMap::new(),
        parameters,
        facts,
        staying,
        environment_copies: BTreeSet::new(),
        flag_locals: function
            .parameters
            .iter()
            .filter(|parameter| crate::check::pure_rules::is_while_let_flag_local(parameter))
            .map(|parameter| parameter.id)
            .collect(),
        ignored_flag_calls: BTreeSet::new(),
    };
    let copy_sites = std::mem::take(&mut scan.state.copy_sites[id]);
    let user = function.origin.module == ModuleOrigin::User;
    for site in &copy_sites {
        if site.cost == CopyCost::Length {
            scan.source(Effect::Alloc, site.span, "copy-site");
            // Like W1006, the copies that std's own bodies make are the API they implement
            // (`Array.copy`): explicit at the call.
            if user {
                scan.source(Effect::Copy, site.span, "copy-site");
            }
        } else {
            scan.environment_copies.insert(position(site.span));
        }
    }
    scan.scan()?;
    // An environment copy that is not of a local bound to a function without captures.
    for (source, start, end) in std::mem::take(&mut scan.environment_copies) {
        let span = Span {
            start,
            end,
            source: (source != usize::MAX).then_some(source),
        };
        scan.source(Effect::Alloc, span, "environment-copy");
    }
    Ok(scan.local)
}

impl FunctionEffects {
    pub fn summary(&self, id: usize) -> &Summary {
        self.summaries.get(id).unwrap_or(&self.empty)
    }

    /// Whether the summary of `id` was computed (it is reached from a root).
    pub fn reached(&self, id: usize) -> bool {
        self.reached.get(id).copied().unwrap_or(false)
    }

    pub fn witness(&self, id: usize, effect: Effect) -> Option<&Witness> {
        self.witnesses.get(id)?[bit(effect)].as_ref()
    }

    fn witness_bit(&self, id: usize, index: usize) -> Option<&Witness> {
        self.witnesses.get(id)?[index].as_ref()
    }

    /// The chain of calls from `id` to the direct source of `effect`: each function and the span
    /// of the reference in its caller, `id` itself first with its direct source's span last.
    pub fn chain(&self, id: usize, effect: Effect) -> Vec<(usize, Span)> {
        self.chain_bit(id, bit(effect))
    }

    fn chain_bit(&self, id: usize, index: usize) -> Vec<(usize, Span)> {
        let mut chain = Vec::new();
        let mut current = id;
        let mut seen = BTreeSet::new();
        while seen.insert(current) {
            match self.witness_bit(current, index) {
                Some(Witness::Direct { span, .. }) => {
                    chain.push((current, *span));
                    break;
                }
                Some(Witness::Via { callee, span }) => {
                    chain.push((current, *span));
                    current = *callee;
                }
                None => break,
            }
        }
        chain
    }

    /// The direct source at the end of the chain of `effect` from `id`.
    fn direct(&self, id: usize, index: usize) -> Option<(usize, Span, Why)> {
        let (last, _) = *self.chain_bit(id, index).last()?;
        match self.witness_bit(last, index)? {
            Witness::Direct { span, why } => Some((last, *span, *why)),
            Witness::Via { .. } => None,
        }
    }

    /// The effects of the function's own body, without its callees and exemptions.
    pub fn local(&self, id: usize) -> EffectSet {
        self.locals.get(id).copied().unwrap_or_default()
    }

    /// The direct sources and exemptions of the body in source order, when `Options::sites` holds.
    pub fn sites(&self, id: usize) -> &[Site] {
        self.sites.get(id).map_or(&[], Vec::as_slice)
    }

    /// The facts rows (G26) of the reached functions.
    pub fn rows(&self, module: &CheckedModule) -> Vec<EffectRow> {
        let complete = self.computed == EffectSet::ALL;
        (0..module.functions.len())
            .filter(|&id| self.reached(id))
            .map(|id| {
                let summary = self.summary(id);
                let sites = summary
                    .effects
                    .iter()
                    .filter_map(|effect| {
                        let chain = self.chain(id, effect);
                        let (_, span, why) = self.direct(id, bit(effect))?;
                        Some(EffectSite {
                            effect: effect.name(),
                            span,
                            why: why.code,
                            via: chain
                                .iter()
                                .skip(1)
                                .map(|(function, _)| *function)
                                .collect(),
                        })
                    })
                    .collect();
                let exempt_sites = self
                    .sites(id)
                    .iter()
                    .filter(|site| site.exempt)
                    .map(|site| EffectSite {
                        effect: site.effect.name(),
                        span: site.span,
                        why: site.why,
                        via: Vec::new(),
                    })
                    .collect();
                EffectRow {
                    id,
                    effects: summary.effects.names(),
                    unknown: summary.unknown.map(Unknown::name),
                    sites,
                    exempt_sites,
                    complete,
                }
            })
            .collect()
    }
}

/// An effect attribute as a module declares it: what `validate` reports W1008 and the related
/// location of `E1031` at.
#[derive(Clone, Debug)]
pub struct DeclaredAttribute {
    /// The module key (`ModuleInput::name`) and the function's name in it.
    pub module: String,
    pub function: String,
    pub kind: EffectKind,
    pub span: Span,
    /// The declaration is a `const def`.
    pub constant: bool,
}

#[derive(Default, Debug)]
pub struct Validation {
    pub errors: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
}

/// The `{what}` and `{help}` of a direct source (appendix J.3 of A20).
fn phrase(effect: Effect, code: &str) -> (&'static str, &'static str) {
    const GUARD: &str = "guard it ('if i >= 0 && i < xs.length then xs[i] else ...') or use 'Array.try_item' and match the Maybe";
    match (effect, code) {
        (_, "copy-site") => (
            "implicitly copies every element",
            "borrow it with 'ref', or call 'Array.copy' to make the copy explicit",
        ),
        (Effect::Alloc, "environment-copy") => (
            "copies a function value, whose environment may be heap allocated",
            "borrow the function with 'ref', or use it once",
        ),
        (Effect::Alloc, "new-collection" | "new-literal") => (
            "allocates an array or list",
            "write into an existing buffer ('ref mut [T..]' with 'Array.write'), or remove the attribute",
        ),
        (Effect::Alloc, "string-literal-moved" | "array-literal-moved" | "list-literal-moved") => (
            "leaves its slot, so it is copied to the heap",
            "borrow it ('ref') instead of passing or returning it",
        ),
        (Effect::Alloc, "literal-too-large") => (
            "is larger than 65536 bytes, so it is heap allocated",
            "use static data ('const') or a fixed-length array",
        ),
        (Effect::Alloc, "closure-environment" | "partial-application") => (
            "needs a closure environment",
            "use a named function, or a lambda that captures nothing",
        ),
        (Effect::Alloc, "string-concat" | "string-build") => (
            "builds a new string",
            "write bytes into a buffer you own, or remove the attribute",
        ),
        (Effect::Alloc, "recursive-node") => (
            "creates a heap-allocated node of a recursive union",
            "use an array and indices instead of a recursive union",
        ),
        (Effect::Alloc, "string-marshalling") => (
            "passes a string to an extern function, which may copy it for the host",
            "pass the bytes as a 'ref [i8u]' buffer, or remove the attribute",
        ),
        (Effect::Alloc, "task" | "parallel") => (
            "starts tzroutines or parallel work",
            "remove the tzroutines or the parallel calls, or remove the attribute",
        ),
        (Effect::Alloc, _) => (
            "allocates",
            "use a non-allocating alternative, or remove the attribute",
        ),
        (Effect::Trap, "index") => ("indexes without a proof that the index is in range", GUARD),
        (Effect::Trap, "slice") => ("slices without a proof that the range is valid", GUARD),
        (Effect::Trap, "integer-division") => (
            "divides by a value that may be zero",
            "check the divisor first, or divide by a non-zero literal",
        ),
        (Effect::Trap, "negative-exponent" | "allocation-size" | "range-step") => (
            "uses a value that may be negative or zero",
            "check it before use, or use a non-negative literal",
        ),
        (Effect::Trap, "checked-arithmetic" | "reraise") => (
            "can raise an unhandled OverflowException",
            "use the default (wrapping) arithmetic, or 'Int.checked_*' and match the Maybe",
        ),
        (Effect::Trap, _) => (
            "can trap",
            "check its arguments first, or remove the attribute",
        ),
        (Effect::Diverge, "while") => (
            "contains a 'while' loop, which may not terminate",
            "use 'for' over a range or a collection",
        ),
        (Effect::Diverge, "cycle") => (
            "is recursive",
            "'@terminates' accepts only non-recursive functions; use a loop over a range",
        ),
        (Effect::Diverge, "self-calling-value") => (
            "calls a function value that can call itself",
            "remove the recursion through function values, or remove the attribute",
        ),
        (Effect::Diverge, _) => (
            "waits for an event outside the program",
            "remove the wait, or remove the attribute",
        ),
        (_, _) => ("has this effect", "remove the attribute"),
    }
}

fn unknown_phrase(unknown: Unknown) -> &'static str {
    match unknown {
        Unknown::Dyn => "uses dynamic dispatch ('dyn')",
        Unknown::Unresolved => "contains an expression that is not resolved",
        Unknown::ValueCall => "runs a function value that its caller can choose",
        Unknown::HiddenDrop => "drops a value whose Drop is not known",
    }
}

fn violation_kind(kind: EffectKind) -> DiagnosticKind {
    match kind {
        EffectKind::NoAlloc => DiagnosticKind::EffectAllocInNoAlloc,
        EffectKind::NoCopy => DiagnosticKind::EffectCopyInNoCopy,
        EffectKind::NoTrap => DiagnosticKind::EffectTrapInNoTrap,
        EffectKind::Terminates => DiagnosticKind::EffectDivergeInTerminates,
    }
}

/// The declaration's name of a function: an instance's `.$mono.N` dropped.
fn declared_name(function: &CheckedFunction) -> String {
    function
        .qualified_name()
        .split(".$mono.")
        .next()
        .unwrap()
        .to_owned()
}

/// How a diagnostic names a function: generated helpers, instance methods, lambdas,
/// intrinsic wrappers/adapters, builtin wrappers, and case constructors are named
/// without internal `$` markers. The returned string includes quotes when naming a
/// specific symbol (e.g., `'Main.helper'`), or reads as a phrase (e.g., `the lambda`,
/// `the instance method 'drop'`).
pub(crate) fn display_name(functions: &[CheckedFunction], id: usize) -> String {
    let function = &functions[id];
    let name = function
        .name
        .split(".$mono.")
        .next()
        .unwrap_or(&function.name);
    if let Some(rest) = name.strip_prefix("$instance.") {
        let method = rest.rsplit('.').next().unwrap_or(rest);
        return format!("the instance method '{method}'");
    }
    match function.module.as_str() {
        "$lambda" | "$once" => {
            if let Some(parent) = function.origin.parent
                && parent != id
                && let Some(owner) = functions.get(parent)
            {
                let mut pending = vec![&owner.body];
                while let Some(expression) = pending.pop() {
                    if let TypedExprKind::Block { bindings, .. } = &expression.kind
                        && let Some((local, _)) = bindings.iter().find(|(_, value)| {
                            matches!(value.kind, TypedExprKind::Closure(lifted, _) if lifted == id)
                        })
                        && !local.name.starts_with('$')
                    {
                        return format!("'{}'", local.name);
                    }
                    pending.extend(expression.children());
                }
            }
            "the lambda".to_owned()
        }
        "$intrinsic" => {
            let mut parts = name.split('.');
            if let (Some(class), Some(method)) = (parts.next(), parts.next()) {
                format!("'{class}.{method}'")
            } else {
                format!("'{name}'")
            }
        }
        "$builtin" => {
            if name.starts_with("to_string") {
                return "'str'".to_owned();
            }
            if name.starts_with("display") {
                return "'Display.display'".to_owned();
            }
            if name.starts_with("hash") {
                return "'Hash.hash'".to_owned();
            }
            let mut pending = vec![&function.body];
            while let Some(expression) = pending.pop() {
                if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &expression.kind {
                    let shown = match instance.builtin {
                        Builtin::ContractRequires => "@requires",
                        Builtin::ContractEnsures => "@ensures",
                        Builtin::Display | Builtin::DisplayQuoted => "Display.display",
                        Builtin::Parse => "Parse.parse",
                        Builtin::Default => "Default.default",
                        Builtin::ToString => "str",
                        Builtin::Hash => "Hash.hash",
                        Builtin::HashMix => "Hash.hash_mix",
                        other => other.name(),
                    };
                    return format!("'{shown}'");
                }
                pending.extend(expression.children());
            }
            format!("'{}'", declared_name(function))
        }
        "$case" => format!("'{name}'"),
        _ => format!("'{}'", declared_name(function)),
    }
}

/// How a diagnostic names a function: a generated built-in wrapper by the built-in's name.
pub(crate) fn shown(module: &CheckedModule, id: usize) -> String {
    display_name(&module.functions, id)
}

/// Whether `id` is `root` or a helper that `root` generated (its lambdas), not a built-in wrapper.
fn in_family(module: &CheckedModule, mut id: usize, root: usize) -> bool {
    for _ in 0..module.functions.len() {
        if id == root {
            return true;
        }
        if module.functions[id].module == "$builtin" {
            return false;
        }
        match module.functions[id].origin.parent {
            Some(parent) if parent != id => id = parent,
            _ => return false,
        }
    }
    false
}

/// The function whose attributes a function carries: itself, or the function that generated it.
fn family_root(module: &CheckedModule, mut id: usize) -> usize {
    for _ in 0..module.functions.len() {
        let function = &module.functions[id];
        if !function.origin.asserts.is_empty() || function.module == "$builtin" {
            return id;
        }
        match function.origin.parent {
            Some(parent) if parent != id => id = parent,
            _ => return id,
        }
    }
    id
}

/// Where a chain of `explain` ends: the location, the callee outside the family (with its chain
/// text, `'\0'`-separated) or empty for a direct source, the related calls, the reason and the
/// function of the direct source.
struct Explained {
    span: Span,
    callee: String,
    related: Vec<(String, Span)>,
    why: Option<Why>,
    last: usize,
}

struct Report<'a> {
    module: &'a CheckedModule,
    effects: &'a FunctionEffects,
    attributes: &'a [DeclaredAttribute],
}

impl Report<'_> {
    fn attribute_span(&self, id: usize, kind: EffectKind) -> Option<Span> {
        let function = &self.module.functions[id];
        let name = function.name.split(".$mono.").next().unwrap();
        self.attributes
            .iter()
            .find(|attribute| {
                attribute.module == function.module
                    && attribute.function == name
                    && attribute.kind == kind
            })
            .map(|attribute| attribute.span)
    }

    /// The location, the reason and the related calls of the chain of `index` from `root`.
    fn explain(&self, root: usize, index: usize) -> Option<Explained> {
        let chain = self.effects.chain_bit(root, index);
        let (last, _) = *chain.last()?;
        let Witness::Direct { why, .. } = self.effects.witness_bit(last, index)? else {
            return None;
        };
        let outside = chain
            .iter()
            .position(|&(function, _)| !in_family(self.module, function, root));
        let related = chain
            .windows(2)
            .take(crate::diagnostic::MAX_RELATED - 1)
            .map(|pair| {
                (
                    format!("calls {}", shown(self.module, pair[1].0)),
                    pair[0].1,
                )
            })
            .collect();
        match outside {
            None => Some(Explained {
                span: chain.last()?.1,
                callee: String::new(),
                related,
                why: Some(*why),
                last,
            }),
            Some(at) => {
                let span = chain[at - 1].1;
                let callee = shown(self.module, chain[at].0);
                let rest: Vec<String> = chain[at..]
                    .iter()
                    .map(|&(function, _)| shown(self.module, function))
                    .collect();
                let through = if rest.len() >= 2 && why.code != "cycle" {
                    let mut names = rest[..rest.len().min(4)].join(" -> ");
                    if rest.len() > 4 {
                        names.push_str(" -> ...");
                    }
                    format!(" (through {names})")
                } else {
                    String::new()
                };
                Some(Explained {
                    span,
                    callee: format!("{callee}\u{0}{through}"),
                    related,
                    why: Some(*why),
                    last,
                })
            }
        }
    }

    fn cycle(&self, function: usize) -> String {
        let target = self
            .effects
            .cycle_targets
            .get(&function)
            .copied()
            .unwrap_or(function);
        format!(
            "{} -> {}",
            shown(self.module, function),
            shown(self.module, target)
        )
    }

    fn hidden_drop_offender(&self, kind: EffectKind) -> Option<String> {
        if self.module.user_drops.is_empty() {
            return None;
        }
        let bad = forbidden(kind);
        let mut drops: Vec<(&Type, usize)> = self
            .module
            .user_drops
            .iter()
            .map(|(ty, &id)| (ty, id))
            .collect();
        drops.sort_by_key(|(_, id)| *id);
        drops.into_iter().find_map(|(ty, id)| {
            let summary = self.effects.summary(id);
            let violates = summary.effects.intersects(bad)
                || matches!(
                    summary.unknown,
                    Some(Unknown::Dyn | Unknown::Unresolved | Unknown::ValueCall)
                );
            violates.then(|| ty.display_with(&self.module.types()))
        })
    }

    /// The `E1031` of attribute `kind` on function `id`, or `None` when the summary keeps it.
    fn check(&self, id: usize, kind: EffectKind) -> Option<Diagnostic> {
        let summary = self.effects.summary(id);
        let forbidden = forbidden(kind).intersection(summary.effects);
        let mut candidates: Vec<usize> = forbidden.iter().map(bit).collect();
        let drop_offender = (summary.unknown == Some(Unknown::HiddenDrop) || summary.drops_params)
            .then(|| self.hidden_drop_offender(kind))
            .flatten();
        match summary.unknown {
            Some(Unknown::Dyn) => candidates.push(DYN),
            Some(Unknown::Unresolved) => candidates.push(UNRESOLVED),
            Some(Unknown::ValueCall) => candidates.push(VALUE_CALL),
            Some(Unknown::HiddenDrop) if drop_offender.is_some() => candidates.push(HIDDEN_DROP),
            Some(Unknown::HiddenDrop) | None => {}
        }
        let param_drop_span = (summary.drops_params && drop_offender.is_some())
            .then(|| self.effects.drops_param_spans[id].unwrap_or(self.module.functions[id].span));
        let index = candidates.into_iter().min_by_key(|&index| {
            self.effects
                .witness_bit(id, index)
                .map(|witness| match witness {
                    Witness::Direct { span, .. } | Witness::Via { span, .. } => position(*span),
                })
                .unwrap_or((usize::MAX, usize::MAX, usize::MAX))
        });
        let name = declared_name(&self.module.functions[id]);
        let attribute = kind.name();
        let Some(index) = index else {
            let span = param_drop_span?;
            let drop_ty = drop_offender?;
            let mut diagnostic = Diagnostic::of(
                DiagnosticKind::EffectUnknownCallee,
                format!(
                    "'{name}' is marked '@{attribute}' but it drops a value that may hold '{drop_ty}', whose Drop violates '@{attribute}'; borrow it or remove the attribute"
                ),
                span,
            )
            .with_help("borrow the parameter or remove the attribute");
            if let Some(at) = self.attribute_span(id, kind) {
                diagnostic =
                    diagnostic.related(RelatedRole::RequiredBy, "required by this attribute", at);
            }
            return Some(diagnostic);
        };
        let Explained {
            span,
            callee,
            related,
            why,
            last,
        } = self.explain(id, index)?;
        let (diagnostic_kind, message, help) = if index == DYN
            || index == UNRESOLVED
            || index == VALUE_CALL
        {
            let unknown = summary.unknown?;
            (
                DiagnosticKind::EffectUnknownCallee,
                format!(
                    "'{name}' is marked '@{attribute}' but it {}; pass a named function or remove the attribute",
                    unknown_phrase(unknown)
                ),
                "pass a named function or remove the attribute".to_owned(),
            )
        } else if index == HIDDEN_DROP {
            let drop_ty = drop_offender?;
            (
                DiagnosticKind::EffectUnknownCallee,
                format!(
                    "'{name}' is marked '@{attribute}' but it drops a value that may hold '{drop_ty}', whose Drop violates '@{attribute}'; remove the drop or remove the attribute"
                ),
                "remove the drop or remove the attribute".to_owned(),
            )
        } else if index == bit(Effect::Extern) {
            let host = shown(self.module, last);
            (
                DiagnosticKind::EffectExternInAttribute,
                format!(
                    "'{name}' is marked '@{attribute}' but this call reaches the extern function {host}, whose effects are not known; remove the call or the attribute"
                ),
                "remove the call or the attribute".to_owned(),
            )
        } else {
            let effect = Effect::ALL[index];
            let why = why?;
            let (what, help) = phrase(effect, why.code);
            let what = if why.code == "cycle" {
                format!("{what} (through {})", self.cycle(last))
            } else {
                what.to_owned()
            };
            let because = if callee.is_empty() {
                format!("this expression {what}")
            } else {
                let (callee, through) = callee.split_once('\u{0}').unwrap();
                format!("this call reaches {callee}, which {what}{through}")
            };
            (
                violation_kind(kind),
                format!("'{name}' is marked '@{attribute}' but {because}; {help}"),
                help.to_owned(),
            )
        };
        let mut diagnostic = Diagnostic::of(diagnostic_kind, message, span).with_help(help);
        for (message, at) in related {
            diagnostic = diagnostic.related(RelatedRole::ViaCall, message, at);
        }
        if let Some(at) = self.attribute_span(id, kind) {
            diagnostic =
                diagnostic.related(RelatedRole::RequiredBy, "required by this attribute", at);
        }
        Some(diagnostic)
    }

    /// Phase 6: a call of an attributed function that calls some of its parameters, from a
    /// function without the same attribute, passes functions whose effects must keep it.
    fn call_sites(
        &self,
        only: EffectKind,
        errors: &mut Vec<(Span, usize, EffectKind, Diagnostic)>,
    ) {
        for (caller, sites) in self.effects.calls.iter().enumerate() {
            let caller_root = family_root(self.module, caller);
            let caller_asserts = self.module.functions[caller_root].origin.asserts;
            for site in sites {
                let callee = &self.module.functions[site.callee];
                let calls_params = self.effects.summary(site.callee).calls_params;
                if callee.origin.asserts.is_empty() || calls_params == 0 {
                    continue;
                }
                for kind in callee.origin.asserts.kinds() {
                    if kind != only || caller_asserts.contains(kind) {
                        continue;
                    }
                    let name = declared_name(callee);
                    let attribute = kind.name();
                    for index in
                        (0..PARAMETER_BITS).filter(|index| calls_params & (1 << index) != 0)
                    {
                        let diagnostic = match site.arguments.get(index) {
                            None => continue,
                            Some(Arg::Known(functions)) => {
                                let Some(diagnostic) = functions.iter().find_map(|&function| {
                                    self.argument_violation(&name, kind, function, site.span)
                                }) else {
                                    continue;
                                };
                                diagnostic
                            }
                            Some(Arg::Param(_)) => {
                                let caller_name = declared_name(&self.module.functions[caller_root]);
                                let help = format!(
                                    "add '@{attribute}' to '{caller_name}' so that its callers are checked"
                                );
                                Diagnostic::of(
                                    DiagnosticKind::EffectUnknownCallee,
                                    format!(
                                        "'{name}' is marked '@{attribute}' but it {}; {help}",
                                        unknown_phrase(Unknown::ValueCall)
                                    ),
                                    site.span,
                                )
                                .with_help(help)
                            }
                            Some(Arg::Unknown) => Diagnostic::of(
                                DiagnosticKind::EffectUnknownCallee,
                                format!(
                                    "'{name}' is marked '@{attribute}' but it {}; pass a named function or remove the attribute",
                                    unknown_phrase(Unknown::ValueCall)
                                ),
                                site.span,
                            )
                            .with_help("pass a named function or remove the attribute"),
                        };
                        let diagnostic = match self.attribute_span(site.callee, kind) {
                            Some(at) => diagnostic.related(
                                RelatedRole::RequiredBy,
                                "required by this attribute",
                                at,
                            ),
                            None => diagnostic,
                        };
                        errors.push((site.span, site.callee, kind, diagnostic));
                        break;
                    }
                }
            }
        }
    }

    /// A reference to an attributed function that calls some of its parameters, used where the
    /// calls of the value do not supply all of them (stored, returned, passed on or captured):
    /// the functions that those calls pass are never checked, so the attribute cannot hold.
    fn escapes(&self, only: EffectKind, errors: &mut Vec<(Span, usize, EffectKind, Diagnostic)>) {
        for reference in self.effects.references.iter().flatten() {
            let calls_params = self.effects.summary(reference.function).calls_params;
            let unchecked = if reference.supplied >= PARAMETER_BITS {
                0
            } else {
                calls_params >> reference.supplied
            };
            if unchecked == 0 {
                continue;
            }
            let function = &self.module.functions[reference.function];
            let name = declared_name(function);
            for kind in function.origin.asserts.kinds() {
                if kind != only {
                    continue;
                }
                let attribute = kind.name();
                let help = format!(
                    "call '{name}' with the functions it calls, directly or through a 'let' that is only called"
                );
                let mut diagnostic = Diagnostic::of(
                    DiagnosticKind::EffectUnknownCallee,
                    format!(
                        "'{name}' is marked '@{attribute}' and calls the functions it is given, but here it is used as a value whose calls are not checked; {help}"
                    ),
                    reference.span,
                )
                .with_help(help);
                if let Some(at) = self.attribute_span(reference.function, kind) {
                    diagnostic = diagnostic.related(
                        RelatedRole::RequiredBy,
                        "required by this attribute",
                        at,
                    );
                }
                errors.push((reference.span, reference.function, kind, diagnostic));
            }
        }
    }

    /// The violation of attribute `kind` of `name` by a function that a call passes to it.
    fn argument_violation(
        &self,
        name: &str,
        kind: EffectKind,
        function: usize,
        span: Span,
    ) -> Option<Diagnostic> {
        let summary = self.effects.summary(function);
        let attribute = kind.name();
        if let Some(unknown) = summary.unknown {
            if unknown == Unknown::HiddenDrop {
                if let Some(drop_ty) = self.hidden_drop_offender(kind) {
                    return Some(
                        Diagnostic::of(
                            DiagnosticKind::EffectUnknownCallee,
                            format!(
                                "'{name}' is marked '@{attribute}' but it drops a value that may hold '{drop_ty}', whose Drop violates '@{attribute}'; remove the drop or remove the attribute"
                            ),
                            span,
                        )
                        .with_help("remove the drop or remove the attribute"),
                    );
                }
            } else {
                return Some(
                    Diagnostic::of(
                        DiagnosticKind::EffectUnknownCallee,
                        format!(
                            "'{name}' is marked '@{attribute}' but it {}; pass a named function or remove the attribute",
                            unknown_phrase(unknown)
                        ),
                        span,
                    )
                    .with_help("pass a named function or remove the attribute"),
                );
            }
        }
        if summary.drops_params
            && let Some(drop_ty) = self.hidden_drop_offender(kind)
        {
            return Some(
                Diagnostic::of(
                    DiagnosticKind::EffectUnknownCallee,
                    format!(
                        "'{name}' is marked '@{attribute}' but it drops a value that may hold '{drop_ty}', whose Drop violates '@{attribute}'; borrow it or remove the attribute"
                    ),
                    span,
                )
                .with_help("borrow the parameter or remove the attribute"),
            );
        }
        let effect = forbidden(kind)
            .intersection(summary.effects)
            .iter()
            .next()?;
        let chain = self.effects.chain(function, effect);
        let (last, _) = *chain.last()?;
        let Some(Witness::Direct { why, .. }) = self.effects.witness(last, effect) else {
            return None;
        };
        let callee = shown(self.module, function);
        let mut diagnostic = if effect == Effect::Extern {
            Diagnostic::of(
                DiagnosticKind::EffectExternInAttribute,
                format!(
                    "'{name}' is marked '@{attribute}' but this call reaches the extern function {}, whose effects are not known; remove the call or the attribute",
                    shown(self.module, last)
                ),
                span,
            )
            .with_help("remove the call or the attribute")
        } else {
            let (what, help) = phrase(effect, why.code);
            let what = if why.code == "cycle" {
                format!("{what} (through {})", self.cycle(last))
            } else {
                what.to_owned()
            };
            Diagnostic::of(
                violation_kind(kind),
                format!("'{name}' is marked '@{attribute}' but this call reaches {callee}, which {what}; {help}"),
                span,
            )
            .with_help(help)
        };
        for pair in chain.windows(2).take(crate::diagnostic::MAX_RELATED - 1) {
            diagnostic = diagnostic.related(
                RelatedRole::ViaCall,
                format!("calls '{}'", shown(self.module, pair[1].0)),
                pair[0].1,
            );
        }
        Some(diagnostic)
    }
}

/// The diagnostics of the effect attributes: `E1031` for a summary that breaks one, `E1032` for
/// one that this compiler cannot check, and the `W1008` warnings.
pub fn validate(
    module: &CheckedModule,
    effects: Option<&FunctionEffects>,
    attributes: &[DeclaredAttribute],
) -> Validation {
    validate_trusted(module, effects, &BTreeMap::new(), attributes)
}

/// The attributes whose `@trusted` property some extern function of `module` states (or that the
/// compiler itself guarantees for an `extern view`: `no_alloc`, `no_copy`, `terminates`), and
/// which forbid `extern`: each needs its own summary (E15, D14, W24).
pub fn trusted_kinds(module: &CheckedModule) -> Vec<EffectKind> {
    let types = module.types();
    let mut has_inline = false;
    let mut has_nontrapping_inline = false;
    for function in &module.functions {
        if let TypedExprKind::HostCall(import, _) = &function.body.kind
            && import.reads_host_memory()
        {
            has_inline = true;
            if !inline_import_can_trap(import, &function.body.ty, &types) {
                has_nontrapping_inline = true;
            }
        }
    }
    EffectKind::ALL
        .into_iter()
        .filter(|kind| {
            forbidden(*kind).contains(Effect::Extern)
                && ((has_inline
                    && matches!(
                        kind,
                        EffectKind::NoAlloc | EffectKind::NoCopy | EffectKind::Terminates
                    ))
                    || (has_nontrapping_inline && *kind == EffectKind::NoTrap)
                    || module.functions.iter().any(|function| {
                        function
                            .origin
                            .trusted
                            .is_some_and(|bits| bits & trusted_property(*kind) != 0)
                    }))
        })
        .collect()
}

/// `validate` where the attributes of a kind in `trusted` are checked against that summary,
/// computed with the kind's `@trusted` property (E15).
pub fn validate_trusted(
    module: &CheckedModule,
    effects: Option<&FunctionEffects>,
    trusted: &BTreeMap<EffectKind, FunctionEffects>,
    attributes: &[DeclaredAttribute],
) -> Validation {
    let mut validation = Validation::default();
    let mut found: Vec<(Span, usize, EffectKind, Diagnostic)> = Vec::new();
    let empty = FunctionEffects {
        summaries: Vec::new(),
        computed: EffectSet::EMPTY,
        reached: Vec::new(),
        locals: Vec::new(),
        witnesses: Vec::new(),
        sites: Vec::new(),
        calls: Vec::new(),
        references: Vec::new(),
        cycle_targets: BTreeMap::new(),
        drops_param_spans: Vec::new(),
        empty: Summary::default(),
    };
    let base = effects.unwrap_or(&empty);
    let report_of = |kind: EffectKind| Report {
        module,
        effects: trusted.get(&kind).unwrap_or(base),
        attributes,
    };
    let mut unavailable = BTreeSet::new();
    for attribute in attributes {
        if !SUPPORTED.contains(attribute_effect(attribute.kind)) {
            unavailable.insert((
                attribute.module.clone(),
                attribute.function.clone(),
                attribute.kind,
            ));
            validation.errors.push(Diagnostic::of(
                DiagnosticKind::EffectAttributeUnavailable,
                format!(
                    "'@{}' cannot be checked by this compiler yet; remove it",
                    attribute.kind.name()
                ),
                attribute.span,
            ));
            continue;
        }
        if attribute.constant {
            validation.warnings.push(Diagnostic::of(
                DiagnosticKind::EffectAttributeOnConstDef,
                format!(
                    "a const def is evaluated at compile time; '@{}' only checks its run-time body",
                    attribute.kind.name()
                ),
                attribute.span,
            ));
        }
        let instantiated = module.functions.iter().any(|function| {
            function.module == attribute.module
                && function.name.split(".$mono.").next() == Some(attribute.function.as_str())
                && function.origin.asserts.contains(attribute.kind)
        });
        if !instantiated {
            validation.warnings.push(Diagnostic::of(
                DiagnosticKind::EffectAttributeUncheckedGeneric,
                format!(
                    "'@{}' on '{}.{}' is checked for each instantiation, and nothing instantiates it",
                    attribute.kind.name(),
                    attribute.module,
                    attribute.function
                ),
                attribute.span,
            ));
        }
    }
    if effects.is_some() {
        for (id, function) in module.functions.iter().enumerate() {
            for kind in function.origin.asserts.kinds() {
                let name = function.name.split(".$mono.").next().unwrap().to_owned();
                if unavailable.contains(&(function.module.clone(), name, kind)) {
                    continue;
                }
                if let Some(diagnostic) = report_of(kind).check(id, kind) {
                    found.push((diagnostic.span, id, kind, diagnostic));
                }
            }
        }
        for kind in EffectKind::ALL {
            let report = report_of(kind);
            report.call_sites(kind, &mut found);
            report.escapes(kind, &mut found);
        }
    }
    // One diagnostic per declaration and attribute: the first in source order, of any instance.
    found.sort_by_key(|(span, _, _, _)| position(*span));
    let mut seen = BTreeSet::new();
    for (_, id, kind, diagnostic) in found {
        if seen.insert((declared_name(&module.functions[id]), kind)) {
            validation.errors.push(diagnostic);
        }
    }
    validation
        .errors
        .sort_by_key(|diagnostic| position(diagnostic.span));
    validation
        .warnings
        .sort_by_key(|diagnostic| position(diagnostic.span));
    validation
}

/// Why an impure source makes a contract condition impure, in A19's words (`E1029`).
fn impurity_reason(effect: Effect, why: Why) -> String {
    let named = |text: &str| match why.builtin {
        Some(builtin) => format!("{text} ('{}')", builtin.name()),
        None => text.to_owned(),
    };
    match (effect, why.builtin) {
        (_, Some(Builtin::BenchNow | Builtin::BenchConsume | Builtin::GenSeed)) => {
            named("reads the clock, a random source, or a benchmark counter")
        }
        (_, Some(Builtin::AllocCounter)) => "reads allocation counters".into(),
        (Effect::Io | Effect::Os | Effect::Net, _) => named("reads or writes the outside world"),
        (Effect::Debug, _) => "prints debug output".into(),
        (Effect::Task, _) => named("starts or waits for a tzroutine or a parallel operation"),
        (Effect::Atomic | Effect::Rc, _) => named("uses shared mutable state"),
        (Effect::Gpu, _) => named("uses the GPU"),
        (Effect::UserDrop, _) => "holds a value whose type has a user Drop".into(),
        _ => "cannot be proven pure".into(),
    }
}

/// A21: the first impure source of the contract conditions of each function, as `E1033`
/// (`contract_impure`): a source of an effect that A19's `pure` forbids, a `dyn` dispatch, an
/// unresolved expression, or a call of a function value that is not a pure function type.
/// `roots` holds each function with its conditions and the span of their contract lines.
/// `templates` checks generic functions before specialization (`Options::templates`): what only
/// an instance resolves (a class method, a value that the analysis cannot follow) is left to the
/// check of each instance.
pub(crate) fn impurities(
    module: &CheckedModule,
    roots: &[(usize, Vec<(&TypedExpr, Span)>)],
    templates: bool,
) -> Result<Vec<(usize, Diagnostic)>, Diagnostic> {
    let count = module.functions.len();
    // E15: an extern function marked `@trusted pure` is as pure as a `pure def`.
    let options = Options {
        trusted: crate::syntax::trusted_property_bit("pure"),
        pure_values: true,
        templates,
        ..Options::new(Scope::All, EffectSet::PURE_FORBIDDEN)
    };
    let mut state = State {
        module,
        options,
        copy_sites: vec![Vec::new(); count],
        drops: BTreeMap::new(),
        hidden_drops: BTreeMap::new(),
        open: BTreeMap::new(),
        calls_itself: BTreeMap::new(),
        nodes: 0,
        limits: Limits::default(),
    };
    let mut scanned = Vec::new();
    let mut callees = Vec::new();
    for (function, conditions) in roots {
        let declaration = &module.functions[*function];
        for (condition, line) in conditions {
            let mut scan = Scan {
                state: &mut state,
                function: declaration,
                local: Local::default(),
                aliases: BTreeMap::new(),
                parameters: declaration
                    .parameters
                    .iter()
                    .enumerate()
                    .map(|(index, parameter)| (parameter.id, index))
                    .collect(),
                facts: None,
                staying: BTreeSet::new(),
                environment_copies: BTreeSet::new(),
                flag_locals: declaration
                    .parameters
                    .iter()
                    .filter(|parameter| {
                        crate::check::pure_rules::is_while_let_flag_local(parameter)
                    })
                    .map(|parameter| parameter.id)
                    .collect(),
                ignored_flag_calls: BTreeSet::new(),
            };
            scan.scan_root(condition)?;
            let local = scan.local;
            callees.extend(local.edges.iter().map(|(callee, _, _)| *callee));
            scanned.push((*function, *line, local));
        }
    }
    // PB20: the conditions of every function and instance of the program share the node limit.
    crate::package_summary::note(crate::package_summary::Counter::EffectNodes, state.nodes);
    let summaries = summarize_from(module, options, &callees)?;
    let mut found = Vec::new();
    for (function, line, local) in scanned {
        let declaration = &module.functions[function];
        let mut candidates: Vec<(Span, String)> = Vec::new();
        for index in 0..BITS {
            if !local.bits.contains(index) {
                continue;
            }
            let Some((span, why)) = local.first[index] else {
                continue;
            };
            let reason = if index < Effect::ALL.len() {
                let effect = Effect::ALL[index];
                if !EffectSet::PURE_FORBIDDEN.contains(effect) {
                    continue;
                }
                impurity_reason(effect, why)
            } else if index == DYN {
                "uses dyn dispatch".into()
            } else if templates {
                continue;
            } else {
                "cannot be proven pure".into()
            };
            candidates.push((span, reason));
        }
        // A function value that the condition calls must be a pure function type.
        for (index, parameter) in declaration.parameters.iter().enumerate() {
            if index < PARAMETER_BITS
                && local.param_calls & (1 << index) != 0
                && parameter.ty.function_purity() != Some(true)
            {
                candidates.push((parameter.span, "cannot be proven pure".into()));
            }
        }
        for site in &local.calls {
            let calls_params = summaries.summary(site.callee).calls_params;
            let open = (0..PARAMETER_BITS)
                .filter(|index| calls_params & (1 << index) != 0)
                .any(|index| match site.arguments.get(index) {
                    Some(Arg::Param(parameter)) => declaration
                        .parameters
                        .get(*parameter)
                        .is_none_or(|parameter| parameter.ty.function_purity() != Some(true)),
                    Some(Arg::Unknown) => !templates,
                    Some(Arg::Known(_)) | None => false,
                });
            if open {
                candidates.push((site.span, "cannot be proven pure".into()));
            }
        }
        for &(callee, span, _) in &local.edges {
            let summary = summaries.summary(callee);
            let impure = summary.effects.intersection(EffectSet::PURE_FORBIDDEN);
            if let Some(effect) = impure.iter().next() {
                let chain = summaries.chain(callee, effect);
                let Some(&(last, _)) = chain.last() else {
                    continue;
                };
                let why = match summaries.witness(last, effect) {
                    Some(Witness::Direct { why, .. }) => *why,
                    _ => why_unknown(),
                };
                let mut reason = impurity_reason(effect, why);
                if effect == Effect::Extern {
                    reason = format!("calls the extern function {}", shown(module, last));
                }
                // A lambda of the condition: the source inside it; another function: the call.
                let outside = chain
                    .iter()
                    .position(|&(id, _)| !in_family(module, id, function));
                let at = match outside {
                    None => chain.last().map_or(span, |(_, at)| *at),
                    Some(0) => span,
                    Some(index) => chain[index - 1].1,
                };
                let names: Vec<String> = chain
                    .iter()
                    .skip(outside.unwrap_or(chain.len()))
                    .filter(|(id, _)| !module.functions[*id].module.starts_with('$'))
                    .map(|(id, _)| shown(module, *id))
                    .collect();
                if !names.is_empty() {
                    let mut text = names[..names.len().min(4)].join(" -> ");
                    if names.len() > 4 {
                        text.push_str(" -> ...");
                    }
                    reason.push_str(&format!(" (through {text})"));
                }
                candidates.push((at, reason));
            } else if summary.unknown.is_some() && !templates {
                candidates.push((span, "cannot be proven pure".into()));
            }
        }
        if let Some((span, reason)) = candidates
            .into_iter()
            .min_by_key(|(span, _)| position(*span))
        {
            found.push((
                function,
                Diagnostic::of(
                    DiagnosticKind::ContractImpure,
                    format!(
                        "a contract must be pure: it {reason}; call only pure functions in a contract"
                    ),
                    span,
                )
                .related(RelatedRole::RequiredBy, "required by this contract line", line),
            ));
        }
    }
    found.sort_by_key(|(_, diagnostic)| position(diagnostic.span));
    Ok(found)
}

fn why_unknown() -> Why {
    why("unresolved")
}

/// Effects forbidden in `f` for `Array.map f xs |> Array.fold g init` fusion (PR43): `f` runs in
/// the exact `0 ..< len` forward order so `Trap` and `Diverge` in `f` are preserved, while any
/// observable side effect (`PURE_FORBIDDEN`) is forbidden.
pub(crate) const FUSION_FORBIDDEN_MAP: EffectSet = EffectSet::PURE_FORBIDDEN;

/// Effects forbidden in `g` (and reordered `init` / capture expressions) for `map -> fold` fusion
/// (PR43): `g` must be side-effect-free, non-allocating, non-trapping, and terminating so earlier
/// iterations of `g` cannot allocate, trap, diverge, or be observed if a later `f(xs[k])` traps.
pub(crate) const FUSION_FORBIDDEN_FOLD: EffectSet =
    EffectSet::PURE_FORBIDDEN.union(EffectSet::of(&[
        Effect::Alloc,
        Effect::Trap,
        Effect::Diverge,
    ]));

#[derive(Clone, Debug)]
pub(crate) struct FusionEffects {
    summaries: Vec<Summary>,
    complete: bool,
    wasm_limited_heap: bool,
    wasm32: Option<bool>,
}

#[derive(Clone)]
enum ResolvedCallee<'a> {
    Direct(usize, Vec<&'a TypedExpr>),
    ContainerElement(usize),
}

impl FusionEffects {
    pub(crate) fn of_target(module: &CheckedModule, wasm_limited_heap: bool, wasm32: bool) -> Self {
        let wasm32 = Some(wasm32);
        let options = Options {
            wasm_limited_heap,
            wasm32,
            ..Options::new(Scope::All, FUSION_FORBIDDEN_FOLD)
        };
        match summarize_with(module, options, Limits::DEFAULT) {
            Ok(fe) => Self {
                summaries: fe.summaries,
                complete: true,
                wasm_limited_heap,
                wasm32,
            },
            Err(_) => Self {
                summaries: Vec::new(),
                complete: false,
                wasm_limited_heap,
                wasm32,
            },
        }
    }

    fn reaches_mut_ref(ty: &Type, types: &TypeContext<'_>) -> bool {
        types.reaches(ty, |part| matches!(part, Type::Reference(_, true)))
    }

    fn has_foreign_release(ty: &Type, types: &TypeContext<'_>) -> bool {
        !types.stored_all(ty, |part| {
            !part.is_objc_object()
                && !part.is_com_interface()
                && !part.is_objc_block(types)
                && part.objc_weak_target(types).is_none()
        })
    }

    pub(crate) fn expr_disjoint_from(
        &self,
        module: &CheckedModule,
        expr: &TypedExpr,
        forbidden: EffectSet,
        outer_aliases: &BTreeMap<usize, &TypedExpr>,
    ) -> bool {
        if !self.complete {
            return false;
        }
        self.expr_disjoint_with_env(
            module,
            expr,
            forbidden,
            outer_aliases,
            &BTreeMap::new(),
            &mut BTreeSet::new(),
        )
    }

    fn function_disjoint_from(
        &self,
        module: &CheckedModule,
        fn_id: usize,
        supplied_captures: &[&TypedExpr],
        forbidden: EffectSet,
        outer_aliases: &BTreeMap<usize, &TypedExpr>,
        active_fns: &mut BTreeSet<usize>,
    ) -> bool {
        if !self.complete || active_fns.len() > 16 {
            return false;
        }
        let Some(func) = module.functions.get(fn_id) else {
            return false;
        };
        let types = module.types();
        if func
            .parameters
            .iter()
            .any(|p| Self::reaches_mut_ref(&p.ty, &types))
        {
            return false;
        }
        if !module.user_drops.is_empty()
            && forbidden.contains(Effect::UserDrop)
            && func.parameters.iter().any(|p| p.ty.has_user_drop(&types))
        {
            return false;
        }
        if !active_fns.insert(fn_id) {
            return !forbidden.contains(Effect::Diverge);
        }
        let summary = &self.summaries[fn_id];
        let effective_unknown = summary
            .unknown
            .filter(|unknown| !matches!(unknown, Unknown::HiddenDrop));
        if effective_unknown.is_none() && summary.calls_params == 0 {
            active_fns.remove(&fn_id);
            return !summary.effects.intersects(forbidden);
        }
        if forbidden.contains(Effect::Diverge) && summary.effects.contains(Effect::Diverge) {
            active_fns.remove(&fn_id);
            return false;
        }
        if matches!(func.body.kind, TypedExprKind::HostCall(..)) {
            active_fns.remove(&fn_id);
            return false;
        }
        let mut param_env = BTreeMap::new();
        for (param, &arg) in func.parameters.iter().zip(supplied_captures.iter()) {
            if !param.mutable && !matches!(arg.kind, TypedExprKind::Local(id) if id == param.id) {
                param_env.insert(param.id, arg);
            }
        }
        let ok = self.expr_disjoint_with_env(
            module,
            &func.body,
            forbidden,
            outer_aliases,
            &param_env,
            active_fns,
        );
        active_fns.remove(&fn_id);
        ok
    }

    fn resolve_callees<'a>(
        &self,
        module: &'a CheckedModule,
        callee: &'a TypedExpr,
        outer_aliases: &BTreeMap<usize, &'a TypedExpr>,
        param_env: &BTreeMap<usize, &'a TypedExpr>,
        inner_aliases: &BTreeMap<usize, &'a TypedExpr>,
    ) -> Option<Vec<ResolvedCallee<'a>>> {
        use TypedExprKind as K;
        let mut pending: Vec<(&'a TypedExpr, bool)> = vec![(callee, false)];
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        let mut steps = 0usize;
        while let Some((cur, from_container)) = pending.pop() {
            steps += 1;
            if steps > 128 {
                return None;
            }
            match &cur.kind {
                K::Function(FunctionRef::User(id)) => {
                    if from_container {
                        out.push(ResolvedCallee::ContainerElement(*id));
                    } else {
                        out.push(ResolvedCallee::Direct(*id, Vec::new()));
                    }
                }
                K::Closure(id, captures) => {
                    if from_container {
                        out.push(ResolvedCallee::ContainerElement(*id));
                    } else {
                        out.push(ResolvedCallee::Direct(*id, captures.iter().collect()));
                    }
                }
                K::Call(inner, bound)
                    if !from_container
                        && matches!(&inner.ty, Type::Function(params, _) if bound.len() < params.len()) =>
                {
                    match &inner.kind {
                        K::Function(FunctionRef::User(id)) => {
                            out.push(ResolvedCallee::Direct(*id, bound.iter().collect()));
                        }
                        K::Closure(id, captures) => {
                            out.push(ResolvedCallee::Direct(
                                *id,
                                captures.iter().chain(bound.iter()).collect(),
                            ));
                        }
                        _ => return None,
                    }
                }
                K::Local(id) if !from_container => {
                    if !seen.insert(*id) {
                        return None;
                    }
                    if let Some(&alias) = inner_aliases
                        .get(id)
                        .or_else(|| param_env.get(id))
                        .or_else(|| outer_aliases.get(id))
                    {
                        pending.push((alias, false));
                    } else {
                        return None;
                    }
                }
                K::Borrow(inner, false)
                | K::BorrowOperand(inner)
                | K::Dereference(inner)
                | K::ReferenceOperand(inner)
                | K::Cast(inner) => pending.push((inner, from_container)),
                K::Block { result, .. } => pending.push((result, from_container)),
                K::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    pending.push((then_branch, from_container));
                    pending.push((else_branch, from_container));
                }
                K::Match(m) => {
                    for arm in &m.arms {
                        pending.push((&arm.body, from_container));
                    }
                }
                K::Index(container, _) | K::Field(container, _) if !from_container => {
                    let mut c = container.as_ref();
                    let mut c_seen = BTreeSet::new();
                    loop {
                        match &c.kind {
                            K::Local(id) => {
                                if !c_seen.insert(*id) {
                                    return None;
                                }
                                c = inner_aliases
                                    .get(id)
                                    .or_else(|| param_env.get(id))
                                    .or_else(|| outer_aliases.get(id))
                                    .copied()?;
                            }
                            K::Borrow(inner, false)
                            | K::BorrowOperand(inner)
                            | K::Dereference(inner)
                            | K::ReferenceOperand(inner)
                            | K::Cast(inner)
                            | K::Block { result: inner, .. } => c = inner,
                            K::Array(elems) | K::List(elems) | K::Tuple(elems) => {
                                for elem in elems {
                                    pending.push((elem, true));
                                }
                                break;
                            }
                            K::Record(fields) => {
                                for (_, val) in fields {
                                    pending.push((val, true));
                                }
                                break;
                            }
                            K::NewArray(_, init) | K::NewList(_, init) => {
                                let (init_id, init_bound) = match &init.kind {
                                    K::Function(FunctionRef::User(id)) => (*id, 0usize),
                                    K::Closure(id, caps) => (*id, caps.len()),
                                    K::Call(inner, bound) => match &inner.kind {
                                        K::Function(FunctionRef::User(id)) => (*id, bound.len()),
                                        K::Closure(id, caps) => (*id, caps.len() + bound.len()),
                                        _ => return None,
                                    },
                                    _ => return None,
                                };
                                let init_fn = module.functions.get(init_id)?;
                                if init_fn.parameters.len() > init_bound + 1 {
                                    out.push(ResolvedCallee::ContainerElement(init_id));
                                } else {
                                    pending.push((&init_fn.body, true));
                                }
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                _ => return None,
            }
        }
        (!out.is_empty()).then_some(out)
    }

    fn expr_disjoint_with_env<'a>(
        &self,
        module: &'a CheckedModule,
        root: &'a TypedExpr,
        forbidden: EffectSet,
        outer_aliases: &BTreeMap<usize, &'a TypedExpr>,
        param_env: &BTreeMap<usize, &'a TypedExpr>,
        active_fns: &mut BTreeSet<usize>,
    ) -> bool {
        use TypedExprKind as K;
        let types = module.types();
        let check_user_drops =
            !module.user_drops.is_empty() && forbidden.contains(Effect::UserDrop);
        let check_foreign = forbidden.contains(Effect::Extern)
            && (module.objc.has_objects()
                || module.com.has_interfaces()
                || module.records.iter().rev().any(|record| {
                    record.origin == ModuleOrigin::Std
                        && matches!(record.name.as_str(), "ObjC.Weak" | "ObjC.Block")
                }));
        let mut inner_aliases: BTreeMap<usize, &'a TypedExpr> = BTreeMap::new();
        let mut local_decls = BTreeSet::new();
        let mut stack = vec![root];
        let mut visited_nodes = 0usize;
        while let Some(expr) = stack.pop() {
            visited_nodes += 1;
            if visited_nodes > 4096 {
                return false;
            }
            if check_user_drops && expr.ty.has_user_drop(&types) {
                return false;
            }
            if check_foreign
                && matches!(expr.kind, K::Call(..) | K::HostCall(..))
                && Self::has_foreign_release(&expr.ty, &types)
            {
                return false;
            }
            let check_resolved_call = |callee: &'a TypedExpr,
                                       call_args: &[&'a TypedExpr],
                                       inner_aliases: &BTreeMap<usize, &'a TypedExpr>,
                                       active_fns: &mut BTreeSet<usize>|
             -> bool {
                let Some(targets) =
                    self.resolve_callees(module, callee, outer_aliases, param_env, inner_aliases)
                else {
                    return false;
                };
                for target in targets {
                    match target {
                        ResolvedCallee::ContainerElement(id) => {
                            let Some(func) = module.functions.get(id) else {
                                return false;
                            };
                            if func
                                .parameters
                                .iter()
                                .any(|p| Self::reaches_mut_ref(&p.ty, &types))
                            {
                                return false;
                            }
                            let s = &self.summaries[id];
                            if s.unknown.is_some()
                                || s.calls_params != 0
                                || s.effects.intersects(forbidden)
                            {
                                return false;
                            }
                        }
                        ResolvedCallee::Direct(id, mut bound) => {
                            bound.extend(call_args.iter().copied());
                            if !self.function_disjoint_from(
                                module,
                                id,
                                &bound,
                                forbidden,
                                outer_aliases,
                                active_fns,
                            ) {
                                return false;
                            }
                        }
                    }
                }
                true
            };
            match &expr.kind {
                K::Int(_)
                | K::Float(_)
                | K::Rational(_)
                | K::Bool(_)
                | K::ConstParam(_)
                | K::Unit
                | K::Static(_)
                | K::Local(_)
                | K::Function(FunctionRef::User(_))
                | K::String(_)
                | K::ByteString(_) => {}
                K::Function(FunctionRef::Builtin(inst)) => {
                    let bf = builtin_facts(inst.builtin);
                    if bf.dynamic || bf.callbacks {
                        return false;
                    }
                    if let Some(eff) = bf.effect
                        && forbidden.contains(eff)
                    {
                        return false;
                    }
                    if bf.trap && bf.exempt_trap.is_none() && forbidden.contains(Effect::Trap) {
                        return false;
                    }
                    if bf.diverge && forbidden.contains(Effect::Diverge) {
                        return false;
                    }
                }
                K::Closure(id, captures) => {
                    let Some(func) = module.functions.get(*id) else {
                        return false;
                    };
                    if func.is_once {
                        return false;
                    }
                    stack.extend(captures.iter());
                }
                K::Unary(_, operand) => stack.push(operand),
                K::Binary(op, left, right) => {
                    let integer = matches!(expr.ty, Type::Integer(..));
                    match op {
                        BinaryOp::Add
                            if expr.ty.is_string()
                                && (forbidden.contains(Effect::Alloc)
                                    || forbidden.contains(Effect::Trap)) =>
                        {
                            return false;
                        }
                        BinaryOp::Add
                        | BinaryOp::Subtract
                        | BinaryOp::Multiply
                        | BinaryOp::Divide
                        | BinaryOp::Remainder
                            if expr.ty.is_rational() && forbidden.contains(Effect::Trap) =>
                        {
                            return false;
                        }
                        BinaryOp::Divide | BinaryOp::Remainder
                            if (integer || expr.ty.is_fixed_point())
                                && forbidden.contains(Effect::Trap) =>
                        {
                            let safe = match (&right.kind, &right.ty) {
                                (K::Int(v), Type::Integer(bits, signed)) => {
                                    *v != 0
                                        && (!*signed
                                            || *v != (u128::MAX >> (128 - u32::from(*bits))))
                                }
                                (K::Int(v), Type::FixedPoint(bits, _)) => {
                                    *v != 0
                                        && (*op == BinaryOp::Divide
                                            || *v != (u128::MAX >> (128 - u32::from(*bits))))
                                }
                                _ => false,
                            };
                            if !safe {
                                return false;
                            }
                        }
                        BinaryOp::Power if integer && forbidden.contains(Effect::Trap) => {
                            let safe = match (&right.kind, &expr.ty) {
                                (_, Type::Integer(_, false)) => true,
                                (K::Int(v), Type::Integer(bits, true)) => {
                                    *v < (1u128 << (bits - 1))
                                }
                                _ => false,
                            };
                            if !safe {
                                return false;
                            }
                        }
                        _ => {}
                    }
                    if *op == BinaryOp::Pipe {
                        let arg_ref = left.as_ref();
                        if !check_resolved_call(
                            right,
                            std::slice::from_ref(&arg_ref),
                            &inner_aliases,
                            active_fns,
                        ) {
                            return false;
                        }
                    }
                    stack.push(right);
                    stack.push(left);
                }
                K::Call(callee, args) => {
                    if let K::Function(FunctionRef::Builtin(inst)) = &callee.kind {
                        if inst.builtin == Builtin::WasmHeapFits
                            && args.len() == 1
                            && is_safe_heap_fits_count(
                                module,
                                &args[0],
                                inst.types.first(),
                                self.wasm_limited_heap,
                                self.wasm32,
                                &|id| {
                                    inner_aliases
                                        .get(&id)
                                        .or_else(|| param_env.get(&id))
                                        .or_else(|| outer_aliases.get(&id))
                                        .copied()
                                },
                                0,
                            )
                        {
                            stack.push(&args[0]);
                            continue;
                        }
                        let bf = builtin_facts(inst.builtin);
                        if bf.dynamic || bf.callbacks {
                            return false;
                        }
                        if let Some(eff) = bf.effect
                            && forbidden.contains(eff)
                        {
                            return false;
                        }
                        if bf.trap && bf.exempt_trap.is_none() && forbidden.contains(Effect::Trap) {
                            return false;
                        }
                        if bf.diverge && forbidden.contains(Effect::Diverge) {
                            return false;
                        }
                    } else {
                        let arg_refs: Vec<&TypedExpr> = args.iter().collect();
                        if !check_resolved_call(callee, &arg_refs, &inner_aliases, active_fns) {
                            return false;
                        }
                    }
                    stack.extend(args.iter());
                    stack.push(callee);
                }
                K::Block { bindings, result } => {
                    for (local, init) in bindings {
                        local_decls.insert(local.id);
                        if !local.mutable {
                            inner_aliases.insert(local.id, init);
                        }
                    }
                    stack.push(result);
                    for (_, init) in bindings.iter().rev() {
                        stack.push(init);
                    }
                }
                K::If {
                    condition,
                    then_branch,
                    else_branch,
                } => {
                    stack.push(else_branch);
                    stack.push(then_branch);
                    stack.push(condition);
                }
                K::Match(m) => {
                    local_decls.insert(m.local.id);
                    for arm in m.arms.iter().rev() {
                        for alt in &arm.alternatives {
                            for (b, _) in &alt.bindings {
                                local_decls.insert(b.id);
                            }
                        }
                        stack.push(&arm.body);
                        if let Some(g) = &arm.guard {
                            stack.push(g);
                        }
                        for alt in arm.alternatives.iter().rev() {
                            for (_, v) in alt.bindings.iter().rev() {
                                stack.push(v);
                            }
                            for step in alt.steps.iter().rev() {
                                stack.push(step.expression());
                            }
                        }
                    }
                    stack.push(&m.value);
                }
                K::Index(array, index) => {
                    if forbidden.contains(Effect::Trap) {
                        let safe_fixed = matches!(
                            (&array.ty, &index.kind),
                            (Type::FixedArray(_, len), K::Int(v))
                                if matches!(len.as_ref(), Type::Length(n) if *v < u128::from(*n))
                        );
                        if !safe_fixed {
                            return false;
                        }
                    }
                    stack.push(index);
                    stack.push(array);
                }
                K::Slice { value, start, end } => {
                    if forbidden.contains(Effect::Trap) && (start.is_some() || end.is_some()) {
                        return false;
                    }
                    if let Some(e) = end {
                        stack.push(e);
                    }
                    if let Some(s) = start {
                        stack.push(s);
                    }
                    stack.push(value);
                }
                K::Assign(place, value) => {
                    let mut root_place = place.as_ref();
                    while let K::Field(inner, _) | K::Index(inner, _) = &root_place.kind {
                        root_place = inner;
                    }
                    let K::Local(id) = root_place.kind else {
                        return false;
                    };
                    if !local_decls.contains(&id) {
                        return false;
                    }
                    stack.push(value);
                    stack.push(place);
                }
                K::Borrow(inner, mutable) => {
                    if *mutable {
                        let mut root_place = inner.as_ref();
                        while let K::Field(p, _) | K::Index(p, _) = &root_place.kind {
                            root_place = p;
                        }
                        let K::Local(id) = root_place.kind else {
                            return false;
                        };
                        if !local_decls.contains(&id) {
                            return false;
                        }
                    }
                    stack.push(inner);
                }
                K::BorrowOperand(inner)
                | K::Dereference(inner)
                | K::ReferenceOperand(inner)
                | K::Cast(inner)
                | K::SaturatingIndex(inner)
                | K::Length(inner)
                | K::StringLength(inner)
                | K::UnionTag(inner)
                | K::UnionPayload { value: inner, .. }
                | K::Field(inner, _)
                // Control-flow exits are checked syntactically by `src/fusion_law.rs` (GA73).
                | K::Return(inner) => stack.push(inner),
                K::Tuple(elems) | K::Array(elems) | K::List(elems) => stack.extend(elems.iter()),
                K::Record(fields) => stack.extend(fields.iter().map(|(_, v)| v)),
                K::RecordUpdate { base, fields } => {
                    stack.extend(fields.iter().map(|(_, v)| v));
                    stack.push(base);
                }
                K::Construct { payload, .. } => {
                    if let Some(p) = payload {
                        stack.push(p);
                    }
                }
                K::StructuralCompare(_, args) | K::StructuralHash(args) => {
                    stack.extend(args.iter());
                }
                K::StructuralDisplay(args) => {
                    if forbidden.contains(Effect::Alloc) {
                        return false;
                    }
                    stack.extend(args.iter());
                }
                K::Interpolated(interp) => {
                    if forbidden.contains(Effect::Alloc) {
                        return false;
                    }
                    for hole in &interp.holes {
                        stack.push(&hole.operand);
                    }
                }
                K::ForEach(fe) => {
                    local_decls.insert(fe.local.id);
                    stack.push(&fe.body);
                    stack.push(&fe.source);
                }
                K::ForRange(fr) => {
                    if forbidden.contains(Effect::Trap)
                        && !matches!(fr.step.kind, K::Int(v) if v != 0)
                    {
                        return false;
                    }
                    local_decls.insert(fr.local.id);
                    stack.push(&fr.body);
                    stack.push(&fr.step);
                    stack.push(&fr.finish);
                    stack.push(&fr.start);
                }
                K::While { condition, body } => {
                    if forbidden.contains(Effect::Diverge) {
                        return false;
                    }
                    stack.push(body);
                    stack.push(condition);
                }
                // Loop exits are checked syntactically by `src/fusion_law.rs` (GA73).
                K::Break | K::Continue => {}
                K::NewArray(length, initializer) | K::NewList(length, initializer) => {
                    if forbidden.contains(Effect::Alloc) {
                        return false;
                    }
                    if forbidden.contains(Effect::Trap) {
                        let non_negative = matches!(length.kind, K::Length(_) | K::StringLength(_))
                            || matches!(length.kind, K::Int(value) if value < 1 << 63);
                        if !non_negative {
                            return false;
                        }
                    }
                    if !check_resolved_call(initializer, &[], &inner_aliases, active_fns) {
                        return false;
                    }
                    stack.push(length);
                    stack.push(initializer);
                }
                K::Checked(_) | K::Reraise => {
                    if forbidden.contains(Effect::Trap) {
                        return false;
                    }
                    for child in expr.children() {
                        stack.push(child);
                    }
                }
                _ => return false,
            }
        }
        true
    }
}

fn is_safe_heap_fits_count<'a>(
    module: &'a CheckedModule,
    expr: &'a TypedExpr,
    checked_elem: Option<&Type>,
    wasm_limited_heap: bool,
    wasm32: Option<bool>,
    lookup: &impl Fn(usize) -> Option<&'a TypedExpr>,
    depth: usize,
) -> bool {
    use TypedExprKind as K;
    if depth >= 8 {
        return false;
    }
    let Some(checked_elem) = checked_elem else {
        return false;
    };
    let checked_stride = match wasm32 {
        Some(w32) => crate::llvm::target_storage_layout(checked_elem, module, w32).0,
        None => crate::llvm::layout_bound(checked_elem, module, false).0,
    }
    .max(1) as u128;
    // Under `wasm_limited_heap`, `--wasm-max-memory` may lower the limit after lowering, so only
    // empty requests (`0`) are proven safe without knowing the configured limit.
    let byte_limit = if wasm_limited_heap {
        0u128
    } else {
        i64::MAX as u128
    };
    let source_elem_stride = |src_elem: &Type| match wasm32 {
        Some(w32) => crate::llvm::target_storage_layout(src_elem, module, w32).0,
        None => crate::llvm::layout_bound(src_elem, module, true).0,
    };
    match &expr.kind {
        K::Int(value) => value
            .checked_mul(checked_stride)
            .is_some_and(|bytes| bytes <= byte_limit),
        K::StringLength(_) => checked_stride == 1,
        K::Length(inner) => {
            let mut ty = &inner.ty;
            while let Type::Reference(next, _) = ty {
                ty = next;
            }
            match ty {
                Type::Array(elem) | Type::List(elem) | Type::FixedArray(elem, _) => {
                    let s = source_elem_stride(elem);
                    s > 0 && checked_stride <= s as u128
                }
                _ => false,
            }
        }
        K::Call(callee, args)
            if args.len() == 1
                && crate::kg::sites::called_builtin(module, callee) == Some(Builtin::VecLength) =>
        {
            let mut ty = &args[0].ty;
            while let Type::Reference(next, _) = ty {
                ty = next;
            }
            match ty {
                Type::Vec(elem) => {
                    let s = source_elem_stride(elem);
                    s > 0 && checked_stride <= s as u128
                }
                _ => false,
            }
        }
        K::Binary(BinaryOp::Add, left, right) => match (&left.kind, &right.kind) {
            (K::Int(a), K::Int(b)) => a
                .checked_add(*b)
                .and_then(|n| n.checked_mul(checked_stride))
                .is_some_and(|bytes| bytes <= byte_limit),
            (_, K::Int(v)) => {
                (*v == 0
                    || (!wasm_limited_heap
                        && v.checked_mul(checked_stride)
                            .is_some_and(|extra| extra <= 16)))
                    && is_safe_heap_fits_count(
                        module,
                        left,
                        Some(checked_elem),
                        wasm_limited_heap,
                        wasm32,
                        lookup,
                        depth + 1,
                    )
            }
            (K::Int(v), _) => {
                (*v == 0
                    || (!wasm_limited_heap
                        && v.checked_mul(checked_stride)
                            .is_some_and(|extra| extra <= 16)))
                    && is_safe_heap_fits_count(
                        module,
                        right,
                        Some(checked_elem),
                        wasm_limited_heap,
                        wasm32,
                        lookup,
                        depth + 1,
                    )
            }
            _ => false,
        },
        K::Local(id) => lookup(*id).is_some_and(|bound| {
            is_safe_heap_fits_count(
                module,
                bound,
                Some(checked_elem),
                wasm_limited_heap,
                wasm32,
                lookup,
                depth + 1,
            )
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(predicate: impl Fn(BuiltinFacts) -> bool) -> usize {
        Builtin::ALL
            .iter()
            .filter(|builtin| predicate(builtin_facts(**builtin)))
            .count()
    }

    #[test]
    fn effect_names_are_sorted_and_round_trip() {
        assert_eq!(Effect::ALL.len(), 16);
        let names: Vec<_> = Effect::ALL.iter().map(|effect| effect.name()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);
        for effect in Effect::ALL {
            assert_eq!(Effect::from_name(effect.name()), Some(effect));
            assert_eq!(effect as usize, bit(effect));
        }
        assert_eq!(Effect::from_name("pure"), None);
        assert_eq!(EffectSet::ALL.iter().count(), 16);
        assert_eq!(EffectSet::ALL.names(), names);
    }

    #[test]
    fn pure_forbidden_has_ten_effects() {
        assert_eq!(EffectSet::PURE_FORBIDDEN.iter().count(), 10);
        for effect in [
            Effect::Alloc,
            Effect::Copy,
            Effect::Diverge,
            Effect::MainThread,
            Effect::Pinned,
            Effect::Trap,
        ] {
            assert!(!EffectSet::PURE_FORBIDDEN.contains(effect));
        }
    }

    #[test]
    fn attributes_forbid_their_effect() {
        for kind in EffectKind::ALL {
            assert!(forbidden(kind).contains(attribute_effect(kind)));
            assert_eq!(
                forbidden(kind).contains(Effect::Extern),
                kind != EffectKind::NoCopy
            );
        }
    }

    /// Every built-in function is classified once in `builtin_facts`, and A19 purity and Level B
    /// KG facts derive consistently from it without brittle total-count pins.
    #[test]
    fn every_builtin_has_a_verdict() {
        let mut names = BTreeSet::new();
        for &builtin in Builtin::ALL {
            assert!(
                names.insert(builtin.name()),
                "duplicate Builtin::ALL entry '{}'",
                builtin.name()
            );
            let facts = builtin_facts(builtin);
            if let Some(effect) = facts.effect {
                assert!(
                    EffectSet::PURE_FORBIDDEN.contains(effect),
                    "{builtin:?} carries non-impure direct effect {effect:?}"
                );
            }
            assert_eq!(
                facts.effect.is_some() || facts.dynamic,
                super::super::pure_rules::builtin_impure(builtin),
                "{builtin:?}"
            );
            assert_eq!(
                facts.effect.map(Effect::name),
                crate::kg::effects::builtin_effect(builtin),
                "{builtin:?}"
            );
            assert!(
                !(facts.trap && facts.exempt_trap.is_some()),
                "{builtin:?} both traps and is exempt"
            );
        }
        let impure = count(|facts| facts.effect.is_some() || facts.dynamic);
        let pure = count(|facts| facts.effect.is_none() && !facts.dynamic);
        assert_eq!(impure + pure, Builtin::ALL.len());
    }

    #[test]
    fn builtin_effect_invariants_hold() {
        let by = |effect| count(|facts| facts.effect == Some(effect));
        for effect in [
            Effect::Io,
            Effect::Os,
            Effect::Net,
            Effect::Task,
            Effect::Atomic,
            Effect::Rc,
            Effect::Debug,
            Effect::Gpu,
            Effect::Extern,
        ] {
            assert!(by(effect) > 0, "expected built-ins with effect {effect:?}");
        }
        assert_eq!(count(|facts| facts.dynamic), 1);
        assert!(builtin_facts(Builtin::CloneString).alloc);
        assert!(builtin_facts(Builtin::Assert).trap);
        assert!(builtin_facts(Builtin::VecGet).exempt_trap.is_some());
        assert!(builtin_facts(Builtin::ChannelRecv).diverge);
        assert!(builtin_facts(Builtin::ListMap).callbacks);
    }

    fn checked(source: &str) -> CheckedModule {
        crate::analyze(source).unwrap_or_else(|error| panic!("{}: {}", error.code, error.message))
    }

    #[test]
    fn honors_the_exact_limits() {
        let module = checked(
            "def a :: i64 -> i64 = \\n -> n + 1\ndef b :: i64 -> i64 = \\n -> a n * 2\n\
             def c :: i64 -> i64 = \\n -> b n - a n\n@no_copy\ndef d :: i64 -> i64 = \\n -> c n\n\
             def main :: unit -> i32 = \\() -> 0\n",
        );
        let options = Options::new(Scope::Reachable, EffectSet::ALL);
        let reached = summarize(&module, options).unwrap();
        let functions = (0..module.functions.len())
            .filter(|&id| reached.reached(id))
            .count();
        let nodes: usize = 4 + 9 + 2;
        let exact = Limits {
            functions,
            nodes: usize::MAX,
        };
        assert!(summarize_with(&module, options, exact).is_ok());
        let error = summarize_with(
            &module,
            options,
            Limits {
                functions: functions - 1,
                nodes: usize::MAX,
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "E1017");
        assert_eq!(error.kind, Some("effect_summary_limit"));
        let total = {
            let mut low = 1;
            let mut high = 1 << 20;
            while low < high {
                let middle = (low + high) / 2;
                let limits = Limits {
                    functions: usize::MAX,
                    nodes: middle,
                };
                if summarize_with(&module, options, limits).is_ok() {
                    high = middle;
                } else {
                    low = middle + 1;
                }
            }
            low
        };
        assert!(total >= nodes);
        assert!(
            summarize_with(
                &module,
                options,
                Limits {
                    functions: usize::MAX,
                    nodes: total
                }
            )
            .is_ok()
        );
        assert!(
            summarize_with(
                &module,
                options,
                Limits {
                    functions: usize::MAX,
                    nodes: total - 1
                }
            )
            .is_err()
        );
    }

    #[test]
    fn no_attribute_means_no_summary_work() {
        let module =
            checked("def f :: i64 -> i64 = \\n -> n + 1\ndef main :: unit -> i32 = \\() -> 0\n");
        assert!(!needed(&module));
        assert!(module.effects.is_none());
        let empty = summarize(&module, Options::checking(&module)).unwrap();
        assert!((0..module.functions.len()).all(|id| !empty.reached(id)));
    }

    #[test]
    fn components_put_callees_first() {
        let graph: BTreeMap<usize, Vec<usize>> =
            BTreeMap::from([(0, vec![1]), (1, vec![2]), (2, vec![1, 3]), (3, vec![])]);
        assert_eq!(components(&graph), vec![vec![3], vec![1, 2], vec![0]]);
    }
}
