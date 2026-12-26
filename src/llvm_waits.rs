//! GB38: `--wasm-feature threads` helper analysis for `DataChannel` waits inside `Parallel.*`.
//!
//! For each `tsuzuri_task_parallel` (or `tz.mutex.parallel`) call whose chunk function can reach
//! `tsuzuri_channel_send`, `tsuzuri_channel_recv`, or a nested parallel call, emits a side-effect-
//! free `i32 @tz.waits.<n>(ptr %context, i64 %chunk)` predicate that returns:
//! - `0` when the chunk performs no wait operation;
//! - a `Channel *` (as `i32`) with `@tsuzuri_waits_sends = 1` when the chunk's only wait is a
//!   single `tsuzuri_channel_send` to that channel derived purely from the shared context;
//! - `1` otherwise (conservative fallback).
//!
//! Modules without channels, and call sites whose chunk cannot wait, are left byte-for-byte
//! unchanged.

use std::collections::{BTreeMap, BTreeSet};

const SEND_DECL: &str = "tsuzuri_channel_send";
const RECV_DECL: &str = "tsuzuri_channel_recv";

#[derive(Clone, Debug)]
struct FunctionDef {
    name: String,
    params: Vec<(String, String)>, // (type, %name)
    blocks: Vec<BasicBlock>,
}

