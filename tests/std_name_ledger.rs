//! Records every place under `src/` where the compiler decides by a std module, function, type, or
//! case name using the seven line-based patterns (K1..K7) specified in PX08.
//!
//! `Performance` entries name a fast path selected by a std name and carry the Wave 7 tickets
//! expected to remove it (empty when unassigned). Their `names` are matched against the union of
//! trigger-line names and body identifier literals. `Kept` entries document why a name check stays
//! and match only trigger-line names. No speed threshold is checked.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Why a place may decide by a std name.
enum Class {
    /// A faster path that the compiler chooses by a name. `owners` are the Wave 7 tickets that are
    /// expected to remove the check (empty when none is assigned yet); `path` says which path the
    /// name selects.
    Performance {
        owners: &'static [&'static str],
        path: &'static str,
    },
    /// Kept, for the reason given.
    Kept(&'static str),
}

struct Entry {
    file: &'static str,
    function: &'static str,
    /// The kinds that the scan finds, in order: "K1 K3".
    kinds: &'static str,
    /// The names, sorted. Of a `Performance` entry: the names of the trigger lines and of the body.
    names: &'static [&'static str],
    class: Class,
}

const ALLOWED_OWNERS: &[&str] = &["PR67", "PR68", "PR69", "PR70", "PR71", "PR72", "PR73"];

const PRIVATE: &str = "a primitive or an opaque record that only its std module may use: the check rejects other callers";
const RULE: &str = "an effect, purity, ownership, borrow or concurrency rule about a std function, type or builtin";
const TYPE: &str = "the identity of a std type that the language, the FFI or the ABI defines";
const CASES: &str = "builds or reads a Maybe or Result value that a builtin, an FFI boundary or a language construct defines";
const SYNTAX: &str = "the expansion of the std IO block that B12 approved: it accepts let mut and loops in the block and is not a faster path";
const SEMANTICS: &str = "numeric semantics, the compact string representation, an element check or compile-time evaluation of a std function";
const CONFIG: &str = "chooses a backend, an allocator, a runner or synthesized instances from the std modules that a program uses";
const DIAGNOSTIC: &str = "a diagnostic or a hint that names a std module, function or type";
const REPORT: &str = "reads the declared name of a function for a report, a diagnostic or debug information; no code depends on it";

