//! Static call-graph stack upper-bound analysis for `tzroutine` spawns (PM13).
//!
//! Runs on the assembled native LLVM IR module after specialization, higher-order builtin inlining,
//! `Drop` lowering, blocking-extern instrumentation, and preemption check insertion. Every
//! synchronous stack transition in the module is visible in the IR as either:
//! - a direct `call` to a module-defined function (`@tz.fn.*`, `@tz.specialized.*`, `@tz.apply.*`,
//!   `@tz.drop.*`, `@tz.clone.*`, `@tz.tzroutine.start.*`, etc.),
//! - `@tz.closure.drop` / `@tz.closure.clone`, whose indirect slot targets only the module's own
//!   `@tz.env.drop.*` / `@tz.env.clone.*` and `@tz.seq.drop.*` / `@tz.seq.clone.*` functions,
//! - a direct `call` to a declared symbol (bounded only when on the audited runtime helper allowlist),
//! - or an indirect `call` (`%code`), inline `asm`, or unwinding terminator (`invoke`), which
//!   conservatively marks the function unbounded.
//!
//! Any function in a recursive SCC (direct, mutual, or via closure environment drop/clone), any
//! function with a dynamic or non-entry `alloca`, and any function reaching an unbounded callee
//! falls back to the runtime's default 1 MiB stack (`@tsuzuri_tz_go`). Bounded `tzroutine` entries
//! receive `call void @tsuzuri_tz_spawn_sized(ptr <start>, ptr <env>, i64 <bound + margin>)`.

use std::collections::{BTreeMap, BTreeSet};

use super::traps::callable;

/// Conservative margin added to every statically bounded `tzroutine` call-graph total to cover
/// OS signal/interrupt dispatch, `TZ10` asynchronous preemption (`tzr_async_frame` + `ucontext` +
/// `tzr_async_entry`), dynamic linker lazy symbol resolution, and ABI redzone/alignment slack.
pub(crate) const SAFETY_MARGIN_BYTES: u64 = 32 * 1024;

/// Largest `min_stack_bytes` that selects a small/medium tiered stack class (`Class 1 = 128 KiB`).
/// Routines whose bound + margin exceeds 128 KiB keep `@tsuzuri_tz_go` (default 1 MiB `Class 2`).
pub(crate) const MAX_SIZED_STACK_BYTES: u64 = 128 * 1024;

const FRAME_PROLOGUE_BYTES: u64 = 256;
const CALL_ARG_BASE_BYTES: u64 = 64;
const CALL_ARG_PER_OPERAND_BYTES: u64 = 24;
const CPU_DISPATCH_STUB_BYTES: u64 = 512;
const LARGE_AGGREGATE_BYTES: u64 = 4096;
const MAX_TYPE_DEPTH: usize = 64;

struct TypeTable<'a> {
    defs: BTreeMap<&'a str, &'a str>,
    memo: BTreeMap<&'a str, Option<(u64, u64)>>,
    leaf_memo: BTreeMap<&'a str, Option<(u64, u64)>>,
}

impl<'a> TypeTable<'a> {
    fn parse(lines: &[&'a str]) -> Self {
        let mut defs = BTreeMap::new();
        for &line in lines {
            let trimmed = line.trim();
            if !trimmed.starts_with('%') {
                continue;
            }
            if let Some((lhs, rhs)) = trimmed.split_once(" = type ") {
                let body = rhs.split(';').next().unwrap_or(rhs).trim();
                defs.insert(lhs.trim(), body);
            }
        }
        Self {
            defs,
            memo: BTreeMap::new(),
            leaf_memo: BTreeMap::new(),
        }
    }

    fn layout(&mut self, ty: &'a str) -> Option<(u64, u64)> {
        self.layout_depth(ty.trim(), 0)
    }

    fn size(&mut self, ty: &'a str) -> Option<u64> {
        self.layout(ty).map(|(size, _)| size)
    }

    /// Returns `(slot_bytes, arg_bytes)` for `ty` decomposed into scalar/vector leaves (GB07):
    /// each non-empty leaf reserves `align_up(size.max(4), 4)` bytes for spill slots and
    /// `align_up(size, 8)` bytes when passed as a call argument.
    fn leaf_bytes(&mut self, ty: &'a str) -> Option<(u64, u64)> {
        self.leaf_bytes_depth(ty.trim(), 0)
    }

    fn leaf_slot_bytes(&mut self, ty: &'a str) -> Option<u64> {
        self.leaf_bytes(ty).map(|(slot, _)| slot)
    }

    fn leaf_arg_bytes(&mut self, ty: &'a str) -> Option<u64> {
        self.leaf_bytes(ty).map(|(_, arg)| arg)
    }

    fn leaf_bytes_depth(&mut self, ty: &'a str, depth: usize) -> Option<(u64, u64)> {
        if depth > MAX_TYPE_DEPTH || ty.is_empty() {
            return None;
        }
        if ty.starts_with('%') {
            if let Some(&cached) = self.leaf_memo.get(ty) {
                return cached;
            }
            let body = *self.defs.get(ty)?;
            self.leaf_memo.insert(ty, None);
            let computed = self.leaf_bytes_depth(body, depth + 1);
            self.leaf_memo.insert(ty, computed);
            return computed;
        }
        if let Some(inner) = ty.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let (count_str, elem_ty) = inner.split_once(" x ")?;
            let count: u64 = count_str.trim().parse().ok()?;
            let (slot, arg) = self.leaf_bytes_depth(elem_ty.trim(), depth + 1)?;
            return Some((count.checked_mul(slot)?, count.checked_mul(arg)?));
        }
        if let Some(inner) = ty
            .strip_prefix("<{")
            .and_then(|s| s.strip_suffix("}>"))
            .or_else(|| ty.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
        {
            let inner = inner.trim();
            if inner.is_empty() {
                return Some((0, 0));
            }
            let mut total_slot = 0u64;
            let mut total_arg = 0u64;
            for field in split_top_level(inner, b',') {
                let (slot, arg) = self.leaf_bytes_depth(field.trim(), depth + 1)?;
                total_slot = total_slot.checked_add(slot)?;
                total_arg = total_arg.checked_add(arg)?;
            }
            return Some((total_slot, total_arg));
        }
        let size = self.layout_depth(ty, depth)?.0;
        if size == 0 {
            return Some((0, 0));
        }
        Some((align_up(size.max(4), 4)?, align_up(size, 8)?))
    }

    fn layout_depth(&mut self, ty: &'a str, depth: usize) -> Option<(u64, u64)> {
        if depth > MAX_TYPE_DEPTH || ty.is_empty() {
            return None;
        }
        match ty {
            "void" | "metadata" | "label" | "token" => return Some((0, 1)),
            "ptr" => return Some((8, 8)),
            "half" | "bfloat" => return Some((2, 2)),
            "float" => return Some((4, 4)),
            "double" => return Some((8, 8)),
            "fp128" | "x86_fp80" | "ppc_fp128" => return Some((16, 16)),
            _ => {}
        }
        if ty.starts_with("ptr ") && ty[4..].trim_start().starts_with("addrspace(") {
            return Some((8, 8));
        }
        if let Some(bits_str) = ty.strip_prefix('i')
            && !bits_str.is_empty()
            && bits_str.bytes().all(|b| b.is_ascii_digit())
        {
            let bits: u64 = bits_str.parse().ok()?;
            let bytes = bits.div_ceil(8).max(1);
            let padded = bytes.next_power_of_two();
            let align = padded.min(16);
            return Some((padded, align));
        }
        if ty.starts_with('%') {
            if let Some(&cached) = self.memo.get(ty) {
                return cached;
            }
            let body = *self.defs.get(ty)?;
            // Cycle guard before recursing.
            self.memo.insert(ty, None);
            let computed = self.layout_depth(body, depth + 1);
            self.memo.insert(ty, computed);
            return computed;
        }
        if let Some(inner) = ty.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let (count_str, elem_ty) = inner.split_once(" x ")?;
            let count: u64 = count_str.trim().parse().ok()?;
            let (elem_size, elem_align) = self.layout_depth(elem_ty.trim(), depth + 1)?;
            let stride = align_up(elem_size, elem_align)?;
            let total = count.checked_mul(stride)?;
            return Some((total, elem_align));
        }
        if let Some(inner) = ty
            .strip_prefix("<{")
            .and_then(|s| s.strip_suffix("}>"))
            .or_else(|| ty.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
        {
            let inner = inner.trim();
            if inner.is_empty() {
                return Some((0, 1));
            }
            let mut offset = 0u64;
            let mut max_align = 1u64;
            for field in split_top_level(inner, b',') {
                let (f_size, f_align) = self.layout_depth(field.trim(), depth + 1)?;
                max_align = max_align.max(f_align);
                offset = align_up(offset, f_align)?.checked_add(f_size)?;
            }
            let total = align_up(offset, max_align)?;
            return Some((total, max_align));
        }
        if let Some(inner) = ty.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
            if let Some(rest) = inner.trim().strip_prefix("vscale x ") {
                // Scalable vectors have target-dependent runtime width -> conservative fallback.
                let _ = rest;
                return None;
            }
            let (count_str, elem_ty) = inner.split_once(" x ")?;
            let count: u64 = count_str.trim().parse().ok()?;
            let (elem_size, _) = self.layout_depth(elem_ty.trim(), depth + 1)?;
            let raw = count.checked_mul(elem_size)?;
            let vec_size = raw.max(1).next_power_of_two().max(16);
            let align = vec_size.min(64);
            return Some((vec_size, align));
        }
        None
    }
}

fn align_up(value: u64, align: u64) -> Option<u64> {
    if align <= 1 {
        return Some(value);
    }
    let mask = align - 1;
    value.checked_add(mask).map(|v| v & !mask)
}

/// Splits `text` on `delimiter` outside balanced `(...)`, `[...]`, `{...}`, `<...>`, and `"..."`.
fn split_top_level(text: &str, delimiter: u8) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut angle = 0usize;
    let mut in_quotes = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_quotes {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_quotes = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_quotes = true,
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b'<' => angle += 1,
            b'>' => angle = angle.saturating_sub(1),
            _ if b == delimiter && paren == 0 && bracket == 0 && brace == 0 && angle == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&text[start..]);
    parts
}

/// Reads one complete LLVM type token from the beginning of `text`, returning `(type_slice, rest)`.
fn take_llvm_type(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    let end = match bytes[0] {
        b'[' => balanced_end(bytes, b'[', b']')?,
        b'{' => balanced_end(bytes, b'{', b'}')?,
        b'<' => {
            if bytes.get(1) == Some(&b'{') {
                let close = balanced_end(&bytes[1..], b'{', b'}')? + 1;
                if bytes.get(close) != Some(&b'>') {
                    return None;
                }
                close + 1
            } else {
                balanced_end(bytes, b'<', b'>')?
            }
        }
        b'%' => {
            if bytes.get(1) == Some(&b'"') {
                let mut i = 2;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                i
            } else {
                bytes
                    .iter()
                    .position(|b| {
                        !(b.is_ascii_alphanumeric()
                            || matches!(b, b'%' | b'_' | b'.' | b'$' | b'-'))
                    })
                    .unwrap_or(bytes.len())
            }
        }
        _ => {
            let word_end = bytes
                .iter()
                .position(|b| b.is_ascii_whitespace() || matches!(b, b',' | b')' | b'('))
                .unwrap_or(bytes.len());
            let word = &text[..word_end];
            if word == "ptr" {
                let after = text[word_end..].trim_start();
                if after.starts_with("addrspace(") {
                    let offset = text.len() - after.len();
                    let close = balanced_end(&bytes[offset + 9..], b'(', b')')?;
                    offset + 9 + close
                } else {
                    word_end
                }
            } else {
                word_end
            }
        }
    };
    if end == 0 {
        return None;
    }
    Some((&text[..end], &text[end..]))
}

