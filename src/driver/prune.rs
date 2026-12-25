//! Fast $O(|IR|)$ reachability pruning of unreachable internal/private definitions in textual
//! LLVM IR before Clang runs on optimized standalone executables and WebAssembly modules (PB43).
//!
//! Embedded `.ll` runtime fragments (`string.ll`, `utf8string.ll`, `integer.ll`, `heap-small.ll`,
//! `heap-wasm.ll`, etc.) contribute ~240 KiB and ~140 `define internal` functions even to a 12-line
//! `hello` program. Walking `@symbol` edges outside comments (`;`) and string literals (`"..."`)
//! from all externally visible / metadata / constructor roots removes unreachable internal
//! functions, unreferenced internal globals, and orphaned `declare` lines in a couple of
//! milliseconds without changing observable program semantics or exported symbols.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

enum ItemKind<'a> {
    KeepRaw,
    Comdat { name: &'a str },
    RootChunk,
    PrunableDef { name: String },
    Declare { name: String },
}

struct Item<'a> {
    span: Range<usize>,
    kind: ItemKind<'a>,
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$' | b'-')
}

/// Skips a `"..."` string literal starting at `quote_idx` (where `bytes[quote_idx] == b'"'`),
/// returning the byte index immediately after the closing `"`.
fn skip_string(bytes: &[u8], quote_idx: usize) -> usize {
    let mut i = quote_idx + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'"') {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

/// Skips a `;` comment to the end of the line (returning the index of `\n` or `bytes.len()`).
fn skip_comment(bytes: &[u8], semi_idx: usize) -> usize {
    let mut i = semi_idx + 1;
    while i < bytes.len() && bytes[i] != b'\n' {
        i += 1;
    }
    i
}

/// Parses `@name` or `@"name"` at `at_idx` (where `ir.as_bytes()[at_idx] == b'@'`), returning
/// `(unquoted_name, next_byte_idx)`.
pub(crate) fn parse_at_symbol(ir: &str, at_idx: usize) -> Option<(&str, usize)> {
    let bytes = ir.as_bytes();
    if bytes.get(at_idx) != Some(&b'@') {
        return None;
    }
    if bytes.get(at_idx + 1) == Some(&b'"') {
        let start = at_idx + 2;
        let rel_end = ir[start..].find('"')?;
        let end = start + rel_end;
        Some((&ir[start..end], end + 1))
    } else {
        let start = at_idx + 1;
        let mut end = start;
        while end < bytes.len() && is_ident_byte(bytes[end]) {
            end += 1;
        }
        (end > start).then_some((&ir[start..end], end))
    }
}

/// Collects every `@symbol` referenced in `slice` outside `;` comments and `"..."` string literals.
pub(crate) fn for_each_symbol_ref<'a>(slice: &'a str, mut visit: impl FnMut(&'a str)) {
    let bytes = slice.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b';' => i = skip_comment(bytes, i),
            b'"' => i = skip_string(bytes, i),
            b'@' => {
                if let Some((name, next)) = parse_at_symbol(slice, i) {
                    if !name.is_empty() {
                        visit(name);
                    }
                    i = next;
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
}

fn consume_line_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b';' {
        i = skip_comment(bytes, i);
    }
    if i < bytes.len() && bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
        return i + 2;
    }
    if i < bytes.len() && bytes[i] == b'\n' {
        return i + 1;
    }
    i
}

/// Scans a `define ... @name(...) ... { ... }` block starting at `start`, returning
/// `(end_offset, symbol_name, is_prunable)`.
pub(crate) fn scan_define(
    ir: &str,
    start: usize,
    prune_small_stats: bool,
) -> Option<(usize, String, bool)> {
    let bytes = ir.as_bytes();
    let after_kw = start + "define ".len();
    let mut i = after_kw;
    let mut brace_depth = 0usize;
    let mut header_at = None;
    while i < bytes.len() {
        match bytes[i] {
            b';' => i = skip_comment(bytes, i),
            b'"' => i = skip_string(bytes, i),
            b'{' => {
                brace_depth += 1;
                i += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                i += 1;
            }
            b'@' if brace_depth == 0 => {
                header_at = Some(i);
                break;
            }
            b'\n' if brace_depth == 0 => return None,
            _ => i += 1,
        }
    }
    let at_pos = header_at?;
    let prefix = ir[after_kw..at_pos].trim_start();
    let first_word = prefix.split_whitespace().next().unwrap_or("");
    let is_local_linkage = matches!(first_word, "internal" | "private");

    let (sym_name, mut cursor) = parse_at_symbol(ir, at_pos)?;
    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    if bytes.get(cursor) != Some(&b'(') {
        return None;
    }
    // Skip parameter list `(...)` outside string literals.
    let mut paren_depth = 0usize;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'"' => cursor = skip_string(bytes, cursor),
            b';' => cursor = skip_comment(bytes, cursor),
            b'(' => {
                paren_depth += 1;
                cursor += 1;
            }
            b')' => {
                paren_depth -= 1;
                cursor += 1;
                if paren_depth == 0 {
                    break;
                }
            }
            _ => cursor += 1,
        }
    }
    if paren_depth != 0 {
        return None;
    }
    // Find opening `{` of function body, then match until closing `}`.
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'"' => cursor = skip_string(bytes, cursor),
            b';' => cursor = skip_comment(bytes, cursor),
            b'{' => break,
            _ => cursor += 1,
        }
    }
    if bytes.get(cursor) != Some(&b'{') {
        return None;
    }
    let mut body_depth = 0usize;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'"' => cursor = skip_string(bytes, cursor),
            b';' => cursor = skip_comment(bytes, cursor),
            b'{' => {
                body_depth += 1;
                cursor += 1;
            }
            b'}' => {
                body_depth -= 1;
                cursor += 1;
                if body_depth == 0 {
                    break;
                }
            }
            _ => cursor += 1,
        }
    }
    if body_depth != 0 {
        return None;
    }
    let end = consume_line_end(bytes, cursor);
    let prunable = !sym_name.starts_with("llvm.")
        && (is_local_linkage
            || (prune_small_stats
                && matches!(
                    sym_name,
                    "tsuzuri_small_stats" | "tz.weak.tsuzuri_small_stats"
                )));
    Some((end, sym_name.to_owned(), prunable))
}