#[derive(Clone, Debug)]
struct BasicBlock {
    label: String,
    lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WaitSummary {
    None,
    Send(String), // sender ptr SSA name within the analyzed function
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FuncWait {
    None,
    SendParam(usize),
    MayWait,
}

/// Instruments `--wasm-feature threads` IR after trap lowering so waiting threads only help chunks
/// that cannot stall on them while other threads are still running (GB38).
pub(super) fn with_chunk_waits(ir: String) -> String {
    if !ir.contains("@tsuzuri_channel_send") && !ir.contains("@tsuzuri_channel_recv") {
        return ir;
    }
    if !ir.contains("call void @tsuzuri_task_parallel(")
        && !ir.contains("call void @tz.mutex.parallel(")
        && !ir.contains("call void @tsuzuri_task_parallel_worker(")
        && !ir.contains("call void @tz.mutex.parallel_worker(")
    {
        return ir;
    }

    let funcs = parse_functions(&ir);
    let func_map: BTreeMap<&str, &FunctionDef> =
        funcs.iter().map(|f| (f.name.as_str(), f)).collect();
    let waits_map = compute_func_waits(&funcs);

    let mut replacements: Vec<(String, String, String)> = Vec::new(); // (old_callee, new_callee, chunk_sym)
    let mut needs_parallel_waiting = false;
    let mut needs_worker_waiting = false;
    let mut needs_mutex_waiting = false;
    let mut needs_mutex_worker_waiting = false;
    let mut needs_sends_global = false;
    let mut needs_unknown_fn = false;
    let mut waits_defs: Vec<String> = Vec::new();
    let mut emitted_for_chunk: BTreeMap<String, String> = BTreeMap::new();

    for f in &funcs {
        for bb in &f.blocks {
            for line in &bb.lines {
                let trimmed = line.trim();
                for (old, new, is_worker, is_mutex) in [
                    (
                        "call void @tsuzuri_task_parallel(",
                        "call void @tsuzuri_task_parallel_waiting(",
                        false,
                        false,
                    ),
                    (
                        "call void @tz.mutex.parallel(",
                        "call void @tz.mutex.parallel_waiting(",
                        false,
                        true,
                    ),
                    (
                        "call void @tsuzuri_task_parallel_worker(",
                        "call void @tsuzuri_task_parallel_worker_waiting(",
                        true,
                        false,
                    ),
                    (
                        "call void @tz.mutex.parallel_worker(",
                        "call void @tz.mutex.parallel_worker_waiting(",
                        true,
                        true,
                    ),
                ] {
                    let Some(rest) = trimmed.strip_prefix(old) else {
                        continue;
                    };
                    let Some(chunk_sym) = parse_ptr_symbol(rest) else {
                        continue;
                    };
                    if waits_map
                        .get(chunk_sym)
                        .copied()
                        .unwrap_or(FuncWait::MayWait)
                        == FuncWait::None
                    {
                        continue;
                    }
                    let waits_sym = if is_worker {
                        needs_unknown_fn = true;
                        "@tz.waits.unknown".to_owned()
                    } else if let Some(existing) = emitted_for_chunk.get(chunk_sym) {
                        existing.clone()
                    } else {
                        let name = format!("@tz.waits.{}", emitted_for_chunk.len());
                        let (def, uses_sends) =
                            build_waits_fn(&name, chunk_sym, &func_map, &waits_map);
                        if let Some(def) = def {
                            if uses_sends {
                                needs_sends_global = true;
                            }
                            waits_defs.push(def);
                            emitted_for_chunk.insert(chunk_sym.to_owned(), name.clone());
                            name
                        } else {
                            needs_unknown_fn = true;
                            emitted_for_chunk
                                .insert(chunk_sym.to_owned(), "@tz.waits.unknown".to_owned());
                            "@tz.waits.unknown".to_owned()
                        }
                    };
                    if is_worker {
                        if is_mutex {
                            needs_mutex_worker_waiting = true;
                            needs_worker_waiting = true;
                        } else {
                            needs_worker_waiting = true;
                        }
                    } else if is_mutex {
                        needs_mutex_waiting = true;
                        needs_parallel_waiting = true;
                    } else {
                        needs_parallel_waiting = true;
                    }
                    let call_old = format!("{old}{rest}");
                    let args_end = rest.rfind(')').unwrap_or(rest.len());
                    let call_new = format!("{new}{}, ptr {waits_sym})", &rest[..args_end]);
                    replacements.push((call_old, call_new, chunk_sym.to_owned()));
                }
            }
        }
    }

    if replacements.is_empty() {
        return ir;
    }

    let mut out = ir;
    // Deduplicate replacements so identical call sites are replaced cleanly.
    let mut seen_rep = BTreeSet::new();
    for (old, new, _) in replacements {
        if seen_rep.insert(old.clone()) {
            out = out.replace(&old, &new);
        }
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    if needs_sends_global && !out.contains("@tsuzuri_waits_sends =") {
        out.push_str("@tsuzuri_waits_sends = external addrspace(1) global i64\n");
    }
    if needs_parallel_waiting && !out.contains("declare void @tsuzuri_task_parallel_waiting(") {
        out.push_str("declare void @tsuzuri_task_parallel_waiting(ptr, ptr, i64, ptr)\n");
    }
    if needs_worker_waiting && !out.contains("declare void @tsuzuri_task_parallel_worker_waiting(")
    {
        out.push_str("declare void @tsuzuri_task_parallel_worker_waiting(ptr, ptr, i64, ptr)\n");
    }
    if needs_mutex_waiting && !out.contains("define internal void @tz.mutex.parallel_waiting(") {
        out.push_str(
            "define internal void @tz.mutex.parallel_waiting(ptr %run, ptr %context, i64 %length, ptr %waits) nounwind {\n\
entry:\n\
  %free = call i32 @tsuzuri_mutex_parallel_ok()\n\
  %start = icmp ne i32 %free, 0\n\
  br i1 %start, label %go, label %locked\n\
locked:\n\
  call void @llvm.trap()\n\
  unreachable\n\
go:\n\
  call void @tsuzuri_task_parallel_waiting(ptr %run, ptr %context, i64 %length, ptr %waits)\n\
  ret void\n\
}\n",
        );
    }
    if needs_mutex_worker_waiting
        && !out.contains("define internal void @tz.mutex.parallel_worker_waiting(")
    {
        out.push_str(
            "define internal void @tz.mutex.parallel_worker_waiting(ptr %run, ptr %context, i64 %length, ptr %waits) nounwind {\n\
entry:\n\
  %free = call i32 @tsuzuri_mutex_parallel_ok()\n\
  %start = icmp ne i32 %free, 0\n\
  br i1 %start, label %go, label %locked\n\
locked:\n\
  call void @llvm.trap()\n\
  unreachable\n\
go:\n\
  call void @tsuzuri_task_parallel_worker_waiting(ptr %run, ptr %context, i64 %length, ptr %waits)\n\
  ret void\n\
}\n",
        );
    }
    if needs_unknown_fn && !out.contains("define internal i32 @tz.waits.unknown(") {
        out.push_str(
            "define internal i32 @tz.waits.unknown(ptr %context, i64 %chunk) nounwind {\n\
entry:\n\
  ret i32 1\n\
}\n",
        );
    }
    for def in waits_defs {
        out.push_str(&def);
    }
    out
}

fn parse_functions(ir: &str) -> Vec<FunctionDef> {
    let mut funcs = Vec::new();
    let lines: Vec<&str> = ir.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.starts_with("define ")
            && line.ends_with('{')
            && let Some(name) = extract_defined_name(line)
        {
            let params = extract_params(line);
            i += 1;
            let mut blocks: Vec<BasicBlock> = Vec::new();
            while i < lines.len() && lines[i] != "}" {
                let l = lines[i];
                if let Some(label) = parse_block_label(l) {
                    blocks.push(BasicBlock {
                        label: label.to_owned(),
                        lines: Vec::new(),
                    });
                } else if let Some(cur) = blocks.last_mut() {
                    cur.lines.push(l.to_owned());
                }
                i += 1;
            }
            funcs.push(FunctionDef {
                name: name.to_owned(),
                params,
                blocks,
            });
        }
        i += 1;
    }
    funcs
}

fn extract_defined_name(header: &str) -> Option<&str> {
    let at = header.find('@')?;
    let rest = &header[at + 1..];
    let end = rest.find('(')?;
    Some(&rest[..end])
}

fn extract_params(header: &str) -> Vec<(String, String)> {
    let Some(open) = header.find('(') else {
        return Vec::new();
    };
    let mut depth = 0i32;
    let mut close = None;
    for (offset, ch) in header[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return Vec::new();
    };
    let inner = header[open + 1..close].trim();
    if inner.is_empty() {
        return Vec::new();
    }
    let mut params = Vec::new();
    for part in split_top_level(inner, ',') {
        let part = part.trim();
        let Some(pct) = part.rfind('%') else {
            continue;
        };
        let name = part[pct..].trim().to_owned();
        let ty = part[..pct]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_owned();
        params.push((ty, name));
    }
    params
}

fn parse_block_label(line: &str) -> Option<&str> {
    if line.starts_with(' ') || line.starts_with('\t') || line.starts_with(';') {
        return None;
    }
    let label = line.strip_suffix(':')?;
    if label.is_empty() || label.contains(' ') {
        return None;
    }
    Some(label)
}

fn parse_ptr_symbol(args: &str) -> Option<&str> {
    let rest = args.trim_start().strip_prefix("ptr @")?;
    let end = rest.find(|c: char| c == ',' || c == ')' || c.is_whitespace())?;
    Some(&rest[..end])
}

fn extract_call_target(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    let idx = trimmed.find("call ")?;
    let after = &trimmed[idx..];
    if after.contains(" asm ") {
        return Some(("<asm>", ""));
    }
    let paren = after.find('(')?;
    let prefix = after[..paren].trim_end();
    let last_token = prefix.split_whitespace().last()?;
    if let Some(name) = last_token.strip_prefix('@') {
        Some((name, &after[paren + 1..]))
    } else if last_token.starts_with('%') {
        Some(("<indirect>", ""))
    } else {
        None
    }
}

fn is_direct_send_wrapper(f: &FunctionDef) -> Option<usize> {
    let mut send_calls = 0usize;
    let mut block_ssa: Option<String> = None;
    for bb in &f.blocks {
        for line in &bb.lines {
            let trimmed = line.trim();
            let Some((target, args)) = extract_call_target(trimmed) else {
                continue;
            };
            if target == SEND_DECL {
                send_calls += 1;
                let first = split_top_level(args, ',').into_iter().next()?;
                block_ssa = first
                    .trim()
                    .strip_prefix("ptr ")
                    .map(|s| s.trim().to_owned());
            } else if target == RECV_DECL
                || target == "<asm>"
                || target == "<indirect>"
                || target == "tsuzuri_task_parallel"
                || target == "tsuzuri_task_parallel_worker"
                || target == "tz.mutex.parallel"
                || target == "tz.mutex.parallel_worker"
            {
                return None;
            }
        }
    }
    if send_calls != 1 {
        return None;
    }
    // Confirm the channel block is `inttoptr i64 (load i64, ptr (gep ..., ptr %param, i32 0, i32 0)) to ptr`.
    let block = block_ssa?;
    let mut defs: BTreeMap<&str, &str> = BTreeMap::new();
    for bb in &f.blocks {
        for line in &bb.lines {
            let trimmed = line.trim();
            if let Some((lhs, rhs)) = trimmed.split_once(" = ") {
                defs.insert(lhs.trim(), rhs.trim());
            }
        }
    }
    let inttoptr = defs.get(block.as_str())?.strip_prefix("inttoptr i64 ")?;
    let addr = inttoptr.split_whitespace().next()?;
    let load = defs.get(addr)?.strip_prefix("load i64, ptr ")?;
    let field = load.split(',').next()?.trim();
    let gep = defs.get(field)?;
    if !gep.starts_with("getelementptr ") || !gep.ends_with(", i32 0, i32 0") {
        return None;
    }
    for (idx, (_, pname)) in f.params.iter().enumerate() {
        if gep.contains(&format!("ptr {pname},")) {
            return Some(idx);
        }
    }
    None
}

fn compute_func_waits(funcs: &[FunctionDef]) -> BTreeMap<String, FuncWait> {
    let mut map: BTreeMap<String, FuncWait> = BTreeMap::new();
    let mut proven: BTreeSet<&str> = BTreeSet::new();
    for f in funcs {
        if let Some(idx) = is_direct_send_wrapper(f) {
            map.insert(f.name.clone(), FuncWait::SendParam(idx));
            proven.insert(f.name.as_str());
        } else {
            map.insert(f.name.clone(), FuncWait::None);
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for f in funcs {
            let cur = map.get(&f.name).copied().unwrap_or(FuncWait::None);
            if proven.contains(f.name.as_str()) || cur == FuncWait::MayWait {
                continue;
            }
            let mut waits = false;
            let mut forward_send: Option<Option<usize>> = None; // Some(Some(idx)) if exactly 1 SendParam forward
            for bb in &f.blocks {
                for line in &bb.lines {
                    let Some((target, args)) = extract_call_target(line) else {
                        continue;
                    };
                    if matches!(
                        target,
                        SEND_DECL
                            | RECV_DECL
                            | "tsuzuri_task_parallel"
                            | "tsuzuri_task_parallel_worker"
                            | "tz.mutex.parallel"
                            | "tz.mutex.parallel_worker"
                            | "tsuzuri_task_parallel_waiting"
                            | "tsuzuri_task_parallel_worker_waiting"
                            | "<asm>"
                            | "<indirect>"
                    ) {
                        waits = true;
                        forward_send = Some(None);
                        break;
                    }
                    match map.get(target).copied() {
                        Some(FuncWait::SendParam(param_idx)) => {
                            waits = true;
                            if forward_send.is_none() {
                                let arg_list = split_top_level(args.trim_end_matches(')'), ',');
                                let passed = arg_list
                                    .get(param_idx)
                                    .and_then(|a| a.trim().strip_prefix("ptr "))
                                    .map(|s| s.trim());
                                let my_idx = passed.and_then(|p| {
                                    f.params.iter().position(|(_, pname)| pname == p)
                                });
                                forward_send = Some(my_idx);
                            } else {
                                forward_send = Some(None);
                            }
                        }
                        Some(FuncWait::MayWait) => {
                            waits = true;
                            forward_send = Some(None);
                            break;
                        }
                        _ => {}
                    }
                }
                if matches!(forward_send, Some(None)) {
                    break;
                }
            }
            if waits {
                let next = match forward_send {
                    Some(Some(idx)) if f.blocks.len() == 1 => FuncWait::SendParam(idx),
                    _ => FuncWait::MayWait,
                };
                if next != cur {
                    map.insert(f.name.clone(), next);
                    changed = true;
                }
            }
        }
    }
    map
}

/// Builds `@name(ptr %context, i64 %chunk) -> i32` for a chunk function generated by
/// `parallel_chunk_body`. Returns `(Some(ir), uses_sends_global)` or `(None, false)` to fall back
/// to `@tz.waits.unknown`.
fn build_waits_fn(
    waits_name: &str,
    chunk_sym: &str,
    func_map: &BTreeMap<&str, &FunctionDef>,
    waits_map: &BTreeMap<String, FuncWait>,
) -> (Option<String>, bool) {
    let Some(chunk_fn) = func_map.get(chunk_sym) else {
        return (None, false);
    };
    // Recognize `parallel_chunk_body`: entry computes %count (sub %end, %begin), b0 loops 0..%count,
    // b1 calls `@job(args...)` once with no other waiting calls.
    let Some(entry) = chunk_fn.blocks.first() else {
        return (None, false);
    };
    let mut b1_call: Option<(&str, String)> = None;
    for bb in &chunk_fn.blocks {
        for line in &bb.lines {
            if let Some((target, args)) = extract_call_target(line) {
                if target == "tz.stack.check" || target == "llvm.assume" {
                    continue;
                }
                if b1_call.is_some() {
                    return (None, false);
                }
                b1_call = Some((target, args.to_owned()));
            }
        }
    }
    let Some((job_name, raw_args)) = b1_call else {
        return (None, false);
    };
    let Some(job_fn) = func_map.get(job_name) else {
        return (None, false);
    };
    if job_fn.params.len() < 2 || job_fn.blocks.is_empty() {
        return (None, false);
    }
    // Check `b0` loop header to find `%count`.
    let Some(b0) = chunk_fn.blocks.get(1) else {
        return (None, false);
    };
    let mut count_ssa: Option<String> = None;
    for line in &b0.lines {
        let trimmed = line.trim();
        if let Some((_, rhs)) = trimmed.split_once(" = icmp ult i64 ")
            && let Some((_, bound)) = rhs.split_once(", ")
        {
            count_ssa = Some(bound.trim().to_owned());
        }
    }
    let Some(count_ssa) = count_ssa else {
        return (None, false);
    };
    // In `b1`, compute `%first = mul i64 %begin, %size` (offset 0 when count == 1).
    let Some(b1) = chunk_fn.blocks.get(2) else {
        return (None, false);
    };
    let Some(first_mul_rhs) = find_first_mul(&b1.lines) else {
        return (None, false);
    };
    // Extract the shared context arg (`%arg0` of job) and index arg (`%arg1` of job).
    let call_args = split_top_level(raw_args.trim_end_matches(')'), ',');
    if call_args.len() < 2 {
        return (None, false);
    }
    // `parallel_chunk_body` passes `(shared, first, view)` for `for_each_chunk_with` (3 args).
    if call_args.len() != 3 {
        return (None, false);
    }
    let shared_arg = call_args[0].trim();
    let shared_ssa = shared_arg.split_whitespace().last().unwrap_or("");
    if !shared_arg.starts_with("ptr ") {
        return (None, false);
    }
    let job_shared_param = &job_fn.params[0].1;
    let job_index_param = &job_fn.params[1].1;

    // Emit `@waits_name` prelude from `chunk_fn`'s entry block (pure gep/load/arith only).
    let mut out = String::new();
    out.push_str(&format!(
        "define internal i32 {waits_name}(ptr %context, i64 %chunk) nounwind {{\nentry:\n"
    ));
    for line in &entry.lines {
        let t = line.trim();
        if t.starts_with("br ") || t.contains("@tz.stack.check(") || t.contains("@llvm.assume(") {
            continue;
        }
        out.push_str(&format!("  {t}\n"));
    }
    let first_label = &job_fn.blocks[0].label;
    out.push_str(&format!(
        "  %w.is_zero = icmp eq i64 {count_ssa}, 0\n\
  br i1 %w.is_zero, label %w.ret0, label %w.chk1\n\
w.ret0:\n\
  ret i32 0\n\
w.chk1:\n\
  %w.is_one = icmp eq i64 {count_ssa}, 1\n\
  br i1 %w.is_one, label %w.go, label %w.ret1\n\
w.ret1:\n\
  ret i32 1\n\
w.go:\n\
  %w.idx = {first_mul_rhs}\n\
  br label %wj.{first_label}\n"
    ));

    // Analyze `job_fn` blocks and compute backward wait reachability.
    let label_to_idx: BTreeMap<&str, usize> = job_fn
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.label.as_str(), i))
        .collect();
    let mut block_wait: Vec<WaitSummary> = vec![WaitSummary::None; job_fn.blocks.len()];
    let mut succs: Vec<Vec<usize>> = vec![Vec::new(); job_fn.blocks.len()];
    let mut defs: BTreeMap<String, String> = BTreeMap::new();
    for (i, bb) in job_fn.blocks.iter().enumerate() {
        let mut cur = WaitSummary::None;
        let mut in_switch = false;
        for line in &bb.lines {
            let t = line.trim();
            if in_switch {
                for piece in t.split("label %").skip(1) {
                    if let Some(lbl) = piece.split([',', ']', '[']).next()
                        && let Some(&idx) = label_to_idx.get(lbl.trim())
                    {
                        succs[i].push(idx);
                    }
                }
                if t.contains(']') {
                    in_switch = false;
                }
                continue;
            }
            if let Some((lhs, rhs)) = t.split_once(" = ") {
                defs.insert(lhs.trim().to_owned(), rhs.trim().to_owned());
            }
            if let Some((target, args)) = extract_call_target(t) {
                match waits_map.get(target).copied().unwrap_or(FuncWait::None) {
                    FuncWait::None => {
                        if matches!(
                            target,
                            SEND_DECL
                                | RECV_DECL
                                | "tsuzuri_task_parallel"
                                | "tsuzuri_task_parallel_worker"
                                | "tz.mutex.parallel"
                                | "tz.mutex.parallel_worker"
                                | "<asm>"
                                | "<indirect>"
                        ) {
                            cur = WaitSummary::Unknown;
                        }
                    }
                    FuncWait::SendParam(param_idx) => {
                        if cur == WaitSummary::None {
                            let arg_list = split_top_level(args.trim_end_matches(')'), ',');
                            if let Some(arg) = arg_list.get(param_idx)
                                && let Some(sender) = arg.trim().strip_prefix("ptr ")
                            {
                                cur = WaitSummary::Send(sender.trim().to_owned());
                            } else {
                                cur = WaitSummary::Unknown;
                            }
                        } else {
                            cur = WaitSummary::Unknown;
                        }
                    }
                    FuncWait::MayWait => {
                        cur = WaitSummary::Unknown;
                    }
                }
            }
            if let Some(targets) = terminator_targets(t) {
                for target in targets {
                    if let Some(&idx) = label_to_idx.get(target) {
                        succs[i].push(idx);
                    }
                }
                if t.starts_with("switch ") && !t.contains(']') {
                    in_switch = true;
                }
            }
        }
        block_wait[i] = cur;
    }

    // Compute `reach[i]`: WaitSummary reachable from block `i` (inclusive).
    let mut reach = block_wait.clone();
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..job_fn.blocks.len() {
            if reach[i] == WaitSummary::Unknown {
                continue;
            }
            let mut next = reach[i].clone();
            for &s in &succs[i] {
                next = join_wait(next, reach[s].clone());
            }
            if next != reach[i] {
                reach[i] = next;
                changed = true;
            }
        }
    }