fn balanced_end(bytes: &[u8], open: u8, close: u8) -> Option<usize> {
    if bytes.first().copied() != Some(open) {
        return None;
    }
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_quotes {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_quotes = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_quotes = true;
        } else if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

/// Conservative G-stack frame upper bound (in bytes) for audited C / assembly runtime helpers.
/// Any external symbol NOT listed here returns `None`, causing the calling `tzroutine` to keep the
/// default 1 MiB stack (`@tsuzuri_tz_go`). Only helpers whose C frame is strictly below 16 KiB may
/// stay on Class 0 (48 KiB), because Class 0's POSIX guard is 16 KiB and C runtime code is not
/// stack-probed; larger helpers (such as `Net.read` / `Net.recv_from`) run on Class 1 (128 KiB
/// guard) or Class 2 (GB08).
fn bounded_runtime_helper_bytes(symbol: &str, has_owned_timer_drop: bool) -> Option<u64> {
    if symbol.starts_with("@llvm.") {
        if symbol.starts_with("@llvm.dbg.")
            || symbol.starts_with("@llvm.lifetime.")
            || symbol == "@llvm.assume"
            || symbol.starts_with("@llvm.expect.")
            || symbol == "@llvm.trap"
            || symbol == "@llvm.ubsantrap"
        {
            return Some(0);
        }
        if symbol.starts_with("@llvm.stacksave")
            || symbol.starts_with("@llvm.stackrestore")
            || symbol.starts_with("@llvm.va_")
        {
            return None;
        }
        return Some(512);
    }
    if symbol.starts_with("@tsuzuri_cpu_") {
        return Some(2048);
    }
    if symbol.starts_with("@tsuzuri_math_") {
        return Some(2048);
    }
    match symbol {
        // Standard C memory / byte primitives and allocators.
        "@memcpy" | "@memmove" | "@memset" | "@memcmp" | "@strlen" | "@strcmp" => Some(512),
        "@malloc"
        | "@calloc"
        | "@realloc"
        | "@free"
        | "@aligned_alloc"
        | "@tsuzuri_alloc"
        | "@tsuzuri_free"
        | "@tsuzuri_tracked_malloc"
        | "@tsuzuri_tracked_realloc"
        | "@tsuzuri_tracked_free"
        | "@tsuzuri_tracked_disown"
        | "@tsuzuri_tracked_adopt"
        | "@tsuzuri_tracked_release"
        | "@tsuzuri_small_alloc_slow"
        | "@tsuzuri_small_free_slow"
        | "@tsuzuri_small_realloc" => Some(2048),

        // 128-bit integer helpers (`wasm.ll` / `i128-windows-x64.ll`).
        "@__multi3" | "@__divti3" | "@__udivti3" | "@__modti3" | "@__umodti3" | "@__ashlti3"
        | "@__ashrti3" | "@__lshrti3" => Some(1024),

        // PM25 Phase 2 (D5): exact fixed-point formatter for f16/f32/f64 with precision <= 22.
        // Audited across all 5 native hosts x `-O0..-O3` via `-fstack-usage`: deepest call chain
        // `tsuzuri_soft_format_fixed_small -> tsuzuri_format_limbs_decimal` (zero other callees) peaks at
        // 1,232 B (arm64-apple-macos -O0, Apple clang) / 1,184 B (x86_64-pc-windows-msvc -O0,
        // clang 22.1.8); 2x rounded up to 1 KiB = 3,072 B.
        "@tsuzuri_soft_format_fixed_small" => Some(3072),

        // Scalar libm functions (`math.c` / `math_ext.c` / libm).
        "@sin" | "@cos" | "@tan" | "@asin" | "@acos" | "@atan" | "@atan2" | "@sinh" | "@cosh"
        | "@tanh" | "@asinh" | "@acosh" | "@atanh" | "@exp" | "@exp2" | "@expm1" | "@log"
        | "@log2" | "@log10" | "@log1p" | "@pow" | "@cbrt" | "@hypot" | "@erf" | "@erfc"
        | "@tgamma" | "@lgamma" | "@fma" | "@fmod" | "@remainder" | "@remquo" | "@scalbn"
        | "@ldexp" | "@frexp" | "@modf" | "@nextafter" | "@sinf" | "@cosf" | "@tanf" | "@asinf"
        | "@acosf" | "@atanf" | "@atan2f" | "@sinhf" | "@coshf" | "@tanhf" | "@asinhf"
        | "@acoshf" | "@atanhf" | "@expf" | "@exp2f" | "@expm1f" | "@logf" | "@log2f"
        | "@log10f" | "@log1pf" | "@powf" | "@cbrtf" | "@hypotf" | "@erff" | "@erfcf"
        | "@tgammaf" | "@lgammaf" | "@fmaf" | "@fmodf" | "@remainderf" | "@remquof"
        | "@scalbnf" | "@ldexpf" | "@frexpf" | "@modff" | "@nextafterf" => Some(2048),

        // `tzroutine` scheduler, channels, sync primitives, timers, and contexts (`tzroutine.c`).
        // Note: `tsuzuri_tz_lock_thread`, `tsuzuri_tz_parallel*`, `tsuzuri_tz_scope_run`, and
        // `tsuzuri_tz_anchor_*` are intentionally excluded so thread-pinned or callback-invoking
        // routines keep the default 1 MiB stack.
        "@tsuzuri_tz_go" | "@tsuzuri_tz_spawn" | "@tsuzuri_tz_spawn_sized" => Some(4096),
        "@tsuzuri_tz_yield" | "@tsuzuri_tz_preempt_check" => Some(1024),
        "@tsuzuri_tz_count"
        | "@tsuzuri_tz_max_procs"
        | "@tsuzuri_tz_cpu_count"
        | "@tsuzuri_tz_report"
        | "@tsuzuri_tz_chan_init"
        | "@tsuzuri_tz_chan_share"
        | "@tsuzuri_tz_chan_release"
        | "@tsuzuri_tz_chan_drain"
        | "@tsuzuri_tz_chan_send"
        | "@tsuzuri_tz_chan_recv"
        | "@tsuzuri_tz_chan_close"
        | "@tsuzuri_tz_chan_capacity"
        | "@tsuzuri_tz_chan_length"
        | "@tsuzuri_tz_select"
        | "@tsuzuri_channel_send"
        | "@tsuzuri_channel_recv"
        | "@tsuzuri_channel_clone_sender"
        | "@tsuzuri_channel_close"
        | "@tsuzuri_tz_addr_wait"
        | "@tsuzuri_tz_addr_wake"
        | "@tsuzuri_tz_mutex_lock"
        | "@tsuzuri_tz_mutex_unlock"
        | "@tsuzuri_tz_mutex32_lock"
        | "@tsuzuri_tz_mutex32_unlock"
        | "@tsuzuri_tz_rw_read_lock"
        | "@tsuzuri_tz_rw_read_unlock"
        | "@tsuzuri_tz_rw_write_lock"
        | "@tsuzuri_tz_rw_write_unlock"
        | "@tsuzuri_tz_held_depth"
        | "@tsuzuri_tz_held_restore"
        | "@tsuzuri_tz_once_begin"
        | "@tsuzuri_tz_once_end"
        | "@tsuzuri_tz_cond_wait"
        | "@tsuzuri_tz_cond_wake"
        | "@tsuzuri_tz_sem_acquire"
        | "@tsuzuri_tz_sem_release"
        | "@tsuzuri_tz_waitgroup_add"
        | "@tsuzuri_tz_waitgroup_wait"
        | "@tsuzuri_tz_sleep"
        | "@tsuzuri_tz_timer_new"
        | "@tsuzuri_tz_timer_chan"
        | "@tsuzuri_tz_timer_stop"
        | "@tsuzuri_tz_timer_reset"
        | "@tsuzuri_tz_ctx_new"
        | "@tsuzuri_tz_ctx_timeout"
        | "@tsuzuri_tz_ctx_cancel"
        | "@tsuzuri_tz_ctx_err"
        | "@tsuzuri_tz_ctx_precheck"
        | "@tsuzuri_tz_ctx_deadline"
        | "@tsuzuri_tz_ctx_done"
        | "@tsuzuri_tz_ctx_share"
        | "@tsuzuri_tz_ctx_release"
        | "@tsuzuri_tz_ctx_after"
        | "@tsuzuri_tz_ctx_stop_after" => Some(2048),
        "@tsuzuri_tz_timer_free" if !has_owned_timer_drop => Some(2048),

        // Non-blocking socket operations (`net.c`, including E23/E25 Unix-domain, vectored write,
        // and context-cancellable variants).
        // - Zero-copy / small-frame socket ops (`read_into*`, `write*`, `accept*`, `open`, `close`): < 2 KiB.
        // - `open_unix*` (`sockaddr_un` + Win32 path attribute check): <= 4 KiB.
        // - `tsuzuri_net_read*` / `try_read` allocate a 64 KiB buffer (`TZ_NET_STACK_READ`) on the stack,
        //   so they are charged 70 KiB (routing them to Class 1 = 128 KiB, never Class 0).
        // - `tsuzuri_net_resolve*` (`getaddrinfo`) is intentionally excluded -> Class 2 (1 MiB).
        "@tsuzuri_net_open"
        | "@tsuzuri_net_open_ctx"
        | "@tsuzuri_net_accept"
        | "@tsuzuri_net_accept_ctx"
        | "@tsuzuri_net_accept_unix"
        | "@tsuzuri_net_accept_unix_ctx"
        | "@tsuzuri_net_try_accept"
        | "@tsuzuri_net_read_into"
        | "@tsuzuri_net_read_into_ctx"
        | "@tsuzuri_net_write"
        | "@tsuzuri_net_write_ctx"
        | "@tsuzuri_net_write_vectored"
        | "@tsuzuri_net_write_vectored_ctx"
        | "@tsuzuri_net_close"
        | "@tsuzuri_net_option"
        | "@tsuzuri_net_classify" => Some(2048),
        "@tsuzuri_net_open_unix" | "@tsuzuri_net_open_unix_ctx" => Some(4096),
        // E26: the fallback of `send_file` reads the file into a 16 KiB buffer (`TZ_NET_SEND_FILE_BUFFER`) on the stack.
        "@tsuzuri_net_send_file" => Some(20 * 1024),
        "@tsuzuri_net_read" | "@tsuzuri_net_read_ctx" | "@tsuzuri_net_try_read" => Some(70 * 1024),

        // Standard IO, clock, sleep, random, and bounded file/env operations (`io.c`, `os.c`).
        // `tsuzuri_os_spawn` (`Process.*`) is intentionally excluded -> Class 2 (1 MiB).
        "@tsuzuri_io_write"
        | "@tsuzuri_io_read_line"
        | "@tsuzuri_debug_write"
        | "@tsuzuri_os_clock"
        | "@tsuzuri_os_sleep"
        | "@tsuzuri_os_random"
        | "@tsuzuri_os_open"
        | "@tsuzuri_os_handle"
        | "@tsuzuri_os_read_into"
        | "@tsuzuri_os_write_slice"
        | "@tsuzuri_os_close"
        | "@tsuzuri_os_file_acquire"
        | "@tsuzuri_os_file_release"
        | "@tsuzuri_os_read"
        | "@tsuzuri_os_write"
        | "@tsuzuri_os_map"
        | "@tsuzuri_os_unmap"
        | "@tsuzuri_os_args"
        | "@tsuzuri_os_version"
        | "@tsuzuri_os_executable_path"
        | "@tsuzuri_report_to_log"
        | "@tsuzuri_report_log"
        | "@tsuzuri_report_whole" => Some(4096),

        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
struct ClosureDesc<'a> {
    apply: &'a str,
    drop: Option<&'a str>,
}

#[derive(Clone, Debug)]
enum IoExpr<'a> {
    LeafDesc(&'a str),
    FromCall(&'a str),
    Map {
        map_fn: &'a str,
        transform_desc: &'a str,
        inner: Box<IoExpr<'a>>,
    },
}

struct FunctionSummary<'a> {
    name: &'a str,
    raw_frame: Option<u64>,
    has_unbounded_op: bool,
    noinline: bool,
    alwaysinline: bool,
    extra_leaf_bytes: u64,
    callees: BTreeSet<&'a str>,
    call_counts: BTreeMap<&'a str, usize>,
    constructed_desc: Option<&'a str>,
    io_runs: Vec<(&'a str, IoExpr<'a>)>,
    io_returns: Option<Vec<IoExpr<'a>>>,
}

fn parse_closure_descs<'a>(lines: &[&'a str]) -> BTreeMap<&'a str, ClosureDesc<'a>> {
    let mut descs = BTreeMap::new();
    for &line in lines {
        let trimmed = line.trim();
        if !trimmed.starts_with("@tz.desc.") {
            continue;
        }
        let Some((lhs, rhs)) = trimmed.split_once(" = ") else {
            continue;
        };
        let Some((_, brace_part)) = rhs.split_once("%tz.closure.desc {") else {
            continue;
        };
        let Some(inner) = brace_part.split('}').next() else {
            continue;
        };
        let fields = split_top_level(inner, b',');
        if fields.len() != 3 {
            continue;
        }
        let parse_ptr = |field: &'a str| -> Option<&'a str> {
            let rest = field.trim().strip_prefix("ptr ")?.trim();
            (rest != "null" && rest.starts_with('@')).then_some(rest)
        };
        let Some(apply) = parse_ptr(fields[0]) else {
            continue;
        };
        let drop = parse_ptr(fields[2]);
        descs.insert(lhs.trim(), ClosureDesc { apply, drop });
    }
    descs
}

