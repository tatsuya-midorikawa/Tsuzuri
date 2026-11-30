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
#[path = "llvm_control.rs"]
mod control;
#[path = "llvm_debug.rs"]
mod debug;
#[path = "last_use.rs"]
pub(crate) mod last_use;
pub use debug::{with_cfguard, with_codeview};
pub use range_flags::{ENVIRONMENT_VARIABLE as RANGE_FLAGS_VARIABLE, RangeFlags};
pub(crate) use strings::compact_replacement;
pub use strings::{ENVIRONMENT_VARIABLE as STRINGS_VARIABLE, StringForm};
#[path = "llvm_escape.rs"]
mod escape;
#[path = "llvm_facts.rs"]
mod facts;
#[path = "llvm_frame.rs"]
mod frame;
// A20: the effect summary decides `alloc` with the emitter's own rules for literals in the frame.
pub(crate) use escape::staying_locals;
pub(crate) use frame::frame_bytes;
#[path = "llvm_layout.rs"]
pub(crate) mod layout;
#[path = "llvm_return_slot.rs"]
mod return_slot;
#[path = "llvm_split.rs"]
pub(crate) mod split;
use call_specialization::{ClosureTarget, Drain, Specialization, Specializations};
use frame::Frame;
// The value layout lives in `llvm_layout.rs`; the old names stay reachable from here.
pub(crate) use layout::{
    Niche, UnionLayout, drop_flag, layout_bound, storage_layout, union_layout,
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
/// runtime (`tz_soft_*` in `numeric.c`). The driver chooses with `driver::f16_path`; the library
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

/// M19: the IR of an executable for an Apple target. The function that writes a trap's message, the report
/// of a callback called after `main` and the report of a missing weak symbol (`@tz.trap.write`) asks the
/// runtime where the report goes, so that a process whose standard error is closed or `/dev/null` (one
/// started from Finder, the Dock, `open` or launchd) leaves it in unified logging. IR without the writer
/// comes back byte for byte, and so does IR that already went through here.
pub(crate) fn darwin_report(ir: String) -> String {
    const DEFINITION: &str = "define internal void @tz.trap.write(";
    let Some(start) = ir.find(DEFINITION) else {
        return ir;
    };
    // The line of the definition may have got attributes since (the frame pointers of a build that writes
    // the chain of frames, B10), so what is compared and replaced is the body after it.
    let body_of = |writer: &'static str| &writer[writer.find('\n').expect("writer header") + 1..];
    let body = start + ir[start..].find('\n').expect("writer header") + 1;
    if ir[body..].starts_with(body_of(traps::TRAP_WRITE_DARWIN)) {
        return ir;
    }
    let original = body_of(traps::TRAP_WRITE);
    assert!(
        ir.matches(DEFINITION).count() == 1 && ir[body..].starts_with(original),
        "unexpected @tz.trap.write definition in Apple IR"
    );
    let mut ir = ir;
    ir.replace_range(
        body..body + original.len(),
        body_of(traps::TRAP_WRITE_DARWIN),
    );
    for declaration in traps::DARWIN_REPORT_DECLARATIONS {
        if !ir.lines().any(|line| line == declaration) {
            if !ir.ends_with('\n') {
                ir.push('\n');
            }
            ir.push_str(declaration);
            ir.push('\n');
        }
    }
    ir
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
    let mut exports: BTreeSet<_> = module
        .functions
        .iter()
        .filter(|function| function.exported)
        .map(|function| format!("tz_{}", function.name))
        .collect();
    if io_entry(module) || main_entry(module) {
        exports.insert("tsuzuri_main".into());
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
        if line.starts_with("define ")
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
            if !output.contains(declaration) {
                let _ = writeln!(output, "{declaration}");
            }
        }
    }
    if has_debug_write {
        for declaration in [
            "declare ptr @GetStdHandle(i32)",
            "declare i64 @_get_osfhandle(i32)",
            "declare ptr @_set_thread_local_invalid_parameter_handler(ptr)",
        ] {
            if !output.contains(declaration) {
                let _ = writeln!(output, "{declaration}");
            }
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
            if !output.contains(declaration) {
                let _ = writeln!(output, "{declaration}");
            }
        }
    } else if needs_trap_fail {
        let declaration = "declare void @RaiseFailFastException(ptr, ptr, i32)";
        if !output.contains(declaration) {
            let _ = writeln!(output, "{declaration}");
        }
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

/// W05: the copy of `tsuzuri_alloc` and `tsuzuri_free` that a Windows DLL exports. `link.exe`
/// cannot export a weak definition without COMDAT and LLD names a weak import `.weak.<name>.default.<symbol>`,
/// so the DLL defines them strongly. Only a Windows `--emit shared` build calls this; every other
/// output keeps the weak definitions that let several Tsuzuri objects share one host.
pub(crate) fn with_exported_allocator(ir: String) -> String {
    let mut output = String::with_capacity(ir.len() + 16);
    for line in ir.lines() {
        if line.starts_with(WEAK_ALLOC_HEADER)
            || line.starts_with(WEAK_FREE_HEADER)
            || line.starts_with(WEAK_FREE_TENSOR_PREFIX)
        {
            let _ = writeln!(output, "define dllexport {}", &line["define weak ".len()..]);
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
fn with_coff_comdats(ir: &str) -> String {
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

/// Lowers the standard IO to the WASI host: its `declare`s lose the `tsuzuri_io` import attributes,
/// so `src/runtime/os-wasi.c` defines the functions instead of the embedder.
pub(crate) fn with_wasi_host(ir: &str) -> String {
    let mut output = ir.to_owned();
    for name in ["read_line", "write"] {
        output = output.replace(
            &format!(" \"wasm-import-module\"=\"tsuzuri_io\" \"wasm-import-name\"=\"{name}\""),
            "",
        );
    }
    output
}

/// Makes the declarations of the Net primitives imports of `tsuzuri_net` (`--wasm-feature net`, E09 Phase 3): only the
/// functions that the program reaches are declared, so only those are imported. The generated JavaScript bindings
/// implement them.
pub(crate) fn with_net_imports(ir: &str) -> String {
    let mut output = String::with_capacity(ir.len() + 256);
    for line in ir.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        match body
            .strip_prefix("declare ")
            .and_then(|declaration| declaration.split_once(" @tsuzuri_net_"))
            .filter(|_| body.ends_with(')'))
        {
            Some((_, rest)) => {
                let name = rest.split('(').next().unwrap_or(rest);
                output.push_str(body);
                output.push_str(&format!(
                    " \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"{name}\"{}",
                    &line[body.len()..]
                ));
            }
            None => output.push_str(line),
        }
    }
    output
}

/// TZ09: the Net imports of a wasm32 module that spawns (`--wasm-feature jspi`), which suspend the G
/// that calls them. Each declaration becomes the import `@tz.jspi.net.<name>`, and `@tsuzuri_net_<name>`
/// a function that keeps the G's stack pointer, stack bounds and record (the runtime's current G)
/// across the call, with the scheduler's stack in place meanwhile (`src/runtime/tzroutine-jspi.ll`,
/// which the driver appends): the Gs that run while it is suspended change them, and JSPI keeps only
/// the engine's stack. The function is `noinline`, so that the caller's stack checks never see the
/// scheduler's bounds.
pub(crate) fn with_switching_net_imports(ir: &str) -> String {
    let mut output = String::with_capacity(ir.len() + 1024);
    let mut wrappers = String::new();
    for line in ir.split_inclusive('\n') {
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
            output.push_str(line);
            continue;
        };
        let _ = writeln!(
            output,
            "declare {result} @tz.jspi.net.{name}({parameters}) \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"{name}\""
        );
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
    if !wrappers.is_empty() {
        if !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&wrappers);
    }
    output
}

/// Sets the WASM heap limit in the heap runtime's three comparisons, and in the one of
/// `@tz.string.latin1_fits` (PM03: the same limit on the UTF-16 size of a Latin-1 string). Only whole
/// lines match, so string constants containing the same text stay unchanged.
pub(crate) fn with_wasm_heap_limit(ir: String, limit: u64) -> String {
    if limit == crate::driver::DEFAULT_WASM_MAX_MEMORY {
        return ir;
    }
    let mut output = String::with_capacity(ir.len());
    for line in ir.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let ending = &line[body.len()..];
        let _ = match body {
            "  %fits = icmp ule i64 %size, 16777184"
            | "  %fits = icmp ule i64 %new_size, 16777184"
            | "  %latin1_fits = icmp ule i64 %size, 16777184" => {
                let (prefix, _) = body
                    .rsplit_once(' ')
                    .expect("heap limit lines end with a constant");
                write!(output, "{prefix} {}{ending}", limit - 32)
            }
            "  %within = icmp ule i64 %end, 16777216" => {
                write!(output, "  %within = icmp ule i64 %end, {limit}{ending}")
            }
            // Above 2 GiB `%begin + %needed` can wrap in i32; `%begin` never exceeds the limit.
            "  %within = icmp ule i32 %end, 16777216" if limit > 1 << 31 => write!(
                output,
                "  %room = sub i32 {limit}, %begin{ending}  %within = icmp ule i32 %needed, %room{ending}"
            ),
            "  %within = icmp ule i32 %end, 16777216" => {
                write!(output, "  %within = icmp ule i32 %end, {limit}{ending}")
            }
            _ => write!(output, "{line}"),
        };
    }
    output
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
#[path = "llvm_io.rs"]
mod io;
#[path = "llvm_list.rs"]
mod list;
#[path = "llvm_mainthread.rs"]
mod mainthread;
#[path = "llvm_math.rs"]
mod math;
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
#[path = "llvm_timer.rs"]
mod timer;
#[path = "llvm_wait.rs"]
mod wait;
pub(crate) use gpu_host::{runtime_source as gpu_runtime_source, with_wasm_gpu_host};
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

pub fn emit_with_options(
    module: &CheckedModule,
    options: EmitOptions,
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

/// `emit_with_options` with the string form that `form` names, instead of that of
/// `TSUZURI_STRINGS` or the default (PM03).
pub fn emit_with_strings(
    module: &CheckedModule,
    options: EmitOptions,
    form: StringForm,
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
            strings: Some(form),
            ..Instrumentation::default()
        },
    )
    .map(|(ir, _)| ir)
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
            wasm_simd128: options.wasm_simd128,
            allocator: options.allocator,
            f16: options.f16,
            ..Instrumentation::default()
        },
    )?;
    let numbering = numbering(ir.len());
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
    if sources.is_empty() {
        return Err(Diagnostic::of(
            DiagnosticKind::DebugInfoWithoutSourceMap,
            "debug information requires a source map",
            Span::default(),
        ));
    }
    let tests = runner_selection(module, options.entry);
    let (ir, marks) = emit_program(
        module,
        options.entry,
        options.wasm,
        tests.as_deref(),
        options.debug_output,
        Instrumentation {
            traps: trap_info,
            debug: Some((sources, optimized)),
            runtime_objects: options.runtime_objects,
            wasm_simd128: options.wasm_simd128,
            allocator: options.allocator,
            f16: options.f16,
            ..Instrumentation::default()
        },
    )?;
    if let Some(marks) = marks {
        let numbering = numbering(ir.len());
        traps::instrument_numbered(ir, module, marks, sources, options.wasm, false, numbering)
    } else {
        Ok(EmitOutput {
            ir,
            trap_sites: Vec::new(),
            stable_sites: false,
        })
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
    emit_native(
        module,
        options,
        sources,
        debug,
        trap_info,
        cpu::host_levels(),
        options.entry == Entry::Console,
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
    emit_native(
        module,
        options,
        sources,
        debug,
        trap_info,
        levels,
        false,
        &|_| TrapNumbering::Dense,
    )
}

#[allow(clippy::too_many_arguments)]
fn emit_native(
    module: &CheckedModule,
    options: EmitOptions,
    sources: &[TrapSource<'_>],
    debug: Option<bool>,
    trap_info: bool,
    levels: u8,
    executable_roots: bool,
    numbering: &dyn Fn(usize) -> TrapNumbering,
) -> Result<EmitOutput, Diagnostic> {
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
            },
        )?;
        domain_without_callbacks(module, &output.ir)?;
        return Ok(output);
    }
    let trusted_array = sources.iter().any(|source| {
        source.path == "std/Array.tz" && source.text == include_str!("../std/Array.tz")
    });
    let (ir, marks) = emit_program(
        module,
        options.entry,
        false,
        None,
        options.debug_output,
        Instrumentation {
            traps: trap_info,
            debug: debug.map(|optimized| (sources, optimized)),
            cpu_dispatch: trusted_array,
            allocator: options.allocator,
            f16: options.f16,
            multiversion: true,
            runtime_objects: options.runtime_objects,
            wasm_simd128: false,
            executable_roots,
            ..Instrumentation::default()
        },
    )?;
    let mut output = if let Some(marks) = marks {
        let numbering = numbering(ir.len());
        traps::instrument_with(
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
        )?
    } else {
        EmitOutput {
            ir,
            trap_sites: Vec::new(),
            stable_sites: false,
        }
    };
    output.ir = cpu::multiversion(output.ir, module, levels, options.f16)?;
    if backtrace {
        output.ir = traps::with_frame_pointers(&output.ir);
    }
    Ok(output)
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
            trap_return: true,
            runtime_objects: options.runtime_objects,
            wasm_simd128: false,
            allocator: options.allocator,
            f16: options.f16,
            multiversion: cpu_dispatch,
            executable_roots: mode.executable_roots,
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
fn cpu_kernel(function: &CheckedFunction) -> Option<&'static str> {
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

/// `heap-native.ll` over the tracked allocator of the trap runtime.
fn heap_native_tracked() -> &'static str {
    static HEAP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HEAP.get_or_init(|| {
        include_str!("runtime/heap-native.ll")
            .replace("@malloc", "@tsuzuri_tracked_malloc")
            .replace("@realloc", "@tsuzuri_tracked_realloc")
            .replace("@free", "@tsuzuri_tracked_free")
    })
}

/// A heap runtime renamed to the base under `heap-counting.ll` (F13 Phase 2). The trap
/// sites of the renamed functions stay allocation failures (`traps::runtime_kind`), as those of the
/// `.unlocked` functions that the threads wrappers call.
fn counted_base(heap: &str) -> String {
    heap.replace("@tz.alloc(", "@tz.alloc.base(")
        .replace("@tz.free(", "@tz.free.base(")
        .replace("@tz.realloc(", "@tz.realloc.base(")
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
    numbering: &dyn Fn(usize) -> TrapNumbering,
) -> Result<EmitOutput, Diagnostic> {
    let (ir, marks) = emit_program(
        module,
        options.entry,
        true,
        None,
        options.debug_output,
        Instrumentation {
            traps: trap_info,
            debug: debug.map(|optimized| (sources, optimized)),
            cpu_dispatch: false,
            runtime_objects: options.runtime_objects,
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
            strings: None,
            executable_roots: false,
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
    if let Some(marks) = marks {
        let numbering = numbering(ir.len());
        traps::instrument_numbered(ir, module, marks, sources, true, false, numbering)
    } else {
        Ok(EmitOutput {
            ir,
            trap_sites: Vec::new(),
            stable_sites: false,
        })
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
    wasm_simd128: bool,
    /// The `--wasm-feature tail-call` of a WebAssembly build: guaranteed tail calls are `musttail` there too (PM09).
    wasm_tail_call: bool,
    traps: bool,
    debug: Option<(&'a [TrapSource<'a>], bool)>,
    cpu_dispatch: bool,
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
    /// The form of the strings that the program makes (PM03); `None` takes `TSUZURI_STRINGS` or the default.
    strings: Option<StringForm>,
    /// A native executable emits only what its entry and exports reach (PB03 D1).
    executable_roots: bool,
}

fn emit_program(
    module: &CheckedModule,
    entry: Entry,
    wasm: bool,
    tests: Option<&[usize]>,
    debug_output: bool,
    instrumentation: Instrumentation<'_>,
) -> Result<(String, Option<traps::Marks>), Diagnostic> {
    // Layouts that depend on the target (the null-pointer niche) read it while the program is
    // emitted, in both passes.
    let _target = layout::target_scope(wasm);
    let mut exhausted = false;
    let first = emit_program_in(
        module,
        entry,
        wasm,
        tests,
        debug_output,
        instrumentation,
        Drain::InRequestOrder,
        &mut exhausted,
    )?;
    let (output, marks) = if !exhausted {
        first
    } else {
        // The worker budget ran out. Request order spreads it over every chain and cuts each of them
        // part-way. This pass emits each function right before the functions it names and the workers
        // of each function right after it, so the chains of as many functions as the budget allows are
        // complete and the others keep the generic path.
        emit_program_in(
            module,
            entry,
            wasm,
            tests,
            debug_output,
            instrumentation,
            Drain::DepthFirst,
            &mut exhausted,
        )?
    };
    // The passes over the whole text run once, on the program that is kept: the text of a large
    // program has hundreds of thousands of lines, and the first pass of an exhausted budget is
    // thrown away.
    // TZ11, TZ12: a native Parallel.* starts helper tzroutines without a spawn of its own: their
    // frames need the probes, as in a program that spawns.
    let spawn = spawns(module);
    let spawning = spawn || (!wasm && scheduler_parallel(module));
    let output = if spawning {
        with_tzroutine_scopes(output, &tzroutine_boundaries(module))
    } else {
        output
    };
    // Windows probes a frame larger than a page with `__chkstk` already, and there LLVM reads the
    // value of `probe-stack` as the name of the function to call instead.
    let output = if spawning {
        with_stack_probes(output, wasm || !crate::target::current_platform().windows())
    } else {
        output
    };
    // TZ08: on WebAssembly the tzroutines of JSPI share one thread, and a call holds no P there.
    let output = if blocking_externs(module, wasm) {
        with_blocking_externs(output, &extern_symbols(module), &tzroutine_exports(module))
    } else {
        output
    };
    // TZ10: the tzroutines that a native program spawns check sysmon's requests to yield. A program
    // whose only tzroutines are the helpers of `Parallel.*` needs no check, since nothing waits for
    // them: its other threads hold no P. But a helper that waits in its callback (a nested
    // `Parallel.*`) may go on on another thread, so there the runtime's functions that read thread
    // storage are `noinline` when the code that the helpers run may wait (TZ14); otherwise its IR
    // stays as it is. WebAssembly's JSPI tzroutines share one thread and are not preempted (TZ09).
    let output = if wasm {
        output
    } else if spawn {
        preempt::with_preemption_checks(output, &preempt::opaque_functions(module))
    } else if spawning {
        preempt::with_thread_storage_noinline(output)
    } else {
        output
    };
    Ok((
        simd::with_vector_alignment(unique_declarations(limit_worker_inlining(output))),
        marks,
    ))
}

/// The functions that a host or a runner calls and that must not return before the tzroutines
/// spawned in them have finished (D-61 decision 1): `tsuzuri_main`, the test and bench runners and
/// every export. `@main` waits in `console_main`, before it prints the result.
fn tzroutine_boundaries(module: &CheckedModule) -> BTreeSet<String> {
    let mut boundaries: BTreeSet<String> =
        ["tsuzuri_main", "tsuzuri_test_run", "tsuzuri_bench_sample"]
            .into_iter()
            .map(String::from)
            .collect();
    for function in module.functions.iter().filter(|function| function.exported) {
        boundaries.insert(format!("tz_{}", function.name));
    }
    boundaries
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
pub(crate) fn with_stack_probes(ir: String, probe: bool) -> String {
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
        output.push_str(&line[..at]);
        if probe {
            output.push_str(PROBE);
        }
        output.push_str(&line[at..]);
        // The constant allocas of the entry block go to its top. One after a call would leave the
        // entry block when the call is inlined and become a dynamic alloca, which the probed
        // lowering of AArch64 can leave misaligned.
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

/// Emits the program once, up to the passes over its whole text. `exhausted` tells whether a worker
/// request found the budget spent.
#[allow(clippy::too_many_arguments)]
fn emit_program_in(
    module: &CheckedModule,
    entry: Entry,
    wasm: bool,
    tests: Option<&[usize]>,
    debug_output: bool,
    instrumentation: Instrumentation<'_>,
    drain: Drain,
    exhausted: &mut bool,
) -> Result<(String, Option<traps::Marks>), Diagnostic> {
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
    let string_form = match instrumentation.strings {
        Some(form) => form,
        None => StringForm::from_environment()?,
    };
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
    let mut output = String::from(
        "; Tsuzuri - deterministic LLVM IR\nsource_filename = \"tsuzuri\"\n%tz.string = type { ptr, i64 }\n%tz.utf8string = type { ptr, i64 }\n%tz.array = type { ptr, i64 }\n%tz.list = type { ptr, i64 }\n%tz.vec = type { ptr, i64, i64 }\n%tz.closure = type { ptr, ptr }\n%tz.closure.desc = type { ptr, ptr, ptr }\n%tz.abi.buffer = type { ptr, i64 }\n",
    );
    // A14: only a program that writes `dyn` defines the dyn value type.
    if module.uses_dyn {
        output.push_str("%tz.dyn = type { ptr, ptr }\n");
    }
    output.push_str(&host_abi::type_definitions(module));
    debug_assert!(!instrumentation.executable_roots || entry == Entry::Console);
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
    let pruned = roots.is_some() && tests.is_none();
    let (roots, reachable) = program_reach(module, roots.as_deref(), entry == Entry::BenchRunner);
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
    // An executable defines the types of the program that it would be without pruning. A drop or a builtin
    // loads types that no emitted body names (the drop of a `DataChannel.Sender<'a>` loads `'a`), the unpruned
    // program has them defined by the functions that are now gone, and a definition costs a line (PB03 D1).
    let named = if pruned {
        let unpruned = program_reach(module, None, entry == Entry::BenchRunner).1;
        let all: Vec<bool> = (0..module.functions.len())
            .map(|id| unpruned.contains(&id))
            .collect();
        named_types(module, &all)
    } else {
        named_types(module, &emitted)
    };
    let generic = |ty: &&Type| matches!(ty, Type::Record(_, arguments) | Type::Union(_, arguments) if !arguments.is_empty());
    let record_types = (0..module.records.len())
        .filter(|id| module.records[*id].parameters.is_empty())
        .map(|id| Type::Record(id, Box::default()))
        .filter(|ty| {
            let Type::Record(id, _) = ty else {
                unreachable!()
            };
            module.records[*id].origin == ModuleOrigin::User || named.contains(ty)
        })
        .chain(
            named
                .iter()
                .filter(generic)
                .filter(|ty| matches!(ty, Type::Record(..)))
                .cloned(),
        );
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
    let union_types = (0..module.unions.len())
        .filter(|id| module.unions[*id].parameters.is_empty())
        .map(|id| Type::Union(id, Box::default()))
        .filter(|ty| {
            let Type::Union(id, _) = ty else {
                unreachable!()
            };
            module.unions[*id].origin == ModuleOrigin::User || named.contains(ty)
        })
        .chain(
            named
                .iter()
                .filter(generic)
                .filter(|ty| matches!(ty, Type::Union(..)))
                .cloned(),
        );
    let mut union_definitions = String::new();
    for ty in union_types {
        let Type::Union(id, arguments) = &ty else {
            unreachable!("only union types are collected")
        };
        if module.types().recursive(&ty) {
            let _ = writeln!(
                union_definitions,
                "{} = type {{ ptr, ptr, ptr, i32, {} }}",
                recursive::node_type(&ty, module),
                layout::node_region(&ty, module)
            );
        } else {
            let destination = match union_layout(*id, arguments, module) {
                UnionLayout::Enum => &mut output,
                // A union with a niche is its payload, and has no type of its own.
                UnionLayout::Niche { .. } => continue,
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
    let mut globals = Globals {
        wasm,
        spawns: spawns(module),
        scheduler: !wasm && (spawns(module) || scheduler_parallel(module)),
        waits: waits(module),
        tzroutine: uses_tzroutine(module),
        blocking_externs: blocking_externs(module, wasm),
        memory64: instrumentation.memory64,
        // WASM has no `half` instructions: LLVM would call `__extendhfsf2` and `__truncsfhf2`.
        f16: if wasm {
            F16Path::Soft
        } else {
            instrumentation.f16
        },
        traps: instrumentation.traps.then(traps::Marks::default),
        cpu_dispatch: instrumentation.cpu_dispatch && !wasm,
        multiversion: instrumentation.multiversion && !wasm,
        coverage: instrumentation.coverage.cloned(),
        seed: instrumentation.seed,
        recursive_functions: escape::recursive_functions(module),
        tail_calls,
        tail_groups: if tail_calls {
            escape::tail_groups(module)
        } else {
            Vec::new()
        },
        range_flags,
        strings: string_form,
        overflow: crate::overflow::active().map(overflow_emit::Report::new),
        user_drops: std::rc::Rc::new(identity_drops(module, &emitted)),
        guard_callbacks_after_main: !wasm && entry == Entry::Console,
        main_thread: std::rc::Rc::new(crate::check::main_thread_functions(module)),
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
    let mut specializations = Specializations::new(module);
    let order = match drain {
        Drain::InRequestOrder => (0..module.functions.len()).collect(),
        Drain::DepthFirst => call_specialization::reference_order(module),
    };
    for id in order {
        let function = &module.functions[id];
        // A callback extern, extern view, or C data symbol has no standalone function body: calls are lowered inline.
        if !emitted[id]
            || matches!(&function.body.kind, TypedExprKind::HostCall(import, _) if import.callbacks || import.lowers_inline())
        {
            continue;
        }
        let start = output.len();
        let emitter = FunctionEmitter::new(
            module,
            function,
            id,
            &mut builtins,
            &mut intrinsics,
            &mut globals,
            &mut specializations,
        );
        output.push_str(&emitter.emit());
        output.push_str(&closure_wrappers(
            module,
            function,
            id,
            &mut builtins,
            &mut intrinsics,
            &mut globals,
            &mut specializations,
        ));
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
                let wrapper = export_wrapper(function, module);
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
                &format!("@tz_{}", function.name),
                &mut globals,
            ));
        }
        if let Some(marks) = &mut globals.traps {
            marks.source(&output[start..], function);
        }
        if drain == Drain::DepthFirst {
            call_specialization::emit_workers(
                module,
                &mut builtins,
                &mut intrinsics,
                &mut globals,
                &mut specializations,
                drain,
                &mut output,
            );
        }
    }
    output.push_str(&emit_dyn_tables(
        module,
        &emitted,
        &mut builtins,
        &mut intrinsics,
        &mut globals,
        &mut specializations,
    ));
    call_specialization::emit_workers(
        module,
        &mut builtins,
        &mut intrinsics,
        &mut globals,
        &mut specializations,
        drain,
        &mut output,
    );
    *exhausted = specializations.exhausted();
    // The functions passed to the host as callbacks or Block invoke functions get ABI wrappers, in id order.
    let callback_ids = std::mem::take(&mut globals.callbacks);
    let objc_block_ids = std::mem::take(&mut globals.objc_blocks);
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
        output.push_str(&debug::wrapper(
            wrapper,
            module,
            function,
            &format!("@tz.callback.{}", function.qualified_name()),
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
        output.push_str(&debug::wrapper(
            wrapper,
            module,
            function,
            &format!("@tz.callback.objc-block.{}", function.qualified_name()),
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
        output.push_str(&debug::wrapper(
            io_wrapper,
            module,
            &module.functions[module.entry.unwrap()],
            "@tsuzuri_main",
            &mut globals,
        ));
    }
    if entry == Entry::Library && main_entry(module) {
        output.push_str(&debug::wrapper(
            library_def_main(module, wasm, main_thread_entry),
            module,
            &module.functions[module.entry.unwrap()],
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
        output.push_str(&debug::wrapper(
            console_main(
                module,
                uses_args,
                spawns(module),
                mark_main_done,
                main_thread_boundary,
                main_pool,
            ),
            module,
            &module.functions[module.entry.unwrap()],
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
            let function = &module.functions[module.benches[*selected].function];
            let posted = if main_thread_boundary {
                mainthread::MAIN_THREAD_BOUNDARY_DONE_CALL
            } else {
                ""
            };
            let check = if main_thread_runs.contains(&module.benches[*selected].function) {
                mainthread::MAIN_THREAD_CHECK_CALL
            } else {
                ""
            };
            let _ = writeln!(
                output,
                "bench{index}:\n{check}  %result{index} = call i64 @tz.fn.{}(i64 %iterations)\n{posted}  ret i64 %result{index}",
                function.qualified_name()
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
            let function = &module.functions[module.tests[*selected].function];
            let posted = if main_thread_boundary {
                mainthread::MAIN_THREAD_BOUNDARY_DONE_CALL
            } else {
                ""
            };
            let check = if main_thread_runs.contains(&module.tests[*selected].function) {
                mainthread::MAIN_THREAD_CHECK_CALL
            } else {
                ""
            };
            let _ = writeln!(
                runner,
                "test{index}:\n{check}  %result{index} = call i8 @tz.fn.{}()\n{posted}  ret i32 0",
                function.qualified_name()
            );
        }
        runner.push_str("}\n");
        // With debug information the dispatch is an artificial subprogram whose calls have
        // locations, so a test that optimization inlines into it keeps its line table (G16).
        output.push_str(&match selected.first() {
            Some(first) => debug::wrapper(
                runner,
                module,
                &module.functions[module.tests[*first].function],
                "@tsuzuri_test_run",
                &mut globals,
            ),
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
        output.push_str(&report.runtime(wasm)?);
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
    let mut runtime_symbols = crate::runtime_cache::RuntimeSymbols::collect(&output);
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
        if wasm || crate::target::current_platform().windows() || instrumentation.trap_return {
            runtime_symbols.append(&mut output, host_abi::allocator());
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
    if mutex && parallel {
        output = output.replace(
            "call void @tsuzuri_task_parallel(",
            "call void @tz.mutex.parallel(",
        );
    }
    if parallel || mutex || channel {
        // The runtime pieces end with a newline (TZ15); this keeps the declarations on lines of
        // their own after any text above that does not.
        if (mutex || channel) && !output.ends_with('\n') {
            output.push('\n');
        }
        let sequential = wasm && !instrumentation.wasm_threads;
        // TZ09: the DataChannel of a WebAssembly program that spawns is the one of the tzroutine
        // runtime of JSPI (tzroutine.c's, as natively), whose waits suspend the G.
        let wasm_channel = channel && sequential && !spawning;
        if parallel && sequential {
            runtime_symbols.append(&mut output, include_str!("runtime/task-wasm.ll"));
        } else if parallel {
            output.push_str("declare void @tsuzuri_task_parallel(ptr, ptr, i64)\n");
        }
        if (mutex && sequential) || wasm_channel {
            runtime_symbols.append(&mut output, include_str!("runtime/sync-wasm.ll"));
            if wasm_channel {
                runtime_symbols.append(&mut output, include_str!("runtime/channel-wasm.ll"));
            }
        }
        if mutex && !sequential {
            output.push_str(
                "declare i32 @tsuzuri_mutex_lock(ptr)\ndeclare void @tsuzuri_mutex_unlock(ptr)\ndeclare i32 @tsuzuri_mutex_parallel_ok()\n",
            );
        }
        if channel && !wasm_channel {
            if wasm && !sequential {
                output.push_str("declare i32 @tsuzuri_mutex_wait_ok()\n");
            }
            output.push_str(
                "declare i32 @tsuzuri_channel_send(ptr, ptr)\ndeclare i32 @tsuzuri_channel_recv(ptr, ptr)\ndeclare void @tsuzuri_channel_clone_sender(ptr)\ndeclare i32 @tsuzuri_channel_close(ptr, i32)\n",
            );
        }
        if mutex && parallel {
            runtime_symbols.append(&mut output, include_str!("runtime/sync.ll"));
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
               %res = call i64 @tz_bid64_add(i64 %a, i64 %b)\n\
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
               %res = call i64 @tz_bid64_sub(i64 %a, i64 %b)\n\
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
               %res = call i32 @tz_bid64_cmp(i64 %a, i64 %b)\n\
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
                   %sres = call i64 @tz_fix64_mul_mode(i64 %a, i64 %b, i32 {scale}, i32 0, ptr %st)\n\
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
    if runtime_symbols.prefix("tz_soft_")
        || runtime_symbols.prefix("tz_bid")
        || runtime_symbols.prefix("tz_fix")
        || runtime_symbols.prefix("tz_rat")
    {
        if instrumentation.runtime_objects {
            runtime_symbols.append(&mut output, crate::runtime_cache::numeric_declarations());
        } else {
            // The runtime declares these intrinsics too, and a module cannot declare one twice.
            for declaration in [
                "declare void @llvm.trap()\n",
                "declare void @llvm.lifetime.start.p0(i64 immarg, ptr)\n",
                "declare void @llvm.lifetime.end.p0(i64 immarg, ptr)\n",
            ] {
                output = output.replace(declaration, "");
            }
            runtime_symbols.append(&mut output, include_str!("runtime/numeric.ll"));
        }
    }
    if runtime_symbols.prefix("tz_math_") {
        runtime_symbols.append(
            &mut output,
            if instrumentation.runtime_objects {
                crate::runtime_cache::math_declarations()
            } else {
                include_str!("runtime/math.ll")
            },
        );
        let mut declarations = BTreeSet::new();
        output = output
            .lines()
            .filter(|line| {
                !line.starts_with("declare ")
                    || declarations.insert(
                        line.split_once('@')
                            .unwrap()
                            .1
                            .split('(')
                            .next()
                            .unwrap()
                            .to_owned(),
                    )
            })
            .collect::<Vec<_>>()
            .join("\n");
        output.push('\n');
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
    if instrumentation.wasm_threads {
        let threads = include_str!("runtime/heap-wasm-threads.ll");
        if allocator == Allocator::Counting {
            runtime_symbols.append(&mut output, &counted_base(threads));
        } else {
            runtime_symbols.append(&mut output, threads);
        }
    }
    if runtime_symbols.prefix("tz.string.")
        || reads_counters
        || runtime_symbols.prefix("tz.utf8string.")
        || runtime_symbols.prefix("tz.free")
        || runtime_symbols.prefix("tz.alloc")
        || runtime_symbols.prefix("tz.realloc")
    {
        let string_runtime = output.len();
        output.push_str(include_str!("runtime/string.ll"));
        output.push_str(include_str!("runtime/utf8string.ll"));
        let cpu_utf16 = cfg!(any(target_arch = "x86", target_arch = "x86_64"));
        if !wasm
            && instrumentation.cpu_dispatch
            && (runtime_symbols.contains("tz.string.from_utf8")
                || (cpu_utf16 && runtime_symbols.contains("tz.utf8string.from_string"))
                || runtime_symbols.contains("tz.string.validate_utf8"))
        {
            let mut utf_runtime = include_str!("runtime/string_v128.ll")
                .replace(
                    "@tz.string.validate_utf8(ptr",
                    "@tz.string.validate_utf8.portable(ptr",
                )
                .replace(
                    "@tz.string.from_utf8(ptr",
                    "@tz.string.from_utf8.portable(ptr",
                );
            if cpu_utf16 {
                utf_runtime = utf_runtime.replace(
                    "@tz.utf8string.from_string(ptr",
                    "@tz.utf8string.from_string.portable(ptr",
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
            output.push_str(&string_form.string_runtime(
                &utf16,
                !wasm || instrumentation.wasm_simd128,
                limited,
            )?);
        }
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
            heap_native_tracked().into()
        } else {
            include_str!("runtime/heap-native.ll").into()
        };
        match allocator {
            Allocator::System => output.push_str(&heap),
            Allocator::Host if wasm => output.push_str(&heap_host_wasm()),
            Allocator::Host => output.push_str(include_str!("runtime/heap-host.ll")),
            Allocator::Small => {
                output.push_str(include_str!("runtime/heap-small.ll"));
                output.push_str(include_str!("runtime/heap-small-native.ll"));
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
    }
    #[cfg(debug_assertions)]
    check_copy_inventory(module, &globals.emitted_copies);
    // The report writes through `write(2)`, declared as the trap reports declare it (A23).
    if globals.overflow.is_some() && !wasm && !output.contains("declare i64 @write(") {
        output.push_str("declare i64 @write(i32, ptr, i64)\n");
    }
    check_data_symbol_declares(&output, &globals.data_symbols)?;
    Ok((facts::reuse_pure_calls(module, output), globals.traps))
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

/// Keeps the first `declare` of each symbol. The generated code writes its declarations before
/// the runtime IR is appended, so an intrinsic that both declare, such as `llvm.smin.i32`, stays
/// as the generated code declared it and the runtime's copy, which only adds an attribute group
/// that LLVM gives the intrinsic by name anyway, is dropped (D12). IR without a repeated
/// declaration is returned as it is, byte for byte.
/// D16: emits `@tz.rat.op{op}.b{bits}` (`op`: `0=add, 1=sub, 2=mul, 3=div`), combining a
/// zero-GCD inline register fast path (same-denominator `+-` and half-width `< 2^(bits/2 - 1)`
/// arithmetic) with the Binary GCD + Knuth pre-reduction slow path `@tz_rat64_op` / `@tz_rat128_op`.
fn emit_rational_fast_helper(sym: &str, bits: u16, op: u8) -> String {
    let shift = (bits / 2) - 1;
    let min_val = format!("-{}", 1u128 << (bits - 1));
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
               br i1 %same_d, label %same_den, label %check_half\n\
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
             check_half:\n"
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
           %or0 = or i{bits} %abs_na, %da\n\
           %or1 = or i{bits} %abs_nb, %db\n\
           %or_all = or i{bits} %or0, %or1\n\
           %hi = lshr i{bits} %or_all, {shift}\n\
           %is_fast = icmp eq i{bits} %hi, 0\n\
           br i1 %is_fast, label %fast, label %slow\n\
         fast:\n"
    );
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
            "  %st = call i32 @tz_rat64_op(ptr %sn_slot, ptr %sd_slot, i64 %na, i64 %da, i64 %nb, i64 %db, i32 {op})\n\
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
               %st = call i32 @tz_rat128_op(ptr %sn_lo, ptr %sn_hi, ptr %sd_lo, ptr %sd_hi, i64 %alo, i64 %ahi, i64 %dalo, i64 %dahi, i64 %blo, i64 %bhi, i64 %dblo, i64 %dbhi, i32 {op})\n\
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
    let mut decls = String::new();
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

fn unique_declarations(ir: String) -> String {
    if !repeats_a_declaration(&ir) {
        return ir;
    }
    let mut declared = BTreeSet::new();
    ir.split_inclusive('\n')
        .filter(|line| declared_symbol(line).is_none_or(|symbol| declared.insert(symbol)))
        .collect()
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

struct Globals {
    /// The program can start a tzroutine (TZ02).
    spawns: bool,
    /// Code of this native program can run on a tzroutine of the scheduler: it spawns, or it
    /// calls `Parallel.*`, whose chunks run on helper tzroutines (the `spawning` of `emit`).
    /// `ObjC.with_autorelease_pool` keeps the thread only then (M10 D1).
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
    memory64: bool,
    traps: Option<traps::Marks>,
    debug: Option<debug::DebugContext>,
    cpu_dispatch: bool,
    multiversion: bool,
    f16: F16Path,
    parallel_kernels: usize,
    recursive_types: BTreeSet<Type>,
    /// The values of the deferred shared blocks that the program drops, with whether they
    /// count atomically (C10).
    shared_types: BTreeSet<(Type, bool)>,
    /// W23: anchored value types whose `@tz.anchor.type.*` and `@tz.anchor.drop.*` helpers are emitted.
    anchor_types: BTreeSet<Type>,
    /// The user drop of each Drop type's `codegen_identity`, `identity_drops` (A29).
    user_drops: std::rc::Rc<BTreeMap<Type, usize>>,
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
    main_thread: std::rc::Rc<BTreeSet<usize>>,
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
    recursive_functions: Vec<bool>,
    /// Whether a call that the language guarantees to be a tail call is a `musttail` call (PM09).
    tail_calls: bool,
    /// The group of each function for guaranteed tail calls, `escape::tail_groups`; empty unless
    /// `tail_calls`.
    tail_groups: Vec<usize>,
    /// What the emitter writes where a range proof shows that an integer `+ - *` cannot overflow (PR02).
    range_flags: RangeFlags,
    /// The form of the strings that the program makes (PM03).
    strings: StringForm,
    /// The sites of the integer overflow report, while an `overflow::Scope` is alive (A23).
    overflow: Option<overflow_emit::Report>,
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
            memory64: false,
            traps: None,
            debug: None,
            cpu_dispatch: false,
            multiversion: false,
            f16: F16Path::Soft,
            parallel_kernels: 0,
            recursive_types: BTreeSet::new(),
            shared_types: BTreeSet::new(),
            anchor_types: BTreeSet::new(),
            user_drops: std::rc::Rc::default(),
            callbacks: BTreeSet::new(),
            objc_blocks: BTreeSet::new(),
            data_symbols: BTreeMap::new(),
            weak_checked_symbols: BTreeSet::new(),
            objc: objc::ObjcGlobals::default(),
            com: com::ComGlobals::default(),
            guard_callbacks_after_main: false,
            main_thread: std::rc::Rc::default(),
            main_thread_checked: false,
            coverage: None,
            seed: None,
            #[cfg(debug_assertions)]
            emitted_copies: BTreeSet::new(),
            statics: BTreeSet::new(),
            recursive_functions: Vec::new(),
            tail_calls: false,
            tail_groups: Vec::new(),
            range_flags: RangeFlags::DEFAULT,
            strings: StringForm::DEFAULT,
            overflow: None,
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
    !globals.wasm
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
    count: usize,
    immediate: bool,
) -> (String, String) {
    let name = function.qualified_name();
    if count == 0 || immediate {
        ("null".to_owned(), "null".to_owned())
    } else if !function.is_once
        && !function.owned_captures
        && function.signature.parameters[..count]
            .iter()
            .all(|ty| ty.can_capture(&module.types()))
    {
        (
            format!("@tz.env.clone.{name}.{count}"),
            format!("@tz.env.drop.{name}.{count}"),
        )
    } else {
        ("null".to_owned(), format!("@tz.env.drop.{name}.{count}"))
    }
}

/// The static descriptor of the closure of `function` with `count` captures: its code and how to
/// clone and drop its environment. It stands alone in its block, so that a reader that splits the
/// IR at blank lines finds every function at the start of its own block.
fn closure_descriptor_definition(
    module: &CheckedModule,
    function: &CheckedFunction,
    count: usize,
    immediate: bool,
) -> String {
    let name = function.qualified_name();
    let (clone, drop) = closure_slots(module, function, count, immediate);
    format!(
        "@tz.desc.{name}.{count} = internal unnamed_addr constant %tz.closure.desc {{ ptr @tz.apply.{name}.{count}, ptr {clone}, ptr {drop} }}\n\n"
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
    let name = function.qualified_name();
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
                    .all(|ty| ty.can_capture(&module.types()))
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
            let arguments = values
                .iter()
                .zip(&function.signature.parameters)
                .map(|(value, ty)| format!("{} {value}", apply.ty(ty)))
                .collect::<Vec<_>>()
                .join(", ");
            let result = apply.ty(&function.signature.result);
            let value = apply.value(format!("call {result} @tz.fn.{name}({arguments})"));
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
                module, function, count, immediate,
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
                .all(|ty| ty.can_capture(&module.types()))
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
                    apply
                        .specializations
                        .request(Specialization {
                            function: id,
                            callbacks: Vec::new(),
                            borrowed: count,
                        })
                        .map(|worker| format!("@tz.specialized.{worker}"))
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
                for (index, ty) in function.signature.parameters[..count].iter().enumerate() {
                    let pointer = apply.value(format!(
                        "getelementptr inbounds {environment}, ptr %env, i32 0, i32 {index}"
                    ));
                    let value = apply.value(format!("load {}, ptr {pointer}", apply.ty(ty)));
                    values.push(format!("{} {value}", apply.ty(ty)));
                }
                if count < arity {
                    values.push(format!(
                        "{} %argument",
                        apply.ty(&function.signature.parameters[count])
                    ));
                }
                let result = apply.ty(&function.signature.result);
                let value = apply.value(format!("call {result} {worker}({})", values.join(", ")));
                apply.instruction(format!("ret {result} {value}"));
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
            let arguments = values
                .iter()
                .zip(&function.signature.parameters)
                .map(|(value, ty)| format!("{} {value}", apply.ty(ty)))
                .collect::<Vec<_>>()
                .join(", ");
            let value = apply.value(format!(
                "call {} @tz.fn.{name}({arguments})",
                apply.ty(&function.signature.result)
            ));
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
            module, function, count, immediate,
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
        Type::Record(id, arguments) if arguments.is_empty() => {
            format!("%tz.record.{}", module.records[*id].name)
        }
        Type::Record(..) => format!("%\"tz.record.{}\"", canonical_type(ty, module)),
        Type::Union(..) if module.types().recursive(ty) => "ptr".into(),
        Type::Union(id, arguments) => match union_layout(*id, arguments, module) {
            // A union with a niche is its payload.
            UnionLayout::Niche { payload, .. } => llvm_type(&payload, module),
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

/// The LLVM constant of a literal tree of plain data, spelled without its type (D11 Phase 2). The
/// tree is a constant's value: numbers, characters, tuples, records, fixed-length arrays, and
/// unions whose payloads share one type.
fn static_constant(value: &TypedExpr, module: &CheckedModule) -> String {
    let typed = |element: &TypedExpr| {
        format!(
            "{} {}",
            llvm_type(&element.ty, module),
            static_constant(element, module)
        )
    };
    match &value.kind {
        TypedExprKind::Int(number) => number.to_string(),
        TypedExprKind::Float(text) => text.clone(),
        TypedExprKind::Rational(pair) => {
            let Type::Rational(bits) = value.ty else {
                unreachable!("a rational literal has a rational type");
            };
            format!("{{ i{bits} {}, i{bits} {} }}", pair.0, pair.1)
        }
        TypedExprKind::Bool(flag) => u8::from(*flag).to_string(),
        TypedExprKind::Unit => "0".into(),
        TypedExprKind::Tuple(elements) if elements.is_empty() => "zeroinitializer".into(),
        // A fixed-length array literal is a tuple-like aggregate of the array type.
        TypedExprKind::Tuple(elements) if matches!(value.ty, Type::FixedArray(..)) => {
            format!(
                "[{}]",
                elements.iter().map(typed).collect::<Vec<_>>().join(", ")
            )
        }
        TypedExprKind::Tuple(elements) => {
            format!(
                "{{ {} }}",
                elements.iter().map(typed).collect::<Vec<_>>().join(", ")
            )
        }
        TypedExprKind::Record(fields) if fields.is_empty() => "zeroinitializer".into(),
        TypedExprKind::Record(fields) => {
            let Type::Record(id, arguments) = &value.ty else {
                unreachable!("a record literal has a record type")
            };
            // The fields stand in the order of the LLVM type of the record.
            let mut ordered: Vec<_> = fields.iter().collect();
            ordered.sort_by_key(|(index, _)| layout::field_slot(*id, arguments, module, *index));
            format!(
                "{{ {} }}",
                ordered
                    .into_iter()
                    .map(|(_, field)| typed(field))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        TypedExprKind::Array(elements) if elements.is_empty() => "zeroinitializer".into(),
        TypedExprKind::Array(elements) => {
            format!(
                "[{}]",
                elements.iter().map(typed).collect::<Vec<_>>().join(", ")
            )
        }
        TypedExprKind::Construct {
            case_id, payload, ..
        } => {
            let Type::Union(id, arguments) = &value.ty else {
                unreachable!("a union case builds a union")
            };
            match union_layout(*id, arguments, module) {
                UnionLayout::Enum => case_id.to_string(),
                UnionLayout::Common(common) => format!(
                    "{{ {} {case_id}, {} }}",
                    tag_type(&value.ty, module),
                    match payload {
                        Some(payload) => typed(payload),
                        None => format!("{} zeroinitializer", llvm_type(&common, module)),
                    }
                ),
                UnionLayout::General { .. } | UnionLayout::Niche { .. } => {
                    unreachable!("static unions share one payload type and have a tag")
                }
            }
        }
        _ => unreachable!("a static constant holds only plain data"),
    }
}

/// The global that holds the static data of a constant (D11 Phase 2). A heap array keeps its
/// elements in `@tz.static.N.data`, which its header points at, and has no global when it is
/// empty; any other value is `@tz.static.N` itself. Both are private, unnamed, and constant.
fn static_definition(id: usize, value: &TypedExpr, module: &CheckedModule) -> Option<String> {
    if crate::abi::zstring(&value.ty, &module.types())
        && let TypedExprKind::Record(fields) = &value.kind
        && let [(_, array_expr)] = fields.as_slice()
        && let TypedExprKind::Array(elements) = &array_expr.kind
    {
        let items = elements
            .iter()
            .map(|el| match el.kind {
                TypedExprKind::Int(n) => format!("i16 {}", n as u16),
                _ => unreachable!("ZString literal elements are u16"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let len = elements.len();
        let rec_ty = llvm_type(&value.ty, module);
        return Some(format!(
            "@tz.static.{id}.data = private unnamed_addr constant [{len} x i16] [{items}], align 2\n\
             @tz.static.{id} = private unnamed_addr constant {rec_ty} {{ %tz.array {{ ptr @tz.static.{id}.data, i64 {len} }} }}"
        ));
    }
    if crate::abi::zutf8string(&value.ty, &module.types())
        && let TypedExprKind::Record(fields) = &value.kind
        && let [(_, array_expr)] = fields.as_slice()
        && let TypedExprKind::Array(elements) = &array_expr.kind
    {
        let mut escaped = String::new();
        for el in elements {
            let TypedExprKind::Int(n) = el.kind else {
                unreachable!("ZUtf8String literal elements are u8");
            };
            let byte = n as u8;
            if (0x20..=0x7E).contains(&byte) && byte != b'"' && byte != b'\\' {
                escaped.push(byte as char);
            } else {
                let _ = write!(escaped, "\\{byte:02X}");
            }
        }
        let len = elements.len();
        let rec_ty = llvm_type(&value.ty, module);
        return Some(format!(
            "@tz.static.{id}.data = private unnamed_addr constant [{len} x i8] c\"{escaped}\", align 1\n\
             @tz.static.{id} = private unnamed_addr constant {rec_ty} {{ %tz.array {{ ptr @tz.static.{id}.data, i64 {len} }} }}"
        ));
    }
    let (Type::Array(element), TypedExprKind::Array(elements)) = (&value.ty, &value.kind) else {
        return Some(format!(
            "@tz.static.{id} = private unnamed_addr constant {} {}",
            llvm_type(&value.ty, module),
            static_constant(value, module)
        ));
    };
    if elements.is_empty() {
        return None;
    }
    let contents = if matches!(**element, Type::Integer(8, _)) {
        let bytes: String = elements
            .iter()
            .map(|element| match element.kind {
                TypedExprKind::Int(number) => format!("\\{:02X}", number as u8),
                _ => unreachable!("a byte array holds integers"),
            })
            .collect();
        format!("c\"{bytes}\"")
    } else {
        static_constant(value, module)
    };
    Some(format!(
        "@tz.static.{id}.data = private unnamed_addr constant [{} x {}] {contents}, align 16",
        elements.len(),
        llvm_type(element, module)
    ))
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

/// Drops a dyn value through its vtable; moved-out storage is zero and drops nothing.
const DYN_DROP: &str = "define internal void @tz.dyn.drop(%tz.dyn %value) nounwind {\nentry:\n  %vtable = extractvalue %tz.dyn %value, 1\n  %empty = icmp eq ptr %vtable, null\n  br i1 %empty, label %exit, label %drop\ndrop:\n  %data = extractvalue %tz.dyn %value, 0\n  %destroy = load ptr, ptr %vtable\n  call void %destroy(ptr %data)\n  br label %exit\nexit:\n  ret void\n}\n\n";

/// Clones a `Copy` dyn value through its vtable's clone slot into new data.
const DYN_CLONE: &str = "define internal %tz.dyn @tz.dyn.clone(%tz.dyn %value) nounwind {\nentry:\n  %vtable = extractvalue %tz.dyn %value, 1\n  %empty = icmp eq ptr %vtable, null\n  br i1 %empty, label %exit, label %copy\ncopy:\n  %data = extractvalue %tz.dyn %value, 0\n  %slot = getelementptr inbounds { ptr, ptr }, ptr %vtable, i32 0, i32 1\n  %clone = load ptr, ptr %slot\n  %new = call ptr %clone(ptr %data)\n  %result = insertvalue %tz.dyn %value, ptr %new, 0\n  ret %tz.dyn %result\nexit:\n  ret %tz.dyn %value\n}\n\n";

/// The vtables whose slot functions the program emits, after their slot adapters and the drop
/// and clone functions of their stored types (A14 D4), in `CheckedModule::vtables` order.
fn emit_dyn_tables(
    module: &CheckedModule,
    emitted: &[bool],
    builtins: &mut Builtins,
    intrinsics: &mut BTreeSet<String>,
    globals: &mut Globals,
    specializations: &mut Specializations,
) -> String {
    let mut output = String::new();
    let mut adapters = BTreeSet::new();
    let mut drops = BTreeSet::new();
    let mut clones = BTreeSet::new();
    let mut tables = BTreeSet::new();
    for ((key, ty), functions) in &module.vtables {
        if !functions.iter().all(|id| emitted[*id]) {
            continue;
        }
        // The convention variants of a stored type have one vtable, the first one's (A29).
        let ty = &codegen_identity(ty);
        if !tables.insert((key, ty.clone())) {
            continue;
        }
        let name = canonical_type(ty, module);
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
        // The header's `size` and `align` are the model's upper bound for documentation; no code
        // reads them. The allocations of the cell and of its clone use the LLVM size instead.
        let (size, align) = storage_layout(ty, module);
        let size = size.max(1);
        if drops.insert(ty.clone()) {
            let mut drop = emitter!();
            if ty.needs_drop(&module.types()) {
                let value = drop.value(format!("load {}, ptr %data", drop.ty(ty)));
                drop.drop_value(ty, &value);
            }
            drop.instruction("call void @tz.free(ptr %data)");
            drop.instruction("ret void");
            output.push_str(&drop.auxiliary(&format!("void @\"tz.dyn.drop[{name}]\"(ptr %data)")));
        }
        if key.copy && clones.insert(ty.clone()) {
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
        for &id in functions {
            if adapters.insert(id) {
                output.push_str(&dyn_adapter(
                    module,
                    id,
                    builtins,
                    intrinsics,
                    globals,
                    specializations,
                ));
            }
        }
        let layout = &module.dyn_layouts[key];
        let slots = functions
            .iter()
            .map(|id| {
                format!(
                    "ptr @\"tz.dyn.slot.{}\"",
                    module.functions[*id].qualified_name()
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let clone = if key.copy {
            format!("ptr @\"tz.dyn.clone[{name}]\"")
        } else {
            "ptr null".into()
        };
        let mut fields = format!(
            "ptr @\"tz.dyn.drop[{name}]\", {clone}, i64 {size}, i64 {align}, [{} x ptr] [{slots}]",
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
        let _ = writeln!(
            output,
            "{} = internal unnamed_addr constant {} {{ {fields} }}",
            dyn_vtable_symbol(key, ty, module),
            dyn_vtable_type(layout)
        );
    }
    if !output.is_empty() {
        output.push('\n');
    }
    output
}

/// The slot adapter of a method function (A14 D4): `R (ptr data, A1, ..., An)` turns the data of
/// a dyn value into the method's receiver, the reference itself, the slice it holds, or the
/// value moved out of its freed allocation, and calls the method directly. A method defined
/// with fewer parameters returns a function that takes the rest.
fn dyn_adapter(
    module: &CheckedModule,
    id: usize,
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
    let receiver_type = &function.signature.parameters[0];
    let receiver = match receiver_type {
        Type::Reference(..) if receiver_type.slice_element().is_some() => {
            adapter.value("load %tz.array, ptr %data")
        }
        Type::Reference(..) => "%data".to_owned(),
        ty => {
            let value = adapter.value(format!("load {}, ptr %data", adapter.ty(ty)));
            adapter.instruction("call void @tz.free(ptr %data)");
            value
        }
    };
    let mut parameters = vec!["ptr %data".to_owned()];
    let mut values = vec![(receiver_type.clone(), receiver)];
    for (index, ty) in function.signature.parameters.iter().enumerate().skip(1) {
        parameters.push(format!("{} %a{index}", adapter.ty(ty)));
        values.push((ty.clone(), format!("%a{index}")));
    }
    let count = function.parameters.len();
    let direct = values[..count]
        .iter()
        .map(|(ty, value)| format!("{} {value}", adapter.ty(ty)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut ty = function.signature.as_type().after_arguments(count);
    let mut value = adapter.value(format!(
        "call {} @tz.fn.{}({direct})",
        adapter.ty(&ty),
        function.qualified_name()
    ));
    for (argument_type, argument) in &values[count..] {
        (value, ty) = adapter.apply_value(&value, &ty, Some((argument_type, argument)), false);
    }
    let result = adapter.ty(&ty);
    adapter.instruction(format!("ret {result} {value}"));
    adapter.auxiliary(&format!(
        "{result} @\"tz.dyn.slot.{}\"({})",
        function.qualified_name(),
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
                parameters.conventions = Box::default();
                parameters.types.iter_mut().for_each(erase);
                erase(result);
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
        Type::Error
        | Type::Variable(_)
        | Type::Infer(_)
        | Type::Partial(_)
        | Type::Application(..) => {
            unreachable!("erroneous and polymorphic types cannot reach LLVM")
        }
    }
}

/// What a native executable exposes: its entry and its exports. Every other public function is
/// `internal` in the executable, so no code outside the program can reach it (PB03 D1).
fn executable_roots(module: &CheckedModule) -> Vec<usize> {
    module
        .functions
        .iter()
        .enumerate()
        .filter(|(id, function)| function.exported || module.entry == Some(*id))
        .map(|(id, _)| id)
        .collect()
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

/// Reachable functions, and those that directly read runner-only resources.
fn close(module: &CheckedModule, mut pending: Vec<usize>) -> (BTreeSet<usize>, BTreeSet<usize>) {
    let mut reachable = BTreeSet::new();
    let mut restricted_functions = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if reachable.insert(id) {
            let mut restricted = Restricted::default();
            references(
                &module.functions[id].body,
                module,
                &mut pending,
                &mut restricted,
            );
            if restricted.any() {
                restricted_functions.insert(id);
            }
        }
    }
    (reachable, restricted_functions)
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
    // Drop glue calls the user drops without a reference in any body, and `@tz.objc.register_classes`
    // registers every `extern class export` implementation in libraries, tests, benches and executables.
    let objc_imps = module.objc.exported_implementations();
    let implicit: Vec<usize> = module
        .user_drops
        .values()
        .copied()
        .filter(|drop| benches || !module.bench_drops.contains(drop))
        .chain(objc_imps)
        .collect();
    if let Some(roots) = roots {
        let roots: Vec<usize> = roots.iter().chain(&implicit).copied().collect();
        return (roots.clone(), close(module, roots).0);
    }
    let candidates: Vec<usize> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(id, function)| {
            (function.origin.module == ModuleOrigin::User
                && function.origin.test.is_none()
                && function.origin.parent.is_none()
                && function.visibility == crate::syntax::Visibility::Public)
                && !matches!(function.body.kind, TypedExprKind::HostCall(..))
                || function.exported
                || module.entry == Some(*id)
        })
        .map(|(id, _)| id)
        .collect();
    let roots: Vec<usize> = candidates.iter().chain(&implicit).copied().collect();
    let (reachable, restricted_functions) = close(module, roots.clone());
    if restricted_functions.is_empty() {
        return (roots, reachable);
    }
    let reaching = reaching(module, &reachable, &restricted_functions);
    let roots: Vec<usize> = candidates
        .into_iter()
        .filter(|id| {
            !reaching.contains(id) || module.functions[*id].exported || module.entry == Some(*id)
        })
        .chain(implicit)
        .collect();
    (roots.clone(), close(module, roots).0)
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
/// nested in other types' fields and payloads, in deterministic order.
fn named_types(module: &CheckedModule, emitted: &[bool]) -> BTreeSet<Type> {
    fn visit(ty: &Type, pending: &mut Vec<Type>) {
        match ty {
            // The convention variants of a type are one definition (A29).
            Type::Record(..) | Type::Union(..) => pending.push(codegen_identity(ty)),
            // A shared block stores its value, whose named types need definitions (C10).
            Type::Array(ty)
            | Type::List(ty)
            | Type::Vec(ty)
            | Type::Once(ty)
            | Type::FixedArray(ty, _)
            | Type::Shared(ty, _)
            | Type::Reference(ty, _) => visit(ty, pending),
            Type::Tuple(types) => types.iter().for_each(|ty| visit(ty, pending)),
            Type::Function(parameters, result) => {
                parameters.iter().for_each(|ty| visit(ty, pending));
                visit(result, pending);
            }
            _ => {}
        }
    }
    fn walk(expression: &TypedExpr, pending: &mut Vec<Type>) {
        visit(&expression.ty, pending);
        let mut local = |local: &Local| visit(&local.ty, pending);
        match &expression.kind {
            TypedExprKind::Block { bindings, .. } => {
                bindings.iter().for_each(|(binding, _)| local(binding))
            }
            TypedExprKind::ForRange { local: bound, .. } => local(bound),
            TypedExprKind::ForEach {
                owner,
                local: bound,
                ..
            } => {
                local(owner);
                local(bound);
            }
            TypedExprKind::Match {
                local: subject,
                arms,
                ..
            } => {
                local(subject);
                for alternative in arms.iter().flat_map(|arm| &arm.alternatives) {
                    for step in &alternative.steps {
                        if let crate::check::PatternStep::Bind(bound, _) = step {
                            local(bound);
                        }
                    }
                    alternative
                        .bindings
                        .iter()
                        .for_each(|(binding, _)| local(binding));
                }
            }
            TypedExprKind::Lambda {
                parameters,
                captures,
                ..
            } => parameters.iter().chain(captures).for_each(local),
            // An arm's item has a slot, also when its type is only in a borrowed channel (TZ04).
            TypedExprKind::SelectWait(wait) => {
                wait.arms.iter().for_each(|arm| visit(&arm.item, pending))
            }
            _ => {}
        }
        for child in expression.children() {
            walk(child, pending);
        }
    }
    let mut pending = Vec::new();
    for (id, record) in module.records.iter().enumerate() {
        if record.parameters.is_empty() && record.origin == ModuleOrigin::User {
            for ty in module.types().record_fields(id, &[]) {
                visit(&ty, &mut pending);
            }
        }
    }
    for (id, union) in module.unions.iter().enumerate() {
        if union.parameters.is_empty() && union.origin == ModuleOrigin::User {
            for ty in module.types().union_payloads(id, &[]).into_iter().flatten() {
                visit(&ty, &mut pending);
            }
        }
    }
    for (function, _) in module
        .functions
        .iter()
        .zip(emitted)
        .filter(|(_, emitted)| **emitted)
    {
        for ty in function
            .signature
            .parameters
            .iter()
            .chain([&function.signature.result])
            .chain(function.parameters.iter().map(|parameter| &parameter.ty))
        {
            visit(ty, &mut pending);
        }
        walk(&function.body, &mut pending);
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
            nested.iter().for_each(|ty| visit(ty, &mut pending));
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
                        | Builtin::NetWrite
                        | Builtin::NetClose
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

/// Whether a function that the program reaches calls `Parallel.*` (TZ11), whose chunks run on helper
/// tzroutines in a native program that uses the tzroutine runtime.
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

/// M10: whether the program reaches `ObjC.with_autorelease_pool`.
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

/// M23: whether the program makes a weak reference (`ObjC.weak`, `ObjC.copy_weak`) in a user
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

struct FunctionEmitter<'a, 'b> {
    module: &'a CheckedModule,
    function: &'a CheckedFunction,
    function_id: usize,
    native_windows: bool,
    symbol: String,
    specializations: &'b mut Specializations,
    known_closures: BTreeMap<usize, ClosureTarget>,
    borrowed_locals: BTreeSet<usize>,
    single_use: BTreeSet<usize>,
    last_uses: last_use::LastUses,
    moving_bindings: BTreeSet<usize>,
    staying: BTreeSet<usize>,
    buffer_bytes: usize,
    /// The estimated bytes of the literals that `frame_value` has put on the stack so far.
    frame_bytes_used: usize,
    /// Above zero while the frames being made may share a candidate list with others, or outlive
    /// an assignment; they get no lifetime markers (see `slots_bytes`).
    unmarked_frames: usize,
    heap_initializer: bool,
    ranges: crate::ranges::RangeFacts,
    /// Array reads emitted without a bounds check so far.
    proven_reads: usize,
    borrowed_worker: bool,
    builtins: &'b mut Builtins,
    intrinsics: &'b mut BTreeSet<String>,
    lines: Vec<String>,
    allocas: Vec<String>,
    return_exits: return_slot::Exits,
    debug_declarations: Vec<String>,
    debug_scope: Option<usize>,
    debug_switch: bool,
    locals: BTreeMap<usize, String>,
    next_value: usize,
    next_block: usize,
    block: String,
    back_edges: Vec<(String, Vec<String>)>,
    scopes: Vec<Vec<(String, Type)>>,
    loop_targets: Vec<LoopTargets>,
    try_targets: Vec<TryTarget>,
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
    drop_pending: Option<String>,
    clone_pending: Option<String>,
    /// Whether this body counts coverage regions: a counted user function of a covered runner.
    counted: bool,
    /// Whether the integer overflow report covers this body's arithmetic (A23).
    overflow_counted: bool,
    /// Whether implicit copies count for the debug inventory check: only in bodies that `emit` writes.
    #[cfg(debug_assertions)]
    note_copies: bool,
}

struct BorrowedCall {
    target: ClosureTarget,
    symbol: String,
    captures: Vec<String>,
    cleanup: Vec<(Type, String, Vec<Frame>)>,
}

impl<'a, 'b> FunctionEmitter<'a, 'b> {
    fn new(
        module: &'a CheckedModule,
        function: &'a CheckedFunction,
        function_id: usize,
        builtins: &'b mut Builtins,
        intrinsics: &'b mut BTreeSet<String>,
        globals: &'b mut Globals,
        specializations: &'b mut Specializations,
    ) -> Self {
        let counted = globals.coverage.is_some() && crate::coverage::counted(function);
        let overflow_counted = globals
            .overflow
            .as_ref()
            .is_some_and(|report| report.covers(function));
        let native_windows = !globals.wasm && crate::target::current_platform().windows();
        Self {
            module,
            function,
            function_id,
            native_windows,
            symbol: format!("@tz.fn.{}", function.qualified_name()),
            specializations,
            known_closures: BTreeMap::new(),
            // An owned function's environment outlives each call (B07).
            borrowed_locals: if function.owned_captures {
                function.parameters[..function.capture_count]
                    .iter()
                    .map(|parameter| parameter.id)
                    .collect()
            } else {
                BTreeSet::new()
            },
            single_use: BTreeSet::new(),
            last_uses: last_use::LastUses::default(),
            moving_bindings: BTreeSet::new(),
            staying: BTreeSet::new(),
            buffer_bytes: 0,
            frame_bytes_used: 0,
            unmarked_frames: 0,
            heap_initializer: false,
            ranges: crate::ranges::RangeFacts::default(),
            proven_reads: 0,
            borrowed_worker: false,
            builtins,
            intrinsics,
            globals,
            current_span: function.body.span,
            debug_span: None,
            trap_kind: None,
            drop_pending: None,
            clone_pending: None,
            lines: Vec::new(),
            allocas: Vec::new(),
            return_exits: return_slot::Exits::default(),
            debug_declarations: Vec::new(),
            debug_scope: None,
            debug_switch: false,
            locals: BTreeMap::new(),
            next_value: 0,
            next_block: 0,
            block: "entry".into(),
            back_edges: Vec::new(),
            scopes: vec![Vec::new()],
            loop_targets: Vec::new(),
            try_targets: Vec::new(),
            caught: Vec::new(),
            temporaries: Vec::new(),
            frame_slots: BTreeMap::new(),
            frame_locals: BTreeMap::new(),
            counted,
            overflow_counted,
            #[cfg(debug_assertions)]
            note_copies: false,
        }
    }

    fn specialized(mut self, id: usize, key: &Specialization) -> Self {
        self.symbol = format!("@tz.specialized.{id}");
        self.borrowed_worker = key.borrowed != 0;
        // The caller retains these immutable payloads; owning temporaries still use normal drops.
        for parameter in &self.function.parameters[..key.borrowed] {
            self.borrowed_locals.insert(parameter.id);
        }
        for (index, target) in &key.callbacks {
            let local = self.function.parameters[*index].id;
            self.borrowed_locals.insert(local);
            self.known_closures.insert(local, *target);
        }
        self
    }

    fn auxiliary(self, signature: &str) -> String {
        self.auxiliary_with(signature, "nounwind")
    }

    fn auxiliary_with(self, signature: &str, attributes: &str) -> String {
        let mut output = format!("define internal {signature} {attributes} {{\nentry:\n");
        for line in self.allocas {
            let _ = writeln!(output, "  {line}");
        }
        for line in self.lines {
            let _ = writeln!(output, "{line}");
        }
        output.push_str("}\n\n");
        output
    }

    fn emit(mut self) -> String {
        // Workers clone their borrowed parameters, which `copies::sites` does not list.
        #[cfg(debug_assertions)]
        {
            self.note_copies = !self.symbol.starts_with("@tz.specialized.");
        }
        self.debug_scope =
            self.globals
                .debug_subprogram(self.module, self.function, &self.symbol, false);
        self.single_use = call_specialization::single_use_locals(&self.function.body);
        self.last_uses = last_use::LastUses::analyze(self.function, self.module);
        self.staying = if self.native_windows {
            BTreeSet::new()
        } else {
            escape::staying_locals(&self.function.body)
        };
        // The overflow report asks the intervals too, of the bodies that it covers (A23).
        self.ranges = crate::ranges::analyze(
            self.module,
            self.function,
            self.globals.range_flags != RangeFlags::Off || self.overflow_counted,
        );
        self.block = "loop".into();
        if let TypedExprKind::DynDispatch { slot, slots } = self.function.body.kind {
            // A14: the parameters pass on to the slot, which owns them; nothing drops here.
            self.dyn_dispatch(slot, slots);
        } else {
            for (index, parameter) in self.function.parameters.iter().enumerate() {
                self.bind_local(parameter, &format!("%p{index}"));
            }
            self.cover(crate::coverage::RegionKind::Body, self.function.body.span);
            self.emit_body();
        }
        let facts = facts::apply(
            self.module,
            self.function,
            &self.allocas,
            &mut self.lines,
            self.back_edges.is_empty(),
            self.globals,
            self.intrinsics,
        );
        self.apply_return_slot();
        let parameters = self
            .function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, parameter)| {
                format!(
                    "{}{} %arg{index}",
                    self.ty(&parameter.ty),
                    facts.parameters[index]
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let debug = self
            .debug_scope
            .map_or_else(String::new, |scope| format!(" !dbg !{scope}"));
        // `cpu::multiversion` replaces the marked function with versions and a stub (F08 Phase 3).
        let cpu = if self.globals.multiversion && self.function.origin.cpu != 0 {
            format!(
                " {}\"{}:{}\"",
                cpu::MARK,
                self.function.origin.cpu,
                self.function_id
            )
        } else {
            String::new()
        };
        // Unicode table reads inline into every caller, so that LLVM resolves the table switch where
        // the table number is constant and keeps only the tables that a program reads (D09).
        // The worker of a lambda is called by its adapter, which inlines into the call of a known
        // closure (`inline_closures`); the adapter that stays for the descriptor would otherwise keep
        // the worker from being the last call of a local function. A debugger still steps into the
        // worker of an unoptimized build.
        let inline = if self.function.module == "$builtin"
            && self.function.name.starts_with("Unicode.__table_")
            || self.function.module == "$lambda"
                && self.symbol.starts_with("@tz.fn.")
                && inline_closures(self.globals)
                && !self.globals.debug_unoptimized()
        {
            " alwaysinline"
        } else {
            ""
        };
        let mut output = format!(
            "define internal {}{} {}({parameters}) nounwind{}{inline}{cpu}{debug} {{\nentry:\n",
            facts.result,
            self.ty(&self.function.signature.result),
            self.symbol,
            facts.memory,
        );
        for alloca in self.allocas {
            let _ = writeln!(output, "  {alloca}");
        }
        for declaration in self.debug_declarations {
            let _ = writeln!(output, "  {declaration}");
        }
        output.push_str("  br label %loop\nloop:\n");
        for (index, parameter) in self.function.parameters.iter().enumerate() {
            let mut incoming = format!("[ %arg{index}, %entry ]");
            for (block, values) in &self.back_edges {
                let _ = write!(incoming, ", [ {}, %{block} ]", values[index]);
            }
            let _ = writeln!(
                output,
                "  %p{index} = phi {} {incoming}",
                llvm_type(&parameter.ty, self.module)
            );
        }
        for line in self.lines {
            output.push_str(&line);
            output.push('\n');
        }
        output.push_str("}\n\n");
        output
    }

    /// The body of an ordinary function, whose parameters are bound. A native build with CPU
    /// dispatch replaces the body of a std kernel function with a call to its kernel (F08).
    fn emit_body(&mut self) {
        if let Some(symbol) = self
            .globals
            .cpu_dispatch
            .then(|| cpu_kernel(self.function))
            .flatten()
        {
            let result = self.ty(&self.function.signature.result);
            let data = self.value("extractvalue %tz.array %p0, 0");
            let length = self.value("extractvalue %tz.array %p0, 1");
            let value = self.value(format!("call {result} @{symbol}(ptr {data}, i64 {length})"));
            self.instruction(format!("ret {result} {value}"));
        } else if !self.compact_body() {
            self.tail(&self.function.body);
        }
    }

    /// The body of a method of a generated `dyn` instance (A14 D4): reads slot `slot` of the
    /// receiver's vtable and calls it with the receiver's data and the other parameters. The
    /// slot's adapter converts the data to the method's receiver, so the call has the same
    /// type for every stored type, as WASM's indirect calls require.
    fn dyn_dispatch(&mut self, slot: u32, slots: u32) {
        let pair = match &self.function.signature.parameters[0] {
            Type::Reference(..) => self.value("load %tz.dyn, ptr %p0"),
            _ => "%p0".to_owned(),
        };
        let data = self.value(format!("extractvalue %tz.dyn {pair}, 0"));
        let vtable = self.value(format!("extractvalue %tz.dyn {pair}, 1"));
        let pointer = self.value(format!(
            "getelementptr inbounds {}, ptr {vtable}, i32 0, i32 {DYN_SLOTS}, i64 {slot}",
            dyn_vtable_prefix(slots as usize)
        ));
        let method = self.value(format!("load ptr, ptr {pointer}"));
        let mut arguments = vec![format!("ptr {data}")];
        for (index, ty) in self
            .function
            .signature
            .parameters
            .iter()
            .enumerate()
            .skip(1)
        {
            arguments.push(format!("{} %p{index}", self.ty(ty)));
        }
        let result = self.ty(&self.function.signature.result);
        let value = self.value(format!("call {result} {method}({})", arguments.join(", ")));
        self.instruction(format!("ret {result} {value}"));
    }

    fn ty(&self, ty: &Type) -> String {
        llvm_type(ty, self.module)
    }

    fn fresh(&mut self) -> String {
        let value = format!("%v{}", self.next_value);
        self.next_value += 1;
        value
    }

    fn instruction(&mut self, text: impl Into<String>) {
        let mut text = text.into();
        if text.trim_start().starts_with("switch ") && text.trim_end().ends_with('[') {
            self.debug_switch = true;
        } else if text.trim() == "]" {
            self.debug_switch = false;
        }
        if let Some(scope) = self.debug_scope
            && !self.debug_switch
            && let Some(location) = self
                .globals
                .debug_location(scope, self.debug_span.unwrap_or(self.current_span))
        {
            let _ = write!(text, ", !dbg !{location}");
        }
        if text.contains("call ") {
            if let Some(marks) = &mut self.globals.traps {
                let id = self.globals.next_metadata;
                self.globals.next_metadata += 1;
                marks
                    .instructions
                    .insert(id, (self.current_span, self.trap_kind));
                self.globals.definitions.push(format!("!{id} = !{{i32 0}}"));
                let _ = write!(text, ", !tz.site !{id}");
            }
        }
        self.lines.push(format!("  {text}"));
    }

    fn value(&mut self, instruction: impl Into<String>) -> String {
        let value = self.fresh();
        self.instruction(format!("{value} = {}", instruction.into()));
        value
    }

    fn label(&mut self) -> String {
        let block = format!("b{}", self.next_block);
        self.next_block += 1;
        block
    }

    fn begin(&mut self, block: &str) {
        self.lines.push(format!("{block}:"));
        self.block = block.to_owned();
    }

    /// Counts one entry into the coverage region of `kind` at `span`, if the plan has it.
    fn cover(&mut self, kind: crate::coverage::RegionKind, span: Span) {
        if self.counted {
            self.count_region(kind, span);
        }
    }

    /// Counts one entry into the body of user function `id` where this body replaced a call of it
    /// by the call's effect (an identity call, an inline `x + y` helper), whether or not this
    /// body is counted: the callee ran, as far as the program can tell.
    fn cover_call(&mut self, id: usize) {
        let function = &self.module.functions[id];
        if self.globals.coverage.is_some() && crate::coverage::counted(function) {
            self.count_region(crate::coverage::RegionKind::Body, function.body.span);
        }
    }

    fn count_region(&mut self, kind: crate::coverage::RegionKind, span: Span) {
        let Some(plan) = &self.globals.coverage else {
            return;
        };
        let Some(region) = plan.region(kind, span) else {
            return;
        };
        let count = plan.len();
        self.value(format!(
            "atomicrmw add ptr getelementptr inbounds ([{count} x i64], ptr @tsuzuri_coverage_counters, i64 0, i64 {region}), i64 1 monotonic"
        ));
    }

    /// `call_specialization::transparent`, counting each identity function that it looks through
    /// because the generated code uses the argument instead of calling the function.
    fn skip_identity_calls<'e>(&mut self, expression: &'e TypedExpr) -> &'e TypedExpr {
        if self.globals.coverage.is_none() {
            return call_specialization::transparent(expression, self.module);
        }
        let mut skipped = Vec::new();
        let expression =
            call_specialization::transparent_calls(expression, self.module, |id| skipped.push(id));
        for id in skipped {
            self.cover_call(id);
        }
        expression
    }

    fn jump(&mut self, block: &str) {
        self.instruction(format!("br label %{block}"));
    }

    fn branch(&mut self, condition: &str, yes: &str, no: &str) {
        self.instruction(format!("br i1 {condition}, label %{yes}, label %{no}"));
    }

    fn hint_loop(&mut self, body: &TypedExpr, reads: usize) {
        fn uses(expression: &TypedExpr, id: usize) -> bool {
            matches!(expression.kind, TypedExprKind::Local(local) if local == id)
                || expression
                    .children()
                    .into_iter()
                    .any(|child| uses(child, id))
        }
        fn reduction(expression: &TypedExpr, module: &CheckedModule) -> bool {
            if let TypedExprKind::Assign(place, value) = &expression.kind {
                if let (TypedExprKind::Local(id), Some((operator, left, right, _))) = (
                    &place.kind,
                    call_specialization::binary_operation(value, module),
                ) {
                    if matches!(
                        operator,
                        BinaryOp::Add
                            | BinaryOp::Multiply
                            | BinaryOp::BitAnd
                            | BinaryOp::BitOr
                            | BinaryOp::BitXor
                    ) && value.ty.is_integer()
                        && ((matches!(left.kind, TypedExprKind::Local(local) if local == *id)
                            && !uses(right, *id))
                            || (matches!(right.kind, TypedExprKind::Local(local) if local == *id)
                                && !uses(left, *id)))
                    {
                        return true;
                    }
                }
            }
            expression
                .children()
                .into_iter()
                .any(|child| reduction(child, module))
        }
        fn assignments(expression: &TypedExpr) -> usize {
            usize::from(matches!(expression.kind, TypedExprKind::Assign(..)))
                + expression
                    .children()
                    .into_iter()
                    .map(assignments)
                    .sum::<usize>()
        }
        fn small(expression: &TypedExpr, remaining: &mut usize) -> bool {
            if *remaining == 0 {
                return false;
            }
            *remaining -= 1;
            expression
                .children()
                .into_iter()
                .all(|child| small(child, remaining))
        }
        // A loop that waits on a `Channel` (TZ03) or a `DataChannel` runs until a receive or a send says
        // so: it has no trip count to unroll by.
        fn waits(expression: &TypedExpr, module: &CheckedModule) -> bool {
            let channel = match &expression.kind {
                TypedExprKind::SelectWait(_) => true,
                TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                    instance.builtin.is_channel()
                }
                // Every use of a builtin calls its `$builtin` wrapper.
                TypedExprKind::Function(FunctionRef::User(id)) => {
                    let function = &module.functions[*id];
                    function.module == "$builtin"
                        && ["Channel.", "DataChannel.", "SendOnly.", "ReceiveOnly."]
                            .iter()
                            .any(|module| function.name.starts_with(module))
                }
                _ => false,
            };
            channel
                || expression
                    .children()
                    .into_iter()
                    .any(|child| waits(child, module))
        }
        // Without a bounds check, the hint makes LLVM unroll before it vectorizes; let the vectorizer go first.
        if self.proven_reads != reads
            || !small(body, &mut 64)
            || assignments(body) != 1
            || !reduction(body, self.module)
            || waits(body, self.module)
        {
            return;
        }
        let id = self.globals.next_metadata;
        self.globals.next_metadata += 2;
        self.globals.definitions.push(format!(
            "!{id} = distinct !{{!{id}, !{}}}\n!{} = !{{!\"llvm.loop.unroll.enable\"}}",
            id + 1,
            id + 1
        ));
        let branch = self.lines.last_mut().expect("loop back edge");
        debug_assert!(branch.trim_start().starts_with("br "));
        let _ = write!(branch, ", !llvm.loop !{id}");
    }

    fn guard(&mut self, valid: &str, kind: TrapKind) {
        let success = self.label();
        let failure = self.label();
        self.branch(valid, &success, &failure);
        self.begin(&failure);
        self.emit_trap(kind);
        self.instruction("unreachable");
        self.begin(&success);
    }

    fn emit_trap(&mut self, kind: TrapKind) {
        let previous = self.trap_kind.replace(kind);
        self.instruction("call void @llvm.trap()");
        self.trap_kind = previous;
    }

    fn slot(&mut self, ty: &Type) -> String {
        let slot = self.fresh();
        self.allocas
            .push(format!("{slot} = alloca {}, align 16", self.ty(ty)));
        slot
    }

    fn bind_local(&mut self, local: &Local, value: &str) {
        self.forget_temporary(value);
        let slot = self.slot(&local.ty);
        if let Some(scope) = self.debug_scope
            && local.provenance == crate::syntax::Provenance::User
            && local.name != "_"
        {
            let parameter = self
                .function
                .parameters
                .iter()
                .position(|parameter| parameter.id == local.id)
                .map(|index| index + 1);
            if let Some((variable, location)) =
                self.globals
                    .debug_variable(self.module, scope, local, parameter)
            {
                self.intrinsics
                    .insert("declare void @llvm.dbg.declare(metadata, metadata, metadata)".into());
                self.debug_declarations.push(format!("call void @llvm.dbg.declare(metadata ptr {slot}, metadata !{variable}, metadata !DIExpression()), !dbg !{location}"));
            }
        }
        let store = format!("store {} {value}, ptr {slot}", self.ty(&local.ty));
        if self.debug_scope.is_some()
            && self
                .function
                .parameters
                .iter()
                .any(|parameter| parameter.id == local.id)
        {
            // As in Clang, the parameters' stores have no location: they belong to the prologue,
            // so a breakpoint on the function stops where the parameters have their values (G16 D7).
            self.lines.push(format!("  {store}"));
        } else if local.span == Span::default() {
            self.instruction(store);
        } else {
            // A binding's store is located at its declaration, so stepping does not go back to
            // the start of the enclosing block (G16 D7).
            let previous = std::mem::replace(&mut self.current_span, local.span);
            self.instruction(store);
            self.current_span = previous;
        }
        self.locals.insert(local.id, slot.clone());
        if local.ty.needs_drop(&self.module.types()) && !self.borrowed_locals.contains(&local.id) {
            self.scopes
                .last_mut()
                .unwrap()
                .push((slot, local.ty.clone()));
        }
    }

    fn bind(&mut self, bindings: &[(Local, TypedExpr)]) {
        for (local, expression) in bindings {
            let target = (!local.mutable)
                .then(|| call_specialization::target(expression, &self.known_closures, self.module))
                .flatten();
            let previous = std::mem::replace(
                &mut self.heap_initializer,
                !self.staying.contains(&local.id),
            );
            // An assignment ends the lifetime of the frame before the binding is done with it.
            self.unmarked_frames += usize::from(local.mutable);
            let (value, frames) = self.frame_value(expression);
            self.unmarked_frames -= usize::from(local.mutable);
            self.heap_initializer = previous;
            self.bind_local(local, &value);
            self.ranges.bind(self.module, local, expression);
            self.bind_frames(local, frames);
            if let Some(target) = target {
                self.known_closures.insert(local.id, target);
            }
        }
    }

    /// Whether a call of `callee` with `arguments` jumps back to the start of this function. A
    /// parameter that carries a borrow rules that out, because the borrow may point into the frame
    /// that the jump reuses; a `let rec` function (B09) passes on the borrowed captures that it was
    /// given, which point outside of it.
    fn is_self(&self, callee: &TypedExpr, arguments: &[TypedExpr]) -> bool {
        matches!(callee.kind, TypedExprKind::Function(FunctionRef::User(id)) if id == self.function_id)
            && !self.borrowed_worker
            && self
                .function
                .signature
                .parameters
                .iter()
                .enumerate()
                .all(|(index, ty)| {
                    !ty.carries_loans(&self.module.types())
                        || (index < self.function.capture_count
                            && matches!(arguments.get(index), Some(argument)
                                if matches!(argument.kind, TypedExprKind::Local(id)
                                    if id == self.function.parameters[index].id)))
                })
    }

    /// The callee of a call at the end of this function that the language guarantees to be a tail
    /// call (PM09 D1), or `None`. It is a full call of a function of the same direct-call group
    /// (the cycle of a mutual recursion), by name; neither function has captures or is a tzroutine body or
    /// takes a value that may hold a borrow, since the callee must not reach this frame; both take the
    /// same parameters; and the result is, by its language type, a flag, a character, `unit` or a
    /// number of at most 64 bits (`escape::guaranteed_result`), which stays in a register on every
    /// target. Every call that this does not cover is an ordinary call that returns here, and a call
    /// that it covers is always a `musttail` call, never an ordinary one.
    fn guaranteed_tail(&self, callee: &TypedExpr, count: usize) -> Option<usize> {
        let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind else {
            return None;
        };
        // A call of the function itself is a jump to its loop, or an ordinary call if it holds a borrow.
        if !self.globals.tail_calls
            || self.borrowed_worker
            || id == self.function_id
            || self.symbol.starts_with("@tz.specialized.")
        {
            return None;
        }
        let target = &self.module.functions[id];
        let types = self.module.types();
        let (own, other) = (&self.function.signature, &target.signature);
        let result = self.ty(&own.result);
        let same_parameters = own.parameters.len() == other.parameters.len()
            && own
                .parameters
                .iter()
                .zip(&other.parameters)
                .all(|(own, other)| self.ty(own) == self.ty(other));
        // `@cpu` functions become stubs that call a version, which no `musttail` can reach through.
        let dispatched =
            self.globals.multiversion && (self.function.origin.cpu != 0 || target.origin.cpu != 0);
        let ok = self.globals.tail_groups[id] == self.globals.tail_groups[self.function_id]
            && count == target.parameters.len()
            && same_parameters
            && self.function.capture_count == 0
            && target.capture_count == 0
            && !self.function.is_once
            && !target.is_once
            && !dispatched
            && !own
                .parameters
                .iter()
                .chain(&other.parameters)
                .any(|ty| ty.carries_loans(&types))
            && !other.result.carries_loans(&types)
            && result == self.ty(&other.result)
            && escape::guaranteed_result(&own.result)
            && escape::guaranteed_result(&other.result);
        if ok {
            debug_assert!(
                matches!(
                    result.as_str(),
                    "i1" | "i8" | "i16" | "i32" | "i64" | "float" | "double"
                ),
                "a guaranteed result is a scalar: {result}"
            );
        }
        ok.then_some(id)
    }

    /// Calls function `id`, which `guaranteed_tail` accepted, as the last thing that this function
    /// does: the arguments are evaluated from left to right, what the function still owns is dropped,
    /// and the `musttail` call and the `ret` follow without a line between them, so that the callee
    /// takes the place of this frame. The drops come before the call, as they do before the jump of a
    /// tail call to the function itself.
    fn guaranteed_call(&mut self, id: usize, arguments: &[TypedExpr]) {
        let values: Vec<_> = arguments
            .iter()
            .map(|argument| self.expression(argument))
            .collect();
        self.drop_all();
        let target = &self.module.functions[id];
        let result = self.ty(&target.signature.result);
        let passed: Vec<_> = values
            .iter()
            .zip(&target.signature.parameters)
            .map(|(value, ty)| format!("{} {value}", self.ty(ty)))
            .collect();
        let call = self.value(format!(
            "musttail call {result} @tz.fn.{}({})",
            target.qualified_name(),
            passed.join(", ")
        ));
        self.instruction(format!("ret {result} {call}"));
    }

    fn tail_arguments(&mut self, arguments: &[TypedExpr]) -> Vec<String> {
        if self.globals.wasm {
            return arguments
                .iter()
                .map(|argument| self.expression(argument))
                .collect();
        }
        enum Argument {
            Value(String),
            Arithmetic(String),
        }
        let mut pending = Vec::with_capacity(arguments.len());
        // A23: under the overflow report a helper of the program (`def plus a b = a + b`) stays a
        // call, so its arithmetic is reported by the helper's own body and policy; the compiler's
        // `Add.add` is the operator itself, as in `binary`.
        let reporting = self.globals.overflow.is_some();
        for argument in arguments {
            let operation = call_specialization::binary_operation(argument, self.module).filter(
                |(operator, _, _, helper)| {
                    argument.ty.is_integer()
                        && matches!(operator, BinaryOp::Add | BinaryOp::Subtract)
                        && !(reporting
                            && helper.is_some_and(|helper| {
                                self.module.functions[helper].module != "$intrinsic"
                            }))
                },
            );
            if let Some((operator, left, right, helper)) = operation {
                // Snapshot operands now; only the nontrapping wrapping operation moves to the latch.
                let lhs = self.expression(left);
                let rhs = self.expression(right);
                if let Some(helper) = helper {
                    self.cover_call(helper);
                }
                let opcode = if operator == BinaryOp::Add {
                    "add"
                } else {
                    "sub"
                };
                // The report's site is the argument, not the whole call (pitfall 2).
                let proven = self.ranges_proven(operator, left, right);
                let operation = if operator == BinaryOp::Add {
                    overflow::Operation::Add
                } else {
                    overflow::Operation::Subtract
                };
                let symbol = if operator == BinaryOp::Add { "+" } else { "-" };
                let anchor =
                    self.overflow_anchor(argument.span, left.span.end, right.span.start, symbol);
                if !proven {
                    self.overflow_check(operation, &argument.ty, argument.span, anchor, &lhs, &rhs);
                }
                let words = self.arithmetic_flags(operator, left, right, &lhs, &rhs);
                pending.push(Argument::Arithmetic(format!(
                    "{opcode} {words}{} {lhs}, {rhs}",
                    self.ty(&argument.ty)
                )));
            } else {
                pending.push(Argument::Value(self.expression(argument)));
            }
        }
        pending
            .into_iter()
            .map(|argument| match argument {
                Argument::Value(value) => value,
                Argument::Arithmetic(instruction) => self.value(instruction),
            })
            .collect()
    }

    fn tail(&mut self, expression: &TypedExpr) {
        let previous = std::mem::replace(&mut self.current_span, expression.span);
        self.emit_tail(expression);
        self.current_span = previous;
    }

    fn emit_tail(&mut self, expression: &TypedExpr) {
        match &expression.kind {
            TypedExprKind::Match { local, value, arms } => {
                self.match_expression(local, value, arms, &expression.ty, true, None);
            }
            TypedExprKind::Block { bindings, result } => {
                self.scopes.push(Vec::new());
                self.bind(bindings);
                self.tail(result);
                self.scopes.pop();
            }
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let test = self.expression(condition);
                let yes = self.label();
                let no = self.label();
                self.branch(&test, &yes, &no);
                self.begin(&yes);
                self.cover(crate::coverage::RegionKind::Then, then_branch.span);
                let facts = self.ranges.enter_condition(self.module, condition);
                self.tail(then_branch);
                self.ranges.leave_condition(facts);
                self.begin(&no);
                self.cover(crate::coverage::RegionKind::Else, else_branch.span);
                self.tail(else_branch);
            }
            TypedExprKind::Call(callee, arguments)
                if self.is_self(callee, arguments)
                    && arguments.len() == self.function.parameters.len() =>
            {
                let values = self.tail_arguments(arguments);
                self.drop_all();
                self.back_edges.push((self.block.clone(), values));
                self.jump("loop");
                self.hint_loop(&self.function.body, 0);
            }
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee)
                if self.is_self(callee, std::slice::from_ref(argument.as_ref()))
                    && self.function.parameters.len() == 1 =>
            {
                let values = self.tail_arguments(std::slice::from_ref(argument.as_ref()));
                self.drop_all();
                self.back_edges.push((self.block.clone(), values));
                self.jump("loop");
                self.hint_loop(&self.function.body, 0);
            }
            TypedExprKind::Call(callee, arguments)
                if self.guaranteed_tail(callee, arguments.len()).is_some() =>
            {
                let id = self.guaranteed_tail(callee, arguments.len()).unwrap();
                self.guaranteed_call(id, arguments);
            }
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee)
                if self.guaranteed_tail(callee, 1).is_some() =>
            {
                let id = self.guaranteed_tail(callee, 1).unwrap();
                self.guaranteed_call(id, std::slice::from_ref(argument.as_ref()));
            }
            _ => {
                let value = self.expression(expression);
                self.drop_all();
                self.instruction(format!("ret {} {value}", self.ty(&expression.ty)));
                self.note_union_return(expression);
            }
        }
    }

    fn expression(&mut self, expression: &TypedExpr) -> String {
        self.expression_mode(expression, true)
    }

    /// Reads a place. A taken value is cloned (Copy) or moved; a moved value leaves this frame's
    /// storage unless `relocate` is false and the caller destroys it immediately.
    fn read_place(&mut self, expression: &TypedExpr, take: bool, relocate: bool) -> String {
        let slot = self.place(expression);
        let value = self.value(format!("load {}, ptr {slot}", self.ty(&expression.ty)));
        if take && expression.ty.needs_drop(&self.module.types()) {
            if self.clones_on_take(expression) {
                #[cfg(debug_assertions)]
                self.note_copy(expression);
                return self.clone_value(&expression.ty, &value);
            }
            self.instruction(format!(
                "store {} zeroinitializer, ptr {slot}",
                self.ty(&expression.ty)
            ));
            if relocate {
                let frames = self.frame_of_place(expression);
                return self.relocate(&expression.ty, &value, &frames);
            }
        }
        value
    }

    /// Taking a Copy place copies it, except at the only use of an owned local.
    fn clones_on_take(&self, expression: &TypedExpr) -> bool {
        let types = self.module.types();
        if matches!(expression.kind, TypedExprKind::Local(id) if self.moving_bindings.contains(&id))
        {
            return false;
        }
        let last_use = call_specialization::field_root(expression).is_some_and(|(id, root)| {
            (self.single_use.contains(&id) || self.last_uses.moves_read(expression))
                && !self.borrowed_locals.contains(&id)
                && (matches!(expression.kind, TypedExprKind::Local(_)) || root.is_copy(&types))
        });
        expression.ty.is_copy(&types) && !last_use
    }

    #[cfg(debug_assertions)]
    fn note_copy(&mut self, expression: &TypedExpr) {
        if self.note_copies {
            let span = expression.span;
            self.globals.emitted_copies.insert((
                self.function_id,
                span.source,
                span.start,
                span.end,
            ));
        }
    }

    fn record_update(
        &mut self,
        expression: &TypedExpr,
        base: &TypedExpr,
        fields: &[(usize, TypedExpr)],
    ) -> String {
        let mut record = self.expression(base);
        let values: Vec<_> = fields
            .iter()
            .map(|(index, field)| (*index, field, self.expression(field)))
            .collect();
        for (index, field, value) in values {
            let slot = self.field_slot(&expression.ty, index);
            if field.ty.needs_drop(&self.module.types()) {
                let previous = self.value(format!(
                    "extractvalue {} {record}, {slot}",
                    self.ty(&expression.ty),
                ));
                self.drop_value(&field.ty, &previous);
            }
            record = self.value(format!(
                "insertvalue {} {record}, {} {value}, {slot}",
                self.ty(&expression.ty),
                self.ty(&field.ty),
            ));
        }
        record
    }

    fn string_constant(&mut self, text: &StringLiteral) -> String {
        let name = format!("@tz.literal.{}", self.globals.definitions.len());
        let constant = match text {
            StringLiteral::Utf16(units) => {
                let values = units
                    .iter()
                    .map(|unit| format!("i16 {unit}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("[{} x i16] [{values}]", units.len())
            }
            StringLiteral::Utf8(text) => {
                let escaped = text
                    .bytes()
                    .map(|byte| format!("\\{byte:02X}"))
                    .collect::<String>();
                format!("[{} x i8] c\"{escaped}\"", text.len())
            }
        };
        self.globals
            .definitions
            .push(format!("{name} = private unnamed_addr constant {constant}"));
        name
    }

    /// The operand for the static data of a constant, which it defines at its first use (D11
    /// Phase 2). A heap array's operand is its header, `{ ptr data, length }`, a constant that the
    /// code reads in place; any other value's is the address of its global.
    fn static_operand(&mut self, id: usize) -> String {
        let value = &self.module.statics[&id].value;
        if self.globals.statics.insert(id)
            && let Some(definition) = static_definition(id, value, self.module)
        {
            self.globals.definitions.push(definition);
        }
        match (&value.ty, &value.kind) {
            (Type::Array(_), TypedExprKind::Array(elements)) if elements.is_empty() => {
                "zeroinitializer".into()
            }
            (Type::Array(_), TypedExprKind::Array(elements)) => {
                format!("{{ ptr @tz.static.{id}.data, i64 {} }}", elements.len())
            }
            _ => format!("@tz.static.{id}"),
        }
    }

    /// True where a jump can leave an expression before it ends: in a loop (`break`, `continue`)
    /// or a `try` (a raise). What such an expression holds then has to be registered to be dropped.
    fn can_jump_out(&self) -> bool {
        !self.loop_targets.is_empty() || !self.try_targets.is_empty()
    }

    fn remember_temporary(&mut self, ty: &Type, value: &str, frames: &[Frame]) {
        if self.can_jump_out() && ty.needs_drop(&self.module.types()) {
            self.temporaries
                .push((ty.clone(), value.to_owned(), frames.to_vec()));
        }
    }

    fn forget_temporary(&mut self, value: &str) {
        self.temporaries.retain(|(_, held, _)| held != value);
    }

    fn expression_mode(&mut self, expression: &TypedExpr, take: bool) -> String {
        let previous = std::mem::replace(&mut self.current_span, expression.span);
        let base = self.temporaries.len();
        let value = self.emit_expression_mode(expression, take);
        self.temporaries.truncate(base);
        if take {
            self.remember_temporary(&expression.ty, &value, &[]);
        }
        self.current_span = previous;
        value
    }

    fn shared_array_deref(expression: &TypedExpr) -> Option<&TypedExpr> {
        match &expression.kind {
            TypedExprKind::Dereference(reference) if reference.ty.slice_element().is_some() => {
                Some(reference)
            }
            _ => None,
        }
    }

    fn emit_expression_mode(&mut self, expression: &TypedExpr, take: bool) -> String {
        if let Some(reference) = Self::shared_array_deref(expression) {
            let view = self.expression_mode(reference, false);
            return if take {
                #[cfg(debug_assertions)]
                self.note_copy(expression);
                self.clone_value(&expression.ty, &view)
            } else {
                view
            };
        }
        if Self::is_place(expression) {
            return self.read_place(expression, take, true);
        }
        match &expression.kind {
            TypedExprKind::Parallel(operation, arguments) => {
                self.parallel_expression(*operation, arguments, &expression.ty)
            }
            TypedExprKind::Int(value) => value.to_string(),
            TypedExprKind::GenericFunction(..)
            | TypedExprKind::Method(..)
            | TypedExprKind::TypeFunction { .. }
            | TypedExprKind::GenericInteger(..)
            | TypedExprKind::GenericFloat(_)
            | TypedExprKind::Error
            | TypedExprKind::BorrowOperand(_)
            | TypedExprKind::Lambda { .. }
            | TypedExprKind::CaseConstructor { .. } => {
                unreachable!("polymorphism is resolved before LLVM")
            }
            // `emit` writes a dispatch body itself; it is never a subexpression (A14).
            TypedExprKind::DynDispatch { .. } => {
                unreachable!("a dyn dispatch is a whole function body")
            }
            TypedExprKind::Construct {
                case_id, payload, ..
            } => self.construct(&expression.ty, *case_id, payload.as_deref()),
            TypedExprKind::UnionTag(value) => self.union_tag(value),
            TypedExprKind::UnionPayload { value, .. } => {
                let union = self.expression(value);
                let payload = self.payload_value(&value.ty, &union, &expression.ty);
                if value.ty.has_user_drop(&self.module.types()) {
                    // The whole value meets its user drop; ownership allows only Copy payloads here.
                    let payload = if expression.ty.needs_drop(&self.module.types()) {
                        #[cfg(debug_assertions)]
                        self.note_copy(expression);
                        self.clone_value(&expression.ty, &payload)
                    } else {
                        payload
                    };
                    self.drop_value(&value.ty, &union);
                    return payload;
                }
                if self.module.types().recursive(&value.ty) {
                    self.forget_temporary(&union);
                    self.instruction(format!("call void @tz.free(ptr {union})"));
                }
                payload
            }
            TypedExprKind::Float(value) => value.clone(),
            TypedExprKind::Rational(pair) => {
                let Type::Rational(bits) = expression.ty else {
                    unreachable!("a rational literal has a rational type");
                };
                format!("{{ i{bits} {}, i{bits} {} }}", pair.0, pair.1)
            }
            TypedExprKind::HostCall(import, arguments) => {
                self.host_call(import, arguments, &expression.ty)
            }
            TypedExprKind::Bool(value) => if *value { "1" } else { "0" }.into(),
            TypedExprKind::Unit => "0".into(),
            TypedExprKind::Break | TypedExprKind::Continue => {
                self.emit_loop_jump(matches!(expression.kind, TypedExprKind::Break));
                "0".into()
            }
            TypedExprKind::While { condition, body } => {
                self.while_loop(condition, body);
                "0".into()
            }
            TypedExprKind::ForRange {
                local,
                start,
                step,
                finish,
                body,
                descending,
                exclusive,
                start_open,
            } => {
                self.range_loop(
                    local,
                    start,
                    step,
                    finish,
                    body,
                    *descending,
                    *exclusive,
                    *start_open,
                );
                "0".into()
            }
            TypedExprKind::ForEach {
                local,
                source,
                body,
                ..
            } => {
                self.for_each(local, source, body);
                "0".into()
            }
            TypedExprKind::Match { local, value, arms } => {
                self.match_expression(local, value, arms, &expression.ty, false, None)
            }
            TypedExprKind::String(text) => {
                let (name, word) = self.string_literal(text);
                let ty = self.ty(&expression.ty);
                self.value(format!(
                    "call {ty} @{}.new(ptr {name}, i64 {word})",
                    &ty[1..]
                ))
            }
            TypedExprKind::Local(_)
            | TypedExprKind::Dereference(_)
            | TypedExprKind::ReferenceOperand(_)
            | TypedExprKind::ListTail(..) => {
                unreachable!("places handled above")
            }
            TypedExprKind::Static(id) => {
                // Only a borrow names static data, so a heap array's header is lent, never taken;
                // any other plain value is loaded from its global.
                let operand = self.static_operand(*id);
                if matches!(expression.ty, Type::Array(_)) {
                    if take {
                        self.clone_value(&expression.ty, &operand)
                    } else {
                        operand
                    }
                } else {
                    self.value(format!("load {}, ptr {operand}", self.ty(&expression.ty)))
                }
            }
            TypedExprKind::Borrow(value, mutable) => {
                if !mutable && matches!(value.ty, Type::Array(_)) {
                    return self.expression_mode(value, false);
                }
                let slot = self.place(value);
                let frames = self.frame_of_place(value);
                if *mutable && !frames.is_empty() {
                    // The borrower may replace and drop the value, so it must own heap storage.
                    let ty = self.ty(&value.ty);
                    let current = self.value(format!("load {ty}, ptr {slot}"));
                    let moved = self.relocate(&value.ty, &current, &frames);
                    self.instruction(format!("store {ty} {moved}, ptr {slot}"));
                }
                slot
            }
            TypedExprKind::Assign(place, value) => {
                let value = self.expression(value);
                let slot = self.place(place);
                if matches!(
                    place.kind,
                    TypedExprKind::Field(..) | TypedExprKind::Index(..)
                ) {
                    let frames = self.frame_of_store_place(place);
                    if !frames.is_empty() {
                        self.frame_slots.insert(slot.clone(), frames);
                    }
                }
                self.drop_slot(&slot, &place.ty);
                self.instruction(format!("store {} {value}, ptr {slot}", self.ty(&place.ty)));
                "0".into()
            }
            TypedExprKind::Cast(value) => self.cast(value, &expression.ty),
            TypedExprKind::SaturatingIndex(value) => self.saturating_index(value),
            TypedExprKind::FromEnd { .. } => {
                unreachable!("FromEnd is lowered through bound_value")
            }
            TypedExprKind::Function(reference) => match reference {
                FunctionRef::User(id) => self.make_closure(*id, &[]),
                FunctionRef::Builtin(_) => unreachable!("builtin values are lifted before LLVM"),
            },
            TypedExprKind::Closure(id, captures) => {
                let values = self.owned_capture_values(captures, expression.span);
                self.make_closure(*id, &values)
            }
            TypedExprKind::Unary(operator, operand) => {
                let value = self.expression(operand);
                if let Type::Simd(vector) = operand.ty {
                    return self.simd_unary(*operator, vector, &value);
                }
                if let Type::Rational(bits) = operand.ty
                    && *operator == UnaryOp::Negate
                {
                    let na = self.value(format!("extractvalue {{ i{bits}, i{bits} }} {value}, 0"));
                    let neg_na = self.value(format!("sub i{bits} 0, {na}"));
                    return self.value(format!(
                        "insertvalue {{ i{bits}, i{bits} }} {value}, i{bits} {neg_na}, 0"
                    ));
                }
                let ty = self.ty(&operand.ty);
                if *operator == UnaryOp::Negate
                    && matches!(operand.ty, Type::Integer(_, true) | Type::FixedPoint(..))
                {
                    let proven = self.overflow_counted
                        && self.ranges.negation_flags(self.module, operand).nsw;
                    let span = self.current_span;
                    let anchor = self.overflow_anchor(span, span.start, operand.span.start, "-");
                    if !proven {
                        self.overflow_check(
                            overflow::Operation::Negate,
                            &operand.ty,
                            span,
                            anchor,
                            &value,
                            "",
                        );
                    }
                }
                self.value(match operator {
                    UnaryOp::Negate if matches!(operand.ty, Type::Binary(32 | 64)) => {
                        format!("fneg {ty} {value}")
                    }
                    UnaryOp::Negate if operand.ty.is_float() => {
                        let bits = match operand.ty {
                            Type::Binary(bits) | Type::Decimal(bits) => bits,
                            _ => unreachable!(),
                        };
                        format!("xor {ty} {value}, {}", 1u128 << (bits - 1))
                    }
                    UnaryOp::Negate => format!("sub {ty} 0, {value}"),
                    UnaryOp::Not => format!("xor i1 {value}, 1"),
                    UnaryOp::BitNot => format!("xor {ty} {value}, -1"),
                    UnaryOp::Plus => unreachable!("unary plus is checked to its operand"),
                })
            }
            TypedExprKind::Checked(value) => self.checked(value),
            TypedExprKind::Try(handled) => self.try_expression(handled, &expression.ty),
            TypedExprKind::RaisedException => {
                let slot = self.caught.last().expect("handlers read their exception");
                let slot = slot.clone();
                self.value(format!("load i32, ptr {slot}"))
            }
            TypedExprKind::Reraise => {
                let slot = self.caught.last().expect("re-raises are in handlers");
                let slot = slot.clone();
                let code = self.value(format!("load i32, ptr {slot}"));
                self.raise(&code);
                "poison".into()
            }
            TypedExprKind::Binary(BinaryOp::And | BinaryOp::Or, left, right) => {
                let TypedExprKind::Binary(operator, _, _) = expression.kind else {
                    unreachable!()
                };
                self.short_circuit(operator, left, right)
            }
            TypedExprKind::Binary(BinaryOp::Pipe, argument, callee) => {
                if matches!(callee.kind, TypedExprKind::Function(_)) {
                    return self.call(callee, std::slice::from_ref(argument.as_ref()));
                }
                if let TypedExprKind::BorrowOperand(operand) = &argument.kind {
                    // `temp |> f` borrows the temporary until `f` returns.
                    let mut cleanup = Vec::new();
                    let value = self.operand_borrow(argument, operand, &mut cleanup);
                    let borrowed = Self::is_place(callee);
                    let function = self.expression_mode(callee, !borrowed);
                    let result = self
                        .apply_value(
                            &function,
                            &callee.ty,
                            Some((&argument.ty, &value)),
                            borrowed,
                        )
                        .0;
                    self.release_operands(cleanup);
                    return result;
                }
                let value = self.expression(argument);
                if let Some(call) = self.prepare_known_call(callee, 1) {
                    let result = self.emit_borrowed_call(&call, &[value]);
                    self.finish_borrowed_call(&call);
                    return result;
                }
                let borrowed = Self::is_place(callee);
                let function = self.expression_mode(callee, !borrowed);
                self.apply_value(
                    &function,
                    &callee.ty,
                    Some((&argument.ty, &value)),
                    borrowed,
                )
                .0
            }
            TypedExprKind::Binary(operator, left, right) => self.binary(*operator, left, right),
            TypedExprKind::StructuralCompare(operator, arguments) => {
                self.structural_compare(*operator, arguments)
            }
            TypedExprKind::StructuralHash(arguments) => self.structural_hash(arguments),
            TypedExprKind::StructuralDisplay(arguments) => self.structural_display(arguments),
            TypedExprKind::Interpolated(interpolation) => {
                self.interpolation(interpolation, &expression.ty)
            }
            TypedExprKind::Call(callee, arguments) => {
                if self.overflow_counted
                    && let Some(result) = self.fixed_scalar_oei_call(
                        callee,
                        arguments,
                        &expression.ty,
                        expression.span,
                        false,
                    )
                {
                    result
                } else {
                    self.call(callee, arguments)
                }
            }
            TypedExprKind::RoutineGo(task) => self.routine_go(task),
            TypedExprKind::SelectWait(wait) => self.select_wait(wait, &expression.ty),
            TypedExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let test = self.expression(condition);
                let temporary_base = self.temporaries.len();
                let yes = self.label();
                let no = self.label();
                let merge = self.label();
                self.branch(&test, &yes, &no);
                self.begin(&yes);
                self.cover(crate::coverage::RegionKind::Then, then_branch.span);
                let facts = self.ranges.enter_condition(self.module, condition);
                let then_value = self.expression(then_branch);
                self.ranges.leave_condition(facts);
                let then_end = self.block.clone();
                self.jump(&merge);
                self.temporaries.truncate(temporary_base);
                self.begin(&no);
                self.cover(crate::coverage::RegionKind::Else, else_branch.span);
                let else_value = self.expression(else_branch);
                let else_end = self.block.clone();
                self.jump(&merge);
                self.temporaries.truncate(temporary_base);
                self.begin(&merge);
                self.value(format!(
                    "phi {} [ {then_value}, %{then_end} ], [ {else_value}, %{else_end} ]",
                    self.ty(&expression.ty),
                ))
            }
            TypedExprKind::Block { bindings, result } => {
                self.scopes.push(Vec::new());
                self.bind(bindings);
                let value = self.expression(result);
                let scope = self.scopes.pop().unwrap();
                self.drop_scope(&scope);
                value
            }
            TypedExprKind::RecordUpdate { base, fields } => {
                self.record_update(expression, base, fields)
            }
            TypedExprKind::Slice { value, start, end } => {
                if expression.ty.is_view() {
                    self.own_heap_storage(value);
                }
                self.array_slice(value, start.as_deref(), end.as_deref())
            }
            TypedExprKind::Record(fields) => {
                let mut record = "zeroinitializer".into();
                for (index, field) in fields {
                    let value = self.expression(field);
                    let slot = self.field_slot(&expression.ty, *index);
                    record = self.value(format!(
                        "insertvalue {} {record}, {} {value}, {slot}",
                        self.ty(&expression.ty),
                        self.ty(&field.ty)
                    ));
                }
                self.mark_live(&expression.ty, record)
            }
            TypedExprKind::Tuple(elements) => {
                let mut tuple = "zeroinitializer".into();
                for (index, element) in elements.iter().enumerate() {
                    let value = self.expression(element);
                    tuple = self.value(format!(
                        "insertvalue {} {tuple}, {} {value}, {index}",
                        self.ty(&expression.ty),
                        self.ty(&element.ty)
                    ));
                }
                tuple
            }
            TypedExprKind::Array(elements) | TypedExprKind::List(elements)
                if elements.is_empty() =>
            {
                // An empty literal owns no storage; dropping its null buffer is a no-op.
                "zeroinitializer".into()
            }
            TypedExprKind::Array(_) | TypedExprKind::List(_) => self.heap_collection(expression),
            TypedExprKind::NewLiteral(literal) => self.heap_collection(literal),
            TypedExprKind::NewArray(length, initializer) => {
                let length = self.expression(length);
                let direct = self.prepare_known_call(initializer, 1);
                let callee = direct.is_none().then(|| self.expression(initializer));
                let Type::Array(element) = &expression.ty else {
                    unreachable!()
                };
                let (array, data) = self.allocate_array(element, &length);
                self.array_loop(&length, |emitter, index| {
                    let value = if let Some(call) = &direct {
                        emitter.emit_borrowed_call(call, &[index.to_owned()])
                    } else {
                        emitter
                            .apply_value(
                                callee.as_ref().unwrap(),
                                &initializer.ty,
                                Some((&Type::I64, index)),
                                true,
                            )
                            .0
                    };
                    let pointer = emitter.element_pointer(element, &data, index);
                    emitter.instruction(format!(
                        "store {} {value}, ptr {pointer}",
                        emitter.ty(element)
                    ));
                });
                if let Some(call) = &direct {
                    self.finish_borrowed_call(call);
                } else {
                    self.drop_value(&initializer.ty, callee.as_ref().unwrap());
                }
                array
            }
            TypedExprKind::NewList(length, initializer) => {
                let length = self.expression(length);
                let direct = self.prepare_known_call(initializer, 1);
                let callee = direct.is_none().then(|| self.expression(initializer));
                let Type::List(element) = &expression.ty else {
                    unreachable!()
                };
                self.list_guard_length(element, &length);
                let builder = self.list_builder(element, &length);
                self.array_loop(&length, |emitter, index| {
                    let value = if let Some(call) = &direct {
                        emitter.emit_borrowed_call(call, &[index.to_owned()])
                    } else {
                        emitter
                            .apply_value(
                                callee.as_ref().unwrap(),
                                &initializer.ty,
                                Some((&Type::I64, index)),
                                true,
                            )
                            .0
                    };
                    emitter.list_append(element, &builder, index, &value);
                });
                if let Some(call) = &direct {
                    self.finish_borrowed_call(call);
                } else {
                    self.drop_value(&initializer.ty, callee.as_ref().unwrap());
                }
                self.list_finish(element, &builder, &length)
            }
            TypedExprKind::Field(record, index) => {
                let value = self.expression(record);
                let slot = self.field_slot(&record.ty, *index);
                let field = self.value(format!(
                    "extractvalue {} {value}, {slot}",
                    self.ty(&record.ty)
                ));
                if record.ty.has_user_drop(&self.module.types()) {
                    // The whole value meets its user drop; ownership allows only Copy fields here.
                    let field = if expression.ty.needs_drop(&self.module.types()) {
                        #[cfg(debug_assertions)]
                        self.note_copy(expression);
                        self.clone_value(&expression.ty, &field)
                    } else {
                        field
                    };
                    self.drop_value(&record.ty, &value);
                    return field;
                }
                if record.ty.needs_drop(&self.module.types()) {
                    let remainder = self.value(format!(
                        "insertvalue {} {value}, {} zeroinitializer, {slot}",
                        self.ty(&record.ty),
                        self.ty(&expression.ty)
                    ));
                    self.drop_value(&record.ty, &remainder);
                }
                field
            }
            TypedExprKind::Index(string, index) if string.ty.is_string() => {
                let (value, frames) = self.read_operand(string);
                let (element, data, word, length, index) =
                    if matches!(index.kind, TypedExprKind::FromEnd { .. }) {
                        let ty = self.ty(&string.ty);
                        let element = self.ty(&expression.ty);
                        let data = self.value(format!("extractvalue {ty} {value}, 0"));
                        let word = self.value(format!("extractvalue {ty} {value}, 1"));
                        let length = self.string_count(&string.ty, &word);
                        let index = self.bound_value(index, &length);
                        (element, data, word, length, index)
                    } else {
                        let index = self.expression(index);
                        let ty = self.ty(&string.ty);
                        let element = self.ty(&expression.ty);
                        let data = self.value(format!("extractvalue {ty} {value}, 0"));
                        let word = self.value(format!("extractvalue {ty} {value}, 1"));
                        let length = self.string_count(&string.ty, &word);
                        (element, data, word, length, index)
                    };
                let valid = self.value(format!("icmp ult i64 {index}, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let unit = if self.marks_length(&string.ty) {
                    self.string_unit(&data, &word, &index)
                } else {
                    let pointer = self.value(format!(
                        "getelementptr inbounds {element}, ptr {data}, i64 {index}"
                    ));
                    self.value(format!("load {element}, ptr {pointer}"))
                };
                self.release_operand(string, &value, &frames);
                unit
            }
            TypedExprKind::Index(array, index) if matches!(array.ty, Type::FixedArray(..)) => {
                // A16: the element is read in place, without loading the whole array.
                let (base, operand) = self.fixed_base(array);
                let position = if matches!(index.kind, TypedExprKind::FromEnd { .. }) {
                    let length = fixed_length(&array.ty).to_string();
                    self.bound_value(index, &length)
                } else {
                    self.expression(index)
                };
                let Type::FixedArray(element, _) = &array.ty else {
                    unreachable!()
                };
                let pointer = self.fixed_element_pointer(&array.ty, &base, index, &position);
                let extracted = self.value(format!("load {}, ptr {pointer}", self.ty(element)));
                #[cfg(debug_assertions)]
                if element.is_copy(&self.module.types()) && element.needs_drop(&self.module.types())
                {
                    self.note_copy(expression);
                }
                let result = self.clone_value(element, &extracted);
                if let Some((value, frames)) = operand {
                    self.release_operand(array, &value, &frames);
                }
                result
            }
            TypedExprKind::Index(array, index) => {
                let proven = self.ranges.index_in_bounds(array, index);
                let (value, frames) = self.read_operand(array);
                let index = if matches!(index.kind, TypedExprKind::FromEnd { .. }) {
                    let length =
                        self.value(format!("extractvalue {} {value}, 1", self.ty(&array.ty)));
                    self.bound_value(index, &length)
                } else {
                    self.expression(index)
                };
                let (Type::Array(element) | Type::List(element) | Type::Vec(element)) = &array.ty
                else {
                    unreachable!()
                };
                let pointer = self.indexed_pointer(proven, &array.ty, &value, &index);
                let extracted = self.value(format!("load {}, ptr {pointer}", self.ty(element)));
                #[cfg(debug_assertions)]
                if element.is_copy(&self.module.types()) && element.needs_drop(&self.module.types())
                {
                    self.note_copy(expression);
                }
                let result = self.clone_value(element, &extracted);
                self.release_operand(array, &value, &frames);
                result
            }
            TypedExprKind::Length(array) if matches!(array.ty, Type::FixedArray(..)) => {
                // The length is the type's; the operand still runs for its effects and traps.
                let (_, operand) = self.fixed_base(array);
                if let Some((value, frames)) = operand {
                    self.release_operand(array, &value, &frames);
                }
                fixed_length(&array.ty).to_string()
            }
            TypedExprKind::Length(array) => {
                let (value, frames) = self.read_operand(array);
                let length = self.value(format!("extractvalue {} {value}, 1", self.ty(&array.ty)));
                self.release_operand(array, &value, &frames);
                length
            }
            TypedExprKind::StringLength(string) => {
                let mut source = string.as_ref();
                while let Some(value) = frame::owned_string_identity(source, self.module) {
                    source = value;
                }
                if let TypedExprKind::Binary(BinaryOp::Add, left, right) = &source.kind {
                    let previous = std::mem::replace(&mut self.current_span, source.span);
                    let length = self.concat_length(left, right);
                    self.current_span = previous;
                    return length;
                }
                let (value, frames) = self.read_operand(string);
                let length = self.string_length(&string.ty, &value);
                self.release_operand(string, &value, &frames);
                length
            }
        }
    }

    /// Builds an array or list literal on the heap, as for `new [...]` and escaping temporaries.
    fn heap_collection(&mut self, expression: &TypedExpr) -> String {
        match (&expression.kind, &expression.ty) {
            (TypedExprKind::Array(elements), Type::Array(element)) => {
                let (array, data) = self.allocate_array(element, &elements.len().to_string());
                let temporary_base = self.temporaries.len();
                let tracking = self.can_jump_out();
                for (index, value) in elements.iter().enumerate() {
                    if tracking {
                        let prefix =
                            self.value(format!("insertvalue %tz.array {array}, i64 {index}, 1"));
                        self.temporaries.truncate(temporary_base);
                        self.remember_temporary(&expression.ty, &prefix, &[]);
                    }
                    let value = self.expression(value);
                    let pointer = self.element_pointer(element, &data, &index.to_string());
                    self.instruction(format!("store {} {value}, ptr {pointer}", self.ty(element)));
                    if tracking {
                        self.temporaries.truncate(temporary_base + 1);
                    }
                }
                array
            }
            (TypedExprKind::List(elements), Type::List(element)) => {
                let length = elements.len().to_string();
                let mut builder = self.list_builder(element, &length);
                let temporary_base = self.temporaries.len();
                let tracking = self.can_jump_out();
                for (index, value) in elements.iter().enumerate() {
                    if tracking {
                        let prefix = self.list_prefix(element, &mut builder, index);
                        self.temporaries.truncate(temporary_base);
                        self.remember_temporary(&expression.ty, &prefix, &[]);
                    }
                    let value = self.expression(value);
                    self.list_append(element, &builder, &index.to_string(), &value);
                    if tracking {
                        self.temporaries.truncate(temporary_base + 1);
                    }
                }
                self.list_finish(element, &builder, &length)
            }
            _ => unreachable!("'new' literals are array or list literals"),
        }
    }

    fn is_place(expression: &TypedExpr) -> bool {
        expression.is_place()
    }

    fn place(&mut self, expression: &TypedExpr) -> String {
        let previous = std::mem::replace(&mut self.current_span, expression.span);
        let value = self.emit_place(expression);
        self.current_span = previous;
        value
    }

    fn emit_place(&mut self, expression: &TypedExpr) -> String {
        match &expression.kind {
            TypedExprKind::Local(id) => self.locals[id].clone(),
            TypedExprKind::Static(id) => {
                let operand = self.static_operand(*id);
                if matches!(expression.ty, Type::Array(_)) {
                    self.spill(&expression.ty, &operand)
                } else {
                    operand
                }
            }
            TypedExprKind::Dereference(value) | TypedExprKind::ReferenceOperand(value)
                if value.ty.slice_element().is_some() =>
            {
                let view = self.expression_mode(value, false);
                self.spill(&expression.ty, &view)
            }
            TypedExprKind::Dereference(value) | TypedExprKind::ReferenceOperand(value) => {
                self.expression_mode(value, false)
            }
            TypedExprKind::Field(value, index) => {
                let slot = self.place(value);
                let position = self.field_slot(&value.ty, *index);
                self.value(format!(
                    "getelementptr inbounds {}, ptr {slot}, i32 0, i32 {position}",
                    self.ty(&value.ty)
                ))
            }
            TypedExprKind::UnionPayload { value, .. } => {
                let slot = self.place(value);
                self.payload_pointer(&value.ty, &slot)
            }
            TypedExprKind::ListTail(value, count) => {
                let slot = self.place(value);
                let list = self.value(format!("load %tz.list, ptr {slot}"));
                let length = self.value(format!("extractvalue %tz.list {list}, 1"));
                let valid = self.value(format!("icmp uge i64 {length}, {count}"));
                self.guard(&valid, TrapKind::PatternMismatch);
                let head = self.value(format!("extractvalue %tz.list {list}, 0"));
                let Type::List(element) = &value.ty else {
                    unreachable!("a list tail pattern matches a list")
                };
                let descriptor = self.list_skip(element, &head, &length, *count);
                let slot = self.slot(&value.ty);
                self.instruction(format!("store %tz.list {descriptor}, ptr {slot}"));
                slot
            }
            TypedExprKind::Index(value, index) if matches!(value.ty, Type::FixedArray(..)) => {
                let base = self.place(value);
                let position = if matches!(index.kind, TypedExprKind::FromEnd { .. }) {
                    let length = fixed_length(&value.ty).to_string();
                    self.bound_value(index, &length)
                } else {
                    self.expression(index)
                };
                self.fixed_element_pointer(&value.ty, &base, index, &position)
            }
            TypedExprKind::Index(value, index) => {
                let proven = self.ranges.index_in_bounds(value, index);
                if let Some(reference) = Self::shared_array_deref(value) {
                    let array = self.expression_mode(reference, false);
                    let index = if matches!(index.kind, TypedExprKind::FromEnd { .. }) {
                        let length =
                            self.value(format!("extractvalue {} {array}, 1", self.ty(&value.ty)));
                        self.bound_value(index, &length)
                    } else {
                        self.expression(index)
                    };
                    return self.indexed_pointer(proven, &value.ty, &array, &index);
                }
                let slot = self.place(value);
                let array = self.value(format!("load {}, ptr {slot}", self.ty(&value.ty)));
                let index = if matches!(index.kind, TypedExprKind::FromEnd { .. }) {
                    let length =
                        self.value(format!("extractvalue {} {array}, 1", self.ty(&value.ty)));
                    self.bound_value(index, &length)
                } else {
                    self.expression(index)
                };
                self.indexed_pointer(proven, &value.ty, &array, &index)
            }
            _ => unreachable!("borrow checker requires an addressable place"),
        }
    }

    fn drop_value(&mut self, ty: &Type, value: &str) {
        self.forget_temporary(value);
        let value = &self
            .user_drop(ty, value)
            .unwrap_or_else(|| value.to_owned());
        match ty {
            Type::Union(..) if self.module.types().recursive(ty) => {
                self.globals.recursive_types.insert(codegen_identity(ty));
                if let Some(pending) = &self.drop_pending {
                    self.instruction(format!(
                        "call void @tz.rec.enqueue(ptr {value}, ptr {pending})"
                    ));
                } else {
                    self.instruction(format!("call void @tz.rec.drop(ptr {value})"));
                }
            }
            Type::Function(..) | Type::Once(_) => {
                self.instruction(format!("call void @tz.closure.drop(%tz.closure {value})"))
            }
            // A14: the vtable's drop slot drops the stored value and frees its data.
            Type::Dyn(_) => self.instruction(format!("call void @tz.dyn.drop(%tz.dyn {value})")),
            Type::Shared(shared, kind) => self.drop_shared(shared, *kind, value),
            Type::String | Type::Utf8String => {
                let pointer = self.value(format!("extractvalue {} {value}, 0", self.ty(ty)));
                self.instruction(format!("call void @tz.free(ptr {pointer})"));
            }
            // M23: the box of an `ObjC.Weak`; moved-out storage holds no box.
            Type::Record(..) if ty.objc_weak_target(&self.module.types()).is_some() => {
                let word = self.value(format!("extractvalue {} {value}, 0", self.ty(ty)));
                self.objc_destroy_weak(&word);
            }
            // M04: the heap Block of an `ObjC.Block`; moved-out storage holds zero.
            Type::Record(..) if ty.is_objc_block(&self.module.types()) => {
                let word = self.value(format!("extractvalue {} {value}, 0", self.ty(ty)));
                self.objc_release_block(&word);
            }
            Type::Record(id, arguments) => {
                let fields = self.module.types().record_fields(*id, arguments);
                for (index, field) in fields.iter().enumerate() {
                    if field.needs_drop(&self.module.types()) {
                        let slot = self.field_slot(ty, index);
                        let extracted =
                            self.value(format!("extractvalue {} {value}, {slot}", self.ty(ty)));
                        self.drop_value(field, &extracted);
                    }
                }
            }
            Type::Tuple(elements) => {
                for (index, field) in elements.iter().enumerate() {
                    if field.needs_drop(&self.module.types()) {
                        let extracted =
                            self.value(format!("extractvalue {} {value}, {index}", self.ty(ty)));
                        self.drop_value(field, &extracted);
                    }
                }
            }
            Type::Union(..) => {
                let cases = self.owning_cases(ty);
                if cases.is_empty() {
                    return;
                }
                let spilled = matches!(self.union_layout(ty), UnionLayout::General { .. })
                    .then(|| self.spill(ty, value));
                let (labels, done) = self.case_switch(ty, value, &cases);
                for ((_, payload), label) in cases.into_iter().zip(labels) {
                    self.begin(&label);
                    let extracted = match &spilled {
                        Some(slot) => {
                            let pointer = self.payload_pointer(ty, slot);
                            self.value(format!("load {}, ptr {pointer}", self.ty(&payload)))
                        }
                        None => self.payload_value(ty, value, &payload),
                    };
                    self.drop_value(&payload, &extracted);
                    self.jump(&done);
                }
                self.begin(&done);
            }
            Type::Array(element) | Type::Vec(element) => {
                let data = self.value(format!("extractvalue {} {value}, 0", self.ty(ty)));
                if element.needs_drop(&self.module.types()) {
                    let length = self.value(format!("extractvalue {} {value}, 1", self.ty(ty)));
                    self.array_loop(&length, |emitter, index| {
                        let pointer = emitter.element_pointer(element, &data, index);
                        let extracted =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        emitter.drop_value(element, &extracted);
                    });
                }
                self.instruction(format!("call void @tz.free(ptr {data})"));
            }
            // A16: the elements are inline, so only their own resources drop, in a loop.
            Type::FixedArray(element, _) if element.needs_drop(&self.module.types()) => {
                let slot = self.spill(ty, value);
                self.array_loop(&fixed_length(ty).to_string(), |emitter, index| {
                    let pointer = emitter.fixed_pointer(ty, &slot, index);
                    let extracted =
                        emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                    emitter.drop_value(element, &extracted);
                });
            }
            Type::List(element) => self.list_drop(element, value),
            // M01: an Objective-C object value owns one strong reference.
            Type::Handle(_, kind) if kind.objc() => self.objc_release(value),
            // W25: a COM interface value owns one strong reference, released via vtable slot 2.
            Type::Handle(_, kind) if kind.interface() => self.com_release(value),
            _ => {}
        }
    }

    /// Sets the live flag of a new Drop record or union value.
    fn mark_live(&mut self, ty: &Type, value: String) -> String {
        match drop_flag(ty, self.module) {
            Some(flag) => self.value(format!("insertvalue {} {value}, i8 1, {flag}", self.ty(ty))),
            None => value,
        }
    }

    /// Calls the user drop of a live Drop record or union and returns the value whose fields
    /// drop next. Moved-out storage is zero, so its cleared flag skips the call.
    fn user_drop(&mut self, ty: &Type, value: &str) -> Option<String> {
        let flag = drop_flag(ty, self.module)?;
        let llvm = self.ty(ty);
        let stored = self.value(format!("extractvalue {llvm} {value}, {flag}"));
        let live = self.value(format!("icmp ne i8 {stored}, 0"));
        let entry = self.block.clone();
        let call = self.label();
        let join = self.label();
        self.branch(&live, &call, &join);
        self.begin(&call);
        let dropped = self.call_user_drop(ty, value);
        let end = self.block.clone();
        self.jump(&join);
        self.begin(&join);
        Some(self.value(format!(
            "phi {llvm} [ {value}, %{entry} ], [ {dropped}, %{end} ]"
        )))
    }

    /// Runs `Drop.drop` on `value` in a slot and reads the value back, since `drop` takes
    /// `ref mut` and its fields drop afterwards. The drop is found by `ty`'s codegen identity
    /// (A29), since the helpers keyed by identity drop identities that `user_drops` may not hold;
    /// a `ty` without parameter conventions is its own identity, and the lookup by `ty` first
    /// saves the clone.
    pub(super) fn call_user_drop(&mut self, ty: &Type, value: &str) -> String {
        let module = self.module;
        let drops = &self.globals.user_drops;
        let id = match drops.get(ty) {
            Some(id) => *id,
            None => drops[&codegen_identity(ty)],
        };
        let function = &module.functions[id];
        let slot = self.spill(ty, value);
        self.instruction(format!(
            "call {} @tz.fn.{}(ptr {slot})",
            llvm_type(&function.signature.result, module),
            function.qualified_name()
        ));
        self.value(format!("load {}, ptr {slot}", self.ty(ty)))
    }

    fn clone_value(&mut self, ty: &Type, value: &str) -> String {
        assert!(
            !ty.has_user_drop(&self.module.types()) && !ty.is_owned_function(&self.module.types()),
            "Drop types and owned functions are never cloned"
        );
        match ty {
            Type::Union(..) if self.module.types().recursive(ty) => {
                self.globals.recursive_types.insert(codegen_identity(ty));
                if let Some(pending) = &self.clone_pending {
                    self.value(format!(
                        "call ptr @tz.rec.clone.enqueue(ptr {value}, ptr {pending})"
                    ))
                } else {
                    self.value(format!("call ptr @tz.rec.clone(ptr {value})"))
                }
            }
            Type::Vec(element) => self.clone_vector(element, value),
            Type::Shared(shared, kind) => self.clone_shared(shared, *kind, value),
            Type::Once(_) => unreachable!("run-once functions cannot be cloned"),
            Type::Handle(_, HandleKind::Copy) => value.to_owned(),
            Type::Handle(
                _,
                HandleKind::Owned
                | HandleKind::Local
                | HandleKind::Main
                | HandleKind::ObjcLocal
                | HandleKind::ObjcSync
                | HandleKind::ObjcMain
                | HandleKind::Interface,
            ) => {
                unreachable!("extern handles cannot be cloned")
            }
            // A14 Phase 2: only a `Copy` dyn value has a clone slot.
            Type::Dyn(dyn_type) => {
                assert!(dyn_type.copy, "dyn values without Copy cannot be cloned");
                self.value(format!("call %tz.dyn @tz.dyn.clone(%tz.dyn {value})"))
            }
            Type::String | Type::Utf8String => {
                let ty = self.ty(ty);
                let pointer = self.value(format!("extractvalue {ty} {value}, 0"));
                let length = self.value(format!("extractvalue {ty} {value}, 1"));
                self.value(format!(
                    "call {ty} @{}.new(ptr {pointer}, i64 {length})",
                    &ty[1..]
                ))
            }
            Type::Function(..) => self.value(format!(
                "call %tz.closure @tz.closure.clone(%tz.closure {value})"
            )),
            Type::Record(id, arguments) => {
                let mut result = value.to_owned();
                let fields = self.module.types().record_fields(*id, arguments);
                for (index, field) in fields.iter().enumerate() {
                    if field.needs_drop(&self.module.types()) {
                        let slot = self.field_slot(ty, index);
                        let field_value =
                            self.value(format!("extractvalue {} {value}, {slot}", self.ty(ty)));
                        let copy = self.clone_value(field, &field_value);
                        result = self.value(format!(
                            "insertvalue {} {result}, {} {copy}, {slot}",
                            self.ty(ty),
                            self.ty(field)
                        ));
                    }
                }
                result
            }
            Type::Tuple(elements) => {
                let mut result = value.to_owned();
                for (index, field) in elements.iter().enumerate() {
                    if field.needs_drop(&self.module.types()) {
                        let extracted =
                            self.value(format!("extractvalue {} {value}, {index}", self.ty(ty)));
                        let copy = self.clone_value(field, &extracted);
                        result = self.value(format!(
                            "insertvalue {} {result}, {} {copy}, {index}",
                            self.ty(ty),
                            self.ty(field)
                        ));
                    }
                }
                result
            }
            Type::Union(..) => {
                let cases = self.owning_cases(ty);
                if cases.is_empty() {
                    return value.to_owned();
                }
                // The copy starts as the original and receives a cloned payload in place.
                let slot = self.spill(ty, value);
                let (labels, done) = self.case_switch(ty, value, &cases);
                for ((_, payload), label) in cases.into_iter().zip(labels) {
                    self.begin(&label);
                    let pointer = self.payload_pointer(ty, &slot);
                    let llvm = self.ty(&payload);
                    let original = self.value(format!("load {llvm}, ptr {pointer}"));
                    let copy = self.clone_value(&payload, &original);
                    self.instruction(format!("store {llvm} {copy}, ptr {pointer}"));
                    self.jump(&done);
                }
                self.begin(&done);
                self.value(format!("load {}, ptr {slot}", self.ty(ty)))
            }
            Type::Array(element) => {
                let data = self.value(format!("extractvalue %tz.array {value}, 0"));
                let length = self.value(format!("extractvalue %tz.array {value}, 1"));
                let (result, target) = self.allocate_array(element, &length);
                self.array_loop(&length, |emitter, index| {
                    let source = emitter.element_pointer(element, &data, index);
                    let element_value =
                        emitter.value(format!("load {}, ptr {source}", emitter.ty(element)));
                    let copy = emitter.clone_value(element, &element_value);
                    let destination = emitter.element_pointer(element, &target, index);
                    emitter.instruction(format!(
                        "store {} {copy}, ptr {destination}",
                        emitter.ty(element)
                    ));
                });
                result
            }
            // A16: a Copy fixed-length array is an SSA value copy; owned elements clone in a loop.
            Type::FixedArray(element, _) if element.needs_drop(&self.module.types()) => {
                let source = self.spill(ty, value);
                let target = self.slot(ty);
                self.array_loop(&fixed_length(ty).to_string(), |emitter, index| {
                    let from = emitter.fixed_pointer(ty, &source, index);
                    let llvm = emitter.ty(element);
                    let original = emitter.value(format!("load {llvm}, ptr {from}"));
                    let copy = emitter.clone_value(element, &original);
                    let to = emitter.fixed_pointer(ty, &target, index);
                    emitter.instruction(format!("store {llvm} {copy}, ptr {to}"));
                });
                self.value(format!("load {}, ptr {target}", self.ty(ty)))
            }
            Type::List(element) => self.list_clone(element, value),
            _ => value.to_owned(),
        }
    }

    fn allocate_array(&mut self, element: &Type, length: &str) -> (String, String) {
        let bytes = self.allocation_size(&self.ty(element), length);
        let empty = self.value(format!("icmp eq i64 {length}, 0"));
        let bytes = self.value(format!("select i1 {empty}, i64 1, i64 {bytes}"));
        let data = self.value(format!("call ptr @tz.alloc(i64 {bytes})"));
        let array = self.value(format!(
            "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
        ));
        let array = self.value(format!("insertvalue %tz.array {array}, i64 {length}, 1"));
        (array, data)
    }

    fn allocation_size(&mut self, ty: &str, length: &str) -> String {
        let size = format!("ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64)");
        let zero = self.value(format!("icmp eq i64 {size}, 0"));
        let stride = self.value(format!("select i1 {zero}, i64 1, i64 {size}"));
        let limit = self.value(format!("udiv i64 {}, {stride}", i64::MAX));
        // Unsigned comparison rejects negative lengths as well as byte-size overflow.
        let valid = self.value(format!("icmp ule i64 {length}, {limit}"));
        self.guard(&valid, TrapKind::AllocationSize);
        self.value(format!("mul i64 {length}, {stride}"))
    }

    fn element_pointer(&mut self, element: &Type, data: &str, index: &str) -> String {
        self.value(format!(
            "getelementptr inbounds {}, ptr {data}, i64 {index}",
            self.ty(element)
        ))
    }

    fn bound_value(&mut self, bound: &TypedExpr, length: &str) -> String {
        match &bound.kind {
            TypedExprKind::FromEnd { offset, after } => {
                let offset = self.expression(offset);
                let shifted = self.value(format!("sub i64 {length}, {offset}"));
                if *after {
                    shifted
                } else {
                    self.value(format!("sub i64 {shifted}, 1"))
                }
            }
            _ => self.expression(bound),
        }
    }

    fn array_slice(
        &mut self,
        source: &TypedExpr,
        start: Option<&TypedExpr>,
        end: Option<&TypedExpr>,
    ) -> String {
        let view = if matches!(source.ty, Type::FixedArray(..)) {
            // A16: a fixed-length array place is viewed in place as `{ ptr, N }`.
            let base = self.place(source);
            let view = self.value(format!(
                "insertvalue %tz.array zeroinitializer, ptr {base}, 0"
            ));
            self.value(format!(
                "insertvalue %tz.array {view}, i64 {}, 1",
                fixed_length(&source.ty)
            ))
        } else {
            self.expression_mode(source, false)
        };
        let length = self.value(format!("extractvalue %tz.array {view}, 1"));
        let start = start.map_or_else(|| "0".into(), |start| self.bound_value(start, &length));
        let end = end.map_or_else(|| length.clone(), |end| self.bound_value(end, &length));
        let ordered = self.value(format!("icmp ule i64 {start}, {end}"));
        let bounded = self.value(format!("icmp ule i64 {end}, {length}"));
        let valid = self.value(format!("and i1 {ordered}, {bounded}"));
        self.guard(&valid, TrapKind::BoundsCheck);
        let data = self.value(format!("extractvalue %tz.array {view}, 0"));
        let (Type::Array(element) | Type::FixedArray(element, _)) = &source.ty else {
            unreachable!("slice source type checked")
        };
        let pointer = self.element_pointer(element, &data, &start);
        let length = self.value(format!("sub i64 {end}, {start}"));
        let view = self.value(format!(
            "insertvalue %tz.array zeroinitializer, ptr {pointer}, 0"
        ));
        self.value(format!("insertvalue %tz.array {view}, i64 {length}, 1"))
    }

    /// `Dyn.of value` (A14 D3): moves the value into a new allocation and pairs it with the
    /// vtable of its type. A dyn value whose type specialization chose to upcast keeps its data
    /// and takes the target's vtable from its own vtable's upcast table (Phase 2).
    fn dyn_of(&mut self, instance: &BuiltinInstance, argument: &TypedExpr) -> String {
        let [ty, Type::Dyn(target)] = instance.types.as_slice() else {
            unreachable!("Dyn.of stores a value in a dyn type")
        };
        let key = target.vtable_key();
        let value = self.expression(argument);
        if self.module.vtables.contains_key(&(key.clone(), ty.clone())) {
            let size = self.cell_size(ty);
            let cell = self.value(format!("call ptr @tz.alloc(i64 {size})"));
            self.instruction(format!("store {} {value}, ptr {cell}", self.ty(ty)));
            let pair = self.value(format!(
                "insertvalue %tz.dyn zeroinitializer, ptr {cell}, 0"
            ));
            let vtable = dyn_vtable_symbol(&key, ty, self.module);
            return self.value(format!("insertvalue %tz.dyn {pair}, ptr {vtable}, 1"));
        }
        let Type::Dyn(source) = ty else {
            unreachable!("only a dyn value is stored without a vtable of its type")
        };
        let source = source.vtable_key();
        if source == key {
            return value;
        }
        let layout = &self.module.dyn_layouts[&source];
        let index = layout
            .upcasts
            .iter()
            .position(|candidate| *candidate == key)
            .expect("an upcast is in its source's table");
        let table = dyn_vtable_type(layout);
        let vtable = self.value(format!("extractvalue %tz.dyn {value}, 1"));
        let pointer = self.value(format!(
            "getelementptr inbounds {table}, ptr {vtable}, i32 0, i32 {}, i64 {index}",
            DYN_SLOTS + 1
        ));
        let upcast = self.value(format!("load ptr, ptr {pointer}"));
        self.value(format!("insertvalue %tz.dyn {value}, ptr {upcast}, 1"))
    }

    /// `FixedArray.init` (A16): stores `element(index)` for index 0, 1, ..., N - 1 into a slot of
    /// the array type `ty` and reads the filled array back.
    fn fill_fixed_array(
        &mut self,
        ty: &Type,
        mut element: impl FnMut(&mut Self, &str) -> String,
    ) -> String {
        let Type::FixedArray(element_type, _) = ty else {
            unreachable!("FixedArray.init creates a fixed-length array")
        };
        let slot = self.slot(ty);
        self.array_loop(&fixed_length(ty).to_string(), |emitter, index| {
            let value = element(emitter, index);
            let pointer = emitter.fixed_pointer(ty, &slot, index);
            emitter.instruction(format!(
                "store {} {value}, ptr {pointer}",
                emitter.ty(element_type)
            ));
        });
        self.value(format!("load {}, ptr {slot}", self.ty(ty)))
    }

    /// The address of a fixed-length array operand (A16): a place stays where it is, and any other
    /// value is spilled, returned with its operand to release after use.
    fn fixed_base(&mut self, array: &TypedExpr) -> (String, Option<(String, Vec<Frame>)>) {
        if Self::is_place(array) {
            return (self.place(array), None);
        }
        let (value, frames) = self.read_operand(array);
        let slot = self.spill(&array.ty, &value);
        (slot, Some((value, frames)))
    }

    /// The address of element `index` of the `[N x T]` at `base`, without a bounds check.
    fn fixed_pointer(&mut self, ty: &Type, base: &str, index: &str) -> String {
        self.value(format!(
            "getelementptr inbounds {}, ptr {base}, i64 0, i64 {index}",
            self.ty(ty)
        ))
    }

    /// The checked address of element `position` (the value of `index`) of the `[N x T]` at
    /// `base`. An integer literal index below N needs no check (A16 D6); any other index, even a
    /// literal past the end, traps at run time.
    fn fixed_element_pointer(
        &mut self,
        ty: &Type,
        base: &str,
        index: &TypedExpr,
        position: &str,
    ) -> String {
        let length = fixed_length(ty);
        let constant = matches!(index.kind, TypedExprKind::Int(value) if value < length as u128);
        if !constant {
            let valid = self.value(format!("icmp ult i64 {position}, {length}"));
            self.guard(&valid, TrapKind::BoundsCheck);
        }
        self.fixed_pointer(ty, base, position)
    }

    fn checked_element_pointer(&mut self, ty: &Type, collection: &str, index: &str) -> String {
        let length = self.value(format!("extractvalue {} {collection}, 1", self.ty(ty)));
        let valid = self.value(format!("icmp ult i64 {index}, {length}"));
        self.guard(&valid, TrapKind::BoundsCheck);
        let data = self.value(format!("extractvalue {} {collection}, 0", self.ty(ty)));
        match ty {
            Type::Array(element) | Type::Vec(element) => {
                self.element_pointer(element, &data, index)
            }
            Type::List(element) => self.list_locate(element, &data, &length, index),
            _ => unreachable!("indexing requires a collection"),
        }
    }

    /// The element address of an index that `ranges` proved in bounds, else the checked one.
    fn indexed_pointer(
        &mut self,
        proven: bool,
        ty: &Type,
        collection: &str,
        index: &str,
    ) -> String {
        if !proven {
            return self.checked_element_pointer(ty, collection, index);
        }
        let Type::Array(element) = ty else {
            unreachable!("range facts only prove arrays")
        };
        self.proven_reads += 1;
        let data = self.value(format!("extractvalue {} {collection}, 0", self.ty(ty)));
        self.element_pointer(element, &data, index)
    }

    fn array_loop(&mut self, length: &str, body: impl FnOnce(&mut Self, &str)) {
        self.array_loop_control(length, |emitter, index, _, _| body(emitter, index));
    }

    fn array_loop_control(&mut self, length: &str, body: impl FnOnce(&mut Self, &str, &str, &str)) {
        let entry = self.block.clone();
        let condition = self.label();
        let element = self.label();
        let advance = self.label();
        let step = self.increment_block(&advance);
        let exit = self.label();
        let index = self.fresh();
        let next = self.fresh();
        self.jump(&condition);
        self.begin(&condition);
        self.instruction(format!(
            "{index} = phi i64 [ 0, %{entry} ], [ {next}, %{step} ]"
        ));
        let more = self.value(format!("icmp ult i64 {index}, {length}"));
        self.branch(&more, &element, &exit);
        self.begin(&element);
        body(self, &index, &exit, &advance);
        self.jump(&advance);
        self.begin(&advance);
        // `index < length` as unsigned numbers: the step cannot wrap (R3).
        self.audit_increment(&step, 64, &index, "1", Flags::UNSIGNED);
        let words = self.flag_text(Flags::UNSIGNED);
        self.instruction(format!("{next} = add {words}i64 {index}, 1"));
        self.jump(&condition);
        self.begin(&exit);
    }

    fn closure_capture_value(
        &mut self,
        function: &CheckedFunction,
        count: usize,
        index: usize,
        environment: &str,
    ) -> String {
        let ty = &function.signature.parameters[index];
        if immediate_capture(function, count, self.globals) {
            let integer = match ty {
                Type::Binary(bits) => format!("i{bits}"),
                _ => self.ty(ty),
            };
            let value = self.value(format!("ptrtoint ptr {environment} to {integer}"));
            if matches!(ty, Type::Binary(_)) {
                self.value(format!("bitcast {integer} {value} to {}", self.ty(ty)))
            } else {
                value
            }
        } else {
            let environment_ty = environment_type(function, count, self.module);
            let pointer = self.value(format!(
                "getelementptr inbounds {environment_ty}, ptr {environment}, i32 0, i32 {index}"
            ));
            self.value(format!("load {}, ptr {pointer}", self.ty(ty)))
        }
    }

    fn owned_capture_values(&mut self, captures: &[TypedExpr], span: Span) -> Vec<String> {
        let located = self.debug_span.replace(span);
        let values = captures
            .iter()
            .map(|capture| self.expression(capture))
            .collect();
        self.debug_span = located;
        values
    }

    fn make_closure(&mut self, id: usize, values: &[String]) -> String {
        let function = &self.module.functions[id];
        let count = values.len();
        let environment = if count == 0 {
            "null".to_owned()
        } else if immediate_capture(function, count, self.globals) {
            let ty = &function.signature.parameters[0];
            let (integer, value) = if let Type::Binary(bits) = ty {
                let integer = format!("i{bits}");
                let value = self.value(format!(
                    "bitcast {} {} to {integer}",
                    self.ty(ty),
                    values[0]
                ));
                (integer, value)
            } else {
                (self.ty(ty), values[0].clone())
            };
            self.value(format!("inttoptr {integer} {value} to ptr"))
        } else {
            let ty = environment_type(function, count, self.module);
            let environment = self.value(format!("call ptr @tz.alloc(i64 ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64))"));
            for (index, value) in values.iter().enumerate() {
                let pointer = self.value(format!(
                    "getelementptr inbounds {ty}, ptr {environment}, i32 0, i32 {index}"
                ));
                self.instruction(format!(
                    "store {} {value}, ptr {pointer}",
                    self.ty(&function.signature.parameters[index])
                ));
            }
            environment
        };
        self.closure_descriptor(id, count, &environment)
    }

    fn closure_descriptor(&mut self, id: usize, count: usize, environment: &str) -> String {
        let name = self.module.functions[id].qualified_name();
        let value = self.value(format!(
            "insertvalue %tz.closure zeroinitializer, ptr @tz.desc.{name}.{count}, 0"
        ));
        self.value(format!(
            "insertvalue %tz.closure {value}, ptr {environment}, 1"
        ))
    }

    fn stack_closure(&mut self, target: ClosureTarget, values: &[String]) -> String {
        if values.is_empty() {
            return self.closure_descriptor(target.function, 0, "null");
        }
        let function = &self.module.functions[target.function];
        if immediate_capture(function, target.bound, self.globals) {
            return self.make_closure(target.function, values);
        }
        let environment_ty = environment_type(function, target.bound, self.module);
        let environment = self.fresh();
        self.allocas
            .push(format!("{environment} = alloca {environment_ty}, align 16"));
        for (index, value) in values.iter().enumerate() {
            let pointer = self.value(format!(
                "getelementptr inbounds {environment_ty}, ptr {environment}, i32 0, i32 {index}"
            ));
            self.instruction(format!(
                "store {} {value}, ptr {pointer}",
                self.ty(&function.signature.parameters[index])
            ));
        }
        self.closure_descriptor(target.function, target.bound, &environment)
    }

    /// `tzroutine { body }` (TZ02): moves the captures into the closure of the lifted run-once
    /// body and hands it to the runtime, which runs it once on a tzroutine and returns at once. The
    /// body's adapter returns the `i8` of `unit` and frees the environment, and the runtime calls a
    /// `void (ptr)`, so each site has a start function that forwards to its adapter.
    fn routine_go(&mut self, task: &TypedExpr) -> String {
        let closure = self.expression(task);
        let (code, environment) = self.closure_parts(&closure);
        // The lowering turns every lambda into a `Closure` of its lifted function; anything else
        // would still run through the adapter it points to.
        let start = if let TypedExprKind::Closure(id, captures) = &task.kind {
            let name = self.module.functions[*id].qualified_name();
            let count = captures.len();
            self.intrinsics.insert(format!(
                "define internal void @tz.tzroutine.start.{name}.{count}(ptr %env) {{\nentry:\n  %unit = call i8 @tz.apply.{name}.{count}(ptr %env)\n  ret void\n}}\n"
            ));
            format!("@tz.tzroutine.start.{name}.{count}")
        } else {
            code
        };
        self.intrinsics
            .insert("declare void @tsuzuri_tz_go(ptr, ptr)".into());
        self.instruction(format!(
            "call void @tsuzuri_tz_go(ptr {start}, ptr {environment})"
        ));
        "0".into()
    }

    /// The `Routine` builtins (TZ02). `Routine.go` boxes the owned function's closure for
    /// `@tz.tzroutine.owned`, which calls it once with the environment borrowed (as `Owned.call`),
    /// then drops the closure and frees the box.
    fn routine_builtin(&mut self, builtin: Builtin, ty: &Type) -> String {
        let (declaration, call) = match builtin {
            Builtin::RoutineWithLockedThread => {
                let Type::Function(parameters, _) = ty else {
                    unreachable!("builtin has function type")
                };
                // TZ08: a native G stays on its M from the lock to the unlock; WebAssembly runs one
                // thread, so the function is just called there.
                let native = !self.globals.wasm;
                if native {
                    self.intrinsics
                        .insert("declare void @tsuzuri_tz_lock_thread()".into());
                    self.intrinsics
                        .insert("declare void @tsuzuri_tz_unlock_thread()".into());
                    self.instruction("call void @tsuzuri_tz_lock_thread()");
                }
                let (value, _) =
                    self.apply_value("%arg0", &parameters[0], Some((&Type::Unit, "0")), true);
                if native {
                    self.instruction("call void @tsuzuri_tz_unlock_thread()");
                }
                self.drop_value(&parameters[0], "%arg0");
                return value;
            }
            Builtin::RoutineGo => {
                let Type::Function(parameters, _) = ty else {
                    unreachable!("builtin has function type")
                };
                let owned = self.ty(&parameters[0]);
                let closure = self.value(format!("extractvalue {owned} %arg0, 0"));
                let slot = self.value("call ptr @tz.alloc(i64 16)");
                self.instruction(format!("store %tz.closure {closure}, ptr {slot}"));
                self.intrinsics.insert(ROUTINE_OWNED_START.into());
                self.intrinsics
                    .insert("declare void @tsuzuri_tz_go(ptr, ptr)".into());
                self.instruction(format!(
                    "call void @tsuzuri_tz_go(ptr @tz.tzroutine.owned, ptr {slot})"
                ));
                return "0".into();
            }
            Builtin::RoutineYield => {
                self.intrinsics
                    .insert("declare void @tsuzuri_tz_yield()".into());
                self.instruction("call void @tsuzuri_tz_yield()");
                return "0".into();
            }
            Builtin::RoutineCount => ("declare i64 @tsuzuri_tz_count()", "@tsuzuri_tz_count"),
            Builtin::RoutineMaxProcs => (
                "declare i64 @tsuzuri_tz_max_procs()",
                "@tsuzuri_tz_max_procs",
            ),
            Builtin::RoutineCpuCount => (
                "declare i64 @tsuzuri_tz_cpu_count()",
                "@tsuzuri_tz_cpu_count",
            ),
            _ => unreachable!("not a Routine builtin"),
        };
        self.intrinsics.insert(declaration.into());
        self.value(format!("call i64 {call}()"))
    }

    /// The code pointer and the environment of the function value `closure`. The code is the first
    /// entry of the static descriptor that the value points to.
    fn closure_parts(&mut self, closure: &str) -> (String, String) {
        let descriptor = self.value(format!("extractvalue %tz.closure {closure}, 0"));
        let code = self.value(format!("load ptr, ptr {descriptor}"));
        let environment = self.value(format!("extractvalue %tz.closure {closure}, 1"));
        (code, environment)
    }

    fn apply_value(
        &mut self,
        callee: &str,
        ty: &Type,
        argument: Option<(&Type, &str)>,
        borrowed: bool,
    ) -> (String, Type) {
        let (code, environment) = self.closure_parts(callee);
        let result = ty.after_arguments(usize::from(argument.is_some()));
        let argument = argument.map_or_else(String::new, |(ty, value)| {
            format!("{} {value}, ", self.ty(ty))
        });
        let value = self.value(format!(
            "call {} {code}({argument}ptr {environment}, i1 {borrowed})",
            self.ty(&result)
        ));
        (value, result)
    }

    fn comparison_call(&mut self, callee: &TypedExpr, arguments: &[TypedExpr]) -> String {
        let direct = match callee.kind {
            TypedExprKind::Function(FunctionRef::User(id)) => Some(id),
            _ => None,
        };
        let borrowed = Self::is_place(callee);
        let mut function = direct
            .is_none()
            .then(|| self.expression_mode(callee, !borrowed));
        let mut cleanup = Vec::new();
        let mut values = Vec::new();
        for argument in arguments {
            let value = if let TypedExprKind::BorrowOperand(operand) = &argument.kind {
                self.operand_borrow(argument, operand, &mut cleanup)
            } else {
                self.expression(argument)
            };
            values.push(value);
        }
        let result = if direct.is_some() {
            self.comparison_values(callee, &values)
        } else {
            let mut ty = callee.ty.clone();
            for (index, (argument, value)) in arguments.iter().zip(&values).enumerate() {
                let (result, result_type) = self.apply_value(
                    function.as_ref().unwrap(),
                    &ty,
                    Some((&argument.ty, value)),
                    borrowed && index == 0,
                );
                function = Some(result);
                ty = result_type;
            }
            function.unwrap()
        };
        self.release_operands(cleanup);
        result
    }

    /// The borrow of a `BorrowOperand`: a place is borrowed where it is and
    /// any other value is spilled to a slot that `release_operands` drops.
    fn operand_borrow(
        &mut self,
        argument: &TypedExpr,
        operand: &TypedExpr,
        cleanup: &mut Vec<(Type, String, String, Vec<Frame>)>,
    ) -> String {
        if argument.ty.slice_element().is_some() {
            if Self::is_place(operand) {
                self.expression_mode(operand, false)
            } else {
                let (value, frames) = self.frame_value(operand);
                let slot = self.spill(&operand.ty, &value);
                cleanup.push((operand.ty.clone(), slot, value.clone(), frames));
                value
            }
        } else if Self::is_place(operand) {
            self.place(operand)
        } else {
            let (value, frames) = self.frame_value(operand);
            let slot = self.spill(&operand.ty, &value);
            cleanup.push((operand.ty.clone(), slot.clone(), value, frames));
            slot
        }
    }

    fn release_operands(&mut self, cleanup: Vec<(Type, String, String, Vec<Frame>)>) {
        for (ty, slot, value, frames) in cleanup {
            self.drop_framed(&ty, &value, &frames);
            self.instruction(format!(
                "store {} zeroinitializer, ptr {slot}",
                self.ty(&ty)
            ));
        }
    }

    fn call(&mut self, callee: &TypedExpr, arguments: &[TypedExpr]) -> String {
        // E12 D9 / W01 / W24: callback externs and extern views have no function body and lower inline.
        if let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind
            && let TypedExprKind::HostCall(import, _) = &self.module.functions[id].body.kind
        {
            if let Some(data) = &import.data {
                return self.data_symbol(
                    data,
                    arguments,
                    &self.module.functions[id].signature.result,
                    self.module.functions[id].span,
                );
            }
            if let Some(direction) = import.view {
                return self.extern_view(
                    direction,
                    arguments,
                    &self.module.functions[id].signature.result,
                );
            }
            // M02, W25: a message send or COM slot call lowers where it is called, like a callback extern.
            if import.callbacks || import.objc.is_some() || import.com.is_some() {
                return self.host_call(
                    import,
                    arguments,
                    &self.module.functions[id].signature.result,
                );
            }
        }
        if arguments
            .iter()
            .any(|argument| matches!(argument.kind, TypedExprKind::BorrowOperand(_)))
        {
            return self.comparison_call(callee, arguments);
        }
        // A14: `Dyn.of value` stores the value with its vtable, or upcasts a dyn value.
        if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
            && instance.builtin == Builtin::DynOf
            && let [value] = arguments
        {
            return self.dyn_of(instance, value);
        }
        // M01, M03, M04: the functions of the built-in module `ObjC` lower inline; only a direct
        // call names one.
        if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
            && instance.builtin.is_objc()
        {
            if instance.builtin == Builtin::ObjcSetState
                && let [key, object] = arguments
            {
                return self.objc_set_state(instance, key, object);
            }
            if instance.builtin == Builtin::ObjcBlock
                && let [fn_arg, key_arg] = arguments
            {
                let result = callee.ty.after_arguments(2);
                return self.objc_make_block(instance, fn_arg, key_arg, &result);
            }
            if instance.builtin == Builtin::ObjcCallBlock {
                let result = callee.ty.after_arguments(arguments.len());
                return self.objc_call_block(instance, arguments, &result);
            }
            if let [argument] = arguments {
                let result = callee.ty.after_arguments(1);
                return self.objc_builtin(instance, argument, &result);
            }
        }
        // W25: the built-ins of `Com` lower inline at their call sites.
        if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
            && instance.builtin.is_com()
        {
            let result = callee.ty.after_arguments(arguments.len());
            return self.com_builtin(instance, arguments, &result);
        }
        // W22: `FnPtr.of target` produces the static C callback wrapper address of `target`.
        if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
            && instance.builtin == Builtin::FnPtrOf
            && let [target] = arguments
        {
            let mut target = target;
            while let TypedExprKind::Cast(inner) = &target.kind {
                target = inner;
            }
            let TypedExprKind::Function(FunctionRef::User(id)) = target.kind else {
                unreachable!("validate_callbacks checked FnPtr.of argument");
            };
            self.globals.callbacks.insert(id);
            return format!(
                "@tz.callback.{}",
                self.module.functions[id].qualified_name()
            );
        }
        // A16: a direct `FixedArray.init f` fills the array in place, calling a known `f` directly.
        if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
            && instance.builtin == Builtin::FixedArrayInit
            && let [initializer] = arguments
        {
            let ty = callee.ty.after_arguments(1);
            let direct = self.prepare_known_call(initializer, 1);
            let function = direct.is_none().then(|| self.expression(initializer));
            let array = self.fill_fixed_array(&ty, |emitter, index| match &direct {
                Some(call) => emitter.emit_borrowed_call(call, &[index.to_owned()]),
                None => {
                    emitter
                        .apply_value(
                            function.as_ref().unwrap(),
                            &initializer.ty,
                            Some((&Type::I64, index)),
                            true,
                        )
                        .0
                }
            });
            match &direct {
                Some(call) => self.finish_borrowed_call(call),
                None => self.drop_value(&initializer.ty, function.as_ref().unwrap()),
            }
            return array;
        }
        // A23 D8: a full application of `Int.wrapping_add x y` (or `wrapping_sub`, `wrapping_mul`,
        // `wrapping_neg`) is the operator's instruction without flags, as `Add.add` is (PR02 D10):
        // here in the body of its `$builtin` wrapper, and below in a direct call of the wrapper.
        if let TypedExprKind::Function(FunctionRef::Builtin(instance)) = &callee.kind
            && let Some(value) = self.wrapping_call(instance.builtin, arguments)
        {
            return value;
        }
        if let TypedExprKind::Function(FunctionRef::User(id)) = callee.kind {
            let function = &self.module.functions[id];
            if arguments.len() == 1 && call_specialization::is_identity(function) {
                let value = self.expression(&arguments[0]);
                self.cover_call(id);
                return value;
            }
            // PR02 D10: a direct `Add.add x y` (or `Sub.sub`, `Mul.mul`) on numbers is `x + y`.
            if arguments.len() == 2
                && let Some(operator) = call_specialization::intrinsic_operation(function)
            {
                let value = self.binary(operator, &arguments[0], &arguments[1]);
                self.cover_call(id);
                return value;
            }
            if arguments.len() == function.parameters.len()
                && let Some(builtin) = call_specialization::wrapping_builtin(function)
                && let Some(value) = self.wrapping_call(builtin, arguments)
            {
                return value;
            }
        }
        if !matches!(callee.kind, TypedExprKind::Function(_)) {
            if let Some(target) =
                call_specialization::target(callee, &self.known_closures, self.module)
            {
                if target.bound + arguments.len()
                    == self.module.functions[target.function].parameters.len()
                    && !arguments
                        .iter()
                        .any(|argument| call_specialization::may_mutate(argument, self.module))
                    && self.specializations.can_borrow(target, self.module)
                {
                    if let Some(value) = self.borrowed_call(callee, target, arguments) {
                        return value;
                    }
                }
            }
        }
        let known = match &callee.kind {
            &TypedExprKind::Function(FunctionRef::User(id)) => {
                let function = &self.module.functions[id];
                if arguments.len() < function.parameters.len() {
                    let values: Vec<_> = arguments
                        .iter()
                        .map(|argument| self.expression(argument))
                        .collect();
                    return self.make_closure(id, &values);
                }
                let mut callbacks = Vec::new();
                if arguments.len() == function.parameters.len() {
                    for index in self.specializations.eligible[id].clone() {
                        if arguments[index + 1..]
                            .iter()
                            .any(|argument| call_specialization::may_mutate(argument, self.module))
                        {
                            continue;
                        }
                        if let Some(target) = call_specialization::target(
                            &arguments[index],
                            &self.known_closures,
                            self.module,
                        ) {
                            if self.specializations.can_borrow(target, self.module) {
                                callbacks.push((index, target));
                            }
                        }
                    }
                }
                let symbol = if callbacks.is_empty() {
                    format!("@tz.fn.{}", function.qualified_name())
                } else if let Some(variant) = self.specializations.request(Specialization {
                    function: id,
                    callbacks: callbacks.clone(),
                    borrowed: 0,
                }) {
                    format!("@tz.specialized.{variant}")
                } else {
                    callbacks.clear();
                    format!("@tz.fn.{}", function.qualified_name())
                };
                Some((symbol, function.signature.clone(), callbacks))
            }
            TypedExprKind::Function(FunctionRef::Builtin(instance)) => {
                let count = instance.builtin.scheme().parameters.len();
                debug_assert!(
                    count <= arguments.len(),
                    "builtin wrappers apply every parameter"
                );
                let Type::Function(parameters, _) = &callee.ty else {
                    unreachable!("a builtin is a function")
                };
                let signature = crate::check::Signature {
                    parameters: parameters[..count].to_vec(),
                    result: callee.ty.after_arguments(count),
                };
                // The convention variants of an instance are one definition (A29).
                self.builtins
                    .entry(BuiltinInstance {
                        builtin: instance.builtin,
                        types: instance.types.iter().map(codegen_identity).collect(),
                    })
                    .or_insert_with(|| codegen_identity(&callee.ty));
                Some((builtin_symbol(instance, self.module), signature, Vec::new()))
            }
            _ => None,
        };
        let mut borrowed = false;
        let (mut value, mut ty, consumed) = if let Some((symbol, signature, callbacks)) = known {
            let temporary_base = self.temporaries.len();
            let count = signature.parameters.len();
            let mut values = Vec::new();
            let mut cleanup = Vec::new();
            for (index, argument) in arguments[..count].iter().enumerate() {
                let value =
                    if let Some((_, target)) = callbacks.iter().find(|(slot, _)| *slot == index) {
                        let argument = self.skip_identity_calls(argument);
                        if Self::is_place(argument) {
                            self.expression_mode(argument, false)
                        } else {
                            let captures = self.capture_values(argument);
                            self.capture_cleanup(*target, &captures, &mut cleanup);
                            let captures: Vec<_> =
                                captures.into_iter().map(|(value, _)| value).collect();
                            self.stack_closure(*target, &captures)
                        }
                    } else {
                        self.expression(argument)
                    };
                values.push(format!("{} {value}", self.ty(&argument.ty)));
            }
            let values = values.join(", ");
            let value = self.value(format!(
                "call {} {symbol}({values})",
                self.ty(&signature.result)
            ));
            for (ty, value, frames) in cleanup.iter().rev() {
                self.drop_framed(ty, value, frames);
            }
            self.temporaries.truncate(temporary_base);
            self.remember_temporary(&signature.result, &value, &[]);
            (value, signature.result, count)
        } else {
            borrowed = Self::is_place(callee)
                && !arguments
                    .iter()
                    .any(|argument| call_specialization::may_mutate(argument, self.module));
            let value = self.expression_mode(callee, !borrowed);
            if arguments.is_empty() {
                return self.apply_value(&value, &callee.ty, None, borrowed).0;
            }
            (value, callee.ty.clone(), 0)
        };
        for argument in &arguments[consumed..] {
            let next = self.expression(argument);
            let callee = value.clone();
            (value, ty) = self.apply_value(&value, &ty, Some((&argument.ty, &next)), borrowed);
            self.forget_temporary(&next);
            if !borrowed {
                self.forget_temporary(&callee);
            }
            self.remember_temporary(&ty, &value, &[]);
            borrowed = false;
        }
        value
    }

    fn capture_values(&mut self, expression: &TypedExpr) -> Vec<(String, Vec<Frame>)> {
        let expression = self.skip_identity_calls(expression);
        match &expression.kind {
            // Known temporary closures only lend their captures to a borrowing worker; the caller
            // drops them after the call, so stack values need not move to the heap.
            TypedExprKind::Closure(_, values) | TypedExprKind::Call(_, values) => values
                .iter()
                .map(|value| self.take_operand(value))
                .collect(),
            TypedExprKind::Function(_) => Vec::new(),
            _ => unreachable!("known temporary closures have explicit captures"),
        }
    }

    fn capture_cleanup(
        &self,
        target: ClosureTarget,
        captures: &[(String, Vec<Frame>)],
        cleanup: &mut Vec<(Type, String, Vec<Frame>)>,
    ) {
        for ((value, frames), ty) in captures
            .iter()
            .zip(&self.module.functions[target.function].signature.parameters[..target.bound])
        {
            if ty.needs_drop(&self.module.types()) {
                cleanup.push((ty.clone(), value.clone(), frames.clone()));
            }
        }
    }

    fn borrowed_call(
        &mut self,
        callee: &TypedExpr,
        target: ClosureTarget,
        arguments: &[TypedExpr],
    ) -> Option<String> {
        let call = self.prepare_borrowed_call(callee, target)?;
        let arguments: Vec<_> = arguments
            .iter()
            .map(|argument| self.expression(argument))
            .collect();
        let result = self.emit_borrowed_call(&call, &arguments);
        self.finish_borrowed_call(&call);
        Some(result)
    }

    fn prepare_known_call(&mut self, expression: &TypedExpr, arity: usize) -> Option<BorrowedCall> {
        let target = call_specialization::target(expression, &self.known_closures, self.module)?;
        if target.bound + arity != self.module.functions[target.function].parameters.len()
            || !self.specializations.can_borrow(target, self.module)
        {
            return None;
        }
        self.prepare_borrowed_call(expression, target)
    }

    fn prepare_borrowed_call(
        &mut self,
        callee: &TypedExpr,
        target: ClosureTarget,
    ) -> Option<BorrowedCall> {
        let function = &self.module.functions[target.function];
        let symbol = if target.bound == 0 {
            format!("@tz.fn.{}", function.qualified_name())
        } else {
            let id = self.specializations.request(Specialization {
                function: target.function,
                callbacks: Vec::new(),
                borrowed: target.bound,
            })?;
            format!("@tz.specialized.{id}")
        };
        // After the last early return: a caller without this call evaluates `callee` itself.
        let callee = self.skip_identity_calls(callee);
        let mut cleanup = Vec::new();
        let captures = if Self::is_place(callee) {
            let value = self.expression_mode(callee, false);
            let environment = self.value(format!("extractvalue %tz.closure {value}, 1"));
            let mut values = Vec::new();
            for index in 0..target.bound {
                values.push(self.closure_capture_value(
                    function,
                    target.bound,
                    index,
                    &environment,
                ));
            }
            values
        } else {
            let values = self.capture_values(callee);
            self.capture_cleanup(target, &values, &mut cleanup);
            values.into_iter().map(|(value, _)| value).collect()
        };
        Some(BorrowedCall {
            target,
            symbol,
            captures,
            cleanup,
        })
    }

    fn emit_borrowed_call(&mut self, call: &BorrowedCall, arguments: &[String]) -> String {
        let function = &self.module.functions[call.target.function];
        let values = call
            .captures
            .iter()
            .chain(arguments)
            .zip(&function.signature.parameters)
            .map(|(value, ty)| format!("{} {value}", self.ty(ty)))
            .collect::<Vec<_>>()
            .join(", ");
        self.value(format!(
            "call {} {}({values})",
            self.ty(&function.signature.result),
            call.symbol
        ))
    }

    fn finish_borrowed_call(&mut self, call: &BorrowedCall) {
        for (ty, value, frames) in call.cleanup.iter().rev() {
            self.drop_framed(ty, value, frames);
        }
    }

    fn drop_slot(&mut self, slot: &str, ty: &Type) {
        if ty.needs_drop(&self.module.types()) {
            let value = self.value(format!("load {}, ptr {slot}", self.ty(ty)));
            let frames = self.frame_slots.get(slot).cloned().unwrap_or_default();
            self.drop_framed(ty, &value, &frames);
            self.instruction(format!("store {} zeroinitializer, ptr {slot}", self.ty(ty)));
        }
    }

    fn drop_scope(&mut self, scope: &[(String, Type)]) {
        for (slot, ty) in scope.iter().rev() {
            self.drop_slot(slot, ty);
        }
    }

    fn drop_all(&mut self) {
        for scope in self.scopes.clone().iter().rev() {
            self.drop_scope(scope);
        }
    }

    fn spill(&mut self, ty: &Type, value: &str) -> String {
        let slot = self.slot(ty);
        self.instruction(format!("store {} {value}, ptr {slot}", self.ty(ty)));
        slot
    }

    /// `SaturatingIndex`: the integer `expression` as an `i64`, `i64::MIN` or `i64::MAX` when
    /// `i64` cannot hold it, so that it fails the bounds check instead of wrapping onto an element.
    fn saturating_index(&mut self, expression: &TypedExpr) -> String {
        let value = self.expression(expression);
        let Type::Integer(bits, signed) = expression.ty else {
            unreachable!("an index has an integer type")
        };
        let ty = self.ty(&expression.ty);
        if bits < 64 {
            let extension = if signed { "sext" } else { "zext" };
            return self.value(format!("{extension} {ty} {value} to i64"));
        }
        if bits == 64 && signed {
            return value;
        }
        let order = if signed { "s" } else { "u" };
        let above = self.value(format!("icmp {order}gt {ty} {value}, {}", i64::MAX));
        let mut clamped = self.value(format!(
            "select i1 {above}, {ty} {}, {ty} {value}",
            i64::MAX
        ));
        if signed {
            let below = self.value(format!("icmp slt {ty} {clamped}, {}", i64::MIN));
            clamped = self.value(format!(
                "select i1 {below}, {ty} {}, {ty} {clamped}",
                i64::MIN
            ));
        }
        if bits == 64 {
            clamped
        } else {
            self.value(format!("trunc {ty} {clamped} to i64"))
        }
    }

    fn cast(&mut self, expression: &TypedExpr, to: &Type) -> String {
        let value = self.expression(expression);
        if expression.ty == *to {
            return value;
        }
        if expression.ty.function_purity().is_some() && to.function_purity().is_some() {
            return value;
        }
        if let (Type::Integer(from, signed), Type::Integer(bits, _)) = (&expression.ty, to) {
            if from == bits {
                return value;
            }
            let instruction = if bits < from {
                "trunc"
            } else if *signed {
                "sext"
            } else {
                "zext"
            };
            return self.value(format!(
                "{instruction} {} {value} to {}",
                self.ty(&expression.ty),
                self.ty(to)
            ));
        }
        let instruction = match (&expression.ty, to) {
            (Type::Integer(8 | 16 | 32 | 64, true), Type::Binary(32 | 64)) => Some("sitofp"),
            (Type::Integer(8 | 16 | 32 | 64, false), Type::Binary(32 | 64)) => Some("uitofp"),
            (Type::Binary(32), Type::Binary(64)) => Some("fpext"),
            (Type::Binary(64), Type::Binary(32)) => Some("fptrunc"),
            _ => None,
        };
        if let Some(instruction) = instruction {
            return self.value(format!(
                "{instruction} {} {value} to {}",
                self.ty(&expression.ty),
                self.ty(to)
            ));
        }
        if let (Type::Binary(from @ (32 | 64)), Type::Integer(bits @ (8 | 16 | 32 | 64), signed)) =
            (&expression.ty, to)
        {
            let intrinsic = saturating_cast(*from, *bits, *signed, self.intrinsics);
            return self.value(format!(
                "call {} @{intrinsic}({} {value})",
                self.ty(to),
                self.ty(&expression.ty)
            ));
        }
        if let Some(converted) = self.half_cast(&expression.ty, to, &value) {
            return converted;
        }
        match (&expression.ty, to) {
            (Type::Rational(from_bits), Type::Rational(to_bits)) => {
                if from_bits == to_bits {
                    return value;
                }
                if *from_bits == 64 && *to_bits == 128 {
                    let na = self.value(format!("extractvalue {{ i64, i64 }} {value}, 0"));
                    let da = self.value(format!("extractvalue {{ i64, i64 }} {value}, 1"));
                    let wn = self.value(format!("sext i64 {na} to i128"));
                    let wd = self.value(format!("sext i64 {da} to i128"));
                    let p0 =
                        self.value(format!("insertvalue {{ i128, i128 }} undef, i128 {wn}, 0"));
                    return self.value(format!("insertvalue {{ i128, i128 }} {p0}, i128 {wd}, 1"));
                }
                let na = self.value(format!("extractvalue {{ i128, i128 }} {value}, 0"));
                let da = self.value(format!("extractvalue {{ i128, i128 }} {value}, 1"));
                let (nlo, nhi) = self.split_fixed_words(128, &na);
                let (dlo, dhi) = self.split_fixed_words(128, &da);
                let out_n = self.slot(&Type::I64);
                let out_d = self.slot(&Type::I64);
                self.instruction(format!(
                    "call void @tz_rat128_to_rat64(ptr {out_n}, ptr {out_d}, i64 {nlo}, i64 {nhi}, i64 {dlo}, i64 {dhi})"
                ));
                let rn = self.value(format!("load i64, ptr {out_n}"));
                let rd = self.value(format!("load i64, ptr {out_d}"));
                let p0 = self.value(format!("insertvalue {{ i64, i64 }} undef, i64 {rn}, 0"));
                return self.value(format!("insertvalue {{ i64, i64 }} {p0}, i64 {rd}, 1"));
            }
            (Type::FixedPoint(from_bits, from_scale), Type::Rational(to_bits)) => {
                let Type::Length(fs) = **from_scale else {
                    unreachable!("specialization substitutes fixed-point scale");
                };
                let (in_lo, in_hi) = self.split_fixed_words(*from_bits, &value);
                return self.call_rat_out(*to_bits, |this, nlo, nhi, dlo, dhi| {
                    this.instruction(format!(
                        "call void @tz_rat_from_fix(ptr {nlo}, ptr {nhi}, ptr {dlo}, ptr {dhi}, i64 {in_lo}, i64 {in_hi}, i32 {from_bits}, i32 {fs}, i32 {to_bits})"
                    ));
                });
            }
            (Type::Rational(from_bits), Type::FixedPoint(to_bits, to_scale)) => {
                let Type::Length(ts) = **to_scale else {
                    unreachable!("specialization substitutes fixed-point scale");
                };
                let na = self.value(format!(
                    "extractvalue {{ i{from_bits}, i{from_bits} }} {value}, 0"
                ));
                let da = self.value(format!(
                    "extractvalue {{ i{from_bits}, i{from_bits} }} {value}, 1"
                ));
                let (nlo, nhi) = self.split_fixed_words(*from_bits, &na);
                let (dlo, dhi) = self.split_fixed_words(*from_bits, &da);
                let lo_slot = self.slot(&Type::Integer(64, false));
                let hi_slot = self.slot(&Type::Integer(64, false));
                self.instruction(format!(
                    "call void @tz_rat_to_fix(ptr {lo_slot}, ptr {hi_slot}, i64 {nlo}, i64 {nhi}, i64 {dlo}, i64 {dhi}, i32 {from_bits}, i32 {to_bits}, i32 {ts})"
                ));
                return self.join_fixed_words(*to_bits, &lo_slot, &hi_slot);
            }
            (from_ty, Type::Rational(to_bits)) => {
                if let Type::Integer(fb, signed) = from_ty {
                    let max_mag = (1u128 << (*to_bits - 1)) - 1;
                    let wn = if *fb < *to_bits {
                        let ext = if *signed { "sext" } else { "zext" };
                        self.value(format!("{ext} i{fb} {value} to i{to_bits}"))
                    } else if *fb == *to_bits {
                        if *signed {
                            let min_val = format!("-{}", 1u128 << (*to_bits - 1));
                            let neg_max = format!("-{max_mag}");
                            let is_min =
                                self.value(format!("icmp eq i{to_bits} {value}, {min_val}"));
                            self.value(format!(
                                "select i1 {is_min}, i{to_bits} {neg_max}, i{to_bits} {value}"
                            ))
                        } else {
                            let hi = self.value(format!("icmp ugt i{to_bits} {value}, {max_mag}"));
                            self.value(format!(
                                "select i1 {hi}, i{to_bits} {max_mag}, i{to_bits} {value}"
                            ))
                        }
                    } else if *signed {
                        let neg_max = format!("-{max_mag}");
                        let hi = self.value(format!("icmp sgt i{fb} {value}, {max_mag}"));
                        let c1 =
                            self.value(format!("select i1 {hi}, i{fb} {max_mag}, i{fb} {value}"));
                        let lo = self.value(format!("icmp slt i{fb} {c1}, {neg_max}"));
                        let c2 = self.value(format!("select i1 {lo}, i{fb} {neg_max}, i{fb} {c1}"));
                        self.value(format!("trunc i{fb} {c2} to i{to_bits}"))
                    } else {
                        let hi = self.value(format!("icmp ugt i{fb} {value}, {max_mag}"));
                        let c1 =
                            self.value(format!("select i1 {hi}, i{fb} {max_mag}, i{fb} {value}"));
                        self.value(format!("trunc i{fb} {c1} to i{to_bits}"))
                    };
                    let p0 = self.value(format!(
                        "insertvalue {{ i{to_bits}, i{to_bits} }} undef, i{to_bits} {wn}, 0"
                    ));
                    return self.value(format!(
                        "insertvalue {{ i{to_bits}, i{to_bits} }} {p0}, i{to_bits} 1, 1"
                    ));
                }
                let input = self.spill(from_ty, &value);
                return self.call_rat_out(*to_bits, |this, nlo, nhi, dlo, dhi| {
                    this.instruction(format!(
                        "call void @tz_rat_from_numeric(ptr {nlo}, ptr {nhi}, ptr {dlo}, ptr {dhi}, ptr {input}, i32 {}, i32 {to_bits})",
                        numeric_kind(from_ty)
                    ));
                });
            }
            (Type::Rational(from_bits), to_ty) => {
                let na = self.value(format!(
                    "extractvalue {{ i{from_bits}, i{from_bits} }} {value}, 0"
                ));
                let da = self.value(format!(
                    "extractvalue {{ i{from_bits}, i{from_bits} }} {value}, 1"
                ));
                if *from_bits == 64
                    && let Type::Integer(tb, signed) = to_ty
                {
                    let q = self.value(format!("sdiv i64 {na}, {da}"));
                    if *signed {
                        return match *tb {
                            64 => q,
                            128 => self.value(format!("sext i64 {q} to i128")),
                            _ => {
                                let hi_bound = (1i64 << (*tb - 1)) - 1;
                                let lo_bound = -(1i64 << (*tb - 1));
                                let hi = self.value(format!("icmp sgt i64 {q}, {hi_bound}"));
                                let c1 =
                                    self.value(format!("select i1 {hi}, i64 {hi_bound}, i64 {q}"));
                                let lo = self.value(format!("icmp slt i64 {c1}, {lo_bound}"));
                                let c2 =
                                    self.value(format!("select i1 {lo}, i64 {lo_bound}, i64 {c1}"));
                                self.value(format!("trunc i64 {c2} to i{tb}"))
                            }
                        };
                    } else {
                        let neg = self.value(format!("icmp slt i64 {q}, 0"));
                        let qpos = self.value(format!("select i1 {neg}, i64 0, i64 {q}"));
                        return match *tb {
                            64 => qpos,
                            128 => self.value(format!("zext i64 {qpos} to i128")),
                            _ => {
                                let hi_bound = (1i64 << *tb) - 1;
                                let hi = self.value(format!("icmp sgt i64 {qpos}, {hi_bound}"));
                                let c1 = self
                                    .value(format!("select i1 {hi}, i64 {hi_bound}, i64 {qpos}"));
                                self.value(format!("trunc i64 {c1} to i{tb}"))
                            }
                        };
                    }
                }
                let (nlo, nhi) = self.split_fixed_words(*from_bits, &na);
                let (dlo, dhi) = self.split_fixed_words(*from_bits, &da);
                let output = self.slot(to_ty);
                self.instruction(format!(
                    "call void @tz_rat_to_numeric(ptr {output}, i64 {nlo}, i64 {nhi}, i64 {dlo}, i64 {dhi}, i32 {from_bits}, i32 {})",
                    numeric_kind(to_ty)
                ));
                return self.value(format!("load {}, ptr {output}", self.ty(to_ty)));
            }
            (Type::FixedPoint(from_bits, from_scale), Type::FixedPoint(to_bits, to_scale)) => {
                let (Type::Length(fs), Type::Length(ts)) = (&**from_scale, &**to_scale) else {
                    unreachable!("specialization substitutes fixed-point scale");
                };
                if from_bits == to_bits && fs == ts {
                    return value;
                }
                let (in_lo, in_hi) = self.split_fixed_words(*from_bits, &value);
                let lo_slot = self.slot(&Type::Integer(64, false));
                let hi_slot = self.slot(&Type::Integer(64, false));
                self.instruction(format!(
                    "call i32 @tz_fix_rescale_mode(ptr {lo_slot}, ptr {hi_slot}, i64 {in_lo}, i64 {in_hi}, i32 {from_bits}, i32 {fs}, i32 {to_bits}, i32 {ts}, i32 0, i32 1)"
                ));
                return self.join_fixed_words(*to_bits, &lo_slot, &hi_slot);
            }
            (from_ty, Type::FixedPoint(to_bits, to_scale)) => {
                let Type::Length(ts) = **to_scale else {
                    unreachable!("specialization substitutes fixed-point scale");
                };
                let input = self.spill(from_ty, &value);
                let lo_slot = self.slot(&Type::Integer(64, false));
                let hi_slot = self.slot(&Type::Integer(64, false));
                self.instruction(format!(
                    "call void @tz_fix_from_numeric(ptr {lo_slot}, ptr {hi_slot}, ptr {input}, i32 {}, i32 {to_bits}, i32 {ts})",
                    numeric_kind(from_ty)
                ));
                return self.join_fixed_words(*to_bits, &lo_slot, &hi_slot);
            }
            (Type::FixedPoint(from_bits, from_scale), to_ty) => {
                let Type::Length(fs) = **from_scale else {
                    unreachable!("specialization substitutes fixed-point scale");
                };
                let (in_lo, in_hi) = self.split_fixed_words(*from_bits, &value);
                let output = self.slot(to_ty);
                self.instruction(format!(
                    "call void @tz_fix_to_numeric(ptr {output}, i64 {in_lo}, i64 {in_hi}, i32 {from_bits}, i32 {fs}, i32 {})",
                    numeric_kind(to_ty)
                ));
                return self.value(format!("load {}, ptr {output}", self.ty(to_ty)));
            }
            (Type::Decimal(32), Type::Decimal(64)) => {
                return self.value(format!("call i64 @tz_bid32_to_bid64(i32 {value})"));
            }
            (Type::Decimal(64), Type::Decimal(32)) => {
                return self.value(format!("call i32 @tz_bid64_to_bid32(i64 {value})"));
            }
            (Type::Integer(from_bits, signed), Type::Decimal(to_bits @ (32 | 64))) => {
                let sgn = i32::from(*signed);
                if *from_bits == 128 {
                    let lo = self.value(format!("trunc i128 {value} to i64"));
                    let shifted = self.value(format!("lshr i128 {value}, 64"));
                    let hi = self.value(format!("trunc i128 {shifted} to i64"));
                    return self.value(format!(
                        "call i{to_bits} @tz_bid{to_bits}_from_i128(i64 {lo}, i64 {hi}, i32 {sgn})"
                    ));
                }
                let wide = if *from_bits == 64 {
                    value
                } else {
                    let ext = if *signed { "sext" } else { "zext" };
                    self.value(format!("{ext} i{from_bits} {value} to i64"))
                };
                return self.value(format!(
                    "call i{to_bits} @tz_bid{to_bits}_from_i64(i64 {wide}, i32 {sgn})"
                ));
            }
            (Type::Decimal(from_bits @ (32 | 64)), Type::Integer(to_bits, signed)) => {
                let sgn = i32::from(*signed);
                if *to_bits == 128 {
                    let lo_slot = self.slot(&Type::Integer(64, false));
                    let hi_slot = self.slot(&Type::Integer(64, false));
                    self.instruction(format!(
                        "call void @tz_bid{from_bits}_to_i128(ptr {lo_slot}, ptr {hi_slot}, i{from_bits} {value}, i32 {sgn})"
                    ));
                    let lo64 = self.value(format!("load i64, ptr {lo_slot}"));
                    let hi64 = self.value(format!("load i64, ptr {hi_slot}"));
                    let lo = self.value(format!("zext i64 {lo64} to i128"));
                    let hi_ext = self.value(format!("zext i64 {hi64} to i128"));
                    let hi = self.value(format!("shl i128 {hi_ext}, 64"));
                    return self.value(format!("or i128 {hi}, {lo}"));
                }
                let wide = self.value(format!(
                    "call i64 @tz_bid{from_bits}_to_i64(i{from_bits} {value}, i32 {to_bits}, i32 {sgn})"
                ));
                return if *to_bits == 64 {
                    wide
                } else {
                    self.value(format!("trunc i64 {wide} to i{to_bits}"))
                };
            }
            (Type::Decimal(from_bits @ (32 | 64)), Type::Binary(to_bits @ (32 | 64))) => {
                let raw = self.value(format!(
                    "call i{to_bits} @tz_bid{from_bits}_to_f{to_bits}(i{from_bits} {value})"
                ));
                return self.value(format!("bitcast i{to_bits} {raw} to {}", self.ty(to)));
            }
            (Type::Binary(from_bits @ (32 | 64)), Type::Decimal(to_bits @ (32 | 64))) => {
                let raw = self.value(format!(
                    "bitcast {} {value} to i{from_bits}",
                    self.ty(&expression.ty)
                ));
                return self.value(format!(
                    "call i{to_bits} @tz_bid{to_bits}_from_f{from_bits}(i{from_bits} {raw})"
                ));
            }
            _ => {}
        }
        let input = self.spill(&expression.ty, &value);
        let output = self.slot(to);
        self.instruction(format!(
            "call void @tz_soft_cast(ptr {output}, ptr {input}, i32 {}, i32 {})",
            numeric_kind(&expression.ty),
            numeric_kind(to)
        ));
        self.value(format!("load {}, ptr {output}", self.ty(to)))
    }

    fn short_circuit(&mut self, operator: BinaryOp, left: &TypedExpr, right: &TypedExpr) -> String {
        let left = self.expression(left);
        let left_end = self.block.clone();
        let evaluate_right = self.label();
        let merge = self.label();
        let shortcut = if operator == BinaryOp::And {
            self.branch(&left, &evaluate_right, &merge);
            "0"
        } else {
            self.branch(&left, &merge, &evaluate_right);
            "1"
        };
        self.begin(&evaluate_right);
        self.cover(crate::coverage::RegionKind::ShortCircuit, right.span);
        let right = self.expression(right);
        let right_end = self.block.clone();
        self.jump(&merge);
        self.begin(&merge);
        self.value(format!(
            "phi i1 [ {shortcut}, %{left_end} ], [ {right}, %{right_end} ]"
        ))
    }

    fn fixed_builtin(&mut self, instance: &BuiltinInstance, signature: &Type) -> String {
        use Builtin::*;
        let Type::FixedPoint(bits, ref scale_ty) = instance.types[0] else {
            unreachable!("Fixed builtin expects FixedPoint type");
        };
        let Type::Length(scale) = **scale_ty else {
            unreachable!("specialization substitutes fixed-point scale");
        };
        let ty = format!("i{bits}");
        let call_mul_div = |this: &mut Self, is_mul: bool, mode: i32| -> (String, String) {
            if bits == 64 {
                let st_slot = this.slot(&Type::Integer(32, true));
                let helper = if is_mul {
                    "tz_fix64_mul_mode"
                } else {
                    "tz_fix64_div_mode"
                };
                let val = this.value(format!(
                    "call i64 @{helper}(i64 %arg0, i64 %arg1, i32 {scale}, i32 {mode}, ptr {st_slot})"
                ));
                let status = this.value(format!("load i32, ptr {st_slot}"));
                (val, status)
            } else {
                let (alo, ahi) = this.split_fixed_words(128, "%arg0");
                let (blo, bhi) = this.split_fixed_words(128, "%arg1");
                let lo_slot = this.slot(&Type::Integer(64, false));
                let hi_slot = this.slot(&Type::Integer(64, false));
                let helper = if is_mul {
                    "tz_fix128_mul_mode"
                } else {
                    "tz_fix128_div_mode"
                };
                let status = this.value(format!(
                    "call i32 @{helper}(ptr {lo_slot}, ptr {hi_slot}, i64 {alo}, i64 {ahi}, i64 {blo}, i64 {bhi}, i32 {scale}, i32 {mode})"
                ));
                let val = this.join_fixed_words(128, &lo_slot, &hi_slot);
                (val, status)
            }
        };
        match instance.builtin {
            FixedFromRaw | FixedToRaw => "%arg0".to_owned(),
            FixedScale => scale.to_string(),
            FixedMulExact | FixedDivExact | FixedCheckedMul | FixedCheckedDiv => {
                let is_mul = matches!(instance.builtin, FixedMulExact | FixedCheckedMul);
                let mode = if matches!(instance.builtin, FixedMulExact | FixedDivExact) {
                    2
                } else {
                    0
                };
                let (val, status) = call_mul_div(self, is_mul, mode);
                let bad = self.value(format!("icmp ne i32 {status}, 0"));
                let result = signature.after_arguments(2);
                self.integer_none_on(&result, &bad);
                self.integer_some(&result, &instance.types[0], &val)
            }
            FixedMulTrunc => call_mul_div(self, true, 1).0,
            FixedDivTrunc => {
                let non_zero = self.value(format!("icmp ne {ty} %arg1, 0"));
                self.guard(&non_zero, TrapKind::IntegerDivisionByZero);
                call_mul_div(self, false, 1).0
            }
            FixedSaturatingMul => call_mul_div(self, true, 3).0,
            FixedCheckedAdd | FixedCheckedSub | FixedCheckedNeg => {
                let (op, left, right, arity) = match instance.builtin {
                    FixedCheckedAdd => ("add", "%arg0", "%arg1", 2),
                    FixedCheckedSub => ("sub", "%arg0", "%arg1", 2),
                    _ => ("sub", "0", "%arg0", 1),
                };
                let (val, ovf) = self.checked_integer_arithmetic(bits, true, op, left, right);
                let result = signature.after_arguments(arity);
                self.integer_none_on(&result, &ovf);
                self.integer_some(&result, &instance.types[0], &val)
            }
            FixedSaturatingAdd | FixedSaturatingSub => {
                let op = if instance.builtin == FixedSaturatingAdd {
                    "add"
                } else {
                    "sub"
                };
                let name = format!("@llvm.s{op}.sat.{ty}");
                self.intrinsics
                    .insert(format!("declare {ty} {name}({ty}, {ty})"));
                self.value(format!("call {ty} {name}({ty} %arg0, {ty} %arg1)"))
            }
            FixedWrappingAdd => self.value(format!("add {ty} %arg0, %arg1")),
            FixedWrappingSub => self.value(format!("sub {ty} %arg0, %arg1")),
            FixedAbs => {
                let name = format!("@llvm.abs.{ty}");
                self.intrinsics
                    .insert(format!("declare {ty} {name}({ty}, i1 immarg)"));
                self.value(format!("call {ty} {name}({ty} %arg0, i1 false)"))
            }
            FixedMin | FixedMax => {
                let op = if instance.builtin == FixedMin {
                    "smin"
                } else {
                    "smax"
                };
                let name = format!("@llvm.{op}.{ty}");
                self.intrinsics
                    .insert(format!("declare {ty} {name}({ty}, {ty})"));
                self.value(format!("call {ty} {name}({ty} %arg0, {ty} %arg1)"))
            }
            FixedClamp => {
                // `Fixed.clamp low high value`: `%arg0` = low, `%arg1` = high, `%arg2` = value.
                let ordered = self.value(format!("icmp sle {ty} %arg0, %arg1"));
                self.guard(&ordered, TrapKind::NumericRuntime);
                let smin = format!("@llvm.smin.{ty}");
                let smax = format!("@llvm.smax.{ty}");
                self.intrinsics
                    .insert(format!("declare {ty} {smin}({ty}, {ty})"));
                self.intrinsics
                    .insert(format!("declare {ty} {smax}({ty}, {ty})"));
                let raised = self.value(format!("call {ty} {smax}({ty} %arg2, {ty} %arg0)"));
                self.value(format!("call {ty} {smin}({ty} {raised}, {ty} %arg1)"))
            }
            FixedFloor | FixedCeil | FixedTrunc | FixedRound | FixedRoundEven => {
                if scale == 0 {
                    return "%arg0".to_owned();
                }
                let mode = match instance.builtin {
                    FixedFloor => 0,
                    FixedCeil => 1,
                    FixedTrunc => 2,
                    FixedRound => 3,
                    _ => 4,
                };
                let (in_lo, in_hi) = self.split_fixed_words(bits, "%arg0");
                let lo_slot = self.slot(&Type::Integer(64, false));
                let hi_slot = self.slot(&Type::Integer(64, false));
                self.instruction(format!(
                    "call void @tz_fix_round_unit(ptr {lo_slot}, ptr {hi_slot}, i64 {in_lo}, i64 {in_hi}, i32 {bits}, i32 {scale}, i32 {mode})"
                ));
                self.join_fixed_words(bits, &lo_slot, &hi_slot)
            }
            FixedRescaleExact | FixedRescaleRoundEven | FixedRescaleTrunc => {
                let Type::FixedPoint(to_bits, ref to_scale_ty) = instance.types[1] else {
                    unreachable!("FixedRescale target is FixedPoint");
                };
                let Type::Length(to_scale) = **to_scale_ty else {
                    unreachable!("specialization substitutes fixed-point scale");
                };
                let mode = match instance.builtin {
                    FixedRescaleRoundEven => 0,
                    FixedRescaleTrunc => 1,
                    _ => 2,
                };
                let (in_lo, in_hi) = self.split_fixed_words(bits, "%arg0");
                let lo_slot = self.slot(&Type::Integer(64, false));
                let hi_slot = self.slot(&Type::Integer(64, false));
                let status = self.value(format!(
                    "call i32 @tz_fix_rescale_mode(ptr {lo_slot}, ptr {hi_slot}, i64 {in_lo}, i64 {in_hi}, i32 {bits}, i32 {scale}, i32 {to_bits}, i32 {to_scale}, i32 {mode}, i32 0)"
                ));
                let val = self.join_fixed_words(to_bits, &lo_slot, &hi_slot);
                let bad = self.value(format!("icmp ne i32 {status}, 0"));
                let result = signature.after_arguments(1);
                self.integer_none_on(&result, &bad);
                self.integer_some(&result, &instance.types[1], &val)
            }
            FixedScalarDiv => {
                let non_zero = self.value(format!("icmp ne {ty} %arg1, 0"));
                self.guard(&non_zero, TrapKind::IntegerDivisionByZero);
                if bits == 64 {
                    let st_slot = self.slot(&Type::Integer(32, true));
                    self.value(format!(
                        "call i64 @tz_fix64_div_mode(i64 %arg0, i64 %arg1, i32 0, i32 0, ptr {st_slot})"
                    ))
                } else {
                    let (alo, ahi) = self.split_fixed_words(128, "%arg0");
                    let (blo, bhi) = self.split_fixed_words(128, "%arg1");
                    let lo_slot = self.slot(&Type::Integer(64, false));
                    let hi_slot = self.slot(&Type::Integer(64, false));
                    self.instruction(format!(
                        "call i32 @tz_fix128_div_mode(ptr {lo_slot}, ptr {hi_slot}, i64 {alo}, i64 {ahi}, i64 {blo}, i64 {bhi}, i32 0, i32 0)"
                    ));
                    self.join_fixed_words(128, &lo_slot, &hi_slot)
                }
            }
            _ => unreachable!("Fixed builtin handled"),
        }
    }

    pub(super) fn call_rat_out<F>(&mut self, bits: u16, emit_call: F) -> String
    where
        F: FnOnce(&mut Self, &str, &str, &str, &str),
    {
        let nlo = self.slot(&Type::Integer(64, false));
        let nhi = self.slot(&Type::Integer(64, false));
        let dlo = self.slot(&Type::Integer(64, false));
        let dhi = self.slot(&Type::Integer(64, false));
        emit_call(self, &nlo, &nhi, &dlo, &dhi);
        let rn = self.join_fixed_words(bits, &nlo, &nhi);
        let rd = self.join_fixed_words(bits, &dlo, &dhi);
        let p0 = self.value(format!(
            "insertvalue {{ i{bits}, i{bits} }} undef, i{bits} {rn}, 0"
        ));
        self.value(format!(
            "insertvalue {{ i{bits}, i{bits} }} {p0}, i{bits} {rd}, 1"
        ))
    }

    pub(super) fn rational_op_with_overflow(
        &mut self,
        bits: u16,
        op: u8,
        lhs: &str,
        rhs: &str,
    ) -> (String, String) {
        let pair_ty = format!("{{ i{bits}, i{bits} }}");
        if matches!(op, 3 | 4) {
            let nb = self.value(format!("extractvalue {pair_ty} {rhs}, 0"));
            let nz = self.value(format!("icmp ne i{bits} {nb}, 0"));
            self.guard(&nz, TrapKind::IntegerDivisionByZero);
        }
        if op <= 3 {
            let sym = format!("@tz.rat.op{op}.b{bits}");
            let res_pair = self.value(format!(
                "call {{ {pair_ty}, i1 }} {sym}({pair_ty} {lhs}, {pair_ty} {rhs})"
            ));
            let val = self.value(format!("extractvalue {{ {pair_ty}, i1 }} {res_pair}, 0"));
            let ovf = self.value(format!("extractvalue {{ {pair_ty}, i1 }} {res_pair}, 1"));
            return (val, ovf);
        }
        let na = self.value(format!("extractvalue {pair_ty} {lhs}, 0"));
        let da = self.value(format!("extractvalue {pair_ty} {lhs}, 1"));
        let nb = self.value(format!("extractvalue {pair_ty} {rhs}, 0"));
        let db = self.value(format!("extractvalue {pair_ty} {rhs}, 1"));
        if bits == 64 {
            let sn_slot = self.slot(&Type::I64);
            let sd_slot = self.slot(&Type::I64);
            let st = self.value(format!(
                "call i32 @tz_rat64_op(ptr {sn_slot}, ptr {sd_slot}, i64 {na}, i64 {da}, i64 {nb}, i64 {db}, i32 {op})"
            ));
            let rn = self.value(format!("load i64, ptr {sn_slot}"));
            let rd = self.value(format!("load i64, ptr {sd_slot}"));
            let p0 = self.value(format!("insertvalue {pair_ty} undef, i64 {rn}, 0"));
            let p1 = self.value(format!("insertvalue {pair_ty} {p0}, i64 {rd}, 1"));
            let ovf = self.value(format!("icmp ne i32 {st}, 0"));
            (p1, ovf)
        } else {
            let (alo, ahi) = self.split_fixed_words(128, &na);
            let (dalo, dahi) = self.split_fixed_words(128, &da);
            let (blo, bhi) = self.split_fixed_words(128, &nb);
            let (dblo, dbhi) = self.split_fixed_words(128, &db);
            let mut st_val = String::new();
            let val = self.call_rat_out(128, |this, nlo, nhi, dlo, dhi| {
                st_val = this.value(format!(
                    "call i32 @tz_rat128_op(ptr {nlo}, ptr {nhi}, ptr {dlo}, ptr {dhi}, i64 {alo}, i64 {ahi}, i64 {dalo}, i64 {dahi}, i64 {blo}, i64 {bhi}, i64 {dblo}, i64 {dbhi}, i32 {op})"
                ));
            });
            let ovf = self.value(format!("icmp ne i32 {st_val}, 0"));
            (val, ovf)
        }
    }

    pub(super) fn rational_scalar_op_with_overflow(
        &mut self,
        bits: u16,
        mode: i32,
        rat_val: &str,
        int_val: &str,
    ) -> (String, String) {
        let pair_ty = format!("{{ i{bits}, i{bits} }}");
        if mode == 4 {
            let nz = self.value(format!("icmp ne i{bits} {int_val}, 0"));
            self.guard(&nz, TrapKind::IntegerDivisionByZero);
        } else if mode == 5 {
            let r_na = self.value(format!("extractvalue {pair_ty} {rat_val}, 0"));
            let nz = self.value(format!("icmp ne i{bits} {r_na}, 0"));
            self.guard(&nz, TrapKind::IntegerDivisionByZero);
        }
        let min_val = format!("-{}", 1u128 << (bits - 1));
        let is_min = self.value(format!("icmp eq i{bits} {int_val}, {min_val}"));
        let fast_lbl = self.label();
        let slow_lbl = self.label();
        let merge_lbl = self.label();
        self.branch(&is_min, &slow_lbl, &fast_lbl);

        // Non-MIN integer fits directly in `{ int_val, 1 }` and uses `@tz.rat.op*`.
        self.begin(&fast_lbl);
        let ip0 = self.value(format!("insertvalue {pair_ty} undef, i{bits} {int_val}, 0"));
        let ip1 = self.value(format!("insertvalue {pair_ty} {ip0}, i{bits} 1, 1"));
        let (op_code, left, right) = match mode {
            0 => (0u8, rat_val, ip1.as_str()),
            1 => (1u8, rat_val, ip1.as_str()),
            2 => (1u8, ip1.as_str(), rat_val),
            3 => (2u8, rat_val, ip1.as_str()),
            4 => (3u8, rat_val, ip1.as_str()),
            5 => (3u8, ip1.as_str(), rat_val),
            _ => unreachable!(),
        };
        let (f_val, f_ovf) = self.rational_op_with_overflow(bits, op_code, left, right);
        let fast_end = self.block.clone();
        self.jump(&merge_lbl);

        // `i64::MIN` / `i128::MIN` goes through `@tz_rat*_op` which handles full unsigned magnitude `2^(bits-1)`.
        self.begin(&slow_lbl);
        let r_na = self.value(format!("extractvalue {pair_ty} {rat_val}, 0"));
        let r_da = self.value(format!("extractvalue {pair_ty} {rat_val}, 1"));
        let one = "1";
        let (sna, sda, snb, sdb) = match mode {
            0 | 1 | 3 | 4 => (r_na.as_str(), r_da.as_str(), int_val, one),
            2 | 5 => (int_val, one, r_na.as_str(), r_da.as_str()),
            _ => unreachable!(),
        };
        let (s_val, s_ovf) = if bits == 64 {
            let sn_slot = self.slot(&Type::I64);
            let sd_slot = self.slot(&Type::I64);
            let st = self.value(format!(
                "call i32 @tz_rat64_op(ptr {sn_slot}, ptr {sd_slot}, i64 {sna}, i64 {sda}, i64 {snb}, i64 {sdb}, i32 {op_code})"
            ));
            let rn = self.value(format!("load i64, ptr {sn_slot}"));
            let rd = self.value(format!("load i64, ptr {sd_slot}"));
            let p0 = self.value(format!("insertvalue {pair_ty} undef, i64 {rn}, 0"));
            let p1 = self.value(format!("insertvalue {pair_ty} {p0}, i64 {rd}, 1"));
            let ovf = self.value(format!("icmp ne i32 {st}, 0"));
            (p1, ovf)
        } else {
            let (alo, ahi) = self.split_fixed_words(128, sna);
            let (dalo, dahi) = self.split_fixed_words(128, sda);
            let (blo, bhi) = self.split_fixed_words(128, snb);
            let (dblo, dbhi) = self.split_fixed_words(128, sdb);
            let mut st_val = String::new();
            let val = self.call_rat_out(128, |this, nlo, nhi, dlo, dhi| {
                st_val = this.value(format!(
                    "call i32 @tz_rat128_op(ptr {nlo}, ptr {nhi}, ptr {dlo}, ptr {dhi}, i64 {alo}, i64 {ahi}, i64 {dalo}, i64 {dahi}, i64 {blo}, i64 {bhi}, i64 {dblo}, i64 {dbhi}, i32 {op_code})"
                ));
            });
            let ovf = self.value(format!("icmp ne i32 {st_val}, 0"));
            (val, ovf)
        };
        let slow_end = self.block.clone();
        self.jump(&merge_lbl);

        self.begin(&merge_lbl);
        let val = self.value(format!(
            "phi {pair_ty} [ {f_val}, %{fast_end} ], [ {s_val}, %{slow_end} ]"
        ));
        let ovf = self.value(format!(
            "phi i1 [ {f_ovf}, %{fast_end} ], [ {s_ovf}, %{slow_end} ]"
        ));
        (val, ovf)
    }

    fn rational_builtin(&mut self, instance: &BuiltinInstance, signature: &Type) -> String {
        use Builtin::*;
        let Type::Rational(bits) = instance.types[0] else {
            unreachable!("Rational builtin expects Rational type");
        };
        let pair_ty = format!("{{ i{bits}, i{bits} }}");
        let canonical_arg = |this: &mut Self, arg: &str| -> (String, String) {
            let na = this.value(format!("extractvalue {pair_ty} {arg}, 0"));
            let da = this.value(format!("extractvalue {pair_ty} {arg}, 1"));
            if bits == 64 {
                let cn_s = this.slot(&Type::I64);
                let cd_s = this.slot(&Type::I64);
                this.instruction(format!(
                    "call void @tz_rat64_canonical(ptr {cn_s}, ptr {cd_s}, i64 {na}, i64 {da})"
                ));
                (
                    this.value(format!("load i64, ptr {cn_s}")),
                    this.value(format!("load i64, ptr {cd_s}")),
                )
            } else {
                let (nlo, nhi) = this.split_fixed_words(128, &na);
                let (dlo, dhi) = this.split_fixed_words(128, &da);
                let cn_lo = this.slot(&Type::Integer(64, false));
                let cn_hi = this.slot(&Type::Integer(64, false));
                let cd_lo = this.slot(&Type::Integer(64, false));
                let cd_hi = this.slot(&Type::Integer(64, false));
                this.instruction(format!(
                    "call void @tz_rat128_canonical(ptr {cn_lo}, ptr {cn_hi}, ptr {cd_lo}, ptr {cd_hi}, i64 {nlo}, i64 {nhi}, i64 {dlo}, i64 {dhi})"
                ));
                (
                    this.join_fixed_words(128, &cn_lo, &cn_hi),
                    this.join_fixed_words(128, &cd_lo, &cd_hi),
                )
            }
        };
        match instance.builtin {
            RationalMake | RationalCheckedMake => {
                let mut status = String::new();
                let val = if bits == 64 {
                    let out_n = self.slot(&Type::I64);
                    let out_d = self.slot(&Type::I64);
                    status = self.value(format!(
                        "call i32 @tz_rat64_make(ptr {out_n}, ptr {out_d}, i64 %arg0, i64 %arg1)"
                    ));
                    let rn = self.value(format!("load i64, ptr {out_n}"));
                    let rd = self.value(format!("load i64, ptr {out_d}"));
                    let p0 = self.value(format!("insertvalue {pair_ty} undef, i64 {rn}, 0"));
                    self.value(format!("insertvalue {pair_ty} {p0}, i64 {rd}, 1"))
                } else {
                    let (nlo, nhi) = self.split_fixed_words(128, "%arg0");
                    let (dlo, dhi) = self.split_fixed_words(128, "%arg1");
                    self.call_rat_out(128, |this, onlo, onhi, odlo, odhi| {
                        status = this.value(format!(
                            "call i32 @tz_rat128_make(ptr {onlo}, ptr {onhi}, ptr {odlo}, ptr {odhi}, i64 {nlo}, i64 {nhi}, i64 {dlo}, i64 {dhi})"
                        ));
                    })
                };
                if instance.builtin == RationalMake {
                    let non_zero = self.value(format!("icmp ne i32 {status}, 3"));
                    self.guard(&non_zero, TrapKind::IntegerDivisionByZero);
                    let ok = self.value(format!("icmp eq i32 {status}, 0"));
                    self.guard(&ok, TrapKind::RationalOverflow);
                    val
                } else {
                    let bad = self.value(format!("icmp ne i32 {status}, 0"));
                    let result = signature.after_arguments(2);
                    self.integer_none_on(&result, &bad);
                    self.integer_some(&result, &instance.types[0], &val)
                }
            }
            RationalNum => canonical_arg(self, "%arg0").0,
            RationalDen => canonical_arg(self, "%arg0").1,
            RationalToPair => {
                let (cn, cd) = canonical_arg(self, "%arg0");
                let p0 = self.value(format!("insertvalue {pair_ty} undef, i{bits} {cn}, 0"));
                self.value(format!("insertvalue {pair_ty} {p0}, i{bits} {cd}, 1"))
            }
            RationalReciprocal | RationalCheckedReciprocal => {
                let na = self.value(format!("extractvalue {pair_ty} %arg0, 0"));
                let da = self.value(format!("extractvalue {pair_ty} %arg0, 1"));
                if instance.builtin == RationalReciprocal {
                    let nz = self.value(format!("icmp ne i{bits} {na}, 0"));
                    self.guard(&nz, TrapKind::IntegerDivisionByZero);
                } else {
                    let is_zero = self.value(format!("icmp eq i{bits} {na}, 0"));
                    let result = signature.after_arguments(1);
                    self.integer_none_on(&result, &is_zero);
                }
                let neg = self.value(format!("icmp slt i{bits} {na}, 0"));
                let neg_na = self.value(format!("sub i{bits} 0, {na}"));
                let abs_na = self.value(format!("select i1 {neg}, i{bits} {neg_na}, i{bits} {na}"));
                let neg_da = self.value(format!("sub i{bits} 0, {da}"));
                let rn = self.value(format!("select i1 {neg}, i{bits} {neg_da}, i{bits} {da}"));
                let p0 = self.value(format!("insertvalue {pair_ty} undef, i{bits} {rn}, 0"));
                let val = self.value(format!("insertvalue {pair_ty} {p0}, i{bits} {abs_na}, 1"));
                if instance.builtin == RationalReciprocal {
                    val
                } else {
                    let result = signature.after_arguments(1);
                    self.integer_some(&result, &instance.types[0], &val)
                }
            }
            RationalAbs => {
                let na = self.value(format!("extractvalue {pair_ty} %arg0, 0"));
                let neg = self.value(format!("icmp slt i{bits} {na}, 0"));
                let neg_na = self.value(format!("sub i{bits} 0, {na}"));
                let abs_na = self.value(format!("select i1 {neg}, i{bits} {neg_na}, i{bits} {na}"));
                self.value(format!("insertvalue {pair_ty} %arg0, i{bits} {abs_na}, 0"))
            }
            RationalPowi => {
                let na = self.value(format!("extractvalue {pair_ty} %arg1, 0"));
                let da = self.value(format!("extractvalue {pair_ty} %arg1, 1"));
                let (nlo, nhi) = self.split_fixed_words(bits, &na);
                let (dlo, dhi) = self.split_fixed_words(bits, &da);
                let mut status = String::new();
                let val = self.call_rat_out(bits, |this, onlo, onhi, odlo, odhi| {
                    status = this.value(format!(
                        "call i32 @tz_rat_powi(ptr {onlo}, ptr {onhi}, ptr {odlo}, ptr {odhi}, i64 {nlo}, i64 {nhi}, i64 {dlo}, i64 {dhi}, i32 {bits}, i32 %arg0)"
                    ));
                });
                let non_zero = self.value(format!("icmp ne i32 {status}, 3"));
                self.guard(&non_zero, TrapKind::IntegerDivisionByZero);
                let ok = self.value(format!("icmp eq i32 {status}, 0"));
                self.guard(&ok, TrapKind::RationalOverflow);
                val
            }
            RationalFloor | RationalCeil | RationalTrunc | RationalRound | RationalRoundEven => {
                let mode = match instance.builtin {
                    RationalFloor => 0,
                    RationalCeil => 1,
                    RationalTrunc => 2,
                    RationalRound => 3,
                    RationalRoundEven => 4,
                    _ => unreachable!(),
                };
                let na = self.value(format!("extractvalue {pair_ty} %arg0, 0"));
                let da = self.value(format!("extractvalue {pair_ty} %arg0, 1"));
                let (nlo, nhi) = self.split_fixed_words(bits, &na);
                let (dlo, dhi) = self.split_fixed_words(bits, &da);
                let lo_s = self.slot(&Type::Integer(64, false));
                let hi_s = self.slot(&Type::Integer(64, false));
                self.instruction(format!(
                    "call void @tz_rat_round_unit(ptr {lo_s}, ptr {hi_s}, i64 {nlo}, i64 {nhi}, i64 {dlo}, i64 {dhi}, i32 {bits}, i32 {mode})"
                ));
                let q = self.join_fixed_words(bits, &lo_s, &hi_s);
                let p0 = self.value(format!("insertvalue {pair_ty} undef, i{bits} {q}, 0"));
                self.value(format!("insertvalue {pair_ty} {p0}, i{bits} 1, 1"))
            }
            RationalCheckedAdd | RationalCheckedSub | RationalCheckedMul | RationalCheckedDiv => {
                if instance.builtin == RationalCheckedDiv {
                    let nb = self.value(format!("extractvalue {pair_ty} %arg1, 0"));
                    let is_zero = self.value(format!("icmp eq i{bits} {nb}, 0"));
                    let result = signature.after_arguments(2);
                    self.integer_none_on(&result, &is_zero);
                }
                let op = match instance.builtin {
                    RationalCheckedAdd => 0,
                    RationalCheckedSub => 1,
                    RationalCheckedMul => 2,
                    RationalCheckedDiv => 3,
                    _ => unreachable!(),
                };
                let sym = format!("@tz.rat.op{op}.b{bits}");
                let res_pair = self.value(format!(
                    "call {{ {pair_ty}, i1 }} {sym}({pair_ty} %arg0, {pair_ty} %arg1)"
                ));
                let val = self.value(format!("extractvalue {{ {pair_ty}, i1 }} {res_pair}, 0"));
                let ovf = self.value(format!("extractvalue {{ {pair_ty}, i1 }} {res_pair}, 1"));
                let result = signature.after_arguments(2);
                self.integer_none_on(&result, &ovf);
                self.integer_some(&result, &instance.types[0], &val)
            }
            RationalApproximate => {
                let (mlo, mhi) = self.split_fixed_words(bits, "%arg0");
                let na = self.value(format!("extractvalue {pair_ty} %arg1, 0"));
                let da = self.value(format!("extractvalue {pair_ty} %arg1, 1"));
                let (nlo, nhi) = self.split_fixed_words(bits, &na);
                let (dlo, dhi) = self.split_fixed_words(bits, &da);
                let mut status = String::new();
                let val = self.call_rat_out(bits, |this, onlo, onhi, odlo, odhi| {
                    status = this.value(format!(
                        "call i32 @tz_rat_approximate(ptr {onlo}, ptr {onhi}, ptr {odlo}, ptr {odhi}, i64 {nlo}, i64 {nhi}, i64 {dlo}, i64 {dhi}, i64 {mlo}, i64 {mhi}, i32 {bits})"
                    ));
                });
                let ok = self.value(format!("icmp eq i32 {status}, 0"));
                self.guard(&ok, TrapKind::NumericRuntime);
                val
            }
            RationalScalarOp => {
                // Modes 0..=5 passed as constant i32 %arg2 from `std/Rational.tz`.
                let na = self.value(format!("extractvalue {pair_ty} %arg0, 0"));
                let da = self.value(format!("extractvalue {pair_ty} %arg0, 1"));
                // Check division by zero for mode 4 (`r / i`) and mode 5 (`i / r`).
                let is_m4 = self.value("icmp eq i32 %arg2, 4");
                let i_zero = self.value(format!("icmp eq i{bits} %arg1, 0"));
                let bad4 = self.value(format!("and i1 {is_m4}, {i_zero}"));
                let is_m5 = self.value("icmp eq i32 %arg2, 5");
                let r_zero = self.value(format!("icmp eq i{bits} {na}, 0"));
                let bad5 = self.value(format!("and i1 {is_m5}, {r_zero}"));
                let div_zero = self.value(format!("or i1 {bad4}, {bad5}"));
                let nz = self.value(format!("xor i1 {div_zero}, true"));
                self.guard(&nz, TrapKind::IntegerDivisionByZero);

                // Map mode (0=add, 1=r-i, 2=i-r, 3=mul, 4=r/i, 5=i/r) to `op` and operand order.
                let rev = self.value("icmp eq i32 %arg2, 2");
                let rev5 = self.value("icmp eq i32 %arg2, 5");
                let is_rev = self.value(format!("or i1 {rev}, {rev5}"));
                let sna = self.value(format!("select i1 {is_rev}, i{bits} %arg1, i{bits} {na}"));
                let sda = self.value(format!("select i1 {is_rev}, i{bits} 1, i{bits} {da}"));
                let snb = self.value(format!("select i1 {is_rev}, i{bits} {na}, i{bits} %arg1"));
                let sdb = self.value(format!("select i1 {is_rev}, i{bits} {da}, i{bits} 1"));
                let is_add = self.value("icmp eq i32 %arg2, 0");
                let is_mul = self.value("icmp eq i32 %arg2, 3");
                let is_div = self.value("icmp sge i32 %arg2, 4");
                let op1 = self.value(format!("select i1 {is_add}, i32 0, i32 1"));
                let op2 = self.value(format!("select i1 {is_mul}, i32 2, i32 {op1}"));
                let op_c = self.value(format!("select i1 {is_div}, i32 3, i32 {op2}"));

                let min_val = format!("-{}", 1u128 << (bits - 1));
                let is_min = self.value(format!("icmp eq i{bits} %arg1, {min_val}"));
                let fast_add = self.label();
                let fast_sub = self.label();
                let fast_mul = self.label();
                let fast_div = self.label();
                let dispatch_lbl = self.label();
                let slow_lbl = self.label();
                let merge_lbl = self.label();
                self.branch(&is_min, &slow_lbl, &dispatch_lbl);

                self.begin(&dispatch_lbl);
                let lp0 = self.value(format!("insertvalue {pair_ty} undef, i{bits} {sna}, 0"));
                let lhs_p = self.value(format!("insertvalue {pair_ty} {lp0}, i{bits} {sda}, 1"));
                let rp0 = self.value(format!("insertvalue {pair_ty} undef, i{bits} {snb}, 0"));
                let rhs_p = self.value(format!("insertvalue {pair_ty} {rp0}, i{bits} {sdb}, 1"));
                self.instruction(format!(
                    "switch i32 {op_c}, label %{fast_div} [ i32 0, label %{fast_add} i32 1, label %{fast_sub} i32 2, label %{fast_mul} ]"
                ));

                let mut fast_arms = Vec::with_capacity(4);
                for (op_idx, lbl) in [
                    (0u8, &fast_add),
                    (1u8, &fast_sub),
                    (2u8, &fast_mul),
                    (3u8, &fast_div),
                ] {
                    self.begin(lbl);
                    let (fv, fovf) = self.rational_op_with_overflow(bits, op_idx, &lhs_p, &rhs_p);
                    let end_lbl = self.block.clone();
                    self.jump(&merge_lbl);
                    fast_arms.push((fv, fovf, end_lbl));
                }

                self.begin(&slow_lbl);
                let (s_val, st) = if bits == 64 {
                    let sn_s = self.slot(&Type::I64);
                    let sd_s = self.slot(&Type::I64);
                    let st = self.value(format!(
                        "call i32 @tz_rat64_op(ptr {sn_s}, ptr {sd_s}, i64 {sna}, i64 {sda}, i64 {snb}, i64 {sdb}, i32 {op_c})"
                    ));
                    let rn = self.value(format!("load i64, ptr {sn_s}"));
                    let rd = self.value(format!("load i64, ptr {sd_s}"));
                    let p0 = self.value(format!("insertvalue {pair_ty} undef, i64 {rn}, 0"));
                    let p1 = self.value(format!("insertvalue {pair_ty} {p0}, i64 {rd}, 1"));
                    (p1, st)
                } else {
                    let (alo, ahi) = self.split_fixed_words(128, &sna);
                    let (dalo, dahi) = self.split_fixed_words(128, &sda);
                    let (blo, bhi) = self.split_fixed_words(128, &snb);
                    let (dblo, dbhi) = self.split_fixed_words(128, &sdb);
                    let mut st_v = String::new();
                    let v = self.call_rat_out(128, |this, nlo, nhi, dlo, dhi| {
                        st_v = this.value(format!(
                            "call i32 @tz_rat128_op(ptr {nlo}, ptr {nhi}, ptr {dlo}, ptr {dhi}, i64 {alo}, i64 {ahi}, i64 {dalo}, i64 {dahi}, i64 {blo}, i64 {bhi}, i64 {dblo}, i64 {dbhi}, i32 {op_c})"
                        ));
                    });
                    (v, st_v)
                };
                let s_ovf = self.value(format!("icmp ne i32 {st}, 0"));
                let slow_end = self.block.clone();
                self.jump(&merge_lbl);

                self.begin(&merge_lbl);
                let mut val_phi = format!("phi {pair_ty} ");
                let mut ovf_phi = String::from("phi i1 ");
                for (fv, fovf, lbl) in &fast_arms {
                    let _ = write!(val_phi, "[ {fv}, %{lbl} ], ");
                    let _ = write!(ovf_phi, "[ {fovf}, %{lbl} ], ");
                }
                let _ = write!(val_phi, "[ {s_val}, %{slow_end} ]");
                let _ = write!(ovf_phi, "[ {s_ovf}, %{slow_end} ]");
                let val = self.value(val_phi);
                let ovf = self.value(ovf_phi);
                let ok = self.value(format!("xor i1 {ovf}, true"));
                self.guard(&ok, TrapKind::RationalOverflow);
                val
            }
            _ => unreachable!("Rational builtin handled"),
        }
    }

    pub(super) fn split_fixed_words(&mut self, bits: u16, value: &str) -> (String, String) {
        if bits == 64 {
            (value.to_owned(), "0".to_owned())
        } else {
            let lo = self.value(format!("trunc i128 {value} to i64"));
            let shifted = self.value(format!("lshr i128 {value}, 64"));
            let hi = self.value(format!("trunc i128 {shifted} to i64"));
            (lo, hi)
        }
    }

    pub(super) fn join_fixed_words(&mut self, bits: u16, lo_slot: &str, hi_slot: &str) -> String {
        let lo64 = self.value(format!("load i64, ptr {lo_slot}"));
        if bits == 64 {
            lo64
        } else {
            let hi64 = self.value(format!("load i64, ptr {hi_slot}"));
            let lo = self.value(format!("zext i64 {lo64} to i128"));
            let hi_ext = self.value(format!("zext i64 {hi64} to i128"));
            let hi = self.value(format!("shl i128 {hi_ext}, 64"));
            self.value(format!("or i128 {hi}, {lo}"))
        }
    }

    pub(super) fn fixed_mul_with_overflow(
        &mut self,
        bits: u16,
        scale: u8,
        lhs: &str,
        rhs: &str,
    ) -> (String, String) {
        if scale == 0 {
            return self.checked_integer_arithmetic(bits, true, "mul", lhs, rhs);
        }
        if bits == 64 {
            let pair = self.value(format!(
                "call {{ i64, i1 }} @tz.fix64.mul.s{scale}(i64 {lhs}, i64 {rhs})"
            ));
            let res = self.value(format!("extractvalue {{ i64, i1 }} {pair}, 0"));
            let ovf = self.value(format!("extractvalue {{ i64, i1 }} {pair}, 1"));
            return (res, ovf);
        }
        let (alo, ahi) = self.split_fixed_words(128, lhs);
        let (blo, bhi) = self.split_fixed_words(128, rhs);
        let lo_slot = self.slot(&Type::Integer(64, false));
        let hi_slot = self.slot(&Type::Integer(64, false));
        let status = self.value(format!(
            "call i32 @tz_fix128_mul_mode(ptr {lo_slot}, ptr {hi_slot}, i64 {alo}, i64 {ahi}, i64 {blo}, i64 {bhi}, i32 {scale}, i32 0)"
        ));
        let res = self.join_fixed_words(128, &lo_slot, &hi_slot);
        let ovf = self.value(format!("icmp ne i32 {status}, 0"));
        (res, ovf)
    }

    pub(super) fn fixed_div_with_overflow(
        &mut self,
        bits: u16,
        scale: u8,
        lhs: &str,
        rhs: &str,
    ) -> (String, String) {
        let non_zero = self.value(format!("icmp ne i{bits} {rhs}, 0"));
        self.guard(&non_zero, TrapKind::IntegerDivisionByZero);
        if bits == 64 {
            let st_slot = self.slot(&Type::Integer(32, true));
            let res = self.value(format!(
                "call i64 @tz_fix64_div_mode(i64 {lhs}, i64 {rhs}, i32 {scale}, i32 0, ptr {st_slot})"
            ));
            let status = self.value(format!("load i32, ptr {st_slot}"));
            let ovf = self.value(format!("icmp ne i32 {status}, 0"));
            return (res, ovf);
        }
        let (alo, ahi) = self.split_fixed_words(128, lhs);
        let (blo, bhi) = self.split_fixed_words(128, rhs);
        let lo_slot = self.slot(&Type::Integer(64, false));
        let hi_slot = self.slot(&Type::Integer(64, false));
        let status = self.value(format!(
            "call i32 @tz_fix128_div_mode(ptr {lo_slot}, ptr {hi_slot}, i64 {alo}, i64 {ahi}, i64 {blo}, i64 {bhi}, i32 {scale}, i32 0)"
        ));
        let res = self.join_fixed_words(128, &lo_slot, &hi_slot);
        let ovf = self.value(format!("icmp ne i32 {status}, 0"));
        (res, ovf)
    }

    fn binary(&mut self, operator: BinaryOp, left: &TypedExpr, right: &TypedExpr) -> String {
        use BinaryOp::*;
        if left.ty.is_string() {
            if operator == Add {
                if let (Some(mut a), Some(b)) = (
                    frame::literal_concat(left, self.module),
                    frame::literal_concat(right, self.module),
                ) {
                    frame::append_literal(&mut a, b);
                    return self.expression(&TypedExpr {
                        kind: TypedExprKind::String(a),
                        ty: left.ty.clone(),
                        span: self.current_span,
                    });
                }
            }
            let left_borrowed = matches!(left.kind, TypedExprKind::ReferenceOperand(_));
            let right_borrowed = matches!(right.kind, TypedExprKind::ReferenceOperand(_));
            let take_left = operator == Add && !left_borrowed;
            let take_right = operator == Add && !right_borrowed;
            // Concatenation reads both operands and then destroys owned ones; borrowed reference
            // operands (`ReferenceOperand`) are read in place and never appended into or freed (A40).
            let (lhs, left_frames) = if take_left {
                self.take_operand(left)
            } else {
                self.read_operand(left)
            };
            let (rhs, right_frames) = if take_right {
                self.take_operand(right)
            } else {
                self.read_operand(right)
            };
            let ty = self.ty(&left.ty);
            let runtime = &ty[1..];
            let result = match operator {
                Add => {
                    let operation = if take_left && left_frames.is_empty() {
                        "append"
                    } else {
                        "concat"
                    };
                    self.value(format!(
                        "call {ty} @{runtime}.{operation}({ty} {lhs}, {ty} {rhs})"
                    ))
                }
                Equal | NotEqual => {
                    self.value(format!("call i1 @{runtime}.equal({ty} {lhs}, {ty} {rhs})"))
                }
                Less | LessEqual | Greater | GreaterEqual => {
                    let order = self.value(format!(
                        "call i32 @{runtime}.compare({ty} {lhs}, {ty} {rhs})"
                    ));
                    let predicate = match operator {
                        Less => "slt",
                        LessEqual => "sle",
                        Greater => "sgt",
                        GreaterEqual => "sge",
                        _ => unreachable!(),
                    };
                    self.value(format!("icmp {predicate} i32 {order}, 0"))
                }
                _ => unreachable!("string operator checked"),
            };
            if take_left {
                if left_frames.is_empty() {
                    self.forget_temporary(&lhs);
                } else {
                    self.drop_framed(&left.ty, &lhs, &left_frames);
                }
            } else {
                self.release_operand(left, &lhs, &left_frames);
            }
            if take_right {
                self.drop_framed(&right.ty, &rhs, &right_frames);
            } else {
                self.release_operand(right, &rhs, &right_frames);
            }
            return if operator == NotEqual {
                self.value(format!("xor i1 {result}, 1"))
            } else {
                result
            };
        }
        let lhs = self.expression(left);
        let mut rhs = self.expression(right);
        if let Type::Simd(vector) = left.ty {
            return self.simd_binary(operator, vector, &lhs, &rhs);
        }
        if operator == Power {
            let span = self.current_span;
            let anchor = self.overflow_anchor(span, left.span.end, right.span.start, "**");
            return self.power(&left.ty, &lhs, &rhs, false, anchor);
        }
        let ty = self.ty(&left.ty);
        if matches!(left.ty, Type::Binary(16)) && self.globals.f16.arithmetic() {
            return self.half_binary(operator, &lhs, &rhs);
        }
        if let Type::Rational(bits) = left.ty {
            match operator {
                Add | Subtract | Multiply | Divide | Remainder => {
                    let op = match operator {
                        Add => 0,
                        Subtract => 1,
                        Multiply => 2,
                        Divide => 3,
                        Remainder => 4,
                        _ => unreachable!(),
                    };
                    let (val, ovf) = self.rational_op_with_overflow(bits, op, &lhs, &rhs);
                    let ok = self.value(format!("xor i1 {ovf}, true"));
                    self.guard(&ok, TrapKind::RationalOverflow);
                    return val;
                }
                Equal | NotEqual | Less | LessEqual | Greater | GreaterEqual => {
                    let pred = match operator {
                        Equal => "eq",
                        NotEqual => "ne",
                        Less => "slt",
                        LessEqual => "sle",
                        Greater => "sgt",
                        _ => "sge",
                    };
                    let pair_ty = format!("{{ i{bits}, i{bits} }}");
                    let na = self.value(format!("extractvalue {pair_ty} {lhs}, 0"));
                    let da = self.value(format!("extractvalue {pair_ty} {lhs}, 1"));
                    let nb = self.value(format!("extractvalue {pair_ty} {rhs}, 0"));
                    let db = self.value(format!("extractvalue {pair_ty} {rhs}, 1"));
                    if bits == 64 {
                        let na128 = self.value(format!("sext i64 {na} to i128"));
                        let da128 = self.value(format!("sext i64 {da} to i128"));
                        let nb128 = self.value(format!("sext i64 {nb} to i128"));
                        let db128 = self.value(format!("sext i64 {db} to i128"));
                        let p1 = self.value(format!("mul nsw i128 {na128}, {db128}"));
                        let p2 = self.value(format!("mul nsw i128 {nb128}, {da128}"));
                        return self.value(format!("icmp {pred} i128 {p1}, {p2}"));
                    }
                    let (alo, ahi) = self.split_fixed_words(128, &na);
                    let (dalo, dahi) = self.split_fixed_words(128, &da);
                    let (blo, bhi) = self.split_fixed_words(128, &nb);
                    let (dblo, dbhi) = self.split_fixed_words(128, &db);
                    let cmp = self.value(format!(
                        "call i32 @tz_rat128_cmp(i64 {alo}, i64 {ahi}, i64 {dalo}, i64 {dahi}, i64 {blo}, i64 {bhi}, i64 {dblo}, i64 {dbhi})"
                    ));
                    return self.value(format!("icmp {pred} i32 {cmp}, 0"));
                }
                _ => unreachable!("rational operator checked"),
            }
        }
        if let Type::FixedPoint(bits, ref scale_ty) = left.ty {
            let Type::Length(scale) = **scale_ty else {
                unreachable!("specialization substitutes fixed-point scale");
            };
            let scale = scale as u8;
            let span = self.current_span;
            match operator {
                Add | Subtract => {
                    let (op, sym, insn) = if operator == Add {
                        (overflow::Operation::Add, "+", "add")
                    } else {
                        (overflow::Operation::Subtract, "-", "sub")
                    };
                    let anchor = self.overflow_anchor(span, left.span.end, right.span.start, sym);
                    self.overflow_check(op, &left.ty, span, anchor, &lhs, &rhs);
                    return self.value(format!("{insn} i{bits} {lhs}, {rhs}"));
                }
                Multiply => {
                    let anchor = self.overflow_anchor(span, left.span.end, right.span.start, "*");
                    let (res, ovf) = self.fixed_mul_with_overflow(bits, scale, &lhs, &rhs);
                    self.overflow_flag(overflow::Operation::Multiply, &left.ty, span, anchor, &ovf);
                    return res;
                }
                Divide => {
                    let anchor = self.overflow_anchor(span, left.span.end, right.span.start, "/");
                    let (res, ovf) = self.fixed_div_with_overflow(bits, scale, &lhs, &rhs);
                    self.overflow_flag(overflow::Operation::Divide, &left.ty, span, anchor, &ovf);
                    return res;
                }
                Remainder => {
                    let mut valid = self.value(format!("icmp ne i{bits} {rhs}, 0"));
                    let trap_info = self.globals.traps.is_some();
                    if trap_info {
                        self.guard(&valid, TrapKind::IntegerDivisionByZero);
                    }
                    let minimum =
                        self.value(format!("icmp eq i{bits} {lhs}, {}", 1u128 << (bits - 1)));
                    let negative_one = self.value(format!("icmp eq i{bits} {rhs}, -1"));
                    let overflow = self.value(format!("and i1 {minimum}, {negative_one}"));
                    let no_overflow = self.value(format!("xor i1 {overflow}, 1"));
                    if trap_info {
                        self.guard(&no_overflow, TrapKind::IntegerDivisionOverflow);
                    } else {
                        valid = self.value(format!("and i1 {valid}, {no_overflow}"));
                    }
                    if !trap_info {
                        self.guard(&valid, TrapKind::IntegerDivisionByZero);
                    }
                    return self.value(format!("srem i{bits} {lhs}, {rhs}"));
                }
                Equal | NotEqual | Less | LessEqual | Greater | GreaterEqual => {
                    let pred = match operator {
                        Equal => "eq",
                        NotEqual => "ne",
                        Less => "slt",
                        LessEqual => "sle",
                        Greater => "sgt",
                        _ => "sge",
                    };
                    return self.value(format!("icmp {pred} i{bits} {lhs}, {rhs}"));
                }
                _ => unreachable!("fixed-point operator checked"),
            }
        }
        if let Type::Decimal(bits @ (32 | 64)) = left.ty {
            if matches!(operator, Add | Subtract | Multiply | Divide) {
                if bits == 64 && matches!(operator, Add | Subtract) {
                    let helper = if operator == Add {
                        "@tz.bid64.add"
                    } else {
                        "@tz.bid64.sub"
                    };
                    return self.value(format!("call i64 {helper}(i64 {lhs}, i64 {rhs})"));
                }
                let name = match operator {
                    Add => "add",
                    Subtract => "sub",
                    Multiply => "mul",
                    _ => "div",
                };
                return self.value(format!(
                    "call i{bits} @tz_bid{bits}_{name}(i{bits} {lhs}, i{bits} {rhs})"
                ));
            }
            let order = if bits == 64 {
                self.value(format!("call i32 @tz.bid64.cmp(i64 {lhs}, i64 {rhs})"))
            } else {
                self.value(format!("call i32 @tz_bid32_cmp(i32 {lhs}, i32 {rhs})"))
            };
            let (predicate, value) = match operator {
                Equal => ("eq", 0),
                NotEqual => ("ne", 0),
                Less => ("slt", 0),
                LessEqual => ("sle", 0),
                Greater => ("eq", 1),
                GreaterEqual => ("ule", 1),
                _ => unreachable!("decimal operator checked"),
            };
            return self.value(format!("icmp {predicate} i32 {order}, {value}"));
        }
        if matches!(left.ty, Type::Decimal(_) | Type::Binary(16 | 128)) {
            let a = self.spill(&left.ty, &lhs);
            let b = self.spill(&right.ty, &rhs);
            let kind = numeric_kind(&left.ty);
            if matches!(operator, Add | Subtract | Multiply | Divide) {
                let op = match operator {
                    Add => 0,
                    Subtract => 1,
                    Multiply => 2,
                    _ => 3,
                };
                let output = self.slot(&left.ty);
                self.instruction(format!(
                    "call void @tz_soft_op(ptr {output}, ptr {a}, ptr {b}, i32 {kind}, i32 {op})"
                ));
                return self.value(format!("load {ty}, ptr {output}"));
            }
            let order = self.value(format!(
                "call i32 @tz_soft_cmp(ptr {a}, ptr {b}, i32 {kind})"
            ));
            let (predicate, value) = match operator {
                Equal => ("eq", 0),
                NotEqual => ("ne", 0),
                Less => ("slt", 0),
                LessEqual => ("sle", 0),
                Greater => ("eq", 1),
                GreaterEqual => ("ule", 1),
                _ => unreachable!("software float operator checked"),
            };
            return self.value(format!("icmp {predicate} i32 {order}, {value}"));
        }
        if matches!(operator, Divide | Remainder) && left.ty.is_integer() {
            let mut valid = self.value(format!("icmp ne {ty} {rhs}, 0"));
            let trap_info = self.globals.traps.is_some();
            if trap_info {
                self.guard(&valid, TrapKind::IntegerDivisionByZero);
            }
            if let Type::Integer(bits, true) = left.ty {
                let minimum = self.value(format!("icmp eq {ty} {lhs}, {}", 1u128 << (bits - 1)));
                let negative_one = self.value(format!("icmp eq {ty} {rhs}, -1"));
                let overflow = self.value(format!("and i1 {minimum}, {negative_one}"));
                let no_overflow = self.value(format!("xor i1 {overflow}, 1"));
                if trap_info {
                    self.guard(&no_overflow, TrapKind::IntegerDivisionOverflow);
                } else {
                    valid = self.value(format!("and i1 {valid}, {no_overflow}"));
                }
            }
            if !trap_info {
                self.guard(&valid, TrapKind::IntegerDivisionByZero);
            }
        }
        if matches!(operator, ShiftLeft | ShiftRight | ShiftRightUnsigned) {
            let Type::Integer(bits, _) = left.ty else {
                unreachable!()
            };
            rhs = self.value(format!("and {ty} {rhs}, {}", bits - 1));
        }
        let unsigned = matches!(
            left.ty,
            Type::Integer(_, false) | Type::Char | Type::Utf8Char
        );
        let instruction = if left.ty.is_float() {
            match operator {
                Add => "fadd",
                Subtract => "fsub",
                Multiply => "fmul",
                Divide => "fdiv",
                Equal => "fcmp oeq",
                NotEqual => "fcmp une",
                Less => "fcmp olt",
                LessEqual => "fcmp ole",
                Greater => "fcmp ogt",
                GreaterEqual => "fcmp oge",
                _ => unreachable!("float operator checked"),
            }
        } else {
            match operator {
                Add => "add",
                Subtract => "sub",
                Multiply => "mul",
                Divide => {
                    if unsigned {
                        "udiv"
                    } else {
                        "sdiv"
                    }
                }
                Remainder => {
                    if unsigned {
                        "urem"
                    } else {
                        "srem"
                    }
                }
                Equal => "icmp eq",
                NotEqual => "icmp ne",
                Less => {
                    if unsigned {
                        "icmp ult"
                    } else {
                        "icmp slt"
                    }
                }
                LessEqual => {
                    if unsigned {
                        "icmp ule"
                    } else {
                        "icmp sle"
                    }
                }
                Greater => {
                    if unsigned {
                        "icmp ugt"
                    } else {
                        "icmp sgt"
                    }
                }
                GreaterEqual => {
                    if unsigned {
                        "icmp uge"
                    } else {
                        "icmp sge"
                    }
                }
                BitAnd => "and",
                BitOr => "or",
                BitXor => "xor",
                ShiftLeft => "shl",
                ShiftRight => {
                    if unsigned {
                        "lshr"
                    } else {
                        "ashr"
                    }
                }
                ShiftRightUnsigned => "lshr",
                _ => unreachable!("operator checked or handled separately"),
            }
        };
        if matches!(operator, Add | Subtract | Multiply) && left.ty.is_integer() {
            let proven = self.ranges_proven(operator, left, right);
            let (operation, symbol) = match operator {
                Add => (overflow::Operation::Add, "+"),
                Subtract => (overflow::Operation::Subtract, "-"),
                _ => (overflow::Operation::Multiply, "*"),
            };
            let span = self.current_span;
            let anchor = self.overflow_anchor(span, left.span.end, right.span.start, symbol);
            if !proven {
                self.overflow_check(operation, &left.ty, span, anchor, &lhs, &rhs);
            }
        }
        let words = if matches!(operator, Add | Subtract | Multiply) && !left.ty.is_float() {
            self.arithmetic_flags(operator, left, right, &lhs, &rhs)
        } else {
            ""
        };
        self.value(format!(
            "{instruction} {words}{} {lhs}, {rhs}",
            self.ty(&left.ty)
        ))
    }
}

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

fn export_wrapper(function: &CheckedFunction, module: &CheckedModule) -> String {
    named_wrapper(function, module, &format!("tz_{}", function.name))
}

/// The C-ABI wrapper `symbol` of a function with scalar parameters and result.
fn named_wrapper(function: &CheckedFunction, module: &CheckedModule, symbol: &str) -> String {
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
        "  %result = call {} @tz.fn.{}({})",
        llvm_type(result, module),
        function.qualified_name(),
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
        Builtin::GpuOpen
        | Builtin::GpuFeatures
        | Builtin::GpuRun
        | Builtin::GpuSelect
        | Builtin::GpuSelectOp
        | Builtin::GpuRunMap2
        | Builtin::GpuRunReduce
        | Builtin::GpuRunMatmul
        | Builtin::GpuLast => gpu_host::emit(instance, module, intrinsics, globals, &symbol),
        Builtin::DomainRun | Builtin::DomainMessage => {
            emit_typed_builtin(instance, ty, module, intrinsics, globals)
        }
        Builtin::Hash
        | Builtin::HashMix
        | Builtin::DisplayQuoted
        | Builtin::SeqNext
        | Builtin::OwnedDrop
        | Builtin::Ignore
        | Builtin::BenchConsume
        | Builtin::Not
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
        | Builtin::NetWrite
        | Builtin::NetClose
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
        Builtin::ArenaNextId => format!(
            "@tz.arena.next_id = internal global i64 0, align 8\n\n\
             define internal i64 {symbol}() nounwind {{\n\
             entry:\n  %previous = atomicrmw add ptr @tz.arena.next_id, i64 1 monotonic, align 8\n  \
             %id = add i64 %previous, 1\n  %valid = icmp sgt i64 %id, 0\n  \
             br i1 %valid, label %done, label %exhausted\n\
             exhausted:\n  call void @llvm.trap()\n  unreachable\n\
             done:\n  ret i64 %id\n}}\n\n"
        ),
        // The generated tables live in `unicode.ll`, which `emit_target` appends on use (D09).
        Builtin::UnicodeTableLength => format!(
            "define internal i64 {symbol}(i64 %table) nounwind alwaysinline {{\nentry:\n  %r = call i64 @tz.unicode.length(i64 %table)\n  ret i64 %r\n}}\n\n"
        ),
        Builtin::UnicodeTableEntry => format!(
            "define internal i64 {symbol}(i64 %table, i64 %index) nounwind alwaysinline {{\nentry:\n  %r = call i64 @tz.unicode.entry(i64 %table, i64 %index)\n  ret i64 %r\n}}\n\n"
        ),
        Builtin::DebugPrintString => {
            let mut write = String::new();
            let import = if wasm && debug_output {
                "declare void @tsuzuri_debug_write(ptr, i64) \"wasm-import-module\"=\"tsuzuri_debug\" \"wasm-import-name\"=\"write\"\n"
            } else {
                ""
            };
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
        Builtin::StringToCodeUnits
        | Builtin::StringFromCodeUnits
        | Builtin::Utf8StringToBytes
        | Builtin::Utf8StringFromBytes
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
        | Builtin::ArraySwapIn
        | Builtin::ArraySplitAtMut
        | Builtin::FixedArrayInit
        | Builtin::ListCons
        | Builtin::ListTail => emit_typed_builtin(instance, ty, module, intrinsics, globals),
        Builtin::ArrayConcat
        | Builtin::ArrayToList
        | Builtin::ArraySortBy
        | Builtin::ListMap
        | Builtin::ListMapRef
        | Builtin::ListReverse
        | Builtin::ListToArray
        | Builtin::ListFoldRef => emit_typed_builtin(instance, ty, module, intrinsics, globals),
        builtin if builtin.name().starts_with("Int.") => {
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
        Builtin::Display | Builtin::ToString => emit_display(instance, module),
        Builtin::Parse => emit_parse(instance, ty, module, globals.strings),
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
        Builtin::Assert | Builtin::ContractRequires | Builtin::ContractEnsures => format!(
            "define internal i8 @tz.builtin.{name}(i1 %x) nounwind {{\n\
             entry:\n  br i1 %x, label %ok, label %fail\n\
             fail:\n  call void @llvm.trap()\n  unreachable\n\
             ok:\n  ret i8 0\n}}\n\n"
        ),
        Builtin::CloneString
        | Builtin::CloneUtf8String
        | Builtin::StringFromUtf8
        | Builtin::Utf8StringFromString
        | Builtin::StringIsWellFormed
        | Builtin::StringToWellFormed => {
            let (input, runtime) = match builtin {
                Builtin::CloneString => ("%tz.string", "tz.string.new"),
                Builtin::CloneUtf8String => ("%tz.utf8string", "tz.utf8string.new"),
                Builtin::StringFromUtf8 => ("%tz.utf8string", "tz.string.from_utf8"),
                Builtin::Utf8StringFromString => ("%tz.string", "tz.utf8string.from_string"),
                Builtin::StringIsWellFormed => ("%tz.string", "tz.string.is_well_formed"),
                Builtin::StringToWellFormed => ("%tz.string", "tz.string.to_well_formed"),
                _ => unreachable!(),
            };
            format!(
                "define internal {result} {symbol}(ptr %x) nounwind {{\n\
                 entry:\n  %s = load {input}, ptr %x\n\
                 %p = extractvalue {input} %s, 0\n  %n = extractvalue {input} %s, 1\n\
                 %r = call {result} @{runtime}(ptr %p, i64 %n)\n  ret {result} %r\n}}\n\n"
            )
        }
        Builtin::Sqrt | Builtin::Floor | Builtin::Ceil | Builtin::Abs => {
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
    let (id, function) = module.functions.iter().enumerate().find(|(_, function)| {
        matches!(&function.body.kind, TypedExprKind::Call(callee, _)
            if matches!(&callee.kind, TypedExprKind::Function(FunctionRef::Builtin(found)) if serves(found)))
    }).expect("a builtin has its checked function wrapper");
    let mut builtins = Builtins::new();
    let separate = shared_globals.traps.is_none();
    let mut local_globals = Globals {
        wasm: shared_globals.wasm,
        memory64: shared_globals.memory64,
        f16: shared_globals.f16,
        range_flags: shared_globals.range_flags,
        strings: shared_globals.strings,
        spawns: shared_globals.spawns,
        scheduler: shared_globals.scheduler,
        waits: shared_globals.waits,
        tzroutine: shared_globals.tzroutine,
        blocking_externs: shared_globals.blocking_externs,
        user_drops: std::rc::Rc::clone(&shared_globals.user_drops),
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
    let mut specializations = Specializations::new(module);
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
        emitter.domain_run(instance, ty)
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
            | Builtin::NetWrite
            | Builtin::NetClose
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
            | Builtin::Utf8StringDecodeAt
            | Builtin::StringCompare
            | Builtin::Utf8StringCompare
    ) {
        emitter.string_buffer_builtin(instance, ty)
    } else if instance.builtin.name().starts_with("Int.") {
        emitter.integer_builtin(instance, ty)
    } else if instance.builtin.name().starts_with("Fixed.") {
        emitter.fixed_builtin(instance, ty)
    } else if instance.builtin.name().starts_with("Rational.") {
        emitter.rational_builtin(instance, ty)
    } else if instance.builtin.name().starts_with("Vec.") {
        emitter.vector_builtin(instance, ty)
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
        shared_globals
            .recursive_types
            .append(&mut local_globals.recursive_types);
        shared_globals
            .shared_types
            .append(&mut local_globals.shared_types);
        shared_globals
            .anchor_types
            .append(&mut local_globals.anchor_types);
        shared_globals.objc = std::mem::take(&mut local_globals.objc);
        shared_globals
            .com
            .merge_from(std::mem::take(&mut local_globals.com));
    }
    definition
}

impl FunctionEmitter<'_, '_> {
    fn sequence_next(&mut self, ty: &Type) -> String {
        let Type::Function(parameters, _) = ty else {
            unreachable!("builtin function type");
        };
        let sequence = &parameters[0];
        let Type::Record(id, arguments) = sequence else {
            unreachable!("validated sequence representation");
        };
        let fields = self.module.types().record_fields(*id, arguments);
        let head_type = &fields[0];
        let step_type = &fields[1];
        let result_type = ty.after_arguments(1);
        let callback_type = Type::function(vec![Type::Unit], result_type.clone());
        let result_slot = self.slot(&result_type);
        let head = self.value(format!("extractvalue {} %arg0, 0", self.ty(sequence)));
        let step = self.value(format!("extractvalue {} %arg0, 1", self.ty(sequence)));
        // The remainder of a finished sequence is `Seq.empty`, and an exhausted result holds
        // `None`. Both are built rather than zeroed, because a layout may encode `None` in
        // bytes other than zero (PM01).
        let none_head = self.nullary_value(head_type, "None");
        let none_step = self.nullary_value(step_type, "None");
        let sequence_ty = self.ty(sequence);
        let empty_sequence = self.value(format!(
            "insertvalue {sequence_ty} zeroinitializer, {} {none_head}, 0",
            self.ty(head_type)
        ));
        let empty_sequence = self.value(format!(
            "insertvalue {sequence_ty} {empty_sequence}, {} {none_step}, 1",
            self.ty(step_type)
        ));
        let tag = self.tag_value(head_type, &head);
        let has_head = self.value(format!("icmp eq i32 {tag}, 1"));
        let ready = self.label();
        let deferred = self.label();
        let invoke = self.label();
        let empty = self.label();
        let done = self.label();
        self.branch(&has_head, &ready, &deferred);
        self.begin(&ready);
        self.drop_value(step_type, &step);
        let result = self.value(format!(
            "insertvalue {} zeroinitializer, {sequence_ty} {empty_sequence}, 0",
            self.ty(&result_type)
        ));
        let result = self.value(format!(
            "insertvalue {} {result}, {} {head}, 1",
            self.ty(&result_type),
            self.ty(head_type)
        ));
        self.instruction(format!(
            "store {} {result}, ptr {result_slot}",
            self.ty(&result_type)
        ));
        self.jump(&done);
        self.begin(&deferred);
        self.drop_value(head_type, &head);
        let tag = self.tag_value(step_type, &step);
        let has_step = self.value(format!("icmp eq i32 {tag}, 1"));
        self.branch(&has_step, &invoke, &empty);
        self.begin(&invoke);
        let callback = self.payload_value(step_type, &step, &callback_type);
        let result = self
            .apply_value(&callback, &callback_type, Some((&Type::Unit, "0")), false)
            .0;
        self.instruction(format!(
            "store {} {result}, ptr {result_slot}",
            self.ty(&result_type)
        ));
        self.jump(&done);
        self.begin(&empty);
        let result = self.value(format!(
            "insertvalue {} zeroinitializer, {sequence_ty} {empty_sequence}, 0",
            self.ty(&result_type)
        ));
        let result = self.value(format!(
            "insertvalue {} {result}, {} {none_head}, 1",
            self.ty(&result_type),
            self.ty(head_type)
        ));
        self.instruction(format!(
            "store {} {result}, ptr {result_slot}",
            self.ty(&result_type)
        ));
        self.jump(&done);
        self.begin(&done);
        self.value(format!("load {}, ptr {result_slot}", self.ty(&result_type)))
    }

    fn integer_builtin(&mut self, instance: &BuiltinInstance, signature: &Type) -> String {
        use Builtin::*;
        let Type::Integer(bits, signed) = instance.types[0] else {
            unreachable!("integer constraints checked")
        };
        let ty = format!("i{bits}");
        let order = if signed { "s" } else { "u" };
        match instance.builtin {
            IntMin | IntMax => {
                let operation = if instance.builtin == IntMin {
                    "min"
                } else {
                    "max"
                };
                let name = format!("@llvm.{order}{operation}.{ty}");
                self.intrinsics
                    .insert(format!("declare {ty} {name}({ty}, {ty})"));
                self.value(format!("call {ty} {name}({ty} %arg0, {ty} %arg1)"))
            }
            IntClamp => {
                let valid = self.value(format!("icmp {order}le {ty} %arg1, %arg2"));
                self.guard(&valid, TrapKind::NumericRuntime);
                let low = self.value(format!("icmp {order}lt {ty} %arg0, %arg1"));
                let value = self.value(format!("select i1 {low}, {ty} %arg1, {ty} %arg0"));
                let high = self.value(format!("icmp {order}gt {ty} {value}, %arg2"));
                self.value(format!("select i1 {high}, {ty} %arg2, {ty} {value}"))
            }
            IntAbs | IntUnsignedAbs => {
                let negative = self.value(format!("icmp slt {ty} %arg0, 0"));
                let negated = self.value(format!("sub {ty} 0, %arg0"));
                self.value(format!("select i1 {negative}, {ty} {negated}, {ty} %arg0"))
            }
            IntAbsDiff => {
                let order = self.value(format!("icmp {order}lt {ty} %arg0, %arg1"));
                let left = self.value(format!("sub {ty} %arg1, %arg0"));
                let right = self.value(format!("sub {ty} %arg0, %arg1"));
                self.value(format!("select i1 {order}, {ty} {left}, {ty} {right}"))
            }
            IntCountOnes | IntLeadingZeros | IntTrailingZeros => {
                let operation = match instance.builtin {
                    IntCountOnes => "ctpop",
                    IntLeadingZeros => "ctlz",
                    _ => "cttz",
                };
                let name = format!("@llvm.{operation}.{ty}");
                let zero = instance.builtin != IntCountOnes;
                self.intrinsics.insert(format!(
                    "declare {ty} {name}({ty}{})",
                    if zero { ", i1" } else { "" }
                ));
                let value = self.value(format!(
                    "call {ty} {name}({ty} %arg0{})",
                    if zero { ", i1 false" } else { "" }
                ));
                if bits == 64 {
                    value
                } else {
                    self.value(format!(
                        "{} {ty} {value} to i64",
                        if bits < 64 { "zext" } else { "trunc" }
                    ))
                }
            }
            IntRotateLeft | IntRotateRight => {
                let amount = self.value(format!("and i64 %arg1, {}", bits - 1));
                let amount = if bits == 64 {
                    amount
                } else {
                    self.value(format!(
                        "{} i64 {amount} to {ty}",
                        if bits < 64 { "trunc" } else { "zext" }
                    ))
                };
                let operation = if instance.builtin == IntRotateLeft {
                    "fshl"
                } else {
                    "fshr"
                };
                let name = format!("@llvm.{operation}.{ty}");
                self.intrinsics
                    .insert(format!("declare {ty} {name}({ty}, {ty}, {ty})"));
                self.value(format!(
                    "call {ty} {name}({ty} %arg0, {ty} %arg0, {ty} {amount})"
                ))
            }
            IntSwapBytes if bits == 8 => "%arg0".into(),
            IntSwapBytes | IntReverseBits => {
                let operation = if instance.builtin == IntSwapBytes {
                    "bswap"
                } else {
                    "bitreverse"
                };
                let name = format!("@llvm.{operation}.{ty}");
                self.intrinsics.insert(format!("declare {ty} {name}({ty})"));
                self.value(format!("call {ty} {name}({ty} %arg0)"))
            }
            IntIsPowerOfTwo => {
                let nonzero = self.value(format!("icmp ne {ty} %arg0, 0"));
                let previous = self.value(format!("sub {ty} %arg0, 1"));
                let common = self.value(format!("and {ty} %arg0, {previous}"));
                let single = self.value(format!("icmp eq {ty} {common}, 0"));
                self.value(format!("and i1 {nonzero}, {single}"))
            }
            IntWideningMul => {
                let result = self.ty(&signature.after_arguments(2));
                let extension = if signed { "sext" } else { "zext" };
                let left = self.value(format!("{extension} {ty} %arg0 to {result}"));
                let right = self.value(format!("{extension} {ty} %arg1 to {result}"));
                self.value(format!("mul {result} {left}, {right}"))
            }
            IntSaturatingAdd | IntSaturatingSub => {
                let operation = if instance.builtin == IntSaturatingAdd {
                    "add"
                } else {
                    "sub"
                };
                let name = format!("@llvm.{order}{operation}.sat.{ty}");
                self.intrinsics
                    .insert(format!("declare {ty} {name}({ty}, {ty})"));
                self.value(format!("call {ty} {name}({ty} %arg0, {ty} %arg1)"))
            }
            IntCheckedAdd | IntCheckedSub | IntCheckedMul | IntSaturatingMul | IntCheckedNeg => {
                let operation = match instance.builtin {
                    IntCheckedAdd => "add",
                    IntCheckedSub | IntCheckedNeg => "sub",
                    _ => "mul",
                };
                let (left, right) = if instance.builtin == IntCheckedNeg {
                    ("0", "%arg0")
                } else {
                    ("%arg0", "%arg1")
                };
                let (value, overflow) =
                    self.checked_integer_arithmetic(bits, signed, operation, left, right);
                if instance.builtin == IntSaturatingMul {
                    let maximum = if signed {
                        (1u128 << (bits - 1)) - 1
                    } else {
                        u128::MAX >> (128 - bits)
                    };
                    let limit = if signed {
                        let signs = self.value(format!("xor {ty} {left}, {right}"));
                        let negative = self.value(format!("icmp slt {ty} {signs}, 0"));
                        self.value(format!(
                            "select i1 {negative}, {ty} {}, {ty} {maximum}",
                            1u128 << (bits - 1)
                        ))
                    } else {
                        maximum.to_string()
                    };
                    self.value(format!("select i1 {overflow}, {ty} {limit}, {ty} {value}"))
                } else {
                    let result =
                        signature.after_arguments(instance.builtin.scheme().parameters.len());
                    self.integer_none_on(&result, &overflow);
                    self.integer_some(&result, &instance.types[0], &value)
                }
            }
            IntCheckedDiv | IntCheckedRem => {
                let result = signature.after_arguments(2);
                let mut invalid = self.value(format!("icmp eq {ty} %arg1, 0"));
                if signed {
                    let minimum =
                        self.value(format!("icmp eq {ty} %arg0, {}", 1u128 << (bits - 1)));
                    let minus_one = self.value(format!("icmp eq {ty} %arg1, -1"));
                    let overflow = self.value(format!("and i1 {minimum}, {minus_one}"));
                    invalid = self.value(format!("or i1 {invalid}, {overflow}"));
                }
                self.integer_none_on(&result, &invalid);
                let operation = if instance.builtin == IntCheckedDiv {
                    "div"
                } else {
                    "rem"
                };
                let value = self.value(format!("{order}{operation} {ty} %arg0, %arg1"));
                self.integer_some(&result, &instance.types[0], &value)
            }
            IntWrappingAdd | IntWrappingSub | IntWrappingMul => {
                let instruction = wrapping_instruction(instance.builtin);
                self.value(format!("{instruction} {ty} %arg0, %arg1"))
            }
            IntWrappingNeg => self.value(format!("sub {ty} 0, %arg0")),
            IntWrappingPow | IntCheckedPow => self.integer_power(
                &instance.types[0],
                &signature.after_arguments(2),
                instance.builtin == IntCheckedPow,
            ),
            IntDivFloor | IntRemFloor => {
                let nonzero = self.value(format!("icmp ne {ty} %arg1, 0"));
                self.guard(&nonzero, TrapKind::IntegerDivisionByZero);
                if !signed {
                    let op = if instance.builtin == IntDivFloor {
                        "udiv"
                    } else {
                        "urem"
                    };
                    self.value(format!("{op} {ty} %arg0, %arg1"))
                } else {
                    let min_val = 1u128 << (bits - 1);
                    let is_min = self.value(format!("icmp eq {ty} %arg0, {min_val}"));
                    let is_m1 = self.value(format!("icmp eq {ty} %arg1, -1"));
                    let ovf = self.value(format!("and i1 {is_min}, {is_m1}"));
                    let safe = self.value(format!("xor i1 {ovf}, true"));
                    self.guard(&safe, TrapKind::IntegerDivisionOverflow);
                    let q = self.value(format!("sdiv {ty} %arg0, %arg1"));
                    let r = self.value(format!("srem {ty} %arg0, %arg1"));
                    let r_nz = self.value(format!("icmp ne {ty} {r}, 0"));
                    let xored = self.value(format!("xor {ty} {r}, %arg1"));
                    let diff_sign = self.value(format!("icmp slt {ty} {xored}, 0"));
                    let adjust = self.value(format!("and i1 {r_nz}, {diff_sign}"));
                    if instance.builtin == IntDivFloor {
                        let q_adj = self.value(format!("sub {ty} {q}, 1"));
                        self.value(format!("select i1 {adjust}, {ty} {q_adj}, {ty} {q}"))
                    } else {
                        let r_adj = self.value(format!("add {ty} {r}, %arg1"));
                        self.value(format!("select i1 {adjust}, {ty} {r_adj}, {ty} {r}"))
                    }
                }
            }
            IntGcd | IntCheckedGcd | IntLcm | IntCheckedLcm => {
                let mag = |emitter: &mut Self, arg: &str| -> String {
                    if !signed {
                        arg.to_owned()
                    } else {
                        let neg = emitter.value(format!("icmp slt {ty} {arg}, 0"));
                        let flipped = emitter.value(format!("sub {ty} 0, {arg}"));
                        emitter.value(format!("select i1 {neg}, {ty} {flipped}, {ty} {arg}"))
                    }
                };
                let ua = mag(self, "%arg0");
                let ub = mag(self, "%arg1");
                let entry_blk = self.block.clone();
                let loop_blk = self.label();
                let step_blk = self.label();
                let done_blk = self.label();
                self.jump(&loop_blk);
                self.begin(&loop_blk);
                let ga = self.fresh();
                let gb = self.fresh();
                let gr = self.fresh();
                self.instruction(format!(
                    "{ga} = phi {ty} [ {ua}, %{entry_blk} ], [ {gb}, %{step_blk} ]"
                ));
                self.instruction(format!(
                    "{gb} = phi {ty} [ {ub}, %{entry_blk} ], [ {gr}, %{step_blk} ]"
                ));
                let gdone = self.value(format!("icmp eq {ty} {gb}, 0"));
                self.branch(&gdone, &done_blk, &step_blk);
                self.begin(&step_blk);
                self.instruction(format!("{gr} = urem {ty} {ga}, {gb}"));
                self.jump(&loop_blk);
                self.begin(&done_blk);

                match instance.builtin {
                    IntGcd => ga,
                    IntCheckedGcd => {
                        let result = signature.after_arguments(2);
                        if signed {
                            let invalid = self.value(format!("icmp slt {ty} {ga}, 0"));
                            self.integer_none_on(&result, &invalid);
                        }
                        self.integer_some(&result, &instance.types[0], &ga)
                    }
                    IntLcm => {
                        let a_zero = self.value(format!("icmp eq {ty} {ua}, 0"));
                        let b_zero = self.value(format!("icmp eq {ty} {ub}, 0"));
                        let any_zero = self.value(format!("or i1 {a_zero}, {b_zero}"));
                        let z_blk = self.label();
                        let nz_blk = self.label();
                        let end_blk = self.label();
                        self.branch(&any_zero, &z_blk, &nz_blk);
                        self.begin(&z_blk);
                        self.jump(&end_blk);
                        self.begin(&nz_blk);
                        let q = self.value(format!("udiv {ty} {ua}, {ga}"));
                        let prod = self.value(format!("mul {ty} {q}, {ub}"));
                        self.jump(&end_blk);
                        self.begin(&end_blk);
                        self.value(format!("phi {ty} [ 0, %{z_blk} ], [ {prod}, %{nz_blk} ]"))
                    }
                    IntCheckedLcm => {
                        let result = signature.after_arguments(2);
                        let a_zero = self.value(format!("icmp eq {ty} {ua}, 0"));
                        let b_zero = self.value(format!("icmp eq {ty} {ub}, 0"));
                        let any_zero = self.value(format!("or i1 {a_zero}, {b_zero}"));
                        let z_blk = self.label();
                        let nz_blk = self.label();
                        self.branch(&any_zero, &z_blk, &nz_blk);
                        self.begin(&z_blk);
                        let some_zero = self.integer_some(&result, &instance.types[0], "0");
                        self.instruction(format!("ret {} {some_zero}", self.ty(&result)));
                        self.begin(&nz_blk);
                        let q = self.value(format!("udiv {ty} {ua}, {ga}"));
                        self.intrinsics.insert(format!(
                            "declare {{ {ty}, i1 }} @llvm.umul.with.overflow.{ty}({ty}, {ty})"
                        ));
                        let pair = self.value(format!(
                            "call {{ {ty}, i1 }} @llvm.umul.with.overflow.{ty}({ty} {q}, {ty} {ub})"
                        ));
                        let prod = self.value(format!("extractvalue {{ {ty}, i1 }} {pair}, 0"));
                        let mut invalid =
                            self.value(format!("extractvalue {{ {ty}, i1 }} {pair}, 1"));
                        if signed {
                            let neg = self.value(format!("icmp slt {ty} {prod}, 0"));
                            invalid = self.value(format!("or i1 {invalid}, {neg}"));
                        }
                        self.integer_none_on(&result, &invalid);
                        self.integer_some(&result, &instance.types[0], &prod)
                    }
                    _ => unreachable!(),
                }
            }
            _ => unreachable!("integer builtins only"),
        }
    }

    /// A23 D8: the value of a full application of `Int.wrapping_add`, `wrapping_sub`,
    /// `wrapping_mul` or `wrapping_neg`, written inline: one instruction without `nsw` or `nuw`,
    /// operands from left to right. `None` for any other call.
    fn wrapping_call(&mut self, builtin: Builtin, arguments: &[TypedExpr]) -> Option<String> {
        match (builtin, arguments) {
            (
                Builtin::IntWrappingAdd | Builtin::IntWrappingSub | Builtin::IntWrappingMul,
                [left, right],
            ) => {
                let ty = self.ty(&left.ty);
                let left = self.expression(left);
                let right = self.expression(right);
                let instruction = wrapping_instruction(builtin);
                Some(self.value(format!("{instruction} {ty} {left}, {right}")))
            }
            (Builtin::IntWrappingNeg, [operand]) => {
                let ty = self.ty(&operand.ty);
                let operand = self.expression(operand);
                Some(self.value(format!("sub {ty} 0, {operand}")))
            }
            _ => None,
        }
    }

    fn integer_none_on(&mut self, result: &Type, invalid: &str) {
        let Type::Union(id, _) = result else {
            unreachable!("checked result is Maybe")
        };
        let none = self.module.unions[*id]
            .cases
            .iter()
            .position(|(name, _)| name == "None")
            .expect("Maybe.None exists");
        let failure = self.label();
        let success = self.label();
        self.branch(invalid, &failure, &success);
        self.begin(&failure);
        let value = self.construct_value(result, none, None);
        self.instruction(format!("ret {} {value}", self.ty(result)));
        self.begin(&success);
    }

    fn integer_some(&mut self, result: &Type, element: &Type, value: &str) -> String {
        let Type::Union(id, _) = result else {
            unreachable!("checked result is Maybe")
        };
        let some = self.module.unions[*id]
            .cases
            .iter()
            .position(|(name, _)| name == "Some")
            .expect("Maybe.Some exists");
        self.construct_value(result, some, Some((value.to_owned(), self.ty(element))))
    }

    fn checked_integer_arithmetic(
        &mut self,
        bits: u16,
        signed: bool,
        operation: &str,
        left: &str,
        right: &str,
    ) -> (String, String) {
        let ty = format!("i{bits}");
        if bits == 128 && operation == "mul" {
            let magnitude = |emitter: &mut Self, value: &str| {
                if !signed {
                    return value.to_owned();
                }
                let negative = emitter.value(format!("icmp slt i128 {value}, 0"));
                let negated = emitter.value(format!("sub i128 0, {value}"));
                emitter.value(format!(
                    "select i1 {negative}, i128 {negated}, i128 {value}"
                ))
            };
            let left_abs = magnitude(self, left);
            let right_abs = magnitude(self, right);
            let left_low = self.value(format!("and i128 {left_abs}, 18446744073709551615"));
            let left_high = self.value(format!("lshr i128 {left_abs}, 64"));
            let right_low = self.value(format!("and i128 {right_abs}, 18446744073709551615"));
            let right_high = self.value(format!("lshr i128 {right_abs}, 64"));
            let low = self.value(format!("mul i128 {left_low}, {right_low}"));
            let cross_left = self.value(format!("mul i128 {left_high}, {right_low}"));
            let cross_right = self.value(format!("mul i128 {left_low}, {right_high}"));
            let left_nonzero = self.value(format!("icmp ne i128 {left_high}, 0"));
            let right_nonzero = self.value(format!("icmp ne i128 {right_high}, 0"));
            let high_product = self.value(format!("and i1 {left_nonzero}, {right_nonzero}"));
            let high_left = self.value(format!("icmp ugt i128 {cross_left}, 18446744073709551615"));
            let high_right =
                self.value(format!("icmp ugt i128 {cross_right}, 18446744073709551615"));
            let low_carry = self.value(format!("lshr i128 {low}, 64"));
            let cross_left_low = self.value(format!("and i128 {cross_left}, 18446744073709551615"));
            let cross_right_low =
                self.value(format!("and i128 {cross_right}, 18446744073709551615"));
            let high = self.value(format!("add i128 {low_carry}, {cross_left_low}"));
            let high = self.value(format!("add i128 {high}, {cross_right_low}"));
            let carry = self.value(format!("icmp ugt i128 {high}, 18446744073709551615"));
            let overflow = self.value(format!("or i1 {high_product}, {high_left}"));
            let overflow = self.value(format!("or i1 {overflow}, {high_right}"));
            let mut overflow = self.value(format!("or i1 {overflow}, {carry}"));
            if signed {
                let signs = self.value(format!("xor i128 {left}, {right}"));
                let negative = self.value(format!("icmp slt i128 {signs}, 0"));
                let limit = self.value(format!(
                    "select i1 {negative}, i128 {}, i128 {}",
                    1u128 << 127,
                    (1u128 << 127) - 1
                ));
                let magnitude = self.value(format!("mul i128 {left_abs}, {right_abs}"));
                let too_large = self.value(format!("icmp ugt i128 {magnitude}, {limit}"));
                overflow = self.value(format!("or i1 {overflow}, {too_large}"));
            }
            let value = self.value(format!("mul i128 {left}, {right}"));
            return (value, overflow);
        }
        let name = format!(
            "@llvm.{}{operation}.with.overflow.{ty}",
            if signed { "s" } else { "u" }
        );
        self.intrinsics
            .insert(format!("declare {{ {ty}, i1 }} {name}({ty}, {ty})"));
        let pair = self.value(format!(
            "call {{ {ty}, i1 }} {name}({ty} {left}, {ty} {right})"
        ));
        (
            self.value(format!("extractvalue {{ {ty}, i1 }} {pair}, 0")),
            self.value(format!("extractvalue {{ {ty}, i1 }} {pair}, 1")),
        )
    }

    fn integer_power(&mut self, element: &Type, result: &Type, checked: bool) -> String {
        let Type::Integer(bits, signed) = *element else {
            unreachable!("integer power type checked")
        };
        let ty = self.ty(element);
        let negative = self.value("icmp slt i64 %arg1, 0");
        if checked {
            self.integer_none_on(result, &negative);
        } else {
            let valid = self.value(format!("xor i1 {negative}, true"));
            self.guard(&valid, TrapKind::NumericRuntime);
        }
        let accumulator = self.spill(element, "1");
        let base = self.spill(element, "%arg0");
        let exponent = self.spill(&Type::I64, "%arg1");
        let test = self.label();
        let work = self.label();
        let multiply = self.label();
        let advance = self.label();
        let square = self.label();
        let done = self.label();
        self.jump(&test);
        self.begin(&test);
        let remaining = self.value(format!("load i64, ptr {exponent}"));
        let more = self.value(format!("icmp ne i64 {remaining}, 0"));
        self.branch(&more, &work, &done);
        self.begin(&work);
        let low = self.value(format!("and i64 {remaining}, 1"));
        let odd = self.value(format!("icmp ne i64 {low}, 0"));
        self.branch(&odd, &multiply, &advance);
        self.begin(&multiply);
        let value = self.value(format!("load {ty}, ptr {accumulator}"));
        let factor = self.value(format!("load {ty}, ptr {base}"));
        let product = if checked {
            let (product, overflow) =
                self.checked_integer_arithmetic(bits, signed, "mul", &value, &factor);
            self.integer_none_on(result, &overflow);
            product
        } else {
            self.value(format!("mul {ty} {value}, {factor}"))
        };
        self.instruction(format!("store {ty} {product}, ptr {accumulator}"));
        self.jump(&advance);
        self.begin(&advance);
        let remaining = self.value(format!("lshr i64 {remaining}, 1"));
        self.instruction(format!("store i64 {remaining}, ptr {exponent}"));
        let more = self.value(format!("icmp ne i64 {remaining}, 0"));
        self.branch(&more, &square, &done);
        self.begin(&square);
        let factor = self.value(format!("load {ty}, ptr {base}"));
        let product = if checked {
            let (product, overflow) =
                self.checked_integer_arithmetic(bits, signed, "mul", &factor, &factor);
            self.integer_none_on(result, &overflow);
            product
        } else {
            self.value(format!("mul {ty} {factor}, {factor}"))
        };
        self.instruction(format!("store {ty} {product}, ptr {base}"));
        self.jump(&test);
        self.begin(&done);
        let value = self.value(format!("load {ty}, ptr {accumulator}"));
        if checked {
            self.integer_some(result, element, &value)
        } else {
            value
        }
    }
}

fn emit_character_conversion(
    instance: &BuiltinInstance,
    ty: &Type,
    module: &CheckedModule,
) -> String {
    let symbol = builtin_symbol(instance, module);
    let result = ty.after_arguments(1);
    let llvm = llvm_type(&result, module);
    let input = if matches!(instance.builtin, Builtin::CharToU16 | Builtin::CharOfU16) {
        "i16"
    } else {
        "i32"
    };
    let body = if matches!(
        instance.builtin,
        Builtin::Utf8CharOfU32 | Builtin::Utf8CharOfU32Unchecked
    ) {
        let mut body = String::from(
            "  %below = icmp ult i32 %value, 55296\n  %above = icmp ugt i32 %value, 57343\n  %outside = or i1 %below, %above\n  %within = icmp ule i32 %value, 1114111\n  %valid = and i1 %outside, %within\n  br i1 %valid, label %valid_value, label %invalid\ninvalid:\n",
        );
        if instance.builtin == Builtin::Utf8CharOfU32 {
            let Type::Union(id, _) = &result else {
                unreachable!()
            };
            let cases = &module.unions[*id].cases;
            let none = cases.iter().position(|(name, _)| name == "None").unwrap();
            let some = cases.iter().position(|(name, _)| name == "Some").unwrap();
            let tag = tag_type(&result, module);
            let _ = writeln!(
                body,
                "  %none = insertvalue {llvm} zeroinitializer, {tag} {none}, 0\n  ret {llvm} %none\nvalid_value:\n  %some = insertvalue {llvm} zeroinitializer, {tag} {some}, 0\n  %result = insertvalue {llvm} %some, i32 %value, 1\n  ret {llvm} %result"
            );
        } else {
            body.push_str(
                "  call void @llvm.trap()\n  unreachable\nvalid_value:\n  ret i32 %value\n",
            );
        }
        body
    } else {
        format!("  ret {llvm} %value\n")
    };
    format!("define internal {llvm} {symbol}({input} %value) nounwind {{\nentry:\n{body}}}\n\n")
}

/// The IR that writes the decimal text of the integer `value` (of `bits` bits) into a new 40-byte
/// `%buffer` with `tz.integer.format`; it leaves the text in `%text` and its length in `%length`
/// (an i64). The formatter writes from the end of the buffer backwards.
fn integer_text(value: &str, bits: u16, signed: bool) -> String {
    let flag = if signed { "true" } else { "false" };
    let mut output = String::new();
    let call = if bits == 128 {
        format!("call i32 @tz.integer.format128(ptr %end, i128 {value}, i1 {flag})")
    } else if bits == 64 {
        format!("call i32 @tz.integer.format(ptr %end, i64 {value}, i1 {flag})")
    } else {
        let extension = if signed { "sext" } else { "zext" };
        let _ = writeln!(output, "  %wide = {extension} i{bits} {value} to i64");
        format!("call i32 @tz.integer.format(ptr %end, i64 %wide, i1 {flag})")
    };
    let _ = write!(
        output,
        "  %buffer = alloca [40 x i8], align 16\n\
           %end = getelementptr inbounds i8, ptr %buffer, i64 40\n\
           %count = {call}\n\
           %length = zext i32 %count to i64\n\
           %offset = sub i64 40, %length\n\
           %text = getelementptr inbounds i8, ptr %buffer, i64 %offset\n"
    );
    output
}

fn emit_display(instance: &BuiltinInstance, module: &CheckedModule) -> String {
    let symbol = builtin_symbol(instance, module);
    let ty = &instance.types[0];
    let value_type = llvm_type(ty, module);
    let borrowed = instance.builtin == Builtin::Display;
    let parameter = if borrowed { "ptr" } else { &value_type };
    let mut globals = String::new();
    let mut body = String::new();
    match ty {
        Type::Char | Type::Utf8Char => {
            let value = if borrowed {
                let _ = writeln!(body, "  %value = load {value_type}, ptr %x");
                "%value"
            } else {
                "%x"
            };
            let value = if *ty == Type::Char {
                let _ = writeln!(body, "  %wide = zext i16 {value} to i32");
                "%wide"
            } else {
                value
            };
            let _ = writeln!(
                body,
                "  %result = call %tz.string @tz.character.display(i32 {value})\n  ret %tz.string %result"
            );
        }
        Type::String if !borrowed => body.push_str("  ret %tz.string %x\n"),
        Type::String => body.push_str(
            "  %s = load %tz.string, ptr %x\n\
               %data = extractvalue %tz.string %s, 0\n\
               %length = extractvalue %tz.string %s, 1\n\
               %r = call %tz.string @tz.string.new(ptr %data, i64 %length)\n\
               ret %tz.string %r\n",
        ),
        Type::Utf8String => {
            let value = if borrowed {
                body.push_str("  %s = load %tz.utf8string, ptr %x\n");
                "%s"
            } else {
                "%x"
            };
            let _ = writeln!(
                body,
                "  %data = extractvalue %tz.utf8string {value}, 0\n\
                   %length = extractvalue %tz.utf8string {value}, 1\n\
                   %r = call %tz.string @tz.string.from_utf8(ptr %data, i64 %length)"
            );
            if !borrowed {
                body.push_str("  call void @tz.free(ptr %data)\n");
            }
            body.push_str("  ret %tz.string %r\n");
        }
        Type::Bool => {
            let _ = writeln!(
                globals,
                "{symbol}.true = private unnamed_addr constant [4 x i16] [i16 116, i16 114, i16 117, i16 101]\n\
                 {symbol}.false = private unnamed_addr constant [5 x i16] [i16 102, i16 97, i16 108, i16 115, i16 101]"
            );
            let value = if borrowed {
                body.push_str("  %value = load i1, ptr %x\n");
                "%value"
            } else {
                "%x"
            };
            let _ = writeln!(
                body,
                "  %data = select i1 {value}, ptr {symbol}.true, ptr {symbol}.false\n\
                   %length = select i1 {value}, i64 4, i64 5\n\
                   %r = call %tz.string @tz.string.new(ptr %data, i64 %length)\n\
                   ret %tz.string %r"
            );
        }
        Type::Unit => {
            let _ = writeln!(
                globals,
                "{symbol}.unit = private unnamed_addr constant [2 x i16] [i16 40, i16 41]"
            );
            let _ = writeln!(
                body,
                "  %r = call %tz.string @tz.string.new(ptr {symbol}.unit, i64 2)\n\
                   ret %tz.string %r"
            );
        }
        Type::Integer(bits, signed) => {
            let value = if borrowed {
                let _ = writeln!(body, "  %value = load {value_type}, ptr %x");
                "%value"
            } else {
                "%x"
            };
            body.push_str(&integer_text(value, *bits, *signed));
            body.push_str(
                "  %r = call %tz.string @tz.string.from_ascii(ptr %text, i64 %length)\n  ret %tz.string %r\n",
            );
        }
        Type::Decimal(bits @ (32 | 64)) => {
            let value = if borrowed {
                let _ = writeln!(body, "  %value = load {value_type}, ptr %x");
                "%value"
            } else {
                "%x"
            };
            let _ = writeln!(
                body,
                "  %buffer = alloca [128 x i8], align 16\n\
                   %count = call i32 @tz_bid{bits}_format(ptr %buffer, {value_type} {value})\n\
                   %length = zext i32 %count to i64\n\
                   %r = call %tz.string @tz.string.from_ascii(ptr %buffer, i64 %length)\n\
                   ret %tz.string %r"
            );
        }
        Type::FixedPoint(bits, scale_ty) => {
            let Type::Length(scale) = **scale_ty else {
                unreachable!("specialization substitutes fixed-point scale");
            };
            let value = if borrowed {
                let _ = writeln!(body, "  %value = load {value_type}, ptr %x");
                "%value"
            } else {
                "%x"
            };
            let (split, lo, hi) = if *bits == 64 {
                (String::new(), value, "0")
            } else {
                (
                    format!(
                        "  %lo = trunc i128 {value} to i64\n  %sh = lshr i128 {value}, 64\n  %hi = trunc i128 %sh to i64\n"
                    ),
                    "%lo",
                    "%hi",
                )
            };
            let _ = writeln!(
                body,
                "  %buffer = alloca [64 x i8], align 16\n\
                 {split}\
                   %count = call i32 @tz_fix_format(ptr %buffer, i64 {lo}, i64 {hi}, i32 {bits}, i32 {scale})\n\
                   %length = zext i32 %count to i64\n\
                   %r = call %tz.string @tz.string.from_ascii(ptr %buffer, i64 %length)\n\
                   ret %tz.string %r"
            );
        }
        Type::Rational(bits) => {
            let value = if borrowed {
                let _ = writeln!(body, "  %value = load {value_type}, ptr %x");
                "%value"
            } else {
                "%x"
            };
            let split = if *bits == 64 {
                format!(
                    "  %na = extractvalue {value_type} {value}, 0\n  %da = extractvalue {value_type} {value}, 1\n"
                )
            } else {
                format!(
                    "  %na128 = extractvalue {value_type} {value}, 0\n\
                       %da128 = extractvalue {value_type} {value}, 1\n\
                       %na = trunc i128 %na128 to i64\n\
                       %nash = lshr i128 %na128, 64\n\
                       %nahi = trunc i128 %nash to i64\n\
                       %da = trunc i128 %da128 to i64\n\
                       %dash = lshr i128 %da128, 64\n\
                       %dahi = trunc i128 %dash to i64\n"
                )
            };
            let (nahi, dahi) = if *bits == 64 {
                ("0", "0")
            } else {
                ("%nahi", "%dahi")
            };
            let _ = writeln!(
                body,
                "  %buffer = alloca [96 x i8], align 16\n\
                 {split}\
                   %count = call i32 @tz_rat_format(ptr %buffer, i64 %na, i64 {nahi}, i64 %da, i64 {dahi}, i32 {bits})\n\
                   %length = zext i32 %count to i64\n\
                   %r = call %tz.string @tz.string.from_ascii(ptr %buffer, i64 %length)\n\
                   ret %tz.string %r"
            );
        }
        _ => {
            let pointer = if borrowed {
                "%x"
            } else {
                let _ = writeln!(
                    body,
                    "  %slot = alloca {value_type}, align 16\n  store {value_type} %x, ptr %slot"
                );
                "%slot"
            };
            let _ = writeln!(
                body,
                "  %buffer = alloca [128 x i8], align 16\n\
                   %count = call i32 @tz_soft_format(ptr %buffer, ptr {pointer}, i32 {})\n\
                   %length = zext i32 %count to i64\n\
                   %r = call %tz.string @tz.string.from_ascii(ptr %buffer, i64 %length)\n\
                   ret %tz.string %r",
                numeric_kind(ty),
            );
        }
    }
    format!(
        "{globals}define internal %tz.string {symbol}({parameter} %x) nounwind {{\nentry:\n{body}}}\n\n"
    )
}

fn emit_parse(
    instance: &BuiltinInstance,
    ty: &Type,
    module: &CheckedModule,
    form: StringForm,
) -> String {
    let symbol = builtin_symbol(instance, module);
    let payload = &instance.types[0];
    let value_type = llvm_type(payload, module);
    let result = ty.after_arguments(1);
    let result_type = llvm_type(&result, module);
    let Type::Union(id, _) = result else {
        unreachable!("Parse returns the checked standard Maybe union")
    };
    let cases = &module.unions[id].cases;
    let some = cases.iter().position(|(name, _)| name == "Some").unwrap();
    let none = cases.iter().position(|(name, _)| name == "None").unwrap();
    let tag = tag_type(&result, module);
    let mut globals = String::new();
    let mut body = String::from("  %text = load %tz.string, ptr %x\n");
    if matches!(payload, Type::Char | Type::Utf8Char) {
        let _ = writeln!(
            body,
            "  %parsed = call i32 @tz.character.parse(ptr %x, i1 {})\n  %ok = icmp sge i32 %parsed, 0\n  br i1 %ok, label %some, label %none\nsome:",
            *payload == Type::Utf8Char
        );
        body.push_str(if *payload == Type::Char {
            "  %value = trunc i32 %parsed to i16\n"
        } else {
            "  %value = add i32 %parsed, 0\n"
        });
    } else if *payload == Type::Bool {
        let _ = writeln!(
            globals,
            "{symbol}.true = private unnamed_addr constant [4 x i16] [i16 116, i16 114, i16 117, i16 101]\n\
             {symbol}.false = private unnamed_addr constant [5 x i16] [i16 102, i16 97, i16 108, i16 115, i16 101]"
        );
        let _ = writeln!(
            body,
            "  %value = call i1 @tz.string.equal(%tz.string %text, %tz.string {{ ptr {symbol}.true, i64 4 }})\n\
               %false = call i1 @tz.string.equal(%tz.string %text, %tz.string {{ ptr {symbol}.false, i64 5 }})\n\
               %ok = or i1 %value, %false\n\
               br i1 %ok, label %some, label %none\nsome:"
        );
    } else if let Type::Integer(bits, signed) = payload {
        // The integer parser reads the UTF-16 units itself and stores its result whole: an i128 for a
        // 128-bit integer, else an i64 whose low bits are the value.
        let (slot_type, call, load) = if *bits == 128 {
            (
                "i128",
                format!(
                    "call i1 @tz.integer.parse128(ptr %data, i64 %length, i1 {signed}, ptr %slot)"
                ),
                "  %value = load i128, ptr %slot".to_string(),
            )
        } else {
            let truncate = if *bits == 64 {
                "  %value = load i64, ptr %slot".to_string()
            } else {
                format!("  %wide = load i64, ptr %slot\n  %value = trunc i64 %wide to {value_type}")
            };
            (
                "i64",
                format!(
                    "call i1 @tz.integer.parse(ptr %data, i64 %length, i32 {bits}, i1 {signed}, ptr %slot)"
                ),
                truncate,
            )
        };
        let _ = writeln!(
            body,
            "  %data = extractvalue %tz.string %text, 0\n\
               %length = extractvalue %tz.string %text, 1\n\
               %slot = alloca {slot_type}, align 16\n\
               %ok = {call}\n\
               br i1 %ok, label %some, label %none\nsome:\n{load}"
        );
    } else if let Type::Decimal(bits @ (32 | 64)) = payload {
        let (count, count_operand) = match form {
            StringForm::Utf16 => (String::new(), "%length"),
            StringForm::Compact => (
                format!("  %count = and i64 %length, {}\n", strings::MASK),
                "%count",
            ),
        };
        let _ = writeln!(
            body,
            "  %data = extractvalue %tz.string %text, 0\n\
               %length = extractvalue %tz.string %text, 1\n\
               %slot = alloca {value_type}, align 16\n\
               %buffer = alloca [4096 x i8], align 16\n\
               %ascii = call i1 @tz.string.to_ascii(ptr %buffer, ptr %data, i64 %length)\n\
               br i1 %ascii, label %parse, label %none\nparse:\n\
               {count}\
               %parsed = call i32 @tz_bid{bits}_parse(ptr %slot, ptr %buffer, i64 {count_operand})\n\
               %ok = icmp ne i32 %parsed, 0\n\
               br i1 %ok, label %some, label %none\nsome:\n\
               %value = load {value_type}, ptr %slot"
        );
    } else if let Type::FixedPoint(bits, scale_ty) = payload {
        let Type::Length(scale) = **scale_ty else {
            unreachable!("specialization substitutes fixed-point scale");
        };
        let (count, count_operand) = match form {
            StringForm::Utf16 => (String::new(), "%length"),
            StringForm::Compact => (
                format!("  %count = and i64 %length, {}\n", strings::MASK),
                "%count",
            ),
        };
        let load = if *bits == 64 {
            "  %value = load i64, ptr %lo_slot".to_owned()
        } else {
            "  %lo64 = load i64, ptr %lo_slot\n\
               %hi64 = load i64, ptr %hi_slot\n\
               %lo = zext i64 %lo64 to i128\n\
               %hi_ext = zext i64 %hi64 to i128\n\
               %hi = shl i128 %hi_ext, 64\n\
               %value = or i128 %hi, %lo"
                .to_owned()
        };
        let _ = writeln!(
            body,
            "  %data = extractvalue %tz.string %text, 0\n\
               %length = extractvalue %tz.string %text, 1\n\
               %lo_slot = alloca i64, align 8\n\
               %hi_slot = alloca i64, align 8\n\
               %buffer = alloca [4096 x i8], align 16\n\
               %ascii = call i1 @tz.string.to_ascii(ptr %buffer, ptr %data, i64 %length)\n\
               br i1 %ascii, label %parse, label %none\nparse:\n\
               {count}\
               %parsed = call i32 @tz_fix_parse(ptr %lo_slot, ptr %hi_slot, ptr %buffer, i64 {count_operand}, i32 {bits}, i32 {scale})\n\
               %ok = icmp ne i32 %parsed, 0\n\
               br i1 %ok, label %some, label %none\nsome:\n\
             {load}"
        );
    } else if let Type::Rational(bits) = payload {
        let (count, count_operand) = match form {
            StringForm::Utf16 => (String::new(), "%length"),
            StringForm::Compact => (
                format!("  %count = and i64 %length, {}\n", strings::MASK),
                "%count",
            ),
        };
        let load = if *bits == 64 {
            "  %rn = load i64, ptr %nlo_slot\n\
               %rd = load i64, ptr %dlo_slot\n\
               %p0 = insertvalue { i64, i64 } undef, i64 %rn, 0\n\
               %value = insertvalue { i64, i64 } %p0, i64 %rd, 1"
                .to_owned()
        } else {
            "  %nlo64 = load i64, ptr %nlo_slot\n\
               %nhi64 = load i64, ptr %nhi_slot\n\
               %nlo = zext i64 %nlo64 to i128\n\
               %nhie = zext i64 %nhi64 to i128\n\
               %nhi = shl i128 %nhie, 64\n\
               %rn = or i128 %nhi, %nlo\n\
               %dlo64 = load i64, ptr %dlo_slot\n\
               %dhi64 = load i64, ptr %dhi_slot\n\
               %dlo = zext i64 %dlo64 to i128\n\
               %dhie = zext i64 %dhi64 to i128\n\
               %dhi = shl i128 %dhie, 64\n\
               %rd = or i128 %dhi, %dlo\n\
               %p0 = insertvalue { i128, i128 } undef, i128 %rn, 0\n\
               %value = insertvalue { i128, i128 } %p0, i128 %rd, 1"
                .to_owned()
        };
        let _ = writeln!(
            body,
            "  %data = extractvalue %tz.string %text, 0\n\
               %length = extractvalue %tz.string %text, 1\n\
               %nlo_slot = alloca i64, align 8\n\
               %nhi_slot = alloca i64, align 8\n\
               %dlo_slot = alloca i64, align 8\n\
               %dhi_slot = alloca i64, align 8\n\
               %buffer = alloca [1024 x i8], align 16\n\
               %ascii = call i1 @tz.string.to_ascii(ptr %buffer, ptr %data, i64 %length)\n\
               br i1 %ascii, label %parse, label %none\nparse:\n\
               {count}\
               %parsed = call i32 @tz_rat_parse(ptr %nlo_slot, ptr %nhi_slot, ptr %dlo_slot, ptr %dhi_slot, ptr %buffer, i64 {count_operand}, i32 {bits})\n\
               %ok = icmp ne i32 %parsed, 0\n\
               br i1 %ok, label %some, label %none\nsome:\n\
             {load}"
        );
    } else {
        let (count, count_operand) = match form {
            StringForm::Utf16 => (String::new(), "%length"),
            StringForm::Compact => (
                format!("  %count = and i64 %length, {}\n", strings::MASK),
                "%count",
            ),
        };
        let _ = writeln!(
            body,
            "  %data = extractvalue %tz.string %text, 0\n\
               %length = extractvalue %tz.string %text, 1\n\
               %slot = alloca {value_type}, align 16\n\
               %buffer = alloca [4096 x i8], align 16\n\
               %ascii = call i1 @tz.string.to_ascii(ptr %buffer, ptr %data, i64 %length)\n\
               br i1 %ascii, label %parse, label %none\nparse:\n\
               {count}\
               %parsed = call i32 @tz_soft_parse(ptr %slot, ptr %buffer, i64 {count_operand}, i32 {})\n\
               %ok = icmp ne i32 %parsed, 0\n\
               br i1 %ok, label %some, label %none\nsome:\n\
               %value = load {value_type}, ptr %slot",
            numeric_kind(payload),
        );
    }
    let _ = writeln!(
        body,
        "  %tag = insertvalue {result_type} zeroinitializer, {tag} {some}, 0\n\
           %result = insertvalue {result_type} %tag, {value_type} %value, 1\n\
           ret {result_type} %result\nnone:\n\
           %empty = insertvalue {result_type} zeroinitializer, {tag} {none}, 0\n\
           ret {result_type} %empty"
    );
    format!(
        "{globals}define internal {result_type} {symbol}(ptr %x) nounwind {{\nentry:\n{body}}}\n\n"
    )
}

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
    uses_args: bool,
    spawns: bool,
    mark_main_done: bool,
    main_thread_boundary: bool,
    objc_pool: bool,
) -> String {
    let main = &module.functions[module.entry.unwrap()];
    let mut body = String::new();
    if uses_args {
        body.push_str("  call void @tsuzuri_os_set_args(i32 %argc, ptr %argv)\n");
    }
    let mut output = String::new();
    let argument = if main_arguments(module) {
        output.push_str("declare void @tsuzuri_arguments(i32, ptr, ptr)\n");
        body.push_str(
            "  %slot = alloca %tz.array, align 8\n  call void @tsuzuri_arguments(i32 %argc, ptr %argv, ptr %slot)\n  %arguments = load %tz.array, ptr %slot\n",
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
        "define i32 @main({parameters}) {{\nentry:\n{enter}{body}{push}  %code = call i32 @tz.fn.{}({argument})\n{posted}{leave}{pop}{done}  ret i32 %code\n}}\n",
        main.qualified_name()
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
fn library_def_main(module: &CheckedModule, wasm: bool, main_thread_check: bool) -> String {
    let main = &module.functions[module.entry.unwrap()];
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
        "define i32 @tsuzuri_main() {{\nentry:\n{body}  %code = call i32 @tz.fn.{}({argument})\n  ret i32 %code\n}}\n",
        main.qualified_name()
    );
    output
}

/// The console `@main`. With `objc_pool` (M10: the program is an Objective-C image), the entry
/// runs inside an autorelease pool, as the `main` of an Xcode project does: the push is right
/// before the call of the entry, and the pop is after the wait for the tzroutines, which keeps
/// what `main` autoreleased alive for them, and before `@tz.main.done`, so that a callback that a
/// `dealloc` of the pop makes is not one after `main`.
fn console_main(
    module: &CheckedModule,
    uses_args: bool,
    spawns: bool,
    mark_main_done: bool,
    main_thread_boundary: bool,
    objc_pool: bool,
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
    let _ = writeln!(
        output,
        "define i32 @main() {{\nentry:\n{enter}{push}  %result = call {} @tz.fn.{}()",
        llvm_type(ty, module),
        main.qualified_name()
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
            output.push_str("  %buffer = alloca [4 x i8], align 4\n");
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
            output.push_str(&integer_text("%result", *bits, *signed));
            output.push_str("  %printed = call i32 @tz.console.write(ptr %text, i64 %length)\n");
        }
        Type::Decimal(bits @ (32 | 64)) => {
            let _ = writeln!(
                output,
                "  %buffer = alloca [128 x i8], align 16\n  %count = call i32 @tz_bid{bits}_format(ptr %buffer, i{bits} %result)\n  %length = zext i32 %count to i64\n  %printed = call i32 @tz.console.write(ptr %buffer, i64 %length)"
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
                "  %buffer = alloca [64 x i8], align 16\n{split}  %count = call i32 @tz_fix_format(ptr %buffer, i64 {lo}, i64 {hi}, i32 {bits}, i32 {scale})\n  %length = zext i32 %count to i64\n  %printed = call i32 @tz.console.write(ptr %buffer, i64 %length)"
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
                "  %buffer = alloca [96 x i8], align 16\n{split}  %count = call i32 @tz_rat_format(ptr %buffer, i64 %na, i64 {nahi}, i64 %da, i64 {dahi}, i32 {bits})\n  %length = zext i32 %count to i64\n  %printed = call i32 @tz.console.write(ptr %buffer, i64 %length)"
            );
        }
        _ if ty.is_numeric() => {
            let _ = writeln!(
                output,
                "  %slot = alloca {}, align 16\n  %buffer = alloca [128 x i8], align 16\n  store {} %result, ptr %slot\n  %count = call i32 @tz_soft_format(ptr %buffer, ptr %slot, i32 {})\n  %length = zext i32 %count to i64\n  %printed = call i32 @tz.console.write(ptr %buffer, i64 %length)",
                llvm_type(ty, module),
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
mod tests {
    use super::*;
    use crate::analyze;

    #[test]
    fn common_header_declarations_change_only_with_their_version() {
        // Headers of one version skip each other's copy of the block, so its text is a contract:
        // a change to it raises `COMMON_DECLARATIONS_VERSION` and then updates this hash.
        let mut hash = crate::cache::Sha256::new();
        hash.update(host_abi::common_declarations().as_bytes());
        assert_eq!(
            (host_abi::COMMON_DECLARATIONS_VERSION, hash.hex()),
            (
                1,
                String::from("f59c00550f4ae1620c1e4071a9e0f92c09e80c68e7149d4ba5dbdcbff56809c2")
            ),
            "the common declarations of the C header changed: raise COMMON_DECLARATIONS_VERSION"
        );
    }

    #[test]
    fn allocation_stats_declaration_changes_only_with_its_guard() {
        // The headers of two `--allocator counting` libraries skip each other's copy of the struct
        // by its guard alone, so its text is a contract too: a new shape renames the guard (the
        // two shapes then clash instead of one library reading the other's layout) and updates this.
        let text = host_abi::ALLOCATION_STATS_PROTOTYPE;
        let start = text.find("#ifndef ").unwrap();
        let end = start + text[start..].find("#endif\n").unwrap();
        let mut hash = crate::cache::Sha256::new();
        hash.update(&text.as_bytes()[start..end]);
        assert_eq!(
            hash.hex(),
            "f387c925f041a7d096eeba0f45f8bb7877675a7bc1ef494c23b938ae934daf02",
            "tsuzuri_allocation_stats changed: rename TSUZURI_ALLOCATION_STATS_DEFINED"
        );
    }

    #[test]
    fn net_imports_name_only_the_declared_primitives() {
        let ir = "declare i64 @tsuzuri_net_open(ptr, i32, i64, i64, i64, i64)\n\
                  declare void @tsuzuri_net_unwatch(i64)\n\
                  declare i64 @other(i64)\n\
                  define i64 @tsuzuri_net_open_like() {\n  call i64 @tsuzuri_net_open(ptr null, i32 0, i64 0, i64 0, i64 0, i64 0)\n}\n";
        let lowered = with_net_imports(ir);
        assert!(lowered.contains(
            "declare i64 @tsuzuri_net_open(ptr, i32, i64, i64, i64, i64) \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"open\"\n"
        ));
        assert!(lowered.contains(
            "declare void @tsuzuri_net_unwatch(i64) \"wasm-import-module\"=\"tsuzuri_net\" \"wasm-import-name\"=\"unwatch\"\n"
        ));
        // Calls, definitions, and other declarations stay as they are.
        assert!(lowered.contains("declare i64 @other(i64)\n"));
        assert!(lowered.contains(
            "define i64 @tsuzuri_net_open_like() {\n  call i64 @tsuzuri_net_open(ptr null"
        ));
        assert_eq!(lowered.matches("wasm-import-module").count(), 2);
        assert_eq!(with_net_imports("no declarations\n"), "no declarations\n");
    }

    /// Workers 1 and 12 are called once, 2 twice, 3 only by itself and 4 by itself and by another
    /// function; 1 and 12 differ only in their last digit.
    const CLOSURE_FUNCTIONS: &str = "\
define internal i64 @tz.fn.$lambda.1(i64 %arg0) nounwind memory(none) alwaysinline {\nentry:\n  ret i64 %arg0\n}\n\n\
define internal i64 @tz.apply.$lambda.1.0(i64 %argument, ptr %env, i1 %borrow) nounwind alwaysinline {\nentry:\n  %v = call i64 @tz.fn.$lambda.1(i64 %argument)\n  ret i64 %v\n}\n\n\
define internal i64 @tz.fn.$lambda.2(i64 %arg0) nounwind alwaysinline {\nentry:\n  ret i64 %arg0\n}\n\n\
define internal i64 @tz.apply.$lambda.2.0(i64 %argument, ptr %env, i1 %borrow) nounwind alwaysinline {\nentry:\n  %v = call i64 @tz.fn.$lambda.2(i64 %argument)\n  ret i64 %v\n}\n\n\
define internal i64 @tz.fn.$lambda.3(i64 %arg0) nounwind alwaysinline {\nentry:\n  %v = call i64 @tz.fn.$lambda.3(i64 %arg0)\n  ret i64 %v\n}\n\n\
define internal i64 @tz.fn.$lambda.4(i64 %arg0) nounwind alwaysinline {\nentry:\n  %v = call i64 @tz.fn.$lambda.4(i64 %arg0)\n  ret i64 %v\n}\n\n\
define internal i64 @tz.fn.$lambda.12(i64 %arg0) nounwind alwaysinline {\nentry:\n  ret i64 %arg0\n}\n\n\
define internal i64 @tz.apply.$lambda.12.0(i64 %argument, ptr %env, i1 %borrow) nounwind alwaysinline {\nentry:\n  %v = call i64 @tz.fn.$lambda.12(i64 %argument)\n  ret i64 %v\n}\n\n\
define internal i64 @tz.fn.Main.named(i64 %arg0) nounwind alwaysinline {\nentry:\n  ret i64 %arg0\n}\n\n\
define i64 @tz_user(i64 %x) {\nentry:\n  %a = call i64 @tz.fn.$lambda.1(i64 %x)\n  %b = call i64 @tz.fn.$lambda.2(i64 %a)\n  %c = call i64 @tz.fn.$lambda.2(i64 %b)\n  %d = call i64 @tz.fn.$lambda.12(i64 %c)\n  %e = call i64 @tz.fn.$lambda.4(i64 %d)\n  ret i64 %e\n}\n";

    #[test]
    fn a_lambda_worker_named_by_several_calls_is_not_forced_inline() {
        let limited = limit_worker_inlining(CLOSURE_FUNCTIONS.to_owned());
        let inlined = |ir: &str| {
            ir.lines()
                .filter(|line| line.starts_with("define ") && line.contains(" alwaysinline"))
                .map(|line| line.split('(').next().unwrap().rsplit(' ').next().unwrap())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            inlined(&limited),
            [
                "@tz.fn.$lambda.1",
                "@tz.apply.$lambda.1.0",
                "@tz.apply.$lambda.2.0",
                "@tz.fn.$lambda.3",
                "@tz.fn.$lambda.12",
                "@tz.apply.$lambda.12.0",
                "@tz.fn.Main.named",
            ]
        );
        // Only the attribute of the two workers goes: the rest of the text is the same.
        assert_eq!(
            limited,
            CLOSURE_FUNCTIONS
                .replacen(
                    "@tz.fn.$lambda.2(i64 %arg0) nounwind alwaysinline",
                    "@tz.fn.$lambda.2(i64 %arg0) nounwind",
                    1
                )
                .replacen(
                    "@tz.fn.$lambda.4(i64 %arg0) nounwind alwaysinline",
                    "@tz.fn.$lambda.4(i64 %arg0) nounwind",
                    1
                )
        );
        assert_eq!(limit_worker_inlining(limited.clone()), limited);
        let plain =
            "define internal i64 @tz.fn.Main.f(i64 %x) nounwind {\nentry:\n  ret i64 %x\n}\n";
        assert_eq!(limit_worker_inlining(plain.to_owned()), plain);
        // The adapter of lambda 10 is not an adapter of lambda 1.
        let other = "define internal i64 @tz.fn.$lambda.1(i64 %x) nounwind alwaysinline {\nentry:\n  ret i64 %x\n}\n\n\
define internal i64 @tz.apply.$lambda.10.0(i64 %a, ptr %env, i1 %borrow) nounwind {\nentry:\n  %v = call i64 @tz.fn.$lambda.1(i64 %a)\n  ret i64 %v\n}\n\n\
define i64 @tz_user(i64 %x) {\nentry:\n  %v = call i64 @tz.fn.$lambda.1(i64 %x)\n  ret i64 %v\n}\n";
        assert!(!limit_worker_inlining(other.to_owned()).contains(" alwaysinline"));
    }

    #[test]
    fn closure_inlining_is_removed_from_adapters_and_lambda_workers_only() {
        let stripped = without_closure_inlining(CLOSURE_FUNCTIONS.to_owned());
        for line in stripped.lines().filter(|line| {
            line.starts_with("define ")
                && (line.contains("@tz.apply.") || line.contains("@tz.fn.$lambda."))
        }) {
            assert!(!line.contains(" alwaysinline"), "{line}");
        }
        assert_eq!(stripped.matches(" alwaysinline").count(), 1);
        assert!(stripped.contains("@tz.fn.Main.named(i64 %arg0) nounwind alwaysinline {"));
        assert_eq!(
            stripped.len() + 8 * " alwaysinline".len(),
            CLOSURE_FUNCTIONS.len()
        );
        assert_eq!(without_closure_inlining(stripped.clone()), stripped);
    }

    /// `without_always_inline` as it was first written: it looked at every line.
    fn without_always_inline_line_by_line(
        ir: &str,
        mut strip: impl FnMut(&str) -> bool,
    ) -> Option<String> {
        let mut offsets = Vec::new();
        let mut start = 0;
        for line in ir.split_inclusive('\n') {
            if line.starts_with("define ")
                && let Some(position) = line.find(ALWAYS_INLINE)
                && traps::callable(line, true).is_some_and(|call| strip(call.name))
            {
                offsets.push(start + position);
            }
            start += line.len();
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

    /// `limit_worker_inlining` as it was first written: it looked at every line and searched it for
    /// the worker.
    fn limit_worker_inlining_line_by_line(ir: String) -> String {
        if !ir.contains(WORKER) {
            return ir;
        }
        let mut references = BTreeMap::<&str, usize>::new();
        let mut owner = "";
        for line in ir.lines() {
            if line.starts_with("define ") {
                owner = traps::callable(line, true).map_or("", |call| call.name);
                continue;
            }
            for (start, _) in line.match_indices(WORKER) {
                let digits = line[start + WORKER.len()..]
                    .bytes()
                    .take_while(u8::is_ascii_digit)
                    .count();
                let worker = &line[start..start + WORKER.len() + digits];
                let own_adapter = owner
                    .strip_prefix("@tz.apply.$lambda.")
                    .and_then(|rest| rest.strip_prefix(&worker[WORKER.len()..]))
                    .is_some_and(|rest| rest.starts_with('.'));
                if !own_adapter {
                    *references.entry(worker).or_default() += 1;
                }
            }
        }
        without_always_inline_line_by_line(&ir, |symbol| {
            references.get(symbol).is_some_and(|&count| count > 1)
        })
        .unwrap_or(ir)
    }

    #[test]
    fn the_search_of_the_text_for_workers_finds_what_a_pass_over_the_lines_finds() {
        // The only `$` of the symbol is at the offset that the search subtracts.
        assert_eq!(WORKER.matches('$').count(), 1);
        assert_eq!(WORKER.find('$'), Some(WORKER_DOLLAR));
        for text in [
            CLOSURE_FUNCTIONS,
            "",
            "define i64 @tz.fn.$lambda.1() alwaysinline {\n}\n",
            // Several references in a line, one at the start of a line, `$` too near the start, and
            // text that is not ASCII in front of a `$`.
            "define internal i64 @tz.fn.$lambda.7(i64 %a) alwaysinline {\n}\n\
define i64 @tz_user(i64 %x) {\n  %p = select i1 %c, ptr @tz.fn.$lambda.7, ptr @tz.fn.$lambda.7\n\
@tz.fn.$lambda.7\n$lambda.7\n.$lambda.7 @tz.fn$lambda.7\néé$lambda.7 ééé@tz.fn.$lambda.7(\n\
  %q = call i64 @tz.fn.$lambda.(i64 %x) @tz.fn.$lambda.x @tz.fn.$lambda.7x\n}\n",
            "define internal i64 @tz.fn.$lambda.1(i64 %a) alwaysinline {\r\n}\r\n\
define i64 @f() {\r\n  call @tz.fn.$lambda.1()\r\n  call @tz.fn.$lambda.1()\r\n}\r\n",
            // The first line is a `define` line, the last has no line end, and the adapter is the
            // owner of the references that follow it up to the next `define`.
            "define internal i64 @tz.apply.$lambda.1.0(i64 %a) alwaysinline {\n  call @tz.fn.$lambda.1()\n\
}\n  call @tz.fn.$lambda.1()\ndefine i64 @f() {\n  call @tz.fn.$lambda.1()",
            "define i64 @f() {\n  call @tz.fn.$lambda.1() ; @tz.fn.$lambda.1",
        ] {
            assert_eq!(
                limit_worker_inlining(text.to_owned()),
                limit_worker_inlining_line_by_line(text.to_owned()),
                "{text}"
            );
        }
        // Text that is made of the lines that the emitter writes around workers, in any order.
        let lines = [
            "define internal i64 @tz.fn.$lambda.{n}(i64 %arg0) nounwind alwaysinline {",
            "define internal i64 @tz.apply.$lambda.{n}.{k}(i64 %a, ptr %env, i1 %b) nounwind alwaysinline {",
            "define internal i64 @\"tz.apply.$lambda.{n}.{k}\"(i64 %a) nounwind alwaysinline {",
            "define internal i64 @tz.fn.Main.f$mono.{n}(i64 %x) nounwind alwaysinline {",
            "define i64 @tz_user(i64 %x) {",
            "define i64 @tz_other(ptr %p) personality ptr @tz.fn.$lambda.{n} {",
            "  %v = call i64 @tz.fn.$lambda.{n}(i64 %x)",
            "  %p = select i1 %c, ptr @tz.fn.$lambda.{n}, ptr @tz.fn.$lambda.{k}",
            "  store ptr @tz.fn.$lambda.{n}, ptr %slot",
            "  %w = call i64 @tz.fn.Main.f$mono.{n}(i64 %x)",
            "  %é = call i64 @tz.apply.$lambda.{n}.0(i64 %x) ; é$lambda.{k}",
            "@tz.fn.$lambda.{n}",
            "  ret i64 %v",
            "}",
            "",
        ];
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |bound: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap() % bound
        };
        let mut changed = 0;
        for _ in 0..4000 {
            let mut text = String::new();
            for _ in 0..5 + next(36) {
                let line = lines[next(lines.len())]
                    .replace("{n}", &(1 + next(4)).to_string())
                    .replace("{k}", &next(2).to_string());
                text.push_str(&line);
                text.push('\n');
            }
            if next(4) == 0 {
                text.pop();
            }
            let limited = limit_worker_inlining(text.clone());
            assert_eq!(
                limited,
                limit_worker_inlining_line_by_line(text.clone()),
                "{text}"
            );
            changed += usize::from(limited != text);
        }
        assert!(changed > 100, "{changed} of the texts lose an attribute");
    }

    #[test]
    fn the_search_of_the_text_for_the_attribute_finds_what_a_pass_over_the_lines_finds() {
        type Selection = fn(&str) -> bool;
        let selections: [(&str, Selection); 4] = [
            ("closures", |symbol| {
                symbol.starts_with("@tz.apply.") || symbol.starts_with("@tz.fn.$lambda.")
            }),
            ("ending in 1 or 3", |symbol| symbol.ends_with(['1', '3'])),
            ("all", |_| true),
            ("none", |_| false),
        ];
        // The stripped text and the symbols that were asked about, in order, are the same.
        let check = |text: &str| {
            for (name, strip) in selections {
                let (mut asked, mut asked_in_lines) = (Vec::new(), Vec::new());
                let stripped = without_always_inline(text, |symbol| {
                    asked.push(symbol.to_owned());
                    strip(symbol)
                });
                let in_lines = without_always_inline_line_by_line(text, |symbol| {
                    asked_in_lines.push(symbol.to_owned());
                    strip(symbol)
                });
                assert_eq!(stripped, in_lines, "{name}: {text}");
                assert_eq!(asked, asked_in_lines, "{name}: {text}");
            }
        };
        for text in [
            CLOSURE_FUNCTIONS,
            "",
            " alwaysinline",
            "\n alwaysinline\n",
            "define i64 @f1() alwaysinline {\n}",
            "define i64 @f1() alwaysinline alwaysinline {\n}\n",
            // Lines that are not definitions, a quoted name with parentheses, text that is not ASCII
            // and the line ends of Windows.
            "attributes #0 = { alwaysinline }\ndeclare i64 @g1() alwaysinline\n  call i64 @f1() alwaysinline\n\
define i64 @\"q (r1)\"(i64 %x) alwaysinline {\n}\ndefine i64 @é1(i64 %x) alwaysinline é {\r\n}\r\n",
            "define i64 @f3(i64 %x) alwaysinline {\r\n  %é = add i64 %x, 1 ; alwaysinline\r\n}\r\n",
        ] {
            check(text);
        }
        let lines = [
            "define internal i64 @tz.fn.Main.f{n}(i64 %x) nounwind alwaysinline {",
            "define internal i64 @tz.fn.$lambda.{n}(i64 %x) nounwind alwaysinline {",
            "define internal i64 @tz.apply.$lambda.{n}.0(i64 %a) nounwind alwaysinline alwaysinline {",
            "define i64 @tz_user{n}(i64 %x) alwaysinline {",
            "define i64 @\"q (r){n}\"(i64 %x) nounwind alwaysinline {",
            "define i64 @tz_plain{n}(i64 %x) {",
            "declare i64 @tz_declared{n}() alwaysinline",
            "attributes #0 = { alwaysinline nounwind }",
            "  call i64 @tz.fn.Main.f{n}(i64 %x) alwaysinline",
            "  ret i64 %v ; é alwaysinline é",
            " alwaysinline",
            "}",
            "",
        ];
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = |bound: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap() % bound
        };
        let mut changed = 0;
        for _ in 0..3000 {
            let mut text = String::new();
            for _ in 0..3 + next(30) {
                text.push_str(&lines[next(lines.len())].replace("{n}", &(1 + next(4)).to_string()));
                text.push('\n');
            }
            if next(4) == 0 {
                text.pop();
            }
            check(&text);
            changed += usize::from(without_always_inline(&text, |_| true).is_some());
        }
        assert!(changed > 1000, "{changed} of the texts lose an attribute");
    }

    #[test]
    fn emits_explicit_tail_loop_and_checked_arithmetic() {
        let module = analyze(
            "fn rec sum(n: i64, acc: i64) -> i64 {
                if n == 0 { acc / 2 } else { sum(n - 1, acc + n) }
             }
             export fn run() -> i64 { sum(100, 0) }
             run()",
        )
        .unwrap();
        let ir = emit(&module, Entry::Console).unwrap();
        let body = ir
            .split("define internal i64 @tz.fn.Main.sum(")
            .nth(1)
            .unwrap()
            .split("\n}")
            .next()
            .unwrap();
        assert!(!body.contains("call i64 @tz.fn.Main.sum"));
        assert!(ir.contains("phi i64"));
        assert!(ir.contains("call void @llvm.trap()"));
        assert!(ir.contains("define i64 @tz_run()"));
        assert!(ir.contains("define i32 @main()"));
        assert!(!body.contains(" nsw "));
        assert!(!body.contains(" nuw "));
        assert_eq!(ir, emit(&module, Entry::Console).unwrap());
    }

    #[test]
    fn puts_array_storage_before_the_tail_loop() {
        let module = analyze(
            "fn rec f(n: i64, a: [i64]) -> i64 {
                let first = a[n & 1];
                if n == 0 { first } else { f(n - 1, [first, 2]) }
             }",
        )
        .unwrap();
        let ir = emit(&module, Entry::Library).unwrap();
        assert!(ir.find("alloca").unwrap() < ir.find("br label %loop").unwrap());
        let body = ir
            .split("define internal i64 @tz.fn.Main.f(")
            .nth(1)
            .unwrap()
            .split("\n}")
            .next()
            .unwrap();
        assert!(!body.contains("call i64 @tz.fn.Main.f"));
    }

    #[test]
    fn finds_the_programs_whose_stack_can_overflow() {
        let recursive =
            |source: &str| has_recursion(&emit(&checked(source), Entry::Console).unwrap());
        assert!(recursive(
            "fn rec depth(n: i64) -> i64 { if n == 0 { 0 } else { depth(n - 1) * 3 + n } }
             export fn run() -> i64 { depth(10) }
             run()"
        ));
        assert!(recursive(
            "fn rec even(n: i64) -> bool { if n == 0 { true } else { odd(n - 1) } }
             fn rec odd(n: i64) -> bool { if n == 0 { false } else { even(n - 1) } }
             export fn run() -> i64 { if even(10) { 1 } else { 0 } }
             run()"
        ));
        // A tail call becomes a loop, and a program without calls to itself has nothing to exhaust.
        assert!(!recursive(
            "fn rec sum(n: i64, acc: i64) -> i64 { if n == 0 { acc } else { sum(n - 1, acc + n) } }
             export fn run() -> i64 { sum(100, 0) }
             run()"
        ));
        assert!(!recursive("export fn run() -> i64 { 6 * 7 }\nrun()"));
        // Only the program's own functions count, whatever the text around them looks like.
        assert!(!has_recursion(
            "define internal i64 @tz_soft_format(i64 %x) {\nentry:\n  %v = call i64 @tz_soft_format(i64 %x)\n  ret i64 %v\n}\n"
        ));
        assert!(has_recursion(
            "define internal i64 @tz.fn.A(i64 %x) {\nentry:\n  %v = call i64 @tz.apply.B(i64 %x)\n  ret i64 %v\n}\n\
             define internal i64 @tz.apply.B(i64 %x) {\nentry:\n  %v = tail call i64 @tz.fn.A(i64 %x)\n  ret i64 %v\n}\n"
        ));
    }

    #[test]
    fn emits_portable_bool_abi_and_c_header() {
        let module = analyze("export fn invert(x: bool) -> bool { !x }").unwrap();
        let ir = emit(&module, Entry::Library).unwrap();
        assert!(ir.contains("define i32 @tz_invert(i32 %arg0)"));
        assert!(ir.contains("icmp ne i32 %arg0, 0"));
        assert!(header(&module).contains("int32_t tz_invert(int32_t arg0);"));
        assert!(emit(&module, Entry::Console).is_err());
    }

    fn checked(source: &str) -> CheckedModule {
        analyze(source)
            .unwrap_or_else(|error| panic!("{source}\n{}: {}", error.code, error.message))
    }

    fn library(source: &str) -> String {
        let module = checked(source);
        let ir = emit(&module, Entry::Library).unwrap();
        assert_eq!(ir, emit(&module, Entry::Library).unwrap(), "{source}");
        ir
    }

    /// `library` in the UTF-16 form of `string`, for a test that pins the text of that form's IR
    /// whatever `TSUZURI_STRINGS` says.
    fn library_utf16(source: &str) -> String {
        let module = checked(source);
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: false,
            wasm_simd128: false,
            debug_output: false,
            runtime_objects: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let ir = emit_with_strings(&module, options, StringForm::Utf16).unwrap();
        assert_eq!(
            ir,
            emit_with_strings(&module, options, StringForm::Utf16).unwrap(),
            "{source}"
        );
        ir
    }

    #[test]
    fn emits_distinct_string_literals_and_indexing() {
        let ir = library(
            "def wide :: i64 -> i16u\nfn wide index = { let text = \"A😀\"; text[index] }\n\
             def narrow :: i64 -> i8u\nfn narrow index = { let text = u8\"A😀\"; text[index] }\n\
             def moved :: utf8string\nfn moved = { let text = u8\"A😀\"; text }\n\
             def ordered :: string -> string -> bool\nfn ordered left right = left < right\n\
             def same :: utf8string -> utf8string -> bool\nfn same left right = left == right",
        );
        assert!(ir.contains("constant [3 x i16] [i16 65, i16 55357, i16 56832]"));
        assert!(ir.contains("constant [5 x i8] c\"\\41\\F0\\9F\\98\\80\""));
        for (function, element) in [("wide", "i16"), ("narrow", "i8")] {
            let start = format!("define internal {element} @tz.fn.Main.{function}(");
            let body = ir
                .split(&start)
                .nth(1)
                .unwrap()
                .split("\n}")
                .next()
                .unwrap();
            assert!(body.contains("icmp ult i64"));
            assert!(body.contains(&format!("getelementptr inbounds {element},")));
            assert!(body.contains(&format!("load {element},")));
        }
        assert!(ir.contains("call %tz.utf8string @tz.utf8string.new("));
        assert!(ir.contains("call i32 @tz.string.compare("));
        assert!(ir.contains("call i1 @tz.utf8string.equal("));
        assert_eq!(ir.matches("declare void @llvm.trap()").count(), 1);
    }

    #[test]
    fn emits_utf16_display_and_ascii_parse() {
        let ir = library_utf16(
            "let bytes = u8\"42\"\n\
             let text = Display.display ref bytes\n\
             let consumed = to_string bytes\n\
             let number = to_string 42\n\
             let parsed: Maybe<f64> = Parse.parse ref number\n\
             let truth = to_string true\n\
             let parsed_bool: Maybe<bool> = Parse.parse ref truth\n0",
        );
        for (name, consumed) in [("display", false), ("to_string", true)] {
            let start = format!("define internal %tz.string @tz.builtin.{name}.utf8string(");
            let body = ir
                .split(&start)
                .nth(1)
                .unwrap()
                .split("\n}")
                .next()
                .unwrap();
            assert!(body.contains("call %tz.string @tz.string.from_utf8("));
            assert_eq!(body.contains("call void @tz.free(ptr %data)"), consumed);
        }
        // An integer is shown by the integer formatter, which writes into a stack buffer whose
        // start the call computes; a float is parsed by the numeric runtime from an ASCII copy.
        assert!(ir.contains("call i32 @tz.integer.format(ptr %end, i64 %wide, i1 true)"));
        assert!(ir.contains("call %tz.string @tz.string.from_ascii(ptr %text, i64 %length)"));
        assert!(ir.contains("constant [4 x i16] [i16 116, i16 114, i16 117, i16 101]"));
        assert!(ir.contains("call i1 @tz.string.to_ascii(ptr %buffer, ptr %data, i64 %length)"));
        assert!(ir.contains("br i1 %ascii, label %parse, label %none"));
        assert!(ir.contains("call i32 @tz_soft_parse(ptr %slot, ptr %buffer, i64 %length"));
        assert_eq!(ir.matches("declare void @llvm.trap()").count(), 1);
    }

    #[test]
    fn applies_multi_argument_constrained_builtins_like_functions() {
        let add = "define internal i32 @tz.builtin.Int.test_add.i32(i32 %x, i32 %y) nounwind";
        for source in [
            "export def f :: i32 -> i32\nfn f x = Int.test_add x 1i32",
            "export def f :: i32 -> i32\nfn f x = {\n    let add = Int.test_add x;\n    add 2i32\n}",
            "export def f :: i32 -> i32\nfn f x = x |> Int.test_add 3i32",
            "def twice :: (i32 -> i32 -> i32) -> i32 -> i32\nfn twice g x = g x x\n\
             export def f :: i32 -> i32\nfn f x = twice Int.test_add x",
        ] {
            let ir = library(source);
            assert_eq!(ir.matches(add).count(), 1, "{source}\n{ir}");
            assert!(ir.contains("add i32 %x, %y"), "{source}");
        }
        // A generic higher-order function receives one instance per type.
        let ir = library(
            "def apply :: ('a -> 'a -> 'a) -> 'a -> 'a\nfn apply g x = g x x\n\
             export def small :: i32 -> i32\nfn small x = apply Int.test_add x\n\
             export def large :: i64 -> i64\nfn large x = apply Int.test_add x\n\
             export def again :: i32 -> i32\nfn again x = Int.test_add x x",
        );
        assert_eq!(ir.matches(add).count(), 1, "{ir}");
        assert_eq!(
            ir.matches("define internal i64 @tz.builtin.Int.test_add.i64(i64 %x, i64 %y)")
                .count(),
            1,
            "{ir}"
        );
        let error = analyze("def f :: f64 -> f64\nfn f x = Int.test_add x x").unwrap_err();
        assert_eq!(error.code, "E1005", "{}", error.message);
    }

    #[test]
    fn solves_unsigned_and_widened_builtin_results_at_call_sites() {
        let ir = library(
            "export def unsigned :: i32 -> i32u\nfn unsigned x = Int.test_unsigned x\n\
             export def widen :: i32 -> i64\nfn widen x = Int.test_widen x\n\
             def widen_unsigned :: i64u -> i128u\nfn widen_unsigned x = x |> Int.test_widen\n\
             let defaulted: i64 = Int.test_widen 1\nlet long: i128 = Int.test_widen 1l\n0",
        );
        for definition in [
            "define internal i32 @tz.builtin.Int.test_unsigned.i32(i32 %x) nounwind",
            "define internal i64 @tz.builtin.Int.test_widen.i32(i32 %x) nounwind",
            "define internal i128 @tz.builtin.Int.test_widen.i64u(i64 %x) nounwind",
            "define internal i128 @tz.builtin.Int.test_widen.i64(i64 %x) nounwind",
        ] {
            assert_eq!(ir.matches(definition).count(), 1, "{definition}\n{ir}");
        }
        assert!(ir.contains("sext i32 %x to i64"));
        assert!(ir.contains("zext i64 %x to i128"));
        for (source, code, message) in [
            (
                "def f :: i32 -> i32\nfn f x = Int.test_unsigned x",
                "E1003",
                "",
            ),
            ("let x: i128 = Int.test_widen 1\n0", "E1003", ""),
            (
                "def f :: i128 -> i128\nfn f x = Int.test_widen x",
                "E1005",
                "128-bit integers have no wider integer type",
            ),
            (
                "def f :: Integer<'a> => 'a -> 'a\nfn f x = {\n    let _ = Int.test_widen x;\n    x\n}",
                "E1015",
                "generic code cannot use it",
            ),
            (
                "def f :: f64 -> f64\nfn f x = Int.test_unsigned x",
                "E1005",
                "Integer<f64>",
            ),
        ] {
            let error = analyze(source).expect_err(source);
            assert_eq!(error.code, code, "{source}\n{}", error.message);
            assert!(
                error.message.contains(message),
                "{source}\n{}",
                error.message
            );
        }
    }

    #[test]
    fn emits_one_unreachable_instance_per_result_type() {
        let ir = library(
            "export def f :: bool -> i64\nfn f b = if b then 1 else unreachable ()\n\
             export def g :: bool -> i64\nfn g b = if b then 2 else unreachable ()\n\
             def h :: bool -> string\nfn h b = if b then \"x\" else unreachable ()\n\
             def u :: bool -> utf8string\nfn u b = if b then u8\"x\" else unreachable ()",
        );
        for definition in [
            "define internal i64 @tz.builtin.unreachable.i64(i8 %unit) noreturn nounwind",
            "define internal %tz.string @tz.builtin.unreachable.string(i8 %unit) noreturn nounwind",
            "define internal %tz.utf8string @tz.builtin.unreachable.utf8string(i8 %unit) noreturn nounwind",
        ] {
            assert_eq!(ir.matches(definition).count(), 1, "{definition}\n{ir}");
        }
        let library = library("export def answer :: i64\nfn answer = 42");
        assert!(!library.contains("@tz.builtin."), "{library}");
        assert!(!library.contains("@tz.fn.Math."), "{library}");
        assert!(!library.contains("@tz.string."), "{library}");
        assert!(!library.contains("@tz.utf8string."), "{library}");
    }

    const HEAP_LIMIT_LINES: [&str; 3] = [
        "  %fits = icmp ule i64 %size, 16777184",
        "  %within = icmp ule i32 %end, 16777216",
        "  %fits = icmp ule i64 %new_size, 16777184",
    ];

    #[test]
    fn passes_insert_before_a_personality() {
        // M05: the stack probe goes before the personality of a boundary's helper (and before the
        // debug location or the brace of any other header, as before).
        let helper = "define internal { i1, ptr } @tz.objc.boundary.0(ptr %a0) noinline nounwind personality ptr @__objc_personality_v0 {\nentry:\n  ret { i1, ptr } zeroinitializer\n}\n";
        assert!(with_stack_probes(helper.to_owned(), true).starts_with(
            "define internal { i1, ptr } @tz.objc.boundary.0(ptr %a0) noinline nounwind \"probe-stack\"=\"inline-asm\" personality ptr @__objc_personality_v0 {\n"
        ));
        for (header, at) in [
            ("define void @f() nounwind personality ptr @p {", Some(25)),
            ("define void @f() nounwind !dbg !7 {", Some(25)),
            ("define void @f() nounwind {", Some(25)),
        ] {
            assert_eq!(header_insertion(header), at, "{header}");
        }
        // The helper brackets its invoke and declares the bracket's functions: the pass that
        // brackets extern calls does not declare them a second time.
        let ir = "declare void @tsuzuri_tz_blocking_enter()\ndeclare void @tsuzuri_tz_blocking_exit()\ndeclare void @ext()\ndefine internal void @h() {\nentry:\n  call void @tsuzuri_tz_blocking_enter()\n  call void @tsuzuri_tz_blocking_exit()\n  call void @ext()\n  ret void\n}\n";
        let output = with_blocking_externs(
            ir.to_owned(),
            &BTreeSet::from(["ext".to_owned()]),
            &BTreeSet::new(),
        );
        assert!(duplicate_declarations(&output).is_empty(), "{output}");
        assert!(output.contains("  call void @tsuzuri_tz_blocking_enter()\n  call void @ext()\n  call void @tsuzuri_tz_blocking_exit()\n"));
    }

    #[test]
    fn unique_declarations_keep_the_first_and_leave_clean_ir_unchanged() {
        // IR without a repeated symbol is returned byte for byte, with or without a final newline.
        for clean in [
            "",
            "declare i32 @f(i32)\ndeclare void @g()\n",
            "declare i32 @f(i32)\ndeclare void @g()",
            "; comment\n\n  declare i32 @indented(i32)\ndefine i32 @f(i32 %x) {\n  ret i32 %x\n}\r\n",
            "declare i32 @\"quoted\"(i32)\ndeclare i32 @\"quoted\"(i32)\n",
        ] {
            assert!(duplicate_declarations(clean).is_empty(), "{clean:?}");
            assert_eq!(unique_declarations(clean.to_owned()), clean);
        }
        // The first declaration stays whatever its attributes are; the other lines keep their order.
        let repeated = "; head\ndeclare i32 @f(i32)\n\ndefine i32 @h(i32 %x) {\n  ret i32 %x\n}\n\
                        declare void @g()\ndeclare i32 @f(i32) #3\n; tail\ndeclare void @g() #4\ndeclare i32 @k(i32) #3";
        assert_eq!(duplicate_declarations(repeated), ["f", "g"]);
        assert_eq!(
            unique_declarations(repeated.to_owned()),
            "; head\ndeclare i32 @f(i32)\n\ndefine i32 @h(i32 %x) {\n  ret i32 %x\n}\n\
             declare void @g()\n; tail\ndeclare i32 @k(i32) #3"
        );
        // A repeat with a different attribute group, or Windows line endings, is still a repeat.
        let windows = "declare i32 @f(i32) #1\r\ndeclare i32 @f(i32)\r\nret\r\n";
        assert_eq!(duplicate_declarations(windows), ["f"]);
        assert_eq!(
            unique_declarations(windows.to_owned()),
            "declare i32 @f(i32) #1\r\nret\r\n"
        );
        // A `declare` and a `define` of one name are not this function's business.
        let mixed = "declare i32 @f(i32)\ndefine i32 @f(i32 %x) {\n  ret i32 %x\n}\n";
        assert!(duplicate_declarations(mixed).is_empty());
        assert_eq!(unique_declarations(mixed.to_owned()), mixed);
    }

    #[test]
    fn number_formatting_keeps_the_generated_intrinsic_declarations() {
        // A float is shown by the numeric runtime, which declares `llvm.smin.i32` too; an
        // integer is not (it has a runtime of its own, without declarations).
        let ir = library(
            "def run :: i32 -> i32 -> f64 -> string\n\
             fn run left right x = {\n    let low = Int.min left right;\n    to_string (x + (low as f64))\n}",
        );
        // The runtime of the number formatting is linked, and it declares `llvm.smin.i32` too.
        assert!(ir.contains("define weak hidden i32 @tz_soft_format("));
        assert!(duplicate_declarations(&ir).is_empty());
        // The generated code's declaration wins; the runtime's carried an attribute group.
        assert_eq!(
            ir.matches("declare i32 @llvm.smin.i32(i32, i32)\n").count(),
            1
        );
        assert!(!ir.contains("declare i32 @llvm.smin.i32(i32, i32) #"));
    }

    #[test]
    fn integers_are_shown_without_the_numeric_runtime() {
        let ir = library(
            "def run :: i32 -> i8u -> i128 -> string\n\
             fn run left right wide = to_string left + to_string right + to_string wide",
        );
        assert!(ir.contains("define internal i32 @tz.integer.format("));
        assert!(ir.contains("define internal i32 @tz.integer.format128("));
        assert!(ir.contains("call i32 @tz.integer.format(ptr %end, i64 %wide, i1 true)"));
        assert!(ir.contains("call i32 @tz.integer.format(ptr %end, i64 %wide, i1 false)"));
        assert!(ir.contains("call i32 @tz.integer.format128(ptr %end, i128 %x, i1 true)"));
        // Nothing of the numeric runtime: no formatter and no intrinsic declaration.
        assert!(!ir.contains("tz_soft_"), "{ir}");
        assert!(!ir.contains("tz_bid"), "{ir}");
        // A float or a decimal, parsed or shown, still links it.
        for source in [
            "def run :: f64 -> string\nfn run x = to_string x",
            "def run :: string -> Maybe<f64>\nfn run text = Parse.parse ref text",
            "def run :: string -> Maybe<d64>\nfn run text = Parse.parse ref text",
        ] {
            let emitted = library(source);
            assert!(
                emitted.contains("tz_soft_") || emitted.contains("tz_bid"),
                "{source}"
            );
        }
    }

    #[test]
    fn the_integer_runtime_avoids_the_words_that_tests_search_for() {
        // The tests that forbid fast-math flags search IR text for these words, and the tests of
        // the numeric runtime for its symbols; the integer runtime is part of that text.
        let runtime = include_str!("runtime/integer.ll");
        for word in [
            "fast", "contract", "reassoc", "fmuladd", "tz_soft_", "llvm.fma",
        ] {
            assert!(!runtime.contains(word), "{word}");
        }
    }

    #[test]
    fn runtime_pieces_end_with_a_newline() {
        // The emitter joins the runtime pieces as they are (`RuntimeSymbols::append`, `push_str`),
        // and the passes that read the IR line by line take a function for a line that starts with
        // `define ` and its end for a line that is `}`. A piece that ended without a line break
        // would put the next piece on the line of its last brace (`}define ...`), where those passes
        // miss the function (TZ15).
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/runtime");
        let mut pieces: Vec<std::path::PathBuf> = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "ll"))
            .collect();
        pieces.sort();
        assert!(pieces.len() > 30, "{pieces:?}");
        let unterminated: Vec<String> = pieces
            .iter()
            .filter(|path| !std::fs::read(path).unwrap().ends_with(b"\n"))
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(
            unterminated.is_empty(),
            "runtime pieces without a final newline: {unterminated:?}"
        );
    }

    #[test]
    fn integers_are_parsed_and_formatted_by_spec_without_the_numeric_runtime() {
        let ir = library_utf16(
            "def narrow :: &string -> Maybe<i8>\nfn narrow text = Parse.parse text\n\
             def unsigned :: &string -> Maybe<i32u>\nfn unsigned text = Parse.parse text\n\
             def whole :: &string -> Maybe<i64>\nfn whole text = Parse.parse text\n\
             def wide :: &string -> Maybe<i128u>\nfn wide text = Parse.parse text\n\
             def specs :: i32 -> i8u -> i128u -> string\n\
             fn specs a b c = $\"{a:+}{b:x}{c:b}\"",
        );
        // The parser reads the UTF-16 text itself and stores the result as an i64 (an i128 for a
        // 128-bit integer), which the load narrows.
        assert!(ir.contains(
            "call i1 @tz.integer.parse(ptr %data, i64 %length, i32 8, i1 true, ptr %slot)"
        ));
        assert!(ir.contains(
            "call i1 @tz.integer.parse(ptr %data, i64 %length, i32 32, i1 false, ptr %slot)"
        ));
        assert!(ir.contains(
            "call i1 @tz.integer.parse(ptr %data, i64 %length, i32 64, i1 true, ptr %slot)"
        ));
        assert!(
            ir.contains(
                "call i1 @tz.integer.parse128(ptr %data, i64 %length, i1 false, ptr %slot)"
            )
        );
        assert!(ir.contains("%value = trunc i64 %wide to i8\n"));
        assert!(ir.contains("%value = trunc i64 %wide to i32\n"));
        assert!(ir.contains("%value = load i64, ptr %slot\n"));
        assert!(ir.contains("%value = load i128, ptr %slot\n"));
        // The format specs take the value extended to 64 bits, or the i128, and the flags of a hole.
        assert!(ir.contains("call i32 @tz.integer.spec(ptr "), "{ir}");
        assert!(ir.contains("call i32 @tz.integer.spec128(ptr "), "{ir}");
        assert!(ir.contains("i1 true, i32 1)"), "plus: {ir}");
        assert!(ir.contains("i1 false, i32 48)"), "hexadecimal: {ir}");
        assert!(ir.contains("i1 false, i32 96)"), "binary: {ir}");
        // No numeric runtime, no ASCII copy of the text, and no 4 KiB buffer for it.
        assert!(!ir.contains("tz_soft_"), "{ir}");
        assert!(!ir.contains("call i1 @tz.string.to_ascii"), "{ir}");
        // A float's spec still uses it.
        let ir = library("def run :: f64 -> string\nfn run x = $\"{x:.2}\"");
        assert!(ir.contains("call i32 @tz_soft_format_spec("), "{ir}");
        assert!(!ir.contains("tz.integer."), "{ir}");
    }

    #[test]
    fn wasm_heap_limit_lines_are_unique() {
        let heap = include_str!("runtime/heap-wasm.ll");
        let heap64 = include_str!("runtime/heap-wasm64.ll");
        let threads = include_str!("runtime/heap-wasm-threads.ll");
        for target in HEAP_LIMIT_LINES {
            assert_eq!(heap.lines().filter(|line| *line == target).count(), 1);
            assert_eq!(threads.lines().filter(|line| *line == target).count(), 0);
            let target64 = target.replace("i32 %end", "i64 %end");
            assert_eq!(heap64.lines().filter(|line| *line == target64).count(), 1);
        }
        assert!(!heap64.contains("i32 %end"));
    }

    #[test]
    fn wasm_heap_limit_above_2_gib_compares_the_remaining_room() {
        let heap = include_str!("runtime/heap-wasm.ll");
        let rewritten = with_wasm_heap_limit(heap.to_owned(), 4294901760);
        assert!(rewritten.contains(
            "  %end = add i32 %begin, %needed\n  %room = sub i32 4294901760, %begin\n  %within = icmp ule i32 %needed, %room\n"
        ));
        assert_eq!(rewritten.matches("4294901728\n").count(), 2);
        assert_eq!(rewritten.lines().count(), heap.lines().count() + 1);
        let at_2_gib = with_wasm_heap_limit(heap.to_owned(), 1 << 31);
        assert!(at_2_gib.contains("  %within = icmp ule i32 %end, 2147483648\n"));
        let heap64 = include_str!("runtime/heap-wasm64.ll");
        let rewritten = with_wasm_heap_limit(heap64.to_owned(), 1 << 34);
        assert!(rewritten.contains("  %within = icmp ule i64 %end, 17179869184\n"));
        assert_eq!(rewritten.matches("17179869152\n").count(), 2);
        assert_eq!(rewritten.lines().count(), heap64.lines().count());
    }

    #[test]
    fn heap_traps_are_only_in_the_allocation_entry_points() {
        // `traps::runtime_kind` names these functions: a trap in a helper would be a numeric runtime trap.
        for (name, heap) in [
            ("heap-wasm.ll", include_str!("runtime/heap-wasm.ll")),
            ("heap-wasm64.ll", include_str!("runtime/heap-wasm64.ll")),
        ] {
            for function in heap.split("\ndefine ").skip(1) {
                let header = function.lines().next().unwrap();
                let traps = function.matches("call void @llvm.trap()").count() > 0;
                let allocation = header.contains("@tz.alloc(") || header.contains("@tz.realloc(");
                assert_eq!(traps, allocation, "{name}: {header}");
            }
            for entry in ["@tz.alloc(", "@tz.free(", "@tz.realloc("] {
                let defines = heap
                    .lines()
                    .filter(|line| line.starts_with("define ") && line.contains(entry))
                    .count();
                assert_eq!(defines, 1, "{name}: {entry}");
            }
        }
    }

    #[test]
    fn threads_heap_traps_report_allocation_failures() {
        let source = "export def make :: i64 -> i64\nfn make count = { let values = new [i64](count, n -> n); values[count - 1] }";
        let module = checked(source);
        let sources = [TrapSource {
            path: "Main.tz",
            text: source,
        }];
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: true,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let output = emit_wasm_build(
            &module,
            options,
            &sources,
            None,
            true,
            true,
            false,
            false,
            false,
            &|_| TrapNumbering::Dense,
        )
        .unwrap();
        // The wrappers of the threads runtime and the unlocked heap define each entry point once.
        for name in [
            "tz.alloc",
            "tz.free",
            "tz.realloc",
            "tz.heap.alloc.unlocked",
            "tz.heap.free.unlocked",
            "tz.heap.realloc.unlocked",
        ] {
            let defines = output
                .ir
                .lines()
                .filter(|line| line.starts_with("define ") && line.contains(&format!("@{name}(")))
                .count();
            assert_eq!(defines, 1, "{name}");
        }
        // The trap of the unlocked functions is an allocation failure, not a numeric runtime trap.
        for name in ["tz.heap.alloc.unlocked", "tz.heap.realloc.unlocked"] {
            let body = output
                .ir
                .split(&format!("define internal ptr @{name}("))
                .nth(1)
                .unwrap()
                .split("\n}")
                .next()
                .unwrap();
            let reports = body
                .lines()
                .filter(|line| line.contains("@tz.trap.report("))
                .count();
            // The heap runs under the context of its caller: the site is the caller's plus the kind.
            let kinds: Vec<u32> = body
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .strip_prefix("%tz.trap.")?
                        .split_once(" = add i32 %tz.context, ")?
                        .1
                        .parse()
                        .ok()
                })
                .collect();
            assert_eq!(reports, 1, "{name}");
            assert_eq!(kinds, [TrapKind::AllocationFailure as u32], "{name}");
        }
    }

    #[test]
    fn stack_checks_follow_static_allocas_in_every_definition() {
        let ir = "@text = constant [8 x i8] c\"define {\"\ndeclare void @external()\ndefine internal i64 @a(i64 %x) nounwind {\nentry:\n  ret i64 %x\n}\ndefine void @b() {\n  ret void\n}\ndefine i32 @c() {\n0: ; entry\n  ret i32 0\n}\ndefine i32 @tsuzuri_overflow_count() nounwind {\nentry:\n  ret i32 1\n}\n";
        let call = "  call void @tz.stack.check()\n";
        for bounds in [
            StackBounds::Main,
            StackBounds::Workers,
            StackBounds::Switched,
        ] {
            let workers = bounds != StackBounds::Main;
            let checked = with_stack_checks(ir.to_owned(), bounds);
            // Only the bounds that the host sets once are invariant (Copilot on #90).
            assert_eq!(
                checked.matches("!invariant.load").count(),
                if bounds == StackBounds::Workers { 2 } else { 0 }
            );
            assert!(checked.contains(&format!("nounwind {{\nentry:\n{call}  ret i64 %x")));
            assert!(checked.contains(&format!("@b() {{\n{call}  ret void")));
            assert!(checked.contains(&format!("@c() {{\n0: ; entry\n{call}  ret i32 0")));
            assert_eq!(checked.matches(call).count(), 3);
            assert_eq!(
                checked
                    .matches("define internal void @tz.stack.check()")
                    .count(),
                1
            );
            assert!(checked.contains("add i32 %base, 4096"));
            assert_eq!(
                checked.contains("@tsuzuri_stack_top = addrspace(1) global i32 0"),
                workers
            );
            assert!(checked.replace(call, "").starts_with(ir));
            assert_eq!(
                checked
                    .matches("declare ptr @llvm.frameaddress.p0(i32 immarg)")
                    .count(),
                1
            );
        }
        let allocas = "define void @d(i64 %n) {\nentry:\n  %slot = alloca i64, align 16\n  store i64 %n, ptr %slot\n  %buffer = alloca [128 x i8], align 16\n  %dynamic = alloca i8, i64 %n, align 16\n  br label %next\nnext:\n  %late = alloca i8, align 1\n  ret void\n}\n";
        assert!(with_stack_checks(allocas.to_owned(), StackBounds::Main).starts_with(&format!(
            "define void @d(i64 %n) {{\nentry:\n  %slot = alloca i64, align 16\n  %buffer = alloca [128 x i8], align 16\n{call}  store i64 %n, ptr %slot\n  %dynamic = alloca i8, i64 %n, align 16\n  br label %next\nnext:\n  %late = alloca i8, align 1\n  ret void\n}}\n"
        )));
    }

    #[test]
    fn wasm_heap_limit_default_is_identity() {
        let heap = include_str!("runtime/heap-wasm.ll");
        for text in [heap.to_owned(), heap.replace('\n', "\r\n")] {
            assert_eq!(with_wasm_heap_limit(text.clone(), 16777216), text);
        }
    }

    #[test]
    fn wasm_heap_limit_rewrites_whole_lines_only() {
        let constant =
            "@s = private constant [39 x i8] c\"  %within = icmp ule i32 %end, 16777216\"";
        let heap = format!("{constant}\n{}", include_str!("runtime/heap-wasm.ll"));
        for (text, ending) in [(heap.clone(), "\n"), (heap.replace('\n', "\r\n"), "\r\n")] {
            let rewritten = with_wasm_heap_limit(text.clone(), 67108864);
            let (first, body) = rewritten.split_once(ending).unwrap();
            assert_eq!(first, constant);
            for line in [
                "  %fits = icmp ule i64 %size, 67108832",
                "  %within = icmp ule i32 %end, 67108864",
                "  %fits = icmp ule i64 %new_size, 67108832",
            ] {
                assert_eq!(
                    body.matches(&format!("{line}{ending}")).count(),
                    1,
                    "{line}"
                );
            }
            assert!(!body.contains("16777184") && !body.contains("16777216"));
            assert_eq!(
                rewritten.matches(ending).count(),
                text.matches(ending).count()
            );
            assert_eq!(rewritten.matches('\n').count(), text.matches('\n').count());
            let restored = rewritten
                .replace("67108832", "16777184")
                .replace("67108864", "16777216");
            assert_eq!(restored, text);
        }
    }

    /// `canonical_type` and `mangled_type` are injective on codegen identities (A29): every type
    /// below differs from another only in purity, the parameter conventions (stored as written, so
    /// `[Read]` and `[Read, Own]` differ), reference mutability, the shared kind, the dyn markers
    /// and region, a fixed length, or integer signedness, and each also appears as the argument of
    /// a record, a `Vec`, and a function. Types whose identities differ are spelled differently,
    /// and the convention variants of a type have its identity and spelling.
    #[test]
    fn canonical_types_are_injective_and_mangled_types_are_identifiers() {
        use crate::check::{DynType, FunctionParameters, ParameterConvention};
        use ParameterConvention::{Mut, Own, Read};
        // The anonymous union synthesizes its declarations (A24).
        let module =
            analyze("record Box<'a> { value: 'a }\ndef f :: (i64 | string) -> i64 = \\v -> 0\n0")
                .unwrap();
        let record = module
            .records
            .iter()
            .position(|record| record.name == "Main.Box")
            .unwrap();
        let anonymous = |members: Vec<Type>| {
            let id = module
                .unions
                .iter()
                .position(|union| union.name == format!("$anonymous.Union${}", members.len()))
                .unwrap();
            Type::Union(id, members.into())
        };
        let function = |types: Vec<Type>, conventions: &[ParameterConvention], pure, result| {
            Type::Function(
                Box::new(FunctionParameters {
                    types,
                    conventions: conventions.into(),
                    pure,
                }),
                Box::new(result),
            )
        };
        let mut leaves = vec![
            Type::I64,
            Type::Integer(64, false),
            Type::I32,
            Type::F64,
            Type::Binary(32),
            Type::Decimal(64),
            Type::Bool,
            Type::Unit,
            Type::Char,
            Type::Utf8Char,
            Type::String,
            Type::Utf8String,
            Type::Handle("Main.File".into(), HandleKind::Owned),
            Type::Tuple(Vec::new()),
            Type::Tuple(vec![Type::I64]),
            Type::Tuple(vec![Type::I64, Type::I64]),
        ];
        for members in [
            vec![Type::I64, Type::String],
            vec![Type::I64, Type::Bool],
            vec![Type::Bool, Type::I64],
            vec![Type::I64, Type::Bool, Type::String],
            vec![Type::Bool, Type::Record(record, vec![Type::I64].into())],
            vec![Type::Tuple(vec![Type::I64, Type::I64]), Type::Unit],
        ] {
            leaves.push(anonymous(members));
        }
        for length in [2, 3] {
            leaves.push(Type::FixedArray(
                Box::new(Type::I64),
                Box::new(Type::Length(length)),
            ));
        }
        for classes in [&["Main.Show"][..], &["Main.Show", "Main.Size"]] {
            for markers in 0..8 {
                leaves.push(Type::Dyn(Box::new(DynType {
                    classes: classes.iter().map(|name| (*name).into()).collect(),
                    copy: markers & 1 != 0,
                    send: markers & 2 != 0,
                    borrowed: markers & 4 != 0,
                })));
            }
        }
        for pure in [false, true] {
            for conventions in [
                &[][..],
                &[Read],
                &[Mut],
                &[Own],
                &[Own, Read],
                &[Read, Own],
                &[Read, Read],
                &[Own, Mut],
            ] {
                leaves.push(function(
                    vec![Type::I64, Type::String],
                    conventions,
                    pure,
                    Type::I64,
                ));
            }
            leaves.push(function(vec![Type::I64], &[], pure, Type::I64));
            leaves.push(function(Vec::new(), &[], pure, Type::I64));
            // A curried result stays nested only when one of the two is pure.
            leaves.push(function(
                vec![Type::I64],
                &[],
                pure,
                function(vec![Type::I64], &[], !pure, Type::I64),
            ));
        }
        let mut types = leaves.clone();
        for leaf in &leaves {
            types.push(Type::Reference(Box::new(leaf.clone()), false));
            types.push(Type::Reference(Box::new(leaf.clone()), true));
            for kind in SharedKind::ALL {
                types.push(Type::Shared(Box::new(leaf.clone()), kind));
            }
            types.push(Type::Array(Box::new(leaf.clone())));
            types.push(Type::ArrayView(Box::new(leaf.clone())));
            types.push(Type::List(Box::new(leaf.clone())));
            types.push(Type::Vec(Box::new(leaf.clone())));
            types.push(Type::Once(Box::new(leaf.clone())));
            types.push(Type::Record(record, vec![leaf.clone()].into()));
            types.push(function(vec![leaf.clone()], &[], false, Type::Unit));
            types.push(function(vec![leaf.clone()], &[Read], true, Type::Unit));
            types.push(function(Vec::new(), &[], false, leaf.clone()));
        }
        for ty in &types {
            let identity = codegen_identity(ty);
            assert_eq!(codegen_identity(&identity), identity);
            assert_eq!(
                canonical_type(ty, &module),
                canonical_type(&identity, &module)
            );
        }
        let distinct: BTreeSet<Type> = types.iter().map(codegen_identity).collect();
        let mut canonical = BTreeMap::new();
        let mut mangled = BTreeMap::new();
        for ty in &distinct {
            let name = canonical_type(ty, &module);
            if let Some(other) = canonical.insert(name.clone(), ty) {
                panic!("{other:?} and {ty:?} are both spelled {name}");
            }
            let symbol = mangled_type(ty, &module);
            assert!(
                symbol
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '$' | '.' | '_')),
                "{symbol} is not an LLVM identifier"
            );
            if let Some(other) = mangled.insert(symbol.clone(), ty) {
                panic!("{other:?} and {ty:?} are both mangled {symbol}");
            }
        }
        assert!(distinct.len() > 500, "{} types", distinct.len());
        // `$` in the synthesized names is followed by a lowercase letter or a digit (A24).
        assert_eq!(
            mangled_type(&anonymous(vec![Type::I64, Type::String]), &module),
            "$anonymous.Union$2$Li64$Cstring$R"
        );
        // Functions with the default purity keep their spelling.
        assert_eq!(
            canonical_type(&function(vec![Type::I64], &[], false, Type::I64), &module),
            "fn[i64->i64]"
        );
        assert_eq!(
            mangled_type(&function(vec![Type::I64], &[], true, Type::I64), &module),
            "pure.fn$Li64$Ai64$R"
        );
        assert_eq!(
            canonical_type(
                &function(
                    vec![Type::I64, Type::String],
                    &[Own, Mut],
                    false,
                    Type::Unit
                ),
                &module
            ),
            "fn[i64,string->unit]"
        );
        // The convention variants are one identity, nested in a record too; purity stays apart.
        let boxed = |ty: Type| Type::Record(record, vec![ty].into());
        let read = boxed(function(vec![Type::String], &[Read], false, Type::I64));
        let plain = boxed(function(vec![Type::String], &[], false, Type::I64));
        let pure = boxed(function(vec![Type::String], &[Read], true, Type::I64));
        assert_ne!(read, plain);
        assert_eq!(codegen_identity(&read), plain);
        assert_eq!(
            codegen_identity(&pure),
            boxed(function(vec![Type::String], &[], true, Type::I64))
        );
        assert_ne!(codegen_identity(&pure), plain);
    }

    #[test]
    fn windows_trap_report_falls_back_to_the_debugger() {
        let source = "def divide :: i64 -> i64\nfn divide x = 10 / x\ndivide 0\n";
        let module = analyze(source).unwrap();
        let sources = [TrapSource {
            path: "Main.tz",
            text: source,
        }];
        let options = EmitOptions {
            entry: Entry::Console,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        for numbering in [TrapNumbering::Dense, TrapNumbering::Stable] {
            for debug_info in [false, true] {
                for optimized in [false, true] {
                    if !debug_info && optimized {
                        continue;
                    }
                    let base = if debug_info {
                        emit_with_debug_info_numbered(
                            &module,
                            options,
                            &sources,
                            optimized,
                            true,
                            &|_| numbering,
                        )
                        .unwrap()
                        .ir
                    } else {
                        emit_with_trap_info_numbered(&module, options, &sources, &|_| numbering)
                            .unwrap()
                            .ir
                    };
                    assert!(!base.contains("@GetStdHandle"));
                    assert!(!base.contains("@tz.debugger.write("));
                    let win = windows_abi(base.clone(), &module, true);
                    assert_eq!(win, windows_abi(base.clone(), &module, true));
                    assert_eq!(win, windows_abi(base.replace('\n', "\r\n"), &module, true));
                    let win_obj = windows_abi(base.clone(), &module, false);
                    assert_eq!(win_obj, windows_abi(base, &module, false));
                    assert!(win.contains("call void @tsuzuri_trap_install()"));
                    assert!(win.contains("define internal i32 @tz.trap.veh(ptr %info)"));
                    assert!(win.contains("call void @llvm.trap()"));
                    assert!(!win_obj.contains("call void @llvm.trap()"));
                    assert!(win_obj.contains("call void @tz.trap.fail(i32 0)"));
                    for line in win.lines().filter(|line| line.starts_with("define ")) {
                        assert!(line.contains(" uwtable"), "missing uwtable: {line}");
                    }
                    assert!(win.contains("call ptr @GetStdHandle(i32 -12)"));
                    assert!(!win.contains("call i64 @write(i32 2,"));
                    assert!(win.contains("call i64 @write(i32 1,"));
                    assert!(win.contains("define internal i64 @write("));
                    assert_eq!(
                        win.matches("define internal void @tz.debugger.write(")
                            .count(),
                        1
                    );
                    for declaration in [
                        "declare ptr @GetStdHandle(i32)",
                        "declare i32 @WriteFile(ptr, ptr, i32, ptr, ptr)",
                        "declare void @OutputDebugStringW(ptr)",
                        "declare i32 @MultiByteToWideChar(i32, i32, ptr, i32, ptr, i32)",
                        "declare void @RaiseFailFastException(ptr, ptr, i32)",
                        "declare ptr @AddVectoredExceptionHandler(i32, ptr)",
                        "declare i32 @SetThreadStackGuarantee(ptr)",
                    ] {
                        assert_eq!(win.matches(declaration).count(), 1, "{declaration}");
                    }
                }
            }
        }
        let def_main_src = "def divide :: i64 -> i64\nfn divide x = 10 / x\ndef main :: unit -> i32 = \\() -> (divide 0) as i32\n";
        let def_main_mod = analyze(def_main_src).unwrap();
        let def_main_base = emit_with_trap_info_numbered(
            &def_main_mod,
            options,
            &[TrapSource {
                path: "Main.tz",
                text: def_main_src,
            }],
            &|_| TrapNumbering::Dense,
        )
        .unwrap()
        .ir;
        let def_main_win = windows_abi(def_main_base, &def_main_mod, true);
        assert!(!def_main_win.contains("call i64 @write("));
        assert!(!def_main_win.contains("define internal i64 @write("));
    }

    #[test]
    fn darwin_trap_report_asks_the_runtime() {
        // M19: what the two writers share is the loop of TRAP_WRITE, byte for byte.
        let tail = |text: &'static str| &text[text.find("loop:\n").unwrap()..];
        assert_eq!(tail(traps::TRAP_WRITE), tail(traps::TRAP_WRITE_DARWIN));
        let options = EmitOptions {
            entry: Entry::Console,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let body_of = |writer: &'static str| &writer[writer.find('\n').unwrap() + 1..];
        let check = |base: String| {
            assert!(!base.contains("tsuzuri_report_"));
            assert_eq!(base.matches(body_of(traps::TRAP_WRITE)).count(), 1);
            let darwin = darwin_report(base.clone());
            assert_eq!(darwin, darwin_report(base.clone()));
            assert_eq!(darwin, darwin_report(darwin.clone()));
            assert!(duplicate_declarations(&darwin).is_empty());
            assert_eq!(darwin.matches(body_of(traps::TRAP_WRITE_DARWIN)).count(), 1);
            assert!(!darwin.contains(body_of(traps::TRAP_WRITE)));
            let start = darwin.find("define internal void @tz.trap.write(").unwrap();
            let body = &darwin[start..start + darwin[start..].find("\n}\n").unwrap()];
            assert!(body.contains("%choice = call i32 @tsuzuri_report_to_log()"));
            assert!(body.contains("call void @tsuzuri_report_log(i32 0, ptr %data, i64 %length)"));
            assert!(body.contains("call i64 @write(i32 2, ptr %pointer, i64 %remaining)"));
            for declaration in traps::DARWIN_REPORT_DECLARATIONS {
                assert_eq!(
                    darwin.lines().filter(|line| *line == declaration).count(),
                    1,
                    "{declaration}"
                );
            }
            assert_eq!(
                darwin.matches("declare i64 @write(i32, ptr, i64)").count(),
                1
            );
            // Nothing but the writer's body and the two declarations differs.
            let mut restored = darwin.replacen(
                body_of(traps::TRAP_WRITE_DARWIN),
                body_of(traps::TRAP_WRITE),
                1,
            );
            for declaration in traps::DARWIN_REPORT_DECLARATIONS {
                restored = restored.replacen(&format!("{declaration}\n"), "", 1);
            }
            assert_eq!(restored, base);
        };
        let source = "def divide :: i64 -> i64\nfn divide x = 10 / x\ndivide 0\n";
        let module = analyze(source).unwrap();
        let sources = [TrapSource {
            path: "Main.tz",
            text: source,
        }];
        for numbering in [TrapNumbering::Dense, TrapNumbering::Stable] {
            for debug_info in [false, true] {
                for optimized in [false, true] {
                    if !debug_info && optimized {
                        continue;
                    }
                    let emit = || {
                        if debug_info {
                            emit_with_debug_info_numbered(
                                &module,
                                options,
                                &sources,
                                optimized,
                                true,
                                &|_| numbering,
                            )
                            .unwrap()
                            .ir
                        } else {
                            emit_with_trap_info_numbered(&module, options, &sources, &|_| numbering)
                                .unwrap()
                                .ir
                        }
                    };
                    let base = emit();
                    assert_eq!(darwin_report(base.clone()), darwin_report(emit()));
                    check(base);
                    // What the driver emits for an executable: on Unix the writer's line has the frame
                    // pointer attribute of the report that writes the chain of frames (B10).
                    let native = emit_native_build_numbered(
                        &module,
                        options,
                        &sources,
                        debug_info.then_some(optimized),
                        true,
                        &|_| numbering,
                    )
                    .unwrap()
                    .ir;
                    check(native);
                }
            }
        }
        // W12: without --trap-info, the report of a callback that is called after `main` has the writer too.
        let callback = "@trusted\nextern \"atexit\" def c_atexit :: (unit -> unit) -> i32\n\n\
def bye :: unit -> unit = \\() -> ()\n\n\
def main :: unit -> i32 = \\() ->\n    let _r = c_atexit bye\n    0\n";
        let module = analyze(callback).unwrap();
        let base = emit_with_options(&module, options).unwrap();
        assert!(base.contains("define internal void @tz.callback.after_main()"));
        check(base);
        // IR without the writer comes back as it is: a library's, and an executable's that cannot report.
        for (source, entry) in [
            (
                "export def answer :: i64 -> i64\nfn answer x = x + 1\n",
                Entry::Library,
            ),
            ("let x = 40\nx + 2\n", Entry::Console),
        ] {
            let module = analyze(source).unwrap();
            let plain = emit_with_options(&module, EmitOptions { entry, ..options }).unwrap();
            assert!(!plain.contains("@tz.trap.write("));
            assert_eq!(darwin_report(plain.clone()), plain);
        }
    }

    #[test]
    fn windows_write_shim_reports_a_failed_setmode() {
        let source =
            "export def answer :: i64\nfn answer = { let value = 42; Debug.print (&value); value }";
        let module = analyze(source).unwrap();
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::System,
            f16: F16Path::Soft,
        };
        let win = emit_with_export_style(&module, options, ExportStyle::Dllexport).unwrap();
        assert!(win.contains("define internal i64 @write("));
        assert!(win.contains("%bad_mode = icmp eq i32 %mode, -1"));
        assert!(win.contains("ret i64 -1"));
        let posix = emit_with_options(&module, options).unwrap();
        assert_eq!(
            windows_abi(posix.replace('\n', "\r\n"), &module, false),
            win
        );
        let sources = [TrapSource {
            path: "Main.tz",
            text: source,
        }];
        let trap_posix =
            emit_with_trap_info_numbered(&module, options, &sources, &|_| TrapNumbering::Dense)
                .unwrap()
                .ir;
        let trap_win = windows_abi(trap_posix.clone(), &module, true);
        assert!(trap_win.contains("call void @tz.debugger.write("));
        assert_eq!(
            windows_abi(trap_posix.replace('\n', "\r\n"), &module, true),
            trap_win
        );
    }

    #[test]
    fn windows_shared_libraries_define_the_allocator_strongly() {
        for raw in [
            host_abi::allocator().to_owned(),
            host_abi::native_allocator(),
        ] {
            assert!(raw.lines().any(|line| line.starts_with(WEAK_ALLOC_HEADER)));
            assert!(raw.lines().any(|line| line.starts_with(WEAK_FREE_HEADER)));
            let exported = with_exported_allocator(raw.clone());
            assert!(exported.contains("define dllexport ptr @tsuzuri_alloc(i64 %size) nounwind {"));
            assert!(
                exported.contains("define dllexport void @tsuzuri_free(ptr %value) nounwind {")
            );
            assert!(!exported.contains("define weak ptr @tsuzuri_alloc("));
            assert!(!exported.contains("define weak void @tsuzuri_free("));
            if raw.contains("@tsuzuri_trap_hooks = weak ") {
                assert!(exported.contains("@tsuzuri_trap_hooks = weak "));
            }
        }

        let module = analyze(
            "export def make_tag :: i64 -> [ubyte]\nfn make_tag n = Array.init n (\\i -> (65 + i) as ubyte)\n",
        )
        .unwrap();
        let options = EmitOptions {
            entry: Entry::Library,
            wasm: false,
            debug_output: false,
            runtime_objects: false,
            wasm_simd128: false,
            allocator: Allocator::Small,
            f16: F16Path::Soft,
        };
        let base = emit_with_options(&module, options).unwrap();
        let win_obj = windows_abi(base.clone(), &module, false);
        assert!(win_obj.contains(
            "define hidden ptr @tz.weak.tsuzuri_alloc(i64 %size) nounwind uwtable comdat {"
        ));
        assert!(
            win_obj.contains("@tsuzuri_alloc = weak alias ptr (i64), ptr @tz.weak.tsuzuri_alloc")
        );
        assert!(win_obj.contains(
            "define hidden void @tz.weak.tsuzuri_free(ptr %value) nounwind uwtable comdat {"
        ));
        assert!(
            win_obj.contains("@tsuzuri_free = weak alias void (ptr), ptr @tz.weak.tsuzuri_free")
        );
        let win_dll = windows_abi(with_exported_allocator(base), &module, false);
        assert!(
            win_dll.contains("define dllexport ptr @tsuzuri_alloc(i64 %size) nounwind uwtable {")
        );
        assert!(
            win_dll.contains("define dllexport void @tsuzuri_free(ptr %value) nounwind uwtable {")
        );
        assert!(!win_dll.contains("@tz.weak.tsuzuri_alloc"));
        assert!(!win_dll.contains("@tz.weak.tsuzuri_free"));
        assert!(win_dll.contains("define hidden void @tz.weak.tz_small_stats("));
        assert!(win_dll.contains(
            "@tz_small_stats = weak hidden alias void (ptr), ptr @tz.weak.tz_small_stats"
        ));
        assert!(win_dll.contains("@tz.weak.tz_small_shared = hidden global"));
        assert!(
            win_dll
                .contains("@tz_small_shared = weak hidden alias ptr, ptr @tz.weak.tz_small_shared")
        );
        assert!(win_dll.contains("@__multi3 = weak hidden alias "));
    }

    #[test]
    fn windows_overflow_report_falls_back_to_the_debugger() {
        let source = "export def grow :: i32u -> i32u = \\x -> x * 3i32u\n\
                      def main :: unit -> i32 = \\() -> if grow 4000000000i32u == 3410065408i32u then 0 else 1\n";
        let module = analyze(source).unwrap();
        let trap_sources = [TrapSource {
            path: "./Main.tz",
            text: source,
        }];
        for entry in [Entry::Console, Entry::Library] {
            let options = EmitOptions {
                entry,
                wasm: false,
                debug_output: false,
                runtime_objects: false,
                wasm_simd128: false,
                allocator: Allocator::System,
                f16: F16Path::Soft,
            };
            for trap_info in [false, true] {
                for optimized in [false, true] {
                    let _scope = crate::overflow::Scope::enter(vec![crate::overflow::Source {
                        path: "./Main.tz".into(),
                        text: source.into(),
                        reported: true,
                    }]);
                    let posix = if trap_info {
                        if optimized {
                            emit_with_debug_info_numbered(
                                &module,
                                options,
                                &trap_sources,
                                true,
                                true,
                                &|_| TrapNumbering::Dense,
                            )
                            .unwrap()
                            .ir
                        } else {
                            emit_with_trap_info_numbered(&module, options, &trap_sources, &|_| {
                                TrapNumbering::Dense
                            })
                            .unwrap()
                            .ir
                        }
                    } else {
                        emit_with_options(&module, options).unwrap()
                    };
                    if !trap_info {
                        assert!(posix.contains(overflow_emit::OVERFLOW_WRITE));
                    }
                    assert!(!posix.contains("@GetStdHandle"));
                    assert!(duplicate_declarations(&posix).is_empty());

                    let executable = entry == Entry::Console;
                    let win = windows_abi(posix.clone(), &module, executable);
                    assert_eq!(win, windows_abi(posix.clone(), &module, executable));
                    assert_eq!(
                        win,
                        windows_abi(posix.replace('\n', "\r\n"), &module, executable)
                    );
                    assert!(duplicate_declarations(&win).is_empty());
                    assert!(
                        win.contains("call void @tz.trap.write(ptr %data, i64 %length)"),
                        "{win}"
                    );
                    assert_eq!(
                        win.matches("define internal void @tz.overflow.write(")
                            .count(),
                        1
                    );
                    assert_eq!(
                        win.matches("define internal void @tz.trap.write(").count(),
                        1
                    );
                    assert_eq!(
                        win.matches("define internal void @tz.debugger.write(")
                            .count(),
                        1
                    );
                    for declaration in [
                        "declare ptr @GetStdHandle(i32)",
                        "declare i32 @WriteFile(ptr, ptr, i32, ptr, ptr)",
                        "declare void @OutputDebugStringW(ptr)",
                        "declare i32 @MultiByteToWideChar(i32, i32, ptr, i32, ptr, i32)",
                    ] {
                        assert_eq!(win.matches(declaration).count(), 1, "{declaration}");
                    }
                    assert!(!win.contains("call i64 @write("));
                    assert!(!win.contains("define internal i64 @write("));
                    assert!(!win.contains("declare i32 @_write("));
                }
            }
        }
    }
}