    // Identify pure SSA values derived solely from `%arg0` (`shared`), `%arg1` (`index`), and
    // non-atomic loads / GEPs / arithmetic / casts. Any value depending on calls, atomics, phis,
    // or non-local stores is NOT pure.
    let mut pure: BTreeSet<String> = BTreeSet::new();
    pure.insert(job_shared_param.clone());
    pure.insert(job_index_param.clone());
    // Note: if any block in job writes to shared memory (`store` to non-alloca), loads might not
    // be pure; in practice shared `DataChannel.Sender` and config scalars are immutable while
    // `Atomic.store` goes through a call (ignored here). Mark a value pure if its RHS is a pure
    // instruction whose operands are pure or constants.
    let mut pure_changed = true;
    while pure_changed {
        pure_changed = false;
        for bb in &job_fn.blocks {
            for line in &bb.lines {
                let t = line.trim();
                let Some((lhs, rhs)) = t.split_once(" = ") else {
                    continue;
                };
                let lhs = lhs.trim();
                if pure.contains(lhs) {
                    continue;
                }
                if is_pure_rhs(rhs.trim(), &pure) {
                    pure.insert(lhs.to_owned());
                    pure_changed = true;
                }
            }
        }
    }

    let mut uses_sends = false;
    let mut emitted_labels: BTreeSet<usize> = BTreeSet::new();
    let mut worklist: Vec<usize> = vec![0];
    while let Some(bi) = worklist.pop() {
        if !emitted_labels.insert(bi) {
            continue;
        }
        let bb = &job_fn.blocks[bi];
        out.push_str(&format!("wj.{}:\n", bb.label));
        match &block_wait[bi] {
            WaitSummary::Send(sender) => {
                // Only emit Send if every successor has WaitSummary::None and `sender` is pure.
                let succ_safe = succs[bi].iter().all(|&s| reach[s] == WaitSummary::None);
                if succ_safe && pure.contains(sender) {
                    let mut needed: Vec<String> = Vec::new();
                    let mut seen_val: BTreeSet<String> = BTreeSet::new();
                    if collect_pure_def(sender, &defs, &pure, &mut seen_val, &mut needed) {
                        for def_line in needed {
                            out.push_str(&format!(
                                "  {}\n",
                                prefix_job_locals(
                                    &def_line,
                                    bi,
                                    job_shared_param,
                                    job_index_param,
                                    shared_ssa
                                )
                            ));
                        }
                        let sref = prefix_job_ssa(
                            sender,
                            bi,
                            job_shared_param,
                            job_index_param,
                            shared_ssa,
                        );
                        out.push_str(&format!(
                            "  %ws.{bi}.i64 = load i64, ptr {sref}\n\
  %ws.{bi}.i32 = trunc i64 %ws.{bi}.i64 to i32\n\
  store i64 1, ptr addrspace(1) @tsuzuri_waits_sends\n\
  ret i32 %ws.{bi}.i32\n"
                        ));
                        uses_sends = true;
                        continue;
                    }
                }
                out.push_str("  ret i32 1\n");
            }
            WaitSummary::Unknown => {
                out.push_str("  ret i32 1\n");
            }
            WaitSummary::None => {
                if reach[bi] == WaitSummary::None {
                    out.push_str("  ret i32 0\n");
                    continue;
                }
                let Some(term) = bb.lines.last().map(|s| s.trim()) else {
                    out.push_str("  ret i32 1\n");
                    continue;
                };
                if let Some(target) = term.strip_prefix("br label %") {
                    let target = target.split(',').next().unwrap_or(target).trim();
                    if let Some(&ti) = label_to_idx.get(target) {
                        if reach[ti] == WaitSummary::None {
                            out.push_str("  ret i32 0\n");
                        } else if reach[ti] == WaitSummary::Unknown {
                            out.push_str("  ret i32 1\n");
                        } else {
                            out.push_str(&format!("  br label %wj.{target}\n"));
                            worklist.push(ti);
                        }
                    } else {
                        out.push_str("  ret i32 1\n");
                    }
                } else if let Some(rest) = term.strip_prefix("br i1 ") {
                    let parts = split_top_level(rest, ',');
                    if parts.len() >= 3 {
                        let cond = parts[0].trim();
                        let t_lbl = parts[1].trim().strip_prefix("label %").unwrap_or("").trim();
                        let f_lbl = parts[2].trim().strip_prefix("label %").unwrap_or("").trim();
                        let (Some(&ti), Some(&fi)) =
                            (label_to_idx.get(t_lbl), label_to_idx.get(f_lbl))
                        else {
                            out.push_str("  ret i32 1\n");
                            continue;
                        };
                        if !pure.contains(cond) {
                            out.push_str("  ret i32 1\n");
                            continue;
                        }
                        let mut needed: Vec<String> = Vec::new();
                        let mut seen_val: BTreeSet<String> = BTreeSet::new();
                        if !collect_pure_def(cond, &defs, &pure, &mut seen_val, &mut needed) {
                            out.push_str("  ret i32 1\n");
                            continue;
                        }
                        for def_line in needed {
                            out.push_str(&format!(
                                "  {}\n",
                                prefix_job_locals(
                                    &def_line,
                                    bi,
                                    job_shared_param,
                                    job_index_param,
                                    shared_ssa
                                )
                            ));
                        }
                        let cref =
                            prefix_job_ssa(cond, bi, job_shared_param, job_index_param, shared_ssa);
                        out.push_str(&format!(
                            "  br i1 {cref}, label %wj.{t_lbl}, label %wj.{f_lbl}\n"
                        ));
                        worklist.push(ti);
                        worklist.push(fi);
                    } else {
                        out.push_str("  ret i32 1\n");
                    }
                } else {
                    out.push_str("  ret i32 1\n");
                }
            }
        }
    }
    out.push_str("}\n");
    (Some(out), uses_sends)
}

