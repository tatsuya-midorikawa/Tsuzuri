use super::*;

/// A type in a builtin's scheme. Project-specific types are named through
/// `Std` and resolved against each program's standard library (GUIDE D-07).
#[derive(Clone, Debug)]
pub enum BuiltinType {
    Var(&'static str),
    /// A primitive type; never a project id.
    Concrete(Type),
    /// A std-origin record or union by module and name, such as `Maybe<'a>`.
    Std {
        module: &'static str,
        name: &'static str,
        args: Vec<BuiltinType>,
    },
    Array(Box<BuiltinType>),
    /// The `[T..]` target of an exclusive slice (C08); only inside `Reference(_, true)`.
    ArrayView(Box<BuiltinType>),
    List(Box<BuiltinType>),
    Vec(Box<BuiltinType>),
    FnPtr(Box<BuiltinType>),
    Tuple(Vec<BuiltinType>),
    /// `Rc<T>` and the other shared pointers (C10).
    Shared(Box<BuiltinType>, SharedKind),
    Reference(Box<BuiltinType>, bool),
    Function(Vec<BuiltinType>, Box<BuiltinType>),
    /// The unsigned integer type of the same width.
    UnsignedOf(Box<BuiltinType>),
    /// The integer type of twice the width and the same signedness;
    /// undefined for 128-bit integers.
    WidenOf(Box<BuiltinType>),
    SimdLane(Box<BuiltinType>, Option<u16>),
    SimdMask(Box<BuiltinType>),
    /// A fixed-length array of the element, whose length the expected type decides (A16).
    FixedArrayOf(Box<BuiltinType>),
    /// D15: the underlying signed integer (`i64` or `i128`) of `fix64<S>` / `fix128<S>`.
    FixedRawOf(Box<BuiltinType>),
    /// D16: the component signed integer (`i64` or `i128`) of `r64` / `r128`.
    RationalIntOf(Box<BuiltinType>),
}

#[derive(Clone, Debug)]
pub struct BuiltinScheme {
    pub parameters: Vec<BuiltinType>,
    pub result: BuiltinType,
    pub variables: Vec<&'static str>,
    pub constraints: Vec<BuiltinConstraint>,
}

#[derive(Clone, Debug)]
pub struct BuiltinConstraint {
    pub class: &'static str,
    pub ty: BuiltinType,
}

/// A builtin at the concrete or inferred types of its scheme variables, in
/// `BuiltinScheme::variables` order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BuiltinInstance {
    pub builtin: Builtin,
    pub types: Vec<Type>,
}

