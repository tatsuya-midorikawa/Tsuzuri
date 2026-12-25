use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use crate::check::{
    Builtin, BuiltinInstance, CheckedFunction, CheckedModule, FunctionRef, Local, ModuleOrigin,
    SharedKind, Type, TypedExpr, TypedExprKind,
};
use crate::diagnostic::{Diagnostic, DiagnosticKind, Span};
use crate::interval::Flags;
use crate::overflow;
use crate::syntax::{BinaryOp, HandleKind, StringLiteral, UnaryOp};
use crate::trap::{TrapKind, TrapSource};

#[path = "llvm_traps.rs"]
mod traps;
pub(crate) use traps::BACKTRACE_DECLARATION;
pub use traps::{EmitOutput, TrapNumbering};

#[path = "call_specialization.rs"]
pub(crate) mod call_specialization;
#[path = "llvm_ce_inline.rs"]
mod ce_inline;
#[path = "llvm_control.rs"]
mod control;
#[path = "llvm_debug.rs"]
mod debug;
#[path = "llvm_drop_plan.rs"]
mod drop_plan;
#[path = "llvm_forward.rs"]
mod forward;
#[path = "fusion_law.rs"]
mod fusion_law;
#[path = "llvm_io_direct.rs"]
mod io_direct;
#[path = "last_use.rs"]
pub(crate) mod last_use;
#[path = "llvm_simplify.rs"]
mod simplify;
pub use debug::{with_cfguard, with_codeview};
pub use drop_plan::{DropPlanMode, ENVIRONMENT_VARIABLE as DROP_PLAN_VARIABLE};
pub use range_flags::{ENVIRONMENT_VARIABLE as RANGE_FLAGS_VARIABLE, RangeFlags};
pub use simplify::{ENVIRONMENT_VARIABLE as SIMPLIFY_VARIABLE, SimplifyMode};
pub use strings::StringForm;
pub(crate) use strings::compact_replacement;
pub use tag_facts::{ENVIRONMENT_VARIABLE as TAG_FACTS_VARIABLE, TagFacts};
#[path = "llvm_escape.rs"]
mod escape;
#[path = "llvm_facts.rs"]
mod facts;
#[path = "llvm_frame.rs"]
mod frame;
#[path = "llvm_inplace.rs"]
mod inplace;
// A20: the effect summary decides `alloc` with the emitter's own rules for literals in the frame.
pub(crate) use escape::staying_locals;
pub(crate) use frame::frame_bytes;
#[path = "llvm_layout.rs"]
pub(crate) mod layout;
#[path = "llvm_return_slot.rs"]
mod return_slot;
#[path = "llvm_split.rs"]
pub mod split;
use call_specialization::{ClosureTarget, Drain, Specialization, Specializations};
pub use call_specialization::{Limits, Refusal, RefusalLimit, SpecializationStats};
use frame::Frame;
pub use split::deduplicate_generated_functions;
// The value layout lives in `llvm_layout.rs`; the old names stay reachable from here.
pub(crate) use layout::{
    NicheInfo, NicheKind, UnionLayout, drop_flag, layout_bound, storage_layout,
    target_storage_layout, union_layout,
};
use layout::{tag_type, tag_width};

/// The builtin instances that emitted code calls, with their concrete
/// callee types.
type Builtins = BTreeMap<BuiltinInstance, Type>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Library,
    Console,
    TestRunner,
    /// `tsuzuri bench`: `@tsuzuri_bench_count` and `@tsuzuri_bench_sample` over the benches (G18).
    BenchRunner,
}

#[derive(Clone, Copy, Debug)]
pub struct EmitOptions {
    pub entry: Entry,
    pub wasm: bool,
    pub wasm_simd128: bool,
    pub debug_output: bool,
    /// Declare the large numeric/math runtimes for separate objects (PB01).
    pub runtime_objects: bool,
    /// Where the program's heap blocks come from (F13).
    pub allocator: Allocator,
    /// How f16 values are computed in native code (D10). WASM output is always `Soft`.
    pub f16: F16Path,
}

/// How the native code computes f16 values (D10). Every path gives the same bits, NaNs included;
/// they differ in which operations are LLVM `half` instructions and which are the bundled integer
/// runtime (`tsuzuri_soft_*` in `numeric.c`). The driver chooses with `driver::f16_path`; the library
/// entry points without options (`emit`, `emit_target`) always use `Soft`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum F16Path {
    /// Every f16 operation calls the bundled runtime. WASM, targets without the instructions
    /// below, and the library entry points.
    #[default]
    Soft,
    /// `f16 as f32`, `f16 as f64`, and `f32 as f16` are `fpext` and `fptrunc` of `half`, which
    /// become hardware conversions (x86-64 with F16C). Arithmetic, comparisons, `Math.sqrt`, and
    /// `f64 as f16` stay `Soft`: LLVM lowers `fptrunc double to half` to a libcall without a
    /// direct instruction, and rounding through binary32 first would round twice.
    Conversions,
    /// Arithmetic, comparisons, `Math.sqrt`, and all four conversions are `half` instructions.
    /// LLVM lowers them to FP16 instructions where the target has them (Armv8.2-A FEAT_FP16,
    /// AVX512-FP16), and otherwise to one binary32 operation per `half` operation between exact
    /// conversions, which rounds once because binary32 has at least 2 × 11 + 2 bits (AArch64).
    Hardware,
}

impl F16Path {
    /// The path's name in documentation and test reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Soft => "soft",
            Self::Conversions => "conversions",
            Self::Hardware => "hardware",
        }
    }

    /// `+ - * /`, the comparisons, and `Math.sqrt`.
    fn arithmetic(self) -> bool {
        self == Self::Hardware
    }

    /// `f16 as f32` and `f16 as f64`, which are exact.
    fn widens(self) -> bool {
        self != Self::Soft
    }

    /// `f32 as f16` and `f64 as f16`, each one rounding. A target without a direct instruction
    /// from binary64 would round twice through binary32, so only `Hardware` narrows binary64.
    fn narrows_from(self, bits: u16) -> bool {
        match self {
            Self::Soft => false,
            Self::Conversions => bits == 32,
            Self::Hardware => true,
        }
    }
}

/// The heap runtime behind `@tz.alloc`, `@tz.free`, and `@tz.realloc` (F13).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Allocator {
    /// The target's allocator: the C library's on native targets, the module's free list on WASM.
    #[default]
    System,
    /// The host defines `tsuzuri_host_alloc`, `tsuzuri_host_free`, and `tsuzuri_host_realloc`;
    /// WASM modules import them from `tsuzuri_heap`.
    Host,
    /// The system allocator with counts that `tsuzuri_alloc_stats` reports (Phase 2).
    Counting,
    /// The size-class allocator of `heap-small.ll` for native 64-bit targets (PM05): requests of up to
    /// 512 bytes are served from per-thread caches of 16-byte classes, larger ones by the C library.
    Small,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportStyle {
    Default,
    Dllexport,
}

pub fn emit_with_export_style(
    module: &CheckedModule,
    options: EmitOptions,
    style: ExportStyle,
) -> Result<String, Diagnostic> {
    if options.wasm && style == ExportStyle::Dllexport {
        return Err(Diagnostic::of(
            DiagnosticKind::OptionRequiresBuild,
            "dllexport requires a native target",
            Span::default(),
        ));
    }
    let ir = emit_with_options(module, options)?;
    Ok(if style == ExportStyle::Dllexport {
        windows_abi(ir, module, false)
    } else {
        ir
    })
}

pub use traps::with_unwind_tables;

/// W42: the 128-bit routines that `windows_abi` appends. x86-64 Windows calls them with each i128
/// operand in a temporary passed by pointer and takes the result in XMM0, the C ABI of `__int128`
/// there, so the bodies of wasm.ll become internal `tz.runtime.<name>` functions behind wrappers of
/// that shape. Arm64 passes an i128 in two registers, as the definitions of wasm.ll take it.
pub fn windows_i128_helpers(aarch64: bool) -> String {
    let helpers = include_str!("runtime/wasm.ll");
    if aarch64 {
        return helpers.to_owned();
    }
    const WEAK: &str = "define weak hidden i128 @__";
    debug_assert_eq!(helpers.matches(WEAK).count(), 9);
    let mut output = helpers.replace(WEAK, "define internal i128 @tz.runtime.");
    output.push('\n');
    output.push_str(include_str!("runtime/i128-windows-x64.ll"));
    output
}

fn replace_windows_debug_write(mut ir: String) -> (String, bool) {
    if ir.contains("\r\n") {
        ir = ir.replace("\r\n", "\n");
    }
    let Some(start) = ir.find("define internal void @tz.debug.write(") else {
        return (ir, false);
    };
    let rest = &ir[start..];
    let end_offset = rest
        .find("\n}\n")
        .map(|index| index + 3)
        .expect("unexpected @tz.debug.write definition in Windows IR");
    let original = &rest[..end_offset];
    let header_line = original.lines().next().unwrap_or_default();
    let has_context = header_line.contains(", i32 %tz.context)");
    let mut replacement = include_str!("runtime/debug-windows.ll").replace("\r\n", "\n");
    if let Some(free_line) = original
        .lines()
        .find(|line| line.starts_with("  call void @tz.free(ptr %data,"))
    {
        let updated = replacement.replacen("  call void @tz.free(ptr %data)", free_line, 1);
        assert_ne!(
            updated, replacement,
            "unexpected @tz.free call in debug-windows.ll"
        );
        replacement = updated;
    }
    if has_context {
        let updated = replacement.replacen(
            "define internal void @tz.debug.write(%tz.utf8string %text) nounwind {",
            "define internal void @tz.debug.write(%tz.utf8string %text, i32 %tz.context) nounwind {",
            1,
        );
        assert_ne!(
            updated, replacement,
            "unexpected @tz.debug.write header in debug-windows.ll"
        );
        replacement = updated;
        if let Some(bad_idx) = original.find("\nbad:\n") {
            let rep_bad_idx = replacement
                .find("\nbad:\n")
                .expect("missing bad: block in debug-windows.ll");
            replacement.truncate(rep_bad_idx + 1);
            replacement.push_str(&original[bad_idx + 1..]);
        }
    }
    let mut out = String::with_capacity(ir.len() + replacement.len());
    out.push_str(&ir[..start]);
    out.push_str(&replacement);
    out.push_str(&rest[end_offset..]);
    (out, true)
}

/// [`darwin_report_in_place`] on an owned text, for the tests.
#[cfg(test)]
pub(crate) fn darwin_report(ir: String) -> String {
    let mut ir = ir;
    darwin_report_in_place(&mut ir, None);
    ir
}

/// M19: the IR of an executable for an Apple target. The function that writes a trap's message, the report
/// of a callback called after `main` and the report of a missing weak symbol (`@tz.trap.write`) asks the
/// runtime where the report goes, so that a process whose standard error is closed or `/dev/null` (one
/// started from Finder, the Dock, `open` or launchd) leaves it in unified logging. IR without the writer
/// stays byte for byte, and so does IR that already went through here.
///
/// The text is edited in place (PB22). With `symbols`, the names of the text, a text that names no writer is not
/// searched, a declaration whose symbol the text does not name is not searched for, and the names of the new body
/// join them.
pub(crate) fn darwin_report_in_place(
    ir: &mut String,
    mut symbols: Option<&mut crate::runtime_cache::RuntimeSymbols>,
) {
    const DEFINITION: &str = "define internal void @tz.trap.write(";
    if symbols
        .as_ref()
        .is_some_and(|symbols| !symbols.contains("tz.trap.write"))
    {
        return;
    }
    let Some(start) = ir.find(DEFINITION) else {
        return;
    };
    // The line of the definition may have got attributes since (the frame pointers of a build that writes
    // the chain of frames, B10), so what is compared and replaced is the body after it.
    let body_of = |writer: &'static str| &writer[writer.find('\n').expect("writer header") + 1..];
    let body = start + ir[start..].find('\n').expect("writer header") + 1;
    if ir[body..].starts_with(body_of(traps::TRAP_WRITE_DARWIN)) {
        return;
    }
    let original = body_of(traps::TRAP_WRITE);
    assert!(
        !ir[start + DEFINITION.len()..].contains(DEFINITION) && ir[body..].starts_with(original),
        "unexpected @tz.trap.write definition in Apple IR"
    );
    // Neither body has a line of its own that declares a function, so the text has the declarations that it had
    // before the body changes.
    let present = traps::DARWIN_REPORT_DECLARATIONS.map(|declaration| {
        symbols.as_ref().is_none_or(|symbols| {
            symbols.contains(declared_symbol(declaration).unwrap_or_default())
        }) && has_line(ir, declaration)
    });
    let replacement = body_of(traps::TRAP_WRITE_DARWIN);
    ir.replace_range(body..body + original.len(), replacement);
    if let Some(symbols) = symbols.as_mut() {
        symbols.extend(replacement);
    }
    for (declaration, present) in traps::DARWIN_REPORT_DECLARATIONS.into_iter().zip(present) {
        if !present {
            if !ir.ends_with('\n') {
                ir.push('\n');
            }
            ir.push_str(declaration);
            ir.push('\n');
            if let Some(symbols) = symbols.as_mut() {
                symbols.extend(declaration);
            }
        }
    }
}

/// PM17: in a standalone single-threaded native executable without external link inputs, `heap-small`
/// needs neither the weak `@tsuzuri_small_shared` pointer (`__DATA,__data`) nor a `thread_local` cache
/// pointer (`__DATA,__thread_vars` / `.tls$`), leaving only zerofill `.bss` (`filesize = 0`) and
/// avoiding TLS bootstrap calls on `@tz.alloc.fast` and `@tsuzuri_small_free`.
pub(crate) fn single_thread_small_heap_in_place(
    ir: &mut String,
    symbols: Option<&mut crate::runtime_cache::RuntimeSymbols>,
) {
    const MARKER: &str = "%struct.tsuzuri_small_state = type ";
    let Some(start) = ir.rfind(MARKER) else {
        return;
    };
    let tail = &ir[start..];
    if !has_line(
        tail,
        "@tsuzuri_small_shared = weak hidden global ptr @tsuzuri_small_own, align 8",
    ) {
        return;
    }
    let rewritten = tail
        .replace(
            "@tsuzuri_small_shared = weak hidden global ptr @tsuzuri_small_own, align 8",
            "",
        )
        .replace(
            "load ptr, ptr @tsuzuri_small_shared, align 8",
            "getelementptr i8, ptr @tsuzuri_small_own, i64 0",
        )
        .replace(
            "@tsuzuri_small_tc = internal thread_local unnamed_addr global ptr null, align 8",
            "@tsuzuri_small_tc = internal unnamed_addr global ptr null, align 8",
        )
        .replace(
            "declare nonnull ptr @llvm.threadlocal.address.p0(ptr nonnull)",
            "",
        )
        .replace(
            "tail call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)",
            "getelementptr i8, ptr @tsuzuri_small_tc, i64 0",
        )
        .replace(
            "call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)",
            "getelementptr i8, ptr @tsuzuri_small_tc, i64 0",
        );
    ir.replace_range(start.., &rewritten);
    if let Some(symbols) = symbols {
        symbols.remove("tsuzuri_small_shared");
        symbols.remove("llvm.threadlocal.address.p0");
    }
}

/// PM22: in a standalone single-threaded native executable without trap boundaries or external
/// link inputs, `@tsuzuri_trap_hooks` is never populated (`trap.c` is not linked), so the public
/// allocator calls `@tz.alloc` / `@tz.free` directly and drops the weak zero-initialized table
/// (which Mach-O otherwise places in file-backed `__DATA,__data`).
pub(crate) fn single_thread_public_allocator_in_place(
    ir: &mut String,
    symbols: Option<&mut crate::runtime_cache::RuntimeSymbols>,
) {
    const HOOKS_LINE: &str =
        "@tsuzuri_trap_hooks = weak hidden global [5 x ptr] zeroinitializer, align 8";
    if !has_line(ir, HOOKS_LINE) {
        return;
    }
    let native = host_abi::native_allocator();
    if let Some(start) = ir.rfind(&native) {
        ir.replace_range(start..start + native.len(), host_abi::allocator());
    } else {
        // `--trap-info` adds `"frame-pointer"="all"` to every `define` before driver post-passes.
        let native_fp = traps::with_frame_pointers(&native);
        let Some(start) = ir.rfind(&native_fp) else {
            return;
        };
        let plain_fp = traps::with_frame_pointers(host_abi::allocator());
        ir.replace_range(start..start + native_fp.len(), &plain_fp);
    }
    if let Some(symbols) = symbols {
        symbols.remove("tsuzuri_trap_hooks");
        symbols.remove("tz.abi.alloc");
        symbols.remove("tz.abi.free");
    }
}

/// Whether a line of `text` is `line`, as `text.lines().any(|candidate| candidate == line)` tells, which ends a line at
/// `\n` or `\r\n`. The text is searched for `line`, which holds no line end.
fn has_line(text: &str, line: &str) -> bool {
    text.match_indices(line).any(|(at, _)| {
        let rest = &text[at + line.len()..];
        (at == 0 || text.as_bytes()[at - 1] == b'\n')
            && (rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n"))
    })
}

/// The range of the line of `text` that holds the byte `at`, with its line end.
fn line_around(text: &str, at: usize) -> std::ops::Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |line| line + 1);
    let end = text[at..]
        .find('\n')
        .map_or(text.len(), |line| at + line + 1);
    start..end
}

/// The ranges of the lines of `text` that hold `needle`, each once, in the order of the text.
fn lines_holding(text: &str, needle: &str) -> Vec<std::ops::Range<usize>> {
    let mut lines: Vec<std::ops::Range<usize>> = Vec::new();
    for (at, _) in text.match_indices(needle) {
        if lines.last().is_some_and(|line| line.contains(&at)) {
            continue;
        }
        lines.push(line_around(text, at));
    }
    lines
}

/// Replaces `edits`, ranges of `text` in order that do not overlap, from the last one: each moves only the text after
/// it, and the passes that use this edit the declarations and the runtime parts near the end of a program (PB22).
fn replace_ranges(text: &mut String, edits: Vec<(std::ops::Range<usize>, String)>) {
    for (range, replacement) in edits.into_iter().rev() {
        text.replace_range(range, &replacement);
    }
}

/// Removes every `needle` from `text` in place, as `text.replace(needle, "")` does.
fn remove_all(text: &mut String, needle: &str) {
    let found: Vec<usize> = text.match_indices(needle).map(|(at, _)| at).collect();
    for at in found.into_iter().rev() {
        text.replace_range(at..at + needle.len(), "");
    }
}

pub(crate) fn windows_abi(ir: String, module: &CheckedModule, executable: bool) -> String {
    let aarch64 = crate::target::current_platform().aarch64();
    let (ir, has_debug_write) = replace_windows_debug_write(ir);
    let has_trap_write = ir.contains("define internal void @tz.trap.write(");
    let ir = if has_trap_write {
        assert_eq!(
            ir.matches(traps::TRAP_WRITE).count(),
            1,
            "unexpected @tz.trap.write definition in Windows IR"
        );
        ir.replacen(traps::TRAP_WRITE, traps::TRAP_WRITE_WINDOWS, 1)
    } else {
        ir
    };
    const OVERFLOW_DEFINITION: &str = "define internal void @tz.overflow.write(";
    let has_overflow_write = ir.contains(OVERFLOW_DEFINITION);
    let ir = if has_overflow_write {
        let body_of =
            |writer: &'static str| &writer[writer.find('\n').expect("writer header") + 1..];
        let start = ir.find(OVERFLOW_DEFINITION).unwrap();
        let body = start + ir[start..].find('\n').expect("writer header") + 1;
        let original = body_of(overflow_emit::OVERFLOW_WRITE);
        assert!(
            ir.matches(OVERFLOW_DEFINITION).count() == 1 && ir[body..].starts_with(original),
            "unexpected @tz.overflow.write definition in Windows IR"
        );
        let mut ir = ir;
        ir.replace_range(
            body..body + original.len(),
            "entry:\n  call void @tz.trap.write(ptr %data, i64 %length)\n  ret void\n}\n",
        );
        ir
    } else {
        ir
    };
    let mut ir_with_i128 = ir;
    ir_with_i128.push_str(&windows_i128_helpers(aarch64));

    let mut output = String::with_capacity(ir_with_i128.len() + 2048);
    // GA54: MSVC link.exe emits "Creating library ... .lib and object ... .exp" whenever an
    // executable exports symbols, so only libraries/DLLs get `dllexport`.
    let mut exports = BTreeSet::new();
    if !executable {
        exports.extend(
            module
                .functions
                .iter()
                .filter(|function| function.exported)
                .map(|function| format!("tz_{}", function.name)),
        );
        if io_entry(module) || main_entry(module) {
            exports.insert("tsuzuri_main".into());
        }
    }
    let has_write = ir_with_i128.contains("call i64 @write(");
    let mut main_entry_block = false;
    let mut in_trap_report = false;
    let mut needs_trap_fail = false;
    for line in ir_with_i128.lines() {
        if line == "declare i64 @write(i32, ptr, i64)" {
            continue;
        }
        if line.starts_with("define internal void @tz.trap.report(i32 %site)") {
            in_trap_report = true;
        } else if in_trap_report && line == "}" {
            in_trap_report = false;
        } else if in_trap_report && line == "  ret void" {
            output.push_str("  call void @tz.trap.fail(i32 %site)\n  unreachable\n");
            needs_trap_fail = true;
            continue;
        }
        if !executable {
            if let Some(suffix) = line
                .strip_prefix("  call void @llvm.trap()")
                .or_else(|| line.strip_prefix("  tail call void @llvm.trap()"))
            {
                let _ = writeln!(output, "  call void @tz.trap.fail(i32 0){suffix}");
                needs_trap_fail = true;
                continue;
            }
        }
        if !exports.is_empty()
            && line.starts_with("define ")
            && line
                .split_once('@')
                .and_then(|(_, suffix)| suffix.split_once('('))
                .is_some_and(|(name, _)| exports.contains(name))
        {
            let _ = writeln!(output, "define dllexport {}", &line[7..]);
        } else {
            let _ = writeln!(output, "{line}");
        }
        if executable && line.starts_with("define i32 @main(") {
            main_entry_block = true;
        } else if main_entry_block && line == "entry:" {
            output.push_str("  call void @tsuzuri_trap_install()\n");
            main_entry_block = false;
        }
    }
    if has_trap_write || has_overflow_write || executable {
        traps::ensure_windows_report_writer(&mut output);
    } else if has_debug_write {
        if !output.contains("define internal void @tz.debugger.write(") {
            output.push_str(traps::DEBUGGER_WRITE);
        }
        for declaration in [
            "declare void @OutputDebugStringW(ptr)",
            "declare i32 @MultiByteToWideChar(i32, i32, ptr, i32, ptr, i32)",
        ] {
            push_declaration_if_missing(&mut output, declaration);
        }
    }
    if has_debug_write {
        for declaration in [
            "declare ptr @GetStdHandle(i32)",
            "declare i64 @_get_osfhandle(i32)",
            "declare ptr @_set_thread_local_invalid_parameter_handler(ptr)",
        ] {
            push_declaration_if_missing(&mut output, declaration);
        }
    }
    if needs_trap_fail {
        output.push_str(traps::TRAP_FAIL_WINDOWS);
    }
    if executable {
        output.push_str(&traps::trap_veh_windows(aarch64));
        for declaration in [
            "declare void @RaiseFailFastException(ptr, ptr, i32)",
            "declare ptr @AddVectoredExceptionHandler(i32, ptr)",
            "declare i32 @SetThreadStackGuarantee(ptr)",
        ] {
            push_declaration_if_missing(&mut output, declaration);
        }
    } else if needs_trap_fail {
        push_declaration_if_missing(
            &mut output,
            "declare void @RaiseFailFastException(ptr, ptr, i32)",
        );
    }
    if has_write {
        output.push_str("declare i32 @_setmode(i32, i32)\ndeclare i32 @_write(i32, ptr, i32)\ndefine internal i64 @write(i32 %fd, ptr %buffer, i64 %length) {\nentry:\n  %mode = call i32 @_setmode(i32 %fd, i32 32768)\n  %bad_mode = icmp eq i32 %mode, -1\n  br i1 %bad_mode, label %failed, label %ready\nfailed:\n  ret i64 -1\nready:\n  %large = icmp ugt i64 %length, 2147483647\n  %chunk = select i1 %large, i64 2147483647, i64 %length\n  %count = trunc i64 %chunk to i32\n  %written = call i32 @_write(i32 %fd, ptr %buffer, i32 %count)\n  %result = sext i32 %written to i64\n  ret i64 %result\n}\n");
    }
    with_coff_comdats(&traps::with_unwind_tables(&output))
}

/// W35: Clang cc1 flags that merge the bitcode of `src/runtime/trap.c` into a Windows COFF object.
pub(crate) const LINK_BITCODE: [&str; 3] = ["-Xclang", "-mlink-bitcode-file", "-Xclang"];

const WEAK_ALLOC_HEADER: &str = "define weak ptr @tsuzuri_alloc(i64 %size) nounwind";
const WEAK_FREE_HEADER: &str = "define weak void @tsuzuri_free(ptr %value) nounwind";
const WEAK_FREE_TENSOR_PREFIX: &str = "define weak void @tsuzuri_free_tensor_";

/// W05 / GC81: the copy of `tsuzuri_alloc`, `tsuzuri_free`, and `tsuzuri_free_tensor_*` that a
/// shared library defines strongly so each dylib / DLL / SO keeps its own allocator instead of
/// coalescing weak definitions with another library or the host executable (`dllexport` on Windows).
/// Objects and LLVM IR keep the weak definitions that let several Tsuzuri objects share one host.
pub(crate) fn with_exported_allocator(ir: String, dllexport: bool) -> String {
    let linkage = if dllexport {
        "define dllexport "
    } else {
        "define "
    };
    let mut output = String::with_capacity(ir.len() + 16);
    for line in ir.lines() {
        if line.starts_with(WEAK_ALLOC_HEADER)
            || line.starts_with(WEAK_FREE_HEADER)
            || line.starts_with(WEAK_FREE_TENSOR_PREFIX)
        {
            let _ = writeln!(output, "{linkage}{}", &line["define weak ".len()..]);
        } else {
            let _ = writeln!(output, "{line}");
        }
    }
    output
}

fn extract_llvm_type(text: &str) -> &str {
    let trimmed = text.trim_start();
    let bytes = trimmed.as_bytes();
    let Some(&first) = bytes.first() else {
        return "";
    };
    let (open, close) = match first {
        b'<' => (b'<', b'>'),
        b'[' => (b'[', b']'),
        b'{' => (b'{', b'}'),
        _ => return trimmed.split_whitespace().next().unwrap_or(""),
    };
    let mut depth = 0i32;
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == open {
            depth += 1;
        } else if byte == close {
            depth -= 1;
            if depth == 0 {
                return &trimmed[..=index];
            }
        }
    }
    trimmed
}

fn extract_param_types(params: &str) -> String {
    let trimmed = params.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, byte) in trimmed.bytes().enumerate() {
        match byte {
            b'<' | b'[' | b'{' | b'(' => depth += 1,
            b'>' | b']' | b'}' | b')' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(&trimmed[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&trimmed[start..]);
    parts
        .into_iter()
        .map(|part| {
            let before_name = part.rsplit_once(" %").map_or(part, |(ty, _)| ty);
            extract_llvm_type(before_name)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// W39: LLVM writes a bare `weak` definition for COFF as a weak external whose default is named
/// after the object (`.weak.<name>.default.<first symbol>`), which `lld-link` and `link.exe` reject
/// when a second Tsuzuri object is linked. Putting the public symbol itself in `comdat any` turns it
/// into an ordinary external symbol and prevents a strong definition in the host from overriding it.
/// Instead, each weak function or global body becomes a `hidden` fallback `@tz.weak.<name>` in
/// `$tz.weak.<name> = comdat any`, and `@<name>` becomes a `weak` alias to `@tz.weak.<name>`: every
/// Tsuzuri object names the same coalesced fallback `tz.weak.<name>`, while a strong host definition
/// still overrides `@<name>`.
pub(crate) fn with_coff_comdats(ir: &str) -> String {
    if !ir.contains("define weak ") && !ir.contains(" = weak ") {
        return ir.to_owned();
    }
    let mut output = String::with_capacity(ir.len() + 1024);
    let mut comdats = Vec::new();
    let mut aliases = Vec::new();
    let mut seen = BTreeSet::new();
    for line in ir.lines() {
        if let Some(after_weak) = line.strip_prefix("define weak ")
            && let (visibility, after_vis) = after_weak
                .strip_prefix("hidden ")
                .map_or(("", after_weak), |rest| ("hidden ", rest))
            && let Some((ret_ty, after_at)) = after_vis.split_once(" @")
            && let Some((name, _)) = after_at.split_once('(')
            && !name.is_empty()
        {
            debug_assert!(
                !name.starts_with('"'),
                "unexpected quoted weak function name: {line}"
            );
            let ret_ty = ret_ty.trim();
            let at_index = line.len() - after_at.len() - 1;
            let params_open = at_index + 1 + name.len();
            let mut depth = 0i32;
            let mut params_close = params_open;
            for (offset, byte) in line[params_open..].bytes().enumerate() {
                match byte {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            params_close = params_open + offset;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let after_params = params_close + 1;
            let param_types = extract_param_types(&line[params_open + 1..params_close]);
            let rest = &line[after_params..];
            let insert_at = [
                rest.find(" align "),
                rest.find(" gc "),
                rest.find(" prefix "),
                rest.find(" prologue "),
                rest.find(" personality "),
                rest.find(" !"),
            ]
            .into_iter()
            .flatten()
            .min()
            .or_else(|| rest.rfind(" {"))
            .map(|offset| after_params + offset);
            debug_assert!(
                insert_at.is_some(),
                "unexpected weak function header without '{{': {line}"
            );
            if let Some(index) = insert_at {
                let fallback = format!("tz.weak.{name}");
                let _ = write!(
                    output,
                    "define hidden {ret_ty} @{fallback}{}",
                    &line[params_open..index]
                );
                if !line[after_params..index].contains(" comdat") {
                    output.push_str(" comdat");
                }
                let _ = writeln!(output, "{}", &line[index..]);
                if seen.insert(name.to_owned()) {
                    aliases.push(format!(
                        "@{name} = weak {visibility}alias {ret_ty} ({param_types}), ptr @{fallback}"
                    ));
                    comdats.push(fallback);
                }
                continue;
            }
        } else if let Some((lhs, rhs)) = line.split_once(" = ")
            && let Some(name) = lhs.strip_prefix('@')
            && !name.is_empty()
            && let Some((visibility, after_global)) = rhs
                .strip_prefix("weak hidden global ")
                .map(|rest| ("hidden ", rest))
                .or_else(|| rhs.strip_prefix("weak global ").map(|rest| ("", rest)))
        {
            debug_assert!(
                !name.starts_with('"'),
                "unexpected quoted weak global name: {line}"
            );
            let ty = extract_llvm_type(after_global);
            let fallback = format!("tz.weak.{name}");
            let insert_at = [after_global.find(", align "), after_global.find(", !")]
                .into_iter()
                .flatten()
                .min()
                .unwrap_or(after_global.len());
            output.push_str(&format!(
                "@{fallback} = hidden global {}",
                &after_global[..insert_at]
            ));
            if !after_global.contains(", comdat") {
                output.push_str(", comdat");
            }
            let _ = writeln!(output, "{}", &after_global[insert_at..]);
            if seen.insert(name.to_owned()) {
                aliases.push(format!(
                    "@{name} = weak {visibility}alias {ty}, ptr @{fallback}"
                ));
                comdats.push(fallback);
            }
            continue;
        }
        let _ = writeln!(output, "{line}");
    }
    for alias in aliases {
        let _ = writeln!(output, "{alias}");
    }
    for comdat in comdats {
        let _ = writeln!(output, "${comdat} = comdat any");
    }
    output
}

/// Reverts [`with_coff_comdats`] back to plain `define weak` / `weak global` definitions so
/// `llvm_split` and the in-process fast backend see standard IR without top-level `$comdat` or
/// `alias` items (PB24 Phases 1 and 3). For Clang COFF units, `units::build_with_options` reapplies
/// [`with_coff_comdats`] to each split unit.
pub(crate) fn strip_coff_comdats(ir: &str) -> std::borrow::Cow<'_, str> {
    if !ir.contains(" = comdat any\n") {
        return std::borrow::Cow::Borrowed(ir);
    }
    let mut hidden_weak = BTreeSet::new();
    for line in ir.lines() {
        if let Some((lhs, rhs)) = line.split_once(" = ")
            && let Some(name) = lhs.strip_prefix('@')
            && rhs.starts_with("weak hidden alias ")
        {
            hidden_weak.insert(name);
        }
    }
    let mut out = String::with_capacity(ir.len());
    for line in ir.lines() {
        if line.starts_with("$tz.weak.") && line.ends_with(" = comdat any") {
            continue;
        }
        if line.starts_with('@')
            && (line.contains(" = weak alias ") || line.contains(" = weak hidden alias "))
            && line.contains(", ptr @tz.weak.")
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("define hidden ")
            && let Some((ret_ty, after_at)) = rest.split_once(" @tz.weak.")
            && let Some((name, after_name)) = after_at.split_once('(')
        {
            let vis = if hidden_weak.contains(name) {
                "hidden "
            } else {
                ""
            };
            let cleaned = after_name.replacen(" comdat", "", 1);
            let _ = writeln!(out, "define weak {vis}{ret_ty} @{name}({cleaned}");
            continue;
        }
        if let Some(rest) = line.strip_prefix("@tz.weak.")
            && let Some((name, after_eq)) = rest.split_once(" = hidden global ")
        {
            let vis = if hidden_weak.contains(name) {
                "hidden "
            } else {
                ""
            };
            let cleaned = after_eq.replacen(", comdat", "", 1);
            let _ = writeln!(out, "@{name} = weak {vis}global {cleaned}");
            continue;
        }
        let _ = writeln!(out, "{line}");
    }
    std::borrow::Cow::Owned(out)
}

/// Lowers the standard IO to the WASI host: its `declare`s lose the `tsuzuri_io` import attributes,
/// so `src/runtime/os-wasi.c` defines the functions instead of the embedder. The text is edited in place (PB22).
pub(crate) fn with_wasi_host_in_place(ir: &mut String) {
    for name in ["read_line", "write"] {
        remove_all(
            ir,
            &format!(" \"wasm-import-module\"=\"tsuzuri_io\" \"wasm-import-name\"=\"{name}\""),
        );
    }
}

/// [`with_net_imports_in_place`] on a copy of the text, for the tests.
#[cfg(test)]
pub(crate) fn with_net_imports(ir: &str) -> String {
    let mut output = ir.to_owned();
    with_net_imports_in_place(&mut output);
    output
}

/// Makes the declarations of the Net primitives imports of `tsuzuri_net` (`--wasm-feature net`, E09 Phase 3): only the
/// functions that the program reaches are declared, so only those are imported. The generated JavaScript bindings
/// implement them. The text is edited in place, and only the lines that name a Net primitive are looked at (PB22).
pub(crate) fn with_net_imports_in_place(ir: &mut String) {
    let mut edits = Vec::new();
    for range in lines_holding(ir, " @tsuzuri_net_") {
        let line = &ir[range.clone()];
        let body = line.trim_end_matches(['\r', '\n']);
        if let Some((_, rest)) = body
            .strip_prefix("declare ")
            .and_then(|declaration| declaration.split_once(" @tsuzuri_net_"))
            .filter(|_| body.ends_with(')'))
        {
            let name = rest.split('(').next().unwrap_or(rest);
            edits.push((
                range.start + body.len()..range.start + body.len(),
                format!(" \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"{name}\""),
            ));
        }
    }
    replace_ranges(ir, edits);
}

/// TZ09: the Net imports of a wasm32 module that spawns (`--wasm-feature jspi`), which suspend the G
/// that calls them. Each declaration becomes the import `@tz.jspi.net.<name>`, and `@tsuzuri_net_<name>`
/// a function that keeps the G's stack pointer, stack bounds and record (the runtime's current G)
/// across the call, with the scheduler's stack in place meanwhile (`src/runtime/tzroutine-jspi.ll`,
/// which the driver appends): the Gs that run while it is suspended change them, and JSPI keeps only
/// the engine's stack. The function is `noinline`, so that the caller's stack checks never see the
/// scheduler's bounds. The text is edited in place, only the lines that name a Net primitive are looked at, and the
/// names of the new lines join `symbols` (PB22).
pub(crate) fn with_switching_net_imports_in_place(
    ir: &mut String,
    mut symbols: Option<&mut crate::runtime_cache::RuntimeSymbols>,
) {
    let mut edits = Vec::new();
    let mut wrappers = String::new();
    for range in lines_holding(ir, " @tsuzuri_net_") {
        let line = &ir[range.clone()];
        let body = line.trim_end_matches(['\r', '\n']);
        let declaration = body
            .strip_prefix("declare ")
            .and_then(|declaration| declaration.split_once(" @tsuzuri_net_"))
            .filter(|_| body.ends_with(')'))
            .and_then(|(result, rest)| {
                let (name, parameters) = rest.split_once('(')?;
                Some((result, name, parameters.strip_suffix(')')?))
            });
        let Some((result, name, parameters)) = declaration else {
            continue;
        };
        if name == "ctx_wake" {
            let line_len = body.len();
            edits.push((
                range.start + line_len..range.start + line_len,
                format!(" \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"{name}\""),
            ));
            continue;
        }
        edits.push((
            range,
            format!(
                "declare {result} @tz.jspi.net.{name}({parameters}) \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"{name}\"\n"
            ),
        ));
        let types: Vec<&str> = parameters.split(", ").filter(|ty| !ty.is_empty()).collect();
        let formals = types
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("{ty} %a{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let (call, ret) = if result == "void" {
            (String::new(), "ret void".to_owned())
        } else {
            ("%result = ".to_owned(), format!("ret {result} %result"))
        };
        let _ = write!(
            wrappers,
            "define hidden {result} @tsuzuri_net_{name}({formals}) noinline nounwind {{\nentry:\n\
             \x20 %sp = load volatile ptr, ptr addrspace(1) @__stack_pointer\n\
             \x20 %base = load volatile i32, ptr addrspace(1) @tsuzuri_stack_base\n\
             \x20 %top = load volatile i32, ptr addrspace(1) @tsuzuri_stack_top\n\
             \x20 %g = load volatile ptr, ptr @tzr_jspi_current\n\
             \x20 call void @tz.jspi.leave(ptr %sp)\n\
             \x20 {call}call {result} @tz.jspi.net.{name}({formals})\n\
             \x20 store volatile ptr %g, ptr @tzr_jspi_current\n\
             \x20 store volatile i32 %base, ptr addrspace(1) @tsuzuri_stack_base\n\
             \x20 store volatile i32 %top, ptr addrspace(1) @tsuzuri_stack_top\n\
             \x20 store volatile ptr %sp, ptr addrspace(1) @__stack_pointer\n\
             \x20 {ret}\n}}\n"
        );
    }
    if let Some(symbols) = symbols.as_mut() {
        for (_, declaration) in &edits {
            symbols.extend(declaration);
        }
        symbols.extend(&wrappers);
    }
    replace_ranges(ir, edits);
    if !wrappers.is_empty() {
        if !ir.ends_with('\n') {
            ir.push('\n');
        }
        ir.push_str(&wrappers);
    }
}

/// Sets the WASM heap limit in the heap runtime's three comparisons, and in the one of
/// `@tz.string.latin1_fits` (PM03: the same limit on the UTF-16 size of a Latin-1 string). Only whole
/// lines match, so string constants containing the same text stay unchanged.
pub(crate) fn with_wasm_heap_limit(ir: String, limit: u64) -> String {
    let mut ir = ir;
    with_wasm_heap_limit_in_place(&mut ir, limit);
    ir
}

/// [`with_wasm_heap_limit`] on the text in place: only the lines with the default limit are looked at (PB22).
pub(crate) fn with_wasm_heap_limit_in_place(ir: &mut String, limit: u64) {
    if limit == crate::driver::DEFAULT_WASM_MAX_MEMORY {
        return;
    }
    // Each line below holds the default limit or the limit less the header of a block.
    let mut lines = lines_holding(ir, "16777184");
    lines.extend(lines_holding(ir, "16777216"));
    lines.sort_by_key(|line| line.start);
    lines.dedup();
    let mut edits = Vec::new();
    for range in lines {
        let line = &ir[range.clone()];
        let body = line.trim_end_matches(['\r', '\n']);
        let ending = &line[body.len()..];
        let replacement = match body {
            "  %fits = icmp ule i64 %size, 16777184"
            | "  %fits = icmp ule i64 %new_size, 16777184"
            | "  %latin1_fits = icmp ule i64 %size, 16777184" => {
                let (prefix, _) = body
                    .rsplit_once(' ')
                    .expect("heap limit lines end with a constant");
                format!("{prefix} {}{ending}", limit - 32)
            }
            "  %within = icmp ule i64 %end, 16777216" => {
                format!("  %within = icmp ule i64 %end, {limit}{ending}")
            }
            // Above 2 GiB `%begin + %needed` can wrap in i32; `%begin` never exceeds the limit.
            "  %within = icmp ule i32 %end, 16777216" if limit > 1 << 31 => format!(
                "  %room = sub i32 {limit}, %begin{ending}  %within = icmp ule i32 %needed, %room{ending}"
            ),
            "  %within = icmp ule i32 %end, 16777216" => {
                format!("  %within = icmp ule i32 %end, {limit}{ending}")
            }
            _ => continue,
        };
        edits.push((range, replacement));
    }
    replace_ranges(ir, edits);
}

/// Bytes kept below every checked frame for unchecked code: the threads runtime
/// C and the appended i128 helpers, whose frames total under 1 KiB.
const STACK_CHECK_MARGIN: u32 = 4096;

/// The start function of `Routine.go` (TZ02): runs the boxed owned function once, as `Owned.call`
/// does (the environment is borrowed), then drops it and frees the box.
const ROUTINE_OWNED_START: &str = "define internal void @tz.tzroutine.owned(ptr %box) {\nentry:\n  %closure = load %tz.closure, ptr %box\n  %desc = extractvalue %tz.closure %closure, 0\n  %code = load ptr, ptr %desc\n  %env = extractvalue %tz.closure %closure, 1\n  %unit = call i8 %code(i8 0, ptr %env, i1 true)\n  call void @tz.closure.drop(%tz.closure %closure)\n  call void @tz.free(ptr %box)\n  ret void\n}\n";

/// Exports that the host calls after a trap, which can leave the stack pointer below the guard:
/// the readers of the overflow report (A23). They only read globals, so they have no check.
const UNCHECKED_STACK_EXPORTS: [&str; 2] = ["@tsuzuri_overflow_count(", "@tsuzuri_overflow_hit("];

/// Where the stack checks of `with_stack_checks` find a function's stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StackBounds {
    /// The module's own stack, `__stack_low` to `__stack_high`.
    Main,
    /// The bounds of `--wasm-feature threads`, which the host sets for a worker before any call:
    /// their loads are `!invariant.load`, so LLVM merges inlined checks and hoists them out of loops.
    Workers,
    /// The bounds of each G of `--wasm-feature jspi` (TZ09), which the stack switch writes while
    /// the program runs: plain loads.
    Switched,
}

/// Checks every function's stack pointer, after its static frame is allocated,
/// against its stack, so an overflow traps before the frame is used instead of
/// wrapping below address 0 into grown memory or running into a worker stack's neighbor.
pub(crate) fn with_stack_checks(ir: String, bounds: StackBounds) -> String {
    let mut output = String::with_capacity(ir.len() + ir.len() / 8);
    let mut lines = ir.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        output.push_str(line);
        let header = line.trim_end();
        if !header.starts_with("define ")
            || !header.ends_with('{')
            || UNCHECKED_STACK_EXPORTS
                .iter()
                .any(|name| header.contains(name))
        {
            continue;
        }
        if let Some(label) = lines.next_if(|next| {
            let label = next.split(';').next().unwrap_or_default().trim_end();
            !label.starts_with([' ', '\t']) && label.ends_with(':')
        }) {
            output.push_str(label);
        }
        // Inlining the check splits the entry block, so its static allocas move
        // ahead of the call to stay static allocations that SROA can promote.
        let mut allocas = String::new();
        let mut rest = String::new();
        for next in lines.by_ref() {
            let body = next.trim_start();
            if body.split_once(" = ").is_some_and(|(_, value)| {
                value.starts_with("alloca ")
                    && !value.contains(", i32 %")
                    && !value.contains(", i64 %")
            }) {
                allocas.push_str(next);
                continue;
            }
            rest.push_str(next);
            if ["br ", "ret", "switch ", "unreachable", "indirectbr "]
                .iter()
                .any(|terminator| body.starts_with(terminator))
            {
                break;
            }
        }
        output.push_str(&allocas);
        output.push_str("  call void @tz.stack.check()\n");
        output.push_str(&rest);
    }
    // The frame address is the stack pointer after the static frame. Unlike
    // stacksave it has no side effects, so LLVM can merge inlined checks and, with
    // invariant bounds, hoist them out of loops.
    output.push_str(
        "declare ptr @llvm.frameaddress.p0(i32 immarg)\n@__stack_low = external global i8\n@__stack_high = external global i8\n",
    );
    let invariant = match bounds {
        StackBounds::Main => None,
        StackBounds::Workers => Some(", !invariant.load !{}"),
        StackBounds::Switched => Some(""),
    };
    if let Some(invariant) = invariant {
        let _ = write!(
            output,
            "@tsuzuri_stack_base = addrspace(1) global i32 0\n@tsuzuri_stack_top = addrspace(1) global i32 0\n\
             ; Zero bounds mean the main stack, so a worker whose host never set its\n\
             ; bounds traps on its first call instead of running unchecked.\n\
             define internal void @tz.stack.check() nounwind {{\nentry:\n\
             \x20 %pointer = call ptr @llvm.frameaddress.p0(i32 0)\n\
             \x20 %sp = ptrtoint ptr %pointer to i32\n\
             \x20 %worker_top = load i32, ptr addrspace(1) @tsuzuri_stack_top{invariant}\n\
             \x20 %main = icmp eq i32 %worker_top, 0\n\
             \x20 %main_top = ptrtoint ptr @__stack_high to i32\n\
             \x20 %top = select i1 %main, i32 %main_top, i32 %worker_top\n\
             \x20 %worker_base = load i32, ptr addrspace(1) @tsuzuri_stack_base{invariant}\n\
             \x20 %main_base = ptrtoint ptr @__stack_low to i32\n\
             \x20 %base = select i1 %main, i32 %main_base, i32 %worker_base\n"
        );
    } else {
        output.push_str(
            "define internal void @tz.stack.check() nounwind {\nentry:\n\
             \x20 %pointer = call ptr @llvm.frameaddress.p0(i32 0)\n\
             \x20 %sp = ptrtoint ptr %pointer to i32\n\
             \x20 %top = ptrtoint ptr @__stack_high to i32\n\
             \x20 %base = ptrtoint ptr @__stack_low to i32\n",
        );
    }
    let _ = write!(
        output,
        "  %limit = add i32 %base, {STACK_CHECK_MARGIN}\n  %offset = sub i32 %sp, %limit\n  %range = sub i32 %top, %limit\n  %inside = icmp ule i32 %offset, %range\n  br i1 %inside, label %done, label %overflow\noverflow:\n  call void @llvm.trap()\n  unreachable\ndone:\n  ret void\n}}\n"
    );
    output
}

#[path = "llvm_anchor.rs"]
mod anchor;
#[path = "llvm_bulk.rs"]
mod bulk;
#[path = "llvm_bytes_search.rs"]
mod bytes_search;
#[path = "llvm_byvalue.rs"]
pub(crate) mod byvalue;
#[path = "llvm_channel.rs"]
mod channel;
#[path = "llvm_compare.rs"]
mod compare;
#[path = "llvm_context.rs"]
mod context;
#[path = "llvm_cpu.rs"]
mod cpu;
#[path = "llvm_display.rs"]
mod display;
#[path = "llvm_domain.rs"]
mod domain;
#[path = "llvm_exception.rs"]
mod exception;
#[path = "llvm_gpu.rs"]
mod gpu_host;
#[path = "llvm_hash.rs"]
mod hash;
#[path = "llvm_abi.rs"]
pub(crate) mod host_abi;
#[path = "llvm_imports.rs"]
mod imports;
#[path = "llvm_objc.rs"]
mod objc;
pub(crate) use objc::class_symbol as objc_class_symbol;
pub use objc::uses_objc;
#[path = "llvm_com.rs"]
pub mod com;
pub use com::uses_com_ole32;
#[path = "llvm_concurrency.rs"]
pub(crate) mod concurrency;
#[path = "llvm_io.rs"]
mod io;
#[path = "llvm_list.rs"]
mod list;
#[path = "llvm_mainthread.rs"]
mod mainthread;
#[path = "llvm_math.rs"]
mod math;
#[path = "llvm_narrow_shift.rs"]
pub(crate) mod narrow_shift;
#[path = "llvm_overflow.rs"]
mod overflow_emit;
#[path = "llvm_parallel.rs"]
mod parallel;
#[path = "llvm_preempt.rs"]
pub(crate) mod preempt;
#[path = "llvm_ranges.rs"]
mod range_flags;
#[path = "llvm_recursive.rs"]
mod recursive;
#[path = "llvm_select.rs"]
mod select;
#[path = "llvm_shared.rs"]
mod shared;
#[path = "llvm_simd.rs"]
mod simd;
#[path = "llvm_strings.rs"]
mod strings;
#[path = "llvm_sync.rs"]
mod sync;
#[path = "llvm_tag_facts.rs"]
mod tag_facts;
#[path = "llvm_timer.rs"]
mod timer;
#[path = "llvm_tzroutine_stack.rs"]
pub(crate) mod tzroutine_stack;
#[path = "llvm_wait.rs"]
mod wait;
#[path = "llvm_waits.rs"]
mod waits;
pub(crate) use gpu_host::{
    declares_gpu_runtime, runtime_source as gpu_runtime_source, with_wasm_gpu_host,
    with_wasm_gpu_host_in_place,
};
pub(crate) use host_abi::uses_host_abi;

pub fn emit(module: &CheckedModule, entry: Entry) -> Result<String, Diagnostic> {
    emit_target(module, entry, false)
}

/// Every test or bench of a runner entry; `None` for the other entries.
fn runner_selection(module: &CheckedModule, entry: Entry) -> Option<Vec<usize>> {
    match entry {
        Entry::TestRunner => Some((0..module.tests.len()).collect()),
        Entry::BenchRunner => Some((0..module.benches.len()).collect()),
        Entry::Library | Entry::Console => None,
    }
}

pub fn emit_target(module: &CheckedModule, entry: Entry, wasm: bool) -> Result<String, Diagnostic> {
    emit_with_options(
        module,
        EmitOptions {
            entry,
            wasm,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        },
    )
}

/// PB10 Phase 2: emits structured IR sections and splits them directly into codegen units without
/// concatenating all functions into a single multi-megabyte IR string when no whole-module text
/// rewrite applies; falls back to `split_with_options` on whole-module passes.
pub(crate) fn emit_sections_with_closure_inlining(
    module: &CheckedModule,
    options: EmitOptions,
    suppress_closure_inlining: bool,
) -> Result<Option<(Vec<String>, crate::runtime_cache::RuntimeSymbols)>, Diagnostic> {
    let tests = runner_selection(module, options.entry);
    let _target = layout::target_scope(options.wasm);
    let concurrency = ConcurrencyTraits::of(module);
    let instrumentation = Instrumentation {
        allocator: options.allocator,
        runtime_objects: options.runtime_objects,
        wasm_simd128: options.wasm_simd128,
        f16: options.f16,
        executable_roots: options.entry == Entry::Console,
        normalize_names: options.entry == Entry::Console,
        suppress_closure_inlining,
        ..Instrumentation::default()
    };
    let spawning = concurrency.spawns || (!options.wasm && concurrency.parallel);
    if spawning
        || blocking_externs(module, options.wasm)
        || (!options.wasm && !suppress_closure_inlining)
    {
        return Ok(None);
    }
    let mut stats = SpecializationStats::default();
    emit_program_sections_direct(
        module,
        options.entry,
        options.wasm,
        tests.as_deref(),
        options.debug_output,
        instrumentation,
        concurrency,
        &mut stats,
    )
}

pub fn emit_units(
    module: &CheckedModule,
    options: EmitOptions,
    modules: &[&str],
    split_options: split::SplitOptions,
    suppress_closure_inlining: bool,
) -> Result<Option<Vec<split::Unit>>, Diagnostic> {
    if let Some((sections, _)) =
        emit_sections_with_closure_inlining(module, options, suppress_closure_inlining)?
    {
        let refs: Vec<&str> = sections.iter().map(String::as_str).collect();
        return Ok(split::split_sections(
            &split::SplitSections {
                sections: &refs,
                modules,
            },
            split_options,
        )
        .ok());
    }
    let tests = runner_selection(module, options.entry);
    let instrumentation = Instrumentation {
        allocator: options.allocator,
        runtime_objects: options.runtime_objects,
        wasm_simd128: options.wasm_simd128,
        f16: options.f16,
        executable_roots: options.entry == Entry::Console,
        normalize_names: options.entry == Entry::Console,
        suppress_closure_inlining,
        ..Instrumentation::default()
    };
    let (ir, _, _, split_reachability) = emit_program_tracked_with_reachability(
        module,
        options.entry,
        options.wasm,
        tests.as_deref(),
        options.debug_output,
        instrumentation,
    )?;
    let reachability = (!split_reachability.is_empty()).then_some(&split_reachability);
    Ok(split::split_with_reachability(
        &split::SplitInput { ir: &ir, modules },
        split_options,
        reachability,
    )
    .ok())
}

/// Computes per-symbol concurrency reachability flags (`REACH_SCOPE_BOUNDARY`, `REACH_PREEMPT`,
/// `REACH_STACK_PROBE`) for PB07 codegen-unit cache keys on an already-emitted IR text (PR36).
pub(crate) fn concurrency_reachability_flags(
    module: &CheckedModule,
    entry: Entry,
    wasm: bool,
    executable_roots: bool,
    ir: &str,
) -> BTreeMap<String, u8> {
    let concurrency = ConcurrencyTraits::of(module);
    let spawn = concurrency.spawns;
    let spawning = spawn || (!wasm && concurrency.parallel);
    if !spawning {
        return BTreeMap::new();
    }
    let tests = runner_selection(module, entry);
    let roots = tests
        .as_deref()
        .map(|selected| {
            selected
                .iter()
                .map(|index| {
                    if entry == Entry::BenchRunner {
                        module.benches[*index].function
                    } else {
                        module.tests[*index].function
                    }
                })
                .collect::<Vec<_>>()
        })
        .or_else(|| executable_roots.then(|| self::executable_roots(module)));
    let pruned = roots.is_some();
    let reach = program_reach_plan(module, roots.as_deref(), entry == Entry::BenchRunner);
    let emitted: Vec<bool> = (0..module.functions.len())
        .map(|id| reach.reachable.contains(&id))
        .collect();
    let emitted_names = if pruned && executable_roots && entry == Entry::Console {
        build_emitted_names(module, &reach.visit_order)
    } else {
        build_passthrough_names(module, &emitted)
    };
    let plan = concurrency::analyze(
        module,
        &reach.reachable,
        pruned.then_some(&reach.reached_vtables),
        entry,
        tests.as_deref(),
        wasm,
    );
    let all_exports = tzroutine_exports(module);
    let probe_targets = plan.probe_ir_targets(ir, &emitted_names.function_names, &all_exports);
    let preempt_targets = if !wasm && spawn {
        plan.preempt_ir_targets(ir, &emitted_names.function_names, &all_exports)
    } else {
        BTreeSet::new()
    };
    plan.split_reachability_flags(
        ir,
        &preempt_targets,
        &probe_targets,
        &all_exports,
        !wasm && spawn,
    )
}

pub fn emit_with_options(
    module: &CheckedModule,
    options: EmitOptions,
) -> Result<String, Diagnostic> {
    emit_finished_inner(module, options, Finish::default(), false).map(|(ir, _)| ir)
}

/// [`emit_with_options`] for the driver, with what `finish` asks, and the names of the text.
pub(crate) fn emit_finished(
    module: &CheckedModule,
    options: EmitOptions,
    finish: Finish,
) -> Result<(String, Option<crate::runtime_cache::RuntimeSymbols>), Diagnostic> {
    emit_finished_inner(module, options, finish, !finish.suppress_closure_inlining)
}

fn emit_finished_inner(
    module: &CheckedModule,
    options: EmitOptions,
    finish: Finish,
    inline_small_allocator: bool,
) -> Result<(String, Option<crate::runtime_cache::RuntimeSymbols>), Diagnostic> {
    let tests = runner_selection(module, options.entry);
    emit_program_tracked(
        module,
        options.entry,
        options.wasm,
        tests.as_deref(),
        options.debug_output,
        Instrumentation {
            allocator: options.allocator,
            runtime_objects: options.runtime_objects,
            partition_numeric_runtime: finish.partition_numeric_runtime,
            wasm_simd128: options.wasm_simd128,
            f16: options.f16,
            suppress_closure_inlining: finish.suppress_closure_inlining,
            inline_small_allocator,
            simplify: finish.simplify,
            notes: finish.notes,
            ..Instrumentation::default()
        },
    )
    .map(|(ir, _, symbols)| (ir, symbols))
}

/// `emit_with_options` with PR70 typed-AST simplification enabled.
pub fn emit_simplified(module: &CheckedModule, options: EmitOptions) -> Result<String, Diagnostic> {
    let tests = runner_selection(module, options.entry);
    emit_program(
        module,
        options.entry,
        options.wasm,
        tests.as_deref(),
        options.debug_output,
        Instrumentation {
            allocator: options.allocator,
            runtime_objects: options.runtime_objects,
            wasm_simd128: options.wasm_simd128,
            f16: options.f16,
            simplify: true,
            ..Instrumentation::default()
        },
    )
    .map(|(ir, _)| ir)
}

/// `emit_with_options` with the overflow flags that `flags` names, instead of those of
/// `TSUZURI_RANGE_FLAGS` or the default (PR02).
pub fn emit_with_range_flags(
    module: &CheckedModule,
    options: EmitOptions,
    flags: RangeFlags,
) -> Result<String, Diagnostic> {
    let tests = runner_selection(module, options.entry);
    emit_program(
        module,
        options.entry,
        options.wasm,
        tests.as_deref(),
        options.debug_output,
        Instrumentation {
            allocator: options.allocator,
            runtime_objects: options.runtime_objects,
            wasm_simd128: options.wasm_simd128,
            f16: options.f16,
            range_flags: Some(flags),
            ..Instrumentation::default()
        },
    )
    .map(|(ir, _)| ir)
}

/// `emit_with_options` in the drop plan mode `mode`, instead of that of `TSUZURI_DROP_PLAN` or the
/// default (PR62).
pub fn emit_with_drop_plan(
    module: &CheckedModule,
    options: EmitOptions,
    mode: DropPlanMode,
) -> Result<String, Diagnostic> {
    let tests = runner_selection(module, options.entry);
    emit_program(
        module,
        options.entry,
        options.wasm,
        tests.as_deref(),
        options.debug_output,
        Instrumentation {
            allocator: options.allocator,
            runtime_objects: options.runtime_objects,
            wasm_simd128: options.wasm_simd128,
            f16: options.f16,
            drop_plan: Some(mode),
            ..Instrumentation::default()
        },
    )
    .map(|(ir, _)| ir)
}

/// `emit_with_options` in the tag fact mode `mode`, instead of that of `TSUZURI_TAG_FACTS` or the
/// default (PR67).
pub fn emit_with_tag_facts(
    module: &CheckedModule,
    options: EmitOptions,
    mode: TagFacts,
) -> Result<String, Diagnostic> {
    let tests = runner_selection(module, options.entry);
    emit_program(
        module,
        options.entry,
        options.wasm,
        tests.as_deref(),
        options.debug_output,
        Instrumentation {
            allocator: options.allocator,
            runtime_objects: options.runtime_objects,
            wasm_simd128: options.wasm_simd128,
            f16: options.f16,
            tag_facts: Some(mode),
            ..Instrumentation::default()
        },
    )
    .map(|(ir, _)| ir)
}

/// `emit_with_options` for the canonical compact string form (PM03, PB44).
pub fn emit_with_strings(
    module: &CheckedModule,
    options: EmitOptions,
    _form: StringForm,
) -> Result<String, Diagnostic> {
    emit_with_options(module, options)
}

pub fn emit_with_trap_info(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
) -> Result<EmitOutput, Diagnostic> {
    emit_with_trap_info_numbered(module, options, sources, &|_| TrapNumbering::Dense)
}

/// [`emit_with_trap_info`] where `numbering` chooses how the sites are numbered from the number of bytes of the
/// program's IR before the instrumentation (PB07 Phase 2).
pub fn emit_with_trap_info_numbered(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    numbering: &dyn Fn(usize) -> TrapNumbering,
) -> Result<EmitOutput, Diagnostic> {
    emit_with_trap_info_finished(module, options, sources, numbering, Finish::default())
}

/// [`emit_with_trap_info_numbered`] for the driver, with what `finish` asks.
pub(crate) fn emit_with_trap_info_finished(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    numbering: &dyn Fn(usize) -> TrapNumbering,
    finish: Finish,
) -> Result<EmitOutput, Diagnostic> {
    let tests = runner_selection(module, options.entry);
    let (ir, marks) = emit_program(
        module,
        options.entry,
        options.wasm,
        tests.as_deref(),
        options.debug_output,
        Instrumentation {
            traps: true,
            runtime_objects: options.runtime_objects,
            partition_numeric_runtime: finish.partition_numeric_runtime,
            wasm_simd128: options.wasm_simd128,
            allocator: options.allocator,
            f16: options.f16,
            suppress_closure_inlining: finish.suppress_closure_inlining,
            inline_small_allocator: !finish.suppress_closure_inlining,
            simplify: finish.simplify,
            notes: finish.notes,
            ..Instrumentation::default()
        },
    )?;
    // The notes stay out of the size that chooses the numbering, as before PB22 when the driver added them afterwards.
    let numbering = numbering(ir.len() - finish.notes.len());
    traps::instrument_numbered(
        ir,
        module,
        marks.unwrap(),
        sources,
        options.wasm,
        false,
        numbering,
    )
}

pub fn emit_with_debug_info(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    optimized: bool,
    trap_info: bool,
) -> Result<EmitOutput, Diagnostic> {
    emit_with_debug_info_numbered(module, options, sources, optimized, trap_info, &|_| {
        TrapNumbering::Dense
    })
}

/// [`emit_with_debug_info`] with the numbering of [`emit_with_trap_info_numbered`].
pub fn emit_with_debug_info_numbered(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    optimized: bool,
    trap_info: bool,
    numbering: &dyn Fn(usize) -> TrapNumbering,
) -> Result<EmitOutput, Diagnostic> {
    emit_with_debug_info_finished(
        module,
        options,
        sources,
        optimized,
        trap_info,
        numbering,
        Finish::default(),
    )
    .map(|(output, _)| output)
}

/// [`emit_with_debug_info_numbered`] for the driver, with what `finish` asks.
pub(crate) fn emit_with_debug_info_finished(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    optimized: bool,
    trap_info: bool,
    numbering: &dyn Fn(usize) -> TrapNumbering,
    finish: Finish,
) -> Result<Tracked, Diagnostic> {
    if sources.is_empty() {
        return Err(Diagnostic::of(
            DiagnosticKind::DebugInfoWithoutSourceMap,
            "debug information requires a source map",
            Span::default(),
        ));
    }
    let tests = runner_selection(module, options.entry);
    let (ir, marks, symbols) = emit_program_tracked(
        module,
        options.entry,
        options.wasm,
        tests.as_deref(),
        options.debug_output,
        Instrumentation {
            traps: trap_info,
            debug: Some((sources, optimized)),
            runtime_objects: options.runtime_objects,
            partition_numeric_runtime: finish.partition_numeric_runtime,
            wasm_simd128: options.wasm_simd128,
            allocator: options.allocator,
            f16: options.f16,
            suppress_closure_inlining: finish.suppress_closure_inlining,
            inline_small_allocator: !finish.suppress_closure_inlining,
            notes: finish.notes,
            ..Instrumentation::default()
        },
    )?;
    if let Some(marks) = marks {
        let numbering = numbering(ir.len() - finish.notes.len());
        traps::instrument_numbered(ir, module, marks, sources, options.wasm, false, numbering)
            .map(|output| (output, None))
    } else {
        Ok((
            EmitOutput {
                ir,
                trap_sites: Vec::new(),
                stable_sites: false,
            },
            symbols,
        ))
    }
}

/// A native executable (`Entry::Console`) defines only the functions that its entry or an export
/// reaches (`executable_roots`): the other public functions are `internal` there, so nothing can
/// call them, yet `-O0` would still compile them (PB03 D1). Libraries keep every public function.
pub fn emit_native_build(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    debug: Option<bool>,
    trap_info: bool,
) -> Result<EmitOutput, Diagnostic> {
    emit_native_build_numbered(module, options, sources, debug, trap_info, &|_| {
        TrapNumbering::Dense
    })
}

/// [`emit_native_build`] where `numbering` chooses how the trap sites are numbered from the number of bytes of the
/// program's IR before the instrumentation (`--trap-info`; PB07 Phase 2).
pub fn emit_native_build_numbered(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    debug: Option<bool>,
    trap_info: bool,
    numbering: &dyn Fn(usize) -> TrapNumbering,
) -> Result<EmitOutput, Diagnostic> {
    emit_native_build_with_inlining(
        module, options, sources, debug, trap_info, false, false, false, numbering,
    )
    .map(|(output, _)| output)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_native_sections_with_inlining(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    suppress_closure_inlining: bool,
    partition_numeric_runtime: bool,
    simplify: bool,
) -> Result<Option<(Vec<String>, crate::runtime_cache::RuntimeSymbols)>, Diagnostic> {
    if options.wasm || !crate::check::domain_calls(module).is_empty() || !suppress_closure_inlining
    {
        return Ok(None);
    }
    let _target = layout::target_scope(false);
    let concurrency = ConcurrencyTraits::of(module);
    if concurrency.spawns || concurrency.parallel || blocking_externs(module, false) {
        return Ok(None);
    }
    let trusted_array = sources.iter().any(|source| {
        source.path == "std/Array.tz" && source.text == include_str!("../std/Array.tz")
    });
    let trusted_checksum = sources.iter().any(|source| {
        source.path == "std/Checksum.tz" && source.text == include_str!("../std/Checksum.tz")
    });
    let mut stats = SpecializationStats::default();
    emit_program_sections_direct(
        module,
        options.entry,
        false,
        None,
        options.debug_output,
        Instrumentation {
            cpu_dispatch: trusted_array,
            checksum_cpu_dispatch: trusted_checksum,
            allocator: options.allocator,
            f16: options.f16,
            multiversion: true,
            runtime_objects: options.runtime_objects,
            partition_numeric_runtime,
            wasm_simd128: false,
            executable_roots: options.entry == Entry::Console,
            normalize_names: options.entry == Entry::Console,
            suppress_closure_inlining,
            inline_small_allocator: !suppress_closure_inlining,
            simplify,
            ..Instrumentation::default()
        },
        concurrency,
        &mut stats,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_native_build_with_inlining(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    debug: Option<bool>,
    trap_info: bool,
    suppress_closure_inlining: bool,
    partition_numeric_runtime: bool,
    simplify: bool,
    numbering: &dyn Fn(usize) -> TrapNumbering,
) -> Result<Tracked, Diagnostic> {
    emit_native_inner(
        module,
        options,
        sources,
        debug,
        trap_info,
        cpu::host_levels(),
        options.entry == Entry::Console,
        suppress_closure_inlining,
        partition_numeric_runtime,
        simplify,
        numbering,
    )
}

/// `emit_native_build` for a CPU whose runtime detects `levels`, bit `L` for level `L` of
/// `syntax::CPU_TARGETS`: `@cpu` functions get versions for these levels (F08 Phase 3). It keeps
/// every public function, whatever the entry is.
pub fn emit_native_build_for(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    debug: Option<bool>,
    trap_info: bool,
    levels: u8,
) -> Result<EmitOutput, Diagnostic> {
    emit_native_inner(
        module,
        options,
        sources,
        debug,
        trap_info,
        levels,
        false,
        false,
        false,
        false,
        &|_| TrapNumbering::Dense,
    )
    .map(|(output, _)| output)
}

#[allow(clippy::too_many_arguments)]
fn emit_native_inner(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    debug: Option<bool>,
    trap_info: bool,
    levels: u8,
    executable_roots: bool,
    suppress_closure_inlining: bool,
    partition_numeric_runtime: bool,
    simplify: bool,
    numbering: &dyn Fn(usize) -> TrapNumbering,
) -> Result<Tracked, Diagnostic> {
    if options.wasm {
        return Err(Diagnostic::of(
            DiagnosticKind::OptionRequiresBuild,
            "CPU dispatch is native-only",
            Span::default(),
        ));
    }
    // B10: the report of an executable's trap also writes the chain of frames, which every function keeps
    // (pruned to the functions that the entry reaches or not, as `emit_native_build_for` keeps them all).
    let backtrace =
        trap_info && options.entry == Entry::Console && crate::target::current_platform().unix();
    // B10: a program that calls `Domain.run` runs on the tracked heap of the trap runtime, and its traps
    // return to the innermost failure domain.
    if !crate::check::domain_calls(module).is_empty() {
        let output = emit_trap_mode(
            module,
            options,
            sources,
            debug,
            TrapMode {
                cpu_dispatch: true,
                levels,
                wrappers: false,
                executable_roots,
                backtrace,
                partition_numeric_runtime,
                simplify,
            },
        )?;
        domain_without_callbacks(module, &output.ir)?;
        return Ok((output, None));
    }
    let trusted_array = sources.iter().any(|source| {
        source.path == "std/Array.tz" && source.text == include_str!("../std/Array.tz")
    });
    let trusted_checksum = sources.iter().any(|source| {
        source.path == "std/Checksum.tz" && source.text == include_str!("../std/Checksum.tz")
    });
    let (ir, marks, symbols) = emit_program_tracked(
        module,
        options.entry,
        false,
        None,
        options.debug_output,
        Instrumentation {
            traps: trap_info,
            debug: debug.map(|optimized| (sources, optimized)),
            cpu_dispatch: trusted_array,
            checksum_cpu_dispatch: trusted_checksum,
            allocator: options.allocator,
            f16: options.f16,
            multiversion: true,
            runtime_objects: options.runtime_objects,
            partition_numeric_runtime,
            wasm_simd128: false,
            executable_roots,
            normalize_names: executable_roots,
            suppress_closure_inlining,
            inline_small_allocator: !suppress_closure_inlining,
            simplify,
            ..Instrumentation::default()
        },
    )?;
    let (mut output, mut symbols) = if let Some(marks) = marks {
        let numbering = numbering(ir.len());
        let output = traps::instrument_with(
            ir,
            module,
            marks,
            sources,
            traps::InstrumentOptions {
                wasm: false,
                raise: false,
                backtrace,
            },
            numbering,
        )?;
        (output, None)
    } else {
        (
            EmitOutput {
                ir,
                trap_sites: Vec::new(),
                stable_sites: false,
            },
            symbols,
        )
    };
    // Only a `@cpu` function carries the mark that `cpu::multiversion` replaces with versions of new names.
    if module
        .functions
        .iter()
        .any(|function| function.origin.cpu != 0)
    {
        symbols = None;
    }
    output.ir = cpu::multiversion(output.ir, module, levels, options.f16)?;
    if backtrace {
        output.ir = traps::with_frame_pointers(&output.ir);
    }
    Ok((output, symbols))
}

/// Emits a native build whose exports also come as `tsuzuri_try_<name>`: a trap inside one returns
/// to the host with a status instead of ending the process (E14 Phase 2).
pub fn emit_trap_return(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    debug: Option<bool>,
    cpu_dispatch: bool,
) -> Result<EmitOutput, Diagnostic> {
    emit_trap_return_with_simplify(module, options, sources, debug, cpu_dispatch, false)
}

pub(crate) fn emit_trap_return_with_simplify(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    debug: Option<bool>,
    cpu_dispatch: bool,
    simplify: bool,
) -> Result<EmitOutput, Diagnostic> {
    emit_trap_mode(
        module,
        options,
        sources,
        debug,
        TrapMode {
            cpu_dispatch,
            levels: cpu::host_levels(),
            wrappers: true,
            executable_roots: false,
            backtrace: false,
            partition_numeric_runtime: false,
            simplify,
        },
    )
}

/// How [`emit_trap_mode`] builds a program whose traps return to a boundary or a failure domain.
struct TrapMode {
    cpu_dispatch: bool,
    /// The CPU levels that `@cpu` functions get versions for.
    levels: u8,
    /// The `tsuzuri_try_<name>` wrappers of `--trap-mode return`.
    wrappers: bool,
    executable_roots: bool,
    /// The crash report of a `--trap-info` executable (B10 Phase 1).
    backtrace: bool,
    /// PB48 D5: embed only the dependency-closed numeric family slice when no external link inputs exist.
    partition_numeric_runtime: bool,
    /// PR70: typed-AST simplification pass enabled.
    simplify: bool,
}

/// The build of `--trap-mode return` (E14) and of a program with `Domain.run` (B10): the heap is the trap
/// runtime's tracked one, and the report of a trap raises it to the innermost boundary or domain first.
fn emit_trap_mode(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    debug: Option<bool>,
    mode: TrapMode,
) -> Result<EmitOutput, Diagnostic> {
    let cpu_dispatch = mode.cpu_dispatch;
    if options.wasm {
        return Err(Diagnostic::of(
            DiagnosticKind::OptionRequiresBuild,
            "--trap-mode return is native-only",
            Span::default(),
        ));
    }
    let trusted_array = cpu_dispatch
        && sources.iter().any(|source| {
            source.path == "std/Array.tz" && source.text == include_str!("../std/Array.tz")
        });
    let trusted_checksum = cpu_dispatch
        && sources.iter().any(|source| {
            source.path == "std/Checksum.tz" && source.text == include_str!("../std/Checksum.tz")
        });
    let (ir, marks) = emit_program(
        module,
        options.entry,
        false,
        None,
        options.debug_output,
        Instrumentation {
            traps: true,
            debug: debug.map(|optimized| (sources, optimized)),
            cpu_dispatch: trusted_array,
            checksum_cpu_dispatch: trusted_checksum,
            trap_return: true,
            runtime_objects: options.runtime_objects,
            partition_numeric_runtime: mode.partition_numeric_runtime,
            wasm_simd128: false,
            allocator: options.allocator,
            f16: options.f16,
            multiversion: cpu_dispatch,
            executable_roots: mode.executable_roots,
            simplify: mode.simplify,
            ..Instrumentation::default()
        },
    )?;
    let mut output = traps::instrument_with(
        ir,
        module,
        marks.unwrap(),
        sources,
        traps::InstrumentOptions {
            wasm: false,
            raise: true,
            backtrace: mode.backtrace,
        },
        TrapNumbering::Dense,
    )?;
    output.ir = cpu::multiversion(output.ir, module, mode.levels, options.f16)?;
    if mode.wrappers {
        let wrappers = host_abi::try_wrappers(&output.ir, module);
        output.ir.push_str(&wrappers);
    }
    if mode.backtrace {
        output.ir = traps::with_frame_pointers(&output.ir);
    }
    Ok(output)
}

/// The CPU kernels of `src/runtime/cpu.c` that std functions call in native builds (F08), as
/// (symbol, LLVM result type), in the order of their declarations.
pub const CPU_KERNELS: [(&str, &str); 20] = [
    ("tsuzuri_cpu_sum_i8", "i8"),
    ("tsuzuri_cpu_sum_i16", "i16"),
    ("tsuzuri_cpu_sum_i32", "i32"),
    ("tsuzuri_cpu_sum_i64", "i64"),
    ("tsuzuri_cpu_min_i8", "i64"),
    ("tsuzuri_cpu_min_i16", "i64"),
    ("tsuzuri_cpu_min_i32", "i64"),
    ("tsuzuri_cpu_min_i64", "i64"),
    ("tsuzuri_cpu_min_i8u", "i64"),
    ("tsuzuri_cpu_min_i16u", "i64"),
    ("tsuzuri_cpu_min_i32u", "i64"),
    ("tsuzuri_cpu_min_i64u", "i64"),
    ("tsuzuri_cpu_max_i8", "i64"),
    ("tsuzuri_cpu_max_i16", "i64"),
    ("tsuzuri_cpu_max_i32", "i64"),
    ("tsuzuri_cpu_max_i64", "i64"),
    ("tsuzuri_cpu_max_i8u", "i64"),
    ("tsuzuri_cpu_max_i16u", "i64"),
    ("tsuzuri_cpu_max_i32u", "i64"),
    ("tsuzuri_cpu_max_i64u", "i64"),
];

/// The kernel that replaces the body of a specialized std function (F08): `Array.sum` and the
/// `min_index`/`max_index` helpers of `Array.min`/`Array.max` over 8- to 64-bit integers. A sum
/// is the same bits for both signs, so it shares the signed kernel.
pub(super) fn cpu_kernel(function: &CheckedFunction) -> Option<&'static str> {
    if function.origin.module != ModuleOrigin::Std || function.module != "Array" {
        return None;
    }
    let [Type::Reference(array, false)] = function.signature.parameters.as_slice() else {
        return None;
    };
    let Type::Array(element) = array.as_ref() else {
        return None;
    };
    let Type::Integer(bits @ (8 | 16 | 32 | 64), signed) = **element else {
        return None;
    };
    let (operation, result) = match function.name.split(".$mono.").next()? {
        "sum" => ("sum", Type::Integer(bits, signed)),
        "min_index" => ("min", Type::I64),
        "max_index" => ("max", Type::I64),
        "min" => ("min", Type::Integer(bits, signed)),
        "max" => ("max", Type::Integer(bits, signed)),
        _ => return None,
    };
    if function.signature.result != result {
        return None;
    }
    let unsigned = if operation != "sum" && !signed {
        "u"
    } else {
        ""
    };
    let symbol = format!("tsuzuri_cpu_{operation}_i{bits}{unsigned}");
    CPU_KERNELS
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(name, _)| *name)
}

/// `heap`, the text of `heap-native.ll`, over the tracked allocator of the trap runtime.
fn heap_native_tracked(heap: &str) -> String {
    heap.replace("@malloc", "@tsuzuri_tracked_malloc")
        .replace("@realloc", "@tsuzuri_tracked_realloc")
        .replace("@free", "@tsuzuri_tracked_free")
}

/// GA28: the heap runtime `heap` of a Mach-O target, whose `@tz.realloc` moves a block of 1 MiB or more by allocating
/// the new block with `allocate`, copying, and freeing the old one with `free`, instead of calling the C library's
/// `realloc`. The C library of macOS keeps the pages of a large block that `realloc` grew in place to about twice its
/// size after `free` and never reuses them, so a `Vec` that doubles past a few MiB kept every block it outgrew. A
/// failed allocation traps in `@tz.realloc`, as a failed `realloc` does. The caller declares `@llvm.memcpy.p0.p0.i64`.
fn moving_large_blocks(heap: &str, allocate: &str, free: &str) -> String {
    heap.replacen(
        "resize:\n",
        &format!(
            "resize:\n\
             \x20 %large = icmp uge i64 %old_size, 1048576\n\
             \x20 %held = icmp ne ptr %old, null\n\
             \x20 %moves = and i1 %large, %held\n\
             \x20 br i1 %moves, label %move, label %grow\n\
             move:\n\
             \x20 %fresh = call ptr {allocate}(i64 %new_size)\n\
             \x20 %lost = icmp eq ptr %fresh, null\n\
             \x20 br i1 %lost, label %fail, label %copy\n\
             copy:\n\
             \x20 %shrinks = icmp ult i64 %new_size, %old_size\n\
             \x20 %bytes = select i1 %shrinks, i64 %new_size, i64 %old_size\n\
             \x20 call void @llvm.memcpy.p0.p0.i64(ptr %fresh, ptr %old, i64 %bytes, i1 false)\n\
             \x20 call void {free}(ptr %old)\n\
             \x20 ret ptr %fresh\n\
             grow:\n"
        ),
        1,
    )
}

/// A heap runtime renamed to the base under `heap-counting.ll` (F13 Phase 2). The trap
/// sites of the renamed functions stay allocation failures (`traps::runtime_kind`), as those of the
/// `.unlocked` functions that the threads wrappers call.
fn counted_base(heap: &str) -> String {
    heap.replace("@tz.alloc(", "@tz.alloc.base(")
        .replace("@tz.free(", "@tz.free.base(")
        .replace("@tz.realloc(", "@tz.realloc.base(")
}

/// PM11: for `-O1`..`-O3` `--allocator small` builds, rewrites `@tz.alloc(` calls in non-closure
/// functions to the inlineable free-list fast path `@tz.alloc.fast(`. Closure adapters (`@tz.env.*`,
/// `@tz.apply.*`), allocator helpers, and host ABI wrappers stay on `@tz.alloc(` so LLVM's
/// `allockind("alloc,uninitialized")` dead-allocation elimination keeps removing unused temporary
/// closure environments.
fn inline_small_alloc_fast_paths(ir: &mut String) {
    let mut out = String::with_capacity(ir.len() + 256);
    let mut eligible = false;
    let mut changed = false;
    for line in ir.split_inclusive('\n') {
        if line.starts_with("define ") {
            eligible = !line.contains("@tz.alloc(")
                && !line.contains("@tz.alloc.try(")
                && !line.contains("@tz.alloc.fast(")
                && !line.contains("@tz.alloc.fast.try(")
                && !line.contains("@tz.alloc.slow(")
                && !line.contains("@tz.alloc.slow.try(")
                && !line.contains("@tz.calloc(")
                && !line.contains("@tz.env.")
                && !line.contains("@tz.apply.")
                && !line.contains("@tsuzuri_alloc(")
                && !line.contains("@tz.abi.alloc(");
            out.push_str(line);
        } else if eligible
            && line.contains(" ptr @tz.alloc(")
            && !line.contains("call ptr @tz.alloc(i64 ptrtoint ")
        {
            changed = true;
            out.push_str(&line.replace(" ptr @tz.alloc(", " ptr @tz.alloc.fast("));
        } else if eligible
            && line.contains(" ptr @tz.alloc.try(")
            && !line.contains("call ptr @tz.alloc.try(i64 ptrtoint ")
        {
            changed = true;
            out.push_str(&line.replace(" ptr @tz.alloc.try(", " ptr @tz.alloc.fast.try("));
        } else {
            out.push_str(line);
        }
    }
    if changed {
        *ir = out;
    }
}

/// GD14: clones the active heap's `@tz.alloc` (and any heap-runtime callees that transitively trap,
/// plus `@tz.alloc.fast` when inlining small allocations) into `.try` variants returning `null`
/// instead of trapping, so `Vec.__try_cap` never overtakes traps from the producer loop.
fn clone_try_alloc(sources: &str, allocator: Allocator, include_fast: bool) -> String {
    let mut defs: BTreeMap<String, String> = BTreeMap::new();
    let mut current_name: Option<String> = None;
    let mut current_body = String::new();
    for line in sources.split_inclusive('\n') {
        if let Some(name) = &current_name {
            current_body.push_str(line);
            if line == "}\n" || line == "}" {
                defs.insert(name.clone(), std::mem::take(&mut current_body));
                current_name = None;
            }
        } else if line.starts_with("define ")
            && let Some(at) = line.find('@')
            && let Some(paren) = line[at..].find('(')
        {
            current_name = Some(line[at + 1..at + paren].to_owned());
            current_body.push_str(line);
        }
    }
    let mut traps: BTreeSet<String> = defs
        .iter()
        .filter(|(_, body)| body.contains("call void @llvm.trap()"))
        .map(|(name, _)| name.clone())
        .collect();
    loop {
        let mut added = false;
        for (name, body) in &defs {
            if !traps.contains(name) && traps.iter().any(|t| body.contains(&format!("@{t}("))) {
                traps.insert(name.clone());
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    let mut needed: BTreeSet<String> = BTreeSet::new();
    let mut queue = std::collections::VecDeque::new();
    queue.push_back("tz.alloc".to_owned());
    if include_fast && defs.contains_key("tz.alloc.fast") {
        queue.push_back("tz.alloc.fast".to_owned());
    }
    while let Some(name) = queue.pop_front() {
        if !needed.contains(&name)
            && traps.contains(&name)
            && let Some(body) = defs.get(&name)
        {
            needed.insert(name.clone());
            for callee in defs.keys() {
                if traps.contains(callee)
                    && !needed.contains(callee)
                    && body.contains(&format!("@{callee}("))
                {
                    queue.push_back(callee.clone());
                }
            }
        }
    }
    let mut out = String::new();
    for name in &needed {
        let mut body = defs[name].clone();
        for target in &needed {
            body = body.replace(&format!("@{target}("), &format!("@{target}.try("));
        }
        body = body.replace(
            "  call void @llvm.trap()\n  unreachable\n",
            "  ret ptr null\n",
        );
        if allocator == Allocator::Counting && name == "tz.alloc" {
            let before = "  %base = call ptr @tz.alloc.base.try(i64 %total)\n  store i64 %size, ptr %base, align 16\n";
            let after = "  %base = call ptr @tz.alloc.base.try(i64 %total)\n  %missing = icmp eq ptr %base, null\n  br i1 %missing, label %fail, label %record\nrecord:\n  store i64 %size, ptr %base, align 16\n";
            debug_assert!(body.contains(before), "counting @tz.alloc layout changed");
            body = body.replace(before, after);
        }
        out.push('\n');
        out.push_str(&body);
    }
    out
}

/// On-demand `@tz.calloc(i64 %size)` runtime helper (PR13): uses libc `calloc(1, size)` on native
/// system/counting/large-small allocations so OS lazy zero pages avoid eager user-space zeroing,
/// and `@tz.alloc` + `@llvm.memset` for small slabs, `--allocator host`, `--trap-mode return`,
/// WebAssembly, or programs that declare their own `extern "calloc"`.
fn emit_calloc_runtime(
    output: &mut String,
    wasm: bool,
    memory64: bool,
    trap_return: bool,
    allocator: Allocator,
    has_extern_calloc: bool,
) {
    let width = if wasm && !memory64 { "i32" } else { "i64" };
    let mut needs_memset = false;
    let mut needs_libc_calloc = false;

    let emit_alloc_memset = |name: &str, alloc: &str, needs_memset: &mut bool| -> String {
        *needs_memset = true;
        let len_instr = if width == "i32" {
            "  %bytes = trunc i64 %size to i32\n"
        } else {
            ""
        };
        let len_arg = if width == "i32" { "%bytes" } else { "%size" };
        format!(
            "\ndefine internal ptr @{name}(i64 %size) nounwind {{\n\
entry:\n\
  %pointer = call ptr @{alloc}(i64 %size)\n\
{len_instr}  call void @llvm.memset.p0.{width}(ptr %pointer, i8 0, {width} {len_arg}, i1 false)\n\
  ret ptr %pointer\n\
}}\n"
        )
    };

    let emit_libc_calloc = |name: &str, needs_libc_calloc: &mut bool| -> String {
        *needs_libc_calloc = true;
        format!(
            "\ndefine internal ptr @{name}(i64 %size) nounwind {{\n\
entry:\n\
  %pointer = call ptr @calloc(i64 1, i64 %size)\n\
  %failed = icmp eq ptr %pointer, null\n\
  br i1 %failed, label %fail, label %ok\n\
fail:\n\
  call void @llvm.trap()\n\
  unreachable\n\
ok:\n\
  ret ptr %pointer\n\
}}\n"
        )
    };

    let mut body = String::new();
    match allocator {
        Allocator::System => {
            if !wasm && !trap_return && !has_extern_calloc {
                body.push_str(&emit_libc_calloc("tz.calloc", &mut needs_libc_calloc));
            } else {
                body.push_str(&emit_alloc_memset(
                    "tz.calloc",
                    "tz.alloc",
                    &mut needs_memset,
                ));
            }
        }
        Allocator::Host => {
            body.push_str(&emit_alloc_memset(
                "tz.calloc",
                "tz.alloc",
                &mut needs_memset,
            ));
        }
        Allocator::Small => {
            if !has_extern_calloc {
                needs_memset = true;
                needs_libc_calloc = true;
                body.push_str(
                    "\ndefine internal noalias ptr @tz.calloc(i64 %size) nounwind {\n\
entry:\n\
  %small = icmp ule i64 %size, 512\n\
  br i1 %small, label %slab, label %large\n\
slab:\n\
  %p = call ptr @tz.alloc(i64 %size)\n\
  call void @llvm.memset.p0.i64(ptr %p, i8 0, i64 %size, i1 false)\n\
  ret ptr %p\n\
large:\n\
  %q = call ptr @calloc(i64 1, i64 %size)\n\
  %failed = icmp eq ptr %q, null\n\
  br i1 %failed, label %fail, label %ok\n\
fail:\n\
  call void @llvm.trap()\n\
  unreachable\n\
ok:\n\
  ret ptr %q\n\
}\n",
                );
            } else {
                body.push_str(&emit_alloc_memset(
                    "tz.calloc",
                    "tz.alloc",
                    &mut needs_memset,
                ));
            }
        }
        Allocator::Counting => {
            if !wasm && !trap_return && !has_extern_calloc {
                body.push_str(&emit_libc_calloc("tz.calloc.base", &mut needs_libc_calloc));
            } else {
                body.push_str(&emit_alloc_memset(
                    "tz.calloc.base",
                    "tz.alloc.base",
                    &mut needs_memset,
                ));
            }
            body.push_str(
                "\ndefine internal ptr @tz.calloc(i64 %size) nounwind {\n\
entry:\n\
  %large = icmp ugt i64 %size, 9223372036854775791\n\
  br i1 %large, label %fail, label %request\n\
request:\n\
  %total = add i64 %size, 16\n\
  %base = call ptr @tz.calloc.base(i64 %total)\n\
  store i64 %size, ptr %base, align 16\n\
  call void @tz.heap.change(i64 0, i64 %size, i64 %size)\n\
  %pointer = getelementptr inbounds i8, ptr %base, i64 16\n\
  ret ptr %pointer\n\
fail:\n\
  call void @llvm.trap()\n\
  unreachable\n\
}\n",
            );
        }
    }

    if needs_libc_calloc && !output.contains("declare ptr @calloc(") {
        output.push_str("\ndeclare ptr @calloc(i64, i64)\n");
    }
    if needs_memset && !output.contains(&format!("declare void @llvm.memset.p0.{width}(")) {
        let _ = writeln!(
            output,
            "\ndeclare void @llvm.memset.p0.{width}(ptr writeonly, i8, {width}, i1 immarg)"
        );
    }
    output.push_str(&body);
}

/// `heap-host.ll` for a WASM module, which imports the three functions from `tsuzuri_heap`.
fn heap_host_wasm() -> String {
    let mut heap = include_str!("runtime/heap-host.ll").to_owned();
    for (declaration, name) in [
        ("declare ptr @tsuzuri_host_alloc(i64, i64)", "alloc"),
        ("declare void @tsuzuri_host_free(ptr, i64, i64)", "free"),
        (
            "declare ptr @tsuzuri_host_realloc(ptr, i64, i64, i64)",
            "realloc",
        ),
    ] {
        heap = heap.replace(
            declaration,
            &format!(
                "{declaration} \"wasm-import-module\"=\"tsuzuri_heap\" \"wasm-import-name\"=\"{name}\""
            ),
        );
    }
    heap
}

/// Emits a WASM build with shared-memory threads, 64-bit memory, stack checks, or tail calls. `numbering` chooses how the
/// trap sites are numbered from the number of bytes of the program's IR before the instrumentation (`--trap-info`; a
/// module of tail calls is cut into codegen units like any other wasm32 module, PB07 Phase 2).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_wasm_build(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    debug: Option<bool>,
    trap_info: bool,
    threads: bool,
    memory64: bool,
    stack_checks: bool,
    tail_call: bool,
    executable_roots: bool,
    partition_numeric_runtime: bool,
    simplify: bool,
    numbering: &dyn Fn(usize) -> TrapNumbering,
    notes: WasmNotes,
) -> Result<Tracked, Diagnostic> {
    let (ir, marks, symbols) = emit_program_tracked(
        module,
        options.entry,
        true,
        None,
        options.debug_output,
        Instrumentation {
            traps: trap_info,
            debug: debug.map(|optimized| (sources, optimized)),
            cpu_dispatch: false,
            checksum_cpu_dispatch: false,
            runtime_objects: options.runtime_objects,
            partition_numeric_runtime,
            wasm_simd128: options.wasm_simd128,
            wasm_tail_call: tail_call,
            wasm_threads: threads,
            memory64,
            trap_return: false,
            allocator: options.allocator,
            f16: F16Path::Soft,
            multiversion: false,
            coverage: None,
            seed: None,
            range_flags: None,
            drop_plan: None,
            tag_facts: None,
            executable_roots,
            normalize_names: executable_roots,
            suppress_closure_inlining: false,
            inline_small_allocator: false,
            simplify,
            specialization_limits: None,
            notes,
        },
    )?;
    // Before trap instrumentation, so an overflow reports the site of the checked function. TZ09:
    // the tzroutines of a wasm32 module that spawns (JSPI) each check against their own stack, as
    // the workers of `--wasm-feature threads` do, whose bounds the stack switch changes.
    let ir = if stack_checks {
        let bounds = if spawns(module) {
            StackBounds::Switched
        } else if threads {
            StackBounds::Workers
        } else {
            StackBounds::Main
        };
        with_stack_checks(ir, bounds)
    } else {
        ir
    };
    let ir = if threads {
        waits::with_chunk_waits(ir)
    } else {
        ir
    };
    if let Some(marks) = marks {
        let numbering = numbering(ir.len() - notes.len());
        let output =
            traps::instrument_numbered(ir, module, marks, sources, true, false, numbering)?;
        Ok((output, None))
    } else {
        Ok((
            EmitOutput {
                ir,
                trap_sites: Vec::new(),
                stable_sites: false,
            },
            // The stack checks name the bounds of the stack.
            symbols.filter(|_| !stack_checks),
        ))
    }
}

pub fn emit_test_runner(
    module: &CheckedModule,
    selected: &[usize],
    wasm: bool,
) -> Result<String, Diagnostic> {
    emit_test_runner_for(module, selected, wasm, false, None)
}

/// The test runner of the `selected` tests. `debug` holds the source map and whether the code
/// is optimized when the runner carries debug information for a debugger (G16 Phase 2).
pub(crate) fn emit_test_runner_for(
    module: &CheckedModule,
    selected: &[usize],
    wasm: bool,
    memory64: bool,
    debug: Option<(&[TrapSource<'_>], bool)>,
) -> Result<String, Diagnostic> {
    emit_test_runner_with(
        module,
        selected,
        TestRunnerOptions {
            wasm,
            memory64,
            debug,
            ..TestRunnerOptions::default()
        },
    )
}

/// The native test runner of `emit_test_runner`, counting the regions of `plan` in
/// `@tsuzuri_coverage_counters` (`tsuzuri test --coverage`, G18 Phase 2).
pub fn emit_test_runner_covered(
    module: &CheckedModule,
    selected: &[usize],
    plan: &crate::coverage::CoveragePlan,
) -> Result<String, Diagnostic> {
    emit_test_runner_with(
        module,
        selected,
        TestRunnerOptions {
            coverage: Some(plan),
            ..TestRunnerOptions::default()
        },
    )
}

/// The seed of property tests (`Gen.for_all`) without `tsuzuri test --seed` (G18 Phase 3).
pub const DEFAULT_PROPERTY_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

/// How `emit_test_runner_with` builds a test runner.
#[derive(Clone, Copy, Debug, Default)]
pub struct TestRunnerOptions<'a> {
    pub wasm: bool,
    pub memory64: bool,
    /// Count coverage regions (native only).
    pub coverage: Option<&'a crate::coverage::CoveragePlan>,
    /// The property-test seed instead of `DEFAULT_PROPERTY_SEED`.
    pub seed: Option<u64>,
    /// WASM only: `Debug.print` writes through the `tsuzuri_debug.write` import, which the Node
    /// test runner provides.
    pub debug_output: bool,
    /// The source map and whether the code is optimized when the runner carries debug
    /// information for a debugger (G16 Phase 2).
    pub debug: Option<(&'a [TrapSource<'a>], bool)>,
    /// How a native runner computes f16 values (D10).
    pub f16: F16Path,
    /// A21: report the location of a trap, as `--trap-info` does (native only).
    pub trap_sources: Option<&'a [TrapSource<'a>]>,
    /// Link the counting heap even when no selected test reads its counters.
    pub allocator: Allocator,
    /// PR70/PR71: run typed-AST simplification and single-law stream fusion (`-O1`..`-O3`).
    pub simplify: bool,
}

pub fn emit_test_runner_with(
    module: &CheckedModule,
    selected: &[usize],
    options: TestRunnerOptions<'_>,
) -> Result<String, Diagnostic> {
    if selected.iter().any(|index| *index >= module.tests.len()) {
        return Err(Diagnostic::of(
            DiagnosticKind::IndexOutOfRange,
            "invalid test index",
            Span::default(),
        ));
    }
    let traps = options.trap_sources.filter(|_| !options.wasm);
    // B10: a runner of a program with `Domain.run` runs on the tracked heap, and its traps return to the
    // innermost domain; without a source map a site's text is its reason.
    let domain = !crate::check::domain_calls(module).is_empty();
    if domain && options.wasm {
        return Err(domain_unsupported(
            module,
            "WebAssembly cannot return from a trap into the module",
        ));
    }
    if domain && options.allocator != Allocator::System {
        return Err(domain_unsupported(
            module,
            "the allocator is not the system allocator",
        ));
    }
    let (ir, marks) = emit_program(
        module,
        Entry::TestRunner,
        options.wasm,
        Some(selected),
        options.debug_output && options.wasm,
        Instrumentation {
            memory64: options.memory64,
            debug: options.debug,
            coverage: options.coverage.filter(|_| !options.wasm),
            seed: options.seed,
            f16: options.f16,
            allocator: options.allocator,
            traps: traps.is_some() || domain,
            trap_return: domain,
            simplify: options.simplify,
            normalize_names: true,
            ..Instrumentation::default()
        },
    )?;
    let sources = traps
        .or_else(|| options.debug.map(|(sources, _)| sources))
        .unwrap_or_default();
    let ir = match marks {
        Some(marks) => {
            traps::instrument_with(
                ir,
                module,
                marks,
                sources,
                traps::InstrumentOptions {
                    wasm: false,
                    raise: domain,
                    backtrace: false,
                },
                TrapNumbering::Dense,
            )?
            .ir
        }
        None => ir,
    };
    if domain {
        domain_without_callbacks(module, &ir)?;
    }
    Ok(ir)
}

/// The native runner of the selected benches for `tsuzuri bench` (G18). `@tsuzuri_bench_sample`
/// calls bench `index` with an iteration count and returns its nanoseconds, or -1 for a bad index.
pub fn emit_bench_runner(module: &CheckedModule, selected: &[usize]) -> Result<String, Diagnostic> {
    emit_bench_runner_with(module, selected, F16Path::Soft)
}

/// `emit_bench_runner` with the f16 lowering of the machine that runs the benches (D10).
pub fn emit_bench_runner_with(
    module: &CheckedModule,
    selected: &[usize],
    f16: F16Path,
) -> Result<String, Diagnostic> {
    emit_bench_runner_in(module, selected, f16, Allocator::System)
}

/// A separate counting runner: allocation instrumentation never disturbs benchmark timings.
pub fn emit_bench_allocation_runner(
    module: &CheckedModule,
    selected: &[usize],
    f16: F16Path,
) -> Result<String, Diagnostic> {
    emit_bench_runner_in(module, selected, f16, Allocator::Counting)
}

fn emit_bench_runner_in(
    module: &CheckedModule,
    selected: &[usize],
    f16: F16Path,
    allocator: Allocator,
) -> Result<String, Diagnostic> {
    if selected.iter().any(|index| *index >= module.benches.len()) {
        return Err(Diagnostic::of(
            DiagnosticKind::IndexOutOfRange,
            "invalid bench index",
            Span::default(),
        ));
    }
    // B10: as a test runner, a bench runner of a program with `Domain.run` keeps the domains' runtime.
    let domain = !crate::check::domain_calls(module).is_empty();
    if domain && allocator != Allocator::System {
        return Err(domain_unsupported(
            module,
            "the allocator is not the system allocator",
        ));
    }
    let (ir, marks) = emit_program(
        module,
        Entry::BenchRunner,
        false,
        Some(selected),
        false,
        Instrumentation {
            f16,
            allocator,
            traps: domain,
            trap_return: domain,
            ..Instrumentation::default()
        },
    )?;
    match marks {
        Some(marks) => {
            let ir = traps::instrument_with(
                ir,
                module,
                marks,
                &[],
                traps::InstrumentOptions {
                    wasm: false,
                    raise: true,
                    backtrace: false,
                },
                TrapNumbering::Dense,
            )?
            .ir;
            domain_without_callbacks(module, &ir)?;
            Ok(ir)
        }
        None => Ok(ir),
    }
}

/// B10: a program with failure domains has the trap path of `--trap-mode return`, which cannot run under a callback
/// that the host calls: a trap would jump across the host's frames, and the trap context that the instrumentation
/// adds to the callbacks' wrappers is not in their C ABI. The driver rejects extern callbacks for `--trap-mode return`
/// the same way.
fn domain_without_callbacks(module: &CheckedModule, ir: &str) -> Result<(), Diagnostic> {
    if ir.contains("@tz.callback.") || ir.contains("@tz.objc.register_classes") {
        return Err(Diagnostic::of(
            DiagnosticKind::OptionConflict,
            "Domain.run cannot be combined with extern callbacks or FnPtr values: a trap would unwind through the host's frames",
            crate::check::domain_calls(module)
                .first()
                .copied()
                .unwrap_or_default(),
        ));
    }
    Ok(())
}

/// B10: the `E1038` of a build that cannot hold a failure domain, at the first call of `Domain.run`.
pub(crate) fn domain_unsupported(module: &CheckedModule, why: &str) -> Diagnostic {
    Diagnostic::of(
        DiagnosticKind::DomainTargetUnsupported,
        format!("'Domain.run' needs a native build with the system allocator: {why}"),
        crate::check::domain_calls(module)
            .first()
            .copied()
            .unwrap_or_default(),
    )
}

#[derive(Clone, Copy, Default)]
struct Instrumentation<'a> {
    runtime_objects: bool,
    /// PB48 Phase 2: embed only the dependency-closed numeric runtime family slice (D5).
    partition_numeric_runtime: bool,
    wasm_simd128: bool,
    /// The `--wasm-feature tail-call` of a WebAssembly build: guaranteed tail calls are `musttail` there too (PM09).
    wasm_tail_call: bool,
    traps: bool,
    debug: Option<(&'a [TrapSource<'a>], bool)>,
    cpu_dispatch: bool,
    checksum_cpu_dispatch: bool,
    wasm_threads: bool,
    memory64: bool,
    /// Native `--trap-mode return`: a tracked heap, so a trap can free everything a call allocated.
    trap_return: bool,
    allocator: Allocator,
    f16: F16Path,
    /// A native build that compiles `@cpu` functions for further CPU levels (F08 Phase 3).
    multiversion: bool,
    /// The regions that `tsuzuri test --coverage` counts (G18 Phase 2).
    coverage: Option<&'a crate::coverage::CoveragePlan>,
    /// The property-test seed of `tsuzuri test --seed` (G18 Phase 3).
    seed: Option<u64>,
    /// The overflow flags of range proofs (PR02); `None` takes `TSUZURI_RANGE_FLAGS` or the default.
    range_flags: Option<RangeFlags>,
    /// The drop plan mode (PR62); `None` takes `TSUZURI_DROP_PLAN` or the default.
    drop_plan: Option<DropPlanMode>,
    /// The union tag range fact mode (PR67); `None` takes `TSUZURI_TAG_FACTS` or the default.
    tag_facts: Option<TagFacts>,
    /// A native executable emits only what its entry and exports reach (PB03 D1).
    executable_roots: bool,
    /// Normalize generated serial function names and `@tz.static.N` in reachability visit order
    /// (PB28 Phase 1). Set for pruned CLI/driver builds; library `llvm::emit` entry points keep
    /// `CheckedFunction::qualified_name` verbatim so callers can match IR against `CheckedModule`.
    normalize_names: bool,
    /// Omit closure/lambda `alwaysinline` directly during emission (`-O0` / `-Os` / `-Oz`, PB10).
    suppress_closure_inlining: bool,
    /// PM11: route non-closure `--allocator small` allocations through the inlineable free-list
    /// fast path `@tz.alloc.fast` at `-O1`..`-O3` (off at `-O0`/`-Os`/`-Oz` and library `emit`).
    inline_small_allocator: bool,
    /// PR70: run generic typed-AST simplification after `ce_inline` and `io_direct`.
    simplify: bool,
    /// Overrides the default callback specialization limits (unit tests).
    specialization_limits: Option<Limits>,
    /// The notes of a WebAssembly build that open the text (PB22).
    notes: WasmNotes,
}

/// What the driver's build asks of the text beyond `EmitOptions`, so that it comes out as the driver hands it on and
/// no pass copies the text of the whole program afterwards (PB22). The library entry points (`emit`,
/// `emit_with_options`, ...) take the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Finish {
    /// No `alwaysinline` on the adapters of closures and the workers of lambdas (native `-O0`, `-Os` and `-Oz`, PM02),
    /// which `without_closure_inlining` used to take off afterwards.
    pub(crate) suppress_closure_inlining: bool,
    /// The notes `; wasm-feature: ...` on the first lines.
    pub(crate) notes: WasmNotes,
    /// PB48 Phase 2: embed only the dependency-closed numeric runtime family slice when standalone
    /// without external link inputs (D5).
    pub(crate) partition_numeric_runtime: bool,
    /// PR70: run generic typed-AST simplification (`-O1`..`-O3`, disabled for `-g`/`--coverage`/`--overflow-report`).
    pub(crate) simplify: bool,
}

/// The comment lines on top of the IR of a WebAssembly build that tell whoever compiles it by hand which flags its
/// instructions need.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WasmNotes {
    /// `--wasm-feature simd128`.
    pub(crate) simd128: bool,
    /// `--wasm-feature tail-call`.
    pub(crate) tail_call: bool,
}

impl WasmNotes {
    const SIMD128: &str = "; wasm-feature: simd128; compile this IR with -msimd128\n";
    const TAIL_CALL: &str = "; wasm-feature: tail-call; compile this IR with -mtail-call\n";

    /// Writes the lines, the one of simd128 first.
    fn write(self, output: &mut String) {
        if self.simd128 {
            output.push_str(Self::SIMD128);
        }
        if self.tail_call {
            output.push_str(Self::TAIL_CALL);
        }
    }

    /// The bytes of the lines.
    fn len(self) -> usize {
        usize::from(self.simd128) * Self::SIMD128.len()
            + usize::from(self.tail_call) * Self::TAIL_CALL.len()
    }
}

#[derive(Clone, Copy, Default)]
struct ConcurrencyTraits {
    spawns: bool,
    parallel: bool,
    waits: bool,
    tzroutine: bool,
}

impl ConcurrencyTraits {
    fn of(module: &CheckedModule) -> Self {
        let reachable = reachable_functions(module, None, true);
        let mut traits = Self::default();
        for (id, function) in module.functions.iter().enumerate() {
            if function.origin.module != ModuleOrigin::User && !reachable.contains(&id) {
                continue;
            }
            if traits.spawns && traits.parallel && traits.waits && traits.tzroutine {
                break;
            }
            let mut stack = vec![&function.body];
            while let Some(expr) = stack.pop() {
                match &expr.kind {
                    TypedExprKind::RoutineGo(_) => {
                        traits.spawns = true;
                        traits.waits = true;
                        traits.tzroutine = true;
                    }
                    TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                        if instance.builtin.spawns() {
                            traits.spawns = true;
                            traits.waits = true;
                            traits.tzroutine = true;
                        } else if instance.builtin.is_channel() {
                            traits.waits = true;
                            traits.tzroutine = true;
                        } else if (instance.builtin.is_timer()
                            && instance.builtin.length_nanoseconds().is_none())
                            || instance.builtin.is_wait()
                        {
                            traits.tzroutine = true;
                        }
                    }
                    TypedExprKind::Parallel(operation, _) => {
                        if operation.spawns() {
                            traits.spawns = true;
                            traits.waits = true;
                            traits.tzroutine = true;
                        } else if !operation.is_scope() {
                            traits.parallel = true;
                        }
                    }
                    TypedExprKind::SelectWait(_) => {
                        traits.waits = true;
                        traits.tzroutine = true;
                    }
                    _ => {}
                }
                stack.extend(expr.children());
            }
        }
        traits
    }
}

/// The output of a driver's emission with the names of its text when they are known (PB22): `None` after a pass that
/// added names, such as the trap instrumentation, whose text the driver reads for them instead.
pub(crate) type Tracked = (EmitOutput, Option<crate::runtime_cache::RuntimeSymbols>);

/// The text of a program, the trap sites that its instrumentation marked, and the names of the text when they are
/// known (PB22).
type Emitted = (
    String,
    Option<traps::Marks>,
    Option<crate::runtime_cache::RuntimeSymbols>,
);

fn emit_program(
    module: &CheckedModule,
    entry: Entry,
    wasm: bool,
    tests: Option<&[usize]>,
    debug_output: bool,
    instrumentation: Instrumentation<'_>,
) -> Result<(String, Option<traps::Marks>), Diagnostic> {
    emit_program_tracked(module, entry, wasm, tests, debug_output, instrumentation)
        .map(|(ir, marks, _)| (ir, marks))
}

/// [`emit_program`] with the names of the text, unless a pass over the whole text added some (the probes of a
/// program that spawns, the waits of blocking externs).
fn emit_program_tracked(
    module: &CheckedModule,
    entry: Entry,
    wasm: bool,
    tests: Option<&[usize]>,
    debug_output: bool,
    instrumentation: Instrumentation<'_>,
) -> Result<Emitted, Diagnostic> {
    emit_program_tracked_with_reachability(
        module,
        entry,
        wasm,
        tests,
        debug_output,
        instrumentation,
    )
    .map(|(ir, marks, symbols, _)| (ir, marks, symbols))
}

type EmittedWithReachability = (
    String,
    Option<traps::Marks>,
    Option<crate::runtime_cache::RuntimeSymbols>,
    BTreeMap<String, u8>,
);

/// `module` with the standard builders lowered before code generation, after the type, ownership and
/// effect checks: the continuations of resolved `std::Maybe` / `std::Result` CEs are inlined into
/// `match` control flow (PM29), and an `IO` value that is made and run at once is run without being
/// made (PR66). A coverage build keeps those calls, because it counts the body of the function that
/// makes the value.
fn lower_std_builders<'a>(
    module: &'a CheckedModule,
    instrumentation: Instrumentation<'_>,
    wasm: bool,
) -> (std::borrow::Cow<'a, CheckedModule>, Option<Vec<usize>>) {
    let module = ce_inline::inline_std_sync_ces(module);
    if instrumentation.coverage.is_some() {
        return (module, None);
    }
    let module = io_direct::run_direct_io(module);
    let mut current = module;
    if instrumentation.simplify
        && instrumentation.debug.is_none()
        && crate::overflow::active().is_none()
    {
        // Compute mutual-recursion groups before simplification removes calls or rewrites callees (GB34).
        let mut tail_groups = escape::tail_groups(&current);
        let opts = simplify::Options {
            traps: instrumentation.traps,
            wasm,
            wasm_limited_heap: wasm && instrumentation.allocator != Allocator::Host,
            memory64: instrumentation.memory64,
        };
        for _ in 0..12 {
            let simplified = match current {
                std::borrow::Cow::Borrowed(m) => simplify::run(m, opts, &tail_groups),
                std::borrow::Cow::Owned(m) => match simplify::run(&m, opts, &tail_groups) {
                    std::borrow::Cow::Borrowed(_) => std::borrow::Cow::Owned(m),
                    std::borrow::Cow::Owned(s) => std::borrow::Cow::Owned(s),
                },
            };
            tail_groups.extend(tail_groups.len()..simplified.functions.len());
            let (next, fused) = match simplified {
                std::borrow::Cow::Borrowed(m) => {
                    let out = fusion_law::run(m, opts);
                    let changed = matches!(out, std::borrow::Cow::Owned(_));
                    (out, changed)
                }
                std::borrow::Cow::Owned(m) => match fusion_law::run(&m, opts) {
                    std::borrow::Cow::Borrowed(_) => (std::borrow::Cow::Owned(m), false),
                    std::borrow::Cow::Owned(f) => (std::borrow::Cow::Owned(f), true),
                },
            };
            current = next;
            if !fused {
                break;
            }
        }
        current = fusion_law::recover_allocations(current);
        return (current, Some(tail_groups));
    }
    (current, None)
}

pub fn specialization_report(module: &CheckedModule) -> Result<SpecializationStats, Diagnostic> {
    let saved = LAST_SPECIALIZATION_REFUSALS.get();
    let entry = if module.entry.is_some() {
        Entry::Console
    } else {
        Entry::Library
    };
    let executable = entry == Entry::Console;
    let simplify = SimplifyMode::from_environment()? == SimplifyMode::On;
    let result = emit_program_tracked_with_reachability_stats(
        module,
        entry,
        false,
        None,
        false,
        Instrumentation {
            executable_roots: executable,
            normalize_names: executable,
            simplify,
            ..Instrumentation::default()
        },
    )
    .map(|(_, stats)| stats);
    LAST_SPECIALIZATION_REFUSALS.set(saved);
    result
}

fn emit_program_tracked_with_reachability(
    module: &CheckedModule,
    entry: Entry,
    wasm: bool,
    tests: Option<&[usize]>,
    debug_output: bool,
    instrumentation: Instrumentation<'_>,
) -> Result<EmittedWithReachability, Diagnostic> {
    emit_program_tracked_with_reachability_stats(
        module,
        entry,
        wasm,
        tests,
        debug_output,
        instrumentation,
    )
    .map(|(emitted, _)| emitted)
}

fn emit_program_tracked_with_reachability_stats(
    module: &CheckedModule,
    entry: Entry,
    wasm: bool,
    tests: Option<&[usize]>,
    debug_output: bool,
    instrumentation: Instrumentation<'_>,
) -> Result<(EmittedWithReachability, SpecializationStats), Diagnostic> {
    let (inlined_module, tail_groups) = lower_std_builders(module, instrumentation, wasm);
    let module = inlined_module.as_ref();
    // Layouts that depend on the target (the null-pointer niche) read it while the program is
    // emitted, in both passes.
    let _target = layout::target_scope_for(wasm, instrumentation.memory64);
    let concurrency = ConcurrencyTraits::of(module);
    let mut stats = SpecializationStats::default();
    let first = emit_program_in(
        module,
        entry,
        wasm,
        tests,
        debug_output,
        instrumentation,
        concurrency,
        Drain::InRequestOrder,
        tail_groups.as_deref(),
        &mut stats,
    )?;
    let (output, marks, symbols, function_names, plan) = if !stats.exhausted {
        first
    } else {
        // The worker budget ran out. Request order spreads it over every chain and cuts each of them
        // part-way. This pass emits each function right before the functions it names and the workers
        // of each function right after it, so the chains of as many functions as the budget allows are
        // complete and the others keep the generic path.
        stats = SpecializationStats::default();
        emit_program_in(
            module,
            entry,
            wasm,
            tests,
            debug_output,
            instrumentation,
            concurrency,
            Drain::DepthFirst,
            tail_groups.as_deref(),
            &mut stats,
        )?
    };
    LAST_SPECIALIZATION_REFUSALS.set(stats.refusals.len());
    // The passes over the whole text run once, on the program that is kept: the text of a large
    // program has hundreds of thousands of lines, and the first pass of an exhausted budget is
    // thrown away.
    // TZ11, TZ12: a native Parallel.* starts helper tzroutines without a spawn of its own: their
    // frames need the probes, as in a program that spawns.
    // PR36: scope boundaries, stack probes, and preemption checks are localized via conservative
    // callgraph reachability (`plan`).
    let spawn = concurrency.spawns;
    let spawning = spawn || (!wasm && concurrency.parallel);
    let all_exports = tzroutine_exports(module);
    let output = if spawning && !plan.scope_boundaries.is_empty() {
        with_tzroutine_scopes(output, &plan.scope_boundaries)
    } else {
        output
    };
    // Windows probes a frame larger than a page with `__chkstk` already, and there LLVM reads the
    // value of `probe-stack` as the name of the function to call instead.
    let probe_targets = if spawning {
        plan.probe_ir_targets(&output, &function_names, &all_exports)
    } else {
        BTreeSet::new()
    };
    let output = if spawning {
        with_stack_probes_for(
            output,
            wasm || !crate::target::current_platform().windows(),
            Some((&probe_targets, &all_exports)),
        )
    } else {
        output
    };
    // TZ08: on WebAssembly the tzroutines of JSPI share one thread, and a call holds no P there.
    let blocking = blocking_externs(module, wasm);
    let output = if blocking {
        with_blocking_externs(output, &extern_symbols(module), &all_exports)
    } else {
        output
    };
    // TZ10: the tzroutines that a native program spawns check sysmon's requests to yield. A program
    // whose only tzroutines are the helpers of `Parallel.*` needs no check, since nothing waits for
    // them: its other threads hold no P. But a helper that waits in its callback (a nested
    // `Parallel.*`) may go on on another thread, so there the runtime's functions that read thread
    // storage are `noinline` when the code that the helpers run may wait (TZ14); otherwise its IR
    // stays as it is. WebAssembly's JSPI tzroutines share one thread and are not preempted (TZ09).
    let preempt_targets = if !wasm && spawn {
        plan.preempt_ir_targets(&output, &function_names, &all_exports)
    } else {
        BTreeSet::new()
    };
    let output = if wasm {
        output
    } else if spawn {
        let (opaque, always_entry) = preempt::opaque_functions(module, &function_names);
        let output = preempt::with_preemption_checks_for(
            output,
            &opaque,
            &always_entry,
            Some(&preempt_targets),
        );
        tzroutine_stack::with_sized_spawns(output)
    } else if spawning {
        preempt::with_thread_storage_noinline(output)
    } else {
        output
    };
    let output = if !wasm && !instrumentation.suppress_closure_inlining {
        limit_worker_inlining(output)
    } else {
        output
    };
    let split_reachability = if spawning {
        plan.split_reachability_flags(
            &output,
            &preempt_targets,
            &probe_targets,
            &all_exports,
            !wasm && spawn,
        )
    } else {
        BTreeMap::new()
    };
    // The probes of a program that spawns and the waits of blocking externs call the runtime; the other passes here
    // change attributes, alignments and repeated declarations, not names.
    let symbols = symbols.filter(|_| !spawning && !blocking);
    Ok((
        (
            simd::with_vector_alignment(unique_declarations(output)),
            marks,
            symbols,
            split_reachability,
        ),
        stats,
    ))
}

/// Where a pass that adds a function attribute or a `section` to the header line `header` of a
/// `define` inserts it: before `personality`, which LLVM reads after both (M05: a boundary's
/// helper has one), else before the debug location, else before the body's brace.
pub(crate) fn header_insertion(header: &str) -> Option<usize> {
    header
        .find(" personality ")
        .or_else(|| header.find(" !dbg "))
        .or_else(|| header.rfind(" {"))
}

/// Makes every function of a program that spawns probe the pages of a frame larger than a page as
/// it allocates the frame (TZ02). With `probe` false (Windows, whose code probes with `__chkstk`
/// anyway) only the allocas move. A frame can be larger than the 128 KiB guard of a tzroutine's
/// stack (the slots of the locals are outside `MAX_FRAME_BYTES`); probed, it faults in the guard,
/// which `stack.c` reports, instead of jumping over it into another mapping.
#[cfg(test)]
pub(crate) fn with_stack_probes(ir: String, probe: bool) -> String {
    with_stack_probes_for(ir, probe, None)
}

/// PR36 / GA25: [`with_stack_probes`] scoped so source functions, export wrappers, and entry
/// boundaries outside `probed` do not receive `"probe-stack"`, while shared IR runtime helpers
/// stay probed. Constant entry-block allocas are still hoisted to the top of `entry:` for every
/// `define` regardless of whether it receives `"probe-stack"`, because inlining a probed helper
/// propagates `"probe-stack"` into its caller.
pub(crate) fn with_stack_probes_for(
    ir: String,
    probe: bool,
    scoped: Option<(&BTreeSet<String>, &BTreeSet<String>)>,
) -> String {
    const PROBE: &str = " \"probe-stack\"=\"inline-asm\"";
    let mut output = String::with_capacity(ir.len() + ir.len() / 16);
    let mut lines = ir.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let header = line.trim_end();
        let at = (header.starts_with("define ") && header.ends_with('{'))
            .then(|| header_insertion(header))
            .flatten();
        let Some(at) = at.filter(|_| !header.contains("\"probe-stack\"")) else {
            output.push_str(line);
            continue;
        };
        let skip_probe = if let Some((probed, all_exports)) = scoped
            && let Some(call) = traps::callable(header, true)
        {
            let sym = call.name;
            let bare = sym.strip_prefix('@').unwrap_or(sym);
            let bare = bare
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(bare);
            let is_scoped = preempt::emitted_from_source(sym)
                || all_exports.contains(bare)
                || matches!(
                    bare,
                    "main" | "tsuzuri_main" | "tsuzuri_test_run" | "tsuzuri_bench_sample"
                );
            is_scoped && !probed.contains(sym)
        } else {
            false
        };
        if probe && !skip_probe {
            output.push_str(&line[..at]);
            output.push_str(PROBE);
            output.push_str(&line[at..]);
        } else {
            output.push_str(line);
        }
        // The constant allocas of the entry block go to its top independently of whether this
        // function itself receives `"probe-stack"` (GA25). Even after PR36 scoping, shared IR
        // runtime helpers keep `"probe-stack"` and LLVM propagates it into any caller that inlines
        // them; an alloca left after an inlined call leaves the entry block and becomes a dynamic
        // alloca, whose size Apple clang 21.0.0's Darwin AArch64 lowering fails to round up to a
        // 16-byte multiple (triggering SIGBUS / EXC_ARM_SP_ALIGN).
        if let Some(label) = lines.next_if(|next| {
            let label = next.split(';').next().unwrap_or_default().trim_end();
            !label.starts_with([' ', '\t']) && label.ends_with(':')
        }) {
            output.push_str(label);
        }
        let (mut allocas, mut rest) = (String::new(), String::new());
        for next in lines.by_ref() {
            let body = next.trim_start();
            if body.split_once(" = ").is_some_and(|(_, value)| {
                value.starts_with("alloca ")
                    && !value.contains(", i32 %")
                    && !value.contains(", i64 %")
            }) {
                allocas.push_str(next);
                continue;
            }
            rest.push_str(next);
            if ["br ", "ret", "switch ", "unreachable", "indirectbr ", "}"]
                .iter()
                .any(|end| body.starts_with(end))
            {
                break;
            }
        }
        output.push_str(&allocas);
        output.push_str(&rest);
    }
    output
}

/// Makes each of `boundaries` that the IR defines wait for its tzroutines (TZ02): a scope opens at
/// the end of the `entry` block's label and every `ret` of the function leaves it first. A deadlock
/// in the wait traps in `tsuzuri_tz_boundary_leave`.
pub(crate) fn with_tzroutine_scopes(ir: String, boundaries: &BTreeSet<String>) -> String {
    let mut output = String::with_capacity(ir.len() + 256);
    let mut lines = ir.split_inclusive('\n');
    let mut wrapped = false;
    while let Some(line) = lines.next() {
        output.push_str(line);
        let header = line.trim_end();
        let boundary = header.starts_with("define ")
            && header.ends_with('{')
            && header.split_once('@').is_some_and(|(_, rest)| {
                rest.split_once('(')
                    .is_some_and(|(name, _)| boundaries.contains(name))
            });
        if !boundary {
            continue;
        }
        wrapped = true;
        let Some(label) = lines.next() else { break };
        output.push_str(label);
        output.push_str("  %tz.scope = call ptr @tsuzuri_tz_scope_enter()\n");
        for line in lines.by_ref() {
            let body = line.trim_start();
            if body.starts_with("ret ") || body.trim_end() == "ret void" {
                output.push_str("  call void @tsuzuri_tz_boundary_leave(ptr %tz.scope)\n");
            }
            output.push_str(line);
            if line.trim_end() == "}" {
                break;
            }
        }
    }
    if wrapped {
        output.push_str(
            "declare ptr @tsuzuri_tz_scope_enter()\ndeclare void @tsuzuri_tz_boundary_leave(ptr)\n",
        );
    }
    output
}

/// The call-site attribute of a message that the main thread sends (M09 D15):
/// `with_blocking_externs` does not make the call a blocking call.
pub(crate) const MAIN_THREAD_CALL: &str = " \"tz-main-thread\"";

/// Whether native extern calls must bracket with `tsuzuri_tz_blocking_enter`/`_exit` (TZ08, W16).
fn blocking_externs(module: &CheckedModule, wasm: bool) -> bool {
    !wasm && (spawns(module) || scheduler_parallel(module))
}

/// The C symbols of the extern functions of the program (TZ08).
fn extern_symbols(module: &CheckedModule) -> BTreeSet<String> {
    module
        .functions
        .iter()
        .filter_map(|function| match &function.body.kind {
            // M02 D12: a message send may block (a modal run loop), so `objc_msgSend` is wrapped
            // like the extern functions.
            TypedExprKind::HostCall(import, _)
                if !import.lowers_inline() || import.objc.is_some() =>
            {
                Some(import.native_symbol.clone())
            }
            _ => None,
        })
        .collect()
}

/// The callee of a direct `call` instruction, without its `@`.
fn direct_callee(body: &str) -> Option<&str> {
    let after = body.split_once("call ")?.1;
    let name = after.split_once('@')?.1;
    let end = name.find('(')?;
    Some(&name[..end])
}

/// The public wrappers of the exports (`tz_<name>`), which a host may also call from inside an extern
/// function that a tzroutine called.
pub(crate) fn tzroutine_exports(module: &CheckedModule) -> BTreeSet<String> {
    module
        .functions
        .iter()
        .filter(|function| function.exported)
        .map(|function| format!("tz_{}", function.name))
        .collect()
}

/// Makes every call of an extern function a blocking call in a native program that spawns (TZ08): it
/// is between `tsuzuri_tz_blocking_enter` and `_exit`, so that sysmon can give the P of a tzroutine
/// that waits in it to another M. A callback that the host calls inside such a call (the C wrapper
/// `tz.callback.*`), and an export that it calls there (`entries`), takes the P back for its body
/// (`tsuzuri_tz_callback_enter`) and goes back into the call before each `ret`
/// (`tsuzuri_tz_callback_exit`). On a thread that is not a scheduler worker in such a call, each of
/// them does nothing.
/// Whether `body` is a COM vtable slot indirect call (`call <ret> %tz.com.slot.<n>(...)`, W25).
fn indirect_com_slot_call(body: &str) -> bool {
    let Some((_, after)) = body.split_once("call ") else {
        return false;
    };
    let Some((_, rest)) = after.split_once(" %tz.com.slot.") else {
        return false;
    };
    rest.find('(')
        .is_some_and(|end| end > 0 && rest[..end].bytes().all(|b| b.is_ascii_digit()))
}

pub(crate) fn with_blocking_externs(
    ir: String,
    symbols: &BTreeSet<String>,
    entries: &BTreeSet<String>,
) -> String {
    let has_com_blocking = ir.contains(" %tz.com.slot.") || ir.contains("@CoCreateInstance(");
    if symbols.is_empty() && !ir.contains(" @tz.callback.") && !has_com_blocking {
        return ir;
    }
    let mut output = String::with_capacity(ir.len() + 256);
    let mut calls = false;
    let mut callbacks = false;
    let mut callback_scopes = false;
    let mut declared = false;
    let mut bracket_depth = 0usize;
    let mut lines = ir.split_inclusive('\n');
    while let Some(line) = lines.next() {
        let header = line.trim_end();
        if header.starts_with("define ") {
            bracket_depth = 0;
        }
        let is_callback =
            header.contains(" @tz.callback.") && !header.contains(" @tz.callback.after_main(");
        if header.starts_with("define ")
            && header.ends_with('{')
            && (is_callback
                || header
                    .split_once(" @")
                    .and_then(|(_, name)| name.split_once('('))
                    .is_some_and(|(name, _)| entries.contains(name)))
        {
            callbacks = true;
            output.push_str(line);
            let Some(label) = lines.next() else { break };
            output.push_str(label);
            output.push_str("  %tz.callback = call i32 @tsuzuri_tz_callback_enter()\n");
            if is_callback {
                callback_scopes = true;
                output.push_str("  %tz.host = call ptr @tsuzuri_tz_callback_scope_enter()\n");
            }
            for line in lines.by_ref() {
                let body = line.trim_start();
                if body.starts_with("ret ") || body.trim_end() == "ret void" {
                    if is_callback {
                        output.push_str(
                            "  call void @tsuzuri_tz_callback_scope_leave(ptr %tz.host)\n",
                        );
                    }
                    output.push_str("  call void @tsuzuri_tz_callback_exit(i32 %tz.callback)\n");
                }
                output.push_str(line);
                if line.trim_end() == "}" {
                    break;
                }
            }
            continue;
        }
        let body = line.trim_start();
        // M05: the helper of an exception boundary brackets its invoke itself and declares the
        // two functions; they are declared once.
        if body.starts_with("declare void @tsuzuri_tz_blocking_enter()") {
            declared = true;
        }
        if !body.starts_with("declare ") {
            match direct_callee(body) {
                Some("tsuzuri_tz_blocking_enter") => {
                    calls = true;
                    bracket_depth += 1;
                    output.push_str(line);
                    continue;
                }
                Some("tsuzuri_tz_blocking_exit") => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                    output.push_str(line);
                    continue;
                }
                Some(callee)
                    if bracket_depth == 0
                        && (symbols.contains(callee) || callee == "CoCreateInstance")
                        && !body.contains(MAIN_THREAD_CALL) =>
                {
                    calls = true;
                    output.push_str("  call void @tsuzuri_tz_blocking_enter()\n");
                    output.push_str(line);
                    output.push_str("  call void @tsuzuri_tz_blocking_exit()\n");
                    continue;
                }
                None if bracket_depth == 0
                    && indirect_com_slot_call(body)
                    && !body.contains(MAIN_THREAD_CALL) =>
                {
                    calls = true;
                    output.push_str("  call void @tsuzuri_tz_blocking_enter()\n");
                    output.push_str(line);
                    output.push_str("  call void @tsuzuri_tz_blocking_exit()\n");
                    continue;
                }
                _ => {}
            }
        }
        output.push_str(line);
    }
    if calls && !declared {
        output.push_str(
            "declare void @tsuzuri_tz_blocking_enter()\ndeclare void @tsuzuri_tz_blocking_exit()\n",
        );
    }
    if callbacks {
        output.push_str("declare i32 @tsuzuri_tz_callback_enter()\ndeclare void @tsuzuri_tz_callback_exit(i32)\n");
    }
    if callback_scopes {
        output.push_str("declare ptr @tsuzuri_tz_callback_scope_enter()\ndeclare void @tsuzuri_tz_callback_scope_leave(ptr)\n");
    }
    output
}

/// Emits the program once, up to the passes over its whole text. `stats` records workers,
/// refusals, and whether a worker request found the program budget spent.
type EmittedPass = (
    String,
    Option<traps::Marks>,
    Option<crate::runtime_cache::RuntimeSymbols>,
    std::sync::Arc<[String]>,
    concurrency::ConcurrencyPlan,
);

#[allow(clippy::too_many_arguments)]
fn emit_program_in(
    module: &CheckedModule,
    entry: Entry,
    wasm: bool,
    tests: Option<&[usize]>,
    debug_output: bool,
    instrumentation: Instrumentation<'_>,
    concurrency: ConcurrencyTraits,
    drain: Drain,
    precomputed_tail_groups: Option<&[usize]>,
    stats: &mut SpecializationStats,
) -> Result<EmittedPass, Diagnostic> {
    emit_program_in_sections(
        module,
        entry,
        wasm,
        tests,
        debug_output,
        instrumentation,
        concurrency,
        drain,
        precomputed_tail_groups,
        stats,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn emit_program_in_sections(
    module: &CheckedModule,
    entry: Entry,
    wasm: bool,
    tests: Option<&[usize]>,
    debug_output: bool,
    instrumentation: Instrumentation<'_>,
    concurrency: ConcurrencyTraits,
    drain: Drain,
    precomputed_tail_groups: Option<&[usize]>,
    stats: &mut SpecializationStats,
    mut sections_out: Option<&mut Vec<String>>,
) -> Result<EmittedPass, Diagnostic> {
    if instrumentation.runtime_objects
        && (instrumentation.traps
            || instrumentation.debug.is_some()
            || instrumentation.wasm_threads
            || instrumentation.memory64
            || instrumentation.trap_return)
    {
        return Err(Diagnostic::of(
            DiagnosticKind::OptionConflict,
            "external runtime objects cannot be combined with trap, debug, thread or memory64 instrumentation",
            Span::default(),
        ));
    }
    validate_lowering(module)?;
    if entry == Entry::Console {
        validate_main(module)?;
    }
    let range_flags = match instrumentation.range_flags {
        Some(flags) => flags,
        None => RangeFlags::from_environment()?,
    };
    let drop_plan = match instrumentation.drop_plan {
        Some(mode) => mode,
        None => DropPlanMode::from_environment()?,
    };
    let tag_facts = match instrumentation.tag_facts {
        Some(mode) => mode,
        None => TagFacts::from_environment()?,
    };
    let string_form = StringForm::Compact;
    let allocator = instrumentation.allocator;
    if allocator == Allocator::Host && instrumentation.wasm_threads {
        return Err(Diagnostic::of(
            DiagnosticKind::OptionConflict,
            "the host allocator cannot be combined with WASM threads",
            Span::default(),
        ));
    }
    if allocator != Allocator::System && instrumentation.trap_return {
        return Err(Diagnostic::of(
            DiagnosticKind::OptionConflict,
            "--trap-mode return keeps its own tracked allocator",
            Span::default(),
        ));
    }
    if allocator == Allocator::Small && wasm {
        return Err(Diagnostic::of(
            DiagnosticKind::OptionRequiresBuild,
            "the small allocator is for native targets; WebAssembly keeps its own heap",
            Span::default(),
        ));
    }
    let mut output = String::new();
    instrumentation.notes.write(&mut output);
    output.push_str(
        "; Tsuzuri - deterministic LLVM IR\nsource_filename = \"tsuzuri\"\n%tz.string = type { ptr, i64 }\n%tz.utf8string = type { ptr, i64 }\n%tz.array = type { ptr, i64 }\n%tz.list = type { ptr, i64 }\n%tz.vec = type { ptr, i64, i64 }\n%tz.closure = type { ptr, ptr }\n%tz.closure.desc = type { ptr, ptr, ptr }\n%tz.abi.buffer = type { ptr, i64 }\n",
    );
    debug_assert!(
        !instrumentation.executable_roots
            || entry == Entry::Console
            || (wasm && entry == Entry::Library)
    );
    let roots = tests
        .map(|selected| {
            selected
                .iter()
                .map(|index| {
                    if entry == Entry::BenchRunner {
                        module.benches[*index].function
                    } else {
                        module.tests[*index].function
                    }
                })
                .collect::<Vec<_>>()
        })
        .or_else(|| {
            instrumentation
                .executable_roots
                .then(|| executable_roots(module))
        });
    let pruned = roots.is_some();
    let reach = program_reach_plan(module, roots.as_deref(), entry == Entry::BenchRunner);
    let (roots, reachable) = (reach.roots, reach.reachable);
    let concurrency_plan = if concurrency.spawns || (!wasm && concurrency.parallel) {
        concurrency::analyze(
            module,
            &reachable,
            pruned.then_some(&reach.reached_vtables),
            entry,
            tests,
            wasm,
        )
    } else {
        concurrency::ConcurrencyPlan::default()
    };
    com::validate_com_target(module, &reachable, wasm)?;
    if wasm {
        validate_wasm_externs(module, &reachable)?;
    } else {
        validate_native_externs(module, &reachable)?;
    }
    validate_objc_target(module, &reachable, wasm)?;
    byvalue::validate(module, &reachable, wasm)?;
    let emitted: Vec<bool> = (0..module.functions.len())
        .map(|id| reachable.contains(&id))
        .collect();
    let normalize = pruned && instrumentation.normalize_names;
    let emitted_names = if normalize {
        build_emitted_names(module, &reach.visit_order)
    } else {
        build_passthrough_names(module, &emitted)
    };
    // PB28 Phase 1: named types depend solely on reached functions and kept declarations (phantom
    // type arguments and builtin type arguments are visited directly in `named_types`).
    let named = named_types(module, &emitted);
    // A14: only a program that writes `dyn` defines the dyn value type. In pruned builds, only
    // reached functions, kept type declarations, and their transitive emitted type graph decide it
    // so unreached dependency bodies never perturb the IR (PB28).
    let uses_dyn = if pruned {
        emitted_uses_dyn(module, &emitted, &named)
    } else {
        module.uses_dyn
    };
    if uses_dyn {
        output.push_str("%tz.dyn = type { ptr, ptr }\n");
    }
    output.push_str(&host_abi::type_definitions(
        module,
        &emitted,
        &emitted_names.function_names,
    ));
    let generic = |ty: &&Type| matches!(ty, Type::Record(_, arguments) | Type::Union(_, arguments) if !arguments.is_empty());
    let mut generic_records: Vec<Type> = named
        .iter()
        .filter(generic)
        .filter(|ty| matches!(ty, Type::Record(..)))
        .cloned()
        .collect();
    generic_records.sort_by(|a, b| cmp_type_stable(a, b, module));
    let record_types = (0..module.records.len())
        .filter(|id| {
            module.records[*id].parameters.is_empty() && module.records[*id].packed.is_none()
        })
        .map(|id| Type::Record(id, Box::default()))
        .filter(|ty| {
            let Type::Record(id, _) = ty else {
                unreachable!()
            };
            (module.records[*id].origin == ModuleOrigin::User
                && module.records[*id].com_methods_for.is_none())
                || named.contains(ty)
        })
        .chain(generic_records);
    let mut record_definitions = String::new();
    for ty in record_types {
        let _ = writeln!(
            record_definitions,
            "{} = type {{ {} }}",
            llvm_type(&ty, module),
            layout::physical_fields(&ty, module)
                .iter()
                .map(|(_, ty)| llvm_type(ty, module))
                .chain(drop_flag(&ty, module).map(|_| "i8".to_owned()))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let mut generic_unions: Vec<Type> = named
        .iter()
        .filter(generic)
        .filter(|ty| matches!(ty, Type::Union(..)))
        .cloned()
        .collect();
    generic_unions.sort_by(|a, b| cmp_type_stable(a, b, module));
    let union_types = (0..module.unions.len())
        .filter(|id| module.unions[*id].parameters.is_empty())
        .map(|id| Type::Union(id, Box::default()))
        .filter(|ty| {
            let Type::Union(id, _) = ty else {
                unreachable!()
            };
            module.unions[*id].origin == ModuleOrigin::User || named.contains(ty)
        })
        .chain(generic_unions);
    let mut union_definitions = String::new();
    for ty in union_types {
        let Type::Union(id, arguments) = &ty else {
            unreachable!("only union types are collected")
        };
        if module.types().recursive(&ty) {
            let _ = writeln!(
                union_definitions,
                "{} = type {}",
                recursive::node_type(&ty, module),
                recursive::node_definition(&ty, module)
            );
        } else {
            let destination = match union_layout(*id, arguments, module) {
                UnionLayout::Enum => &mut output,
                // Non-widened niche unions reuse their payload type or bare `i8` directly.
                UnionLayout::Niche { niche, .. } if !niche.needs_widened_type() => continue,
                _ => &mut union_definitions,
            };
            let _ = writeln!(
                destination,
                "{} = type {}",
                llvm_type(&ty, module),
                layout::union_body(&ty, module)
            );
        }
    }
    output.push_str(&record_definitions);
    output.push_str(&union_definitions);
    output.push_str("\ndeclare void @llvm.trap()\n\n");
    let mut builtins = Builtins::new();
    let mut intrinsics = BTreeSet::new();
    // Native code always has guaranteed tail calls; WebAssembly only with its tail-call feature.
    let tail_calls = !wasm || instrumentation.wasm_tail_call;
    let recursive_functions: std::sync::Arc<[bool]> = escape::recursive_functions(module).into();
    let entry_facts: std::sync::Arc<crate::ranges::EntryTable> =
        std::sync::Arc::new(crate::ranges::entry_table(module));
    let tail_groups: std::sync::Arc<[usize]> = if tail_calls {
        match precomputed_tail_groups {
            Some(groups) => std::sync::Arc::from(groups),
            None => escape::tail_groups(module).into(),
        }
    } else {
        std::sync::Arc::new([])
    };
    let tail_reusable_byval: std::sync::Arc<BTreeSet<(usize, usize)>> = if tail_calls {
        std::sync::Arc::new(facts::tail_reusable_byval_params(
            module,
            &tail_groups,
            instrumentation.multiversion && !wasm,
        ))
    } else {
        std::sync::Arc::new(BTreeSet::new())
    };
    let wasm_noinline: std::sync::Arc<[bool]> = if wasm {
        wasm_mega_caller_noinline(module, &emitted, &recursive_functions, &tail_groups).into()
    } else {
        std::sync::Arc::new([])
    };
    let emitted_vtables = std::sync::Arc::new(collect_emitted_vtables(
        module,
        &emitted,
        pruned.then_some(&reach.reached_vtables),
    ));
    let mut globals = Globals {
        wasm,
        wasm_limited_heap: wasm && instrumentation.allocator != Allocator::Host,
        wasm_simd128: wasm && instrumentation.wasm_simd128,
        spawns: concurrency.spawns,
        scheduler: !wasm && (concurrency.spawns || concurrency.parallel),
        waits: concurrency.waits,
        tzroutine: concurrency.tzroutine,
        blocking_externs: blocking_externs(module, wasm),
        memory64: instrumentation.memory64,
        // WASM has no `half` instructions: LLVM would call `__extendhfsf2` and `__truncsfhf2`.
        f16: if wasm {
            F16Path::Soft
        } else {
            instrumentation.f16
        },
        traps: instrumentation.traps.then(|| traps::Marks {
            fallback: reach
                .visit_order
                .first()
                .map(|&id| module.functions[id].span),
            ..traps::Marks::default()
        }),
        cpu_dispatch: instrumentation.cpu_dispatch && !wasm,
        multiversion: instrumentation.multiversion && !wasm,
        closure_inlining: !instrumentation.suppress_closure_inlining,
        coverage: instrumentation.coverage.cloned(),
        seed: instrumentation.seed,
        recursive_functions,
        entry_facts,
        tail_calls,
        tail_groups,
        tail_reusable_byval,
        wasm_noinline,
        range_flags,
        drop_plan,
        tag_facts,
        consuming_calls: !io_direct::watches(module),
        conventions: if drop_plan == DropPlanMode::Static && instrumentation.debug.is_none() {
            inplace::conventions(module, &emitted)
        } else {
            inplace::Conventions::default()
        },
        strings: string_form,
        overflow: crate::overflow::active().map(overflow_emit::Report::new),
        unroll_hints: !NO_UNROLL_HINTS.get(),
        user_drops: std::sync::Arc::new(identity_drops(module, &emitted)),
        emitted_vtables: std::sync::Arc::clone(&emitted_vtables),
        guard_callbacks_after_main: !wasm && entry == Entry::Console,
        main_thread: std::sync::Arc::new(crate::check::main_thread_functions(module)),
        function_names: std::sync::Arc::clone(&emitted_names.function_names),
        static_serials: std::sync::Arc::clone(&emitted_names.static_serials),
        ..Globals::default()
    };
    if let Some((sources, optimized)) = instrumentation.debug {
        globals.debug = Some(debug::DebugContext::new(
            sources,
            optimized,
            wasm && !instrumentation.memory64,
            &mut globals.next_metadata,
            &mut globals.definitions,
        ));
    }
    let mut specializations = Specializations::new_with_limits(
        module,
        instrumentation.specialization_limits.unwrap_or_default(),
    );
    let order: Vec<usize> = if normalize {
        let emit_order = pruned_emit_order(module, &reach.visit_order);
        match drain {
            Drain::InRequestOrder => emit_order,
            Drain::DepthFirst => {
                call_specialization::reference_order(module, &emit_order, &emitted_names.order_pos)
            }
        }
    } else {
        let all: Vec<usize> = (0..module.functions.len()).collect();
        match drain {
            Drain::InRequestOrder => all,
            Drain::DepthFirst => {
                call_specialization::reference_order(module, &all, &emitted_names.order_pos)
            }
        }
    };
    let emittable: Vec<usize> = order
        .into_iter()
        .filter(|&id| {
            emitted[id]
                && !matches!(
                    &module.functions[id].body.kind,
                    TypedExprKind::HostCall(import, _) if import.callbacks || import.lowers_inline()
                )
        })
        .collect();
    let emit_workers_count = if drain == Drain::InRequestOrder
        && globals.debug.is_none()
        && globals.overflow.is_none()
        && emittable.len() >= MIN_PARALLEL_EMIT_FUNCTIONS
    {
        crate::parallel::active().workers(emittable.len(), 8)
    } else {
        1
    };
    if let Some(sec) = sections_out.as_deref_mut() {
        sec.clear();
        sec.reserve(emittable.len() + 2);
        sec.push(std::mem::take(&mut output));
    }
    if emit_workers_count >= 2 {
        let template_globals = globals.worker_template();
        let template_specs = specializations.worker_clone();
        let caller_platform = crate::target::current_platform();
        let caller_fma = crate::target::hardware_fma_enabled();
        let caller_x86_simd = crate::target::native_x86_simd();
        let mut budget_exhausted = false;
        let mut fn_buf = String::new();
        crate::parallel::ordered_for_each(
            emittable.len(),
            emit_workers_count,
            16,
            None,
            |index| {
                let _target_scope = layout::target_scope_for(wasm, template_globals.memory64);
                let _platform_scope = crate::target::PlatformScope::enter(caller_platform);
                let _fma_scope = crate::target::NativeFmaScope::enter(caller_fma);
                let _x86_simd_scope = crate::target::NativeX86SimdScope::enter(caller_x86_simd);
                let id = emittable[index];
                emit_function_worker(module, wasm, id, &template_globals, &template_specs)
            },
            |index, item| {
                let id = emittable[index];
                let dst = if sections_out.is_some() {
                    fn_buf.clear();
                    &mut fn_buf
                } else {
                    &mut output
                };
                match item.get() {
                    WorkerFunctionResult::Sequential => {
                        emit_one_function(
                            module,
                            wasm,
                            id,
                            drain,
                            &mut builtins,
                            &mut intrinsics,
                            &mut globals,
                            &mut specializations,
                            dst,
                        );
                    }
                    WorkerFunctionResult::Chunk(chunk) => {
                        if !merge_worker_chunk(
                            module,
                            id,
                            *chunk,
                            &mut builtins,
                            &mut intrinsics,
                            &mut globals,
                            &mut specializations,
                            dst,
                        ) {
                            budget_exhausted = true;
                            return std::ops::ControlFlow::Break(());
                        }
                    }
                }
                if let Some(sec) = sections_out.as_deref_mut() {
                    sec.push(std::mem::take(&mut fn_buf));
                }
                std::ops::ControlFlow::Continue(())
            },
        );
        if budget_exhausted {
            *stats = SpecializationStats {
                workers: specializations.requests.len(),
                refusals: std::mem::take(&mut specializations.refusals),
                exhausted: true,
            };
            if let Some(sec) = sections_out.as_deref_mut() {
                sec.clear();
            }
            return Ok((
                String::new(),
                None,
                None,
                std::sync::Arc::clone(&emitted_names.function_names),
                concurrency_plan,
            ));
        }
    } else {
        for id in emittable {
            if let Some(sec) = sections_out.as_deref_mut() {
                let mut fn_buf = String::new();
                emit_one_function(
                    module,
                    wasm,
                    id,
                    drain,
                    &mut builtins,
                    &mut intrinsics,
                    &mut globals,
                    &mut specializations,
                    &mut fn_buf,
                );
                sec.push(fn_buf);
            } else {
                emit_one_function(
                    module,
                    wasm,
                    id,
                    drain,
                    &mut builtins,
                    &mut intrinsics,
                    &mut globals,
                    &mut specializations,
                    &mut output,
                );
            }
        }
    }
    output.push_str(&emit_dyn_tables(
        module,
        &emitted_vtables,
        &mut builtins,
        &mut intrinsics,
        &mut globals,
        &mut specializations,
    ));
    // PB33: emit closure adapters (`@tz.apply.*`, `@tz.env.*`, `@tz.desc.*`) on demand only for
    // functions actually converted into closure values, iterating with specialized workers to a
    // fixpoint so closures created inside workers and borrowed workers requested by adapters are
    // all covered in deterministic visit order.
    let mut emitted_closures = BTreeSet::new();
    loop {
        call_specialization::emit_workers(
            module,
            &mut builtins,
            &mut intrinsics,
            &mut globals,
            &mut specializations,
            drain,
            &mut output,
        );
        let mut pending: Vec<usize> = globals
            .closure_wrappers
            .difference(&emitted_closures)
            .copied()
            .collect();
        if pending.is_empty() {
            break;
        }
        pending.sort_unstable_by_key(|&id| (emitted_names.order_pos[id], id));
        for id in pending {
            emitted_closures.insert(id);
            let function = &module.functions[id];
            let start = output.len();
            output.push_str(&closure_wrappers(
                module,
                function,
                id,
                &mut builtins,
                &mut intrinsics,
                &mut globals,
                &mut specializations,
            ));
            if let Some(marks) = &mut globals.traps {
                marks.source(&output[start..], function);
            }
        }
    }
    *stats = specializations.stats();
    // The functions passed to the host as callbacks or Block invoke functions get ABI wrappers,
    // in deterministic visit order so unreached dependency functions do not shift their order (PB28).
    let mut callback_ids: Vec<usize> = std::mem::take(&mut globals.callbacks).into_iter().collect();
    callback_ids.sort_unstable_by_key(|&id| emitted_names.order_pos[id]);
    let mut objc_block_ids: Vec<usize> = std::mem::take(&mut globals.objc_blocks)
        .into_iter()
        .collect();
    objc_block_ids.sort_unstable_by_key(|&id| emitted_names.order_pos[id]);
    let has_exported_objc = !wasm && module.objc.has_exported_classes();
    let mark_main_done =
        (!callback_ids.is_empty() || !objc_block_ids.is_empty() || has_exported_objc)
            && globals.guard_callbacks_after_main;
    let mut needs_trap_write = false;
    if mark_main_done {
        const AFTER_MAIN_MSG: &str = "Tsuzuri runtime: a callback was called after main returned; stop the timers, threads and windows that call it before main returns\n";
        let bytes: String = AFTER_MAIN_MSG
            .bytes()
            .map(|byte| format!("\\{byte:02X}"))
            .collect();
        let len = AFTER_MAIN_MSG.len();
        let _ = write!(
            output,
            "@tz.main.done = internal global i32 0, align 4\n\
@tz.callback.after_main.msg = private unnamed_addr constant [{len} x i8] c\"{bytes}\"\n\
define internal void @tz.callback.after_main() cold noreturn nounwind {{\n\
entry:\n\
  call void @tz.trap.write(ptr @tz.callback.after_main.msg, i64 {len})\n\
  call void @llvm.trap()\n\
  unreachable\n\
}}\n"
        );
        needs_trap_write = true;
    }
    for id in callback_ids {
        let function = &module.functions[id];
        let wrapper = host_abi::wrapper(
            module,
            function,
            id,
            host_abi::WrapperKind::Callback,
            &mut builtins,
            &mut intrinsics,
            &mut globals,
            &mut specializations,
        );
        let cb_symbol = format!("@tz.callback.{}", globals.function_name(id));
        output.push_str(&debug::wrapper(
            wrapper,
            module,
            function,
            id,
            &cb_symbol,
            &mut globals,
        ));
    }
    for id in objc_block_ids {
        let function = &module.functions[id];
        // Pass the target's actual parameters after the leading `i64` token (`&[]` for `i64 -> R`
        // and `&[Type::Unit]` for `i64 -> unit -> R`) so `objc_callable_body` distinguishes an
        // explicit `unit` parameter from a token-only target.
        let b_params: &[Type] = &function.signature.parameters[1..];
        let b_result = &function.signature.result;
        let wrapper = host_abi::wrapper(
            module,
            function,
            id,
            host_abi::WrapperKind::ObjcBlock {
                block_params: b_params,
                block_result: b_result,
            },
            &mut builtins,
            &mut intrinsics,
            &mut globals,
            &mut specializations,
        );
        let blk_symbol = format!("@tz.callback.objc-block.{}", globals.function_name(id));
        output.push_str(&debug::wrapper(
            wrapper,
            module,
            function,
            id,
            &blk_symbol,
            &mut globals,
        ));
    }
    if has_exported_objc {
        output.push_str(&objc::emit_exported_classes(
            module,
            &mut builtins,
            &mut intrinsics,
            &mut globals,
            &mut specializations,
        ));
        needs_trap_write = true;
    }
    if !globals.weak_checked_symbols.is_empty() {
        const WEAK_PREFIX: &str = "Tsuzuri runtime: the weak symbol '";
        const WEAK_SUFFIX: &str = "' is not available on this system\n";
        let enc = |s: &str| -> String { s.bytes().map(|b| format!("\\{b:02X}")).collect() };
        let plen = WEAK_PREFIX.len();
        let slen = WEAK_SUFFIX.len();
        for sym in &globals.weak_checked_symbols {
            let _ = writeln!(
                output,
                "@tz.weak.name.{sym} = private unnamed_addr constant [{} x i8] c\"{sym}\"",
                sym.len()
            );
        }
        let _ = write!(
            output,
            "@tz.weak.missing.prefix = private unnamed_addr constant [{plen} x i8] c\"{}\"\n\
@tz.weak.missing.suffix = private unnamed_addr constant [{slen} x i8] c\"{}\"\n\
define internal void @tz.weak.missing(ptr %name, i64 %len) cold nounwind {{\n\
entry:\n\
  call void @tz.trap.write(ptr @tz.weak.missing.prefix, i64 {plen})\n\
  call void @tz.trap.write(ptr %name, i64 %len)\n\
  call void @tz.trap.write(ptr @tz.weak.missing.suffix, i64 {slen})\n\
  ret void\n\
}}\n",
            enc(WEAK_PREFIX),
            enc(WEAK_SUFFIX)
        );
        needs_trap_write = true;
    }
    // M09: the entries that a host or a runner calls on a thread of its choice check that thread
    // before a body that needs the main thread: the callbacks and the exports above, and here a
    // library's `tsuzuri_main`, the tests and the benches. An executable's `main` is on it.
    let main_thread_entry = module
        .entry
        .is_some_and(|id| globals.main_thread.contains(&id))
        && entry == Entry::Library
        && (main_entry(module) || io_entry(module));
    let main_thread_runs: BTreeSet<usize> = match (entry, tests) {
        (Entry::BenchRunner, Some(selected)) => selected
            .iter()
            .map(|index| module.benches[*index].function)
            .filter(|id| globals.main_thread.contains(id))
            .collect(),
        (Entry::TestRunner, Some(selected)) => selected
            .iter()
            .map(|index| module.tests[*index].function)
            .filter(|id| globals.main_thread.contains(id))
            .collect(),
        _ => BTreeSet::new(),
    };
    if globals.main_thread_checked || main_thread_entry || !main_thread_runs.is_empty() {
        output.push_str(&mainthread::entry_check_definition());
        intrinsics.insert(mainthread::MAIN_THREAD_IS_CURRENT.into());
        needs_trap_write = true;
    }
    if needs_trap_write && !instrumentation.traps {
        output.push_str(traps::TRAP_WRITE);
        intrinsics.insert("declare i64 @write(i32, ptr, i64)".into());
    }
    for (instance, ty) in &builtins {
        output.push_str(&emit_builtin(
            instance,
            ty,
            module,
            &mut intrinsics,
            wasm,
            debug_output,
            &mut globals,
        ));
    }
    if globals.vec_grow_one {
        output.push_str(&bulk::emit_vec_grow_one(
            module,
            &mut builtins,
            &mut intrinsics,
            &mut globals,
            &mut specializations,
        ));
    }
    if globals.bytes_repeat_copy {
        output.push_str(&bulk::emit_bytes_repeat_copy(
            module,
            &mut builtins,
            &mut intrinsics,
            &mut globals,
            &mut specializations,
        ));
    }
    let io_wrapper = if matches!(entry, Entry::Library | Entry::Console) && io_entry(module) {
        Some(io::entry(FunctionEmitter::new(
            module,
            &module.functions[module.entry.unwrap()],
            module.entry.unwrap(),
            &mut builtins,
            &mut intrinsics,
            &mut globals,
            &mut specializations,
        )))
    } else {
        None
    };
    output.push_str(&recursive::emit_helpers(
        module,
        &mut builtins,
        &mut intrinsics,
        &mut globals,
        &mut specializations,
    ));
    debug_assert!(
        globals.closure_wrappers.is_subset(&emitted_closures),
        "closure wrapper demanded after closure_wrappers fixpoint loop"
    );
    // Only a program that reads `Env.args` receives argc and argv; other entries keep `@main()`.
    let uses_args = intrinsics.contains("declare void @tsuzuri_os_set_args(i32, ptr)");
    if entry != Entry::BenchRunner && intrinsics.contains("declare i64 @tsuzuri_bench_now()") {
        return Err(restricted_error(
            module,
            &roots,
            RestrictedKind::Clock,
            entry,
        ));
    }
    // M09: the boundary of `main`, of a test and of a bench sample drops the functions that are
    // still posted when its body returns. A library keeps them for its host's main thread (D10).
    let main_thread_boundary = mainthread::posts(&intrinsics)
        && matches!(
            entry,
            Entry::Console | Entry::TestRunner | Entry::BenchRunner
        );
    if main_thread_boundary {
        intrinsics.insert(mainthread::MAIN_THREAD_BOUNDARY_DONE.into());
        if entry == Entry::BenchRunner {
            intrinsics.insert(mainthread::MAIN_THREAD_BOUNDARY_OPEN.into());
        }
    }
    for intrinsic in intrinsics {
        let _ = writeln!(output, "{intrinsic}");
    }
    for sym in globals.data_symbols.keys() {
        let linkage = if module.weak_symbols.contains(sym) {
            "extern_weak"
        } else {
            "external"
        };
        let _ = writeln!(output, "@{sym} = {linkage} global [0 x i8]");
    }
    if let Some(io_wrapper) = io_wrapper {
        // The `@main` of an IO entry only calls `tsuzuri_main`, whose returns are the boundary's.
        let io_wrapper = if main_thread_boundary {
            mainthread::before_returns(&io_wrapper, mainthread::MAIN_THREAD_BOUNDARY_DONE_CALL)
        } else {
            io_wrapper
        };
        let io_wrapper = if main_thread_entry {
            io_wrapper.replacen(
                "entry:\n",
                &format!("entry:\n{}", mainthread::MAIN_THREAD_CHECK_CALL),
                1,
            )
        } else {
            io_wrapper
        };
        let entry_id = module.entry.unwrap();
        output.push_str(&debug::wrapper(
            io_wrapper,
            module,
            &module.functions[entry_id],
            entry_id,
            "@tsuzuri_main",
            &mut globals,
        ));
    }
    if entry == Entry::Library && main_entry(module) {
        let entry_id = module.entry.unwrap();
        let entry_name = globals.function_name(entry_id).to_owned();
        output.push_str(&debug::wrapper(
            library_def_main(module, &entry_name, wasm, main_thread_entry),
            module,
            &module.functions[entry_id],
            entry_id,
            "@tsuzuri_main",
            &mut globals,
        ));
    }
    // M10: the `@main` of an Objective-C image runs its entry inside an autorelease pool. Every
    // function body exists by now, so whether the image is one is settled.
    let main_pool = entry == Entry::Console && globals.objc.used();
    if main_pool {
        globals.objc.pool();
    }
    if entry == Entry::Console {
        let entry_id = module.entry.unwrap();
        let entry_name = globals.function_name(entry_id).to_owned();
        let sso = string_form == StringForm::Compact && (!wasm || instrumentation.memory64);
        output.push_str(&debug::wrapper(
            console_main(
                module,
                &entry_name,
                uses_args,
                concurrency_plan.entry_reaches_spawn,
                mark_main_done,
                main_thread_boundary,
                main_pool,
                sso,
            ),
            module,
            &module.functions[entry_id],
            entry_id,
            "@main",
            &mut globals,
        ));
    }
    if let Some(selected) = tests.filter(|_| entry == Entry::BenchRunner) {
        let _ = writeln!(
            output,
            "define i32 @tsuzuri_bench_count() {{\nentry:\n  ret i32 {}\n}}",
            selected.len()
        );
        if instrumentation.allocator == Allocator::Counting {
            output.push_str(
                "define void @tsuzuri_bench_counts(ptr %out) {\nentry:\n  \
                 %allocs = call i64 @tz.heap.counter(i64 0)\n  \
                 store i64 %allocs, ptr %out, align 8\n  \
                 %reallocs = call i64 @tz.heap.counter(i64 1)\n  \
                 %second = getelementptr inbounds i64, ptr %out, i64 1\n  \
                 store i64 %reallocs, ptr %second, align 8\n  \
                 %bytes = call i64 @tz.heap.counter(i64 3)\n  \
                 %third = getelementptr inbounds i64, ptr %out, i64 2\n  \
                 store i64 %bytes, ptr %third, align 8\n  \
                 ret void\n}\n",
            );
        }
        output
            .push_str("define i64 @tsuzuri_bench_sample(i32 %index, i64 %iterations) {\nentry:\n");
        if main_thread_boundary {
            // A sample is a boundary of its own: the end of the one before must not drop its posts.
            output.push_str(mainthread::MAIN_THREAD_BOUNDARY_OPEN_CALL);
        }
        output.push_str("  switch i32 %index, label %bad [\n");
        for index in 0..selected.len() {
            let _ = writeln!(output, "    i32 {index}, label %bench{index}");
        }
        output.push_str("  ]\nbad:\n  ret i64 -1\n");
        for (index, selected) in selected.iter().enumerate() {
            let bench_fn = module.benches[*selected].function;
            let posted = if main_thread_boundary {
                mainthread::MAIN_THREAD_BOUNDARY_DONE_CALL
            } else {
                ""
            };
            let check = if main_thread_runs.contains(&bench_fn) {
                mainthread::MAIN_THREAD_CHECK_CALL
            } else {
                ""
            };
            let _ = writeln!(
                output,
                "bench{index}:\n{check}  %result{index} = call fastcc i64 @tz.fn.{}(i64 %iterations)\n{posted}  ret i64 %result{index}",
                globals.function_name(bench_fn)
            );
        }
        output.push_str("}\n");
    } else if let Some(selected) = tests {
        let _ = writeln!(
            output,
            "define i32 @tsuzuri_test_count() {{\nentry:\n  ret i32 {}\n}}",
            selected.len()
        );
        let mut runner = String::from(
            "define i32 @tsuzuri_test_run(i32 %index) {\nentry:\n  switch i32 %index, label %bad [\n",
        );
        for index in 0..selected.len() {
            let _ = writeln!(runner, "    i32 {index}, label %test{index}");
        }
        runner.push_str("  ]\nbad:\n  ret i32 2\n");
        for (index, selected) in selected.iter().enumerate() {
            let test_fn = module.tests[*selected].function;
            let posted = if main_thread_boundary {
                mainthread::MAIN_THREAD_BOUNDARY_DONE_CALL
            } else {
                ""
            };
            let check = if main_thread_runs.contains(&test_fn) {
                mainthread::MAIN_THREAD_CHECK_CALL
            } else {
                ""
            };
            let _ = writeln!(
                runner,
                "test{index}:\n{check}  %result{index} = call fastcc i8 @tz.fn.{}()\n{posted}  ret i32 0",
                globals.function_name(test_fn)
            );
        }
        runner.push_str("}\n");
        // With debug information the dispatch is an artificial subprogram whose calls have
        // locations, so a test that optimization inlines into it keeps its line table (G16).
        output.push_str(&match selected.first() {
            Some(first) => {
                let first_fn = module.tests[*first].function;
                debug::wrapper(
                    runner,
                    module,
                    &module.functions[first_fn],
                    first_fn,
                    "@tsuzuri_test_run",
                    &mut globals,
                )
            }
            None => runner,
        });
    }
    if let Some(plan) = instrumentation.coverage {
        let _ = writeln!(
            output,
            "@tsuzuri_coverage_counters = global [{0} x i64] zeroinitializer\n@tsuzuri_coverage_count = constant i64 {0}",
            plan.len()
        );
    }
    if let Some(report) = &globals.overflow {
        output.push_str(&report.runtime(wasm, globals.memory64)?);
        report.publish();
    }
    // TZ09: a WebAssembly program that spawns runs on the tzroutine runtime of JSPI.
    let spawning = globals.spawns;
    debug_assert!(
        entry != Entry::Console || main_pool == globals.objc.used(),
        "a body emitted after @main made the program an Objective-C image without the pool of M10"
    );
    // M01: the Objective-C references, declarations and module flags, once every function exists.
    objc::finish(&mut globals, &mut output);
    // W25: the COM IID / CLSID constants and CoTaskMemFree helper.
    com::finish(&mut globals, module, &mut output);
    for global in globals.definitions {
        output.push_str(&global);
        output.push('\n');
    }
    let mut runtime_symbols = match sections_out.as_deref() {
        Some(sec) => crate::runtime_cache::RuntimeSymbols::collect_sections(sec, &output),
        None => crate::runtime_cache::RuntimeSymbols::collect(&output),
    };
    let reads_counters = runtime_symbols.contains("tz.heap.counter");
    if reads_counters && matches!(allocator, Allocator::Host | Allocator::Small) {
        return Err(Diagnostic::of(
            DiagnosticKind::AllocNeedsCountingAllocator,
            "Alloc needs the counting allocator; remove --allocator host or --allocator small, or build with --allocator counting",
            Span::default(),
        ));
    }
    if reads_counters && allocator == Allocator::System && entry != Entry::TestRunner {
        return Err(restricted_error(
            module,
            &roots,
            RestrictedKind::Counter,
            entry,
        ));
    }
    // B10: a failure domain frees the blocks of a trapped closure in src/runtime/trap.c, past the counters of the
    // counting heap, so a test runner whose tests read them cannot hold one (the domain's `trap_return`).
    if reads_counters
        && instrumentation.trap_return
        && !crate::check::domain_calls(module).is_empty()
    {
        return Err(domain_unsupported(
            module,
            "the allocator is not the system allocator: the tests read the allocation counters (Alloc), which a domain's freeing would bypass",
        ));
    }
    let allocator = if reads_counters {
        Allocator::Counting
    } else {
        allocator
    };
    if runtime_symbols.prefix("tz.rec.") {
        runtime_symbols.append(&mut output, include_str!("runtime/recursive.ll"));
    }
    if runtime_symbols.prefix("tz.bump.") {
        runtime_symbols.append(&mut output, bulk::BUMP_ARENA_RUNTIME);
    }
    // A counting build also lets a WASM host allocate the buffer that `tsuzuri_alloc_stats` fills.
    // The tzroutine runtime of JSPI allocates its records and its stacks with it (TZ09).
    if uses_host_abi(module)
        || runtime_symbols.prefix("tsuzuri_io_")
        || runtime_symbols.prefix("tsuzuri_os_")
        || runtime_symbols.prefix("tsuzuri_net_")
        || runtime_symbols.contains("tsuzuri_arguments")
        || instrumentation.allocator == Allocator::Counting
        || (wasm && spawning)
    {
        if wasm {
            runtime_symbols.append(&mut output, host_abi::allocator());
        } else if instrumentation.trap_return {
            runtime_symbols.append(&mut output, host_abi::trap_return_allocator());
        } else {
            runtime_symbols.append(&mut output, &host_abi::native_allocator());
        }
        if !wasm {
            for elem in host_abi::exported_tensor_results(module) {
                runtime_symbols.append(&mut output, &host_abi::tensor_free_ir(elem));
            }
        }
    }
    // The driver links `cpu.c` when a line declares a `tsuzuri_cpu_` function (F08). The runtime
    // pieces end with a newline (TZ15); the check keeps each declaration on a line of its own
    // after any text above that does not.
    for (symbol, result) in CPU_KERNELS {
        if runtime_symbols.contains(symbol) {
            if !output.ends_with('\n') {
                output.push('\n');
            }
            let _ = writeln!(output, "declare {result} @{symbol}(ptr, i64)");
        }
    }
    // WebAssembly keeps the runtime of F10 for `Parallel`, `Mutex` and `DataChannel`: there a program
    // that calls `Mutex.with_lock` starts parallel work only through a wrapper that checks that no
    // lock is held, so the renaming happens before the runtime text is appended. A native program
    // calls the tzroutine runtime for all three (TZ12): only its channels are declared here.
    let mutex = runtime_symbols.contains("tsuzuri_mutex_lock");
    let channel = runtime_symbols.prefix("tsuzuri_channel_");
    let parallel = runtime_symbols.contains("tsuzuri_task_parallel");
    let parallel_worker = runtime_symbols.contains("tsuzuri_task_parallel_worker");
    if mutex && parallel {
        output = output.replace(
            "call void @tsuzuri_task_parallel(",
            "call void @tz.mutex.parallel(",
        );
    }
    if mutex && parallel_worker {
        output = output.replace(
            "call void @tsuzuri_task_parallel_worker(",
            "call void @tz.mutex.parallel_worker(",
        );
    }
    if parallel || parallel_worker || mutex || channel {
        // The runtime pieces end with a newline (TZ15); this keeps the declarations on lines of
        // their own after any text above that does not.
        if (mutex || channel) && !output.ends_with('\n') {
            output.push('\n');
        }
        let sequential = wasm && !instrumentation.wasm_threads;
        // TZ09: the DataChannel of a WebAssembly program that spawns is the one of the tzroutine
        // runtime of JSPI (tzroutine.c's, as natively), whose waits suspend the G.
        let wasm_channel = channel && sequential && !spawning;
        if (parallel || parallel_worker) && sequential {
            runtime_symbols.append(&mut output, include_str!("runtime/task-wasm.ll"));
        } else {
            if parallel {
                runtime_symbols.append(
                    &mut output,
                    "declare void @tsuzuri_task_parallel(ptr, ptr, i64)\n",
                );
            }
            if parallel_worker {
                runtime_symbols.append(
                    &mut output,
                    "declare void @tsuzuri_task_parallel_worker(ptr, ptr, i64)\n",
                );
            }
        }
        if (mutex && sequential) || wasm_channel {
            runtime_symbols.append(&mut output, include_str!("runtime/sync-wasm.ll"));
            if wasm_channel {
                runtime_symbols.append(&mut output, include_str!("runtime/channel-wasm.ll"));
            }
        }
        if mutex && !sequential {
            runtime_symbols.append(
                &mut output,
                "declare i32 @tsuzuri_mutex_lock(ptr)\ndeclare void @tsuzuri_mutex_unlock(ptr)\ndeclare i32 @tsuzuri_mutex_parallel_ok()\n",
            );
        }
        if channel && !wasm_channel {
            if wasm && !sequential {
                runtime_symbols.append(&mut output, "declare i32 @tsuzuri_mutex_wait_ok()\n");
            }
            runtime_symbols.append(
                &mut output,
                "declare i32 @tsuzuri_channel_send(ptr, ptr)\ndeclare i32 @tsuzuri_channel_recv(ptr, ptr)\ndeclare void @tsuzuri_channel_clone_sender(ptr)\ndeclare i32 @tsuzuri_channel_close(ptr, i32)\n",
            );
        }
        if mutex && parallel {
            runtime_symbols.append(&mut output, include_str!("runtime/sync.ll"));
        }
        if mutex && parallel_worker {
            runtime_symbols.append(
                &mut output,
                "define internal void @tz.mutex.parallel_worker(ptr %run, ptr %context, i64 %length) nounwind {\n\
entry:\n\
  %free = call i32 @tsuzuri_mutex_parallel_ok()\n\
  %start = icmp ne i32 %free, 0\n\
  br i1 %start, label %go, label %locked\n\
locked:\n\
  call void @llvm.trap()\n\
  unreachable\n\
go:\n\
  call void @tsuzuri_task_parallel_worker(ptr %run, ptr %context, i64 %length)\n\
  ret void\n\
}\n",
            );
        }
    }
    if runtime_symbols.prefix("tz.debug.write") {
        runtime_symbols.append(&mut output, include_str!("runtime/debug.ll"));
    }
    if runtime_symbols.prefix("tz.display.") {
        runtime_symbols.append(
            &mut output,
            &string_form.display_runtime(include_str!("runtime/display.ll"))?,
        );
    }
    // Interpolation padding calls string functions, so append it before the string runtime below.
    if runtime_symbols.prefix("tz.format.") {
        runtime_symbols.append(
            &mut output,
            &string_form.format_runtime(include_str!("runtime/format.ll"))?,
        );
    }
    if runtime_symbols.prefix("tz.integer.") {
        runtime_symbols.append(
            &mut output,
            &string_form.integer_runtime(include_str!("runtime/integer.ll"))?,
        );
    }
    if runtime_symbols.contains("tz.bid64.add") {
        runtime_symbols.append(
            &mut output,
            "define internal i64 @tz.bid64.add(i64 %a, i64 %b) nounwind {\n\
             entry:\n\
               %ta = lshr i64 %a, 53\n\
               %tb = lshr i64 %b, 53\n\
               %comb = and i64 %ta, 768\n\
               %not_hi = icmp ne i64 %comb, 768\n\
               %same_top = icmp eq i64 %ta, %tb\n\
               %fast_top = and i1 %not_hi, %same_top\n\
               br i1 %fast_top, label %same_q, label %slow\n\
             same_q:\n\
               %ca = and i64 %a, 9007199254740991\n\
               %cb = and i64 %b, 9007199254740991\n\
               %csum = add i64 %ca, %cb\n\
               %fits = icmp ult i64 %csum, 9007199254740992\n\
               br i1 %fits, label %done, label %slow\n\
             done:\n\
               %head = and i64 %a, -9007199254740992\n\
               %fast = or i64 %head, %csum\n\
               ret i64 %fast\n\
             slow:\n\
               %res = call i64 @tsuzuri_bid64_add(i64 %a, i64 %b)\n\
               ret i64 %res\n\
             }\n\n",
        );
    }
    if runtime_symbols.contains("tz.bid64.sub") {
        runtime_symbols.append(
            &mut output,
            "define internal i64 @tz.bid64.sub(i64 %a, i64 %b) nounwind {\n\
             entry:\n\
               %bf = xor i64 %b, -9223372036854775808\n\
               %ta = lshr i64 %a, 53\n\
               %tbf = lshr i64 %bf, 53\n\
               %comb = and i64 %ta, 768\n\
               %not_hi = icmp ne i64 %comb, 768\n\
               br i1 %not_hi, label %check_top, label %slow\n\
             check_top:\n\
               %same_top = icmp eq i64 %ta, %tbf\n\
               br i1 %same_top, label %same_sign, label %check_opp\n\
             same_sign:\n\
               %ca = and i64 %a, 9007199254740991\n\
               %cb = and i64 %b, 9007199254740991\n\
               %csum = add i64 %ca, %cb\n\
               %fits = icmp ult i64 %csum, 9007199254740992\n\
               br i1 %fits, label %done_same, label %slow\n\
             done_same:\n\
               %head = and i64 %a, -9007199254740992\n\
               %fast = or i64 %head, %csum\n\
               ret i64 %fast\n\
             check_opp:\n\
               %tx = xor i64 %ta, %tbf\n\
               %opp = icmp eq i64 %tx, 1024\n\
               br i1 %opp, label %opp_sign, label %slow\n\
             opp_sign:\n\
               %ca2 = and i64 %a, 9007199254740991\n\
               %cb2 = and i64 %b, 9007199254740991\n\
               %eq = icmp eq i64 %ca2, %cb2\n\
               br i1 %eq, label %zero_res, label %diff_res\n\
             zero_res:\n\
               %qbits = and i64 %ta, 1023\n\
               %z = shl i64 %qbits, 53\n\
               ret i64 %z\n\
             diff_res:\n\
               %gt = icmp ugt i64 %ca2, %cb2\n\
               %d1 = sub i64 %ca2, %cb2\n\
               %d2 = sub i64 %cb2, %ca2\n\
               %diff = select i1 %gt, i64 %d1, i64 %d2\n\
               %rtop = select i1 %gt, i64 %ta, i64 %tbf\n\
               %rhead = shl i64 %rtop, 53\n\
               %rval = or i64 %rhead, %diff\n\
               ret i64 %rval\n\
             slow:\n\
               %res = call i64 @tsuzuri_bid64_sub(i64 %a, i64 %b)\n\
               ret i64 %res\n\
             }\n\n",
        );
    }
    if runtime_symbols.contains("tz.bid64.cmp") {
        runtime_symbols.append(
            &mut output,
            "define internal i32 @tz.bid64.cmp(i64 %a, i64 %b) nounwind {\n\
             entry:\n\
               %ta = lshr i64 %a, 53\n\
               %tb = lshr i64 %b, 53\n\
               %comb = and i64 %ta, 768\n\
               %not_hi = icmp ne i64 %comb, 768\n\
               %same_top = icmp eq i64 %ta, %tb\n\
               %fast_top = and i1 %not_hi, %same_top\n\
               br i1 %fast_top, label %same_q, label %slow\n\
             same_q:\n\
               %ca = and i64 %a, 9007199254740991\n\
               %cb = and i64 %b, 9007199254740991\n\
               %gt = icmp ugt i64 %ca, %cb\n\
               %lt = icmp ult i64 %ca, %cb\n\
               %gti = zext i1 %gt to i32\n\
               %lti = zext i1 %lt to i32\n\
               %ord = sub i32 %gti, %lti\n\
               %sbit = and i64 %ta, 1024\n\
               %neg = icmp ne i64 %sbit, 0\n\
               %nord = sub i32 0, %ord\n\
               %res_fast = select i1 %neg, i32 %nord, i32 %ord\n\
               ret i32 %res_fast\n\
             slow:\n\
               %res = call i32 @tsuzuri_bid64_cmp(i64 %a, i64 %b)\n\
               ret i32 %res\n\
             }\n\n",
        );
    }
    for scale in 1u32..=18 {
        let sym = format!("tz.fix64.mul.s{scale}");
        if runtime_symbols.contains(&sym) {
            let pow10 = 10u64.pow(scale);
            let half = pow10 / 2;
            let helper = format!(
                "define internal {{ i64, i1 }} @{sym}(i64 %a, i64 %b) nounwind {{\n\
                 entry:\n\
                   %st = alloca i32, align 4\n\
                   %na = icmp slt i64 %a, 0\n\
                   %nb = icmp slt i64 %b, 0\n\
                   %neg = xor i1 %na, %nb\n\
                   %nega = sub i64 0, %a\n\
                   %negb = sub i64 0, %b\n\
                   %ma = select i1 %na, i64 %nega, i64 %a\n\
                   %mb = select i1 %nb, i64 %negb, i64 %b\n\
                   %ma128 = zext i64 %ma to i128\n\
                   %mb128 = zext i64 %mb to i128\n\
                   %prod = mul i128 %ma128, %mb128\n\
                   %hi = lshr i128 %prod, 64\n\
                   %fits64 = icmp eq i128 %hi, 0\n\
                   br i1 %fits64, label %fast, label %slow\n\
                 fast:\n\
                   %p64 = trunc i128 %prod to i64\n\
                   %q0 = udiv i64 %p64, {pow10}\n\
                   %rem = urem i64 %p64, {pow10}\n\
                   %gt = icmp ugt i64 %rem, {half}\n\
                   %eq = icmp eq i64 %rem, {half}\n\
                   %odd = and i64 %q0, 1\n\
                   %is_odd = icmp ne i64 %odd, 0\n\
                   %tie = and i1 %eq, %is_odd\n\
                   %inc = or i1 %gt, %tie\n\
                   %inc64 = zext i1 %inc to i64\n\
                   %q = add i64 %q0, %inc64\n\
                   %negq = sub i64 0, %q\n\
                   %res = select i1 %neg, i64 %negq, i64 %q\n\
                   %p0 = insertvalue {{ i64, i1 }} undef, i64 %res, 0\n\
                   %p1 = insertvalue {{ i64, i1 }} %p0, i1 false, 1\n\
                   ret {{ i64, i1 }} %p1\n\
                 slow:\n\
                   %sres = call i64 @tsuzuri_fix64_mul_mode(i64 %a, i64 %b, i32 {scale}, i32 0, ptr %st)\n\
                   %stval = load i32, ptr %st\n\
                   %sovf = icmp ne i32 %stval, 0\n\
                   %sp0 = insertvalue {{ i64, i1 }} undef, i64 %sres, 0\n\
                   %sp1 = insertvalue {{ i64, i1 }} %sp0, i1 %sovf, 1\n\
                   ret {{ i64, i1 }} %sp1\n\
                 }}\n\n"
            );
            runtime_symbols.append(&mut output, &helper);
        }
    }
    for bits in [64u16, 128u16] {
        for op in 0u8..=3u8 {
            let sym = format!("tz.rat.op{op}.b{bits}");
            if runtime_symbols.contains(&sym) {
                let helper = emit_rational_fast_helper(&sym, bits, op);
                runtime_symbols.append(&mut output, &helper);
            }
        }
    }
    let numeric_families = crate::runtime_cache::numeric_families_for(&runtime_symbols);
    if !numeric_families.is_empty() {
        if instrumentation.runtime_objects {
            let decls = if instrumentation.partition_numeric_runtime {
                crate::runtime_cache::numeric_declarations_for(numeric_families)
            } else {
                crate::runtime_cache::numeric_declarations()
            };
            runtime_symbols.append(&mut output, decls);
        } else {
            // The runtime declares these intrinsics too, and a module cannot declare one twice.
            for declaration in [
                "declare void @llvm.trap()\n",
                "declare void @llvm.lifetime.start.p0(i64 immarg, ptr)\n",
                "declare void @llvm.lifetime.end.p0(i64 immarg, ptr)\n",
            ] {
                output = output.replace(declaration, "");
            }
            let numeric_source = if instrumentation.partition_numeric_runtime {
                crate::runtime_cache::numeric_source_for(numeric_families)
            } else {
                include_str!("runtime/numeric.ll")
            };
            runtime_symbols.append(&mut output, numeric_source);
            output = without_repeated_declarations(output);
        }
    }
    if runtime_symbols.prefix("tsuzuri_math_") {
        runtime_symbols.append(
            &mut output,
            if instrumentation.runtime_objects {
                crate::runtime_cache::math_declarations()
            } else {
                include_str!("runtime/math.ll")
            },
        );
        output = without_repeated_declarations(output);
    }
    if runtime_symbols.prefix("tz.closure.") {
        runtime_symbols.append(&mut output, include_str!("runtime/closure.ll"));
    }
    if runtime_symbols.contains("tz.dyn.drop") {
        runtime_symbols.append(&mut output, DYN_DROP);
    }
    if runtime_symbols.contains("tz.dyn.clone") {
        runtime_symbols.append(&mut output, DYN_CLONE);
    }
    if runtime_symbols.prefix("tz.character.") {
        runtime_symbols.append(
            &mut output,
            &string_form.character_runtime(include_str!("runtime/character.ll"))?,
        );
    }
    if runtime_symbols.prefix("tz.unicode.") {
        runtime_symbols.append(&mut output, include_str!("runtime/unicode.ll"));
    }
    if runtime_symbols.prefix("tz.checksum.") {
        if !wasm && (instrumentation.cpu_dispatch || instrumentation.checksum_cpu_dispatch) {
            runtime_symbols.append(&mut output, include_str!("runtime/checksum_cpu.ll"));
        } else if !wasm || instrumentation.wasm_simd128 {
            runtime_symbols.append(&mut output, include_str!("runtime/checksum_v128.ll"));
        } else {
            runtime_symbols.append(&mut output, include_str!("runtime/checksum_scalar.ll"));
        }
    }
    let threads_range = if instrumentation.wasm_threads {
        let start = output.len();
        let threads = include_str!("runtime/heap-wasm-threads.ll");
        if allocator == Allocator::Counting {
            runtime_symbols.append(&mut output, &counted_base(threads));
        } else {
            runtime_symbols.append(&mut output, threads);
        }
        Some(start..output.len())
    } else {
        None
    };
    let needs_calloc = runtime_symbols.contains("tz.calloc");
    let needs_wasm_heap_fits = runtime_symbols.contains("tz.wasm.heap_fits");
    let needs_try_alloc =
        runtime_symbols.contains("tz.alloc.try") || runtime_symbols.contains("tz.alloc.fast.try");
    if runtime_symbols.prefix("tz.string.")
        || reads_counters
        || runtime_symbols.prefix("tz.utf8string.")
        || runtime_symbols.prefix("tz.free")
        || runtime_symbols.prefix("tz.alloc")
        || needs_calloc
        || needs_wasm_heap_fits
        || runtime_symbols.prefix("tz.realloc")
    {
        let string_runtime = output.len();
        output.push_str(include_str!("runtime/string.ll"));
        output.push_str(include_str!("runtime/utf8string.ll"));
        let cpu_utf16 = cfg!(any(target_arch = "x86", target_arch = "x86_64"));
        if !wasm
            && instrumentation.cpu_dispatch
            && (runtime_symbols.contains("tz.string.from_utf8")
                || runtime_symbols.contains("tz.string.from_valid_utf8")
                || runtime_symbols.contains("tz.string.try_from_utf8")
                || runtime_symbols.contains("tz.string.try_from_utf8.owned")
                || runtime_symbols.contains("tz.string.from_utf8_lossy")
                || runtime_symbols.contains("tz.utf8string.from_slice_lossy")
                || runtime_symbols.contains("tz.utf8string.validate_detail")
                || (cpu_utf16 && runtime_symbols.contains("tz.utf8string.from_string"))
                || runtime_symbols.contains("tz.string.validate_utf8"))
        {
            let mut utf_runtime = include_str!("runtime/string_v128.ll")
                .replace(
                    "define internal i1 @tz.string.validate_utf8(ptr",
                    "define internal i1 @tz.string.validate_utf8.portable(ptr",
                )
                .replace(
                    "define internal { i64, i64 } @tz.utf8string.validate_detail(ptr",
                    "define internal { i64, i64 } @tz.utf8string.validate_detail.portable(ptr",
                )
                .replace(
                    "define internal %tz.string @tz.string.from_utf8(ptr",
                    "define internal %tz.string @tz.string.from_utf8.portable(ptr",
                )
                .replace(
                    "define internal %tz.string @tz.string.from_valid_utf8(ptr",
                    "define internal %tz.string @tz.string.from_valid_utf8.portable(ptr",
                )
                .replace(
                    "define internal %tz.string @tz.string.try_from_utf8(ptr",
                    "define internal %tz.string @tz.string.try_from_utf8.portable(ptr",
                );
            if cpu_utf16 {
                utf_runtime = utf_runtime.replace(
                    "define internal %tz.utf8string @tz.utf8string.from_string(ptr",
                    "define internal %tz.utf8string @tz.utf8string.from_string.portable(ptr",
                );
            }
            output.push_str(&utf_runtime);
            output.push_str(include_str!("runtime/string_cpu.ll"));
            if cpu_utf16 {
                output.push_str(include_str!("runtime/string_cpu_utf16.ll"));
            }
        } else {
            output.push_str(if !wasm || instrumentation.wasm_simd128 {
                include_str!("runtime/string_v128.ll")
            } else {
                include_str!("runtime/string_scalar.ll")
            });
        }
        if string_form == StringForm::Compact {
            let utf16 = output.split_off(string_runtime);
            // The heap of a WebAssembly module refuses a block above a limit, unless the host's allocator
            // is the module's: a Latin-1 string has to fit as UTF-16 (@tz.string.latin1_fits).
            let limited = wasm && allocator != Allocator::Host;
            let sso = !wasm || instrumentation.memory64;
            output.push_str(&string_form.string_runtime(
                &utf16,
                !wasm || instrumentation.wasm_simd128,
                limited,
                sso,
            )?);
        }
        // GA28: the driver and the test runner enter the target's platform (`PlatformScope`) before they emit.
        let mach_o = !wasm && crate::target::current_platform().mach_o();
        let heap: std::borrow::Cow<'static, str> = if instrumentation.wasm_threads {
            include_str!("runtime/heap-wasm.ll")
                .replace("@tz.alloc(", "@tz.heap.alloc.unlocked(")
                .replace("@tz.free(", "@tz.heap.free.unlocked(")
                .replace("@tz.realloc(", "@tz.heap.realloc.unlocked(")
                .into()
        } else if instrumentation.memory64 {
            include_str!("runtime/heap-wasm64.ll").into()
        } else if wasm {
            include_str!("runtime/heap-wasm.ll").into()
        } else if instrumentation.trap_return {
            // GA28: the tracked heap keeps `tsuzuri_tracked_realloc`, which leaves a block with the
            // domain that tracks it. A moved block would be allocated in the innermost domain, whose
            // trap would free it while an outer owner still holds it.
            heap_native_tracked(include_str!("runtime/heap-native.ll")).into()
        } else if mach_o {
            format!(
                "declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)\n{}",
                moving_large_blocks(include_str!("runtime/heap-native.ll"), "@malloc", "@free")
            )
            .into()
        } else {
            include_str!("runtime/heap-native.ll").into()
        };
        let heap_start = output.len();
        match allocator {
            Allocator::System => output.push_str(&heap),
            Allocator::Host if wasm => output.push_str(&heap_host_wasm()),
            Allocator::Host => output.push_str(include_str!("runtime/heap-host.ll")),
            Allocator::Small => {
                output.push_str(include_str!("runtime/heap-small.ll"));
                // heap-small.ll declares the memcpy that the moves of a Mach-O target call.
                if mach_o {
                    output.push_str(&moving_large_blocks(
                        include_str!("runtime/heap-small-native.ll"),
                        "@tsuzuri_small_alloc",
                        "@tsuzuri_small_free",
                    ));
                } else {
                    output.push_str(include_str!("runtime/heap-small-native.ll"));
                }
                if instrumentation.inline_small_allocator {
                    if let Some(sec) = sections_out.as_deref_mut() {
                        for part in sec.iter_mut() {
                            inline_small_alloc_fast_paths(part);
                        }
                    }
                    inline_small_alloc_fast_paths(&mut output);
                }
            }
            Allocator::Counting => {
                // The threads wrappers above already call the unlocked heap; they are the base.
                if !instrumentation.wasm_threads {
                    output.push_str(&counted_base(&heap));
                } else {
                    output.push_str(&heap);
                }
                output.push_str(include_str!("runtime/heap-counting.ll"));
            }
        }
        if needs_try_alloc {
            let heap_end = output.len();
            let mut sources = String::new();
            if let Some(range) = threads_range {
                sources.push_str(&output[range]);
            }
            sources.push_str(&output[heap_start..heap_end]);
            let try_runtime = clone_try_alloc(
                &sources,
                allocator,
                allocator == Allocator::Small && instrumentation.inline_small_allocator,
            );
            output.push_str(&try_runtime);
        }
        if needs_calloc {
            let has_extern_calloc = module.functions.iter().any(|function| {
                matches!(
                    &function.body.kind,
                    TypedExprKind::HostCall(import, _) if import.native_symbol == "calloc"
                )
            }) || globals.data_symbols.contains_key("calloc");
            emit_calloc_runtime(
                &mut output,
                wasm,
                instrumentation.memory64,
                instrumentation.trap_return,
                allocator,
                has_extern_calloc,
            );
        }
        if needs_wasm_heap_fits {
            if allocator == Allocator::Counting {
                output.push_str(
                    r#"
define internal void @tz.wasm.heap_fits(i64 %req) nounwind {
entry:
  %room_ok = icmp ule i64 %req, 9223372036854775791
  %sum = add i64 %req, 16
  %size = select i1 %room_ok, i64 %sum, i64 -1
  %fits = icmp ule i64 %size, 16777184
  br i1 %fits, label %done, label %refuse
refuse:
  %block = call ptr @tz.alloc(i64 %req)
  call void @llvm.trap()
  unreachable
done:
  ret void
}
"#,
                );
            } else {
                output.push_str(
                    r#"
define internal void @tz.wasm.heap_fits(i64 %size) nounwind {
entry:
  %fits = icmp ule i64 %size, 16777184
  br i1 %fits, label %done, label %refuse
refuse:
  %block = call ptr @tz.alloc(i64 %size)
  call void @llvm.trap()
  unreachable
done:
  ret void
}
"#,
                );
            }
        }
        // The names of the string and heap runtimes, which the choices above no longer read, keep the set the
        // names of the whole text (PB22).
        runtime_symbols.extend(&output[string_runtime..]);
    }
    #[cfg(debug_assertions)]
    check_copy_inventory(module, &globals.emitted_copies);
    if let Some(sec) = sections_out {
        let needs_whole_text = stats.exhausted
            || (mutex && parallel)
            || (!instrumentation.runtime_objects
                && (runtime_symbols.prefix("tsuzuri_soft_")
                    || runtime_symbols.prefix("tsuzuri_bid")
                    || runtime_symbols.prefix("tsuzuri_fix")
                    || runtime_symbols.prefix("tsuzuri_rat")))
            || runtime_symbols.prefix("tsuzuri_math_");
        if needs_whole_text {
            sec.clear();
            return Ok((
                String::new(),
                globals.traps,
                None,
                std::sync::Arc::clone(&emitted_names.function_names),
                concurrency_plan,
            ));
        }
        let has_write_decl = sec.iter().any(|s| s.contains("declare i64 @write("))
            || output.contains("declare i64 @write(");
        if globals.overflow.is_some() && !wasm && !has_write_decl {
            runtime_symbols.append(&mut output, "declare i64 @write(i32, ptr, i64)\n");
        }
        for part in sec.iter() {
            check_data_symbol_declares(part, &globals.data_symbols)?;
        }
        check_data_symbol_declares(&output, &globals.data_symbols)?;
        sec.push(output);
        facts::reuse_pure_calls_sections(module, &emitted_names.function_names, sec);
        return Ok((
            String::new(),
            globals.traps,
            Some(runtime_symbols),
            std::sync::Arc::clone(&emitted_names.function_names),
            concurrency_plan,
        ));
    }
    // The report writes through `write(2)`, declared as the trap reports declare it (A23).
    if globals.overflow.is_some() && !wasm && !output.contains("declare i64 @write(") {
        runtime_symbols.append(&mut output, "declare i64 @write(i32, ptr, i64)\n");
    }
    check_data_symbol_declares(&output, &globals.data_symbols)?;
    // Reusing the result of a pure call removes the call, not a name: its function is still defined (PB22).
    Ok((
        facts::reuse_pure_calls(module, &emitted_names.function_names, output),
        globals.traps,
        Some(runtime_symbols),
        emitted_names.function_names,
        concurrency_plan,
    ))
}

/// Rejects any reached C data symbol whose name also appears as a `declare` in generated IR (M06 §4).
pub fn check_data_symbol_declares(
    ir: &str,
    data_symbols: &BTreeMap<String, Span>,
) -> Result<(), Diagnostic> {
    if data_symbols.is_empty() {
        return Ok(());
    }
    for declared in ir.lines().filter_map(declared_symbol) {
        if let Some(&span) = data_symbols.get(declared) {
            return Err(Diagnostic::of(
                DiagnosticKind::ConflictingExternDeclaration,
                format!(
                    "data symbol '{declared}' conflicts with runtime function declaration '@{declared}'; rename or wrap the C symbol"
                ),
                span,
            ));
        }
    }
    Ok(())
}

/// The symbol that a `declare` line names, from the first `@` to the next `(`. Other lines and
/// quoted names (`@"..."`), which neither the runtime IR nor the generated code uses, have none.
fn declared_symbol(line: &str) -> Option<&str> {
    let name = line.strip_prefix("declare ")?.split_once('@')?.1;
    if name.starts_with('"') {
        return None;
    }
    Some(&name[..name.find('(')?])
}

/// GD29: appends `declaration` unless `output` already declares the same symbol name,
/// regardless of `dllimport` attributes or handle/integer ABI type spelling.
pub(crate) fn push_declaration_if_missing(output: &mut String, declaration: &str) {
    let Some(symbol) = declared_symbol(declaration) else {
        if !output.contains(declaration) {
            let _ = writeln!(output, "{declaration}");
        }
        return;
    };
    if !output
        .lines()
        .any(|line| declared_symbol(line) == Some(symbol))
    {
        let _ = writeln!(output, "{declaration}");
    }
}

/// The symbols that `ir` declares more than once, in the order of their first declaration.
/// LLVM rejects a second `declare` of a name whatever its attributes are, so the generated code
/// and the runtime IR must not both declare an intrinsic such as `llvm.smin.i32` (D12).
pub fn duplicate_declarations(ir: &str) -> Vec<String> {
    let mut counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (position, symbol) in ir.lines().filter_map(declared_symbol).enumerate() {
        counts.entry(symbol).or_insert((position, 0)).1 += 1;
    }
    let mut repeated: Vec<_> = counts
        .into_iter()
        .filter(|(_, (_, count))| *count > 1)
        .collect();
    repeated.sort_by_key(|(_, (position, _))| *position);
    repeated
        .into_iter()
        .map(|(symbol, _)| symbol.to_owned())
        .collect()
}

fn repeats_a_declaration(ir: &str) -> bool {
    let mut declared = BTreeSet::new();
    !ir.lines()
        .filter_map(declared_symbol)
        .all(|symbol| declared.insert(symbol))
}

/// D16 / PR50: emits `@tz.rat.op{op}.b{bits}` (`op`: `0=add, 1=sub, 2=mul, 3=div`), combining a
/// zero-GCD inline register fast path (same-denominator `+-` and component bit-length-sum check
/// proving the unreduced result fits in `[-M_W, M_W] x [1, M_W]` via `llvm.ctlz`) with the Binary
/// GCD + Knuth pre-reduction slow path `@tsuzuri_rat64_op` / `@tsuzuri_rat128_op`.
fn emit_rational_fast_helper(sym: &str, bits: u16, op: u8) -> String {
    let min_val = format!("-{}", 1u128 << (bits - 1));
    let sum_thr = bits + 2; // bl(x) + bl(y) <= W - 2  <=>  ctlz(x) + ctlz(y) >= W + 2
    let prod_thr = bits + 1; // bl(x) + bl(y) <= W - 1  <=>  ctlz(x) + ctlz(y) >= W + 1
    let pair_ty = format!("{{ i{bits}, i{bits} }}");
    let ret_ty = format!("{{ {pair_ty}, i1 }}");
    let entry_allocas = if bits == 64 {
        "  %sn_slot = alloca i64, align 8\n  %sd_slot = alloca i64, align 8\n"
    } else {
        "  %sn_lo = alloca i64, align 8\n  %sn_hi = alloca i64, align 8\n  %sd_lo = alloca i64, align 8\n  %sd_hi = alloca i64, align 8\n"
    };
    let mut body = format!(
        "define internal {ret_ty} @{sym}({pair_ty} %a, {pair_ty} %b) nounwind alwaysinline {{\n\
         entry:\n\
         {entry_allocas}\
           %na = extractvalue {pair_ty} %a, 0\n\
           %da = extractvalue {pair_ty} %a, 1\n\
           %nb = extractvalue {pair_ty} %b, 0\n\
           %db = extractvalue {pair_ty} %b, 1\n"
    );
    if op == 0 || op == 1 {
        let intr = if op == 0 { "sadd" } else { "ssub" };
        let _ = write!(
            body,
            "  %same_d = icmp eq i{bits} %da, %db\n\
               br i1 %same_d, label %same_den, label %check_bits\n\
             same_den:\n\
               %sd_pair = call {{ i{bits}, i1 }} @llvm.{intr}.with.overflow.i{bits}(i{bits} %na, i{bits} %nb)\n\
               %sd_sum = extractvalue {{ i{bits}, i1 }} %sd_pair, 0\n\
               %sd_ovf = extractvalue {{ i{bits}, i1 }} %sd_pair, 1\n\
               %sd_not_min = icmp ne i{bits} %sd_sum, {min_val}\n\
               %sd_not_ovf = xor i1 %sd_ovf, true\n\
               %sd_ok = and i1 %sd_not_ovf, %sd_not_min\n\
               br i1 %sd_ok, label %same_fast, label %slow\n\
             same_fast:\n\
               %sf0 = insertvalue {pair_ty} undef, i{bits} %sd_sum, 0\n\
               %sf1 = insertvalue {pair_ty} %sf0, i{bits} %da, 1\n\
               %sfr0 = insertvalue {ret_ty} undef, {pair_ty} %sf1, 0\n\
               %sfr1 = insertvalue {ret_ty} %sfr0, i1 false, 1\n\
               ret {ret_ty} %sfr1\n\
             check_bits:\n"
        );
    }
    let _ = write!(
        body,
        "  %na_neg = icmp slt i{bits} %na, 0\n\
           %na_inv = sub i{bits} 0, %na\n\
           %abs_na = select i1 %na_neg, i{bits} %na_inv, i{bits} %na\n\
           %nb_neg = icmp slt i{bits} %nb, 0\n\
           %nb_inv = sub i{bits} 0, %nb\n\
           %abs_nb = select i1 %nb_neg, i{bits} %nb_inv, i{bits} %nb\n\
           %lz_a = call i{bits} @llvm.ctlz.i{bits}(i{bits} %abs_na, i1 false)\n\
           %lz_b = call i{bits} @llvm.ctlz.i{bits}(i{bits} %abs_nb, i1 false)\n\
           %lz_da = call i{bits} @llvm.ctlz.i{bits}(i{bits} %da, i1 false)\n\
           %lz_db = call i{bits} @llvm.ctlz.i{bits}(i{bits} %db, i1 false)\n"
    );
    match op {
        0 | 1 => {
            let _ = write!(
                body,
                "  %s1 = add i{bits} %lz_a, %lz_db\n\
                   %s2 = add i{bits} %lz_b, %lz_da\n\
                   %s3 = add i{bits} %lz_da, %lz_db\n\
                   %c1 = icmp uge i{bits} %s1, {sum_thr}\n\
                   %c2 = icmp uge i{bits} %s2, {sum_thr}\n\
                   %c3 = icmp uge i{bits} %s3, {prod_thr}\n\
                   %c12 = and i1 %c1, %c2\n\
                   %is_fast = and i1 %c12, %c3\n\
                   br i1 %is_fast, label %fast, label %slow\n\
                 fast:\n"
            );
        }
        2 => {
            let _ = write!(
                body,
                "  %s1 = add i{bits} %lz_a, %lz_b\n\
                   %s2 = add i{bits} %lz_da, %lz_db\n\
                   %c1 = icmp uge i{bits} %s1, {prod_thr}\n\
                   %c2 = icmp uge i{bits} %s2, {prod_thr}\n\
                   %is_fast = and i1 %c1, %c2\n\
                   br i1 %is_fast, label %fast, label %slow\n\
                 fast:\n"
            );
        }
        3 => {
            let _ = write!(
                body,
                "  %s1 = add i{bits} %lz_a, %lz_db\n\
                   %s2 = add i{bits} %lz_da, %lz_b\n\
                   %c1 = icmp uge i{bits} %s1, {prod_thr}\n\
                   %c2 = icmp uge i{bits} %s2, {prod_thr}\n\
                   %is_fast = and i1 %c1, %c2\n\
                   br i1 %is_fast, label %fast, label %slow\n\
                 fast:\n"
            );
        }
        _ => unreachable!(),
    }
    match op {
        0 | 1 => {
            let insn = if op == 0 { "add" } else { "sub" };
            let _ = write!(
                body,
                "  %t1 = mul i{bits} %na, %db\n\
                   %t2 = mul i{bits} %nb, %da\n\
                   %fn = {insn} i{bits} %t1, %t2\n\
                   %fd = mul i{bits} %da, %db\n"
            );
        }
        2 => {
            let _ = write!(
                body,
                "  %fn = mul i{bits} %na, %nb\n\
                   %fd = mul i{bits} %da, %db\n"
            );
        }
        3 => {
            let _ = write!(
                body,
                "  %p_num = mul i{bits} %na, %db\n\
                   %n_num = sub i{bits} 0, %p_num\n\
                   %fn = select i1 %nb_neg, i{bits} %n_num, i{bits} %p_num\n\
                   %fd = mul i{bits} %da, %abs_nb\n"
            );
        }
        _ => unreachable!(),
    }
    let _ = write!(
        body,
        "  %fp0 = insertvalue {pair_ty} undef, i{bits} %fn, 0\n\
           %fp1 = insertvalue {pair_ty} %fp0, i{bits} %fd, 1\n\
           %fr0 = insertvalue {ret_ty} undef, {pair_ty} %fp1, 0\n\
           %fr1 = insertvalue {ret_ty} %fr0, i1 false, 1\n\
           ret {ret_ty} %fr1\n\
         slow:\n"
    );
    if bits == 64 {
        let _ = write!(
            body,
            "  %st = call i32 @tsuzuri_rat64_op(ptr %sn_slot, ptr %sd_slot, i64 %na, i64 %da, i64 %nb, i64 %db, i32 {op})\n\
               %sn = load i64, ptr %sn_slot\n\
               %sd = load i64, ptr %sd_slot\n"
        );
    } else {
        let _ = write!(
            body,
            "  %alo = trunc i128 %na to i64\n\
               %ash = lshr i128 %na, 64\n\
               %ahi = trunc i128 %ash to i64\n\
               %dalo = trunc i128 %da to i64\n\
               %dash = lshr i128 %da, 64\n\
               %dahi = trunc i128 %dash to i64\n\
               %blo = trunc i128 %nb to i64\n\
               %bsh = lshr i128 %nb, 64\n\
               %bhi = trunc i128 %bsh to i64\n\
               %dblo = trunc i128 %db to i64\n\
               %dbsh = lshr i128 %db, 64\n\
               %dbhi = trunc i128 %dbsh to i64\n\
               %st = call i32 @tsuzuri_rat128_op(ptr %sn_lo, ptr %sn_hi, ptr %sd_lo, ptr %sd_hi, i64 %alo, i64 %ahi, i64 %dalo, i64 %dahi, i64 %blo, i64 %bhi, i64 %dblo, i64 %dbhi, i32 {op})\n\
               %rn_lo64 = load i64, ptr %sn_lo\n\
               %rn_hi64 = load i64, ptr %sn_hi\n\
               %rn_lo = zext i64 %rn_lo64 to i128\n\
               %rn_hie = zext i64 %rn_hi64 to i128\n\
               %rn_hi = shl i128 %rn_hie, 64\n\
               %sn = or i128 %rn_hi, %rn_lo\n\
               %rd_lo64 = load i64, ptr %sd_lo\n\
               %rd_hi64 = load i64, ptr %sd_hi\n\
               %rd_lo = zext i64 %rd_lo64 to i128\n\
               %rd_hie = zext i64 %rd_hi64 to i128\n\
               %rd_hi = shl i128 %rd_hie, 64\n\
               %sd = or i128 %rd_hi, %rd_lo\n"
        );
    }
    let _ = write!(
        body,
        "  %sovf = icmp ne i32 %st, 0\n\
           %sp0 = insertvalue {pair_ty} undef, i{bits} %sn, 0\n\
           %sp1 = insertvalue {pair_ty} %sp0, i{bits} %sd, 1\n\
           %sr0 = insertvalue {ret_ty} undef, {pair_ty} %sp1, 0\n\
           %sr1 = insertvalue {ret_ty} %sr0, i1 %sovf, 1\n\
           ret {ret_ty} %sr1\n\
         }}\n\n"
    );
    let mut decls = format!("declare i{bits} @llvm.ctlz.i{bits}(i{bits}, i1)\n");
    if op == 0 {
        let _ = writeln!(
            decls,
            "declare {{ i{bits}, i1 }} @llvm.sadd.with.overflow.i{bits}(i{bits}, i{bits})"
        );
    } else if op == 1 {
        let _ = writeln!(
            decls,
            "declare {{ i{bits}, i1 }} @llvm.ssub.with.overflow.i{bits}(i{bits}, i{bits})"
        );
    }
    format!("{decls}{body}")
}

/// Keeps the first `declare` of each symbol. The generated code writes its declarations before
/// the runtime IR is appended, so an intrinsic that both declare, such as `llvm.smin.i32`, stays
/// as the generated code declared it and the runtime's copy, which only adds an attribute group
/// that LLVM gives the intrinsic by name anyway, is dropped (D12). IR without a repeated
/// declaration is returned as it is, byte for byte.
fn unique_declarations(ir: String) -> String {
    if !repeats_a_declaration(&ir) {
        return ir;
    }
    let mut declared = BTreeSet::new();
    ir.split_inclusive('\n')
        .filter(|line| declared_symbol(line).is_none_or(|symbol| declared.insert(symbol)))
        .collect()
}

/// `ir` with each line ending in `\n` and without the `declare` lines whose symbol a line above declares already: the
/// math runtime declares intrinsics that the program may have declared. The text is searched for `declare `, and a text
/// without a repeat that ends its lines in `\n` comes back as it is (PB22).
fn without_repeated_declarations(mut ir: String) -> String {
    let symbol = |line: &str| {
        line.split_once('@')
            .unwrap()
            .1
            .split('(')
            .next()
            .unwrap()
            .to_owned()
    };
    if !ir.ends_with('\n') || ir.contains('\r') {
        let mut declarations = BTreeSet::new();
        let mut output = ir
            .lines()
            .filter(|line| !line.starts_with("declare ") || declarations.insert(symbol(line)))
            .collect::<Vec<_>>()
            .join("\n");
        output.push('\n');
        return output;
    }
    let mut declarations = BTreeSet::new();
    let mut repeats = Vec::new();
    for (at, _) in ir.match_indices("declare ") {
        if at > 0 && ir.as_bytes()[at - 1] != b'\n' {
            continue;
        }
        let end = at + ir[at..].find('\n').expect("the text ends its lines") + 1;
        if !declarations.insert(symbol(&ir[at..end - 1])) {
            repeats.push(at..end);
        }
    }
    for repeat in repeats.into_iter().rev() {
        ir.replace_range(repeat, "");
    }
    ir
}

/// Every implicit copy that the code makes is in `copies::sites`, which W1006 and PM07 rely on.
#[cfg(debug_assertions)]
fn check_copy_inventory(
    module: &CheckedModule,
    emitted: &BTreeSet<(usize, Option<usize>, usize, usize)>,
) {
    if emitted.is_empty() {
        return;
    }
    let listed: BTreeSet<_> = crate::copies::sites(module)
        .into_iter()
        .map(|site| {
            (
                site.function,
                site.span.source,
                site.span.start,
                site.span.end,
            )
        })
        .collect();
    let missing: Vec<_> = emitted
        .difference(&listed)
        .map(|(function, source, start, end)| {
            format!(
                "implicit clone at {source:?}:{start}..{end} in {} is missing from copies::sites",
                module.functions[*function].qualified_name()
            )
        })
        .collect();
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

fn validate_lowering(module: &CheckedModule) -> Result<(), Diagnostic> {
    let check = |ty: &Type, span| {
        if ty.contains_error() || ty.contains_constructor() {
            Err(Diagnostic::of(
                DiagnosticKind::InternalUnlowerableIr,
                "internal compiler error: erroneous or unsaturated typed IR cannot be lowered",
                span,
            ))
        } else {
            Ok(())
        }
    };
    for record in &module.records {
        for (_, ty) in &record.fields {
            check(ty, record.span)?;
        }
    }
    for union in &module.unions {
        for ty in union.cases.iter().filter_map(|(_, ty)| ty.as_ref()) {
            check(ty, union.span)?;
        }
    }
    for function in &module.functions {
        for ty in function
            .signature
            .parameters
            .iter()
            .chain([&function.signature.result])
        {
            check(ty, function.span)?;
        }
        let mut pending = vec![&function.body];
        while let Some(expression) = pending.pop() {
            check(&expression.ty, expression.span)?;
            if matches!(expression.kind, TypedExprKind::Error) {
                check(&Type::Error, expression.span)?;
            }
            pending.extend(expression.children());
        }
    }
    Ok(())
}

pub fn header(module: &CheckedModule) -> String {
    header_full(module, false, Allocator::System)
}

/// Whether a function of the program calls itself again through direct calls, so its stack can overflow.
pub fn has_recursion(ir: &str) -> bool {
    host_abi::has_recursion(ir)
}

/// The C header; with `trap_return` also the `tsuzuri_try_<name>` prototypes of `--trap-mode return`.
pub fn header_with(module: &CheckedModule, trap_return: bool) -> String {
    header_full(module, trap_return, Allocator::System)
}

/// The C header of a build with `allocator`: `--allocator host` adds the prototypes of the
/// functions the host defines, and `--allocator counting` the statistics function (F13).
pub fn header_with_allocator(module: &CheckedModule, allocator: Allocator) -> String {
    header_full(module, false, allocator)
}

fn header_full(module: &CheckedModule, trap_return: bool, allocator: Allocator) -> String {
    let has_c_layout = host_abi::has_c_layout_records(module);
    let mut output = String::from(
        "/* Generated by Tsuzuri. bool uses int32_t. Narrow integers use normalized 32-bit ABI values. */\n",
    );
    if has_c_layout {
        output.push_str(
            "/* Records marked @c_layout use exact C field types, alignment and padding. */\n",
        );
    }
    output.push_str("#pragma once\n#include <stdint.h>\n");
    if has_c_layout {
        output.push_str("#include <stddef.h>\n");
    }
    output.push_str("\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n\n");
    // The same bytes in every header that names one of them, so several libraries' headers can be
    // included together (`common_declarations`); a header of scalars alone stays without them.
    if host_abi::uses_host_abi(module) || trap_return {
        output.push_str(&host_abi::common_declarations());
    }
    output.push_str(&host_abi::handle_typedefs(module));
    output.push_str(&host_abi::header_types(module));
    if io_entry(module) || main_entry(module) {
        output.push_str("int32_t tsuzuri_main(void);\n");
    }
    output.push_str(&imports::header(module));
    for function in &module.functions {
        if !function.exported {
            continue;
        }
        let parameters = host_abi::c_parameters(function, module);
        let viewed_result = crate::abi::c_view(&function.signature.result, &module.types());
        let _ = writeln!(
            output,
            "{} tz_{}({parameters});",
            if crate::abi::out_result(&viewed_result) {
                "void".into()
            } else {
                c_type(&viewed_result)
            },
            function.name
        );
        if trap_return {
            let _ = writeln!(output, "{}", host_abi::try_prototype(function, module));
        }
    }
    match allocator {
        Allocator::System | Allocator::Small => {}
        Allocator::Host => output.push_str(host_abi::HOST_ALLOCATOR_PROTOTYPES),
        Allocator::Counting => output.push_str(host_abi::ALLOCATION_STATS_PROTOTYPE),
    }
    output.push_str("\n#ifdef __cplusplus\n}\n#endif\n");
    output
}

/// Direct structured section emission for `emit_units` (PB10 Phase 2): returns `[preamble, fn_0, ..., postamble]`
/// without concatenating into a single string when `Drain::InRequestOrder` succeeds and no duplicate declarations
/// or wide SIMD vector fixups apply.
#[allow(clippy::too_many_arguments)]
fn emit_program_sections_direct(
    module: &CheckedModule,
    entry: Entry,
    wasm: bool,
    tests: Option<&[usize]>,
    debug_output: bool,
    instrumentation: Instrumentation<'_>,
    concurrency: ConcurrencyTraits,
    stats: &mut SpecializationStats,
) -> Result<Option<(Vec<String>, crate::runtime_cache::RuntimeSymbols)>, Diagnostic> {
    // Apply the same builder lowering to structured-section codegen-unit emission as
    // `emit_program_tracked_with_reachability`.
    let (inlined_module, tail_groups) = lower_std_builders(module, instrumentation, wasm);
    let module = inlined_module.as_ref();
    let mut sections = Vec::new();
    let (_, _, syms, _, _) = emit_program_in_sections(
        module,
        entry,
        wasm,
        tests,
        debug_output,
        instrumentation,
        concurrency,
        Drain::InRequestOrder,
        tail_groups.as_deref(),
        stats,
        Some(&mut sections),
    )?;
    let Some(runtime_symbols) = syms else {
        return Ok(None);
    };
    if stats.exhausted || sections.is_empty() {
        return Ok(None);
    }
    let mut declared = BTreeSet::new();
    for section in &sections {
        if simd::has_wide_vectors(section) {
            return Ok(None);
        }
        for sym in section.lines().filter_map(declared_symbol) {
            if !declared.insert(sym) {
                return Ok(None);
            }
        }
    }
    LAST_SPECIALIZATION_REFUSALS.set(stats.refusals.len());
    Ok(Some((sections, runtime_symbols)))
}
/// Minimum number of emitted functions before spawning parallel `emit` workers (PB10 D3).
const MIN_PARALLEL_EMIT_FUNCTIONS: usize = 64;

thread_local! {
    static NO_UNROLL_HINTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static LAST_SPECIALIZATION_REFUSALS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn take_specialization_refusals() -> usize {
    LAST_SPECIALIZATION_REFUSALS.replace(0)
}

pub(crate) fn specialization_refusal_notice(count: usize) -> String {
    format!(
        "callback specialization budget refused {count} calls, which keep closure calls; run 'tsuzuri check --report specialization' for the list"
    )
}

/// While it is alive, IR emission on this thread writes no `llvm.loop.unroll.enable` (F16). The
/// driver enters it for a build whose loops LLVM does not unroll on request (the counters of a
/// profile) or reports at link time, where no Clang flag reaches (`--lto thin`, bitcode).
#[must_use = "the hints are withheld only while the scope is alive"]
pub struct NoUnrollHints(bool);

impl NoUnrollHints {
    pub fn enter() -> Self {
        Self(NO_UNROLL_HINTS.replace(true))
    }
}

impl Drop for NoUnrollHints {
    fn drop(&mut self) {
        NO_UNROLL_HINTS.set(self.0);
    }
}

enum DeferredOp {
    Placeholder,
    TrapSite(Span, Option<TrapKind>),
    TrapBranchWeights,
    LoopUnroll,
    DefNamed { prefix: &'static str, rhs: String },
    Static(usize),
    Tbaa(String),
    Nonnull,
    Metadata(String),
    Specialization(call_specialization::Specialization),
}

#[derive(Default)]
struct DeferredGlobals {
    ops: Vec<DeferredOp>,
    local_statics: BTreeSet<usize>,
    local_tbaa: BTreeMap<String, u32>,
    local_nonnull: Option<u32>,
    local_trap_branch_weights: Option<u32>,
}

impl DeferredGlobals {
    fn push(&mut self, op: DeferredOp) -> u32 {
        let slot = u32::try_from(self.ops.len()).expect("deferred globals per function fit in u32");
        self.ops.push(op);
        slot
    }

    fn reserve(&mut self) -> u32 {
        self.push(DeferredOp::Placeholder)
    }

    fn set(&mut self, slot: u32, op: DeferredOp) {
        self.ops[slot as usize] = op;
    }
}

struct WorkerGlobalsTemplate {
    spawns: bool,
    scheduler: bool,
    waits: bool,
    tzroutine: bool,
    blocking_externs: bool,
    wasm: bool,
    wasm_limited_heap: bool,
    wasm_simd128: bool,
    memory64: bool,
    traps: bool,
    cpu_dispatch: bool,
    multiversion: bool,
    closure_inlining: bool,
    f16: F16Path,
    user_drops: std::sync::Arc<BTreeMap<Type, usize>>,
    emitted_vtables: std::sync::Arc<Vec<EmittedVtable>>,
    guard_callbacks_after_main: bool,
    main_thread: std::sync::Arc<BTreeSet<usize>>,
    coverage: Option<crate::coverage::CoveragePlan>,
    seed: Option<u64>,
    recursive_functions: std::sync::Arc<[bool]>,
    entry_facts: std::sync::Arc<crate::ranges::EntryTable>,
    tail_calls: bool,
    tail_groups: std::sync::Arc<[usize]>,
    tail_reusable_byval: std::sync::Arc<BTreeSet<(usize, usize)>>,
    wasm_noinline: std::sync::Arc<[bool]>,
    range_flags: RangeFlags,
    drop_plan: DropPlanMode,
    tag_facts: TagFacts,
    consuming_calls: bool,
    conventions: inplace::Conventions,
    strings: StringForm,
    unroll_hints: bool,
    function_names: std::sync::Arc<[String]>,
    static_serials: std::sync::Arc<BTreeMap<usize, usize>>,
}

impl WorkerGlobalsTemplate {
    fn instantiate(&self) -> Globals {
        Globals {
            spawns: self.spawns,
            scheduler: self.scheduler,
            waits: self.waits,
            tzroutine: self.tzroutine,
            blocking_externs: self.blocking_externs,
            wasm: self.wasm,
            wasm_limited_heap: self.wasm_limited_heap,
            wasm_simd128: self.wasm_simd128,
            memory64: self.memory64,
            traps: self.traps.then(traps::Marks::default),
            cpu_dispatch: self.cpu_dispatch,
            multiversion: self.multiversion,
            closure_inlining: self.closure_inlining,
            f16: self.f16,
            user_drops: std::sync::Arc::clone(&self.user_drops),
            emitted_vtables: std::sync::Arc::clone(&self.emitted_vtables),
            guard_callbacks_after_main: self.guard_callbacks_after_main,
            main_thread: std::sync::Arc::clone(&self.main_thread),
            coverage: self.coverage.clone(),
            seed: self.seed,
            recursive_functions: std::sync::Arc::clone(&self.recursive_functions),
            entry_facts: std::sync::Arc::clone(&self.entry_facts),
            tail_calls: self.tail_calls,
            tail_groups: std::sync::Arc::clone(&self.tail_groups),
            tail_reusable_byval: std::sync::Arc::clone(&self.tail_reusable_byval),
            wasm_noinline: std::sync::Arc::clone(&self.wasm_noinline),
            range_flags: self.range_flags,
            drop_plan: self.drop_plan,
            tag_facts: self.tag_facts,
            consuming_calls: self.consuming_calls,
            conventions: std::sync::Arc::clone(&self.conventions),
            strings: self.strings,
            unroll_hints: self.unroll_hints,
            function_names: std::sync::Arc::clone(&self.function_names),
            static_serials: std::sync::Arc::clone(&self.static_serials),
            deferred: Some(DeferredGlobals::default()),
            ..Globals::default()
        }
    }
}

struct WorkerFunctionChunk {
    text: String,
    builtins: Builtins,
    intrinsics: BTreeSet<String>,
    ops: Vec<DeferredOp>,
    recursive_types: BTreeSet<Type>,
    shared_types: BTreeSet<(Type, bool)>,
    anchor_types: BTreeSet<Type>,
    closure_wrappers: BTreeSet<usize>,
    callbacks: BTreeSet<usize>,
    objc_blocks: BTreeSet<usize>,
    data_symbols: BTreeMap<String, Span>,
    weak_checked_symbols: BTreeSet<String>,
    main_thread_checked: bool,
    refusals: Vec<Refusal>,
    #[cfg(debug_assertions)]
    emitted_copies: BTreeSet<(usize, Option<usize>, usize, usize)>,
}

enum WorkerFunctionResult {
    Sequential,
    Chunk(Box<WorkerFunctionChunk>),
}

#[allow(clippy::too_many_arguments)]
fn emit_one_function(
    module: &CheckedModule,
    wasm: bool,
    id: usize,
    drain: Drain,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
    output: &mut String,
) {
    let function = &module.functions[id];
    let start = output.len();
    let emitter = FunctionEmitter::new(
        module,
        function,
        id,
        builtins,
        intrinsics,
        globals,
        specializations,
    );
    output.push_str(&emitter.emit());
    if function.exported {
        let wrapper = if host_abi::extended(function)
            || (!wasm && host_abi::has_handle_parameter(function))
        {
            host_abi::wrapper(
                module,
                function,
                id,
                host_abi::WrapperKind::Export,
                builtins,
                intrinsics,
                globals,
                specializations,
            )
        } else {
            let wrapper = export_wrapper(function, globals.function_name(id), module);
            // M09: the host chooses the thread that calls an export.
            if globals.main_thread.contains(&id) {
                globals.main_thread_checked = true;
                wrapper.replacen(
                    "entry:\n",
                    &format!("entry:\n{}", mainthread::MAIN_THREAD_CHECK_CALL),
                    1,
                )
            } else {
                wrapper
            }
        };
        output.push_str(&debug::wrapper(
            wrapper,
            module,
            function,
            id,
            &format!("@tz_{}", function.name),
            globals,
        ));
    }
    if let Some(marks) = &mut globals.traps {
        marks.source(&output[start..], function);
    }
    if drain == Drain::DepthFirst {
        call_specialization::emit_workers(
            module,
            builtins,
            intrinsics,
            globals,
            specializations,
            drain,
            output,
        );
    }
}

fn emit_function_worker(
    module: &CheckedModule,
    wasm: bool,
    id: usize,
    template_globals: &WorkerGlobalsTemplate,
    template_specs: &Specializations,
) -> WorkerFunctionResult {
    let function = &module.functions[id];
    let mut builtins = Builtins::new();
    let mut intrinsics = BTreeSet::new();
    let mut globals = template_globals.instantiate();
    let mut specializations = template_specs.worker_clone();
    let mut text = String::new();
    let emitter = FunctionEmitter::new(
        module,
        function,
        id,
        &mut builtins,
        &mut intrinsics,
        &mut globals,
        &mut specializations,
    );
    text.push_str(&emitter.emit());
    if function.exported {
        let wrapper = if host_abi::extended(function)
            || (!wasm && host_abi::has_handle_parameter(function))
        {
            host_abi::wrapper(
                module,
                function,
                id,
                host_abi::WrapperKind::Export,
                &mut builtins,
                &mut intrinsics,
                &mut globals,
                &mut specializations,
            )
        } else {
            let wrapper = export_wrapper(function, globals.function_name(id), module);
            if globals.main_thread.contains(&id) {
                globals.main_thread_checked = true;
                wrapper.replacen(
                    "entry:\n",
                    &format!("entry:\n{}", mainthread::MAIN_THREAD_CHECK_CALL),
                    1,
                )
            } else {
                wrapper
            }
        };
        text.push_str(&wrapper);
    }
    if globals.parallel_kernels > 0 || globals.objc.touched() || globals.com.is_used() {
        return WorkerFunctionResult::Sequential;
    }
    WorkerFunctionResult::Chunk(Box::new(WorkerFunctionChunk {
        text,
        builtins,
        intrinsics,
        ops: globals.deferred.take().map_or_else(Vec::new, |d| d.ops),
        recursive_types: globals.recursive_types,
        shared_types: globals.shared_types,
        anchor_types: globals.anchor_types,
        closure_wrappers: globals.closure_wrappers,
        callbacks: globals.callbacks,
        objc_blocks: globals.objc_blocks,
        data_symbols: globals.data_symbols,
        weak_checked_symbols: globals.weak_checked_symbols,
        main_thread_checked: globals.main_thread_checked,
        refusals: specializations.refusals,
        #[cfg(debug_assertions)]
        emitted_copies: globals.emitted_copies,
    }))
}

fn substitute_placeholders(text: &str, resolved: &[usize]) -> String {
    if resolved.is_empty() || !text.as_bytes().contains(&0x1f) {
        return text.to_owned();
    }
    let mut output = String::with_capacity(text.len() + 16);
    substitute_placeholders_into(text, resolved, &mut output);
    output
}

fn substitute_placeholders_into(text: &str, resolved: &[usize], output: &mut String) {
    if resolved.is_empty() || !text.as_bytes().contains(&0x1f) {
        output.push_str(text);
        return;
    }
    let bytes = text.as_bytes();
    let mut cursor = 0usize;
    while let Some(rel) = bytes[cursor..].iter().position(|&b| b == 0x1f) {
        let marker_start = cursor + rel;
        output.push_str(&text[cursor..marker_start]);
        let digits_start = marker_start + 1;
        let rel_end = bytes[digits_start..]
            .iter()
            .position(|&b| b == 0x1f)
            .expect("balanced deferred placeholder");
        let slot: usize = text[digits_start..digits_start + rel_end]
            .parse()
            .expect("numeric deferred slot");
        let _ = write!(output, "{}", resolved[slot]);
        cursor = digits_start + rel_end + 1;
    }
    output.push_str(&text[cursor..]);
}

#[allow(clippy::too_many_arguments)]
fn merge_worker_chunk(
    module: &CheckedModule,
    id: usize,
    mut chunk: WorkerFunctionChunk,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
    output: &mut String,
) -> bool {
    let mut resolved = vec![0usize; chunk.ops.len()];
    for (slot, op) in chunk.ops.into_iter().enumerate() {
        match op {
            DeferredOp::Placeholder => unreachable!("reserved placeholder was not filled"),
            DeferredOp::TrapSite(span, kind) => {
                let marks = globals
                    .traps
                    .as_mut()
                    .expect("trap site recorded when traps enabled");
                let meta_id = globals.next_metadata;
                globals.next_metadata += 1;
                marks.instructions.insert(meta_id, (span, kind));
                globals.definitions.push(format!("!{meta_id} = !{{i32 0}}"));
                resolved[slot] = meta_id;
            }
            DeferredOp::TrapBranchWeights => {
                resolved[slot] = facts::concrete_trap_branch_weights(globals);
            }
            DeferredOp::LoopUnroll => {
                let meta_id = globals.next_metadata;
                globals.next_metadata += 2;
                globals.definitions.push(format!(
                    "!{meta_id} = distinct !{{!{meta_id}, !{}}}\n!{} = !{{!\"llvm.loop.unroll.enable\"}}",
                    meta_id + 1,
                    meta_id + 1
                ));
                resolved[slot] = meta_id;
            }
            DeferredOp::DefNamed { prefix, rhs } => {
                let def_index = globals.definitions.len();
                globals
                    .definitions
                    .push(format!("{prefix}{def_index} = {rhs}"));
                resolved[slot] = def_index;
            }
            DeferredOp::Static(static_id) => {
                if globals.statics.insert(static_id)
                    && let Some(definition) = static_definition(
                        globals.static_serial(static_id),
                        &module.statics[&static_id].value,
                        module,
                        globals.wasm,
                    )
                {
                    globals.definitions.push(definition);
                }
            }
            DeferredOp::Tbaa(storage) => {
                resolved[slot] = facts::concrete_tbaa(globals, &storage);
            }
            DeferredOp::Nonnull => {
                resolved[slot] = facts::concrete_nonnull(globals);
            }
            DeferredOp::Metadata(template) => {
                let meta_id = globals.next_metadata;
                globals.next_metadata += 1;
                resolved[slot] = meta_id;
                let rendered = substitute_placeholders(&template, &resolved);
                globals.definitions.push(format!("!{meta_id} = {rendered}"));
            }
            DeferredOp::Specialization(spec) => {
                let Some(spec_id) = specializations.request(spec) else {
                    return false;
                };
                resolved[slot] = spec_id;
            }
        }
    }
    for (instance, ty) in chunk.builtins {
        builtins.insert(instance, ty);
    }
    intrinsics.append(&mut chunk.intrinsics);
    globals.recursive_types.append(&mut chunk.recursive_types);
    globals.shared_types.append(&mut chunk.shared_types);
    globals.anchor_types.append(&mut chunk.anchor_types);
    globals.closure_wrappers.append(&mut chunk.closure_wrappers);
    globals.callbacks.append(&mut chunk.callbacks);
    globals.objc_blocks.append(&mut chunk.objc_blocks);
    for (symbol, span) in chunk.data_symbols {
        globals.data_symbols.entry(symbol).or_insert(span);
    }
    globals
        .weak_checked_symbols
        .append(&mut chunk.weak_checked_symbols);
    globals.main_thread_checked |= chunk.main_thread_checked;
    specializations.refusals.extend(chunk.refusals);
    #[cfg(debug_assertions)]
    globals.emitted_copies.append(&mut chunk.emitted_copies);

    let start = output.len();
    substitute_placeholders_into(&chunk.text, &resolved, output);
    if let Some(marks) = &mut globals.traps {
        marks.source(&output[start..], &module.functions[id]);
    }
    true
}

struct Globals {
    /// The program can start a tzroutine (TZ02).
    spawns: bool,
    /// Code of this native program can run on a tzroutine of the scheduler: it spawns, or it
    /// calls `Parallel.*`, whose chunks run on helper tzroutines (the `spawning` of `emit`).
    /// `ObjC.pool` keeps the thread only then (M10 D1).
    scheduler: bool,
    /// The program can start a tzroutine or wait for a `Channel` (`waits`, TZ03).
    waits: bool,
    /// The program uses the waits of the tzroutine runtime (`uses_tzroutine`, TZ06):
    /// `Mutex.with_lock` takes the runtime's lock.
    tzroutine: bool,
    /// Native extern calls bracket with `tsuzuri_tz_blocking_enter`/`_exit` (TZ08, W16).
    blocking_externs: bool,
    definitions: Vec<String>,
    next_metadata: usize,
    facts: facts::Metadata,
    wasm: bool,
    wasm_limited_heap: bool,
    /// A WebAssembly build with `--wasm-feature simd128`: `Simd.to_bitmask` of 32 lanes uses `i8x16.bitmask` (F19).
    wasm_simd128: bool,
    memory64: bool,
    traps: Option<traps::Marks>,
    debug: Option<debug::DebugContext>,
    cpu_dispatch: bool,
    multiversion: bool,
    closure_inlining: bool,
    f16: F16Path,
    parallel_kernels: usize,
    recursive_types: BTreeSet<Type>,
    /// The values of the deferred shared blocks that the program drops, with whether they
    /// count atomically (C10).
    shared_types: BTreeSet<(Type, bool)>,
    /// W23: anchored value types whose `@tz.anchor.type.*` and `@tz.anchor.drop.*` helpers are emitted.
    anchor_types: BTreeSet<Type>,
    /// PB33: function IDs whose closure adapters (`@tz.apply.*`, `@tz.env.*`, `@tz.desc.*`) are referenced.
    closure_wrappers: BTreeSet<usize>,
    /// PR23: whether `Vec.push` or `Vec.push_mut` was emitted and needs the shared `@tz.vec.grow_one`
    /// `cold noinline` slow-path helper.
    vec_grow_one: bool,
    /// D24: whether `Bytes.copy_within_repeat` or `Bytes.extend_repeat_within` was emitted and needs
    /// `@tz.bytes.repeat_copy`.
    bytes_repeat_copy: bool,
    /// The user drop of each Drop type's `codegen_identity`, `identity_drops` (A29).
    user_drops: std::sync::Arc<BTreeMap<Type, usize>>,
    /// PR53: the emitted vtables in deterministic `(key, canonical_type)` order, shared between
    /// `emit_dyn_tables` and closed-world `dyn_dispatch` devirtualization.
    emitted_vtables: std::sync::Arc<Vec<EmittedVtable>>,
    /// User functions the program hands to the host as C function pointers.
    callbacks: BTreeSet<usize>,
    /// M04: user functions the program wraps in `ObjC.block`.
    objc_blocks: BTreeSet<usize>,
    /// M06: C global data symbols read or addressed by the emitted code, with their first declaration span.
    data_symbols: BTreeMap<String, Span>,
    /// M17: explicit function symbols checked against `null` for `@weak` calls.
    weak_checked_symbols: BTreeSet<String>,
    /// M01: the Objective-C class and selector references and runtime calls of the emitted code.
    objc: objc::ObjcGlobals,
    /// W25: the COM IID / CLSID constants and `ole32` helpers of the emitted code.
    com: com::ComGlobals,
    /// W12: whether native `Entry::Console` callback wrappers check `@tz.main.done`.
    guard_callbacks_after_main: bool,
    /// M09: the functions with the effect `main_thread`, whose wrappers check the calling thread.
    main_thread: std::sync::Arc<BTreeSet<usize>>,
    /// M09: a wrapper calls `@tz.main_thread.check`, so the program defines it.
    main_thread_checked: bool,
    /// The regions that `tsuzuri test --coverage` counts (G18 Phase 2).
    coverage: Option<crate::coverage::CoveragePlan>,
    /// The property-test seed of `tsuzuri test --seed` (G18 Phase 3).
    seed: Option<u64>,
    /// The implicit copies emitted in function bodies, as (function, source, start, end) (A15).
    #[cfg(debug_assertions)]
    emitted_copies: BTreeSet<(usize, Option<usize>, usize, usize)>,
    /// The static data that a body already refers to, by constant (D11 Phase 2): each is defined
    /// once, at its first use.
    statics: BTreeSet<usize>,
    recursive_functions: std::sync::Arc<[bool]>,
    /// PR72: entry facts proven across lambda capture and closed-function call sites.
    entry_facts: std::sync::Arc<crate::ranges::EntryTable>,
    /// Whether a call that the language guarantees to be a tail call is a `musttail` call (PM09).
    tail_calls: bool,
    /// The group of each function for guaranteed tail calls, `escape::tail_groups`; empty unless
    /// `tail_calls`.
    tail_groups: std::sync::Arc<[usize]>,
    /// GA59: `(function_id, param_index)` pairs whose PR20 promoted `Copy` parameter drops
    /// `readonly nocapture` so mutually recursive `musttail` calls can reuse `%arg{index}`.
    tail_reusable_byval: std::sync::Arc<BTreeSet<(usize, usize)>>,
    /// PB14: large non-trivial functions called from a mega-caller on WebAssembly, marked `noinline`
    /// so `LastCallToStaticBonus` does not merge hundreds of thousands of basic blocks into one
    /// structured-CFG `MachineFunction` (`WebAssemblyFixIrreducibleControlFlow` is cubic in size).
    wasm_noinline: std::sync::Arc<[bool]>,
    /// What the emitter writes where a range proof shows that an integer `+ - *` cannot overflow (PR02).
    range_flags: RangeFlags,
    /// What the emitter writes where the plan of a body shows that a local has moved (PR62).
    drop_plan: DropPlanMode,
    /// What the emitter writes for the range of an integer-stored union tag (PR67).
    tag_facts: TagFacts,
    /// Whether a call consumes the function value of a place at its last use (PR65): no value of the
    /// program shows when it is dropped or how many owners it has (`io_direct::watches`).
    consuming_calls: bool,
    /// Which parameters of each function come back where its caller has them (PR64).
    conventions: inplace::Conventions,
    /// The form of the strings that the program makes (PM03).
    strings: StringForm,
    /// The sites of the integer overflow report, while an `overflow::Scope` is alive (A23).
    overflow: Option<overflow_emit::Report>,
    /// Whether a loop may get `llvm.loop.unroll.enable` (F16): not under `NoUnrollHints`.
    unroll_hints: bool,
    /// PB28: deterministic emission names for reached functions (normalizing generated serials
    /// against reachability visit order so unreached dependency bodies never shift IR names).
    function_names: std::sync::Arc<[String]>,
    /// PB28: deterministic `@tz.static.<serial>` numbers assigned in reachability visit order.
    static_serials: std::sync::Arc<BTreeMap<usize, usize>>,
    /// PR43: lazily computed effect summaries for `Array.map -> Array.fold` fusion.
    /// PB10: worker-local deferred numbering when emitting functions in parallel.
    deferred: Option<DeferredGlobals>,
}

impl Globals {
    pub(super) fn function_name(&self, id: usize) -> &str {
        self.function_names[id].as_str()
    }

    pub(super) fn static_serial(&self, id: usize) -> usize {
        self.static_serials.get(&id).copied().unwrap_or(id)
    }

    pub(in crate::llvm) fn is_tail_reusable_byval(&self, function: usize, param: usize) -> bool {
        self.tail_reusable_byval.contains(&(function, param))
    }

    fn worker_template(&self) -> WorkerGlobalsTemplate {
        WorkerGlobalsTemplate {
            spawns: self.spawns,
            scheduler: self.scheduler,
            waits: self.waits,
            tzroutine: self.tzroutine,
            blocking_externs: self.blocking_externs,
            wasm: self.wasm,
            wasm_limited_heap: self.wasm_limited_heap,
            wasm_simd128: self.wasm_simd128,
            memory64: self.memory64,
            traps: self.traps.is_some(),
            cpu_dispatch: self.cpu_dispatch,
            multiversion: self.multiversion,
            closure_inlining: self.closure_inlining,
            f16: self.f16,
            user_drops: std::sync::Arc::clone(&self.user_drops),
            emitted_vtables: std::sync::Arc::clone(&self.emitted_vtables),
            guard_callbacks_after_main: self.guard_callbacks_after_main,
            main_thread: std::sync::Arc::clone(&self.main_thread),
            coverage: self.coverage.clone(),
            seed: self.seed,
            recursive_functions: std::sync::Arc::clone(&self.recursive_functions),
            entry_facts: std::sync::Arc::clone(&self.entry_facts),
            tail_calls: self.tail_calls,
            tail_groups: std::sync::Arc::clone(&self.tail_groups),
            tail_reusable_byval: std::sync::Arc::clone(&self.tail_reusable_byval),
            wasm_noinline: std::sync::Arc::clone(&self.wasm_noinline),
            range_flags: self.range_flags,
            drop_plan: self.drop_plan,
            tag_facts: self.tag_facts,
            consuming_calls: self.consuming_calls,
            conventions: std::sync::Arc::clone(&self.conventions),
            strings: self.strings,
            unroll_hints: self.unroll_hints,
            function_names: std::sync::Arc::clone(&self.function_names),
            static_serials: std::sync::Arc::clone(&self.static_serials),
        }
    }

    pub(super) fn define_numbered(&mut self, prefix: &'static str, rhs: String) -> String {
        if let Some(deferred) = &mut self.deferred {
            let slot = deferred.push(DeferredOp::DefNamed { prefix, rhs });
            return format!("{prefix}\x1f{slot}\x1f");
        }
        let name = format!("{prefix}{}", self.definitions.len());
        self.definitions.push(format!("{name} = {rhs}"));
        name
    }

    pub(super) fn record_static(&mut self, id: usize, module: &CheckedModule) {
        if let Some(deferred) = &mut self.deferred {
            if deferred.local_statics.insert(id) {
                deferred.push(DeferredOp::Static(id));
            }
            return;
        }
        let value = &module.statics[&id].value;
        if self.statics.insert(id)
            && let Some(definition) =
                static_definition(self.static_serial(id), value, module, self.wasm)
        {
            self.definitions.push(definition);
        }
    }

    pub(super) fn trap_site(
        &mut self,
        span: Span,
        kind: Option<TrapKind>,
    ) -> Option<facts::MetaId> {
        self.traps.as_ref()?;
        if let Some(deferred) = &mut self.deferred {
            let slot = deferred.push(DeferredOp::TrapSite(span, kind));
            return Some(facts::MetaId::Deferred(slot));
        }
        let marks = self.traps.as_mut()?;
        let id = self.next_metadata;
        self.next_metadata += 1;
        marks.instructions.insert(id, (span, kind));
        self.definitions.push(format!("!{id} = !{{i32 0}}"));
        Some(facts::MetaId::Concrete(id))
    }

    pub(super) fn trap_branch_weights(&mut self) -> facts::MetaId {
        if let Some(deferred) = &mut self.deferred {
            if let Some(slot) = deferred.local_trap_branch_weights {
                return facts::MetaId::Deferred(slot);
            }
            let slot = deferred.push(DeferredOp::TrapBranchWeights);
            deferred.local_trap_branch_weights = Some(slot);
            return facts::MetaId::Deferred(slot);
        }
        facts::MetaId::Concrete(facts::concrete_trap_branch_weights(self))
    }

    pub(super) fn loop_unroll_metadata(&mut self) -> facts::MetaId {
        if let Some(deferred) = &mut self.deferred {
            let slot = deferred.push(DeferredOp::LoopUnroll);
            return facts::MetaId::Deferred(slot);
        }
        let id = self.next_metadata;
        self.next_metadata += 2;
        self.definitions.push(format!(
            "!{id} = distinct !{{!{id}, !{}}}\n!{} = !{{!\"llvm.loop.unroll.enable\"}}",
            id + 1,
            id + 1
        ));
        facts::MetaId::Concrete(id)
    }
}

impl Default for Globals {
    fn default() -> Self {
        static FIRST_METADATA: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let next_metadata = *FIRST_METADATA.get_or_init(|| {
            include_str!("runtime/numeric.ll")
                .lines()
                .chain(include_str!("runtime/math.ll").lines())
                .filter_map(|line| {
                    line.strip_prefix('!')?
                        .split_once('=')?
                        .0
                        .trim()
                        .parse::<usize>()
                        .ok()
                })
                .max()
                .map_or(0, |id| id + 1)
        });
        Self {
            spawns: false,
            scheduler: false,
            waits: false,
            tzroutine: false,
            blocking_externs: false,
            definitions: Vec::new(),
            next_metadata,
            facts: facts::Metadata::default(),
            wasm: false,
            wasm_limited_heap: false,
            wasm_simd128: false,
            memory64: false,
            traps: None,
            debug: None,
            cpu_dispatch: false,
            multiversion: false,
            closure_inlining: true,
            f16: F16Path::Soft,
            parallel_kernels: 0,
            recursive_types: BTreeSet::new(),
            shared_types: BTreeSet::new(),
            anchor_types: BTreeSet::new(),
            closure_wrappers: BTreeSet::new(),
            vec_grow_one: false,
            bytes_repeat_copy: false,
            user_drops: std::sync::Arc::default(),
            emitted_vtables: std::sync::Arc::default(),
            callbacks: BTreeSet::new(),
            objc_blocks: BTreeSet::new(),
            data_symbols: BTreeMap::new(),
            weak_checked_symbols: BTreeSet::new(),
            objc: objc::ObjcGlobals::default(),
            com: com::ComGlobals::default(),
            guard_callbacks_after_main: false,
            main_thread: std::sync::Arc::default(),
            main_thread_checked: false,
            coverage: None,
            seed: None,
            #[cfg(debug_assertions)]
            emitted_copies: BTreeSet::new(),
            statics: BTreeSet::new(),
            recursive_functions: std::sync::Arc::new([]),
            entry_facts: std::sync::Arc::default(),
            tail_calls: false,
            tail_groups: std::sync::Arc::new([]),
            tail_reusable_byval: std::sync::Arc::new(BTreeSet::new()),
            wasm_noinline: std::sync::Arc::new([]),
            range_flags: RangeFlags::DEFAULT,
            drop_plan: DropPlanMode::DEFAULT,
            tag_facts: TagFacts::DEFAULT,
            consuming_calls: false,
            conventions: inplace::Conventions::default(),
            strings: StringForm::DEFAULT,
            overflow: None,
            unroll_hints: true,
            function_names: std::sync::Arc::new([]),
            static_serials: std::sync::Arc::default(),
            deferred: None,
        }
    }
}

fn environment_type(function: &CheckedFunction, count: usize, module: &CheckedModule) -> String {
    format!(
        "{{ {} }}",
        function.signature.parameters[..count]
            .iter()
            .map(|ty| llvm_type(ty, module))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn immediate_capture(function: &CheckedFunction, count: usize, globals: &Globals) -> bool {
    if function.is_once || count != 1 {
        return false;
    }
    let width = match function.signature.parameters[0] {
        Type::Integer(bits, _) | Type::Binary(bits @ (32 | 64)) => u32::from(bits),
        Type::Bool => 1,
        _ => return false,
    };
    width
        <= if globals.memory64 {
            64
        } else if globals.wasm {
            32
        } else {
            usize::BITS
        }
}

/// Whether the adapters of closures and the workers of lambdas carry `alwaysinline`, so that they inline
/// into the calls of known closures whatever their size (PM02). A static descriptor keeps the adapter
/// in the program for as long as the descriptor exists, so LLVM no longer sees the sole call of a known
/// closure's adapter as the last call of a local function, and a tiny program that built its closures
/// inline grew by 11 to 17 % of its code. Native code measures better with the attribute at `-O1` to
/// `-O3`. `limit_worker_inlining` keeps it off a worker that several calls name, and
/// `without_closure_inlining` takes it off at `-O0`, `-Os` and `-Oz`. On WebAssembly the adapter that
/// the descriptor keeps carries a second copy of the worker, and the same programs grew by 30 to 50 %;
/// without the attribute they are as large as before (`docs/benchmarks.md`, PM02).
fn inline_closures(globals: &Globals) -> bool {
    globals.closure_inlining && !globals.wasm
}

const ALWAYS_INLINE: &str = " alwaysinline";

/// `ir` without the `alwaysinline` of the functions that `strip` selects by symbol, or `None` when it
/// has no such function. The text is searched for the attribute, which few lines have, and only the
/// line of a hit is looked at: a pass over the lines takes 5 ms for the 287,000 lines of a program of
/// 200 modules.
fn without_always_inline(ir: &str, mut strip: impl FnMut(&str) -> bool) -> Option<String> {
    let mut offsets = Vec::new();
    let mut next_line = 0;
    for (hit, _) in ir.match_indices(ALWAYS_INLINE) {
        if hit < next_line {
            continue;
        }
        let start = ir[..hit].rfind('\n').map_or(0, |at| at + 1);
        next_line = ir[hit..].find('\n').map_or(ir.len(), |at| hit + at + 1);
        let line = &ir[start..next_line];
        if line.starts_with("define ")
            && traps::callable(line, true).is_some_and(|call| strip(call.name))
        {
            offsets.push(hit);
        }
    }
    if offsets.is_empty() {
        return None;
    }
    let mut output = String::with_capacity(ir.len());
    let mut copied = 0;
    for offset in offsets {
        output.push_str(&ir[copied..offset]);
        copied = offset + ALWAYS_INLINE.len();
    }
    output.push_str(&ir[copied..]);
    Some(output)
}

/// The start of a lambda's worker symbol, and the offset of the only `$` in it.
const WORKER: &str = "@tz.fn.$lambda.";
const WORKER_DOLLAR: usize = 7;

/// The last `define` line of `lines`, which hold whole lines, without its line end.
fn last_define_line(lines: &str) -> Option<&str> {
    let start = match lines.rfind("\ndefine ") {
        Some(at) => at + 1,
        None if lines.starts_with("define ") => 0,
        None => return None,
    };
    let rest = &lines[start..];
    Some(&rest[..rest.find('\n').unwrap_or(rest.len())])
}

/// A lambda's worker keeps `alwaysinline` only while at most one call names it besides its adapters.
/// A lambda without captures is called by name where its closure is known, and the attribute would
/// copy a large body into each of those calls, at every optimization level.
///
/// The text is searched for the `$` of a worker's symbol, which few lines have, and only the line of
/// a hit is looked at: a pass over the 287,000 lines of a program of 200 modules takes 8 ms.
fn limit_worker_inlining(ir: String) -> String {
    let mut references = BTreeMap::<&str, usize>::new();
    // The lines before `next_line` have been looked at, and `define` is the last `define` line among
    // them. `owner` is its symbol, which a reference asks for and which is then parsed once.
    let mut next_line = 0;
    let mut define = "";
    let mut owner = None;
    let mut in_define = false;
    for (dollar, _) in ir.match_indices('$') {
        let Some(start) = dollar.checked_sub(WORKER_DOLLAR) else {
            continue;
        };
        if !ir.as_bytes()[start..].starts_with(WORKER.as_bytes()) {
            continue;
        }
        if start >= next_line {
            let line_start = ir[..start].rfind('\n').map_or(0, |at| at + 1);
            if let Some(last) = last_define_line(&ir[next_line..line_start]) {
                define = last;
                owner = None;
            }
            let line_end = ir[start..].find('\n').map_or(ir.len(), |at| start + at);
            next_line = ir.len().min(line_end + 1);
            in_define = ir[line_start..line_end].starts_with("define ");
            if in_define {
                define = &ir[line_start..line_end];
                owner = None;
            }
        }
        if in_define {
            continue;
        }
        let digits = ir[start + WORKER.len()..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        let worker = &ir[start..start + WORKER.len() + digits];
        let symbol = *owner
            .get_or_insert_with(|| traps::callable(define, true).map_or("", |call| call.name));
        // The adapters of a lambda are `@tz.apply.$lambda.N.<captures>`; they call its worker.
        let own_adapter = symbol
            .strip_prefix("@tz.apply.$lambda.")
            .and_then(|rest| rest.strip_prefix(&worker[WORKER.len()..]))
            .is_some_and(|rest| rest.starts_with('.'));
        if !own_adapter {
            *references.entry(worker).or_default() += 1;
        }
    }
    // Most programs have no worker that several calls name, and then there is no attribute to take off.
    if references.values().all(|&count| count <= 1) {
        return ir;
    }
    without_always_inline(&ir, |symbol| {
        references.get(symbol).is_some_and(|&count| count > 1)
    })
    .unwrap_or(ir)
}

/// `ir` without the `alwaysinline` that `inline_closures` gives the adapters and the workers of
/// lambdas. `-O0` and the size levels leave their inlining to the compiler: the attribute copies a
/// worker into the adapter that a descriptor keeps and into every call, which made a small program
/// 5 to 30 % larger at `-Os` and `-Oz` (`docs/benchmarks.md`, PM02).
pub fn without_closure_inlining(ir: String) -> String {
    without_always_inline(&ir, |symbol| {
        symbol.starts_with("@tz.apply.") || symbol.starts_with("@tz.fn.$lambda.")
    })
    .unwrap_or(ir)
}

fn apply_attributes(globals: &Globals) -> &'static str {
    if inline_closures(globals) {
        "nounwind alwaysinline"
    } else {
        "nounwind"
    }
}

/// The clone and drop entries of the closure of `function` with `count` captures, `null` where there
/// is nothing to call: a closure without captures owns no memory, an immediate capture is its own
/// copy and owns none either, a tzroutine body is never cloned, and a function that borrows owned captures is
/// not cloned either (B07). A closure with an environment and a `null` drop is therefore an
/// immediate one, which `@tz.closure.clone` and `@tz.closure.drop` leave alone.
fn closure_slots(
    module: &CheckedModule,
    function: &CheckedFunction,
    name: &str,
    count: usize,
    immediate: bool,
) -> (String, String) {
    if count == 0 || immediate {
        ("null".to_owned(), "null".to_owned())
    } else if !function.is_once
        && !function.owned_captures
        && function.signature.parameters[..count]
            .iter()
            .all(|ty| ty.can_capture_in_env(&module.types()))
    {
        (
            format!("@tz.env.clone.{name}.{count}"),
            format!("@tz.env.drop.{name}.{count}"),
        )
    } else {
        ("null".to_owned(), format!("@tz.env.drop.{name}.{count}"))
    }
}

/// GA15: Mach-O targets explicitly place constants whose initializers carry pointer relocations
/// into `__DATA_CONST,__const` (`SG_READ_ONLY`, made read-only by dyld after fixups) so both Apple
/// ld and the bundled Zig Mach-O linker protect them identically. ELF, COFF, and WebAssembly IR
/// stay byte-for-byte unchanged.
pub(crate) fn macho_relocated_const_section(wasm: bool) -> &'static str {
    if !wasm && crate::target::current_platform().mach_o() {
        ", section \"__DATA_CONST,__const\""
    } else {
        ""
    }
}

/// The static descriptor of the closure of `function` with `count` captures: its code and how to
/// clone and drop its environment. It stands alone in its block, so that a reader that splits the
/// IR at blank lines finds every function at the start of its own block.
fn closure_descriptor_definition(
    module: &CheckedModule,
    function: &CheckedFunction,
    name: &str,
    count: usize,
    immediate: bool,
    wasm: bool,
) -> String {
    let (clone, drop) = closure_slots(module, function, name, count, immediate);
    let section = macho_relocated_const_section(wasm);
    format!(
        "@tz.desc.{name}.{count} = internal unnamed_addr constant %tz.closure.desc {{ ptr @tz.apply.{name}.{count}, ptr {clone}, ptr {drop} }}{section}\n\n"
    )
}

fn closure_wrappers(
    module: &CheckedModule,
    function: &CheckedFunction,
    id: usize,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
) -> String {
    let mut output = String::new();
    let name = globals.function_name(id).to_owned();
    let arity = function.parameters.len();
    let attributes = apply_attributes(globals);
    for count in function.capture_count..arity.max(function.capture_count + 1) {
        let environment = environment_type(function, count, module);
        let immediate = immediate_capture(function, count, globals);
        if count != 0 && !immediate {
            if !function.is_once
                && !function.owned_captures
                && function.signature.parameters[..count]
                    .iter()
                    .all(|ty| ty.can_capture_in_env(&module.types()))
            {
                let mut clone = FunctionEmitter::new(
                    module,
                    function,
                    id,
                    builtins,
                    intrinsics,
                    globals,
                    specializations,
                );
                let allocation = clone.value(format!("call ptr @tz.alloc(i64 ptrtoint (ptr getelementptr ({environment}, ptr null, i32 1) to i64))"));
                for (index, ty) in function.signature.parameters[..count].iter().enumerate() {
                    let pointer = clone.value(format!(
                        "getelementptr inbounds {environment}, ptr %env, i32 0, i32 {index}"
                    ));
                    let value = clone.value(format!("load {}, ptr {pointer}", clone.ty(ty)));
                    let value = clone.clone_value(ty, &value);
                    let target = clone.value(format!(
                        "getelementptr inbounds {environment}, ptr {allocation}, i32 0, i32 {index}"
                    ));
                    clone.instruction(format!("store {} {value}, ptr {target}", clone.ty(ty)));
                }
                clone.instruction(format!("ret ptr {allocation}"));
                output.push_str(
                    &clone.auxiliary(&format!("ptr @tz.env.clone.{name}.{count}(ptr %env)")),
                );
            }

            let mut drop = FunctionEmitter::new(
                module,
                function,
                id,
                builtins,
                intrinsics,
                globals,
                specializations,
            );
            for (index, ty) in function.signature.parameters[..count].iter().enumerate() {
                if ty.needs_drop(&module.types()) {
                    let pointer = drop.value(format!(
                        "getelementptr inbounds {environment}, ptr %env, i32 0, i32 {index}"
                    ));
                    let value = drop.value(format!("load {}, ptr {pointer}", drop.ty(ty)));
                    drop.drop_value(ty, &value);
                }
            }
            drop.instruction("call void @tz.free(ptr %env)");
            drop.instruction("ret void");
            output
                .push_str(&drop.auxiliary(&format!("void @tz.env.drop.{name}.{count}(ptr %env)")));
        }
        if function.owned_captures && count != 0 && !immediate {
            // The body borrows the captures; only a consuming call drops the environment.
            let mut apply = FunctionEmitter::new(
                module,
                function,
                id,
                builtins,
                intrinsics,
                globals,
                specializations,
            );
            let mut values = Vec::new();
            for index in 0..count {
                values.push(apply.closure_capture_value(function, count, index, "%env"));
            }
            values.push("%argument".into());
            let passed = apply.pass_values(id, 0, &values);
            let result = apply.ty(&function.signature.result);
            let value = apply.emit_fastcc_call(id, 0, &format!("@tz.fn.{name}"), &passed, None);
            let release = apply.label();
            let done = apply.label();
            apply.branch("%borrow", &done, &release);
            apply.begin(&release);
            apply.instruction(format!("call void @tz.env.drop.{name}.{count}(ptr %env)"));
            apply.jump(&done);
            apply.begin(&done);
            apply.instruction(format!("ret {result} {value}"));
            let argument = apply.ty(&function.signature.parameters[count]);
            output.push_str(&apply.auxiliary_with(
                &format!(
                    "{result} @tz.apply.{name}.{count}({argument} %argument, ptr %env, i1 %borrow)"
                ),
                attributes,
            ));
            output.push_str(&closure_descriptor_definition(
                module,
                function,
                &name,
                count,
                immediate,
                globals.wasm,
            ));
            continue;
        }
        let mut apply = FunctionEmitter::new(
            module,
            function,
            id,
            builtins,
            intrinsics,
            globals,
            specializations,
        );
        let mut env = "%env".to_owned();
        if !immediate
            && !function.is_once
            && count != 0
            && function.signature.parameters[..count]
                .iter()
                .all(|ty| ty.can_capture_in_env(&module.types()))
        {
            let target = ClosureTarget {
                function: id,
                bound: count,
            };
            let worker = if count + 1 >= arity && apply.specializations.can_borrow(target, module) {
                if function.signature.parameters[..count]
                    .iter()
                    .all(|ty| !ty.needs_drop(&module.types()))
                {
                    Some(format!("@tz.fn.{name}"))
                } else {
                    apply.specializations.request_symbol(
                        apply.globals,
                        Specialization {
                            function: id,
                            callbacks: Vec::new(),
                            borrowed: count,
                            owned_captures: Vec::new(),
                        },
                    )
                }
            } else {
                None
            };
            let entry = apply.block.clone();
            let borrowed = apply.label();
            let owned = apply.label();
            apply.branch("%borrow", &borrowed, &owned);
            apply.begin(&borrowed);
            if let Some(worker) = worker {
                let mut values = Vec::new();
                let specialized = worker.starts_with("@tz.specialized.");
                for (index, ty) in function.signature.parameters[..count].iter().enumerate() {
                    let pointer = apply.value(format!(
                        "getelementptr inbounds {environment}, ptr %env, i32 0, i32 {index}"
                    ));
                    let reusable = !specialized && apply.globals.is_tail_reusable_byval(id, index);
                    if (!reusable && facts::promoted_byval_param(ty, module).is_some())
                        || (facts::promoted_owned_param(ty, module).is_some()
                            && ty.needs_drop(&module.types()))
                    {
                        values.push(format!("ptr {pointer}"));
                    } else if reusable || facts::promoted_owned_param(ty, module).is_some() {
                        let value = apply.value(format!("load {}, ptr {pointer}", apply.ty(ty)));
                        let slot = apply.spill(ty, &value);
                        values.push(format!("ptr {slot}"));
                    } else {
                        let value = apply.value(format!("load {}, ptr {pointer}", apply.ty(ty)));
                        values.push(format!("{} {value}", apply.ty(ty)));
                    }
                }
                if count < arity {
                    values.push(apply.pass_value(id, count, count, "%argument"));
                }
                let result = apply.ty(&function.signature.result);
                let value = apply.emit_fastcc_call(id, count, &worker, &values, None);
                apply.instruction(format!("ret {result} {value}"));
                apply.begin(&owned);
            } else if count + 1 < arity {
                // PR34: a borrowed partial application builds the next environment directly from
                // `%env` instead of cloning `%env` into a temporary heap block and freeing it.
                let mut borrowed_values = Vec::with_capacity(count + 1);
                for (index, ty) in function.signature.parameters[..count].iter().enumerate() {
                    let pointer = apply.value(format!(
                        "getelementptr inbounds {environment}, ptr %env, i32 0, i32 {index}"
                    ));
                    let value = apply.value(format!("load {}, ptr {pointer}", apply.ty(ty)));
                    borrowed_values.push(apply.clone_value(ty, &value));
                }
                borrowed_values.push("%argument".into());
                let partial = apply.make_closure(id, &borrowed_values);
                apply.instruction(format!("ret %tz.closure {partial}"));
                apply.begin(&owned);
            } else {
                let cloned =
                    apply.value(format!("call ptr @tz.env.clone.{name}.{count}(ptr %env)"));
                let end = apply.block.clone();
                apply.jump(&owned);
                apply.begin(&owned);
                env = apply.value(format!("phi ptr [ %env, %{entry} ], [ {cloned}, %{end} ]"));
            }
        }
        let mut values = Vec::new();
        for index in 0..count {
            values.push(apply.closure_capture_value(function, count, index, &env));
        }
        if count < arity {
            values.push("%argument".into());
        }
        if count != 0 && !immediate {
            apply.instruction(format!("call void @tz.free(ptr {env})"));
        }
        let (value, result) = if values.len() == arity {
            let passed = apply.pass_values(id, 0, &values);
            let value = apply.emit_fastcc_call(id, 0, &format!("@tz.fn.{name}"), &passed, None);
            (value, function.signature.result.clone())
        } else {
            let value = apply.make_closure(id, &values);
            let result = Type::function(
                function.signature.parameters[values.len()..].to_vec(),
                function.signature.result.clone(),
            );
            (value, result)
        };
        apply.instruction(format!("ret {} {value}", apply.ty(&result)));
        let argument = if count < arity {
            format!(
                "{} %argument, ",
                apply.ty(&function.signature.parameters[count])
            )
        } else {
            String::new()
        };
        let borrow = if function.is_once { "" } else { ", i1 %borrow" };
        output.push_str(&apply.auxiliary_with(
            &format!(
                "{} @tz.apply.{name}.{count}({argument}ptr %env{borrow})",
                llvm_type(&result, module)
            ),
            attributes,
        ));
        output.push_str(&closure_descriptor_definition(
            module,
            function,
            &name,
            count,
            immediate,
            globals.wasm,
        ));
    }
    output
}

fn c_type(ty: &Type) -> String {
    match ty {
        Type::Integer(bits, signed) => {
            format!("{}int{}_t", if *signed { "" } else { "u" }, (*bits).max(32))
        }
        Type::Binary(32) => "float".into(),
        Type::Binary(64) => "double".into(),
        Type::Bool => "int32_t".into(),
        Type::Unit => "void".into(),
        Type::Handle(name, _) => host_abi::handle_c_name(name),
        Type::Reference(inner, false) if matches!(inner.as_ref(), Type::Handle(..)) => {
            c_type(inner)
        }
        Type::Reference(inner, false) if matches!(inner.as_ref(), Type::Record(..)) => {
            "const char *".into()
        }
        _ => unreachable!("the type checker enforces scalar exports"),
    }
}

/// The length of a concrete fixed-length array type `[T; N]` (A16).
pub(crate) fn fixed_length(ty: &Type) -> usize {
    let length = ty
        .fixed_length()
        .expect("specialization substitutes every length parameter");
    usize::try_from(length).expect("lengths are at most 1024")
}

fn llvm_type(ty: &Type, module: &CheckedModule) -> String {
    match ty {
        Type::Simd(vector) => format!(
            "<{} x {}>",
            vector.lanes(),
            llvm_type(&vector.element(), module)
        ),
        Type::Integer(bits, _)
        | Type::Decimal(bits)
        | Type::FixedPoint(bits, _)
        | Type::Binary(bits @ (16 | 128)) => {
            format!("i{bits}")
        }
        Type::Rational(bits) => format!("{{ i{bits}, i{bits} }}"),
        Type::Binary(32) => "float".into(),
        Type::Binary(64) => "double".into(),
        Type::Binary(_) => unreachable!("binary widths checked"),
        Type::Bool => "i1".into(),
        Type::Char => "i16".into(),
        Type::Utf8Char => "i32".into(),
        Type::Unit => "i8".into(),
        Type::String => "%tz.string".into(),
        Type::Utf8String => "%tz.utf8string".into(),
        Type::Record(id, _) if module.records[*id].packed.is_some() => module.records[*id]
            .packed
            .as_ref()
            .unwrap()
            .backing
            .llvm_type()
            .into(),
        Type::Record(id, arguments) if arguments.is_empty() => {
            format!("%tz.record.{}", module.records[*id].name)
        }
        Type::Record(..) => format!("%\"tz.record.{}\"", canonical_type(ty, module)),
        Type::Union(..) if module.types().recursive(ty) => "ptr".into(),
        Type::Union(id, arguments) => match union_layout(*id, arguments, module) {
            UnionLayout::Niche { niche, .. } if niche.is_bare_bool() => "i8".into(),
            UnionLayout::Niche { niche, payload, .. } if !niche.needs_widened_type() => {
                llvm_type(&payload, module)
            }
            _ => format!("%\"tz.union.{}\"", canonical_type(ty, module)),
        },
        Type::Array(_) => "%tz.array".into(),
        Type::List(_) => "%tz.list".into(),
        Type::Vec(_) => "%tz.vec".into(),
        Type::Tuple(elements) => format!(
            "{{ {} }}",
            elements
                .iter()
                .map(|ty| llvm_type(ty, module))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Type::Function(..) | Type::Once(_) => "%tz.closure".into(),
        Type::Dyn(_) => "%tz.dyn".into(),
        Type::Reference(..) if ty.slice_element().is_some() => "%tz.array".into(),
        Type::Reference(inner, false) if **inner == Type::Utf8String => "%tz.utf8string".into(),
        Type::Reference(..) | Type::Handle(..) | Type::FnPtr(_) | Type::Shared(..) => "ptr".into(),
        Type::FixedArray(element, _) => {
            format!("[{} x {}]", fixed_length(ty), llvm_type(element, module))
        }
        Type::ArrayView(_) => unreachable!("an exclusive slice target is not a value"),
        Type::Length(_) => unreachable!("a length is not a value"),
        Type::Error
        | Type::Variable(_)
        | Type::Infer(_)
        | Type::Partial(_)
        | Type::Application(..) => {
            unreachable!("erroneous and polymorphic types cannot reach LLVM")
        }
    }
}

/// The spelling of a `dyn` type in LLVM names (A14): `dyn[Shapes.Shape]`, with `+copy`, `+send`,
/// and `+ref` for its markers and region, which no class name contains. Quoted names keep the `+`;
/// `mangled_type` writes it as `$P` in unquoted symbols (A29).
fn dyn_name(dyn_type: &crate::check::DynType) -> String {
    let mut name = format!("dyn[{}", dyn_type.classes.join(","));
    for (written, marker) in [
        (dyn_type.copy, "+copy"),
        (dyn_type.send, "+send"),
        (dyn_type.borrowed, "+ref"),
    ] {
        if written {
            name.push_str(marker);
        }
    }
    name.push(']');
    name
}

/// The field of a vtable's method slots (A14 D4). A vtable holds the drop slot, the clone slot
/// (null without `Copy`), the stored value's size and alignment, the method slots, and, when the
/// program upcasts values of its key, the vtables of the upcast targets (Phase 2).
const DYN_SLOTS: usize = 4;

/// The fields of a vtable up to its method slots, which address any slot.
fn dyn_vtable_prefix(slots: usize) -> String {
    format!("{{ ptr, ptr, i64, i64, [{slots} x ptr] }}")
}

/// The whole type of the vtables of a vtable key.
fn dyn_vtable_type(layout: &crate::check::DynLayout) -> String {
    if layout.upcasts.is_empty() {
        dyn_vtable_prefix(layout.slots)
    } else {
        format!(
            "{{ ptr, ptr, i64, i64, [{} x ptr], [{} x ptr] }}",
            layout.slots,
            layout.upcasts.len()
        )
    }
}

/// The vtable of a vtable key for a stored type, as `@"tz.vtable.Shapes.Shape[Main.Square]"`.
fn dyn_vtable_symbol(key: &crate::check::DynType, ty: &Type, module: &CheckedModule) -> String {
    let marker = if key.copy { "+copy" } else { "" };
    format!(
        "@\"tz.vtable.{}{marker}[{}]\"",
        key.classes.join(","),
        canonical_type(ty, module)
    )
}

/// Whether a concrete value of type `ty` fits inline inside `%tz.dyn`'s first pointer word
/// without heap allocation (PM19): requires no destructor (`!needs_drop`) and size/alignment within
/// the target's pointer width (8 bytes on 64-bit native/wasm64, 4 bytes on wasm32).
pub(in crate::llvm) fn is_inline_dyn_payload(
    ty: &Type,
    module: &CheckedModule,
    wasm32: bool,
) -> bool {
    if ty.needs_drop(&module.types()) {
        return false;
    }
    let ptr_bytes = if wasm32 { 4 } else { 8 };
    let (size, align) = target_storage_layout(ty, module, wasm32);
    size <= ptr_bytes && align <= ptr_bytes
}

/// Drops a dyn value through its vtable; moved-out storage (`vtable == null`) and inline Copy
/// payloads (`vtable.drop == null`, PM19) skip the indirect call and free nothing.
const DYN_DROP: &str = "define internal void @tz.dyn.drop(%tz.dyn %value) nounwind {\nentry:\n  %vtable = extractvalue %tz.dyn %value, 1\n  %empty = icmp eq ptr %vtable, null\n  br i1 %empty, label %exit, label %check\ncheck:\n  %destroy = load ptr, ptr %vtable\n  %inline = icmp eq ptr %destroy, null\n  br i1 %inline, label %exit, label %drop\ndrop:\n  %data = extractvalue %tz.dyn %value, 0\n  call void %destroy(ptr %data)\n  br label %exit\nexit:\n  ret void\n}\n\n";

/// Clones a `Copy` dyn value through its vtable's clone slot; moved-out storage (`vtable == null`)
/// and inline `Copy` payloads (`vtable.clone == null`, PM19) return the pair directly with zero
/// heap allocations.
const DYN_CLONE: &str = "define internal %tz.dyn @tz.dyn.clone(%tz.dyn %value) nounwind {\nentry:\n  %vtable = extractvalue %tz.dyn %value, 1\n  %empty = icmp eq ptr %vtable, null\n  br i1 %empty, label %exit, label %check\ncheck:\n  %slot = getelementptr inbounds { ptr, ptr }, ptr %vtable, i32 0, i32 1\n  %clone = load ptr, ptr %slot\n  %inline = icmp eq ptr %clone, null\n  br i1 %inline, label %exit, label %copy\ncopy:\n  %data = extractvalue %tz.dyn %value, 0\n  %new = call ptr %clone(ptr %data)\n  %result = insertvalue %tz.dyn %value, ptr %new, 0\n  ret %tz.dyn %result\nexit:\n  ret %tz.dyn %value\n}\n\n";

struct EmittedVtable {
    key: crate::check::DynType,
    ty: Type,
    functions: Vec<usize>,
    canonical_name: String,
}

/// Collects the vtables whose slot functions the program emits (respecting `reached_vtables` and
/// A29 `codegen_identity` deduplication), sorted deterministically by `(key, canonical_type)`
/// (A14 D4, PR53). Shared by `emit_dyn_tables` and closed-world `dyn_dispatch` devirtualization.
fn collect_emitted_vtables(
    module: &CheckedModule,
    emitted: &[bool],
    reached_vtables: Option<&BTreeSet<(crate::check::DynType, Type)>>,
) -> Vec<EmittedVtable> {
    let mut tables = BTreeSet::new();
    let mut ordered = Vec::new();
    for ((key, ty), functions) in &module.vtables {
        if !functions.iter().all(|id| emitted[*id]) {
            continue;
        }
        // The convention variants of a stored type have one vtable, the first one's (A29).
        let id_ty = codegen_identity(ty);
        if let Some(reached) = reached_vtables
            && !reached.contains(&(key.clone(), id_ty.clone()))
        {
            continue;
        }
        if !tables.insert((key.clone(), id_ty.clone())) {
            continue;
        }
        let canonical_name = canonical_type(&id_ty, module);
        ordered.push(EmittedVtable {
            key: key.clone(),
            ty: id_ty,
            functions: functions.clone(),
            canonical_name,
        });
    }
    ordered.sort_by(|a, b| {
        a.key
            .cmp(&b.key)
            .then_with(|| a.canonical_name.cmp(&b.canonical_name))
    });
    ordered
}

/// The vtables whose slot functions the program emits, after their slot adapters and the drop
/// and clone functions of their stored types (A14 D4), in deterministic canonical-type order.
fn emit_dyn_tables(
    module: &CheckedModule,
    ordered: &[EmittedVtable],
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
) -> String {
    let mut output = String::new();
    let mut adapters = BTreeSet::new();
    let mut drops = BTreeSet::new();
    let mut clones = BTreeSet::new();
    let wasm32 = globals.wasm && !globals.memory64;
    for EmittedVtable {
        key,
        ty,
        functions,
        canonical_name: name,
    } in ordered
    {
        // Any function of the module gives the helpers' emitters their context.
        let context = functions[0];
        macro_rules! emitter {
            () => {
                FunctionEmitter::new(
                    module,
                    &module.functions[context],
                    context,
                    builtins,
                    intrinsics,
                    globals,
                    specializations,
                )
            };
        }
        let inline = is_inline_dyn_payload(ty, module, wasm32);
        // The header's `size` and `align` document the target layout; heap allocations use the
        // LLVM `ptrtoint` size expression instead.
        let (size, align) = target_storage_layout(ty, module, wasm32);
        if !inline && drops.insert(ty.clone()) {
            let mut drop = emitter!();
            if ty.needs_drop(&module.types()) {
                let value = drop.value(format!("load {}, ptr %data", drop.ty(ty)));
                drop.drop_value(ty, &value);
            }
            drop.instruction("call void @tz.free(ptr %data)");
            drop.instruction("ret void");
            output.push_str(&drop.auxiliary(&format!("void @\"tz.dyn.drop[{name}]\"(ptr %data)")));
        }
        if !inline && key.copy && clones.insert(ty.clone()) {
            let mut clone = emitter!();
            let bytes = clone.cell_size(ty);
            let copy = clone.value(format!("call ptr @tz.alloc(i64 {bytes})"));
            let value = clone.value(format!("load {}, ptr %data", clone.ty(ty)));
            let value = if ty.needs_drop(&module.types()) {
                clone.clone_value(ty, &value)
            } else {
                value
            };
            clone.instruction(format!("store {} {value}, ptr {copy}", clone.ty(ty)));
            clone.instruction(format!("ret ptr {copy}"));
            output.push_str(&clone.auxiliary(&format!("ptr @\"tz.dyn.clone[{name}]\"(ptr %data)")));
        }
        let layout = &module.dyn_layouts[key];
        for (slot_idx, &id) in functions.iter().enumerate() {
            if adapters.insert(id) {
                output.push_str(&dyn_adapter(
                    module,
                    key,
                    slot_idx,
                    id,
                    ty,
                    layout.by_reference[slot_idx],
                    layout.parameter_counts[slot_idx],
                    builtins,
                    intrinsics,
                    globals,
                    specializations,
                ));
            }
        }
        let slots = functions
            .iter()
            .map(|id| format!("ptr @\"tz.dyn.slot.{}\"", globals.function_name(*id)))
            .collect::<Vec<_>>()
            .join(", ");
        let drop_slot = if inline {
            "ptr null".into()
        } else {
            format!("ptr @\"tz.dyn.drop[{name}]\"")
        };
        let clone_slot = if !inline && key.copy {
            format!("ptr @\"tz.dyn.clone[{name}]\"")
        } else {
            "ptr null".into()
        };
        let mut fields = format!(
            "{drop_slot}, {clone_slot}, i64 {size}, i64 {align}, [{} x ptr] [{slots}]",
            functions.len()
        );
        if !layout.upcasts.is_empty() {
            let targets = layout
                .upcasts
                .iter()
                .map(|target| format!("ptr {}", dyn_vtable_symbol(target, ty, module)))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(fields, ", [{} x ptr] [{targets}]", layout.upcasts.len());
        }
        let has_reloc = !inline || !functions.is_empty() || !layout.upcasts.is_empty();
        let section = if has_reloc {
            macho_relocated_const_section(globals.wasm)
        } else {
            ""
        };
        let _ = writeln!(
            output,
            "{} = internal unnamed_addr constant {} {{ {fields} }}{section}",
            dyn_vtable_symbol(key, ty, module),
            dyn_vtable_type(layout)
        );
    }
    if !output.is_empty() {
        output.push('\n');
    }
    output
}

/// The slot adapter of a method function (A14 D4, PM19 D1): `R (ptr data, A1, ..., An)`.
/// - When `by_reference` is true (the class method takes `ref 'a` / `ref mut 'a`), `dyn_dispatch`
///   passes the address of `%tz.dyn` field 0 in caller storage: an inline payload already lives at
///   `%data` (zero copies, in-place `ref mut`, and exact borrow lifetime), while a heap payload
///   dereferences `%data` once to load the cell pointer.
/// - When `by_reference` is false (the class method takes `own 'a`), `dyn_dispatch` passes field 0
///   by value: an inline payload is unpacked from `%data` with no free, while a heap payload loads
///   directly from `%data` and frees the cell (even when the stored type is itself a reference such
///   as `ref [i64]` or `ref utf8string`).
#[allow(clippy::too_many_arguments)]
fn dyn_adapter(
    module: &CheckedModule,
    key: &crate::check::DynType,
    slot_idx: usize,
    id: usize,
    stored_ty: &Type,
    by_reference: bool,
    param_count: usize,
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
) -> String {
    let function = &module.functions[id];
    let mut adapter = FunctionEmitter::new(
        module,
        function,
        id,
        builtins,
        intrinsics,
        globals,
        specializations,
    );
    let wasm32 = adapter.globals.wasm && !adapter.globals.memory64;
    let inline = is_inline_dyn_payload(stored_ty, module, wasm32);
    let receiver_type = &function.signature.parameters[0];
    let receiver = if by_reference {
        if inline {
            "%data".to_owned()
        } else {
            let cell = adapter.value("load ptr, ptr %data");
            if receiver_type.slice_element().is_some() {
                adapter.value(format!("load %tz.array, ptr {cell}"))
            } else if matches!(receiver_type, Type::Reference(inner, false) if **inner == Type::Utf8String)
            {
                adapter.value(format!("load %tz.utf8string, ptr {cell}"))
            } else {
                cell
            }
        }
    } else if inline {
        let (size, _) = target_storage_layout(stored_ty, module, wasm32);
        if size == 0 {
            "zeroinitializer".to_owned()
        } else {
            let slot = adapter.fresh();
            adapter.allocas.push(format!("{slot} = alloca ptr"));
            adapter.instruction(format!("store ptr %data, ptr {slot}"));
            adapter.value(format!("load {}, ptr {slot}", adapter.ty(receiver_type)))
        }
    } else {
        let value = adapter.value(format!("load {}, ptr %data", adapter.ty(receiver_type)));
        adapter.instruction("call void @tz.free(ptr %data)");
        value
    };
    let mut param_types = Vec::with_capacity(param_count);
    let mut sig_ty = function.signature.as_type();
    while param_types.len() < param_count {
        let Type::Function(params, next) = sig_ty else {
            panic!(
                "dyn slot adapter expected {param_count} parameters, found {}",
                param_types.len()
            );
        };
        let take = (param_count - param_types.len()).min(params.len());
        param_types.extend(params.iter().take(take).cloned());
        sig_ty = if take == params.len() {
            (*next).clone()
        } else {
            Type::function(params[take..].to_vec(), (*next).clone())
        };
    }
    let mut parameters = vec!["ptr %data".to_owned()];
    let mut values = vec![(receiver_type.clone(), receiver)];
    for (index, ty) in param_types.iter().enumerate().skip(1) {
        parameters.push(format!("{} %a{index}", adapter.ty(ty)));
        values.push((ty.clone(), format!("%a{index}")));
    }
    let count = function.parameters.len();
    let passed = adapter.pass_values(id, 0, values[..count].iter().map(|(_, value)| value));
    let emitted_name = adapter.globals.function_name(id).to_owned();
    let mut ty = function.signature.as_type().after_arguments(count);
    let mut value =
        adapter.emit_fastcc_call(id, 0, &format!("@tz.fn.{emitted_name}"), &passed, None);
    for (argument_type, argument) in &values[count..] {
        (value, ty) = adapter.apply_value(&value, &ty, Some((argument_type, argument)), false);
    }
    let result = adapter.ty(&ty);
    if let Some(dispatch) = module.functions.iter().find(|candidate| {
        matches!(candidate.body.kind, TypedExprKind::DynDispatch { slot, .. } if slot as usize == slot_idx)
            && crate::llvm::concurrency::dyn_dispatch_vtable_key(candidate).as_ref() == Some(key)
    }) {
        assert_eq!(dispatch.signature.parameters.len(), param_count);
        assert_eq!(
            adapter.ty(&dispatch.signature.result),
            result,
            "dyn slot adapter return mismatch for {emitted_name}"
        );
        for (index, (expected, actual)) in dispatch.signature.parameters[1..]
            .iter()
            .zip(&param_types[1..])
            .enumerate()
        {
            assert_eq!(
                adapter.ty(expected),
                adapter.ty(actual),
                "dyn slot adapter parameter {} mismatch for {emitted_name}",
                index + 1
            );
        }
    }
    adapter.instruction(format!("ret {result} {value}"));
    adapter.auxiliary(&format!(
        "{result} @\"tz.dyn.slot.{emitted_name}\"({})",
        parameters.join(", ")
    ))
}

/// `ty` as the generated code identifies it (A29): without the parameter conventions of its
/// function types. A convention records how a parameter was written (a `string` that the edition
/// reads by default, `mut T`), not what the call passes: the parameter type already holds the
/// `ref` or `ref mut`, and no lowering reads the conventions, so the variants have one LLVM type
/// and one calling convention. The type checker's `unify` treats them as one type, so one value
/// can have either. Builtin instances, record and union definitions, vtables, and the helpers
/// keyed by type use this identity, so the variants are one instance with one symbol. Purity
/// stays: `unify` keeps pure and impure function types apart.
pub(crate) fn codegen_identity(ty: &Type) -> Type {
    fn erase(ty: &mut Type) {
        match ty {
            Type::Function(parameters, result) => {
                let params = std::sync::Arc::make_mut(parameters);
                params.conventions = Box::default();
                params.types.iter_mut().for_each(erase);
                erase(std::sync::Arc::make_mut(result));
            }
            Type::Record(_, arguments) | Type::Union(_, arguments) => {
                arguments.iter_mut().for_each(erase)
            }
            Type::Tuple(elements) => elements.iter_mut().for_each(erase),
            Type::FixedArray(element, length) => {
                erase(element);
                erase(length);
            }
            Type::FixedPoint(_, scale) => erase(scale),
            Type::Array(inner)
            | Type::ArrayView(inner)
            | Type::List(inner)
            | Type::Vec(inner)
            | Type::Once(inner)
            | Type::FnPtr(inner)
            | Type::Reference(inner, _)
            | Type::Shared(inner, _) => erase(inner),
            Type::Partial(partial) => partial.trailing.iter_mut().for_each(erase),
            Type::Application(head, arguments) => {
                erase(head);
                arguments.iter_mut().for_each(erase);
            }
            Type::Error
            | Type::Variable(_)
            | Type::Infer(_)
            | Type::Integer(..)
            | Type::Binary(_)
            | Type::Decimal(_)
            | Type::Rational(_)
            | Type::Simd(_)
            | Type::Bool
            | Type::Unit
            | Type::Char
            | Type::Utf8Char
            | Type::String
            | Type::Utf8String
            | Type::Length(_)
            | Type::Handle(..)
            | Type::Dyn(_) => {}
        }
    }
    let mut ty = ty.clone();
    erase(&mut ty);
    ty
}

/// `CheckedModule::user_drops` by `codegen_identity` (A29). Specialization keys `user_drops` by the
/// Drop types that the specialized functions hold, conventions included, so an identity is a key
/// there only when a variant without conventions occurs; but the helpers keyed by identity
/// (builtin instances, vtables, the recursive and shared helpers) drop identity types. The variants
/// have one layout and one calling convention, so the drop of any of them serves. The first one
/// in key order that the program emits is the one, so the choice is deterministic and its function
/// is defined: outside the bench runner, a drop that only bench code holds is not emitted (G18).
/// A program without convention variants has one variant per identity, whose drop stays the one.
fn identity_drops(module: &CheckedModule, emitted: &[bool]) -> BTreeMap<Type, usize> {
    let mut drops = BTreeMap::new();
    for (ty, &drop) in &module.user_drops {
        let identity = codegen_identity(ty);
        if drops
            .get(&identity)
            .is_none_or(|&chosen: &usize| !emitted[chosen] && emitted[drop])
        {
            drops.insert(identity, drop);
        }
    }
    drops
}

/// The injective Tsuzuri spelling of a concrete type's `codegen_identity`, used in LLVM type
/// names and symbols: two types whose identities `Type`'s `Eq` tells apart are spelled
/// differently (A29), so their instances and quoted type names never collide, and the convention
/// variants of one type share one spelling.
fn canonical_type(ty: &Type, module: &CheckedModule) -> String {
    let list = |types: &[Type]| {
        types
            .iter()
            .map(|ty| canonical_type(ty, module))
            .collect::<Vec<_>>()
            .join(",")
    };
    match ty {
        Type::Record(id, arguments) if arguments.is_empty() => module.records[*id].name.clone(),
        Type::Record(id, arguments) => {
            format!("{}[{}]", module.records[*id].name, list(arguments))
        }
        Type::Union(id, arguments) if arguments.is_empty() => module.unions[*id].name.clone(),
        // An anonymous union (A24) is `$anonymous.Union$n[members]`: one declaration per member
        // count, and its members in their canonical order, so one type has one spelling.
        Type::Union(id, arguments) => {
            format!("{}[{}]", module.unions[*id].name, list(arguments))
        }
        Type::Array(element) => format!("array[{}]", canonical_type(element, module)),
        Type::ArrayView(element) => format!("view[{}]", canonical_type(element, module)),
        Type::FixedArray(element, length) => format!(
            "fixed[{},{}]",
            canonical_type(length, module),
            canonical_type(element, module)
        ),
        Type::FixedPoint(bits, scale) => {
            format!("fix{bits}[{}]", canonical_type(scale, module))
        }
        Type::Rational(bits) => format!("r{bits}"),
        // Digits never start a type's spelling, so a length argument stays injective.
        Type::Length(length) => length.to_string(),
        Type::List(element) => format!("list[{}]", canonical_type(element, module)),
        Type::Vec(element) => format!("vec[{}]", canonical_type(element, module)),
        Type::Tuple(elements) => format!("tuple[{}]", list(elements)),
        // Purity is part of the type (A29): a pure function type is `pure.fn[...]`, and no other
        // spelling starts with `pure.`. The parameter conventions are not (`codegen_identity`).
        Type::Function(parameters, result) => format!(
            "{}[{}->{}]",
            if parameters.pure { "pure.fn" } else { "fn" },
            list(parameters),
            canonical_type(result, module)
        ),
        Type::Reference(value, false) => format!("ref[{}]", canonical_type(value, module)),
        Type::Reference(value, true) => format!("refmut[{}]", canonical_type(value, module)),
        Type::Once(result) => format!("once[{}]", canonical_type(result, module)),
        Type::FnPtr(inner) => format!("fnptr[{}]", canonical_type(inner, module)),
        Type::Shared(value, kind) => format!(
            "{}[{}]",
            match kind {
                SharedKind::Rc => "rc",
                SharedKind::RcWeak => "rc.weak",
                SharedKind::Arc => "arc",
                SharedKind::ArcWeak => "arc.weak",
            },
            canonical_type(value, module)
        ),
        Type::Handle(name, _) => format!("extern.{name}"),
        Type::Dyn(dyn_type) => dyn_name(dyn_type),
        Type::Simd(_)
        | Type::Integer(..)
        | Type::Binary(_)
        | Type::Decimal(_)
        | Type::Bool
        | Type::Unit
        | Type::Char
        | Type::Utf8Char
        | Type::String
        | Type::Utf8String => ty.display(&module.types()),
        Type::Application(..) => {
            if let Some(val) = crate::check::const_type_expr::concrete_i64(ty) {
                return val.to_string();
            }
            if let Some(b) = crate::check::const_type_expr::concrete_bool(ty) {
                return if b {
                    "const.true".to_owned()
                } else {
                    "const.false".to_owned()
                };
            }
            unreachable!("erroneous and polymorphic types cannot reach LLVM")
        }
        Type::Error | Type::Variable(_) | Type::Infer(_) | Type::Partial(_) => {
            unreachable!("erroneous and polymorphic types cannot reach LLVM")
        }
    }
}

/// What a native executable or standalone WebAssembly module exposes: its entry and its exports,
/// in deterministic order (entry first, then exports by external symbol name).
/// Every other public function is `internal`, so no code outside the program can reach it (PB03 D1, PB14, PB28).
fn executable_roots(module: &CheckedModule) -> Vec<usize> {
    let mut roots = Vec::new();
    if let Some(entry) = module.entry {
        roots.push(entry);
    }
    let mut exported: Vec<usize> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(id, function)| function.exported && module.entry != Some(*id))
        .map(|(id, _)| id)
        .collect();
    exported.sort_by(|&a, &b| module.functions[a].name.cmp(&module.functions[b].name));
    roots.extend(exported);
    roots
}

/// PB14: identifies large `internal` functions on WebAssembly whose callers aggregate enough
/// post-inlining code that LLVM's single-call `LastCallToStaticBonus` (15,000) would collapse
/// thousands of basic blocks into one `MachineFunction`, triggering super-linear blowup in
/// `WebAssemblyFixIrreducibleControlFlow`. Small/medium helpers (< 64..256 `TypedExpr` nodes) and
/// callers with < 1,024 cumulative callee nodes remain untouched so hot loops still inline fully.
fn wasm_mega_caller_noinline(
    module: &CheckedModule,
    emitted: &[bool],
    recursive_functions: &[bool],
    tail_groups: &[usize],
) -> Vec<bool> {
    let count = module.functions.len();
    let mut self_nodes = vec![0usize; count];
    let mut callees: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (id, function) in module.functions.iter().enumerate() {
        if !emitted[id] || matches!(&function.body.kind, TypedExprKind::HostCall(..)) {
            continue;
        }
        let mut nodes = 0usize;
        let mut stack = vec![&function.body];
        while let Some(expr) = stack.pop() {
            nodes = nodes.saturating_add(1);
            if let TypedExprKind::Call(callee, _) = &expr.kind
                && let TypedExprKind::Function(FunctionRef::User(target)) = callee.kind
                && target < count
                && emitted[target]
            {
                callees[id].push(target);
            }
            stack.extend(expr.children());
        }
        self_nodes[id] = nodes;
    }
    let mut post_nodes = self_nodes.clone();
    for _ in 0..2 {
        let mut next = self_nodes.clone();
        for id in 0..count {
            if !emitted[id] {
                continue;
            }
            let mut total = self_nodes[id];
            for &callee in &callees[id] {
                if callee != id && !recursive_functions[callee] && post_nodes[callee] < 256 {
                    total = total.saturating_add(post_nodes[callee]);
                }
            }
            next[id] = total.min(1_000_000);
        }
        post_nodes = next;
    }
    let mut group_sizes = Vec::new();
    if !tail_groups.is_empty() {
        let max_group = tail_groups.iter().copied().max().unwrap_or(0);
        group_sizes.resize(max_group + 1, 0usize);
        for &group in tail_groups {
            group_sizes[group] += 1;
        }
    }
    let mut noinline = vec![false; count];
    for caller in 0..count {
        if !emitted[caller] || callees[caller].len() < 2 {
            continue;
        }
        let caller_load: usize = callees[caller]
            .iter()
            .map(|&callee| post_nodes[callee])
            .fold(0usize, usize::saturating_add);
        if caller_load < 1024 {
            continue;
        }
        let min_callee = if caller_load >= 4096 { 64 } else { 256 };
        for &callee in &callees[caller] {
            let function = &module.functions[callee];
            if callee != caller
                && post_nodes[callee] >= min_callee
                && function.module != "$builtin"
                && function.module != "$lambda"
                && function.origin.cpu == 0
                && function.origin.inline.is_none()
                && (group_sizes.is_empty() || group_sizes[tail_groups[callee]] <= 1)
            {
                noinline[callee] = true;
            }
        }
    }
    noinline
}

/// The functions that the program needs: user functions, exports, and the
/// entry point, and every function they refer to (GUIDE D-22). Unused std
/// functions and the helpers generated for them are left out.
pub(crate) fn reachable_functions(
    module: &CheckedModule,
    roots: Option<&[usize]>,
    benches: bool,
) -> BTreeSet<usize> {
    program_reach(module, roots, benches).1
}

/// W14: WebAssembly imports one signature per name, so reached explicit symbols must agree on their
fn validate_native_externs(
    module: &CheckedModule,
    reachable: &BTreeSet<usize>,
) -> Result<(), Diagnostic> {
    let platform = crate::target::current_platform();
    if !platform.mach_o() {
        for &id in reachable {
            let function = &module.functions[id];
            if let TypedExprKind::HostCall(import, _) = &function.body.kind
                && (import.weak
                    || import
                        .explicit_c_symbol()
                        .is_some_and(|sym| module.weak_symbols.contains(sym)))
            {
                return Err(Diagnostic::of(
                    DiagnosticKind::AbiAppleOnly,
                    "'@weak' needs a Mach-O weak import, which only Apple targets have",
                    function.span,
                ));
            }
        }
    }
    if !platform.windows() {
        return Ok(());
    }
    for &id in reachable {
        let function = &module.functions[id];
        if let TypedExprKind::HostCall(import, _) = &function.body.kind
            && let Some(data) = &import.data
        {
            return Err(Diagnostic::of(
                DiagnosticKind::DataSymbolTarget,
                format!(
                    "data symbol '{}' is supported on macOS and Linux; a DLL's data needs dllimport, which data symbols do not emit",
                    data.symbol
                ),
                function.span,
            ));
        }
    }
    Ok(())
}

/// M01: a reached use of Objective-C needs an Apple target. A use is a call of a function of
/// the built-in module `ObjC`, a message send (M02), or a call of an extern function (or a read
/// of a data symbol) whose signature holds an Objective-C object, also behind `ref`, `ref mut`
/// or `Maybe`; object values come from nowhere else. A declaration that nothing reaches, and
/// `ObjC.Class` or `ObjC.Sel` alone in a signature, change no output on any target. Does nothing
/// for a program without an `extern class` and without a use of `ObjC`.
pub(crate) fn validate_objc_target(
    module: &CheckedModule,
    reachable: &BTreeSet<usize>,
    wasm: bool,
) -> Result<(), Diagnostic> {
    if !wasm && crate::target::current_platform().mach_o() {
        return Ok(());
    }
    if let Some(exported) = module.objc.exported_in_registration_order().first() {
        return Err(objc_target_error(wasm, exported.span));
    }
    fn find_use(expression: &TypedExpr) -> Option<Span> {
        match &expression.kind {
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin.needs_objc_runtime() =>
            {
                return Some(expression.span);
            }
            _ => {}
        }
        let mut found = None;
        let _ = expression.try_for_each_child(&mut |child| {
            if found.is_none() {
                found = find_use(child);
            }
            Ok(())
        });
        found
    }
    let holds_object = |ty: &Type| {
        let mut ty = ty;
        while let Type::Reference(inner, _) = ty {
            ty = inner;
        }
        let types = module.types();
        let payload = crate::abi::std_maybe_payload(ty, &types).unwrap_or(ty);
        let payload = match payload {
            Type::Reference(inner, _) => inner.as_ref(),
            other => other,
        };
        payload.is_objc_object() || payload.is_objc_block(&types)
    };
    // M23/M04: a value that owns an `ObjC.Weak` or `ObjC.Block` drops through `objc_destroyWeak`
    // or `_Block_release`, even one that only ever holds `None` (`Maybe<ObjC.Block<F>>`), so a
    // reached function that has one is a use.
    let types = module.types();
    let weak_or_block_loaded = module.records.iter().any(|record| {
        record.origin == ModuleOrigin::Std
            && matches!(record.name.as_str(), "ObjC.Weak" | "ObjC.Block")
    });
    let mut tracked_types: BTreeMap<Type, bool> = BTreeMap::new();
    let mut holds_tracked = |ty: &Type| -> bool {
        *tracked_types
            .entry(ty.clone())
            .or_insert_with(|| ty.holds_objc_weak(&types) || ty.holds_objc_block(&types))
    };
    for &id in reachable {
        let function = &module.functions[id];
        if weak_or_block_loaded && !matches!(function.body.kind, TypedExprKind::HostCall(..)) {
            let mut span = function
                .signature
                .parameters
                .iter()
                .chain(std::iter::once(&function.signature.result))
                .any(&mut holds_tracked)
                .then_some(function.span);
            let mut pending = vec![&function.body];
            while span.is_none()
                && let Some(expression) = pending.pop()
            {
                if holds_tracked(&expression.ty) {
                    span = Some(expression.span);
                }
                pending.extend(expression.children());
            }
            if let Some(span) = span {
                return Err(objc_target_error(wasm, span));
            }
        }
        let span = if let TypedExprKind::HostCall(import, _) = &function.body.kind {
            // M02: a message send is a use whatever its types are; so is an exception boundary
            // (M05), whose personality and landing pad are libobjc's.
            (import.objc.is_some()
                || import.objc_boundary
                || function
                    .signature
                    .parameters
                    .iter()
                    .chain(std::iter::once(&function.signature.result))
                    .any(holds_object))
            .then_some(function.span)
        } else {
            find_use(&function.body)
        };
        let Some(span) = span else {
            continue;
        };
        return Err(objc_target_error(wasm, span));
    }
    Ok(())
}

/// M01: `E1008` `abi_native_only` on WebAssembly and `abi_apple_only` on another native target for
/// a reached use of Objective-C at `span`.
fn objc_target_error(wasm: bool, span: Span) -> Diagnostic {
    if wasm {
        Diagnostic::of(
            DiagnosticKind::AbiNativeOnly,
            "Objective-C classes and 'ObjC' need the Objective-C runtime, which WebAssembly targets do not have; build for aarch64-apple-darwin",
            span,
        )
    } else {
        Diagnostic::of(
            DiagnosticKind::AbiAppleOnly,
            "Objective-C classes and 'ObjC' need an Apple target; build for aarch64-apple-darwin",
            span,
        )
    }
}

/// Tsuzuri signature. Unreached declarations do not become imports and are ignored.
pub(crate) fn validate_wasm_externs(
    module: &CheckedModule,
    reachable: &BTreeSet<usize>,
) -> Result<(), Diagnostic> {
    fn find_fnptr_of(expression: &TypedExpr) -> Option<Span> {
        if let TypedExprKind::Call(callee, _) = &expression.kind
            && matches!(
                &callee.kind,
                TypedExprKind::Function(FunctionRef::Builtin(instance))
                    if instance.builtin == Builtin::FnPtrOf
            )
        {
            return Some(expression.span);
        }
        let mut found = None;
        let _ = expression.try_for_each_child(&mut |child| {
            if found.is_none() {
                found = find_fnptr_of(child);
            }
            Ok(())
        });
        found
    }

    let types = module.types();
    let mut seen: BTreeMap<&str, (Type, Span)> = BTreeMap::new();
    for &id in reachable {
        let function = &module.functions[id];
        if let Some(span) = find_fnptr_of(&function.body) {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "'FnPtr.of' produces a native C function pointer, which only native targets support; build for a native target",
                span,
            ));
        }
        if function.exported || matches!(function.body.kind, TypedExprKind::HostCall(..)) {
            let sig_result = match &function.body.kind {
                TypedExprKind::HostCall(import, _) => import.c_result(&function.signature.result),
                _ => &function.signature.result,
            };
            for ty in function
                .signature
                .parameters
                .iter()
                .chain(std::iter::once(sig_result))
            {
                let viewed = crate::abi::c_view(ty, &types);
                let rec = match viewed.as_ref() {
                    Type::Reference(inner, _) => inner.as_ref(),
                    other => other,
                };
                if crate::abi::c_layout_has_pointer_field(rec, &types) {
                    return Err(Diagnostic::of(
                        DiagnosticKind::AbiNativeOnly,
                        "'@c_layout' records with pointer-width fields (extern handles, Maybe<Handle>, FnPtr, or ref ZString) are supported only on native targets; build for a native target",
                        function.span,
                    ));
                }
            }
        }
        if function.exported
            && crate::abi::uses_nullable_abi(
                &function.signature.parameters,
                &function.signature.result,
                &types,
            )
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "'Maybe' at the C ABI passes None as a null pointer, which only native targets support; build for a native target",
                function.span,
            ));
        }
        if function.exported
            && crate::abi::uses_tensor_abi(
                &function.signature.parameters,
                &function.signature.result,
                &types,
            )
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "Tensor and Tensor.View at the C ABI are supported only on native targets; build for a native target",
                function.span,
            ));
        }
        if function.exported
            && crate::abi::uses_native_only_export_buffer(&function.signature.parameters)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "an export takes a buffer of i8, i16, i16u, i32, i32u, i64u or f32 only on native targets; on WASM use '[i64]', '[f64]' or '[ubyte]', or build for a native target",
                function.span,
            ));
        }
        let TypedExprKind::HostCall(import, _) = &function.body.kind else {
            continue;
        };
        if import.last_error {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "'@last_error' reads GetLastError or errno, which only native targets have; build for a native target",
                function.span,
            ));
        }
        if import.weak
            || import
                .explicit_c_symbol()
                .is_some_and(|sym| module.weak_symbols.contains(sym))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "'@weak' needs a Mach-O weak import, which WebAssembly targets do not support; build for an Apple target",
                function.span,
            ));
        }
        if let Some(lib) = &import.library {
            return Err(Diagnostic::of(
                DiagnosticKind::LinkAttributeWasm,
                format!(
                    "'@link(\"{lib}\")' asks the native linker for a system library, which wasm output cannot link; build for a native target"
                ),
                function.span,
            ));
        }
        if let Some(fw) = &import.framework {
            return Err(Diagnostic::of(
                DiagnosticKind::LinkAttributeWasm,
                format!(
                    "'@link(framework = \"{fw}\")' asks the native macOS linker for a framework, which wasm output cannot link; build for a macOS target"
                ),
                function.span,
            ));
        }
        if let Some(data) = &import.data {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                format!(
                    "data symbol '{}' reads native host memory and is supported only on native targets; build for a native target",
                    data.symbol
                ),
                function.span,
            ));
        }
        if import.view.is_some() {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "'extern view' copies native host memory and is supported only on native targets; build for a native target",
                function.span,
            ));
        }
        if function
            .signature
            .parameters
            .iter()
            .any(|ty| matches!(ty, Type::FnPtr(_)))
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "'FnPtr' at the C ABI passes a native code pointer, which only native targets support; build for a native target",
                function.span,
            ));
        }
        if crate::abi::uses_w13_native_only(&function.signature.parameters, &import.counts, &types)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "extern 'ref mut' parameters, buffers other than '[i64]', '[f64]', '[ubyte]', 'string' and 'utf8string', 'ref ZString', and '@count' are supported only on native targets; build for a native target",
                function.span,
            ));
        }
        if crate::abi::uses_nullable_abi(
            &function.signature.parameters,
            &function.signature.result,
            &types,
        ) {
            return Err(Diagnostic::of(
                DiagnosticKind::AbiNativeOnly,
                "'Maybe' at the C ABI passes None as a null pointer, which only native targets support; build for a native target",
                function.span,
            ));
        }
        if !import.explicit {
            continue;
        }
        let declared = function.signature.as_type();
        match seen.entry(import.native_symbol.as_str()) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert((declared, function.span));
            }
            std::collections::btree_map::Entry::Occupied(known) => {
                if known.get().0 != declared {
                    return Err(Diagnostic::of(
                        DiagnosticKind::ConflictingExternDeclaration,
                        format!(
                            "extern symbol '{}' is reached through declarations of different types; WebAssembly imports one signature per name, so use one declaration for this target",
                            import.native_symbol
                        ),
                        function.span,
                    )
                    .related(
                        crate::diagnostic::RelatedRole::FirstDefinedHere,
                        "first defined here",
                        known.get().1,
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Runtime resources whose readers need a dedicated runner or an explicit allocator.
#[derive(Clone, Copy, Default)]
struct Restricted {
    clock: bool,
    counter: bool,
}

#[derive(Clone, Copy)]
enum RestrictedKind {
    Clock,
    Counter,
}

impl Restricted {
    fn any(self) -> bool {
        self.clock || self.counter
    }

    fn has(self, kind: RestrictedKind) -> bool {
        match kind {
            RestrictedKind::Clock => self.clock,
            RestrictedKind::Counter => self.counter,
        }
    }
}

fn references(
    expression: &TypedExpr,
    module: &CheckedModule,
    pending: &mut Vec<usize>,
    restricted: &mut Restricted,
) {
    direct_references(expression, module, pending, restricted);
    for child in expression.children() {
        references(child, module, pending, restricted);
    }
}

/// `references` of the expression itself, without its children.
fn direct_references(
    expression: &TypedExpr,
    module: &CheckedModule,
    pending: &mut Vec<usize>,
    restricted: &mut Restricted,
) {
    match &expression.kind {
        TypedExprKind::Function(FunctionRef::User(id)) | TypedExprKind::Closure(id, _) => {
            pending.push(*id);
        }
        // A14: a stored value's vtable calls its slot functions; an upcast reuses those.
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin == Builtin::DynOf =>
        {
            if let [ty, Type::Dyn(target)] = instance.types.as_slice()
                && let Some(functions) = module.vtables.get(&(target.vtable_key(), ty.clone()))
            {
                pending.extend(functions);
            }
        }
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin == Builtin::BenchNow =>
        {
            restricted.clock = true;
        }
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin == Builtin::AllocCounter =>
        {
            restricted.counter = true;
        }
        _ => {}
    }
}

struct ReachPlan {
    roots: Vec<usize>,
    visit_order: Vec<usize>,
    reachable: BTreeSet<usize>,
    reached_vtables: BTreeSet<(crate::check::DynType, Type)>,
}

struct EmittedNames {
    function_names: std::sync::Arc<[String]>,
    order_pos: Vec<usize>,
    static_serials: std::sync::Arc<BTreeMap<usize, usize>>,
}

fn all_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Default)]
struct NameRenumber {
    counters: BTreeMap<(String, String), usize>,
    instance_ids: BTreeMap<(String, String, String, String), usize>,
}

impl NameRenumber {
    fn next(&mut self, group: &str, key: &str) -> usize {
        let entry = self
            .counters
            .entry((group.to_owned(), key.to_owned()))
            .or_insert(0);
        *entry += 1;
        *entry
    }

    fn normalize(&mut self, function: &CheckedFunction) -> String {
        match function.module.as_str() {
            "$lambda" if all_digits(&function.name) => {
                format!("$lambda.{}", self.next("$lambda", ""))
            }
            "$once" if all_digits(&function.name) => {
                format!("$once.{}", self.next("$once", ""))
            }
            "$builtin" => {
                if let Some((prefix, serial)) = function.name.rsplit_once('.')
                    && all_digits(serial)
                {
                    return format!("$builtin.{prefix}.{}", self.next("$builtin", prefix));
                }
                function.qualified_name()
            }
            "$case" => {
                if let Some((prefix, serial)) = function.name.rsplit_once(".$mono.")
                    && all_digits(serial)
                {
                    return format!("$case.{prefix}.$mono.{}", self.next("$case", prefix));
                }
                function.qualified_name()
            }
            "$intrinsic" => {
                if let Some((prefix, serial)) = function.name.rsplit_once('.')
                    && all_digits(serial)
                {
                    return format!("$intrinsic.{prefix}.{}", self.next("$intrinsic", prefix));
                }
                function.qualified_name()
            }
            _ => {
                let (base, is_mono) = match function.name.rsplit_once(".$mono.") {
                    Some((prefix, serial)) if all_digits(serial) => (prefix, true),
                    _ => (function.name.as_str(), false),
                };
                let instance_parts = base
                    .strip_prefix("$instance.default.")
                    .map(|rest| ("$instance.default", rest))
                    .or_else(|| {
                        base.strip_prefix("$instance.")
                            .map(|rest| ("$instance", rest))
                    })
                    .and_then(|(kind, rest)| {
                        let (serial, method) = rest.split_once('.')?;
                        all_digits(serial).then_some((kind, serial, method))
                    });
                if let Some((kind, orig_serial, method)) = instance_parts {
                    let key = (
                        function.module.clone(),
                        kind.to_owned(),
                        orig_serial.to_owned(),
                        method.to_owned(),
                    );
                    let inst_serial = if let Some(&existing) = self.instance_ids.get(&key) {
                        existing
                    } else {
                        let next = self.next(&function.module, &format!("{kind}.{method}"));
                        self.instance_ids.insert(key, next);
                        next
                    };
                    if is_mono {
                        let mono_serial = self.next(
                            &function.module,
                            &format!("{kind}.{inst_serial}.{method}.$mono"),
                        );
                        format!(
                            "{}.{kind}.{inst_serial}.{method}.$mono.{mono_serial}",
                            function.module
                        )
                    } else {
                        format!("{}.{kind}.{inst_serial}.{method}", function.module)
                    }
                } else if is_mono {
                    let mono_serial = self.next(&function.module, &format!("{base}.$mono"));
                    format!("{}.{base}.$mono.{mono_serial}", function.module)
                } else {
                    function.qualified_name()
                }
            }
        }
    }
}

fn collect_static_serials(
    expression: &TypedExpr,
    serials: &mut BTreeMap<usize, usize>,
    next: &mut usize,
) {
    if let TypedExprKind::Static(id) = expression.kind {
        serials.entry(id).or_insert_with(|| {
            *next += 1;
            *next
        });
    }
    for child in expression.children() {
        collect_static_serials(child, serials, next);
    }
}

fn is_generated_serial_function(function: &CheckedFunction) -> bool {
    matches!(
        function.module.as_str(),
        "$lambda" | "$once" | "$builtin" | "$case" | "$intrinsic"
    ) || function.name.contains(".$mono.")
        || function.name.starts_with("$instance.")
}

/// Deterministic emission order for pruned builds: ordinary declared functions stay in relative
/// declaration order (which `package_summary::elide` preserves via `Vec::retain`, keeping
/// definitions ahead of callers such as `$entry`), followed by generated functions in reachability
/// `visit_order`.
fn pruned_emit_order(module: &CheckedModule, visit_order: &[usize]) -> Vec<usize> {
    let mut declared = Vec::new();
    let mut generated = Vec::new();
    for &id in visit_order {
        if is_generated_serial_function(&module.functions[id]) {
            generated.push(id);
        } else {
            declared.push(id);
        }
    }
    declared.sort_unstable();
    declared.extend(generated);
    declared
}

/// Keeps original `CheckedFunction::qualified_name` and `static_id` for unpruned library builds
/// (`roots == None`), where callers and tests match `CheckedModule` names directly against IR.
fn build_passthrough_names(module: &CheckedModule, emitted: &[bool]) -> EmittedNames {
    let function_names: Vec<String> = module
        .functions
        .iter()
        .enumerate()
        .map(|(id, function)| {
            if emitted[id] {
                function.qualified_name()
            } else {
                String::new()
            }
        })
        .collect();
    let order_pos: Vec<usize> = (0..module.functions.len())
        .map(|id| if emitted[id] { id } else { usize::MAX })
        .collect();
    EmittedNames {
        function_names: function_names.into(),
        order_pos,
        static_serials: std::sync::Arc::default(),
    }
}

/// Stable ordering on `Type` matching `Type::Ord` while replacing synthesized anonymous union
/// numeric IDs with their canonical names, so unreached bodies that synthesize extra anonymous
/// unions never shift generic type definition order (PB28).
fn cmp_type_stable(left: &Type, right: &Type, module: &CheckedModule) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let cmp_slice = |a: &[Type], b: &[Type]| -> Ordering {
        for (x, y) in a.iter().zip(b.iter()) {
            let ord = cmp_type_stable(x, y, module);
            if ord != Ordering::Equal {
                return ord;
            }
        }
        a.len().cmp(&b.len())
    };
    match (left, right) {
        (Type::Record(a, a_args), Type::Record(b, b_args)) => {
            a.cmp(b).then_with(|| cmp_slice(a_args, b_args))
        }
        (Type::Union(a, a_args), Type::Union(b, b_args)) => {
            let a_name = &module.unions[*a].name;
            let b_name = &module.unions[*b].name;
            let a_anon = a_name.starts_with("$anonymous.");
            let b_anon = b_name.starts_with("$anonymous.");
            let head = match (a_anon, b_anon) {
                (true, true) => a_name.cmp(b_name),
                (false, false) => a.cmp(b),
                (false, true) => Ordering::Less,
                (true, false) => Ordering::Greater,
            };
            head.then_with(|| cmp_slice(a_args, b_args))
        }
        (Type::Array(a), Type::Array(b))
        | (Type::ArrayView(a), Type::ArrayView(b))
        | (Type::List(a), Type::List(b))
        | (Type::Vec(a), Type::Vec(b))
        | (Type::Once(a), Type::Once(b))
        | (Type::FnPtr(a), Type::FnPtr(b)) => cmp_type_stable(a, b, module),
        (Type::FixedArray(a, al), Type::FixedArray(b, bl)) => {
            cmp_type_stable(a, b, module).then_with(|| cmp_type_stable(al, bl, module))
        }
        (Type::Shared(a, ak), Type::Shared(b, bk)) => {
            cmp_type_stable(a, b, module).then_with(|| ak.cmp(bk))
        }
        (Type::Reference(a, am), Type::Reference(b, bm)) => {
            cmp_type_stable(a, b, module).then_with(|| am.cmp(bm))
        }
        (Type::Tuple(a), Type::Tuple(b)) => cmp_slice(a, b),
        (Type::Function(ap, ar), Type::Function(bp, br)) => cmp_slice(&ap.types, &bp.types)
            .then_with(|| ap.conventions.cmp(&bp.conventions))
            .then_with(|| ap.pure.cmp(&bp.pure))
            .then_with(|| cmp_type_stable(ar, br, module)),
        _ => left.cmp(right),
    }
}

fn build_emitted_names(module: &CheckedModule, visit_order: &[usize]) -> EmittedNames {
    let mut function_names = vec![String::new(); module.functions.len()];
    let mut order_pos = vec![usize::MAX; module.functions.len()];
    let mut renumber = NameRenumber::default();
    let mut static_serials = BTreeMap::new();
    let mut next_static = 0usize;
    #[cfg(debug_assertions)]
    let mut unique = BTreeSet::new();
    for (pos, &id) in visit_order.iter().enumerate() {
        order_pos[id] = pos;
        let name = renumber.normalize(&module.functions[id]);
        #[cfg(debug_assertions)]
        debug_assert!(
            unique.insert(name.clone()),
            "duplicate emitted function name: {name}"
        );
        function_names[id] = name;
        collect_static_serials(
            &module.functions[id].body,
            &mut static_serials,
            &mut next_static,
        );
    }
    EmittedNames {
        function_names: function_names.into(),
        order_pos,
        static_serials: std::sync::Arc::new(static_serials),
    }
}

fn visit_type_records_unions(ty: &Type, pending: &mut Vec<Type>) {
    match ty {
        // The convention variants of a type are one definition (A29); visit type arguments as well
        // so phantom type parameters such as `DataChannel.Sender<'a>` stay defined (PB28).
        Type::Record(_, arguments) | Type::Union(_, arguments) => {
            pending.push(codegen_identity(ty));
            arguments
                .iter()
                .for_each(|argument| visit_type_records_unions(argument, pending));
        }
        // A shared block stores its value, whose named types need definitions (C10).
        Type::Array(ty)
        | Type::ArrayView(ty)
        | Type::List(ty)
        | Type::Vec(ty)
        | Type::Once(ty)
        | Type::FixedArray(ty, _)
        | Type::Shared(ty, _)
        | Type::Reference(ty, _)
        | Type::FnPtr(ty) => visit_type_records_unions(ty, pending),
        Type::Tuple(types) => types
            .iter()
            .for_each(|ty| visit_type_records_unions(ty, pending)),
        Type::Function(parameters, result) => {
            parameters
                .iter()
                .for_each(|ty| visit_type_records_unions(ty, pending));
            visit_type_records_unions(result, pending);
        }
        _ => {}
    }
}

fn visit_expr_types(expression: &TypedExpr, visit: &mut impl FnMut(&Type)) {
    visit(&expression.ty);
    match &expression.kind {
        TypedExprKind::Block { bindings, .. } => {
            bindings.iter().for_each(|(binding, _)| visit(&binding.ty))
        }
        TypedExprKind::ForRange(fr) => visit(&fr.local.ty),
        TypedExprKind::ForEach(fe) => {
            visit(&fe.owner.ty);
            visit(&fe.local.ty);
        }
        TypedExprKind::Match(m) => {
            visit(&m.local.ty);
            for alternative in m.arms.iter().flat_map(|arm| &arm.alternatives) {
                for step in &alternative.steps {
                    if let crate::check::PatternStep::Bind(bound, _) = step {
                        visit(&bound.ty);
                    }
                }
                alternative
                    .bindings
                    .iter()
                    .for_each(|(binding, _)| visit(&binding.ty));
            }
        }
        TypedExprKind::Lambda(lam) => lam
            .parameters
            .iter()
            .chain(&lam.captures)
            .for_each(|local| visit(&local.ty)),
        // An arm's item has a slot, also when its type is only in a borrowed channel (TZ04).
        TypedExprKind::SelectWait(wait) => wait.arms.iter().for_each(|arm| visit(&arm.item)),
        TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
            instance.types.iter().for_each(&mut *visit)
        }
        TypedExprKind::CaseConstructor { args, .. } => args.iter().for_each(&mut *visit),
        _ => {}
    }
    for child in expression.children() {
        visit_expr_types(child, visit);
    }
}

fn collect_function_types(function: &CheckedFunction, pending: &mut Vec<Type>) {
    for ty in function
        .signature
        .parameters
        .iter()
        .chain([&function.signature.result])
        .chain(function.parameters.iter().map(|parameter| &parameter.ty))
    {
        visit_type_records_unions(ty, pending);
    }
    visit_expr_types(&function.body, &mut |ty| {
        visit_type_records_unions(ty, pending)
    });
}

fn type_contains_dyn(ty: &Type) -> bool {
    match ty {
        Type::Dyn(_) => true,
        Type::Record(_, args) | Type::Union(_, args) => args.iter().any(type_contains_dyn),
        Type::Array(inner)
        | Type::ArrayView(inner)
        | Type::List(inner)
        | Type::Vec(inner)
        | Type::Once(inner)
        | Type::FixedArray(inner, _)
        | Type::Shared(inner, _)
        | Type::Reference(inner, _)
        | Type::FnPtr(inner) => type_contains_dyn(inner),
        Type::Tuple(items) => items.iter().any(type_contains_dyn),
        Type::Function(parameters, result) => {
            parameters.iter().any(type_contains_dyn) || type_contains_dyn(result)
        }
        _ => false,
    }
}

fn expr_contains_dyn(expression: &TypedExpr) -> bool {
    let mut found = false;
    visit_expr_types(expression, &mut |ty| {
        if !found && type_contains_dyn(ty) {
            found = true;
        }
    });
    found
}

fn emitted_uses_dyn(module: &CheckedModule, emitted: &[bool], named: &BTreeSet<Type>) -> bool {
    if !module.uses_dyn {
        return false;
    }
    for (id, record) in module.records.iter().enumerate() {
        if record.parameters.is_empty()
            && record.origin == ModuleOrigin::User
            && record.com_methods_for.is_none()
            && module
                .types()
                .record_fields(id, &[])
                .iter()
                .any(type_contains_dyn)
        {
            return true;
        }
    }
    for (id, union) in module.unions.iter().enumerate() {
        if union.parameters.is_empty()
            && union.origin == ModuleOrigin::User
            && module
                .types()
                .union_payloads(id, &[])
                .into_iter()
                .flatten()
                .any(|ty| type_contains_dyn(&ty))
        {
            return true;
        }
    }
    for ty in named {
        let contains = match ty {
            Type::Record(id, args) => module
                .types()
                .record_fields(*id, args)
                .iter()
                .any(type_contains_dyn),
            Type::Union(id, args) => module
                .types()
                .union_payloads(*id, args)
                .into_iter()
                .flatten()
                .any(|payload| type_contains_dyn(&payload)),
            _ => false,
        };
        if contains {
            return true;
        }
    }
    module
        .functions
        .iter()
        .zip(emitted)
        .filter(|(_, emitted)| **emitted)
        .any(|(function, _)| {
            function
                .signature
                .parameters
                .iter()
                .chain([&function.signature.result])
                .chain(function.parameters.iter().map(|parameter| &parameter.ty))
                .any(type_contains_dyn)
                || expr_contains_dyn(&function.body)
        })
}

fn references_with_vtables(
    expression: &TypedExpr,
    module: &CheckedModule,
    pending: &mut Vec<usize>,
    vtables: &mut Vec<(crate::check::DynType, Type)>,
    restricted: &mut Restricted,
) {
    match &expression.kind {
        TypedExprKind::Function(FunctionRef::User(id)) | TypedExprKind::Closure(id, _) => {
            pending.push(*id);
        }
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin == Builtin::DynOf =>
        {
            if let [ty, Type::Dyn(target)] = instance.types.as_slice() {
                let key = target.vtable_key();
                let id_ty = codegen_identity(ty);
                let mut upcast_worklist = vec![key.clone()];
                let mut seen_keys = BTreeSet::from([key]);
                while let Some(current_key) = upcast_worklist.pop() {
                    if let Some(functions) = module.vtables.get(&(current_key.clone(), ty.clone()))
                    {
                        pending.extend(functions);
                        vtables.push((current_key.clone(), id_ty.clone()));
                    }
                    if let Some(layout) = module.dyn_layouts.get(&current_key) {
                        for upcast_target in &layout.upcasts {
                            if seen_keys.insert(upcast_target.clone()) {
                                upcast_worklist.push(upcast_target.clone());
                            }
                        }
                    }
                }
            }
        }
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin == Builtin::BenchNow =>
        {
            restricted.clock = true;
        }
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin == Builtin::AllocCounter =>
        {
            restricted.counter = true;
        }
        _ => {}
    }
    for child in expression.children() {
        references_with_vtables(child, module, pending, vtables, restricted);
    }
}

struct ClosedReach {
    visit_order: Vec<usize>,
    reachable: BTreeSet<usize>,
    reached_vtables: BTreeSet<(crate::check::DynType, Type)>,
    restricted_functions: BTreeSet<usize>,
}

/// Deterministic BFS reachability closure from `roots`. When `track_drops` is set (pruned
/// executable/WASM/test/bench builds), only `user_drops` for types reached by emitted functions
/// are pulled in, so unreached dependency bodies never introduce extra drop functions (PB28).
fn close_ordered(
    module: &CheckedModule,
    roots: &[usize],
    benches: bool,
    track_drops: bool,
) -> ClosedReach {
    let mut identity_drop_map: BTreeMap<Type, usize> = BTreeMap::new();
    if track_drops {
        for (ty, &drop) in &module.user_drops {
            if !benches && module.bench_drops.contains(&drop) {
                continue;
            }
            identity_drop_map
                .entry(codegen_identity(ty))
                .or_insert(drop);
        }
    }
    let mut visit_order = Vec::new();
    let mut reachable = BTreeSet::new();
    let mut reached_vtables = BTreeSet::new();
    let mut restricted_functions = BTreeSet::new();
    let mut seen_drop_types = BTreeSet::new();
    let mut queue = std::collections::VecDeque::new();
    for &root in roots {
        if reachable.insert(root) {
            queue.push_back(root);
        }
    }
    while let Some(id) = queue.pop_front() {
        visit_order.push(id);
        let mut callees = Vec::new();
        let mut vtables = Vec::new();
        let mut restricted = Restricted::default();
        references_with_vtables(
            &module.functions[id].body,
            module,
            &mut callees,
            &mut vtables,
            &mut restricted,
        );
        if restricted.any() {
            restricted_functions.insert(id);
        }
        if track_drops && !identity_drop_map.is_empty() {
            let mut type_pending = Vec::new();
            collect_function_types(&module.functions[id], &mut type_pending);
            for (_, vtable_ty) in &vtables {
                visit_type_records_unions(vtable_ty, &mut type_pending);
            }
            let mut found_drops: Vec<(String, usize)> = Vec::new();
            while let Some(ty) = type_pending.pop() {
                if !seen_drop_types.insert(ty.clone()) {
                    continue;
                }
                if let Some(&drop_id) = identity_drop_map.get(&ty) {
                    found_drops.push((canonical_type(&ty, module), drop_id));
                }
                let nested: Vec<Type> = match &ty {
                    Type::Record(record_id, arguments) => {
                        module.types().record_fields(*record_id, arguments)
                    }
                    Type::Union(union_id, arguments) => module
                        .types()
                        .union_payloads(*union_id, arguments)
                        .into_iter()
                        .flatten()
                        .collect(),
                    _ => Vec::new(),
                };
                for field_ty in nested {
                    visit_type_records_unions(&field_ty, &mut type_pending);
                }
            }
            found_drops.sort_by(|a, b| a.0.cmp(&b.0));
            for (_, drop_id) in found_drops {
                callees.push(drop_id);
            }
        }
        for entry in vtables {
            reached_vtables.insert(entry);
        }
        for callee in callees {
            if reachable.insert(callee) {
                queue.push_back(callee);
            }
        }
    }
    ClosedReach {
        visit_order,
        reachable,
        reached_vtables,
        restricted_functions,
    }
}

fn program_reach_plan(module: &CheckedModule, roots: Option<&[usize]>, benches: bool) -> ReachPlan {
    let objc_imps = module.objc.exported_implementations();
    if let Some(roots) = roots {
        let all_roots: Vec<usize> = roots.iter().chain(&objc_imps).copied().collect();
        let closed = close_ordered(module, &all_roots, benches, true);
        return ReachPlan {
            roots: all_roots,
            visit_order: closed.visit_order,
            reachable: closed.reachable,
            reached_vtables: closed.reached_vtables,
        };
    }
    let implicit: Vec<usize> = module
        .user_drops
        .values()
        .copied()
        .filter(|drop| benches || !module.bench_drops.contains(drop))
        .chain(objc_imps)
        .collect();
    let mut candidates: Vec<usize> = Vec::new();
    if let Some(entry) = module.entry {
        candidates.push(entry);
    }
    let mut exported: Vec<usize> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(id, function)| function.exported && module.entry != Some(*id))
        .map(|(id, _)| id)
        .collect();
    exported.sort_by(|&a, &b| module.functions[a].name.cmp(&module.functions[b].name));
    candidates.extend(exported);
    candidates.extend(
        module
            .functions
            .iter()
            .enumerate()
            .filter(|(id, function)| {
                module.entry != Some(*id)
                    && !function.exported
                    && function.origin.module == ModuleOrigin::User
                    && function.origin.test.is_none()
                    && function.origin.parent.is_none()
                    && function.visibility == crate::syntax::Visibility::Public
                    && !matches!(function.body.kind, TypedExprKind::HostCall(..))
            })
            .map(|(id, _)| id),
    );
    let all_roots: Vec<usize> = candidates.iter().chain(&implicit).copied().collect();
    let closed = close_ordered(module, &all_roots, benches, false);
    if closed.restricted_functions.is_empty() {
        return ReachPlan {
            roots: all_roots,
            visit_order: closed.visit_order,
            reachable: closed.reachable,
            reached_vtables: closed.reached_vtables,
        };
    }
    let reaching = reaching(module, &closed.reachable, &closed.restricted_functions);
    let filtered_roots: Vec<usize> = candidates
        .into_iter()
        .filter(|id| {
            !reaching.contains(id) || module.functions[*id].exported || module.entry == Some(*id)
        })
        .chain(implicit)
        .collect();
    let closed = close_ordered(module, &filtered_roots, benches, false);
    ReachPlan {
        roots: filtered_roots,
        visit_order: closed.visit_order,
        reachable: closed.reachable,
        reached_vtables: closed.reached_vtables,
    }
}

/// `reachable_functions` with its roots. Without explicit roots, the roots are the public user
/// functions, the exports, and the entry, but a public function that reaches `Bench.now` or
/// `Alloc.__counter` is a root only if exported or the entry: test and benchmark helpers do not
/// make other builds fail (G18 D3, F14). Such a program
/// would otherwise be rejected, so the output of every program that builds stays the same.
fn program_reach(
    module: &CheckedModule,
    roots: Option<&[usize]>,
    benches: bool,
) -> (Vec<usize>, BTreeSet<usize>) {
    let plan = program_reach_plan(module, roots, benches);
    (plan.roots, plan.reachable)
}

/// The functions of `reachable` from which one of `targets` is reachable, `targets` included.
fn reaching(
    module: &CheckedModule,
    reachable: &BTreeSet<usize>,
    targets: &BTreeSet<usize>,
) -> BTreeSet<usize> {
    let mut callers: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &id in reachable {
        let mut callees = Vec::new();
        references(
            &module.functions[id].body,
            module,
            &mut callees,
            &mut Restricted::default(),
        );
        for callee in callees {
            callers.entry(callee).or_default().push(id);
        }
    }
    let mut reaching = targets.clone();
    let mut pending: Vec<usize> = targets.iter().copied().collect();
    while let Some(id) = pending.pop() {
        for &caller in callers.get(&id).into_iter().flatten() {
            if reaching.insert(caller) {
                pending.push(caller);
            }
        }
    }
    reaching
}

/// An `E1018` names the root and last user function on the shortest path
/// from the roots (in order) to a body that reads it, at the expression of that function that
/// leads there.
fn restricted_error(
    module: &CheckedModule,
    roots: &[usize],
    kind: RestrictedKind,
    entry: Entry,
) -> Diagnostic {
    let (rule, advice) = match kind {
        RestrictedKind::Clock => (
            "Bench.now runs only under tsuzuri bench",
            "call it only from bench declarations and from functions that only benchmarks use",
        ),
        RestrictedKind::Counter => (
            "Alloc reads the counters of the counting allocator, which only tsuzuri test and builds with --allocator counting link",
            if entry == Entry::BenchRunner {
                "count the allocations of a bench with tsuzuri bench --allocs instead"
            } else {
                "build with --allocator counting, or call it only from tests and from functions that only tests use"
            },
        ),
    };
    let mut previous: BTreeMap<usize, Option<usize>> = BTreeMap::new();
    let mut queue = std::collections::VecDeque::new();
    let mut visit = |id: usize, from: Option<usize>, queue: &mut std::collections::VecDeque<_>| {
        if let std::collections::btree_map::Entry::Vacant(slot) = previous.entry(id) {
            slot.insert(from);
            queue.push_back(id);
        }
    };
    for &root in roots {
        visit(root, None, &mut queue);
    }
    let mut found = None;
    while let Some(id) = queue.pop_front() {
        let mut callees = Vec::new();
        let mut restricted = Restricted::default();
        references(
            &module.functions[id].body,
            module,
            &mut callees,
            &mut restricted,
        );
        if restricted.has(kind) {
            found = Some(id);
            break;
        }
        for callee in callees {
            visit(callee, Some(id), &mut queue);
        }
    }
    let Some(found) = found else {
        return Diagnostic::of(
            DiagnosticKind::BenchClockOutsideBench,
            format!("{rule}; {advice}"),
            Span::default(),
        );
    };
    let mut path = vec![found];
    while let Some(Some(id)) = previous.get(path.last().unwrap()) {
        path.push(*id);
    }
    path.reverse();
    let root = path[0];
    let root_name = if let Some(test) = module.tests.iter().find(|test| test.function == root) {
        format!("test {:?}", test.name)
    } else if let Some((ty, _)) = module.user_drops.iter().find(|(_, drop)| **drop == root) {
        format!("the Drop instance of `{}`", ty.display(&module.types()))
    } else if let Some(name) = source_function_name(&module.functions[root]) {
        let export = if module.functions[root].exported {
            "export "
        } else {
            ""
        };
        format!("{export}`{name}`")
    } else if module.entry == Some(root) {
        "the top-level code".to_owned()
    } else {
        format!("`{}`", module.functions[root].qualified_name())
    };
    let named = (1..path.len())
        .rev()
        .find(|&index| source_function_name(&module.functions[path[index]]).is_some())
        .unwrap_or(0);
    let next = path.get(named + 1).copied();
    let function = &module.functions[path[named]];
    let span = restricted_use(&function.body, module, next, kind)
        .filter(|span| *span != Span::default())
        .unwrap_or(function.span);
    let message = match source_function_name(function) {
        Some(name) if named > 0 => {
            format!("{rule}, but {root_name} reaches it through `{name}`; {advice}")
        }
        _ => format!("{rule}, but {root_name} reads it; {advice}"),
    };
    Diagnostic::of(DiagnosticKind::BenchClockOutsideBench, message, span)
}

/// `Module.name` of a function written in user code, for diagnostics; `None` for tests, lambdas,
/// and generated functions.
fn source_function_name(function: &CheckedFunction) -> Option<String> {
    let name = function
        .name
        .split_once(".$mono.")
        .map_or(function.name.as_str(), |(name, _)| name);
    (function.origin.module == ModuleOrigin::User
        && function.origin.test.is_none()
        && function.origin.bench.is_none()
        && !function.module.starts_with('$')
        && !name.contains('$'))
    .then(|| format!("{}.{name}", function.module))
}

/// The span of the first expression of `expression`, in tree order, that refers to function
/// `target`, or that reads the restricted resource if `target` is `None`.
fn restricted_use(
    expression: &TypedExpr,
    module: &CheckedModule,
    target: Option<usize>,
    kind: RestrictedKind,
) -> Option<Span> {
    let mut callees = Vec::new();
    let mut restricted = Restricted::default();
    direct_references(expression, module, &mut callees, &mut restricted);
    let refers = match target {
        Some(target) => callees.contains(&target),
        None => restricted.has(kind),
    };
    if refers {
        return Some(expression.span);
    }
    expression
        .children()
        .into_iter()
        .find_map(|child| restricted_use(child, module, target, kind))
}

/// Record and union types, generic instances included, reachable from
/// user-origin type declarations and emitted functions, including those
/// nested in other types' fields, payloads, and phantom type arguments,
/// in deterministic order.
fn named_types(module: &CheckedModule, emitted: &[bool]) -> BTreeSet<Type> {
    let mut pending = Vec::new();
    for (id, record) in module.records.iter().enumerate() {
        if record.parameters.is_empty() && record.origin == ModuleOrigin::User {
            for ty in module.types().record_fields(id, &[]) {
                visit_type_records_unions(&ty, &mut pending);
            }
        }
    }
    for (id, union) in module.unions.iter().enumerate() {
        if union.parameters.is_empty() && union.origin == ModuleOrigin::User {
            for ty in module.types().union_payloads(id, &[]).into_iter().flatten() {
                visit_type_records_unions(&ty, &mut pending);
            }
        }
    }
    for (function, _) in module
        .functions
        .iter()
        .zip(emitted)
        .filter(|(_, emitted)| **emitted)
    {
        collect_function_types(function, &mut pending);
    }
    let mut instances = BTreeSet::new();
    while let Some(ty) = pending.pop() {
        let nested: Vec<_> = match &ty {
            Type::Record(id, arguments) => module.types().record_fields(*id, arguments),
            Type::Union(id, arguments) => module
                .types()
                .union_payloads(*id, arguments)
                .into_iter()
                .flatten()
                .collect(),
            _ => unreachable!("only record and union types are pending"),
        };
        if instances.insert(ty) {
            nested
                .iter()
                .for_each(|ty| visit_type_records_unions(ty, &mut pending));
        }
    }
    instances
}

fn abi_type(ty: &Type) -> String {
    match ty {
        Type::Integer(8 | 16 | 32, _) | Type::Bool => "i32".into(),
        Type::Integer(64, _) => "i64".into(),
        Type::Binary(32) => "float".into(),
        Type::Binary(64) => "double".into(),
        Type::Unit => "void".into(),
        Type::Handle(..) | Type::FnPtr(_) => "ptr".into(),
        Type::Reference(inner, false)
            if matches!(inner.as_ref(), Type::Handle(..) | Type::Record(..)) =>
        {
            "ptr".into()
        }
        _ => unreachable!("the type checker enforces scalar exports"),
    }
}

pub fn io_entry(module: &CheckedModule) -> bool {
    let Some(main) = module.entry.map(|id| &module.functions[id]) else {
        return false;
    };
    let Type::Record(id, arguments) = &main.signature.result else {
        return false;
    };
    main.parameters.is_empty()
        && module.records[*id].origin == ModuleOrigin::Std
        && module.records[*id].name == "IO.IO"
        && arguments.len() == 1
        && module.types().record_fields(*id, arguments)
            == [Type::function(vec![Type::Unit], arguments[0].clone())]
}

/// Whether IR calls the socket runtime of the standard Net module, `src/runtime/net.c` (E09).
pub fn uses_net(ir: &str) -> bool {
    ir.contains("@tsuzuri_net_")
}

/// Whether the program can reach a socket primitive of the standard Net module: the functions that become `@tsuzuri_net_`
/// declarations in its IR, and imports of `tsuzuri_net` under `--wasm-feature net` (E09 Phase 3). It looks where the
/// IR does, so that the bindings, which are made without IR, agree with the `.wasm` on whether the module has them.
pub fn reaches_net(module: &CheckedModule) -> bool {
    fn mentions(expression: &TypedExpr) -> bool {
        matches!(
            &expression.kind,
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if matches!(
                    instance.builtin,
                    Builtin::NetResolve
                        | Builtin::NetOpen
                        | Builtin::NetAccept
                        | Builtin::NetRead
                        | Builtin::NetReadInto
                        | Builtin::NetWrite
                        | Builtin::NetOpenCtx
                        | Builtin::NetAcceptCtx
                        | Builtin::NetReadCtx
                        | Builtin::NetReadIntoCtx
                        | Builtin::NetWriteCtx
                        | Builtin::NetWriteVectored
                        | Builtin::NetWriteVectoredCtx
                        | Builtin::NetOpenUnix
                        | Builtin::NetOpenUnixCtx
                        | Builtin::NetAcceptUnix
                        | Builtin::NetAcceptUnixCtx
                        | Builtin::NetSendFile
                        | Builtin::NetClose
                        | Builtin::NetOption
                        | Builtin::NetClassify
                )
        ) || expression.children().into_iter().any(mentions)
    }
    reachable_functions(module, None, false)
        .into_iter()
        .any(|id| mentions(&module.functions[id].body))
}

/// Whether the program can start a tzroutine (TZ02): a user function (tests and benches included)
/// or a std function that the program reaches holds a `tzroutine { }` or refers to a builtin that
/// spawns (`Builtin::spawns`). Only then do the boundaries wait for the tzroutines spawned in them,
/// so the IR of every other program stays the same.
pub fn spawns(module: &CheckedModule) -> bool {
    let reachable = reachable_functions(module, None, true);
    module.functions.iter().enumerate().any(|(id, function)| {
        (function.origin.module == ModuleOrigin::User || reachable.contains(&id))
            && expression_spawns(&function.body)
    })
}

fn expression_spawns(expression: &TypedExpr) -> bool {
    match &expression.kind {
        TypedExprKind::RoutineGo(_) => true,
        TypedExprKind::Function(FunctionRef::Builtin(instance)) if instance.builtin.spawns() => {
            true
        }
        // TZ11: `Routine.scope`, whose calls are parallel operations.
        TypedExprKind::Parallel(operation, _) if operation.spawns() => true,
        _ => expression.children().into_iter().any(expression_spawns),
    }
}

/// Whether a user function (tests and benches included) or a std function that the program reaches
/// calls `Parallel.*` (TZ11), whose chunks run on helper tzroutines in a native program that uses
/// the tzroutine runtime.
fn scheduler_parallel(module: &CheckedModule) -> bool {
    let reachable = reachable_functions(module, None, true);
    module.functions.iter().enumerate().any(|(id, function)| {
        (function.origin.module == ModuleOrigin::User || reachable.contains(&id))
            && expression_parallel(&function.body)
    })
}

fn expression_parallel(expression: &TypedExpr) -> bool {
    match &expression.kind {
        TypedExprKind::Parallel(operation, _) if !operation.is_scope() => true,
        _ => expression.children().into_iter().any(expression_parallel),
    }
}

/// Whether a thread of the program can wait in the tzroutine runtime (TZ03): it spawns, or a
/// function that it reaches uses a `Channel`.
pub fn waits(module: &CheckedModule) -> bool {
    let reachable = reachable_functions(module, None, true);
    module.functions.iter().enumerate().any(|(id, function)| {
        (function.origin.module == ModuleOrigin::User || reachable.contains(&id))
            && expression_waits(&function.body)
    })
}

/// Whether the program uses the waits of the tzroutine runtime (TZ06): it waits (`waits`), or a
/// function that it reaches uses a timer (TZ05) or a sync type of TZ06. Then `Mutex.with_lock` is
/// the runtime's lock, which a tzroutine may hold while it waits; every other program keeps the
/// lock of F10 on WebAssembly (natively every program uses the runtime's lock since TZ12).
pub fn uses_tzroutine(module: &CheckedModule) -> bool {
    let reachable = reachable_functions(module, None, true);
    module.functions.iter().enumerate().any(|(id, function)| {
        (function.origin.module == ModuleOrigin::User || reachable.contains(&id))
            && expression_uses_tzroutine(&function.body)
    })
}

/// M09: whether the program reaches a `MainThread` builtin.
pub fn uses_main_thread(module: &CheckedModule) -> bool {
    fn mentions(expression: &TypedExpr) -> bool {
        matches!(
            &expression.kind,
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin.is_main_thread()
        ) || expression.children().into_iter().any(mentions)
    }
    let reachable = reachable_functions(module, None, true);
    module.functions.iter().enumerate().any(|(id, function)| {
        (function.origin.module == ModuleOrigin::User || reachable.contains(&id))
            && mentions(&function.body)
    })
}

/// M10: whether the program reaches `ObjC.pool`.
pub fn uses_autorelease_pool(module: &CheckedModule) -> bool {
    fn mentions(expression: &TypedExpr) -> bool {
        matches!(
            &expression.kind,
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if instance.builtin == Builtin::ObjcWithAutoreleasePool
        ) || expression.children().into_iter().any(mentions)
    }
    let reachable = reachable_functions(module, None, true);
    module.functions.iter().enumerate().any(|(id, function)| {
        (function.origin.module == ModuleOrigin::User || reachable.contains(&id))
            && mentions(&function.body)
    })
}

/// M23: whether the program makes a weak reference (`ObjC.weak`, `ObjC.dup_weak`) in a user
/// function or in a function that the program reaches.
pub fn uses_weak_references(module: &CheckedModule) -> bool {
    fn mentions(expression: &TypedExpr) -> bool {
        matches!(
            &expression.kind,
            TypedExprKind::Function(FunctionRef::Builtin(instance))
                if matches!(instance.builtin, Builtin::ObjcWeak | Builtin::ObjcCopyWeak)
        ) || expression.children().into_iter().any(mentions)
    }
    let reachable = reachable_functions(module, None, true);
    module.functions.iter().enumerate().any(|(id, function)| {
        (function.origin.module == ModuleOrigin::User || reachable.contains(&id))
            && mentions(&function.body)
    })
}

/// M04: whether any reached or user function owns an `ObjC.Block` value (whose drop calls
/// `_Block_release`, incompatible with `--trap-mode return` unwinding).
pub fn uses_objc_blocks(module: &CheckedModule) -> bool {
    let types = module.types();
    if !module
        .records
        .iter()
        .any(|record| record.origin == ModuleOrigin::Std && record.name == "ObjC.Block")
    {
        return false;
    }
    let reachable = reachable_functions(module, None, true);
    module.functions.iter().enumerate().any(|(id, function)| {
        if !(function.origin.module == ModuleOrigin::User || reachable.contains(&id)) {
            return false;
        }
        if function
            .signature
            .parameters
            .iter()
            .chain(std::iter::once(&function.signature.result))
            .any(|ty| ty.holds_objc_block(&types))
        {
            return true;
        }
        let mut pending = vec![&function.body];
        while let Some(expr) = pending.pop() {
            if expr.ty.holds_objc_block(&types) {
                return true;
            }
            pending.extend(expr.children());
        }
        false
    })
}

/// PB28: whole-program code-generation traits that depend on every function body (not only reached
/// ones) across `driver` and `llvm`, computed in a single reachability pass. A reduced build is
/// accepted only when these bits match the full analysis.
pub(crate) fn program_build_flags(module: &CheckedModule) -> u32 {
    const BIT_SPAWNS: u32 = 1 << 0;
    const BIT_PARALLEL: u32 = 1 << 1;
    const BIT_WAITS: u32 = 1 << 2;
    const BIT_TZROUTINE: u32 = 1 << 3;
    const BIT_MAIN_THREAD: u32 = 1 << 4;
    const BIT_AUTORELEASE_POOL: u32 = 1 << 5;
    const BIT_WEAK_REFS: u32 = 1 << 6;
    const BIT_OBJC_BLOCKS: u32 = 1 << 7;
    const BIT_ANCHOR: u32 = 1 << 8;
    const BIT_NET: u32 = 1 << 9;
    const BIT_DOMAIN: u32 = 1 << 10;
    const BIT_CPU: u32 = 1 << 11;
    const BIT_HOST_ABI: u32 = 1 << 12;

    let mut bits = 0u32;
    let reachable_with_benches = reachable_functions(module, None, true);
    let has_objc_block_type = module
        .records
        .iter()
        .any(|record| record.origin == ModuleOrigin::Std && record.name == "ObjC.Block");
    let types = module.types();
    let mut stack = Vec::new();
    for (id, function) in module.functions.iter().enumerate() {
        if function.origin.cpu != 0 {
            bits |= BIT_CPU;
        }
        if !(function.origin.module == ModuleOrigin::User || reachable_with_benches.contains(&id)) {
            continue;
        }
        if has_objc_block_type
            && (bits & BIT_OBJC_BLOCKS) == 0
            && function
                .signature
                .parameters
                .iter()
                .chain(std::iter::once(&function.signature.result))
                .any(|ty| ty.holds_objc_block(&types))
        {
            bits |= BIT_OBJC_BLOCKS;
        }
        stack.push(&function.body);
        while let Some(expr) = stack.pop() {
            if has_objc_block_type
                && (bits & BIT_OBJC_BLOCKS) == 0
                && expr.ty.holds_objc_block(&types)
            {
                bits |= BIT_OBJC_BLOCKS;
            }
            match &expr.kind {
                TypedExprKind::RoutineGo(_) => {
                    bits |= BIT_SPAWNS | BIT_WAITS | BIT_TZROUTINE;
                }
                TypedExprKind::SelectWait(_) => {
                    bits |= BIT_WAITS | BIT_TZROUTINE;
                }
                TypedExprKind::Parallel(operation, _) => {
                    if operation.spawns() {
                        bits |= BIT_SPAWNS | BIT_WAITS | BIT_TZROUTINE;
                    } else if !operation.is_scope() {
                        bits |= BIT_PARALLEL;
                    }
                }
                TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                    let builtin = instance.builtin;
                    if builtin.spawns() {
                        bits |= BIT_SPAWNS | BIT_WAITS | BIT_TZROUTINE;
                    }
                    if builtin.is_channel() {
                        bits |= BIT_WAITS | BIT_TZROUTINE;
                    }
                    if (builtin.is_timer() && builtin.length_nanoseconds().is_none())
                        || builtin.is_wait()
                    {
                        bits |= BIT_TZROUTINE;
                    }
                    if builtin.is_main_thread() {
                        bits |= BIT_MAIN_THREAD;
                    }
                    if builtin == Builtin::ObjcWithAutoreleasePool {
                        bits |= BIT_AUTORELEASE_POOL;
                    }
                    if matches!(builtin, Builtin::ObjcWeak | Builtin::ObjcCopyWeak) {
                        bits |= BIT_WEAK_REFS;
                    }
                    if builtin.is_anchor() {
                        bits |= BIT_ANCHOR;
                    }
                }
                _ => {}
            }
            stack.extend(expr.children());
        }
    }
    if reaches_net(module) {
        bits |= BIT_NET;
    }
    if !crate::check::domain_calls(module).is_empty() {
        bits |= BIT_DOMAIN;
    }
    if host_abi::uses_host_abi(module) {
        bits |= BIT_HOST_ABI;
    }
    bits
}

/// W23: whether the program reaches any `Anchor` builtin.
pub fn uses_anchor(module: &CheckedModule) -> bool {
    let reachable = reachable_functions(module, None, true);
    module.functions.iter().enumerate().any(|(id, function)| {
        (function.origin.module == ModuleOrigin::User || reachable.contains(&id))
            && expression_uses_anchor(&function.body)
    })
}

fn expression_uses_anchor(expression: &TypedExpr) -> bool {
    match &expression.kind {
        TypedExprKind::Function(FunctionRef::Builtin(instance)) if instance.builtin.is_anchor() => {
            true
        }
        _ => expression
            .children()
            .into_iter()
            .any(expression_uses_anchor),
    }
}

fn expression_uses_tzroutine(expression: &TypedExpr) -> bool {
    match &expression.kind {
        TypedExprKind::RoutineGo(_) | TypedExprKind::SelectWait(_) => true,
        TypedExprKind::Parallel(operation, _) if operation.spawns() => true,
        // The lengths (`Time.second()`) are constants, which use no scheduler.
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin.spawns()
                || instance.builtin.is_channel()
                || (instance.builtin.is_timer()
                    && instance.builtin.length_nanoseconds().is_none())
                || instance.builtin.is_wait() =>
        {
            true
        }
        _ => expression
            .children()
            .into_iter()
            .any(expression_uses_tzroutine),
    }
}

fn expression_waits(expression: &TypedExpr) -> bool {
    match &expression.kind {
        TypedExprKind::RoutineGo(_) | TypedExprKind::SelectWait(_) => true,
        TypedExprKind::Parallel(operation, _) if operation.spawns() => true,
        TypedExprKind::Function(FunctionRef::Builtin(instance))
            if instance.builtin.spawns() || instance.builtin.is_channel() =>
        {
            true
        }
        _ => expression.children().into_iter().any(expression_waits),
    }
}

/// Whether the entry is a `def main`, which the checker allows only as `unit -> i32` or
/// `Array<string> -> i32`; its result is the process exit code.
pub fn main_entry(module: &CheckedModule) -> bool {
    module
        .entry
        .is_some_and(|id| module.functions[id].name == "main")
}

/// Whether `main` takes the command-line arguments.
pub fn main_arguments(module: &CheckedModule) -> bool {
    main_entry(module)
        && module.entry.is_some_and(|id| {
            matches!(
                module.functions[id].signature.parameters.as_slice(),
                [Type::Array(_)]
            )
        })
}

/// Whether the entry returns the process exit code: a `def main`, or an `IO<i32>` entry (E08 D9).
pub fn exit_code_entry(module: &CheckedModule) -> bool {
    main_entry(module)
        || io_entry(module)
            && module
                .entry
                .is_some_and(|id| match &module.functions[id].signature.result {
                    Type::Record(_, arguments) => arguments[0] == Type::Integer(32, true),
                    _ => false,
                })
}

fn validate_main(module: &CheckedModule) -> Result<(), Diagnostic> {
    let main = module
        .entry
        .map(|id| &module.functions[id])
        .ok_or_else(|| {
            Diagnostic::of(DiagnosticKind::EntryPointMissing,
                "an executable requires top-level entry-point code or 'def main' in Main.tz; use '--emit object' for a library",
                Span::default(),
            )
        })?;
    if !main_entry(module)
        && !io_entry(module)
        && !main.signature.result.is_scalar()
        && !matches!(
            main.signature.result,
            Type::Unit | Type::String | Type::Utf8String
        )
    {
        return Err(Diagnostic::of(
            DiagnosticKind::EntryPointResultType,
            "top-level entry-point code must end with IO<T>, a number, bool, char, utf8char, unit, string, or utf8string",
            main.span,
        ));
    }
    Ok(())
}

struct LoopTargets {
    exit: String,
    advance: String,
    scope_base: usize,
    temporary_base: usize,
}

/// Where a raised exception goes: the slot that receives its code, the block
/// that handles it, and the scopes and temporaries it leaves.
struct TryTarget {
    handler: String,
    slot: String,
    scope_base: usize,
    temporary_base: usize,
}

/// Merge target for early `return` inside the body of an `@ensures`-checked function (B11).
/// `scope_base` is the scope depth before the body's own scope is opened (GC63).
#[derive(Clone)]
struct EnsuresTarget {
    slot: String,
    exit: String,
    scope_base: usize,
    temporary_base: usize,
}

struct FunctionEmitter<'a, 'b> {
    module: &'a CheckedModule,
    function: &'a CheckedFunction,
    function_id: usize,
    native_windows: bool,
    symbol: String,
    specializations: &'b mut Specializations,
    saved_body: call_specialization::SavedBody,
    known_closures: BTreeMap<usize, ClosureTarget>,
    known_field_closures: BTreeMap<(usize, Vec<usize>), ClosureTarget>,
    borrowed_locals: BTreeSet<usize>,
    /// Active `for` loop element locals, whose backing collection remains borrowed for the whole
    /// loop body (distinguishing them from pattern-bound views in `borrowed_locals`, GD67).
    loop_items: BTreeSet<usize>,
    /// The slots of the closures that the calls around this point use where they are, once they have
    /// evaluated arguments that take them. A read there copies the closure instead of moving it.
    lent_closures: Vec<String>,
    readonly_byval_locals: BTreeSet<usize>,
    borrowed_field_paths: BTreeMap<usize, Vec<Vec<usize>>>,
    borrowed_slot_paths: BTreeMap<String, Vec<Vec<usize>>>,
    owned_callback_captures: BTreeMap<(usize, Vec<usize>), (ClosureTarget, Vec<usize>)>,
    preserve_borrowed_fields: bool,
    mutable_locals: BTreeSet<usize>,
    self_tail_slots: BTreeMap<usize, String>,
    mutated_locals: BTreeSet<usize>,
    single_use: BTreeSet<usize>,
    last_uses: last_use::LastUses,
    moving_bindings: BTreeSet<usize>,
    staying: BTreeSet<usize>,
    staying_arrays: BTreeSet<usize>,
    staying_vecs: BTreeMap<usize, usize>,
    buffer_bytes: usize,
    /// The estimated bytes of the literals that `frame_value` has put on the stack so far.
    frame_bytes_used: usize,
    /// Above zero while the frames being made may share a candidate list with others, or outlive
    /// an assignment; they get no lifetime markers (see `slots_bytes`).
    unmarked_frames: usize,
    heap_initializer: bool,
    array_heap_initializer: bool,
    /// PM29 Phase 2: `Some(max_pushes)` while emitting the direct initializer of a non-escaping
    /// `staying_vecs` local; `None` everywhere else.
    vec_max_pushes: Option<usize>,
    ranges: crate::ranges::RangeFacts,
    self_tail: Option<crate::self_tail::Plan>,
    borrowed_worker: bool,
    builtins: &'b mut Builtins,
    intrinsics: &'b mut BTreeSet<String>,
    lines: Vec<String>,
    allocas: Vec<String>,
    return_exits: return_slot::Exits,
    debug_declarations: Vec<String>,
    debug_scope: Option<usize>,
    debug_switch: bool,
    /// The slot, or the storage that a loop or a `match` lends, of each local that has an address.
    locals: BTreeMap<usize, String>,
    /// The value of each local that has no slot (PB16): an immutable binding of a register type
    /// that the body neither lends, assigns nor captures (`holds_value`). A local is in `locals` or
    /// here.
    ssa_locals: BTreeMap<usize, String>,
    /// PB45: whether the function prologue jumps to `%loop` with `%pN` parameter phis (self-tail
    /// recursion or `-g` debug info); `false` binds `%argN` directly in `entry`.
    has_loop_prologue: bool,
    /// PB45: immutable SSA value names proven at creation to hold no heap allocation (static
    /// string/byte literals, stack-formatted integer strings, inline SSO literals, and PM12
    /// stack-promoted `Copy`-element arrays). Never includes `concat_into`, `phi`, or `load`.
    unowned_ssa: BTreeSet<String>,
    /// PB45: non-mutated stack slots whose stored value is statically non-heap-owning.
    unowned_slots: BTreeSet<String>,
    /// PR57: slots unconditionally moved out in the current basic block (cleared in `begin`,
    /// removed on bind/assign); `drop_slot` skips them to avoid dead `@tz.free(null)` calls.
    moved_slots: BTreeSet<String>,
    /// PR62: which locals need neither a zero store nor a drop where they have moved, and what the
    /// body written so far has moved.
    drop_plan: drop_plan::DropPlan,
    written_moves: BTreeMap<usize, drop_plan::WrittenMoves>,
    /// The slot in which the audit notes the moves of each static local that the body has come to.
    audited_moves: BTreeMap<usize, String>,
    /// PR63: whether a local may take over the slot of another one, and whether the plan has failed
    /// for a local that gave its slot away, so that `emit` has to write the body without that.
    hands_over: bool,
    plan_failed: bool,
    givers: BTreeSet<usize>,
    /// PR63: the slots of locals in which branches that are being written meet.
    meeting_slots: BTreeSet<String>,
    /// PR63: the slots of the elements of each tuple that has no slot for all of it.
    part_slots: BTreeMap<usize, Vec<String>>,
    /// PR63: the slot of each parameter that keeps its value from round to round of a self tail call,
    /// and the stores of the entry block that fill them.
    homes: BTreeMap<usize, String>,
    entry_lines: Vec<String>,
    /// PR63: whether a round gives one of the `homes` another value.
    homes_written: bool,
    /// PR64: how the function returns its result, if a part of it comes back in the storage of a
    /// parameter.
    convention: Option<std::sync::Arc<inplace::Convention>>,
    /// PR64: where the pointers to parts of slots point.
    part_spots: BTreeMap<String, inplace::Spot>,
    /// PR64: whether the next block to write is at the end of the body.
    ends_body: bool,
    /// Whether `drop_value` traps if the value owns something, instead of dropping it.
    auditing: bool,
    /// PR44: single-use immutable `let fields = String.split sep text` bindings deferred into a
    /// non-escaping `for field in fields` zero-copy scan loop in the same block.
    deferred_splits: BTreeMap<usize, DeferredSplitLoop>,
    /// PR44: non-escaping immutable `let s = a + b` bindings used only in string comparisons and
    /// `.length`/`String.len`, materialized as two `%tz.string` stack slots without heap copying.
    virtual_concats: BTreeMap<usize, VirtualConcat2>,
    /// PR43: immutable `!local.mutable` local initializers in this function for effect resolution.
    immutable_inits: BTreeMap<usize, TypedExpr>,
    /// The locals that keep a slot whatever their type (`escape::addressed_locals`); `None` in an
    /// emitter that `emit` does not drive, where every binding keeps its slot.
    addressed_locals: Option<BTreeSet<usize>>,
    next_value: usize,
    next_block: usize,
    block: String,
    back_edges: Vec<(String, Vec<String>)>,
    scopes: Vec<Vec<drop_plan::Owned>>,
    loop_targets: Vec<LoopTargets>,
    try_targets: Vec<TryTarget>,
    has_early_return: bool,
    ensures_target: Option<EnsuresTarget>,
    /// The code slots of the exceptions that enclosing handlers are handling.
    caught: Vec<String>,
    temporaries: Vec<(Type, String, Vec<Frame>)>,
    /// Stack parts that each slot and local (including match aliases) may hold.
    frame_slots: BTreeMap<String, Vec<Frame>>,
    frame_locals: BTreeMap<usize, Vec<Frame>>,
    globals: &'b mut Globals,
    current_span: Span,
    /// The span that debug locations use instead of `current_span` (G16 D7).
    debug_span: Option<Span>,
    trap_kind: Option<TrapKind>,
    drop_pending: Option<recursive::DropPending>,
    clone_pending: Option<recursive::ClonePending>,
    /// Whether this body counts coverage regions: a counted user function of a covered runner.
    counted: bool,
    /// Whether the integer overflow report covers this body's arithmetic (A23).
    overflow_counted: bool,
    /// Whether implicit copies count for the debug inventory check: only in bodies that `emit` writes.
    #[cfg(debug_assertions)]
    note_copies: bool,
}

impl Drop for FunctionEmitter<'_, '_> {
    fn drop(&mut self) {
        let saved = std::mem::take(&mut self.saved_body);
        self.specializations.restore_body(saved);
    }
}

struct BorrowedCall {
    target: ClosureTarget,
    symbol: String,
    captures: Vec<String>,
    /// The length of `FunctionEmitter::lent_closures` without the closure that holds the captures, if
    /// it is there.
    lent: Option<usize>,
    cleanup: Vec<(Type, String, Vec<Frame>)>,
}

struct DeferredSplitLoop {
    split_fn_id: usize,
    sep_slot: String,
    txt_slot: String,
}

#[derive(Clone)]
struct VirtualConcat2 {
    s0_slot: String,
    s1_slot: String,
    total_len: String,
}

#[path = "llvm/constants.rs"]
mod constants;
use constants::static_definition;
#[path = "llvm/emitter_expr.rs"]
mod emitter_expr;

fn numeric_kind(ty: &Type) -> u16 {
    match ty {
        Type::Binary(16) => 0,
        Type::Binary(32) => 1,
        Type::Binary(64) => 2,
        Type::Binary(128) => 3,
        Type::Decimal(32) => 4,
        Type::Decimal(64) => 5,
        Type::Decimal(128) => 6,
        Type::Integer(bits, signed) => 16 + (bits / 8).ilog2() as u16 + if *signed { 0 } else { 8 },
        _ => unreachable!("numeric type checked"),
    }
}

fn export_wrapper(function: &CheckedFunction, target_name: &str, module: &CheckedModule) -> String {
    named_wrapper(
        function,
        target_name,
        module,
        &format!("tz_{}", function.name),
    )
}

/// The C-ABI wrapper `symbol` of a function with scalar parameters and result.
fn named_wrapper(
    function: &CheckedFunction,
    target_name: &str,
    module: &CheckedModule,
    symbol: &str,
) -> String {
    let parameters = function
        .signature
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| format!("{} %arg{index}", abi_type(ty)))
        .collect::<Vec<_>>()
        .join(", ");
    let result = &function.signature.result;
    let mut output = format!(
        "define {} @{symbol}({parameters}) nounwind {{\nentry:\n",
        abi_type(result)
    );
    let mut arguments = Vec::new();
    for (index, ty) in function.signature.parameters.iter().enumerate() {
        if *ty == Type::Bool {
            let _ = writeln!(output, "  %b{index} = icmp ne i32 %arg{index}, 0");
            arguments.push(format!("i1 %b{index}"));
        } else if let Type::Integer(bits @ (8 | 16), _) = ty {
            let _ = writeln!(output, "  %n{index} = trunc i32 %arg{index} to i{bits}");
            arguments.push(format!("i{bits} %n{index}"));
        } else if matches!(ty, Type::Reference(inner, false) if matches!(inner.as_ref(), Type::Handle(..)))
        {
            // The host passes the handle itself, and a borrow of it is the address of a slot.
            let _ = writeln!(
                output,
                "  %h{index} = alloca ptr, align 8\n  store ptr %arg{index}, ptr %h{index}"
            );
            arguments.push(format!("ptr %h{index}"));
        } else {
            arguments.push(format!("{} %arg{index}", llvm_type(ty, module)));
        }
    }
    let _ = writeln!(
        output,
        "  %result = call fastcc {} @tz.fn.{target_name}({})",
        llvm_type(result, module),
        arguments.join(", ")
    );
    match result {
        Type::Bool => output.push_str("  %bool = zext i1 %result to i32\n  ret i32 %bool\n"),
        Type::Unit => output.push_str("  ret void\n"),
        Type::Integer(bits @ (8 | 16), signed) => {
            let _ = writeln!(
                output,
                "  %wide = {} i{bits} %result to i32\n  ret i32 %wide",
                if *signed { "sext" } else { "zext" }
            );
        }
        _ => {
            let _ = writeln!(output, "  ret {} %result", llvm_type(result, module));
        }
    }
    output.push_str("}\n\n");
    output
}

fn saturating_cast(
    from: u16,
    bits: u16,
    signed: bool,
    intrinsics: &mut BTreeSet<String>,
) -> String {
    let sign = if signed { "s" } else { "u" };
    let intrinsic = format!("llvm.fpto{sign}i.sat.i{bits}.f{from}");
    let source = if from == 32 { "float" } else { "double" };
    intrinsics.insert(format!("declare i{bits} @{intrinsic}({source})"));
    intrinsic
}

/// The LLVM instruction of `Int.wrapping_add`, `wrapping_sub` or `wrapping_mul`.
fn wrapping_instruction(builtin: Builtin) -> &'static str {
    match builtin {
        Builtin::IntWrappingAdd => "add",
        Builtin::IntWrappingSub => "sub",
        _ => "mul",
    }
}

/// The LLVM symbol of a builtin instance: `@tz.builtin.name`, followed for a
/// polymorphic builtin by its type arguments as unquoted, injective names.
fn builtin_symbol(instance: &BuiltinInstance, module: &CheckedModule) -> String {
    let name = instance.builtin.name();
    let mut symbol = format!(
        "@tz.builtin.{}",
        name.strip_prefix("$builtin.").unwrap_or(name)
    );
    if !instance.types.is_empty() {
        symbol.push('.');
        symbol.push_str(
            &instance
                .types
                .iter()
                .map(|ty| mangled_type(ty, module))
                .collect::<Vec<_>>()
                .join("$C"),
        );
    }
    symbol
}

/// `canonical_type` spelled with LLVM identifier characters only: `->`, `[`, `]`, `,`, and the
/// `+` of a dyn type's markers (A29) become `$A`, `$L`, `$R`, `$C`, and `$P`. A canonical type
/// holds a `$` in two kinds of names only. One is the implicit union of a multi-case active
/// pattern, `Main.Active$active$C$P$total$result` (`src/parse_control.rs`): it starts with
/// `.Active$active$` after the module, ends with `$total$result`, and holds only uppercase case
/// names between `$`s, none of the escaped characters. So a case named `C` or `P` reads back one
/// way only. The other is the declaration behind an anonymous union (A24), `$anonymous.Union$2`
/// to `$anonymous.Union$32`, where every `$` is followed by a lowercase letter or a digit, never
/// by an escape letter. So the escapes keep the spelling injective. Like `canonical_type`, it
/// spells the `codegen_identity`: a pure function type is `pure.fn$L...$R`, and the convention
/// variants of a type share one symbol, as the `Builtins` keys share one instance.
fn mangled_type(ty: &Type, module: &CheckedModule) -> String {
    canonical_type(ty, module)
        .replace("->", "$A")
        .replace('[', "$L")
        .replace(']', "$R")
        .replace(',', "$C")
        .replace('+', "$P")
}

/// Defines one builtin instance, whose callee type `ty` is concrete.
fn emit_builtin(
    instance: &BuiltinInstance,
    ty: &Type,
    module: &CheckedModule,
    intrinsics: &mut BTreeSet<String>,
    wasm: bool,
    debug_output: bool,
    globals: &mut Globals,
) -> String {
    let builtin = instance.builtin;
    let name = builtin.name();
    let symbol = builtin_symbol(instance, module);
    let count = builtin.scheme().parameters.len();
    let result = llvm_type(&ty.after_arguments(count), module);
    if builtin == Builtin::Unreachable {
        return format!(
            "define internal {result} {symbol}(i8 %unit) noreturn nounwind {{\n\
             entry:\n  call void @llvm.trap()\n  unreachable\n}}\n\n"
        );
    }
    #[cfg(test)]
    if let Some(definition) = test_builtin(instance, ty, &symbol, &result, module) {
        return definition;
    }
    match builtin {
        builtin if builtin.name().starts_with("Simd.") => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        builtin if builtin.name().starts_with("Math.") => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        builtin if builtin.is_bump_arena() => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        Builtin::GpuOpen
        | Builtin::GpuFeatures
        | Builtin::GpuRun
        | Builtin::GpuSelect
        | Builtin::GpuSelectOp
        | Builtin::GpuRunMap2
        | Builtin::GpuRunReduce
        | Builtin::GpuRunMatmul
        | Builtin::GpuLast
        | Builtin::GpuSurface
        | Builtin::GpuResize
        | Builtin::GpuPresent
        | Builtin::GpuSurfaceRelease => {
            gpu_host::emit(instance, module, intrinsics, globals, &symbol)
        }
        Builtin::DomainRun | Builtin::DomainMessage => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        Builtin::Hash
        | Builtin::HashMix
        | Builtin::DisplayQuoted
        | Builtin::SeqNext
        | Builtin::SeqState
        | Builtin::OwnedDrop
        | Builtin::Ignore
        | Builtin::BenchConsume
        | Builtin::Not
        | Builtin::BoolLikely
        | Builtin::BoolUnlikely
        | Builtin::OwnedFunction
        | Builtin::OwnedCall
        | Builtin::IOReadLine
        | Builtin::IOWrite
        | Builtin::OsRead
        | Builtin::OsArgs
        | Builtin::OsVersion
        | Builtin::OsExecutablePath
        | Builtin::OsWrite
        | Builtin::OsRandom
        | Builtin::OsClock
        | Builtin::OsSleep
        | Builtin::OsOpen
        | Builtin::OsHandle
        | Builtin::OsReadInto
        | Builtin::OsWriteSlice
        | Builtin::OsClose
        | Builtin::OsSpawn
        | Builtin::OsMap
        | Builtin::OsUnmap
        | Builtin::TensorCodecToBytes
        | Builtin::TensorCodecOfBytes
        | Builtin::TensorIOMmapSlice
        | Builtin::NetResolve
        | Builtin::NetOpen
        | Builtin::NetAccept
        | Builtin::NetRead
        | Builtin::NetReadInto
        | Builtin::NetWrite
        | Builtin::NetOpenCtx
        | Builtin::NetAcceptCtx
        | Builtin::NetReadCtx
        | Builtin::NetReadIntoCtx
        | Builtin::NetWriteCtx
        | Builtin::NetWriteVectored
        | Builtin::NetWriteVectoredCtx
        | Builtin::NetOpenUnix
        | Builtin::NetOpenUnixCtx
        | Builtin::NetAcceptUnix
        | Builtin::NetAcceptUnixCtx
        | Builtin::NetSendFile
        | Builtin::NetClose
        | Builtin::NetOption
        | Builtin::NetClassify => emit_typed_builtin(instance, ty, module, intrinsics, globals),
        Builtin::Default => {
            let init = match ty.after_arguments(count) {
                Type::Rational(bits) => format!("{{ i{bits} 0, i{bits} 1 }}"),
                _ => "zeroinitializer".into(),
            };
            format!(
                "define internal {result} {symbol}() nounwind {{\nentry:\n  ret {result} {init}\n}}\n"
            )
        }
        // Arena ids only need to be unique, so a monotonic increment suffices; the counter
        // publishes no other memory. Default wasm32 lowers the atomic to a plain add.
        // The clock is defined only by the C entry of `tsuzuri bench` (`runtime/bench-runner.c`);
        // `emit_program` rejects other outputs that reach it (G18 D3).
        Builtin::BenchNow => {
            intrinsics.insert("declare i64 @tsuzuri_bench_now()".into());
            format!(
                "define internal i64 {symbol}() nounwind {{\nentry:\n  %now = call i64 @tsuzuri_bench_now()\n  ret i64 %now\n}}\n\n"
            )
        }
        Builtin::AllocCounter => format!(
            "define internal i64 {symbol}(i64 %index) nounwind {{\nentry:\n  %count = call i64 @tz.heap.counter(i64 %index)\n  ret i64 %count\n}}\n\n"
        ),
        Builtin::GenSeed => format!(
            "define internal i64 {symbol}() nounwind {{\nentry:\n  ret i64 {}\n}}\n\n",
            globals.seed.unwrap_or(DEFAULT_PROPERTY_SEED) as i64
        ),
        Builtin::ArenaNextId => {
            let weights = globals.trap_branch_weights();
            format!(
                "@tz.arena.next_id = internal global i64 0, align 8\n\n\
                 define internal i64 {symbol}() nounwind {{\n\
                 entry:\n  %previous = atomicrmw add ptr @tz.arena.next_id, i64 1 monotonic, align 8\n  \
                 %id = add i64 %previous, 1\n  %valid = icmp sgt i64 %id, 0\n  \
                 br i1 %valid, label %done, label %exhausted, !prof !{weights}\n\
                 exhausted:\n  call void @llvm.trap()\n  unreachable\n\
                 done:\n  ret i64 %id\n}}\n\n"
            )
        }
        // The generated tables live in `unicode.ll`, which `emit_target` appends on use (D09).
        Builtin::UnicodeTableLength => format!(
            "define internal i64 {symbol}(i64 %table) nounwind alwaysinline {{\nentry:\n  %r = call i64 @tz.unicode.length(i64 %table)\n  ret i64 %r\n}}\n\n"
        ),
        Builtin::UnicodeTableEntry => format!(
            "define internal i64 {symbol}(i64 %table, i64 %index) nounwind alwaysinline {{\nentry:\n  %r = call i64 @tz.unicode.entry(i64 %table, i64 %index)\n  ret i64 %r\n}}\n\n"
        ),
        Builtin::DebugPrintString => {
            let sso = globals.strings == StringForm::Compact && (!wasm || globals.memory64);
            let mut write = String::new();
            let import = if wasm && debug_output {
                "declare void @tsuzuri_debug_write(ptr, i64) \"wasm-import-module\"=\"tsuzuri_debug\" \"wasm-import-name\"=\"write\"\n"
            } else {
                ""
            };
            if sso {
                let mut body = String::from(
                    "  %slot = alloca %tz.string, align 8\n\
                       store %tz.string %text, ptr %slot, align 8\n\
                       %data = extractvalue %tz.string %text, 0\n\
                       %units = extractvalue %tz.string %text, 1\n\
                       %inl_bit = and i64 %units, 2305843009213693952\n\
                       %is_inl = icmp ne i64 %inl_bit, 0\n",
                );
                if !wasm || debug_output {
                    body.push_str(
                        "  %src = select i1 %is_inl, ptr %slot, ptr %data\n\
                           %utf8 = call %tz.utf8string @tz.utf8string.from_string(ptr %src, i64 %units)\n",
                    );
                    if wasm {
                        body.push_str("  %bytes = extractvalue %tz.utf8string %utf8, 0\n  %length = extractvalue %tz.utf8string %utf8, 1\n  call void @tsuzuri_debug_write(ptr %bytes, i64 %length)\n  call void @tz.free(ptr %bytes)\n");
                    } else {
                        body.push_str("  call void @tz.debug.write(%tz.utf8string %utf8)\n");
                    }
                }
                body.push_str(
                    "  %free_data = select i1 %is_inl, ptr null, ptr %data\n\
                       call void @tz.free(ptr %free_data)\n\
                       ret i8 0\n",
                );
                format!(
                    "{import}define internal i8 {symbol}(%tz.string %text) nounwind {{\nentry:\n{body}}}\n"
                )
            } else {
                if !wasm || debug_output {
                    write.push_str("  %units = extractvalue %tz.string %text, 1\n  %utf8 = call %tz.utf8string @tz.utf8string.from_string(ptr %data, i64 %units)\n");
                    if wasm {
                        write.push_str("  %bytes = extractvalue %tz.utf8string %utf8, 0\n  %length = extractvalue %tz.utf8string %utf8, 1\n  call void @tsuzuri_debug_write(ptr %bytes, i64 %length)\n  call void @tz.free(ptr %bytes)\n");
                    } else {
                        write.push_str("  call void @tz.debug.write(%tz.utf8string %utf8)\n");
                    }
                }
                format!(
                    "{import}define internal i8 {symbol}(%tz.string %text) nounwind {{\nentry:\n  %data = extractvalue %tz.string %text, 0\n{write}  call void @tz.free(ptr %data)\n  ret i8 0\n}}\n"
                )
            }
        }
        Builtin::StringToCodeUnits
        | Builtin::StringFromCodeUnits
        | Builtin::Utf8StringToBytes
        | Builtin::Utf8StringFromBytes
        | Builtin::Utf8StringAsBytes
        | Builtin::Utf8StringIsValid
        | Builtin::Utf8StringFromSlice
        | Builtin::Utf8StringFromSliceLossy
        | Builtin::StringFromUtf8Lossy
        | Builtin::Utf8StringValidateDetail
        | Builtin::Utf8StringBorrowValidBytes
        | Builtin::Utf8StringFromValidSlice
        | Builtin::Utf8StringFromValidBytes
        | Builtin::StringTryFromUtf8Slice
        | Builtin::StringTryFromUtf8Owned
        | Builtin::Utf8StringDecodeAt
        | Builtin::StringCompare
        | Builtin::Utf8StringCompare => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        Builtin::CharToU16
        | Builtin::CharOfU16
        | Builtin::Utf8CharToU32
        | Builtin::Utf8CharOfU32
        | Builtin::Utf8CharOfU32Unchecked => emit_character_conversion(instance, ty, module),
        Builtin::ArraySet
        | Builtin::ArrayUpdate
        | Builtin::ArraySwap
        | Builtin::ArrayWrite
        | Builtin::ArrayBlit
        | Builtin::ArrayFill
        | Builtin::ArrayCopyWithin
        | Builtin::ArraySwapIn
        | Builtin::ArraySplitAtMut
        | Builtin::ArrayTryAsFixed
        | Builtin::ArrayTryAsFixedMut
        | Builtin::ArraySubFixed
        | Builtin::ArraySubFixedMut
        | Builtin::ArrayAtMut
        | Builtin::ArrayTryAtMut
        | Builtin::ArrayPrefetchRead
        | Builtin::ArrayPrefetchWrite
        | Builtin::FixedArrayInit
        | Builtin::ListCons
        | Builtin::ListTail => emit_typed_builtin(instance, ty, module, intrinsics, globals),
        Builtin::ArrayConcat
        | Builtin::ArrayAppend
        | Builtin::ArrayToList
        | Builtin::ArraySortBy
        | Builtin::ArraySortWith
        | Builtin::ListMap
        | Builtin::ListMapRef
        | Builtin::ListReverse
        | Builtin::ListToArray
        | Builtin::ListFoldRef => emit_typed_builtin(instance, ty, module, intrinsics, globals),
        builtin if builtin.name().starts_with("Int.") => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        builtin
            if builtin.bytes_word().is_some()
                || builtin.bytes_push().is_some()
                || builtin.is_bytes_repeat()
                || builtin.is_bytes_search()
                || builtin.is_string_search()
                || builtin.is_bytes_write_ascii()
                || builtin.is_byte_writer()
                || builtin.is_checksum() =>
        {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        builtin if builtin.name().starts_with("Fixed.") => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        builtin if builtin.name().starts_with("Rational.") => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        builtin if builtin.name().starts_with("Vec.") => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        builtin if builtin.shared_kind().is_some() => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        builtin
            if builtin.is_routine()
                || builtin.is_main_thread()
                || builtin.is_channel()
                || builtin.is_timer()
                || builtin.is_wait()
                || builtin.is_context()
                || builtin.is_anchor()
                || matches!(
                    builtin,
                    Builtin::ObjcWithAutoreleasePool
                        | Builtin::ObjcExceptionName
                        | Builtin::ObjcExceptionReason
                ) =>
        {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        builtin
            if builtin.is_atomic()
                || builtin.is_data_channel()
                || matches!(
                    builtin,
                    Builtin::MutexCreate | Builtin::MutexWith | Builtin::MutexIntoInner
                ) =>
        {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        Builtin::Display | Builtin::ToString => emit_display(
            instance,
            module,
            globals.strings == StringForm::Compact && (!wasm || globals.memory64),
        ),
        Builtin::Parse => emit_parse(
            instance,
            ty,
            module,
            globals.strings == StringForm::Compact && (!wasm || globals.memory64),
        ),
        Builtin::ToFloat => format!(
            "define internal double @tz.builtin.{name}(i64 %x) nounwind {{\n\
             entry:\n  %r = sitofp i64 %x to double\n  ret double %r\n}}\n\n"
        ),
        Builtin::ToInt => {
            let intrinsic = saturating_cast(64, 64, true, intrinsics);
            format!(
                "define internal i64 @tz.builtin.{name}(double %x) nounwind {{\n\
                 entry:\n  %r = call i64 @{intrinsic}(double %x)\n  ret i64 %r\n}}\n\n"
            )
        }
        Builtin::Assert | Builtin::ContractRequires | Builtin::ContractEnsures => {
            let weights = globals.trap_branch_weights();
            format!(
                "define internal i8 @tz.builtin.{name}(i1 %x) nounwind {{\n\
                 entry:\n  br i1 %x, label %ok, label %fail, !prof !{weights}\n\
                 fail:\n  call void @llvm.trap()\n  unreachable\n\
                 ok:\n  ret i8 0\n}}\n\n"
            )
        }
        Builtin::CloneString
        | Builtin::CloneUtf8String
        | Builtin::StringFromUtf8
        | Builtin::Utf8StringFromString
        | Builtin::StringIsWellFormed
        | Builtin::StringToWellFormed => {
            let (input, runtime) = match builtin {
                Builtin::CloneString => ("%tz.string", "tz.string.new"),
                Builtin::CloneUtf8String => ("%tz.utf8string", "tz.utf8string.new"),
                Builtin::StringFromUtf8 => ("%tz.utf8string", "tz.string.from_valid_utf8"),
                Builtin::Utf8StringFromString => ("%tz.string", "tz.utf8string.from_string"),
                Builtin::StringIsWellFormed => ("%tz.string", "tz.string.is_well_formed"),
                Builtin::StringToWellFormed => ("%tz.string", "tz.string.to_well_formed"),
                _ => unreachable!(),
            };
            let sso = globals.strings == StringForm::Compact && (!wasm || globals.memory64);
            if matches!(builtin, Builtin::CloneUtf8String | Builtin::StringFromUtf8) {
                format!(
                    "define internal {result} {symbol}({input} %s) nounwind {{\n\
                     entry:\n  %p = extractvalue {input} %s, 0\n  %n = extractvalue {input} %s, 1\n\
                     %r = call {result} @{runtime}(ptr %p, i64 %n)\n  ret {result} %r\n}}\n\n"
                )
            } else if builtin == Builtin::CloneString && sso {
                format!(
                    "define internal %tz.string {symbol}(ptr %x) nounwind {{\n\
                     entry:\n  %s = load %tz.string, ptr %x\n\
                       %n = extractvalue %tz.string %s, 1\n\
                       %inl_bit = and i64 %n, {}\n\
                       %is_inl = icmp ne i64 %inl_bit, 0\n\
                       br i1 %is_inl, label %inline, label %heap\n\
                     inline:\n  ret %tz.string %s\n\
                     heap:\n  %p = extractvalue %tz.string %s, 0\n\
                       %r = call %tz.string @tz.string.new(ptr %p, i64 %n)\n\
                       ret %tz.string %r\n}}\n\n",
                    strings::INLINE,
                )
            } else if sso && input == "%tz.string" {
                format!(
                    "define internal {result} {symbol}(ptr %x) nounwind {{\n\
                     entry:\n  %s = load %tz.string, ptr %x\n\
                       %raw = extractvalue %tz.string %s, 0\n\
                       %n = extractvalue %tz.string %s, 1\n\
                       %inl_bit = and i64 %n, {}\n\
                       %is_inl = icmp ne i64 %inl_bit, 0\n\
                       %p = select i1 %is_inl, ptr %x, ptr %raw\n\
                       %r = call {result} @{runtime}(ptr %p, i64 %n)\n\
                       ret {result} %r\n}}\n\n",
                    strings::INLINE,
                )
            } else {
                format!(
                    "define internal {result} {symbol}(ptr %x) nounwind {{\n\
                     entry:\n  %s = load {input}, ptr %x\n\
                     %p = extractvalue {input} %s, 0\n  %n = extractvalue {input} %s, 1\n\
                     %r = call {result} @{runtime}(ptr %p, i64 %n)\n  ret {result} %r\n}}\n\n"
                )
            }
        }
        Builtin::Sqrt | Builtin::Floor | Builtin::Ceil | Builtin::Abs | Builtin::WasmHeapFits => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        _ => unreachable!("all builtins have a lowering"),
    }
}

fn emit_typed_builtin(
    instance: &BuiltinInstance,
    ty: &Type,
    module: &CheckedModule,
    intrinsics: &mut BTreeSet<String>,
    shared_globals: &mut Globals,
) -> String {
    // The instance key is a codegen identity, and the wrapper of any convention variant serves (A29).
    let serves = |found: &BuiltinInstance| {
        found.builtin == instance.builtin
            && found.types.len() == instance.types.len()
            && found
                .types
                .iter()
                .zip(&instance.types)
                .all(|(found, key)| found == key || codegen_identity(found) == *key)
    };
    let (id, function) = module
        .functions
        .iter()
        .enumerate()
        .find(|(_, function)| {
            matches!(&function.body.kind, TypedExprKind::Call(callee, _)
                if matches!(&callee.kind, TypedExprKind::Function(FunctionRef::Builtin(found)) if serves(found)))
        })
        .unwrap_or_else(|| {
            // PR71/GB88/GA77: `fusion_law` synthesizes `WasmHeapFits` and Vec builder builtins
            // (both bounded and growing) even when the program contains no wrapper function for
            // them.
            if instance.builtin == Builtin::WasmHeapFits
                || fusion_law::SYNTHESIZED_BUILTINS.contains(&instance.builtin)
            {
                (0, &module.functions[0])
            } else {
                panic!("a builtin has its checked function wrapper");
            }
        });
    let mut builtins = Builtins::new();
    let separate = shared_globals.traps.is_none();
    let mut local_globals = Globals {
        definitions: if separate {
            std::mem::take(&mut shared_globals.definitions)
        } else {
            Vec::new()
        },
        next_metadata: if separate {
            shared_globals.next_metadata
        } else {
            0
        },
        facts: if separate {
            std::mem::take(&mut shared_globals.facts)
        } else {
            facts::Metadata::default()
        },
        wasm: shared_globals.wasm,
        wasm_limited_heap: shared_globals.wasm_limited_heap,
        wasm_simd128: shared_globals.wasm_simd128,
        memory64: shared_globals.memory64,
        f16: shared_globals.f16,
        range_flags: shared_globals.range_flags,
        drop_plan: shared_globals.drop_plan,
        tag_facts: shared_globals.tag_facts,
        consuming_calls: shared_globals.consuming_calls,
        conventions: std::sync::Arc::clone(&shared_globals.conventions),
        strings: shared_globals.strings,
        unroll_hints: shared_globals.unroll_hints,
        spawns: shared_globals.spawns,
        scheduler: shared_globals.scheduler,
        waits: shared_globals.waits,
        tzroutine: shared_globals.tzroutine,
        blocking_externs: shared_globals.blocking_externs,
        user_drops: std::sync::Arc::clone(&shared_globals.user_drops),
        emitted_vtables: std::sync::Arc::clone(&shared_globals.emitted_vtables),
        function_names: std::sync::Arc::clone(&shared_globals.function_names),
        static_serials: std::sync::Arc::clone(&shared_globals.static_serials),
        // M10: a builtin body that calls the Objective-C runtime (the pool, the release of a
        // dropped object) records it in the program's one table, which comes back below.
        objc: if separate {
            std::mem::take(&mut shared_globals.objc)
        } else {
            objc::ObjcGlobals::default()
        },
        com: if separate {
            std::mem::take(&mut shared_globals.com)
        } else {
            com::ComGlobals::default()
        },
        ..Globals::default()
    };
    let globals = if separate {
        &mut local_globals
    } else {
        &mut *shared_globals
    };
    let mut specializations = Specializations::new_with_limits(module, Limits::default());
    let mut emitter = FunctionEmitter::new(
        module,
        function,
        id,
        &mut builtins,
        intrinsics,
        globals,
        &mut specializations,
    );
    let element = instance.types.first().unwrap_or(&Type::Unit);
    let element_type = emitter.ty(element);
    let mut extra_definitions = String::new();
    let result = if matches!(
        instance.builtin,
        Builtin::Sqrt | Builtin::Floor | Builtin::Ceil | Builtin::Abs
    ) {
        let builtin = match instance.builtin {
            Builtin::Sqrt => Builtin::MathSqrt,
            Builtin::Floor => Builtin::MathFloor,
            Builtin::Ceil => Builtin::MathCeil,
            Builtin::Abs => Builtin::MathAbs,
            _ => unreachable!(),
        };
        emitter.math_builtin(&BuiltinInstance {
            builtin,
            types: vec![Type::F64],
        })
    } else if instance.builtin.name().starts_with("Simd.") {
        emitter.simd_builtin(instance)
    } else if instance.builtin == Builtin::SeqNext {
        emitter.sequence_next(ty)
    } else if instance.builtin == Builtin::SeqState {
        emitter.sequence_state(instance, ty, &mut extra_definitions)
    } else if matches!(instance.builtin, Builtin::OwnedDrop | Builtin::Ignore) {
        emitter.drop_value(element, "%arg0");
        "0".to_owned()
    } else if instance.builtin == Builtin::BenchConsume {
        // As Rust's `black_box`: the value goes to memory that an opaque asm with a memory
        // clobber reads, so LLVM keeps its computation and the memory it reaches (G18 D6).
        let slot = emitter.slot(element);
        emitter.instruction(format!("store {element_type} %arg0, ptr {slot}"));
        emitter.instruction(format!(
            "call void asm sideeffect \"\", \"r,~{{memory}}\"(ptr {slot})"
        ));
        emitter.drop_value(element, "%arg0");
        "0".to_owned()
    } else if instance.builtin == Builtin::Not {
        emitter.value("xor i1 %arg0, 1")
    } else if matches!(
        instance.builtin,
        Builtin::BoolLikely | Builtin::BoolUnlikely
    ) {
        emitter.emit_bool_expect(instance.builtin, "%arg0")
    } else if instance.builtin.is_routine() {
        emitter.routine_builtin(instance.builtin, ty)
    } else if instance.builtin == Builtin::ObjcWithAutoreleasePool {
        emitter.objc_with_autorelease_pool(ty)
    } else if matches!(
        instance.builtin,
        Builtin::ObjcExceptionName | Builtin::ObjcExceptionReason
    ) {
        emitter.objc_exception_text(instance.builtin == Builtin::ObjcExceptionReason)
    } else if instance.builtin.is_main_thread() {
        emitter.main_thread_builtin(instance.builtin, ty)
    } else if instance.builtin.is_channel() {
        emitter.go_channel_builtin(instance, ty)
    } else if instance.builtin.is_timer() {
        emitter.timer_builtin(instance.builtin, ty)
    } else if instance.builtin.is_wait() {
        emitter.wait_builtin(instance, ty)
    } else if instance.builtin.is_context() {
        emitter.context_builtin(instance.builtin, ty)
    } else if instance.builtin == Builtin::OwnedFunction {
        let owned = emitter.ty(&ty.after_arguments(1));
        emitter.value(format!(
            "insertvalue {owned} zeroinitializer, %tz.closure %arg0, 0"
        ))
    } else if instance.builtin == Builtin::DomainRun {
        emitter.domain_run(instance, ty, &mut extra_definitions)
    } else if instance.builtin == Builtin::DomainMessage {
        emitter.domain_message()
    } else if instance.builtin == Builtin::OwnedCall {
        // The call borrows the environment, which the owned function keeps.
        let Type::Function(parameters, _) = ty else {
            unreachable!("builtin has function type")
        };
        let Type::Reference(owned, false) = &parameters[0] else {
            unreachable!("Owned.call borrows the owned function")
        };
        let run = Type::function(vec![parameters[1].clone()], ty.after_arguments(2));
        let owned = emitter.ty(owned);
        let field = emitter.value(format!(
            "getelementptr inbounds {owned}, ptr %arg0, i32 0, i32 0"
        ));
        let closure = emitter.value(format!("load %tz.closure, ptr {field}"));
        emitter
            .apply_value(&closure, &run, Some((&parameters[1], "%arg1")), true)
            .0
    } else if matches!(instance.builtin, Builtin::IOReadLine | Builtin::IOWrite) {
        emitter.io_builtin(instance.builtin, ty)
    } else if matches!(
        instance.builtin,
        Builtin::OsRead
            | Builtin::OsArgs
            | Builtin::OsVersion
            | Builtin::OsExecutablePath
            | Builtin::OsWrite
            | Builtin::OsRandom
            | Builtin::OsClock
            | Builtin::OsSleep
            | Builtin::OsOpen
            | Builtin::OsHandle
            | Builtin::OsReadInto
            | Builtin::OsWriteSlice
            | Builtin::OsClose
            | Builtin::OsSpawn
            | Builtin::OsMap
            | Builtin::OsUnmap
    ) {
        emitter.os_builtin(instance.builtin, ty)
    } else if matches!(
        instance.builtin,
        Builtin::TensorCodecToBytes | Builtin::TensorCodecOfBytes | Builtin::TensorIOMmapSlice
    ) {
        emitter.tensor_storage_builtin(instance)
    } else if matches!(
        instance.builtin,
        Builtin::NetResolve
            | Builtin::NetOpen
            | Builtin::NetAccept
            | Builtin::NetRead
            | Builtin::NetReadInto
            | Builtin::NetWrite
            | Builtin::NetOpenCtx
            | Builtin::NetAcceptCtx
            | Builtin::NetReadCtx
            | Builtin::NetReadIntoCtx
            | Builtin::NetWriteCtx
            | Builtin::NetWriteVectored
            | Builtin::NetWriteVectoredCtx
            | Builtin::NetOpenUnix
            | Builtin::NetOpenUnixCtx
            | Builtin::NetAcceptUnix
            | Builtin::NetAcceptUnixCtx
            | Builtin::NetSendFile
            | Builtin::NetClose
            | Builtin::NetOption
            | Builtin::NetClassify
    ) {
        emitter.net_builtin(instance.builtin, ty)
    } else if instance.builtin.name().starts_with("Math.") {
        emitter.math_builtin(instance)
    } else if instance.builtin == Builtin::DisplayQuoted {
        emitter.display_quoted(element)
    } else if instance.builtin == Builtin::HashMix {
        emitter.hash_word("%arg0", "%arg1")
    } else if instance.builtin == Builtin::Hash {
        emitter.hash_primitive(element)
    } else if matches!(
        instance.builtin,
        Builtin::StringToCodeUnits
            | Builtin::StringFromCodeUnits
            | Builtin::Utf8StringToBytes
            | Builtin::Utf8StringFromBytes
            | Builtin::Utf8StringAsBytes
            | Builtin::Utf8StringIsValid
            | Builtin::Utf8StringFromSlice
            | Builtin::Utf8StringFromSliceLossy
            | Builtin::StringFromUtf8Lossy
            | Builtin::Utf8StringValidateDetail
            | Builtin::Utf8StringBorrowValidBytes
            | Builtin::Utf8StringFromValidSlice
            | Builtin::Utf8StringFromValidBytes
            | Builtin::StringTryFromUtf8Slice
            | Builtin::StringTryFromUtf8Owned
            | Builtin::Utf8StringDecodeAt
            | Builtin::StringCompare
            | Builtin::Utf8StringCompare
    ) {
        emitter.string_buffer_builtin(instance, ty)
    } else if instance.builtin.name().starts_with("Int.") {
        emitter.integer_builtin(instance, ty)
    } else if instance.builtin.bytes_word().is_some() {
        emitter.bytes_word_access(instance.builtin)
    } else if instance.builtin.bytes_push().is_some() {
        emitter.bytes_push(instance.builtin)
    } else if instance.builtin.is_bytes_repeat() {
        emitter.bytes_repeat(instance.builtin)
    } else if instance.builtin.is_bytes_search() {
        emitter.bytes_search(instance.builtin, ty)
    } else if instance.builtin.is_string_search() {
        emitter.string_search(instance.builtin, ty)
    } else if instance.builtin.is_bytes_write_ascii() {
        emitter.bytes_write_ascii(instance.builtin)
    } else if instance.builtin.is_byte_writer() {
        emitter.byte_writer_builtin(instance.builtin)
    } else if instance.builtin.is_checksum() {
        emitter.checksum_builtin(instance.builtin)
    } else if instance.builtin.name().starts_with("Fixed.") {
        emitter.fixed_builtin(instance, ty)
    } else if instance.builtin.name().starts_with("Rational.") {
        emitter.rational_builtin(instance, ty)
    } else if instance.builtin.name().starts_with("Vec.")
        || instance.builtin == Builtin::WasmHeapFits
    {
        emitter.vector_builtin(instance, ty)
    } else if instance.builtin.is_bump_arena() {
        emitter.bump_arena_builtin(instance, ty)
    } else if instance.builtin.shared_kind().is_some() {
        emitter.shared_builtin(instance, ty)
    } else if instance.builtin.is_anchor() {
        emitter.anchor_builtin(instance, ty)
    } else if instance.builtin.is_atomic()
        || instance.builtin.is_data_channel()
        || matches!(
            instance.builtin,
            Builtin::MutexCreate | Builtin::MutexWith | Builtin::MutexIntoInner
        )
    {
        emitter.sync_builtin(instance, ty)
    } else if instance.builtin == Builtin::FixedArrayInit {
        // A function value of `FixedArray.init`; its instance types include the array (A16).
        let Type::Function(parameters, _) = ty else {
            unreachable!("builtin has function type")
        };
        let initializer = parameters[0].clone();
        let array = emitter.fill_fixed_array(&ty.after_arguments(1), |emitter, index| {
            emitter
                .apply_value("%arg0", &initializer, Some((&Type::I64, index)), true)
                .0
        });
        emitter.drop_value(&initializer, "%arg0");
        array
    } else {
        match instance.builtin {
            Builtin::ArraySet | Builtin::ArrayUpdate | Builtin::ArraySwap => {
                // (index, value / function / second index, array): the array comes last.
                let collection = Type::Array(Box::new(element.clone()));
                let first = emitter.checked_element_pointer(&collection, "%arg2", "%arg0");
                if instance.builtin == Builtin::ArraySwap {
                    let second = emitter.checked_element_pointer(&collection, "%arg2", "%arg1");
                    let same = emitter.value("icmp eq i64 %arg0, %arg1");
                    let done = emitter.label();
                    let exchange = emitter.label();
                    emitter.branch(&same, &done, &exchange);
                    emitter.begin(&exchange);
                    let left = emitter.value(format!("load {element_type}, ptr {first}"));
                    let right = emitter.value(format!("load {element_type}, ptr {second}"));
                    emitter.instruction(format!("store {element_type} {right}, ptr {first}"));
                    emitter.instruction(format!("store {element_type} {left}, ptr {second}"));
                    emitter.jump(&done);
                    emitter.begin(&done);
                } else {
                    let previous = emitter.value(format!("load {element_type}, ptr {first}"));
                    let replacement = if instance.builtin == Builtin::ArraySet {
                        emitter.drop_value(element, &previous);
                        "%arg1".to_owned()
                    } else {
                        let callback = Type::function(vec![element.clone()], element.clone());
                        emitter
                            .apply_value("%arg1", &callback, Some((element, &previous)), false)
                            .0
                    };
                    emitter.instruction(format!("store {element_type} {replacement}, ptr {first}"));
                }
                "%arg2".to_owned()
            }
            Builtin::ArrayWrite | Builtin::ArraySwapIn => {
                // (index, value / second index, slice): the slice comes last.
                let collection = Type::Array(Box::new(element.clone()));
                let first = emitter.checked_element_pointer(&collection, "%arg2", "%arg0");
                if instance.builtin == Builtin::ArraySwapIn {
                    let second = emitter.checked_element_pointer(&collection, "%arg2", "%arg1");
                    let same = emitter.value("icmp eq i64 %arg0, %arg1");
                    let done = emitter.label();
                    let exchange = emitter.label();
                    emitter.branch(&same, &done, &exchange);
                    emitter.begin(&exchange);
                    let left = emitter.value(format!("load {element_type}, ptr {first}"));
                    let right = emitter.value(format!("load {element_type}, ptr {second}"));
                    emitter.instruction(format!("store {element_type} {right}, ptr {first}"));
                    emitter.instruction(format!("store {element_type} {left}, ptr {second}"));
                    emitter.jump(&done);
                    emitter.begin(&done);
                } else {
                    let previous = emitter.value(format!("load {element_type}, ptr {first}"));
                    emitter.drop_value(element, &previous);
                    emitter.instruction(format!("store {element_type} %arg1, ptr {first}"));
                }
                "0".to_owned()
            }
            Builtin::ArrayBlit | Builtin::ArrayFill | Builtin::ArrayCopyWithin => {
                emitter.array_bulk_write(instance.builtin, element)
            }
            Builtin::ArrayTryAsFixed
            | Builtin::ArrayTryAsFixedMut
            | Builtin::ArraySubFixed
            | Builtin::ArraySubFixedMut => emitter.array_fixed_view(instance.builtin, element, ty),
            Builtin::ArrayAtMut | Builtin::ArrayTryAtMut => {
                emitter.array_element_mut(instance.builtin, element, ty)
            }
            Builtin::ArraySplitAtMut => {
                // (index, slice)
                let length = emitter.value("extractvalue %tz.array %arg1, 1");
                let valid = emitter.value(format!("icmp ule i64 %arg0, {length}"));
                emitter.guard(&valid, TrapKind::BoundsCheck);
                let data = emitter.value("extractvalue %tz.array %arg1, 0");
                let left = emitter.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
                ));
                let left = emitter.value(format!("insertvalue %tz.array {left}, i64 %arg0, 1"));
                let rest = emitter.element_pointer(element, &data, "%arg0");
                let remaining = emitter.value(format!("sub i64 {length}, %arg0"));
                let right = emitter.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {rest}, 0"
                ));
                let right =
                    emitter.value(format!("insertvalue %tz.array {right}, i64 {remaining}, 1"));
                let pair = emitter.value(format!(
                    "insertvalue {{ %tz.array, %tz.array }} zeroinitializer, %tz.array {left}, 0"
                ));
                emitter.value(format!(
                    "insertvalue {{ %tz.array, %tz.array }} {pair}, %tz.array {right}, 1"
                ))
            }
            Builtin::ArrayPrefetchRead | Builtin::ArrayPrefetchWrite => {
                // (index, array or slice) (F17): a hint with no observable effect. An index out of
                // range does nothing, so the address is only formed in bounds. WASM has no prefetch
                // instruction: its body only takes the evaluated arguments.
                if !emitter.globals.wasm {
                    let length = emitter.value("extractvalue %tz.array %arg1, 1");
                    let valid = emitter.value(format!("icmp ult i64 %arg0, {length}"));
                    let fetch = emitter.label();
                    let done = emitter.label();
                    emitter.branch(&valid, &fetch, &done);
                    emitter.begin(&fetch);
                    let data = emitter.value("extractvalue %tz.array %arg1, 0");
                    let address = emitter.element_pointer(element, &data, "%arg0");
                    // `rw` is 0 for a read and 1 for a write; locality 3 keeps the line in every
                    // cache level (C's `__builtin_prefetch` default); 1 is the data cache.
                    let write = u8::from(instance.builtin == Builtin::ArrayPrefetchWrite);
                    emitter
                        .intrinsics
                        .insert("declare void @llvm.prefetch.p0(ptr, i32, i32, i32)".into());
                    emitter.instruction(format!(
                        "call void @llvm.prefetch.p0(ptr {address}, i32 {write}, i32 3, i32 1)"
                    ));
                    emitter.jump(&done);
                    emitter.begin(&done);
                }
                "0".to_owned()
            }
            Builtin::ListCons => {
                let length = emitter.value("extractvalue %tz.list %arg1, 1");
                let valid = emitter.value(format!("icmp ult i64 {length}, 9223372036854775807"));
                emitter.guard(&valid, TrapKind::AllocationSize);
                let head = emitter.value("extractvalue %tz.list %arg1, 0");
                emitter.list_push_front(element, &head, &length, "%arg0")
            }
            Builtin::ListTail => {
                let length = emitter.value("extractvalue %tz.list %arg0, 1");
                let valid = emitter.value(format!("icmp ugt i64 {length}, 0"));
                emitter.guard(&valid, TrapKind::BoundsCheck);
                let head = emitter.value("extractvalue %tz.list %arg0, 0");
                emitter.list_pop_front(element, &head, &length)
            }
            _ => emitter.bulk_collection_builtin(instance, ty),
        }
    };
    let count = instance.builtin.scheme().parameters.len();
    let Type::Function(parameters, _) = ty else {
        unreachable!("builtin has function type")
    };
    let arguments = parameters[..count]
        .iter()
        .enumerate()
        .map(|(index, ty)| format!("{} %arg{index}", emitter.ty(ty)))
        .collect::<Vec<_>>()
        .join(", ");
    let result_type = emitter.ty(&ty.after_arguments(count));
    emitter.instruction(format!("ret {result_type} {result}"));
    let definition = emitter.auxiliary(&format!(
        "{result_type} {}({arguments})",
        builtin_symbol(instance, module)
    ));
    // A builtin body that drops recursive values or deferred shared blocks needs their helpers.
    if separate {
        shared_globals.definitions = std::mem::take(&mut local_globals.definitions);
        shared_globals.next_metadata = local_globals.next_metadata;
        shared_globals.facts = std::mem::take(&mut local_globals.facts);
        shared_globals
            .recursive_types
            .append(&mut local_globals.recursive_types);
        shared_globals
            .shared_types
            .append(&mut local_globals.shared_types);
        shared_globals
            .anchor_types
            .append(&mut local_globals.anchor_types);
        shared_globals.vec_grow_one |= local_globals.vec_grow_one;
        shared_globals.bytes_repeat_copy |= local_globals.bytes_repeat_copy;
        shared_globals.objc = std::mem::take(&mut local_globals.objc);
        shared_globals
            .com
            .merge_from(std::mem::take(&mut local_globals.com));
    }
    if extra_definitions.is_empty() {
        definition
    } else {
        extra_definitions.push_str(&definition);
        extra_definitions
    }
}

#[path = "llvm/emitter_builtins.rs"]
mod emitter_builtins;
use emitter_builtins::*;
/// Defines the test-only builtins that exercise polymorphic instances.
#[cfg(test)]
fn test_builtin(
    instance: &BuiltinInstance,
    ty: &Type,
    symbol: &str,
    result: &str,
    module: &CheckedModule,
) -> Option<String> {
    let Type::Function(parameters, _) = ty else {
        unreachable!("a builtin is a function")
    };
    // A builtin without a parameter (`unit -> T`) is not one of the test builtins.
    let parameter = llvm_type(parameters.first()?, module);
    let body = match instance.builtin {
        Builtin::TestAdd => {
            return Some(format!(
                "define internal {result} {symbol}({parameter} %x, {parameter} %y) nounwind {{\n\
                 entry:\n  %r = add {parameter} %x, %y\n  ret {result} %r\n}}\n\n"
            ));
        }
        Builtin::TestUnsigned => format!("ret {result} %x"),
        Builtin::TestWiden => {
            let Type::Integer(_, signed) = instance.types[0] else {
                unreachable!("Int.test_widen takes an integer")
            };
            let extend = if signed { "sext" } else { "zext" };
            format!("%r = {extend} {parameter} %x to {result}\n  ret {result} %r")
        }
        _ => return None,
    };
    Some(format!(
        "define internal {result} {symbol}({parameter} %x) nounwind {{\nentry:\n  {body}\n}}\n\n"
    ))
}

/// The C `main` of a `def main` entry, which returns `main`'s value as the exit code.
/// `Array<string> -> i32` receives the arguments that `src/runtime/arguments.c` reads.
/// `@main` for a `def main`. When the program spawns (TZ02), it waits for the tzroutines spawned
/// during `main` before it returns the exit code.
fn console_def_main(
    module: &CheckedModule,
    entry_name: &str,
    uses_args: bool,
    spawns: bool,
    mark_main_done: bool,
    main_thread_boundary: bool,
    objc_pool: bool,
) -> String {
    let mut allocas = String::new();
    let mut body = String::new();
    if uses_args {
        body.push_str("  call void @tsuzuri_os_set_args(i32 %argc, ptr %argv)\n");
    }
    let mut output = String::new();
    let argument = if main_arguments(module) {
        output.push_str("declare void @tsuzuri_arguments(i32, ptr, ptr)\n");
        allocas.push_str("  %slot = alloca %tz.array, align 8\n");
        body.push_str(
            "  call void @tsuzuri_arguments(i32 %argc, ptr %argv, ptr %slot)\n  %arguments = load %tz.array, ptr %slot\n",
        );
        "%tz.array %arguments"
    } else {
        "i8 0"
    };
    let parameters = if body.is_empty() {
        ""
    } else {
        "i32 %argc, ptr %argv"
    };
    let (enter, leave) = if spawns {
        (TZROUTINE_SCOPE_ENTER, TZROUTINE_SCOPE_LEAVE)
    } else {
        ("", "")
    };
    let done = if mark_main_done {
        "  store atomic i32 1, ptr @tz.main.done release, align 4\n"
    } else {
        ""
    };
    // M09: the functions that are still posted are dropped once `main` has returned, before the
    // wait for the tzroutines, which then waits for what their drops spawn.
    let posted = if main_thread_boundary {
        mainthread::MAIN_THREAD_BOUNDARY_DONE_CALL
    } else {
        ""
    };
    let (push, pop) = if objc_pool {
        (objc::MAIN_POOL_PUSH, objc::MAIN_POOL_POP)
    } else {
        ("", "")
    };
    let _ = write!(
        output,
        "define i32 @main({parameters}) {{\nentry:\n{allocas}{enter}{body}{push}  %code = call fastcc i32 @tz.fn.{entry_name}({argument})\n{posted}{leave}{pop}{done}  ret i32 %code\n}}\n",
    );
    if spawns {
        output.push_str(TZROUTINE_SCOPE_DECLARATIONS);
    }
    output
}

/// The wait of a console `@main` for its tzroutines (TZ02): it opens at the entry and closes right
/// after the entry function returns, before the result is printed.
const TZROUTINE_SCOPE_ENTER: &str = "  %tz.scope = call ptr @tsuzuri_tz_scope_enter()\n";
const TZROUTINE_SCOPE_LEAVE: &str = "  call void @tsuzuri_tz_boundary_leave(ptr %tz.scope)\n";
const TZROUTINE_SCOPE_DECLARATIONS: &str =
    "declare ptr @tsuzuri_tz_scope_enter()\ndeclare void @tsuzuri_tz_boundary_leave(ptr)\n";

/// The `tsuzuri_main` that a host calls to run a `def main` from a library or a WASM
/// module. A WASI module reads its arguments in `src/runtime/arguments.c`, which replaces the
/// weak empty `tsuzuri_arguments` here; other hosts pass none.
fn library_def_main(
    module: &CheckedModule,
    entry_name: &str,
    wasm: bool,
    main_thread_check: bool,
) -> String {
    let mut output = String::new();
    let mut body = String::new();
    if main_thread_check {
        body.push_str(mainthread::MAIN_THREAD_CHECK_CALL);
    }
    let argument = if main_arguments(module) {
        let empty = "  %data = call ptr @tz.alloc(i64 1)\n  %empty = insertvalue %tz.array zeroinitializer, ptr %data, 0\n";
        if wasm {
            let _ = write!(
                output,
                "define weak void @tsuzuri_arguments(i32 %count, ptr %values, ptr %output) {{\nentry:\n{empty}  store %tz.array %empty, ptr %output\n  ret void\n}}\n"
            );
            body.push_str(
                "  %slot = alloca %tz.array, align 8\n  call void @tsuzuri_arguments(i32 0, ptr null, ptr %slot)\n  %arguments = load %tz.array, ptr %slot\n",
            );
            "%tz.array %arguments"
        } else {
            body.push_str(empty);
            "%tz.array %empty"
        }
    } else {
        "i8 0"
    };
    let _ = write!(
        output,
        "define i32 @tsuzuri_main() {{\nentry:\n{body}  %code = call fastcc i32 @tz.fn.{entry_name}({argument})\n  ret i32 %code\n}}\n",
    );
    output
}

/// The console `@main`. With `objc_pool` (M10: the program is an Objective-C image), the entry
/// runs inside an autorelease pool, as the `main` of an Xcode project does: the push is right
/// before the call of the entry, and the pop is after the wait for the tzroutines, which keeps
/// what `main` autoreleased alive for them, and before `@tz.main.done`, so that a callback that a
/// `dealloc` of the pop makes is not one after `main`.
#[allow(clippy::too_many_arguments)]
fn console_main(
    module: &CheckedModule,
    entry_name: &str,
    uses_args: bool,
    spawns: bool,
    mark_main_done: bool,
    main_thread_boundary: bool,
    objc_pool: bool,
    sso: bool,
) -> String {
    let done = if mark_main_done {
        "  store atomic i32 1, ptr @tz.main.done release, align 4\n"
    } else {
        ""
    };
    let (push, pop) = if objc_pool {
        (objc::MAIN_POOL_PUSH, objc::MAIN_POOL_POP)
    } else {
        ("", "")
    };
    if main_entry(module) {
        return console_def_main(
            module,
            entry_name,
            uses_args,
            spawns,
            mark_main_done,
            main_thread_boundary,
            objc_pool,
        );
    }
    if io_entry(module) {
        // The wait for the tzroutines is inside `tsuzuri_main`.
        if uses_args {
            return format!(
                "define i32 @main(i32 %argc, ptr %argv) {{\nentry:\n  call void @tsuzuri_os_set_args(i32 %argc, ptr %argv)\n{push}  %result = call i32 @tsuzuri_main()\n{pop}{done}  ret i32 %result\n}}\n"
            );
        }
        return format!(
            "define i32 @main() {{\nentry:\n{push}  %result = call i32 @tsuzuri_main()\n{pop}{done}  ret i32 %result\n}}\n"
        );
    }
    let main = &module.functions[module.entry.unwrap()];
    let ty = &main.signature.result;
    let mut output = match ty {
        Type::Bool => String::from(
            "@tz.true = private unnamed_addr constant [4 x i8] c\"true\"\n\
             @tz.false = private unnamed_addr constant [5 x i8] c\"false\"\n",
        ),
        _ => String::new(),
    };
    if *ty != Type::Unit {
        output.push_str(include_str!("runtime/console.ll"));
    }
    let enter = if spawns {
        output.push_str(TZROUTINE_SCOPE_DECLARATIONS);
        TZROUTINE_SCOPE_ENTER
    } else {
        ""
    };
    let allocas = match ty {
        Type::Char | Type::Utf8Char => "  %buffer = alloca [4 x i8], align 4\n".to_owned(),
        Type::String if sso => "  %result_slot = alloca %tz.string, align 8\n".to_owned(),
        Type::Integer(_, _) => INTEGER_TEXT_BUFFER.to_owned(),
        Type::Decimal(32 | 64) => "  %buffer = alloca [128 x i8], align 16\n".to_owned(),
        Type::FixedPoint(_, _) => "  %buffer = alloca [64 x i8], align 16\n".to_owned(),
        Type::Rational(_) => "  %buffer = alloca [96 x i8], align 16\n".to_owned(),
        Type::Bool | Type::String | Type::Utf8String | Type::Unit => String::new(),
        _ if ty.is_numeric() => format!(
            "  %slot = alloca {}, align 16\n  %buffer = alloca [128 x i8], align 16\n",
            llvm_type(ty, module),
        ),
        _ => unreachable!("main validated"),
    };
    let _ = writeln!(
        output,
        "define i32 @main() {{\nentry:\n{allocas}{enter}{push}  %result = call fastcc {} @tz.fn.{entry_name}()",
        llvm_type(ty, module),
    );
    if main_thread_boundary {
        output.push_str(mainthread::MAIN_THREAD_BOUNDARY_DONE_CALL);
    }
    if spawns {
        output.push_str(TZROUTINE_SCOPE_LEAVE);
    }
    output.push_str(pop);
    output.push_str(done);
    match ty {
        Type::Char | Type::Utf8Char => {
            let value = if *ty == Type::Char {
                output.push_str("  %wide = zext i16 %result to i32\n");
                "%wide"
            } else {
                "%result"
            };
            let _ = writeln!(
                output,
                "  %count = call i32 @tz.character.utf8(ptr %buffer, i32 {value})\n  %length = zext i32 %count to i64\n  %printed = call i32 @tz.console.write(ptr %buffer, i64 %length)"
            );
        }
        Type::Bool => {
            output.push_str(
                "  %text = select i1 %result, ptr @tz.true, ptr @tz.false\n\
                   %length = select i1 %result, i64 4, i64 5\n\
                   %printed = call i32 @tz.console.write(ptr %text, i64 %length)\n",
            );
        }
        Type::String if sso => {
            output.push_str(
                "store %tz.string %result, ptr %result_slot, align 8\n\
                   %data = extractvalue %tz.string %result, 0\n\
                   %length = extractvalue %tz.string %result, 1\n\
                   %inl_bit = and i64 %length, 2305843009213693952\n\
                   %is_inl = icmp ne i64 %inl_bit, 0\n\
                   %src = select i1 %is_inl, ptr %result_slot, ptr %data\n\
                   %utf8 = call %tz.utf8string @tz.utf8string.from_string(ptr %src, i64 %length)\n\
                   %bytes = extractvalue %tz.utf8string %utf8, 0\n\
                   %byte_length = extractvalue %tz.utf8string %utf8, 1\n\
                   %printed = call i32 @tz.console.write(ptr %bytes, i64 %byte_length)\n\
                   call void @tz.free(ptr %bytes)\n\
                   %free_data = select i1 %is_inl, ptr null, ptr %data\n\
                   call void @tz.free(ptr %free_data)\n",
            );
        }
        Type::String => {
            output.push_str(
                "  %data = extractvalue %tz.string %result, 0\n\
                   %length = extractvalue %tz.string %result, 1\n\
                   %utf8 = call %tz.utf8string @tz.utf8string.from_string(ptr %data, i64 %length)\n\
                   %bytes = extractvalue %tz.utf8string %utf8, 0\n\
                   %byte_length = extractvalue %tz.utf8string %utf8, 1\n\
                   %printed = call i32 @tz.console.write(ptr %bytes, i64 %byte_length)\n\
                   call void @tz.free(ptr %bytes)\n\
                   call void @tz.free(ptr %data)\n",
            );
        }
        Type::Utf8String => {
            output.push_str(
                "  %data = extractvalue %tz.utf8string %result, 0\n\
                   %length = extractvalue %tz.utf8string %result, 1\n\
                   %printed = call i32 @tz.console.write(ptr %data, i64 %length)\n\
                   call void @tz.free(ptr %data)\n",
            );
        }
        Type::Unit => {}
        Type::Integer(bits, signed) => {
            output.push_str(&integer_text_in_buffer("%result", *bits, *signed));
            output.push_str("  %printed = call i32 @tz.console.write(ptr %text, i64 %length)\n");
        }
        Type::Decimal(bits @ (32 | 64)) => {
            let _ = writeln!(
                output,
                "  %count = call i32 @tsuzuri_bid{bits}_format(ptr %buffer, i{bits} %result)\n  %length = zext i32 %count to i64\n  %printed = call i32 @tz.console.write(ptr %buffer, i64 %length)"
            );
        }
        Type::FixedPoint(bits, scale_ty) => {
            let Type::Length(scale) = **scale_ty else {
                unreachable!("specialization substitutes fixed-point scale");
            };
            let (split, lo, hi) = if *bits == 64 {
                (String::new(), "%result", "0")
            } else {
                (
                    "  %lo = trunc i128 %result to i64\n  %sh = lshr i128 %result, 64\n  %hi = trunc i128 %sh to i64\n".to_owned(),
                    "%lo",
                    "%hi",
                )
            };
            let _ = writeln!(
                output,
                "{split}  %count = call i32 @tsuzuri_fix_format(ptr %buffer, i64 {lo}, i64 {hi}, i32 {bits}, i32 {scale})\n  %length = zext i32 %count to i64\n  %printed = call i32 @tz.console.write(ptr %buffer, i64 %length)"
            );
        }
        Type::Rational(bits) => {
            let split = if *bits == 64 {
                "  %na = extractvalue { i64, i64 } %result, 0\n  %da = extractvalue { i64, i64 } %result, 1\n".to_owned()
            } else {
                "  %na128 = extractvalue { i128, i128 } %result, 0\n\
                   %da128 = extractvalue { i128, i128 } %result, 1\n\
                   %na = trunc i128 %na128 to i64\n\
                   %nash = lshr i128 %na128, 64\n\
                   %nahi = trunc i128 %nash to i64\n\
                   %da = trunc i128 %da128 to i64\n\
                   %dash = lshr i128 %da128, 64\n\
                   %dahi = trunc i128 %dash to i64\n"
                    .to_owned()
            };
            let (nahi, dahi) = if *bits == 64 {
                ("0", "0")
            } else {
                ("%nahi", "%dahi")
            };
            let _ = writeln!(
                output,
                "{split}  %count = call i32 @tsuzuri_rat_format(ptr %buffer, i64 %na, i64 {nahi}, i64 %da, i64 {dahi}, i32 {bits})\n  %length = zext i32 %count to i64\n  %printed = call i32 @tz.console.write(ptr %buffer, i64 %length)"
            );
        }
        _ if ty.is_numeric() => {
            let _ = writeln!(
                output,
                "  store {} %result, ptr %slot\n  %count = call i32 @tsuzuri_soft_format(ptr %buffer, ptr %slot, i32 {})\n  %length = zext i32 %count to i64\n  %printed = call i32 @tz.console.write(ptr %buffer, i64 %length)",
                llvm_type(ty, module),
                numeric_kind(ty)
            );
        }
        _ => unreachable!("main validated"),
    }
    if *ty == Type::Unit {
        output.push_str("  ret i32 0\n");
    } else {
        output.push_str(
            "  %failed = icmp slt i32 %printed, 0\n  %exit = zext i1 %failed to i32\n  ret i32 %exit\n",
        );
    }
    output.push_str("}\n");
    output
}

#[cfg(test)]
#[path = "llvm/tests.rs"]
mod unit_tests;