fn last_operand_token(arg: &str) -> &str {
    let clean = split_top_level(arg, b',')
        .first()
        .copied()
        .unwrap_or(arg)
        .trim();
    clean
        .rsplit(|c: char| c.is_ascii_whitespace())
        .next()
        .unwrap_or(clean)
}

fn mentions_slot_outside_load_store(trimmed: &str, slot: &str) -> bool {
    if !trimmed.contains(slot) {
        return false;
    }
    let bytes = trimmed.as_bytes();
    let needle = slot.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = trimmed[pos..].find(slot) {
        let idx = pos + rel;
        let after = idx + needle.len();
        let exact = bytes
            .get(after)
            .is_none_or(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$' | b'-')));
        if exact {
            return true;
        }
        pos = idx + 1;
    }
    false
}

fn is_aggregate_type(ty: &str) -> bool {
    let ty = ty.trim();
    ty.starts_with('[') || ty.starts_with('{') || ty.starts_with("<{") || ty.starts_with('%')
}

fn aggregate_spill_bytes<'a>(ty: &'a str, copies: u64, types: &mut TypeTable<'a>) -> Option<u64> {
    let size = types.size(ty)?;
    let base = align_up(size.max(8), 8)?;
    if !is_aggregate_type(ty) {
        return Some(base);
    }
    if size > LARGE_AGGREGATE_BYTES {
        return None;
    }
    let leaf_slot = types.leaf_slot_bytes(ty)?;
    Some(base.max(leaf_slot.checked_mul(copies)?))
}

fn parse_parameter_bytes<'a>(params: &'a str, types: &mut TypeTable<'a>) -> Option<u64> {
    let params = params.trim();
    if params.is_empty() {
        return Some(0);
    }
    let mut total = 0u64;
    for param in split_top_level(params, b',') {
        let param = param.trim();
        if param == "..." {
            return None;
        }
        let mut byval_extra = 0u64;
        if let Some((_, after)) = param.split_once("byval(") {
            let (inner_ty, _) = take_llvm_type(after)?;
            byval_extra = align_up(types.size(inner_ty)?, 16)?;
        }
        let (ty, _) = take_llvm_type(param)?;
        let size = types.size(ty)?;
        let base = align_up(size.max(16), 16)?;
        let spill = if is_aggregate_type(ty) {
            if size > LARGE_AGGREGATE_BYTES {
                return None;
            }
            base.max(types.leaf_slot_bytes(ty)?.checked_mul(2)?)
        } else {
            base
        };
        total = total.checked_add(spill)?.checked_add(byval_extra)?;
    }
    Some(total)
}

fn parse_alloca_bytes<'a>(rhs: &'a str, types: &mut TypeTable<'a>) -> Option<u64> {
    let rest = rhs.strip_prefix("alloca ")?.trim_start();
    let rest = rest.strip_prefix("inalloca ").unwrap_or(rest).trim_start();
    let (ty, after_ty) = take_llvm_type(rest)?;
    let (elem_size, elem_align) = types.layout(ty)?;
    let mut count = 1u64;
    let mut explicit_align = elem_align.max(16);
    let tail = after_ty.split(';').next().unwrap_or(after_ty).trim();
    if !tail.is_empty() {
        for clause in split_top_level(tail, b',') {
            let clause = clause.trim();
            if clause.is_empty() {
                continue;
            }
            if let Some(align_str) = clause.strip_prefix("align ") {
                let align_val: u64 = align_str
                    .split(|c: char| !c.is_ascii_digit())
                    .next()?
                    .parse()
                    .ok()?;
                explicit_align = explicit_align.max(align_val);
            } else if clause.starts_with("addrspace(") {
                continue;
            } else {
                // Element count `<int_ty> <constant>`; dynamic counts (`%n`) return `None`.
                let (_, cnt_rest) = take_llvm_type(clause)?;
                let cnt_str = cnt_rest.trim();
                count = cnt_str.parse().ok()?;
            }
        }
    }
    let bytes = elem_size.checked_mul(count)?;
    align_up(bytes.max(8), explicit_align)
}

fn call_return_type(rhs: &str) -> Option<&str> {
    let pos = rhs.find("call ")?;
    let mut rest = rhs[pos + 5..].trim_start();
    loop {
        // Strip optional calling conventions and return attributes before the return type.
        if let Some(after) = rest
            .strip_prefix("fastcc ")
            .or_else(|| rest.strip_prefix("ccc "))
            .or_else(|| rest.strip_prefix("coldcc "))
            .or_else(|| rest.strip_prefix("tail "))
            .or_else(|| rest.strip_prefix("musttail "))
            .or_else(|| rest.strip_prefix("notail "))
            .or_else(|| rest.strip_prefix("noundef "))
            .or_else(|| rest.strip_prefix("noalias "))
            .or_else(|| rest.strip_prefix("nonnull "))
            .or_else(|| rest.strip_prefix("zeroext "))
            .or_else(|| rest.strip_prefix("signext "))
            .or_else(|| rest.strip_prefix("inreg "))
        {
            rest = after.trim_start();
            continue;
        }
        if rest.starts_with("dereferenceable(") || rest.starts_with("dereferenceable_or_null(") {
            let open = rest.find('(')?;
            let close = balanced_end(&rest.as_bytes()[open..], b'(', b')')?;
            rest = rest[open + close..].trim_start();
            continue;
        }
        if let Some(after) = rest.strip_prefix("align ") {
            let digits = after.bytes().take_while(u8::is_ascii_digit).count();
            rest = after[digits..].trim_start();
            continue;
        }
        break;
    }
    let (ret_ty, _) = take_llvm_type(rest)?;
    Some(ret_ty)
}

fn ssa_result_spill_bytes<'a>(rhs: &'a str, types: &mut TypeTable<'a>) -> Option<u64> {
    let rhs = rhs.split(';').next().unwrap_or(rhs).trim();
    if rhs.contains("call ") {
        let ret_ty = call_return_type(rhs)?;
        let size = types.size(ret_ty)?;
        let base = align_up(size.max(8), 8)?;
        if is_aggregate_type(ret_ty) {
            if size > LARGE_AGGREGATE_BYTES {
                return None;
            }
            let leaf_slot = types.leaf_slot_bytes(ret_ty)?;
            return base.checked_add(leaf_slot.checked_mul(2)?);
        }
        return Some(base);
    }
    let opcode_end = rhs
        .bytes()
        .position(|b| b.is_ascii_whitespace())
        .unwrap_or(rhs.len());
    let opcode = &rhs[..opcode_end];
    let mut rest = rhs[opcode_end..].trim_start();
    match opcode {
        "getelementptr" => {
            if let Some(inb) = rest.strip_prefix("inbounds")
                && inb.starts_with(char::is_whitespace)
            {
                rest = inb.trim_start();
            }
            let _ = rest;
            Some(8)
        }
        "icmp" | "fcmp" => Some(16),
        "load" => {
            if let Some(after) = rest.strip_prefix("atomic ") {
                rest = after.trim_start();
            }
            if let Some(after) = rest.strip_prefix("volatile ") {
                rest = after.trim_start();
            }
            let (ty, _) = take_llvm_type(rest)?;
            aggregate_spill_bytes(ty, 2, types)
        }
        "phi" => {
            while let Some(after) = rest
                .strip_prefix("nsw ")
                .or_else(|| rest.strip_prefix("nuw "))
                .or_else(|| rest.strip_prefix("nnan "))
                .or_else(|| rest.strip_prefix("ninf "))
                .or_else(|| rest.strip_prefix("nsz "))
                .or_else(|| rest.strip_prefix("fast "))
            {
                rest = after.trim_start();
            }
            let (ty, after_ty) = take_llvm_type(rest)?;
            let edges = split_top_level(after_ty.trim(), b',')
                .into_iter()
                .filter(|part| !part.trim().is_empty())
                .count() as u64;
            aggregate_spill_bytes(ty, edges.checked_add(2)?, types)
        }
        "select" => {
            while let Some(after) = rest
                .strip_prefix("nnan ")
                .or_else(|| rest.strip_prefix("ninf "))
                .or_else(|| rest.strip_prefix("nsz "))
                .or_else(|| rest.strip_prefix("fast "))
            {
                rest = after.trim_start();
            }
            let parts = split_top_level(rest, b',');
            let true_arm = parts.get(1)?.trim();
            let (ty, _) = take_llvm_type(true_arm)?;
            aggregate_spill_bytes(ty, 2, types)
        }
        "insertvalue" => {
            let (agg_ty, _) = take_llvm_type(rest)?;
            aggregate_spill_bytes(agg_ty, 2, types)
        }
        "extractvalue" => {
            let (agg_ty, _) = take_llvm_type(rest)?;
            align_up(types.size(agg_ty)?.max(8), 8)
        }
        "zext" | "sext" | "trunc" | "bitcast" | "ptrtoint" | "inttoptr" | "fpext" | "fptrunc"
        | "fptosi" | "fptoui" | "sitofp" | "uitofp" | "addrspacecast" => {
            let idx = rest.rfind(" to ")?;
            let (ty, _) = take_llvm_type(&rest[idx + 4..])?;
            align_up(types.size(ty)?.max(8), 8)
        }
        "atomicrmw" => {
            if let Some(after) = rest.strip_prefix("volatile ") {
                rest = after.trim_start();
            }
            let op_end = rest.bytes().position(|b| b.is_ascii_whitespace())?;
            rest = rest[op_end..].trim_start();
            let parts = split_top_level(rest, b',');
            let val_part = parts.get(1)?.trim();
            let (ty, _) = take_llvm_type(val_part)?;
            align_up(types.size(ty)?.max(8), 8)
        }
        "cmpxchg" => {
            if let Some(after) = rest.strip_prefix("weak ") {
                rest = after.trim_start();
            }
            if let Some(after) = rest.strip_prefix("volatile ") {
                rest = after.trim_start();
            }
            let parts = split_top_level(rest, b',');
            let cmp_part = parts.get(1)?.trim();
            let (ty, _) = take_llvm_type(cmp_part)?;
            align_up(types.size(ty)?.saturating_add(8).max(16), 8)
        }
        "extractelement" => Some(16),
        "insertelement" | "shufflevector" => {
            let (vec_ty, _) = take_llvm_type(rest)?;
            align_up(types.size(vec_ty)?.max(16), 16)
        }
        "freeze" => {
            while let Some(after) = rest
                .strip_prefix("nnan ")
                .or_else(|| rest.strip_prefix("ninf "))
                .or_else(|| rest.strip_prefix("nsz "))
                .or_else(|| rest.strip_prefix("fast "))
            {
                rest = after.trim_start();
            }
            let (ty, _) = take_llvm_type(rest)?;
            aggregate_spill_bytes(ty, 2, types)
        }
        "fneg" => {
            while let Some(after) = rest
                .strip_prefix("nnan ")
                .or_else(|| rest.strip_prefix("ninf "))
                .or_else(|| rest.strip_prefix("nsz "))
                .or_else(|| rest.strip_prefix("fast "))
            {
                rest = after.trim_start();
            }
            let (ty, _) = take_llvm_type(rest)?;
            align_up(types.size(ty)?.max(8), 8)
        }
        "add" | "sub" | "mul" | "udiv" | "sdiv" | "urem" | "srem" | "shl" | "lshr" | "ashr"
        | "and" | "or" | "xor" | "fadd" | "fsub" | "fmul" | "fdiv" | "frem" => {
            while let Some(after) = rest
                .strip_prefix("nsw ")
                .or_else(|| rest.strip_prefix("nuw "))
                .or_else(|| rest.strip_prefix("exact "))
                .or_else(|| rest.strip_prefix("disjoint "))
                .or_else(|| rest.strip_prefix("nnan "))
                .or_else(|| rest.strip_prefix("ninf "))
                .or_else(|| rest.strip_prefix("nsz "))
                .or_else(|| rest.strip_prefix("arcp "))
                .or_else(|| rest.strip_prefix("contract "))
                .or_else(|| rest.strip_prefix("afn "))
                .or_else(|| rest.strip_prefix("reassoc "))
                .or_else(|| rest.strip_prefix("fast "))
            {
                rest = after.trim_start();
            }
            let (ty, _) = take_llvm_type(rest)?;
            align_up(types.size(ty)?.max(8), 8)
        }
        _ => None,
    }
}