impl Builtin {
    pub const ALL: &'static [Self] = &[
        Self::Sqrt,
        Self::Floor,
        Self::Ceil,
        Self::Abs,
        Self::MathSqrt,
        Self::MathFloor,
        Self::MathCeil,
        Self::MathTrunc,
        Self::MathRound,
        Self::MathRoundEven,
        Self::MathAbs,
        Self::MathMin,
        Self::MathMax,
        Self::MathClamp,
        Self::MathFma,
        Self::MathCopysign,
        Self::MathIsNan,
        Self::MathIsInfinite,
        Self::MathIsFinite,
        Self::MathPi,
        Self::MathE,
        Self::MathSin,
        Self::MathCos,
        Self::MathTan,
        Self::MathAsin,
        Self::MathAcos,
        Self::MathAtan,
        Self::MathAtan2,
        Self::MathExp,
        Self::MathExp2,
        Self::MathLog,
        Self::MathLog2,
        Self::MathLog10,
        Self::MathPow,
        Self::MathCbrt,
        Self::MathHypot,
        Self::MathSinh,
        Self::MathCosh,
        Self::MathTanh,
        Self::MathAsinh,
        Self::MathAcosh,
        Self::MathAtanh,
        Self::MathExpm1,
        Self::MathLog1p,
        Self::MathLogaddexp,
        Self::MathLogaddexp2,
        Self::MathSinc,
        Self::MathDegrees,
        Self::MathRadians,
        Self::MathFmod,
        Self::MathFloorDiv,
        Self::MathFloorMod,
        Self::MathIeeeRemainder,
        Self::MathModf,
        Self::MathFrexp,
        Self::MathLdexp,
        Self::MathNextafter,
        Self::MathSign,
        Self::MathSignbit,
        Self::ToFloat,
        Self::ToInt,
        Self::Assert,
        Self::ContractRequires,
        Self::ContractEnsures,
        Self::CloneString,
        Self::CloneUtf8String,
        Self::StringFromUtf8,
        Self::Utf8StringFromString,
        Self::StringIsWellFormed,
        Self::StringToWellFormed,
        Self::ParallelInit,
        Self::ParallelInitWith,
        Self::ParallelInitWithWorker,
        Self::ParallelMap,
        Self::ParallelMapRef,
        Self::ParallelReduce,
        Self::ParallelForEachChunk,
        Self::ParallelForEachChunkWith,
        Self::Unreachable,
        Self::ToString,
        Self::DebugPrintString,
        Self::IOReadLine,
        Self::IOWrite,
        Self::OsRead,
        Self::OsArgs,
        Self::OsVersion,
        Self::OsExecutablePath,
        Self::OsWrite,
        Self::OsRandom,
        Self::OsClock,
        Self::OsSleep,
        Self::OsOpen,
        Self::OsHandle,
        Self::OsReadInto,
        Self::OsWriteSlice,
        Self::OsClose,
        Self::OsSpawn,
        Self::OsMap,
        Self::OsUnmap,
        Self::NetResolve,
        Self::NetOpen,
        Self::NetAccept,
        Self::NetRead,
        Self::NetReadInto,
        Self::NetWrite,
        Self::NetOpenCtx,
        Self::NetAcceptCtx,
        Self::NetReadCtx,
        Self::NetReadIntoCtx,
        Self::NetWriteCtx,
        Self::NetWriteVectored,
        Self::NetWriteVectoredCtx,
        Self::NetOpenUnix,
        Self::NetOpenUnixCtx,
        Self::NetAcceptUnix,
        Self::NetAcceptUnixCtx,
        Self::NetSendFile,
        Self::NetClose,
        Self::NetOption,
        Self::NetClassify,
        Self::UnicodeTableLength,
        Self::UnicodeTableEntry,
        Self::Display,
        Self::Parse,
        Self::Default,
        Self::Hash,
        Self::HashMix,
        Self::DisplayQuoted,
        Self::ArraySet,
        Self::ArrayUpdate,
        Self::ArraySwap,
        Self::ArrayWrite,
        Self::ArrayBlit,
        Self::ArrayFill,
        Self::ArrayCopyWithin,
        Self::ArraySwapIn,
        Self::ArraySplitAtMut,
        Self::ArrayTryAsFixed,
        Self::ArrayTryAsFixedMut,
        Self::ArraySubFixed,
        Self::ArraySubFixedMut,
        Self::ArrayAtMut,
        Self::ArrayTryAtMut,
        Self::ArrayPrefetchRead,
        Self::ArrayPrefetchWrite,
        Self::FixedArrayInit,
        Self::FixedFromRaw,
        Self::FixedToRaw,
        Self::FixedScale,
        Self::FixedDivExact,
        Self::FixedMulExact,
        Self::FixedRescaleExact,
        Self::FixedRescaleRoundEven,
        Self::FixedRescaleTrunc,
        Self::FixedMulTrunc,
        Self::FixedDivTrunc,
        Self::FixedCheckedAdd,
        Self::FixedCheckedSub,
        Self::FixedCheckedMul,
        Self::FixedCheckedDiv,
        Self::FixedCheckedNeg,
        Self::FixedSaturatingAdd,
        Self::FixedSaturatingSub,
        Self::FixedSaturatingMul,
        Self::FixedWrappingAdd,
        Self::FixedWrappingSub,
        Self::FixedAbs,
        Self::FixedMin,
        Self::FixedMax,
        Self::FixedClamp,
        Self::FixedFloor,
        Self::FixedCeil,
        Self::FixedTrunc,
        Self::FixedRound,
        Self::FixedRoundEven,
        Self::FixedScalarDiv,
        Self::RationalMake,
        Self::RationalCheckedMake,
        Self::RationalNum,
        Self::RationalDen,
        Self::RationalToPair,
        Self::RationalReciprocal,
        Self::RationalCheckedReciprocal,
        Self::RationalAbs,
        Self::RationalPowi,
        Self::RationalFloor,
        Self::RationalCeil,
        Self::RationalTrunc,
        Self::RationalRound,
        Self::RationalRoundEven,
        Self::RationalCheckedAdd,
        Self::RationalCheckedSub,
        Self::RationalCheckedMul,
        Self::RationalCheckedDiv,
        Self::RationalApproximate,
        Self::RationalScalarOp,
        Self::DynOf,
        Self::FnPtrOf,
        Self::AnchorCreate,
        Self::AnchorRead,
        Self::AnchorUpdate,
        Self::AnchorRelease,
        Self::AnchorCreateShared,
        Self::AnchorReadShared,
        Self::AnchorDetach,
        Self::AnchorReleaseShared,
        Self::ZStringLiteral,
        Self::ZUtf8StringLiteral,
        Self::ObjcRetain,
        Self::ObjcUpcast,
        Self::ObjcUpcastOwned,
        Self::ObjcDowncast,
        Self::ObjcSel,
        Self::ObjcLiteral,
        Self::ObjcWithAutoreleasePool,
        Self::ObjcExceptionName,
        Self::ObjcExceptionReason,
        Self::ObjcWeak,
        Self::ObjcLoadWeak,
        Self::ObjcCopyWeak,
        Self::ObjcSetState,
        Self::ObjcBlock,
        Self::ObjcCopyBlock,
        Self::ObjcCallBlock,
        Self::ComClone,
        Self::ComCast,
        Self::ComCreate,
        Self::ComIid,
        Self::ComObject,
        Self::ComAnchorError,
        Self::ListCons,
        Self::ListTail,
        Self::ArrayConcat,
        Self::ArrayAppend,
        Self::ArrayToList,
        Self::ArraySortBy,
        Self::ArraySortWith,
        Self::ListMap,
        Self::ListMapRef,
        Self::ListReverse,
        Self::ListToArray,
        Self::ListFoldRef,
        Self::VecEmpty,
        Self::SeqNext,
        Self::SeqState,
        Self::SimdSplat,
        Self::SimdOfLanes2,
        Self::SimdOfLanes4,
        Self::SimdOfLanes8,
        Self::SimdOfLanes16,
        Self::SimdOfLanes32,
        Self::SimdExtract,
        Self::SimdReplace,
        Self::SimdLoad,
        Self::SimdStore,
        Self::SimdSum,
        Self::SimdEq,
        Self::SimdNe,
        Self::SimdLt,
        Self::SimdLe,
        Self::SimdGt,
        Self::SimdGe,
        Self::SimdSelect,
        Self::SimdAll,
        Self::SimdAny,
        Self::SimdToBitmask,
        Self::SimdSaturatingAdd,
        Self::SimdSaturatingSub,
        Self::SimdMin,
        Self::SimdMax,
        Self::SimdReduceMin,
        Self::SimdReduceMax,
        Self::SimdSwizzle,
        Self::SimdAlignr,
        Self::SimdSwizzleLanes16,
        Self::VecWithCapacity,
        Self::VecLength,
        Self::VecCapacity,
        Self::VecIsEmpty,
        Self::VecPush,
        Self::VecPushMut,
        Self::VecPop,
        Self::VecReserve,
        Self::VecTruncate,
        Self::VecClear,
        Self::VecSet,
        Self::VecSwap,
        Self::VecGet,
        Self::VecAt,
        Self::VecClone,
        Self::VecOfArray,
        Self::VecToArray,
        Self::VecView,
        Self::VecSetCapacity,
        Self::VecInsert,
        Self::VecSplice,
        Self::VecExtendSlice,
        Self::VecInsertSlice,
        Self::VecAsSlice,
        Self::VecAtMut,
        Self::VecExtendFromWithin,
        Self::VecPopMut,
        Self::VecClearMut,
        Self::VecTruncateMut,
        Self::VecReserveMut,
        Self::VecSetCapacityMut,
        Self::VecPushMutStd,
        Self::VecPushWithinStd,
        Self::VecGrowOneMut,
        Self::VecPushUnchecked,
        Self::VecAtUnchecked,
        Self::VecSetUnchecked,
        Self::VecPopUnchecked,
        Self::VecSliceWithLen,
        Self::VecMutSliceWithLen,
        Self::VecInsertAt,
        Self::VecRemoveAt,
        Self::VecSplitOff,
        Self::VecAppend,
        Self::VecIntoArray,
        Self::TensorCodecToBytes,
        Self::TensorCodecOfBytes,
        Self::TensorIOMmapSlice,
        Self::CharToU16,
        Self::CharOfU16,
        Self::Utf8CharToU32,
        Self::Utf8CharOfU32,
        Self::Utf8CharOfU32Unchecked,
        Self::StringToCodeUnits,
        Self::StringFromCodeUnits,
        Self::Utf8StringToBytes,
        Self::Utf8StringFromBytes,
        Self::Utf8StringAsBytes,
        Self::Utf8StringIsValid,
        Self::Utf8StringFromSlice,
        Self::Utf8StringFromSliceLossy,
        Self::StringFromUtf8Lossy,
        Self::Utf8StringValidateDetail,
        Self::Utf8StringBorrowValidBytes,
        Self::Utf8StringFromValidSlice,
        Self::Utf8StringFromValidBytes,
        Self::StringTryFromUtf8Slice,
        Self::StringTryFromUtf8Owned,
        Self::Utf8StringDecodeAt,
        Self::StringCompare,
        Self::StringFindFrom,
        Self::StringRfind,
        Self::StringSplitSingle,
        Self::StringReplaceSingle,
        Self::Utf8StringCompare,
        Self::IntMin,
        Self::IntMax,
        Self::IntClamp,
        Self::IntAbs,
        Self::IntUnsignedAbs,
        Self::IntAbsDiff,
        Self::IntCountOnes,
        Self::IntLeadingZeros,
        Self::IntTrailingZeros,
        Self::IntRotateLeft,
        Self::IntRotateRight,
        Self::IntSwapBytes,
        Self::IntReverseBits,
        Self::IntIsPowerOfTwo,
        Self::IntCheckedAdd,
        Self::IntCheckedSub,
        Self::IntCheckedMul,
        Self::IntCheckedDiv,
        Self::IntCheckedRem,
        Self::IntCheckedNeg,
        Self::IntSaturatingAdd,
        Self::IntSaturatingSub,
        Self::IntSaturatingMul,
        Self::IntWrappingPow,
        Self::IntWrappingAdd,
        Self::IntWrappingSub,
        Self::IntWrappingMul,
        Self::IntWrappingNeg,
        Self::IntCheckedPow,
        Self::IntWideningMul,
        Self::IntGcd,
        Self::IntLcm,
        Self::IntCheckedGcd,
        Self::IntCheckedLcm,
        Self::IntDivFloor,
        Self::IntRemFloor,
        Self::IntSelect,
        Self::BytesLoadU16Le,
        Self::BytesLoadU16Be,
        Self::BytesLoadU32Le,
        Self::BytesLoadU32Be,
        Self::BytesLoadU64Le,
        Self::BytesLoadU64Be,
        Self::BytesStoreU16Le,
        Self::BytesStoreU16Be,
        Self::BytesStoreU32Le,
        Self::BytesStoreU32Be,
        Self::BytesStoreU64Le,
        Self::BytesStoreU64Be,
        Self::BytesPushU16Le,
        Self::BytesPushU16Be,
        Self::BytesPushU32Le,
        Self::BytesPushU32Be,
        Self::BytesPushU64Le,
        Self::BytesPushU64Be,
        Self::BytesCopyWithinRepeat,
        Self::BytesExtendRepeatWithin,
        Self::BytesFindByte,
        Self::BytesFindByteFrom,
        Self::BytesFindByte2,
        Self::BytesFindByte3,
        Self::BytesRfindByte,
        Self::BytesFindSlice,
        Self::BytesRfindSlice,
        Self::BytesWriteI64Ascii,
        Self::BytesWriteU64Ascii,
        Self::BytesWriteU64HexAscii,
        Self::ByteWriterFormatF64,
        Self::ByteWriterFormatF64Fixed,
        Self::ByteWriterWriteVecI64,
        Self::ByteWriterWriteVecU64,
        Self::ByteWriterWriteVecHex,
        Self::ByteWriterWriteVecF64,
        Self::ByteWriterWriteVecF64Fixed,
        Self::ChecksumCrc32Update,
        Self::ChecksumCrc32cUpdate,
        Self::ChecksumAdler32Update,
        Self::OwnedDrop,
        Self::OwnedFunction,
        Self::OwnedCall,
        Self::Not,
        Self::BoolLikely,
        Self::BoolUnlikely,
        Self::Ignore,
        Self::ArenaNextId,
        Self::BumpArenaNew,
        Self::BumpArenaDrop,
        Self::BumpArenaReset,
        Self::BumpArenaAllocatedBytes,
        Self::BumpArenaCapacity,
        Self::BumpArenaAllocBytes,
        Self::BumpArenaCopySlice,
        Self::BumpArenaInitSlice,
        Self::BumpArenaFillSlice,
        Self::BumpArenaAlloc,
        Self::BenchNow,
        Self::BenchConsume,
        Self::AllocCounter,
        Self::GenSeed,
        Self::GpuOpen,
        Self::GpuFeatures,
        Self::GpuRun,
        Self::GpuSelect,
        Self::GpuSelectOp,
        Self::GpuRunMap2,
        Self::GpuRunReduce,
        Self::GpuRunMatmul,
        Self::GpuLast,
        Self::GpuSurface,
        Self::GpuResize,
        Self::GpuPresent,
        Self::GpuSurfaceRelease,
        Self::DomainRun,
        Self::DomainMessage,
        Self::RcNew,
        Self::RcNewCyclic,
        Self::RcShare,
        Self::RcGet,
        Self::RcStrongCount,
        Self::RcWeakCount,
        Self::RcTryUnwrap,
        Self::RcDowngrade,
        Self::RcUpgrade,
        Self::RcPtrEq,
        Self::ArcNew,
        Self::ArcNewCyclic,
        Self::ArcShare,
        Self::ArcGet,
        Self::ArcStrongCount,
        Self::ArcWeakCount,
        Self::ArcTryUnwrap,
        Self::ArcDowngrade,
        Self::ArcUpgrade,
        Self::ArcPtrEq,
        Self::RoutineScope,
        Self::AtomicCreate,
        Self::AtomicLoad,
        Self::AtomicStore,
        Self::AtomicSwap,
        Self::AtomicCompareExchange,
        Self::AtomicFetchAdd,
        Self::AtomicFetchSub,
        Self::AtomicFetchAnd,
        Self::AtomicFetchOr,
        Self::AtomicFetchXor,
        Self::AtomicIntoInner,
        Self::MutexCreate,
        Self::MutexWith,
        Self::MutexIntoInner,
        Self::DataChannelBounded,
        Self::DataChannelSend,
        Self::DataChannelRecv,
        Self::DataChannelCloneSender,
        Self::DataChannelCloseSender,
        Self::DataChannelCloseReceiver,
        Self::RoutineGo,
        Self::RoutineYield,
        Self::RoutineCount,
        Self::RoutineMaxProcs,
        Self::RoutineCpuCount,
        Self::RoutineWithLockedThread,
        Self::MainThreadPost,
        Self::MainThreadAfter,
        Self::MainThreadIsCurrent,
        Self::ChannelMake,
        Self::ChannelSend,
        Self::ChannelRecv,
        Self::ChannelTrySend,
        Self::ChannelTryRecv,
        Self::ChannelClose,
        Self::ChannelLength,
        Self::ChannelCapacity,
        Self::ChannelShare,
        Self::ChannelRelease,
        Self::ChannelSendOnly,
        Self::ChannelReceiveOnly,
        Self::SendOnlySend,
        Self::SendOnlyTrySend,
        Self::SendOnlyClose,
        Self::SendOnlyLength,
        Self::SendOnlyCapacity,
        Self::SendOnlyShare,
        Self::SendOnlyRelease,
        Self::ReceiveOnlyRecv,
        Self::ReceiveOnlyTryRecv,
        Self::ReceiveOnlyLength,
        Self::ReceiveOnlyCapacity,
        Self::ReceiveOnlyShare,
        Self::ReceiveOnlyRelease,
        Self::TimeSleep,
        Self::TimeAfter,
        Self::TimeTick,
        Self::TimeAfterFunc,
        Self::TimeNanosecond,
        Self::TimeMicrosecond,
        Self::TimeMillisecond,
        Self::TimeSecond,
        Self::TimeMinute,
        Self::TimeHour,
        Self::TimerCreate,
        Self::TimerChannel,
        Self::TimerStop,
        Self::TimerReset,
        Self::TimerFree,
        Self::TickerCreate,
        Self::TickerChannel,
        Self::TickerStop,
        Self::TickerReset,
        Self::TickerFree,
        Self::WaitGroupCreate,
        Self::WaitGroupAdd,
        Self::WaitGroupWait,
        Self::WaitGroupShare,
        Self::WaitGroupGo,
        Self::WaitGroupDrop,
        Self::OnceCreate,
        Self::OnceBegin,
        Self::OnceEnd,
        Self::OnceDone,
        Self::OnceShare,
        Self::OnceDrop,
        Self::OnceValueCreate,
        Self::OnceValueGet,
        Self::OnceValueIntoInner,
        Self::RwMutexCreate,
        Self::RwMutexWithRead,
        Self::RwMutexWithWrite,
        Self::RwMutexIntoInner,
        Self::CondCreate,
        Self::CondWaitWith,
        Self::CondSignal,
        Self::CondBroadcast,
        Self::CondShare,
        Self::CondDrop,
        Self::SemaphoreCreate,
        Self::SemaphoreAcquire,
        Self::SemaphoreTryAcquire,
        Self::SemaphoreRelease,
        Self::SemaphoreShare,
        Self::SemaphoreDrop,
        Self::SyncMapReplace,
        Self::ContextBackground,
        Self::ContextWithCancel,
        Self::ContextWithTimeout,
        Self::ContextWithDeadline,
        Self::ContextCancel,
        Self::ContextDone,
        Self::ContextErr,
        Self::ContextDeadline,
        Self::ContextShare,
        Self::ContextRelease,
        Self::ContextAfterFunc,
        Self::ContextStopAfter,
        Self::ContextFreeAfter,
        #[cfg(test)]
        Self::TestAdd,
        #[cfg(test)]
        Self::TestUnsigned,
        #[cfg(test)]
        Self::TestWiden,
    ];

    /// The name used in source: unqualified for the original builtins, and
    /// `Module.name` for namespace functions.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sqrt => "sqrt",
            Self::Floor => "floor",
            Self::Ceil => "ceil",
            Self::Abs => "abs",
            Self::MathSqrt => "Math.sqrt",
            Self::MathFloor => "Math.floor",
            Self::MathCeil => "Math.ceil",
            Self::MathTrunc => "Math.trunc",
            Self::MathRound => "Math.round",
            Self::MathRoundEven => "Math.round_even",
            Self::MathAbs => "Math.abs",
            Self::MathMin => "Math.min",
            Self::MathMax => "Math.max",
            Self::MathClamp => "Math.clamp",
            Self::MathFma => "Math.fma",
            Self::MathCopysign => "Math.copysign",
            Self::MathIsNan => "Math.is_nan",
            Self::MathIsInfinite => "Math.is_infinite",
            Self::MathIsFinite => "Math.is_finite",
            Self::MathPi => "Math.pi",
            Self::MathE => "Math.e",
            Self::MathSin => "Math.sin",
            Self::MathCos => "Math.cos",
            Self::MathTan => "Math.tan",
            Self::MathAsin => "Math.asin",
            Self::MathAcos => "Math.acos",
            Self::MathAtan => "Math.atan",
            Self::MathAtan2 => "Math.atan2",
            Self::MathExp => "Math.exp",
            Self::MathExp2 => "Math.exp2",
            Self::MathLog => "Math.log",
            Self::MathLog2 => "Math.log2",
            Self::MathLog10 => "Math.log10",
            Self::MathPow => "Math.pow",
            Self::MathCbrt => "Math.cbrt",
            Self::MathHypot => "Math.hypot",
            Self::MathSinh => "Math.sinh",
            Self::MathCosh => "Math.cosh",
            Self::MathTanh => "Math.tanh",
            Self::MathAsinh => "Math.asinh",
            Self::MathAcosh => "Math.acosh",
            Self::MathAtanh => "Math.atanh",
            Self::MathExpm1 => "Math.expm1",
            Self::MathLog1p => "Math.log1p",
            Self::MathLogaddexp => "Math.logaddexp",
            Self::MathLogaddexp2 => "Math.logaddexp2",
            Self::MathSinc => "Math.sinc",
            Self::MathDegrees => "Math.degrees",
            Self::MathRadians => "Math.radians",
            Self::MathFmod => "Math.fmod",
            Self::MathFloorDiv => "Math.floor_div",
            Self::MathFloorMod => "Math.floor_mod",
            Self::MathIeeeRemainder => "Math.ieee_remainder",
            Self::MathModf => "Math.modf",
            Self::MathFrexp => "Math.frexp",
            Self::MathLdexp => "Math.ldexp",
            Self::MathNextafter => "Math.nextafter",
            Self::MathSign => "Math.sign",
            Self::MathSignbit => "Math.signbit",
            Self::ToFloat => "flt",
            Self::ToInt => "int",
            Self::Assert => "assert",
            Self::ContractRequires => "$requires",
            Self::ContractEnsures => "$ensures",
            Self::CloneString => "strdup",
            Self::CloneUtf8String => "Utf8String.clone",
            Self::StringFromUtf8 => "String.from_utf8",
            Self::Utf8StringFromString => "Utf8String.of_str",
            Self::StringIsWellFormed => "String.is_well_formed",
            Self::StringToWellFormed => "String.to_well_formed",
            Self::ParallelInit => "Parallel.init",
            Self::ParallelInitWith => "Parallel.init_with",
            Self::ParallelInitWithWorker => "Parallel.init_with_worker",
            Self::ParallelMap => "Parallel.map",
            Self::ParallelMapRef => "Parallel.map_ref",
            Self::ParallelReduce => "Parallel.reduce",
            Self::ParallelForEachChunk => "Parallel.for_each_chunk",
            Self::ParallelForEachChunkWith => "Parallel.for_each_chunk_with",
            Self::Unreachable => "unreachable",
            Self::ToString => "str",
            Self::DebugPrintString => "Debug.__print_string",
            Self::IOReadLine => "IO.__read_line",
            Self::IOWrite => "IO.__write",
            Self::OsRead => "Os.__read",
            Self::OsArgs => "Os.__args",
            Self::OsVersion => "Os.__os_version",
            Self::OsExecutablePath => "Os.__executable_path",
            Self::OsWrite => "Os.__write",
            Self::OsRandom => "Os.__random",
            Self::OsClock => "Os.__clock",
            Self::OsSleep => "Os.__sleep",
            Self::OsOpen => "Os.__open",
            Self::OsHandle => "Os.__handle",
            Self::OsReadInto => "Os.__read_into",
            Self::OsWriteSlice => "Os.__write_slice",
            Self::OsClose => "Os.__close",
            Self::OsSpawn => "Os.__spawn",
            Self::OsMap => "Os.__map",
            Self::OsUnmap => "Os.__unmap",
            Self::NetResolve => "Net.__resolve",
            Self::NetOpen => "Net.__open",
            Self::NetAccept => "Net.__accept",
            Self::NetRead => "Net.__read",
            Self::NetReadInto => "Net.__read_into",
            Self::NetWrite => "Net.__write",
            Self::NetOpenCtx => "Net.__open_ctx",
            Self::NetAcceptCtx => "Net.__accept_ctx",
            Self::NetReadCtx => "Net.__read_ctx",
            Self::NetReadIntoCtx => "Net.__read_into_ctx",
            Self::NetWriteCtx => "Net.__write_ctx",
            Self::NetWriteVectored => "Net.__write_vectored",
            Self::NetWriteVectoredCtx => "Net.__write_vectored_ctx",
            Self::NetOpenUnix => "Net.__open_unix",
            Self::NetOpenUnixCtx => "Net.__open_unix_ctx",
            Self::NetAcceptUnix => "Net.__accept_unix",
            Self::NetAcceptUnixCtx => "Net.__accept_unix_ctx",
            Self::NetSendFile => "Net.__send_file",
            Self::NetClose => "Net.__close",
            Self::NetOption => "Net.__option",
            Self::NetClassify => "Net.__classify",
            Self::UnicodeTableLength => "Unicode.__table_length",
            Self::UnicodeTableEntry => "Unicode.__table_entry",
            Self::Display => "$builtin.display",
            Self::Parse => "$builtin.parse",
            Self::Default => "$builtin.default",
            Self::Hash => "$builtin.hash",
            Self::HashMix => "$builtin.hash_mix",
            Self::DisplayQuoted => "$builtin.display_quoted",
            Self::ArraySet => "Array.__set",
            Self::ArrayUpdate => "Array.update",
            Self::ArraySwap => "Array.swap",
            Self::ArrayWrite => "Array.write",
            Self::ArrayBlit => "Array.__blit",
            Self::ArrayFill => "Array.__fill",
            Self::ArrayCopyWithin => "Array.__copy_within",
            Self::ArraySwapIn => "Array.swap_in",
            Self::ArraySplitAtMut => "Array.split_at_mut",
            Self::ArrayTryAsFixed => "Array.try_as_fixed",
            Self::ArrayTryAsFixedMut => "Array.try_as_fixed_mut",
            Self::ArraySubFixed => "Array.sub_fixed",
            Self::ArraySubFixedMut => "Array.sub_fixed_mut",
            Self::ArrayAtMut => "Array.at_mut",
            Self::ArrayTryAtMut => "Array.try_at_mut",
            Self::ArrayPrefetchRead => "Array.prefetch_read",
            Self::ArrayPrefetchWrite => "Array.prefetch_write",
            Self::FixedArrayInit => "FixedArray.init",
            Self::FixedFromRaw => "Fixed.from_raw",
            Self::FixedToRaw => "Fixed.to_raw",
            Self::FixedScale => "Fixed.scale",
            Self::FixedDivExact => "Fixed.div_exact",
            Self::FixedMulExact => "Fixed.mul_exact",
            Self::FixedRescaleExact => "Fixed.rescale_exact",
            Self::FixedRescaleRoundEven => "Fixed.rescale_round_even",
            Self::FixedRescaleTrunc => "Fixed.rescale_trunc",
            Self::FixedMulTrunc => "Fixed.mul_trunc",
            Self::FixedDivTrunc => "Fixed.div_trunc",
            Self::FixedCheckedAdd => "Fixed.checked_add",
            Self::FixedCheckedSub => "Fixed.checked_sub",
            Self::FixedCheckedMul => "Fixed.checked_mul",
            Self::FixedCheckedDiv => "Fixed.checked_div",
            Self::FixedCheckedNeg => "Fixed.checked_neg",
            Self::FixedSaturatingAdd => "Fixed.saturating_add",
            Self::FixedSaturatingSub => "Fixed.saturating_sub",
            Self::FixedSaturatingMul => "Fixed.saturating_mul",
            Self::FixedWrappingAdd => "Fixed.wrapping_add",
            Self::FixedWrappingSub => "Fixed.wrapping_sub",
            Self::FixedAbs => "Fixed.abs",
            Self::FixedMin => "Fixed.min",
            Self::FixedMax => "Fixed.max",
            Self::FixedClamp => "Fixed.clamp",
            Self::FixedFloor => "Fixed.floor",
            Self::FixedCeil => "Fixed.ceil",
            Self::FixedTrunc => "Fixed.trunc",
            Self::FixedRound => "Fixed.round",
            Self::FixedRoundEven => "Fixed.round_even",
            Self::FixedScalarDiv => "Fixed.__scalar_div",
            Self::RationalMake => "Rational.make",
            Self::RationalCheckedMake => "Rational.checked_make",
            Self::RationalNum => "Rational.num",
            Self::RationalDen => "Rational.den",
            Self::RationalToPair => "Rational.to_pair",
            Self::RationalReciprocal => "Rational.reciprocal",
            Self::RationalCheckedReciprocal => "Rational.checked_reciprocal",
            Self::RationalAbs => "Rational.abs",
            Self::RationalPowi => "Rational.powi",
            Self::RationalFloor => "Rational.floor",
            Self::RationalCeil => "Rational.ceil",
            Self::RationalTrunc => "Rational.trunc",
            Self::RationalRound => "Rational.round",
            Self::RationalRoundEven => "Rational.round_even",
            Self::RationalCheckedAdd => "Rational.checked_add",
            Self::RationalCheckedSub => "Rational.checked_sub",
            Self::RationalCheckedMul => "Rational.checked_mul",
            Self::RationalCheckedDiv => "Rational.checked_div",
            Self::RationalApproximate => "Rational.approximate",
            Self::RationalScalarOp => "Rational.__scalar_op",
            Self::DynOf => "Dyn.of",
            Self::FnPtrOf => "FnPtr.of",
            Self::AnchorCreate => "Anchor.create",
            Self::AnchorRead => "Anchor.read",
            Self::AnchorUpdate => "Anchor.update",
            Self::AnchorRelease => "Anchor.__release",
            Self::AnchorCreateShared => "Anchor.create_shared",
            Self::AnchorReadShared => "Anchor.read_shared",
            Self::AnchorDetach => "Anchor.__detach",
            Self::AnchorReleaseShared => "Anchor.release_shared",
            Self::ZStringLiteral => "ZString.literal",
            Self::ZUtf8StringLiteral => "ZUtf8String.literal",
            Self::ObjcRetain => "ObjC.retain",
            Self::ObjcUpcast => "ObjC.upcast",
            Self::ObjcUpcastOwned => "ObjC.upcast_owned",
            Self::ObjcDowncast => "ObjC.downcast",
            Self::ObjcSel => "ObjC.sel",
            Self::ObjcLiteral => "ObjC.literal",
            Self::ObjcWithAutoreleasePool => "ObjC.pool",
            Self::ObjcExceptionName => "ObjC.exc_name",
            Self::ObjcExceptionReason => "ObjC.exc_reason",
            Self::ObjcWeak => "ObjC.weak",
            Self::ObjcLoadWeak => "ObjC.load",
            Self::ObjcCopyWeak => "ObjC.dup_weak",
            Self::ObjcSetState => "ObjC.set_state",
            Self::ObjcBlock => "ObjC.block",
            Self::ObjcCopyBlock => "ObjC.dup_block",
            Self::ObjcCallBlock => "ObjC.call",
            Self::ComClone => "Com.clone",
            Self::ComCast => "Com.cast",
            Self::ComCreate => "Com.create",
            Self::ComIid => "Com.iid",
            Self::ComObject => "Com.object",
            Self::ComAnchorError => "Com.anchor_error",
            Self::ListCons => "List.cons",
            Self::ListTail => "List.tail",
            Self::ArrayConcat => "Array.concat",
            Self::ArrayAppend => "Array.__append",
            Self::ArrayToList => "Array.to_list",
            Self::ArraySortBy => "Array.__sort_with",
            Self::ArraySortWith => "Array.__sort_with_value",
            Self::ListMap => "List.map",
            Self::ListMapRef => "List.mapr",
            Self::ListReverse => "List.rev",
            Self::ListToArray => "List.to_array",
            Self::ListFoldRef => "List.foldr",
            Self::VecEmpty => "Vec.empty",
            Self::SeqNext => "Seq.next",
            Self::SeqState => "Seq.__state",
            Self::SimdSplat => "Simd.splat",
            Self::SimdOfLanes2 => "Simd.of_lanes2",
            Self::SimdOfLanes4 => "Simd.of_lanes4",
            Self::SimdOfLanes8 => "Simd.of_lanes8",
            Self::SimdOfLanes16 => "Simd.of_lanes16",
            Self::SimdOfLanes32 => "Simd.of_lanes32",
            Self::SimdExtract => "Simd.extract",
            Self::SimdReplace => "Simd.replace",
            Self::SimdLoad => "Simd.load",
            Self::SimdStore => "Simd.store",
            Self::SimdSum => "Simd.sum_lanes",
            Self::SimdEq => "Simd.eq",
            Self::SimdNe => "Simd.ne",
            Self::SimdLt => "Simd.lt",
            Self::SimdLe => "Simd.le",
            Self::SimdGt => "Simd.gt",
            Self::SimdGe => "Simd.ge",
            Self::SimdSelect => "Simd.select",
            Self::SimdAll => "Simd.all",
            Self::SimdAny => "Simd.any",
            Self::SimdToBitmask => "Simd.to_bitmask",
            Self::SimdSaturatingAdd => "Simd.saturating_add",
            Self::SimdSaturatingSub => "Simd.saturating_sub",
            Self::SimdMin => "Simd.min",
            Self::SimdMax => "Simd.max",
            Self::SimdReduceMin => "Simd.reduce_min",
            Self::SimdReduceMax => "Simd.reduce_max",
            Self::SimdSwizzle => "Simd.swizzle",
            Self::SimdAlignr => "Simd.alignr",
            Self::SimdSwizzleLanes16 => "Simd.swizzle_lanes16",
            Self::VecWithCapacity => "Vec.with_cap",
            Self::VecLength => "Vec.len",
            Self::VecCapacity => "Vec.cap",
            Self::VecIsEmpty => "Vec.is_empty",
            Self::VecPush => "Vec.push",
            Self::VecPushMut => "Vec.push_mut",
            Self::VecPop => "Vec.pop",
            Self::VecReserve => "Vec.reserve",
            Self::VecTruncate => "Vec.truncate",
            Self::VecClear => "Vec.clear",
            Self::VecSet => "Vec.set",
            Self::VecSwap => "Vec.swap",
            Self::VecGet => "Vec.get",
            Self::VecAt => "Vec.at",
            Self::VecClone => "Vec.clone",
            Self::VecOfArray => "Vec.of_array",
            Self::VecToArray => "Vec.to_array",
            Self::VecView => "Vec.__view",
            Self::VecSetCapacity => "Vec.__set_capacity",
            Self::VecInsert => "Vec.__insert",
            Self::VecSplice => "Vec.__splice",
            Self::VecExtendSlice => "Vec.__extend_slice",
            Self::VecInsertSlice => "Vec.__insert_slice",
            Self::VecAsSlice => "Vec.__as_slice",
            Self::VecAtMut => "Vec.__at_mut",
            Self::VecExtendFromWithin => "Vec.__extend_from_within",
            Self::VecPopMut => "Vec.__pop_mut",
            Self::VecClearMut => "Vec.__clear_mut",
            Self::VecTruncateMut => "Vec.__truncate_mut",
            Self::VecReserveMut => "Vec.__reserve_mut",
            Self::VecSetCapacityMut => "Vec.__set_capacity_mut",
            Self::VecPushMutStd => "Vec.__push_mut",
            Self::VecPushWithinStd => "Vec.__push_within",
            Self::WasmHeapFits => "$wasm.__heap_fits",
            Self::VecTryCapacity => "Vec.__try_cap",
            Self::VecCapMissing => "Vec.__cap_missing",
            Self::VecCapFailed => "Vec.__cap_failed",
            Self::VecGrowOneMut => "Vec.__grow_one_mut",
            Self::VecPushUnchecked => "Vec.__push_unchecked",
            Self::VecAtUnchecked => "Vec.__at_unchecked",
            Self::VecSetUnchecked => "Vec.__set_unchecked",
            Self::VecPopUnchecked => "Vec.__pop_unchecked",
            Self::VecSliceWithLen => "Vec.__slice_with_len",
            Self::VecMutSliceWithLen => "Vec.__mut_slice_with_len",
            Self::VecInsertAt => "Vec.__insert_at",
            Self::VecRemoveAt => "Vec.__remove_at",
            Self::VecSplitOff => "Vec.__split_off",
            Self::VecAppend => "Vec.__append",
            Self::VecIntoArray => "Vec.__into_array",
            Self::TensorCodecToBytes => "TensorCodec.__to_bytes",
            Self::TensorCodecOfBytes => "TensorCodec.__of_bytes",
            Self::TensorIOMmapSlice => "TensorIO.__mmap_slice",
            Self::CharToU16 => "Char.to_u16",
            Self::CharOfU16 => "Char.of_u16",
            Self::Utf8CharToU32 => "Utf8Char.to_u32",
            Self::Utf8CharOfU32 => "Utf8Char.of_u32",
            Self::Utf8CharOfU32Unchecked => "Utf8Char.of_u32_unchecked",
            Self::StringToCodeUnits => "String.to_u16",
            Self::StringFromCodeUnits => "String.of_u16",
            Self::Utf8StringToBytes => "Utf8String.to_bytes",
            Self::Utf8StringFromBytes => "Utf8String.from_bytes",
            Self::Utf8StringAsBytes => "Utf8String.as_bytes",
            Self::Utf8StringIsValid => "Utf8String.is_valid",
            Self::Utf8StringFromSlice => "Utf8String.from_slice",
            Self::Utf8StringFromSliceLossy => "Utf8String.from_slice_lossy",
            Self::StringFromUtf8Lossy => "String.from_utf8_lossy",
            Self::Utf8StringValidateDetail => "Utf8String.__validate_detail",
            Self::Utf8StringBorrowValidBytes => "Utf8String.__borrow_valid_bytes",
            Self::Utf8StringFromValidSlice => "Utf8String.__from_valid_slice",
            Self::Utf8StringFromValidBytes => "Utf8String.__from_valid_bytes",
            Self::StringTryFromUtf8Slice => "String.__try_from_utf8_slice",
            Self::StringTryFromUtf8Owned => "String.__try_from_utf8_owned",
            Self::Utf8StringDecodeAt => "Utf8String.decode_at",
            Self::StringCompare => "String.compare",
            Self::StringFindFrom => "String.__find_from",
            Self::StringRfind => "String.__rfind",
            Self::StringSplitSingle => "String.__split_single",
            Self::StringReplaceSingle => "String.__replace_single",
            Self::Utf8StringCompare => "Utf8String.compare",
            Self::IntMin => "Int.min",
            Self::IntMax => "Int.max",
            Self::IntClamp => "Int.clamp",
            Self::IntAbs => "Int.abs",
            Self::IntUnsignedAbs => "Int.unsigned_abs",
            Self::IntAbsDiff => "Int.abs_diff",
            Self::IntCountOnes => "Int.count_ones",
            Self::IntLeadingZeros => "Int.leading_zeros",
            Self::IntTrailingZeros => "Int.trailing_zeros",
            Self::IntRotateLeft => "Int.rotate_left",
            Self::IntRotateRight => "Int.rotate_right",
            Self::IntSwapBytes => "Int.swap_bytes",
            Self::IntReverseBits => "Int.reverse_bits",
            Self::IntIsPowerOfTwo => "Int.is_power_of_two",
            Self::IntCheckedAdd => "Int.checked_add",
            Self::IntCheckedSub => "Int.checked_sub",
            Self::IntCheckedMul => "Int.checked_mul",
            Self::IntCheckedDiv => "Int.checked_div",
            Self::IntCheckedRem => "Int.checked_rem",
            Self::IntCheckedNeg => "Int.checked_neg",
            Self::IntSaturatingAdd => "Int.saturating_add",
            Self::IntSaturatingSub => "Int.saturating_sub",
            Self::IntSaturatingMul => "Int.saturating_mul",
            Self::IntWrappingPow => "Int.wrapping_pow",
            Self::IntWrappingAdd => "Int.wrapping_add",
            Self::IntWrappingSub => "Int.wrapping_sub",
            Self::IntWrappingMul => "Int.wrapping_mul",
            Self::IntWrappingNeg => "Int.wrapping_neg",
            Self::IntCheckedPow => "Int.checked_pow",
            Self::IntWideningMul => "Int.widening_mul",
            Self::IntGcd => "Int.gcd",
            Self::IntLcm => "Int.lcm",
            Self::IntCheckedGcd => "Int.checked_gcd",
            Self::IntCheckedLcm => "Int.checked_lcm",
            Self::IntDivFloor => "Int.div_floor",
            Self::IntRemFloor => "Int.rem_floor",
            Self::IntSelect => "Int.select",
            Self::BytesLoadU16Le => "Bytes.load_u16_le",
            Self::BytesLoadU16Be => "Bytes.load_u16_be",
            Self::BytesLoadU32Le => "Bytes.load_u32_le",
            Self::BytesLoadU32Be => "Bytes.load_u32_be",
            Self::BytesLoadU64Le => "Bytes.load_u64_le",
            Self::BytesLoadU64Be => "Bytes.load_u64_be",
            Self::BytesStoreU16Le => "Bytes.store_u16_le",
            Self::BytesStoreU16Be => "Bytes.store_u16_be",
            Self::BytesStoreU32Le => "Bytes.store_u32_le",
            Self::BytesStoreU32Be => "Bytes.store_u32_be",
            Self::BytesStoreU64Le => "Bytes.store_u64_le",
            Self::BytesStoreU64Be => "Bytes.store_u64_be",
            Self::BytesPushU16Le => "Bytes.push_u16_le",
            Self::BytesPushU16Be => "Bytes.push_u16_be",
            Self::BytesPushU32Le => "Bytes.push_u32_le",
            Self::BytesPushU32Be => "Bytes.push_u32_be",
            Self::BytesPushU64Le => "Bytes.push_u64_le",
            Self::BytesPushU64Be => "Bytes.push_u64_be",
            Self::BytesCopyWithinRepeat => "Bytes.copy_within_repeat",
            Self::BytesExtendRepeatWithin => "Bytes.extend_repeat_within",
            Self::BytesFindByte => "Bytes.find",
            Self::BytesFindByteFrom => "Bytes.find_from",
            Self::BytesFindByte2 => "Bytes.find_byte2",
            Self::BytesFindByte3 => "Bytes.find_byte3",
            Self::BytesRfindByte => "Bytes.rfind",
            Self::BytesFindSlice => "Bytes.find_sub",
            Self::BytesRfindSlice => "Bytes.rfind_sub",
            Self::BytesWriteI64Ascii => "Bytes.__write_i64_ascii",
            Self::BytesWriteU64Ascii => "Bytes.__write_u64_ascii",
            Self::BytesWriteU64HexAscii => "Bytes.__write_u64_hex_ascii",
            Self::ByteWriterFormatF64 => "ByteWriter.__format_f64",
            Self::ByteWriterFormatF64Fixed => "ByteWriter.__format_f64_fixed",
            Self::ByteWriterWriteVecI64 => "ByteWriter.__write_vec_i64",
            Self::ByteWriterWriteVecU64 => "ByteWriter.__write_vec_u64",
            Self::ByteWriterWriteVecHex => "ByteWriter.__write_vec_hex",
            Self::ByteWriterWriteVecF64 => "ByteWriter.__write_vec_f64",
            Self::ByteWriterWriteVecF64Fixed => "ByteWriter.__write_vec_f64_fixed",
            Self::ChecksumCrc32Update => "Checksum.__crc32_update",
            Self::ChecksumCrc32cUpdate => "Checksum.__crc32c_update",
            Self::ChecksumAdler32Update => "Checksum.__adler32_update",
            Self::OwnedDrop => "Owned.drop",
            Self::OwnedFunction => "Owned.function",
            Self::OwnedCall => "Owned.call",
            Self::Not => "not",
            Self::BoolLikely => "Bool.likely",
            Self::BoolUnlikely => "Bool.unlikely",
            Self::Ignore => "ignore",
            Self::ArenaNextId => "Arena.__next_id",
            Self::BumpArenaNew => "BumpArena.__new",
            Self::BumpArenaDrop => "BumpArena.__drop",
            Self::BumpArenaReset => "BumpArena.__reset",
            Self::BumpArenaAllocatedBytes => "BumpArena.__allocated_bytes",
            Self::BumpArenaCapacity => "BumpArena.__capacity",
            Self::BumpArenaAllocBytes => "BumpArena.__alloc_bytes",
            Self::BumpArenaCopySlice => "BumpArena.__copy_slice",
            Self::BumpArenaInitSlice => "BumpArena.__init_slice",
            Self::BumpArenaFillSlice => "BumpArena.__fill_slice",
            Self::BumpArenaAlloc => "BumpArena.__alloc",
            Self::RoutineScope => "Routine.scope",
            Self::AtomicCreate => "Atomic.create",
            Self::AtomicLoad => "Atomic.load",
            Self::AtomicStore => "Atomic.store",
            Self::AtomicSwap => "Atomic.swap",
            Self::AtomicCompareExchange => "Atomic.compare_exchange",
            Self::AtomicFetchAdd => "Atomic.fetch_add",
            Self::AtomicFetchSub => "Atomic.fetch_sub",
            Self::AtomicFetchAnd => "Atomic.fetch_and",
            Self::AtomicFetchOr => "Atomic.fetch_or",
            Self::AtomicFetchXor => "Atomic.fetch_xor",
            Self::AtomicIntoInner => "Atomic.into_inner",
            Self::MutexCreate => "Mutex.create",
            Self::MutexWith => "Mutex.with_lock",
            Self::MutexIntoInner => "Mutex.into_inner",
            Self::DataChannelBounded => "DataChannel.bounded",
            Self::DataChannelSend => "DataChannel.send",
            Self::DataChannelRecv => "DataChannel.recv",
            Self::DataChannelCloneSender => "DataChannel.clone_sender",
            Self::DataChannelCloseSender => "DataChannel.__close_sender",
            Self::DataChannelCloseReceiver => "DataChannel.__close_receiver",
            Self::RoutineGo => "Routine.go",
            Self::RoutineYield => "Routine.yield",
            Self::RoutineCount => "Routine.count",
            Self::RoutineMaxProcs => "Routine.max_procs",
            Self::RoutineCpuCount => "Routine.cpu_count",
            Self::RoutineWithLockedThread => "Routine.with_locked_thread",
            Self::MainThreadPost => "MainThread.post",
            Self::MainThreadAfter => "MainThread.after",
            Self::MainThreadIsCurrent => "MainThread.is_current",
            Self::ChannelMake => "Channel.make",
            Self::ChannelSend => "Channel.send",
            Self::ChannelRecv => "Channel.recv",
            Self::ChannelTrySend => "Channel.try_send",
            Self::ChannelTryRecv => "Channel.try_recv",
            Self::ChannelClose => "Channel.close",
            Self::ChannelLength => "Channel.len",
            Self::ChannelCapacity => "Channel.cap",
            Self::ChannelShare => "Channel.share",
            Self::ChannelRelease => "Channel.__release",
            Self::ChannelSendOnly => "Channel.send_only",
            Self::ChannelReceiveOnly => "Channel.receive_only",
            Self::SendOnlySend => "SendOnly.send",
            Self::SendOnlyTrySend => "SendOnly.try_send",
            Self::SendOnlyClose => "SendOnly.close",
            Self::SendOnlyLength => "SendOnly.len",
            Self::SendOnlyCapacity => "SendOnly.cap",
            Self::SendOnlyShare => "SendOnly.share",
            Self::SendOnlyRelease => "SendOnly.__release",
            Self::ReceiveOnlyRecv => "ReceiveOnly.recv",
            Self::ReceiveOnlyTryRecv => "ReceiveOnly.try_recv",
            Self::ReceiveOnlyLength => "ReceiveOnly.len",
            Self::ReceiveOnlyCapacity => "ReceiveOnly.cap",
            Self::ReceiveOnlyShare => "ReceiveOnly.share",
            Self::ReceiveOnlyRelease => "ReceiveOnly.__release",
            Self::TimeSleep => "Time.sleep",
            Self::TimeAfter => "Time.after",
            Self::TimeTick => "Time.tick",
            Self::TimeAfterFunc => "Time.after_func",
            Self::TimeNanosecond => "Time.nanosecond",
            Self::TimeMicrosecond => "Time.microsecond",
            Self::TimeMillisecond => "Time.millisecond",
            Self::TimeSecond => "Time.second",
            Self::TimeMinute => "Time.minute",
            Self::TimeHour => "Time.hour",
            Self::TimerCreate => "Timer.__create",
            Self::TimerChannel => "Timer.__channel",
            Self::TimerStop => "Timer.__stop",
            Self::TimerReset => "Timer.__reset",
            Self::TimerFree => "Timer.__free",
            Self::TickerCreate => "Ticker.__create",
            Self::TickerChannel => "Ticker.__channel",
            Self::TickerStop => "Ticker.__stop",
            Self::TickerReset => "Ticker.__reset",
            Self::TickerFree => "Ticker.__free",
            Self::WaitGroupCreate => "WaitGroup.create",
            Self::WaitGroupAdd => "WaitGroup.add",
            Self::WaitGroupWait => "WaitGroup.wait",
            Self::WaitGroupShare => "WaitGroup.share",
            Self::WaitGroupGo => "WaitGroup.go",
            Self::WaitGroupDrop => "WaitGroup.__drop",
            Self::OnceCreate => "Once.create",
            Self::OnceBegin => "Once.__begin",
            Self::OnceEnd => "Once.__end",
            Self::OnceDone => "Once.done",
            Self::OnceShare => "Once.share",
            Self::OnceDrop => "Once.__drop",
            Self::OnceValueCreate => "OnceValue.create",
            Self::OnceValueGet => "OnceValue.get",
            Self::OnceValueIntoInner => "OnceValue.into_inner",
            Self::RwMutexCreate => "RwMutex.create",
            Self::RwMutexWithRead => "RwMutex.with_read",
            Self::RwMutexWithWrite => "RwMutex.with_write",
            Self::RwMutexIntoInner => "RwMutex.into_inner",
            Self::CondCreate => "Cond.create",
            Self::CondWaitWith => "Cond.wait_with",
            Self::CondSignal => "Cond.signal",
            Self::CondBroadcast => "Cond.broadcast",
            Self::CondShare => "Cond.share",
            Self::CondDrop => "Cond.__drop",
            Self::SemaphoreCreate => "Semaphore.create",
            Self::SemaphoreAcquire => "Semaphore.acquire",
            Self::SemaphoreTryAcquire => "Semaphore.try_acquire",
            Self::SemaphoreRelease => "Semaphore.release",
            Self::SemaphoreShare => "Semaphore.share",
            Self::SemaphoreDrop => "Semaphore.__drop",
            Self::SyncMapReplace => "SyncMap.__replace",
            Self::ContextBackground => "Context.__background",
            Self::ContextWithCancel => "Context.__with_cancel",
            Self::ContextWithTimeout => "Context.__with_timeout",
            Self::ContextWithDeadline => "Context.__with_deadline",
            Self::ContextCancel => "Context.__cancel",
            Self::ContextDone => "Context.__done",
            Self::ContextErr => "Context.__err",
            Self::ContextDeadline => "Context.__deadline",
            Self::ContextShare => "Context.__share",
            Self::ContextRelease => "Context.__release",
            Self::ContextAfterFunc => "Context.__after_func",
            Self::ContextStopAfter => "Context.__stop_after",
            Self::ContextFreeAfter => "Context.__free_after",
            Self::BenchNow => "Bench.now",
            Self::BenchConsume => "Bench.consume",
            Self::AllocCounter => "Alloc.__counter",
            Self::GenSeed => "Gen.__seed",
            Self::GpuOpen => "Gpu.__open",
            Self::GpuFeatures => "Gpu.__features",
            Self::GpuRun => "Gpu.__run",
            Self::GpuSelect => "Gpu.__select",
            Self::GpuSelectOp => "Gpu.__select_op",
            Self::GpuRunMap2 => "Gpu.__run_map2",
            Self::GpuRunReduce => "Gpu.__run_reduce",
            Self::GpuRunMatmul => "Gpu.__run_matmul",
            Self::GpuLast => "Gpu.__last",
            Self::GpuSurface => "Gpu.__surface",
            Self::GpuResize => "Gpu.__resize",
            Self::GpuPresent => "Gpu.__present",
            Self::GpuSurfaceRelease => "Gpu.__surface_release",
            Self::DomainRun => "Domain.__run",
            Self::DomainMessage => "Domain.__message",
            Self::RcNew => "Rc.new",
            Self::RcNewCyclic => "Rc.new_cyclic",
            Self::RcShare => "Rc.share",
            Self::RcGet => "Rc.get",
            Self::RcStrongCount => "Rc.strong_count",
            Self::RcWeakCount => "Rc.weak_count",
            Self::RcTryUnwrap => "Rc.try_unwrap",
            Self::RcDowngrade => "Rc.downgrade",
            Self::RcUpgrade => "Rc.upgrade",
            Self::RcPtrEq => "Rc.ptr_eq",
            Self::ArcNew => "Arc.new",
            Self::ArcNewCyclic => "Arc.new_cyclic",
            Self::ArcShare => "Arc.share",
            Self::ArcGet => "Arc.get",
            Self::ArcStrongCount => "Arc.strong_count",
            Self::ArcWeakCount => "Arc.weak_count",
            Self::ArcTryUnwrap => "Arc.try_unwrap",
            Self::ArcDowngrade => "Arc.downgrade",
            Self::ArcUpgrade => "Arc.upgrade",
            Self::ArcPtrEq => "Arc.ptr_eq",
            #[cfg(test)]
            Self::TestAdd => "Int.test_add",
            #[cfg(test)]
            Self::TestUnsigned => "Int.test_unsigned",
            #[cfg(test)]
            Self::TestWiden => "Int.test_widen",
        }
    }

    pub fn scheme(self) -> BuiltinScheme {
        use BuiltinType::{Array, Concrete, Reference, Var};
        let a = || Var("a");
        #[cfg(test)]
        let integer = || BuiltinConstraint {
            class: "Integer",
            ty: a(),
        };
        let (parameters, result, constraints) = match self {
            Self::IOReadLine => (
                vec![Concrete(Type::Unit)],
                BuiltinType::Tuple(vec![
                    Concrete(Type::Integer(32, true)),
                    Array(Box::new(Concrete(Type::Integer(8, false)))),
                ]),
                Vec::new(),
            ),
            Self::IOWrite => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Reference(Box::new(Concrete(Type::Utf8String)), false),
                ],
                Concrete(Type::Integer(32, true)),
                Vec::new(),
            ),
            Self::OsRead
            | Self::OsArgs
            | Self::OsVersion
            | Self::OsExecutablePath
            | Self::OsRandom => {
                let owned = || {
                    BuiltinType::Tuple(vec![
                        Concrete(Type::I64),
                        Array(Box::new(Concrete(Type::Integer(8, false)))),
                    ])
                };
                let parameters = match self {
                    Self::OsRead => vec![
                        Concrete(Type::Integer(32, true)),
                        Reference(Box::new(Concrete(Type::Utf8String)), false),
                    ],
                    Self::OsArgs | Self::OsVersion | Self::OsExecutablePath => {
                        vec![Concrete(Type::Unit)]
                    }
                    _ => vec![Concrete(Type::I64)],
                };
                (parameters, owned(), Vec::new())
            }
            Self::OsWrite => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Reference(Box::new(Concrete(Type::Utf8String)), false),
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                        false,
                    ),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::OsClock => (
                vec![Concrete(Type::Integer(32, true))],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::OsSleep | Self::OsClose => {
                (vec![Concrete(Type::I64)], Concrete(Type::I64), Vec::new())
            }
            Self::OsMap => (
                vec![Reference(Box::new(Concrete(Type::Utf8String)), false)],
                BuiltinType::Tuple(vec![
                    Concrete(Type::I64),
                    Array(Box::new(Concrete(Type::Integer(8, false)))),
                ]),
                Vec::new(),
            ),
            Self::OsUnmap => (
                vec![Concrete(Type::I64), Concrete(Type::I64)],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::TensorCodecToBytes => (
                vec![Reference(Box::new(Array(Box::new(a()))), false)],
                Array(Box::new(Concrete(Type::Integer(8, false)))),
                vec![BuiltinConstraint {
                    class: "Numeric",
                    ty: a(),
                }],
            ),
            Self::TensorCodecOfBytes => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                        false,
                    ),
                ],
                Array(Box::new(a())),
                vec![BuiltinConstraint {
                    class: "Numeric",
                    ty: a(),
                }],
            ),
            Self::TensorIOMmapSlice => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(Box::new(Var("b")), false),
                ],
                Reference(Box::new(Array(Box::new(a()))), false),
                Vec::new(),
            ),
            Self::OsOpen => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Reference(Box::new(Concrete(Type::Utf8String)), false),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::OsSpawn => (
                vec![
                    Reference(Box::new(Concrete(Type::Utf8String)), false),
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                        false,
                    ),
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                        false,
                    ),
                ],
                BuiltinType::Tuple(vec![
                    Concrete(Type::I64),
                    Array(Box::new(Concrete(Type::Integer(8, false)))),
                ]),
                Vec::new(),
            ),
            Self::OsHandle => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                        false,
                    ),
                ],
                BuiltinType::Tuple(vec![
                    Concrete(Type::I64),
                    Array(Box::new(Concrete(Type::Integer(8, false)))),
                ]),
                Vec::new(),
            ),
            Self::OsReadInto => (
                vec![
                    Concrete(Type::I64),
                    Reference(
                        Box::new(BuiltinType::ArrayView(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::OsWriteSlice => (
                vec![
                    Concrete(Type::I64),
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                        false,
                    ),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::NetResolve
            | Self::NetOpen
            | Self::NetAccept
            | Self::NetRead
            | Self::NetOpenCtx
            | Self::NetAcceptCtx
            | Self::NetReadCtx => {
                let integers = |count: usize| vec![Concrete(Type::I64); count];
                let context_ref = || {
                    Reference(
                        Box::new(BuiltinType::Std {
                            module: "Context",
                            name: "Context",
                            args: Vec::new(),
                        }),
                        false,
                    )
                };
                let parameters = match self {
                    Self::NetResolve => vec![
                        Reference(Box::new(Concrete(Type::Utf8String)), false),
                        Concrete(Type::I64),
                    ],
                    Self::NetOpen => {
                        [vec![Concrete(Type::Integer(32, true))], integers(4)].concat()
                    }
                    Self::NetOpenCtx => [
                        vec![Concrete(Type::Integer(32, true))],
                        integers(3),
                        vec![context_ref()],
                    ]
                    .concat(),
                    Self::NetAccept => integers(2),
                    Self::NetAcceptCtx => vec![Concrete(Type::I64), context_ref()],
                    Self::NetReadCtx => [
                        vec![Concrete(Type::Integer(32, true))],
                        integers(2),
                        vec![context_ref()],
                    ]
                    .concat(),
                    _ => [vec![Concrete(Type::Integer(32, true))], integers(3)].concat(),
                };
                (
                    parameters,
                    BuiltinType::Tuple(vec![
                        Concrete(Type::I64),
                        Array(Box::new(Concrete(Type::Integer(8, false)))),
                    ]),
                    Vec::new(),
                )
            }
            Self::NetReadInto | Self::NetReadIntoCtx => (
                vec![
                    Concrete(Type::I64),
                    Reference(
                        Box::new(BuiltinType::ArrayView(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                    if self == Self::NetReadIntoCtx {
                        Reference(
                            Box::new(BuiltinType::Std {
                                module: "Context",
                                name: "Context",
                                args: Vec::new(),
                            }),
                            false,
                        )
                    } else {
                        Concrete(Type::I64)
                    },
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::NetWrite | Self::NetWriteCtx => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                        false,
                    ),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    if self == Self::NetWriteCtx {
                        Reference(
                            Box::new(BuiltinType::Std {
                                module: "Context",
                                name: "Context",
                                args: Vec::new(),
                            }),
                            false,
                        )
                    } else {
                        Concrete(Type::I64)
                    },
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::NetWriteVectored | Self::NetWriteVectoredCtx => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Reference(
                        Box::new(Array(Box::new(Reference(
                            Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                            false,
                        )))),
                        false,
                    ),
                    if self == Self::NetWriteVectoredCtx {
                        Reference(
                            Box::new(BuiltinType::Std {
                                module: "Context",
                                name: "Context",
                                args: Vec::new(),
                            }),
                            false,
                        )
                    } else {
                        Concrete(Type::I64)
                    },
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::NetOpenUnix | Self::NetOpenUnixCtx => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Reference(Box::new(Concrete(Type::Utf8String)), false),
                    if self == Self::NetOpenUnixCtx {
                        Reference(
                            Box::new(BuiltinType::Std {
                                module: "Context",
                                name: "Context",
                                args: Vec::new(),
                            }),
                            false,
                        )
                    } else {
                        Concrete(Type::I64)
                    },
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::NetAcceptUnix | Self::NetAcceptUnixCtx => (
                vec![
                    Concrete(Type::I64),
                    if self == Self::NetAcceptUnixCtx {
                        Reference(
                            Box::new(BuiltinType::Std {
                                module: "Context",
                                name: "Context",
                                args: Vec::new(),
                            }),
                            false,
                        )
                    } else {
                        Concrete(Type::I64)
                    },
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::NetSendFile => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::NetClose => (
                vec![Concrete(Type::Integer(32, true)), Concrete(Type::I64)],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::NetOption => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::NetClassify => (
                vec![Concrete(Type::Integer(32, true))],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::SimdSwizzle | Self::SimdSwizzleLanes16 => {
                let width = if self == Self::SimdSwizzle { 128 } else { 256 };
                let byte_vec = || {
                    Concrete(Type::Simd(crate::simd::SimdType {
                        bits: 8,
                        kind: crate::simd::SimdKind::Unsigned,
                        width,
                    }))
                };
                (vec![byte_vec(), byte_vec()], byte_vec(), Vec::new())
            }
            Self::SimdSplat
            | Self::SimdOfLanes2
            | Self::SimdOfLanes4
            | Self::SimdOfLanes8
            | Self::SimdOfLanes16
            | Self::SimdOfLanes32
            | Self::SimdExtract
            | Self::SimdReplace
            | Self::SimdLoad
            | Self::SimdStore
            | Self::SimdSum
            | Self::SimdEq
            | Self::SimdNe
            | Self::SimdLt
            | Self::SimdLe
            | Self::SimdGt
            | Self::SimdGe
            | Self::SimdSelect
            | Self::SimdAll
            | Self::SimdAny
            | Self::SimdToBitmask
            | Self::SimdSaturatingAdd
            | Self::SimdSaturatingSub
            | Self::SimdMin
            | Self::SimdMax
            | Self::SimdReduceMin
            | Self::SimdReduceMax
            | Self::SimdAlignr => {
                let count = match self {
                    Self::SimdOfLanes2 => Some(2),
                    Self::SimdOfLanes4 => Some(4),
                    Self::SimdOfLanes8 => Some(8),
                    Self::SimdOfLanes16 => Some(16),
                    Self::SimdOfLanes32 => Some(32),
                    _ => None,
                };
                let lane = || BuiltinType::SimdLane(Box::new(a()), count);
                let mask = || BuiltinType::SimdMask(Box::new(a()));
                let parameters = match self {
                    Self::SimdSplat => vec![lane()],
                    Self::SimdExtract => vec![a(), Concrete(Type::I64)],
                    Self::SimdReplace => vec![a(), Concrete(Type::I64), lane()],
                    Self::SimdAlignr => vec![a(), a(), Concrete(Type::I64)],
                    Self::SimdLoad => vec![
                        Reference(Box::new(Array(Box::new(lane()))), false),
                        Concrete(Type::I64),
                    ],
                    Self::SimdStore => vec![
                        Reference(Box::new(BuiltinType::ArrayView(Box::new(lane()))), true),
                        Concrete(Type::I64),
                        a(),
                    ],
                    Self::SimdSum
                    | Self::SimdReduceMin
                    | Self::SimdReduceMax
                    | Self::SimdAll
                    | Self::SimdAny
                    | Self::SimdToBitmask => {
                        vec![a()]
                    }
                    Self::SimdSelect => vec![mask(), a(), a()],
                    _ if count.is_some() => vec![lane(); usize::from(count.unwrap())],
                    _ => vec![a(), a()],
                };
                let result = match self {
                    Self::SimdExtract
                    | Self::SimdSum
                    | Self::SimdReduceMin
                    | Self::SimdReduceMax => lane(),
                    Self::SimdAll | Self::SimdAny => Concrete(Type::Bool),
                    Self::SimdToBitmask => Concrete(Type::Integer(32, false)),
                    Self::SimdStore => Concrete(Type::Unit),
                    Self::SimdEq
                    | Self::SimdNe
                    | Self::SimdLt
                    | Self::SimdLe
                    | Self::SimdGt
                    | Self::SimdGe => mask(),
                    _ => a(),
                };
                let class = match self {
                    Self::SimdAll | Self::SimdAny | Self::SimdToBitmask => "SimdMask",
                    Self::SimdAlignr => "SimdNumeric128",
                    Self::SimdSaturatingAdd
                    | Self::SimdSaturatingSub
                    | Self::SimdMin
                    | Self::SimdMax
                    | Self::SimdReduceMin
                    | Self::SimdReduceMax => "SimdInt",
                    Self::SimdLoad
                    | Self::SimdStore
                    | Self::SimdSum
                    | Self::SimdEq
                    | Self::SimdNe
                    | Self::SimdLt
                    | Self::SimdLe
                    | Self::SimdGt
                    | Self::SimdGe => "SimdNumeric",
                    _ => "SimdVector",
                };
                (
                    parameters,
                    result,
                    vec![BuiltinConstraint { class, ty: a() }],
                )
            }
            Self::StringToCodeUnits => (
                vec![Concrete(Type::String)],
                Array(Box::new(Concrete(Type::Integer(16, false)))),
                Vec::new(),
            ),
            Self::StringFromCodeUnits => (
                vec![Array(Box::new(Concrete(Type::Integer(16, false))))],
                Concrete(Type::String),
                Vec::new(),
            ),
            Self::Utf8StringToBytes => (
                vec![Concrete(Type::Utf8String)],
                Array(Box::new(Concrete(Type::Integer(8, false)))),
                Vec::new(),
            ),
            Self::Utf8StringFromBytes => (
                vec![Array(Box::new(Concrete(Type::Integer(8, false))))],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![Concrete(Type::Utf8String)],
                },
                Vec::new(),
            ),
            Self::Utf8StringAsBytes => (
                vec![Reference(Box::new(Concrete(Type::Utf8String)), false)],
                Reference(
                    Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                    false,
                ),
                Vec::new(),
            ),
            Self::Utf8StringIsValid => (
                vec![Reference(
                    Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                    false,
                )],
                Concrete(Type::Bool),
                Vec::new(),
            ),
            Self::Utf8StringFromSlice => (
                vec![Reference(
                    Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                    false,
                )],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![Concrete(Type::Utf8String)],
                },
                Vec::new(),
            ),
            Self::Utf8StringFromSliceLossy => (
                vec![Reference(
                    Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                    false,
                )],
                Concrete(Type::Utf8String),
                Vec::new(),
            ),
            Self::StringFromUtf8Lossy => (
                vec![Reference(
                    Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                    false,
                )],
                Concrete(Type::String),
                Vec::new(),
            ),
            Self::Utf8StringValidateDetail => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                        false,
                    ),
                ],
                BuiltinType::Tuple(vec![Concrete(Type::I64), Concrete(Type::I64)]),
                Vec::new(),
            ),
            Self::Utf8StringBorrowValidBytes => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                        false,
                    ),
                ],
                Reference(Box::new(Concrete(Type::Utf8String)), false),
                Vec::new(),
            ),
            Self::Utf8StringFromValidSlice => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(Box::new(Concrete(Type::Utf8String)), false),
                ],
                Concrete(Type::Utf8String),
                Vec::new(),
            ),
            Self::Utf8StringFromValidBytes => (
                vec![Array(Box::new(Concrete(Type::Integer(8, false))))],
                Concrete(Type::Utf8String),
                Vec::new(),
            ),
            Self::StringTryFromUtf8Slice => (
                vec![Reference(
                    Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                    false,
                )],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![Concrete(Type::String)],
                },
                Vec::new(),
            ),
            Self::StringTryFromUtf8Owned => (
                vec![Array(Box::new(Concrete(Type::Integer(8, false))))],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![Concrete(Type::String)],
                },
                Vec::new(),
            ),
            Self::Utf8StringDecodeAt => (
                vec![
                    Concrete(Type::I64),
                    Reference(Box::new(Concrete(Type::Utf8String)), false),
                ],
                BuiltinType::Tuple(vec![Concrete(Type::Utf8Char), Concrete(Type::I64)]),
                Vec::new(),
            ),
            Self::StringCompare | Self::Utf8StringCompare => {
                let ty = if self == Self::StringCompare {
                    Type::String
                } else {
                    Type::Utf8String
                };
                (
                    vec![
                        Reference(Box::new(Concrete(ty.clone())), false),
                        Reference(Box::new(Concrete(ty)), false),
                    ],
                    Concrete(Type::I64),
                    Vec::new(),
                )
            }
            Self::StringFindFrom => {
                let text = || Reference(Box::new(Concrete(Type::String)), false);
                let position = BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![Concrete(Type::I64)],
                };
                (
                    vec![Concrete(Type::I64), text(), text()],
                    position,
                    Vec::new(),
                )
            }
            Self::StringRfind => {
                let text = || Reference(Box::new(Concrete(Type::String)), false);
                let position = BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![Concrete(Type::I64)],
                };
                (vec![text(), text()], position, Vec::new())
            }
            Self::StringSplitSingle => {
                let text = || Reference(Box::new(Concrete(Type::String)), false);
                (
                    vec![text(), text()],
                    Array(Box::new(Concrete(Type::String))),
                    Vec::new(),
                )
            }
            Self::StringReplaceSingle => {
                let text = || Reference(Box::new(Concrete(Type::String)), false);
                (
                    vec![text(), text(), text()],
                    Concrete(Type::String),
                    Vec::new(),
                )
            }
            Self::CharToU16 => (
                vec![Concrete(Type::Char)],
                Concrete(Type::Integer(16, false)),
                Vec::new(),
            ),
            Self::CharOfU16 => (
                vec![Concrete(Type::Integer(16, false))],
                Concrete(Type::Char),
                Vec::new(),
            ),
            Self::Utf8CharToU32 => (
                vec![Concrete(Type::Utf8Char)],
                Concrete(Type::Integer(32, false)),
                Vec::new(),
            ),
            Self::Utf8CharOfU32Unchecked => (
                vec![Concrete(Type::Integer(32, false))],
                Concrete(Type::Utf8Char),
                Vec::new(),
            ),
            Self::Utf8CharOfU32 => (
                vec![Concrete(Type::Integer(32, false))],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![Concrete(Type::Utf8Char)],
                },
                Vec::new(),
            ),
            Self::SeqNext => {
                let sequence = BuiltinType::Std {
                    module: "Seq",
                    name: "Seq",
                    args: vec![a()],
                };
                let option = BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![a()],
                };
                (
                    vec![sequence.clone()],
                    BuiltinType::Tuple(vec![sequence, option]),
                    Vec::new(),
                )
            }
            Self::SeqState => {
                let env = BuiltinType::Var("e");
                let state = BuiltinType::Var("b");
                let sequence = BuiltinType::Std {
                    module: "Seq",
                    name: "Seq",
                    args: vec![a()],
                };
                let step_arg = BuiltinType::Tuple(vec![
                    Reference(Box::new(env.clone()), false),
                    state.clone(),
                ]);
                let next = BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![BuiltinType::Tuple(vec![state.clone(), a()])],
                };
                let step = BuiltinType::Function(vec![step_arg], Box::new(next));
                (vec![step, env, state], sequence, Vec::new())
            }
            Self::VecEmpty
            | Self::VecWithCapacity
            | Self::VecLength
            | Self::VecCapacity
            | Self::VecIsEmpty
            | Self::VecPush
            | Self::VecPushMut
            | Self::VecPop
            | Self::VecReserve
            | Self::VecTruncate
            | Self::VecClear
            | Self::VecSet
            | Self::VecSwap
            | Self::VecGet
            | Self::VecAt
            | Self::VecClone
            | Self::VecOfArray
            | Self::VecToArray
            | Self::VecView
            | Self::VecSetCapacity
            | Self::VecInsert
            | Self::VecSplice
            | Self::VecExtendSlice
            | Self::VecInsertSlice
            | Self::VecAsSlice
            | Self::VecAtMut
            | Self::VecExtendFromWithin
            | Self::VecPopMut
            | Self::VecClearMut
            | Self::VecTruncateMut
            | Self::VecReserveMut
            | Self::VecSetCapacityMut
            | Self::VecPushMutStd
            | Self::VecPushWithinStd
            | Self::WasmHeapFits
            | Self::VecTryCapacity
            | Self::VecCapMissing
            | Self::VecCapFailed
            | Self::VecGrowOneMut
            | Self::VecPushUnchecked
            | Self::VecAtUnchecked
            | Self::VecSetUnchecked
            | Self::VecPopUnchecked
            | Self::VecSliceWithLen
            | Self::VecMutSliceWithLen
            | Self::VecInsertAt
            | Self::VecRemoveAt
            | Self::VecSplitOff
            | Self::VecAppend
            | Self::VecIntoArray => {
                let vector = || BuiltinType::Vec(Box::new(a()));
                let borrowed = || Reference(Box::new(vector()), false);
                let exclusive = || Reference(Box::new(vector()), true);
                let slice = || Reference(Box::new(Array(Box::new(a()))), false);
                let option = || BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![a()],
                };
                let parameters = match self {
                    Self::VecEmpty => vec![],
                    Self::VecWithCapacity | Self::VecTryCapacity | Self::VecCapFailed => {
                        vec![Concrete(Type::I64)]
                    }
                    Self::VecLength
                    | Self::VecCapacity
                    | Self::VecIsEmpty
                    | Self::VecClone
                    | Self::VecCapMissing => {
                        vec![borrowed()]
                    }
                    Self::VecGet | Self::VecAt | Self::VecAtUnchecked | Self::VecSliceWithLen => {
                        vec![Concrete(Type::I64), borrowed()]
                    }
                    Self::VecPush => vec![a(), vector()],
                    Self::VecPushMut | Self::VecPushMutStd | Self::VecPushWithinStd => {
                        vec![a(), Reference(Box::new(vector()), true)]
                    }
                    Self::WasmHeapFits => vec![Concrete(Type::I64)],
                    Self::VecReserve
                    | Self::VecTruncate
                    | Self::VecSetCapacity
                    | Self::VecRemoveAt
                    | Self::VecSplitOff => {
                        vec![Concrete(Type::I64), vector()]
                    }
                    Self::VecSet | Self::VecInsert | Self::VecInsertAt => {
                        vec![Concrete(Type::I64), a(), vector()]
                    }
                    Self::VecAppend => vec![vector(), vector()],
                    Self::VecPushUnchecked | Self::VecSetUnchecked => {
                        vec![Concrete(Type::I64), a(), exclusive()]
                    }
                    Self::VecSwap => vec![Concrete(Type::I64), Concrete(Type::I64), vector()],
                    Self::VecSplice => vec![
                        Concrete(Type::I64),
                        Concrete(Type::I64),
                        Array(Box::new(a())),
                        vector(),
                    ],
                    Self::VecView => vec![Reference(Box::new(vector()), true)],
                    Self::VecOfArray => vec![Array(Box::new(a()))],
                    Self::VecExtendSlice => vec![slice(), exclusive()],
                    Self::VecInsertSlice => vec![Concrete(Type::I64), slice(), exclusive()],
                    Self::VecAsSlice => vec![borrowed()],
                    Self::VecAtMut | Self::VecPopUnchecked | Self::VecMutSliceWithLen => {
                        vec![Concrete(Type::I64), exclusive()]
                    }
                    Self::VecExtendFromWithin => {
                        vec![Concrete(Type::I64), Concrete(Type::I64), exclusive()]
                    }
                    Self::VecPopMut | Self::VecClearMut | Self::VecGrowOneMut => {
                        vec![exclusive()]
                    }
                    Self::VecTruncateMut | Self::VecReserveMut | Self::VecSetCapacityMut => {
                        vec![Concrete(Type::I64), exclusive()]
                    }
                    _ => vec![vector()],
                };
                let result = match self {
                    Self::VecLength | Self::VecCapacity | Self::VecGrowOneMut => {
                        Concrete(Type::I64)
                    }
                    Self::VecIsEmpty | Self::VecCapMissing => Concrete(Type::Bool),
                    Self::VecPushMut
                    | Self::VecPushMutStd
                    | Self::VecPushWithinStd
                    | Self::WasmHeapFits
                    | Self::VecCapFailed
                    | Self::VecPushUnchecked
                    | Self::VecSetUnchecked
                    | Self::VecExtendSlice
                    | Self::VecInsertSlice
                    | Self::VecExtendFromWithin
                    | Self::VecClearMut
                    | Self::VecTruncateMut
                    | Self::VecReserveMut
                    | Self::VecSetCapacityMut => Concrete(Type::Unit),
                    Self::VecPop => BuiltinType::Tuple(vec![vector(), option()]),
                    Self::VecRemoveAt => BuiltinType::Tuple(vec![vector(), a()]),
                    Self::VecSplitOff => BuiltinType::Tuple(vec![vector(), vector()]),
                    Self::VecGet | Self::VecPopMut => option(),
                    Self::VecAtUnchecked | Self::VecPopUnchecked => a(),
                    Self::VecAt => Reference(Box::new(a()), false),
                    Self::VecToArray | Self::VecIntoArray => Array(Box::new(a())),
                    Self::VecView | Self::VecMutSliceWithLen => {
                        Reference(Box::new(BuiltinType::ArrayView(Box::new(a()))), true)
                    }
                    Self::VecAsSlice | Self::VecSliceWithLen => slice(),
                    Self::VecAtMut => Reference(Box::new(a()), true),
                    _ => vector(),
                };
                let constraints = if matches!(
                    self,
                    Self::VecGet
                        | Self::VecAtUnchecked
                        | Self::VecClone
                        | Self::VecExtendSlice
                        | Self::VecInsertSlice
                        | Self::VecExtendFromWithin
                ) {
                    vec![BuiltinConstraint {
                        class: "Copy",
                        ty: a(),
                    }]
                } else {
                    Vec::new()
                };
                (parameters, result, constraints)
            }
            Self::ArrayConcat
            | Self::ArrayAppend
            | Self::ArrayToList
            | Self::ArraySortBy
            | Self::ArraySortWith
            | Self::ListMap
            | Self::ListMapRef
            | Self::ListReverse
            | Self::ListToArray
            | Self::ListFoldRef => {
                let list = || BuiltinType::List(Box::new(a()));
                let array = || Array(Box::new(a()));
                let borrowed = || Reference(Box::new(a()), false);
                let read_list = || Reference(Box::new(list()), false);
                let read_array = || Reference(Box::new(array()), false);
                let copy = vec![BuiltinConstraint {
                    class: "Copy",
                    ty: a(),
                }];
                match self {
                    Self::ArrayConcat => (
                        vec![Reference(Box::new(Array(Box::new(array()))), false)],
                        array(),
                        copy,
                    ),
                    Self::ArrayAppend => (vec![read_array(), read_array()], array(), copy),
                    Self::ArrayToList => (vec![read_array()], list(), copy),
                    Self::ArraySortBy => (
                        vec![
                            BuiltinType::Function(
                                vec![borrowed(), borrowed()],
                                Box::new(Concrete(Type::I64)),
                            ),
                            read_array(),
                        ],
                        array(),
                        copy,
                    ),
                    Self::ArraySortWith => (
                        vec![
                            BuiltinType::Function(vec![a(), a()], Box::new(Concrete(Type::I64))),
                            read_array(),
                        ],
                        array(),
                        copy,
                    ),
                    Self::ListMap | Self::ListMapRef => {
                        let input = if self == Self::ListMap {
                            a()
                        } else {
                            borrowed()
                        };
                        (
                            vec![
                                BuiltinType::Function(vec![input], Box::new(Var("b"))),
                                read_list(),
                            ],
                            BuiltinType::List(Box::new(Var("b"))),
                            if self == Self::ListMap {
                                copy
                            } else {
                                Vec::new()
                            },
                        )
                    }
                    Self::ListReverse => (vec![read_list()], list(), copy),
                    Self::ListToArray => (vec![read_list()], array(), copy),
                    Self::ListFoldRef => (
                        vec![
                            BuiltinType::Function(
                                vec![Var("state"), borrowed()],
                                Box::new(Var("state")),
                            ),
                            Var("state"),
                            read_list(),
                        ],
                        Var("state"),
                        Vec::new(),
                    ),
                    _ => unreachable!(),
                }
            }
            Self::ArraySet | Self::ArrayUpdate | Self::ArraySwap => {
                let second = match self {
                    Self::ArraySet => a(),
                    Self::ArrayUpdate => BuiltinType::Function(vec![a()], Box::new(a())),
                    _ => Concrete(Type::I64),
                };
                // The array comes last, so that a pipeline or a composition can pass it on.
                (
                    vec![Concrete(Type::I64), second, Array(Box::new(a()))],
                    Array(Box::new(a())),
                    Vec::new(),
                )
            }
            Self::ArrayWrite
            | Self::ArraySwapIn
            | Self::ArraySplitAtMut
            | Self::ArrayAtMut
            | Self::ArrayTryAtMut => {
                let view = || Reference(Box::new(BuiltinType::ArrayView(Box::new(a()))), true);
                match self {
                    Self::ArrayWrite => (
                        vec![Concrete(Type::I64), a(), view()],
                        Concrete(Type::Unit),
                        Vec::new(),
                    ),
                    Self::ArraySwapIn => (
                        vec![Concrete(Type::I64), Concrete(Type::I64), view()],
                        Concrete(Type::Unit),
                        Vec::new(),
                    ),
                    Self::ArrayAtMut => (
                        vec![Concrete(Type::I64), view()],
                        Reference(Box::new(a()), true),
                        Vec::new(),
                    ),
                    Self::ArrayTryAtMut => (
                        vec![Concrete(Type::I64), view()],
                        BuiltinType::Std {
                            module: "Maybe",
                            name: "Maybe",
                            args: vec![Reference(Box::new(a()), true)],
                        },
                        Vec::new(),
                    ),
                    _ => (
                        vec![Concrete(Type::I64), view()],
                        BuiltinType::Tuple(vec![view(), view()]),
                        Vec::new(),
                    ),
                }
            }
            // C21: zero-copy fixed-array borrow views of a shared or exclusive slice.
            Self::ArrayTryAsFixed
            | Self::ArrayTryAsFixedMut
            | Self::ArraySubFixed
            | Self::ArraySubFixedMut => {
                let mutable = matches!(self, Self::ArrayTryAsFixedMut | Self::ArraySubFixedMut);
                let slice = if mutable {
                    Reference(Box::new(BuiltinType::ArrayView(Box::new(a()))), true)
                } else {
                    Reference(Box::new(Array(Box::new(a()))), false)
                };
                let parameters = if matches!(self, Self::ArrayTryAsFixed | Self::ArrayTryAsFixedMut)
                {
                    vec![slice]
                } else {
                    vec![Concrete(Type::I64), slice]
                };
                let fixed_ref =
                    Reference(Box::new(BuiltinType::FixedArrayOf(Box::new(a()))), mutable);
                (
                    parameters,
                    BuiltinType::Std {
                        module: "Maybe",
                        name: "Maybe",
                        args: vec![fixed_ref],
                    },
                    Vec::new(),
                )
            }
            // C13: the bulk paths of the std `blit`, `fill` and `copy_within`, with the written slice
            // last. The value of a fill is borrowed, so the std loop that runs when the path declines
            // an element type does not clone it once more.
            Self::ArrayBlit | Self::ArrayFill | Self::ArrayCopyWithin => {
                let view = Reference(Box::new(BuiltinType::ArrayView(Box::new(a()))), true);
                let i64 = || Concrete(Type::I64);
                let parameters = match self {
                    Self::ArrayBlit => vec![
                        i64(),
                        i64(),
                        i64(),
                        Reference(Box::new(Array(Box::new(a()))), false),
                        view,
                    ],
                    Self::ArrayFill => vec![i64(), i64(), Reference(Box::new(a()), false), view],
                    _ => vec![i64(), i64(), i64(), view],
                };
                (
                    parameters,
                    Concrete(Type::Bool),
                    vec![BuiltinConstraint {
                        class: "Copy",
                        ty: a(),
                    }],
                )
            }
            // F17: the array comes last; the hint for writing asks for the exclusive slice that a
            // write would need.
            Self::ArrayPrefetchRead => (
                vec![
                    Concrete(Type::I64),
                    Reference(Box::new(Array(Box::new(a()))), false),
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::ArrayPrefetchWrite => (
                vec![
                    Concrete(Type::I64),
                    Reference(Box::new(BuiltinType::ArrayView(Box::new(a()))), true),
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::FixedArrayInit => (
                vec![BuiltinType::Function(
                    vec![Concrete(Type::I64)],
                    Box::new(a()),
                )],
                BuiltinType::FixedArrayOf(Box::new(a())),
                Vec::new(),
            ),
            Self::FixedFromRaw => (
                vec![BuiltinType::FixedRawOf(Box::new(a()))],
                a(),
                Vec::new(),
            ),
            Self::FixedToRaw => (
                vec![a()],
                BuiltinType::FixedRawOf(Box::new(a())),
                Vec::new(),
            ),
            Self::FixedScale => (vec![a()], Concrete(Type::I64), Vec::new()),
            Self::FixedDivExact
            | Self::FixedMulExact
            | Self::FixedCheckedAdd
            | Self::FixedCheckedSub
            | Self::FixedCheckedMul
            | Self::FixedCheckedDiv => (
                vec![a(), a()],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::FixedCheckedNeg => (
                vec![a()],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::FixedRescaleExact | Self::FixedRescaleRoundEven | Self::FixedRescaleTrunc => (
                vec![a()],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![Var("b")],
                },
                Vec::new(),
            ),
            Self::FixedMulTrunc
            | Self::FixedDivTrunc
            | Self::FixedSaturatingAdd
            | Self::FixedSaturatingSub
            | Self::FixedSaturatingMul
            | Self::FixedWrappingAdd
            | Self::FixedWrappingSub
            | Self::FixedMin
            | Self::FixedMax => (vec![a(), a()], a(), Vec::new()),
            Self::FixedClamp => (vec![a(), a(), a()], a(), Vec::new()),
            Self::FixedAbs
            | Self::FixedFloor
            | Self::FixedCeil
            | Self::FixedTrunc
            | Self::FixedRound
            | Self::FixedRoundEven => (vec![a()], a(), Vec::new()),
            Self::FixedScalarDiv => (
                vec![a(), BuiltinType::FixedRawOf(Box::new(a()))],
                a(),
                Vec::new(),
            ),
            Self::RationalMake => (
                vec![
                    BuiltinType::RationalIntOf(Box::new(a())),
                    BuiltinType::RationalIntOf(Box::new(a())),
                ],
                a(),
                Vec::new(),
            ),
            Self::RationalCheckedMake => (
                vec![
                    BuiltinType::RationalIntOf(Box::new(a())),
                    BuiltinType::RationalIntOf(Box::new(a())),
                ],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::RationalNum | Self::RationalDen => (
                vec![a()],
                BuiltinType::RationalIntOf(Box::new(a())),
                Vec::new(),
            ),
            Self::RationalToPair => (
                vec![a()],
                BuiltinType::Tuple(vec![
                    BuiltinType::RationalIntOf(Box::new(a())),
                    BuiltinType::RationalIntOf(Box::new(a())),
                ]),
                Vec::new(),
            ),
            Self::RationalReciprocal
            | Self::RationalAbs
            | Self::RationalFloor
            | Self::RationalCeil
            | Self::RationalTrunc
            | Self::RationalRound
            | Self::RationalRoundEven => (vec![a()], a(), Vec::new()),
            Self::RationalCheckedReciprocal => (
                vec![a()],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::RationalPowi => (vec![Concrete(Type::I32), a()], a(), Vec::new()),
            Self::RationalCheckedAdd
            | Self::RationalCheckedSub
            | Self::RationalCheckedMul
            | Self::RationalCheckedDiv => (
                vec![a(), a()],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::RationalApproximate => (
                vec![BuiltinType::RationalIntOf(Box::new(a())), a()],
                a(),
                Vec::new(),
            ),
            Self::RationalScalarOp => (
                vec![
                    a(),
                    BuiltinType::RationalIntOf(Box::new(a())),
                    Concrete(Type::I32),
                ],
                a(),
                Vec::new(),
            ),
            // The classes of the expected `dyn` type become constraints in `Checker::dyn_of`.
            Self::DynOf => (vec![a()], Var("b"), Vec::new()),
            Self::FnPtrOf => (vec![a()], BuiltinType::FnPtr(Box::new(a())), Vec::new()),
            Self::AnchorCreate
            | Self::AnchorRead
            | Self::AnchorUpdate
            | Self::AnchorRelease
            | Self::AnchorCreateShared
            | Self::AnchorReadShared
            | Self::AnchorDetach
            | Self::AnchorReleaseShared => self.anchor_scheme(),
            // M01: the type arguments are Objective-C classes, which `validate_objc_builtins`
            // checks where the program calls them; a scheme cannot say it.
            Self::ObjcRetain => (vec![Reference(Box::new(a()), false)], a(), Vec::new()),
            Self::ObjcUpcast => (
                vec![Reference(Box::new(a()), false)],
                Reference(Box::new(Var("b")), false),
                Vec::new(),
            ),
            Self::ObjcUpcastOwned => (vec![a()], Var("b"), Vec::new()),
            Self::ObjcDowncast => (
                vec![Reference(Box::new(a()), false)],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![Var("b")],
                },
                Vec::new(),
            ),
            Self::ObjcSel => (
                vec![Concrete(Type::String)],
                Concrete(Type::Handle(
                    crate::syntax::OBJC_SEL.into(),
                    HandleKind::Copy,
                )),
                Vec::new(),
            ),
            // M02: the expected type decides the result.
            Self::ObjcLiteral => (vec![Concrete(Type::String)], a(), Vec::new()),
            // M23: the class is the type argument, which `validate_objc_builtins` checks.
            Self::ObjcWeak => (
                vec![Reference(Box::new(a()), false)],
                BuiltinType::Std {
                    module: "ObjC",
                    name: "Weak",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::ObjcLoadWeak => (
                vec![Reference(
                    Box::new(BuiltinType::Std {
                        module: "ObjC",
                        name: "Weak",
                        args: vec![a()],
                    }),
                    false,
                )],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::ObjcCopyWeak => (
                vec![Reference(
                    Box::new(BuiltinType::Std {
                        module: "ObjC",
                        name: "Weak",
                        args: vec![a()],
                    }),
                    false,
                )],
                BuiltinType::Std {
                    module: "ObjC",
                    name: "Weak",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::ObjcSetState => (
                vec![
                    Concrete(Type::Integer(64, true)),
                    Reference(Box::new(a()), false),
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::ObjcBlock => (
                vec![a(), Concrete(Type::Integer(64, true))],
                BuiltinType::Std {
                    module: "ObjC",
                    name: "Block",
                    args: vec![Var("f")],
                },
                Vec::new(),
            ),
            Self::ObjcCopyBlock => (
                vec![Reference(
                    Box::new(BuiltinType::Std {
                        module: "ObjC",
                        name: "Block",
                        args: vec![Var("f")],
                    }),
                    false,
                )],
                BuiltinType::Std {
                    module: "ObjC",
                    name: "Block",
                    args: vec![Var("f")],
                },
                Vec::new(),
            ),
            Self::ObjcCallBlock => (
                vec![Reference(
                    Box::new(BuiltinType::Std {
                        module: "ObjC",
                        name: "Block",
                        args: vec![Var("f")],
                    }),
                    false,
                )],
                Var("f"),
                Vec::new(),
            ),
            Self::ComClone => (vec![Reference(Box::new(a()), false)], a(), Vec::new()),
            Self::ComCast => (
                vec![Reference(Box::new(a()), false)],
                BuiltinType::Std {
                    module: "Result",
                    name: "Result",
                    args: vec![Var("b"), Concrete(Type::I32)],
                },
                Vec::new(),
            ),
            Self::ComCreate => (
                vec![Concrete(Type::String), Concrete(Type::Integer(32, false))],
                BuiltinType::Std {
                    module: "Result",
                    name: "Result",
                    args: vec![a(), Concrete(Type::I32)],
                },
                Vec::new(),
            ),
            Self::ComIid => (
                vec![Concrete(Type::Unit)],
                BuiltinType::Std {
                    module: "Com",
                    name: "Iid",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::ComObject => (vec![Concrete(Type::I64), a()], Var("b"), Vec::new()),
            Self::ComAnchorError => (
                vec![BuiltinType::Std {
                    module: "Anchor",
                    name: "Error",
                    args: Vec::new(),
                }],
                Concrete(Type::I32),
                Vec::new(),
            ),
            Self::ZStringLiteral => (
                vec![Concrete(Type::String)],
                Reference(
                    Box::new(BuiltinType::Std {
                        module: "ZString",
                        name: "ZString",
                        args: Vec::new(),
                    }),
                    false,
                ),
                Vec::new(),
            ),
            Self::ZUtf8StringLiteral => (
                vec![Concrete(Type::String)],
                Reference(
                    Box::new(BuiltinType::Std {
                        module: "ZUtf8String",
                        name: "ZUtf8String",
                        args: Vec::new(),
                    }),
                    false,
                ),
                Vec::new(),
            ),
            Self::ListCons => (
                vec![a(), BuiltinType::List(Box::new(a()))],
                BuiltinType::List(Box::new(a())),
                Vec::new(),
            ),
            Self::ListTail => (
                vec![BuiltinType::List(Box::new(a()))],
                BuiltinType::List(Box::new(a())),
                Vec::new(),
            ),
            Self::IntMin
            | Self::IntMax
            | Self::IntClamp
            | Self::IntAbs
            | Self::IntUnsignedAbs
            | Self::IntAbsDiff
            | Self::IntCountOnes
            | Self::IntLeadingZeros
            | Self::IntTrailingZeros
            | Self::IntRotateLeft
            | Self::IntRotateRight
            | Self::IntSwapBytes
            | Self::IntReverseBits
            | Self::IntIsPowerOfTwo
            | Self::IntCheckedAdd
            | Self::IntCheckedSub
            | Self::IntCheckedMul
            | Self::IntCheckedDiv
            | Self::IntCheckedRem
            | Self::IntCheckedNeg
            | Self::IntSaturatingAdd
            | Self::IntSaturatingSub
            | Self::IntSaturatingMul
            | Self::IntWrappingPow
            | Self::IntWrappingAdd
            | Self::IntWrappingSub
            | Self::IntWrappingMul
            | Self::IntWrappingNeg
            | Self::IntCheckedPow
            | Self::IntWideningMul
            | Self::IntGcd
            | Self::IntLcm
            | Self::IntCheckedGcd
            | Self::IntCheckedLcm
            | Self::IntDivFloor
            | Self::IntRemFloor
            | Self::IntSelect => {
                let parameters = match self {
                    Self::IntAbs
                    | Self::IntUnsignedAbs
                    | Self::IntCountOnes
                    | Self::IntLeadingZeros
                    | Self::IntTrailingZeros
                    | Self::IntSwapBytes
                    | Self::IntReverseBits
                    | Self::IntIsPowerOfTwo
                    | Self::IntCheckedNeg
                    | Self::IntWrappingNeg => vec![a()],
                    Self::IntRotateLeft
                    | Self::IntRotateRight
                    | Self::IntWrappingPow
                    | Self::IntCheckedPow => vec![a(), Concrete(Type::I64)],
                    Self::IntClamp => vec![a(), a(), a()],
                    Self::IntSelect => vec![Concrete(Type::Bool), a(), a()],
                    _ => vec![a(), a()],
                };
                let result = match self {
                    Self::IntCountOnes | Self::IntLeadingZeros | Self::IntTrailingZeros => {
                        Concrete(Type::I64)
                    }
                    Self::IntIsPowerOfTwo => Concrete(Type::Bool),
                    Self::IntUnsignedAbs | Self::IntAbsDiff => {
                        BuiltinType::UnsignedOf(Box::new(a()))
                    }
                    Self::IntWideningMul => BuiltinType::WidenOf(Box::new(a())),
                    Self::IntCheckedAdd
                    | Self::IntCheckedSub
                    | Self::IntCheckedMul
                    | Self::IntCheckedDiv
                    | Self::IntCheckedRem
                    | Self::IntCheckedNeg
                    | Self::IntCheckedPow
                    | Self::IntCheckedGcd
                    | Self::IntCheckedLcm => BuiltinType::Std {
                        module: "Maybe",
                        name: "Maybe",
                        args: vec![a()],
                    },
                    _ => a(),
                };
                let class = match self {
                    Self::IntAbs
                    | Self::IntUnsignedAbs
                    | Self::IntCheckedNeg
                    | Self::IntWrappingNeg => "SignedInteger",
                    Self::IntIsPowerOfTwo => "UnsignedInteger",
                    _ => "Integer",
                };
                (
                    parameters,
                    result,
                    vec![BuiltinConstraint { class, ty: a() }],
                )
            }
            // D18: the bytes come last; a store writes into an exclusive slice, like `Array.write`.
            Self::BytesLoadU16Le
            | Self::BytesLoadU16Be
            | Self::BytesLoadU32Le
            | Self::BytesLoadU32Be
            | Self::BytesLoadU64Le
            | Self::BytesLoadU64Be
            | Self::BytesStoreU16Le
            | Self::BytesStoreU16Be
            | Self::BytesStoreU32Le
            | Self::BytesStoreU32Be
            | Self::BytesStoreU64Le
            | Self::BytesStoreU64Be => {
                let (bits, _, store) = self.bytes_word().expect("a Bytes word builtin");
                let byte = || Box::new(Concrete(Type::Integer(8, false)));
                let word = Concrete(Type::Integer(bits, false));
                if store {
                    (
                        vec![
                            Concrete(Type::I64),
                            word,
                            Reference(Box::new(BuiltinType::ArrayView(byte())), true),
                        ],
                        Concrete(Type::Unit),
                        Vec::new(),
                    )
                } else {
                    (
                        vec![
                            Concrete(Type::I64),
                            Reference(Box::new(Array(byte())), false),
                        ],
                        word,
                        Vec::new(),
                    )
                }
            }
            // C16: the word comes first and the vector that grows by its bytes last, as for `Vec.push_mut`.
            Self::BytesPushU16Le
            | Self::BytesPushU16Be
            | Self::BytesPushU32Le
            | Self::BytesPushU32Be
            | Self::BytesPushU64Le
            | Self::BytesPushU64Be => {
                let (bits, _) = self.bytes_push().expect("a Bytes push builtin");
                let bytes = BuiltinType::Vec(Box::new(Concrete(Type::Integer(8, false))));
                (
                    vec![
                        Concrete(Type::Integer(bits, false)),
                        Reference(Box::new(bytes), true),
                    ],
                    Concrete(Type::Unit),
                    Vec::new(),
                )
            }
            // D24: LZ77 periodic overlapping repeat copy on an exclusive byte slice or appending onto `Vec<ubyte>`,
            // with the written slice / vector last (D-59).
            Self::BytesCopyWithinRepeat => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(
                        Box::new(BuiltinType::ArrayView(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::BytesExtendRepeatWithin => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(
                        Box::new(BuiltinType::Vec(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            // D25: the bytes that are searched come last, after the start, the bytes or the needle that they look for.
            Self::BytesFindByte
            | Self::BytesFindByteFrom
            | Self::BytesFindByte2
            | Self::BytesFindByte3
            | Self::BytesRfindByte
            | Self::BytesFindSlice
            | Self::BytesRfindSlice => {
                let byte = || Concrete(Type::Integer(8, false));
                let bytes = || Reference(Box::new(Array(Box::new(byte()))), false);
                let parameters = match self {
                    Self::BytesFindByte | Self::BytesRfindByte => vec![byte(), bytes()],
                    Self::BytesFindByteFrom => vec![Concrete(Type::I64), byte(), bytes()],
                    Self::BytesFindByte2 => vec![byte(), byte(), bytes()],
                    Self::BytesFindByte3 => vec![byte(), byte(), byte(), bytes()],
                    _ => vec![bytes(), bytes()],
                };
                let position = BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![Concrete(Type::I64)],
                };
                (parameters, position, Vec::new())
            }
            // D20: private ASCII integer writers into an exclusive byte slice (`std/Bytes.tz`).
            Self::BytesWriteI64Ascii => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(
                        Box::new(BuiltinType::ArrayView(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::BytesWriteU64Ascii => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::Integer(64, false)),
                    Reference(
                        Box::new(BuiltinType::ArrayView(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::BytesWriteU64HexAscii => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::Integer(64, false)),
                    Concrete(Type::Bool),
                    Reference(
                        Box::new(BuiltinType::ArrayView(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            // D31: private zero-allocation `f64` ASCII formatters for `std/ByteWriter.tz`.
            Self::ByteWriterFormatF64 => (
                vec![
                    Concrete(Type::Binary(64)),
                    Reference(
                        Box::new(BuiltinType::ArrayView(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::ByteWriterFormatF64Fixed => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::Binary(64)),
                    Reference(
                        Box::new(BuiltinType::ArrayView(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::ByteWriterWriteVecI64 => (
                vec![
                    Concrete(Type::I64),
                    Reference(
                        Box::new(BuiltinType::Vec(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::ByteWriterWriteVecU64 => (
                vec![
                    Concrete(Type::Integer(64, false)),
                    Reference(
                        Box::new(BuiltinType::Vec(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::ByteWriterWriteVecHex => (
                vec![
                    Concrete(Type::Integer(64, false)),
                    Concrete(Type::Bool),
                    Reference(
                        Box::new(BuiltinType::Vec(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::ByteWriterWriteVecF64 => (
                vec![
                    Concrete(Type::Binary(64)),
                    Reference(
                        Box::new(BuiltinType::Vec(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::ByteWriterWriteVecF64Fixed => (
                vec![
                    Concrete(Type::I64),
                    Concrete(Type::Binary(64)),
                    Reference(
                        Box::new(BuiltinType::Vec(Box::new(Concrete(Type::Integer(
                            8, false,
                        ))))),
                        true,
                    ),
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::ChecksumCrc32Update
            | Self::ChecksumCrc32cUpdate
            | Self::ChecksumAdler32Update => (
                vec![
                    Concrete(Type::Integer(32, false)),
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                        false,
                    ),
                ],
                Concrete(Type::Integer(32, false)),
                Vec::new(),
            ),
            Self::MathSqrt
            | Self::MathFloor
            | Self::MathCeil
            | Self::MathTrunc
            | Self::MathRound
            | Self::MathRoundEven
            | Self::MathAbs
            | Self::MathMin
            | Self::MathMax
            | Self::MathClamp
            | Self::MathFma
            | Self::MathCopysign
            | Self::MathIsNan
            | Self::MathIsInfinite
            | Self::MathIsFinite
            | Self::MathSign
            | Self::MathSignbit
            | Self::MathPi
            | Self::MathE => {
                let count = match self {
                    Self::MathPi | Self::MathE => 0,
                    Self::MathMin | Self::MathMax | Self::MathCopysign => 2,
                    Self::MathClamp | Self::MathFma => 3,
                    _ => 1,
                };
                let result = if matches!(
                    self,
                    Self::MathIsNan | Self::MathIsInfinite | Self::MathIsFinite | Self::MathSignbit
                ) {
                    Concrete(Type::Bool)
                } else {
                    a()
                };
                (
                    vec![a(); count],
                    result,
                    vec![BuiltinConstraint {
                        class: "Float",
                        ty: a(),
                    }],
                )
            }
            Self::MathSin
            | Self::MathCos
            | Self::MathTan
            | Self::MathAsin
            | Self::MathAcos
            | Self::MathAtan
            | Self::MathAtan2
            | Self::MathExp
            | Self::MathExp2
            | Self::MathLog
            | Self::MathLog2
            | Self::MathLog10
            | Self::MathPow
            | Self::MathCbrt
            | Self::MathHypot
            | Self::MathSinh
            | Self::MathCosh
            | Self::MathTanh
            | Self::MathAsinh
            | Self::MathAcosh
            | Self::MathAtanh
            | Self::MathExpm1
            | Self::MathLog1p
            | Self::MathLogaddexp
            | Self::MathLogaddexp2
            | Self::MathSinc
            | Self::MathDegrees
            | Self::MathRadians
            | Self::MathFmod
            | Self::MathFloorDiv
            | Self::MathFloorMod
            | Self::MathIeeeRemainder
            | Self::MathModf
            | Self::MathFrexp
            | Self::MathLdexp
            | Self::MathNextafter => {
                let parameters = match self {
                    Self::MathLdexp => vec![a(), Concrete(Type::Integer(32, true))],
                    Self::MathAtan2
                    | Self::MathPow
                    | Self::MathHypot
                    | Self::MathLogaddexp
                    | Self::MathLogaddexp2
                    | Self::MathFmod
                    | Self::MathFloorDiv
                    | Self::MathFloorMod
                    | Self::MathIeeeRemainder
                    | Self::MathNextafter => vec![a(), a()],
                    _ => vec![a()],
                };
                let result = match self {
                    Self::MathModf => BuiltinType::Tuple(vec![a(), a()]),
                    Self::MathFrexp => {
                        BuiltinType::Tuple(vec![a(), Concrete(Type::Integer(32, true))])
                    }
                    _ => a(),
                };
                (
                    parameters,
                    result,
                    vec![BuiltinConstraint {
                        class: "Elementary",
                        ty: a(),
                    }],
                )
            }
            Self::Sqrt | Self::Floor | Self::Ceil | Self::Abs => {
                (vec![Concrete(Type::F64)], Concrete(Type::F64), Vec::new())
            }
            Self::UnicodeTableLength => {
                (vec![Concrete(Type::I64)], Concrete(Type::I64), Vec::new())
            }
            Self::UnicodeTableEntry => (
                vec![Concrete(Type::I64), Concrete(Type::I64)],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::ToFloat => (vec![Concrete(Type::I64)], Concrete(Type::F64), Vec::new()),
            Self::ToInt => (vec![Concrete(Type::F64)], Concrete(Type::I64), Vec::new()),
            Self::Assert | Self::ContractRequires | Self::ContractEnsures => {
                (vec![Concrete(Type::Bool)], Concrete(Type::Unit), Vec::new())
            }
            Self::DebugPrintString => (
                vec![Concrete(Type::String)],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::CloneString | Self::StringToWellFormed => (
                vec![Reference(Box::new(Concrete(Type::String)), false)],
                Concrete(Type::String),
                Vec::new(),
            ),
            Self::CloneUtf8String => (
                vec![Reference(Box::new(Concrete(Type::Utf8String)), false)],
                Concrete(Type::Utf8String),
                Vec::new(),
            ),
            Self::StringFromUtf8 => (
                vec![Reference(Box::new(Concrete(Type::Utf8String)), false)],
                Concrete(Type::String),
                Vec::new(),
            ),
            Self::Utf8StringFromString => (
                vec![Reference(Box::new(Concrete(Type::String)), false)],
                Concrete(Type::Utf8String),
                Vec::new(),
            ),
            Self::StringIsWellFormed => (
                vec![Reference(Box::new(Concrete(Type::String)), false)],
                Concrete(Type::Bool),
                Vec::new(),
            ),
            Self::ParallelInit => (
                vec![
                    Concrete(Type::I64),
                    BuiltinType::Function(vec![Concrete(Type::I64)], Box::new(a())),
                ],
                Array(Box::new(a())),
                vec![BuiltinConstraint {
                    class: "Send",
                    ty: a(),
                }],
            ),
            Self::ParallelInitWith => {
                let shared = || Reference(Box::new(Var("s")), false);
                (
                    vec![
                        Concrete(Type::I64),
                        shared(),
                        BuiltinType::Function(vec![shared(), Concrete(Type::I64)], Box::new(a())),
                    ],
                    Array(Box::new(a())),
                    vec![
                        BuiltinConstraint {
                            class: "Sync",
                            ty: Var("s"),
                        },
                        BuiltinConstraint {
                            class: "Send",
                            ty: a(),
                        },
                    ],
                )
            }
            Self::ParallelInitWithWorker => {
                let shared = || Reference(Box::new(Var("s")), false);
                let worker = || Var("w");
                let worker_mut = || Reference(Box::new(worker()), true);
                (
                    vec![
                        Concrete(Type::I64),
                        shared(),
                        BuiltinType::Function(vec![Concrete(Type::Unit)], Box::new(worker())),
                        BuiltinType::Function(
                            vec![shared(), worker_mut(), Concrete(Type::I64)],
                            Box::new(a()),
                        ),
                    ],
                    Array(Box::new(a())),
                    vec![
                        BuiltinConstraint {
                            class: "Sync",
                            ty: Var("s"),
                        },
                        BuiltinConstraint {
                            class: "Send",
                            ty: worker(),
                        },
                        BuiltinConstraint {
                            class: "Send",
                            ty: a(),
                        },
                    ],
                )
            }
            Self::ParallelMap | Self::ParallelMapRef => {
                let input = if self == Self::ParallelMapRef {
                    Reference(Box::new(a()), false)
                } else {
                    a()
                };
                let mut constraints = vec![
                    BuiltinConstraint {
                        class: "Send",
                        ty: a(),
                    },
                    BuiltinConstraint {
                        class: "Send",
                        ty: BuiltinType::Var("b"),
                    },
                ];
                if self == Self::ParallelMap {
                    constraints.push(BuiltinConstraint {
                        class: "Copy",
                        ty: a(),
                    });
                }
                (
                    vec![
                        BuiltinType::Function(vec![input], Box::new(BuiltinType::Var("b"))),
                        Reference(Box::new(Array(Box::new(a()))), false),
                    ],
                    Array(Box::new(BuiltinType::Var("b"))),
                    constraints,
                )
            }
            Self::ParallelReduce => (
                vec![
                    a(),
                    BuiltinType::Function(vec![a(), a()], Box::new(a())),
                    Reference(Box::new(Array(Box::new(a()))), false),
                ],
                a(),
                vec![
                    BuiltinConstraint {
                        class: "Copy",
                        ty: a(),
                    },
                    BuiltinConstraint {
                        class: "Send",
                        ty: a(),
                    },
                ],
            ),
            Self::ParallelForEachChunk => {
                let view = || Reference(Box::new(BuiltinType::ArrayView(Box::new(a()))), true);
                (
                    vec![
                        Concrete(Type::I64),
                        BuiltinType::Function(
                            vec![Concrete(Type::I64), view()],
                            Box::new(Concrete(Type::Unit)),
                        ),
                        view(),
                    ],
                    Concrete(Type::Unit),
                    vec![BuiltinConstraint {
                        class: "Send",
                        ty: a(),
                    }],
                )
            }
            Self::ParallelForEachChunkWith => {
                let shared = || Reference(Box::new(Var("s")), false);
                let view = || Reference(Box::new(BuiltinType::ArrayView(Box::new(a()))), true);
                (
                    vec![
                        Concrete(Type::I64),
                        shared(),
                        BuiltinType::Function(
                            vec![shared(), Concrete(Type::I64), view()],
                            Box::new(Concrete(Type::Unit)),
                        ),
                        view(),
                    ],
                    Concrete(Type::Unit),
                    vec![
                        BuiltinConstraint {
                            class: "Sync",
                            ty: Var("s"),
                        },
                        BuiltinConstraint {
                            class: "Send",
                            ty: a(),
                        },
                    ],
                )
            }
            Self::Unreachable => (vec![Concrete(Type::Unit)], a(), Vec::new()),
            Self::ToString => (
                vec![a()],
                Concrete(Type::String),
                vec![BuiltinConstraint {
                    class: "Display",
                    ty: a(),
                }],
            ),
            Self::Display => (
                vec![Reference(Box::new(a()), false)],
                Concrete(Type::String),
                Vec::new(),
            ),
            Self::Default => (Vec::new(), a(), Vec::new()),
            Self::Hash => (
                vec![Reference(Box::new(a()), false)],
                Concrete(Type::Integer(64, false)),
                Vec::new(),
            ),
            Self::HashMix => (
                vec![Concrete(Type::Integer(64, false)); 2],
                Concrete(Type::Integer(64, false)),
                Vec::new(),
            ),
            Self::DisplayQuoted => (
                vec![Reference(Box::new(a()), false)],
                Concrete(Type::String),
                vec![BuiltinConstraint {
                    class: "Display",
                    ty: a(),
                }],
            ),
            Self::Parse => (
                vec![Reference(Box::new(Concrete(Type::String)), false)],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::OwnedDrop | Self::Ignore | Self::BenchConsume => {
                (vec![a()], Concrete(Type::Unit), Vec::new())
            }
            Self::ArenaNextId | Self::BenchNow => (Vec::new(), Concrete(Type::I64), Vec::new()),
            Self::BumpArenaNew => (vec![Concrete(Type::I64)], Concrete(Type::I64), Vec::new()),
            Self::BumpArenaDrop => (vec![Concrete(Type::I64)], Concrete(Type::Unit), Vec::new()),
            Self::BumpArenaReset
            | Self::BumpArenaAllocatedBytes
            | Self::BumpArenaCapacity
            | Self::BumpArenaAllocBytes
            | Self::BumpArenaCopySlice
            | Self::BumpArenaInitSlice
            | Self::BumpArenaFillSlice
            | Self::BumpArenaAlloc => {
                let arena = || BuiltinType::Std {
                    module: "BumpArena",
                    name: "BumpArena",
                    args: Vec::new(),
                };
                let shared = || Reference(Box::new(arena()), false);
                let exclusive = || Reference(Box::new(arena()), true);
                let slice = || Reference(Box::new(Array(Box::new(a()))), false);
                let copy = vec![BuiltinConstraint {
                    class: "Copy",
                    ty: a(),
                }];
                match self {
                    Self::BumpArenaReset => (vec![exclusive()], Concrete(Type::Unit), Vec::new()),
                    Self::BumpArenaAllocatedBytes | Self::BumpArenaCapacity => {
                        (vec![shared()], Concrete(Type::I64), Vec::new())
                    }
                    Self::BumpArenaAllocBytes => (
                        vec![Concrete(Type::I64), shared()],
                        Reference(
                            Box::new(Array(Box::new(Concrete(Type::Integer(8, false))))),
                            false,
                        ),
                        Vec::new(),
                    ),
                    Self::BumpArenaCopySlice => (vec![slice(), shared()], slice(), copy),
                    Self::BumpArenaInitSlice => (
                        vec![
                            Concrete(Type::I64),
                            BuiltinType::Function(vec![Concrete(Type::I64)], Box::new(a())),
                            shared(),
                        ],
                        slice(),
                        copy,
                    ),
                    Self::BumpArenaFillSlice => {
                        (vec![Concrete(Type::I64), a(), shared()], slice(), copy)
                    }
                    Self::BumpArenaAlloc => {
                        (vec![a(), shared()], Reference(Box::new(a()), false), copy)
                    }
                    _ => unreachable!(),
                }
            }
            Self::AllocCounter => (vec![Concrete(Type::I64)], Concrete(Type::I64), Vec::new()),
            Self::GenSeed => (Vec::new(), Concrete(Type::Integer(64, false)), Vec::new()),
            Self::GpuOpen => (
                vec![Concrete(Type::Integer(32, true)); 2],
                Concrete(Type::Integer(32, true)),
                Vec::new(),
            ),
            Self::GpuFeatures => (Vec::new(), Concrete(Type::Integer(32, true)), Vec::new()),
            Self::GpuRun => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Concrete(Type::Integer(32, true)),
                    Reference(Box::new(Array(Box::new(a()))), false),
                    Concrete(Type::I64),
                ],
                Array(Box::new(Var("b"))),
                Vec::new(),
            ),
            Self::GpuSelect => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                ],
                Concrete(Type::Integer(32, true)),
                Vec::new(),
            ),
            Self::GpuSelectOp => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                ],
                Concrete(Type::Integer(32, true)),
                Vec::new(),
            ),
            Self::GpuRunMap2 => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Reference(Box::new(Array(Box::new(a()))), false),
                    Reference(Box::new(Array(Box::new(Var("b")))), false),
                    Concrete(Type::I64),
                ],
                Array(Box::new(Var("c"))),
                Vec::new(),
            ),
            Self::GpuRunReduce => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Reference(Box::new(Array(Box::new(a()))), false),
                ],
                a(),
                Vec::new(),
            ),
            Self::GpuRunMatmul => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(Box::new(Array(Box::new(a()))), false),
                    Reference(Box::new(Array(Box::new(a()))), false),
                ],
                Array(Box::new(a())),
                Vec::new(),
            ),
            Self::GpuLast => (Vec::new(), Concrete(Type::Integer(32, true)), Vec::new()),
            Self::GpuSurface => (
                vec![
                    Concrete(Type::Integer(32, true)),
                    Concrete(Type::I64),
                    Concrete(Type::I64),
                    Reference(
                        Box::new(Concrete(Type::Handle(
                            crate::syntax::OBJC_OBJECT.into(),
                            HandleKind::ObjcLocal,
                        ))),
                        false,
                    ),
                ],
                Concrete(Type::I64),
                Vec::new(),
            ),
            Self::GpuResize => (
                vec![Concrete(Type::I64); 3],
                Concrete(Type::Integer(32, true)),
                Vec::new(),
            ),
            Self::GpuPresent => (
                vec![
                    Reference(
                        Box::new(Array(Box::new(Concrete(Type::Integer(32, false))))),
                        false,
                    ),
                    Concrete(Type::I64),
                ],
                Concrete(Type::Integer(32, true)),
                Vec::new(),
            ),
            Self::GpuSurfaceRelease => {
                (vec![Concrete(Type::I64)], Concrete(Type::Unit), Vec::new())
            }
            Self::DomainRun => (
                vec![BuiltinType::Function(
                    vec![Concrete(Type::Unit)],
                    Box::new(a()),
                )],
                BuiltinType::Std {
                    module: "Result",
                    name: "Result",
                    args: vec![
                        a(),
                        BuiltinType::Tuple(vec![Concrete(Type::I64), Concrete(Type::I64)]),
                    ],
                },
                Vec::new(),
            ),
            Self::DomainMessage => (
                vec![Concrete(Type::I64)],
                Concrete(Type::String),
                Vec::new(),
            ),
            Self::RcNew
            | Self::RcNewCyclic
            | Self::RcShare
            | Self::RcGet
            | Self::RcStrongCount
            | Self::RcWeakCount
            | Self::RcTryUnwrap
            | Self::RcDowngrade
            | Self::RcUpgrade
            | Self::RcPtrEq
            | Self::ArcNew
            | Self::ArcNewCyclic
            | Self::ArcShare
            | Self::ArcGet
            | Self::ArcStrongCount
            | Self::ArcWeakCount
            | Self::ArcTryUnwrap
            | Self::ArcDowngrade
            | Self::ArcUpgrade
            | Self::ArcPtrEq => {
                let kind = self.shared_kind().expect("a shared pointer builtin");
                let strong = || BuiltinType::Shared(Box::new(a()), kind);
                let borrowed = || Reference(Box::new(strong()), false);
                match self.shared_operation() {
                    SharedOperation::New => (vec![a()], strong(), Vec::new()),
                    SharedOperation::NewCyclic => (
                        vec![BuiltinType::Function(
                            vec![BuiltinType::Shared(Box::new(a()), kind.weakened())],
                            Box::new(a()),
                        )],
                        strong(),
                        Vec::new(),
                    ),
                    SharedOperation::Share => (vec![borrowed()], strong(), Vec::new()),
                    SharedOperation::Get => (
                        vec![borrowed()],
                        Reference(Box::new(a()), false),
                        Vec::new(),
                    ),
                    SharedOperation::StrongCount | SharedOperation::WeakCount => {
                        (vec![borrowed()], Concrete(Type::I64), Vec::new())
                    }
                    SharedOperation::TryUnwrap => (
                        vec![strong()],
                        BuiltinType::Std {
                            module: "Result",
                            name: "Result",
                            args: vec![a(), strong()],
                        },
                        Vec::new(),
                    ),
                    SharedOperation::Downgrade => (
                        vec![borrowed()],
                        BuiltinType::Shared(Box::new(a()), kind.weakened()),
                        Vec::new(),
                    ),
                    SharedOperation::Upgrade => (
                        vec![Reference(
                            Box::new(BuiltinType::Shared(Box::new(a()), kind.weakened())),
                            false,
                        )],
                        BuiltinType::Std {
                            module: "Maybe",
                            name: "Maybe",
                            args: vec![strong()],
                        },
                        Vec::new(),
                    ),
                    SharedOperation::PtrEq => (
                        vec![borrowed(), borrowed()],
                        Concrete(Type::Bool),
                        Vec::new(),
                    ),
                }
            }
            Self::Not | Self::BoolLikely | Self::BoolUnlikely => {
                (vec![Concrete(Type::Bool)], Concrete(Type::Bool), Vec::new())
            }
            Self::OwnedFunction | Self::OwnedCall => {
                let run = BuiltinType::Function(vec![a()], Box::new(Var("b")));
                let owned = BuiltinType::Std {
                    module: "Owned",
                    name: "Function",
                    args: vec![a(), Var("b")],
                };
                if self == Self::OwnedFunction {
                    (vec![run], owned, Vec::new())
                } else {
                    (
                        vec![Reference(Box::new(owned), false), a()],
                        Var("b"),
                        Vec::new(),
                    )
                }
            }
            Self::RoutineScope
            | Self::AtomicCreate
            | Self::AtomicLoad
            | Self::AtomicStore
            | Self::AtomicSwap
            | Self::AtomicCompareExchange
            | Self::AtomicFetchAdd
            | Self::AtomicFetchSub
            | Self::AtomicFetchAnd
            | Self::AtomicFetchOr
            | Self::AtomicFetchXor
            | Self::AtomicIntoInner
            | Self::MutexCreate
            | Self::MutexWith
            | Self::MutexIntoInner
            | Self::DataChannelBounded
            | Self::DataChannelSend
            | Self::DataChannelRecv
            | Self::DataChannelCloneSender
            | Self::DataChannelCloseSender
            | Self::DataChannelCloseReceiver => self.sync_scheme(),
            Self::RoutineGo => (
                vec![BuiltinType::Std {
                    module: "Owned",
                    name: "Function",
                    args: vec![Concrete(Type::Unit), Concrete(Type::Unit)],
                }],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::RoutineYield => (vec![Concrete(Type::Unit)], Concrete(Type::Unit), Vec::new()),
            Self::RoutineCount | Self::RoutineMaxProcs | Self::RoutineCpuCount => {
                (vec![Concrete(Type::Unit)], Concrete(Type::I64), Vec::new())
            }
            Self::RoutineWithLockedThread | Self::ObjcWithAutoreleasePool => (
                vec![BuiltinType::Function(
                    vec![Concrete(Type::Unit)],
                    Box::new(Var("a")),
                )],
                Var("a"),
                Vec::new(),
            ),
            Self::ObjcExceptionName | Self::ObjcExceptionReason => (
                vec![Reference(
                    Box::new(Concrete(Type::Handle(
                        crate::syntax::OBJC_EXCEPTION.into(),
                        HandleKind::ObjcSync,
                    ))),
                    false,
                )],
                Concrete(Type::String),
                Vec::new(),
            ),
            Self::MainThreadPost => (
                vec![BuiltinType::Std {
                    module: "Owned",
                    name: "Function",
                    args: vec![Concrete(Type::Unit), Concrete(Type::Unit)],
                }],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::MainThreadAfter => (
                vec![
                    Concrete(Type::I64),
                    BuiltinType::Std {
                        module: "Owned",
                        name: "Function",
                        args: vec![Concrete(Type::Unit), Concrete(Type::Unit)],
                    },
                ],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            Self::MainThreadIsCurrent => {
                (vec![Concrete(Type::Unit)], Concrete(Type::Bool), Vec::new())
            }
            Self::ChannelMake
            | Self::ChannelSend
            | Self::ChannelRecv
            | Self::ChannelTrySend
            | Self::ChannelTryRecv
            | Self::ChannelClose
            | Self::ChannelLength
            | Self::ChannelCapacity
            | Self::ChannelShare
            | Self::ChannelRelease
            | Self::ChannelSendOnly
            | Self::ChannelReceiveOnly
            | Self::SendOnlySend
            | Self::SendOnlyTrySend
            | Self::SendOnlyClose
            | Self::SendOnlyLength
            | Self::SendOnlyCapacity
            | Self::SendOnlyShare
            | Self::SendOnlyRelease
            | Self::ReceiveOnlyRecv
            | Self::ReceiveOnlyTryRecv
            | Self::ReceiveOnlyLength
            | Self::ReceiveOnlyCapacity
            | Self::ReceiveOnlyShare
            | Self::ReceiveOnlyRelease => self.channel_scheme(),
            Self::TimeSleep
            | Self::TimeAfter
            | Self::TimeTick
            | Self::TimeAfterFunc
            | Self::TimeNanosecond
            | Self::TimeMicrosecond
            | Self::TimeMillisecond
            | Self::TimeSecond
            | Self::TimeMinute
            | Self::TimeHour
            | Self::TimerCreate
            | Self::TimerChannel
            | Self::TimerStop
            | Self::TimerReset
            | Self::TimerFree
            | Self::TickerCreate
            | Self::TickerChannel
            | Self::TickerStop
            | Self::TickerReset
            | Self::TickerFree => self.timer_scheme(),
            Self::WaitGroupCreate
            | Self::WaitGroupAdd
            | Self::WaitGroupWait
            | Self::WaitGroupShare
            | Self::WaitGroupGo
            | Self::WaitGroupDrop
            | Self::OnceCreate
            | Self::OnceBegin
            | Self::OnceEnd
            | Self::OnceDone
            | Self::OnceShare
            | Self::OnceDrop
            | Self::OnceValueCreate
            | Self::OnceValueGet
            | Self::OnceValueIntoInner
            | Self::RwMutexCreate
            | Self::RwMutexWithRead
            | Self::RwMutexWithWrite
            | Self::RwMutexIntoInner
            | Self::CondCreate
            | Self::CondWaitWith
            | Self::CondSignal
            | Self::CondBroadcast
            | Self::CondShare
            | Self::CondDrop
            | Self::SemaphoreCreate
            | Self::SemaphoreAcquire
            | Self::SemaphoreTryAcquire
            | Self::SemaphoreRelease
            | Self::SemaphoreShare
            | Self::SemaphoreDrop
            | Self::SyncMapReplace => self.wait_scheme(),
            Self::ContextBackground
            | Self::ContextWithCancel
            | Self::ContextWithTimeout
            | Self::ContextWithDeadline
            | Self::ContextCancel
            | Self::ContextDone
            | Self::ContextErr
            | Self::ContextDeadline
            | Self::ContextShare
            | Self::ContextRelease
            | Self::ContextAfterFunc
            | Self::ContextStopAfter
            | Self::ContextFreeAfter => self.context_scheme(),
            #[cfg(test)]
            Self::TestAdd => (vec![a(), a()], a(), vec![integer()]),
            #[cfg(test)]
            Self::TestUnsigned => (
                vec![a()],
                BuiltinType::UnsignedOf(Box::new(a())),
                vec![integer()],
            ),
            #[cfg(test)]
            Self::TestWiden => (
                vec![a()],
                BuiltinType::WidenOf(Box::new(a())),
                vec![integer()],
            ),
        };
        let mut variables = Vec::new();
        for ty in parameters.iter().chain([&result]) {
            ty.variables(&mut variables);
        }
        BuiltinScheme {
            parameters,
            result,
            variables,
            constraints,
        }
    }
}

impl BuiltinType {
    /// Appends the scheme variables in order of first appearance.
    pub(in crate::check) fn variables(&self, found: &mut Vec<&'static str>) {
        match self {
            Self::Var(name) => {
                if !found.contains(name) {
                    found.push(name);
                }
            }
            Self::Concrete(_) => {}
            Self::Std { args: types, .. } | Self::Tuple(types) => {
                types.iter().for_each(|ty| ty.variables(found))
            }
            Self::Array(ty)
            | Self::ArrayView(ty)
            | Self::List(ty)
            | Self::Vec(ty)
            | Self::FnPtr(ty)
            | Self::Shared(ty, _)
            | Self::Reference(ty, _)
            | Self::UnsignedOf(ty)
            | Self::WidenOf(ty)
            | Self::SimdLane(ty, _)
            | Self::SimdMask(ty)
            | Self::FixedArrayOf(ty)
            | Self::FixedRawOf(ty)
            | Self::RationalIntOf(ty) => ty.variables(found),
            Self::Function(parameters, result) => {
                parameters.iter().for_each(|ty| ty.variables(found));
                result.variables(found);
            }
        }
    }
}

/// What a shared pointer builtin does, the same for `Rc` and `Arc` (C10 Phase 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SharedOperation {
    New,
    NewCyclic,
    Share,
    Get,
    StrongCount,
    WeakCount,
    TryUnwrap,
    Downgrade,
    Upgrade,
    PtrEq,
}

impl Builtin {
    /// The strong pointer kind of an `Rc` or `Arc` builtin.
    pub(crate) fn shared_kind(self) -> Option<SharedKind> {
        if self.name().starts_with("Rc.") {
            Some(SharedKind::Rc)
        } else if self.name().starts_with("Arc.") {
            Some(SharedKind::Arc)
        } else {
            None
        }
    }

    pub(crate) fn shared_operation(self) -> SharedOperation {
        match self {
            Self::RcNew | Self::ArcNew => SharedOperation::New,
            Self::RcNewCyclic | Self::ArcNewCyclic => SharedOperation::NewCyclic,
            Self::RcShare | Self::ArcShare => SharedOperation::Share,
            Self::RcGet | Self::ArcGet => SharedOperation::Get,
            Self::RcStrongCount | Self::ArcStrongCount => SharedOperation::StrongCount,
            Self::RcWeakCount | Self::ArcWeakCount => SharedOperation::WeakCount,
            Self::RcTryUnwrap | Self::ArcTryUnwrap => SharedOperation::TryUnwrap,
            Self::RcDowngrade | Self::ArcDowngrade => SharedOperation::Downgrade,
            Self::RcUpgrade | Self::ArcUpgrade => SharedOperation::Upgrade,
            Self::RcPtrEq | Self::ArcPtrEq => SharedOperation::PtrEq,
            _ => unreachable!("not a shared pointer builtin"),
        }
    }

    pub(crate) fn is_bump_arena(self) -> bool {
        matches!(
            self,
            Self::BumpArenaNew
                | Self::BumpArenaDrop
                | Self::BumpArenaReset
                | Self::BumpArenaAllocatedBytes
                | Self::BumpArenaCapacity
                | Self::BumpArenaAllocBytes
                | Self::BumpArenaCopySlice
                | Self::BumpArenaInitSlice
                | Self::BumpArenaFillSlice
                | Self::BumpArenaAlloc
        )
    }

    pub(crate) fn requires_flat_bump_element(self) -> bool {
        matches!(
            self,
            Self::BumpArenaCopySlice
                | Self::BumpArenaInitSlice
                | Self::BumpArenaFillSlice
                | Self::BumpArenaAlloc
        )
    }

    pub(crate) fn is_parallel(self) -> bool {
        matches!(
            self,
            Self::ParallelInit
                | Self::ParallelInitWith
                | Self::ParallelInitWithWorker
                | Self::ParallelMap
                | Self::ParallelMapRef
                | Self::ParallelReduce
                | Self::ParallelForEachChunk
                | Self::ParallelForEachChunkWith
                | Self::RoutineScope
        )
    }

    /// The primary argument of a parallel operation that holds the callback.
    pub(crate) fn parallel_callback(self) -> usize {
        match self {
            Self::ParallelInitWithWorker => 3,
            Self::RoutineScope | Self::ParallelForEachChunkWith | Self::ParallelInitWith => 2,
            Self::ParallelInit | Self::ParallelReduce | Self::ParallelForEachChunk => 1,
            _ => 0,
        }
    }

    /// Whether argument `index` of a parallel operation is a callback that runs on workers.
    pub(crate) fn is_parallel_callback(self, index: usize) -> bool {
        match self {
            Self::ParallelInitWithWorker => matches!(index, 2 | 3),
            _ => index == self.parallel_callback(),
        }
    }

    /// The word of a `Bytes` load or store (D18): its width in bits, whether its bytes are in big-endian order, and
    /// whether it is a store.
    pub(crate) fn bytes_word(self) -> Option<(u16, bool, bool)> {
        Some(match self {
            Self::BytesLoadU16Le => (16, false, false),
            Self::BytesLoadU16Be => (16, true, false),
            Self::BytesLoadU32Le => (32, false, false),
            Self::BytesLoadU32Be => (32, true, false),
            Self::BytesLoadU64Le => (64, false, false),
            Self::BytesLoadU64Be => (64, true, false),
            Self::BytesStoreU16Le => (16, false, true),
            Self::BytesStoreU16Be => (16, true, true),
            Self::BytesStoreU32Le => (32, false, true),
            Self::BytesStoreU32Be => (32, true, true),
            Self::BytesStoreU64Le => (64, false, true),
            Self::BytesStoreU64Be => (64, true, true),
            _ => return None,
        })
    }

    /// The word of a `Bytes` push (C16): its width in bits and whether its bytes are in big-endian order.
    pub(crate) fn bytes_push(self) -> Option<(u16, bool)> {
        Some(match self {
            Self::BytesPushU16Le => (16, false),
            Self::BytesPushU16Be => (16, true),
            Self::BytesPushU32Le => (32, false),
            Self::BytesPushU32Be => (32, true),
            Self::BytesPushU64Le => (64, false),
            Self::BytesPushU64Be => (64, true),
            _ => return None,
        })
    }

    /// Whether this builtin is one of the D24 LZ77 periodic repeat-copy operations of `Bytes`.
    pub(crate) fn is_bytes_repeat(self) -> bool {
        matches!(
            self,
            Self::BytesCopyWithinRepeat | Self::BytesExtendRepeatWithin
        )
    }

    /// Whether this builtin is one of the byte searches of `Bytes` (D25), which `src/llvm_bytes_search.rs` lowers.
    pub(crate) fn is_bytes_search(self) -> bool {
        matches!(
            self,
            Self::BytesFindByte
                | Self::BytesFindByteFrom
                | Self::BytesFindByte2
                | Self::BytesFindByte3
                | Self::BytesRfindByte
                | Self::BytesFindSlice
                | Self::BytesRfindSlice
        )
    }

    /// Whether this builtin is one of the D27/PR40 private SIMD substring searches / split / replace of `String`.
    pub(crate) fn is_string_search(self) -> bool {
        matches!(
            self,
            Self::StringFindFrom
                | Self::StringRfind
                | Self::StringSplitSingle
                | Self::StringReplaceSingle
        )
    }

    /// Whether this builtin is one of the D20 private ASCII integer writers of `Bytes`.
    pub(crate) fn is_bytes_write_ascii(self) -> bool {
        matches!(
            self,
            Self::BytesWriteI64Ascii | Self::BytesWriteU64Ascii | Self::BytesWriteU64HexAscii
        )
    }

    /// Whether this builtin is one of the D31 private numeric formatters of `ByteWriter`.
    pub(crate) fn is_byte_writer(self) -> bool {
        matches!(
            self,
            Self::ByteWriterFormatF64
                | Self::ByteWriterFormatF64Fixed
                | Self::ByteWriterWriteVecI64
                | Self::ByteWriterWriteVecU64
                | Self::ByteWriterWriteVecHex
                | Self::ByteWriterWriteVecF64
                | Self::ByteWriterWriteVecF64Fixed
        )
    }

    /// Whether this builtin is one of the D21 private checksum primitives of `Checksum`.
    pub(crate) fn is_checksum(self) -> bool {
        matches!(
            self,
            Self::ChecksumCrc32Update | Self::ChecksumCrc32cUpdate | Self::ChecksumAdler32Update
        )
    }

    /// Whether this builtin is an `Atomic` operation, which the LLVM lowering emits inline as
    /// one atomic instruction (F10).
    pub(crate) fn is_atomic(self) -> bool {
        self.name().starts_with("Atomic.")
    }

    /// Whether this builtin is a `DataChannel` operation (the `Channel` of F10, renamed in TZ03),
    /// lowered to calls of the channel runtime
    /// (F10 Phase 2).
    pub(crate) fn is_data_channel(self) -> bool {
        self.name().starts_with("DataChannel.")
    }

    /// Whether this builtin is an operation of Go's `Channel` or of one of its direction handles
    /// `SendOnly` and `ReceiveOnly` (TZ03), lowered to calls of the tzroutine runtime.
    pub(crate) fn is_channel(self) -> bool {
        let name = self.name();
        name.starts_with("Channel.")
            || name.starts_with("SendOnly.")
            || name.starts_with("ReceiveOnly.")
    }

    /// Whether this is a function of the built-in module `ObjC`, which only a direct call names
    /// and the LLVM lowering emits inline (M01, M02, M23).
    pub(crate) fn is_objc(self) -> bool {
        matches!(
            self,
            Self::ObjcRetain
                | Self::ObjcUpcast
                | Self::ObjcUpcastOwned
                | Self::ObjcDowncast
                | Self::ObjcSel
                | Self::ObjcLiteral
                | Self::ObjcWeak
                | Self::ObjcLoadWeak
                | Self::ObjcCopyWeak
                | Self::ObjcSetState
                | Self::ObjcBlock
                | Self::ObjcCopyBlock
                | Self::ObjcCallBlock
        )
    }

    /// Whether a reached reference to this builtin needs the Objective-C runtime: the functions of
    /// `is_objc`, `ObjC.pool` (M10) and the readers of a caught exception (M05),
    /// which are ordinary function values.
    pub(crate) fn needs_objc_runtime(self) -> bool {
        self.is_objc()
            || matches!(
                self,
                Self::ObjcWithAutoreleasePool | Self::ObjcExceptionName | Self::ObjcExceptionReason
            )
    }

    /// Whether this is a built-in of `Com`, lowered inline in `llvm_com.rs` (W25/W26).
    pub(crate) fn is_com(self) -> bool {
        matches!(
            self,
            Self::ComClone
                | Self::ComCast
                | Self::ComCreate
                | Self::ComIid
                | Self::ComObject
                | Self::ComAnchorError
        )
    }

    pub(crate) fn is_anchor(self) -> bool {
        matches!(
            self,
            Self::AnchorCreate
                | Self::AnchorRead
                | Self::AnchorUpdate
                | Self::AnchorRelease
                | Self::AnchorCreateShared
                | Self::AnchorReadShared
                | Self::AnchorDetach
                | Self::AnchorReleaseShared
        )
    }

    #[inline(never)]
    pub(in crate::check) fn anchor_scheme(
        self,
    ) -> (Vec<BuiltinType>, BuiltinType, Vec<BuiltinConstraint>) {
        use BuiltinType::{Concrete, Function, Reference, Var};
        let a = || Var("a");
        let b = || Var("b");
        let std = |module: &'static str, name: &'static str, args| BuiltinType::Std {
            module,
            name,
            args,
        };
        let error = || std("Anchor", "Error", Vec::new());
        let result_of = |ok| std("Result", "Result", vec![ok, error()]);
        match self {
            Self::AnchorCreate => (vec![a()], std("Anchor", "Anchor", vec![a()]), Vec::new()),
            Self::AnchorRead | Self::AnchorReadShared => (
                vec![
                    Function(vec![Reference(Box::new(a()), false)], Box::new(b())),
                    Concrete(Type::I64),
                ],
                result_of(b()),
                Vec::new(),
            ),
            // Every thread may read the value at once, and the thread of the last read drops it.
            Self::AnchorCreateShared => (
                vec![a()],
                std("Anchor", "Shared", vec![a()]),
                vec![
                    BuiltinConstraint {
                        class: "Send",
                        ty: a(),
                    },
                    BuiltinConstraint {
                        class: "Sync",
                        ty: a(),
                    },
                ],
            ),
            Self::AnchorDetach => (vec![Concrete(Type::I64)], Concrete(Type::Unit), Vec::new()),
            Self::AnchorReleaseShared => {
                (vec![Concrete(Type::I64)], Concrete(Type::Bool), Vec::new())
            }
            Self::AnchorUpdate => (
                vec![Function(vec![a()], Box::new(a())), Concrete(Type::I64)],
                result_of(Concrete(Type::Unit)),
                Vec::new(),
            ),
            Self::AnchorRelease => (vec![Concrete(Type::I64)], Concrete(Type::Unit), Vec::new()),
            _ => unreachable!("not an Anchor builtin"),
        }
    }

    /// The operation of `Channel` that a `SendOnly` or `ReceiveOnly` builtin is (TZ03 Phase 2): the
    /// three handles hold the same block, so their code is the same; a conversion is a share.
    pub(crate) fn channel_operation(self) -> Self {
        match self {
            Self::SendOnlySend => Self::ChannelSend,
            Self::SendOnlyTrySend => Self::ChannelTrySend,
            Self::SendOnlyClose => Self::ChannelClose,
            Self::SendOnlyLength | Self::ReceiveOnlyLength => Self::ChannelLength,
            Self::SendOnlyCapacity | Self::ReceiveOnlyCapacity => Self::ChannelCapacity,
            Self::SendOnlyShare
            | Self::ReceiveOnlyShare
            | Self::ChannelSendOnly
            | Self::ChannelReceiveOnly => Self::ChannelShare,
            Self::SendOnlyRelease | Self::ReceiveOnlyRelease => Self::ChannelRelease,
            Self::ReceiveOnlyRecv => Self::ChannelRecv,
            Self::ReceiveOnlyTryRecv => Self::ChannelTryRecv,
            other => other,
        }
    }

    /// The schemes of `Channel.*`, `SendOnly.*` and `ReceiveOnly.*` (TZ03), kept out of `scheme` so
    /// that its frame stays small.
    #[inline(never)]
    pub(in crate::check) fn channel_scheme(
        self,
    ) -> (Vec<BuiltinType>, BuiltinType, Vec<BuiltinConstraint>) {
        use BuiltinType::{Concrete, Reference, Var};
        let a = || Var("a");
        let std = |module: &'static str, name: &'static str, args| BuiltinType::Std {
            module,
            name,
            args,
        };
        let channel = || std("Channel", "Channel", vec![a()]);
        let send_only = || std("SendOnly", "SendOnly", vec![a()]);
        let receive_only = || std("ReceiveOnly", "ReceiveOnly", vec![a()]);
        // The handle that the operation borrows: a `SendOnly.*` builtin takes a `SendOnly`.
        let handle = || {
            if self.name().starts_with("SendOnly.") {
                send_only()
            } else if self.name().starts_with("ReceiveOnly.") {
                receive_only()
            } else {
                channel()
            }
        };
        let borrowed = || Reference(Box::new(handle()), false);
        match self {
            Self::ChannelMake => (
                vec![Concrete(Type::I64)],
                channel(),
                vec![BuiltinConstraint {
                    class: "Send",
                    ty: a(),
                }],
            ),
            Self::ChannelSend | Self::SendOnlySend => {
                (vec![borrowed(), a()], Concrete(Type::Unit), Vec::new())
            }
            Self::ChannelRecv | Self::ReceiveOnlyRecv => (
                vec![borrowed()],
                std("Maybe", "Maybe", vec![a()]),
                Vec::new(),
            ),
            Self::ChannelTrySend | Self::SendOnlyTrySend => (
                vec![borrowed(), a()],
                std(
                    "Result",
                    "Result",
                    vec![Concrete(Type::Unit), std("Channel", "SendError", vec![a()])],
                ),
                Vec::new(),
            ),
            Self::ChannelTryRecv | Self::ReceiveOnlyTryRecv => (
                vec![borrowed()],
                std("Channel", "Received", vec![a()]),
                Vec::new(),
            ),
            Self::ChannelClose
            | Self::ChannelRelease
            | Self::SendOnlyClose
            | Self::SendOnlyRelease
            | Self::ReceiveOnlyRelease => (vec![borrowed()], Concrete(Type::Unit), Vec::new()),
            Self::ChannelLength
            | Self::ChannelCapacity
            | Self::SendOnlyLength
            | Self::SendOnlyCapacity
            | Self::ReceiveOnlyLength
            | Self::ReceiveOnlyCapacity => (vec![borrowed()], Concrete(Type::I64), Vec::new()),
            Self::ChannelShare | Self::SendOnlyShare | Self::ReceiveOnlyShare => {
                (vec![borrowed()], handle(), Vec::new())
            }
            Self::ChannelSendOnly => (vec![borrowed()], send_only(), Vec::new()),
            Self::ChannelReceiveOnly => (vec![borrowed()], receive_only(), Vec::new()),
            _ => unreachable!("not a Channel builtin"),
        }
    }

    /// Whether this builtin is an operation of `MainThread` (M09), lowered to calls of the
    /// main-thread runtime (`src/runtime/mainthread-darwin.c`).
    pub(crate) fn is_main_thread(self) -> bool {
        matches!(
            self,
            Self::MainThreadPost | Self::MainThreadAfter | Self::MainThreadIsCurrent
        )
    }

    /// Whether this builtin is a `Routine` operation, lowered to calls of the tzroutine runtime (TZ02).
    pub(crate) fn is_routine(self) -> bool {
        self.name().starts_with("Routine.") && self != Self::RoutineScope
    }

    /// Whether this builtin is `Routine.scope` (TZ11): a parallel operation whose children share a
    /// borrow and return a result each.
    pub(crate) fn is_scope(self) -> bool {
        self == Self::RoutineScope
    }

    /// Whether this builtin is an operation of the timers (TZ05): `Time.sleep`, `after`, `tick`,
    /// `after_func` and the lengths, and the `Timer` and `Ticker` handles, lowered to calls of the
    /// tzroutine runtime's timers.
    pub(crate) fn is_timer(self) -> bool {
        matches!(
            self,
            Self::TimeSleep
                | Self::TimeAfter
                | Self::TimeTick
                | Self::TimeAfterFunc
                | Self::TimeNanosecond
                | Self::TimeMicrosecond
                | Self::TimeMillisecond
                | Self::TimeSecond
                | Self::TimeMinute
                | Self::TimeHour
                | Self::TimerCreate
                | Self::TimerChannel
                | Self::TimerStop
                | Self::TimerReset
                | Self::TimerFree
                | Self::TickerCreate
                | Self::TickerChannel
                | Self::TickerStop
                | Self::TickerReset
                | Self::TickerFree
        )
    }

    /// Whether a reference to this builtin can start a tzroutine, so that the boundaries of the
    /// program wait for the tzroutines spawned in them (TZ02; TZ05, TZ06 and TZ07 add theirs). A
    /// timer other than `Time.sleep`'s is listed in its boundary, whose end stops it (TZ05), so the
    /// operations of the timers count too: only the scheduler has the timers (not the one thread of
    /// the default WebAssembly target, until TZ09). So do the operations of `Context` (TZ07), whose
    /// deadlines are timers and whose `after_func` spawns.
    pub(crate) fn spawns(self) -> bool {
        matches!(
            self,
            Self::RoutineGo | Self::WaitGroupGo | Self::RoutineScope
        ) || (self.is_timer() && self != Self::TimeSleep && self.length_nanoseconds().is_none())
            || self.is_context()
    }

    /// The value in nanoseconds of the lengths `Time.nanosecond` .. `Time.hour` (TZ05).
    pub(crate) fn length_nanoseconds(self) -> Option<i64> {
        Some(match self {
            Self::TimeNanosecond => 1,
            Self::TimeMicrosecond => 1_000,
            Self::TimeMillisecond => 1_000_000,
            Self::TimeSecond => 1_000_000_000,
            Self::TimeMinute => 60_000_000_000,
            Self::TimeHour => 3_600_000_000_000,
            _ => return None,
        })
    }

    /// Whether this builtin is an operation of the sync types of TZ06 (`WaitGroup`, `Once`,
    /// `OnceValue`, `RwMutex`, `Cond`, `Semaphore`), which only a program that uses the tzroutine
    /// runtime reaches.
    pub(crate) fn is_wait(self) -> bool {
        matches!(
            self.name().split('.').next(),
            Some("WaitGroup" | "Once" | "OnceValue" | "RwMutex" | "Cond" | "Semaphore" | "SyncMap")
        )
    }

    /// The schemes of the sync types of TZ06, kept out of `scheme` so that its frame stays small.
    #[inline(never)]
    pub(in crate::check) fn wait_scheme(
        self,
    ) -> (Vec<BuiltinType>, BuiltinType, Vec<BuiltinConstraint>) {
        use BuiltinType::{Concrete, Reference, Var};
        let a = || Var("a");
        let b = || Var("b");
        let constraint = |class, ty| BuiltinConstraint { class, ty };
        let std = |module: &'static str, name: &'static str, args| BuiltinType::Std {
            module,
            name,
            args,
        };
        let module = self.name().split('.').next().expect("a qualified name");
        // The handle of the module: its record, of 'a for the cells.
        let handle = || match module {
            "WaitGroup" => std("WaitGroup", "WaitGroup", Vec::new()),
            "Once" => std("Once", "Once", Vec::new()),
            "OnceValue" => std("OnceValue", "OnceValue", vec![a()]),
            "RwMutex" => std("RwMutex", "RwMutex", vec![a()]),
            "Cond" => std("Cond", "Cond", Vec::new()),
            _ => std("Semaphore", "Semaphore", Vec::new()),
        };
        let borrowed = || Reference(Box::new(handle()), false);
        let unit = || Concrete(Type::Unit);
        let int = || Concrete(Type::I64);
        let callback = |argument: BuiltinType, result: BuiltinType| {
            BuiltinType::Function(vec![argument], Box::new(result))
        };
        match self {
            Self::WaitGroupCreate | Self::OnceCreate | Self::OnceValueCreate | Self::CondCreate => {
                (vec![unit()], handle(), Vec::new())
            }
            Self::SemaphoreCreate => (vec![int()], handle(), Vec::new()),
            Self::WaitGroupAdd | Self::SemaphoreAcquire | Self::SemaphoreRelease => {
                (vec![borrowed(), int()], unit(), Vec::new())
            }
            Self::SemaphoreTryAcquire => {
                (vec![borrowed(), int()], Concrete(Type::Bool), Vec::new())
            }
            Self::WaitGroupWait
            | Self::WaitGroupDrop
            | Self::OnceEnd
            | Self::OnceDrop
            | Self::CondSignal
            | Self::CondBroadcast
            | Self::CondDrop
            | Self::SemaphoreDrop => (vec![borrowed()], unit(), Vec::new()),
            Self::OnceBegin | Self::OnceDone => {
                (vec![borrowed()], Concrete(Type::Bool), Vec::new())
            }
            Self::WaitGroupShare | Self::OnceShare | Self::CondShare | Self::SemaphoreShare => {
                (vec![borrowed()], handle(), Vec::new())
            }
            Self::WaitGroupGo => (
                vec![borrowed(), std("Owned", "Function", vec![unit(), unit()])],
                unit(),
                Vec::new(),
            ),
            Self::OnceValueGet => (
                vec![borrowed(), callback(unit(), a())],
                Reference(Box::new(a()), false),
                vec![constraint("Send", a()), constraint("Sync", a())],
            ),
            Self::OnceValueIntoInner => {
                (vec![handle()], std("Maybe", "Maybe", vec![a()]), Vec::new())
            }
            Self::RwMutexCreate => (vec![a()], handle(), vec![constraint("Send", a())]),
            Self::RwMutexWithRead => (
                vec![borrowed(), callback(Reference(Box::new(a()), false), b())],
                b(),
                vec![constraint("Send", b())],
            ),
            Self::RwMutexWithWrite => (
                vec![borrowed(), callback(Reference(Box::new(a()), true), b())],
                b(),
                vec![constraint("Send", b())],
            ),
            Self::RwMutexIntoInner => (vec![handle()], a(), Vec::new()),
            Self::CondWaitWith => (
                vec![
                    borrowed(),
                    Reference(Box::new(std("Mutex", "Mutex", vec![a()])), false),
                    callback(Reference(Box::new(a()), false), Concrete(Type::Bool)),
                    callback(Reference(Box::new(a()), true), b()),
                ],
                b(),
                vec![constraint("Send", b())],
            ),
            Self::SyncMapReplace => (vec![a(), Reference(Box::new(a()), true)], a(), Vec::new()),
            _ => unreachable!("not a sync builtin of TZ06"),
        }
    }

    /// Whether this builtin is an operation of `Context` (TZ07), lowered to calls of the tzroutine
    /// runtime's contexts.
    pub(crate) fn is_context(self) -> bool {
        self.name().starts_with("Context.")
    }

    /// The schemes of `Context` (TZ07), kept out of `scheme` so that its frame stays small.
    #[inline(never)]
    pub(in crate::check) fn context_scheme(
        self,
    ) -> (Vec<BuiltinType>, BuiltinType, Vec<BuiltinConstraint>) {
        use BuiltinType::{Concrete, Reference};
        let std = |module: &'static str, name: &'static str, args| BuiltinType::Std {
            module,
            name,
            args,
        };
        let context = || std("Context", "Context", Vec::new());
        let borrowed = || Reference(Box::new(context()), false);
        let after = || std("Context", "AfterFunc", Vec::new());
        let unit = || Concrete(Type::Unit);
        let int = || Concrete(Type::I64);
        match self {
            Self::ContextBackground => (vec![unit()], context(), Vec::new()),
            Self::ContextWithCancel | Self::ContextShare => {
                (vec![borrowed()], context(), Vec::new())
            }
            Self::ContextWithTimeout | Self::ContextWithDeadline => {
                (vec![borrowed(), int()], context(), Vec::new())
            }
            Self::ContextCancel | Self::ContextRelease => (vec![borrowed()], unit(), Vec::new()),
            Self::ContextDone => (
                vec![borrowed()],
                std("Channel", "Channel", vec![unit()]),
                Vec::new(),
            ),
            Self::ContextErr | Self::ContextDeadline => (vec![borrowed()], int(), Vec::new()),
            Self::ContextAfterFunc => (
                vec![borrowed(), std("Owned", "Function", vec![unit(), unit()])],
                after(),
                Vec::new(),
            ),
            Self::ContextStopAfter => (
                vec![Reference(Box::new(after()), false)],
                Concrete(Type::Bool),
                Vec::new(),
            ),
            Self::ContextFreeAfter => (
                vec![Reference(Box::new(after()), false)],
                unit(),
                Vec::new(),
            ),
            _ => unreachable!("not a Context builtin"),
        }
    }

    /// The schemes of the timers (TZ05), kept out of `scheme` so that its frame stays small.
    #[inline(never)]
    pub(in crate::check) fn timer_scheme(
        self,
    ) -> (Vec<BuiltinType>, BuiltinType, Vec<BuiltinConstraint>) {
        use BuiltinType::{Concrete, Reference};
        let std = |module: &'static str, name: &'static str, args| BuiltinType::Std {
            module,
            name,
            args,
        };
        let channel = || std("Channel", "Channel", vec![Concrete(Type::I64)]);
        let timer = || std("Timer", "Timer", Vec::new());
        let ticker = || std("Ticker", "Ticker", Vec::new());
        let handle = || {
            if self.name().starts_with("Ticker.") {
                Reference(Box::new(ticker()), false)
            } else {
                Reference(Box::new(timer()), false)
            }
        };
        let nanoseconds = || Concrete(Type::I64);
        match self {
            _ if self.length_nanoseconds().is_some() => (Vec::new(), nanoseconds(), Vec::new()),
            Self::TimeSleep => (vec![nanoseconds()], Concrete(Type::Unit), Vec::new()),
            Self::TimeAfter | Self::TimeTick => (vec![nanoseconds()], channel(), Vec::new()),
            Self::TimeAfterFunc => (
                vec![
                    nanoseconds(),
                    std(
                        "Owned",
                        "Function",
                        vec![Concrete(Type::Unit), Concrete(Type::Unit)],
                    ),
                ],
                timer(),
                Vec::new(),
            ),
            Self::TimerCreate => (vec![nanoseconds()], timer(), Vec::new()),
            Self::TickerCreate => (vec![nanoseconds()], ticker(), Vec::new()),
            Self::TimerChannel | Self::TickerChannel => (vec![handle()], channel(), Vec::new()),
            Self::TimerStop => (vec![handle()], Concrete(Type::Bool), Vec::new()),
            Self::TimerReset => (
                vec![handle(), nanoseconds()],
                Concrete(Type::Bool),
                Vec::new(),
            ),
            Self::TickerStop | Self::TimerFree | Self::TickerFree => {
                (vec![handle()], Concrete(Type::Unit), Vec::new())
            }
            Self::TickerReset => (
                vec![handle(), nanoseconds()],
                Concrete(Type::Unit),
                Vec::new(),
            ),
            _ => unreachable!("not a timer builtin"),
        }
    }

    /// The schemes of `Routine.scope`, `Atomic.*`, and `Mutex.*` (F10), kept out of `scheme` so
    /// that its frame stays small.
    #[inline(never)]
    pub(in crate::check) fn sync_scheme(
        self,
    ) -> (Vec<BuiltinType>, BuiltinType, Vec<BuiltinConstraint>) {
        use BuiltinType::{Array, Concrete, Reference, Var};
        let a = || Var("a");
        let constraint = |class, ty| BuiltinConstraint { class, ty };
        let atomic = || BuiltinType::Std {
            module: "Atomic",
            name: "Atomic",
            args: vec![a()],
        };
        let mutex = || BuiltinType::Std {
            module: "Mutex",
            name: "Mutex",
            args: vec![a()],
        };
        let sender = || BuiltinType::Std {
            module: "DataChannel",
            name: "Sender",
            args: vec![a()],
        };
        let receiver = || BuiltinType::Std {
            module: "DataChannel",
            name: "Receiver",
            args: vec![a()],
        };
        let atomic_value = || vec![constraint("AtomicValue", a())];
        let borrowed = |ty| Reference(Box::new(ty), false);
        match self {
            Self::RoutineScope => {
                let shared = || Reference(Box::new(Var("s")), false);
                (
                    vec![
                        shared(),
                        Concrete(Type::I64),
                        BuiltinType::Function(vec![shared(), Concrete(Type::I64)], Box::new(a())),
                    ],
                    Array(Box::new(a())),
                    vec![constraint("Sync", Var("s")), constraint("Send", a())],
                )
            }
            Self::AtomicCreate => (vec![a()], atomic(), atomic_value()),
            Self::AtomicLoad => (vec![borrowed(atomic())], a(), atomic_value()),
            Self::AtomicStore => (
                vec![borrowed(atomic()), a()],
                Concrete(Type::Unit),
                atomic_value(),
            ),
            Self::AtomicSwap => (vec![borrowed(atomic()), a()], a(), atomic_value()),
            Self::AtomicCompareExchange => (
                vec![borrowed(atomic()), a(), a()],
                BuiltinType::Std {
                    module: "Result",
                    name: "Result",
                    args: vec![a(), a()],
                },
                atomic_value(),
            ),
            Self::AtomicFetchAdd
            | Self::AtomicFetchSub
            | Self::AtomicFetchAnd
            | Self::AtomicFetchOr
            | Self::AtomicFetchXor => {
                let mut constraints = atomic_value();
                constraints.push(constraint("Integer", a()));
                (vec![borrowed(atomic()), a()], a(), constraints)
            }
            Self::AtomicIntoInner => (vec![atomic()], a(), atomic_value()),
            Self::MutexCreate => (vec![a()], mutex(), vec![constraint("Send", a())]),
            Self::MutexWith => (
                vec![
                    borrowed(mutex()),
                    BuiltinType::Function(vec![Reference(Box::new(a()), true)], Box::new(Var("b"))),
                ],
                Var("b"),
                vec![constraint("Send", Var("b"))],
            ),
            Self::MutexIntoInner => (vec![mutex()], a(), Vec::new()),
            Self::DataChannelBounded => (
                vec![Concrete(Type::I64)],
                BuiltinType::Tuple(vec![sender(), receiver()]),
                vec![constraint("Send", a())],
            ),
            Self::DataChannelSend => (
                vec![borrowed(sender()), a()],
                BuiltinType::Std {
                    module: "Result",
                    name: "Result",
                    args: vec![Concrete(Type::Unit), a()],
                },
                Vec::new(),
            ),
            Self::DataChannelRecv => (
                vec![borrowed(receiver())],
                BuiltinType::Std {
                    module: "Maybe",
                    name: "Maybe",
                    args: vec![a()],
                },
                Vec::new(),
            ),
            Self::DataChannelCloneSender => (vec![borrowed(sender())], sender(), Vec::new()),
            Self::DataChannelCloseSender => {
                (vec![borrowed(sender())], Concrete(Type::Unit), Vec::new())
            }
            Self::DataChannelCloseReceiver => {
                (vec![borrowed(receiver())], Concrete(Type::Unit), Vec::new())
            }
            _ => unreachable!("not a concurrency builtin"),
        }
    }
}
