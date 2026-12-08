//! Embedded standard library sources and metadata (`tsuzuri-stdlib`).

/// Embedded std sources as `(virtual path, text)` in load order. Programs
/// always see them after the user sources.
pub static SOURCES: &[(&str, &str)] = &[
    ("std/Alloc.tz", include_str!("../../../std/Alloc.tz")),
    ("std/Arena.tz", include_str!("../../../std/Arena.tz")),
    (
        "std/BumpArena.tz",
        include_str!("../../../std/BumpArena.tz"),
    ),
    ("std/Array.tz", include_str!("../../../std/Array.tz")),
    ("std/Atomic.tz", include_str!("../../../std/Atomic.tz")),
    ("std/Bench.tz", include_str!("../../../std/Bench.tz")),
    ("std/BigInt.tz", include_str!("../../../std/BigInt.tz")),
    ("std/BufIo.tz", include_str!("../../../std/BufIo.tz")),
    (
        "std/ByteStream.tt",
        include_str!("../../../std/ByteStream.tt"),
    ),
    (
        "std/ByteWriter.tz",
        include_str!("../../../std/ByteWriter.tz"),
    ),
    ("std/Bytes.tz", include_str!("../../../std/Bytes.tz")),
    ("std/Cbor.tz", include_str!("../../../std/Cbor.tz")),
    ("std/Checksum.tz", include_str!("../../../std/Checksum.tz")),
    (
        "std/DataChannel.tz",
        include_str!("../../../std/DataChannel.tz"),
    ),
    ("std/Channel.tz", include_str!("../../../std/Channel.tz")),
    ("std/SendOnly.tz", include_str!("../../../std/SendOnly.tz")),
    (
        "std/ReceiveOnly.tz",
        include_str!("../../../std/ReceiveOnly.tz"),
    ),
    ("std/Char.tz", include_str!("../../../std/Char.tz")),
    ("std/Debug.tz", include_str!("../../../std/Debug.tz")),
    ("std/Dir.tz", include_str!("../../../std/Dir.tz")),
    ("std/Domain.tz", include_str!("../../../std/Domain.tz")),
    ("std/Env.tz", include_str!("../../../std/Env.tz")),
    (
        "std/Exception.tz",
        include_str!("../../../std/Exception.tz"),
    ),
    ("std/File.tz", include_str!("../../../std/File.tz")),
    ("std/Fixed.tz", include_str!("../../../std/Fixed.tz")),
    ("std/Format.tz", include_str!("../../../std/Format.tz")),
    ("std/Gen.tz", include_str!("../../../std/Gen.tz")),
    ("std/Gpu.tz", include_str!("../../../std/Gpu.tz")),
    ("std/HashMap.tz", include_str!("../../../std/HashMap.tz")),
    ("std/HashSet.tz", include_str!("../../../std/HashSet.tz")),
    ("std/IO.tc", include_str!("../../../std/IO.tc")),
    ("std/Iter.tz", include_str!("../../../std/Iter.tz")),
    ("std/Json.tz", include_str!("../../../std/Json.tz")),
    ("std/List.tz", include_str!("../../../std/List.tz")),
    ("std/Map.tz", include_str!("../../../std/Map.tz")),
    ("std/Math.tz", include_str!("../../../std/Math.tz")),
    ("std/Maybe.tc", include_str!("../../../std/Maybe.tc")),
    ("std/Monoid.tt", include_str!("../../../std/Monoid.tt")),
    ("std/Monoids.tz", include_str!("../../../std/Monoids.tz")),
    ("std/Mutex.tz", include_str!("../../../std/Mutex.tz")),
    ("std/Net.tz", include_str!("../../../std/Net.tz")),
    ("std/Os.tz", include_str!("../../../std/Os.tz")),
    ("std/Owned.tz", include_str!("../../../std/Owned.tz")),
    ("std/Parallel.tz", include_str!("../../../std/Parallel.tz")),
    ("std/Process.tz", include_str!("../../../std/Process.tz")),
    ("std/Path.tz", include_str!("../../../std/Path.tz")),
    (
        "std/PriorityQueue.tz",
        include_str!("../../../std/PriorityQueue.tz"),
    ),
    ("std/Random.tz", include_str!("../../../std/Random.tz")),
    ("std/Rational.tz", include_str!("../../../std/Rational.tz")),
    ("std/Regex.tz", include_str!("../../../std/Regex.tz")),
    ("std/Result.tc", include_str!("../../../std/Result.tc")),
    ("std/Seq.tz", include_str!("../../../std/Seq.tz")),
    ("std/Set.tz", include_str!("../../../std/Set.tz")),
    (
        "std/SmallBytes.tz",
        include_str!("../../../std/SmallBytes.tz"),
    ),
    ("std/SmallVec.tz", include_str!("../../../std/SmallVec.tz")),
    ("std/String.tz", include_str!("../../../std/String.tz")),
    ("std/Test.tz", include_str!("../../../std/Test.tz")),
    ("std/Time.tz", include_str!("../../../std/Time.tz")),
    ("std/Timer.tz", include_str!("../../../std/Timer.tz")),
    ("std/Ticker.tz", include_str!("../../../std/Ticker.tz")),
    (
        "std/WaitGroup.tz",
        include_str!("../../../std/WaitGroup.tz"),
    ),
    ("std/Once.tz", include_str!("../../../std/Once.tz")),
    (
        "std/OnceValue.tz",
        include_str!("../../../std/OnceValue.tz"),
    ),
    ("std/RwMutex.tz", include_str!("../../../std/RwMutex.tz")),
    ("std/Cond.tz", include_str!("../../../std/Cond.tz")),
    (
        "std/Semaphore.tz",
        include_str!("../../../std/Semaphore.tz"),
    ),
    ("std/SyncMap.tz", include_str!("../../../std/SyncMap.tz")),
    ("std/Context.tz", include_str!("../../../std/Context.tz")),
    ("std/ErrGroup.tz", include_str!("../../../std/ErrGroup.tz")),
    ("std/Job.tz", include_str!("../../../std/Job.tz")),
    ("std/Unicode.tz", include_str!("../../../std/Unicode.tz")),
    ("std/Utf8Char.tz", include_str!("../../../std/Utf8Char.tz")),
    (
        "std/Utf8String.tz",
        include_str!("../../../std/Utf8String.tz"),
    ),
    ("std/Vec.tz", include_str!("../../../std/Vec.tz")),
    ("std/Slice.tz", include_str!("../../../std/Slice.tz")),
    ("std/Matrix.tz", include_str!("../../../std/Matrix.tz")),
    (
        "std/MatrixView.tz",
        include_str!("../../../std/MatrixView.tz"),
    ),
    ("std/Tensor.tz", include_str!("../../../std/Tensor.tz")),
    ("std/Text.tt", include_str!("../../../std/Text.tt")),
    (
        "std/RegexText.tt",
        include_str!("../../../std/RegexText.tt"),
    ),
    ("std/Anchor.tz", include_str!("../../../std/Anchor.tz")),
    ("std/ZString.tz", include_str!("../../../std/ZString.tz")),
    (
        "std/ZUtf8String.tz",
        include_str!("../../../std/ZUtf8String.tz"),
    ),
    (
        "std/ExternAddr.tz",
        include_str!("../../../std/ExternAddr.tz"),
    ),
    ("std/Complex.tz", include_str!("../../../std/Complex.tz")),
    ("std/Linalg.tz", include_str!("../../../std/Linalg.tz")),
    (
        "std/RandomTensor.tz",
        include_str!("../../../std/RandomTensor.tz"),
    ),
    (
        "std/TensorCodec.tz",
        include_str!("../../../std/TensorCodec.tz"),
    ),
    (
        "std/TensorElement.tt",
        include_str!("../../../std/TensorElement.tt"),
    ),
    ("std/TensorIO.tz", include_str!("../../../std/TensorIO.tz")),
    ("std/Fft.tz", include_str!("../../../std/Fft.tz")),
    (
        "std/Polynomial.tz",
        include_str!("../../../std/Polynomial.tz"),
    ),
    ("std/Blas.tz", include_str!("../../../std/Blas.tz")),
    ("std/Lapack.tz", include_str!("../../../std/Lapack.tz")),
    ("std/ObjC.tz", include_str!("../../../std/ObjC.tz")),
    ("std/Com.tz", include_str!("../../../std/Com.tz")),
    (
        "std/GpuSurface.tz",
        include_str!("../../../std/GpuSurface.tz"),
    ),
];