fn find_first_mul(b1_lines: &[String]) -> Option<String> {
    let mut add_def: Option<(String, String)> = None;
    for line in b1_lines {
        let t = line.trim();
        if let Some((lhs, rhs)) = t.split_once(" = add i64 ")
            && let Some((begin, _)) = rhs.split_once(", ")
        {
            add_def = Some((lhs.trim().to_owned(), begin.trim().to_owned()));
        } else if let Some((_, rhs)) = t.split_once(" = ")
            && rhs.starts_with("mul i64 ")
            && let Some((add_lhs, begin)) = &add_def
        {
            return Some(rhs.replace(add_lhs, begin));
        }
    }
    None
}

fn join_wait(a: WaitSummary, b: WaitSummary) -> WaitSummary {
    match (a, b) {
        (WaitSummary::None, x) | (x, WaitSummary::None) => x,
        (WaitSummary::Send(x), WaitSummary::Send(y)) if x == y => WaitSummary::Send(x),
        _ => WaitSummary::Unknown,
    }
}

fn terminator_targets(line: &str) -> Option<Vec<&str>> {
    if let Some(rest) = line.strip_prefix("br label %") {
        let lbl = rest.split(',').next()?.trim();
        return Some(vec![lbl]);
    }
    if let Some(rest) = line.strip_prefix("br i1 ") {
        let parts = split_top_level(rest, ',');
        if parts.len() >= 3 {
            let t = parts[1].trim().strip_prefix("label %")?.trim();
            let f = parts[2].trim().strip_prefix("label %")?.trim();
            return Some(vec![t, f]);
        }
    }
    if line.starts_with("switch ") {
        let mut targets = Vec::new();
        for piece in line.split("label %").skip(1) {
            if let Some(lbl) = piece.split([',', ']', '[']).next() {
                targets.push(lbl.trim());
            }
        }
        return Some(targets);
    }
    None
}