fn analyze_function<'a>(
    header: &'a str,
    body_lines: &[&'a str],
    types: &mut TypeTable<'a>,
    env_drops: &[&'a str],
    env_clones: &[&'a str],
) -> Option<FunctionSummary<'a>> {
    let def_call = callable(header, true)?;
    let fn_name = def_call.name;
    let params_str = &header[def_call.open + 1..def_call.close];
    let attrs = &header[def_call.close + 1..];
    let noinline = attrs.split_whitespace().any(|tok| tok == "noinline");
    let alwaysinline = !noinline && attrs.split_whitespace().any(|tok| tok == "alwaysinline");
    let mut call_counts: BTreeMap<&'a str, usize> = BTreeMap::new();

    let mut frame_bytes = FRAME_PROLOGUE_BYTES;
    if header.contains("\"tz-cpu\"=\"") {
        frame_bytes = frame_bytes.saturating_add(CPU_DISPATCH_STUB_BYTES);
    }
    let Some(param_bytes) = parse_parameter_bytes(params_str, types) else {
        return Some(FunctionSummary {
            name: fn_name,
            raw_frame: None,
            has_unbounded_op: true,
            noinline,
            alwaysinline,
            extra_leaf_bytes: 0,
            callees: BTreeSet::new(),
            call_counts,
            constructed_desc: None,
            io_runs: Vec::new(),
            io_returns: None,
        });
    };
    frame_bytes = frame_bytes.saturating_add(param_bytes);

    let mut max_call_args_bytes = 0u64;
    let mut extra_leaf_bytes = 0u64;
    let mut callees = BTreeSet::new();
    let mut has_unbounded_op = false;
    let mut in_entry = true;
    let mut saw_first_label = false;

    let mut constructed_desc: Option<&'a str> = None;
    let mut io_runs: Vec<(&'a str, IoExpr<'a>)> = Vec::new();
    let mut io_returns: Vec<IoExpr<'a>> = Vec::new();
    let mut saw_io_ret = false;
    let mut all_io_rets_known = true;

    let mut zeroed_slots: BTreeSet<&'a str> = BTreeSet::new();
    let mut closure_slots: BTreeMap<&'a str, &'a str> = BTreeMap::new();
    let mut io_slots: BTreeMap<&'a str, IoExpr<'a>> = BTreeMap::new();
    let mut zero_ssa: BTreeSet<&'a str> = BTreeSet::new();
    let mut closure_ssa: BTreeMap<&'a str, &'a str> = BTreeMap::new();
    let mut io_ssa: BTreeMap<&'a str, IoExpr<'a>> = BTreeMap::new();

    for &raw_line in body_lines {
        let code = raw_line.split(';').next().unwrap_or("").trim_end();
        let trimmed = code.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        if !code.starts_with([' ', '\t']) && trimmed.ends_with(':') {
            if saw_first_label {
                in_entry = false;
            } else {
                saw_first_label = true;
            }
            zeroed_slots.clear();
            closure_slots.clear();
            io_slots.clear();
            continue;
        }
        if [
            "invoke ",
            "callbr ",
            "indirectbr ",
            "resume ",
            "catchswitch ",
            "cleanupret ",
            "catchret ",
        ]
        .iter()
        .any(|kw| trimmed.starts_with(kw) || trimmed.contains(&format!(" = {kw}")))
        {
            return Some(FunctionSummary {
                name: fn_name,
                raw_frame: None,
                has_unbounded_op: true,
                noinline,
                alwaysinline,
                extra_leaf_bytes,
                callees,
                call_counts,
                constructed_desc,
                io_runs,
                io_returns: None,
            });
        }

        if let Some((lhs, rhs)) = trimmed.split_once(" = ")
            && lhs.starts_with('%')
            && (rhs.starts_with("alloca ") || rhs.starts_with("alloca\t"))
        {
            if !in_entry {
                return Some(FunctionSummary {
                    name: fn_name,
                    raw_frame: None,
                    has_unbounded_op: true,
                    noinline,
                    alwaysinline,
                    extra_leaf_bytes,
                    callees,
                    call_counts,
                    constructed_desc,
                    io_runs,
                    io_returns: None,
                });
            }
            let Some(alloca_bytes) = parse_alloca_bytes(rhs, types) else {
                return Some(FunctionSummary {
                    name: fn_name,
                    raw_frame: None,
                    has_unbounded_op: true,
                    noinline,
                    alwaysinline,
                    extra_leaf_bytes,
                    callees,
                    call_counts,
                    constructed_desc,
                    io_runs,
                    io_returns: None,
                });
            };
            let Some(next) = frame_bytes.checked_add(alloca_bytes) else {
                return Some(FunctionSummary {
                    name: fn_name,
                    raw_frame: None,
                    has_unbounded_op: true,
                    noinline,
                    alwaysinline,
                    extra_leaf_bytes,
                    callees,
                    call_counts,
                    constructed_desc,
                    io_runs,
                    io_returns: None,
                });
            };
            frame_bytes = next;
            continue;
        }

        // Track intra-block stores and loads for zeroed slots, closures, and IO actions.
        if let Some(store_rest) = trimmed.strip_prefix("store ")
            && !store_rest.starts_with("atomic ")
            && !store_rest.starts_with("volatile ")
        {
            let parts = split_top_level(store_rest, b',');
            if parts.len() >= 2
                && let Some(slot) = parts[1].trim().strip_prefix("ptr ").map(str::trim)
                && slot.starts_with('%')
            {
                let val_part = parts[0].trim();
                let val_tok = last_operand_token(val_part);
                if val_tok == "zeroinitializer" {
                    zeroed_slots.insert(slot);
                    closure_slots.remove(slot);
                    io_slots.remove(slot);
                } else {
                    zeroed_slots.remove(slot);
                    if val_part.starts_with("%tz.closure ") {
                        if let Some(&desc) = closure_ssa.get(val_tok) {
                            closure_slots.insert(slot, desc);
                        } else {
                            closure_slots.remove(slot);
                        }
                        io_slots.remove(slot);
                    } else if val_part.starts_with("%\"tz.record.IO.IO[") {
                        if let Some(expr) = io_ssa.get(val_tok).cloned() {
                            io_slots.insert(slot, expr);
                        } else {
                            io_slots.remove(slot);
                        }
                        closure_slots.remove(slot);
                    } else {
                        closure_slots.remove(slot);
                        io_slots.remove(slot);
                    }
                }
            }
            continue;
        }

        let is_plain_load = trimmed
            .split_once(" = ")
            .is_some_and(|(_, rhs)| rhs.starts_with("load ") && !rhs.starts_with("load atomic "));
        if !is_plain_load {
            zeroed_slots.retain(|&slot| !mentions_slot_outside_load_store(trimmed, slot));
            closure_slots.retain(|&slot, _| !mentions_slot_outside_load_store(trimmed, slot));
            io_slots.retain(|&slot, _| !mentions_slot_outside_load_store(trimmed, slot));
        }

        if trimmed.contains("call ") {
            if trimmed.contains(" asm ") || trimmed.contains(" asm\"") {
                return Some(FunctionSummary {
                    name: fn_name,
                    raw_frame: None,
                    has_unbounded_op: true,
                    noinline,
                    alwaysinline,
                    extra_leaf_bytes,
                    callees,
                    call_counts,
                    constructed_desc,
                    io_runs,
                    io_returns: None,
                });
            }
            let Some(call) = callable(trimmed, false) else {
                return Some(FunctionSummary {
                    name: fn_name,
                    raw_frame: None,
                    has_unbounded_op: true,
                    noinline,
                    alwaysinline,
                    extra_leaf_bytes,
                    callees,
                    call_counts,
                    constructed_desc,
                    io_runs,
                    io_returns: None,
                });
            };
            let args_text = trimmed[call.open + 1..call.close].trim();
            let arg_parts = if args_text.is_empty() {
                Vec::new()
            } else {
                split_top_level(args_text, b',')
            };
            let arg_count = arg_parts.len() as u64;
            let mut call_area = CALL_ARG_BASE_BYTES
                .saturating_add(arg_count.saturating_mul(CALL_ARG_PER_OPERAND_BYTES));
            for arg in &arg_parts {
                if let Some((arg_ty, _)) = take_llvm_type(arg.trim())
                    && is_aggregate_type(arg_ty)
                {
                    let Some(size) = types.size(arg_ty) else {
                        has_unbounded_op = true;
                        break;
                    };
                    if size > LARGE_AGGREGATE_BYTES {
                        has_unbounded_op = true;
                        break;
                    }
                    let Some(arg_leaf) = types.leaf_arg_bytes(arg_ty) else {
                        has_unbounded_op = true;
                        break;
                    };
                    call_area = call_area.saturating_add(arg_leaf);
                }
            }
            max_call_args_bytes = max_call_args_bytes.max(call_area);

            if call.name.starts_with('%') {
                if fn_name == "@tz.closure.drop" {
                    callees.extend(env_drops.iter().copied());
                } else if fn_name == "@tz.closure.clone" {
                    callees.extend(env_clones.iter().copied());
                } else if fn_name == "@tz.abi.take" {
                    callees.insert("@tsuzuri_tracked_disown");
                } else {
                    has_unbounded_op = true;
                }
            } else if call.name == "@tz.closure.drop" && arg_parts.len() == 1 {
                let arg_tok = last_operand_token(arg_parts[0]);
                if arg_tok == "zeroinitializer" || zero_ssa.contains(arg_tok) {
                    // Dropping a moved-from (`env == null`) closure exits immediately in `@tz.closure.drop`.
                    extra_leaf_bytes = extra_leaf_bytes.max(512);
                } else {
                    callees.insert(call.name);
                    *call_counts.entry(call.name).or_insert(0) += 1;
                }
            } else if call.name.starts_with("@tz.fn.IO.run") && arg_parts.len() == 1 {
                let arg_tok = last_operand_token(arg_parts[0]);
                if let Some(expr) = io_ssa.get(arg_tok).cloned() {
                    io_runs.push((call.name, expr));
                } else {
                    callees.insert(call.name);
                    *call_counts.entry(call.name).or_insert(0) += 1;
                }
            } else {
                callees.insert(call.name);
                *call_counts.entry(call.name).or_insert(0) += 1;
            }

            if let Some((lhs, rhs)) = trimmed.split_once(" = ")
                && lhs.starts_with('%')
                && !call.name.starts_with('%')
                && let Some(ret_ty) = call_return_type(rhs)
                && ret_ty.starts_with("%\"tz.record.IO.IO[")
            {
                if (call.name.starts_with("@tz.fn.IO.map")
                    || call.name.starts_with("@tz.fn.IO.BindReturn"))
                    && arg_parts.len() == 2
                {
                    let a0 = last_operand_token(arg_parts[0]);
                    let a1 = last_operand_token(arg_parts[1]);
                    if let (Some(&t_desc), Some(inner)) =
                        (closure_ssa.get(a0), io_ssa.get(a1).cloned())
                    {
                        io_ssa.insert(
                            lhs,
                            IoExpr::Map {
                                map_fn: call.name,
                                transform_desc: t_desc,
                                inner: Box::new(inner),
                            },
                        );
                    }
                } else {
                    io_ssa.insert(lhs, IoExpr::FromCall(call.name));
                }
            }
        }

        if let Some((lhs, rhs)) = trimmed.split_once(" = ")
            && lhs.starts_with('%')
        {
            if is_plain_load {
                let parts = split_top_level(rhs, b',');
                if parts.len() >= 2
                    && let Some(slot) = parts[1].trim().strip_prefix("ptr ").map(str::trim)
                {
                    if zeroed_slots.contains(slot) {
                        zero_ssa.insert(lhs);
                    }
                    if let Some(&desc) = closure_slots.get(slot) {
                        closure_ssa.insert(lhs, desc);
                    }
                    if let Some(expr) = io_slots.get(slot).cloned() {
                        io_ssa.insert(lhs, expr);
                    }
                }
            } else if let Some(ev_rest) = rhs.strip_prefix("extractvalue ") {
                let parts = split_top_level(ev_rest, b',');
                if let Some(first) = parts.first() {
                    let agg_tok = last_operand_token(first);
                    if agg_tok == "zeroinitializer" || zero_ssa.contains(agg_tok) {
                        zero_ssa.insert(lhs);
                    }
                }
            } else if let Some(iv_rest) = rhs.strip_prefix("insertvalue ") {
                let parts = split_top_level(iv_rest, b',');
                if parts.len() == 3 {
                    let base_part = parts[0].trim();
                    let val_part = parts[1].trim();
                    let idx_part = parts[2].trim();
                    if base_part.starts_with("%tz.closure ") {
                        if idx_part == "0"
                            && let Some(desc) = val_part.strip_prefix("ptr ").map(str::trim)
                            && desc.starts_with("@tz.desc.")
                        {
                            closure_ssa.insert(lhs, desc);
                            if constructed_desc.is_none() {
                                constructed_desc = Some(desc);
                            }
                        } else if idx_part == "1" {
                            let base_tok = last_operand_token(base_part);
                            if let Some(&desc) = closure_ssa.get(base_tok) {
                                closure_ssa.insert(lhs, desc);
                            }
                        }
                    } else if base_part.starts_with("%\"tz.record.IO.IO[") && idx_part == "0" {
                        let val_tok = last_operand_token(val_part);
                        if let Some(&desc) = closure_ssa.get(val_tok) {
                            io_ssa.insert(lhs, IoExpr::LeafDesc(desc));
                        }
                    }
                }
            }

            let Some(spill_bytes) = ssa_result_spill_bytes(rhs, types) else {
                return Some(FunctionSummary {
                    name: fn_name,
                    raw_frame: None,
                    has_unbounded_op: true,
                    noinline,
                    alwaysinline,
                    extra_leaf_bytes,
                    callees,
                    call_counts,
                    constructed_desc,
                    io_runs,
                    io_returns: None,
                });
            };
            let Some(next) = frame_bytes.checked_add(spill_bytes) else {
                return Some(FunctionSummary {
                    name: fn_name,
                    raw_frame: None,
                    has_unbounded_op: true,
                    noinline,
                    alwaysinline,
                    extra_leaf_bytes,
                    callees,
                    call_counts,
                    constructed_desc,
                    io_runs,
                    io_returns: None,
                });
            };
            frame_bytes = next;
        }

        if let Some(ret_rest) = trimmed.strip_prefix("ret ") {
            in_entry = false;
            let ret_rest = ret_rest.trim();
            if ret_rest.starts_with("%\"tz.record.IO.IO[") {
                saw_io_ret = true;
                let ret_tok = last_operand_token(ret_rest);
                if let Some(expr) = io_ssa.get(ret_tok).cloned() {
                    io_returns.push(expr);
                } else {
                    all_io_rets_known = false;
                }
            }
        } else if ["br ", "switch ", "unreachable"]
            .iter()
            .any(|term| trimmed.starts_with(term))
            || trimmed == "ret void"
        {
            in_entry = false;
        }
    }

    frame_bytes = frame_bytes.saturating_add(max_call_args_bytes);
    Some(FunctionSummary {
        name: fn_name,
        raw_frame: Some(frame_bytes),
        has_unbounded_op,
        noinline,
        alwaysinline,
        extra_leaf_bytes,
        callees,
        call_counts,
        constructed_desc,
        io_runs,
        io_returns: (saw_io_ret && all_io_rets_known && !io_returns.is_empty())
            .then_some(io_returns),
    })
}

/// Iterative Tarjan SCC; returns components in reverse topological order (callees before callers).
fn tarjan_scc(edges: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let count = edges.len();
    let mut order = vec![usize::MAX; count];
    let mut low = vec![0usize; count];
    let mut on_stack = vec![false; count];
    let mut stack = Vec::new();
    let mut next = 0usize;
    let mut found = Vec::new();
    for root in 0..count {
        if order[root] != usize::MAX {
            continue;
        }
        let mut work = vec![(root, 0usize)];
        order[root] = next;
        low[root] = next;
        next += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(&mut (node, ref mut pos)) = work.last_mut() {
            if let Some(&target) = edges[node].get(*pos) {
                *pos += 1;
                if order[target] == usize::MAX {
                    order[target] = next;
                    low[target] = next;
                    next += 1;
                    stack.push(target);
                    on_stack[target] = true;
                    work.push((target, 0));
                } else if on_stack[target] {
                    low[node] = low[node].min(order[target]);
                }
                continue;
            }
            work.pop();
            if let Some(&(parent, _)) = work.last() {
                low[parent] = low[parent].min(low[node]);
            }
            if low[node] == order[node] {
                let mut component = Vec::new();
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    component.push(member);
                    if member == node {
                        break;
                    }
                }
                found.push(component);
            }
        }
    }
    found
}