/// Module names reserved for the standard library, whether or not a source
/// ships yet; user files cannot use them as module stems.
pub const RESERVED_MODULES: &[&str] = &[
    "Alloc",
    "Maybe",
    "Result",
    "Array",
    "List",
    "Vec",
    "String",
    "Utf8String",
    "Char",
    "Utf8Char",
    "Math",
    "Int",
    "Debug",
    "Parallel",
    "Simd",
    // D18 / D20: unaligned byte-word builtins and ASCII byte-slice integer parse/format.
    "Bytes",
    // F24: branch-probability hints (`Bool.likely`, `Bool.unlikely`), a built-in module without a std file.
    "Bool",
    // D31: zero-allocation in-memory byte writer and SIMD HTML/JSON/URL escaping.
    "ByteWriter",
    // D21: hardware-accelerated and portable CRC-32, CRC-32C, and Adler-32 checksums.
    "Checksum",
    // E24: reusable buffered stream reader/writer and byte-stream classes.
    "BufIo",
    "ByteStream",
    "Map",
    "Set",
    "HashMap",
    "HashSet",
    "PriorityQueue",
    "SmallBytes",
    "SmallVec",
    "Seq",
    "Iter",
    "Test",
    "Gpu",
    "IO",
    "Owned",
    "File",
    "Dir",
    "Path",
    "Env",
    "Time",
    "Random",
    "Os",
    "Process",
    "Net",
    "Format",
    "Exception",
    "BigInt",
    "Fixed",
    "Rational",
    "FixedArray",
    "Dyn",
    "Arena",
    "BumpArena",
    "Rc",
    "Arc",
    "Regex",
    "Unicode",
    "Json",
    "Cbor",
    "Bench",
    "Gen",
    "Matrix",
    "Atomic",
    "Mutex",
    "MatrixView",
    "Tensor",
    "Slice",
    "Channel",
    "DataChannel",
    // TZ03 Phase 2: the direction handles of Channel.
    "SendOnly",
    "ReceiveOnly",
    "Text",
    "RegexText",
    "Domain",
    "Monoid",
    "Monoids",
    "Routine",
    // TZ05: the handles of the timers.
    "Timer",
    "Ticker",
    // TZ06: the sync types.
    "WaitGroup",
    "Once",
    "OnceValue",
    "RwMutex",
    "Cond",
    "Semaphore",
    "SyncMap",
    // TZ07: cancellation and groups of work.
    "Context",
    "ErrGroup",
    // TZ17: single-result concurrent job handle.
    "Job",
    // W22: static function pointer values.
    "FnPtr",
    // W23: callback-reachable application state.
    "Anchor",
    // W20: NUL-terminated UTF-16 strings for C / Win32 APIs.
    "ZString",
    // M06: NUL-terminated UTF-8 strings for C / POSIX / Objective-C APIs.
    "ZUtf8String",
    // NS07: non-zero 64-bit host addresses for extern view.
    "ExternAddr",
    "Complex",
    // NC08: portable linear algebra and tensor contractions.
    "Linalg",
    // NC10: tensors of random numbers, multivariate distributions and random reorderings.
    "RandomTensor",
    // M01: Objective-C classes, selectors and ownership, a built-in module; M23 gives it the opt-in
    // std file of its records with type arguments (`ObjC.Weak<'c>`).
    "ObjC",
    // M09: handing work to the process main thread; a built-in module without a std file.
    "MainThread",
    // NC11: tensor files as bytes (.npy, .npz, Safetensors, CSV), their element class, and files and mappings.
    "TensorCodec",
    "TensorElement",
    "TensorIO",
    // NC09: fast Fourier transforms of any length.
    "Fft",
    // NC09: polynomial arithmetic, least-squares fits and roots.
    "Polynomial",
    // NC12: the explicit backends that call the BLAS and LAPACK library that the program links.
    "Blas",
    "Lapack",
    // W25: COM interfaces, reference counting and IID constants, a built-in module with the opt-in
    // std file `std/Com.tz` for its parameterized `Com.Iid<'i>` record.
    "Com",
    // M12: the drop of `Gpu.Surface`, which only a program that names `Gpu.surface` loads.
    "GpuSurface",
];