fn is_pure_rhs(rhs: &str, pure: &BTreeSet<String>) -> bool {
    let op = rhs.split_whitespace().next().unwrap_or("");
    if !matches!(
        op,
        "getelementptr"
            | "load"
            | "add"
            | "sub"
            | "mul"
            | "icmp"
            | "zext"
            | "sext"
            | "trunc"
            | "and"
            | "or"
            | "xor"
            | "shl"
            | "lshr"
            | "ashr"
            | "select"
            | "ptrtoint"
            | "inttoptr"
    ) {
        return false;
    }
    if op == "load" && (rhs.contains("atomic") || rhs.contains("volatile")) {
        return false;
    }
    // Every `%value` token referenced in `rhs` must be in `pure`.
    for tok in extract_percent_values(rhs) {
        if !pure.contains(tok) {
            return false;
        }
    }
    true
}

fn extract_percent_values(text: &str) -> Vec<&str> {
    let mut vals = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'_' | b'$'))
            {
                i += 1;
            }
            if i > start + 1 {
                let tok = &text[start..i];
                if !tok.starts_with("%tz.") {
                    vals.push(tok);
                }
            }
        } else {
            i += 1;
        }
    }
    vals
}

/// Collects pure defining instructions in dependency order. Uses a simple recursion guard via
/// `seen` so cyclic defs return `false`.
fn collect_pure_def(
    val: &str,
    defs: &BTreeMap<String, String>,
    pure: &BTreeSet<String>,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<String>,
) -> bool {
    if !pure.contains(val) {
        return false;
    }
    let Some(rhs) = defs.get(val) else {
        // Function parameter (%arg0 / %arg1).
        return true;
    };
    if !seen.insert(val.to_owned()) {
        return true;
    }
    for dep in extract_percent_values(rhs) {
        if !collect_pure_def(dep, defs, pure, seen, out) {
            return false;
        }
    }
    out.push(format!("{val} = {rhs}"));
    true
}