#[derive(Clone, Copy)]
enum MemoState<T> {
    Unvisited,
    Visiting,
    Done(Option<T>),
}

#[derive(Clone, Copy)]
struct IoBounds {
    run_bytes: u64,
    drop_bytes: u64,
    inline_bytes: u64,
}

struct StackSolver<'a, 'b> {
    summaries: &'b [FunctionSummary<'a>],
    name_to_id: &'b BTreeMap<&'a str, usize>,
    descs: &'b BTreeMap<&'a str, ClosureDesc<'a>>,
    edges: &'b [Vec<usize>],
    edge_counts: &'b [Vec<usize>],
    leaf_helper_max: &'b [Option<u64>],
    in_cycle: &'b [bool],
    closure_drop_frame: u64,
    effective_memo: Vec<MemoState<u64>>,
    inline_memo: Vec<MemoState<u64>>,
    stack_memo: Vec<MemoState<u64>>,
    io_memo: Vec<MemoState<IoBounds>>,
}

impl<'a, 'b> StackSolver<'a, 'b> {
    /// Effective own frame `E(f)`: `F(f)` plus `count * E(h)` for every `alwaysinline` callee `h`
    /// (always inlined even at `-O0`, where Clang does not share stack slots across calls; GB09).
    fn effective_frame_of(&mut self, id: usize) -> Option<u64> {
        match self.effective_memo[id] {
            MemoState::Done(res) => return res,
            MemoState::Visiting => return None,
            MemoState::Unvisited => {}
        }
        if self.in_cycle[id] || self.summaries[id].has_unbounded_op {
            self.effective_memo[id] = MemoState::Done(None);
            return None;
        }
        let Some(mut total) = self.summaries[id].raw_frame else {
            self.effective_memo[id] = MemoState::Done(None);
            return None;
        };
        self.effective_memo[id] = MemoState::Visiting;
        for idx in 0..self.edges[id].len() {
            let v = self.edges[id][idx];
            if self.summaries[v].alwaysinline {
                let count = self.edge_counts[id][idx] as u64;
                let Some(callee_e) = self.effective_frame_of(v) else {
                    self.effective_memo[id] = MemoState::Done(None);
                    return None;
                };
                let Some(next) = callee_e
                    .checked_mul(count)
                    .and_then(|add| total.checked_add(add))
                else {
                    self.effective_memo[id] = MemoState::Done(None);
                    return None;
                };
                total = next;
            }
        }
        self.effective_memo[id] = MemoState::Done(Some(total));
        Some(total)
    }

    /// Bytes a callee `g` can contribute when LLVM inlines `g` into its caller (`I(g)`): 0 for
    /// `noinline`, recursive, or missing-body functions; otherwise `E(g)` plus the largest child
    /// inline contribution (at `-O1..=-O3` non-overlapping sibling allocas share stack slots).
    fn inline_of(&mut self, id: usize) -> Option<u64> {
        match self.inline_memo[id] {
            MemoState::Done(res) => return res,
            MemoState::Visiting => return None,
            MemoState::Unvisited => {}
        }
        if self.in_cycle[id]
            || self.summaries[id].has_unbounded_op
            || self.summaries[id].noinline
            || self.summaries[id].raw_frame.is_none()
        {
            self.inline_memo[id] = MemoState::Done(Some(0));
            return Some(0);
        }
        let Some(own_e) = self.effective_frame_of(id) else {
            self.inline_memo[id] = MemoState::Done(None);
            return None;
        };
        self.inline_memo[id] = MemoState::Visiting;
        let mut max_child_inline = 0u64;
        for idx in 0..self.edges[id].len() {
            let v = self.edges[id][idx];
            let Some(child_i) = self.callee_inline_contribution(v) else {
                self.inline_memo[id] = MemoState::Done(None);
                return None;
            };
            max_child_inline = max_child_inline.max(child_i);
        }
        for idx in 0..self.summaries[id].io_runs.len() {
            let expr_cloned = self.summaries[id].io_runs[idx].1.clone();
            if let Some(bounds) = self.eval_io_expr(&expr_cloned, 0) {
                max_child_inline = max_child_inline.max(bounds.inline_bytes);
            }
        }
        let res = own_e.checked_add(max_child_inline);
        self.inline_memo[id] = MemoState::Done(res);
        res
    }