/// Scans a single top-level item (outside `define`) to the end of its line (continuing if
/// brackets `[` `{` `(` are still open outside strings/comments).
pub(crate) fn scan_top_statement_end(ir: &str, start: usize) -> usize {
    let bytes = ir.as_bytes();
    let mut i = start;
    let mut depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => i = skip_string(bytes, i),
            b';' => i = skip_comment(bytes, i),
            b'(' | b'[' | b'{' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'\n' if depth == 0 => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn has_unquoted_non_data_const_section_attr(stmt: &str) -> bool {
    let bytes = stmt.as_bytes();
    let needle = b", section ";
    let data_const = b", section \"__DATA_CONST,__const\"";
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b';' => i = skip_comment(bytes, i),
            b'"' => i = skip_string(bytes, i),
            b',' if bytes[i..].starts_with(needle) => {
                if bytes[i..].starts_with(data_const) {
                    i += data_const.len();
                } else {
                    return true;
                }
            }
            _ => i += 1,
        }
    }
    false
}

fn classify_global<'a>(stmt: &'a str, prune_small_stats: bool) -> ItemKind<'a> {
    let Some((name, after_sym)) = parse_at_symbol(stmt, 0) else {
        return ItemKind::RootChunk;
    };
    let rest = &stmt[after_sym..];
    let Some(eq_rel) = rest.find('=') else {
        return ItemKind::RootChunk;
    };
    let rhs = rest[eq_rel + 1..].trim_start();
    if name.starts_with("llvm.") {
        return ItemKind::RootChunk;
    }
    let mut is_local = false;
    let mut is_external_decl = false;
    for token in rhs.split_whitespace() {
        match token {
            "internal" | "private" => is_local = true,
            "external" | "extern_weak" => is_external_decl = true,
            "global" | "constant" | "alias" | "ifunc" => break,
            _ => {}
        }
    }
    if is_external_decl {
        return ItemKind::KeepRaw;
    }
    if has_unquoted_non_data_const_section_attr(rhs) {
        return ItemKind::RootChunk;
    }
    if is_local
        || (prune_small_stats
            && matches!(name, "tsuzuri_small_stats" | "tz.weak.tsuzuri_small_stats"))
    {
        ItemKind::PrunableDef {
            name: name.to_owned(),
        }
    } else {
        ItemKind::RootChunk
    }
}

fn classify_declare(stmt: &str) -> Option<String> {
    let bytes = stmt.as_bytes();
    let mut i = "declare ".len();
    let mut brace_depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b';' => i = skip_comment(bytes, i),
            b'"' => i = skip_string(bytes, i),
            b'{' => {
                brace_depth += 1;
                i += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                i += 1;
            }
            b'@' if brace_depth == 0 => {
                let (name, _) = parse_at_symbol(stmt, i)?;
                return Some(name.to_owned());
            }
            _ => i += 1,
        }
    }
    None
}