fn prefix_job_ssa(
    val: &str,
    bi: usize,
    shared_param: &str,
    index_param: &str,
    shared_ssa: &str,
) -> String {
    if val == shared_param {
        shared_ssa.to_owned()
    } else if val == index_param {
        "%w.idx".to_owned()
    } else if let Some(rest) = val.strip_prefix('%') {
        format!("%wj.{bi}.{rest}")
    } else {
        val.to_owned()
    }
}

fn prefix_job_locals(
    line: &str,
    bi: usize,
    shared_param: &str,
    index_param: &str,
    shared_ssa: &str,
) -> String {
    // Replace `%foo` value tokens (not type names like `%tz.record.*`).
    let mut out = String::with_capacity(line.len() + 16);
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'_' | b'$'))
            {
                i += 1;
            }
            let tok = &line[start..i];
            if tok == shared_param {
                out.push_str(shared_ssa);
            } else if tok == index_param {
                out.push_str("%w.idx");
            } else if tok.starts_with("%tz.") || i == start + 1 {
                out.push_str(tok);
            } else {
                out.push_str(&format!("%wj.{bi}.{}", &tok[1..]));
            }
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

fn split_top_level(input: &str, delim: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (idx, ch) in input.char_indices() {
        match ch {
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => depth -= 1,
            _ if ch == delim && depth == 0 => {
                parts.push(&input[start..idx]);
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&input[start..]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependent_send_wrapper_recomputes_when_callee_becomes_may_wait() {
        let make_ir = |recv_first: bool| {
            let send_wrap = "\
define internal void @send_wrap(ptr %ch) {
entry:
  %p = getelementptr inbounds %tz.dchan, ptr %ch, i32 0, i32 0
  %raw = load i64, ptr %p
  %blk = inttoptr i64 %raw to ptr
  call i32 @tsuzuri_channel_send(ptr %blk, ptr null)
  ret void
}
";
            let recv_wrap = "\
define internal void @recv_wrap(ptr %ch) {
entry:
  call i32 @tsuzuri_channel_recv(ptr %ch, ptr null)
  ret void
}
";
            let combo = "\
define internal void @combo(ptr %ch) {
entry:
  call void @send_wrap(ptr %ch)
  call void @recv_wrap(ptr %ch)
  ret void
}
";
            if recv_first {
                format!("{recv_wrap}{send_wrap}{combo}")
            } else {
                format!("{send_wrap}{combo}{recv_wrap}")
            }
        };
        for recv_first in [false, true] {
            let funcs = parse_functions(&make_ir(recv_first));
            let waits = compute_func_waits(&funcs);
            assert_eq!(waits.get("send_wrap"), Some(&FuncWait::SendParam(0)));
            assert_eq!(waits.get("recv_wrap"), Some(&FuncWait::MayWait));
            assert_eq!(
                waits.get("combo"),
                Some(&FuncWait::MayWait),
                "recv_first={recv_first}"
            );
        }
    }

    #[test]
    fn multiline_switch_tracks_default_and_case_wait_successors() {
        let make_ir = |def_waits: bool, c0_waits: bool| {
            let def_body = if def_waits {
                "  call void @recv_wrap(ptr %ctx)\n"
            } else {
                ""
            };
            let c0_body = if c0_waits {
                "  call void @recv_wrap(ptr %ctx)\n"
            } else {
                ""
            };
            format!(
                "\
define internal void @recv_wrap(ptr %ch) {{
entry:
  call i32 @tsuzuri_channel_recv(ptr %ch, ptr null)
  ret void
}}
define internal void @job(ptr %ctx, i64 %idx, ptr %view) {{
entry:
  switch i64 %idx, label %def [
    i64 0, label %c0
    i64 1, label %c1
  ]
def:
{def_body}  ret void
c0:
{c0_body}  ret void
c1:
  ret void
}}
define internal void @chunk(ptr %ctx, i64 %begin, i64 %end) {{
entry:
  %n = sub i64 %end, %begin
  br label %b0
b0:
  %i = phi i64 [ 0, %entry ], [ %next, %b1 ]
  %ok = icmp ult i64 %i, %n
  br i1 %ok, label %b1, label %done
b1:
  %pos = add i64 %begin, %i
  %idx = mul i64 %pos, 1
  call void @job(ptr %ctx, i64 %idx, ptr null)
  %next = add i64 %i, 1
  br label %b0
done:
  ret void
}}
"
            )
        };
        let check = |def_waits: bool, c0_waits: bool, expected: &str| {
            let funcs = parse_functions(&make_ir(def_waits, c0_waits));
            let waits = compute_func_waits(&funcs);
            let func_map: BTreeMap<&str, &FunctionDef> =
                funcs.iter().map(|f| (f.name.as_str(), f)).collect();
            let (built, _) = build_waits_fn("waits_chunk", "chunk", &func_map, &waits);
            let text = built.expect("parallel_chunk_body shape must produce a predicate");
            assert!(
                text.contains(expected),
                "def_waits={def_waits} c0_waits={c0_waits}: expected {expected:?} in:\n{text}"
            );
            if expected.contains("ret i32 1") {
                assert!(
                    !text.contains("wj.entry:\n  ret i32 0"),
                    "def_waits={def_waits} c0_waits={c0_waits}: unexpected ret i32 0 in:\n{text}"
                );
            }
        };
        check(false, false, "wj.entry:\n  ret i32 0\n");
        check(true, false, "wj.entry:\n  ret i32 1\n");
        check(false, true, "wj.entry:\n  ret i32 1\n");
    }
}