    fn callee_inline_contribution(&mut self, v: usize) -> Option<u64> {
        let full_i = self.inline_of(v)?;
        if self.summaries[v].alwaysinline && !self.in_cycle[v] {
            let e = self.effective_frame_of(v)?;
            Some(full_i.saturating_sub(e))
        } else {
            Some(full_i)
        }
    }

    fn stack_of(&mut self, id: usize) -> Option<u64> {
        match self.stack_memo[id] {
            MemoState::Done(res) => return res,
            MemoState::Visiting => return None,
            MemoState::Unvisited => {}
        }
        if self.in_cycle[id] || self.summaries[id].has_unbounded_op {
            self.stack_memo[id] = MemoState::Done(None);
            return None;
        }
        let (Some(own_e), Some(helper_max)) =
            (self.effective_frame_of(id), self.leaf_helper_max[id])
        else {
            self.stack_memo[id] = MemoState::Done(None);
            return None;
        };
        self.stack_memo[id] = MemoState::Visiting;

        let mut calls: Vec<(u64, u64)> = Vec::new();
        let mut best1 = 0u64;
        let mut best2 = 0u64;
        let mut record_inline = |val: u64, count: usize| {
            for _ in 0..count.min(2) {
                if val >= best1 {
                    best2 = best1;
                    best1 = val;
                } else if val > best2 {
                    best2 = val;
                }
            }
        };

        for idx in 0..self.edges[id].len() {
            let v = self.edges[id][idx];
            let count = self.edge_counts[id][idx];
            let Some(callee_stack_full) = self.stack_of(v) else {
                self.stack_memo[id] = MemoState::Done(None);
                return None;
            };
            let Some(callee_inline) = self.callee_inline_contribution(v) else {
                self.stack_memo[id] = MemoState::Done(None);
                return None;
            };
            let callee_stack = if self.summaries[v].alwaysinline {
                let Some(callee_e) = self.effective_frame_of(v) else {
                    self.stack_memo[id] = MemoState::Done(None);
                    return None;
                };
                callee_stack_full.saturating_sub(callee_e)
            } else {
                callee_stack_full
            };
            record_inline(callee_inline, count);
            calls.push((callee_stack, callee_inline));
        }
        for idx in 0..self.summaries[id].io_runs.len() {
            let (run_fn, ref expr) = self.summaries[id].io_runs[idx];
            let Some(&run_id) = self.name_to_id.get(run_fn) else {
                self.stack_memo[id] = MemoState::Done(None);
                return None;
            };
            let Some(run_frame) = self.summaries[run_id].raw_frame else {
                self.stack_memo[id] = MemoState::Done(None);
                return None;
            };
            let expr_cloned = expr.clone();
            let Some(bounds) = self.eval_io_expr(&expr_cloned, 0) else {
                self.stack_memo[id] = MemoState::Done(None);
                return None;
            };
            let drop_total = self.closure_drop_frame.checked_add(bounds.drop_bytes)?;
            let run_total = run_frame.checked_add(bounds.run_bytes.max(drop_total))?;
            record_inline(bounds.inline_bytes, 1);
            calls.push((run_total, bounds.inline_bytes));
        }

        let Some(mut max_callee) = helper_max
            .max(self.summaries[id].extra_leaf_bytes)
            .checked_add(best1)
        else {
            self.stack_memo[id] = MemoState::Done(None);
            return None;
        };
        for (call_stack, call_inline) in calls {
            let other_inline = if call_inline == best1 { best2 } else { best1 };
            let Some(total_call) = call_stack.checked_add(other_inline) else {
                self.stack_memo[id] = MemoState::Done(None);
                return None;
            };
            max_callee = max_callee.max(total_call);
        }

        let res = own_e.checked_add(max_callee);
        self.stack_memo[id] = MemoState::Done(res);
        res
    }

    fn fn_io_bounds(&mut self, id: usize, depth: usize) -> Option<IoBounds> {
        if depth > 64 {
            return None;
        }
        match self.io_memo[id] {
            MemoState::Done(res) => return res,
            MemoState::Visiting => return None,
            MemoState::Unvisited => {}
        }
        let Some(rets) = self.summaries[id].io_returns.clone() else {
            self.io_memo[id] = MemoState::Done(None);
            return None;
        };
        self.io_memo[id] = MemoState::Visiting;
        let mut max_run = 0u64;
        let mut max_drop = 0u64;
        let mut max_inline = 0u64;
        for expr in &rets {
            let Some(b) = self.eval_io_expr(expr, depth + 1) else {
                self.io_memo[id] = MemoState::Done(None);
                return None;
            };
            max_run = max_run.max(b.run_bytes);
            max_drop = max_drop.max(b.drop_bytes);
            max_inline = max_inline.max(b.inline_bytes);
        }
        let out = Some(IoBounds {
            run_bytes: max_run,
            drop_bytes: max_drop,
            inline_bytes: max_inline,
        });
        self.io_memo[id] = MemoState::Done(out);
        out
    }

    fn eval_io_expr(&mut self, expr: &IoExpr<'a>, depth: usize) -> Option<IoBounds> {
        if depth > 64 {
            return None;
        }
        match expr {
            IoExpr::LeafDesc(desc_name) => {
                let desc = self.descs.get(desc_name)?;
                let apply_id = *self.name_to_id.get(desc.apply)?;
                let run_bytes = self.stack_of(apply_id)?;
                let inline_bytes = self.inline_of(apply_id)?;
                let drop_bytes = match desc.drop {
                    Some(drop_fn) => {
                        let drop_id = *self.name_to_id.get(drop_fn)?;
                        self.stack_of(drop_id)?
                    }
                    None => 0,
                };
                Some(IoBounds {
                    run_bytes,
                    drop_bytes,
                    inline_bytes,
                })
            }
            IoExpr::FromCall(callee_name) => {
                let callee_id = *self.name_to_id.get(callee_name)?;
                self.fn_io_bounds(callee_id, depth + 1)
            }
            IoExpr::Map {
                map_fn,
                transform_desc,
                inner,
            } => {
                let inner_b = self.eval_io_expr(inner, depth + 1)?;
                let t_desc = self.descs.get(transform_desc)?;
                let t_apply_id = *self.name_to_id.get(t_desc.apply)?;
                let t_run = self.stack_of(t_apply_id)?;
                let t_inline = self.inline_of(t_apply_id)?;
                let t_drop = match t_desc.drop {
                    Some(drop_fn) => {
                        let drop_id = *self.name_to_id.get(drop_fn)?;
                        self.stack_of(drop_id)?
                    }
                    None => 0,
                };

                let map_id = *self.name_to_id.get(map_fn)?;
                let map_desc_name = self.summaries[map_id].constructed_desc?;
                let map_desc = self.descs.get(map_desc_name)?;
                let map_apply_id = *self.name_to_id.get(map_desc.apply)?;
                let map_apply_frame = self.summaries[map_apply_id].raw_frame?;
                let mut map_body_frame = 512u64;
                for &callee in &self.summaries[map_apply_id].callees {
                    if let Some(&cid) = self.name_to_id.get(callee) {
                        map_body_frame = map_body_frame.max(self.summaries[cid].raw_frame?);
                    }
                }
                let wrapper_run = map_apply_frame.checked_add(map_body_frame)?;
                let sub_peak = inner_b
                    .run_bytes
                    .max(t_run)
                    .max(self.closure_drop_frame.checked_add(inner_b.drop_bytes)?)
                    .max(self.closure_drop_frame.checked_add(t_drop)?);
                let run_bytes = wrapper_run.checked_add(sub_peak)?;

                let map_drop_own = match map_desc.drop {
                    Some(drop_fn) => {
                        let drop_id = *self.name_to_id.get(drop_fn)?;
                        self.summaries[drop_id].raw_frame?.saturating_add(2048)
                    }
                    None => 0,
                };
                let drop_bytes = map_drop_own
                    .checked_add(self.closure_drop_frame)?
                    .checked_add(inner_b.drop_bytes.max(t_drop))?;
                Some(IoBounds {
                    run_bytes,
                    drop_bytes,
                    inline_bytes: inner_b.inline_bytes.max(t_inline),
                })
            }
        }
    }
}