fn parse_comdat_name(stmt: &str) -> Option<&str> {
    let bytes = stmt.as_bytes();
    if bytes.first() != Some(&b'$') {
        return None;
    }
    if bytes.get(1) == Some(&b'"') {
        let end = stmt[2..].find('"')? + 2;
        let tail = stmt[end + 1..].trim_start();
        tail.starts_with("= comdat").then_some(&stmt[2..end])
    } else {
        let mut end = 1;
        while end < bytes.len() && is_ident_byte(bytes[end]) {
            end += 1;
        }
        let tail = stmt[end..].trim_start();
        (end > 1 && tail.starts_with("= comdat")).then_some(&stmt[1..end])
    }
}

/// Removes unreachable `internal`/`private` functions and globals (plus `@tsuzuri_small_stats` when
/// `prune_small_stats` is true on a standalone executable without host link inputs) and any
/// `declare` lines left unreferenced after pruning. Returns `Some(pruned_ir)` when at least one
/// item was removed, or `None` when everything was already reachable.
pub(crate) fn prune_unreachable_internal_defs(ir: &str, prune_small_stats: bool) -> Option<String> {
    let bytes = ir.as_bytes();
    let mut items: Vec<Item<'_>> = Vec::new();
    let mut defs_by_name: HashMap<String, Vec<usize>> = HashMap::new();
    let mut pos = 0usize;

    while pos < bytes.len() {
        // Preserve leading blank space on a line if any, while matching the first token.
        let mut trimmed_pos = pos;
        while trimmed_pos < bytes.len() && matches!(bytes[trimmed_pos], b' ' | b'\t') {
            trimmed_pos += 1;
        }
        if trimmed_pos >= bytes.len() {
            items.push(Item {
                span: pos..bytes.len(),
                kind: ItemKind::KeepRaw,
            });
            break;
        }
        let b = bytes[trimmed_pos];
        if b == b'\n' || b == b'\r' || b == b';' {
            let mut end = if b == b';' {
                skip_comment(bytes, trimmed_pos)
            } else {
                trimmed_pos
            };
            if end < bytes.len() && bytes[end] == b'\r' && bytes.get(end + 1) == Some(&b'\n') {
                end += 2;
            } else if (end < bytes.len() && bytes[end] == b'\n') || end == pos {
                end += 1;
            }
            items.push(Item {
                span: pos..end,
                kind: ItemKind::KeepRaw,
            });
            pos = end;
            continue;
        }
        let rest = &ir[trimmed_pos..];
        if rest.starts_with("define ") {
            let (end, name, prunable) = scan_define(ir, trimmed_pos, prune_small_stats)?;
            let idx = items.len();
            if prunable {
                defs_by_name.entry(name.clone()).or_default().push(idx);
                items.push(Item {
                    span: pos..end,
                    kind: ItemKind::PrunableDef { name },
                });
            } else {
                items.push(Item {
                    span: pos..end,
                    kind: ItemKind::RootChunk,
                });
            }
            pos = end;
            continue;
        }
        let end = scan_top_statement_end(ir, trimmed_pos);
        let stmt = &ir[trimmed_pos..end];
        let kind = if b == b'@' {
            let kind = classify_global(stmt, prune_small_stats);
            if let ItemKind::PrunableDef { ref name } = kind {
                defs_by_name
                    .entry(name.clone())
                    .or_default()
                    .push(items.len());
            }
            kind
        } else if stmt.starts_with("declare ") {
            match classify_declare(stmt) {
                Some(name) => ItemKind::Declare { name },
                None => ItemKind::RootChunk,
            }
        } else if b == b'$' {
            match parse_comdat_name(stmt) {
                Some(name) => ItemKind::Comdat { name },
                None => ItemKind::KeepRaw,
            }
        } else if b == b'%'
            || stmt.starts_with("source_filename")
            || stmt.starts_with("target ")
            || stmt.starts_with("attributes ")
        {
            ItemKind::KeepRaw
        } else {
            ItemKind::RootChunk
        };
        items.push(Item {
            span: pos..end,
            kind,
        });
        pos = end;
    }

    if defs_by_name.is_empty() {
        return None;
    }

    let mut kept = vec![true; items.len()];
    for (idx, item) in items.iter().enumerate() {
        if matches!(item.kind, ItemKind::PrunableDef { .. }) {
            kept[idx] = false;
        }
    }

    let mut seen_syms: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    for item in &items {
        if matches!(item.kind, ItemKind::RootChunk) {
            for_each_symbol_ref(&ir[item.span.clone()], |sym| {
                if !seen_syms.contains(sym) {
                    let owned = sym.to_owned();
                    seen_syms.insert(owned.clone());
                    queue.push_back(owned);
                }
            });
        }
    }

    while let Some(sym) = queue.pop_front() {
        let Some(def_indices) = defs_by_name.get(&sym) else {
            continue;
        };
        for &def_idx in def_indices {
            if kept[def_idx] {
                continue;
            }
            kept[def_idx] = true;
            for_each_symbol_ref(&ir[items[def_idx].span.clone()], |callee| {
                if !seen_syms.contains(callee) {
                    let owned = callee.to_owned();
                    seen_syms.insert(owned.clone());
                    queue.push_back(owned);
                }
            });
        }
    }

    let mut removed_any = false;
    for (idx, item) in items.iter().enumerate() {
        match &item.kind {
            ItemKind::PrunableDef { .. } if !kept[idx] => {
                removed_any = true;
            }
            ItemKind::Declare { name } if !seen_syms.contains(name.as_str()) => {
                kept[idx] = false;
                removed_any = true;
            }
            ItemKind::Comdat { name }
                if prune_small_stats
                    && *name == "tz.weak.tsuzuri_small_stats"
                    && !seen_syms.contains("tz.weak.tsuzuri_small_stats") =>
            {
                kept[idx] = false;
                removed_any = true;
            }
            _ => {}
        }
    }

    if !removed_any {
        return None;
    }

    let mut out = String::with_capacity(ir.len());
    for (idx, item) in items.iter().enumerate() {
        if kept[idx] {
            out.push_str(&ir[item.span.clone()]);
        }
    }
    Some(out)
}