const LEDGER: &[Entry] = &[
    Entry {
        file: "src/abi.rs",
        function: "com_out_result",
        kinds: "K5",
        names: &["Result.Result"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/abi.rs",
        function: "complex_float",
        kinds: "K5",
        names: &["Complex.Complex"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/abi.rs",
        function: "extern_addr",
        kinds: "K5",
        names: &["ExternAddr.ExternAddr"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/abi.rs",
        function: "objc_boundary_payload",
        kinds: "K5",
        names: &["Result.Result"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/abi.rs",
        function: "std_maybe_payload",
        kinds: "K5",
        names: &["Maybe.Maybe"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/abi.rs",
        function: "tensor_owned",
        kinds: "K5",
        names: &["Tensor.Tensor"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/abi.rs",
        function: "tensor_view",
        kinds: "K5",
        names: &["Tensor.View"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/abi.rs",
        function: "zstring",
        kinds: "K5",
        names: &["ZString.ZString"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/abi.rs",
        function: "zutf8string",
        kinds: "K5",
        names: &["ZUtf8String.ZUtf8String"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/bindgen_objc.rs",
        function: "is_object",
        kinds: "K5",
        names: &["ObjC.Object"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/call_specialization.rs",
        function: "builtin_callback_params",
        kinds: "K7",
        names: &[
            "AnchorRead",
            "AnchorReadShared",
            "AnchorUpdate",
            "ArrayUpdate",
            "CondWaitWith",
            "DomainRun",
            "MutexWith",
            "OnceValueGet",
            "RoutineWithLockedThread",
            "RwMutexWithRead",
            "RwMutexWithWrite",
        ],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/call_specialization.rs",
        function: "inline_builtin_callback_params",
        kinds: "K7",
        names: &["ObjcWithAutoreleasePool"],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/call_specialization.rs",
        function: "is_domain_run_wrapper",
        kinds: "K1",
        names: &["Domain", "run"],
        class: Class::Performance {
            owners: &[],
            path: "lowers std Domain.run directly to the domain run builtin call",
        },
    },
    Entry {
        file: "src/capabilities.rs",
        function: "declared",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/check.rs",
        function: "com_iid_target",
        kinds: "K5",
        names: &["Com.Iid"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "instance_case_error",
        kinds: "K5",
        names: &["Maybe.Maybe"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "is_mutex",
        kinds: "K5",
        names: &["Mutex.Mutex"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "is_noncopy_record",
        kinds: "K5",
        names: &[
            "Atomic.Atomic",
            "Gpu.Buffer",
            "Gpu.Device",
            "Matrix.Matrix",
            "Mutex.Mutex",
            "ObjC.Block",
            "ObjC.Weak",
            "OnceValue.OnceValue",
            "Owned.Function",
            "Regex.Regex",
            "RwMutex.RwMutex",
            "Seq.Seq",
            "Tensor.Mut",
            "Tensor.Tensor",
            "Tensor.View",
        ],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "is_owned_function",
        kinds: "K5",
        names: &["Owned.Function"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "is_shared_cell",
        kinds: "K5",
        names: &[
            "Atomic.Atomic",
            "Mutex.Mutex",
            "OnceValue.OnceValue",
            "RwMutex.RwMutex",
        ],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "is_unsend_record",
        kinds: "K5",
        names: &["Anchor.Anchor"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "is_unsync_record",
        kinds: "K5",
        names: &[
            "Anchor.Anchor",
            "BumpArena.BumpArena",
            "Gpu.Buffer",
            "Gpu.Device",
            "Gpu.Surface",
            "Owned.Function",
            "Seq.Seq",
        ],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "objc_block_signature",
        kinds: "K5",
        names: &["ObjC.Block"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "objc_weak_target",
        kinds: "K5",
        names: &["ObjC.Weak"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "resolve_type_with_kinds",
        kinds: "K5",
        names: &["ObjC.Block"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check.rs",
        function: "scoped_serial_builtin_callback_params",
        kinds: "K7",
        names: &[
            "AnchorRead",
            "AnchorReadShared",
            "AnchorUpdate",
            "ArcNewCyclic",
            "ArrayUpdate",
            "CondWaitWith",
            "FixedArrayInit",
            "MutexWith",
            "ObjcWithAutoreleasePool",
            "OnceValueGet",
            "RcNewCyclic",
            "RoutineWithLockedThread",
            "RwMutexWithRead",
            "RwMutexWithWrite",
        ],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/check.rs",
        function: "sequence_element",
        kinds: "K5",
        names: &["Seq.Seq"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check/checker_expr.rs",
        function: "arena_cyclic_expression",
        kinds: "K5",
        names: &["Arena.Arena", "Arena.Handle"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check/checker_expr.rs",
        function: "data_channel_spellings",
        kinds: "K4",
        names: &["DataChannel"],
        class: Class::Kept(DIAGNOSTIC),
    },
    Entry {
        file: "src/check/checker_expr.rs",
        function: "is_std_arena",
        kinds: "K5",
        names: &["Arena.Arena"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check/checker_expr.rs",
        function: "is_std_arena_handle",
        kinds: "K5",
        names: &["Arena.Handle"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check/checker_expr.rs",
        function: "optional_index_concrete_pair",
        kinds: "K5",
        names: &["HashMap.HashMap"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check/checker_expr.rs",
        function: "record_storage",
        kinds: "K1 K5",
        names: &["File.Handle", "Gpu.Surface", "GpuSurface", "Net"],
        class: Class::Kept(PRIVATE),
    },
    Entry {
        file: "src/check/checker_expr.rs",
        function: "renamed_io_function",
        kinds: "K4",
        names: &["IO"],
        class: Class::Kept(DIAGNOSTIC),
    },
    Entry {
        file: "src/check/checker_expr.rs",
        function: "std_arena_handle_type",
        kinds: "K5",
        names: &["Arena.Handle"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check/checker_expr.rs",
        function: "std_maybe_union",
        kinds: "K5",
        names: &["Maybe.Maybe"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check/ffi_objc_com.rs",
        function: "com_iid_misuse",
        kinds: "K5",
        names: &["Com.Iid"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check/ffi_objc_com.rs",
        function: "objc_block_misuse",
        kinds: "K5",
        names: &["ObjC.Block"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/check/ffi_objc_com.rs",
        function: "objc_weak_misuse",
        kinds: "K5",
        names: &["ObjC.Weak"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/computation.rs",
        function: "lower",
        kinds: "K4",
        names: &["IO"],
        class: Class::Kept(SYNTAX),
    },
    Entry {
        file: "src/computation.rs",
        function: "lower_in_module",
        kinds: "K4",
        names: &["IO"],
        class: Class::Kept(SYNTAX),
    },
    Entry {
        file: "src/const_machine.rs",
        function: "maybe_value",
        kinds: "K6",
        names: &["None", "Some"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/const_rules.rs",
        function: "const_std_op",
        kinds: "K2",
        names: &[],
        class: Class::Kept(SEMANTICS),
    },
    Entry {
        file: "src/contracts.rs",
        function: "purity",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/contracts.rs",
        function: "writes",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/control.rs",
        function: "active_pattern",
        kinds: "K6",
        names: &["Some"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/domain_rules.rs",
        function: "runs",
        kinds: "K1",
        names: &["Domain"],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/driver.rs",
        function: "build_complete_keyed",
        kinds: "K1",
        names: &["Alloc"],
        class: Class::Kept(CONFIG),
    },
    Entry {
        file: "src/effects.rs",
        function: "attribute_span",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/effects.rs",
        function: "declared_name",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/effects.rs",
        function: "expr_disjoint_with_env",
        kinds: "K5",
        names: &["ObjC.Block", "ObjC.Weak"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/effects.rs",
        function: "open_type",
        kinds: "K5",
        names: &["Seq.Seq"],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/effects.rs",
        function: "scan",
        kinds: "K5",
        names: &["ObjC.Block", "ObjC.Weak"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/effects.rs",
        function: "scan_root",
        kinds: "K5",
        names: &["ObjC.Block", "ObjC.Weak"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/effects.rs",
        function: "validate_trusted",
        kinds: "K3",
        names: &[],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/gpu.rs",
        function: "validate_calls",
        kinds: "K1",
        names: &["Gpu"],
        class: Class::Kept(CONFIG),
    },
    Entry {
        file: "src/gpu_devices.rs",
        function: "constructed_backends",
        kinds: "K5",
        names: &["Gpu.Backend"],
        class: Class::Kept(CONFIG),
    },
    Entry {
        file: "src/gpu_devices.rs",
        function: "instances",
        kinds: "K1",
        names: &["Gpu"],
        class: Class::Kept(CONFIG),
    },
    Entry {
        file: "src/gpu_devices.rs",
        function: "std_gpu_function",
        kinds: "K1",
        names: &["Gpu"],
        class: Class::Kept(CONFIG),
    },
    Entry {
        file: "src/kg/facts.rs",
        function: "chain_names",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/kg/facts.rs",
        function: "collect",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/kg_capture.rs",
        function: "std_function_id",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/llvm.rs",
        function: "cpu_kernel",
        kinds: "K1 K3",
        names: &["Array", "max", "max_index", "min", "min_index", "sum", "u"],
        class: Class::Performance {
            owners: &["PR71"],
            path: "replaces std Array.sum, min_index and max_index bodies with CPU kernels (F08)",
        },
    },
    Entry {
        file: "src/llvm.rs",
        function: "io_entry",
        kinds: "K5",
        names: &["IO.IO"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/llvm.rs",
        function: "normalize",
        kinds: "K2",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/llvm.rs",
        function: "program_build_flags",
        kinds: "K5",
        names: &["ObjC.Block"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/llvm.rs",
        function: "uses_objc_blocks",
        kinds: "K5",
        names: &["ObjC.Block"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/llvm.rs",
        function: "validate_objc_target",
        kinds: "K5",
        names: &["ObjC.Block", "ObjC.Weak"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/llvm/emitter_builtins.rs",
        function: "emit_character_conversion",
        kinds: "K6",
        names: &["None", "Some"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm/emitter_builtins.rs",
        function: "emit_parse",
        kinds: "K6",
        names: &["None", "Some"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm/emitter_builtins.rs",
        function: "integer_none_on",
        kinds: "K6",
        names: &["None"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm/emitter_builtins.rs",
        function: "integer_some",
        kinds: "K6",
        names: &["Some"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm/emitter_expr.rs",
        function: "extract_std_string_split",
        kinds: "K1",
        names: &["String", "split"],
        class: Class::Performance {
            owners: &[],
            path: "iterates String.split inside a for loop without allocating an intermediate array",
        },
    },
    Entry {
        file: "src/llvm/emitter_expr.rs",
        function: "is_std_string_len_of",
        kinds: "K1",
        names: &["String", "len"],
        class: Class::Performance {
            owners: &[],
            path: "skips building a concatenated string when only compared via String.len",
        },
    },
    Entry {
        file: "src/llvm/emitter_expr.rs",
        function: "std_array_fold_target",
        kinds: "K3",
        names: &["fold", "fold_back", "foldr", "foldr_back"],
        class: Class::Performance {
            owners: &["PR71"],
            path: "fuses std Array pipeline map/filter/fold loops directly (PR52, PR55); handed off from PR70 to PR71",
        },
    },
    Entry {
        file: "src/llvm/emitter_expr.rs",
        function: "std_array_map_target",
        kinds: "K3",
        names: &["map", "mapi", "mapir", "mapr"],
        class: Class::Performance {
            owners: &["PR71"],
            path: "fuses std Array pipeline map/filter/fold loops directly (PR52, PR55); handed off from PR70 to PR71",
        },
    },
    Entry {
        file: "src/llvm/emitter_expr.rs",
        function: "try_emit_std_len",
        kinds: "K2",
        names: &["Array", "String", "Utf8String", "len"],
        class: Class::Performance {
            owners: &[],
            path: "lowers std Array, String and Utf8String len calls directly to length loads",
        },
    },
    Entry {
        file: "src/llvm_abi.rs",
        function: "nullable_from_c",
        kinds: "K6",
        names: &["Some"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_abi.rs",
        function: "nullable_to_c",
        kinds: "K6",
        names: &["Some"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_abi.rs",
        function: "wrapper",
        kinds: "K6",
        names: &["Ok"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_anchor.rs",
        function: "anchor_result_cases",
        kinds: "K6",
        names: &["Error", "Ok"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_bulk.rs",
        function: "return_none_unless_utf8",
        kinds: "K6",
        names: &["None"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_bulk.rs",
        function: "string_buffer_builtin",
        kinds: "K6",
        names: &["None"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_bulk.rs",
        function: "vector_builtin",
        kinds: "K6",
        names: &["None"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_ce_inline.rs",
        function: "inline_std_sync_ces",
        kinds: "K2",
        names: &["Maybe", "Result"],
        class: Class::Kept(
            "lowers owned-capture std Maybe/Result CEs excluded by PR70 D4 and runs in -O0 and bare llvm::emit_target (PR70 D6)",
        ),
    },
    Entry {
        file: "src/llvm_ce_inline.rs",
        function: "module_uses_std_sync_ce",
        kinds: "K2 K4",
        names: &["Maybe", "Result"],
        class: Class::Kept(
            "guards inline_std_sync_ces for owned-capture std Maybe/Result CEs excluded by PR70 D4 and bare emit (PR70 D6)",
        ),
    },
    Entry {
        file: "src/llvm_ce_inline.rs",
        function: "std_sync_op",
        kinds: "K2 K3",
        names: &[],
        class: Class::Kept(
            "recognises std Maybe/Result CE operations for inline_std_sync_ces (owned captures excluded by PR70 D4; -O0 and bare emit per PR70 D6)",
        ),
    },
    Entry {
        file: "src/llvm_com.rs",
        function: "com_finish_out_result",
        kinds: "K6",
        names: &["Error", "Ok"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_concurrency.rs",
        function: "canonical_callable_type",
        kinds: "K5",
        names: &["ObjC.Block", "Owned.Function"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/llvm_concurrency.rs",
        function: "is_sync_higher_order_builtin",
        kinds: "K7",
        names: &[
            "AnchorRead",
            "AnchorReadShared",
            "AnchorUpdate",
            "ArcNewCyclic",
            "ArraySortBy",
            "ArraySortWith",
            "ArrayUpdate",
            "BumpArenaInitSlice",
            "CondWaitWith",
            "DomainRun",
            "FixedArrayInit",
            "ListFoldRef",
            "ListMap",
            "ListMapRef",
            "MainThreadAfter",
            "MainThreadPost",
            "MutexWith",
            "ObjcCallBlock",
            "ObjcWithAutoreleasePool",
            "OnceValueGet",
            "OwnedCall",
            "RcNewCyclic",
            "RoutineWithLockedThread",
            "RwMutexWithRead",
            "RwMutexWithWrite",
        ],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/llvm_debug.rs",
        function: "subprogram_name",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/llvm_domain.rs",
        function: "emit_domain_run_body",
        kinds: "K6",
        names: &["Error", "Ok"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_escape.rs",
        function: "is_std_array_filter",
        kinds: "K1 K3",
        names: &["Array", "filter", "where"],
        class: Class::Performance {
            owners: &["PR71"],
            path: "fuses std Array pipeline map/filter/fold loops directly (PR52, PR55); handed off from PR70 to PR71",
        },
    },
    Entry {
        file: "src/llvm_escape.rs",
        function: "is_std_array_fold",
        kinds: "K1 K3",
        names: &["Array", "fold", "fold_back", "foldr", "foldr_back"],
        class: Class::Performance {
            owners: &["PR71"],
            path: "fuses std Array pipeline map/filter/fold loops directly (PR52, PR55); handed off from PR70 to PR71",
        },
    },
    Entry {
        file: "src/llvm_escape.rs",
        function: "is_std_array_map",
        kinds: "K1 K3",
        names: &["Array", "map", "mapi", "mapir", "mapr"],
        class: Class::Performance {
            owners: &["PR71"],
            path: "fuses std Array pipeline map/filter/fold loops directly (PR52, PR55); handed off from PR70 to PR71",
        },
    },
    Entry {
        file: "src/llvm_exception.rs",
        function: "fixed_scalar_oei_call",
        kinds: "K1 K3",
        names: &["Fixed"],
        class: Class::Kept(SEMANTICS),
    },
    Entry {
        file: "src/llvm_exception.rs",
        function: "rational_scalar_oei_call",
        kinds: "K1 K3",
        names: &["Rational"],
        class: Class::Kept(SEMANTICS),
    },
    Entry {
        file: "src/llvm_frame.rs",
        function: "promoted_array",
        kinds: "K1 K3",
        names: &["Array", "create", "init", "replicate", "zero_create"],
        class: Class::Performance {
            owners: &[],
            path: "promotes constant-length arrays returned by std Array constructors to the stack",
        },
    },
    Entry {
        file: "src/llvm_imports.rs",
        function: "data_symbol",
        kinds: "K6",
        names: &["Some"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_io.rs",
        function: "find_result_get",
        kinds: "K1 K3",
        names: &["Result", "get"],
        class: Class::Performance {
            owners: &[],
            path: "writes IO.run (IO.puts value) in a single output operation (PM24)",
        },
    },
    Entry {
        file: "src/llvm_io.rs",
        function: "io_output_result_layout",
        kinds: "K6",
        names: &["Error", "Ok"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_io.rs",
        function: "std_io_name",
        kinds: "K1 K3",
        names: &["IO"],
        class: Class::Performance {
            owners: &[],
            path: "writes IO.run (IO.puts value) in a single output operation (PM24)",
        },
    },
    Entry {
        file: "src/llvm_io_direct.rs",
        function: "io_operation",
        kinds: "K1 K3",
        names: &["IO"],
        class: Class::Kept(
            "calls the lifted body directly for recursive IO.run (f ...) returning IO.thunk at -O0 and -O3 including unwatched owned captures (PR66); PR70 skips recursion, needs_drop captures (D4), and -O0",
        ),
    },
    Entry {
        file: "src/llvm_objc.rs",
        function: "result_case",
        kinds: "K6",
        names: &["Ok"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/llvm_simplify.rs",
        function: "is_emitter_recognised",
        kinds: "K2 K3",
        names: &[
            "Array",
            "Bind",
            "Bind2",
            "BindReturn",
            "Combine",
            "Delay",
            "Domain",
            "IO",
            "Maybe",
            "Result",
            "Return",
            "ReturnFrom",
            "Run",
            "String",
            "Utf8String",
            "Zero",
            "create",
            "filter",
            "fold",
            "fold_back",
            "foldr",
            "foldr_back",
            "get",
            "init",
            "len",
            "map",
            "mapi",
            "mapir",
            "mapr",
            "replicate",
            "run",
            "split",
            "where",
            "zero_create",
        ],
        class: Class::Performance {
            owners: &["PR71"],
            path: "skips std functions recognised directly by emitter or builder lowering until those paths are removed",
        },
    },
    Entry {
        file: "src/llvm_strings.rs",
        function: "compact_replacement",
        kinds: "K1",
        names: &["String"],
        class: Class::Kept(SEMANTICS),
    },
    Entry {
        file: "src/llvm_strings.rs",
        function: "slice_body",
        kinds: "K6",
        names: &["None"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/objc_encoding.rs",
        function: "is_objc_block_record",
        kinds: "K5",
        names: &["ObjC.Block"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/ownership.rs",
        function: "instance_call_site",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/ownership/call_facts.rs",
        function: "compute_serial_callbacks",
        kinds: "K1",
        names: &["IO"],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/ownership/checker_body.rs",
        function: "callee_subject",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/ownership/checker_body.rs",
        function: "eval_value",
        kinds: "K1",
        names: &["Arena"],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/parallel_report.rs",
        function: "inspect",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/parallel_report.rs",
        function: "suggestion",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/polymorph.rs",
        function: "builtin",
        kinds: "K1 K6",
        names: &[
            "Alloc",
            "Arena",
            "Array",
            "BumpArena",
            "ByteWriter",
            "Bytes",
            "Checksum",
            "DataChannel",
            "Debug",
            "Domain",
            "File",
            "Fixed",
            "Gen",
            "Gpu",
            "GpuSurface",
            "IO",
            "Net",
            "None",
            "Rational",
            "Some",
            "TensorCodec",
            "TensorIO",
            "Utf8String",
            "Vec",
        ],
        class: Class::Kept(PRIVATE),
    },
    Entry {
        file: "src/polymorph.rs",
        function: "monoid_inexact_product",
        kinds: "K5",
        names: &["Monoids.Product"],
        class: Class::Kept(DIAGNOSTIC),
    },
    Entry {
        file: "src/polymorph.rs",
        function: "validate_drop_instance",
        kinds: "K5",
        names: &["Gpu.Surface"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/polymorph/classes.rs",
        function: "assign_op_rhs_hint",
        kinds: "K5",
        names: &["BigInt.BigInt"],
        class: Class::Kept(DIAGNOSTIC),
    },
    Entry {
        file: "src/polymorph/classes.rs",
        function: "collect",
        kinds: "K6",
        names: &["None", "Some"],
        class: Class::Kept(CASES),
    },
    Entry {
        file: "src/polymorph/classes.rs",
        function: "instances",
        kinds: "K4",
        names: &["Json"],
        class: Class::Kept(CONFIG),
    },
    Entry {
        file: "src/polymorph/classes.rs",
        function: "operator_literal_hint",
        kinds: "K5",
        names: &["BigInt.BigInt"],
        class: Class::Kept(DIAGNOSTIC),
    },
    Entry {
        file: "src/polymorph/specializer.rs",
        function: "request",
        kinds: "K1",
        names: &["BumpArena"],
        class: Class::Kept(SEMANTICS),
    },
    Entry {
        file: "src/prove.rs",
        function: "shown",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/pure_rules.rs",
        function: "io_function",
        kinds: "K1",
        names: &["IO"],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/pure_rules.rs",
        function: "opaque_input",
        kinds: "K5",
        names: &["IO.IO"],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/pure_rules.rs",
        function: "scan",
        kinds: "K3",
        names: &[],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/pure_rules.rs",
        function: "shown",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/pure_rules.rs",
        function: "standard_io",
        kinds: "K5",
        names: &["IO.IO"],
        class: Class::Kept(RULE),
    },
    Entry {
        file: "src/ranges.rs",
        function: "is_collection_length_callee",
        kinds: "K2 K3",
        names: &["Array", "String", "Utf8String", "len"],
        class: Class::Performance {
            owners: &[],
            path: "treats std Array, String and Utf8String len results as range-fact lengths",
        },
    },
    Entry {
        file: "src/regions.rs",
        function: "written_name",
        kinds: "K3",
        names: &[],
        class: Class::Kept(REPORT),
    },
    Entry {
        file: "src/semantic_api.rs",
        function: "collect",
        kinds: "K5",
        names: &["Com.IUnknown"],
        class: Class::Kept(TYPE),
    },
    Entry {
        file: "src/test_runner.rs",
        function: "build_runner",
        kinds: "K1",
        names: &["Gen"],
        class: Class::Kept(CONFIG),
    },
    Entry {
        file: "src/warnings.rs",
        function: "of_std_function",
        kinds: "K2",
        names: &[],
        class: Class::Kept(DIAGNOSTIC),
    },
];

#[derive(Debug, Default, PartialEq, Eq)]
struct Finding {
    kinds: BTreeSet<&'static str>,
    names: BTreeSet<String>,
    body_names: BTreeSet<String>,
}

impl Finding {
    fn kinds_string(&self) -> String {
        self.kinds.iter().copied().collect::<Vec<_>>().join(" ")
    }

    fn all_names(&self) -> BTreeSet<String> {
        self.names.union(&self.body_names).cloned().collect()
    }
}

struct Frame {
    indent: usize,
    name: String,
    k7_candidate: bool,
    k7_builtins: BTreeSet<String>,
    body_names: BTreeSet<String>,
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_ident(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty() && is_ident_start(bytes[0]) && bytes[1..].iter().copied().all(is_ident_char)
}

fn is_upper_alnum(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_uppercase()
        && bytes[1..].iter().all(|b| b.is_ascii_alphanumeric())
}

fn is_qualified_upper_alnum(text: &str) -> bool {
    let Some((left, right)) = text.split_once('.') else {
        return false;
    };
    !right.contains('.') && is_upper_alnum(left) && is_upper_alnum(right)
}

fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_string = false;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == b'"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if byte == b'"' {
            in_string = true;
            index += 1;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
            return &line[..index];
        }
        index += 1;
    }
    line
}

fn string_literals(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut literals = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'"' {
            index += 1;
            continue;
        }
        let start = index + 1;
        index = start;
        while index < bytes.len() {
            if bytes[index] == b'\\' {
                index += 2;
                continue;
            }
            if bytes[index] == b'"' {
                literals.push(&line[start..index]);
                index += 1;
                break;
            }
            index += 1;
        }
    }
    literals
}

fn literal_after_prefix<'a>(line: &'a str, prefixes: &[&str]) -> Vec<&'a str> {
    let mut found = Vec::new();
    for prefix in prefixes {
        let mut offset = 0;
        while let Some(pos) = line[offset..].find(prefix) {
            let start = offset + pos + prefix.len();
            if let Some(end) = line[start..].find('"') {
                found.push(&line[start..start + end]);
                offset = start + end + 1;
            } else {
                break;
            }
        }
    }
    found
}

fn builtin_idents(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut offset = 0;
    let needle = "Builtin::";
    while let Some(pos) = line[offset..].find(needle) {
        let start = offset + pos + needle.len();
        let bytes = line.as_bytes();
        let mut end = start;
        if end < bytes.len() && is_ident_start(bytes[end]) {
            end += 1;
            while end < bytes.len() && is_ident_char(bytes[end]) {
                end += 1;
            }
            found.push(line[start..end].to_owned());
        }
        offset = start;
    }
    found
}

fn parse_fn_header(trimmed: &str) -> Option<&str> {
    let mut rest = trimmed;
    loop {
        if let Some(next) = rest.strip_prefix("pub(") {
            let close = next.find(')')?;
            rest = next[close + 1..].trim_start();
        } else if let Some(next) = rest.strip_prefix("pub ") {
            rest = next.trim_start();
        } else if let Some(next) = rest.strip_prefix("const ") {
            rest = next.trim_start();
        } else if let Some(next) = rest.strip_prefix("async ") {
            rest = next.trim_start();
        } else if let Some(next) = rest.strip_prefix("unsafe ") {
            rest = next.trim_start();
        } else if let Some(next) = rest.strip_prefix("extern \"C\" ") {
            rest = next.trim_start();
        } else {
            break;
        }
    }
    let after_fn = rest.strip_prefix("fn ")?;
    let bytes = after_fn.as_bytes();
    if bytes.is_empty() || !is_ident_start(bytes[0]) {
        return None;
    }
    let mut end = 1;
    while end < bytes.len() && is_ident_char(bytes[end]) {
        end += 1;
    }
    if trimmed.trim_end().ends_with(';') {
        return None;
    }
    Some(&after_fn[..end])
}

fn scan_source(file: &str, source: &str, out: &mut BTreeMap<(String, String), Finding>) {
    let lines: Vec<&str> = source.lines().collect();
    let mut stack: Vec<Frame> = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let raw = lines[index];
        let raw_trimmed = raw.trim();
        if raw_trimmed == "#[cfg(test)]"
            && let Some(next) = lines.get(index + 1)
        {
            let next_trimmed = next.trim();
            if next_trimmed.starts_with("mod ") && next_trimmed.ends_with('{') {
                let mod_indent = next.len() - next.trim_start().len();
                index += 2;
                while index < lines.len() {
                    let inner = lines[index];
                    let inner_indent = inner.len() - inner.trim_start().len();
                    if inner.trim() == "}" && inner_indent == mod_indent {
                        index += 1;
                        break;
                    }
                    index += 1;
                }
                continue;
            }
        }

        let line = strip_comment(raw);
        let trimmed_start = line.trim_start();
        let trimmed = trimmed_start.trim_end();
        let indent = line.len() - trimmed_start.len();

        if trimmed == "}"
            && let Some(top) = stack.last()
            && top.indent == indent
        {
            let frame = stack.pop().unwrap();
            if frame.k7_candidate && !frame.k7_builtins.is_empty() {
                let entry = out
                    .entry((file.to_owned(), frame.name.clone()))
                    .or_default();
                entry.kinds.insert("K7");
                entry.names.extend(frame.k7_builtins);
            }
            if !frame.body_names.is_empty()
                && let Some(entry) = out.get_mut(&(file.to_owned(), frame.name))
            {
                entry.body_names.extend(frame.body_names);
            }
            index += 1;
            continue;
        }

        let mut pushed_header = false;
        if let Some(name) = parse_fn_header(trimmed_start) {
            let k7_candidate = trimmed_start.contains("(builtin: Builtin)")
                && (name.contains("callback") || name.contains("higher_order"));
            stack.push(Frame {
                indent,
                name: name.to_owned(),
                k7_candidate,
                k7_builtins: BTreeSet::new(),
                body_names: BTreeSet::new(),
            });
            pushed_header = true;
        }

        let current_fn = stack
            .last()
            .map(|frame| frame.name.clone())
            .unwrap_or_else(|| "(file)".to_owned());

        let literals = string_literals(line);

        if !pushed_header && let Some(top) = stack.last_mut() {
            for lit in &literals {
                if is_ident(lit) {
                    top.body_names.insert((*lit).to_owned());
                }
            }
        }
        let mut matched_k1 = false;
        for lit in literal_after_prefix(line, &[".module == \"", ".module != \""]) {
            if is_upper_alnum(lit) {
                matched_k1 = true;
                let entry = out
                    .entry((file.to_owned(), current_fn.clone()))
                    .or_default();
                entry.kinds.insert("K1");
                entry.names.insert(lit.to_owned());
            }
        }

        if line.contains(".module.as_str()") && line.contains("match") {
            let upper: Vec<&str> = literals
                .iter()
                .copied()
                .filter(|lit| is_upper_alnum(lit))
                .collect();
            if literals.is_empty() || !upper.is_empty() {
                let entry = out
                    .entry((file.to_owned(), current_fn.clone()))
                    .or_default();
                entry.kinds.insert("K2");
                for lit in upper {
                    entry.names.insert(lit.to_owned());
                }
            }
        }

        if line.contains(".split(\".$mono.\")") {
            let entry = out
                .entry((file.to_owned(), current_fn.clone()))
                .or_default();
            entry.kinds.insert("K3");
        }

        if !matched_k1
            && !line.contains("fn names_std_module")
            && (line.contains("ModuleOrigin::Std")
                || line.contains("names_std_module(")
                || line.contains(".origin(\""))
        {
            let upper: Vec<&str> = literals
                .iter()
                .copied()
                .filter(|lit| is_upper_alnum(lit))
                .collect();
            if !upper.is_empty() {
                let entry = out
                    .entry((file.to_owned(), current_fn.clone()))
                    .or_default();
                entry.kinds.insert("K4");
                for lit in upper {
                    entry.names.insert(lit.to_owned());
                }
            }
        }

        let mut k5_names = Vec::new();
        for lit in literal_after_prefix(line, &["name == \"", "name != \""]) {
            if is_qualified_upper_alnum(lit) {
                k5_names.push(lit);
            }
        }
        if line.contains(".name.as_str()") && line.contains("match") {
            for lit in &literals {
                if is_qualified_upper_alnum(lit) {
                    k5_names.push(lit);
                }
            }
        }
        if !k5_names.is_empty() {
            let entry = out
                .entry((file.to_owned(), current_fn.clone()))
                .or_default();
            entry.kinds.insert("K5");
            for lit in k5_names {
                entry.names.insert(lit.to_owned());
            }
        }

        for lit in literal_after_prefix(line, &["== \"", "!= \""]) {
            if matches!(lit, "Some" | "None" | "Ok" | "Error") {
                let entry = out
                    .entry((file.to_owned(), current_fn.clone()))
                    .or_default();
                entry.kinds.insert("K6");
                entry.names.insert(lit.to_owned());
            }
        }

        if !pushed_header
            && let Some(top) = stack.last_mut()
            && top.k7_candidate
        {
            top.k7_builtins.extend(builtin_idents(line));
        }

        index += 1;
    }

    for frame in stack {
        if frame.k7_candidate && !frame.k7_builtins.is_empty() {
            let entry = out
                .entry((file.to_owned(), frame.name.clone()))
                .or_default();
            entry.kinds.insert("K7");
            entry.names.extend(frame.k7_builtins);
        }
        if !frame.body_names.is_empty()
            && let Some(entry) = out.get_mut(&(file.to_owned(), frame.name))
        {
            entry.body_names.extend(frame.body_names);
        }
    }
}

fn collect_rs_files(dir: &Path, root: &Path, files: &mut Vec<(String, std::path::PathBuf)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let file_type = entry.file_type().unwrap();
        if file_type.is_dir() {
            collect_rs_files(&path, root, files);
        } else if file_type.is_file() {
            let name = entry.file_name().into_string().unwrap();
            if name.ends_with(".rs") && name != "tests.rs" {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((rel, path));
            }
        }
    }
}

fn scan_repo() -> (usize, BTreeMap<(String, String), Finding>) {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src_dir = manifest_dir.join("src");
    let mut files = Vec::new();
    collect_rs_files(&src_dir, manifest_dir, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut findings = BTreeMap::new();
    for (rel, path) in &files {
        let source = fs::read_to_string(path).unwrap();
        scan_source(rel, &source, &mut findings);
    }
    (files.len(), findings)
}

fn expected_names(entry: &Entry) -> BTreeSet<String> {
    entry.names.iter().map(|name| (*name).to_owned()).collect()
}

fn format_names(names: &BTreeSet<String>) -> String {
    format!("[{}]", names.iter().cloned().collect::<Vec<_>>().join(", "))
}

#[test]
fn every_std_name_check_is_in_the_ledger() {
    let (_, findings) = scan_repo();
    let known: BTreeSet<(&str, &str)> = LEDGER
        .iter()
        .map(|entry| (entry.file, entry.function))
        .collect();
    let mut missing = Vec::new();
    for ((file, function), finding) in &findings {
        if !known.contains(&(file.as_str(), function.as_str())) {
            missing.push(format!(
                "{file}: fn {function} decides by a std name ({}: {}; string literals of the body: {}). Add an entry to LEDGER in tests/std_name_ledger.rs: Performance with the ticket that will remove the check, or Kept with the reason why the name must be read. Prefer a general mechanism to a new name check (AGENTS.md, \"Development policy\").",
                finding.kinds_string(),
                format_names(&finding.names),
                format_names(&finding.body_names),
            ));
        }
    }
    assert!(
        missing.is_empty(),
        "{} std name check(s) missing from LEDGER:\n{}",
        missing.len(),
        missing.join("\n")
    );
}

#[test]
fn the_ledger_has_no_stale_entry() {
    let (_, findings) = scan_repo();
    let mut errors = Vec::new();
    for entry in LEDGER {
        let key = (entry.file.to_owned(), entry.function.to_owned());
        let Some(finding) = findings.get(&key) else {
            errors.push(format!(
                "{}: fn {} is in LEDGER, but the scan finds no std name check there: remove the entry",
                entry.file, entry.function
            ));
            continue;
        };
        let actual_kinds = finding.kinds_string();
        let actual_names = match entry.class {
            Class::Performance { .. } => finding.all_names(),
            Class::Kept(_) => finding.names.clone(),
        };
        let expected = expected_names(entry);
        if actual_kinds != entry.kinds || actual_names != expected {
            errors.push(format!(
                "{}: fn {}: LEDGER has {} {}, the scan finds {} {}: update the entry and its reason",
                entry.file,
                entry.function,
                entry.kinds,
                format_names(&expected),
                actual_kinds,
                format_names(&actual_names),
            ));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn the_ledger_is_sorted_and_unique() {
    let keys: Vec<(&str, &str)> = LEDGER
        .iter()
        .map(|entry| (entry.file, entry.function))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        keys, sorted,
        "LEDGER must be sorted by file, then function, with no duplicates"
    );
}

#[test]
fn every_entry_gives_its_reason() {
    for entry in LEDGER {
        match entry.class {
            Class::Kept(reason) => {
                assert!(
                    reason.len() > 20,
                    "{}: fn {}: Kept reason must be longer than 20 characters",
                    entry.file,
                    entry.function
                );
            }
            Class::Performance { owners, path } => {
                assert!(
                    path.len() > 20,
                    "{}: fn {}: Performance path must be longer than 20 characters",
                    entry.file,
                    entry.function
                );
                for owner in owners {
                    assert!(
                        ALLOWED_OWNERS.contains(owner),
                        "{}: fn {}: unexpected owner {owner}",
                        entry.file,
                        entry.function
                    );
                }
            }
        }
    }
}

#[test]
fn the_scan_reads_the_compiler_sources() {
    let (file_count, findings) = scan_repo();
    assert!(
        file_count > 200,
        "only {file_count} files under src/ were read"
    );
    assert!(
        findings.len() >= 50,
        "only {} findings under src/ were found",
        findings.len()
    );
}

#[test]
fn the_scan_recognises_each_pattern() {
    let sample = r#"
fn k1_fn(f: &Fn) -> bool {
    // f.module == "Ignored"
    f.module == "Array"
}

fn k2_fn(f: &Fn) -> bool {
    match f.module.as_str() {
        "Array" => true,
        _ => false,
    }
}

fn k3_fn(name: &str) -> &str {
    name.split(".$mono.").next().unwrap_or(name)
}

fn k4_fn(origin: ModuleOrigin) -> bool {
    origin == ModuleOrigin::Std && names_std_module(origin, "IO")
}

fn k5_fn(ty: &Ty) -> bool {
    ty.name == "Maybe.Maybe"
}

fn k6_fn(tag: &str) -> bool {
    tag == "Some"
}

fn is_callback_builtin(builtin: Builtin) -> bool {
    matches!(builtin, Builtin::ArrayMap)
}

fn ignored_fn(name: &str) -> bool {
    matches!(name, "$lambda")
}

fn outer_fn(f: &Fn) -> bool {
    fn inner_fn() -> bool {
        true
    }
    f.module != "List"
}

#[cfg(test)]
mod tests {
    fn inside_test(f: &Fn) -> bool {
        f.module == "TestOnly"
    }
}
"#;
    let mut findings = BTreeMap::new();
    scan_source("src/sample.rs", sample, &mut findings);

    assert_eq!(findings.len(), 8, "{findings:?}");
    let get = |name: &str| {
        findings
            .get(&("src/sample.rs".to_owned(), name.to_owned()))
            .unwrap()
    };
    assert_eq!(get("k1_fn").kinds_string(), "K1");
    assert_eq!(
        get("k1_fn").names,
        ["Array".to_owned()].into_iter().collect()
    );
    assert_eq!(get("k2_fn").kinds_string(), "K2");
    assert!(get("k2_fn").names.is_empty());
    assert_eq!(get("k3_fn").kinds_string(), "K3");
    assert!(get("k3_fn").names.is_empty());
    assert_eq!(get("k4_fn").kinds_string(), "K4");
    assert_eq!(get("k4_fn").names, ["IO".to_owned()].into_iter().collect());
    assert_eq!(get("k5_fn").kinds_string(), "K5");
    assert_eq!(
        get("k5_fn").names,
        ["Maybe.Maybe".to_owned()].into_iter().collect()
    );
    assert_eq!(get("k6_fn").kinds_string(), "K6");
    assert_eq!(
        get("k6_fn").names,
        ["Some".to_owned()].into_iter().collect()
    );
    assert_eq!(get("is_callback_builtin").kinds_string(), "K7");
    assert_eq!(
        get("is_callback_builtin").names,
        ["ArrayMap".to_owned()].into_iter().collect()
    );
    assert_eq!(get("outer_fn").kinds_string(), "K1");
    assert_eq!(
        get("outer_fn").names,
        ["List".to_owned()].into_iter().collect()
    );
    assert!(!findings.contains_key(&("src/sample.rs".to_owned(), "ignored_fn".to_owned())));
    assert!(!findings.contains_key(&("src/sample.rs".to_owned(), "inside_test".to_owned())));
}