/// Computes static stack bounds for `@tz.tzroutine.start.*` entry functions in `ir` and rewrites
/// bounded `@tsuzuri_tz_go` spawn sites to `@tsuzuri_tz_spawn_sized`.
pub(crate) fn with_sized_spawns(ir: String) -> String {
    if !ir.contains("@tsuzuri_tz_go(ptr @tz.tzroutine.start.") {
        return ir;
    }
    let lines: Vec<&str> = ir.lines().collect();
    let mut types = TypeTable::parse(&lines);
    let descs = parse_closure_descs(&lines);

    // First pass: locate all `define ... { ... }` blocks and collect `@tz.env.{drop,clone}.*` / `@tz.seq.{drop,clone}.*`.
    let mut raw_defs: Vec<(&str, usize, usize)> = Vec::new();
    let mut env_drops: Vec<&str> = Vec::new();
    let mut env_clones: Vec<&str> = Vec::new();
    let mut has_owned_timer_drop = false;

    let mut idx = 0usize;
    while idx < lines.len() {
        let header = lines[idx].trim_end();
        if header.starts_with("define ") && header.ends_with('{') {
            let start = idx;
            idx += 1;
            while idx < lines.len() && lines[idx].trim_end() != "}" {
                idx += 1;
            }
            if idx < lines.len() {
                if let Some(call) = callable(header, true) {
                    if call.name.starts_with("@tz.env.drop.")
                        || call.name.starts_with("@tz.seq.drop.")
                    {
                        env_drops.push(call.name);
                    } else if call.name.starts_with("@tz.env.clone.")
                        || call.name.starts_with("@tz.seq.clone.")
                    {
                        env_clones.push(call.name);
                    } else if call.name == "@tz.tzroutine.owned.drop" {
                        has_owned_timer_drop = true;
                    }
                    raw_defs.push((header, start + 1, idx));
                }
            }
        }
        idx += 1;
    }

    let mut summaries = Vec::with_capacity(raw_defs.len());
    let mut name_to_id: BTreeMap<&str, usize> = BTreeMap::new();
    for (header, body_start, body_end) in &raw_defs {
        if let Some(summary) = analyze_function(
            header,
            &lines[*body_start..*body_end],
            &mut types,
            &env_drops,
            &env_clones,
        ) {
            let id = summaries.len();
            name_to_id.insert(summary.name, id);
            summaries.push(summary);
        }
    }

    let count = summaries.len();
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut edge_counts: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut leaf_helper_max: Vec<Option<u64>> = vec![Some(0); count];

    for (id, summary) in summaries.iter().enumerate() {
        if summary.raw_frame.is_none() || summary.has_unbounded_op {
            leaf_helper_max[id] = None;
            continue;
        }
        let mut max_helper = 0u64;
        let mut ok = true;
        for &callee in &summary.callees {
            if let Some(&target_id) = name_to_id.get(callee) {
                edges[id].push(target_id);
                edge_counts[id].push(summary.call_counts.get(callee).copied().unwrap_or(1));
            } else if let Some(helper_bytes) =
                bounded_runtime_helper_bytes(callee, has_owned_timer_drop)
            {
                max_helper = max_helper.max(helper_bytes);
            } else {
                ok = false;
                break;
            }
        }
        leaf_helper_max[id] = ok.then_some(max_helper);
    }

    let mut in_cycle = vec![false; count];
    for component in tarjan_scc(&edges) {
        if component.len() > 1 || edges[component[0]].contains(&component[0]) {
            for member in component {
                in_cycle[member] = true;
            }
        }
    }

    let closure_drop_frame = name_to_id
        .get("@tz.closure.drop")
        .and_then(|&id| summaries[id].raw_frame)
        .unwrap_or(512);
    let mut solver = StackSolver {
        summaries: &summaries,
        name_to_id: &name_to_id,
        descs: &descs,
        edges: &edges,
        edge_counts: &edge_counts,
        leaf_helper_max: &leaf_helper_max,
        in_cycle: &in_cycle,
        closure_drop_frame,
        effective_memo: vec![MemoState::Unvisited; count],
        inline_memo: vec![MemoState::Unvisited; count],
        stack_memo: vec![MemoState::Unvisited; count],
        io_memo: vec![MemoState::Unvisited; count],
    };

    // Rewrite bounded `@tsuzuri_tz_go(ptr @tz.tzroutine.start.*, ptr <env>)` call sites.
    let mut output = String::with_capacity(ir.len() + 256);
    let mut rewrote_any = false;
    let mut kept_unsized_go = false;

    for chunk in ir.split_inclusive('\n') {
        let trimmed = chunk.trim_start();
        if trimmed.starts_with("declare void @tsuzuri_tz_go(ptr, ptr)") {
            // Re-emitted at the end only if an unsized `@tsuzuri_tz_go` call remains.
            continue;
        }
        if trimmed.contains("call void @tsuzuri_tz_go(")
            && let Some(call) = callable(chunk, false)
            && call.name == "@tsuzuri_tz_go"
        {
            let args = &chunk[call.open + 1..call.close];
            let first_arg = split_top_level(args, b',')
                .first()
                .copied()
                .unwrap_or("")
                .trim();
            if let Some(target_sym) = first_arg.strip_prefix("ptr ").map(str::trim)
                && target_sym.starts_with("@tz.tzroutine.start.")
                && let Some(&id) = name_to_id.get(target_sym)
                && let Some(bound) = solver.stack_of(id)
            {
                let required = bound.saturating_add(SAFETY_MARGIN_BYTES);
                if required <= MAX_SIZED_STACK_BYTES {
                    let name_pos = chunk[..call.open]
                        .rfind("@tsuzuri_tz_go")
                        .expect("matched call.name");
                    output.push_str(&chunk[..name_pos]);
                    output.push_str("@tsuzuri_tz_spawn_sized(");
                    output.push_str(args);
                    let _ =
                        std::fmt::Write::write_fmt(&mut output, format_args!(", i64 {required}"));
                    output.push_str(&chunk[call.close..]);
                    rewrote_any = true;
                    continue;
                }
            }
            kept_unsized_go = true;
        } else if !trimmed.starts_with(';') && trimmed.contains("@tsuzuri_tz_go") {
            kept_unsized_go = true;
        }
        output.push_str(chunk);
    }

    if !rewrote_any {
        return ir;
    }
    if kept_unsized_go {
        output.push_str("declare void @tsuzuri_tz_go(ptr, ptr)\n");
    }
    output.push_str("declare void @tsuzuri_tz_spawn_sized(ptr, ptr, i64)\n");
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_closure_descs_accepts_macho_data_const_section() {
        let lines = [
            "@tz.desc.Main.plain.0 = internal unnamed_addr constant %tz.closure.desc { ptr @tz.apply.Main.plain.0, ptr null, ptr null }, section \"__DATA_CONST,__const\"",
            "@tz.desc.Main.heap.1 = internal unnamed_addr constant %tz.closure.desc { ptr @tz.apply.Main.heap.1, ptr @tz.env.clone.Main.heap.1, ptr @tz.env.drop.Main.heap.1 }, section \"__DATA_CONST,__const\"",
        ];
        let descs = parse_closure_descs(&lines);
        assert_eq!(descs.len(), 2);
        assert_eq!(
            descs["@tz.desc.Main.plain.0"].apply,
            "@tz.apply.Main.plain.0"
        );
        assert_eq!(descs["@tz.desc.Main.plain.0"].drop, None);
        assert_eq!(descs["@tz.desc.Main.heap.1"].apply, "@tz.apply.Main.heap.1");
        assert_eq!(
            descs["@tz.desc.Main.heap.1"].drop,
            Some("@tz.env.drop.Main.heap.1")
        );
    }

    #[test]
    fn rewrites_bounded_routine_and_keeps_recursive_or_extern_on_default() {
        let ir = "\
%tz.string = type { ptr, i64 }
define internal i64 @tz.fn.Main.leaf(i64 %arg0) nounwind {
entry:
  %v0 = add i64 %arg0, 1
  ret i64 %v0
}
define internal i8 @tz.apply.$once.1.0(ptr %env) nounwind {
entry:
  %v0 = call i64 @tz.fn.Main.leaf(i64 41)
  ret i8 0
}
define internal void @tz.tzroutine.start.$once.1.0(ptr %env) {
entry:
  %unit = call i8 @tz.apply.$once.1.0(ptr %env)
  ret void
}
define internal i64 @tz.fn.Main.rec_fn(i64 %arg0) nounwind {
entry:
  %v0 = call i64 @tz.fn.Main.rec_fn(i64 %arg0)
  ret i64 %v0
}
define internal i8 @tz.apply.$once.2.0(ptr %env) nounwind {
entry:
  %v0 = call i64 @tz.fn.Main.rec_fn(i64 1)
  ret i8 0
}
define internal void @tz.tzroutine.start.$once.2.0(ptr %env) {
entry:
  %unit = call i8 @tz.apply.$once.2.0(ptr %env)
  ret void
}
declare void @foreign_c(ptr)
define internal i8 @tz.apply.$once.3.0(ptr %env) nounwind {
entry:
  call void @foreign_c(ptr %env)
  ret i8 0
}
define internal void @tz.tzroutine.start.$once.3.0(ptr %env) {
entry:
  %unit = call i8 @tz.apply.$once.3.0(ptr %env)
  ret void
}
define i32 @main() {
entry:
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.1.0, ptr null), !dbg !1
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.2.0, ptr null)
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.3.0, ptr null)
  ret i32 0
}
declare void @tsuzuri_tz_go(ptr, ptr)
";
        let out = with_sized_spawns(ir.to_owned());
        assert!(
            out.contains("call void @tsuzuri_tz_spawn_sized(ptr @tz.tzroutine.start.$once.1.0, ptr null, i64 "),
            "{out}"
        );
        assert!(out.contains("), !dbg !1\n"), "{out}");
        assert!(
            out.contains("call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.2.0, ptr null)"),
            "{out}"
        );
        assert!(
            out.contains("call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.3.0, ptr null)"),
            "{out}"
        );
        assert!(
            out.contains("declare void @tsuzuri_tz_spawn_sized(ptr, ptr, i64)"),
            "{out}"
        );
        assert!(
            out.contains("declare void @tsuzuri_tz_go(ptr, ptr)"),
            "{out}"
        );
    }

    #[test]
    fn routes_net_read_to_medium_class_and_net_read_into_to_small_class() {
        let ir = "\
declare i64 @tsuzuri_net_read_into(i64, ptr, i64, i64)
declare i64 @tsuzuri_net_read(ptr, i32, i64, i64, i64)
define internal i8 @tz.apply.$once.small.0(ptr %env) nounwind {
entry:
  %r = call i64 @tsuzuri_net_read_into(i64 1, ptr %env, i64 64, i64 -1)
  ret i8 0
}
define internal void @tz.tzroutine.start.$once.small.0(ptr %env) {
entry:
  %u = call i8 @tz.apply.$once.small.0(ptr %env)
  ret void
}
define internal i8 @tz.apply.$once.medium.0(ptr %env) nounwind {
entry:
  %r = call i64 @tsuzuri_net_read(ptr %env, i32 0, i64 1, i64 4096, i64 -1)
  ret i8 0
}
define internal void @tz.tzroutine.start.$once.medium.0(ptr %env) {
entry:
  %u = call i8 @tz.apply.$once.medium.0(ptr %env)
  ret void
}
define i32 @main() {
entry:
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.small.0, ptr null)
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.medium.0, ptr null)
  ret i32 0
}
declare void @tsuzuri_tz_go(ptr, ptr)
";
        let out = with_sized_spawns(ir.to_owned());
        let extract_bytes = |marker: &str| -> u64 {
            let line = out
                .lines()
                .find(|l| l.contains("@tsuzuri_tz_spawn_sized") && l.contains(marker))
                .unwrap_or_else(|| panic!("missing sized spawn for {marker} in:\n{out}"));
            let size_part = line.rsplit_once("i64 ").unwrap().1;
            size_part.trim_end_matches(')').parse().unwrap()
        };
        let small = extract_bytes("@tz.tzroutine.start.$once.small.0");
        let medium = extract_bytes("@tz.tzroutine.start.$once.medium.0");
        assert!(
            small <= 48 * 1024,
            "expected Class 0 (<= 48 KiB), got {small}"
        );
        assert!(
            medium > 48 * 1024 && medium <= 128 * 1024,
            "expected Class 1 (48..=128 KiB), got {medium}"
        );
    }

    #[test]
    fn classifies_unix_vectored_and_ctx_net_helpers() {
        for sym in [
            "@tsuzuri_net_open_ctx",
            "@tsuzuri_net_accept_ctx",
            "@tsuzuri_net_accept_unix",
            "@tsuzuri_net_accept_unix_ctx",
            "@tsuzuri_net_read_into_ctx",
            "@tsuzuri_net_write_ctx",
            "@tsuzuri_net_write_vectored",
            "@tsuzuri_net_write_vectored_ctx",
            "@tsuzuri_tz_ctx_precheck",
        ] {
            assert_eq!(
                bounded_runtime_helper_bytes(sym, false),
                Some(2048),
                "{sym}"
            );
        }
        for sym in ["@tsuzuri_net_open_unix", "@tsuzuri_net_open_unix_ctx"] {
            assert_eq!(
                bounded_runtime_helper_bytes(sym, false),
                Some(4096),
                "{sym}"
            );
        }
        assert_eq!(
            bounded_runtime_helper_bytes("@tsuzuri_net_send_file", false),
            Some(20 * 1024)
        );
        for sym in ["@tsuzuri_os_file_acquire", "@tsuzuri_os_file_release"] {
            assert_eq!(
                bounded_runtime_helper_bytes(sym, false),
                Some(4096),
                "{sym}"
            );
        }
        assert_eq!(
            bounded_runtime_helper_bytes("@tsuzuri_net_read_ctx", false),
            Some(70 * 1024)
        );
        for sym in ["@tsuzuri_net_resolve", "@tsuzuri_net_resolve_ctx"] {
            assert_eq!(bounded_runtime_helper_bytes(sym, false), None, "{sym}");
        }

        let ir = "\
declare i64 @tsuzuri_net_open_unix_ctx(ptr, i32, ptr, i64, i64, ptr)
declare i64 @tsuzuri_net_write_vectored_ctx(i64, ptr, i64, i64, ptr)
declare i64 @tsuzuri_net_read_into_ctx(i64, ptr, i64, i64, ptr)
declare i64 @tsuzuri_net_read_ctx(ptr, i32, i64, i64, i64, ptr)
declare i64 @tsuzuri_net_resolve_ctx(ptr, ptr, i64, i64, ptr)
define internal i8 @tz.apply.$once.ctx_small.0(ptr %env) nounwind {
entry:
  %h = call i64 @tsuzuri_net_open_unix_ctx(ptr %env, i32 0, ptr %env, i64 8, i64 -1, ptr null)
  %r = call i64 @tsuzuri_net_read_into_ctx(i64 %h, ptr %env, i64 64, i64 -1, ptr null)
  %w = call i64 @tsuzuri_net_write_vectored_ctx(i64 %h, ptr %env, i64 2, i64 -1, ptr null)
  ret i8 0
}
define internal void @tz.tzroutine.start.$once.ctx_small.0(ptr %env) {
entry:
  %u = call i8 @tz.apply.$once.ctx_small.0(ptr %env)
  ret void
}
define internal i8 @tz.apply.$once.ctx_med.0(ptr %env) nounwind {
entry:
  %r = call i64 @tsuzuri_net_read_ctx(ptr %env, i32 0, i64 1, i64 4096, i64 -1, ptr null)
  ret i8 0
}
define internal void @tz.tzroutine.start.$once.ctx_med.0(ptr %env) {
entry:
  %u = call i8 @tz.apply.$once.ctx_med.0(ptr %env)
  ret void
}
define internal i8 @tz.apply.$once.ctx_res.0(ptr %env) nounwind {
entry:
  %r = call i64 @tsuzuri_net_resolve_ctx(ptr %env, ptr %env, i64 9, i64 80, ptr null)
  ret i8 0
}
define internal void @tz.tzroutine.start.$once.ctx_res.0(ptr %env) {
entry:
  %u = call i8 @tz.apply.$once.ctx_res.0(ptr %env)
  ret void
}
define i32 @main() {
entry:
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.ctx_small.0, ptr null)
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.ctx_med.0, ptr null)
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.ctx_res.0, ptr null)
  ret i32 0
}
declare void @tsuzuri_tz_go(ptr, ptr)
";
        let out = with_sized_spawns(ir.to_owned());
        let extract_bytes = |marker: &str| -> u64 {
            let line = out
                .lines()
                .find(|l| l.contains("@tsuzuri_tz_spawn_sized") && l.contains(marker))
                .unwrap_or_else(|| panic!("missing sized spawn for {marker} in:\n{out}"));
            line.rsplit_once("i64 ")
                .unwrap()
                .1
                .trim_end_matches(')')
                .parse()
                .unwrap()
        };
        let small = extract_bytes("@tz.tzroutine.start.$once.ctx_small.0");
        let med = extract_bytes("@tz.tzroutine.start.$once.ctx_med.0");
        assert!(
            small <= 48 * 1024,
            "expected Class 0 (<= 48 KiB), got {small}"
        );
        assert!(
            med > 48 * 1024 && med <= 128 * 1024,
            "expected Class 1 (48..=128 KiB), got {med}"
        );
        assert!(
            out.contains(
                "call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.ctx_res.0, ptr null)"
            ),
            "{out}"
        );
    }

    #[test]
    fn recursive_seq_drop_is_not_bounded() {
        let ir = "\
%tz.closure = type { ptr, ptr }
%tz.closure.desc = type { ptr, ptr, ptr }
@tz.desc.seq_state.rec = internal unnamed_addr constant %tz.closure.desc { ptr @tz.seq.apply.rec, ptr @tz.seq.clone.rec, ptr @tz.seq.drop.rec }
define internal void @tz.closure.drop(%tz.closure %c) {
entry:
  %desc = extractvalue %tz.closure %c, 0
  %env = extractvalue %tz.closure %c, 1
  %slot = getelementptr inbounds %tz.closure.desc, ptr %desc, i32 0, i32 2
  %fn = load ptr, ptr %slot
  call void %fn(ptr %env)
  ret void
}
define internal void @tz.seq.apply.rec(i8 %arg0, ptr %env, i1 %borrow) {
entry:
  ret void
}
define internal ptr @tz.seq.clone.rec(ptr %env) {
entry:
  ret ptr %env
}
define internal void @tz.seq.drop.rec(ptr %env) {
entry:
  %inner = load %tz.closure, ptr %env
  call void @tz.closure.drop(%tz.closure %inner)
  ret void
}
define internal void @tz.tzroutine.start.$once.drop_seq.0(ptr %env) {
entry:
  %s = load %tz.closure, ptr %env
  call void @tz.closure.drop(%tz.closure %s)
  ret void
}
define i32 @main() {
entry:
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.drop_seq.0, ptr null)
  ret i32 0
}
declare void @tsuzuri_tz_go(ptr, ptr)
";
        let out = with_sized_spawns(ir.to_owned());
        assert!(
            out.contains(
                "call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.drop_seq.0, ptr null)"
            ),
            "recursive @tz.seq.drop.* must keep default stack:\n{out}"
        );
        assert!(
            !out.contains("@tsuzuri_tz_spawn_sized"),
            "recursive @tz.seq.drop.* must not be sized:\n{out}"
        );
    }

    #[test]
    fn aggregate_phi_and_large_aggregates_are_sized_conservatively() {
        let ir = "\
define internal i8 @leaf_phi(ptr %p0, ptr %p1, ptr %p2, ptr %p3, ptr %p4, ptr %p5, ptr %p6, ptr %p7, i64 %k) {
entry:
  switch i64 %k, label %b7 [ i64 0, label %b0 i64 1, label %b1 i64 2, label %b2 i64 3, label %b3 i64 4, label %b4 i64 5, label %b5 i64 6, label %b6 ]
b0:
  %v0 = load [640 x i8], ptr %p0
  br label %join
b1:
  %v1 = load [640 x i8], ptr %p1
  br label %join
b2:
  %v2 = load [640 x i8], ptr %p2
  br label %join
b3:
  %v3 = load [640 x i8], ptr %p3
  br label %join
b4:
  %v4 = load [640 x i8], ptr %p4
  br label %join
b5:
  %v5 = load [640 x i8], ptr %p5
  br label %join
b6:
  %v6 = load [640 x i8], ptr %p6
  br label %join
b7:
  %v7 = load [640 x i8], ptr %p7
  br label %join
join:
  %m = phi [640 x i8] [ %v0, %b0 ], [ %v1, %b1 ], [ %v2, %b2 ], [ %v3, %b3 ], [ %v4, %b4 ], [ %v5, %b5 ], [ %v6, %b6 ], [ %v7, %b7 ]
  %r = extractvalue [640 x i8] %m, 0
  ret i8 %r
}
define internal void @tz.tzroutine.start.$once.agg_phi.0(ptr %env) {
entry:
  %x = call i8 @leaf_phi(ptr %env, ptr %env, ptr %env, ptr %env, ptr %env, ptr %env, ptr %env, ptr %env, i64 2)
  ret void
}
define internal i8 @huge_load(ptr %p) {
entry:
  %v = load [8192 x i8], ptr %p
  %r = extractvalue [8192 x i8] %v, 0
  ret i8 %r
}
define internal void @tz.tzroutine.start.$once.agg_huge.0(ptr %env) {
entry:
  %x = call i8 @huge_load(ptr %env)
  ret void
}
define i32 @main() {
entry:
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.agg_phi.0, ptr null)
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.agg_huge.0, ptr null)
  ret i32 0
}
declare void @tsuzuri_tz_go(ptr, ptr)
";
        let out = with_sized_spawns(ir.to_owned());
        let line = out
            .lines()
            .find(|l| {
                l.contains("@tsuzuri_tz_spawn_sized")
                    && l.contains("@tz.tzroutine.start.$once.agg_phi.0")
            })
            .unwrap_or_else(|| panic!("expected sized spawn for agg_phi:\n{out}"));
        let bytes: u64 = line
            .rsplit_once("i64 ")
            .unwrap()
            .1
            .trim_end_matches(')')
            .parse()
            .unwrap();
        assert!(
            bytes >= 43_520 + SAFETY_MARGIN_BYTES,
            "expected >= {}, got {bytes}\n{line}",
            43_520 + SAFETY_MARGIN_BYTES
        );
        assert!(
            out.contains(
                "call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.agg_huge.0, ptr null)"
            ),
            "aggregate > 4096 bytes must keep @tsuzuri_tz_go:\n{out}"
        );
    }

    #[test]
    fn accounts_for_llvm_inlining_and_avoids_double_counting_alwaysinline() {
        // 1. Nested calls to an inlineable 60,000-byte leaf exceed 128 KiB and fall back to go.
        let make_ir = |leaf_attr: &str| {
            format!(
                "\
define internal i64 @tz.fn.Main.leaf(i64 %x) nounwind {leaf_attr} {{
entry:
  %buf = alloca [7500 x i64], align 16
  ret i64 %x
}}
define internal i64 @tz.fn.Main.a(i64 %x) nounwind {{
entry:
  %r = call i64 @tz.fn.Main.leaf(i64 %x)
  ret i64 %r
}}
define internal i64 @tz.fn.Main.b(i64 %x) nounwind {{
entry:
  %k = call i64 @tz.fn.Main.leaf(i64 %x)
  %r = call i64 @tz.fn.Main.a(i64 %k)
  ret i64 %r
}}
define internal void @tz.tzroutine.start.$once.nested.0(ptr %env) {{
entry:
  %r = call i64 @tz.fn.Main.b(i64 1)
  ret void
}}
define i32 @main() {{
entry:
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.nested.0, ptr null)
  ret i32 0
}}
declare void @tsuzuri_tz_go(ptr, ptr)
"
            )
        };
        let inline_out = with_sized_spawns(make_ir(""));
        assert!(
            inline_out.contains(
                "call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.nested.0, ptr null)"
            ),
            "inlineable nested leaf must fall back to @tsuzuri_tz_go:\n{inline_out}"
        );
        let noinline_out = with_sized_spawns(make_ir("noinline"));
        assert!(
            noinline_out.contains(
                "call void @tsuzuri_tz_spawn_sized(ptr @tz.tzroutine.start.$once.nested.0, ptr null, i64 "
            ),
            "noinline leaf must stay sized:\n{noinline_out}"
        );

        // 2. Two calls to the same inlineable leaf count one sibling inline copy alongside the
        //    deepest call; three calls to an alwaysinline helper count its frame 3 times (not 4).
        let ir = "\
define internal i64 @tz.fn.Main.pair_leaf(i64 %x) nounwind {
entry:
  %buf = alloca [7500 x i64], align 16
  ret i64 %x
}
define internal void @tz.tzroutine.start.$once.twice.0(ptr %env) {
entry:
  %a = call i64 @tz.fn.Main.pair_leaf(i64 1)
  %b = call i64 @tz.fn.Main.pair_leaf(i64 %a)
  ret void
}
define internal i64 @tz.fn.Main.helper(i64 %x) nounwind alwaysinline {
entry:
  %buf = alloca [10000 x i8], align 16
  ret i64 %x
}
define internal void @tz.tzroutine.start.$once.triple.0(ptr %env) {
entry:
  %a = call i64 @tz.fn.Main.helper(i64 1)
  %b = call i64 @tz.fn.Main.helper(i64 %a)
  %c = call i64 @tz.fn.Main.helper(i64 %b)
  ret void
}
define i32 @main() {
entry:
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.twice.0, ptr null)
  call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.triple.0, ptr null)
  ret i32 0
}
declare void @tsuzuri_tz_go(ptr, ptr)
";
        let out = with_sized_spawns(ir.to_owned());
        assert!(
            out.contains(
                "call void @tsuzuri_tz_go(ptr @tz.tzroutine.start.$once.twice.0, ptr null)"
            ),
            "calling 60 KiB inlineable leaf twice must exceed 128 KiB:\n{out}"
        );
        let triple_line = out
            .lines()
            .find(|l| {
                l.contains("@tsuzuri_tz_spawn_sized")
                    && l.contains("@tz.tzroutine.start.$once.triple.0")
            })
            .unwrap_or_else(|| panic!("expected sized spawn for triple:\n{out}"));
        let triple_bytes: u64 = triple_line
            .rsplit_once("i64 ")
            .unwrap()
            .1
            .trim_end_matches(')')
            .parse()
            .unwrap();
        let bound = triple_bytes - SAFETY_MARGIN_BYTES;
        assert!(
            (30_000..40_000).contains(&bound),
            "3 calls to 10 KiB alwaysinline helper must count 3x (not 4x), got bound={bound}"
        );
    }
}