/// Strips `llvm.loop.unroll.enable` metadata nodes when automatic ThinLTO splits a module whose
/// IR was emitted before ThinLTO selection (preventing unsuppressible linker-time unroll remarks,
/// F16).
pub(crate) fn strip_unroll_enable_hints_in_place(ir: &mut String) {
    if !ir.contains("llvm.loop.unroll.enable") {
        return;
    }
    let mut unroll_ids: HashSet<&str> = HashSet::new();
    for line in ir.lines() {
        if let Some((lhs, rhs)) = line.split_once(" = ")
            && lhs.starts_with('!')
            && rhs.trim() == "!{!\"llvm.loop.unroll.enable\"}"
        {
            unroll_ids.insert(lhs.trim());
        }
    }
    if unroll_ids.is_empty() {
        return;
    }
    let mut out = String::with_capacity(ir.len());
    for line in ir.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if let Some((lhs, _)) = trimmed.split_once(" = ")
            && unroll_ids.contains(lhs.trim())
        {
            continue;
        }
        if trimmed.starts_with('!') && trimmed.contains(" = distinct !{") {
            let newline = &line[trimmed.len()..];
            let mut rewritten = trimmed.to_owned();
            for &id in &unroll_ids {
                let needle = format!(", {id}}}");
                if rewritten.ends_with(&needle) {
                    let keep_len = rewritten.len() - needle.len();
                    rewritten.truncate(keep_len);
                    rewritten.push('}');
                }
            }
            out.push_str(&rewritten);
            out.push_str(newline);
        } else {
            out.push_str(line);
        }
    }
    *ir = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prunes_dead_runtime_functions_globals_and_declares_while_keeping_transitively_reached() {
        let ir = r#"; runtime header
%tz.string = type { ptr, i64 }

@tz.literal.live = private unnamed_addr constant [4 x i8] c"ok!\00", align 1
@tz.literal.dead = private unnamed_addr constant [25 x i8] c"fake @tz.string.dead ref\00", align 1
@vtable.live = internal constant [1 x ptr] [ptr @"tz.fn.Mod.quoted$1"], align 8
@vtable.dead = internal constant [1 x ptr] [ptr @dead_a], align 8
@llvm.global_ctors = appending global [1 x { i32, ptr, ptr }] [{ i32, ptr, ptr } { i32 65535, ptr @ctor_init, ptr null }]

declare i32 @puts(ptr)
declare i16 @llvm.bswap.i16(i16)

define internal void @ctor_init() {
entry:
  ret void
}

define internal i64 @"tz.fn.Mod.quoted$1"(ptr %p) {
entry:
  %r = call i32 @puts(ptr %p)
  %ext = sext i32 %r to i64
  ret i64 %ext
}

define internal { i64, i64 } @pair_helper(i64 %x) {
entry:
  %0 = insertvalue { i64, i64 } poison, i64 %x, 0
  %1 = insertvalue { i64, i64 } %0, i64 1, 1
  ret { i64, i64 } %1
}

define internal void @dead_a() {
entry:
  ; comment mentioning @tz.string.dead and @"tz.fn.Mod.quoted$1"
  call void @dead_b()
  ret void
}

define internal void @dead_b() {
entry:
  %s = call i16 @llvm.bswap.i16(i16 1)
  call void @dead_a()
  ret void
}

define internal void @tz.string.dead(ptr %s) {
entry:
  %p = ptrtoint ptr @tz.literal.dead to i64
  ret void
}

define weak hidden void @tsuzuri_small_stats(ptr %out) {
entry:
  ret void
}

define i32 @main() {
entry:
  ; comment mentioning @dead_a and c"@tz.string.dead"
  %fake_str = alloca [16 x i8], align 1
  %fp_ptr = getelementptr [1 x ptr], ptr @vtable.live, i64 0, i64 0
  %fp = load ptr, ptr %fp_ptr, align 8
  %v = call i64 %fp(ptr @tz.literal.live)
  %pr = call { i64, i64 } @pair_helper(i64 %v)
  ret i32 0
}
"#;
        let pruned = prune_unreachable_internal_defs(ir, true).expect("should prune dead defs");
        for kept in [
            "@tz.literal.live =",
            "@vtable.live =",
            "@llvm.global_ctors =",
            "declare i32 @puts(ptr)",
            "define internal void @ctor_init()",
            "define internal i64 @\"tz.fn.Mod.quoted$1\"(",
            "define internal { i64, i64 } @pair_helper(",
            "define i32 @main()",
        ] {
            assert!(pruned.contains(kept), "missing {kept} in:\n{pruned}");
        }
        for dropped in [
            "@tz.literal.dead =",
            "@vtable.dead =",
            "llvm.bswap.i16",
            "@dead_a(",
            "@dead_b(",
            "@tz.string.dead(",
            "@tsuzuri_small_stats(",
        ] {
            assert!(
                !pruned.contains(dropped),
                "unexpected {dropped} in:\n{pruned}"
            );
        }
        // Idempotent on already-pruned IR.
        assert_eq!(prune_unreachable_internal_defs(&pruned, true), None);
    }

    #[test]
    fn string_literal_mentioning_internal_symbol_does_not_keep_it_alive() {
        let ir = r#"@msg = private unnamed_addr constant [20 x i8] c"call @dead_fn here!\00"
define internal void @dead_fn() {
  ret void
}
define ptr @tz_msg() {
  ret ptr @msg
}
"#;
        let pruned = prune_unreachable_internal_defs(ir, false).unwrap();
        assert!(pruned.contains("@msg ="));
        assert!(pruned.contains("define ptr @tz_msg()"));
        assert!(!pruned.contains("define internal void @dead_fn()"));
    }

    #[test]
    fn strips_unroll_enable_hints_cleanly() {
        let mut ir = "\
define void @f() {
  br label %loop, !llvm.loop !12
}
!12 = distinct !{!12, !13}
!13 = !{!\"llvm.loop.unroll.enable\"}
!14 = !{!\"llvm.loop.unroll.disable\"}
"
        .to_owned();
        strip_unroll_enable_hints_in_place(&mut ir);
        assert_eq!(
            ir,
            "\
define void @f() {
  br label %loop, !llvm.loop !12
}
!12 = distinct !{!12}
!14 = !{!\"llvm.loop.unroll.disable\"}
"
        );
    }

    #[test]
    fn prunes_dead_macho_data_const_descriptors_while_keeping_metadata_sections() {
        let ir = r#"@tz.desc.live = internal constant [1 x ptr] [ptr @live_apply], section "__DATA_CONST,__const", align 8
@tz.desc.dead = internal constant [1 x ptr] [ptr @dead_apply], section "__DATA_CONST,__const", align 8
@objc.classref = internal global ptr @objc_cls, section "__DATA,__objc_classrefs,regular,no_dead_strip", align 8
@objc_cls = external global i8

define internal void @live_apply() {
  ret void
}

define internal void @dead_apply() {
  ret void
}

define i32 @main() {
  %p = load ptr, ptr @tz.desc.live, align 8
  call void %p()
  ret i32 0
}
"#;
        let pruned = prune_unreachable_internal_defs(ir, false).expect("should prune dead desc");
        assert!(pruned.contains("@tz.desc.live ="));
        assert!(pruned.contains("define internal void @live_apply()"));
        assert!(pruned.contains("@objc.classref ="));
        assert!(!pruned.contains("@tz.desc.dead ="));
        assert!(!pruned.contains("define internal void @dead_apply()"));
    }
}