/// The namespace of every std module, as `std::Maybe`. User code cannot
/// declare modules in it.
pub const NAMESPACE: &str = "std";

pub fn is_reserved_module(name: &str) -> bool {
    RESERVED_MODULES.contains(&name)
}

pub fn opaque_record(name: &str) -> bool {
    matches!(
        name,
        "Map.Map"
            | "Map.Entry"
            | "Set.Set"
            | "HashMap.HashMap"
            | "HashMap.Entry"
            | "HashSet.HashSet"
            | "PriorityQueue.PriorityQueue"
            | "PriorityQueue.Entry"
            | "SmallBytes.SmallBytes"
            | "SmallVec.SmallVec"
            | "Seq.Seq"
            | "Iter.EmptyIter"
            | "Iter.OnceIter"
            | "Iter.RepeatN"
            | "Iter.RangeIter"
            | "Iter.SliceIter"
            | "Iter.DrainBack"
            | "Iter.Unfold"
            | "Iter.ByteLines"
            | "Iter.ByteSplitByte"
            | "Iter.ByteSplit"
            | "Iter.Utf8Split"
            | "Iter.Utf8Chars"
            | "Iter.Chars"
            | "Iter.LineRanges"
            | "Iter.SplitRanges"
            | "Iter.Take"
            | "Iter.Skip"
            | "Iter.StepBy"
            | "Iter.Enumerate"
            | "Iter.MapIter"
            | "Iter.Filter"
            | "Iter.FilterMap"
            | "Iter.Chain"
            | "Iter.Zip"
            | "Regex.Matches"
            | "Regex.ByteMatches"
            | "Gpu.Device"
            | "Gpu.Buffer"
            | "Gpu.Surface"
            | "IO.IO"
            | "Owned.Function"
            | "Random.Pcg"
            | "Random.Pcg64"
            | "Random.SeedSequence"
            | "File.Handle"
            | "BufIo.BufReader"
            | "BufIo.BufWriter"
            | "BufIo.Cursor"
            | "BufIo.TcpTimeout"
            | "BigInt.BigInt"
            | "Arena.Arena"
            | "Arena.Handle"
            | "Arena.Slot"
            | "BumpArena.BumpArena"
            | "Regex.Regex"
            | "Utf8String.StreamDecoder"
            | "Json.Reader"
            | "Json.SliceReader"
            | "Json.Writer"
            | "Json.DecodeObjectState"
            | "Json.DecodeUnionState"
            | "Gen.Gen"
            | "Matrix.Matrix"
            | "Net.Address"
            | "Net.TcpStream"
            | "Net.TcpListener"
            | "Net.UdpSocket"
            | "Net.UnixStream"
            | "Net.UnixListener"
            | "Atomic.Atomic"
            | "Mutex.Mutex"
            | "MatrixView.MatrixView"
            | "MatrixView.Mut"
            | "Tensor.Tensor"
            | "Tensor.View"
            | "Tensor.Mut"
            | "DataChannel.Sender"
            | "DataChannel.Receiver"
            | "Channel.Channel"
            | "SendOnly.SendOnly"
            | "ReceiveOnly.ReceiveOnly"
            | "Timer.Timer"
            | "Ticker.Ticker"
            | "WaitGroup.WaitGroup"
            | "Once.Once"
            | "OnceValue.OnceValue"
            | "RwMutex.RwMutex"
            | "Cond.Cond"
            | "Semaphore.Semaphore"
            | "SyncMap.SyncMap"
            | "Context.Context"
            | "Context.AfterFunc"
            | "ErrGroup.ErrGroup"
            | "Job.Job"
            | "Anchor.Anchor"
            | "Anchor.Shared"
            | "ZString.ZString"
            | "ZUtf8String.ZUtf8String"
            | "ExternAddr.ExternAddr"
            | "TensorCodec.Archive"
            | "TensorCodec.ElementType"
            | "TensorIO.MappedTensor"
            | "Fft.Plan"
            | "ObjC.Weak"
            | "ObjC.Block"
            | "Com.Iid"
    )
}

/// The module name of a flat std source path such as `std/Maybe.tc`, or
/// `None` for paths outside `std/`, nested paths, and unknown extensions.
pub fn module_name(path: &str) -> Option<&str> {
    let (stem, extension) = path.strip_prefix("std/")?.rsplit_once('.')?;
    (!stem.is_empty()
        && !stem.contains(['/', '\\', '.'])
        && matches!(extension, "tz" | "tt" | "tc"))
    .then_some(stem)
}

pub fn embedded_index(path: &str, text: &str) -> Option<usize> {
    SOURCES.iter().position(|&(p, t)| {
        p == path
            && (t.len() == text.len() && (std::ptr::eq(t.as_ptr(), text.as_ptr()) || t == text))
    })
}

pub fn is_embedded_source(path: &str, text: &str) -> bool {
    embedded_index(path, text).is_some()
}
